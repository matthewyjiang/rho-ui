//! Settings → Worktrees: what a prune would do, and deleting the folders
//! the daemon keeps, as the user was shown them.

use rho_ui_core::{
    fake_daemon::WorktreeMethods, WorktreeContents, WorktreeDeletion, WorktreeFolder, WorktreeHead,
    WorktreeLoss, WorktreeRefusal, WorktreeToDelete,
};

use gpui_kit::InputEvent as _;

use super::*;
use crate::worktrees::WhyKept;

const DAY: u64 = 86_400;
/// A window whose Settings shows every row at once.
const TALL: (f32, f32) = (1200., 1100.);

/// A folder last used `days` ago, 2 GB for each of them.
fn folder(name: &str, days: u64, contents: WorktreeContents, loss: WorktreeLoss) -> WorktreeFolder {
    let deletion = WorktreeDeletion::Allowed {
        loss,
        seen: format!("{name} as first seen"),
    };
    let path = PathBuf::from(format!("/rho/worktrees/{name}"));
    let mut folder = WorktreeFolder::new(name.to_owned(), path, contents, deletion);
    let now = u64::try_from(crate::time::now_unix()).expect("a clock past 1970");
    folder.used_at = Some(now - days * DAY);
    folder.bytes = Some(days * 2_000_000_000);
    folder
}

fn worktree(head: WorktreeHead, verdict: WorktreeVerdict) -> WorktreeContents {
    WorktreeContents::Worktree {
        origin: PathBuf::from("/w/a"),
        head,
        verdict,
        stale: false,
    }
}

fn branch(name: &str) -> WorktreeHead {
    WorktreeHead::Branch {
        name: format!("rho/{name}"),
    }
}

fn loss(changed: u64, untracked: u64, commits: u64) -> WorktreeLoss {
    WorktreeLoss::Worktree {
        changed,
        untracked,
        commits,
    }
}

/// "a-1", with files and commits on its branch.
fn on_branch(changed: u64, commits: u64) -> WorktreeFolder {
    let contents = worktree(branch("a-1"), WorktreeVerdict::Dirty);
    folder("a-1", 19, contents, loss(changed, 2, commits))
}

/// "a-2", whose commits are on no branch.
fn detached() -> WorktreeFolder {
    let head = WorktreeHead::Detached {
        commit: "7e02c4b91d55f00d".to_owned(),
    };
    let contents = worktree(head, WorktreeVerdict::Dirty);
    folder("a-2", 16, contents, loss(1, 0, 2))
}

/// "a-3", all committed and not merged.
fn committed() -> WorktreeFolder {
    let base = "main".to_owned();
    let contents = worktree(branch("a-3"), WorktreeVerdict::Unmerged { base });
    folder("a-3", 12, contents, loss(0, 0, 6))
}

/// "a-4", which a session uses.
fn in_use() -> WorktreeFolder {
    let contents = worktree(branch("a-4"), WorktreeVerdict::InUse);
    refused(
        folder("a-4", 1, contents, loss(0, 0, 0)),
        WorktreeRefusal::InUse,
    )
}

/// "a-5", clean and merged.
fn merged() -> WorktreeFolder {
    let base = "main".to_owned();
    let contents = worktree(branch("a-5"), WorktreeVerdict::Merged { base });
    folder("a-5", 3, contents, loss(0, 0, 0))
}

/// `name`, no longer a worktree, with `files` in it.
fn leftover(name: &str, files: u64) -> WorktreeFolder {
    let mut folder = folder(
        name,
        18,
        WorktreeContents::Leftover,
        WorktreeLoss::Leftover { files },
    );
    folder.bytes = Some(files * 4_000);
    folder
}

fn refused(mut folder: WorktreeFolder, why: WorktreeRefusal) -> WorktreeFolder {
    folder.deletion = WorktreeDeletion::Refused { why };
    folder
}

/// `folder` after an edit: what a delete must name to have seen it changes.
fn edited(mut folder: WorktreeFolder) -> WorktreeFolder {
    if let WorktreeDeletion::Allowed { seen, .. } = &mut folder.deletion {
        *seen = format!("{} as edited", folder.name);
    }
    folder
}

/// What a delete names: each folder, as seen `when`.
fn named(names: &[&str], when: &str) -> Vec<WorktreeToDelete> {
    names
        .iter()
        .map(|name| WorktreeToDelete::new((*name).to_owned(), format!("{name} as {when}")))
        .collect()
}

fn row(name: &str) -> String {
    format!("worktree-row-{name}")
}

/// Puts `folder` on the daemon's disk: "a-1" is s1's, the rest no session's.
fn put(ui: &Harness, folder: WorktreeFolder) {
    let session = (folder.name == "a-1").then_some("s1");
    ui.fake().put_worktree_folder(session, folder);
}

/// Settings on its Worktrees page, listing `folders`.
fn open(name: &'static str, folders: Vec<WorktreeFolder>) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    scale_window(&mut ui, 100, TALL);
    let names: Vec<String> = folders.iter().map(|folder| folder.name.clone()).collect();
    for folder in folders {
        put(&ui, folder);
    }
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    ui.wait_until("the folders listed", |window, _, _| {
        names
            .iter()
            .all(|name| window.try_find(row(name)).is_some())
    });
    ui
}

/// Clicks `opens`, which asks before it deletes, past the dialog's fade.
fn ask(ui: &mut Harness, opens: &'static str) {
    ui.click(opens);
    wait_asked(ui);
}

fn wait_asked(ui: &mut Harness) {
    ui.wait_until("the dialog", |window, _, _| {
        is_visible(window, "confirm-cancel")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// Confirms, past the dialog's fade: until then it is still found.
fn confirm(ui: &mut Harness) {
    ui.click("confirm-ok");
    ui.settle();
}

/// What the dialog says is lost of each folder, by its title.
fn asked(ui: &mut Harness) -> Vec<(String, String)> {
    let mut items = Vec::new();
    while let Some(item) = ui.label(("confirm-item", items.len())) {
        let mut lines = item.lines().map(str::to_owned);
        let title = lines.next().expect("a title");
        // Past its age and size.
        items.push((title, lines.nth(1).expect("what is lost")));
    }
    items
}

fn said(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(title, lost)| ((*title).to_owned(), (*lost).to_owned()))
        .collect()
}

/// Clicks at `at` as the second click of a double-click.
fn second_click(ui: &mut Harness, at: gpui_kit::Point<Pixels>) {
    ui.act(|window, cx| {
        let down = gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            click_count: 2,
            ..Default::default()
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            click_count: 2,
            ..Default::default()
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
}

/// Waits until the pass under way is over.
fn wait_idle(ui: &mut Harness) {
    ui.wait_until("the pass over", |window, _, _| {
        window.find("worktrees-refresh").disabled() != Some(true)
    });
}

/// The dialog says what the daemon says each folder loses, and a delete
/// names exactly those shown, as they were shown. Cancel, which Enter
/// straight away presses, deletes nothing. A folder in use offers neither
/// control. Sizes come after the list.
#[test]
fn a_delete_sends_what_the_dialog_showed() {
    let mut ui = Harness::start("worktree-delete", Script::default());
    scale_window(&mut ui, 100, TALL);
    ui.fake().hold(Answers::WorktreeSizes);
    for folder in [
        on_branch(3, 4),
        detached(),
        committed(),
        in_use(),
        merged(),
        leftover("b-1", 1),
        leftover("b-2", 0),
    ] {
        put(&ui, folder);
    }
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    ui.wait_until("the folders listed", |window, _, _| {
        is_visible(window, "worktree-tick-a-1")
    });
    ui.act(|window, _| {
        assert!(window.try_find(row("a-4")).is_some());
        for control in ["worktree-tick-a-4", "worktree-delete-a-4"] {
            assert!(window.try_find(control).is_none(), "{control}");
        }
    });
    let unsized_row = ui.label(row("a-1"));
    ui.fake().release(Answers::WorktreeSizes);
    ui.wait_until("the sizes", |window, _, _| {
        window.find(row("a-1")).label().map(str::to_owned) != unsized_row
    });
    shots(&mut ui, "page");

    ask(&mut ui, "worktree-delete-a-1");
    let lost = said(&[("first", "Loses 3 changed and 2 untracked files")]);
    assert_eq!(asked(&mut ui), lost);
    shots(&mut ui, "one");
    ui.act(|window, cx| window.press("enter", cx));
    configured::wait_gone(&mut ui, "confirm-cancel");
    ask(&mut ui, "worktree-delete-a-1");
    ui.click("confirm-cancel");
    configured::wait_gone(&mut ui, "confirm-cancel");
    assert_eq!(ui.fake().worktree_deletes(), Vec::<Vec<_>>::new());

    ask(&mut ui, "worktree-delete-a-1");
    confirm(&mut ui);
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find(row("a-1")).is_none()
    });
    wait_idle(&mut ui);

    for tick in [
        "worktree-tick-a-3",
        "worktree-tick-a-2",
        "worktree-tick-b-1",
    ] {
        ui.click(tick);
    }
    ui.settle();
    shots(&mut ui, "ticked");
    ask(&mut ui, "worktrees-delete");
    let lost = said(&[
        (
            "a-2",
            "Loses 1 changed file and 2 commits that are on no branch",
        ),
        ("b-1", "Loses 1 file"),
        (
            "rho/a-3",
            "Nothing uncommitted. Keeps branch rho/a-3, with 6 commits found nowhere else",
        ),
    ]);
    assert_eq!(asked(&mut ui), lost);
    shots(&mut ui, "several");
    confirm(&mut ui);
    ui.wait_for_daemon("the rest kept", |fake| {
        fake.worktree_folders() == ["a-4", "a-5", "b-2"]
    });
    assert_eq!(
        ui.fake().worktree_deletes(),
        [
            named(&["a-1"], "first seen"),
            named(&["a-2", "b-1", "a-3"], "first seen"),
        ]
    );
}

/// A worktree that changed after the dialog opened stays until the user
/// confirms again what it holds now. One deleted meanwhile is no error, and
/// the page says why another stayed.
#[test]
fn a_changed_worktree_is_asked_about_again() {
    let mut ui = open(
        "worktree-changed",
        vec![
            on_branch(3, 4),
            detached(),
            committed(),
            merged(),
            leftover("b-1", 1),
        ],
    );
    for tick in [
        "worktree-tick-a-1",
        "worktree-tick-a-2",
        "worktree-tick-a-3",
        "worktree-tick-a-5",
        "worktree-tick-b-1",
    ] {
        ui.click(tick);
    }
    ask(&mut ui, "worktrees-delete");
    put(&ui, edited(on_branch(4, 5)));
    put(&ui, refused(committed(), WorktreeRefusal::InUse));
    ui.fake().take_worktree_folder("a-2");
    ui.fake().fail_worktree_delete("b-1", "permission denied");
    confirm(&mut ui);
    let lost = said(&[("first", "Loses 4 changed and 2 untracked files")]);
    ui.poll(
        WAIT,
        "asked again about the changed one alone",
        |ui| {
            ui.frame();
            asked(ui) == lost
        },
        Harness::labels_seen,
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "again");
    assert_eq!(ui.fake().worktree_folders(), ["a-1", "a-3", "b-1"]);

    // Confirming that names what it is now, and leaves the reasons the
    // others stayed on the page.
    confirm(&mut ui);
    ui.wait_for_daemon("the changed one gone", |fake| {
        fake.worktree_folders() == ["a-3", "b-1"]
    });
    let deletes = ui.fake().worktree_deletes();
    assert_eq!(deletes.last(), Some(&named(&["a-1"], "edited")));
    wait_idle(&mut ui);
    shots(&mut ui, "kept");
    assert_eq!(reasons(&mut ui), 2);

    // They outlast Settings closing, until the user refreshes.
    ui.act(|window, cx| window.press("escape", cx));
    configured::wait_gone(&mut ui, "settings-view");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    wait_idle(&mut ui);
    assert_eq!(reasons(&mut ui), 2);
    ui.click("worktrees-refresh");
    wait_idle(&mut ui);
    assert_eq!(reasons(&mut ui), 0);
}

/// How many folders the page says were left, and why.
fn reasons(ui: &mut Harness) -> usize {
    ui.label("worktrees-kept")
        .map_or(0, |kept| kept.lines().count())
}

/// The second click of a double-click on Delete… lands where the dialog it
/// opened may have its confirm button, and doesn't confirm.
#[test]
fn a_double_click_on_delete_only_asks() {
    let mut ui = open("worktree-double-click", vec![on_branch(3, 4)]);
    ask(&mut ui, "worktree-delete-a-1");
    // Wherever the second click falls, the confirm button takes none.
    let at = ui.bounds_of("confirm-ok").center();
    second_click(&mut ui, at);
    ui.settle();
    assert!(ui.label("confirm-ok").is_some(), "it still asks");
    assert_eq!(ui.fake().worktree_deletes(), Vec::<Vec<_>>::new());
}

/// Clear unticks the rows, and Remove, which doesn't ask, takes its place:
/// the second click of a double-click on Clear removes nothing.
#[test]
fn a_double_click_on_clear_removes_nothing() {
    let mut ui = open("worktree-double-clear", vec![on_branch(3, 4), merged()]);
    ui.click("worktree-tick-a-1");
    ui.click("worktrees-clear");
    let remove = ui.bounds_of("worktrees-remove").center();
    second_click(&mut ui, remove);
    ui.act(|window, _| assert!(is_usable(window, "worktrees-remove"), "no pass runs"));
    assert_eq!(ui.fake().worktree_folders(), ["a-1", "a-5"]);
}

/// A merged worktree the prune couldn't remove says why, though the list
/// after it has it merged as before.
#[test]
fn a_failed_prune_says_why() {
    let mut ui = open("worktree-prune-failed", vec![merged()]);
    ui.fake().fail_worktree_delete("a-5", "permission denied");
    ui.click("worktrees-remove");
    ui.wait_until("why it stayed", |window, _, _| {
        is_visible(window, "worktrees-kept")
    });
    assert_eq!(ui.fake().worktree_folders(), ["a-5"]);
}

/// Nor does one that a process works in go unexplained where only its
/// removal finds that, as on Windows.
#[test]
fn a_prune_that_finds_a_process_says_so() {
    let mut ui = open("worktree-prune-occupied", vec![merged()]);
    ui.fake().occupy_worktree("a-5");
    ui.click("worktrees-remove");
    ui.wait_until("why it stayed", |window, _, _| {
        is_visible(window, "worktrees-kept")
    });
    assert_eq!(ui.fake().worktree_folders(), ["a-5"]);
}

/// A prune reports a session's leftover folder as failed, though it only
/// removes worktrees: the page doesn't say that deleting it failed.
#[test]
fn a_prune_blames_no_folder_it_leaves_alone() {
    let mut ui = open(
        "worktree-prune-leftover",
        vec![merged(), leftover("a-1", 2)],
    );
    ui.click("worktrees-remove");
    ui.wait_for_daemon("the merged one gone", |fake| {
        fake.worktree_folders() == ["a-1"]
    });
    wait_idle(&mut ui);
    assert!(ui.label(row("a-1")).is_some(), "the leftover is listed");
    assert_eq!(reasons(&mut ui), 0);
}

/// An answer that comes while another machine's delete is being asked about
/// opens no dialog over that one, where a click meant for it would confirm
/// this. The first machine's page says why its folder stayed.
#[test]
fn a_late_change_doesnt_ask_over_another_machines_question() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    local.put_worktree_folder(None, on_branch(3, 4));
    remote.put_worktree_folder(None, detached());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        "worktree-two-machines",
        local.target(),
        Some(local),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            remote_sockets: vec![("workstation".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    scale_window(&mut ui, 100, TALL);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    ask(&mut ui, "worktree-delete-a-1");
    ui.fake().hold(Answers::WorktreeDeletes);
    confirm(&mut ui);
    ui.wait_for_daemon("the delete held", |fake| {
        fake.waiting(Answers::WorktreeDeletes) == 1
    });
    ui.fake().put_worktree_folder(None, edited(on_branch(4, 5)));

    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    ask(&mut ui, "worktree-delete-a-2");
    let about_the_other = asked(&mut ui);
    ui.fake().release(Answers::WorktreeDeletes);
    wait_answered(&mut ui);
    assert_eq!(asked(&mut ui), about_the_other);
    confirm(&mut ui);
    ui.wait_until("the other machine's gone", |_, _, _| {
        remote.worktree_folders().is_empty()
    });

    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "local");
    ui.wait_until("why the first stayed", |window, _, _| {
        is_visible(window, "worktrees-kept")
    });
    assert_eq!(ui.fake().worktree_folders(), ["a-1"]);
    assert_eq!(ui.fake().worktree_deletes().len(), 1);
}

/// The page on `workstation`, which holds the first folder and is asked to
/// delete it, and the computer that answers at its next address.
fn on_a_machine_that_moves(name: &'static str) -> (Harness, FakeDaemon, FakeDaemon) {
    let [local, old, new] = [(); 3].map(|()| FakeDaemon::start(Script::default()));
    let socket = |daemon: &FakeDaemon| match daemon.target() {
        DaemonTarget::Socket(socket) => socket,
        _ => panic!("a fake daemon listens on a socket"),
    };
    old.put_worktree_folder(None, on_branch(3, 4));
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            remote_sockets: vec![
                ("workstation".to_owned(), socket(&old)),
                ("elsewhere".to_owned(), socket(&new)),
            ],
            ..Machines::default()
        },
    );
    scale_window(&mut ui, 100, TALL);
    connected(&mut ui, &MachineId::remote("workstation"));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    ui.click("machine-picker-machine");
    click_menu_item(&mut ui, "workstation");
    ask(&mut ui, "worktree-delete-a-1");
    (ui, old, new)
}

/// Gives `workstation` its next address, where `new` answers.
fn move_machine(ui: &mut Harness, new: &FakeDaemon) {
    let hellos = new.hellos();
    ui.act(|_, cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.machines[0].reach = RemoteMachine::new("elsewhere").reach;
        settings.apply(cx);
    });
    ui.wait_until("the other computer connected", |_, _, _| {
        new.hellos() > hellos
    });
    connected(ui, &MachineId::remote("workstation"));
}

/// A delete confirmed after its machine got another address isn't sent to
/// the computer that answers there, though it has a folder just like the one
/// shown, and the page says so.
#[test]
fn a_delete_doesnt_follow_its_machine_to_another_address() {
    let (mut ui, old, new) = on_a_machine_that_moves("worktree-moved");
    new.put_worktree_folder(None, on_branch(3, 4));
    move_machine(&mut ui, &new);
    confirm(&mut ui);
    ui.wait_until("why it stayed", |window, _, _| {
        is_visible(window, "worktrees-kept")
    });
    let why = ui.label("worktrees-kept").expect("why it stayed");
    assert!(why.contains("Couldn't delete"), "{why}");
    for daemon in [&old, &new] {
        assert_eq!(daemon.worktree_deletes(), Vec::<Vec<_>>::new());
    }
}

/// A delete that a machine never answered before it got another address may
/// have happened: the page goes on saying so, though the computer that
/// answers there now lists no such folder.
#[test]
fn a_delete_unanswered_as_its_machine_moves_is_told() {
    let (mut ui, old, new) = on_a_machine_that_moves("worktree-moved-unanswered");
    new.put_worktree_folder(None, detached());
    old.hold(Answers::WorktreeDeletes);
    confirm(&mut ui);
    ui.wait_until("the delete held", |_, _, _| {
        old.waiting(Answers::WorktreeDeletes) == 1
    });
    move_machine(&mut ui, &new);
    ui.wait_until("the other computer's list", |window, _, _| {
        window.try_find(row("a-2")).is_some()
    });
    let told = ui.label("worktrees-kept").expect("what became of it");
    assert!(told.contains("Connection lost while deleting"), "{told}");
}

/// Waits until this machine's delete has answered and the app acted on it.
fn wait_answered(ui: &mut Harness) {
    ui.wait_until("the delete answered", |_, cx, app| {
        app.worktrees()
            .read(cx)
            .running(&MachineId::local())
            .is_none()
    });
    ui.settle();
}

/// Nor over a question of another page's that came late to this one, as
/// About's Stop… does once the daemon says what that cuts short.
#[test]
fn a_late_change_doesnt_ask_over_another_pages_question() {
    let mut ui = open("worktree-late-question", vec![on_branch(3, 4)]);
    ask(&mut ui, "worktree-delete-a-1");
    ui.fake().hold(Answers::WorktreeDeletes);
    confirm(&mut ui);
    ui.wait_for_daemon("the delete held", |fake| {
        fake.waiting(Answers::WorktreeDeletes) == 1
    });
    put(&ui, edited(on_branch(4, 5)));

    open_settings_page(&mut ui, "About");
    ui.fake().hold(Answers::Statuses);
    ui.click("about-stop-local");
    open_settings_page(&mut ui, "Worktrees");
    ui.fake().release(Answers::Statuses);
    wait_asked(&mut ui);
    ui.fake().release(Answers::WorktreeDeletes);
    wait_answered(&mut ui);
    assert_eq!(asked(&mut ui), said(&[]), "nothing asks over Stop");
    ui.click("confirm-cancel");
    configured::wait_gone(&mut ui, "confirm-cancel");
    assert_eq!(reasons(&mut ui), 1);
    assert_eq!(ui.fake().worktree_deletes().len(), 1);
}

/// Loses the connection as a crash does, under Settings and its dialogs.
fn lose_connection(ui: &mut Harness) {
    ui.fake().crash();
    ui.wait_until("the connection lost", |_, cx, app| {
        matches!(
            app.machine_status(&MachineId::local(), cx),
            Some(MachineStatus::Failed(_))
        )
    });
}

/// Connects again from the sidebar, and opens the page again.
fn reconnect(ui: &mut Harness) {
    close_dialogs(ui);
    configured::wait_gone(ui, "settings-view");
    ui.click("retry-local");
    connected(ui, &MachineId::local());
    open_settings(ui);
    open_settings_page(ui, "Worktrees");
    ui.wait_until("the folders listed", |window, _, _| {
        window.try_find(row("a-1")).is_some()
    });
    wait_idle(ui);
}

/// A delete confirmed after its machine disconnected asks nothing of the
/// daemon that comes back, and the page says that it didn't happen.
#[test]
fn a_delete_confirmed_while_disconnected_says_so() {
    let mut ui = open("worktree-disconnected", vec![on_branch(3, 4)]);
    ask(&mut ui, "worktree-delete-a-1");
    lose_connection(&mut ui);
    confirm(&mut ui);
    reconnect(&mut ui);
    assert_eq!(reasons(&mut ui), 1);
    assert_eq!(ui.fake().worktree_deletes(), Vec::<Vec<_>>::new());
}

/// A delete whose answer is lost with the connection says so of each folder
/// that is still there after it.
#[test]
fn a_delete_whose_answer_is_lost_says_so() {
    let mut ui = open("worktree-lost-answer", vec![on_branch(3, 4), detached()]);
    ui.click("worktree-tick-a-1");
    ui.click("worktree-tick-a-2");
    ask(&mut ui, "worktrees-delete");
    ui.fake().hold(Answers::WorktreeDeletes);
    confirm(&mut ui);
    ui.wait_for_daemon("the delete held", |fake| {
        fake.waiting(Answers::WorktreeDeletes) == 1
    });
    // As a daemon does that got to one of them.
    ui.fake().take_worktree_folder("a-2");
    lose_connection(&mut ui);
    reconnect(&mut ui);
    assert_eq!(reasons(&mut ui), 1);
    ui.shot("told");
}

/// What the daemon answered of a delete is told even if the app hears that
/// the connection went before the list that follows it fails.
#[test]
fn a_deletes_answer_outlasts_its_connection() {
    let mut ui = open("worktree-answer-kept", vec![leftover("b-1", 1)]);
    wait_idle(&mut ui);
    ui.fake().fail_worktree_delete("b-1", "permission denied");
    ui.fake().hold(Answers::WorktreeLists);
    ask(&mut ui, "worktree-delete-b-1");
    confirm(&mut ui);
    ui.wait_for_daemon("the list held", |fake| {
        fake.waiting(Answers::WorktreeLists) == 1
    });
    let worktrees = {
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).worktrees().clone())
    };
    let why = ui.cx.update(|cx| {
        worktrees.update(cx, |worktrees, cx| {
            let local = MachineId::local();
            worktrees.forget(&local, cx);
            let kept = worktrees.kept(&local);
            kept.map(|kept| match &kept.why {
                WhyKept::Failed(error) => error.clone(),
                _ => "another reason".to_owned(),
            })
            .collect::<Vec<_>>()
        })
    });
    assert_eq!(why, ["permission denied"]);
}

/// A worktree says why it can't be deleted, as for a merge under way in it,
/// in its row and once a delete is refused for it. One that only a prune
/// can't judge says so too, and can still be deleted.
#[test]
fn an_unfinished_merge_says_why_it_stays() {
    const MERGE: &str = "a merge is under way in it, which may hold commits or changes \
        nothing else has; finish or abort it first";
    const UNSEEN: &str = "rho cannot see which processes work in it";
    let unjudged = worktree(
        branch("a-3"),
        WorktreeVerdict::Failed {
            error: UNSEEN.to_owned(),
        },
    );
    let mut ui = open(
        "worktree-unfinished",
        vec![on_branch(3, 4), folder("a-3", 12, unjudged, loss(0, 0, 0))],
    );
    let unjudged = ui.label(row("a-3")).expect("its row");
    assert!(unjudged.contains(UNSEEN), "{unjudged}");
    assert!(ui.label("worktree-delete-a-3").is_some());

    ask(&mut ui, "worktree-delete-a-1");
    let why = WorktreeRefusal::Unreadable {
        error: MERGE.to_owned(),
    };
    put(&ui, refused(on_branch(3, 4), why));
    confirm(&mut ui);
    ui.wait_until("why it stayed", |window, _, _| {
        is_visible(window, "worktrees-kept")
    });
    wait_idle(&mut ui);
    let kept = ui.label("worktrees-kept").expect("why it stayed");
    assert!(kept.contains(MERGE), "{kept}");
    let merging = ui.label(row("a-1")).expect("its row");
    assert!(merging.contains(MERGE), "{merging}");
    assert!(ui.label("worktree-delete-a-1").is_none());
    shots(&mut ui, "merge");
}

/// Ticks survive a refresh, but not on a worktree that is gone or that can
/// no longer be deleted.
#[test]
fn a_tick_lasts_while_its_worktree_can_be_deleted() {
    let mut ui = open(
        "worktree-ticks",
        vec![on_branch(3, 4), detached(), committed(), in_use()],
    );
    for tick in [
        "worktree-tick-a-1",
        "worktree-tick-a-2",
        "worktree-tick-a-3",
    ] {
        ui.click(tick);
    }
    ui.fake().take_worktree_folder("a-2");
    put(&ui, refused(committed(), WorktreeRefusal::InUse));
    ui.click("worktrees-refresh");
    ui.wait_until("the list again", |window, _, _| {
        window.try_find(row("a-2")).is_none()
    });
    wait_idle(&mut ui);
    // One that can be deleted again comes back unticked.
    put(&ui, committed());
    ui.click("worktrees-refresh");
    ui.wait_until("it can be deleted again", |window, _, _| {
        is_visible(window, "worktree-tick-a-3")
    });
    wait_idle(&mut ui);
    let ticked = |ui: &mut Harness, id: &'static str| {
        let mut ticked = None;
        ui.act(|window, _| ticked = checked(window, id));
        ticked
    };
    assert_eq!(ticked(&mut ui, "worktree-tick-a-1"), Some(true));
    assert_eq!(ticked(&mut ui, "worktree-tick-a-3"), Some(false));

    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "narrow");
    ask(&mut ui, "worktree-delete-a-1");
    shots(&mut ui, "narrow-asked");
}

/// Settings → Worktrees lists the daemon's session worktrees with what a
/// prune would do with each; Remove prunes the merged one on the daemon,
/// which leaves the list, and keeps the rest. A daemon that only prunes
/// offers no delete.
#[test]
fn worktrees_prune_the_merged_ones() {
    let mut ui = Harness::start(
        "worktrees",
        Script {
            worktrees: WorktreeMethods::PruneOnly,
            ..Script::default()
        },
    );
    let main = || "main".to_owned();
    let fake = ui.fake();
    fake.add_session_worktree(
        Some("s1"),
        "rho/merged",
        WorktreeVerdict::Merged { base: main() },
    );
    fake.add_session_worktree(None, "rho/dirty", WorktreeVerdict::Dirty);
    fake.add_session_worktree(
        None,
        "rho/unmerged",
        WorktreeVerdict::Unmerged { base: main() },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Worktrees");
    let row = |name: &str| format!("worktree-/rho/worktrees/rho-{name}");
    ui.wait_until("the worktrees listed", |window, _, _| {
        ["merged", "dirty", "unmerged"]
            .into_iter()
            .all(|name| is_visible(window, row(name)))
    });
    // s1's worktree goes by its session's title; the others by branch.
    assert_eq!(
        ui.label(row("merged")).as_deref(),
        Some("first: Merged into main")
    );
    ui.act(|window, _| {
        let named = window.elements();
        let named = named.iter().filter_map(|element| element.label());
        let offers: Vec<_> = named
            .filter(|label| label.starts_with("Delete") || label.starts_with("Select"))
            .collect();
        assert_eq!(offers, Vec::<&str>::new());
    });
    ui.shot("listed");

    ui.click("worktrees-remove");
    ui.wait_until("the prune done", |window, _, _| {
        !is_visible(window, "worktrees-remove")
            && window.find("worktrees-refresh").disabled() != Some(true)
    });
    assert_eq!(ui.fake().worktree_folders(), ["rho-dirty", "rho-unmerged"]);
    ui.act(|window, _| {
        assert!(!is_visible(window, row("merged")), "the removed one leaves");
        assert!(is_visible(window, row("dirty")), "the kept ones stay");
    });
    ui.shot("pruned");
}
