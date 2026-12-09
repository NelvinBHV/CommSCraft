//! MS-PSOM frames, records and operations from the web conferencing server.
#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = commscraft_psom::RpcCall::decode(data);
    let _ = commscraft_psom::wire::Record::decode(data);
    let _ = commscraft_psom::wire::Op::decode(data);
});
