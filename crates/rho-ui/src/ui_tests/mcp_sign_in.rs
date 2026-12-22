//! Signing an MCP server in with OAuth (`mcp_sign_in.rs`): from its row in
//! Settings → MCP & hooks, from Add server… once Test connection finds it
//! needs one, and from a session's MCP list. The browser comes back to a
//! listener rho-ui runs on this machine, whatever machine the daemon is
//! on, and the fake's authorization page sends it there
//! (`fake_daemon/mcp_login.rs`). A page can't listen: there the test is the
//! tab the browser came back in, or pastes its address.

use futures::StreamExt as _;
use rho_ui_core::fake_daemon::{
    Answers, McpConfigSeed, McpStartup, MCP_AUTHORIZE_URL, MCP_GITHUB, MCP_SIGN_IN_URL,
};
use rho_ui_core::{LoginId, LoginPrompt};

use super::configured::{reveal, wait_gone};
use super::*;
use crate::machines::MachineId;
use crate::mcp_return::{Device, Lands, ReturnPage, Returned};

/// Whether `daemon`'s sign-in under way comes back to a loopback listener
/// on this machine, rho-ui's, rather than to the daemon's own.
fn comes_back_here(daemon: &FakeDaemon) -> bool {
    daemon
        .mcp_login_redirect()
        .is_some_and(|uri| uri.starts_with("http://127.0.0.1:") && uri.ends_with("/oauth/callback"))
}

/// The daemon the test signs in on: `remote`, else the harness's own.
fn daemon<'a>(ui: &'a Harness, remote: Option<&'a FakeDaemon>) -> &'a FakeDaemon {
    remote.unwrap_or_else(|| ui.fake())
}

/// Waits for the sign-in dialog's page, once its prompt arrived.
fn wait_for_page(ui: &mut Harness) {
    ui.wait_until("the sign-in's page", |window, _, _| {
        is_visible(window, "mcp-login-prompt")
    });
    // The dialog fades in.
    ui.cx.advance_clock(Duration::from_secs(1));
}

/// A server a session found needing a sign-in offers Sign in on its row,
/// for a daemon on this machine and one on another alike: its browser
/// comes back to rho-ui's own listener, which hands the redirect to the
/// daemon, so a remote daemon's sign-in finishes in a browser here. Once
/// signed in, the dialog closes and the row reads the server again, which
/// rho no longer says needs a sign-in. A redirect the daemon refuses, as
/// a stale tab's, leaves the sign-in waiting for its own. Closing the
/// dialog cancels the sign-in, which leaves the machine free to start
/// another.
#[test]
fn a_row_signs_its_server_in_through_rho_uis_own_listener() {
    for remote in [false, true] {
        let name = if remote {
            "mcp-sign-in-remote"
        } else {
            "mcp-sign-in"
        };
        let seeded = Script {
            mcp_config: McpConfigSeed::SignIn,
            ..Script::default()
        };
        let (mut ui, workstation) = if remote {
            let workstation = FakeDaemon::start(seeded);
            let DaemonTarget::Socket(socket) = workstation.target() else {
                panic!("a fake daemon listens on a socket");
            };
            let local = FakeDaemon::start(Script::default());
            let mut settings = Settings::default();
            settings.machines = vec![RemoteMachine::new("workstation")];
            let machines = Machines {
                settings,
                remote_sockets: vec![("workstation".to_owned(), socket)],
                ..Machines::default()
            };
            let ui = Harness::open_with(name, local.target(), Some(local), machines);
            (ui, Some(workstation))
        } else {
            let daemon = FakeDaemon::start(seeded);
            let ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
            (ui, None)
        };
        let workstation = workstation.as_ref();
        open_settings(&mut ui);
        open_settings_page(&mut ui, "MCP & hooks");
        if remote {
            ui.click("machine-picker-machine");
            click_menu_item(&mut ui, "workstation");
        }
        ui.wait_for_label("mcp-config-github", "github: Needs sign-in");
        reveal(&mut ui, "mcp-sign-in-github");
        if !remote {
            shots(&mut ui, "row");
            // Closed before it ends, it is cancelled.
            ui.click("mcp-sign-in-github");
            wait_for_page(&mut ui);
            ui.act(|window, cx| window.press("escape", cx));
            wait_gone(&mut ui, "mcp-login-prompt");
            ui.wait_for_daemon("the sign-in cancelled", |fake| {
                fake.mcp_login_redirect().is_none()
            });
        }

        ui.click("mcp-sign-in-github");
        wait_for_page(&mut ui);
        let redirect = daemon(&ui, workstation).mcp_login_redirect();
        assert!(comes_back_here(daemon(&ui, workstation)), "{redirect:?}");
        if !remote {
            shots(&mut ui, "waiting");
            // A tab of an earlier sign-in coming back is refused, and the
            // sign-in waits on for its own.
            ui.fake().return_stale_mcp_login();
            ui.wait_for_daemon("the stale redirect refused", |fake| {
                fake.refused_mcp_redirects() == 1
            });
            assert!(comes_back_here(ui.fake()), "still waiting");
        }
        daemon(&ui, workstation).approve_mcp_login();
        wait_gone(&mut ui, "mcp-login-prompt");
        assert!(daemon(&ui, workstation).mcp_signed_in(MCP_GITHUB), "{name}");
        ui.wait_for_label("mcp-config-github", "github: Enabled");
    }
}

/// A sign-in's prompt comes by the daemon's events, and can reach rho-ui
/// before the answer that started it: the listener its browser comes back
/// to still waits, and the sign-in finishes.
#[test]
fn a_prompt_before_its_answer_keeps_the_listener() {
    let script = Script {
        mcp_config: McpConfigSeed::SignIn,
        ..Script::default()
    };
    let mut ui = Harness::start("mcp-sign-in-late-answer", script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "MCP & hooks");
    ui.wait_for_label("mcp-config-github", "github: Needs sign-in");
    reveal(&mut ui, "mcp-sign-in-github");
    ui.fake().hold(Answers::McpLogins);
    ui.click("mcp-sign-in-github");
    ui.wait_for_daemon("the start answered late", |fake| {
        fake.waiting(Answers::McpLogins) == 1
    });
    // Its prompt, first, as the events' path can bring it.
    let prompt = LoginPrompt {
        url: format!("{MCP_AUTHORIZE_URL}?state=state-1"),
        user_code: None,
        url_with_code: None,
        instruction: format!("Sign in to {MCP_GITHUB} in your browser."),
    };
    let app = ui.app.clone();
    ui.cx.update(|cx| {
        let auths = app.read(cx).auths().clone();
        auths.update(cx, |auths, cx| {
            auths.login_prompt(&MachineId::local(), LoginId::new("mcp-login-1"), prompt, cx);
        });
    });
    wait_for_page(&mut ui);
    ui.fake().release(Answers::McpLogins);
    ui.fake().approve_mcp_login();
    wait_gone(&mut ui, "mcp-login-prompt");
    assert!(ui.fake().mcp_signed_in(MCP_GITHUB));
}

/// Add server… whose Test connection finds the server needs a sign-in
/// adds it, then signs it in: the server is saved first, as the daemon
/// signs in only a server of `config.toml`.
#[test]
fn add_server_signs_in_a_server_its_test_finds_needs_one() {
    let mut ui = Harness::start("mcp-sign-in-add", Script::default());
    open_settings(&mut ui);
    open_settings_page(&mut ui, "MCP & hooks");
    ui.click("mcp-paste-open");
    ui.wait_until("the Paste dialog", |window, _, _| {
        is_visible(window, "mcp-paste-text")
    });
    let pasted = format!(r#"{{"mcpServers": {{"upsy": {{"url": "{MCP_SIGN_IN_URL}"}}}}}}"#);
    ui.act(|window, cx| window.input(&pasted, cx));
    ui.wait_until("Continue", |window, _, _| {
        window.find("mcp-paste-continue").disabled() != Some(true)
    });
    ui.click("mcp-paste-continue");
    wait_gone(&mut ui, "mcp-paste");
    ui.wait_until("Add server, filled in", |window, _, _| {
        is_visible(window, "mcp-url")
    });
    ui.click("mcp-test");
    ui.wait_until("the test's result", |window, _, _| {
        is_visible(window, "mcp-tested")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "add");

    ui.click("mcp-save");
    wait_gone(&mut ui, "mcp-form");
    wait_for_page(&mut ui);
    let (upsy, _) = ui.fake().mcp_server("upsy").expect("upsy is added");
    assert_eq!(upsy["url"], MCP_SIGN_IN_URL);
    assert!(comes_back_here(ui.fake()));
    ui.fake().approve_mcp_login();
    wait_gone(&mut ui, "mcp-login-prompt");
    assert!(ui.fake().mcp_signed_in("upsy"));
}

/// A session's MCP list offers Sign in on a server that waits for one, as
/// on one that waits for a key. Once signed in, rho has started it again
/// in the session, and the list reads it connected, as does the row in
/// Settings, which shows how the session on screen sees it.
#[test]
fn a_sessions_mcp_list_signs_a_server_in() {
    let script = Script {
        mcp: McpStartup::NeedsLogin,
        mcp_config: McpConfigSeed::SignIn,
        ..Script::default()
    };
    let mut ui = Harness::start("mcp-sign-in-session", script);
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("the mark", |window, _, _| {
        is_visible(window, "mcp-status-button")
    });
    ui.click("mcp-status-button");
    assert_eq!(
        ui.label("mcp-server-0").as_deref(),
        Some("github: Needs sign-in"),
        "the server that needs a sign-in first"
    );
    shots(&mut ui, "list");

    ui.click("mcp-sign-in-github");
    wait_for_page(&mut ui);
    assert!(comes_back_here(ui.fake()));
    ui.fake().approve_mcp_login();
    wait_gone(&mut ui, "mcp-login-prompt");
    ui.wait_until("the mark to go", |window, _, _| {
        !is_visible(window, "mcp-status-button")
    });

    open_settings(&mut ui);
    open_settings_page(&mut ui, "MCP & hooks");
    ui.wait_for_label("mcp-config-github", "github: Connected · 1 tool");
    shots(&mut ui, "done");
}

/// Makes rho-ui a page whose browser comes back to an address of its own,
/// and gives what each open dialog hears, the last one's last.
fn in_a_page(ui: &mut Harness, lands: Lands, device: Device) -> Listeners {
    let listeners = Listeners::default();
    let opened = Rc::clone(&listeners);
    ui.cx.update(|cx| {
        cx.set_global(ReturnPage {
            address: "http://127.0.0.1:8765/oauth/callback".to_owned(),
            lands,
            device,
            listen: Rc::new(move || {
                let (sender, arrived) = futures::channel::mpsc::unbounded();
                opened.borrow_mut().push(sender);
                arrived.boxed_local()
            }),
        });
    });
    listeners
}

type Listeners = Rc<RefCell<Vec<futures::channel::mpsc::UnboundedSender<Returned>>>>;

/// A tab comes back with `address`; the count says how often it was told
/// that the daemon has it.
fn come_back(listeners: &Listeners, address: &str) -> Rc<Cell<usize>> {
    let told = Rc::new(Cell::new(0));
    let telling = Rc::clone(&told);
    let returned = Returned {
        address: address.to_owned(),
        taken: Box::new(move || telling.set(telling.get() + 1)),
    };
    let listeners = listeners.borrow();
    let last = listeners.last().expect("a dialog opened");
    let _ = last.unbounded_send(returned);
    told
}

/// A harness on MCP & hooks, whose github needs a sign-in.
fn needs_sign_in(name: &'static str) -> Harness {
    let script = Script {
        mcp_config: McpConfigSeed::SignIn,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "MCP & hooks");
    ui.wait_for_label("mcp-config-github", "github: Needs sign-in");
    reveal(&mut ui, "mcp-sign-in-github");
    ui
}

/// In a page, a tab that comes back finishes only the sign-in whose dialog
/// is open: with it closed the page hears nothing, and another sign-in's
/// address never reaches the daemon, nor gets an answer.
#[test]
fn a_page_hands_on_only_its_open_sign_ins_return() {
    let mut ui = needs_sign_in("mcp-sign-in-page");
    let listeners = in_a_page(&mut ui, Lands::Here, Device::Computer);
    ui.click("mcp-sign-in-github");
    wait_for_page(&mut ui);
    let first = ui.fake().mcp_login_return().expect("the page's address");
    ui.act(|window, cx| window.press("escape", cx));
    assert!(
        listeners.borrow()[0].is_closed(),
        "closed, it hears nothing"
    );
    ui.wait_for_daemon("the sign-in cancelled", |fake| {
        fake.mcp_login_redirect().is_none()
    });
    wait_gone(&mut ui, "mcp-login-prompt");

    ui.click("mcp-sign-in-github");
    wait_for_page(&mut ui);
    shots(&mut ui, "waiting");
    let anothers = come_back(&listeners, &first);
    let own = ui.fake().mcp_login_return().expect("the page's address");
    let told = come_back(&listeners, &own);
    wait_gone(&mut ui, "mcp-login-prompt");
    ui.wait_until("the tab told", |_, _, _| told.get() == 1);
    assert_eq!(anothers.get(), 0);
    assert_eq!(ui.fake().refused_mcp_redirects(), 0, "it never got there");
    assert!(ui.fake().mcp_signed_in(MCP_GITHUB));
}

/// A page on another computer takes its return pasted. The field is emptied
/// at once, whatever was pasted, as it may hold a code; what isn't this
/// sign-in's address leaves it waiting.
#[test]
fn a_page_takes_its_return_pasted() {
    let mut ui = needs_sign_in("mcp-sign-in-pasted");
    let _listeners = in_a_page(&mut ui, Lands::Elsewhere, Device::Computer);
    ui.click("mcp-sign-in-github");
    wait_for_page(&mut ui);
    let own = ui.fake().mcp_login_return().expect("the page's address");
    ui.click("mcp-login-return");
    ui.act(|window, cx| window.input(&own.replace("state=", "state=not-"), cx));
    ui.wait_until("the address refused", |window, _, _| {
        is_visible(window, "mcp-login-refused")
    });
    shots(&mut ui, "refused");
    // Added to what was there, it would be refused too.
    ui.act(|window, cx| window.input(&own, cx));
    wait_gone(&mut ui, "mcp-login-prompt");
    assert!(ui.fake().mcp_signed_in(MCP_GITHUB));
}

/// A sign-in ends with the connection it started on, as when a phone closes
/// a page's in the background: its dialog goes, and a notice says why.
#[test]
fn a_page_that_loses_its_connection_leaves_no_dead_dialog() {
    let mut ui = needs_sign_in("mcp-sign-in-lost");
    let listeners = in_a_page(&mut ui, Lands::Elsewhere, Device::Phone);
    ui.click("mcp-sign-in-github");
    wait_for_page(&mut ui);
    scale_window(&mut ui, 100, (360., 740.));
    shots(&mut ui, "phone");
    ui.fake().stop();
    wait_gone(&mut ui, "mcp-login-prompt");
    assert!(listeners.borrow()[0].is_closed());
    let mut notices = 0;
    ui.act(|window, cx| notices = window.notifications(cx).len());
    assert_eq!(notices, 1);
    shots(&mut ui, "phone-lost");
}
