//! The Providers page: Add provider, then what is connected to this
//! machine's Rho, each with Edit, where it has settings, and Sign out.
//! Add provider and Edit open rho's own form for it in a dialog
//! ([`crate::provider_form`]); a login started elsewhere, as from a session,
//! shows here too until it ends. Below, Refresh models fetches the
//! model lists again (`providers/models.rs`), and the credential store Rho
//! keeps sign-ins in can be changed unless `RHO_CREDENTIAL_STORE` chooses
//! it.
//!
//! Every machine's Rho has its own sign-ins: the page shows those of the
//! machine picked for all of Settings. Opening Settings, or picking a
//! machine, reads its sign-ins again, as a sign-in made in a
//! terminal reaches rho-ui no other way.

mod limits;
mod models;

pub(crate) mod monitor;

use std::collections::BTreeMap;

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{SettingField, SettingItem},
    v_flex, Disableable as _, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Axis, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{
    is_aws_login, AuthKind, AuthStatus, AuthSummary, CredentialStoreKind, CredentialStoreStatus,
    ProviderEntry, SetupInput, SetupMethod, StoreSelectedBy,
};

use super::{
    rho::choices::{self, Choice},
    status_mark, unreachable_section, value, Mark, SettingsView, Tone, CONTROL_REMS,
};
use crate::{
    auths::{Auths, Login, Profiles, Providers},
    confirm::{Confirmation, Stakes},
    design::space,
    machines::{MachineId, Machines},
    model_refresh::ModelRefresh,
    provider_form, sign_in,
};

/// The page's own state.
pub(super) struct ProvidersFields {
    /// Every machine's sign-ins, which Tools → MCP signs servers in with
    /// too.
    pub(super) auths: Entity<Auths>,
    /// The refreshes of each machine's model lists made here.
    model_refreshes: BTreeMap<MachineId, ModelRefresh>,
    quota: Option<limits::Quota>,
    monitor: Option<monitor::Monitor>,
    _subscriptions: [Subscription; 3],
}

impl ProvidersFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        auths: Entity<Auths>,
        panel: &Entity<super::SettingsState>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let subscriptions = [
            cx.observe(panel, |_, _, cx| cx.notify()),
            cx.observe(&auths, |_, _, cx| cx.notify()),
            // A machine connecting, failing, or leaving the list.
            cx.observe(machines, |_, _, cx| cx.notify()),
        ];
        Self {
            auths,
            model_refreshes: BTreeMap::new(),
            quota: None,
            monitor: None,
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    /// Reconcile requests even when All machines replaces the provider page.
    pub(super) fn sync_providers(&mut self, cx: &mut Context<'_, Self>) {
        let machine = self.machine(cx);
        self.sync_quota(&machine, cx);
        self.sync_monitor(&machine, cx);
    }

    pub(super) fn providers_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Destination {
        let machine = self.machine(cx);

        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let label = machines.label(&machine);
        let mut page = Destination::new();
        let status = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        if let Some(status) = unreachable_section(machines, &machine) {
            return page.group(status);
        }
        let auths = self.providers.auths.read(cx);
        let quota = self.providers.quota.as_ref().and_then(|q| q.section(&view));
        let profiles = match auths.profiles(&machine) {
            Some(Profiles::Ready(profiles)) => profiles,
            Some(Profiles::Failed(why)) => {
                return page
                    .group(status(format!(
                        "Couldn't read the sign-ins on {label}: {why}"
                    )))
                    .groups(quota);
            }
            Some(Profiles::Reading) | None => {
                return page
                    .group(status(format!("Reading the sign-ins on {label}…")).reading())
                    .groups(quota);
            }
        };

        let entries = match auths.providers(&machine) {
            Some(Providers::Ready(entries)) => &entries[..],
            _ => &[],
        };
        let logging_in = auths.login(&machine).and_then(Login::auth);
        let connected: Vec<_> = profiles
            .iter()
            .filter(|profile| {
                profile.status == AuthStatus::SignedIn || logging_in == Some(profile.auth.as_str())
            })
            .map(|profile| {
                let edit = edit_of(entries, &profile.provider);
                self.profile_item(&machine, profile, edit, &view, cx)
            })
            // A server that needs no key has no profile to show it.
            .chain(
                edits(entries)
                    .filter(|(_, method)| {
                        !profiles.iter().any(|profile| {
                            profile.status == AuthStatus::SignedIn
                                && method.provider.as_ref() == Some(&profile.provider)
                        })
                    })
                    .map(|edit| self.server_item(&machine, edit, &view, cx)),
            )
            .collect();
        let setup = add_item(
            &machine,
            entries,
            profiles,
            &self.providers.auths,
            view.clone(),
        );
        if setup.is_none() && connected.is_empty() {
            page = match auths.providers(&machine) {
                None | Some(Providers::Reading) => {
                    page.group(status(format!("Loading providers on {label}…")).reading())
                }
                Some(Providers::Failed(why)) => {
                    page.group(status(format!("Couldn't load providers on {label}: {why}")))
                }
                Some(Providers::Ready(_)) => {
                    page.group(status(format!("Rho on {label} has no providers.")))
                }
            };
        }
        let monitor = self.providers.monitor.as_ref();
        page = page.groups(monitor.and_then(|monitor| monitor.section(&view)));
        if !connected.is_empty() {
            page = page.group(Section::named("Connected").items(connected));
        }
        if let Some(setup) = setup {
            page = page.group(Section::new().item(setup));
        }

        let store = auths
            .store(&machine)
            .map(|store| self.store_item(&machine, store, window, cx));
        let store = Section::new().items(store);
        page.groups(quota)
            .group(store.when(self.is_reading_proxy(), Section::reading))
    }

    /// Where `machine`'s Rho keeps credentials, with a choice of the other
    /// store unless a variable chooses it.
    fn store_item(
        &self,
        machine: &MachineId,
        store: &CredentialStoreStatus,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> SettingItem {
        let problems = [
            (store.selected_by == StoreSelectedBy::Environment)
                .then(|| "Set by RHO_CREDENTIAL_STORE".to_owned()),
            store
                .unreachable
                .as_ref()
                .map(|why| format!("Rho can't reach it: {why}")),
            self.providers
                .auths
                .read(cx)
                .store_problem(machine)
                .map(|why| format!("Couldn't change it: {why}")),
        ];
        let mut lines: Vec<String> = problems.into_iter().flatten().collect();
        // A store or a choice this version doesn't know is shown, not
        // changed.
        let known = STORES.iter().find(|(kind, _, _)| *kind == store.store);
        let changeable = matches!(
            store.selected_by,
            StoreSelectedBy::Default | StoreSelectedBy::Config
        );
        let mut axis = Axis::Horizontal;
        let field = match known {
            Some(&(_, current, name)) if changeable => {
                // The implicit store is effective but has not been confirmed.
                // A checked radio would ignore a click to save that choice.
                let selected = if store.selected_by == StoreSelectedBy::Default {
                    lines.push(format!("Default: {name}"));
                    SharedString::default()
                } else {
                    current.into()
                };
                let choices = STORES.map(|(_, value, name)| Choice::new(value, name));
                let layout = choices::layout(&choices, window, cx);
                if layout == choices::Layout::Stacked {
                    axis = Axis::Vertical;
                }
                let auths = self.providers.auths.clone();
                let target = machine.clone();

                choices::field(
                    "providers-store".into(),
                    "Credential store".into(),
                    machine,
                    choices.to_vec(),
                    Some((selected, layout)),
                    move |chosen, _, cx| {
                        let Some(&(kind, _, _)) = STORES
                            .iter()
                            .find(|(_, value, _)| *value == chosen.as_ref())
                        else {
                            return;
                        };
                        auths.update(cx, |auths, cx| auths.choose_store(&target, kind, cx));
                    },
                )
            }
            Some(&(_, _, name)) => value(name, Tone::Plain),
            None => value("Another store", Tone::Plain),
        };
        super::described(
            SettingItem::new("Credential store", field)
                .layout(axis)
                .keywords(["keyring", "file", "behavior.credential_store"]),
            (!lines.is_empty()).then(|| lines.join("\n")),
        )
    }

    /// One connected profile: its label, provider and how it signs in, with
    /// Edit if its provider has settings (`edit`), and Sign out. A login
    /// under way takes the row's whole width, for its page and code.
    fn profile_item(
        &self,
        machine: &MachineId,
        profile: &AuthSummary,
        edit: Option<Offered<'_>>,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> SettingItem {
        let auths = &self.providers.auths;
        let ids = format!("providers-{}", profile.auth);
        let note = auths.read(cx).note(machine, &profile.auth).cloned();
        let logging_in = auths.read(cx).login(machine).and_then(Login::auth);
        let logging_in = logging_in == Some(profile.auth.as_str());
        let description = if names_method(profile) {
            profile.provider.clone()
        } else {
            format!("{} · {}", profile.provider, how(profile.kind))
        };
        let item = {
            let title = SharedString::from(profile.label.clone());
            let keywords = [
                profile_keyword(profile),
                "sign-ins".into(),
                "sign out".into(),
            ];
            let buttons = edit.map(|edit| self.server_buttons(machine, edit, view, cx));
            let (auths, machine, profile) = (auths.clone(), machine.clone(), profile.clone());
            let field = SettingField::render(move |options, _, cx| {
                let size = options.size();
                let controls = sign_in::login_under_way(&ids, &auths, &machine, &profile, size, cx)
                    .unwrap_or_else(|| {
                        signed_in(&ids, &auths, &machine, &profile, buttons.as_ref(), size, cx)
                    });
                v_flex()
                    .id(SharedString::from(ids.clone()))
                    .test_support()
                    .gap_1()
                    .max_w_full()
                    .child(controls)
                    .when_some(note.as_ref(), |this, note| {
                        this.child(sign_in::note_line(&ids, note, cx))
                    })
            });
            SettingItem::new(title, field)
                .description(description)
                .keywords(keywords)
        };
        if logging_in {
            item.layout(Axis::Vertical)
        } else {
            item
        }
    }

    /// A server that is set up without a key: its name and address, with
    /// Edit.
    fn server_item(
        &self,
        machine: &MachineId,
        edit: Offered<'_>,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> SettingItem {
        let (entry, method) = edit;
        let buttons = self.server_buttons(machine, edit, view, cx);
        let field = SettingField::render(move |options, _, _| {
            h_flex()
                .gap(space::SIBLING)
                .justify_end()
                .children(buttons.draw(options.size()))
        });
        let item = SettingItem::new(SharedString::from(entry.name.clone()), field)
            .keywords([SharedString::from(entry.id.clone()), "edit".into()]);
        match address_of(method) {
            Some(address) => item.description(address.to_owned()),
            None => item,
        }
    }

    /// Edit, and Set up quotas where `CLIProxyAPI`'s can be.
    fn server_buttons(
        &self,
        machine: &MachineId,
        (entry, method): Offered<'_>,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> ServerButtons {
        let auths = &self.providers.auths;
        let local = machine.is_local()
            && auths
                .read(cx)
                .daemon(machine)
                .is_some_and(|daemon| daemon.can_setup_monitor());
        let quotas = (local && method.provider.as_deref() == Some("cliproxyapi"))
            .then(|| address_of(method))
            .flatten()
            .map(|base| {
                (
                    view.clone(),
                    base.to_owned(),
                    self.providers.monitor.is_some(),
                )
            });
        ServerButtons {
            auths: auths.clone(),
            machine: machine.clone(),
            entry: entry.clone(),
            method: method.clone(),
            quotas,
        }
    }
}

/// A provider, and one of its forms.
type Offered<'a> = (&'a ProviderEntry, &'a SetupMethod);

/// The forms that change a server already set up.
fn edits(entries: &[ProviderEntry]) -> impl Iterator<Item = Offered<'_>> {
    entries.iter().flat_map(|entry| {
        (entry.setup.methods.iter())
            .filter(|method| method.edit && provider_form::draws(method))
            .map(move |method| (entry, method))
    })
}

/// The form that changes rho provider `provider`, if it is such a server.
fn edit_of<'a>(entries: &'a [ProviderEntry], provider: &str) -> Option<Offered<'a>> {
    let reaches = |(_, method): &Offered<'_>| {
        method.provider.as_deref() == Some(provider)
            && (method.edit || address_of(method).is_some())
            && provider_form::draws(method)
    };
    entries
        .iter()
        .flat_map(|entry| {
            entry
                .setup
                .methods
                .iter()
                .map(move |method| (entry, method))
        })
        .find(reaches)
}

/// The address `method`'s form opens with.
fn address_of(method: &SetupMethod) -> Option<&str> {
    method.fields.iter().find_map(|field| match &field.input {
        SetupInput::Address { default, .. } => default.as_deref(),
        _ => None,
    })
}

/// What a connected server's row has beside Sign out.
struct ServerButtons {
    auths: Entity<Auths>,
    machine: MachineId,
    entry: ProviderEntry,
    method: SetupMethod,
    /// The address quotas can be set up for, and whether that is under way.
    quotas: Option<(WeakEntity<SettingsView>, String, bool)>,
}

impl ServerButtons {
    fn draw(&self, size: Size) -> Vec<Button> {
        let id = |what| SharedString::from(format!("providers-{}-{what}", self.method.id));
        let (auths, machine) = (self.auths.clone(), self.machine.clone());
        let (entry, method) = (self.entry.clone(), self.method.clone());
        let edit = Button::new(id("edit"))
            .outline()
            .with_size(size)
            .label("Edit…")
            .accessibility_label(method.label.clone())
            .on_click(move |_, window, cx| {
                provider_form::open(&auths, &machine, &entry, &method, window, cx);
            });
        let quotas = self.quotas.clone().map(|(view, base, busy)| {
            let machine = self.machine.clone();
            Button::new(id("quotas"))
                .outline()
                .with_size(size)
                .label("Set up quotas…")
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    let base = base.clone();
                    let _ = view.update(cx, |this, cx| {
                        this.set_up_monitor(&machine, base, window, cx);
                    });
                })
        });
        std::iter::once(edit).chain(quotas).collect()
    }
}

/// How a profile of `kind` signs in, in a few words.
fn how(kind: AuthKind) -> &'static str {
    match kind {
        AuthKind::ApiKey => "API key",
        AuthKind::Login => "Login",
        _ => "other",
    }
}

fn names_method(profile: &AuthSummary) -> bool {
    profile
        .label
        .to_lowercase()
        .contains(&how(profile.kind).to_lowercase())
}

/// Add provider: a menu of every way to connect one of `entries` that isn't
/// signed in, by name and a server of your own last, which opens its form.
/// Rho's own order, popular first, is for a setup without a search. The
/// page's search finds it by any of them.
fn add_item(
    machine: &MachineId,
    entries: &[ProviderEntry],
    profiles: &[AuthSummary],
    auths: &Entity<Auths>,
    view: WeakEntity<SettingsView>,
) -> Option<SettingItem> {
    let signed_in = |method: &SetupMethod| {
        profiles.iter().any(|profile| {
            profile.status == AuthStatus::SignedIn && method.auth.as_ref() == Some(&profile.auth)
        })
    };
    let offered: Vec<Offered<'_>> = entries
        .iter()
        .flat_map(|entry| {
            entry
                .setup
                .methods
                .iter()
                .map(move |method| (entry, method))
        })
        .filter(|(_, method)| !method.edit && provider_form::draws(method) && !signed_in(method))
        .collect();
    if offered.is_empty() {
        return None;
    }
    let keywords: Vec<SharedString> = offered
        .iter()
        .flat_map(|(entry, method)| {
            [
                entry.name.clone().into(),
                entry.id.clone().into(),
                method.label.clone().into(),
            ]
        })
        .collect();
    let mut items: Vec<_> = offered
        .iter()
        .map(|(entry, method)| {
            let label = if entry.setup.methods.len() > 1 {
                format!("{} · {}", entry.name, method.label)
            } else {
                entry.name.clone()
            };
            let choice = Choice::new(method.id.clone(), label);
            // Only adding a server has no provider yet.
            if method.provider.is_none() {
                choice.last()
            } else {
                choice
            }
        })
        .collect();
    items.sort_by_cached_key(|item| item.label.to_lowercase());
    let (target, auths) = (machine.clone(), auths.clone());
    let field = choices::field(
        "providers-add".into(),
        "Add provider".into(),
        machine,
        items,
        None,
        move |picked, window, cx| {
            let Some(Providers::Ready(entries)) = auths.read(cx).providers(&target) else {
                return;
            };
            let found = entries.iter().find_map(|entry| {
                let method = (entry.setup.methods.iter()).find(|it| it.id == picked.as_ref())?;
                Some((entry.clone(), method.clone()))
            });
            if let Some((entry, method)) = found {
                // The provider added would be hidden by what found this menu.
                let _ = view.update(cx, |this, cx| {
                    this.panel
                        .update(cx, |panel, cx| panel.set_query("", window, cx));
                });
                provider_form::open(&auths, &target, &entry, &method, window, cx);
            }
        },
    );
    Some(
        SettingItem::new("Sign in", field).keywords(
            keywords
                .into_iter()
                .chain(["add provider".into(), "available providers".into()]),
        ),
    )
}

/// What finds a profile in the page's search besides its label.
fn profile_keyword(profile: &AuthSummary) -> SharedString {
    SharedString::from(format!("{} {}", profile.provider, profile.auth))
}

/// A signed-in profile's row: that it is, Sign in again for an AWS login,
/// `edit` for a server, and Sign out, at `size`, which asks before it deletes an API key: a login is easy to redo.
fn signed_in(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    profile: &AuthSummary,
    edit: Option<&ServerButtons>,
    size: Size,
    cx: &App,
) -> gpui_kit::AnyElement {
    let busy = auths.read(cx).is_busy(machine, &profile.auth);
    // Signing out deletes a saved key, which signing in needs again.
    let asks = profile.kind == AuthKind::ApiKey;
    // It may have expired: rho can't tell.
    let again = is_aws_login(profile).then(|| {
        sign_in::login_button(ids, auths, machine, profile, cx)
            .outline()
            .with_size(size)
    });
    let (auths, machine, profile) = (auths.clone(), machine.clone(), profile.clone());
    let label = format!("Sign out of {}", profile.label);
    h_flex()
        .gap_2()
        .justify_between()
        .child(status_mark(
            format!("{ids}-signed-in").into(),
            "Signed in",
            Mark::Good,
            "Signed in",
            cx,
        ))
        .children(again)
        .children(edit.into_iter().flat_map(|edit| edit.draw(size)))
        .child(
            Button::new(SharedString::from(format!("{ids}-logout")))
                .outline()
                .with_size(size)
                .label(if asks { "Sign out…" } else { "Sign out" })
                .accessibility_label(label.clone())
                .loading(busy)
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    let (auths, machine) = (auths.clone(), machine.clone());
                    let auth = profile.auth.clone();
                    let sign_out = move |_: &mut Window, cx: &mut App| {
                        auths.update(cx, |auths, cx| auths.logout(&machine, &auth, cx));
                    };
                    if !asks {
                        sign_out(window, cx);
                        return;
                    }
                    Confirmation {
                        icon: Lucide::KeyRound,
                        stakes: Stakes::Loss,
                        title: format!("{label}?").into(),
                        consequence: "This deletes the saved API key. \
                                      You'll need the key to sign in again."
                            .into(),
                        confirm: "Sign out".into(),
                    }
                    .ask(window, cx, sign_out);
                }),
        )
        .into_any_element()
}

/// The stores the page offers: each one's value and its
/// name.
const STORES: [(CredentialStoreKind, &str, &str); 2] = [
    (CredentialStoreKind::Os, "os", "OS keyring"),
    (CredentialStoreKind::File, "file", "File"),
];
