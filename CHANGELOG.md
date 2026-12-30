# Changelog

All notable changes to this project will be documented in this file.

## Unreleased

- Private voice calls that work with the original tgcalls, over its protocol versions 7.0.0 to 13.0.0: encryption, signaling, negotiation, sound that copes with loss and delay, and a bitrate that follows the network.
- Ways to the other side: directly, through Telegram's relays by UDP and TCP, and with STUN and TURN servers. A call goes on when the network changes.
- What the server asks for in `phoneCall.custom_parameters`.
- `audio-processing`: echo cancellation, noise suppression and gain control for microphones.
- `tgcalls-rs-devices`: microphones and speakers on Linux (PipeWire, PulseAudio) and Windows (not run there yet).
- `tgcalls-rs`: tries a call between two peers on this device, with as much loss and delay as wanted, and with `--devices` through the real microphone and speaker.
- Everything is in Rust: no library in C is linked or compiled.
