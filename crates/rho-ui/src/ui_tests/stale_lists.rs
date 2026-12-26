//! A daemon that refuses to list its sessions or their jobs, its
//! connection up: the sidebar says each list is stale until it answers. And
//! one slow to list them while its jobs change. And lists another client
//! changed.

use std::{path::Path, time::Duration};

use gpui_kit::{
    test::{TestQueryExt as _, TestWindowExt as _},
    WindowVisibility,
};

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Pose, Script, Started},
    JobFeed, NewSessionMark, PromptedBy,
};

use super::{
    advance_until, bounds, click_label, is_visible, keep, menu_labels, restore, Harness, Machines,
};
use crate::{
    app::{GATHER, RELIST},
    machines::SessionKey,
};

/// Whether element `id` is in sight.
fn shows(ui: &mut Harness, id: &'static str) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, id))
        .expect("window is open")
}

/// Lists the daemon goes on refusing each show why in the sidebar's footer,
/// the connection staying up, and the warnings clear once it answers. The
/// job feed asks again every [`JobFeed::POLL`]; the sessions are listed
/// again as the jobs change.
#[test]
fn refused_lists_show_stale_until_the_daemon_answers() {
    let script = Script {
        failed_session_lists: usize::MAX,
        failed_job_reads: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("stale-lists", script);
    ui.wait_until("the jobs shown stale", |window, _, _| {
        is_visible(window, "jobs-error-local")
    });
    advance_until(&mut ui, JobFeed::POLL, "the sessions shown stale", |ui| {
        shows(ui, "sessions-error-local")
    });
    ui.shot("stale");

    ui.fake().fail_session_lists(0);
    ui.fake().start_session("s1", "next", "Next", Started::Idle);
    advance_until(&mut ui, JobFeed::POLL, "both lists current", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                !is_visible(window, "sessions-error-local")
                    && !is_visible(window, "jobs-error-local")
                    && is_visible(window, "session-local-s1")
            })
            .expect("window is open")
    });
    assert_eq!(ui.fake().hellos(), 1, "the connection stayed up");
    ui.shot("current");
}

/// A session list refused once is read again without a word: at launch the
/// last session still reopens, and later the rows stay as they are.
#[test]
fn a_session_list_refused_once_is_read_again_quietly() {
    let (local, remote) = (restore::machine(), restore::machine());
    let state = restore::saved(&local, &remote);
    remote.fail_session_lists(1);
    let mut ui = restore::launch(&local, &remote, &state);
    advance_until(&mut ui, JobFeed::POLL, "the last session reopened", |ui| {
        assert!(!shows(ui, "sessions-error-box"), "no error");
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).active_session().is_some())
    });

    // Else the first jobs may come only now, which alone read no list.
    ui.wait_until("the first lists read", |_, _, app| !app.reads_sessions());
    remote.fail_session_lists(1);
    remote.save_session("later", Path::new("/w/later"), "Later");
    // Its job has the sessions listed again.
    remote.start_session("old", "child", "Child", Started::Idle);
    advance_until(&mut ui, JobFeed::POLL, "the list read again", |ui| {
        assert!(!shows(ui, "sessions-error-box"), "no error");
        assert!(shows(ui, "session-box-old"), "the row stays");
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let listed = app.read(cx).listed_sessions(cx);
            listed.iter().any(|(key, _)| key.id.as_str() == "later")
        })
    });
}

/// A list read page by page lands though the jobs change before every
/// page: a lead at rest, which only that list has, holds the workers its
/// orchestrator started, rather than each standing on its own, and until
/// it lands they wait for it out of sight, but for one that asks for an
/// approval. A change the read came too late for shows once it is read
/// again.
#[test]
fn a_list_lands_while_the_jobs_keep_changing() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", Path::new("/w/lead"), "Ship the parser", &[]);
    daemon.start_session("lead", "orch", "Parser", Started::Idle);
    daemon.save_session("plain", Path::new("/w/plain"), "Plain");
    let workers: Vec<String> = (1..=6).map(|n| format!("w{n}")).collect();
    for worker in &workers {
        daemon.start_session("orch", worker, worker, Started::Idle);
    }
    keep(&daemon, &["lead", "plain"]);
    daemon.page_sessions_by(2);
    daemon.hold(Answers::SessionLists);
    let mut ui = Harness::open_with(
        "busy-lists",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    ui.wait_until("the jobs followed", |window, _, _| {
        is_visible(window, "new-session")
    });

    // Each round a worker's turn starts or ends, then one page is answered.
    let listed = |ui: &mut Harness| ui.label("session-local-lead").is_some();
    let mut title = String::new();
    let turns = workers.iter().flat_map(|id| [(id, true), (id, false)]);
    for (worker, starts) in turns {
        advance_until(&mut ui, JobFeed::POLL, "a page asked", |ui| {
            ui.fake().waiting(Answers::SessionLists) > 0
        });
        title = format!("Plain, {worker} working: {starts}");
        ui.fake().retitle("plain", &title);
        // The first worker asks for an approval, which never waits.
        let asks = starts && worker == "w1";
        if asks {
            ui.fake().pose(worker, Pose::Approval("cargo test"));
        } else if starts {
            ui.fake().pose(worker, Pose::Working);
        } else {
            ui.fake().finish(worker);
        }
        let key = SessionKey::local(worker);
        advance_until(&mut ui, JobFeed::POLL, "the worker's turn", |ui| {
            let app = ui.app.clone();
            ui.cx.update(|cx| app.read(cx).listed_busy(&key, cx)) == starts
        });
        if !listed(&mut ui) {
            let row = format!("session-local-{worker}");
            if asks {
                assert!(ui.label(row).is_some(), "{worker} asks, so shows");
            } else {
                assert_eq!(ui.label(row), None, "{worker} waits for its lead");
            }
        }
        let asked = ui.fake().detailed_lists();
        ui.fake().release(Answers::SessionLists);
        ui.fake().hold(Answers::SessionLists);
        advance_until(&mut ui, JobFeed::POLL, "the next page asked", |ui| {
            ui.fake().detailed_lists() > asked
        });
        if listed(&mut ui) {
            break;
        }
    }
    ui.shot("busy");
    assert!(
        listed(&mut ui),
        "the list landed while workers' turns came and went"
    );
    assert_eq!(ui.label("session-local-w1"), None, "under its lead");

    ui.fake().release(Answers::SessionLists);
    ui.wait_for_label("session-local-plain-title", &title);
}

/// Has the app read the list again, as when the user comes back to it.
fn come_back(ui: &mut Harness) {
    let app = ui.app.clone();
    ui.act(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_visibility(WindowVisibility::Visible, cx);
        });
    });
}

/// Waits for the app to hear that session `id` is at work, which its daemon
/// pushes: the clock stands still, as time alone has the list read again.
fn wait_for_work(ui: &mut Harness, id: &str) {
    let key = SessionKey::local(id);
    ui.wait_until("the session's work", |_, cx, app| app.listed_busy(&key, cx));
}

/// Lets the one held page of `daemon`'s list go, and holds the next.
fn let_a_page_go(ui: &mut Harness, daemon: &FakeDaemon) {
    let asked = daemon.detailed_lists();
    daemon.release(Answers::SessionLists);
    daemon.hold(Answers::SessionLists);
    ui.wait_until("the next page asked for", |_, _, _| {
        daemon.detailed_lists() > asked
    });
}

/// The first page of a connection's first list shows while the rest is
/// read, with a lead among the leads, and the session last on screen, which
/// it lacks, still reopens with the whole list. A later read shows nothing
/// before all of it is there.
#[test]
fn the_first_page_of_the_first_list_shows_before_the_rest() {
    let (local, remote) = (restore::machine(), restore::machine());
    let state = restore::saved(&local, &remote);
    remote.save_session("plain", Path::new("/w/plain"), "Plain");
    remote.save_lead("lead", Path::new("/w/lead"), "Ship the parser", &[]);
    keep(&remote, &["plain", "lead"]);
    remote.page_sessions_by(2);
    remote.hold(Answers::SessionLists);
    let mut ui = restore::launch(&local, &remote, &state);
    ui.wait_until("the first page asked for", |_, _, _| {
        remote.waiting(Answers::SessionLists) == 1
    });
    let_a_page_go(&mut ui, &remote);
    ui.wait_until("the first page", |window, _, _| {
        is_visible(window, "leads-header") && is_visible(window, "session-box-lead")
    });
    ui.shot("first-page");
    assert!(shows(&mut ui, "session-box-plain"));
    assert!(!shows(&mut ui, "session-box-old"), "on the second page");
    remote.release(Answers::SessionLists);
    ui.wait_for_session("the last session", |session| session.id().as_str() == "old");
    assert!(shows(&mut ui, "session-box-old"));
    ui.wait_until("the lists read", |_, _, app| !app.reads_sessions());

    remote.retitle("plain", "Renamed elsewhere");
    remote.hold(Answers::SessionLists);
    come_back(&mut ui);
    ui.wait_until("the list asked for again", |_, _, _| {
        remote.waiting(Answers::SessionLists) == 1
    });
    let_a_page_go(&mut ui, &remote);
    let title = |ui: &mut Harness| ui.label("session-box-plain-title");
    assert_eq!(title(&mut ui).as_deref(), Some("Plain"));
    remote.release(Answers::SessionLists);
    ui.wait_for_label("session-box-plain-title", "Renamed elsewhere");
}

/// A daemon that refuses the rest of its list leaves the first page, beside
/// why the others are missing.
#[test]
fn a_first_page_stays_when_the_rest_is_refused() {
    let daemon = FakeDaemon::start(Script::default());
    for id in ["oldest", "older", "newest"] {
        daemon.save_session(id, Path::new("/w/plain"), id);
    }
    keep(&daemon, &["oldest", "older", "newest"]);
    daemon.page_sessions_by(2);
    daemon.hold(Answers::SessionLists);
    let machines = Machines::default();
    let mut ui = Harness::open_with("rest-refused", daemon.target(), Some(daemon), machines);
    ui.wait_for_daemon("the first page asked for", |fake| {
        fake.waiting(Answers::SessionLists) == 1
    });
    ui.fake().fail_session_lists(usize::MAX);
    ui.fake().release(Answers::SessionLists);
    advance_until(&mut ui, JobFeed::POLL, "why the rest is missing", |ui| {
        shows(ui, "sessions-error-local")
    });
    assert!(shows(&mut ui, "session-local-newest"));
    assert!(!shows(&mut ui, "session-local-oldest"));
}

/// Connecting reads the list once, whether the jobs come before it or
/// after, when it has every session they name.
#[test]
fn a_connection_reads_the_list_once() {
    for held in [Answers::SessionLists, Answers::JobLists] {
        let daemon = FakeDaemon::start(Script::default());
        for id in ["busy", "plain"] {
            daemon.save_session(id, Path::new("/w/plain"), id);
        }
        keep(&daemon, &["busy", "plain"]);
        daemon.pose("busy", Pose::Working);
        daemon.hold(held);
        let mut ui = Harness::open_with(
            "one-read",
            daemon.target(),
            Some(daemon),
            Machines::default(),
        );
        if held == Answers::SessionLists {
            wait_for_work(&mut ui, "busy");
        } else {
            ui.wait_until("the list", |window, _, _| {
                is_visible(window, "session-local-plain")
            });
        }
        ui.fake().release(held);
        wait_for_work(&mut ui, "busy");
        ui.wait_until("the list read", |window, _, app| {
            is_visible(window, "session-local-plain") && !app.reads_sessions()
        });
        let connecting = ui.fake().detailed_lists();
        come_back(&mut ui);
        ui.wait_until("another read", |_, _, app| !app.reads_sessions());
        let one = ui.fake().detailed_lists() - connecting;
        assert_eq!(connecting, one, "{held:?} held: the pages of one read");
    }
}

/// Turns that start and end close together have the background work and
/// Rho's status read once for all of them, no later than [`GATHER`] after
/// the last read. A session that asks for something shows at once, with all
/// that waited, and so does the end of a turn a person prompted.
#[test]
fn changes_close_together_are_read_once() {
    let mut ui = at_rest("gathered");
    let reads = |fake: &FakeDaemon| (fake.background_lists(), fake.statuses());
    // Connecting asks for the status once more, for the credential store.
    ui.wait_for_daemon("the first read of each", |fake| reads(fake) == (1, 2));
    ui.cx.advance_clock(GATHER);
    ui.fake().set_prompted_by("older", PromptedBy::Agent);
    ui.fake().pose("oldest", Pose::Working);
    // The clock stands still: the first change waits for nothing.
    wait_for_work(&mut ui, "oldest");
    ui.wait_for_daemon("its read of each", |fake| reads(fake) == (2, 3));

    for _ in 0..3 {
        ui.fake().pose("older", Pose::Working);
        round_trip(&mut ui);
        ui.fake().finish("older");
        round_trip(&mut ui);
    }
    ui.fake().pose("older", Pose::Working);
    ui.fake().pose("newest", Pose::Approval("cargo test"));
    wait_for_work(&mut ui, "newest");
    let older = SessionKey::local("older");
    ui.wait_until("what waited with it", |_, cx, app| {
        app.listed_busy(&older, cx)
    });
    ui.wait_for_daemon("one read of each for all", |fake| reads(fake) == (3, 4));

    ui.fake().finish("older");
    round_trip(&mut ui);
    let app = ui.app.clone();
    assert!(
        ui.cx.update(|cx| app.read(cx).listed_busy(&older, cx)),
        "it waits for others"
    );
    ui.cx.advance_clock(GATHER);
    ui.wait_until("the turn's end", |_, cx, app| !app.listed_busy(&older, cx));

    ui.fake().set_prompted_by("oldest", PromptedBy::Person);
    ui.fake().finish("oldest");
    let oldest = SessionKey::local("oldest");
    ui.wait_until("the person's turn's end", |_, cx, app| {
        !app.listed_busy(&oldest, cx)
    });
}

/// A list that took long to read isn't read back to back: a change of other
/// agents' work, whether it comes during the read or after it, has it read
/// again only once as much time has passed as the read took. What a person
/// may wait on, and the person coming back, have it read at once.
#[test]
fn a_slow_list_rests_as_long_as_it_took() {
    let mut ui = at_rest("list-rests");
    for id in ["oldest", "older"] {
        ui.fake().set_prompted_by(id, PromptedBy::Agent);
    }

    read_slowly(&mut ui, &|ui| {
        ui.fake().pose("oldest", Pose::Working);
        wait_for_work(ui, "oldest");
    });
    ui.wait_until("the list landed", |_, _, app| app.rests());
    let asked = ui.fake().detailed_lists();
    ui.cx.advance_clock(TOOK / 2);
    ui.frame();
    ui.fake().pose("older", Pose::Working);
    wait_for_work(&mut ui, "older");
    let app = ui.app.clone();
    assert!(
        ui.cx.update(|cx| app.read(cx).rests()),
        "it goes on resting"
    );
    assert_eq!(ui.fake().detailed_lists(), asked);
    ui.cx.advance_clock(TOOK / 2);
    ui.wait_until("the list read again", |_, _, app| !app.reads_sessions());
    let read = ui.fake().detailed_lists() - asked;

    read_slowly(&mut ui, &|_| ());
    ui.wait_until("the list read", |_, _, app| !app.reads_sessions());
    let asked = ui.fake().detailed_lists();
    ui.fake().finish("older");
    ui.wait_until("a rest", |_, _, app| app.rests());
    assert_eq!(ui.fake().detailed_lists(), asked, "after a read too");
    ui.fake().pose("newest", Pose::Approval("cargo test"));
    ui.wait_until("a read for who asks", |_, _, app| !app.reads_sessions());
    assert_eq!(ui.fake().detailed_lists(), asked + read);

    read_slowly(&mut ui, &|ui| {
        ui.fake().finish("oldest");
        wait_for_end(ui, "oldest");
    });
    ui.wait_until("another rest", |_, _, app| app.rests());
    come_back(&mut ui);
    ui.wait_until("a read for who came back", |_, _, app| {
        !app.reads_sessions()
    });
}

/// A session at work that rho leaves out of its lists, as one whose folder
/// is gone, doesn't have a slow list read back to back, nor do its further
/// turns. One begun while the list was read has it read again at once.
#[test]
fn a_session_no_list_has_leaves_a_slow_list_its_rest() {
    let mut ui = at_rest("never-listed");
    // In one page, so a session begun once it was asked for isn't on it.
    ui.fake().page_sessions_by(1000);
    ui.fake().set_prompted_by("oldest", PromptedBy::Agent);
    ui.fake().take_folder("oldest");
    come_back(&mut ui);
    ui.wait_until("a list without it", |window, _, app| {
        !app.reads_sessions() && !is_visible(window, "session-local-oldest")
    });
    ui.fake().pose("oldest", Pose::Working);
    let_work(&mut ui, "oldest");
    ui.wait_until("the list read for it", |_, _, app| !app.reads_sessions());

    read_slowly(&mut ui, &|ui| {
        ui.fake().finish("oldest");
        let_end(ui, "oldest");
        ui.fake().pose("oldest", Pose::Working);
        let_work(ui, "oldest");
    });
    ui.wait_until("a rest", |_, _, app| app.rests());

    read_slowly(&mut ui, &|ui| {
        ui.fake()
            .save_session("begun", Path::new("/w/plain"), "Begun");
        ui.fake().pose("begun", Pose::Working);
        let_work(ui, "begun");
    });
    // The clock stands still, so a rest would never end.
    ui.wait_until("the list read again", |_, _, app| !app.reads_sessions());
}

/// [`wait_for_work`], for a change that may wait [`GATHER`] behind another.
fn let_work(ui: &mut Harness, id: &str) {
    let (app, key) = (ui.app.clone(), SessionKey::local(id));
    advance_until(ui, GATHER, "the session's work", |ui| {
        ui.cx.update(|cx| app.read(cx).listed_busy(&key, cx))
    });
}

/// [`wait_for_end`], for a change that may wait [`GATHER`] behind another.
fn let_end(ui: &mut Harness, id: &str) {
    let (app, key) = (ui.app.clone(), SessionKey::local(id));
    advance_until(ui, GATHER, "the turn's end", |ui| {
        !ui.cx.update(|cx| app.read(cx).listed_busy(&key, cx))
    });
}

/// How long [`read_slowly`] has a list take.
const TOOK: Duration = Duration::from_secs(10);

/// Has the sessions read, which takes [`TOOK`], and does `during` before
/// the list lands.
fn read_slowly(ui: &mut Harness, during: &dyn Fn(&mut Harness)) {
    ui.fake().hold(Answers::SessionLists);
    come_back(ui);
    ui.wait_for_daemon("the list asked for", |fake| {
        fake.waiting(Answers::SessionLists) > 0
    });
    ui.cx.advance_clock(TOOK);
    during(ui);
    ui.fake().release(Answers::SessionLists);
}

/// Waits for the app to hear that session `id`'s turn is over.
fn wait_for_end(ui: &mut Harness, id: &str) {
    let key = SessionKey::local(id);
    ui.wait_until("the turn's end", |_, cx, app| !app.listed_busy(&key, cx));
}

/// Has the daemon answer a list, by when the app has the change it pushed
/// before.
fn round_trip(ui: &mut Harness) {
    come_back(ui);
    ui.wait_until("an answer", |_, _, app| !app.reads_sessions());
}

/// The first jobs have a refused list read again at once, though they name
/// no session at work: why it was refused goes without waiting for the
/// next timed read.
#[test]
fn the_first_jobs_have_a_refused_list_read_again() {
    let daemon = FakeDaemon::start(Script {
        // The read and its one quiet retry.
        failed_session_lists: 2,
        ..Script::default()
    });
    daemon.hold(Answers::JobLists);
    let mut ui = Harness::open_with(
        "refused-before-jobs",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    advance_until(&mut ui, JobFeed::POLL, "the sessions shown stale", |ui| {
        shows(ui, "sessions-error-local")
    });
    ui.fake().release(Answers::JobLists);
    ui.wait_until("the list read again", |window, _, _| {
        !is_visible(window, "sessions-error-local")
    });
}

/// A lead begun once the list was asked for, which that list lacks, shows
/// at once from its job. The first jobs have the list read again for it,
/// whether they come before that list lands or after, and it goes among the
/// leads.
#[test]
fn a_lead_begun_while_the_list_is_read_is_listed_next() {
    for lands_first in [Answers::JobLists, Answers::SessionLists] {
        // Its two sessions make one page, so one request the whole read: a
        // later page would have the lead.
        let daemon = FakeDaemon::start(Script::default());
        keep(&daemon, &["s1"]);
        daemon.hold(Answers::SessionLists);
        daemon.hold(Answers::JobLists);
        let mut ui = Harness::open_with(
            "begun-while-read",
            daemon.target(),
            Some(daemon),
            Machines::default(),
        );
        ui.wait_for_daemon("both lists asked for", |fake| {
            fake.waiting(Answers::SessionLists) == 1 && fake.waiting(Answers::JobLists) == 1
        });
        let fake = ui.fake();
        fake.save_lead("lead", Path::new("/w/lead"), "Ship the parser", &[]);
        fake.set_mark("lead", &NewSessionMark::Kept);
        fake.pose("lead", Pose::Working);

        ui.fake().release(lands_first);
        if lands_first == Answers::JobLists {
            wait_for_work(&mut ui, "lead");
            ui.shot("job-alone");
            assert!(shows(&mut ui, "session-local-lead"), "it waits for no list");
            ui.fake().release(Answers::SessionLists);
        } else {
            ui.wait_until("the list", |window, _, _| {
                is_visible(window, "session-local-s1")
            });
            ui.fake().release(Answers::JobLists);
        }
        ui.wait_until("the lead among the leads", |window, _, _| {
            is_visible(window, "leads-header") && is_visible(window, "session-local-lead")
        });
        ui.shot("listed");
    }
}

/// A rename, a pin and a delete made while the list is read leave the read
/// going. It lands without undoing them, and another read follows once the
/// daemon has them.
#[test]
fn a_list_under_way_outlasts_a_change_made_here() {
    let mut ui = at_rest("change-while-read");
    // Past the read's last request, the first page's again.
    let before = ui.fake().detailed_lists();
    come_back(&mut ui);
    ui.wait_until("one read", |_, _, app| !app.reads_sessions());
    let pages = ui.fake().detailed_lists() - before;
    ui.fake().retitle("newest", "Renamed elsewhere");
    ui.fake().hold(Answers::SessionLists);
    let asked = ui.fake().detailed_lists();
    come_back(&mut ui);
    for page in 1..=pages {
        ui.wait_for_daemon("a page asked for", |fake| {
            fake.detailed_lists() == asked + page
        });
        if page < pages {
            ui.fake().release(Answers::SessionLists);
            ui.fake().hold(Answers::SessionLists);
        }
    }

    ui.act(|window, cx| window.right_click("session-local-oldest", cx));
    click_label(&mut ui, "Delete…");
    ui.wait_until("the confirmation", |window, _, _| {
        window.try_find_by_label("Cancel").is_some()
    });
    ui.settle();
    ui.act(|window, cx| window.press("tab", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the delete", |window, _, _| {
        !is_visible(window, "session-local-oldest")
    });
    ui.fake().hold(Answers::SessionChanges);
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| {
        window.input("Renamed here", cx);
        window.press("enter", cx);
    });
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    click_label(&mut ui, "Pin");
    ui.wait_for_daemon("the changes asked for", |fake| {
        fake.waiting(Answers::SessionChanges) == 2
    });

    ui.fake().release(Answers::SessionLists);
    ui.wait_for_label("session-local-newest-title", "Renamed elsewhere");
    let stands = |ui: &mut Harness| {
        assert_eq!(
            ui.label("session-local-older-title").as_deref(),
            Some("Renamed here")
        );
        assert!(is_above(ui, "session-local-older", "session-local-newest"));
        assert!(!shows(ui, "session-local-oldest"), "deleted");
    };
    stands(&mut ui);
    ui.shot("landed");

    ui.fake().retitle("newest", "Listed after");
    ui.fake().release(Answers::SessionChanges);
    ui.wait_for_label("session-local-newest-title", "Listed after");
    stands(&mut ui);
}

/// Three saved sessions, newest first, none with work under way, and their
/// jobs listed once: no change of the jobs has the app read them again.
fn at_rest(name: &'static str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    for id in ["oldest", "older", "newest"] {
        daemon.save_session(id, Path::new("/w/plain"), id);
    }
    keep(&daemon, &["oldest", "older", "newest"]);
    daemon.page_sessions_by(2);
    let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), Machines::default());
    ui.wait_until("the saved sessions", |window, _, _| {
        is_visible(window, "session-local-newest") && is_visible(window, "session-local-oldest")
    });
    ui.wait_until("the first lists read", |_, _, app| !app.reads_sessions());
    ui
}

fn is_above(ui: &mut Harness, top: &'static str, below: &'static str) -> bool {
    ui.cx
        .update_window(ui.window, |_, window, _| {
            bounds(window, top)
                .zip(bounds(window, below))
                .is_some_and(|(top, below)| top.origin.y < below.origin.y)
        })
        .expect("window is open")
}

/// A window that can't be seen asks for nothing while no work changes, and
/// reads the list once it can. What another client renamed and pinned then
/// shows with nothing done here.
#[test]
fn a_change_made_elsewhere_shows_in_a_window_left_alone() {
    let mut ui = at_rest("changed-elsewhere");
    let app = ui.app.clone();
    let reads = |ui: &mut Harness| ui.cx.update(|cx| app.read(cx).reads_sessions());
    let see = |ui: &mut Harness, visibility| {
        ui.act(|_, cx| app.update(cx, |app, cx| app.set_visibility(visibility, cx)));
    };
    see(&mut ui, WindowVisibility::Hidden);
    ui.fake().retitle("older", "Renamed meanwhile");
    for _ in 0..5 {
        ui.cx.advance_clock(RELIST);
        assert!(!reads(&mut ui), "out of sight");
    }
    see(&mut ui, WindowVisibility::Visible);
    ui.wait_for_label("session-local-older-title", "Renamed meanwhile");

    ui.fake().retitle("oldest", "Renamed elsewhere");
    ui.fake().set_mark("oldest", &NewSessionMark::Pinned);
    advance_until(&mut ui, RELIST, "the rename and the pin", |ui| {
        ui.label("session-local-oldest-title").as_deref() == Some("Renamed elsewhere")
            && is_above(ui, "session-local-oldest", "session-local-newest")
    });
}

/// A window that can't be seen still reads the list as work changes: a
/// session another client began meanwhile notifies as its turn ends, which
/// it does only once listed.
#[test]
fn a_session_begun_while_out_of_sight_notifies() {
    let mut ui = at_rest("begun-out-of-sight");
    ui.blur();
    let app = ui.app.clone();
    ui.act(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_visibility(WindowVisibility::Hidden, cx);
        });
    });
    // Coming to the front to lose the focus has the list read too.
    ui.wait_until("no list being read", |_, _, app| !app.reads_sessions());
    ui.fake()
        .save_session("begun", Path::new("/w/plain"), "Begun elsewhere");
    ui.fake().pose("begun", Pose::Working);
    advance_until(&mut ui, JobFeed::POLL, "its turn", |ui| {
        ui.label("session-local-begun-status").as_deref() == Some("Working")
    });
    ui.fake().finish("begun");
    advance_until(&mut ui, JobFeed::POLL, "its notification", |ui| {
        let posted = ui.notifications.borrow();
        posted.iter().any(|told| told.tag == "session-local-begun")
    });
}

/// A mark being saved holds back every read of the list, which would show
/// the session without it: the row stays where the user put it.
#[test]
fn a_list_read_waits_for_the_mark_being_saved() {
    let mut ui = at_rest("mark-saving");
    ui.fake().hold(Answers::SessionChanges);
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    click_label(&mut ui, "Pin");
    ui.wait_for_daemon("the pin asked for", |fake| {
        fake.waiting(Answers::SessionChanges) == 1
    });

    // Each of these has the app read the list: work that starts, the
    // window coming to the front, and time.
    let asked = ui.fake().detailed_lists();
    ui.fake().pose("oldest", Pose::Working);
    advance_until(&mut ui, JobFeed::POLL, "the work", |ui| {
        ui.label("session-local-oldest-status").as_deref() == Some("Working")
    });
    let app = ui.app.clone();
    ui.act(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_visibility(WindowVisibility::Visible, cx);
        });
    });
    ui.cx.advance_clock(RELIST);
    ui.frame();
    assert_eq!(ui.fake().detailed_lists(), asked, "no list read meanwhile");
    assert!(is_above(
        &mut ui,
        "session-local-older",
        "session-local-newest"
    ));

    ui.fake().retitle("newest", "Listed after");
    ui.fake().release(Answers::SessionChanges);
    ui.wait_for_label("session-local-newest-title", "Listed after");
    assert!(is_above(
        &mut ui,
        "session-local-older",
        "session-local-newest"
    ));
}

/// A list read again while a new title is typed changes the rows around
/// it, and leaves the title being typed alone.
#[test]
fn a_rename_being_typed_outlasts_a_list_read_again() {
    let mut ui = at_rest("rename-typed");
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| window.input("Half of ", cx));
    ui.fake().retitle("older", "Another's title");
    ui.fake().retitle("oldest", "Renamed elsewhere");
    ui.fake().set_mark("oldest", &NewSessionMark::Pinned);
    advance_until(&mut ui, RELIST, "the list read again", |ui| {
        ui.label("session-local-oldest-title").as_deref() == Some("Renamed elsewhere")
    });
    ui.act(|window, cx| {
        window.input("a title", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the whole title saved", |fake| {
        fake.title("older").as_deref() == Some("Half of a title")
    });
}

/// A rename an open session heard while a list without it was being read,
/// and whose undoing nothing here followed, goes with the next list, though
/// that says what the last one did.
#[test]
fn a_rename_undone_unheard_goes_with_the_next_list() {
    let mut ui = at_rest("rename-undone");
    ui.click("session-local-oldest");
    ui.wait_for_daemon("the session open", |fake| fake.followers("oldest") == 1);
    // Else the hold may catch a read's last page, which no other follows.
    ui.wait_until("no list being read", |_, _, app| !app.reads_sessions());
    ui.fake().hold(Answers::SessionLists);
    advance_until(&mut ui, RELIST, "a list asked for", |ui| {
        ui.fake().waiting(Answers::SessionLists) > 0
    });
    // On to the second page, which has the session: the first is read twice.
    let asked = ui.fake().detailed_lists();
    ui.fake().release(Answers::SessionLists);
    ui.fake().hold(Answers::SessionLists);
    ui.wait_for_daemon("its page asked for", |fake| fake.detailed_lists() > asked);
    ui.fake().retitle("oldest", "Renamed elsewhere");
    ui.wait_for_label("session-local-oldest-title", "Renamed elsewhere");
    ui.fake().release(Answers::SessionLists);
    ui.wait_until("that list read", |_, _, app| !app.reads_sessions());

    ui.click("new-session");
    ui.wait_for_daemon("it let go", |fake| fake.followers("oldest") == 0);
    ui.fake().retitle("oldest", "oldest");
    advance_until(&mut ui, RELIST, "the title it had", |ui| {
        ui.label("session-local-oldest-title").as_deref() == Some("oldest")
    });
}

/// A row's menu stays where it opened as a list read again moves the row
/// from under it, and still acts on that row's session.
#[test]
fn a_rows_menu_stays_as_its_row_moves() {
    let mut ui = at_rest("menu-stays");
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    let place = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let item = window.try_find_by_label("Rename…")?;
                Some(item.bounds())
            })
            .expect("window is open")
    };
    let opened = place(&mut ui).expect("the menu");
    let row = ui.bounds_of("session-local-older");
    ui.fake().set_mark("oldest", &NewSessionMark::Pinned);
    advance_until(&mut ui, RELIST, "another row above", |ui| {
        is_above(ui, "session-local-oldest", "session-local-older")
    });
    assert_ne!(ui.bounds_of("session-local-older"), row, "it moved");
    ui.shot("moved");
    assert_eq!(place(&mut ui), Some(opened), "the menu didn't");

    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| {
        window.input("The one asked for", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("its title saved", |fake| {
        fake.title("older").as_deref() == Some("The one asked for")
    });
}

/// A row's menu closes once its session leaves the list, or the sidebar
/// collapses, and the keyboard is back where it was.
#[test]
fn a_rows_menu_closes_as_its_session_leaves() {
    let mut ui = at_rest("menu-closes");
    ui.click("session-local-newest");
    ui.wait_for_session("the session", |session| session.id().as_str() == "newest");
    ui.act(|window, cx| window.right_click("session-local-older", cx));
    ui.act(|window, _| assert!(!menu_labels(window).is_empty(), "the menu"));
    ui.fake().set_mark("older", &NewSessionMark::Done);
    advance_until(&mut ui, RELIST, "the session settled", |ui| {
        !shows(ui, "session-local-older")
    });
    ui.frame();
    ui.act(|window, cx| {
        assert!(menu_labels(window).is_empty(), "no menu");
        window.input("typed", cx);
    });

    ui.act(|window, cx| window.right_click("session-local-oldest", cx));
    ui.act(|window, _| assert!(!menu_labels(window).is_empty(), "the menu"));
    ui.act(|window, cx| window.press("secondary-b", cx));
    ui.settle();
    ui.act(|window, cx| {
        assert!(menu_labels(window).is_empty(), "no menu over the rail");
        window.input(" on", cx);
    });
    assert_eq!(ui.composer_text(), "typed on");
}
