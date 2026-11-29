//! Prints the desktop's audio devices: kind, label and the ALSA name CommSCraft would open.
fn main() {
    match commscraft_audio_devices::list() {
        Ok(list) => {
            for d in list {
                println!("{:?}\t{}\t{}", d.kind, d.label, d.alsa_name());
            }
        }
        Err(e) => eprintln!("{e:?}"),
    }
}
