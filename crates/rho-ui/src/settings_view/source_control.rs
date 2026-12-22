//! The Source control page: the forges the chosen machine's rho reads and
//! acts on pull requests through, such as GitHub through `gh`, each with
//! the host it serves, whether its program works, and the accounts it
//! lists. Opening the page lists them if nothing has since the machine
//! connected; Refresh lists them again. Signing in asks questions in a
//! terminal, so the page offers the command to copy rather than running
//! it, and a forge is added or changed in `[forges]` of the machine's
//! `config.toml`.
//!
//! Every machine has its own forges and sign-ins: the page shows those of
//! the machine picked for all of Settings.

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    setting::{SettingField, SettingItem},
    Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
};
use rho_ui_core::{
    ForgeKind, ForgeSource, ForgeState, GhAccount, GhAuth, GhTokenSource, HostPath, ListedForge,
};

use super::{
    described, machine_picker, outdated_item, status_field, unreachable_item, value, Mark,
    SettingsView, Tone,
};
use crate::{
    design::space,
    forge::{login_command, Forges, Listing},
    machines::{MachineId, Machines},
    pull_requests, site_icon,
};

/// The page's own state.
pub(super) struct SourceControlFields {
    forges: Entity<Forges>,
    _subscriptions: [Subscription; 2],
}

impl SourceControlFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        forges: Entity<Forges>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&forges, |_, _, cx| cx.notify()),
            // A machine connecting: list its forges, if it is the one shown.
            cx.observe(machines, |this, _, cx| {
                let machine = this.machine(cx);
                this.source_control.read(&machine, cx);
                cx.notify();
            }),
        ];
        Self {
            forges,
            _subscriptions: subscriptions,
        }
    }

    /// Lists `machine`'s forges, unless they were since it connected.
    pub(super) fn read(&self, machine: &MachineId, cx: &mut App) {
        self.forges
            .update(cx, |forges, cx| forges.ensure_listed(machine, cx));
    }
}

impl SettingsView {
    /// The page for the shown machine: the picker and Refresh, then a
    /// section per forge, or what keeps them from showing.
    pub(super) fn source_control_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = self.machine(cx);
        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let page = Destination::new("Source control", Lucide::GitBranch);
        let scope = machine_picker(machines, &machine, view);
        if let Some(status) = unreachable_item(machines, &machine) {
            return page.tools(scope).group(Section::new().item(status));
        }
        let forges = self.source_control.forges.read(cx);
        if forges.too_old(&machine, cx) {
            let on = pull_requests::on(&machine);
            let text = format!("Update Rho on {on} to see its forges here.");
            let item = outdated_item("source-control-too-old", text, &machine);
            return page.tools(scope).group(Section::new().item(item));
        }
        let status = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        let refresh = refresh_button(&self.source_control.forges, &machine);
        let page = page.tools(move |window, cx| scope(window, cx).child(refresh(cx)));
        match forges.listing(&machine) {
            Some(Listing::Listed(forges)) => page.groups(forges.iter().map(forge_section)),
            Some(Listing::Failed(why)) => page.group(status(format!("Couldn't check: {why}"))),
            Some(Listing::Older { .. }) | None => page.group(status("Checking…".to_owned())),
        }
    }
}

/// Lists `machine`'s forges again; it spins while a list runs.
fn refresh_button(
    forges: &Entity<Forges>,
    machine: &MachineId,
) -> impl Fn(&App) -> Button + 'static {
    let (forges, machine) = (forges.clone(), machine.clone());
    move |cx| {
        let listing = forges.read(cx).is_listing(&machine);
        let (forges, machine) = (forges.clone(), machine.clone());
        // Small, as Kit's own Reset in the page's header is.
        Button::new("source-control-refresh")
            .ghost()
            .small()
            .icon(IconName::RotateCw)
            .accessibility_label("Check again")
            .tooltip("Check again")
            .loading(listing)
            .disabled(listing)
            .on_click(move |_, _, cx| {
                forges.update(cx, |forges, cx| forges.list_again(&machine, cx));
            })
    }
}

/// `forge`'s section: the host it serves with how its program is, then its
/// accounts.
fn forge_section(forge: &ListedForge) -> Section {
    let icon = site_icon::outline(&forge.host).map_or_else(
        || Icon::new(Lucide::GitBranch),
        |svg| Icon::default().data(svg),
    );
    let (mark, status, detail) = program_status(forge);
    let about: Vec<String> = [detail, source_note(forge.source).map(str::to_owned)]
        .into_iter()
        .flatten()
        .collect();
    let host = SettingItem::new(
        forge.host.clone(),
        status_field(
            format!("source-control-{}", forge.host),
            status.clone(),
            mark,
            status,
        ),
    );
    let host = described(host, (!about.is_empty()).then(|| about.join("\n")));
    Section::named(forge.label.clone())
        .icon(icon)
        .item(host.keywords(["forge", "version", program_name(&forge.kind)]))
        .items(account_items(forge))
}

/// Where a forge's program is, once found, or how the config names an
/// adapter's.
fn program_path(kind: &ForgeKind) -> Option<&str> {
    match kind {
        ForgeKind::Gh { program, .. } => program.as_ref().map(HostPath::as_str),
        ForgeKind::Adapter { program, .. } => Some(program.as_str()),
        _ => None,
    }
}

/// What a person calls a forge's program.
fn program_name(kind: &ForgeKind) -> &str {
    match kind {
        ForgeKind::Gh { .. } => "gh",
        ForgeKind::Adapter { program, .. } => file_name(program.as_str()),
        _ => "",
    }
}

/// The last name in `path`, of a machine that may be another system, so
/// after either separator.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// How `forge`'s program is, as its row says it: the mark and the words,
/// and what more there is to know.
fn program_status(forge: &ListedForge) -> (Mark, String, Option<String>) {
    let missing = |mark, fix: String| (mark, "Not found".to_owned(), Some(fix));
    match (&forge.state, &forge.kind) {
        (
            ForgeState::Ready { version, .. },
            kind @ (ForgeKind::Gh { .. } | ForgeKind::Adapter { .. }),
        ) => {
            let name = program_name(kind);
            let status = match version {
                Some(version) => format!("{name} {version}"),
                None => name.to_owned(),
            };
            (Mark::On, status, program_path(kind).map(str::to_owned))
        }
        (ForgeState::Missing, ForgeKind::Adapter { program, .. }) => {
            missing(Mark::Warn, format!("Check {program} in config.toml."))
        }
        (ForgeState::Missing, ForgeKind::Gh { .. }) if forge.source == ForgeSource::Config => {
            missing(
                Mark::Warn,
                "Install gh from cli.github.com, or check its path in config.toml.".to_owned(),
            )
        }
        (ForgeState::Missing, ForgeKind::Gh { .. }) => {
            missing(Mark::Off, "Install gh from cli.github.com.".to_owned())
        }
        (ForgeState::Broken { why, .. }, kind) => {
            let detail = match program_path(kind) {
                Some(path) => format!("{path} · {why}"),
                None => why.clone(),
            };
            (Mark::Bad, "Not working".to_owned(), Some(detail))
        }
        _ => unknown(),
    }
}

/// What is said of a forge a newer rho describes.
fn unknown() -> (Mark, String, Option<String>) {
    (
        Mark::Off,
        "Unknown".to_owned(),
        Some("Update rho-ui to see how it is.".to_owned()),
    )
}

/// Why the machine has the forge, where that changes what a person does.
fn source_note(source: ForgeSource) -> Option<&'static str> {
    match source {
        ForgeSource::Config => Some("Set in config.toml"),
        ForgeSource::SignedIn => Some(
            "Reads linked pull requests only. To find each branch's, add it to [forges] in \
             config.toml.",
        ),
        _ => None,
    }
}

fn is_gh(forge: &ListedForge) -> bool {
    matches!(forge.kind, ForgeKind::Gh { .. })
}

/// An item per account `forge` lists, each saying whose it is and how it is
/// signed in. A `gh` that works and lists none gets the command that signs
/// it in.
fn account_items(forge: &ListedForge) -> Vec<SettingItem> {
    if !forge.accounts.is_empty() {
        let accounts = forge.accounts.iter().enumerate();
        return accounts
            .map(|(ix, account)| account_item(forge, ix, account))
            .collect();
    }
    if !is_gh(forge) || !matches!(forge.state, ForgeState::Ready { .. }) {
        return Vec::new();
    }
    let host = &forge.host;
    let id = SharedString::from(format!("source-control-{host}-no-accounts"));
    let copy_id = SharedString::from(format!("source-control-{host}-sign-in"));
    let command = SharedString::from(login_command(host));
    let field = SettingField::render(move |_, _, cx| {
        h_flex()
            .gap(space::SIBLING)
            .child(
                div()
                    .id(id.clone())
                    .test_support()
                    .child(Tone::Muted.text("None", cx)),
            )
            .child(copy_button(&copy_id, &command))
    });
    let mut about = format!("Sign in with `{}`.", login_command(host));
    if host != "github.com" {
        about.push_str(" A token from GH_ENTERPRISE_TOKEN works but isn't listed.");
    }
    vec![SettingItem::new("Account", field)
        .description(about)
        .keywords(["gh", "sign in", "login"])]
}

/// One account: whose it is, and what its forge says of it.
fn account_item(forge: &ListedForge, ix: usize, account: &GhAccount) -> SettingItem {
    let several = forge.accounts.len() > 1;
    let who: SharedString = match (account.login.as_str(), &account.auth) {
        ("", GhAuth::Refused { .. }) => "Not signed in".into(),
        ("", _) => "Unnamed account".into(),
        (login, _) => format!("@{login}").into(),
    };
    // A token from a variable outlasts a new sign-in, as gh prefers the
    // variable; it has to change where it is set.
    let (tone, sign_in, description) = match (&account.auth, &account.token_source) {
        (GhAuth::Refused { why, .. }, Some(GhTokenSource::Variable { name, .. })) => (
            Tone::Muted,
            None,
            format!("{} · token from {name}", why.trim_end_matches('.')),
        ),
        (GhAuth::Refused { why, .. }, _) => (
            Tone::Muted,
            // An adapter signs in its own way.
            is_gh(forge).then(|| login_command(&account.host)),
            why.clone(),
        ),
        (GhAuth::Unreachable { why, .. }, _) => (
            Tone::Muted,
            None,
            format!("Couldn't reach {}: {why}", account.host),
        ),
        (GhAuth::SignedIn, source) => {
            let state = if several && account.active {
                "Signed in, active"
            } else {
                "Signed in"
            };
            let protocol = account.git_protocol.as_ref().map(|p| p.to_uppercase());
            let token = source.as_ref().and_then(token_phrase);
            let line = [Some(state.to_owned()), protocol, token]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let description = match &account.scopes {
                Some(scopes) => format!("{line}\nScopes: {scopes}"),
                None => line,
            };
            (Tone::Plain, None, description)
        }
        _ => (
            Tone::Muted,
            None,
            "Update rho-ui to see how it is.".to_owned(),
        ),
    };
    let field = account_field(&forge.host, ix, who.clone(), tone, sign_in);
    SettingItem::new("Account", field)
        .description(description)
        .keywords([who, "sign in".into(), "login".into()])
}

/// Where a token is kept, as the account's details say it.
fn token_phrase(source: &GhTokenSource) -> Option<String> {
    Some(match source {
        GhTokenSource::Variable { name, .. } => format!("token from {name}"),
        GhTokenSource::Keyring => "token in the keyring".to_owned(),
        GhTokenSource::File { path, .. } => {
            format!("token in {}", file_name(path.as_str()))
        }
        _ => return None,
    })
}

/// Whose account `ix` on `host` is, as `who`, with a button that copies
/// `sign_in`, the command that signs it in, when it needs one.
fn account_field(
    host: &str,
    ix: usize,
    who: SharedString,
    tone: Tone,
    sign_in: Option<String>,
) -> SettingField<SharedString> {
    let id = SharedString::from(format!("source-control-{host}-account-{ix}"));
    let copy_id = SharedString::from(format!("source-control-{host}-sign-in-{ix}"));
    let sign_in = sign_in.map(SharedString::from);
    SettingField::render(move |_, _, cx| {
        h_flex()
            .gap(space::SIBLING)
            .child(
                div()
                    .id(id.clone())
                    .test_support()
                    .aria_label(who.clone())
                    .child(tone.text(who.clone(), cx)),
            )
            .children(
                sign_in
                    .as_ref()
                    .map(|command| copy_button(&copy_id, command)),
            )
    })
}

/// Copies `command`, which a person runs in a terminal.
fn copy_button(id: &SharedString, command: &SharedString) -> impl IntoElement {
    // Wrapped, as Kit's clipboard registers no element for tests.
    div().id(id.clone()).test_support().child(
        Clipboard::new(SharedString::from(format!("{id}-copy")))
            .value(command.clone())
            .tooltip(format!("Copy {command}")),
    )
}
