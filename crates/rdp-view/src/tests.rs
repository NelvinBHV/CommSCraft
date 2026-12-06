use super::*;
use ironrdp_pdu::gcc::{
    ConferenceCreateResponse, ServerCoreData, ServerCoreOptionalData, ServerGccBlocks,
    ServerNetworkData, ServerSecurityData,
};
use ironrdp_pdu::nego::ResponseFlags;
use ironrdp_pdu::rdp::capability_sets::ServerDemandActive;
use ironrdp_pdu::rdp::headers::{ShareControlHeader, ShareDataHeader, StreamPriority};

const IO: u16 = 1003;
const DVC: u16 = 1004;
const ENC: u16 = 1005;
const USER: u16 = 1007;
const SHARE: u32 = 0x0001_03ea;

fn config() -> Config {
    Config {
        width: 1280,
        height: 720,
        sip_uri: "sip:alice@contoso.com".into(),
        client_name: "alice-pc".into(),
    }
}

fn indication(channel: u16, data: Vec<u8>) -> Vec<u8> {
    x224(mcs::SendDataIndication {
        initiator_id: 1002,
        channel_id: channel,
        user_data: Cow::Owned(data),
    })
    .unwrap()
}

fn share_control(pdu: ShareControlPdu) -> Vec<u8> {
    indication(
        IO,
        encode_vec(&ShareControlHeader {
            share_control_pdu: pdu,
            pdu_source: 1002,
            share_id: SHARE,
        })
        .unwrap(),
    )
}

fn share_data(pdu: ShareDataPdu) -> Vec<u8> {
    share_control(ShareControlPdu::Data(ShareDataHeader {
        share_data_pdu: pdu,
        stream_priority: StreamPriority::Medium,
        compression_flags: ironrdp_pdu::rdp::headers::CompressionFlags::empty(),
        compression_type: CompressionType::K8,
    }))
}

fn connect_response(encryption: EncryptionMethod) -> Vec<u8> {
    let blocks = ServerGccBlocks {
        core: ServerCoreData {
            version: RdpVersion::V5_PLUS,
            optional_data: ServerCoreOptionalData::default(),
        },
        network: ServerNetworkData {
            channel_ids: vec![DVC, ENC],
            io_channel: IO,
        },
        security: if encryption.is_empty() {
            ServerSecurityData::no_security()
        } else {
            ServerSecurityData {
                encryption_method: encryption,
                encryption_level: ironrdp_pdu::gcc::EncryptionLevel::ClientCompatible,
                server_random: Some([7; 32]),
                server_cert: vec![1; 16],
            }
        },
        message_channel: None,
        multi_transport_channel: None,
    };
    let response = mcs::ConnectResponse {
        conference_create_response: ConferenceCreateResponse::new(USER, blocks).unwrap(),
        called_connect_id: 1,
        domain_parameters: mcs::DomainParameters::target(),
    };
    x224(X224Data {
        data: Cow::Owned(encode_vec(&response).unwrap()),
    })
    .unwrap()
}

fn sends(events: &[Event]) -> Vec<&Vec<u8>> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Send(b) => Some(b),
            _ => None,
        })
        .collect()
}

/// Drives the connection sequence up to the Demand Active PDU; returns the viewer.
fn until_demand_active() -> Viewer {
    let (mut v, first) = Viewer::new(config()).unwrap();
    let request = decode::<X224<ConnectionRequest>>(&first).unwrap().0;
    assert!(request.protocol.is_empty(), "standard RDP security");
    let confirm = x224(ConnectionConfirm::Response {
        flags: ResponseFlags::empty(),
        protocol: SecurityProtocol::empty(),
    })
    .unwrap();
    let out = v.on_bytes(&confirm).unwrap();
    let initial = decode::<X224<X224Data<'_>>>(sends(&out)[0]).unwrap().0;
    let initial = decode::<mcs::ConnectInitial>(initial.data.as_ref()).unwrap();
    let blocks = initial.conference_create_request.gcc_blocks();
    assert!(blocks.security.encryption_methods.is_empty());
    let channels = &blocks.network.as_ref().unwrap().channels;
    assert_eq!(channels[0].name.as_str(), Some("drdynvc"));
    assert_eq!(channels[1].name.as_str(), Some("encomsp"));
    let early = blocks.core.optional_data.early_capability_flags.unwrap();
    assert!(early.contains(ClientEarlyCapabilityFlags::SUPPORT_DYN_VC_GFX_PROTOCOL));
    let out = v
        .on_bytes(&connect_response(EncryptionMethod::empty()))
        .unwrap();
    assert_eq!(sends(&out).len(), 2, "erect domain and attach user");
    let attach = x224(mcs::AttachUserConfirm {
        result: 0,
        initiator_id: USER,
    })
    .unwrap();
    let out = v.on_bytes(&attach).unwrap();
    assert_eq!(
        sends(&out).len(),
        4,
        "user, I/O, drdynvc and encomsp channel"
    );
    // The three confirms in one go, split across calls in the middle of a PDU.
    let mut joins = Vec::new();
    for c in [USER, IO, DVC, ENC] {
        joins.extend(
            x224(mcs::ChannelJoinConfirm {
                result: 0,
                initiator_id: USER,
                requested_channel_id: c,
                channel_id: c,
            })
            .unwrap(),
        );
    }
    assert!(v.on_bytes(&joins[..5]).unwrap().is_empty());
    let out = v.on_bytes(&joins[5..]).unwrap();
    let info = mcs::decode_send_data_indication(sends(&out)[0]);
    // A Send Data Request is not an indication: decode it as request instead.
    assert!(info.is_err());
    let request = decode::<X224<mcs::SendDataRequest<'_>>>(sends(&out)[0])
        .unwrap()
        .0;
    let info = decode::<ClientInfoPdu>(request.user_data.as_ref()).unwrap();
    assert_eq!(info.client_info.credentials.username, "alice@contoso.com");
    assert!(info.client_info.credentials.password.is_empty());
    assert!(!info
        .client_info
        .flags
        .contains(ClientInfoFlags::COMPRESSION));
    v
}

/// The viewer in an active session with an 800 × 600 screen.
fn active_viewer() -> Viewer {
    let mut v = until_demand_active();
    let demand = share_control(ShareControlPdu::ServerDemandActive(ServerDemandActive {
        pdu: DemandActive {
            source_descriptor: "RDP".into(),
            capability_sets: vec![CapabilitySet::Bitmap(Bitmap {
                pref_bits_per_pix: 32,
                desktop_width: 800,
                desktop_height: 600,
                desktop_resize_flag: false,
                drawing_flags: BitmapDrawingFlags::empty(),
            })],
        },
    }));
    v.on_bytes(&demand).unwrap();
    let mut fin = share_data(ShareDataPdu::Synchronize(SynchronizePdu {
        target_user_id: USER,
    }));
    fin.extend(share_data(ShareDataPdu::FontMap(FontPdu::default())));
    v.on_bytes(&fin).unwrap();
    assert!(v.active());
    v
}

/// Data on the `encomsp` channel: one chunk with CHANNEL_PDU_HEADER, first and last
/// ([MS-RDPBCGR] §2.2.6.1.1).
fn on_encomsp(data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&0x0000_0003u32.to_le_bytes());
    b.extend_from_slice(data);
    indication(ENC, b)
}

fn participant(id: u32, flags: u16) -> Vec<u8> {
    let name: Vec<u16> = "sip:alice@contoso.com".encode_utf16().collect();
    let mut b = Vec::new();
    b.extend_from_slice(&0x0008u16.to_le_bytes());
    b.extend_from_slice(&((16 + name.len() * 2) as u16).to_le_bytes());
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&flags.to_le_bytes());
    b.extend_from_slice(&(name.len() as u16).to_le_bytes());
    for u in name {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// Asking for control ([MS-RDPEMC] §2.2.4.3): no input before the sharer lists us with
/// MAY_INTERACT; the request goes on `encomsp` with our participant ID; once granted, mouse and
/// keyboard go out as fast-path input; taken back, they stop again.
#[test]
fn control_is_asked_for_and_input_follows_only_when_granted() {
    use encomsp::{IS_PARTICIPANT, MAY_INTERACT, MAY_VIEW};
    let mut v = active_viewer();
    let click = [
        UserInput::Move { x: 10, y: 20 },
        UserInput::Button {
            x: 10,
            y: 20,
            button: Button::Left,
            down: true,
        },
        UserInput::Key {
            scancode: 0x1e,
            extended: false,
            down: true,
        },
    ];
    // No participant ID yet: no request.
    assert!(v.request_control(true).is_err());
    let out = v
        .on_bytes(&on_encomsp(&participant(7, MAY_VIEW | IS_PARTICIPANT)))
        .unwrap();
    assert!(!out.iter().any(|e| matches!(e, Event::Control(_))));
    assert!(!v.has_control());
    assert!(
        v.input(&click).unwrap().is_empty(),
        "no input without control"
    );
    let request = v.request_control(true).unwrap();
    let request = decode::<X224<mcs::SendDataRequest<'_>>>(&request)
        .unwrap()
        .0;
    assert_eq!(request.channel_id, ENC);
    assert_eq!(
        &request.user_data[8..],
        &[0x09, 0x00, 0x0A, 0x00, 0x03, 0x00, 0x07, 0x00, 0x00, 0x00]
    );
    let out = v
        .on_bytes(&on_encomsp(&participant(
            7,
            MAY_VIEW | MAY_INTERACT | IS_PARTICIPANT,
        )))
        .unwrap();
    assert!(out.contains(&Event::Control(true)));
    assert!(v.has_control());
    let frames = v.input(&click).unwrap();
    assert_eq!(frames.len(), 1, "three events in one fast-path input PDU");
    // Fast-path input header: action 0 with the event count 3 in bits 2..5 ([MS-RDPBCGR]
    // §2.2.8.1.2).
    assert_eq!(frames[0][0], 3 << 2);
    let out = v
        .on_bytes(&on_encomsp(&participant(7, MAY_VIEW | IS_PARTICIPANT)))
        .unwrap();
    assert!(out.contains(&Event::Control(false)));
    assert!(v.input(&click).unwrap().is_empty());
}

/// A broken `encomsp` PDU ends the session ([MS-RDPEMC] §3.2.5.2.1).
#[test]
fn a_broken_multiparty_pdu_ends_the_session() {
    let mut v = active_viewer();
    assert!(v
        .on_bytes(&on_encomsp(&[0x08, 0x00, 0x40, 0x00, 1, 2]))
        .is_err());
    assert!(!v.active());
}

/// Function 43 over RDP: the whole connection sequence against a modelled sharer, up to the
/// active session with the sharer's screen size.
#[test]
fn connection_sequence() {
    let mut v = until_demand_active();
    // Licensing ends at once: a licensing PDU is passed over.
    let license = indication(IO, vec![0x80, 0x00, 0x00, 0x00, 0xff, 0x03, 0x10, 0x00]);
    assert!(v.on_bytes(&license).unwrap().is_empty());
    let demand = share_control(ShareControlPdu::ServerDemandActive(ServerDemandActive {
        pdu: DemandActive {
            source_descriptor: "RDP".into(),
            capability_sets: vec![CapabilitySet::Bitmap(Bitmap {
                pref_bits_per_pix: 32,
                desktop_width: 800,
                desktop_height: 600,
                desktop_resize_flag: false,
                drawing_flags: BitmapDrawingFlags::empty(),
            })],
        },
    }));
    let out = v.on_bytes(&demand).unwrap();
    assert_eq!(
        sends(&out).len(),
        5,
        "confirm active and four finalization PDUs"
    );
    assert!(!v.active());
    let mut fin = share_data(ShareDataPdu::Synchronize(SynchronizePdu {
        target_user_id: USER,
    }));
    fin.extend(share_data(ShareDataPdu::FontMap(FontPdu::default())));
    let out = v.on_bytes(&fin).unwrap();
    assert!(out.contains(&Event::Active {
        width: 800,
        height: 600
    }));
    assert!(v.active());
    let (w, h, data) = v.image().unwrap();
    assert_eq!((w, h, data.len()), (800, 600, 800 * 600 * 4));
}

/// A sharer that wants RDP encryption is refused (MS-RTASPF §1.5: level "None").
#[test]
fn encryption_refused() {
    let (mut v, _) = Viewer::new(config()).unwrap();
    let confirm = x224(ConnectionConfirm::Response {
        flags: ResponseFlags::empty(),
        protocol: SecurityProtocol::empty(),
    })
    .unwrap();
    v.on_bytes(&confirm).unwrap();
    let r = v.on_bytes(&connect_response(EncryptionMethod::BIT_128));
    assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
    // Ended: further input is ignored.
    assert!(v.on_bytes(&confirm).unwrap().is_empty());
}

/// Hostile input: a TLS-only answer, garbage, an oversized length and a flood end the session.
#[test]
fn hostile_input() {
    let (mut v, _) = Viewer::new(config()).unwrap();
    let tls = x224(ConnectionConfirm::Response {
        flags: ResponseFlags::empty(),
        protocol: SecurityProtocol::SSL,
    })
    .unwrap();
    assert!(matches!(v.on_bytes(&tls), Err(Error::Refused(_))));

    let (mut v, _) = Viewer::new(config()).unwrap();
    assert!(v.on_bytes(&[0x03, 0x00, 0x00, 0x08, 1, 2, 3, 4]).is_err());

    let (mut v, _) = Viewer::new(config()).unwrap();
    assert!(v.on_bytes(&[0x03, 0x00, 0x00, 0x00]).is_err(), "length 0");

    let (mut v, _) = Viewer::new(config()).unwrap();
    // A TPKT header announcing 65535 bytes, then never enough: bounded by MAX_BUFFER.
    let mut flood = vec![0x03, 0x00, 0xff, 0xff];
    flood.resize(1000, 0);
    assert!(v.on_bytes(&flood).unwrap().is_empty());
    let big = vec![0u8; MAX_BUFFER];
    assert_eq!(v.on_bytes(&big), Err(Error::TooLarge));

    // Fast-path before activation.
    let (mut v, _) = Viewer::new(config()).unwrap();
    assert!(v.on_bytes(&[0x00, 0x04, 0x00, 0x00]).is_err());
}

/// One RDPGFX PDU: header (cmdId, flags 0, pduLength) and body.
fn gfx_pdu(cmd: u16, body: &[u8]) -> Vec<u8> {
    let mut p = cmd.to_le_bytes().to_vec();
    p.extend_from_slice(&0u16.to_le_bytes());
    p.extend_from_slice(&u32::try_from(body.len() + 8).unwrap().to_le_bytes());
    p.extend_from_slice(body);
    p
}

/// RDPGFX_WIRE_TO_SURFACE_PDU_1 head: surface 0, the codec, XRGB, a 64×64 rectangle, no data.
fn wire_to_surface(codec: u16) -> Vec<u8> {
    let mut b = 0u16.to_le_bytes().to_vec();
    b.extend_from_slice(&codec.to_le_bytes());
    b.push(0x20);
    for v in [0u16, 0, 64, 64] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&0u32.to_le_bytes());
    gfx_pdu(CMD_WIRE_TO_SURFACE_1, &b)
}

/// The MCU's RemoteFX codec ID becomes CAVIDEO in every WireToSurface1 of a message; other
/// commands and other codecs stay as they are.
#[test]
fn mcu_remotefx_codec_id_rewritten() {
    let solid_fill = gfx_pdu(0x0004, &[5, 0, 0, 0]);
    let mut msg = [
        wire_to_surface(CODEC_MCU_REMOTEFX),
        solid_fill.clone(),
        wire_to_surface(0x000a),
        wire_to_surface(CODEC_MCU_REMOTEFX),
    ]
    .concat();
    fix_codec_ids(&mut msg);
    let expected = [
        wire_to_surface(CODEC_CAVIDEO),
        solid_fill,
        wire_to_surface(0x000a),
        wire_to_surface(CODEC_CAVIDEO),
    ]
    .concat();
    assert_eq!(msg, expected);
}

/// Hostile lengths stop the walk without touching the rest or panicking.
#[test]
fn codec_id_walk_bounded() {
    // pduLength 0 and pduLength beyond the message: nothing after them is rewritten.
    for bad in [0u32, 4, 1_000_000] {
        let mut head = 0x0004u16.to_le_bytes().to_vec();
        head.extend_from_slice(&0u16.to_le_bytes());
        head.extend_from_slice(&bad.to_le_bytes());
        let mut msg = [head, wire_to_surface(CODEC_MCU_REMOTEFX)].concat();
        let before = msg.clone();
        fix_codec_ids(&mut msg);
        assert_eq!(msg, before, "length {bad}");
    }
    // Too short for a codec ID, truncated header, empty message.
    let mut short = gfx_pdu(CMD_WIRE_TO_SURFACE_1, &[0, 0]);
    let before = short.clone();
    fix_codec_ids(&mut short);
    assert_eq!(short, before);
    fix_codec_ids(&mut [1, 0, 0]);
    fix_codec_ids(&mut []);
}

/// The filter in front of the pipeline keeps the pipeline's channel name, and garbage instead
/// of bulk-compressed data is an error, not a panic.
#[test]
fn gfx_filter_errors_on_garbage() {
    let mut f = GfxCodecIds::new(GraphicsPipelineClient::new(Box::new(Gfx), None));
    assert_eq!(f.channel_name(), ironrdp_egfx::CHANNEL_NAME);
    assert!(f.start(1).is_ok());
    assert!(f.process(1, &[0xff, 0xff, 0xff]).is_err());
    assert!(f.process(1, &[]).is_err());
}

/// Issue #209: a sharer announcing a huge screen ends the session before the picture is
/// allocated; a large but real one (two 4K screens) is taken.
#[test]
fn huge_screen_sizes_are_refused() {
    assert!(screen_size_ok(7680, 2160));
    assert!(screen_size_ok(3840, 2160));
    assert!(!screen_size_ok(8192, 8192));
    assert!(!screen_size_ok(4800, 4800));
    assert!(!screen_size_ok(0, 600));
    assert!(!screen_size_ok(9000, 10));
    let mut v = until_demand_active();
    let demand = share_control(ShareControlPdu::ServerDemandActive(ServerDemandActive {
        pdu: DemandActive {
            source_descriptor: "RDP".into(),
            capability_sets: vec![CapabilitySet::Bitmap(Bitmap {
                pref_bits_per_pix: 32,
                desktop_width: 8192,
                desktop_height: 8192,
                desktop_resize_flag: false,
                drawing_flags: BitmapDrawingFlags::empty(),
            })],
        },
    }));
    let r = v.on_bytes(&demand);
    assert!(matches!(r, Err(Error::Protocol(_))), "{r:?}");
    assert!(v.image().is_none());
}
