//! Live captions computed on the device (MCE-04, beyond Windows parity): what is said in a call
//! is written out with OpenAI's Whisper, run by candle (pure Rust, on the CPU). The model is not
//! bundled and never downloaded: the user places its files (`config.json`, `tokenizer.json`,
//! `model.safetensors` of a Whisper checkpoint, e.g. whisper-small) in a directory; without them
//! captions are unavailable. Nothing leaves the device and nothing is kept: the text is only
//! shown.
//!
//! The parts: [`Segmenter`] cuts the call audio into utterances (speech followed by a pause, at
//! most [`MAX_SEGMENT_S`] seconds); [`Transcriber`] turns one utterance into text (log-mel
//! spectrogram, encoder, greedy decoding); [`Vocabulary`] turns the token IDs back into text
//! (byte-level BPE as in GPT-2, read from `tokenizer.json`).

pub mod mel;
pub mod segment;
pub mod vocab;

pub use segment::Segmenter;
pub use vocab::Vocabulary;

use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::{ops::softmax, VarBuilder};
use candle_transformers::models::whisper::{self as w, model::Whisper, Config};
use std::path::{Path, PathBuf};

/// The longest utterance given to the model at once (design; Whisper sees 30 s windows).
pub const MAX_SEGMENT_S: usize = 12;
/// The most tokens decoded for one utterance (Whisper's text context is 448; design).
const MAX_TOKENS: usize = 160;
/// The largest model file read (bytes; whisper-medium has about 3 GB; design).
const MAX_MODEL_BYTES: u64 = 4_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A model file is missing or unreadable.
    Missing(String),
    /// The model files are not a Whisper checkpoint we can use.
    Model(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Missing(e) => write!(f, "model files: {e}"),
            Error::Model(e) => write!(f, "model: {e}"),
        }
    }
}

fn model_err(e: impl std::fmt::Display) -> Error {
    Error::Model(e.to_string())
}

/// Where the user places the model: `$XDG_DATA_HOME/CommSCraft/models/whisper` (in the Flatpak
/// the sandbox's data directory), or `COMMSCRAFT_WHISPER_DIR`.
pub fn model_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("COMMSCRAFT_WHISPER_DIR") {
        return Some(PathBuf::from(d));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(data.join("CommSCraft/models/whisper"))
}

/// Whether the model files are in place (cheap; the files are read when captions start).
pub fn model_present(dir: &Path) -> bool {
    ["config.json", "tokenizer.json", "model.safetensors"]
        .iter()
        .all(|f| dir.join(f).is_file())
}

/// One Whisper model, ready to transcribe utterances (16 kHz mono).
pub struct Transcriber {
    model: Whisper,
    config: Config,
    filters: Vec<f32>,
    vocab: Vocabulary,
    device: Device,
    /// The language token to transcribe in, or `None` to detect it per utterance.
    language: Option<u32>,
}

impl Transcriber {
    /// Loads the model from `dir`; `language` like "de" or "en", or `None` to detect it.
    pub fn load(dir: &Path, language: Option<&str>) -> Result<Self, Error> {
        let read = |name: &str, max: u64| -> Result<Vec<u8>, Error> {
            let p = dir.join(name);
            let len = std::fs::metadata(&p)
                .map_err(|e| Error::Missing(format!("{name}: {e}")))?
                .len();
            if len > max {
                return Err(Error::Model(format!("{name} is too large")));
            }
            std::fs::read(&p).map_err(|e| Error::Missing(format!("{name}: {e}")))
        };
        let config: Config =
            serde_json::from_slice(&read("config.json", 1_000_000)?).map_err(model_err)?;
        if !(1..=256).contains(&config.num_mel_bins) {
            return Err(Error::Model("unexpected number of mel bins".into()));
        }
        let vocab = Vocabulary::from_json(&read("tokenizer.json", 50_000_000)?)?;
        let device = Device::Cpu;
        let weights = read("model.safetensors", MAX_MODEL_BYTES)?;
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &device)
            .map_err(model_err)?;
        let model = Whisper::load(&vb, config.clone()).map_err(model_err)?;
        let language = match language {
            Some(l) => Some(
                vocab
                    .id(&format!("<|{l}|>"))
                    .ok_or_else(|| Error::Model(format!("no language token for {l}")))?,
            ),
            None => None,
        };
        let filters = mel::filters(w::SAMPLE_RATE, w::N_FFT, config.num_mel_bins);
        Ok(Transcriber {
            model,
            config,
            filters,
            vocab,
            device,
            language,
        })
    }

    fn token(&self, t: &str) -> Result<u32, Error> {
        self.vocab
            .id(t)
            .ok_or_else(|| Error::Model(format!("no token {t}")))
    }

    /// The text of one utterance (16 kHz mono, -1 … 1); empty when the model hears no speech.
    pub fn transcribe(&mut self, pcm: &[f32]) -> Result<String, Error> {
        let pcm = pcm
            .get(..pcm.len().min(MAX_SEGMENT_S * w::SAMPLE_RATE))
            .unwrap_or_default();
        let bins = self.config.num_mel_bins;
        let mel = w::audio::pcm_to_mel(&self.config, pcm, &self.filters);
        let total = mel.len() / bins;
        // Only the utterance and a margin of one second instead of the whole 30 s window: the
        // encoder's cost falls with it (as whisper.cpp's audio context; design, quality checked
        // with German and English samples). Even, as the encoder's second convolution halves it.
        let frames = match std::env::var("COMMSCRAFT_WHISPER_FULL_WINDOW").as_deref() {
            Ok("1") => total.min(w::N_FRAMES),
            _ => ((pcm.len() / w::HOP_LENGTH + 100).div_ceil(2) * 2)
                .min(total)
                .min(w::N_FRAMES),
        };
        let mel = Tensor::from_vec(mel, (1, bins, total), &self.device)
            .and_then(|m| m.narrow(2, 0, frames))
            .map_err(model_err)?;
        let features = self.model.encoder.forward(&mel, true).map_err(model_err)?;
        let sot = self.token(w::SOT_TOKEN)?;
        let eot = self.token(w::EOT_TOKEN)?;
        let language = match self.language {
            Some(l) => l,
            None => self.detect_language(&features, sot)?,
        };
        let mut tokens = vec![
            sot,
            language,
            self.token(w::TRANSCRIBE_TOKEN)?,
            self.token(w::NO_TIMESTAMPS_TOKEN)?,
        ];
        let prompt = tokens.len();
        let no_speech = w::NO_SPEECH_TOKENS.iter().find_map(|t| self.vocab.id(t));
        // Tokens never chosen: the model's suppress list and every special token but the end.
        let mut suppress = vec![0f32; self.config.vocab_size];
        for &t in &self.config.suppress_tokens {
            if let Some(s) = suppress.get_mut(t as usize) {
                *s = f32::NEG_INFINITY;
            }
        }
        for t in self.vocab.special_ids().filter(|&t| t != eot) {
            if let Some(s) = suppress.get_mut(t as usize) {
                *s = f32::NEG_INFINITY;
            }
        }
        let suppress = Tensor::new(suppress.as_slice(), &self.device).map_err(model_err)?;
        for i in 0..MAX_TOKENS {
            let input = Tensor::new(tokens.as_slice(), &self.device)
                .and_then(|t| t.unsqueeze(0))
                .map_err(model_err)?;
            let ys = self
                .model
                .decoder
                .forward(&input, &features, i == 0)
                .map_err(model_err)?;
            if i == 0 {
                // No speech: the probability of the no-speech token after the start token.
                if let Some(ns) = no_speech {
                    let first = self
                        .model
                        .decoder
                        .final_linear(&ys.i((..1, ..1)).map_err(model_err)?)
                        .and_then(|l| l.i(0)?.i(0))
                        .and_then(|l| softmax(&l, 0))
                        .and_then(|p| p.i(ns as usize)?.to_scalar::<f32>())
                        .map_err(model_err)?;
                    if f64::from(first) > w::NO_SPEECH_THRESHOLD {
                        return Ok(String::new());
                    }
                }
            }
            let (_, len, _) = ys.dims3().map_err(model_err)?;
            let next = self
                .model
                .decoder
                .final_linear(&ys.i((..1, len - 1..)).map_err(model_err)?)
                .and_then(|l| l.i(0)?.i(0))
                .and_then(|l| l.broadcast_add(&suppress))
                .and_then(|l| l.argmax(0))
                .and_then(|t| t.to_scalar::<u32>())
                .map_err(model_err)?;
            if next == eot || tokens.len() >= self.config.max_target_positions {
                break;
            }
            tokens.push(next);
        }
        Ok(self.vocab.decode(tokens.get(prompt..).unwrap_or_default()))
    }

    /// The most likely language token after the start token.
    fn detect_language(&mut self, features: &Tensor, sot: u32) -> Result<u32, Error> {
        let langs: Vec<u32> = self.vocab.language_ids().collect();
        let first = *langs
            .first()
            .ok_or(Error::Model("no language tokens".into()))?;
        let input = Tensor::new(&[sot], &self.device)
            .and_then(|t| t.unsqueeze(0))
            .map_err(model_err)?;
        let ys = self
            .model
            .decoder
            .forward(&input, features, true)
            .map_err(model_err)?;
        let logits: Vec<f32> = self
            .model
            .decoder
            .final_linear(&ys.i((..1, ..1)).map_err(model_err)?)
            .and_then(|l| l.i(0)?.i(0)?.to_vec1())
            .map_err(model_err)?;
        Ok(langs
            .iter()
            .copied()
            .max_by(|a, b| {
                let v = |t: &u32| logits.get(*t as usize).copied().unwrap_or(f32::MIN);
                v(a).total_cmp(&v(b))
            })
            .unwrap_or(first))
    }
}

#[cfg(test)]
mod tests;
