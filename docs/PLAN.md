# Plan: tgcalls-rs

## Goal

A Telegram client written in Rust (tgrs, on grammers) makes and takes calls with this
library, and the person at the other end uses any official app. "Done" means everything
tgcalls does, over the same protocols, with no C or C++ in the default build: private
calls, voice chats, video, screen sharing and encrypted conferences.

## Decisions

Asked:

- License: AGPL-3.0.
- Branch: `feat/calls`; `master` holds only the template and its initialisation.
- Order: private voice calls, group voice chats, private video, group video and screen
  sharing, encrypted conferences.
- Contents: a library and a small test command line; no user interface.
- C code: pure Rust by default; codecs in C, or in hardware, only as features that are off
  by default.
- Devices: microphone, speakers, camera and screen in a separate optional crate; the call
  library takes and returns samples and frames.
- Platforms: Linux first, then Windows.

Chosen (details in [DECISIONS.md](DECISIONS.md)):

- The protocol does no IO: packets, time and samples go in, packets, deadlines and events
  come out. A thin tokio driver owns the sockets.
- Version 11.0.0 comes first: it is what official apps use by default. 7.0.0 to 13.0.0
  follow.
- `str0m` for ICE, DTLS, SRTP and data channels, with its pure Rust cryptography;
  `sctp-proto`, from the same authors, for the signaling channel.
- What the original has for debugging and experiments (test knobs, A/B versions 18.0.0
  and 19.0.0, the legacy 2.7.7 and 5.0.0 engines) is left out.

## Interface

**Library** (`tgcalls-rs-app`): what tgrs calls.

```text
SUPPORTED_VERSIONS                   what to put in phoneCallProtocol.library_versions
Call::start(&CallKey, &Settings,     a private call and the events it sends
            Ports)
  .receive_signaling(bytes)          an updatePhoneCallSignalingData
  .set_muted(bool)                   the microphone
  .stop()                            ends the call, returns its statistics
  .set_low_battery(bool)             what the peer is told about this device
Settings                             the version, whether addresses may be told, Telegram's
                                     servers
Ports                                microphone, speaker, this device's addresses
CallEvent                            signaling out, connection state, what the peer sends
```

**Commands**

```text
tgcalls-rs versions                  the protocol versions, newest first
tgcalls-rs call [OPTIONS]            a call between two local peers; prints a report
    --protocol <V>                   protocol version (11.0.0)
    --seconds <N>                    how long to talk (5)
    --loss <PERCENT>                 media packets lost (0)
    --delay <MS>                     one-way delay of media packets (0)
    --signaling-loss <PERCENT>       signaling packets lost (0)
    --seed <N>                       which packets get lost: the same for the same number (1)
    --relay [udp|tcp]                only through a local reflector
```

**Output**: the report on stdout, one `key: value` line each. **Exit codes**: 0 success, 1
the call failed, 2 bad usage.

**Files**: none read or written.

## Architecture

| Crate | Module | Responsibility |
| ----- | ------ | -------------- |
| tgcalls-rs-core | `key/` | the call's 256-byte key, redacted and wiped |
| tgcalls-rs-core | `packet/` | packet encryption, replay protection |
| tgcalls-rs-core | `signaling/` | messages, compression, the SCTP channel over updates |
| tgcalls-rs-core | `reflector/` | Telegram relays: hello, framing, candidate addresses |
| tgcalls-rs-core | `audio/` | Opus, the jitter buffer |
| tgcalls-rs-core | `call/` | the private call: negotiation, media, state |
| tgcalls-rs-app | `driver/` | tokio: sockets, timers, the audio ports |
| tgcalls-rs-app | `lab/` | two local peers over a lossy network, a local reflector |
| tgcalls-rs | `cli/`, `commands/` | the test command line |

**Crate rules**: `serde_json` is allowed in the core (the signaling messages are JSON), `clap`
in the command line, and what leads to a system's devices in `tgcalls-rs-devices`.

**Features**: `default = []`; `audio-processing`: echo cancellation, noise suppression and
gain control (milestone 2); `devices` in the command line (milestone 4); later one per video codec, and one per C or hardware codec.

**Dependencies**: listed in DECISIONS.md as each one lands.

## Risks and unknowns

| Risk | Spike step | Decides |
| ---- | ---------- | ------- |
| The signaling SCTP must work with dcSCTP, where the callee also starts a handshake | 1.4 | `sctp-proto` or `dcsctp` |
| `str0m`'s descriptions and handshakes must satisfy libwebrtc, as tgcalls uses it | 1.6 | `str0m`, or our own negotiation over it |
| The quality and speed of a pure Rust Opus | 1.5 | which crate |
| The quality and speed of pure Rust video encoders | 6.1 | whether H.264 or VP8 is sent by default |
| No Telegram account or official app is used in tests | 2.9 | nothing: a call with an official app is the user's to try |

## Milestones and steps

Each step is one commit that passes `scripts/gates.sh quick`; the full `scripts/gates.sh`
runs before a push.

### 1. Walking skeleton: two local peers talk over 11.0.0

- [x] 1.1 `key/`: the key type; test: redacted in `Debug`, wrong lengths refused.
- [x] 1.2 `packet/`: encryption and replay window; test: vectors made by the original C++.
- [x] 1.3 `signaling/message/`, `signaling/compression/`: JSON and gzip; test: the original's
      wording, bombs refused.
- [x] 1.4 `signaling/channel/`: SCTP over signaling updates; test: loss, reordering, and
      `dcsctp` as the other side in both roles.
- [x] 1.5 `audio/codec/`: Opus; test: a tone survives, loss is concealed; measured.
- [x] 1.5b `audio/jitter/`: adaptive delay, concealment, error correction; test: simulated
      jitter, loss, stalls and restarts.
- [x] 1.6 `call/`: negotiation and media over `str0m`; test: two calls joined in memory;
      checked by hand against libwebrtc (Electron).
- [x] 1.7 `driver/`: sockets, timers and ports; test: a call over loopback.
- [x] 1.8 `lab/` and `tgcalls-rs call`, `versions`; the placeholders go; test: the binary.

### 2. Private voice calls, complete

- [x] 2.1 `reflector/`: framing and candidates; test: vectors from the original's layout.
- [x] 2.2 Reflectors over UDP in the driver, a local reflector, `--relay`.
- [x] 2.3 Reflectors over TCP.
- [x] 2.4 STUN servers: server-reflexive candidates.
- [x] 2.5 TURN servers.
- [x] 2.6 Connection state as the original reports it: 2 s before reconnecting, failure
      after 20 s, ICE restart by the caller at most every 5 s. (Done with 1.6.)
- [x] 2.7 The bitrate follows the network, as the original's bandwidth estimation does; test:
      a simulated bottleneck.
- [x] 2.8 `audio-processing`; test: an echo is removed.
- [x] 2.9 A checklist for a first call with an official app, for the user: FIRST_CALL.md.

### 3. The other versions

- [x] 3.1 10.0.0: signaling without SCTP, with its own acknowledgements.
- [x] 3.2 8.0.0, 9.0.0, 12.0.0 and 13.0.0: channels negotiated without SDP; test: calls
      with tgcalls itself, built for this.
- [x] 3.3 7.0.0: signaling without acknowledgements.
- [x] 3.4 A handshake that doesn't wait a second for each packet that gets lost; measured.
- [x] 3.5 What the server may ask for in `phoneCall.custom_parameters`: encryption without DTLS
      (`network_use_mtproto`), signaling framed another way (`network_kcp_experiment`,
      `network_signaling_nosctp`), relays without names in signaling
      (`network_standalone_reflectors`).

### 4. Devices

- [x] 4.1 `tgcalls-rs-devices`: microphone and speakers on Linux.
- [x] 4.2 Windows, as far as it can be checked on Linux.
- [ ] 4.3 Windows by hand: a call, a device that is unplugged, another default device.

### 5. Group voice chats

- [ ] 5.1 The join payload and its response.
- [ ] 5.2 The connection to the server, and audio both ways.
- [ ] 5.3 Many participants: mixing, levels, volume, who is speaking.
- [ ] 5.4 Broadcast (stream) mode.

### 6. Private video

- [ ] 6.1 Spike: encoders and decoders, quality and speed.
- [ ] 6.2 Sending and receiving, bandwidth estimation, key frames.
- [ ] 6.3 Camera and screen in the devices crate.

### 7. Group video and screen sharing

- [ ] 7.1 Simulcast, requested qualities.
- [ ] 7.2 Screen sharing as a second connection.

### 8. Encrypted conferences

- [ ] 8.1 The hook that encrypts and decrypts each frame (`tde2e`, in grammers).

### 9. Hardening, docs, audit

- [ ] 9.1 Error paths and the ARCHITECTURE.md §8 checklist
- [ ] 9.2 README and examples match the program
- [ ] 9.3 Audit (docs/agents/AUDIT.md) → docs/AUDIT.md
- [ ] 9.4 Release prep (docs/agents/RELEASE.md), no tag

## Verification

| Milestone | Checked by hand | Measured (scripts/measure.py) |
| --------- | --------------- | ----------------------------- |
| 1 | `tgcalls-rs call`; a call with libwebrtc in Electron | encoding and decoding a minute of audio |
| 2 | `tgcalls-rs call --relay --loss 10 --delay 100` | processor time of a call |
| 5 | a voice chat on tgcalls' test server (`tools/go_sfu`) | processor time with 30 speakers |
| 6, 7 | a video call with libwebrtc | encoding and decoding 720p |

## Progress

- [x] 1.1, 1.2 key and packets (940997c): the same bytes as the original C++
- [x] 1.3 messages, compression (abacdaa)
- [x] 1.4 signaling channel (2134e45, d3b8cce): works with `dcsctp` in both roles
- [x] 1.5 codec (90c0eed, another encoder since): as good as libopus, see DECISIONS.md
- [x] 1.5b jitter buffer (fb2ffba, f4aa98b): the second commit for packets of 60 and
  120 ms, and for rebuilding on an even network
- [x] 1.6 call (26ffce5, 927ad81): by hand with libwebrtc (Chrome 150 in Electron 43) in both
  roles, with 10% loss, muting, and ICE restarts by either side
- [x] 1.7 driver (9bc8e51)
- [x] 1.8 lab and command line (3263e57, 865aaf9, f67e8d7, d7612e8): by hand, 46 ms from mouth
  to ear on a perfect network, connected throughout with 30% loss and 100 ms
- [x] 2.1 to 2.3 relays (efc400f, 0007b58, 945a533, 8522677, 4522469): the framing has the
  bytes of the original C++; what a real relay answers is unknown until a call is made
- [x] 2.4, 2.5 STUN and TURN (d01d62d, 7a64201, 0e0808f)
- [x] 2.7 bitrate (61b5dba, 1faa517): a call fits into 44 kbit/s, from 63 before
- [x] 2.8 cleaning (17893cd): 25 dB of an echo removed
- [x] Milestone 2 with libwebrtc again: both roles, 10% loss, an ICE restart
- [x] 3.1 10.0.0 (95b9baf): by hand, 60 messages each way with the original's framing code
      at 0, 30 and 60% loss, in both roles
- [x] 3.2 (7c5dc9d, 7a52317): by hand, calls with tgcalls (158c681, with Telegram Desktop's
      WebRTC) in every version and both roles: muting, outages, a change of address, 10% loss,
      30% loss of signaling
- [x] 3.3 7.0.0: the same calls, without a loss of signaling, which nothing makes up for there
- [x] 3.4: at 10% loss, 99 of 100 calls between two of ours connect within 1.4 s, from 4.3 s
      before; with OpenSSL at the other end some still take 1 s or 3 s
- [x] 3.5 (ef7b118, 86bf1b9, d567a7a): by hand with tgcalls in 8.0.0, 11.0.0 and 13.0.0 and
      both roles, each parameter alone and all together; relays too, through one of ours
- [x] 4.1 (c823d14): by hand through two virtual devices of a PipeWire 1.6: 104 to 126 ms from
      mouth to ear; a speaker that is taken away; a sound server that is started again. That
      found the bursts of 5052cc3
- [x] 4.2: compiled and linted for Windows, never run there
