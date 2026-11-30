use super::*;

/// Recomputed: OpenAI's published filter bank for 80 mel bins (`mel_filters.npz` of
/// openai/whisper) was compared with ours on 2026-11-30 (whole table, largest difference
/// 1.9e-9, with the local test below); its value at row 0, bin 1 is 0.024862595. Spot checks:
/// row 0 starts at 0, the top row ends at 0 at 8 kHz, no weight is negative.
#[test]
fn mel_filters_match_librosa() {
    let f = mel::filters(16_000, 400, 80);
    assert_eq!(f.len(), 80 * 201);
    assert!(f[0].abs() < 1e-7);
    assert!((f[1] - 0.024_862_59).abs() < 1e-6, "{}", f[1]);
    // Row 79 lies at the top of the band: bin 200 (8 kHz) is the right foot, 0.
    assert!(f[79 * 201 + 200].abs() < 1e-7);
    assert!(f.iter().all(|w| *w >= 0.0));
}

/// The vocabulary of a small `tokenizer.json`: byte-level characters back to UTF-8 ("Ġ" is a
/// space, "Ã¼" the two bytes of "ü"), special tokens left out, languages found.
#[test]
fn vocabulary_decodes_byte_level_bpe() {
    let json = r#"{
        "model": {"vocab": {"Gr": 0, "Ã¼": 1, "ÃŁ": 2, "e": 3, "Ġam": 4, "!": 5}},
        "added_tokens": [
            {"id": 6, "content": "<|endoftext|>"},
            {"id": 7, "content": "<|de|>"},
            {"id": 8, "content": "<|en|>"},
            {"id": 9, "content": "<|transcribe|>"}
        ]
    }"#;
    let v = Vocabulary::from_json(json.as_bytes()).unwrap();
    assert_eq!(v.decode(&[0, 1, 2, 3, 4, 5, 6]), "Grüße am!");
    assert_eq!(v.id("<|de|>"), Some(7));
    let langs: Vec<u32> = v.language_ids().collect();
    assert_eq!(langs, vec![7, 8]);
    assert!(Vocabulary::from_json(b"{}").is_err());
    assert!(Vocabulary::from_json(b"not json").is_err());
}

/// Speech followed by a pause gives one utterance; silence gives none; a click is dropped;
/// 8 kHz audio comes out at 16 kHz.
#[test]
fn utterances_are_cut_at_pauses() {
    let tone = |n: usize, amp: f32, rate: usize| -> Vec<i16> {
        (0..n)
            .map(|i| {
                ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * amp * 32767.0)
                    as i16
            })
            .collect()
    };
    let mut s = Segmenter::new();
    // One second of silence: nothing.
    for _ in 0..50 {
        assert!(s.push(&vec![0i16; 320], 16_000).is_none());
    }
    // One second of "speech", then a pause.
    for _ in 0..50 {
        assert!(s.push(&tone(320, 0.3, 16_000), 16_000).is_none());
    }
    let mut got = None;
    for _ in 0..50 {
        if let Some(u) = s.push(&vec![0i16; 320], 16_000) {
            got = Some(u);
            break;
        }
    }
    let u = got.expect("an utterance after the pause");
    assert!(u.len() >= 16_000 && u.len() < 16_000 * 2);
    // A click of 100 ms: dropped.
    for _ in 0..5 {
        s.push(&tone(320, 0.3, 16_000), 16_000);
    }
    assert!((0..50).all(|_| s.push(&vec![0i16; 320], 16_000).is_none()));
    // 8 kHz: doubled.
    let mut s = Segmenter::new();
    for _ in 0..50 {
        s.push(&tone(160, 0.3, 8_000), 8_000);
    }
    let u = (0..50)
        .find_map(|_| s.push(&vec![0i16; 160], 8_000))
        .unwrap();
    assert!(u.len() >= 16_000);
    // Unknown rates: ignored.
    assert!(Segmenter::new().push(&[1, 2, 3], 44_100).is_none());
}

/// A long monologue is cut at the maximum length.
#[test]
fn long_speech_is_cut() {
    let mut s = Segmenter::new();
    let loud: Vec<i16> = (0..320)
        .map(|i| if i % 2 == 0 { 9000 } else { -9000 })
        .collect();
    let mut cuts = 0;
    for _ in 0..(MAX_SEGMENT_S * 50 * 2 + 10) {
        if s.push(&loud, 16_000).is_some() {
            cuts += 1;
        }
    }
    assert_eq!(cuts, 2);
}

/// Missing model files are an error, not a crash; the directory is found from XDG_DATA_HOME.
#[test]
fn missing_model() {
    let dir = std::env::temp_dir().join(format!("cc-captions-{}", std::process::id()));
    assert!(!model_present(&dir));
    assert!(matches!(
        Transcriber::load(&dir, Some("de")),
        Err(Error::Missing(_))
    ));
}

/// With a real model (`COMMSCRAFT_WHISPER_TEST_DIR` and a 16 kHz s16le file in
/// `COMMSCRAFT_WHISPER_TEST_PCM`), the speech comes out as text containing
/// `COMMSCRAFT_WHISPER_TEST_EXPECT` (case ignored). Skipped without them (the model is not in
/// the repository).
#[test]
fn transcribes_with_a_real_model() {
    let (Some(dir), Some(pcm), Some(expect)) = (
        std::env::var_os("COMMSCRAFT_WHISPER_TEST_DIR"),
        std::env::var_os("COMMSCRAFT_WHISPER_TEST_PCM"),
        std::env::var("COMMSCRAFT_WHISPER_TEST_EXPECT").ok(),
    ) else {
        return;
    };
    let lang = std::env::var("COMMSCRAFT_WHISPER_TEST_LANG").ok();
    let mut t = Transcriber::load(std::path::Path::new(&dir), lang.as_deref()).unwrap();
    let raw = std::fs::read(pcm).unwrap();
    let samples: Vec<f32> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect();
    let start = std::time::Instant::now();
    let text = t.transcribe(&samples).unwrap();
    eprintln!("transcribed in {:?}: {text}", start.elapsed());
    assert!(
        text.to_lowercase().contains(&expect.to_lowercase()),
        "{text}"
    );
}

/// Local check against the reference table (not in the repository): COMMSCRAFT_MEL_REFERENCE.
#[test]
fn mel_filters_against_reference_file() {
    let Some(p) = std::env::var_os("COMMSCRAFT_MEL_REFERENCE") else {
        return;
    };
    let raw = std::fs::read(p).unwrap();
    let reference: Vec<f32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let ours = mel::filters(16_000, 400, 80);
    let worst = ours
        .iter()
        .zip(&reference)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    eprintln!(
        "reference f[1] = {}, worst difference {worst}",
        reference[1]
    );
    assert!(worst < 1e-6, "{worst}");
}

/// Descriptions of sounds are not captions (tested-in-lab: "[Klicken]" for a click).
#[test]
fn sound_descriptions_are_dropped() {
    assert_eq!(without_annotations("[Klicken]"), "");
    assert_eq!(without_annotations(" (Lachen) "), "");
    assert_eq!(without_annotations("*Applaus*"), "");
    assert_eq!(without_annotations("[Musik] ."), "");
    assert_eq!(
        without_annotations("Guten Morgen [Husten] , alle zusammen!"),
        "Guten Morgen, alle zusammen!"
    );
    assert_eq!(
        without_annotations("Kannst du mir mal sagen, was ich spreche?"),
        "Kannst du mir mal sagen, was ich spreche?"
    );
    // Unclosed brackets stay as they are.
    assert_eq!(
        without_annotations("Punkt (a ist offen"),
        "Punkt (a ist offen"
    );
}
