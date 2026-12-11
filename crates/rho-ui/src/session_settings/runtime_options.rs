//! The options of the session's agent a person chooses, such as Devin's
//! platform, as the settings panel's band for a runtime that sets its own
//! reasoning: one row per option the daemon lists for the runtime
//! ([`RuntimeInfo::options`]), its name and a menu of its values. The rows
//! take a change until a turn's prompt first reaches the agent, which opens
//! its own session on them; then they stay, disabled, under rho's reason.
//! A change sends every option the session has, those no row shows
//! included, so it drops none.

use std::collections::BTreeMap;

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, Context, IntoElement, ParentElement as _, SharedString, Styled as _,
    WeakEntity, Window,
};
use rho_ui_core::{Capability, RuntimeInfo, RuntimeOption};

use super::started::{band, note};
use super::{choice_menu, Availability, Change, MenuChoice, SessionSettings};
use crate::design::CHROME;

/// What the band shows.
pub(super) struct OptionsView {
    options: Vec<RuntimeOption>,
    /// The session's values, by option id: one left out is at its default.
    values: BTreeMap<String, String>,
    availability: Availability,
    /// Why they can't change, in rho's words.
    unavailable: Option<SharedString>,
}

impl SessionSettings {
    /// Takes the options of the session's agent, as the session last heard.
    pub(crate) fn sync_runtime_options(
        &mut self,
        options: Option<&BTreeMap<String, String>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.changes.sync_runtime(options) {
            self.reshow(window, cx);
        }
    }

    /// The options of the session's agent as the band shows them: the
    /// session's, with a change on its way on top; `None` until it said.
    pub(crate) fn runtime_values(&self) -> Option<&BTreeMap<String, String>> {
        self.runtime_shown.as_ref()
    }

    /// The band, where the daemon lists options of the session's runtime a
    /// person chooses.
    pub(super) fn options_view(&self) -> Option<OptionsView> {
        let info = self.runtime_info(self.runtime().external()?)?;
        let options = RuntimeInfo::options(info);
        if options.is_empty() {
            return None;
        }
        let unavailable = self.engine.unavailable(Capability::RuntimeOptions);
        // A change sends the session's every option, so none goes before
        // the session said them.
        let availability = match (self.allowed, unavailable, &self.runtime_shown) {
            (Availability::Enabled, None, Some(_)) => Availability::Enabled,
            _ => Availability::Disabled,
        };
        Some(OptionsView {
            options: options.to_vec(),
            values: self.runtime_shown.clone().unwrap_or_default(),
            availability,
            unavailable: unavailable.map(|why| SharedString::from(why.to_owned())),
        })
    }
}

/// The band: a row for each option, then why they can't change, if they
/// can't.
pub(super) fn render_band(
    view: &OptionsView,
    settings: &WeakEntity<SessionSettings>,
    cx: &App,
) -> AnyElement {
    let rows = view
        .options
        .iter()
        .map(|option| band(option.name.clone(), value_menu(option, view, settings), cx));
    v_flex()
        .border_t_1()
        .border_color(cx.theme().border)
        .children(rows)
        .when_some(view.unavailable.clone(), |this, why| {
            this.child(note(
                "config-runtime-options-unavailable",
                why,
                cx.theme().muted_foreground,
            ))
        })
        .into_any_element()
}

/// The button naming `option`'s value, with a menu of the values its agent
/// offered; each sends the session's options with it.
fn value_menu(
    option: &RuntimeOption,
    view: &OptionsView,
    settings: &WeakEntity<SessionSettings>,
) -> impl IntoElement {
    let current = view.values.get(&option.id).unwrap_or(&option.default);
    let choices = option
        .values
        .iter()
        .map(|offered| {
            let mut options = view.values.clone();
            options.insert(option.id.clone(), offered.value.clone());
            MenuChoice {
                label: offered.name.clone().into(),
                checked: offered.value == *current,
                change: Change::RuntimeOptions {
                    options,
                    name: option.name.clone(),
                },
            }
        })
        .collect();
    let button = Button::new(SharedString::from(format!("runtime-option-{}", option.id)))
        .ghost()
        .with_size(CHROME)
        .label(SharedString::from(option.value_name(current).to_owned()))
        .accessibility_label(SharedString::from(format!(
            "{}: {}",
            option.name,
            option.value_name(current)
        )));
    choice_menu(
        button,
        view.availability,
        Anchor::BottomRight,
        choices,
        settings,
    )
}
