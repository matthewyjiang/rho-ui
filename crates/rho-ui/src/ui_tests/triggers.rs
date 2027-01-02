//! Triggers in the title bar of the session they run in, and in Settings →
//! Triggers: live as the daemon pushes them, what is asked of one, and the
//! form that adds and edits them.

use rho_ui_core::{
    fake_daemon::TriggerMethods, GitHead, JobState, ListedTrigger, Trigger, TriggerRun,
    TriggerTarget, TriggerTime,
};

use super::{
    configured::{open_with_s1, retype, wait_gone},
    *,
};

/// `name`, which runs every hour in `session`, and last did 40 minutes ago
/// and stands as `state`.
pub(super) fn hourly(name: &str, session: &str, state: JobState) -> ListedTrigger {
    let now = u64::try_from(crate::time::now_unix()).expect("a clock past 1970");
    let session = || SessionId::from(session).into();
    let target = TriggerTarget::Session { session: session() };
    let mut trigger = Trigger::new(name, "Look at the runs", target);
    trigger.when = Some(TriggerTime::Every { seconds: 3600 });
    let run = TriggerRun::new(now - 2400, None, session(), state);
    ListedTrigger::new(trigger, Some(now + 1200), Some(run), None)
}

/// Session s1, open.
fn open_session(name: &'static str) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its history", |session| !session.is_replaying());
    ui
}

/// Settings on its Triggers page, once it shows `id`.
fn open_page(ui: &mut Harness, id: &'static str) {
    open_settings(ui);
    open_settings_page(ui, "Triggers");
    ui.wait_until("the page", |window, _, _| is_visible(window, id));
}

/// Picks `item` in the title bar's menu of triggers.
fn pick(ui: &mut Harness, item: &str) {
    ui.click("title-triggers");
    click_menu_item(ui, item);
}

/// A trigger added elsewhere shows in the session it runs in, and only
/// there, with nothing asked for. What its run needs comes and goes with
/// the run's state, and the menu pauses, resumes and deletes it, even while
/// a run it was asked for waits on its check.
#[test]
fn a_sessions_title_bar_follows_and_acts_on_its_triggers() {
    let mut ui = open_session("triggers-session");
    ui.fake()
        .put_trigger(hourly("elsewhere", "old", JobState::WaitingForInput));
    ui.fake()
        .put_trigger(hourly("runs-check", "s1", JobState::Completed));
    ui.wait_until("the button", |window, _, _| {
        is_visible(window, "title-triggers")
    });
    let well = ui.label("title-triggers");
    ui.fake()
        .put_trigger(hourly("runs-check", "s1", JobState::WaitingForInput));
    ui.wait_until("it needs the person", |window, _, _| {
        label_of(window, "title-triggers") != well
    });
    ui.fake()
        .put_trigger(hourly("runs-check", "s1", JobState::Completed));
    ui.wait_until("nothing needs the person", |window, _, _| {
        label_of(window, "title-triggers") == well
    });

    let paused = |fake: &FakeDaemon| {
        let triggers = fake.triggers();
        let mut paused = triggers.iter().filter(|listed| listed.trigger.paused);
        paused.next().map(|listed| listed.trigger.name.clone())
    };
    pick(&mut ui, "Pause");
    ui.wait_for_daemon("it paused", |fake| {
        paused(fake).as_deref() == Some("runs-check")
    });
    ui.wait_until("the bar says so", |window, _, _| {
        label_of(window, "title-triggers") != well
    });
    pick(&mut ui, "Resume");
    ui.wait_for_daemon("it resumed", |fake| paused(fake).is_none());

    ui.fake().hold(Answers::TriggerRuns);
    pick(&mut ui, "Run now");
    ui.wait_for_daemon("the run asked for", |fake| {
        fake.waiting(Answers::TriggerRuns) == 1
    });
    pick(&mut ui, "Delete…");
    ui.click("confirm-ok");
    ui.wait_until("the button gone", |window, _, _| {
        window.try_find("title-triggers").is_none()
    });
    ui.fake().release(Answers::TriggerRuns);
    let left = ui.fake().triggers();
    let left: Vec<_> = left.iter().map(|listed| &*listed.trigger.name).collect();
    assert_eq!(left, ["elsewhere"]);
}

/// A run asked for on the page starts, one whose check finds nothing new
/// says so, and a check that failed says why in
/// the row, without a tooltip. A row's text opens its session, over which
/// Settings closes; one whose session is gone opens nothing.
#[test]
fn the_page_runs_triggers_and_opens_their_sessions() {
    let mut ui = Harness::start("triggers-page", Script::default());
    ui.fake()
        .put_trigger(hourly("runs-check", "s1", JobState::Completed));
    let mut failing = hourly("pr-watch", "s1", JobState::Completed);
    failing.trigger.check = Some("false".to_owned());
    ui.fake().put_trigger(failing);
    let mut quiet = hourly("quiet", "s1", JobState::Completed);
    quiet.trigger.check = Some("true".to_owned());
    ui.fake().put_trigger(quiet);
    ui.fake()
        .put_trigger(hourly("deleted", "deleted", JobState::Completed));
    open_page(&mut ui, "trigger-row-pr-watch");
    ui.act(|window, _| assert!(window.try_find("trigger-why-pr-watch").is_none()));

    let ran = |fake: &FakeDaemon, name: &str| {
        let mut triggers = fake.triggers().into_iter();
        let listed = triggers.find(|listed| listed.trigger.name == name);
        listed
            .and_then(|listed| listed.last_run)
            .map(|run| run.state)
    };
    ui.click("trigger-run-runs-check");
    // The button is off from the click on, before the daemon has the run.
    ui.wait_for_daemon("the run", |fake| {
        ran(fake, "runs-check") == Some(JobState::Running)
    });
    ui.wait_until("it runs", |window, _, _| {
        !is_usable(window, "trigger-run-runs-check") && is_usable(window, "trigger-on-runs-check")
    });

    ui.click("trigger-run-quiet");
    ui.wait_until("that nothing is new", |window, _, _| {
        label_of(window, "notice-words").is_some_and(|said| said.contains("quiet found nothing"))
    });
    assert_eq!(ran(ui.fake(), "quiet"), Some(JobState::Completed));

    ui.click("trigger-run-pr-watch");
    ui.wait_until("why it didn't", |window, _, _| {
        is_visible(window, "trigger-why-pr-watch")
    });
    assert_eq!(ran(ui.fake(), "pr-watch"), Some(JobState::Completed));

    ui.act(|window, _| {
        assert!(is_visible(window, "trigger-row-deleted"));
        assert!(window.try_find("trigger-open-deleted").is_none());
    });
    ui.click("trigger-open-runs-check");
    ui.wait_for_session("its session", |session| session.id().as_str() == "s1");
    ui.settle();
    ui.wait_until("Settings closed", |window, _, _| {
        window.try_find("settings-view").is_none()
    });
}

/// A Rho from before triggers says so on the page, and is asked nothing.
#[test]
fn an_older_rho_shows_no_triggers() {
    let mut ui = Harness::start(
        "triggers-older",
        Script {
            triggers: TriggerMethods::Missing,
            ..Script::default()
        },
    );
    open_page(&mut ui, "triggers-too-old");
}

/// Triggers that couldn't be read are read again on Refresh: nothing else
/// asks while the machine stays connected, and until then none are pushed.
#[test]
fn triggers_that_failed_to_read_are_read_again() {
    let script = Script {
        triggers: TriggerMethods::Refused,
        ..Script::default()
    };
    let mut ui = Harness::start("triggers-refused", script);
    open_page(&mut ui, "triggers-refresh");
    ui.fake()
        .put_trigger(hourly("nightly", "s1", JobState::Completed));
    ui.shot("failed");
    ui.fake().serve_triggers();
    ui.click("triggers-refresh");
    ui.wait_until("the trigger", |window, _, _| {
        is_visible(window, "trigger-row-nightly")
    });
    ui.act(|window, _| assert!(!is_visible(window, "triggers-refresh")));
}

/// What rho refuses stays in the form, with rho's reason, and is saved once
/// it is right, in the project of the session on screen. A name that is
/// taken is told before rho would replace that trigger. The form fits a
/// phone.
#[test]
fn a_trigger_is_added_once_rho_takes_it() {
    let mut ui = open_with_s1("trigger-add", Script::default());
    open_settings_page(&mut ui, "Triggers");
    ui.click("trigger-add");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "trigger-form-save")
    });
    // The name has the keyboard.
    ui.act(|window, cx| window.input("issues", cx));
    ui.click("trigger-form-runs");
    click_label(&mut ui, "Repeatedly");
    retype(&mut ui, "trigger-form-every", "30");
    click_label(&mut ui, "minutes");
    ui.click("trigger-form-save");
    ui.wait_until("rho's reason", |window, _, _| {
        is_visible(window, "trigger-form-refused")
    });
    ui.click("trigger-form-prompt");
    ui.act(|window, cx| window.input("Read each new issue", cx));
    ui.click("trigger-form-advanced");
    shot_dialog(&mut ui, "Add trigger", "form");
    scale_window(&mut ui, 100, (390., 844.));
    shot_dialog(&mut ui, "Add trigger", "form-phone");
    let form = ui.bounds_of("trigger-form");
    for id in [
        "trigger-form-every",
        "trigger-form-project",
        "trigger-form-mode",
    ] {
        let part = ui.bounds_of(id);
        assert!(
            part.left() >= form.left() && part.right() <= form.right(),
            "{id} at {part:?} leaves {form:?}"
        );
    }
    ui.act(|window, _| {
        let tab = window.find_by_label("Existing").bounds();
        assert!(tab.right() <= form.right(), "{tab:?} leaves {form:?}");
    });
    scale_window(&mut ui, 100, (1200., 900.));
    ui.click("trigger-form-save");
    wait_gone(&mut ui, "trigger-form");

    let target = TriggerTarget::Workspace {
        path: "/w/a".into(),
    };
    let mut want = Trigger::new("issues", "Read each new issue", target);
    want.when = Some(TriggerTime::Every { seconds: 1800 });
    let saved = |ui: &mut Harness| -> Vec<Trigger> {
        let listed = ui.fake().triggers().into_iter();
        listed.map(|listed| listed.trigger).collect()
    };
    assert_eq!(saved(&mut ui), [want.clone()]);
    ui.shot("listed");

    ui.click("trigger-add");
    ui.wait_until("the form again", |window, _, _| {
        is_visible(window, "trigger-form-save")
    });
    ui.act(|window, cx| window.input("issues", cx));
    ui.wait_until("that the name is taken", |window, _, _| {
        is_visible(window, "trigger-form-name-line")
    });
    ui.click("trigger-form-prompt");
    ui.act(|window, cx| window.input("Another", cx));
    ui.click("trigger-form-save");
    ui.settle();
    assert_eq!(saved(&mut ui), [want]);
}

/// From a session in a worktree, a new trigger starts sessions in the
/// worktree's project, also one that isn't in the project list.
#[test]
fn a_trigger_added_in_a_worktree_runs_in_its_project() {
    let daemon = FakeDaemon::start(Script::default());
    let head = GitHead::Branch {
        reference: "refs/heads/fix".to_owned(),
    };
    let (tree, main) = (Path::new("/w/a"), Path::new("/w/main"));
    daemon.add_checkout(tree, main, head, None);
    keep(&daemon, &["s1"]);
    let target = daemon.target();
    let projects = Projects::of(["/w/b"]);
    let mut ui = Harness::open("trigger-add-worktree", target, Some(daemon), projects);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("its project", |window, _, _| {
        label_of(window, "title-project-names").is_some_and(|names| names == "main")
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Triggers");
    ui.click("trigger-add");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "trigger-form-save")
    });
    ui.act(|window, cx| window.input("issues", cx));
    ui.click("trigger-form-prompt");
    ui.act(|window, cx| window.input("Look", cx));
    ui.click("trigger-form-save");
    wait_gone(&mut ui, "trigger-form");
    let target = TriggerTarget::Workspace { path: main.into() };
    assert_eq!(ui.fake().triggers()[0].trigger.target, target);
}

/// Changing a trigger's prompt keeps all else it was set to, also what the
/// form shows only under Advanced or has no choice for in a new one.
#[test]
fn editing_a_trigger_keeps_the_rest_of_it() {
    let now = u64::try_from(crate::time::now_unix()).expect("a clock past 1970");
    // Two days on, at a second that the form doesn't show.
    let later = (now / 60 + 2 * 24 * 60) * 60 + 30;
    let in_session = || TriggerTarget::Session {
        session: SessionId::from("s1").into(),
    };
    let in_project = || TriggerTarget::Workspace {
        path: "/w/elsewhere".into(),
    };
    let trigger = |name: &str, target, when| {
        let mut trigger = Trigger::new(name, "Look", target);
        trigger.when = when;
        trigger
    };
    let mut every = trigger(
        "every",
        in_session(),
        Some(TriggerTime::Every { seconds: 90 }),
    );
    every.check = Some("./news".to_owned());
    every.daily_limit = Some(200);
    every.paused = true;
    // As `rho triggers add --at` takes it.
    let at = "7:30".to_owned();
    let mut daily = trigger("daily", in_project(), Some(TriggerTime::Daily { at }));
    daily.agent = Some("gone".to_owned());
    daily.permission_mode = Some(PermissionMode::Plan.to_wire());
    let once_at = TriggerTime::Once {
        at: Some(later),
        every_seconds: None,
    };
    let once_found = TriggerTime::Once {
        at: Some(later),
        every_seconds: Some(300),
    };
    let mut found = trigger("found", in_session(), Some(once_found));
    found.check = Some("./done".to_owned());
    let mut ui = open_with_s1("trigger-edit", Script::default());
    for (menu, mut want) in [
        ("trigger-menu-every", every),
        ("trigger-menu-daily", daily),
        (
            "trigger-menu-once",
            trigger("once", in_project(), Some(once_at)),
        ),
        ("trigger-menu-found", found),
        (
            "trigger-menu-by-hand",
            trigger("by-hand", in_session(), None),
        ),
    ] {
        // Alone, so that its row is in view.
        for listed in ui.fake().triggers() {
            ui.fake().remove_trigger(&listed.trigger.name);
        }
        let listed = ListedTrigger::new(want.clone(), None, None, None);
        let by_agent = (want.name == "daily").then(|| SessionId::from("s1").into());
        ui.fake().put_trigger(listed.added_by(by_agent));
        open_settings_page(&mut ui, "Triggers");
        ui.click(menu);
        click_menu_item(&mut ui, "Edit…");
        ui.wait_until("the form", |window, _, _| {
            is_visible(window, "trigger-form-save")
        });
        shot_dialog(&mut ui, "Save", &want.name);
        retype(&mut ui, "trigger-form-prompt", "Look again");
        ui.click("trigger-form-save");
        wait_gone(&mut ui, "trigger-form");
        want.prompt = "Look again".to_owned();
        let saved = ui.fake().triggers();
        let saved: Vec<_> = saved.into_iter().map(|listed| listed.trigger).collect();
        assert_eq!(saved, [want]);
    }
}

/// Arrows reach every unit of a trigger that runs every so many seconds, and
/// come back: the units stay as the form opened with them.
#[test]
fn arrows_reach_every_unit_of_a_trigger_in_seconds() {
    let mut ui = open_with_s1("trigger-units", Script::default());
    let target = TriggerTarget::Workspace {
        path: "/w/a".into(),
    };
    let mut trigger = Trigger::new("every", "Look", target);
    trigger.when = Some(TriggerTime::Every { seconds: 90 });
    ui.fake()
        .put_trigger(ListedTrigger::new(trigger, None, None, None));
    open_settings_page(&mut ui, "Triggers");
    ui.click("trigger-menu-every");
    click_menu_item(&mut ui, "Edit…");
    ui.click("trigger-form-unit-0");
    for unit in [
        "trigger-form-unit-1",
        "trigger-form-unit-2",
        "trigger-form-unit-3",
        "trigger-form-unit-0",
    ] {
        ui.act(|window, cx| window.press("right", cx));
        ui.act(|window, _| assert_eq!(window.find(unit).focused(), Some(true), "{unit}"));
    }
}
