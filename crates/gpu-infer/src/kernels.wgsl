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
    // Four rows of four columns in registers (vectors, no indexed arrays: some drivers keep
    // indexed function arrays in slow memory).
    var acc0 = vec4<f32>(0.0);
    var acc1 = vec4<f32>(0.0);
    var acc2 = vec4<f32>(0.0);
    var acc3 = vec4<f32>(0.0);
    let li = l.y * 16u + l.x;
    for (var k0 = 0u; k0 < p.k; k0 += KT) {
        for (var i = 0u; i < 4u; i++) {
            let e = li + i * 256u;
            // A: neighbouring threads read neighbouring k (rows are k-contiguous).
            let ar = e / KT;
            let ak = e % KT;
            let gr = row0 + ar;
            let gk = k0 + ak;
            var va = 0.0;
            if (gr < p.m && gk < p.k) { va = a[base_a + gr * p.lda + gk]; }
            tile_a[ar * KT + ak] = va;
            // B: neighbouring threads read along the contiguous axis of the stored matrix
            // (k when B is given as [n][k], n otherwise); the tile is always [k][n].
            var bk: u32;
            var bc: u32;
            if (trans) { bc = e / KT; bk = e % KT; } else { bk = e / T; bc = e % T; }
            let gk2 = k0 + bk;
            let gc = col0 + bc;
            var vb = 0.0;
            if (gk2 < p.k && gc < p.n) {
                if (trans) { vb = b[base_b + gc * p.ldb + gk2]; } else { vb = b[base_b + gk2 * p.ldb + gc]; }
            }
            tile_b[bk * T + bc] = vb;
        }
        workgroupBarrier();
        for (var kk = 0u; kk < KT; kk++) {
            let o = kk * T + l.x * 4u;
            let bv = vec4<f32>(tile_b[o], tile_b[o + 1u], tile_b[o + 2u], tile_b[o + 3u]);
            let r = l.y * 4u;
            acc0 += tile_a[r * KT + kk] * bv;
            acc1 += tile_a[(r + 1u) * KT + kk] * bv;
            acc2 += tile_a[(r + 2u) * KT + kk] * bv;
            acc3 += tile_a[(r + 3u) * KT + kk] * bv;
        }
        workgroupBarrier();
    }
    store_row(base_c, row0 + l.y * 4u, col0 + l.x * 4u, acc0);
    store_row(base_c, row0 + l.y * 4u + 1u, col0 + l.x * 4u, acc1);
    store_row(base_c, row0 + l.y * 4u + 2u, col0 + l.x * 4u, acc2);
    store_row(base_c, row0 + l.y * 4u + 3u, col0 + l.x * 4u, acc3);
}

// matmul for large products: a tile of 128 × 128 per workgroup, 8 × 8 per thread (rows
// 8·y…8·y+7, columns 4·x…4·x+3 and 64+4·x…64+4·x+3), k in steps of 8. Same parameters and
// result as `matmul`; more arithmetic per value read from workgroup memory.
const BT: u32 = 128u;
const BK: u32 = 8u;

@compute @workgroup_size(16, 16)
fn matmul_big(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let row0 = wg.y * BT;
    let col0 = wg.x * BT;
    let base_a = p.offa + wg.z * p.sa;
    let base_b = p.offb + wg.z * p.sb;
    let base_c = p.offc + wg.z * p.sc;
    let trans = (p.flags & TRANS_B) != 0u;
    var acc0l = vec4<f32>(0.0);
    var acc0r = vec4<f32>(0.0);
    var acc1l = vec4<f32>(0.0);
    var acc1r = vec4<f32>(0.0);
    var acc2l = vec4<f32>(0.0);
    var acc2r = vec4<f32>(0.0);
    var acc3l = vec4<f32>(0.0);
    var acc3r = vec4<f32>(0.0);
    var acc4l = vec4<f32>(0.0);
    var acc4r = vec4<f32>(0.0);
    var acc5l = vec4<f32>(0.0);
    var acc5r = vec4<f32>(0.0);
    var acc6l = vec4<f32>(0.0);
    var acc6r = vec4<f32>(0.0);
    var acc7l = vec4<f32>(0.0);
    var acc7r = vec4<f32>(0.0);
    let li = l.y * 16u + l.x;
    for (var k0 = 0u; k0 < p.k; k0 += BK) {
        for (var i = 0u; i < 4u; i++) {
            let e = li + i * 256u;
            // A: 8 neighbouring k per row; stored as [k][row].
            let ar = e / BK;
            let ak = e % BK;
            let gr = row0 + ar;
            let gk = k0 + ak;
            var va = 0.0;
            if (gr < p.m && gk < p.k) { va = a[base_a + gr * p.lda + gk]; }
            tile_a[ak * BT + ar] = va;
            var bk: u32;
            var bc: u32;
            if (trans) { bc = e / BK; bk = e % BK; } else { bk = e / BT; bc = e % BT; }
            let gk2 = k0 + bk;
            let gc = col0 + bc;
            var vb = 0.0;
            if (gk2 < p.k && gc < p.n) {
                if (trans) { vb = b[base_b + gc * p.ldb + gk2]; } else { vb = b[base_b + gk2 * p.ldb + gc]; }
            }
            tile_b[bk * BT + bc] = vb;
        }
        workgroupBarrier();
        for (var kk = 0u; kk < BK; kk++) {
            let oa = kk * BT + l.y * 8u;
            let av0 = vec4<f32>(tile_a[oa], tile_a[oa + 1u], tile_a[oa + 2u], tile_a[oa + 3u]);
            let av1 = vec4<f32>(tile_a[oa + 4u], tile_a[oa + 5u], tile_a[oa + 6u], tile_a[oa + 7u]);
            let ob = kk * BT + l.x * 4u;
            let bl = vec4<f32>(tile_b[ob], tile_b[ob + 1u], tile_b[ob + 2u], tile_b[ob + 3u]);
            let br = vec4<f32>(tile_b[ob + 64u], tile_b[ob + 65u], tile_b[ob + 66u], tile_b[ob + 67u]);
            acc0l += av0[0] * bl;
            acc0r += av0[0] * br;
            acc1l += av0[1] * bl;
            acc1r += av0[1] * br;
            acc2l += av0[2] * bl;
            acc2r += av0[2] * br;
            acc3l += av0[3] * bl;
            acc3r += av0[3] * br;
            acc4l += av1[0] * bl;
            acc4r += av1[0] * br;
            acc5l += av1[1] * bl;
            acc5r += av1[1] * br;
            acc6l += av1[2] * bl;
            acc6r += av1[2] * br;
            acc7l += av1[3] * bl;
            acc7r += av1[3] * br;
        }
        workgroupBarrier();
    }
    let r0 = row0 + l.y * 8u;
    let c0 = col0 + l.x * 4u;
    store_row(base_c, r0 + 0u, c0, acc0l);
    store_row(base_c, r0 + 0u, c0 + 64u, acc0r);
    store_row(base_c, r0 + 1u, c0, acc1l);
    store_row(base_c, r0 + 1u, c0 + 64u, acc1r);
    store_row(base_c, r0 + 2u, c0, acc2l);
    store_row(base_c, r0 + 2u, c0 + 64u, acc2r);
    store_row(base_c, r0 + 3u, c0, acc3l);
    store_row(base_c, r0 + 3u, c0 + 64u, acc3r);
    store_row(base_c, r0 + 4u, c0, acc4l);
    store_row(base_c, r0 + 4u, c0 + 64u, acc4r);
    store_row(base_c, r0 + 5u, c0, acc5l);
    store_row(base_c, r0 + 5u, c0 + 64u, acc5r);
    store_row(base_c, r0 + 6u, c0, acc6l);
    store_row(base_c, r0 + 6u, c0 + 64u, acc6r);
    store_row(base_c, r0 + 7u, c0, acc7l);
    store_row(base_c, r0 + 7u, c0 + 64u, acc7r);
}

// Writes four results of one row (bias, accumulate, bounds as the flags say).
fn store_row(base_c: u32, r: u32, col: u32, v: vec4<f32>) {
    if (r >= p.m) { return; }
    for (var j = 0u; j < 4u; j++) {
        let cc = col + j;
        if (cc < p.n) {
            var x = v[j];
            if ((p.flags & BIAS) != 0u) { x += d[cc]; }
            let at = base_c + r * p.ldc + cc;
            if ((p.flags & ACCUMULATE) != 0u) { x += c[at]; }
            c[at] = x;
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

// GELU (exact form with erf), in place on the first `count` values; with flags = SWISH the
// swish (SiLU) x · sigmoid(x) instead (Marian).
const SWISH: u32 = 1u;
@compute @workgroup_size(256)
fn gelu(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let i = global_index(wg, l);
    if (i >= p.count) { return; }
    let x = c[i];
    if ((p.flags & SWISH) != 0u) {
        c[i] = x / (1.0 + exp(-x));
    } else {
        c[i] = 0.5 * x * (1.0 + erf(x * 0.70710678118654752));
    }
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

// Vector times matrix (one row, the decoder's steps): c[offc + col] = Σ_k a[offa + k] · B(k, col)
// (+ d[col] with BIAS, + c with ACCUMULATE), n columns, k values. B is [k][n] (row stride ldb)
// or with TRANS_B [n][k]. Neighbouring threads read neighbouring values of B either way: for
// [k][n] a workgroup takes 32 columns with 8 lanes along k, for [n][k] 8 columns with 32 lanes.
@compute @workgroup_size(256)
fn gemv(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let trans = (p.flags & TRANS_B) != 0u;
    let group = wg.y * 65535u + wg.x;
    var cols = 32u;
    var lanes = 8u;
    var col_local = l.x % 32u;
    var lane = l.x / 32u;
    if (trans) {
        cols = 8u;
        lanes = 32u;
        col_local = l.x / 32u;
        lane = l.x % 32u;
    }
    let col = group * cols + col_local;
    var s = 0.0;
    if (col < p.n) {
        if (trans) {
            let base = p.offb + col * p.ldb;
            for (var k = lane; k < p.k; k += lanes) { s += a[p.offa + k] * b[base + k]; }
        } else {
            for (var k = lane; k < p.k; k += lanes) { s += a[p.offa + k] * b[p.offb + k * p.ldb + col]; }
        }
    }
    red[l.x] = s;
    workgroupBarrier();
    if (lane == 0u && col < p.n) {
        var total = 0.0;
        for (var i = 0u; i < lanes; i++) {
            if (trans) { total += red[col_local * 32u + i]; } else { total += red[i * 32u + col_local]; }
        }
        if ((p.flags & BIAS) != 0u) { total += d[col]; }
        let at = p.offc + col;
        if ((p.flags & ACCUMULATE) != 0u) { total += c[at]; }
        c[at] = total;
    }
}

// c[offc + i] = scale · a[offa + i] + b[offb + i] for the first `count` values (token embedding,
// scaled for Marian, plus position).
@compute @workgroup_size(256)
fn embed(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let i = global_index(wg, l);
    if (i >= p.count) { return; }
    c[p.offc + i] = p.scale * a[p.offa + i] + b[p.offb + i];
}
