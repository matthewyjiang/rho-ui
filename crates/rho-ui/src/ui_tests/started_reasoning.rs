//! The choice for the sessions a session starts, and where it comes from.

use gpui_kit::{point, ScrollDelta};
use rho_ui_core::{ReasoningLevel, StartedReasoning};

use super::*;

fn open_children(ui: &mut Harness, row: &'static str) {
    ui.wait_until("session listed", |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    ui.wait_until("the choice", |window, _, _| {
        is_usable(window, "config-started-mode")
    });
}

fn release_with_worker(title: &str) -> (Harness, tempfile::TempDir) {
    let home = tempfile::tempdir().expect("a rho home");
    let folder = home.path().join("leads").join("release");
    std::fs::create_dir_all(&folder).expect("lead folder");
    let fake = FakeDaemon::start(Script::default());
    fake.save_lead("release", &folder, title, &[]);
    fake.start_session("release", "worker", "Publish binaries", Started::Working);
    fake.add_models(
        "anthropic",
        &[("sonnet", "Claude Sonnet 5"), ("opus", "Claude Opus 5.5")],
    );
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let ui = Harness::open_with("inherit", fake.target(), Some(fake), machines);
    (ui, home)
}

/// Above a phone's keyboard the source gives way with the other bars, and
/// the list keeps a row to press.
fn keeps_a_row_above_a_keyboard(ui: &mut Harness) {
    scale_window(ui, 100, (700., 149.));
    ui.act(|window, _| {
        assert!(!is_visible(window, "config-started-source"));
        let panel = window.find("config-panel-content").bounds();
        assert!(panel.top() >= px(0.) && panel.bottom() <= px(149.));
        assert!(
            window.elements().iter().any(|row| {
                (row.path().last()).is_some_and(|id| id.to_string().starts_with("model-"))
                    && row.visible()
                    && panel.contains(&row.bounds().center())
            }),
            "no row in {panel:?}"
        );
    });
    scale_window(ui, 175, (720., 480.));
}

/// On a phone held on its side at a large UI scale the bars take more than
/// the page: the panel scrolls to the last of them, and keeps its switch.
fn scrolls_to_the_mode_on_a_short_page(ui: &mut Harness) {
    scale_window(ui, 150, (700., 320.));
    shots(ui, "short-page");
    ui.act(|window, cx| {
        assert!(within(window, &window.find("config-panel-content")));
        assert!(is_visible(window, "config-scope-own"));
        let down = ScrollDelta::Pixels(point(px(0.), px(-1000.)));
        window.scroll("config-scope-own", down, cx);
    });
    ui.settle();
    shots(ui, "short-page-end");
    let panel = ui.bounds_of("config-panel-content");
    for id in ["config-started-mode", "config-started-applies"] {
        let bar = ui.bounds_of(id);
        assert!(bar.bottom() <= panel.bottom(), "{id} {bar:?} in {panel:?}");
    }
    scale_window(ui, 175, (720., 480.));
}

/// Another client renames the lead, which nothing here follows: the
/// daemon's word has the list read again, and `source` shows the new title.
fn retitle_lead(ui: &mut Harness, source: &'static str, title: &str) {
    ui.fake().retitle("release", title);
    ui.fake().say_sessions_changed();
    advance_until(ui, rho_ui_core::REREAD, "the new title", |ui| {
        ui.label(source).as_deref() == Some(title)
    });
}

/// A child follows a live choice until it changes one part. A refusal
/// rolls back the override too. Removing it can bring back Bypass.
#[test]
fn child_sessions_inherit_until_overridden() {
    const SOURCE: &str = "config-started-source";
    const REMOVE: &str = "config-started-inherit";
    const MODE: &str = "config-started-mode";
    const TITLE: &str = "Ship the release";
    let (mut ui, _home) = release_with_worker(TITLE);
    scale_window(&mut ui, 125, (1440., 1100.));
    open_children(&mut ui, "session-local-release");
    ui.wait_for_label("config-started-applies", "Applies to new child sessions");
    ui.act(|window, _| assert!(!is_visible(window, SOURCE)));
    ui.wait_until("Sonnet", |window, _, _| {
        is_usable(window, "model-anthropic/sonnet")
    });
    ui.click("model-anthropic/sonnet");
    ui.wait_until("the model's levels", |window, _, _| {
        is_usable(window, "config-started-reasoning-high")
    });
    ui.click("config-started-reasoning-high");
    ui.click(MODE);
    click_menu_item(&mut ui, "Bypass");
    let bypass = StartedMode::Chosen(PermissionMode::Bypass);
    ui.wait_for_session("the lead's choice", |s| started_mode(s) == Some(bypass));
    let choice = ui.session().started_session_defaults().cloned();
    shots(&mut ui, "lead");
    ui.act(|window, cx| window.press("escape", cx));
    ui.search_sidebar("binaries");
    open_children(&mut ui, "session-local-worker");
    ui.wait_for_label(SOURCE, TITLE);
    ui.wait_for_label(MODE, "Bypass");
    assert_eq!(ui.session().started_session_defaults(), choice.as_ref());
    ui.act(|window, _| assert!(!is_visible(window, REMOVE)));
    shots(&mut ui, "following");

    ui.fake().refuse_mode(PermissionMode::Plan);
    ui.fake().hold(Answers::Configures);
    ui.click(MODE);
    click_menu_item(&mut ui, "Plan");
    ui.wait_for_daemon("the edit still on its way", |fake| {
        fake.waiting(Answers::Configures) == 1
    });
    ui.wait_for_label(REMOVE, "Remove override");
    ui.fake().release(Answers::Configures);
    ui.wait_until("refusal restores inheritance", |window, _, _| {
        is_visible(window, "session-error")
            && !is_visible(window, REMOVE)
            && label_of(window, MODE).as_deref() == Some("Bypass")
    });

    ui.click(MODE);
    click_menu_item(&mut ui, "Auto");
    ui.wait_for_session("override even during a turn", |s| {
        s.state().is_busy()
            && s.started_sessions_source()
                .is_some_and(|source| source.overridden)
            && started_mode(s) == Some(StartedMode::Chosen(PermissionMode::Auto))
    });
    ui.act(|window, _| assert!(!is_visible(window, "config-started-waiting")));
    ui.wait_for_label(REMOVE, "Remove override");
    ui.act(|window, _| assert!(!is_visible(window, SOURCE)));
    shots(&mut ui, "own");
    ui.fake().hold(Answers::Configures);
    ui.click(REMOVE);
    ui.wait_for_daemon("removing the override", |fake| {
        fake.waiting(Answers::Configures) == 1
    });
    ui.act(|window, _| {
        for id in [
            MODE,
            REMOVE,
            "model-anthropic/opus",
            "config-started-reasoning-high",
        ] {
            assert!(!is_usable(window, id), "{id} would edit the old choice");
        }
    });
    ui.fake().release(Answers::Configures);
    ui.wait_for_label(MODE, "Bypass");
    ui.wait_for_session("following", |s| {
        s.started_sessions_source()
            .is_some_and(|source| !source.overridden)
    });
    let long = "Ship the release and publish the desktop update for all platforms";
    retitle_lead(&mut ui, SOURCE, long);
    shots(&mut ui, "long-title");
    scale_window(&mut ui, 175, (720., 480.));
    let link = ui.bounds_of(SOURCE);
    shots(&mut ui, "narrow");
    let note = ui.bounds_of("config-started-applies");
    let panel = ui.bounds_of("config-panel-content");
    assert!(link.right() <= panel.right() && panel.right() <= px(720.));
    assert!(
        note.bottom() <= panel.bottom() && panel.bottom() <= px(480.),
        "{note:?} in {panel:?}"
    );
    keeps_a_row_above_a_keyboard(&mut ui);
    scrolls_to_the_mode_on_a_short_page(&mut ui);
    ui.fake()
        .save_started_runtime(&SessionId::from("release"), rho_ui_core::Runtime::Rho);
    ui.wait_for_label(MODE, "Default");
    ui.click(SOURCE);
    ui.wait_for_session("the source", |s| *s.id() == SessionId::from("release"));
}

/// On the Child sessions tab, the reasoning row offers `Default` and the
/// levels the sessions' model takes: the config's model's while none is
/// chosen for them, then the chosen one's. A level picked is theirs; on a
/// model that doesn't take it, the row checks the nearest one it does,
/// which they run at. `Default` clears it.
#[test]
fn the_child_sessions_reasoning_follows_their_model() {
    let mut ui = Harness::start("started-reasoning", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the model button", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.fake().add_models("fake", &[FIVE_LEVELS]);
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    let reasoning = |session: &Session| {
        session
            .started_session_defaults()
            .map(StartedSessionDefaults::reasoning)
    };
    // The config's model, Small, takes Low to High.
    ui.wait_until("Default, and Small's levels", |window, _, _| {
        checked(window, "config-started-reasoning-default") == Some(true)
            && is_usable(window, "config-started-reasoning-high")
            && !is_visible(window, "config-started-reasoning-max")
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "default");

    ui.click("config-started-reasoning-high");
    let high = StartedReasoning::Chosen(ReasoningLevel::High);
    ui.wait_for_session("high for the sessions it starts", |session| {
        reasoning(session) == Some(high)
    });
    ui.wait_until("High checked", |window, _, _| {
        checked(window, "config-started-reasoning-high") == Some(true)
            && checked(window, "config-started-reasoning-default") == Some(false)
    });

    let five = format!("model-fake/{}", FIVE_LEVELS.0);
    ui.act(|window, cx| window.click(five.clone(), cx));
    ui.wait_until(
        "the chosen model's levels, High still checked",
        |window, _, _| {
            is_usable(window, "config-started-reasoning-max")
                && checked(window, "config-started-reasoning-high") == Some(true)
        },
    );
    ui.click("config-started-reasoning-max");
    let max = StartedReasoning::Chosen(ReasoningLevel::Max);
    ui.wait_for_session("max for the sessions it starts", |session| {
        reasoning(session) == Some(max)
    });
    ui.wait_until("Max checked", |window, _, _| {
        checked(window, "config-started-reasoning-max") == Some(true)
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(&mut ui, "chosen");

    ui.click("model-fake/small");
    ui.wait_until("Small's levels, High checked for Max", |window, _, _| {
        !is_visible(window, "config-started-reasoning-max")
            && checked(window, "config-started-reasoning-high") == Some(true)
    });
    assert_eq!(reasoning(&ui.session()), Some(max));

    ui.click("config-started-reasoning-default");
    ui.wait_for_session("the config's level again", |session| {
        reasoning(session) == Some(StartedReasoning::Default)
    });
}
