//! Settings → Machines with an MCP server on this machine
//! (`settings_view/machines/mcp.rs`): its MCP tag and inspector section,
//! a satellite for each client that has used a token, and a client
//! selected, which lights its way to the machines its token reaches. A
//! fake daemon says what `rho/mcp/get` would; one from before the method
//! says nothing.

use gpui_kit::{point, Role, ScrollDelta};
use rho_ui_core::fake_bridge::FakeBridge;
use rho_ui_core::fake_daemon::delivered_at;
use rho_ui_core::{
    GrantAccess, GrantWorkspaces, LinkPath, LinkState, McpServe, McpServeClient, McpServeServer,
    McpServeToken, McpServeTokenMachine, McpServeTokenUse, McpServeTransport, McpServeWebhook,
};

use super::devices::TOKEN;
use super::machine_graph::{geometry, WIDE};
use super::machine_links::{chip, linking, node, open_machines, two_hours_ago};
use super::*;
use crate::settings_view::{graph_element_id, GraphItem};

/// Where this machine's MCP server serves, as the mockups have it.
const ADDRESS: &str = "http://100.75.19.168:8765/mcp";

/// The element ID of the satellite of the client of this machine's token
/// `name`.
fn client(name: &str) -> ElementId {
    graph_element_id(GraphItem::Client(MachineId::local(), name.to_owned()))
}

/// `seconds` before now, in Unix seconds.
fn ago(seconds: u64) -> u64 {
    u64::try_from(crate::time::now_unix()).expect("after 1970") - seconds
}

/// What this machine's daemon says of its `rho mcp serve`, on since
/// `started`: a server over HTTP; grok, used by Grok Bot, which reaches
/// mac and lab-gpu-1 too; claude-desktop, used by Claude Desktop, which
/// reads every folder here alone; and ci, never used. grok's webhook
/// delivered two minutes ago.
fn serving(started: u64) -> McpServe {
    let home = platform::home_dir().unwrap_or_else(|| PathBuf::from("/home/matt"));
    let used = |at, name: &str| {
        Some(McpServeTokenUse::new(
            at,
            Some(McpServeClient::new(name, "1.0.0")),
        ))
    };
    let tokens = vec![
        McpServeToken::new(
            "grok",
            GrantAccess::Write,
            vec![home.join("src/rho"), home.join("src/rho-mobile")],
            vec![
                McpServeTokenMachine::new("lab-gpu-1", GrantWorkspaces::Any),
                McpServeTokenMachine::new("mac", GrantWorkspaces::Any),
            ],
        )
        .with_last_use(used(ago(120), "Grok Bot")),
        McpServeToken::new(
            "claude-desktop",
            GrantAccess::Read,
            vec![PathBuf::from("/")],
            Vec::new(),
        )
        .with_last_use(used(ago(3600), "Claude Desktop")),
        McpServeToken::new(
            "ci",
            GrantAccess::Write,
            vec![home.join("src/app")],
            Vec::new(),
        ),
    ];
    let webhook = McpServeWebhook::new("grok", "hooks.example.com", vec!["grok".to_owned()])
        .with_last_delivery(Some(delivered_at(ago(120), "s1")));
    McpServe::new(
        vec![McpServeServer::new(
            McpServeTransport::http(ADDRESS),
            4242,
            started,
        )],
        tokens,
        vec![webhook],
    )
}

/// Online for two hours, `rtt_ms` apart.
fn online(rtt_ms: u64) -> LinkState {
    LinkState::Online {
        since: two_hours_ago(),
        rtt_ms: Some(rtt_ms),
    }
}

/// The daemons and bridge behind [`open_workstation`]'s page, which must
/// outlive it.
type Kept = ([FakeDaemon; 4], FakeBridge);

/// The Machines page, in the window of the mockups, of this machine,
/// workstation, serving MCP over HTTP since `started` ([`serving`]) with a
/// phone paired, linked with mac and lab-gpu-1, whose daemons say nothing
/// of MCP; vps's Rho is too old to link. Once the MCP tag, the clients and
/// the links show, its shots named `name`.
fn open_workstation(name: &'static str, started: u64) -> (Harness, Kept) {
    let local = FakeDaemon::start(linking());
    let bridge = FakeBridge::set_up(&local, TOKEN);
    local.report_mcp_serve(serving(started));
    let mac = FakeDaemon::start(linking());
    let lab = FakeDaemon::start(linking());
    let vps = FakeDaemon::start(Script::default());
    for (other, name, rtt, path) in [
        (&mac, "mac", 84, LinkPath::Relayed),
        (&lab, "lab-gpu-1", 1, LinkPath::Direct),
    ] {
        local.link_with(other);
        local.call_linked(other, name);
        local.set_link(other, &online(rtt), Some(path));
    }
    let mut ui = open_machines(
        name,
        &local,
        &[
            ("mac", Some(&mac)),
            ("vps", Some(&vps)),
            ("lab-gpu-1", Some(&lab)),
        ],
        WIDE,
        StateDb::in_memory(),
    );
    ui.wait_until("the MCP tag, the clients and the links", |window, _, _| {
        is_visible(window, TAG)
            && is_visible(window, client("grok"))
            && is_visible(window, client("claude-desktop"))
            && is_visible(window, chip("local", "mac"))
            && is_visible(window, chip("local", "lab-gpu-1"))
            && is_visible(window, node("vps"))
    });
    (ui, ([local, mac, lab, vps], bridge))
}

/// The MCP tag on this machine's card.
const TAG: &str = "machine-mcp-tag-local";

/// workstation's node shows the MCP tag, with the server in its tooltip;
/// mac, whose daemon says nothing of MCP, shows none. Grok Bot and Claude
/// Desktop are satellites beside the phone; ci, never used, isn't. The
/// inspector shows the server, every token and the webhook's host alone,
/// with no field a secret could be in.
#[test]
fn a_machine_serving_mcp_shows_its_server_and_clients() {
    let started = ago(5 * 3600);
    let (mut ui, _kept) = open_workstation("machine-mcp", started);
    let since = crate::time::day_of(web_time::UNIX_EPOCH + Duration::from_secs(started));
    ui.act(|window, _| {
        let tooltip = format!("MCP server on {ADDRESS}. On since {since} · 3 tokens · 1 webhook");
        assert_eq!(window.find(TAG).label(), Some(tooltip.as_str()));
        assert!(
            !is_visible(window, "machine-mcp-tag-mac"),
            "mac says nothing of MCP"
        );
        assert!(window.try_find(client("ci")).is_none(), "ci was never used");
    });
    ui.settle();
    ui.shot("nothing-selected");
    ui.act(|window, cx| window.hover(TAG, cx));
    // Past the tooltip's delay.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("tag-tooltip");

    ui.act(|window, cx| window.click(node("local"), cx));
    ui.wait_until("the MCP server in the inspector", |window, _, _| {
        window.try_find("mcp-token-local=ci").is_some()
    });
    ui.act(|window, _| {
        assert_eq!(window.find("mcp-address-local=0").label(), Some(ADDRESS));
        assert!(window.try_find("mcp-token-local=grok").is_some());
        assert!(window.try_find("mcp-token-local=claude-desktop").is_some());
        let hook = window.find("mcp-webhook-local=grok");
        assert!(
            hook.label()
                .is_some_and(|label| label.starts_with("grok, hooks.example.com, ")),
            "the webhook by its host alone: {hook:?}"
        );
        let section = ElementId::from(SharedString::from("machine-mcp-local"));
        assert!(
            window.find("mcp-address-local=0").path().contains(&section),
            "the section's elements are found by it"
        );
        let fields: Vec<_> = window
            .elements()
            .into_iter()
            .filter(|element| element.path().contains(&section))
            .filter(|element| element.role() == Some(Role::TextInput))
            .collect();
        assert!(fields.is_empty(), "a field in the MCP section: {fields:?}");
    });
    // Scrolled as a person would to the MCP section, its address in
    // sight below the graph's bottom row.
    let mut down = px(0.);
    ui.act(|window, _| {
        let view = window.find("machine-graph-view").bounds();
        let address = window.find("mcp-address-local=0").bounds();
        down = address.top() - view.top() - px(240.);
    });
    let delta = ScrollDelta::Pixels(point(px(0.), -down));
    ui.act(|window, cx| window.scroll("machine-graph-view", delta, cx));
    ui.settle();
    ui.shot("inspector");
}

/// Selecting Grok Bot lights it, workstation, mac, lab-gpu-1 and both
/// links, and fades vps, the phone and Claude Desktop, without moving a
/// card; the inspector lists the machines its token reaches.
#[test]
fn a_selected_client_lights_its_way_to_the_machines_it_reaches() {
    let (mut ui, _kept) = open_workstation("machine-mcp-client", ago(5 * 3600));
    let ids = ["local", "mac", "vps", "lab-gpu-1"];
    let mut unselected = None;
    ui.act(|window, _| unselected = Some(geometry(window, &ids)));
    let unselected = unselected.expect("measured");
    ui.act(|window, cx| window.click(client("grok"), cx));
    ui.wait_until("Grok Bot in the inspector", |window, _, _| {
        is_visible(window, "mcp-client-about-local=grok")
    });
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(window.find(client("grok")).selected(), Some(true));
        assert_eq!(geometry(window, &ids), unselected, "the graph as it was");
        let described = |id: ElementId| window.find(id).description().map(str::to_owned);
        let lit = Some("On Grok Bot's path".to_owned());
        for id in [
            client("grok"),
            node("local"),
            node("mac"),
            node("lab-gpu-1"),
            chip("local", "mac"),
            chip("local", "lab-gpu-1"),
        ] {
            assert_eq!(described(id.clone()), lit, "{id:?}");
        }
        let faded = Some("Off Grok Bot's path".to_owned());
        let devices = graph_element_id(GraphItem::Devices(MachineId::local()));
        for id in [node("vps"), client("claude-desktop"), devices] {
            assert_eq!(described(id.clone()), faded, "{id:?}");
        }
        for reached in ["local", "mac", "lab-gpu-1"] {
            let row = SharedString::from(format!("mcp-reach-local=grok={reached}"));
            assert!(window.try_find(row).is_some(), "{reached} reached");
        }
        assert!(window.try_find("mcp-reach-local=grok=vps").is_none());
    });
    ui.shot("client-selected");
    super::machine_links::to_details(&mut ui);
    ui.settle();
    ui.shot("client-details");
}
