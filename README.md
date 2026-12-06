# CommSCraft

<img src="assets/branding/CommSCraft-flat-icon.svg" width="152" alt="CommSCraft fox wearing a communications headset" />

CommSCraft is a **clean-room, open-source Linux client for Skype for Business Server** (and Lync
Server 2013 and later), built from Microsoft's public Open Specifications, IETF RFCs and ITU-T
Recommendations. It follows the conventions of the [storytold Crafting Apps](https://github.com/storytold)
(WordCraft, GridCraft, DeckCraft, …): pure Rust where possible, measured parity with the target
application, a ranked work list, and nothing copied from Microsoft products.

> **Stage: M1 (sign-in), M4, M5 (video), M6 (viewing shared screens) and M7 (Exchange and extras) closed, pre-alpha.** Sign-in, presence, instant messaging (1:1 and group),
> address book search, audio and video calls (with transfer, forwarding, team and delegate calls) and meetings exist as building
> blocks that pass offline tests and whose main flows also ran in the owner's private lab (58 crates,
> 915 tests) and can be used through the command-line tool `commscraft-cli`. `verified-interoperable` stays reserved
> for the owner's runs on authorized servers. The desktop client `commscraft` (egui) signs in and offers chat (1:1 and group), presence, audio and video calls and viewing shared screens through the same session engine, also `tested-in-lab`; persistent chat rooms tested offline; meeting content with polls and voting. Read [`ROADMAP.md`](ROADMAP.md)
> for where the project stands.

CommSCraft is not affiliated with, endorsed by or sponsored by Microsoft. "Skype for Business",
"Lync" and "Microsoft" are trademarks of Microsoft Corporation; they are used here only to describe
what CommSCraft interoperates with.

## What CommSCraft is meant to do

Sign in to an on-premises Skype for Business Server (2015, 2019 or Subscription Edition) from Linux
and take part in daily work the way the Windows desktop client does:

- sign-in (NTLM, Kerberos, TLS-DSK with client certificate), registration and in-band provisioning;
- presence, contact list, address book search, photos;
- instant messaging 1:1 and in conferences;
- audio and video calls (G.711, G.722, H.264 UC) with ICE, TURN and SRTP;
- conferences (join, lobby, roles, A/V, muting), call features (forwarding, hold, transfer);
- viewing desktop and application sharing;
- Exchange integration (calendar state, out-of-office note, conversation history).

What it will **not** do: connect to Skype for Business Online (retired by Microsoft) or Microsoft
Teams; implement codecs that need a Microsoft licence (RTAudio, RTVideo); telephony with phone
numbers (dialling numbers, emergency calls, voicemail, call park, response groups); PowerPoint
slides in meetings. Details:
[`docs/target-app-parity.md`](docs/target-app-parity.md).

## What works today

Status from [`docs/target-app-parity.md`](docs/target-app-parity.md) (2026-12-05): of 52 client
functions, 37 are implemented and tested offline as a whole, 6 in parts, 0 not started.

| Area | In the code (tested offline) | Not yet |
|---|---|---|
| Sign-in | Autodiscover (HTTPS only), DNS SRV, TLS 1.2/1.3, NTLM, Kerberos and TLS-DSK with a user certificate, each with MS-SIPAE signing, registration with GRUU, home-pool redirect, keep-alive, in-band provisioning, sign-out | – |
| Presence and contacts | own state, contacts' presence (live), contact list (read and edit, on the server or in Exchange), privacy relationships and blocking, address book search, distribution lists, offline address book, contact photos (directory and Exchange), the people whose calls the user manages (listed first, as in the Windows client) and telling one's own delegates, "Mobile" and "Video capable" after a contact's status | calendar and out-of-office state |
| Instant messaging | 1:1 with typing indicator, group conversations (ad-hoc conference, invitations, delivery reports), persistent chat rooms in the CLI and the desktop client (tested offline; Skype for Business Server 2019 has none) | rich text |
| Audio calls | G.722 and G.711, SRTP, ICE, MS-TURN relay over UDP (IPv4 and IPv6) and over TCP 443 (pseudo-TLS), DTMF, mute, hold/resume, early media, call admission control, ALSA/PipeWire devices; ringing, notification sound and music on hold (the approved CommSCraft sound pack, or a WAV file of the user's; `off` and a volume per sound) | – |
| Meetings | schedule, join by address or meeting link, lobby, roster, audio and video in the A/V MCU (SRTP/SSRTP), mute yourself; view what others share (screen or window); whiteboards (shown and drawn on: pen, highlighter, line, text, eraser), polls (created, with voting) and slides of the meeting (count and position); new whiteboards and polls; as presenter: admit, roles, lock, remove, mute others or the audience; share your own screen or a window (`tested-in-lab`) | — |
| Call features | call back, anonymous callers, calls from gateways shown with the caller's number, early media, call transfer (blind and with consultation), call forwarding and simultaneous ring to SIP addresses, team and delegate calls | – (telephony with phone numbers is no goal: no dialling of numbers, emergency calls, voicemail, call park or response groups) |
| Video, screen sharing | video calls and meeting video (H.264), viewing shared screens (1:1 and in meetings) and windows shared over RDP (1:1 and in meetings), sharing one's own screen or a window 1:1 | sharing one's own screen in meetings |
| Exchange | contact photos, contact list (unified contact store), calendar state and out-of-office note (own and contacts'), conversation history | – |

**Beyond Windows parity** (Modern Client Extensions, local only, not counted in the parity
figures): the connection quality of a running audio call – loss and jitter both ways, round
trip, codec, path and encryption, rated good / fair / poor with hints in plain language, measured
on the device from RTP/RTCP (desktop client: bars in the call window, details on click; CLI
`/quality`; `tested-in-lab`); voice enhancement of the microphone – echo cancellation (on by
default), noise suppression in three levels and automatic gain control, computed on the device
with `sonora`, a pure Rust port of WebRTC's audio processing (options: audio device; CLI `/voice`;
`tested-in-lab` with the Windows client); the search also finds the messages of this session's
conversations and the loaded Exchange history, without fetching or storing anything for it
(`tested-offline`); the camera's background blurred or replaced by a picture, with an on-device
person segmentation (MediaPipe Selfie Segmentation through tract, bundled), shown in the
preview, switchable during a call, and no camera picture is sent if the effect fails (options:
video device; CLI `/background`; `tested-in-lab` with the Windows client); an **avatar instead
of the camera** – a drawn head and shoulders with skin tone, hair colour and style, top and
background to choose, whose mouth moves with the own voice (never while muted), sent as ordinary
video without opening the camera, marked "Avatar" at the own picture in a call (options: video
device; CLI `/background avatar`; `tested-offline`); live captions of the
other side, written out on the device with OpenAI's Whisper run by tract (call window: More →
Live captions; CLI `/captions on|off [de|en|auto]`; `tested-in-lab`). Where a GPU helps, Whisper
runs on it (own compute shaders over Vulkan, AMD, Intel and NVIDIA): the first utterances are
timed on the GPU and on the CPU, and the encoder and the decoder each keep the faster side, since
a weak integrated GPU is slower than the CPU (`COMMSCRAFT_MODELS_GPU=cpu` keeps the CPU,
`renderD129` forces that GPU; `tested-in-lab`). The Whisper model is not
bundled: a **setup assistant** at the first start (later in Options, page Audio device, "Local
models") offers it per function with its size, licence and source, downloads it only after
your confirmation from
[onnx-community/whisper-small](https://huggingface.co/onnx-community/whisper-small) at the
revision this release names (about 1.5 GB), checks every file (SHA-256) and installs it in
`~/.local/share/CommSCraft/models/` (Flatpak: `~/.var/app/io.github.NelvinBHV.CommSCraft/data/CommSCraft/models/`);
a new release offers an update. On the command line: `commscraft-cli models list|install|remove`.
The captions can be translated (German to English, English to German) with OPUS-MT of the
University of Helsinki, also run by tract and set up by the assistant (about 0.6 GB per pair;
call window More → translate captions; CLI `/translate off|en|de`; `tested-in-lab`). A
**transcript** of the captions is saved only with the consent of all participants: CommSCraft
asks in the call's chat – in a meeting with a poll –, writes only while everyone present has
agreed (someone joining later pauses it), a "no" or "stopp"/"stop" from anyone ends it and
discards the file; the
captions of all speakers (the others and your own microphone) go with time and speaker to
`Documents/CommSCraft` (call window More → Save a transcript; `tested-in-lab`). Ctrl+M mutes
or unmutes the call; **push-to-talk** keeps a call muted and speaks only while the space bar is
held; both also as the desktop's global shortcuts through the GlobalShortcuts portal, confirmed in
the desktop's own dialog (options: audio device; `tested-offline`). Speaker and microphone can be
**switched during a call** (the devices open again, the call goes on), also from the footer;
a chosen device that is unplugged leaves the call on the default device until it is back
(`tested-offline`). The camera picture can be **framed automatically** (you stay in the middle,
zoomed in at most 1.6 times, eased) and **brightened** when it is dark, both from the person
segmentation on the device (options: video device; CLI `/improve`; `tested-offline`). A **data
saver** for weak connections keeps the own video to one stream of at most 250 kbit/s at 15
frames/s and asks the others for a smaller picture – only settings CommSCraft controls itself
(options: video device; `tested-offline`). **Conversations can be pinned** to the top of the
list (kept on this device), and a **command palette** (Ctrl+Shift+P) finds views, status,
options, call actions and people to chat with (`tested-offline`).

## Building and running

Requirements: Rust (stable) and the ALSA development files (`libasound2-dev` / `alsa-lib`).
CommSCraft needs a **Wayland** session (X11 is not supported). Received video needs **Linux 6.12 or newer** with Landlock enabled: its decoder runs only in the
full kernel sandbox (on an older kernel, e.g. Ubuntu 24.04's 6.8, use its newer HWE kernel;
`COMMSCRAFT_VIDEO_UNCONFINED=1` decodes without the sandbox at your own risk).
The Flatpak takes the camera through the desktop's Camera portal: PipeWire needs camera
support (standard in most distributions; on Gentoo `media-video/pipewire[v4l]`).
The notification area icon needs a StatusNotifierItem host: built into KDE Plasma, Xfce,
Cinnamon, MATE, Budgie, LXQt and waybar; on GNOME the extension “AppIndicator and
KStatusNotifierItem Support”.

```
cargo build --release
./target/release/commscraft-cli audio-check            # local microphone/speaker check, no network
./target/release/commscraft-cli interactive --aor sip:USER@DOMAIN --user NTLM_USER --domain NTLM_DOMAIN --authorized
```

`commscraft-cli` connects to a server only with `--authorized`: it is meant for runs on systems you
are allowed to test. In `interactive` mode the commands are `/contacts`, `/status`, `/chat`,
`/group`, `/invite`, `/join`, `/search`, `/call`, `/answer`, `/hangup`, `/dtmf`, `/mute`, `/to`,
`/end`, `/quit`; `commscraft-cli` without arguments prints the full usage.

The desktop client is in progress: it signs in from its sign-in screen (NTLM, Kerberos, TLS-DSK;
Autodiscover or a given server) and offers chat, chat rooms, presence, audio and video calls,
viewing shared screens and meetings in the operating structure of the Windows client (a narrow
main window with tabs, conversations and calls in windows of their own, options) with its own
look; `--demo` shows the interface
with made-up data and no network connection at all:

```
./target/release/commscraft                              # sign-in screen; --ca-file PEM for an enterprise CA
./target/release/commscraft --demo                       # German or English from LANG; --lang de|en
```

Fonts: built with `CRAFT_FONTS_DIR=/path/to/craft-fonts` (https://github.com/storytold/craft-fonts;
release builds always) it embeds Inter and the script and symbol faces of craft-fonts; without it,
it uses a system sans font (fontconfig). Emoji come from the bundled Noto Emoji, the icons from the
bundled Lucide subset. Screens and the capability gates are described in
[`docs/ui/README.md`](docs/ui/README.md).

## How the work is documented

| File | Content |
|---|---|
| [`ROADMAP.md`](ROADMAP.md) | Stage, headline numbers, progress log |
| [`docs/roadmap.md`](docs/roadmap.md) | Milestones, current focus, alpha gate |
| [`docs/releases.md`](docs/releases.md) | Releases: version from the measured feature parity with the Windows client (now 93 %, version 0.93.8), Flatpak bundle and how to install it |
| [`docs/gaps.md`](docs/gaps.md) | Ranked list of everything missing or unresolved |
| [`docs/interop-tests.md`](docs/interop-tests.md) | Test cases only the owner runs against a real server, each with a default |
| [`docs/security.md`](docs/security.md) | Security by design: threat model and the rules every crate follows |
| [`docs/target-app-parity.md`](docs/target-app-parity.md) | The target client and the 52 functions with their evidence status |
| [`docs/architecture.md`](docs/architecture.md) | Layers and crates |
| [`docs/protocol/`](docs/protocol/) | The protocol analysis: evidence per protocol, function matrix, conflicts/gaps/open points, source registers |
| [`AGENTS.md`](AGENTS.md) | Rules for contributors and AI agents (clean room, evidence, security) |

## Clean room and sources

- Protocol behaviour comes from Microsoft Open Specifications ([MS-SIPAE], [MS-SIPREGE], [MS-PRES],
  [MS-ICE2], [MS-SDPEXT], …), IETF RFCs and Internet-Drafts, and ITU-T Recommendations. Every
  requirement is cited by document, edition, section and page.
- Specification PDFs are **not** stored in this repository; only our own descriptions with citations.
- No code, assets, icons or text are taken from Microsoft products. Third-party open-source
  implementations are read only to confirm behaviour and are cited as secondary evidence; their code
  is not copied.
- Interoperability tests against real servers are run only by the project owner on authorized
  systems ([`docs/interop-tests.md`](docs/interop-tests.md)); their results are not published.
  All work in this repository is verified offline.

## License

CommSCraft is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Copyright (c) 2026 the CommSCraft contributors.
