//! A bridge machine's rows on the Machines page: its address, its token
//! and, for an older rho there, its Rho row.
//!
//! The token goes to the keychain as the machine is added, and never shows
//! again: a refused one, or none, reopens the box for a new one. A refusal
//! the address can fix shows under it, with Trust this network where
//! `ws://` would cross a private network ([`BridgeRefusal`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    setting::{SettingField, SettingItem},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{token_problem, BridgeAddress, BridgeRefusal, LocalNetwork};

use super::{change_machine, Field, Reached, SettingsView, CONTROL_REMS};
use crate::machines::{self, DaemonAction, MachineId, MachineStatus, Machines, Reach, Serves};

/// A bridge machine's fields.
pub(super) struct BridgeFields {
    address: Entity<InputState>,
    /// Why the address typed can't be one, once applied.
    address_problem: Option<SharedString>,
    /// A new token, while the box is open.
    token: Entity<InputState>,
    /// The box is open for a new token, though the bridge took the one
    /// kept.
    replacing: bool,
    /// Why the keychain didn't keep the token pasted.
    token_problem: Option<SharedString>,
    /// Keeps the token pasted in the keychain.
    keeping: Option<Task<()>>,
}

impl BridgeFields {
    /// The fields of bridge machine `id`, at `address`; what they listen to
    /// joins `subscriptions`.
    pub(super) fn new(
        address: &BridgeAddress,
        id: &MachineId,
        subscriptions: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).default_value(address.as_str().to_owned()));
        let token = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Token, rho_daemon_…")
        });
        let (address_id, token_id) = (id.clone(), id.clone());
        subscriptions.push(cx.subscribe_in(
            &address,
            window,
            move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let typed = input.read(cx).value();
                    let problem = set_address(&address_id, &typed, cx).err();
                    if let Some(fields) = this.bridge_fields(&address_id) {
                        fields.address_problem = problem.map(SharedString::from);
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &token,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_token(&token_id, window, cx);
                }
            },
        ));
        Self {
            address,
            address_problem: None,
            token,
            replacing: false,
            token_problem: None,
            keeping: None,
        }
    }
}

impl SettingsView {
    /// The fields of bridge machine `machine`, if it is one on the page.
    fn bridge_fields(&mut self, machine: &MachineId) -> Option<&mut BridgeFields> {
        self.machines
            .remote
            .iter_mut()
            .find(|fields| fields.id == *machine)
            .and_then(|fields| match &mut fields.reached {
                Reached::Bridge(bridge) => Some(bridge),
                Reached::Ssh { .. } => None,
            })
    }

    /// Opens `machine`'s token box for a new token.
    pub(super) fn replace_token(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        if let Some(fields) = self.bridge_fields(machine) {
            fields.replacing = true;
        }
        cx.notify();
    }

    /// Keeps the token pasted for `machine` in the keychain, over the one
    /// kept, then connects to it again with it.
    fn save_token(&mut self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(BridgeFields {
            token,
            keeping,
            token_problem: problem,
            ..
        }) = self.bridge_fields(machine)
        else {
            return;
        };
        let pasted = token.read(cx).value().trim().to_owned();
        if pasted.is_empty() || keeping.is_some() {
            return;
        }
        if let Some(why) = token_problem(&pasted) {
            *problem = Some(why.into());
            cx.notify();
            return;
        }
        let kept = keep_token(machine, pasted, cx);
        let (machine, token) = (machine.clone(), token.clone());
        *keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let kept = kept.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let ok = kept.is_ok();
                if let Some(fields) = this.bridge_fields(&machine) {
                    fields.keeping = None;
                    fields.replacing &= !ok;
                    fields.token_problem = kept.err().map(SharedString::from);
                }
                if ok {
                    token.update(cx, |input, cx| input.set_value("", window, cx));
                    machines::ask(&this.machine_list, DaemonAction::Connect(machine), cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// A bridge machine's address, which applies on Enter or as it loses the
/// keyboard, with why it can't be one, or what the bridge or rho-ui
/// refused of it: Trust this network where that is the fix.
pub(super) fn address_item(
    id: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> SettingItem {
    let BridgeFields {
        address,
        address_problem,
        ..
    } = fields;
    let id = id.clone();
    let refused = match machines.status(&id) {
        Some(MachineStatus::Refused(refusal)) => Some(refusal.clone()),
        _ => None,
    };
    let note: Option<SharedString> = address_problem.clone().or_else(|| match &refused {
        Some(BridgeRefusal::Host { name }) => {
            Some(format!("The bridge refused the name {name}.").into())
        }
        Some(BridgeRefusal::Untrusted {
            network: Some(_), ..
        }) => Some("ws:// is unencrypted on this network.".into()),
        Some(BridgeRefusal::Untrusted { network: None, .. }) => {
            Some("ws:// is unencrypted here. Use wss://.".into())
        }
        Some(BridgeRefusal::Cleartext { .. }) => Some("A public address needs wss://.".into()),
        _ => None,
    });
    let untrusted = match refused {
        Some(BridgeRefusal::Untrusted { network, .. }) => network,
        _ => None,
    };
    let (state, view) = (address.clone(), view.clone());
    let input_id = SharedString::from(format!("{}-{id}", Field::Address.id()));
    let name = machines.control_name(Field::Address.title(), &id);
    let danger = cx.theme().danger;
    SettingItem::new(
        Field::Address.title(),
        SettingField::render(move |options, _, _| {
            let trust = untrusted.clone().map(|network| {
                let (id, view) = (id.clone(), view.clone());
                Button::new(SharedString::from(format!("machine-trust-{id}")))
                    .outline()
                    .with_size(options.size())
                    .label("Trust this network")
                    .on_click(move |_, _, cx| {
                        trust_network(&id, &network, cx);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
            });
            v_flex()
                .gap_1()
                .w(rems(CONTROL_REMS))
                .child(
                    Input::new(&state)
                        .id(input_id.clone())
                        .aria_label(name.clone())
                        .with_size(options.size()),
                )
                .children(note.clone().map(|note| {
                    div()
                        .id(SharedString::from(format!("machine-address-note-{id}")))
                        .test_support()
                        .aria_label(note.clone())
                        .text_xs()
                        .text_color(danger)
                        .child(note)
                }))
                .children(trust)
        }),
    )
}

/// A bridge machine's token, which never shows again once kept: In the
/// keychain, with Replace. A box for a new one, with Save, while the
/// bridge refuses the one kept, the keychain has none, or Replace opened
/// it, with why.
pub(super) fn token_item(
    id: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> SettingItem {
    let BridgeFields {
        token,
        replacing,
        token_problem,
        keeping,
        ..
    } = fields;
    let id = id.clone();
    let refused = token_refused(&id, machines);
    let note = token_problem.clone().or(refused);
    let open = *replacing || note.is_some();
    let keeping = keeping.is_some();
    let (state, view) = (token.clone(), view.clone());
    let name = machines.control_name("Token", &id);
    let replace_name = machines.control_name("Replace token", &id);
    let theme = cx.theme();
    let (danger, muted, success) = (theme.danger, theme.muted_foreground, theme.success);
    SettingItem::new(
        "Token",
        SettingField::render(move |options, _, _| -> AnyElement {
            let size = options.size();
            let (id, view) = (id.clone(), view.clone());
            if !open {
                let replace =
                    Button::new(SharedString::from(format!("machine-token-replace-{id}")))
                        .outline()
                        .with_size(size)
                        .label("Replace")
                        .accessibility_label(replace_name.clone())
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.replace_token(&id, cx));
                        });
                return h_flex()
                    .gap_2()
                    .w(rems(CONTROL_REMS))
                    .child(
                        h_flex()
                            .flex_1()
                            .gap_1()
                            .text_sm()
                            .text_color(muted)
                            .child(Icon::new(Lucide::KeyRound).small().text_color(success))
                            .child("In the keychain"),
                    )
                    .child(replace)
                    .into_any_element();
            }
            let (save_id, save_view) = (id.clone(), view);
            v_flex()
                .gap_1()
                .w(rems(CONTROL_REMS))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&state)
                                    .id(SharedString::from(format!("machine-token-{id}")))
                                    .aria_label(name.clone())
                                    .with_size(size)
                                    .mask_toggle(),
                            ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("machine-token-save-{id}")))
                                .primary()
                                .with_size(size)
                                .label("Save")
                                .disabled(keeping)
                                .loading(keeping)
                                .on_click(move |_, window, cx| {
                                    let _ = save_view.update(cx, |this, cx| {
                                        this.save_token(&save_id, window, cx);
                                    });
                                }),
                        ),
                )
                .children(note.clone().map(|note| {
                    div()
                        .id(SharedString::from(format!("machine-token-note-{id}")))
                        .test_support()
                        .aria_label(note.clone())
                        .text_xs()
                        .text_color(danger)
                        .child(note)
                }))
                .into_any_element()
        }),
    )
}

/// Why the bridge refused `machine` over its token, or the keychain kept
/// none: what opens its token box.
fn token_refused(machine: &MachineId, machines: &Machines) -> Option<SharedString> {
    match machines.status(machine)? {
        MachineStatus::Refused(BridgeRefusal::Token) => {
            Some("The bridge refused this token.".into())
        }
        MachineStatus::Refused(BridgeRefusal::NoToken) => Some("No token in the keychain.".into()),
        MachineStatus::Refused(BridgeRefusal::Keychain(why)) => Some(why.to_string().into()),
        _ => None,
    }
}

/// The Rho row of a bridge machine whose daemon, connected, serves none of
/// the host calls its files, diffs, folders and pull requests need.
pub(super) fn older_rho(machine: &MachineId, machines: &Machines) -> Option<SettingItem> {
    let Some(MachineStatus::Ready {
        version,
        serves: Serves::SessionsOnly,
        ..
    }) = machines.status(machine)
    else {
        return None;
    };
    let shown = format!("{version}, sessions only");
    let id = SharedString::from(format!("machine-rho-{machine}-sessions-only"));
    Some(SettingItem::new(
        "Rho",
        SettingField::render(move |_, _, cx| {
            let muted = cx.theme().muted_foreground;
            h_flex()
                .id(id.clone())
                .test_support()
                .aria_label(shown.clone())
                .gap_1()
                .text_sm()
                .text_color(muted)
                .child(Icon::new(Lucide::TriangleAlert).small().text_color(muted))
                .child(shown.clone())
        }),
    ))
}

/// Reaches bridge machine `id` at the address `typed` from now on.
///
/// # Errors
///
/// Why `typed` isn't a bridge's address.
fn set_address(id: &MachineId, typed: &str, cx: &mut App) -> Result<(), &'static str> {
    let address = BridgeAddress::parse(typed)?;
    change_machine(
        id,
        |machine| matches!(&machine.reach, Reach::Bridge { address: was, .. } if *was == address),
        |machine| machine.set_address(address.clone()),
        cx,
    );
    Ok(())
}

/// The user trusts `network`, the private network bridge machine `id`'s
/// `ws://` crosses now: rho-ui sends it the token there, and connects
/// again. On another network, it asks again.
fn trust_network(id: &MachineId, network: &LocalNetwork, cx: &mut App) {
    change_machine(
        id,
        |machine| matches!(&machine.reach, Reach::Bridge { trusted, .. } if trusted.contains(network)),
        |machine| {
            if let Reach::Bridge { trusted, .. } = &mut machine.reach {
                trusted.push(network.clone());
            }
        },
        cx,
    );
}

/// Keeps `token` as bridge machine `id`'s in the keychain, off the UI
/// thread. Fails with why, for the user.
#[cfg(not(target_family = "wasm"))]
pub(super) fn keep_token(id: &MachineId, token: String, cx: &App) -> Task<Result<(), String>> {
    let account = id.token_account();
    machines::AppKeychain::run(cx, move |keychain| {
        keychain
            .set(&account, &token)
            .map_err(|error| error.to_string())
    })
}

/// A browser keeps no token: it doesn't reach a machine over its bridge.
#[cfg(target_family = "wasm")]
pub(super) fn keep_token(_: &MachineId, _: String, _: &App) -> Task<Result<(), String>> {
    Task::ready(Err(
        "A browser can't reach a machine over its bridge".to_owned()
    ))
}

/// Forgets bridge machine `id`'s token, as it leaves the settings.
#[cfg(not(target_family = "wasm"))]
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
pub(super) fn forget_token(id: &MachineId, cx: &App) {
    let account = id.token_account();
    machines::AppKeychain::run(cx, move |keychain| {
        if let Err(error) = keychain.delete(&account) {
            eprintln!("rho-ui: couldn't remove {account} from the keychain: {error}");
        }
    })
    .detach();
}

/// A browser keeps no token.
#[cfg(target_family = "wasm")]
pub(super) fn forget_token(_: &MachineId, _: &App) {}
