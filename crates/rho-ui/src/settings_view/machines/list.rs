//! The Machines page's list of machines: a row for each, this machine
//! first, then the others as the settings list them. A row shows the
//! machine's icon and name, "This machine" on this one, and how it is
//! doing; picking it shows the machine in the inspector.
//!
//! The rows come from the settings, not [`Machines`]: in a browser, the app
//! reaches no bridge machine, so [`Machines`] leaves it out, and the page
//! still edits it. [`Machines`] says how each is doing.

use chrono::{DateTime, Local};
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
use web_time::SystemTime;

use super::{Inspected, SettingsView};
use crate::design::space;
use crate::machines::{Connection, MachineId, MachineStatus, Machines, RemoteMachine};
use crate::settings::Settings;
use crate::time;

/// Every machine the settings list, `picked` shown as the one the
/// inspector holds; picking another shows it there.
pub(super) fn machine_list(
    machines: &Machines,
    picked: Option<&MachineId>,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    let settings = cx.global::<Settings>();
    let ids =
        std::iter::once(MachineId::local()).chain(settings.machines.iter().map(RemoteMachine::id));
    v_flex()
        .id("machine-list")
        .w_full()
        .gap(space::PART)
        .children(ids.map(|id| row(&id, machines, picked, view, cx)))
}

/// What machine `id` is called, as the settings name it.
pub(super) fn label(id: &MachineId, cx: &App) -> SharedString {
    let settings = cx.global::<Settings>();
    if id.is_local() {
        return settings.local_label.clone();
    }
    settings.machine(id.as_str()).map_or_else(
        || id.as_str().into(),
        |machine| machine.shown_label().into(),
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
                .child(label(id, cx)),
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
                    cx.global::<Settings>()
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
    /// As its connection is doing.
    Link(Connection),
    /// Its ssh link went quiet at this time, while rho-ui dials it again.
    UnreachableSince(SystemTime),
}

/// How machine `id` is doing, as `machines` knows it.
pub(super) fn state(machines: &Machines, id: &MachineId) -> State {
    match machines.outage(id) {
        Some(outage) => State::UnreachableSince(outage.since()),
        None => State::Link(Connection::of(machines.status(id))),
    }
}

impl State {
    fn words(self) -> String {
        match self {
            Self::Link(Connection::Connected) => "Online".to_owned(),
            Self::Link(Connection::Connecting) => "Connecting".to_owned(),
            Self::Link(Connection::Stopped) => "Stopped".to_owned(),
            Self::Link(Connection::Outdated) => "Needs update".to_owned(),
            Self::Link(Connection::Unreachable) => "Unreachable".to_owned(),
            Self::UnreachableSince(at) => {
                // Today's time, or an earlier day's date, as after a sleep.
                let since = DateTime::from_timestamp(time::unix(at), 0)
                    .map_or_else(String::new, |at| time::day(at, Local::now()));
                format!("Unreachable since {since}")
            }
        }
    }

    /// The colour of the dot on the machine's icon.
    pub(super) fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Link(connection) => connection.color(cx),
            Self::UnreachableSince(_) => cx.theme().warning,
        }
    }

    /// The colour of its words: muted unless something is wrong.
    fn text_color(self, cx: &App) -> Hsla {
        match self {
            Self::Link(Connection::Connected | Connection::Connecting | Connection::Stopped) => {
                cx.theme().muted_foreground
            }
            Self::Link(Connection::Outdated | Connection::Unreachable)
            | Self::UnreachableSince(_) => self.color(cx),
        }
    }
}
