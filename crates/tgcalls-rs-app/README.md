# tgcalls-rs-app

Calls that run: the protocol of `tgcalls-rs-core` with real sockets and a real clock, on
tokio. This is the crate a Telegram client uses; its first page of documentation
([`src/lib.rs`](src/lib.rs)) shows how. What a client brings along sits behind small traits,
the **ports**: `Microphone`, `Speaker` and `Interfaces` (docs/ARCHITECTURE.md §7.7).

May depend on: `tgcalls-rs-core` ([crates/README.md](../README.md)).

- [`call`](src/call/mod.rs): a private call: the task that runs it, its events, its ports.
- [`network`](src/network/mod.rs): this device's addresses, the sockets on them, and a worse
  network to try calls in.
- [`lab`](src/lab/mod.rs): a call between two peers on this device, and how it went.

Feature `audio-processing` (off by default): the microphone's sound is cleaned of echo and
noise before it is sent, as `Ports::cleaning` says. Leave it out where the system does this.
