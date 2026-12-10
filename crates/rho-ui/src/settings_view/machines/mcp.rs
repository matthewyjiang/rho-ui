//! MCP servers on the Machines page: what each connected machine's daemon
//! says of its `rho mcp serve` (`rho/mcp/get`), read as the page reads
//! links, at once and then every [`IDLE`]. A machine running one shows an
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
    badge::Badge, h_flex, tag::Tag, tooltip::Tooltip, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, WeakEntity,
};
use rho_ui_core::{Daemon, McpServe, McpServeServer, McpServeToken, McpServeTransport};
use rho_ui_widgets::graph::{ItemState, Selection, Side, Spotlight};

use super::graph::{clock, Item};
use super::links::{Mesh, IDLE};
use super::{Inspected, SettingsView};
use crate::{
    design::space,
    machines::MachineId,
    rho_settings::RhoSettings,
    time,
    workspaces::{tilde, Workspaces},
};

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
    _poll: Task<()>,
    _connected: Subscription,
}

/// What the page knows of one machine's server. One read runs at a time:
/// one asked while another runs follows it.
#[derive(Default)]
struct McpRead {
    /// What the last read found; `None` until one lands, or after one
    /// failed.
    serve: Option<McpServe>,
    reading: bool,
    again: bool,
}

impl McpFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        workspaces: &Entity<Workspaces>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let connected = cx.observe(rho_settings, |this, _, cx| this.read_all_mcp(cx));
        let poll = cx.spawn(async move |this, cx| loop {
            if this.update(cx, SettingsView::read_all_mcp).is_err() {
                break;
            }
            cx.background_executor().timer(IDLE).await;
        });
        Self {
            machines: HashMap::new(),
            rho_settings: rho_settings.clone(),
            workspaces: workspaces.clone(),
            _poll: poll,
            _connected: connected,
        }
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
    /// it is doing, and forgets every other machine's.
    fn read_all_mcp(&mut self, cx: &mut Context<'_, Self>) {
        let mcp = &mut self.machines.mcp;
        let rho_settings = mcp.rho_settings.read(cx);
        let due: Vec<(MachineId, Daemon)> = rho_settings
            .machines()
            .filter_map(|machine| Some((machine.clone(), rho_settings.daemon(machine)?)))
            .filter(|(_, daemon)| daemon.info().reports_mcp_serve())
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
                let changed = read.serve != serve;
                read.serve = serve;
                if std::mem::take(&mut read.again) {
                    this.read_mcp(machine, daemon, cx);
                }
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
        .child(
            Tag::custom(theme.background, theme.muted_foreground, theme.border)
                .small()
                .child(
                    h_flex()
                        .gap_1()
                        .child(Icon::new(Lucide::Plug).xsmall())
                        .child("MCP"),
                ),
        )
        .into_any_element()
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
    token
        .last_use
        .as_ref()
        .and_then(|used| used.client.as_ref())
        .map_or_else(|| token.name.clone(), |client| client.name.clone())
}

/// `what` and how long before `now` `at` was, both Unix times: "Seen 2m
/// ago", or "Seen just now".
fn ago(what: &str, at: u64, now: i64) -> String {
    match time::relative_age(now - i64::try_from(at).unwrap_or(i64::MAX)).as_str() {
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
        .is_some_and(|used| now - i64::try_from(used.at).unwrap_or(i64::MAX) < ACTIVE_SECS)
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
    let status = if active(token, now) {
        theme.success
    } else {
        theme.muted_foreground
    };
    let border = if state.selected || state.focused {
        theme.ring
    } else {
        theme.border
    };
    let side = state.side.unwrap_or(Side::Left);
    // As wide as `graph::CLIENT_LABEL_ROOM` leaves it.
    let words = v_flex()
        .max_w(rems(6.))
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
    // A label as wide as its satellite and 3 rems either side, centred
    // above or below it.
    let centred = |beside: gpui_kit::Div| beside.left(rems(-3.)).w(rems(7.875)).justify_center();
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
                .mr_1p5()
                .justify_end(),
            Side::Right => beside.left_full().top_0().bottom_0().ml_1p5(),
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
        .child(
            Badge::new()
                .dot()
                .color(status)
                .child(Icon::new(Lucide::Bot).small()),
        )
        .child(beside)
        .into_any_element()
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
        for reach in &token.machines {
            if let Some((link, far)) = mesh.linked_as(&server, &reach.machine) {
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
