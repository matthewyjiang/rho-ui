//! The MCP servers group of MCP & hooks: a row per server, saying how a
//! session reaches it and how it stands, with a switch that turns a
//! server of `config.toml` on or off and a menu that tests it ([`tested`])
//! and removes it (asked first). A plugin's server is the plugin's to turn off, so its row has
//! neither.
//!
//! How a server stands comes from the session on screen, when it runs on
//! the machine shown, as its MCP mark read it: connected with its tools, a
//! key it waits for, or why it failed. Otherwise it comes from the last
//! session on that machine to start the server as configured now, as its
//! daemon lists it ([`standing`]); failing both, the row says what
//! `config.toml` says. The group's footer says which, and how old. Once a change lands, a notice heads the group with
//! what it means for sessions, and offers to reload the session on screen,
//! which keeps the servers it started with until then.
//!
//! With a rho that reads servers' entries (`rho/mcp/config/get`), Add
//! server… and Paste config… add one, and a row's Edit… changes it
//! ([`edit`], [`paste`]), with a Test connection of its own; a server
//! waiting for a key offers Add key, which opens Edit… on it, and one
//! waiting for a sign-in offers Sign in ([`crate::mcp_sign_in`]).

mod actions;
mod edit;
mod notice;
mod paste;
mod row;
mod standing;
mod tested;

use crate::settings_view::Section;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{setting::SettingItem, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Entity, FontWeight, InteractiveElement as _, ParentElement as _, Styled as _};
use rho_ui_core::{
    ConfiguredMcpServer, McpConfigGetResponse, McpListResponse, McpServerDraft, McpServerSource,
    McpTransport,
};

use super::{redacted_url, unlisted, Shown};
use crate::{
    auths::Auths,
    configured::{Answer, Configured, Lack},
    design::space,
    mcp_status::McpStatus,
    workspaces::tilde,
};
use row::server_item;
use standing::{standing, Found};

/// What the group is drawn from.
pub(super) struct McpPage<'a> {
    pub(super) shown: &'a Shown<'a>,
    pub(super) configured: &'a Entity<Configured>,
    /// What signs a server in.
    pub(super) auths: &'a Entity<Auths>,
    /// The MCP mark of the session on screen, when it runs on the machine
    /// shown.
    pub(super) session: Option<&'a Entity<McpStatus>>,
    /// Whether a change to one of its servers is on its way, which holds
    /// back the next ([`Configured::mcp_busy`]).
    pub(super) held: bool,
    /// The entries of its `config.toml`'s servers, which adding and
    /// editing need.
    pub(super) entries: &'a Answer<McpConfigGetResponse>,
}

/// The group: the notice of the latest change, if open, then the servers.
pub(super) fn mcp_group(listed: &Answer<McpListResponse>, page: &McpPage<'_>, cx: &App) -> Section {
    let group = Section::named("MCP servers").about("MCP");
    if let Some(item) = unlisted(listed, "MCP servers", page.shown) {
        return group.item(item);
    }
    let Answer::Listed(list) = listed else {
        return group;
    };
    let config = tilde(&list.config_path, page.shown.home);
    let state = page.configured.read(cx);
    let group = group.items(notice::item(state, page, cx));
    let entries = match page.entries {
        Answer::Listed(entries) => Some(entries),
        Answer::TooOld | Answer::Failed(_) => None,
    };
    // Its servers list: say why they can't change.
    let group = group.items(unlisted(page.entries, "servers to change", page.shown));
    let target = entries.map(|entries| edit::Where {
        machine: page.shown.machine.clone(),
        place: page.shown.place(),
        taken: entries
            .servers
            .iter()
            .map(|it| it.identity.clone())
            .collect(),
        configured: page.configured.clone(),
        auths: page.auths.clone(),
        session: page.session.cloned(),
    });
    if list.servers.is_empty() {
        return group.item(empty(&page.shown.place(), target));
    }
    let group = group.when_some(target.clone(), |group, target| {
        group.action(actions::KEYWORDS, move |window, cx| {
            actions::on_title(&target, window, cx)
        })
    });
    let live = page.session.map(|session| session.read(cx).servers());
    let mut items = Vec::new();
    for server in &list.servers {
        let found = Found::of(server, live);
        let change = state.mcp_change_state(page.shown.machine, &server.identity);
        let lacking = state.mcp_lacking(page.shown.machine, &server.identity);
        let standing = standing(server, found, change.as_ref(), &lacking);
        let edit = target.as_ref().and_then(|target| {
            let entry = entries?
                .servers
                .iter()
                .find(|entry| entry.identity == server.identity)?;
            Some(row::Edit {
                target: target.clone(),
                draft: McpServerDraft::from_entry(entry),
                missing: found
                    .map_or_default(Found::missing)
                    .into_iter()
                    .map(|name| (name, Lack::Gone))
                    .chain(lacking)
                    .collect(),
            })
        });
        items.push(server_item(
            server,
            standing,
            change.as_ref(),
            &config,
            page,
            edit,
        ));
    }
    group.items(items)
}

/// What the group says with no server, with Add server… and Paste
/// config… when `target` takes them.
fn empty(machine: &str, target: Option<edit::Where>) -> SettingItem {
    let title = format!("No MCP servers on {machine}");
    let keywords = target.as_ref().map(|_| actions::KEYWORDS);
    SettingItem::render(move |options, _, cx| {
        v_flex()
            .id("mcp-none")
            .test_support()
            .w_full()
            .items_center()
            .gap(space::SIBLING)
            .py_6()
            .child(
                Icon::new(Lucide::Plug)
                    .large()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                gpui_kit::div()
                    .text_center()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone()),
            )
            .children(
                target
                    .as_ref()
                    .map(|target| actions::buttons(target, options.size())),
            )
    })
    .keywords(keywords.into_iter().flatten().copied())
}

/// How a session reaches `server`, as one line: where it comes from when
/// that isn't `config.toml`, its transport, and its command or URL. A
/// command line shows as written, as no rule tells a secret argument from
/// another; a URL hides its credentials and query values.
fn reach(server: &ConfiguredMcpServer) -> Option<String> {
    let from = match &server.source {
        McpServerSource::Config => None,
        McpServerSource::Plugin { plugin } => Some(format!("From plugin {plugin}")),
        _ => Some("From another source".to_owned()),
    };
    let Some(transport) = &server.transport else {
        return from;
    };
    let how = match transport {
        McpTransport::Stdio { command, args } => {
            let line: Vec<&str> = std::iter::once(command.as_str())
                .chain(args.iter().map(String::as_str))
                .collect();
            format!("stdio · {}", line.join(" "))
        }
        McpTransport::StreamableHttp { url } => format!("HTTP · {}", redacted_url(url)),
        _ => "Another transport".to_owned(),
    };
    Some(match from {
        Some(from) => format!("{from} · {how}"),
        None => how,
    })
}
