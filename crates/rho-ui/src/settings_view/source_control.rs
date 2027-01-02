//! The Source control page: the forges the chosen machine's rho reads and
//! acts on pull requests through, such as GitHub through `gh`, each with
//! the host it serves, whether its program works, and the accounts it
//! lists. Opening the page lists them if nothing has since the machine
//! connected; Refresh lists them again. Signing in asks questions in a
//! terminal, so the page offers the command to copy rather than running
//! it.
//!
//! Add forge… and a row's Edit… set one in the machine's `config.toml`
//! ([`edit`]), and a row's Remove… takes it out ([`row`]). The list that
//! follows says whether it works. A pull request on a host nothing serves
//! opens the page with Add forge… on that host ([`AddForge`]).
//!
//! Every machine has its own forges and sign-ins: the page shows those of
//! the machine picked for all of Settings.

mod edit;
mod row;

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    clipboard::Clipboard,
    h_flex,
    setting::{SettingField, SettingItem},
    Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use rho_ui_core::{
    ExtensionEntry, ForgeDraft, ForgeKind, ForgeSource, ForgeState, GhAccount, GhAuth,
    GhTokenSource, HostPath, ListedForge, TableEntry,
};

use super::{
    described,
    navigation::{add_button, refresh_button},
    nothing, status_mark, unreachable_section, value, Mark, SettingsView, Tone,
};
use crate::{
    design::space,
    forge::{git_hosts, login_command, Forges, Listing},
    machines::{MachineId, Machines},
    site_icon,
};
use edit::Where;
use row::Offer;

/// Opens Settings on this page with Add forge… filled in for `host`, on
/// `machine`: what a pull request there offers when nothing serves it. The
/// host comes from the pull request, not from the person, so the dialog
/// warns of it, and only its own button saves.
#[derive(Clone, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct AddForge {
    pub(crate) machine: MachineId,
    pub(crate) host: String,
}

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

    /// [`Self::read`], and `machine`'s `config.toml` again, for a page that
    /// was just opened.
    pub(super) fn read_afresh(&self, machine: &MachineId, cx: &mut App) {
        self.forges
            .update(cx, |forges, cx| forges.follow_config(machine, cx));
    }
}

impl SettingsView {
    /// The page for the shown machine: the picker and Refresh, then the
    /// configured and installed forges, followed by the other built-ins.
    pub(super) fn source_control_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = self.machine(cx);
        let machines = self.machine_list.read(cx);
        let page = Destination::new();
        if let Some(status) = unreachable_section(machines, &machine) {
            return page.group(status);
        }
        let forges = self.source_control.forges.read(cx);
        // Config diagnostics arrive independently of the forge listing.
        let entries = forges.entries(&machine);
        let problem = match forges.loads(&machine, cx) {
            Some(Err(why)) => {
                let why = format!("{why}\nRho uses no change to it until it loads.");
                Some(config_item("Doesn't load", why.into()))
            }
            _ => entries
                .err()
                .map(|why| config_item("Can't be read", why.clone())),
        };
        let page = page.groups(problem.map(|item| Section::new().item(item)));
        let entries = entries.unwrap_or_default();
        let status = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        let (listing, shown) = (forges.is_listing(&machine), machine.clone());
        let source = self.source_control.forges.clone();
        let page = page.tools(move |_, _| {
            let (source, machine) = (source.clone(), shown.clone());
            let refresh = refresh_button("source-control-refresh")
                .loading(listing)
                .disabled(listing);
            h_flex().child(refresh.on_click(move |_, _, cx| {
                source.update(cx, |forges, cx| forges.list_again(&machine, cx));
            }))
        });
        let target = self.forge_target(&machine, cx);
        let page = page.action(
            &["Add forge", "Add a forge", "adapter", "GitHub Enterprise"],
            add(target.clone()),
        );
        let (page, listed) = match forges.listing(&machine) {
            Some(Listing::Listed(listed)) => (page, Some(listed.as_slice())),
            Some(Listing::Failed(why)) => {
                let why = status(format!("Couldn't check: {why}"));
                (page.group(why), None)
            }
            None => {
                return page.group(status("Checking…".to_owned()).reading());
            }
        };
        let off: Vec<_> = forges.turned_off(&machine).collect();
        let none = listed.is_some_and(<[_]>::is_empty) && entries.is_empty() && off.is_empty();
        let none = none.then(|| Section::new().item(nothing("No forges")));
        // Those rho lists, then the entries it doesn't: one just added, or
        // every new one while it can't use the file.
        let known = listed.unwrap_or_default();
        let unlisted = entries
            .iter()
            .filter(|entry| !known.iter().any(|forge| forge.host == entry.key));
        let rows = known
            .iter()
            .map(|forge| (forge.host.as_str(), Some(forge)))
            .chain(unlisted.map(|entry| (entry.key.as_str(), None)));
        let mut page = page;
        let mut other = Vec::new();
        for (host, forge) in rows {
            let entry = entries.iter().find(|entry| entry.key == host);
            let standing = match forge {
                _ if forges.checking(&machine, host) => Standing::checking(),
                Some(forge)
                    if entry.is_none()
                        && forge.source == ForgeSource::BuiltIn
                        && matches!(forge.state, ForgeState::Missing) =>
                {
                    other.push((forge, forges.extension(&machine, forge)));
                    continue;
                }
                Some(forge) if entry.is_none() || forges.uses_entry(&machine, host) => {
                    Standing::of(forge, &target.place)
                }
                _ if forges.is_listing(&machine) => Standing::checking(),
                // The list failed, which the page says.
                _ if listed.is_none() => Standing::unknown("Not checked", None),
                _ => Standing::unused(),
            };
            let extension = forge.and_then(|forge| forges.extension(&machine, forge));
            page = page.group(forge_section(
                host, forge, entry, extension, standing, &target,
            ));
        }
        if !off.is_empty() {
            let rows = off.into_iter().map(|it| turned_off(it, &target));
            page = page.group(Section::named("Turned off").items(rows));
        }
        let page = page.groups(none);
        if other.is_empty() {
            return page;
        }
        page.group(not_installed(&other, &target))
    }

    /// Where the page's dialogs write.
    fn forge_target(&self, machine: &MachineId, cx: &App) -> Where {
        let place = if machine.is_local() {
            "this machine".to_owned()
        } else {
            self.machine_list.read(cx).label(machine).to_string()
        };
        Where {
            machine: machine.clone(),
            place,
            forges: self.source_control.forges.clone(),
        }
    }

    /// Opens Add forge… over the page, filled in for `host`.
    pub(super) fn add_forge(&self, host: &str, window: &mut Window, cx: &mut App) {
        let target = self.forge_target(&self.machine(cx), cx);
        edit::open_linked(target, host, window, cx);
    }
}

/// What adds a forge at `target`.
fn add(target: Where) -> impl Fn(&Window, &App) -> Button + 'static {
    move |window, cx| {
        let target = target.clone();
        add_button("source-control-add", "Add forge…", window, cx).on_click(move |_, window, cx| {
            edit::open(target.clone(), ForgeDraft::default(), window, cx);
        })
    }
}

/// Says what is wrong with `config.toml`, and `why`.
fn config_item(says: &'static str, why: SharedString) -> SettingItem {
    let field = SettingField::render(move |_, _, cx| {
        status_mark("source-control-config".into(), says, Mark::Bad, says, cx)
    });
    SettingItem::new("config.toml", field).description(why)
}

fn other_keywords(forge: &ListedForge) -> [SharedString; 4] {
    [
        forge.label.clone().into(),
        forge.host.clone().into(),
        program_name(&forge.kind).to_owned().into(),
        "Other forges".into(),
    ]
}

/// The built-in forges whose programs are missing at `target`, each with its
/// extension.
fn not_installed(forges: &[(&ListedForge, Option<&ExtensionEntry>)], target: &Where) -> Section {
    let hint = format!(
        "Install the program on {}. For your own server, use Add forge.",
        target.place
    );
    let terms = forges.iter().flat_map(|(forge, _)| other_keywords(forge));
    let install =
        SettingItem::render(move |_, _, cx| Tone::Muted.text(hint.clone(), cx)).keywords(terms);
    let rows = forges
        .iter()
        .map(|(forge, extension)| other_forge(forge, *extension, target));
    Section::named("Not installed").item(install).items(rows)
}

/// A built-in extension for Git hosts that is off, with what turns it on.
fn turned_off(extension: &ExtensionEntry, target: &Where) -> SettingItem {
    let hosts = git_hosts(extension);
    let about = hosts.join(", ");
    let terms: Vec<SharedString> = hosts.iter().map(|host| host.clone().into()).collect();
    let (extension, target) = (extension.clone(), target.clone());
    let name = extension.display_name.clone();
    let field = SettingField::render(move |options, _, cx| {
        let (extension, target) = (extension.clone(), target.clone());
        let listing = target.forges.read(cx).is_listing(&target.machine);
        Button::new(SharedString::from(format!(
            "source-control-on-{}",
            extension.id
        )))
        .outline()
        .with_size(options.size())
        .label("Turn on")
        .accessibility_label(format!("Turn on {}", extension.display_name))
        .disabled(listing)
        .on_click(move |_, window, cx| target.switch(&extension, window, cx))
    });
    SettingItem::new(name, field)
        .description(about)
        .keywords(terms)
}

/// A built-in forge whose program isn't installed.
fn other_forge(
    forge: &ListedForge,
    extension: Option<&ExtensionEntry>,
    target: &Where,
) -> SettingItem {
    let program = program_name(&forge.kind).to_owned();
    let offer = Offer::of(Some(forge), None, extension);
    let (name, host, target) = (forge.label.clone(), forge.host.clone(), target.clone());
    let id = SharedString::from(format!("source-control-{host}"));
    SettingItem::render(move |options, _, cx| {
        h_flex()
            .w_full()
            .gap(space::SIBLING)
            .text_sm()
            .child(div().flex_1().min_w_0().child(name.clone()))
            .child(status_mark(
                id.clone(),
                program.clone(),
                Mark::Off,
                program.clone(),
                cx,
            ))
            .children(offer.control(&host, &target, options))
    })
    .keywords(other_keywords(forge))
}

/// The section of `host`: its row, which says how it stands, then its
/// accounts, unless they are being checked. `forge` is as rho lists it and
/// `entry` as `config.toml` sets it, where they do.
fn forge_section(
    host: &str,
    forge: Option<&ListedForge>,
    entry: Option<&TableEntry>,
    extension: Option<&ExtensionEntry>,
    mut standing: Standing,
    target: &Where,
) -> Section {
    let offer = Offer::of(forge, entry, extension);
    let note = match offer {
        Offer::Change { draft: None, .. } => {
            Some("Edit it in config.toml: this page can't show its entry.")
        }
        Offer::Add => Some(
            "Rho reads only the pull requests you link here. Add it to also find each branch's.",
        ),
        Offer::Change { .. } | Offer::OwnGh | Offer::BuiltIn(_) | Offer::Nothing => None,
    };
    let own =
        extension.filter(|_| forge.is_some_and(|forge| forge.source == ForgeSource::Extension));
    standing
        .about
        .extend(own.map(|it| format!("Connected by your extension: {}", it.display_name)));
    standing.about.extend(note.map(str::to_owned));
    let shown = forge.filter(|_| !standing.checking);
    let program = forge.map_or("", |forge| program_name(&forge.kind));
    let icon = site_icon::outline(host).map_or_else(
        || Icon::new(Lucide::GitBranch),
        |svg| Icon::default().data(svg),
    );
    let label = forge.map_or(host, |forge| &forge.label);
    let row = host_item(host, standing, offer, target);
    Section::named(label.to_owned())
        .icon(icon)
        .item(row.keywords(["forge", "version", program].map(str::to_owned)))
        .items(shown.map_or_else(Vec::new, account_items))
}

/// The row of `host`: how its forge stands, and what to change of it.
fn host_item(host: &str, standing: Standing, offer: Offer, target: &Where) -> SettingItem {
    let Standing {
        mark,
        status,
        about,
        ..
    } = standing;
    let (id, target, name) = (
        SharedString::from(format!("source-control-{host}")),
        target.clone(),
        host.to_owned(),
    );
    let field = SettingField::render(move |options, _, cx| {
        h_flex()
            .min_w_0()
            .gap(space::SIBLING)
            .child(status_mark(
                id.clone(),
                status.clone(),
                mark,
                status.clone(),
                cx,
            ))
            .children(offer.control(&name, &target, options))
    });
    let item = SettingItem::new(host.to_owned(), field);
    described(item, (!about.is_empty()).then(|| about.join("\n")))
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

/// How a forge's program is, as its row says it: the mark and the words,
/// and what more there is to know, a line each.
struct Standing {
    mark: Mark,
    status: String,
    about: Vec<String>,
    /// Whether that is being found out again.
    checking: bool,
}

impl Standing {
    fn new(mark: Mark, status: impl Into<String>, about: Option<String>) -> Self {
        Self {
            mark,
            status: status.into(),
            about: about.into_iter().collect(),
            checking: false,
        }
    }

    fn checking() -> Self {
        Self {
            checking: true,
            ..Self::new(Mark::Off, "Checking…", None)
        }
    }

    /// An entry rho doesn't use, as it can't use the file that holds it.
    fn unused() -> Self {
        let why = "Rho can't use config.toml as it is, so it doesn't use this entry.";
        Self::new(Mark::Warn, "Not in use", Some(why.to_owned()))
    }

    fn unknown(status: &str, about: Option<String>) -> Self {
        Self::new(Mark::Off, status, about)
    }

    fn of(forge: &ListedForge, place: &str) -> Self {
        let missing = |program: &str, edit: &str| {
            let (mark, fix) = if forge.source == ForgeSource::Config {
                (
                    Mark::Warn,
                    format!("Install {program}, or edit its {edit}."),
                )
            } else {
                (Mark::Off, format!("Install {program} on {place}."))
            };
            Self::new(mark, "Not found", Some(fix))
        };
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
                Self::new(Mark::On, status, program_path(kind).map(str::to_owned))
            }
            (ForgeState::Missing, ForgeKind::Adapter { program, .. }) => {
                missing(program.as_str(), "command")
            }
            (ForgeState::Missing, ForgeKind::Gh { .. }) => {
                missing("gh from cli.github.com", "path")
            }
            (ForgeState::Broken { why, .. }, kind) => {
                let detail = match program_path(kind) {
                    Some(path) => format!("{path} · {why}"),
                    None => why.clone(),
                };
                Self::new(Mark::Bad, "Not working", Some(detail))
            }
            // A newer rho's.
            _ => Self::unknown(
                "Unknown",
                Some("Update Rho UI to see how it is.".to_owned()),
            ),
        }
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
            "Update Rho UI to see how it is.".to_owned(),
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
