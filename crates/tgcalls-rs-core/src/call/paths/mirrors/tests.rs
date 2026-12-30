use super::*;

const SERVERS: [&str; 2] = ["192.0.2.1:3478", "192.0.2.2:3478"];

fn local() -> SocketAddr {
    ([10, 0, 0, 1], 4000).into()
}

fn mirrors() -> Mirrors {
    let mut servers = SERVERS.map(|server| server.parse().unwrap()).to_vec();
    servers.push("[2001:db8::1]:3478".parse().unwrap());
    Mirrors::new(servers)
}

/// What a server says to a question.
fn answer(question: &Packet, outside: &str) -> Packet {
    let message = Message::from_bytes(&question.data).unwrap();
    assert!(message.has_method(BINDING) && message.has_class(MessageClass::Request));
    let address = XorMappedAddress::new(outside.parse().unwrap(), message.transaction_id());
    let mut answer = Message::builder_success(&message, MessageWriteVec::new());
    answer.add_attribute(&address).unwrap();
    Packet {
        source: question.destination,
        destination: question.source,
        transport: Transport::Udp,
        data: answer.finish(),
    }
}

#[test]
fn servers_are_asked_until_they_answer() {
    let start = Instant::now();
    let mut mirrors = mirrors();
    mirrors.add_host(start, local());
    let mut asked = Vec::new();
    while asked.len() < 14 {
        let at = mirrors.poll_timeout().unwrap();
        while let Some(question) = mirrors.poll_question(at) {
            assert_eq!(
                (question.source, question.destination.is_ipv4()),
                (local(), true)
            );
            asked.push((at - start).as_millis());
        }
    }
    let expected = [0, 500, 1500, 3500, 7500, 15_500, 25_500];
    let both: Vec<_> = expected.iter().flat_map(|at| [*at; 2]).collect();
    assert_eq!(asked, both);
}

#[test]
fn an_answer_shows_the_address_once() {
    let now = Instant::now();
    let mut mirrors = mirrors();
    mirrors.add_host(now, local());
    let questions = [(); 2].map(|()| mirrors.poll_question(now).unwrap());
    let outside = "203.0.113.7:61000";
    let mut wrong = answer(&questions[0], outside);
    wrong.source = questions[1].destination;
    assert!(!mirrors.receive(now, &wrong));
    for question in &questions {
        let answer = answer(question, outside);
        assert!(mirrors.receive(now, &answer));
        // Nobody asked for the second one.
        assert!(!mirrors.receive(now, &answer));
    }
    let found = Mirrored {
        local: local(),
        outside: outside.parse().unwrap(),
    };
    assert_eq!(mirrors.poll_found(), Some(found));
    assert_eq!(mirrors.poll_found(), None);

    let later = now + KEEP_INTERVAL;
    assert_eq!(mirrors.poll_timeout(), Some(later));
    let question = mirrors.poll_question(later).unwrap();
    assert!(mirrors.receive(later, &answer(&question, "203.0.113.7:62000")));
    assert_eq!(mirrors.poll_found().unwrap().outside.port(), 62_000);
}

#[test]
fn an_address_nobody_hides_is_not_new() {
    let now = Instant::now();
    let mut mirrors = mirrors();
    mirrors.add_host(now, local());
    let question = mirrors.poll_question(now).unwrap();
    assert!(mirrors.receive(now, &answer(&question, "10.0.0.1:4000")));
    assert_eq!(mirrors.poll_found(), None);
}

#[test]
fn nobody_is_asked_during_a_connection_or_for_an_address_that_is_gone() {
    let now = Instant::now();
    let mut mirrors = mirrors();
    mirrors.add_host(now, local());
    mirrors.set_connected(true);
    assert_eq!(
        (mirrors.poll_timeout(), mirrors.poll_question(now)),
        (None, None)
    );
    mirrors.set_connected(false);
    let question = mirrors.poll_question(now).unwrap();
    mirrors.remove_host(local());
    assert_eq!(
        (mirrors.poll_timeout(), mirrors.poll_question(now)),
        (None, None)
    );
    assert!(!mirrors.receive(now, &answer(&question, "203.0.113.7:61000")));
}

#[test]
fn answers_without_an_address_are_no_answers() {
    let now = Instant::now();
    let mut mirrors = mirrors();
    mirrors.add_host(now, local());
    let question = mirrors.poll_question(now).unwrap();
    for data in [&b""[..], b"\x01\x01\0\0", &question.data] {
        let packet = Packet {
            data: data.to_vec(),
            ..answer(&question, "203.0.113.7:61000")
        };
        assert!(!mirrors.receive(now, &packet));
    }
    let message = Message::from_bytes(&question.data).unwrap();
    let refusal = Message::builder_error(&message, MessageWriteVec::new()).finish();
    let packet = Packet {
        data: refusal,
        ..answer(&question, "203.0.113.7:61000")
    };
    assert!(mirrors.receive(now, &packet));
    assert_eq!(mirrors.poll_found(), None);
}
