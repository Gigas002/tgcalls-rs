# A first call with an official app

The tests end at what can be tried without an account: two peers of this library, WebRTC as
browsers have it, and the original's own code for the bytes. Whether Telegram's servers and
apps agree can only be seen in a call. This is how to make one, and what to look at.

## What a client passes on

| Telegram says | The library takes |
| ------------- | ----------------- |
| `phoneCallProtocol` | `udp_p2p`, `udp_reflector`, `min_layer` 65, `max_layer` 92, `library_versions` = `SUPPORTED_VERSIONS` |
| the key both sides computed, 256 bytes | `CallKey::new(&key, role)`: the one who called is `Role::Caller` |
| `phoneCall.protocol.library_versions`, the first | `Settings::version`, by `parse` |
| `phoneCall.p2p_allowed` | `Settings::peer_to_peer` |
| every `phoneCall.connections`, also those of no use | `Settings::servers`: both sides count them by their `id` |
| `phoneCall.custom_parameters`, if there are any | `Settings::parameters`, by `Parameters::from_json`: without what they ask for the sides don't hear each other |
| `phoneConnection` | `ServerKind::Reflector`, with its `peer_tag` and `tcp` |
| `phoneConnectionWebrtc` | `ServerKind::WebRtc`: `stun`, and with `turn` the name and password |
| `updatePhoneCallSignalingData.data` | `Call::receive_signaling` |
| `phone.sendSignalingData` | what comes as `CallEvent::Signaling` |

Start the call when `phoneCall` arrives (the caller gets it as the answer to
`phone.confirmCall`, the callee as an update), and not before `library_versions` in it has
one of ours. Signaling may arrive sooner than that: keep it and pass it on in order.

## The calls to make

Use a second account of your own, with an app from the store on another device. Log with
`RUST_LOG=tgcalls_rs_core=debug`, which shows no keys, tags or passwords.

1. **To the app, then from it**, both on the same Wi-Fi, with peer-to-peer calls allowed for
   both (Settings, Privacy, Calls). Wanted: `State::Connected` within two seconds, and sound
   both ways.
2. **With peer-to-peer calls forbidden** on one side. This is the first time a real relay
   answers our hello. Wanted: the same, and no address of a device in what `CallEvent::Signaling`
   carried, which the app's side can't show: trust the test for it.
3. **The app on mobile data**, forbidden and allowed.
4. **Mute on both sides**: the other one shows it.
5. **A change of network**: Wi-Fi off on the app's side during the call. Wanted:
   `State::Reconnecting` for some seconds at most, then sound again.
6. **Ten minutes** without touching anything. Wanted: no gaps, and `Statistics::hearing`
   with a `concealed` below one in a hundred of `played`.

## When it fails

| What happens | What it tells |
| ------------ | ------------- |
| The app says the call can't be made, before it rings | the versions or layers in `phoneCallProtocol` |
| It rings, is answered, and stays at "exchanging keys" | the key, in the client, or its `key_fingerprint` |
| "Connecting" on both sides, and nothing arrives in `receive_signaling` | the signaling isn't passed on |
| "Connecting", with signaling both ways, only with relays | the relays: their count, or their hello |
| Connected, without sound | the ports: `Statistics::packets` says whether packets go both ways |

Whatever it is, the log up to `State::Failed` and the app's version are enough to find it.
