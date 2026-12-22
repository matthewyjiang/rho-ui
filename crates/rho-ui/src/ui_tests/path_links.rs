//! File paths in a session's messages and tool calls, linked to the files.

use std::{path::Path, time::Duration};

use gpui_kit::test::{
    ClickOptions, ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _,
};
use gpui_kit::{point, px, MouseButton, Window};
use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script},
    platform, Entry, RunState,
};

use super::{is_visible, keep, Harness, LaunchDir, Machines};

/// The prompt that runs the fake daemon's turn naming files
/// (`PATHS` in rho-ui-core's `fake_daemon/service.rs`).
const PROMPT: &str = "paths: the fold jumps when I resize the window, see src/fold.rs";

/// The files the reply names, all but `src/fold_tests.rs`, in `repo`.
fn write_files(repo: &Path) {
    let fold: Vec<String> = (1..=60).map(|n| format!("// line {n}\n")).collect();
    let fold = fold.concat();
    let files = [
        ("src/fold.rs", fold.as_str()),
        ("src/transcript.rs", "fn measure() {}\n"),
        ("src/ui/mod.rs", "pub use fold::Fold;\n"),
        ("src/core/mod.rs", "pub struct Fold;\n"),
        ("docs/guide.md", "# Guide\n"),
        ("Cargo.toml", "[package]\n"),
    ];
    for (path, text) in files {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// Whether an element labelled `label` is drawn.
fn shows_label(window: &Window, label: &str) -> bool {
    let found = window.find_all_by_label(label);
    found.iter().any(ElementSnapshot::visible)
}

/// How many elements labelled `label` inside `scope` are drawn.
fn labelled(window: &mut Window, scope: &str, label: &str) -> usize {
    let found = window.within(scope.to_owned()).find_all_by_label(label);
    found.iter().filter(|element| element.visible()).count()
}

/// Paths in a reply, a prompt and a tool call's line that are files in the
/// session's folder link to them, labelled by name, or by the folders that
/// tell same-named files apart; a path that isn't there and one in a code
/// block stay as written, and so do all while find searches. A link opens
/// its file in the Files surface at its line, and Back finds it selected
/// in the tree.
#[test]
fn paths_link_to_the_files_they_name() {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    write_files(&repo);
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "path-links",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo)),
            ..Machines::default()
        },
    );
    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send(PROMPT);
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply: &'static str = format!("reply-{}", ui.session().entries().len() - 1).leak();
    ui.wait_until("the paths linked", |window, _, _| {
        [
            "src/fold.rs:42",
            "src/transcript.rs",
            "src/ui/mod.rs",
            "src/core/mod.rs",
        ]
        .iter()
        .all(|label| shows_label(window, label))
    });
    ui.act(|window, _| {
        for label in [
            "src/fold.rs:42",
            "src/ui/mod.rs",
            "src/core/mod.rs",
            "docs/guide.md",
        ] {
            assert_eq!(labelled(window, reply, label), 1, "{label}");
        }
        // The prompt is the first entry.
        assert_eq!(labelled(window, "user-0", "src/fold.rs"), 1, "the prompt's");
        assert_eq!(
            labelled(window, reply, "src/fold_tests.rs"),
            0,
            "a path that isn't there"
        );
        assert_eq!(
            labelled(window, reply, "src/fold.rs"),
            0,
            "the code block's"
        );
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_turn("worked-0");
    ui.click("work-summary");
    ui.wait_until("the edit's line linked", |window, _, _| {
        shows_label(window, "src/transcript.rs") && is_visible(window, "step-2")
    });
    hover_label(&mut ui, reply, "src/fold.rs:42");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("linked");

    // Find marks its matches in paths, which show as written while it
    // searches, as Kit can't mark text in a link.
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.wait_until("the find bar", |window, _, _| {
        is_visible(window, "find-bar")
    });
    ui.act(|window, cx| window.input("mod.rs", cx));
    ui.wait_until("both mod.rs found, as written", |window, _, _| {
        let count = window.try_find("find-count");
        count.is_some_and(|count| count.label().is_some_and(|label| label.ends_with(" of 2")))
            && !shows_label(window, "src/ui/mod.rs")
    });
    ui.shot("found");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("linked again", |window, _, _| {
        !is_visible(window, "find-bar") && shows_label(window, "src/ui/mod.rs")
    });

    click_label(&mut ui, reply, "src/fold.rs:42");
    ui.wait_for_panel();
    ui.wait_until("fold.rs at line 42", |_, cx, app| {
        let opened = app.open_file(cx).map(|(path, _)| path);
        opened.as_deref() == Some("src/fold.rs")
            && app.file_caret(cx) == Some((41, 0, Some("src/fold.rs".to_owned())))
    });
    ui.shot("opened");

    click_label(&mut ui, "step-2", "src/transcript.rs");
    ui.wait_until("transcript.rs shown", |_, cx, app| {
        app.open_file(cx).map(|(path, _)| path).as_deref() == Some("src/transcript.rs")
            && app
                .file_caret(cx)
                .and_then(|(_, _, selected)| selected)
                .as_deref()
                == Some("src/transcript.rs")
    });
    ui.click("files-close");
    ui.wait_until("transcript.rs selected in the tree", |window, _, _| {
        is_visible(window, "files-entry-src/transcript.rs")
    });
    ui.shot("revealed");
}

/// Clicks the text whose first line is `down` pixels below the top of
/// element `id`: Kit's `TextView` names no link.
fn click_start(ui: &mut Harness, id: String, down: f32) {
    let start = ui.bounds_of(gpui_kit::SharedString::from(id)).origin;
    let at = start + point(px(48.), px(down));
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

/// A reply's Markdown link to a file, from the session's folder, opens it
/// in the Files surface; and a link in that file, from its own folder,
/// opens the next one, at its line.
#[test]
fn a_markdown_link_opens_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    write_files(&repo);
    let notes = "[The fold that jumped as the window resized](../src/fold.rs#L42)\n";
    std::fs::write(repo.join("docs/my notes.md"), notes).unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "markdown-file-links",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo)),
            ..Machines::default()
        },
    );
    ui.click("new-session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("file link");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.settle();
    let text = format!("reply-{}-text", ui.session().entries().len() - 1);
    click_start(&mut ui, text, 8.);
    ui.wait_for_panel();
    ui.wait_until("the notes", |window, cx, app| {
        app.open_file(cx).map(|(path, _)| path).as_deref() == Some("docs/my notes.md")
            && is_visible(window, "files-markdown")
    });
    ui.settle();
    ui.shot("notes");
    click_start(&mut ui, "files-markdown".to_owned(), 24.);
    ui.wait_until("fold.rs at line 42", |_, cx, app| {
        app.file_caret(cx) == Some((41, 0, Some("src/fold.rs".to_owned())))
    });
}

/// A lead's paths link to files in its projects, its added directories,
/// which lie outside its own folder: the reply's relative paths, found in
/// the project, and the prompt's absolute path into it; an absolute path
/// outside both stays as written. A link opens its file in the Files
/// surface, which lists the lead's folder, so no row is selected.
#[test]
fn a_leads_paths_link_to_files_in_its_projects() {
    use crate::{machines::MachineId, projects::Projects};

    let rho_home = tempfile::tempdir().unwrap();
    let code = tempfile::tempdir().unwrap();
    let code = platform::canonicalize(code.path()).unwrap();
    let api = code.join("api");
    write_files(&api);
    let outside = code.join("notes/todo.md");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::write(&outside, "- fold\n").unwrap();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "path-links-lead",
        daemon.target(),
        Some(daemon),
        Machines {
            projects: Projects::of([&api]),
            rho_home: Some(rho_home.path().to_path_buf()),
            ..Machines::default()
        },
    );
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new-lead"));
    ui.click("new-lead");
    let row: &'static str = format!("project-{}:{}", MachineId::local(), api.display()).leak();
    ui.wait_until(
        "the lead's draft, its project window open",
        move |window, _, _| is_visible(window, row),
    );
    ui.click(row);
    ui.wait_until("api picked", |window, _, _| {
        let names = window.try_find("title-project-names");
        names.is_some_and(|names| names.label() == Some("api"))
    });
    super::close_project_window(&mut ui);
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let draft = app.read(cx).draft().expect("the lead's draft");
        window.focus(&draft.read(cx).composer_focus_handle(cx), cx);
    });
    let guide = api.join("docs/guide.md");
    ui.send(&format!(
        "paths: see {} and {}",
        guide.display(),
        outside.display()
    ));
    let picked = vec![api.clone()];
    ui.wait_for_session("the lead's reply", |session| {
        session.added_dirs() == picked
            && session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply: &'static str = format!("reply-{}", ui.session().entries().len() - 1).leak();
    // A link names its file with `/` between names, Windows' too.
    let slashed = |path: &Path| path.display().to_string().replace('\\', "/");
    let fold: &'static str = format!("{}:42", slashed(&api.join("src/fold.rs"))).leak();
    let core_mod: &'static str = slashed(&api.join("src/core/mod.rs")).leak();
    let guide: &'static str = slashed(&guide).leak();
    ui.wait_until("the paths linked, found in api", |window, _, _| {
        [fold, core_mod, guide]
            .iter()
            .all(|label| shows_label(window, label))
    });
    ui.act(|window, _| {
        // Every label, the prompt's text and the links' paths among them,
        // so a failure on another platform says what was linked.
        let seen = super::labels(window);
        assert_eq!(
            labelled(window, "user-0", guide),
            1,
            "the prompt's: {seen:#?}"
        );
        assert_eq!(
            labelled(window, "user-0", &slashed(&outside)),
            0,
            "outside api"
        );
        let missing = slashed(&api.join("src/fold_tests.rs"));
        assert_eq!(
            labelled(window, reply, &missing),
            0,
            "a path that isn't there"
        );
    });
    hover_label(&mut ui, reply, fold);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("linked");

    click_label(&mut ui, reply, fold);
    let opened = slashed(&api.join("src/fold.rs"));
    ui.wait_until("fold.rs at line 42", move |_, cx, app| {
        app.open_file(cx).map(|(path, _)| path).as_ref() == Some(&opened)
            && app.file_caret(cx) == Some((41, 0, None))
    });
    ui.shot("opened");
}

/// Moves the pointer over the element labelled `label` in `scope`.
fn hover_label(ui: &mut Harness, scope: &'static str, label: &str) {
    ui.act(|window, cx| {
        let center = window.within(scope).find_by_label(label).bounds().center();
        window.pointer_move(center, None, cx);
    });
}

/// Clicks the middle of the element labelled `label` in `scope`.
fn click_label(ui: &mut Harness, scope: &'static str, label: &str) {
    ui.act(|window, cx| {
        let origin = window.find(scope).bounds().origin;
        let center = window.within(scope).find_by_label(label).bounds().center();
        let options = ClickOptions::new().with_offset(center - origin);
        window.click_with_options(scope, options, cx);
    });
}

/// On a remote machine, the paths are checked through its daemon, reached
/// over ssh: those that are files in the session's folder link, and one
/// that isn't there doesn't. The fake sshd and its daemon share this
/// machine's files, so this covers the ssh path, not which machine's files
/// are read.
#[cfg(unix)]
#[test]
fn paths_link_on_a_remote_machine() {
    use rho_ui_core::fake_sshd::FakeSshd;

    use super::write_program;
    use crate::{
        machines::{MachineId, MachineStatus, Place, RemoteMachine},
        projects::Projects,
        settings::Settings,
    };

    let dir = tempfile::tempdir().unwrap();
    let home = platform::canonicalize(dir.path()).unwrap().join("home");
    let api = home.join("code/api");
    write_files(&api);
    crate::local::test::git(&api, &["init", "-q", "-b", "main"]);
    let remote = FakeDaemon::start(Script::default());
    remote.set_home(&home);
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    write_program(
        &home.join(".local/bin/rho"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  'daemon status --json') printf '{{\"pid\": 7, \"socket\": \"%s\"}}\\n' '{}' ;;\nesac\n",
            remote.socket().display()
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
        "path-links-remote",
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
    let project: &'static str = format!("project-box:{}", api.display()).leak();
    ui.wait_until("box's project", move |window, _, _| {
        is_visible(window, project)
    });
    ui.click(project);
    let draft = Place::new(there, &api);
    ui.wait_until("the draft in api on box", move |_, cx, app| {
        app.draft()
            .is_some_and(|view| *view.read(cx).cwd() == draft)
    });
    ui.send(PROMPT);
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    ui.wait_until("the paths linked, checked over ssh", |window, _, _| {
        shows_label(window, "src/fold.rs:42") && shows_label(window, "src/core/mod.rs")
    });
    let reply: &'static str = format!("reply-{}", ui.session().entries().len() - 1).leak();
    ui.act(|window, _| {
        assert_eq!(
            labelled(window, reply, "src/fold_tests.rs"),
            0,
            "a path that isn't there"
        );
    });
}
