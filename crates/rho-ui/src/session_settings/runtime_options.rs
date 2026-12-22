//! The options of the session's agent a person chooses, such as Devin's
//! platform, as the settings panel's band for a runtime that sets its own
//! reasoning: one row per option the daemon lists for the runtime
//! ([`RuntimeInfo::options`]), its name and its values. The rows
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
    rems, Anchor, AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _,
    SharedString, Styled as _, WeakEntity, Window,
};
use rho_ui_core::{Capability, RuntimeInfo, RuntimeOption};

use super::started::{band, note};
use super::{choice_menu, Availability, Change, MenuChoice, SessionSettings};
use crate::design::CHROME;
use crate::segmented;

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
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rows = view
        .options
        .iter()
        .map(|option| {
            band(
                option.name.clone(),
                value_control(option, view, settings, window, cx),
                cx,
            )
        })
        .collect::<Vec<_>>();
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

/// Use the settings trailing lane for short choices. Keep the menu for
/// unlisted values so the current value is still visible.
fn value_control(
    option: &RuntimeOption,
    view: &OptionsView,
    settings: &WeakEntity<SessionSettings>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let current = view.values.get(&option.id).unwrap_or(&option.default);
    let choices: Vec<_> = option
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
    let id = SharedString::from(format!("runtime-option-{}", option.id));
    let width = rems(14.);
    let label = SharedString::from(format!("{}: {}", option.name, option.value_name(current)));
    if choices.len() > 1
        && choices.iter().any(|choice| choice.checked)
        && segmented::fits(
            choices.iter().map(|choice| choice.label.clone()),
            width.to_pixels(window.rem_size()),
            window,
            cx,
        )
    {
        let items = choices
            .into_iter()
            .zip(&option.values)
            .map(|(choice, offered)| {
                let settings = settings.clone();
                let pick = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let _ = settings.update(cx, |this, cx| {
                        this.request(choice.change.clone(), window, cx);
                    });
                };
                segmented::item(
                    format!("{id}-{}", offered.value),
                    choice.label,
                    (&offered.value, current),
                    (view.availability == Availability::Enabled).then_some(pick),
                    window,
                    cx,
                )
                .flex_grow(1.)
            });
        return segmented::group(id.clone(), label, items)
            .w(width)
            .into_any_element();
    }
    let button = Button::new(id)
        .ghost()
        .with_size(CHROME)
        .label(SharedString::from(option.value_name(current).to_owned()))
        .accessibility_label(label)
        .dropdown_caret(true);
    choice_menu(
        button,
        view.availability,
        Anchor::BottomRight,
        choices,
        settings,
    )
    .into_any_element()
}
