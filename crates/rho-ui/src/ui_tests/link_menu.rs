//! The right-click menu on a link in a session's transcript
//! (`link_menu.rs`), and what a click on a web link does.

use std::{fmt::Write as _, path::Path, rc::Rc, time::Duration};

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{point, px, App, MouseButton, Pixels, Point, Window};
#[cfg(unix)]
use rho_ui_core::{
    fake_daemon::{Answers, BrowserCall},
    BrowserDestination,
};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    platform, Entry, RunState,
};

use super::{click_menu_item, is_visible, keep, Harness, LaunchDir, Machines};
use crate::{desktop::Handed, download::kept::Kept, keys::AsPage};

/// The prompt whose reply names a file, a PDF and web links (`LINKS` in
/// rho-ui-core's `fake_daemon/service.rs`).
const PROMPT: &str = "links: where did the fold fix land?";

/// More than a stream's first mebibyte, which
/// [`Answers::FileStreams`] lets go before the rest.
const REPORT_BYTES: usize = 5 << 19;

/// Writes the files the reply names in `repo`; returns the PDF's bytes.
fn write_files(repo: &Path) -> Vec<u8> {
    let report: Vec<u8> = (0..REPORT_BYTES)
        .map(|i| u8::try_from(i % 251).expect("below 251"))
        .collect();
    let fold = (1..=60).fold(String::new(), |mut fold, n| {
        writeln!(fold, "// line {n}").expect("writes to a String");
        fold
    });
    for (path, bytes) in [
        ("src/fold.rs", fold.as_bytes()),
        ("docs/report.pdf", report.as_slice()),
    ] {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    report
}

/// The ID of the reply naming the links, once its turn ended and the PDF
/// links.
fn reply(ui: &mut Harness) -> &'static str {
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply: &'static str = format!("reply-{}", ui.session().entries().len() - 1).leak();
    ui.wait_until("the PDF linked", |window, _, _| {
        let found = window.find_all_by_label("docs/report.pdf");
        found.iter().any(gpui_kit::test::ElementSnapshot::visible)
    });
    reply
}

fn read<R>(ui: &mut Harness, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    ui.cx
        .update_window(ui.window, |_, window, cx| f(window, cx))
        .expect("window is open")
}

/// Where the PDF's link in `reply` is drawn now: the transcript lays out
/// again as the turn settles.
fn pdf_link(ui: &mut Harness, reply: &'static str) -> Point<Pixels> {
    read(ui, |window, _| {
        let link = window.within(reply).find_by_label("docs/report.pdf");
        link.bounds().center()
    })
}

fn right_click_pdf(ui: &mut Harness, reply: &'static str) {
    let at = pdf_link(ui, reply);
    press(ui, at, MouseButton::Right);
}

fn hover_pdf(ui: &mut Harness, reply: &'static str) {
    let at = pdf_link(ui, reply);
    ui.act(|window, cx| window.pointer_move(at, None, cx));
}

fn shows_tooltip(ui: &mut Harness) -> bool {
    ui.frame();
    read(ui, |window, _| super::is_visible(window, "tooltip"))
}

/// Where the reply's list item `n` (from 0) is: Kit's `TextView` names
/// no link, so a web link is found by its row, as `LINKS` lays the reply
/// out: a paragraph, then the list's three items, a line each, the link
/// at each line's start.
fn list_item(ui: &mut Harness, reply: &'static str, n: u8) -> Point<Pixels> {
    read(ui, |window, _| {
        let text = window.find(format!("{reply}-text")).bounds();
        let line = text.size.height / 4.;
        let bottom = text.origin.y + text.size.height;
        let rows_up = f32::from(3 - n) - 0.5;
        point(text.origin.x + px(48.), bottom - line * rows_up)
    })
}

fn pr_link(ui: &mut Harness, reply: &'static str) -> Point<Pixels> {
    read(ui, |window, _| {
        window
            .within(reply)
            .find_by_label("Merged PR #12")
            .bounds()
            .center()
    })
}

fn check_pr_link(ui: &mut Harness, reply: &'static str) {
    let pr = pr_link(ui, reply);
    ui.act(|window, cx| {
        use gpui_kit::{InputEvent as _, MouseDownEvent, MouseUpEvent};
        window.pointer_move(pr, None, cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: pr,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 2,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: pr,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 2,
            }
            .to_platform_input(),
            cx,
        );
    });
    ui.act(|window, cx| window.press("secondary-c", cx));
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("Merged PR #12"));
    press(ui, pr, MouseButton::Right);
    click_menu_item(ui, "Copy link");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("https://github.com/o/rho/pull/12"));
    for button in [MouseButton::Middle, MouseButton::Left] {
        let pr = pr_link(ui, reply);
        press(ui, pr, button);
        ui.wait_for_panel();
        // The fake has no such PR, which the panel says.
        ui.wait_until("the PR's place in the panel", |window, _, _| {
            is_visible(window, "pull-request-open-page")
        });
        assert_eq!(handed(ui), [], "not in the browser");
        ui.toggle_panel_key();
    }
}

pub(super) fn press(ui: &mut Harness, at: Point<Pixels>, button: MouseButton) {
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, button, cx);
        window.pointer_up(at, button, cx);
    });
}

/// The labels of the menu open, in order.
fn menu(ui: &mut Harness) -> Vec<String> {
    ui.wait_until("a menu", |window, _, _| {
        !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    read(ui, |window, _| {
        window
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .iter()
            .filter_map(|item| item.label().map(str::to_owned))
            .collect()
    })
}

/// How many notices the window shows.
pub(super) fn notices(ui: &mut Harness) -> usize {
    ui.frame();
    read(ui, |window, cx| window.notifications(cx).len())
}

/// Moves the clock on a little and draws a frame, as Kit's notices come
/// and go over several frames.
fn step(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_millis(100));
    ui.frame();
}

/// The files in the copies' folders under `opened`.
#[cfg(unix)]
fn copies(opened: &Path) -> Vec<std::path::PathBuf> {
    let Ok(folders) = std::fs::read_dir(opened) else {
        return Vec::new();
    };
    folders
        .flatten()
        .filter_map(|folder| std::fs::read_dir(folder.path()).ok())
        .flat_map(|files| files.flatten().map(|file| file.path()))
        .collect()
}

fn handed(ui: &Harness) -> Vec<Handed> {
    ui.handed.borrow().clone()
}

/// In a session on this machine, a file link's menu opens the file in the
/// Files panel, in the desktop's app, or in its file manager, and copies
/// its paths; a file gone since it linked says so instead of going to the
/// desktop. A web link's menu opens it in the desktop's browser; a click
/// does too, but one on a pull request's opens the panel, and a link of
/// another scheme opens nothing.
#[test]
fn a_links_menu_offers_what_this_machine_can_do_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    write_files(&repo);
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "link-menu",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.clone())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send(PROMPT);
    let reply = reply(&mut ui);
    let pdf = repo.join("docs/report.pdf");
    let slashed = pdf.display().to_string().replace('\\', "/");

    ui.shot("resources");
    check_pr_link(&mut ui, reply);

    // Its tooltip shows on hover, but one still waiting to doesn't over its
    // menu: it does at the next hover, once Escape closes that. One that
    // shows goes.
    ui.settle();
    hover_pdf(&mut ui, reply);
    ui.cx.advance_clock(Duration::from_secs(1));
    assert!(shows_tooltip(&mut ui), "the PDF's path");
    ui.act(|window, cx| window.pointer_move(Point::default(), None, cx));
    assert!(!shows_tooltip(&mut ui), "the pointer left");
    right_click_pdf(&mut ui, reply);
    menu(&mut ui);
    ui.cx.advance_clock(Duration::from_secs(1));
    assert!(!shows_tooltip(&mut ui), "none over the menu");
    ui.act(|window, cx| window.press("escape", cx));
    hover_pdf(&mut ui, reply);
    ui.cx.advance_clock(Duration::from_secs(1));
    assert!(shows_tooltip(&mut ui), "with the menu closed");
    right_click_pdf(&mut ui, reply);
    let items = menu(&mut ui);
    assert_eq!(
        items[..3],
        [
            "Open in Files panel",
            "Open in default app",
            crate::link_menu::SHOW_FILE
        ],
        "{items:?}"
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    assert!(!shows_tooltip(&mut ui), "none over the menu");
    ui.shot("file");
    click_menu_item(&mut ui, "Copy relative path");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("docs/report.pdf"));

    right_click_pdf(&mut ui, reply);
    click_menu_item(&mut ui, "Open in default app");
    let want = Handed::File(Path::new(&slashed).to_path_buf());
    let handed_now = Rc::clone(&ui.handed);
    ui.poll(
        super::WAIT,
        "the PDF handed to its app",
        |_| handed_now.borrow().last() == Some(&want),
        Harness::labels_seen,
    );

    let docs = list_item(&mut ui, reply, 0);
    press(&mut ui, docs, MouseButton::Right);
    let items = menu(&mut ui);
    assert_eq!(items[0], "Open in default browser", "{items:?}");
    ui.shot("url");
    click_menu_item(&mut ui, "Open in default browser");
    let page = Handed::Page("https://gpui-kit.com/docs/components/menu".to_owned());
    assert_eq!(handed(&ui).last(), Some(&page));

    // On this machine, `localhost` is this machine's: the desktop's
    // browser opens it.
    let dev = list_item(&mut ui, reply, 1);
    press(&mut ui, dev, MouseButton::Left);
    let dev_page = Handed::Page("http://localhost:5173/".to_owned());
    assert_eq!(handed(&ui).last(), Some(&dev_page));

    // Gone since it linked: the desktop isn't asked.
    std::fs::remove_file(&pdf).unwrap();
    let before = notices(&mut ui);
    right_click_pdf(&mut ui, reply);
    click_menu_item(&mut ui, crate::link_menu::SHOW_FILE);
    ui.poll(
        super::WAIT,
        "the missing file's line",
        |ui| notices(ui) > before,
        Harness::labels_seen,
    );
    for _ in 0..5 {
        step(&mut ui);
    }
    ui.shot("gone");
    assert_eq!(handed(&ui).len(), 3, "nothing more went to the desktop");
}

/// Downloads the PDF `reply` links, until a notice says why it can't.
fn download_fails(ui: &mut Harness, reply: &'static str) {
    let before = notices(ui);
    right_click_pdf(ui, reply);
    click_menu_item(ui, "Download");
    ui.poll(
        super::WAIT,
        "why it wasn't saved",
        |ui| notices(ui) > before,
        Harness::labels_seen,
    );
    for _ in 0..5 {
        step(ui);
    }
}

/// In a page, a file link's Download saves the file whole; one that grew
/// over the limit or went since it linked says so, and saves nothing. The
/// Files panel shows a long file's first part until asked for the rest, but
/// downloads all of it, and offers a PDF, which a page can't draw, instead
/// of reading it.
#[test]
fn a_page_downloads_a_sessions_files() {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    let report = write_files(&repo);
    let long = "// a line of the fold\n".repeat(20_000);
    std::fs::write(repo.join("src/fold.rs"), &long).unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "page-downloads",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.clone())),
            ..Machines::default()
        },
    );
    let kept = Kept::default();
    ui.cx.update(|cx| {
        cx.set_global(AsPage);
        cx.set_global(kept.clone());
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send(PROMPT);
    let reply = reply(&mut ui);
    // Not `assert_eq!` on the bytes, which would print megabytes.
    let saved = |ui: &mut Harness, files: usize, name: &str, bytes: &[u8]| {
        ui.poll(
            super::WAIT,
            "the file saved",
            |ui| {
                ui.frame();
                kept.0.borrow().len() == files
            },
            Harness::labels_seen,
        );
        let kept = kept.0.borrow();
        let (as_name, got) = kept.last().expect("a file saved");
        assert_eq!((as_name.as_str(), got.len()), (name, bytes.len()));
        assert!(got.iter().eq(bytes), "{name} has other bytes");
    };

    right_click_pdf(&mut ui, reply);
    click_menu_item(&mut ui, "Download");
    saved(&mut ui, 1, "report.pdf", &report);

    let pdf = repo.join("docs/report.pdf");
    let file = std::fs::OpenOptions::new().write(true).open(&pdf);
    file.unwrap().set_len(crate::download::LIMIT + 1).unwrap();
    download_fails(&mut ui, reply);
    ui.shot("over");
    std::fs::remove_file(&pdf).unwrap();
    download_fails(&mut ui, reply);
    ui.shot("gone");
    assert_eq!(kept.0.borrow().len(), 1);

    right_click_pdf(&mut ui, reply);
    click_menu_item(&mut ui, "Open in Files panel");
    ui.settle();
    ui.wait_until("the PDF offered, though it went", |window, _, _| {
        is_visible(window, "files-message-download")
    });
    ui.shot("pdf");

    let fold = read(&mut ui, |window, _| {
        let link = window.within(reply).find_by_label("src/fold.rs:42");
        link.bounds().center()
    });
    press(&mut ui, fold, MouseButton::Left);
    ui.wait_until("the first part", |window, _, _| {
        is_visible(window, "files-cut")
    });
    ui.shot("part");
    ui.click("files-download");
    saved(&mut ui, 2, "fold.rs", long.as_bytes());
    ui.click("files-show-all");
    ui.wait_until("all of it", |window, _, _| !is_visible(window, "files-cut"));
    ui.shot("all");
}

/// Opens the app on a draft in `api`, a git repository in `home` on the
/// workstation: a remote machine that a fake sshd and daemon serve from
/// this machine's files. Returns the daemon there and the sshd.
#[cfg(unix)]
fn draft_on_workstation(
    home: &Path,
    api: &Path,
) -> (Harness, FakeDaemon, rho_ui_core::fake_sshd::FakeSshd) {
    use rho_ui_core::fake_sshd::FakeSshd;

    use super::write_program;
    use crate::{
        machines::{MachineId, MachineStatus, Place, RemoteMachine},
        projects::Projects,
        settings::Settings,
    };

    crate::local::test::git(api, &["init", "-q", "-b", "main"]);
    let remote = FakeDaemon::start(Script::default());
    remote.set_home(home);
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    write_program(
        &home.join(".local/bin/rho"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
            remote.socket().display()
        ),
    );
    let sshd = FakeSshd::start(home);
    let there = MachineId::remote("workstation");
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("workstation")];
    let mut projects = Projects::default();
    projects.add(Place::new(there.clone(), api));
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "link-menu-remote",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_ssh: vec![("workstation".to_owned(), sshd.target())],
            ..Machines::default()
        },
    );
    let reached = there.clone();
    ui.wait_until("the workstation connected over ssh", move |_, cx, app| {
        matches!(
            app.machine_status(&reached, cx),
            Some(MachineStatus::Ready { .. })
        )
    });
    ui.act(|window, cx| window.press("secondary-shift-n", cx));
    // The window lists the workstation's projects too, by name.
    let project: &'static str = format!("project-workstation:{}", api.display()).leak();
    ui.wait_until("the project", move |window, _, _| {
        is_visible(window, project)
    });
    ui.click(project);
    let draft = Place::new(there, api);
    ui.wait_until("the draft on the workstation", move |_, cx, app| {
        app.draft()
            .is_some_and(|view| *view.read(cx).cwd() == draft)
    });
    (ui, remote, sshd)
}

/// In a session on another machine, a file link's menu opens a copy of the
/// file here: read whole through its daemon, saying how far along it is
/// once it takes more than a second, then read-only in the desktop's app;
/// a cancelled copy opens nothing. There, `localhost` is that machine's,
/// so a click on such a link opens it in the session's Browser panel. The
/// fake sshd and daemon share this machine's files.
#[cfg(unix)]
#[test]
fn a_remote_files_menu_opens_a_copy_and_its_localhost_opens_in_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let home = platform::canonicalize(dir.path()).unwrap().join("home");
    let api = home.join("code/api");
    let report = write_files(&api);
    let (mut ui, remote, _sshd) = draft_on_workstation(&home, &api);
    ui.send(PROMPT);
    let reply = reply(&mut ui);

    right_click_pdf(&mut ui, reply);
    assert_eq!(
        menu(&mut ui),
        [
            "Open in Files panel",
            "Open a copy in default app",
            "Copy path",
            "Copy relative path"
        ]
    );
    ui.shot("file");

    // Held past its first mebibyte, the copy says how far along it is.
    remote.hold(Answers::FileStreams);
    click_menu_item(&mut ui, "Open a copy in default app");
    ui.poll(
        super::WAIT,
        "the copy partway",
        |ui| {
            step(ui);
            read(ui, |window, _| super::is_visible(window, "copying"))
        },
        Harness::labels_seen,
    );
    for _ in 0..5 {
        step(&mut ui);
    }
    ui.shot("copying");
    ui.click("cancel-copy");
    ui.poll(
        super::WAIT,
        "the notice gone",
        |ui| {
            step(ui);
            read(ui, |window, _| !super::is_visible(window, "copying"))
        },
        Harness::labels_seen,
    );
    remote.release(Answers::FileStreams);
    let opened = ui.cache.path().join("opened");
    ui.poll(
        super::WAIT,
        "the cut-short copy removed",
        |ui| {
            ui.frame();
            copies(&opened).is_empty()
        },
        |_| format!("left: {:?}", copies(&opened)),
    );
    assert!(handed(&ui).is_empty(), "a cancelled copy opens nothing");

    right_click_pdf(&mut ui, reply);
    click_menu_item(&mut ui, "Open a copy in default app");
    let handed_now = Rc::clone(&ui.handed);
    ui.poll(
        super::WAIT,
        "the copy handed to its app",
        |ui| {
            ui.frame();
            !handed_now.borrow().is_empty()
        },
        Harness::labels_seen,
    );
    let opened = handed(&ui);
    let [Handed::File(copy)] = opened.as_slice() else {
        panic!("one copy opened: {opened:?}");
    };
    assert!(copy.starts_with(ui.cache.path()), "{}", copy.display());
    assert_eq!(copy.file_name(), Some("report.pdf".as_ref()));
    assert!(std::fs::read(copy).unwrap() == report, "the copy is whole");
    let permissions = std::fs::metadata(copy).unwrap().permissions();
    assert!(permissions.readonly());

    // The workstation's `localhost` opens in its Browser panel.
    let dev = list_item(&mut ui, reply, 1);
    press(&mut ui, dev, MouseButton::Left);
    let url = "http://localhost:5173/".to_owned();
    ui.poll(
        super::WAIT,
        "the page opened in the session's browser",
        |ui| {
            ui.frame();
            remote.browser_calls().iter().any(|call| {
                matches!(call, BrowserCall::Navigate(_, BrowserDestination::Url { url: went }) if *went == url)
            })
        },
        Harness::labels_seen,
    );
    assert_eq!(handed(&ui).len(), 1, "not the desktop's browser");
}
