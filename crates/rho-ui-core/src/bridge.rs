//! Reaching a rho daemon on another machine over its WebSocket bridge, the
//! `rho daemon serve --http` there, beside reaching it over ssh. One text
//! frame carries each of rho-ui's messages, and each of the daemon's until
//! it agrees to compress, then binary frames its zstd stream (rho 3.11, as
//! [`crate::daemon::Reach::Bridge`] asks). Each upgrade sends the bridge's
//! token, which the OS keychain keeps ([`crate::keychain`]), as `Authorization:
//! Bearer`. The bridge starts the daemon when none runs.
//!
//! The token crosses the network as the WebSocket does, so whether a
//! `ws://` address may carry it depends on where it leads
//! ([`Network`]): loopback and Tailscale carry it as is, another private
//! network once the user said they trust it, and a public address only
//! over `wss://`. The addresses a name resolves to are checked before the
//! token is sent, and the connection goes to those very addresses.
//!
//! The connection has the heartbeat an ssh one has ([`crate::heartbeat`]):
//! a WebSocket ping goes out when nothing has moved for a while, and one
//! nothing comes over is stalled ([`crate::DaemonEvent::Stalled`]), so
//! connecting again opens a fresh one beside it.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

pub use rho_protocol::BridgeToken;
use rho_protocol::{BridgeUrl, Pairing, PairingError};
use url::Url;

/// A bridge's address as the user gave it: `ws://` or `wss://`, a host, a
/// port, and a path, `/ws` when none is given, as the bridge serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeAddress(Url);

/// The path the bridge serves its WebSocket at.
const ENDPOINT: &str = "/ws";

impl BridgeAddress {
    /// Reads `text`, such as `ws://100.101.102.103:8766`. One without a
    /// scheme is `ws://`.
    ///
    /// # Errors
    ///
    /// Says, in words for the user, why `text` isn't a bridge's address.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Enter the bridge's address.");
        }
        let with_scheme = if text.contains("://") {
            text.to_owned()
        } else {
            format!("ws://{text}")
        };
        let mut url = Url::parse(&with_scheme).map_err(|_| "That isn't an address.")?;
        if !matches!(url.scheme(), "ws" | "wss") {
            return Err("A bridge's address starts with ws:// or wss://.");
        }
        if url.host().is_none() {
            return Err("The address has no host.");
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("The token goes in its own field, not in the address.");
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err("A bridge's address has no ? or #.");
        }
        if url.path() == "/" {
            url.set_path(ENDPOINT);
        }
        Ok(Self(url))
    }

    /// Whether it is `wss://`, so TLS carries the token.
    pub fn is_secure(&self) -> bool {
        self.0.scheme() == "wss"
    }

    /// The host as the address names it: a name, or an IP address, an IPv6
    /// one without its brackets.
    pub fn host(&self) -> String {
        match self.0.host() {
            Some(url::Host::Domain(name)) => name.to_owned(),
            Some(url::Host::Ipv4(ip)) => ip.to_string(),
            Some(url::Host::Ipv6(ip)) => ip.to_string(),
            // `parse` refuses an address without one.
            None => String::new(),
        }
    }

    /// The host and port, as the address writes them: the port only where
    /// it isn't the scheme's, an IPv6 host in brackets.
    pub fn authority(&self) -> &str {
        self.0.authority()
    }

    /// The port: the one given, else the scheme's.
    pub fn port(&self) -> u16 {
        self.0
            .port_or_known_default()
            .unwrap_or(if self.is_secure() { 443 } else { 80 })
    }

    /// The whole address, as the settings file keeps it.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// rho's checked bridge URL, which holds to every rule [`BridgeAddress::parse`]
/// checks.
impl From<BridgeUrl> for BridgeAddress {
    fn from(url: BridgeUrl) -> Self {
        Self(Url::parse(url.as_str()).expect("rho's BridgeUrl is a URL"))
    }
}

impl fmt::Display for BridgeAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where an IP address leads, which says whether `ws://` may carry a token
/// there: rho-ui's rule for the bridge's cleartext.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// This machine.
    Loopback,
    /// A Tailscale address (100.64.0.0/10, `fd7a:115c:a1e0::/48`), which
    /// `WireGuard` encrypts end to end.
    Tailscale,
    /// Another private or link-local network, as a home or office LAN,
    /// whose other machines could read the token.
    Private,
    /// The internet.
    Public,
}

impl Network {
    /// Where `ip` leads.
    pub fn of(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(ip) => Self::of_v4(ip),
            IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
                Some(ip) => Self::of_v4(ip),
                None => Self::of_v6(ip),
            },
        }
    }

    fn of_v4(ip: Ipv4Addr) -> Self {
        let [a, b, ..] = ip.octets();
        if ip.is_loopback() {
            Self::Loopback
        } else if a == 100 && (64..128).contains(&b) {
            Self::Tailscale
        } else if ip.is_private() || ip.is_link_local() {
            Self::Private
        } else {
            Self::Public
        }
    }

    fn of_v6(ip: Ipv6Addr) -> Self {
        let segments = ip.segments();
        if ip.is_loopback() {
            Self::Loopback
        } else if segments[..3] == [0xfd7a, 0x115c, 0xa1e0] {
            Self::Tailscale
        } else if segments[0] & 0xfe00 == 0xfc00 || segments[0] & 0xffc0 == 0xfe80 {
            // Unique local (fc00::/7) and link-local (fe80::/10).
            Self::Private
        } else {
            Self::Public
        }
    }
}

/// What the user pasted to reach a bridge: the pairing string `rho daemon
/// bridge setup` prints, or a token alone, from `rho daemon token rotate`,
/// for a bridge run by hand. Read by rho's own [`Pairing`] and
/// [`BridgeToken`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgePaste {
    /// A pairing string: everything needed to add the machine.
    Pairing {
        /// The bridge's address.
        address: BridgeAddress,
        /// The bridge's token.
        token: BridgeToken,
        /// The machine's name, as it calls itself, without control
        /// characters; empty when it gave none.
        name: String,
    },
    /// A token alone, which needs the bridge's address beside it.
    Token(BridgeToken),
}

impl BridgePaste {
    /// Reads `text`, as pasted.
    ///
    /// # Errors
    ///
    /// Why `text` reaches no bridge, in words for the user.
    pub fn read(text: &str) -> Result<Self, PasteProblem> {
        match text.parse::<Pairing>() {
            Ok(pairing) => Ok(Self::Pairing {
                address: pairing.url.into(),
                token: pairing.token,
                name: pairing
                    .name
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
                    .trim()
                    .to_owned(),
            }),
            Err(PairingError::NotPairing) => text
                .parse::<BridgeToken>()
                .map(Self::Token)
                .map_err(|_| PasteProblem::NotPairing),
            Err(PairingError::Newer { .. }) => Err(PasteProblem::Newer),
            Err(_) => Err(PasteProblem::Damaged),
        }
    }

    /// The token it carries.
    pub fn token(&self) -> &BridgeToken {
        match self {
            Self::Pairing { token, .. } | Self::Token(token) => token,
        }
    }
}

/// Why pasted text reaches no bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasteProblem {
    /// Neither a pairing string nor a token.
    #[error("That isn't a pairing string.")]
    NotPairing,
    /// A newer rho wrote it, in a shape this rho-ui can't read.
    #[error("This pairing string needs a newer rho-ui.")]
    Newer,
    /// Only part of it was copied, or it was changed.
    #[error("This pairing string is damaged. Copy all of it.")]
    Damaged,
}

/// A local network, as rho-ui tells one from another when the user trusts
/// it to carry a bridge's token over `ws://`: the subnet of this machine's
/// interface that reaches the bridge, and the hardware address of that
/// network's gateway, so a café that numbers its network as home does
/// isn't taken for home. Written as `192.168.1.0/24 via 3c:84:6a:01:02:03`,
/// or the subnet alone on a network without a gateway.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocalNetwork {
    subnet: String,
    gateway: Option<String>,
}

impl LocalNetwork {
    /// Reads one as [`fmt::Display`] writes it.
    pub fn parse(text: &str) -> Option<Self> {
        let (subnet, gateway) = match text.trim().split_once(" via ") {
            Some((subnet, gateway)) => (subnet, Some(gateway.trim().to_owned())),
            None => (text.trim(), None),
        };
        let (ip, prefix) = subnet.split_once('/')?;
        ip.parse::<IpAddr>().ok()?;
        prefix.parse::<u8>().ok()?;
        Some(Self {
            subnet: subnet.to_owned(),
            gateway,
        })
    }
}

impl fmt::Display for LocalNetwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.gateway {
            Some(gateway) => write!(f, "{} via {gateway}", self.subnet),
            None => f.write_str(&self.subnet),
        }
    }
}

/// Why rho-ui didn't connect to a bridge, or the bridge refused it: each is
/// something the user fixes in a field of their own.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BridgeRefusal {
    /// The bridge answered 401: it doesn't know the token, or it was
    /// revoked.
    #[error("the bridge refused the token")]
    Token,
    /// The bridge answered 403 for the address's host name, which it
    /// wasn't told to allow (`--allow-host`).
    #[error("the bridge refused the name {name}")]
    Host {
        /// The name the address uses.
        name: String,
    },
    /// `ws://` would carry the token over a private network that isn't
    /// loopback or Tailscale, which the user hasn't said they trust.
    #[error("ws:// to {host} is unencrypted on this network")]
    Untrusted {
        /// The address's host.
        host: String,
        /// The network it is reached on now, which the user may trust.
        /// Always there: a network rho-ui can't tell is no refusal, but
        /// the settings page still reads an `Option`.
        network: Option<LocalNetwork>,
    },
    /// `ws://` would carry the token over the internet.
    #[error("{host} is a public address: it needs wss://")]
    Cleartext {
        /// The address's host.
        host: String,
    },
    /// The keychain keeps no token for the machine.
    #[error("no token in the keychain")]
    NoToken,
    /// The keychain couldn't be read.
    #[error(transparent)]
    Keychain(#[from] crate::keychain::KeychainError),
}

#[cfg(not(target_family = "wasm"))]
pub use self::native::BridgeTarget;
#[cfg(not(target_family = "wasm"))]
pub(crate) use self::native::{connect, open, Wire};

#[cfg(not(target_family = "wasm"))]
mod native {
    use std::{
        net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
        path::PathBuf,
        sync::{Arc, OnceLock},
        time::Duration,
    };

    use futures::{SinkExt as _, StreamExt as _};
    use rho_protocol::{
        frame_channel, Client, ClientEnvironment, ClientHello, DaemonFeature, FrameStream,
        HelloResponse, Notifications,
    };
    #[cfg(feature = "test-support")]
    use rustls::pki_types::CertificateDer;
    use rustls_platform_verifier::BuilderVerifierExt as _;
    use tokio::{
        io::{AsyncRead, AsyncWrite},
        net::TcpStream,
        sync::{mpsc, watch},
    };
    use tokio_tungstenite::{
        tungstenite::{
            client::IntoClientRequest as _,
            http::{header::AUTHORIZATION, HeaderValue, StatusCode},
            Bytes, Error as WsError, Message,
        },
        Connector, WebSocketStream,
    };

    use super::{BridgeAddress, BridgeRefusal, LocalNetwork, Network};
    use crate::{
        daemon::{handshake, DaemonError, Machine, Reach},
        exec,
        heartbeat::{self, Beating, Heartbeat, Monitored, Pulse},
        keychain::Keychain,
    };

    /// How long reaching the bridge may take: the TCP connection, TLS, and
    /// the WebSocket upgrade, which starts the daemon there if none runs.
    /// ssh's for its connection and key exchange (`ssh/connection.rs`),
    /// which covers more round trips than these.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

    /// A daemon reached over its machine's WebSocket bridge.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BridgeTarget {
        address: BridgeAddress,
        /// What the keychain keeps the token as.
        account: String,
        keychain: Keychain,
        /// The private networks the user trusts `ws://` to cross.
        trusted: Vec<LocalNetwork>,
        /// Certificate authorities `wss://` trusts beside the system's.
        #[cfg(feature = "test-support")]
        roots: Vec<CertificateDer<'static>>,
        heartbeat: Heartbeat,
    }

    impl BridgeTarget {
        /// The bridge at `address`, whose token `keychain` keeps as
        /// `account`.
        pub fn new(address: BridgeAddress, account: impl Into<String>, keychain: Keychain) -> Self {
            Self {
                address,
                account: account.into(),
                keychain,
                trusted: Vec::new(),
                #[cfg(feature = "test-support")]
                roots: Vec::new(),
                heartbeat: Heartbeat::DEFAULT,
            }
        }

        /// One whose `ws://` may carry the token over `trusted`, private
        /// networks that aren't loopback or Tailscale, which the user
        /// trusts ([`BridgeRefusal::Untrusted`]).
        #[must_use]
        pub fn trusting(mut self, trusted: Vec<LocalNetwork>) -> Self {
            self.trusted = trusted;
            self
        }

        /// As [`Self::new`], with a heartbeat that calls a connection
        /// stalled after `stall_after` with nothing: for tests.
        #[cfg(feature = "test-support")]
        #[must_use]
        pub fn with_stall_after(mut self, stall_after: Duration) -> Self {
            self.heartbeat = Heartbeat {
                probe_after: stall_after / 2,
                stall_after,
            };
            self
        }

        /// One whose `wss://` also trusts the certificate authority `der`
        /// (DER), beside the system's: for tests, whose bridge a test CA
        /// signs for.
        #[cfg(feature = "test-support")]
        #[must_use]
        pub fn trusting_root(mut self, der: Vec<u8>) -> Self {
            self.roots.push(CertificateDer::from(der));
            self
        }

        /// Where the bridge listens.
        pub fn address(&self) -> &BridgeAddress {
            &self.address
        }
    }

    /// The network connection under a bridge's daemon connection: whether
    /// it stalled, and a switch that cuts it.
    #[derive(Debug)]
    pub(crate) struct Wire {
        pulse: Arc<Pulse>,
        /// Asks the writer for a WebSocket ping; closed once it ends.
        pings: mpsc::UnboundedSender<()>,
        /// Whether the bridge's side has ended, as when its daemon restarts.
        ended: watch::Receiver<bool>,
    }

    impl Wire {
        /// How long nothing had moved when it stalled, now and as it
        /// changes; `None` while it flows.
        pub(crate) fn stalls(&self) -> watch::Receiver<Option<Duration>> {
            self.pulse.watch()
        }

        /// Resolves once the bridge's side has ended: it closed the
        /// WebSocket, or the connection failed.
        pub(crate) async fn ended(&self) {
            let _ = self.ended.clone().wait_for(|ended| *ended).await;
        }

        /// Cuts it at once, as one a fresh connection replaced: requests
        /// waiting on it fail, and its events end.
        pub(crate) fn close(&self) {
            self.pulse.cut();
        }
    }

    impl Beating for Wire {
        fn pulse(&self) -> &Pulse {
            &self.pulse
        }

        fn is_closed(&self) -> bool {
            self.pings.is_closed()
        }

        /// The daemon's connection holds it while it is in use.
        fn is_in_use(&self) -> bool {
            true
        }

        /// A ping, whose pong is read off the stream.
        async fn probe(self: Arc<Self>) {
            let _ = self.pings.send(());
        }
    }

    /// Connects to the daemon behind `target`'s bridge and completes rho's
    /// handshake as `hello`. Runs on the I/O runtime.
    ///
    /// # Errors
    ///
    /// [`DaemonError::Bridge`] for what the user fixes in the machine's
    /// settings; [`DaemonError::Offline`] when the network failed, so
    /// trying again may get through; else why, for people.
    pub(crate) async fn connect(
        target: &BridgeTarget,
        hello: ClientHello,
    ) -> Result<(Client, Notifications, HelloResponse, Machine), DaemonError> {
        let (stream, wire) = open(target).await?;
        let (client, notifications, hello) = handshake(
            stream,
            hello,
            &format!("behind the bridge at {}", target.address),
            Reach::Bridge,
        )
        .await?;
        let machine = machine(&client, wire).await?;
        Ok((client, notifications, hello, machine))
    }

    /// Opens a WebSocket to `target`'s bridge, for rho's client to read
    /// and write, with the heartbeat watching it. Runs on the I/O runtime.
    ///
    /// # Errors
    ///
    /// As [`connect`].
    pub(crate) async fn open(
        target: &BridgeTarget,
    ) -> Result<(FrameStream, Arc<Wire>), DaemonError> {
        let address = &target.address;
        let token = read_token(target).await?;
        let addrs = resolve(address).await?;
        check_network(target, addrs.clone()).await?;
        let pulse = Arc::new(Pulse::new());
        let socket = tokio::time::timeout(
            CONNECT_TIMEOUT,
            upgrade(target, &addrs, &token, Arc::clone(&pulse)),
        )
        .await
        .map_err(|_| {
            DaemonError::Offline(format!(
                "the bridge at {address} didn't answer within {} s",
                CONNECT_TIMEOUT.as_secs()
            ))
        })??;
        let (stream, wire) = relay(socket, pulse);
        let wire = Arc::new(wire);
        heartbeat::beat(&wire, target.heartbeat);
        Ok((stream, wire))
    }

    /// The token, from the keychain, off the I/O runtime's worker.
    async fn read_token(target: &BridgeTarget) -> Result<String, DaemonError> {
        let (keychain, account) = (target.keychain.clone(), target.account.clone());
        let read = tokio::task::spawn_blocking(move || keychain.get(&account))
            .await
            .map_err(|error| DaemonError::Unreachable(format!("the keychain failed: {error}")))?;
        match read {
            Ok(Some(token)) => Ok(token),
            Ok(None) => Err(DaemonError::Bridge(BridgeRefusal::NoToken)),
            Err(error) => Err(DaemonError::Bridge(error.into())),
        }
    }

    /// The addresses `address`'s host resolves to.
    async fn resolve(address: &BridgeAddress) -> Result<Vec<SocketAddr>, DaemonError> {
        let host = address.host();
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), address.port()))
            .await
            // As ssh's connect does: with the network down, no name
            // resolves, and trying again gets through once it is back.
            .map_err(|error| DaemonError::Offline(format!("couldn't find {host}: {error}")))?
            .collect();
        if addrs.is_empty() {
            return Err(DaemonError::Offline(format!("{host} has no address")));
        }
        Ok(addrs)
    }

    /// Whether `ws://` may carry the token to every one of `addrs`: none
    /// public, and each private one on a network the user trusts, as this
    /// machine is connected now.
    ///
    /// # Errors
    ///
    /// [`BridgeRefusal::Cleartext`] or [`BridgeRefusal::Untrusted`]; or
    /// [`DaemonError::Offline`] while this machine can't tell which network
    /// it is on, as during an outage, which a redial asks again.
    async fn check_network(
        target: &BridgeTarget,
        addrs: Vec<SocketAddr>,
    ) -> Result<(), DaemonError> {
        if target.address.is_secure() {
            return Ok(());
        }
        let host = target.address.host();
        let networks = addrs.iter().map(|addr| Network::of(addr.ip()));
        if networks.clone().any(|network| network == Network::Public) {
            return Err(DaemonError::Bridge(BridgeRefusal::Cleartext { host }));
        }
        let private: Vec<IpAddr> = addrs
            .iter()
            .map(SocketAddr::ip)
            .filter(|ip| Network::of(*ip) == Network::Private)
            .collect();
        if private.is_empty() {
            return Ok(());
        }
        // Reads this machine's interfaces and routes, and may send.
        let trusted = target.trusted.clone();
        let readings = tokio::task::spawn_blocking(move || read_networks(&private, &trusted))
            .await
            .map_err(|error| {
                DaemonError::Unreachable(format!("couldn't read this machine's networks: {error}"))
            })?;
        judge(&target.trusted, host, readings)
    }

    /// How long the gateway of a trusted network is waited for while its
    /// hardware address isn't resolved, as after an outage, once asked:
    /// past Linux's second ARP request, a second after the first
    /// (`retrans_time_ms`; other OSes unmeasured). The try would fail
    /// otherwise, and rho-ui's redial try again a second after it began
    /// (its `REDIAL_WAIT`), so waiting costs a redial little, and its
    /// dial goes as soon as the gateway answers.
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
    enum Reading {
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
    fn judge(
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

    /// A WebSocket's stream, TLS or not, over a TCP stream whose traffic
    /// the heartbeat counts.
    type Socket = WebSocketStream<tokio_tungstenite::MaybeTlsStream<Monitored<TcpStream>>>;

    /// Opens TCP to one of `addrs`, then TLS for `wss://`, and upgrades to
    /// a WebSocket at `target`'s address, with `token`.
    async fn upgrade(
        target: &BridgeTarget,
        addrs: &[SocketAddr],
        token: &str,
        pulse: Arc<Pulse>,
    ) -> Result<Socket, DaemonError> {
        let address = &target.address;
        let stream = heartbeat::dial(addrs, pulse).await.map_err(|error| {
            DaemonError::Offline(format!("couldn't reach the bridge at {address}: {error}"))
        })?;
        let mut request = address
            .as_str()
            .into_client_request()
            .map_err(|error| DaemonError::Unreachable(format!("{address}: {error}")))?;
        let bearer = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| DaemonError::Bridge(BridgeRefusal::Token))?;
        request.headers_mut().insert(AUTHORIZATION, bearer);
        let connector = address.is_secure().then(|| tls(target)).transpose()?;
        match tokio_tungstenite::client_async_tls_with_config(request, stream, None, connector)
            .await
        {
            Ok((socket, _)) => Ok(socket),
            Err(error) => Err(refusal(address, error)),
        }
    }

    /// TLS for `target`'s `wss://`, whose certificate the OS checks as it
    /// checks its own connections' (`rustls-platform-verifier`, as rho's
    /// web client does): Security.framework on macOS and iOS, the system's
    /// trust store elsewhere. One configuration serves the process: where
    /// the trust store is files, as on Linux, making it reads them, which
    /// blocks.
    #[cfg_attr(
        not(feature = "test-support"),
        expect(unused_variables, reason = "only a test's target adds roots")
    )]
    fn tls(target: &BridgeTarget) -> Result<Connector, DaemonError> {
        static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
        #[cfg(feature = "test-support")]
        if !target.roots.is_empty() {
            return tls_trusting(&target.roots);
        }
        if let Some(config) = CONFIG.get() {
            return Ok(Connector::Rustls(Arc::clone(config)));
        }
        let config = tls_builder()?
            .with_platform_verifier()
            .map_err(tls_failed)?
            .with_no_client_auth();
        let config = CONFIG.get_or_init(|| Arc::new(config));
        Ok(Connector::Rustls(Arc::clone(config)))
    }

    /// As [`tls`], trusting `roots` too: a test's CA.
    #[cfg(feature = "test-support")]
    fn tls_trusting(roots: &[CertificateDer<'static>]) -> Result<Connector, DaemonError> {
        let builder = tls_builder()?;
        let provider = Arc::clone(builder.crypto_provider());
        let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots(
            roots.iter().cloned(),
            provider,
        )
        .map_err(tls_failed)?;
        let config = builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        Ok(Connector::Rustls(Arc::new(config)))
    }

    /// A TLS client configuration on ring, russh's crypto backend too,
    /// with its safe default versions, waiting for its verifier.
    fn tls_builder(
    ) -> Result<rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier>, DaemonError>
    {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(tls_failed)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "map_err passes the error by value"
    )]
    fn tls_failed(error: rustls::Error) -> DaemonError {
        DaemonError::Unreachable(format!("TLS: {error}"))
    }

    /// Why the upgrade at `address` failed, as `error` says.
    fn refusal(address: &BridgeAddress, error: WsError) -> DaemonError {
        match error {
            WsError::Http(response) => {
                let body = response
                    .body()
                    .as_deref()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                match response.status() {
                    StatusCode::UNAUTHORIZED => DaemonError::Bridge(BridgeRefusal::Token),
                    StatusCode::FORBIDDEN if body.contains("Host") => {
                        DaemonError::Bridge(BridgeRefusal::Host {
                            name: address.host(),
                        })
                    }
                    status => DaemonError::Unreachable(format!(
                        "the bridge at {address} answered {status}: {}",
                        body.trim()
                    )),
                }
            }
            WsError::Io(error) => DaemonError::Offline(format!(
                "the connection to the bridge at {address} failed: {error}"
            )),
            other => DaemonError::Unreachable(format!(
                "couldn't open a WebSocket to the bridge at {address}: {other}"
            )),
        }
    }

    /// Carries the daemon's messages between `socket` and the stream rho's
    /// client reads and writes, and sends a ping when the heartbeat asks.
    /// Ends when either side does. The client's go one text frame each;
    /// the daemon's come so until it agrees to compress, then as its zstd
    /// stream in binary frames (rho 3.11).
    fn relay<S>(socket: WebSocketStream<S>, pulse: Arc<Pulse>) -> (FrameStream, Wire)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (stream, incoming, mut outgoing) = frame_channel();
        let (pings, mut ping_asks) = mpsc::unbounded_channel::<()>();
        let (mut sink, mut source) = socket.split();
        let (end, ended) = watch::channel(false);
        exec::spawn_io(async move {
            while let Some(message) = source.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        if incoming.send(text.as_str()).is_err() {
                            break;
                        }
                    }
                    Ok(Message::Binary(payload)) => {
                        if incoming.send_binary(payload).is_err() {
                            break;
                        }
                    }
                    // Pings are answered by tungstenite, and pongs counted
                    // by the heartbeat as they were read.
                    Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
                    Ok(Message::Close(_)) | Err(_) => break,
                }
            }
            // Dropping `incoming` ends the client's reads.
            end.send_replace(true);
        });
        exec::spawn_io(async move {
            let mut asking = true;
            loop {
                let message = tokio::select! {
                    frame = outgoing.recv() => match frame {
                        Some(frame) => Message::text(frame),
                        None => break,
                    },
                    ask = ping_asks.recv(), if asking => {
                        if ask.is_none() {
                            asking = false;
                            continue;
                        }
                        Message::Ping(Bytes::new())
                    }
                };
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        (
            stream,
            Wire {
                pulse,
                pings,
                ended,
            },
        )
    }

    /// The machine behind the bridge, as its daemon says, with `wire`: its
    /// home and login environment, from the hello's answer (rho 3.12) or
    /// else `rho/host/info` (rho 3.11). An earlier daemon says neither, and
    /// its sessions get the environment the bridge's own process has.
    async fn machine(client: &Client, wire: Arc<Wire>) -> Result<Machine, DaemonError> {
        let (environment, home) = if client.daemon_features().contains(&DaemonFeature::Host) {
            let info = crate::host::machine_info(client).await?;
            (
                info.login_environment,
                Some(PathBuf::from(info.home.as_str())),
            )
        } else {
            (ClientEnvironment::default(), None)
        };
        Ok(Machine {
            environment,
            home,
            link: None,
            wire: Some(wire),
        })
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
            let home =
                LocalNetwork::parse("10.77.0.0/24 via 02:77:00:00:00:01").expect("a network");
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
            let home =
                LocalNetwork::parse("10.77.0.0/24 via 02:77:00:00:00:01").expect("a network");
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
                    trusted.map(std::slice::from_ref).unwrap_or_default(),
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

        /// `ws://` to a LAN address is refused until the user trusts the
        /// network this machine reaches it on, and then goes through on that
        /// network alone.
        #[test]
        fn trust_in_a_lan_holds_on_the_network_it_was_given_on() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime");
            let address = BridgeAddress::parse("ws://192.168.0.1:9").expect("an address");
            let addrs = vec!["192.168.0.1:9".parse().expect("an address")];
            let target = BridgeTarget::new(address, "account", Keychain::memory());
            let checked = |target: BridgeTarget| {
                runtime.block_on(async { check_network(&target, addrs.clone()).await })
            };
            let network = match checked(target.clone()) {
                Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
                    host,
                    network: Some(network),
                })) if host == "192.168.0.1" => network,
                // A machine with no network, or whose gateway doesn't
                // answer, can't say which this is.
                Err(DaemonError::Offline(_)) => return,
                other => panic!("an untrusted network, not {other:?}"),
            };
            assert!(checked(target.clone().trusting(vec![network.clone()])).is_ok());
            let elsewhere =
                LocalNetwork::parse("192.168.0.0/24 via 02:00:00:00:00:01").expect("a network");
            assert_ne!(network, elsewhere);
            assert!(
                checked(target.trusting(vec![elsewhere])).is_err(),
                "trust in another network with the same numbers"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_reads_as_the_bridge_serves_it() {
        let address = BridgeAddress::parse("100.101.102.103:8766").expect("an address");
        assert_eq!(address.as_str(), "ws://100.101.102.103:8766/ws");
        assert_eq!(
            (address.host().as_str(), address.port()),
            ("100.101.102.103", 8766)
        );
        assert!(!address.is_secure());
        let secure = BridgeAddress::parse("wss://devbox.example.com/rho/ws").expect("an address");
        assert_eq!((secure.port(), secure.is_secure()), (443, true));
        assert_eq!(secure.as_str(), "wss://devbox.example.com/rho/ws");
        assert_eq!(
            BridgeAddress::parse("ws://[fd7a:115c:a1e0::1]:8766").map(|a| a.host()),
            Ok("fd7a:115c:a1e0::1".to_owned()),
            "an IPv6 host without its brackets, for the resolver"
        );
        for bad in [
            "",
            "http://devbox:8766",
            "ws://me:secret@devbox:8766",
            "ws://devbox/ws?x=1",
        ] {
            assert!(BridgeAddress::parse(bad).is_err(), "{bad}");
        }
    }

    /// What each paste reads as: rho's pairing string, a token alone, or
    /// why it is neither, said so the user can fix it.
    #[test]
    fn a_paste_reads_as_a_pairing_string_or_a_token_alone() {
        let token = format!("rho_daemon_{}", "0a".repeat(32));
        let pairing = |url: &str, name: &str| {
            Pairing::new(
                url.parse().expect("a bridge's address"),
                token.parse().expect("a bridge's token"),
                name,
            )
            .to_string()
        };
        let paired = pairing("ws://100.101.102.103:8766", "dev\u{1b}[31mbox\n");
        let Ok(BridgePaste::Pairing {
            address,
            token: read,
            name,
        }) = BridgePaste::read(&paired)
        else {
            panic!("a pairing string");
        };
        assert_eq!(address.as_str(), "ws://100.101.102.103:8766/ws");
        assert_eq!(read.secret(), token);
        assert_eq!(name, "dev[31mbox", "without control characters");
        assert_eq!(address.authority(), "100.101.102.103:8766");

        assert!(
            matches!(BridgePaste::read(&format!(" {token}\n")), Ok(BridgePaste::Token(t)) if t.secret() == token)
        );
        let problem = |text: &str| BridgePaste::read(text).err();
        assert_eq!(
            problem(&paired[..paired.len() - 12]),
            Some(PasteProblem::Damaged),
            "cut short"
        );
        assert_eq!(
            problem(&paired.replacen("rho_pair_1_", "rho_pair_2_", 1)),
            Some(PasteProblem::Newer)
        );
        for other in ["ws://100.101.102.103:8766", "rho_daemon_short", "hello"] {
            assert_eq!(problem(other), Some(PasteProblem::NotPairing), "{other}");
        }
    }

    #[test]
    fn a_local_network_reads_back_as_written() {
        for text in ["192.168.1.0/24 via 3c:84:6a:01:02:03", "fd00::/64"] {
            let network = LocalNetwork::parse(text).expect("a network");
            assert_eq!(network.to_string(), text);
        }
        assert_eq!(LocalNetwork::parse("home"), None);
    }

    #[test]
    fn only_loopback_and_tailscale_are_free_networks() {
        let network = |ip: &str| Network::of(ip.parse().expect("an IP address"));
        assert_eq!(network("127.0.0.1"), Network::Loopback);
        assert_eq!(network("::1"), Network::Loopback);
        assert_eq!(network("100.64.0.1"), Network::Tailscale);
        assert_eq!(network("100.127.255.254"), Network::Tailscale);
        assert_eq!(network("fd7a:115c:a1e0::1"), Network::Tailscale);
        assert_eq!(network("100.128.0.1"), Network::Public, "past 100.64/10");
        assert_eq!(network("192.168.1.20"), Network::Private);
        assert_eq!(network("10.0.0.2"), Network::Private);
        assert_eq!(network("172.16.0.1"), Network::Private);
        assert_eq!(network("169.254.1.1"), Network::Private);
        assert_eq!(network("fd00::1"), Network::Private);
        assert_eq!(
            network("::ffff:192.168.1.20"),
            Network::Private,
            "IPv4-mapped"
        );
        assert_eq!(network("8.8.8.8"), Network::Public);
        assert_eq!(network("2001:4860::1"), Network::Public);
    }
}
