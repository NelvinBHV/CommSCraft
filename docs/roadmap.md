# CommSCraft roadmap: milestones and what's next

> **Last reviewed:** 2026-11-01 · **Last updated:** 2026-12-06 · **Change:** minor (framing, light, data saver, pinned conversations, command palette)

Forward-looking plan. The summary is [`ROADMAP.md`](../ROADMAP.md); the ranked work list is
[`gaps.md`](gaps.md); the function list is in [`target-app-parity.md`](target-app-parity.md).
A milestone is done when its gate passes offline; "verified" always means an interop run by the
owner on an authorized server. Runs in the owner's private lab are shown as `tested-in-lab`; their
details are not published.

## Current focus (the graphical interface; the optional M3 points)

**Offline first**: every gate ends at `tested-offline`; what also ran in the owner's lab is `tested-in-lab`, and
"verified" waits for the owner's runs ([`interop-tests.md`](interop-tests.md)).

| Milestone | State (2026-11-16) | What exists | Missing before the gate |
|---|---|---|---|
| M0 | done | analysis in [`protocol/`](protocol/), workspace, CI, specification test vectors | – |
| M1 | done (tested-offline, tested-in-lab) | discovery (Autodiscover HTTPS-only, DNS SRV, trust model), TLS adapter, NTLM, Kerberos (system GSSAPI) and TLS-DSK with a user certificate + MS-SIPAE, REGISTER (GRUU, refresh, redirect, deregister), keep-alive, provisioning, sign-out, `commscraft-cli` | owner verification |
| M2 | built, tested-offline, tested-in-lab | presence (publish, batch subscriptions, pool resubscribe, container manifest), contact list (read, live, editing), privacy relationships and blocking, 1:1 IM with typing, group IM (ad-hoc conference, invitations, IMDN), offline address book (full and delta files, disk cache, daily update like the Windows client, address book policy, normalization rules), address book search and distribution list expansion (MS-DLX over NTLM/HTTP), contact photos (directory and Exchange), contact list in Exchange (unified contact store), error diagnostics (MS-OCER), session engine, CLI `interactive` | owner verification |
| M3 | in progress | G.711, G.722, ALSA/PipeWire adapter, RTP/RTCP, DTMF, SRTP, SDP, STUN, MS-TURN, MS-AVEDGEA, ICE agent (UDP and TCP relay on 443 with pseudo-TLS), call signalling incl. hold/resume and early media, media core with the MS-RTP RTCP profile, bandwidth management (call admission control) and runtime, CLI `/call` `/answer` `/hangup` `/dtmf` `/mute` `/hold` `/resume` | early answer as the callee, TCP-only mode, own music on hold, bandwidth management for video; owner verification (IT-23 … IT-29) |
| M4 | done (tested-offline, tested-in-lab) | meetings: scheduling (create, list, change, cancel; options, presenters, static meeting), join (focus URI, meeting link), lobby, roster, conference audio via the A/V MCU (SRTP sent, SRTP/SSRTP received), muting ourselves, presenter commands, announcements, call transfer, forwarding, quality reports, team and delegate ringing, delegates and calls on behalf of the boss, meeting options in the running meeting (telephony with phone numbers – PSTN, emergency calls, call park, phone dial-in/out – is no goal since 2026-11-29 and was removed) | owner verification |
| M5 | done (tested-offline, tested-in-lab) | H.264 UC RTP payload (`h264uc`), camera capture, H.264 encoding on the GPU or CPU and decoding (`video-ffmpeg`), video SDP (`sdp::video`), PLI/VSR (`rtp::feedback`), video core (`media::video`) and transport (`call-media`), 1:1 video calls (session and CLI), video in meetings, bandwidth estimation and rate adaptation (`media::rate`), picture control (function 31), the video window process with Landlock and a system call filter, bandwidth management of the video stream | owner verification; by decision not done: temporal enhancement layers, more than three simulcast sizes, Reed-Solomon FEC, GPU decoding without Wayland |
| M6 | done (tested-offline, tested-in-lab) | viewing a shared screen 1:1 and in meetings (video-based screen sharing, H.264 UC), a window shared over RDP 1:1 and in meetings through the application sharing MCU, also in ad-hoc conferences created by `commscraft-cli` (authenticated users are presenters and may share); building blocks: MPPC test vectors | owner verification; sharing one's own screen comes later (not in M6) |
| M7 | done (tested-offline, tested-in-lab) | calendar and out-of-office state from Exchange (function 16), conversation history in Exchange (function 49); meeting content through the web conferencing MCU – whiteboard shown and drawn on, polls with voting, slide count and position (function 44, `tested-in-lab`), persistent chat rooms (function 20, tested-offline: Skype for Business Server 2019 has none) | owner verification; creating meeting content (voicemail and the response group agent are no goal since 2026-11-29; SILK deferred until legal clearance; UCWA not planned) |

| GUI | phases 1–4 done, window structure of the Windows client with an own look (tested-offline, tested-in-lab) | the desktop client `commscraft` with the interface crate `ui` (egui): main window with tabs, conversation and call windows, notifications, menus, options; earlier: shell, chats, contacts, calls, meetings, settings with capability gates; the session adapter (sign-in, contacts, presence, chat 1:1 and group, persistent chat rooms, audio and video calls, viewing shared screens, meetings with their content); local preferences, the address book search; QA report ([`ui/README.md`](ui/README.md)) | the screen reader bridge, video and screen viewing inside meetings, drawing slides and whiteboard ink |

Next steps in order: all milestones from M1 to M7 are closed apart from the owner's verification; the graphical interface (egui) has its four phases done; file transfer 1:1 is done in the CLI and in the desktop client (`tested-in-lab` both ways); the functions still missing in it are listed in gaps row 9; the optional M3 points (some need captures) stay open.

**Beyond Windows parity (Modern Client Extensions):** a separate track of local-only features
that are not counted in the parity figures. Done: the connection quality of a running audio call
(MCE-03) and the voice enhancement of the microphone – echo and noise suppression, gain control
(MCE-01), the search in this session's messages and the loaded history (MCE-06, first part), the camera
background blurred or replaced (#249, first phase). Live captions with Whisper through tract
(MCE-04, first part) are done, on the GPU where that is faster (measured per machine on the first utterances); the translation of the captions with OPUS-MT (also on the GPU where that is faster) and a transcript of the captions with the consent
of all participants are done (no summaries: owner decision); shortcuts and push-to-talk (also
as the desktop's global shortcuts) and switching speaker and microphone during a call, also when a
device is unplugged, an avatar instead of the camera (#249, second phase), automatic framing and
light correction of the camera (MCE-05), a data saver for weak connections (MCE-03), pinned
conversations and a command palette (MCE-06) are done: the track's requested features are
complete.

## Milestones

| ID | Milestone | Functions (target-app-parity #) | Gate |
|---|---|---|---|
| M0 | Foundations | – | Analysis imported; workspace builds; test-vector tests green |
| M1 | Sign-in and registration | 1–8, 50 | Discovery → TLS → NTLM/Kerberos/TLS-DSK → REGISTER → provisioning → sign-out, offline against recorded fixtures; then verified |
| M2 | Presence, contacts, IM | 9–15, 17–19, 46 | Publish/subscribe presence, contact list, address book search, 1:1 and group IM; verified |
| M3 | Audio 1:1 | 21–26, 30, 32, 35 | Call with G.711/G.722 over ICE/TURN with SRTP, hold/resume, DTMF; verified incl. relay through the Edge |
| M4 | Conferences and calls | 40–42, 34, 36, 45 | Schedule/join/lobby/mute; transfer, forwarding, QoE report; verified (33, 37, 39: no goal) |
| M5 | Video | 28, 31 | H.264 UC send/receive in 1:1 and conference; verified |
| M6 | Viewing shared screens | 43 | View a desktop/application share (RDP over RTP); verified |
| M7 | Exchange and extras | 16, 20, 44, 49 (38, 47 no goal, 48 not planned, 51 deferred) | Calendar state, OOF note, conversation history, persistent chat, PSOM content; verified where documented |

Functions 27 (RTAudio, Siren, G.722.1 — not planned: licence terms), 29 (RTVideo — not planned) and 52 (file
transfer — needs captures) stay outside the milestones for now.

## Alpha gate (core workflows)

What a typical Skype for Business user does every day, end to end on Linux against an on-premises
server. Status: **in progress** – the first five workflows exist in `commscraft-cli interactive`;
none is `verified-interoperable` yet.

| Core workflow | Works end to end? |
|---|---|
| Sign in automatically (discovery, authentication, registration) and sign out | built, tested-offline (NTLM only), sign-in tested-in-lab |
| See colleagues' presence and set your own | built, tested-offline, own state tested-in-lab |
| Chat 1:1 and in a group | built, tested-offline, tested-in-lab |
| Call a colleague with audio (incl. through the Edge server) | built, tested-offline (UDP loopback test, TCP relay against a TURN test server), direct calls tested-in-lab |
| Join a scheduled meeting with audio and see who is in it | built, tested-offline, tested-in-lab |
| Watch a colleague's shared screen | no |
