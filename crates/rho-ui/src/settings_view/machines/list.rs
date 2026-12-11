//! The Machines page's list of machines: a row for each, this machine
//! first, then the others as the settings list them. A row shows the
//! machine's icon and name, "This machine" on this one, and how it is
//! doing, with the devices paired with it under it ([`devices::nested`]);
//! picking it shows the machine in the inspector.
//!
//! The rows come from the settings, not [`Machines`]: in a browser, the app
//! reaches no bridge machine, so [`Machines`] leaves it out, and the page
//! still edits it. [`Machines`] says how each is doing.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Rems, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};

use super::{devices, devices::DeviceFields, Inspected, SettingsView};
use crate::design::space;
use crate::machines::{
    Connection, KnownDaemons, MachineId, MachineStatus, Machines, Presence, Reach, RemoteMachine,
};
use crate::settings::Settings;

/// The list beside the inspector: wide enough for a machine's name beside
/// its icon and "This machine", and the inspector keeps the rest.
pub(super) const WIDTH: Rems = rems(14.);

/// Every machine the settings list, each with its `devices`, the machine
/// `inspected` shown selected; picking another shows it in the inspector.
/// It fills the page until the inspector opens beside it.
pub(super) fn machine_list(
    machines: &Machines,
    inspected: Option<&Inspected>,
    devices: &DeviceFields,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> impl IntoElement {
    let settings = cx.global::<Settings>();
    let ids =
        std::iter::once(MachineId::local()).chain(settings.machines.iter().map(RemoteMachine::id));
    let picked = match inspected {
        Some(Inspected::Machine(id) | Inspected::Client(id, _) | Inspected::Clients(id)) => {
            Some(id)
        }
        _ => None,
    };
    v_flex()
        .id("machine-list")
        .map(|list| {
            if inspected.is_some() {
                list.w(WIDTH).flex_shrink_0()
            } else {
                list.w_full()
            }
        })
        .gap(space::PART)
        .children(ids.map(|id| {
            v_flex()
                .child(row(&id, machines, picked, view, cx))
                .children(devices::nested(&id, devices, cx))
        }))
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
        .accessibility_label(spoken_label(id, cx))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .child(
                    cx.global::<Settings>()
                        .icon(id)
                        .with_status(Size::Medium, state(machines, id, cx).color(cx)),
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
                this.inspect(Some(Inspected::Machine(picked.clone())), cx);
            });
        })
}

/// What assistive technology calls `id`: its name, with its ID after it
/// where another machine in the settings has the same name, as
/// [`Machines::spoken_label`] says it of the machines the app reaches.
pub(super) fn spoken_label(id: &MachineId, cx: &App) -> String {
    let settings = cx.global::<Settings>();
    let name = label(id, cx);
    let names = std::iter::once(MachineId::local())
        .chain(settings.machines.iter().map(RemoteMachine::id))
        .filter(|other| label(other, cx) == name)
        .count();
    if names > 1 {
        format!("{name} ({id})")
    } else {
        name.to_string()
    }
}

/// The accessible name of `action` on machine `id`, as
/// [`Machines::control_name`] says it, after [`spoken_label`].
pub(super) fn control_name(action: &str, id: &MachineId, cx: &App) -> SharedString {
    let action = action.trim_end_matches('…');
    format!("{action} on {}", spoken_label(id, cx)).into()
}

/// How machine `id` is doing, then how it is reached and the Rho it runs,
/// on one line. `kind` begins its element ID, which tests read it by.
pub(super) fn state_line(
    id: &MachineId,
    machines: &Machines,
    kind: &str,
    cx: &App,
) -> impl IntoElement {
    let state = state(machines, id, cx);
    let words = state.words();
    let over = match cx
        .global::<Settings>()
        .machine(id.as_str())
        .map(|machine| &machine.reach)
    {
        Some(Reach::Ssh { .. }) => Some("ssh"),
        Some(Reach::Bridge { .. }) => Some("bridge"),
        None => None,
    };
    let version = match machines.status(id) {
        Some(MachineStatus::Ready { version, .. }) => Some(format!("Rho {version}")),
        _ => None,
    };
    let rest: Vec<String> = over.map(str::to_owned).into_iter().chain(version).collect();
    let rest = match (&words, rest.is_empty()) {
        (_, true) => None,
        (Some(_), false) => Some(format!("· {}", rest.join(" · "))),
        (None, false) => Some(rest.join(" · ")),
    };
    let muted = cx.theme().muted_foreground;
    h_flex()
        .id(SharedString::from(format!("{kind}-{id}")))
        .test_support()
        .aria_label(SharedString::from(words.clone().unwrap_or_default()))
        .min_w_0()
        .gap_1()
        .text_sm()
        .text_color(muted)
        .children(words.map(|words| {
            div()
                .flex_shrink_0()
                .text_color(state.text_color(cx))
                .child(words)
        }))
        .children(rest.map(|rest| div().min_w_0().truncate().child(rest)))
}

/// How a machine is doing, in the words the Machines page says it in: its
/// presence, as the sidebar, the picker and the footer say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Is(Presence),
    /// The app doesn't reach it, as a browser reaches no bridge machine:
    /// nothing to say.
    NotReached,
}

/// How machine `id` is doing, as `machines` knows it.
pub(super) fn state(machines: &Machines, id: &MachineId, cx: &App) -> State {
    if machines.get(id).is_none() {
        return State::NotReached;
    }
    State::Is(machines.presence(id, KnownDaemons::of(id, cx).as_ref()))
}

impl State {
    /// Whether Rho UI reaches it.
    pub(super) fn online(self) -> bool {
        self == Self::Is(Presence::Online)
    }

    /// What the page says of it, if anything.
    pub(super) fn words(self) -> Option<String> {
        let Self::Is(presence) = self else {
            return None;
        };
        Some(match presence {
            Presence::Online | Presence::Down(Connection::Connected) => "Online".to_owned(),
            Presence::Asleep(_) | Presence::UnreachableSince(_) => presence.words()?,
            Presence::Down(Connection::Connecting) => "Connecting".to_owned(),
            Presence::Down(Connection::Stopped) => "Stopped".to_owned(),
            Presence::Down(Connection::Outdated) => "Needs update".to_owned(),
            Presence::Down(Connection::Unreachable) => "Unreachable".to_owned(),
        })
    }

    /// The colour of the dot on the machine's icon.
    pub(super) fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Is(presence) => presence.color(cx),
            Self::NotReached => cx.theme().muted_foreground,
        }
    }

    /// The colour of its words: muted unless something is wrong.
    pub(super) fn text_color(self, cx: &App) -> Hsla {
        match self {
            Self::Is(
                Presence::Online
                | Presence::Asleep(_)
                | Presence::Down(
                    Connection::Connected | Connection::Connecting | Connection::Stopped,
                ),
            )
            | Self::NotReached => cx.theme().muted_foreground,
            Self::Is(
                Presence::UnreachableSince(_)
                | Presence::Down(Connection::Outdated | Connection::Unreachable),
            ) => self.color(cx),
        }
    }
}
