//! The Providers page: Add provider and any sign-ins in progress, then
//! the profiles already connected to this machine's Rho, each with Sign out.
//! One picked there joins the list to be signed in (see
//! [`crate::sign_in`]), and leaves it again if removed first; a profile
//! signed out goes back to the menu. Below, Refresh models fetches the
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

pub(crate) mod wizard;

use std::collections::BTreeMap;

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, InputState},
    setting::{SettingField, SettingItem},
    v_flex, Disableable as _, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, AppContext as _, Axis, Context, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription, WeakEntity,
    Window,
};
use rho_ui_core::{
    is_aws_login, AuthKind, AuthStatus, AuthSummary, CredentialStoreKind, CredentialStoreStatus,
    Daemon, StoreSelectedBy,
};

use super::{
    outdated_item, reverting,
    rho::choices::{self, Choice},
    status_mark, unreachable_section, value, Mark, SettingsView, Tone, CONTROL_REMS,
};
use crate::{
    auths::{Auths, Login, Profiles},
    bedrock_form::{asks_region, BedrockForm, FormState},
    confirm::{Confirmation, Stakes},
    design::space,
    machines::{MachineId, Machines},
    model_refresh::ModelRefresh,
    sign_in,
};

/// The page's own state: the profiles being added.
pub(super) struct ProvidersFields {
    /// Every machine's sign-ins, which Tools → MCP signs servers in with
    /// too.
    pub(super) auths: Entity<Auths>,
    adding: BTreeMap<MachineId, Vec<Adding>>,
    /// The refreshes of each machine's model lists made here.
    model_refreshes: BTreeMap<MachineId, ModelRefresh>,
    quota: Option<limits::Quota>,

    wizard: Option<wizard::Wizard>,
    load: Option<wizard::Load>,
    _subscriptions: [Subscription; 3],
}

/// A signed-out profile listed to be signed in: one picked from Add
/// provider, or with a login under way. It stays until it is signed in or
/// removed.
struct Adding {
    auth: String,
    draft: Option<Draft>,
}

struct Draft {
    daemon: Daemon,
    provider: String,
    kind: AuthKind,
    input: InputDraft,
}

enum InputDraft {
    Key(KeyInput),
    Bedrock(Entity<FormState>),
}

/// The key box of one API-key profile.
struct KeyInput {
    state: Entity<InputState>,
    _subscription: Subscription,
}

impl KeyInput {
    /// A key box for `auth` on `machine`, which Enter saves.
    fn new(
        machine: &MachineId,
        profile: &AuthSummary,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let state = sign_in::key_box("API key", window, cx);
        let (saved_machine, saved_auth) = (machine.clone(), profile.auth.clone());
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, key, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let auths = this.providers.auths.clone();
                    // The row's Save, greyed while empty or busy, says why.
                    let _ = sign_in::save_key(
                        &auths,
                        &saved_machine,
                        &saved_auth,
                        key,
                        None,
                        window,
                        cx,
                    );
                }
            },
        );
        Self {
            state,
            _subscription: subscription,
        }
    }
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
            adding: BTreeMap::new(),
            model_refreshes: BTreeMap::new(),
            quota: None,

            wizard: None,
            load: None,
            _subscriptions: subscriptions,
        }
    }
}

impl SettingsView {
    /// Keeps the profiles being added those of `machine` that are still
    /// signed out, with any whose login is under way, as one started from
    /// a session is.
    fn sync_adding(&mut self, machine: &MachineId, cx: &App) {
        let fields = &mut self.providers;
        let auths = fields.auths.read(cx);
        // A draft belongs to one profile on one connection. Never offer it
        // to a replacement machine that inherited the same sidebar name.
        fields.adding.retain(|id, rows| {
            let Some(daemon) = auths.daemon(id) else {
                return false;
            };
            if matches!(auths.profiles(id), Some(Profiles::Ready(_))) {
                rows.retain(|row| {
                    auths.profile(id, &row.auth).is_some_and(|profile| {
                        profile.status != AuthStatus::SignedIn
                            && row.draft.as_ref().is_none_or(|draft| {
                                draft.daemon.is_same_connection(&daemon)
                                    && draft.provider == profile.provider
                                    && draft.kind == profile.kind
                                    && asks_region(profile)
                                        == matches!(draft.input, InputDraft::Bedrock(_))
                            })
                    })
                });
            }
            !rows.is_empty()
        });
        if let Some(auth) = auths.login(machine).and_then(Login::auth) {
            let rows = fields.adding.entry(machine.clone()).or_default();
            if !rows.iter().any(|adding| adding.auth == auth)
                && auths
                    .profile(machine, auth)
                    .is_some_and(|p| p.status != AuthStatus::SignedIn)
            {
                rows.push(Adding {
                    auth: auth.to_owned(),
                    draft: None,
                });
            }
        }
    }

    /// Lists `profile` of `machine`, picked from Add provider, to be signed
    /// in: an API key's box takes the keyboard, and a login starts, unless it
    /// asks for a region first.
    fn add_provider(
        &mut self,
        machine: &MachineId,
        profile: &AuthSummary,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let draft = if asks_region(profile) || profile.kind == AuthKind::ApiKey {
            let auths = &self.providers.auths;
            let Some(daemon) = auths.read(cx).daemon(machine) else {
                return;
            };
            let input = if asks_region(profile) {
                InputDraft::Bedrock(
                    cx.new(|cx| BedrockForm::state(auths, machine, profile, window, cx)),
                )
            } else {
                let key = KeyInput::new(machine, profile, window, cx);
                key.state.update(cx, |input, cx| input.focus(window, cx));
                InputDraft::Key(key)
            };
            Some(Draft {
                daemon,
                provider: profile.provider.clone(),
                kind: profile.kind,
                input,
            })
        } else {
            self.providers.auths.update(cx, |auths, cx| {
                auths.login_to(machine, &profile.auth, None, cx);
            });
            None
        };
        self.providers
            .adding
            .entry(machine.clone())
            .or_default()
            .push(Adding {
                auth: profile.auth.clone(),
                draft,
            });
        cx.notify();
    }

    /// Takes `auth`, not signed in after all, back off the list, with what
    /// came of its last try.
    fn remove_provider(&mut self, machine: &MachineId, auth: &str, cx: &mut Context<'_, Self>) {
        if let Some(rows) = self.providers.adding.get_mut(machine) {
            rows.retain(|adding| adding.auth != auth);
        }
        self.providers
            .auths
            .update(cx, |auths, cx| auths.dismiss(machine, auth, cx));
        cx.notify();
    }

    /// Reconcile requests even when All machines replaces the provider page.
    pub(super) fn sync_providers(&mut self, cx: &mut Context<'_, Self>) {
        let machine = self.machine(cx);
        self.sync_quota(&machine, cx);
        self.sync_wizard(&machine, cx);
        self.sync_adding(&machine, cx);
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

        let wizard = self.providers.wizard.as_ref();

        let loading = self
            .providers
            .load
            .as_ref()
            .is_some_and(wizard::Load::reading);
        let profiles = profiles
            .iter()
            .filter(|profile| (!loading && wizard.is_none()) || profile.provider != "cliproxyapi");
        let adding = self
            .providers
            .adding
            .get(&machine)
            .map_or(&[][..], Vec::as_slice);
        let is_adding = |profile: &AuthSummary| adding.iter().any(|a| a.auth == profile.auth);
        let offered: Vec<AuthSummary> = profiles
            .clone()
            .filter(|profile| profile.status != AuthStatus::SignedIn && !is_adding(profile))
            .filter(|profile| matches!(profile.kind, AuthKind::ApiKey | AuthKind::Login))
            .cloned()
            .collect();
        let mut setup = Vec::new();
        setup.extend(add_item(&machine, offered, view.clone(), wizard));
        // Newest first, directly below the picker that focused its input.
        setup.extend(adding.iter().rev().filter_map(|adding| {
            let profile = profiles
                .clone()
                .find(|profile| profile.auth == adding.auth)?;
            Some(self.profile_item(&machine, profile, &view, cx))
        }));

        let editor = wizard.and_then(|w| w.section(&view));
        let connected: Vec<_> = wizard
            .and_then(|w| w.connected(&view, auths))
            .into_iter()
            .chain(
                profiles
                    .filter(|profile| profile.status == AuthStatus::SignedIn)
                    .map(|profile| self.profile_item(&machine, profile, &view, cx)),
            )
            .collect();
        if setup.is_empty() && connected.is_empty() && editor.is_none() {
            page = page.group(status(format!("Rho on {label} has no providers.")));
        }
        page = page.groups(editor);
        if !connected.is_empty() {
            page = page.group(Section::named("Connected").items(connected));
        }
        if !setup.is_empty() {
            page = page.group(Section::new().items(setup));
        }

        let store = auths
            .store(&machine)
            .map(|store| self.store_item(&machine, store, window, cx));
        let store = Section::new().items(store);
        page = page
            .groups(quota)
            .group(store.when(self.is_reading_proxy(), Section::reading));
        if let Some(load) = &self.providers.load {
            if let Some(problem) = load.problem {
                let text = format!("CLIProxyAPI: {}", problem.words());
                page = page.group(match problem {
                    wizard::Problem::OlderRho => {
                        Section::new().item(outdated_item("proxy-too-old", text, &machine))
                    }
                    wizard::Problem::Said(_) => status(text),
                });
            }
        }
        page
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
        let changeable = !self.providers.auths.read(cx).changing_profile(machine)
            && matches!(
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
                let choices = STORES.map(|(_, value, name)| Choice {
                    value: value.into(),
                    label: name.into(),
                });
                let layout = choices::layout(&choices, window, cx);
                if layout == choices::Layout::Stacked {
                    axis = Axis::Vertical;
                }
                let auths = self.providers.auths.clone();
                let target = machine.clone();

                let view = cx.entity().downgrade();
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

                        let _ = view.update(cx, |this, _| {
                            if let Some(wizard) = &mut this.providers.wizard {
                                wizard.review_store();
                            }
                        });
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

    fn profile_inputs(
        &self,
        machine: &MachineId,
        profile: &AuthSummary,
    ) -> (Option<Entity<InputState>>, Option<Entity<FormState>>) {
        let draft = self
            .providers
            .adding
            .get(machine)
            .into_iter()
            .flatten()
            .find(|adding| adding.auth == profile.auth)
            .and_then(|adding| adding.draft.as_ref());
        match draft.map(|draft| &draft.input) {
            Some(InputDraft::Key(key)) => (Some(key.state.clone()), None),
            Some(InputDraft::Bedrock(form)) => (None, Some(form.clone())),
            None => (None, None),
        }
    }

    /// One listed profile: its label, provider and how it signs in, with
    /// Sign out once signed in, else the controls that sign it in and a
    /// button that takes it off the list. A login under way takes the
    /// row's whole width, for its page and code.
    fn profile_item(
        &self,
        machine: &MachineId,
        profile: &AuthSummary,
        view: &WeakEntity<Self>,
        cx: &App,
    ) -> SettingItem {
        let auths = &self.providers.auths;
        let ids = format!("providers-{}", profile.auth);
        let state = auths.read(cx);
        let note = state.note(machine, &profile.auth).cloned();
        let logging_in = state
            .login(machine)
            .is_some_and(|login| login.auth() == Some(profile.auth.as_str()));
        let action = if profile.status == AuthStatus::SignedIn {
            "sign out"
        } else {
            "sign in"
        };
        let keyword = profile_keyword(profile);
        let description = if names_method(profile) {
            profile.provider.clone()
        } else {
            format!("{} · {}", profile.provider, how(profile.kind))
        };
        let title = SharedString::from(profile.label.clone());
        let (key, bedrock) = self.profile_inputs(machine, profile);
        let full_width = logging_in || key.is_some() || asks_region(profile);
        // Sign in again beside Sign out takes more.
        let width = if is_aws_login(profile) {
            CONTROL_REMS + 4.
        } else {
            CONTROL_REMS
        };
        let (auths, machine, profile, view) = (
            auths.clone(),
            machine.clone(),
            profile.clone(),
            view.clone(),
        );
        let field = SettingField::render(move |options, _, cx| {
            let size = options.size();
            let controls = if profile.status == AuthStatus::SignedIn && !logging_in {
                signed_in(&ids, &auths, &machine, &profile, size, cx)
            } else {
                let controls = if let Some(state) = &bedrock {
                    BedrockForm {
                        ids: ids.clone().into(),
                        auths: auths.clone(),
                        machine: machine.clone(),
                        profile: profile.clone(),
                        size,
                    }
                    .controls(state, cx)
                } else {
                    sign_in::controls(&ids, &auths, &machine, &profile, key.as_ref(), size, cx)
                };
                let controls = match &key {
                    Some(key) => reverting(key, |_| SharedString::default(), controls),
                    None => div().child(controls),
                };
                // Cancel ends a login; only then can the row go.
                let remove = (!logging_in).then(|| {
                    let busy = auths.read(cx).is_busy(&machine, &profile.auth);
                    let (view, machine, auth) =
                        (view.clone(), machine.clone(), profile.auth.clone());
                    Button::new(SharedString::from(format!("{ids}-remove")))
                        .ghost()
                        .with_size(size)
                        .icon(Lucide::Close)
                        .tooltip("Remove from list")
                        .accessibility_label("Remove")
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.remove_provider(&machine, &auth, cx);
                            });
                        })
                });
                h_flex()
                    .gap(space::SIBLING)
                    // Beside the boxes, not between them and their names.
                    .when(asks_region(&profile), gpui_kit::Styled::items_end)
                    .child(controls.flex_1().min_w_0())
                    .children(remove)
                    .into_any_element()
            };
            v_flex()
                .id(SharedString::from(ids.clone()))
                .test_support()
                .gap_1()
                .when(!full_width, |this| this.w(rems(width)).max_w_full())
                .child(controls)
                .when_some(note.as_ref(), |this, note| {
                    this.child(sign_in::note_line(&ids, note, cx))
                })
        });
        let item = SettingItem::new(title, field)
            .description(description)
            .keywords([keyword, "sign-ins".into(), action.into()]);
        if full_width {
            item.layout(Axis::Vertical)
        } else {
            item
        }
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

/// Add provider: a menu of `offered`, the profiles of `machine` neither
/// signed in nor being added, accounts first, then API keys. The page's
/// search finds it by any of them.
fn add_item(
    machine: &MachineId,
    mut offered: Vec<AuthSummary>,
    view: WeakEntity<SettingsView>,
    wizard: Option<&wizard::Wizard>,
) -> Option<SettingItem> {
    let keywords: Vec<_> = offered
        .iter()
        .flat_map(|profile| [profile_keyword(profile), profile.label.clone().into()])
        .collect();

    offered.sort_by_key(|profile| profile.kind != AuthKind::Login);
    let items: Vec<_> = offered
        .into_iter()
        .map(|profile| Choice {
            label: if names_method(&profile) {
                profile.label.into()
            } else {
                format!("{} · {}", profile.label, how(profile.kind)).into()
            },
            value: profile.auth.into(),
        })
        .collect();

    let (items, keywords, open) = wizard::offer(wizard, items, keywords, &view);
    if items.is_empty() {
        return None;
    }
    let target = machine.clone();
    let field = choices::field(
        "providers-add".into(),
        "Add provider".into(),
        machine,
        items,
        None,
        move |auth, window, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(open) = &open {
                    if open.pick(auth, this, window, cx) {
                        return;
                    }
                }
                let profile = this
                    .providers
                    .auths
                    .read(cx)
                    .profile(&target, auth)
                    .cloned();
                if let Some(profile) = profile.filter(|p| p.status != AuthStatus::SignedIn) {
                    this.panel
                        .update(cx, |panel, cx| panel.set_query("", window, cx));
                    this.add_provider(&target, &profile, window, cx);
                }
            });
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
/// and Sign out, at `size`, which asks before it deletes an API key: a login is easy to redo.
fn signed_in(
    ids: &str,
    auths: &Entity<Auths>,
    machine: &MachineId,
    profile: &AuthSummary,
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
