//! Triggers in the title bar of the session they run in, and in Settings →
//! Triggers: live as the daemon pushes them, and what is asked of one.

use rho_ui_core::{
    fake_daemon::{Pose, TriggerMethods},
    JobState, ListedTrigger, Trigger, TriggerRun, TriggerTarget, TriggerTime,
};

use super::*;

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

/// The lead of a routine gets a section of its own once it adds a trigger,
/// be it paused and its sessions elsewhere. The section folds, across runs
/// too, and stays when the connection ends.
#[test]
fn a_routines_lead_gets_a_section_with_its_trigger() {
    const HEADER: &str = "routines-header";
    const LEAD: &str = "session-local-issues";
    let home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let folder = |name: &str| {
        let folder = home.path().join(name);
        std::fs::create_dir_all(&folder).expect("its folder");
        folder
    };
    daemon.save_lead("lead", &folder("leads"), "Ship the picker", &[]);
    daemon.save_session("issues", &folder("issues"), "New issues");
    daemon.set_agent("issues", "issues-lead");
    for (id, title) in [("i-12", "Crash on resize"), ("i-14", "Slow first paint")] {
        daemon.start_session("issues", id, title, Started::Idle);
        daemon.set_agent(id, "issue-agent");
    }
    keep(&daemon, &["s1"]);
    let elsewhere = TriggerTarget::Workspace {
        path: home.path().to_path_buf(),
    };
    let mut trigger = Trigger::new("issues", "Look into it", elsewhere);
    trigger.when = Some(TriggerTime::Every { seconds: 60 });
    trigger.paused = true;
    let lead = SessionId::from("issues").into();
    let trigger = ListedTrigger::new(trigger, None, None, None).added_by(Some(lead));
    let machines = Machines {
        rho_home: Some(home.path().to_path_buf()),
        ..Machines::default()
    };
    let target = daemon.target();
    let mut ui = Harness::open_with("routines", target, Some(daemon), machines);
    ui.wait_until("the list", |window, _, _| {
        is_visible(window, "leads-header") && is_visible(window, LEAD)
    });
    ui.act(|window, _| assert!(window.try_find(HEADER).is_none(), "no trigger"));

    ui.fake().put_trigger(trigger);
    ui.wait_until("the section", |window, _, _| is_visible(window, HEADER));
    ui.fake().pose("i-12", Pose::Working);
    ui.wait_until("an item at work", |window, _, _| {
        label_of(window, "session-local-issues-status").as_deref() == Some("Working")
    });
    let section = ui.bounds_of(HEADER);
    let leads = ui.bounds_of("leads-header");
    let row = ui.bounds_of(LEAD);
    assert!(section.top() < row.top() && row.top() < leads.top());
    ui.shot("section");

    ui.click(HEADER);
    ui.wait_until("it folds", |window, _, _| !is_visible(window, LEAD));
    let mut ui = ui.reopen("routines-reopened");
    ui.wait_until("folded still", |window, _, _| {
        is_visible(window, HEADER) && !is_visible(window, LEAD)
    });
    ui.click(HEADER);
    ui.wait_until("it opens", |window, _, _| is_visible(window, LEAD));

    ui.fake().stop();
    ui.wait_until("its connection gone", |_, cx, app| {
        let status = app.machine_status(&MachineId::local(), cx);
        !matches!(status, Some(MachineStatus::Ready { .. }))
    });
    assert!(ui.label(HEADER).is_some(), "its machine is gone");
}
