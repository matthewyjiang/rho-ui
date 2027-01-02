//! `Daemon` over ssh. The hermetic tests reach `fake_sshd`, an ssh server
//! in this process; where it runs a command, it runs this machine's `sh`
//! in a temporary home that plays the remote machine, under a real
//! pseudo-terminal when the client asks for one, and it forwards the
//! daemon's channel to a fake daemon's socket. The live test reaches a real
//! host with the user's ssh setup.

use rho_ui_core::{
    fake_sshd::{ClientKey, FakeSshd, HostKey},
    server::wire::SshProblem,
    Daemon, DaemonError, DaemonTarget, SshTarget,
};
use smol::block_on;

#[cfg_attr(windows, expect(dead_code, reason = "the tests that wait are Unix's"))]
mod support;
#[cfg(unix)]
use support::{poll_until, within, WAIT};

/// Connects through `fake_sshd`, which runs the setup script and the
/// scripts after it with `sh`, to a fake daemon whose socket the machine's
/// `rho daemon status --json` reports. Sessions get the machine's login
/// environment, and scripts get their arguments as they are, quotes and
/// bytes that aren't UTF-8 too. Two connects at once, and one after both
/// daemons are gone, share one ssh connection: one sign-in, which a key
/// agent such as 1Password's would ask the user to approve.
#[cfg(unix)]
#[test]
fn a_daemon_over_ssh_runs_sessions_in_the_machines_login_environment() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _, path::Path};

    use rho_ui_core::{
        fake_daemon::{FakeDaemon, Script},
        Checkout, OpenWith, Runtime,
    };

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    // The login profile talks, and sets a variable over two lines.
    std::fs::write(
        home.join(".profile"),
        "echo 'Welcome to the remote machine'\nexport RHO_UI_REMOTE='from the login\nprofile'\n",
    )
    .expect("a profile");
    let sshd = FakeSshd::start(&home);

    let target = sshd.target();
    let connect = || Daemon::connect(DaemonTarget::Ssh(target.clone()));
    block_on(async {
        let (first, second) = futures::join!(connect(), connect());
        let (daemon, _events) = first.expect("the fake daemon answers over the fake sshd");
        let (other, _other_events) = second.expect("a second connect at once");
        assert_eq!(daemon.link(), other.link(), "one connection for both");
        drop(other);
        assert_eq!(daemon.info().home(), Some(home.as_path()));
        let ssh = daemon.link().expect("a remote daemon's ssh link");
        let args = [
            OsStr::new("it's"),
            OsStr::from_bytes(b"a b\xff"),
            OsStr::new(""),
        ];
        let printed = ssh
            .run_script(r#"printf '%s\0' "$HOME" "$@""#, &args)
            .await
            .expect("a script runs on the machine");
        let got: Vec<&[u8]> = printed.split(|&byte| byte == 0).collect();
        assert_eq!(
            got,
            [home.as_os_str().as_bytes(), b"it's", b"a b\xff", b"", b""]
        );

        let sessions = daemon
            .list_sessions()
            .await
            .expect("a session list")
            .sessions;
        let titles: Vec<_> = sessions.iter().map(|session| session.title()).collect();
        assert_eq!(titles, [Some("first"), None]);

        daemon
            .new_session(
                Path::new("/w/a"),
                &[],
                Checkout::Local,
                OpenWith::on(Runtime::Rho),
            )
            .await
            .expect("a new session");
        drop(daemon);
        // Nothing holds the connection now; it lingers for the next.
        connect().await.expect("a connect after both daemons went");
    });
    assert_eq!(sshd.sign_ins(), 1, "one connection, made once");
    assert_eq!(
        fake.new_session_var("RHO_UI_REMOTE").as_deref(),
        Some("from the login\nprofile")
    );
    assert_eq!(
        fake.new_session_var("HOME"),
        Some(home.display().to_string())
    );
    assert_eq!(
        fake.new_session_var("CARGO_MANIFEST_DIR"),
        None,
        "this process's environment stays here"
    );
}

/// Updating rho over ssh has the daemon there do it, saying how it goes,
/// also one that refuses rho-ui for being older; `rho update`, which says
/// nothing, runs only where the daemon is from before rho 3.11.
#[cfg(unix)]
#[test]
fn an_update_over_ssh_goes_through_the_daemon_that_can() {
    use futures::{channel::mpsc, StreamExt as _};
    use rho_ui_core::{
        fake_daemon::{FakeDaemon, FakeUpdate, HostMethods, Script},
        DaemonUpdate, RestartCost, RhoInstall, UpdateProgress,
    };

    let update = |home: &std::path::Path, fake: &FakeDaemon| {
        install_rho(home, fake);
        fake.answer_updates(FakeUpdate::installs("99.0.0", &["Downloading rho"]));
        let sshd = FakeSshd::start(home);
        let (progress, said) = mpsc::unbounded();
        let updated = block_on(RhoInstall::Ssh(sshd.target()).update(None, progress));
        let said: Vec<UpdateProgress> = block_on(said.collect());
        let runs = std::fs::read_to_string(home.join("rho-runs")).unwrap_or_default();
        let by_hand = runs.lines().any(|run| run == "update");
        (updated.expect("the update"), said, by_hand)
    };
    let by_daemon = (
        Some(DaemonUpdate::Installed {
            waiting_for: 0,
            to: "99.0.0".to_owned(),
        }),
        vec![UpdateProgress::Said("Downloading rho".to_owned())],
        false,
    );
    let dir = tempfile::tempdir().expect("a temporary directory");

    let fake = FakeDaemon::start(Script::default());
    assert_eq!(update(&dir.path().join("accepts"), &fake), by_daemon);

    let fake = FakeDaemon::start(Script::default());
    let idle = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    fake.speak_older_protocol(idle, &dir.path().join("never"));
    assert_eq!(update(&dir.path().join("refuses"), &fake), by_daemon);

    let fake = FakeDaemon::start(Script {
        host: HostMethods::Missing,
        ..Script::default()
    });
    assert_eq!(
        update(&dir.path().join("before-3.11"), &fake),
        (None, Vec::new(), true)
    );
}

/// An update over an ssh link that goes quiet ends, saying so, rather than
/// wait for the network to give up on it.
#[cfg(unix)]
#[test]
fn an_update_over_a_link_that_stalls_ends() {
    use rho_ui_core::{
        fake_daemon::{Answers, FakeDaemon, Script},
        RhoInstall,
    };

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    fake.hold(Answers::Updates);
    let sshd = FakeSshd::start(&home);
    let (progress, _said) = futures::channel::mpsc::unbounded();
    let rho = RhoInstall::Ssh(sshd.target());
    let (updated, ()) = block_on(async {
        futures::join!(
            within(WAIT, "the update's end", rho.update(None, progress)),
            async {
                poll_until(WAIT, "the update", || fake.waiting(Answers::Updates) == 1).await;
                sshd.stall();
            }
        )
    });
    assert!(
        matches!(updated, Err(DaemonError::Offline(_))),
        "{updated:?}"
    );
}

/// A check over ssh that `rho` couldn't make is the daemon's to answer,
/// which may have the proxy a script lacks. The daemon may still run an
/// older rho than the newest, installed there.
#[cfg(unix)]
#[test]
fn a_check_over_ssh_that_fails_asks_the_daemon() {
    use rho_ui_core::{
        fake_daemon::{write_program, FakeCheck, FakeDaemon, Script},
        RhoCheck, RhoInstall, Update,
    };

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let rho = home.join(".local/bin/rho");
    let program = std::fs::read_to_string(&rho).expect("the fake rho");
    let program = program.replace(
        "\nesac",
        "\n  --version) echo 'rho 98.0.0' ;;\n  update*) echo 'Error: no way out' >&2; exit 1 ;;\nesac",
    );
    write_program(&rho, &program);
    let sshd = FakeSshd::start(&home);
    let latest = |version: &str| FakeCheck::Latest(version.to_owned());
    for (told, update) in [
        (
            latest("99.0.0"),
            Update::Available {
                latest: "99.0.0".to_owned(),
            },
        ),
        (latest("98.0.0"), Update::UpToDate),
        (
            FakeCheck::Fails("nor for the daemon".to_owned()),
            Update::Unknown("no way out".to_owned()),
        ),
    ] {
        fake.answer_update_checks(told);
        let found = block_on(RhoInstall::Ssh(sshd.target()).check());
        let current = "98.0.0".to_owned();
        assert_eq!(found, Ok(RhoCheck::Installed { current, update }));
    }
}

/// Gives the machine whose home is `home` a `rho` where the setup script
/// looks for a plain `rho` not on PATH, `~/.local/bin`, whose
/// `daemon status --json` reports `fake`'s socket. Each run adds a line to
/// `~/rho-runs`.
#[cfg(unix)]
fn install_rho(home: &std::path::Path, fake: &rho_ui_core::fake_daemon::FakeDaemon) {
    std::fs::create_dir_all(home.join(".local/bin")).expect("home");
    rho_ui_core::fake_daemon::write_program(
        &home.join(".local/bin/rho"),
        &format!(
            "#!/bin/sh\necho \"$*\" >> \"$HOME/rho-runs\"\ncase \"$*\" in\n  'daemon status --json') printf '{{\\n  \"pid\": 7,\\n  \"socket\": \"%s\"\\n}}\\n' '{}' ;;\nesac\n",
            fake.socket().display()
        ),
    );
}

/// A daemon over ssh sends what follows its hello answer as zstd: a
/// replay comes in a third of the bytes over a slow link. Unless
/// `RHO_PROTOCOL_COMPRESSION` is `off`, which turns it off for both the
/// client and the fake daemon in this process. The fake compresses at most
/// 32 connections at once, process-wide, as rho's daemon does: this test
/// binary holds far fewer.
#[cfg(unix)]
#[test]
fn a_daemon_over_ssh_sends_its_stream_compressed() {
    use rho_ui_core::fake_daemon::{FakeDaemon, Script};

    /// What every zstd frame starts with (RFC 8878).
    const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let sshd = FakeSshd::start(&home);
    block_on(async {
        let (daemon, _events) = Daemon::connect(DaemonTarget::Ssh(sshd.target()))
            .await
            .expect("the daemon over ssh");
        // An answer, to follow the hello's.
        daemon.list_sessions().await.expect("the sessions");
    });
    let starts = sshd.daemon_starts();
    let [start] = starts.as_slice() else {
        panic!("one daemon channel: {}", starts.len());
    };
    let answer = start
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("the hello answer's line");
    let off = std::env::var_os(rho_protocol::COMPRESSION_ENV)
        .is_some_and(|value| value.eq_ignore_ascii_case("off"));
    assert_eq!(
        start[answer + 1..].starts_with(&ZSTD_MAGIC),
        !off,
        "zstd after the hello answer unless turned off: {:?}",
        String::from_utf8_lossy(start)
    );
}

/// An ssh link nothing comes over says it stalled, and that it flows again
/// once something does. Connecting again while it is stalled opens a fresh
/// link beside it, one more sign-in, and reaches the daemon at the socket
/// learned before, without the setup script; closing the stalled link
/// then ends a request stuck on it as `Closed`, which is safe to send
/// again. A host the network can't reach is `Offline`, for trying again.
#[cfg(unix)]
#[test]
fn a_stalled_link_is_replaced_by_a_fresh_one_beside_it() {
    use rho_ui_core::{
        fake_daemon::{FakeDaemon, Script},
        DaemonEvent,
    };

    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let fake = FakeDaemon::start(Script::default());
    install_rho(&home, &fake);
    let sshd = FakeSshd::start(&home);
    let target = DaemonTarget::Ssh(sshd.target());
    let rho_runs = || {
        std::fs::read_to_string(home.join("rho-runs"))
            .expect("rho ran")
            .lines()
            .count()
    };
    block_on(async {
        let (daemon, mut events) = Daemon::connect(target.clone())
            .await
            .expect("the fake daemon answers over the fake sshd");
        let runs = rho_runs();

        sshd.stall();
        let stalled = within(WAIT, "a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        sshd.resume();
        let flowing = within(WAIT, "the link back", events.recv()).await;
        assert!(matches!(flowing, Some(DaemonEvent::Flowing)), "{flowing:?}");

        sshd.stall();
        let stuck = smol::spawn({
            let daemon = daemon.clone();
            async move { daemon.list_sessions().await }
        });
        let stalled = within(WAIT, "a stall", events.recv()).await;
        assert!(
            matches!(stalled, Some(DaemonEvent::Stalled { .. })),
            "{stalled:?}"
        );
        let (fresh, _fresh_events) = within(
            WAIT,
            "a fresh link",
            Box::pin(Daemon::connect_running(target)),
        )
        .await
        .expect("a fresh link reaches the daemon");
        assert_ne!(fresh.link(), daemon.link(), "a link of its own");
        assert_eq!(sshd.sign_ins(), 2);
        assert_eq!(rho_runs(), runs, "no setup script the second time");
        fresh
            .list_sessions()
            .await
            .expect("the fresh link carries requests");

        daemon.close();
        let stuck = within(WAIT, "the stuck request", stuck).await;
        assert_eq!(stuck.err(), Some(DaemonError::Closed));
    });

    sshd.unreachable();
    let offline = block_on(Daemon::connect_running(DaemonTarget::Ssh(sshd.target())));
    assert!(
        matches!(offline, Err(DaemonError::Offline(_))),
        "{offline:?}"
    );
}

/// A host that hangs up once it refused enough keys, as sshd does at its
/// `MaxAuthTries`, refused the user: an app that tried again would spend
/// all of the host's tries each time. A link that breaks after a refusal
/// is still worth trying again.
#[cfg(unix)]
#[test]
fn a_host_that_hangs_up_on_refused_keys_is_told_from_a_broken_link() {
    use rho_ui_core::Redial;

    let home = tempfile::tempdir().expect("a temporary directory");
    let fail = |sshd: &FakeSshd| {
        let target = sshd.target_with(HostKey::Known, &[ClientKey::Refused, ClientKey::Accepted]);
        block_on(Daemon::connect(DaemonTarget::Ssh(target)))
            .map(|_| ())
            .expect_err("the connection ended before the second key was taken")
    };
    let refused = fail(&FakeSshd::start_allowing(home.path(), 1));
    assert_eq!(refused.redial(), Redial::Stop, "{refused:?}");

    let sshd = FakeSshd::start(home.path());
    sshd.cut_at_offer(2);
    let broken = fail(&sshd);
    assert_eq!(broken.redial(), Redial::Again, "{broken:?}");
}

/// A script given up on before sshd confirms its session channel, as each
/// key typed in the project search gives up the last one's folder lookup,
/// still closes the channel once it opens. Left open, each would hold one
/// of the 10 sessions sshd allows the connection until it ends, and the
/// eleventh script would be refused.
#[cfg(unix)]
#[test]
fn a_script_dropped_while_its_session_opens_closes_it() {
    let home = tempfile::tempdir().expect("a temporary directory");
    let sshd = FakeSshd::start(home.path());
    block_on(async {
        let ssh = sshd.target().link().await.expect("the fake sshd answers");
        let ssh = rho_ui_core::Link::Ssh(ssh);
        sshd.hold_sessions();
        {
            let mut script = std::pin::pin!(ssh.run_script("true", &[""; 0]));
            assert!(
                futures::poll!(&mut script).is_pending(),
                "the script waits for its session"
            );
            within(
                WAIT,
                "the script's session being asked for",
                sshd.sessions_asked(1),
            )
            .await;
        }
        sshd.confirm_sessions();
        within(
            WAIT,
            "the dropped script's session closing",
            sshd.sessions_ended(),
        )
        .await;
    });
}

/// Twice as many scripts at once as sshd allows a connection sessions all
/// run: the connection runs a few at a time and the rest wait their
/// turn, where sshd would refuse those past its `MaxSessions`.
#[cfg(unix)]
#[test]
fn scripts_past_sshds_sessions_wait_their_turn() {
    use rho_ui_core::{fake_sshd::MAX_SESSIONS, Link};

    let home = tempfile::tempdir().expect("a temporary directory");
    let sshd = FakeSshd::start(home.path());
    block_on(async {
        let socket = sshd.target().link().await.expect("the fake sshd answers");
        let ssh = Link::Ssh(socket.clone());
        // Held, every session asked for counts as open until confirmed.
        sshd.hold_sessions();
        let scripts = futures::future::join_all(
            (0..2 * MAX_SESSIONS).map(|_| ssh.run_script("true", &[""; 0])),
        );
        let confirm = async {
            sshd.sessions_asked(1).await;
            // A round trip behind the sessions the scripts asked for, so
            // sshd has counted each, and refused those past its limit,
            // before it confirms any.
            assert!(
                socket.open_socket("/no/such/socket").await.is_err(),
                "nothing listens there"
            );
            sshd.confirm_sessions();
        };
        let (ran, ()) = within(WAIT, "the scripts", futures::future::join(scripts, confirm)).await;
        for ran in ran {
            ran.expect("a script that waited its turn runs");
        }
    });
}

/// Why connecting to `target` failed.
fn refusal(target: SshTarget) -> String {
    match block_on(Daemon::connect(DaemonTarget::Ssh(target))) {
        Err(DaemonError::Unreachable(why)) => why,
        Err(other) => panic!("not unreachable: {other:?}"),
        Ok(_) => panic!("connected"),
    }
}

/// A host key `known_hosts` doesn't vouch for stops the connection before
/// any key is offered, and a changed one names the line that differs.
#[test]
fn a_host_key_not_in_known_hosts_stops_the_connection_before_signing_in() {
    let home = tempfile::tempdir().expect("a temporary directory");
    let sshd = FakeSshd::start(home.path());
    let unknown = refusal(sshd.target_with(HostKey::Unknown, &[ClientKey::Accepted]));
    assert!(unknown.contains("known_hosts"), "{unknown}");
    let changed = refusal(sshd.target_with(HostKey::Changed, &[ClientKey::Accepted]));
    let line = format!("{}:2", sshd.known_hosts(HostKey::Changed).display());
    assert!(changed.contains(&line), "{changed}");
    assert_eq!(sshd.key_offers(), 0, "no key went to an unverified host");
}

/// Add asks before offering the user's key. Approval is specific to both
/// the lookup name and fingerprint; it isn't an exemption from revocation.
#[test]
fn approval_remembers_only_the_ssh_key_the_user_saw() {
    use std::fs;

    let home = tempfile::tempdir().expect("a temporary directory");
    let sshd = FakeSshd::start(home.path());
    let target = sshd.target_with(HostKey::Unknown, &[ClientKey::Accepted]);
    let path = sshd.known_hosts(HostKey::Unknown);
    let entry = fs::read_to_string(sshd.known_hosts(HostKey::Known)).expect("the host key");
    fs::write(&path, "# keep").expect("an unterminated comment");
    let Err(SshProblem::Trust(offer)) = block_on(target.sign_in(None)) else {
        panic!("expected the new host key")
    };
    assert_eq!(offer.name, format!("[127.0.0.1]:{}", sshd.port()));
    assert!(offer.fingerprint.starts_with("SHA256:"));
    let mut wrong_name = offer.clone();
    wrong_name.name.push('0');
    let mut wrong_key = offer.clone();
    wrong_key.fingerprint.push('0');
    for wrong in [wrong_name, wrong_key.clone()] {
        assert_eq!(
            block_on(target.sign_in(Some(wrong))),
            Err(SshProblem::Changed)
        );
    }
    assert_eq!(fs::read_to_string(&path).expect("no write"), "# keep");
    let changed = fs::read_to_string(sshd.known_hosts(HostKey::Changed)).expect("another key");
    for listing in [
        changed,
        format!("@revoked {entry}"),
        format!("@cert-authority {entry}"),
    ] {
        fs::write(&path, &listing).expect("a new listing");
        for trust in [None, Some(offer.clone())] {
            assert!(matches!(
                block_on(target.sign_in(trust)),
                Err(SshProblem::Changed | SshProblem::Failed(_))
            ));
        }
        assert_eq!(fs::read_to_string(&path).expect("no write"), listing);
    }
    assert_eq!(sshd.key_offers(), 0);
    fs::write(&path, "# keep").expect("restore the comment");
    let link = block_on(target.sign_in(Some(offer))).expect("approved");
    assert_eq!(
        fs::read_to_string(&path).expect("saved"),
        format!("# keep\n{entry}")
    );
    assert_eq!(block_on(target.link()).expect("shared session"), link);
    assert_eq!(
        block_on(target.sign_in(Some(wrong_key))),
        Err(SshProblem::Changed)
    );
    assert_eq!(sshd.key_offers(), 1);
    let fresh = sshd.target_with(HostKey::Unknown, &[ClientKey::Refused]);
    assert_eq!(block_on(fresh.sign_in(None)), Err(SshProblem::Rejected));
    assert_eq!(sshd.key_offers(), 2);
}

/// With no key the host accepts, signing in fails, and names a key file
/// it skipped for its passphrase.
#[test]
fn signing_in_with_no_accepted_key_names_the_key_that_needs_a_passphrase() {
    let home = tempfile::tempdir().expect("a temporary directory");
    let sshd = FakeSshd::start(home.path());
    let target = sshd.target_with(HostKey::Known, &[ClientKey::Refused, ClientKey::Encrypted]);
    let error = block_on(Daemon::connect(DaemonTarget::Ssh(target)))
        .map(|_| ())
        .expect_err("no accepted key");
    let rho_ui_core::SshFailure::KeyRejected {
        detail: why,
        offered: true,
        ..
    } = rho_ui_core::SshFailure::of("box", &error, rho_ui_core::Circumstances::default())
    else {
        panic!("expected a rejected key, got {error:?}")
    };
    let encrypted = sshd.key_file(ClientKey::Encrypted).display().to_string();
    assert!(why.contains(&format!("ssh-add {encrypted}")), "{why}");
    assert_eq!(
        sshd.key_offers(),
        1,
        "the refused key, not the encrypted one"
    );
}

/// Connects twice to the daemon on `$RHO_UI_LIVE_SSH`, an ssh destination
/// with rho installed (`$RHO_UI_LIVE_SSH_RHO` names its program there): the
/// second rides the first's connection. Each lists the saved sessions and
/// reads the host's home directory.
#[test]
#[ignore = "needs RHO_UI_LIVE_SSH, a host with rho, reached with the user's ssh setup"]
fn a_live_daemon_over_ssh() {
    let host = std::env::var("RHO_UI_LIVE_SSH").expect("RHO_UI_LIVE_SSH names an ssh host");
    let mut target = SshTarget::new(host);
    if let Ok(rho) = std::env::var("RHO_UI_LIVE_SSH_RHO") {
        target = target.with_rho(rho);
    }
    block_on(async {
        for attempt in ["first", "second"] {
            let started = std::time::Instant::now();
            let (daemon, _events) = Daemon::connect(DaemonTarget::Ssh(target.clone()))
                .await
                .unwrap_or_else(|error| panic!("{attempt} connect: {error}"));
            println!("{attempt} connect took {:?}", started.elapsed());
            daemon
                .list_sessions()
                .await
                .unwrap_or_else(|error| panic!("{attempt} list: {error}"));
            assert!(daemon.info().home().is_some(), "the host's home");
        }
    });
}
