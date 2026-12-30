//! A STUN and TURN server.

use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

use turn_server_proto::api::{TurnServerApi, TurnServerPollRet};
use turn_server_proto::server::TurnServer;
use turn_server_proto::stun::agent::Transmit;
use turn_server_proto::types::prelude::*;
use turn_server_proto::types::{Instant as Tick, TransportType};

use crate::server::{Credentials, Server, ServerKind};

const IP: [u8; 4] = [192, 0, 2, 200];
const PORT: u16 = 3478;

/// The server, which has the ports from 50001 for its clients.
pub(in crate::call) struct Helper {
    server: TurnServer,
    start: Instant,
    given: u16,
}

/// A datagram: from where, to where and what.
pub(in crate::call) type Datagram = (SocketAddr, SocketAddr, Vec<u8>);

impl Helper {
    pub(in crate::call) fn new(now: Instant) -> Self {
        let mut server = TurnServer::new(TransportType::Udp, Self::address(), "here".into());
        let Credentials { username, password } = Self::credentials();
        server.add_user(username, password);
        Self {
            server,
            start: now,
            given: 50_000,
        }
    }

    pub(in crate::call) fn address() -> SocketAddr {
        (IP, PORT).into()
    }

    pub(in crate::call) fn credentials() -> Credentials {
        Credentials {
            username: "user".into(),
            password: "secret".into(),
        }
    }

    /// What a call is told of it.
    pub(in crate::call) fn describe(stun: bool, turn: Option<Credentials>) -> Server {
        Server {
            id: 9,
            ipv4: Some(IP.into()),
            ipv6: None,
            port: PORT,
            kind: ServerKind::WebRtc { stun, turn },
        }
    }

    /// Whether what goes there goes to it.
    pub(in crate::call) fn is_at(address: SocketAddr) -> bool {
        address.ip() == IpAddr::from(IP)
    }

    /// What it sends for a datagram.
    pub(in crate::call) fn receive(&mut self, now: Instant, datagram: &Datagram) -> Vec<Datagram> {
        let (source, destination, data) = datagram;
        let tick = Tick::ZERO + now.saturating_duration_since(self.start);
        let received = Transmit::new(&data[..], TransportType::Udp, *source, *destination);
        let answer = self.server.recv(received, tick);
        let mut sent: Vec<_> = answer
            .map(|answer| {
                // turn-server-proto 0.8 sends the answer to a STUN question to itself.
                let to = Some(answer.to).filter(|to| to != destination);
                (answer.from, to.unwrap_or(*source), answer.data.build())
            })
            .into_iter()
            .collect();
        while let TurnServerPollRet::AllocateSocket {
            transport,
            listen_addr,
            client_addr,
            allocation_transport,
            family,
        } = self.server.poll(tick)
        {
            self.given += 1;
            self.server.allocated_socket(
                transport,
                listen_addr,
                client_addr,
                allocation_transport,
                family,
                Ok((IP, self.given).into()),
                tick,
            );
        }
        while let Some(more) = self.server.poll_transmit(tick) {
            sent.push((more.from, more.to, more.data));
        }
        sent
    }
}
