//! The Machines page's list of machines: a row for each, this machine
//! first, then the others as the settings list them. A row shows the
//! machine's icon and name, "This machine" on this one, and how it is
//! doing; picking it shows the machine in the inspector.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Size,
};
use gpui_kit::{
    div, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};

use super::{Inspected, SettingsView};
use crate::design::space;
use crate::machines::{Connection, MachineId, MachineStatus, Machines};
use crate::settings_sync::clock;

/// Every machine in `machines`, `picked` shown as the one the inspector
/// holds; picking another shows it there.
pub(super) fn machine_list(
    machines: &Machines,
    picked: Option<&MachineId>,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .id("machine-list")
        .w_full()
        .gap(space::PART)
        .children(
            machines
                .iter()
                .map(|machine| row(&machine.id, machines, picked, view, cx)),
        )
}

/// Machine `id`'s row, selected while the inspector holds it, as `picked`.
fn row(
    id: &MachineId,
    machines: &Machines,
    picked: Option<&MachineId>,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    let selected = picked == Some(id);
    let name = h_flex()
        .min_w_0()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(machines.label(id)),
        )
        .children(id.is_local().then(|| {
            Tag::secondary()
                .small()
                .flex_shrink_0()
                .child("This machine")
        }));
    let (picked, view) = (id.clone(), view.clone());
    Button::new(SharedString::from(format!("machine-row-{id}")))
        .ghost()
        .w_full()
        .h_auto()
        .py_2()
        .selected(selected)
        .toggled(selected)
        .accessibility_label(machines.spoken_label(id))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .child(
                    machines
                        .icon(id)
                        .with_status(Size::Medium, state(machines, id).color(cx)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(space::PART)
                        .child(name)
                        .child(state_line(id, machines, "machine-state", cx)),
                ),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.inspect(Inspected::Machine(picked.clone()), cx);
            });
        })
}

/// How machine `id` is doing, then how it is reached and the Rho it runs,
/// on one line. `kind` begins its element ID, which tests read it by.
pub(super) fn state_line(
    id: &MachineId,
    machines: &Machines,
    kind: &str,
    cx: &App,
) -> impl IntoElement {
    let state = state(machines, id);
    let words = state.words();
    let over = (!id.is_local()).then(|| machines.reached_over(id));
    let version = match machines.status(id) {
        Some(MachineStatus::Ready { version, .. }) => Some(format!("Rho {version}")),
        _ => None,
    };
    let rest: Vec<String> = over.map(str::to_owned).into_iter().chain(version).collect();
    let muted = cx.theme().muted_foreground;
    h_flex()
        .id(SharedString::from(format!("{kind}-{id}")))
        .test_support()
        .aria_label(SharedString::from(words.clone()))
        .min_w_0()
        .gap_1()
        .text_sm()
        .text_color(muted)
        .child(
            div()
                .flex_shrink_0()
                .text_color(state.text_color(cx))
                .child(words),
        )
        .children((!rest.is_empty()).then(|| {
            div()
                .min_w_0()
                .truncate()
                .child(format!("· {}", rest.join(" · ")))
        }))
}

/// How a machine is doing, in the words the Machines page says it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Online,
    Connecting,
    /// Its link went quiet at this time, in Unix seconds, while rho-ui
    /// dials it again.
    UnreachableSince(i64),
    /// rho-ui couldn't connect to it, or it refused rho-ui.
    Unreachable,
    Stopped,
    /// Its Rho and rho-ui speak different protocols.
    NeedsUpdate,
}

/// How machine `id` is doing, as `machines` knows it.
pub(super) fn state(machines: &Machines, id: &MachineId) -> State {
    if let Some(outage) = machines.outage(id) {
        return State::UnreachableSince(outage.since_unix());
    }
    match Connection::of(machines.status(id)) {
        Connection::Connected => State::Online,
        Connection::Connecting => State::Connecting,
        Connection::Stopped => State::Stopped,
        Connection::Outdated => State::NeedsUpdate,
        Connection::Unreachable => State::Unreachable,
    }
}

impl State {
    fn words(self) -> String {
        match self {
            Self::Online => "Online".to_owned(),
            Self::Connecting => "Connecting".to_owned(),
            Self::UnreachableSince(at) => format!("Unreachable since {}", clock(at)),
            Self::Unreachable => "Unreachable".to_owned(),
            Self::Stopped => "Stopped".to_owned(),
            Self::NeedsUpdate => "Needs update".to_owned(),
        }
    }

    /// The colour of the dot on the machine's icon.
    pub(super) fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Online => theme.success,
            Self::Connecting | Self::Stopped => theme.muted_foreground,
            Self::NeedsUpdate | Self::UnreachableSince(_) => theme.warning,
            Self::Unreachable => theme.danger,
        }
    }

    /// The colour of its words: muted unless something is wrong.
    fn text_color(self, cx: &App) -> Hsla {
        match self {
            Self::Online | Self::Connecting | Self::Stopped => cx.theme().muted_foreground,
            Self::UnreachableSince(_) | Self::Unreachable | Self::NeedsUpdate => self.color(cx),
        }
    }
}
