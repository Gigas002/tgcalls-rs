use super::*;

fn way(ours: u8, theirs: u8) -> Way {
    let address = |last| SocketAddr::from(([10, 0, 0, last], 4000));
    (address(ours), address(theirs))
}

const CHECK: bool = true;
const SOUND: bool = false;
const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_peer_that_speaks_is_missed_soon() {
    let start = Instant::now();
    let mut pulse = Pulse::new(start);
    assert_eq!(pulse.gone_at(), None);
    pulse.received(start, way(1, 2), SOUND);
    assert_eq!(pulse.gone_at(), Some(start + RECEIVE_TIMEOUT));
}

#[test]
fn a_quiet_peer_is_given_more_time() {
    let start = Instant::now();
    let mut pulse = Pulse::new(start);
    pulse.sent(way(1, 2));
    pulse.received(start, way(1, 2), CHECK);
    assert_eq!(pulse.gone_at(), Some(start + QUIET_TIMEOUT));
    pulse.received(start, way(1, 2), SOUND);
    assert_eq!(pulse.gone_at(), Some(start + RECEIVE_TIMEOUT));
    pulse.received(start + SECOND * 2, way(1, 2), CHECK);
    assert_eq!(pulse.gone_at(), Some(start + SECOND * 2 + QUIET_TIMEOUT));
}

#[test]
fn checks_count_only_where_our_sound_goes() {
    let start = Instant::now();
    let mut pulse = Pulse::new(start);
    pulse.sent(way(1, 2));
    pulse.received(start, way(1, 2), SOUND);
    let gone = pulse.gone_at();
    for other in [way(1, 3), way(4, 2)] {
        pulse.received(start + SECOND, other, CHECK);
        assert_eq!(pulse.gone_at(), gone);
        assert_eq!(pulse.look_at(), None);
    }
}

#[test]
fn a_dead_way_is_given_up_when_there_may_be_a_better_one() {
    let start = Instant::now();
    let mut pulse = Pulse::new(start);
    pulse.sent(way(1, 2));
    pulse.received(start, way(1, 2), SOUND);
    assert_eq!(pulse.look_at(), None);
    pulse.received(start + SECOND, way(1, 3), SOUND);
    assert_eq!(pulse.look_at(), Some(start + DOUBT_AFTER));
    // Both work.
    pulse.received(start + SECOND, way(1, 2), CHECK);
    assert_eq!(pulse.look_at(), Some(start + SECOND + DOUBT_AFTER));
    pulse.looked(start + SECOND * 2);
    assert_eq!(pulse.look_at(), None);
    pulse.doubt();
    assert_eq!(pulse.look_at(), Some(start + SECOND * 2 + DOUBT_AFTER));
}
