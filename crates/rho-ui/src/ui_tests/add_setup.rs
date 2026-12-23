//! Add machine after Connect: the Set up step, then Done
//! (`settings_view/machines/setup.rs`), on `machines::Setups`, which goes
//! on without the page and across runs.

use rho_ui_core::fake_daemon::{MeshMethods, KEY_AUTH, LOGIN_AUTH};
use rho_ui_core::{AwayReason, DaemonId, Grant, LinkState, ListenRefusal};

use super::machine_graph::WIDE;
use super::machine_links::{node, open_machines, two_hours_ago};
use super::machines::{open_add_machine, open_sync};
use super::sync::click_revealed;
use super::*;

/// A fake machine on rho 3.19 named `name`.
fn machine(name: &str) -> FakeDaemon {
    let fake = FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        ..Script::default()
    });
    fake.name_machine(name);
    fake
}

/// The Machines page on `local`, "workstation", where typing node0's host
/// reaches `node0`, with `others` added already.
fn open(
    name: &'static str,
    local: &FakeDaemon,
    node0: &FakeDaemon,
    others: &[(&str, &FakeDaemon)],
    state: &StateDb,
) -> Harness {
    let remote_sockets = std::iter::once(&("node0", node0))
        .chain(others)
        .map(|(host, fake)| {
            let DaemonTarget::Socket(socket) = fake.target() else {
                panic!("a fake daemon listens on a socket");
            };
            ((*host).to_owned(), socket)
        })
        .collect();
    let mut settings = Settings::default();
    settings.local_label = "workstation".into();
    settings.machines = (others.iter())
        .map(|(host, _)| RemoteMachine::new(host))
        .collect();
    let mut ui = Harness::open_on(
        name,
        local.target(),
        None,
        Machines {
            settings,
            remote_sockets,
            window: Some(WIDE),
            ..Machines::default()
        },
        state.clone(),
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui
}

/// Adds node0, up to its Set up step with both machines compared.
fn add_node0(ui: &mut Harness) {
    open_add_machine(ui);
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("node0", cx));
    ui.click("add-machine");
    wait_ready(ui);
}

/// Waits until the Set up step can go on.
fn wait_ready(ui: &mut Harness) {
    ui.wait_until("the Set up step, compared", |window, _, _| {
        is_usable(window, "setup-start") && is_visible(window, "setup-choose")
    });
}

/// Leaves the Set up or Done step, from its back arrow, for the page of the
/// machine.
pub(super) fn leave_setup(ui: &mut Harness) {
    ui.wait_until("the machine's setup", |window, _, _| {
        is_visible(window, "machine-setup")
    });
    ui.click("machine-inspector-close");
}

fn asleep() -> LinkState {
    LinkState::Asleep {
        since: two_hours_ago(),
        reason: AwayReason::Sleep,
    }
}

/// What the notice that linking had Rho on `machine` listen for others
/// says, while it shows.
fn listening(window: &Window, machine: &str) -> Option<String> {
    says(window, &format!("listening-{machine}").into())
}

/// All of that notice.
fn now_listening(machine: &str) -> Option<String> {
    Some(format!(
        "Machine connections Rho is now listening on {machine}. \
         {machine}: turned on systemd linger for this user"
    ))
}

fn link_row(id: &DaemonId) -> SharedString {
    format!("setup-row-link-{id}").into()
}

/// What `row` of the checklist says, its title and detail.
fn says(window: &Window, row: &SharedString) -> Option<String> {
    window
        .try_find(row.clone())
        .and_then(|row| row.label().map(str::to_owned))
}

/// Saves `step` light, dark and on a phone.
fn all_shots(ui: &mut Harness, step: &str) {
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    ui.shot(&format!("{step}-phone"));
    let (width, height) = (WIDE.width / px(1.), WIDE.height / px(1.));
    scale_window(ui, 100, (width, height));
}

/// Adding node0 links it with workstation and what workstation is linked
/// with: not with lab-gpu, which restricts workstation, and with mac,
/// asleep, once it wakes, even if Rho UI restarted meanwhile. What isn't
/// done stays on node0's page.
#[test]
fn a_new_machine_links_with_the_others_as_they_wake() {
    let (local, node0) = (machine("workstation"), machine("node0"));
    let (mac, lab) = (machine("Mac"), machine("lab-gpu"));
    local.link_with(&mac);
    local.link_with(&lab);
    let lowered = Grant {
        sessions: false,
        ..Grant::default()
    };
    lab.allow(&local, &lowered);
    local.set_link(&mac, &asleep(), None);
    local.sign_in_login();
    local.set_api_key(KEY_AUTH, Some("workstation-key"));
    local.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
    let state = StateDb::in_memory();
    let mut ui = open("add-setup", &local, &node0, &[], &state);
    add_node0(&mut ui);
    ui.wait_until("the machines it can link with", |window, _, _| {
        window.try_find("setup-link").is_some_and(|link| {
            link.checked() == Some(true) && link.label() == Some("Link to workstation and Mac")
        })
    });
    all_shots(&mut ui, "setup");
    ui.click("setup-choose");
    ui.wait_until("the items", |window, _, _| {
        is_visible(window, "sync-row-settings-general.auto_compact")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "choose");
    ui.click("setup-chosen");
    super::configured::wait_gone(&mut ui, "setup-chosen");

    ui.click("setup-start");
    let (mac_row, lab_row) = (link_row(&mac.daemon_id()), link_row(&lab.daemon_id()));
    ui.wait_until("each link's outcome", |window, _, _| {
        says(window, &mac_row).is_some_and(|row| row.starts_with("Link to Mac pending"))
            && says(window, &lab_row).as_deref()
                == Some("Not linked to lab-gpu. lab-gpu restricts workstation")
            && says(window, &"setup-row-copy".into()).as_deref() == Some("Settings copied")
    });
    all_shots(&mut ui, "done");
    assert!(node0.grant_to(&local).is_some(), "linked with workstation");
    assert_eq!(node0.grant_to(&lab), None, "lab-gpu restricts workstation");
    assert_eq!(node0.grant_to(&mac), None, "mac is asleep");
    assert_eq!(
        node0.agent_setting("general.auto_compact"),
        Some(SettingValue::Bool(false))
    );
    assert!(node0.api_key(KEY_AUTH).is_some(), "the key came");

    // The login can't be copied: node0 makes its own.
    let sign_in = format!("setup-sign-in-{LOGIN_AUTH}-open");
    let button = SharedString::from(sign_in);
    ui.act(|window, cx| window.click(button.clone(), cx));
    ui.wait_until("the login's page", |window, _, _| {
        window
            .try_find(SharedString::from(format!(
                "setup-sign-in-{LOGIN_AUTH}-copy-page"
            )))
            .is_some()
    });
    shots(&mut ui, "sign-in");
    node0.approve_login();
    let row = SharedString::from(format!("setup-row-sign-in-{LOGIN_AUTH}"));
    ui.wait_until("node0 signed in", |window, _, _| {
        window.try_find(row.clone()).is_none()
    });

    drop(ui);
    let mut ui = open_machines(
        "add-setup-later",
        &local,
        &[("node0", Some(&node0))],
        WIDE,
        state,
    );
    ui.wait_until("node0's card", |window, _, _| {
        is_visible(window, node("node0"))
    });
    ui.act(|window, cx| window.click(node("node0"), cx));
    ui.wait_until("what is left, on node0's page", |window, _, _| {
        says(window, &mac_row).is_some() && says(window, &lab_row).is_none()
    });
    shots(&mut ui, "left");
    let online = LinkState::Online {
        since: two_hours_ago(),
        rtt_ms: Some(1),
    };
    local.set_link(&mac, &online, None);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("node0 linked with mac as it woke", |window, _, _| {
        node0.grant_to(&mac).is_some() && says(window, &mac_row).is_none()
    });
    assert_eq!(node0.grant_to(&lab), None);
}

/// A machine in Rho UI that workstation isn't linked with is linked
/// directly. One waited for through workstation isn't: once a person
/// unlinks the two, node0 doesn't link with it either. Each machine that
/// linking had listen for others says so, though the step was left.
#[test]
fn a_machine_unlinked_while_awaited_stays_unlinked() {
    let (local, node0) = (machine("workstation"), machine("node0"));
    let (mac, nas) = (machine("mac"), machine("nas"));
    local.link_with(&mac);
    local.set_link(&mac, &asleep(), None);
    let mut ui = open(
        "add-unlinked",
        &local,
        &node0,
        &[("mac", &mac), ("nas", &nas)],
        &StateDb::in_memory(),
    );
    open_add_machine(&mut ui);
    ui.click("new-machine-host");
    ui.act(|window, cx| window.input("node0", cx));
    ui.click("add-machine");
    ui.wait_until("each machine offered", |window, _, _| {
        is_usable(window, "setup-start")
            && window
                .try_find("setup-link")
                .is_some_and(|link| link.label() == Some("Link to workstation, mac and nas"))
    });
    ui.click("setup-start");
    leave_setup(&mut ui);
    let mac_row = link_row(&mac.daemon_id());
    ui.wait_until("nas linked, and mac awaited", |window, _, _| {
        node0.grant_to(&nas).is_some()
            && says(window, &mac_row).is_some_and(|row| row.starts_with("Link to mac pending"))
    });
    // Once each, though node0 was linked with two of them.
    ui.wait_until("who listens now", |window, _, _| {
        ["workstation", "node0", "nas"].iter().all(|machine| {
            let said = labels(window);
            said.iter()
                .filter(|said| Some(*said) == now_listening(machine).as_ref())
                .count()
                == 1
        })
    });
    local.unlink_from(&mac);
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("mac no longer awaited", |window, _, _| {
        says(window, &mac_row).is_none()
    });
    assert_eq!(node0.grant_to(&mac), None);
}

/// A copy that fails halfway says so, keeps what landed and copies the
/// rest on Retry, and Revert undoes both parts. The Set up step can be left
/// before it does anything, and opened again from the machine's page.
#[test]
fn a_copy_that_stops_halfway_goes_on() {
    let (local, node0) = (machine("workstation"), machine("node0"));
    local.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
    let hooks = "version = 1\n\n[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
                 command = [\"/nonexistent/notify\"]\ntimeout = \"5s\"\n";
    local.edit_hooks_file(Some(hooks));
    let mut ui = open("add-copy", &local, &node0, &[], &StateDb::in_memory());
    add_node0(&mut ui);
    leave_setup(&mut ui);
    ui.wait_until("node0's page", |window, _, _| {
        is_visible(window, "setup-open") && !is_visible(window, "machine-setup")
    });
    shots(&mut ui, "page");
    assert_eq!(node0.grant_to(&local), None, "nothing was asked for yet");
    ui.click("setup-open");
    wait_ready(&mut ui);
    ui.click("setup-link");
    ui.click("setup-start");

    let copy = SharedString::from("setup-row-copy");
    ui.wait_until("the copy stopped", |window, _, _| {
        is_usable(window, "setup-copy-again")
            && says(window, &copy).is_some_and(|row| row.starts_with("Settings not fully copied"))
    });
    all_shots(&mut ui, "stopped");
    assert_eq!(
        node0.agent_setting("general.auto_compact"),
        Some(SettingValue::Bool(false)),
        "what landed stays"
    );
    assert_ne!(node0.hooks_file().as_deref(), Some(hooks));

    node0.add_hook_programs();
    ui.click("setup-copy-again");
    ui.wait_until("the rest copied", |window, _, _| {
        says(window, &copy).as_deref() == Some("Settings copied")
    });
    assert_eq!(node0.hooks_file().as_deref(), Some(hooks));
    assert_eq!(node0.grant_to(&local), None, "the link was switched off");
    ui.click("setup-finish");
    ui.wait_until("node0's page, with nothing left", |window, _, _| {
        window.try_find("machine-name-node0").is_some() && says(window, &copy).is_none()
    });

    open_sync(&mut ui);
    click_revealed(&mut ui, "sync-revert");
    ui.wait_until("both parts put back", |_, _, _| {
        node0.agent_setting("general.auto_compact") == Some(SettingValue::Bool(true))
            && node0.hooks_file().as_deref() != Some(hooks)
    });
}

/// A sign-in to a provider that only the copy brings to the machine is
/// still asked for once it did.
#[test]
fn a_provider_the_copy_brings_is_signed_in_to() {
    let (local, node0) = (machine("workstation"), machine("node0"));
    local.sign_in_login();
    local.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
    node0.hide_auth(LOGIN_AUTH);
    let mut ui = open("add-provider", &local, &node0, &[], &StateDb::in_memory());
    add_node0(&mut ui);
    // As the copy does.
    node0.show_auth(LOGIN_AUTH);
    ui.click("setup-start");
    let sign_in = SharedString::from(format!("setup-row-sign-in-{LOGIN_AUTH}"));
    ui.wait_until("the sign-in, with all copied", |window, _, _| {
        says(window, &"setup-row-copy".into()).as_deref() == Some("Settings copied")
            && says(window, &sign_in).is_some()
    });
}

/// A machine on no network the others reach links with none of them: one
/// line says so for all, and what it needs. The machine that listens for
/// others since says so until closed, though nothing was linked; node0 too,
/// once linking finds it does.
#[test]
fn a_machine_out_of_reach_says_what_it_needs_once() {
    let (local, node0) = (machine("workstation"), machine("node0"));
    let mac = machine("Mac");
    local.link_with(&mac);
    let refusal = ListenRefusal::NoOverlayAddress {
        why: "not running".to_owned(),
    };
    node0.refuse_listen(refusal, "connect Tailscale or NetBird");
    local.edit_agent_setting("general.auto_compact", SettingValue::Bool(false));
    let mut ui = open("add-no-network", &local, &node0, &[], &StateDb::in_memory());
    add_node0(&mut ui);
    ui.click("setup-start");
    let via = link_row(&local.daemon_id());
    ui.wait_until("why it isn't linked", |window, _, _| {
        is_usable(window, "setup-retry-link-via")
            && says(window, &via).as_deref()
                == Some("Not linked to your other machines. node0 needs Tailscale or NetBird")
            && says(window, &"setup-row-copy".into()).as_deref() == Some("Settings copied")
    });
    ui.act(|window, _| {
        assert_eq!(says(window, &link_row(&mac.daemon_id())), None);
    });
    all_shots(&mut ui, "done");
    assert_eq!(node0.grant_to(&local), None);
    ui.click("setup-finish");
    ui.cx.advance_clock(Duration::from_secs(60));
    ui.wait_until("node0's page", |window, _, _| {
        window.try_find("machine-name-node0").is_some()
    });
    ui.act(|window, _| {
        assert_eq!(
            listening(window, "workstation"),
            now_listening("workstation")
        );
        assert_eq!(listening(window, "node0"), None, "it can't");
    });

    // It does since, and the daemon says it did already.
    node0.listen_unheard();
    ui.click("setup-retry-link-via");
    ui.wait_until("node0 linked, and listening", |window, _, _| {
        node0.grant_to(&local).is_some()
            && listening(window, "node0").as_deref()
                == Some("Machine connections Rho is now listening on node0.")
    });
}
