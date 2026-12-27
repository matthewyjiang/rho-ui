//! Links to sessions in messages (`transcript/session_links.rs`).

use gpui_kit::test::ElementSnapshot;
use rho_ui_core::{
    fake_daemon::{Delivered, Started},
    JobFeed,
};

use super::*;

const LONG: &str = "Keep the reader's place in a long transcript when older messages load above it";

/// The session links on screen that show `title`.
fn links(ui: &mut Harness, title: &str) -> Vec<ElementSnapshot> {
    // Kit's link isn't registered itself, only what it holds.
    let in_link = |element: &ElementSnapshot| {
        let mut path = element.path().iter();
        path.any(|id| id.to_string().starts_with("session-link-"))
    };
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, _| {
            (window.find_all_by_label(title).into_iter())
                .filter(|element| in_link(element) && element.visible())
                .collect()
        })
        .expect("window is open")
}

fn wait_for_links(ui: &mut Harness, title: &str, count: usize) -> Vec<ElementSnapshot> {
    advance_until(ui, JobFeed::POLL, title, |ui| {
        links(ui, title).len() == count
    });
    ui.settle();
    links(ui, title)
}

fn bounds(ui: &mut Harness, id: &'static str) -> Bounds<Pixels> {
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, _| window.find(id).bounds())
        .expect("window is open")
}

/// A reply's links to sessions say their titles as they are now, in a
/// sentence, a list and a table, and a click opens one as its row does. A new
/// title that takes more lines moves what comes after it, and one too long for
/// a phone is cut. A session that isn't listed keeps the agent's label, and a
/// click on it opens nothing.
#[test]
fn a_reply_links_the_sessions_it_mentions() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.start_session("s1", "w1", "Fold fix", Started::Idle);
    daemon.start_session("s1", "w2", "Menu", Started::Idle);
    let reply = "[the fold worker](rho:session/w1) waits for [the menu worker](rho:session/w2), \
        and [an old one](rho:session/gone) is over.\n\n\
        - [x] **[the fold worker](rho:session/laptop:w1)** is ready for review\n\n\
        | Session | State |\n|---|---|\n| [the fold worker](rho:session/w1) | Ready |\n";
    let session = "s1".into();
    daemon.deliver_messages(&session, &[Delivered::Prompt("How is it going?")], reply);
    daemon.deliver_messages(&session, &[Delivered::Prompt("Thanks.")], "Any time.");
    let target = daemon.target();
    let mut ui = Harness::open_with("session-links", target, Some(daemon), Machines::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its messages", |session| !session.is_replaying());
    let entries = ui.session().entries().len();
    let text: &'static str = format!("reply-{}-text", entries - 3).leak();
    let next: &'static str = format!("user-{}", entries - 2).leak();

    scale_window(&mut ui, 100, (1200., 800.));
    wait_for_links(&mut ui, "Fold fix", 3);
    wait_for_links(&mut ui, "Menu", 1);
    wait_for_links(&mut ui, "an old one", 1);
    ui.shot("wide");
    scale_window(&mut ui, 100, (390., 844.));
    wait_for_links(&mut ui, "Fold fix", 3);
    ui.shot("phone");
    let before = bounds(&mut ui, text).size.height;

    ui.fake().retitle("w1", LONG);
    for link in wait_for_links(&mut ui, LONG, 3) {
        assert!(link.bounds().right() < px(390.), "{link:?}");
    }
    let after = bounds(&mut ui, text);
    assert!(after.size.height > before, "it takes another line");
    assert!(after.bottom() <= bounds(&mut ui, next).top());
    ui.shot("phone-long");
    scale_window(&mut ui, 100, (1200., 800.));
    wait_for_links(&mut ui, LONG, 3);
    ui.shot("wide-long");

    let active = |ui: &mut Harness| ui.session().id().clone();
    let gone = links(&mut ui, "an old one")[0].bounds().center();
    link_menu::press(&mut ui, gone, MouseButton::Left);
    assert_eq!(link_menu::notices(&mut ui), 1);
    assert_eq!(active(&mut ui), session);
    let menu = links(&mut ui, "Menu")[0].bounds().center();
    link_menu::press(&mut ui, menu, MouseButton::Left);
    ui.wait_for_session("the session", |session| session.id().as_str() == "w2");
}

/// A bot's messages link the sessions they mention too.
#[test]
fn a_bots_message_links_the_session_it_mentions() {
    let (mut ui, id) = bot::open_chat("bot-session-link");
    ui.fake()
        .start_session("s1", "w1", "Fold fix", Started::Idle);
    let post = "[the fold worker](rho:session/w1) is ready for review.";
    let delivered = [
        Delivered::Prompt("How is the fold fix?"),
        Delivered::Post("", post, Ok(())),
    ];
    ui.fake().deliver_messages(&id, &delivered, "");
    for (size, step) in [((1200., 800.), "wide"), ((390., 844.), "phone")] {
        scale_window(&mut ui, 100, size);
        wait_for_links(&mut ui, "Fold fix", 1);
        ui.shot(step);
    }
}
