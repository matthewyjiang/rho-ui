//! What the page's add and edit dialogs, an MCP server's and a hook's,
//! share: the line under a field saying what it lacks, which lines show,
//! and the alert saying why the daemon refused a save. Rows share the
//! confirmation of a removal, and the page its alerts ([`alerted`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::{Alert, AlertVariant},
    button::ButtonVariant,
    dialog::DialogEntrance,
    form::Field,
    h_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::design::space;

/// Whether the user tried to save (or, in the MCP dialog, to test), after
/// which a field left empty says so too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tried {
    Not,
    Yes,
}

/// What each field lacks, once it should say so, by the field's spot.
pub(super) struct Lines<S>(Vec<(S, String)>);

impl<S: Copy + Eq> Lines<S> {
    /// One line a field, the first of its `problems`: `spot` says where a
    /// problem shows and whether only once the user `tried` (a field left
    /// empty isn't wrong while the user is still filling the form in), and
    /// `said` what it says.
    pub(super) fn of<P>(
        problems: impl IntoIterator<Item = P>,
        tried: Tried,
        spot: impl Fn(&P) -> (S, bool),
        said: impl Fn(&P) -> String,
    ) -> Self {
        let mut lines: Vec<(S, String)> = Vec::new();
        for problem in problems {
            let (at, when_tried) = spot(&problem);
            if (tried == Tried::Yes || !when_tried) && !lines.iter().any(|(it, _)| *it == at) {
                lines.push((at, said(&problem)));
            }
        }
        Self(lines)
    }

    pub(super) fn at(&self, at: S) -> Option<String> {
        self.0
            .iter()
            .find(|(it, _)| *it == at)
            .map(|(_, text)| text.clone())
    }
}

/// `field`, described by the line `id`: what it lacks, in the danger
/// color, else `hint`; nothing without either.
pub(super) fn lined(
    field: Field,
    problem: Option<String>,
    hint: Option<&str>,
    id: &'static str,
) -> Field {
    let (text, bad): (SharedString, bool) = match (problem, hint) {
        (Some(problem), _) => (problem.into(), true),
        (None, Some(hint)) => (hint.to_owned().into(), false),
        (None, None) => return field,
    };
    field.description_fn(move |_: &mut Window, cx: &mut App| -> AnyElement {
        let theme = cx.theme();
        h_flex()
            .id(id)
            .test_support()
            .aria_label(text.clone())
            .gap(space::PART)
            .text_xs()
            .text_color(if bad {
                theme.danger
            } else {
                theme.muted_foreground
            })
            .when(bad, |this| {
                this.child(Icon::new(Lucide::CircleAlert).xsmall())
            })
            .child(text.clone())
            .into_any_element()
    })
}

/// A small alert of `variant` saying `text`, under `title` if it has one,
/// in a box `id` that UI tests find, labelled as the alert reads: Kit's
/// Alert doesn't register for tests.
pub(super) fn alerted(
    id: &'static str,
    variant: AlertVariant,
    title: Option<&str>,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    let text = text.into();
    let alert_id = ElementId::from(SharedString::from(format!("{id}-alert")));
    // Each of Kit's constructors gives its variant its icon; `new` gives
    // every variant the Info one.
    let alert = match variant {
        AlertVariant::Info => Alert::info(alert_id, text.clone()),
        AlertVariant::Success => Alert::success(alert_id, text.clone()),
        AlertVariant::Warning => Alert::warning(alert_id, text.clone()),
        AlertVariant::Error => Alert::error(alert_id, text.clone()),
        AlertVariant::Default => Alert::new(alert_id, text.clone()),
    };
    let (alert, label) = match title {
        Some(title) => (alert.title(title.to_owned()), format!("{title}: {text}")),
        None => (alert, text.to_string()),
    };
    div()
        .id(id)
        .w_full()
        .aria_label(label)
        .child(alert.small())
        .test_support()
}

/// The alert `id` of why the daemon refused a save.
pub(super) fn refused(id: &'static str, why: &SharedString) -> impl IntoElement {
    alerted(id, AlertVariant::Error, Some("Not saved"), why.clone())
}

/// Asks before removing `name`, saying what that does (`effect`); `remove`
/// runs only once the user confirms.
pub(super) fn confirm_removal(
    name: &str,
    effect: &SharedString,
    remove: impl Fn(&mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, effect) = (format!("Remove {name}?"), effect.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let remove = remove.clone();
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Trash).text_color(cx.theme().danger))
            .title(title.clone())
            .description(effect.clone())
            .confirm()
            .ok_text("Remove")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                remove(cx);
                true
            })
    });
}
