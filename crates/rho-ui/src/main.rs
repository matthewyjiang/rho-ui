//! rho-ui: the desktop UI for the rho coding agent.
//!
//! `rho-ui [DIR] [--rho PROGRAM]` opens one window. DIR is where new
//! sessions start, a project with none yet (see [`LaunchDir`]; without it,
//! the current directory, or home when opened from the desktop: see
//! [`default_workspace`]); PROGRAM is the `rho` that
//! starts the daemon when none runs (default: `rho` on `PATH`).
//!
//! Built for wasm, it is rho-ui's web build instead, which `rho-ui serve`
//! serves to a browser; `web.rs` starts it.

// A release on Windows is a GUI program, so starting it opens no console
// window beside its own; its command-line errors then show nowhere. Debug
// builds keep the console, for their logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod added_dirs;
mod agent_sign_in;
mod app;
#[cfg(target_os = "macos")]
mod app_menu;
mod app_update;
mod attachments;
mod attention;
mod auths;
mod background;
mod badge;
mod bot;
mod bot_face;
mod brand;
mod cloning;
mod code_spans;
mod composer;
mod configured;
mod confirm;
mod copy_image;
mod decoded;
mod design;
mod desktop;
mod download;
mod draft;
mod emoji;
mod experimental;
mod failure;
mod figures;
mod fold;
mod folder_chooser;
mod folders;
mod forge;
#[cfg(any(target_family = "wasm", test))]
mod guest;
mod hang_point;
mod held_menu;
mod highlight;
mod in_view;
mod input_card;
#[cfg(test)]
mod key_watch;
mod keys;
mod kinetic;
mod lightbox;
mod line_ends;
mod link;
mod link_menu;
mod live;
mod live_diff;
#[cfg(test)]
mod local;
mod logos;
mod machine_icon;
mod machines;
mod mcp_return;
mod mcp_sign_in;
mod mcp_status;
mod menus;
mod missing_hooks;
mod model_refresh;
mod motion;
mod new_menu;
mod no_project;
mod on_reach;
mod onboarding;
mod panels;
mod parts;
mod path_links;
mod pele;
mod pictures;
mod plain;
mod plan;
mod pr_mark;
mod previews;
mod project_icon;
mod project_picker;
mod project_stack;
mod projects;
mod provider_form;
mod pull_requests;
mod repo;
mod rho_install;
mod rho_settings;
mod right_panel;
mod row_keys;
mod scroll_keys;
mod segmented;
#[cfg(unix)]
mod serve;
mod session_search;
mod session_settings;
mod session_view;
mod settings;
mod settings_sync;
mod settings_view;
mod shared_changes;
mod shared_setup;
mod sidebar;
mod sign_in;
mod site_icon;
mod status_mark;
mod store;
mod surface_view;
mod themes;
mod time;
mod title_bar;
mod tooltip;
mod transcript;
mod triggers;
mod typed;
#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "tests size the window and place the pointer in pixels"
)]
mod ui_tests;
mod unsaved_files;
mod unsent;
mod updates;
mod usage;
mod view_focus;
#[cfg(target_family = "wasm")]
mod web;
mod web_gaps;
mod web_keys;
mod web_link;
mod wide_tables;
mod window_chrome;
mod window_fit;
#[cfg(not(target_family = "wasm"))]
mod window_geometry;
mod words;
mod work;
mod workspaces;
mod worktrees;

#[cfg(not(target_family = "wasm"))]
use std::path::{Path, PathBuf};
use std::{borrow::Cow, rc::Rc, sync::Arc};

use gpui_kit::component::input::{Copy, Enter, Paste, Replace};
use gpui_kit::AppContext as _;
#[cfg(not(target_family = "wasm"))]
use gpui_kit::QuitMode;
use gpui_kit::{
    px, size, Action, App, AssetSource, Axis, DevicePixels, KeyBinding, KeyBindingContextPredicate,
    NoAction, SharedString, SvgSize, Unbind, WindowBounds, WindowOptions,
};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{DaemonTarget, Keychain, RhoInstall};
// The sidebar's model lives in rho-ui-core, which the phone app shares;
// these keep its paths (`crate::session_list`, `crate::shelf`) as they were.
use rho_ui_core::session_list::{self, shelf};

#[cfg(not(target_family = "wasm"))]
use crate::{
    app::LaunchDir,
    attention::Notifier,
    machines::{RemoteMachine, Targets},
};
use crate::{
    app::{LaunchConfig, RhoApp},
    keys::{in_page, in_tab, mac_keys},
    project_picker::LastCheckout,
    projects::Projects,
    right_panel::{Direction, PaneCommand, PanelLayout, TerminalShortcut, BROWSER_KEY_CONTEXT},
    settings::Settings,
    sidebar::SidebarState,
    store::StateDb,
};

fn bind_app_keys(cx: &mut App) {
    let mac = mac_keys(cx);
    // In a page, these are the browser's: its search bar, Print, the
    // address bar, and its own Back.
    if !in_page(cx) {
        cx.bind_keys([
            shortcut("secondary-k", ShowCommands, Some("RhoApp"), cx),
            shortcut("secondary-p", FilterSessions, Some("RhoApp"), cx),
            shortcut("secondary-l", FocusPrompt, Some("RhoApp"), cx),
            // Each platform's Back. Kit's text fields bind Cmd+[ on macOS to
            // outdent, which the composer passes up; off macOS, Alt+Left is
            // free in them, and the shell's and the page's own.
            shortcut(
                if mac { "cmd-[" } else { "alt-left" },
                GoBack,
                Some("RhoApp"),
                cx,
            ),
            // A page has nothing to quit.
            shortcut("secondary-q", Quit, None, cx),
        ]);
        if !mac {
            for context in ["Terminal", BROWSER_KEY_CONTEXT] {
                cx.bind_keys(
                    ["ctrl-k", "ctrl-p", "ctrl-l", "alt-left"]
                        .map(|key| KeyBinding::new(key, NoAction, Some(context))),
                );
            }
        }
    }
    // A browser opens a window with these, private with Shift.
    if !in_tab(cx) {
        cx.bind_keys([
            // Keep the old shortcut first: Kit shows the last one in New.
            shortcut("secondary-shift-n", NewSession, Some("RhoApp"), cx),
            shortcut("secondary-n", NewSession, Some("RhoApp"), cx),
        ]);
    }
    if in_page(cx) && mac {
        // A Mac's browser names a key by what it types, which with Option
        // held is this for B. Bound before the B it stands for, whose name
        // the button's tooltip shows.
        cx.bind_keys([shortcut("cmd-alt-∫", ToggleRightPanel, Some("RhoApp"), cx)]);
    }
    // A terminal whose shell is gone takes only Tab, to go to Restart, and copy.
    cx.bind_keys([
        KeyBinding::new("tab", NoAction, Some("StoppedTerminal")),
        KeyBinding::new(
            if mac { "cmd-c" } else { "ctrl-shift-c" },
            Copy,
            Some("StoppedTerminal"),
        ),
    ]);
    cx.bind_keys([
        shortcut("secondary-,", OpenSettings, Some("RhoApp"), cx),
        // Everywhere, dialogs too, or a browser would save the page.
        shortcut("secondary-s", SaveFile, None, cx),
        shortcut("secondary-b", ToggleSidebar, Some("RhoApp"), cx),
        // Finder's Get Info.
        shortcut("secondary-i", ShowProject, Some("RhoApp"), cx),
        shortcut("secondary-alt-b", ToggleRightPanel, Some("RhoApp"), cx),
        shortcut("secondary-f", FindInTranscript, Some("RhoApp"), cx),
        shortcut("secondary-shift-f", SearchSessions, Some("RhoApp"), cx),
        shortcut("secondary-shift-l", AddToPrompt, Some("RhoApp"), cx),
        // Only where a session has the keyboard: a terminal beside it takes
        // these keys itself.
        shortcut("alt-up", PreviousTurn, Some("SessionView"), cx),
        shortcut("alt-down", NextTurn, Some("SessionView"), cx),
    ]);
    if mac {
        // Kit's file editor takes Cmd+Shift+F to replace, which Cmd+F has a
        // button for. `NoAction` would take it from [`SearchSessions`] too.
        let replace = Unbind(Replace.name().into());
        cx.bind_keys([KeyBinding::new("cmd-shift-f", replace, Some("Input"))]);
    }
}

gpui_kit::actions!(
    rho_ui,
    [
        /// Start a session, choosing its project in the project window.
        NewSession,
        /// Start a lead.
        NewLead,
        /// Choose a name, look and machine for a new bot.
        NewBot,
        /// Choose an app command.
        ShowCommands,
        /// Filter sessions by title or name.
        FilterSessions,
        /// Go back to the session above the one on screen.
        GoBack,
        /// Show the card of the projects in the title bar, or close it.
        ShowProject,
        /// Return to the main prompt.
        FocusPrompt,
        /// Add what is selected to the message, as a quote.
        AddToPrompt,
        /// Stop the running turn in the focused session.
        StopTurn,
        /// Cycle output streaming without saving.
        CycleStreaming,
        /// Find text in the focused session's transcript.
        FindInTranscript,
        /// Go to the turn before the one on screen.
        PreviousTurn,
        /// Go to the turn after the one on screen.
        NextTurn,
        /// Go to the next of what waits for the user in the conversation.
        NextNeedsYou,
        /// Find the saved sessions whose conversation holds some text.
        SearchSessions,
        /// Open settings.
        OpenSettings,
        /// Open settings at the switch that trusts the hooks of the
        /// projects on the machine of the session on screen.
        OpenHookTrust,
        /// Open settings at the bot of the machine of the session on screen.
        OpenBotSettings,
        /// Collapse the sidebar to its rail, or open it again.
        ToggleSidebar,
        /// Show the right panel, or hide it.
        ToggleRightPanel,
        /// Save the file the right panel shows.
        SaveFile,
        /// Quit the app.
        Quit
    ]
);

// Icons GPUI Kit's default bundle leaves out, borrowed from its full catalog.
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowLeftRight,
        Webhook,
        Dices,
        Pipette,
        GitBranch,
        GitFork,
        FolderGit2,
        Download,
        AlarmClock,
        Archive,
        SquarePen,
        CircleDashed,
        // A reaction no font has.
        FaceSlightlySmiling,
        FaceSlightlySmilingPlus,
        Reply,
        // The onboarding's login page and machine chip.
        ArrowUpRight,
        Server,
        Terminal,
        Brain,
        Wrench,
        // A panel's own icon.
        Hammer,
        Shield,
        Zap,
        CornerDownRight,
        CornerDownLeft,
        Clock,
        ListChecks,
        ListEnd,
        Plug,
        Workflow,
        Cog,
        Paperclip,
        FileCode,
        FileBraces,
        FileSpreadsheet,
        FileArchive,
        FileImage,
        ListFilter,
        Server,
        Layers,
        Timer,
        MessageCircleQuestionMark,
        SkipForward,
        FileDiff,
        FolderPlus,
        Columns2,
        Rows2,
        ClipboardPaste,
        ListTree,
        Pencil,
        Pin,
        PinOff,
        Circle,
        CircleDot,
        Trash,
        ZoomIn,
        ZoomOut,
        Scan,
        RotateCcw,
        ImageOff,
        Hourglass,
        GitCommitHorizontal,
        Package,
        Tag,
        GitPullRequest,
        GitPullRequestDraft,
        GitPullRequestClosed,
        GitMerge,
        CircleMinus,
        CircleSlash,
        MessageSquare,
        MessagesSquare,
        Link,
        Unlink,
        KeyRound,
        // Sign in, on an MCP server that waits for an OAuth sign-in.
        LogIn,
        TextQuote,
        FoldVertical,
        LayoutList,
        NotebookText,
        // The right panel's Context surface.
        Gauge,
        Keyboard,
        // The transcript's handoff notice.
        ArrowRightLeft,
        // Messages from a Discord channel, and its channels to add.
        Hash,
        // The key that takes the suggested next message.
        ArrowRightToLine,
        // Before a session goes on in Bypass.
        ShieldOff,
        // Settings → Plugins.
        Puzzle,
        // The Updates entry and dialog (`updates.rs`).
        AppWindow,
        CircleArrowUp,
        // Machine icons (`machine_icon.rs`) the lines above and Kit's
        // default bundle leave out.
        Laptop,
        Monitor,
        PcCase,
        Database,
        Cloud,
        Container,
        Box,
        Gpu,
        CircuitBoard,
        Microchip,
        Briefcase,
        GraduationCap,
        FlaskConical,
        Gamepad2,
        Smartphone,
        Triangle,
        Hexagon,
        Diamond,
        // Settings' Prompts page.
        ScrollText,
        // The folder chooser's messages: no match, a machine away.
        SearchX,
        Unplug,
        MousePointer2,
        // The A2UI basic catalog's icons, for surfaces (`surface_view.rs`).
        BellOff,
        CalendarDays,
        Camera,
        CircleQuestionMark,
        CreditCard,
        FastForward,
        Film,
        House,
        Image,
        Lock,
        LockOpen,
        Mail,
        MapPin,
        Music,
        Phone,
        Printer,
        Rewind,
        Send,
        Share2,
        ShoppingCart,
        SkipBack,
        SquareDashed,
        StarHalf,
        Ticket,
        Upload,
        Volume,
        Volume1,
        Volume2,
        VolumeX,
        X,
        // Settings > Panels.
        PanelsTopLeft
    ]
);

// GPUI Kit's default bundle, which its own components draw from too. Named
// here because in a browser Kit's own bundle fetches each icon as it is first
// drawn, and draws nothing in its place until something else redraws. In the
// page they add 7 kB, gzipped. Still so in GPUI Kit 1.1.0.
gpui_kit::assets::icon_assets!(
    KitIcons,
    [
        ALargeSmall,
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        Asterisk,
        Ban,
        BatteryCharging,
        BatteryFull,
        BatteryLow,
        BatteryMedium,
        BatteryWarning,
        Battery,
        Bell,
        BookOpen,
        Bot,
        Building2,
        Calendar,
        CaseSensitive,
        ChartPie,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        ChevronsUpDown,
        CircleAlert,
        CircleCheck,
        CircleUser,
        CircleX,
        Close,
        Copy,
        Cpu,
        Dash,
        Delete,
        EllipsisVertical,
        Ellipsis,
        ExternalLink,
        EyeOff,
        Eye,
        FileText,
        File,
        FolderClosed,
        FolderOpen,
        Folder,
        Frame,
        GalleryVerticalEnd,
        Github,
        Globe,
        HardDrive,
        HeartOff,
        Heart,
        Inbox,
        Info,
        Inspector,
        LayoutDashboard,
        LoaderCircle,
        Loader,
        Map,
        Maximize,
        MemoryStick,
        Menu,
        Mic,
        Minimize,
        Minus,
        Moon,
        Network,
        Palette,
        PanelBottomOpen,
        PanelBottom,
        PanelLeftClose,
        PanelLeftOpen,
        PanelLeft,
        PanelRightClose,
        PanelRightOpen,
        PanelRight,
        Pause,
        Play,
        Plus,
        Redo2,
        Redo,
        RefreshCw,
        Replace,
        ResizeCorner,
        RotateCw,
        Search,
        Settings2,
        Settings,
        SortAscending,
        SortDescending,
        SquareTerminal,
        Square,
        StarFill,
        StarOff,
        Star,
        Sun,
        ThumbsDown,
        ThumbsUp,
        TriangleAlert,
        Undo2,
        Undo,
        User,
        // In the bundle from GPUI Kit 1.1.0 on.
        WholeWord,
        WindowClose,
        WindowMaximize,
        WindowMinimize,
        WindowRestore
    ]
);

/// Every icon the app draws: [`KitIcons`], [`ExtraIcons`], and its own.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        #[cfg(target_family = "wasm")]
        if let Some(font) = web::svg_font(path) {
            return Ok(Some(font));
        }
        if let Some(bundled) = brand::asset(path)
            .or_else(|| logos::asset(path))
            .or_else(|| live::asset(path))
            .or_else(|| bot_face::asset(path))
        {
            return Ok(Some(Cow::Borrowed(bundled)));
        }
        match ExtraIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => KitIcons.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = KitIcons.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

#[cfg(not(target_family = "wasm"))]
const USAGE: &str = "usage: rho-ui [DIR] [--rho PROGRAM]
       rho-ui serve [--help]   Rho UI in a browser";

/// Parses `[DIR] [--rho PROGRAM]`, for the Rho of `rho_home`. Returns the
/// usage text on bad input.
#[cfg(not(target_family = "wasm"))]
fn parse_args(
    args: impl IntoIterator<Item = String>,
    rho_home: Option<PathBuf>,
) -> Result<LaunchConfig, String> {
    let mut args = args.into_iter().peekable();
    let plain = args.peek().is_none();
    let mut dir: Option<PathBuf> = None;
    let mut rho = PathBuf::from("rho");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rho" => {
                rho = args
                    .next()
                    .ok_or_else(|| format!("missing program after --rho\n{USAGE}"))?
                    .into();
            }
            "-h" | "--help" => return Err(USAGE.to_owned()),
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}\n{USAGE}")),
            path if dir.is_none() => dir = Some(PathBuf::from(path)),
            extra => return Err(format!("unexpected argument {extra}\n{USAGE}")),
        }
    }
    let dir = if let Some(dir) = dir {
        let workspace = rho_ui_core::platform::canonicalize(&dir)
            .map_err(|error| format!("can't open {}: {error}", dir.display()))?;
        if !workspace.is_dir() {
            return Err(format!("{} is not a directory", workspace.display()));
        }
        LaunchDir::Given(workspace)
    } else {
        let cwd = std::env::current_dir()
            .and_then(|cwd| rho_ui_core::platform::canonicalize(&cwd))
            .map_err(|error| format!("can't read the current directory: {error}"))?;
        let exe = std::env::current_exe()
            .and_then(|exe| rho_ui_core::platform::canonicalize(&exe))
            .ok();
        LaunchDir::Default(default_workspace(
            cwd,
            exe.as_deref().and_then(Path::parent),
        ))
    };
    let daemon = DaemonTarget::Home {
        home: rho_home.ok_or("can't find Rho's home: set RHO_HOME or HOME")?,
        rho: rho.clone(),
    };
    Ok(LaunchConfig {
        plain,
        tab: None,
        dir,
        local: Targets {
            rho: Some(RhoInstall::Here {
                rho,
                daemon: daemon.clone(),
            }),
            daemon,
        },
        connecting: None,
        remote: Rc::new(|remote: &RemoteMachine| remote.targets(&Keychain::Os)),
        keychain: Keychain::Os,
        notifier: Notifier::System,
    })
}

/// Where new sessions start with no DIR given: `cwd`, unless it's a folder
/// that only a launch from the desktop leaves, which no one means to work
/// in: the filesystem's root, as Finder and the Dock give, or the
/// program's own folder, as Explorer gives. Then `None`, the home folder.
#[cfg(not(target_family = "wasm"))]
fn default_workspace(cwd: PathBuf, exe_dir: Option<&Path>) -> Option<PathBuf> {
    let from_desktop = cwd.parent().is_none() || exe_dir == Some(cwd.as_path());
    (!from_desktop).then_some(cwd)
}

#[cfg(target_family = "wasm")]
fn main() {
    web::main();
}

#[cfg(not(target_family = "wasm"))]
#[expect(
    clippy::print_stderr,
    reason = "a command-line error goes to stderr before any window exists"
)]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    // Only here, so that no test finds this machine's Rho and acts on the
    // user's own sessions: one that runs this program gives it another home.
    let rho_home = rho_ui_core::platform::rho_home();
    if args.peek().is_some_and(|arg| arg == "serve") {
        #[cfg(unix)]
        return serve::main(args.skip(1), rho_home);
        #[cfg(not(unix))]
        {
            eprintln!("rho-ui serve runs on Unix only");
            return std::process::ExitCode::FAILURE;
        }
    }
    let launch = match parse_args(args, rho_home) {
        Ok(launch) => launch,
        Err(message) => {
            eprintln!("{message}");
            // scripts/install.sh and install.ps1 take 2 from `--help` to
            // mean the binary loads.
            return std::process::ExitCode::from(2);
        }
    };

    // Quit with the window, on macOS too, where GPUI's default keeps the
    // app running with none: rho-ui has one window and no menu bar or Dock
    // menu to open another.
    let app = gpui_kit::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    // GPUI's restart, which restarts into an update on Windows
    // (`app_update.rs`), starts the program with this one's arguments.
    #[cfg(windows)]
    let app = app.with_restart_arguments(std::env::args_os().skip(1).collect());
    app.run(move |cx| {
        open_app(
            launch,
            &StateDb::open(),
            Settings::load(),
            themes::CustomThemes::here(),
            cx,
        );
    });
    std::process::ExitCode::SUCCESS
}

/// Sets the app up with `settings` and `custom` themes and opens its
/// window, remembering things in `db`: the desktop's start, and the
/// browser's once its fonts and state are in.
fn open_app(
    launch: LaunchConfig,
    db: &StateDb,
    settings: Settings,
    custom: themes::CustomThemes,
    cx: &mut App,
) {
    init(cx, db);
    if desktop::OPENS_FILES {
        link_menu::copy::prune_old_copies(cx);
    }
    custom.load(cx);
    // pele takes about 100 ms to load: started now, it's ready for the
    // first diagram. Tests load it when they draw one, so the load doesn't
    // slow the tests that time animations. A page has one thread, which draws
    // the window first: there the first diagram loads it.
    #[cfg(not(target_family = "wasm"))]
    pele::start();
    settings.apply(cx);
    #[cfg(not(target_family = "wasm"))]
    {
        settings::follow(cx);
        panels::start(cx);
    }
    let options = window_options(cx);
    #[cfg(not(target_family = "wasm"))]
    let (options, geometry) = window_geometry::restore(options, db, cx);
    let db = db.clone();
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let sidebar = SidebarState::load(&db);
            let projects = Projects::load(&db);
            #[cfg(not(target_family = "wasm"))]
            geometry.observe(db.clone(), window, cx);
            RhoApp::new(launch, sidebar, projects, &db, window, cx)
        })
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            #[cfg(target_family = "wasm")]
            log::error!("rho-ui: failed to open the window: {error:#}");
            #[cfg(not(target_family = "wasm"))]
            #[expect(clippy::print_stderr, reason = "startup failed before a window exists")]
            {
                eprintln!("rho-ui: failed to open the window: {error:#}");
                std::process::exit(1);
            }
        } else if cfg!(not(target_family = "wasm")) {
            cx.update(|cx| cx.activate(true));
        }
    })
    .detach();
}

/// App-wide setup shared by `main` and the UI tests: GPUI Kit, the theme
/// with default settings, key bindings, and the globals that remember
/// things between runs in `db`.
fn init(cx: &mut App, db: &StateDb) {
    gpui_kit::init(cx);
    keys::no_tooltips_by_touch(cx);
    web_keys::init(cx);
    rho_ui_widgets::init(cx);
    folder_chooser::init(cx);
    project_picker::init(cx);
    row_keys::init(cx);
    scroll_keys::init(cx);
    transcript::turn_rail::init(cx);
    right_panel::bind_pull_request_keys(cx);
    right_panel::bind_files_keys(cx);
    themes::install(cx);
    highlight::init(cx);
    window_chrome::install(cx);
    // Linux UI tests share one font database across all their windows.
    #[cfg(all(test, target_os = "linux"))]
    {
        static SYMBOLS: std::sync::Once = std::sync::Once::new();
        SYMBOLS.call_once(|| right_panel::add_symbols_font(cx));
    }
    #[cfg(not(any(target_family = "wasm", all(test, target_os = "linux"))))]
    right_panel::add_symbols_font(cx);
    // Notifications name the app (on Linux, `notify-rust`'s app name).
    // Not on Windows, where this sets the AppUserModelID, which would part
    // the window from a pinned shortcut's taskbar button.
    #[cfg(not(windows))]
    cx.set_app_identity("io.github.matthewyjiang.rho-ui", window_chrome::TITLE);
    Settings::default().apply(cx);
    cx.set_global(PanelLayout::load(db));
    cx.set_global(LastCheckout::load(db));
    cx.set_global(themes::RecentThemes::load(db));
    cx.set_global(session_settings::ModelGroups::load(db));
    cx.set_global(settings_sync::SyncSnapshots::load(db));
    cx.set_global(settings_view::MachinesView::load(db));
    cx.set_global(settings_view::Places::load(db));
    cx.set_global(machines::KnownDaemons::load(db));
    cx.set_global(onboarding::SetupAgents::load(db));
    cx.set_global(machines::JoinStore::load(db));
    #[cfg(not(target_family = "wasm"))]
    cx.set_global(machines::ClientId::load(db));
    cx.set_global(session_view::GuestOrigins(db.clone()));
    cx.set_global(session_view::ClosedHooksNotices(db.clone()));
    cx.set_global(panels::Kept(db.clone()));
    cx.on_action(|_: &Quit, cx| cx.quit());
    bind_app_keys(cx);
    session_settings::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("escape", StopTurn, Some("SessionView")),
        // Alt+Enter starts a line, as Kit's Shift+Enter does.
        KeyBinding::new(
            "alt-enter",
            Enter {
                secondary: false,
                shift: true,
            },
            Some("Input"),
        ),
    ]);
    composer::bind_keys(cx);
    bind_platform_keys(cx);
    #[cfg(target_os = "macos")]
    app_menu::install(cx);
    keys::leave_paste_to_browser(cx);
}

/// The keys that differ by more than Cmd for Ctrl, by the computer or by
/// whether the app is in a page: the panels', paste, output streaming, and
/// going to what needs the user.
fn bind_platform_keys(cx: &mut App) {
    let (mac, page) = (mac_keys(cx), in_page(cx));
    // The terminal's copy, as Ghostty's: off macOS it leaves Ctrl+C, which
    // Kit's root binds to copy, to the program.
    let copy = if mac { "cmd-c" } else { "ctrl-shift-c" };
    cx.bind_keys([KeyBinding::new(copy, Copy, Some("Terminal"))]);
    // Option+U starts an umlaut on macOS, and a browser there tells no letter.
    let needs_you = if mac { "cmd-shift-u" } else { "alt-u" };
    cx.bind_keys([KeyBinding::new(
        needs_you,
        NextNeedsYou,
        Some("SessionView"),
    )]);
    // Option+S types ß on macOS, including in a browser.
    if !mac && !page {
        cx.bind_keys([KeyBinding::new(
            "alt-s",
            CycleStreaming,
            Some("SessionView"),
        )]);
    }
    // The terminal takes these keys for the program in it, and the browser's
    // frame, while a person drives, for the page: Tab moves the keyboard
    // elsewhere, and off macOS, where the app's shortcuts take Ctrl, those
    // are the shell's (Ctrl+B, Ctrl+F and Ctrl+N move the cursor in
    // readline). On macOS they take Cmd, which a terminal leaves to the app.
    for context in ["Terminal", BROWSER_KEY_CONTEXT] {
        cx.bind_keys(["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction, Some(context))));
        if !mac {
            cx.bind_keys(
                [
                    "ctrl-b",
                    // The shell's Tab.
                    "ctrl-i",
                    "ctrl-n",
                    "ctrl-f",
                    "ctrl-s",
                    "ctrl-shift-n",
                    "ctrl-shift-f",
                    "ctrl-c",
                ]
                .map(|key| KeyBinding::new(key, NoAction, Some(context))),
            );
        }
    }
    // Paste, as Ghostty's in the terminal; in the browser's frame it types
    // the user's clipboard (`right_panel/browser/drive.rs`). In a page, the
    // browser pastes instead (`keys::browser_keeps`).
    if !page {
        cx.bind_keys([
            KeyBinding::new(
                if mac { "cmd-v" } else { "ctrl-shift-v" },
                Paste,
                Some("Terminal"),
            ),
            KeyBinding::new(
                if mac { "cmd-v" } else { "ctrl-v" },
                Paste,
                Some(BROWSER_KEY_CONTEXT),
            ),
        ]);
    }
    // "Input" is the key context of Kit's text fields. Kit binds only
    // Ctrl+V (Cmd+V on macOS) to paste; dictation apps set to paste for
    // terminals, such as Hex, send Ctrl+Shift+V. Browsers off macOS paste
    // with it themselves.
    if mac || !page {
        cx.bind_keys([KeyBinding::new("ctrl-shift-v", Paste, Some("Input"))]);
    }
    let keys: Vec<_> = TERMINAL_KEYS
        .into_iter()
        .filter(|&(.., shortcut)| !browser_takes(shortcut, cx))
        .flat_map(|(cmd, ctrl, shortcut)| terminal_keys(if mac { cmd } else { ctrl }, shortcut))
        .collect();
    cx.bind_keys(keys);
}

/// The terminal's keys for tabs and splits: Ghostty's defaults, on macOS
/// and off it. They differ by more than Cmd for Ctrl, so `secondary-` can't
/// say them. Cmd+Shift+[ reaches GPUI as `cmd-{`, as macOS reports it.
const TERMINAL_KEYS: [(&str, &str, TerminalShortcut); 10] = [
    ("cmd-t", "ctrl-shift-t", TerminalShortcut::NewTab),
    ("cmd-}", "ctrl-pagedown", TerminalShortcut::NextTab),
    ("cmd-{", "ctrl-pageup", TerminalShortcut::PreviousTab),
    (
        "cmd-d",
        "ctrl-shift-o",
        pane(PaneCommand::Split(Axis::Horizontal)),
    ),
    (
        "cmd-shift-d",
        "ctrl-shift-e",
        pane(PaneCommand::Split(Axis::Vertical)),
    ),
    ("cmd-w", "ctrl-shift-w", pane(PaneCommand::Close)),
    (
        "cmd-alt-left",
        "ctrl-alt-left",
        pane(PaneCommand::Focus(Direction::Left)),
    ),
    (
        "cmd-alt-right",
        "ctrl-alt-right",
        pane(PaneCommand::Focus(Direction::Right)),
    ),
    (
        "cmd-alt-up",
        "ctrl-alt-up",
        pane(PaneCommand::Focus(Direction::Up)),
    ),
    (
        "cmd-alt-down",
        "ctrl-alt-down",
        pane(PaneCommand::Focus(Direction::Down)),
    ),
];

/// Whether the app is in a browser's tab, and the browser takes `shortcut`'s
/// keys for its own tabs: on a Mac, Cmd+Option+Left and Right too.
fn browser_takes(shortcut: TerminalShortcut, cx: &App) -> bool {
    if !in_tab(cx) {
        return false;
    }
    match shortcut {
        TerminalShortcut::NewTab
        | TerminalShortcut::NextTab
        | TerminalShortcut::PreviousTab
        | TerminalShortcut::Pane(PaneCommand::Close) => true,
        TerminalShortcut::Pane(PaneCommand::Focus(Direction::Left | Direction::Right)) => {
            mac_keys(cx)
        }
        TerminalShortcut::Pane(PaneCommand::Split(_) | PaneCommand::Focus(_)) => false,
    }
}

const fn pane(command: PaneCommand) -> TerminalShortcut {
    TerminalShortcut::Pane(command)
}

/// Binds `keys`, from [`TERMINAL_KEYS`], to `shortcut`, which acts on the
/// terminal with the keyboard, else the one under the pointer, and
/// otherwise lets the key go on (`RightPanel::terminal_shortcut`). Bound in
/// "Input" too, the key context of Kit's text fields, ahead of Kit's own
/// bindings there (Ctrl+Shift+E selects to the end of the line, Cmd+Alt+Up
/// adds a cursor above), which get the key when no terminal does.
fn terminal_keys(keys: &'static str, shortcut: TerminalShortcut) -> [KeyBinding; 2] {
    [
        KeyBinding::new(keys, shortcut, Some("RhoApp")),
        KeyBinding::new(keys, shortcut, Some("Input")),
    ]
}

/// The binding of `keys` to `action` in `context`, where `secondary-` in
/// `keys` takes Cmd or Ctrl by the computer ([`mac_keys`]).
fn shortcut(keys: &str, action: impl Action, context: Option<&str>, cx: &App) -> KeyBinding {
    let context = context.map(|context| {
        Rc::new(KeyBindingContextPredicate::parse(context).expect("the key context parses"))
    });
    let keys = keys.replace("secondary", if mac_keys(cx) { "cmd" } else { "ctrl" });
    KeyBinding::load(&keys, Box::new(action), context, false, None, cx)
        .expect("the shortcut parses")
}

/// The main window defaults: centered, large enough for the sidebar and a readable
/// transcript side by side, with the app's own title bar where it draws
/// one (`window_chrome`).
#[expect(
    clippy::disallowed_methods,
    reason = "a window's size is the platform's, in pixels"
)]
fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1200.), px(800.)), cx)),
        window_min_size: Some(size(window_fit::DESKTOP_LEAST, px(480.))),
        titlebar: Some(window_chrome::titlebar_options(cx)),
        app_owns_titlebar_drag: window_chrome::app_owns_titlebar_drag(cx),
        app_id: Some("rho-ui".to_owned()),
        icon: app_icon(cx),
        ..Default::default()
    }
}

/// Rasterize the opening theme’s icon. GPUI sets the window icon on X11
/// only; Wayland takes the icon from the desktop entry named by `app_id`.
/// `None`, with a log line, if the SVG doesn't render.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
fn app_icon(cx: &App) -> Option<Arc<image::RgbaImage>> {
    /// Big enough for a crisp dock or alt-tab icon; X11 scales it down.
    const SIDE: i32 = 256;
    let svgs = cx.svg_renderer();
    let icon = svgs
        .parse_svg(brand::window_icon(cx))
        .and_then(|svg| {
            let side = DevicePixels(SIDE);
            svgs.render_parsed(&svg, SvgSize::ExactSize(size(side, side)))
        })
        .inspect_err(|error| {
            eprintln!("rho-ui: the app icon didn't render, so the window has none: {error}");
        })
        .ok()?;
    // GPUI renders BGRA; the window icon takes RGBA.
    let mut pixels = icon.as_bytes(0)?.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(SIDE.unsigned_abs(), SIDE.unsigned_abs(), pixels).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Every icon of Lucide's full catalog the source names (imported as
    /// `Lucide`) is in the app's assets: one left out of [`ExtraIcons`]
    /// draws nothing, without a word.
    #[test]
    fn every_lucide_icon_named_is_bundled() {
        fn sources(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("the source directory reads") {
                let path = entry.expect("a directory entry").path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    found.push(std::fs::read_to_string(&path).expect("a source file reads"));
                }
            }
        }
        let mut texts = Vec::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut texts,
        );
        let mut names: Vec<&str> = texts
            .iter()
            .flat_map(|text| text.split("Lucide::").skip(1))
            .filter_map(|rest| {
                let end = rest.find(|c: char| !c.is_ascii_alphanumeric())?;
                Some(&rest[..end]).filter(|name| !name.is_empty())
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        assert!(
            names.contains(&"Timer"),
            "the scan finds the names: {names:?}"
        );
        let missing: Vec<&str> = names
            .into_iter()
            .filter(|name| {
                // Lucide's file names: `Columns2` is `columns-2.svg`.
                let mut stem = String::new();
                let mut last: Option<char> = None;
                for c in name.chars() {
                    let starts_word = c.is_ascii_uppercase()
                        || (c.is_ascii_digit() && !last.is_some_and(|l| l.is_ascii_digit()));
                    if starts_word && last.is_some() {
                        stem.push('-');
                    }
                    stem.push(c.to_ascii_lowercase());
                    last = Some(c);
                }
                let path = format!("icons/{stem}.svg");
                !Assets.load(&path).is_ok_and(|icon| icon.is_some())
            })
            .collect();
        assert_eq!(missing, Vec::<&str>::new(), "add them to `ExtraIcons`");
    }

    /// Every icon of Kit's default bundle, which its components draw from,
    /// is in the app's assets: one a newer Kit adds would be blank in a
    /// browser.
    #[test]
    fn every_icon_of_kits_bundle_is_bundled() {
        let kit = gpui_kit::assets::Assets::new("")
            .list("icons/")
            .expect("Kit lists its icons");
        assert!(!kit.is_empty(), "Kit has a default bundle");
        let missing: Vec<_> = kit
            .into_iter()
            .filter(|path| !Assets.load(path).is_ok_and(|icon| icon.is_some()))
            .collect();
        assert_eq!(
            missing,
            Vec::<SharedString>::new(),
            "add them to `KitIcons`"
        );
    }

    /// `rho-ui.d.ts` names each icon that a custom panel can draw, and no
    /// other: an editor completes and checks them by it.
    #[test]
    fn a_panels_icons_are_the_bundled_ones() {
        let types = include_str!("../panel/rho-ui.d.ts");
        let (_, icons) = types.split_once("export type Icon =").expect("the type");
        let (icons, _) = icons.split_once(';').expect("its end");
        let named: BTreeSet<&str> = icons.split('"').skip(1).step_by(2).collect();
        let paths = Assets.list("icons/").expect("the app lists its icons");
        let bundled: BTreeSet<&str> = paths
            .iter()
            .filter_map(|path| path.strip_prefix("icons/")?.strip_suffix(".svg"))
            .collect();
        assert_eq!(named, bundled);
    }

    fn parse(args: &[&str]) -> Result<LaunchConfig, String> {
        let args = args.iter().map(std::string::ToString::to_string);
        parse_args(args, Some("/srv/rho".into()))
    }

    #[test]
    fn rho_program_follows_its_flag() {
        let dir = std::env::temp_dir();
        let workspace = dir.to_str().expect("a UTF-8 temporary directory");
        let launch = parse(&[workspace, "--rho", "/opt/rho/bin/rho"]).unwrap();
        assert_eq!(
            launch.dir,
            LaunchDir::Given(rho_ui_core::platform::canonicalize(&dir).unwrap())
        );
        let through = |rho: &str| DaemonTarget::Home {
            home: "/srv/rho".into(),
            rho: rho.into(),
        };
        assert_eq!(launch.local.daemon, through("/opt/rho/bin/rho"));
        assert_eq!(
            launch.local.rho,
            Some(RhoInstall::Here {
                rho: PathBuf::from("/opt/rho/bin/rho"),
                daemon: launch.local.daemon.clone(),
            })
        );
        assert_eq!(parse(&[workspace]).unwrap().local.daemon, through("rho"));
    }

    #[test]
    fn a_desktop_launch_starts_sessions_at_home() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let app = Path::new(if cfg!(windows) { r"C:\Rho" } else { "/opt/rho" });
        let project = app.join("project");
        assert_eq!(default_workspace(root.into(), Some(app)), None);
        assert_eq!(default_workspace(app.to_owned(), Some(app)), None);
        assert_eq!(
            default_workspace(project.clone(), Some(app)),
            Some(project.clone())
        );
        assert_eq!(default_workspace(project.clone(), None), Some(project));
    }

    #[test]
    fn rejects_extra_positional_and_missing_program() {
        let dir = std::env::temp_dir();
        let workspace = dir.to_str().expect("a UTF-8 temporary directory");
        assert!(parse(&[workspace, workspace]).is_err());
        assert!(parse(&["--rho"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
    }
}
