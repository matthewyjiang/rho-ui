//! The card of the title bar's projects (`title_bar/project_card.rs`), as
//! the pointer, the keyboard and a finger open it.

use gpui_kit::{point, Point};
use rho_ui_core::{fake_daemon::Pose, GitHead};

use super::*;
use crate::{desktop::Handed, local::test::git};

/// The remote machine of the test that needs one.
const HOST: &str = "node0";

const NAMES: &str = "title-project-names";

fn on(branch: &str) -> GitHead {
    GitHead::Branch {
        reference: format!("refs/heads/{branch}"),
    }
}

/// `path` in this machine's home, whose folders show as `~`.
fn home(path: &str) -> PathBuf {
    platform::home_dir().expect("a home").join(path)
}

/// What the card says of [`home`]'s `path`, in this system's separators.
fn folder(path: &str) -> String {
    format!("Folder {}", Path::new("~").join(path).display())
}

fn origin(name: &str) -> String {
    format!("https://github.com/matthewyjiang/{name}.git")
}

/// Puts the checkout of `matthewyjiang/<name>` at `~/code/<name>` on
/// `daemon`, or switches the one there to `branch`.
fn checkout(daemon: &FakeDaemon, name: &str, branch: &str) -> PathBuf {
    let dir = home(&format!("code/{name}"));
    daemon.add_checkout(&dir, &dir, on(branch), Some(&origin(name)));
    dir
}

/// Opens the app on `daemon`, on this machine alone or beside [`HOST`]'s
/// `remote`, and shows session `id` of `machine`, whose bar names `names`.
fn open(
    test: &'static str,
    daemon: FakeDaemon,
    remote: Option<&FakeDaemon>,
    (machine, id): (&str, &str),
    names: &str,
) -> Harness {
    keep(remote.unwrap_or(&daemon), &[id]);
    let mut machines = Machines {
        window: Some(size(px(1200.), px(800.))),
        ..Machines::default()
    };
    if let Some(remote) = remote {
        machines.settings.machines = vec![RemoteMachine::new(HOST)];
        machines.remote_sockets = vec![(HOST.to_owned(), remote.socket().to_path_buf())];
    }
    let mut ui = Harness::open_with(test, daemon.target(), Some(daemon), machines);
    let row = SharedString::from(format!("session-{machine}-{id}"));
    ui.wait_until("the session's row", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    // The names are the folders' until the repositories are read.
    ui.wait_until("the projects, read", |window, cx, app| {
        let heading = window.try_find(NAMES);
        heading.is_some_and(|element| element.label() == Some(names))
            && app.active_session().is_some_and(|view| {
                let projects = view.read(cx).projects(cx);
                projects.iter().any(|project| project.head().is_some())
            })
    });
    ui.settle();
    ui
}

/// A lead in rho and rho-ui, on this machine.
fn two_projects(test: &'static str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let projects = [
        checkout(&daemon, "rho", "main"),
        checkout(&daemon, "rho-ui", "feat/title-card"),
    ];
    let lead = home(".rho/leads/card");
    daemon.save_lead("lead", &lead, "Ship the next release", &projects);
    open(test, daemon, None, ("local", "lead"), "rho + rho-ui")
}

/// A session in rho-ui's main checkout, on this machine.
fn one_project(test: &'static str) -> Harness {
    let daemon = FakeDaemon::start(Script::default());
    let dir = checkout(&daemon, "rho-ui", "main");
    daemon.save_session("one", &dir, "Fix the title bar");
    open(test, daemon, None, ("local", "one"), "rho-ui")
}

fn point_at(ui: &mut Harness, position: Point<Pixels>, held: Option<MouseButton>) {
    ui.act(|window, cx| window.pointer_move(position, held, cx));
}

/// Moves the pointer from `from` to `to` at 40 px a second, slower than a
/// hand that means to get there, and says whether the card showed: each
/// change on the way.
fn drift(
    ui: &mut Harness,
    (from, to): (Point<Pixels>, Point<Pixels>),
    held: Option<MouseButton>,
) -> Vec<bool> {
    let way = to - from;
    let steps = (way.x.abs().max(way.y.abs()) / px(2.)).ceil();
    let mut seen = Vec::new();
    let mut step = 0.;
    while step <= steps {
        point_at(ui, from + way * (step / steps), held);
        ui.cx.advance_clock(Duration::from_millis(50));
        seen.push(has_card(ui));
        step += 1.;
    }
    seen.dedup();
    seen
}

/// Rests the pointer on the projects until their card shows.
fn hover_card(ui: &mut Harness) {
    let names = ui.bounds_of(NAMES).center();
    point_at(ui, names, None);
    ui.settle();
    assert!(has_card(ui), "the pointer rests on the projects");
}

/// Moves the pointer off the projects and the card, which then closes.
fn leave(ui: &mut Harness) {
    point_at(ui, point(px(900.), px(500.)), None);
    ui.settle();
    assert!(!has_card(ui), "the pointer left");
}

fn shows(ui: &mut Harness, id: &'static str) -> bool {
    ui.frame();
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, id))
        .expect("window is open")
}

fn has_card(ui: &mut Harness) -> bool {
    shows(ui, "project-card")
}

fn page(name: &str) -> Handed {
    Handed::Page(format!("https://github.com/matthewyjiang/{name}"))
}

fn wait_for_new_session(ui: &mut Harness) {
    ui.wait_until("a new session's page", |window, _, _| {
        is_visible(window, "draft-view")
    });
    ui.settle();
}

/// A slow pointer gets from the names into the card and to a button in it: the
/// card stays while it is in the gap between them, stops there, or crosses
/// the bar past the names on its way to a button at the card's right.
#[test]
fn the_card_waits_for_a_pointer_on_its_way_to_it() {
    let mut ui = two_projects("project-card-way");
    let names = ui.bounds_of(NAMES).center();
    hover_card(&mut ui);
    assert!(!shows(&mut ui, "tooltip"), "the card is all that shows");
    let target = ui.bounds_of("project-card-0-open").center();
    assert!(target.x > ui.bounds_of(NAMES).right(), "past the names");
    assert_eq!(drift(&mut ui, (names, target), None), [true]);
    ui.act(|window, cx| window.click("project-card-0-open", cx));
    assert_eq!(*ui.handed.borrow(), [page("rho")]);
    assert!(!has_card(&mut ui), "its button put it away");
    leave(&mut ui);

    hover_card(&mut ui);
    let bar = ui.bounds_of("title-bar").bottom();
    let card = ui.bounds_of("project-card").top();
    let gap = point(names.x, bar + px(2.));
    assert!(gap.y < card, "between the bar and the card");
    assert_eq!(drift(&mut ui, (names, gap), None), [true]);
    ui.settle();
    assert!(has_card(&mut ui), "it stopped in the gap");
    leave(&mut ui);
}

/// A pointer that only crosses the projects, however slowly, opens nothing,
/// nor does one that holds a button down, as to drag the window or a
/// selection, even as it rests there.
#[test]
fn the_card_stays_away_from_a_pointer_passing_by() {
    let mut ui = two_projects("project-card-pass");
    let bar = ui.bounds_of("title-bar");
    let names = ui.bounds_of(NAMES).center();
    let left = point(bar.left() - px(40.), names.y);
    let right = point(bar.right() - px(8.), names.y);
    let above = point(names.x, px(0.));
    let below = point(names.x, bar.bottom() + px(80.));
    for (way, path) in [
        ("to the window's buttons", (left, right)),
        ("to the sidebar", (right, left)),
        ("down to the page", (above, below)),
    ] {
        assert_eq!(drift(&mut ui, path, None), [false], "{way}");
    }

    let held = Some(MouseButton::Left);
    let title = ui.bounds_of("title-text").center();
    ui.act(|window, cx| window.pointer_down(title, MouseButton::Left, cx));
    assert_eq!(drift(&mut ui, (title, names), held), [false]);
    ui.settle();
    assert!(!has_card(&mut ui), "a drag rests on them");
    ui.act(|window, cx| window.pointer_up(names, MouseButton::Left, cx));
}

/// A click on the projects starts a session with the card open or about to,
/// and neither bar's card comes over what it opened while the pointer
/// stays.
#[test]
fn a_click_on_the_projects_is_no_look_at_them() {
    let mut ui = one_project("project-card-click");
    let names = ui.bounds_of(NAMES).center();
    for card in [true, false] {
        if card {
            hover_card(&mut ui);
        } else {
            point_at(&mut ui, names, None);
        }
        ui.act(|window, cx| {
            window.pointer_down(names, MouseButton::Left, cx);
            window.pointer_up(names, MouseButton::Left, cx);
        });
        wait_for_new_session(&mut ui);
        assert!(!has_card(&mut ui), "the card was open: {card}");
        close_project_window(&mut ui);
        ui.act(|window, cx| window.click("session-local-one", cx));
        ui.wait_for_label("session-title", "Fix the title bar");
        leave(&mut ui);
    }
}

/// The key opens the card from the composer with the keyboard on its first
/// button, Tab goes to the next, Enter presses it, and Escape or the key
/// again closes the card and gives the composer the keyboard back. The
/// command palette opens it too.
#[test]
fn the_keyboard_opens_the_card_and_gets_its_place_back() {
    let focused = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, cx| window.focused(cx))
            .expect("window is open")
    };
    let press = |ui: &mut Harness, key: &'static str| {
        ui.act(|window, cx| window.press(key, cx));
        ui.settle();
    };
    let mut ui = two_projects("project-card-keys");
    ui.focus_composer();
    let composer = focused(&mut ui);
    assert!(composer.is_some());
    for closes in ["escape", "secondary-i"] {
        press(&mut ui, "secondary-i");
        assert!(has_card(&mut ui));
        shots(&mut ui, "focus");
        press(&mut ui, closes);
        assert!(!has_card(&mut ui), "{closes}");
        assert_eq!(focused(&mut ui), composer, "{closes}");
    }

    press(&mut ui, "secondary-i");
    press(&mut ui, "enter");
    ui.click("show-commands");
    ui.settle();
    ui.act(|window, cx| window.input("Show project", cx));
    click_label(&mut ui, "Show project");
    ui.settle();
    assert!(has_card(&mut ui));
    press(&mut ui, "tab");
    press(&mut ui, "enter");
    assert_eq!(*ui.handed.borrow(), [page("rho"), page("rho-ui")]);
    assert!(!has_card(&mut ui));
}

/// A finger's tap on the projects opens the card instead of starting a
/// session, a second closes it, and the card's button starts one.
#[test]
fn a_tap_opens_the_card_which_offers_the_click() {
    let mut ui = one_project("project-card-touch");
    scale_window(&mut ui, 100, (390., 800.));
    let names = SharedString::from(NAMES);
    for open in [true, false, true] {
        history::tap(&mut ui, &names);
        ui.settle();
        assert_eq!(has_card(&mut ui), open);
    }
    shots(&mut ui, "tapped");
    history::tap(&mut ui, &"project-card-start".into());
    wait_for_new_session(&mut ui);
    assert!(!has_card(&mut ui));
}

/// What one project's part of the card says: its lines, as assistive
/// technology reads them, and whether it has the button.
fn says(ui: &mut Harness, ix: usize) -> (Vec<String>, bool) {
    let lines = ["branch", "commit", "place"];
    let ids = lines.map(|line| SharedString::from(format!("project-card-{ix}-{line}")));
    let lines = ids.into_iter().filter_map(|id| ui.label(id)).collect();
    let button = ui.label(SharedString::from(format!("project-card-{ix}-open")));
    (lines, button.is_some())
}

/// The card says what is known of each project and leaves the rest out: a
/// commit where no branch is checked out, no head outside git, and no
/// button without a web address.
#[test]
fn the_card_says_only_what_is_known() {
    let daemon = FakeDaemon::start(Script::default());
    let commit = GitHead::Detached {
        commit: "3f9c2d17a0b4".to_owned(),
    };
    let docs = home("code/docs");
    daemon.add_checkout(&docs, &docs, commit, Some("git@github.com:acme/docs.git"));
    let sketches = home("code/sketches");
    daemon.add_checkout(&sketches, &sketches, on("try-layouts"), None);
    let long = "feat/show-branch-place-and-repository-in-a-card-on-the-title-bar";
    let project = checkout(&daemon, "rho-ui", "main");
    let tree = home(".rho/worktrees/rho-ui-4c1d9e02");
    daemon.add_checkout(&tree, &project, on(long), Some(&origin("rho-ui")));
    let projects = [tree, docs, home("code/notes"), sketches];
    let lead = home(".rho/leads/card");
    daemon.save_lead("lead", &lead, "Ship the next release", &projects);
    let names = "rho-ui + 3 more";
    let mut ui = open("project-card-facts", daemon, None, ("local", "lead"), names);
    hover_card(&mut ui);
    shots(&mut ui, "many");
    let branch = format!("Branch {long}");
    let expected: [(&[&str], bool); 4] = [
        (&[&branch, "Worktree"], true),
        (&["Commit 3f9c2d1", &folder("code/docs")], true),
        (&[&folder("code/notes")], false),
        (&["Branch try-layouts", &folder("code/sketches")], false),
    ];
    for (ix, (lines, button)) in expected.into_iter().enumerate() {
        let lines: Vec<String> = lines.iter().map(|&line| line.to_owned()).collect();
        assert_eq!(says(&mut ui, ix), (lines, button), "project {ix}");
    }
    assert!(!shows(&mut ui, "project-card-machine"), "the only machine");
}

/// With more than one machine, the card says which one the session is on.
#[test]
fn the_card_names_the_machine_beside_others() {
    let remote = FakeDaemon::start(Script::default());
    let dir = checkout(&remote, "rho-ui", "main");
    remote.save_session("far", &dir, "Fix the title bar");
    let local = FakeDaemon::start(Script::default());
    let mut ui = open(
        "project-card-machine",
        local,
        Some(&remote),
        (HOST, "far"),
        "rho-ui",
    );
    hover_card(&mut ui);
    shots(&mut ui, "remote");
    assert_eq!(
        ui.label("project-card-machine").as_deref(),
        Some("On node0")
    );
}

/// A draft's card says where the session will work: with a new worktree
/// chosen, no branch, as rho makes it when the session starts.
#[test]
fn a_drafts_card_names_no_branch_of_a_worktree_to_come() {
    let mut ui = one_project("project-card-draft");
    ui.click("title-project");
    wait_for_new_session(&mut ui);
    close_project_window(&mut ui);
    for (choice, expected) in [
        ("Local", &["Branch main", &folder("code/rho-ui")][..]),
        ("New worktree", &["New worktree"]),
    ] {
        ui.click("project-checkout");
        click_label(&mut ui, choice);
        ui.settle();
        leave(&mut ui);
        hover_card(&mut ui);
        assert_eq!(says(&mut ui, 0).0, expected, "{choice}");
    }
    shots(&mut ui, "draft");
}

/// The branch a turn switched to shows as the turn ends: the clock stands
/// still, so no timed read finds it.
#[test]
fn a_branch_switched_in_a_turn_shows_as_it_ends() {
    let mut ui = one_project("project-card-turn");
    hover_card(&mut ui);
    assert_eq!(says(&mut ui, 0).0[0], "Branch main");
    ui.fake().pose("one", Pose::Working);
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    // Its end is a change only once the view drew the turn.
    ui.frame();
    checkout(ui.fake(), "rho-ui", "feat/one");
    ui.fake().finish("one");
    ui.wait_until("the new branch", |window, _, _| {
        window
            .try_find("project-card-0-branch")
            .is_some_and(|line| line.label() == Some("Branch feat/one"))
    });
}

/// `folder/name`, a repository on `branch` of `acme/<name>`, on the test's
/// disk, where the daemon looks for the repositories a folder holds.
fn repository(folder: &Path, name: &str, branch: &str) {
    let dir = folder.join(name);
    std::fs::create_dir_all(&dir).expect("a folder");
    git(&dir, &["init", "-q", "-b", branch]);
    let origin = format!("https://github.com/acme/{name}.git");
    git(&dir, &["remote", "add", "origin", &origin]);
}

/// The names in the card, below the first, sorted: the daemon has the last
/// used first.
fn held(ui: &mut Harness) -> Vec<String> {
    let mut names = Vec::new();
    ui.act(|window, _| {
        let at = |ix| SharedString::from(format!("project-card-{ix}-open"));
        let labels = (1..).map(|ix| label_of(window, at(ix)));
        names = labels.map_while(|label| label).collect();
    });
    names.sort();
    names
}

/// The card of a folder that holds repositories shows the folder, then each
/// of them, while the bar goes on naming the folder. A turn's end finds one
/// cloned and a branch switched in it; the clock stands still, so no timed
/// read does. Tab brings a button past the card's end into view.
#[test]
fn the_card_names_the_repositories_a_folder_holds() {
    let dir = tempfile::tempdir().expect("a folder");
    let folder = platform::canonicalize(dir.path())
        .expect("a folder")
        .join("work");
    let names = ["app", "billing", "docs", "icons", "site", "tools"];
    for name in names {
        repository(&folder, name, "main");
    }
    // One of the same name that holds nothing.
    let empty = dir.path().join("empty/work");
    std::fs::create_dir_all(&empty).expect("a folder");
    let daemon = FakeDaemon::start(Script::default());
    daemon.save_session("one", &folder, "Round to the cent");
    daemon.save_session("empty", &empty, "Round to the cent");
    keep(&daemon, &["one", "empty"]);
    let mut ui = Harness::open_with(
        "project-card-folder",
        daemon.target(),
        Some(daemon),
        Machines::default(),
    );
    ui.click("session-local-empty");
    ui.wait_for_label(NAMES, "work");
    ui.settle();
    let title = ui.bounds_of("session-title");
    ui.click("session-local-one");
    ui.wait_for_label(NAMES, "work");
    hover_card(&mut ui);
    let labels = |names: &[&str]| -> Vec<String> {
        let label = |name: &&str| format!("Open {name}’s repository");
        names.iter().map(label).collect()
    };
    ui.wait_until("the repositories, read", |window, _, _| {
        is_visible(window, "project-card-1-branch")
    });
    assert_eq!(held(&mut ui), labels(&names));
    assert_eq!(
        ui.bounds_of("session-title"),
        title,
        "the bar has the folder"
    );
    let (lines, button) = says(&mut ui, 0);
    assert_eq!((lines.len(), button), (1, false), "the folder: {lines:?}");
    let (lines, _) = says(&mut ui, 1);
    assert_eq!(lines[0], "Branch main");
    shots(&mut ui, "many");

    ui.fake().pose("one", Pose::Working);
    ui.wait_for_session("the turn", |session| session.state().is_busy());
    ui.frame();
    repository(&folder, "api", "feat/refunds");
    ui.fake().finish("one");
    ui.wait_until("the clone", |window, _, _| {
        (1..=7).any(|ix| {
            let branch = SharedString::from(format!("project-card-{ix}-branch"));
            label_of(window, branch).as_deref() == Some("Branch feat/refunds")
        })
    });
    assert_eq!(held(&mut ui).len(), 7);
    assert_eq!(ui.label(NAMES).as_deref(), Some("work"));
    leave(&mut ui);

    ui.act(|window, cx| window.press("secondary-i", cx));
    ui.settle();
    ui.act(|window, _| assert!(!is_visible(window, "project-card-7-open")));
    for _ in 0..6 {
        ui.act(|window, cx| window.press("tab", cx));
    }
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "project-card-7-open")));
}
