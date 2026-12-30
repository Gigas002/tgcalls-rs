# tgcalls-rs-core

The protocol of Telegram calls: packet encryption, signaling, negotiation and audio. No IO
(no sockets, files, threads or clock): packets, samples and the time go in; packets,
samples and events come out. Its tests need nothing but values.

May depend on: no workspace crate ([crates/README.md](../README.md)).

- [`key`](src/key/mod.rs): a call's key and which side of the call this is.
- [`packet`](src/packet/mod.rs): the encryption of packets sent outside DTLS.
- [`signaling`](src/signaling/mod.rs): what peers tell each other through Telegram's servers:
  the messages, their compression, and the reliable channel they go over.
- [`audio`](src/audio/mod.rs): the voice codec, Opus, and the jitter buffer that evens out
  how packets arrive; with the feature `audio-processing`, what cleans a microphone's sound.
- [`reflector`](src/reflector/mod.rs), [`server`](src/server/mod.rs): Telegram's relays, and
  the servers a call is told of.
- [`call`](src/call/mod.rs): a private call as a whole, in any of the
  [`version`](src/version/mod.rs)s of the protocol: give it packets, signaling, sound and the
  time, and `poll` what it wants done.
