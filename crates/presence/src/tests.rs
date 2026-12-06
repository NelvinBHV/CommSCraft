use super::*;

/// [MS-PRES] 20250520 §4.5 (pp. 175–177): first batch 200 OK, PDF line breaks joined; the
/// calendarData part is left out (not evaluated yet).
fn batch_200() -> Message {
    let body = "--d20e87acad9e400aac184344edb29a4a\r\n\
Content-Transfer-Encoding: binary\r\n\
Content-ID: resourceList\r\n\
Content-Type: application/rlmi+xml\r\n\
\r\n\
<list xmlns=\"urn:ietf:params:xml:ns:rlmi\" uri=\"sip:alice@contoso.com\" version=\"0\" fullState=\"false\"/>\r\n\
--d20e87acad9e400aac184344edb29a4a\r\n\
Content-Transfer-Encoding: binary\r\n\
Content-Type: application/msrtc-event-categories+xml\r\n\
\r\n\
<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:john@contoso.com\">\
<category name=\"contactCard\" instance=\"0\" publishTime=\"2008-01-22T23:41:04.577\">\
<contactCard xmlns=\"http://schemas.microsoft.com/2006/09/sip/contactcard\"><identity><name><displayName>john</displayName></name></identity></contactCard></category>\
<category name=\"note\"/>\
<category name=\"state\" instance=\"1\" publishTime=\"2008-01-24T02:04:35.327\">\
<state xsi:type=\"aggregateState\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns=\"http://schemas.microsoft.com/2006/09/sip/state\"><availability>6500</availability></state></category>\
<category name=\"services\" instance=\"0\" publishTime=\"2008-01-24T02:04:35.327\">\
<services xmlns=\"http://schemas.microsoft.com/2006/09/sip/service\"><service uri=\"sip:john@contoso.com\"><capabilities><text render=\"true\" capture=\"true\" deviceAvailability=\"3500\"/></capabilities></service></services></category>\
</categories>\r\n\
--d20e87acad9e400aac184344edb29a4a--\r\n";
    let mut m = Message::response(200, "OK");
    m.push_header(
        "Content-Type",
        "multipart/related; type=\"application/rlmi+xml\";start=resourceList; boundary=d20e87acad9e400aac184344edb29a4a",
    );
    m.push_header("Event", "presence");
    m.body = body.as_bytes().to_vec();
    m
}

#[test]
fn batch_answer_of_the_example() {
    let (states, contacts) = parse_batch(&batch_200()).unwrap();
    assert!(states.is_empty(), "fullState=false list without resources");
    assert_eq!(contacts.len(), 1);
    let john = &contacts[0];
    assert_eq!(john.uri, "sip:john@contoso.com");
    assert_eq!(john.availability, Some(6500));
    assert_eq!(john.class(), Availability::Busy);
    assert_eq!(john.display_name.as_deref(), Some("john"));
    assert_eq!(john.note, None);
}

/// §4.5 (p. 179) prints the second answer without the closing delimiter; it is still split.
#[test]
fn missing_close_delimiter_is_tolerated_but_garbage_is_not() {
    let mut m = batch_200();
    let body = String::from_utf8(m.body.clone()).unwrap();
    m.body = body
        .replace("--d20e87acad9e400aac184344edb29a4a--\r\n", "")
        .into_bytes();
    assert_eq!(parse_batch(&m).unwrap().1.len(), 1);
    assert_eq!(
        split_multipart("--b\r\nno blank line", "b"),
        Err(Error::BadMultipart)
    );
    assert_eq!(
        split_multipart("x", "bad boundary"),
        Err(Error::BadMultipart)
    );
    assert_eq!(
        split_multipart("x", &"b".repeat(71)),
        Err(Error::BadMultipart)
    );
    let many = "--b\r\nContent-Type: x\r\n\r\ny\r\n".repeat(MAX_PARTS + 1);
    assert_eq!(split_multipart(&many, "b"), Err(Error::BadMultipart));
}

#[test]
fn availability_classes() {
    for (n, c) in [
        (0, Availability::Unknown),
        (3500, Availability::Online),
        (5000, Availability::Idle),
        (6500, Availability::Busy),
        (7500, Availability::BusyIdle),
        (9500, Availability::DoNotDisturb),
        (15500, Availability::Away),
        (18500, Availability::Offline),
    ] {
        assert_eq!(Availability::from_number(n), c, "{n}");
    }
    assert_eq!(UserStatus::parse("DND"), Some(UserStatus::DoNotDisturb));
    assert_eq!(UserStatus::parse("invisible"), None);
}

/// Publish body (PR-11, PR-31; layout of §4.2.1, p. 135, with the state category of §4.3.1.1).
#[test]
fn publish_body_is_valid_and_endpoint_scoped() {
    let b = publish_state_body(
        "sip:bob@contoso.com",
        UserStatus::Busy,
        [0, 4],
        Some("221EF77E-3A68-5570-86ED-6EA5BD4B7FF8"),
    )
    .unwrap();
    let root = commscraft_xml::parse(&b, &Limits::default()).unwrap();
    assert_eq!(root.namespace.as_deref(), Some(NS_PUBLISH));
    let pubs: Vec<&Element> = root
        .child("publications")
        .unwrap()
        .children_named("publication")
        .collect();
    assert_eq!(pubs.len(), 2);
    assert_eq!(pubs[0].attr("container"), Some("2"));
    assert_eq!(pubs[1].attr("container"), Some("3"));
    assert_eq!(pubs[1].attr("version"), Some("4"));
    assert_eq!(pubs[0].attr("expireType"), Some("endpoint"));
    assert_eq!(pubs[0].attr("instance"), Some("603979776"));
    let st = pubs[0].child("state").unwrap();
    assert_eq!(st.attr("xsi:type"), Some("userState"));
    assert_eq!(st.child("availability").unwrap().text(), "6500");
    assert!(
        publish_state_body("sip:bob@contoso.com\"><x/>", UserStatus::Busy, [0, 0], None).is_err()
    );
    assert!(publish_state_body(
        "sip:bob@contoso.com",
        UserStatus::Busy,
        [0, 0],
        Some("1\"/>")
    )
    .is_err());
}

/// §4.2.1 (p. 138): the 409 fault; K-PR-1 ("Protocol client." prefix in the example).
#[test]
fn version_conflict_fault() {
    let fault = r#"<Fault><Faultcode>Protocol client.BadCall.WrongDelta</Faultcode><details>
<operation index="1" version="1" curVersion="2"><note xmlns="http://schemas.microsoft.com/2006/09/sip/note"><body type="personal" uri="">Working until 5pm today</body></note></operation>
<operation index="2" version="1" curVersion="2"/></details></Fault>"#;
    assert_eq!(
        parse_fault(fault).unwrap(),
        vec![
            VersionConflict {
                index: 1,
                version: 1,
                cur_version: 2
            },
            VersionConflict {
                index: 2,
                version: 1,
                cur_version: 2
            }
        ]
    );
    assert!(parse_fault("<Fault><Faultcode>Server.Other</Faultcode></Fault>").is_err());
}

/// §4.5 (p. 175): the batch body, with checked and escaped URIs.
#[test]
fn batch_request_body() {
    let b = batch_body(
        "sip:alice@contoso.com",
        &["sip:john@contoso.com".into(), "bob@contoso.com".into()],
        1177624,
        false,
        &[],
    )
    .unwrap();
    let root = commscraft_xml::parse(&b, &Limits::default()).unwrap();
    assert_eq!(root.namespace.as_deref(), Some(NS_BATCH));
    let action = root.child("action").unwrap();
    assert_eq!(action.attr("name"), Some("subscribe"));
    let res: Vec<&str> = action
        .child("adhocList")
        .unwrap()
        .children_named("resource")
        .filter_map(|r| r.attr("uri"))
        .collect();
    assert_eq!(res, ["sip:john@contoso.com", "sip:bob@contoso.com"]);
    let cats: Vec<&str> = action
        .child("categoryList")
        .unwrap()
        .children_named("category")
        .filter_map(|c| c.attr("name"))
        .collect();
    assert_eq!(cats, CATEGORIES);
    assert_eq!(
        batch_body("sip:a@b.c", &["sip:x@y.z\"/><evil/>".into()], 1, false, &[]),
        Err(Error::UnsafeUri)
    );
    let too_many: Vec<String> = (0..=MAX_BATCH)
        .map(|i| format!("sip:u{i}@contoso.com"))
        .collect();
    assert_eq!(
        batch_body("sip:a@b.c", &too_many, 1, false, &[]),
        Err(Error::TooManyResources)
    );
    let mut m = Message::request("SUBSCRIBE", "sip:alice@contoso.com");
    batch_headers(&mut m, true);
    assert_eq!(m.expires().unwrap(), Some("0"));
    assert_eq!(
        m.single("Require").unwrap(),
        Some("adhoclist, categoryList")
    );
}

/// [MS-SIP] example (p. 49, trailing spaces in URIs) and [MS-PRES] §4.14.1 (p. 197).
#[test]
fn contact_lists_of_the_examples() {
    let sip = r#"<contactList deltaNum="685" >
  <group id="1" name="~" externalURI="" />
  <group id="2" name="Team" externalURI="" />
  <contact uri="contact1@tradewind.com" name="" groups="1 3 " subscribed="true" externalURI="" />
  <contact uri="contact2@tradewind.com " name="" groups="1 2 " subscribed="true" externalURI="" />
</contactList>"#;
    let l = parse_contact_list(sip).unwrap();
    assert_eq!(l.delta_num, Some(685));
    assert_eq!(
        l.groups[1],
        Group {
            id: 2,
            name: "Team".into(),
            external: String::new()
        }
    );
    assert_eq!(l.contacts[1].uri, "sip:contact2@tradewind.com");
    assert_eq!(l.contacts[0].groups, [1, 3]);

    // §4.14.1 contains "+14252057570@ contoso.com" (space inside the URI): skipped, not guessed.
    let ucs = r#"<contactList deltaNum="16" ucsMode="allowed" >
  <group id="1" name="Group 1 Name" externalURI="" />
  <contact uri="user0@contoso.com" name="" groups="1" subscribed="true" externalURI="" />
  <contact uri="+14252057570@ contoso.com" name="" groups="1" subscribed="true" externalURI="" >
    <contactExtension><contactSettings></contactSettings><phone><uri>tel:+14252057570</uri></phone></contactExtension>
  </contact>
</contactList>"#;
    let l = parse_contact_list(ucs).unwrap();
    assert_eq!(l.ucs_mode.as_deref(), Some("allowed"));
    assert_eq!(l.contacts.len(), 1);
    assert_eq!(l.skipped, ["+14252057570@ contoso.com"]);
}

#[test]
fn hostile_presence_data_is_neutralised() {
    let doc = "<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:eve@contoso.com\">\
<category name=\"contactCard\"><contactCard xmlns=\"x\"><identity><name><displayName>Eve&#x9b;2J&#x202e;evil</displayName></name></identity></contactCard></category>\
<category name=\"note\"><note xmlns=\"n\"><body>hi&#x85;</body></note></category></categories>";
    let p = parse_categories(doc).unwrap();
    // C1 CSI (U+009B, allowed in XML 1.0) and a bidi override are removed; C0 escapes such as
    // ESC are already refused by the XML reader.
    assert_eq!(p.display_name.as_deref(), Some("Eve2Jevil"));
    assert!(parse_categories("<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:a@b.c\">&#x1b;</categories>").is_err());
    assert_eq!(p.note.as_deref(), Some("hi"));
    assert!(parse_categories("<categories xmlns=\"urn:other\" uri=\"sip:a@b.c\"/>").is_err());
    assert!(parse_categories("<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"javascript:x\"/>").is_err());
    assert_eq!(printable(&"x".repeat(1000)).len(), 256);
}

/// §3.4.5.1.3.1 (p. 102): resubscribe with and without poolFqdn; quota exceeded.
#[test]
fn rlmi_rejections() {
    let rlmi = r#"<list xmlns="urn:ietf:params:xml:ns:rlmi" uri="sip:bob@contoso.com" version="0" fullState="false">
<resource uri="sip:alice@contoso.com"><instance id="0" state="resubscribe" cid="alice@contoso.com"
 poolFqdn="sip:server.contoso.com@contoso.com;gruu;opaque=srvr:HomeServer:dL8cwxBrTuG8eC4-Q_GNGAAA"/></resource>
<resource uri="sip:john@fabrikam.com"><instance id="0" state="resubscribe" cid="john@fabrikam.com"/></resource>
<resource uri="sip:eve@contoso.com"><instance id="0" state="resubscribe" cid="eve@contoso.com" poolFqdn="sip:x@y.z&gt;;evil"/></resource>
<resource uri="sip:alice2@contoso.com"><instance id="0" state="terminated" reason="quotaExceeded" statusCode="413" cid="alice2@contoso.com"/></resource>
</list>"#;
    let r = parse_rlmi(rlmi).unwrap();
    assert_eq!(r[0].pool_fqdn.as_deref(), Some("sip:server.contoso.com@contoso.com;gruu;opaque=srvr:HomeServer:dL8cwxBrTuG8eC4-Q_GNGAAA"));
    assert_eq!(r[1].pool_fqdn, None);
    assert_eq!(r[2].pool_fqdn, None, "unsafe pool URI dropped");
    assert_eq!(r[3].reason.as_deref(), Some("quotaExceeded"));
    let mut m = Message::request("SUBSCRIBE", "sip:john@fabrikam.com");
    single_headers(&mut m, true);
    assert_eq!(m.single("Require").unwrap(), None);
}

/// PR-31/PR-33: device + machineState into container 2, endpoint-scoped.
#[test]
fn endpoint_publication() {
    let id = "221EF77E-3A68-5570-86ED-6EA5BD4B7FF8";
    let b = publish_endpoint_body(
        "sip:bob@contoso.com",
        id,
        "linux\u{1b}box<",
        3500,
        "",
        [0, 2],
    )
    .unwrap();
    let root = commscraft_xml::parse(&b, &Limits::default()).unwrap();
    let pubs: Vec<&Element> = root
        .child("publications")
        .unwrap()
        .children_named("publication")
        .collect();
    assert_eq!(pubs.len(), 2);
    assert_eq!(pubs[0].attr("categoryName"), Some("device"));
    assert_eq!(pubs[0].attr("container"), Some("2"));
    assert_eq!(pubs[1].attr("version"), Some("2"));
    assert!(pubs
        .iter()
        .all(|p| p.attr("expireType") == Some("endpoint") && p.attr("endpointId") == Some(id)));
    let dev = pubs[0].child("device").unwrap();
    assert_eq!(dev.child("machineName").unwrap().text(), "linuxbox<");
    assert!(dev.child("capabilities").unwrap().child("text").is_some());
    assert_eq!(
        pubs[1].child("state").unwrap().attr("xsi:type"),
        Some("machineState")
    );
    assert_eq!(
        endpoint_instances(id),
        endpoint_instances(&id.to_lowercase()),
        "stable"
    );
    assert!(publish_endpoint_body("sip:bob@contoso.com", "x\"/>", "m", 3500, "", [0, 0]).is_err());
    assert_eq!(
        pubs[1]
            .child("state")
            .unwrap()
            .child("endpointLocation")
            .unwrap()
            .text(),
        ""
    );
    // The user's location in the machineState (§2.2.2.7.1, p. 54), escaped.
    let b = publish_endpoint_body(
        "sip:bob@contoso.com",
        id,
        "m",
        3500,
        " Raum  <1>\u{7} ",
        [0, 0],
    )
    .unwrap();
    let root = commscraft_xml::parse(&b, &Limits::default()).unwrap();
    let st = root
        .child("publications")
        .unwrap()
        .children_named("publication")
        .nth(1)
        .unwrap();
    assert_eq!(
        st.child("state")
            .unwrap()
            .child("endpointLocation")
            .unwrap()
            .text(),
        "Raum <1>"
    );
    assert_eq!(location_text("none"), "");
    assert_eq!(
        location_text(&"x".repeat(1000)).chars().count(),
        MAX_LOCATION
    );
    assert_eq!(
        contact_document_kind("<contactDelta deltaNum=\"2\" prevDeltaNum=\"1\"/>"),
        ContactDocument::Delta
    );
    assert_eq!(
        contact_document_kind("<contactList deltaNum=\"2\"/>"),
        ContactDocument::Full
    );
}

/// [MS-SIPRE] §4.7.2/§4.7.3 (pp. 84–85): simultaneous ring with forwarding on no answer, and
/// immediate forwarding, in the structure of the examples; checked targets and wait bound.
#[test]
fn routing_preambles() {
    let sim = Forwarding {
        forward_to: Some("sip:+14255550199@contoso.com;user=phone".into()),
        immediate: false,
        simultaneous_ring: Some("sip:+14255550100@contoso.com;user=phone".into()),
        ring_seconds: Some(18),
        e911_active: false,
        ..Forwarding::default()
    };
    let p = sim.preamble().unwrap();
    assert_eq!(
        p,
        "<routing xmlns=\"http://schemas.microsoft.com/02/2006/sip/routing\" name=\"rtcdefault\" version=\"1\"><preamble><list name=\"forwardto\"><target uri=\"sip:+14255550199@contoso.com;user=phone\"/></list><list name=\"simultaneous_ring\"><target uri=\"sip:+14255550100@contoso.com;user=phone\"/></list><flags name=\"clientflags\" value=\"enablecf simultaneous_ring\"/><wait name=\"total\" seconds=\"18\"/></preamble></routing>"
    );
    let immediate = Forwarding {
        forward_to: Some("sip:+14255550199@contoso.com;user=phone".into()),
        immediate: true,
        ..Forwarding::default()
    };
    assert!(immediate
        .preamble()
        .unwrap()
        .contains("value=\"enablecf forward_immediate\""));
    let voicemail = Forwarding {
        immediate: true,
        ..Forwarding::default()
    };
    assert!(
        voicemail
            .preamble()
            .unwrap()
            .contains("value=\"forward_immediate\""),
        "to voice mail"
    );
    assert!(
        Forwarding::default()
            .preamble()
            .unwrap()
            .contains("value=\"\"/><wait name=\"total\" seconds=\"20\""),
        "off"
    );
    assert_eq!(
        Forwarding {
            forward_to: Some("sip:x@y\"/><evil".into()),
            ..Forwarding::default()
        }
        .preamble(),
        Err(Error::UnsafeUri)
    );
    assert_eq!(
        Forwarding {
            ring_seconds: Some(1201),
            e911_active: false,
            ..Forwarding::default()
        }
        .preamble(),
        Err(Error::OutOfRange)
    );
    // RE-51: only during the working hours of the calendar; never with an emergency call.
    let hours = Forwarding {
        forward_to: Some("sip:bob@contoso.com".into()),
        work_hours: true,
        ring_seconds: Some(20),
        ..Forwarding::default()
    };
    assert!(hours
        .preamble()
        .unwrap()
        .contains("value=\"work_hours enablecf\""));
    assert_eq!(
        Forwarding {
            work_hours: true,
            e911_active: true,
            ..Forwarding::default()
        }
        .preamble(),
        Err(Error::OutOfRange)
    );
    let back = commscraft_xml::parse(&hours.preamble().unwrap(), &Limits::default()).unwrap();
    assert_eq!(Forwarding::from_routing(&back), Some(hours));
    let body = publish_routing_body("sip:alice@contoso.com", &sim, [0, 1, 2, 3, 4]).unwrap();
    for (c, v) in ROUTING_CONTAINERS.iter().zip(0..) {
        assert!(body.contains(&format!("categoryName=\"routing\" instance=\"0\" container=\"{c}\" version=\"{v}\" expireType=\"static\"")));
    }
    assert!(commscraft_xml::parse(&body, &commscraft_xml::Limits::default()).is_ok());
}

/// RE-71 ([MS-SIPRE] §3.9.5.1.2–3.9.5.1.4, pp. 59–61; example §4.7.4, p. 86): team ringing in
/// routing version 2 with the user and team2 waits; delegates with skip_primary; the documented
/// combination rules; version 1 stays for plain forwarding.
#[test]
fn team_and_delegate_ringing() {
    let team = Forwarding {
        team: vec!["sip:Alice@contoso.com".into(), "sip:Bob@contoso.com".into()],
        team_ring: true,
        ..Forwarding::default()
    };
    assert_eq!(
        team.preamble().unwrap(),
        "<routing xmlns=\"http://schemas.microsoft.com/02/2006/sip/routing\" name=\"rtcdefault\" version=\"2\" minSupportedClientVersion=\"2.0.0.0\"><preamble><list name=\"team\"><target uri=\"sip:Alice@contoso.com\"/><target uri=\"sip:Bob@contoso.com\"/></list><flags name=\"clientflags\" value=\"team_ring\"/><wait name=\"user\" seconds=\"10\"/><wait name=\"team2\" seconds=\"10\"/></preamble></routing>"
    );
    let delegates = Forwarding {
        delegates: vec!["sip:carol@contoso.com".into()],
        delegate_ring: true,
        skip_primary: true,
        breakthrough: vec!["sip:boss@contoso.com".into()],
        user_seconds: Some(0),
        team_seconds: Some(25),
        ..Forwarding::default()
    };
    let p = delegates.preamble().unwrap();
    assert!(p.contains("<list name=\"delegates\"><target uri=\"sip:carol@contoso.com\"/></list><list name=\"breakthrough\">"));
    assert!(p.contains("value=\"delegate_ring skip_primary\""));
    assert!(p.contains("<wait name=\"user\" seconds=\"0\"/><wait name=\"team2\" seconds=\"25\"/>"));
    // Rules: not both ringings, skip_primary only with delegates, no empty ringing list, bounds.
    let both = Forwarding {
        delegate_ring: true,
        delegates: vec!["sip:c@contoso.com".into()],
        ..team.clone()
    };
    assert!(both.preamble().is_err());
    assert!(Forwarding {
        skip_primary: true,
        ..team.clone()
    }
    .preamble()
    .is_err());
    assert!(Forwarding {
        team: Vec::new(),
        ..team.clone()
    }
    .preamble()
    .is_err());
    assert!(Forwarding {
        team_seconds: Some(1201),
        ..team.clone()
    }
    .preamble()
    .is_err());
    let many = Forwarding {
        team: vec!["sip:x@contoso.com".into(); MAX_ROUTING_TARGETS + 1],
        ..team.clone()
    };
    assert!(many.preamble().is_err());
    assert!(Forwarding {
        team: vec!["sip:x@contoso.com\"/><evil".into()],
        ..team
    }
    .preamble()
    .is_err());
    // A team list without team ringing: version 2 with the total wait.
    let listed = Forwarding {
        team: vec!["sip:a@contoso.com".into()],
        ..Forwarding::default()
    };
    assert!(
        listed.preamble().unwrap().contains("version=\"2\"")
            && listed.preamble().unwrap().contains("wait name=\"total\"")
    );
}

/// PR-13 ([MS-PRES] §2.2.2.3, pp. 35–38): the self SUBSCRIBE asks for categories; the routing
/// instance of the answer gives the versions per container and the rules (version 2 lists and
/// waits included); unsafe targets make the rules unknown; other categories are skipped.
#[test]
fn self_routing() {
    let mut m = commscraft_sip_msg::Message::request("SUBSCRIBE", "sip:bob@contoso.com");
    self_subscribe(&mut m);
    assert_eq!(
        m.single("Event").unwrap(),
        Some("vnd-microsoft-roaming-self")
    );
    assert_eq!(
        String::from_utf8_lossy(&m.body),
        "<roamingList xmlns=\"http://schemas.microsoft.com/2006/09/sip/roaming-self\"><roaming type=\"categories\"/><roaming type=\"containers\"/><roaming type=\"subscribers\"/><roamingEx xmlns=\"http://schemas.microsoft.com/2007/09/sip/roaming-self-ex\" type=\"delegates\"/></roamingList>"
    );
    let routing = "<routing xmlns=\"http://schemas.microsoft.com/02/2006/sip/routing\" name=\"rtcdefault\" version=\"2\"><preamble><list name=\"forwardto\"><target uri=\"sip:carol@contoso.com\"/></list><list name=\"team\"><target uri=\"sip:alice@contoso.com\"/><target uri=\"sip:bob2@contoso.com\"/></list><flags name=\"clientflags\" value=\"enablecf team_ring future_flag\"/><wait name=\"user\" seconds=\"12\"/><wait name=\"team2\" seconds=\"8\"/><wait name=\"other\" seconds=\"1\"/></preamble></routing>";
    let doc = |routing: &str| {
        format!(
            "<roamingData xmlns=\"http://schemas.microsoft.com/2006/09/sip/roaming-self\"><categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:bob@contoso.com\"><category name=\"contactCard\" instance=\"0\" container=\"0\" version=\"1\" expireType=\"static\"/><category name=\"routing\" instance=\"0\" container=\"0\" version=\"4\" expireType=\"static\">{routing}</category><category name=\"routing\" instance=\"0\" container=\"400\" version=\"9\" expireType=\"static\">{routing}</category><category name=\"routing\" instance=\"0\" container=\"32000\" version=\"1\" expireType=\"static\"/></categories></roamingData>"
        )
    };
    let r = parse_self_routing(&doc(routing)).unwrap();
    assert_eq!(r.versions, [Some(4), None, None, None, Some(9)]);
    let f = r.rules.unwrap();
    assert_eq!(f.forward_to.as_deref(), Some("sip:carol@contoso.com"));
    assert!(!f.immediate && f.team_ring && !f.delegate_ring);
    assert_eq!(f.team.len(), 2);
    assert_eq!((f.user_seconds, f.team_seconds), (Some(12), Some(8)));
    // What we read back we can publish again unchanged.
    assert!(f.preamble().unwrap().contains("team_ring"));
    let evil = routing.replace(
        "sip:carol@contoso.com",
        "sip:carol@contoso.com&quot;&gt;&lt;x",
    );
    let r = parse_self_routing(&doc(&evil)).unwrap();
    assert_eq!(r.rules, None, "unsafe target: rules unknown");
    assert_eq!(r.versions[4], Some(9), "versions still usable");
    assert!(parse_self_routing("<roamingData xmlns=\"urn:other\"/>").is_err());
    assert_eq!(
        parse_self_routing(
            "<roamingData xmlns=\"http://schemas.microsoft.com/2006/09/sip/roaming-self\"/>"
        )
        .unwrap(),
        SelfRouting::default()
    );
}

/// PR-21 ([MS-PRES] §2.2.2.10, pp. 81–84; K-PR-3): the delegate list from a roaming-self
/// document (URIs without `sip:` as in the example are completed, unsafe ones skipped) and the
/// setDelegates body with least privilege.
#[test]
fn delegates() {
    let doc = "<roamingData xmlns=\"http://schemas.microsoft.com/2006/09/sip/roaming-self\"><delegates xmlns=\"http://schemas.microsoft.com/2007/09/sip/delegates\" version=\"2\"><delegate uri=\"john@contoso.com\" publish=\"false\" redelegate=\"false\"/><delegate uri=\"sip:x@y&quot;&gt;\" publish=\"false\" redelegate=\"false\"/></delegates></roamingData>";
    let d = parse_delegates(doc).unwrap().unwrap();
    assert_eq!(d.version, 2);
    assert_eq!(d.uris, vec!["sip:john@contoso.com".to_string()]);
    assert_eq!(
        parse_delegates(
            "<roamingData xmlns=\"http://schemas.microsoft.com/2006/09/sip/roaming-self\"/>"
        )
        .unwrap(),
        None
    );
    assert!(
        parse_delegates(
            "<delegates xmlns=\"http://schemas.microsoft.com/2007/09/sip/delegates\"/>"
        )
        .is_err(),
        "version required"
    );
    assert_eq!(
        set_delegate_body(1, "sip:john@contoso.com", true).unwrap(),
        "<setDelegates xmlns=\"http://schemas.microsoft.com/2007/09/sip/delegate-management\" version=\"1\"><delegate uri=\"sip:john@contoso.com\" action=\"add\"><publishOperation authorization=\"deny\"/><redelegateOperation authorization=\"deny\"/></delegate></setDelegates>"
    );
    assert!(set_delegate_body(3, "sip:john@contoso.com", false)
        .unwrap()
        .contains("action=\"remove\"></delegate>"));
    assert!(set_delegate_body(1, "sip:x@y\"/><evil", true).is_err());
}

/// SIP-08: the elements of [MS-SIP] §4.6–§4.9 at the given delta; hostile input never reaches XML.
#[test]
fn contact_edits() {
    let set = ContactEdit::Set {
        uri: "sip:user4@contoso.com".into(),
        name: "Buddy <1>".into(),
        groups: vec![1, 3],
        subscribed: true,
    };
    let body = contact_edit_body(&set, 12).unwrap();
    assert!(
        body.contains("<m:setContact xmlns:m=\"http://schemas.microsoft.com/winrtc/2002/11/sip\">")
    );
    assert!(body.contains(
        "<m:displayName>Buddy &lt;1&gt;</m:displayName><m:groups>1 3</m:groups><m:subscribed>true</m:subscribed><m:URI>sip:user4@contoso.com</m:URI><m:externalURI/><m:deltaNum>12</m:deltaNum>"
    ));
    commscraft_xml::parse(&body, &commscraft_xml::Limits::default()).unwrap();
    let body = contact_edit_body(&ContactEdit::DeleteGroup { id: 5 }, 17).unwrap();
    assert!(body.contains("<m:deleteGroup "));
    assert!(body.contains("<m:groupID>5</m:groupID><m:deltaNum>17</m:deltaNum>"));
    let body = contact_edit_body(
        &ContactEdit::AddGroup {
            name: "Friends".into(),
        },
        16,
    )
    .unwrap();
    assert!(body.contains("<m:name>Friends</m:name><m:externalURI/><m:deltaNum>16</m:deltaNum>"));
    let rename = ContactEdit::RenameGroup {
        id: 2,
        name: "Team".into(),
    };
    assert!(contact_edit_body(&rename, 1)
        .unwrap()
        .contains("<m:modifyGroup "));
    let delete = ContactEdit::Delete {
        uri: "sip:a@b.c".into(),
    };
    assert!(contact_edit_body(&delete, 1)
        .unwrap()
        .contains("<m:URI>sip:a@b.c</m:URI><m:deltaNum>1<"));

    let long = "x".repeat(257);
    for bad in [
        ContactEdit::Delete {
            uri: "sip:a@b\r\nVia: x".into(),
        },
        ContactEdit::Delete {
            uri: "tel:+49".into(),
        },
        ContactEdit::AddGroup { name: " ".into() },
        ContactEdit::AddGroup { name: long.clone() },
        ContactEdit::AddGroup {
            name: "a\nb".into(),
        },
        ContactEdit::RenameGroup {
            id: 64,
            name: "x".into(),
        },
        ContactEdit::RenameGroup {
            id: 0,
            name: "x".into(),
        },
        ContactEdit::DeleteGroup { id: 64 },
        ContactEdit::Set {
            uri: "sip:a@b.c".into(),
            name: long,
            groups: vec![],
            subscribed: true,
        },
        ContactEdit::Set {
            uri: "sip:a@b.c".into(),
            name: String::new(),
            groups: vec![64],
            subscribed: true,
        },
        ContactEdit::Set {
            uri: "sip:a@b.c".into(),
            name: String::new(),
            groups: vec![1; 64],
            subscribed: true,
        },
    ] {
        assert!(contact_edit_body(&bad, 1).is_err(), "{bad:?}");
    }

    let list = parse_contact_list(
        r#"<contactList deltaNum="3"><contact uri="sip:a@b.c" subscribed="false"/><contact uri="sip:d@b.c"><contactExtension><phone/></contactExtension></contact></contactList>"#,
    )
    .unwrap();
    assert!(!list.contacts[0].subscribed && !list.contacts[0].extension);
    assert!(list.contacts[1].subscribed && list.contacts[1].extension);
}

/// PR-20, OB-05: containers from the self document, membership changes, the block publication.
#[test]
fn privacy_relationships() {
    let doc = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><containers xmlns="http://schemas.microsoft.com/2006/09/sip/containers"><container id="32000" version="2"><member type="user" value="john@contoso.com"/></container><container id="200" version="4"><member type="sameEnterprise"/></container><container version="1"/></containers></roamingData>"#;
    let c = parse_containers(doc).unwrap().unwrap();
    assert_eq!(c.len(), 2, "an entry without an ID is skipped");
    assert_eq!((c[0].id, c[0].version), (32000, 2));
    assert_eq!(c[0].members[0].value.as_deref(), Some("john@contoso.com"));
    assert_eq!(c[1].members[0].kind, "sameEnterprise");
    let none = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"/>"#;
    assert_eq!(parse_containers(none).unwrap(), None);

    assert_eq!(
        member_value("sip:John@Contoso.com;gruu").unwrap(),
        "john@contoso.com"
    );
    assert!(member_value("tel:+49").is_err());
    let body = set_container_members_body(&[
        MemberChange {
            container: 200,
            version: 4,
            add: false,
            user: "a&b@c.d".into(),
        },
        MemberChange {
            container: 32000,
            version: 2,
            add: true,
            user: "e@c.d".into(),
        },
    ])
    .unwrap();
    assert!(body.contains(
        r#"<container id="200" version="4"><member action="remove" type="user" value="a&amp;b@c.d"/></container><container id="32000" version="2"><member action="add" type="user" value="e@c.d"/></container>"#
    ));
    assert!(set_container_members_body(&[MemberChange {
        container: 0,
        version: 0,
        add: true,
        user: "e@c.d".into()
    }])
    .is_err());

    let block = publish_block_routing_body("sip:me@c.d", 3).unwrap();
    assert!(block.contains(r#"container="32000" version="3" expireType="static""#));
    assert!(block.contains(r#"<flags name="clientflags" value="block"/>"#));
    // The block instance is not taken for the user's forwarding rules.
    let selfdoc = format!(
        r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories"><category name="routing" instance="0" container="32000" version="5"><routing xmlns="{NS_ROUTING}" name="rtcdefault" version="1"><preamble><flags name="clientflags" value="block"/></preamble></routing></category></categories></roamingData>"#
    );
    let r = parse_self_routing(&selfdoc).unwrap();
    assert_eq!(r.block_version, Some(5));
    assert_eq!(r.rules, None);
    assert_eq!(
        Relationship::parse("family").map(Relationship::container),
        Some(400)
    );
}

/// PR-18, PR-19: the context in the subscription, the list of subscribers and the acknowledgement.
#[test]
fn new_subscribers() {
    let b = batch_body("sip:a@b.c", &["sip:x@y.z".into()], 1, true, &[]).unwrap();
    assert!(b.contains(r#"<resource uri="sip:x@y.z"><context><subscriptionContext xmlns="http://schemas.microsoft.com/2008/09/sip/SubscriptionContext" majorVersion="1" minorVersion="0"><watcher><contactList/></watcher></subscriptionContext></context></resource>"#));
    let doc = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><subscribers xmlns="http://schemas.microsoft.com/2006/09/sip/presence-subscribers"><subscriber user="bob@contoso.com" displayName="Bob&#10;* signed out" acknowledged="false" type="sameEnterprise"/><subscriber user="sip:c@contoso.com" displayName="C" acknowledged="true"/><subscriber user="tel:+49" displayName="X" acknowledged="false"/></subscribers></roamingData>"#;
    let l = parse_subscribers(doc).unwrap().unwrap();
    assert_eq!(l.len(), 2, "no safe URI, no entry");
    assert_eq!(l[0].uri, "sip:bob@contoso.com");
    assert!(!l[0].acknowledged && l[1].acknowledged);
    assert!(!l[0].name.contains('\n'), "a name cannot fake a line");
    let none = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"/>"#;
    assert_eq!(parse_subscribers(none).unwrap(), None);
    assert_eq!(
        set_subscriber_body("sip:John@contoso.com").unwrap(),
        r#"<setSubscribers xmlns="http://schemas.microsoft.com/2006/09/sip/presence-subscribers"><subscriber user="john@contoso.com" acknowledged="true"/></setSubscribers>"#
    );
    assert!(set_subscriber_body("tel:+49").is_err());
}

/// [MS-PRES] §2.2.2.5.2: members by network type are added without a value, at the
/// container's version; container 0 and other types are refused.
#[test]
fn network_members_body() {
    let b = add_network_members_body(&[(200, 3, "sameEnterprise"), (100, 0, "federated")]).unwrap();
    assert!(b.contains(r#"<container id="200" version="3"><member action="add" type="sameEnterprise"/></container>"#));
    assert!(b.contains(
        r#"<container id="100" version="0"><member action="add" type="federated"/></container>"#
    ));
    assert!(add_network_members_body(&[(0, 0, "federated")]).is_err());
    assert!(add_network_members_body(&[(200, 0, "user")]).is_err());
    assert!(add_network_members_body(&[(200, 0, "everyone\"/><x")]).is_err());
}

mod calendar_tests {
    use crate::calendar::*;
    use commscraft_xml::Limits;

    const EP: &str = "221ef77e-3a68-5570-86ed-6ea5bd4b7ff8";
    const WH: &str = "<WorkingHours xmlns=\"http://schemas.microsoft.com/exchange/services/2006/types\"><TimeZone><Bias>480</Bias></TimeZone><WorkingPeriodArray><WorkingPeriod><DayOfWeek>Monday</DayOfWeek><StartTimeInMinutes>480</StartTimeInMinutes><EndTimeInMinutes>1020</EndTimeInMinutes></WorkingPeriod></WorkingPeriodArray></WorkingHours>";

    fn full() -> Calendar {
        Calendar {
            mailbox: "bob@contoso.com".into(),
            working_hours: Some(WH.into()),
            free_busy: Some((1_266_134_400, "AKpV/w==".into())),
            meeting: Some(Meeting {
                start: 1_200_078_000,
                subject: Some("Customer <Meeting>".into()),
                location: Some("Conf Room 100".into()),
            }),
            out_of_office: Some("Out until Monday".into()),
        }
    }

    /// MS-PRES §2.2.2.7.8 (p. 69): FrFrFrFrFrBuBuBuBuTeTeTeTeOoOoOoOoFrFr.
    #[test]
    fn free_busy_bits() {
        let codes = [0, 0, 0, 0, 0, 2, 2, 2, 2, 1, 1, 1, 1, 3, 3, 3, 3, 0, 0];
        assert_eq!(
            free_busy_value(&codes),
            [
                0b0000_0000,
                0b0010_1010,
                0b1001_0101,
                0b0111_1111,
                0b1100_0000
            ]
        );
    }

    #[test]
    fn instance_ids() {
        let [fb, note, meeting, oof] = instances("Bob@Contoso.com");
        assert_eq!(instances("bob@contoso.com"), [fb, note, meeting, oof]);
        // 2-bit free/busy encoding: top bits 00; calendarState 0x4…, out of office 0x6….
        assert_eq!(fb >> 30, 0);
        assert_ne!(fb, 0);
        assert_ne!(note, 0);
        assert_eq!(meeting >> 28, 4);
        assert_eq!(oof >> 28, 6);
    }

    #[test]
    fn first_publication() {
        let new = full();
        let old = Calendar::default();
        let s = slots(&new, &old);
        assert_eq!(s.len(), SLOTS);
        let b = publish_body("sip:bob@contoso.com", EP, &new, &old, &s, &[0; SLOTS]).unwrap();
        let e = commscraft_xml::parse(&b, &Limits::default()).unwrap();
        let pubs: Vec<_> = e
            .child("publications")
            .unwrap()
            .children_named("publication")
            .collect();
        assert_eq!(pubs.len(), SLOTS);
        let [fb, note, meeting, oof] = instances("bob@contoso.com");
        let find = |cat: &str, inst: u32, cont: u32| {
            pubs.iter()
                .find(|p| {
                    p.attr("categoryName") == Some(cat)
                        && p.attr("instance") == Some(&inst.to_string())
                        && p.attr("container") == Some(&cont.to_string())
                })
                .copied()
                .unwrap_or_else(|| panic!("{cat} {inst} {cont}"))
        };
        // Working hours: static, with content in 1/200/300/400, empty in 100/32000.
        let wh = find("calendarData", 0, 1);
        assert_eq!(wh.attr("expireType"), Some("static"));
        let cd = wh.child("calendarData").unwrap();
        assert_eq!(cd.attr("mailboxID"), Some("bob@contoso.com"));
        assert!(cd.child("WorkingHours").is_some());
        assert!(find("calendarData", 0, 32000)
            .child("calendarData")
            .unwrap()
            .child("WorkingHours")
            .is_none());
        // Free/busy with the endpoint, in 200/300/400; empty in 1.
        let f = find("calendarData", fb, 300);
        assert_eq!(f.attr("expireType"), Some("endpoint"));
        assert_eq!(f.attr("endpointId"), Some(EP));
        let v = f.child("calendarData").unwrap().child("freeBusy").unwrap();
        assert_eq!(v.attr("startTime"), Some("2010-02-14T08:00:00Z"));
        assert_eq!(v.attr("granularity"), Some("PT15M"));
        assert_eq!(v.text(), "AKpV/w==");
        assert!(find("calendarData", fb, 1)
            .child("calendarData")
            .unwrap()
            .child("freeBusy")
            .is_none());
        // calendarState as in §4.3.1.1, the subject escaped.
        let st = find("state", meeting, 2).child("state").unwrap();
        assert_eq!(st.child("availability").unwrap().text(), "6500");
        assert_eq!(
            st.child("activity").unwrap().attr("token"),
            Some("in-a-meeting")
        );
        assert_eq!(
            st.child("meetingSubject").unwrap().text(),
            "Customer <Meeting>"
        );
        assert!(b.contains("Customer &lt;Meeting&gt;"));
        // Out of office: the activity without availability, and the OOF note.
        let o = find("state", oof, 3).child("state").unwrap();
        assert!(o.child("availability").is_none());
        assert_eq!(
            o.child("activity").unwrap().attr("token"),
            Some("out-of-office")
        );
        let n = find("note", note, 200).child("note").unwrap();
        let body = n.child("body").unwrap();
        assert_eq!(body.attr("type"), Some("OOF"));
        assert_eq!(body.text(), "Out until Monday");
        assert!(find("note", note, 100)
            .child("note")
            .unwrap()
            .child("body")
            .is_none());
    }

    /// Only changed groups are published; a group that went away is deleted.
    #[test]
    fn changes_and_deletions() {
        let old = full();
        assert!(slots(&old, &old).is_empty());
        let mut new = old.clone();
        new.meeting = None;
        new.out_of_office = Some("Back on Tuesday".into());
        let s = slots(&new, &old);
        // Meeting (2 deleted) and the note (5); the out-of-office state stays.
        assert_eq!(s, vec![12, 13, 16, 17, 18, 19, 20]);
        let mut versions = [0; SLOTS];
        versions[12] = 4;
        let b = publish_body("sip:bob@contoso.com", EP, &new, &old, &s, &versions).unwrap();
        let meeting = instances("bob@contoso.com")[2];
        assert!(b.contains(&format!("<publication categoryName=\"state\" instance=\"{meeting}\" container=\"2\" version=\"4\" expireType=\"endpoint\" endpointId=\"{EP}\" expires=\"0\"/>")));
        assert!(b.contains("Back on Tuesday"));
        // Nothing published before and nothing now: nothing to do.
        assert!(slots(&Calendar::default(), &Calendar::default()).is_empty());
    }

    #[test]
    fn hostile_input() {
        let old = Calendar::default();
        let mut c = full();
        c.working_hours = Some("<WorkingHours xmlns=\"x\"/>".into());
        assert!(publish_body("sip:bob@contoso.com", EP, &c, &old, &[0], &[0; SLOTS]).is_err());
        let mut c = full();
        c.free_busy = Some((0, "AA\"/><x".into()));
        assert!(publish_body("sip:bob@contoso.com", EP, &c, &old, &[6], &[0; SLOTS]).is_err());
        let mut c = full();
        c.mailbox = "bob\"@contoso.com".into();
        assert!(publish_body("sip:bob@contoso.com", EP, &c, &old, &[12], &[0; SLOTS]).is_err());
        assert!(publish_body(
            "sip:bob@contoso.com",
            "x\"",
            &full(),
            &old,
            &[12],
            &[0; SLOTS]
        )
        .is_err());
        let mut c = full();
        c.out_of_office = Some(format!("a\u{7}b{}", "x".repeat(5000)));
        let b = publish_body("sip:bob@contoso.com", EP, &c, &old, &[16], &[0; SLOTS]).unwrap();
        assert!(b.contains(&format!(
            "<body type=\"OOF\" uri=\"\">ab{}</body>",
            "x".repeat(MAX_NOTE - 2)
        )));
    }
}

/// Function 16: the OOF note and the meeting of a contact.
#[test]
fn contact_out_of_office_and_meeting() {
    let xml = r#"<categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:bob@contoso.com">
<category name="state" instance="1"><state xmlns="http://schemas.microsoft.com/2006/09/sip/state" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:type="aggregateState"><availability>6500</availability><activity token="in-a-meeting"/><meetingSubject>Review</meetingSubject><meetingLocation>Room 1</meetingLocation></state></category>
<category name="note" instance="7"><note xmlns="http://schemas.microsoft.com/2006/09/sip/note"><body type="OOF" uri="">Away until Monday</body></note></category>
</categories>"#;
    let p = parse_categories(xml).unwrap();
    assert_eq!(p.meeting.as_deref(), Some("Review (Room 1)"));
    assert!(p.note_is_oof);
    assert_eq!(p.note.as_deref(), Some("Away until Monday"));
}

#[test]
fn group_extensions() {
    assert_eq!(
        group_extension(
            "<groupExtension groupType=\"dg\"><email>team@contoso.com</email></groupExtension>"
        ),
        GroupExtension::Distribution {
            email: "team@contoso.com".into()
        }
    );
    assert_eq!(
        group_extension("<groupExtension groupType=\"pinnedGroup\"><email/></groupExtension>"),
        GroupExtension::Pinned
    );
    for plain in [
        "",
        "ldap://x",
        "<groupExtension groupType=\"dg\"><email>no address</email></groupExtension>",
        "<groupExtension groupType=\"dg\"><email/></groupExtension>",
        "<other groupType=\"dg\"/>",
        "<groupExtension groupType=\"dg\"><email>a@b",
    ] {
        assert_eq!(group_extension(plain), GroupExtension::Plain, "{plain}");
    }
}

#[test]
fn another_group_extension_is_a_special_group() {
    assert_eq!(
        group_extension("<groupExtension groupType=\"tagged\"/>"),
        GroupExtension::Other
    );
}

#[test]
fn be_right_back_off_work_and_the_note_bodies() {
    assert_eq!(UserStatus::BeRightBack.availability(), 12500);
    assert_eq!(UserStatus::parse("off-work"), Some(UserStatus::OffWork));
    // Issue #225: appear offline is a manual state in the offline class.
    assert_eq!(
        UserStatus::parse("offline"),
        Some(UserStatus::AppearOffline)
    );
    assert_eq!(UserStatus::AppearOffline.availability(), 18000);
    assert_eq!(UserStatus::AppearOffline.activity(), None);
    let b =
        publish_state_body("sip:bob@contoso.com", UserStatus::BeRightBack, [0, 0], None).unwrap();
    assert!(b.contains("<availability>12500</availability></state>"));
    // The note: control characters and markup made harmless, bounded.
    let long = format!("<b>\u{1b}[31m{}", "x".repeat(2000));
    let b = publish_note_body("sip:bob@contoso.com", Some(&long), [0, 0, 0]).unwrap();
    assert!(b.contains("&lt;b&gt;") && !b.contains('\u{1b}'));
    assert_eq!(b.matches("<publication ").count(), 3);
    assert!(b.matches('x').count() <= 3 * MAX_PERSONAL_NOTE);
    assert!(publish_note_body("sip:x\"/>", Some("a"), [0; 3]).is_err());
    let c = clear_state_body("sip:bob@contoso.com", [4, 5], Some("ab-12")).unwrap();
    assert!(c.contains("container=\"3\" version=\"5\" expireType=\"endpoint\" endpointId=\"ab-12\" expires=\"0\"/>"));
    assert!(clear_state_body("sip:bob@contoso.com", [0, 0], Some("x\"")).is_err());
}

/// A contact's location: the aggregateState's `endpointLocation` ([MS-PRES] 20180427
/// §3.8.5.1.2.6, p. 124; example §2.2.2.4.3, p. 46), printable and bounded; `none` is none.
#[test]
fn contact_location() {
    let doc = |loc: &str| {
        format!(
            r#"<categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:bob@contoso.com"><category name="state" instance="1"><state xmlns="http://schemas.microsoft.com/2006/09/sip/state" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:type="aggregateState"><availability>3500</availability><endpointLocation>{loc}</endpointLocation></state></category></categories>"#
        )
    };
    let p = parse_categories(&doc("Home_Custom_EndPoint_Location")).unwrap();
    assert_eq!(p.location.as_deref(), Some("Home_Custom_EndPoint_Location"));
    assert_eq!(parse_categories(&doc("none")).unwrap().location, None);
    assert_eq!(parse_categories(&doc("")).unwrap().location, None);
    let long = parse_categories(&doc(&"r".repeat(5000))).unwrap();
    assert_eq!(long.location.unwrap().chars().count(), MAX_LOCATION);
}

/// A contactCard photo of type `exchange` whose `uri` carries the EWS data as escaped XML
/// ([MS-PRES] §2.2.2.7.5; KB4484501; element names per SIPE #91): URL cut after
/// `Exchange.asmx`, mailbox and ChangeKey kept; `displayADPhoto` false hides it; no HTTPS, no URL.
#[test]
fn exchange_photo_from_contact_card() {
    let card = |ad: &str, uri: &str| {
        format!(
            "<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:john@contoso.com\">\
<category name=\"contactCard\" instance=\"0\"><contactCard xmlns=\"http://schemas.microsoft.com/2006/09/sip/contactcard\">{ad}\
<photo type=\"exchange\" updated=\"2015-09-23T15:43:05Z\"><uri>{uri}</uri><hash>CK1</hash></photo></contactCard></category></categories>"
        )
    };
    let escaped = "&lt;ewsUrl&gt;https://mail.contoso.com/EWS/Exchange.asmx/WSSecurity&lt;/ewsUrl&gt;&lt;primarySMTP&gt;john@contoso.com&lt;/primarySMTP&gt;";
    let p = parse_categories(&card("<displayADPhoto>true</displayADPhoto>", escaped)).unwrap();
    assert_eq!(
        p.exchange_photo,
        Some(ExchangePhoto {
            ews_url: "https://mail.contoso.com/EWS/Exchange.asmx".into(),
            mailbox: Some("john@contoso.com".into()),
            hash: Some("CK1".into()),
        })
    );
    // Escaped twice (the text is still escaped after XML parsing).
    let twice = escaped.replace('&', "&amp;");
    assert!(parse_categories(&card("", &twice))
        .unwrap()
        .exchange_photo
        .is_some());
    assert!(
        parse_categories(&card("<displayADPhoto>false</displayADPhoto>", escaped))
            .unwrap()
            .exchange_photo
            .is_none()
    );
    for bad in [
        "https://mail.contoso.com/photo.jpg",
        "&lt;ewsUrl&gt;http://mail.contoso.com/EWS/Exchange.asmx&lt;/ewsUrl&gt;",
        "&lt;ewsUrl&gt;https://a.com/x?y=1&lt;/ewsUrl&gt;",
        "&lt;ewsUrl&gt;&lt;/ewsUrl&gt;",
    ] {
        assert!(
            parse_categories(&card("", bad))
                .unwrap()
                .exchange_photo
                .is_none(),
            "{bad}"
        );
    }
}

/// The diagnosis names type, form and host of each contactCard photo, never the whole URI.
#[test]
fn photo_note_shows_form_only() {
    let xml = "<categories xmlns=\"http://schemas.microsoft.com/2006/09/sip/categories\" uri=\"sip:john@contoso.com\">\
<category name=\"contactCard\" instance=\"0\"><contactCard xmlns=\"http://schemas.microsoft.com/2006/09/sip/contactcard\">\
<displayADPhoto>true</displayADPhoto>\
<photo type=\"default\"><uri>https://photos.contoso.com/p/john.jpg?x=1</uri><hash>1</hash></photo>\
<photo type=\"exchange\"><uri>&lt;ewsUrl&gt;https://mail.contoso.com/EWS/Exchange.asmx&lt;/ewsUrl&gt;</uri><hash>2</hash></photo>\
<photo type=\"other\"><hash>3</hash></photo></contactCard></category></categories>";
    let p = parse_categories(xml).unwrap();
    assert_eq!(
        p.photo_note.as_deref(),
        Some("default: https URL at photos.contoso.com, exchange: embedded EWS at mail.contoso.com, other: no uri, displayADPhoto true (instance 0)")
    );
    let none = xml.replace("<photo", "<x").replace("</photo>", "</x>");
    assert_eq!(
        parse_categories(&none).unwrap().photo_note.as_deref(),
        Some("displayADPhoto true (instance 0)")
    );
}

/// The picture card (observed instance 6, containers 100–400 and 32000): read from the self
/// document and published with `displayADPhoto`.
#[test]
fn picture_card() {
    let doc = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:alice@contoso.com"><category name="contactCard" instance="6" container="100" version="3" expireType="static"><contactCard xmlns="http://schemas.microsoft.com/2006/09/sip/contactcard"><displayADPhoto>false</displayADPhoto></contactCard></category><category name="contactCard" instance="0" container="100" version="9"><contactCard xmlns="http://schemas.microsoft.com/2006/09/sip/contactcard"/></category></categories></roamingData>"#;
    let c = parse_self_picture_card(doc).unwrap().unwrap();
    assert_eq!(c.shown, Some(false));
    assert_eq!(c.versions.into_iter().collect::<Vec<_>>(), [(100, 3)]);
    let none = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:alice@contoso.com"/></roamingData>"#;
    assert_eq!(parse_self_picture_card(none).unwrap(), None);
    let mut v = std::collections::BTreeMap::new();
    v.insert(100, 3);
    let b = publish_picture_body("sip:alice@contoso.com", true, &v).unwrap();
    assert!(b.contains("instance=\"6\" container=\"100\" version=\"3\""));
    assert!(b.contains("instance=\"6\" container=\"32000\" version=\"0\""));
    assert_eq!(
        b.matches("<displayADPhoto>true</displayADPhoto>").count(),
        5
    );
    assert!(publish_picture_body("not an address", true, &v).is_err());
}

/// I-17: the own phone state for a call goes into containers 2 and 3 as a `phoneState`, and is
/// removed again with `expires="0"` ([MS-PRES] v20250520 §2.2.2.7.1, §3.8.5.1.1).
#[test]
fn phone_state_publication_and_removal() {
    let ep = "a1b2c3d4-0000-1111-2222-333344445555";
    let body = publish_phone_state_body(
        "sip:alice@contoso.com",
        ep,
        Some(PhoneActivity::OnThePhone),
        [3, 4],
    )
    .unwrap();
    let root = commscraft_xml::parse(&body, &Limits::default()).unwrap();
    let pubs: Vec<&Element> = root
        .child("publications")
        .unwrap()
        .children_named("publication")
        .collect();
    assert_eq!(pubs.len(), 2);
    let instance = phone_state_instance(ep).to_string();
    for (p, (container, version)) in pubs.iter().zip([("2", "3"), ("3", "4")]) {
        assert_eq!(p.attr("categoryName"), Some("state"));
        assert_eq!(p.attr("container"), Some(container));
        assert_eq!(p.attr("version"), Some(version));
        assert_eq!(p.attr("instance"), Some(instance.as_str()));
        assert_eq!(p.attr("expireType"), Some("endpoint"));
        let st = p.child("state").unwrap();
        assert_eq!(st.attr("xsi:type"), Some("phoneState"));
        assert_eq!(st.child("availability").unwrap().text(), "6500");
        assert_eq!(
            st.child("activity").unwrap().attr("token"),
            Some("on-the-phone")
        );
    }
    // A meeting's audio says so.
    assert!(publish_phone_state_body(
        "sip:alice@contoso.com",
        ep,
        Some(PhoneActivity::InAConference),
        [0, 0]
    )
    .unwrap()
    .contains("token=\"in-a-conference\""));
    // Removed when the call ends.
    let gone = publish_phone_state_body("sip:alice@contoso.com", ep, None, [5, 6]).unwrap();
    assert_eq!(gone.matches("expires=\"0\"").count(), 2);
    assert!(!gone.contains("phoneState"));
    // Not with a hostile endpoint ID.
    assert!(publish_phone_state_body("sip:alice@contoso.com", "x\"y", None, [0, 0]).is_err());
}

/// I-16: `lastActive` of the aggregateState ([MS-PRES] v20250520 §2.2.2.7.1, p. 52; example
/// "2008-01-11T19:06:03").
#[test]
fn last_active_of_the_aggregate_state() {
    assert_eq!(utc_seconds("2008-01-11T19:06:03"), Some(1_200_078_363));
    assert_eq!(utc_seconds("2008-01-11T19:06:03.250Z"), Some(1_200_078_363));
    assert_eq!(utc_seconds("1970-01-01T00:00:00"), Some(0));
    assert_eq!(utc_seconds("2026-12-03T12:00:00Z"), Some(1_796_299_200));
    for bad in [
        "",
        "2008-13-01T00:00:00",
        "2008-01-11 19:06:03",
        "x-y-zT1:2:3",
        "1969-12-31T23:59:59",
    ] {
        assert_eq!(utc_seconds(bad), None, "{bad}");
    }
    let doc = r#"<categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:carol@contoso.com"><category name="state" instance="0" publishTime="2008-01-11T19:06:03"><state xmlns="http://schemas.microsoft.com/2006/09/sip/state" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:type="aggregateState" lastActive="2008-01-11T19:06:03"><availability>18500</availability></state></category></categories>"#;
    let p = parse_categories(doc).unwrap();
    assert_eq!(p.availability, Some(18500));
    assert_eq!(p.last_active, Some(1_200_078_363));
}

/// PR-53: a delegate's subscription carries `delegation` (§2.2.2.4.1, p. 42), and a subscriber
/// entry with it in its context marks a person whose calls the user manages (§2.2.2.6.1, p. 49).
#[test]
fn delegation_in_both_directions() {
    let b = batch_body(
        "sip:boss@contoso.com",
        &["sip:dave@contoso.com".into(), "sip:x@contoso.com".into()],
        1,
        true,
        &["SIP:Dave@contoso.com".into()],
    )
    .expect("body");
    assert!(b.contains(r#"<resource uri="sip:dave@contoso.com"><context><subscriptionContext xmlns="http://schemas.microsoft.com/2008/09/sip/SubscriptionContext" majorVersion="1" minorVersion="0"><watcher><contactList/></watcher><delegation/></subscriptionContext></context></resource>"#));
    assert!(b.contains(r#"<resource uri="sip:x@contoso.com"><context><subscriptionContext xmlns="http://schemas.microsoft.com/2008/09/sip/SubscriptionContext" majorVersion="1" minorVersion="0"><watcher><contactList/></watcher></subscriptionContext></context></resource>"#));
    let doc = r#"<roamingData xmlns="http://schemas.microsoft.com/2006/09/sip/roaming-self"><subscribers xmlns="http://schemas.microsoft.com/2006/09/sip/presence-subscribers"><subscriber user="boss@contoso.com" displayName="Boss" acknowledged="false" type="sameEnterprise"><context><subscriptionContext xmlns="http://schemas.microsoft.com/2008/09/sip/SubscriptionContext" majorVersion="1" minorVersion="0"><watcher><contactList></contactList></watcher><delegation/></subscriptionContext></context></subscriber><subscriber user="a@contoso.com" displayName="A" acknowledged="true"><context><subscriptionContext xmlns="http://schemas.microsoft.com/2008/09/sip/SubscriptionContext" majorVersion="1" minorVersion="0"><watcher><contactList/></watcher></subscriptionContext></context></subscriber><subscriber user="f@contoso.com" displayName="F" acknowledged="true"><context><subscriptionContext xmlns="urn:other"><delegation/></subscriptionContext></context></subscriber></subscribers></roamingData>"#;
    let l = parse_subscribers(doc).expect("parsed").expect("list");
    let bosses: Vec<&str> = l
        .iter()
        .filter(|s| s.delegator)
        .map(|s| s.uri.as_str())
        .collect();
    assert_eq!(
        bosses,
        ["sip:boss@contoso.com"],
        "only the subscription context's own namespace"
    );
}

/// PR-54 (I-26): the device of the aggregateState (§2.2.2.7.1, p. 54; §3.8.5.1.2.6, pp. 122–123) and
/// the video capability of the services category (§2.2.2.7.3, pp. 55–57); a client without a
/// camera publishes render and capture false (seen in the lab) – not video capable.
#[test]
fn device_and_video_capability() {
    let doc = |state: &str, video: &str| {
        format!(
            r#"<categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:carol@contoso.com"><category name="state" instance="0"><state xmlns="http://schemas.microsoft.com/2006/09/sip/state" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:type="aggregateState"><availability>3500</availability>{state}</state></category><category name="services" instance="0"><services xmlns="http://schemas.microsoft.com/2006/09/sip/service"><service uri="sip:carol@contoso.com"><capabilities><text render="true" capture="true"/>{video}</capabilities></service></services></category></categories>"#
        )
    };
    let p = parse_categories(&doc(
        "<device>Mobile</device>",
        r#"<video render="true" capture="true"/>"#,
    ))
    .expect("parsed");
    assert_eq!(p.device.as_deref(), Some("mobile"));
    assert_eq!(p.video, Some(true));
    let p = parse_categories(&doc(
        "<device>toaster</device>",
        r#"<video render="false" capture="false"/>"#,
    ))
    .expect("parsed");
    assert_eq!(
        p.device.as_deref(),
        Some(""),
        "only the documented device types"
    );
    assert_eq!(p.video, Some(false));
    let p = parse_categories(&doc("", "")).expect("parsed");
    assert_eq!((p.device.as_deref(), p.video), (Some(""), Some(false)));
    let none = r#"<categories xmlns="http://schemas.microsoft.com/2006/09/sip/categories" uri="sip:carol@contoso.com"/>"#;
    let p = parse_categories(none).expect("parsed");
    assert_eq!(
        (p.device, p.video),
        (None, None),
        "nothing said, nothing changed"
    );
}
