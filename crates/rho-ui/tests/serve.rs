//! `rho-ui serve`, run as the command, reached as rho-ui's web build reaches
//! it. Its home is a temporary one that plays the server's machine, with a
//! `rho` whose `daemon status --json` names a fake daemon's socket.
#![cfg(unix)]

use std::{
    ffi::OsStr,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{Shutdown, TcpListener, TcpStream},
    os::unix::{ffi::OsStrExt as _, net::UnixListener},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, Command, Stdio},
    sync::{Arc, Condvar, Mutex},
};

use futures::{channel::mpsc, executor::block_on, StreamExt as _};
use rho_ui_core::{
    fake_daemon::{write_program, Answers, FakeDaemon, FakeUpdate, Script},
    fake_sshd::{ClientKey, FakeSshd, HostKey},
    server::{
        wire::{
            self, Check, Holds, RestartState, SettingsFile, StateWrite, UpdateAsk, UpdateStatus,
        },
        NoUpdate, ServerUpdate, SharedNews, SharedState, NO_SERVER,
    },
    Checkout, Daemon, DaemonError, DaemonEvent, DaemonEvents, DaemonTarget, DaemonUpdate,
    GuestPackError, GuestPackSource, OfferState, OpenWith, Redial, RestartCost, RhoInstall,
    Runtime, ServerTarget, UpdateProgress,
};

fn page_protocols(token: &str, version: &str) -> String {
    format!(
        "Sec-WebSocket-Protocol: {}, {}",
        wire::token_protocol(token),
        wire::version_protocol(version)
    )
}

/// `rho-ui serve`, running until dropped.
struct Server {
    child: Child,
    /// Its stderr, kept open so its later messages have somewhere to go.
    stderr: Option<BufReader<ChildStderr>>,
    /// As `127.0.0.1:PORT`.
    address: String,
    token: String,
    version: &'static str,
}

/// This rho-ui's version, as its page names it.
const VERSION: &str = env!("CARGO_PKG_VERSION");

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
        let program = Command::new(env!("CARGO_BIN_EXE_rho-ui"));
        Self::run(program, home, VERSION)
    }

    /// Starts `program`, a rho-ui of `version`, so.
    fn run(program: Command, home: &Path, version: &'static str) -> Self {
        // Never this machine's keychain, which zbus would find by itself.
        Self::run_on_bus("unix:path=/nonexistent", program, home, version)
    }

    /// As [`Self::run`], with the session bus at `bus`.
    fn run_on_bus(bus: &str, mut program: Command, home: &Path, version: &'static str) -> Self {
        let web = home.join("web");
        std::fs::create_dir_all(&web).expect("a web build folder");
        std::fs::write(web.join("index.html"), "<p>rho-ui</p>").expect("a page");
        for file in ["rho-ui.js", "rho-ui_bg.wasm"] {
            std::fs::write(web.join(file), "the page's program").expect("its program");
        }
        let mut child = program
            .args(["serve", "--port", "0", "--web"])
            .arg(&web)
            .env_clear()
            // Not this machine's PATH: a `rho` on it would start a real
            // daemon in place of the fake one. A test's own programs go
            // in `~/bin`.
            .env("PATH", format!("{}/bin:/usr/bin:/bin", home.display()))
            .env("HOME", home)
            .env("SHELL", "/bin/sh")
            .env("DBUS_SESSION_BUS_ADDRESS", bus)
            // Not for this build itself: it would look for a release on GitHub.
            .envs((version != VERSION).then_some(("RHO_UI_PRETEND_RELEASE", version)))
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
            version,
            child,
            stderr: Some(stderr),
        }
    }

    fn target(&self) -> ServerTarget {
        ServerTarget::new(
            format!("http://{}", self.address),
            &self.token,
            self.version,
        )
    }

    /// Sends `request` (headers, without the blank line that ends them) and
    /// returns the response's status line and headers. It reads only to
    /// the headers' end: the connection stays open, kept alive or upgraded.
    fn http(&self, request: &str) -> String {
        self.http_at(&self.address, request)
    }

    /// [`Self::http`], with `host` as the `Host` it names.
    fn http_at(&self, host: &str, request: &str) -> String {
        self.request(host, request).0
    }

    fn upgrade(&self, host: &str, path: &str, headers: &[&str]) -> (String, TcpStream) {
        self.request(
            host,
            &format!(
                "GET {path} HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{}",
                headers.join("\r\n")
            ),
        )
    }

    /// Opens a WebSocket at `path` as a page does, and sends nothing.
    fn silent(&self, path: &str) -> TcpStream {
        let origin = format!("Origin: http://{}", self.address);
        let offered = page_protocols(&self.token, self.version);
        let (status, stream) = self.upgrade(&self.address, path, &[&origin, &offered]);
        assert!(status.starts_with("HTTP/1.1 101"), "{status}");
        stream
    }

    fn request(&self, host: &str, request: &str) -> (String, TcpStream) {
        let mut stream = TcpStream::connect(&self.address).expect("the server listens");
        write!(stream, "{request}\r\nHost: {host}\r\n\r\n").expect("a request");
        let mut response = Vec::new();
        let mut byte = [0];
        while !response.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(1) => response.push(byte[0]),
                _ => break,
            }
        }
        (
            String::from_utf8_lossy(&response).trim_end().to_owned(),
            stream,
        )
    }

    /// [`Self::http`], with its body, once the server closes the connection.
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

/// Where the daemon of the home `home` listens.
fn endpoint(home: &Path) -> PathBuf {
    home.join(".rho/run/daemon.sock")
}

/// As [`install_rho`], but `rho daemon start` makes the home's own endpoint
/// lead to `fake`, and `status` finds nothing until something is there. It
/// logs its runs in `~/runs`.
fn install_starting_rho(home: &Path, fake: &FakeDaemon) {
    std::fs::create_dir_all(home.join(".local/bin")).expect("home");
    std::fs::create_dir_all(home.join(".rho/run")).expect("the rho home");
    let program = format!(
        r#"#!/bin/sh
echo "$2" >>"$HOME/runs"
case $2 in
  start) mkdir -p "$HOME/.rho/run"; ln -sf '{}' '{socket}' ;;
  status) [ -S '{socket}' ] || exit 1
    printf '{{"pid": 7, "socket": "%s"}}\n' '{socket}' ;;
esac
"#,
        fake.socket().display(),
        socket = endpoint(home).display(),
    );
    write_program(&home.join(".local/bin/rho"), &program);
}

/// What the machine's `rho` ran since this was last asked.
fn take_runs(home: &Path) -> String {
    let runs = std::fs::read_to_string(home.join("runs")).unwrap_or_default();
    let _ = std::fs::remove_file(home.join("runs"));
    runs.replace('\n', " ").trim_end().to_owned()
}

/// Opens a session on `target`'s machine, whose home is `home`.
fn open_session(target: &ServerTarget, home: &Path) {
    block_on(async {
        let (daemon, _events) = Daemon::connect(DaemonTarget::Server(target.clone()))
            .await
            .expect("the page connects");
        assert_eq!(daemon.info().home(), Some(home), "the machine's home");
        let opened = daemon.new_session(home, &[], Checkout::Local, OpenWith::on(Runtime::Rho));
        opened.await.expect("a new session");
    });
}

/// A page, here through a proxy, runs no program on the server's machine
/// while Rho answers there. Its sessions have the server's variables and what
/// only the login has, also when the script had to start the machine's first
/// Rho.
#[test]
fn a_page_runs_the_script_only_if_rho_doesnt_answer() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_starting_rho(&home, &fake);
    std::fs::remove_dir_all(home.join(".rho")).expect("no rho home yet");
    let login = [
        ("PATH", "/usr/bin:/login/bin"),
        ("LANG", "from the login"),
        ("SHELL", "/login/sh"),
    ];
    let login = login.map(|(name, value)| (name.to_owned(), value.to_owned()));
    fake.set_login_environment(login.into_iter().collect());
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let page = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
    let path = format!("/login/bin:{}/bin:/usr/bin:/bin", home.display());

    let reconnect = Daemon::connect_running(DaemonTarget::Server(page.clone()));
    assert!(block_on(reconnect).is_err(), "no daemon runs");
    assert_eq!(take_runs(&home), "status", "and none is started");
    for runs in ["start status", ""] {
        open_session(&page, &home);
        assert_eq!(take_runs(&home), runs);
        for (name, value) in [
            ("PATH", path.as_str()),
            ("LANG", "from the login"),
            ("SHELL", "/bin/sh"),
        ] {
            assert_eq!(fake.new_session_var(name).as_deref(), Some(value), "{name}");
        }
    }
    std::fs::remove_file(endpoint(&home)).expect("the daemon's socket");
    open_session(&page, &home);
    assert_eq!(take_runs(&home), "start status", "a daemon gone is started");
}

/// How long a page may take to give up a silent daemon and connect: less than
/// the 30 s after which the handshake alone gives up.
const SILENCE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// A daemon that takes a connection and says nothing is left to the script,
/// which here replaces it, well before the handshake gives up.
#[test]
fn a_silent_daemon_is_left_to_the_script() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_starting_rho(&home, &fake);
    let server = Server::start(&home);
    let _silent = UnixListener::bind(endpoint(&home)).expect("a silent daemon's");
    let (page, machine) = (server.target(), home.clone());
    let (connected, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        open_session(&page, &machine);
        let _ = connected.send(());
    });
    // timing-ok: failure bound for the connect, not synchronization
    let waited = told.recv_timeout(SILENCE_WAIT);
    assert!(waited.is_ok(), "the page waits for the silent daemon");
    assert_eq!(take_runs(&home), "start status");
}

/// After an update of rho, a daemon that refuses the page for its protocol is
/// replaced by `rho daemon start` if nobody uses it. One in use stays, and
/// the page hears what restarting it costs.
#[test]
fn a_daemon_that_refuses_the_page_is_left_to_the_script() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let [old, new] = [(); 2].map(|()| FakeDaemon::start(Script::default()));
    let cost = RestartCost {
        in_progress: 2,
        clients: 1,
    };
    old.speak_older_protocol(cost, &home.join("never"));
    install_starting_rho(&home, &old);
    std::os::unix::fs::symlink(old.socket(), endpoint(&home)).expect("the old daemon's");
    let server = Server::start(&home);
    let refused = block_on(Daemon::connect(DaemonTarget::Server(server.target())));
    let refused = refused.map(|_| ()).expect_err("an older protocol");
    assert!(
        matches!(&refused, DaemonError::Incompatible(why) if why.restart == Some(cost)),
        "{refused:?}"
    );

    install_starting_rho(&home, &new);
    open_session(&server.target(), &home);
    assert_eq!(new.hellos(), 1, "the new daemon has the page");
}

/// Only a page that holds the token gets through: the page's files are
/// served to anyone, and set no cookie that a browser would send to every
/// other server on the host; a WebSocket must offer the token as its
/// subprotocol, which the server names back, and come from a page this
/// server served, not one of another server on the machine, nor one that
/// shows this page in a frame. And the page must be of the server's own
/// version, as one from before an update still holds the token.
#[test]
fn only_a_page_holding_the_token_reaches_the_server() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let server = Server::start(&home);
    let ours = format!("Origin: http://{}", server.address);
    let protocol = |token: &str| page_protocols(token, VERSION);
    let page = server.http("GET / HTTP/1.1");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(!page.to_ascii_lowercase().contains("set-cookie"), "{page}");
    assert!(page.contains("frame-ancestors 'none'"), "{page}");
    // What the page asks for makes no difference.
    for path in [
        wire::SSH,
        wire::SETUP,
        wire::SCRIPT,
        wire::SOCKET,
        wire::LINKED,
        wire::STATE,
        wire::PULSE,
        wire::UPDATE,
    ] {
        let cookie = format!("Cookie: rho-ui-token={}", server.token);
        let elsewhere = "Origin: http://127.0.0.1:1";
        let held = protocol(&server.token);
        let unversioned = format!(
            "Sec-WebSocket-Protocol: {}",
            wire::token_protocol(&server.token)
        );
        let cases: [(&[&str], &str); 7] = [
            (&[&ours], "401"),
            (&[&ours, &protocol("wrong")], "401"),
            (&[&ours, &cookie], "401"),
            (&[elsewhere, &held], "403"),
            (&[&held], "403"),
            (&[&ours, &page_protocols(&server.token, "0.0.1")], "409"),
            (&[&ours, &unversioned], "409"),
        ];
        for (headers, status) in cases {
            let (refused, _) = server.upgrade(&server.address, path, headers);
            assert!(
                refused.starts_with(&format!("HTTP/1.1 {status}")),
                "{path} {headers:?}: {refused}"
            );
        }
        let (proxy, _) = server.upgrade("proxy.example", path, &[&ours, &held]);
        assert!(proxy.starts_with("HTTP/1.1 403"), "{path}: {proxy}");
    }
    let (accepted, _) = server.upgrade(
        &server.address,
        wire::SCRIPT,
        &[&ours, &protocol(&server.token)],
    );
    assert!(accepted.starts_with("HTTP/1.1 101"), "{accepted}");
    let named = format!(
        "sec-websocket-protocol: {}",
        wire::token_protocol(&server.token)
    );
    assert!(accepted.to_ascii_lowercase().contains(&named), "{accepted}");

    let ssh = home.join(".ssh");
    std::fs::create_dir_all(&ssh).expect("the server's SSH directory");
    std::fs::write(ssh.join("config"), "Host workstation\n").expect("an alias");
    assert_eq!(
        block_on(server.target().ssh(None)).expect("aliases for the server's page"),
        ["workstation"]
    );
    for token in ["wrong", ""] {
        let target = ServerTarget::new(format!("http://{}", server.address), token, VERSION);
        assert!(matches!(
            block_on(target.ssh(None)),
            Err(wire::SshProblem::Failed(_))
        ));
        let refused = block_on(Daemon::connect(DaemonTarget::Server(target)))
            .map(|_| ())
            .expect_err("the server refuses the token");
        assert_eq!(refused.redial(), Redial::Cut, "{refused:?}");
    }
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

/// A browser doesn't say why a WebSocket was refused, so a page asks. With
/// the key it hears that a proxy changed `Host`, before anything of the
/// version, and then whether its version is the server's.
#[test]
fn a_page_with_the_key_hears_why_it_cant_connect() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let server = Server::start(&dir.path().join("home"));
    let answer = |host: &str, version: &str| {
        let request = format!(
            "POST /pulse HTTP/1.1\r\nContent-Length: 0\r\nOrigin: http://{}\r\n\
             Authorization: Bearer {}\r\n{}: {version}",
            server.address,
            server.token,
            wire::VERSION_HEADER
        );
        server.http_at(host, &request).to_ascii_lowercase()
    };
    let asked =
        |host: &str, version: &str| answer(host, version)["http/1.1 ".len()..][..3].to_owned();
    assert_eq!(asked("backend:8765", VERSION), "403");
    assert_eq!(asked("backend:8765", "0.0.1"), "403");
    assert_eq!(asked(&server.address, "0.0.1"), "409");
    assert_eq!(asked(&server.address, VERSION), "204");
    // Or a proxy's own 403 would pass for it.
    let marked = answer("backend:8765", VERSION);
    assert!(marked.contains(wire::HOST_HEADER), "{marked}");
    // Only a page of another version hears which databases the server reads.
    let schema = |host: &str, version: &str| answer(host, version).contains(wire::SCHEMA_HEADER);
    assert!(schema(&server.address, "0.0.1"));
    assert!(!schema("backend:8765", "0.0.1"));
    assert!(!schema(&server.address, VERSION));
}

/// Whoever lacks the key gets one and the same answer from `/pulse`,
/// whatever origin, `Host` or version they name, so it tells them nothing
/// of a proxy, nor the machine's version, name or address. No other site's
/// page may read even that.
#[test]
fn pulse_tells_whoever_lacks_the_key_nothing_more() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let server = Server::start(&dir.path().join("home"));
    let undated = |answer: String| {
        let lines = answer.lines();
        let kept = lines.filter(|line| !line.to_ascii_lowercase().starts_with("date:"));
        kept.collect::<Vec<_>>().join("\n")
    };
    let ours = format!("http://{}", server.address);
    let mut answers = Vec::new();
    for key in ["", "Authorization: Bearer wrong\r\n"] {
        for method in ["POST", "GET", "OPTIONS"] {
            for host in [&*server.address, "backend:8765"] {
                for origin in [&*ours, "https://evil.example", "null"] {
                    for version in [VERSION, "0.0.1"] {
                        let answer = server.http_at(
                            host,
                            &format!(
                                "{method} /pulse HTTP/1.1\r\n{key}Origin: {origin}\r\n{}: {version}",
                                wire::VERSION_HEADER
                            ),
                        );
                        answers.push(undated(answer));
                    }
                }
            }
        }
    }
    let first = answers[0].to_ascii_lowercase();
    assert!(first.starts_with("http/1.1 401"), "{first}");
    assert!(!first.contains("access-control-"), "{first}");
    assert!(!first.contains(VERSION), "{first}");
    for told in [wire::SCHEMA_HEADER, wire::HOST_HEADER] {
        assert!(!first.contains(told), "{first}");
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "{answers:#?}");
}

/// A WebSocket that answers once stays open until the page has closed it too:
/// a reset in answer to the page's close is an error in a browser's console.
#[test]
fn a_page_closes_an_answered_socket_without_a_reset() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let server = Server::start(&dir.path().join("home"));
    let pair = r#"{"type":"add","pairing":"none","trust":null}"#;
    for (path, text, asked) in [
        (wire::SCRIPT, false, "exit 0"),
        (wire::SSH, true, "null"),
        (wire::SETUP, true, "null"),
        (wire::LINKED, true, pair),
        (wire::LINKED, true, r#"{"type":"open","id":"unlisted"}"#),
    ] {
        let mut page = server.silent(path);
        // A client masks its frames, here with zeros.
        let length = u8::try_from(asked.len()).expect("a short frame");
        let mut frame = vec![if text { 0x81 } else { 0x82 }, 0x80 | length, 0, 0, 0, 0];
        frame.extend(asked.as_bytes());
        page.write_all(&frame).expect("the page asks");
        let mut heard = Vec::new();
        let mut byte = [0];
        while !heard.ends_with(&[0x88, 0]) {
            let read = page.read(&mut byte).expect("an answer");
            assert_eq!(read, 1, "{path} ends without a close: {heard:?}");
            heard.push(byte[0]);
        }
        page.write_all(&[0x88, 0x80, 0, 0, 0, 0])
            .expect("the page closes it");
        let ended = page.read(&mut byte).map_err(|error| error.kind());
        assert_eq!(ended, Ok(0), "{path}");
        let reset = page.take_error().expect("the socket's state");
        assert!(reset.is_none(), "{path}: {reset:?}");
    }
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
    let (began, gate) = (fifo(home.join("began")), fifo(home.join("gate")));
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
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);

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
        });
    }
    assert!(!shared.writer.saved_settings());
    block_on(shared.writer.synced());
    assert!(shared.writer.saved_settings());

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
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);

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

/// A change of the settings whose answer went with the connection is sent
/// again, and undoes nothing another app changed since the server saved it.
#[test]
fn a_change_sent_again_undoes_no_newer_one() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let file = home.join(".config/rho-ui/settings");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("a config folder");
    std::fs::write(&file, "ui_scale = 100\n").expect("settings");
    let server = Server::start(&home);
    let proxy = Proxy::start(server.address.clone());
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
    let open = |target: ServerTarget| block_on(target.open_state()).expect("the state loads");
    let (mut page, mut other) = (open(proxied), open(server.target()));

    let lost = proxy.take().pop().expect("the page's connection");
    lost.answers.close();
    let larger = "ui_scale = 125\n";
    page.writer.write(settings("ui_scale = 100\n", larger));
    hears(&mut other, larger);
    other.writer.write(settings(larger, "ui_scale = 90\n"));
    hears(&mut other, "ui_scale = 90\n");
    let _ = lost.page.shutdown(Shutdown::Both);
    let _ = lost.server.shutdown(Shutdown::Both);
    lost.answers.open();
    let with_font = format!("{larger}ui_font = Inter\n");
    page.writer.write(settings(larger, &with_font));
    hears(&mut page, "ui_scale = 90\nui_font = Inter\n");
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
/// server's ssh config, which its `ssh -G` reads, names it. The server's own
/// daemon, which runs too, hears of none of it.
#[test]
fn a_remote_machine_through_the_server_runs_sessions_and_scripts_there() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let remote = dir.path().join("remote");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&remote, &fake);
    let own = FakeDaemon::start(Script::default());
    install_starting_rho(&home, &own);
    std::os::unix::fs::symlink(own.socket(), endpoint(&home)).expect("the server's own daemon");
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
    assert_eq!(own.hellos(), 0, "the server's own daemon is left alone");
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
        let updated = block_on(RhoInstall::Server(target).update(None, progress));
        (updated, block_on(said.collect::<Vec<_>>()))
    };

    for token in ["", "wrong"] {
        let guest = ServerTarget::new(format!("http://{}", server.address), token, VERSION);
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
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
    let (progress, mut said) = mpsc::unbounded();
    fake.answer_updates(FakeUpdate::installs("99.0.0", &["Downloading rho"]));
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tell.send(block_on(RhoInstall::Server(target).update(None, progress)));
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
        });
    }
    drop(shared.writer);
    block_on(shared.done.wait());
    let settings = std::fs::read(config.join("settings")).expect("settings");
    assert_eq!(settings, unreadable);
}

/// A page can't list, move or remove a linked machine by writing the
/// settings, as where one is says where the server sends its key. One that
/// tries, as with a list from before another page's change, hears that it
/// isn't saved, and then what the list says. Its other changes go on.
#[test]
fn a_pages_write_moves_no_linked_machine() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let config = home.join(".config/rho-ui");
    std::fs::create_dir_all(&config).expect("a config folder");
    let listed = "machine.a.label = A\nmachine.a.bridge = ws://127.0.0.1:1/ws\n";
    std::fs::write(config.join("settings"), listed).expect("settings");
    let server = Server::start(&home);
    let mut page = block_on(server.target().open_state()).expect("the state loads");

    let moved = listed.replace("127.0.0.1", "127.0.0.2");
    page.writer.write(settings(listed, &moved));
    block_on(async { while !matches!(page.news.next().await, Some(SharedNews::Refused(_))) {} });
    hears(&mut page, listed);
    assert!(page.writer.saved_settings(), "it doesn't try again");

    let renamed = listed.replace("label = A", "label = B");
    page.writer.write(settings(listed, &renamed));
    hears(&mut page, &renamed);
    let kept = std::fs::read_to_string(config.join("settings")).expect("settings");
    assert_eq!(kept, renamed);
}

/// A page's change of its settings, from `was` to `text`.
fn settings(was: &str, text: &str) -> StateWrite {
    StateWrite::Settings {
        was: Some(was.to_owned()),
        text: text.to_owned(),
        number: 0,
    }
}

/// Waits until `page` hears that the settings file says `text`, and returns
/// how many of its own changes that has.
fn hears(page: &mut SharedState, text: &str) -> u64 {
    block_on(heard(page, text))
}

async fn heard(page: &mut SharedState, text: &str) -> u64 {
    loop {
        match page.news.next().await.expect("news of the settings") {
            SharedNews::Settings { text: now, writes } if now == text => break writes,
            SharedNews::Settings { .. } | SharedNews::Themes(_) => {}
            other => panic!("no other news: {other:?}"),
        }
    }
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
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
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
    let proxied = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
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
    let target = ServerTarget::new(format!("http://{}", proxy.address), &server.token, VERSION);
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
    assert!(!page.writer.saved_settings());
}

/// What GitHub answers a server that looks for a release: version 99.0.0,
/// whose install script puts the file `~/next` in the server's place.
const GITHUB: &str = r#"#!/bin/sh
for arg; do url=$arg; done
case "$*" in
  */releases/latest*) printf 'https://github.com/matthewyjiang/rho-ui/releases/tag/v99.0.0' ;;
  */needs-rho*) printf '404: Not Found\n404' ;;
  */install.sh*) cat <<'END'
app=${RHO_UI_APP_DIR:+$RHO_UI_APP_DIR/Rho.app/Contents/MacOS}
cp "$HOME/next" "${app:=$RHO_UI_INSTALL_DIR}/rho-ui.new"
mv "$app/rho-ui.new" "$app/rho-ui"
END
  ;;
esac
"#;

/// Where an install script puts `rho-ui` in `home`.
fn installed_in(home: &Path) -> PathBuf {
    home.join(if cfg!(target_os = "macos") {
        "Applications/Rho.app/Contents/MacOS/rho-ui"
    } else {
        ".local/bin/rho-ui"
    })
}

/// A `rho-ui serve` that updates itself: release 0.0.1 as an install script
/// put it in `home`, whose update is the program `next`, and whose terminal
/// has closed.
fn updating_server(home: &Path, next: &str) -> Server {
    let installed = installed_in(home);
    std::fs::create_dir_all(installed.parent().expect("a folder")).expect("the program's folder");
    // The test build is about 700 MB.
    std::fs::hard_link(env!("CARGO_BIN_EXE_rho-ui"), &installed).expect("the program");
    std::fs::create_dir_all(home.join("bin")).expect("a bin folder");
    write_program(&home.join("bin/curl"), GITHUB);
    write_program(&home.join("next"), next);
    let mut server = Server::run(Command::new(installed), home, "0.0.1");
    // As for one started over an ssh connection that is gone.
    server.stderr = None;
    server
}

/// A home on the file system of the build, which a program can be linked
/// into.
fn home_beside_the_build() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a home")
}

/// Waits until the server tells `page` a status `wanted` finds.
async fn told(page: &mut ServerUpdate, wanted: impl Fn(&UpdateStatus) -> bool) {
    while !wanted(&page.next().await.expect("the server goes on")) {}
}

/// Until every page hears that the restart waits for `scripts` scripts.
async fn all_wait_for(pages: &mut [ServerUpdate], scripts: usize) {
    for page in pages {
        told(page, |status| {
            status.restart == RestartState::Waiting { scripts }
        })
        .await;
    }
}

fn offers(status: &UpdateStatus, state: &OfferState) -> bool {
    status
        .offer
        .as_ref()
        .is_some_and(|offer| offer.latest == "99.0.0" && offer.state == *state)
}

/// A page that asks has the server look for a release now, not at the next
/// hour.
#[test]
fn a_page_has_the_server_check_for_a_release() {
    let home = home_beside_the_build();
    let server = updating_server(home.path(), "");
    block_on(async {
        let mut page = server.target().open_update().await.expect("a page");
        told(&mut page, |status| {
            offers(status, &OfferState::Available) && status.check == Check::Done
        })
        .await;
        let newer = GITHUB.replace("v99.0.0", "v100.0.0");
        write_program(&home.path().join("bin/curl"), &newer);
        page.ask(UpdateAsk::Check);
        told(&mut page, |status| {
            let offer = status.offer.as_ref();
            offer.is_some_and(|offer| offer.latest == "100.0.0")
        })
        .await;
    });
}

/// Makes a named pipe at `path`.
fn fifo(path: PathBuf) -> PathBuf {
    let made = Command::new("mkfifo").arg(&path).status();
    assert!(made.is_ok_and(|made| made.success()), "mkfifo");
    path
}

/// Opening the writer waits for the reader. Keep the test's deadline live
/// if the request fails before opening the pipe.
async fn hold_reader(path: PathBuf) -> std::fs::File {
    let (send, opened) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(std::fs::File::create(path));
    });
    opened.await.expect("the writer ran").expect("a reader")
}

/// While a restart waits for one script, hold an alias lookup in the
/// server's config and a sign-in in `ssh -G`. Only the sign-in counts.
async fn wait_for_login(server: &Server, home: &Path, pages: &mut [ServerUpdate]) {
    let _idle = server.silent(&format!("{}?machine=workstation", wire::SSH));

    std::fs::create_dir_all(home.join(".ssh")).expect("an SSH directory");
    let config = fifo(home.join(".ssh/config"));
    let login = fifo(home.join("login"));
    write_program(
        &home.join("bin/ssh"),
        "#!/bin/sh\nexec cat \"$HOME/login\"\n",
    );
    let target = server.target();
    let aliases = std::thread::spawn(move || block_on(target.ssh(None)));
    let listing = hold_reader(config).await;
    let remote = server.target().with_machine("workstation");
    let attempt = std::thread::spawn(move || block_on(remote.ssh(None)));
    let signing_in = hold_reader(login).await;

    all_wait_for(pages, 2).await;
    drop(signing_in);
    let signed_in = attempt.join().expect("sign-in");
    assert!(signed_in.is_err(), "`ssh -G` printed nothing");
    all_wait_for(pages, 1).await;
    drop(listing);
    let listed = aliases.join().expect("alias lookup");
    assert_eq!(listed, Ok(Vec::new()), "the config is empty");
}

/// Connects to `server`'s machine through a rho that hangs until the pipe
/// this returns closes. The setup script runs it by then.
async fn hanging_setup(home: &Path, server: &Server) -> std::fs::File {
    let pipe = fifo(home.join("setup"));
    let rho = home.join("bin/hangs");
    write_program(&rho, "#!/bin/sh\ncat \"$HOME/setup\"\nexit 1\n");
    let target = server.target().with_rho(rho.display().to_string());
    std::thread::spawn(move || block_on(Daemon::connect(DaemonTarget::Server(target))).map(drop));
    hold_reader(pipe).await
}

/// How long [`count_only_what_waits`] may take: less than the 30 s after
/// which a setup is given up, as one that wrongly counts then no longer does.
const COUNT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// [`wait_for_login`] beside a setup that hangs and a WebSocket that sends no
/// script, neither of which counts, failing rather than hanging if it never
/// ends.
async fn count_only_what_waits(server: &Server, home: &Path, pages: &mut [ServerUpdate]) {
    let counted = Box::pin(async {
        let _silent = server.silent(wire::SCRIPT);
        let _setup = hanging_setup(home, server).await;
        wait_for_login(server, home, pages).await;
    });
    // timing-ok: failure bound for the rendezvous, not synchronization
    let deadline = async_io::Timer::after(COUNT_WAIT);
    assert!(
        matches!(
            futures::future::select(counted, deadline).await,
            futures::future::Either::Left(_)
        ),
        "the restart counted something else"
    );
}

/// A page has the server install the release that is out and restart into
/// it. The server goes on as the new version in the same process, at the
/// same address, with the same key, which is in no environment, neither the
/// server's nor that of what it starts; nor does a script get the
/// descriptors that carried it over, or their numbers. A script that still
/// runs holds it back until a page says not to wait, and ends with it.
#[test]
fn the_server_restarts_into_an_update_with_the_same_address_and_key() {
    let home = home_beside_the_build();
    let next = format!(
        "#!/bin/sh\nRHO_UI_PRETEND_RELEASE=99.0.0 exec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_rho-ui")
    );
    let mut server = updating_server(home.path(), &next);
    let old = server.target();
    let fake = FakeDaemon::start(Script::default());
    install_rho(home.path(), &fake);
    let connect = |target| block_on(Daemon::connect(DaemonTarget::Server(target)));
    let (daemon, _old_events) = connect(old.clone()).expect("a page of the old version");
    let run = |daemon: &Daemon, script: &str| {
        let link = daemon.link().expect("the server's link");
        let said = block_on(link.run_script(script, &[""; 0])).expect("a script runs");
        String::from_utf8_lossy(&said).into_owned()
    };
    // Not a fixed number: what started this test may have left some open.
    let open = "ls /dev/fd | wc -l";
    let before = run(&daemon, open);
    let link = daemon.link().expect("the server's link").clone();
    let running = fifo(home.path().join("running"));
    let script = std::thread::spawn(move || {
        block_on(link.run_script("echo $$ >\"$HOME/running\"; exec sleep 1000", &[""; 0]))
    });
    let running = std::fs::read_to_string(running).expect("the script runs");
    block_on(async {
        let mut pages = [
            old.open_update().await.expect("a page"),
            old.open_update().await.expect("another page"),
        ];
        for page in &mut pages {
            told(page, |status| offers(status, &OfferState::Available)).await;
        }
        for page in &pages {
            page.ask(UpdateAsk::Install);
        }
        for page in &mut pages {
            told(page, |status| offers(status, &OfferState::Installed)).await;
        }
        // Each hears what the other holds, not what it holds itself.
        let holds = Holds {
            unsaved: true,
            terminal: false,
        };
        pages[0].ask(UpdateAsk::Holds(holds));
        told(&mut pages[1], |status| status.others == holds).await;
        pages[1].ask(UpdateAsk::Holds(Holds {
            unsaved: false,
            terminal: true,
        }));
        let terminal_alone =
            |status: &UpdateStatus| status.others.terminal && !status.others.unsaved;
        told(&mut pages[0], terminal_alone).await;
        pages[0].ask(UpdateAsk::Holds(Holds::default()));
        told(&mut pages[1], |status| status.others == Holds::default()).await;
        for page in &pages {
            page.ask(UpdateAsk::Restart { now: false });
        }
        all_wait_for(&mut pages, 1).await;
        count_only_what_waits(&server, home.path(), &mut pages).await;
        pages[0].ask(UpdateAsk::Restart { now: true });
        for page in &mut pages {
            told(page, |status| status.restart == RestartState::Restarting).await;
            page.ask(UpdateAsk::Ready);
        }
        for page in &mut pages {
            assert_eq!(page.next().await, None, "the old server is gone");
        }
    });
    assert!(
        matches!(server.child.try_wait(), Ok(None)),
        "the process goes on"
    );
    let ended = script.join().expect("no panic");
    assert!(ended.is_err(), "the script ended with the old server");

    // The page from before still has the key, and is of another version.
    let refused = block_on(old.open_update()).expect_err("an old page");
    assert!(
        matches!(refused, NoUpdate::Updated { schema: Some(_) }),
        "{refused:?}"
    );
    // The new server answered, so the old one has collected its scripts.
    let alive = Command::new("kill").args(["-0", running.trim()]).output();
    assert!(!alive.expect("kill runs").status.success(), "{running}");
    server.version = "99.0.0";
    let (daemon, _events) = connect(server.target()).expect("a page of the new version");
    // The environment the server was started in.
    let servers = run(
        &daemon,
        "ps -Eww -o command= -p $PPID; tr '\\0' '\\n' </proc/$PPID/environ; :",
    );
    assert!(servers.contains("RELEASE=99.0.0"), "{servers}");
    assert!(!servers.contains(&server.token), "the key is in: {servers}");
    let said = run(&daemon, "env");
    assert!(!said.contains(&server.token), "the key is in: {said}");
    assert!(!said.contains("HANDOVER"), "{said}");
    assert_eq!(run(&daemon, open), before, "files a script holds open");
}

/// Whether `command` installs the version that [`updating_server`] runs.
fn puts_old_back(command: Option<&String>) -> bool {
    command.is_some_and(|command| command.contains("RHO_UI_VERSION=0.0.1"))
}

/// With a program that failed in the server's place in `home`, `page` hears
/// the command that puts the old one back, also after more installs that
/// fail, of the program `never` and of none, until someone has run it.
async fn hears_the_command_until_it_ran(
    page: &mut ServerUpdate,
    server: &Server,
    home: &Path,
    never: &str,
) {
    // What goes back now is the one that failed, not the old one.
    write_program(&home.join("next"), never);
    page.ask(UpdateAsk::Install);
    told(page, |status| {
        let state = status.offer.as_ref().map(|offer| &offer.state);
        matches!(state, Some(OfferState::Failed { why, command })
            if why.contains("no such library") && puts_old_back(command.as_ref()))
    })
    .await;
    // Nor does an install that fails hide that one.
    std::fs::remove_file(home.join("next")).expect("the update");
    page.ask(UpdateAsk::Install);
    told(page, |status| {
        let state = status.offer.as_ref().map(|offer| &offer.state);
        matches!(state, Some(OfferState::Failed { why, command })
            if !why.contains("no such library") && puts_old_back(command.as_ref()))
    })
    .await;
    // Once someone ran the command, it goes; a page that opens
    // has the server look.
    let old = format!(
        "#!/bin/sh\nexec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_rho-ui")
    );
    write_program(&installed_in(home), &old);
    *page = server.target().open_update().await.expect("a page");
    told(page, |status| {
        let state = status.offer.as_ref().map(|offer| &offer.state);
        matches!(state, Some(OfferState::Failed { command: None, .. }))
    })
    .await;
    // Nor does an install that fails bring it back, not even
    // until the server looks again.
    let offline = "#!/bin/sh\necho 'no network' >&2\nexit 22\n";
    write_program(&home.join("bin/curl"), offline);
    page.ask(UpdateAsk::Install);
    told(page, |status| {
        let state = status.offer.as_ref().map(|offer| &offer.state);
        let Some(OfferState::Failed { why, command }) = state else {
            return false;
        };
        assert_eq!(*command, None, "{why}");
        why.contains("no network")
    })
    .await;
}

/// Settings that a page wrote with the interface at `scale` percent.
fn scaled(scale: u32) -> String {
    format!("ui_scale = {scale}\n")
}

/// After a restart that failed, `old`, a page from before it, and a new page
/// each save their first change: the server doesn't take one for the other.
async fn an_old_and_a_new_page_both_save(mut old: SharedState, server: &Server, file: &Path) {
    old.writer.write(settings(&scaled(100), &scaled(110)));
    heard(&mut old, &scaled(110)).await;
    let new = server.target().open_state().await.expect("a new page");
    new.writer.write(settings(&scaled(110), &scaled(125)));
    drop(new.writer);
    assert!(new.done.wait().await, "all is saved, and nothing refused");
    let saved = std::fs::read_to_string(file).expect("settings");
    assert_eq!(saved, scaled(125), "the new page's change");
}

/// An update that can't take over leaves the old server serving as before:
/// one that doesn't start, or isn't newer, is never offered to restart into,
/// and the old program goes back in its place, so the server's next start
/// works. One that starts only for its trials ends the pages' connections
/// alone, and the page hears how to get the old one back. The server still
/// outlives a script that ends before it has read its input.
#[test]
fn an_update_that_cant_take_over_leaves_the_old_server_serving() {
    // It is tried once installed, and again before the restart.
    let twice = format!(
        "#!/bin/sh\n[ -e \"$0.tried\" ] && chmod -x \"$0\"\n: >\"$0.tried\"\nRHO_UI_PRETEND_RELEASE=99.0.0 exec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_rho-ui")
    );
    let never = "#!/bin/sh\necho 'no such library' >&2\nexit 1\n";
    let older = format!(
        "#!/bin/sh\nRHO_UI_PRETEND_RELEASE=0.0.0 exec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_rho-ui")
    );
    for (next, said, passes_trials) in [
        (never, "no such library", false),
        (&older, "is 0.0.0", false),
        (&twice, "denied", true),
    ] {
        let home = home_beside_the_build();
        let server = updating_server(home.path(), next);
        let fake = FakeDaemon::start(Script::default());
        install_rho(home.path(), &fake);
        let file = home.path().join(".config/rho-ui/settings");
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("a config folder");
        std::fs::write(&file, scaled(100)).expect("settings");
        block_on(async {
            // The second page, so the second connection after the restart
            // would be taken for it if the server counted anew.
            let open = || async { server.target().open_state().await.expect("the state") };
            drop(open().await);
            let second = open().await;
            let mut page = server.target().open_update().await.expect("a page");
            told(&mut page, |status| offers(status, &OfferState::Available)).await;
            page.ask(UpdateAsk::Install);
            if passes_trials {
                told(&mut page, |status| offers(status, &OfferState::Installed)).await;
                page.ask(UpdateAsk::Restart { now: true });
            }
            let (why, command) = loop {
                let Some(status) = page.next().await else {
                    // The server ended its connections before it knew.
                    page = server.target().open_update().await.expect("it goes on");
                    continue;
                };
                let restarts = status.restart != RestartState::Idle;
                assert!(!restarts || passes_trials, "{status:?}");
                if status.restart == RestartState::Restarting {
                    page.ask(UpdateAsk::Ready);
                }
                if let Some(OfferState::Failed { why, command }) =
                    status.offer.map(|offer| offer.state)
                {
                    break (why, command);
                }
            };
            assert!(why.contains(said), "{why}");
            let on_disk = std::fs::metadata(installed_in(home.path())).expect("a program");
            let old = std::fs::metadata(env!("CARGO_BIN_EXE_rho-ui")).expect("the build");
            assert_eq!(on_disk.len() == old.len(), !passes_trials, "{why}");
            assert_eq!(
                puts_old_back(command.as_ref()),
                passes_trials,
                "{why}: {command:?}"
            );
            if passes_trials {
                an_old_and_a_new_page_both_save(second, &server, &file).await;
                hears_the_command_until_it_ran(&mut page, &server, home.path(), never).await;
            }
            let (daemon, _events) = Daemon::connect(DaemonTarget::Server(server.target()))
                .await
                .expect("the old server");
            let link = daemon.link().expect("the server's link");
            // More than a pipe holds.
            let unread = format!("exit 0\n: {}", "x".repeat(1 << 20));
            for _ in 0..2 {
                let ended = link.run_script(&unread, &[""; 0]).await;
                ended.expect("the server outlives the script");
            }
        });
    }
}

/// A keychain that isn't there. Only on Linux can a test take it away, with
/// the session bus it gives the server.
#[cfg(target_os = "linux")]
mod no_keychain {
    use rho_ui_core::{
        fake_bridge::FakeBridge,
        server::{
            wire::{LinkedAsk, LinkedProblem},
            LinkedError,
        },
        BridgeRefusal, KeyThere, KeychainError, MachineId,
    };

    use super::*;

    /// A session bus with nothing on it, and nothing it would start, until
    /// dropped.
    struct EmptyBus {
        daemon: Child,
        address: String,
    }

    impl EmptyBus {
        fn start(folder: &Path) -> Self {
            let config = folder.join("bus.conf");
            let allowed = format!(
                r#"<busconfig><type>session</type><listen>unix:path={}</listen>
                <policy context="default"><allow send_destination="*" eavesdrop="true"/>
                <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                folder.join("bus").display()
            );
            std::fs::write(&config, allowed).expect("the bus's configuration");
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address"])
                .env_clear()
                .stdout(Stdio::piped())
                .spawn()
                .expect("dbus-daemon, which the test needs");
            let mut address = String::new();
            let said = daemon.stdout.take().expect("piped");
            let said = BufReader::new(said).read_line(&mut address);
            said.expect("the bus says where it is");
            let address = address.trim().to_owned();
            Self { daemon, address }
        }
    }

    impl Drop for EmptyBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// Without a session bus, or with one that has no keychain, a page hears
    /// that there is no keychain before its code is spent, and still removes a
    /// machine.
    #[test]
    fn without_a_keychain_a_machine_can_be_removed_but_not_added() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let daemon = FakeDaemon::start(Script::default());
        let bridge = FakeBridge::start(daemon.socket(), &format!("rho_daemon_{}", "0".repeat(64)));
        let empty = EmptyBus::start(dir.path());
        for (name, bus) in [
            ("none", "unix:path=/nonexistent"),
            ("empty", empty.address.as_str()),
        ] {
            let home = dir.path().join(name);
            let config = home.join(".config/rho-ui");
            std::fs::create_dir_all(&config).expect("a config folder");
            let listed = "machine.a.bridge = ws://127.0.0.1:1/ws\n";
            std::fs::write(config.join("settings"), listed).expect("settings");
            let program = Command::new(env!("CARGO_BIN_EXE_rho-ui"));
            let server = Server::run_on_bus(bus, program, &home, VERSION);
            let page = server.target();

            let ask = LinkedAsk::Add {
                pairing: bridge.pairing_code(bridge.address().as_str(), "box"),
                trust: None,
            };
            let refused = block_on(page.ask_linked(ask)).expect_err("no keychain");
            let missing = BridgeRefusal::Keychain(KeychainError::Missing);
            let missing = LinkedProblem::Refused(missing);
            assert!(
                matches!(&refused, LinkedError::Problem(why) if *why == missing),
                "{name}: {refused:?}"
            );
            assert!(bridge.paired().is_empty(), "the code isn't spent");
            let id = MachineId::remote("a");
            let told = KeyThere::Stays;
            block_on(page.ask_linked(LinkedAsk::Remove { id, told })).expect("it is removed");
            let left = std::fs::read_to_string(config.join("settings")).expect("settings");
            assert!(!left.contains("machine.a"), "{name}: {left}");
        }
    }
}
