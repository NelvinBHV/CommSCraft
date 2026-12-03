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
/// The own microphone is transcribed as well (only while a transcript with everyone's consent
/// runs, owner decision of 2026-12-01).
static OWN: AtomicBool = AtomicBool::new(false);

/// Transcribe the own microphone too (for the transcript).
pub fn set_own(on: bool) {
    OWN.store(on, Ordering::Relaxed);
}

pub fn own() -> bool {
    OWN.load(Ordering::Relaxed)
}
/// The language to transcribe in ("de", "en", …), or `None` to detect it.
static LANGUAGE: Mutex<Option<String>> = Mutex::new(None);
/// The process's model once loaded (or why it could not be).
static MODEL: Mutex<Option<Result<Arc<Mutex<Transcriber>>, String>>> = Mutex::new(None);
/// The language captions are translated into ("en", "de"), or `None` (MCE-04, local).
static TRANSLATE_TO: Mutex<Option<String>> = Mutex::new(None);
/// Loaded translation models by language pair ("de-en"), or why one could not be loaded.
type Translators =
    std::collections::BTreeMap<String, Result<Arc<commscraft_translate::Translator>, String>>;
static TRANSLATORS: Mutex<Translators> = Mutex::new(std::collections::BTreeMap::new());

/// Translate the captions into `to` ("en", "de"), or not (`None`).
pub fn set_translation(to: Option<&str>) {
    if let Ok(mut g) = TRANSLATE_TO.lock() {
        *g = to.map(str::to_string);
    }
}

/// The model directory of a language pair below the models' root (setup assistant).
fn translator(from: &str, to: &str) -> Result<Arc<commscraft_translate::Translator>, String> {
    let pair = format!("{from}-{to}");
    let mut g = TRANSLATORS
        .lock()
        .map_err(|_| "translation lock".to_string())?;
    if let Some(t) = g.get(&pair) {
        return t.clone();
    }
    let dir = crate::models::root()
        .ok_or("no data directory")?
        .join(format!("opus-mt-{pair}"));
    let t = if commscraft_translate::model_present(&dir) {
        commscraft_translate::Translator::load(&dir)
            .map(Arc::new)
            .map_err(|e| e.to_string())
    } else {
        Err(format!(
            "no translation model {from} to {to} (set it up in the setup assistant)"
        ))
    };
    g.insert(pair, t.clone());
    t
}

/// The caption with its translation below it ("» …"), when one is wanted and possible.
fn with_translation(text: String, from: Option<&str>) -> String {
    let to = TRANSLATE_TO.lock().ok().and_then(|g| g.clone());
    match (to, from) {
        (Some(to), Some(from)) if to != from => match translator(from, &to) {
            Ok(t) => match t.translate(&text) {
                Ok(tr) if !tr.is_empty() => format!("{text}\n» {tr}"),
                _ => text,
            },
            Err(e) => format!("{text}\n» ({e})"),
        },
        _ => text,
    }
}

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
    /// Fed with the own microphone: runs only while [`own`] is set.
    mine: bool,
    /// Captions of this call (or a notice when they cannot be made).
    out: Sender<Result<String, String>>,
}

impl Feed {
    /// `out` receives the captions (`Ok`) and, once, why there are none (`Err`).
    pub fn new(out: Sender<Result<String, String>>) -> Self {
        Feed {
            tx: None,
            mine: false,
            out,
        }
    }

    /// The feed of the own microphone (transcript only, never shown as a caption).
    pub fn own(out: Sender<Result<String, String>>) -> Self {
        Feed {
            tx: None,
            mine: true,
            out,
        }
    }

    /// One frame of what the speaker plays (the other side), at `rate` Hz.
    pub fn feed(&mut self, frame: &[i16], rate: u32) {
        if !enabled() || (self.mine && !own()) {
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
                Ok(mut t) => t
                    .transcribe(&utterance)
                    .map(|text| (text, t.last_language().map(str::to_string)))
                    .map_err(|e| e.to_string()),
                Err(_) => Err("captions model lock".into()),
            };
            let text = text.map(|(t, lang)| {
                if t.is_empty() {
                    t
                } else {
                    with_translation(t, lang.as_deref())
                }
            });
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
