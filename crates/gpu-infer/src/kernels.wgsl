// Compute kernels of the local models on the GPU (I-22): row-major f32 tensors.
// One bind group layout for all entry points: a, b (read), c (read and write), p (parameters),
// d (read). Unused bindings get a small placeholder buffer.

struct P {
    m: u32, n: u32, k: u32,
    lda: u32, ldb: u32, ldc: u32,
    offa: u32, offb: u32, offc: u32,
    sa: u32, sb: u32, sc: u32,
    flags: u32, count: u32,
    scale: f32, eps: f32,
};

@group(0) @binding(0) var<storage, read> a: array<f32>;
@group(0) @binding(1) var<storage, read> b: array<f32>;
@group(0) @binding(2) var<storage, read_write> c: array<f32>;
@group(0) @binding(3) var<uniform> p: P;
@group(0) @binding(4) var<storage, read> d: array<f32>;

// flags of matmul
const TRANS_B: u32 = 1u;     // B is given as [n][k] (row stride ldb)
const BIAS: u32 = 2u;        // + d[col]
const ACCUMULATE: u32 = 4u;  // c += result (residual)

// matmul: per batch z, C[m][n] = A[m][k] · B[k][n]; a tile of 64 × 64 per workgroup, 4 × 4 per
// thread, k in steps of 16.
const T: u32 = 64u;
const KT: u32 = 16u;
var<workgroup> tile_a: array<f32, 1024>;
var<workgroup> tile_b: array<f32, 1024>;

@compute @workgroup_size(16, 16)
fn matmul(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let row0 = wg.y * T;
    let col0 = wg.x * T;
    let base_a = p.offa + wg.z * p.sa;
    let base_b = p.offb + wg.z * p.sb;
    let base_c = p.offc + wg.z * p.sc;
    let trans = (p.flags & TRANS_B) != 0u;
    var acc: array<f32, 16>;
    let li = l.y * 16u + l.x;
    for (var k0 = 0u; k0 < p.k; k0 += KT) {
        for (var i = 0u; i < 4u; i++) {
            let e = li + i * 256u;
            let ar = e / KT;
            let ak = e % KT;
            let gr = row0 + ar;
            let gk = k0 + ak;
            var va = 0.0;
            if (gr < p.m && gk < p.k) { va = a[base_a + gr * p.lda + gk]; }
            tile_a[e] = va;
            let bk = e / T;
            let bc = e % T;
            let gk2 = k0 + bk;
            let gc = col0 + bc;
            var vb = 0.0;
            if (gk2 < p.k && gc < p.n) {
                if (trans) { vb = b[base_b + gc * p.ldb + gk2]; } else { vb = b[base_b + gk2 * p.ldb + gc]; }
            }
            tile_b[e] = vb;
        }
        workgroupBarrier();
        for (var kk = 0u; kk < KT; kk++) {
            var bv: array<f32, 4>;
            for (var j = 0u; j < 4u; j++) { bv[j] = tile_b[kk * T + l.x * 4u + j]; }
            for (var i = 0u; i < 4u; i++) {
                let av = tile_a[(l.y * 4u + i) * KT + kk];
                for (var j = 0u; j < 4u; j++) { acc[i * 4u + j] += av * bv[j]; }
            }
        }
        workgroupBarrier();
    }
    for (var i = 0u; i < 4u; i++) {
        let r = row0 + l.y * 4u + i;
        for (var j = 0u; j < 4u; j++) {
            let col = col0 + l.x * 4u + j;
            if (r < p.m && col < p.n) {
                var v = acc[i * 4u + j];
                if ((p.flags & BIAS) != 0u) { v += d[col]; }
                let at = base_c + r * p.ldc + col;
                if ((p.flags & ACCUMULATE) != 0u) { v += c[at]; }
                c[at] = v;
            }
        }
    }
}

fn global_index(wg: vec3<u32>, l: vec3<u32>) -> u32 {
    return (wg.y * 65535u + wg.x) * 256u + l.x;
}

// im2col of a 1-D convolution, kernel 3, padding 1: c[t][ch * 3 + kk] = x[t * stride + kk - 1][ch].
// m = output steps, n = channels, k = input steps, lda = stride; flags 1: x is [step][channel],
// otherwise [channel][step].
@compute @workgroup_size(256)
fn im2col(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let i = global_index(wg, l);
    let width = p.n * 3u;
    if (i >= p.m * width) { return; }
    let t = i / width;
    let rest = i % width;
    let ch = rest / 3u;
    let kk = rest % 3u;
    let pos = i32(t * p.lda + kk) - 1;
    var v = 0.0;
    if (pos >= 0 && u32(pos) < p.k) {
        if ((p.flags & 1u) != 0u) { v = a[u32(pos) * p.n + ch]; } else { v = a[ch * p.k + u32(pos)]; }
    }
    c[i] = v;
}

// erf after Abramowitz and Stegun 7.1.26 (error below 1.5e-7).
fn erf(x: f32) -> f32 {
    let s = sign(x);
    let z = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-z * z);
    return s * y;
}

// GELU (exact form with erf), in place on the first `count` values.
@compute @workgroup_size(256)
fn gelu(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let i = global_index(wg, l);
    if (i >= p.count) { return; }
    let x = c[i];
    c[i] = 0.5 * x * (1.0 + erf(x * 0.70710678118654752));
}

// c += a, on the first `count` values.
@compute @workgroup_size(256)
fn add(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let i = global_index(wg, l);
    if (i >= p.count) { return; }
    c[i] = c[i] + a[i];
}

var<workgroup> red: array<f32, 256>;

fn reduce_sum(l: u32, v: f32) -> f32 {
    red[l] = v;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (l < s) { red[l] = red[l] + red[l + s]; }
        workgroupBarrier();
    }
    let total = red[0];
    workgroupBarrier();
    return total;
}

fn reduce_max(l: u32, v: f32) -> f32 {
    red[l] = v;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (l < s) { red[l] = max(red[l], red[l + s]); }
        workgroupBarrier();
    }
    let total = red[0];
    workgroupBarrier();
    return total;
}

// Layer norm of each row (one workgroup per row, rows of n values): c = (a - mean) / sqrt(var +
// eps) * b + d.
@compute @workgroup_size(256)
fn layer_norm(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let row = wg.y * 65535u + wg.x;
    if (row >= p.m) { return; }
    let base = row * p.n;
    var s = 0.0;
    for (var i = l.x; i < p.n; i += 256u) { s += a[base + i]; }
    let mean = reduce_sum(l.x, s) / f32(p.n);
    var q = 0.0;
    for (var i = l.x; i < p.n; i += 256u) { let x = a[base + i] - mean; q += x * x; }
    let inv = inverseSqrt(reduce_sum(l.x, q) / f32(p.n) + p.eps);
    for (var i = l.x; i < p.n; i += 256u) {
        c[base + i] = (a[base + i] - mean) * inv * b[i] + d[i];
    }
}

// Softmax of each row of c (rows of n values) of `scale` times the values, in place.
@compute @workgroup_size(256)
fn softmax(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let row = wg.y * 65535u + wg.x;
    if (row >= p.m) { return; }
    let base = row * p.n;
    var mx = -3.4e38;
    for (var i = l.x; i < p.n; i += 256u) { mx = max(mx, c[base + i] * p.scale); }
    mx = reduce_max(l.x, mx);
    var s = 0.0;
    for (var i = l.x; i < p.n; i += 256u) {
        let e = exp(c[base + i] * p.scale - mx);
        c[base + i] = e;
        s += e;
    }
    let inv = 1.0 / reduce_sum(l.x, s);
    for (var i = l.x; i < p.n; i += 256u) { c[base + i] = c[base + i] * inv; }
}
