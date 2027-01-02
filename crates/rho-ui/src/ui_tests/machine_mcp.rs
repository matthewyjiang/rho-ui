//! Settings → Machines with an MCP server on this machine
//! (`settings_view/machines/mcp.rs`): its MCP tag and inspector section,
//! a satellite for each client that has used a token, and a client
//! selected, which lights its way to the machines its token reaches. A
//! fake daemon says what `rho/mcp/get` would; one from before the method
//! says nothing.

use gpui_kit::{point, Bounds, Pixels, Role, ScrollDelta};
use rho_ui_core::fake_bridge::FakeBridge;
use rho_ui_core::fake_daemon::delivered_at;
use rho_ui_core::{
    GrantAccess, GrantWorkspaces, LinkPath, LinkState, McpServe, McpServeClient, McpServeServer,
    McpServeToken, McpServeTokenMachine, McpServeTokenUse, McpServeTransport, McpServeWebhook,
};

use super::devices::TOKEN;
use super::machine_graph::{assert_clear, WIDE};
use super::machine_links::{chip, node, open_machines, two_hours_ago};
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
    let (mut ui, kept) = open_serving(name, serving(started), WIDE);
    ui.wait_until("the MCP tag, the clients and the links", |window, _, _| {
        is_visible(window, TAG)
            && is_visible(window, client("grok"))
            && is_visible(window, client("claude-desktop"))
            && is_visible(window, chip("local", "mac"))
            && is_visible(window, chip("local", "lab-gpu-1"))
            && is_visible(window, node("vps"))
    });
    (ui, kept)
}

/// The Machines page in `window` as [`open_workstation`] has it, but with
/// workstation's server saying `serve`, once the links show.
fn open_serving(name: &'static str, serve: McpServe, window: Size<Pixels>) -> (Harness, Kept) {
    let local = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&local, TOKEN);
    local.report_mcp_serve(serve);
    let mac = FakeDaemon::start(Script::default());
    let lab = FakeDaemon::start(Script::default());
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
        window,
        StateDb::in_memory(),
    );
    // Drawn, if scrolled out of sight in a small window.
    ui.wait_until("the MCP tag and the links", |window, _, _| {
        window.try_find(TAG).is_some()
            && window.try_find(chip("local", "mac")).is_some()
            && window.try_find(chip("local", "lab-gpu-1")).is_some()
            && window.try_find(node("vps")).is_some()
    });
    (ui, ([local, mac, lab, vps], bridge))
}

/// The MCP tag on this machine's card.
const TAG: &str = "machine-mcp-tag-local";

/// workstation's node shows the MCP tag, with the server in its tooltip;
/// mac, whose daemon says nothing of MCP, shows none. Grok Bot and Claude
/// Desktop are satellites beside the phone; ci, never used, isn't. The
/// inspector shows the server, every token and the webhook's host alone,
/// with no field a secret could be in. The phone, in the clients' line, is
/// named as they are, and its name selects workstation.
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
        assert!(
            is_visible(window, "machine-devices-label-local"),
            "the phone named in the clients' line"
        );
    });
    ui.settle();
    ui.shot("nothing-selected");
    ui.act(|window, cx| window.hover(TAG, cx));
    // Past the tooltip's delay.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("tag-tooltip");

    // The phone's name selects its machine, as the phone does.
    ui.act(|window, cx| window.click("machine-devices-label-local", cx));
    ui.wait_until("the MCP server in the inspector", |window, _, _| {
        window.try_find("mcp-token-local=ci").is_some()
    });
    ui.act(|window, _| {
        assert_eq!(window.find(node("local")).selected(), Some(true));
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
/// links, and fades vps, the phone and Claude Desktop, without obscuring a
/// card; the inspector lists the machines its token reaches.
#[test]
fn a_selected_client_lights_its_way_to_the_machines_it_reaches() {
    let (mut ui, _kept) = open_workstation("machine-mcp-client", ago(5 * 3600));
    let ids = ["local", "mac", "vps", "lab-gpu-1"];
    let graph = ui.bounds_of("machine-graph");
    let start = graph.origin + point(px(24.), px(60.));
    let down = graph.bottom() - ui.bounds_of(client("grok")).bottom() - px(20.);
    ui.act(|window, cx| window.drag(start, start + point(px(0.), down), cx));
    ui.settle();
    ui.act(|window, cx| window.click(client("grok"), cx));
    ui.wait_until("Grok Bot in the inspector", |window, _, _| {
        is_visible(window, "mcp-client-about-local=grok")
    });
    ui.settle();
    ui.act(|window, _| {
        assert!(
            window.find(client("grok")).bounds().bottom()
                <= window.find("machine-graph").bounds().bottom()
        );
        assert_eq!(window.find(client("grok")).selected(), Some(true));
        assert_clear(window, &ids);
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

/// Client names, each the client of a token `t{index}`, used a
/// minute apart, the first most recently.
fn clients(count: usize) -> McpServe {
    let names = [
        "Claude Desktop",
        "Grok Bot",
        "Codex",
        "Cursor",
        "Zed",
        "Windsurf",
        "Cline",
        "Goose",
        "Continue",
        "Aider",
        "OpenHands",
        "Copilot",
    ];
    let tokens = (0..count)
        .map(|index| {
            let used = McpServeTokenUse::new(
                ago(60 * (u64::try_from(index).expect("small") + 1)),
                Some(McpServeClient::new(names[index], "1.0.0")),
            );
            McpServeToken::new(
                format!("t{index}"),
                GrantAccess::Read,
                vec![PathBuf::from("/")],
                Vec::new(),
            )
            .with_last_use(Some(used))
        })
        .collect();
    let server = McpServeServer::new(McpServeTransport::http(ADDRESS), 4242, ago(3600));
    McpServe::new(vec![server], tokens, Vec::new())
}

/// What the graph in `window` draws whatever its clients: the cards, the
/// chips of this machine's links and the phone, each by name.
fn before_clients(window: &Window) -> Vec<(String, Bounds<Pixels>)> {
    let devices = graph_element_id(GraphItem::Devices(MachineId::local()));
    let mut fixed = vec![("devices".to_owned(), window.find(devices).bounds())];
    for id in ["local", "mac", "vps", "lab-gpu-1"] {
        let card = window.try_find(node(id)).map(|found| found.bounds());
        fixed.extend(card.map(|bounds| (id.to_owned(), bounds)));
    }
    for far in ["mac", "lab-gpu-1"] {
        let found = window
            .try_find(chip("local", far))
            .map(|found| found.bounds());
        fixed.extend(found.map(|bounds| (format!("chip {far}"), bounds)));
    }
    fixed
}

/// Whether `a` and `b` cover each other, by more than half a pixel.
fn cover(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    a.left() + slack < b.right()
        && b.left() + slack < a.right()
        && a.top() + slack < b.bottom()
        && b.top() + slack < a.bottom()
}

/// The Machines page in `window` with this machine alone, a phone paired
/// and its server saying `serve`, once its tag shows.
fn open_alone(
    name: &'static str,
    serve: McpServe,
    window: Size<Pixels>,
) -> (Harness, (FakeDaemon, FakeBridge)) {
    let local = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&local, TOKEN);
    local.report_mcp_serve(serve);
    let mut ui = open_machines(name, &local, &[], window, StateDb::in_memory());
    ui.wait_until("the MCP tag", |window, _, _| window.try_find(TAG).is_some());
    (ui, (local, bridge))
}

/// With twelve clients, this machine shows the most recently used beside
/// its phone and one satellite counting the rest: named, in a line on its
/// left, beside three machines in the mockups' window and alone in the
/// shortest; fanned out, unnamed, in the smallest window, where only the
/// count has room. No client's square or name covers another, a card, a
/// chip or the phone, or leaves the graph. Selecting the count shows
/// every token, and a folded client opened from there selects the count.
#[test]
fn twelve_clients_fold_into_a_count_that_shows_every_token() {
    let smallest = size(px(720.), px(480.));
    let shortest = size(px(1366.), px(480.));
    for (window, name, alone, labelled) in [
        (WIDE, "machine-mcp-twelve", false, true),
        (smallest, "machine-mcp-twelve-smallest", false, false),
        (shortest, "machine-mcp-twelve-alone", true, true),
    ] {
        // The daemons the page talks to, kept until it is done.
        let (mut ui, kept): (Harness, Box<dyn std::any::Any>) = if alone {
            let (ui, kept) = open_alone(name, clients(12), window);
            (ui, Box::new(kept))
        } else {
            let (ui, kept) = open_serving(name, clients(12), window);
            (ui, Box::new(kept))
        };
        let more = graph_element_id(GraphItem::MoreClients(MachineId::local()));
        ui.wait_until("the count", |window, _, _| {
            window.try_find(more.clone()).is_some()
        });
        ui.settle();
        ui.act(|window, _| {
            let graph = window.find("machine-canvas").bounds();
            let shown: Vec<usize> = (0..12)
                .filter(|index| window.try_find(client(&format!("t{index}"))).is_some())
                .collect();
            // The most recently used, t0 first, beside the count.
            assert_eq!(shown, (0..shown.len()).collect::<Vec<_>>(), "{name}");
            assert_eq!(shown.is_empty(), !labelled, "{name}: clients of their own");
            let count = if shown.is_empty() {
                "12 clients".to_owned()
            } else {
                format!("{} more clients", 12 - shown.len())
            };
            assert_eq!(window.find(more.clone()).label(), Some(count.as_str()));
            let mut drawn = vec![("count".to_owned(), window.find(more.clone()).bounds())];
            let count_name = window.try_find("mcp-client-label-local=more-clients");
            assert_eq!(count_name.is_some(), labelled, "{name}: the count's name");
            drawn.extend(count_name.map(|found| ("count's name".to_owned(), found.bounds())));
            // The phone is named as the clients beside it are.
            let phone = window.try_find("machine-devices-label-local");
            assert_eq!(phone.is_some(), labelled, "{name}: the phone's name");
            drawn.extend(phone.map(|found| ("the phone's name".to_owned(), found.bounds())));
            for index in shown {
                let token = format!("t{index}");
                drawn.push((token.clone(), window.find(client(&token)).bounds()));
                let words = SharedString::from(format!("mcp-client-label-local=client-{token}"));
                let label = window.try_find(words).map(|found| found.bounds());
                assert_eq!(label.is_some(), labelled, "{name}: {token}'s name");
                drawn.extend(label.map(|bounds| (format!("{token}'s name"), bounds)));
            }
            // Each client's square or name clears the others and all of
            // that; how the cards and chips clear one another is the
            // machine graph's own (`machine_graph.rs`).
            let clients = drawn.len();
            drawn.extend(before_clients(window));
            for (index, (a, at)) in drawn.iter().enumerate().take(clients) {
                assert!(
                    at.left() >= graph.left()
                        && at.right() <= graph.right()
                        && at.top() >= graph.top()
                        && at.bottom() <= graph.bottom(),
                    "{name}: {a} leaves the graph: {at:?} in {graph:?}"
                );
                for (b, bt) in &drawn[index + 1..] {
                    assert!(!cover(*at, *bt), "{name}: {a} covers {b}");
                }
            }
        });
        ui.shot("nothing-selected");
        ui.act(|window, cx| window.click(more.clone(), cx));
        ui.wait_until("every token in the inspector", |window, _, _| {
            window.try_find("mcp-token-local=t11").is_some()
        });
        ui.act(|window, _| {
            assert_eq!(window.find(more.clone()).selected(), Some(true));
            for index in 0..12 {
                let row = SharedString::from(format!("mcp-token-local=t{index}"));
                assert!(window.try_find(row).is_some(), "t{index} listed");
            }
        });
        ui.shot("count-selected");
        // t11, used longest ago, is always folded, and its row is last.
        super::machine_links::to_details(&mut ui);
        ui.act(|window, cx| window.click("mcp-token-client-local=t11", cx));
        let about = "mcp-client-about-local=t11";
        ui.wait_until("the folded client in the inspector", |window, _, _| {
            window.try_find(about).is_some()
        });
        ui.act(|window, _| {
            assert_eq!(
                window.find(more.clone()).selected(),
                Some(true),
                "{name}: a folded client selects its count"
            );
        });
        drop(kept);
    }
}

#[test]
fn a_panned_column_keeps_its_last_client_visible() {
    let (mut ui, _kept) = open_alone("machine-client-column", clients(6), WIDE);
    ui.wait_until("the last client", |window, _, _| {
        is_visible(window, client("t5"))
    });
    ui.settle();
    let start = ui.bounds_of("machine-graph").origin + point(px(24.), px(60.));
    ui.act(|window, cx| window.drag(start, start + point(px(0.), px(90.)), cx));
    ui.settle();
    ui.act(|window, cx| window.click(client("t5"), cx));
    ui.settle();
    ui.act(|window, _| {
        let last = window.find(client("t5"));
        assert_eq!(last.selected(), Some(true));
        assert!(last.bounds().bottom() <= window.find("machine-graph").bounds().bottom());
    });
}

/// Pair device acts on the client inspector's host, not this machine.
#[test]
fn pair_on_the_selected_clients_machine() {
    let local = FakeDaemon::start(Script::default());
    let remote = FakeDaemon::start(Script::default());
    let _bridge = FakeBridge::set_up(&remote, TOKEN);
    remote.report_mcp_serve(serving(ago(3600)));
    let mut ui = open_machines(
        "machine-client-pair",
        &local,
        &[("box", Some(&remote))],
        WIDE,
        StateDb::in_memory(),
    );
    let client = graph_element_id(GraphItem::MoreClients(MachineId::from("box")));
    ui.wait_until("the remote client", |window, _, _| {
        is_visible(window, client.clone())
    });
    ui.act(|window, cx| window.click(client, cx));
    ui.wait_until("the remote inspector", |window, _, _| {
        window
            .try_find("inspected-machine")
            .is_some_and(|scope| scope.label() == Some("box"))
    });
    ui.click("machines-pair");
    ui.wait_until("pairing on box", |window, _, _| {
        assert!(window.try_find("machine-head-state-local").is_none());
        window.try_find("pairing-string-box").is_some()
    });
}
