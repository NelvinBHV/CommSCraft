//! The mel filter bank of Whisper's log-mel spectrogram: triangular filters on the Slaney mel
//! scale with Slaney area normalisation – what `librosa.filters.mel(sr, n_fft, n_mels)` returns
//! with its defaults (`htk=False`, `norm="slaney"`), which OpenAI's Whisper uses for its
//! `mel_filters.npz`. Computed here instead of bundling the table; the test compares it with the
//! published values (recomputed).

/// Hz → mel on the Slaney scale: linear below 1 kHz (200/3 Hz per mel), logarithmic above.
fn hz_to_mel(f: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f64.ln() / 27.0;
    if f >= min_log_hz {
        min_log_mel + (f / min_log_hz).ln() / logstep
    } else {
        f / f_sp
    }
}

fn mel_to_hz(m: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f64.ln() / 27.0;
    if m >= min_log_mel {
        min_log_hz * (logstep * (m - min_log_mel)).exp()
    } else {
        f_sp * m
    }
}

/// `n_mels` × (`n_fft` / 2 + 1) weights, row by row.
pub fn filters(sample_rate: usize, n_fft: usize, n_mels: usize) -> Vec<f32> {
    let bins = n_fft / 2 + 1;
    let fft_freqs: Vec<f64> = (0..bins)
        .map(|i| i as f64 * sample_rate as f64 / n_fft as f64)
        .collect();
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(sample_rate as f64 / 2.0));
    let mel_f: Vec<f64> = (0..n_mels + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (n_mels + 1) as f64))
        .collect();
    let mut out = vec![0f32; n_mels * bins];
    for m in 0..n_mels {
        let (left, centre, right) = (
            mel_f.get(m).copied().unwrap_or(0.0),
            mel_f.get(m + 1).copied().unwrap_or(0.0),
            mel_f.get(m + 2).copied().unwrap_or(0.0),
        );
        let enorm = 2.0 / (right - left).max(f64::EPSILON);
        for (k, &f) in fft_freqs.iter().enumerate() {
            let lower = (f - left) / (centre - left).max(f64::EPSILON);
            let upper = (right - f) / (right - centre).max(f64::EPSILON);
            let w = lower.min(upper).max(0.0) * enorm;
            if let Some(slot) = out.get_mut(m * bins + k) {
                *slot = w as f32;
            }
        }
    }
    out
}

/// Whisper's log-mel spectrogram of 16 kHz samples: a centred short-time Fourier transform
/// (Hann window of `n_fft`, hop `hop`, reflected edges as `torch.stft(center=True)`), the power
/// through the mel filters, log10, at most 8 below the maximum, scaled as `(x + 4) / 4`
/// (OpenAI's `log_mel_spectrogram`). Returns `n_mels` rows of `samples.len() / hop` frames. The
/// transform is a plain DFT on 400 points with tables (no FFT library; a 10 s window takes a
/// few tens of milliseconds).
pub fn log_mel(
    samples: &[f32],
    filters: &[f32],
    n_fft: usize,
    hop: usize,
    n_mels: usize,
) -> Vec<f32> {
    let bins = n_fft / 2 + 1;
    let frames = samples.len() / hop.max(1);
    let tau = std::f32::consts::TAU;
    let hann: Vec<f32> = (0..n_fft)
        .map(|i| 0.5 * (1.0 - (tau * i as f32 / n_fft as f32).cos()))
        .collect();
    let mut cos = vec![0f32; bins * n_fft];
    let mut sin = vec![0f32; bins * n_fft];
    for k in 0..bins {
        for n in 0..n_fft {
            let a = tau * ((k * n) % n_fft) as f32 / n_fft as f32;
            if let (Some(c), Some(s)) = (cos.get_mut(k * n_fft + n), sin.get_mut(k * n_fft + n)) {
                *c = a.cos();
                *s = a.sin();
            }
        }
    }
    let pad = n_fft / 2;
    let at = |i: isize| -> f32 {
        // Reflection at both edges (without repeating the edge sample).
        let len = samples.len() as isize;
        if len == 0 {
            return 0.0;
        }
        let mut j = i;
        if j < 0 {
            j = -j;
        }
        if j >= len {
            j = 2 * (len - 1) - j;
        }
        samples
            .get(j.clamp(0, len - 1) as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let mut out = vec![0f32; n_mels * frames];
    let mut frame = vec![0f32; n_fft];
    let mut power = vec![0f32; bins];
    for t in 0..frames {
        for (n, f) in frame.iter_mut().enumerate() {
            *f = at((t * hop + n) as isize - pad as isize) * hann.get(n).copied().unwrap_or(0.0);
        }
        for (k, p) in power.iter_mut().enumerate() {
            let (mut re, mut im) = (0f32, 0f32);
            let row = k * n_fft;
            for (n, v) in frame.iter().enumerate() {
                re += v * cos.get(row + n).copied().unwrap_or(0.0);
                im -= v * sin.get(row + n).copied().unwrap_or(0.0);
            }
            *p = re * re + im * im;
        }
        for m in 0..n_mels {
            let s: f32 = power
                .iter()
                .enumerate()
                .map(|(k, p)| filters.get(m * bins + k).copied().unwrap_or(0.0) * p)
                .sum();
            if let Some(o) = out.get_mut(m * frames + t) {
                *o = s.max(1e-10).log10();
            }
        }
    }
    let max = out.iter().copied().fold(f32::MIN, f32::max);
    for v in &mut out {
        *v = (v.max(max - 8.0) + 4.0) / 4.0;
    }
    out
}
