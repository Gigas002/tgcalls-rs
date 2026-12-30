# tgcalls-rs

Telegram calls in Rust: the protocol and media of tgcalls, without C or C++

## Install

```sh
cargo install --path crates/tgcalls-rs
```

To let it use this system's microphones and speakers (Linux, with PipeWire or PulseAudio;
Windows, not tried yet), add `--features devices`.

## Usage

The library is [`tgcalls-rs-app`](crates/tgcalls-rs-app/README.md), and
[`tgcalls-rs-devices`](crates/tgcalls-rs-devices/README.md) for microphones and speakers. The
command line tries calls between two peers on this device, without Telegram or a sound card:

```sh
tgcalls-rs versions                     # the protocol versions, newest first
tgcalls-rs call                         # talks for 5 s and reports how it went
tgcalls-rs call --loss 10 --delay 100   # in a network that loses 10% and takes 100 ms
tgcalls-rs call --relay                 # through a relay, as calls that hide addresses do
tgcalls-rs call --relay tcp             # through one that is reached by TCP
tgcalls-rs call --parameters '{"network_use_mtproto": true}'   # as the server may ask for

# With the feature `devices`:
tgcalls-rs devices                      # the microphones and speakers
tgcalls-rs call --devices               # speak, and hear yourself as the other side would
```

## Development

```sh
scripts/gates.sh       # every check CI runs: fmt, typos, crate rules, deny, clippy and tests x3, docs
scripts/gates.sh quick # fmt, clippy and tests at the default level only
scripts/stress.sh 20   # every test binary 20 times in parallel
```

[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) describes the layout and the rules;
[`crates/README.md`](crates/README.md) the crates and what each may depend on.

## License

AGPL-3.0-only, see [LICENSE](LICENSE). The protocols come from Telegram's
[tgcalls](https://github.com/TelegramMessenger/tgcalls) (LGPL-3.0), see [NOTICE](NOTICE).
