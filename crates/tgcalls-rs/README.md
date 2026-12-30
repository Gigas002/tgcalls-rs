# tgcalls-rs

tgcalls-rs's command line: a slim `main` (docs/ARCHITECTURE.md §1.2) over `tgcalls-rs-app`. It
prints for scripts and pipes; the interactive frontend is `tgcalls-rs-tui`.

May depend on: `tgcalls-rs-app` ([crates/README.md](../README.md)).

```sh
tgcalls-rs            # Hello, world!
tgcalls-rs Ada        # Hello, Ada!
```

As the project grows, the binary gets the modules of ARCHITECTURE.md §4.2 (`cli/` with
clap, `config/`, `settings/`, `logger/`, `commands/`) as it needs them; `app/` stays the
place that runs the use case and writes to the `Write` it is given.

Exit codes: 0 success (a closed stdout too), 1 the output couldn't be written.

Features: `extra` (forwards `tgcalls-rs-app/extra`; prints a second greeting).
