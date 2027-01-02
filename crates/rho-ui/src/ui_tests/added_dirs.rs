//! A session's extra folders, which the title bar's ⋯ menu opens: adding the
//! user's projects and any other folder, and taking them out again.

use super::*;

/// Whether the popover lists the folder `name` with a × to click.
fn removes(window: &Window, name: &str) -> bool {
    (window.find_all_by_label(&format!("Remove {name}")).iter())
        .any(|button| button.disabled() != Some(true))
}

fn adds(window: &Window, name: &str) -> bool {
    !window.find_all_by_label(&format!("Add {name}")).is_empty()
}

/// The user's projects are added with a click, or by typing in the filter
/// and Enter, and × takes one out again, which the list then offers. One
/// the daemon refuses says why and stays offered. Browse… adds a folder
/// that is no project, and the popover comes back with it.
#[test]
fn extra_folders_are_added_and_removed_from_the_title_bar() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let dir = platform::canonicalize(dir.path()).expect("it resolves");
    let projects =
        ["docs", "lunar-sim", "nsh", "petal", "rho"].map(|name| dir.join("code").join(name));
    let runs = dir.join("data").join("contact-runs");
    for folder in projects.iter().chain([&runs]) {
        std::fs::create_dir_all(folder).expect("a folder");
    }
    let [docs, .., petal, rho] = &projects;
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("plain", Path::new("/srv/rho-ui"), "Quiet the question card");
    keep(&daemon, &["plain"]);
    let mut ui = Harness::open(
        "added-dirs",
        daemon.target(),
        Some(daemon),
        Projects::of(projects.clone()),
    );
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-plain")
    });
    ui.click("session-local-plain");
    ui.wait_for_daemon("it attached", |daemon| daemon.followers("plain") == 1);
    open_from_menu(&mut ui, "Extra folders…");
    ui.wait_until("the projects", |window, _, _| adds(window, "rho"));
    ui.shot("none");

    ui.act(|window, cx| window.input("zzz", cx));
    ui.wait_until("no project matches", |window, _, _| {
        !is_visible(window, "add-project-0")
    });
    ui.shot("no-match");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("RHO", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("rho added", |session| session.added_dirs() == [rho.clone()]);
    ui.wait_until("it moved up, the filter cleared", |window, _, _| {
        removes(window, "rho") && !adds(window, "rho") && adds(window, "petal")
    });

    ui.click("added-dirs-browse");
    ui.wait_until("the folder chooser", |window, _, _| {
        is_visible(window, "folder-add") && !is_visible(window, "added-dirs-browse")
    });
    ui.act(|window, cx| window.input(&format!("{}/", runs.display()), cx));
    let shown = runs.display().to_string();
    ui.wait_until("the folder typed", |window, _, _| {
        window
            .try_find("folder-adds")
            .is_some_and(|adds| adds.label() == Some(shown.as_str()))
    });
    ui.shot("browse");
    ui.click("folder-add");
    let mut both = vec![rho.clone(), runs.clone()];
    both.sort();
    ui.wait_for_session("the folder added", |session| session.added_dirs() == both);
    ui.wait_until("the popover lists it", |window, _, _| {
        removes(window, "contact-runs")
    });
    shots(&mut ui, "both");
    let mut whole = Size::default();
    ui.act(|window, _| whole = window.viewport_size());
    scale_window(&mut ui, 150, (whole.width.into(), whole.height.into()));
    ui.shot("150");
    scale_window(&mut ui, 100, (390., 844.));
    ui.act(|window, _| {
        let tall = |id| bounds(window, id).expect("it is drawn").size.height;
        assert_eq!(tall("added-dir-0"), tall("add-project-0"), "rows alike");
    });
    ui.shot("phone");
    scale_window(&mut ui, 100, (whole.width.into(), whole.height.into()));

    std::fs::remove_dir(petal).expect("petal is gone");
    click_label(&mut ui, "Add petal");
    ui.wait_until("why it can't be added", |window, _, _| {
        is_visible(window, "added-dirs-error") && adds(window, "petal")
    });
    ui.shot("refused");

    click_label(&mut ui, "Remove rho");
    ui.wait_for_session("rho removed", |session| {
        session.added_dirs() == [runs.clone()]
    });
    ui.wait_until("it is offered again", |window, _, _| {
        adds(window, "rho") && !is_visible(window, "added-dirs-error")
    });

    // By keyboard: Shift+Tab from the filter to the last ×, and Enter. The
    // keyboard is then in the filter again.
    ui.act(|window, cx| {
        window.press("shift-tab", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the folder removed", |session| {
        session.added_dirs().is_empty()
    });
    ui.act(|window, cx| window.input("docs", cx));
    ui.wait_until("the filter has the keyboard", |window, _, _| {
        adds(window, "docs") && !adds(window, "nsh")
    });
    assert!(docs.is_dir() && rho.is_dir(), "nothing is deleted");
}

/// With no project to add, the popover has Browse… and no filter, and the
/// keyboard goes there from a × it pressed. Two folders of one name have
/// buttons that say which is which.
#[test]
fn folders_of_one_name_are_told_apart_and_removing_one_keeps_the_keyboard() {
    let folders = ["/personal/app", "/work/app"].map(PathBuf::from);
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_lead("lead", Path::new("/leads/app"), "Ship it", &folders);
    keep(&daemon, &["lead"]);
    let mut ui = Harness::open(
        "added-dirs-alike",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.wait_until("the lead", |window, _, _| {
        is_visible(window, "session-local-lead")
    });
    ui.click("session-local-lead");
    ui.wait_for_daemon("it attached", |daemon| daemon.followers("lead") == 1);
    open_from_menu(&mut ui, "Projects…");
    ui.wait_until("both, told apart", |window, _, _| {
        removes(window, "app, /personal") && removes(window, "app, /work")
    });
    ui.shot("none-to-add");

    ui.act(|window, cx| {
        window.press("tab", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the first removed", |session| {
        session.added_dirs() == [PathBuf::from("/work/app")]
    });
    ui.wait_until("one left", |window, _, _| removes(window, "app"));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("Browse… has the keyboard", |window, _, _| {
        is_visible(window, "folder-add")
    });
}
