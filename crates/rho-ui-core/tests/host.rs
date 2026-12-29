//! `Host` against the fake daemon, which serves rho-protocol's real host
//! streams over a real Unix socket on the test's own files.

use std::{
    io::{BufRead as _, BufReader, Write as _},
    path::Path,
    time::Duration,
};

use rho_protocol::PullRequestCustomAction;
#[cfg(unix)]
use rho_ui_core::{fake_daemon::HostMethods, MAX_SHELLS};
use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Script, WIDGETS_HEAD},
    Daemon, DaemonError, DaemonEvents, ForgeActParams, ForgeFetchError, ForgeKind,
    ForgePullRequestAction, ForgeSource, ForgeState, FsWriteOver, Host, HostError, HostFile,
    HostPath, HostWrite, ListedForge, PullRequestId, Shells,
};
use smol::block_on;

#[cfg_attr(not(unix), expect(dead_code, reason = "Unix tests use WAIT"))]
mod support;
#[cfg(unix)]
use support::poll_until;
use support::within;

/// More than the daemon holds unread on one stream (1 MiB), so a read
/// takes several stream reads.
const BIG: usize = (5 << 20) / 2;

/// A connection to `fake`, kept open while its daemon and events are,
/// and its host calls.
async fn connect(fake: &FakeDaemon) -> (Daemon, DaemonEvents, Host) {
    let (daemon, events) = Daemon::connect(fake.target())
        .await
        .expect("the fake daemon answers the handshake");
    let host = daemon
        .host()
        .cloned()
        .expect("the fake daemon serves host calls");
    (daemon, events, host)
}

/// A connection to `fake`, kept open while its daemon and events are,
/// and its terminals.
async fn connect_shells(fake: &FakeDaemon) -> (Daemon, DaemonEvents, Shells) {
    let (daemon, events, _) = connect(fake).await;
    let shells = daemon
        .shells()
        .cloned()
        .expect("the fake daemon runs shells");
    (daemon, events, shells)
}

/// Writes `big` in `folder`, `len` bytes that don't repeat every
/// mebibyte, so a piece read out of place shows; returns them.
fn write_big(folder: &Path, len: usize) -> Vec<u8> {
    let bytes: Vec<u8> = (0..len)
        .map(|i| u8::try_from(i % 251).expect("below 251"))
        .collect();
    std::fs::write(folder.join("big"), &bytes).expect("the test folder takes a file");
    bytes
}

/// Whether `read` came whole as `bytes`, or why it failed: a summary
/// that a failed assertion prints instead of mebibytes.
fn whole(read: Result<HostFile, HostError>, bytes: &[u8]) -> Result<bool, HostError> {
    read.map(|file| matches!(file, HostFile::Bytes(read) if read == bytes))
}

/// A file larger than a stream holds reads whole, in order, through
/// several stream reads; one larger than the limit asked is too large,
/// and a listing cut at its limit says so.
#[test]
fn a_streamed_read_comes_whole_or_too_large() {
    let folder = tempfile::tempdir().unwrap();
    let bytes = write_big(folder.path(), BIG);
    std::fs::write(folder.path().join("small"), "hi").unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        let limit = u64::try_from(BIG).unwrap();
        assert_eq!(
            whole(host.read(folder.path(), "big", limit).await, &bytes),
            Ok(true)
        );
        assert_eq!(
            host.read(folder.path(), "big", limit - 1).await,
            Ok(HostFile::TooLarge),
        );
        assert_eq!(
            host.read(folder.path(), "missing", limit).await,
            Ok(HostFile::Gone),
        );

        let all = host.files(folder.path(), 1 << 20).await.unwrap();
        let mut paths = all.paths.clone();
        paths.sort();
        assert_eq!(
            (paths, all.truncated),
            (vec!["big".into(), "small".into()], false)
        );
        // Room for either path and its NUL, but not both.
        let cut = host.files(folder.path(), 7).await.unwrap();
        assert_eq!((cut.paths.len(), cut.truncated), (1, true));
    });
}

/// A text over what one message holds is refused before any of it goes, so
/// the connection, which the daemon would end over it, stays.
#[test]
fn a_text_too_long_to_send_is_refused_here() {
    let folder = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events, host) = connect(&fake).await;
        assert!(daemon.info().writes_files());
        let write = |text: String| host.write(folder.path(), "new", text, FsWriteOver::Nothing);
        // Each quote travels as two characters.
        let refused = write("\"".repeat(9 << 20)).await;
        assert!(
            matches!(refused, Err(HostError::TooLong { limit, .. }) if limit == 16 << 20),
            "{refused:?}"
        );
        assert_eq!(write("short".to_owned()).await, Ok(HostWrite::Written));
        assert_eq!(std::fs::read(folder.path().join("new")).unwrap(), b"short");
    });
}

/// A file read whole, however big, comes in order, piece by piece, with
/// the size it had when it opened, through several stream reads; a small
/// one in the answer itself; nothing there reads as none.
#[test]
fn a_whole_read_comes_in_pieces_with_its_size() {
    let folder = tempfile::tempdir().unwrap();
    let bytes = write_big(folder.path(), BIG);
    std::fs::write(folder.path().join("small"), "hi").unwrap();
    let fake = FakeDaemon::start(Script::default());
    let path = |name: &str| {
        folder
            .path()
            .join(name)
            .to_str()
            .unwrap()
            .replace('\\', "/")
    };
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        for (name, want) in [("big", bytes.as_slice()), ("small", b"hi".as_slice())] {
            let mut file = host.read_whole(&path(name)).await.unwrap().unwrap();
            assert_eq!(file.size(), u64::try_from(want.len()).unwrap(), "{name}");
            let mut read = Vec::new();
            let mut pieces = 0;
            while let Some(piece) = file.next().await.unwrap() {
                read.extend(piece);
                pieces += 1;
            }
            assert!(read == want, "{name} came whole, in order");
            assert_eq!(pieces > 1, name == "big", "{name} in {pieces} pieces");
        }
        assert!(host.read_whole(&path("missing")).await.unwrap().is_none());
    });
}

/// A read dropped at any point, before the daemon answers with its stream
/// or partway through it, closes the stream: the connection never runs
/// out of the streams it may hold open (64), so a read after more than
/// that many dropped either way still comes whole.
#[test]
fn a_dropped_read_closes_its_stream() {
    const DROPPED: usize = 70;
    let folder = tempfile::tempdir().unwrap();
    let bytes = write_big(folder.path(), BIG);
    let big = folder.path().join("big");
    let big = big.to_str().expect("a UTF-8 path").replace('\\', "/");
    let fake = FakeDaemon::start(Script::default());
    let limit = u64::try_from(BIG).unwrap();
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        // Asked, then dropped before its answer can come.
        for _ in 0..DROPPED {
            let mut read = Box::pin(host.read(folder.path(), "big", limit));
            assert!(
                futures::poll!(read.as_mut()).is_pending(),
                "not answered yet"
            );
        }
        comes_whole(&host, folder.path(), &bytes).await;

        // Dropped partway: its first mebibyte read, the rest held.
        fake.hold(Answers::FileStreams);
        for _ in 0..DROPPED {
            let mut file = host
                .read_whole(&big)
                .await
                .expect("the read starts")
                .expect("the file is there");
            let first = file.next().await.expect("its first piece");
            assert!(first.is_some_and(|piece| piece.len() < BIG), "partway");
        }
        fake.release(Answers::FileStreams);
        comes_whole(&host, folder.path(), &bytes).await;
    });
}

/// Reads `folder`'s file `big`, `bytes`, until it comes whole: the closes
/// of reads dropped before go on in the background, and the connection
/// takes a stream again once they're through.
async fn comes_whole(host: &Host, folder: &Path, bytes: &[u8]) {
    let limit = u64::try_from(bytes.len()).expect("a length fits in 64 bits");
    within(SHELL_WAIT, "a whole read", async {
        loop {
            match whole(host.read(folder, "big", limit).await, bytes) {
                Ok(true) => break,
                Ok(false) => panic!("the read came changed"),
                Err(HostError::Daemon(DaemonError::Refused(why)))
                    if why.contains("host streams") =>
                {
                    // timing-ok: the poll interval inside the SHELL_WAIT tripwire
                    smol::Timer::after(Duration::from_millis(10)).await;
                }
                Err(other) => panic!("the read failed: {other}"),
            }
        }
    })
    .await;
}

/// Serves `/big`, one byte over the most a picture may have, and a 404
/// for any other path, over HTTP on this machine; returns its address.
fn serve_big_picture() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port on loopback");
    let address = format!(
        "http://{}",
        listener
            .local_addr()
            .expect("a bound listener has an address")
    );
    let big = usize::try_from(rho_protocol::FORGE_FETCH_MAX_BYTES).expect("10 MiB fits") + 1;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
            let request = lines.next().unwrap_or_default();
            for line in lines.by_ref() {
                if line.is_empty() {
                    break;
                }
            }
            let body = if request.starts_with("GET /big ") {
                vec![0; big]
            } else {
                let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                continue;
            };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    address
}

/// A picture over the most rho fetches is refused, as asking again won't
/// help; one the server lacks failed this time.
#[test]
fn a_picture_too_big_is_refused_and_a_missing_one_fails() {
    let pictures = serve_big_picture();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        let big = host
            .fetch(&format!("{pictures}/big"), "127.0.0.1", None)
            .await;
        assert_eq!(
            big,
            Err(ForgeFetchError::Refused(
                "The picture is over 10 MiB.".to_owned()
            ))
        );
        let gone = host
            .fetch(&format!("{pictures}/gone"), "127.0.0.1", None)
            .await;
        assert!(matches!(gone, Err(ForgeFetchError::Failed(_))), "{gone:?}");
    });
}

/// How long a test waits on a shell before it fails: far longer than one
/// on this machine takes to answer.
const SHELL_WAIT: Duration = Duration::from_secs(30);

/// Reads `shell`'s output until it holds `want`, and returns all it read.
#[cfg(unix)]
async fn read_until(shell: &mut rho_ui_core::HostShell, want: &str) -> String {
    let mut printed = Vec::new();
    // Where the search starts: the bytes before it were searched, and
    // searching 3 MiB again for each read is quadratic.
    let mut searched = 0;
    within(SHELL_WAIT, &format!("the shell printing {want:?}"), async {
        while let Some(bytes) = shell.output.recv().await {
            printed.extend(bytes);
            if printed[searched..]
                .windows(want.len())
                .any(|window| window == want.as_bytes())
            {
                return;
            }
            searched = printed.len().saturating_sub(want.len());
        }
        panic!(
            "the shell ended before printing {want:?}: {:?}",
            String::from_utf8_lossy(&printed)
        );
    })
    .await;
    String::from_utf8_lossy(&printed).into_owned()
}

/// Waits until `fake` runs `shells` shells.
#[cfg(unix)]
async fn running(fake: &FakeDaemon, shells: usize) {
    poll_until(SHELL_WAIT, &format!("{shells} shells running"), || {
        fake.running_shells() == shells
    })
    .await;
}

/// A terminal's shell runs through the daemon in its folder, with the
/// variables given, at the size it was last given, in order with what is
/// typed; all it prints comes, however much, though the daemon holds only
/// 64 KiB of it unread; the daemon names the program in its foreground;
/// and its exit ends it. So it does, but for the name, through a daemon
/// that neither queues reads nor names that program.
#[cfg(unix)]
#[test]
fn a_shell_runs_through_the_daemon() {
    for host in [HostMethods::Served, HostMethods::ShellAlone] {
        let work = tempfile::tempdir().unwrap();
        let fake = FakeDaemon::start(Script {
            host,
            ..Script::default()
        });
        block_on(async {
            let (_daemon, _events, shells) = connect_shells(&fake).await;
            // A `TERM` here, as in the environment of a rho-ui started from a
            // terminal, doesn't outdo the terminal's own.
            let variables = vec![
                ("RHO_UI_GIVEN".to_owned(), "given".to_owned()),
                ("TERM".to_owned(), "dumb".to_owned()),
            ];
            let mut shell = shells.open(work.path(), "xterm-256color", (80, 24), variables);
            shell.control.resize(100, 30);
            // 3 MiB of `#` (`\043`, which the echoed command and a temporary
            // folder's name lack).
            shell.input.write(
                b"echo \"size=$(stty size)\"; echo \"pwd=$(pwd)\"; echo \"given=$RHO_UI_GIVEN\"; echo \"term=$TERM\"; \
              head -c 3145728 /dev/zero | tr '\\0' '\\043'; echo DONE-$((6*7))\n",
            );
            let printed = read_until(&mut shell, "DONE-42").await;
            let foreground = shell.control.foreground().await;
            match host {
                // `sh`, which macOS runs as bash.
                HostMethods::Served => assert!(foreground.is_some_and(|name| !name.is_empty())),
                _ => assert_eq!(foreground, None),
            }
            shell.input.write(b"exit\n");
            within(SHELL_WAIT, "the shell's end", shell.ended.wait())
                .await
                .expect("the shell exits");
            // Each answer is labelled: the terminal echoes the typed line.
            assert!(printed.contains("size=30 100\r\n"), "{printed:?}");
            let work = rho_ui_core::platform::canonicalize(work.path()).unwrap();
            assert!(
                printed.contains(&format!("pwd={}\r\n", work.display())),
                "{printed:?}"
            );
            assert!(printed.contains("given=given\r\n"), "{printed:?}");
            assert!(printed.contains("term=xterm-256color\r\n"), "{printed:?}");
            assert_eq!(printed.matches('#').count(), 3 << 20);
        });
    }
}

/// A shell's last words come before its end, though the daemon took none
/// of them until the shell exited. On Unix a job it left in the
/// background, which its exit doesn't stop, holds the terminal open; on
/// Windows its console stays open until the fake closes it.
#[test]
fn a_shells_last_words_come_before_its_end() {
    let work = tempfile::tempdir().expect("a temporary folder");
    let fake = FakeDaemon::start(Script::default());
    #[cfg(unix)]
    {
        // The job ends once the folder goes, with the test.
        std::fs::write(work.path().join("held"), "").expect("the folder takes a file");
        let program = work.path().join("shell");
        rho_ui_core::fake_daemon::write_program(
            &program,
            "#!/bin/sh\ntrap '' HUP\nwhile [ -e held ]; do sleep 1; done &\nprintf 'last-words'\n",
        );
        fake.set_shell(&program);
    }
    fake.take_shell_output_after_exit();
    block_on(async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let mut shell = shells.open(work.path(), "xterm-256color", (80, 24), Vec::new());
        // The console first asks where its cursor is, and waits to be told.
        // The echoed command lacks what it prints.
        #[cfg(windows)]
        shell.input.write(b"\x1b[1;1Recho last-^words& exit\r\n");
        let printed = within(SHELL_WAIT, "the end of its output", async {
            let mut printed = Vec::new();
            while let Some(bytes) = shell.output.recv().await {
                printed.extend(bytes);
            }
            printed
        })
        .await;
        within(SHELL_WAIT, "the shell's end", shell.ended.wait())
            .await
            .expect("the shell exits");
        let printed = String::from_utf8_lossy(&printed);
        // A Windows console draws its screen around it.
        if cfg!(windows) {
            assert!(printed.contains("last-words"), "{printed:?}");
        } else {
            assert_eq!(printed, "last-words");
        }
    });
}

/// Input the daemon refuses as full, as while a shell hasn't read 12 MiB
/// of it, goes again, in order with the rest it refused and before
/// anything typed after: none is lost.
#[cfg(unix)]
#[test]
fn input_refused_as_full_goes_again_in_order() {
    let work = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let mut shell = shells.open(work.path(), "xterm-256color", (80, 24), Vec::new());
        fake.refuse_shell_input(2);
        shell.input.write(b"echo one");
        shell.input.write(b"-$((1+1))\n");
        read_until(&mut shell, "one-2").await;
    });
}

/// Only the bytes applied before a disconnect count. Bytes waiting on the
/// old reader replay, but its input never follows it to the next connection.
#[cfg(unix)]
#[test]
fn a_kept_shell_resumes_at_the_screen_not_the_reader() {
    let work = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    fake.enable_kept_shells();
    block_on(within(SHELL_WAIT, "resume a kept shell", async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let (mut shell, window) = shells
            .open_kept(work.path(), "xterm", (80, 24), Vec::new())
            .await
            .unwrap();
        let id = window.unwrap().id;
        fake.print_shell(&id, b"first");
        assert_eq!(shell.output.recv_at().await, Some((0, b"first".to_vec())));
        shell.input.write(b"k");
        poll_until(SHELL_WAIT, "the first key", || {
            fake.shell_input(&id) == b"k"
        })
        .await;
        fake.refuse_shell_input(usize::MAX);
        shell.input.write(b"pending");
        poll_until(SHELL_WAIT, "the refused key", || {
            fake.remaining_shell_refusals() < usize::MAX
        })
        .await;
        fake.print_shell(&id, b"second");
        fake.crash();
        assert!(shell.ended.wait().await.is_err());
        fake.refuse_shell_input(0);
        fake.print_shell(&id, b"third");
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        assert_eq!(shells.list().await.unwrap()[0].shell.id, id);
        let (mut resumed, window) = shells.attach(id.clone(), 5).await.unwrap();
        assert_eq!(window.next, 16);
        assert_eq!(
            resumed.output.recv_at().await,
            Some((5, b"secondthird".to_vec()))
        );
        shell.input.write(b"old");
        resumed.input.write(b"n");
        poll_until(SHELL_WAIT, "the second key", || {
            fake.shell_input(&id) == b"kn"
        })
        .await;
        shells.end(id).await.unwrap();
        assert_eq!(
            shells.list().await.unwrap(),
            Vec::<rho_ui_core::ListedShell>::new()
        );
    }));
}

/// A jump can happen before attachment or while a read waits. Neither
/// should leave the reader waiting for bytes that no longer exist.
#[cfg(unix)]
#[test]
fn a_kept_shell_exposes_gaps_in_absolute_offsets() {
    let work = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    fake.enable_kept_shells();
    block_on(within(SHELL_WAIT, "read past a gap", async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let (shell, window) = shells
            .open_kept(work.path(), "xterm", (80, 24), Vec::new())
            .await
            .unwrap();
        drop(shell);
        let id = window.unwrap().id;
        fake.skip_shell_output(&id, 100);
        fake.print_shell(&id, b"one");
        let (mut attached, window) = shells.attach(id.clone(), 0).await.unwrap();
        assert_eq!(window.first, 100);
        assert_eq!(
            attached.output.recv_at().await,
            Some((100, b"one".to_vec()))
        );
        fake.skip_shell_output(&id, 200);
        fake.print_shell(&id, b"two");
        assert_eq!(
            attached.output.recv_at().await,
            Some((303, b"two".to_vec()))
        );
    }));
}

/// A machine runs `MAX_SHELLS` terminals at once, so they leave the
/// connection's host streams room for file reads and the like: one more
/// says so and never reaches the daemon, until one of them goes, which
/// frees its room at once.
#[cfg(unix)]
#[test]
fn a_machine_runs_max_shells_at_once() {
    let work = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let open = || shells.open(work.path(), "xterm-256color", (80, 24), Vec::new());
        let mut held: Vec<_> = (0..MAX_SHELLS).map(|_| open()).collect();
        running(&fake, MAX_SHELLS).await;
        let why = "10 terminals are open there already";
        assert_eq!(shells.refusal().as_deref(), Some(why));
        let ended = within(SHELL_WAIT, "the refused shell's end", open().ended.wait()).await;
        assert!(
            matches!(&ended, Err(rho_ui_core::ShellError::NotStarted(said)) if said == why),
            "{ended:?}"
        );
        assert_eq!(fake.running_shells(), MAX_SHELLS);

        held.pop();
        assert_eq!(shells.refusal(), None);
        let mut shell = open();
        shell.input.write(b"echo up-$((1+1))\n");
        read_until(&mut shell, "up-2").await;
    });
}

/// The shell goes when its terminal does, as on a terminal window closed,
/// and when the connection does, which says the shell stopped rather than
/// that it exited.
#[cfg(unix)]
#[test]
fn a_shell_ends_with_its_terminal_or_its_connection() {
    let work = tempfile::tempdir().unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (_daemon, _events, shells) = connect_shells(&fake).await;
        let mut shell = shells.open(work.path(), "xterm-256color", (80, 24), Vec::new());
        shell.input.write(b"echo up-$((1+1))\n");
        read_until(&mut shell, "up-2").await;
        drop(shell);
        running(&fake, 0).await;

        let mut shell = shells.open(work.path(), "xterm-256color", (80, 24), Vec::new());
        shell.input.write(b"echo up-$((1+1))\n");
        read_until(&mut shell, "up-2").await;
        fake.crash();
        let ended = within(SHELL_WAIT, "the shell's end", shell.ended.wait()).await;
        assert!(
            matches!(ended, Err(rho_ui_core::ShellError::Stopped(_))),
            "{ended:?}"
        );
        running(&fake, 0).await;
    });
}

#[cfg(unix)]
#[path = "host/bounds.rs"]
mod bounds;

/// A pinned custom action, like a merge, is done only with the head and the
/// `seen` its summary has now; one that isn't pinned needs neither.
#[test]
fn a_pinned_action_sends_what_the_person_saw() {
    let fake = FakeDaemon::start(Script::default());
    fake.set_forges(vec![ListedForge::new(
        "github.com",
        "Forge",
        ForgeKind::Adapter {
            program: HostPath::new("/stub/forge"),
        },
        ForgeSource::Config,
        ForgeState::Ready { version: None },
    )]);
    fake.open_pull_request(&"s1".into(), "");
    fake.edit_pull_request_details(|detail| {
        let mut pinned = PullRequestCustomAction::new("queue", "Queue");
        pinned.pinned = true;
        detail.custom_actions = vec![pinned, PullRequestCustomAction::new("rebase", "Rebase")];
        detail.summary.seen = Some("heads-2".to_owned());
    });
    let custom = |id: &str, head: Option<&str>, seen: Option<&str>| {
        let action = ForgePullRequestAction::Custom {
            id: id.to_owned(),
            head_oid: head.map(str::to_owned),
        };
        let pr = PullRequestId::new("github.com", "acme", "widgets", 12);
        ForgeActParams::new(pr, action).with_seen(seen.map(str::to_owned))
    };
    let head = Some(WIDGETS_HEAD);
    block_on(async {
        let (_daemon, _events, host) = connect(&fake).await;
        for (act, done) in [
            (custom("queue", head, Some("heads-2")), true),
            (custom("queue", head, Some("heads-1")), false),
            (custom("queue", head, None), false),
            (custom("rebase", None, None), true),
        ] {
            let result = host.act_on_pull_request(&act).await;
            assert_eq!(result.is_ok(), done, "{act:?}: {result:?}");
        }
        let done = fake.pull_request_actions();
        let seen: Vec<_> = done.iter().map(|acted| acted.seen.as_deref()).collect();
        assert_eq!(seen, [Some("heads-2"), None]);
    });
}
