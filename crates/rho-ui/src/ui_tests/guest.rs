use std::{
    io::{Read as _, Write as _},
    net::TcpStream,
    thread,
};

use gpui_kit::test::TestWindowExt as _;
use rho_ui_core::{
    fake_daemon::{Delivered, Script},
    Entry, Origin, RhoNotice, RunState, SessionId,
};

use super::{is_visible, last_reply, Harness, WAIT};
use crate::guest::{Role, Snapshot};

const ORIGIN: &str = "http://127.0.0.1:0";

fn feed(
    ui: &mut Harness,
    address: std::net::SocketAddr,
    token: &str,
    prompt: Option<&str>,
) -> Snapshot {
    let body = serde_json::json!({"token":token, "prompt":prompt}).to_string();
    let request = thread::spawn(move || {
        let mut socket = TcpStream::connect(address).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        write!(socket, "POST /guest/feed HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "{}",
            response.lines().next().unwrap_or_default()
        );
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    });
    ui.wait_until("guest response", |_, _, _| request.is_finished());
    request.join().unwrap()
}

#[test]
fn guest_shares_only_the_open_conversation() {
    let mut ui = Harness::start("guest-share", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("attached", |s| !s.is_replaying() && !s.entries().is_empty());
    ui.fake().deliver_messages(
        &SessionId::from("old"),
        &[Delivered::Message(
            Origin::Rho(RhoNotice::Restart),
            "private notice",
        )],
        "public answer",
    );
    ui.wait_for_session(
        "answer",
        |s| matches!(s.entries().last(),Some(Entry::Agent(m)) if m.text()=="public answer"),
    );
    ui.type_in("owner draft");
    super::open_from_menu(&mut ui, "Share session…");
    ui.wait_until("share setup", |window, _, _| {
        is_visible(window, "share-create")
    });
    ui.act(|window, cx| window.input(ORIGIN, cx));
    ui.cx.advance_clock(std::time::Duration::from_secs(1));
    ui.shot("setup");
    ui.click("share-prompt");
    ui.shot("warning");
    ui.click("share-create");
    ui.wait_until("active share", |window, _, _| {
        is_visible(window, "share-copy")
    });
    ui.shot("active");
    ui.click("share-copy");
    let link = ui
        .cx
        .update(|cx| cx.read_from_clipboard().unwrap().text().unwrap());
    let (host, token) = link
        .strip_prefix("http://")
        .unwrap()
        .split_once("/guest#")
        .unwrap();
    let address = host.parse().unwrap();
    let history = feed(&mut ui, address, token, None);
    assert!(history.writable);
    assert_eq!(history.messages.len(), 2);
    assert_eq!(history.messages[1].text, "public answer");
    ui.act(|window, cx| window.press("escape", cx));
    feed(&mut ui, address, token, Some("/compact"));
    ui.wait_until("owner alone gets the approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.composer_text(), "owner draft");
    assert!(ui
        .session()
        .entries()
        .iter()
        .any(|entry| matches!(entry,Entry::User(message) if message.text()=="Guest: /compact")));
    ui.click("approval-allow-once");
    ui.wait_for_session("guest prompt answered", |s| s.state() == &RunState::Idle);
    let updated = feed(&mut ui, address, token, None);
    assert_eq!(updated.messages[2].text, "Guest: /compact");
    assert_eq!(updated.messages.last().unwrap().role, Role::Assistant);
    assert_eq!(updated.messages.last().unwrap().text, last_reply(&mut ui));
    ui.click("open-limits");
    assert!(TcpStream::connect(address).is_err());
}
