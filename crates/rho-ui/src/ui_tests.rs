//! Headless UI tests: the real app in an offscreen window, driven by
//! simulated clicks and keys, against rho-ui-core's scripted daemon
//! (`fake_daemon`: rho-protocol's real server side over a real socket).
//!
//! `RHO_UI_SHOTS=1` saves the review gallery in `target/ui-shots/`.
//! Pixel checks and timeout diagnostics always capture their screenshots.
//! On Linux and Windows, rendering runs on Mesa lavapipe, Vulkan in software
//! (see `SELECT_LAVAPIPE`); on macOS, on Metal.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Duration,
};
#[cfg(windows)]
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering},
};

use web_time::Instant;

use gpui_kit::test::{
    ClickOptions, TestEventExt as _, TestInput, TestQueryExt as _, TestWindowExt as _,
};
use gpui_kit::{
    px, size, AnyWindowHandle, App, AppContext as _, Bounds, ClipboardEntry, ClipboardItem,
    ElementId, ElementInputHandler, Entity, ExternalPaths, HeadlessAppContext, ImageFormat,
    IntoElement, Modifiers, MouseButton, MouseExitEvent, Pixels, PlatformInput, Render,
    SharedString, Size, SystemNotification, Window, WindowBounds, WindowOptions,
};
use rho_ui_core::{
    agent_settings::{ModelSelection, SettingValue},
    fake_daemon::{
        report, write_program, Acted, Answers, FakeDaemon, FakeUpdate, HostMethods, JobLists,
        LongReplies, Pose, ProjectHooks, PullRequestMethods, Script, SessionLists, Started, TuiJob,
        COMPACTED, FIVE_LEVELS, KEY_AUTH, LOGIN_AUTH, OLDER_RHO, PULL_REQUEST_BODY,
        QUESTION_REASON, QUESTION_REASON_AT_LENGTH, REFUSED_KEY, RHO_WITHOUT_SHELL, SEVEN_LEVELS,
        SUBAGENT_AGENT, SUBAGENT_MODEL, SUBAGENT_TASK, TUI_SESSION, UNCHECKED_KEY, WIDGETS_HEAD,
        WORKFLOW_ERROR,
    },
    platform, Attachment, BackgroundKind, BackgroundStatus, BranchLookup, Checkout, Choices,
    Compaction, ContextSize, Daemon, DaemonTarget, Delay, Entry, ForgeKind, ForgePullRequestAction,
    ForgeSource, ForgeState, Form, GhAccount, GhAuth, GhFoundBy, HeartbeatClock, HostPath,
    InputRequest, Keychain, Kind, LinkedPullRequest, ListedForge, ModelRef, NewSessionMark,
    PermissionMode, ProcessStream, PromptKey, PullRequestId, PullRequestLinkOrigin,
    PullRequestMergeMethod, PullRequestMergeable, PullRequestRead, PullRequestReview,
    PullRequestRollup, PullRequestState, PullRequestSummary, PullRequestTrouble, ReasoningLevel,
    ReportError, RestartCost, RetryReason, RhoInstall, RunState, Session, SessionId, SessionMark,
    SessionOptions, SessionPullRequests, SessionSeen, StartedMode, StartedSessionDefaults,
    ToolStatus, WorktreeVerdict, LEAD_AGENT,
};

use gpui_kit::component::{ActiveTheme as _, IndexPath, WindowExt as _};

use crate::{
    app::{LaunchConfig, LaunchDir, RhoApp},
    attention::Notifier,
    folders::{NoHost, ReadError, SHELL_RHO},
    forge::{
        picture::{self, test::serve_pictures},
        Listing,
    },
    machines::{MachineId, MachineStatus, Place, RemoteMachine, SessionKey, Targets},
    projects::Projects,
    pull_requests::{Serving, Shown, Which},
    rho_install::Offer,
    right_panel::{PanelLayout, Surface, TerminalView, SYMBOLS_FONT},
    settings::{Appearance, SendKey, Settings, SmoothScroll, UiScale},
    sidebar::{SavedFilter, SidebarState},
    store::{Key, StateDb},
    title_bar::TOP_ROW_REMS,
    updates::{Entry as UpdatesEntry, Item as UpdateItem, RowState},
    window_chrome::Chrome,
};

mod add_setup;
mod add_to_prompt;
mod agent_results;
mod agent_sign_in;
mod agents;
mod agents_settings;
mod agents_tab;
mod answers;
mod approvals;
mod ask_first;
mod back;
mod bedrock;
mod bot;
mod bot_lead;
mod bot_machines;
mod bot_mode;
mod bot_peers;
mod bridge;
mod bridge_keys;
mod browser;
mod browser_notifications;
mod changed_files;
mod channel_model;
mod claude_children;
mod claude_leads;
mod clicked_line;
mod command_refresh;
mod commands;
mod completion_room;
mod composer_footer;
mod configured;
mod copy_image;
mod cross_machine;
mod custom_panel;
mod devices;
mod devin;
mod diagram_viewer;
mod dialog_enter;
mod draft_settings;
mod ended_background;
mod endings;
mod everywhere;
mod experimental;
pub(crate) mod export;
mod extensions;
mod failed_turns;
mod file_edits;
mod filter;
mod find;
mod first_letter;
mod folder_chooser;
mod folder_prs;
#[cfg(target_os = "macos")]
mod fonts;
mod gif;
mod guest;
mod handoff;
mod handoff_confirm;
mod header_menu;
mod history;
mod hooks_notice;
mod install_notices;
mod join;
mod keep_place;
mod lead_cards;
mod lead_draft;
mod lead_order;
mod limits;
mod link_menu;
mod list_keys;
mod list_search;
mod live;
mod live_line;
mod long_questions;
mod low_page;
mod machine_grants;
mod machine_graph;
mod machine_links;
mod machine_mcp;
mod machine_returns;
mod machines;
mod machines_page;
mod main_sessions;
mod mcp;
mod mcp_moves;
mod mcp_sessions;
mod mcp_sign_in;
mod menu_room;
mod message_enter;
mod message_times;
mod messages;
mod model_groups;
mod model_prompts;
mod models;
mod motion;
mod moving;
mod narrow_transcript;
mod narrow_window;
mod needs_you;
mod new_session;
mod no_cap;
mod older;
mod onboarding;
mod open_scroll;
mod outputs;
#[cfg(unix)]
mod page_linked;
mod page_update;
mod panel_components;
mod panel_examples;
mod panel_focus;
mod panel_menus;
mod panel_room;
mod panel_sessions;
mod panels;
mod path_links;
mod phone_sideways;
mod plugins;
mod pr_artifacts;
mod pr_changes;
mod pr_overview;
mod pr_scroll;
mod pr_tree;
mod pr_under_way;
mod project_card;
mod project_icons;
mod prompts;
mod provider_mark;
mod proxy_setup;
mod queue;
mod quota;
mod reasoning_bar;
mod reasoning_change;
mod reconnect;
mod recorded;
mod remote_machines;
mod restore;
mod row_state;
mod runtime_install;
mod runtime_options;
mod runtime_switch;
mod runtimes;
#[cfg(target_os = "linux")]
mod same_controls;
mod saves;
mod secret_ask;
mod seen;
mod select_past_view;
mod server_link;
mod session_card;
mod session_links;
mod sessions_steps;
mod settings_stick;
mod setup_agents;
mod setup_install;
mod several_repositories;
mod shared_changes;
mod shared_setup;
mod shared_tab;
mod short_dialogs;
mod sidebar_keys;
mod sidebar_press;
mod sign_ins;
mod skills;
mod source_control;
mod source_control_edit;
mod stale_lists;
mod started_leads;
mod started_reasoning;
mod streaming;
mod suggestion;
mod surface_pictures;
mod surfaces;
mod switch_releases;
mod sync;
mod tab_row;
mod terminal;
mod themes;
mod title_bar;
mod told;
mod tool_steps;
mod touch_sizes;
mod transcript_keys;
mod triggers;
mod turn_endings;
mod turn_rail;
mod unread;
mod unsent;
mod unsent_input;
mod updates;
mod uploads;
mod versions;
mod views;
mod waiting;
mod wide_tables;
mod worked_for;
mod working_section;
mod worktree_project;
mod worktrees;

/// Points the Vulkan loader at lavapipe before `main`, while the process has
/// one thread and setting a variable races no one; a variable already set
/// wins.
///
/// GPUI's headless renderer keeps its device for the life of the process and
/// never drops it. On NVIDIA's driver (seen with 550), the device's "[vkps]"
/// thread runs on during `exit`, while `libEGL_nvidia`'s exit handler unloads
/// the code under it: about one run in five ended in SIGSEGV after every test
/// passed. Lavapipe has no such thread, and draws the same screenshots on any
/// machine. The cost is speed: the suite took 4.9 to 7.7s here, against 2.2s
/// on an RTX 3060.
///
/// On Windows the Vulkan loader ignores the variable in a process run as
/// administrator, as CI's are; there only `software_cards` keeps a real card out.
#[cfg(any(target_os = "linux", windows))]
#[used]
#[cfg_attr(target_os = "linux", link_section = ".init_array")]
#[cfg_attr(windows, link_section = ".CRT$XCU")]
static SELECT_LAVAPIPE: extern "C" fn() = {
    extern "C" fn select_lavapipe() {
        const VAR: &str = "VK_LOADER_DRIVERS_SELECT";
        if std::env::var_os(VAR).is_none() {
            std::env::set_var(VAR, "*lvp*");
        }
    }
    select_lavapipe
};

/// Leaves the tests no OpenGL on Windows. GPUI's wgpu renderer always asks
/// for it beside Vulkan and prefers a real card's to lavapipe, and no
/// variable turns it off. wgpu asks Windows for a pixel format before the
/// card's driver is loaded; the linker takes this for that import, and the
/// answer is always "none".
#[cfg(windows)]
#[export_name = "__imp_ChoosePixelFormat"]
static NO_OPENGL: extern "system" fn(*const c_void, *const c_void) -> i32 = {
    extern "system" fn none(_dc: *const c_void, _wanted: *const c_void) -> i32 {
        OPENGL_REFUSED.store(true, Ordering::Relaxed);
        0
    }
    none
};

/// Whether wgpu asked `NO_OPENGL`, and not Windows.
#[cfg(windows)]
static OPENGL_REFUSED: AtomicBool = AtomicBool::new(false);

/// Names the graphics cards GPUI's renderer could take on Windows. Fails
/// unless all are software, before the renderer takes one.
#[cfg(windows)]
fn software_cards() -> String {
    use gpui_wgpu::{wgpu, WgpuContext};
    static CARDS: LazyLock<Vec<wgpu::AdapterInfo>> = LazyLock::new(|| {
        let instance = WgpuContext::instance(None);
        gpui_kit::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
            .iter()
            .map(wgpu::Adapter::get_info)
            .collect()
    });
    let names = CARDS
        .iter()
        .map(|card| format!("{} ({:?}, {:?})", card.name, card.backend, card.device_type))
        .collect::<Vec<_>>()
        .join(", ");
    assert!(
        !CARDS.is_empty()
            && CARDS
                .iter()
                .all(|card| card.device_type == wgpu::DeviceType::Cpu),
        "the UI tests draw only in software, on Mesa lavapipe; found: [{names}]. Install the \
         Vulkan loader and lavapipe as .github/actions/setup/action.yml does. Then run the \
         tests without administrator rights, with which the loader offers every card, and \
         without a VK_LOADER_DRIVERS_SELECT of your own"
    );
    names
}

/// A wgpu or linker update that goes around `NO_OPENGL` fails here even on a
/// machine without a real card, such as CI's, where no other test would.
#[cfg(windows)]
#[test]
fn the_tests_draw_in_software() {
    println!("the UI tests draw with {}", software_cards());
    assert!(
        OPENGL_REFUSED.load(Ordering::Relaxed),
        "wgpu didn't ask NO_OPENGL for a pixel format, so it could take a real card's OpenGL"
    );
}

/// The text system the app draws with on this platform. Any test that
/// runs `gpui_kit::init` needs it: Kit lists the installed fonts once a
/// process, so a test platform's empty list would make every later test's
/// default code font `.SystemUIFont`. On Windows a headless platform has
/// only a no-op text system, which draws no glyphs, so the tests take the
/// windowed platform's DirectWrite one; making that platform opens no window.
#[cfg(not(target_os = "macos"))]
pub(crate) fn text_system() -> Arc<dyn gpui_kit::PlatformTextSystem> {
    // Made once a process, and shared without the app. On Linux, constructing
    // a platform also starts a pool of worker threads that outlives the
    // window. On Windows it needs a thread that is no multithreaded COM one,
    // and nsh makes a test's thread one when a panel draws text there.
    static TEXT: LazyLock<Arc<dyn gpui_kit::PlatformTextSystem>> =
        LazyLock::new(|| gpui_kit::platform::current_platform(!cfg!(windows)).text_system());
    Arc::clone(&TEXT)
}

/// The text system GPUI's Mac platform makes, made alone: the platform
/// itself must be made on the main thread, and tests run on others.
#[cfg(target_os = "macos")]
pub(crate) fn text_system() -> Arc<dyn gpui_kit::PlatformTextSystem> {
    Arc::new(gpui_apple::AppleTextSystem::new())
}

/// GPUI's offscreen renderer for this platform.
#[cfg(not(windows))]
pub(crate) use gpui_kit::platform::current_headless_renderer as headless_renderer;

/// GPUI has no offscreen renderer for Windows; its wgpu one draws there,
/// on Mesa lavapipe alone.
#[cfg(windows)]
pub(crate) fn headless_renderer(
) -> gpui_kit::Result<Option<Box<dyn gpui_kit::PlatformHeadlessRenderer>>> {
    software_cards();
    let renderer: Box<dyn gpui_kit::PlatformHeadlessRenderer> =
        Box::new(gpui_wgpu::WgpuHeadlessRenderer::new()?);
    Ok(Some(renderer))
}

/// `linux` off macOS, `macos` on it: the terminal's keys, as Ghostty's,
/// differ by more than Cmd for Ctrl, so `secondary-` can't say them.
const fn key(linux: &'static str, macos: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else {
        linux
    }
}

/// Far longer than the fake daemon takes: it answers at once, and its
/// slowest script waits half a second.
const WAIT: Duration = Duration::from_secs(10);

/// `/bin/sh` as dash runs it, whatever shell it is: prompting `$ `, where
/// bash, as on Arch and macOS, prompts `sh-5.3$ `, and without line editing, so the
/// terminal echoes a control key such as Ctrl+B as `^B`. A file in the
/// repository, not one each run writes: a shell another test process starts
/// while it is written reads an empty script and exits, closing its pane.
#[cfg(unix)]
static TEST_SHELL: LazyLock<PathBuf> =
    LazyLock::new(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sh"));

/// `cmd.exe`, the shell a Windows terminal runs; the tests that script a
/// shell's output speak POSIX `sh` and are ignored there.
#[cfg(windows)]
static TEST_SHELL: LazyLock<PathBuf> = LazyLock::new(|| PathBuf::from("cmd.exe"));

/// Writes a `rho` at `path` that answers as rho 3.1.0, with 3.2.0 out
/// while the `sh` expression `available` holds, and then as the Rho this
/// rho-ui needs, with nothing newer. `update` creates `updated` beside it, and
/// `daemon restart` creates `restarted`.
fn write_fake_rho(path: &Path, available: &str) {
    let needed = crate::machines::fit::needed();
    let script = format!(
        r#"#!/bin/sh
dir=$(dirname "$0")
case $1 in
  --version) echo "rho 3.1.0" ;;
  daemon) [ "$2" = restart ] && touch "$dir/restarted" ;;
  update)
    if [ "$2" = --check ]; then
      if {available}; then c=3.1.0 l=3.2.0 a=true; else c={needed} l=$c a=false; fi
      printf '{{"current":"%s","latest":"%s","update_available":%s,"method":"script","command":"rho update","needs_terminal":false}}
' "$c" "$l" "$a"
    else
      touch "$dir/updated"
    fi ;;
esac
"#
    );
    write_program(path, &script);
}

/// Marks `daemon`'s sessions `ids` kept as of now, as a restore in another
/// rho-ui would, so they list as active however long ago the fake daemon
/// dates them.
fn keep(daemon: &FakeDaemon, ids: &[&str]) {
    for id in ids {
        daemon.set_mark(id, &NewSessionMark::Kept);
    }
}

/// Has another client of `ui`'s daemon delete session `id`.
fn delete_elsewhere(ui: &mut Harness, id: &'static str) {
    let (target, deleted) = (ui.target.clone(), Rc::new(Cell::new(false)));
    let done = Rc::clone(&deleted);
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let (daemon, _events) = Daemon::connect(target)
                .await
                .expect("the other client connects");
            daemon
                .delete_session(&SessionId::from(id))
                .await
                .expect("the other client deletes it");
            done.set(true);
        })
        .detach();
    });
    ui.wait_until("the session deleted", |_, _, _| deleted.get());
}

/// One app window and its context.
struct Harness {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    app: Entity<RhoApp>,
    name: &'static str,
    target: DaemonTarget,
    /// Stops when the test ends.
    daemon: Option<FakeDaemon>,
    /// The state database the app saves to, in memory.
    state: StateDb,
    /// The desktop notifications the app posted, in order.
    notifications: Rc<RefCell<Vec<SystemNotification>>>,
    /// What the app handed the desktop, in order: never handed, as a test
    /// starts no other app.
    handed: Rc<RefCell<Vec<crate::desktop::Handed>>>,
    /// The cache the app's copies go in, removed with the harness.
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "kept for its folder; only a Unix test reads it")
    )]
    cache: tempfile::TempDir,
}

/// Has `daemon` use neither the user's rho home, where leads would make
/// folders, nor the machine's `sh`, which prompts `sh-3.2$ ` on macOS.
fn keep_off_this_machine(daemon: &FakeDaemon, rho_home: Option<PathBuf>) {
    let rho_home = rho_home.unwrap_or_else(|| PathBuf::from("/nonexistent/rho"));
    daemon.set_rho_home(&rho_home);
    daemon.set_shell(&TEST_SHELL);
}

/// Makes the app a page of `server`'s, if there is one.
fn be_page_of(server: Option<&rho_ui_core::ServerTarget>, cx: &mut App) {
    if let Some(server) = server {
        cx.set_global(crate::keys::AsPage);
        crate::machines::PageServer::note(&DaemonTarget::Server(server.clone()), cx);
    }
}

/// How a test's app reaches a remote machine: a bridge machine through
/// `server`, if there is one, else the fake bridge its address names, with
/// the test's keychain, its heartbeat on `bridge_clock`; an ssh machine the
/// fake ssh server `remote_ssh` lists for its host, or else the fake daemon
/// `remote_sockets` lists, or a socket that isn't there. Never ssh.
fn fake_remote(
    server: Option<rho_ui_core::ServerTarget>,
    keychain: Keychain,
    bridge_clock: HeartbeatClock,
    remote_ssh: Vec<(String, rho_ui_core::SshTarget)>,
    remote_sockets: Vec<(String, PathBuf)>,
    rho: Option<PathBuf>,
) -> crate::app::RemoteTargets {
    Rc::new(move |remote: &RemoteMachine| {
        let reached = remote.host();
        if matches!(remote.reach, crate::machines::Reach::Bridge { .. }) {
            if let Some(server) = &server {
                return remote.server_targets(server);
            }
            let mut targets = remote.targets(&keychain);
            if let DaemonTarget::Bridge(target) = &mut targets.daemon {
                *target = target.clone().with_heartbeat_clock(bridge_clock.clone());
            }
            return targets;
        }
        if let Some((_, target)) = remote_ssh.iter().find(|(host, _)| *host == reached) {
            return Targets {
                daemon: DaemonTarget::Ssh(target.clone()),
                rho: rho.as_ref().map(|_| RhoInstall::Ssh(target.clone())),
            };
        }
        let socket = remote_sockets
            .iter()
            .find(|(host, _)| *host == reached)
            .map_or_else(
                || PathBuf::from("/nonexistent/rho.sock"),
                |(_, socket)| socket.clone(),
            );
        let daemon = DaemonTarget::Socket(socket);
        Targets {
            rho: rho.clone().map(|rho| RhoInstall::Here {
                rho,
                daemon: daemon.clone(),
            }),
            daemon,
        }
    })
}

impl Harness {
    /// Opens the app at 1200x800 against a fake daemon holding `script`.
    /// The fake's saved sessions are kept, so they list as active.
    fn start(name: &'static str, script: Script) -> Self {
        Self::start_with(name, script, &["s1", "old"])
    }

    /// Closes the app and opens it again on the same daemon and state
    /// database, as a restart does. The daemon keeps the sessions' marks.
    fn reopen(self, name: &'static str) -> Self {
        self.reopen_with(name, Projects::default())
    }

    /// [`Self::reopen`] with `projects` as the user's projects.
    fn reopen_with(self, name: &'static str, projects: Projects) -> Self {
        let machines = Machines {
            projects,
            ..Machines::default()
        };
        self.reopen_on(name, machines)
    }

    /// [`Self::reopen`] with `machines`.
    fn reopen_on(mut self, name: &'static str, machines: Machines) -> Self {
        let (target, daemon, state) = (self.target.clone(), self.daemon.take(), self.state.clone());
        drop(self);
        Self::open_on(name, target, daemon, machines, state)
    }

    /// [`Self::start`] with only the sessions `kept` kept ([`keep`]).
    fn start_with(name: &'static str, script: Script, kept: &[&str]) -> Self {
        Self::start_on(name, FakeDaemon::start(script), kept)
    }

    /// [`Self::start_with`] a Rho from before `prompt_steers`, which leaves
    /// it to the app to keep a steer the turn hasn't read.
    fn start_before_kept_steers(name: &'static str, script: Script, kept: &[&str]) -> Self {
        let daemon = FakeDaemon::start(script);
        daemon.keep_no_steers();
        Self::start_on(name, daemon, kept)
    }

    fn start_on(name: &'static str, daemon: FakeDaemon, kept: &[&str]) -> Self {
        keep(&daemon, kept);
        Self::open(name, daemon.target(), Some(daemon), Projects::default())
    }

    /// Opens the app at 1200x800, reaching its daemon as `target` says.
    fn open(
        name: &'static str,
        target: DaemonTarget,
        daemon: Option<FakeDaemon>,
        projects: Projects,
    ) -> Self {
        Self::open_with(
            name,
            target,
            daemon,
            Machines {
                projects,
                ..Machines::default()
            },
        )
    }

    /// [`Self::open`] with `machines`' settings, which may list remote
    /// machines, each reaching a fake daemon's socket in place of SSH.
    fn open_with(
        name: &'static str,
        target: DaemonTarget,
        daemon: Option<FakeDaemon>,
        machines: Machines,
    ) -> Self {
        Self::open_on(name, target, daemon, machines, StateDb::in_memory())
    }

    /// [`Self::open_with`] on the state database `state`.
    fn open_on(
        name: &'static str,
        target: DaemonTarget,
        daemon: Option<FakeDaemon>,
        machines: Machines,
        state: StateDb,
    ) -> Self {
        let Machines {
            projects,
            mut settings,
            remote_sockets,
            remote_ssh,
            keychain: TestKeychain(keychain),
            bridge_clock,
            dir,
            rho,
            rho_home,
            window,
            tab,
            server,
        } = machines;
        if let Some(daemon) = &daemon {
            keep_off_this_machine(daemon, rho_home);
        }
        let notifications: Rc<RefCell<Vec<SystemNotification>>> = Rc::default();
        // Never the user's clone folder, whose projects would join the list.
        if settings.local_clone_folder.is_empty() {
            "/nonexistent/clones".clone_into(&mut settings.local_clone_folder);
        }
        let mut cx = HeadlessAppContext::with_platform(
            text_system(),
            Arc::new(crate::Assets),
            headless_renderer,
        );
        // The daemon's answers arrive on a socket: its I/O thread wakes
        // tasks, which the deterministic scheduler only accepts this way.
        cx.allow_parking();
        cx.update(|cx| crate::init(cx, &state));
        let handed: Rc<RefCell<Vec<crate::desktop::Handed>>> = Rc::default();
        let cache = tempfile::tempdir().expect("a cache folder for the test");
        cx.update(|cx| {
            cx.set_global(crate::desktop::Desktop::Kept {
                handed: Rc::clone(&handed),
                cache: cache.path().to_path_buf(),
            });
        });
        // Every platform lays the app out alike: the tests of the app's own
        // title bar set theirs.
        cx.update(|cx| cx.set_global(Chrome::System));
        cx.update(|cx| settings.apply(cx));
        cx.update(|cx| be_page_of(server.as_ref(), cx));
        let launch = LaunchConfig {
            plain: matches!(dir, Some(LaunchDir::Default(_))),
            tab,
            dir: dir.unwrap_or_else(|| LaunchDir::Given(std::env::temp_dir())),
            local: Targets {
                daemon: target.clone(),
                rho: rho.clone().map(|rho| RhoInstall::Here {
                    rho,
                    daemon: target.clone(),
                }),
            },
            connecting: None,
            remote: fake_remote(
                server,
                keychain.clone(),
                bridge_clock,
                remote_ssh,
                remote_sockets,
                rho,
            ),
            keychain,
            notifier: Notifier::Kept(Rc::clone(&notifications)),
        };
        let sidebar = SidebarState::load(&state);
        let db = state.clone();
        let opening = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: gpui_kit::Point::default(),
                        size: window.unwrap_or_else(|| size(px(1200.), px(800.))),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                // In-memory projects and layout: tests never touch
                // the user's state database.
                move |window, cx| {
                    cx.new(|cx| RhoApp::new(launch, sidebar, projects, &db, window, cx))
                },
            )
        });
        let (window, app) = cx
            .foreground_executor()
            .block_test(opening)
            .expect("open the app window");
        let mut harness = Self {
            cx,
            window,
            app,
            name,
            target,
            daemon,
            state,
            notifications,
            handed,
            cache,
        };
        harness.frame();
        harness
    }

    /// Runs ready tasks and paints a frame.
    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window, |_, window, cx| window.render_frame(cx))
            .expect("window is open");
    }

    /// Runs `act` against the window, then lets its effects settle.
    fn act(&mut self, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(self.window, |_, window, cx| act(window, cx))
            .expect("window is open");
        self.frame();
    }

    /// Where element `id` is drawn.
    fn bounds_of(&mut self, id: impl Into<ElementId>) -> Bounds<Pixels> {
        let id = id.into();
        self.cx
            .update_window(self.window, |_, window, _| window.find(id).bounds())
            .expect("window is open")
    }

    /// Drags across `bounds` along its middle, as a user selects the text
    /// there, and copies what that selected.
    fn select_and_copy(&mut self, bounds: Bounds<Pixels>) -> Option<String> {
        let y = bounds.center().y;
        let (from, to) = (bounds.left() + px(1.), bounds.right() - px(1.));
        self.act(|window, cx| {
            window.drag(gpui_kit::point(from, y), gpui_kit::point(to, y), cx);
            window.press("secondary-c", cx);
        });
        self.cx
            .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
    }

    /// Polls `ready` on fresh frames until it holds; panics after [`WAIT`].
    fn wait_until(&mut self, what: &str, ready: impl Fn(&Window, &App, &RhoApp) -> bool) {
        self.wait_within(WAIT, what, ready);
    }

    /// [`Self::wait_until`] with its own limit, for a real model's turns or a
    /// panel's real program.
    fn wait_within(
        &mut self,
        limit: Duration,
        what: &str,
        ready: impl Fn(&Window, &App, &RhoApp) -> bool,
    ) {
        self.poll(
            limit,
            what,
            |ui| {
                ui.frame();
                let app = ui.app.clone();
                ui.cx
                    .update_window(ui.window, |_, window, cx| ready(window, cx, app.read(cx)))
                    .expect("window is open")
            },
            Self::labels_seen,
        );
    }

    /// Tries `ready` until it holds, 5 ms apart; `ready` draws the frames
    /// it needs. Past `limit`, panics naming `what`, with what `seen` says
    /// is there instead and a screenshot.
    fn poll(
        &mut self,
        limit: Duration,
        what: &str,
        mut ready: impl FnMut(&mut Self) -> bool,
        seen: impl FnOnce(&mut Self) -> String,
    ) {
        let deadline = Instant::now() + limit;
        while !ready(self) {
            if Instant::now() >= deadline {
                let seen = seen(self);
                let shot = self.save_shot("timeout");
                panic!(
                    "timed out waiting for {what} after {limit:?}; {seen}; screenshot: {}",
                    shot.display()
                );
            }
            // timing-ok: the poll interval inside the tripwire
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Every accessibility label in the window, for [`Self::poll`]'s
    /// failure message.
    fn labels_seen(&mut self) -> String {
        let seen = self
            .cx
            .update_window(self.window, |_, window, _| labels(window))
            .expect("window is open");
        format!("labelled elements: {seen:?}")
    }

    /// Waits for the right panel's terminal to show `ready` lines.
    fn wait_for_terminal(&mut self, what: &str, ready: impl Fn(&[String]) -> bool) {
        let lines = |ui: &mut Self| {
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                let terminal = app.read(cx).terminal(cx)?;
                Some(terminal.update(cx, |terminal, _| terminal.text()))
            })
        };
        self.poll(
            WAIT,
            what,
            |ui| {
                ui.frame();
                lines(ui).as_deref().is_some_and(&ready)
            },
            |ui| format!("the terminal shows {:?}", lines(ui)),
        );
    }

    /// A harness named `name` whose session's terminal runs its shell
    /// and has the keyboard, once the shell printed something.
    fn with_terminal(name: &'static str) -> Self {
        let mut ui = Self::start(name, Script::default());
        ui.choose_new("Session");
        ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
        ui.send("background");
        ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
        ui.toggle_panel_key();
        ui.click("open-surface-terminal");
        ui.wait_for_shell();
        ui.click("terminal");
        ui
    }

    /// Waits for the terminal on screen's shell to print its first output:
    /// the POSIX test shell's `$ ` prompt, or `cmd.exe`'s banner, so the
    /// shell runs on either.
    fn wait_for_shell(&mut self) {
        self.wait_for_terminal("the shell's first output", |lines| {
            lines.iter().any(|line| !line.trim().is_empty())
        });
    }

    /// Waits for element `id` to be labelled `want`, moving the clock on
    /// half a second a frame for timers that poll, such as an agent card's
    /// pull request.
    fn wait_for_label(&mut self, id: &'static str, want: &str) {
        self.poll(
            WAIT,
            &format!("{id} to say {want:?}"),
            |ui| {
                ui.cx.advance_clock(Duration::from_millis(500));
                ui.frame();
                ui.label(id).as_deref() == Some(want)
            },
            |ui| format!("it says {:?}", ui.label(id)),
        );
    }

    /// Waits for terminal tab `id` to be named for the test shell, as
    /// [`Self::wait_for_label`] does. macOS may run `sh` as bash.
    #[cfg(unix)]
    fn wait_for_shell_name(&mut self, id: &'static str) {
        self.poll(
            WAIT,
            &format!("{id} to name its shell"),
            |ui| {
                ui.cx.advance_clock(Duration::from_millis(500));
                ui.frame();
                matches!(ui.label(id).as_deref(), Some("sh" | "bash"))
            },
            |ui| format!("it says {:?}", ui.label(id)),
        );
    }

    /// The number of panes in the right panel's terminal tab on screen.
    fn terminal_panes(&mut self) -> usize {
        let app = self.app.clone();
        self.cx.update(|cx| app.read(cx).terminal_panes(cx))
    }

    /// Moves the pointer to the middle of terminal pane `pane`.
    fn hover_pane(&mut self, pane: usize) {
        self.act(|window, cx| {
            let center = window
                .within(("terminal-pane", pane))
                .find("terminal")
                .bounds()
                .center();
            window.pointer_move(center, None, cx);
        });
    }

    /// Puts the keyboard in the active session's composer.
    fn focus_composer(&mut self) {
        let app = self.app.clone();
        self.act(|window, cx| {
            let view = app.read(cx).active_session().expect("a session shows");
            let composer = view.read(cx).composer_focus_handle(cx);
            window.focus(&composer, cx);
        });
    }

    /// The right panel's terminal, once its shell runs.
    fn terminal(&mut self) -> Entity<TerminalView> {
        let app = self.app.clone();
        self.cx
            .update(|cx| app.read(cx).terminal(cx))
            .expect("the terminal's shell runs")
    }

    /// The terminal's screen, a line a row.
    fn terminal_lines(&mut self) -> Vec<String> {
        let terminal = self.terminal();
        self.cx
            .update(|cx| terminal.update(cx, |terminal, _| terminal.text()))
    }

    /// The row of the terminal's line `text`, and where its cell at
    /// `column` is drawn.
    fn terminal_cell(&mut self, text: &str, column: u16) -> (usize, Bounds<Pixels>) {
        let terminal = self.terminal();
        let lines = self.terminal_lines();
        self.cx.update(|cx| {
            let row = lines
                .iter()
                .position(|line| line == text)
                .unwrap_or_else(|| panic!("no line {text:?} in {lines:?}"));
            let cell = terminal
                .read(cx)
                .cell_bounds(column, u16::try_from(row).expect("a screen has few rows"))
                .expect("the terminal is drawn");
            (row, cell)
        })
    }

    /// Clicks the terminal as `options` say, at window position `at`.
    fn click_terminal(&mut self, at: gpui_kit::Point<Pixels>, options: ClickOptions) {
        self.act(|window, cx| {
            let offset = at - window.find("terminal").bounds().origin;
            window.click_with_options("terminal", options.with_offset(offset), cx);
        });
    }

    /// Presses the terminal's copy key, Ctrl+Shift+C (Cmd+C on macOS), and
    /// returns the clipboard's text.
    fn copy_from_terminal(&mut self) -> Option<String> {
        self.act(|window, cx| window.press(key("ctrl-shift-c", "cmd-c"), cx));
        self.cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
    }

    /// Runs `act` as an input method on the terminal.
    fn input_method<R>(&mut self, act: impl FnOnce(&mut TestInput<'_>, &mut App) -> R) -> R {
        let terminal = self.terminal();
        let mut result = None;
        self.act(|window, cx| {
            let bounds = window.find("terminal").bounds();
            let handler = ElementInputHandler::new(bounds, terminal);
            result = Some(act(&mut TestInput::new(handler, window), cx));
        });
        result.expect("the input method ran")
    }

    /// Scrolls the open session to the top of what is loaded, where older
    /// history pages in, again after each page, until it reaches the first
    /// turn.
    fn load_whole_history(&mut self) {
        let app = self.app.clone();
        let scroller = self.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).transcript().scroller().clone()
        });
        // A page keeps the row read in view below it: the user scrolls up
        // again for the next.
        self.poll(
            WAIT,
            "the whole history",
            |ui| {
                ui.cx.update(|cx| {
                    scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx));
                });
                ui.frame();
                ui.session().earlier().is_none()
            },
            |_| String::new(),
        );
    }

    /// Opens the fake daemon's saved session "old", and waits for its
    /// replay of more than 20 entries to catch up.
    fn open_old_session(&mut self) {
        self.wait_until("saved sessions", |window, _, _| {
            is_visible(window, "session-local-old")
        });
        self.click("session-local-old");
        self.wait_for_session("the replayed history", |session| {
            !session.is_replaying() && session.entries().len() > 20
        });
    }

    /// The ID of the `kind` element of entry `entry`, which older history
    /// doesn't change ([`crate::transcript::Ix`]).
    fn entry_id(&mut self, kind: &str, entry: usize) -> SharedString {
        let ix = self.on_transcript(|transcript| transcript.ix(entry));
        SharedString::from(format!("{kind}-{ix}"))
    }

    /// The ID of turn `turn`'s header, as [`Self::entry_id`].
    fn header_id(&mut self, turn: usize) -> SharedString {
        let ix = self.on_transcript(|transcript| transcript.turn_ix(turn));
        SharedString::from(format!("worked-{ix}"))
    }

    fn on_transcript<T>(&mut self, read: impl FnOnce(&crate::transcript::Transcript) -> T) -> T {
        let app = self.app.clone();
        self.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            read(view.read(cx).transcript())
        })
    }

    /// Opens "old" with all its history, at its end: no page comes later to
    /// number its entries anew.
    fn open_whole_old_session(&mut self) {
        self.open_old_session();
        self.load_whole_history();
        let app = self.app.clone();
        self.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            let scroller = view.read(cx).transcript().scroller().clone();
            scroller.update(
                cx,
                gpui_kit::component::message_scroller::MessageScrollerState::scroll_to_end,
            );
        });
        self.settle();
    }

    /// Clicks New session, closes its project window, keeping the project
    /// the draft opened in, and waits until its draft's session is
    /// followed, so the turn of a message sent from it arrives live. Sent
    /// sooner, the turn can run before the attach does and arrive in the
    /// attach's replay instead, which differs: as in rho's, a `/compact`
    /// turn replays as its compaction alone, and a card has no time.
    fn open_draft(&mut self) {
        self.choose_new("Session");
        self.wait_until("the draft's session followed", |_, cx, app| {
            app.draft().is_some_and(|draft| {
                let session = draft.read(cx).session();
                session.is_some_and(|session| !session.is_replaying())
            })
        });
        close_project_window(self);
    }

    /// Waits for the active session to satisfy `ready`, once its replay
    /// has caught up: a state the replay reaches holds before its last
    /// event, but the view builds its rows and sends what is typed only
    /// once that arrives. A turn's end can come before its prompt's answer
    /// too, and the view shows the turn as running until both are in. To
    /// wait for something in that gap, or in a session nothing follows
    /// again, which never catches up, use [`Self::wait_until`].
    fn wait_for_session(&mut self, what: &str, ready: impl Fn(&Session) -> bool) {
        self.wait_for_session_within(WAIT, what, ready);
    }

    /// [`Self::wait_for_session`] with its own limit, for a real daemon.
    fn wait_for_session_within(
        &mut self,
        limit: Duration,
        what: &str,
        ready: impl Fn(&Session) -> bool,
    ) {
        let behind = |ui: &mut Self| {
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                let view = app.read(cx).active_session()?;
                let view = view.read(cx);
                Some((view.session().is_replaying(), view.awaits_answer()))
            })
        };
        self.poll(
            limit,
            what,
            |ui| {
                ui.frame();
                let app = ui.app.clone();
                ui.cx.update(|cx| {
                    app.read(cx).active_session().is_some_and(|view| {
                        let view = view.read(cx);
                        let session = view.session();
                        let settled = session.state().is_busy() || !view.awaits_answer();
                        !session.is_replaying() && settled && ready(session)
                    })
                })
            },
            // The wait's own conditions, which `what` doesn't name.
            |ui| {
                format!(
                    "(replaying, awaits an answer): {:?}; {}",
                    behind(ui),
                    ui.labels_seen()
                )
            },
        );
    }

    /// Clicks control `id` once it is shown and enabled. A disabled one
    /// takes no click, as while a session still opens.
    fn click(&mut self, id: &'static str) {
        self.wait_until(&format!("{id} to take a click"), |window, _, _| {
            is_usable(window, id)
        });
        self.act(|window, cx| window.click(id, cx));
    }

    fn choose_new(&mut self, name: &str) {
        self.click("new");
        click_menu_item(self, name);
    }

    /// Opens Working in the sidebar, once a session is there. Each rebuild
    /// of the sidebar works out by the real clock how long a turn has left
    /// before its row moves, and starts a timer for it on the test's. So one
    /// fixed advance can fall short: this advances until the row is there.
    fn open_working(&mut self) {
        advance_until(self, Duration::from_millis(500), "sessions at work", |ui| {
            ui.label("toggle-working").is_some()
        });
        self.click("toggle-working");
        self.frame();
    }

    /// Types into the sidebar search even with a transcript open, where
    /// the Find shortcut searches the transcript instead.
    fn search_sidebar(&mut self, query: &str) {
        let app = self.app.clone();
        self.act(|window, cx| {
            let search = app.read(cx).sidebar_search(cx);
            window.focus(&search, cx);
        });
        self.act(|window, cx| {
            window.press("secondary-a", cx);
            if query.is_empty() {
                window.press("backspace", cx);
            } else {
                window.input(query, cx);
            }
        });
    }

    /// Clicks `id`, which opens or shuts the sidebar or the right panel,
    /// and lets the pane move there ([`Self::settle`]).
    fn toggle_pane(&mut self, id: &'static str) {
        self.click(id);
        self.settle();
    }

    /// Lets the motion the last input started play out: a frame starts
    /// it, the clock jumps past it, and a frame draws where it ends.
    fn settle(&mut self) {
        self.frame();
        self.cx.advance_clock(Duration::from_secs(1));
        self.frame();
    }

    /// Clicks `id`, which opens something in the right panel, and lets the
    /// panel slide open ([`Self::wait_for_panel`]).
    fn click_into_panel(&mut self, id: &'static str) {
        self.click(id);
        self.wait_for_panel();
    }

    /// Waits for the right panel to show, as a click that opens a surface
    /// there shows it, and lets it slide open ([`Self::settle`]).
    fn wait_for_panel(&mut self) {
        self.wait_until("the right panel", |_, cx, _| PanelLayout::get(cx));
        self.settle();
    }

    /// Moves the clock halfway through a pane's open or shut motion, and
    /// draws it there.
    fn halfway(&mut self) {
        let motion = self
            .cx
            .update(|cx| cx.theme().motion_tokens().duration_normal);
        self.cx.advance_clock(motion / 2);
        self.frame();
    }

    /// Shows or hides the right panel with Ctrl+Alt+B (Cmd+Alt+B on macOS),
    /// and lets it move there ([`Self::settle`]).
    fn toggle_panel_key(&mut self) {
        self.act(|window, cx| window.press("secondary-alt-b", cx));
        self.settle();
    }

    /// Clicks turn line `id`, and lets its working spring open or shut
    /// ([`Self::settle`]).
    fn toggle_turn(&mut self, id: &'static str) {
        self.click(id);
        self.settle();
    }

    /// Lists the steps of work row `row`, unless its turn's line, which sums
    /// up the one row it folds, did already.
    fn list_steps(&mut self, row: impl Into<SharedString>) {
        let row = row.into();
        self.act(|window, cx| {
            if (window.within(row.clone()).try_find("work-summary")).is_some() {
                window.within(row).click("work-summary", cx);
            }
        });
    }

    /// Sends `text` to session `id` as another client would, such as rho's
    /// terminal UI: over a connection of its own, which it then closes. A
    /// session with a turn under way takes it as a steer.
    fn send_from_elsewhere(&mut self, id: &str, text: &str, how: Send) {
        self.send_on(self.target.clone(), id, text, how);
    }

    /// [`Self::send_from_elsewhere`] to the daemon at `target`.
    fn send_on(&mut self, target: DaemonTarget, id: &str, text: &str, how: Send) {
        let (id, text) = (SessionId::from(id), text.to_owned());
        self.cx.update(|cx| {
            cx.spawn(async move |_| {
                let (daemon, _events) = Daemon::connect(target)
                    .await
                    .expect("a second client connects");
                match how {
                    Send::Prompt => daemon
                        .prompt(&id, &text.into(), &PromptKey::generate())
                        .await
                        .map(drop),
                    Send::Steer => daemon
                        .steer(&id, &text.into(), &rho_ui_core::PromptKey::generate(), None)
                        .await
                        .map(drop),
                }
                .expect("the daemon takes the other client's message");
            })
            .detach();
        });
    }

    /// Says session `id` was seen, as another client of the fake daemon
    /// does when it shows the session to a person.
    fn see_from_elsewhere(&mut self, id: &str) {
        let (target, id) = (self.target.clone(), SessionId::from(id));
        self.cx.update(|cx| {
            cx.spawn(async move |_| {
                let (daemon, _events) = Daemon::connect(target)
                    .await
                    .expect("a second client connects");
                daemon
                    .see_session(&id)
                    .await
                    .expect("the daemon records the sight");
            })
            .detach();
        });
    }

    /// Gives another window the focus, as the user does on leaving rho-ui
    /// for another app. The app's window must have had it first for GPUI to
    /// say it lost it.
    fn blur(&mut self) {
        self.act(|window, _| window.activate_window());
        let opening = self.cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Elsewhere),
            )
        });
        let (elsewhere, _) = self
            .cx
            .foreground_executor()
            .block_test(opening)
            .expect("open another window");
        self.cx
            .update_window(elsewhere, |_, window, _| window.activate_window())
            .expect("the other window is open");
        self.frame();
    }

    /// The fake daemon the app talks to.
    fn fake(&self) -> &FakeDaemon {
        self.daemon.as_ref().expect("the test runs a fake daemon")
    }

    /// Waits for the fake daemon to be `ready`, as once it has a request.
    fn wait_for_daemon(&mut self, what: &str, ready: impl Fn(&FakeDaemon) -> bool) {
        self.poll(
            WAIT,
            what,
            |ui| {
                ui.frame();
                ready(ui.fake())
            },
            Self::labels_seen,
        );
    }

    /// The accessibility label of element `id`, once it is drawn.
    fn label(&mut self, id: impl Into<ElementId>) -> Option<String> {
        self.cx
            .update_window(self.window, |_, window, _| {
                window
                    .try_find(id)
                    .filter(gpui_kit::test::ElementSnapshot::visible)
                    .and_then(|element| element.label().map(str::to_owned))
            })
            .expect("window is open")
    }

    /// Types `text` in the composer and presses Enter. In a session, it
    /// first waits for the daemon's answer to the prompt sent last, as until
    /// then the message would only wait, and moves the keyboard to the
    /// composer, as a click in it would.
    fn send(&mut self, text: &str) {
        self.wait_for_answer();
        self.type_in(text);
        self.act(|window, cx| window.press("enter", cx));
    }

    /// Waits for the daemon to answer the last prompt, which it may show
    /// before.
    fn wait_for_answer(&mut self) {
        self.wait_until("the answer to the last prompt", |_, cx, app| {
            app.active_session()
                .is_none_or(|view| !view.read(cx).awaits_answer())
        });
    }

    /// Types `text` in the composer. In a session, it first moves the
    /// keyboard to the composer, as a click in it would.
    fn type_in(&mut self, text: &str) {
        let app = self.app.clone();
        self.act(|window, cx| {
            if let Some(view) = app.read(cx).active_session() {
                let composer = view.read(cx).composer_focus_handle(cx);
                window.focus(&composer, cx);
            }
            window.input(text, cx);
        });
    }

    /// What the active session's composer holds.
    fn composer_text(&mut self) -> String {
        let app = self.app.clone();
        self.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).composer_text(cx)
        })
    }

    /// Why the active session's composer refused a file or a send.
    fn composer_refusal(&mut self) -> Option<String> {
        let app = self.app.clone();
        self.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).composer_refusal(cx)
        })
    }

    /// Pastes `image` in the composer with Ctrl+V (Cmd+V on macOS), as from a screenshot
    /// tool.
    fn paste(&mut self, image: gpui_kit::Image) {
        self.paste_entry(ClipboardEntry::Image(image));
    }

    /// Pastes `entry` in the composer with Ctrl+V (Cmd+V on macOS). In a session, it first
    /// moves the keyboard to the composer.
    fn paste_entry(&mut self, entry: ClipboardEntry) {
        self.paste_entries(vec![entry]);
    }

    /// [`Self::paste_entry`] for a copy offered in several forms, as Windows'
    /// clipboard reads one.
    fn paste_entries(&mut self, entries: Vec<ClipboardEntry>) {
        let app = self.app.clone();
        self.act(|window, cx| {
            if let Some(view) = app.read(cx).active_session() {
                let composer = view.read(cx).composer_focus_handle(cx);
                window.focus(&composer, cx);
            }
            cx.write_to_clipboard(ClipboardItem { entries });
            window.press("secondary-v", cx);
        });
    }

    /// Shows rho Blue from here on, for a test whose shots the docs use
    /// (`docs/shots.py`): it has the website's colors.
    fn use_docs_theme(&mut self) {
        self.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.dark_theme = crate::themes::RHO_BLUE.into();
            settings.apply(cx);
        });
        self.frame();
    }

    /// Keep the same frame sequence with or without the review gallery.
    fn shot(&mut self, step: &str) {
        if std::env::var("RHO_UI_SHOTS").as_deref() == Ok("1") {
            self.save_shot(step);
        } else {
            self.frame();
        }
    }

    /// Saves the window as `target/ui-shots/<test>-<step>.png`.
    fn save_shot(&mut self, step: &str) -> PathBuf {
        self.frame();
        let image = self
            .cx
            .capture_screenshot(self.window)
            .expect("offscreen rendering needs Mesa lavapipe (Vulkan in software)");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-shots");
        std::fs::create_dir_all(&dir).expect("create the screenshot directory");
        let path = dir.join(format!("{}-{step}.png", self.name));
        image.save(&path).expect("save the screenshot");
        path
    }

    /// The rows within `rows` on which something is drawn in the columns
    /// `strip`, unlike the column `blank` on the same row, all in logical
    /// pixels. Over a background of one flat color, as a page's padding is,
    /// that is what is drawn on it, such as a scrollbar's thumb.
    fn drawn_rows(&mut self, blank: f64, strip: Range<f64>, rows: Range<f64>) -> Vec<f64> {
        self.frame();
        let scale = self
            .cx
            .update_window(self.window, |_, window, _| f64::from(window.scale_factor()))
            .expect("window is open");
        let image = self
            .cx
            .capture_screenshot(self.window)
            .expect("the window renders offscreen");
        let logical = |device: u32| f64::from(device) / scale;
        let blank = (0..image.width())
            .find(|&x| logical(x) >= blank)
            .expect("the blank column is in the window");
        let columns: Vec<u32> = (0..image.width())
            .filter(|&x| strip.contains(&logical(x)))
            .collect();
        (0..image.height())
            .filter(|&y| rows.contains(&logical(y)))
            .filter(|&y| {
                let blank = image.get_pixel(blank, y).0;
                columns.iter().any(|&x| image.get_pixel(x, y).0 != blank)
            })
            .map(logical)
            .collect()
    }

    /// The active session's state, cloned out of the app.
    fn session(&mut self) -> Session {
        let app = self.app.clone();
        self.cx.update(|cx| {
            app.read(cx)
                .active_session()
                .expect("a session is open")
                .read(cx)
                .session()
                .clone()
        })
    }
}

/// What [`Harness::open_with`] opens the app with besides its daemon.
#[derive(Default)]
struct Machines {
    projects: Projects,
    settings: Settings,
    /// The socket each remote machine reaches, by host.
    remote_sockets: Vec<(String, PathBuf)>,
    /// The fake sshd each remote machine reaches over ssh instead, by
    /// host, for what reads its files.
    remote_ssh: Vec<(String, rho_ui_core::SshTarget)>,
    /// Where bridge machines' tokens are kept: never the user's keychain.
    keychain: TestKeychain,
    /// What bridge machines' heartbeats run on: their fake bridge's clock,
    /// for a test that stalls it; else one that stands still, so none
    /// stalls.
    bridge_clock: HeartbeatClock,
    /// Where new sessions start on this machine; `rho-ui` given the
    /// temporary directory when `None`.
    dir: Option<LaunchDir>,
    /// The `rho` every machine runs to check for updates, install or
    /// update, but one reached over ssh, which runs its own there, as the
    /// app does; with `None`, rho-ui leaves rho alone, as for any daemon
    /// reached at a socket.
    rho: Option<PathBuf>,
    /// This machine's rho home, as its fake daemon names it, where leads
    /// keep their folders; one that isn't there, so none can be made, when
    /// `None`.
    rho_home: Option<PathBuf>,
    /// The window's size; 1200x800 when `None`.
    window: Option<Size<Pixels>>,
    /// The tab's own database, for a page: see [`LaunchConfig::tab`].
    tab: Option<crate::app::Tab>,
    /// The server a page has, which reaches the bridge machines for it. The
    /// app still reaches this machine and those over ssh as in other tests.
    server: Option<rho_ui_core::ServerTarget>,
}

/// A keychain in memory, empty unless a test fills it.
#[derive(Clone)]
struct TestKeychain(Keychain);

impl Default for TestKeychain {
    fn default() -> Self {
        Self(Keychain::memory())
    }
}

/// Another app's window, which [`Harness::blur`] gives the focus.
struct Elsewhere;

impl Render for Elsewhere {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<'_, Self>) -> impl IntoElement {
        gpui_kit::Empty
    }
}

/// How [`Harness::send_from_elsewhere`] sends its message.
#[derive(Clone, Copy)]
enum Send {
    Prompt,
    Steer,
}

/// Every accessibility label in the last frame, for timeout messages.
fn labels(window: &Window) -> Vec<String> {
    window
        .elements()
        .iter()
        .filter_map(|element| element.label().map(str::to_owned))
        .collect()
}

/// Saves the window in each theme as `<step>-dark` and `<step>-light`,
/// and leaves it dark.
fn shots(ui: &mut Harness, step: &str) {
    for (appearance, name) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.appearance = appearance;
            settings.apply(cx);
        });
        // The first frame requests the new theme's images. Let GPUI
        // load them before the frame we capture.
        ui.frame();
        ui.shot(&format!("{step}-{name}"));
    }
}

/// Clicks at `at` as the second click of a double-click.
fn second_click(ui: &mut Harness, at: gpui_kit::Point<Pixels>) {
    use gpui_kit::InputEvent as _;
    ui.act(|window, cx| {
        let down = gpui_kit::MouseDownEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            click_count: 2,
            ..Default::default()
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = gpui_kit::MouseUpEvent {
            button: gpui_kit::MouseButton::Left,
            position: at,
            click_count: 2,
            ..Default::default()
        };
        window.dispatch_event(up.to_platform_input(), cx);
    });
}

fn is_visible(window: &Window, id: impl Into<ElementId>) -> bool {
    window.try_find(id).is_some_and(|element| element.visible())
}

fn within(window: &Window, element: &gpui_kit::test::ElementSnapshot) -> bool {
    let page = Bounds::new(gpui_kit::point(px(0.), px(0.)), window.viewport_size());
    let at = element.bounds();
    element.visible() && page.contains(&at.origin) && page.contains(&at.bottom_right())
}

/// Element `id` is drawn whole.
fn is_whole(ui: &mut Harness, id: &'static str) -> bool {
    let mut whole = false;
    ui.act(|window, _| {
        whole = window.try_find(id).is_some_and(|it| within(window, &it));
    });
    whole
}

/// The last row in `list` is drawn whole.
fn last_is_whole(ui: &mut Harness, list: &'static str) -> bool {
    let mut whole = false;
    ui.act(|window, _| {
        let elements = window.elements();
        let inside = |row: &&gpui_kit::test::ElementSnapshot| {
            row.path().contains(&list.into()) && row.path().last() != Some(&list.into())
        };
        let lowest = elements.iter().filter(inside).max_by(|a, b| {
            f32::from(a.bounds().bottom()).total_cmp(&f32::from(b.bounds().bottom()))
        });
        whole = within(window, lowest.expect("the list has rows"));
    });
    whole
}

/// Sets Settings → UI scale to `percent`.
fn set_ui_scale(ui: &mut Harness, percent: u16) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.ui_scale = UiScale::from_percent(percent).expect("a scale on offer");
        settings.apply(cx);
    });
    ui.frame();
}

/// Sets the UI scale to `percent` and the window to `width` by `height`
/// px, and lets what moves settle there.
fn scale_window(ui: &mut Harness, percent: u16, (width, height): (f32, f32)) {
    set_ui_scale(ui, percent);
    ui.act(|window, cx| {
        window.resize(size(px(width), px(height)));
        window.bounds_changed(cx);
    });
    ui.settle();
}

/// Whether control `id` is shown and enabled. One that never says it is
/// disabled, such as a list row, always counts as enabled.
fn is_usable(window: &Window, id: impl Into<ElementId>) -> bool {
    window
        .try_find(id)
        .is_some_and(|control| control.visible() && control.disabled() != Some(true))
}

/// Shoots the window as `step` once the search field's spinner, which
/// GPUI Kit keeps for 100 ms after each search, is gone.
fn shoot_settled(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_millis(200));
    ui.frame();
    ui.shot(step);
}

/// The label element `id` gives assistive technology, if it's there.
fn label_of(window: &Window, id: impl Into<ElementId>) -> Option<String> {
    window
        .try_find(id)
        .and_then(|element| element.label().map(str::to_owned))
}

/// Whether session row `row` of the sidebar says `word` of its state.
fn says(window: &Window, row: &str, word: &str) -> bool {
    label_of(window, SharedString::from(format!("{row}-status"))).as_deref() == Some(word)
}

/// Where a visible element is drawn.
fn bounds(window: &Window, id: &'static str) -> Option<Bounds<Pixels>> {
    window
        .try_find(id)
        .filter(gpui_kit::test::ElementSnapshot::visible)
        .map(|element| element.bounds())
}

/// Sidebar, new session draft, prompt, approval, tool card, reply, idle,
/// and the session in another rho-ui's sidebar.
#[test]
fn new_session_runs_a_turn_through_an_approval() {
    let mut ui = Harness::start("turn", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && is_visible(window, "session-local-old")
    });
    ui.shot("sidebar");

    ui.click("new");
    ui.wait_until("the New menu", |window, _, _| {
        menu_labels(window) == ["Session", "Lead", "Bot", "Project"]
    });
    ui.shot("new");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| {
        window.input("list files", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.session().state(), &RunState::NeedsAction);
    // rho names a session after its first turn; until then the header and
    // the sidebar row both show the first prompt.
    assert_eq!(ui.session().title(), None);
    ui.act(|window, _| {
        assert_eq!(window.find("session-title").label(), Some("list files"));
        assert_eq!(
            window.find("session-local-new-1-title").label(),
            Some("list files")
        );
        assert!(
            !is_visible(window, "live-line"),
            "the approval says what the turn waits for"
        );
    });
    ui.shot("approval");

    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle && session.entries().len() == 3
    });
    let session = ui.session();
    let entries = session.entries();
    assert!(matches!(&entries[0], Entry::User(m) if m.text() == "list files"));
    assert!(
        matches!(&entries[1], Entry::Tool(t) if t.title() == "ls" && t.status() == ToolStatus::Done)
    );
    assert!(matches!(&entries[2], Entry::Agent(m) if m.text() == "you chose allow_once"));
    ui.act(|window, _| {
        assert!(
            window.try_find("approval-allow-once").is_none(),
            "the approval card closes"
        );
        assert_eq!(
            window.find("composer-send").disabled(),
            Some(true),
            "send waits for new text"
        );
    });

    // Saved once prompted, and listed.
    ui.wait_until("the new session in the sidebar", |window, _, _| {
        is_visible(window, "session-local-new-1")
    });

    // The finished turn's working folds behind its header.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the working folded", |window, _, _| {
        !is_visible(window, "step-1")
    });

    // Inside, a lone tool call is one line, and opening it shows its output.
    ui.toggle_turn("worked-0");
    ui.wait_until("the turn's working", |window, _, _| {
        is_visible(window, "step-1")
    });
    ui.act(|window, cx| window.within("step-1").click("step-line", cx));
    ui.wait_until("the tool's output", |window, _, _| {
        is_visible(window, "details-1")
    });
    ui.shot("done");

    // The footer's context ring opens its numbers on hover.
    let usage = ui
        .session()
        .usage()
        .cloned()
        .expect("the daemon reported usage");
    assert_eq!((usage.used(), usage.size()), (2_500, Some(10_000)));
    ui.act(|window, cx| {
        let ring = window.find("composer-usage");
        assert_eq!(ring.label(), Some("Context 25% · $0.01"));
        window.pointer_move(ring.bounds().center(), None, cx);
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the usage card", |window, _, _| {
        is_visible(window, "usage-details")
    });
    ui.shot("usage");

    // Another rho-ui on the daemon lists the session as active too: the
    // daemon dates a session, whoever started it.
    let mut ui = ui.reopen("new-session-elsewhere");
    ui.wait_until("the session active in another rho-ui", |window, _, _| {
        is_visible(window, "session-local-new-1")
    });
}

/// Opens a new session and sends it `prompt`.
fn new_session_with(ui: &mut Harness, prompt: &str) {
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    close_project_window(ui);
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| {
        window.input(prompt, cx);
        window.press("enter", cx);
    });
}

/// Starts a session with the prompt "report" and waits for its reply.
fn replied(ui: &mut Harness) {
    new_session_with(ui, "report");
    // Idle alone holds before the prompt reaches the session, too, when
    // a switch has nothing to hand off and asks nothing.
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
}

/// The last thing the agent said in the active session.
fn last_reply(ui: &mut Harness) -> String {
    match ui.session().entries().last() {
        Some(Entry::Agent(reply)) => reply.text().to_owned(),
        other => panic!("the transcript ends in {other:?}"),
    }
}

/// A saved session takes typing while its history loads, but Send is off
/// until the replay is in, so Enter can't drop the message unsaid; then
/// it goes.
#[test]
fn a_loading_session_holds_send_until_its_history_is_in() {
    let mut ui = Harness::start("loading-send", Script::default());
    ui.fake().hold(Answers::Attaches);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_daemon("the attach waiting", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    ui.type_in("hello");
    ui.wait_until("Send off while the session loads", |window, _, _| {
        is_visible(window, "composer-send") && !is_usable(window, "composer-send")
    });
    ui.act(|window, cx| window.press("enter", cx));
    assert_eq!(ui.composer_text(), "hello", "Enter keeps the message");
    assert_eq!(ui.fake().prompts("old"), 0, "nothing is sent");
    ui.act(|window, cx| window.hover("composer-send", cx));
    // Past the tooltip's delay, so the shot shows why Send is off.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("loading");

    ui.fake().release(Answers::Attaches);
    ui.click("composer-send");
    ui.wait_for_daemon("the message sent", |fake| fake.prompts("old") == 1);
}

/// A session that couldn't be opened says why, and closes its composer:
/// Send is off, saying why, rather than taking a message nowhere. A click
/// on it tries again, with what was typed.
#[test]
fn a_session_that_fails_to_open_closes_its_composer() {
    let mut ui = Harness::start("open-failed", Script::default());
    ui.fake().hold(Answers::Attaches);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_daemon("the attach waiting", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    ui.type_in("hello");
    // Deleted by another client before the attach answers, which then
    // finds no session.
    delete_elsewhere(&mut ui, "old");
    ui.fake().release(Answers::Attaches);
    ui.wait_until("why, and the composer closed", |window, _, _| {
        is_visible(window, "attach-error-notice")
            && is_visible(window, "composer-send")
            && !is_usable(window, "composer-send")
    });
    assert_eq!(ui.fake().prompts("old"), 0, "nothing is sent");
    ui.act(|window, cx| window.hover("composer-send", cx));
    // Past the tooltip's delay, so the shot shows why Send is off.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("closed");

    let app = ui.app.clone();
    let failed = ui.cx.update(|cx| app.read(cx).active_session());
    ui.click("session-local-old");
    ui.wait_until("another try, failed too", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| Some(&view) != failed.as_ref() && view.read(cx).failed_to_attach())
            && is_visible(window, "attach-error-notice")
    });
    assert_eq!(ui.composer_text(), "hello", "what was typed comes along");
}

/// While the provider makes the turn wait, the live line says why and
/// for how long, and the agent's plan shows above the composer, folded
/// until its heading is clicked. A response the provider discarded leaves
/// the transcript; the retry's answer shows in its place, and the finished
/// plan goes. A message sent before the daemon answers the attach that
/// follows the draft's session waits for it, so its turn comes live, not
/// in the attach's replay.
#[test]
fn a_retried_response_replaces_the_discarded_one_and_the_plan_shows() {
    let mut ui = Harness::start("retry", Script::default());
    ui.cx.update(|cx| {
        cx.global_mut::<crate::settings::Settings>()
            .save_streaming(crate::settings::Streaming::Off);
    });
    ui.fake().hold(Answers::Attaches);
    new_session_with(&mut ui, "flaky");
    ui.wait_until("the message waiting for the attach", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.waits_to_send() && draft.session_key().is_some()
        })
    });
    ui.wait_for_daemon("the attach waiting", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    assert_eq!(ui.fake().prompts("new-1"), 0, "the message waits");
    ui.fake().release(Answers::Attaches);
    ui.wait_for_session("the turn waiting to retry", |session| {
        matches!(
            session.delay(),
            Some(Delay::Retrying {
                reason: RetryReason::RateLimit,
                until: Some(_)
            })
        )
    });
    // The session's state can land after the frame drawn before it.
    ui.wait_until("the live line and the todo", |window, _, _| {
        let label = |id| {
            window
                .try_find(id)
                .and_then(|found| found.label().map(str::to_owned))
        };
        label("live-line").is_some_and(|line| line == "Rate limited, retrying")
            && label("plan").as_deref() == Some("Todo 1 of 3")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "plan-0"), "the todo starts folded");
    });
    ui.shot("todo-folded");
    ui.click("plan-toggle");
    ui.settle();
    ui.wait_until("the todo's steps", |window, _, _| {
        is_visible(window, "plan-0")
    });
    ui.shot("todo-open");
    assert!(
        ui.session()
            .entries()
            .iter()
            .all(|entry| !matches!(entry, Entry::Agent(_))),
        "the discarded answer is gone"
    );
    ui.shot("retrying");

    ui.fake().finish_retry(&SessionId::from("new-1"));
    ui.wait_for_session("the retried answer", |session| {
        session.state() == &RunState::Idle && session.delay().is_none()
    });
    assert_eq!(last_reply(&mut ui), "The whole answer");
    streaming::shown(&mut ui, 1, "The whole answer");
    ui.wait_until("the todo gone, every step done", |window, _, _| {
        !is_visible(window, "plan")
    });
    ui.shot("answered");
}

/// Why the agent asks the open questionnaire, if it says.
fn asked_reason(ui: &mut Harness) -> Option<String> {
    match ui.session().inputs().first().map(InputRequest::form) {
        Some(Form::Questions(questions)) => questions.reason.clone(),
        other => panic!("no questionnaire is open: {other:?}"),
    }
}

/// A questionnaire of two questions, one taking the user's own text and
/// one taking several choices, is answered one question at a time. Why
/// the agent asks shows above them when it says, and a long reason scrolls
/// in the card's middle, its answers staying on screen.
#[test]
fn a_questionnaire_is_answered_one_question_at_a_time() {
    let mut ui = Harness::start("questions", Script::default());
    new_session_with(&mut ui, "questions");
    ui.wait_until("the first question", |window, _, _| {
        is_visible(window, "question-lang-rust") && is_visible(window, "approval-decline")
    });
    assert_eq!(asked_reason(&mut ui), None);
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "question-checks-fmt"),
            "one question at a time"
        );
        assert!(!is_visible(window, "input-timeout"), "no timeout was set");
        assert!(
            window.try_find("question-reason").is_none(),
            "no reason was given"
        );
        // Both choices have a description; only Rust's wraps.
        let height = |id| bounds(window, id).map(|b| b.size.height);
        assert!(
            height("question-lang-rust") > height("question-lang-go"),
            "a long description wraps"
        );
    });
    ui.shot("first");

    // The user's own text answers a single-choice question.
    ui.act(|window, cx| {
        window.click("question-lang-other", cx);
        window.input("Zig", cx);
    });
    ui.click("questions-next");
    ui.wait_until("the second question", |window, _, _| {
        is_visible(window, "question-checks-fmt") && is_visible(window, "questions-submit")
    });
    // The agent's suggestion, Tests, is picked already; Format joins it.
    ui.click("question-checks-fmt");
    ui.shot("second");
    ui.click("questions-submit");

    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(
        last_reply(&mut ui),
        "you answered checks=fmt,test; lang=Zig"
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, "input-card"), "the card closes");
    });

    // A short reason shows whole; a long one scrolls without moving the choices.
    for (prompt, reason, scrolls, shot) in [
        ("questions why", QUESTION_REASON, false, "reason"),
        (
            "questions why at length",
            QUESTION_REASON_AT_LENGTH,
            true,
            "reason-long",
        ),
    ] {
        ui.send(prompt);
        ui.wait_until("the questions under their reason", |window, _, _| {
            is_visible(window, "question-reason") && is_visible(window, "approval-decline")
        });
        assert_eq!(asked_reason(&mut ui).as_deref(), Some(reason));
        ui.shot(shot);
        if scrolls {
            for width in [1200., 390.] {
                scale_window(&mut ui, 100, (width, 844.));
                shots(&mut ui, &format!("{shot}-{width}"));
                let card = ui.bounds_of("input-card");
                assert!(card.top() > ui.bounds_of("title-bar").bottom());
                let shown = ui.bounds_of("input-card-body");
                let last = ui.bounds_of("question-lang-go");
                assert!(
                    last.bottom() <= shown.bottom(),
                    "{prompt}: {last:?} in {shown:?}"
                );
            }
            let last = ui.bounds_of("question-lang-go");
            let text = ui.bounds_of("question-reason-text");
            let page = ui.bounds_of("question-reason").size.height;
            low_page::scroll_at(&mut ui, "question-reason", -page);
            assert!(ui.bounds_of("question-reason-text").top() < text.top());
            assert_eq!(ui.bounds_of("question-lang-go"), last);

            check_small_question(&mut ui);
        } else {
            let text = ui.bounds_of("question-reason-text");
            assert!(text.bottom() <= ui.bounds_of("question-reason").bottom());
        }
        ui.click("approval-decline");
        ui.wait_for_session("the declined turn", |session| {
            session.state() == &RunState::Idle && session.inputs().is_empty()
        });
    }
}

fn check_small_question(ui: &mut Harness) {
    // Where even the choices need to scroll, one gesture moves both.
    scale_window(ui, 100, (320., 568.));
    let reason = ui.bounds_of("question-reason-text");
    let first = ui.bounds_of("question-lang-rust");
    let body = ui.bounds_of("input-card-body");
    ui.shot("reason-small");
    low_page::scroll_at(ui, "input-card-body", -body.size.height);
    let moved = reason.top() - ui.bounds_of("question-reason-text").top();
    assert!(moved > px(0.));
    assert_eq!(
        moved,
        first.top() - ui.bounds_of("question-lang-rust").top()
    );

    // A field being edited stays visible when the reason rejoins the page.
    scale_window(ui, 100, (1200., 844.));
    ui.act(|window, cx| {
        window.activate_window();
        window.click("question-lang-other", cx);
        window.input("Zig", cx);
    });
    scale_window(ui, 100, (320., 568.));
    let field = ui.bounds_of("question-lang-other");
    let body = ui.bounds_of("input-card-body");
    assert!(
        field.top() >= body.top() && field.bottom() <= body.bottom(),
        "{field:?} outside {body:?}"
    );
}

/// The transcript scrolls where the question was. Reopening it returns
/// the keyboard to the answer without moving the reader or losing edits.
#[test]
fn reading_behind_a_minimized_questionnaire() {
    use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

    let mut ui = Harness::start(
        "minimize",
        Script {
            // Opens whole, so no page of older history moves its rows along.
            replay_turns: 4,
            ..Script::default()
        },
    );
    ui.open_old_session();
    ui.send("questions");
    ui.wait_until("the first question", |window, _, _| {
        is_visible(window, "question-lang-other")
    });
    let request = ui.session().inputs()[0].id();
    ui.act(|window, _| window.activate_window());
    let mut position = point(px(0.), px(0.));
    ui.act(|window, cx| {
        position = window.find("input-card-body").bounds().center();
        window.click("question-lang-other", cx);
        window.input("Zi", cx);
    });
    ui.shot("typing");
    ui.click("questions-toggle");
    ui.act(|window, cx| {
        assert!(!is_visible(window, "input-card-body"));
        assert!(!is_visible(window, "approval-decline"));
        assert!(window.find("questions-toggle").bounds().top() > position.y);
        window.pointer_move(position, None, cx);
    });
    let app = ui.app.clone();
    let top = |ui: &mut Harness| {
        ui.cx.update(|cx| {
            app.read(cx)
                .active_session()
                .expect("a session is open")
                .read(cx)
                .scroll_top(cx)
        })
    };
    let bottom = top(&mut ui);
    ui.act(|window, cx| {
        window.dispatch_event(
            ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(400.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    });
    let reading = top(&mut ui);
    assert!(
        reading < bottom,
        "scrolled back from {bottom:?} to {reading:?}"
    );
    assert_eq!(ui.session().inputs()[0].id(), request);
    ui.shot("reading");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the restored question", |window, _, _| {
        is_visible(window, "question-lang-other")
    });
    assert_eq!(top(&mut ui), reading);
    ui.shot("restored");
    ui.act(|window, cx| window.input("g", cx));
    ui.click("questions-next");
    ui.click("question-checks-fmt");
    ui.click("questions-toggle");
    ui.click("questions-toggle");
    ui.click("questions-submit");
    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    assert_eq!(
        last_reply(&mut ui),
        "you answered checks=fmt,test; lang=Zig"
    );
}

/// An answer the daemon refuses leaves the card as the user filled it in,
/// ready to answer again.
#[test]
fn a_refused_answer_keeps_the_card() {
    let mut ui = Harness::start("refused", Script::default());
    new_session_with(&mut ui, "questions");
    ui.wait_until("the first question", |window, _, _| {
        is_visible(window, "question-lang-other")
    });
    ui.act(|window, cx| {
        window.click("question-lang-other", cx);
        window.input("refuse", cx);
    });
    ui.click("questions-next");
    ui.wait_until("the second question", |window, _, _| {
        is_visible(window, "questions-submit")
    });
    ui.click("questions-submit");
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "session-error")
    });
    ui.act(|window, _| {
        assert!(
            is_visible(window, "question-checks-fmt") && is_visible(window, "questions-submit"),
            "the card stays on the question it was on"
        );
    });
    assert_eq!(ui.session().inputs().len(), 1, "the request is still open");
    ui.shot("refused");

    ui.click("approval-decline");
    ui.wait_for_session("the declined turn", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you declined");
}

/// A question with a timeout shows the daemon's fallback and a countdown,
/// until the user's first key holds it.
#[test]
fn a_timed_question_holds_on_the_first_key() {
    let mut ui = Harness::start("timeout", Script::default());
    new_session_with(&mut ui, "questions timeout");
    ui.wait_until(
        "the countdown and the agent's assumption",
        |window, _, _| {
            is_visible(window, "input-timeout") && is_visible(window, "input-assumption")
        },
    );
    let countdown = ui.label("input-timeout").unwrap_or_default();
    assert!(
        countdown.starts_with("Continuing with Rust in 4:")
            || countdown.starts_with("Continuing with Rust in 5:00"),
        "the countdown names the fallback: {countdown:?}"
    );
    ui.shot("countdown");
    assert_eq!(
        ui.fake().session_holds(),
        0,
        "showing the question holds nothing"
    );

    // The card took the keyboard as it opened, so the keys land in it;
    // the second comes before the daemon says the first held it.
    ui.wait_until("the card to take the keyboard", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).composer_focus_handle(cx).is_focused(window))
    });
    ui.act(|window, _| window.activate_window());
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("shift-tab", cx);
    });
    ui.shot("tab");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("minimized without answering", |window, _, _| {
        is_visible(window, "questions-toggle") && !is_visible(window, "input-card-body")
    });
    ui.wait_until("the hold", |window, cx, app| {
        let held = app.active_session().is_some_and(|view| {
            let inputs = view.read(cx).session().inputs();
            inputs.first().is_some_and(|open| open.timeout().is_none())
        });
        held && !is_visible(window, "input-timeout")
    });
    assert_eq!(ui.fake().session_holds(), 1, "a request is held once");
    ui.shot("held");
    ui.act(|window, cx| window.press("enter", cx));
    ui.click("approval-decline");
    ui.wait_for_session("the declined turn", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you declined");
}

/// Holding on mouse-down removes the countdown, moving the header before
/// mouse-up. The same press must still minimize the pending question.
#[test]
fn minimizing_a_questionnaire_while_the_countdown_disappears() {
    use gpui_kit::MouseButton;

    let mut ui = Harness::start("minimize-timeout", Script::default());
    new_session_with(&mut ui, "questions timeout");
    ui.wait_until("the countdown", |window, _, _| {
        is_visible(window, "input-timeout")
    });
    let mut position = gpui_kit::Point::default();
    ui.act(|window, cx| {
        position = window.find("questions-toggle").bounds().center();
        window.pointer_move(position, None, cx);
        window.pointer_down(position, MouseButton::Left, cx);
    });
    ui.wait_until("the countdown gone", |window, _, _| {
        !is_visible(window, "input-timeout")
    });
    ui.act(|window, cx| window.pointer_up(position, MouseButton::Left, cx));
    ui.act(|window, _| {
        assert!(is_visible(window, "questions-toggle"));
        assert!(!is_visible(window, "input-card-body"));
    });
    assert!(ui.session().inputs()[0].timeout().is_none());
}

/// A question nobody started on by its deadline goes away, and the agent
/// carries on with its fallback, leaving a note of it in the conversation.
#[test]
fn an_expired_question_leaves_what_the_agent_continued_with() {
    let mut ui = Harness::start("expired", Script::default());
    new_session_with(&mut ui, "questions timeout");
    ui.wait_until("the countdown", |window, _, _| {
        is_visible(window, "input-timeout")
    });
    let id = ui.session().id().as_str().to_owned();
    ui.fake().expire_input(&id);
    ui.wait_for_session("the turn going on with the fallback", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    let noted = ui
        .session()
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::Notice(_)))
        .expect("the conversation notes the answer it went on with");
    let note: &'static str = Box::leak(format!("told-{noted}").into_boxed_str());
    ui.wait_until("the note in view, and the card gone", |window, _, _| {
        is_visible(window, note) && !is_visible(window, "input-timeout")
    });
    ui.shot("expired");
}

/// A timed question queued behind an older request shows its fallback with
/// no countdown, and counts down from the deadline the daemon gives once it
/// starts the clock.
#[test]
fn a_queued_question_counts_down_once_its_clock_starts() {
    let mut ui = Harness::start("queued", Script::default());
    new_session_with(&mut ui, "questions queued");
    ui.wait_until("the fallback and the agent's assumption", |window, _, _| {
        is_visible(window, "input-timeout") && is_visible(window, "input-assumption")
    });
    let counting = |label: &str| label.starts_with("Continuing with Rust in ");
    let waiting = ui.label("input-timeout").unwrap_or_default();
    assert!(
        !counting(&waiting),
        "no countdown while queued: {waiting:?}"
    );
    let timeout = ui.session().inputs()[0].timeout().cloned();
    assert!(timeout.is_some_and(|timeout| timeout.is_queued()));
    ui.shot("waiting");

    let id = ui.session().id().as_str().to_owned();
    ui.fake().start_input_clock(&id);
    ui.wait_until("the countdown", |window, _, _| {
        window
            .try_find("input-timeout")
            .and_then(|element| element.label().map(counting))
            .unwrap_or_default()
    });
    let countdown = ui.label("input-timeout").unwrap_or_default();
    assert!(
        countdown.starts_with("Continuing with Rust in 4:")
            || countdown.starts_with("Continuing with Rust in 5:00"),
        "the whole timeout, from the event's deadline: {countdown:?}"
    );
    ui.shot("countdown");

    // A queued one holds on the first key too, so its clock never starts.
    new_session_with(&mut ui, "questions queued");
    ui.wait_until("the queued card, with the keyboard", |window, cx, app| {
        app.active_session().is_some_and(|view| {
            let view = view.read(cx);
            let queued = view.session().inputs().first().and_then(|o| o.timeout());
            queued.is_some_and(rho_ui_core::Timeout::is_queued)
                && !view.composer_focus_handle(cx).is_focused(window)
        })
    });
    ui.act(|window, cx| window.press("down", cx));
    ui.wait_for_session("the hold", |session| {
        session
            .inputs()
            .first()
            .is_some_and(|open| open.timeout().is_none())
    });
    assert_eq!(ui.fake().session_holds(), 1, "the queued question is held");
}

/// A denial carries the user's reason, and a plan approval their feedback.
#[test]
fn denials_and_plan_approvals_carry_text_for_the_model() {
    let mut ui = Harness::start("feedback", Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "approval-allow-once") && is_visible(window, "input-text")
    });
    // Enter in the text box denies, with the text as the reason.
    ui.act(|window, cx| {
        window.click("input-text", cx);
        window.input("not in this repo", cx);
    });
    ui.shot("reason");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the denied turn", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you chose deny: not in this repo");

    ui.send("plan");
    ui.wait_until("the plan approval", |window, _, _| {
        is_visible(window, "approval-approve-auto") && is_visible(window, "input-text")
    });
    ui.act(|window, cx| {
        window.click("input-text", cx);
        window.input("tests first", cx);
    });
    ui.shot("plan");
    ui.click("approval-approve-auto");
    ui.wait_for_session("the approved plan", |session| {
        session.state() == &RunState::Idle
    });
    assert_eq!(last_reply(&mut ui), "you chose approve_plan: tests first");
}

/// A sent message renders as markdown; dragging across it selects the
/// text, which copy puts on the clipboard and "Add to prompt" quotes above
/// the composer, leaving the text box as it was.
#[test]
fn a_sent_message_can_be_selected_copied_and_quoted() {
    let mut ui = Harness::start("select", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| {
        window.input("list **files**", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the sent message", |window, _, _| {
        is_visible(window, "user-0")
    });

    let text = ui.bounds_of("user-0");
    let copied = ui.select_and_copy(text);
    ui.shot("selected");
    assert_eq!(copied.as_deref(), Some("list files"));

    ui.wait_until("its offer", |window, _, _| {
        is_visible(window, "composer-offer")
    });
    ui.click("composer-offer");
    ui.wait_until("the quote above the composer", |window, _, _| {
        is_visible(window, "composer-quote-1") && !is_visible(window, "composer-offer")
    });
    assert_eq!(
        ui.composer_text(),
        "",
        "the quote stays out of the text box"
    );
    // The click put the keyboard in the composer.
    ui.act(|window, cx| window.input("explain", cx));
    ui.shot("quoted");
    let app = ui.app.clone();
    let prompt = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    });
    assert_eq!(prompt.text(), "> list files\n\nexplain");

    ui.click("composer-quote-1-remove");
    ui.wait_until("the quote removed", |window, _, _| {
        !is_visible(window, "composer-quote-1")
    });
}

/// One click on a code block's copy button puts its code, and only its
/// code, on the clipboard.
#[test]
fn a_code_block_copies_in_one_click() {
    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("copy-code", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("the replayed reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply = ui.cx.update(|cx| {
        let view = ui.app.read(cx).active_session().expect("a session is open");
        let last = view.read(cx).session().entries().len() - 1;
        SharedString::from(format!("reply-{last}"))
    });
    ui.wait_until("the reply's code block", |window, _, _| {
        window.try_find("copy-code").is_some()
    });
    ui.act(|window, cx| window.within(reply.clone()).hover("copy-code", cx));
    ui.shot("hovered");
    ui.act(|window, cx| window.within(reply.clone()).click("copy-code", cx));
    ui.shot("copied");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some("fn main() {\n    println!(\"hi\");\n}")
    );
}

/// The reasoning level `session` runs at.
fn reasoning(session: &Session) -> Option<ReasoningLevel> {
    session
        .options()
        .and_then(SessionOptions::reasoning)
        .map(Choices::current)
}

fn permission_mode(session: &Session) -> Option<PermissionMode> {
    session
        .options()
        .and_then(SessionOptions::permission_mode)
        .map(Choices::current)
}

/// The mode the sessions `session` starts open in, once it has said.
fn started_mode(session: &Session) -> Option<StartedMode> {
    session
        .started_session_defaults()
        .map(StartedSessionDefaults::mode)
}

/// The composer's settings: the mode menu on the left, and a button naming
/// the model and reasoning that opens the model list (with search) over
/// the reasoning levels and fast mode. Each change reaches the daemon, and
/// typing searches whichever of them was clicked last.
#[test]
fn composer_settings_change_the_session() {
    let mut ui = Harness::start("settings-panel", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the session settings", |window, _, _| {
        is_visible(window, "config-panel") && is_visible(window, "config-mode")
    });
    ui.shot("composer");

    // Arrows start at the model in use; Enter picks and closes the panel.
    ui.click("config-panel");
    ui.wait_until("the model list", |window, _, _| {
        is_visible(window, "model-fake/large") && is_visible(window, "config-reasoning-high")
    });
    ui.shot("panel");
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    });
    // The session has a reply to hand off.
    confirm_switch(&mut ui);
    ui.wait_for_session("the new model", |session| {
        session
            .options()
            .is_some_and(|options| options.model().current() == &ModelRef::new("fake", "large"))
    });
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "model-fake/large")
    });

    // Search narrows the list by name or value.
    ui.click("config-panel");
    ui.wait_until("the model list", |window, _, _| {
        is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.input("huge", cx));
    ui.wait_until("only the match", |window, _, _| {
        is_visible(window, "model-fake/huge") && !is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.press("enter", cx));
    confirm_switch(&mut ui);
    ui.wait_for_session("the searched model", |session| {
        session
            .options()
            .is_some_and(|options| options.model().current() == &ModelRef::new("fake", "huge"))
    });
    // Closed before the click below, which would otherwise close it.
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "model-fake/huge")
    });

    // Reasoning and fast mode change in place; the panel stays open.
    ui.click("config-panel");
    ui.wait_until("the reasoning levels", |window, _, _| {
        is_visible(window, "config-reasoning-high")
    });
    ui.click("config-reasoning-high");
    ui.wait_for_session("high reasoning", |session| {
        reasoning(session) == Some(ReasoningLevel::High)
    });
    ui.click("config-fast_mode");
    ui.wait_for_session("fast mode", |session| {
        session.options().and_then(SessionOptions::fast_mode) == Some(true)
    });
    // Typing after a click on the band still searches, after what the
    // list kept of the last search.
    ui.act(|window, cx| window.input("x", cx));
    ui.wait_until("the kept search, typed on", |window, _, _| {
        is_visible(window, "model-none")
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input("large", cx);
    });
    ui.wait_until("only the match", |window, _, _| {
        is_visible(window, "model-fake/large") && !is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "config-reasoning-high")
    });

    // The mode menu opens above its button.
    ui.click("config-mode");
    click_label(&mut ui, "Plan");
    ui.wait_for_session("plan mode", |session| {
        permission_mode(session) == Some(PermissionMode::Plan)
    });
    ui.shot("changed");
}

/// The settings panel chooses the mode and model of the sessions a session
/// starts: a switch over the model list points it at them, its tab naming
/// their model. A mode the daemon reports as unknown warns, and leaves the
/// model open to change: one the daemon refuses goes back, with its reason.
/// A change made while a turn runs says it waits for the turn, and applies
/// as the turn ends. The panel opens on the session's own model again.
#[test]
fn the_settings_panel_chooses_for_the_sessions_it_starts() {
    let mut ui = Harness::start(
        "started-sessions",
        Script {
            started_inheritance: rho_ui_core::fake_daemon::StartedInheritance::Before,
            ..Script::default()
        },
    );
    let old = SessionId::from("old");
    ui.fake().save_unreadable_started_choice(&old);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    let started = |session: &Session| session.started_session_defaults().cloned();
    let unknown = StartedSessionDefaults::new(StartedMode::Unknown, None);
    ui.wait_for_session("the unknown mode", |session| {
        started(session).as_ref() == Some(&unknown)
    });
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    ui.click("config-panel");
    ui.wait_until("the switch", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    ui.wait_until(
        "the warning, Default named, the models open to change",
        |window, _, _| {
            is_visible(window, "config-started-unreadable")
                && is_usable(window, "model-fake/large")
                && label_of(window, "model-started-default").as_deref() == Some("Default · Small")
        },
    );
    shoot_settled(&mut ui, "unknown");

    // The fake keeps a saved choice it can't read, and refuses a model.
    ui.click("model-fake/large");
    ui.wait_until("the refusal, the model as it was", |window, _, _| {
        is_visible(window, "session-error") && is_usable(window, "model-fake/large")
    });
    assert_eq!(started(&ui.session()), Some(unknown));

    ui.click("config-started-mode");
    click_menu_item(&mut ui, "Plan");
    let plan = StartedMode::Chosen(PermissionMode::Plan);
    ui.wait_for_session("plan for the sessions it starts", |session| {
        started(session) == Some(StartedSessionDefaults::new(plan, None))
    });
    ui.wait_until("the warning and the refusal gone", |window, _, _| {
        !is_visible(window, "config-started-unreadable")
            && !is_visible(window, "session-error")
            && is_usable(window, "model-fake/large")
    });
    // Typing after the mode's menu still searches; Enter picks the match,
    // and the panel stays open on it.
    ui.act(|window, cx| window.input("large", cx));
    ui.wait_until("only the match", |window, _, _| {
        is_visible(window, "model-fake/large") && !is_visible(window, "model-fake/small")
    });
    ui.act(|window, cx| window.press("enter", cx));
    let large = Some(ModelRef::new("fake", "large"));
    ui.wait_for_session("large for the sessions it starts", |session| {
        started(session) == Some(StartedSessionDefaults::new(plan, large.clone()))
    });
    ui.wait_until("the mode button naming the choice", |window, _, _| {
        label_of(window, "config-started-mode").as_deref() == Some("Plan")
    });
    shoot_settled(&mut ui, "chosen");

    // While a turn runs, the daemon holds a change until the turn ends.
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the panel to close", |window, _, _| {
        !is_visible(window, "config-started-mode")
    });
    ui.send("flaky");
    ui.wait_for_session("the turn under way", |session| session.state().is_busy());
    ui.click("config-panel");
    ui.wait_until("the panel, on the session's own model", |window, _, _| {
        is_visible(window, "config-scope-started") && !is_visible(window, "config-started-mode")
    });
    ui.click("config-scope-started");
    ui.wait_until("the sessions it starts", |window, _, _| {
        is_usable(window, "config-started-mode")
    });
    ui.click("config-started-mode");
    click_menu_item(&mut ui, "Supervised");
    ui.wait_until("the change waiting for the turn", |window, _, _| {
        is_visible(window, "config-started-waiting")
    });
    assert_eq!(
        started(&ui.session()),
        Some(StartedSessionDefaults::new(plan, large.clone()))
    );
    ui.act(|window, _| assert!(!is_visible(window, "config-started-applies")));
    shoot_settled(&mut ui, "waiting");
    ui.fake().finish_retry(&old);
    let supervised = StartedMode::Chosen(PermissionMode::Supervised);
    ui.wait_for_session("supervised once the turn ended", |session| {
        started(session) == Some(StartedSessionDefaults::new(supervised, large.clone()))
    });
    ui.wait_until("no change waiting", |window, _, _| {
        !is_visible(window, "config-started-waiting")
    });
}

/// A socket that takes the app's connection but passes it on to `daemon`
/// only once the returned sender sends or drops, so a test can act while
/// the app connects.
#[cfg(unix)]
fn gated_socket(dir: &Path, daemon: &DaemonTarget) -> (DaemonTarget, std::sync::mpsc::Sender<()>) {
    use std::os::unix::net::{UnixListener, UnixStream};
    let DaemonTarget::Socket(real) = daemon.clone() else {
        panic!("a fake daemon listens on a socket");
    };
    let path = dir.join("gated.sock");
    let listener = UnixListener::bind(&path).expect("bind the gated socket");
    let (open, gate) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((app, _)) = listener.accept() else {
            return;
        };
        let _ = gate.recv();
        let daemon = UnixStream::connect(&real).expect("reach the fake daemon");
        let (mut app_in, mut daemon_out) = (
            app.try_clone().expect("clone the app's end"),
            daemon.try_clone().expect("clone the daemon's end"),
        );
        std::thread::spawn(move || std::io::copy(&mut app_in, &mut daemon_out));
        let (mut daemon_in, mut app_out) = (daemon, app);
        let _ = std::io::copy(&mut daemon_in, &mut app_out);
    });
    (DaemonTarget::Socket(path), open)
}

/// A new session asked for while this machine connects waits for the
/// daemon, then opens, rather than failing as not connected.
#[test]
// The gate proxies a Unix socket.
#[cfg(unix)]
fn a_draft_opened_while_connecting_waits_for_the_daemon() {
    let daemon = FakeDaemon::start(Script::default());
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (target, open) = gated_socket(dir.path(), &daemon.target());
    let mut ui = Harness::open(
        "draft-connecting",
        target,
        Some(daemon),
        Projects::default(),
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "draft-error-notice"),
            "it waits, not fails"
        );
    });
    drop(open);
    ui.wait_until("the draft's session", |window, cx, app| {
        is_visible(window, "config-panel")
            && app
                .draft()
                .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
}

/// Settle and snooze from a row's hover buttons and its context menu, and
/// bring sessions back from the opened Settled shelf, whose rows show their
/// details on hover. Each move is saved as the session's mark in the daemon.
#[test]
fn settle_and_snooze_move_sessions_between_lists() {
    let mut ui = Harness::start("shelves", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && is_visible(window, "session-local-old")
    });

    ui.act(|window, cx| window.hover("session-local-s1", cx));
    ui.shot("hover");
    ui.click("settle");
    ui.wait_until("s1 on the settled list", |window, _, _| {
        !is_visible(window, "session-local-s1") && is_visible(window, "toggle-settled")
    });
    ui.wait_for_daemon("s1 marked done", |fake| {
        matches!(fake.mark("s1"), Some(SessionMark::Done { .. }))
    });
    ui.shot("settled-entry");

    ui.click("toggle-settled");
    ui.wait_until(
        "the settled shelf under the active sessions",
        |window, _, _| {
            is_visible(window, "session-local-s1") && is_visible(window, "session-local-old")
        },
    );
    ui.act(|window, cx| window.hover("session-local-s1", cx));
    // The card opens after a short delay, on the scheduler's clock.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the details card", |window, _, _| {
        is_visible(window, "session-card")
    });
    ui.shot("settled-shelf");

    // Restoring the last settled session empties and folds the shelf.
    ui.click("restore");
    ui.wait_until("s1 back on the active list", |window, _, _| {
        is_visible(window, "session-local-s1")
            && is_visible(window, "session-local-old")
            && !is_visible(window, "toggle-settled")
    });
    // Kept, not cleared: a clear would leave it settled by its age.
    ui.wait_for_daemon("s1 marked kept", |fake| {
        matches!(fake.mark("s1"), Some(SessionMark::Kept { .. }))
    });

    ui.act(|window, cx| window.hover("session-local-old", cx));
    ui.click("snooze");
    ui.click("snooze-4h");
    ui.wait_until("old on the snoozed list", |window, _, _| {
        !is_visible(window, "session-local-old") && is_visible(window, "toggle-snoozed")
    });
    ui.wait_for_daemon("old marked snoozed", |fake| {
        matches!(fake.mark("old"), Some(SessionMark::Snoozed { .. }))
    });

    // The context menu offers the same moves.
    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    ui.shot("menu");
    let settle = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            // The hover buttons have a Settle too; take the menu's.
            window
                .find_all_by_label("Settle")
                .into_iter()
                .find(|item| item.path().contains(&"popup-menu".into()))
                .map(|item| item.bounds().center())
        })
        .expect("window is open")
        .expect("the context menu has a Settle item");
    ui.act(|window, cx| {
        window.pointer_down(settle, MouseButton::Left, cx);
        window.pointer_up(settle, MouseButton::Left, cx);
    });
    ui.wait_until("s1 settled from the menu", |window, _, _| {
        !is_visible(window, "session-local-s1") && is_visible(window, "toggle-settled")
    });
    ui.shot("both-shelves");
}

/// A mark another rho-ui, or the daemon, gives a session the app follows
/// moves its row at once, and has the app read the machine's sessions
/// again, so that a list read before the mark can't put the old one back.
#[test]
fn a_mark_set_elsewhere_moves_a_followed_session() {
    // `open_old_session` waits for a replay of more than 20 entries.
    let script = Script {
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start("mark-elsewhere", script);
    ui.open_old_session();
    let lists = ui.fake().detailed_lists();
    ui.fake().set_mark("old", &NewSessionMark::Done);
    ui.wait_until("old on the settled list", |window, _, _| {
        !is_visible(window, "session-local-old") && is_visible(window, "toggle-settled")
    });
    ui.wait_for_daemon("the sessions listed again", |fake| {
        fake.detailed_lists() > lists
    });
}

/// A daemon from before marks lists its sessions by age alone, and a move
/// it can't save is undone with an error.
#[test]
fn a_daemon_from_before_marks_refuses_a_move() {
    let script = Script {
        session_lists: SessionLists::Plain,
        ..Script::default()
    };
    let mut ui = Harness::start_with("marks-unserved", script, &[]);
    ui.wait_until("the settled entry", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    ui.wait_until("the settled shelf", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let notifications = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, cx| window.notifications(cx).len())
            .expect("window is open")
    };
    let before = notifications(&mut ui);
    ui.act(|window, cx| window.hover("session-local-s1", cx));
    ui.click("restore");
    ui.poll(
        WAIT,
        "the error",
        |ui| notifications(ui) > before,
        Harness::labels_seen,
    );
    // Folded, the shelf hides s1 once the daemon's list puts it back.
    ui.click("toggle-settled");
    ui.wait_until("s1 settled again", |window, _, _| {
        !is_visible(window, "session-local-s1") && is_visible(window, "toggle-settled")
    });
    assert_eq!(ui.fake().mark("s1"), None);
}

/// An opened shelf shows its newest 25 sessions, Show more adds the rest,
/// and folding it goes back to 25.
#[test]
fn a_long_shelf_shows_25_sessions_at_a_time() {
    use gpui_kit::{point, ScrollDelta};
    let script = Script {
        past_sessions: 30,
        ..Script::default()
    };
    // Long quiet: all 32 sessions start settled.
    let mut ui = Harness::start_with("shelf-pages", script, &[]);
    ui.wait_until("the settled entry", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    let to_end = |ui: &mut Harness| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-5000.)));
        ui.act(|window, cx| window.scroll("sidebar", down, cx));
    };
    ui.wait_until("the settled shelf", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    to_end(&mut ui);
    // s1, old, then past-0 to past-22.
    ui.wait_until("25 sessions, then Show more", |window, _, _| {
        is_visible(window, "session-local-past-22") && is_visible(window, "more-settled")
    });
    ui.act(|window, _| {
        assert!(window.try_find("session-local-past-23").is_none());
    });
    ui.shot("first-page");

    ui.click("more-settled");
    to_end(&mut ui);
    ui.wait_until("the rest, with no Show more", |window, _, _| {
        is_visible(window, "session-local-past-29") && !is_visible(window, "more-settled")
    });
    ui.shot("all");

    let up = ScrollDelta::Pixels(point(px(0.), px(5000.)));
    ui.act(|window, cx| window.scroll("sidebar", up, cx));
    ui.wait_until("the shelf's header", |window, _, _| {
        is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    ui.click("toggle-settled");
    ui.wait_until("the settled shelf", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    to_end(&mut ui);
    ui.wait_until("25 sessions again", |window, _, _| {
        is_visible(window, "more-settled") && window.try_find("session-local-past-23").is_none()
    });
}

/// The row menu renames a session in place and saves the title in its
/// daemon, Escape leaving it as it was; pins a session above newer ones;
/// and copies a session's ID.
#[test]
fn the_row_menu_renames_pins_and_copies_a_session() {
    let mut ui = Harness::start("row-menu", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && is_visible(window, "session-local-old")
    });

    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    ui.shot("menu");
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| {
        window.input("never saved", cx);
        window.press("escape", cx);
    });
    assert_eq!(ui.label("session-local-s1-title").as_deref(), Some("first"));

    ui.act(|window, cx| window.right_click("session-local-old", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| window.input("Parser work", cx));
    ui.shot("renaming");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the title saved", |fake| {
        fake.title("old").as_deref() == Some("Parser work")
    });
    assert_eq!(
        ui.label("session-local-old-title").as_deref(),
        Some("Parser work")
    );
    assert_eq!(ui.fake().title("s1").as_deref(), Some("first"));

    let above = |window: &Window, top: &'static str, below: &'static str| {
        bounds(window, top)
            .zip(bounds(window, below))
            .is_some_and(|(top, below)| top.origin.y < below.origin.y)
    };
    ui.act(|window, _| {
        assert!(
            above(window, "session-local-s1", "session-local-old"),
            "newest first"
        );
    });
    ui.act(|window, cx| window.right_click("session-local-old", cx));
    click_label(&mut ui, "Pin");
    ui.wait_until("the pinned session on top", |window, _, _| {
        above(window, "session-local-old", "session-local-s1")
            && is_visible(window, "session-local-old-pinned")
            && !is_visible(window, "session-local-s1-pinned")
    });
    ui.wait_for_daemon("old marked pinned", |fake| {
        matches!(fake.mark("old"), Some(SessionMark::Pinned { .. }))
    });
    ui.shot("pinned");

    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    click_label(&mut ui, "Copy");
    click_label(&mut ui, "Session ID");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("s1"));
}

/// A title that fails to save, as the daemon refuses it or isn't connected,
/// opens its row's box again with that title, and leaves the keyboard where
/// the user types by then. A click in the box and Enter save it.
#[test]
fn a_rename_that_fails_opens_again_with_its_title() {
    const BOX: &str = "session-local-old-rename";
    let mut ui = Harness::start("rename-failed", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && is_visible(window, "session-local-old")
    });
    // Opened and left, so its row follows the daemon's jobs again.
    ui.click("session-local-old");
    ui.wait_for_session("the session to rename", |session| {
        session.id().as_str() == "old"
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the open session", |session| {
        session.title() == Some("first")
    });
    let rename = |ui: &mut Harness, title: &str| {
        ui.act(|window, cx| window.right_click("session-local-old", cx));
        click_label(ui, "Rename…");
        ui.act(|window, cx| {
            window.input(title, cx);
            window.press("enter", cx);
        });
    };
    let before = ui.fake().title("old");
    // Rho takes no control characters in a title.
    rename(&mut ui, "Parser\u{7}");
    ui.type_in("hel");
    ui.wait_until("the box again", |window, _, _| is_visible(window, BOX));
    ui.act(|window, cx| window.input("lo", cx));
    assert_eq!(ui.composer_text(), "hello", "the keyboard stays");
    // Past the notice's motion.
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "again");
    assert_eq!(ui.fake().title("old"), before);
    ui.fake().pose("old", Pose::Working);
    ui.wait_until("its work on its row", |window, _, _| {
        says(window, "session-local-old", "Working")
    });

    ui.click(BOX);
    ui.act(|window, cx| {
        window.press("end", cx);
        window.press("backspace", cx);
        window.input(" work", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the title saved", |fake| {
        fake.title("old").as_deref() == Some("Parser work")
    });
    ui.wait_until("the box gone", |window, _, _| !is_visible(window, BOX));

    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    rename(&mut ui, "Lexer work");
    ui.wait_until("the box again", |window, _, _| is_visible(window, BOX));
    let hellos = ui.fake().hellos();
    ui.click("retry-local");
    ui.wait_for_daemon("back", |fake| fake.hellos() > hellos);
    // Listed at work again, the row has gone below the one at rest.
    ui.wait_until("its work again", |window, _, _| {
        says(window, "session-local-old", "Working")
    });
    // The row's menu, as the keyboard opens too, goes on with that title.
    ui.act(|window, cx| window.right_click("session-local-old", cx));
    click_label(&mut ui, "Rename…");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the other title saved", |fake| {
        fake.title("old").as_deref() == Some("Lexer work")
    });
}

/// Snoozing a session that started others saves the mark of each in the
/// daemon, so another rho-ui shows the whole family snoozed. Pinning the
/// snoozed starter brings the family back, as Restore does.
#[test]
fn a_move_marks_a_whole_family_in_the_daemon() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w1", "Write the parser", Started::Idle);
    keep(&fake, &["s1", "old"]);
    let target = fake.target();
    let mut ui = Harness::open("family-move", target, Some(fake), Projects::default());
    ui.wait_until("the starter", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.act(|window, cx| window.hover("session-local-s1", cx));
    ui.click("snooze");
    ui.click("snooze-4h");
    ui.wait_until("the family on the snoozed list", |window, _, _| {
        !is_visible(window, "session-local-s1") && is_visible(window, "toggle-snoozed")
    });
    ui.wait_for_daemon("s1 and w1 marked snoozed", |fake| {
        ["s1", "w1"]
            .iter()
            .all(|id| matches!(fake.mark(id), Some(SessionMark::Snoozed { .. })))
    });

    ui.click("toggle-snoozed");
    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    click_label(&mut ui, "Pin");
    ui.wait_for_daemon("s1 pinned and w1 kept", |fake| {
        matches!(fake.mark("s1"), Some(SessionMark::Pinned { .. }))
            && matches!(fake.mark("w1"), Some(SessionMark::Kept { .. }))
    });
    ui.wait_until("the family back on the active list", |window, _, _| {
        is_visible(window, "session-local-s1") && !is_visible(window, "toggle-snoozed")
    });
}

/// The starter's activity opens its Agents tab. A session rho settled
/// when its pull request merged is still reachable by title.
#[test]
fn a_starters_activity_opens_its_agents() {
    let fake = FakeDaemon::start(Script::default());
    // First, so the daemon dates it no later than it stamps the mark.
    fake.start_session("s1", "w0", "Merge the lexer", Started::Idle);
    fake.set_mark("w0", &NewSessionMark::Done);
    fake.start_session("s1", "w1", "Write the parser", Started::Idle);
    fake.start_session("s1", "w2", "Test the parser", Started::Idle);
    fake.start_session("s1", "w3", "Review the parser", Started::Working);
    keep(&fake, &["s1", "old"]);
    let target = fake.target();
    let mut ui = Harness::open("started", target, Some(fake), Projects::default());
    ui.wait_for_label("session-local-s1-status", "Working");
    let card = session_card::facts(&mut ui, "session-local-s1");
    assert!(
        card.contains(&"4 agents · 1 in progress".to_owned()),
        "{card:?}"
    );
    ui.act(|window, cx| window.right_click("session-local-s1", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.wait_for_session("the starter open", |session| session.id().as_str() == "s1");
    ui.settle();
    ui.wait_for_label("agents-finished", "Finished · 3");
    ui.act(|window, _| {
        assert!(is_visible(window, "agents-item-local-w3"));
        assert!(!is_visible(window, "session-local-w3"));
    });
    ui.shot("open");
    ui.click("agents-item-local-w3");
    ui.wait_for_session("the working session open", |session| {
        session.id().as_str() == "w3"
    });
    ui.search_sidebar("lexer");
    ui.click("session-local-w0");
    ui.wait_for_session("the merged session open", |session| {
        session.id().as_str() == "w0"
    });
    ui.shot("merged-on-screen");
}

/// Settling a search result marks it alone. Another session rho settled
/// when its pull request merged can be restored the same way.
#[test]
fn a_started_session_settles_and_restores_independently() {
    let fake = FakeDaemon::start(Script::default());
    // First, so the daemon dates it no later than it stamps the mark.
    fake.start_session("s1", "w0", "Merge the lexer", Started::Idle);
    fake.set_mark("w0", &NewSessionMark::Done);
    let mut merged = linked_pr(
        "github.com",
        15,
        "Fix the lexer",
        PullRequestLinkOrigin::Agent,
    );
    if let Some(summary) = &mut merged.summary {
        summary.state = PullRequestState::Merged;
    }
    fake.edit_pull_requests(&SessionKey::local("w0").id, |set| set.linked.push(merged));
    fake.start_session("s1", "w1", "Write the parser", Started::Idle);
    fake.start_session("s1", "w2", "Review the parser", Started::Working);
    keep(&fake, &["s1", "old"]);
    let target = fake.target();
    let mut ui = Harness::open("child-settle", target, Some(fake), Projects::default());
    ui.wait_for_label("session-local-s1-status", "Working");
    ui.shot("summary");
    ui.search_sidebar("parser");
    ui.wait_until("only the matching sessions", |window, _, _| {
        is_visible(window, "session-local-w1")
            && is_visible(window, "session-local-w2")
            && !is_visible(window, "session-local-s1")
            && !is_visible(window, "session-local-w0")
    });

    ui.act(|window, cx| window.hover("session-local-w1", cx));
    ui.wait_until("Settle on the hovered row", |window, _, _| {
        is_visible(window, "settle")
    });
    ui.shot("hovered");
    ui.act(|window, cx| window.right_click("session-local-w1", cx));
    ui.shot("menu");
    click_menu_item(&mut ui, "Settle");
    ui.wait_for_daemon("w1 settled, and nothing else", |fake| {
        matches!(fake.mark("w1"), Some(SessionMark::Done { .. }))
            && matches!(fake.mark("s1"), Some(SessionMark::Kept { .. }))
            && fake.mark("w2").is_none()
    });
    ui.search_sidebar("lexer");
    ui.wait_until("the merged session in search", |window, _, _| {
        is_visible(window, "session-local-w0")
    });
    ui.act(|window, cx| window.hover("session-local-w0", cx));
    ui.wait_until("Restore on the hovered row", |window, _, _| {
        is_visible(window, "restore")
    });
    ui.shot("opened");
    ui.click("restore");
    ui.wait_for_daemon("w0 kept, w1 still settled", |fake| {
        matches!(fake.mark("w0"), Some(SessionMark::Kept { .. }))
            && matches!(fake.mark("w1"), Some(SessionMark::Done { .. }))
    });
}

/// Starts a lead, "new-2", from the sidebar with the first message "Fix
/// the parser!", in a rho home of its own, which the lead's folder is
/// made in: keep it for as long as the test reads that folder.
fn start_lead(shots: &'static str) -> (Harness, tempfile::TempDir) {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with(shots, daemon.target(), Some(daemon), machines);
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Lead");
    ui.wait_until("the lead's draft", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    ui.send("Fix the parser!");
    ui.wait_for_session("the lead", |session| session.id().as_str() == "new-2");
    (ui, rho_home)
}

/// A lead starts as rho's lead agent in a folder of its own, named from its
/// first message, made in the rho home's leads, and lists under the Leads
/// header. A new session from it starts in a project, not in its folder.
#[test]
fn a_lead_starts_in_a_folder_of_its_own_and_lists_apart() {
    let (mut ui, rho_home) = start_lead("leads");
    let leads = platform::canonicalize(&rho_home.path().join("leads")).expect("the leads root");
    let folder = leads.join("fix-the-parser");
    assert_eq!(
        (ui.fake().agent("new-2"), ui.fake().cwd("new-2")),
        (Some(LEAD_AGENT.to_owned()), Some(folder.clone()))
    );
    assert!(folder.is_dir(), "the lead's folder is made");
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let lead = app.read(cx).active_session().expect("the lead's view");
        assert_eq!(lead.read(cx).composer_placeholder(), Kind::Lead);
    });
    ui.wait_until("the lead under the header", |window, _, _| {
        is_visible(window, "leads-header") && is_visible(window, "session-local-new-2")
    });
    ui.shot("listed");

    ui.choose_new("Session");
    ui.wait_until("a session's draft", |_, _, app| app.draft().is_some());
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let draft = app.read(cx).draft().expect("the draft");
        let draft = draft.read(cx);
        assert_eq!(draft.kind(), Kind::Session);
        assert!(
            !draft.cwd().path.starts_with(&leads),
            "a session's draft works outside the leads: {:?}",
            draft.cwd().path
        );
    });
}

/// No project in the picker starts a session in a scratch folder of its
/// own, named from its first message, in the rho home's scratch, in its
/// checkout with no worktree. It is in no project: its sidebar row and
/// title bar name none, and a new session from it starts in a project.
#[test]
fn a_session_in_no_project_starts_in_a_scratch_folder() {
    let rho_home = tempfile::tempdir().expect("a rho home");
    let daemon = FakeDaemon::start(Script::default());
    let machines = Machines {
        projects: Projects::of(["/w/a"]),
        rho_home: Some(rho_home.path().to_path_buf()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("scratch", daemon.target(), Some(daemon), machines);
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    let scratch = platform::canonicalize(rho_home.path())
        .expect("the rho home")
        .join("scratch");
    ui.choose_new("Session");
    // Moved sooner, the draft would open no session in /tmp first.
    ui.wait_until(
        "the draft's session, No project offered",
        |window, cx, app| {
            checked(window, "project-none") == Some(false)
                && app
                    .draft()
                    .is_some_and(|draft| draft.read(cx).session_key().is_some())
        },
    );
    ui.shot("picker");

    ui.click("project-none");
    ui.settle();
    ui.wait_until("the draft in the scratch root", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == scratch && draft.session_key().is_some()
        })
    });
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build?")
    );
    ui.send("Try a quick thing");
    // The draft's own sessions, in /tmp then in the root, came first.
    ui.wait_for_session("the scratch session", |session| {
        session.id().as_str() == "new-3"
    });
    let folder = scratch.join("try-a-quick-thing");
    assert_eq!(ui.fake().cwd("new-3"), Some(folder.clone()));
    assert!(folder.is_dir(), "its folder is made");
    assert_eq!(ui.fake().worktrees(), 0, "no worktree");
    ui.wait_until("its row", |window, _, _| {
        is_visible(window, "session-local-new-3")
    });
    // The title bar reads its title alone.
    let names = ui.label("session-local-new-3-project-names");
    assert_eq!(names.as_deref(), Some(""), "the row names no project");
    assert_eq!(
        ui.label("title-project-names"),
        None,
        "nor does the title bar"
    );
    let app = ui.app.clone();
    ui.act(|_, cx| {
        let view = app.read(cx).active_session().expect("the session's view");
        assert!(view.read(cx).in_no_project(cx));
    });
    ui.shot("session");

    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("the session's view");
        let composer = view.read(cx).composer_focus_handle(cx);
        window.focus(&composer, cx);
        window.press("secondary-n", cx);
    });
    ui.wait_until("a new draft in a project", |window, cx, app| {
        checked(window, "project-none") == Some(false)
            && app.draft().is_some_and(|draft| {
                let draft = draft.read(cx);
                !draft.in_no_project(cx) && draft.cwd().path == std::env::temp_dir()
            })
    });
}

/// A lead's panel starts on Agents, beside Brief. Agents lists the lead's
/// workstreams, each with what it comes to, and those rho marked Done
/// folded under a header that counts them until it opens them; it lists
/// no pull requests of its own. A session's row opens that session, whose
/// panel offers Agents but not Brief. Coming back, the finished part is as
/// the user left it. Brief reads the lead's brief again as its turn
/// ends, here from `brief.md`, as an older lead has no `BRIEF.md`.
#[test]
fn a_leads_panel_shows_its_agents_and_brief() {
    let (mut ui, _rho_home) = start_lead("lead-view");
    ui.wait_until("the lead's tabs", |_, cx, app| {
        app.panel_tabs(cx) == [Surface::Agents, Surface::Brief]
    });
    let app = ui.app.clone();
    ui.act(|_, cx| {
        assert_eq!(
            app.read(cx).note_text(cx),
            None,
            "no brief before the lead writes one"
        );
    });

    // In its first turn the lead writes its brief, and starts a session
    // that works and one whose PR merged, which rho marks Done.
    let folder = ui.fake().cwd("new-2").expect("the lead's folder");
    let brief = "# Fix the parser\n\nOne session writes it, one tests it.\n";
    std::fs::write(folder.join("brief.md"), brief).expect("write the brief");
    ui.fake()
        .start_session("new-2", "w1", "Write the parser", Started::Working);
    ui.fake()
        .start_session("new-2", "w2", "Test the parser", Started::Idle);
    let mut merged = linked_pr(
        "github.com",
        15,
        "Fix the lexer",
        PullRequestLinkOrigin::Agent,
    );
    merged
        .summary
        .iter_mut()
        .for_each(|summary| summary.state = PullRequestState::Merged);
    ui.fake()
        .edit_pull_requests(&SessionKey::local("w2").id, |set| {
            set.linked.push(merged);
        });
    ui.fake().set_mark("w2", &NewSessionMark::Done);
    // Its turn ends after the brief is written, which the panel reads.
    ui.wait_until("the lead's own approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
            && label_of(window, "session-local-new-2-status")
                .is_some_and(|label| label.starts_with("Needs you"))
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the lead's turn to end", |session| {
        session.state() == &RunState::Idle
    });

    ui.toggle_panel_key();
    ui.wait_until("Agents showing, beside Brief", |window, cx, app| {
        is_visible(window, "agents") && app.panel_tabs(cx) == [Surface::Agents, Surface::Brief]
    });
    let finished = "agents-item-local-w2";
    // The daemon's jobs, polled each second, list the sessions it started.
    advance_until(&mut ui, Duration::from_secs(1), "the lead's agents", |ui| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let shown = [
                    "agents-workstreams",
                    "agents-item-local-w1",
                    "agents-finished",
                ];
                // The finished part starts folded.
                shown.iter().all(|id| is_visible(window, *id)) && !is_visible(window, finished)
            })
            .expect("window is open")
    });
    ui.wait_for_label("agents-item-local-w1-rollup", "Working");
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.wait_until("the active worker on the lead row", |window, _, _| {
        label_of(window, "session-local-new-2-status").is_some_and(|label| label == "Working")
    });
    ui.shot("agents");

    // The finished part's header opens it, folds it, and opens it again.
    for shows in [true, false, true] {
        ui.click("agents-finished");
        ui.settle();
        ui.wait_until("the part to open or fold", |window, _, _| {
            is_visible(window, finished) == shows
        });
    }
    ui.wait_for_label("agents-item-local-w2-rollup", "#15 · Merged");
    ui.shot("agents-finished-open");

    ui.click("panel-tab-brief");
    ui.wait_until("the lead's brief", |window, cx, app| {
        is_visible(window, "brief-text") && app.note_text(cx).as_deref() == Some(brief)
    });
    ui.shot("brief");

    ui.click("panel-tab-agents");
    ui.click("agents-item-local-w1");
    ui.wait_for_session("the started session open", |session| {
        session.id().as_str() == "w1"
    });
    ui.wait_until(
        "its panel, offering neither Agents nor Brief",
        |window, cx, app| {
            app.panel_tabs(cx).is_empty()
                && is_visible(window, "open-surface-files")
                && !is_visible(window, "open-surface-agents")
                && !is_visible(window, "open-surface-brief")
        },
    );

    // Back on the lead, its finished part is still open.
    ui.click("session-local-new-2");
    ui.wait_for_session("the lead open", |session| session.id().as_str() == "new-2");
    ui.wait_until("Agents, its finished part open", |window, _, _| {
        is_visible(window, "agents") && is_visible(window, finished)
    });
}

/// Sessions quiet for long start settled. A draft makes no session until
/// its first message, and leaving it drops it. A session can be deleted.
#[test]
fn drafts_are_free_quiet_sessions_start_settled_and_sessions_delete() {
    let mut ui = Harness::start_with("drafts", Script::default(), &[]);
    ui.wait_until("the settled entry", |window, _, _| {
        is_visible(window, "toggle-settled") && !is_visible(window, "session-local-s1")
    });
    ui.shot("settled-by-default");

    // Leaving an unused draft drops it and stops following its session,
    // which, never prompted, the daemon doesn't list.
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the draft's session", |window, _, _| {
        is_visible(window, "draft-view") && is_visible(window, "config-panel")
    });
    ui.click("toggle-settled");
    ui.wait_until("the settled shelf", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.shot("settled-opened");
    ui.click("session-local-s1");
    ui.wait_until("the saved session", |window, _, app| {
        !is_visible(window, "draft-view") && app.active_session().is_some()
    });

    // A draft that gets a message becomes a session.
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| {
        window.input("list files", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(
        ui.session().id().as_str(),
        "new-2",
        "the second draft's session"
    );
    ui.click("approval-allow-once");
    // Once its turn ends, so the row stays put for the right click.
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.wait_until("the new session listed", |window, _, _| {
        is_visible(window, "session-local-new-2")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "session-local-new-1"),
            "the unused draft's session isn't listed"
        );
    });

    ui.act(|window, cx| window.right_click("session-local-new-2", cx));
    click_label(&mut ui, "Delete…");
    ui.shot("delete-confirm");
    click_label(&mut ui, "Delete");
    ui.wait_until("the session gone", |window, _, app| {
        !is_visible(window, "session-local-new-2") && app.active_session().is_none()
    });
}

/// A draft left with a message waits at the top of the sidebar with its
/// session: a click brings it back as it was, and Send starts it in that
/// session. Discard drops one; an empty draft is never listed.
#[test]
fn a_draft_left_with_a_message_waits_in_the_sidebar() {
    let mut ui = Harness::start("draft-left", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let (first, session) = leave_a_draft(&mut ui, "fix the flaky test");
    assert_eq!(
        ui.label(SharedString::from(format!("{first}-title")))
            .as_deref(),
        Some("fix the flaky test")
    );
    let (second, _) = leave_a_draft(&mut ui, "rename the crate");
    ui.act(|window, cx| window.hover(second.clone(), cx));
    shots(&mut ui, "listed");

    ui.click("discard-draft");
    ui.wait_until("the second draft gone", |window, _, _| {
        !is_visible(window, second.clone()) && is_visible(window, first.clone())
    });

    ui.act(|window, cx| window.click(first.clone(), cx));
    ui.wait_until("the first draft back as it was", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.composer_prompt(cx).text() == "fix the flaky test"
                && draft.session_key().as_ref() == Some(&session)
        })
    });
    ui.shot("back");
    // New session leaves a draft with a message listed, for a fresh one.
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("a fresh draft", |window, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).composer_prompt(cx).is_empty())
            && is_visible(window, first.clone())
    });
    ui.act(|window, cx| window.click(first.clone(), cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the draft started in its session", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).key() == session)
            && !is_visible(window, first.clone())
    });

    ui.choose_new("Session");
    close_project_window(&mut ui);
    let empty = draft_row(&mut ui);
    ui.click("session-local-s1");
    ui.wait_until("the empty draft gone, unlisted", |window, _, app| {
        app.draft().is_none() && !is_visible(window, empty.clone())
    });
}

/// Opens a draft, types `text` in it once its session opens, and leaves
/// it for session s1. Returns its sidebar row's element ID and its session.
fn leave_a_draft(ui: &mut Harness, text: &str) -> (SharedString, SessionKey) {
    ui.choose_new("Session");
    close_project_window(ui);
    ui.wait_until("the draft's session", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).session_key().is_some())
    });
    ui.type_in(text);
    let row = draft_row(ui);
    let app = ui.app.clone();
    let session = ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft is on screen");
        draft.read(cx).session_key().expect("its session is open")
    });
    ui.click("session-local-s1");
    ui.wait_until("the draft listed", |window, _, app| {
        app.active_session().is_some() && is_visible(window, row.clone())
    });
    (row, session)
}

/// The element ID the sidebar gives the draft on screen.
fn draft_row(ui: &mut Harness) -> SharedString {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let draft = app.read(cx).draft().expect("the draft is on screen");
        format!("draft-{}", draft.entity_id()).into()
    })
}

/// Says yes to the confirm a model switch that hands off asks first, and
/// waits out its fade.
fn confirm_switch(ui: &mut Harness) {
    click_label(ui, "Switch");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the confirm gone", |window, _, _| {
        window.try_find_by_label("Switch").is_none()
    });
}

/// Clicks the element labelled `label`, such as a menu item or dialog
/// button, once it shows.
fn click_label(ui: &mut Harness, label: &str) {
    ui.wait_until(&format!("something labelled {label:?}"), |window, _, _| {
        window.try_find_by_label(label).is_some()
    });
    let center = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            window
                .try_find_by_label(label)
                .map(|item| item.bounds().center())
        })
        .expect("window is open")
        .unwrap_or_else(|| panic!("nothing labelled {label:?}"));
    ui.act(|window, cx| {
        window.pointer_down(center, MouseButton::Left, cx);
        window.pointer_up(center, MouseButton::Left, cx);
    });
}

/// The labels of the open menu's items, top to bottom.
fn menu_labels(window: &Window) -> Vec<String> {
    let mut items = window.find_all_by_role(gpui_kit::Role::MenuItem);
    items.sort_by(|a, b| {
        let (a, b) = (a.bounds().top(), b.bounds().top());
        a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
    });
    items
        .into_iter()
        .filter_map(|item| item.label().map(str::to_owned))
        .collect()
}

/// Opens the title bar's ⋯ menu and picks its item `label`.
fn open_from_menu(ui: &mut Harness, label: &str) {
    ui.click("session-menu");
    click_menu_item(ui, label);
}

/// Clicks the open menu's item labelled `label`, as [`click_label`] does,
/// not something else that shares the label, such as a sidebar row's
/// machine or a row of the model list.
fn click_menu_item(ui: &mut Harness, label: &str) {
    let item = |window: &Window| {
        window
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .find(|item| item.label() == Some(label))
            .map(|item| item.bounds().center())
    };
    ui.wait_until(
        &format!("a menu item labelled {label:?}"),
        |window, _, _| item(window).is_some(),
    );
    let center = ui
        .cx
        .update_window(ui.window, |_, window, _| item(window))
        .expect("window is open")
        .unwrap_or_else(|| panic!("no menu item labelled {label:?}"));
    ui.act(|window, cx| {
        window.pointer_down(center, MouseButton::Left, cx);
        window.pointer_up(center, MouseButton::Left, cx);
    });
}

/// Every item in the macOS menu bar works where it's chosen: the window
/// handles its action, else the app does. An item nothing handles shows
/// greyed out and does nothing. Items that edit text work in a text box.
/// Back works in a session another one started, and not in a draft, which
/// has nothing above it. Choosing Settings opens the settings, as a menu
/// item dispatches it.
#[cfg(target_os = "macos")]
#[test]
fn the_menu_bar_offers_only_what_works() {
    use gpui_kit::OwnedMenuItem;

    let mut ui = Harness::start("menu-bar", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let menus = ui.cx.update(|cx| cx.get_menus()).expect("a menu bar");
    let action_of = |title: &str, label: &str| {
        menus
            .iter()
            .filter(|menu| menu.name == title)
            .flat_map(|menu| &menu.items)
            .find_map(|item| match item {
                OwnedMenuItem::Action { name, action, .. } if name == label => {
                    Some(action.boxed_clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {title} > {label} in the menu bar"))
    };
    let back = action_of("View", "Back");

    ui.fake()
        .start_session("s1", "w1", "Write the parser", Started::Idle);
    ui.search_sidebar("parser");
    ui.click("session-local-w1");
    ui.wait_for_session("the child", |session| session.id().as_str() == "w1");
    ui.act(|window, _| window.activate_window());
    let works = ui.cx.update(|cx| cx.is_action_available(back.as_ref()));
    assert!(works, "View > Back does nothing in a child session");

    ui.search_sidebar("");
    ui.choose_new("Session");
    // The draft's composer has the keyboard, so the Edit items apply.
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, _| window.activate_window());
    let mut items = 0;
    for menu in &menus {
        for item in &menu.items {
            let OwnedMenuItem::Action { name, action, .. } = item else {
                continue;
            };
            items += 1;
            let works = ui.cx.update(|cx| cx.is_action_available(action.as_ref()));
            if action.partial_eq(back.as_ref()) {
                assert!(!works, "{} > {name} is offered in a draft", menu.name);
            } else {
                assert!(works, "{} > {name} does nothing here", menu.name);
            }
        }
    }
    assert!(items > 10, "the menu bar lists its items, not {items}");

    let settings = action_of("Rho", "Settings…");
    ui.cx.update(|cx| cx.dispatch_action(settings.as_ref()));
    ui.wait_until("the settings dialog", |window, _, _| {
        is_visible(window, "scroll-off")
    });
}

/// The gear opens settings in a dialog over the sessions; a new scale
/// reaches the theme; About opens; Escape closes.
#[test]
fn settings_open_apply_and_close() {
    let mut ui = Harness::start("settings", Script::default());
    open_settings(&mut ui);
    ui.shot("open");
    ui.act(|window, _| {
        let panel = bounds(window, "settings-view").expect("settings are shown");
        let viewport = window.viewport_size();
        assert_eq!(
            panel.size.height,
            viewport.height * 0.75,
            "settings take three quarters of the window's height"
        );
        assert!(
            is_visible(window, "new"),
            "the sidebar shows behind settings"
        );
        // Kit's dialog surface, which the panel fills.
        let dialog = bounds(window, "surface").expect("the settings dialog");
        assert_eq!(
            dialog.size.width,
            viewport.width * 0.75,
            "and three quarters of its width"
        );
        let above = dialog.top();
        let below = viewport.height - dialog.bottom();
        assert!(
            (above - below).abs() <= px(1.),
            "settings sit {above:?} from the top and {below:?} from the bottom"
        );
    });

    check_settings_search(&mut ui);
    search_settings(&mut ui, "");
    open_settings_page(&mut ui, "Appearance");

    ui.click("setting-ui-scale");
    ui.settle();
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
    });
    ui.settle();
    ui.cx.update(|cx| {
        assert_eq!(cx.global::<Settings>().ui_scale.percent(), 125);
        assert_eq!(cx.theme().font_size, px(20.), "16 px at 125%");
        // Markdown code blocks read the Base theme, not GPUI Kit's.
        let code = gpui_kit::base::Theme::global(cx)
            .tokens
            .typography
            .mono_md
            .size;
        assert_eq!(code, px(16.25), "13 px at 125%");
    });
    ui.shot("scaled");

    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = Appearance::Light;
        settings.apply(cx);
    });
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("light");

    search_settings(&mut ui, "About");
    ui.wait_until("the About page", |window, _, _| {
        is_visible(window, "about-source")
    });
    ui.shot("about");
    open_settings_page(&mut ui, "General");
    ui.act(|window, cx| window.press("escape", cx));
    // Past the dialog's exit transition.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("settings closed", |window, _, _| {
        !is_visible(window, "settings-view")
    });
}

/// The bottom of the list used to hide several pages. A larger UI scale
/// must leave both ends of the menu reachable without a wheel or swipe.
#[test]
fn settings_navigation_fits_the_default_window() {
    let mut ui = Harness::start("settings-fit", Script::default());
    open_settings(&mut ui);
    for scale in [100, 150] {
        scale_window(&mut ui, scale, (1200., 800.));
        ui.act(|window, _| {
            let dialog = window.find("settings-view").bounds();
            for name in ["General", "Advanced"] {
                let row = window
                    .find_all_by_label(name)
                    .into_iter()
                    .find(|row| {
                        row.path().contains(&ElementId::from("sidebar-item")) && row.visible()
                    })
                    .expect("visible page")
                    .bounds();
                assert!(
                    row.top() >= dialog.top()
                        && row.bottom() <= dialog.bottom()
                        && row.left() >= dialog.left()
                        && row.right() <= dialog.right(),
                    "{name} at {scale}%: {row:?} in {dialog:?}"
                );
            }
        });
        ui.shot(&scale.to_string());
    }
}

/// Old names and raw keys still lead to their settings after the split.
#[test]
fn settings_search_finds_old_names_and_schema_keys() {
    let mut ui = Harness::start("settings-page-search", Script::default());
    open_settings(&mut ui);
    for (query, page, id) in [
        ("Notifications", "General", "needs_you"),
        ("About", "General", "about-source"),
        ("Experimental", "Experimental", "experimental-devin"),
        ("Panels", "General", "panels-add"),
        ("MCP & hooks", "Hooks", "hooks-file-user"),
        (
            "behavior.agent_concurrency",
            "Behavior",
            "setting-behavior.agent_concurrency-no-cap",
        ),
        ("Rho", "Advanced", "setting-general.auto_compact"),
    ] {
        search_settings(&mut ui, query);
        open_settings_page(&mut ui, page);
        ui.wait_until(query, |window, _, _| is_visible(window, id));
    }
}

fn search_settings(ui: &mut Harness, words: &str) {
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        if !words.is_empty() {
            window.input(words, cx);
        }
    });
    ui.settle();
}

fn check_settings_search(ui: &mut Harness) {
    ui.act(|window, cx| window.input("shell timeout", cx));
    ui.wait_until("dynamic Rho setting with its target", |window, _, _| {
        window.try_find_by_label("Shell timeout").is_some()
    });
    assert_eq!(ui.label("settings-scope").as_deref(), Some("local"));
    ui.shot("filtered");
    search_settings(ui, "motion");
    ui.wait_until("only scrolling matches", |window, _, _| {
        is_visible(window, "scroll-off") && !is_visible(window, "setting-ui-font")
    });
    ui.click("scroll-off");
    ui.cx.update(|cx| {
        assert_eq!(
            cx.global::<Settings>().smooth_scroll,
            crate::settings::SmoothScroll::Off
        );
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("Escape cleared the search", |window, _, _| {
        is_visible(window, "needs_you")
    });
    ui.act(|window, cx| window.input("not-a-setting", cx));
    ui.wait_until(
        "no stale settings for an unmatched search",
        |window, _, _| !is_visible(window, "scroll-off") && is_visible(window, "settings-view"),
    );
    ui.shot("no-match");
    ui.act(|window, cx| window.press("escape", cx));
    search_settings(ui, "Notifications");
    open_settings_page(ui, "General");
    ui.shot("notifications");
    click_label(ui, "Desktop notifications: Needs you only");
    ui.cx.update(|cx| {
        assert_eq!(
            cx.global::<Settings>().notifications,
            crate::settings::Notifications::NeedsYou
        );
    });
    ui.click("reset");
    ui.cx.update(|cx| {
        assert_eq!(
            cx.global::<Settings>().notifications,
            crate::settings::Notifications::default()
        );
    });
}

/// Waits for the dialog whose button is labelled `ok`, then saves a
/// screenshot named `name` once it has faded in.
fn shot_dialog(ui: &mut Harness, ok: &str, name: &str) {
    ui.wait_until(&format!("a dialog with {ok:?}"), |window, _, _| {
        window.try_find_by_label(ok).is_some()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot(name);
}

/// Opens Settings from the gear, past the dialog's entrance.
fn open_settings(ui: &mut Harness) {
    ui.wait_until("the sidebar", |window, _, _| {
        is_visible(window, "open-settings")
    });
    ui.click("open-settings");
    ui.wait_until("the settings dialog", |window, _, _| {
        is_visible(window, "scroll-off")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// Shows Settings page `page`, once it is listed: clicks its row in the
/// page list, which Kit names after the page, once the list has scrolled
/// it into the dialog, as a large UI scale pushes the last pages past its
/// end.
fn open_settings_page(ui: &mut Harness, page: &str) {
    let row = |window: &Window| {
        window
            .find_all_by_label(page)
            .into_iter()
            .find(|element| {
                element.visible() && element.path().contains(&ElementId::from("sidebar-item"))
            })
            .map(|row| row.bounds().center())
    };
    ui.wait_until(&format!("the {page} page listed"), |window, _, _| {
        row(window).is_some()
    });
    let place = |ui: &mut Harness| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let shown = window.find("settings-view").bounds();
                (row(window).expect("the page is listed"), shown)
            })
            .expect("window is open")
    };
    // A row is clickable once its middle is inside the dialog, with 8 px
    // to spare. 10 scrolls of 200 px are 2000 px, about 60 rows at 125%,
    // over four times the page list's 14 rows.
    let inside =
        |row: gpui_kit::Point<Pixels>, shown: Bounds<Pixels>| row.y < shown.bottom() - px(8.);
    for _ in 0..10 {
        let (row, shown) = place(ui);
        if inside(row, shown) {
            break;
        }
        ui.act(|window, cx| {
            let event = gpui_kit::ScrollEvent {
                position: row - gpui_kit::point(px(0.), row.y - shown.bottom() + px(40.)),
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                ..Default::default()
            };
            window.dispatch_event(gpui_kit::InputEvent::to_platform_input(event), cx);
        });
        ui.cx.advance_clock(Duration::from_secs(1));
    }
    let (center, shown) = place(ui);
    assert!(
        inside(center, shown),
        "{page}'s row at {center:?} is still outside Settings at {shown:?} after 10 scrolls"
    );
    ui.act(|window, cx| {
        window.pointer_down(center, MouseButton::Left, cx);
        window.pointer_up(center, MouseButton::Left, cx);
    });
}

/// Shows Settings → Rho and, once the machine's settings are there to find,
/// types `words` in the search.
fn search_rho_settings(ui: &mut Harness, words: &str) {
    open_settings_page(ui, "Advanced");
    ui.wait_until("Rho's settings", |window, _, _| {
        is_visible(window, "setting-general.auto_compact")
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input(words, cx));
}

/// How long the active session's turn `turn` took, as its line shows;
/// `None` while it runs.
fn turn_took(ui: &mut Harness, turn: usize) -> Option<Duration> {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let view = view.read(cx);
        view.transcript().took(turn, view.session().entries())
    })
}

/// A finished turn folds its working behind a line that sums it up, which
/// opens into a line per step, each of which opens into what rho's card for it
/// shows: a search's matches, a command's output, an edit's diff. What the
/// model read and no person needs, such as a read file or an edit's receipt,
/// stays hidden.
#[test]
fn finished_work_folds_and_opens_in_levels() {
    use gpui_kit::{point, ScrollDelta};

    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("work", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    // Entries: reply, question, thought, read, search, command, edit, answer.
    ui.wait_until("the turn folded behind one line", |window, _, _| {
        is_visible(window, "worked-0") && !is_visible(window, "work-2")
    });
    assert!(turn_took(&mut ui, 0).is_some(), "it has its time");
    ui.shot("worked");

    ui.toggle_turn("worked-0");
    ui.wait_until("a line per step", |window, _, _| {
        ["step-2", "step-3", "step-4", "step-5", "step-6"]
            .into_iter()
            .all(|step| is_visible(window, step))
            && !is_visible(window, "details-3")
    });
    ui.shot("steps");

    ui.act(|window, cx| window.within("step-5").click("step-line", cx));
    ui.wait_until("the command's details", |window, _, _| {
        is_visible(window, "details-5")
    });
    // Scroll over the command's own line: the edit below is now out of view.
    ui.act(|window, cx| {
        // Pixels, as a touchpad scrolls: a wheel's lines glide over frames.
        let up = ScrollDelta::Pixels(point(px(0.), px(400.)));
        window.within("step-5").scroll("step-line", up, cx);
    });
    ui.wait_until("the command and its output", |window, _, _| {
        is_visible(window, "command-5") && is_visible(window, "output-5")
    });
    ui.shot("command");
    ui.act(|window, cx| window.within("step-5").click("step-line", cx));

    ui.act(|window, cx| window.within("step-4").click("step-line", cx));
    ui.wait_until("the search's matches", |window, _, _| {
        is_visible(window, "details-4")
    });
    ui.act(|window, _| {
        assert!(
            window.try_find("command-4").is_none(),
            "a search's label is all on its line"
        );
    });
    ui.shot("search");

    // The output scrolls inside its box, and the transcript stays put.
    ui.act(|window, cx| {
        let up = ScrollDelta::Pixels(point(px(0.), px(400.)));
        window.within("step-5").scroll("step-line", up, cx);
    });
    // On macOS the transcript keeps a swipe's momentum for a moment, so the
    // next scroll is one of its own only after that.
    ui.settle();
    let top = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            app.read(cx)
                .active_session()
                .expect("a session is open")
                .read(cx)
                .scroll_top(cx)
        })
    };
    let text_y = |ui: &mut Harness| {
        let text = ui.cx.update_window(ui.window, |_, window, _| {
            window.find("output-text-4").bounds().top()
        });
        text.expect("window is open")
    };
    let (transcript, text) = (top(&mut ui), text_y(&mut ui));
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-100.)));
        window.scroll("output-4", down, cx);
    });
    assert_eq!(text_y(&mut ui), text - px(100.), "the output scrolled");
    assert_eq!(top(&mut ui), transcript, "the transcript did not");
    ui.act(|window, cx| window.within("step-4").click("step-line", cx));
    ui.act(|window, cx| window.within("step-6").click("step-line", cx));
    // It opens under the fold, as the transcript was scrolled up.
    ui.act(|window, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-2000.)));
        window.within("step-6").scroll("step-line", down, cx);
    });
    ui.wait_until("the edit's diff", |window, _, _| {
        is_visible(window, "details-6")
    });
    ui.shot("diff");
}

/// A result delivered after the reply, while the daemon's turn still runs,
/// opens a turn of its own, as it will when the conversation replays: the
/// turn it ends gets its time then, and the new one runs on.
#[test]
fn a_result_after_the_reply_ends_the_turn_it_joined() {
    let mut ui = Harness::start("late-result", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    let id = SessionId::from("new-1");
    let says = |session: &Session, text: &str| matches!(session.entries().last(), Some(Entry::Agent(reply)) if reply.text() == text);
    ui.send("background");
    ui.wait_for_session("the process to run", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.send("subagent");
    ui.wait_for_session("the subagent to run", |session| {
        session.state() == &RunState::Idle && session.background().len() == 2
    });
    // The daemon's turn about the exit answers and runs on.
    ui.fake().finish_background(&id, 0);
    ui.wait_for_session("the daemon's turn's reply", |session| {
        session.state() == &RunState::Running && says(session, "`sleep 30` exited with 0.")
    });
    assert_eq!(turn_took(&mut ui, 2), None, "the daemon's turn runs");

    ui.fake().finish_subagent(&id);
    ui.wait_for_session("the reply to the subagent's result", |session| {
        says(session, "The subagent found the parser.")
    });
    let session = ui.session();
    let wakes = session
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Wake(_)))
        .count();
    assert_eq!(wakes, 2, "the result opens a turn of its own");
    assert_eq!(session.state(), &RunState::Running);
    assert!(
        turn_took(&mut ui, 2).is_some(),
        "the turn it ended is timed"
    );
    assert_eq!(turn_took(&mut ui, 3), None, "the new turn runs");
    ui.shot("split");
}

/// Each turn rho began itself, as a lead's are, opens with its news and
/// folds only its own working, so every reply shows: live, and once the
/// conversation replays after a daemon restart, which marks no turn starts.
#[test]
fn every_wake_turn_keeps_its_reply_after_a_replay() {
    let mut ui = Harness::start("wake-replies", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    // A prompt: a read and a reply.
    ui.send("pictures");
    ui.wait_for_session("the prompt's reply", |session| {
        session.state() == &RunState::Idle && replies(session) == 1
    });
    let id = SessionId::from("new-1");
    // Two turns of the daemon's own: a card, a read and a reply each.
    for (reply, n) in [("First result in.", 2), ("Second result in.", 3)] {
        ui.fake().deliver(&id, reply);
        ui.wait_for_session("the daemon's reply", |session| {
            session.state() == &RunState::Idle && replies(session) == n
        });
    }
    // Entries: prompt, read, reply; card, wake, read, reply; card, wake,
    // read, reply. Each turn's reply shows under its folded working, a
    // read's step row: the prompt's at the top, the daemon's two at the
    // bottom. The clock jumps past the folds' springs.
    let shows_three_turns = |ui: &mut Harness, when: &str| {
        let session = ui.session();
        let wakes: Vec<usize> = session
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(ix, entry)| matches!(entry, Entry::Wake(_)).then_some(ix))
            .collect();
        assert_eq!(wakes, [4, 8], "{when}: each daemon turn opens with a wake");
        let shows_turn =
            |window: &Window, (worked, work, reply): (&'static str, &'static str, &'static str)| {
                assert!(
                    is_visible(window, worked),
                    "{when}: {worked} heads its turn"
                );
                assert!(!is_visible(window, work), "{when}: {work} is folded");
                assert!(is_visible(window, reply), "{when}: {reply} shows");
            };
        let app = ui.app.clone();
        let scroller = ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).transcript().scroller().clone()
        });
        ui.cx
            .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
        ui.frame();
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
        ui.act(|window, _| shows_turn(window, ("worked-0", "step-1", "reply-2")));
        ui.cx.update(|cx| {
            scroller.update(
                cx,
                gpui_kit::component::message_scroller::MessageScrollerState::scroll_to_end,
            );
        });
        ui.frame();
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
        ui.act(|window, _| {
            shows_turn(window, ("worked-1", "step-5", "reply-6"));
            shows_turn(window, ("worked-2", "step-9", "reply-10"));
            for news in ["news-3", "news-7"] {
                assert!(
                    is_visible(window, news),
                    "{when}: {news} says why Rho went on"
                );
            }
        });
        session.entries().to_vec()
    };
    let live = shows_three_turns(&mut ui, "live");
    ui.shot("live");

    ui.fake().restart();
    ui.wait_for_daemon("new-1 attached after the restart", |fake| {
        fake.attaches("new-1") == 2
    });
    ui.wait_for_session("the replay", |session| !session.is_replaying());
    let replayed = shows_three_turns(&mut ui, "replayed");
    ui.shot("replayed");
    assert_eq!(replayed, live, "the replay shows what live did");
}

/// How many replies `session` shows.
fn replies(session: &Session) -> usize {
    session
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Agent(_)))
        .count()
}

/// Rho compacts a full context before it delivers the result's card, so that
/// comes under the compaction, and still says why Rho went on: it stays as
/// the turn's work folds.
#[test]
fn news_after_a_compaction_says_why_rho_went_on() {
    let mut ui = Harness::start("news-compacted", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("pictures");
    let idle_after =
        |session: &Session, n: usize| session.state() == &RunState::Idle && replies(session) == n;
    ui.wait_for_session("the prompt's reply", |session| idle_after(session, 1));
    let id = SessionId::from("new-1");
    ui.fake().deliver_after_compacting(&id, "Result in.");
    ui.wait_for_session("the daemon's reply", |session| idle_after(session, 2));
    let session = ui.session();
    let news = session.entries().iter();
    let news = news
        .clone()
        .position(|entry| matches!(entry, Entry::Notice(_)));
    let news = news.expect("the result's card");
    assert!(
        matches!(session.entries()[news - 1], Entry::Compaction(_)),
        "the compaction comes before the card: {:?}",
        session.entries()
    );
    ui.settle();
    let news = format!("news-{news}");
    ui.act(|window, _| assert!(is_visible(window, SharedString::from(news))));
    ui.shot("line");
}

/// What a tool call printed, and its line, can be selected and copied, and
/// a drag across a step's line selects it rather than opening the step,
/// while a click that barely moves still opens it.
#[test]
fn a_tool_call_can_be_selected_and_copied() {
    use gpui_kit::{point, ScrollDelta};

    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("tool-select", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the turn folded", |window, _, _| {
        is_visible(window, "worked-0")
    });
    ui.toggle_turn("worked-0");
    ui.wait_until("a line per step", |window, _, _| {
        is_visible(window, "step-5")
    });
    ui.act(|window, cx| window.within("step-5").click("step-line", cx));
    ui.wait_until("the command's details", |window, _, _| {
        is_visible(window, "details-5")
    });
    ui.act(|window, cx| {
        let up = ScrollDelta::Pixels(point(px(0.), px(400.)));
        window.within("step-5").scroll("step-line", up, cx);
    });
    ui.wait_until("its output", |window, _, _| {
        is_visible(window, "output-text-5")
    });

    // Across the output's first line.
    let output = ui.bounds_of("output-text-5");
    let first = Bounds::new(output.origin, size(output.size.width, px(8.)));
    let copied = ui.select_and_copy(first);
    ui.shot("output");
    assert_eq!(copied.as_deref(), Some("src/0.rs:0: match"));
    ui.wait_until("its offer", |window, _, _| {
        is_visible(window, "composer-offer")
    });

    // Across the search's line, which would open it on a click.
    let mut line = Bounds::default();
    ui.act(|window, _| line = window.within("step-4").find("step-line").bounds());
    let copied = ui.select_and_copy(line).unwrap_or_default();
    ui.shot("line");
    assert!(
        copied.contains("grep(pattern, src/0.rs)"),
        "copied {copied:?}"
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, "details-4"), "the drag left it shut");
    });

    // A click that moves a pixel on the way, as a trackpad's can, opens it,
    // though the pixel crosses into the next letter here, selecting it.
    let at = point(line.left() + px(40.), line.center().y);
    let to = at + point(px(1.), px(0.));
    ui.act(|window, cx| {
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    ui.wait_until("the search's matches", |window, _, _| {
        is_visible(window, "details-4")
    });
}

/// A step shows what rho's terminal UI shows for it, once: an edit's line
/// names the file and what changed, and it opens into the diff alone, not
/// the receipt the model read; a read's line says how much it read, and the
/// file it read was for the model.
#[test]
fn a_step_shows_its_card_not_what_the_model_read() {
    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("cards", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the turn folded", |window, _, _| {
        is_visible(window, "worked-0")
    });
    ui.toggle_turn("worked-0");
    ui.wait_until("a line per step", |window, _, _| {
        is_visible(window, "step-6")
    });

    let session = ui.session();
    let tool = |ix: usize| match session.entries().get(ix) {
        Some(Entry::Tool(tool)) => tool,
        other => panic!("entry {ix} is a tool call, not {other:?}"),
    };
    assert_eq!(tool(3).label(), "read_file(src/0.rs)");
    let edit = tool(6);
    assert_eq!(edit.label(), "str_replace(src/0.rs)");
    let changed = rho_ui_core::ToolFact::Changed {
        added: 2,
        removed: 1,
    };
    assert_eq!(
        edit.card().map(rho_ui_core::ToolCard::facts),
        Some(&[changed][..]),
        "its line says what changed"
    );

    ui.act(|window, cx| window.within("step-3").click("step-line", cx));
    ui.act(|window, cx| window.within("step-6").click("step-line", cx));
    ui.wait_until("the edit's diff", |window, _, _| {
        is_visible(window, "details-6")
    });
    ui.act(|window, _| {
        assert!(
            window.try_find("details-3").is_none(),
            "a read has nothing to open"
        );
        assert!(
            window.try_find("output-6").is_none(),
            "an edit shows its diff alone, not the receipt the model read"
        );
    });
    ui.shot("edit");

    // A script shows as its card's code, not what it printed for the model.
    assert!(matches!(
        tool(7).card().map(rho_ui_core::ToolCard::body),
        Some(rho_ui_core::ToolBody::Code { language, .. }) if language == "python"
    ));
    ui.act(|window, cx| window.within("step-6").click("step-line", cx));
    ui.act(|window, cx| window.within("step-7").click("step-line", cx));
    ui.wait_until("the script", |window, _, _| is_visible(window, "output-7"));
    ui.shot("script");
}

/// A sent prompt starts a new turn even before the daemon echoes it, so the
/// last finished turn stays folded, and a refused prompt starts none.
#[test]
fn a_new_prompt_leaves_finished_turns_folded() {
    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("pending", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the replayed turn, folded", |window, _, _| {
        is_visible(window, "worked-0")
    });

    // Until the daemon takes the prompt, the old turn stays folded.
    ui.fake().hold(Answers::Prompts);
    ui.act(|window, cx| {
        window.input("next", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the prompt waiting", |fake| {
        fake.waiting(Answers::Prompts) == 1
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "worked-0"), "the old turn stays folded");
        assert!(!is_visible(window, "work-2"), "its rows stay hidden");
    });
    ui.fake().release(Answers::Prompts);
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the new turn to finish", |session| {
        session.state() == &RunState::Idle
    });
    assert!(
        turn_took(&mut ui, 0).is_some(),
        "the replayed turn has its time"
    );
    assert!(turn_took(&mut ui, 1).is_some(), "so does the new turn");

    // A refused prompt starts no turn.
    ui.send("fail");
    ui.wait_for_session("the refusal", |session| {
        matches!(session.state(), RunState::Failed(_))
    });

    ui.settle();
    // Each turn has its own line: opening the second opens only it.
    ui.toggle_turn("worked-1");
    ui.wait_until("the slow turn's tool call", |window, _, _| {
        is_visible(window, "step-10")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "work-2"), "the old turn stays folded");
    });
    ui.shot("second-open");
}

/// A turn another client starts in a session open here is a turn of its
/// own: the turn before it stays folded and keeps its time. Its approval
/// shows here too, without taking the keyboard from a message being typed,
/// whose Enter would otherwise approve.
#[test]
fn a_turn_started_elsewhere_is_its_own_turn_and_leaves_typing_alone() {
    let script = Script {
        replay_turns: 1,
        ..Script::default()
    };
    let mut ui = Harness::start("elsewhere", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_until("the replayed turn, folded", |window, _, _| {
        is_visible(window, "worked-0")
    });
    let took = turn_took(&mut ui, 0).expect("the replayed turn has its time");

    ui.act(|window, cx| window.input("half a thought", cx));
    ui.send_from_elsewhere("old", "list files", Send::Prompt);
    ui.wait_until("the other client's approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    let typing = ui
        .cx
        .update_window(ui.window, |_, window, cx| {
            let view = ui.app.read(cx).active_session().expect("a session is open");
            let composer = view.read(cx).composer_focus_handle(cx);
            composer.is_focused(window)
        })
        .expect("window is open");
    assert!(typing, "the keyboard stays in the composer");
    ui.act(|window, _| {
        assert!(!is_visible(window, "work-2"), "the old turn stays folded");
    });
    ui.shot("approval");

    ui.click("approval-allow-once");
    ui.wait_for_session("the other client's turn to finish", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "you chose allow_once")
    });
    assert_eq!(
        turn_took(&mut ui, 0),
        Some(took),
        "the old turn keeps its time"
    );
    assert!(turn_took(&mut ui, 1).is_some(), "the new turn has its own");
    let view = ui.app.clone();
    let typed = ui.cx.update(|cx| {
        let view = view.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_text(cx)
    });
    assert_eq!(typed, "half a thought", "the message being typed is intact");
}

/// Cmd/Ctrl+F finds text in the session's transcript, folded turns
/// included: moving to a match inside one opens the fold and scrolls to
/// it, and Escape closes the bar and clears the marks, leaving the fold
/// open. With no session open, it goes to the sidebar's search.
#[test]
fn find_steps_through_matches_into_folded_work() {
    use crate::transcript::find::{Count, Field};

    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("find", script);
    // With no session open, it finds sessions: the sidebar's search.
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| window.press("secondary-f", cx));
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let search = app.read(cx).sidebar_search(cx);
        assert!(
            search.is_focused(window),
            "the sidebar's search has the keyboard"
        );
    });
    ui.open_old_session();
    ui.wait_until("every turn folded", |window, _, _| {
        is_visible(window, "worked-2") && !is_visible(window, "details-2")
    });
    let entries = ui.session().entries().to_vec();
    // The current match's entry, by its first line or as a thought.
    let kind = |current: Option<(usize, Field)>| {
        let (entry, field) = current?;
        let what = match &entries[entry] {
            Entry::Agent(message) => message.text().lines().next()?.to_owned(),
            Entry::Thought(_) => format!("thought {entry}"),
            _ => String::new(),
        };
        Some((what, field))
    };
    let app = ui.app.clone();
    let state = move |ui: &mut Harness| {
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            let view = view.read(cx);
            let transcript = view.transcript();
            (
                transcript.find_count(),
                transcript.find_current(),
                view.scroll_top(cx).0,
            )
        })
    };

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.wait_until("the find bar", |window, _, _| {
        is_visible(window, "find-bar")
    });
    ui.act(|window, cx| window.input("WALK", cx));
    // In each turn: the thought's "walker" and "walk", the search's
    // `src/n/walk.rs`, the command's `walk(n)`, and the answer's "walks";
    // not the address of the thought's link, which doesn't show. The first
    // match from the top of the view on is current: turn 1's answer, near
    // the end.
    ui.wait_for_label("find-count", "10 of 15");
    let (_, current, bottom) = state(&mut ui);
    assert_eq!(
        kind(current),
        Some(("## Answer 1".to_owned(), Field::Part(0)))
    );
    ui.shot("found");

    // Back to the first match, in turn 0's thought: its working, its run
    // of steps and the thought's details open, and the transcript
    // scrolls up to it.
    for _ in 0..9 {
        ui.act(|window, cx| window.press("shift-enter", cx));
    }
    ui.wait_for_label("find-count", "1 of 15");
    // Turn 0's question is entry 1, and its thought entry 2.
    ui.wait_until("the thought, open", |window, _, _| {
        is_visible(window, "details-2")
    });
    let (_, current, top) = state(&mut ui);
    assert_eq!(kind(current), Some(("thought 2".to_owned(), Field::Body)));
    assert!(top < bottom, "scrolled up from item {bottom} to {top}");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("in-fold");

    // It wraps around to the last match, and back.
    ui.act(|window, cx| window.press("shift-enter", cx));
    ui.wait_for_label("find-count", "15 of 15");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_label("find-count", "1 of 15");

    // A phrase that reads across bold in a thought, "The **tree** walk",
    // is found as it reads. The shortcut selects the query to type over.
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("tree walk", cx));
    ui.wait_for_label("find-count", "1 of 3");
    let (_, current, _) = state(&mut ui);
    assert_eq!(kind(current), Some(("thought 2".to_owned(), Field::Body)));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("across-bold");

    // Escape closes it from outside its field too, rather than stopping
    // the turn as it does with no bar open.
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let composer = view.read(cx).composer_focus_handle(cx);
        window.focus(&composer, cx);
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the bar gone", |window, _, _| {
        !is_visible(window, "find-bar")
    });
    let (count, current, _) = state(&mut ui);
    assert_eq!((count, current), (Count::NoQuery, None), "no matches left");
    ui.act(|window, cx| {
        assert!(is_visible(window, "details-2"), "the fold stays open");
        let view = app.read(cx).active_session().expect("a session is open");
        let composer = view.read(cx).composer_focus_handle(cx);
        assert!(
            composer.is_focused(window),
            "the keyboard is back in the composer"
        );
    });
}

/// A match near the end of a long output, in a folded turn: the turn opens
/// and the transcript scrolls to the match's line, not just to its step,
/// and past the fade above the composer.
#[test]
fn find_scrolls_to_a_match_deep_in_an_output() {
    use crate::transcript::find::Field;

    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("find-deep", script);
    ui.open_old_session();
    ui.wait_until("every turn folded", |window, _, _| {
        is_visible(window, "worked-2")
    });
    // Each turn's command prints 60 lines, `src/n.rs:0: match` on, and
    // line 58 matches. The last is current, at the end of the transcript,
    // where it opened; back to the first, turn 0's, well above it.
    ui.act(|window, cx| {
        window.press("secondary-f", cx);
        window.input("rs:58:", cx);
    });
    ui.wait_for_label("find-count", "3 of 3");
    ui.act(|window, cx| {
        window.press("shift-enter", cx);
        window.press("shift-enter", cx);
    });
    // Frame by frame, as the folds open and the transcript scrolls: Kit
    // asks for the scroll once, on the first frame that draws the line.
    for _ in 0..40 {
        ui.cx.advance_clock(Duration::from_millis(16));
        ui.frame();
    }
    ui.wait_for_label("find-count", "1 of 3");
    let app = ui.app.clone();
    let current = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().find_current()
    });
    let (entry, field) = current.expect("a current match");
    assert_eq!(field, Field::Output(0));
    let session = ui.session();
    assert!(
        matches!(&session.entries()[entry], Entry::Tool(tool) if tool.label().contains("walk(0)")),
        "the current match is turn 0's"
    );
    let output = SharedString::from(format!("output-text-{entry}"));
    // Between the find bar and the composer.
    ui.wait_until("line 58 in view", |window, _, _| {
        let (Some(output), Some(bar)) =
            (window.try_find(output.clone()), window.try_find("find-bar"))
        else {
            return false;
        };
        let output = output.bounds();
        let line = output.top() + output.size.height * (58.5 / 60.);
        let prompt = window.find_by_label("Prompt").bounds();
        // Clear of the fade over the last 3 rem too.
        let fade = window.rem_size() * 3.;
        bar.bounds().bottom() < line && line < prompt.top() - fade
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("found");
}

/// Commands take the keyboard from the prompt and give it back without
/// losing text, whether dismissed or used to move to the sidebar.
#[test]
fn commands_return_to_the_unfinished_prompt() {
    let mut ui = Harness::start(
        "commands",
        Script {
            replay_turns: 3,
            ..Script::default()
        },
    );
    ui.open_old_session();
    ui.type_in("Fix the permissions chexk");
    ui.act(|window, cx| window.press("left", cx));
    ui.act(|window, cx| window.press("shift-left", cx));
    ui.act(|window, cx| window.press("secondary-k", cx));
    ui.wait_until("commands", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, cx| window.input("c", cx));
    assert_eq!(ui.composer_text(), "Fix the permissions check");
    ui.act(|window, cx| window.press("right", cx));
    ui.act(|window, cx| window.press("secondary-k", cx));
    ui.wait_until("commands", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.settle();
    shots(&mut ui, "palette");
    ui.act(|window, cx| window.press("secondary-l", cx));
    ui.act(|window, cx| window.input("filter", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("filter", |window, cx, app| {
        app.sidebar_search(cx).is_focused(window)
    });
    ui.act(|window, cx| window.input("permissions-check-for-production-machines", cx));
    ui.wait_until("search", |window, _, _| {
        is_visible(window, "search-sessions")
    });
    ui.shot("filtered");
    ui.act(|window, cx| window.press("secondary-l", cx));
    ui.act(|window, cx| window.input(" today", cx));
    assert_eq!(ui.composer_text(), "Fix the permissions check today");
    shots(&mut ui, "focused");
    ui.act(|window, cx| window.press("secondary-b", cx));
    ui.settle();
    ui.wait_until("rail", |window, _, _| is_visible(window, "sidebar-rail"));
    ui.click("show-commands");
    ui.wait_until("commands", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.act(|window, cx| window.input("!", cx));
    assert_eq!(ui.composer_text(), "Fix the permissions check today!");
    ui.act(|window, cx| window.press("secondary-p", cx));
    ui.wait_until("filter reopened", |window, cx, app| {
        app.sidebar_search(cx).is_focused(window) && is_visible(window, "search-sessions")
    });
}

/// The sidebar's search, which matches titles, hands its query on to the
/// search of every saved session's conversation, which follows what is
/// typed in it. Opening a hit opens its session with the find bar on the
/// message that matched: turn 0's answer, scrolled up to, not the thought
/// before it that find also matches (search doesn't look in thoughts),
/// nor the match nearest the end, where the session opens.
#[test]
fn search_opens_a_session_on_its_match() {
    let script = Script {
        replay_turns: 3,
        ..Script::default()
    };
    let mut ui = Harness::start("search", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    // No title holds "walk".
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("walk", cx));
    ui.wait_until("the hand-off", |window, _, _| {
        is_visible(window, "search-sessions") && !is_visible(window, "session-local-old")
    });
    ui.shot("hand-off");
    ui.click("search-sessions");
    // Past the wait for typing to settle.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("a hit", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });
    ui.shot("hits");
    // Typed in the palette: no message holds "walkzz", and then "walk"
    // again.
    ui.act(|window, cx| window.input("zz", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("no hit", |window, _, _| {
        !is_visible(window, IndexPath::new(0))
    });
    for _ in 0..2 {
        ui.act(|window, cx| window.press("backspace", cx));
    }
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the hit again", |window, _, _| {
        is_visible(window, IndexPath::new(0))
    });

    ui.act(|window, cx| window.press("enter", cx));
    // Each turn's thought, search, command and answer match "walk" (see
    // `find_steps_through_matches_into_folded_work`): turn 0's answer is
    // the fifth.
    ui.wait_for_label("find-count", "5 of 15");
    let app = ui.app.clone();
    let current = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).transcript().find_current()
    });
    let entries = ui.session().entries().to_vec();
    let entry = current.map(|(entry, _)| &entries[entry]);
    assert!(
        matches!(entry, Some(Entry::Agent(message)) if message.text().starts_with("## Answer 0")),
        "the current match is turn 0's answer, not {entry:?}"
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("opened");
}

/// A saved session's replay goes into the session before any of its rows
/// are built: the transcript doesn't grow row by row as history arrives,
/// which drew every event and made a long session slow to open. It is
/// built once, and opens at its end.
#[test]
fn a_replayed_session_builds_its_transcript_once() {
    let script = Script {
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start("replay-once", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    // Clicked without running tasks, so no event is applied before the
    // scroller is watched.
    ui.cx
        .update_window(ui.window, |_, window, cx| {
            window.click("session-local-old", cx);
        })
        .expect("window is open");
    let app = ui.app.clone();
    let counts: Rc<RefCell<Vec<usize>>> = Rc::default();
    let _watch = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let scroller = view.read(cx).transcript().scroller().clone();
        let counts = Rc::clone(&counts);
        cx.observe(&scroller, move |scroller, cx| {
            counts.borrow_mut().push(scroller.read(cx).item_count());
        })
    });
    ui.wait_for_session("the replayed history", |session| {
        !session.is_replaying() && session.entries().len() > 20
    });
    let (built, last) = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        let view = view.read(cx);
        let built = view.transcript().scroller().read(cx).item_count();
        (built, view.session().entries().len() - 1)
    });
    let counts = counts.borrow().clone();
    assert!(
        !counts.is_empty() && counts.iter().all(|&count| count == built),
        "the list went from empty to all {built} items at once: {counts:?}"
    );
    let reply = SharedString::from(format!("reply-{last}"));
    ui.wait_until("the last reply", |window, _, _| {
        is_visible(window, reply.clone())
    });
}

/// A long reply scrolled away and back draws whole on the first frame it
/// shows again, so the transcript above it doesn't jump.
#[test]
fn a_long_reply_scrolled_back_keeps_its_height() {
    let script = Script {
        replay_turns: 20,
        long_replies: LongReplies::Last,
        ..Script::default()
    };
    let mut ui = Harness::start("long-reply", script);
    ui.open_old_session();
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    let last = ui.session().entries().len() - 1;
    let last = ui.entry_id("reply", last);
    let height = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window
                    .try_find(last.clone())
                    .filter(gpui_kit::test::ElementSnapshot::visible)
                    .map(|element| f32::from(element.bounds().size.height))
            })
            .expect("window is open")
    };
    ui.frame();
    let whole = height(&mut ui).expect("the long reply shows at the end");
    assert!(whole > 1000., "the reply is drawn whole: {whole}px");

    let scroller = ui
        .cx
        .update(|cx| view.read(cx).transcript().scroller().clone());
    // Counted before the scroll, as the page it asks for may come within
    // its frame.
    let opened = ui.cx.update(|cx| view.read(cx).session().entries().len());
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    ui.frame();
    // The session opened at its newest turns, so at the top a page of older
    // history comes in, on CI sometimes only later. Wait for it.
    ui.wait_for_session("a page of older history", |session| {
        session.entries().len() > opened
    });
    assert_eq!(height(&mut ui), None, "the reply is out of the drawn range");

    // One frame, with no time for a parse in the background.
    ui.cx.update(|cx| {
        scroller.update(
            cx,
            gpui_kit::component::message_scroller::MessageScrollerState::scroll_to_end,
        );
    });
    ui.cx
        .update_window(ui.window, |_, window, cx| window.render_frame(cx))
        .expect("window is open");
    assert_eq!(height(&mut ui), Some(whole), "the reply comes back whole");
}

/// A long reply draws in parts, each one of the scroller's items, which it
/// takes as it streams in. The turn after it shows under it all the same.
#[test]
fn a_long_reply_streams_in_as_parts() {
    let mut ui = Harness::start("parts", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("report");
    ui.wait_for_session("the report", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let entries = ui.session().entries().len();
    assert!(
        matches!(ui.session().entries().last(), Some(Entry::Agent(reply)) if reply.text() == report()),
        "the whole report arrived"
    );
    let items = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            let scroller = view.read(cx).transcript().scroller().clone();
            scroller.read(cx).item_count()
        })
    };
    // The prompt is one item, and each of the report's parts another:
    // streamed in, it parts where it does whole.
    let parts = items(&mut ui) - 1;
    assert!(parts > 2, "the report is in parts: {parts}");
    assert_eq!(parts, crate::parts::split(&report()).len());
    let end = SharedString::from(format!("reply-{}-{}", entries - 1, parts - 1));
    ui.wait_until("the report's last part", |window, _, _| {
        is_visible(window, end.clone())
    });
    ui.shot("report");

    // A selection runs from one part into the next, as through one text:
    // from the last line of the part before the last, to the end of the
    // last part's first line.
    let before = SharedString::from(format!("reply-{}-{}", entries - 1, parts - 2));
    ui.act(|window, cx| {
        let from = window.find(before.clone()).bounds();
        let to = window.find(end.clone()).bounds();
        window.drag(
            gpui_kit::point(from.left() + px(1.), to.top() - px(20.)),
            gpui_kit::point(to.right() - px(1.), to.top() + px(10.)),
            cx,
        );
        window.press("secondary-c", cx);
    });
    ui.shot("selected");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the selection was copied");
    assert!(
        copied.contains("reach.\n\n") && copied.ends_with("first of 5"),
        "the end of one part and the start of the next: {copied:?}"
    );

    ui.send("figures");
    ui.wait_for_session("the next reply", |session| {
        session.state() == &RunState::Idle && session.entries().len() == entries + 2
    });
    assert_eq!(items(&mut ui), 1 + parts + 2, "a prompt and a short reply");
    let prompt = SharedString::from(format!("user-{entries}"));
    let reply = SharedString::from(format!("reply-{}", entries + 1));
    // The fake can finish the whole reply while the prompt is still at the composer.
    ui.settle();
    ui.wait_until("the next turn under the report", |window, _, _| {
        let top = |id: &SharedString| {
            window
                .try_find(id.clone())
                .filter(gpui_kit::test::ElementSnapshot::visible)
                .map(|element| element.bounds().top())
        };
        top(&prompt)
            .zip(top(&reply))
            .is_some_and(|(prompt, reply)| prompt < reply)
    });
}

/// Typing hides the reply's actions. Scrolling under a still pointer
/// should show the prompt's actions without moving focus out of the composer.
#[test]
fn a_wheel_brings_a_new_message_under_a_still_pointer() {
    use gpui_kit::{point, InputEvent as _, ScrollDelta, ScrollEvent};

    let mut ui = Harness::start(
        "wheel-hover",
        Script {
            replay_turns: 20,
            ..Script::default()
        },
    );
    ui.open_whole_old_session();
    let session = ui.session();
    let entries = session.entries();
    let last = entries.len() - 1;
    let prompt = entries
        .iter()
        .rposition(|entry| matches!(entry, Entry::User(_)))
        .expect("a prompt");
    let reply = ui.entry_id("reply", last);
    let user = ui.entry_id("user", prompt);
    let target = ui.bounds_of(user.clone()).center();
    let position = point(target.x, ui.bounds_of(reply.clone()).center().y);
    let distance = position.y - target.y;
    ui.act(|window, cx| window.pointer_move(position, None, cx));
    ui.act(|window, cx| {
        assert!(is_visible(window, format!("{reply}-more")));
        window.press("a", cx);
    });
    ui.act(|window, cx| {
        assert!(!is_visible(window, format!("{reply}-more")));
        window.dispatch_event(
            ScrollEvent {
                position,
                delta: ScrollDelta::Lines(point(0., distance / window.line_height())),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    });
    ui.poll(
        WAIT,
        "the prompt's controls without another mouse move",
        |ui| {
            ui.cx
                .update_window(ui.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                    window.find(user.clone()).bounds().contains(&position)
                        && is_visible(window, format!("{user}-more"))
                        && !is_visible(window, format!("{reply}-more"))
                })
                .expect("window open")
        },
        Harness::labels_seen,
    );
    ui.act(|window, cx| window.input("b", cx));
    assert_eq!(ui.composer_text(), "ab");
}

/// A wheel notch glides instead of jumping; `kinetic` owns how it eases.
#[test]
fn a_wheel_notch_glides() {
    use gpui_kit::{point, InputEvent as _, MouseMoveEvent, ScrollDelta, ScrollEvent};

    let script = Script {
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start("glide", script);
    ui.open_whole_old_session();
    let top = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            app.read(cx)
                .active_session()
                .expect("a session is open")
                .read(cx)
                .scroll_top(cx)
        })
    };
    let position = point(px(700.), px(400.));
    // Turns the wheel by `lines` over the transcript.
    let wheel = |ui: &mut Harness, lines: f32| {
        ui.act(|window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., lines)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        });
    };
    let before = top(&mut ui);
    wheel(&mut ui, 3.);
    assert_eq!(top(&mut ui), before, "the notch doesn't jump");

    // The glide runs on animation frames, which `wait_until` doesn't draw.
    ui.poll(
        WAIT,
        "the glide to scroll",
        |ui| {
            if top(ui) != before {
                return true;
            }
            ui.cx
                .update_window(ui.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                })
                .expect("window is open");
            false
        },
        |_| format!("the transcript stayed scrolled to {before:?}"),
    );

    // A high-resolution wheel's eighth of a notch glides too, rather than
    // passing through as a touchpad would.
    let before = top(&mut ui);
    wheel(&mut ui, 0.375);
    assert_eq!(
        top(&mut ui),
        before,
        "a fine wheel step doesn't jump either"
    );

    // A desktop that asks for reduced motion, as Windows does with its
    // animations off, stops the glide only while the setting follows it.
    for (reduce_motion, smooth_scroll, glides) in [
        (true, SmoothScroll::System, false),
        (true, SmoothScroll::On, true),
        (false, SmoothScroll::Off, false),
    ] {
        ui.cx.update(|cx| {
            cx.set_reduce_motion(reduce_motion);
            let mut settings = cx.global::<Settings>().clone();
            settings.smooth_scroll = smooth_scroll;
            settings.apply(cx);
        });
        // A click, here on the sidebar's empty part, stops the glide under
        // way.
        ui.act(|window, cx| {
            let empty = point(px(120.), px(500.));
            window.pointer_down(empty, MouseButton::Left, cx);
            window.pointer_up(empty, MouseButton::Left, cx);
        });
        let before = top(&mut ui);
        wheel(&mut ui, 3.);
        assert_eq!(
            top(&mut ui) == before,
            glides,
            "{smooth_scroll:?}, with reduced motion {reduce_motion}"
        );
    }
}

/// Writes a `rho` at `path` like [`write_fake_rho`]'s, with 3.2.0 out
/// until an update ran, whose `update` creates `updating` beside it, then
/// waits for the file `go` there before it creates `updated` and ends: a
/// test acts meanwhile, as a daemon does while `rho update` waits for it.
fn write_gated_rho(path: &Path) {
    let script = r#"#!/bin/sh
dir=$(dirname "$0")
case $1 in
  --version) echo "rho 3.1.0" ;;
  update)
    if [ "$2" = --check ]; then
      if [ -e "$dir/updated" ]; then a=false; else a=true; fi
      printf '{"current":"3.1.0","latest":"3.2.0","update_available":%s,"method":"script","command":"rho update","needs_terminal":false}\n' "$a"
    else
      touch "$dir/updating"
      while [ ! -e "$dir/go" ]; do sleep 0.01; done
      touch "$dir/updated"
    fi ;;
esac
"#;
    write_program(path, script);
}

/// Update, clicked with nothing open on a daemon from before rho 3.11,
/// which can't update rho, runs `rho update`, which has the daemon restart
/// into the new rho while it still runs, as rho does once nothing would be
/// cut short: rho-ui expected that, and connects again by itself. Once
/// the daemon finds a newer program waiting on work, Restart now restarts
/// it, and rho-ui follows its open sessions again, the one on screen and
/// the one with work under way, so the daemon carries on its turn.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn an_update_restarts_the_daemon_and_rho_ui_connects_again() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = dir.path().join("rho");
    write_gated_rho(&rho);
    let script = Script {
        tui_job: TuiJob::Running,
        host: HostMethods::Missing,
        ..Script::default()
    };
    let daemon = FakeDaemon::start(script);
    keep(&daemon, &["s1", "old"]);
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("update", daemon.target(), Some(daemon), machines);
    ui.wait_until("the update offer", |window, cx, app| {
        is_visible(window, "updates-entry")
            && entry(app, cx) == Some(UpdatesEntry::Available { count: 1 })
    });
    ui.shot("offered");
    open_updates(&mut ui);
    ui.shot("choosing");

    ui.click("updates-update");
    wait_for_file(&mut ui, &dir.path().join("updating"), "rho update to start");
    let hellos = ui.fake().hellos();
    ui.fake().restart();
    ui.wait_for_daemon("rho-ui back", |daemon| daemon.hellos() == hellos + 1);
    ui.wait_until("connected while rho updates", |window, cx, app| {
        matches!(
            app.machine_status(&MachineId::local(), cx),
            Some(MachineStatus::Ready { .. })
        ) && !is_visible(window, "retry-local")
    });
    assert!(
        !dir.path().join("updated").exists(),
        "rho update still runs: rho-ui didn't wait for its end"
    );
    ui.shot("installing");
    ui.click("updates-hide");
    close_dialogs(&mut ui);
    ui.wait_until("the footer keeps track", |window, cx, app| {
        is_visible(window, "updates-entry")
            && matches!(entry(app, cx), Some(UpdatesEntry::Updating { .. }))
    });
    ui.shot("updating");
    std::fs::write(dir.path().join("go"), "").expect("the gate");
    ui.wait_until("the update installed and checked again", |_, cx, app| {
        app.rho_offer(&MachineId::local(), cx).is_none()
            && entry(app, cx) == Some(UpdatesEntry::UpToDate)
    });
    assert!(dir.path().join("updated").exists(), "rho update ran");
    ui.shot("up-to-date");
    // The restart already happened: a stop now is no restart to wait for,
    // and rho-ui doesn't start the daemon again.
    stop_from_elsewhere(&mut ui);
    ui.wait_until("the stop", |_, cx, app| {
        app.machine_status(&MachineId::local(), cx) == Some(MachineStatus::Stopped)
    });
    ui.click("start-daemon-local");
    // The list keeps its rows meanwhile: a click before the connection is
    // back finds no daemon to attach through.
    connected(&mut ui, &MachineId::local());

    ui.wait_until("the job started elsewhere", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_daemon("tui-1 attached", |daemon| daemon.attaches(TUI_SESSION) == 1);
    ui.click("session-local-s1");
    ui.wait_for_daemon("s1 attached", |daemon| daemon.attaches("s1") == 1);
    ui.fake().replace_program("3.2.0", 2);
    // Its status is asked now and then, on the app's clock.
    advance_until(&mut ui, UPGRADE_STEP, "the restart offer", |ui| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            matches!(
                app.read(cx).updates().read(cx).entry(cx),
                Some(UpdatesEntry::Waiting { tasks: 2, .. })
            )
        })
    });
    ui.shot("waiting");

    open_updates(&mut ui);
    ui.click("update-restart-now-local");
    ui.wait_until("Restart now asks in its row", |window, _, _| {
        is_visible(window, "update-restart-confirm-local")
    });
    ui.shot("restart-now");
    ui.click("update-restart-confirm-local");
    ui.wait_for_daemon("the restart", |daemon| daemon.restarts() == 2);
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.wait_until("the restarted daemon waits on nothing", |_, cx, app| {
        app.rho_offer(&MachineId::local(), cx).is_none()
    });
    close_dialogs(&mut ui);
    ui.wait_for_daemon("the sessions followed again", |daemon| {
        daemon.attaches("s1") == 2 && daemon.attaches(TUI_SESSION) == 2
    });
    assert_eq!(ui.session().id().as_str(), "s1", "s1 is back on screen");
    ui.shot("restarted");
}

/// A daemon rho-ui expected to restart, as its upgrade waited, is tried
/// again quietly until it answers, for as long as rho itself waits; one
/// that doesn't by the deadline is said not to have come back.
#[test]
fn a_daemon_that_doesnt_come_back_from_a_restart_says_so() {
    let mut ui = Harness::start("not-back", Script::default());
    let local = MachineId::local();
    connected(&mut ui, &local);
    upgrade_waits(&mut ui, "3.2.0");
    ui.fake().turn_away(usize::MAX);
    ui.fake().restart();
    let restarting = local.clone();
    ui.wait_until("the restart", move |_, cx, app| {
        app.machine_status(&restarting, cx) == Some(MachineStatus::Connecting)
    });
    ui.cx.advance_clock(rho_ui_core::DAEMON_RESTART_TIMEOUT);
    // Small steps, as the tries take real time while the clock nears the
    // deadline.
    let step = Duration::from_millis(10);
    // One try may have been under way as the clock moved.
    let left = ui.fake().turning_away() - 1;
    advance_until(&mut ui, step, "a try as late as rho waits", |ui| {
        ui.fake().turning_away() < left
    });
    ui.fake().turn_away(0);
    advance_until(&mut ui, step, "back after those tries", |ui| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            matches!(
                app.read(cx).machine_status(&MachineId::local(), cx),
                Some(MachineStatus::Ready { .. })
            )
        })
    });

    upgrade_waits(&mut ui, "3.3.0");
    drop(ui.daemon.take());
    let gone = local.clone();
    ui.wait_until("connecting again", move |_, cx, app| {
        app.machine_status(&gone, cx) == Some(MachineStatus::Connecting)
    });
    let before = rho_ui_core::RESTART_DEADLINE.saturating_sub(Duration::from_secs(1));
    ui.cx.advance_clock(before);
    ui.frame();
    let app = ui.app.clone();
    assert_eq!(
        ui.cx.update(|cx| app.read(cx).machine_status(&local, cx)),
        Some(MachineStatus::Connecting),
        "still trying, quietly, before the deadline"
    );
    advance_until(
        &mut ui,
        Duration::from_secs(1),
        "it didn't come back",
        |ui| {
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                matches!(
                    app.read(cx).machine_status(&MachineId::local(), cx),
                    Some(MachineStatus::NotBack(_))
                )
            })
        },
    );
    ui.wait_until("the footer says it needs you", |window, cx, app| {
        is_visible(window, "updates-entry")
            && matches!(entry(app, cx), Some(UpdatesEntry::NeedYou { count: 1, .. }))
    });
    ui.shot("footer");
    open_updates(&mut ui);
    let row = UpdateItem::Rho(local.clone());
    ui.wait_until("its row says so, with Retry", move |window, cx, app| {
        matches!(row_state(app, &row, cx), Some(RowState::NotBack { .. }))
            && is_visible(window, "update-connect-local")
    });
    ui.click("update-details-local");
    ui.wait_until("what the connection said", |window, _, _| {
        is_visible(window, "update-said-local")
    });
    ui.shot("shown");
}

/// An open session keeps its view while the daemon stops sending its
/// events. Fallen behind, it carries on where it was scrolled to. Across a
/// restart, its composer keeps what was typed and its transcript holds
/// each entry once; and a prompt the restarting daemon couldn't take goes
/// again once it is back, and runs once. A new session's first message
/// cut off by a restart, which leaves no session to follow, goes back in
/// the composer.
#[test]
fn an_open_session_survives_lag_and_restarts() {
    let script = Script {
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start("resume", script);
    ui.open_old_session();
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    let same_view = |ui: &mut Harness| {
        ui.cx
            .update(|cx| app.read(cx).active_session() == Some(view.clone()))
    };
    let scroller = ui
        .cx
        .update(|cx| view.read(cx).transcript().scroller().clone());
    ui.load_whole_history();
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    ui.frame();
    let first = ui.header_id(0);
    assert!(
        ui.label(first.clone()).is_some(),
        "scrolled to the first turn"
    );

    ui.fake().fall_behind(&SessionId::from("old"));
    ui.wait_for_daemon("old attached again", |fake| fake.attaches("old") == 2);
    ui.wait_for_session("old caught up", |session| !session.is_replaying());
    assert!(same_view(&mut ui), "the same view follows old");
    assert!(
        ui.label(first.clone()).is_some(),
        "still scrolled to the first turn"
    );

    let entries = ui.session().entries().len();
    ui.type_in("half a thought");
    ui.fake().restart();
    ui.wait_for_daemon("old attached after the restart", |fake| {
        fake.attaches("old") == 3
    });
    ui.wait_until("old caught up", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).session().is_replaying())
            && !is_visible(window, "link-notice")
    });
    assert!(same_view(&mut ui), "the same view follows old");
    assert!(
        ui.label(first).is_some(),
        "the whole replay kept the scroll position"
    );
    assert_eq!(ui.composer_text(), "half a thought");
    assert_eq!(ui.session().entries().len(), entries, "each entry once");
    ui.shot("restarted");

    ui.fake().restart_at_next_prompt();
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the prompt's turn after the restart", |session| {
        session.inputs().len() == 1
    });
    assert_eq!(ui.fake().restarts(), 2);
    assert_eq!(ui.fake().prompts("old"), 1, "the prompt ran once");
    assert_eq!(ui.composer_text(), "", "the prompt left the composer");
    let sent = ui
        .session()
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::User(user) if user.text() == "half a thought"))
        .count();
    assert_eq!(sent, 1);
    ui.shot("sent-across");

    // A new session's first message, which the restart cuts off before
    // rho saved the session anywhere.
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.fake().restart_at_next_prompt();
    ui.send("list files");
    ui.wait_until("the message back, and why", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_text(cx) == "list files")
            && is_visible(window, "link-notice")
    });
    assert_eq!(ui.fake().restarts(), 3);
    // Not `wait_for_session`: nothing follows the cut off draft again, so
    // its replay never catches up.
    ui.wait_until("no turn", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).session().state().is_busy())
    });
    ui.shot("gone");
}

/// A session left with nothing under way is let go, so the daemon can
/// unload it, but its view stays: shown again after the daemon unloaded it,
/// it is there at once, as it was scrolled and with what was typed, while
/// the app follows it again. A session left with background work running
/// stays followed.
#[test]
fn a_left_session_is_let_go_and_shown_again_at_once() {
    let script = Script {
        replay_turns: 20,
        ..Script::default()
    };
    let mut ui = Harness::start("let-go", script);
    ui.open_old_session();
    ui.load_whole_history();
    let app = ui.app.clone();
    let view = ui
        .cx
        .update(|cx| app.read(cx).active_session().expect("a session is open"));
    let scroller = ui
        .cx
        .update(|cx| view.read(cx).transcript().scroller().clone());
    ui.cx
        .update(|cx| scroller.update(cx, |scroller, cx| scroller.scroll_to_item(0, cx)));
    ui.frame();
    ui.type_in("half a thought");

    ui.click("session-local-s1");
    // Until s1's attach answers and its replay catches up, Enter sends
    // nothing.
    ui.wait_for_session("s1 caught up", |session| {
        session.id().as_str() == "s1" && !session.is_replaying()
    });
    ui.wait_for_daemon("old let go", |fake| fake.followers("old") == 0);
    ui.act(|window, _| {
        assert!(is_visible(window, "session-local-old"), "old's row stays");
    });
    ui.send("background");
    ui.wait_for_session("the turn ended, its process running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });

    ui.fake().unload(&SessionId::from("old"));
    ui.click("session-local-old");
    assert!(
        ui.cx
            .update(|cx| app.read(cx).active_session() == Some(view.clone())),
        "the same view"
    );
    let first = ui.header_id(0);
    assert!(
        ui.label(first.clone()).is_some(),
        "shown as it was, at once"
    );
    ui.wait_for_daemon("old followed again", |fake| {
        fake.attaches("old") == 2 && fake.followers("old") == 1
    });
    ui.wait_for_session("old caught up", |session| !session.is_replaying());
    assert!(ui.label(first).is_some(), "still scrolled there");
    assert_eq!(ui.composer_text(), "half a thought");
    assert_eq!(ui.fake().followers("s1"), 1, "s1 waits on its process");
    ui.shot("shown-again");
}

/// A daemon that needs a restart offers one, which asks first: one too old
/// for rho-ui's protocol restarts with `rho daemon restart`, and rho-ui
/// connects once the Rho installed there is new enough, and until then says
/// to update it rather than offer the restart again.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_daemon_that_needs_a_restart_restarts_once_confirmed() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = dir.path().join("rho");
    write_fake_rho(&rho, "false");
    let daemon = FakeDaemon::start(Script::default());
    let cost = RestartCost {
        in_progress: 2,
        clients: 1,
    };
    // `rho daemon restart` starts the same old daemon at first.
    daemon.speak_older_protocol(cost, &dir.path().join("never"));
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("older-daemon", daemon.target(), Some(daemon), machines);
    let local = MachineId::local();
    ui.wait_until("the older daemon", |window, cx, app| {
        is_visible(window, "updates-entry")
            && app.machine_status(&local, cx)
                == Some(MachineStatus::OlderDaemon { cost: Some(cost) })
    });
    open_updates(&mut ui);
    ui.wait_until("the restart offered", |window, _, _| {
        is_visible(window, "update-restart-older-local")
    });
    ui.shot("older");
    ui.click("update-restart-older-local");
    shot_dialog(&mut ui, "Restart", "older-confirm");
    click_label(&mut ui, "Restart");
    // Past the dialog's exit, so the next one is the only one.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the installed Rho found older too", |window, cx, app| {
        app.machine_status(&local, cx) == Some(MachineStatus::OlderRho { needs_beta: false })
            && is_visible(window, "update-connect-local")
            && !is_visible(window, "update-restart-older-local")
    });
    assert!(
        dir.path().join("restarted").exists(),
        "rho daemon restart ran"
    );
    ui.shot("older-rho");

    // Rho is updated there; Retry finds the old daemon again, and a
    // restart now runs the new Rho.
    std::fs::remove_file(dir.path().join("restarted")).expect("the marker");
    ui.fake()
        .speak_older_protocol(cost, &dir.path().join("restarted"));
    ui.click("update-connect-local");
    ui.wait_until("the restart offered again", |window, _, _| {
        is_visible(window, "update-restart-older-local")
    });
    ui.click("update-restart-older-local");
    click_label(&mut ui, "Restart");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("connected after the restart", |_, cx, app| {
        matches!(
            app.machine_status(&local, cx),
            Some(MachineStatus::Ready { .. })
        )
    });
    assert_eq!(
        ui.fake().refusals(),
        3,
        "the restarted daemon took the hello"
    );
}

/// A daemon that refused rho-ui for its older protocol offers Rho's update,
/// which it runs over the refused connection, and once it restarted onto
/// the new Rho rho-ui connects by itself, with no Retry. A daemon
/// that restarts into a newer protocol than rho-ui's says to update rho-ui,
/// not that it can't be reached.
#[test]
#[cfg_attr(windows, ignore = "runs a fake rho written as a POSIX sh script")]
fn a_daemon_on_another_protocol_says_which_side_to_update() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = dir.path().join("rho");
    write_fake_rho(&rho, r#"[ ! -e "$dir/updated" ]"#);
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let cost = RestartCost {
        in_progress: 0,
        clients: 0,
    };
    daemon.speak_older_protocol(cost, &dir.path().join("never"));
    // The update replaces it with a daemon of rho-ui's protocol.
    daemon.answer_updates(FakeUpdate::installs("3.2.0", &[]));
    let machines = Machines {
        rho: Some(rho),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("protocol", daemon.target(), Some(daemon), machines);
    let local = MachineId::local();
    let older = local.clone();
    ui.wait_until(
        "the older daemon, with Rho's update",
        move |window, cx, app| {
            matches!(
                app.machine_status(&older, cx),
                Some(MachineStatus::OlderDaemon { .. })
            ) && is_visible(window, "updates-entry")
        },
    );
    open_updates(&mut ui);
    ui.wait_until("Rho's update in its row", |window, _, _| {
        is_visible(window, "update-one-local")
    });
    ui.shot("older");
    ui.click("update-one-local");
    connected(&mut ui, &local);
    assert_eq!(ui.fake().updates(), 1, "the daemon updated Rho");
    close_dialogs(&mut ui);

    ui.click("session-local-s1");
    ui.wait_for_daemon("s1 attached", |daemon| daemon.attaches("s1") == 1);
    let release = crate::app_update::FakeRelease::new(futures::channel::mpsc::unbounded().1);
    let checked = std::rc::Rc::clone(&release.checked);
    switch_releases::app_update(&mut ui, |update, cx| update.pretend_release(release, cx));
    ui.fake().speak_newer_protocol();
    ui.fake().restart();
    let newer = local.clone();
    ui.wait_until("told to update rho-ui", move |window, cx, app| {
        app.machine_status(&newer, cx) == Some(MachineStatus::NewerDaemon)
            && is_visible(window, "updates-entry")
    });
    assert_eq!(checked.get(), 1, "looks for a newer rho-ui at once");
    open_updates(&mut ui);
    let row = UpdateItem::Rho(local.clone());
    ui.wait_until("its row says rho-ui is older", move |_, cx, app| {
        row_state(app, &row, cx) == Some(RowState::Newer)
    });
    ui.shot("newer");
}

/// Stops the daemon from another client, as `rho daemon stop` in a terminal.
fn stop_from_elsewhere(ui: &mut Harness) {
    let target = ui.target.clone();
    ui.cx.update(|cx| {
        cx.spawn(async move |_| {
            let (daemon, _events) = Daemon::connect(target)
                .await
                .expect("the terminal connects");
            let _ = daemon.stop().await;
        })
        .detach();
    });
}

/// Has the local daemon's program replaced by rho `version`, with nothing to
/// wait for, and waits until rho-ui learns its upgrade waits.
fn upgrade_waits(ui: &mut Harness, version: &str) {
    ui.fake().replace_program(version, 0);
    advance_until(ui, UPGRADE_STEP, "the upgrade it waits on", |ui| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            matches!(
                app.read(cx).rho_offer(&MachineId::local(), cx),
                Some(Offer::Restart { .. })
            )
        })
    });
}

/// Waits for the file at `path` to be there, as a fake program makes it.
fn wait_for_file(ui: &mut Harness, path: &Path, what: &str) {
    ui.poll(
        WAIT,
        what,
        |ui| {
            ui.frame();
            path.exists()
        },
        Harness::labels_seen,
    );
}

/// What the footer's Updates entry says, if it shows.
fn entry(app: &RhoApp, cx: &App) -> Option<UpdatesEntry> {
    app.updates().read(cx).entry(cx)
}

/// How the Updates dialog's row of `item` is doing, if it has one.
fn row_state(app: &RhoApp, item: &UpdateItem, cx: &App) -> Option<RowState> {
    let rows = app.updates().read(cx).rows(cx);
    rows.into_iter()
        .find(|row| row.item == *item)
        .map(|row| row.state)
}

/// Opens the Updates dialog from the footer's entry.
fn open_updates(ui: &mut Harness) {
    ui.click("updates-entry");
    ui.wait_until("the Updates dialog", |window, _, _| {
        is_visible(window, "updates-dialog")
    });
    // Past the dialog's entrance.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
}

/// Closes every dialog, and waits past their exit.
fn close_dialogs(ui: &mut Harness) {
    ui.act(Window::close_all_dialogs);
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the dialogs closed", |window, _, _| {
        !is_visible(window, "updates-dialog")
    });
}

/// Waits for `machine` to connect.
fn connected(ui: &mut Harness, machine: &MachineId) {
    let machine = machine.clone();
    ui.wait_until("connected", move |_, cx, app| {
        matches!(
            app.machine_status(&machine, cx),
            Some(MachineStatus::Ready { .. })
        )
    });
}

/// Stop asks first, then stops the daemon, and rho-ui doesn't start it
/// again by itself, though it expected the daemon to restart into an
/// upgrade; Start does. A stop from elsewhere, as `rho daemon stop` in a
/// terminal, which an open session hears of, shows the same.
#[test]
fn a_stopped_daemon_stays_stopped_until_started() {
    let mut ui = Harness::start("stop", Script::default());
    let local = MachineId::local();
    ui.wait_until("connected", |_, cx, app| {
        matches!(
            app.machine_status(&local, cx),
            Some(MachineStatus::Ready { .. })
        )
    });
    ui.fake().replace_program("3.2.0", 1);
    ui.fake().set_in_progress(1);
    ui.fake().set_clients(Some(2));
    advance_until(&mut ui, UPGRADE_STEP, "the upgrade it waits on", |ui| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            matches!(
                app.read(cx).rho_offer(&MachineId::local(), cx),
                Some(Offer::Restart { .. })
            )
        })
    });

    open_settings(&mut ui);
    search_settings(&mut ui, "About");
    ui.wait_until("the daemon's controls", |window, _, _| {
        is_visible(window, "about-stop-local")
    });
    ui.shot("about");
    ui.click("about-stop-local");
    shot_dialog(&mut ui, "Stop", "confirm");
    click_label(&mut ui, "Stop");
    ui.wait_until("the daemon stopped", |window, cx, app| {
        is_visible(window, "about-start-local")
            && app.machine_status(&local, cx) == Some(MachineStatus::Stopped)
    });
    assert_eq!(ui.fake().stops(), 1);
    let hellos = ui.fake().hellos();
    // Past every poll that could have connected again.
    ui.cx.advance_clock(Duration::from_secs(61));
    ui.frame();
    assert_eq!(ui.fake().hellos(), hellos, "nothing connected by itself");
    assert_eq!(ui.fake().restarts(), 0, "nor restarted it");

    ui.click("close");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the sidebar's Start", |window, _, _| {
        is_visible(window, "start-daemon-local")
    });
    ui.shot("stopped");
    ui.click("start-daemon-local");
    connected(&mut ui, &local);
    assert_eq!(ui.fake().hellos(), hellos + 1);

    ui.click("session-local-s1");
    ui.wait_for_daemon("s1 attached", |daemon| daemon.attaches("s1") == 1);
    stop_from_elsewhere(&mut ui);
    ui.wait_until("stopped from elsewhere", |window, cx, app| {
        is_visible(window, "start-daemon-local")
            && app.machine_status(&local, cx) == Some(MachineStatus::Stopped)
    });
    assert_eq!(ui.fake().stops(), 2);
    ui.shot("stopped-elsewhere");
}

/// A turn rho's terminal UI started shows in the sidebar as running, though
/// its session was long quiet. Opening it attaches mid-turn, and the
/// composer steers the turn, attachments and all: a steer waits above the
/// box until the model reads it, and can be taken back whole until then.
/// Once read, its image shows in the transcript, live and when the session
/// is opened afresh.
#[test]
fn a_job_started_elsewhere_is_listed_attached_and_steered() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start_with("job", script, &[]);
    ui.wait_until("the running job among settled sessions", |window, _, _| {
        is_visible(window, "session-local-tui-1") && !is_visible(window, "session-local-s1")
    });
    ui.shot("listed");

    ui.click("session-local-tui-1");
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::Running
            && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "Reading the parser.")
    });
    assert_eq!(ui.session().id().as_str(), TUI_SESSION);
    ui.act(|window, _| {
        assert!(
            is_visible(window, "composer-stop"),
            "the turn can be stopped"
        );
    });

    // The fake's model never reads "wait", so it stays queued.
    let blue = crate::attachments::png(160, 90, BLUE);
    ui.paste(pasted_png(160, 90, BLUE));
    ui.send("wait");
    ui.wait_until("the queued steer", |window, _, _| {
        is_visible(window, "edit-unread-0") && composer_attachments(window).is_empty()
    });
    let queue = ui.session().queue().clone();
    assert_eq!(queue.messages.len(), 1, "{queue:?}");
    assert!(queue.messages[0].steer && queue.messages[0].attachments == 1);
    ui.shot("queued");
    ui.click("edit-unread-0");
    ui.wait_until("the steer back in the composer", |window, _, _| {
        !is_visible(window, "unread-0") && composer_attachments(window).len() == 1
    });
    let app = ui.app.clone();
    let back = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    });
    assert_eq!(back.text(), "wait");
    assert_eq!(image_bytes(back.attachments()), [blue.as_slice()]);
    // The keyboard came with it, the cursor after its text.
    ui.act(|window, cx| window.input("!", cx));
    assert_eq!(ui.composer_text(), "wait!");

    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("keep the old API", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the steered turn to finish", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "steered: keep the old API")
    });
    let received: Vec<_> = ui
        .fake()
        .steers(TUI_SESSION)
        .iter()
        .map(|steer| {
            (
                steer.text().to_owned(),
                image_bytes(steer.attachments()) == [blue.as_slice()],
            )
        })
        .collect();
    assert_eq!(
        received,
        [
            ("wait".to_owned(), true),
            ("keep the old API".to_owned(), true)
        ],
        "each steer carried the image"
    );
    assert_steer_shows_its_image(&mut ui, &blue);
    ui.act(|window, _| {
        assert!(!is_visible(window, "unread-0"), "nothing is left queued");
    });
    ui.shot("steered");

    let mut ui = ui.reopen("job-replayed");
    ui.wait_until("the session in the sidebar", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_session("the conversation replayed", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "steered: keep the old API")
    });
    assert_steer_shows_its_image(&mut ui, &blue);
}

/// Asserts the steer "keep the old API", second to last in the
/// conversation, carries `image`, and that the transcript shows it.
fn assert_steer_shows_its_image(ui: &mut Harness, image: &[u8]) {
    let session = ui.session();
    let at = session.entries().len() - 2;
    let Entry::User(steer) = &session.entries()[at] else {
        panic!("the steer joined the conversation: {:?}", session.entries());
    };
    assert_eq!(steer.text(), "keep the old API");
    assert_eq!(image_bytes(steer.attachments()), [image]);
    let tile = SharedString::from(format!("user-{at}-attachment-0"));
    ui.wait_until("the steer's image in the transcript", |window, _, _| {
        is_visible(window, tile.clone())
    });
}

/// A daemon that pushes its job list tells the sidebar the moment a turn
/// started elsewhere ends, with the clock still, and the app asks it for
/// the list once however long it then sits idle.
#[test]
fn the_sidebar_follows_pushed_jobs_without_asking_again() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start_with("jobs-pushed", script, &[]);
    ui.wait_until("the running job", |window, _, _| {
        says(window, "session-local-tui-1", "Working")
    });
    ui.send_from_elsewhere(TUI_SESSION, "wrap up", Send::Steer);
    ui.wait_until(
        "the turn over, on a clock that hasn't moved",
        |window, _, _| says(window, "session-local-tui-1", "Done"),
    );
    ui.cx.advance_clock(crate::app::UPGRADE_POLL * 2);
    ui.frame();
    assert_eq!(
        ui.fake().job_lists(),
        1,
        "the list followed, never asked again"
    );
}

/// A daemon from before rho 3.10 pushes nothing, so the sidebar asks it
/// again on a timer.
#[test]
fn the_sidebar_polls_a_daemon_that_pushes_no_jobs() {
    let script = Script {
        tui_job: TuiJob::Running,
        jobs: JobLists::Polled,
        ..Script::default()
    };
    let mut ui = Harness::start_with("jobs-polled", script, &[]);
    ui.wait_until("the running job", |window, _, _| {
        says(window, "session-local-tui-1", "Working")
    });
    ui.send_from_elsewhere(TUI_SESSION, "wrap up", Send::Steer);
    advance_until(&mut ui, rho_ui_core::JobFeed::POLL, "the turn over", |ui| {
        ui.label("session-local-tui-1-status").as_deref() == Some("Done")
    });
    assert!(ui.fake().job_lists() > 1, "the list asked for again");
}

/// A steer the provider has already taken waits above the box like any
/// other, but offers no way to take it back: it applies whatever happens.
#[test]
fn a_steer_the_provider_took_offers_no_withdraw() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start_before_kept_steers("steer-taken", script, &[]);
    ui.wait_until("the running job", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::Running
    });
    ui.act(|window, cx| {
        window.input("taken", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the steer taken", |session| {
        session
            .pending_steers()
            .map(|steer| (steer.prompt().text(), steer.can_withdraw()))
            .eq([("taken", false)])
    });
    ui.wait_until("the queued steer", |window, _, _| {
        is_visible(window, "unread-0") && !is_visible(window, "edit-unread-0")
    });
    ui.shot("taken");
}

/// A steer opens a turn of its own, as the session's replay shows it: the
/// turn it joined stops there, timed, and the steer's runs on.
#[test]
fn a_steer_ends_the_turn_it_joined() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start_with("steer-turn", script, &[]);
    ui.wait_until("the running job", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::Running
    });
    ui.wait_until("the live line", |window, _, _| {
        is_visible(window, "live-line")
    });
    // When the live line's time counts from.
    let since = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let view = app.read(cx).active_session().expect("a session is open");
            view.read(cx).live_state(cx).since
        })
    };
    let began = since(&mut ui);
    assert!(began.is_some());
    ui.act(|window, cx| {
        window.input("keep going", cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the steer in the conversation", |session| {
        matches!(session.entries().last(), Some(Entry::User(m)) if m.text() == "keep going")
    });
    let joined = turn_took(&mut ui, 0).expect("the steered turn is timed");
    assert_eq!(turn_took(&mut ui, 1), None, "the steer's turn still runs");
    assert_ne!(since(&mut ui), began, "the live time is the steer's turn's");
    ui.shot("steered");

    ui.click("composer-stop");
    ui.wait_for_session("the turn stopped", |session| !session.state().is_busy());
    assert!(turn_took(&mut ui, 1).is_some(), "the steer's turn is timed");
    assert_eq!(
        turn_took(&mut ui, 0),
        Some(joined),
        "what came after the steer is the steer's turn's"
    );
}

/// Done is the daemon's: a turn that ends while its session is off screen
/// makes the row Done until a person sees the session, here by opening it
/// or in another client, and a new turn clears it.
#[test]
fn done_follows_the_daemon_until_someone_sees_the_session() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start("done", script);
    ui.wait_until("the running job among the sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
            && window
                .try_find("session-local-tui-1-status")
                .and_then(|status| status.label().map(|label| label.starts_with("Working")))
                .unwrap_or(false)
    });
    let ended_unseen = |ui: &Harness| ui.fake().seen(TUI_SESSION).ended_unseen();
    ui.send_from_elsewhere(TUI_SESSION, "wrap up", Send::Steer);
    ui.wait_for_label("session-local-tui-1-status", "Done");
    assert!(ended_unseen(&ui), "the daemon holds it Done");
    ui.shot("done");
    // Collapsed, the sidebar still shows it.
    ui.toggle_pane("toggle-sidebar");
    ui.wait_for_label("rail-done", "1 session done");
    shots(&mut ui, "done-rail");
    ui.toggle_pane("rail-done");

    // Opening it tells the daemon it was seen.
    ui.click("session-local-tui-1");
    ui.wait_for_daemon("the session seen", |fake| {
        fake.seen(TUI_SESSION).seen_at_ms.is_some()
    });
    ui.wait_until("the session open, its row not Done", |window, _, app| {
        app.active_session().is_some() && !says(window, "session-local-tui-1", "Done")
    });

    // Off screen again, another turn ends: Done until another client sees
    // it, though it is never opened here.
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send_from_elsewhere(TUI_SESSION, "report", Send::Prompt);
    ui.wait_for_label("session-local-tui-1-status", "Done");
    ui.see_from_elsewhere(TUI_SESSION);
    ui.wait_until("Done gone with the session unopened", |window, _, app| {
        app.active_session().is_none() && !says(window, "session-local-tui-1", "Done")
    });
    assert!(!ended_unseen(&ui), "the daemon holds it seen");

    // Done once more, then a new turn clears it.
    ui.send_from_elsewhere(TUI_SESSION, "report", Send::Prompt);
    ui.wait_for_label("session-local-tui-1-status", "Done");
    ui.send_from_elsewhere(TUI_SESSION, "once more", Send::Prompt);
    ui.wait_until("the new turn asks, its row not Done", |window, _, _| {
        let asks = window
            .try_find("session-local-tui-1-status")
            .and_then(|status| status.label().map(|label| label.starts_with("Needs you")));
        asks.unwrap_or(false) && !says(window, "session-local-tui-1", "Done")
    });
    assert_eq!(
        ui.fake().seen(TUI_SESSION),
        SessionSeen::default(),
        "the new turn cleared the last one's end"
    );
}

/// Background work a session waits on that ends with no turn to say so,
/// as when the session holds its results, ends the row's wait: with the
/// clock standing still where the session's job says so, and from an older
/// daemon once the sidebar next reads the sessions' background work.
#[test]
fn awaited_work_that_ends_with_no_turn_ends_the_wait() {
    work_ends_with_no_turn("background-held", JobLists::Pushed, Duration::ZERO);
    let poll = rho_ui_core::JobFeed::POLL;
    work_ends_with_no_turn(
        "background-held-older",
        JobLists::PushedWithoutActivity,
        poll,
    );
}

/// Such work ends the wait too while a session it started works, so its own
/// job says nothing new, and other jobs change more often than the sidebar
/// reads the background work.
#[test]
fn awaited_work_that_ends_unsaid_ends_the_wait_on_a_busy_machine() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start("background-held-busy", script);
    ui.wait_until("the running job", |window, _, _| {
        says(window, "session-local-tui-1", "Working")
    });
    ui.send_from_elsewhere(TUI_SESSION, "background", Send::Steer);
    ui.open_working();
    ui.wait_for_label("session-local-tui-1-status", "Waiting");
    ui.fake()
        .start_session(TUI_SESSION, "w9", "Walk the tree", Started::Working);
    advance_until(&mut ui, Duration::ZERO, "the worker at work", |ui| {
        let facts = session_card::facts(ui, "session-local-tui-1");
        facts.iter().any(|fact| fact == "1 agent · 1 in progress")
    });
    ui.fake()
        .finish_background_held(&SessionId::from(TUI_SESSION), 0);
    let step = rho_ui_core::JobFeed::AWAITED_POLL / 2;
    for _ in 0..2 {
        for works in [true, false] {
            if works {
                ui.fake().pose("s1", Pose::Working);
            } else {
                ui.fake().finish("s1");
            }
            ui.wait_until("the other job's change", |window, _, _| {
                says(window, "session-local-s1", "Working") == works
            });
            ui.cx.advance_clock(step);
            ui.frame();
        }
    }
    // The clock stands still: a quiet spell would end the wait anyway.
    ui.wait_until("the wait over", |window, _, _| {
        says(window, "session-local-tui-1", "Done")
    });
}

fn work_ends_with_no_turn(name: &'static str, jobs: JobLists, step: Duration) {
    let script = Script {
        tui_job: TuiJob::Running,
        jobs,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    ui.wait_until("the running job", |window, _, _| {
        says(window, "session-local-tui-1", "Working")
    });
    ui.send_from_elsewhere(TUI_SESSION, "background", Send::Steer);
    ui.open_working();
    ui.wait_for_label("session-local-tui-1-status", "Waiting");
    ui.fake()
        .finish_background_held(&SessionId::from(TUI_SESSION), 0);
    advance_until(&mut ui, step, "the wait over", |ui| {
        ui.label("session-local-tui-1-status").as_deref() == Some("Done")
    });
}

/// A turn that ends off screen while the background process it started
/// still runs leaves the row waiting on that work, not Done: neither the
/// title nor a notification calls the user until the work ends and the
/// turn that reads its result ends too.
#[test]
fn a_turn_that_leaves_a_process_running_waits_on_it_off_screen() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start("background-off-screen", script);
    ui.wait_until("the job at work", |window, _, _| {
        window
            .try_find("session-local-tui-1-status")
            .and_then(|status| status.label().map(|label| label.starts_with("Working")))
            .unwrap_or(false)
    });
    ui.blur();
    ui.send_from_elsewhere(TUI_SESSION, "background", Send::Steer);
    ui.open_working();
    ui.wait_for_label("session-local-tui-1-status", "Waiting");
    // The burst's wait, on the test's clock.
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    let count = |ui: &mut Harness| ui.cx.update(|cx| ui.app.read(cx).attention_count());
    assert_eq!(count(&mut ui), 0, "the title counts nothing");
    let posted = Rc::clone(&ui.notifications);
    assert!(posted.borrow().is_empty(), "nothing is sent");
    ui.shot("waiting");

    // The process exits; the daemon's turn that tells the model runs, then
    // ends.
    ui.fake()
        .finish_background(&SessionId::from(TUI_SESSION), 0);
    advance_until(
        &mut ui,
        rho_ui_core::JobFeed::POLL,
        "the turn that reads the result",
        |ui| ui.label("session-local-tui-1-ran").is_some(),
    );
    ui.send_from_elsewhere(TUI_SESSION, "That's all.", Send::Steer);
    ui.wait_for_label("session-local-tui-1-status", "Done");
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.wait_until("one notification", |_, _, _| posted.borrow().len() == 1);
}

/// A turn that leaves only a server running, a process started as a
/// service, settles its session: the row doesn't wait on the server, which
/// may run for hours.
#[test]
fn a_turn_that_leaves_only_a_service_running_does_not_wait_on_it() {
    let mut ui = Harness::start("service", Script::default());
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("service");
    ui.wait_until("the turn over, its row at rest", |window, cx, app| {
        let Some(view) = app.active_session() else {
            return false;
        };
        let session = view.read(cx).session();
        let serves = session
            .background()
            .iter()
            .any(|work| work.status() == BackgroundStatus::Running);
        serves
            && session.state() == &RunState::Idle
            && is_visible(window, "session-local-new-1")
            && !says(window, "session-local-new-1", "Working")
            && !is_visible(window, "session-local-new-1-status")
    });
    ui.shot("serving");
}

/// A turn that ends on a remote machine while rho-ui is in the background
/// counts in the window's title and, a burst's wait later, sends one
/// notification naming its session; a click on it brings the window back
/// and opens the session, which clears the count. The turn ends before the
/// machine's list of sessions arrives, which then says it Done. With the
/// window focused, the session on screen asking for an approval sends
/// nothing, though the title counts it.
#[test]
fn a_turn_finished_in_the_background_notifies_and_opens_on_a_click() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    // The session is known from its job alone until after its turn ends.
    remote.hold(Answers::SessionLists);
    let remote_target = remote.target();
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let mut ui = Harness::open_with(
        "notify",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("the box's job at work", |window, _, _| {
        window
            .try_find("session-box-tui-1-status")
            .and_then(|status| status.label().map(|label| label.starts_with("Working")))
            .unwrap_or(false)
    });
    ui.blur();
    ui.send_on(remote_target.clone(), TUI_SESSION, "wrap up", Send::Steer);
    // The jobs are polled on the test's clock.
    ui.poll(
        WAIT,
        "the turn over, its row kept",
        |ui| {
            ui.cx.advance_clock(rho_ui_core::JobFeed::POLL);
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    is_visible(window, "session-box-tui-1")
                        && !says(window, "session-box-tui-1", "Working")
                })
                .expect("window is open")
        },
        Harness::labels_seen,
    );
    remote.release(Answers::SessionLists);
    ui.wait_for_label("session-box-tui-1-status", "Done");
    let count = |ui: &mut Harness| ui.cx.update(|cx| ui.app.read(cx).attention_count());
    assert_eq!(count(&mut ui), 1, "the title counts the Done session");
    // The burst's wait, on the test's clock.
    ui.cx.advance_clock(Duration::from_secs(2));
    let posted = Rc::clone(&ui.notifications);
    ui.wait_until("one notification", |_, _, _| posted.borrow().len() == 1);
    let tag = posted.borrow()[0].tag.clone();
    assert_eq!(
        tag, "session-box-tui-1",
        "it opens the session that finished"
    );
    ui.shot("background");

    let app = ui.app.clone();
    ui.act(|window, cx| app.update(cx, |app, cx| app.notification_clicked(&tag, window, cx)));
    ui.wait_until("the session open and seen", |window, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).key().id.as_str() == TUI_SESSION)
            && window.is_window_active()
            && !says(window, "session-box-tui-1", "Done")
    });
    assert_eq!(count(&mut ui), 0, "nothing is left to count");

    // A prompt from elsewhere asks to run `ls`: the session on screen
    // needs the user, who has the window.
    ui.send_on(remote_target, TUI_SESSION, "once more", Send::Prompt);
    ui.wait_until("the approval on screen", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    assert_eq!(
        posted.borrow().len(),
        1,
        "nothing more is sent while focused"
    );
    assert_eq!(count(&mut ui), 1, "the title counts it all the same");
    // The box's daemon lasts the test.
    drop(remote);
}

/// The title bar's ⋯ menu lists the directories a session reaches
/// besides its workspace, and adds one: a path the daemon refuses says why and stays
/// in the box to fix, and one it takes is listed, as the session has it.
/// One of the user's projects is added with a click.
#[test]
fn a_session_adds_a_directory_from_its_title_bar() {
    let dir = tempfile::tempdir().expect("a directory to add");
    let project = tempfile::tempdir().expect("a project to add");
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open(
        "added-dirs",
        daemon.target(),
        Some(daemon),
        Projects::of([project.path()]),
    );
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_daemon("s1 attached", |daemon| daemon.followers("s1") == 1);
    open_from_menu(&mut ui, "Add directories");
    let missing = dir.path().join("missing");
    ui.act(|window, cx| {
        window.input(&missing.to_string_lossy(), cx);
        window.press("enter", cx);
    });
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "added-dirs-error")
    });
    ui.shot("refused");

    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input(&dir.path().to_string_lossy(), cx);
        window.press("enter", cx);
    });
    ui.wait_for_session("the directory added", |session| {
        session.added_dirs() == [dir.path()]
    });
    // The projects take no click until the daemon answers the add, as the
    // Add button says: a list row tells a test nothing of it.
    ui.wait_until("it is listed, the add answered", |window, _, _| {
        is_visible(window, "added-dir-0")
            && !is_visible(window, "added-dirs-error")
            && is_usable(window, "added-dirs-add")
    });
    ui.shot("added");

    ui.click("add-project-0");
    let mut both = vec![dir.path().to_path_buf(), project.path().to_path_buf()];
    // In the daemon's order.
    both.sort();
    ui.wait_for_session("the project added", |session| session.added_dirs() == both);
    ui.wait_until("it is listed, and no longer offered", |window, _, _| {
        is_visible(window, "added-dir-1") && !is_visible(window, "add-project-0")
    });
}

/// The sidebar slides shut to a rail and opens again, with Ctrl+B or its
/// toggle, and the state database remembers which. The toggle and Settings
/// stay where they were at any UI scale, the pane takes the width, the
/// keyboard leaves the search it hides, and the rail still starts a session
/// and shows one at work.
#[test]
fn the_sidebar_collapses_to_a_rail_and_back() {
    let script = Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    };
    let mut ui = Harness::start("rail", script);
    ui.wait_until("sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the open session", |session| {
        session.title() == Some("first")
    });
    // Where the toggle, Settings and the pane's title are drawn.
    let places = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                ["toggle-sidebar", "open-settings", "session-title"]
                    .map(|id| bounds(window, id).unwrap_or_else(|| panic!("{id} is drawn")))
            })
            .expect("window is open")
    };
    let [toggle, settings, title] = places(&mut ui);
    assert_eq!(
        ui.label("toggle-sidebar").as_deref(),
        Some("Collapse sidebar")
    );

    // From the sidebar's search, which the rail doesn't show.
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let search = app.read(cx).sidebar_search(cx);
        window.focus(&search, cx);
        window.press("secondary-b", cx);
    });
    // It slides shut: halfway, the open sidebar still shows, narrowing,
    // and the pane follows it; the rail shows once it is shut.
    ui.halfway();
    let ([_, _, sliding_title], open_shows) = (places(&mut ui), ui.label("session-local-s1"));
    ui.settle();
    ui.wait_until("the rail", |window, _, _| {
        is_visible(window, "sidebar-rail") && !is_visible(window, "session-local-s1")
    });
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        assert!(
            view.read(cx).composer_focus_handle(cx).is_focused(window),
            "the keyboard goes to the composer"
        );
    });
    assert_eq!(
        ui.state.get(Key::SidebarLayout).as_deref(),
        Some("collapsed")
    );
    let [rail_toggle, rail_settings, rail_title] = places(&mut ui);
    assert!(
        open_shows.is_some() && (rail_title.left()..title.left()).contains(&sliding_title.left()),
        "halfway, the title is between {title:?} and {rail_title:?}: {sliding_title:?}"
    );
    assert_eq!(rail_toggle, toggle, "the toggle stays put");
    assert_eq!(rail_settings, settings, "Settings stays put");
    assert!(
        rail_title.left() < title.left() - px(200.),
        "the pane takes the sidebar's width: {title:?} became {rail_title:?}"
    );
    assert_eq!(
        ui.label("toggle-sidebar").as_deref(),
        Some("Expand sidebar")
    );
    // The terminal UI's turn runs on, so the rail shows it.
    assert_eq!(
        ui.label("rail-working").as_deref(),
        Some("1 session working")
    );
    ui.shot("collapsed");

    ui.choose_new("Session");
    ui.wait_until("a draft beside the rail", |window, _, _| {
        is_visible(window, "draft-view") && is_visible(window, "sidebar-rail")
    });

    // At another scale and theme the rail and the open sidebar still line
    // up, as both place their buttons in rems.
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.appearance = Appearance::Light;
        settings.ui_scale = UiScale::from_percent(125).expect("125% is on offer");
        settings.apply(cx);
    });
    ui.frame();
    let [scaled_rail_toggle, scaled_rail_settings, _] = places(&mut ui);
    ui.shot("collapsed-light");
    ui.toggle_pane("toggle-sidebar");
    ui.wait_until("the open sidebar", |window, _, _| {
        is_visible(window, "session-local-s1") && !is_visible(window, "sidebar-rail")
    });
    assert_eq!(ui.state.get(Key::SidebarLayout).as_deref(), Some("open"));
    let [scaled_toggle, scaled_settings, _] = places(&mut ui);
    assert_eq!(
        scaled_toggle, scaled_rail_toggle,
        "the toggle stays put at 125%"
    );
    assert_eq!(
        scaled_settings, scaled_rail_settings,
        "Settings stays put at 125%"
    );
    assert_eq!(
        ui.label("toggle-sidebar").as_deref(),
        Some("Collapse sidebar")
    );
    ui.shot("open-light");
}

/// At a larger UI scale, a reply table with room for both columns keeps
/// the measurement and its time on one line, just like single letters.
#[test]
fn a_scaled_reply_table_fits_its_text() {
    let mut ui = Harness::start("reply-table", Script::default());
    replied(&mut ui);
    set_ui_scale(&mut ui, 125);
    let mut height = |table: &str| {
        ui.fake().deliver(&SessionId::from("new-1"), table);
        ui.wait_for_session("the table", |session| {
            session.state() == &RunState::Idle
                && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == table)
        });
        ui.settle();
        let ix = ui.session().entries().len() - 1;
        ui.bounds_of(SharedString::from(format!("reply-{ix}-text")))
            .size
            .height
    };
    let short = height("| A | B |\n| --- | ---: |\n| C | D |");
    let actual =
        height("| Measurement | Time |\n| --- | ---: |\n| Cold build and render | 3.89 s |");
    ui.shot("scaled");
    assert_eq!(actual, short);
}

/// A reply's Mermaid diagram and `$$` formula draw as pictures inside the
/// reply's measure, in the theme's colors, and redraw when it changes. The
/// reply's text stays as the model wrote it.
#[test]
fn a_reply_draws_its_diagram_and_formula_in_the_theme() {
    use crate::settings::Appearance;

    let mut ui = Harness::start("figures", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("figures");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply = match ui.session().entries().last() {
        Some(Entry::Agent(message)) => message.text().to_owned(),
        other => panic!("the reply is last: {other:?}"),
    };
    // Each figure is named for where its source starts in the reply.
    let id = |kind: &str, source: &str| -> &'static str {
        let start = reply.find(source).expect("the reply holds the figure");
        Box::leak(format!("{kind}-{start}").into_boxed_str())
    };
    let diagram = id("diagram", "```mermaid\nsequenceDiagram");
    let wide = id("diagram", "```mermaid\nflowchart LR");
    let formula = id("formula", "$$");
    for appearance in [Appearance::Dark, Appearance::Light] {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.appearance = appearance;
            settings.apply(cx);
        });
        ui.wait_until("the diagrams and the formula", |window, _, _| {
            is_visible(window, diagram) && is_visible(window, wide) && is_visible(window, formula)
        });
        ui.act(|window, _| {
            for figure in [diagram, wide, formula] {
                let column = window.find(figure).bounds();
                let shown = window.within(figure).find("picture").bounds();
                assert!(
                    shown.size.height > px(0.)
                        && shown.left() >= column.left()
                        && shown.right() <= column.right(),
                    "{figure} fits the reply's column {column:?}: {shown:?}"
                );
            }
            // Wider than the column, it scales down to fill it, keeping
            // its proportions: a row of boxes stays a thin strip.
            let column = window.find(wide).bounds();
            let shown = window.within(wide).find("picture").bounds().size;
            assert!(
                (shown.width - column.size.width).abs() < px(1.),
                "the wide diagram fills the column: {shown:?}"
            );
            assert!(shown.height < shown.width / 4., "{shown:?}");
        });
        // Drawn again in each theme: the formula's ink stands out from the
        // background toward the theme's text color, which a drawing kept
        // from the other theme's doesn't.
        let (background, foreground) = ui
            .cx
            .update(|cx| (cx.theme().background.l, cx.theme().foreground.l));
        let (shown, scale) = ui
            .cx
            .update_window(ui.window, |_, window, _| {
                let shown = window.within(formula).find("picture").bounds();
                (shown, f64::from(window.scale_factor()))
            })
            .expect("window is open");
        let image = ui
            .cx
            .capture_screenshot(ui.window)
            .expect("the window renders offscreen");
        let span = |from: Pixels, to: Pixels| f64::from(from)..f64::from(to);
        let (across, down) = (
            span(shown.left(), shown.right()),
            span(shown.top(), shown.bottom()),
        );
        let ink = image
            .enumerate_pixels()
            .filter(|(x, y, _)| {
                across.contains(&(f64::from(*x) / scale)) && down.contains(&(f64::from(*y) / scale))
            })
            .map(|(_, _, pixel)| {
                let [r, g, b, _] = pixel.0.map(|channel| f32::from(channel) / 255.);
                let lightness = f32::midpoint(r.max(g).max(b), r.min(g).min(b));
                (lightness - background) / (foreground - background)
            })
            .fold(0., f32::max);
        assert!(
            ink > 0.5,
            "the formula is drawn in the {} theme's text color: its inkiest pixel is {ink} of the way from the background",
            appearance.name()
        );
        ui.shot(appearance.name());
    }
}

/// The app `name` on a reply that shows two images by path: `plot`, the
/// bytes of the first one's file, and one that isn't there. Returns the
/// session's folder, which goes once dropped, the app, and the images' rows.
fn reply_with_pictures(
    name: &'static str,
    plot: Vec<u8>,
) -> (tempfile::TempDir, Harness, [&'static str; 2]) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let folder = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    std::fs::write(folder.join("plot.png"), plot).expect("write the picture");
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open_with(
        name,
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder)),
            ..Machines::default()
        },
    );
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("pictures");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let reply = match ui.session().entries().last() {
        Some(Entry::Agent(message)) => message.text().to_owned(),
        other => panic!("the reply is last: {other:?}"),
    };
    // Each picture's row is named for where its paragraph starts.
    let row = |alt: &str| -> &'static str {
        let start = reply
            .find(&format!("![{alt}"))
            .expect("the reply holds the picture");
        Box::leak(format!("image-{start}-0").into_boxed_str())
    };
    let rows = [row("The plot"), row("A missing chart")];
    (dir, ui, rows)
}

/// A reply's images by path come from the session's folder, at their own
/// size within the reply's column, and one that isn't there says so in its
/// place. A tool's image shows in its details. A click opens a picture in
/// the lightbox at its own size, under its caption; it zooms in and fits
/// again, and Escape closes it.
#[test]
fn pictures_show_in_place_and_open_in_the_lightbox() {
    let picture = crate::attachments::png(640, 320, RED);
    let (_dir, mut ui, [plot, chart]) = reply_with_pictures("pictures", picture);
    ui.wait_until(
        "the plot, and the chart that isn't there",
        |window, _, _| is_visible(window, "picture") && is_visible(window, "picture-failed"),
    );
    ui.act(|window, _| {
        let column = window.find(plot).bounds();
        let shown = window.within(plot).find("picture").bounds();
        assert!(
            (shown.size.width - px(640.)).abs() < px(1.)
                && (shown.size.height - px(320.)).abs() < px(1.),
            "the plot shows at its own size: {shown:?}"
        );
        assert!(
            shown.left() >= column.left() && shown.right() <= column.right(),
            "inside the reply's column {column:?}: {shown:?}"
        );
        assert!(window.within(chart).try_find("picture-failed").is_some());
    });
    ui.shot("reply");

    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_turn("worked-0");
    ui.wait_until("the turn's working", |window, _, _| {
        is_visible(window, "step-1")
    });
    ui.act(|window, cx| window.within("step-1").click("step-line", cx));
    ui.wait_until("the tool's image", |window, _, _| {
        is_visible(window, "step-1-image-0")
    });
    ui.shot("tool");

    let shown = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window.find("lightbox-picture").bounds().size
            })
            .expect("window is open")
    };
    let is_about = |size: Size<Pixels>, width: f32, height: f32| {
        (size.width - px(width)).abs() < px(1.) && (size.height - px(height)).abs() < px(1.)
    };
    ui.act(|window, cx| window.within(plot).click("picture", cx));
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture") && is_visible(window, "lightbox-caption")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
    let fitted = shown(&mut ui);
    assert!(is_about(fitted, 640., 320.), "at its own size: {fitted:?}");
    ui.shot("lightbox");
    ui.click("lightbox-zoom-in");
    let zoomed = shown(&mut ui);
    assert!(is_about(zoomed, 960., 480.), "zoomed in: {zoomed:?}");
    ui.shot("zoomed");
    ui.act(|window, cx| window.press("0", cx));
    let fitted = shown(&mut ui);
    assert!(is_about(fitted, 640., 320.), "fitted again: {fitted:?}");
    ui.act(|window, cx| window.press("escape", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the lightbox closed", |window, _, _| {
        !is_visible(window, "lightbox")
    });
}

/// A GIF cut short in a reply shows what it has. Every frame counts as
/// memory, and is let go once the reply is off screen and room is wanted.
#[test]
fn a_gif_cut_short_in_a_reply_shows() {
    let mut gif = crate::attachments::gif(2);
    gif.pop();
    let (_dir, mut ui, _) = reply_with_pictures("cut-short-gif", gif);
    let taken = |ui: &mut Harness| {
        ui.frame();
        ui.cx.update(crate::decoded::test::taken)
    };
    let said = |ui: &mut Harness| format!("decoded: {} bytes", taken(ui));
    let both_frames = 2 * 4 * 4 * 4;
    ui.poll(WAIT, "the GIF", |ui| taken(ui) == both_frames, said);
    let gif = ui.cx.update(crate::decoded::test::one).expect("the GIF");
    let is_kept = |ui: &mut Harness| ui.cx.update(|cx| crate::decoded::test::is_kept(&gif, cx));
    assert!(is_kept(&mut ui));

    ui.cx.update(|cx| crate::decoded::test::set_budget(0, cx));
    ui.click("session-local-s1");
    ui.poll(WAIT, "it to be let go", |ui| taken(ui) == 0, said);
    assert!(!is_kept(&mut ui), "GPUI let it go too");
}

/// A picture whose header reads but whose pixels don't, as in a file cut
/// short, says so: in a reply by the card of one that isn't there, and on
/// an attachment's tile, which can still be sent. A whole one's doesn't.
#[test]
fn a_picture_cut_short_says_so() {
    let mut cut = crate::attachments::png(640, 320, RED);
    cut.truncate(cut.len() / 2);
    let (_dir, mut ui, [plot, _]) = reply_with_pictures("cut-short-png", cut.clone());
    let shows = |window: &Window, inside: &'static str, id: &'static str| {
        let inside = ElementId::from(inside);
        let mut found = window.find_all(id).into_iter();
        found.any(|element| element.visible() && element.path().contains(&inside))
    };
    ui.wait_until("the plot's card", |window, _, _| {
        shows(window, plot, "picture-failed")
    });
    ui.paste(pasted_png(64, 64, RED));
    ui.paste(gpui_kit::Image::from_bytes(ImageFormat::Png, cut));
    ui.wait_until("the attachment's mark", |window, _, _| {
        shows(window, "composer-attachment-2", "picture-broken")
    });
    ui.act(|window, _| {
        let whole = "composer-attachment-1";
        assert!(!shows(window, whole, "picture-broken"), "the whole one");
        assert!(is_visible(window, "composer-send"));
    });
    ui.shot("reply-and-attachment");
    ui.click("composer-send");
    ui.wait_until("the sent one's mark", |window, _, _| {
        shows(window, "user-3-attachment-1", "picture-broken")
    });
    // The message fades in, and so does the lightbox.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("sent");
    ui.click("user-3-attachment-1");
    ui.wait_until("its mark in the lightbox", |window, _, _| {
        shows(window, "lightbox-picture", "picture-broken")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("lightbox");
}

/// `bytes`, an image of `kind`, as a `data:` URL.
fn data_url(kind: &str, bytes: &[u8]) -> String {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:image/{kind};base64,{data}")
}

/// A message's image from a `data:` URL is decoded as its other pictures
/// are: a GIF cut short shows what it has, and counts as memory. So does an
/// SVG, in base64 or not, at twice its size as GPUI draws one.
#[test]
fn a_messages_data_image_is_decoded_as_its_other_pictures() {
    let mut gif = crate::attachments::gif(2);
    gif.pop();
    let svg = |side| {
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='{side}' height='{side}'><rect width='1' height='1'/></svg>")
    };
    let text = format!(
        "Look ![here]({}) at ![this]({}) and ![that](<data:image/svg+xml,{}>) now",
        data_url("gif", &gif),
        data_url("svg+xml", svg(4).as_bytes()),
        svg(5).replace('<', "%3C").replace('>', "%3E"),
    );
    // Its session shows one picture already, of 4 × 4 px.
    let plot = crate::attachments::png(4, 4, RED);
    let (_dir, mut ui, _) = reply_with_pictures("data-image", plot);
    ui.send(&text);
    let taken = |ui: &mut Harness| {
        ui.frame();
        ui.cx.update(crate::decoded::test::taken)
    };
    let said = |ui: &mut Harness| format!("decoded: {} bytes", taken(ui));
    let all = 4 * ((1 + 2) * 4 * 4 + 8 * 8 + 10 * 10);
    ui.poll(WAIT, "the pictures", |ui| taken(ui) == all, said);
}

/// Whether the session view shows an error: a failed turn, or a request
/// that failed.
fn shows_an_error(window: &Window) -> bool {
    is_visible(window, "turn-error") || is_visible(window, "session-error")
}

/// A turn ends while the process it started runs on, which is listed above
/// the composer. Stopping it takes it off that list while the daemon's
/// own turn tells the model, shows like any turn and takes a steer.
#[test]
fn background_work_is_listed_stopped_and_handed_to_the_daemons_turn() {
    let mut ui = Harness::start("background", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the turn to end with its process running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "background-0"), "the process is listed");
    });
    ui.shot("running");

    ui.click("background-stop-0");
    ui.wait_for_session("the daemon's turn about the stop", |session| {
        session.state() == &RunState::Running
            && session.background()[0].status() == BackgroundStatus::Cancelled
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "background"), "nothing runs");
        assert!(
            is_visible(window, "composer-stop"),
            "the turn shows as running"
        );
    });
    let session = ui.session();
    assert!(
        matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "`sleep 30` was stopped."),
        "the daemon's turn shows in the transcript: {:?}",
        session.entries()
    );
    let news = session
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::Notice(_)));
    let news = SharedString::from(format!("news-{}", news.expect("the stop's card")));
    ui.act(|window, _| {
        assert!(is_visible(window, news), "it says why Rho went on");
    });
    ui.shot("stopped");

    // A message sent during the daemon's turn steers it, which ends it.
    ui.send("thanks");
    ui.wait_for_session("the daemon's turn to end", |session| {
        session.state() == &RunState::Idle && session.background().is_empty()
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "background"), "the list is gone");
        assert!(!shows_an_error(window));
    });
    assert!(
        turn_took(&mut ui, 1).is_some(),
        "the daemon's turn is its own"
    );
    ui.shot("delivered");

    ui.send("background");
    ui.wait_for_session("another process", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.fake().finish_background(&SessionId::from("new-1"), 0);
    ui.wait_for_session("the daemon's turn about the exit", |session| {
        session.state() == &RunState::Running
            && session.background()[0].status() == BackgroundStatus::Completed
    });
    ui.act(|window, _| assert!(!is_visible(window, "background"), "it left the list"));
    open_from_menu(&mut ui, "Background work");
    ui.wait_for_panel();
    ui.click("panel-finished");
    ui.wait_until("both processes in the ended work", |window, _, _| {
        is_visible(window, "panel-ended-0") && is_visible(window, "panel-ended-1")
    });
    ui.shot("exited");
}

/// Line `ix` of the process output on screen.
fn process_line(ix: usize) -> ElementId {
    ElementId::from(("process-line", ix))
}

/// Moves the clock on ten seconds, a frame each, for whatever polls.
fn pass_ten_seconds(ui: &mut Harness) {
    for _ in 0..10 {
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
    }
}

/// What the output's Copy button copies.
fn copy_process_output(ui: &mut Harness) -> Option<String> {
    ui.click("process-output-copy");
    let copied = ui.cx.update(|cx| cx.read_from_clipboard());
    copied.and_then(|item| item.text())
}

/// Inline output follows the tail while the window is active. The process
/// keeps its open log when it ends and moves under Finished.
#[test]
fn a_background_process_output_is_followed_until_it_ends() {
    let mut ui = Harness::start("process-output", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the turn to end with its process running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    let session = SessionId::from("new-1");
    ui.fake()
        .write_process(&session, ProcessStream::Stdout, "Compiling rho-ui\nCompil");
    ui.act(|window, _| window.activate_window());
    ui.fake().age_process(
        &session,
        Duration::from_secs(4 * 60 + 12),
        Duration::from_secs(90),
    );
    ui.poll(
        WAIT,
        "the row's time",
        |ui| {
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.label("background-0")
                .is_some_and(|label| label == "sleep 30: 4m")
        },
        |ui| format!("the row says {:?}", ui.label("background-0")),
    );
    ui.shot("rows");

    ui.click_into_panel("background-0");
    ui.wait_until("the output in the panel", |window, _, _| {
        is_visible(window, "process-output") && is_visible(window, process_line(1))
    });
    assert_eq!(
        ui.label(process_line(0)).as_deref(),
        Some("Compiling rho-ui")
    );

    // What it writes next is read on the output's own poll: the rest of
    // the line it began, then a line on stderr.
    ui.fake()
        .write_process(&session, ProcessStream::Stdout, "ing rho-ui-core\n");
    ui.fake()
        .write_process(&session, ProcessStream::Stderr, "warning: unused\n");
    let lines = |ui: &mut Harness| [1, 2].map(|ix| ui.label(process_line(ix)));
    ui.poll(
        WAIT,
        "the next output",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(500));
            ui.frame();
            lines(ui)
                == [
                    Some("Compiling rho-ui-core".into()),
                    Some("warning: unused".into()),
                ]
        },
        |ui| format!("lines 1 and 2 say {:?}", lines(ui)),
    );
    ui.shot("following");
    ui.blur();
    pass_ten_seconds(&mut ui);
    let paused = ui.fake().process_reads();
    pass_ten_seconds(&mut ui);
    assert_eq!(ui.fake().process_reads(), paused);
    ui.act(|window, _| window.activate_window());
    ui.fake().finish_background(&session, 0);
    ui.poll(
        WAIT,
        "the exit",
        |ui| {
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.label("panel-ended-0")
                .is_some_and(|status| status.ends_with("Done"))
        },
        |ui| format!("it says {:?}", ui.label("panel-ended-0")),
    );
    ui.shot("exited");
    let whole = "Compiling rho-ui\nCompiling rho-ui-core\nwarning: unused";
    assert_eq!(copy_process_output(&mut ui).as_deref(), Some(whole));
    ui.click("panel-finished");
    ui.act(|window, _| assert!(is_visible(window, "process-output")));
    ui.click("panel-ended-0");
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "process-output"),
            "the second click closed the log"
        );
        assert!(is_visible(window, "panel-ended-0"));
    });
    check_ended_log_reads(&mut ui);
}

fn check_ended_log_reads(ui: &mut Harness) {
    // Nothing runs and the last output is in: the clock moving on reads
    // nothing. Following it again reads once, and no more.
    pass_ten_seconds(ui);
    let reads = ui.fake().process_reads();
    ui.click("panel-ended-0");
    ui.wait_until("the output again", |window, _, _| {
        is_visible(window, process_line(2))
    });
    pass_ten_seconds(ui);
    assert_eq!(
        ui.fake().process_reads(),
        reads + 1,
        "an ended process's output is read once"
    );
}

/// The right panel slides open and shut with Ctrl+Alt+B or its toggle, and
/// the state database remembers which. It lists its surfaces; the Background
/// surface opens as a tab and stops its work. Each session has its own
/// tabs: another shows none, and coming back shows its own again. Closing
/// the last tab goes back to the list.
#[test]
fn the_right_panel_opens_a_surface_that_follows_the_session() {
    let mut ui = Harness::start("right-panel", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, _| {
        assert!(!is_visible(window, "right-panel"), "hidden until shown");
        assert!(
            is_visible(window, "toggle-right-panel"),
            "the title bar offers it"
        );
    });
    ui.send("background");
    ui.wait_for_session("the turn to end with its process running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });

    ui.act(|window, cx| window.press("secondary-alt-b", cx));
    // It slides open from the window's right edge, the pane giving way,
    // its toggle staying put there.
    ui.halfway();
    let sliding = ui.bounds_of("session-view").right();
    let toggle = ui.bounds_of("toggle-right-panel");
    ui.settle();
    let open = ui.bounds_of("session-view").right();
    let edge = (ui
        .cx
        .update_window(ui.window, |_, window, _| window.viewport_size().width))
    .expect("window is open");
    assert!(
        open < sliding && sliding < edge,
        "halfway, the panel's edge is between {open:?} and the window's: {sliding:?}"
    );
    assert_eq!(
        ui.bounds_of("toggle-right-panel"),
        toggle,
        "the toggle stays"
    );
    ui.act(|window, _| {
        assert!(
            is_visible(window, "panel-surface-list"),
            "the list of surfaces"
        );
        assert!(is_visible(window, "open-surface-terminal"));
        assert!(
            !is_visible(window, "panel-surfaces"),
            "no + while the list is on screen"
        );
    });
    assert_eq!(ui.state.get(Key::RightPanel).as_deref(), Some("shown"));
    ui.shot("list");

    open_from_menu(&mut ui, "Background work · 1 running");
    ui.act(|window, _| {
        assert!(
            is_visible(window, "panel-tab-background"),
            "it opens as a tab"
        );
        assert!(
            is_visible(window, "panel-background-0"),
            "the running process is listed"
        );
    });
    ui.shot("background");
    ui.click("panel-background-stop-0");
    ui.wait_until(
        "the stopped process in the panel's ended work",
        |window, cx, app| {
            let stopped = app.active_session().is_some_and(|view| {
                view.read(cx).session().background()[0].status() == BackgroundStatus::Cancelled
            });
            stopped
                && is_visible(window, "panel-finished")
                && !is_visible(window, "panel-background")
        },
    );
    ui.shot("stopped");

    // Another session has tabs of its own: none yet.
    let key = ui.cx.update(|cx| {
        let app = ui.app.read(cx);
        app.active_session().expect("a session").read(cx).live().id
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the saved session", |session| {
        session.title() == Some("first")
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "panel-tab-background"), "not s1's tab");
        assert!(is_visible(window, "panel-surface-list"));
    });
    let row = SharedString::from(format!("session-{key}"));
    ui.act(|window, cx| window.click(row, cx));
    ui.wait_until("the first session's tab again", |window, _, _| {
        is_visible(window, "panel-tab-background") && is_visible(window, "panel-finished")
    });

    ui.act(|window, cx| window.hover("panel-tab-background", cx));
    ui.click("close-panel-tab-background");
    ui.act(|window, _| {
        assert!(!is_visible(window, "panel-tab-background"));
        assert!(is_visible(window, "panel-surface-list"));
    });
    ui.toggle_pane("toggle-right-panel");
    ui.act(|window, _| assert!(!is_visible(window, "right-panel")));
    assert_eq!(ui.state.get(Key::RightPanel).as_deref(), Some("hidden"));
}

/// `/side` forks the session into a side chat in the right panel: the
/// fork asks its own approval and answers there, and the session itself
/// takes no prompt. Closing the tab deletes the fork, after stopping its
/// turn if one waits; the panel's list starts another.
#[test]
fn a_side_chat_forks_the_session_into_the_right_panel() {
    let mut ui = Harness::start("side-chat", Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle && session.entries().len() == 3
    });

    ui.send("/side why ls");
    ui.wait_for_panel();
    ui.wait_until("the side chat's approval", |window, cx, app| {
        let asked = app
            .side_chat(cx)
            .is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction);
        asked && is_visible(window, "panel-tab-side-chat")
    });
    assert_eq!(ui.composer_text(), "", "the question left the composer");
    // The question went once the forked conversation was all there, so
    // its turn is the one running, not the turn it forked: the forked
    // turn's line, once drawn, sums it up.
    let forked = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                let header = window.within("right-panel").try_find("worked-0")?;
                header.label().map(str::to_owned)
            })
            .expect("window is open")
    };
    ui.poll(
        WAIT,
        "the forked turn's line",
        |ui| {
            ui.frame();
            forked(ui).is_some_and(|label| label.contains(", took "))
        },
        |ui| format!("it says {:?}", forked(ui)),
    );
    ui.shot("approval");
    ui.act(|window, cx| {
        window
            .within("right-panel")
            .click("approval-allow-once", cx);
    });
    let app = ui.app.clone();
    ui.wait_until("the side chat's answer", |_, cx, _| {
        app.read(cx).side_chat(cx).is_some_and(|view| {
            let view = view.read(cx);
            let session = view.session();
            session.state() == &RunState::Idle
                && !view.awaits_answer()
                && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "you chose allow_once")
        })
    });
    let side = ui.cx.update(|cx| {
        let view = app.read(cx).side_chat(cx).expect("a side chat shows");
        view.read(cx).session().clone()
    });
    // It forked the conversation, then asked its own question.
    assert!(matches!(&side.entries()[0], Entry::User(m) if m.text() == "list files"));
    assert!(matches!(&side.entries()[3], Entry::User(m) if m.text() == "why ls"));
    assert_eq!(ui.session().entries().len(), 3, "the session is untouched");
    assert_eq!(
        (ui.fake().prompts("new-1"), ui.fake().prompts("fork-1")),
        (1, 1)
    );
    ui.shot("answered");

    ui.act(|window, cx| window.hover("panel-tab-side-chat", cx));
    ui.click("close-panel-tab-side-chat");
    ui.wait_for_daemon("the fork deleted", |fake| !fake.has_session("fork-1"));
    ui.act(|window, _| assert!(is_visible(window, "panel-surface-list")));

    // One closed while its turn waits on an approval goes too, once the
    // user confirms.
    ui.send("/btw and then");
    ui.wait_until("the second side chat's approval", |window, cx, app| {
        let asked = app
            .side_chat(cx)
            .is_some_and(|view| view.read(cx).session().state() == &RunState::NeedsAction);
        asked && is_visible(window, "panel-tab-side-chat-2")
    });
    ui.act(|window, cx| window.hover("panel-tab-side-chat-2", cx));
    ui.click("close-panel-tab-side-chat-2");
    shot_dialog(&mut ui, "Delete", "ask");
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert!(ui.fake().has_session("fork-2"), "Cancel keeps it");
    ui.act(|window, cx| window.hover("panel-tab-side-chat-2", cx));
    ui.click("close-panel-tab-side-chat-2");
    ui.click("confirm-ok");
    ui.wait_for_daemon("the waiting fork deleted", |fake| {
        !fake.has_session("fork-2")
    });

    ui.click("open-surface-side-chat");
    ui.wait_until("another side chat", |window, cx, app| {
        app.side_chat(cx).is_some() && is_visible(window, "panel-tab-side-chat-3")
    });
    assert!(ui.fake().has_session("fork-3"));
    // So does one that only holds a message not sent.
    ui.act(|window, cx| window.input("one more thing", cx));
    ui.act(|window, cx| window.hover("panel-tab-side-chat-3", cx));
    ui.click("close-panel-tab-side-chat-3");
    ui.click("confirm-ok");
    ui.wait_for_daemon("the typed-in fork deleted", |fake| {
        !fake.has_session("fork-3")
    });
    assert_eq!(ui.fake().prompts("new-1"), 1, "the session took no prompt");
}

/// With Windows' window buttons drawn over the top row's right end, the
/// control at that end still takes clicks: the title bar's panel toggle,
/// then the panel's own.
#[test]
fn windows_buttons_leave_the_top_rows_controls_clickable() {
    let mut ui = Harness::start("windows-chrome", Script::default());
    ui.cx.update(|cx| {
        let chrome = Chrome::windows(cx);
        cx.set_global(chrome);
    });
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("the session and the window buttons", |window, _, _| {
        is_visible(window, "session-title") && is_visible(window, "window-close")
    });
    ui.shot("session");

    ui.toggle_pane("toggle-right-panel");
    ui.act(|window, _| assert!(is_visible(window, "right-panel"), "shown"));
    ui.shot("panel");
    ui.toggle_pane("toggle-right-panel");
    ui.act(|window, _| assert!(!is_visible(window, "right-panel"), "hidden"));
    assert_eq!(ui.state.get(Key::RightPanel).as_deref(), Some("hidden"));
}

/// On macOS the traffic lights take the sidebar's top row, and draw over
/// the app where a click can't reach it: the rail's toggle goes under that
/// row, and still opens the sidebar.
#[test]
fn macs_traffic_lights_leave_the_rails_toggle_clickable() {
    let mut ui = Harness::start("mac-chrome", Script::default());
    ui.cx.update(|cx| cx.set_global(Chrome::Mac));
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.toggle_pane("toggle-sidebar");
    ui.wait_until("the rail", |window, _, _| {
        is_visible(window, "sidebar-rail")
    });
    ui.act(|window, _| {
        let toggle = bounds(window, "toggle-sidebar").expect("the rail's toggle is drawn");
        let lights = window.rem_size() * TOP_ROW_REMS;
        assert!(
            toggle.top() >= lights,
            "{toggle:?} is under the lights' row"
        );
    });
    ui.shot("rail");

    ui.toggle_pane("toggle-sidebar");
    ui.act(|window, _| assert!(!is_visible(window, "sidebar-rail"), "open again"));
    assert_eq!(ui.state.get(Key::SidebarLayout).as_deref(), Some("open"));
    ui.shot("open");
}

/// The + in the right panel's header opens a menu of the surfaces without
/// a tab. Dragging one tab onto another moves it there, and a tab shows ×,
/// in place of its icon, only while hovered.
#[test]
fn the_right_panels_tabs_open_from_a_menu_move_and_close() {
    let mut ui = Harness::start("panel-tabs", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the saved session", |session| {
        session.title() == Some("first")
    });
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "History");

    // + opens a menu over the open surface, not the list in its place.
    ui.click("panel-surfaces");
    ui.shot("menu");
    click_label(&mut ui, "Changes");
    ui.act(|window, _| {
        assert!(is_visible(window, "panel-tab-diff"), "Diff opens as a tab");
        assert!(!is_visible(window, "panel-surface-list"));
        assert!(
            is_visible(window, "panel-surfaces"),
            "Terminal is left to add"
        );
    });
    // Dragging Diff onto History puts it first.
    let (from, to) = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            let from = bounds(window, "panel-tab-diff").expect("the Diff tab");
            let to = bounds(window, "panel-tab-history").expect("the History tab");
            (from.center(), to.center())
        })
        .expect("window is open");
    ui.act(|window, cx| window.drag(from, to, cx));
    ui.wait_until("Diff moved first", |_, cx, app| {
        app.panel_tabs(cx) == [Surface::Diff, Surface::History]
    });
    ui.shot("reordered");
    ui.act(|window, cx| window.hover("panel-tab-diff", cx));
    ui.click("close-panel-tab-diff");
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-diff")));

    // History slid under the pointer; move it off the tabs.
    ui.act(|window, cx| window.hover("toggle-right-panel", cx));
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "close-panel-tab-history"),
            "× waits for a hover"
        );
    });
    ui.act(|window, cx| window.hover("panel-tab-history", cx));
    ui.shot("hover-tab");
    ui.click("close-panel-tab-history");
    ui.act(|window, _| assert!(is_visible(window, "panel-surface-list")));
}

/// The `gh` that serves github.com on this machine, as its fake daemon
/// lists it.
struct StubGh(ListedForge);

impl StubGh {
    /// One signed in to github.com as octocat.
    fn new() -> Self {
        let octocat = GhAccount::new("github.com", "octocat", true, GhAuth::SignedIn);
        Self(gh_forge("github.com", ForgeSource::BuiltIn).with_accounts(vec![octocat]))
    }

    /// Has `fake`, this machine's daemon, list it.
    fn install(&self, fake: &FakeDaemon) {
        fake.set_forges(vec![self.0.clone()]);
    }
}

/// A working `gh` that serves `host`, with no accounts.
fn gh_forge(host: &str, source: ForgeSource) -> ListedForge {
    let kind = ForgeKind::Gh {
        program: Some(HostPath::new("/stub/gh")),
        found_by: Some(GhFoundBy::Path),
    };
    let state = ForgeState::Ready {
        version: Some("2.99.0".to_owned()),
    };
    ListedForge::new(host, "GitHub", kind, source, state)
}

/// The last thing done to a pull request through `fake`, and which one.
fn last_action(fake: &FakeDaemon) -> Option<Acted> {
    fake.pull_request_actions().pop()
}

/// `action`, done to `acme/widgets#12`.
fn acted(action: ForgePullRequestAction) -> Acted {
    Acted {
        pull_request: PullRequestId::new("github.com", "acme", "widgets", 12),
        action,
        seen: None,
    }
}

/// The session on screen.
fn active_key(ui: &mut Harness) -> SessionKey {
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session shows");
        view.read(cx).live().id
    })
}

/// The summary of the branch's PR in `set`.
fn branch_pr(set: &mut SessionPullRequests) -> &mut PullRequestSummary {
    match set.branch.as_mut().map(|branch| &mut branch.lookup) {
        Some(BranchLookup::Found { pull_request }) => pull_request.as_mut(),
        _ => panic!("the branch has a PR"),
    }
}

/// How each `show` the fake daemon got for `session` read, oldest first.
fn shows(ui: &Harness, session: &SessionKey) -> Vec<PullRequestRead> {
    ui.fake().pull_request_shows(&session.id)
}

/// How many `show`s for `session` read GitHub afresh.
fn fresh_shows(fake: &FakeDaemon, session: &SessionKey) -> usize {
    let shows = fake.pull_request_shows(&session.id);
    shows
        .iter()
        .filter(|read| **read == PullRequestRead::Fresh)
        .count()
}

/// The numbers of the PRs the fake daemon links to `session`, in order.
fn linked_numbers(fake: &FakeDaemon, session: &SessionKey) -> Vec<u32> {
    let set = fake.pull_requests(&session.id);
    set.linked.iter().map(|link| link.id.number).collect()
}

/// How far to move the clock at a time for a daemon's status to be asked
/// again: past the app's status poll, whose next timer starts only once the
/// last status answers, which may be after a step.
const UPGRADE_STEP: Duration =
    Duration::from_secs(crate::app::UPGRADE_POLL.as_secs() + rho_ui_core::JobFeed::POLL.as_secs());

/// Lets the clock run until the next list of saved sessions, which waits for
/// the last one to rest, shows `id`.
fn next_list_shows(ui: &mut Harness, id: &'static str) {
    advance_until(ui, Duration::from_secs(1), id, |ui| {
        let mut shows = false;
        ui.act(|window, _| shows = is_visible(window, id));
        shows
    });
}

/// Moves the clock on by `step` at a time until `ready` holds: for a
/// timer that starts as an answer lands, which may still be on its way.
fn advance_until(
    ui: &mut Harness,
    step: Duration,
    what: &str,
    mut ready: impl FnMut(&mut Harness) -> bool,
) {
    ui.poll(
        WAIT,
        what,
        |ui| {
            ui.cx.advance_clock(step);
            ui.frame();
            ready(ui)
        },
        Harness::labels_seen,
    );
}

/// A new session on this machine, its first turn ended, whose branch the
/// daemon then finds PR 12 on, as `open` gives the session it, with `gh`
/// on this machine if given. Returns its key.
fn open_pr_session(
    name: &'static str,
    gh: Option<&StubGh>,
    open: impl FnOnce(&FakeDaemon, &SessionId),
) -> (Harness, SessionKey) {
    open_pr_session_on(name, Script::default(), gh, open)
}

/// [`open_pr_session`], on a daemon that does as `script` says.
fn open_pr_session_on(
    name: &'static str,
    script: Script,
    gh: Option<&StubGh>,
    open: impl FnOnce(&FakeDaemon, &SessionId),
) -> (Harness, SessionKey) {
    let daemon = FakeDaemon::start(script);
    if let Some(gh) = gh {
        gh.install(&daemon);
    }
    open_pr_session_in(name, daemon, open)
}

/// [`open_pr_session`], on `daemon`, for what it must do before a session
/// is followed.
fn open_pr_session_in(
    name: &'static str,
    daemon: FakeDaemon,
    open: impl FnOnce(&FakeDaemon, &SessionId),
) -> (Harness, SessionKey) {
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    let key = active_key(&mut ui);
    open(ui.fake(), &key.id);
    (ui, key)
}

/// Opens the Pull request surface over a session made by
/// [`open_pr_session`], and waits for PR 12 and its checks.
fn open_pr_surface(name: &'static str, gh: Option<&StubGh>) -> (Harness, SessionKey) {
    let pictures = serve_pictures();
    open_pr_surface_with(name, gh, |fake, session| {
        fake.open_pull_request(session, &pictures);
    })
}

/// [`open_pr_surface`], the session given its PR as `open` does.
fn open_pr_surface_with(
    name: &'static str,
    gh: Option<&StubGh>,
    open: impl FnOnce(&FakeDaemon, &SessionId),
) -> (Harness, SessionKey) {
    let (mut ui, key) = open_pr_session(name, gh, open);
    show_branch_pr(&mut ui);
    (ui, key)
}

/// Opens the Pull request surface on the branch's PR 12, and waits for its
/// checks.
fn show_branch_pr(ui: &mut Harness) {
    ui.cx.update(PanelLayout::show);
    ui.wait_for_panel();
    ui.click("open-surface-pull-request");
    ui.wait_until("the branch row", |window, _, _| {
        is_visible(window, "pr-github.com/acme/widgets#12")
    });
    ui.click("pr-github.com/acme/widgets#12");
    ui.wait_until("the PR and its checks", |window, _, _| {
        is_visible(window, "pull-request-check-0")
    });
}

/// Shows the PR's tab `label`.
fn show_pr_tab(ui: &mut Harness, label: &str) {
    let tab = |window: &Window| {
        window
            .find_all_by_role(gpui_kit::Role::Tab)
            .into_iter()
            .find(|tab| tab.visible() && tab.label() == Some(label))
            .map(|tab| tab.bounds().center())
    };
    ui.wait_until(&format!("the tab {label}"), |window, _, _| {
        tab(window).is_some()
    });
    ui.act(|window, cx| {
        let at = tab(window).expect("the tab shows");
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

/// Puts the keyboard in the PR list's search, which shows a frame after the
/// list is drawn longer than its panel.
fn click_pr_search(ui: &mut Harness) {
    ui.frame();
    ui.act(|window, cx| {
        window.simulate_next_frame(cx);
    });
    ui.click("pr-search");
}

/// Picks `label` in the PR's menu.
fn click_pr_menu_item(ui: &mut Harness, label: &str) {
    ui.click("pull-request-more");
    click_menu_item(ui, label);
}

/// The Pull request surface shows the PR the daemon found on the session's
/// branch, with its people's pictures. While it shows, it asks the daemon
/// again every 30 seconds, so the daemon keeps reading it, and nothing
/// while the panel is hidden; a change the daemon reports redraws it at
/// once. A trouble the daemon reports shows over the PR it read last.
#[test]
fn the_pull_request_surface_shows_the_branchs_pr() {
    let (mut ui, key) = open_pr_surface("pull-request", None);
    ui.use_docs_theme();
    // What [`FakeDaemon::open_pull_request`] opened.
    let id = PullRequestId::new("github.com", "acme", "widgets", 12);
    let set = ui.fake().pull_requests(&key.id);
    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        assert_eq!(prs.of(&key), Some(&set), "the daemon's set, whole");
        let shown = Shown {
            session: key.clone(),
            which: Which::Branch,
        };
        assert_eq!(prs.summary(&shown).map(|summary| &summary.id), Some(&id));
        assert!(prs.detail(&key.machine, &id).is_some(), "its detail");
    });
    assert_eq!(
        ui.label("pull-request-title").as_deref(),
        Some("Add widgets")
    );
    // Those who posted show their pictures, fetched from where GitHub
    // serves each.
    ui.wait_until("the authors' pictures", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        let detail = prs.detail(&key.machine, &id).expect("its detail");
        let comments = detail.threads.iter().flat_map(|thread| &thread.comments);
        detail.posts.iter().chain(comments).all(|post| {
            let url = post.avatar_url.as_deref().expect("the author's picture");
            prs.avatar(url).is_some()
        })
    });
    // Its description draws its diagram, as a message does.
    let diagram = SharedString::from(format!(
        "diagram-{}",
        PULL_REQUEST_BODY.find("```mermaid").expect("a diagram")
    ));
    ui.wait_until("the description's diagram", |window, _, _| {
        is_visible(window, diagram.clone())
    });
    ui.act(|window, _| {
        let column = window.find("pull-request-body").bounds();
        let shown = window.within(diagram.clone()).find("picture").bounds();
        assert!(
            shown.size.height > px(0.)
                && shown.left() >= column.left()
                && shown.right() <= column.right(),
            "the diagram fits the surface {column:?}: {shown:?}"
        );
    });
    ui.shot("pr");

    // On screen, it asks again within the daemon's 30 seconds.
    let asked = shows(&ui, &key).len();
    ui.cx.advance_clock(Duration::from_secs(30));
    ui.wait_for_daemon("the next show", |fake| {
        fake.pull_request_shows(&key.id).len() > asked
    });
    assert_eq!(shows(&ui, &key).last(), Some(&PullRequestRead::Cached));

    ui.toggle_panel_key();
    let asked = shows(&ui, &key).len();
    ui.cx.advance_clock(Duration::from_secs(120));
    ui.frame();
    assert_eq!(shows(&ui, &key).len(), asked, "a hidden panel asks nothing");
    ui.toggle_panel_key();
    ui.wait_for_daemon("a show as the panel shows", |fake| {
        fake.pull_request_shows(&key.id).len() > asked
    });

    // A change the daemon reports redraws the PR with no wait.
    ui.fake().edit_pull_requests(&key.id, |set| {
        "Add widgets, renamed".clone_into(&mut branch_pr(set).title);
    });
    ui.wait_until("the new title", |window, _, _| {
        window
            .try_find("pull-request-title")
            .is_some_and(|title| title.label() == Some("Add widgets, renamed"))
    });

    // The daemon paused its reads: it says so over the PR it read last.
    ui.fake().edit_pull_requests(&key.id, |set| {
        let branch = set.branch.as_mut().expect("the branch");
        branch.trouble = Some(PullRequestTrouble::Paused {
            host: "github.com".to_owned(),
            remaining: 10,
            floor: 50,
            // 2099-01-01.
            resets_at: 4_070_908_800,
        });
    });
    ui.wait_until("the pause", |window, _, _| {
        is_visible(window, "pull-request-trouble") && is_visible(window, "pull-request-title")
    });
    ui.shot("paused");
}

/// A PR's images show in its description and comments, fetched from
/// where their addresses say, each once: a Markdown screenshot scaled to
/// the surface's measure, and an `<img>` upload at the width its tag
/// says. One that doesn't load says so in its place, with its address. A
/// click opens one in the lightbox.
#[test]
fn a_pull_requests_images_show_and_open_in_the_lightbox() {
    let pictures = picture::test::serve();
    let (mut ui, key) = open_pr_surface_with("pull-request-images", None, |fake, session| {
        fake.open_pull_request_with_images(session, &pictures.address);
    });
    let id = PullRequestId::new("github.com", "acme", "widgets", 12);
    let body = ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        prs.detail(&key.machine, &id)
            .expect("its detail")
            .body
            .clone()
    });
    // Each picture's row is named for where its paragraph or tag starts.
    let row = |starts: &str| -> SharedString {
        let start = body.find(starts).expect("the description holds it");
        format!("image-{start}-0").into()
    };
    let (widget, icon, missing) = (row("![The widget"), row("<img"), row("![A missing"));
    let tracker = row("![A tracker");
    // The comment's image is the description's icon.
    let post = SharedString::from("pull-request-post-c1");
    // Whether each `(within, element)` is drawn.
    let drawn = |ui: &mut Harness, wanted: &[(&SharedString, &'static str)]| {
        ui.frame();
        ui.cx
            .update_window(ui.window, |_, window, _| {
                wanted
                    .iter()
                    .all(|(within, id)| window.within((*within).clone()).try_find(*id).is_some())
            })
            .expect("window is open")
    };
    let wanted = [
        (&widget, "picture"),
        (&icon, "picture"),
        // With its address, as a link, to try again.
        (&missing, "picture-link"),
        (&missing, "picture-retry"),
        // On a host rho doesn't fetch from: a link alone.
        (&tracker, "picture-link"),
    ];
    ui.poll(
        WAIT,
        "the description's images",
        |ui| drawn(ui, &wanted),
        Harness::labels_seen,
    );
    ui.act(|window, _| {
        assert!(window
            .within(tracker.clone())
            .try_find("picture-retry")
            .is_none());
        let column = window.find(widget.clone()).bounds();
        let shown = window.within(widget.clone()).find("picture").bounds();
        assert!(
            shown.size.width < px(1200.)
                && (shown.size.width - column.size.width).abs() < px(1.)
                && (shown.size.width - shown.size.height * 2.).abs() < px(2.),
            "the screenshot is scaled to the surface's measure {column:?}: {shown:?}"
        );
        let shown = window.within(icon.clone()).find("picture").bounds();
        assert!(
            (shown.size.width - px(160.)).abs() < px(1.)
                && (shown.size.height - px(160.)).abs() < px(1.),
            "the upload shows at its tag's width: {shown:?}"
        );
    });
    // Each fetched once.
    let fetched = |path: &str| {
        let requests = pictures.requests();
        requests.iter().filter(|asked| *asked == path).count()
    };
    let paths = ["/widget-1200x600.png", "/icon-320x320.png", "/gone.png"];
    assert_eq!(paths.map(fetched), [1; 3]);
    ui.shot("images");

    ui.act(|window, cx| window.within(widget.clone()).click("picture", cx));
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-picture")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.act(|window, _| {
        let shown = window.find("lightbox-picture").bounds().size;
        assert!(
            shown.width > px(600.) && (shown.width - shown.height * 2.).abs() < px(2.),
            "the screenshot, larger: {shown:?}"
        );
    });
    ui.shot("lightbox");
    ui.act(|window, cx| window.press("escape", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.act(|window, cx| {
        let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-360.)));
        window.scroll("pull-request-body", down, cx);
    });
    ui.shot("missing");

    // Its address opens as a link in the text does.
    ui.act(|window, cx| window.within(missing.clone()).click("picture-link", cx));
    let page = crate::desktop::Handed::Page(format!("{}/gone.png", pictures.address));
    assert_eq!(ui.handed.borrow().last(), Some(&page));

    show_pr_tab(&mut ui, "Conversation");
    ui.poll(
        WAIT,
        "the comment's image",
        |ui| drawn(ui, &[(&post, "picture")]),
        Harness::labels_seen,
    );
}

/// A row marks its session's PR while its checks fail, for a session
/// rho-ui lists but doesn't follow, so no event tells of it: listing
/// finds it, and listing again within a minute finds its change. Once
/// its agent watches the PR, the row says so, as the session will wake by
/// itself. A settled session, which no row lists, has its PR listed once
/// it is on screen.
#[test]
fn a_sidebar_row_marks_its_pr() {
    let daemon = FakeDaemon::start(Script::default());
    let (old, settled) = (SessionKey::local("old"), SessionKey::local("s1"));
    let pictures = serve_pictures();
    daemon.open_pull_request(&old.id, &pictures);
    daemon.edit_pull_requests(&old.id, |set| {
        branch_pr(set).rollup = PullRequestRollup::Passing;
        let agent = PullRequestLinkOrigin::Agent;
        let mut failing = linked_pr("github.com", 13, "Old widgets", agent);
        failing.summary.as_mut().expect("read").rollup = PullRequestRollup::Failing;
        set.linked = vec![failing, linked_pr("github.com", 14, "New widgets", agent)];
    });
    daemon.open_pull_request(&settled.id, &pictures);
    keep(&daemon, &["old"]);
    let mut ui = Harness::open(
        "pull-request-row",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    let mark = SharedString::from(format!("session-{old}-pr"));
    ui.wait_until("the row's PR", |window, _, _| {
        is_visible(window, mark.clone())
    });
    assert_eq!(
        ui.label(mark.clone()).as_deref(),
        Some("#13, checks failing")
    );
    assert_eq!(
        shows(&ui, &old),
        Vec::<PullRequestRead>::new(),
        "a list found it, not a show"
    );
    ui.shot("mark");

    let lists = ui.fake().pull_request_lists();
    ui.fake().edit_pull_requests(&old.id, |set| {
        set.linked[0].summary.as_mut().expect("read").rollup = PullRequestRollup::Passing;
    });
    advance_until(
        &mut ui,
        Duration::from_secs(60),
        "the checks passing",
        |ui| ui.label(mark.clone()).is_none(),
    );
    assert!(ui.fake().pull_request_lists() > lists);

    // Each agent watches its PR, which links it.
    let watch = |set: &mut SessionPullRequests| {
        let pr = branch_pr(set).clone();
        let mut link = LinkedPullRequest::new(
            pr.id.clone(),
            pr.url.clone(),
            PullRequestLinkOrigin::Agent,
            1_767_312_100,
        );
        link.watched = true;
        link.summary = Some(pr);
        set.linked.push(link);
    };
    ui.fake().edit_pull_requests(&old.id, watch);
    ui.fake().edit_pull_requests(&settled.id, watch);
    let status = SharedString::from(format!("session-{old}-status"));
    advance_until(&mut ui, Duration::from_secs(60), "the row's watch", |ui| {
        ui.label(status.clone()).as_deref() == Some("Watching")
    });
    ui.shot("watching");

    ui.cx.update(|cx| {
        let prs = ui.app.read(cx).pull_requests().read(cx);
        assert!(!prs.watching().contains(&settled));
    });
    ui.click("toggle-settled");
    let row = SharedString::from(format!("session-{settled}"));
    ui.wait_until("the settled session", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row, cx));
    ui.wait_until("the settled session's watch", |_, cx, app| {
        app.pull_requests().read(cx).watching().contains(&settled)
    });
}

/// A PR linked to the session by `origin`, read as open with passing
/// checks, titled `title`, at `host`.
fn linked_pr(
    host: &str,
    number: u32,
    title: &str,
    origin: PullRequestLinkOrigin,
) -> LinkedPullRequest {
    let id = PullRequestId::new(host, "acme", "widgets", number);
    let url = format!("https://{host}/acme/widgets/pull/{number}");
    let mut link = LinkedPullRequest::new(id.clone(), url.clone(), origin, 1_767_312_100);
    link.summary = Some(PullRequestSummary::new(
        id,
        title,
        url,
        PullRequestState::Open,
        PullRequestRollup::Passing,
        "def",
        "2026-11-16T00:00:00Z",
    ));
    link
}

/// What the Pull request tab says, as `#12`.
fn pr_tab_label(ui: &mut Harness) -> Option<String> {
    ui.label("panel-tab-pull-request")
}

/// Whether the Pull request surface shows the PR titled `title`.
fn shows_pr(window: &Window, title: &str) -> bool {
    window
        .try_find("pull-request-title")
        .is_some_and(|shown| shown.label() == Some(title))
}

/// Links go to the daemon, and the one Pull request tab follows them: what
/// names no PR shows the daemon's refusal; a PR linked by hand shows at
/// once, in that tab; Back returns to the session's PRs, the
/// agent's too, which never takes the tab from the one shown; Unlink
/// unlinks only the one shown.
#[test]
fn pull_requests_link_by_hand() {
    let (mut ui, key) = open_pr_surface("pull-request-link", None);
    let link = |ui: &mut Harness, text: &str| {
        click_pr_menu_item(ui, "Link another pull request");
        ui.act(|window, cx| {
            window.press("secondary-a", cx);
            window.input(text, cx);
            window.press("enter", cx);
        });
    };
    let linked = |ui: &Harness| linked_numbers(ui.fake(), &key);
    link(&mut ui, "widgets");
    ui.wait_until("why that's no PR", |window, _, _| {
        is_visible(window, "pull-request-link-error")
    });
    assert_eq!(linked(&ui), Vec::<u32>::new());
    ui.shot("form");
    ui.act(|window, cx| window.press("secondary-a", cx));

    // The branch's own PR, linked, is still the branch's: there is nothing
    // to switch to.
    link(&mut ui, "acme/widgets#12");
    ui.wait_until("the form closed", |window, _, _| {
        !is_visible(window, "pull-request-link-input")
    });
    assert_eq!(linked(&ui), [12]);

    link(&mut ui, "#13");
    ui.wait_until("#13 in the same tab", |window, _, _| {
        window
            .try_find("panel-tab-pull-request")
            .is_some_and(|tab| tab.label() == Some("#13"))
    });
    assert_eq!(linked(&ui), [12, 13]);
    let tabs = ui.cx.update(|cx| ui.app.read(cx).panel_tabs(cx));
    assert_eq!(tabs, [Surface::PullRequest], "one tab for every PR");

    // The agent links and watches a PR: it joins the overview, and the tab
    // stays on the PR the user chose.
    let mut agents = linked_pr(
        "github.com",
        14,
        "Agent's widgets",
        PullRequestLinkOrigin::Agent,
    );
    agents.watched = true;
    let id = agents.id.clone();
    ui.fake()
        .edit_pull_requests(&key.id, |set| set.linked.push(agents));
    ui.wait_until("the agent's link", |_, cx, app| {
        let prs = app.pull_requests().read(cx);
        prs.of(&key).is_some_and(|set| set.link(&id).is_some())
    });
    assert_eq!(pr_tab_label(&mut ui).as_deref(), Some("#13"));
    ui.click("pr-back");
    ui.click("pr-github.com/acme/widgets#14");
    ui.wait_until("the agent's PR", |window, _, _| {
        shows_pr(window, "Agent's widgets")
    });
    assert_eq!(pr_tab_label(&mut ui).as_deref(), Some("#14"));
    ui.shot("watched");

    click_pr_menu_item(&mut ui, "Unlink and end the agent's watch");
    ui.wait_until("the remaining PRs", |window, _, _| {
        is_visible(window, "pr-github.com/acme/widgets#12")
            && !is_visible(window, "pr-github.com/acme/widgets#14")
    });
    assert_eq!(linked(&ui), [12, 13]);
}

/// Closing the overview of linked PRs leaves both links in place.
#[test]
fn closing_the_overview_keeps_the_sessions_links() {
    let mut ui = Harness::start_with("pull-request-no-branch-pr", Script::default(), &["s1"]);
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the turn to end", |session| {
        session.state() == &RunState::Idle
    });
    let key = active_key(&mut ui);
    // Its workspace is in no git repository: its branch has no PR.
    ui.fake().edit_pull_requests(&key.id, |set| {
        let agent = PullRequestLinkOrigin::Agent;
        set.linked
            .push(linked_pr("github.com", 13, "Old widgets", agent));
        set.linked
            .push(linked_pr("github.com", 14, "New widgets", agent));
    });

    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
    ui.wait_until("both links", |window, _, _| {
        is_visible(window, "pr-github.com/acme/widgets#14")
    });
    ui.click("pr-github.com/acme/widgets#13");
    ui.wait_until("the other PR", |window, _, _| {
        shows_pr(window, "Old widgets")
    });

    ui.act(|window, cx| window.hover("panel-tab-pull-request", cx));
    ui.click("close-panel-tab-pull-request");
    ui.wait_until("the tab closed", |window, _, _| {
        !is_visible(window, "panel-tab-pull-request")
    });
    assert_eq!(linked_numbers(ui.fake(), &key), [13, 14]);
}

/// An unlink the daemon refuses shows why on the surface, which stays on
/// the PR: Unlink never fails silently.
#[test]
fn a_refused_unlink_shows_on_its_pr() {
    let (mut ui, key) = open_pr_surface("pull-request-unlink-refused", None);
    // A link on a host the daemon refuses can't be unlinked.
    let elsewhere = linked_pr(
        "ghe.acme.com",
        15,
        "Widgets elsewhere",
        PullRequestLinkOrigin::User,
    );
    ui.fake()
        .edit_pull_requests(&key.id, |set| set.linked.push(elsewhere));
    ui.click("pr-back");
    ui.wait_until("the enterprise PR", |window, _, _| {
        is_visible(window, "pr-ghe.acme.com/acme/widgets#15")
    });
    ui.click("pr-ghe.acme.com/acme/widgets#15");
    ui.wait_until("its PR", |window, _, _| {
        shows_pr(window, "Widgets elsewhere")
    });
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-trouble")));
    click_pr_menu_item(&mut ui, "Unlink");
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "pull-request-trouble")
    });
    ui.act(|window, _| assert!(shows_pr(window, "Widgets elsewhere")));
    assert_eq!(linked_numbers(ui.fake(), &key), [15]);
}

/// Two sessions on one branch each have a Pull request tab of the same PR;
/// switching between them, either way, leaves the daemon asked about the
/// one on screen and not the other, whatever order the panel tells their
/// surfaces in.
#[test]
fn sessions_on_one_branch_each_watch_their_pr() {
    let (mut ui, first) = open_pr_surface("pull-request-two-sessions", None);
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the second session's turn to end", |session| {
        session.state() == &RunState::Idle
    });
    let second = active_key(&mut ui);
    assert_ne!(first, second);
    ui.fake().open_pull_request(&second.id, &serve_pictures());
    show_branch_pr(&mut ui);
    // Off screen, each waits on its process there.
    ui.open_working();
    for (session, other) in [(&first, &second), (&second, &first), (&first, &second)] {
        let asked = shows(&ui, session).len();
        let row = SharedString::from(format!("session-{session}"));
        ui.act(|window, cx| window.click(row, cx));
        ui.wait_for_daemon("a show for the session on screen", |fake| {
            fake.pull_request_shows(&session.id).len() > asked
        });
        ui.wait_until("its PR on screen", |window, _, _| {
            is_visible(window, "pull-request-check-0")
        });
        assert_eq!(&active_key(&mut ui), session);

        let (asked, hidden) = (shows(&ui, session).len(), shows(&ui, other).len());
        advance_until(&mut ui, Duration::from_secs(30), "the show renewed", |ui| {
            shows(ui, session).len() > asked
        });
        assert_eq!(
            shows(&ui, other).len(),
            hidden,
            "the session off screen is not asked about"
        );
    }
}

/// The PR's conversation: its comments and reviews, and its threads on the
/// code, a line each until clicked, the resolved ones in one line. What was
/// opened and typed stays while the daemon looks for the PR again; and a
/// comment posted through the session machine's daemon, which is
/// then asked to read the PR afresh.
#[test]
fn a_pull_request_conversation_takes_a_comment() {
    let gh = StubGh::new();
    let (mut ui, key) = open_pr_surface("pull-request-conversation", Some(&gh));
    ui.click("pull-request-open-threads");
    ui.wait_until("the approval", |window, _, _| {
        is_visible(window, "pull-request-post-r1")
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "pull-request-thread-t1"));
        assert!(!is_visible(window, "pull-request-post-t1"));
        assert!(!is_visible(window, "pull-request-thread-t2"));
    });
    let to_the_end = |window: &mut Window, cx: &mut App| {
        let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.)));
        window.scroll("pull-request-body", down, cx);
    };
    ui.click("pull-request-resolved");
    ui.click("pull-request-thread-t2");
    ui.act(|window, _| assert!(is_visible(window, "pull-request-post-t2")));

    ui.act(to_the_end);
    ui.click("pull-request-comment-box");
    ui.act(|window, cx| window.input("Thanks!", cx));
    ui.shot("written");
    let branch = ui.fake().pull_requests(&key.id).branch;
    ui.fake().edit_pull_requests(&key.id, |set| {
        set.branch.as_mut().unwrap().lookup = BranchLookup::Looking;
    });
    ui.wait_until("rediscovering the branch", |window, _, _| {
        !is_visible(window, "pull-request-title")
    });
    ui.fake()
        .edit_pull_requests(&key.id, |set| set.branch = branch);
    ui.wait_until("the same PR", |window, _, _| {
        shows_pr(window, "Add widgets")
    });
    // Its title comes back before its details, whose page is the one to
    // scroll.
    ui.poll(
        WAIT,
        "the end of its page",
        |ui| {
            ui.act(to_the_end);
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    is_visible(window, "pull-request-comment")
                })
                .expect("window is open")
        },
        Harness::labels_seen,
    );
    ui.act(|window, _| assert!(window.try_find("pull-request-post-t2").is_some()));
    let fresh = fresh_shows(ui.fake(), &key);
    ui.click("pull-request-comment");
    ui.wait_for_daemon("the comment", |fake| last_action(fake).is_some());
    assert_eq!(
        last_action(ui.fake()),
        Some(acted(ForgePullRequestAction::Comment {
            body: "Thanks!".to_owned()
        }))
    );
    ui.wait_for_daemon("a fresh show after the comment", |fake| {
        fresh_shows(fake, &key) > fresh
    });
}

/// An open PR whose checks failed doesn't offer to merge, but its menu does,
/// in the ways its repository allows. Once confirmed, it merges, guarded by
/// the head shown; then the daemon is asked to read it afresh, and Merge
/// takes no click until that read lands. Once its checks passed, the page
/// offers it.
#[test]
fn a_pull_request_merges_once_confirmed() {
    let gh = StubGh::new();
    let (mut ui, key) = open_pr_surface("pull-request-merge", Some(&gh));
    ui.act(|window, _| assert!(!is_visible(window, "pull-request-merge")));
    ui.shot("open");
    // The confirmation is Overview's, wherever it is asked for.
    show_pr_tab(&mut ui, "Conversation");
    click_pr_menu_item(&mut ui, "Squash and merge");
    ui.wait_until("the confirmation", |window, _, _| {
        is_visible(window, "pull-request-merge-confirm")
    });
    assert_eq!(last_action(ui.fake()), None, "one click merges nothing");
    ui.shot("confirm");
    let fresh = fresh_shows(ui.fake(), &key);
    ui.fake().hold(Answers::PullRequestShows);
    ui.click("pull-request-merge-confirm");
    ui.wait_for_daemon("the merge", |fake| last_action(fake).is_some());
    assert_eq!(
        last_action(ui.fake()),
        Some(acted(ForgePullRequestAction::Merge {
            method: PullRequestMergeMethod::Squash,
            head_oid: WIDGETS_HEAD.to_owned()
        }))
    );
    ui.wait_for_daemon("a fresh show after the merge", |fake| {
        fresh_shows(fake, &key) > fresh
    });
    ui.settle();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "pull-request-merge") && !is_usable(window, "pull-request-merge")
        );
    });
    ui.shot("merging");
    // The fake's PR stays open, as one in a merge queue does.
    ui.fake().release(Answers::PullRequestShows);
    ui.wait_until("nothing to do next", |window, _, _| {
        !is_visible(window, "pull-request-merge")
    });
    ui.fake().edit_pull_requests(&key.id, |set| {
        let pr = branch_pr(set);
        pr.rollup = PullRequestRollup::Passing;
        pr.mergeable = Some(PullRequestMergeable::Clean);
        pr.review = Some(PullRequestReview::Approved);
    });
    ui.wait_until("Merge", |window, _, _| {
        is_usable(window, "pull-request-merge")
    });
}

/// A turn's end has the daemon read the PR on screen afresh, but doesn't
/// list the machine's forges, which would run each one's program after
/// every turn; Refresh lists them again, as the user may have just signed
/// in to one.
#[test]
fn a_turn_end_reads_the_pr_afresh_and_refresh_lists_forges() {
    let (mut ui, key) = open_pr_surface("pull-request-forges-listed", None);
    let listed = |cx: &App, app: &RhoApp| {
        let forges = app.forges().read(cx);
        matches!(forges.listing(&key.machine), Some(Listing::Listed(_)))
            && !forges.is_listing(&key.machine)
    };
    ui.wait_until("the forges listed", |_, cx, app| listed(cx, app));
    let lists = ui.fake().forge_lists();

    let fresh = fresh_shows(ui.fake(), &key);
    ui.send("background");
    ui.wait_for_daemon("a fresh show after the turn", |fake| {
        fresh_shows(fake, &key) > fresh
    });

    click_pr_menu_item(&mut ui, "Refresh");
    ui.wait_for_daemon("the forges listed again", |fake| fake.forge_lists() > lists);
    ui.wait_until("their answer", |_, cx, app| listed(cx, app));
    assert_eq!(
        ui.fake().forge_lists(),
        lists + 1,
        "only Refresh listed them again"
    );
}

/// A daemon from before pull requests is asked once a connection: its
/// rows have no marks and its panel says to update rho, and it is asked
/// again only once it reconnects.
#[test]
fn an_older_daemon_serves_no_pull_requests() {
    let script = Script {
        pull_requests: PullRequestMethods::Unserved,
        ..Script::default()
    };
    let mut ui = Harness::start("pull-request-unserved", script);
    let local = MachineId::local();
    ui.wait_until("the daemon's refusal", |_, cx, app| {
        app.pull_requests().read(cx).serving(&local) == Some(Serving::Unserved)
    });
    assert_eq!(ui.fake().pull_request_lists(), 1);

    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.click("session-local-old");
    ui.wait_for_session("old", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-pull-request");
    ui.wait_until("the advice to update rho", |window, _, _| {
        is_visible(window, "pull-request-unserved")
    });
    ui.act(|window, _| assert!(!is_visible(window, "session-local-old-pr")));
    ui.shot("panel");

    ui.cx.advance_clock(Duration::from_mins(3));
    ui.frame();
    let old = SessionKey::local("old");
    assert_eq!(ui.fake().pull_request_lists(), 1, "asked once");
    assert_eq!(
        shows(&ui, &old),
        Vec::<PullRequestRead>::new(),
        "and never to show"
    );

    ui.fake().restart();
    ui.wait_for_daemon("a list on the next connection", |fake| {
        fake.pull_request_lists() == 2
    });
}

/// The Diff surface shows the uncommitted changes where the session on
/// screen works, read through its machine's daemon, and reads them again
/// when the session's turn ends; past 8 MiB it shows the whole files that
/// fit, and says so.
#[test]
fn the_diff_surface_follows_the_sessions_changes() {
    let repo = tempfile::tempdir().unwrap();
    let repo = rho_ui_core::platform::canonicalize(repo.path()).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&repo)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "x"]);
    // A line longer than the panel, which wraps in the screenshot.
    let long = "two words a line, ".repeat(8);
    std::fs::write(repo.join("a.txt"), format!("one\n{long}\n")).unwrap();

    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "diff",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(repo.clone())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    // The turn ends with its process running, which saves the session.
    ui.send("background");
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-diff");
    ui.wait_until("the session's change", |window, cx, app| {
        app.diff_paths(cx) == Some(vec!["a.txt".to_owned()]) && is_visible(window, "diff-summary")
    });
    ui.shot("changes");

    std::fs::write(repo.join("new.txt"), "new\n").unwrap();
    ui.send("background");
    ui.wait_until("the file the turn added", |_, cx, app| {
        app.diff_paths(cx) == Some(vec!["a.txt".to_owned(), "new.txt".to_owned()])
    });

    // Past 8 MiB, the whole files that fit, and the summary says so: an
    // untracked file over it is listed before `new.txt`, which goes too.
    std::fs::write(repo.join("big.txt"), "a line of text\n".repeat(600_000)).unwrap();
    ui.send("background");
    ui.wait_until("the diff cut at 8 MiB", |window, cx, app| {
        app.diff_paths(cx) == Some(vec!["a.txt".to_owned()])
            && label_of(window, "diff-summary").as_deref()
                == Some("The first 1 file changed: the diff stops at 8 MiB")
    });
}

/// The Files surface lists the session's folder as a tree: a click opens a
/// folder, and a click on a file shows its text. A turn that ends reads the
/// open file again. A second click switches previews without closing the tree.
#[test]
fn the_files_surface_opens_the_sessions_files() {
    let repo = tempfile::tempdir().unwrap();
    let repo = rho_ui_core::platform::canonicalize(repo.path()).unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::create_dir(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(repo.join("README.md"), "# Hi\n").unwrap();

    std::fs::write(
        repo.join("logo.png"),
        include_bytes!("../../../assets/rho-light.png"),
    )
    .unwrap();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "files",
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
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-files");
    ui.wait_until("the folder's files", |window, _, _| {
        is_visible(window, "files-entry-src") && is_visible(window, "files-entry-README.md")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "files-entry-src/main.rs"),
            "folders start shut"
        );
    });
    ui.click("files-entry-src");
    ui.wait_until("the folder open", |window, _, _| {
        is_visible(window, "files-entry-src/main.rs")
    });
    ui.shot("tree");

    ui.click("files-entry-src/main.rs");
    ui.wait_until("the file's text", |_, cx, app| {
        app.open_file(cx) == Some(("src/main.rs".to_owned(), "fn main() {}\n".to_owned()))
    });
    ui.shot("file");

    let edited = "fn main() {\n    println!(\"hi\");\n}\n";
    std::fs::write(repo.join("src/main.rs"), edited).unwrap();
    // The turn ends with its process running, which saves the session.
    ui.send("background");
    ui.wait_until("the file as the turn left it", |_, cx, app| {
        app.open_file(cx) == Some(("src/main.rs".to_owned(), edited.to_owned()))
    });

    ui.click("files-entry-README.md");
    ui.wait_until("rendered Markdown below the tree", |window, _, _| {
        is_visible(window, "files-markdown") && is_visible(window, "files-entry-src/main.rs")
    });
    ui.shot("markdown");
    ui.click("files-toggle-source");
    ui.wait_until("Markdown source", |window, cx, app| {
        !is_visible(window, "files-markdown")
            && app.open_file(cx) == Some(("README.md".to_owned(), "# Hi\n".to_owned()))
    });
    ui.click("files-entry-logo.png");
    ui.wait_until("the logo", |window, _, _| is_visible(window, "files-image"));
    ui.shot("image");
    ui.click("files-close");
    ui.act(|window, _| {
        assert!(
            is_visible(window, "files-entry-src/main.rs"),
            "the folder stays open"
        );
    });
}

/// A machine whose rho is older than 3.11 has no host calls, so the Files
/// surface says which rho it needs in place of the files.
#[test]
fn files_need_rho_3_11() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("README.md"), "# Hi\n").unwrap();
    let daemon = FakeDaemon::start(Script {
        host: HostMethods::Missing,
        ..Script::default()
    });
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open_with(
        "files-older-rho",
        daemon.target(),
        Some(daemon),
        Machines {
            dir: Some(LaunchDir::Given(folder.path().to_path_buf())),
            ..Machines::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |_| true);
    ui.toggle_panel_key();
    ui.click("open-surface-files");
    ui.wait_until("rho 3.11 asked for", |window, cx, app| {
        let label = app.machine_list().read(cx).label(&MachineId::local());
        matches!(
            app.files_failure(cx),
            Some(ReadError::NoHost(NoHost::Older { machine, version, .. }))
                if machine == label && version == OLDER_RHO
        ) && is_visible(window, "files-refresh")
            && !is_visible(window, "files-entry-README.md")
    });
    ui.shot("files");
}

/// A machine whose rho serves host calls but runs no terminal (3.11) says
/// which rho the terminal needs in its place, and starts no shell.
#[test]
fn the_terminal_needs_rho_3_12() {
    let mut ui = Harness::start(
        "terminal-older-rho",
        Script {
            host: HostMethods::NoShell,
            ..Script::default()
        },
    );
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_for_session("the session", |session| session.state() == &RunState::Idle);
    ui.toggle_panel_key();
    ui.click("open-surface-terminal");
    ui.wait_until("rho 3.12 asked for", |window, cx, app| {
        matches!(
            app.no_shell(&MachineId::local(), cx),
            Some(NoHost::Older { version, needs, .. })
                if version == RHO_WITHOUT_SHELL && needs == SHELL_RHO
        ) && is_visible(window, "terminal-error")
            && !is_visible(window, "terminal")
    });
    assert_eq!(ui.daemon.as_ref().map(FakeDaemon::running_shells), Some(0));
    ui.shot("notice");
}

/// The Terminal surface runs a shell in the session's folder: what the
/// keyboard types reaches it once, what it prints shows, and the app's own
/// shortcuts that the shell uses go to the shell. A drag or a double click
/// selects what the copy key copies and a middle click pastes; an input
/// method's composing stays out of the shell until it commits; and a
/// program that asks for the mouse gets a click as an escape sequence.
#[test]
#[cfg_attr(windows, ignore = "scripts the POSIX sh test shell's output")]
fn the_terminal_surface_runs_a_shell() {
    let mut ui = Harness::with_terminal("terminal");
    ui.act(|window, cx| {
        for key in ["e", "c", "h", "o", "space", "r", "h", "o", "enter"] {
            window.press(key, cx);
        }
    });
    // The pseudo-terminal echoes a key as it arrives, not when the shell
    // reads it: a Ctrl+B typed before the echo's output and the next prompt
    // would print its `^B` ahead of them.
    ui.wait_for_terminal("the shell's echo and its next prompt", |lines| {
        lines.windows(2).any(|pair| pair == ["rho", "$"])
    });
    // Readline's back-a-character, not the sidebar.
    ui.act(|window, cx| window.press("ctrl-b", cx));
    ui.wait_for_terminal("the shell's Ctrl+B", |lines| {
        lines.iter().any(|line| line == "$ ^B")
    });
    assert_ne!(
        ui.state.get(Key::SidebarLayout).as_deref(),
        Some("collapsed"),
        "Ctrl+B went to the shell"
    );
    ui.shot("echo");

    // Drag across the echo's output, from the left of its first cell to
    // the right of its third.
    let (_, first) = ui.terminal_cell("rho", 0);
    let (_, third) = ui.terminal_cell("rho", 2);
    let from = first.left_center() + gpui_kit::point(px(1.), px(0.));
    let to = third.right_center() - gpui_kit::point(px(1.), px(0.));
    ui.act(|window, cx| window.drag(from, to, cx));
    ui.shot("selected");
    assert_eq!(ui.copy_from_terminal().as_deref(), Some("rho"));
    #[cfg(target_os = "linux")]
    assert_eq!(
        ui.cx
            .update(|cx| cx.read_from_primary())
            .and_then(|item| item.text())
            .as_deref(),
        Some("rho"),
        "a selection goes to the primary selection"
    );
    // A middle click pastes it at the prompt. macOS has no primary
    // selection.
    #[cfg(target_os = "linux")]
    {
        let middle = ClickOptions::new().with_button(MouseButton::Middle);
        ui.click_terminal(first.center(), middle);
        ui.wait_for_terminal("the middle click's paste", |lines| {
            lines.iter().any(|line| line == "$ ^Brho")
        });
    }

    // A double click selects the word under it.
    let (_, echo) = ui.terminal_cell("$ echo rho", 3);
    ui.click_terminal(echo.center(), ClickOptions::new().with_count(2));
    assert_eq!(ui.copy_from_terminal().as_deref(), Some("echo"));

    // A dead key's accent, which the platform composes without an input
    // method, gives way to the letter a keystroke then types.
    ui.input_method(|input, cx| input.compose_text(None, "´", None, cx));
    ui.act(|window, cx| window.press("é", cx));
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method path isn't general over TestInput's lifetime"
    )]
    let marked = ui.input_method(|input, cx| input.marked_text_range(cx));
    assert_eq!(marked, None, "the accent is gone");

    // An input method composes, then commits a command that turns on the
    // mouse for the program it runs, `cat`. Ctrl+U first: the line still
    // holds the Ctrl+B, any pasted rho and the é from above.
    ui.act(|window, cx| window.press("ctrl-u", cx));
    ui.input_method(|input, cx| input.compose_text(None, "pr", None, cx));
    ui.shot("composing");
    let command = r"printf '\033[?1000hready\n'; cat -v";
    ui.input_method(|input, cx| input.commit_text(command, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_terminal("the command the input method committed", |lines| {
        lines.iter().any(|line| line == "ready")
    });

    // A click reaches `cat` as a press and a release at its cell, which the
    // terminal echoes as typed: X10's `ESC [ M`, then the button, column
    // and row, each plus 32 and counted from 1.
    let column = 4;
    let (row, target) = ui.terminal_cell("ready", column);
    ui.click_terminal(target.center(), ClickOptions::new());
    let at = |n: usize| char::from(u8::try_from(33 + n).expect("a small grid"));
    let report = format!(
        "^[[M {x}{y}^[[M#{x}{y}",
        x = at(usize::from(column)),
        y = at(row)
    );
    ui.wait_for_terminal("the click's report", |lines| lines.contains(&report));
    ui.shot("mouse");
}

/// A selection dragged past the terminal's top or bottom scrolls and
/// selects on while the pointer rests there.
#[test]
#[cfg_attr(windows, ignore = "scripts the POSIX sh test shell's output")]
fn a_terminal_selection_scrolls_past_its_edges() {
    let mut ui = Harness::with_terminal("terminal-autoscroll");
    ui.input_method(|input, cx| input.commit_text("seq 200", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_terminal("the numbers", |lines| {
        lines.iter().any(|line| line == "200")
    });
    let numbers = |ui: &mut Harness| -> Vec<u32> {
        let lines = ui.terminal_lines();
        lines.iter().filter_map(|line| line.parse().ok()).collect()
    };
    let copied_numbers = |ui: &mut Harness| -> Vec<u32> {
        let copied = ui.copy_from_terminal().expect("the drag selected");
        copied
            .lines()
            .filter_map(|line| line.parse().ok())
            .collect()
    };
    // Presses at the left of `number`'s line, drags to `to`, and holds the
    // button there for ten ticks of the frames a shown terminal draws.
    let drag_and_hold = |ui: &mut Harness, number: u32, to: Pixels| {
        let (_, cell) = ui.terminal_cell(&number.to_string(), 0);
        let from = cell.left_center() + gpui_kit::point(px(1.), px(0.));
        let to = gpui_kit::point(from.x, to);
        ui.act(|window, cx| {
            window.pointer_down(from, MouseButton::Left, cx);
            window.pointer_move(to, Some(MouseButton::Left), cx);
        });
        for _ in 0..10 {
            ui.cx.advance_clock(Duration::from_millis(15));
            ui.frame();
        }
        ui.act(|window, cx| window.pointer_up(to, MouseButton::Left, cx));
    };

    // Up, from the panel's tab bar above the terminal.
    let top = numbers(&mut ui)[0];
    drag_and_hold(&mut ui, top + 5, px(1.));
    ui.shot("scrolled-up");
    let first = copied_numbers(&mut ui)[0];
    assert!(
        first < top,
        "the selection starts at {first}, not above {top}"
    );

    // Down, from the window's bottom edge below the terminal.
    let shown = numbers(&mut ui);
    let bottom = *shown.last().expect("numbers show");
    drag_and_hold(&mut ui, shown[5], px(799.));
    ui.shot("scrolled-down");
    let last = *copied_numbers(&mut ui)
        .last()
        .expect("numbers were selected");
    assert!(
        last > bottom,
        "the selection ends at {last}, not below {bottom}"
    );

    // Hidden mid-drag, the terminal stops scrolling soon after it is shut,
    // where a second of ticks and frames would scroll 66 rows. It scrolls on
    // while the panel shuts over it: a row each 15 ms tick of the shutting.
    let shutting = ui
        .cx
        .update(|cx| cx.theme().motion_tokens().duration_normal);
    let while_shutting = shutting.as_millis() / 15;
    let top = numbers(&mut ui)[0];
    let (_, cell) = ui.terminal_cell(&(top + 5).to_string(), 0);
    let above = gpui_kit::point(cell.center().x, px(1.));
    ui.act(|window, cx| {
        window.pointer_down(cell.center(), MouseButton::Left, cx);
        window.pointer_move(above, Some(MouseButton::Left), cx);
        window.press("secondary-alt-b", cx);
    });
    for _ in 0..66 {
        ui.cx.advance_clock(Duration::from_millis(15));
        ui.frame();
    }
    ui.act(|window, cx| {
        window.pointer_up(above, MouseButton::Left, cx);
        window.press("secondary-alt-b", cx);
    });
    let scrolled = top - numbers(&mut ui)[0];
    assert!(
        u128::from(scrolled) <= 10 + while_shutting,
        "the hidden terminal scrolled {scrolled} rows"
    );
}

/// The Terminal surface opens as many tabs as asked, each named for the
/// program in its shell's foreground, and splits into panes from a pane's menu or
/// Ghostty's keys. The keys act on the terminal with the keyboard, or
/// else, with the keyboard elsewhere, the one under the pointer, and on
/// nothing with neither, as when the pointer has left the window.
#[test]
#[cfg_attr(windows, ignore = "scripts the POSIX sh test shell's output")]
fn terminal_tabs_split_and_name_their_programs() {
    const SPLIT_DOWN: &str = key("ctrl-shift-e", "cmd-shift-d");
    const CLOSE: &str = key("ctrl-shift-w", "cmd-w");
    let mut ui = Harness::with_terminal("terminal-tabs");
    // As the daemon names it: a Windows console has no foreground job.
    #[cfg(unix)]
    {
        ui.wait_for_shell_name("panel-tab-terminal");
        ui.input_method(|input, cx| input.commit_text("sleep 30", cx));
        ui.act(|window, cx| window.press("enter", cx));
        ui.wait_for_label("panel-tab-terminal", "sleep");
        ui.shot("program");
        ui.act(|window, cx| window.press("ctrl-c", cx));
        // Until then, closing the pane asks the daemon first.
        ui.wait_for_shell_name("panel-tab-terminal");
    }

    // The pane's menu splits it; the new pane runs a shell of its own and
    // takes the keyboard.
    ui.act(|window, cx| window.right_click("terminal", cx));
    ui.shot("pane-menu");
    click_label(&mut ui, "Split right");
    assert_eq!(ui.terminal_panes(), 2);
    ui.wait_for_terminal("the new pane's prompt", |lines| {
        lines.iter().any(|line| line.starts_with('$'))
    });
    // Typed, not composed: the input method helper finds the terminal by
    // an ID each pane's has.
    ui.act(|window, cx| {
        window.input("echo right", cx);
        window.press("enter", cx);
    });
    ui.wait_for_terminal("the new pane's echo", |lines| {
        lines.iter().any(|line| line == "right")
    });

    // The keyboard outranks the pointer: over the left pane, Ctrl+Shift+E
    // (Cmd+Shift+D on macOS) splits the right one, where the keyboard is, and the new pane below
    // it takes the keyboard.
    ui.hover_pane(0);
    ui.act(|window, cx| window.press(SPLIT_DOWN, cx));
    assert_eq!(ui.terminal_panes(), 3);
    let pane_bounds = |ui: &mut Harness, pane: usize| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                window
                    .within(("terminal-pane", pane))
                    .find("terminal")
                    .bounds()
            })
            .expect("window is open")
    };
    let (right, below) = (pane_bounds(&mut ui, 1), pane_bounds(&mut ui, 2));
    assert!(
        below.left() == right.left() && below.top() > right.top(),
        "the new pane, at {below:?}, is below the right one, at {right:?}"
    );
    ui.wait_for_terminal("the bottom pane's prompt", |lines| {
        lines.iter().any(|line| line.starts_with('$'))
    });
    ui.shot("split");

    // With the keyboard in the composer, the pointer chooses: Ctrl+Shift+W
    // (Cmd+W on macOS) over the left pane closes it, and the keyboard stays in the composer.
    ui.focus_composer();
    ui.hover_pane(0);
    ui.act(|window, cx| window.press(CLOSE, cx));
    assert_eq!(ui.terminal_panes(), 2);
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let view = app.read(cx).active_session().expect("a session shows");
        assert!(
            view.read(cx).composer_focus_handle(cx).is_focused(window),
            "the keyboard stays in the composer"
        );
    });

    // Ctrl+Alt+Up (Cmd+Alt+Up on macOS) goes from the bottom pane to the one above.
    ui.act(|window, cx| {
        window
            .within(("terminal-pane", 2_usize))
            .click("terminal", cx);
    });
    ui.act(|window, cx| window.press(key("ctrl-alt-up", "cmd-alt-up"), cx));
    ui.wait_for_terminal("the pane above", |lines| {
        lines.iter().any(|line| line == "right")
    });

    // Ctrl+Shift+T (Cmd+T on macOS) opens a second tab, with a shell of
    // its own; closing its only pane closes the tab.
    ui.act(|window, cx| window.press(key("ctrl-shift-t", "cmd-t"), cx));
    ui.act(|window, _| assert!(is_visible(window, "panel-tab-terminal-2")));
    assert_eq!(ui.terminal_panes(), 1);
    ui.wait_for_terminal("the second tab's prompt", |lines| {
        lines.iter().any(|line| line.starts_with('$'))
    });
    ui.act(|window, cx| window.press(CLOSE, cx));
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-terminal-2")));
    assert_eq!(ui.terminal_panes(), 2, "the first tab shows again");

    // With neither the pointer nor the keyboard on a terminal, the keys do
    // nothing to it: here the pointer left the window over a pane.
    ui.focus_composer();
    ui.hover_pane(1);
    ui.act(|window, cx| {
        let position = window.mouse_position();
        window.dispatch_event(
            PlatformInput::MouseExited(MouseExitEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
        window.press(CLOSE, cx);
    });
    assert_eq!(ui.terminal_panes(), 2);
}

/// A machine runs `MAX_SHELLS` terminals at once, across its sessions: at
/// the limit no key, split or menu opens another, and a session's list
/// greys Terminal out, saying why. Closing one makes room at once.
#[test]
fn a_machine_runs_ten_terminals_at_most() {
    const NEW_TAB: &str = key("ctrl-shift-t", "cmd-t");
    const SPLIT_DOWN: &str = key("ctrl-shift-e", "cmd-shift-d");
    const CLOSE: &str = key("ctrl-shift-w", "cmd-w");
    let mut ui = Harness::with_terminal("terminal-limit");
    let past = SharedString::from(format!(
        "panel-tab-terminal-{}",
        rho_ui_core::MAX_SHELLS + 1
    ));
    for tab in 2..=rho_ui_core::MAX_SHELLS {
        ui.act(|window, cx| window.press(NEW_TAB, cx));
        let id = SharedString::from(format!("panel-tab-terminal-{tab}"));
        ui.act(|window, _| assert!(is_visible(window, id)));
        ui.wait_for_shell();
    }
    ui.wait_for_daemon("ten shells", |fake| {
        fake.running_shells() == rho_ui_core::MAX_SHELLS
    });

    ui.act(|window, cx| window.press(NEW_TAB, cx));
    ui.act(|window, cx| window.press(SPLIT_DOWN, cx));
    ui.act(|window, _| assert!(!is_visible(window, past.clone())));
    assert_eq!(ui.terminal_panes(), 1);
    // Greyed out, the menus' items do nothing.
    ui.act(|window, cx| window.right_click("terminal", cx));
    click_menu_item(&mut ui, "Split right");
    assert_eq!(ui.terminal_panes(), 1);
    ui.click("panel-surfaces");
    ui.shot("menu");
    click_menu_item(&mut ui, "Terminal");
    ui.act(|window, _| assert!(!is_visible(window, past.clone())));
    ui.click("terminal");
    ui.act(|window, cx| window.press(CLOSE, cx));
    ui.act(|window, cx| window.press(NEW_TAB, cx));
    ui.act(|window, _| assert!(is_visible(window, past.clone())));
    ui.wait_for_shell();

    // Another session on the machine counts them too.
    ui.choose_new("Session");
    close_project_window(&mut ui);
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("background");
    ui.wait_until("the new session's surfaces", |window, _, _| {
        is_visible(window, "open-surface-terminal")
    });
    ui.act(|window, cx| window.click("open-surface-terminal", cx));
    ui.act(|window, _| assert!(!is_visible(window, "panel-tab-terminal")));
    ui.act(|window, cx| window.hover("open-surface-terminal", cx));
    // Past the tooltip's delay, so the shot shows why.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("list");
}

/// A shell that exits closes its pane, as a terminal window closes, even
/// with a job it left in the background holding the pseudo-terminal open,
/// and the keyboard goes on to the pane left; the last pane's takes the
/// tab with it.
#[test]
#[cfg_attr(windows, ignore = "scripts the POSIX sh test shell's output")]
fn a_shell_that_exits_closes_its_pane() {
    let mut ui = Harness::with_terminal("terminal-exit");
    ui.act(|window, cx| window.press(key("ctrl-shift-o", "cmd-d"), cx));
    assert_eq!(ui.terminal_panes(), 2);
    ui.wait_for_terminal("the new pane's prompt", |lines| {
        lines.iter().any(|line| line.starts_with('$'))
    });
    // The job outlasts `WAIT`, so a pane that waited for the end of the
    // output would never close.
    ui.act(|window, cx| {
        window.input("sleep 60 & exit", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the exited pane to close", |_, cx, app| {
        app.terminal_panes(cx) == 1
    });
    let app = ui.app.clone();
    ui.act(|window, cx| {
        let terminal = app.read(cx).terminal(cx).expect("a pane is left");
        assert!(
            gpui_kit::Focusable::focus_handle(terminal.read(cx), cx).is_focused(window),
            "the keyboard is in the pane left"
        );
    });
    ui.shot("exited");
    ui.act(|window, cx| {
        window.input("exit", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the tab to close", |window, _, _| {
        !is_visible(window, "panel-tab-terminal")
    });
}

/// A program in the terminal can tell it is rho-ui's, which draws Nerd
/// Font icons, from `TERM_PROGRAM` or its answer to XTVERSION; and those
/// icons, which a shell's prompt or a TUI prints, draw in a code font that
/// has none of them, as in Ghostty, in each theme.
#[test]
#[cfg_attr(windows, ignore = "scripts the POSIX sh test shell's output")]
fn the_terminal_names_itself_and_draws_nerd_font_icons() {
    let mut ui = Harness::with_terminal("terminal-icons");
    let version = env!("CARGO_PKG_VERSION");
    ui.act(|window, cx| {
        window.input(
            r#"echo "$TERM_PROGRAM $TERM_PROGRAM_VERSION"; printf '\033[>q'"#,
            cx,
        );
        window.press("enter", cx);
    });
    // The answer arrives as typed, which the pseudo-terminal echoes,
    // before or after the shell's next prompt.
    let named = format!("rho-ui {version}");
    let answer = format!("^[P>|rho-ui {version}^[\\");
    ui.wait_for_terminal("the terminal's name", |lines| {
        lines.contains(&named) && lines.iter().any(|line| line.contains(&answer))
    });
    ui.act(|window, cx| window.press("ctrl-u", cx));
    // What GPUI couldn't draw.
    let missing: Rc<RefCell<Vec<String>>> = Rc::default();
    let _missing = ui.cx.update(|cx| {
        let missing = Rc::clone(&missing);
        cx.on_missing_glyphs(move |glyphs, _| {
            let graphemes = glyphs.iter().map(|glyph| glyph.grapheme().to_owned());
            missing.borrow_mut().extend(graphemes);
        })
    });
    // A powerline prompt: a folder, a git branch and Rust, with separators
    // between colored segments.
    let prompt = "\\033[30;42m \u{f07b} src \\033[32;44m\u{e0b0}\\033[30m \u{e0a0} main \
                  \\033[34;49m\u{e0b0}\\033[0m \u{e7a8} \u{f0001}";
    ui.act(|window, cx| {
        window.input(&format!("clear; printf '{prompt}\\n'"), cx);
        window.press("enter", cx);
    });
    let shown = " \u{f07b} src \u{e0b0} \u{e0a0} main \u{e0b0} \u{e7a8} \u{f0001}";
    ui.wait_for_terminal("the icons", |lines| lines.iter().any(|line| line == shown));
    // The code font of a machine without rho-ui's default, in each theme,
    // then a Nerd Font's own icons: rho-ui's bundled one, which every
    // machine has.
    let plain = gpui_kit::base::TypographyTokens::default().mono;
    let nerd = SharedString::from(SYMBOLS_FONT);
    for (shot, font, appearance) in [
        ("dark", &plain, Appearance::Dark),
        ("light", &plain, Appearance::Light),
        ("nerd-font", &nerd, Appearance::Dark),
    ] {
        ui.cx.update(|cx| {
            let mut settings = cx.global::<Settings>().clone();
            settings.code_font = font.clone();
            settings.appearance = appearance;
            settings.apply(cx);
            assert_eq!(&cx.theme().mono_font_family, font, "{font} is installed");
        });
        if cfg!(target_os = "macos") {
            ui.save_shot(shot);
        } else {
            ui.shot(shot);
        }
    }
    // Delivers the last frame's reports.
    ui.frame();
    assert_eq!(
        *missing.borrow(),
        Vec::<String>::new(),
        "glyphs drawn as boxes"
    );
}

/// Emoji draw in color in the terminal on Linux, as images from GPUI's SVG
/// renderer, which draws the COLR v1 font that is Fedora's only one, where
/// GPUI's text draws them blank; and a sequence or a flag takes one cell
/// pair. CI's emoji font is a bitmap one, which GPUI's text draws too: the
/// COLR v1 case needs a `FONTCONFIG_FILE` with Noto-COLRv1.ttf alone.
#[test]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "freebsd")),
    ignore = "emoji are images, and sequences one cell pair, only on Linux"
)]
fn emoji_draw_in_color_in_the_terminal() {
    let mut ui = Harness::with_terminal("terminal-emoji");
    // A globe, a check mark, a rocket, a woman technologist (a ZWJ
    // sequence) and Japan's flag; then the globe faint and bold in green,
    // as starship shows it in an ssh session, and two Nerd Font icons
    // beside them.
    let emoji = [
        "\u{1f310}",
        "\u{2705}",
        "\u{1f680}",
        "\u{1f469}\u{200d}\u{1f4bb}",
        "\u{1f1ef}\u{1f1f5}",
    ];
    let line = emoji.join(" ");
    ui.act(|window, cx| {
        let styled = "\\033[1;2;32m\u{1f310}\\033[0m \u{f07b} \u{e0a0}";
        window.input(&format!("clear; printf '{line} {styled}\\n'"), cx);
        window.press("enter", cx);
    });
    // A wide cell's second reads as a space.
    let shown = format!("{}  \u{1f310}  \u{f07b} \u{e0a0}", emoji.join("  "));
    ui.wait_for_terminal("the emoji", |lines| lines.contains(&shown));
    let shot = ui.save_shot("emoji");
    let image = image::open(shot).expect("the screenshot").to_rgba8();
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| f64::from(window.scale_factor()))
        .expect("window is open");
    // Each takes two cells, and a space follows.
    for (index, grapheme) in (0u16..).zip(emoji.iter().chain(&["\u{1f310}"])) {
        let (_, cell) = ui.terminal_cell(&shown, index * 3);
        let span = |from: Pixels, to: Pixels| f64::from(from)..f64::from(to);
        let across = span(cell.left(), cell.left() + cell.size.width * 2.);
        let down = span(cell.top(), cell.bottom());
        let colored = image
            .enumerate_pixels()
            .filter(|(x, y, _)| {
                across.contains(&(f64::from(*x) / scale)) && down.contains(&(f64::from(*y) / scale))
            })
            .filter(|(_, _, pixel)| {
                let [r, g, b, _] = pixel.0;
                r.max(g).max(b) - r.min(g).min(b) > 64
            })
            .count();
        assert!(colored > 0, "{grapheme} is drawn in color");
    }
}

/// Before the daemon reports usage, as while a new session's first turn
/// waits on an approval, a gauge stands in for the ring, and opens the
/// context: it is the only way to it.
#[test]
fn the_context_ring_opens_the_context_before_any_usage() {
    let mut ui = Harness::start("context-unreported", Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert!(ui.session().usage().is_none(), "no usage reported yet");
    ui.shot("ring");
    ui.click_into_panel("composer-usage");
    ui.wait_until("the Context tab", |window, cx, app| {
        is_visible(window, "panel-tab-context") && app.panel_tabs(cx) == [Surface::Context]
    });
    ui.shot("context");
}

/// The composer's context ring opens the session's context in the right
/// panel: how full it is, where it compacts, what it left out, and what
/// fills it, a source opening to its parts. The daemon reads it between
/// turns only: the ring asks again during a turn, which keeps the numbers
/// shown, and the turn's end reads them again. Coming back to the session
/// after the app let it go reads it before the session is followed again;
/// when that read's answer, which may say it isn't loaded, comes only
/// after the view caught up, a read after replaces it.
#[test]
fn the_context_ring_opens_what_fills_the_context() {
    let mut ui = Harness::start("context", Script::default());
    new_session_with(&mut ui, "list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle && session.usage().is_some()
    });
    let key = active_key(&mut ui);
    ui.click_into_panel("composer-usage");
    ui.wait_until("the context", |window, cx, app| {
        matches!(app.context_read(cx), Some((None, Some(_), _)))
            && is_visible(window, "context-figure")
    });
    ui.act(|window, cx| {
        assert!(PanelLayout::get(cx), "the panel shows");
        assert!(is_visible(window, "panel-tab-context"));
        // What the fake reports: a threshold and a compaction.
        assert!(is_visible(window, "context-compacted"));
        assert!(
            !is_visible(window, "context-part-system-prompt-0"),
            "a source's parts show once it opens"
        );
    });
    assert_eq!(
        ui.label("context-fill").as_deref(),
        Some("36k of 200k. Compacts at 160k."),
        "the bar reads as it shows"
    );
    ui.shot("context");

    ui.click("context-source-system-prompt");
    // Past the panel's reveal.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the system prompt's parts", |window, _, _| {
        is_visible(window, "context-part-system-prompt-0")
    });
    ui.shot("open");
    ui.act(|window, cx| window.hover("context-compacted", cx));
    // Past the hover card's delay.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the last compaction's details", |window, _, _| {
        is_visible(window, "context-compacted-details")
    });
    ui.shot("compaction");

    // Asked during a turn, it keeps the numbers it read.
    let read = ui.cx.update(|cx| ui.app.read(cx).context_read(cx));
    let Some((_, Some(before), _)) = read else {
        panic!("the context read")
    };
    ui.send("list files");
    ui.wait_until("the second approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    // Asked or not, it says they are from before the turn.
    ui.act(|window, _| assert!(is_visible(window, "context-previous")));
    shots(&mut ui, "previous");
    ui.click("composer-usage");
    ui.wait_until("the busy read", |window, cx, app| {
        matches!(app.context_read(cx), Some((Some(ReportError::Busy), Some(tokens), _)) if tokens == before)
            && is_visible(window, "context-figure")
    });

    // The turn's end reads it again, grown by its conversation.
    ui.click("approval-allow-once");
    ui.wait_until("the context after the turn", |window, cx, app| {
        matches!(app.context_read(cx), Some((None, Some(after), _)) if after > before)
            && !is_visible(window, "context-previous")
    });

    // The app lets the session go while another shows, so the daemon can
    // unload it. Back on screen, the panel reads before the session is
    // followed again; that read's answer, that the session isn't loaded,
    // mostly lands before the view caught up, which then reads again.
    let_go_and_come_back(&mut ui, &key, ReportTab::Context, Answer::Prompt);
    // When the answer comes only after the view caught up, as from a busy
    // daemon, the view catching up reads again too.
    let_go_and_come_back(&mut ui, &key, ReportTab::Context, Answer::Late);
}

/// The panel's Hooks surface shows the hooks the session runs, and reads
/// them again as a turn ends: a hooks file edited meanwhile shows as hooks
/// the session doesn't run yet. Reload has the daemon load the files
/// again, but not during a turn; then the session runs what they define.
/// A file rho can't load keeps the hooks the session ran, and says so, as
/// does a project's file it doesn't trust; with no files, none run.
#[test]
fn the_hooks_surface_shows_and_reloads_the_sessions_hooks() {
    use rho_ui_core::HookStatus::{Active, Pending, Stale, Untrusted};
    let mut ui = Harness::start("hooks", Script::default());
    new_session_with(&mut ui, "list files");
    approve_turn(&mut ui);
    let key = active_key(&mut ui);
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "Hooks");
    let original = [
        ("user:notify", Active),
        ("project:fmt", Active),
        ("project:lint", Active),
    ];
    let landed = wait_for_hooks(&mut ui, "the hooks", 0, &original);
    ui.act(|window, _| {
        assert!(is_visible(window, "panel-tab-hooks"));
        assert!(is_visible(window, "hooks-run-0"), "the latest runs show");
        assert!(
            !is_visible(window, "hooks-changed"),
            "the files are as loaded"
        );
    });
    ui.shot("hooks");
    ui.click("hooks-hook-project:fmt");
    // Past the panel's reveal.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("what the hook runs", |window, _, _| {
        is_visible(window, "hooks-hook-project:fmt-contract")
    });
    ui.shot("open");

    // Edited during a turn, which refuses a reload; its end reads again.
    ui.fake().set_hooks_file(&key.id, ProjectHooks::Edited);
    ui.send("list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("hooks-reload");
    ui.wait_until("the reload refused as busy", |window, _, _| {
        is_visible(window, "hooks-reload-answer")
    });
    ui.shot("busy");
    approve_turn(&mut ui);
    let edited = [
        ("user:notify", Active),
        ("project:fmt", Active),
        ("project:test", Pending),
        ("project:lint", Stale),
    ];
    let landed = wait_for_hooks(&mut ui, "the hooks at the turn's end", landed, &edited);
    ui.act(|window, _| {
        assert!(is_visible(window, "hooks-changed"));
        assert!(
            !is_visible(window, "hooks-reload-answer"),
            "the turn's end clears what the reload said"
        );
    });
    assert_eq!(ui.fake().hook_reloads(), 0, "a turn refuses a reload");
    ui.shot("changed");

    ui.click("hooks-reload");
    let reloaded = [
        ("user:notify", Active),
        ("project:fmt", Active),
        ("project:test", Active),
    ];
    let landed = wait_for_hooks(&mut ui, "the reloaded hooks", landed, &reloaded);
    assert_eq!(ui.fake().hook_reloads(), 1);
    ui.act(|window, _| {
        assert!(is_visible(window, "hooks-reload-answer"));
        assert!(!is_visible(window, "hooks-changed"));
    });
    ui.shot("reloaded");

    // rho keeps the hooks it ran while a file doesn't load.
    ui.fake().set_hooks_file(&key.id, ProjectHooks::Invalid);
    ui.click("hooks-reload");
    let landed = wait_for_hooks(&mut ui, "the hooks kept", landed, &reloaded);
    ui.act(|window, _| {
        assert!(is_visible(window, "hooks-refused"));
        assert!(is_visible(window, "hooks-invalid"));
    });
    assert_eq!(ui.fake().hook_reloads(), 1, "rho refused it");
    ui.shot("refused");

    ui.fake().set_hooks_file(&key.id, ProjectHooks::Untrusted);
    ui.click("hooks-reload");
    let untrusted = [
        ("user:notify", Active),
        ("project:fmt", Untrusted),
        ("project:lint", Untrusted),
    ];
    let landed = wait_for_hooks(&mut ui, "the untrusted hooks", landed, &untrusted);
    ui.act(|window, _| assert!(is_visible(window, "hooks-untrusted")));
    ui.shot("untrusted");

    ui.fake().set_hooks_file(&key.id, ProjectHooks::Absent);
    ui.click("hooks-reload");
    wait_for_hooks(&mut ui, "no hooks", landed, &[]);
    ui.act(|window, _| assert!(is_visible(window, "hooks-empty")));
    assert_eq!(ui.fake().hook_reloads(), 3);
    ui.shot("empty");
}

/// Allows the turn's command and waits for the turn to end.
fn approve_turn(ui: &mut Harness) {
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_for_session("the turn to finish", |session| {
        session.state() == &RunState::Idle
    });
}

/// Waits for a read of the Hooks surface after the `landed`th that found
/// `hooks`, and returns how many have landed.
fn wait_for_hooks(
    ui: &mut Harness,
    what: &str,
    landed: usize,
    hooks: &[(&str, rho_ui_core::HookStatus)],
) -> usize {
    let want: Vec<(String, rho_ui_core::HookStatus)> = hooks
        .iter()
        .map(|&(id, status)| (id.to_owned(), status))
        .collect();
    ui.wait_until(what, |_, cx, app| {
        app.hooks_read(cx)
            .is_some_and(|read| read.failed.is_none() && read.landed > landed && read.hooks == want)
    });
    let read = ui.cx.update(|cx| ui.app.read(cx).hooks_read(cx));
    read.expect("the hooks tab is open").landed
}

/// When the daemon answers [`let_go_and_come_back`]'s first read.
#[derive(Clone, Copy)]
enum Answer {
    /// As it reads the report.
    Prompt,
    /// Once the view has caught up with the session.
    Late,
}

/// The Hooks tab reads again once the session it came back to is loaded,
/// as Context does: [`let_go_and_come_back`] with the Hooks tab open.
#[test]
fn the_hooks_tab_reads_again_once_the_session_is_loaded() {
    let mut ui = Harness::start("hooks-come-back", Script::default());
    new_session_with(&mut ui, "list files");
    approve_turn(&mut ui);
    let key = active_key(&mut ui);
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "Hooks");
    ui.wait_until("the hooks", |_, cx, app| {
        ReportTab::Hooks
            .read(app, cx)
            .is_some_and(|(found, _)| found)
    });
    let_go_and_come_back(&mut ui, &key, ReportTab::Hooks, Answer::Prompt);
    let_go_and_come_back(&mut ui, &key, ReportTab::Hooks, Answer::Late);
}

/// A panel tab that reads a session's reports.
#[derive(Clone, Copy)]
enum ReportTab {
    Context,
    Hooks,
}

impl ReportTab {
    /// Whether the tab's latest read found its report, and how many reads
    /// have landed, if the tab is open.
    fn read(self, app: &RhoApp, cx: &App) -> Option<(bool, usize)> {
        match self {
            ReportTab::Context => app
                .context_read(cx)
                .map(|(failed, tokens, landed)| (failed.is_none() && tokens.is_some(), landed)),
            ReportTab::Hooks => app
                .hooks_read(cx)
                .map(|read| (read.failed.is_none() && !read.hooks.is_empty(), read.landed)),
        }
    }

    /// The reports one read asks for at once.
    fn reports_per_read(self) -> usize {
        match self {
            ReportTab::Context => 2,
            ReportTab::Hooks => 1,
        }
    }

    /// An element the tab shows once it has its report.
    fn shown(self) -> &'static str {
        match self {
            ReportTab::Context => "context-figure",
            ReportTab::Hooks => "hooks-figure",
        }
    }
}

/// Shows another session until the app lets `key`'s go, then `key`'s
/// again, and waits for a fresh read of `tab` to land.
fn let_go_and_come_back(ui: &mut Harness, key: &SessionKey, tab: ReportTab, answer: Answer) {
    let read = ui.cx.update(|cx| tab.read(ui.app.read(cx), cx));
    let Some((_, landed)) = read else {
        panic!("the tab's read")
    };
    ui.click("session-local-s1");
    ui.wait_for_daemon("the session let go", |fake| {
        fake.followers(key.id.as_str()) == 0
    });
    if let Answer::Late = answer {
        ui.fake().hold(Answers::Reports);
    }
    let row = SharedString::from(format!("session-{key}"));
    ui.act(|window, cx| window.click(row, cx));
    if let Answer::Late = answer {
        // Held, the first read is under way when the view catches up,
        // whichever reached the daemon first. Two reads are held: the one
        // as the session came back, and the one the view catching up
        // sends, once its replay has ended.
        let held = 2 * tab.reports_per_read();
        ui.wait_for_daemon("a read once the view caught up", |fake| {
            fake.waiting(Answers::Reports) >= held
        });
        ui.fake().release(Answers::Reports);
    }
    ui.wait_until("the tab read once loaded", |window, cx, app| {
        tab.read(app, cx)
            .is_some_and(|(found, now)| found && now > landed)
            && is_visible(window, tab.shown())
    });
}

/// Dragging the right panel's edge resizes it, as far as leaves the pane
/// its room; the width outlives a restart, and a double-click on the edge
/// puts the default back.
#[test]
fn the_right_panel_resizes_from_its_edge() {
    let mut ui = Harness::start("right-panel-resize", Script::default());
    ui.toggle_panel_key();
    let panel = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                bounds(window, "right-panel").expect("the panel is drawn")
            })
            .expect("window is open")
    };
    let drag_edge = |ui: &mut Harness, to: Pixels| {
        let edge = panel(ui);
        let from = gpui_kit::point(edge.left() + px(2.), edge.center().y);
        ui.act(|window, cx| window.drag(from, gpui_kit::point(to, from.y), cx));
    };
    let before = panel(&mut ui);
    drag_edge(&mut ui, before.left() - px(40.));
    let wider = panel(&mut ui);
    assert!(
        (wider.size.width - before.size.width - px(40.)).abs() < px(3.),
        "the panel follows the pointer: {before:?} became {wider:?}"
    );

    let mut ui = ui.reopen("right-panel-resize");
    assert_eq!(
        panel(&mut ui).size.width,
        wider.size.width,
        "the width is kept"
    );

    drag_edge(&mut ui, px(0.));
    let widest = panel(&mut ui);
    // The open sidebar is 288px wide, and the pane keeps 480px.
    assert!(
        widest.left() >= px(288. + 479.),
        "the pane keeps its room: {widest:?}"
    );
    ui.shot("widest");
    ui.act(|window, cx| {
        window.click_with_options(
            "right-panel-edge",
            gpui_kit::test::ClickOptions::new().with_count(2),
            cx,
        );
    });
    assert_eq!(
        panel(&mut ui).size.width,
        before.size.width,
        "the default width"
    );
}

/// Dragging the open sidebar's edge resizes it, but no narrower than its
/// minimum; the width outlives a restart, and a double-click on the edge
/// puts the default back.
#[test]
fn the_sidebar_resizes_from_its_edge() {
    let mut ui = Harness::start("sidebar-resize", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let sidebar = |ui: &mut Harness| {
        ui.cx
            .update_window(ui.window, |_, window, _| {
                bounds(window, "sidebar").expect("the sidebar is drawn")
            })
            .expect("window is open")
    };
    let drag_edge = |ui: &mut Harness, to: Pixels| {
        let edge = sidebar(ui);
        let from = gpui_kit::point(edge.right() - px(2.), edge.center().y);
        ui.act(|window, cx| window.drag(from, gpui_kit::point(to, from.y), cx));
    };
    let before = sidebar(&mut ui);
    drag_edge(&mut ui, before.right() + px(40.));
    let wider = sidebar(&mut ui);
    assert!(
        (wider.size.width - before.size.width - px(40.)).abs() < px(3.),
        "the sidebar follows the pointer: {before:?} became {wider:?}"
    );

    let mut ui = ui.reopen("sidebar-resize");
    ui.wait_until("saved sessions again", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    assert_eq!(
        sidebar(&mut ui).size.width,
        wider.size.width,
        "the width is kept"
    );

    drag_edge(&mut ui, px(0.));
    // 14 rem at the default scale.
    assert_eq!(sidebar(&mut ui).size.width, px(224.), "the narrowest");
    ui.act(|window, cx| window.hover("session-local-s1", cx));
    ui.shot("narrowest");
    ui.act(|window, cx| {
        window.click_with_options(
            "sidebar-edge",
            gpui_kit::test::ClickOptions::new().with_count(2),
            cx,
        );
    });
    assert_eq!(
        sidebar(&mut ui).size.width,
        before.size.width,
        "the default width"
    );
}

/// A subagent's row in the background work opens its session, nested under
/// its parent in the title bar: the subagent's messages as they come, and
/// no composer, as only the subagent writes there. The parent's step in the
/// title bar leads back. Once the run ends, its row in Agents opens
/// the session as saved, and still does after a restart, when neither the
/// daemon's list nor its replay of the parent holds the run.
#[test]
fn a_subagents_session_opens_nested_under_its_parent() {
    let mut ui = Harness::start("subagent", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("subagent");
    ui.wait_for_session("the turn to end with its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    let parent = ui.session().id().clone();

    ui.click("background-0");
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1"
            && session
                .entries()
                .iter()
                .any(|entry| matches!(entry, Entry::Agent(m) if m.text() == "Reading the parser."))
    });
    assert_eq!(ui.label("session-title").as_deref(), Some(SUBAGENT_TASK));
    let runs_as = format!("{SUBAGENT_AGENT} · {SUBAGENT_MODEL}");
    assert_eq!(
        ui.label("subagent-runs-as").as_deref(),
        Some(runs_as.as_str()),
        "the agent and model the subagent runs as, not its parent's"
    );
    ui.act(|window, _| {
        assert!(
            is_visible(window, "title-parent-0"),
            "nested under its parent"
        );
        assert!(
            !is_visible(window, "composer-attach"),
            "only the subagent writes"
        );
        assert!(
            !is_visible(window, "session-local-sub-1"),
            "the sidebar lists only the parent"
        );
    });
    assert_eq!(
        ui.session().state(),
        &RunState::Running,
        "the subagent's run shows as running"
    );
    ui.wait_until("its live line", |window, _, _| {
        is_visible(window, "live-line")
    });
    ui.shot("running");

    ui.fake().finish_subagent(&parent);
    ui.wait_for_session("the subagent's answer", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "Found the parser.")
    });
    let app = ui.app.clone();
    ui.wait_until("the end of the observe", |_, cx, _| {
        app.read(cx)
            .active_session()
            .is_some_and(|view| view.read(cx).is_unloaded())
    });
    ui.shot("ended");

    ui.click("title-parent-0");
    ui.wait_for_session("the parent, told by the daemon's turn", |session| {
        *session.id() == parent && session.state() == &RunState::Running
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "composer-attach"));
        assert!(
            !is_visible(window, "title-parent-0"),
            "the parent is on top"
        );
    });
    open_finished_agent(&mut ui);
    ui.wait_for_session("the subagent's session as saved", subagent_saved);
    ui.shot("reopened");
    restart_and_open_the_ended_run(ui, &parent);
}

/// The daemon's job list says what a session's background list can't: the
/// Background surface nests a workflow's agent runs under it, a failed one
/// with the daemon's reason, also in a view opened after that list came. The
/// list above the composer stays one row per piece of work.
#[test]
fn a_workflows_agent_runs_nest_under_it_with_why_one_failed() {
    let mut ui = Harness::start("workflow-runs", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("s1 attached", |session| {
        session.title() == Some("first") && !session.is_replaying()
    });
    ui.fake().start_workflow(&SessionId::from("s1"));
    ui.wait_until("the workflow", |window, _, _| {
        is_visible(window, "background-0")
    });
    // The next listing of the jobs, on the app's clock.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.toggle_panel_key();
    open_from_menu(&mut ui, "Background work · 1 running");
    ui.wait_until("the workflow's agent runs", |window, _, _| {
        is_visible(window, "panel-background-0-run-0")
            && is_visible(window, "panel-background-0-run-1")
    });
    assert_eq!(
        ui.label("panel-background-0-run-1-error").as_deref(),
        Some(WORKFLOW_ERROR),
        "the failed run says why, in the daemon's words"
    );
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "panel-background-0-run-0-error"),
            "the queued run hasn't failed"
        );
        assert!(
            !is_visible(window, "background-0-run-0"),
            "the list above the composer doesn't nest runs"
        );
    });
    ui.shot("nested");

    // Opened once the jobs are listed, of which nothing changes after.
    let mut ui = ui.reopen("workflow-runs-opened-late");
    ui.wait_for_label("toggle-working", "Working · 1");
    ui.click("toggle-working");
    ui.click("session-local-s1");
    ui.wait_until("the workflow again", |window, _, _| {
        is_visible(window, "background-0")
    });
    open_from_menu(&mut ui, "Background work · 1 running");
    ui.wait_until("its agent runs again", |window, _, _| {
        is_visible(window, "panel-background-0-run-1-error")
    });
}

/// Whether `session` is the subagent's of
/// [`a_subagents_session_opens_nested_under_its_parent`], as saved once its
/// run ended.
fn subagent_saved(session: &Session) -> bool {
    session.id().as_str() == "sub-1"
        && matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "Found the parser.")
}

fn open_finished_agent(ui: &mut Harness) {
    advance_until(ui, Duration::from_secs(1), "Agents in the menu", |ui| {
        agents_tab::header_menu(ui)
            .iter()
            .any(|label| label == "Agents")
    });
    open_from_menu(ui, "Agents");
    ui.wait_for_panel();
    ui.click("agents-finished");
    ui.settle();
    ui.click("agents-item-local-sub-1");
}

/// Ends the daemon's turn in `parent`, whose subagent's run ended, so the
/// daemon drops the run; restarts the app, and opens the run from the
/// parent's Agents tab.
fn restart_and_open_the_ended_run(mut ui: Harness, parent: &SessionId) {
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| session.id() == parent);
    ui.send("thanks");
    ui.wait_for_session("the daemon's turn to end", |session| {
        session.state() == &RunState::Idle && session.background().is_empty()
    });

    let mut ui = ui.reopen("subagent-restarted");
    let row: &'static str =
        Box::leak(format!("session-local-{}", parent.as_str()).into_boxed_str());
    ui.wait_until("the parent in the sidebar", |window, _, _| {
        is_visible(window, row)
    });
    ui.click(row);
    ui.wait_for_session("the parent's replay", |session| {
        session.id() == parent && !session.is_replaying()
    });
    let ended: Vec<_> = ui
        .session()
        .ended_background()
        .iter()
        .map(|work| (work.kind(), work.status(), work.session()))
        .collect();
    assert_eq!(
        ended,
        [(
            BackgroundKind::Subagent,
            BackgroundStatus::Completed,
            Some(SessionId::from("sub-1"))
        )],
        "the run ended as the app saw it"
    );
    open_finished_agent(&mut ui);
    ui.wait_for_session("the subagent's session after the restart", subagent_saved);
    // Observed unloaded, a session whose run ended replays, then the
    // observe ends: it takes a follow-up, but holds nothing until then.
    ui.wait_until("it to take a follow-up", |window, _, _| {
        is_visible(window, "composer-attach")
    });
    assert_eq!(ui.fake().attaches("sub-1"), 0);
}

/// A message the session's turn can't take waits under the conversation and
/// goes as a prompt once the turn ends, with no error: one sent while the
/// turn waits on an approval, and one the daemon refused because it had
/// just begun a turn of its own. A busy refusal with no turn behind it is
/// an error, and the message goes back in the composer.
#[test]
fn a_message_the_turn_cannot_take_waits_for_it_to_end() {
    let mut ui = Harness::start("queued", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("list files");
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    // The approval took the keyboard; `send` clicks back into the box.
    ui.send("and then this");
    ui.wait_until("the queued message", |window, _, _| {
        is_visible(window, "unread-0")
    });
    ui.act(|window, _| assert!(!shows_an_error(window)));
    ui.shot("queued");

    ui.click("approval-allow-once");
    ui.wait_until("the queued message's own turn", |window, _, _| {
        !is_visible(window, "unread-0") && is_visible(window, "approval-allow-once")
    });
    let prompts = |session: &Session| -> Vec<String> {
        let users = session.entries().iter().filter_map(|entry| match entry {
            Entry::User(message) => Some(message.text().to_owned()),
            _ => None,
        });
        users.collect()
    };
    assert_eq!(prompts(&ui.session()), ["list files", "and then this"]);
    ui.click("approval-allow-once");
    ui.wait_for_session("that turn to end", |session| {
        session.state() == &RunState::Idle
    });

    // The daemon refuses this one: its own turn began a moment before.
    ui.send("busy");
    ui.wait_until(
        "the prompt's turn, once the daemon's ended",
        |window, _, _| is_visible(window, "approval-allow-once"),
    );
    ui.act(|window, _| assert!(!shows_an_error(window)));
    let session = ui.session();
    assert_eq!(prompts(&session), ["list files", "and then this", "busy"]);
    assert!(
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::Agent(m) if m.text() == "Back to you.")),
        "the daemon's own turn shows: {:?}",
        session.entries()
    );
    ui.shot("after-busy");
    ui.click("approval-allow-once");
    ui.wait_for_session("that turn to end", |session| {
        session.state() == &RunState::Idle
    });

    ui.send("deleting");
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "session-error")
    });
    let view = ui.app.clone();
    let (typed, held) = ui.cx.update(|cx| {
        let view = view.read(cx).active_session().expect("a session is open");
        let view = view.read(cx);
        (view.composer_text(cx), view.session().held().cloned())
    });
    assert_eq!((typed.as_str(), held), ("deleting", None));
}

/// A message on its way as the user stops the turn starts none, though the
/// daemon refuses it for a turn that then ends: it goes back in the composer.
#[test]
fn a_message_refused_after_stop_goes_back_in_the_composer() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.keep_no_queue();
    keep(&daemon, &["s1"]);
    let mut ui = Harness::open(
        "stopped-in-flight",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    ui.fake().hold(Answers::Prompts);
    // The daemon begins a turn of its own as it refuses this one.
    ui.send("busy");
    ui.wait_for_daemon("the prompt", |fake| fake.waiting(Answers::Prompts) == 1);
    ui.click("composer-stop");
    ui.fake().release(Answers::Prompts);
    ui.wait_until("the message back", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).composer_text(cx) == "busy")
    });
    assert_eq!(ui.session().held(), None);
    assert_eq!(ui.fake().prompts("s1"), 0);
}

fn arm_stop(ui: &mut Harness) {
    ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(
        ui.label("composer-stop").as_deref(),
        Some("Press Escape again to stop")
    );
}

fn stop_by_key(ui: &mut Harness) {
    arm_stop(ui);
    ui.act(|window, cx| window.press("escape", cx));
}

/// Holding Escape must not stop the turn, nor may a second press after expiry.
#[test]
fn only_two_distinct_escapes_close_together_stop_a_turn() {
    use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
    let mut ui = Harness::start("esc-stop", Script::default());
    new_session_with(&mut ui, "stream");
    ui.wait_for_session("a running turn", |s| s.running_turn().is_some());
    ui.wait_for_answer();
    let before = ui.bounds_of("composer-stop");
    arm_stop(&mut ui);
    assert_eq!(ui.bounds_of("composer-stop"), before);
    ui.act(|window, cx| {
        let repeat = KeyDownEvent {
            keystroke: Keystroke::parse("escape").unwrap(),
            is_held: true,
            prefer_character_input: false,
        };
        window.dispatch_event(repeat.to_platform_input(), cx);
    });
    ui.cx.advance_clock(Duration::from_secs(2));
    ui.frame();
    assert_eq!(ui.label("composer-stop").as_deref(), Some("Stop"));
    assert!(ui.session().state().is_busy());
    stop_by_key(&mut ui);
    ui.wait_for_session("the stopped turn", |s| s.state() == &RunState::Cancelled);
}

/// After typing, sending or switching sessions, the next Escape must arm
/// Stop again rather than cancel the turn. A click still stops it at once.
#[test]
fn changing_the_draft_or_leaving_the_session_disarms_stop() {
    let mut ui = Harness::start("esc-draft", Script::default());
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("attached", |s| !s.is_replaying());
    ui.send("stream");
    ui.wait_for_session("a running turn", |s| s.running_turn().is_some());
    ui.wait_for_answer();
    arm_stop(&mut ui);
    ui.type_in("Wait for the tests");
    assert_eq!(
        ui.label("composer-send").as_deref(),
        Some("Send after this step")
    );
    arm_stop(&mut ui);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the message, without stopping", |s| {
        s.running_turn().is_some() && s.queue().messages.len() == 1
    });
    assert_eq!(ui.label("composer-stop").as_deref(), Some("Stop"));
    arm_stop(&mut ui);
    ui.click("session-local-old");
    ui.click("session-local-s1");
    ui.wait_until("the running session again", |window, _, _| {
        is_visible(window, "composer-stop")
    });
    assert_eq!(ui.label("composer-stop").as_deref(), Some("Stop"));
    ui.focus_composer();
    arm_stop(&mut ui);
    ui.click("composer-stop");
    ui.wait_for_session("stopped by one click", |s| {
        s.state() == &RunState::Cancelled
    });
}

/// Stopped before its turn began, a message never ran: it comes back whole,
/// above the draft typed since, and the user's own stop shows as no failure.
#[test]
fn a_message_stopped_before_its_turn_began_comes_back_without_an_error() {
    let mut ui = Harness::start("stopped-unbegun", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    let shown = ui.session().entries().len();
    ui.fake().hold(Answers::PromptStarts);
    ui.type_in("");
    ui.paste(pasted_png(64, 36, RED));
    ui.send("deploy it");
    ui.wait_for_session("its turn", |session| session.state().is_busy());
    ui.type_in("typed since");
    ui.paste(pasted_png(64, 36, BLUE));
    stop_by_key(&mut ui);
    ui.wait_until("the stop", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).session().state() == &RunState::Cancelled)
    });
    ui.fake().release(Answers::PromptStarts);
    ui.wait_until("the answer", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| !view.read(cx).awaits_answer())
    });
    shots(&mut ui, "back");
    ui.act(|window, _| assert!(!shows_an_error(window)));
    assert_eq!(ui.session().state(), &RunState::Cancelled);
    assert_eq!(ui.session().entries().len(), shown);
    // The cursor is still where the user types.
    ui.act(|window, cx| window.input(", still", cx));
    let app = ui.app.clone();
    let prompt = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    });
    assert_eq!(prompt.text(), "deploy it\n\ntyped since, still");
    let [red, blue] = [RED, BLUE].map(|colour| crate::attachments::png(64, 36, colour));
    assert_eq!(image_bytes(prompt.attachments()), [red, blue]);
    assert_eq!(ui.fake().prompts("s1"), 0);
}

const RED: [u8; 4] = [220, 60, 60, 255];
const BLUE: [u8; 4] = [60, 110, 220, 255];
const GREEN: [u8; 4] = [60, 170, 90, 255];

/// A pasted PNG of one colour, `width` × `height`.
fn pasted_png(width: u32, height: u32, rgba: [u8; 4]) -> gpui_kit::Image {
    gpui_kit::Image::from_bytes(
        ImageFormat::Png,
        crate::attachments::png(width, height, rgba),
    )
}

/// A 32-bit bitmap of one colour, as GPUI's Windows clipboard reads a
/// copied one: `CF_DIB` behind a file header, its alpha bytes 0 as
/// screenshots leave them.
fn pasted_bitmap(width: u32, height: u32, [r, g, b, _]: [u8; 4]) -> gpui_kit::Image {
    const HEADERS: u32 = 14 + 40;
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(HEADERS + width * height * 4).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&HEADERS.to_le_bytes());
    // BITMAPINFOHEADER: one plane, 32 bits a pixel, uncompressed (BI_RGB).
    bmp.extend_from_slice(&40_u32.to_le_bytes());
    bmp.extend_from_slice(&width.to_le_bytes());
    bmp.extend_from_slice(&height.to_le_bytes());
    bmp.extend_from_slice(&1_u16.to_le_bytes());
    bmp.extend_from_slice(&32_u16.to_le_bytes());
    bmp.extend_from_slice(&[0; 24]);
    for _ in 0..width * height {
        bmp.extend_from_slice(&[b, g, r, 0]);
    }
    gpui_kit::Image::from_bytes(ImageFormat::Bmp, bmp)
}

/// The bytes of each image in `attachments`.
fn image_bytes(attachments: &[Attachment]) -> Vec<&[u8]> {
    let images = attachments
        .iter()
        .filter_map(|attachment| match attachment {
            Attachment::Image(image) => Some(image.bytes()),
            Attachment::File(_) => None,
        });
    images.collect()
}

/// The composer's attachments on screen, by number.
fn composer_attachments(window: &Window) -> Vec<u64> {
    (1..=10)
        .filter(|n| {
            window
                .try_find(format!("composer-attachment-{n}"))
                .is_some_and(|tile| tile.visible())
        })
        .collect()
}

/// Ctrl+Shift+V pastes text as Ctrl+V does: dictation apps such as Hex send
/// it when set to paste for terminals.
#[test]
fn ctrl_shift_v_pastes_text() {
    let mut ui = Harness::start("paste-text", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its commands", |session| !session.commands().is_empty());
    ui.type_in("");
    ui.act(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("list the files".into()));
        window.press("ctrl-shift-v", cx);
    });
    assert_eq!(ui.composer_text(), "list the files");
}

/// Shift+Enter and Alt+Enter start a line in the composer, and send
/// nothing. With Send with set to Ctrl+Enter (Cmd+Enter on a Mac), the
/// open composer takes Enter for a line too, the completion menu still
/// takes Enter, and the send key sends.
#[test]
fn enter_starts_a_line_as_send_with_says() {
    let mut ui = Harness::start("newline", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_for_session("its commands", |session| !session.commands().is_empty());
    let sent = ui.session().entries().len();
    ui.type_in("one");
    ui.act(|window, cx| {
        window.press("shift-enter", cx);
        window.input("two", cx);
        window.press("alt-enter", cx);
        window.input("three", cx);
    });
    assert_eq!(ui.composer_text(), "one\ntwo\nthree");
    assert_eq!(ui.session().entries().len(), sent, "nothing is sent");

    open_settings(&mut ui);
    ui.act(|window, cx| window.input("newline", cx));
    ui.wait_until("the send key setting", |window, _, _| {
        is_visible(window, "send-mod_enter")
    });
    ui.click("send-mod_enter");
    ui.shot("send-key");
    ui.act(|window, cx| window.press("escape", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("settings closed", |window, _, _| {
        !is_visible(window, "settings-view")
    });
    ui.cx.update(|cx| {
        assert_eq!(cx.global::<Settings>().send_key, SendKey::ModEnter);
    });

    ui.type_in("");
    ui.act(|window, cx| {
        window.press("enter", cx);
        window.input("four", cx);
        window.press("shift-enter", cx);
        window.input("keep $p", cx);
    });
    ui.wait_until("the skills menu", |window, _, _| {
        is_visible(window, "completion-menu")
    });
    ui.act(|window, cx| window.press("enter", cx));
    assert_eq!(
        ui.composer_text(),
        "one\ntwo\nthree\nfour\nkeep $pstack ",
        "the menu takes Enter"
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, "completion-menu"), "the menu closes");
    });
    assert_eq!(ui.fake().prompts("s1"), 0, "Enter sends nothing");
    ui.act(|window, cx| window.hover("composer-send", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("mod-enter-composer");

    ui.act(|window, cx| window.press("secondary-enter", cx));
    ui.wait_for_daemon("the message sent", |fake| fake.prompts("s1") == 1);
    assert_eq!(ui.composer_text(), "", "the send key sent the message");
}

/// Pasted images show as tiles above the composer's text. Each comes off
/// with its remove
/// control, or the last with Backspace in the empty text box; an image rho
/// can't take is refused, saying why.
#[test]
fn pasted_images_show_as_removable_tiles() {
    let mut ui = Harness::start("paste", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));

    // A wide image, a tall one, and a square one.
    ui.paste(pasted_png(320, 180, RED));
    ui.paste(pasted_png(90, 160, BLUE));
    ui.paste(pasted_png(120, 120, GREEN));
    ui.wait_until("three tiles", |window, _, _| {
        composer_attachments(window) == [1, 2, 3]
    });
    ui.act(|window, cx| window.hover("composer-attachment-2", cx));
    ui.shot("pasted");

    // The tall one comes off with its remove control...
    let remove =
        |n: u64| ElementId::from((ElementId::from(("composer-attachment-card", n)), "remove"));
    ui.act(|window, cx| window.click(remove(2), cx));
    ui.wait_until("the tall tile gone", |window, _, _| {
        composer_attachments(window) == [1, 3]
    });
    // Backspace edits text before it removes a tile, even at the start...
    ui.act(|window, cx| {
        window.input("hi", cx);
        window.press("home", cx);
        window.press("backspace", cx);
        window.press("end", cx);
        window.press("backspace", cx);
    });
    ui.act(|window, _| assert_eq!(composer_attachments(window), [1, 3], "no tile went"));
    // ...and in the empty text box, takes the last one.
    ui.act(|window, cx| {
        window.press("backspace", cx);
        window.press("backspace", cx);
    });
    ui.wait_until("the square tile gone", |window, _, _| {
        composer_attachments(window) == [1]
    });
    let held = |ui: &mut Harness| {
        let app = ui.app.clone();
        ui.cx.update(|cx| {
            let draft = app.read(cx).draft().expect("the draft is open");
            draft.read(cx).composer_prompt(cx)
        })
    };
    let prompt = held(&mut ui);
    assert_eq!(prompt.text(), "");
    assert_eq!(
        image_bytes(prompt.attachments()),
        [crate::attachments::png(320, 180, RED)],
        "the wide image is the one left"
    );

    // A bitmap, as Windows offers a copy, goes as a PNG of its pixels:
    // opaque, though the copy leaves its alpha bytes 0.
    ui.paste(pasted_bitmap(48, 32, BLUE));
    ui.wait_until("the bitmap's tile", |window, _, _| {
        composer_attachments(window) == [1, 4]
    });
    let prompt = held(&mut ui);
    let [_, Attachment::Image(converted)] = prompt.attachments() else {
        panic!("the wide image and the bitmap: {:?}", prompt.attachments());
    };
    assert_eq!(converted.format(), rho_ui_core::ImageFormat::Png);
    let pixels = image::load_from_memory_with_format(converted.bytes(), image::ImageFormat::Png)
        .expect("a PNG that reads")
        .to_rgba8();
    assert_eq!(
        pixels,
        image::RgbaImage::from_pixel(48, 32, image::Rgba(BLUE))
    );

    // A bitmap that doesn't read is refused; only the start of one is here.
    ui.paste(gpui_kit::Image::from_bytes(
        ImageFormat::Bmp,
        b"BM\0\0".to_vec(),
    ));
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "composer-refusal")
    });
    ui.act(|window, _| assert_eq!(composer_attachments(window), [1, 4], "the rest stay"));
    assert_eq!(held(&mut ui), prompt);
    ui.shot("refused");
}

/// Pasted images go with the text as one message, and the transcript shows
/// them with it, also when the session is opened afresh. A turn waiting on
/// an approval takes no steer, so a message with images sent meanwhile
/// waits for the turn to end. A failed send puts the images back.
#[test]
fn images_go_with_the_message() {
    let mut ui = Harness::start("images", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.paste(pasted_png(320, 180, RED));
    ui.act(|window, cx| {
        window.input("what is this?", cx);
        window.press("enter", cx);
    });

    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    let session = ui.session();
    let Entry::User(sent) = &session.entries()[0] else {
        panic!("the prompt comes first: {:?}", session.entries());
    };
    assert_eq!(sent.text(), "what is this?");
    assert_eq!(
        image_bytes(sent.attachments()),
        [crate::attachments::png(320, 180, RED)],
        "the daemon echoed the image it got"
    );
    ui.act(|window, _| {
        assert!(
            is_visible(window, "user-0-attachment-0"),
            "the transcript shows it"
        );
        assert!(is_visible(window, "user-0"), "with the text under it");
        assert!(
            composer_attachments(window).is_empty(),
            "the composer is empty"
        );
    });

    // The turn waits on an approval, so this can't steer it: it waits.
    ui.paste(pasted_png(160, 90, BLUE));
    ui.send("and this");
    ui.wait_until("the held message", |window, _, _| {
        is_visible(window, "unread-0")
    });
    ui.act(|window, _| {
        assert_eq!(composer_attachments(window), Vec::<u64>::new());
        assert!(!shows_an_error(window));
    });
    ui.shot("queued");

    ui.click("approval-allow-once");
    let images_sent = |session: &Session| -> Vec<(String, usize)> {
        let users = session.entries().iter().filter_map(|entry| match entry {
            Entry::User(message) => Some((message.text().to_owned(), message.attachments().len())),
            _ => None,
        });
        users.collect()
    };
    ui.wait_for_session("the held message's own turn", |session| {
        images_sent(session).len() == 2
    });
    let session = ui.session();
    assert_eq!(
        images_sent(&session),
        [("what is this?".to_owned(), 1), ("and this".to_owned(), 1)]
    );
    ui.click("approval-allow-once");
    ui.wait_for_session("that turn to end", |session| {
        session.state() == &RunState::Idle
    });
    ui.shot("sent");

    // The fake refuses "fail": the message comes back whole.
    ui.paste(pasted_png(120, 120, GREEN));
    ui.send("fail");
    ui.wait_until("the refusal", |window, _, _| shows_an_error(window));
    let app = ui.app.clone();
    let back = ui.cx.update(|cx| {
        let view = app.read(cx).active_session().expect("a session is open");
        view.read(cx).composer_prompt(cx)
    });
    assert_eq!(back.text(), "fail");
    assert_eq!(
        image_bytes(back.attachments()),
        [crate::attachments::png(120, 120, GREEN)]
    );
    ui.act(|window, _| assert_eq!(composer_attachments(window).len(), 1, "its tile is back"));

    // Opened afresh, the session replays its messages with their images.
    let mut ui = ui.reopen("images-replayed");
    ui.wait_until("the session in the sidebar", |window, _, _| {
        is_visible(window, "session-local-new-1")
    });
    ui.click("session-local-new-1");
    ui.wait_until("the newest image", |window, _, _| {
        is_visible(window, "user-3-attachment-0")
    });
    assert_eq!(images_sent(&ui.session()), images_sent(&session));
    ui.shot("replayed");
}

/// Files copied in a file manager and pasted attach as what they are: text
/// whole, an image as one, anything else by its path. They go with the
/// text as one message, and the transcript shows them with it. The attach
/// button opens the desktop's file chooser, which reads files the same way.
#[test]
fn attached_files_go_with_the_message() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write a file to attach");
        path
    };
    let notes = write("notes.md", b"# Notes\n\nShip it.\n");
    let report = write("report.pdf", b"%PDF-1.7\n\x00\xff\xfe binary");
    let shot = write("shot.png", &crate::attachments::png(64, 36, GREEN));

    let mut ui = Harness::start("files", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.act(|window, cx| {
        let attach = window.find("composer-attach");
        assert!(attach.visible() && attach.disabled() != Some(true));
        // The chooser is the desktop's; headless, it never answers.
        window.click("composer-attach", cx);
    });

    let paths = [notes.clone(), report.clone(), shot];
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        paths.into_iter().collect(),
    )));
    ui.wait_until("three attachments", |window, _, _| {
        composer_attachments(window) == [1, 2, 3]
    });
    ui.act(|window, cx| window.hover("composer-attachment-2", cx));
    ui.shot("attached");

    ui.act(|window, cx| {
        window.input("review these", cx);
        window.press("enter", cx);
    });
    ui.wait_until("the approval card", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    let session = ui.session();
    let Entry::User(sent) = &session.entries()[0] else {
        panic!("the prompt comes first: {:?}", session.entries());
    };
    assert_eq!(sent.text(), "review these");
    let [Attachment::File(text), Attachment::File(linked), Attachment::Image(_)] =
        sent.attachments()
    else {
        panic!(
            "the files and the image, in order: {:?}",
            sent.attachments()
        );
    };
    assert_eq!(text.text(), Some("# Notes\n\nShip it.\n"));
    assert_eq!(text.path(), Some(notes));
    assert_eq!(linked.text(), None, "a binary file goes by path");
    assert_eq!(linked.path(), Some(report));
    ui.act(|window, _| {
        for n in 0..3 {
            let id = format!("user-0-attachment-{n}");
            assert!(
                window
                    .try_find(id.clone())
                    .is_some_and(|card| card.visible()),
                "{id} shows in the transcript"
            );
        }
        assert_eq!(composer_attachments(window), Vec::<u64>::new());
    });
    ui.shot("sent");
}

/// One copy offered in several forms attaches once, as the file: Windows'
/// clipboard reads an image with a file drop of it as both. The two differ
/// in colour here to show which went.
#[test]
fn a_copy_offered_as_image_and_file_attaches_once() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let saved = crate::attachments::png(64, 36, GREEN);
    let shot = dir.path().join("Screenshot 2026-12-01 000412.png");
    std::fs::write(&shot, &saved).expect("write the saved screenshot");

    let mut ui = Harness::start("paste-image-and-file", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.paste_entries(vec![
        ClipboardEntry::Image(pasted_png(64, 36, BLUE)),
        ClipboardEntry::ExternalPaths(ExternalPaths([shot].into_iter().collect())),
    ]);
    let held = |cx: &App, app: &RhoApp| {
        let draft = app.draft().expect("the draft is open");
        draft.read(cx).composer_prompt(cx)
    };
    ui.wait_until("the saved file attached", |_, cx, app| {
        image_bytes(held(cx, app).attachments()).contains(&saved.as_slice())
    });
    let app = ui.app.clone();
    let prompt = ui.cx.update(|cx| held(cx, app.read(cx)));
    ui.act(|window, _| assert_eq!(composer_attachments(window), [1], "one tile"));
    assert_eq!(image_bytes(prompt.attachments()), [saved.as_slice()]);
}

/// A daemon whose steers carry text alone, a rho from before
/// `steer_attachments`, would drop a steer's images: a message with images
/// waits for the turn to end instead, and a message sent after it waits
/// with it rather than reach the model first as a steer.
#[test]
fn images_wait_for_a_daemon_that_steers_with_text_alone() {
    let daemon = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    daemon.steer_with_text_alone();
    keep(&daemon, &[]);
    let mut ui = Harness::open(
        "image-order",
        daemon.target(),
        Some(daemon),
        Projects::default(),
    );
    ui.wait_until("the running job", |window, _, _| {
        is_visible(window, "session-local-tui-1")
    });
    ui.click("session-local-tui-1");
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::Running && !session.entries().is_empty()
    });
    ui.paste(pasted_png(160, 90, BLUE));
    ui.type_in("look at this");
    ui.click("composer-queue");
    ui.wait_until("the held message", |window, _, _| {
        is_visible(window, "unread-0")
    });
    ui.send("then fix it");
    ui.wait_for_session("both held", |session| {
        session.held().is_some_and(|held| {
            held.text() == "look at this\nthen fix it" && held.attachments().len() == 1
        })
    });
    assert_eq!(ui.fake().steers(TUI_SESSION), [], "nothing steered");
    ui.shot("held");
}

/// New session opens the project window over its draft: the user's
/// projects, not every folder rho has sessions in, the most recently used
/// first, the keyboard in its search. Search filters them, and Enter on
/// one closes the window and moves the draft's session there, and the
/// page asks what to build in it. A session's project in its title bar
/// starts a new session there with no window; the draft's own project
/// opens the window again, on that project, and Escape keeps it.
#[test]
fn a_new_session_starts_in_the_project_picked_in_its_window() {
    let launch_row: &'static str =
        format!("project-local:{}", std::env::temp_dir().display()).leak();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open(
        "project",
        daemon.target(),
        Some(daemon),
        // Added in this order; /w/a has the newer session.
        Projects::of(["/w/b", "/w/a"]),
    );
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });

    // Nothing on screen: the draft starts in the launch directory, which
    // is no project, so the window's keyboard is on the newest project.
    ui.choose_new("Session");
    ui.wait_until("the draft", draft_in(&std::env::temp_dir()));
    ui.wait_until("the project window", |window, cx, app| {
        is_visible(window, "project-local:/w/a")
            && is_visible(window, "project-local:/w/b")
            && selected_project(cx, app).as_deref() == Some("project-local:/w/a")
    });
    ui.act(|window, _| {
        let (a, b) = (
            bounds(window, "project-local:/w/a"),
            bounds(window, "project-local:/w/b"),
        );
        assert!(
            a.unwrap().origin.y < b.unwrap().origin.y,
            "/w/a has the newest session, so it comes first"
        );
        assert!(!is_visible(window, launch_row), "rho-ui adds no project");
    });
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "window");

    // Hovering a row offers Remove in place of its age.
    ui.act(|window, cx| window.hover("project-local:/w/b", cx));
    ui.wait_until("Remove on the hovered row", |window, _, _| {
        is_visible(window, "project-remove")
    });

    // The search filters, and Enter takes the row it leaves.
    ui.act(|window, cx| window.input("/w/b", cx));
    ui.wait_until("the search to filter", |window, cx, app| {
        !is_visible(window, "project-local:/w/a")
            && is_visible(window, "project-local:/w/b")
            && selected_project(cx, app).as_deref() == Some("project-local:/w/b")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.wait_until("the draft in /w/b", draft_in(Path::new("/w/b")));
    ui.wait_until("the window closed", |window, _, _| {
        !is_visible(window, "project-picker")
    });
    assert_eq!(
        ui.label("draft-headline").as_deref(),
        Some("What should we build in b?")
    );
    ui.cx.advance_clock(Duration::from_millis(300));
    shots(&mut ui, "page");
    ui.click("config-panel");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    shots(&mut ui, "panel");
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();

    // The session runs in /w/b.
    ui.send("list files");
    ui.wait_until("the session in /w/b", |_, cx, app| {
        app.active_session()
            .is_some_and(|view| view.read(cx).live().cwd == Path::new("/w/b"))
    });

    // The project in that session's title bar starts a new one there,
    // with no window.
    ui.click("title-project");
    ui.wait_until(
        "a draft in /w/b from the title bar",
        draft_in(Path::new("/w/b")),
    );
    ui.act(|window, _| {
        assert!(!is_visible(window, "project-picker"), "no window");
    });

    // The draft's own project opens the window on it; Escape keeps it.
    assert_eq!(ui.label("title-project").as_deref(), Some("Change project"));
    ui.click("title-project");
    ui.wait_until("the window on /w/b", |_, cx, app| {
        selected_project(cx, app).as_deref() == Some("project-local:/w/b")
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.wait_until("the window closed", |window, _, _| {
        !is_visible(window, "project-picker")
    });
    ui.wait_until("the draft still in /w/b", draft_in(Path::new("/w/b")));
}

/// A typed path to a worktree adds its repository's project, not the
/// worktree, and Remove takes a project off the list without picking it.
#[test]
fn a_typed_worktree_adds_its_project_and_remove_takes_one_off() {
    let dir = std::env::temp_dir().join(format!("rho-ui-projects-{}", std::process::id()));
    let (main, tree) = crate::repo::fake_worktree(&dir);
    let main = rho_ui_core::platform::canonicalize(&main).expect("the checkout exists");
    let main_row: &'static str = format!("project-local:{}", main.display()).leak();
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1", "old"]);
    let mut ui = Harness::open(
        "project-add",
        daemon.target(),
        Some(daemon),
        Projects::of(["/w/b", "/w/a"]),
    );
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.act(|window, cx| window.press("secondary-shift-n", cx));
    ui.wait_until("the draft", draft_in(&std::env::temp_dir()));

    let typed = tree.join("src").display().to_string();
    ui.act(|window, cx| window.input(&typed, cx));
    ui.wait_until("the worktree's project, selected", |window, cx, app| {
        is_visible(window, "project-typed")
            && selected_project(cx, app).as_deref() == Some("project-typed")
    });
    ui.shot("typed");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the folder chooser", |w, _, _| is_usable(w, "folder-add"));
    ui.click("folder-add");
    ui.wait_until("the draft in the checkout", draft_in(&main));
    open_project_window(&mut ui);
    ui.wait_until("the checkout listed and checked", |window, _, _| {
        checked(window, main_row) == Some(true)
    });
    ui.cx.update(|cx| {
        let roots: Vec<PathBuf> = ui
            .app
            .read(cx)
            .projects(cx)
            .iter()
            .map(|root| root.path.clone())
            .collect();
        assert_eq!(roots, [PathBuf::from("/w/b"), "/w/a".into(), main.clone()]);
    });

    // Remove takes /w/a off the list without picking it.
    ui.act(|window, cx| window.hover("project-local:/w/a", cx));
    ui.wait_until("Remove on /w/a", |window, _, _| {
        is_visible(window, "project-remove")
    });
    ui.click("project-remove");
    ui.wait_until("/w/a gone", |window, _, _| {
        !is_visible(window, "project-local:/w/a")
    });
    ui.wait_until("the draft still in the checkout", draft_in(&main));
    ui.cx.update(|cx| {
        let roots: Vec<PathBuf> = ui
            .app
            .read(cx)
            .projects(cx)
            .iter()
            .map(|root| root.path.clone())
            .collect();
        assert_eq!(roots, [PathBuf::from("/w/b"), main.clone()]);
    });
    ui.shot("removed");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Enter on a URL offers the clone; only a second Enter starts it.
/// It lands in the draft after closing the dialog without closing Settings.
#[test]
fn a_typed_git_url_clones_into_the_clone_folder() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let dir = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    crate::local::test::git(&dir, &["init", "-q", "-b", "main", "thing"]);
    let folder = dir.join("clones");
    let mut settings = Settings::default();
    settings.local_clone_folder = folder.display().to_string();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "clone",
        daemon.target(),
        Some(daemon),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            ..Machines::default()
        },
    );
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.act(|window, cx| window.press("secondary-shift-n", cx));
    ui.wait_until("the draft", draft_in(&std::env::temp_dir()));
    let url = format!("file://{}/thing", dir.display());
    ui.act(|window, cx| window.input(&url, cx));
    ui.wait_until("offer", |window, cx, app| {
        !is_visible(window, "project-clone")
            && selected_project(cx, app).as_deref() == Some("project-clone-url")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("confirm", |w, _, _| is_visible(w, "project-clone"));
    ui.settle();
    ui.shot("offered");
    // Settings, opened while it clones, stay open as the clone lands.
    ui.fake().hold(Answers::Clones);
    ui.act(|window, cx| window.press("enter", cx));
    ui.act(|window, cx| {
        window.press("escape", cx);
        window.press("secondary-,", cx);
    });
    ui.wait_until("Settings", |window, _, _| {
        is_visible(window, "settings-view")
    });
    ui.wait_for_daemon("the clone asked", |fake| fake.waiting(Answers::Clones) == 1);
    ui.fake().release(Answers::Clones);
    let clone = folder.join("thing");
    ui.wait_until("the draft in the clone", draft_in(&clone));
    ui.settle();
    ui.act(|window, _| {
        assert!(is_visible(window, "settings-view"), "Settings stay open");
    });
    assert!(clone.join(".git").is_dir(), "the clone is there");
    ui.cx.update(|cx| {
        let projects = ui.app.read(cx).projects(cx);
        assert_eq!(projects, [Place::local("/w/a"), Place::local(&clone)]);
    });
}

/// The folders in this machine's clone folder are projects without being
/// added: the list shows them beside the added ones, with no Remove, as
/// they stay while their folder does, and New session finds a folder made
/// since. Choosing one starts the draft there.
#[test]
fn the_clone_folders_folders_are_projects() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let folder = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    std::fs::create_dir(folder.join("found")).expect("a project folder");
    let row = |name: &str| -> &'static str {
        format!("project-local:{}", folder.join(name).display()).leak()
    };
    let mut settings = Settings::default();
    settings.local_clone_folder = folder.display().to_string();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "found",
        daemon.target(),
        Some(daemon),
        Machines {
            projects: Projects::of(["/w/a"]),
            settings,
            ..Machines::default()
        },
    );
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Session");
    ui.wait_until("the added and the found project", |window, _, _| {
        is_visible(window, "project-local:/w/a") && is_visible(window, row("found"))
    });
    ui.act(|window, cx| window.hover("project-local:/w/a", cx));
    ui.wait_until("Remove on the added one", |window, _, _| {
        is_visible(window, "project-remove")
    });
    ui.act(|window, cx| window.hover(row("found"), cx));
    ui.wait_until("no Remove on the found one", |window, _, _| {
        !is_visible(window, "project-remove")
    });
    ui.shot("found");

    std::fs::create_dir(folder.join("later")).expect("another project folder");
    close_project_window(&mut ui);
    ui.choose_new("Session");
    ui.wait_until("the folder made since", |window, _, _| {
        is_visible(window, row("later"))
    });
    ui.click(row("later"));
    ui.wait_until("the draft in it", draft_in(&folder.join("later")));
}

/// In a git project, the project list offers a new worktree, made only
/// when the first message goes: switching to New worktree and back makes
/// none and keeps the draft's session, and a folder git doesn't track works
/// in Local without forgetting the choice. The message then starts a session
/// in a new worktree with the draft's settings, its choice for the sessions
/// it starts too, and runs there. New drafts keep the last choice, after a
/// restart too.
#[test]
fn a_new_session_can_work_in_a_new_worktree() {
    let dir = std::env::temp_dir().join(format!("rho-ui-worktree-{}", std::process::id()));
    let (main, _) = crate::repo::fake_worktree(&dir);
    let main_row: &'static str = format!("project-local:{}", main.display()).leak();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "worktree",
        daemon.target(),
        Some(daemon),
        Projects::of([main.clone(), "/w/a".into()]),
    );
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Session");
    ui.wait_until("the project", |window, _, _| is_visible(window, main_row));
    ui.click(main_row);
    ui.wait_until(
        "the draft in the project",
        in_checkout(&main, Checkout::Local),
    );
    let opened = draft_session(&mut ui);

    // Choosing New worktree, and back, makes no worktree and keeps the
    // draft's session.
    ui.click("project-checkout");
    click_label(&mut ui, "New worktree");
    ui.wait_until(
        "New worktree chosen",
        in_checkout(&main, Checkout::NewWorktree),
    );
    ui.shot("chosen");
    ui.click("project-checkout");
    click_label(&mut ui, "Local");
    ui.wait_until("Local again", in_checkout(&main, Checkout::Local));
    assert_eq!(draft_session(&mut ui), opened, "the draft kept its session");
    assert_eq!(ui.fake().worktrees(), 0, "switching adds no worktree");

    // /w/a is no git repository, so the draft works in Local there, and
    // back in the project, in a new worktree again.
    ui.click("project-checkout");
    click_label(&mut ui, "New worktree");
    ui.wait_until("New worktree", in_checkout(&main, Checkout::NewWorktree));
    pick_project(&mut ui, "project-local:/w/a");
    ui.wait_until(
        "Local in /w/a",
        in_checkout(Path::new("/w/a"), Checkout::Local),
    );
    pick_project(&mut ui, main_row);
    ui.wait_until("back in it", in_checkout(&main, Checkout::NewWorktree));

    // With Plan mode set in the draft, and Supervised on Claude Code's
    // Sonnet for the sessions it starts, the first message starts a session
    // in a new worktree with both.
    let chosen = StartedSessionDefaults::new(
        StartedMode::Chosen(PermissionMode::Supervised),
        Some(ModelRef::new("claude-code", "sonnet")),
    )
    .on(rho_ui_core::Runtime::ClaudeCode);
    choose_in_draft(&mut ui, &chosen);
    ui.act(|window, cx| window.press("escape", cx));
    ui.send("list files");
    ui.wait_until("the session in its worktree, in Plan mode", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let view = view.read(cx);
            let cwd = view.live().cwd;
            let plan = permission_mode(view.session()) == Some(PermissionMode::Plan);
            cwd.parent() == Some(Path::new("/rho/worktrees"))
                && cwd
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("project-"))
                && plan
                && view.session().started_session_defaults() == Some(&chosen)
        })
    });
    assert_eq!(ui.fake().worktrees(), 1);
    ui.shot("running");

    // After a restart, a new draft in the project starts in a new worktree.
    let mut ui = ui.reopen_with("worktree-reopened", Projects::of([main.clone()]));
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Session");
    ui.wait_until("the project", |window, _, _| is_visible(window, main_row));
    ui.click(main_row);
    ui.wait_until("remembered", in_checkout(&main, Checkout::NewWorktree));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sets the draft's own mode to Plan, and `chosen` for the sessions it
/// starts: Supervised, on Claude Code's Sonnet.
fn choose_in_draft(ui: &mut Harness, chosen: &StartedSessionDefaults) {
    let supervised = Some(StartedMode::Chosen(PermissionMode::Supervised));
    ui.click("config-mode");
    click_label(ui, "Plan");
    ui.wait_until("Plan mode in the draft", |_, cx, app| {
        app.draft()
            .and_then(|draft| draft.read(cx).session().and_then(permission_mode))
            == Some(PermissionMode::Plan)
    });
    ui.click("config-panel");
    ui.wait_until("the switch to the sessions it starts", |window, _, _| {
        is_visible(window, "config-scope-started")
    });
    ui.click("config-scope-started");
    ui.wait_until("the sessions it starts", |window, _, _| {
        is_visible(window, "config-started-mode")
    });
    ui.click("config-started-mode");
    click_menu_item(ui, "Supervised");
    ui.wait_until("Supervised for the sessions it starts", |_, cx, app| {
        app.draft()
            .and_then(|draft| draft.read(cx).session().and_then(started_mode))
            == supervised
    });
    // The panel has the room above the page's composer: Sonnet is
    // further down its list than that.
    ui.act(|window, cx| window.input("sonnet", cx));
    ui.wait_until("Sonnet found", |window, _, _| {
        is_visible(window, "model-claude-code/sonnet")
    });
    ui.click("model-claude-code/sonnet");
    ui.wait_until("Sonnet on Claude Code for them", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            draft
                .read(cx)
                .session()
                .and_then(Session::started_session_defaults)
                == Some(chosen)
        })
    });
}

/// Whether the app shows a draft whose session is open in `dir`, to start
/// in `checkout`.
fn in_checkout(dir: &Path, checkout: Checkout) -> impl Fn(&Window, &App, &RhoApp) -> bool {
    let dir = dir.to_path_buf();
    move |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == dir
                && draft.session_key().is_some()
                && draft.checkout(cx) == checkout
        })
    }
}

/// The draft's open session.
fn draft_session(ui: &mut Harness) -> Option<SessionKey> {
    ui.cx.update(|cx| {
        let draft = ui.app.read(cx).draft().expect("a draft");
        draft.read(cx).session_key()
    })
}

/// Whether the app shows a draft for a session in `dir`.
fn draft_in(dir: &Path) -> impl Fn(&Window, &App, &RhoApp) -> bool {
    let dir = dir.to_path_buf();
    move |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).cwd().path == dir)
    }
}

/// Whether element `id` shows checked: a project row the draft's check,
/// a toggle pressed.
fn checked(window: &Window, id: &'static str) -> Option<bool> {
    window.try_find(id).and_then(|element| element.checked())
}

/// Opens the draft's project window with a click on its title bar's
/// project, unless it is open.
fn open_project_window(ui: &mut Harness) {
    let open = ui.cx.update_window(ui.window, |_, window, _| {
        is_visible(window, "project-picker")
    });
    if !open.expect("window is open") {
        ui.click("title-project");
    }
    ui.wait_until("the project window", |window, _, _| {
        is_visible(window, "project-picker")
    });
}

/// Picks `row` in the draft's project window, opening it first, and lets
/// the window fade out.
fn pick_project(ui: &mut Harness, row: &'static str) {
    open_project_window(ui);
    ui.wait_until(row, |window, _, _| is_visible(window, row));
    ui.click(row);
    ui.settle();
}

/// Closes the project window with Escape, if it is open, and lets it fade
/// out.
fn close_project_window(ui: &mut Harness) {
    ui.act(|window, cx| {
        if is_visible(window, "project-picker") {
            window.press("escape", cx);
        }
    });
    ui.settle();
    ui.wait_until("the project window closed", |window, _, _| {
        !is_visible(window, "project-picker")
    });
}

/// The project row the draft's keyboard selection is on, if any.
fn selected_project(cx: &App, app: &RhoApp) -> Option<String> {
    app.draft()?.read(cx).selected_project(cx)
}

/// Typing `/` at the start of a message, or `$` anywhere in it, opens a
/// menu of the session's commands or skills above the composer. Enter or
/// Tab completes the highlighted name and Down picks the next; Enter on a
/// name typed out sends. Escape closes the menu, and only the next Escape
/// stops the turn.
#[test]
fn the_composer_completes_commands_and_skills() {
    let mut ui = Harness::start("completion", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    // A draft offers its session's names too.
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.type_in("$");
    ui.wait_until("the draft's skills", |window, _, _| {
        is_visible(window, "completion-pstack")
    });

    ui.click("session-local-s1");
    ui.wait_for_session("its commands", |session| !session.commands().is_empty());
    let sent = ui.session().entries().len();

    ui.type_in("/");
    ui.act(|window, _| {
        assert!(is_visible(window, "completion-compact"));
        assert!(is_visible(window, "completion-prompt:review"));
        assert!(
            !is_visible(window, "completion-pstack"),
            "skills wait for a $"
        );
    });
    ui.shot("commands");

    // Enter completes a name typed in part, and sends nothing.
    ui.act(|window, cx| {
        window.input("co", cx);
        window.press("enter", cx);
    });
    assert_eq!(ui.composer_text(), "/compact ");
    ui.act(|window, _| {
        assert!(!is_visible(window, "completion-menu"), "the menu closes");
    });
    assert_eq!(ui.session().entries().len(), sent, "nothing was sent");

    // A skill completes anywhere in the message.
    ui.type_in("keep $p");
    ui.act(|window, _| {
        assert!(is_visible(window, "completion-pstack"));
        assert!(is_visible(window, "completion-prove-it-works"));
    });
    ui.shot("skills");
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("tab", cx);
    });
    assert_eq!(ui.composer_text(), "/compact keep $prove-it-works ");

    // Escape closes the menu; typing on opens it again.
    ui.type_in("$");
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, _| {
        assert!(!is_visible(window, "completion-menu"), "Escape closes it");
    });
    ui.type_in("ps");
    ui.act(|window, _| {
        assert!(is_visible(window, "completion-pstack"), "typing reopens it");
    });

    // A name typed out leaves Enter to send.
    ui.type_in("tack");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_session("the message, as typed", |session| {
        matches!(
            session.entries().get(sent),
            Some(Entry::User(m)) if m.text() == "/compact keep $prove-it-works $pstack"
        )
    });

    ui.wait_until("the turn's approval", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    ui.type_in("$p");
    ui.act(|window, cx| window.press("escape", cx));
    ui.act(|window, _| {
        assert!(!is_visible(window, "completion-menu"), "Escape closes it");
    });
    assert_eq!(
        ui.session().state(),
        &RunState::NeedsAction,
        "the turn runs on"
    );
    stop_by_key(&mut ui);
    ui.wait_for_session("two more presses to stop the turn", |session| {
        session.state() != &RunState::NeedsAction
    });
}

/// A compaction leaves a divider in the transcript saying how far the
/// context shrank. One in the middle of a turn's work stays out of the
/// working that folds when the turn ends.
#[test]
fn a_compaction_shows_as_a_divider() {
    let mut ui = Harness::start("compaction", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("/compact");
    // Entries: prompt, compaction; the reply says it again, so stays out.
    ui.wait_until("the divider", |window, _, _| {
        is_visible(window, "compaction-1")
    });
    assert_eq!(
        ui.label("compaction-1").as_deref(),
        Some("Context compacted · 263 → 65 messages · 247k → 54k tokens"),
        "COMPACTED's counts, tokens shortened"
    );
    ui.wait_for_session("the turn's end", |session| {
        session.state() == &RunState::Idle
    });
    ui.shot("divider");

    ui.send("long");
    // Entries: prompt, read, compaction, read, answer.
    ui.wait_for_session("the long turn's end", |session| {
        session.state() == &RunState::Idle && session.entries().len() == 7
    });
    assert_eq!(
        ui.session().entries()[4],
        Entry::Compaction(Compaction {
            before: ContextSize {
                messages: COMPACTED.previous_messages,
                tokens: COMPACTED.previous_tokens,
            },
            after: ContextSize {
                messages: COMPACTED.current_messages,
                tokens: COMPACTED.current_tokens,
            },
        })
    );
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the work folded, the divider not", |window, _, _| {
        is_visible(window, "worked-1")
            && !is_visible(window, "step-3")
            && !is_visible(window, "step-5")
            && is_visible(window, "compaction-4")
    });
    ui.shot("folded");
}

/// Two machines list their sessions side by side, though their daemons
/// issue the same session IDs, and each row names its machine. A session
/// opens from the daemon it is on, and a new session starts on the machine
/// its project is on. A project with a checkout on each machine lists
/// once, at the chosen machine's checkout, and choosing the other machine
/// moves the draft to its checkout there.
/// A machine that can't be reached says so with Retry while the others
/// work on. A session on another machine names it after its title.
#[test]
fn machines_list_side_by_side() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut workstation = RemoteMachine::new("workstation");
    workstation.label = "Workstation".to_owned();
    let mut settings = Settings::default();
    settings.machines = vec![workstation, RemoteMachine::new("gone")];
    let there = MachineId::remote("workstation");
    keep(&local, &["s1", "old"]);
    keep(&remote, &["s1", "old"]);
    let mut projects = Projects::default();
    projects.add(Place::new(there.clone(), "/srv/app"));
    // The same project, named for its folder, on this machine, and one
    // only this machine holds.
    projects.add(Place::local("/w/app"));
    projects.add(Place::local("/w/b"));
    let mut ui = Harness::open_with(
        "machines",
        local.target(),
        Some(local),
        Machines {
            projects,
            settings,
            remote_sockets: vec![
                ("workstation".to_owned(), remote_socket),
                ("gone".to_owned(), PathBuf::from("/nonexistent/rho.sock")),
            ],
            ..Machines::default()
        },
    );
    ui.wait_until("both machines' sessions, and Retry", |window, _, _| {
        is_visible(window, "session-local-s1")
            && is_visible(window, "session-workstation-s1")
            && is_visible(window, "session-workstation-tui-1")
            && is_visible(window, "retry-gone")
    });
    ui.act(|window, _| {
        assert!(
            is_visible(window, "session-local-s1-machine")
                && is_visible(window, "session-workstation-s1-machine"),
            "each names its machine"
        );
        assert!(
            !is_visible(window, "session-local-tui-1"),
            "only the workstation runs it"
        );
    });
    ui.shot("listed");

    open_a_local_session(&mut ui);

    // The workstation's running session replays from its own daemon.
    ui.click("session-workstation-tui-1");
    ui.wait_for_session("the workstation's turn under way", |session| {
        matches!(session.entries().last(), Some(Entry::Agent(m)) if m.text() == "Reading the parser.")
    });
    ui.cx.update(|cx| {
        let view = ui.app.read(cx).active_session().expect("a session is open");
        assert_eq!(view.read(cx).key().machine, there);
    });
    ui.shot("remote-session");

    // A new session from there starts there, and moves to the
    // workstation's project.
    let draft_at = |path| draft_at(there.clone(), path);
    ui.choose_new("Session");
    ui.wait_until("the draft's session on the workstation", draft_at("/w/a"));
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    assert!(
        remote.new_session_var(home).is_some(),
        "the workstation opened it"
    );

    close_project_window(&mut ui);
    let dir = tempfile::tempdir().expect("a temporary directory");
    let (notes, report) = notes_and_report(dir.path());
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        std::iter::once(report.clone()).collect(),
    )));
    ui.wait_until("the path in the first draft", |window, _, _| {
        composer_attachments(window).len() == 1 && !is_visible(window, "composer-refusal")
    });

    wait_for_the_workstations_projects(&mut ui);
    pick_project(&mut ui, "project-workstation:/srv/app");
    ui.wait_until(
        "the draft in the workstation's project",
        draft_at("/srv/app"),
    );
    ui.shot("draft-there");

    // Keep duplicates, including a second selection of the same path.
    ui.paste_entry(ClipboardEntry::ExternalPaths(ExternalPaths(
        [notes, report].into_iter().collect(),
    )));
    ui.wait_until("both copies and the text file", |window, _, _| {
        composer_attachments(window).len() == 3 && !is_visible(window, "composer-refusal")
    });

    choose_this_machine(&mut ui);
}

/// Opens this machine's session.
fn open_a_local_session(ui: &mut Harness) {
    ui.click("session-local-s1");
    ui.wait_until("this machine's session open", |window, _, _| {
        is_visible(window, "session-title")
    });
}

/// Waits for the project window of a draft on the workstation: `app`
/// once, at the workstation's checkout, and /w/b, which only this machine
/// holds, at its checkout here.
fn wait_for_the_workstations_projects(ui: &mut Harness) {
    open_project_window(ui);
    ui.wait_until(
        "the workstation's checkout, and /w/b here",
        |window, _, _| {
            is_visible(window, "project-workstation:/srv/app")
                && is_visible(window, "project-local:/w/b")
                && !is_visible(window, "project-local:/w/app")
        },
    );
}

/// Chooses this machine under the composer, which moves the draft from
/// the workstation's checkout of `app` to this machine's. The window then
/// lists `app` once, here. The workstation cannot clone /w/b without
/// a remote, but is available again in `app`.
fn choose_this_machine(ui: &mut Harness) {
    ui.click("project-machine");
    click_menu_item(ui, "local");
    ui.wait_until(
        "the draft in this machine's checkout",
        draft_at(MachineId::local(), "/w/app"),
    );
    open_project_window(ui);
    ui.act(|window, _| {
        assert_eq!(checked(window, "project-local:/w/app"), Some(true));
        assert!(!is_visible(window, "project-workstation:/srv/app"));
    });

    pick_project(ui, "project-local:/w/b");
    ui.wait_until("the draft in /w/b", draft_at(MachineId::local(), "/w/b"));
    ui.click("project-machine");
    ui.settle();
    ui.act(|window, _| {
        assert!(is_visible(window, "machine-workstation"));
        let machine = window
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .find(|item| item.label() == Some("Workstation"))
            .expect("the workstation");
        assert_eq!(machine.disabled(), Some(true));
    });
    ui.act(|w, cx| w.press("escape", cx));
    ui.settle();
    pick_project(ui, "project-local:/w/app");
    ui.wait_until(
        "the draft in /w/app",
        draft_at(MachineId::local(), "/w/app"),
    );
    ui.click("project-machine");
    click_menu_item(ui, "Workstation");
    ui.wait_until(
        "the draft back on the workstation",
        draft_at(MachineId::remote("workstation"), "/srv/app"),
    );
}

/// Whether the draft is open at `path`, with its session made on `machine`.
fn draft_at(
    machine: MachineId,
    path: &'static str,
) -> impl Fn(&Window, &App, &RhoApp) -> bool + 'static {
    move |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == Path::new(path)
                && draft
                    .session_key()
                    .is_some_and(|key| key.machine == machine)
        })
    }
}

/// Writes a text file, which a message carries whole, and a PDF, which
/// goes by its path, in `dir`.
fn notes_and_report(dir: &Path) -> (PathBuf, PathBuf) {
    let notes = dir.join("notes.md");
    let report = dir.join("report.pdf");
    std::fs::write(&notes, "# Notes\n").expect("write the notes");
    std::fs::write(&report, b"%PDF-1.7\n\x00\xff binary").expect("write the report");
    (notes, report)
}

/// A machine added on the Machines page connects at once, and its sessions
/// list beside this machine's under its host until it has a label; removing
/// it takes them off the list.
#[test]
fn a_machine_added_in_settings_lists_its_sessions() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    keep(&local, &["s1", "old"]);
    keep(&remote, &["s1"]);
    let mut ui = Harness::open_with(
        "add-machine",
        local.target(),
        Some(local),
        Machines {
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    ui.wait_until("this machine's sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "session-local-s1-machine"),
            "with one machine, rows name none"
        );
    });

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    machines::inspect_machine(&mut ui, "local");
    // This machine's clone folder applies as typed, trimmed, and empty
    // means the default, which the field then shows.
    click_label(&mut ui, "Clone folder on local");
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("~/my ", cx);
    });
    ui.act(|window, cx| window.input("code ", cx));
    ui.cx.update(|cx| {
        assert_eq!(cx.global::<Settings>().local_clone_folder, "~/my code");
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().local_clone_folder, ""));

    machines::open_add_machine(&mut ui);
    ui.click("add-machine");
    ui.cx.update(|cx| {
        assert!(
            cx.global::<Settings>().machines.is_empty(),
            "an empty host is refused"
        );
    });
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("box", cx));
    ui.click("add-machine");
    add_setup::leave_setup(&mut ui);
    ui.wait_until("the box's sessions", |window, _, _| {
        is_visible(window, "session-box-s1") && is_visible(window, "remove-machine-box")
    });
    ui.cx.update(|cx| {
        let hosts: Vec<String> = cx
            .global::<Settings>()
            .machines
            .iter()
            .map(|machine| machine.id.to_string())
            .collect();
        assert_eq!(hosts, ["box"]);
    });
    ui.act(|window, _| {
        assert!(
            is_visible(window, "session-box-s1-machine"),
            "with two machines, rows name theirs"
        );
    });
    ui.shot("added");
    // Back off the user's own clone folder, as the harness keeps it.
    ui.cx.update(|cx| {
        crate::settings::update(cx, |settings| {
            "/nonexistent/clones".clone_into(&mut settings.local_clone_folder);
        });
    });

    ui.click("remove-machine-box");
    shot_dialog(&mut ui, "Remove", "remove");
    ui.click("confirm-ok");
    ui.wait_until("the box's sessions gone", |window, _, _| {
        !is_visible(window, "session-box-s1") && is_visible(window, "session-local-s1")
    });
    ui.cx
        .update(|cx| assert_eq!(cx.global::<Settings>().machines, []));
}

/// Rho settings are grouped across tabs from the machine’s schema. A
/// switch flipped there changes the daemon's `config.toml`, and a hand
/// edit of the file shows up on the open page. The reset button asks once
/// for the settings it would reset, those the search shows, and resets no
/// other.
#[test]
fn rho_settings_write_and_follow_the_daemon() {
    let fake = FakeDaemon::start(Script::default());
    keep(&fake, &["s1", "old"]);
    let mut ui = Harness::open("rho-settings", fake.target(), None, Projects::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Advanced");
    let compact = "setting-general.auto_compact";
    let switch_is = |on: bool| {
        move |window: &Window, _: &App, _: &RhoApp| {
            window
                .try_find(compact)
                .is_some_and(|switch| switch.visible() && switch.checked() == Some(on))
        }
    };
    ui.wait_until("Auto-compact on, its default", switch_is(true));
    ui.shot("general");

    ui.click(compact);
    ui.wait_until("the switch off", switch_is(false));
    ui.wait_until("the daemon's file turned it off", |_, _, _| {
        fake.agent_setting("general.auto_compact") == Some(SettingValue::Bool(false))
    });

    fake.edit_agent_setting("general.auto_compact", SettingValue::Bool(true));
    ui.wait_until("the hand edit on the page", switch_is(true));
    ui.shot("edited");
    open_settings_page(&mut ui, "Agents");
    let mode = "setting-behavior.permission_mode";
    let plan = "setting-behavior.permission_mode-plan";
    let mut direct = false;
    ui.act(|window, _| direct = is_visible(window, plan));
    if direct {
        ui.click(plan);
    } else {
        ui.click(mode);
        ui.act(|window, cx| window.input("plan", cx));
        ui.act(|window, cx| window.press("enter", cx));
    }
    ui.wait_until("saved permission mode", |window, _, _| {
        (window
            .try_find(plan)
            .is_some_and(|field| field.checked() == Some(true))
            || window
                .try_find(mode)
                .is_some_and(|field| field.value() == Some("Plan")))
            && fake.agent_setting("behavior.permission_mode")
                == Some(SettingValue::Text("plan".into()))
    });
    open_settings_page(&mut ui, "Advanced");
    ui.click(compact);
    ui.wait_until("the switch off again", |_, _, _| {
        fake.agent_setting("general.auto_compact") == Some(SettingValue::Bool(false))
    });
    ui.click("reset");
    shot_dialog(&mut ui, "Reset", "reset-all");
    assert!(
        ui.labels_seen().contains("Reset Auto-compact?"),
        "only the current tab’s override is reset: {}",
        ui.labels_seen()
    );
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("permission mode", cx));
    ui.click("reset");
    shot_dialog(&mut ui, "Reset", "reset-one");
    ui.click("confirm-ok");
    ui.wait_until("the permission mode reset", |_, _, _| {
        fake.agent_setting("behavior.permission_mode") == Some(SettingValue::Text("auto".into()))
    });
    assert_eq!(
        fake.agent_setting("general.auto_compact"),
        Some(SettingValue::Bool(false)),
        "a setting the search hides stays, and Cancel reset neither"
    );
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.press("escape", cx));
    search_settings(&mut ui, "Title model");
    scale_window(&mut ui, 125, (960., 720.));
    ui.shot("narrow");
    ui.wait_until("search reveals the title model", |window, _, _| {
        window
            .try_find("setting-general.title_model")
            .is_some_and(|field| {
                window
                    .find("settings-view")
                    .bounds()
                    .contains(&field.bounds().center())
            })
    });
    ui.shot("models");
}

/// A model setting picks from the models the daemon lists, and its picker
/// follows the daemon's list when a sign-in or a refresh changes it.
#[test]
fn a_model_setting_picks_from_the_daemons_models() {
    let mut ui = Harness::start("model-setting", Script::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Advanced");
    let picker = "setting-general.title_model";
    let shows = |model: &'static str| {
        move |window: &Window, _: &App, _: &RhoApp| {
            let picker = window
                .try_find(picker)
                .filter(gpui_kit::test::ElementSnapshot::visible);
            picker.is_some_and(|picker| picker.label().is_some_and(|label| label.ends_with(model)))
        }
    };
    let fake_model = |model: &str| {
        Some(SettingValue::Model(ModelSelection::Rho {
            provider: "fake".to_owned(),
            model: model.to_owned(),
        }))
    };
    ui.wait_until("the default model picked", shows("Small"));

    // Opens the picker and clicks `model`'s row once it is listed.
    let pick = |ui: &mut Harness, model: &str| {
        ui.click(picker);
        let row = format!("model-fake/{model}");
        ui.wait_until(&format!("{model} listed"), |window, _, _| {
            is_visible(window, row.clone())
        });
        // Past the menu's entrance, for the screenshot.
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.shot(&format!("listed-{model}"));
        ui.act(|window, cx| window.click(row, cx));
    };
    pick(&mut ui, "large");
    ui.wait_until("Large picked", shows("Large"));
    ui.wait_for_daemon("the daemon's file holds it", |fake| {
        fake.agent_setting("general.title_model") == fake_model("large")
    });
    ui.shot("picked");

    // A sign-in elsewhere reaches another model.
    ui.fake()
        .set_models(&[("small", "Small"), ("large", "Large"), ("tiny", "Small")]);
    pick(&mut ui, "tiny");
    ui.wait_until("the new model picked", shows("fake/tiny"));
    ui.wait_for_daemon("the daemon's file holds it", |fake| {
        fake.agent_setting("general.title_model") == fake_model("tiny")
    });
}

/// A new session whose model has no credentials opens anyway, signed
/// out, and offers its sign-in above the composer: a key the provider
/// refuses says why and saves nothing; one it couldn't check signs the
/// daemon in, but the card stays to say so until dismissed.
#[test]
fn a_signed_out_session_signs_in_from_its_card() {
    let mut ui = Harness::start(
        "sign-in-card",
        Script {
            signed_out: true,
            ..Script::default()
        },
    );
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.choose_new("Session");
    ui.wait_until("the sign-in card", |window, _, _| {
        is_visible(window, "draft-view") && is_visible(window, "sign-in-card")
    });

    ui.click("sign-in-key");
    ui.act(|window, cx| {
        window.input(REFUSED_KEY, cx);
        window.press("enter", cx);
    });
    ui.wait_until("the refusal", |window, _, _| {
        is_visible(window, "sign-in-note")
    });
    assert!(!ui.fake().signed_in(KEY_AUTH));
    ui.shot("refused");

    ui.click("sign-in-key");
    ui.act(|window, cx| window.input(UNCHECKED_KEY, cx));
    ui.click("sign-in-save");
    ui.wait_for_daemon("the key saved", |fake| fake.signed_in(KEY_AUTH));
    ui.wait_until("the card saying it went unchecked", |window, _, _| {
        is_visible(window, "sign-in-dismiss") && is_visible(window, "sign-in-note")
    });
    ui.shot("unchecked");
    for percent in [100, 150] {
        scale_window(&mut ui, percent, (1200., 800.));
        assert_eq!(
            ui.bounds_of("sign-in-dismiss").size.height,
            ui.bounds_of("sign-in-save").size.height,
            "the sign-in card's actions at {percent}%",
        );
    }

    ui.click("sign-in-dismiss");
    ui.wait_until("the card gone", |window, _, _| {
        is_visible(window, "draft-view") && !is_visible(window, "sign-in-card")
    });
}

/// Settings → Providers lists only the profiles signed in. Add provider
/// offers the rest: an account's login starts as it is picked, showing
/// its page until the provider approves it; a profile signed out leaves
/// the list, an API key's once the user confirms, and one picked but not
/// signed in can be removed again.
#[test]
fn providers_add_a_login_and_sign_out() {
    let fake = FakeDaemon::start(Script::default());
    fake.use_default_store();
    let mut ui = Harness::open("providers", fake.target(), Some(fake), Projects::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Models");
    ui.wait_until("only the signed-in profile listed", |window, _, _| {
        is_visible(window, "providers-fake-api-key-logout")
            && is_visible(window, "providers-add")
            && !is_visible(window, "providers-fake-login")
    });
    ui.shot("listed");

    ui.click("providers-store-os");
    ui.wait_for_daemon(
        "the default store explicitly saved",
        FakeDaemon::os_store_chosen,
    );
    ui.wait_until("OS keyring selected", |window, _, _| {
        window
            .try_find("providers-store-os")
            .is_some_and(|store| store.checked() == Some(true))
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("add provider", cx));
    ui.wait_until("Add provider in Settings search", |window, _, _| {
        is_visible(window, "providers-add") && !is_visible(window, "providers-store-os")
    });
    ui.click("providers-add");
    ui.act(|window, cx| window.input("pro", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "providers-fake-login-prompt")
    });
    ui.shot("login");
    ui.fake().approve_login();
    ui.wait_until("signed in", |window, _, _| {
        is_visible(window, "providers-fake-login-logout")
            && !is_visible(window, "providers-fake-login-prompt")
    });
    assert!(ui.fake().signed_in(LOGIN_AUTH));

    ui.click("providers-fake-login-logout");
    ui.wait_until("the login off the list", |window, _, _| {
        !is_visible(window, "providers-fake-login")
    });
    assert!(!ui.fake().signed_in(LOGIN_AUTH));

    ui.click("providers-fake-api-key-logout");
    shot_dialog(&mut ui, "Cancel", "sign-out");
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert!(ui.fake().signed_in(KEY_AUTH), "Cancel keeps the key");
    ui.click("providers-fake-api-key-logout");
    ui.click("confirm-ok");
    ui.wait_until("the profile off the list", |window, _, _| {
        !is_visible(window, "providers-fake-api-key")
    });
    assert!(!ui.fake().signed_in(KEY_AUTH));

    ui.click("providers-add");
    ui.act(|window, cx| window.input("other", cx));
    ui.settle();
    ui.shot("menu");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the key's box", |window, _, _| {
        is_visible(window, "providers-fake-other-key-save")
    });
    ui.shot("adding");
    ui.click("providers-fake-other-key-remove");
    ui.wait_until("the profile off the list again", |window, _, _| {
        !is_visible(window, "providers-fake-other-key") && is_visible(window, "providers-add")
    });
    ui.click("providers-add");
    ui.act(|window, cx| window.input(KEY_AUTH, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until(
        "the signed-out provider can be added again",
        |window, _, _| is_visible(window, "providers-fake-api-key-save"),
    );
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod video;
