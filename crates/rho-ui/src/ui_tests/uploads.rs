//! Remote files, from an external-path paste through dispatch and recovery.
use super::*;
use rho_ui_core::Prompt;

fn workstation(remote: &FakeDaemon) -> Harness {
    let local = FakeDaemon::start(Script::default());

    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!()
    };
    let mut workstation = RemoteMachine::new("workstation");
    workstation.label = "Workstation".to_owned();
    let mut settings = Settings::default();
    settings.machines = vec![workstation];
    let there = MachineId::remote("workstation");
    keep(&local, &["s1"]);
    keep(remote, &["s1"]);
    let mut projects = Projects::default();
    projects.add(Place::new(there, "/srv/app"));
    projects.add(Place::local("/w/app"));
    let mut ui = Harness::open_with(
        "uploads",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_sockets: vec![("workstation".to_owned(), socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("both", |w, _, _| {
        is_visible(w, "session-local-s1") && is_visible(w, "session-workstation-s1")
    });
    ui
}

fn start_draft(ui: &mut Harness) {
    open_a_local_session(ui);
    ui.choose_new("Session");
    ui.wait_until("the new session", |w, _, _| is_visible(w, "draft-view"));
    pick_project(ui, "project-local:/w/app");
    ui.wait_until("the local checkout", draft_at(MachineId::local(), "/w/app"));
}

fn choose_workstation(ui: &mut Harness) {
    ui.click("project-machine");
    click_menu_item(ui, "Workstation");
    ui.wait_until(
        "the remote checkout",
        draft_at(MachineId::remote("workstation"), "/srv/app"),
    );
}

fn attach(ui: &mut Harness, files: &[PathBuf]) {
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        files.iter().cloned().collect(),
    )));
    ui.wait_until("all files selected", |w, _, _| {
        composer_attachments(w).len() == files.len()
    });
}

/// Whether a page closed now would ask first, as its files would be lost.
fn closing_loses_files(ui: &mut Harness) -> bool {
    ui.cx.update(|cx| ui.app.read(cx).closing_loses_files(cx))
}

fn returned(ui: &mut Harness, count: usize) -> Prompt {
    ui.wait_until("all originals returned", |w, _, _| {
        composer_attachments(w).len() == count && !is_visible(w, "unread-0")
    });
    ui.cx.update(|cx| {
        ui.app
            .read(cx)
            .active_session()
            .unwrap()
            .read(cx)
            .composer_prompt(cx)
    })
}

#[test]
fn remote_files_survive_selection_and_machine_changes() {
    for switch in [false, true] {
        let remote = FakeDaemon::start(Script::default());
        remote.enable_uploads();
        let mut ui = workstation(&remote);
        start_draft(&mut ui);
        let dir = tempfile::tempdir().unwrap();
        let (notes, report) = notes_and_report(dir.path());
        let paste = |ui: &mut Harness| {
            ui.act(|w, cx| w.input("Review the report and notes.", cx));
            ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
                [notes, report].into_iter().collect(),
            )));
        };

        if switch {
            paste(&mut ui);
            ui.wait_until("both", |w, _, _| composer_attachments(w).len() == 2);
            choose_workstation(&mut ui);
        } else {
            choose_workstation(&mut ui);
            paste(&mut ui);
        }
        ui.wait_until("both files", |w, _, _| {
            composer_attachments(w).len() == 2 && !is_visible(w, "composer-refusal")
        });
        if switch {
            shots(&mut ui, "ready");
        }
        assert!(closing_loses_files(&mut ui), "attached to a draft");
        ui.act(|w, cx| w.press("enter", cx));
        ui.wait_until("sent", |w, _, _| is_visible(w, "approval-allow-once"));
        ui.wait_until("the session has them", |_, cx, app| {
            !app.closing_loses_files(cx)
        });
        let session = ui.session();
        let Entry::User(sent) = &session.entries()[0] else {
            panic!()
        };
        assert_eq!(sent.text(), "Review the report and notes.");
        assert_eq!(sent.attachments().len(), 2);
        assert_eq!(remote.prompts(session.id().as_str()), 1);
        assert!(matches!(&sent.attachments()[0],Attachment::File(f) if f.text().is_some()));
        assert!(
            matches!(&sent.attachments()[1],Attachment::File(f) if f.text().is_none() && f.name()=="0.pdf")
        );
    }
}

#[test]
fn an_older_daemon_never_gets_just_the_inline_part() {
    let remote = FakeDaemon::start(Script::default());
    let mut ui = workstation(&remote);
    start_draft(&mut ui);
    choose_workstation(&mut ui);
    let dir = tempfile::tempdir().unwrap();
    let (notes, report) = notes_and_report(dir.path());
    attach(&mut ui, &[notes, report]);
    ui.send("Review the report and notes.");
    ui.wait_until("update required", |w, _, _| {
        is_visible(w, "composer-refusal") && composer_attachments(w).len() == 2
    });
    shots(&mut ui, "older");
    ui.cx.update(|cx| {
        let draft = ui.app.read(cx).draft().unwrap().read(cx);
        assert_eq!(
            draft.composer_prompt(cx).text(),
            "Review the report and notes."
        );
        assert_eq!(remote.prompts(draft.session_key().unwrap().id.as_str()), 0);
    });
}

/// The first Send moves the draft into its final view. No cancellation,
/// interruption or late publication can consume the original there.
#[test]
fn cancelling_and_losing_a_first_upload_keep_the_whole_message() {
    let remote = FakeDaemon::start(Script::default());
    remote.enable_uploads();
    remote.hold(Answers::Uploads);
    let mut ui = workstation(&remote);
    start_draft(&mut ui);
    choose_workstation(&mut ui);
    let dir = tempfile::tempdir().unwrap();
    let (notes, report) = notes_and_report(dir.path());
    attach(&mut ui, &[notes, report]);
    ui.send("Review the report and notes.");
    ui.wait_until("publishing", |w, _, _| {
        remote.waiting(Answers::Uploads) == 1 && is_visible(w, "edit-unread-0")
    });
    shots(&mut ui, "uploading");
    assert!(closing_loses_files(&mut ui), "still uploading");
    let id = ui.session().id().clone();
    ui.act(|w, cx| {
        w.input("More", cx);
        w.press("enter", cx);
    });
    ui.click("edit-unread-0");
    let prompt = returned(&mut ui, 2);
    assert_eq!(prompt.text(), "Review the report and notes.\n\nMore");
    remote.release(Answers::Uploads);
    ui.wait_until("the cancelled request finished", |_, _, _| {
        remote.waiting(Answers::Uploads) == 0
    });
    assert_eq!(remote.prompts(id.as_str()), 0);
    remote.hold(Answers::Uploads);
    ui.click("composer-send");
    ui.wait_until("publishing again", |w, _, _| {
        remote.waiting(Answers::Uploads) == 1 && is_visible(w, "edit-unread-0")
    });
    remote.stop();
    assert_eq!(returned(&mut ui, 2), prompt);
    ui.wait_until("the interruption", |w, _, _| {
        is_visible(w, "composer-refusal")
    });
    assert_eq!(remote.prompts(id.as_str()), 0);
}

#[test]
fn losing_a_later_file_retains_the_first_in_the_same_session() {
    let remote = FakeDaemon::start(Script::default());
    remote.enable_uploads();
    let mut ui = workstation(&remote);
    ui.click("session-workstation-s1");
    ui.wait_until("the session", |w, _, _| is_visible(w, "session-title"));
    let dir = tempfile::tempdir().unwrap();
    let (notes, report) = notes_and_report(dir.path());
    let second = dir.path().join("second.pdf");
    std::fs::copy(&report, &second).unwrap();
    attach(&mut ui, &[notes, report, second.clone()]);
    std::fs::remove_file(second).unwrap();
    ui.send("Review the report and notes.");
    ui.wait_until("the failure", |w, _, _| is_visible(w, "composer-refusal"));
    assert_eq!(returned(&mut ui, 3).text(), "Review the report and notes.");
    assert_eq!(remote.prompts("s1"), 0);
    let why = ui.composer_refusal().expect("the failure says why");
    assert!(
        why.contains("second.pdf") && !why.contains("report.pdf"),
        "only the lost file is named: {why}"
    );
    shots(&mut ui, "failed");
}

#[test]
fn withdrawing_a_staged_upload_returns_the_original_path() {
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    remote.enable_uploads();
    let mut ui = workstation(&remote);
    ui.wait_until("the job", |w, _, _| {
        is_visible(w, "session-workstation-tui-1")
    });
    ui.click("session-workstation-tui-1");
    ui.wait_for_session("running", |s| s.running_turn().is_some());
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, std::slice::from_ref(&report));
    ui.send("wait");
    // Its upload shows as `unread-0` too, but only a steer can be removed.
    ui.wait_until("staged", |w, _, _| is_visible(w, "remove-unread-0"));
    assert!(
        matches!(remote.steers(TUI_SESSION)[0].attachments(),[Attachment::File(file)] if file.name()=="0.pdf")
    );
    ui.click("edit-unread-0");
    assert!(
        matches!(returned(&mut ui,1).attachments(),[Attachment::File(file)] if file.path()==Some(report))
    );
}

/// The fork, not the session that saw `/side`, owns the files.
#[test]
fn a_side_question_uploads_only_after_the_fork_is_attached() {
    let remote = FakeDaemon::start(Script::default());
    remote.enable_uploads();
    let mut ui = workstation(&remote);
    ui.click("session-workstation-s1");
    ui.wait_for_session("ready", |s| s.state() == &RunState::Idle);
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, &[report]);
    remote.hold(Answers::Attaches);
    ui.send("/side review this");
    ui.wait_for_panel();
    ui.wait_until("the fork", |_, _, _| remote.waiting(Answers::Attaches) > 0);
    assert_eq!(remote.upload_sessions(), Vec::<String>::new());
    remote.release(Answers::Attaches);
    ui.wait_until("the side turn", |w, cx, app| {
        is_visible(w, "panel-tab-side-chat")
            && app
                .side_chat(cx)
                .is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction)
    });
    assert_eq!(remote.upload_sessions(), ["fork-1"]);
}

/// A held message goes once its turn ends by itself. Stopped, the turn
/// gives it back whole, above what was typed since, and starts no other.
/// A steer still uploading can't become a prompt either.
#[test]
fn a_held_upload_goes_when_its_turn_ends_but_not_when_it_is_stopped() {
    for (held, stops) in [(false, true), (true, true), (true, false)] {
        let remote = FakeDaemon::start(Script {
            tui_job: TuiJob::Running,
            ..Script::default()
        });
        remote.enable_uploads();
        if held {
            remote.steer_with_text_alone();
        }
        remote.hold(Answers::Uploads);
        let mut ui = workstation(&remote);
        ui.wait_until("the job", |w, _, _| {
            is_visible(w, "session-workstation-tui-1")
        });
        ui.click("session-workstation-tui-1");
        ui.wait_for_session("running", |s| s.running_turn().is_some());
        let dir = tempfile::tempdir().unwrap();
        let (_, report) = notes_and_report(dir.path());
        attach(&mut ui, &[report]);
        ui.send("wait");
        if held {
            ui.wait_until("held", |w, _, _| is_visible(w, "unread-0"));
            assert_eq!(remote.upload_sessions(), Vec::<String>::new());
        } else {
            ui.wait_until("preparing", |w, _, _| {
                is_visible(w, "edit-unread-0") && remote.waiting(Answers::Uploads) == 1
            });
        }
        if stops {
            ui.type_in("typed since");
            ui.act(|window, cx| window.press("escape", cx));
        } else {
            remote.finish(TUI_SESSION);
        }
        ui.wait_for_session("the turn over", |s| !s.state().is_busy());
        remote.release(Answers::Uploads);
        if stops {
            let back = returned(&mut ui, 1);
            assert_eq!(back.text(), "wait\n\ntyped since");
            assert_eq!(remote.prompts(TUI_SESSION), 0);
        } else {
            ui.wait_until("the following turn", |w, _, _| {
                is_visible(w, "approval-allow-once")
            });
            assert_eq!(remote.prompts(TUI_SESSION), 1);
        }
        assert_eq!(remote.steers(TUI_SESSION), []);
    }
}

/// A prompt still uploading as another turn runs comes back when that turn
/// is stopped, and starts none once the upload would have ended.
#[test]
fn stop_takes_back_a_prompt_still_uploading() {
    let remote = FakeDaemon::start(Script::default());
    remote.enable_uploads();
    remote.hold(Answers::Uploads);
    let mut ui = workstation(&remote);
    ui.click("session-workstation-s1");
    ui.wait_for_session("ready", |s| s.state() == &RunState::Idle);
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, &[report]);
    ui.send("review this");
    ui.wait_until("preparing", |_, _, _| remote.waiting(Answers::Uploads) == 1);
    remote.pose("s1", rho_ui_core::fake_daemon::Pose::Working);
    ui.wait_for_session("another turn", |s| s.running_turn().is_some());
    ui.click("composer-stop");
    assert_eq!(returned(&mut ui, 1).text(), "review this");
    remote.release(Answers::Uploads);
    ui.wait_for_session("the turn over", |s| !s.state().is_busy());
    assert_eq!(remote.prompts("s1"), 0);
}

/// Its files uploaded, a prompt stopped before its turn began comes back
/// with no word of a failed send.
#[test]
fn an_uploaded_prompt_stopped_before_its_turn_began_comes_back_without_an_error() {
    let remote = FakeDaemon::start(Script::default());
    remote.enable_uploads();
    remote.hold(Answers::PromptStarts);
    let mut ui = workstation(&remote);
    ui.click("session-workstation-s1");
    ui.wait_for_session("ready", |s| s.state() == &RunState::Idle);
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, &[report]);
    ui.send("review this");
    ui.wait_for_session("its turn", |s| s.state().is_busy());
    ui.click("composer-stop");
    ui.wait_for_session("the stop", |s| s.state() == &RunState::Cancelled);
    remote.release(Answers::PromptStarts);
    assert_eq!(returned(&mut ui, 1).text(), "review this");
    assert_eq!(ui.composer_refusal(), None);
    ui.act(|window, _| assert!(!shows_an_error(window)));
    assert_eq!(remote.prompts("s1"), 0);
}

#[test]
fn a_lost_answer_is_looked_up_without_sending_or_uploading_again() {
    let remote = FakeDaemon::start(Script {
        mesh: rho_ui_core::fake_daemon::MeshMethods::Served,
        ..Script::default()
    });
    remote.lose_prompt_reply();
    remote.hold(Answers::Receipts);
    let mut ui = workstation(&remote);
    ui.click("session-workstation-s1");
    ui.wait_for_session("ready", |s| s.state() == &RunState::Idle);
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, &[report]);
    ui.send("review this");
    ui.wait_until("the accepted prompt's receipt", |w, _, _| {
        remote.waiting(Answers::Receipts) == 1 && is_visible(w, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("first turn complete", |s| !s.state().is_busy());
    let first = ui.session().ended_turn().cloned();
    remote.deliver(ui.session().id(), "later turn");
    ui.wait_for_session("later turn complete", |s| {
        !s.state().is_busy() && s.ended_turn() != first.as_ref()
    });
    remote.release(Answers::Receipts);
    ui.type_in("next");
    ui.wait_until("the composer is available", |w, _, _| {
        remote.checked_prompt()
            && is_visible(w, "composer-send")
            && w.find("composer-send").disabled() != Some(true)
            && composer_attachments(w).is_empty()
    });
    assert_eq!(remote.upload_sessions(), ["s1"]);
    assert_eq!(remote.prompts("s1"), 1);
}

/// A command refresh must not turn a steer into a new turn.
#[test]
fn a_new_command_cant_retarget_a_file_after_the_turn_ends() {
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    remote.enable_uploads();
    let mut ui = workstation(&remote);
    ui.wait_until("the job", |w, _, _| {
        is_visible(w, "session-workstation-tui-1")
    });
    ui.click("session-workstation-tui-1");
    ui.wait_for_session("running", |s| s.running_turn().is_some());
    let dir = tempfile::tempdir().unwrap();
    let (_, report) = notes_and_report(dir.path());
    attach(&mut ui, &[report]);
    ui.type_in("/");
    ui.wait_until("command list", |_, _, _| remote.command_reads() > 0);
    remote.hold(Answers::CommandReads);
    remote.write_template("ship");
    ui.send("prompt:ship now");
    ui.wait_until("send awaiting refresh", |_, _, _| {
        remote.waiting(Answers::CommandReads) == 1
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_session("ended", |s| !s.state().is_busy());
    remote.release(Answers::CommandReads);
    ui.wait_until("turn changed", |w, _, _| is_visible(w, "composer-refusal"));
    assert_eq!(returned(&mut ui, 1).text(), "/prompt:ship now");
    assert_eq!(remote.upload_sessions(), Vec::<String>::new());
}

/// Finishing a fork releases the parent's outgoing slot. A held prompt
/// already due must not need another event to get it moving.
#[test]
fn an_outstanding_fork_does_not_strand_a_held_prompt() {
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    remote.enable_uploads();
    remote.steer_with_text_alone();
    remote.hold(Answers::Forks);
    let mut ui = workstation(&remote);
    ui.wait_until("the job", |w, _, _| {
        is_visible(w, "session-workstation-tui-1")
    });
    ui.click("session-workstation-tui-1");
    ui.wait_for_session("running", |s| s.running_turn().is_some());
    let dir = tempfile::tempdir().unwrap();
    let (notes, report) = notes_and_report(dir.path());
    attach(&mut ui, &[notes]);
    ui.send("review the notes");
    ui.wait_until("held", |w, _, _| is_visible(w, "unread-0"));
    attach(&mut ui, &[report]);
    ui.send("/side review the report");
    ui.wait_until("fork requested", |_, _, _| {
        remote.waiting(Answers::Forks) == 1
    });
    remote.finish(TUI_SESSION);
    ui.wait_for_session("turn ended", |s| !s.state().is_busy());
    remote.release(Answers::Forks);
    ui.wait_until("the parent sent the notes", |w, _, _| {
        !is_visible(w, "unread-0") && remote.prompts(TUI_SESSION) == 1
    });
}
