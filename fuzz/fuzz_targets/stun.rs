//! STUN and MS-TURN messages.
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = commscraft_stun::Message::decode(data);
});
