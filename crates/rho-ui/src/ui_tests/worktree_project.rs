//! A session in a worktree the daemon added is named after its repository,
//! as the machine's daemon reads it, not after the worktree's folder.

use super::*;

/// The machine the sessions run on, by host.
const HOST: &str = "workstation";

/// A worker an orchestrator started in a new worktree of rho-ui, on another
/// machine, as the `sessions` tool's `new` with `worktree: true` does. Its
/// title bar and the session search name rho-ui, the project the machine's
/// daemon reads the worktree as, while the session still works in the
/// worktree. On Windows, which finds no Unix path absolute, rho-ui never
/// asked the machine and named the worktree's folder.
#[test]
fn a_worktree_session_is_named_after_its_repository() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let project = Path::new("/home/me/code/rho-ui");
    remote.add_repo(project, "https://github.com/me/rho-ui.git");
    remote.save_session("orchestrator", project, "Ship rho-ui 0.16");
    let worktree = remote.start_session_in_worktree(
        "orchestrator",
        "worker",
        "Add MCP servers to the Machines graph",
        Started::Idle,
    );
    keep(&remote, &["orchestrator", "worker"]);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new(HOST)];
    let mut ui = Harness::open_with(
        "worktree-project",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![(HOST.to_owned(), socket)],
            ..Machines::default()
        },
    );
    let fold: &'static str = format!("session-{HOST}-orchestrator-fold").leak();
    ui.wait_until("the orchestrator over its fold", |window, _, _| {
        is_visible(window, fold)
    });
    ui.click(fold);
    let worker: &'static str = format!("session-{HOST}-worker").leak();
    ui.wait_until("the worker's row", |window, _, _| {
        is_visible(window, worker)
    });
    ui.click(worker);
    ui.wait_until("the worker's title bar, naming rho-ui", |window, _, _| {
        window
            .try_find("title-project-names")
            .and_then(|names| names.label().map(str::to_owned))
            .as_deref()
            == Some("rho-ui")
    });
    let app = ui.app.clone();
    let (cwd, root) = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let view = view.read(cx);
        let root = view
            .projects(cx)
            .first()
            .map(|own| own.root_path().to_owned());
        (view.live().cwd, root)
    });
    assert_eq!(cwd, worktree, "it works in its worktree");
    assert_eq!(root.as_deref(), Some(project), "of rho-ui's project");
    shots(&mut ui, "title");

    ui.act(|window, cx| window.press("secondary-shift-f", cx));
    ui.act(|window, cx| window.input("MCP", cx));
    // Past the wait for typing to settle.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_for_label("search-hit-0-project", "rho-ui");
    shots(&mut ui, "search");
}
