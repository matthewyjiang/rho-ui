//! A machine's sign-ins as its connections come and go (`auths.rs`).

use rho_ui_core::{fake_daemon::Answers, AuthStatus};

use super::*;
use crate::{auths::Profiles, machines::MachineId};

/// An answer still on its way from a connection since replaced lands
/// nowhere: the profiles the machine's new connection read stay. `Auths`
/// takes the new connection itself, as a stalled link's takeover gives it,
/// since a daemon restart would end the held answer first.
#[test]
fn a_late_answer_from_a_replaced_connection_is_dropped() {
    let mut ui = Harness::start("late-sign-ins", Script::default());
    let fresh = FakeDaemon::start(Script {
        signed_out: true,
        ..Script::default()
    });
    let local = MachineId::local();
    let key = |cx: &App, app: &RhoApp| match app.auths().read(cx).profiles(&local) {
        Some(Profiles::Ready(profiles)) => profiles
            .iter()
            .find(|profile| profile.auth == KEY_AUTH)
            .map(|profile| profile.status),
        _ => None,
    };
    ui.wait_until("signed in", |_, cx, app| {
        key(cx, app) == Some(AuthStatus::SignedIn)
    });

    // A read on this connection waits, signed in, while the machine
    // connects afresh, to a daemon signed out.
    ui.fake().hold(Answers::AuthLists);
    let app = ui.app.clone();
    let auths = ui.cx.update(|cx| app.read(cx).auths().clone());
    let old = ui.cx.update(|cx| {
        auths.update(cx, |auths, cx| auths.refresh(&local, cx));
        auths.read(cx).daemon(&local).expect("connected")
    });
    ui.wait_for_daemon("the read waiting", |fake| {
        fake.waiting(Answers::AuthLists) == 1
    });
    let target = fresh.target();
    let (machine, entity) = (local.clone(), auths.clone());
    ui.cx.update(|cx| {
        cx.spawn(async move |cx| {
            let (daemon, _events) = Daemon::connect(target).await.expect("it connects");
            entity.update(cx, |auths, cx| auths.connected(&machine, daemon, cx));
        })
        .detach();
    });
    ui.wait_until("the new connection's read", |_, cx, app| {
        key(cx, app) == Some(AuthStatus::SignedOut)
    });

    // The old read answers. A connection answers in the order asked, so
    // once reads sent after it, as the refresh's own are, have answered,
    // the refresh has too, and the frame runs what it does with them.
    ui.fake().release(Answers::AuthLists);
    ui.wait_for_daemon("the old read answered", |fake| {
        fake.waiting(Answers::AuthLists) == 0
    });
    let answered = Rc::new(Cell::new(false));
    let done = Rc::clone(&answered);
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let _ = old.auths().await;
            let _ = old.credential_store().await;
            done.set(true);
        })
        .detach();
    });
    ui.wait_until("the old connection's answers", |_, _, _| answered.get());
    ui.frame();
    let now = ui.cx.update(|cx| key(cx, app.read(cx)));
    assert_eq!(now, Some(AuthStatus::SignedOut), "the old answer landed");
}
