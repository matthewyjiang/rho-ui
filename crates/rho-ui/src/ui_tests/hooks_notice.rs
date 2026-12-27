//! The notice above the composer that a session's project has hooks that
//! don't run: `session_view/hooks_notice.rs`.

use gpui_kit::component::{Theme, ThemeMode};
use rho_ui_core::{
    fake_daemon::{Answers, Delivered, ProjectHooks, StreamPart, HOOKS_OFF},
    HookTrust,
};

use super::*;
use crate::window_fit::on_phone::OnPhone;

const NOTICE: &str = "hooks-notice";

/// Opens "old".
fn open_old(ui: &mut Harness) {
    ui.click("session-local-old");
    ui.wait_for_session("old open", |session| session.id().as_str() == "old");
    ui.settle();
}

fn skips_hooks(ui: &mut Harness) {
    ui.wait_until("its hooks read as skipped", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).skips_hooks())
    });
    ui.settle();
}

fn stands(ui: &mut Harness) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, NOTICE))
        .expect("window is open")
}

/// Sends a message, and waits for its turn to end.
fn run_turn(ui: &mut Harness) {
    let before = ui.session().entries().len();
    ui.send("move");
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
            && (session.entries().iter().skip(before)).any(|entry| matches!(entry, Entry::Agent(_)))
    });
    ui.settle();
}

/// The notice in the light and the dark theme, at 1200x800 and on a phone.
fn shots(ui: &mut Harness) {
    shots_of(ui, "");
}

fn shots_of(ui: &mut Harness, what: &str) {
    for (size, bounds) in [("desktop", (1200., 800.)), ("phone", (390., 844.))] {
        scale_window(ui, 100, bounds);
        for (theme, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
            ui.act(|window, cx| Theme::change(mode, Some(window), cx));
            ui.settle();
            ui.shot(&format!("{what}{size}-{theme}"));
        }
    }
    scale_window(ui, 100, (1200., 800.));
    ui.settle();
}

/// Rho's card that hooks are off shows as the notice alone, even before
/// they are read. Its button asks what the switch does. Trusted, as the
/// daemon says then, it goes.
#[test]
fn the_hooks_notice_trusts_them_once_asked() {
    let mut ui = Harness::start("hooks-notice", Script::default());
    let old = SessionId::from("old");
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    ui.fake().hold(Answers::Reports);
    open_old(&mut ui);
    assert!(!stands(&mut ui), "nothing says they are off");
    ui.fake()
        .deliver_messages(&old, &[Delivered::Card(&HOOKS_OFF)], "Done.");
    ui.wait_for_session("the card, and the reply after it", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
            && (session.entries().iter()).any(|entry| matches!(entry, Entry::Notice(_)))
    });
    ui.settle();
    let labels = ui.labels_seen();
    assert!(!labels.contains(HOOKS_OFF.title), "{labels}");
    assert!(stands(&mut ui), "the card says it");
    ui.fake().release(Answers::Reports);
    skips_hooks(&mut ui);
    assert!(stands(&mut ui));
    let read_out = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            (window.find_all_by_role(gpui_kit::Role::Alert).iter())
                .any(|alert| alert.label() == Some("Project hooks are off"))
        })
        .expect("window is open");
    assert!(read_out, "a screen reader says why there is a button");
    shots(&mut ui);

    ui.click("hooks-notice-trust");
    shot_dialog(&mut ui, "Trust hooks", "asks");
    ui.click("confirm-cancel");
    configured::wait_gone(&mut ui, "confirm-cancel");
    assert!(stands(&mut ui), "Cancel leaves them off");
    ui.click("hooks-notice-trust");
    shot_dialog(&mut ui, "Trust hooks", "asks-again");
    ui.click("confirm-ok");
    ui.wait_until("no notice once trusted", |window, _, _| {
        !is_visible(window, NOTICE)
    });
}

/// A session opened while its turn runs, which Rho reports no hooks of then,
/// shows the notice once that ends. It goes once someone, here another
/// client, turns the trust off: that is an answer too.
#[test]
fn the_hooks_notice_comes_to_a_session_opened_in_its_turn() {
    let mut ui = Harness::start("hooks-notice-turn", Script::default());
    let old = SessionId::from("old");
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    open_old(&mut ui);
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());

    let mut ui = ui.reopen("hooks-notice-turn-reopened");
    open_old(&mut ui);
    ui.wait_for_session("its turn", |session| session.state().is_busy());
    ui.settle();
    assert!(!stands(&mut ui), "nothing says they are off");
    ui.fake().stream(&old, StreamPart::Done("Done."));
    ui.wait_until("the notice after the turn", |window, _, _| {
        is_visible(window, NOTICE)
    });

    ui.fake().trust_hooks(HookTrust::Untrusted);
    ui.wait_until("no notice once turned off", |window, _, _| {
        !is_visible(window, NOTICE)
    });
}

/// The conversation stays where it is as the notice comes and goes: over a
/// long one it waits for the next message, and closed it leaves its room
/// until the one after. It doesn't come back to that session, even once the
/// app starts again.
#[test]
fn the_hooks_notice_never_moves_the_conversation() {
    let script = Script {
        replay_turns: 12,
        ..Script::default()
    };
    let mut ui = Harness::start("hooks-notice-long", script);
    let old = SessionId::from("old");
    open_old(&mut ui);
    // Its hooks are read again as a turn ends.
    ui.fake().set_hooks_file(&old, ProjectHooks::Untrusted);
    ui.fake()
        .deliver_messages(&old, &[Delivered::Card(&HOOKS_OFF)], "Done.");
    skips_hooks(&mut ui);
    assert!(!stands(&mut ui), "it would move what is read");
    live_line::wheel(&mut ui, 300.);
    run_turn(&mut ui);
    assert!(stands(&mut ui), "it comes with the next message");
    let read = older::places(&mut ui);
    ui.click("hooks-notice-close");
    ui.settle();
    assert!(!stands(&mut ui));
    assert_eq!(older::places(&mut ui), read, "closing it moves nothing");
    let before = ui.bounds_of("transcript").size.height;
    run_turn(&mut ui);
    assert!(
        ui.bounds_of("transcript").size.height > before,
        "its room goes with the next message"
    );

    let mut ui = ui.reopen("hooks-notice-closed");
    open_old(&mut ui);
    skips_hooks(&mut ui);
    run_turn(&mut ui);
    assert!(!stands(&mut ui), "closed for good in this session");
}

const MISSING: &str = "missing-hooks";

/// One entry that would block tools, without its `timeout`.
pub(super) const GUARD: &str = "[[hook]]\nid = \"guard\"\non = \"before_tool_use\"\n\
                     command = [\"./guard.sh\"]\n\n";
/// One that only observes, wrong too.
const NOTIFY: &str = "[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
                      command = [\"notify-send\", \"done\"]\ntimeout = \"5 parsecs\"\n\n";
const LINT: &str = "[[hook]]\nid = \"lint\"\non = \"after_tool_use\"\n\
                    command = [\"./lint.sh\"]\ntimeout = \"20s\"\n\n";

/// [`GUARD`], right.
fn fixed_guard() -> String {
    GUARD.replace("\n\n", "\ntimeout = \"5s\"\n\n")
}

/// The ids of the hooks the session on screen runs without.
fn missing(ui: &mut Harness) -> Vec<String> {
    ui.session()
        .missing_hooks()
        .iter()
        .filter_map(|hook| hook.hook.clone())
        .collect()
}

fn hooks_file(hooks: &[&str]) -> String {
    format!("version = 1\n\n{}", hooks.concat())
}

fn wait_missing(ui: &mut Harness) {
    ui.wait_until("the missing hook", |window, _, _| {
        is_visible(window, MISSING)
    });
    ui.settle();
}

/// Opens "old" with `hooks` in the user's file.
pub(super) fn open_with(name: &'static str, hooks: &[&str]) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.fake().edit_hooks_file(Some(&hooks_file(hooks)));
    open_old(&mut ui);
    wait_missing(&mut ui);
    ui
}

fn shows(ui: &mut Harness, id: &'static str) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, id))
        .expect("window is open")
}

/// The user comes back to the window, as from an editor.
fn come_back(ui: &mut Harness) {
    ui.blur();
    ui.act(|window, _| window.activate_window());
}

/// A hook that may block tools and doesn't load can't be waved off: its
/// notice leads to the entry in Settings, offers a reload once the file is
/// fixed elsewhere, and goes only once the session loaded it.
#[test]
fn a_missing_blocking_hook_stays_until_the_session_loads_it() {
    let mut ui = open_with("missing-blocking", &[NOTIFY, GUARD, LINT]);
    assert!(!shows(&mut ui, "missing-hooks-close"), "no way to close it");
    ui.click("missing-hooks-fix");
    ui.wait_until("the wrong entry", |window, _, _| {
        is_visible(window, "hook-wrong-status-user-0")
    });
    ui.act(|window, cx| window.press("escape", cx));
    configured::wait_gone(&mut ui, "settings-view");

    // One that only observes is still wrong, which rho loads the rest past.
    let hooks = hooks_file(&[NOTIFY, &fixed_guard(), LINT]);
    ui.fake().edit_hooks_file(Some(&hooks));
    come_back(&mut ui);
    ui.wait_until("the way to load it", |window, _, _| {
        is_visible(window, "missing-hooks-reload")
    });
    assert_eq!(missing(&mut ui), ["notify", "guard"], "not loaded yet");

    // Wrong again as it reloads, which says why and leads back to Settings.
    // Clicked before anything waiting runs: a read of the file still under way
    // from coming back would see it wrong and take the button away.
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.act(|window, cx| window.click("missing-hooks-reload", cx));
    ui.wait_until("why it didn't", |window, _, _| {
        is_visible(window, "missing-hooks-fix")
    });
    let labels = ui.labels_seen();
    assert!(labels.contains("couldn't reload: "), "{labels}");
    ui.fake().edit_hooks_file(Some(&hooks));
    come_back(&mut ui);
    ui.wait_until("the way to load it again", |window, _, _| {
        is_visible(window, "missing-hooks-reload")
    });
    ui.click("missing-hooks-reload");
    ui.wait_until("only the other's notice", |window, _, _| {
        is_visible(window, "missing-hooks-close")
    });
    assert_eq!(missing(&mut ui), ["notify"]);
}

/// A save that leaves another hook wrong says so: Settings still shows that
/// one, and the notice names it in place of the one just fixed. So does
/// removing one.
#[test]
fn the_notice_names_what_a_save_leaves_wrong() {
    let other = GUARD.replace("\"guard\"", "\"audit\"");
    let third = GUARD.replace("\"guard\"", "\"scan\"");
    let mut ui = open_with("missing-saves", &[GUARD, &other, &third]);
    let named = |name: &'static str| {
        move |window: &Window, _: &App, _: &RhoApp| {
            (label_of(window, MISSING)).is_some_and(|it| it.starts_with(name))
        }
    };
    ui.wait_until("the first", named("Blocking hook off: guard"));
    ui.click("missing-hooks-fix");
    configured::reveal(&mut ui, "hook-wrong-edit-user-0");
    ui.click("hook-wrong-edit-user-0");
    ui.wait_until("the Edit dialog", |window, _, _| {
        is_visible(window, "hooks-timeout")
    });
    configured::retype(&mut ui, "hooks-timeout", "5");
    ui.click("hooks-save");
    configured::wait_gone(&mut ui, "hooks-form");
    ui.wait_for_label("hook-wrong-status-user-0", "audit: Doesn't run");
    ui.wait_until("the second", named("Blocking hook off: audit"));

    ui.click("hook-wrong-menu-user-0");
    click_menu_item(&mut ui, "Remove…");
    click_label(&mut ui, "Remove");
    ui.wait_for_label("hook-wrong-status-user-0", "scan: Doesn't run");
    ui.wait_until("the third", named("Blocking hook off: scan"));
}

/// The notice of a hook that only observes closes, until another hook is
/// missing.
#[test]
fn a_closed_notice_comes_back_for_another_missing_hook() {
    let mut ui = open_with("missing-observing", &[NOTIFY]);
    ui.click("missing-hooks-close");
    assert!(!shows(&mut ui, MISSING));
    let other = NOTIFY.replace("notify\"\non", "report\"\non");
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[NOTIFY, &other])));
    // The session is opened again, and loads its hooks anew.
    ui.fake().restart();
    ui.wait_until("the other one", |window, _, _| is_visible(window, MISSING));
}

/// A new session says it before its first message. One fixed meanwhile runs
/// in the session that message starts, not only in later ones.
#[test]
fn a_new_session_starts_with_the_hook_fixed_before_its_first_message() {
    let mut ui = Harness::start("missing-draft", Script::default());
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[NOTIFY, GUARD])));
    ui.act(|window, cx| window.press("secondary-n", cx));
    wait_missing(&mut ui);
    // The other is still wrong.
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[NOTIFY, &fixed_guard()])));
    come_back(&mut ui);
    ui.wait_until("only the other's notice", |window, _, _| {
        is_visible(window, "missing-hooks-close")
    });
    ui.send("hello");
    ui.wait_for_session("the first turn", |session| !session.entries().is_empty());
    assert_eq!(missing(&mut ui), ["notify"]);
}

/// Swapping which guard is broken doesn't swap the session the draft uses.
#[test]
fn the_draft_names_the_guard_its_session_lacks() {
    let mut ui = Harness::start("missing-swap", Script::default());
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.act(|window, cx| window.press("secondary-n", cx));
    wait_missing(&mut ui);
    let other = GUARD.replace("guard", "audit");
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[&fixed_guard(), &other])));
    come_back(&mut ui);
    ui.settle();
    let notice = ui
        .cx
        .update_window(ui.window, |_, window, _| label_of(window, MISSING))
        .unwrap();
    ui.send("hello");
    ui.wait_for_session("the first turn", |session| !session.entries().is_empty());
    assert_eq!(missing(&mut ui), ["guard"]);
    assert!(
        notice
            .as_ref()
            .is_some_and(|it| it.starts_with("Blocking hook off: guard")),
        "{notice:?}"
    );
}

/// The first message in no project opens a fresh session with today's hooks.
#[test]
fn focus_warns_a_draft_in_no_project_about_a_newly_broken_guard() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(
        "missing-focus-draft",
        daemon.target(),
        Some(daemon),
        machines,
    );
    ui.act(|window, cx| window.press("secondary-n", cx));
    ui.click("draft-no-project");
    ui.wait_until("the draft in no project", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.in_no_project(cx) && draft.session_key().is_some()
        })
    });
    ui.settle();
    assert!(!shows(&mut ui, MISSING));
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    come_back(&mut ui);
    wait_missing(&mut ui);
    ui.send("hello");
    ui.wait_for_session("the first turn", |session| !session.entries().is_empty());
    assert_eq!(missing(&mut ui), ["guard"]);
}

/// Only the side chat loaded without the guard. Its parent needs no reload.
#[test]
fn focus_offers_to_reload_a_repaired_guard_in_the_visible_side_chat() {
    let mut ui = Harness::start("missing-focus-side", Script::default());
    open_old(&mut ui);
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.send("/side list files");
    ui.wait_for_panel();
    ui.click("approval-allow-once");
    ui.wait_until("the idle side chat", |_, cx, app| {
        app.side_chat(cx)
            .is_some_and(|view| view.read(cx).session().state() == &RunState::Idle)
    });
    wait_missing(&mut ui);
    assert_eq!(missing(&mut ui), Vec::<String>::new());
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[&fixed_guard()])));
    come_back(&mut ui);
    ui.wait_until("reload in the side chat", |window, _, _| {
        is_visible(window, "missing-hooks-reload")
    });
}

/// The parent leads to the original side chat even with another tab selected
/// and the panel hidden.
#[test]
fn a_hidden_side_chat_waits_for_its_panel() {
    let (mut ui, before) = side_chat_waits("missing-side");
    shots_of(&mut ui, "hidden-");
    ui.click("background-put-off-0");
    ui.wait_until("the side warning", |_, cx, app| {
        app.side_chat(cx).is_some_and(|view| {
            view.read(cx).session().id().as_str() == "fork-1"
                && !view.read(cx).session().missing_hooks().is_empty()
        })
    });
    assert_eq!(ui.fake().attaches("fork-1"), before + 1);
}

/// A chat that waits for the person counts among the rows beside a request on
/// a phone's short page, with work running and with none.
#[test]
fn a_waiting_chat_counts_beside_a_request_on_a_short_page() {
    let (mut ui, _) = side_chat_waits("missing-side-short");
    let _phone = OnPhone::new();
    let beside_request = |ui: &mut Harness, more: Option<&str>| {
        ui.send("list the files");
        ui.wait_until("the request", |window, _, _| {
            is_visible(window, "input-card-body")
        });
        scale_window(ui, 100, (750., 320.));
        ui.shot(if more.is_some() { "with-work" } else { "alone" });
        ui.act(|window, _| {
            assert!(is_visible(window, "background-put-off-0"), "{more:?}");
            let count = window.try_find("background-more");
            assert_eq!(count.as_ref().and_then(|it| it.label()), more);
        });
        scale_window(ui, 100, (750., 731.));
        ui.click("approval-allow-once");
        ui.wait_for_session("the answer", |session| session.state() == &RunState::Idle);
    };
    beside_request(&mut ui, None);
    ui.send("background");
    ui.wait_for_session("the work", |session| {
        session.state() == &RunState::Idle && session.background().len() == 1
    });
    beside_request(&mut ui, Some("1 more"));
}

/// "old", whose side chat, hidden, waits for the person as rho restarted
/// without its blocking hook, and how often the chat was attached before.
fn side_chat_waits(name: &'static str) -> (Harness, usize) {
    let mut ui = Harness::start(name, Script::default());
    open_old(&mut ui);
    ui.send("/side stream");
    ui.wait_for_panel();
    ui.wait_until("the side turn", |_, cx, app| {
        app.side_chat(cx)
            .is_some_and(|view| view.read(cx).session().state().is_busy())
    });
    open_from_menu(&mut ui, "History");
    ui.wait_until("History selected", |_, cx, app| app.side_chat(cx).is_none());
    ui.toggle_pane("toggle-right-panel");
    let before = ui.fake().attaches("fork-1");
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.fake().restart();
    wait_missing(&mut ui);
    assert_eq!(ui.fake().attaches("fork-1"), before);
    ui.wait_until("the waiting chat", |window, _, _| {
        is_visible(window, "background-put-off-0")
    });
    (ui, before)
}

/// A session at work off screen as rho restarts isn't opened again without
/// its blocking hook where nobody sees that: it needs the person, and
/// opening it attaches with the notice.
#[test]
fn a_session_off_screen_waits_for_the_person_while_a_blocking_hook_is_missing() {
    let (mut ui, old) = put_off("missing-off-screen", Script::default());
    assert_eq!(ui.fake().attaches(old.as_str()), 1, "only the first one");
    ui.click("session-local-old");
    wait_missing(&mut ui);
    assert_eq!(ui.fake().attaches(old.as_str()), 2);
    ui.wait_until("it no longer needs them", |window, _, _| {
        !says(window, "session-local-old", "Needs you")
    });
}

/// One that can't open for another reason needs nobody before they open it,
/// and doesn't go on saying Working.
#[test]
fn a_session_off_screen_that_cant_open_rests() {
    let (mut ui, old) = works_off_screen("missing-no-folder", Script::default());
    ui.fake().take_folder(old.as_str());
    ui.fake().restart();
    ui.wait_until("it rests", |window, _, _| {
        !says(window, "session-local-old", "Working")
            && !says(window, "session-local-old", "Needs you")
    });
}

/// A long conversation, which fills the pane.
fn long() -> Script {
    Script {
        replay_turns: 12,
        ..Script::default()
    }
}

/// A missing hook that may block is said at once, however long the
/// conversation: a turn a restart cut short goes on as it is opened.
#[test]
fn a_missing_blocking_hook_shows_over_a_long_conversation_put_off() {
    let (mut ui, _) = put_off("missing-long-put-off", long());
    ui.click("session-local-old");
    wait_missing(&mut ui);
    assert!(!shows(&mut ui, "jump-to-latest"), "its end still shows");
}

/// So it is on screen as rho restarts, at the conversation's end, which stays
/// in view, or further up, where what is read stays in place.
#[test]
fn a_missing_blocking_hook_shows_wherever_a_long_conversation_is_read() {
    for (name, scrolled) in [("missing-long-end", false), ("missing-long-up", true)] {
        let mut ui = Harness::start(name, long());
        open_old(&mut ui);
        if scrolled {
            live_line::wheel(&mut ui, 300.);
        }
        assert_eq!(shows(&mut ui, "jump-to-latest"), scrolled);
        let read = older::places(&mut ui);
        ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
        ui.fake().restart();
        wait_missing(&mut ui);
        assert_eq!(shows(&mut ui, "jump-to-latest"), scrolled, "{name}");
        if scrolled {
            let now = older::places(&mut ui);
            assert!(!now.is_empty());
            for (row, place) in now {
                assert_eq!(read.get(&row), Some(&place), "row {row} moved");
            }
        }
    }
}

/// A file fixed as a turn runs shows at once, though rho reports a session's
/// hooks only between turns.
#[test]
fn a_hook_fixed_during_a_turn_shows_fixed_before_it_ends() {
    let mut ui = open_with("missing-busy", &[GUARD]);
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[&fixed_guard()])));
    come_back(&mut ui);
    ui.wait_until("the way to load it", |window, _, _| {
        is_visible(window, "missing-hooks-reload")
    });
    assert!(ui.session().state().is_busy());
}

/// A subagent's session the user wrote to is attached once they open it, not
/// just watched: rho carries on the turn the restart cut short only then.
#[test]
fn a_subagent_the_user_wrote_to_is_attached_after_it_waited() {
    let mut ui = Harness::start("missing-subagent", Script::default());
    let parent = agents::start_a_subagent(&mut ui);
    agents::open_the_subagent(&mut ui);
    agents::end_its_run(&mut ui, &parent);
    ui.send("look further");
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.fake().restart();
    // The parent, on screen, is attached again.
    wait_missing(&mut ui);
    assert_eq!(ui.fake().attaches("sub-1"), 1, "not where nobody sees it");
    agents::open_from_card(&mut ui);
    ui.wait_for_daemon("the attach", |fake| fake.attaches("sub-1") == 2);
    wait_missing(&mut ui);
}

/// While another session is on screen, the parent's row says that a subagent
/// waits. The parent has a line for it, which opens it: only then does it
/// attach, with the notice, and nothing says any more that it waits.
#[test]
fn a_parent_leads_to_its_subagent_that_waits() {
    let mut ui = Harness::start("missing-child", Script::default());
    let parent = agents::start_a_subagent(&mut ui);
    let row = format!("session-local-{}", parent.as_str());
    agents::open_the_subagent(&mut ui);
    agents::end_its_run(&mut ui, &parent);
    ui.send("look further");
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    // The parent rests, so only its subagent waits after the restart.
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    ui.click("composer-stop");
    ui.wait_for_session("the parent at rest", |session| {
        session.state() != &RunState::Running
    });
    ui.click("session-local-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.fake().restart();
    let needs_you = |ui: &mut Harness, what, needs| {
        ui.wait_until(what, |window, _, _| {
            says(window, &row, "Needs you") == needs
        });
    };
    needs_you(&mut ui, "the parent's row says that it waits", true);

    ui.click(Box::leak(row.clone().into_boxed_str()));
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    wait_missing(&mut ui);
    assert_eq!(
        ui.label("background-put-off-0").as_deref(),
        Some("Read the parser: Needs you")
    );
    needs_you(&mut ui, "it still waits", true);
    shots_of(&mut ui, "parent-");
    assert_eq!(ui.fake().attaches("sub-1"), 1);

    ui.click("background-put-off-0");
    ui.wait_for_session("the subagent", |session| session.id().as_str() == "sub-1");
    ui.wait_for_daemon("the attach", |fake| fake.attaches("sub-1") == 2);
    wait_missing(&mut ui);
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    ui.wait_until("no line", |window, _, _| {
        !is_visible(window, "background-put-off-0")
    });
}

/// A side chat put off says so in its session's row, and goes on as that is
/// opened, beside it.
#[test]
fn a_side_chat_that_waits_goes_on_as_its_session_opens() {
    let mut ui = Harness::start("missing-side", Script::default());
    open_old(&mut ui);
    run_turn(&mut ui);
    ui.send("/side why ls");
    ui.wait_until("the side chat's question", |_, cx, app| {
        let side = app.side_chat(cx);
        side.is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction)
    });
    ui.click("session-local-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.fake().restart();
    ui.wait_until("the row says that it waits", |window, _, _| {
        says(window, "session-local-old", "Needs you")
    });
    assert_eq!(ui.fake().attaches("fork-1"), 1);

    open_old(&mut ui);
    ui.wait_for_daemon("the attach", |fake| fake.attaches("fork-1") == 2);
    ui.wait_until("it no longer waits for that", |window, _, _| {
        !says(window, "session-local-old", "Needs you")
    });
    assert!(!shows(&mut ui, "background-put-off-0"));
}

/// A fresh connection beside a stalled one tries a side chat put off again.
/// Refused for another reason by then, it no longer waits for the person.
#[cfg(unix)]
#[test]
fn a_child_refused_for_another_reason_stops_saying_that_it_waits() {
    let (_dir, remote, sshd, mut ui) =
        reconnect::open_old_on_box("missing-stall", Script::default());
    let side = SessionId::from("fork-1");
    let waits = |window: &Window| says(window, "session-box-old", "Needs you");
    run_turn(&mut ui);
    ui.send("/side why ls");
    ui.wait_until("the side chat's question", |_, cx, app| {
        let side = app.side_chat(cx);
        side.is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction)
    });
    ui.click("session-box-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    remote.edit_hooks_file(Some(&hooks_file(&[GUARD])));
    remote.restart();
    ui.wait_until("the row says that it waits", |window, _, _| waits(window));

    remote.edit_hooks_file(None);
    remote.refuse_attaches(&side);
    sshd.stall();
    ui.wait_until("another try", |_, _, _| {
        remote.refused_attaches(side.as_str()) == 1
    });
    ui.wait_until("it no longer waits", |window, _, _| !waits(window));
}

/// A subagent at work without a blocking hook says so for as long as its run
/// goes on, though rho reports no hooks of it then.
#[test]
fn a_subagents_run_shows_its_missing_blocking_hook() {
    let mut ui = Harness::start("missing-run", Script::default());
    ui.fake().tell_observers_of_missing_hooks();
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    let parent = agents::start_a_subagent(&mut ui);
    agents::open_the_subagent(&mut ui);
    wait_missing(&mut ui);
    come_back(&mut ui);
    ui.settle();
    assert_eq!(missing(&mut ui), ["guard"], "read again");
    assert!(shows(&mut ui, MISSING));
    agents::end_its_run(&mut ui, &parent);
    ui.wait_until("nothing of it runs", |window, _, _| {
        !is_visible(window, MISSING)
    });
}

/// Come back to once rho let it go, a subagent's session is only watched,
/// and lacks nothing until it is opened again: a hook fixed meanwhile isn't
/// said to be off.
#[test]
fn a_subagent_let_go_says_nothing_of_a_hook_fixed_since() {
    let mut ui = Harness::start("missing-let-go", Script::default());
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    let parent = agents::start_a_subagent(&mut ui);
    agents::open_the_subagent(&mut ui);
    agents::end_its_run(&mut ui, &parent);
    ui.send("look further");
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the follow-up's turn to end", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    wait_missing(&mut ui);
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    agents::unload(&mut ui);
    ui.fake()
        .edit_hooks_file(Some(&hooks_file(&[&fixed_guard()])));
    agents::open_from_card(&mut ui);
    agents::end_of_observe(&mut ui);
    ui.wait_until("no notice", |window, _, _| !is_visible(window, MISSING));
}

/// "old", put off after a restart as "s1" is on screen.
fn put_off(name: &'static str, script: Script) -> (Harness, SessionId) {
    let (mut ui, old) = works_off_screen(name, script);
    ui.fake().edit_hooks_file(Some(&hooks_file(&[GUARD])));
    ui.fake().restart();
    ui.wait_until("the sign that it needs the person", |window, _, _| {
        says(window, "session-local-old", "Needs you")
    });
    ui.settle();
    (ui, old)
}

/// "old" at work, as "s1" is on screen.
fn works_off_screen(name: &'static str, script: Script) -> (Harness, SessionId) {
    let mut ui = Harness::start(name, script);
    let old = SessionId::from("old");
    open_old(&mut ui);
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    ui.click("session-local-s1");
    ui.wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    (ui, old)
}
