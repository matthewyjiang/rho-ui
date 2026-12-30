//! A fake bridge and a real PTY. The shell commands below require Unix.
#![cfg(unix)]
use rho_mobile_core::{
    alacritty::{
        grid::Dimensions,
        index::{Column, Line, Point},
    },
    Client, FakeMachine, Terminal,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[track_caller]
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for shell");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn contains(shell: &Terminal, needle: &str) -> bool {
    text(shell).contains(needle)
}
fn text(shell: &Terminal) -> String {
    shell.screen(|s| {
        s.bounds_to_string(
            Point::new(Line(0), Column(0)),
            Point::new(s.bottommost_line(), s.last_column()),
        )
    })
}

#[test]
fn shells_keep_their_output_and_never_switch_input_on_disconnect() {
    let machine = FakeMachine::start();
    machine.save_pictures_session("atlas", "Atlas");
    let client = Client::new();
    client
        .connect(&machine.machine("desk".into()))
        .expect("connect");
    until(|| client.can_open_terminal("desk", "atlas"));
    let open = || smol::block_on(client.open_terminal("desk", "atlas", (92, 15))).expect("open");
    let first = open();
    first.write(b"test -f plot.png && printf '%048d\\n' 1\r");
    let line = format!("{:048}", 1);
    until(|| contains(&first, &line));
    first.resize(47, 44);
    first.resize(92, 15);
    assert!(
        contains(&first, &line),
        "rotation lost the end of a long line"
    );
    first.resize(47, 24);
    first.write(b"stty ");
    first.write(b"size\r");
    let second = open();
    second.write(b"exec sleep 60\r");
    until(|| smol::block_on(second.foreground()).as_deref() == Some("sleep"));
    smol::block_on(client.close_terminal(&second)).unwrap();
    assert!(second.ended(), "closed the foreground job");
    let returned = client
        .terminals("desk", "atlas")
        .pop()
        .expect("first shell");
    assert!(Arc::ptr_eq(&returned, &first), "returned to a new shell");
    until(|| contains(&returned, "24 47"));
    client.begin_suspend();
    client.resume_now();
    first.write(b"echo short-trip-$((7+2))\r");
    until(|| contains(&first, "short-trip-9"));
    client.suspend_now();
    until(|| first.ended());
    assert!(
        contains(&first, "short-trip-9"),
        "disconnect cleared output"
    );
    client.resume_now();
    until(|| client.can_open_terminal("desk", "atlas"));
    let next = open();
    first.write(b"echo stale\r");
    next.write(b"echo next-$((7+2))\r");
    until(|| contains(&next, "next-9"));
    assert!(!contains(&next, "stale"), "stale key went to the new shell");
}

#[test]
fn swipes_scroll_history_or_reach_the_foreground_program() {
    let machine = FakeMachine::start();
    machine.save_pictures_session("atlas", "Atlas");
    let client = Client::new();
    client
        .connect(&machine.machine("desk".into()))
        .expect("connect");
    until(|| client.can_open_terminal("desk", "atlas"));
    let shell = smol::block_on(client.open_terminal("desk", "atlas", (80, 6))).expect("open");
    shell.write(b"printf 'row-%s\\n' 1 2 3 4 5 6 7 8\r");
    until(|| contains(&shell, "row-8"));
    shell.scroll(2, 3, 4);
    assert_eq!(shell.screen(|s| s.grid().display_offset()), 2);
    // A tiny pager: read two down arrows, then turn on mouse tracking.
    shell.write(
        br#"(stty raw -echo
printf '\033[?1049h\033[?1h'
read_keys() { dd bs=1 count=$1 2>/dev/null; }
if [ "$(read_keys 6)" = "$(printf '\033OB\033OB')" ]; then
    printf '\033[?1000h\033[?1006h'
    [ "$(read_keys 10)" = "$(printf '\033[<64;4;5M')" ] && printf 'scrolled'
fi)"#,
    );
    shell.write(b"\r");
    until(|| shell.application_cursor());
    shell.scroll(-2, 3, 4);
    until(|| {
        shell.screen(|s| {
            s.mode()
                .contains(rho_mobile_core::alacritty::term::TermMode::SGR_MOUSE)
        })
    });
    shell.scroll(1, 3, 4);
    until(|| contains(&shell, "scrolled"));
}

/// A suspended screen takes only missing bytes. A fresh client replays the
/// same shell from scratch. Neither answers the cursor query from history.
#[test]
fn reattach_after_suspension_and_cold_start() {
    let machine = FakeMachine::start_kept();
    machine.save_pictures_session("atlas", "Atlas");
    let connect = || resume(&machine);
    let (client, shell) = connect();
    let fake = machine.shells();
    let id = "shell-1";
    fake.print_shell(id, &[b'\n'; 15]);
    fake.print_shell(id, b"first");
    until(|| contains(&shell, "first"));
    let paste = shell.writer().unwrap();
    client.suspend_now();
    until(|| !client.can_open_terminal("desk", "atlas"));
    until(|| !shell.attached());
    shell.scroll(1, 0, 0);
    shell.write(b"discard\r");
    assert_eq!(shell.screen(|s| s.grid().display_offset()), 1);
    shell.scroll(-1, 0, 0);
    fake.print_shell(id, b"\x1b[6n-second");
    client.resume_now();
    until(|| contains(&shell, "first-second"));
    paste(b"discard\r");
    drop(paste);
    shell.write(b"n");
    until(|| fake.shell_input(id) == b"n");
    client.suspend_now();
    until(|| !client.can_open_terminal("desk", "atlas"));
    drop((shell, client));
    let (client, shell) = connect();
    until(|| contains(&shell, "first-second"));
    fake.skip_shell_output(id, 500);
    fake.print_shell(id, b"third");
    until(|| contains(&shell, "Some output was missed") && contains(&shell, "third"));
    assert_eq!(fake.shell_input(id), b"n");
    smol::block_on(client.close_terminal(&shell)).unwrap();
    assert_eq!(fake.running_shells(), 0);
}

fn resume(machine: &FakeMachine) -> (Client, Arc<Terminal>) {
    let client = Client::new();
    client
        .connect(&machine.machine("desk".into()))
        .expect("connect to the machine");
    until(|| client.can_open_terminal("desk", "atlas"));
    let shell = smol::block_on(client.resume_terminal("desk", "atlas", (80, 15)))
        .expect("resume the terminal");
    (client, shell)
}

/// Eviction during a suspension leaves one gap before the retained tail,
/// even when the tail spans many reads. Input resumes on the same shell.
#[test]
fn a_long_absence_keeps_the_tail_and_marks_one_gap() {
    let machine = FakeMachine::start_kept();
    machine.save_pictures_session("atlas", "Atlas");
    let (client, shell) = resume(&machine);
    client.suspend_now();
    until(|| !client.can_open_terminal("desk", "atlas"));
    let fake = machine.shells();
    // Model the daemon's 2 MiB tail after a 3 MiB burst. NUL padding keeps
    // the gap on screen rather than scrolling it out of the viewport.
    fake.skip_shell_output("shell-1", 1 << 20);
    let mut tail = vec![0; 2 << 20];
    let last = tail.len() - 6;
    tail[last..].copy_from_slice(b"newest");
    fake.print_shell("shell-1", &tail);
    client.resume_now();
    until(|| contains(&shell, "newest"));
    let screen = text(&shell);
    let (before, _) = screen.split_once("newest").unwrap();
    assert_eq!(before.matches("Some output was missed").count(), 1);
    shell.write(b"k");
    until(|| fake.shell_input("shell-1") == b"k");
}

/// A retained exit is still readable after the old page or the entire app
/// disappeared. Never replace it with a new prompt before an explicit tap.
#[test]
fn a_shell_that_exited_while_away_shows_its_last_words() {
    for restart in [false, true] {
        let machine = FakeMachine::start_kept();
        machine.save_pictures_session("atlas", "Atlas");
        let (client, shell) = resume(&machine);
        client.suspend_now();
        until(|| !client.can_open_terminal("desk", "atlas"));
        let fake = machine.shells();
        fake.print_shell("shell-1", b"job complete");
        fake.exit_shell("shell-1");
        let (_client, shell) = if restart {
            drop((client, shell));
            resume(&machine)
        } else {
            client.resume_now();
            (client, shell)
        };
        assert_eq!(fake.running_shells(), 1, "opened a replacement shell");
        until(|| shell.ended());
        assert!(contains(&shell, "job complete"));
    }
}

/// Once expiry removes the entry, no further attach can recover it.
#[test]
fn an_expired_shell_stops_reconnecting() {
    let machine = FakeMachine::start_kept();
    machine.save_pictures_session("atlas", "Atlas");
    let (client, shell) = resume(&machine);
    client.suspend_now();
    until(|| !client.can_open_terminal("desk", "atlas"));
    machine.shells().expire_shell("shell-1");
    client.resume_now();
    until(|| shell.ended());
    assert_eq!(machine.shells().running_shells(), 0);
}
