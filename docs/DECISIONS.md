# Decisions

Why the project is the way it is. One entry per decision: dependencies above all
(ARCHITECTURE.md §10.2), but also layouts, formats and trade-offs a newcomer would
question. Newest last. When a decision is reversed, add a new entry and point the old one
to it; don't delete history.

Format:

```markdown
## <YYYY-MM-DD> <short title>

**Decision**: <what>. **Why**: <the reason, the constraint>. **Alternatives**: <what else
was considered, and why not>. **Cost**: <weight, binary size, lock-in>, if any.
```

---

## Template defaults

These came with the template; revisit any that doesn't fit the project.

### Workspace: a library and a binary

(Superseded by "Layered crates in `crates/`" below.)

**Decision**: domain logic in `lib<name>`, the program in `<name>`. **Why**: the library
can be tested without a process, reused, and published on its own; the boundary keeps
CLI and config concerns out of the logic (ARCHITECTURE.md §14). **Alternatives**: a single
binary crate; fine for a small tool, but splitting later is harder than starting split.

### Quality gates in one script

(When they run changed: see "Quick gate per commit, all gates before a push" below.)

**Decision**: `scripts/gates.sh` runs locally the commands the lint, typos, deny, test and
doc workflows run in CI. **Why**: one command before committing instead of nine, with a
PASS/FAIL summary. When a workflow's command changes, change the script too.
**Alternatives**: `just` or `cargo xtask` (one more tool, or a crate to build first).

### Python for measurements

**Decision**: `scripts/measure.py` (Python 3 standard library). **Why**: peak memory needs
`wait4`, which a shell can't reach portably and `/usr/bin/time` isn't always installed.
**Alternatives**: `hyperfine` (no memory numbers; not always installed).

### Layered crates in `crates/`

**Decision**: every crate lives in `crates/`, in layers with dependencies pointing down
only: `<name>-core` (domain, no IO), `<name>-app` (use cases and ports), the frontends
(`<name>`, the command line; `<name>-tui`), and a design system per UI toolkit
(`<name>-tui-ui`). `scripts/init.sh --ui none` drops the UI crates. **Why**: a frontend
that holds loading, saving or a session's logic has to be copied for the next frontend or
tool; a design system that can see the domain grows domain logic. Separate crates make the
compiler enforce both. **Alternatives**: a library and a binary (the earlier default: no
place for use cases shared by two frontends, and UI code mixed into the binary), one
library with features (a frontend's code still reaches everything). **Cost**: more
manifests; a tiny tool may merge the core and the use cases until it needs them apart.

### The crate rules are one table, checked by a gate

**Decision**: `crates/README.md` holds the graph, a table of what each crate may depend on
(workspace crates, those its tests add, and the restricted libraries: those that decide a
terminal, a toolkit, a command line or a file format) and who owns what.
`scripts/check_crates.py` (the `crates` gate, and a CI job) fails on any manifest that
breaks it and on a diagram that disagrees with the table. **Why**: prose rules drift;
a table that a gate reads can't. **Alternatives**: rules only in prose (checked by people
and audits), a Rust test (needs a host crate outside the graph). **Cost**: a table edit
for each new crate, edge or restricted library; Python 3 for the gates.

### UI: design system, screens as state + view model + view

**Decision**: a UI is a design system crate (`tokens/`, `atoms/`, `molecules/`, each built
from the levels below it; plain values only, no domain) and a frontend crate whose screens
are three parts: `mod.rs` (state and what keys do), `view_model/` (a pure function from the
state to a plain struct) and `view/` (a pure function from that struct to the frame), with
domain-aware widgets as `Props`, a pure `props(...)` and `render`. The loop takes its clock
and key source as ports. **Why**: what a screen says is tested without a terminal, how
it's laid out from a view model built by hand, and the loop without waiting; the look is
set in one place; a second frontend reuses the same reading of the use cases.
**Alternatives**: draw functions that read state directly (every test goes through the
terminal), one `ui/` module with a file per element (look and domain mixed), a fourth
"organisms" level (anything that big knows the domain, so it's a frontend widget).

### A GUI's display protocol in a platform crate

**Decision**: a GUI drawn on a display protocol (Wayland, X11) keeps the protocol in a
library crate of its own (`<name>-wayland`): the connection, surfaces, buffers, outputs and
input as plain events. The headless library never sees it, and neither does the frontend's
screen code, which reaches it through ports; the design system draws on a canvas it is
given. **Why**: the protocol plumbing and the look change for different reasons and are
tested differently (a compositor versus an in-memory canvas); in the headless library it
would make the domain need a display, and in the frontend it would mix with screens.
**Alternatives**: the protocol in the headless library (not headless any more), or in the
frontend binary (protocol, look and screens in one crate, testable only with a
compositor).

### Fakes at ports, no mock library

**Decision**: what tests can't use for real (time, input, a terminal, a network) sits
behind a port, and tests give it a hand-written fake (`ManualClock`, scripted keys,
`TestBackend`). **Why**: expectations on calls pin how code works inside, so refactors
break mock-based tests while behaviour is unchanged; fakes are asserted on results and
state. **Alternatives**: `mockall` (the above).

### Questions go through the QA selector, up front

**Decision**: agents ask every open question before a job starts, in the question
selector: one decision per question, options with the recommended one first, each
explaining its pros and cons, a preview where designs are compared (AGENTS.md rule 9).
A point enters the docs only once agreed there (rule 12). **Why**: the user decides
everything that matters once, with the trade-offs in front of them, instead of finding a
guess built into the code. **Alternatives**: questions in prose (easy to miss, no
trade-offs), deciding and reporting afterwards (rework when the guess was wrong).

### `ratatui` for terminal UIs

**Decision**: `ratatui` (with its `crossterm` backend, re-exported as
`ratatui::crossterm`), only in the TUI design system and frontend. **Why**: the maintained
standard for Rust TUIs, with a `TestBackend` for layout tests. **Alternatives**: `cursive`
(retained-mode, harder to test as pure functions), raw `crossterm` (every widget by hand).
**Cost**: about 40 crates in the build of the TUI crates; none in the headless ones.

### `thiserror` and `tempfile`

**Decision**: `thiserror` for error enums (ARCHITECTURE.md §6); `tempfile` for tests'
directories (§7.3). **Why**: the standard ways to write both, small and maintained.
**Alternatives**: hand-written `Display` and `Error` impls (boilerplate), fixed paths
under `/tmp` (shared between tests, not cleaned).

### Dependabot: one grouped pull request

**Decision**: dependabot groups every Cargo update, majors included, into one weekly pull
request, and every GitHub Actions update into another. **Why**: one pull request a week to
review and merge, and the lockfile moves as a whole instead of in conflicting single-crate
pull requests. **Alternatives**: majors in pull requests of their own (a breaking major
never holds back the rest, at the cost of more pull requests). **Cost**: a major that
breaks the build holds the whole group until it's fixed in that pull request.

### Issue forms and pull request template

**Decision**: YAML issue forms in `.github/ISSUE_TEMPLATE/` (bug report and feature
request, with GitHub's default `bug` and `enhancement` labels and `blank_issues_enabled: true`
in `config.yml`), plus a concise `.github/PULL_REQUEST_TEMPLATE.md` covering summary,
verification and a short checklist tied to `scripts/gates.sh`, tests, and docs/CHANGELOG.
**Why**: structured forms prompt for reproduction steps, version, and context without
reporters breaking Markdown headings, while keeping blank issues open avoids friction for
chores or questions; the PR template reinforces the repository's own gates without
boilerplate. **Alternatives**: Markdown issue templates (no required fields or structure),
disabling blank issues (friction when GitHub Discussions isn't enabled), a checklist-free
or heavyweight PR template. **Cost**: YAML forms only render as interactive forms on
GitHub's web UI (CLI falls back to plain text), and default labels are ignored if deleted.

### Quick gate per commit, all gates before a push

**Decision**: every commit passes `scripts/gates.sh quick` (formatting, clippy and tests at
the default level); the full `scripts/gates.sh` runs once, before a push and before an
agent reports a job done (AGENTS.md rule 1, ARCHITECTURE.md §11). **Why**: the full run
builds clippy and the tests three times, too slow for small commits; the quick gate still
keeps each commit building and passing its tests, so commits can be cherry-picked and
bisected. **Alternatives**: the full gates on every commit (slow, and it pushes towards
bigger commits); only `cargo check` and fmt per commit (a commit with a failing test can
land). **Cost**: a failure at another feature level, in the docs or in `cargo deny` shows
up at the end of a job instead of at the commit that caused it.

### `cargo update` at the start of every job

**Decision**: every job starts with `cargo update`; a changed `Cargo.lock` passes the quick
gate and is committed on its own, `chore: bump deps`, before any other change (AGENTS.md
rule 7, WORKFLOW.md phase 0). **Why**: the work is built and tested against current
dependencies, and the bump can be cherry-picked or reverted apart from the work.
**Alternatives**: updating once before a push (the work was tested against stale
dependencies; a break shows up late); folding the lock into the first change (unrelated
churn in that commit). **Cost**: one more commit in most jobs.

### Manual upgrades weighed, never silent

**Decision**: after `cargo update`, agents check what it could not apply (new majors) and
new APIs of updated crates; each that would improve the project goes to the user in the QA
selector with its pros, cons and price, and is done only if picked (AGENTS.md rule 7,
WORKFLOW.md phase 0). **Why**: a major upgrade can remove code or speed things up, but it
can also break an interface or raise the MSRV; the user decides with the trade-off in
front of them. **Alternatives**: waiting for dependabot's weekly pull request (no
assessment of what the upgrade buys); upgrading majors without asking (surprise breakage).
**Cost**: one more question in jobs where an upgrade is worth it.

### Smallest commits, one changelog commit per job

**Decision**: each commit is the smallest change that stands on its own (builds, passes the
quick gate, carries its tests and the docs it makes true); CHANGELOG lines are written
together in one `docs: update changelog` commit before a push (AGENTS.md rule 2,
WORKFLOW.md § Commits). **Why**: small commits can be cherry-picked onto other branches and
reverted alone; a CHANGELOG line in each commit makes nearly every cherry-pick conflict on
`CHANGELOG.md`. **Alternatives**: the changelog line in each commit (complete commits, but
conflicting cherry-picks); tests, code and docs in separate commits (a fix could be picked
without its regression test, and a test-only commit fails on its own). **Cost**: a
cherry-picked change needs its changelog line picked or written by hand.

### The user picks the branch

**Decision**: agents always ask, in the QA selector, which branch a change goes into (a new
branch, the current one, or another), even when nothing else is open (AGENTS.md rule 9).
**Why**: where a change lands (a pull request, a release branch, straight onto the default
branch) is the user's decision, and a wrong guess means moving commits around.
**Alternatives**: always a new `feat/`/`fix/` branch (wrong when the user works on one
branch, or wants the change on an existing one). **Cost**: one question in every job.

### Skills in `.agents/skills`, linked for Claude Code

**Decision**: the skills live in `.agents/skills/`, which Codex and Antigravity read; the
symbolic link `.claude/skills` points there for Claude Code, which reads only
`.claude/skills/`. **Why**: one copy of each skill for every agent; the vendor-neutral path
is read by two of the three without help. **Alternatives**: a copy per agent (they drift
apart); `.claude/skills` as the real directory and `.agents/skills` as the link (the same,
with the link on the side of the agents that read the shared path). **Cost**: a Windows
clone without symbolic links enabled (`core.symlinks`) gets a text file instead of the
link, and Claude Code finds no skills there.

### One `AGENTS.md` for every coding agent

**Decision**: `AGENTS.md` holds the instructions for every agent, with a table of what
each one reads, where its skills are and which tool is its QA selector (Claude Code
`AskUserQuestion`, Codex `request_user_input`, Antigravity `ask_question`), and how to
ask without one. `CLAUDE.md` only imports it (`@AGENTS.md`), because Claude Code reads
`AGENTS.md` itself only when there is no `CLAUDE.md`. **Why**: Codex, Antigravity and most
other agents read `AGENTS.md`; one file means no two agents follow different rules
(AGENTS.md rule 12). Procedures stay in `docs/agents/` and the skills, so `AGENTS.md`
stays short, well under Codex's 32 KiB and Antigravity's 24 KB per-file limits.
**Alternatives**: a file per agent (`CLAUDE.md`, `GEMINI.md`, ...) with copied rules
(they drift apart); a symbolic link `CLAUDE.md` → `AGENTS.md` (no place for lines only
Claude Code needs, and Claude Code's editing tools refuse to write through it).

## 2026-12-22 Requirements name the major only

**Decision** (the user): dependency requirements in the `Cargo.toml` files name the major
only: `"1.2.3"` and `"1.2"` become `"1"`; before 1.0 the minor (`"0.32"`); `0.0.z`
requirements and those with an operator (`=`, `~`, ranges) are unchanged. **Why**: the
user's choice: an update within a major changes only `Cargo.lock`, which keeps the exact
versions; the manifests change for a new major. **Alternatives**: full `x.y.z`
requirements (every update edits the manifests). **Cost**: the manifests no longer state
the lowest version the code works with; a minimal-versions resolution could pick a release
without an API the code uses.

## 2026-12-30 AGPL-3.0-only

**Decision** (the user): AGPL-3.0; `-only`, not `-or-later`. **Why**: the protocols are
reimplemented from tgcalls, whose `LICENSE` is LGPL version 3 with no "or any later
version". LGPL-3.0 section 2(b) allows using it under GPL-3.0, whose section 13 allows
combining it with AGPL-3.0 code, but neither allows a later version. tgrs
(AGPL-3.0-or-later) can use the library; the combination is then under version 3.
**Alternatives**: LGPL-3.0 as the original (the user prefers the AGPL). **Cost**: programs
that aren't under the GPL-3.0 or AGPL-3.0 can't use the library.

## 2026-12-30 The crates are named tgcalls-rs

**Decision**: `tgcalls-rs`, `tgcalls-rs-core` and `tgcalls-rs-app`. **Why**: `tgcalls` is
taken on crates.io by another project. **Alternatives**: `tgcalls` in the repository and
another name when published (two names for one crate).

## 2026-12-30 The protocol does no IO

**Decision**: everything the protocol does lives in `tgcalls-rs-core` as state machines:
packets, samples and the time go in; packets, samples, events and the next deadline come
out. `tgcalls-rs-app` holds the only sockets, timers and threads. **Why**: the original
spreads a call over four threads and dozens of posted tasks, and its own comments record
the races that caused (an answer applied after the offer it answers was replaced, state read
after stop). State machines have one order of events, run in tests without waiting or
sockets, and work under any runtime. **Alternatives**: async tasks and channels per part (the
same races, in Rust). **Cost**: the driver has to feed every deadline.

## 2026-12-30 Which protocol versions

**Decision**: 11.0.0 first, then 10.0.0 and 7.0.0, 8.0.0, 9.0.0, 12.0.0, 13.0.0. Not
implemented: 2.7.7 and 5.0.0, 14.0.0, and 18.0.0 and 19.0.0. **Why**: 11.0.0 is the version
official apps agree on by default; 2.7.7 and 5.0.0 are no longer registered by tgcalls;
14.0.0 is a compatibility shim of one app; 18.0.0 and 19.0.0 are A/B variants with the same
wire format as 11.0.0. Both sides advertise their versions and the call uses a common one,
so a missing version is never negotiated. **Alternatives**: 13.0.0 first (its channel
protocol replaces SDP with messages of its own, so it can't be tested against anything but
tgcalls).

## 2026-12-30 RustCrypto for the packets' encryption

**Decision**: `aes`, `ctr`, `sha2` and `zeroize` from RustCrypto, and `constant_time_eq`.
**Why**: the protocol fixes AES-256-CTR and SHA-256; these are pure Rust, use the
processor's AES and SHA instructions when it has them, and need no OpenSSL. `zeroize` wipes
keys. **Alternatives**: OpenSSL or BoringSSL as the original (C); `ring` and `aws-lc-rs` (C
and assembly, no plain CTR); `subtle` for the comparison (last released in 2024, over the
one year ARCHITECTURE.md §10.2 allows). **Cost**: small; `str0m` brings an older major of
the same crates.

## 2026-12-30 JSON and gzip in the core

**Decision**: `serde_json` is allowed in `tgcalls-rs-core` (crates/README.md), which also uses
`flate2` with its Rust backend. **Why**: signaling messages *are* gzipped JSON objects: here
they are the wire protocol, not a file format a frontend chooses, and the encryption around
them is the core's. **Alternatives**: message types in the core and their JSON in
`tgcalls-rs-app` (the encrypted channel would be split over two crates, and could only be
tested in the upper one). **Cost**: none new in the dependency tree of a Telegram client.

## 2026-12-30 sctp-proto for the signaling channel

**Decision**: `sctp-proto` 0.11 (with `bytes`, its packet type) under our own `SctpChannel`;
`dcsctp`, WebRTC's SCTP in Rust, only in tests, as the peer. **Why**: it does no IO, forbids
`unsafe`, and is the SCTP `str0m` uses. Tested against `dcsctp`, the implementation behind
tgcalls' own channel, in both roles, with loss, repetition and reordering. Two things are
handled around it: its client panics on an incoming INIT, which tgcalls' callee does send,
and its server starts an association for every INIT; `SctpChannel` lets neither reach it.
**Alternatives**: `dcsctp` for both (a second SCTP in the program, and less used outside
WebRTC); our own (thousands of lines). **Cost**: until `str0m` moves from `sctp-proto` 0.10,
two versions of it are compiled.

## 2026-12-30 opus-pure for the voice codec

For encoding replaced by [opus-rs](#2026-12-30-opus-rs-encodes-opus-pure-decodes).

**Decision**: `opus-pure` 0.2. **Why**: measured on 11 s of recorded speech against libopus
1.6.1: every packet decodes to the same final range as libopus (bit-exact decoding), and its
encoder is as good (mean spectral distance to the original at 32 kb/s 2.67 dB, libopus
2.63 dB; with 10% of the packets lost and rebuilt 2.87 dB, libopus 2.81 dB). A minute takes
632 ms to encode (libopus 605 ms) and 75 ms to decode (110 ms). It has no dependencies.
**Alternatives**: `opus-rs` (same quality, a minute takes 944 ms to encode); `ropus` (its
build script needs a C compiler); libopus (C). **Cost**: it uses `unsafe` for its SIMD, in its
own code only; it is young (August 2026), so the comparison above should be repeated when its
minor version changes.

## 2026-12-30 str0m for WebRTC

Its feature `rust-crypto` is off again, since it isn't without C:
[our own choice of cryptography](#2026-12-30-our-own-choice-of-webrtcs-cryptography).

**Decision**: `str0m` 0.26 with only its `rust-crypto` feature, in RTP mode, under our own
`Call`. **Why**: version 11.0.0 of the protocol is WebRTC, and `str0m` does all of it (ICE,
DTLS, SRTP, SDP, data channels) without IO and, with that feature, without C. In RTP mode it
hands over packets as they come: its frame mode holds sound back after a loss, which is the
jitter buffer's to decide. Four things are handled around it: sound is written only while
there is a connection, since `str0m` would queue it and everything after it would be late;
handshake packets that come before there is a way to answer are kept, since `str0m` drops
them and the peer repeats them only after seconds; a connection counts by what comes over
the path in use, since `str0m` holds on to a dead one for 20 s and more; and loss is
reported every second instead of every five. **Alternatives**: `webrtc-rs` (does its own IO,
far more code); our own ICE, DTLS and SRTP (thousands of lines where mistakes are
vulnerabilities); libwebrtc (C++). **Cost**: 66 more crates to compile, among them an older
major of the RustCrypto ones and `sctp-proto` 0.10 beside our 0.11.

## 2026-12-30 tokio for the driver

**Decision**: `tokio` with `net`, `time`, `sync`, `rt` and `macros`, in `tgcalls-rs-app` only.
**Why**: grammers and tgrs run on it, so a call is a task of the runtime that is there
anyway. The core does no IO and knows nothing of it. **Alternatives**: a thread for each call
with blocking sockets (no dependency, but every client would bridge it to its runtime);
`async-io` or `smol` (a second runtime in the same program). **Cost**: none for a client that
has it already.

## 2026-12-30 One address per family, found by its route

**Decision**: a call uses the address the system would send from, for IPv4 and for IPv6,
looked up again every two seconds. **Why**: the peer learns no more about the device than it
needs, no library that lists interfaces is necessary (all of them use `unsafe` or C), and a
change of network is noticed. The original lists every interface. **Cost**: two peers whose
only common network isn't the default route (a VPN on one side only) connect through a relay.

## 2026-12-30 clap and tracing-subscriber in the command line

**Decision**: `clap` with derive, and `tracing-subscriber` with only `fmt`, in the `tgcalls-rs`
binary. **Why**: subcommands with checked values and help texts, and a way to see what a call
does (`--verbose`). **Alternatives**: `lexopt` or parsing by hand (more code for the same
errors). **Cost**: none for the library, which uses neither.

## 2026-12-30 Relays look like one address to WebRTC

**Decision**: a name at a relay (`reflector-1-234.reflector`) gets an IPv6 address from the
block that leads nowhere (RFC 6666), and all relays together are one local address with a
protocol label of its own. **Why**: `str0m` only knows addresses, and tries every one of ours
with every one of the peer's. A name can only be reached from the same relay, so with an
address for each of ours most pairs would lead nowhere: of the nine that three relays make,
six, tried before the working ones as often as not. The label keeps names from being tried
from the device's real addresses. The original leaves those pairs out in WebRTC's port
allocator, which `str0m` doesn't have.

**Decision**: `getrandom` for the tag in the name, which tells the two sides apart.
**Why**: it asks the system and nothing else, and was compiled already. **Alternatives**:
`rand` (a generator that isn't needed for one number per relay).

## 2026-12-30 turn-client-proto for STUN and TURN

**Decision**: `turn-client-proto` 0.8 speaks with STUN and TURN servers; `turn-server-proto`
of the same project is one in the tests. **Why**: `str0m` leaves gathering addresses to its
user, and its own STUN messages are made for checks between peers: they refuse a server's
answer, which isn't signed, and can't ask for an allocation. This one does no IO, is pure
Rust, and uses the RustCrypto crates we have. **Alternatives**: writing it ourselves (STUN
is small, but TURN's allocations, permissions, channels and nonces are not); `turn` of
`webrtc-rs` (does its own IO). **Cost**: 11 more crates; those that only the tests need come
with the server.

A STUN server is asked only if the call may go straight to the peer, and only until there is
a connection: the packets of the call keep the way open then. The original asks all along.

A TURN server is a STUN server too, as in WebRTC. The first check to each address of the
peer waits until the server lets it through, which saves the 100 ms after which WebRTC
would repeat it. Only the server's IPv4 address is asked for, as in WebRTC.

## 2026-12-30 The bitrate of a voice call follows its queue

**Decision**: the microphone gets 8 to 32 kbit/s, less when the way to the peer and back
takes more than 150 ms longer than at best (what the peer's sound waited is left out: that
is not our way) or more than 10% get lost, and slowly more when it doesn't. **Why**: the
original sends the same whatever happens. In the simulation, a link of 48 kbit/s then holds
back half a second of sound all the time and a tenth of it is lost; now 44 kbit/s are enough
for a call without gaps, and 36 kbit/s for one with few. **Alternatives**: `str0m`'s
estimate, as WebRTC makes it: it doesn't go below 40 kbit/s, and takes a quarter of what a
voice call sends for itself. Video will use it.

The reports and header extensions such an estimate needs are left out of voice calls: they
take 48 instead of 63 kbit/s now (the commit that did it guessed 55).

## 2026-12-30 sonora cleans the microphone's sound

**Decision**: `sonora` 0.3 for echo cancellation, noise suppression and gain control, with
the settings of WebRTC's voice engine, behind the feature `audio-processing`, off by default.
**Why**: it is WebRTC's own processing, which the original uses, ported to Rust. A client
whose system does this (PipeWire can) needs none of it. **Alternatives**:
`webrtc-audio-processing` (C++); `aec3` (the echo only); `nnnoiseless` (noise only).
**Cost**: 12 more crates with `unsafe` in the SIMD parts; 0.8% of a processor core.

## 2026-12-30 Addresses are tried again instead of an ICE restart

**Decision**: in the versions that negotiate streams, the credentials a side connects with
never change during a call. A connection that is lost, or a way that goes silent while the
peer is heard another way, makes a side check all addresses again by itself. **Why**: new
credentials are WebRTC's way to say that a side has moved, and the message to say so exists;
but libwebrtc doesn't take them for an address that it uses already ("A selected connection
exists. Skip creating connection") and refuses the checks that carry them, so after an outage
of a few seconds tgcalls never came back. Found by calling tgcalls itself. **Alternatives**:
new credentials only for a new address (then the peer still needs its 2.5 to 7 s to leave the
old one, so nothing is won). **Cost**: against tgcalls, a side that moves is heard again
after 2 to 7 s in these versions, and after 0.3 s in 10.0.0 and 11.0.0, which can restart.

## 2026-12-30 A DTLS provider of our own, over the same `dimpl`

**Decision**: `dimpl`, which `str0m` uses for DTLS, is a direct dependency, and a provider of
ours sets it up: what gets lost of a handshake is sent again after 100 ms instead of 1 s.
Addresses are checked again after 50 ms instead of 250 ms. Both waits double each time.
**Why**: `str0m` has no setting for the first, and a handshake is several datagrams that must
all arrive. Measured in the simulation, 200 calls each, until both sides hear the other:

| Network, one way | Half of the calls | 90% | 99% |
| ---------------- | ----------------- | --- | --- |
| 5% loss, 30 ms | 0.82 s, now 0.86 s | 1.56 s, now 0.92 s | 2.82 s, now 1.06 s |
| 10% loss, 30 ms | 0.94 s, now 0.86 s | 2.32 s, now 1.02 s | 4.28 s, now 1.42 s |
| 10% loss, 150 ms | 1.66 s, now 1.66 s | 2.66 s, now 2.06 s | 8.66 s, now 2.86 s |
| 20% loss, 30 ms | 1.50 s, now 0.90 s | 4.10 s, now 1.44 s | 10.1 s, now 3.24 s |

libwebrtc does the same with BoringSSL (50 ms, or twice the round trip), but not with OpenSSL,
which Telegram Desktop has: it sends again after 1 s and 3 s, whatever we do. Of 56 calls with
it at 10% loss, 45 connected within 0.6 s, 8 after 1 s, 2 after 3 s and one not in 6 s, the
length of the test. **Alternatives**: `str0m`'s provider. **Cost**: 100 lines, and
`dimpl` has to be of the major that `str0m` uses, or nothing compiles; on a slow network a
handshake may be sent twice, 1.3 kB.

## 2026-12-30 Encryption with the call's key around a WebRTC without cryptography

**Decision**: where the server asks for `network_use_mtproto`, `str0m` gets a handshake that is
over at once and a cipher that copies, and `Shield` encrypts each of its packets with the
call's key, as tgcalls does. `Shield` is the only one that hands out that cryptography, and
drops what it doesn't recognize instead of sending it.
**Why**: `str0m` can't do without DTLS and SRTP, but lets both be replaced. Encrypting what
goes over the network twice would cost a header and a tag that the peer doesn't expect.
**Alternatives**: real SRTP with known keys, decrypted again before the call's key is applied:
the same amount of code and twice the work; a change in `str0m`. **Cost**: 16 bytes for each
packet are made room for and taken away again; without DTLS a call has no key of its own, so
whoever learns the call's key later can read what was recorded. That is the server's choice,
and the call's key is only made for one call.

## 2026-12-30 opus-rs encodes, opus-pure decodes

**Decision**: voice is encoded by `opus-rs` 0.1 and decoded by `opus-pure` 0.2. **Why**:
`opus-pure` 0.2.7 doesn't restart its speech encoder when the codec goes from music back to
speech, as every decoder does. What follows is a burst as loud as a sample can be, out of a
voice of a fifth of that. The comparison this codec was chosen by was an average, and missed
it. Measured on 8 minutes of voice, music, noise and pauses, with a bitrate from 8 to 32 kbit/s
that changes twice a second, all decoded by libopus 1.6.1:

| Encoder | Frames more than twice as loud as what was said | Worst | A second takes |
| ------- | ----------------------------------------------- | ----- | -------------- |
| libopus | 176 of 24404 | 4.2 times | 18.2 ms |
| `opus-rs` | 173 | 4.1 times | 24.0 ms |
| `opus-pure` | 452 | 30.8 times | 16.0 ms |
| `opus-pure`, restarted by a patch | 341 | 10.6 times | 20.1 ms |

`opus-pure` still decodes: without loss, what it makes of 4 minutes differs from libopus by a
rounding, what `opus-rs` makes of them by up to 1006 of 32768. Neither panicked on 980 thousand broken
packets. **Alternatives**: only ever telling `opus-pure` that it hears speech (226 frames, worst
10.7 times); `opus-rs` for both. **Cost**: two libraries for one codec; `opus-rs` uses `unsafe`
for its SIMD too, and has no required dependencies. When either gets a new minor version, both
comparisons should be repeated.

## 2026-12-30 PulseAudio's protocol for microphones and speakers on Linux

**Decision**: `pulseaudio` 0.3, in a crate of its own that a client may leave out. **Why**: it
speaks the protocol of the sound server in Rust, without a C library, and both PulseAudio and
PipeWire answer to it: a desktop has one of them. Through two virtual devices of a
PipeWire 1.6, sound takes 104 to 126 ms from the microphone of one side to the speaker of the
other, of which 48 ms are the call's; both devices together take 6% of a processor core. A
device that is unplugged, and a sound server that is started again, are survived.
**Alternatives**: `cpal` (links libasound, which is C); `pipewire` (links libpipewire); ALSA's
devices without a server (a desktop's server holds them). **Cost**: `unsafe` in two places; each connection is a thread,
which we end ourselves, for the crate leaves it waiting; it says nothing when the server ends a
stream, so we look every 2 s whether sound still moves; it clears 1 MiB for each piece it reads.

## 2026-12-30 Our own choice of WebRTC's cryptography

**Decision**: `call/crypto` supplies `str0m` with its ciphers, hashes and certificates, from
RustCrypto (`aes`, `aes-gcm`, `ctr`, `hmac`, `sha1`, `sha2`, `p256`, `x509-cert`); `str0m`'s
feature `rust-crypto` is off, and `deny.toml` bans what links or compiles C. **Why**: that
feature makes its certificates with `rcgen`, which brings `aws-lc-rs` along, a library in C;
and `dimpl` prefers it for the handshake as soon as it is there. So everything needed a C
compiler, for every system it was built for, against the rule that C is only in features that
are off by default. `aws-lc` is a good library, and an optional feature with it would fit into
`call/crypto`; it isn't there because it wins nothing for a call:

| | with `aws-lc` | RustCrypto |
| --- | --- | --- |
| AES-128-GCM, 80 / 160 / 1200 bytes | 99 / 112 / 308 ns | 81 / 107 / 350 ns |
| connected after (median of 20 calls on one device) | 37.5 ms | 14 ms |
| CPU time of a 10 s call, both sides (median of 4) | 560 ms | 549 ms |
| the program | 8.6 MB | 9.2 MB |

The certificate is as WebRTC's (P-256, `CN=WebRTC`), but valid from 2000 to 2050: the core has
no clock, and peers look only at the fingerprint. The ciphers write into the packet's buffer
instead of allocating, and are tested with the examples of RFC 2202, 3711 and 7714 and FIPS 180
and 197; calls with the original tgcalls (8.0.0, 11.0.0 and 13.0.0, both roles) work as before.
**Alternatives**: `aws-lc-rs` or `ring` (C and assembly); `rcgen` with our own signer (a second
ASN.1 library, while `dimpl` has `x509-cert` already); the certificate's bytes by hand.
**Cost**: about 360 lines of ours that call ciphers, though none that implement one. 29 crates
fewer to compile.

## 2026-12-30 WASAPI for microphones and speakers on Windows

**Decision**: `wasapi` 0.29, and `windows-core` 0.101 to open the apartment its objects live
in, both only on Windows. **Why**: `wasapi` is a thin layer over Windows' own interface
without `unsafe` on our side. It converts sound to 48 kHz mono itself, calls us when a device
wants something, and has streams that follow the default device when the user chooses another
one. Streams are marked as a call, so that Windows lowers other sound. **Alternatives**:
`cpal` (follows the default device too, but doesn't mark a stream as a call; on Linux it links
C, so it would be for Windows only as well); the `windows` crate alone (every call is `unsafe`,
which this workspace forbids). **Cost**: it needs Windows 10
version 1607; which default device a stream follows, the one for calls or the one for
everything else, isn't documented; the apartment stays open for as long as the process.
**Unknown**: it has only been compiled and linted for Windows, from Linux. Nobody has run it.
