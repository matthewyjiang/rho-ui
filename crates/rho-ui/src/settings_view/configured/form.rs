//! What the add and edit dialogs of an MCP server, a hook, a prompt template
//! and a source control forge share: the line under a field saying what it
//! lacks, and which lines show. Rows share the confirmation of a removal, and
//! all of Settings its alerts ([`alerted`]).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::form::Field;
use gpui_kit::{AnyElement, App, IntoElement, SharedString, Window};

use crate::confirm::{Confirmation, Stakes};
use crate::design::{notice, problem_line, Tone};

/// Whether the user tried to save (or, in the MCP dialog, to test), after
/// which a field left empty says so too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::settings_view) enum Tried {
    Not,
    Yes,
}

/// What each field lacks, once it should say so, by the field's spot.
pub(in crate::settings_view) struct Lines<S>(Vec<(S, String)>);

impl<S: Copy + Eq> Lines<S> {
    /// One line a field, the first of its `problems`: `spot` says where a
    /// problem shows and whether only once the user `tried` (a field left
    /// empty isn't wrong while the user is still filling the form in), and
    /// `said` what it says.
    pub(in crate::settings_view) fn of<P>(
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

    pub(in crate::settings_view) fn at(&self, at: S) -> Option<String> {
        self.0
            .iter()
            .find(|(it, _)| *it == at)
            .map(|(_, text)| text.clone())
    }
}

/// `field`, with what it lacks, if anything, under it in the danger color,
/// in a line `id`.
pub(in crate::settings_view) fn lined(
    field: Field,
    problem: Option<String>,
    id: &'static str,
) -> Field {
    let Some(problem) = problem else {
        return field;
    };
    let text = SharedString::from(problem);
    field.description_fn(move |_: &mut Window, cx: &mut App| -> AnyElement {
        problem_line(id, text.clone(), cx).into_any_element()
    })
}

/// A notice of `tone` saying `text`, under `title` if it has one.
pub(in crate::settings_view) fn alerted(
    id: impl Into<SharedString>,
    tone: Tone,
    title: Option<&str>,
    text: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let (id, text) = (id.into(), text.into());
    let title = title.map(|title| SharedString::from(title.to_owned()));
    notice(id, tone, title, &text, text.clone(), Vec::new(), cx).into_any_element()
}

/// Asks before removing `name`, saying what that does (`effect`); `remove`
/// runs only once the user confirms.
pub(in crate::settings_view) fn confirm_removal(
    name: &str,
    effect: &SharedString,
    remove: impl FnOnce(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    Confirmation {
        icon: Lucide::Trash,
        stakes: Stakes::Loss,
        title: format!("Remove {name}?").into(),
        consequence: effect.clone(),
        confirm: "Remove".into(),
    }
    .ask(window, cx, move |_, cx| remove(cx));
}
