use super::*;

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_connection_that_never_comes_fails() {
    let start = Instant::now();
    let mut connection = Connection::new(start);
    assert_eq!(connection.poll_timeout(), Some(start + FAIL_AFTER));
    assert_eq!(connection.update(start + SECOND * 19, false), None);
    assert!(!connection.restart(start + SECOND * 19));
    let end = start + FAIL_AFTER;
    assert_eq!(connection.update(end, false), Some(State::Failed));
    assert_eq!(connection.poll_timeout(), None);
    assert_eq!(connection.update(end + SECOND, true), None);
    assert_eq!(connection.state(), State::Failed);
}

#[test]
fn a_short_loss_is_not_reported() {
    let start = Instant::now();
    let mut connection = Connection::new(start);
    assert_eq!(connection.update(start, true), Some(State::Connected));
    assert_eq!(connection.poll_timeout(), None);
    let lost = start + SECOND * 60;
    assert_eq!(connection.update(lost, false), None);
    assert_eq!(connection.poll_timeout(), Some(lost + REPORT_AFTER));
    assert_eq!(connection.update(lost + SECOND, true), None);
    assert_eq!(connection.state(), State::Connected);
}

#[test]
fn a_long_loss_is_reported_and_negotiated_anew_until_it_fails() {
    let start = Instant::now();
    let mut connection = Connection::new(start);
    connection.update(start, true);
    connection.update(start, false);
    let mut seen = Vec::new();
    while let Some(at) = connection.poll_timeout() {
        if let Some(state) = connection.update(at, false) {
            seen.push((at - start, format!("{state:?}")));
        }
        if connection.restart(at) {
            seen.push((at - start, "restart".into()));
        }
    }
    let expected = [
        (2, "Reconnecting"),
        (2, "restart"),
        (7, "restart"),
        (12, "restart"),
        (17, "restart"),
        (20, "Failed"),
    ];
    assert_eq!(
        seen,
        expected.map(|(s, what)| (SECOND * s, what.to_owned()))
    );
}

#[test]
fn a_connection_that_comes_back_starts_counting_anew() {
    let start = Instant::now();
    let mut connection = Connection::new(start);
    connection.update(start, true);
    connection.update(start, false);
    connection.update(start + SECOND * 19, false);
    let back = start + SECOND * 19;
    assert_eq!(connection.update(back, true), Some(State::Connected));
    connection.update(back, false);
    assert_eq!(
        connection.update(back + SECOND * 19, false),
        Some(State::Reconnecting)
    );
}
