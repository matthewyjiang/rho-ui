//! Changes and Files read the workspace again under a reader partway down
//! them (`right_panel/diff/view.rs`, `right_panel/files.rs`).

use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

use super::*;

fn git(repo: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(repo)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// 200 lines of Rust that differ between `version`s, long enough to wrap in
/// the panel now and then.
fn steps(version: &str) -> String {
    (1..=200)
        .map(|n| {
            let long = if n % 7 == 0 {
                " // and a comment that goes on past the edge of the panel"
            } else {
                ""
            };
            format!("fn step_{n}() {{ {version}({n}); }}{long}\n")
        })
        .collect::<Vec<_>>()
        .concat()
}

/// A guide whose steps are one list, so one block, after 20 short parts.
fn guide() -> String {
    let parts = (1..=20).map(|n| format!("## Part {n}\n\nAbout part {n}.\n\n"));
    let steps = (1..=80).map(|n| format!("- Step {n} of the list\n"));
    parts.chain(steps).collect()
}

/// `text` with `lines` before its line `before`.
fn insert(text: &str, before: &str, lines: &str) -> String {
    assert_eq!(text.matches(before).count(), 1, "{before:?} is in it once");
    text.replace(before, &format!("{lines}{before}"))
}

/// The files changed in [`open`]'s repository, each longer than the panel.
const CHANGED: [&str; 3] = ["m.rs", "z.rs", "zz.rs"];

/// A repository whose [`CHANGED`] files changed, and a session open on it
/// with its panel showing.
fn open(name: &'static str) -> (tempfile::TempDir, PathBuf, Harness) {
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for file in CHANGED {
        std::fs::write(repo.join(file), steps("before")).unwrap();
    }
    std::fs::write(repo.join("guide.md"), guide()).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "x"]);
    for file in CHANGED {
        std::fs::write(repo.join(file), steps("after")).unwrap();
    }
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.clone())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    ui.toggle_panel_key();
    (dir, repo, ui)
}

/// Turns the wheel over the lower half of the panel.
fn wheel(ui: &mut Harness, down: f32) {
    let panel = ui.bounds_of("right-panel");
    let position = point(panel.center().x, panel.bottom() - panel.size.height / 4.);
    ui.act(|window, cx| {
        window.pointer_move(position, None, cx);
        let turn = ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-down))),
            ..ScrollEvent::default()
        };
        window.dispatch_event(turn.to_platform_input(), cx);
    });
    ui.settle();
}

/// What Changes draws at its top, and the files it shows folded.
fn changes_at(ui: &mut Harness) -> (Option<String>, Vec<String>) {
    let app = ui.app.clone();
    ui.cx
        .update(|cx| app.read(cx).diff_place(cx))
        .expect("Changes is open")
}

fn top_line(ui: &mut Harness) -> String {
    let app = ui.app.clone();
    ui.cx
        .update(|cx| app.read(cx).file_top_line(cx))
        .expect("a line is drawn")
}

/// A turn that changes files leaves the reader of Changes at the line they
/// were at, however far it moved, with the files they folded still folded;
/// once that line is gone, at the nearest one, and once the file is, at the
/// next, even if turns ended while another tab showed. One at the very top
/// stays there.
#[test]
fn changes_keep_the_readers_place() {
    let (_dir, repo, mut ui) = open("keep-place-changes");
    ui.click("open-surface-diff");
    let changed = CHANGED.map(str::to_owned).to_vec();
    ui.wait_until("the changes", |window, cx, app| {
        app.diff_paths(cx).as_ref() == Some(&changed) && is_visible(window, "diff-summary")
    });
    ui.settle();
    // Fold m.rs, whose header is the topmost.
    ui.act(|window, cx| {
        let folds = window.find_all("collapse-file");
        let folds = folds.iter().map(|fold| fold.bounds().center());
        let first = folds.min_by_key(|at| at.y).unwrap();
        let panel = window.find("right-panel").bounds().origin;
        window.click_at("right-panel", first - panel, cx);
    });
    assert_eq!(changes_at(&mut ui).1, ["m.rs"]);
    wheel(&mut ui, 1_500.);
    let (line, _) = changes_at(&mut ui);
    let line = line.expect("scrolled into z.rs");
    assert!(line.contains("before("), "among the removed lines: {line}");
    ui.shot("before");
    let list = ui.bounds_of("changed-files");

    // A file before the others, and lines above and below the reader's.
    std::fs::write(repo.join("a.rs"), "fn a() {}\n").unwrap();
    let edited = format!("// Edited.\n{}// The end.\n", steps("after"));
    std::fs::write(repo.join("z.rs"), edited).unwrap();
    ui.send("background");
    ui.wait_until("the file the turn added", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 4)
    });
    ui.settle();
    ui.shot("after");
    let kept = (Some(line.clone()), vec!["m.rs".to_owned()]);
    assert_eq!(changes_at(&mut ui), kept);
    assert_eq!(ui.bounds_of("changed-files"), list, "the diff stays put");

    // The reader's line is no longer changed, nor those around it.
    let number = line.split(['_', '(']).nth(1).unwrap().to_owned();
    let number: usize = number.parse().unwrap();
    let (before, after) = (steps("before"), steps("after"));
    let mixed: String = before
        .split_inclusive('\n')
        .zip(after.split_inclusive('\n'))
        .enumerate()
        .map(|(ix, (before, after))| {
            let near = (ix + 1).abs_diff(number) < 20;
            if near {
                before
            } else {
                after
            }
        })
        .collect();
    std::fs::write(repo.join("z.rs"), mixed).unwrap();
    ui.send("background");
    ui.wait_until("the changes without the line", |_, cx, app| {
        app.diff_place(cx)
            .is_some_and(|(top, _)| top.as_ref() != Some(&line))
    });
    ui.settle();
    let (near, _) = changes_at(&mut ui);
    let near = near.expect("still in z.rs");
    let at: usize = near.split(['_', '(']).nth(1).unwrap().parse().unwrap();
    assert!(at.abs_diff(number) <= 20, "{near} is near {line}");

    // Two turns end while another tab shows.
    ui.click("panel-surfaces");
    click_label(&mut ui, "Files");
    git(&repo, &["checkout", "z.rs"]);
    ui.send("background");
    ui.wait_until("the changes without z.rs", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 3)
    });
    std::fs::write(repo.join("b.rs"), "fn b() {}\n").unwrap();
    ui.send("background");
    ui.wait_until("the changes with b.rs", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 4)
    });
    ui.click("panel-tab-diff");
    ui.settle();
    let next = (Some("zz.rs".to_owned()), vec!["m.rs".to_owned()]);
    assert_eq!(changes_at(&mut ui), next);

    // At the very top, nothing scrolls past, with a file folded further down.
    wheel(&mut ui, -100_000.);
    let headers = |ui: &mut Harness| {
        // The list over them has a row more afterwards.
        let list = ui.bounds_of("changed-files").bottom();
        let mut tops = Vec::new();
        ui.act(|window, _| {
            let folds = window.find_all("collapse-file");
            tops = folds
                .iter()
                .map(|fold| fold.bounds().top() - list)
                .collect();
        });
        tops
    };
    let before = headers(&mut ui);
    std::fs::write(repo.join("zz.rs"), steps("later")).unwrap();
    std::fs::write(repo.join("zzz.rs"), "fn z() {}\n").unwrap();
    ui.send("background");
    ui.wait_until("the changes with zzz.rs", |_, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 5)
    });
    ui.settle();
    assert_eq!(headers(&mut ui), before);
}

/// The list over the diff grows with the files only while the diff is at its
/// very top: further down, even in the first file, it would push the
/// reader's line down.
#[test]
fn the_list_over_the_diff_doesnt_push_the_readers_line() {
    let (_dir, repo, mut ui) = open("keep-place-list");
    std::fs::write(repo.join("a.rs"), steps("first")).unwrap();
    ui.click("open-surface-diff");
    ui.wait_until("the changes", |window, cx, app| {
        app.diff_paths(cx).is_some_and(|paths| paths.len() == 4)
            && is_visible(window, "changed-files")
    });
    ui.settle();
    let list = |ui: &mut Harness| ui.bounds_of("changed-files").size.height;
    let turn = |ui: &mut Harness, path: &str, count: usize| {
        std::fs::write(repo.join(path), "fn new() {}\n").unwrap();
        ui.send("background");
        ui.wait_until("the file the turn added", |_, cx, app| {
            app.diff_paths(cx).is_some_and(|paths| paths.len() == count)
        });
        ui.settle();
    };
    let four = list(&mut ui);
    turn(&mut ui, "zzz.rs", 5);
    let five = list(&mut ui);
    assert!(five > four);

    wheel(&mut ui, 300.);
    let (line, _) = changes_at(&mut ui);
    assert!(line.as_ref().is_some_and(|line| line.contains("first(")));
    turn(&mut ui, "zzzz.rs", 6);
    assert_eq!(changes_at(&mut ui).0, line);
    assert_eq!(list(&mut ui), five);
}

/// Writes `text` to `path` once Windows lets it: not while git, reading the
/// changes after a turn, has the file mapped.
fn rewrite(ui: &mut Harness, path: &std::path::Path, text: &str) {
    ui.poll(
        WAIT,
        "the file, free to write",
        |_| std::fs::write(path, text).is_ok(),
        Harness::labels_seen,
    );
}

/// A turn that changes the file open in Files leaves its reader at the line
/// they were at, in text whose lines wrap and in Markdown, where the line
/// can be partway through a block, even if turns ended while another tab
/// showed. The caret stays in the text it was in.
#[test]
fn an_open_file_keeps_the_readers_place() {
    let (_dir, repo, mut ui) = open("keep-place-files");
    ui.click("open-surface-files");
    let text = |ui: &mut Harness, want: &str| {
        ui.wait_until("the file's text", |_, cx, app| {
            app.open_file(cx).is_some_and(|(_, text)| text == want)
        });
        ui.settle();
    };

    ui.click("files-entry-z.rs");
    text(&mut ui, &steps("after"));
    wheel(&mut ui, 1_500.);
    // Put the caret in a line the edit below moves.
    let panel = ui.bounds_of("right-panel");
    let word = point(panel.center().x, panel.bottom() - px(60.));
    ui.act(|window, cx| window.drag(word, word + point(px(40.), px(0.)), cx));
    let caret = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx
            .update(|cx| app.read(cx).file_caret(cx))
            .expect("the editor shows")
    };
    let (row, column, _) = caret(&mut ui);
    assert!(row > 0 && column > 0, "the caret is at {row}:{column}");
    let line = top_line(&mut ui);
    ui.shot("text-before");
    let long = "// a line that the turn put above the reader's, long enough to wrap\n";
    let edited = insert(&steps("after"), "fn step_3()", &long.repeat(9));
    rewrite(&mut ui, &repo.join("z.rs"), &edited);
    ui.send("background");
    text(&mut ui, &edited);
    ui.shot("text-after");
    assert_eq!(top_line(&mut ui), line);
    let (moved, same, _) = caret(&mut ui);
    assert_eq!((moved, same), (row + 9, column));

    ui.click("files-entry-guide.md");
    text(&mut ui, &guide());
    wheel(&mut ui, 1_800.);
    let line = top_line(&mut ui);
    assert!(line.starts_with("- Step"), "inside the list: {line}");
    ui.shot("markdown-before");
    // More blocks above, and more of the reader's own.
    let edited = insert(&guide(), "## Part 3\n", "## New\n\nA part.\n\n");
    let edited = insert(&edited, "- Step 2 of", &"- A new step\n".repeat(40));
    rewrite(&mut ui, &repo.join("guide.md"), &edited);
    ui.send("background");
    text(&mut ui, &edited);
    ui.shot("markdown-after");
    assert_eq!(top_line(&mut ui), line);

    // Two turns end while another tab shows.
    ui.click("panel-surfaces");
    click_label(&mut ui, "Changes");
    let mut edited = edited;
    for step in ["- Step 1 of", "- Step 3 of"] {
        edited = insert(&edited, step, &"- One more step\n".repeat(40));
        rewrite(&mut ui, &repo.join("guide.md"), &edited);
        ui.send("background");
        text(&mut ui, &edited);
    }
    ui.click("panel-tab-files");
    ui.settle();
    assert_eq!(top_line(&mut ui), line);
}

/// A turn that ends while a machine's link is down shows in Changes once
/// the session catches up. A read that fails leaves what an earlier one
/// found on screen, under why, and Retry reads again.
#[cfg(unix)]
#[test]
fn changes_catch_up_after_a_dropped_link_and_outlive_a_failed_read() {
    use rho_ui_core::{fake_daemon::StreamPart, fake_sshd::FakeSshd, REDIAL_WAIT};

    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let repo = platform::canonicalize(dir.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "x"]);
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    let remote = FakeDaemon::start(Script::default());
    remote.save_session("rev", &repo, "review");
    keep(&remote, &["rev"]);
    super::reconnect::install_rho(home.path(), &remote);
    let sshd = FakeSshd::start(home.path());
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "keep-place-reconnect",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            ..Machines::default()
        },
    );
    let shows = |ui: &mut Harness, what: &str, want: &[&str]| {
        ui.wait_until(what, |_, cx, app| {
            app.diff_paths(cx).is_some_and(|paths| paths == want)
        });
    };
    ui.click("session-box-rev");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    ui.toggle_panel_key();
    ui.click("open-surface-diff");
    shows(&mut ui, "the change", &["a.txt"]);

    ui.send("stream");
    let id = SessionId::from("rev");
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    remote.stream(&id, StreamPart::Reply("Working on it. "));
    sshd.unreachable();
    sshd.cut();
    let there = MachineId::remote("box");
    ui.wait_until("the link gone", |_, cx, app| {
        app.machine_status(&there, cx) == Some(MachineStatus::Connecting)
    });
    std::fs::write(repo.join("b.txt"), "new\n").unwrap();
    remote.stream(&id, StreamPart::Done("Added b.txt."));
    sshd.reachable();
    ui.poll(
        WAIT,
        "the file the turn added",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            let app = ui.app.clone();
            ui.cx
                .update(|cx| app.read(cx).diff_paths(cx))
                .is_some_and(|paths| paths == ["a.txt", "b.txt"])
        },
        Harness::labels_seen,
    );

    let index = std::fs::read(repo.join(".git/index")).unwrap();
    std::fs::write(repo.join(".git/index"), "garbage").unwrap();
    ui.click("diff-refresh");
    ui.wait_until("why the read failed", |window, _, _| {
        is_visible(window, "diff-failed-notice")
    });
    shows(&mut ui, "the changes still", &["a.txt", "b.txt"]);
    ui.act(|window, _| {
        assert!(is_visible(window, "diff-summary"));
    });
    shots(&mut ui, "failed");
    std::fs::write(repo.join(".git/index"), index).unwrap();
    ui.click("diff-retry");
    ui.wait_until("a good read", |window, _, _| {
        !is_visible(window, "diff-failed-notice")
    });
}
