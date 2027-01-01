//! What signing in to AWS Bedrock asks first: the AWS region and, for an
//! AWS login, the AWS CLI profile, which can be left blank. Both start as
//! rho's config has them. The onboarding draws the boxes in its own step
//! ([`AwsFields`]); wherever else a profile is signed in, [`BedrockForm`]
//! has them with its key box and button ([`crate::sign_in::controls`]).

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    form::{field, Field},
    h_flex,
    input::{Input, InputEvent, InputState},
    Disableable as _, Sizable as _, Size,
};
use gpui_kit::{
    rems, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{AuthKind, AuthStatus, AuthSummary, BedrockEntry, BedrockSetup, BEDROCK};

use crate::auths::Auths;
use crate::design::space;
use crate::machines::MachineId;
use crate::sign_in::{key_box, login_under_way, save_key};

/// The region offered while config names none, as rho's terminal UI does.
const FIRST_REGION: &str = "us-east-1";

/// Whether signing `profile` in asks for the region first. An AWS login that
/// expired doesn't: it signs in again to what is set.
pub(crate) fn asks_region(profile: &AuthSummary) -> bool {
    profile.provider == BEDROCK && profile.status != AuthStatus::SignedIn
}

/// The region and profile boxes of one machine's Bedrock.
pub(crate) struct AwsFields {
    pub(crate) region: Entity<InputState>,
    pub(crate) profile: Entity<InputState>,
    /// What config had as the boxes were last filled in.
    filled: Option<BedrockEntry>,
    _entry: Subscription,
}

impl AwsFields {
    pub(crate) fn new(
        auths: &Entity<Auths>,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let region = cx.new(|cx| InputState::new(window, cx));
        let profile = cx.new(|cx| InputState::new(window, cx).placeholder("Default"));
        let on = machine.clone();
        let entry = cx.observe_in(auths, window, move |this, auths, window, cx| {
            this.fill(&auths, &on, window, cx);
        });
        let mut this = Self {
            region,
            profile,
            filled: None,
            _entry: entry,
        };
        this.fill(auths, machine, window, cx);
        this
    }

    /// Fills the boxes in from `machine`'s config, once read and as it
    /// changes, unless the user typed in them.
    fn fill(
        &mut self,
        auths: &Entity<Auths>,
        machine: &MachineId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(mut entry) = auths.read(cx).bedrock(machine).cloned() else {
            return;
        };
        if entry.region.is_empty() {
            FIRST_REGION.clone_into(&mut entry.region);
        }
        let was = self.filled.clone().unwrap_or_default();
        let typed = text(&self.region, cx) != was.region || text(&self.profile, cx) != was.profile;
        if typed || self.filled.as_ref() == Some(&entry) {
            return;
        }
        for (input, value) in [
            (&self.region, &entry.region),
            (&self.profile, &entry.profile),
        ] {
            input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
        }
        self.filled = Some(entry);
    }

    /// What a sign-in of `kind` sets; `None` without a region.
    pub(crate) fn setup(&self, kind: AuthKind, cx: &App) -> Option<BedrockSetup> {
        let region = text(&self.region, cx);
        (!region.is_empty()).then(|| BedrockSetup {
            region,
            profile: (kind == AuthKind::Login).then(|| text(&self.profile, cx)),
        })
    }

    /// The boxes a sign-in of `kind` asks for, each under its name. `ids`
    /// starts their IDs.
    pub(crate) fn boxes(
        &self,
        ids: &str,
        kind: AuthKind,
        size: Size,
    ) -> Vec<(Input, &'static str)> {
        let region = (&self.region, "region", "Region");
        let profile = (&self.profile, "profile", "AWS profile");
        [Some(region), (kind == AuthKind::Login).then_some(profile)]
            .into_iter()
            .flatten()
            .map(move |(state, id, name)| {
                let input = Input::new(state)
                    .id(SharedString::from(format!("{ids}-{id}")))
                    .aria_label(name)
                    .with_size(size);
                (input, name)
            })
            .collect()
    }
}

/// What is typed in `input`, trimmed.
fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

/// `input` under its `name`: filled in, it wouldn't say what it is.
pub(crate) fn named(name: &'static str, input: Input) -> Field {
    field().label(name).child(input)
}

/// What a [`BedrockForm`] keeps while it shows, its login's page included,
/// so that a sign-in that fails finds the region and profile typed.
pub(crate) struct FormState {
    fields: Entity<AwsFields>,
    key: Entity<InputState>,
    _enter: [Subscription; 3],
}

/// Signs `profile`, one of Bedrock's, in on `machine`.
#[derive(Clone, IntoElement)]
pub(crate) struct BedrockForm {
    /// What starts each element's ID.
    pub(crate) ids: SharedString,
    pub(crate) auths: Entity<Auths>,
    pub(crate) machine: MachineId,
    pub(crate) profile: AuthSummary,
    pub(crate) size: Size,
}

impl BedrockForm {
    pub(crate) fn state(
        auths: &Entity<Auths>,
        machine: &MachineId,
        profile: &AuthSummary,
        window: &mut Window,
        cx: &mut Context<'_, FormState>,
    ) -> FormState {
        let fields = cx.new(|cx| AwsFields::new(auths, machine, window, cx));
        // Its label names it.
        let key = key_box("", window, cx);
        let AwsFields {
            region,
            profile: aws_profile,
            ..
        } = fields.read(cx);
        let enter = [region.clone(), aws_profile.clone(), key.clone()].map(|input| {
            let (auths, machine, profile) = (auths.clone(), machine.clone(), profile.clone());
            cx.subscribe_in(&input, window, move |state, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    Self::submit(
                        &auths,
                        &machine,
                        &profile,
                        &state.fields,
                        &state.key,
                        window,
                        cx,
                    );
                }
                cx.notify();
            })
        });
        FormState {
            fields,
            key,
            _enter: enter,
        }
    }

    fn submit(
        auths: &Entity<Auths>,
        machine: &MachineId,
        profile: &AuthSummary,
        fields: &Entity<AwsFields>,
        key: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // The button is disabled without a region, or while another login is
        // under way.
        let Some(setup) = fields.read(cx).setup(profile.kind, cx) else {
            return;
        };
        if profile.kind == AuthKind::ApiKey {
            let _ = save_key(auths, machine, &profile.auth, key, Some(setup), window, cx);
        } else if auths.read(cx).login(machine).is_none() {
            auths.update(cx, |auths, cx| {
                auths.login_to(machine, &profile.auth, Some(setup), cx);
            });
        }
    }
}

impl RenderOnce for BedrockForm {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Its own for each profile: Enter signs that one in.
        let id = format!("{}-{}-form-{}", self.ids, self.profile.auth, self.machine);
        let state = window.use_keyed_state(SharedString::from(id), cx, |window, cx| {
            Self::state(&self.auths, &self.machine, &self.profile, window, cx)
        });
        self.controls(&state, cx)
    }
}

impl BedrockForm {
    pub(crate) fn controls(&self, state: &Entity<FormState>, cx: &App) -> gpui_kit::AnyElement {
        let Self {
            ids,
            auths,
            machine,
            profile,
            size,
        } = &self;
        if let Some(progress) = login_under_way(ids, auths, machine, profile, *size, cx) {
            return progress;
        }
        let (fields, key) = {
            let state = state.read(cx);
            (state.fields.clone(), state.key.clone())
        };
        let takes_key = profile.kind == AuthKind::ApiKey;
        let busy = auths.read(cx).is_busy(machine, &profile.auth);
        let blocked = busy
            || (takes_key && text(&key, cx).is_empty())
            || (!takes_key && auths.read(cx).login(machine).is_some())
            || fields.read(cx).setup(profile.kind, cx).is_none();
        let (id, label) = if takes_key {
            ("save", "Save")
        } else {
            ("login", "Sign in")
        };
        let submit = Button::new(SharedString::from(format!("{ids}-{id}")))
            .primary()
            .with_size(*size)
            .label(label)
            .disabled(blocked)
            .loading(busy);
        let key_input = takes_key.then(|| {
            let input = Input::new(&key)
                .id(SharedString::from(format!("{ids}-key")))
                .aria_label("API key")
                .with_size(*size)
                .mask_toggle();
            (input, "API key")
        });
        let boxes: Vec<_> = fields
            .read(cx)
            .boxes(ids, profile.kind, *size)
            .into_iter()
            .chain(key_input)
            .map(|(input, name)| named(name, input).flex_1().min_w(rems(10.)))
            .collect();
        let form = self.clone();
        // The boxes wrap where they don't fit side by side.
        h_flex()
            .flex_wrap()
            .items_end()
            .gap(space::SIBLING)
            .children(boxes)
            .child(submit.on_click(move |_, window, cx| {
                Self::submit(
                    &form.auths,
                    &form.machine,
                    &form.profile,
                    &fields,
                    &key,
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }
}
