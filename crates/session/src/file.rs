//! 1:1 file transfer in the engine ("send a file"): the INVITE with the data stream and the
//! offer of the file, the receiver's answer, the final offer after ICE and the control messages
//! in INFO (`commscraft-ft`); the file itself goes through the data stream (the adapter).
//!
//! The flow as observed between two Windows clients in the owner's lab: the sender's INVITE is
//! `multipart/mixed` with the SDP part (`Content-Disposition: session; handling=optional;
//! ms-proxy-2007fallback`) and the `publishFile` request (`Content-Disposition: render;
//! handling=optional`, quoted-printable); the receiver answers 200 OK at once (the data stream
//! is set up while the user decides); the sender's re-INVITE carries the final offer; the user's
//! decision and the download go as INFO in the dialog; the sender ends it with BYE.

use super::call::{CallState, Extras};
use super::*;
use commscraft_ft as ft;

/// The boundary of our INVITE's `multipart/mixed` body.
const FILE_BOUNDARY: &str = "CommSCraft_file_offer";

/// A file transfer call: the file and whether we send it.
#[derive(Debug, Clone)]
pub(crate) struct FileCall {
    pub file: ft::FileInfo,
    pub sending: bool,
}

/// The data stream offer and the offered file of an INVITE, if it offers a file.
pub(crate) fn incoming(m: &Message) -> Option<(Vec<u8>, ft::FileInfo, u32)> {
    let ct = m.single("Content-Type").ok().flatten()?.to_string();
    if !ct.to_ascii_lowercase().starts_with("multipart/") {
        return None;
    }
    let body = std::str::from_utf8(&m.body).ok()?;
    let parts = pres::split_multipart(body, &pres::boundary(&ct)?).ok()?;
    let mut offer = None;
    let mut file = None;
    for p in parts.iter().take(8) {
        let pct = p.content_type.to_ascii_lowercase();
        if pct.starts_with("application/sdp") && sdp::file::offered(p.body.as_bytes()) {
            offer = Some(p.body.as_bytes().to_vec());
        } else if pct.starts_with(ft::CONTENT_TYPE) {
            if let Ok(ft::Message::Publish { file: f, request }) = control(p.body.as_bytes()) {
                file = Some((f, request));
            }
        }
    }
    let (file, request) = file?;
    Some((offer?, file, request))
}

/// A control message as sent: plain, or quoted-printable (the INVITE's part, observed).
pub(crate) fn control(body: &[u8]) -> Result<ft::Message, ft::Error> {
    let plain = std::str::from_utf8(body)
        .map_err(|_| ft::Error::Encoding)
        .and_then(ft::parse);
    match plain {
        Ok(m) => Ok(m),
        Err(e) => ft::decode_quoted_printable(body)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .map_or(Err(e), |s| ft::parse(&s)),
    }
}

impl<R: Random> Engine<R> {
    /// `SendFile`: an INVITE offering `file` with our data stream (`sdp::file::sender_offer`).
    pub(crate) fn send_file(
        &mut self,
        to: &str,
        local: sdp::Local,
        file: ft::FileInfo,
        policy: sdp::Encryption,
        now: u64,
        out: &mut Vec<Output>,
    ) -> Option<CallId> {
        let calls = &self.calls;
        self.file_calls.retain(|c, _| calls.contains_key(c));
        let id = self.start_call_with(
            to,
            local,
            policy,
            Extras {
                file: Some(&file),
                ..Default::default()
            },
            now,
            out,
        )?;
        self.file_calls.insert(
            id,
            FileCall {
                file,
                sending: true,
            },
        );
        Some(id)
    }

    /// The body of our file offer: the SDP and the `publishFile` request (ID 1), as the
    /// Windows sender writes it (observed).
    pub(crate) fn file_offer_body(offer: &str, file: &ft::FileInfo) -> (String, String) {
        let xml = ft::encode_quoted_printable(&ft::publish(1, file));
        let body = format!(
            "--{FILE_BOUNDARY}\r\nContent-Type: application/sdp\r\nContent-Transfer-Encoding: 7bit\r\nContent-ID: <file-sdp@commscraft>\r\nContent-Disposition: session; handling=optional; ms-proxy-2007fallback\r\n\r\n{offer}\r\n\
--{FILE_BOUNDARY}\r\nContent-Type: {}\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Disposition: render; handling=optional\r\n\r\n{xml}\r\n--{FILE_BOUNDARY}--\r\n",
            ft::CONTENT_TYPE
        );
        (
            format!("multipart/mixed;boundary=\"{FILE_BOUNDARY}\""),
            body,
        )
    }

    /// An incoming file offer: the call rings until the adapter answers the data stream
    /// (`AnswerFile`); the user's decision goes as a control message afterwards.
    pub(crate) fn on_incoming_file(
        &mut self,
        req: &Message,
        offer: Vec<u8>,
        file: ft::FileInfo,
        request: u32,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        let calls = &self.calls;
        self.file_calls.retain(|c, _| calls.contains_key(c));
        let Some(id) = self.on_incoming_call(req, offer, call::Incoming::File, now, out) else {
            return;
        };
        let from = self
            .calls
            .get(&id)
            .map(|c| c.peer.clone())
            .unwrap_or_default();
        self.file_calls.insert(
            id,
            FileCall {
                file: file.clone(),
                sending: false,
            },
        );
        out.push(Output::Event(Event::IncomingFile {
            call: id,
            from,
            file,
            request,
        }));
    }

    /// `AnswerFile`: the 200 OK with our data stream (`sdp::file::answer`).
    pub(crate) fn answer_file(
        &mut self,
        id: CallId,
        local: sdp::Local,
        policy: sdp::Encryption,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        let Some(c) = self.calls.get(&id) else { return };
        if !matches!(c.state, CallState::Ringing { .. }) || !self.file_calls.contains_key(&id) {
            return;
        }
        let invite = c.invite.clone();
        let fresh = local
            .key
            .clone()
            .unwrap_or_else(|| sdp::Key::new(0, [0; 30]));
        let answered = if policy != sdp::Encryption::Off && local.key.is_none() {
            Err(sdp::Error::Crypto("no media key"))
        } else {
            sdp::file::answer(&c.offer, &local, fresh, policy)
        };
        match answered {
            Ok((body, data)) => {
                let mut ok = response_to(&invite, 200, "OK");
                for rr in invite.header_values("Record-Route") {
                    ok.push_header("Record-Route", rr);
                }
                ok.push_header("Contact", &format!("<{}>", self.gruu));
                ok.push_header("Content-Type", "application/sdp");
                ok.body = body.into_bytes();
                self.send_plain(ok, now, out);
                let mut kept = local;
                if let (Some(k), Some(tag)) =
                    (kept.key.as_mut(), data.remote_key.as_ref().map(|r| r.tag))
                {
                    k.tag = tag;
                }
                if let Some(c) = self.calls.get_mut(&id) {
                    c.state = CallState::Active;
                    c.policy = policy;
                    c.local = Some(kept);
                }
                out.push(Output::Event(Event::FileData {
                    call: id,
                    data: Box::new(data),
                    controlling: false,
                }));
            }
            Err(e) => {
                self.calls.remove(&id);
                self.file_calls.remove(&id);
                self.answer_call_request(&invite, 488, "Not Acceptable Here", now, out);
                out.push(Output::Event(Event::Notice(format!(
                    "call {id}: file transfer not possible ({e:?})"
                ))));
                Self::call_event(
                    out,
                    Event::CallEnded {
                        call: id,
                        status: 488,
                    },
                );
            }
        }
    }

    /// The receiver's answer to our file offer: the data stream starts with us controlling.
    pub(crate) fn on_file_answer(
        &mut self,
        id: CallId,
        d: Dialog,
        resp: &Message,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        let Some(c) = self.calls.get_mut(&id) else {
            return;
        };
        let key = c.local.as_ref().and_then(|l| l.key.clone());
        let answer = if header_token(resp, "Content-Type").as_deref() == Some("application/sdp") {
            Some(resp.body.clone())
        } else {
            call::sdp_part_of(resp, &sdp::file::offered)
        };
        let data = answer
            .ok_or(sdp::Error::Syntax("no data line in the answer"))
            .and_then(|b| sdp::file::answer_to_offer(&b, key.as_ref(), c.policy));
        match data {
            Ok(data) => {
                c.dialog = Some(d);
                c.state = CallState::Active;
                c.early.clear();
                out.push(Output::Event(Event::FileData {
                    call: id,
                    data: Box::new(data),
                    controlling: true,
                }));
            }
            Err(e) => {
                let mut d2 = d;
                let mut bye = d2.request("BYE");
                self.complete(&mut bye);
                self.send_request(bye, Purpose::Ignore, now, out);
                self.calls.remove(&id);
                self.file_calls.remove(&id);
                out.push(Output::Event(Event::Notice(format!(
                    "call {id}: unusable answer to the file offer ({e:?})"
                ))));
                Self::call_event(
                    out,
                    Event::CallEnded {
                        call: id,
                        status: 488,
                    },
                );
            }
        }
    }

    /// The sender's re-INVITE (final offer after ICE): answered the same way.
    pub(crate) fn on_file_reinvite(
        &mut self,
        id: CallId,
        req: &Message,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        let Some(c) = self.calls.get(&id) else { return };
        let offer = if header_token(req, "Content-Type").as_deref() == Some("application/sdp") {
            Some(req.body.clone())
        } else {
            call::sdp_part_of(req, &sdp::file::offered)
        };
        let (Some(local), Some(offer)) = (c.local.clone(), offer) else {
            let r = response_to(req, 488, "Not Acceptable Here");
            self.send_plain(r, now, out);
            return;
        };
        let key = local
            .key
            .clone()
            .unwrap_or_else(|| sdp::Key::new(0, [0; 30]));
        match sdp::file::answer(&offer, &local, key, c.policy) {
            Ok((body, data)) if c.policy == sdp::Encryption::Off || data.remote_key.is_some() => {
                let mut ok = response_to(req, 200, "OK");
                ok.push_header("Contact", &format!("<{}>", self.gruu));
                ok.push_header("Content-Type", "application/sdp");
                ok.body = body.into_bytes();
                self.send_plain(ok, now, out);
                out.push(Output::Event(Event::FileData {
                    call: id,
                    data: Box::new(data),
                    controlling: false,
                }));
            }
            _ => {
                let r = response_to(req, 488, "Not Acceptable Here");
                self.send_plain(r, now, out);
            }
        }
    }

    /// An INFO with a control message in a file transfer call: to the adapter, always 200 OK.
    pub(crate) fn on_file_info(
        &mut self,
        id: CallId,
        req: &Message,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        match control(&req.body) {
            Ok(message) => out.push(Output::Event(Event::FileControl { call: id, message })),
            Err(e) => out.push(Output::Event(Event::Notice(format!(
                "call {id}: unusable file transfer message ({e:?})"
            )))),
        }
        let r = response_to(req, 200, "OK");
        self.send_plain(r, now, out);
    }

    /// `SendFileControl`: a control message as INFO in the call's dialog.
    pub(crate) fn send_file_control(
        &mut self,
        id: CallId,
        message: &ft::Message,
        now: u64,
        out: &mut Vec<Output>,
    ) {
        if !self.file_calls.contains_key(&id) {
            return;
        }
        let body = match message {
            ft::Message::Publish { request, file } => ft::publish(*request, file),
            ft::Message::Download { request, id, name } => ft::download(*request, id, name),
            ft::Message::Cancel {
                request,
                transfer,
                id: fid,
            } => {
                let name = self
                    .file_calls
                    .get(&id)
                    .map(|f| f.file.name.clone())
                    .unwrap_or_default();
                ft::cancel(
                    *request,
                    *transfer,
                    &ft::FileInfo {
                        id: fid.clone(),
                        name,
                        size: 0,
                    },
                )
            }
            ft::Message::Response {
                request,
                code,
                reason,
            } => ft::response(*request, *code, reason.as_deref()),
            ft::Message::Progress {
                notify,
                transfer,
                from,
                to,
            } => ft::progress(*notify, *transfer, *from, *to),
        };
        let Some(c) = self.calls.get_mut(&id) else {
            return;
        };
        if c.state != CallState::Active {
            return;
        }
        let Some(d) = c.dialog.as_mut() else {
            return;
        };
        let mut m = d.request("INFO");
        self.complete(&mut m);
        m.push_header("Content-Type", ft::CONTENT_TYPE);
        m.body = body.into_bytes();
        self.send_request(m, Purpose::Ignore, now, out);
    }

    /// The file of a file transfer call and whether we send it.
    pub fn file_transfer(&self, id: CallId) -> Option<(&ft::FileInfo, bool)> {
        self.file_calls.get(&id).map(|f| (&f.file, f.sending))
    }
}
