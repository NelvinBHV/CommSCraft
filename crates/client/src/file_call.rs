//! Sending and receiving a file (1:1): the data stream (`CallMedia::prepare_data`, ICE over
//! TCP as for application sharing), the framing of the file in it (`commscraft_ft::frame`) and
//! the two sides' state machines (`commscraft_ft::transfer`); the control messages go through
//! the engine as INFO.
//!
//! A received file is written to a `.part` file in the download folder and gets its name only
//! when all offered octets arrived; the offered name is reduced to a plain file name (no
//! folders, no hidden files, no control characters) and never overwrites an existing file.

use std::fs::File;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use commscraft_call_media::{self as cm, CallMedia};
use commscraft_ft::{frame, transfer, FileInfo, Message};
use commscraft_sdp as sdp;

/// Longest wait for the peer's decision and the path (design: the Windows client lets an
/// offer wait as long as the conversation is open; we give up after ten minutes).
const DECISION_TIMEOUT_MS: u64 = 600_000;
/// Longest silence once the file goes (design).
const STALL_TIMEOUT_MS: u64 = 30_000;
/// The file goes out once the peer's first RTCP came in, or this long after our final offer
/// (design: the Windows viewer waits for RTCP, observed in the lab for RDP).
const PEER_WAIT_MS: u64 = 3_000;
/// We send more only while our TCP send buffer holds less than this (it drops at 64 KiB).
const MAX_BACKLOG: usize = 16 * 1024;
/// Octets read from the file per step (a few frames).
const CHUNK: usize = frame::MAX_PAYLOAD * 8;
/// Progress reports to the user interface at most this often.
const PROGRESS_EVERY_MS: u64 = 250;

pub enum ToFile {
    /// The data stream was answered (again, after the final offer).
    Start {
        data: Box<sdp::screen::NegotiatedRdp>,
        controlling: bool,
    },
    /// A control message of the peer.
    Control(Message),
    /// The user takes the offered file (receiver).
    Accept,
    /// The user declines the offer or stops the transfer.
    Cancel,
    Stop,
}

pub enum FromFile {
    /// Our data stream for the offer (sender) or the 200 OK (receiver).
    Ready(u32, Box<sdp::Local>),
    /// ICE chose the path (sender): the final offer.
    Selected(u32, Box<sdp::Local>),
    /// A control message to send.
    Control(u32, Message),
    /// Octets done of the file's size.
    Progress(u32, u64, u64),
    /// The received file is complete under this name.
    Saved(u32, PathBuf),
    Notice(u32, String),
    /// The transfer ended (the reason); the call is ended by the adapter.
    Ended(u32, String),
}

/// Which side we are.
pub enum Role {
    /// The file at this path.
    Send(PathBuf),
    /// Into this folder; the ID of the sender's offer.
    Receive(PathBuf, u32),
}

pub struct FileHandle {
    pub tx: Sender<ToFile>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `$XDG_DOWNLOAD_DIR/CommSCraft` (from `user-dirs.dirs`) or `~/Downloads/CommSCraft`;
/// `COMMSCRAFT_DOWNLOAD_DIR` for lab tests.
pub fn download_folder() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("COMMSCRAFT_DOWNLOAD_DIR") {
        return Some(PathBuf::from(d));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dir = std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR="))
                .map(|v| {
                    v.trim_matches('"')
                        .replace("$HOME", &home.to_string_lossy())
                })
        })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join("Downloads"));
    Some(dir.join("CommSCraft"))
}

/// The offered name as a plain file name: the last path element, without control characters,
/// leading dots or characters file systems refuse, at most 200 octets; "file" if nothing stays.
pub fn safe_name(offered: &str) -> String {
    let last = offered.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut name: String = last
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c))
        .collect();
    name = name.trim().trim_start_matches('.').trim().to_string();
    while name.len() > 200 {
        name.pop();
    }
    if name.is_empty() {
        "file".into()
    } else {
        name
    }
}

/// A free path for `name` in `dir`: `name`, else `stem (2).ext`, … (never overwrites).
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 2..1000 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} ({}){ext}", now_ms()))
}

pub fn spawn(
    id: u32,
    local_ip: IpAddr,
    sip_uri: String,
    file: FileInfo,
    role: Role,
    events: Sender<FromFile>,
) -> FileHandle {
    let (tx, rx) = mpsc::channel::<ToFile>();
    std::thread::spawn(move || {
        let why = run(id, local_ip, &sip_uri, file, role, &rx, &events);
        let _ = events.send(FromFile::Ended(id, why));
    });
    FileHandle { tx }
}

/// The side's state machine and file.
enum Side {
    Send {
        machine: transfer::Sender,
        source: File,
        started: bool,
        finished: bool,
    },
    Receive {
        machine: transfer::Receiver,
        dir: PathBuf,
        part: Option<(PathBuf, File)>,
        reader: frame::Reader,
    },
}

fn run(
    id: u32,
    local_ip: IpAddr,
    sip_uri: &str,
    file: FileInfo,
    role: Role,
    rx: &Receiver<ToFile>,
    events: &Sender<FromFile>,
) -> String {
    let size = file.size;
    let mut side = match role {
        Role::Send(path) => match File::open(&path) {
            Ok(source) => Side::Send {
                machine: transfer::Sender::new(file),
                source,
                started: false,
                finished: false,
            },
            Err(e) => return format!("cannot read the file: {e}"),
        },
        Role::Receive(dir, publish) => Side::Receive {
            machine: transfer::Receiver::new(file, publish),
            dir,
            part: None,
            reader: frame::Reader::new(),
        },
    };
    let mut media = match CallMedia::prepare_data(local_ip, now_ms()) {
        Ok(m) => m,
        Err(e) => return format!("data stream: {e}"),
    };
    let local = sdp::Local {
        key: Some(media.key().clone()),
        ..media.local_description()
    };
    let _ = events.send(FromFile::Ready(id, Box::new(local)));
    let control = |m: Vec<Message>| {
        for m in m {
            let _ = events.send(FromFile::Control(id, m));
        }
    };
    let begun = now_ms();
    let mut started_media = false;
    let mut controlling = false;
    let mut selected = false;
    let mut final_at: Option<u64> = None;
    let mut last_activity = begun;
    let mut last_progress = 0u64;
    let mut done_bytes = 0u64;
    let mut next_request = transfer::DOWNLOAD_REQUEST + 2;
    let why: String = 'run: loop {
        let now = now_ms();
        loop {
            let msg = match rx.try_recv() {
                Ok(m) => m,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break 'run "stopped".into(),
            };
            match msg {
                ToFile::Stop => break 'run "stopped".into(),
                ToFile::Start {
                    data,
                    controlling: c,
                } => {
                    if !started_media {
                        if let Err(e) = media.start_data(
                            data.remote_key.as_ref(),
                            &data.remote_ice,
                            data.remote_rtp,
                            c,
                            now,
                        ) {
                            break 'run format!("data stream: {e}");
                        }
                        media.set_data_abs_send_time(data.abs_send_time);
                        // The Windows clients' CNAME is their SIP URI (observed in the lab, RDP).
                        media.set_data_cname(sip_uri);
                        started_media = true;
                        controlling = c;
                    }
                }
                ToFile::Control(m) => {
                    last_activity = now;
                    match &mut side {
                        Side::Send { machine, .. } => control(machine.on_message(&m)),
                        Side::Receive { machine, .. } => control(machine.on_message(&m)),
                    }
                }
                ToFile::Accept => {
                    if let Side::Receive {
                        machine, dir, part, ..
                    } = &mut side
                    {
                        if part.is_none() {
                            let name = safe_name(&machine.file().name);
                            let opened = std::fs::create_dir_all(&*dir).and_then(|()| {
                                let p = free_path(dir, &format!("{name}.part"));
                                File::create(&p).map(|f| (p, f))
                            });
                            match opened {
                                Ok(pf) => *part = Some(pf),
                                Err(e) => {
                                    control(machine.decline());
                                    break 'run format!("cannot write the file: {e}");
                                }
                            }
                            last_activity = now;
                            control(machine.accept());
                        }
                    }
                }
                ToFile::Cancel => {
                    let m = match &mut side {
                        Side::Send { machine, .. } => {
                            next_request += 1;
                            machine.cancel(next_request)
                        }
                        Side::Receive { machine, .. } => machine.decline(),
                    };
                    control(m);
                    break 'run "cancelled".into();
                }
            }
        }
        for e in media.poll(now) {
            match e {
                cm::Event::Data(bytes) => {
                    if let Side::Receive {
                        machine,
                        reader,
                        part,
                        ..
                    } = &mut side
                    {
                        last_activity = now;
                        let frames = match reader.push(&bytes) {
                            Ok(f) => f,
                            Err(_) => break 'run "the data stream is malformed".into(),
                        };
                        for f in frames {
                            let (data, out) = machine.on_frame(f);
                            if let (false, Some((_, file))) = (data.is_empty(), part.as_mut()) {
                                if let Err(e) = file.write_all(&data) {
                                    break 'run format!("cannot write the file: {e}");
                                }
                            }
                            control(out);
                        }
                        done_bytes = machine.received();
                    }
                }
                cm::Event::Failed(why) => break 'run format!("data path: {why}"),
                cm::Event::PeerBye => {}
                cm::Event::Selected => {
                    selected = true;
                    // We offered (the sender): the final offer goes out now.
                    if controlling && final_at.is_none() {
                        final_at = Some(now);
                        if let Some(d) = media.final_description() {
                            let _ = events.send(FromFile::Selected(id, Box::new(d)));
                        }
                    }
                }
                cm::Event::Dtmf(_) | cm::Event::Video(_) => {}
            }
        }
        if media.data_broken() {
            break "data lost (the stream ends at a loss)".into();
        }
        match &mut side {
            Side::Send {
                machine,
                source,
                started,
                finished,
            } => {
                let peer_ready = media.data_peer_heard()
                    || final_at.is_some_and(|t| now.saturating_sub(t) > PEER_WAIT_MS);
                if let (Some(transfer), true, true, false) =
                    (machine.transfer(), selected, peer_ready, *finished)
                {
                    if !*started {
                        *started = true;
                        media.send_data(&frame::start(transfer), now);
                    }
                    let mut buf = vec![0u8; CHUNK];
                    while media.tcp_backlog() < MAX_BACKLOG && !*finished {
                        match source.read(&mut buf) {
                            Ok(0) => {
                                *finished = true;
                                media.send_data(&frame::end(transfer), now);
                            }
                            Ok(n) => {
                                for f in frame::data(buf.get(..n).unwrap_or_default()) {
                                    media.send_data(&f, now);
                                }
                                done_bytes = done_bytes.saturating_add(n as u64);
                                last_activity = now;
                            }
                            Err(e) => break 'run format!("cannot read the file: {e}"),
                        }
                    }
                    media.flush();
                }
                match machine.outcome() {
                    transfer::Outcome::Done => break "sent".into(),
                    transfer::Outcome::Cancelled => break "the receiver declined".into(),
                    transfer::Outcome::Failed(why) => break why.clone(),
                    transfer::Outcome::Running => {}
                }
            }
            Side::Receive { machine, part, .. } => match machine.outcome().clone() {
                transfer::Outcome::Done => {
                    if let Some((path, file)) = part.take() {
                        let _ = file.sync_all();
                        drop(file);
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .and_then(|n| n.strip_suffix(".part"))
                            .map(str::to_string)
                            .unwrap_or_else(|| "file".into());
                        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                        let target = free_path(&dir, &name);
                        match std::fs::rename(&path, &target) {
                            Ok(()) => {
                                let _ = events.send(FromFile::Saved(id, target));
                            }
                            Err(e) => break format!("cannot save the file: {e}"),
                        }
                    }
                    let _ = events.send(FromFile::Progress(id, size, size));
                    // The sender confirms and hangs up; we wait briefly for that.
                    let until = now_ms() + 5_000;
                    while now_ms() < until {
                        match rx.recv_timeout(Duration::from_millis(20)) {
                            Ok(ToFile::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            _ => {
                                media.poll(now_ms());
                            }
                        }
                    }
                    break "received".into();
                }
                transfer::Outcome::Cancelled => break "the sender stopped".into(),
                transfer::Outcome::Failed(why) => break why,
                transfer::Outcome::Running => {}
            },
        }
        if done_bytes > 0 && now.saturating_sub(last_progress) >= PROGRESS_EVERY_MS {
            last_progress = now;
            let _ = events.send(FromFile::Progress(id, done_bytes, size));
        }
        let waited = now.saturating_sub(last_activity);
        let transferring = done_bytes > 0;
        if (transferring && waited > STALL_TIMEOUT_MS)
            || (!transferring && now.saturating_sub(begun) > DECISION_TIMEOUT_MS)
        {
            break "the transfer stalled".into();
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    // An incomplete download is removed.
    if let Side::Receive {
        part: Some((path, file)),
        ..
    } = side
    {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    media.stop(now_ms());
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_names_become_plain_file_names() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\x\\Bericht.pdf"), "Bericht.pdf");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("a\u{0}b\nc.txt"), "abc.txt");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name(""), "file");
        assert!(safe_name(&"x".repeat(500)).len() <= 200);
    }

    #[test]
    fn existing_files_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("cs-ft-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.txt"), dir.join("a (2).txt"));
        assert_eq!(free_path(&dir, "b"), dir.join("b"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
