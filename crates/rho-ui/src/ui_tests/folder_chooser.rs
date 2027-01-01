//! Choose folder… in Add a project opens rho-ui's folder chooser (`folder_chooser.rs`), on
//! this machine and on a remote one, reached over the fake sshd, and adds
//! the folder chosen's project. The remote machine's tests and the
//! unreadable folder are Unix only: the fake sshd runs this machine's
//! `sh`, and Unix permissions make the folder.

#[cfg(unix)]
use rho_ui_core::fake_sshd::FakeSshd;

use super::*;

/// What the footer says Add adds, as its full path.
fn adds(window: &Window) -> Option<String> {
    window
        .try_find("folder-adds")
        .filter(gpui_kit::test::ElementSnapshot::visible)
        .and_then(|adds| adds.label().map(str::to_owned))
}

/// Whether the footer says Add adds `path`.
fn adds_path(path: &Path) -> impl Fn(&Window, &App, &RhoApp) -> bool {
    let path = path.display().to_string();
    move |window, _, _| adds(window).as_deref() == Some(path.as_str())
}

fn row(path: &Path) -> SharedString {
    format!("folder-row:{}", path.display()).into()
}

/// What the row of `path` reads: its name, then its badges.
fn row_label(window: &Window, path: &Path) -> Option<String> {
    window
        .try_find(row(path))
        .and_then(|row| row.label().map(str::to_owned))
}

/// A folder no one can read, until the test ends, so its temporary
/// directory can be removed however the test ends.
#[cfg(unix)]
struct Locked(PathBuf);

#[cfg(unix)]
impl Locked {
    fn new(folder: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        Self(folder)
    }

    /// Whether it is unreadable: root reads any folder.
    fn unreadable(&self) -> bool {
        std::fs::read_dir(&self.0).is_err()
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;

        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// Goes into `denied` from the folder it is in, and out again by Go up:
/// it says why it can't be read, and offers nothing to add.
#[cfg(unix)]
fn unreadable(ui: &mut Harness, denied: &Locked) {
    ui.act(|window, cx| window.input("denied/", cx));
    if !denied.unreadable() {
        ui.act(|window, cx| window.press(key("alt-up", "cmd-up"), cx));
        return;
    }
    ui.wait_until("why denied can't be read", |window, _, _| {
        is_visible(window, "folder-unread") && adds(window).as_deref() == Some("")
    });
    ui.act(|window, _| {
        let add = window.try_find("folder-add").expect("Add");
        assert_eq!(add.disabled(), Some(true), "nothing to add");
    });
    ui.shot("unreadable");
    ui.click("folder-up");
}

/// Pastes `path`, its name in capitals, with a line break, a space in the
/// path bar, at its end: it is no part of the folder's name, though the name
/// of `longer`, beside it, goes on with a space and a `c`. Leaves the path
/// bar empty.
fn paste_a_path(ui: &mut Harness, path: &Path, longer: &Path) {
    let name = path.file_name().expect("a name").to_ascii_uppercase();
    let pasted = format!("{}\n", path.with_file_name(name).display());
    ui.act(|window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(pasted));
        window.press("secondary-v", cx);
    });
    ui.wait_until("the pasted folder", adds_path(path));
    ui.act(|window, cx| window.input("c", cx));
    ui.wait_until("the longer name, typed on", adds_path(longer));
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
}

/// Enter on the Up button presses it, and opens no folder in `shown`. Goes
/// back there.
fn enter_on_up(ui: &mut Harness, shown: &Path) {
    super::agents_tab::tab_to(ui, "folder-up");
    ui.act(|window, cx| window.press("enter", cx));
    let around = shown.parent().expect("a folder around it");
    ui.wait_until("up in the folder around", adds_path(around));
    ui.act(|window, cx| window.press(key("alt-left", "cmd-["), cx));
    ui.wait_until("back from it", adds_path(shown));
}

/// A narrow window with a mouse has keys to press, unlike a phone.
fn keeps_its_keys_when_narrow(ui: &mut Harness) {
    let mut whole = Size::default();
    ui.act(|window, _| whole = window.viewport_size());
    scale_window(ui, 100, (700., 800.));
    ui.shot("narrow");
    ui.act(|window, _| assert!(is_visible(window, "folder-keys")));
    scale_window(ui, 100, (whole.width.into(), whole.height.into()));
}

/// The app's projects' folders, on any machine.
fn added(ui: &mut Harness) -> Vec<Place> {
    ui.cx.update(|cx| ui.app.read(cx).projects(cx))
}

/// Checks the chooser closed, once Kit's dialog has faded out on the
/// harness's clock, or at once with reduced motion.
fn assert_closed(ui: &mut Harness) {
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    ui.act(|window, _| assert!(!is_visible(window, "folder-add"), "the chooser closed"));
}

/// Opens the folder chooser from a new draft's Add a project…, and lets
/// Kit's dialog fade in, if it animates, on the harness's clock, past a remote read's
/// debounce ([`crate::folders::REMOTE_PAUSE`]) too.
fn open_chooser(ui: &mut Harness) {
    ui.click("project-add");
    ui.click("choose-project-folder");
    ui.wait_until("the folder chooser", |window, _, _| {
        is_visible(window, "folder-add")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// Waits for `ready`, moving the app's clock on a remote read's pause
/// ([`crate::folders::REMOTE_PAUSE`]) at a time.
#[cfg(unix)]
fn remote_until(ui: &mut Harness, what: &str, ready: impl Fn(&Window, &App, &RhoApp) -> bool) {
    super::advance_until(ui, crate::folders::REMOTE_PAUSE, what, |ui| {
        let app = ui.app.clone();
        ui.cx
            .update_window(ui.window, |_, window, cx| ready(window, cx, app.read(cx)))
            .expect("window is open")
    });
}

/// On this machine, the chooser opens in the folder its projects are in,
/// with hidden folders left out and git checkouts and projects marked. A
/// name typed and Tab go into the one folder it starts, and Back and
/// Forward go between the folders shown; a typed path goes where it
/// leads, and the path bar's "…" menu to the folders it leaves out. On
/// Unix, a folder that can't be read says so, can't be added, and Go up
/// leaves it. Enter goes into the selected folder, and with none selected,
/// Ctrl+Enter adds the folder shown and moves the draft there. With
/// reduced motion, as on Windows with its animation effects off, Kit drops
/// the dialog, and the chooser with it, the moment it closes.
#[test]
fn the_folder_chooser_adds_a_project_on_this_machine() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let dir = platform::canonicalize(dir.path()).expect("it resolves");
    let code = dir.join("code");
    std::fs::create_dir_all(&code).expect("code");
    let git = |args: &[&str]| crate::local::test::git(&code, args);
    git(&["init", "-q", "-b", "main", "app"]);
    git(&["init", "-q", "-b", "feat", "lib"]);
    let (app, lib, notes) = (code.join("app"), code.join("lib"), code.join("notes"));
    // By name, as a Windows path joins `/` as typed.
    let d = ["a", "b", "c", "d"]
        .iter()
        .fold(code.clone(), |at, name| at.join(name));
    let (work, work_copy) = (code.join("work"), code.join("work copy"));
    for folder in [
        notes.join("deep"),
        work.clone(),
        work_copy.clone(),
        code.join(".hidden"),
        d.clone(),
    ] {
        std::fs::create_dir_all(folder).expect("a folder");
    }
    #[cfg(unix)]
    let denied = Locked::new(code.join("denied"));

    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "folder-chooser-here",
        daemon.target(),
        Some(daemon),
        Projects::of([app.clone()]),
    );
    ui.wait_until("the sidebar", |window, _, _| {
        is_visible(window, "new-session")
    });
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.act(|window, cx| window.press("secondary-shift-n", cx));
    open_chooser(&mut ui);
    let listed = [row(&app), row(&lib), row(&notes)];
    let hidden = row(&code.join(".hidden"));
    ui.wait_until(
        "code's folders, the hidden one left out",
        move |window, _, _| {
            listed.iter().all(|id| is_visible(window, id.clone()))
                && !is_visible(window, hidden.clone())
        },
    );
    ui.wait_until("Add adds the folder shown", adds_path(&code));
    ui.act(|window, _| {
        assert_eq!(
            row_label(window, &app).as_deref(),
            Some("app, added, git · main")
        );
        assert_eq!(row_label(window, &lib).as_deref(), Some("lib, git · feat"));
        assert_eq!(row_label(window, &notes).as_deref(), Some("notes"));
    });
    ui.shot("here");
    keeps_its_keys_when_narrow(&mut ui);

    paste_a_path(&mut ui, &work, &work_copy);
    ui.wait_until("code again", adds_path(&code));
    enter_on_up(&mut ui, &code);

    // `no` and Tab go into notes.
    ui.act(|window, cx| window.input("no", cx));
    ui.wait_until("notes, selected", adds_path(&notes));
    ui.shot("typed");
    ui.act(|window, cx| window.press("tab", cx));
    let (deep, adds_notes) = (row(&notes.join("deep")), adds_path(&notes));
    ui.wait_until("inside notes", move |window, cx, app| {
        is_visible(window, deep.clone()) && adds_notes(window, cx, app)
    });
    ui.shot("completed");
    ui.act(|window, cx| window.press(key("alt-left", "cmd-["), cx));
    ui.wait_until("back in code", adds_path(&code));
    ui.act(|window, cx| window.press(key("alt-right", "cmd-]"), cx));
    ui.wait_until("forward in notes", adds_path(&notes));

    // A path typed from notes goes up and down to d, deep enough that the
    // path bar leaves code out, behind "…".
    ui.act(|window, cx| window.input("../a/b/c/d/", cx));
    ui.wait_until("inside d", adds_path(&d));
    ui.click("folder-crumbs-hidden");
    click_menu_item(&mut ui, "code");
    ui.wait_until("back up in code", adds_path(&code));
    // A click on the folder shown's segment, which goes nowhere, leaves
    // the keyboard in the path bar, for what is typed next.
    let crumbs = ui.bounds_of("folder-crumbs");
    let end = gpui_kit::point(crumbs.size.width - px(4.), px(8.));
    ui.act(|window, cx| window.click_at("folder-crumbs", end, cx));

    // On Unix, into the unreadable folder, which Go up leaves.
    #[cfg(unix)]
    unreadable(&mut ui, &denied);

    // Up in code, `l` selects lib, Enter goes into it, and with nothing
    // selected there, Ctrl+Enter adds it.
    ui.wait_until("up in code", adds_path(&code));
    ui.act(|window, cx| window.input("l", cx));
    ui.wait_until("lib, selected", adds_path(&lib));
    let (lib_row, adds_lib) = (row(&lib), adds_path(&lib));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("inside lib", move |window, cx, app| {
        !is_visible(window, lib_row.clone()) && adds_lib(window, cx, app)
    });
    ui.act(|window, cx| window.press("secondary-enter", cx));
    let picked = Place::local(&lib);
    ui.wait_until("the draft in lib", move |_, cx, app| {
        app.draft()
            .is_some_and(|draft| *draft.read(cx).cwd() == picked)
    });
    assert_closed(&mut ui);
    assert_eq!(added(&mut ui), [Place::local(&app), Place::local(&lib)]);
}

/// box, a remote machine reached over the fake sshd, with a new draft
/// there, and the folders in `code` in its home: `api`, its project, and
/// `web`, git checkouts on `main` and `dev`, `notes`, and `extra`.
#[cfg(unix)]
struct OnBox {
    ui: Harness,
    there: MachineId,
    code: PathBuf,
    /// box's daemon.
    daemon: FakeDaemon,
    _sshd: FakeSshd,
    _dir: tempfile::TempDir,
}

#[cfg(unix)]
impl OnBox {
    fn open(name: &'static str, extra: &[&str]) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let home = platform::canonicalize(dir.path())
            .expect("it resolves")
            .join("home");
        let code = home.join("code");
        for folder in extra.iter().copied().chain(["notes"]) {
            std::fs::create_dir_all(code.join(folder)).expect("a folder");
        }
        let git = |args: &[&str]| crate::local::test::git(&code, args);
        git(&["init", "-q", "-b", "main", "api"]);
        git(&["init", "-q", "-b", "dev", "web"]);
        let api = code.join("api");

        let daemon = FakeDaemon::start(Script::default());
        daemon.set_home(&home);
        std::fs::create_dir_all(home.join(".local/bin")).expect("~/.local/bin");
        write_program(
            &home.join(".local/bin/rho"),
            &format!(
                "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
                daemon.socket().display()
            ),
        );
        let sshd = FakeSshd::start(&home);
        let there = MachineId::remote("box");
        let mut settings = Settings::default();
        settings.machines = vec![RemoteMachine::new("box")];
        let mut projects = Projects::default();
        projects.add(Place::new(there.clone(), &api));
        let local = FakeDaemon::start(Script::default());
        let mut ui = Harness::open_with(
            name,
            local.target(),
            Some(local),
            Machines {
                projects,
                settings,
                remote_ssh: vec![("box".to_owned(), sshd.target())],
                ..Machines::default()
            },
        );
        let reached = there.clone();
        ui.wait_until("box connected over ssh", move |_, cx, app| {
            matches!(
                app.machine_status(&reached, cx),
                Some(MachineStatus::Ready { .. })
            )
        });
        ui.act(|window, cx| window.press("secondary-shift-n", cx));
        // The window lists the box's projects too, by name.
        let api_row: &'static str = format!("project-box:{}", api.display()).leak();
        ui.wait_until("box's project", move |window, _, _| {
            is_visible(window, api_row)
        });
        // Picking it moves the draft to box, whose folders Choose folder…
        // then browses.
        ui.click(api_row);
        ui.settle();
        let on_box = there.clone();
        ui.wait_until("the draft on box", move |_, cx, app| {
            app.draft()
                .is_some_and(|draft| draft.read(cx).cwd().machine == on_box)
        });
        super::open_project_window(&mut ui);
        Self {
            ui,
            there,
            code,
            daemon,
            _sshd: sshd,
            _dir: dir,
        }
    }
}

/// On a remote machine, the chooser reads its folders over ssh, git
/// checkouts and their branches too, adds nothing while a folder is read,
/// goes to a folder above a deep one by its segment after "…", and Add
/// adds the selected folder's project there.
#[cfg(unix)]
#[test]
fn the_folder_chooser_adds_a_project_on_a_remote_machine() {
    let mut on = OnBox::open("folder-chooser-remote", &["deep/one/two/three"]);
    let (ui, there, code) = (&mut on.ui, on.there.clone(), &on.code);
    let (api, web) = (code.join("api"), code.join("web"));
    open_chooser(ui);
    let listed = [row(&api), row(&web), row(&code.join("notes"))];
    ui.wait_until("box's folders, read over ssh", move |window, _, _| {
        listed.iter().all(|id| is_visible(window, id.clone()))
    });
    ui.wait_until("Add adds the folder shown", adds_path(code));
    ui.act(|window, _| {
        assert_eq!(
            row_label(window, &api).as_deref(),
            Some("api, added, git · main")
        );
        assert_eq!(row_label(window, &web).as_deref(), Some("web, git · dev"));
    });
    ui.shot("remote");

    // Into notes, read after its pause on the app's clock: until then,
    // there is nothing to add.
    let notes = code.join("notes");
    ui.act(|window, cx| window.input("notes/", cx));
    ui.act(|window, _| {
        assert_eq!(adds(window).as_deref(), Some(""), "nothing to add yet");
        let add = window.try_find("folder-add").expect("Add");
        assert_eq!(add.disabled(), Some(true));
    });
    ui.shot("reading");
    remote_until(ui, "notes, read", adds_path(&notes));

    // Deep under home, the path bar shows "~ › … › one › two › three":
    // the segment after "…" takes a click, as the "~" before it does.
    let deep = code.join("deep/one");
    ui.act(|window, cx| window.input("../deep/one/two/three/", cx));
    remote_until(ui, "three, read", adds_path(&deep.join("two/three")));
    // Kit's segments have no id of their own: "one" leads the segments.
    ui.act(|window, cx| {
        window.click_at("folder-crumbs", gpui_kit::point(px(4.), px(8.)), cx);
    });
    remote_until(ui, "one, by its segment", adds_path(&deep));

    ui.act(|window, cx| window.input("../../w", cx));
    remote_until(ui, "web, selected", adds_path(&web));
    ui.click("folder-add");
    let picked = Place::new(there.clone(), &web);
    ui.wait_until("the draft in web on box", move |_, cx, app| {
        app.draft()
            .is_some_and(|draft| *draft.read(cx).cwd() == picked)
    });
    assert_closed(ui);
    assert_eq!(
        added(ui),
        [Place::new(there.clone(), &api), Place::new(there, &web)]
    );
}

/// While box's connection is gone, the chooser says why in place of its
/// folders, with Retry, and adds or opens nothing. Retry connects box
/// again, and the chooser reads the folder it shows again, what was typed
/// and the selected folder kept.
#[cfg(unix)]
#[test]
fn the_folder_chooser_lists_again_when_its_machine_reconnects() {
    let mut on = OnBox::open("folder-chooser-reconnect", &["wiki"]);
    let (ui, code) = (&mut on.ui, &on.code);
    let (web, wiki, www) = (code.join("web"), code.join("wiki"), code.join("www"));
    open_chooser(ui);
    ui.act(|window, cx| window.input("w", cx));
    ui.wait_until("web, selected", adds_path(&web));
    ui.act(|window, cx| window.press("down", cx));
    ui.wait_until("wiki, selected", adds_path(&wiki));

    // box's daemon goes, and with it the connection, and isn't back when
    // rho-ui dials box again; a folder appears there meanwhile.
    std::fs::create_dir(&www).expect("www");
    on.daemon.turn_away(1);
    on.daemon.crash();
    let away = |window: &Window| {
        window
            .try_find("folder-away")
            .filter(gpui_kit::test::ElementSnapshot::visible)
            .and_then(|away| away.label().map(str::to_owned))
    };
    ui.wait_until("why box can't be read", move |window, _, _| {
        away(window).is_some_and(|why| why.starts_with("Can't reach box: "))
            && is_visible(window, "folder-retry")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, row(&wiki)), "no stale folders");
        assert_eq!(adds(window).as_deref(), Some(""), "nothing to add");
        let add = window.try_find("folder-add").expect("Add");
        assert_eq!(add.disabled(), Some(true));
    });
    ui.shot("away");
    // Enter goes into no folder it doesn't show: into wiki, www below
    // would never list.
    ui.act(|window, cx| window.press("enter", cx));

    ui.click("folder-retry");
    let (www_row, web_row, notes_row) = (row(&www), row(&web), row(&code.join("notes")));
    let adds_wiki = adds_path(&wiki);
    remote_until(ui, "code, read again", move |window, cx, app| {
        is_visible(window, www_row.clone())
            && is_visible(window, web_row.clone())
            && adds_wiki(window, cx, app)
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, notes_row.clone()), "w still typed");
    });
    ui.shot("back");
}
