//! The Whisper encoder on the GPU: the same computation as the ONNX file (`encoder_model.onnx` of
//! the installed model, Hugging Face export), built from the kernels. The weights are read from
//! the file's initializers: by name for the convolutions, biases and norms, through the node
//! that uses them for the matrix products (whose initializers have no name of their own).
//!
//! The model: two convolutions (kernel 3, the second with stride 2) with GELU, the positional
//! table, then per layer self-attention (heads of 64) and a feed-forward block, each after a
//! layer norm and added back; a last layer norm. Any number of mel frames up to the table's
//! length (twice its rows) is accepted, as CommSCraft shortens the window to the speech.

use std::collections::HashMap;
use std::path::Path;

use tract_onnx::pb;
use tract_onnx::prelude::Framework;

use crate::{Buffer, Error, Gpu, Params, ACCUMULATE, TRANS_B};

const HEAD: usize = 64;
const EPS: f32 = 1e-5;

struct Layer {
    ln1: (Buffer, Buffer),
    q: (Buffer, Buffer),
    k: Buffer,
    v: (Buffer, Buffer),
    out: (Buffer, Buffer),
    ln2: (Buffer, Buffer),
    fc1: (Buffer, Buffer),
    fc2: (Buffer, Buffer),
}

pub struct Encoder {
    gpu: Gpu,
    mels: usize,
    width: usize,
    ffn: usize,
    positions: usize,
    conv1: (Buffer, Buffer),
    conv2: (Buffer, Buffer),
    pos: Buffer,
    layers: Vec<Layer>,
    ln: (Buffer, Buffer),
}

/// The initializers of the file, by name, with their shapes.
struct Weights {
    tensors: HashMap<String, (Vec<usize>, Vec<f32>)>,
    /// node name -> the initializer of its second input (matrix products).
    matmul: HashMap<String, String>,
}

fn values(t: &pb::TensorProto) -> Result<Vec<f32>, Error> {
    const FLOAT: i32 = 1;
    if t.data_type != FLOAT {
        return Err(Error::Model(format!("{}: not f32", t.name)));
    }
    if !t.float_data.is_empty() {
        return Ok(t.float_data.clone());
    }
    if !t.raw_data.len().is_multiple_of(4) {
        return Err(Error::Model(format!("{}: length", t.name)));
    }
    Ok(t.raw_data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}

impl Weights {
    fn read(path: &Path) -> Result<Weights, Error> {
        let model = tract_onnx::onnx()
            .proto_model_for_path(path)
            .map_err(|e| Error::Model(e.to_string()))?;
        let graph = model.graph.ok_or_else(|| Error::Model("no graph".into()))?;
        let mut tensors = HashMap::new();
        for t in &graph.initializer {
            let dims = t
                .dims
                .iter()
                .map(|d| usize::try_from(*d).map_err(|_| Error::Model("shape".into())))
                .collect::<Result<Vec<_>, _>>()?;
            let v = values(t)?;
            if dims.iter().product::<usize>() != v.len() {
                return Err(Error::Model(format!("{}: shape and data differ", t.name)));
            }
            tensors.insert(t.name.clone(), (dims, v));
        }
        let matmul = graph
            .node
            .iter()
            .filter(|n| n.op_type == "MatMul")
            .filter_map(|n| Some((n.name.clone(), n.input.get(1)?.clone())))
            .collect();
        Ok(Weights { tensors, matmul })
    }

    fn get(&self, name: &str, shape: &[usize]) -> Result<&[f32], Error> {
        let (dims, v) = self
            .tensors
            .get(name)
            .ok_or_else(|| Error::Model(format!("no {name}")))?;
        if dims != shape {
            return Err(Error::Model(format!(
                "{name}: shape {dims:?}, not {shape:?}"
            )));
        }
        Ok(v)
    }

    /// The weight of a matrix product, by the node that uses it.
    fn product(&self, node: &str, shape: &[usize]) -> Result<&[f32], Error> {
        let init = self
            .matmul
            .get(node)
            .ok_or_else(|| Error::Model(format!("no node {node}")))?;
        self.get(init, shape)
    }
}

impl Encoder {
    /// Loads the encoder of `encoder_model.onnx` onto the GPU.
    pub fn load(gpu: Gpu, path: &Path) -> Result<Encoder, Error> {
        let w = Weights::read(path)?;
        let (pdims, _) = w
            .tensors
            .get("embed_positions.weight")
            .ok_or_else(|| Error::Model("no positional table".into()))?;
        let (positions, width) = match pdims.as_slice() {
            [p, d] if *d % HEAD == 0 && *d > 0 => (*p, *d),
            _ => return Err(Error::Model("positional table".into())),
        };
        let (cdims, _) = w
            .tensors
            .get("conv1.weight")
            .ok_or_else(|| Error::Model("no conv1".into()))?;
        let mels = match cdims.as_slice() {
            [d, m, 3] if *d == width => *m,
            _ => return Err(Error::Model("conv1".into())),
        };
        let (fdims, _) = w
            .tensors
            .get("layers.0.fc1.bias")
            .ok_or_else(|| Error::Model("no fc1".into()))?;
        let ffn = *fdims.first().ok_or_else(|| Error::Model("fc1".into()))?;
        let up = |v: &[f32]| gpu.upload(v);
        let vector = |name: &str, n: usize| w.get(name, &[n]).and_then(up);
        let pair = |prefix: &str| -> Result<(Buffer, Buffer), Error> {
            Ok((
                vector(&format!("{prefix}.weight"), width)?,
                vector(&format!("{prefix}.bias"), width)?,
            ))
        };
        let conv1 = (
            w.get("conv1.weight", &[width, mels, 3]).and_then(up)?,
            vector("conv1.bias", width)?,
        );
        let conv2 = (
            w.get("conv2.weight", &[width, width, 3]).and_then(up)?,
            vector("conv2.bias", width)?,
        );
        let pos = w
            .get("embed_positions.weight", &[positions, width])
            .and_then(up)?;
        let mut layers = Vec::new();
        for i in 0.. {
            let node = |n: &str| format!("/layers.{i}/{n}/MatMul");
            if !w.matmul.contains_key(&node("self_attn/q_proj")) {
                break;
            }
            let square = |n: &str| w.product(&node(n), &[width, width]).and_then(up);
            let bias = |n: &str, len: usize| vector(&format!("layers.{i}.{n}.bias"), len);
            layers.push(Layer {
                ln1: pair(&format!("layers.{i}.self_attn_layer_norm"))?,
                q: (
                    square("self_attn/q_proj")?,
                    bias("self_attn.q_proj", width)?,
                ),
                k: square("self_attn/k_proj")?,
                v: (
                    square("self_attn/v_proj")?,
                    bias("self_attn.v_proj", width)?,
                ),
                out: (
                    square("self_attn/out_proj")?,
                    bias("self_attn.out_proj", width)?,
                ),
                ln2: pair(&format!("layers.{i}.final_layer_norm"))?,
                fc1: (
                    w.product(&node("fc1"), &[width, ffn]).and_then(up)?,
                    bias("fc1", ffn)?,
                ),
                fc2: (
                    w.product(&node("fc2"), &[ffn, width]).and_then(up)?,
                    bias("fc2", width)?,
                ),
            });
        }
        if layers.is_empty() {
            return Err(Error::Model("no layers".into()));
        }
        let ln = pair("layer_norm")?;
        Ok(Encoder {
            gpu,
            mels,
            width,
            ffn,
            positions,
            conv1,
            conv2,
            pos,
            layers,
            ln,
        })
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// The mel bins the encoder takes.
    pub fn mels(&self) -> usize {
        self.mels
    }

    /// The encoder's output (`frames / 2` rows of the model width) for a log-mel spectrogram
    /// (`mels` rows of `frames` values, as the ONNX input).
    pub fn encode(&self, mel: &[f32], frames: usize) -> Result<Vec<f32>, Error> {
        let (d, f) = (self.width, frames);
        let t = f / 2;
        if f == 0 || !f.is_multiple_of(2) || t > self.positions || mel.len() != self.mels * f {
            return Err(Error::Model(format!("{f} frames do not fit the encoder")));
        }
        let heads = d / HEAD;
        let u = |x: usize| u32::try_from(x).map_err(|_| Error::Model("too large".into()));
        let (du, tu, fu, hu, ffu) = (u(d)?, u(t)?, u(f)?, u(heads)?, u(self.ffn)?);
        let g = &self.gpu;
        let input = g.upload(mel)?;
        let col1 = g.zeros(f * self.mels * 3)?;
        let h1 = g.zeros(f * d)?;
        let col2 = g.zeros(t * d * 3)?;
        let x = g.zeros(t * d)?;
        let y = g.zeros(t * d)?;
        let q = g.zeros(t * d)?;
        let k = g.zeros(t * d)?;
        let v = g.zeros(t * d)?;
        let o = g.zeros(t * d)?;
        let scores = g.zeros(heads * t * t)?;
        let ff = g.zeros(t * self.ffn)?;
        let out = g.zeros(t * d)?;

        let mut r = g.run();
        // conv1: [mels][f] -> [f][d]
        let mels = u(self.mels)?;
        r.im2col(
            &input,
            &col1,
            Params {
                m: fu,
                n: mels,
                k: fu,
                lda: 1,
                ..Params::default()
            },
        );
        r.matmul(
            &col1,
            &self.conv1.0,
            &h1,
            Some(&self.conv1.1),
            Params {
                m: fu,
                n: du,
                k: mels * 3,
                lda: mels * 3,
                ldb: mels * 3,
                ldc: du,
                flags: TRANS_B,
                ..Params::default()
            },
            1,
        );
        r.gelu(&h1, fu * du);
        // conv2 (stride 2): [f][d] -> [t][d]
        r.im2col(
            &h1,
            &col2,
            Params {
                m: tu,
                n: du,
                k: fu,
                lda: 2,
                flags: 1,
                ..Params::default()
            },
        );
        r.matmul(
            &col2,
            &self.conv2.0,
            &x,
            Some(&self.conv2.1),
            Params {
                m: tu,
                n: du,
                k: du * 3,
                lda: du * 3,
                ldb: du * 3,
                ldc: du,
                flags: TRANS_B,
                ..Params::default()
            },
            1,
        );
        r.gelu(&x, tu * du);
        r.add(&x, &self.pos, tu * du);
        let dense = |m: u32, n: u32, k: u32, flags: u32| Params {
            m,
            n,
            k,
            lda: k,
            ldb: n,
            ldc: n,
            flags,
            ..Params::default()
        };
        let head = u(HEAD)?;
        for l in &self.layers {
            r.layer_norm(&x, &y, &l.ln1.0, &l.ln1.1, tu, du, EPS);
            r.matmul(&y, &l.q.0, &q, Some(&l.q.1), dense(tu, du, du, 0), 1);
            r.matmul(&y, &l.k, &k, None, dense(tu, du, du, 0), 1);
            r.matmul(&y, &l.v.0, &v, Some(&l.v.1), dense(tu, du, du, 0), 1);
            // scores[h] = q_h · k_hᵀ
            r.matmul(
                &q,
                &k,
                &scores,
                None,
                Params {
                    m: tu,
                    n: tu,
                    k: head,
                    lda: du,
                    ldb: du,
                    ldc: tu,
                    sa: head,
                    sb: head,
                    sc: tu * tu,
                    flags: TRANS_B,
                    ..Params::default()
                },
                hu,
            );
            r.softmax(&scores, hu * tu, tu, 1.0 / (HEAD as f32).sqrt());
            // o_h = scores[h] · v_h
            r.matmul(
                &scores,
                &v,
                &o,
                None,
                Params {
                    m: tu,
                    n: head,
                    k: tu,
                    lda: tu,
                    ldb: du,
                    ldc: du,
                    sa: tu * tu,
                    sb: head,
                    sc: head,
                    ..Params::default()
                },
                hu,
            );
            r.matmul(
                &o,
                &l.out.0,
                &x,
                Some(&l.out.1),
                dense(tu, du, du, ACCUMULATE),
                1,
            );
            r.layer_norm(&x, &y, &l.ln2.0, &l.ln2.1, tu, du, EPS);
            r.matmul(&y, &l.fc1.0, &ff, Some(&l.fc1.1), dense(tu, ffu, du, 0), 1);
            r.gelu(&ff, tu * ffu);
            r.matmul(
                &ff,
                &l.fc2.0,
                &x,
                Some(&l.fc2.1),
                dense(tu, du, ffu, ACCUMULATE),
                1,
            );
        }
        r.layer_norm(&x, &out, &self.ln.0, &self.ln.1, tu, du, EPS);
        r.submit()?;
        g.read(&out, t * d)
    }
}
