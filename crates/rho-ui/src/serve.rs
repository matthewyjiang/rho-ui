//! `rho-ui serve`: serves rho-ui's web build to a browser, and does on
//! this machine what a browser can't, for the page to reach this machine
//! as the desktop app reaches a remote one over ssh
//! (`rho_ui_core::server::wire` lists what it offers): run a script, relay
//! a Unix socket, the rho daemon's, and share the desktop app's settings
//! and state database. Asked for a remote machine (`wire::MACHINE`), it
//! runs the script and relays the socket there instead, over ssh, as the
//! desktop app here would reach it. A terminal's shell runs through the
//! daemon, as the desktop app's does.
//!
//! Whoever reaches it can run anything as this user, so it listens on
//! 127.0.0.1 unless told otherwise, and answers only a page that holds the
//! token it prints at start (`auth.rs`). It speaks plain http: reach it from
//! another machine over Tailscale, through a tunnel, such as `ssh -L`, or
//! through a proxy that serves it over https.
//!
//! The page itself is the web build `cargo xtask web` makes: embedded in
//! a release that `cargo xtask dist` builds, else read from `target/web`
//! or `--web DIR` (`files.rs`). Unix only: it relays a Unix socket and
//! runs `sh`.

mod auth;
mod files;
mod oauth_return;
mod pulse;
mod qr;
mod script;
mod socket;
mod state;

use std::{
    io::IsTerminal as _,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

use axum::{extract::Query, routing::get, Router};
use rho_ui_core::{server::wire, DaemonError, Network, SshLink, SshTarget, MCP_CALLBACK_PATH};
use serde::Deserialize;

use self::{auth::Token, files::Web};

const USAGE: &str = "usage: rho-ui serve [--port PORT] [--bind ADDRESS] [--web DIR]

Serves Rho UI in a browser at http://ADDRESS:PORT (127.0.0.1:8765 unless
told). Whoever reaches it with the token it prints can run commands as you,
and it isn't encrypted: on a network others share, they could read the
token. Keep it on 127.0.0.1, or bind it to a Tailscale address, and reach
it from elsewhere through `ssh -L` or an https proxy.

--web DIR serves the web build in DIR, as `cargo xtask web` makes it in
target/web, in place of the one built in.";

/// What `rho-ui serve` is asked.
#[derive(Debug)]
struct Options {
    address: SocketAddr,
    web: Web,
}

/// Parses the arguments after `serve`. Returns the usage text on bad input.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), wire::DEFAULT_PORT);
    let mut dir = None;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("{arg} needs a value\n\n{USAGE}"))
        };
        match arg.as_str() {
            "--port" => {
                let port = value()?;
                let port = port
                    .parse()
                    .map_err(|_| format!("--port {port}: not a port"))?;
                address.set_port(port);
            }
            "--bind" => {
                let ip = value()?;
                let ip = ip
                    .parse()
                    .map_err(|_| format!("--bind {ip}: not an IP address"))?;
                address.set_ip(ip);
            }
            "--web" => dir = Some(Web::dir(PathBuf::from(value()?))?),
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    let web = match dir {
        Some(web) => web,
        None => Web::built_in()?,
    };
    Ok(Options { address, web })
}

/// The machine an endpoint works on, from its query: `machine=HOST` for
/// the remote one at ssh host `HOST`, else this one.
#[derive(Deserialize)]
pub(crate) struct At {
    machine: Option<String>,
}

/// The ssh link to the remote machine at `host`, as the desktop app here
/// reaches it: a connection to each host, shared by every script and
/// socket there.
async fn ssh(host: &str) -> Result<SshLink, DaemonError> {
    SshTarget::new(host).link().await
}

/// Add machine uses the same SSH client and connection pool as `/script`.
async fn add_ssh(
    Query(at): Query<At>,
    upgrade: axum::extract::WebSocketUpgrade,
) -> axum::response::Response {
    use axum::extract::ws::Message;

    upgrade.on_upgrade(move |mut socket| async move {
        let Some(Ok(Message::Text(json))) = socket.recv().await else {
            return;
        };
        let Ok(trust) = serde_json::from_str(&json) else {
            return;
        };
        let reply = match at.machine {
            Some(host) => SshTarget::new(host)
                .sign_in(trust)
                .await
                .map(|_| Vec::new()),
            None => tokio::task::spawn_blocking(SshTarget::suggestions)
                .await
                .map_err(|why| wire::SshProblem::Failed(why.to_string())),
        };
        if let Ok(json) = serde_json::to_string(&reply) {
            let _ = socket.send(Message::Text(json.into())).await;
        }
    })
}

/// The routes: the page's files and the one a sign-in's browser comes back
/// to, open to anyone, and the endpoints the page uses, behind the token,
/// `shared` among them.
fn router(token: Arc<Token>, web: Web, shared: Result<state::Shared, String>) -> Router {
    let shared = shared.map(Arc::new);
    Router::new()
        .route(wire::SSH, get(add_ssh))
        .route(wire::SCRIPT, get(script::open))
        .route(wire::SOCKET, get(socket::open))
        .route(wire::PULSE, get(pulse::open))
        .route(
            wire::STATE,
            get(move |Query(resumed), upgrade| {
                let opened = state::open(&shared, &resumed, upgrade);
                async move { opened }
            }),
        )
        .route(MCP_CALLBACK_PATH, get(oauth_return::page))
        .route(oauth_return::SCRIPT_PATH, get(oauth_return::script))
        .fallback_service(files::serve(web))
        .layer(axum::middleware::from_fn_with_state(token, auth::check))
}

/// Runs `rho-ui serve` with `args`, those after `serve`, until Ctrl-C.
#[expect(
    clippy::print_stderr,
    reason = "a command-line program says what it does, and why it stops, on stderr"
)]
pub(crate) fn main(args: impl Iterator<Item = String>) -> ExitCode {
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("the OS lets this process start threads and an I/O driver");
    runtime.block_on(async {
        let token = Arc::new(Token::new());
        let listener = match tokio::net::TcpListener::bind(options.address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("rho-ui serve: can't listen on {}: {error}", options.address);
                return ExitCode::FAILURE;
            }
        };
        // The port the OS picked, for `--port 0`.
        let address = listener.local_addr().unwrap_or(options.address);
        let url = format!("http://{address}/#token={}", token.as_str());
        eprintln!("rho-ui serve: open {url}");
        // For a phone to open it. Only for an address another device can
        // reach: not loopback, and not 0.0.0.0 or ::, which only name
        // every address the server listens on.
        let ip = address.ip();
        // A WireGuard network encrypts too, but its addresses are any
        // private network's.
        if !matches!(Network::of(ip), Network::Loopback | Network::Tailscale) {
            eprintln!(
                "rho-ui serve: not encrypted: others on the network could read the token and run \
                 commands as you. Use Tailscale, `ssh -L` or an https proxy instead"
            );
        }
        if std::io::stderr().is_terminal() && !ip.is_loopback() && !ip.is_unspecified() {
            eprint!("{}", qr::render(&url));
        }
        let shared = state::Shared::open();
        if let Err(why) = &shared {
            eprintln!("rho-ui serve: {why}; the page won't share the desktop app's state");
        }
        let served = axum::serve(listener, router(token, options.web, shared))
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await;
        match served {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("rho-ui serve: {error}");
                ExitCode::FAILURE
            }
        }
    })
}
