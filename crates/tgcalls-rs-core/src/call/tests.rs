use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::media::Direction;

use super::negotiation::sdp;
use super::world::*;
use super::*;
use crate::audio::codec::DEFAULT_BITRATE;
use crate::key::Role;
use crate::server::ServerKind;
use crate::version::SUPPORTED_VERSIONS;

#[test]
fn two_peers_hear_each_other() {
    let mut world = World::with_hosts();
    assert_eq!(world.sides[0].call.state(), State::Connecting);
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    for side in &world.sides {
        let stats = side.call.hearing_stats();
        assert!(stats.played > 150, "{stats:?}");
        assert_eq!((stats.recovered, stats.late), (0, 0), "{stats:?}");
    }
}

/// One version for each way to negotiate.
const KINDS: [Version; 2] = [Version::V11, Version::V13];

/// Straight to the peer, with this version of the protocol.
fn speaking(version: Version) -> Settings {
    Settings {
        version,
        ..direct()
    }
}

#[test]
fn every_version_connects_soon() {
    for version in SUPPORTED_VERSIONS {
        let mut world = World::with(&speaking(version));
        let start = world.now;
        world.run(SECOND * 5);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
        for side in &world.sides {
            let took = side.heard.unwrap() - start;
            assert!(took < SECOND, "{version}: {took:?}");
            assert_eq!(side.peer_media(), Some(MediaState::default()));
        }
    }
}

#[test]
fn calls_do_without_a_handshake_if_they_have_to() {
    for version in KINDS {
        let mut settings = speaking(version);
        settings.parameters.without_handshake = true;
        let mut world = World::with(&settings);
        world.loss = 5;
        world.run(SECOND * 5);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
        world.sides[0].call.set_muted(true);
        world.run(SECOND * 5);
        let told = world.sides[1].peer_media();
        assert!(told.unwrap().muted, "{version}");
        assert!(
            world
                .sides
                .iter()
                .all(|side| side.call.hearing_stats().played > 300)
        );
    }
}

#[test]
fn every_version_connects_when_signaling_gets_lost() {
    for version in SUPPORTED_VERSIONS {
        if version == Version::V7 {
            // Nothing is sent again there.
            continue;
        }
        let mut world = World::with(&speaking(version));
        world.signaling_loss = 40;
        world.run(SECOND * 15);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
    }
}

#[test]
fn a_call_waits_and_does_not_spin() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        world.inputs = 0;
        world.run(SECOND * 10);
        // 500 frames each way are recorded and received; the rest is reports and checks.
        assert!(world.inputs < 4000, "{}", world.inputs);
    }
}

#[test]
fn sound_survives_a_bad_network() {
    let mut world = World::with_hosts();
    world.loss = 10;
    world.delay = Duration::from_millis(200);
    world.run(SECOND * 20);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    for side in &world.sides {
        let stats = side.call.hearing_stats();
        let whole = stats.played + stats.recovered;
        assert!(whole > 800 && stats.recovered > 20, "{stats:?}");
        assert!(stats.concealed < whole / 10, "{stats:?}");
    }
}

#[test]
fn a_call_takes_little_more_than_its_sound() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.bits = [0; 2];
    world.run(SECOND * 10);
    // 61 bytes come around each of the 50 packets of a second.
    let sound = DEFAULT_BITRATE + 61 * 8 * 50;
    for bits in world.bits.map(|bits| bits / 10) {
        assert!(bits < sound, "{bits} of {sound}");
    }
}

#[test]
fn a_call_fits_into_a_narrow_link() {
    let mut world = World::with_hosts();
    world.run(SECOND * 5);
    world.bandwidth = Some(44_000);
    world.run(SECOND * 15);
    let concealed = world.concealed();
    world.run(SECOND * 15);
    assert!(world.both_hear(), "{:?}", world.levels());
    for (side, before) in concealed.into_iter().enumerate() {
        assert!(world.waiting(side) < Duration::from_millis(100));
        let gaps = world.concealed()[side] - before;
        assert!(gaps < 15, "{gaps}");
    }
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn addresses_found_late_are_announced() {
    let mut world = World::new(&direct());
    world.run(SECOND * 2);
    assert_eq!(world.states(), [[], []]);
    world.add_host(1);
    world.run(SECOND);
    world.add_host(0);
    let start = world.now;
    world.run(SECOND * 2);
    assert!(world.both_hear(), "{:?}", world.levels());
    // Nothing that was said before the connection holds up what is said now.
    for side in &world.sides {
        let wait = side.heard.unwrap() - start;
        assert!(wait < Duration::from_millis(700), "{wait:?}");
    }
}

#[test]
fn a_muted_peer_sends_silence_and_says_so() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 4);
        assert_eq!(world.sides[1].peer_media(), Some(MediaState::default()));
        world.sides[0].call.set_muted(true);
        world.collect(0);
        world.run(SECOND * 6);
        let [callee, caller] = world.levels();
        assert!(caller < 100 && callee > 5000, "{:?}", world.levels());
        assert!(world.sides[1].peer_media().unwrap().muted);
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
        world.sides[0].call.set_muted(false);
        world.collect(0);
        world.run(SECOND);
        assert!(world.both_hear());
        assert!(!world.sides[1].peer_media().unwrap().muted);
    }
}

/// Then only the checks of the connection say that it is still there.
#[test]
fn a_muted_peer_may_send_nothing() {
    let mut world = World::with(&speaking(Version::V13));
    world.run(SECOND * 4);
    world.sides[0].call.set_muted(true);
    world.sides[0].stops = true;
    world.collect(0);
    world.loss = 10;
    world.run(SECOND * 60);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    world.cut = true;
    world.run(SECOND * 8);
    let lost = [State::Connected, State::Reconnecting];
    assert_eq!(world.states(), [lost, lost]);
}

#[test]
fn a_peer_without_a_microphone_is_connected() {
    let mut world = World::new(&speaking(Version::V13));
    world.sides[0].call.set_muted(true);
    world.sides[0].stops = true;
    world.add_host(0);
    world.add_host(1);
    world.run(SECOND * 30);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_call_recovers_from_an_outage() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        world.cut = true;
        world.run(SECOND * 12);
        let lost = [State::Connected, State::Reconnecting];
        assert_eq!(world.states(), [lost, lost]);
        world.cut = false;
        world.run(SECOND * 8);
        let back = [State::Connected, State::Reconnecting, State::Connected];
        assert_eq!(world.states(), [back, back]);
        assert!(world.both_hear(), "{:?}", world.levels());
    }
}

#[test]
fn a_call_goes_on_in_another_network() {
    for (version, side) in KINDS.into_iter().flat_map(|kind| [(kind, 0), (kind, 1)]) {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        world.move_host(side, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND);
        assert!(world.both_hear(), "{version}, {side}: {:?}", world.levels());
        world.run(SECOND * 10);
        // Too short to bother the user with.
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    }
}

#[test]
fn a_call_goes_on_after_a_while_without_a_network() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        let nowhere = SocketAddr::from(([0, 0, 0, 0], 0));
        let old = std::mem::replace(&mut world.sides[1].address, nowhere);
        world.sides[1].call.remove_host(old);
        world.collect(1);
        world.run(SECOND * 10);
        let lost = [State::Connected, State::Reconnecting];
        assert_eq!(world.states(), [lost, lost]);
        world.move_host(1, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND * 2);
        assert!(world.both_hear(), "{:?}", world.levels());
    }
}

/// An old address that nobody took back: the peer has to find out by itself.
#[test]
fn a_dead_address_is_given_up() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        world.sides[1].address = SocketAddr::from(([10, 0, 1, 2], 5000));
        world.add_host(1);
        world.run(SECOND * 7);
        assert!(world.both_hear(), "{:?}", world.levels());
    }
}

#[test]
fn a_lost_call_fails_and_stays_quiet() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        world.cut = true;
        world.run(SECOND * 30);
        let expected = [State::Connected, State::Reconnecting, State::Failed];
        assert_eq!(world.states(), [expected, expected]);
    }
}

#[test]
fn a_call_nobody_answers_fails() {
    let mut world = World::with_hosts();
    world.cut = true;
    world.run(SECOND * 25);
    assert_eq!(world.states(), [[State::Failed], [State::Failed]]);
}

#[test]
fn packets_of_strangers_change_nothing() {
    for version in KINDS {
        let mut world = World::with(&speaking(version));
        world.run(SECOND * 5);
        let address = world.sides[0].address;
        let peer = world.sides[1].address;
        let stranger = SocketAddr::from(([10, 0, 0, 66], 6666));
        let mut contents: Vec<Vec<u8>> = (0..=255_u8).map(|first| vec![first; 60]).collect();
        contents.extend([vec![], vec![0x80], vec![0; 1500], vec![22, 254, 253]]);
        for data in contents {
            for source in [peer, stranger] {
                let packet = Packet {
                    source,
                    destination: address,
                    transport: Transport::Udp,
                    data: data.clone(),
                };
                world.sides[0].call.receive_packet(world.now, &packet);
                world.collect(0);
            }
            world.sides[0].call.receive_signaling(world.now, &data);
            world.collect(0);
        }
        world.run(SECOND * 5);
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
        assert!(world.both_hear());
    }
}

/// A peer that says what a test wants, and a call that listens.
struct Script {
    now: Instant,
    call: Call,
    link: SignalingLink,
}

impl Script {
    fn new(role: Role) -> Self {
        let now = Instant::now();
        let settings = direct();
        Self {
            now,
            call: Call::new(&key(role), &settings, now).unwrap(),
            link: SignalingLink::new(
                &key(role.peer()),
                settings.version,
                settings.parameters,
                now,
            )
            .unwrap(),
        }
    }

    /// Sends a message and returns what the call has to say.
    fn say(&mut self, message: &Message) -> Vec<Message> {
        self.link.send(self.now, message).unwrap();
        self.exchange()
    }

    fn exchange(&mut self) -> Vec<Message> {
        let mut quiet = false;
        while !quiet {
            quiet = true;
            while let Some(data) = self.link.poll_packet(self.now) {
                self.call.receive_signaling(self.now, &data);
                quiet = false;
            }
            loop {
                match self.call.poll(self.now) {
                    Output::Timeout(_) => break,
                    Output::Signaling(data) => {
                        self.link.receive(self.now, &data);
                        quiet = false;
                    }
                    Output::Packet(_) | Output::Event(_) => {}
                }
            }
        }
        std::iter::from_fn(|| self.link.poll_message()).collect()
    }
}

/// A peer's side of the negotiation.
fn peer() -> Rtc {
    Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .set_crypto_provider(Arc::new(handshake::crypto()))
        .build(Instant::now())
}

fn offer_of(peer: &mut Rtc) -> (String, SdpPendingOffer) {
    let mut changes = peer.sdp_api();
    changes.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
    let (offer, pending) = changes.apply().unwrap();
    (offer.to_sdp_string(), pending)
}

fn answer_in(messages: &[Message]) -> Option<SdpAnswer> {
    messages.iter().find_map(|message| match message {
        Message::Answer { sdp } => Some(SdpAnswer::from_sdp_string(sdp).unwrap()),
        _ => None,
    })
}

#[test]
fn the_caller_offers_and_the_callee_waits() {
    let mut script = Script::new(Role::Caller);
    let said = script.exchange();
    let [Message::Offer { sdp }] = &said[..] else {
        panic!("{said:?}");
    };
    assert!(sdp.contains("m=audio ") && sdp.contains("m=application "));
    assert!(sdp.contains("opus/48000/2") && sdp.contains("a=setup:actpass"));
    assert_eq!(Script::new(Role::Callee).exchange(), []);
}

#[test]
fn addresses_are_told_after_the_description() {
    let mut script = Script::new(Role::Callee);
    let host = SocketAddr::from(([10, 0, 0, 2], 4000));
    script.call.add_host(script.now, host).unwrap();
    script.call.add_host(script.now, host).unwrap();
    assert_eq!(script.exchange(), []);
    let (sdp, _) = offer_of(&mut peer());
    let said = script.say(&Message::Offer { sdp });
    let [
        Message::Answer { sdp: answer },
        Message::Candidate { sdp, mid, mline },
    ] = &said[..]
    else {
        panic!("{said:?}");
    };
    assert!(!answer.contains("a=candidate"));
    assert!(sdp.starts_with("candidate:") && sdp.contains(" 10.0.0.2 4000 typ host"));
    assert_eq!(
        (Some(mid.as_str()), *mline),
        (sdp::attribute(answer, "mid"), 0)
    );
}

/// libwebrtc drops addresses with the tag of an earlier description.
#[test]
fn addresses_are_told_again_with_every_new_way_to_connect() {
    let mut script = Script::new(Role::Callee);
    let host = SocketAddr::from(([10, 0, 0, 2], 4000));
    script.call.add_host(script.now, host).unwrap();
    let mut peer = peer();
    let mut tags = Vec::new();
    for _ in 0..3 {
        let mut changes = peer.sdp_api();
        if tags.is_empty() {
            changes.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        } else {
            changes.ice_restart(true);
        }
        let (offer, pending) = changes.apply().unwrap();
        let sdp = offer.to_sdp_string();
        let said = script.say(&Message::Offer { sdp });
        let [
            Message::Answer { sdp: answer },
            Message::Candidate { sdp, .. },
        ] = &said[..]
        else {
            panic!("{said:?}");
        };
        let tag = sdp::attribute(answer, "ice-ufrag").unwrap().to_owned();
        assert!(sdp.ends_with(&format!(" ufrag {tag}")), "{sdp}");
        assert!(!tags.contains(&tag));
        tags.push(tag);
        let answer = answer_in(&said).unwrap();
        peer.sdp_api().accept_answer(pending, answer).unwrap();
    }
}

#[test]
fn of_two_offers_at_once_the_caller_gives_way() {
    let mut script = Script::new(Role::Caller);
    assert!(matches!(script.exchange()[..], [Message::Offer { .. }]));
    let mut peer = peer();
    let (sdp, pending) = offer_of(&mut peer);
    let said = script.say(&Message::Offer { sdp });
    peer.sdp_api()
        .accept_answer(pending, answer_in(&said).unwrap())
        .unwrap();
    // What it wanted itself comes after that.
    let Some(Message::Offer { sdp }) = said.last() else {
        panic!("{said:?}");
    };
    assert!(sdp.contains("m=application "));
}

/// Older versions of tgcalls send their sound in a section of its own instead of the offered
/// one.
#[test]
fn a_second_stream_of_the_peer_is_accepted() {
    let mut script = Script::new(Role::Callee);
    let mut peer = peer();
    for sections in [1, 2] {
        let (sdp, pending) = offer_of(&mut peer);
        let answer = answer_in(&script.say(&Message::Offer { sdp })).unwrap();
        let accepted = answer.to_sdp_string().matches("a=sendrecv").count();
        assert_eq!(accepted, sections);
        peer.sdp_api().accept_answer(pending, answer).unwrap();
    }
}

#[test]
fn descriptions_that_make_no_sense_are_ignored() {
    let sdp = |text: &str| text.to_owned();
    for text in ["", "v=0", "v=0\r\na=candidate:", "\0\0", "m=audio 9 x 0"] {
        let mut script = Script::new(Role::Callee);
        assert_eq!(script.say(&Message::Offer { sdp: sdp(text) }), []);
        assert_eq!(script.say(&Message::Answer { sdp: sdp(text) }), []);
        // The call goes on.
        let (sdp, _) = offer_of(&mut peer());
        assert!(answer_in(&script.say(&Message::Offer { sdp })).is_some());
    }
}

#[test]
fn an_address_nobody_can_reach_is_refused() {
    let now = Instant::now();
    let mut call = Call::new(&key(Role::Caller), &direct(), now).unwrap();
    let address = SocketAddr::from(([0, 0, 0, 0], 4000));
    let refused = call.add_host(now, address);
    assert!(matches!(refused, Err(Error::Address { address: a }) if a == address));
}

#[test]
fn debug_output_has_no_secrets() {
    let call = Call::new(&key(Role::Caller), &direct(), Instant::now()).unwrap();
    let text = format!("{call:?}");
    assert!(text.starts_with("Call { state: Connecting"));
    assert!(!text.contains("ufrag") && !text.contains("pwd"));
}

#[test]
fn lost_checks_hold_a_call_up_only_for_a_moment() {
    for version in KINDS {
        let mut world = World::new(&speaking(version));
        world.lost_first = [3, 3];
        world.add_host(0);
        world.add_host(1);
        world.run(SECOND * 3 / 2);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
    }
}

#[test]
fn a_connection_takes_no_longer_than_it_has_to() {
    // Which of the peers' first packets come too early depends on the moment.
    for wait in 0..8 {
        let mut world = World::new(&direct());
        world.add_host(1);
        world.run(SECOND * 3 + Duration::from_millis(wait * 17));
        world.add_host(0);
        let start = world.now;
        world.run(SECOND);
        for side in &world.sides {
            let took = side.heard.unwrap() - start;
            assert!(took < Duration::from_millis(700), "{wait}: {took:?}");
        }
    }
}

#[test]
fn a_relay_carries_a_call_that_may_not_go_straight() {
    let mut world = World::with(&relayed(3));
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    assert_eq!(world.ways[0], 0);
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND, "{took:?}");
        // The peer isn't told where this device is.
        let own = side.address.ip().to_string();
        assert_eq!(side.call.addresses.len(), 3);
        for address in &side.call.addresses {
            let line = address.line.as_ref().unwrap();
            assert!(!line.contains(&own), "{address:?}");
        }
    }
}

#[test]
fn a_relay_joins_different_networks() {
    let mut world = World::new(&relayed(2));
    world.sides[1].address = "[2001:db8::99]:4000".parse().unwrap();
    world.add_host(0);
    world.add_host(1);
    world.run(SECOND * 3);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn the_straight_way_is_preferred() {
    let settings = Settings {
        peer_to_peer: true,
        ..relayed(2)
    };
    let mut world = World::with(&settings);
    world.run(SECOND * 5);
    world.ways = [0; 2];
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    let [straight, relayed] = world.ways;
    assert!(straight > 500 && relayed < 100, "{:?}", world.ways);
}

#[test]
fn peers_behind_routers_find_each_other() {
    let mut world = hidden(&helped(false));
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    world.ways = [0; 2];
    world.run(SECOND * 30);
    assert!(world.both_hear(), "{:?}", world.levels());
    // Nobody asks the server any more.
    let [straight, helped] = world.ways;
    assert!(straight > 2000 && helped == 0, "{:?}", world.ways);
}

#[test]
fn peers_behind_routers_need_help() {
    let mut world = hidden(&direct());
    world.run(SECOND * 5);
    assert_eq!(world.states(), [[], []]);
}

/// The kinds of all addresses that a side told the other.
fn told(side: &Side) -> Vec<&str> {
    let announced = side.call.addresses[..side.call.announced].iter();
    announced
        .filter_map(|known| Some(known.line.as_ref()?.split_once(" typ ")?.1))
        .collect()
}

#[test]
fn a_turn_server_carries_a_call_that_may_not_go_straight() {
    let settings = Settings {
        peer_to_peer: false,
        ..helped(true)
    };
    let mut world = hidden(&settings);
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    for side in &world.sides {
        assert_eq!(told(side), ["relay"]);
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND, "{took:?}");
    }
    assert_eq!(world.ways[0], 0);
    let now = world.now;
    assert_eq!(world.sides.map(|side| side.call.end(now).len()), [1, 1]);
}

#[test]
fn a_turn_server_helps_where_there_is_no_straight_way() {
    let mut world = hidden(&helped(true));
    world.walled = true;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    for side in &world.sides {
        assert_eq!(told(side), ["host", "srflx", "relay"]);
    }
    // The straight way opens and is taken.
    world.walled = false;
    world.run(SECOND * 30);
    world.ways = [0; 2];
    world.run(SECOND * 10);
    assert!(world.both_hear(), "{:?}", world.levels());
    let [straight, relayed] = world.ways;
    assert!(straight > 500 && relayed < 200, "{:?}", world.ways);
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_relay_helps_where_there_is_no_straight_way() {
    let settings = Settings {
        peer_to_peer: true,
        ..relayed(2)
    };
    let mut world = World::with(&settings);
    world.walled = true;
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND, "{took:?}");
    }
    // The straight way opens: nobody notices.
    world.walled = false;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_call_goes_by_tcp_where_only_that_gets_through() {
    let mut settings = relayed(2);
    settings.servers[1].kind = ServerKind::Reflector {
        peer_tag: [2; 16],
        tcp: true,
    };
    let mut world = World::new(&settings);
    world.no_datagrams = true;
    world.add_host(0);
    world.add_host(1);
    let start = world.now;
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    for side in &world.sides {
        let took = side.heard.unwrap() - start;
        assert!(took < SECOND * 2, "{took:?}");
    }

    // Better ways are taken when there are any.
    world.no_datagrams = false;
    world.run(SECOND * 5);
    world.relays.remove(1);
    world.run(SECOND * 5);
    assert!(world.both_hear(), "{:?}", world.levels());
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
}

#[test]
fn a_relayed_call_goes_on_in_another_network() {
    for side in [0, 1] {
        let mut world = World::with(&relayed(2));
        world.run(SECOND * 5);
        world.move_host(side, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND);
        assert!(world.both_hear(), "{side}: {:?}", world.levels());
        world.run(SECOND * 10);
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    }
}

#[test]
fn peers_that_know_their_names_at_relays_say_nothing_of_them() {
    for version in KINDS {
        let mut settings = Settings {
            version,
            ..relayed(2)
        };
        settings.parameters.known_relay_names = true;
        let mut world = World::with(&settings);
        world.run(SECOND * 5);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
        for side in &world.sides {
            // Where the peers send descriptions they aren't asked for this.
            let announced = if version.has_descriptions() { 2 } else { 0 };
            assert_eq!(told(side).len(), announced, "{version}");
        }
        world.move_host(1, SocketAddr::from(([10, 0, 1, 2], 5000)));
        world.run(SECOND * 5);
        assert!(world.both_hear(), "{version}: {:?}", world.levels());
        assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    }
}

#[test]
fn a_call_goes_on_when_its_relay_fails() {
    let mut world = World::with(&relayed(2));
    world.run(SECOND * 5);
    world.relays.remove(0);
    world.run(SECOND * 8);
    // It was the one in use, but too short to bother the user with.
    assert_eq!(world.states(), [[State::Connected], [State::Connected]]);
    assert!(world.both_hear(), "{:?}", world.levels());
}

#[test]
fn names_at_unknown_relays_are_ignored() {
    let mut script = Script::new(Role::Callee);
    let (sdp, _) = offer_of(&mut peer());
    script.say(&Message::Offer { sdp });
    for host in ["reflector-9-5.reflector", "100::9:0:5", "example.com"] {
        let said = script.say(&Message::Candidate {
            sdp: format!("candidate:1 1 udp 2 {host} 598 typ relay raddr 0.0.0.0 rport 0"),
            mid: "0".into(),
            mline: 0,
        });
        assert_eq!(said, []);
    }
}
