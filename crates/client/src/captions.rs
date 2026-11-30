//! Live captions of a call (MCE-04, local): what the other side says, written out on this
//! device with Whisper (`commscraft-captions`). The interfaces switch captions on or off for the
//! process; each call's media thread feeds its playout into a [`Feed`], which hands utterances
//! to a captioning thread. One model is loaded per process, on first use, and kept.
//!
//! Nothing is sent or stored: the text goes to the interface only. Without the model files the
//! call says once where they belong.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};

use commscraft_captions::{model_dir, model_present, Segmenter, Transcriber};

static ENABLED: AtomicBool = AtomicBool::new(false);
/// The language to transcribe in ("de", "en", …), or `None` to detect it.
static LANGUAGE: Mutex<Option<String>> = Mutex::new(None);
/// The process's model once loaded (or why it could not be).
static MODEL: Mutex<Option<Result<Arc<Mutex<Transcriber>>, String>>> = Mutex::new(None);

/// Captions on or off for running and later calls.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The language of the captions (`None`: detected per utterance). Takes effect for a model
/// loaded afterwards.
pub fn set_language(l: Option<&str>) {
    if let Ok(mut g) = LANGUAGE.lock() {
        let new = l.map(str::to_string);
        if *g != new {
            *g = new;
            // Loaded again with the new language on the next use.
            if let Ok(mut m) = MODEL.lock() {
                *m = None;
            }
        }
    }
}

/// Whether the model files are in place (for the interface's "unavailable" state).
pub fn available() -> bool {
    model_dir().is_some_and(|d| model_present(&d))
}

fn model() -> Result<Arc<Mutex<Transcriber>>, String> {
    let mut g = MODEL
        .lock()
        .map_err(|_| "captions model lock".to_string())?;
    if let Some(m) = g.as_ref() {
        return m.clone();
    }
    let dir = model_dir().ok_or("no data directory")?;
    let lang = LANGUAGE.lock().ok().and_then(|l| l.clone());
    let loaded = if model_present(&dir) {
        Transcriber::load(&dir, lang.as_deref())
            .map(|t| Arc::new(Mutex::new(t)))
            .map_err(|e| e.to_string())
    } else {
        Err(format!(
            "the model files (config.json, tokenizer.json, model.safetensors) are not in {}",
            dir.display()
        ))
    };
    *g = Some(loaded.clone());
    loaded
}

/// Frames waiting for the captioning thread (20 ms each: 10 s; design).
const QUEUE: usize = 500;

/// A call's feed into the captions.
pub struct Feed {
    tx: Option<SyncSender<(Vec<i16>, u32)>>,
    /// Captions of this call (or a notice when they cannot be made).
    out: Sender<Result<String, String>>,
}

impl Feed {
    /// `out` receives the captions (`Ok`) and, once, why there are none (`Err`).
    pub fn new(out: Sender<Result<String, String>>) -> Self {
        Feed { tx: None, out }
    }

    /// One frame of what the speaker plays (the other side), at `rate` Hz.
    pub fn feed(&mut self, frame: &[i16], rate: u32) {
        if !enabled() {
            // Switched off: the thread ends when its queue goes away.
            self.tx = None;
            return;
        }
        if self.tx.is_none() {
            let (tx, rx) = mpsc::sync_channel(QUEUE);
            let out = self.out.clone();
            if std::thread::Builder::new()
                .name("captions".into())
                .spawn(move || run(rx, out))
                .is_ok()
            {
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx {
            // A full queue (the CPU is behind): the frame is dropped.
            let _ = tx.try_send((frame.to_vec(), rate));
        }
    }
}

fn run(rx: Receiver<(Vec<i16>, u32)>, out: Sender<Result<String, String>>) {
    let model = match model() {
        Ok(m) => m,
        Err(e) => {
            let _ = out.send(Err(e));
            // Drain until switched off, so the call does not keep a full queue.
            while rx.recv().is_ok() {}
            return;
        }
    };
    let mut seg = Segmenter::new();
    while let Ok((frame, rate)) = rx.recv() {
        if let Some(utterance) = seg.push(&frame, rate) {
            let text = match model.lock() {
                Ok(mut t) => t.transcribe(&utterance).map_err(|e| e.to_string()),
                Err(_) => Err("captions model lock".into()),
            };
            match text {
                Ok(t) if t.is_empty() => {}
                Ok(t) => {
                    if out.send(Ok(t)).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = out.send(Err(e));
                    return;
                }
            }
        }
    }
}
