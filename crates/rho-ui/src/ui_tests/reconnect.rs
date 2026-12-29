//! A remote machine's ssh link that stalls or drops, as on a plane's wifi.
//! Unix only: the fake sshd runs the machine's `rho`, a shell script.

#![cfg(unix)]

use std::collections::BTreeSet;

use super::live_line::{is_seen, long, wheel};
use super::*;
use crate::machines::{MachineId, MachineStatus, RemoteMachine};
use rho_ui_core::{
    fake_daemon::{Answers, Pose, StreamPart},
    fake_sshd::FakeSshd,
    REDIAL_WAIT,
};

/// An open session on a remote machine carries on across its ssh link
/// stalling and then dropping, with no Retry. A stalled link gets a fresh
/// connection beside it; a dropped one is dialed again for as long as the
/// network fails, and at once when the user asks. Each time the session follows again from where its
/// events left off rather than replaying whole. A message sent while the
/// link is down waits, and runs once when it is back.
#[test]
fn a_remote_session_carries_on_across_a_stalled_and_a_dropped_link() {
    let (_dir, remote, sshd, mut ui) = open_old_on_box("reconnect", Script::default());
    let there = MachineId::remote("box");
    let entries = ui.session().entries().len();
    let waiting = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| is_visible(window, "link-notice"))
            .expect("the window is open")
    };

    // Nothing comes over the link: a fresh one takes over.
    sshd.stall();
    ui.wait_until("following again over a fresh link", |_, _, _| {
        remote.attaches("old") == 2
    });
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    assert!(!waiting(&mut ui), "it follows the session again");
    assert_eq!(remote.tails("old"), 1, "it resumed rather than replayed");
    assert_eq!(sshd.sign_ins(), 2, "one fresh link");

    // The link drops while the host can't be reached: a message sent
    // meanwhile waits.
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link gone", |_, cx, app| {
        app.machine_status(&there, cx) == Some(MachineStatus::Connecting)
    });
    ui.send("still there?");
    // A few tries the network fails, on the test's clock, then up to 1m 20s.
    for _ in 0..3 {
        ui.cx.advance_clock(REDIAL_WAIT);
        ui.frame();
    }
    ui.cx
        .advance_clock(Duration::from_secs(80).saturating_sub(3 * REDIAL_WAIT));
    ui.frame();
    assert_eq!(
        ui.label("machine-connecting-box").as_deref(),
        Some("Reconnecting to box · offline 1m 20s")
    );
    let card = ui.label("link-notice").unwrap_or_default();
    assert!(card.starts_with("Reconnecting to box:"), "{card}");
    assert!(card.contains("1m 20s"), "{card}");
    ui.shot("dropped");
    assert_eq!(remote.prompts("old"), 0, "nothing reached the daemon");
    // Reconnect tries without waiting for the next try's time, and a press
    // that fails leaves the tries going on.
    let tries = sshd.turned_away();
    ui.click("link-reconnect");
    ui.wait_until("a try at once", |_, _, _| sshd.turned_away() > tries);
    let tries = sshd.turned_away();
    ui.click("retry-box");
    ui.wait_until("one from the sidebar", |_, _, _| sshd.turned_away() > tries);
    sshd.reachable();
    ui.poll(
        WAIT,
        "following again once the host is back",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            remote.prompts("old") == 1
        },
        Harness::labels_seen,
    );
    ui.wait_for_session("the message's turn", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::User(user) if user.text() == "still there?"))
    });
    assert_eq!(remote.attaches("old"), 3);
    assert_eq!(remote.tails("old"), 2, "it resumed rather than replayed");
    assert_eq!(remote.prompts("old"), 1, "the message ran once");
    assert_eq!(ui.label("machine-connecting-box"), None);
    let sent = ui
        .session()
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::User(user) if user.text() == "still there?"))
        .count();
    assert_eq!(sent, 1);
    assert!(ui.session().entries().len() > entries);
    assert!(matches!(
        ui.cx
            .update(|cx| ui.app.read(cx).machine_status(&there, cx)),
        Some(MachineStatus::Ready { .. })
    ));
}

/// A link that drops for a moment changes nothing on screen, in the session
/// or the sidebar, while it is down or as it comes back. One that is down
/// for longer is said to be, until it is back.
#[test]
fn a_moments_drop_changes_nothing_on_screen() {
    let remote = FakeDaemon::start(Script::default());
    let old = SessionId::from("old");
    remote.open_pull_request(&old, &serve_pictures());
    let (_dir, remote, sshd, mut ui) = open_old_on("reconnect-moment", remote);
    // Its agent watches the pull request, as its row says while it is
    // active.
    keep(&remote, &["old"]);
    // Another's turn moves it to Working.
    remote.pose("s1", Pose::Working);
    remote.edit_pull_requests(&old, |set| {
        let pr = branch_pr(set).clone();
        let origin = PullRequestLinkOrigin::Agent;
        let mut link = LinkedPullRequest::new(pr.id.clone(), pr.url.clone(), origin, 1);
        link.watched = true;
        link.summary = Some(pr);
        set.linked.push(link);
    });
    ui.wait_until("its pull request's marks", |window, _, _| {
        let labels = labels(window);
        ["#12, checks failing, watched by the agent", "Watching"]
            .iter()
            .all(|mark| labels.iter().any(|label| label == mark))
    });
    ui.wait_for_label("session-box-s1-status", "Working");
    ui.wait_for_label("toggle-working", "Working · 1");
    ui.settle();
    let before = on_screen(&mut ui);
    let unchanged = |ui: &mut Harness, when: &str| {
        let now = on_screen(ui);
        let changed: Vec<_> = now.symmetric_difference(&before).collect();
        assert!(changed.is_empty(), "{when}: {changed:#?}");
    };

    drop_for_a_moment(&sshd, &mut ui);
    unchanged(&mut ui, "down");
    ui.cx.advance_clock(REDIAL_WAIT);
    ui.poll(
        WAIT,
        "the link back",
        |ui| {
            unchanged(ui, "coming back");
            remote.attaches("old") == 2 && !ui.cx.update(|cx| is_down(ui.app.read(cx), cx))
        },
        Harness::labels_seen,
    );
    ui.wait_for_session("caught up", |session| !session.is_replaying());
    unchanged(&mut ui, "back");

    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down again", |_, cx, app| is_down(app, cx));
    for second in 0..=10 {
        unchanged(&mut ui, &format!("{second} s into the drop"));
        ui.cx.advance_clock(Duration::from_secs(1));
    }
    let said = |window: &Window| {
        ["link-notice", "machine-connecting-box"].map(|id| is_visible(window, id))
    };
    ui.wait_until("it said", |window, _, _| said(window) == [true; 2]);
    sshd.reachable();
    ui.click("link-reconnect");
    ui.wait_until("it no longer said", |window, _, _| {
        said(window) == [false; 2]
    });
}

/// A machine whose link stays down keeps no bot from being added to another.
#[test]
fn a_bot_is_added_here_while_a_link_is_down() {
    let keeper = super::bot_machines::keeper;
    let (_dir, _remote, sshd, mut ui) = open_box_beside("reconnect-bot", keeper(), keeper());
    ui.wait_until("box", |_, cx, app| {
        let status = app.machine_status(&MachineId::remote("box"), cx);
        matches!(status, Some(MachineStatus::Ready { .. }))
    });
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down", |_, cx, app| is_down(app, cx));
    ui.cx.advance_clock(PAST_A_MOMENT);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bot");
    ui.wait_until("one to add", |window, _, _| is_usable(window, "bot-add"));
}

/// So it is while a turn runs, read at its end or above it: the live line, the
/// pill and the turn's steps stay.
#[test]
fn a_moments_drop_changes_nothing_of_a_running_turn() {
    let (_dir, remote, sshd, mut ui) = open_turn_on_box("reconnect-turn");
    for (reads, says) in [("its end", "live-line"), ("above", "jump-to-latest")] {
        if reads == "above" {
            wheel(&mut ui, 600.);
        }
        ui.settle();
        ui.settle();
        assert!(is_seen(&mut ui, says), "{reads}");
        let before = on_screen(&mut ui);
        let unchanged = |ui: &mut Harness, when: &str| {
            let now = on_screen(ui);
            let changed: Vec<_> = now.symmetric_difference(&before).collect();
            assert!(changed.is_empty(), "{reads}, {when}: {changed:#?}");
        };

        remote.hold(Answers::Attaches);
        drop_for_a_moment(&sshd, &mut ui);
        unchanged(&mut ui, "down");
        ui.cx.advance_clock(REDIAL_WAIT);
        wait_for_attach(&remote, &mut ui, |ui| unchanged(ui, "coming back"));
        ui.settle();
        unchanged(&mut ui, "attaching");
        release_attach(&remote, &mut ui);
        unchanged(&mut ui, "back");
        ui.settle();
        unchanged(&mut ui, "back a while");
    }
}

/// A turn that ends while the link is down for a moment shows as running until
/// the session has caught up, and then as finished. Once the link was said to
/// be down, a turn shows as running only when the session has caught up.
#[test]
fn a_turn_a_drop_hides_shows_as_far_as_it_is_known() {
    let (_dir, remote, sshd, mut ui) = open_turn_on_box("reconnect-turn-end");
    let old = SessionId::from("old");
    wheel(&mut ui, 600.);
    ui.settle();
    ui.settle();
    let button = |ui: &mut Harness| ui.label("jump-to-latest").unwrap_or_default();
    let (works, plain) = ("Jump to latest, Working", "Jump to latest");
    assert_eq!(button(&mut ui), works);

    remote.hold(Answers::Attaches);
    drop_for_a_moment(&sshd, &mut ui);
    remote.stream(&old, StreamPart::Done(""));
    ui.cx.advance_clock(REDIAL_WAIT);
    wait_for_attach(&remote, &mut ui, |_| {});
    ui.settle();
    assert_eq!(button(&mut ui), works, "not caught up");
    release_attach(&remote, &mut ui);
    ui.settle();
    assert!(!ui.session().state().is_busy());
    assert_eq!(button(&mut ui), plain, "it ended");

    ui.send("stream");
    ui.wait_for_session("the next turn", |session| session.state().is_busy());
    ui.settle();
    wheel(&mut ui, 600.);
    ui.settle();
    assert_eq!(button(&mut ui), works);
    remote.hold(Answers::Attaches);
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down for longer", |_, cx, app| is_down(app, cx));
    ui.cx.advance_clock(PAST_A_MOMENT);
    ui.wait_until("it said", |window, _, _| is_visible(window, "link-notice"));
    assert_eq!(button(&mut ui), plain, "said to be down");
    sshd.reachable();
    ui.click("link-reconnect");
    wait_for_attach(&remote, &mut ui, |ui| {
        assert_eq!(button(ui), plain, "coming back");
    });
    release_attach(&remote, &mut ui);
    ui.settle();
    assert_eq!(button(&mut ui), works, "it runs on");
}

/// [`open_old_on_box`], where a turn of session "old" runs: it wrote a long
/// message, then ran commands.
fn open_turn_on_box(name: &'static str) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness) {
    let (dir, remote, sshd, mut ui) = open_old_on_box(name, Script::default());
    ui.send("stream");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    remote.stream(&SessionId::from("old"), StreamPart::Reply(&long("Read")));
    remote.work("old", 4);
    ui.wait_for_session("its steps", |session| {
        matches!(session.entries().last(), Some(Entry::Tool(tool)) if tool.status() == ToolStatus::Done)
    });
    (dir, remote, sshd, ui)
}

/// Waits until the session asked to be followed again, which box's daemon
/// holds, and checks `each` frame until then.
fn wait_for_attach(remote: &FakeDaemon, ui: &mut Harness, each: impl Fn(&mut Harness)) {
    ui.poll(
        WAIT,
        "the attach under way",
        |ui| {
            ui.frame();
            each(ui);
            remote.waiting(Answers::Attaches) == 1
        },
        Harness::labels_seen,
    );
}

fn release_attach(remote: &FakeDaemon, ui: &mut Harness) {
    remote.release(Answers::Attaches);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
}

/// What each element on screen is and says.
fn on_screen(ui: &mut Harness) -> BTreeSet<String> {
    ui.frame();
    let shown = |window: &Window| {
        let elements = window.elements();
        let visible = elements.iter().filter(|element| element.visible());
        visible
            .map(|element| {
                let (id, label) = (element.path().last(), element.label());
                let (value, disabled) = (element.value(), element.disabled());
                format!("{id:?} {label:?} {value:?} {disabled:?}")
            })
            .collect()
    };
    ui.cx
        .update_window(ui.window, |_, window, _| shown(window))
        .expect("the window is open")
}

/// A stall that clears by itself before a fresh link gets through leaves
/// the session on its link, and a message sent during it goes once, on
/// that link, once it moves again.
#[test]
fn a_message_sent_during_a_stall_goes_once_the_link_moves_again() {
    let (_dir, remote, sshd, mut ui) = open_old_on_box("reconnect-stall", Script::default());

    // No fresh link gets through: the redial waits on the test's clock.
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("the stall", |_, cx, app| is_down(app, cx));
    ui.cx.advance_clock(PAST_A_MOMENT);
    ui.frame();
    // It counts from the last word from the host, 5 s before the stall.
    let line = ui.label("machine-connecting-box").unwrap_or_default();
    assert!(line.starts_with("Reconnecting to box · quiet "), "{line}");
    assert_ne!(line, "Reconnecting to box · quiet 0s");
    let card = ui.label("link-notice").unwrap_or_default();
    assert!(card.starts_with("Waiting on box:"), "{card}");
    ui.shot("stalled");
    ui.toggle_pane("toggle-sidebar");
    shots(&mut ui, "stalled-rail");
    ui.toggle_pane("rail-machines");
    ui.send("still there?");
    assert_eq!(remote.prompts("old"), 0, "nothing reached the daemon");
    sshd.resume();
    ui.wait_until("the message's turn", |_, _, _| remote.prompts("old") == 1);
    ui.wait_until("following again", |window, _, _| {
        !is_visible(window, "link-notice")
    });
    ui.wait_for_session("the message", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::User(user) if user.text() == "still there?"))
    });
    assert_eq!(remote.prompts("old"), 1, "the message ran once");
    assert_eq!(remote.attaches("old"), 1, "on the link it had");
    assert_eq!(sshd.sign_ins(), 1);
    assert_eq!(ui.label("machine-connecting-box"), None);
}

/// A link that stalled while its daemon went isn't redialed, as nothing
/// answers there: the session says it waits, with Reconnect, which sends
/// again the message that was on its way.
#[test]
fn a_stalled_link_nothing_redials_offers_reconnect() {
    let (dir, remote, sshd, mut ui) = open_old_on_box("reconnect-silent", Script::default());
    let home = dir.path().join("home");
    remote.hold(Answers::Prompts);
    ui.send("deploy it");
    ui.wait_until("the prompt with the daemon", |_, _, _| {
        remote.waiting(Answers::Prompts) == 1
    });

    let away = remote.socket().with_extension("away");
    std::fs::rename(remote.socket(), &away).expect("the socket moves");
    rho_ui_core::fake_daemon::write_program(&home.join(".local/bin/rho"), "#!/bin/sh\nexit 1\n");
    sshd.stall();
    ui.wait_until("the redial stopped", |window, _, _| {
        window
            .try_find("link-notice")
            .and_then(|card| card.label().map(str::to_owned))
            .is_some_and(|card| card.contains("No response from box") && !card.contains("Reconn"))
    });
    ui.shot("silent");

    std::fs::rename(&away, remote.socket()).expect("the socket moves back");
    install_rho(&home, &remote);
    remote.release(Answers::Prompts);
    ui.click("link-reconnect");
    ui.wait_until("the message's turn", |window, _, _| {
        !is_visible(window, "link-notice") && !is_visible(window, "unread-0")
    });
    ui.wait_for_session("the message", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::User(user) if user.text() == "deploy it"))
    });
    assert_eq!(remote.prompts("old"), 1, "the message ran once");
    // Nothing is on its way any more, so the composer takes the next one.
    ui.send("and again");
    assert_eq!(ui.composer_text(), "");
}

/// A message's own turn and one the daemon began after it both end while
/// the link is down. Sent again, the message is answered with its old
/// turn, which must not show as running: nothing would ever end it, and
/// the next message would wait for that.
#[test]
fn a_message_confirmed_after_its_turn_ended_leaves_the_session_idle() {
    let remote = FakeDaemon::start(Script::default());
    // It then remembers every prompt's key, not the last turn's alone.
    remote.enable_uploads();
    let (_dir, remote, sshd, mut ui) = open_old_on("reconnect-ended", remote);
    remote.hold(Answers::PromptAnswers);
    ui.send("report");
    ui.wait_until("the prompt taken", |_, _, _| {
        remote.waiting(Answers::PromptAnswers) == 1
    });
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down", |_, cx, app| is_down(app, cx));
    remote.release(Answers::PromptAnswers);
    remote.deliver(&SessionId::from("old"), "News.");
    remote.hold(Answers::Prompts);
    sshd.reachable();
    ui.poll(
        WAIT,
        "the message sent again",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            remote.waiting(Answers::Prompts) == 1
        },
        Harness::labels_seen,
    );
    remote.release(Answers::Prompts);
    ui.wait_until("the message confirmed", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).awaits_answer())
    });
    assert_eq!(ui.label("unread-0"), None);
    assert_eq!(remote.prompts("old"), 1, "it ran once");
    assert_eq!(ui.session().state(), &RunState::Idle);
    ui.send("list files");
    ui.wait_until("the next message's turn", |_, _, _| {
        remote.prompts("old") == 2
    });
    assert_eq!(remote.steers("old"), []);
}

/// A steer whose answer the link lost is Rho's by then. Taken back elsewhere
/// before the link returns, it is not sent again: it goes back in the box.
#[test]
fn a_steer_taken_back_elsewhere_while_the_link_was_down_stays_unsent() {
    let (_dir, remote, sshd, mut ui) = open_old_on_box("reconnect-steer", Script::default());
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    remote.hold(Answers::PromptAnswers);
    ui.send("Wait for the tests");
    ui.wait_until("the steer taken", |_, _, _| {
        remote.waiting(Answers::PromptAnswers) == 1
    });
    // The list comes to the app after that.
    ui.wait_for_session("the steer listed", |session| {
        session.queue().messages.len() == 1
    });
    let turn = ui.session().queue().messages[0].turn.clone();
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down", |_, cx, app| is_down(app, cx));
    remote.release(Answers::PromptAnswers);
    let removed = futures::executor::block_on(async {
        let (daemon, _events) = Daemon::connect(remote.target()).await.expect("connects");
        daemon.remove_queued(&SessionId::from("old"), &turn).await
    });
    assert_eq!(removed, Ok(rho_ui_core::Unqueued::Removed));
    sshd.reachable();
    ui.poll(
        WAIT,
        "the steer back in the box",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            ui.composer_text() == "Wait for the tests"
        },
        Harness::labels_seen,
    );
    assert_eq!(ui.session().queue().messages, []);
    assert_eq!(remote.steers("old").len(), 1, "it went once");
    assert_eq!(ui.label("unread-0"), None);
}

/// The sidebar follows a remote machine's jobs on the connection that took
/// over from a stalled one: a turn that ends after the take-over leaves
/// its row, where a feed left on the stalled connection would keep it
/// working.
#[test]
fn a_fresh_link_follows_the_machines_jobs() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    install_rho(&home, &remote);
    let sshd = FakeSshd::start(&home);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "reconnect-jobs",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            ..Machines::default()
        },
    );
    let busy = |window: &Window| {
        window
            .try_find("session-box-tui-1-status")
            .and_then(|status| status.label().map(|label| label.starts_with("Working")))
            .unwrap_or(false)
    };
    ui.wait_until("the box's job at work", |window, _, _| busy(window));

    sshd.stall();
    ui.wait_until("a fresh link", |_, _, _| sshd.sign_ins() == 2);
    ui.wait_until("the box ready again", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::remote("box"), cx),
            Some(MachineStatus::Ready { .. })
        )
    });
    ui.send_on(remote.target(), TUI_SESSION, "wrap up", Send::Steer);
    ui.poll(
        WAIT,
        "the turn over",
        |ui| {
            ui.cx.advance_clock(rho_ui_core::JobFeed::POLL);
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    is_visible(window, "session-box-tui-1") && !busy(window)
                })
                .expect("the window is open")
        },
        Harness::labels_seen,
    );
}

/// A follow-up of a finished subagent sent while the link stalls goes
/// only once the view attached to the subagent's session, which it asks
/// for once the link moves again: never to a session nothing here follows,
/// whose turn's questions would reach no one.
#[test]
fn a_follow_up_sent_during_a_stall_attaches_first() {
    let (_dir, remote, sshd, mut ui, child) = stall_after_a_subagent("reconnect-follow-up");
    ui.send("look further");
    assert_eq!(remote.prompts(&child), 0, "nothing reached the daemon");
    sshd.resume();
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(remote.attaches(&child), 1, "attached first");
    assert_eq!(remote.prompts(&child), 1, "then sent once");
}

/// A follow-up that waits out a stall can be taken back: it goes back in
/// the box, and nothing attaches once the link moves again.
#[test]
fn a_follow_up_waiting_out_a_stall_can_be_taken_back() {
    let (_dir, remote, sshd, mut ui, child) = stall_after_a_subagent("reconnect-take-back");
    ui.send("look further");
    ui.click("composer-stop");
    assert_eq!(ui.composer_text(), "look further", "the message is back");
    sshd.resume();
    ui.wait_until("following again", |_, cx, app| !is_down(app, cx));
    assert_eq!(remote.attaches(&child), 0, "nothing holds it");
    assert_eq!(remote.prompts(&child), 0);
}

/// Opens `old` on box, has it start a subagent, opens that, ends its run,
/// and stalls the link with no fresh one getting through. Returns what
/// [`open_old_on_box`] does, and the subagent's session.
fn stall_after_a_subagent(
    name: &'static str,
) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness, String) {
    let (dir, remote, sshd, mut ui) = open_old_on_box(name, Script::default());
    let parent = ui.session().id().clone();
    ui.send("subagent");
    ui.wait_for_session("the turn to end with its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.click("background-0");
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str().starts_with("sub-") && !session.is_replaying()
    });
    let child = ui.session().id().as_str().to_owned();
    remote.finish_subagent(&parent);
    ui.wait_until("it to take a follow-up", |window, _, _| {
        is_visible(window, "composer-attach")
    });
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("the link waiting", |_, cx, app| is_down(app, cx));
    (dir, remote, sshd, ui, child)
}

/// Drops box's link. The app dials again at once, which could bring the link
/// back before the test sees it down, so that dial is refused: the link stays
/// down until the next one, [`REDIAL_WAIT`] later on the test's clock.
fn drop_for_a_moment(sshd: &FakeSshd, ui: &mut Harness) {
    let tries = sshd.turned_away();
    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the link down, its first dial refused", |_, cx, app| {
        is_down(app, cx) && sshd.turned_away() > tries
    });
    sshd.reachable();
}

/// Longer than an outage goes unsaid.
pub(super) const PAST_A_MOMENT: Duration = Duration::from_secs(12);

/// Whether box's link is down, whether or not the views say so yet.
pub(super) fn is_down(app: &RhoApp, cx: &App) -> bool {
    let machines = app.machine_list().read(cx);
    machines.outage(&MachineId::remote("box")).is_some()
}

/// Opens UI test `name` with remote machine "box" behind a fake sshd, its
/// daemon started with `script`, and session "old" there open: the fake
/// daemon there, the sshd, and the folder they live in, which must outlast
/// the test.
pub(super) fn open_old_on_box(
    name: &'static str,
    script: Script,
) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness) {
    open_old_on(name, FakeDaemon::start(script))
}

/// [`open_old_on_box`], where box's daemon is `remote`.
pub(super) fn open_old_on(
    name: &'static str,
    remote: FakeDaemon,
) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness) {
    let (dir, remote, sshd, mut ui) = open_box(name, remote);
    ui.wait_until("the settled entry", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    ui.wait_until("box's sessions", |window, _, _| {
        is_visible(window, "session-box-old")
    });
    ui.click("session-box-old");
    ui.wait_for_session("the replayed history", |session| !session.is_replaying());
    (dir, remote, sshd, ui)
}

/// The app with an ssh machine "box" whose daemon is `remote`: that daemon,
/// the sshd, and the folder they live in, which must outlast the test.
pub(super) fn open_box(
    name: &'static str,
    remote: FakeDaemon,
) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness) {
    open_box_beside(name, FakeDaemon::start(Script::default()), remote)
}

/// [`open_box`], where the app's own machine has `local`.
pub(super) fn open_box_beside(
    name: &'static str,
    local: FakeDaemon,
    remote: FakeDaemon,
) -> (tempfile::TempDir, FakeDaemon, FakeSshd, Harness) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    install_rho(&home, &remote);
    let sshd = FakeSshd::start(&home);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            ..Machines::default()
        },
    );
    (dir, remote, sshd, ui)
}

/// Gives the machine whose home is `home` a `rho` whose
/// `daemon status --json` reports `fake`'s socket.
pub(super) fn install_rho(home: &std::path::Path, fake: &FakeDaemon) {
    std::fs::create_dir_all(home.join(".local/bin")).expect("a home");
    rho_ui_core::fake_daemon::write_program(
        &home.join(".local/bin/rho"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
            fake.socket().display()
        ),
    );
}

/// The app started again with `state`, whose last session is on ssh machine
/// "box" with daemon `remote`: the folder the two live in, which must outlast
/// the test, and box's sshd.
fn restored_on_box(
    name: &'static str,
    local: FakeDaemon,
    remote: &FakeDaemon,
    state: StateDb,
) -> (tempfile::TempDir, FakeSshd, Harness) {
    let dir = tempfile::tempdir().expect("temporary home");
    let home = dir.path().join("home");
    install_rho(&home, remote);
    let sshd = FakeSshd::start(&home);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let ui = Harness::open_on(
        name,
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            dir: Some(LaunchDir::Default(None)),
            ..Machines::default()
        },
        state,
    );
    (dir, sshd, ui)
}

/// The app's own join of a running turn is answered on its connection though
/// that stalled, after the stall or in it: not asked for twice, and refused,
/// the view watches on without an error.
#[test]
fn the_apps_own_join_outlasts_a_stall() {
    use super::restore::{asks, left_asking, machine};
    for (refused, in_stall) in [(false, false), (true, false), (false, true), (true, true)] {
        let (local, remote) = (machine(), machine());
        let state = left_asking(&local, &remote);
        let attaches = remote.attaches("old");
        if refused {
            remote.refuse_attaches(&SessionId::from("old"));
        }
        remote.hold(Answers::Attaches);
        let (_dir, sshd, mut ui) = restored_on_box("own-join-stall", local, &remote, state);
        ui.wait_until("the join", |_, _, _| remote.waiting(Answers::Attaches) == 1);
        sshd.unreachable();
        sshd.seem_stalled();
        ui.wait_until("the stall", |_, cx, app| is_down(app, cx));
        if in_stall {
            remote.release(Answers::Attaches);
            ui.wait_until("the answer", |_, _, _| {
                remote.refused_attaches("old") + remote.attaches("old") > attaches
            });
            ui.settle();
        }
        sshd.resume();
        ui.wait_until("the link again", |_, cx, app| !is_down(app, cx));
        remote.release(Answers::Attaches);
        if refused {
            ui.wait_until("the refusal", |_, _, _| remote.refused_attaches("old") == 1);
            ui.settle();
            remote.notice(&SessionId::from("old"), "Connected");
            ui.wait_for_session("what follows", |session| {
                matches!(session.entries().last(), Some(Entry::Notice(_)))
            });
            ui.act(|window, _| {
                assert!(!is_visible(window, "link-retry"));
                assert!(!is_visible(window, "session-error"));
            });
        } else {
            asks(&mut ui);
            ui.settle();
            assert_eq!(remote.attaches("old"), attaches + 1);
        }
    }
}

#[test]
fn withdrawing_a_stalled_follow_up_does_not_revive_an_unloaded_observer() {
    use rho_ui_core::fake_daemon::{export::Exports, MeshMethods};
    let remote = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        exports: Exports::Held,
        replay_turns: 20,
        ..Script::default()
    });
    keep(&remote, &["old"]);
    let local = FakeDaemon::start(Script::default());
    let state = super::restore::saved(&local, &remote);
    let (_dir, sshd, mut ui) = restored_on_box("withdraw", local, &remote, state);
    ui.wait_for_session("restored history", |session| session.entries().len() > 20);
    ui.settle();
    sshd.unreachable();
    sshd.stall();
    ui.wait_until("stalled", |_, cx, app| is_down(app, cx));
    ui.send("look further");
    ui.act(|w, cx| w.press("escape", cx));
    assert_eq!(ui.composer_text(), "look further");
    sshd.resume();
    ui.wait_until("recovered", |_, cx, app| !is_down(app, cx));
    ui.settle();
    assert_eq!(remote.attaches("old"), 1);
    assert_eq!(remote.prompts("old"), 0);
    ui.click("session-menu");
    ui.settle();
    ui.act(|w, _| {
        let rows = menu_labels(w);
        assert!(
            !rows.is_empty() && !rows.iter().any(|row| row == "Export conversation…"),
            "unloaded session offered export: {rows:?}"
        );
    });
}
