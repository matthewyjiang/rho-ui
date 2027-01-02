//! The Changes tab of a pull request
//! (`right_panel/pull_request/changes.rs`).

use rho_ui_core::{
    fake_daemon::{FakeChanges, HostMethods, WIDGETS_HEAD},
    LeftOutFile, LeftOutWhy, PullRequestThreadSide,
};

use super::{changed_files::settle, *};
use crate::right_panel::SeenChanges;

/// The head after more commits.
const NEWER_HEAD: &str = "9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b";

fn id() -> PullRequestId {
    PullRequestId::new("github.com", "acme", "widgets", 12)
}

/// A patch that adds 80 lines, each named after `path`, `with` lines first.
fn added(path: &str, with: &[&str]) -> String {
    let lines = (1..=80).map(|n| format!("// {path} {n}"));
    let lines: Vec<String> = with.iter().map(ToString::to_string).chain(lines).collect();
    let count = lines.len();
    let lines: String = lines
        .iter()
        .flat_map(|line| ["+", line.as_str(), "\n"])
        .collect();
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n\
         @@ -0,0 +1,{count} @@\n{lines}"
    )
}

/// The changes of `patches`, in the forge's order, with no file left out.
fn patch(patches: &[String]) -> FakeChanges {
    FakeChanges::Patch {
        files: patches.len().try_into().expect("a few"),
        patch: patches.concat(),
        left_out: Vec::new(),
    }
}

/// What the tab shows, once it was read.
fn seen(ui: &mut Harness) -> SeenChanges {
    let app = ui.app.clone();
    ui.cx
        .update(|cx| app.read(cx).pr_changes(cx))
        .unwrap_or_default()
}

/// Waits until the tab lists files, and drew what it is to show.
fn wait_for_files(ui: &mut Harness) {
    ui.wait_until("the files", |window, cx, app| {
        app.pr_changes(cx)
            .is_some_and(|seen| !seen.listed.is_empty())
            && is_visible(window, "pull-request-files")
    });
    settle(ui);
}

fn pick_file(ui: &mut Harness, row: &'static str) {
    ui.click(row);
    settle(ui);
}

fn has_tab(window: &Window, label: &str) -> bool {
    let tabs = window.find_all_by_role(gpui_kit::Role::Tab);
    tabs.iter()
        .any(|tab| tab.visible() && tab.label() == Some(label))
}

/// The changes are read once, when they first show, however often the user
/// leaves while the forge is slow. All its files are in the list, a folder's
/// own before those of the folders in it, or said to be missing.
#[test]
fn a_prs_changes_are_read_once_and_name_or_count_every_file() {
    let (mut ui, _) = open_pr_surface("pr-changes", None);
    let patches = ["src/widgets/render.rs", "src/lib.rs", "README.md"].map(|path| added(path, &[]));
    let left_out = |path: &str, why| LeftOutFile::new(path, 9000, 1, why);
    ui.fake().set_changes(
        id(),
        FakeChanges::Patch {
            files: 1206,
            patch: patches.concat(),
            left_out: vec![
                left_out("data/big.json", LeftOutWhy::NoText),
                left_out("data/odd.json", LeftOutWhy::Unknown),
            ],
        },
    );
    ui.fake().hold(Answers::ForgeDiffs);
    assert_eq!(ui.fake().changes_asked(), [], "not before they show");
    ui.click("pull-request-size");
    ui.wait_until("the changes under way", |window, _, _| {
        is_visible(window, "pull-request-changes")
    });
    ui.wait_for_daemon("the read", |daemon| {
        daemon.waiting(Answers::ForgeDiffs) == 1
    });
    ui.click("pr-back");
    ui.click("pr-github.com/acme/widgets#12");
    ui.act(|window, cx| window.hover("panel-tab-pull-request", cx));
    ui.click("close-panel-tab-pull-request");
    ui.click("open-surface-pull-request");
    ui.click("pr-github.com/acme/widgets#12");
    show_pr_tab(&mut ui, "Pull request changes");
    ui.fake().release(Answers::ForgeDiffs);
    wait_for_files(&mut ui);
    assert_eq!(ui.fake().changes_asked(), [id()]);
    let listed = seen(&mut ui).listed;
    let listed: Vec<(&str, bool)> = listed
        .iter()
        .map(|(path, is)| (path.as_str(), *is))
        .collect();
    assert_eq!(
        listed,
        [
            ("README.md", true),
            ("src/lib.rs", true),
            ("src/widgets/render.rs", true),
            ("data/big.json", false),
            ("data/odd.json", false),
        ]
    );
    ui.act(|window, _| {
        let said =
            label_of(window, "pull-request-changes-unshown").expect("it says what is missing");
        assert!(said.contains("1,201"), "{said}");
    });
    ui.shot("left-out");
}

/// New commits change nothing under the reader until Refresh, which leaves
/// them at their line with the same files folded. A summary older than what
/// was read isn't news.
#[test]
fn new_commits_wait_for_refresh_which_keeps_the_readers_place() {
    let (mut ui, key) = open_pr_surface("pr-changes-newer", None);
    let paths = ["a.rs", "b.rs", "c.rs"];
    ui.fake()
        .set_changes(id(), patch(&paths.map(|path| added(path, &[]))));
    show_pr_tab(&mut ui, "Pull request changes");
    wait_for_files(&mut ui);
    pick_file(&mut ui, "changed-file-b.rs");
    let before = seen(&mut ui);
    assert_eq!(before.marked.as_deref(), Some("b.rs"));

    let push = |ui: &mut Harness, head: &str| {
        ui.fake().edit_pull_request_details(|detail| {
            head.clone_into(&mut detail.summary.head_oid);
        });
    };
    let hear = |ui: &mut Harness, head: &str| {
        ui.fake().edit_pull_requests(&key.id, |set| {
            let found = set.branch.as_mut().map(|branch| &mut branch.lookup);
            if let Some(rho_ui_core::BranchLookup::Found { pull_request }) = found {
                head.clone_into(&mut pull_request.head_oid);
            }
        });
    };
    let newer = [
        added("0.rs", &[]),
        added("a.rs", &["// New."]),
        added("b.rs", &[]),
        added("c.rs", &[]),
    ];
    ui.fake().set_changes(id(), patch(&newer));
    push(&mut ui, NEWER_HEAD);
    hear(&mut ui, NEWER_HEAD);
    ui.wait_until("the notice", |window, _, _| {
        is_visible(window, "pull-request-changes-newer")
    });
    assert_eq!(seen(&mut ui), before);
    assert_eq!(ui.fake().changes_asked().len(), 1);
    ui.shot("newer");
    ui.click("pull-request-changes-refresh");
    ui.wait_until("the new file", |window, cx, app| {
        app.pr_changes(cx)
            .is_some_and(|seen| seen.listed.len() == 4)
            && window.try_find("pull-request-changes-newer").is_none()
    });
    settle(&mut ui);
    let after = seen(&mut ui);
    assert_eq!((&after.top, &after.marked), (&before.top, &before.marked));

    // Read again at a head the summary has yet to hear of.
    push(&mut ui, WIDGETS_HEAD);
    let shows = ui.fake().pull_request_shows(&key.id).len();
    ui.fake().hold(Answers::PullRequestShows);
    click_pr_menu_item(&mut ui, "Refresh");
    ui.wait_for_daemon("the changes read again", |daemon| {
        daemon.changes_asked().len() == 3
    });
    settle(&mut ui);
    ui.act(|window, _| {
        assert!(window.try_find("pull-request-changes-newer").is_none());
    });
    hear(&mut ui, WIDGETS_HEAD);
    ui.fake().release(Answers::PullRequestShows);
    ui.wait_for_daemon("the summary read", |daemon| {
        daemon.pull_request_shows(&key.id).len() > shows
            && daemon.waiting(Answers::PullRequestShows) == 0
    });
    settle(&mut ui);
    ui.act(|window, _| {
        assert!(window.try_find("pull-request-changes-newer").is_none());
    });

    // Another head isn't news while the summary can't be read: it may be
    // the older one.
    let fail = |ui: &mut Harness, trouble: Option<PullRequestTrouble>| {
        ui.fake().edit_pull_requests(&key.id, |set| {
            let branch = set.branch.as_mut().expect("its branch");
            branch.trouble.clone_from(&trouble);
        });
    };
    let shows = ui.fake().pull_request_shows(&key.id).len();
    fail(&mut ui, Some(PullRequestTrouble::NotInstalled));
    ui.wait_until("the trouble", |window, _, _| {
        is_visible(window, "pull-request-trouble")
    });
    hear(&mut ui, NEWER_HEAD);
    ui.wait_for_daemon("the summary asked for", |daemon| {
        daemon.pull_request_shows(&key.id).len() > shows
    });
    settle(&mut ui);
    ui.act(|window, _| {
        assert!(window.try_find("pull-request-changes-newer").is_none());
    });
    fail(&mut ui, None);
    ui.wait_until("the notice, once it was read", |window, _, _| {
        is_visible(window, "pull-request-changes-newer")
    });
}

/// The tab isn't there on a rho that can't read changes, nor again once a
/// forge's adapter said that it can't, until it reconnects. A read that failed
/// can be tried again.
#[test]
fn a_pr_has_the_tab_only_where_its_changes_can_be_read() {
    let script = Script {
        host: HostMethods::NoWrite,
        ..Script::default()
    };
    let pictures = serve_pictures();
    let (mut ui, _) = open_pr_session_on("pr-changes-old-rho", script, None, |fake, session| {
        fake.open_pull_request(session, &pictures);
    });
    show_branch_pr(&mut ui);
    ui.act(|window, _| {
        assert!(has_tab(window, "Conversation") && !has_tab(window, "Pull request changes"));
    });
    // Some news knows the PR by id, but its files still need the browser.
    let url = "https://github.com/acme/widgets/pull/12/files".to_owned();
    let link = crate::link::Link::PullRequest {
        id: id(),
        url: url.clone(),
    };
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("the PR's session");
        view.update(cx, |view, cx| view.open_link(link, window, cx));
    });
    assert_eq!(*ui.handed.borrow(), [crate::desktop::Handed::Page(url)]);
    // Nor does that rho read a PR no session has.
    ui.handed.take();
    let url = pr_tree::open_link(&mut ui, "acme/widgets/pull/99");
    assert_eq!(*ui.handed.borrow(), [crate::desktop::Handed::Page(url)]);

    let (mut ui, _) = open_pr_surface("pr-changes-cant", None);
    show_pr_tab(&mut ui, "Pull request changes");
    ui.wait_until("why it failed", |window, _, _| {
        is_visible(window, "pull-request-changes-retry")
    });
    ui.fake().set_changes(id(), FakeChanges::Unsupported);
    ui.click("pull-request-changes-retry");
    ui.wait_until("that it can't", |window, _, _| {
        is_visible(window, "pull-request-changes-page")
    });
    ui.shot("unsupported");
    show_pr_tab(&mut ui, "Overview");
    ui.wait_until("no tab for them", |window, _, _| {
        !has_tab(window, "Pull request changes")
    });

    // Its adapter may have been updated since.
    ui.fake().set_changes(id(), patch(&[added("a.rs", &[])]));
    ui.fake().restart();
    ui.wait_until("the tab again", |window, _, _| {
        has_tab(window, "Pull request changes")
    });
    show_pr_tab(&mut ui, "Pull request changes");
    wait_for_files(&mut ui);
}

/// On a phone's page the file list opens in the diff's place, where Escape
/// clears its filter and then goes back to the diff, and doesn't shut the
/// panel too.
#[test]
fn escape_in_the_file_list_goes_back_to_the_diff() {
    let (mut ui, _) = open_pr_surface("pr-changes-escape", None);
    ui.fake().set_changes(
        id(),
        patch(
            &[
                "a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs", "g.rs", "h.rs", "i.rs",
            ]
            .map(|path| added(path, &[])),
        ),
    );
    show_pr_tab(&mut ui, "Pull request changes");
    wait_for_files(&mut ui);
    scale_window(&mut ui, 100, (390., 844.));
    settle(&mut ui);
    if ui.label("pull-request-files").is_none() {
        ui.toggle_panel_key();
        settle(&mut ui);
    }
    ui.click("pull-request-files");
    settle(&mut ui);
    let has_list = |ui: &mut Harness| ui.label("changed-file-a.rs").is_some();
    assert!(has_list(&mut ui));
    ui.shot("phone-list");
    ui.act(|window, cx| {
        window.press("secondary-f", cx);
        window.input("b.rs", cx);
    });
    settle(&mut ui);
    assert!(!has_list(&mut ui), "only b.rs is left");
    ui.act(|window, cx| window.press("escape", cx));
    settle(&mut ui);
    assert!(has_list(&mut ui));
    ui.act(|window, cx| window.press("escape", cx));
    settle(&mut ui);
    assert!(!has_list(&mut ui));
    assert!(
        ui.label("pull-request-files").is_some(),
        "the panel is open"
    );
}

/// The place of a thread on the code leads to its line in the changes, on
/// the side it is on, or to its file where the side isn't known. If the line
/// is gone the tab says so. The thread itself stays as it was.
#[test]
fn a_threads_place_leads_to_its_line() {
    let (mut ui, _) = open_pr_surface("pr-changes-thread", None);
    let kept: Vec<String> = (1..=80).map(|n| format!(" // kept {n}")).collect();
    let kept = kept.join("\n");
    let renamed = format!(
        "diff --git a/src/was.rs b/src/now.rs\nsimilarity index 90%\n\
         rename from src/was.rs\nrename to src/now.rs\n--- a/src/was.rs\n+++ b/src/now.rs\n\
         @@ -1,81 +1,80 @@\n{kept}\n-// removed 81\n"
    );
    let long = ["src/a.rs", "src/lib.rs", "src/z.rs"].map(|path| added(path, &[]));
    let short = "diff --git a/src/zz.rs b/src/zz.rs\n--- a/src/zz.rs\n+++ b/src/zz.rs\n\
         @@ -1 +1 @@\n-// old\n+// new\n";
    ui.fake()
        .set_changes(id(), patch(&[long.concat(), renamed, short.to_owned()]));
    let lead = |ui: &mut Harness, path: &str, line, side| {
        ui.fake().edit_pull_request_details(|detail| {
            let thread = &mut detail.threads[0];
            path.clone_into(&mut thread.path);
            (thread.line, thread.side) = (Some(line), side);
        });
        click_pr_menu_item(ui, "Refresh");
        show_pr_tab(ui, "Conversation");
        let name = path.rsplit('/').next().unwrap_or(path);
        let at = format!("{name}:{line}");
        ui.wait_until("the thread's place", |window, _, _| {
            label_of(window, "pull-request-thread-t1").is_some_and(|label| label.contains(&at))
        });
        ui.click("pull-request-code-t1");
        wait_for_files(ui);
        let is_gone = ui.label("pull-request-changes-astray").is_some();
        let at = seen(ui);
        // The line at the very top is under the file's name, pinned there.
        let top = at.top.expect("the diff is drawn");
        let top = top.rsplit(' ').next().and_then(|n| n.parse().ok());
        let is_there = top.is_some_and(|top: u32| (top..top + 5).contains(&line));
        (at.marked.unwrap_or_default(), is_there, is_gone)
    };
    let marks = |path: &str, is_there: bool, is_gone: bool| (path.to_owned(), is_there, is_gone);
    let (old, new) = (PullRequestThreadSide::Old, PullRequestThreadSide::New);
    assert_eq!(
        lead(&mut ui, "src/lib.rs", 40, Some(new)),
        marks("src/lib.rs", true, false)
    );
    assert_eq!(
        lead(&mut ui, "src/lib.rs", 1, None),
        marks("src/lib.rs", false, false)
    );
    assert_eq!(
        lead(&mut ui, "src/was.rs", 81, Some(old)),
        marks("src/now.rs", true, false)
    );
    assert_eq!(
        lead(&mut ui, "src/lib.rs", 700, Some(new)),
        marks("src/lib.rs", false, true)
    );
    // The diff can't start in its last file, which is short.
    let (marked, ..) = lead(&mut ui, "src/zz.rs", 1, None);
    assert_eq!(marked, "src/zz.rs");
    show_pr_tab(&mut ui, "Conversation");
    ui.act(|window, _| {
        assert!(window.try_find("pull-request-post-t1").is_none());
    });
}
