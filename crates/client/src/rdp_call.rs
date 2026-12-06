//! Viewing a window shared over RDP (function 43): the data stream of application sharing
//! (`CallMedia::prepare_data`, MS-RTASPF over ICE-TCP), the RDP viewer (`commscraft-rdp-view`)
//! and the window (the video window's helper process in its raw mode).
//!
//! The RDP bytes are decoded here, in memory-safe Rust with panics of the decoder caught by the
//! adapter; the pictures go to the sandboxed window process, scaled down to what it shows.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use commscraft_call_media::{self as cm, CallMedia};
use commscraft_rdp_view as rv;
/// The mouse buttons of the shared screen.
pub use commscraft_rdp_view::Button;
use commscraft_sdp as sdp;

use crate::video_call::FromVideo;

/// Longest wait for the sharer's first bytes once the path is up (design).
const START_TIMEOUT_MS: u64 = 20_000;
/// Most pictures per second sent to the window (design: window contents change slowly).
const MAX_FPS: u64 = 15;

pub enum ToRdp {
    /// The answered RDP stream: start ICE and the viewer.
    Start {
        rdp: Box<sdp::screen::NegotiatedRdp>,
        controlling: bool,
    },
    /// Ask the sharer for control (`true`) or give it back ([MS-RDPEMC] §2.2.4.3).
    Control(bool),
    /// Mouse and keyboard for the shared screen; sent only while we have control.
    Input(Vec<RemoteInput>),
    Stop,
}

/// Input for the shared screen; positions as fractions of the picture (0 … 1), mapped here to
/// the sharer's screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RemoteInput {
    Move {
        x: f32,
        y: f32,
    },
    Button {
        x: f32,
        y: f32,
        button: rv::Button,
        down: bool,
    },
    Wheel {
        x: f32,
        y: f32,
        delta: i16,
    },
    Key {
        scancode: u8,
        extended: bool,
        down: bool,
    },
    Unicode {
        unit: u16,
        down: bool,
    },
}

/// Most input events taken at once (design).
const MAX_INPUT: usize = 256;

/// A fraction of the picture as a position on the sharer's screen.
fn on_screen(f: f32, side: u16) -> u16 {
    let f = if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let max = f32::from(side.saturating_sub(1));
    // In range by the clamp above; `as` saturates in any case.
    (f * max).round() as u16
}

fn to_viewer(e: RemoteInput, w: u16, h: u16) -> rv::UserInput {
    match e {
        RemoteInput::Move { x, y } => rv::UserInput::Move {
            x: on_screen(x, w),
            y: on_screen(y, h),
        },
        RemoteInput::Button { x, y, button, down } => rv::UserInput::Button {
            x: on_screen(x, w),
            y: on_screen(y, h),
            button,
            down,
        },
        RemoteInput::Wheel { x, y, delta } => rv::UserInput::Wheel {
            x: on_screen(x, w),
            y: on_screen(y, h),
            delta,
        },
        RemoteInput::Key {
            scancode,
            extended,
            down,
        } => rv::UserInput::Key {
            scancode,
            extended,
            down,
        },
        RemoteInput::Unicode { unit, down } => rv::UserInput::Unicode { unit, down },
    }
}

pub enum FromRdp {
    /// Our data stream for the 200 OK (or, in a meeting, the offer).
    Ready(u32, Box<sdp::Local>),
    /// ICE chose the path and we offered (a meeting): the final offer (IC-07).
    Selected(u32, Box<sdp::Local>),
    Notice(u32, String),
    /// We may (or may no longer) use mouse and keyboard on the shared screen.
    Control(u32, bool),
    /// The sharer answered a control request without granting it (its reason code).
    ControlRefused(u32, u32),
    /// The viewing ended (the reason).
    Ended(u32, String),
}

pub struct RdpHandle {
    pub tx: Sender<ToRdp>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub fn spawn(
    id: u32,
    local_ip: IpAddr,
    sip_uri: String,
    events: Sender<FromRdp>,
    window_events: Sender<FromVideo>,
) -> RdpHandle {
    let (tx, rx) = mpsc::channel::<ToRdp>();
    std::thread::spawn(move || {
        let why = run(id, local_ip, sip_uri, &rx, &events, window_events);
        let _ = events.send(FromRdp::Ended(id, why));
    });
    RdpHandle { tx }
}

fn run(
    id: u32,
    local_ip: IpAddr,
    sip_uri: String,
    rx: &Receiver<ToRdp>,
    events: &Sender<FromRdp>,
    window_events: Sender<FromVideo>,
) -> String {
    let mut media = match CallMedia::prepare_data(local_ip, now_ms()) {
        Ok(m) => m,
        Err(e) => return format!("data stream: {e}"),
    };
    let local = sdp::Local {
        key: Some(media.key().clone()),
        ..media.local_description()
    };
    let _ = events.send(FromRdp::Ready(id, Box::new(local)));
    let (rdp, controlling) = loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(ToRdp::Start { rdp, controlling }) => break (rdp, controlling),
            // Not viewing yet: nothing to control.
            Ok(ToRdp::Control(_) | ToRdp::Input(_)) => {}
            Ok(ToRdp::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                media.stop(now_ms());
                return "stopped".into();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                media.poll(now_ms());
            }
        }
    };
    if let Err(e) = media.start_data(
        rdp.remote_key.as_ref(),
        &rdp.remote_ice,
        rdp.remote_rtp,
        controlling,
        now_ms(),
    ) {
        return format!("data stream: {e}");
    }
    media.set_data_abs_send_time(rdp.abs_send_time);
    // The Windows clients' CNAME is their SIP URI (observed in the lab).
    media.set_data_cname(&sip_uri);
    let (mut viewer, first) = match rv::Viewer::new(rv::Config {
        width: 1920,
        height: 1080,
        client_name: "commscraft".into(),
        sip_uri,
    }) {
        Ok(v) => v,
        Err(e) => return format!("RDP: {e:?}"),
    };
    let mut first = Some(first);
    let started = now_ms();
    let stop = Arc::new(AtomicBool::new(false));
    let (pictures, window_rx) = mpsc::sync_channel::<Vec<u8>>(2);
    let mut window = Some((window_rx, window_events));
    let mut dirty = false;
    let mut last_picture = 0u64;
    let mut selected = false;
    let mut final_answer = false;
    let mut final_sent = false;
    let why = 'session: loop {
        let now = now_ms();
        match rx.try_recv() {
            Ok(ToRdp::Stop) | Err(mpsc::TryRecvError::Disconnected) => break "stopped".into(),
            // The sharer's final offer (re-INVITE after ICE) was answered.
            Ok(ToRdp::Start { .. }) => final_answer = true,
            Ok(ToRdp::Control(on)) => match viewer.request_control(on) {
                Ok(b) => media.send_data(&b, now),
                Err(e) => {
                    let _ = events.send(FromRdp::Notice(id, format!("control: {e:?}")));
                }
            },
            Ok(ToRdp::Input(list)) => {
                if let Some((w, h, _)) = viewer.image() {
                    let list: Vec<rv::UserInput> = list
                        .into_iter()
                        .take(MAX_INPUT)
                        .map(|e| to_viewer(e, w, h))
                        .collect();
                    match viewer.input(&list) {
                        Ok(frames) => {
                            for f in frames {
                                media.send_data(&f, now);
                            }
                        }
                        Err(e) => break format!("RDP: {e:?}"),
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        for e in media.poll(now) {
            match e {
                cm::Event::Data(bytes) => match viewer.on_bytes(&bytes) {
                    Ok(out) => {
                        for o in out {
                            match o {
                                rv::Event::Send(b) => media.send_data(&b, now),
                                rv::Event::Active { width, height } => {
                                    let _ = events.send(FromRdp::Notice(
                                        id,
                                        format!("viewing the shared window ({width}x{height})"),
                                    ));
                                    if let Some((rx, ev)) = window.take() {
                                        crate::video_window::spawn_raw(rx, stop.clone(), ev, id);
                                    }
                                }
                                rv::Event::Updated { .. } => dirty = true,
                                rv::Event::Control(on) => {
                                    let _ = events.send(FromRdp::Control(id, on));
                                }
                                // A grant shows as the control level (MAY_INTERACT); an answer
                                // while we have none is a refusal.
                                rv::Event::ControlAnswer(reason) => {
                                    if !viewer.has_control() {
                                        let _ = events.send(FromRdp::ControlRefused(id, reason));
                                    }
                                }
                                rv::Event::Ended(why) => break 'session format!("ended ({why})"),
                            }
                        }
                    }
                    Err(e) => break 'session format!("RDP: {e:?}"),
                },
                cm::Event::Failed(why) => break 'session format!("data path: {why}"),
                cm::Event::PeerBye => break 'session "the sharer stopped".into(),
                cm::Event::Selected => {
                    selected = true;
                    // We offered (a meeting's MCU): the final offer goes out now.
                    if controlling && !final_sent {
                        final_sent = true;
                        if let Some(d) = media.final_description() {
                            let _ = events.send(FromRdp::Selected(id, Box::new(d)));
                        }
                    }
                }
                cm::Event::Dtmf(_) | cm::Event::Video(_) => {}
            }
        }
        if media.data_broken() {
            break "data lost (MS-RTASPF: the stream ends at a loss)".into();
        }
        // The first RDP bytes once ICE selected the path, the peer's first RTCP came in (as the
        // Windows viewer does it, observed in the lab) and, when we answered, the sharer's final
        // offer was answered too (observed in the lab); when we offered, our final offer went out.
        if first.is_some()
            && selected
            && media.data_peer_heard()
            && (final_answer || (controlling && final_sent))
        {
            if let Some(b) = first.take() {
                media.send_data(&b, now);
            }
        }
        if !viewer.active() && now.saturating_sub(started) > START_TIMEOUT_MS {
            break "the shared window did not start".into();
        }
        if dirty && now.saturating_sub(last_picture) >= 1000 / MAX_FPS {
            if let Some((w, h, px)) = viewer
                .image()
                .and_then(|(w, h, rgba)| crate::video_window::scaled_bgrx(w, h, rgba))
            {
                // A full queue: this picture is dropped, a newer one follows.
                let _ = pictures.try_send(crate::video_window::raw_unit(w, h, &px));
            }
            dirty = false;
            last_picture = now;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    stop.store(true, Ordering::Relaxed);
    media.stop(now_ms());
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Picture fractions land on the sharer's screen, also at the edges and for odd values.
    #[test]
    fn positions_map_to_the_shared_screen() {
        assert_eq!(on_screen(0.0, 800), 0);
        assert_eq!(on_screen(1.0, 800), 799);
        assert_eq!(on_screen(0.5, 801), 400);
        assert_eq!(on_screen(-3.0, 800), 0);
        assert_eq!(on_screen(7.0, 800), 799);
        assert_eq!(on_screen(f32::NAN, 800), 0);
        assert_eq!(on_screen(0.5, 0), 0);
    }
}
