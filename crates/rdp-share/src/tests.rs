use super::*;
use commscraft_rdp_view::{Config as ViewerConfig, Event as ViewerEvent, UserInput, Viewer};

const W: u16 = 202;
const H: u16 = 130;

fn sharer() -> Sharer {
    Sharer::new(Config {
        width: W,
        height: H,
        viewer_uri: "sip:mara@beispiel.invalid".into(),
    })
    .unwrap()
}

fn viewer() -> (Viewer, Vec<u8>) {
    Viewer::new(ViewerConfig {
        width: 1280,
        height: 720,
        sip_uri: "sip:mara@beispiel.invalid".into(),
        client_name: "mara-pc".into(),
    })
    .unwrap()
}

/// Both sides wired together: what one sends, the other takes, until nothing moves.
struct Pair {
    s: Sharer,
    v: Viewer,
    to_sharer: Vec<u8>,
    to_viewer: Vec<u8>,
    sharer_events: Vec<Event>,
    viewer_events: Vec<ViewerEvent>,
}

impl Pair {
    fn new() -> Pair {
        let (v, first) = viewer();
        let mut p = Pair {
            s: sharer(),
            v,
            to_sharer: first,
            to_viewer: Vec::new(),
            sharer_events: Vec::new(),
            viewer_events: Vec::new(),
        };
        p.pump();
        p
    }

    fn pump(&mut self) {
        for _ in 0..100 {
            if self.to_sharer.is_empty() && self.to_viewer.is_empty() {
                return;
            }
            let bytes = std::mem::take(&mut self.to_sharer);
            for e in self.s.on_bytes(&bytes).unwrap() {
                match e {
                    Event::Send(b) => self.to_viewer.extend(b),
                    other => self.sharer_events.push(other),
                }
            }
            let bytes = std::mem::take(&mut self.to_viewer);
            for e in self.v.on_bytes(&bytes).unwrap() {
                match e {
                    ViewerEvent::Send(b) => self.to_sharer.extend(b),
                    other => self.viewer_events.push(other),
                }
            }
        }
        panic!("the two sides did not settle");
    }

    fn deliver(&mut self, messages: Vec<Vec<u8>>) {
        for m in messages {
            self.to_viewer.extend(m);
        }
        self.pump();
    }
}

/// A test picture: a gradient with the given offset, BGRx.
fn picture(shift: u8) -> Vec<u8> {
    let mut b = Vec::new();
    for y in 0..usize::from(H) {
        for x in 0..usize::from(W) {
            b.extend_from_slice(&[(x as u8).wrapping_add(shift), y as u8, 0x40, 0]);
        }
    }
    b
}

#[test]
fn our_viewer_connects_and_sees_the_shared_screen() {
    let mut p = Pair::new();
    assert!(p.s.active());
    assert!(p.v.active());
    assert!(p.sharer_events.contains(&Event::Active));
    assert!(p.viewer_events.contains(&ViewerEvent::Active {
        width: W,
        height: H
    }));
    // Our entry arrived: the viewer knows its participant ID, without control.
    assert!(!p.v.has_control());
    // Our viewer joins the dynamic channels and takes the graphics pipeline, as the Windows
    // viewer does: the screen goes out over it, not as bitmap updates.
    assert!(p.s.graphics_pipeline());

    let first =
        p.s.frame(&picture(0), W, H, usize::from(W) * 4, Format::Bgrx)
            .unwrap();
    // The whole picture the first time.
    assert!(!first.is_empty());
    p.deliver(first);
    let (w, h, rgba) = p.v.image().unwrap();
    assert_eq!((w, h), (W, H));
    // Pixel (201, 129): BGRx (201, 129, 0x40) → RGBA (0x40, 129, 201).
    let at = (129 * usize::from(W) + 201) * 4;
    assert_eq!(&rgba[at..at + 3], &[0x40, 129, 201]);

    // The same picture again: nothing to send.
    assert!(p
        .s
        .frame(&picture(0), W, H, usize::from(W) * 4, Format::Bgrx)
        .unwrap()
        .is_empty());
    // One pixel changed: one frame of the pipeline.
    let mut changed = picture(0);
    changed[0] = 0xff;
    let one =
        p.s.frame(&changed, W, H, usize::from(W) * 4, Format::Bgrx)
            .unwrap();
    assert_eq!(one.len(), 1);
    p.deliver(one);
    assert_eq!(p.v.image().unwrap().2[2], 0xff);
}

#[test]
fn control_is_asked_for_granted_used_and_given_back() {
    let mut p = Pair::new();
    let first =
        p.s.frame(&picture(0), W, H, usize::from(W) * 4, Format::Bgrx)
            .unwrap();
    p.deliver(first);
    let click = [
        UserInput::Move { x: 10, y: 20 },
        UserInput::Button {
            x: 10,
            y: 20,
            button: Button::Left,
            down: true,
        },
    ];
    // The viewer asks; nothing is granted yet.
    let ask = p.v.request_control(true).unwrap();
    p.to_sharer.extend(ask);
    p.pump();
    assert!(p.sharer_events.contains(&Event::ControlRequest(true)));
    assert!(!p.s.has_control());

    // Refused: the viewer hears the answer and stays without control.
    let (messages, events) = p.s.answer_control(false).unwrap();
    assert!(events.is_empty());
    p.deliver(messages);
    assert!(p.viewer_events.contains(&ViewerEvent::ControlAnswer(0)));
    assert!(!p.v.has_control());

    // Asked again and granted.
    p.sharer_events.clear();
    let ask = p.v.request_control(true).unwrap();
    p.to_sharer.extend(ask);
    p.pump();
    assert!(p.sharer_events.contains(&Event::ControlRequest(true)));
    let (messages, events) = p.s.answer_control(true).unwrap();
    assert_eq!(events, vec![Event::Control(true)]);
    p.deliver(messages);
    assert!(p.v.has_control());
    assert!(p.viewer_events.contains(&ViewerEvent::Control(true)));

    // Input reaches the sharer, kept on the screen.
    p.sharer_events.clear();
    for b in p.v.input(&click).unwrap() {
        p.to_sharer.extend(b);
    }
    for b in
        p.v.input(&[
            UserInput::Key {
                scancode: 0x1e,
                extended: false,
                down: true,
            },
            UserInput::Unicode {
                unit: u16::from(b'x'),
                down: false,
            },
            UserInput::Wheel {
                x: 5,
                y: 5,
                delta: -120,
            },
        ])
        .unwrap()
    {
        p.to_sharer.extend(b);
    }
    p.pump();
    let input: Vec<RemoteInput> = p
        .sharer_events
        .iter()
        .filter_map(|e| match e {
            Event::Input(i) => Some(i.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(input.contains(&RemoteInput::Move { x: 10, y: 20 }));
    assert!(input.contains(&RemoteInput::Button {
        x: 10,
        y: 20,
        button: Button::Left,
        down: true
    }));
    assert!(input.contains(&RemoteInput::Key {
        scancode: 0x1e,
        extended: false,
        down: true
    }));
    assert!(input.contains(&RemoteInput::Unicode {
        unit: u16::from(b'x'),
        down: false
    }));
    assert!(input
        .iter()
        .any(|i| matches!(i, RemoteInput::Wheel { delta, horizontal: false, .. } if *delta < 0)));

    // The viewer gives control back: taken at once, input no longer passes.
    p.sharer_events.clear();
    let back = p.v.request_control(false).unwrap();
    p.to_sharer.extend(back);
    p.pump();
    assert!(p.sharer_events.contains(&Event::Control(false)));
    assert!(!p.s.has_control());
    assert!(!p.v.has_control());
}

#[test]
fn input_before_control_is_dropped_and_control_can_be_given_and_taken() {
    let mut p = Pair::new();
    // A viewer that sends input without control (a hostile one): forged fast-path input.
    let forged = ironrdp_core::encode_vec(&FastPathInput::single(
        FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x1e),
    ))
    .unwrap();
    let out = p.s.on_bytes(&forged).unwrap();
    assert!(out.is_empty(), "no input without control: {out:?}");

    // The user gives control without a request, then takes it back.
    let give = p.s.give_control(true).unwrap();
    p.deliver(give);
    assert!(p.v.has_control());
    let out = p.s.on_bytes(&forged).unwrap();
    assert_eq!(
        out,
        vec![Event::Input(vec![RemoteInput::Key {
            scancode: 0x1e,
            extended: false,
            down: true
        }])]
    );
    let take = p.s.give_control(false).unwrap();
    p.deliver(take);
    assert!(!p.v.has_control());
    assert!(p.s.on_bytes(&forged).unwrap().is_empty());
}

#[test]
fn broken_input_ends_the_session() {
    let mut s = sharer();
    assert!(s
        .on_bytes(&[0x03, 0x00, 0x00, 0x08, 0xff, 0xff, 0xff, 0xff])
        .is_err());
    assert!(!s.active());
    // Nothing more is taken afterwards.
    assert!(s.on_bytes(&[0x03]).unwrap().is_empty());
    // Too large a PDU.
    let mut s = sharer();
    let mut big = vec![0x03, 0x00, 0xff, 0xff];
    big.resize(70_000, 0);
    assert!(s.on_bytes(&big).is_err());
    // Fast-path before activation.
    let mut s = sharer();
    let forged = ironrdp_core::encode_vec(&FastPathInput::single(
        FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x1e),
    ))
    .unwrap();
    assert!(s.on_bytes(&forged).is_err());
}

#[test]
fn frames_of_the_wrong_size_or_too_short_are_refused() {
    let mut p = Pair::new();
    let row = usize::from(W) * 4;
    assert_eq!(
        p.s.frame(&picture(0), W - 1, H, row, Format::Bgrx),
        Err(FrameError::Size)
    );
    assert_eq!(
        p.s.frame(&picture(0)[..100], W, H, row, Format::Bgrx),
        Err(FrameError::Buffer)
    );
    assert_eq!(
        p.s.frame(&picture(0), W, H, row - 4, Format::Bgrx),
        Err(FrameError::Buffer)
    );
    // A stride with padding is taken.
    let mut padded = Vec::new();
    for line in picture(3).chunks(row) {
        padded.extend_from_slice(line);
        padded.extend_from_slice(&[0; 16]);
    }
    let out = p.s.frame(&padded, W, H, row + 16, Format::Rgbx).unwrap();
    p.deliver(out);
    // RGBx (3, 0, 0x40) at (0, 0) stays RGBA (3, 0, 0x40).
    assert_eq!(&p.v.image().unwrap().2[..3], &[3, 0, 0x40]);
}

/// Whether `needle` occurs in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn participant_entries_and_answers_follow_the_windows_sharer() {
    // A connected session, so the answers go out on `encomsp`.
    let mut p = Pair::new();
    let s = &mut p.s;
    // The flags field of a Participant-Created PDU (§2.2.4.1) at octet 12.
    let flags = |entry: Vec<u8>| u16::from_le_bytes([entry[12], entry[13]]);
    assert_eq!(flags(s.viewer_entry(true)), 0x0005);
    assert_eq!(flags(s.viewer_entry(false)), 0x0009);
    s.control = true;
    assert_eq!(flags(s.viewer_entry(false)), 0x000A);
    s.control = false;

    // A grant echoes the request's flags in 18 octets, then the entry with MAY_INTERACT.
    s.asked = true;
    s.requested = 0x000A;
    let (messages, _) = s.answer_control(true).unwrap();
    let all = messages.concat();
    assert!(contains(
        &all,
        &[0x0D, 0x00, 0x12, 0x00, 0x0A, 0x00, 0x01, 0x00, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]
    ));
    // Participant 1 of group 1 with MAY_INTERACT and 0x0008.
    assert!(contains(&all, &[1, 0, 0, 0, 1, 0, 0, 0, 0x0A, 0x00]));
    assert!(s.has_control());

    // A refusal answers with no flags and still sends the entry, so the viewer may ask again.
    s.control = false;
    s.asked = true;
    let (messages, events) = s.answer_control(false).unwrap();
    assert!(events.is_empty());
    let all = messages.concat();
    assert!(contains(
        &all,
        &[0x0D, 0x00, 0x12, 0x00, 0x00, 0x00, 0x01, 0x00]
    ));
    assert!(contains(&all, &[1, 0, 0, 0, 1, 0, 0, 0, 0x09, 0x00]));
    assert!(!s.has_control());
}

#[test]
fn a_paused_stream_is_announced_on_joining_and_resumed_with_the_whole_screen() {
    // Paused before the viewer joins (the screen goes beside as video): nothing goes out yet.
    let mut s = sharer();
    assert!(s.set_paused(true).unwrap().is_empty());
    let (v, first) = viewer();
    let mut p = Pair {
        s,
        v,
        to_sharer: first,
        to_viewer: Vec::new(),
        sharer_events: Vec::new(),
        viewer_events: Vec::new(),
    };
    // The joining entries carry the Graphics Stream-Paused PDU (type 0x000A, length 4).
    let mut seen = Vec::new();
    for _ in 0..100 {
        if p.to_sharer.is_empty() && p.to_viewer.is_empty() {
            break;
        }
        let bytes = std::mem::take(&mut p.to_sharer);
        for e in p.s.on_bytes(&bytes).unwrap() {
            if let Event::Send(b) = e {
                seen.extend_from_slice(&b);
                p.to_viewer.extend(b);
            }
        }
        let bytes = std::mem::take(&mut p.to_viewer);
        for e in p.v.on_bytes(&bytes).unwrap() {
            if let ViewerEvent::Send(b) = e {
                p.to_sharer.extend(b);
            }
        }
    }
    assert!(p.s.active());
    assert!(contains(&seen, &[0x0A, 0x00, 0x04, 0x00]));
    // Pausing again changes nothing.
    assert!(p.s.set_paused(true).unwrap().is_empty());

    // The first frame goes out, then the same picture is nothing new …
    let shot = picture(0);
    let first =
        p.s.frame(&shot, W, H, usize::from(W) * 4, Format::Bgrx)
            .unwrap();
    p.deliver(first);
    assert!(p
        .s
        .frame(&shot, W, H, usize::from(W) * 4, Format::Bgrx)
        .unwrap()
        .is_empty());
    // … until the stream resumes (type 0x000B): then the whole screen goes out again.
    let resumed = p.s.set_paused(false).unwrap().concat();
    assert!(contains(&resumed, &[0x0B, 0x00, 0x04, 0x00]));
    assert!(!p
        .s
        .frame(&shot, W, H, usize::from(W) * 4, Format::Bgrx)
        .unwrap()
        .is_empty());
}
