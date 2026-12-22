//! Installing Claude Code's adapter from the model picker, through the
//! session's daemon (`session_settings/install.rs`,
//! `fake_daemon/runtimes.rs`).

use rho_ui_core::fake_daemon::{
    runtimes::{CLAUDE_INSTALL, CLAUDE_NEEDS_NODE, CLAUDE_UNAVAILABLE},
    Answers, FakeInstall,
};
use rho_ui_core::Runtime;

use super::*;

const INSTALL: &str = "runtime-install-claude-code";
const REASON: &str = "model-reason-claude-code";
const OPUS: &str = "model-claude-code/opus";

/// How an install fails: why, then the end of npm's output, as npm 11 ends
/// one whose folder it can't write.
pub(super) const DENIED: &str = "npm could not write to /home/ada/.rho/runtimes/claude-agent-acp
npm error code EACCES
npm error syscall mkdir
npm error path /home/ada/.rho/runtimes/claude-agent-acp/lib
npm error errno -13
npm error Error: EACCES: permission denied, mkdir '/home/ada/.rho/runtimes/claude-agent-acp/lib'
npm error     at async mkdir (node:internal/fs/promises:859:10)
npm error     at async /usr/lib/node_modules/npm/node_modules/@npmcli/arborist/lib/arborist/reify.js:624:20
npm error     at async Promise.allSettled (index 0)
npm error     at async [reifyPackages] (/usr/lib/node_modules/npm/node_modules/@npmcli/arborist/lib/arborist/reify.js:325:11)
npm error     at async Arborist.reify (/usr/lib/node_modules/npm/node_modules/@npmcli/arborist/lib/arborist/reify.js:142:5)
npm error     at async Install.exec (/usr/lib/node_modules/npm/lib/commands/install.js:150:5)
npm error     at async Npm.exec (/usr/lib/node_modules/npm/lib/npm.js:208:9) {
npm error   errno: -13,
npm error   code: 'EACCES',
npm error   syscall: 'mkdir'
npm error }
npm error
npm error The operation was rejected by your operating system.
npm error It is likely you do not have the permissions to access this file as the current user
npm error
npm error A complete log of this run can be found in: /home/ada/.npm/_logs/2026-12-21T23_41_07_482Z-debug-0.log";

/// Why rho 3.28 can't install on a machine without npm.
const NO_NPM: &str = "could not install Claude Code's adapter: Node.js must be installed on this \
    machine first: npm was not found on the PATH your login shell sets. If it is installed, add it \
    to that PATH in the file a login shell reads (zsh: ~/.zprofile; bash: the first of \
    ~/.bash_profile, ~/.bash_login and ~/.profile that exists): rho does not see what only \
    interactive shells set up, as nvm does in ~/.zshrc or ~/.bashrc";

/// The app on a daemon whose machine lacks the adapter, which `install`
/// says comes of installing.
fn without_adapter(name: &'static str, install: FakeInstall) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-old")
    });
    ui.fake().lose_claude_code(install);
    ui
}

/// Opens the panel of the session or draft shown, searched for Claude
/// Code, whose section is below the fold.
fn search_claude(ui: &mut Harness) {
    ui.click("config-panel");
    search_open_panel(ui);
}

/// Searches the panel opening for Claude Code.
fn search_open_panel(ui: &mut Harness) {
    ui.wait_until("the panel", |window, _, _| {
        is_visible(window, "config-panel-content")
    });
    ui.act(|window, cx| {
        window.press("secondary-a", cx);
        window.input("claude code", cx);
    });
    ui.wait_until("Claude Code alone", |window, _, _| {
        is_visible(window, "model-runtime-claude-code") && !is_visible(window, "model-runtime-rho")
    });
}

/// Opens the session "old", which can switch to Claude Code.
fn open_session(ui: &mut Harness) {
    ui.click("session-local-old");
    ui.wait_until("the session settings, open to change", |window, _, app| {
        app.draft().is_none() && is_usable(window, "config-panel")
    });
}

/// Tabs from the search to `button`.
fn tab_to(ui: &mut Harness, button: &'static str) {
    press_to(ui, "tab", button);
}

/// Presses `key`, Tab or Shift+Tab, until `button` has the keyboard.
pub(super) fn press_to(ui: &mut Harness, key: &str, button: &'static str) {
    for _ in 0..8 {
        ui.act(|window, cx| {
            if window.find(button).focused() != Some(true) {
                window.press(key, cx);
            }
        });
        ui.frame();
    }
    ui.act(|window, _| {
        let focused = window.find(button).focused();
        assert_eq!(focused, Some(true), "{key} reaches {button}");
    });
}

/// Whether Claude Code's models show with nothing left to install.
fn offers_models(window: &Window) -> bool {
    is_visible(window, OPUS) && !is_visible(window, INSTALL) && !is_visible(window, REASON)
}

/// The section's reason, whole, over the rows it takes from the first.
fn reason(ui: &mut Harness) -> String {
    let rows: Vec<String> = ui
        .label(REASON)
        .into_iter()
        .chain((1..).map_while(|n| ui.label(format!("{REASON}-{n}"))))
        .collect();
    rows.join(" ")
}

/// Shoots the open panel in each theme, in a window with room and in the
/// narrowest one.
fn shoot_sizes(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_millis(200));
    shots(ui, step);
    scale_window(ui, 100, (720., 480.));
    shots(ui, &format!("{step}-narrow"));
    scale_window(ui, 175, (720., 480.));
    ui.shot(&format!("{step}-scaled"));
    scale_window(ui, 100, (1200., 800.));
}

/// Install in a draft's picker installs the adapter through its daemon,
/// once: the picker reopened, and another session's, show the same install
/// under way. Once it is over, the picker left open offers Claude Code's
/// models, none picked by an Enter meant for the install, and a draft opens
/// its session on one.
#[test]
fn an_install_makes_claude_codes_models_pickable() {
    let mut ui = without_adapter("runtime-install", FakeInstall::Works);
    ui.fake().hold(Answers::RuntimeInstalls);
    ui.open_draft();
    search_claude(&mut ui);
    ui.wait_until("Install", |window, _, _| is_usable(window, INSTALL));
    ui.act(|window, _| assert!(!is_visible(window, REASON)));
    shoot_sizes(&mut ui, "missing");
    ui.click(INSTALL);
    ui.wait_for_daemon("the install", |fake| {
        fake.waiting(Answers::RuntimeInstalls) == 1
    });
    let installing = |window: &Window, _: &App, _: &RhoApp| {
        is_visible(window, INSTALL) && !is_usable(window, INSTALL)
    };
    ui.wait_until("the install under way", installing);
    shoot_sizes(&mut ui, "installing");

    ui.act(|window, cx| window.press("escape", cx));
    search_claude(&mut ui);
    ui.wait_until("the same install, reopened", installing);
    ui.act(|window, cx| window.press("escape", cx));
    open_session(&mut ui);
    search_claude(&mut ui);
    ui.wait_until("the same install, in a session", installing);
    assert_eq!(ui.fake().waiting(Answers::RuntimeInstalls), 1);
    // The keyboard waits on the install's row.
    ui.act(|window, cx| window.press("down", cx));

    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("Claude Code's models, no reopening", |window, _, _| {
        offers_models(window)
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.frame();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "config-panel-content") && offers_models(window),
            "Enter picks no model that took the row's place"
        );
    });
    shoot_sizes(&mut ui, "installed");
    ui.act(|window, cx| window.press("escape", cx));

    ui.open_draft();
    search_claude(&mut ui);
    ui.click(OPUS);
    ui.wait_until("a session on Claude Code", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            (draft.read(cx).session())
                .is_some_and(|session| session.engine().runtime() == Some(Runtime::ClaudeCode))
        })
    });
}

/// A failed install says why, with the command to run instead and npm's
/// output on request. The keyboard alone installs, from the list's row and
/// from the button, which picks no model and hands the keyboard back to the
/// search once it is gone.
#[test]
fn a_failed_install_can_be_tried_again_from_the_keyboard() {
    let mut ui = without_adapter(
        "runtime-install-failed",
        FakeInstall::Fails(DENIED.to_owned()),
    );
    open_session(&mut ui);
    let model = |ui: &mut Harness| {
        let session = ui.session();
        let options = session.options().expect("its options");
        options.model().current().clone()
    };
    let before = model(&mut ui);
    search_claude(&mut ui);
    ui.wait_until("Install", |window, _, _| is_usable(window, INSTALL));
    // Beside the button: it installs nothing, and the search keeps Enter.
    ui.click("model-install-claude-code");
    ui.act(|window, cx| {
        window.press("down", cx);
        window.press("enter", cx);
    });
    ui.wait_until("why it failed", |window, _, _| is_visible(window, REASON));
    let why = DENIED.lines().next().expect("a first line");
    assert_eq!(reason(&mut ui), why);
    shoot_sizes(&mut ui, "failed");
    ui.click("runtime-install-copy-claude-code");
    let copied = ui
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(CLAUDE_INSTALL));
    ui.click("runtime-install-output-claude-code");
    ui.wait_until("npm's output", |window, _, _| {
        window
            .elements()
            .iter()
            .filter_map(|element| element.label())
            .any(|label| label.contains("npm error code EACCES"))
    });
    shoot_sizes(&mut ui, "failed-details");

    // The keyboard stays in the row as the button it was on goes.
    tab_to(&mut ui, "runtime-install-output-claude-code");
    ui.fake().hold(Answers::RuntimeInstalls);
    ui.click(INSTALL);
    ui.wait_until("the button that stays has the keyboard", |window, _, _| {
        !is_visible(window, REASON) && window.find(INSTALL).focused() == Some(true)
    });
    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("why it failed again", |window, _, _| {
        is_visible(window, REASON)
    });

    ui.fake().lose_claude_code(FakeInstall::Works);
    ui.fake().hold(Answers::RuntimeInstalls);
    // Off the install's row, so Enter on the button is the button's alone.
    ui.act(|window, cx| window.press("down", cx));
    tab_to(&mut ui, INSTALL);
    ui.act(|window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    });
    ui.wait_for_daemon("the second try", |fake| {
        fake.waiting(Answers::RuntimeInstalls) == 1
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.fake().release(Answers::RuntimeInstalls);
    ui.wait_until("Claude Code's models", |window, _, _| offers_models(window));
    ui.act(|window, cx| window.press("enter", cx));
    ui.frame();
    ui.act(|window, cx| {
        assert!(
            is_visible(window, "config-panel-content"),
            "Enter meant for the button picks nothing"
        );
        window.input(" opus", cx);
    });
    ui.wait_until("the search has the keyboard", |window, _, _| {
        is_visible(window, OPUS) && !is_visible(window, "model-claude-code/sonnet")
    });
    assert_eq!(model(&mut ui), before);
}

/// Reading on through npm's output scrolls out the button that has the
/// keyboard, here in a side chat's picker: that picker's search takes it,
/// not the session beside it, where Escape would stop the turn.
#[test]
fn a_button_scrolled_out_leaves_the_keyboard_in_its_picker() {
    let mut ui = without_adapter(
        "runtime-install-side",
        FakeInstall::Fails(DENIED.to_owned()),
    );
    open_session(&mut ui);
    ui.toggle_panel_key();
    ui.wait_for_panel();
    ui.click("open-surface-side-chat");
    ui.wait_until(
        "the side chat's settings, open to change",
        |window, _, _| {
            let panel = window.find("right-panel").bounds().left();
            window
                .find_all("config-panel")
                .iter()
                .any(|button| button.bounds().left() >= panel && button.disabled() != Some(true))
        },
    );
    ui.act(|window, cx| window.within("right-panel").click("config-panel", cx));
    search_open_panel(&mut ui);
    ui.click(INSTALL);
    ui.wait_until("npm's output, on request", |window, _, _| {
        is_visible(window, "runtime-install-output-claude-code")
    });
    ui.click("runtime-install-output-claude-code");
    tab_to(&mut ui, "runtime-install-output-claude-code");
    for _ in 0..30 {
        ui.act(|window, cx| {
            if is_visible(window, INSTALL) {
                window.press("down", cx);
            }
        });
        ui.frame();
    }
    ui.act(|window, cx| {
        assert!(!is_visible(window, INSTALL), "the row scrolled out");
        window.press("secondary-a", cx);
        window.input("fake small", cx);
    });
    ui.wait_until("what was typed, searched", |window, _, _| {
        is_visible(window, "model-fake/small") && !is_visible(window, REASON)
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the panel closed", |window, _, _| {
        !is_visible(window, "config-panel-content")
    });
}

/// Why an install failed takes rows over the button that tries again: it
/// stays in view, with the keyboard, in a list too short for both.
#[test]
fn a_long_reason_leaves_retry_in_reach() {
    let mut ui = without_adapter(
        "runtime-install-no-npm",
        FakeInstall::Fails(NO_NPM.to_owned()),
    );
    open_session(&mut ui);
    scale_window(&mut ui, 100, (720., 480.));
    search_claude(&mut ui);
    ui.wait_until("Install", |window, _, _| is_usable(window, INSTALL));
    ui.act(|window, cx| window.press("down", cx));
    tab_to(&mut ui, INSTALL);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("Retry, with the keyboard", |window, _, _| {
        window.find(INSTALL).label() == Some("Retry installing Claude Code")
            && window.find(INSTALL).focused() == Some(true)
    });
    ui.cx.advance_clock(Duration::from_millis(200));
    ui.shot("in-reach");
}

/// Where the daemon can't make Claude Code run, the section says why and
/// offers no install: a daemon that installs nothing, and one whose install
/// worked for a client whose PATH has no Node.js.
#[test]
fn what_an_install_cannot_fix_says_why() {
    let mut ui = without_adapter("runtime-install-node", FakeInstall::WithoutNode);
    ui.fake()
        .install_claude_code(Path::new("/rho-ui-test/no-adapter"));
    ui.open_draft();
    search_claude(&mut ui);
    ui.wait_until("the older daemon's reason", |window, _, _| {
        is_visible(window, REASON)
    });
    assert_eq!(reason(&mut ui), CLAUDE_UNAVAILABLE);
    ui.act(|window, _| assert!(!is_visible(window, INSTALL)));
    shoot_sizes(&mut ui, "older-daemon");

    ui.act(|window, cx| window.press("escape", cx));
    ui.fake().lose_claude_code(FakeInstall::WithoutNode);
    search_claude(&mut ui);
    ui.click(INSTALL);
    ui.wait_until("what is still missing", |window, _, _| {
        is_visible(window, REASON) && !is_visible(window, INSTALL)
    });
    assert_eq!(reason(&mut ui), CLAUDE_NEEDS_NODE);
    shoot_sizes(&mut ui, "needs-node");
}

/// A connection lost mid-install fails nothing: the install ends without
/// it, and a picker left open shows what the next connection's list says,
/// though the session resumes there with nothing replayed.
#[cfg(unix)]
#[test]
fn a_connection_lost_mid_install_is_no_failure() {
    let remote = FakeDaemon::start(Script::default());
    // Before the session opens, which lists the runtimes.
    remote.lose_claude_code(FakeInstall::Works);
    let (_dir, remote, sshd, mut ui) = reconnect::open_old_on("runtime-install-dropped", remote);
    remote.hold(Answers::RuntimeInstalls);
    ui.wait_until("the session settings, open to change", |window, _, _| {
        is_usable(window, "config-panel")
    });
    search_claude(&mut ui);
    ui.click(INSTALL);
    ui.wait_until("the install", |_, _, _| {
        remote.waiting(Answers::RuntimeInstalls) == 1
    });
    sshd.stall();
    remote.release(Answers::RuntimeInstalls);
    ui.wait_until("Claude Code's models, no reopening", |window, _, _| {
        offers_models(window)
    });
    assert_eq!(remote.tails("old"), 1, "it resumed rather than replayed");
}
