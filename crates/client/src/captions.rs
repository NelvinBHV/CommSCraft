//! Live captions of a call (MCE-04, local): what the other side says, written out on this
//! device with Whisper (`commscraft-captions`). The interfaces switch captions on or off for the
//! process; each call's media thread feeds its playout into a [`Feed`], which hands utterances
//! to a captioning thread. One model is loaded per process, on first use, and kept.
//!
//! Nothing is sent or stored: the text goes to the interface only. Without the model files the
//! call says once where they belong.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};

use commscraft_captions::{model_dir, model_present, Segmenter, Transcriber};

static ENABLED: AtomicBool = AtomicBool::new(false);
/// The own microphone is transcribed as well (only while a transcript with everyone's consent
/// runs, owner decision of 2026-12-01).
static OWN: AtomicBool = AtomicBool::new(false);
/// Raised whenever captions or the own microphone are switched off: a captioning thread started
/// before stops at its next utterance and drops what is still queued, so nothing said before
/// the switch is transcribed afterwards (issue #318).
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Transcribe the own microphone too (for the transcript).
pub fn set_own(on: bool) {
    if !on {
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
    OWN.store(on, Ordering::SeqCst);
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
        // Checked against the manifest before it is parsed (issue #316).
        crate::models::verify(&format!("opus-mt-{pair}"))
            .and_then(|()| commscraft_translate::Translator::load(&dir).map_err(|e| e.to_string()))
            .map(Arc::new)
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
    if !on {
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
    ENABLED.store(on, Ordering::SeqCst);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The language of the captions (`None`: detected per utterance). Takes effect for a model
/// loaded afterwards.
pub fn set_language(l: Option<&str>) {
    let new = l.map(str::to_string);
    // LANGUAGE is released before MODEL is taken: the two are never held together, in either
    // order (issue #317: `model()` takes MODEL first).
    let changed = match LANGUAGE.lock() {
        Ok(mut g) if *g != new => {
            *g = new;
            true
        }
        _ => false,
    };
    if changed {
        // Loaded again with the new language on the next use.
        if let Ok(mut m) = MODEL.lock() {
            *m = None;
        }
    }
}

/// Whether the model files are in place (for the interface's "unavailable" state).
pub fn available() -> bool {
    model_dir().is_some_and(|d| model_present(&d))
}

fn model() -> Result<Arc<Mutex<Transcriber>>, String> {
    // The language is read before MODEL is taken, never while holding it (issue #317).
    let lang = LANGUAGE.lock().ok().and_then(|l| l.clone());
    let mut g = MODEL
        .lock()
        .map_err(|_| "captions model lock".to_string())?;
    if let Some(m) = g.as_ref() {
        return m.clone();
    }
    let dir = model_dir().ok_or("no data directory")?;
    let loaded = if model_present(&dir) {
        // The model the setup assistant installed is checked against the manifest before it
        // is parsed (issue #316); a directory given in COMMSCRAFT_WHISPER_DIR is the user's own
        // choice for diagnostics and is loaded as it is.
        let checked = if std::env::var_os("COMMSCRAFT_WHISPER_DIR").is_some() {
            Ok(())
        } else {
            crate::models::verify("whisper")
        };
        checked
            .and_then(|()| Transcriber::load(&dir, lang.as_deref()).map_err(|e| e.to_string()))
            .map(|t| Arc::new(Mutex::new(t)))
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
            let live = Live {
                generation: GENERATION.load(Ordering::SeqCst),
                mine: self.mine,
            };
            if std::thread::Builder::new()
                .name("captions".into())
                .spawn(move || run(rx, out, live))
                .is_ok()
            {
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx {
            // A full queue (the CPU is behind): the frame is dropped. A thread that stopped
            // (switched off meanwhile) is replaced with the next frame.
            if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send((frame.to_vec(), rate)) {
                self.tx = None;
            }
        }
    }
}

/// What a captioning thread was started for: it works only while that still holds.
#[derive(Clone, Copy)]
struct Live {
    generation: u64,
    mine: bool,
}

impl Live {
    /// Captions (and, for the own microphone, the transcript) are still on and were not
    /// switched off since the thread started.
    fn holds(self) -> bool {
        GENERATION.load(Ordering::SeqCst) == self.generation && enabled() && (!self.mine || own())
    }
}

fn run(rx: Receiver<(Vec<i16>, u32)>, out: Sender<Result<String, String>>, live: Live) {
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
        if !live.holds() {
            // Switched off: what is still queued is dropped, not transcribed (issue #318).
            return;
        }
        if let Some(utterance) = seg.push(&frame, rate) {
            let started = std::time::Instant::now();
            let spoken_ms = utterance.len() / 16;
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
            // Diagnosis of slow captions (I-21): speech length and the time to write it out.
            if std::env::var_os("COMMSCRAFT_VERBOSE").is_some() {
                eprintln!(
                    "captions: {spoken_ms} ms of speech written out in {} ms",
                    started.elapsed().as_millis()
                );
            }
            if !live.holds() {
                // Switched off while this utterance was transcribed: it is not handed on.
                return;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// The switches are process-wide: these tests run one after the other.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn switching_off_ends_a_running_thread_for_good() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_enabled(true);
        let live = Live {
            generation: GENERATION.load(Ordering::SeqCst),
            mine: false,
        };
        assert!(live.holds());
        set_enabled(false);
        assert!(!live.holds());
        // Switched on again: the old thread stays stopped (its queue is not transcribed).
        set_enabled(true);
        assert!(!live.holds());
        set_enabled(false);
    }

    #[test]
    fn the_own_microphone_stops_with_the_transcript() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_enabled(true);
        set_own(true);
        let generation = GENERATION.load(Ordering::SeqCst);
        let mine = Live {
            generation,
            mine: true,
        };
        assert!(mine.holds());
        set_own(false);
        assert!(!mine.holds());
        set_own(true);
        assert!(!mine.holds());
        set_own(false);
        set_enabled(false);
    }

    #[test]
    fn a_switched_off_thread_drops_its_queue() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        set_enabled(true);
        let live = Live {
            generation: GENERATION.load(Ordering::SeqCst),
            mine: false,
        };
        set_enabled(false);
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        for _ in 0..QUEUE {
            let _ = tx.try_send((vec![1000i16; 320], 16_000));
        }
        let (out_tx, out_rx) = mpsc::channel();
        // The model may be missing here: then the thread reports that once; either way no
        // caption comes out of the queued speech.
        let t = std::thread::spawn(move || run(rx, out_tx, live));
        drop(tx);
        assert!(t.join().is_ok());
        assert!(out_rx.try_iter().all(|r| r.is_err()));
    }

    #[test]
    fn language_changes_and_model_loads_do_not_deadlock() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (done_tx, done_rx) = mpsc::channel();
        let a = done_tx.clone();
        std::thread::spawn(move || {
            for i in 0..400 {
                set_language(if i % 2 == 0 { Some("de") } else { Some("en") });
            }
            let _ = a.send(());
        });
        std::thread::spawn(move || {
            for _ in 0..400 {
                // Without model files this fails fast, taking the same locks as a real load.
                let _ = model();
            }
            let _ = done_tx.send(());
        });
        for _ in 0..2 {
            assert!(done_rx.recv_timeout(Duration::from_secs(60)).is_ok());
        }
        set_language(None);
    }
}
