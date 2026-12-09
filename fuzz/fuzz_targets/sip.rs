//! SIP messages as they come from the network (RFC 3261, bounded parser).
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = commscraft_sip_msg::parse(data, &commscraft_sip_msg::Limits::default());
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = commscraft_sip_msg::parse_name_addr(s);
    }
});
