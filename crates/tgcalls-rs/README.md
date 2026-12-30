# tgcalls-rs

tgcalls-rs's command line: a slim `main` (docs/ARCHITECTURE.md §1.2) over `tgcalls-rs-app`, to
try calls on this device. It prints for scripts and pipes.

May depend on: `tgcalls-rs-app` ([crates/README.md](../README.md)).

```sh
tgcalls-rs versions                       # the protocol versions, newest first
tgcalls-rs call                           # a call between two local peers, and a report
tgcalls-rs call --loss 10 --delay 100     # the same in a bad network
```

Modules: [`cli`](src/cli/mod.rs) (the flags), [`commands`](src/commands/mod.rs) (one module a
subcommand), [`logger`](src/logger/mod.rs), [`error`](src/error/mod.rs).

Exit codes: 0 success (a closed stdout too), 1 the call failed or the output couldn't be
written, 2 bad usage.
