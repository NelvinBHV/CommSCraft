//! SDP bodies of offers and answers (MS-SDPEXT).
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = commscraft_sdp::parse(data);
});
