//! `rho-ui serve`, run as the command, reached as rho-ui's web build reaches
//! it. Its home is a temporary one that plays the server's machine, with a
//! `rho` whose `daemon status --json` names a fake daemon's socket.
#![cfg(unix)]

use std::{
    ffi::OsStr,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{Shutdown, TcpListener, TcpStream},
    os::unix::ffi::OsStrExt as _,
    path::Path,
    process::{Child, ChildStderr, Command, Stdio},
    sync::{Arc, Condvar, Mutex},
};

use futures::{channel::mpsc, executor::block_on, StreamExt as _};
use rho_ui_core::{
    fake_daemon::{write_program, Answers, FakeDaemon, FakeUpdate, Script},
    fake_sshd::{ClientKey, FakeSshd, HostKey},
    server::{
        wire::{self, SettingsFile, StateWrite},
        SharedNews, SharedState, NO_SERVER,
    },
    Checkout, Daemon, DaemonEvent, DaemonEvents, DaemonTarget, DaemonUpdate, GuestPackError,
    GuestPackSource, OpenWith, Redial, RhoInstall, Runtime, ServerTarget, UpdateProgress,
};

/// `rho-ui serve`, running until dropped.
struct Server {
    child: Child,
    /// Its stderr, kept open so its later messages have somewhere to go.
    _stderr: BufReader<ChildStderr>,
    /// As `127.0.0.1:PORT`.
    address: String,
    token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Starts it on a free port, with `home` as its home, `sh` as its login
    /// shell, and a web build of one page, and reads the address and token
    /// it prints.
    fn start(home: &Path) -> Self {
        let web = home.join("web");
        std::fs::create_dir_all(&web).expect("a web build folder");
        std::fs::write(web.join("index.html"), "<p>rho-ui</p>").expect("a page");
        let mut child = Command::new(env!("CARGO_BIN_EXE_rho-ui"))
            .args(["serve", "--port", "0", "--web"])
            .arg(&web)
            .env_clear()
            // Not this machine's PATH: a `rho` on it would start a real
            // daemon in place of the fake one. A test's own programs go
            // in `~/bin`.
            .env("PATH", format!("{}/bin:/usr/bin:/bin", home.display()))
            .env("HOME", home)
            .env("SHELL", "/bin/sh")
            .stderr(Stdio::piped())
            .spawn()
            .expect("rho-ui serve starts");
        let mut line = String::new();
        let mut stderr = BufReader::new(child.stderr.take().expect("piped"));
        stderr
            .read_line(&mut line)
            .expect("rho-ui serve says where it listens");
        let url = line
            .trim()
            .strip_prefix("rho-ui serve: open http://")
            .unwrap_or_else(|| panic!("an address, not {line:?}"));
        let (address, token) = url.split_once("/#token=").expect("a token");
        Self {
            address: address.to_owned(),
            token: token.to_owned(),
            child,
            _stderr: stderr,
        }
    }

    fn target(&self) -> ServerTarget {
        ServerTarget::new(format!("http://{}", self.address), &self.token)
    }

    /// Sends `request` (headers, without the blank line that ends them) and
    /// returns the response's status line and headers. It reads only to
    /// the headers' end: the connection stays open, kept alive or upgraded.
    fn http(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).expect("the server listens");
        write!(stream, "{request}\r\nHost: {}\r\n\r\n", self.address).expect("a request");
        let mut response = Vec::new();
        let mut byte = [0];
        while !response.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(1) => response.push(byte[0]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&response).trim_end().to_owned()
    }

    /// The same, with its body, once the server closes the connection.
    fn http_whole(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).expect("the server listens");
        let host = &self.address;
        write!(
            stream,
            "{request}\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .expect("a request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("an answer");
        response
    }
}

/// Gives the machine whose home is `home` a `rho` where the setup script
/// looks for one not on PATH, `~/.local/bin`, whose `daemon status --json`
/// names `fake`'s socket.
fn install_rho(home: &Path, fake: &FakeDaemon) {
    std::fs::create_dir_all(home.join(".local/bin")).expect("home");
    write_program(
        &home.join(".local/bin/rho"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
            fake.socket().display()
        ),
    );
}

/// Through `rho-ui serve`, a client reaches the daemon on the server's
/// machine, whose sessions run in that machine's login environment; runs
/// scripts there with their arguments as they are, quotes and bytes that
/// aren't UTF-8 too: what rho-ui's web build does in a browser.
#[test]
fn a_daemon_through_the_server_runs_sessions_and_scripts_on_its_machine() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    std::fs::write(
        home.join(".profile"),
        "echo 'Welcome'\nexport RHO_UI_SERVED='from the login\nprofile'\n",
    )
    .expect("a profile");
    let server = Server::start(&home);

    block_on(async {
        let (daemon, _events) = Daemon::connect(DaemonTarget::Server(server.target()))
            .await
            .expect("the fake daemon answers through the server");
        assert_eq!(daemon.info().home(), Some(home.as_path()));
        let link = daemon.link().expect("the server's link");
        let args = [
            OsStr::new("it's"),
            OsStr::from_bytes(b"a b\xff"),
            OsStr::new(""),
        ];
        let printed = link
            .run_script(r#"printf '%s\0' "$HOME" "$@""#, &args)
            .await
            .expect("a script runs on the machine");
        let got: Vec<&[u8]> = printed.split(|&byte| byte == 0).collect();
        assert_eq!(
            got,
            [home.as_os_str().as_bytes(), b"it's", b"a b\xff", b"", b""]
        );
        let failed = link
            .run_script("echo 'no such thing' >&2; exit 3", &[""; 0])
            .await
            .expect_err("a failing script");
        assert!(
            failed.to_string().ends_with("failed: no such thing"),
            "{failed}"
        );

        daemon
            .new_session(&home, &[], Checkout::Local, OpenWith::on(Runtime::Rho))
            .await
            .expect("a new session");
    });
    assert_eq!(
        fake.new_session_var("RHO_UI_SERVED").as_deref(),
        Some("from the login\nprofile")
    );
    assert_eq!(
        fake.new_session_var("HOME"),
        Some(home.display().to_string())
    );
}

/// Only a page that holds the token gets through: the page's files are
/// served to anyone, and set no cookie that a browser would send to every
/// other server on the host; a WebSocket must offer the token as its
/// subprotocol, which the server names back, and come from a page this
/// server served, not one of another server on the machine, nor one that
/// shows this page in a frame.
#[test]
fn only_a_page_holding_the_token_reaches_the_server() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let server = Server::start(&home);
    let ours = format!("Origin: http://{}", server.address);
    let protocol = |token: &str| format!("Sec-WebSocket-Protocol: {}", wire::token_protocol(token));
    let upgrade_at = |path: &str, headers: &[&str]| {
        server.http(&format!(
            "GET {path} HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{}",
            headers.join("\r\n")
        ))
    };
    let upgrade = |headers: &[&str]| upgrade_at(wire::SCRIPT, headers);

    let page = server.http("GET / HTTP/1.1");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(!page.to_ascii_lowercase().contains("set-cookie"), "{page}");
    assert!(page.contains("frame-ancestors 'none'"), "{page}");
    for refused in [
        upgrade(&[&ours]),
        upgrade(&[&ours, &protocol("wrong")]),
        upgrade(&[&ours, &format!("Cookie: rho-ui-token={}", server.token)]),
    ] {
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
    }
    for path in [wire::SOCKET, wire::STATE, wire::PULSE] {
        let refused = upgrade_at(path, &[&ours, &protocol("wrong")]);
        assert!(refused.starts_with("HTTP/1.1 401"), "{path}: {refused}");
    }
    let elsewhere = upgrade(&["Origin: http://127.0.0.1:1", &protocol(&server.token)]);
    assert!(elsewhere.starts_with("HTTP/1.1 403"), "{elsewhere}");
    let accepted = upgrade(&[&ours, &protocol(&server.token)]);
    assert!(accepted.starts_with("HTTP/1.1 101"), "{accepted}");
    assert!(
        accepted
            .to_ascii_lowercase()
            .contains(&protocol(&server.token).to_ascii_lowercase()),
        "{accepted}"
    );

    for token in ["wrong", ""] {
        let target = ServerTarget::new(format!("http://{}", server.address), token);
        let refused = block_on(Daemon::connect(DaemonTarget::Server(target)))
            .map(|_| ())
            .expect_err("the server refuses the token");
        assert_eq!(refused.redial(), Redial::Cut, "{refused:?}");
    }
    // A browser doesn't say that a WebSocket was refused, so a page asks.
    let asked = |token: &str| {
        server.http(&format!(
            "HEAD /pulse HTTP/1.1\r\nAuthorization: Bearer {token}"
        ))
    };
    assert!(asked("wrong").starts_with("HTTP/1.1 401"));
    assert!(!asked(&server.token).starts_with("HTTP/1.1 401"));
    // The page tries a server that is away again, and one that refused it
    // only when asked.
    let target = DaemonTarget::Server(server.target());
    drop(server);
    let away = block_on(Daemon::connect(target))
        .map(|_| ())
        .expect_err("the server is gone");
    assert_eq!(away.redial(), Redial::Again, "{away:?}");
}

/// The page a sign-in's browser comes back to needs no token, as the browser
/// brings none, so it is the same for everyone: nothing of the address,
/// which holds a code, comes back in it. No other site can frame it, and
/// neither a cache nor another site learns its address.
#[test]
fn the_page_a_sign_in_comes_back_to_repeats_nothing() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let server = Server::start(dir.path());
    let get = |target: &str| server.http_whole(&format!("GET {target} HTTP/1.1"));
    let page = get("/oauth/callback?code=the-code&state=the-state");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    for secret in ["the-code", "the-state", &server.token] {
        assert!(!page.contains(secret), "{page}");
    }
    for answer in [&page, &get("/oauth/return.js")] {
        for header in [
            "content-security-policy: default-src 'none'; script-src 'self'; ",
            "frame-ancestors 'none'",
            "x-frame-options: DENY",
            "x-content-type-options: nosniff",
            "referrer-policy: no-referrer",
            "cache-control: no-store",
        ] {
            assert!(answer.contains(header), "{header} in {answer}");
        }
    }
    let posted = server.http("POST /oauth/callback HTTP/1.1\r\nContent-Length: 0");
    assert!(posted.starts_with("HTTP/1.1 405"), "{posted}");
}

/// How long a download may take to begin or end before a test fails: a
/// tripwire, as either takes milliseconds.
const DOWNLOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// A server that goes silent with nothing closed, as the network under a
/// page does while a laptop sleeps, stalls the page's connection, and
/// flows again once it answers. A guest page it was downloading there ends
/// with it, as nothing says whether that download's own WebSocket recovers.
#[test]
fn a_server_that_goes_silent_stalls_the_connection_until_it_answers() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script {
        guest: Some(Err("no pack")),
        ..Script::default()
    });
    install_rho(&home, &fake);
    fake.set_rho_home(&home.join(".rho"));
    std::fs::create_dir(home.join("bin")).expect("the machine's programs");
    // A download that says it began, and goes on until told to end.
    write_program(
        &home.join("bin/curl"),
        "#!/bin/sh\necho >\"$HOME/began\"\nread -r _ <\"$HOME/gate\"\nexit 22\n",
    );
    let (began, gate) = (home.join("began"), home.join("gate"));
    let made = Command::new("mkfifo").args([&began, &gate]).status();
    assert!(made.is_ok_and(|status| status.success()), "mkfifo");
    let server = Server::start(&home);
    let signal = |signal: &str| {
        let sent = Command::new("kill")
            .args([signal, &server.child.id().to_string()])
            .status();
        assert!(sent.is_ok_and(|status| status.success()), "kill {signal}");
    };
    let (daemon, mut events) =
        block_on(Daemon::connect(DaemonTarget::Server(server.target()))).expect("connects");
    let asked = daemon.clone();
    let (tell, told) = std::sync::mpsc::channel();
    let started = tell.clone();
    std::thread::spawn(move || {
        let ended = block_on(asked.prepare_guest(&GuestPackSource::Newest, || ()));
        let _ = tell.send(Some(ended));
    });
    std::thread::spawn(move || {
        std::fs::read(began).expect("the download begins");
        let _ = started.send(None);
    });
    let next = || told.recv_timeout(DOWNLOAD_WAIT).expect("the download");
    let early = next();
    assert!(early.is_none(), "it ended before it began: {early:?}");
    signal("-STOP");
    let stalled = |event: &DaemonEvent| matches!(event, DaemonEvent::Stalled { .. });
    let flowing = |event: &DaemonEvent| matches!(event, DaemonEvent::Flowing);
    block_on(until(&mut events, stalled));
    signal("-CONT");
    block_on(until(&mut events, flowing));
    // One that waited on ends too, and otherwise.
    std::fs::write(gate, "\n").expect("the download ends");
    let ended = next();
    assert!(
        matches!(ended, Some(Err(GuestPackError::Interrupted(_)))),
        "{ended:?}"
    );
    drop(daemon);
}

/// Waits for the event `wanted` finds.
async fn until(events: &mut DaemonEvents, wanted: impl Fn(&DaemonEvent) -> bool) {
    while !wanted(&events.recv().await.expect("the connection stays")) {}
}

/// A TCP proxy between a page and its server, whose links the test breaks.
struct Proxy {
    address: String,
    /// The server it leads to.
    to: Arc<Mutex<String>>,
    links: Arc<Mutex<Vec<ProxyLink>>>,
}

struct ProxyLink {
    page: TcpStream,
    server: TcpStream,
    gate: Arc<Gate>,
    /// Holds what the server answers.
    answers: Arc<Gate>,
    pumps: [std::thread::JoinHandle<()>; 2],
}

/// Holds what goes one way over a link.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
struct GateState {
    held: bool,
    /// Whether something waits to go through.
    waiting: bool,
}

impl Gate {
    fn pass(&self) {
        let mut state = self.state.lock().expect("the gate");
        state.waiting = true;
        self.changed.notify_all();
        let mut state = self
            .changed
            .wait_while(state, |state| state.held)
            .expect("the gate");
        state.waiting = false;
    }

    fn close(&self) {
        self.state.lock().expect("the gate").held = true;
    }

    fn open(&self) {
        self.state.lock().expect("the gate").held = false;
        self.changed.notify_all();
    }

    fn wait_for_something(&self) {
        let state = self.state.lock().expect("the gate");
        let waiting = self.changed.wait_while(state, |state| !state.waiting);
        drop(waiting.expect("the gate"));
    }
}

/// Passes on what comes `from` one side `to` the other, through `gate`,
/// then ends that as `end` says.
fn pump(mut from: TcpStream, mut to: TcpStream, gate: &Gate, end: Shutdown) {
    let mut bytes = vec![0; 64 * 1024];
    while let Ok(read @ 1..) = from.read(&mut bytes) {
        gate.pass();
        if to.write_all(&bytes[..read]).is_err() {
            break;
        }
    }
    let _ = to.shutdown(end);
}

impl Proxy {
    fn start(to: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let address = listener.local_addr().expect("an address").to_string();
        let links: Arc<Mutex<Vec<ProxyLink>>> = Arc::default();
        let accepted = Arc::clone(&links);
        let to = Arc::new(Mutex::new(to));
        let leads_to = Arc::clone(&to);
        std::thread::spawn(move || {
            for page in listener.incoming().map_while(Result::ok) {
                let Ok(server) = TcpStream::connect(&*leads_to.lock().expect("the server")) else {
                    return;
                };
                let clone = |stream: &TcpStream| stream.try_clone().expect("a clone");
                let (gate, answers) = (Arc::new(Gate::default()), Arc::new(Gate::default()));
                // Until it is recorded, nothing goes through it.
                let mut links = accepted.lock().expect("links");
                let (from, to, passes) = (clone(&page), clone(&server), Arc::clone(&gate));
                let up = std::thread::spawn(move || pump(from, to, &passes, Shutdown::Write));
                let (from, to, passes) = (clone(&server), clone(&page), Arc::clone(&answers));
                let down = std::thread::spawn(move || pump(from, to, &passes, Shutdown::Both));
                links.push(ProxyLink {
                    page,
                    server,
                    gate,
                    answers,
                    pumps: [up, down],
                });
            }
        });
        Self { address, to, links }
    }

    /// Leads new links to the server at `address`.
    fn lead_to(&self, address: &str) {
        address.clone_into(&mut self.to.lock().expect("the server"));
    }

    fn take(&self) -> Vec<ProxyLink> {
        self.links.lock().expect("links").drain(..).collect()
    }

    /// Breaks every link open now.
    fn cut(&self) {
        self.cut_during(|| ());
    }

    /// Breaks every link open now, and lets nothing through a new one until
    /// `meanwhile` is done.
    fn cut_during(&self, meanwhile: impl FnOnce()) {
        let mut links = self.links.lock().expect("links");
        for link in links.drain(..) {
            let _ = link.page.shutdown(Shutdown::Both);
            let _ = link.server.shutdown(Shutdown::Both);
        }
        meanwhile();
    }
}

/// A change made after the page's connection for its state went is saved
/// over a new one, and so is one made just before, which may have been
/// lost with it. Of the settings, only what the page changed: the file may
/// have changed on the server's machine meanwhile.
#[test]
fn changes_made_while_the_connection_is_gone_are_saved() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let settings = home.join(".config/rho-ui/settings");
    std::fs::create_dir_all(settings.parent().expect("a folder")).expect("a config folder");
    std::fs::write(&settings, "appearance = light\nmachine.box.ssh = box\n").expect("settings");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token);

    let shared = block_on(target.open_state()).expect("the state loads");
    // The file leaves out what is as by default; the page has it all.
    let mut was = "appearance = light\nui_scale = 100\nmachine.box.ssh = box\n".to_owned();
    let write = |key: &str| {
        shared.writer.write(StateWrite::Sql {
            sql: format!("INSERT INTO kv (key, value) VALUES ('{key}', 'yes')"),
        });
    };
    write("before");
    proxy.cut();
    let elsewhere =
        "appearance = light\nui_scale = 110\nmachine.box.ssh = box\nmachine.box.icon = server\n";
    std::fs::write(&settings, elsewhere).expect("settings");
    write("after");
    // The page removes the machine, whose new icon alone would keep it. Its
    // second write goes once it is back, from the settings it had.
    for font in ["Inter", "Lato"] {
        let text = format!("appearance = dark\nui_scale = 100\nui_font = {font}\n");
        shared.writer.write(StateWrite::Settings {
            was: Some(std::mem::replace(&mut was, text.clone())),
            text,
            number: 0,
            trust_offs: 0,
        });
    }
    drop(shared.writer);
    block_on(shared.done.wait());

    let db = rusqlite::Connection::open(home.join(".local/state/rho-ui/state.sqlite3"))
        .expect("the state database");
    let saved: i64 = db
        .query_row(
            "SELECT count(*) FROM kv WHERE key IN ('before', 'after')",
            [],
            |row| row.get(0),
        )
        .expect("the rows read");
    assert_eq!(saved, 2);
    assert_eq!(
        std::fs::read_to_string(&settings).expect("the settings read"),
        "appearance = dark\nui_scale = 110\nui_font = Lato\n"
    );
}

/// What a page sent just before its connection went may reach the server
/// after the page came back and sent newer changes: it is then too old to
/// apply.
#[test]
fn a_late_change_from_a_lost_connection_undoes_no_newer_one() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token);

    let shared = block_on(target.open_state()).expect("the state loads");
    let write = |value: &str| {
        shared.writer.write(StateWrite::Sql {
            sql: format!("INSERT OR REPLACE INTO kv (key, value) VALUES ('size', '{value}')"),
        });
    };
    let lost = proxy.take().pop().expect("the page's connection");
    lost.gate.close();
    write("old");
    lost.gate.wait_for_something();
    let _ = lost.page.shutdown(Shutdown::Both);
    write("new");
    drop(shared.writer);
    block_on(shared.done.wait());
    lost.gate.open();
    for pump in lost.pumps {
        pump.join().expect("the late change went through");
    }

    let db = rusqlite::Connection::open(home.join(".local/state/rho-ui/state.sqlite3"))
        .expect("the state database");
    let size: String = db
        .query_row("SELECT value FROM kv WHERE key = 'size'", [], |row| {
            row.get(0)
        })
        .expect("the row reads");
    assert_eq!(size, "new");
}

/// A browser that has the page asks about it on every load, and is sent it
/// again only once it has changed: a reload costs next to nothing, and
/// never runs an older build's files.
#[test]
fn a_file_is_sent_again_only_once_it_changed() {
    let home = tempfile::tempdir().expect("a home");
    let server = Server::start(home.path());
    let header = |response: &str, name: &str| {
        let mut lines = response.lines().filter_map(|line| line.split_once(": "));
        lines
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_owned())
    };
    let first = server.http("GET / HTTP/1.1");
    assert_eq!(
        header(&first, "cache-control").as_deref(),
        Some("no-cache"),
        "{first}"
    );
    let tag = header(&first, "etag").expect("a tag");

    // As a browser asks, and through a proxy that packs the page anew.
    for known in [tag.clone(), format!("\"other\", W/{tag}")] {
        let again = server.http(&format!("GET / HTTP/1.1\r\nIf-None-Match: {known}"));
        assert!(again.starts_with("HTTP/1.1 304"), "{known}: {again}");
        assert_eq!(header(&again, "etag").as_ref(), Some(&tag), "{again}");
    }

    // As long as the old one, and as old: a build may set its files' times.
    let page = home.path().join("web/index.html");
    let written = std::fs::metadata(&page).and_then(|page| page.modified());
    std::fs::write(&page, "<p>rho-UI</p>").expect("a page");
    std::fs::File::options()
        .write(true)
        .open(&page)
        .and_then(|page| page.set_modified(written?))
        .expect("the old time");
    let changed = server.http(&format!("GET / HTTP/1.1\r\nIf-None-Match: {tag}"));
    assert!(changed.starts_with("HTTP/1.1 200"), "{changed}");
    assert_ne!(header(&changed, "etag"), Some(tag), "{changed}");
}

/// The page shares the desktop app's settings file and state database on
/// the server's machine: it loads them as they are, and what it writes
/// back is in both files once the server has applied it.
#[test]
fn the_page_shares_the_desktop_apps_settings_and_state() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let config = home.join(".config/rho-ui");
    std::fs::create_dir_all(&config).expect("a config folder");
    std::fs::write(config.join("settings"), "appearance = light\n").expect("settings");
    let server = Server::start(&home);

    let shared = block_on(server.target().open_state()).expect("the state loads");
    assert_eq!(
        shared.settings,
        SettingsFile::Text {
            text: "appearance = light\n".to_owned()
        }
    );
    let mut copy = rusqlite::Connection::open_in_memory().expect("SQLite in memory");
    copy.deserialize_read_exact(
        rusqlite::MAIN_DB,
        shared.database.as_slice(),
        shared.database.len(),
        false,
    )
    .expect("the image loads");
    let tables: i64 = copy
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'kv'",
            [],
            |row| row.get(0),
        )
        .expect("the schema reads");
    assert_eq!(tables, 1);

    shared.writer.write(StateWrite::Sql {
        sql: "INSERT INTO kv (key, value) VALUES ('from-page', 'yes')".to_owned(),
    });
    shared
        .writer
        .write(settings("appearance = light\n", "appearance = dark\n"));
    drop(shared.writer);
    block_on(shared.done.wait());

    let settings = std::fs::read_to_string(config.join("settings")).expect("settings");
    assert_eq!(settings, "appearance = dark\n");
    let db = rusqlite::Connection::open(home.join(".local/state/rho-ui/state.sqlite3"))
        .expect("the state database");
    let value: String = db
        .query_row("SELECT value FROM kv WHERE key = 'from-page'", [], |row| {
            row.get(0)
        })
        .expect("the page's row");
    assert_eq!(value, "yes");
}

/// Through `rho-ui serve`, a client reaches a remote machine that the
/// server reaches over ssh, as the desktop app on its machine would: the
/// daemon there, and scripts there, which fail in their own words. Every
/// script and the daemon's socket share one ssh connection, as on the
/// desktop: a sign-in is one a key agent such as 1Password's would ask the
/// user to approve. `fake_sshd` plays the remote machine, and the
/// server's ssh config, which its `ssh -G` reads, names it.
#[test]
fn a_remote_machine_through_the_server_runs_sessions_and_scripts_there() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let remote = dir.path().join("remote");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&remote, &fake);
    let sshd = FakeSshd::start(&remote);
    std::fs::create_dir_all(home.join(".ssh")).expect("an ssh folder");
    std::fs::create_dir_all(home.join("bin")).expect("a bin folder");
    std::fs::write(
        home.join(".ssh/config"),
        format!(
            "Host workstation\n  HostName 127.0.0.1\n  Port {}\n  User tester\n  \
             IdentityFile {}\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
             UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n",
            sshd.port(),
            sshd.key_file(ClientKey::Accepted).display(),
            sshd.known_hosts(HostKey::Known).display(),
        ),
    )
    .expect("an ssh config");
    // ssh reads the config in the home the system says, not `$HOME`.
    write_program(
        &home.join("bin/ssh"),
        "#!/bin/sh\nexec /usr/bin/ssh -F \"$HOME/.ssh/config\" \"$@\"\n",
    );
    let server = Server::start(&home);

    block_on(async {
        let target = server.target().with_machine("workstation");
        let (daemon, _events) = Daemon::connect(DaemonTarget::Server(target))
            .await
            .expect("the fake daemon answers through the server and ssh");
        assert_eq!(daemon.info().home(), Some(remote.as_path()));
        let link = daemon.link().expect("the server's link");
        let printed = link
            .run_script(r#"printf '%s' "$HOME""#, &[""; 0])
            .await
            .expect("a script runs on the remote machine");
        assert_eq!(printed, remote.as_os_str().as_bytes());
        let failed = link
            .run_script("echo 'no such thing' >&2; exit 3", &[""; 0])
            .await
            .expect_err("a failing script");
        assert!(
            failed.to_string().ends_with("failed: no such thing"),
            "{failed}"
        );

        daemon
            .new_session(&remote, &[], Checkout::Local, OpenWith::on(Runtime::Rho))
            .await
            .expect("a new session on the remote machine");
    });
    assert_eq!(
        sshd.sign_ins(),
        1,
        "one connection for the daemon and scripts"
    );
}

/// Updating rho through `rho-ui serve` has the daemon there do it, saying
/// how it goes. Without the server's key, as a guest's page is, nothing is
/// updated: neither the daemon nor `rho` is asked.
#[test]
fn an_update_through_the_server_goes_through_the_daemon_and_needs_the_key() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let rho = home.join(".local/bin/rho");
    let program = std::fs::read_to_string(&rho).expect("the fake rho");
    let logs = program.replacen('\n', "\necho \"$*\" >> \"$HOME/rho-runs\"\n", 1);
    write_program(&rho, &logs);
    let runs = || std::fs::read_to_string(home.join("rho-runs")).unwrap_or_default();
    fake.answer_updates(FakeUpdate::installs("99.0.0", &["Downloading rho"]));
    let server = Server::start(&home);
    let update = |target: ServerTarget| {
        let (progress, said) = mpsc::unbounded();
        let updated = block_on(RhoInstall::Server(target).update(progress));
        (updated, block_on(said.collect::<Vec<_>>()))
    };

    for token in ["", "wrong"] {
        let guest = ServerTarget::new(format!("http://{}", server.address), token);
        let (refused, said) = update(guest);
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(said, []);
    }
    assert_eq!((fake.updates(), runs()), (0, String::new()));

    let (updated, said) = update(server.target());
    let to = "99.0.0".to_owned();
    assert_eq!(
        updated,
        Ok(Some(DaemonUpdate::Installed { to, waiting_for: 0 }))
    );
    assert_eq!(said, [UpdateProgress::Said("Downloading rho".to_owned())]);
    assert_eq!(runs(), "daemon status --json\n", "rho update never ran");
}

/// An update through the server ends once the page's heartbeat does, as
/// when the network went: the daemon's own WebSocket, on which nothing is
/// sent meanwhile, may never hear of it.
#[test]
fn an_update_whose_heartbeat_ends_ends() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    fake.hold(Answers::Updates);
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let (progress, mut said) = mpsc::unbounded();
    fake.answer_updates(FakeUpdate::installs("99.0.0", &["Downloading rho"]));
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tell.send(block_on(RhoInstall::Server(target).update(progress)));
    });
    assert!(block_on(said.next()).is_some(), "the update is under way");
    // The heartbeat's is the first.
    let links = proxy.take();
    let _ = links[0].page.shutdown(Shutdown::Both);
    let ended = told.recv_timeout(DOWNLOAD_WAIT).expect("the update ends");
    assert!(ended.is_err(), "{ended:?}");
}

/// A settings file that exists but can't be read, as one with bytes that
/// aren't UTF-8, reaches the page as unreadable, and what the page saves
/// never writes over it, as the desktop app never does.
#[test]
fn a_settings_file_the_server_cant_read_is_never_written_over() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let config = home.join(".config/rho-ui");
    std::fs::create_dir_all(&config).expect("a config folder");
    let unreadable = b"appearance = light\nui_font = \xff\n";
    std::fs::write(config.join("settings"), unreadable).expect("settings");
    let server = Server::start(&home);

    let shared = block_on(server.target().open_state()).expect("the state loads");
    assert!(
        matches!(&shared.settings, SettingsFile::Unreadable { why } if why.contains("settings")),
        "{:?}",
        shared.settings
    );
    // As a page from before 0.27 writes them, whole, then as one does now.
    for was in [None, Some("appearance = light\n".to_owned())] {
        shared.writer.write(StateWrite::Settings {
            was,
            text: "appearance = dark\n".to_owned(),
            number: 0,
            trust_offs: 0,
        });
    }
    drop(shared.writer);
    block_on(shared.done.wait());
    let settings = std::fs::read(config.join("settings")).expect("settings");
    assert_eq!(settings, unreadable);
}

/// A page's change of its settings, from `was` to `text`.
fn settings(was: &str, text: &str) -> StateWrite {
    StateWrite::Settings {
        was: Some(was.to_owned()),
        text: text.to_owned(),
        number: 0,
        trust_offs: 0,
    }
}

/// Waits until `page` hears that the settings file says `text`, and returns
/// how many of its own changes that has.
fn hears(page: &mut SharedState, text: &str) -> u64 {
    block_on(async {
        loop {
            match page.news.next().await.expect("news of the settings") {
                SharedNews::Settings { text: now, writes } if now == text => break writes,
                SharedNews::Settings { .. } | SharedNews::HookTrust | SharedNews::Themes(_) => {}
                other => panic!("no other news: {other:?}"),
            }
        }
    })
}

/// A theme one page adds is a file in the server's folder, and every page
/// hears of it. One that is refused says why, and another app's edit reaches
/// the pages too, also one whose connection was away.
#[test]
fn a_theme_one_page_adds_reaches_every_page() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let folder = home.join(".config/rho-ui/themes");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let mut pages = [proxied, server.target()]
        .map(|target| block_on(target.open_state()).expect("the state loads"));
    assert_eq!(pages[0].themes_folder.as_deref(), folder.to_str());

    let ink = r##"{"themes": [{"name": "Ink", "colors": {"background": "#14161c"}}]}"##;
    let themes = |text: &str| {
        SharedNews::Themes(vec![wire::ThemeFile {
            name: "ink.json".to_owned(),
            text: text.to_owned(),
            unreadable: None,
        }])
    };
    let add = |text: &str| block_on(pages[0].writer.add_theme(text.to_owned()));
    assert_eq!(add(ink), Ok(()));
    let refused = add(&format!("{ink} "));
    assert!(refused.is_err(), "its name is taken");
    for page in &mut pages {
        // A look may come while the file is written.
        while block_on(page.news.next()).expect("news of it") != themes(ink) {}
    }

    // As one from a tool that gives every file the same time.
    let ink_file = folder.join("ink.json");
    let time = std::fs::metadata(&ink_file).and_then(|file| file.modified());
    let edited = ink.replace("14161c", "1b2a3a");
    std::fs::write(&ink_file, &edited).expect("an edit");
    let file = std::fs::File::open(&ink_file).expect("the file");
    file.set_modified(time.expect("its time"))
        .expect("set back");
    for page in &mut pages {
        // A look may come while the file is written.
        while block_on(page.news.next()).expect("news of the edit") != themes(&edited) {}
    }

    // One made while a page's connection was away is all it hears.
    let last = ink.replace("14161c", "2c1b3a");
    proxy.cut_during(|| std::fs::write(&ink_file, &last).expect("an edit"));
    let news = block_on(pages[0].news.next()).expect("news of the last edit");
    assert_eq!(news, themes(&last));
}

/// On a slow link the settings don't wait for all the themes that changed,
/// only for the one on its way. A page that comes back is sent only those it
/// lacks, and hears which are gone.
#[test]
fn settings_go_between_themes_and_a_page_keeps_those_it_has() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let config = home.join(".config/rho-ui");
    std::fs::create_dir_all(&config).expect("a config folder");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let mut page = block_on(proxied.open_state()).expect("the state loads");
    let file = |name: &str| wire::ThemeFile {
        name: format!("{name}.json"),
        text: format!(r#"{{"themes": [{{"name": "{name}"}}]}}"#),
        unreadable: None,
    };
    let (a, b, c) = (file("a"), file("b"), file("c"));
    let write = |folder: &Path, file: &wire::ThemeFile| {
        std::fs::write(folder.join(&file.name), &file.text).expect("a theme");
    };

    let [link] = &proxy.take()[..] else {
        panic!("the page has one connection");
    };
    link.gate.close();
    let made = dir.path().join("made");
    std::fs::create_dir(&made).expect("a folder");
    write(&made, &a);
    write(&made, &b);
    std::fs::rename(&made, config.join("themes")).expect("both at once");
    let themes = |files: &[&wire::ThemeFile]| {
        Some(SharedNews::Themes(files.iter().copied().cloned().collect()))
    };
    assert_eq!(block_on(page.news.next()), themes(&[&a]));
    let text = "ui_scale = 110\n".to_owned();
    std::fs::write(config.join("settings"), &text).expect("the settings");
    let settings = || {
        Some(SharedNews::Settings {
            text: text.clone(),
            writes: 0,
        })
    };
    assert_eq!(block_on(page.news.next()), settings());
    link.gate.open();
    assert_eq!(block_on(page.news.next()), themes(&[&a, &b]));

    proxy.cut_during(|| {
        let _ = link.page.shutdown(Shutdown::Both);
        let _ = link.server.shutdown(Shutdown::Both);
        let folder = config.join("themes");
        std::fs::remove_file(folder.join(&a.name)).expect("one goes");
        write(&folder, &c);
    });
    assert_eq!(block_on(page.news.next()), settings(), "said to all");
    assert_eq!(block_on(page.news.next()), themes(&[&a, &b, &c]));
    assert_eq!(block_on(page.news.next()), themes(&[&b, &c]));

    // One edited, then gone before its turn.
    let [link] = &proxy.take()[..] else {
        panic!("the page has one connection");
    };
    link.gate.close();
    let edited = |file: &wire::ThemeFile| wire::ThemeFile {
        text: format!("{} ", file.text),
        ..file.clone()
    };
    let later = edited(&b);
    for file in [&later, &edited(&c)] {
        write(dir.path(), file);
        let to = config.join("themes").join(&file.name);
        std::fs::rename(dir.path().join(&file.name), to).expect("an edit");
    }
    assert_eq!(block_on(page.news.next()), themes(&[&c, &later]));
    std::fs::remove_file(config.join("themes").join(&c.name)).expect("it goes");
    link.gate.open();
    assert_eq!(block_on(page.news.next()), themes(&[&later]));
}

/// Trust in projects' hooks that a person turned off stays off, though a
/// page opened before that still has it on: when that page changes something
/// else, also over a new connection, when it sends again a change whose
/// answer it lost, and when a page of an older version writes the file.
#[test]
fn trust_once_turned_off_stays_off_whatever_an_older_page_changes() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("a config folder");
    let on = |scale: u32| {
        format!(
            "ui_scale = {scale}\nlocal.trust_project_hooks = true\nmachine.box.ssh = box\n\
             machine.box.trust_project_hooks = true\n"
        )
    };
    let off = |scale: u32| format!("ui_scale = {scale}\nmachine.box.ssh = box\n");
    std::fs::write(&file, on(100)).expect("settings");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let open = |target: ServerTarget| block_on(target.open_state()).expect("the state loads");
    let mut old = open(proxied);
    let mut other = open(server.target());

    other.writer.write(settings(&on(100), &off(100)));
    hears(&mut other, &off(100));
    old.writer.write(settings(&on(100), &on(110)));
    hears(&mut old, &off(110));
    proxy.cut();
    old.writer.write(settings(&on(110), &on(125)));
    hears(&mut old, &off(125));

    // A person turns it on in the old page, whose connection goes before
    // it hears that this was saved, and off again in the other.
    let lost = proxy.take().pop().expect("the page's connection");
    lost.answers.close();
    old.writer.write(settings(&off(125), &on(125)));
    hears(&mut other, "ui_scale = 125\nmachine.box.ssh = box\nmachine.box.trust_project_hooks = true\nlocal.trust_project_hooks = true\n");
    other.writer.write(settings(&on(125), &off(125)));
    hears(&mut other, &off(125));
    let _ = lost.page.shutdown(Shutdown::Both);
    let _ = lost.server.shutdown(Shutdown::Both);
    lost.answers.open();
    old.writer.write(settings(&on(125), &on(150)));
    hears(&mut old, &off(150));

    // One from before 0.27 doesn't know the setting, so a line of it can
    // only come from a machine's name with a line break in it.
    other.writer.write(StateWrite::Settings {
        was: None,
        text: "ui_scale = 90\nlocal.trust_project_hooks = true\n".to_owned(),
        number: 0,
        trust_offs: 0,
    });
    hears(&mut old, "ui_scale = 90\n");
    let reloaded = open(server.target());
    assert_eq!(
        reloaded.settings,
        SettingsFile::Text {
            text: "ui_scale = 90\n".to_owned()
        }
    );
}

/// Trust in projects' hooks that a person turned on in a page whose network
/// then stalled comes late, over the same connection: if it was turned off
/// elsewhere since, it stays off, and the page hears so. Turned on again
/// there, it is on. The page's own off and on, faster than the server
/// answers, count in order.
#[test]
fn a_late_on_loses_to_a_newer_off() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("a config folder");
    let on = |scale: u32| format!("ui_scale = {scale}\nlocal.trust_project_hooks = true\n");
    let off = |scale: u32| format!("ui_scale = {scale}\n");
    std::fs::write(&file, off(100)).expect("settings");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let mut page = block_on(proxied.open_state()).expect("the state loads");
    let mut other = block_on(server.target().open_state()).expect("the state loads");

    let stalled = proxy.take().pop().expect("the page's connection");
    stalled.gate.close();
    stalled.answers.close();
    page.writer.write(settings(&off(100), &on(110)));
    other.writer.write(settings(&off(100), &on(100)));
    other.writer.write(settings(&on(100), &off(100)));
    hears(&mut other, &off(100));
    stalled.gate.open();
    stalled.answers.open();
    hears(&mut page, &off(110));

    page.writer.write(settings(&off(110), &on(110)));
    hears(&mut page, &on(110));
    page.writer.write(settings(&on(110), &off(110)));
    page.writer.write(settings(&off(110), &on(125)));
    hears(&mut page, &on(125));
}

/// Two pages open on the same settings each save only what changed in them,
/// though neither had heard of the other's change, and then both hear of
/// the file as it is.
#[test]
fn two_pages_keep_each_others_settings_and_hear_of_them() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("a config folder");
    let before = "appearance = dark\nui_scale = 100\nfrom_later = yes\n";
    std::fs::write(&file, before).expect("settings");
    let server = Server::start(&home);

    let mut pages: Vec<_> = (0..2)
        .map(|_| block_on(server.target().open_state()).expect("the state loads"))
        .collect();
    let loaded = "appearance = dark\nui_scale = 100\n";
    let changes = [
        loaded.replace("dark", "light"),
        format!("{loaded}machine.box.ssh = box\n"),
    ];
    for (page, now) in pages.iter().zip(&changes) {
        page.writer.write(settings(loaded, now));
    }
    let after = "appearance = light\nui_scale = 100\nfrom_later = yes\nmachine.box.ssh = box\n";
    for page in &mut pages {
        let heard = hears(page, after);
        assert_eq!(heard, 1, "with the page's own change");
        assert!(!page.writer.wrote_since(heard));
    }
    assert_eq!(std::fs::read_to_string(&file).expect("settings"), after);
}

/// Trust in projects' hooks that the desktop app turns off is gone in an
/// open page too, though a change of its own that didn't save keeps other
/// news from it; and so when the settings file is deleted or can't be read.
#[test]
fn a_page_trusts_projects_hooks_only_while_the_settings_file_does() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    let blocked = file.with_extension("tmp");
    std::fs::create_dir_all(&blocked).expect("a folder in the way");
    let trust = "local.trust_project_hooks = true\nmachine.box.ssh = box\n\
                 machine.box.trust_project_hooks = true\n";
    let trusting = format!("ui_scale = 100\n{trust}");
    std::fs::write(&file, &trusting).expect("settings");
    let server = Server::start(&home);
    let mut page = block_on(server.target().open_state()).expect("the state loads");
    assert_eq!(page.writer.hook_trust().as_deref(), Some(trust));

    let larger = trusting.replace("100", "125");
    page.writer.write(settings(&trusting, &larger));
    assert_eq!(page.writer.settled_hook_trust(), None, "it may change it");
    while !matches!(
        block_on(page.news.next()).expect("news of the write"),
        SharedNews::Unsaved(Some(_))
    ) {}
    let mut hears_trust = |lines: &str| {
        while page.writer.settled_hook_trust().as_deref() != Some(lines) {
            block_on(page.news.next()).expect("news of the trust");
        }
    };
    std::fs::write(&file, "ui_scale = 100\nmachine.box.ssh = box\n").expect("turned off");
    hears_trust("");
    std::fs::write(&file, &trusting).expect("turned on");
    hears_trust(trust);
    std::fs::remove_file(&file).expect("the settings file");
    hears_trust("");
    std::fs::write(&file, &trusting).expect("turned on");
    hears_trust(trust);
    std::fs::write(&file, b"\xff").expect("a file that can't be read");
    hears_trust("");
}

/// Trust in projects' hooks that a page turns on counts there only once
/// the server saved it.
#[test]
fn a_page_trusts_projects_hooks_only_once_that_is_saved() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    let blocked = file.with_extension("tmp");
    std::fs::create_dir_all(&blocked).expect("a folder in the way");
    let off = "ui_scale = 100\n";
    let trust = "local.trust_project_hooks = true\n";
    let on = format!("{off}{trust}");
    std::fs::write(&file, off).expect("settings");
    let server = Server::start(&home);
    let mut page = block_on(server.target().open_state()).expect("the state loads");
    page.writer.write(settings(off, &on));
    assert_eq!(page.writer.hook_trust().as_deref(), Some(""), "unanswered");
    while !matches!(
        block_on(page.news.next()).expect("news of the write"),
        SharedNews::Unsaved(Some(_))
    ) {}
    assert_eq!(page.writer.hook_trust().as_deref(), Some(""), "not saved");
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    page.writer.write(settings(off, &on));
    while page.writer.hook_trust().as_deref() != Some(trust) {
        block_on(page.news.next()).expect("news of the trust");
    }
    assert_eq!(std::fs::read_to_string(&file).expect("settings"), on);
}

/// A page is told why the server couldn't save its settings, and hears
/// nothing that would undo them there meanwhile. The next change that saves
/// brings them along, and the page is told that too.
#[test]
fn a_page_is_told_when_its_settings_are_not_saved() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    // Where a write puts its text before it renames it into place.
    let blocked = file.with_extension("tmp");
    std::fs::create_dir_all(&blocked).expect("a folder in the way");
    let loaded = "appearance = dark\nui_scale = 100\n";
    std::fs::write(&file, loaded).expect("settings");
    let server = Server::start(&home);

    let mut page = block_on(server.target().open_state()).expect("the state loads");
    let light = loaded.replace("dark", "light");
    page.writer.write(settings(loaded, &light));
    let news = block_on(page.news.next()).expect("news of the write");
    assert!(
        matches!(&news, SharedNews::Unsaved(Some(why)) if why.starts_with("couldn't write ")),
        "{news:?}"
    );
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    let larger = light.replace("100", "125");
    page.writer.write(settings(&light, &larger));
    assert_eq!(
        block_on(page.news.next()),
        Some(SharedNews::Unsaved(None)),
        "and nothing before that"
    );
    assert_eq!(std::fs::read_to_string(&file).expect("settings"), larger);
}

/// A page whose new connection the server refuses, as one that restarted
/// does, is told that what it changed isn't saved, and any later change
/// says so at once.
#[test]
fn a_page_the_server_refused_is_told_that_nothing_is_saved() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token);
    let mut page = block_on(target.open_state()).expect("the state loads");
    let restarted = Server::start(&home);
    proxy.lead_to(&restarted.address);
    proxy.cut_during(|| {
        let change = settings("ui_scale = 100\n", "ui_scale = 110\n");
        assert!(page.writer.write(change), "it tries to connect again");
    });
    let told = block_on(page.news.next());
    let nothing_saved = SharedNews::Unsaved(Some(NO_SERVER.to_owned()));
    assert_eq!(told, Some(nothing_saved));
    block_on(page.done.wait());
    assert!(!page
        .writer
        .write(settings("ui_scale = 110\n", "ui_scale = 90\n")));
}
