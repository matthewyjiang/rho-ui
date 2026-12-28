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

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for shell");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn contains(shell: &Terminal, needle: &str) -> bool {
    shell.screen(|s| {
        s.bounds_to_string(
            Point::new(Line(0), Column(0)),
            Point::new(s.bottommost_line(), s.last_column()),
        )
        .contains(needle)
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
    let open = || {
        client
            .open_terminal("desk", "atlas", (92, 15))
            .expect("open")
    };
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
    client.close_terminal(&second);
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
