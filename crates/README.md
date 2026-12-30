# The crates

Every crate of the workspace, what it may depend on and what it owns. **This structure is a
rule**: a change to it needs a reason, the user's agreement, and lands here first.
`scripts/check_crates.py` (the `crates` gate) checks every manifest against the table and
the diagram below, so neither can drift from the code. The layers and why they exist are in
[docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) §1 and §14.

## The graph

Arrows point from a crate to what it may depend on. Dependencies point down only.

```mermaid
flowchart TD
    subgraph frontends [Frontends: binaries]
        cli[tgcalls-rs: the command line]
    end
    tgcalls_rs_devices[tgcalls-rs-devices: this system's microphones and speakers]
    tgcalls_rs_app[tgcalls-rs-app: use cases, ports]
    tgcalls_rs_core[tgcalls-rs-core: domain, no IO]

    cli --> tgcalls_rs_app
    cli --> tgcalls_rs_devices
    tgcalls_rs_devices --> tgcalls_rs_app
    tgcalls_rs_app --> tgcalls_rs_core
```

## The rules

<!-- crates:begin -->
| Crate | Depends on | Tests also use | Restricted dependencies |
| ----- | ---------- | -------------- | ----------------------- |
| `tgcalls-rs-core` | | | `serde_json` |
| `tgcalls-rs-app` | `tgcalls-rs-core` | | |
| `tgcalls-rs-devices` | `tgcalls-rs-app` | | `pulseaudio`, `wasapi`, `windows-core` |
| `tgcalls-rs` | `tgcalls-rs-app`, `tgcalls-rs-devices` | | `clap`, `tracing-subscriber` |
<!-- crates:end -->

- **Depends on**: the workspace crates a crate may use; **Tests also use**: the workspace
  crates and restricted libraries its tests may add (`[dev-dependencies]`: a live test
  driving a compositor or a bus). Anything else is an error.
- **Restricted dependencies** are the libraries that decide a terminal, a toolkit, a
  command line, a file format or a backend. Each may appear only in the crates that list
  it; every other library (`serde`, `thiserror`, `tracing` ...) is free to use by the rules
  of ARCHITECTURE.md §10. The restricted libraries:
  <!-- restricted:begin -->
  `clap`, `crossterm`, `dirs`, `pulseaudio`, `ratatui`, `serde_json`, `toml`, `tracing-subscriber`,
  `wasapi`, `windows-core`
  <!-- restricted:end -->
  A project adds its own (a GUI toolkit, a database driver) to this list when it adopts
  them.
- A table lists what is **allowed**, not what is used: an edge can be added here before
  its first use.

## Who owns what

| Concern | Owner | Never in |
| ------- | ----- | -------- |
| Domain rules, types and state | `tgcalls-rs-core` | anything with IO or UI |
| Use cases (loading, a session, saving), IO on paths it is given, the ports (`Clock`) | `tgcalls-rs-app` | the core, the frontends (they call it) |
| Microphones and speakers: which there are, and what the system calls them | `tgcalls-rs-devices`, which a client may leave out | the core, the app (it has ports for them) |
| The command line: parsing, config, settings, logging, output | `tgcalls-rs` | libraries |

**Headless first**: everything the project does runs without a UI (the core and the use
cases), so the command line, tests and any tool share it, and every frontend shows the same
behaviour.
