//! The inspector's MCP parts: a machine's MCP server section and a
//! selected client's token and the machines it reaches.

use std::path::PathBuf;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, WeakEntity,
};
use rho_ui_core::{
    Folders, Grant, GrantAccess, GrantWorkspaces, McpServeDelivery, McpServeDeliveryResult,
    McpServeToken, McpServeTransport, McpServeWebhook, PermissionMode,
};

use super::super::graph::{chip_words, clock, item_label, Item};
use super::super::link_inspector::element_key;
use super::super::links::{machine_ids, Mesh};
use super::super::rows::{section, Row};
use super::super::{list, Inspected, SettingsView};
use super::{ago, client_name, client_of, reach, seen, status_dot, tag_line, McpFields};
use crate::{design::space, machines::MachineId, status_mark::StatusMark, time};

/// A token's access as a tag: Write stands out, as it drives sessions.
fn access_tag(access: GrantAccess, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match access {
        GrantAccess::Write => tag_line(Lucide::Pencil, "Write", theme.warning),
        GrantAccess::Read => tag_line(Lucide::Eye, "Read", theme.muted_foreground),
    }
    .into_any_element()
}

/// What `access` lets a client do, as rho's `docs/mcp-server.md` says:
/// rho-protocol names the access, not the tools it opens.
fn access_words(access: GrantAccess) -> &'static str {
    match access {
        GrantAccess::Write => {
            "List, read and follow sessions; start, prompt, steer and cancel them"
        }
        GrantAccess::Read => "List, read and follow sessions",
    }
}

/// Whether `workspaces` reach every folder: `/` does, as rho's
/// `docs/mcp-server.md` says of `--workspace /`; rho-protocol has no word
/// for it.
fn everywhere(workspaces: &[PathBuf]) -> bool {
    workspaces.iter().any(|path| path.parent().is_none())
}

/// A token's folders on its own machine, `machine`, as tags.
fn workspace_tags(
    mcp: &McpFields,
    machine: &MachineId,
    workspaces: &[PathBuf],
    cx: &App,
) -> Vec<AnyElement> {
    let muted = cx.theme().muted_foreground;
    if everywhere(workspaces) {
        return vec![tag_line(Lucide::Folder, "Every folder", muted).into_any_element()];
    }
    let mono = cx.theme().mono_font_family.clone();
    workspaces
        .iter()
        .map(|path| {
            tag_line(Lucide::Folder, mcp.path(machine, path, cx), muted)
                .font_family(mono.clone())
                .into_any_element()
        })
        .collect()
}

/// A small heading inside a section, with a rule after it.
fn subheading(text: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .gap_2()
        .pt_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(text)
        .child(div().flex_1().h_px().bg(theme.border))
        .into_any_element()
}

/// One entry of a list in a section, named `spoken` to assistive
/// technology: an icon, a name over its details, and what goes at its
/// end.
struct Entry {
    id: String,
    spoken: String,
    icon: Lucide,
    name: AnyElement,
    details: Vec<AnyElement>,
    end: Option<AnyElement>,
}

impl Entry {
    fn render(self, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .id(SharedString::from(self.id))
            .test_support()
            .aria_label(SharedString::from(self.spoken))
            .w_full()
            .items_start()
            .gap_3()
            .child(
                div()
                    .pt(rems(0.125))
                    .child(Icon::new(self.icon).text_color(muted)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::PART)
                    .child(self.name)
                    .children(self.details),
            )
            .children(
                self.end
                    .map(|end| div().flex_shrink_0().text_sm().text_color(muted).child(end)),
            )
            .into_any_element()
    }
}

/// A line of small muted words.
fn note(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(words.into())
        .into_any_element()
}

/// Words after an `icon`, as a section's closing line.
fn aside(icon: Lucide, words: String, cx: &App) -> AnyElement {
    h_flex()
        .gap_2()
        .items_start()
        .child(
            Icon::new(icon)
                .small()
                .text_color(cx.theme().muted_foreground),
        )
        .child(note(words, cx))
        .into_any_element()
}

/// A line of tags.
fn tags(tags: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap_x_3()
        .gap_y_1()
        .children(tags)
        .into_any_element()
}

/// The words at a webhook's end, and whether they say it failed: when
/// its last delivery went, or failed and why. A result a newer Rho names
/// says only when it was tried.
fn delivered(delivery: Option<&McpServeDelivery>, now: i64) -> (String, bool) {
    let Some(delivery) = delivery else {
        return ("Never delivered".to_owned(), false);
    };
    match &delivery.result {
        McpServeDeliveryResult::Failed { error, .. } => (
            format!("{}: {error}", ago("Failed", delivery.at, now)),
            true,
        ),
        McpServeDeliveryResult::Delivered { .. } => (ago("Delivered", delivery.at, now), false),
        _ => (ago("Last tried", delivery.at, now), false),
    }
}

impl SettingsView {
    /// The inspector's MCP server section for `machine`, once its daemon
    /// says anything of one: each server running and its address, the
    /// tokens, the webhooks, and the machines its clients may also reach
    /// through this one's links.
    pub(in super::super) fn mcp_section(
        &self,
        machine: &MachineId,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity().downgrade();
        let mcp = &self.machines.mcp;
        let serve = mcp
            .read(machine)
            .filter(|serve| !serve.servers.is_empty() || !serve.tokens.is_empty())?;
        let theme = cx.theme();
        let now = time::now_unix();
        let mut rows: Vec<AnyElement> = Vec::new();
        if serve.servers.is_empty() {
            rows.push(Row::new("Server", note("Off", cx)).into_any_element());
        }
        for (index, server) in serve.servers.iter().enumerate() {
            let command = match server.transport {
                McpServeTransport::Http { .. } => "rho mcp serve --http",
                _ => "rho mcp serve",
            };
            let on = h_flex()
                .id(SharedString::from(format!("mcp-server-{machine}={index}")))
                .test_support()
                .aria_label("On")
                .items_center()
                .gap_1p5()
                .text_sm()
                .text_color(theme.success)
                .child(div().size_2().rounded_full().bg(theme.success))
                .child("On");
            let since = format!("{command} · since {}", clock(server.started_at));
            rows.push(
                Row::new("Server", on)
                    .description(Some(since))
                    .into_any_element(),
            );
            if let McpServeTransport::Http { url, .. } = &server.transport {
                rows.push(address_row(machine, index, url, cx));
            }
        }
        if !serve.tokens.is_empty() {
            rows.push(subheading("Tokens", cx));
            rows.extend(
                (serve.tokens.iter()).map(|token| token_row(mcp, machine, token, &view, cx)),
            );
        }
        if !serve.webhooks.is_empty() {
            rows.push(subheading("Webhooks", cx));
            rows.extend((serve.webhooks.iter()).map(|hook| webhook_row(machine, hook, now, cx)));
        }
        let mesh = self.mesh(cx);
        let linked: Vec<SharedString> = mesh
            .links_of(&Item::Machine(machine.clone()))
            .map(|(link, far)| item_label(&link.ends[far], &mesh, cx))
            .collect();
        if !linked.is_empty() {
            let words = format!(
                "Clients with a token here also reach {} through this machine's links, where the token names them. There, the link's grant applies too.",
                and_list(&linked)
            );
            rows.push(
                div()
                    .pt_2()
                    .child(aside(Lucide::Network, words, cx))
                    .into_any_element(),
            );
        }
        Some(
            section(
                SharedString::from(format!("machine-mcp-{machine}")),
                Some("MCP server".into()),
                rows,
            )
            .into_any_element(),
        )
    }

    /// What the inspector shows of the client of `machine`'s token `name`:
    /// who it is, its token, and the machines it reaches. Nothing once the
    /// token is gone.
    pub(in super::super) fn client_inspector(
        &self,
        machine: &MachineId,
        name: &str,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let mcp = &self.machines.mcp;
        let Some(token) = mcp.token(machine, name) else {
            return Vec::new();
        };
        let key = format!("{machine}={name}");
        let client = client_name(token);
        let server = list::label(machine, cx);
        let head = client_head(&key, token, &server, cx);
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let mut rows = vec![
            Row::new(
                "Token",
                div()
                    .text_sm()
                    .font_family(mono.clone())
                    .child(name.to_owned()),
            )
            .into_any_element(),
            Row::new("Access", access_tag(token.access, cx))
                .description(Some(access_words(token.access)))
                .into_any_element(),
            Row::new(
                "Folders",
                tags(workspace_tags(mcp, machine, &token.workspaces, cx)),
            )
            .description(Some(format!("On {server}")))
            .into_any_element(),
        ];
        let hooks = mcp.read(machine).into_iter().flat_map(|serve| {
            (serve.webhooks.iter()).filter(|hook| hook.tokens.iter().any(|bound| bound == name))
        });
        for hook in hooks {
            let value = h_flex()
                .gap_2()
                .text_sm()
                .child(div().font_family(mono.clone()).child(hook.name.clone()))
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(hook.host.clone()),
                );
            rows.push(Row::new("Webhook", value).into_any_element());
        }
        let token_section = section(
            SharedString::from(format!("mcp-client-token-{key}")),
            Some("Token".into()),
            rows,
        );
        let reach = section(
            SharedString::from(format!("mcp-client-reach-{key}")),
            Some("Machines it reaches".into()),
            self.reach_rows(machine, token, &client, cx),
        );
        vec![
            head,
            token_section.into_any_element(),
            reach.into_any_element(),
        ]
    }

    /// The machines `machine`'s `token` reaches: `machine`, in the token's
    /// folders there, then each machine the token names, through the link
    /// it reaches it over and held to that link's grant; then why each
    /// other machine in the graph is out of its reach.
    fn reach_rows(
        &self,
        machine: &MachineId,
        token: &McpServeToken,
        client: &str,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let mcp = &self.machines.mcp;
        let mesh = self.mesh(cx);
        let view = cx.entity().downgrade();
        let server_item = Item::Machine(machine.clone());
        let server = list::label(machine, cx);
        let key = format!("{machine}={}", token.name);
        let here = if everywhere(&token.workspaces) {
            "in every folder".to_owned()
        } else {
            let paths: Vec<SharedString> = (token.workspaces.iter())
                .map(|path| mcp.path(machine, path, cx).into())
                .collect();
            format!("in {}", and_list(&paths))
        };
        let mut rows = vec![Entry {
            id: format!("mcp-reach-{key}={machine}"),
            spoken: format!("{server}, directly, {here}"),
            icon: Lucide::Laptop,
            name: name_line(server.clone(), &server_item, cx),
            details: vec![note(format!("Directly · {here}"), cx)],
            end: None,
        }
        .render(cx)];
        let mut reached = vec![server_item.clone()];
        let mut unlinked = Vec::new();
        for (target, link) in reach(token, &server_item, &mesh) {
            let Some((link, far)) = link else {
                unlinked.push(target.machine.clone());
                continue;
            };
            let far_item = link.ends[far].clone();
            reached.push(far_item.clone());
            let label = item_label(&far_item, &mesh, cx);
            let folders = match &target.workspaces {
                GrantWorkspaces::Any => "in any folder".to_owned(),
                GrantWorkspaces::Only(paths) => {
                    let shown: Vec<SharedString> = paths
                        .iter()
                        .map(|path| match &far_item {
                            Item::Machine(far) => mcp.path(far, path, cx).into(),
                            _ => path.display().to_string().into(),
                        })
                        .collect();
                    format!("in {}", and_list(&shown))
                }
            };
            let through = format!(
                "Through {server} · {} · {folders}",
                chip_words(link, &mesh, cx)
            );
            let grant = (link.kept(far).grant())
                .map(|grant| format!("As {server}'s agents may there: {}", grant_sentence(&grant)));
            let ends = link.ends.clone();
            let view = view.clone();
            let show = Button::new(SharedString::from(format!(
                "mcp-reach-link-{key}={}",
                element_key(&far_item)
            )))
            .outline()
            .small()
            .icon(Lucide::Link)
            .label("Link")
            .accessibility_label(format!("Show the link between {server} and {label}"))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.inspect(Some(Inspected::Link(ends.clone())), cx);
                });
            });
            rows.push(
                Entry {
                    id: format!("mcp-reach-{key}={}", element_key(&far_item)),
                    spoken: format!("{label}, {through}"),
                    icon: Lucide::Server,
                    name: name_line(label, &far_item, cx),
                    details: std::iter::once(note(through, cx))
                        .chain(grant.map(|grant| note(grant, cx)))
                        .collect(),
                    end: Some(show.into_any_element()),
                }
                .render(cx),
            );
        }
        // The name a token gives a machine is the one its Rho goes by.
        let links = &self.machines.links;
        let rho_name = |item: &Item| match item {
            Item::Machine(id) => links.daemon_name(id, cx),
            Item::Peer(daemon) => (mesh.peers.iter())
                .find(|(id, _)| id == daemon)
                .map(|(_, name)| name.clone()),
            Item::Devices(_) | Item::Client(..) | Item::MoreClients(_) => None,
        };
        rows.extend(out_of_reach(
            &server_item,
            &reached,
            &unlinked,
            &mesh,
            client,
            rho_name,
            cx,
        ));
        rows
    }
}

/// Why each machine in the graph that the client `client` of `server`
/// doesn't reach, all but `reached`, is out of its reach: its token
/// doesn't name it, or `server` isn't linked with it; then each name its
/// token gives that no link of `server`'s keeps, `unlinked`, where no
/// machine in the graph goes by it in Rho, as `rho_name` says.
fn out_of_reach(
    server: &Item,
    reached: &[Item],
    unlinked: &[String],
    mesh: &Mesh,
    client: &str,
    rho_name: impl Fn(&Item) -> Option<String>,
    cx: &App,
) -> Vec<AnyElement> {
    let server_label = item_label(server, mesh, cx);
    let out: Vec<(Item, SharedString)> = machine_ids(cx)
        .into_iter()
        .map(Item::Machine)
        .filter(|item| !mesh.is_duplicate(item))
        .chain(mesh.peers.iter().map(|(id, _)| Item::Peer(id.clone())))
        .filter(|other| !reached.contains(other))
        .map(|other| {
            let label = item_label(&other, mesh, cx);
            (other, label)
        })
        .collect();
    let unseen = (unlinked.iter())
        .filter(|name| {
            !out.iter()
                .any(|(item, _)| rho_name(item).as_ref() == Some(*name))
        })
        .map(|name| {
            format!("{name} isn't linked with {server_label} now, so {client} can't reach it.")
        });
    (out.iter())
        .map(|(other, label)| {
            if mesh.between(server, other).is_some() {
                format!("{client}'s token doesn't name {label}, so it can't reach it.")
            } else {
                format!("{label} isn't linked with {server_label}, so {client} can't reach it.")
            }
        })
        .chain(unseen)
        .map(|words| aside(Lucide::Info, words, cx))
        .collect()
}

/// The head of a client in the inspector: its square, its name, and what
/// it is: on which machine, which version, with which token, seen when.
fn client_head(key: &str, token: &McpServeToken, server: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let now = time::now_unix();
    let version = client_of(token)
        .map(|client| client.version.clone())
        .filter(|version| !version.is_empty());
    let about = [
        Some(format!("MCP client on {server}")),
        version.map(|version| format!("version {version}")),
        Some(format!("token {}", token.name)),
        Some(seen(token, now).to_lowercase()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let who = h_flex()
        .w_full()
        .pr_8()
        .gap_3()
        .child(
            div()
                .flex_none()
                .size(rems(2.5))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .child(StatusMark::new(
                    Icon::new(Lucide::Bot),
                    status_dot(token, now, cx),
                )),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap(space::PART)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(client_name(token)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("mcp-client-about-{key}")))
                        .test_support()
                        .aria_label(SharedString::from(about.clone()))
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(about),
                ),
        );
    section(
        SharedString::from(format!("mcp-client-head-{key}")),
        None,
        [who.into_any_element()],
    )
    .into_any_element()
}

/// The address `url` of `machine`'s server `index`, with a copy button.
fn address_row(machine: &MachineId, index: usize, url: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let address = h_flex()
        .w(rems(18.75))
        .gap_1()
        .px_2()
        .py_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .id(SharedString::from(format!("mcp-address-{machine}={index}")))
                .test_support()
                .aria_label(SharedString::from(url.to_owned()))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .child(url.to_owned()),
        )
        .child(
            Clipboard::new(SharedString::from(format!(
                "mcp-copy-address-{machine}={index}"
            )))
            .value(SharedString::from(url.to_owned()))
            .tooltip("Copy")
            .accessibility_label(list::control_name("Copy MCP address", machine, cx)),
        );
    Row::new("Address", address).into_any_element()
}

/// A token's row: its name and its client, its access, its folders on
/// `machine` and the machines it reaches, and when it was last used.
fn token_row(
    mcp: &McpFields,
    machine: &MachineId,
    token: &McpServeToken,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let now = time::now_unix();
    let muted = cx.theme().muted_foreground;
    let client = client_of(token).map(|client| client.name.clone());
    let name = h_flex()
        .min_w_0()
        .gap_1()
        .text_sm()
        .child(div().flex_shrink_0().child(token.name.clone()))
        .children(client.clone().map(|client| {
            div()
                .min_w_0()
                .truncate()
                .text_color(muted)
                .child(format!("· {client}"))
        }));
    let mut chips = vec![access_tag(token.access, cx)];
    chips.extend(workspace_tags(mcp, machine, &token.workspaces, cx));
    chips.extend(
        token
            .machines
            .iter()
            .map(|reach| tag_line(Lucide::Server, reach.machine.clone(), muted).into_any_element()),
    );
    let used = token
        .last_use
        .as_ref()
        .map_or_else(|| "Never used".to_owned(), |used| ago("Used", used.at, now));
    // A used token's client opens from here too, as from its satellite,
    // which may be folded into its machine's count.
    let show = client.clone().map(|client| {
        let (view, inspected) = (
            view.clone(),
            Inspected::Client(machine.clone(), token.name.clone()),
        );
        Button::new(SharedString::from(format!(
            "mcp-token-client-{machine}={}",
            token.name
        )))
        .ghost()
        .xsmall()
        .icon(Lucide::Bot)
        .accessibility_label(format!("Show {client}"))
        .tooltip(format!("Show {client}"))
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |this, cx| this.inspect(Some(inspected.clone()), cx));
        })
    });
    let end = h_flex()
        .gap_2()
        .child(used.clone())
        .children(show)
        .into_any_element();
    let spoken = [Some(token.name.clone()), client, Some(used)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    Entry {
        id: format!("mcp-token-{machine}={}", token.name),
        spoken,
        icon: Lucide::KeyRound,
        name: name.into_any_element(),
        details: vec![tags(chips)],
        end: Some(end),
    }
    .render(cx)
}

/// A webhook's row: its name and host, what fires it and the tokens that
/// may use it, and its last delivery. Its URL may hold a secret, so only
/// its host is ever known.
fn webhook_row(machine: &MachineId, hook: &McpServeWebhook, now: i64, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let name = h_flex()
        .min_w_0()
        .gap_2()
        .text_sm()
        .child(div().flex_shrink_0().child(hook.name.clone()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(theme.muted_foreground)
                .font_family(theme.mono_font_family.clone())
                .child(hook.host.clone()),
        );
    let bound = match hook.tokens.as_slice() {
        [] => "no token".to_owned(),
        [one] => format!("token {one}"),
        many => format!("tokens {}", many.join(", ")),
    };
    // What rho's MCP server posts, whatever the webhook (rho's
    // `docs/mcp-server.md`): rho-protocol doesn't name a webhook's events.
    let fires = format!("When a session waits for a person, and when it settles · {bound}");
    let (last, failed) = delivered(hook.last_delivery.as_ref(), now);
    let end = div()
        .when(failed, |end| end.text_color(theme.danger))
        .child(last.clone())
        .into_any_element();
    Entry {
        id: format!("mcp-webhook-{machine}={}", hook.name),
        spoken: format!("{}, {}, {last}", hook.name, hook.host),
        icon: Lucide::Webhook,
        name: name.into_any_element(),
        details: vec![note(fires, cx)],
        end: Some(end),
    }
    .render(cx)
}

/// `item`'s name, `label`, marked where it is this machine.
fn name_line(label: SharedString, item: &Item, cx: &App) -> AnyElement {
    let this = matches!(item, Item::Machine(id) if id.is_local());
    h_flex()
        .min_w_0()
        .gap_2()
        .text_sm()
        .child(div().min_w_0().truncate().child(label))
        .children(this.then(|| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("This machine")
        }))
        .into_any_element()
}

/// What a link's grant lets the other end's agents do there, in a
/// sentence: "start and talk to sessions, up to Bypass, in any folder".
fn grant_sentence(grant: &Grant) -> String {
    let may = if grant.sessions {
        "start and talk to sessions"
    } else {
        "only see sessions"
    };
    let up_to = grant
        .up_to
        .map_or("a mode this Rho doesn't know", PermissionMode::label);
    let folders = match &grant.folders {
        Folders::Any => "in any folder".to_owned(),
        Folders::Only(folders) if folders.is_empty() => "in no folder".to_owned(),
        Folders::Only(folders) => {
            let shown: Vec<SharedString> = (folders.iter())
                .map(|folder| folder.display().to_string().into())
                .collect();
            format!("in {}", and_list(&shown))
        }
    };
    format!("{may}, up to {up_to}, {folders}")
}

/// `items` as a person lists them: "a", "a and b", "a, b and c".
fn and_list(items: &[SharedString]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(SharedString::as_ref).collect();
            format!("{} and {last}", rest.join(", "))
        }
    }
}
