//! The button in a session's title bar for the triggers that run in it, and
//! its menu: per trigger, how it stands, and what can be done to it.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, rems, Anchor, AnyElement, App, Entity, Hsla, IntoElement,
    ParentElement as _, Rems, SharedString, Styled as _, Window,
};
use rho_ui_core::ListedTrigger;

use super::{last_ran, next_runs, when, Ask, Standing, Triggers};
use crate::{
    confirm::{Confirmation, Stakes},
    design::{space, Touch as _, CHROME},
    machines::{MachineId, SessionKey},
    menus::DropdownMenu as _,
    status_mark::{Mark, StatusMark},
    title_bar::Step,
};

/// The widest a trigger's name shows on the button: 160 px, about 22
/// letters, so a long one leaves the bar to the title.
const NAME_WIDTH: Rems = rems(10.);

/// The widest the menu's text runs before it wraps: 288 px, which a phone's
/// 390 has room for.
const TEXT_WIDTH: Rems = rems(18.);

/// The button of `session`'s title bar for the triggers that run in it,
/// named by the one or counting several, and with a dot in the color of
/// the most pressing that asks for the person. An icon alone where `step` leaves
/// the bar short of room. `None` when none runs in it.
pub(crate) fn title_button(
    triggers: &Entity<Triggers>,
    session: &SessionKey,
    step: Step,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let mut names = Vec::new();
    // Of those that have a color: one that runs hides no other's failure.
    let mut pressing: Option<(Standing<'_>, Hsla)> = None;
    let mut spoken = Vec::new();
    for listed in triggers.read(cx).in_session(session) {
        let standing = Standing::of(listed);
        if let Some(color) = standing.alert(cx.theme()) {
            if pressing.is_none_or(|(most, _)| standing < most) {
                pressing = Some((standing, color));
            }
        }
        let name = &listed.trigger.name;
        names.push(SharedString::from(name.clone()));
        spoken.push(match standing.label() {
            Some(label) => format!("{name}, {label}"),
            None => name.clone(),
        });
    }
    let label = match names.as_slice() {
        [] => return None,
        [one] => one.clone(),
        several => format!("{} triggers", several.len()).into(),
    };
    let icon = Icon::new(Lucide::Zap).small();
    let icon = match pressing {
        Some((_, color)) => StatusMark::new(icon, Mark::Dot(color)).into_any_element(),
        None => icon.into_any_element(),
    };
    let content = h_flex().gap(space::PART).child(icon);
    let button = Button::new("title-triggers")
        .ghost()
        .with_size(CHROME)
        .touch_area(window)
        .accessibility_label(format!("Triggers: {}", spoken.join("; ")))
        .child(content.when(!step.is_compact(), |content| {
            content.child(div().max_w(NAME_WIDTH).truncate().child(label))
        }));
    let (triggers, machine) = (triggers.clone(), session.machine.clone());
    let menu = button.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
        // A failed check's words may be long, on a small window.
        let menu = menu.scrollable(true);
        names.iter().enumerate().fold(menu, |menu, (ix, name)| {
            let menu = if ix > 0 { menu.separator() } else { menu };
            items(menu, &triggers, &machine, name, cx)
        })
    });
    Some(menu.into_any_element())
}

/// `menu` with the items of `machine`'s trigger `name`.
fn items(
    menu: PopupMenu,
    triggers: &Entity<Triggers>,
    machine: &MachineId,
    name: &SharedString,
    cx: &App,
) -> PopupMenu {
    let state = triggers.read(cx);
    let listed = state.get(machine, name);
    let paused = listed.is_some_and(|listed| listed.trigger.paused);
    let runs = listed.is_some_and(|listed| Standing::of(listed) == Standing::Running)
        || state.asked(machine, name, Ask::Run);
    let facts = {
        // Read each time it is drawn, as a run may start or end while the
        // menu is open.
        let (triggers, machine, of) = (triggers.clone(), machine.clone(), name.clone());
        PopupMenuItem::element(move |_, cx| {
            let listed = triggers.read(cx).get(&machine, &of);
            div().children(listed.map(|listed| facts(listed, cx)))
        })
        .accessibility_label(name.clone())
        .disabled(true)
    };
    let item = |label: &'static str, icon: Lucide, ask: Ask| {
        let (triggers, machine, name) = (triggers.clone(), machine.clone(), name.clone());
        PopupMenuItem::new(label)
            .icon(Icon::new(icon))
            .on_click(move |_, window, cx| {
                if ask == Ask::Delete {
                    ask_to_delete(&triggers, &machine, &name, window, cx);
                } else {
                    triggers.update(cx, |triggers, cx| {
                        triggers.ask(&machine, &name, ask, window, cx);
                    });
                }
            })
    };
    menu.item(facts)
        .item(item("Run now", Lucide::Play, Ask::Run).disabled(runs))
        .item(if paused {
            item("Resume", Lucide::RotateCcw, Ask::Resume)
        } else {
            item("Pause", Lucide::Pause, Ask::Pause)
        })
        .item(item("Delete…", Lucide::Trash, Ask::Delete))
}

/// `listed` in a few lines: its name and when it runs, how it stands, with
/// its last and next run, and why.
fn facts(listed: &ListedTrigger, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let standing = Standing::of(listed);
    let runs: Vec<String> = [last_ran(listed), next_runs(listed)]
        .into_iter()
        .flatten()
        .collect();
    let label = standing.label().map(|label| {
        let color = standing.alert(theme).unwrap_or(theme.muted_foreground);
        div().text_color(color).child(label)
    });
    let runs = (!runs.is_empty()).then(|| runs.join(" · "));
    v_flex()
        .max_w(TEXT_WIDTH)
        .py(space::PART)
        .text_color(theme.muted_foreground)
        .child(
            h_flex()
                .gap(space::SIBLING)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.foreground)
                        .child(listed.trigger.name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(when(listed.trigger.when.as_ref())),
                ),
        )
        .children(label)
        .children(standing.why().map(|why| div().child(why)))
        .children(runs.map(|runs| div().child(runs)))
}

/// Asks before deleting `machine`'s trigger `name`.
pub(crate) fn ask_to_delete(
    triggers: &Entity<Triggers>,
    machine: &MachineId,
    name: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let (triggers, machine, name) = (triggers.clone(), machine.clone(), name.clone());
    Confirmation {
        icon: Lucide::Trash,
        stakes: Stakes::Loss,
        title: format!("Delete {name}?").into(),
        consequence: "This can't be undone.".into(),
        confirm: "Delete".into(),
    }
    .ask(window, cx, move |window, cx| {
        triggers.update(cx, |triggers, cx| {
            triggers.ask(&machine, &name, Ask::Delete, window, cx);
        });
    });
}
