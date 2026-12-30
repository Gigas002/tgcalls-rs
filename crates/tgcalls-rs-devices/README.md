# tgcalls-rs-devices

This system's microphones and speakers for the calls of `tgcalls-rs-app`. A client that has
sound of its own doesn't need this crate: the app's ports `Microphone` and `Speaker` take
anything. The first page of its documentation ([`src/lib.rs`](src/lib.rs)) shows how to use it.

- **Linux**: PulseAudio's protocol, which PipeWire speaks too, without a C library.
- **Windows**, from Windows 10 version 1607 on: WASAPI. It has been compiled for Windows, but
  not run there yet.
- **Elsewhere**: compiles, and says `Error::Unsupported`.

May depend on: `tgcalls-rs-app` ([crates/README.md](../README.md)).

- [`device`](src/device/mod.rs): the devices there are, and which one to use.
- [`stream`](src/stream/mod.rs): a device in use. When the chosen one can't be used, the
  default one takes its place; when none can, it is tried again every second. The call doesn't
  notice.
- [`cushion`](src/cushion/mod.rs): the 30 ms of sound between a device and a call, whose clocks
  differ.
- [`system`](src/system/mod.rs): the way to the devices, one module for each system.

Nothing here cleans the sound of echo and noise: `tgcalls-rs-app` does that before it sends it,
with its feature `audio-processing`.
