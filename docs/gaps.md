# Where CommSCraft falls short of the Skype for Business client

> **Last reviewed:** 2026-11-01 · **Last updated:** 2026-11-29 · **Change:** minor (creating meeting content, a peer without relay)

The work list, ranked by how much each item blocks the alpha gate in
[`roadmap.md`](roadmap.md#alpha-gate-core-workflows) (**A** = blocks alpha). Each entry says what is
missing, the evidence, and which document tracks it. Agents: pick from the top, check open PRs
first, and update this file when a gap closes.

State of the code (2026-10-31): sign-in, presence, IM (1:1 and group), address book search and
audio calls over UDP exist as tested-offline building blocks and are usable in `commscraft-cli
interactive`; nothing is verified against a real server yet (owner test cases). The list below says
what is still missing per milestone, followed by the open points found in the analysis.

## Blocking (A)

| # | Gap | Evidence / tracking | Milestone |
|---|---|---|---|
| 1 | No `verified-interoperable` results: what ran in the owner's lab is marked `tested-in-lab` in the feature matrix, its details stay private; the remaining questions are owner test cases IT-01 … IT-33 | [`interop-tests.md`](interop-tests.md) | all |
| 2 | Sign-in: nothing open apart from the owner's verification (row 1); NTLM, Kerberos, TLS-DSK with a user certificate, discovery, TLS, registration, provisioning and sign-out exist (tested-offline) | functions 1–8, 50 | M1 |
| 3 | Presence and IM: nothing open apart from the owner's verification (row 1); the contact list in Exchange (unified contact store), the offline address book (full and delta files, disk cache, daily update after a random initial delay, address book policy, normalization rules, search, reverse number lookup), presence (also as colleagues see it, after the container manifest), contact list editing, privacy relationships and blocking, 1:1 and group IM, typing, address book search, distribution list expansion and contact photos (directory and Exchange) exist | functions 9–19 | M2 |
| 4 | Audio 1:1: relays over IPv6 (21; the lab has no IPv6). A peer without any relay candidate is reached through our relay when its addresses are reachable from the Edge (`tested-in-lab`); behind a NAT without relay and without a server-reflexive candidate it cannot be reached by any client – MS-TURN relays only from peers the client sent to (§3.2.4.2), and its public address is unknown; calls with ICE over UDP, TCP host connections (TCP-only mode, artificial active candidate) and the TCP relay (443), TURN, SRTP, G.722/G.711 and DTMF, peer info, early media also of forked calls and the early answer as the callee exist | functions 21–26, 30, 32, 35 | M3 |
| 5 | Conferences and calls: nothing open apart from the owner's verification (row 1; telephony with phone numbers is no goal); scheduling meetings (create, list, change, cancel; presenters, invitees and options; the static meeting), joining meetings (address or link), lobby, conference audio (SRTP sent, SRTP/SSRTP received), muting, announcements and their language, the presenter commands with meeting options in the running meeting, call transfer, forwarding, quality reports and team/delegate ringing, recording meetings, delegates and calls on behalf of the boss exist | functions 34, 36, 40–42, 45 | M4 |
| 6 | Video H.264 UC: nothing open apart from the owner's verification (row 1); video added to a running audio call works both ways (ours `tested-in-lab`, the other side's `tested-offline` – the lab's Windows client has no camera). Not done by decision: temporal enhancement layers (optional – a simulcast stream has "one base layer and 0 or more enhancement layers", [MS-H264PF] §3.1.5.3, p. 23), more than three simulcast sizes (a source request decides what is sent), Reed-Solomon FEC (not specified, PL-06), GPU decoding without a Wayland compositor (measured, file 23: copying the picture back costs more than decoding on the CPU). the RTP payload of one layer (`h264uc`), camera capture, H.264 encoding on the GPU (VA-API) or with libx264, and decoding (`video-ffmpeg`), the video media description (`sdp::video`), PLI and VSR (`rtp::feedback`), the video stream core (`media::video`) and its transport in `call-media`, video calls in the session, bandwidth estimation and rate adaptation (`media::rate`), picture control through SIP INFO (`session::media_control`), simulcast in up to three sizes (`media::video`, CLI) exist, the video window in its own process with Landlock and a system call filter, bandwidth management of the video stream exist | functions 28, 31 | M5 |
| 7 | Viewing shared screens: nothing open apart from the owner's verification (row 1). Sharing one's own screen 1:1 works in the CLI (ScreenCast portal, PipeWire, video-based screen sharing, `tested-in-lab`); in the desktop client too (Present menu, `tested-in-lab`); in meetings through the application sharing MCU (`tested-offline`, the lab run needs the owner at the desktop's screen dialog). Viewing a window shared over RDP and a screen shared by video, 1:1 and in meetings, also in ad-hoc conferences created by `commscraft-cli`, exists (`tested-in-lab`) | function 43 | M6 |
| 8 | Exchange and extras: nothing open apart from the owner's verification (row 1; persistent chat needs a Skype for Business Server 2015 pool, IT-05) whiteboards and polls are created (the OC package of MS-PSOM §3.2.4.1.4), whiteboards shown and drawn on in the desktop client, polls voted on, slides counted and followed (`tested-in-lab`) (SILK deferred until the owner's legal clearance; UCWA not planned); the calendar and out-of-office state, the conversation history in Exchange and voicemail (list, listening; the service needs Exchange UM), the response group agent and persistent chat exist (tested-offline) | functions 20, 44 | M7 |
| 9 | Graphical user interface (egui): all four phases done (QA report in [`ui/README.md`](ui/README.md#qa-phase-4-of-the-earlier-three-pane-layout)), then the window structure of the Windows client with an own look (main window with tabs, conversation and call windows, notifications, menus, options with 13 areas; what is not built is disabled with the reason; telephony is no goal); phases 1–3 exist (screens with capability gates; local preferences and favourites; the address book search on the server; the session adapter with sign-in, contacts, presence, chat 1:1 and group, audio calls, meetings – `tested-in-lab` in its main flows; persistent chat rooms – tested offline; contact photos, appointments from Exchange and the password in the keyring on request, distribution groups in the contact list, editing the contact list (also in Exchange), the New view and relationships, the personal note, be right back, off work, reset status and the status automation when idle, meeting control (lobby, roles, remove, lock, mute), joining by link, planning, changing and cancelling meetings, the meeting audio and joining with video (connected), viewing a screen a Windows participant shares in a meeting – `tested-in-lab`;  saving and reading IM conversations in the Exchange Conversation History folder, rating calls, chats that start and arrive as in the Windows client, calls with embedded video on the conversation window's stage and the self view, tabbed conversations, speaker and microphone chosen separately and their device test, meeting options and grouped participants, the meeting entry info and the join meeting audio question, call lines in the conversation, the contact menu, reopening conversations after signing in, the offline address book, emoticons, the contact card, ending a meeting for everyone, contact photos over UCWA (also for distribution group members), copying a contact to another group and appearing offline – `tested-in-lab`; alphabetical sorting regardless of case and accents, the add menu, the meeting options dialog and the fonts and icons (craft-fonts, Noto Emoji, Lucide) – `tested-offline`; attended transfer from the interface, autostart and the sound device for calls – `tested-offline`; desktop notifications through the notification service of the desktop (`org.freedesktop.Notifications`: incoming calls with answer and decline, invitations, new messages while the window is not seen – shown by the session worker, so also while the window gets no frames), a notification area icon with the own status and a menu (open, status, notifications off, quit; closing the window keeps CommSCraft running there) and SIP compression as a sign-in option – `tested-in-lab`; spell checking in the composer (Hunspell dictionaries through zspell; misspelled words underlined, suggestions on a right click) – `tested-offline`; formatted messages (`text/html` received and shown bold, italic, underlined, struck through and coloured; our own messages in the font set in the options, sent formatted where the other side accepts it – as RTF where it takes RTF, whose colour the Windows client shows) – `tested-in-lab`; video calls and viewing screens shared 1:1, meeting content with voting – `tested-in-lab`); the options without gaps: emoticons shown or as typed, Do not disturb while the own screen is shared, conversations from strangers declined, the own picture shown or hidden (`tested-in-lab`), how to join a meeting's audio, where recordings go – `tested-offline`; the whiteboard shown and drawn on – `tested-in-lab`; missing: the Linux screen reader bridge (waits for AccessKit on zbus 6) and IM to signed-out contacts ("offline messages": not publicly specified; the Windows client gets the same 480) | [`ui/README.md`](ui/README.md) | GUI |

## Open points from the analysis – closed (2026-10-31)

Full list with status: [`protocol/conflicts-gaps-open-points.md`](protocol/conflicts-gaps-open-points.md);
evidence of the closing pass: [`protocol/evidence/39-evidence-for-open-points.md`](protocol/evidence/39-evidence-for-open-points.md)
(OB-39 … OB-51).

No point needs more document research. Of 25 open points, 22 are closed by a normative source, by
design or as not needed; of 19 gaps, 16 are closed or no evidence problem (counted from the
generated list, 2026-10-31). What remains is server or
Windows-client behaviour that only a capture can show. These are the owner test cases in
[`interop-tests.md`](interop-tests.md). Each one has a default, so none blocks offline work.

| Closed how | Points |
|---|---|
| Normative source found (fourth pass) | O-AW-1 (OB-39), O-TU-1 (OB-41), O-IC-1 (OB-42), O-NL-1 (OB-43), O-DL-1 + K-DL-1 (OB-44), O-RD-2 (OB-45), O-QE-1 (OB-47), O-EX-1/2/4/5 + L-15 (OB-48) |
| Closed by interop (`tested-in-lab`) | O-CP-1, O-CP-3, K-CP-1: header layout, bit order and offset coding settled; `commscraft-cli --compression` negotiates compression |
| By design | O-EX-3 (OB-49), L-03 and L-07 (OB-51) |
| Earlier passes | O-SIP-1, O-PR-1, O-AD-1, O-AD-2, O-CP-2, O-PV-3, O-BW-1, L-01 … L-10, L-12, L-14, L-17, L-18 |
| Sources obtained during development | L-19 (ITU-T G.711/G.722 incl. digital test sequences, 2026-10-28) |

| Interop test | Point | Default until tested |
|---|---|---|
| IT-01 | O-CB-1 Join Manager with a non-Windows `User-Agent` | Browser page, focus URI from the HTML |
| IT-02 | O-RD-1 pre-connection PDU for desktop sharing | None, configurable |
| IT-03 | O-RD-2 sharer towards a viewer without RemoteFX | Advertise only implemented codecs |
| IT-04 | L-11 typing indicator body | Secondary format (OB-16) |
| IT-05 | L-16 persistent chat INVITE/INFO | Secondary values (OB-17) |
| IT-06 | L-13 SfB transfer headers | RFC flow plus documented MS headers |
| IT-07 … IT-11 | Conflicts K-RE-1, K-CA-1, K-CS-2, K-E9-1, K-CK-1 | Decision recorded in the conflict |
| IT-13 | O-EX-3 (optional) | Own layout |
| IT-14 | NTLM flags offered by current servers (OB-43) | Refuse weaker offers |
| IT-15 | Client version policy and the CommSCraft User-Agent (RG-50) | Report the block to the user |
| IT-16 | SIP access points in the unauthenticated Autodiscover Domain resource; HTTPS on lyncdiscover | DNS SRV |
| IT-17 | Registrar redirect to the home pool (O-RG-1) | Signed TLS redirect only |
| IT-18 | TLS 1.2 handshake with the pool (SfB 2015 CU9+/2019 CU1+) | No TLS 1.0/1.1 |
| IT-19 | First complete sign-in with `commscraft-cli` | – |
| IT-20 | K-CI-3 invitation INVITE (`application/ms-conf-invite+xml`) of the Windows client | Reported only; join with `/join N` |
| IT-21 | Group IM against the conferencing server | – |
| IT-22 | O-IC-2 length rule for STUN-02 checks with MI and FINGERPRINT | RFC 5389 rule |
| IT-23 | First audio call (inside and through the Edge) | Encryption as provisioned, no plaintext fallback |
| IT-24 | Audio call with UDP blocked (TCP relay on 443) | UDP first, TCP relay as additional candidates |
| IT-25 | Hold and resume in both directions | No audio sent while held |
| IT-26 | Long call (≥ 5 min) with RTCP reports | Peer and server accept our MS-RTP reports |
| IT-27 | Address book search with NTLM channel bindings | Bound to the TLS connection (issue #42) |
| IT-28 | Call with early media (announcement or gateway) | No speech sent before the answer; PRACK for reliable 183 |
| IT-29 | Calls with call admission control enabled | Refused paths not used; reservation cancelled at the end |
| IT-30 | Join a meeting with audio (link, lobby, mute) | Meeting link without credentials; nothing joined without the command |
| IT-31 | Calls in from a gateway, call back | The caller's number shown; numbers are not dialled |
| IT-32 | Call transfer (blind, with consultation, being transferred) | REFER only in a call dialog; Replaces only for our own calls |
| IT-33 | Call forwarding and simultaneous ring | Only checked targets published; private category |

## Not planned for now

| Function | Reason |
|---|---|
| RTAudio | Bitstream not public; Microsoft states a licence is required |
| RTVideo | VC-1 standard is paid; frame-caching patent active (until ~2027 per Google Patents) |
| G.722.1 / Siren | Only under Polycom's licence terms (personal, not transferable, no sublicences, trademark display); not compatible with an openly redistributable client; the ITU reference code is © Polycom |
| SILK | Reference code excludes patent licences |
| File transfer 1:1 | No public specification; only secondary sources |
| Telephony with phone numbers | Not a goal (owner): dialling numbers, emergency calls with location, voicemail, call park, response group agent, phone dial-in/dial-out of meetings |
| PowerPoint slides in meetings | Not a goal (owner): shown through the Office Online Server, whose support ends on 2026-12-31 |
