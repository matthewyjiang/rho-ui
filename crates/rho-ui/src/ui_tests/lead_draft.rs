//! A lead's draft checks the projects its lead works in, in the project
//! window (`project_picker.rs`), on the machine the lead will run on.

use super::*;

/// A project row's element ID, as the picker names it.
fn project_row(machine: &MachineId, path: &Path) -> &'static str {
    format!("project-{machine}:{}", path.display()).leak()
}

/// The row of a lead's pick the draft's machine lacks.
#[cfg(unix)]
fn missing_row(machine: &MachineId, path: &Path) -> &'static str {
    format!("project-missing-{machine}:{}", path.display()).leak()
}

/// Folders named `names` in `dir`, made.
fn folders<const N: usize>(dir: &Path, names: [&str; N]) -> [PathBuf; N] {
    names.map(|name| {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).expect("a project folder");
        folder
    })
}

/// Whether the lead's draft's session is open on `machine`.
#[cfg(unix)]
fn draft_on(machine: MachineId) -> impl Fn(&Window, &App, &RhoApp) -> bool {
    move |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft
                .session_key()
                .is_some_and(|key| key.machine == machine)
        })
    }
}

/// Opens the lead's draft's project window, unless it is open: from the
/// title bar's projects, or with none picked, the page's way out.
#[cfg(unix)]
fn show_window(ui: &mut Harness) {
    let shown = ui.cx.update_window(ui.window, |_, window, _| {
        (
            is_visible(window, "project-picker"),
            is_visible(window, "title-project"),
        )
    });
    match shown.expect("window is open") {
        (true, _) => {}
        (false, true) => ui.click("title-project"),
        (false, false) => ui.click("draft-pick-project"),
    }
    ui.wait_until("the project window", |window, _, _| {
        is_visible(window, "project-picker")
    });
}

/// Puts the keyboard in the lead's draft's composer.
fn focus_composer(ui: &mut Harness) {
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let draft = app.read(cx).draft().expect("the lead's draft");
        let composer = draft.read(cx).composer_focus_handle(cx);
        window.focus(&composer, cx);
    });
}

/// New lead opens the project window, where the lead's draft checks
/// projects by click and by keyboard, and unchecks one; its title bar
/// names the checks as they change, and its page asks about them. The
/// picks stay off the draft's own session, which is not the lead's. The
/// lead the first message starts reaches them from its first turn, and
/// its title bar and sidebar row name them, badges stacked; its title
/// bar's popover lists them by name, as the window does.
#[test]
fn a_leads_draft_checks_its_projects_in_the_window() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let code = tempfile::tempdir().expect("a projects folder");
    let [rho_ui, rho, petal, lunar] = folders(code.path(), ["rho-ui", "rho", "petal", "lunar-sim"]);
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        projects: Projects::of([&rho_ui, &rho, &petal, &lunar]),
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("lead-projects", daemon.target(), Some(daemon), machines);
    let here = MachineId::local();
    let [rho_ui_row, rho_row, petal_row, lunar_row] =
        [&rho_ui, &rho, &petal, &lunar].map(|path| project_row(&here, path));
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));

    ui.fake().hold(Answers::Attaches);
    ui.choose_new("Lead");
    let rows = [rho_ui_row, rho_row, petal_row, lunar_row];
    ui.wait_until(
        "the lead's draft, its projects unchecked in the window",
        move |window, cx, app| {
            app.draft()
                .is_some_and(|draft| draft.read(cx).session_key().is_some())
                && is_visible(window, "project-picker")
                && rows.iter().all(|&row| checked(window, row) == Some(false))
        },
    );
    ui.cx.advance_clock(Duration::from_millis(300));
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "project-none"),
            "a lead has no No project"
        );
        assert_eq!(window.try_find("title-project-names").map(|_| ()), None);
    });
    super::shots(&mut ui, "none");

    check_by_search(&mut ui, lunar_row, rho_row);
    ui.wait_until("lunar-sim named", move |window, _, _| {
        window
            .try_find("title-project-names")
            .is_some_and(|names| names.label() == Some("lunar-sim"))
    });
    ui.shot("one");

    ui.click(rho_ui_row);
    ui.click(rho_row);
    ui.click(petal_row);
    let four = [lunar_row, rho_ui_row, rho_row, petal_row];
    ui.wait_until("four checked", move |window, _, _| {
        four.iter().all(|&row| checked(window, row) == Some(true))
    });
    super::shots(&mut ui, "several");

    ui.click(petal_row);
    ui.click(lunar_row);
    ui.wait_until("petal and lunar-sim unchecked", move |window, _, _| {
        checked(window, petal_row) == Some(false) && checked(window, lunar_row) == Some(false)
    });
    clear_and_check(&mut ui, [rho_ui_row, rho_row]);
    assert_eq!(ui.fake().added_dirs("new-1"), Some(Vec::new()));

    super::close_project_window(&mut ui);
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build in rho-ui and rho?")
    );
    focus_composer(&mut ui);
    ui.type_in("Fix the parser!");
    super::shots(&mut ui, "page");
    ui.act(|window, cx| window.press("enter", cx));
    ui.cx.update(|cx| {
        let draft = ui.app.read(cx).draft().expect("the lead's draft");
        assert!(draft.read(cx).waits_to_send(), "wait for the draft replay");
    });
    ui.fake().release(Answers::Attaches);
    let picked = vec![rho, rho_ui];
    ui.wait_for_session("the lead, reaching the projects", |session| {
        session.id().as_str() == "new-2" && session.added_dirs() == picked
    });
    assert_eq!(ui.fake().added_dirs("new-2"), Some(picked));

    let named = "rho + rho-ui";
    ui.wait_until("the lead's row names its projects", |window, _, _| {
        window
            .try_find("session-local-new-2-project-names")
            .is_some_and(|names| names.label() == Some(named))
    });
    assert_eq!(ui.label("title-project-names").as_deref(), Some(named));
    ui.wait_until("the lead's turn shows", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.fake().prompts("new-2"), 1);
    ui.click("toggle-settled");
    ui.shot("projects");
    badges_fan_apart(&mut ui);

    open_from_menu(&mut ui, "2 projects");
    ui.wait_until("the popover lists them", |window, _, _| {
        is_visible(window, "added-dir-1")
    });
    ui.shot("popover");
    let name =
        |label: Option<String>| label.and_then(|label| Some(label.split_once(", ")?.0.to_owned()));
    let listed = [ui.label("added-dir-0"), ui.label("added-dir-1")].map(name);
    assert_eq!(listed, [Some("rho".into()), Some("rho-ui".into())]);
}

/// What [`check_by_search`] searches for. The search matches paths too,
/// and a temp folder's random name may hold any letters, but no dash.
const SEARCH: &str = "lunar-sim";

/// With the keyboard in the window's search, where it opens, Space checks
/// `lunar_row`, the row it is on, and the search stays, hiding `rho_row`;
/// then the search is cleared.
fn check_by_search(ui: &mut Harness, lunar_row: &'static str, rho_row: &'static str) {
    ui.act(|window, cx| window.input(SEARCH, cx));
    ui.wait_until("lunar-sim selected", move |_, cx, app| {
        selected_project(cx, app).as_deref() == Some(lunar_row)
    });
    ui.act(|window, cx| window.press("space", cx));
    ui.wait_until(
        "lunar-sim checked, the search still on",
        move |window, _, _| {
            checked(window, lunar_row) == Some(true) && !is_visible(window, rho_row)
        },
    );
    ui.shot("search");
    ui.act(|window, cx| {
        for _ in SEARCH.chars() {
            window.press("backspace", cx);
        }
    });
    ui.wait_until("the whole list again", move |window, _, _| {
        is_visible(window, rho_row)
    });
}

/// Clear unchecks `rows`, the projects checked, and the title bar names
/// none; then they are checked again, in order.
fn clear_and_check(ui: &mut Harness, rows: [&'static str; 2]) {
    ui.click("lead-picks-clear");
    ui.wait_until("none checked", move |window, _, _| {
        rows.iter().all(|&row| checked(window, row) == Some(false))
            && window.try_find("title-project-names").is_none()
            && !is_visible(window, "lead-picks-clear")
    });
    for row in rows {
        ui.click(row);
    }
    ui.wait_until("both checked again", move |window, _, _| {
        rows.iter().all(|&row| checked(window, row) == Some(true))
    });
}

/// Hovered, the title bar's stacked project badges fan apart.
fn badges_fan_apart(ui: &mut Harness) {
    let width = |ui: &mut Harness| {
        let stack = ui.cx.update_window(ui.window, |_, window, _| {
            window.find("title-projects").bounds()
        });
        stack.expect("window is open")
    };
    let stacked = width(ui);
    ui.act(|window, cx| window.pointer_move(stacked.center(), None, cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("projects-fanned");
    let fanned = width(ui);
    assert!(
        fanned.size.width > stacked.size.width,
        "hovered, the badges fan apart"
    );
}

/// A remote machine reached over a fake sshd, whose home is `home`, with
/// its own fake daemon.
#[cfg(unix)]
struct Remote {
    home: tempfile::TempDir,
    /// Kept running for as long as the machine is.
    daemon: FakeDaemon,
    sshd: rho_ui_core::fake_sshd::FakeSshd,
}

#[cfg(unix)]
impl Remote {
    fn start() -> Self {
        let home = tempfile::tempdir().expect("a remote home");
        let daemon = FakeDaemon::start(Script::default());
        daemon.set_home(home.path());
        daemon.set_rho_home(&home.path().join(".rho"));
        std::fs::create_dir_all(home.path().join(".local/bin")).expect("~/.local/bin");
        write_program(
            &home.path().join(".local/bin/rho"),
            &format!(
                "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
                daemon.socket().display()
            ),
        );
        let sshd = rho_ui_core::fake_sshd::FakeSshd::start(home.path());
        Self { home, daemon, sshd }
    }
}

/// Opens the app on this machine, Workstation and gpu-box, with
/// `projects`, and waits for both remote machines to connect.
#[cfg(unix)]
fn open_on_three_machines(
    projects: Projects,
    rho_home: &Path,
    workstation: &Remote,
    gpu: &Remote,
) -> Harness {
    let mut settings = Settings::default();
    let mut ws = RemoteMachine::new("workstation");
    ws.label = "Workstation".to_owned();
    settings.machines = vec![ws, RemoteMachine::new("gpu-box")];
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "lead-machines",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_ssh: vec![
                ("workstation".to_owned(), workstation.sshd.target()),
                ("gpu-box".to_owned(), gpu.sshd.target()),
            ],
            rho_home: Some(rho_home.to_path_buf()),
            ..Machines::default()
        },
    );
    ui.wait_until("both machines connected", |_, cx, app| {
        ["workstation", "gpu-box"].iter().all(|host| {
            matches!(
                app.machine_status(&MachineId::remote(host), cx),
                Some(MachineStatus::Ready { .. })
            )
        })
    });
    ui
}

/// Chooses the page's machine menu's `item`, closing the project window
/// first.
#[cfg(unix)]
fn choose_machine(ui: &mut Harness, item: &'static str) {
    super::close_project_window(ui);
    ui.click("project-machine");
    ui.wait_until("the machine menu", move |window, _, _| {
        is_visible(window, item)
    });
    ui.click(item);
}

/// Switching a lead's draft to another machine moves its session there
/// and each pick to its project's checkout on it; a pick it lacks stays
/// checked in amber and the lead doesn't get it. The machine menu says
/// how many picks each machine holds. Back on the first machine, the
/// pick is whole again. A machine with none of the projects says so.
/// Unix only: the fake sshd runs this machine's `sh`.
#[cfg(unix)]
#[test]
fn a_leads_picks_follow_its_machine() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let code = tempfile::tempdir().expect("this machine's projects");
    let [rho_ui, rho, petal, lunar] = folders(code.path(), ["rho-ui", "rho", "petal", "lunar-sim"]);
    for (dir, name) in [(&petal, "petal"), (&lunar, "lunar-sim")] {
        crate::local::test::git(dir, &["init", "-q", "-b", "main"]);
        let origin = format!("https://github.com/rho/{name}.git");
        crate::local::test::git(dir, &["remote", "add", "origin", &origin]);
    }
    let (workstation, gpu) = (Remote::start(), Remote::start());
    let [ws_rho_ui, ws_rho] = folders(&workstation.home.path().join("srv"), ["rho-ui", "rho"]);
    let (here, there, gpu_id) = (
        MachineId::local(),
        MachineId::remote("workstation"),
        MachineId::remote("gpu-box"),
    );
    let mut projects = Projects::of([&rho_ui, &rho, &petal, &lunar]);
    projects.add(Place::new(there.clone(), &ws_rho_ui));
    projects.add(Place::new(there.clone(), &ws_rho));
    let mut ui = open_on_three_machines(projects, rho_home.path(), &workstation, &gpu);

    ui.choose_new("Lead");
    ui.wait_until("the lead's draft here", draft_on(here.clone()));
    let (petal_here, rho_ui_here) = (project_row(&here, &petal), project_row(&here, &rho_ui));
    show_window(&mut ui);
    ui.click(petal_here);
    ui.click(rho_ui_here);
    let both = [petal_here, rho_ui_here];
    ui.wait_until("petal and rho-ui checked", move |window, _, _| {
        both.iter().all(|&row| checked(window, row) == Some(true))
    });
    super::close_project_window(&mut ui);
    ui.click("project-machine");
    ui.wait_until("the machine menu", |window, _, _| {
        is_visible(window, "machine-workstation") && is_visible(window, "machine-gpu-box")
    });
    ui.shot("menu");

    // On the workstation, rho-ui moves to its checkout there; petal, which
    // it lacks, stays checked in amber.
    ui.click("machine-workstation");
    let (moved_rho_ui, petal_missing) =
        (project_row(&there, &ws_rho_ui), missing_row(&here, &petal));
    ui.wait_until("the draft there", draft_on(there.clone()));
    show_window(&mut ui);
    let (moved, flagged) = (moved_rho_ui, petal_missing);
    ui.wait_until("rho-ui there, and petal flagged", move |window, _, _| {
        checked(window, moved) == Some(true)
            && checked(window, flagged) == Some(true)
            && is_visible(window, "lead-missing")
    });
    assert_eq!(ui.label("title-project-names").as_deref(), Some("rho-ui"));
    ui.cx.advance_clock(Duration::from_millis(300));
    super::shots(&mut ui, "switched");

    // Back here, both are as picked.
    choose_machine(&mut ui, "machine-local");
    ui.wait_until("the draft here again", draft_on(here.clone()));
    show_window(&mut ui);
    let whole = petal_here;
    ui.wait_until("petal whole again", move |window, _, _| {
        checked(window, whole) == Some(true) && !is_visible(window, "lead-missing")
    });

    // gpu-box has none of the projects: both picks are missing there, and
    // a missing pick's row unchecks it.
    choose_machine(&mut ui, "machine-gpu-box");
    ui.wait_until("the draft on gpu-box", draft_on(gpu_id));
    show_window(&mut ui);
    let rho_ui_missing = missing_row(&here, &rho_ui);
    let gone = rho_ui_missing;
    ui.wait_until("gpu-box, with none of the projects", move |window, _, _| {
        is_visible(window, "project-none-here") && checked(window, gone) == Some(true)
    });
    ui.click(rho_ui_missing);
    let (gone, flagged) = (rho_ui_missing, petal_missing);
    ui.wait_until("rho-ui unchecked", move |window, _, _| {
        !is_visible(window, gone) && checked(window, flagged) == Some(true)
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    super::shots(&mut ui, "empty");

    send_on_workstation(
        &mut ui,
        &there,
        [moved_rho_ui, project_row(&there, &ws_rho)],
    );
    let picked = vec![ws_rho, ws_rho_ui];
    ui.wait_for_session("the lead on the workstation", |session| {
        session.added_dirs() == picked
    });
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let lead = app.read(cx).active_session().expect("the lead's view");
        assert_eq!(lead.read(cx).key().machine, there);
    });
    ui.wait_until("the lead's turn shows", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(
        ui.label("title-project-names").as_deref(),
        Some("rho + rho-ui")
    );
    ui.shot("started");
}

/// Back on the workstation, `rows`, its checkouts of rho-ui and rho, are
/// unchecked; checked, the draft is sent with petal still missing.
#[cfg(unix)]
fn send_on_workstation(ui: &mut Harness, there: &MachineId, rows: [&'static str; 2]) {
    choose_machine(ui, "machine-workstation");
    ui.wait_until("the draft there", draft_on(there.clone()));
    show_window(ui);
    ui.wait_until(
        "the workstation's projects, unchecked",
        move |window, _, _| rows.iter().all(|&row| checked(window, row) == Some(false)),
    );
    for row in rows {
        ui.click(row);
    }
    ui.wait_until("both checked", move |window, _, _| {
        rows.iter().all(|&row| checked(window, row) == Some(true))
    });
    super::close_project_window(ui);
    focus_composer(ui);
    ui.send("Fix the parser!");
}

/// Unchecking a missing project while Git runs must survive its arrival.
#[cfg(unix)]
#[test]
fn a_lead_can_uncheck_a_project_while_cloning_it() {
    let tmp = tempfile::tempdir().unwrap();
    let [local, origin] = folders(tmp.path(), ["checkout", "widgets"]);
    for folder in [&local, &origin] {
        crate::local::test::git(folder, &["init", "-q", "-b", "main"]);
    }
    let url = format!("file://{}", origin.display());
    crate::local::test::git(&local, &["remote", "add", "origin", &url]);
    let remote = Remote::start();
    remote.daemon.hold(Answers::Clones);
    let gpu = Remote::start();
    let mut ui = open_on_three_machines(Projects::of([&local]), tmp.path(), &remote, &gpu);
    ui.choose_new("Lead");
    ui.wait_until("new lead", draft_on(MachineId::local()));
    show_window(&mut ui);
    let row = project_row(&MachineId::local(), &local);
    ui.wait_until("Git remote", |w, _, _| {
        label_of(w, row).is_some_and(|s| s.ends_with("widgets"))
    });
    ui.click(row);
    choose_machine(&mut ui, "machine-workstation");
    let machine = MachineId::remote("workstation");
    ui.wait_until("missing project", |w, _, _| {
        is_visible(w, "lead-missing-clone")
    });
    ui.click("lead-missing-clone");
    ui.wait_until("clone started", |_, _, _| {
        remote.daemon.waiting(Answers::Clones) == 1
    });
    ui.click("lead-missing-uncheck");
    ui.wait_until("unchecked", |w, _, _| !is_visible(w, "lead-missing"));
    remote.daemon.release(Answers::Clones);
    // The daemon answers with the real path, and macOS keeps its temporary
    // folders behind a symlink.
    let home = rho_ui_core::platform::canonicalize(remote.home.path()).unwrap();
    let root = home.join(".rho/projects/widgets");
    ui.wait_until("clone finished", |_, cx, app| {
        app.projects(cx)
            .contains(&Place::new(machine.clone(), &root))
    });
    show_window(&mut ui);
    let cloned = project_row(&machine, &root);
    ui.wait_until("listed", |w, _, _| is_visible(w, cloned));
    ui.act(|w, _| assert_eq!(checked(w, cloned), Some(false)));
}
