//! MCP servers on the Machines page: what each connected machine's daemon
//! says of its `rho mcp serve` (`rho/mcp/get`), read as the page reads
//! links, whenever it does ([`SettingsView::read_all_links`]). A machine running one shows an
//! MCP tag after its name in the graph, with the server in its tooltip
//! ([`tag`]), and an MCP server section in the inspector: the servers,
//! each token, each webhook ([`SettingsView::mcp_section`]). Each token
//! some client has used is that client's satellite of the machine, a
//! rounded square on a dashed tether ([`satellite`]); selecting one lights
//! its way to the machines its token reaches through the links of the
//! machine it calls ([`SettingsView::client_spotlight`]), and the
//! inspector shows the token and those machines, each held to what that
//! link lets the serving machine do there
//! ([`SettingsView::client_inspector`]).
//!
//! A daemon from before `rho/mcp/get` has nothing to say, and the page
//! says nothing of it. Nothing here is a secret: the daemon sends no
//! token's, and of a webhook's URL only its host.

mod inspector;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    badge::Badge, h_flex, tooltip::Tooltip, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Rems, SharedString,
    StatefulInteractiveElement as _, Styled, WeakEntity,
};
use rho_ui_core::{
    Daemon, McpServe, McpServeClient, McpServeServer, McpServeToken, McpServeTokenMachine,
    McpServeTransport,
};
use rho_ui_widgets::graph::{ItemState, Selection, Side, Spotlight};

use super::graph::{clock, Item};
use super::links::{Linked, Mesh};
use super::{Inspected, SettingsView};
use crate::{
    design::space,
    machines::MachineId,
    rho_settings::RhoSettings,
    time,
    workspaces::{tilde, Workspaces},
};

/// How wide a client's name and when it was last seen may grow beside
/// its satellite: 6 rems, as wide as "Claude Desktop" at the graph's
/// small text, before it truncates.
pub(super) const CLIENT_LABEL_WIDTH: Rems = rems(6.);

/// Between a client's satellite and its label beside it.
pub(super) const CLIENT_LABEL_GAP: Rems = rems(0.375);

/// How long after its last call a client counts as active, its
/// satellite's dot green: 5 minutes. A server writes a token's last use at
/// most about once a minute (rho-protocol's `McpServeTokenUse::at`), so a
/// client that keeps calling never shows idle.
const ACTIVE_SECS: i64 = 5 * 60;

/// The page's hold on each connected machine's `rho mcp serve`.
pub(super) struct McpFields {
    machines: HashMap<MachineId, McpRead>,
    rho_settings: Entity<RhoSettings>,
    /// Each machine's home, to show paths there from `~`.
    workspaces: Entity<Workspaces>,
}

/// What the page knows of one machine's server. One read runs at a time:
/// one asked while another runs follows it, and the one it follows,
/// perhaps through a daemon since reconnected, is dropped.
#[derive(Default)]
struct McpRead {
    /// What the last read found; `None` until one lands, or after one
    /// failed.
    serve: Option<McpServe>,
    reading: bool,
    again: bool,
}

impl McpFields {
    pub(super) fn new(rho_settings: &Entity<RhoSettings>, workspaces: &Entity<Workspaces>) -> Self {
        Self {
            machines: HashMap::new(),
            rho_settings: rho_settings.clone(),
            workspaces: workspaces.clone(),
        }
    }

    /// `machine`'s daemon, while it is connected and says what its
    /// `rho mcp serve` is doing.
    fn daemon(&self, machine: &MachineId, cx: &App) -> Option<Daemon> {
        let daemon = self.rho_settings.read(cx).daemon(machine)?;
        daemon.info().reports_mcp_serve().then_some(daemon)
    }

    /// What `machine`'s daemon last said of its `rho mcp serve`.
    fn read(&self, machine: &MachineId) -> Option<&McpServe> {
        self.machines.get(machine)?.serve.as_ref()
    }

    /// What `machine`'s daemon last said of its `rho mcp serve`, while one
    /// runs there.
    pub(super) fn running(&self, machine: &MachineId) -> Option<&McpServe> {
        self.read(machine).filter(|serve| !serve.servers.is_empty())
    }

    /// The token `name` of `machine`'s server, as last read.
    pub(super) fn token(&self, machine: &MachineId, name: &str) -> Option<&McpServeToken> {
        self.read(machine)?
            .tokens
            .iter()
            .find(|token| token.name == name)
    }

    /// Every token a client has used, each a satellite of its machine,
    /// with the machine: by machine, then as its daemon lists them.
    pub(super) fn clients(&self) -> Vec<(MachineId, &McpServeToken)> {
        let mut clients: Vec<(MachineId, &McpServeToken)> = self
            .machines
            .iter()
            .filter_map(|(machine, read)| Some((machine, read.serve.as_ref()?)))
            .flat_map(|(machine, serve)| {
                (serve.tokens.iter())
                    .filter(|token| token.last_use.is_some())
                    .map(|token| (machine.clone(), token))
            })
            .collect();
        clients.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        clients
    }

    /// Whether `machine`'s server has a client to show.
    pub(super) fn has_clients(&self, machine: &MachineId) -> bool {
        self.read(machine)
            .is_some_and(|serve| serve.tokens.iter().any(|token| token.last_use.is_some()))
    }

    /// What the graph shows of each machine's server this frame, with
    /// `selected` selected, for `view`.
    pub(super) fn shown(
        &self,
        selected: Option<&Inspected>,
        view: &WeakEntity<SettingsView>,
    ) -> McpShown {
        let running = (self.machines.keys())
            .filter_map(|machine| Some((machine.clone(), self.running(machine)?.clone())))
            .collect();
        let clients = (self.clients().into_iter())
            .map(|(machine, token)| ((machine, token.name.clone()), token.clone()))
            .collect();
        let via = match selected {
            Some(Inspected::Client(machine, _)) => Some(machine.clone()),
            _ => None,
        };
        McpShown {
            running,
            clients,
            via,
            view: view.clone(),
        }
    }

    /// `path` on `machine`, its home shown as `~`.
    fn path(&self, machine: &MachineId, path: &Path, cx: &App) -> String {
        let home = self.workspaces.read(cx).home(machine);
        tilde(path, home.as_deref())
    }
}

impl SettingsView {
    /// Reads the server of each connected machine whose daemon says what
    /// it is doing, and forgets every other machine's: as the page reads
    /// links, whenever it does.
    pub(super) fn read_all_mcp(&mut self, cx: &mut Context<'_, Self>) {
        let mcp = &mut self.machines.mcp;
        let due: Vec<(MachineId, Daemon)> = (mcp.rho_settings.read(cx).machines())
            .filter_map(|machine| Some((machine.clone(), mcp.daemon(machine, cx)?)))
            .collect();
        let before = mcp.machines.len();
        mcp.machines
            .retain(|machine, _| due.iter().any(|(due, _)| due == machine));
        if mcp.machines.len() != before {
            self.sync_graph(cx);
            cx.notify();
        }
        for (machine, daemon) in due {
            self.read_mcp(machine, daemon, cx);
        }
    }

    /// Reads `machine`'s server through its `daemon`, once the read
    /// running, if any, lands.
    fn read_mcp(&mut self, machine: MachineId, daemon: Daemon, cx: &mut Context<'_, Self>) {
        let read = self
            .machines
            .mcp
            .machines
            .entry(machine.clone())
            .or_default();
        if read.reading {
            read.again = true;
            return;
        }
        read.reading = true;
        cx.spawn(async move |this, cx| {
            let serve = daemon.mcp_serve().await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let Some(read) = this.machines.mcp.machines.get_mut(&machine) else {
                    return;
                };
                read.reading = false;
                if std::mem::take(&mut read.again) {
                    if let Some(daemon) = this.machines.mcp.daemon(&machine, cx) {
                        this.read_mcp(machine, daemon, cx);
                    }
                    return;
                }
                let changed = read.serve != serve;
                read.serve = serve;
                if changed {
                    this.sync_graph(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// What the graph shows of the machines' MCP servers in one frame, kept by
/// its renderer: each server running, each client, and the machine whose
/// client is selected.
pub(super) struct McpShown {
    running: HashMap<MachineId, McpServe>,
    clients: HashMap<(MachineId, String), McpServeToken>,
    via: Option<MachineId>,
    view: WeakEntity<SettingsView>,
}

impl McpShown {
    /// The MCP tag of `machine`'s card, while it runs a server.
    pub(super) fn tag(&self, machine: &MachineId, cx: &App) -> Option<AnyElement> {
        Some(tag(machine, self.running.get(machine)?, cx))
    }

    /// Whether a client of `machine`'s server is selected.
    pub(super) fn via(&self, machine: &MachineId) -> bool {
        self.via.as_ref() == Some(machine)
    }

    /// The satellite of the client of `machine`'s token `name`.
    pub(super) fn client(
        &self,
        machine: &MachineId,
        name: &str,
        state: &ItemState,
        cx: &App,
    ) -> AnyElement {
        let Some(token) = self.clients.get(&(machine.clone(), name.to_owned())) else {
            return div().into_any_element();
        };
        let (view, machine, name) = (self.view.clone(), machine.clone(), name.to_owned());
        let select = move |cx: &mut App| {
            let inspected = Inspected::Client(machine.clone(), name.clone());
            let _ = view.update(cx, |this, cx| this.inspect(Some(inspected), cx));
        };
        satellite(token, state, select, cx)
    }
}

/// The tag after a machine's name in the graph while it runs an MCP
/// server, with the server's address, since when it is on, and how many
/// tokens and webhooks it has on hover.
fn tag(machine: &MachineId, serve: &McpServe, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = tooltip_lines(serve);
    let spoken: SharedString = lines.join(". ").into();
    div()
        .id(SharedString::from(format!("machine-mcp-tag-{machine}")))
        .test_support()
        .aria_label(spoken)
        .flex_shrink_0()
        .tooltip(move |window, cx| {
            let lines = lines.clone();
            Tooltip::element(move |_, cx| {
                let muted = cx.theme().muted_foreground;
                v_flex()
                    .gap(space::PART)
                    .children(lines.iter().enumerate().map(|(index, line)| {
                        div()
                            .when(index > 0, |line| line.text_color(muted))
                            .child(line.clone())
                    }))
            })
            .build(window, cx)
        })
        .child(tag_line(Lucide::Plug, "MCP", theme.muted_foreground))
        .into_any_element()
}

/// A tag as the sidebar shows a session's machine: a small icon and text
/// in `color`, with no border or background.
fn tag_line(icon: Lucide, text: impl Into<SharedString>, color: Hsla) -> gpui_kit::Div {
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .text_xs()
        .text_color(color)
        .child(Icon::new(icon).xsmall())
        .child(text.into())
}

/// The tag's tooltip: where each server serves, then since when the
/// oldest is on and how many tokens and webhooks they share.
fn tooltip_lines(serve: &McpServe) -> Vec<String> {
    let counts = format!(
        "{} · {}",
        count(serve.tokens.len(), "token", "tokens"),
        count(serve.webhooks.len(), "webhook", "webhooks")
    );
    let tail = match serve.servers.iter().map(|server| server.started_at).min() {
        Some(since) => format!("On since {} · {counts}", clock(since)),
        None => counts,
    };
    serve
        .servers
        .iter()
        .map(|server| format!("MCP server {}", serves(server)))
        .chain([tail])
        .collect()
}

/// Where `server` serves: on its URL, or over its host's standard input.
fn serves(server: &McpServeServer) -> String {
    match &server.transport {
        McpServeTransport::Http { url, .. } => format!("on {url}"),
        McpServeTransport::Stdio => "over stdio".to_owned(),
        _ => "on a transport this Rho UI doesn't know".to_owned(),
    }
}

/// `n` things, `one` or `many`.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// What a client calls itself, or its token's name until one has.
pub(super) fn client_name(token: &McpServeToken) -> String {
    client_of(token).map_or_else(|| token.name.clone(), |client| client.name.clone())
}

/// The client that last called with `token`, where it said who it is.
fn client_of(token: &McpServeToken) -> Option<&McpServeClient> {
    token.last_use.as_ref()?.client.as_ref()
}

/// How many seconds before `now` `at` was, both Unix times.
fn age(at: u64, now: i64) -> i64 {
    now - i64::try_from(at).unwrap_or(i64::MAX)
}

/// `what` and how long before `now` `at` was, both Unix times: "Seen 2m
/// ago", or "Seen just now".
fn ago(what: &str, at: u64, now: i64) -> String {
    match time::relative_age(age(at, now)).as_str() {
        "now" => format!("{what} just now"),
        age => format!("{what} {age} ago"),
    }
}

/// When a client last called with `token`.
fn seen(token: &McpServeToken, now: i64) -> String {
    token
        .last_use
        .as_ref()
        .map_or_else(|| "Never used".to_owned(), |used| ago("Seen", used.at, now))
}

/// Whether a client called with `token` within [`ACTIVE_SECS`].
fn active(token: &McpServeToken, now: i64) -> bool {
    token
        .last_use
        .as_ref()
        .is_some_and(|used| age(used.at, now) < ACTIVE_SECS)
}

/// The dot on a client's square: green while it is [`active`].
fn status_dot(token: &McpServeToken, now: i64, cx: &App) -> Badge {
    let theme = cx.theme();
    let status = if active(token, now) {
        theme.success
    } else {
        theme.muted_foreground
    };
    Badge::new().dot().color(status)
}

/// What assistive technology, and the graph, call a client's satellite.
pub(super) fn spoken(token: &McpServeToken, now: i64) -> String {
    format!("{}, {}", client_name(token), seen(token, now))
}

/// A client's satellite: a rounded square, where a device's is round,
/// with a dot green while it is active, and its name and when it was last
/// seen beside it, past its own side of its machine. Pressing the words
/// selects it too, as `select` does.
fn satellite(
    token: &McpServeToken,
    state: &ItemState,
    select: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let now = time::now_unix();
    let border = if state.selected || state.focused {
        theme.ring
    } else {
        theme.border
    };
    let side = state.side.unwrap_or(Side::Left);
    let words = v_flex()
        .max_w(CLIENT_LABEL_WIDTH)
        .text_xs()
        .whitespace_nowrap()
        .when(side == Side::Left, Styled::items_end)
        .child(
            div()
                .max_w_full()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(client_name(token)),
        )
        .child(
            div()
                .max_w_full()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(seen(token, now)),
        );
    // A label centred above or below its satellite, with half its room
    // either side.
    let spill = rems(-CLIENT_LABEL_WIDTH.0 / 2.);
    let centred = |beside: gpui_kit::Div| beside.left(spill).right(spill).justify_center();
    let beside = div()
        .absolute()
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| select(cx))
        .map(|beside| match side {
            Side::Left => beside
                .right_full()
                .top_0()
                .bottom_0()
                .mr(CLIENT_LABEL_GAP)
                .justify_end(),
            Side::Right => beside.left_full().top_0().bottom_0().ml(CLIENT_LABEL_GAP),
            Side::Above => centred(beside.bottom_full().mb_1()),
            Side::Below => centred(beside.top_full().mt_1()),
        })
        .child(words);
    div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .bg(if state.selected {
            theme.secondary
        } else {
            theme.background
        })
        .cursor_pointer()
        .child(status_dot(token, now, cx).child(Icon::new(Lucide::Bot).small()))
        .child(beside)
        .into_any_element()
}

/// Where `token` of `server`'s MCP server reaches past it: each machine
/// it names, with the link `server` keeps by that name and the index of
/// its far end, or `None` while `server` keeps no link by it.
fn reach<'a>(
    token: &'a McpServeToken,
    server: &'a Item,
    mesh: &'a Mesh,
) -> impl Iterator<Item = (&'a McpServeTokenMachine, Option<(&'a Linked, usize)>)> {
    (token.machines.iter()).map(|target| (target, mesh.linked_as(server, &target.machine)))
}

impl SettingsView {
    /// What the graph lights while the client of `machine`'s token `name`
    /// is selected: the client, its machine, and each machine its token
    /// reaches, with the link it reaches it over. `None` while the token
    /// isn't read.
    pub(super) fn client_spotlight(
        &self,
        machine: &MachineId,
        name: &str,
        mesh: &Mesh,
    ) -> Option<Spotlight<Item>> {
        let token = self.machines.mcp.token(machine, name)?;
        let server = Item::Machine(machine.clone());
        let mut lit: HashSet<Selection<Item>> = HashSet::from([
            Selection::Node(Item::Client(machine.clone(), name.to_owned())),
            Selection::Node(server.clone()),
        ]);
        for (_, link) in reach(token, &server, mesh) {
            if let Some((link, far)) = link {
                lit.insert(Selection::Node(link.ends[far].clone()));
                lit.insert(Selection::Edge(link.ends[0].clone(), link.ends[1].clone()));
            }
        }
        let client = client_name(token);
        Some(Spotlight {
            lit,
            lit_description: format!("On {client}'s path").into(),
            faded_description: format!("Off {client}'s path").into(),
        })
    }
}
