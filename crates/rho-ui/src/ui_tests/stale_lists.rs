//! A daemon that refuses to list its sessions or their jobs, its
//! connection up: the sidebar says each list is stale until it answers. And
//! one slow to list them while its jobs change. And lists another client
//! changed.

use std::{path::Path, rc::Rc, time::Duration};

use gpui_kit::{
    point, px, size,
    test::{TestQueryExt as _, TestWindowExt as _},
    MouseButton, WindowVisibility,
};

use rho_ui_core::{
    fake_daemon::{Answers, FakeDaemon, Pose, Script, Started, StreamPart},
    DaemonId, DaemonIdentity, JobFeed, NewSessionMark, PromptedBy, SessionId, REREAD,
};

use super::{
    advance_until, bounds, click_label, delete_elsewhere, is_visible, keep, label_of, link_menu,
    menu_labels, page_update, restore, says, Harness, Machines,
};
use crate::{
    app::RELIST,
    machines::{MachineId, SessionKey},
    store::StateDb,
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
    let daemon = FakeDaemon::start(script);
    // s1 waits on its worker, so its background work is read.
    daemon.start_session("s1", "w1", "Worker", Started::Working);
    let mut ui = Harness::start_on("stale-lists", daemon, &["s1", "old"]);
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
/// page. Until then a worker its lead's orchestrator started never stands on
/// its own, though both are at rest and it asks for an approval. A change
/// the read came too late for shows once it is read again, a pause later.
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
        is_visible(window, "new")
    });

    // Each round a worker's turn starts or ends, then one page is answered.
    // Only the list has the session "plain".
    let listed = |ui: &mut Harness| ui.label("session-local-plain").is_some();
    let mut title = String::new();
    let turns = workers.iter().flat_map(|id| [(id, true), (id, false)]);
    for (worker, starts) in turns {
        advance_until(&mut ui, JobFeed::POLL, "a page asked", |ui| {
            ui.fake().waiting(Answers::SessionLists) > 0
        });
        title = format!("Plain, {worker} working: {starts}");
        ui.fake().retitle("plain", &title);
        ui.fake().say_sessions_changed();
        if starts && worker == "w1" {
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
        for id in [worker.as_str(), "orch"] {
            let row = format!("session-local-{id}");
            assert_eq!(ui.label(row), None, "{id} is under its lead");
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
    ui.fake().release(Answers::SessionLists);
    ui.wait_until("that list read", |_, _, app| !app.reads_sessions());
    ui.cx.advance_clock(REREAD);
    ui.wait_until("the last title", |window, _, _| {
        label_of(window, "session-local-plain-title").as_deref() == Some(&title)
    });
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
pub(super) fn let_a_page_go(ui: &mut Harness, daemon: &FakeDaemon) {
    let asked = daemon.detailed_lists();
    daemon.release(Answers::SessionLists);
    daemon.hold(Answers::SessionLists);
    ui.wait_until("the next page asked for", |_, _, _| {
        daemon.detailed_lists() > asked
    });
}

/// Each page of a connection's first list shows while the rest is read,
/// with a lead among the leads, and the session last on screen, which the
/// first lacks, still reopens with the whole list. A later read shows
/// nothing before all of it is there.
#[test]
fn each_page_of_the_first_list_shows_before_the_rest() {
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
    let_a_page_go(&mut ui, &remote);
    ui.wait_until("the second page", |window, _, _| {
        is_visible(window, "session-box-old") && is_visible(window, "session-box-lead")
    });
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

/// A refused list is read again a pause later, though no session is at work:
/// why it was refused goes without waiting for the next timed read.
#[test]
fn a_refused_list_is_read_again_soon() {
    let daemon = FakeDaemon::start(Script {
        // The read and its one quiet retry.
        failed_session_lists: 2,
        ..Script::default()
    });
    let mut ui = Harness::open_with(
        "refused-read-again",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    advance_until(&mut ui, JobFeed::POLL, "the sessions shown stale", |ui| {
        shows(ui, "sessions-error-local")
    });
    ui.cx.advance_clock(REREAD);
    ui.wait_until("the list read again", |window, _, _| {
        !is_visible(window, "sessions-error-local")
    });
}

/// A lead begun once the list was asked for, which that list lacks, shows
/// at once among the leads, by its job. The first jobs have the list read
/// again for it, whether they come before that list lands or after.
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
            let placed = ["leads-header", "session-local-lead"].map(|id| shows(&mut ui, id));
            assert_eq!(placed, [true; 2], "it waits for no list");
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

/// The first list has the repositories of its first page's folders read as
/// that lands, and those of all its other pages together, once it is whole.
#[test]
fn a_list_of_many_pages_has_repositories_read_twice() {
    let daemon = FakeDaemon::start(Script::default());
    let names = ["one", "two", "three", "four", "five", "six"];
    for name in names {
        daemon.save_session(name, Path::new(&format!("/w/{name}")), name);
    }
    keep(&daemon, &names);
    daemon.page_sessions_by(1);
    daemon.hold(Answers::SessionLists);
    let machines = Machines::default();
    let mut ui = Harness::open_with("repo-reads", daemon.target(), None, machines);
    ui.wait_until("the list asked for", |_, _, _| {
        daemon.waiting(Answers::SessionLists) == 1
    });
    let reads = || -> Vec<Vec<String>> {
        let of_list = |folders: &Vec<String>| folders.iter().any(|it| it.starts_with("/w/"));
        let mut reads = daemon.repo_reads();
        reads.retain(of_list);
        reads
    };
    for name in names.iter().rev() {
        let_a_page_go(&mut ui, &daemon);
        let row = format!("session-local-{name}");
        ui.wait_until("its row", |window, _, _| is_visible(window, row.clone()));
    }
    ui.wait_until("the first page's folder", |_, _, _| !reads().is_empty());
    assert_eq!(reads(), [["/w/six"]], "while the list is read");
    daemon.release(Answers::SessionLists);
    ui.wait_until("the whole list", |_, _, app| !app.reads_sessions());
    ui.wait_until("the other folders", |_, _, _| reads().len() > 1);
    // The last two are of the sessions every fake daemon has.
    let rest = ["five", "four", "three", "two", "one", "a", "b"];
    assert_eq!(reads()[1..], [rest.map(|it| format!("/w/{it}"))]);
}

/// A session whose turn ended unseen stands above newer ones as its page lands,
/// so that it doesn't jump there once the jobs, which come later, say so too.
/// It stays as the next page fails and the first is read again, and no page
/// takes back what the first said of sessions started elsewhere.
#[test]
fn a_done_session_is_in_its_place_before_the_jobs() {
    let daemon = FakeDaemon::start(Script::default());
    for id in ["old", "mid", "done", "new", "newer"] {
        daemon.save_session(id, Path::new("/w/plain"), id);
        if id == "done" {
            daemon.pose(id, Pose::Working);
            daemon.finish(id);
        }
    }
    keep(&daemon, &["old", "mid", "done", "new", "newer"]);
    let far = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a UUID");
    let far = DaemonIdentity::new(far, "far");
    daemon.hear_of(&far, ("worker", "newer"), "Worker", 1, None);
    daemon.page_sessions_by(2);
    daemon.hold(Answers::JobLists);
    daemon.hold(Answers::SessionLists);
    let machines = Machines::default();
    let mut ui = Harness::open_with("done-first", daemon.target(), None, machines);
    ui.wait_until("the list asked for", |_, _, _| {
        daemon.waiting(Answers::SessionLists) == 1
    });
    let stands = |ui: &mut Harness| {
        assert!(is_above(ui, "session-local-done", "session-local-newer"));
        let app = ui.app.clone();
        let listed = ui.cx.update(|cx| app.read(cx).listed_sessions(cx));
        assert!(listed.iter().any(|(id, _)| id.id.as_str() == "worker"));
    };
    let_a_page_go(&mut ui, &daemon);
    daemon.fail_session_lists(1);
    let_a_page_go(&mut ui, &daemon);
    ui.wait_until("its page", |window, _, _| {
        is_visible(window, "session-local-done")
    });
    stands(&mut ui);
    ui.shot("before-the-jobs");

    advance_until(&mut ui, JobFeed::POLL, "the first page asked again", |_| {
        daemon.waiting(Answers::SessionLists) == 1
    });
    let_a_page_go(&mut ui, &daemon);
    ui.settle();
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

/// [`at_rest`] in a window that can't be seen, so that time alone has
/// nothing read, with the whole list on one page.
fn at_rest_unseen(name: &'static str) -> Harness {
    let mut ui = at_rest(name);
    ui.fake().page_sessions_by(1_000);
    let app = ui.app.clone();
    ui.act(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_visibility(WindowVisibility::Hidden, cx);
        });
    });
    ui
}

/// Has the daemon say that its sessions changed, soon after a read, and
/// waits for the app to hear it.
fn say_sessions_changed(ui: &mut Harness) {
    let app = ui.app.clone();
    let waits = ui.cx.update(|cx| app.read(cx).rereads_sessions());
    assert!(!waits, "the last word was read");
    ui.fake().say_sessions_changed();
    ui.wait_until("the daemon's word", |_, _, app| app.rereads_sessions());
}

/// Lets twice as long pass as a read that waits may take to begin, and
/// checks that none does.
fn reads_no_more(ui: &mut Harness, reads: usize) {
    for _ in 0..2 {
        ui.cx.advance_clock(REREAD);
        ui.frame();
        let reading = ui.app.clone();
        assert!(!ui.cx.update(|cx| reading.read(cx).reads_sessions()));
    }
    assert_eq!(ui.fake().detailed_lists(), reads);
}

/// A name given elsewhere to a session at rest shows once the daemon says
/// its sessions changed. However often it says so soon after a
/// read, one more follows, and a read that begins anyway is that one.
#[test]
fn sessions_the_daemon_says_changed_are_read_once() {
    let mut ui = at_rest_unseen("said-changed");
    let reads = ui.fake().detailed_lists();
    ui.fake().retitle("older", "Renamed elsewhere");
    say_sessions_changed(&mut ui);
    let app = ui.app.clone();
    ui.act(|_, cx| {
        app.update(cx, |app, cx| {
            for _ in 0..3 {
                app.sessions_changed(&MachineId::local(), cx);
            }
        });
    });
    assert_eq!(ui.fake().detailed_lists(), reads, "just read");
    ui.cx.advance_clock(REREAD);
    ui.wait_for_label("session-local-older-title", "Renamed elsewhere");
    reads_no_more(&mut ui, reads + 1);

    come_back(&mut ui);
    ui.wait_until("the list read", |_, _, app| !app.reads_sessions());
    say_sessions_changed(&mut ui);
    come_back(&mut ui);
    ui.wait_until("the list read again", |_, _, app| !app.reads_sessions());
    reads_no_more(&mut ui, reads + 3);
}

/// A change the daemon tells of while the list is read, too late for that
/// list, shows with one more read after it.
#[test]
fn sessions_said_to_change_during_a_read_are_read_after_it() {
    let mut ui = at_rest_unseen("said-changed-late");
    let reads = ui.fake().detailed_lists();
    ui.cx.advance_clock(REREAD);
    ui.fake().hold(Answers::SessionLists);
    ui.fake().say_sessions_changed();
    ui.wait_for_daemon("the list asked for at once", |fake| {
        fake.waiting(Answers::SessionLists) == 1
    });
    ui.fake().retitle("older", "Renamed late");
    say_sessions_changed(&mut ui);
    ui.cx.advance_clock(REREAD);
    ui.frame();
    assert_eq!(ui.fake().detailed_lists(), reads + 1, "one at a time");
    ui.fake().release(Answers::SessionLists);
    ui.wait_for_label("session-local-older-title", "Renamed late");
    reads_no_more(&mut ui, reads + 2);
}

/// Work of sessions the list has reads it no more, and what a turn names
/// its session shows from the job alone. One at work that the list lacks has
/// it read at once as it begins and as its turn ends, and once more a pause
/// after each: lists that go on lacking it, as a fork left waiting, have
/// none follow. It keeps its row until a list asked for since its turn's end lacks it.
#[test]
fn work_has_the_list_read_only_for_what_it_lacks() {
    let mut ui = at_rest_unseen("work-reads");
    let turn = |ui: &mut Harness, name: &str| {
        ui.fake().pose("older", Pose::Working);
        wait_for_work(ui, "older");
        ui.fake().retitle("older", name);
        ui.wait_until("the name the turn gave it", |window, _, _| {
            label_of(window, "session-local-older-title").as_deref() == Some(name)
        });
        ui.fake().finish("older");
        ui.wait_until("its turn's end", |window, _, _| {
            says(window, "session-local-older", "Done")
        });
    };
    let mut reads = ui.fake().detailed_lists();
    turn(&mut ui, "Named by its turn");
    assert_eq!(ui.fake().detailed_lists(), reads, "the list has it");

    ui.fake()
        .save_unlisted_at_work("gone", Path::new("/w/gone"), "Its folder is gone");
    wait_for_work(&mut ui, "gone");
    let mut one_read = |ui: &mut Harness, after: Duration| {
        ui.cx.advance_clock(after);
        reads += 1;
        ui.wait_for_daemon("the list asked for", |fake| fake.detailed_lists() == reads);
        ui.wait_until("it read", |_, _, app| !app.reads_sessions());
        reads
    };
    one_read(&mut ui, Duration::ZERO);
    let twice = one_read(&mut ui, REREAD);
    turn(&mut ui, "Named again");
    reads_no_more(&mut ui, twice);
    ui.fake().say_sessions_changed();
    let told = one_read(&mut ui, Duration::ZERO);
    reads_no_more(&mut ui, told);

    ui.fake().finish("gone");
    let key = SessionKey::local("gone");
    ui.wait_until("its end", |_, cx, app| !app.listed_busy(&key, cx));
    one_read(&mut ui, Duration::ZERO);
    assert!(shows(&mut ui, "session-local-gone"));
    let last = one_read(&mut ui, REREAD);
    assert!(!shows(&mut ui, "session-local-gone"));
    reads_no_more(&mut ui, last);
}

/// A fork, which no list has, leaves soon after its turn's end also when it
/// was opened, and its view saw that end first: the timed read, which a
/// window that can't be seen has none of, isn't what drops its row.
#[test]
fn an_opened_fork_goes_soon_after_its_end() {
    let mut ui = at_rest_unseen("opened-fork");
    let reads = ui.fake().detailed_lists();
    ui.fake()
        .save_fork_at_work("fork", "older", Path::new("/w/plain"), "A fork");
    wait_for_work(&mut ui, "fork");
    for lists in 1..=2 {
        ui.wait_for_daemon("a list without it", |fake| {
            fake.detailed_lists() == reads + lists
        });
        ui.wait_until("it read", |_, _, app| !app.reads_sessions());
        ui.cx.advance_clock(REREAD);
    }

    let opened = |ui: &mut Harness, id: &'static str, row: &'static str| {
        ui.click(row);
        ui.wait_until("the session opened", |_, cx, app| {
            let open = app.active_session();
            open.is_some_and(|view| view.read(cx).key() == SessionKey::local(id))
        });
    };
    opened(&mut ui, "fork", "session-local-fork");
    ui.wait_for_daemon("it followed", |fake| fake.followers("fork") == 1);
    opened(&mut ui, "oldest", "session-local-oldest");
    ui.fake().finish("fork");
    advance_until(&mut ui, REREAD, "its row gone", |ui| {
        !shows(ui, "session-local-fork")
    });
    let reads = ui.fake().detailed_lists();
    reads_no_more(&mut ui, reads);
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

/// A session begun elsewhere, saved only after the last list, says Done, and
/// notifies, without waiting for the pause between two reads: as its turn
/// ends right after a read, and during one that is too old to have it.
#[test]
fn a_session_saved_late_notifies_at_its_turns_end() {
    let mut ui = at_rest_unseen("saved-late");
    ui.blur();
    for (id, row, held) in [
        ("late", "session-local-late", false),
        ("later", "session-local-later", true),
    ] {
        ui.wait_until("no list being read", |_, _, app| !app.reads_sessions());
        if held {
            ui.fake().hold(Answers::SessionLists);
        }
        ui.fake()
            .save_unlisted_at_work(id, Path::new("/w/late"), "Saved late");
        wait_for_work(&mut ui, id);
        if held {
            ui.wait_for_daemon("the list asked for as it began", |fake| {
                fake.waiting(Answers::SessionLists) == 1
            });
        } else {
            ui.wait_until("a list without it", |_, _, app| !app.reads_sessions());
        }
        ui.fake().return_folder(id);
        ui.fake().finish(id);
        let key = SessionKey::local(id);
        ui.wait_until("its end", |_, cx, app| !app.listed_busy(&key, cx));
        ui.fake().release(Answers::SessionLists);
        // The clock stands still, so no pause ends.
        ui.wait_until("Done", |window, _, _| says(window, row, "Done"));
        // Within which the sessions that want the user share one.
        let together = JobFeed::POLL * 2;
        assert!(together < REREAD);
        ui.cx.advance_clock(together);
        let posted = Rc::clone(&ui.notifications);
        ui.wait_until("its notification", |_, _, _| {
            posted.borrow().iter().any(|told| told.tag == row)
        });
    }
}

/// A link clicked during a read that is too old to have its session opens it
/// with the list right after, though the daemon's word alone, said during the
/// same read, waits for the pause.
#[test]
fn a_link_clicked_during_a_read_opens_with_the_next_list() {
    let mut ui = at_rest_unseen("link-during-read");
    let reads = ui.fake().detailed_lists();
    ui.fake().take_folder("linked");
    ui.fake()
        .save_session("linked", Path::new("/w/linked"), "Linked");
    ui.wait_for_daemon("the list read as it began", |fake| {
        fake.detailed_lists() > reads
    });
    ui.wait_until("a list without it", |_, _, app| !app.reads_sessions());

    ui.cx.advance_clock(REREAD);
    ui.fake().hold(Answers::SessionLists);
    ui.fake().say_sessions_changed();
    ui.wait_for_daemon("the list asked for", |fake| {
        fake.waiting(Answers::SessionLists) == 1
    });
    ui.fake().return_folder("linked");
    say_sessions_changed(&mut ui);
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let link = SessionKey::local("linked");
        app.update(cx, |app, cx| app.open_link(Some(link), cx));
    });
    ui.fake().release(Answers::SessionLists);
    // The clock stands still, so no pause ends.
    ui.wait_until("the linked session", |_, cx, app| {
        let open = app.active_session();
        open.is_some_and(|view| view.read(cx).key() == SessionKey::local("linked"))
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

    // Each of these has the app read the list: a word of its daemon's, the
    // window coming to the front, and time.
    let asked = ui.fake().detailed_lists();
    ui.fake().say_sessions_changed();
    ui.wait_until("the word", |_, _, app| app.rereads_sessions());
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

/// A link to a session the list lacks waits while no read is under way but
/// one is to come: after the list was refused, and while a mark is saved. An
/// address without a session drops it.
#[test]
fn a_link_waits_for_the_list_to_come() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("first", Path::new("/w/plain"), "first");
    keep(&daemon, &["first"]);
    let (tab, _browser) = page_update::browser_tab_at(StateDb::in_memory(), None);
    let machines = Machines {
        tab: Some(tab),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("link-waits", daemon.target(), Some(daemon), machines);
    ui.wait_until("the saved session", |window, _, app| {
        is_visible(window, "session-local-first") && !app.reads_sessions()
    });
    let app = ui.app.clone();
    let follow = |ui: &mut Harness, id: Option<&str>| {
        let link = id.map(SessionKey::local);
        ui.act(|_, cx| app.update(cx, |app, cx| app.open_link(link, cx)));
    };
    let shown = |ui: &mut Harness| {
        let view = ui.cx.update(|cx| app.read(cx).active_session());
        view.map(|view| ui.cx.update(|cx| view.read(cx).key()))
    };

    ui.fake().fail_session_lists(usize::MAX);
    ui.fake()
        .save_session("refused", Path::new("/w/plain"), "refused");
    follow(&mut ui, Some("refused"));
    advance_until(&mut ui, JobFeed::POLL, "the list refused twice", |ui| {
        shows(ui, "sessions-error-local")
    });
    assert_eq!(link_menu::notices(&mut ui), 0);
    ui.fake().fail_session_lists(0);
    let refused = Some(SessionKey::local("refused"));
    advance_until(&mut ui, RELIST, "its session", |ui| shown(ui) == refused);

    ui.wait_until("no list being read", |_, _, app| !app.reads_sessions());
    ui.fake().hold(Answers::SessionChanges);
    ui.act(|window, cx| window.right_click("session-local-first", cx));
    click_label(&mut ui, "Pin");
    ui.wait_for_daemon("the pin asked for", |fake| {
        fake.waiting(Answers::SessionChanges) == 1
    });
    ui.fake()
        .save_session("begun", Path::new("/w/plain"), "begun");
    follow(&mut ui, Some("begun"));
    assert_eq!(link_menu::notices(&mut ui), 0);
    ui.fake().release(Answers::SessionChanges);
    let begun = Some(SessionKey::local("begun"));
    advance_until(&mut ui, JobFeed::POLL, "its session", |ui| {
        shown(ui) == begun
    });

    ui.wait_until("no list being read", |_, _, app| !app.reads_sessions());
    ui.fake().hold(Answers::SessionLists);
    ui.fake()
        .save_session("dropped", Path::new("/w/plain"), "dropped");
    follow(&mut ui, Some("dropped"));
    follow(&mut ui, None);
    ui.fake().release(Answers::SessionLists);
    ui.wait_until("its row", |window, _, app| {
        is_visible(window, "session-local-dropped") && !app.reads_sessions()
    });
    assert_eq!(shown(&mut ui), begun);
}

/// An address's link that waits for the list takes nobody away from what they
/// went on with: not from the session on screen, which the address names again,
/// nor from the sidebar's filter in a page with nothing else open. A key there
/// that goes nowhere leaves it, as does a look at a phone's sidebar.
#[test]
fn a_waiting_link_yields_to_someone_who_goes_on() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Goes {
        InSession,
        InFilter,
        InSidebar,
        Nowhere,
    }
    for goes in [
        Goes::InSession,
        Goes::InFilter,
        Goes::InSidebar,
        Goes::Nowhere,
    ] {
        let daemon = FakeDaemon::start(Script::default());
        daemon.save_session("first", Path::new("/w/plain"), "first");
        keep(&daemon, &["first"]);
        let linked = || Some(SessionKey::local("linked"));
        let asked = linked().filter(|_| goes != Goes::InSession);
        let loads = asked.is_some();
        let (tab, browser) = page_update::browser_tab_at(StateDb::in_memory(), asked);
        let machines = Machines {
            tab: Some(tab),
            window: (goes == Goes::InSidebar).then(|| size(px(390.), px(844.))),
            ..Machines::default()
        };
        if loads {
            // Before the page asks: the list is as it was then.
            daemon.save_session("linked", Path::new("/w/plain"), "linked");
            daemon.hold(Answers::SessionLists);
        }
        let mut ui = Harness::open_with("link-yields", daemon.target(), Some(daemon), machines);
        if !loads {
            ui.wait_until("the saved session", |window, _, app| {
                is_visible(window, "session-local-first") && !app.reads_sessions()
            });
            ui.click("session-local-first");
            ui.wait_for_session("its messages", |session| !session.is_replaying());
            ui.fake().hold(Answers::SessionLists);
            ui.fake()
                .save_session("linked", Path::new("/w/plain"), "linked");
        }
        let app = ui.app.clone();
        if !loads {
            browser.address.replace(linked());
            ui.act(|_, cx| app.update(cx, |app, cx| app.open_link(linked(), cx)));
        }
        ui.wait_for_daemon("the list asked for", |fake| {
            fake.waiting(Answers::SessionLists) != 0
        });
        match goes {
            Goes::InSession => {
                ui.type_in("One more ");
                ui.act(|window, cx| window.press("t", cx));
            }
            Goes::InFilter => {
                // The field ends where the button beside it begins.
                let button = ui.bounds_of("sidebar-filter");
                let field = point(button.left() - px(60.), button.center().y);
                link_menu::press(&mut ui, field, MouseButton::Left);
                ui.act(|window, cx| {
                    let search = app.read(cx).sidebar_search(cx);
                    assert!(search.is_focused(window), "the press is in the search");
                });
            }
            Goes::InSidebar => {
                ui.click("toggle-sidebar");
                ui.click("beside-side");
            }
            Goes::Nowhere => ui.act(|window, cx| window.press("t", cx)),
        }
        ui.fake().release(Answers::SessionLists);
        ui.wait_until("the list", |_, _, app| !app.reads_sessions());
        ui.settle();
        let shown = ui.cx.update(|cx| {
            let view = app.read(cx).active_session();
            view.map(|view| view.read(cx).key())
        });
        let first = || Some(SessionKey::local("first"));
        let (opens, named) = match goes {
            Goes::InSession => (first(), first()),
            Goes::InFilter => (None, linked()),
            Goes::InSidebar | Goes::Nowhere => (linked(), linked()),
        };
        assert_eq!(shown, opens, "{goes:?}");
        assert_eq!(*browser.address.borrow(), named, "{goes:?}");
        if goes == Goes::InSession {
            assert_eq!(ui.composer_text(), "One more t");
        }
    }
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

    ui.choose_new("Session");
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

/// What another client changes while a connection's first list is read shows
/// right after that list, which may have been long under way. That takes one
/// more read: a change during it has the daemon rest first, as any later one.
#[test]
fn a_change_made_during_the_first_list_shows_right_after_it() {
    let daemon = FakeDaemon::start(Script::default());
    for id in ["renamed", "deleted"] {
        daemon.save_session(id, Path::new("/w/plain"), id);
    }
    keep(&daemon, &["renamed", "deleted"]);
    daemon.hold(Answers::SessionLists);
    let mut ui = Harness::open_with(
        "changed-during-first",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    ui.wait_for_daemon("the first list asked for", |fake| {
        fake.waiting(Answers::SessionLists) == 1
    });
    ui.wait_until("the jobs followed", |_, _, app| app.jobs_heard());
    ui.fake().retitle("renamed", "Renamed elsewhere");
    delete_elsewhere(&mut ui, "deleted");
    say_sessions_changed(&mut ui);
    ui.fake().release(Answers::SessionLists);
    ui.fake().hold(Answers::SessionLists);
    // The clock stands still, so no rest ends.
    ui.wait_for_daemon("the list asked for again", |fake| {
        fake.detailed_lists() == 2
    });
    say_sessions_changed(&mut ui);
    ui.fake().release(Answers::SessionLists);
    ui.wait_until("both changes", |window, _, app| {
        label_of(window, "session-local-renamed-title").as_deref() == Some("Renamed elsewhere")
            && !is_visible(window, "session-local-deleted")
            && !app.reads_sessions()
    });
    assert_eq!(ui.fake().detailed_lists(), 2, "the next one rests first");
}

/// A window in the background whose jobs come before its list tells nothing
/// of the leads that finished before it connected, though their sessions
/// still work and only the list has them say Done. It tells of each that
/// asks, fails or finishes from then on, before the list and after.
#[test]
fn only_what_ended_before_the_first_jobs_does_not_notify() {
    let daemon = FakeDaemon::start(Script::default());
    for lead in ["before", "asks", "failed", "done", "later"] {
        daemon.save_lead(lead, Path::new("/w/plain"), lead, &[]);
        daemon.set_prompted_by(lead, PromptedBy::Person);
        daemon.pose(lead, Pose::Working);
        daemon.start_session(lead, &format!("{lead}-worker"), "At work", Started::Working);
    }
    daemon.finish("before");
    daemon.hold(Answers::SessionLists);
    let mut ui = Harness::open_with(
        "ended-before",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    ui.blur();
    ui.wait_until("the jobs followed", |_, _, app| app.jobs_heard());
    ui.fake().pose("asks", Pose::Question("Ship it?"));
    ui.fake()
        .stream(&SessionId::from("failed"), StreamPart::Failed);
    ui.fake().finish("done");
    let ended = |ui: &mut Harness, id: &str| {
        let key = SessionKey::local(id);
        ui.wait_until("its end", |_, cx, app| !app.listed_busy(&key, cx));
    };
    ended(&mut ui, "failed");
    ended(&mut ui, "done");
    ui.fake().release(Answers::SessionLists);
    ui.wait_until("the list", |window, _, app| {
        says(window, "session-local-before", "Done") && !app.reads_sessions()
    });
    ui.fake().finish("later");
    ended(&mut ui, "later");
    advance_until(&mut ui, JobFeed::POLL, "a notification", |ui| {
        !ui.notifications.borrow().is_empty()
    });
    let posted = ui.notifications.borrow();
    let told: Vec<_> = posted.iter().map(|told| told.body.as_ref()).collect();
    assert_eq!(told, ["asks, failed, done, later"]);
}
