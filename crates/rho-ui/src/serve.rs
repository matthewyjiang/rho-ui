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
//! A release updates itself when a page asks (`update.rs`), and goes on as
//! the new version in the same process, on the same address (`restart.rs`).
//!
//! The page itself is the web build `cargo xtask web` makes: embedded in
//! a release that `cargo xtask dist` builds, else read from `target/web`
//! or `--web DIR` (`files.rs`). Unix only: it relays a Unix socket and
//! runs `sh`.

mod auth;
mod files;
#[cfg(test)]
pub(crate) mod in_process;
mod linked;
mod oauth_return;
mod panel;
mod pulse;
mod qr;
mod restart;
mod script;
mod socket;
mod state;
mod trial;
mod update;

use std::{
    io::{IsTerminal as _, Write as _},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    process::ExitCode,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use axum::{
    extract::Query,
    routing::{any, get},
    serve::ListenerExt as _,
    Router,
};
use rho_ui_core::{
    platform,
    server::{wire, Setup},
    AppOffer, DaemonError, Keychain, Network, SshLink, SshTarget, MCP_CALLBACK_PATH,
};
use serde::Deserialize;

use self::{
    auth::{Entry, Token},
    files::Web,
    trial::Program,
    update::{Leaving, Updates},
};
use crate::app_update;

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
    /// Whether another server only tries this one ([`trial::TRIAL`]).
    trial: bool,
}

/// Parses the arguments after `serve`. Returns the usage text on bad input.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), wire::DEFAULT_PORT);
    let mut dir = None;
    let mut trial = false;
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
            trial::TRIAL => trial = true,
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    let web = match dir {
        Some(web) => web,
        None => Web::built_in()?,
    };
    Ok(Options {
        address,
        web,
        trial,
    })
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
    axum::extract::State(scripts): axum::extract::State<update::Count>,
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
            Some(host) => {
                let _running = scripts.one();
                SshTarget::new(host)
                    .sign_in(trust)
                    .await
                    .map(|_| Vec::new())
            }
            None => tokio::task::spawn_blocking(SshTarget::suggestions)
                .await
                .map_err(|why| wire::SshProblem::Failed(why.to_string())),
        };
        if let Ok(json) = serde_json::to_string(&reply) {
            let _ = socket.send(Message::Text(json.into())).await;
            socket::close(socket).await;
        }
    })
}

/// Says how to reach the daemon of `rho_home`, which takes no script.
fn own_setup(
    rho_home: Option<PathBuf>,
    upgrade: axum::extract::WebSocketUpgrade,
) -> axum::response::Response {
    use axum::extract::ws::Message;

    upgrade.on_upgrade(async move |mut socket| {
        if socket.recv().await.is_none() {
            return;
        }
        let setup = tokio::task::spawn_blocking(|| Setup::at(rho_home?)).await;
        if let Ok(json) = serde_json::to_string(&setup.ok().flatten()) {
            let _ = socket.send(Message::Text(json.into())).await;
            socket::close(socket).await;
        }
    })
}

/// How long the server's work may take to stop once it stops itself: a
/// write to the state database takes about 10 ms.
const STOP_LIMIT: Duration = Duration::from_secs(1);

/// In a debug build, the variable that has it act as the release of the
/// version it names, for the tests in `tests/serve.rs`.
const PRETEND_RELEASE: &str = "RHO_UI_PRETEND_RELEASE";

/// The version of the release a debug build pretends to be, if it does.
fn pretended() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var(PRETEND_RELEASE).ok()
    } else {
        None
    }
}

/// What an update of this server replaces, if it updates itself. The server
/// is `version` and serves `web`.
fn updated_program(web: &Web, version: &str) -> Option<Program> {
    if pretended().is_none() {
        if !app_update::UPDATES {
            return None;
        }
        // An update would leave this page as it is.
        if matches!(web, Web::Dir(_)) {
            say("not updating itself: --web names the page to serve");
            return None;
        }
    }
    let installation = app_update::installation()?;
    Some(Program {
        file: installation.program_file(),
        installation,
        args: std::env::args_os().skip(1).collect(),
        version: semver::Version::parse(version).expect("a release's version"),
    })
}

/// Says `what` on the server's terminal, if that is still there.
fn say(what: impl std::fmt::Display) {
    platform::say(format_args!("rho-ui serve: {what}"));
}

/// The runtime a server runs on.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("the OS lets this process start threads and an I/O driver")
}

/// The routes: the page's files and the one a sign-in's browser comes back
/// to, open to anyone, and the endpoints the page uses, behind `entry`,
/// `shared` and `updates` among them. `keychain` keeps the linked machines'
/// keys. A page needs no script to reach the daemon of `rho_home`.
fn router(
    entry: Entry,
    web: Web,
    shared: Result<state::Shared, String>,
    updates: Updates,
    keychain: Keychain,
    rho_home: Option<PathBuf>,
) -> Router {
    let shared = shared.map(Arc::new);
    let linked = shared.clone().map(|shared| {
        let linked = Arc::new(linked::Linked::new(shared, keychain));
        tokio::spawn(Arc::clone(&linked).follow_list());
        linked
    });
    let changes = updates.scripts.clone();
    let scripts = updates.scripts.clone();
    let acts = updates.scripts.clone();
    let panels = shared.as_ref().ok().and_then(|shared| shared.panels());
    let (own, adding) = (panels.clone(), updates.scripts.clone());
    if let Some(panels) = panels.clone() {
        tokio::task::spawn_blocking(move || {
            crate::panels::repo::clear_unfinished(&panels, SystemTime::now());
        });
    }
    Router::new()
        .route(wire::SSH, get(add_ssh).with_state(scripts.clone()))
        .route(
            wire::SETUP,
            get(async move |upgrade| own_setup(rho_home, upgrade)),
        )
        .route(
            wire::SCRIPT,
            get(async move |Query(asked), upgrade| script::open(asked, upgrade, scripts)),
        )
        .route(
            wire::PANEL,
            get(async move |upgrade| panel::open(panels, upgrade, acts)),
        )
        .route(
            wire::PANELS,
            get(async move |upgrade| panel::change(own, upgrade, adding)),
        )
        .route(wire::SOCKET, get(socket::open))
        .route(
            wire::LINKED,
            get(async move |upgrade| linked::open(linked, upgrade, changes)),
        )
        // Any method: to one that a route doesn't take, axum adds `Allow`, on
        // the refusals too.
        .route(wire::PULSE, any(pulse::open))
        .route(
            wire::STATE,
            get(move |Query(resumed), upgrade| {
                let opened = state::open(&shared, &resumed, upgrade);
                async move { opened }
            }),
        )
        .route(
            wire::UPDATE,
            get(async move |upgrade| update::open(updates, upgrade)),
        )
        .route(MCP_CALLBACK_PATH, get(oauth_return::page))
        .route(oauth_return::SCRIPT_PATH, get(oauth_return::script))
        .fallback_service(files::serve(web))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(entry),
            auth::check,
        ))
}

/// Runs `rho-ui serve` with `args`, those after `serve`, until Ctrl-C, for
/// the Rho of `rho_home`.
pub(crate) fn main(args: impl Iterator<Item = String>, rho_home: Option<PathBuf>) -> ExitCode {
    let fail = |why: &dyn std::fmt::Display| {
        say(why);
        ExitCode::FAILURE
    };
    // First, while nothing here could start a program that inherits it.
    let handed_over = match restart::handed_over() {
        Ok(handed_over) => handed_over,
        Err(why) => return fail(&why),
    };
    let options = match parse_args(args) {
        Ok(options) => options,
        Err(message) => {
            platform::say(message);
            return ExitCode::from(2);
        }
    };
    let version = pretended().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    if options.trial {
        return trial::serve_trial(options.web, version);
    }
    let (listener, token) = if let Some(old) = handed_over {
        say(format_args!(
            "updated to {version}; the same address goes on working"
        ));
        (old.listener, old.token)
    } else {
        let listener = match TcpListener::bind(options.address) {
            Ok(listener) => listener,
            Err(error) => return fail(&format!("can't listen on {}: {error}", options.address)),
        };
        let token = Token::new();
        // The port the OS picked, for `--port 0`.
        announce(listener.local_addr().unwrap_or(options.address), &token);
        (listener, token)
    };
    let server = Server {
        listener,
        token: Arc::new(token),
        program: updated_program(&options.web, &version),
        web: options.web,
        version,
        rho_home,
        pages: Arc::default(),
    };
    let mut offer = None;
    loop {
        let runtime = runtime();
        let ended = runtime.block_on(server.serve(offer));
        // Stops the scripts and connections that still run.
        runtime.shutdown_timeout(STOP_LIMIT);
        match ended {
            Ok(None) => return ExitCode::SUCCESS,
            Err(error) => return fail(&error),
            Ok(Some(leaving)) => {
                offer = Some(leaving.hand_over(&server.listener, &server.token));
            }
        }
    }
}

/// Says where the page is, at `address` with `token`.
fn announce(address: SocketAddr, token: &Token) {
    let url = format!("http://{address}/#token={}", token.as_str());
    say(format_args!("open {url}"));
    // For a phone to open it. Only for an address another device can
    // reach: not loopback, and not 0.0.0.0 or ::, which only name
    // every address the server listens on.
    let ip = address.ip();
    // A WireGuard network encrypts too, but its addresses are any
    // private network's.
    if !matches!(Network::of(ip), Network::Loopback | Network::Tailscale) {
        say(
            "not encrypted: others on the network could read the token and run commands as you. \
             Use Tailscale, `ssh -L` or an https proxy instead",
        );
    }
    if std::io::stderr().is_terminal() && !ip.is_loopback() && !ip.is_unspecified() {
        let _ = std::io::stderr().write_all(qr::render(&url).as_bytes());
    }
}

/// What stays the same while the server runs, also across a restart into an
/// update that failed.
struct Server {
    listener: TcpListener,
    token: Arc<Token>,
    web: Web,
    version: String,
    /// What its updates replace, if it updates itself.
    program: Option<Program>,
    /// Where this machine's Rho is.
    rho_home: Option<PathBuf>,
    pages: Arc<Mutex<state::Pages>>,
}

impl Server {
    /// Serves until Ctrl-C, which answers `None`, or until the program an
    /// update installed may take over. `offer` is one that it failed to
    /// restart into before.
    async fn serve(&self, offer: Option<AppOffer>) -> std::io::Result<Option<Leaving>> {
        let listener = self.listener.try_clone()?;
        listener.set_nonblocking(true)?;
        // Else the last piece of a message, such as a frame of the daemon's
        // browser, can wait a round trip for the page's TCP to acknowledge
        // the message before it.
        let listener = tokio::net::TcpListener::from_std(listener)?.tap_io(|connection| {
            if let Err(error) = connection.set_nodelay(true) {
                say(format_args!("a connection may be slow: {error}"));
            }
        });
        let shared = state::Shared::open(Arc::clone(&self.pages));
        if let Err(why) = &shared {
            say(format_args!(
                "{why}; the page won't share the desktop app's state"
            ));
        }
        let (updates, left) = Updates::start(self.program.clone(), offer);
        let entry = Entry {
            token: Arc::clone(&self.token),
            version: self.version.clone(),
        };
        let router = router(
            entry,
            self.web.clone(),
            shared,
            updates,
            Keychain::Os,
            self.rho_home.clone(),
        );
        let served = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        });
        tokio::select! {
            served = served => served.map(|()| None),
            Ok(leaving) = left => Ok(Some(leaving)),
        }
    }
}
