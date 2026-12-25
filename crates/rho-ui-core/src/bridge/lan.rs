//! Trust in a private network that carries a bridge's token over `ws://`:
//! which local network this machine reaches the bridge on, told apart by
//! its subnet and its gateway's hardware address ([`LocalNetwork`]), and
//! whether the user trusts it. Reads this machine's interfaces and routes
//! (netdev), and may ask the gateway for its hardware address (ARP). Behind
//! the `lan-trust` feature: without it, no private network carries the
//! token over `ws://`.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use super::{BridgeRefusal, LocalNetwork};
use crate::daemon::DaemonError;

/// Whether `ws://` may carry the token to the bridge at `host`, whose
/// private addresses are `private`, given the `trusted` networks: each
/// must be reached on one of them, as this machine is connected now.
/// Reads the networks off the I/O runtime's worker.
///
/// # Errors
///
/// [`BridgeRefusal::Untrusted`]; or [`DaemonError::Offline`] while this
/// machine can't tell which network it is on, as during an outage, which
/// a redial asks again.
pub(super) async fn check(
    trusted: &[LocalNetwork],
    host: String,
    private: Vec<IpAddr>,
) -> Result<(), DaemonError> {
    // Reads this machine's interfaces and routes, and may send.
    let reading = trusted.to_vec();
    let readings = tokio::task::spawn_blocking(move || read_networks(&private, &reading))
        .await
        .map_err(|error| {
            DaemonError::Unreachable(format!("couldn't read this machine's networks: {error}"))
        })?;
    judge(trusted, host, readings)
}

/// How long the gateway of a trusted network is waited for while its
/// hardware address isn't resolved, as after an outage, once asked:
/// past Linux's second ARP request, a second after the first
/// (`retrans_time_ms`; other OSes unmeasured). The try would fail
/// otherwise, and rho-ui's redial try again a second after it began
/// ([`crate::connection::REDIAL_WAIT`]), so waiting costs a redial
/// little, and its dial goes as soon as the gateway answers.
const ARP_WAIT: Duration = Duration::from_millis(1500);

/// How often the networks are read again meanwhile.
const ARP_POLL: Duration = Duration::from_millis(50);

/// The networks this machine reaches `private` on, once the gateway of
/// any `trusted` one that wasn't resolved answers, or [`ARP_WAIT`]
/// passes ([`settle`]).
fn read_networks(private: &[IpAddr], trusted: &[LocalNetwork]) -> Vec<Reading> {
    let read = || {
        let interfaces = netdev::get_interfaces();
        private
            .iter()
            .map(|ip| read_network(&interfaces, *ip))
            .collect()
    };
    let polls = ARP_WAIT.as_millis() / ARP_POLL.as_millis();
    let polls = u32::try_from(polls).unwrap_or(u32::MAX);
    settle(read, trusted, ask_for, polls)
}

/// What `read` says once it has no gateway left to ask, or after
/// `polls` more reads, [`ARP_POLL`] apart. The gateway of a network
/// `trusted` with one, whose hardware address isn't resolved, as after
/// an outage, is asked for (`ask`) once: [`judge`] can't tell that
/// network until it answers. Another is judged as it reads.
fn settle(
    mut read: impl FnMut() -> Vec<Reading>,
    trusted: &[LocalNetwork],
    mut ask: impl FnMut(SocketAddr),
    polls: u32,
) -> Vec<Reading> {
    let to_ask = |readings: &[Reading]| -> Vec<SocketAddr> {
        readings
            .iter()
            .filter_map(|reading| match reading {
                Reading::Unresolved {
                    subnet,
                    gateway: Some(gateway),
                } if is_trusted_with_gateway(trusted, subnet) => Some(*gateway),
                _ => None,
            })
            .collect()
    };
    let mut readings = read();
    let unresolved = to_ask(&readings);
    if unresolved.is_empty() {
        return readings;
    }
    unresolved.into_iter().for_each(&mut ask);
    for _ in 0..polls {
        std::thread::sleep(ARP_POLL);
        readings = read();
        if to_ask(&readings).is_empty() {
            break;
        }
    }
    readings
}

/// Whether the user trusts `subnet` behind some gateway: one it reads
/// with none can't be told from it.
fn is_trusted_with_gateway(trusted: &[LocalNetwork], subnet: &str) -> bool {
    trusted
        .iter()
        .any(|known| known.subnet == subnet && known.gateway.is_some())
}

/// What this machine can tell of the local network it reaches an
/// address on.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reading {
    /// That network.
    On(LocalNetwork),
    /// A network on `subnet` whose gateway's hardware address isn't
    /// known: it has no gateway, or one whose address doesn't resolve,
    /// as once it stopped answering ARP while the link was down.
    /// `gateway` is where to ask it again, where a route names one.
    Unresolved {
        subnet: String,
        gateway: Option<SocketAddr>,
    },
    /// No interface reaches the address.
    Off,
}

/// Whether `ws://` may carry the token to the bridge at `host`, over
/// the networks `readings` say, given the `trusted` ones. A network
/// that can't be told now, as during an outage, fails as the network
/// does, for a redial to read again, and before any refusal: no
/// interface reaches the bridge, or its subnet is trusted with a
/// gateway that hasn't answered. Another unresolved one is its subnet
/// alone, as a LAN without a router is, which the user may trust.
pub(super) fn judge(
    trusted: &[LocalNetwork],
    host: String,
    readings: Vec<Reading>,
) -> Result<(), DaemonError> {
    let unknown = || {
        Err(DaemonError::Offline(format!(
            "couldn't tell which network {host} is on"
        )))
    };
    let mut untrusted = None;
    for reading in readings {
        let network = match reading {
            Reading::On(network) => network,
            Reading::Off => return unknown(),
            Reading::Unresolved { subnet, .. } if is_trusted_with_gateway(trusted, &subnet) => {
                return unknown()
            }
            Reading::Unresolved { subnet, .. } => LocalNetwork {
                subnet,
                gateway: None,
            },
        };
        if !trusted.contains(&network) {
            untrusted.get_or_insert(network);
        }
    }
    match untrusted {
        Some(network) => Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
            host,
            network: Some(network),
        })),
        None => Ok(()),
    }
}

/// The local network this machine reaches `ip` on, among `interfaces`:
/// the subnet of the interface `ip` is on, else of the default
/// route's, with its gateway's hardware address. An interface with no
/// hardware address of its own, as a VPN's tunnel, has a gateway
/// without one, so its subnet alone tells its network.
fn read_network(interfaces: &[netdev::Interface], ip: IpAddr) -> Reading {
    let subnet_of = |interface: &netdev::Interface, ip: Option<IpAddr>| -> Option<String> {
        let v4 = interface
            .ipv4
            .iter()
            .map(|net| netdev::ipnet::IpNet::V4(*net));
        let v6 = interface
            .ipv6
            .iter()
            .map(|net| netdev::ipnet::IpNet::V6(*net));
        v4.chain(v6)
            .find(|net| ip.is_none_or(|ip| net.contains(&ip)))
            .map(|net| net.trunc().to_string())
    };
    let on = interfaces
        .iter()
        .find_map(|interface| Some((interface, subnet_of(interface, Some(ip))?)))
        .or_else(|| {
            let default = interfaces.iter().find(|interface| interface.default)?;
            Some((default, subnet_of(default, None)?))
        });
    let Some((interface, subnet)) = on else {
        return Reading::Off;
    };
    let zero = netdev::MacAddr::zero();
    let gateway = match &interface.gateway {
        Some(device) if device.mac_addr != zero => Some(device.mac_addr.to_string()),
        // A tunnel has no hardware address, nor its gateway: its
        // subnet is its network.
        _ if interface.mac_addr.is_none_or(|mac| mac == zero) => None,
        None => {
            return Reading::Unresolved {
                subnet,
                gateway: None,
            }
        }
        Some(device) => {
            return Reading::Unresolved {
                subnet,
                gateway: ask_at(device, interface.index),
            }
        }
    };
    Reading::On(LocalNetwork { subnet, gateway })
}

/// Where to ask the gateway `device`, on interface `index`, for its
/// hardware address: its discard port, where nothing answers, scoped
/// to the interface where its address is link-local, as a router's
/// IPv6 one is.
fn ask_at(device: &netdev::NetworkDevice, index: u32) -> Option<SocketAddr> {
    /// The discard service's port.
    const DISCARD: u16 = 9;
    if let Some(v4) = device.ipv4.first() {
        return Some(SocketAddr::new(IpAddr::V4(*v4), DISCARD));
    }
    let v6 = *device.ipv6.first()?;
    let scope = if v6.is_unicast_link_local() { index } else { 0 };
    Some(SocketAddr::V6(std::net::SocketAddrV6::new(
        v6, DISCARD, 0, scope,
    )))
}

/// Sends `gateway` an empty datagram, so this machine asks for its
/// hardware address again: a neighbour entry that failed during an
/// outage is otherwise asked for only once something else goes
/// through the gateway, and the check fails before the dial would.
/// Best effort.
fn ask_for(gateway: SocketAddr) {
    let any: IpAddr = match gateway {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    if let Ok(socket) = std::net::UdpSocket::bind((any, 0)) {
        let _ = socket.send_to(&[], gateway);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This machine's hardware address on the LAN.
    const OWN: [u8; 6] = [2, 0x77, 0, 0, 0, 2];
    /// The trusted LAN's gateway's.
    const HOME_GATEWAY: [u8; 6] = [2, 0x77, 0, 0, 0, 1];

    /// An interface at 10.77.0.2/24, with hardware address `mac` (none
    /// for a tunnel), whose default route, if `gateway_mac`, goes
    /// through 10.77.0.1, at that address (zero while unresolved).
    fn interface(mac: Option<[u8; 6]>, gateway_mac: Option<[u8; 6]>) -> netdev::Interface {
        let mac_of = |[a, b, c, d, e, f]: [u8; 6]| netdev::MacAddr::new(a, b, c, d, e, f);
        let mut interface = netdev::Interface::dummy();
        interface.mac_addr = mac.map(mac_of);
        interface.ipv4 = vec!["10.77.0.2/24".parse().expect("a subnet")];
        interface.gateway = gateway_mac.map(|gateway_mac| {
            let mut gateway = netdev::NetworkDevice::new();
            gateway.mac_addr = mac_of(gateway_mac);
            gateway.ipv4 = vec!["10.77.0.1".parse().expect("an address")];
            gateway
        });
        interface
    }

    /// A trusted LAN whose gateway stopped answering ARP in an outage
    /// is read as unresolved, not as the same subnet without a
    /// gateway, which is another, untrusted network: the try fails as
    /// the network does, so a redial goes on, and asks the gateway
    /// again. Once it answers, the network is the trusted one again.
    #[test]
    fn an_unresolved_gateway_of_a_trusted_lan_is_asked_again() {
        let bridge: IpAddr = "10.77.0.1".parse().expect("an address");
        let home = LocalNetwork::parse("10.77.0.0/24 via 02:77:00:00:00:01").expect("a network");
        let judged = |interface: netdev::Interface| {
            judge(
                std::slice::from_ref(&home),
                "10.77.0.1".to_owned(),
                vec![read_network(&[interface], bridge)],
            )
        };

        let dark = interface(Some(OWN), Some([0; 6]));
        assert_eq!(
            read_network(std::slice::from_ref(&dark), bridge),
            Reading::Unresolved {
                subnet: "10.77.0.0/24".to_owned(),
                gateway: Some(SocketAddr::new(bridge, 9)),
            }
        );
        assert!(matches!(judged(dark), Err(DaemonError::Offline(_))));
        // Its default route not back yet, as while the network is set
        // up again.
        assert!(matches!(
            judged(interface(Some(OWN), None)),
            Err(DaemonError::Offline(_))
        ));

        assert!(judged(interface(Some(OWN), Some(HOME_GATEWAY))).is_ok());
        assert!(matches!(
            judged(interface(Some(OWN), Some([2, 0x77, 0, 0, 0, 9]))),
            Err(DaemonError::Bridge(BridgeRefusal::Untrusted { .. }))
        ));
        assert!(matches!(
            judge(
                std::slice::from_ref(&home),
                "10.77.0.1".to_owned(),
                vec![read_network(&[], bridge)]
            ),
            Err(DaemonError::Offline(_))
        ));
    }

    /// The gateway of a trusted network left unresolved by an outage is
    /// asked for once, and the dial waits for its answer rather than
    /// fail the try; one that doesn't answer in time leaves the network
    /// unresolved. Another network's is judged as it reads, at once.
    #[test]
    fn an_unresolved_gateway_is_waited_for() {
        let bridge: IpAddr = "10.77.0.1".parse().expect("an address");
        let dark = || read_network(&[interface(Some(OWN), Some([0; 6]))], bridge);
        let lit = || read_network(&[interface(Some(OWN), Some(HOME_GATEWAY))], bridge);
        let home = LocalNetwork::parse("10.77.0.0/24 via 02:77:00:00:00:01").expect("a network");
        let ask = [SocketAddr::new(bridge, 9)];
        // The read that sees the gateway answer, of the polls allowed,
        // on a network trusted as `home`, or not at all.
        for (answered_on, polls, trusted, settled, asked_for) in [
            (3, 5, Some(&home), lit(), &ask[..]),
            (3, 1, Some(&home), dark(), &ask[..]),
            (3, 5, None, dark(), &[][..]),
        ] {
            let mut reads = 0;
            let mut asked = Vec::new();
            let readings = settle(
                || {
                    reads += 1;
                    vec![if reads >= answered_on { lit() } else { dark() }]
                },
                trusted.map_or_default(std::slice::from_ref),
                |gateway| asked.push(gateway),
                polls,
            );
            assert_eq!(readings, vec![settled]);
            assert_eq!(asked, asked_for);
        }
    }

    /// A LAN whose gateway never answers, or that has none, as a lab's
    /// switch, is its subnet alone, which the user may trust; so is a
    /// tunnel's, whose gateway has no hardware address.
    #[test]
    fn a_lan_without_a_gateway_is_its_subnet() {
        let bridge: IpAddr = "10.77.0.1".parse().expect("an address");
        let subnet = LocalNetwork::parse("10.77.0.0/24").expect("a network");
        for interface in [
            interface(Some(OWN), Some([0; 6])),
            interface(Some(OWN), None),
            interface(None, Some([0; 6])),
        ] {
            let readings = || vec![read_network(std::slice::from_ref(&interface), bridge)];
            let Err(DaemonError::Bridge(BridgeRefusal::Untrusted { network, .. })) =
                judge(&[], "10.77.0.1".to_owned(), readings())
            else {
                panic!("an untrusted network");
            };
            assert_eq!(network.as_ref(), Some(&subnet));
            assert!(judge(
                std::slice::from_ref(&subnet),
                "10.77.0.1".to_owned(),
                readings()
            )
            .is_ok());
        }
    }
}
