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
    ForgeKind, ForgeSource, ForgeState, GhAccount, GhAuth, GhTokenSource, ListedForge,
};

use super::{
    described, machine_picker, outdated_item, status_field, unreachable_item, value, Mark,
    SettingsView, Tone,
};
use crate::{
    design::space,
    forge::{login_command, Forges, Listing},
    machines::{MachineId, Machines},
    pull_requests,
    transcript::web_icons,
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
        let status = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        if let Some(status) = unreachable_item(machines, &machine) {
            return page.tools(scope).group(Section::new().item(status));
        }
        let forges = self.source_control.forges.read(cx);
        let listing = forges.listing(&machine);
        if let Some(Listing::Older { .. }) = listing {
            let on = pull_requests::on(&machine);
            let text = format!("Update Rho on {on} to see its forges here.");
            let item = outdated_item("source-control-too-old", text, &machine);
            return page.tools(scope).group(Section::new().item(item));
        }
        let status = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        let refresh = refresh_button(
            &self.source_control.forges,
            &machine,
            forges.is_listing(&machine),
        );
        let page = page.tools(move |window, cx| scope(window, cx).child(refresh()));
        match listing {
            Some(Listing::Listed(forges)) => page.groups(forges.iter().map(forge_section)),
            Some(Listing::Failed(why)) => page.group(status(format!("Couldn't check: {why}"))),
            Some(Listing::Older { .. }) | None => page.group(status("Checking…".to_owned())),
        }
    }
}

/// Lists `machine`'s forges again; it spins while it is `listing` them.
fn refresh_button(
    forges: &Entity<Forges>,
    machine: &MachineId,
    listing: bool,
) -> impl Fn() -> Button + 'static {
    let (forges, machine) = (forges.clone(), machine.clone());
    move || {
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
    let icon = web_icons::provider_svg(&forge.host).map_or_else(
        || Icon::new(Lucide::GitBranch),
        |svg| Icon::default().data(svg),
    );
    let program = Program::of(forge);
    let (mark, status, detail) = program.status(forge);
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
        .item(host.keywords(["forge", "version", program.name()]))
        .items(account_items(forge))
}

/// The program a forge runs.
enum Program<'a> {
    /// GitHub's CLI, at this path once found.
    Gh(Option<&'a str>),
    /// An adapter's, at this path, or as the config names it.
    Adapter(&'a str),
    /// One of a kind this rho-ui doesn't know.
    Unknown,
}

impl<'a> Program<'a> {
    fn of(forge: &'a ListedForge) -> Self {
        match &forge.kind {
            ForgeKind::Gh { program, .. } => {
                Self::Gh(program.as_ref().map(rho_ui_core::HostPath::as_str))
            }
            ForgeKind::Adapter { program, .. } => Self::Adapter(program.as_str()),
            _ => Self::Unknown,
        }
    }

    fn path(&self) -> Option<&'a str> {
        match *self {
            Self::Gh(path) => path,
            Self::Adapter(path) => Some(path),
            Self::Unknown => None,
        }
    }

    /// What a person calls it.
    fn name(&self) -> &'a str {
        match *self {
            Self::Gh(_) => "gh",
            // The machine may be another system, so either separator.
            Self::Adapter(path) => path.rsplit(['/', '\\']).next().unwrap_or(path),
            Self::Unknown => "",
        }
    }

    /// How it is, as its row says it: the mark and the words, and what more
    /// there is to know.
    fn status(&self, forge: &ListedForge) -> (Mark, String, Option<String>) {
        let configured = forge.source == ForgeSource::Config;
        match (&forge.state, self) {
            (_, Self::Unknown) => unknown(),
            (ForgeState::Ready { version, .. }, _) => {
                let name = self.name();
                let status = match version {
                    Some(version) => format!("{name} {version}"),
                    None => name.to_owned(),
                };
                (Mark::On, status, self.path().map(str::to_owned))
            }
            (ForgeState::Missing, Self::Adapter(program)) => (
                Mark::Warn,
                "Not found".to_owned(),
                Some(format!("Check {program} in config.toml.")),
            ),
            (ForgeState::Missing, _) if configured => (
                Mark::Warn,
                "Not found".to_owned(),
                Some(
                    "Install gh from cli.github.com, or check its path in config.toml.".to_owned(),
                ),
            ),
            (ForgeState::Missing, _) => (
                Mark::Off,
                "Not found".to_owned(),
                Some("Install gh from cli.github.com.".to_owned()),
            ),
            (ForgeState::Broken { why, .. }, _) => {
                let detail = match self.path() {
                    Some(path) => format!("{path} · {why}"),
                    None => why.clone(),
                };
                (Mark::Bad, "Not working".to_owned(), Some(detail))
            }
            _ => unknown(),
        }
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

/// An item per account `forge` lists, each saying whose it is and how it is
/// signed in. A `gh` that works and lists none gets the command that signs
/// it in.
fn account_items(forge: &ListedForge) -> Vec<SettingItem> {
    let gh = matches!(forge.kind, ForgeKind::Gh { .. });
    if !forge.accounts.is_empty() {
        let accounts = forge.accounts.iter().enumerate();
        return accounts
            .map(|(ix, account)| account_item(forge, ix, account, gh))
            .collect();
    }
    if !gh || !matches!(forge.state, ForgeState::Ready { .. }) {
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

/// One account: whose it is, and what its forge says of it. `gh` says
/// whether signing in is `gh`'s.
fn account_item(forge: &ListedForge, ix: usize, account: &GhAccount, gh: bool) -> SettingItem {
    let several = forge.accounts.len() > 1;
    let who: SharedString = if account.login.is_empty() {
        "Not signed in".into()
    } else {
        format!("@{}", account.login).into()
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
            gh.then(|| login_command(&account.host)),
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
            let path = path.as_str();
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            format!("token in {name}")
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
