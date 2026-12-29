//! Starting a session or a lead from the app, as rho-ui's desktop starts
//! one from its draft, against rho-ui-core's fake daemon behind its fake
//! bridge: what a machine offers, opening the session, then following it
//! and sending its first prompt, as the app does.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use futures::FutureExt as _;
use rho_mobile_core::{
    Checkout, Client, ClientError, ClientEvent, ConnectionState, ListItem, NewSession,
    PermissionMode, PromptKey, ReasoningLevel, Runtime, SessionListing, StartChoices,
    StartSettings, TimelineRow, TurnState,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{runtimes::DEVIN_MODELS, Answers, FakeDaemon, Script},
    BridgeTarget, Daemon, DaemonTarget, ModelRef, Session, SessionId,
};
use smol::block_on;

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const WAIT: Duration = Duration::from_secs(10);

/// A fake daemon behind a fake bridge, whose machine's home and rho home
/// are folders of the test's own: `home/proj`, a git repository a saved
/// session worked in, and `rho/projects/cloned`, one in the clone folder.
struct Machine {
    fake: FakeDaemon,
    bridge: FakeBridge,
    dirs: tempfile::TempDir,
}

impl Machine {
    fn start() -> Self {
        let fake = FakeDaemon::start(Script::default());
        let bridge = FakeBridge::start(fake.socket(), TOKEN);
        let dirs = tempfile::tempdir().expect("a temporary directory");
        let machine = Self { fake, bridge, dirs };
        let project = machine.project();
        std::fs::create_dir_all(&project).expect("the project");
        let git = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&project)
            .status()
            .expect("git runs");
        assert!(git.success(), "git init");
        std::fs::create_dir_all(machine.rho_home().join("projects/cloned")).expect("a clone");
        std::fs::create_dir_all(machine.home().join("Notes")).expect("a folder");
        std::fs::create_dir_all(machine.home().join(".cache")).expect("a hidden folder");
        machine.fake.set_home(&machine.home());
        machine.fake.set_rho_home(&machine.rho_home());
        machine
            .fake
            .save_session("in-proj", &project, "work in proj");
        machine
    }

    /// The machine's home, its symlinks resolved, as the daemon answers.
    fn home(&self) -> PathBuf {
        real(self.dirs.path()).join("home")
    }

    fn rho_home(&self) -> PathBuf {
        real(self.dirs.path()).join("rho")
    }

    fn project(&self) -> PathBuf {
        self.home().join("proj")
    }

    /// A client connected to it, as `devbox`.
    async fn client(&self) -> Client {
        let client = Client::new();
        client
            .connect(&rho_mobile_core::Machine {
                id: "devbox".to_owned(),
                address: self.bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("a valid machine");
        until(&client, "connected", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Connected,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        client
    }

    /// Another client of the daemon, as rho's terminal UI is.
    async fn other_client(&self) -> Daemon {
        let target =
            BridgeTarget::with_token(self.bridge.address(), TOKEN.parse().expect("a token"));
        let (daemon, _events) = Daemon::connect_running(DaemonTarget::Bridge(target))
            .await
            .expect("the other client connects");
        daemon
    }

    /// The model session `id` runs on, as another client attaching to it
    /// reads it.
    async fn model(&self, id: &str) -> ModelRef {
        let daemon = self.other_client().await;
        let mut session = Session::new(SessionId::from(id));
        let attached = daemon
            .attach(session.id(), None)
            .await
            .expect("it attaches");
        session.attached(attached);
        let options = session.options().expect("the attach says its options");
        options.model().current().clone()
    }
}

fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).expect("a folder that is there")
}

/// Reads events until `want` picks one, failing the test after [`WAIT`].
async fn until<T>(
    client: &Client,
    what: &str,
    mut want: impl FnMut(ClientEvent) -> Option<T>,
) -> T {
    within(what, async {
        loop {
            if let Some(found) = want(client.next_event().await) {
                return found;
            }
        }
    })
    .await
}

async fn within<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

/// Waits until `fact` holds, yielding rather than sleeping: the fake
/// daemon and bridge run on threads of their own.
async fn until_fact(what: &str, mut fact: impl FnMut() -> bool) {
    within(what, async {
        while !fact() {
            smol::future::yield_now().await;
        }
    })
    .await;
}

/// Follows session `id`, and sends `text` as its first prompt, as the app
/// does once it opened it; returns its last reply once the turn ended.
async fn run(client: &Client, id: &str, text: &str) -> String {
    client.attach("devbox", id).await.expect("it attaches");
    client
        .prompt("devbox", id, text, Vec::new(), &PromptKey::new())
        .await
        .expect("the prompt starts its first turn");
    until(client, "the turn's end", |event| match event {
        ClientEvent::TurnChanged {
            state: TurnState::Idle,
            session,
            ..
        } if session == id => Some(()),
        _ => None,
    })
    .await;
    let timeline = client.timeline("devbox", id).expect("attached");
    match timeline.rows.last() {
        Some(TimelineRow::Agent { text, .. }) => text.clone(),
        other => panic!("the timeline ends in {other:?}"),
    }
}

/// The next list that draws session `id` as `pick` picks it.
async fn listed(
    client: &Client,
    id: &str,
    pick: impl Fn(&ListItem) -> Option<u32>,
) -> SessionListing {
    let drawn = |list: &SessionListing| {
        list.sections
            .iter()
            .flat_map(|section| &section.lines)
            .filter_map(|line| pick(&line.item))
            .any(|ix| list.rows[usize::try_from(ix).expect("an index")].id == id)
    };
    if drawn(&client.sessions()) {
        return client.sessions();
    }
    until(client, &format!("{id} is listed"), |event| match event {
        ClientEvent::SessionsChanged { list } if drawn(&list) => Some(list),
        _ => None,
    })
    .await
}

fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A mounted badge follows repository updates, even when neither the
/// project's name nor its root changes. A broken replacement must not
/// leave the last good image on screen.
#[test]
fn project_icon_follows_the_repository() {
    let machine = Machine::start();
    let icon = machine.project().join("favicon.svg");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><style>rect{fill:red} @media (prefers-color-scheme: dark) {rect{fill:blue}}</style><rect width="12" height="12"/></svg>"#;
    std::fs::write(&icon, svg).unwrap();
    block_on(async {
        let client = machine.client().await;
        let root = path(&machine.project());
        client.start_choices("devbox").await.unwrap();
        // Lose the file between discovery and reading. Restoring it keeps
        // the same timestamp, so the next discovery must retry the read.
        let hidden = machine.project().join("hidden.svg");
        std::fs::rename(&icon, &hidden).unwrap();
        let (tx, rx) = smol::channel::unbounded();
        let watch = |dark| {
            let scheme = if dark {
                rho_mobile_core::IconScheme::Dark
            } else {
                rho_mobile_core::IconScheme::Light
            };
            let tx = tx.clone();
            client
                .project_badge("devbox", &root, scheme)
                .unwrap()
                .watch(move |pixels| {
                    tx.try_send((dark, pixels.map(|(_, _, rgba)| rgba[..4].to_vec())))
                        .unwrap();
                })
        };
        let verify = async {
            for _ in 0..2 {
                assert_eq!(rx.recv().await.unwrap().1, None);
            }
            std::fs::rename(&hidden, &icon).unwrap();
            client.start_choices("devbox").await.unwrap();
            let mut colors = [rx.recv().await.unwrap(), rx.recv().await.unwrap()];
            colors.sort_by_key(|(dark, _)| *dark);
            assert_eq!(
                colors,
                [
                    (false, Some(vec![255, 0, 0, 255])),
                    (true, Some(vec![0, 0, 255, 255]))
                ]
            );
            std::fs::write(&icon, "broken").unwrap();
            client.start_choices("devbox").await.unwrap();
            for _ in 0..2 {
                assert_eq!(rx.recv().await.unwrap().1, None);
            }
        };
        let watching = async {
            futures::join!(watch(false), watch(true));
            panic!("lost connection")
        };
        let timeout = async {
            smol::Timer::after(WAIT).await;
            panic!("badge did not update")
        };
        smol::future::race(verify, smol::future::race(watching, timeout)).await;
    });
}

/// A remounted row needs its pixels before the first paint, including
/// while the pairing is offline and before a fresh repository answer.
#[test]
fn project_icon_survives_reconnect_but_not_removal() {
    use rho_mobile_core::IconScheme::Light;
    let machine = Machine::start();
    let root = path(&machine.project());
    let icon = machine.project().join("favicon.svg");
    std::fs::write(&icon, r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><circle cx="4" cy="4" r="4"/></svg>"#).unwrap();
    block_on(async {
        let client = machine.client().await;
        client.start_choices("devbox").await.unwrap();
        let (tx, rx) = smol::channel::unbounded();
        let watch = client
            .project_badge("devbox", &root, Light)
            .unwrap()
            .watch(|pixels| {
                tx.try_send(pixels.is_some()).unwrap();
            });
        let verify = async {
            assert!(rx.recv().await.unwrap());
            let cached = || {
                client
                    .project_badge("devbox", &root, Light)
                    .unwrap()
                    .current()
            };
            let first = cached().expect("initial art");
            client.begin_suspend();
            client.suspend().await;
            assert_eq!(cached().as_ref(), Some(&first), "disconnected");
            client.resume_now();
            assert!(rx.recv().await.unwrap(), "before the fresh read");
            assert_eq!(cached().as_ref(), Some(&first), "reconnected");
            std::fs::remove_file(&icon).unwrap();
            client.start_choices("devbox").await.unwrap();
            while rx.recv().await.unwrap() {}
            assert!(cached().is_none(), "confirmed removal");
        };
        within(
            "badge across reconnect",
            smol::future::race(verify, async {
                watch.await;
                panic!("lost pairing")
            }),
        )
        .await;
    });
}

/// The machine offers the projects its sessions worked in, newest first,
/// each a repository's main checkout, then the clone folder's; and rho's
/// own loop first, with its models, then the runtimes it can or can't
/// run, Devin as the preview it is.
#[test]
fn offers_recent_projects_and_runtimes() {
    let machine = Machine::start();
    block_on(async {
        // Claude Code's adapter where the phone's PATH doesn't reach.
        machine
            .fake
            .install_claude_code(&machine.dirs.path().join("adapter"));
        let client = machine.client().await;
        let StartChoices {
            projects,
            runtimes,
            mode,
            home,
        } = client
            .start_choices("devbox")
            .await
            .expect("the machine answers");
        assert_eq!(home, Some(path(&machine.home())), "this rho reads folders");
        let listed: Vec<(&str, bool, bool)> = projects
            .iter()
            .map(|project| (project.name.as_str(), project.git, project.used.is_some()))
            .collect();
        // "proj" saved now; the fake's own sessions work in "/w/a" and
        // "/w/b", since January.
        assert_eq!(listed[0], ("proj", true, true), "{projects:#?}");
        assert_eq!(projects[0].path, path(&machine.project()));
        assert_eq!(listed.last(), Some(&("cloned", false, false)));
        assert!(
            projects.iter().all(|project| !project
                .path
                .starts_with(&path(&machine.rho_home().join("leads")))),
            "a lead's folder is no project: {projects:#?}"
        );

        assert_eq!(mode, Some(PermissionMode::Auto));
        assert!(runtimes[0].modes.contains(&PermissionMode::Plan));
        assert_eq!(runtimes[0].default_model.as_deref(), Some("Small"));
        assert!(runtimes[0].models[1].levels.contains(&ReasoningLevel::High));
        assert_eq!(runtimes[0].runtime, Runtime::Rho);
        assert_eq!(runtimes[0].label, "Rho");
        let models: Vec<&str> = runtimes[0]
            .models
            .iter()
            .map(|model| model.label.as_str())
            .collect();
        assert_eq!(models, ["Small", "Large", "Huge"]);
        let claude = runtimes
            .iter()
            .find(|choice| choice.runtime == Runtime::ClaudeCode)
            .expect("Claude Code is listed");
        assert!(claude.unavailable.is_some(), "no adapter on its PATH");
        let devin = runtimes
            .iter()
            .find(|choice| choice.runtime == Runtime::Devin)
            .expect("Devin is listed");
        assert_eq!(devin.label, "Devin preview");
        assert_eq!(devin.default_model.as_deref(), Some(DEVIN_MODELS[0].1));
        let models: Vec<&str> = devin.models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(models, DEVIN_MODELS.map(|(_, label)| label));
    });
}

/// A session started in a recent project, in a new worktree of it, on a
/// model picked before it opened: the daemon adds the worktree and runs
/// the session on that model, and once its first prompt went, it streams
/// and heads the list.
#[test]
fn starts_a_session_in_a_new_worktree_on_the_model_picked() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        let choices = client.start_choices("devbox").await.expect("choices");
        let large = (choices.runtimes[0].models.iter())
            .find(|model| model.label == "Large")
            .cloned();
        let id = client
            .open_session(
                "devbox",
                NewSession {
                    folder: choices.projects[0].path.clone(),
                    checkout: Checkout::NewWorktree,
                    runtime: Runtime::Rho,
                    settings: StartSettings {
                        model: large,
                        mode: Some(PermissionMode::Plan),
                        reasoning: Some(ReasoningLevel::High),
                    },
                },
            )
            .await
            .expect("the session opens")
            .session;
        assert_eq!(machine.fake.worktrees(), 1, "the daemon added a worktree");
        let cwd = machine.fake.cwd(&id).expect("the daemon has it");
        assert!(cwd.starts_with("/rho/worktrees"), "it works there: {cwd:?}");

        assert_eq!(run(&client, &id, "move").await, "Moved.");
        let settings = client.session_settings("devbox", &id).expect("settings");
        assert_eq!(settings.mode, Some(PermissionMode::Plan));
        assert_eq!(settings.reasoning, Some(ReasoningLevel::High));
        assert_eq!(machine.fake.prompts(&id), 1, "one turn");
        assert_eq!(machine.model(&id).await, ModelRef::new("fake", "large"));
        listed(&client, &id, |item| match *item {
            ListItem::Session { row, .. } => Some(row),
            _ => None,
        })
        .await;
    });
}

/// A session started in a project itself, on another runtime, on the
/// model it opens on: the daemon runs it there, and adds no worktree.
#[test]
fn starts_a_session_in_its_project_on_another_runtime() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        let new = || NewSession {
            folder: path(&machine.project()),
            checkout: Checkout::Local,
            runtime: Runtime::Antigravity,
            settings: StartSettings::default(),
        };
        let refused = client.open_session("devbox", new()).await;
        assert!(
            matches!(refused, Err(ClientError::Daemon { message }) if message.contains("Plan or Bypass"))
        );
        machine.fake.edit_agent_setting(
            "behavior.permission_mode",
            rho_ui_core::agent_settings::SettingValue::Text("plan".to_owned()),
        );
        let id = client
            .open_session("devbox", new())
            .await
            .expect("the session opens")
            .session;
        assert_eq!(machine.fake.asked_mode(), None);
        assert_eq!(machine.fake.asked_runtime(), Some(Runtime::Antigravity));
        assert_eq!(machine.fake.engine(&id), Some(Runtime::Antigravity));
        assert_eq!(machine.fake.worktrees(), 0);
        assert_eq!(machine.fake.cwd(&id), Some(machine.project()));
    });
}

/// A lead starts as rho-ui's desktop starts one: as the lead agent, in a
/// folder of its own in the rho home's `leads`, named from its first
/// prompt, reaching the projects picked. Once its first prompt went, the
/// list draws it among the leads.
#[test]
fn starts_a_lead_in_a_folder_named_from_its_first_prompt() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        let first = "Ship the parser fix";
        let id = client
            .open_lead(
                "devbox",
                vec![path(&machine.project())],
                first,
                StartSettings {
                    mode: Some(PermissionMode::Plan),
                    reasoning: Some(ReasoningLevel::Low),
                    ..StartSettings::default()
                },
            )
            .await
            .expect("the lead opens")
            .session;
        assert_eq!(machine.fake.agent(&id).as_deref(), Some("lead"));
        let folder = machine.rho_home().join("leads/ship-the-parser-fix");
        assert_eq!(machine.fake.cwd(&id), Some(folder.clone()));
        assert!(folder.is_dir(), "its folder was made");
        assert_eq!(machine.fake.added_dirs(&id), Some(vec![machine.project()]));

        assert_eq!(run(&client, &id, "move").await, "Moved.");
        let settings = client.session_settings("devbox", &id).expect("settings");
        assert_eq!(settings.mode, Some(PermissionMode::Plan));
        assert_eq!(settings.reasoning, Some(ReasoningLevel::Low));
        listed(&client, &id, |item| match *item {
            ListItem::Lead { row, .. } => Some(row),
            _ => None,
        })
        .await;

        // Another of the same name takes the next.
        let again = client
            .open_lead("devbox", Vec::new(), first, StartSettings::default())
            .await
            .expect("another lead opens")
            .session;
        assert_eq!(
            machine.fake.cwd(&again),
            Some(machine.rho_home().join("leads/ship-the-parser-fix-2"))
        );
    });
}

/// A start holds one write across its open, attach and first prompt: a
/// suspend meanwhile waits for the prompt's answer rather than closing in
/// the gap before the attach.
#[test]
fn a_suspend_during_a_start_waits_for_its_first_prompt() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        machine.fake.hold(Answers::Prompts);
        let write = client.hold_write("devbox").expect("the start's write");
        let id = client
            .open_session(
                "devbox",
                NewSession {
                    folder: path(&machine.project()),
                    checkout: Checkout::Local,
                    runtime: Runtime::Rho,
                    settings: StartSettings::default(),
                },
            )
            .await
            .expect("the session opens")
            .session;
        client.begin_suspend();
        let mut suspend = Box::pin(client.suspend());
        assert!(
            suspend.as_mut().now_or_never().is_none(),
            "the start's write is on its way"
        );

        client.attach("devbox", &id).await.expect("it attaches");
        let key = PromptKey::new();
        let mut prompt = Box::pin(client.prompt("devbox", &id, "move", Vec::new(), &key));
        assert!(
            prompt.as_mut().now_or_never().is_none(),
            "its answer is held"
        );
        machine.fake.release(Answers::Prompts);
        within("the first prompt", prompt)
            .await
            .expect("the first prompt starts its turn");
        assert!(
            suspend.as_mut().now_or_never().is_none(),
            "the start itself is still on its way"
        );
        drop(write);
        suspend.await;
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
    });
}

/// A start cut after its attach, before its first prompt is answered,
/// ends that prompt once the unsaved session is gone, rather than waiting
/// on every later attach.
#[test]
fn a_start_cut_before_its_first_prompt_ends_it() {
    let machine = Machine::start();
    block_on(async {
        let client = Arc::new(machine.client().await);
        let write = client.hold_write("devbox").expect("the start's write");
        let id = client
            .open_session(
                "devbox",
                NewSession {
                    folder: path(&machine.project()),
                    checkout: Checkout::Local,
                    runtime: Runtime::Rho,
                    settings: StartSettings::default(),
                },
            )
            .await
            .expect("the session opens")
            .session;
        client.attach("devbox", &id).await.expect("it attaches");

        machine.fake.hold(Answers::Prompts);
        let key = PromptKey::new();
        let prompting = {
            let client = Arc::clone(&client);
            let id = id.clone();
            std::thread::spawn(move || {
                block_on(client.prompt("devbox", &id, "move", Vec::new(), &key))
            })
        };
        until_fact("the first prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;
        client.suspend_now();
        until_fact("the cut attach is gone", || {
            machine.fake.followers(&id) == 0
        })
        .await;
        machine
            .other_client()
            .await
            .delete_session(&SessionId::from(id.as_str()))
            .await
            .expect("the unsaved session is discarded");
        assert!(!machine.fake.has_session(&id));
        client.resume_now();

        within("the cut first prompt", async {
            while !prompting.is_finished() {
                smol::future::yield_now().await;
            }
        })
        .await;
        let refused = prompting.join().expect("the prompt thread");
        assert!(
            matches!(refused, Err(ClientError::NotAttached { .. })),
            "{refused:?}"
        );
        assert_eq!(machine.fake.prompts(&id), 0, "no turn started");
        assert!(
            client.timeline("devbox", &id).is_ok(),
            "the session stays wanted for the next connection"
        );
        drop(write);
    });
}

/// A lead whose daemon won't open it, here for a project that isn't
/// there, leaves no folder behind, so a try again takes its name.
#[test]
fn a_lead_that_wont_open_leaves_no_folder() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        let refused = client
            .open_lead(
                "devbox",
                vec!["/nowhere/at/all".to_owned()],
                "Ship it",
                StartSettings::default(),
            )
            .await;
        assert!(
            matches!(refused, Err(ClientError::Daemon { .. })),
            "{refused:?}"
        );
        assert!(!machine.rho_home().join("leads/ship-it").exists());
    });
}

/// A lead given up before its first prompt, as when following it
/// failed, stops being followed and takes its empty folder with it, so a
/// try again takes its name.
#[test]
fn a_lead_given_up_leaves_no_folder() {
    let machine = Machine::start();
    block_on(async {
        let client = machine.client().await;
        let opened = client
            .open_lead("devbox", Vec::new(), "Ship it", StartSettings::default())
            .await
            .expect("the lead opens");
        let folder = machine.rho_home().join("leads/ship-it");
        assert_eq!(opened.folder, Some(path(&folder)));
        client
            .attach("devbox", &opened.session)
            .await
            .expect("it attaches");
        assert_eq!(machine.fake.followers(&opened.session), 1);

        client.let_go("devbox", opened.clone()).await;
        assert_eq!(machine.fake.followers(&opened.session), 0, "let go");
        assert!(!folder.exists(), "its folder went");
        let again = client
            .open_lead("devbox", Vec::new(), "Ship it", StartSettings::default())
            .await
            .expect("another lead opens");
        assert_eq!(again.folder, Some(path(&folder)), "the same name");
    });
}

/// The machine's folders browse from its home: hidden ones left out, a
/// git checkout marked, and choosing a folder in a repository starts in
/// its main checkout, as rho-ui adds a folder.
#[test]
fn browses_the_machines_folders_from_its_home() {
    let machine = Machine::start();
    std::fs::create_dir_all(machine.project().join("src")).expect("a subfolder");
    block_on(async {
        let client = machine.client().await;
        let home = client.folders("devbox", None).await.expect("home reads");
        assert_eq!(home.path, path(&machine.home()));
        assert!(!home.project.git, "the home is no repository");
        let names: Vec<(&str, bool)> = home
            .subfolders
            .iter()
            .map(|folder| (folder.name.as_str(), folder.git))
            .collect();
        assert_eq!(names, [("Notes", false), ("proj", true)]);
        let src = client
            .folders("devbox", Some(path(&machine.project().join("src"))))
            .await
            .expect("a subfolder reads");
        assert_eq!(src.path, path(&machine.project().join("src")));
        assert_eq!(src.project.path, path(&machine.project()));
        assert_eq!(src.project.name, "proj");
        assert!(src.project.git, "{src:#?}");
        let gone = client
            .folders("devbox", Some(path(&machine.home().join("gone"))))
            .await;
        assert!(matches!(gone, Err(ClientError::Daemon { .. })), "{gone:?}");
    });
}
