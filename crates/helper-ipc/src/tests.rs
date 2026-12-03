use super::*;
use rustix::fd::AsFd;

fn memfd_of(data: &[u8]) -> OwnedFd {
    sealed_memfd("test", data, false).unwrap()
}

/// Every message kind goes through and comes back the same.
#[test]
fn messages_round_trip() {
    let (a, b) = Channel::pair().unwrap();
    a.send(&Message::VideoUnit(vec![0, 0, 1, 9, 0x10])).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::VideoUnit(u) if u == [0, 0, 1, 9, 0x10]));
    a.send(&Message::FrameRelease { id: 7 }).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::FrameRelease { id: 7 }));
    a.send(&Message::Audio {
        stream: 3,
        rate: 16_000,
        samples: vec![1, -2, i16::MAX, i16::MIN],
    })
    .unwrap();
    assert!(
        matches!(b.recv().unwrap(), Message::Audio { stream: 3, rate: 16_000, samples } if samples == [1, -2, i16::MAX, i16::MIN])
    );
    a.send(&Message::StreamEnd { stream: 3 }).unwrap();
    assert!(matches!(
        b.recv().unwrap(),
        Message::StreamEnd { stream: 3 }
    ));
    a.send(&Message::Config {
        key: "language".into(),
        value: "de".into(),
    })
    .unwrap();
    assert!(
        matches!(b.recv().unwrap(), Message::Config { key, value } if key == "language" && value == "de")
    );
    a.send(&Message::Text {
        stream: 2,
        text: "Grüße".into(),
    })
    .unwrap();
    assert!(matches!(b.recv().unwrap(), Message::Text { stream: 2, text } if text == "Grüße"));
    a.send(&Message::Notice("n".into())).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::Notice(t) if t == "n"));
    a.send(&Message::Fault("f".into())).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::Fault(t) if t == "f"));
    a.send(&Message::Close).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::Close));
    // Both directions.
    b.send(&Message::FrameRelease { id: 1 }).unwrap();
    assert!(matches!(a.recv().unwrap(), Message::FrameRelease { id: 1 }));
}

/// A picture's descriptors arrive and show the same content (a memfd as for CPU pictures).
#[test]
fn a_frame_carries_its_descriptors() {
    let (a, b) = Channel::pair().unwrap();
    let y = memfd_of(&[16u8; 64]);
    let uv = memfd_of(&[128u8; 32]);
    let info = FrameInfo {
        id: 3,
        width: 8,
        height: 8,
        fourcc: u32::from_le_bytes(*b"NV12"),
        modifier: 0,
        planes: vec![
            Plane {
                fd: 0,
                offset: 0,
                stride: 8,
            },
            Plane {
                fd: 1,
                offset: 0,
                stride: 8,
            },
        ],
    };
    a.send(&Message::Frame(info.clone(), vec![y, uv])).unwrap();
    match b.recv().unwrap() {
        Message::Frame(got, fds) => {
            assert_eq!(got, info);
            assert_eq!(fds.len(), 2);
            assert_eq!(read_sealed(&fds[0], 64).unwrap(), vec![16u8; 64]);
            assert_eq!(read_sealed(&fds[1], 32).unwrap(), vec![128u8; 32]);
        }
        other => panic!("{other:?}"),
    }
}

/// A body above the inline limit travels in a sealed memfd, transparently.
#[test]
fn a_large_body_goes_through_a_memfd() {
    let (a, b) = Channel::pair().unwrap();
    let unit: Vec<u8> = (0..(INLINE_MAX * 3)).map(|i| (i % 251) as u8).collect();
    let sender = std::thread::spawn({
        let unit = unit.clone();
        move || a.send(&Message::VideoUnit(unit)).unwrap()
    });
    assert!(matches!(b.recv().unwrap(), Message::VideoUnit(u) if u == unit));
    sender.join().unwrap();
}

/// Broken or hostile messages are refused, not trusted.
#[test]
fn hostile_messages_are_refused() {
    let (a, b) = Channel::pair().unwrap();
    // Unknown kind.
    a.send_raw(99, b"", &[]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    // A frame whose plane names a descriptor that is not there.
    let one = memfd_of(&[0u8; 4]);
    let mut body = Vec::new();
    for v in [1u32, 8, 8, 0] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    body.extend_from_slice(&0u64.to_be_bytes());
    body.push(1);
    body.push(3); // descriptor 3 of 1
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&8u32.to_be_bytes());
    a.send_raw(2, &body, &[one.as_fd()]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    // Descriptors on a message that takes none.
    a.send_raw(3, &7u32.to_be_bytes(), &[one.as_fd()]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    // Trailing bytes, odd audio, a huge picture.
    a.send_raw(3, &[0, 0, 0, 7, 9], &[]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    a.send_raw(4, &[0, 0, 0, 62, 128, 1], &[]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    let mut huge = Vec::new();
    for v in [1u32, 100_000, 8, 0] {
        huge.extend_from_slice(&v.to_be_bytes());
    }
    huge.extend_from_slice(&0u64.to_be_bytes());
    huge.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 8]);
    a.send_raw(2, &huge, &[one.as_fd()]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    // Text that is not UTF-8.
    a.send_raw(6, &[0xff, 0xfe], &[]).unwrap();
    assert!(matches!(b.recv(), Err(Error::Protocol(_))));
    // Too many descriptors are refused when sending.
    let many: Vec<OwnedFd> = (0..5).map(|_| memfd_of(&[0])).collect();
    let borrowed: Vec<_> = many.iter().map(|f| f.as_fd()).collect();
    assert!(a.send_raw(2, &[], &borrowed).is_err());
    // The channel still works afterwards.
    a.send(&Message::Close).unwrap();
    assert!(matches!(b.recv().unwrap(), Message::Close));
}

/// A memfd body must be sealed against shrinking and large enough.
#[test]
fn memfd_bodies_must_be_sealed_and_complete() {
    use rustix::fs::MemfdFlags;
    let unsealed = rustix::fs::memfd_create("x", MemfdFlags::CLOEXEC).unwrap();
    rustix::io::write(&unsealed, &[1, 2, 3]).unwrap();
    assert!(read_sealed(&unsealed, 3).is_err());
    let small = memfd_of(&[1, 2, 3]);
    assert!(read_sealed(&small, 4).is_err());
    assert_eq!(read_sealed(&small, 3).unwrap(), vec![1, 2, 3]);
}

/// The other end gone: `Closed`, not a hang or a panic.
#[test]
fn a_closed_channel_is_reported() {
    let (a, b) = Channel::pair().unwrap();
    drop(a);
    assert!(matches!(b.recv(), Err(Error::Closed)));
}

/// A full socket: `try_send` says so instead of waiting.
#[test]
fn try_send_does_not_wait() {
    let (a, _b) = Channel::pair().unwrap();
    let m = Message::Audio {
        stream: 1,
        rate: 16_000,
        samples: vec![0; 8000],
    };
    let mut sent = 0;
    while a.try_send(&m).unwrap() {
        sent += 1;
        assert!(sent < 10_000, "the socket never filled");
    }
    assert!(sent > 0);
}
