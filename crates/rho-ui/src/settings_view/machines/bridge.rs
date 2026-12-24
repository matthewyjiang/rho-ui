//! A bridge machine's rows in the Machines page's inspector: its address
//! and its token. Its Rho row is in [`super::rho`].
//!
//! The token goes to the keychain as the machine is added, and never shows
//! again: a refused one, or none, reopens the box for a new pairing string
//! (or a token alone), and a keychain that is locked offers Retry. A
//! refusal the address can fix shows under it, with Trust this network
//! where `ws://` would cross a private network ([`BridgeRefusal`]).
//!
//! A pairing string of rho 3.12's one-time code ([`BridgePaste::Code`])
//! is redeemed on the bridge for this device's own token ([`token_of`]),
//! which is then kept as a pasted one is.
//!
//! In a browser, the page's server does all of this with the code a person
//! pastes, and keeps the token ([`PageServer`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{
    server::{
        wire::{LinkedAsk, LinkedProblem},
        LinkedError,
    },
    BridgeAddress, BridgePaste, BridgeRefusal, BridgeToken, KeychainError, LocalNetwork,
    PairingCode,
};

use super::rows::Row;
use super::{change_machine, list, Field, Reached, SettingsView, CONTROL_REMS};
use crate::code_spans;
use crate::keys::in_page;
use crate::machines::{
    self, keychain_note, keychain_server, local_label, no_token, token, DaemonAction, MachineId,
    MachineStatus, Machines, PageServer, Reach,
};
use crate::settings::Settings;
use crate::sign_in::key_box;
use crate::web_gaps::Gap;

/// A bridge machine's fields.
pub(super) struct BridgeFields {
    address: Entity<InputState>,
    /// Where the settings said the machine is when the field last took that
    /// over.
    followed: BridgeAddress,
    /// Why the address typed can't be one, once applied.
    address_problem: Option<SharedString>,
    /// Why a page's server didn't trust this network. It stands while that
    /// is the network in the way.
    trust_problem: Option<(LocalNetwork, SharedString)>,
    /// A new pairing string, or token alone, while the box is open.
    token: Entity<InputState>,
    /// The box is open for a new token, though the bridge took the one
    /// kept.
    replacing: bool,
    /// Why the keychain didn't keep the token pasted, or the code pasted
    /// got none.
    token_problem: Option<Note>,
    /// A code's token the keychain didn't keep.
    unkept: Unkept,
    /// Redeems the code pasted, then keeps the token in the keychain.
    keeping: Option<Task<()>>,
}

/// A one-time code redeemed whose token the keychain didn't keep, as while
/// it was locked. The bridge spent the code, so trying again keeps this
/// token rather than redeeming the code again ([`pair_and_keep`]).
#[derive(Clone, Default)]
pub(super) struct Unkept(Option<Box<(BridgeAddress, PairingCode, BridgeToken)>>);

impl Unkept {
    pub(super) fn redeemed(paste: &BridgePaste, token: BridgeToken) -> Self {
        match paste {
            BridgePaste::Code { address, code, .. } => {
                Self(Some(Box::new((address.clone(), code.clone(), token))))
            }
            _ => Self::default(),
        }
    }

    /// The token `code` got, if the keychain didn't keep it.
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a page's server redeems its codes")
    )]
    fn token(&self, address: &BridgeAddress, code: &PairingCode) -> Option<BridgeToken> {
        self.0
            .as_deref()
            .filter(|(at, unkept, _)| at == address && unkept == code)
            .map(|(_, _, token)| token.clone())
    }
}

/// One line under a bridge's paste field, with the network to offer trust
/// in where a code's `ws://` would cross an untrusted one.
#[derive(Clone, Debug)]
pub(super) struct Note {
    pub(super) text: SharedString,
    pub(super) untrusted: Option<LocalNetwork>,
    pub(super) new_code: bool,
}

impl Note {
    /// `text`, with nothing to trust.
    pub(super) fn says(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            untrusted: None,
            new_code: false,
        }
    }
}

/// What came of [`pair_and_keep`]: why the token isn't kept, if it isn't,
/// and the code's token the keychain didn't keep, for the next try.
pub(super) struct Paired {
    pub(super) note: Option<Note>,
    pub(super) unkept: Unkept,
}

/// Gets `paste`'s token, redeeming its code ([`token_of`]) unless `unkept`
/// holds the code's token, then keeps it in the keychain for bridge machine
/// `id` at `address`.
pub(super) fn pair_and_keep(
    id: &MachineId,
    address: &BridgeAddress,
    paste: &BridgePaste,
    trusted: Vec<LocalNetwork>,
    unkept: &Unkept,
    cx: &App,
) -> Task<Paired> {
    let token = token_of(paste, trusted, unkept, cx);
    let (id, address, before) = (id.clone(), address.clone(), unkept.clone());
    let paste = paste.clone();
    cx.spawn(async move |cx| {
        let token = match token.await {
            Ok(token) => token,
            Err(note) => {
                return Paired {
                    note: Some(note),
                    unkept: before,
                };
            }
        };
        let kept = cx
            .update(|cx| token::keep(&id, &address, token.secret().to_owned(), cx))
            .await;
        match kept {
            Ok(()) => Paired {
                note: None,
                unkept: Unkept::default(),
            },
            Err(why) => Paired {
                note: Some(Note::says(keychain_note(&why, None))),
                unkept: Unkept::redeemed(&paste, token),
            },
        }
    })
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
        let followed = address.clone();
        let address = token::typed(id, cx).unwrap_or(address).clone();
        let address =
            cx.new(|cx| InputState::new(window, cx).default_value(address.as_str().to_owned()));
        let token = key_box(
            if in_page(cx) {
                "Pairing code"
            } else {
                "Pairing string"
            },
            window,
            cx,
        );
        let (address_id, token_id) = (id.clone(), id.clone());
        subscriptions.push(cx.subscribe_in(
            &address,
            window,
            move |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    let typed = input.read(cx).value();
                    this.set_address(&address_id, &typed, cx);
                }
                // Save may wait for it.
                InputEvent::Change => cx.notify(),
                InputEvent::Focus => {}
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
            followed,
            address_problem: None,
            trust_problem: None,
            token,
            replacing: false,
            token_problem: None,
            unkept: Unkept::default(),
            keeping: None,
        }
    }

    /// Whether the address or the token of bridge machine `id`, whose fields
    /// these are, is being changed: one change at a time.
    fn changing(&self, id: &MachineId, cx: &App) -> bool {
        self.keeping.is_some() || token::is_moving(id, cx)
    }

    /// The address `paste` is for: its own, or a token alone's, the one that
    /// the address field holds, if it does, though the machine isn't there yet.
    fn is_for(&self, paste: &BridgePaste, cx: &App) -> Option<BridgeAddress> {
        let shown = || BridgeAddress::parse(&self.address.read(cx).value()).ok();
        paste.address().cloned().or_else(shown)
    }

    /// Whether what the token box holds can't be saved yet: something else is
    /// changing, or no address says what it is for.
    fn save_waits(&self, id: &MachineId, cx: &App) -> bool {
        let paste = read_paste(&self.token, cx).and_then(Result::ok);
        self.changing(id, cx) || paste.is_some_and(|paste| self.is_for(&paste, cx).is_none())
    }

    /// Shows `there`, where the settings say the machine is, if that is news.
    /// Else what the user typed stays, whatever other setting changed.
    pub(super) fn follow(
        &mut self,
        there: &BridgeAddress,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) {
        if self.followed != *there {
            self.show_address(there, window, cx);
        }
    }

    /// Shows `there`, where the machine is, in place of what the user typed.
    fn show_address(
        &mut self,
        there: &BridgeAddress,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) {
        self.followed = there.clone();
        self.address_problem = None;
        self.address.update(cx, |input, cx| {
            if BridgeAddress::parse(&input.value()).as_ref() != Ok(there) {
                input.set_value(there.as_str().to_owned(), window, cx);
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
                Reached::Bridge(bridge) => Some(bridge.as_mut()),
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

    /// Puts `machine`'s token box away with what was pasted in it: the
    /// token kept stays.
    fn cancel_token(
        &mut self,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(fields) = self.bridge_fields(machine) else {
            return;
        };
        fields.replacing = false;
        fields.token_problem = None;
        let input = fields.token.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Reaches bridge machine `id` at the address `typed` from now on, with
    /// the token it has. It stays where it is if `typed` isn't a bridge's
    /// address, or the keychain doesn't keep the token for it, and the field
    /// says why.
    fn set_address(&mut self, id: &MachineId, typed: &str, cx: &mut Context<'_, Self>) {
        let (parsed, there) = (BridgeAddress::parse(typed), reached_at(id, cx));
        let Some((fields, (there, _))) = self.bridge_fields(id).zip(there) else {
            return;
        };
        // The field is read-only then, but still applies as it loses the
        // keyboard.
        if fields.changing(id, cx) {
            return;
        }
        fields.address_problem = parsed.as_ref().err().map(|why| (*why).into());
        match parsed {
            Ok(address) if address != there => token::move_to(id, address, cx),
            _ => token::stay(id, cx),
        }
        cx.notify();
    }

    /// Keeps the token pasted for `machine` in the keychain, in place of the
    /// one kept, then connects to it again with it, at the address it is for
    /// ([`BridgeFields::is_for`]), where the machine has moved. A pairing
    /// string's can't be another machine's. A code is redeemed for the token
    /// first, at that address, crossing the networks the machine trusts.
    fn save_token(&mut self, machine: &MachineId, window: &mut Window, cx: &mut Context<'_, Self>) {
        if in_page(cx) {
            return self.renew_on_server(machine, None, window, cx);
        }
        let Some((there, trusted)) = reached_at(machine, cx) else {
            return;
        };
        let Some(fields) = self.bridge_fields(machine) else {
            return;
        };
        let Some(Ok(paste)) = read_paste(&fields.token, cx) else {
            return;
        };
        if fields.save_waits(machine, cx) {
            return;
        }
        let Some(address) = fields.is_for(&paste, cx) else {
            return;
        };
        let other = cx.global::<Settings>().bridge_machine_at(&address);
        if paste.address().is_some() && other.is_some_and(|other| other != *machine) {
            fields.token_problem = Some(Note::says("Another machine is at that address."));
            cx.notify();
            return;
        }
        fields.token_problem = None;
        let paired = pair_and_keep(machine, &address, &paste, trusted, &fields.unkept, cx);
        let (machine, input) = (machine.clone(), fields.token.clone());
        fields.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let Paired { note, unkept } = paired.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let ok = note.is_none();
                if let Some(fields) = this.bridge_fields(&machine) {
                    fields.keeping = None;
                    fields.replacing &= !ok;
                    fields.token_problem = note;
                    fields.unkept = unkept;
                }
                if ok {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                    token::stay(&machine, cx);
                    if address == there {
                        if let Some(fields) = this.bridge_fields(&machine) {
                            fields.show_address(&there, window, cx);
                        }
                        machines::ask(&this.machine_list, DaemonAction::Connect(machine), cx);
                    } else {
                        // Its new address reconnects it.
                        token::switch(&machine, &address, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// [`Self::save_token`] in a page, whose server redeems the code pasted
    /// for `machine` and keeps its token, with `ws://` crossing `trust` too.
    fn renew_on_server(
        &mut self,
        machine: &MachineId,
        trust: Option<LocalNetwork>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(fields) = self.bridge_fields(machine) else {
            return;
        };
        let Some(Ok(paste)) = read_paste(&fields.token, cx) else {
            return;
        };
        if fields.keeping.is_some() {
            return;
        }
        if !matches!(paste, BridgePaste::Code { .. }) {
            fields.token_problem = Some(problem_note(&LinkedProblem::NotACode, None));
            cx.notify();
            return;
        }
        let ask = LinkedAsk::Renew {
            id: machine.clone(),
            pairing: fields.token.read(cx).value().to_string(),
            trust,
        };
        let Some(asked) = PageServer::ask(ask, cx) else {
            return;
        };
        fields.token_problem = None;
        let (machine, input) = (machine.clone(), fields.token.clone());
        fields.keeping = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let note = answer.as_ref().err().map(|why| match why {
                    LinkedError::Problem(LinkedProblem::Duplicate) => {
                        Note::says("Another machine is at that address.")
                    }
                    why => linked_note(why, cx),
                });
                let ok = note.is_none();
                if let Some(fields) = this.bridge_fields(&machine) {
                    fields.keeping = None;
                    fields.replacing &= !ok;
                    fields.token_problem = note;
                }
                if ok {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                    machines::ask(&this.machine_list, DaemonAction::Connect(machine), cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The user trusts `network`, which `machine`'s `ws://` crosses now
    /// ([`trust_network`]). In a page, its server notes that, and the page
    /// connects again.
    fn trust_for_address(machine: &MachineId, network: &LocalNetwork, cx: &mut Context<'_, Self>) {
        let ask = LinkedAsk::Trust {
            id: machine.clone(),
            network: network.clone(),
        };
        let Some(asked) = PageServer::ask(ask, cx) else {
            trust_network(machine, network, cx);
            cx.notify();
            return;
        };
        let (machine, network) = (machine.clone(), network.clone());
        cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                let problem = answer.err().map(|why| linked_note(&why, cx).text);
                if let Some(fields) = this.bridge_fields(&machine) {
                    fields.trust_problem = problem.map(|why| (network, why));
                }
                // Refused too: its server may be on another network by now.
                machines::ask(&this.machine_list, DaemonAction::Connect(machine), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The user trusts `network`, which the code pasted for `machine` would
    /// cross: the machine trusts it from now on, and Save goes again.
    fn trust_for_token(
        &mut self,
        machine: &MachineId,
        network: &LocalNetwork,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if in_page(cx) {
            return self.renew_on_server(machine, Some(network.clone()), window, cx);
        }
        trust_network(machine, network, cx);
        self.save_token(machine, window, cx);
    }
}

/// Where bridge machine `id` is, by the settings, and the networks `ws://`
/// may cross to it.
fn reached_at(id: &MachineId, cx: &App) -> Option<(BridgeAddress, Vec<LocalNetwork>)> {
    match &cx.global::<Settings>().machine(id.as_str())?.reach {
        Reach::Bridge { address, trusted } => Some((address.clone(), trusted.clone())),
        Reach::Ssh { .. } => None,
    }
}

/// What `input` holds, read as a pairing string or a token alone; `None`
/// while empty.
pub(super) fn read_paste(
    input: &Entity<InputState>,
    cx: &App,
) -> Option<Result<BridgePaste, String>> {
    let text = input.read(cx).value();
    (!text.trim().is_empty()).then(|| BridgePaste::read_device(&text))
}

/// The token `paste` carries, or for a one-time code, the one the bridge at
/// its address gives this device for it, by this machine's hostname, with
/// `ws://` crossing `trusted` networks; or the one `unkept` holds for it.
#[cfg(not(target_family = "wasm"))]
pub(super) fn token_of(
    paste: &BridgePaste,
    trusted: Vec<LocalNetwork>,
    unkept: &Unkept,
    cx: &App,
) -> Task<Result<BridgeToken, Note>> {
    let (address, code) = match paste {
        BridgePaste::Pairing { token, .. } | BridgePaste::Token(token) => {
            return Task::ready(Ok(token.clone()));
        }
        BridgePaste::Code { address, code, .. } => (address, code),
    };
    if let Some(token) = unkept.token(address, code) {
        return Task::ready(Ok(token));
    }
    let client = machines::ClientId::get(cx);
    let route = rho_ui_core::BridgeRoute::new(address.clone()).trusting(trusted);
    let redeem = rho_ui_core::redeem(route, code.clone(), machines::hostname(), client);
    cx.background_spawn(async move { redeem.await.map_err(|error| unpaired(&error)) })
}

/// A page redeems no code: its server does.
#[cfg(target_family = "wasm")]
pub(super) fn token_of(
    paste: &BridgePaste,
    _: Vec<LocalNetwork>,
    _: &Unkept,
    _: &App,
) -> Task<Result<BridgeToken, Note>> {
    Task::ready(match paste {
        BridgePaste::Pairing { token, .. } | BridgePaste::Token(token) => Ok(token.clone()),
        BridgePaste::Code { .. } => Err(Note::says("This page has no server.")),
    })
}

/// What the page says of `error`, a code's redeem's.
#[cfg(not(target_family = "wasm"))]
pub(super) fn unpaired(error: &rho_ui_core::PairError) -> Note {
    use rho_ui_core::PairError;

    let problem = match error {
        PairError::Expired => LinkedProblem::Expired,
        PairError::Unknown => LinkedProblem::Used,
        PairError::TooOld => LinkedProblem::TooOld,
        PairError::Refused(refusal) => LinkedProblem::Refused(refusal.clone()),
        PairError::Failed(why) => return Note::says(format!("Couldn't pair: {why}")),
    };
    problem_note(&problem, None)
}

/// What the page says of `error`, its server's.
pub(super) fn linked_note(error: &LinkedError, cx: &App) -> Note {
    match error {
        LinkedError::Problem(problem) => problem_note(problem, Some(local_label(cx))),
        LinkedError::Server(error) => Note::says(error.to_string()),
    }
}

/// What the page says of `problem`, on `server` if a page's server had it.
pub(super) fn problem_note(problem: &LinkedProblem, server: Option<SharedString>) -> Note {
    let text = match problem {
        LinkedProblem::Unlisted => "This machine is no longer on the list.".into(),
        LinkedProblem::Duplicate => "That machine is on the list.".into(),
        LinkedProblem::NotACode => {
            "Not a one-time pairing code. Run `rho machines pair` for one.".into()
        }
        LinkedProblem::Expired => "Pairing code expired".into(),
        LinkedProblem::Used => "Pairing code already used".into(),
        LinkedProblem::TooOld => "Rho 3.12 required.".into(),
        LinkedProblem::OtherMachine => "This code is another machine's.".into(),
        LinkedProblem::Unsaved => format!(
            "Couldn't save it on {}.",
            server.unwrap_or_else(|| "this machine".into())
        )
        .into(),
        LinkedProblem::Refused(BridgeRefusal::Keychain(why)) => keychain_note(why, server),
        LinkedProblem::Refused(refusal) => {
            refusal_note(refusal).unwrap_or_else(|| refusal.to_string().into())
        }
        LinkedProblem::Offline => {
            "Can't reach the machine. Check that it's awake and online.".into()
        }
        LinkedProblem::Failed => "Couldn't connect to the machine.".into(),
    };
    let untrusted = match problem {
        LinkedProblem::Refused(BridgeRefusal::Untrusted { network, .. }) => network.clone(),
        _ => None,
    };
    Note {
        text,
        untrusted,
        new_code: matches!(problem, LinkedProblem::Expired | LinkedProblem::Used),
    }
}

/// What the page says of `refusal` under an address, where the address, its
/// network or the bridge's certificate is the fix.
pub(super) fn refusal_note(refusal: &BridgeRefusal) -> Option<SharedString> {
    match refusal {
        BridgeRefusal::Host { name } => {
            Some(format!("The machine refused the name {name}.").into())
        }
        BridgeRefusal::Untrusted {
            network: Some(_), ..
        } => Some("ws:// is unencrypted on this network.".into()),
        BridgeRefusal::Untrusted { network: None, .. } => {
            Some("ws:// is unencrypted here. Use wss://.".into())
        }
        BridgeRefusal::Cleartext { .. } => Some("A public address needs wss://.".into()),
        BridgeRefusal::Certificate { problem, .. } => {
            Some(format!("The machine's certificate {problem}.").into())
        }
        BridgeRefusal::Token | BridgeRefusal::NoToken | BridgeRefusal::Keychain(_) => None,
    }
}

/// Trust this network, `id`, which calls `trust`.
pub(super) fn trust_button(
    id: SharedString,
    trust: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .outline()
        .label("Trust this network")
        .on_click(move |_, window, cx| trust(window, cx))
}

/// Trust this network, `id`, under `note` where it names an untrusted
/// network: calls `trust` on the page with it, which tries again.
pub(super) fn note_trust(
    id: SharedString,
    note: Option<&Note>,
    view: &WeakEntity<SettingsView>,
    trust: impl Fn(&mut SettingsView, &LocalNetwork, &mut Window, &mut Context<'_, SettingsView>)
        + 'static,
) -> Option<gpui_kit::Div> {
    let network = note?.untrusted.clone()?;
    let view = view.clone();
    let button = trust_button(id, move |window, cx| {
        let _ = view.update(cx, |this, cx| trust(this, &network, window, cx));
    });
    Some(h_flex().child(button))
}

/// A bridge machine's address, which applies on Enter or as it loses the
/// keyboard, with why it can't be one, or what the bridge or rho-ui
/// refused of it: Trust this network where that is the fix.
pub(super) fn address_row(
    id: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> Row {
    let BridgeFields {
        address,
        address_problem,
        trust_problem,
        ..
    } = fields;
    let refused = match machines.status(id) {
        Some(MachineStatus::Refused(refusal)) => Some(refusal.clone()),
        _ => None,
    };
    let refusal = refused.as_ref().and_then(refusal_note);
    let untrusted = match refused {
        Some(BridgeRefusal::Untrusted { network, .. }) => network,
        _ => None,
    };
    let untrusting = trust_problem.as_ref();
    let untrusting = untrusting.filter(|(network, _)| untrusted.as_ref() == Some(network));
    let note = address_problem
        .clone()
        .or_else(|| token::move_refused(id, cx).map(|why| keychain_note(why, None)))
        .or(refusal);
    let untrusting = untrusting.map(|(_, why)| ("trust-note", why.clone()));
    let notes = note.map(|note| ("address-note", note));
    let notes = notes.into_iter().chain(untrusting);
    let trust = untrusted.map(|network| {
        let (id, view) = (id.clone(), view.clone());
        let button = SharedString::from(format!("machine-trust-{id}"));
        trust_button(button, move |_, cx| {
            let _ = view.update(cx, |_, cx| {
                SettingsView::trust_for_address(&id, &network, cx);
            });
        })
    });
    let control = v_flex()
        .gap_1()
        .w(rems(CONTROL_REMS))
        .max_w_full()
        .child(
            Input::new(address)
                .disabled(in_page(cx))
                .readonly(fields.changing(id, cx))
                .id(SharedString::from(format!("{}-{id}", Field::Address.id())))
                .aria_label(list::control_name(Field::Address.title(), id, cx)),
        )
        .children(in_page(cx).then(|| {
            let why = Gap::BridgeAddress.why();
            div()
                .id(SharedString::from(format!("machine-address-gap-{id}")))
                .test_support()
                .aria_label(why)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(why)
        }))
        .children(notes.map(|(kind, note)| {
            div()
                .id(SharedString::from(format!("machine-{kind}-{id}")))
                .test_support()
                .aria_label(note.clone())
                .text_xs()
                .text_color(cx.theme().danger)
                .child(note)
        }))
        .children(trust);
    Row::new(Field::Address.title(), control)
}

/// A bridge machine's token row, as [`TokenRow`] says.
pub(super) fn token_row(
    id: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> Row {
    let theme = cx.theme();
    let (danger, muted, success) = (theme.danger, theme.muted_foreground, theme.success);
    let line = |kind: &str, text: SharedString, color| {
        let (text, code) = code_spans::parse(&text);
        div()
            .id(SharedString::from(format!("machine-token-{kind}-{id}")))
            .test_support()
            .aria_label(text.clone())
            .text_xs()
            .text_color(color)
            .child(code_spans::styled(text, code, cx))
    };
    let row_of = |children: Vec<AnyElement>| {
        h_flex()
            .gap_2()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .children(children)
            .into_any_element()
    };
    let control = match token_shown(id, fields, machines, cx) {
        TokenRow::Kept => {
            let (id, view) = (id.clone(), view.clone());
            let replace = Button::new(SharedString::from(format!("machine-token-replace-{id}")))
                .outline()
                .label("Replace")
                .accessibility_label(list::control_name("Replace token", &id, cx))
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.replace_token(&id, cx));
                });
            let kept = h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .text_sm()
                .text_color(muted)
                .child(Icon::new(Lucide::KeyRound).small().text_color(success))
                .child(div().min_w_0().child(match keychain_server(cx) {
                    Some(server) => format!("In the keychain on {server}"),
                    None => "In the keychain".to_owned(),
                }));
            row_of(vec![kept.into_any_element(), replace.into_any_element()])
        }
        TokenRow::Unreadable { why, retry } => {
            let note = div()
                .flex_1()
                .min_w_0()
                .child(line("note", why, danger))
                .into_any_element();
            let retry = retry.then(|| {
                let (id, view) = (id.clone(), view.clone());
                Button::new(SharedString::from(format!("machine-token-retry-{id}")))
                    .outline()
                    .label("Retry")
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
        TokenRow::Open {
            moves,
            note,
            closes,
        } => {
            let keeping = fields.keeping.is_some();
            let cancel = closes.then(|| cancel_button(id, view).disabled(keeping));
            let save = save_button(id, view)
                .disabled(fields.save_waits(id, cx))
                .loading(keeping);
            let trust_id = id.clone();
            let trust = note_trust(
                format!("machine-token-trust-{id}").into(),
                note.as_ref(),
                view,
                move |this, network, window, cx| {
                    this.trust_for_token(&trust_id, network, window, cx);
                },
            );
            let name = list::control_name("Token", id, cx);
            token_box(id, &fields.token, name, save)
                .children(moves.map(|moves| line("moves", moves, muted)))
                .children(note.map(|note| line("note", note.text, danger)))
                .children(trust)
                .children(cancel.map(|cancel| h_flex().justify_end().child(cancel)))
                .into_any_element()
        }
    };
    Row::new("Token", control)
}

/// Save, which keeps what bridge machine `id`'s box holds.
fn save_button(id: &MachineId, view: &WeakEntity<SettingsView>) -> Button {
    let (save_id, view) = (id.clone(), view.clone());
    Button::new(SharedString::from(format!("machine-token-save-{id}")))
        .primary()
        .label("Save")
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.save_token(&save_id, window, cx));
        })
}

/// Cancel, which puts away the box Replace opened for bridge machine `id`.
fn cancel_button(id: &MachineId, view: &WeakEntity<SettingsView>) -> Button {
    let (cancel_id, view) = (id.clone(), view.clone());
    Button::new(SharedString::from(format!("machine-token-cancel-{id}")))
        .ghost()
        .label("Cancel")
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.cancel_token(&cancel_id, window, cx));
        })
}

/// Bridge machine `id`'s box for a new pairing string or token, `state`,
/// named `name`, with `save`.
fn token_box(
    id: &MachineId,
    state: &Entity<InputState>,
    name: SharedString,
    save: Button,
) -> gpui_kit::Div {
    v_flex().gap_1().w(rems(CONTROL_REMS)).max_w_full().child(
        h_flex()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(state)
                        .id(SharedString::from(format!("machine-token-{id}")))
                        .aria_label(name)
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
    /// kept either: why, with Retry where unlocking it may help.
    Unreadable { why: SharedString, retry: bool },
    /// A box for a new pairing string or token, with Save: as the bridge
    /// refused the one kept, the keychain has none, or Replace opened it.
    Open {
        /// Where a pairing string pasted for another address moves the
        /// machine.
        moves: Option<SharedString>,
        /// Why the box is open, or why what was pasted can't be saved,
        /// with the network to trust where that is the fix.
        note: Option<Note>,
        /// Whether Cancel can put it away: the bridge hasn't refused the
        /// token kept.
        closes: bool,
    },
}

/// What the token row of bridge machine `machine` shows, with `fields`.
fn token_shown(
    machine: &MachineId,
    fields: &BridgeFields,
    machines: &Machines,
    cx: &App,
) -> TokenRow {
    let refused: Option<SharedString> = match machines.status(machine) {
        Some(MachineStatus::Refused(BridgeRefusal::Token)) => {
            Some("The bridge refused this token.".into())
        }
        Some(MachineStatus::Refused(BridgeRefusal::NoToken)) => Some(no_token(cx)),
        Some(MachineStatus::Refused(BridgeRefusal::Keychain(why))) => {
            return TokenRow::Unreadable {
                why: keychain_note(why, keychain_server(cx)),
                retry: match why {
                    KeychainError::Locked | KeychainError::Failed(_) => true,
                    KeychainError::Missing => false,
                },
            };
        }
        _ if fields.replacing => None,
        _ => return TokenRow::Kept,
    };
    let closes = refused.is_none();
    let kept_address = cx
        .global::<Settings>()
        .machine(machine.as_str())
        .and_then(|machine| match &machine.reach {
            Reach::Bridge { address, .. } => Some(address),
            Reach::Ssh { .. } => None,
        });
    let pasted = read_paste(&fields.token, cx);
    let moves = match pasted
        .as_ref()
        .and_then(|pasted| pasted.as_ref().ok()?.address())
    {
        Some(address) if kept_address != Some(address) => {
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
        Some(Err(problem)) => Some(Note::says(problem.clone())),
        // A token pasted answers the refusal; the keychain may still fail.
        Some(Ok(_)) => fields.token_problem.clone(),
        None => fields.token_problem.clone().or(refused.map(Note::says)),
    };
    TokenRow::Open {
        moves,
        note,
        closes,
    }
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
