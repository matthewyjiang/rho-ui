//! Reaching a rho daemon on another machine over its WebSocket bridge, the
//! `rho daemon serve --http` there, beside reaching it over ssh. One text
//! frame carries each of rho-ui's messages, and each of the daemon's until
//! it agrees to compress, then binary frames its zstd stream (rho 3.11, as
//! `Reach::Bridge` asks). Each upgrade sends the bridge's
//! token as `Authorization: Bearer`: the one the OS keychain keeps
//! ([`crate::keychain`]), or the one the app hands in
//! (`BridgeTarget::with_token`), as the iOS app does from its own
//! Keychain. The bridge starts the daemon when none runs.
//!
//! The token crosses the network as the WebSocket does, so whether a
//! `ws://` address may carry it depends on where it leads
//! ([`Network`]): loopback and Tailscale carry it as is, another private
//! network once the user said they trust it (with the `lan-trust` feature,
//! `bridge/lan.rs`; never without it), and a public address only over
//! `wss://`. The addresses a name resolves to are checked before the
//! token is sent, and the connection goes to those very addresses.
//!
//! The connection has the heartbeat an ssh one has (`heartbeat.rs`):
//! a WebSocket ping goes out when nothing has moved for a while, and one
//! nothing comes over is stalled ([`crate::DaemonEvent::Stalled`]), so
//! connecting again opens a fresh one beside it.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use rho_protocol::{AnyPairing, BridgeUrl, PairingError};
pub use rho_protocol::{BridgeToken, PairingCode};
use serde::{Deserialize, Serialize};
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
        Self::parse(url.as_str()).expect("rho's BridgeUrl is a bridge's address")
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

/// What the user pasted to reach a bridge: a pairing string, or a token
/// alone, from `rho daemon token rotate`, for a bridge run by hand. Read by
/// rho's own [`AnyPairing`] and [`BridgeToken`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgePaste {
    /// A version-1 pairing string, as `rho daemon bridge setup` prints:
    /// everything needed to add the machine.
    Pairing {
        /// The bridge's address.
        address: BridgeAddress,
        /// The bridge's token.
        token: BridgeToken,
        /// The machine's name, as it calls itself, without control
        /// characters; empty when it gave none.
        name: String,
    },
    /// A version-2 pairing string (rho 3.12), which a client already
    /// paired minted: a one-time code this device redeems on the bridge
    /// for a token of its own (`redeem`).
    Code {
        /// The bridge's address.
        address: BridgeAddress,
        /// The one-time code.
        code: PairingCode,
        /// The machine's name, as [`Self::Pairing`]'s.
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
        Self::parse(text, text.parse())
    }

    /// Reads a device credential without mistaking a machine link for one.
    ///
    /// # Errors
    ///
    /// Why the paste can't pair this device.
    pub fn read_device(text: &str) -> Result<Self, String> {
        let parsed = text.parse();
        if let Ok(AnyPairing::Code(code)) = &parsed {
            if matches!(code.intent, rho_protocol::PairingIntent::Link { .. }) {
                return Err(
                    "This code links machines. Run `rho machines pair` for a pairing code."
                        .to_owned(),
                );
            }
        }
        Self::parse(text, parsed).map_err(|problem| problem.to_string())
    }

    fn parse(text: &str, parsed: Result<AnyPairing, PairingError>) -> Result<Self, PasteProblem> {
        match parsed {
            Ok(AnyPairing::Token(pairing)) => Ok(Self::Pairing {
                address: pairing.url.into(),
                token: pairing.token,
                name: shown_name(&pairing.name),
            }),
            Ok(AnyPairing::Code(pairing)) => Ok(Self::Code {
                address: pairing.url.into(),
                code: pairing.code,
                name: shown_name(&pairing.name),
            }),
            Err(PairingError::NotPairing) => text
                .parse::<BridgeToken>()
                .map(Self::Token)
                .map_err(|_| PasteProblem::NotPairing),
            // The second: a version rho-protocol reads, and rho-ui doesn't yet.
            Err(PairingError::Newer { .. }) | Ok(_) => Err(PasteProblem::Newer),
            Err(_) => Err(PasteProblem::Damaged),
        }
    }

    /// The bridge's address, where a pairing string carries one.
    pub fn address(&self) -> Option<&BridgeAddress> {
        match self {
            Self::Pairing { address, .. } | Self::Code { address, .. } => Some(address),
            Self::Token(_) => None,
        }
    }
}

/// A machine's name from a pairing string, which is pasted, or from
/// another machine, so untrusted: without control characters.
pub(crate) fn shown_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Why pasted text reaches no bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasteProblem {
    /// Neither a pairing string nor a token.
    #[error("That isn't a pairing string.")]
    NotPairing,
    /// A newer rho wrote it, in a shape this rho-ui can't read.
    #[error("This pairing string needs a newer Rho UI.")]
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
/// the user's to fix, in the machine's settings or, for a certificate, on
/// the bridge or in the OS's trust settings; trying again as it is won't
/// help.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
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
        /// None without the `lan-trust` feature, where no private network
        /// can be trusted, so the address needs `wss://`.
        network: Option<LocalNetwork>,
    },
    /// `ws://` would carry the token over the internet.
    #[error("{host} is a public address: it needs wss://")]
    Cleartext {
        /// The address's host.
        host: String,
    },
    /// The OS refused the certificate `wss://` met, as it checks a
    /// browser's.
    #[error("{host}'s certificate {problem}")]
    Certificate {
        /// The address's host.
        host: String,
        /// What is wrong with it.
        problem: CertificateProblem,
    },
    /// The keychain keeps no token for the machine. Never for a token
    /// the app hands in (`BridgeTarget::with_token`).
    #[error("no token in the keychain")]
    NoToken,
    /// The keychain couldn't be read.
    #[error(transparent)]
    Keychain(#[from] crate::keychain::KeychainError),
}

/// Why the OS refused a bridge's certificate
/// ([`BridgeRefusal::Certificate`]). Its `Display` ends a sentence about
/// the certificate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum CertificateProblem {
    /// No CA the OS trusts signed it, as with a self-signed one the user
    /// hasn't trusted.
    #[error("isn't signed by a CA this system trusts")]
    UnknownIssuer,
    /// It doesn't name the address's host.
    #[error("is for another name")]
    WrongName,
    /// Its validity ended.
    #[error("expired")]
    Expired,
    /// Its validity hasn't begun, or this machine's clock is behind.
    #[error("isn't valid yet")]
    NotYetValid,
    /// Its CA revoked it.
    #[error("was revoked")]
    Revoked,
    /// The bridge sent none.
    #[error("wasn't sent")]
    Missing,
    /// Another reason, in the OS's or the TLS library's words, as macOS
    /// gives a certificate it doesn't trust.
    #[error("was refused: {0}")]
    Other(String),
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use self::native::{connect, open, BridgeWire};
#[cfg(not(target_family = "wasm"))]
pub use self::native::{BridgeRoute, BridgeTarget};

#[cfg(not(target_family = "wasm"))]
mod end_key;
#[cfg(lan_trust)]
mod lan;
#[cfg(not(target_family = "wasm"))]
pub use self::end_key::{end_key, end_replaced_key};
#[cfg(not(target_family = "wasm"))]
mod redeem;
#[cfg(not(target_family = "wasm"))]
pub use self::redeem::{redeem, PairError};
#[cfg(not(target_family = "wasm"))]
mod native {
    use std::{
        future::Future,
        net::{IpAddr, SocketAddr},
        sync::{Arc, OnceLock},
        time::Duration,
    };

    use futures::{SinkExt as _, StreamExt as _};
    use rho_protocol::{
        frame_channel, Client, ClientHello, FrameStream, HelloResponse, Notifications,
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
            error::ProtocolError,
            http::{header::AUTHORIZATION, HeaderValue, StatusCode},
            Bytes, Error as WsError, Message,
        },
        Connector, WebSocketStream,
    };

    #[cfg(lan_trust)]
    use super::{lan, LocalNetwork};
    use super::{BridgeAddress, BridgeRefusal, BridgeToken, CertificateProblem, Network};
    use crate::{
        connection::CONNECT_TIMEOUT,
        daemon::{handshake, DaemonError, Machine, Reach, Wire, MACHINE_DEADLINE},
        exec,
        heartbeat::{self, Beating, Clock, Monitored, Pulse},
    };
    #[cfg(keychain)]
    use crate::{Keychain, MachineId, TokenAccount};

    /// Where a bridge is, and what may carry a secret there: which private
    /// networks `ws://` may cross, and for tests, which certificate
    /// authorities `wss://` trusts beside the system's. A connection's
    /// token goes so ([`BridgeTarget`]), and a one-time pairing code
    /// ([`super::redeem()`]).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BridgeRoute {
        address: BridgeAddress,
        /// The private networks the user trusts `ws://` to cross.
        #[cfg(lan_trust)]
        trusted: Vec<LocalNetwork>,
        /// Certificate authorities `wss://` trusts beside the system's.
        #[cfg(feature = "test-support")]
        roots: Vec<CertificateDer<'static>>,
    }

    impl BridgeRoute {
        /// The bridge at `address`, trusting no private network.
        pub fn new(address: BridgeAddress) -> Self {
            Self {
                address,
                #[cfg(lan_trust)]
                trusted: Vec::new(),
                #[cfg(feature = "test-support")]
                roots: Vec::new(),
            }
        }

        /// One whose `ws://` may cross `trusted`, private networks that
        /// aren't loopback or Tailscale, which the user trusts
        /// ([`BridgeRefusal::Untrusted`]).
        #[cfg(lan_trust)]
        #[must_use]
        pub fn trusting(mut self, trusted: Vec<LocalNetwork>) -> Self {
            self.trusted = trusted;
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

        /// Whether a secret may go there now, as each connection and redeem
        /// asks before it sends one. This sends nothing.
        ///
        /// # Errors
        ///
        /// [`DaemonError::Bridge`] if it may not; [`DaemonError::Offline`]
        /// if the network can't say.
        pub async fn check(&self) -> Result<(), DaemonError> {
            let route = self.clone();
            exec::on_io(async move {
                let addrs = resolve(&route.address).await?;
                check_network(&route, addrs).await
            })
            .await?
        }
    }

    impl From<BridgeAddress> for BridgeRoute {
        fn from(address: BridgeAddress) -> Self {
            Self::new(address)
        }
    }

    /// A daemon reached over its machine's WebSocket bridge.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BridgeTarget {
        route: BridgeRoute,
        token: Token,
        /// What its connections' heartbeats run on.
        clock: Clock,
    }

    /// Where a bridge's token comes from.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Token {
        /// The keychain keeps it, as `account`, and is read as each
        /// connection opens.
        #[cfg(keychain)]
        Kept {
            keychain: Keychain,
            account: TokenAccount,
        },
        /// The app keeps it, and handed it in.
        Given(BridgeToken),
    }

    impl BridgeTarget {
        /// The bridge of the machine `id`, which `route` leads to, with the
        /// token `keychain` keeps for it there.
        #[cfg(keychain)]
        pub fn new(route: impl Into<BridgeRoute>, id: &MachineId, keychain: Keychain) -> Self {
            let route = route.into();
            let account = id.token_account(&route.address);
            Self::taking(route, Token::Kept { keychain, account })
        }

        /// The bridge `route` leads to, which takes `token`: for an app
        /// that keeps the token itself, as the iOS app does in its
        /// Keychain.
        pub fn with_token(route: impl Into<BridgeRoute>, token: BridgeToken) -> Self {
            Self::taking(route.into(), Token::Given(token))
        }

        fn taking(route: BridgeRoute, token: Token) -> Self {
            Self {
                route,
                token,
                clock: Clock::Wall,
            }
        }

        /// The same target, whose connections' heartbeats run on `clock`:
        /// for tests, which say on it when one stalls.
        #[cfg(feature = "test-support")]
        #[must_use]
        pub fn with_heartbeat_clock(mut self, clock: crate::HeartbeatClock) -> Self {
            self.clock = Clock::Test(clock);
            self
        }

        /// Where the bridge listens.
        pub fn address(&self) -> &BridgeAddress {
            &self.route.address
        }

        /// Opens a connection to the daemon there and leaves its bytes to
        /// the caller, as `rho-ui serve` relays them to a page. The second
        /// resolves once the connection stalls, and has to be held as long
        /// as the first is used.
        ///
        /// # Errors
        ///
        /// Why it didn't open, as a [`crate::Daemon::connect`] says.
        pub async fn open_relay(
            &self,
        ) -> Result<
            (
                impl AsyncRead + AsyncWrite + Send + 'static,
                impl Future<Output = ()> + Send + 'static,
            ),
            DaemonError,
        > {
            let target = self.clone();
            let (stream, wire) = exec::on_io(async move { open(&target).await }).await??;
            let stalled = async move {
                let _ = wire.stalls().wait_for(Option::is_some).await;
            };
            Ok((stream, stalled))
        }
    }

    /// The network connection under a bridge's daemon connection: whether
    /// it stalled, and a switch that cuts it.
    #[derive(Debug)]
    pub(crate) struct BridgeWire {
        pulse: Arc<Pulse>,
        /// Asks the writer for a WebSocket ping; closed once it ends.
        pings: mpsc::UnboundedSender<()>,
    }

    impl BridgeWire {
        /// How long nothing had moved when it stalled, now and as it
        /// changes; `None` while it flows.
        pub(crate) fn stalls(&self) -> watch::Receiver<Option<Duration>> {
            self.pulse.watch()
        }

        /// Cuts it at once, as one a fresh connection replaced: requests
        /// waiting on it fail, and its events end.
        pub(crate) fn close(&self) {
            self.pulse.cut();
        }
    }

    impl Beating for BridgeWire {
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
        connect_within(target, hello, MACHINE_DEADLINE).await
    }

    /// As [`connect`], where the daemon must say which machine it runs on
    /// within `machine_limit` once the handshake is done.
    async fn connect_within(
        target: &BridgeTarget,
        hello: ClientHello,
        machine_limit: Duration,
    ) -> Result<(Client, Notifications, HelloResponse, Machine), DaemonError> {
        let (stream, wire) = open(target).await?;
        let where_ = format!("behind the bridge at {}", target.address());
        let (client, notifications, hello) =
            handshake(stream, hello, &where_, Reach::Bridge).await?;
        let machine = machine(&client, wire, machine_limit).await?;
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
    ) -> Result<(FrameStream, Arc<BridgeWire>), DaemonError> {
        let address = target.address();
        let token = read_token(target).await?;
        let addrs = resolve(address).await?;
        check_network(&target.route, addrs.clone()).await?;
        let dial = async |token: &str| {
            let pulse = Arc::new(Pulse::new(target.clock.clone()));
            let socket = tokio::time::timeout(
                CONNECT_TIMEOUT,
                upgrade(&target.route, &addrs, token, Arc::clone(&pulse)),
            )
            .await
            .map_err(|_| {
                DaemonError::Offline(format!(
                    "the bridge at {address} didn't answer within {} s",
                    CONNECT_TIMEOUT.as_secs()
                ))
            })??;
            Ok((socket, pulse))
        };
        let dialed = match dial(&token).await {
            Err(DaemonError::Bridge(BridgeRefusal::Token)) => match kept_now(target).await {
                Some(newer) if newer != token => dial(&newer).await,
                _ => Err(DaemonError::Bridge(BridgeRefusal::Token)),
            },
            dialed => dialed,
        };
        let (socket, pulse) = dialed?;
        let (stream, wire) = relay(socket, pulse);
        let wire = Arc::new(wire);
        heartbeat::beat(&wire);
        Ok((stream, wire))
    }

    /// The token: the one given, or the keychain's, read off the I/O
    /// runtime's worker.
    #[cfg_attr(
        not(keychain),
        expect(clippy::unused_async, reason = "only the keychain's token waits")
    )]
    async fn read_token(target: &BridgeTarget) -> Result<String, DaemonError> {
        match &target.token {
            Token::Given(token) => Ok(token.secret().to_owned()),
            #[cfg(keychain)]
            Token::Kept { keychain, account } => {
                let (keychain, account) = (keychain.clone(), account.clone());
                let read = tokio::task::spawn_blocking(move || keychain.token(&account))
                    .await
                    .map_err(|error| {
                        DaemonError::Unreachable(format!("the keychain failed: {error}"))
                    })?;
                match read {
                    Ok(Some(token)) => Ok(token),
                    Ok(None) => Err(DaemonError::Bridge(BridgeRefusal::NoToken)),
                    Err(error) => Err(DaemonError::Bridge(error.into())),
                }
            }
        }
    }

    /// The token that the keychain has now, which another app may have put
    /// over the one this process read before.
    #[cfg_attr(
        not(keychain),
        expect(clippy::unused_async, reason = "only the keychain's token waits")
    )]
    async fn kept_now(target: &BridgeTarget) -> Option<String> {
        match &target.token {
            Token::Given(_) => None,
            #[cfg(keychain)]
            Token::Kept { keychain, account } => {
                let (keychain, account) = (keychain.clone(), account.clone());
                let read = move || keychain.token_again(&account).ok().flatten();
                tokio::task::spawn_blocking(read).await.ok()?
            }
        }
    }

    /// How long a bridge's DNS lookup may take before the try fails as the
    /// network's, as when the resolver hangs. Measured on Linux, glibc
    /// through systemd-resolved (100 lookups each): 0.4 ms at p99 from the LAN
    /// resolver's cache, 34 ms uncached through full recursion. A missing
    /// `.local` name failed by itself after 5 s, and with a DNS server that
    /// never answers glibc gave up after 20 s. 10 s is twice a lookup that
    /// loses one query to glibc's 5 s retry.
    const LOOKUP_DEADLINE: Duration = Duration::from_secs(10);

    /// The addresses `address`'s host resolves to, within
    /// [`LOOKUP_DEADLINE`].
    pub(super) async fn resolve(address: &BridgeAddress) -> Result<Vec<SocketAddr>, DaemonError> {
        let host = address.host();
        let lookup = tokio::net::lookup_host((host.as_str(), address.port()));
        addresses(&host, lookup, LOOKUP_DEADLINE).await
    }

    /// What `lookup` finds for `host` within `limit`. A lookup given up
    /// on finishes on its blocking thread, unread: one more per redial
    /// while the resolver hangs, until the OS's own timeout (glibc's 20 s)
    /// ends it.
    async fn addresses<A: Iterator<Item = SocketAddr>>(
        host: &str,
        lookup: impl Future<Output = std::io::Result<A>>,
        limit: Duration,
    ) -> Result<Vec<SocketAddr>, DaemonError> {
        // As ssh's connect does: with the network down, no name resolves,
        // and trying again gets through once it is back.
        let addrs: Vec<SocketAddr> = exec::within(limit, lookup)
            .await
            .map_err(|_| {
                DaemonError::Offline(format!(
                    "couldn't find {host}: the DNS lookup took longer than {} s",
                    limit.as_secs()
                ))
            })?
            .map_err(|error| DaemonError::Offline(format!("couldn't find {host}: {error}")))?
            .collect();
        if addrs.is_empty() {
            return Err(DaemonError::Offline(format!("{host} has no address")));
        }
        Ok(addrs)
    }

    /// Whether `ws://` may carry the token to every one of `addrs`: none
    /// public, and each private one on a network the user trusts, as this
    /// machine is connected now. Without the `lan-trust` feature, no
    /// private network is trusted: `ws://` goes to loopback and Tailscale
    /// alone.
    ///
    /// # Errors
    ///
    /// [`BridgeRefusal::Cleartext`] or [`BridgeRefusal::Untrusted`]; or
    /// [`DaemonError::Offline`] while this machine can't tell which network
    /// it is on, as during an outage, which a redial asks again.
    pub(super) async fn check_network(
        route: &BridgeRoute,
        addrs: Vec<SocketAddr>,
    ) -> Result<(), DaemonError> {
        if route.address.is_secure() {
            return Ok(());
        }
        let host = route.address.host();
        #[cfg(all(lan_trust, feature = "test-support"))]
        if let Some(network) = crate::fake_bridge::network_of(&addrs) {
            return lan::judge(&route.trusted, host, vec![lan::Reading::On(network)]);
        }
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
        #[cfg(lan_trust)]
        {
            lan::check(&route.trusted, host, private).await
        }
        #[cfg(not(lan_trust))]
        {
            Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
                host,
                network: None,
            }))
        }
    }

    /// A WebSocket's stream, TLS or not, over a TCP stream whose traffic
    /// the heartbeat counts.
    type Socket = WebSocketStream<tokio_tungstenite::MaybeTlsStream<Monitored<TcpStream>>>;

    /// Opens TCP to one of `addrs`, then TLS for `wss://`, and upgrades to
    /// a WebSocket at `route`'s address, with `token`.
    async fn upgrade(
        route: &BridgeRoute,
        addrs: &[SocketAddr],
        token: &str,
        pulse: Arc<Pulse>,
    ) -> Result<Socket, DaemonError> {
        let address = &route.address;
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
        let connector = address
            .is_secure()
            .then(|| tls(route).map(Connector::Rustls))
            .transpose()?;
        match tokio_tungstenite::client_async_tls_with_config(request, stream, None, connector)
            .await
        {
            Ok((socket, _)) => Ok(socket),
            Err(error) => Err(refusal(address, error)),
        }
    }

    /// TLS for `route`'s `wss://`, whose certificate the OS checks as it
    /// checks its own connections' (`rustls-platform-verifier`, as rho's
    /// web client does): Security.framework on macOS and iOS, the system's
    /// trust store elsewhere. One configuration serves the process: where
    /// the trust store is files, as on Linux, making it reads them, which
    /// blocks.
    #[cfg_attr(
        not(feature = "test-support"),
        expect(unused_variables, reason = "only a test's route adds roots")
    )]
    pub(super) fn tls(route: &BridgeRoute) -> Result<Arc<rustls::ClientConfig>, DaemonError> {
        static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
        #[cfg(feature = "test-support")]
        if !route.roots.is_empty() {
            return tls_trusting(&route.roots);
        }
        if let Some(config) = CONFIG.get() {
            return Ok(Arc::clone(config));
        }
        let config = tls_builder()?
            .with_platform_verifier()
            .map_err(tls_failed)?
            .with_no_client_auth();
        Ok(Arc::clone(CONFIG.get_or_init(|| Arc::new(config))))
    }

    /// As [`tls`], trusting `roots` too: a test's CA. On Android it trusts
    /// them alone, as the OS's verifier takes no more roots there.
    #[cfg(feature = "test-support")]
    fn tls_trusting(
        roots: &[CertificateDer<'static>],
    ) -> Result<Arc<rustls::ClientConfig>, DaemonError> {
        let builder = tls_builder()?;
        let provider = Arc::clone(builder.crypto_provider());
        #[cfg(not(target_os = "android"))]
        let verifier = Arc::new(
            rustls_platform_verifier::Verifier::new_with_extra_roots(
                roots.iter().cloned(),
                provider,
            )
            .map_err(tls_failed)?,
        );
        #[cfg(target_os = "android")]
        let verifier = {
            let mut store = rustls::RootCertStore::empty();
            store.add_parsable_certificates(roots.iter().cloned());
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(store), provider)
                .build()
                .map_err(|error| tls_failed(rustls::Error::General(error.to_string())))?
        };
        let config = builder
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        Ok(Arc::new(config))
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
                    .map_or_default(String::from_utf8_lossy);
                match response.status() {
                    StatusCode::UNAUTHORIZED => DaemonError::Bridge(BridgeRefusal::Token),
                    StatusCode::FORBIDDEN if refuses_host(&body) => {
                        DaemonError::Bridge(BridgeRefusal::Host {
                            name: address.host(),
                        })
                    }
                    status => {
                        let why =
                            format!("the bridge at {address} answered {status}: {}", body.trim());
                        match status {
                            StatusCode::BAD_GATEWAY
                            | StatusCode::SERVICE_UNAVAILABLE
                            | StatusCode::GATEWAY_TIMEOUT => DaemonError::Offline(why),
                            _ => DaemonError::Unreachable(why),
                        }
                    }
                }
            }
            WsError::Io(error) => match refused_certificate(address, &error) {
                Some(refusal) => DaemonError::Bridge(refusal),
                None => DaemonError::Offline(format!(
                    "the connection to the bridge at {address} failed: {error}"
                )),
            },
            WsError::Protocol(ProtocolError::HandshakeIncomplete) => DaemonError::Offline(format!(
                "the bridge at {address} closed the connection during setup"
            )),
            other => DaemonError::Unreachable(format!(
                "couldn't open a WebSocket to the bridge at {address}: {other}"
            )),
        }
    }

    /// Whether the body of a bridge's 403 says it refused the address's
    /// host name, as rho's does ("Host header is not allowed"), rather than
    /// what was presented. rho says so in words alone.
    pub(super) fn refuses_host(body: &str) -> bool {
        body.contains("Host")
    }

    /// The OS's verifier's refusal of the certificate of the bridge at
    /// `address`, if that is what failed the TLS handshake with `error`.
    /// tokio-tungstenite and tokio-rustls hand back a failed handshake as
    /// the `io::Error` tokio-rustls wrapped rustls' error in.
    pub(super) fn refused_certificate(
        address: &BridgeAddress,
        error: &std::io::Error,
    ) -> Option<BridgeRefusal> {
        use rustls::{CertificateError as Why, Error as Tls};
        let problem = match error.get_ref()?.downcast_ref::<Tls>()? {
            Tls::InvalidCertificate(why) => match why {
                Why::UnknownIssuer => CertificateProblem::UnknownIssuer,
                Why::NotValidForName | Why::NotValidForNameContext { .. } => {
                    CertificateProblem::WrongName
                }
                Why::Expired | Why::ExpiredContext { .. } => CertificateProblem::Expired,
                Why::NotValidYet | Why::NotValidYetContext { .. } => {
                    CertificateProblem::NotYetValid
                }
                Why::Revoked => CertificateProblem::Revoked,
                // The verifier's own words, as macOS gives a certificate it
                // doesn't trust, or webpki's name for what it refused.
                Why::Other(words) => CertificateProblem::Other(words.to_string()),
                // rustls names the rest as their Debug.
                other => CertificateProblem::Other(other.to_string()),
            },
            Tls::NoCertificatesPresented => CertificateProblem::Missing,
            _ => return None,
        };
        Some(BridgeRefusal::Certificate {
            host: address.host(),
            problem,
        })
    }

    /// Carries the daemon's messages between `socket` and the stream rho's
    /// client reads and writes, and sends a ping when the heartbeat asks.
    /// Ends when either side does. The client's go one text frame each;
    /// the daemon's come so until it agrees to compress, then as its zstd
    /// stream in binary frames (rho 3.11).
    fn relay<S>(socket: WebSocketStream<S>, pulse: Arc<Pulse>) -> (FrameStream, BridgeWire)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (stream, incoming, mut outgoing) = frame_channel();
        let (pings, mut ping_asks) = mpsc::unbounded_channel::<()>();
        let (mut sink, mut source) = socket.split();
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
        (stream, BridgeWire { pulse, pings })
    }

    /// The machine behind the bridge, as its daemon says, with `wire`: its
    /// home and login environment, answered within `limit`
    /// ([`Machine::unscripted`]).
    async fn machine(
        client: &Client,
        wire: Arc<BridgeWire>,
        limit: Duration,
    ) -> Result<Machine, DaemonError> {
        Machine::unscripted(client, Wire::Bridge(wire), limit).await
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The route to a bridge at `address`.
        fn route(address: &str) -> BridgeRoute {
            BridgeRoute::new(BridgeAddress::parse(address).expect("an address"))
        }

        /// A proxy may answer while its bridge restarts. An address that
        /// serves a web page instead needs fixing, not another try.
        #[test]
        fn a_bridge_behind_a_proxy_is_tried_again() {
            use crate::Redial::{Again, Cut, Stop};
            use tokio_tungstenite::tungstenite::{error::ProtocolError, http::Response};

            let address = route("wss://devbox:443/ws").address;
            let retry = |error| refusal(&address, error).redial();
            assert_eq!(
                retry(WsError::Protocol(ProtocolError::HandshakeIncomplete)),
                Again
            );
            for (status, expected) in [
                (502, Again),
                (503, Again),
                (504, Again),
                (401, Cut),
                (404, Stop),
                (200, Stop),
            ] {
                let response = Response::builder()
                    .status(status)
                    .body(None)
                    .expect("a response");
                assert_eq!(
                    retry(WsError::Http(Box::new(response))),
                    expected,
                    "HTTP {status}"
                );
            }
        }

        /// A TLS handshake that failed on the bridge's certificate is the
        /// user's to fix, as the OS's verifier says why; any other failure
        /// of the connection, TLS's own included, is the network's, which
        /// a redial tries again.
        #[test]
        fn a_refused_certificate_is_a_refusal_and_the_rest_the_networks() {
            use rustls::{CertificateError as Why, Error as Tls};
            use std::io::{Error, ErrorKind};

            let address = BridgeAddress::parse("wss://devbox:443/ws").expect("an address");
            let tls = |error: Tls| Error::new(ErrorKind::InvalidData, error);
            let refused = |problem| {
                Some(BridgeRefusal::Certificate {
                    host: "devbox".to_owned(),
                    problem,
                })
            };
            let not_trusted = "“devbox” certificate is not trusted: -67843";
            let other = Why::Other(rustls::OtherError(Arc::new(Error::other(not_trusted))));
            let cases = [
                (
                    tls(Tls::InvalidCertificate(Why::UnknownIssuer)),
                    refused(CertificateProblem::UnknownIssuer),
                ),
                (
                    tls(Tls::InvalidCertificate(Why::NotValidForName)),
                    refused(CertificateProblem::WrongName),
                ),
                (
                    tls(Tls::InvalidCertificate(Why::Expired)),
                    refused(CertificateProblem::Expired),
                ),
                (
                    tls(Tls::InvalidCertificate(other)),
                    refused(CertificateProblem::Other(not_trusted.to_owned())),
                ),
                (
                    tls(Tls::NoCertificatesPresented),
                    refused(CertificateProblem::Missing),
                ),
                (tls(Tls::DecryptError), None),
                (Error::from(ErrorKind::ConnectionReset), None),
            ];
            for (error, expected) in cases {
                let why = format!("{error}");
                match (refusal(&address, WsError::Io(error)), expected) {
                    (DaemonError::Bridge(got), Some(expected)) => {
                        assert_eq!(got, expected, "{why}");
                    }
                    (DaemonError::Offline(_), None) => {}
                    (got, expected) => panic!("{why}: {got:?}, not {expected:?}"),
                }
            }
        }

        /// A DNS lookup that hangs fails the try as the network's, so a
        /// redial asks again, naming the host and how long it waited.
        #[test]
        fn a_hung_lookup_fails_within_its_limit() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("a runtime");
            let hung = std::future::pending::<std::io::Result<std::vec::IntoIter<SocketAddr>>>();
            let failed = runtime.block_on(addresses("devbox", hung, Duration::from_secs(1)));
            match failed {
                Err(DaemonError::Offline(why)) => assert_eq!(
                    why,
                    "couldn't find devbox: the DNS lookup took longer than 1 s"
                ),
                other => panic!("the network's failure, not {other:?}"),
            }
        }

        /// A daemon that answers the handshake but never says which
        /// machine it runs on, as one before rho 3.12 is asked after it,
        /// fails the try within its limit, saying what it waited on and how
        /// long, rather than holding it open.
        #[test]
        fn a_daemon_that_never_says_its_machine_fails_within_the_limit() {
            use crate::{
                daemon::hello,
                fake_bridge::FakeBridge,
                fake_daemon::{FakeDaemon, Script},
            };
            use rho_protocol::methods::HOST_INFO;

            const TOKEN: &str =
                "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
            let daemon = FakeDaemon::start(Script::default());
            let bridge = FakeBridge::start(daemon.socket(), TOKEN);
            bridge.as_before_3_12();
            bridge.swallow(HOST_INFO);
            let target =
                BridgeTarget::with_token(bridge.address(), TOKEN.parse().expect("a token"));
            let failed = smol::block_on(exec::on_io(async move {
                connect_within(&target, hello(), Duration::from_secs(1))
                    .await
                    .map(drop)
            }))
            .expect("the I/O runtime runs it");
            match failed {
                Err(DaemonError::Unreachable(why)) => {
                    assert_eq!(why, "Rho didn't say which machine it runs on within 1 s");
                }
                other => panic!("a daemon that doesn't answer, not {other:?}"),
            }
            assert_eq!(bridge.asked(HOST_INFO), 1, "the request went to the daemon");
        }

        /// `ws://` to a LAN address is refused until the user trusts the
        /// network this machine reaches it on, and then goes through on that
        /// network alone.
        #[cfg(lan_trust)]
        #[test]
        fn trust_in_a_lan_holds_on_the_network_it_was_given_on() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime");
            let addrs = vec!["192.168.0.1:9".parse().expect("an address")];
            let route = route("ws://192.168.0.1:9");
            let checked = |route: BridgeRoute| {
                runtime.block_on(async { check_network(&route, addrs.clone()).await })
            };
            let network = match checked(route.clone()) {
                Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
                    host,
                    network: Some(network),
                })) if host == "192.168.0.1" => network,
                // A machine with no network, or whose gateway doesn't
                // answer, can't say which this is.
                Err(DaemonError::Offline(_)) => return,
                other => panic!("an untrusted network, not {other:?}"),
            };
            assert!(checked(route.clone().trusting(vec![network.clone()])).is_ok());
            let elsewhere =
                LocalNetwork::parse("192.168.0.0/24 via 02:00:00:00:00:01").expect("a network");
            assert_ne!(network, elsewhere);
            assert!(
                checked(route.trusting(vec![elsewhere])).is_err(),
                "trust in another network with the same numbers"
            );
        }

        /// Without LAN trust, as on iOS, `ws://` carries the token to
        /// loopback and Tailscale's ranges alone, and no private network
        /// can be trusted, so a LAN address needs `wss://`; `wss://` goes
        /// anywhere. Decided from the addresses alone, before any network
        /// is read or dialed.
        #[cfg(not(lan_trust))]
        #[test]
        fn without_lan_trust_ws_goes_to_loopback_and_tailscale_alone() {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime");
            let untrusted = |host: &str| {
                Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
                    host: host.to_owned(),
                    network: None,
                }))
            };
            // One address of each network `ws://` may reach; which address
            // is which network is for
            // `only_loopback_and_tailscale_are_free_networks` to test.
            for (address, addr, checked) in [
                ("ws://127.0.0.1:9", "127.0.0.1:9", Ok(())),
                ("ws://100.64.0.1:9", "100.64.0.1:9", Ok(())),
                (
                    "ws://192.168.1.20:9",
                    "192.168.1.20:9",
                    untrusted("192.168.1.20"),
                ),
                ("wss://192.168.1.20:9", "192.168.1.20:9", Ok(())),
            ] {
                let addrs = vec![addr.parse().expect("an address")];
                assert_eq!(
                    runtime.block_on(check_network(&route(address), addrs)),
                    checked,
                    "{address}"
                );
            }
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

    /// What each paste reads as: rho's pairing string of either version, a
    /// token alone, or why it is none, said so the user can fix it.
    #[test]
    fn a_paste_reads_as_a_pairing_string_or_a_token_alone() {
        use rho_protocol::{CodePairing, Pairing};

        let token = format!("rho_daemon_{}", "0a".repeat(32));
        let url = || {
            "ws://100.101.102.103:8766"
                .parse()
                .expect("a bridge's address")
        };
        let paired = Pairing::new(
            url(),
            token.parse().expect("a bridge's token"),
            "dev\u{1b}[31mbox\n",
        )
        .to_string();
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

        let code = format!("rho_code_{}", "0b".repeat(16));
        let coded = CodePairing::new(url(), code.parse().expect("a pairing code"), "devbox");
        let link = coded.clone().for_link(
            crate::DaemonId::new("00000000-0000-4000-8000-000000000001").expect("daemon id"),
        );
        assert!(BridgePaste::read_device(&link.to_string()).is_err());
        let Ok(BridgePaste::Code {
            address,
            code: read,
            name,
        }) = BridgePaste::read(&coded.to_string())
        else {
            panic!("a code's pairing string");
        };
        assert_eq!(
            (address.as_str(), read.secret(), name.as_str()),
            ("ws://100.101.102.103:8766/ws", code.as_str(), "devbox")
        );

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
            problem(&paired.replacen("rho_pair_1_", "rho_pair_3_", 1)),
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
