//! XML protocol documents (no DTD, no external entities, bounded).
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = commscraft_xml::parse(s, &commscraft_xml::Limits::default());
    }
});
