//! A session's MCP servers in trouble, in the composer's footer: a plug
//! mark that shows only while one of the session's servers needs a key or
//! a sign-in, failed, timed out, has an invalid config, or is still
//! connecting, or while the session still loads its tool sources. Clicking
//! it lists the session's servers, those that need a key or a sign-in or
//! failed first with why, and every server's lines from the daemon on
//! hover. When all is well, nothing shows.
//!
//! The list's Reload servers reconciles the session's servers with the
//! daemon's config and stored secrets (`rho/session/mcp/reload`), between
//! turns only, and says what it did. A server that waits for stored secrets
//! gets a key field for each ([`keys`]); one that waits for an OAuth
//! sign-in gets Sign in ([`crate::mcp_sign_in`]), after which rho starts it
//! again in the session.
//!
//! The daemon pushes no changes to the servers (`rho/session/mcp`), so the
//! view reads them once its session is loaded, again after a reconnect
//! loads it anew, and whenever a turn ends.
//! While they are still starting it reads again every [`STARTUP_POLL`]
//! until they settle.

use std::ops::Range;
use std::sync::LazyLock;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    popover::Popover,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, AsyncApp, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Task, WeakEntity, Window,
};
use rho_ui_core::{
    Daemon, DaemonError, SessionId, SessionMcpInventoryAnswer, SessionMcpReloadAnswer,
    SessionMcpReloadOutcome, SessionMcpServerAnswer, SessionMcpStatus,
};

use crate::auths::Auths;
use crate::design::ghost_on_secondary;
use crate::design::{space, TOOL};
use crate::machines::MachineId;
use crate::mcp_sign_in;
use keys::KeyField;

mod keys;

/// How long to wait to read again while a server connects or tool sources
/// load. rho starts a session's servers in seconds, and the read is one
/// small request, so the mark goes within a second of the last server
/// coming up.
const STARTUP_POLL: Duration = Duration::from_secs(1);

const LIST_WIDTH: gpui_kit::Rems = rems(22.);

/// Why Reload waits: the daemon reloads a session's servers only between
/// its turns.
pub(crate) const RELOAD_WAITS: &str = "Reload once the turn ends";

/// The MCP servers of one session, as last read, drawn as the mark. A
/// reconnect brings a new one, read once the session is loaded again.
pub(crate) struct McpStatus {
    daemon: Daemon,
    session: SessionId,
    /// The servers as last read, those that need the user first; a failed
    /// read keeps them, as the mark is about the servers, not the
    /// connection.
    servers: Vec<SessionMcpServerAnswer>,
    /// How many of them failed, and how many still connect.
    failed: usize,
    connecting: usize,
    tool_sources_loading: bool,
    /// How many need a key, and how many a sign-in.
    keys: usize,
    sign_ins: usize,
    /// What signs a server in, on the session's machine; a subagent's
    /// session, which has no composer, has none.
    signs_in: Option<(Entity<Auths>, MachineId)>,
    /// A turn runs, so the daemon would refuse a reload.
    turn_running: bool,
    /// Why the session's runtime can't reload its servers, as the daemon
    /// says: Reload servers stays off, saying so.
    reload_refused: Option<SharedString>,
    /// Whether the list is open: what a reload did shows only there.
    open: bool,
    reload: Reload,
    /// What the last reload did, when the list was closed as it answered:
    /// Settings asked it, and says it in its notice.
    unseen: Option<SharedString>,
    /// A field for each stored secret the servers wait for, in their order.
    key_fields: Vec<KeyField>,
    /// The list's, which takes the keyboard back from a key field once it
    /// saves, so Escape still closes the list once the field goes.
    focus: FocusHandle,
    /// The read or reload under way, and the reads after it while servers
    /// start; a newer one replaces it.
    load: Task<()>,
}

impl McpStatus {
    /// The mark of `session`, on `daemon`, read once the session is loaded
    /// ([`Self::refresh`]).
    pub(crate) fn new(
        daemon: Daemon,
        session: SessionId,
        signs_in: Option<(Entity<Auths>, MachineId)>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            daemon,
            session,
            servers: Vec::new(),
            failed: 0,
            connecting: 0,
            tool_sources_loading: false,
            keys: 0,
            sign_ins: 0,
            signs_in,
            turn_running: false,
            reload_refused: None,
            open: false,
            reload: Reload::Idle,
            unseen: None,
            key_fields: Vec::new(),
            focus: cx.focus_handle(),
            load: Task::ready(()),
        }
    }

    /// The session's turn runs, as its view says after each change, so
    /// Reload waits.
    pub(crate) fn turn_began(&mut self, cx: &mut Context<'_, Self>) {
        if !self.turn_running {
            self.turn_running = true;
            cx.notify();
        }
    }

    /// Says why the session's runtime can't reload its servers, from its
    /// engine; `None` when it can.
    pub(crate) fn set_reload_refused(
        &mut self,
        refused: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.reload_refused != refused {
            self.reload_refused = refused;
            cx.notify();
        }
    }

    /// No turn runs, as its view says after each change. Once one ends,
    /// which can start a server or see one fail, the servers are read
    /// again.
    pub(crate) fn turn_ended(&mut self, cx: &mut Context<'_, Self>) {
        if self.turn_running {
            self.turn_running = false;
            self.reload = Reload::Idle;
            self.refresh(cx);
        }
    }

    /// The servers as last read, for Settings → MCP & hooks, which shows
    /// how the session on screen sees each.
    pub(crate) fn servers(&self) -> &[SessionMcpServerAnswer] {
        &self.servers
    }

    /// Whether a turn runs, so the daemon would refuse a reload.
    pub(crate) fn turn_running(&self) -> bool {
        self.turn_running
    }

    /// Whether a reload is on its way.
    pub(crate) fn reloading(&self) -> bool {
        matches!(self.reload, Reload::Running)
    }

    /// What the last reload did, if it answered with the list closed and
    /// no read or reload came since.
    pub(crate) fn unseen_reload(&self) -> Option<&SharedString> {
        self.unseen.as_ref()
    }

    /// Reconciles the session's servers with the daemon's config, as
    /// `config.toml` and the stored secrets are now, says what that did,
    /// and takes in the servers it answers with.
    pub(crate) fn reload_servers(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(why) = self.reload_refused.clone() {
            self.reload = Reload::Did(why.clone());
            self.unseen = (!self.open).then_some(why);
            cx.notify();
            return;
        }
        let (daemon, session) = (self.daemon.clone(), self.session.clone());
        self.reload = Reload::Running;
        self.unseen = None;
        cx.notify();
        self.load = cx.spawn(async move |this, cx| {
            let result = daemon.reload_mcp_servers(&session).await;
            let Ok(starting) = this.update(cx, |this, cx| this.reloaded(result, cx)) else {
                return;
            };
            if starting {
                cx.background_executor().timer(STARTUP_POLL).await;
                poll(&daemon, &session, &this, cx).await;
            }
        });
    }

    /// Takes in what a reload answered; says whether servers are still
    /// starting.
    fn reloaded(
        &mut self,
        result: Result<SessionMcpReloadAnswer, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let (said, starting) = match result {
            Ok(response) => (
                reload_said(&response.outcome),
                self.read(response.inventory, cx),
            ),
            // A turn that began before the view heard of it.
            Err(DaemonError::Busy(_)) => (RELOAD_WAITS.into(), false),
            Err(error) => (format!("Not reloaded: {error}").into(), false),
        };
        // Closed, the list has no one to tell; Settings may.
        self.reload = if self.open {
            Reload::Did(said)
        } else {
            self.unseen = Some(said);
            Reload::Idle
        };
        cx.notify();
        starting
    }

    /// Reads the servers again, and again every [`STARTUP_POLL`] while they
    /// start. It replaces a reload under way, whose answer goes unheard.
    pub(crate) fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        let (daemon, session) = (self.daemon.clone(), self.session.clone());
        self.reload = Reload::Idle;
        self.unseen = None;
        self.load = cx.spawn(async move |this, cx| poll(&daemon, &session, &this, cx).await);
    }

    /// The list opened.
    fn opened(&mut self) {
        self.open = true;
    }

    /// The list closed: what a reload did, and what was typed in its key
    /// fields, go with it.
    fn closed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.open = false;
        if let Reload::Did(_) = self.reload {
            self.reload = Reload::Idle;
        }
        self.clear_key_fields(window, cx);
        cx.notify();
    }

    /// Takes in what was read; says whether servers are still starting, so
    /// a read soon will say more.
    fn read(&mut self, inventory: SessionMcpInventoryAnswer, cx: &mut Context<'_, Self>) -> bool {
        let mut servers = inventory.servers;
        // Each kind in the daemon's order.
        servers.sort_by_key(|server| need(server.server.status).1);
        let count = |of: Need| {
            servers
                .iter()
                .filter(|server| need(server.server.status).1 == of)
                .count()
        };
        self.failed = count(Need::Fix);
        self.connecting = count(Need::Wait);
        self.keys = count(Need::Key);
        self.sign_ins = count(Need::SignIn);
        self.servers = servers;
        self.tool_sources_loading = inventory.tool_sources_loading;
        cx.notify();
        self.connecting > 0 || self.tool_sources_loading
    }

    /// What the mark says: how many servers failed and connect, or that
    /// tools load. `None` when all is well.
    fn summary(&self) -> Option<String> {
        let (failed, connecting) = (self.failed, self.connecting);
        let (keys, sign_ins) = (self.keys, self.sign_ins);
        let parts: Vec<String> = [
            match keys {
                0 => None,
                1 => Some("1 needs a key".to_owned()),
                keys => Some(format!("{keys} need a key")),
            },
            match sign_ins {
                0 => None,
                1 => Some("1 needs a sign-in".to_owned()),
                sign_ins => Some(format!("{sign_ins} need a sign-in")),
            },
            (failed > 0).then(|| format!("{failed} failed")),
            (connecting > 0).then(|| format!("{connecting} connecting")),
            (self.tool_sources_loading && failed + connecting + keys + sign_ins == 0)
                .then(|| "loading tools".to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| format!("MCP servers: {}", parts.join(", ")))
    }
}

/// Reads `session`'s servers into `this`, and again every [`STARTUP_POLL`]
/// while they start. A daemon older than the inventory, or a read that
/// failed, leaves what shows.
async fn poll(
    daemon: &Daemon,
    session: &SessionId,
    this: &WeakEntity<McpStatus>,
    cx: &mut AsyncApp,
) {
    loop {
        let Ok(inventory) = daemon.mcp_servers(session).await else {
            return;
        };
        let Ok(starting) = this.update(cx, |this, cx| this.read(inventory, cx)) else {
            return;
        };
        if !starting {
            return;
        }
        cx.background_executor().timer(STARTUP_POLL).await;
    }
}

/// The list's Reload servers.
enum Reload {
    Idle,
    /// Asked of the daemon, not answered yet.
    Running,
    /// What the last one did, shown while the list stays open and no turn
    /// ends.
    Did(SharedString),
}

/// What a server needs from the user, in the order the list shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    /// It reads a stored secret that holds no value.
    Key,
    /// It signs in with OAuth and has no tokens.
    SignIn,
    /// It failed to start: its config or the server needs fixing.
    Fix,
    /// It is still connecting.
    Wait,
    /// Connected, disabled, or not loaded.
    Nothing,
}

/// How a server's status reads in the list, as a Settings row's does:
/// text, with an icon when it needs the user.
#[derive(Clone, Copy)]
enum Look {
    /// Up: only its tool count says so.
    Up,
    /// Waits for the user: a warning icon, in amber.
    Warn,
    /// Broken: an error icon, in red.
    Bad,
    /// Still starting: a spinner, muted.
    Starting,
    /// Off, or not known: muted.
    Quiet,
}

/// A server's status in words and how it reads, and what it needs.
fn need(status: SessionMcpStatus) -> ((&'static str, Look), Need) {
    match status {
        SessionMcpStatus::Connected => (("Connected", Look::Up), Need::Nothing),
        SessionMcpStatus::Connecting => (("Connecting…", Look::Starting), Need::Wait),
        SessionMcpStatus::Disabled => (("Disabled", Look::Quiet), Need::Nothing),
        SessionMcpStatus::NotLoaded => (("Not loaded", Look::Quiet), Need::Nothing),
        SessionMcpStatus::InvalidConfig => (("Invalid config", Look::Bad), Need::Fix),
        SessionMcpStatus::Failed => (("Failed", Look::Bad), Need::Fix),
        SessionMcpStatus::TimedOut => (("Timed out", Look::Bad), Need::Fix),
        SessionMcpStatus::NeedsSecret => (("Needs a key", Look::Warn), Need::Key),
        SessionMcpStatus::NeedsLogin => (("Needs sign-in", Look::Warn), Need::SignIn),
        // A status a newer daemon sends: its detail says what it means.
        _ => (("Unknown", Look::Quiet), Need::Nothing),
    }
}

/// Status `label` as `look` reads, beside a tool count of `tools`: a
/// connected server shows only its count.
fn status_line(label: &'static str, look: Look, tools: u64, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let count = match tools {
        0 => None,
        1 => Some("1 tool".to_owned()),
        count => Some(format!("{count} tools")),
    };
    let (icon, color, label) = match look {
        Look::Up => (
            None,
            theme.muted_foreground,
            count.is_none().then_some(label),
        ),
        Look::Warn => (Some(Lucide::TriangleAlert), theme.warning, Some(label)),
        Look::Bad => (Some(Lucide::CircleX), theme.danger, Some(label)),
        Look::Starting | Look::Quiet => (None, theme.muted_foreground, Some(label)),
    };
    let spinner = matches!(look, Look::Starting).then(|| Spinner::new().xsmall());
    h_flex()
        .flex_shrink_0()
        .gap(space::SIBLING)
        .children(count.map(|count| div().text_color(theme.muted_foreground).child(count)))
        .children(label.map(|label| {
            h_flex()
                .gap(space::PART)
                .text_color(color)
                .children(spinner)
                .children(icon.map(|icon| Icon::new(icon).xsmall().text_color(color)))
                .child(label)
        }))
}

/// What a reload did, in one line.
fn reload_said(outcome: &SessionMcpReloadOutcome) -> SharedString {
    match outcome {
        SessionMcpReloadOutcome::Reloaded {
            kept,
            started,
            stopped,
        } => {
            let parts: Vec<String> = [("started", started), ("kept", kept), ("stopped", stopped)]
                .into_iter()
                .filter(|(_, servers)| !servers.is_empty())
                .map(|(did, servers)| format!("{did} {}", servers.join(", ")))
                .collect();
            if parts.is_empty() {
                "Reloaded: nothing changed".into()
            } else {
                format!("Reloaded: {}", parts.join("; ")).into()
            }
        }
        SessionMcpReloadOutcome::Refused { reason } => format!("Not reloaded: {reason}").into(),
        _ => "Reloaded".into(),
    }
}

/// Rho marks names and commands with single backticks. Keep unmatched
/// ticks literal, including when another line in the detail has one.
fn reason(text: &str) -> (SharedString, Vec<Range<usize>>) {
    static CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"``+|`[^`\r\n]+`+").expect("valid inline code pattern")
    });
    let mut plain = String::with_capacity(text.len());
    let mut code = Vec::new();
    let mut end = 0;
    for span in CODE.find_iter(text) {
        // Consume repeated ticks as a whole so none opens or closes a span.
        if span.as_str().ends_with("``") {
            continue;
        }
        plain.push_str(&text[end..span.start()]);
        let start = plain.len();
        plain.push_str(span.as_str().trim_matches('`'));
        code.push(start..plain.len());
        end = span.end();
    }
    plain.push_str(&text[end..]);
    (plain.into(), code)
}

/// One server: its name, tool count and status, and for one that failed
/// or needs a key, why: a field for each secret it waits for, or the
/// daemon's error, or from a daemon that sends none, the start of its lines
/// on the server; for one that needs a sign-in, `sign_in`. All the lines
/// show on hover. Labelled "name: status" for UI tests, and the why by what
/// it says.
fn render_server(
    ix: usize,
    server: &SessionMcpServerAnswer,
    keys: Vec<AnyElement>,
    sign_in: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let server = &server.server;
    let ((label, look), need) = need(server.status);
    let (detail, spans) = reason(&server.detail);
    let why = (keys.is_empty() && matches!(need, Need::Fix | Need::Key)).then(|| {
        // The detail is for showing, not parsing: without the error, it
        // says why wherever the daemon put it (rho puts it second).
        let (why, code) = server
            .error
            .as_deref()
            .map_or_else(|| (detail.clone(), spans), reason);
        // Kit has no mixed-font label. Highlights split the inherited style
        // into runs so the font overrides apply only to the code.
        let label = StyledText::new(why.clone())
            .with_highlights(
                code.iter()
                    .cloned()
                    .map(|span| (span, gpui_kit::HighlightStyle::default())),
            )
            .with_font_family_overrides(
                code.into_iter()
                    .map(|span| (span, theme.mono_font_family.clone())),
            );
        div()
            .id(SharedString::from(format!("mcp-server-{ix}-why")))
            .test_support()
            .aria_label(why)
            .text_color(theme.muted_foreground)
            .line_clamp(2)
            .child(label)
    });
    v_flex()
        .id(SharedString::from(format!("mcp-server-{ix}")))
        .test_support()
        .aria_label(format!("{}: {label}", server.identity))
        .tooltip(move |window, cx| {
            Tooltip::new(detail.clone())
                .max_w(LIST_WIDTH)
                .build(window, cx)
        })
        .gap(space::PART)
        .child(
            h_flex()
                .gap(space::SIBLING)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .child(server.identity.clone()),
                )
                .child(status_line(label, look, server.tool_count, cx)),
        )
        .children(why)
        .children(keys)
        .children(sign_in.map(|button| h_flex().justify_end().child(button)))
        .into_any_element()
}

/// Sign in for `identity`, when `status` signs servers in and it needs
/// one; once signed in, the servers are read again, as rho started it
/// again in the session.
fn sign_in_button(
    this: &WeakEntity<McpStatus>,
    status: &McpStatus,
    identity: &str,
) -> Option<AnyElement> {
    let (auths, machine) = status.signs_in.clone()?;
    let (this, identity) = (this.clone(), identity.to_owned());
    let button = Button::new(SharedString::from(format!("mcp-sign-in-{identity}")))
        .outline()
        .with_size(TOOL)
        .icon(Lucide::LogIn)
        .label("Sign in…")
        .accessibility_label(format!("Sign in to {identity}"))
        .on_click(move |_, window, cx| {
            let this = this.clone();
            let after = move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, McpStatus::refresh);
            };
            mcp_sign_in::open(&auths, &machine, &identity, after, window, cx);
        });
    Some(button.into_any_element())
}

/// The list the mark opens: Reload servers, what it last did, and each
/// server, with the key fields of those that wait for secrets.
fn render_list(this: &WeakEntity<McpStatus>, cx: &App) -> AnyElement {
    let Some(status) = this.upgrade() else {
        return gpui_kit::Empty.into_any_element();
    };
    let status = status.read(cx);
    let muted = cx.theme().muted_foreground;
    let reloading = matches!(status.reload, Reload::Running);
    let reload = {
        let this = this.clone();
        Button::new("mcp-reload")
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::RotateCw)
            .label("Reload servers")
            .loading(reloading)
            .disabled(reloading || status.turn_running || status.reload_refused.is_some())
            .map(|button| match &status.reload_refused {
                Some(why) => button.tooltip(why.clone()),
                None if status.turn_running => button.tooltip(RELOAD_WAITS),
                None => button,
            })
            .on_click(move |_, _, cx| {
                let _ = this.update(cx, McpStatus::reload_servers);
            })
    };
    let reloaded = match &status.reload {
        Reload::Did(said) => Some(said.clone()),
        Reload::Idle | Reload::Running => None,
    };
    let list = v_flex()
        .max_h(rems(24.))
        .overflow_y_scrollbar()
        .gap(space::SIBLING)
        .text_xs()
        .child(
            h_flex()
                .justify_between()
                .child(div().font_semibold().text_color(muted).child("MCP servers"))
                .child(reload),
        )
        .children(reloaded.map(|said| {
            div()
                .id("mcp-reloaded")
                .test_support()
                .aria_label(said.clone())
                .text_color(muted)
                .child(said)
        }))
        .children(status.servers.iter().enumerate().map(|(ix, server)| {
            let identity = &server.server.identity;
            let keys = keys::render_key_fields(this, status, identity, cx);
            let sign_in = (need(server.server.status).1 == Need::SignIn)
                .then(|| sign_in_button(this, status, identity))
                .flatten();
            render_server(ix, server, keys, sign_in, cx)
        }))
        // Tool sources other than MCP servers load too.
        .children(
            status
                .tool_sources_loading
                .then(|| div().text_color(muted).child("Loading tool sources…")),
        );
    // The scrollbar wraps the list, so the id UI tests find sits outside it.
    div()
        .id("mcp-status-servers")
        .test_support()
        .track_focus(&status.focus)
        .w(LIST_WIDTH)
        .child(list)
        .into_any_element()
}

impl Render for McpStatus {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        // Before anything hides: a field no server waits for any more goes,
        // and what was typed in it with it.
        self.sync_key_fields(window, cx);
        // What a reload did keeps the list open until it closes, though
        // the reload set every server right.
        let summary = self
            .summary()
            .or_else(|| matches!(self.reload, Reload::Did(_)).then(|| "MCP servers".to_owned()));
        let Some(summary) = summary else {
            // Hidden, so the footer keeps no gap for it. The list goes with
            // the mark, without a word of its closing.
            self.open = false;
            return div().hidden().into_any_element();
        };
        let color = if self.failed > 0 {
            cx.theme().danger
        } else if self.keys + self.sign_ins > 0 {
            cx.theme().warning
        } else {
            cx.theme().muted_foreground
        };
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let changed = this.clone();
        Popover::new("mcp-status")
            .anchor(Anchor::BottomRight)
            .on_open_change(move |&open, window, cx| {
                let _ = changed.update(cx, |this, cx| {
                    if open {
                        this.opened();
                    } else {
                        this.closed(window, cx);
                    }
                });
            })
            .trigger(
                Button::new("mcp-status-button")
                    .custom(ghost_on_secondary(cx))
                    .xsmall()
                    .icon(Icon::new(Lucide::Plug).text_color(color))
                    .accessibility_label(summary.clone())
                    .tooltip(summary),
            )
            .content(move |_, _, cx| render_list(&this, cx))
            .into_any_element()
    }
}

#[test]
fn mcp_reason_marks_only_paired_code_on_the_same_line() {
    let (plain, code) = reason("clé `署名`; ``name``; empty ``; run `rho mcp` or `\n`url");
    assert_eq!(
        plain.as_ref(),
        "clé 署名; ``name``; empty ``; run rho mcp or `\n`url"
    );
    let marked: Vec<_> = code.into_iter().map(|span| &plain[span]).collect();
    assert_eq!(marked, ["署名", "rho mcp"]);
}
