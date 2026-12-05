use super::*;

/// A small unigram vocabulary: the cut with the highest score wins, words get "▁", unknown
/// characters become one unknown token, decoding restores the spaces.
#[test]
fn unigram_cuts_by_score() {
    let json = r#"{
        "model": {"type": "Unigram", "unk_id": 1, "vocab": [
            ["</s>", 0.0], ["<unk>", 0.0], ["▁Gu", -5.0], ["ten", -5.0], ["▁Guten", -3.0],
            ["▁Morgen", -2.0], ["▁M", -4.0], ["orgen", -4.0], ["!", -1.0], ["▁", -6.0]
        ]},
        "added_tokens": [{"id": 0, "content": "</s>"}, {"id": 1, "content": "<unk>"}]
    }"#;
    let t = Unigram::from_json(json.as_bytes()).unwrap();
    // "▁Guten" (-3) beats "▁Gu"+"ten" (-10); "▁Morgen" (-2) beats "▁M"+"orgen" (-8).
    assert_eq!(t.encode("Guten Morgen!"), vec![4, 5, 8]);
    assert_eq!(t.decode(&[4, 5, 8, 0]), "Guten Morgen!");
    // Unknown characters: one unknown token for the run.
    assert_eq!(t.encode("Morgen ßß"), vec![5, 9, 1]);
    assert!(t.encode("   ").is_empty());
    assert!(Unigram::from_json(br#"{"model": {"type": "BPE"}}"#).is_err());
}

/// Missing model files are an error, not a crash.
#[test]
fn missing_model() {
    let dir = std::env::temp_dir().join(format!("cc-translate-{}", std::process::id()));
    assert!(!model_present(&dir));
    assert!(matches!(Translator::load(&dir), Err(Error::Missing(_))));
}

/// With a real model (`COMMSCRAFT_MT_TEST_DIR`), `COMMSCRAFT_MT_TEST_TEXT` translates into text
/// containing `COMMSCRAFT_MT_TEST_EXPECT` (case ignored). Skipped without them.
#[test]
fn translates_with_a_real_model() {
    let (Some(dir), Some(text), Some(expect)) = (
        std::env::var_os("COMMSCRAFT_MT_TEST_DIR"),
        std::env::var("COMMSCRAFT_MT_TEST_TEXT").ok(),
        std::env::var("COMMSCRAFT_MT_TEST_EXPECT").ok(),
    ) else {
        return;
    };
    let mut t = Translator::load(std::path::Path::new(&dir)).unwrap();
    let start = std::time::Instant::now();
    let out = t.translate(&text).unwrap();
    eprintln!("translated in {:?}: {out}", start.elapsed());
    assert!(out.to_lowercase().contains(&expect.to_lowercase()), "{out}");
}

/// Captions are translated sentence by sentence.
#[test]
fn sentences_are_cut() {
    assert_eq!(
        sentences("Kannst du mir sagen, was ich spreche? Dies ist ein Test. Gut"),
        vec![
            "Kannst du mir sagen, was ich spreche?",
            "Dies ist ein Test.",
            "Gut"
        ]
    );
    assert_eq!(
        sentences("Version 0.92 ist da."),
        vec!["Version 0.92 ist da."]
    );
    assert!(sentences("  ").is_empty());
}

/// The best token never is the start/padding token; without logits it is the end of sentence.
#[test]
fn best_token() {
    assert_eq!(best_of(&[0.1, 0.9, 0.5], 0, 2), 1);
    assert_eq!(best_of(&[0.1, 0.2, 0.9], 0, 2), 1);
    assert_eq!(best_of(&[], 7, 2), 7);
}
