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
