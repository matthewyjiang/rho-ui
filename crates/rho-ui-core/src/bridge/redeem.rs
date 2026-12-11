//! Pairing this device with a bridge by a one-time code (rho 3.12): the
//! code goes to the bridge's `POST /pair` as rho-protocol's
//! [`PairRequest`], and the bridge answers with a token of the device's own
//! ([`PairResponse`]), which it shows this once. The code is a secret until
//! then and the token always is, so they cross the network as a
//! connection's token does ([`BridgeRoute`]): `ws://` only where that may
//! carry one, refused before anything is sent otherwise. The bridge spends
//! the code on the first request that reaches it, whatever it answers.
//!
//! Every redeem names the client by its stable id ([`DeviceClientId`],
//! rho 3.19), the same on each machine it pairs with, so a machine can
//! revoke it everywhere and vouch for it to the others; a code a linked
//! machine vouched for pairs only the client it was minted for. A bridge
//! before 3.19 ignores it.

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::{
    header::{CONTENT_TYPE, HOST},
    Request, StatusCode,
};
use hyper_util::rt::TokioIo;
use rho_protocol::{BridgeUrl, CodePairing, DeviceClientId, PairRequest, PairResponse};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use super::{
    native::{check_network, refused_certificate, refuses_host, resolve, tls},
    BridgeAddress, BridgeRefusal, BridgeRoute, BridgeToken, PairingCode,
};
use crate::{connection::CONNECT_TIMEOUT, exec, DaemonError};

/// The most of the bridge's answer read. rho's answers are a token and its
/// name, under 200 bytes, or a refusal's sentence.
const MAX_ANSWER_BYTES: usize = 64 * 1024;

/// Why a one-time code got this device no token.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    /// The code expired before it reached the bridge (410).
    #[error("the pairing code expired")]
    Expired,
    /// The bridge doesn't know the code (403): it was used already, the
    /// bridge never issued it, or a linked machine vouched for another
    /// client. rho answers each alike, as it forgets a code once used.
    #[error("the pairing code was used already, or isn't this bridge's")]
    Unknown,
    /// The bridge has no `/pair` (404): it runs a rho before 3.12.
    #[error("the bridge needs rho 3.12 to pair by code")]
    TooOld,
    /// What would refuse a connection there too: the address's host name,
    /// a network `ws://` may not cross, or a certificate the OS refuses.
    /// The code wasn't spent.
    #[error(transparent)]
    Refused(BridgeRefusal),
    /// The bridge couldn't be reached, or failed: why, for people.
    #[error(transparent)]
    Failed(DaemonError),
}

impl From<DaemonError> for PairError {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::Bridge(refusal) => Self::Refused(refusal),
            other => Self::Failed(other),
        }
    }
}

/// Redeems `code` on the bridge `route` leads to for a token of this
/// device's own, which the bridge names for `device_name`, such as this
/// machine's hostname, and keeps with `client`, this client's id. Runs on
/// the I/O runtime.
///
/// # Errors
///
/// Why the bridge gave no token, as [`PairError`] says.
pub async fn redeem(
    route: BridgeRoute,
    code: PairingCode,
    device_name: String,
    client: DeviceClientId,
) -> Result<BridgeToken, PairError> {
    exec::on_io(async move { post(&route, &code, &device_name, client).await }).await?
}

async fn post(
    route: &BridgeRoute,
    code: &PairingCode,
    device_name: &str,
    client: DeviceClientId,
) -> Result<BridgeToken, PairError> {
    let address = route.address();
    let addrs = resolve(address).await?;
    check_network(route, addrs.clone()).await?;
    let request = PairRequest::new(code, device_name)
        .with_platform(std::env::consts::OS)
        .with_client_id(client);
    let sent = AtomicBool::new(false);
    let (status, body) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        exchange(route, &addrs, code, &request, &sent),
    )
    .await
    .map_err(|_| {
        // Once sent, the bridge may have spent the code.
        let used_up = if sent.load(Ordering::Relaxed) {
            "; the pairing string may be used up"
        } else {
            ""
        };
        DaemonError::Offline(format!(
            "the bridge at {address} didn't answer within {} s{used_up}",
            CONNECT_TIMEOUT.as_secs()
        ))
    })??;
    let text = String::from_utf8_lossy(&body);
    match status {
        StatusCode::OK => serde_json::from_slice::<PairResponse>(&body)
            .ok()
            .and_then(|paired| paired.token.parse::<BridgeToken>().ok())
            .ok_or_else(|| {
                PairError::Failed(DaemonError::Unreachable(format!(
                    "the bridge at {address} answered without a token"
                )))
            }),
        StatusCode::GONE => Err(PairError::Expired),
        StatusCode::FORBIDDEN if refuses_host(&text) => {
            Err(PairError::Refused(BridgeRefusal::Host {
                name: address.host(),
            }))
        }
        StatusCode::FORBIDDEN => Err(PairError::Unknown),
        // A bridge before 3.12 serves `/ws` alone.
        StatusCode::NOT_FOUND => Err(PairError::TooOld),
        status => Err(PairError::Failed(DaemonError::Unreachable(format!(
            "the bridge at {address} answered {status}: {}",
            text.trim()
        )))),
    }
}

/// Sends `request` to the bridge `route` leads to, over TCP to one of
/// `addrs` and TLS for `wss://`, at the path rho redeems `code` at, and
/// marks it `sent` as it goes; the answer's status and body.
async fn exchange(
    route: &BridgeRoute,
    addrs: &[SocketAddr],
    code: &PairingCode,
    request: &PairRequest,
    sent: &AtomicBool,
) -> Result<(StatusCode, Bytes), DaemonError> {
    let address = route.address();
    let path = redeem_path(address, code)?;
    let body = serde_json::to_vec(request).expect("a pairing request is strings");
    let request = Request::post(path)
        .header(HOST, address.authority())
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body)))
        .map_err(|error| DaemonError::Unreachable(format!("{address}: {error}")))?;
    let tcp = TcpStream::connect(addrs).await.map_err(|error| {
        DaemonError::Offline(format!("couldn't reach the bridge at {address}: {error}"))
    })?;
    if !address.is_secure() {
        return send(TokioIo::new(tcp), request, address, sent).await;
    }
    let name = ServerName::try_from(address.host())
        .map_err(|error| DaemonError::Unreachable(format!("{address}: {error}")))?;
    let tls = TlsConnector::from(tls(route)?)
        .connect(name, tcp)
        .await
        .map_err(|error| match refused_certificate(address, &error) {
            Some(refusal) => DaemonError::Bridge(refusal),
            None => DaemonError::Unreachable(format!("TLS to {address}: {error}")),
        })?;
    send(TokioIo::new(tls), request, address, sent).await
}

/// The path of `address`'s bridge that redeems codes, by rho's own rule
/// ([`CodePairing::redeem_url`]).
fn redeem_path(address: &BridgeAddress, code: &PairingCode) -> Result<String, DaemonError> {
    let url: BridgeUrl = address
        .as_str()
        .parse()
        .map_err(|error| DaemonError::Unreachable(format!("{address}: {error}")))?;
    let redeem = CodePairing::new(url, code.clone(), String::new()).redeem_url();
    let redeem = url::Url::parse(&redeem).expect("rho's redeem URL is a URL");
    Ok(redeem.path().to_owned())
}

/// Sends `request` over `io` as HTTP/1.1, marking it `sent` as it starts,
/// and reads the answer, up to [`MAX_ANSWER_BYTES`].
async fn send<I>(
    io: I,
    request: Request<Full<Bytes>>,
    address: &BridgeAddress,
    sent: &AtomicBool,
) -> Result<(StatusCode, Bytes), DaemonError>
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let failed = |error: &dyn std::fmt::Display| {
        DaemonError::Offline(format!(
            "the connection to the bridge at {address} failed: {error}"
        ))
    };
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|error| failed(&error))?;
    // Ends once `sender` is dropped and the answer read.
    tokio::spawn(connection);
    sent.store(true, Ordering::Relaxed);
    let response = sender
        .send_request(request)
        .await
        .map_err(|error| failed(&error))?;
    let status = response.status();
    let body = Limited::new(response.into_body(), MAX_ANSWER_BYTES)
        .collect()
        .await
        .map_err(|error| {
            DaemonError::Unreachable(format!(
                "the bridge at {address} answered {status}, and its body failed or is over {} KiB: {error}",
                MAX_ANSWER_BYTES / 1024
            ))
        })?
        .to_bytes();
    Ok((status, body))
}
