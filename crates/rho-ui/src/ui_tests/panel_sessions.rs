//! `openSession` of a custom panel's `rho-ui`.

use rho_ui_core::fake_daemon::BotMethods;
use serde_json::json;

use super::{
    custom_panel::{alone, drawn, folder, open, show},
    *,
};
use crate::{panels::Panels, right_panel::Surface};

/// Presses the `nth` button of the panel, from its top.
fn press(ui: &mut Harness, nth: u8) {
    ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
    drawn(ui);
    let down = px(26. + 40. * f32::from(nth));
    let at = ClickOptions::default().with_offset(gpui_kit::point(px(30.), down));
    ui.act(|window, cx| window.click_with_options("panel-view", at, cx));
}

/// A press opens a session here or on the machine it names, also once an act
/// has answered. On a phone the panel gives way to it.
#[test]
fn a_press_opens_a_session() {
    let view = "import { act, Button, openSession, Panel } from \"rho-ui\";
        export default () => <Panel>
            <Button label=\"Start\" onPress={async () => openSession((await act(\"start\", { id: \"s1\" })).id)} />
            <Button label=\"There\" onPress={() => openSession(\"s1\", \"mac\")} />
            <Button label=\"Gone\" onPress={() => openSession(\"gone\")} />
            <Button label=\"Nowhere\" onPress={() => openSession(\"s1\", \"moon\")} />
        </Panel>;";
    alone(|| {
        let local = FakeDaemon::start(Script {
            replay_turns: 4,
            ..Script::default()
        });
        keep(&local, &["s1", "old"]);
        let remote = FakeDaemon::start(Script::default());
        keep(&remote, &["s1"]);
        let DaemonTarget::Socket(socket) = remote.target() else {
            panic!("a fake daemon listens on a socket");
        };
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::new("mac")];
        let machines = Machines {
            settings,
            remote_sockets: vec![("mac".to_owned(), socket)],
            ..Machines::default()
        };
        let mut ui = Harness::open_with("panel-sessions", local.target(), Some(local), machines);
        ui.wait_until("the mac's sessions", |window, _, _| {
            is_visible(window, "session-mac-s1")
        });
        ui.open_old_session();
        show(&mut ui, view, Ok(json!({})));

        let there = SessionKey::new(MachineId::remote("mac"), "s1".into());
        for (button, key) in [(0, SessionKey::local("s1")), (1, there)] {
            press(&mut ui, button);
            opens(&mut ui, &key);
            ui.click("session-local-old");
            opens(&mut ui, &SessionKey::local("old"));
        }

        press(&mut ui, 2);
        ui.wait_until("why it isn't there", |window, _, _| {
            is_visible(window, "notice-words")
        });
        press(&mut ui, 3);
        ui.poll(
            WAIT,
            "why the machine isn't",
            |ui| link_menu::notices(ui) == 2,
            Harness::labels_seen,
        );
        ui.save_shot("missing");
        assert_eq!(active_key(&mut ui), SessionKey::local("old"));

        // They would cover the panel on a phone.
        ui.act(gpui_kit::component::WindowExt::clear_notifications);
        ui.toggle_panel_key();
        scale_window(&mut ui, 100, narrow_window::PHONE);
        ui.toggle_panel_key();
        press(&mut ui, 0);
        opens(&mut ui, &SessionKey::local("s1"));
        ui.settle();
        ui.act(|window, _| assert!(!is_visible(window, "right-panel"), "the session shows"));
    });
}

/// The panel shows in the session it opens, once and in front of that one's own
/// tabs, and stays in the one it was in. Its author can have it stay there only.
#[test]
fn the_panel_comes_along_to_the_session_it_opens() {
    let view = "import { Button, openSession, Panel } from \"rho-ui\";
        export default () => <Panel>
            <Button label=\"Open\" onPress={() => openSession(\"s1\")} />
            <Button label=\"Gone\" onPress={() => openSession(\"gone\")} />
            <Button label=\"Bot\" onPress={() => openSession(\"chat\")} />
        </Panel>;";
    let tabs = |ui: &mut Harness, session: &str, tabs: &[Surface], in_front: bool| {
        opens(ui, &SessionKey::local(session));
        ui.settle();
        let app = ui.app.clone();
        ui.act(|window, cx| {
            assert_eq!(app.read(cx).panel_tabs(cx), tabs, "{session}");
            assert_eq!(is_visible(window, "panel-view"), in_front, "{session}");
        });
    };
    alone(|| {
        let daemon = FakeDaemon::start(Script {
            replay_turns: 4,
            bot: BotMethods::Served,
            ..Script::default()
        });
        keep(&daemon, &["s1", "old"]);
        daemon.edit_bot(|bot| *bot = Some(bot::bot_in_rho()));
        daemon.set_bot_chat("chat");
        let target = daemon.target();
        let mut ui = Harness::open(
            "panel-goes-along",
            target,
            Some(daemon),
            Projects::default(),
        );
        ui.open_old_session();
        show(&mut ui, view, Ok(json!({})));
        ui.click("session-local-s1");
        opens(&mut ui, &SessionKey::local("s1"));
        ui.click("open-surface-files");

        let mut stays = folder("1");
        let config = stays.config.as_mut().expect("it reads");
        config.show_in_opened_session = false;
        for (panel, after, in_front) in [
            (stays, &[Surface::Files][..], false),
            (folder("1"), &[Surface::Files, Surface::Custom], true),
            // It has the panel now.
            (folder("1"), &[Surface::Files, Surface::Custom], true),
        ] {
            ui.click("session-local-old");
            tabs(&mut ui, "old", &[Surface::Custom], true);
            ui.cx.update(|cx| Panels::take(vec![panel], cx));
            press(&mut ui, 0);
            tabs(&mut ui, "s1", after, in_front);
        }
        press(&mut ui, 1);
        ui.wait_until("why it isn't there", |window, _, _| {
            is_visible(window, "notice-words")
        });
        tabs(&mut ui, "s1", &[Surface::Files, Surface::Custom], true);

        // No list has it, so the bot is asked for it first.
        let chat = Path::new("/home/me/.rho/bot");
        ui.fake().save_session("chat", chat, "Hi");
        ui.fake().take_folder("chat");
        ui.fake().hold(Answers::BotCalls);
        press(&mut ui, 2);
        ui.wait_for_daemon("the ask", |fake| fake.waiting(Answers::BotCalls) == 1);
        ui.fake().release(Answers::BotCalls);
        tabs(
            &mut ui,
            "chat",
            &[
                Surface::Memory,
                Surface::Agents,
                Surface::Shared,
                Surface::Custom,
            ],
            true,
        );
    });
}

/// Waits until `key` is the session on screen.
fn opens(ui: &mut Harness, key: &SessionKey) {
    ui.poll(
        WAIT,
        &format!("{key:?} to open"),
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            active_key(ui) == *key
        },
        Harness::labels_seen,
    );
}

/// A session that was just started opens once its machine lists it, unless
/// the user went on typing meanwhile, or on a phone in the panel.
#[test]
fn a_session_just_started_takes_no_typing() {
    let view = "import { Button, openSession, Panel } from \"rho-ui\";
        export default () => <Panel>
            <Button label=\"Third\" onPress={() => openSession(\"third\")} />
            <Button label=\"First\" onPress={() => openSession(\"first\")} />
            <Button label=\"Second\" onPress={() => openSession(\"second\")} />
        </Panel>;";
    alone(|| {
        let daemon = FakeDaemon::start(Script {
            replay_turns: 4,
            ..Script::default()
        });
        keep(&daemon, &["s1", "old"]);
        let target = daemon.target();
        let mut ui = Harness::open("panel-session-late", target, None, Projects::default());
        ui.open_old_session();
        show(&mut ui, view, Ok(json!({})));
        let request = |ui: &mut Harness, button, id| {
            ui.wait_until("the list", |_, _, app| !app.reads_sessions());
            daemon.hold(Answers::SessionLists);
            daemon.start_session("s1", id, "Just started", Started::Idle);
            press(ui, button);
            // A background refresh can ask for the list before the panel calls openSession.
            let key = SessionKey::local(id);
            ui.wait_until("the panel's request", |_, _, app| {
                app.pending_link() == Some(&key)
            });
        };
        for (button, id, types) in [(1, "first", false), (2, "second", true)] {
            request(&mut ui, button, id);
            if types {
                ui.type_in("One more ");
                ui.act(|window, cx| window.press("t", cx));
            }
            daemon.release(Answers::SessionLists);
            ui.wait_until("the list", |_, _, app| !app.reads_sessions());
            if types {
                assert_eq!(active_key(&mut ui), SessionKey::local("old"));
                assert_eq!(ui.composer_text(), "One more t");
            } else {
                opens(&mut ui, &SessionKey::local(id));
                ui.click("session-local-old");
                opens(&mut ui, &SessionKey::local("old"));
            }
        }

        ui.toggle_panel_key();
        scale_window(&mut ui, 100, narrow_window::PHONE);
        ui.toggle_panel_key();
        request(&mut ui, 0, "third");
        ui.act(|window, cx| {
            let empty = ClickOptions::default().with_offset(gpui_kit::point(px(30.), px(300.)));
            window.click_with_options("panel-view", empty, cx);
        });
        daemon.release(Answers::SessionLists);
        ui.wait_until("the list", |_, _, app| !app.reads_sessions());
        assert_eq!(active_key(&mut ui), SessionKey::local("old"));
    });
}

/// Nothing opens while the view is drawn, on new data, or once what a press
/// began is over. The panel says why each time.
#[test]
fn a_panel_opens_no_session_by_itself() {
    let view = "import { act, Button, data, openSession, Panel, Text } from \"rho-ui\";
        const tries = (given) => { openSession(\"s1\"); return String(given); };
        const late = () => { setTimeout(() => openSession(\"s1\"), 100); };
        export default () => <Panel>
            <Button label=\"Later\" onPress={() => act(\"wait\").then(late)} />
            <Text>{tries(data()())}</Text>
        </Panel>;";
    alone(|| {
        let (mut ui, program) = open("panel-session-refused", view, Ok(json!(1)));
        let refused = |ui: &mut Harness, when: &str| {
            ui.poll(
                WAIT,
                when,
                |ui| {
                    ui.cx.advance_clock(Duration::from_millis(500));
                    ui.frame();
                    let why = ui.label("panel-failed");
                    why.is_some_and(|why| why.contains("only while something the user pressed"))
                },
                Harness::labels_seen,
            );
            assert_eq!(active_key(ui), SessionKey::local("old"), "{when}");
            ui.click("panel-failed-close");
            ui.wait_until("the notice to go", |window, _, _| {
                !is_visible(window, "panel-failed")
            });
        };
        refused(&mut ui, "drawing");
        *program.shows.borrow_mut() = Ok(json!(2));
        refused(&mut ui, "new data");
        press(&mut ui, 0);
        refused(&mut ui, "a timer of a finished action");
    });
}
