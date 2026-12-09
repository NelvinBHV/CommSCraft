//! RTP packets, RTCP compounds and RTCP feedback.
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = commscraft_rtp::parse(data);
    let _ = commscraft_rtp::parse_rtcp(data);
    let _ = commscraft_rtp::feedback::parse(data);
});
