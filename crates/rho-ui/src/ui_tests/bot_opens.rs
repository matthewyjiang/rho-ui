//! Opening the bot's chat while Rho has yet to say which session that is: the
//! view shows at once, and the answer takes nothing from the user.

use rho_ui_core::fake_daemon::BotMethods;

use super::{bot::bot_in_rho, *};
use crate::session_view::SessionView;

/// The app beside a bot whose chat is session `chat`, as far as is known, and
/// whose Rho answers nothing about it from now on.
fn start(name: &'static str, chat: Option<&str>) -> Harness {
    let daemon = FakeDaemon::start(Script {
        bot: BotMethods::Served,
        ..Script::default()
    });
    keep(&daemon, &["s1"]);
    daemon.save_session("chat", Path::new("/home/me/.rho/bot"), "Hi");
    daemon.edit_bot(|bot| *bot = Some(bot_in_rho()));
    if let Some(chat) = chat {
        daemon.set_bot_chat(chat);
    }
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    ui.wait_until("the rows", |window, _, _| {
        is_visible(window, "bot-local") && is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| !session.is_replaying());
    ui.fake().hold(Answers::BotCalls);
    ui
}

/// Clicks `open` and lets Rho hear of it.
fn ask(ui: &mut Harness, open: &'static str) {
    ui.click(open);
    ui.wait_for_daemon("the ask", |fake| fake.waiting(Answers::BotCalls) == 1);
    ui.settle();
}

fn view(ui: &mut Harness) -> Entity<SessionView> {
    let app = ui.app.clone();
    let view = ui.cx.update(|cx| app.read(cx).active_session());
    view.expect("a session is open")
}

/// The chat Rho has now, once it is on screen.
fn wait_for_chat(ui: &mut Harness) {
    ui.wait_for_daemon("a chat it has", |fake| {
        fake.bot()
            .and_then(|bot| bot.chat)
            .is_some_and(|chat| chat.as_str() != "gone")
    });
    let chat = ui.fake().bot().and_then(|bot| bot.chat).expect("its chat");
    ui.wait_for_session("the chat", |session| {
        session.id().as_str() == chat.as_str() && !session.is_replaying()
    });
}

/// A chat Rho has shows what was said there before the answer, which then
/// changes nothing. An answer that fails says so and leaves it too.
#[test]
fn a_known_chat_shows_before_the_answer() {
    for (name, fails) in [("bot-known", false), ("bot-known-fails", true)] {
        let mut ui = start(name, Some("chat"));
        open_settings(&mut ui);
        open_settings_page(&mut ui, "Bot");
        ui.wait_until("the bot", |window, _, _| is_usable(window, "bot-open"));
        ask(&mut ui, "bot-open");
        ui.wait_for_session("the chat", |session| {
            session.id().as_str() == "chat" && !session.is_replaying()
        });
        assert_eq!(ui.fake().waiting(Answers::BotCalls), 1);
        shots(&mut ui, "before");
        let before = view(&mut ui);
        ui.type_in("hello");

        if fails {
            ui.fake().edit_bot(|bot| *bot = None);
        }
        ui.fake().release(Answers::BotCalls);
        ui.wait_for_daemon("the answer", |fake| fake.waiting(Answers::BotCalls) == 0);
        if fails {
            ui.wait_until("why", |window, _, _| {
                window.try_find("notice-words").is_some()
            });
        }
        ui.settle();
        assert_eq!(view(&mut ui), before);
        assert_eq!(ui.composer_text(), "hello");
    }
}

/// With no chat yet, or one Rho no longer has, the bot's view waits, never
/// saying that a session is missing. The one Rho starts takes its place, with
/// what is typed and the keyboard.
#[test]
fn what_is_typed_goes_on_in_the_chat_that_rho_starts() {
    for (name, chat) in [("bot-first", None), ("bot-gone", Some("gone"))] {
        let mut ui = start(name, chat);
        ui.fake().hold(Answers::Attaches);
        ask(&mut ui, "bot-local");
        ui.wait_until("its view", |_, cx, app| {
            let view = app.active_session().expect("a session is open");
            view.read(cx).session().id().as_str() != "s1"
        });
        if chat.is_some() {
            ui.wait_for_daemon("the attach", |fake| fake.waiting(Answers::Attaches) == 1);
        }
        ui.fake().release(Answers::Attaches);
        ui.wait_for_daemon("its answer", |fake| fake.waiting(Answers::Attaches) == 0);
        ui.type_in("hello");
        ui.settle();
        ui.act(|window, _| assert!(window.try_find("attach-error-notice").is_none(), "{name}"));
        shots(&mut ui, "waits");
        scale_window(&mut ui, 100, (390., 844.));
        shots(&mut ui, "waits-phone");
        scale_window(&mut ui, 100, (1200., 800.));

        ui.fake().release(Answers::BotCalls);
        wait_for_chat(&mut ui);
        ui.act(|window, cx| window.input("!", cx));
        assert_eq!(ui.composer_text(), "hello!", "{name}");
        ui.settle();
        ui.act(|window, _| {
            let left = ["session-local-gone", "session-local-bot:"];
            assert!(left.iter().all(|row| window.try_find(*row).is_none()));
        });
        shots(&mut ui, "answered");
        ui.click("composer-send");
        let chat = ui.session().id().clone();
        ui.wait_for_daemon("it sent", |fake| fake.prompts(chat.as_str()) == 1);
    }
}

/// An answer that comes after the user went on takes them nowhere, and what
/// they typed waits in the chat.
#[test]
fn a_late_chat_leaves_what_was_opened_since() {
    let mut ui = start("bot-moved-on", None);
    ask(&mut ui, "bot-local");
    ui.type_in("hello");
    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
    ui.fake().release(Answers::BotCalls);
    ui.wait_for_daemon("its chat", |fake| {
        fake.bot().is_some_and(|bot| bot.chat.is_some())
    });
    ui.settle();
    assert_eq!(ui.session().id().as_str(), "s1");
    ui.click("bot-local");
    wait_for_chat(&mut ui);
    assert_eq!(ui.composer_text(), "hello");
}

/// A chat that Rho can't start says why in its view, and Retry asks again. So
/// does a new connection, by itself.
#[test]
fn a_chat_that_fails_to_start_is_asked_for_again() {
    let mut ui = start("bot-fails", None);
    ask(&mut ui, "bot-local");
    ui.type_in("hello");
    ui.fake().edit_bot(|bot| *bot = None);
    ui.fake().release(Answers::BotCalls);
    ui.wait_until("why", |window, _, _| {
        is_visible(window, "attach-error-notice")
    });
    shots(&mut ui, "failed");
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    ui.fake().hold(Answers::BotCalls);
    ask(&mut ui, "attach-retry");

    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    ui.fake().release(Answers::BotCalls);
    ui.click("retry-local");
    wait_for_chat(&mut ui);
    assert_eq!(ui.composer_text(), "hello");
}

/// Of several bots, the one clicked gets what is typed while it has no chat
/// yet. Its chat shows before the answer from then on, though Rho doesn't say
/// where it works.
#[test]
fn the_bot_clicked_of_several_gets_its_own_chat() {
    let daemon = FakeDaemon::start(Script {
        bot: BotMethods::Multiple,
        ..Script::default()
    });
    keep(&daemon, &["s1"]);
    let [first, second] = [bot_in_rho(), bot_in_rho()].map(|bot| daemon.add_bot(bot));
    let mut ui = Harness::open(
        "bot-several",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the rows", |window, _, _| {
        is_visible(window, "bot-local:fake-2") && is_visible(window, "session-local-s1")
    });
    ui.fake().hold(Answers::BotCalls);
    ask(&mut ui, "bot-local:fake-2");
    ui.type_in("hello");
    ui.click("bot-local:fake-1");
    ui.settle();
    assert_eq!(ui.composer_text(), "", "the other bot's view");
    ui.click("bot-local:fake-2");
    ui.settle();
    ui.fake().release(Answers::BotCalls);
    ui.wait_for_session("a chat", |session| {
        session.id().as_str().starts_with("bot-") && !session.is_replaying()
    });
    let chat = ui.session().id().clone();
    let of = |ui: &Harness, bot| ui.fake().bot_by_id(bot).and_then(|bot| bot.chat);
    assert_eq!(of(&ui, &second), Some(chat.clone().into()));
    assert_ne!(of(&ui, &first), Some(chat.clone().into()));
    assert_eq!(ui.composer_text(), "hello");

    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bot");
    let open = "bot-open-local-fake-2";
    ui.wait_until("the bot", |window, _, _| is_usable(window, open));
    ui.fake().hold(Answers::BotCalls);
    ask(&mut ui, open);
    assert_eq!(*ui.session().id(), chat);
}
