//! A bridge machine's rows on the Machines page: its address and its token.
//! Its Rho row is in [`super::rho`].
//!
//! The token goes to the keychain as the machine is added, and never shows
//! again: a refused one, or none, reopens the box for a new pairing string
//! (or a token alone), and a keychain that is locked offers Try again. A
//! refusal the address can fix shows under it, with Trust this network
//! where `ws://` would cross a private network ([`BridgeRefusal`]).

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
use rho_ui_core::{
    BridgeAddress, BridgePaste, BridgeRefusal, KeychainError, LocalNetwork, PasteProblem,
};

use super::{bridge_machine_at, change_machine, Field, Reached, SettingsView, CONTROL_REMS};
use crate::machines::{self, DaemonAction, MachineId, MachineStatus, Machines, Reach};
use crate::settings::Settings;

/// A bridge machine's fields.
pub(super) struct BridgeFields {
    address: Entity<InputState>,
    /// Why the address typed can't be one, once applied.
    address_problem: Option<SharedString>,
    /// A new pairing string, or token alone, while the box is open.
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
                .placeholder("Pairing string")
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
            move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_token(&token_id, window, cx),
                InputEvent::Change => {
                    if let Some(fields) = this.bridge_fields(&token_id) {
                        fields.token_problem = None;
                    }
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {}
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

    /// Shows `address` in the address field, unless it already does.
    pub(super) fn show_address(
        &self,
        address: &BridgeAddress,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) {
        self.address.update(cx, |input, cx| {
            if BridgeAddress::parse(&input.value()).as_ref() != Ok(address) {
                input.set_value(address.as_str().to_owned(), window, cx);
            }
        });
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
    /// kept, then connects to it again with it: at the pairing string's
    /// address, where it has moved, unless another machine is there.
    fn save_token(&mut self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(fields) = self.bridge_fields(machine) else {
            return;
        };
        let Some(Ok(paste)) = read_paste(&fields.token, cx) else {
            return;
        };
        if fields.keeping.is_some() {
            return;
        }
        let moves_to = match &paste {
            BridgePaste::Pairing { address, .. } => match bridge_machine_at(address, cx) {
                Some(there) if there == *machine => None,
                Some(_) => {
                    fields.token_problem = Some("Another machine is at that address.".into());
                    cx.notify();
                    return;
                }
                None => Some(address.clone()),
            },
            BridgePaste::Token(_) => None,
        };
        fields.token_problem = None;
        let kept = keep_token(machine, paste.token().secret().to_owned(), cx);
        let (machine, token) = (machine.clone(), fields.token.clone());
        fields.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let kept = kept.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let ok = kept.is_ok();
                if let Some(fields) = this.bridge_fields(&machine) {
                    fields.keeping = None;
                    fields.replacing &= !ok;
                    fields.token_problem = kept.err().as_ref().map(keychain_note);
                }
                if ok {
                    token.update(cx, |input, cx| input.set_value("", window, cx));
                    match moves_to {
                        // Its new address reconnects it.
                        Some(address) => move_to(&machine, &address, cx),
                        None => {
                            machines::ask(&this.machine_list, DaemonAction::Connect(machine), cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// What `input` holds, read as a pairing string or a token alone; `None`
/// while empty.
pub(super) fn read_paste(
    input: &Entity<InputState>,
    cx: &App,
) -> Option<Result<BridgePaste, PasteProblem>> {
    let text = input.read(cx).value();
    (!text.trim().is_empty()).then(|| BridgePaste::read(&text))
}

/// What the page says of `error`, in one line.
pub(super) fn keychain_note(error: &KeychainError) -> SharedString {
    match error {
        KeychainError::Missing => "No keychain. Install gnome-keyring or KWallet.".into(),
        KeychainError::Locked => "The keychain is locked.".into(),
        KeychainError::Failed(why) => format!("The keychain failed: {why}").into(),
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

/// A bridge machine's token row, as [`TokenRow`] says.
pub(super) fn token_item(
    id: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> SettingItem {
    let row = token_row(id, fields, machines, cx);
    let id = id.clone();
    let (state, view) = (fields.token.clone(), view.clone());
    let keeping = fields.keeping.is_some();
    let name = machines.control_name("Token", &id);
    let replace_name = machines.control_name("Replace token", &id);
    let theme = cx.theme();
    let (danger, muted, success) = (theme.danger, theme.muted_foreground, theme.success);
    SettingItem::new(
        "Token",
        SettingField::render(move |options, _, _| -> AnyElement {
            let size = options.size();
            let (id, view) = (id.clone(), view.clone());
            let line = |kind: &str, text: SharedString, color| {
                div()
                    .id(SharedString::from(format!("machine-token-{kind}-{id}")))
                    .test_support()
                    .aria_label(text.clone())
                    .text_xs()
                    .text_color(color)
                    .child(text)
            };
            let row_of = |children: Vec<AnyElement>| {
                h_flex()
                    .gap_2()
                    .w(rems(CONTROL_REMS))
                    .children(children)
                    .into_any_element()
            };
            match &row {
                TokenRow::Kept => {
                    let replace =
                        Button::new(SharedString::from(format!("machine-token-replace-{id}")))
                            .outline()
                            .with_size(size)
                            .label("Replace")
                            .accessibility_label(replace_name.clone())
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| this.replace_token(&id, cx));
                            });
                    let kept = h_flex()
                        .flex_1()
                        .gap_1()
                        .text_sm()
                        .text_color(muted)
                        .child(Icon::new(Lucide::KeyRound).small().text_color(success))
                        .child("In the keychain");
                    // A browser can't reach the keychain to keep a new one.
                    let replace =
                        (!cfg!(target_family = "wasm")).then(|| replace.into_any_element());
                    row_of(
                        std::iter::once(kept.into_any_element())
                            .chain(replace)
                            .collect(),
                    )
                }
                TokenRow::Unreadable { why, retry } => {
                    let note = div()
                        .flex_1()
                        .child(line("note", why.clone(), danger))
                        .into_any_element();
                    let retry = retry.then(|| {
                        Button::new(SharedString::from(format!("machine-token-retry-{id}")))
                            .outline()
                            .with_size(size)
                            .label("Try again")
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    let connect = DaemonAction::Connect(id.clone());
                                    machines::ask(&this.machine_list, connect, cx);
                                });
                            })
                            .into_any_element()
                    });
                    row_of(std::iter::once(note).chain(retry).collect())
                }
                TokenRow::Open { moves, note } => {
                    let save_id = id.clone();
                    let save = Button::new(SharedString::from(format!("machine-token-save-{id}")))
                        .primary()
                        .with_size(size)
                        .label("Save")
                        .disabled(keeping)
                        .loading(keeping)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.save_token(&save_id, window, cx);
                            });
                        });
                    token_box(&id, &state, name.clone(), size, save)
                        .children(moves.clone().map(|moves| line("moves", moves, muted)))
                        .children(note.clone().map(|note| line("note", note, danger)))
                        .into_any_element()
                }
            }
        }),
    )
}

/// Bridge machine `id`'s box for a new pairing string or token, `state`,
/// named `name`, with `save`.
fn token_box(
    id: &MachineId,
    state: &Entity<InputState>,
    name: SharedString,
    size: gpui_kit::component::Size,
    save: Button,
) -> gpui_kit::Div {
    v_flex().gap_1().w(rems(CONTROL_REMS)).child(
        h_flex()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(state)
                        .id(SharedString::from(format!("machine-token-{id}")))
                        .aria_label(name)
                        .with_size(size)
                        .mask_toggle(),
                ),
            )
            .child(save),
    )
}

/// What a bridge machine's token row shows.
enum TokenRow {
    /// In the keychain, with Replace.
    Kept,
    /// The keychain couldn't give the token, so nothing pasted could be
    /// kept either: why, with Try again where unlocking it may help.
    Unreadable { why: SharedString, retry: bool },
    /// A box for a new pairing string or token, with Save: as the bridge
    /// refused the one kept, the keychain has none, or Replace opened it.
    Open {
        /// Where a pairing string pasted for another address moves the
        /// machine.
        moves: Option<SharedString>,
        /// Why the box is open, or why what was pasted can't be saved.
        note: Option<SharedString>,
    },
}

/// The token row of bridge machine `machine`, with `fields`.
fn token_row(
    machine: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    cx: &App,
) -> TokenRow {
    let refused: Option<SharedString> = match machines.status(machine) {
        Some(MachineStatus::Refused(BridgeRefusal::Token)) => {
            Some("The bridge refused this token.".into())
        }
        Some(MachineStatus::Refused(BridgeRefusal::NoToken)) => {
            Some("No token in the keychain.".into())
        }
        Some(MachineStatus::Refused(BridgeRefusal::Keychain(why))) => {
            return TokenRow::Unreadable {
                why: keychain_note(why),
                retry: match why {
                    KeychainError::Locked | KeychainError::Failed(_) => true,
                    KeychainError::Missing => false,
                },
            };
        }
        _ if fields.replacing => None,
        _ => return TokenRow::Kept,
    };
    let kept_address = cx
        .global::<Settings>()
        .machine(machine.as_str())
        .and_then(|machine| match &machine.reach {
            Reach::Bridge { address, .. } => Some(address),
            Reach::Ssh { .. } => None,
        });
    let pasted = read_paste(&fields.token, cx);
    let moves = match &pasted {
        Some(Ok(BridgePaste::Pairing { address, .. })) if kept_address != Some(address) => {
            // Where only the scheme or path changes, the whole address.
            let to = match kept_address {
                Some(kept) if kept.authority() == address.authority() => address.as_str(),
                _ => address.authority(),
            };
            Some(format!("Moves to {to}").into())
        }
        _ => None,
    };
    let note = match &pasted {
        Some(Err(problem)) => Some(problem.to_string().into()),
        // A token pasted answers the refusal; the keychain may still fail.
        Some(Ok(_)) => fields.token_problem.clone(),
        None => fields.token_problem.clone().or(refused),
    };
    TokenRow::Open { moves, note }
}

/// Reaches bridge machine `id` at `address`, a pairing string's, from now
/// on.
fn move_to(id: &MachineId, address: &BridgeAddress, cx: &mut App) {
    change_machine(
        id,
        |machine| matches!(&machine.reach, Reach::Bridge { address: was, .. } if was == address),
        |machine| machine.set_address(address.clone()),
        cx,
    );
}

/// Reaches bridge machine `id` at the address `typed` from now on.
///
/// # Errors
///
/// Why `typed` isn't a bridge's address.
fn set_address(id: &MachineId, typed: &str, cx: &mut App) -> Result<(), &'static str> {
    move_to(id, &BridgeAddress::parse(typed)?, cx);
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
pub(super) fn keep_token(
    id: &MachineId,
    token: String,
    cx: &App,
) -> Task<Result<(), KeychainError>> {
    let account = id.token_account();
    machines::AppKeychain::run(cx, move |keychain| keychain.set(&account, &token))
}

/// A browser keeps no token: it doesn't reach a machine over its bridge.
#[cfg(target_family = "wasm")]
pub(super) fn keep_token(_: &MachineId, _: String, _: &App) -> Task<Result<(), KeychainError>> {
    Task::ready(Err(KeychainError::Failed(
        "a browser can't reach a machine over its bridge".to_owned(),
    )))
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
