//! The bots on a machine's page.

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{BotTarget, ListedBot, MachineBots};

use super::Editors;
use crate::{
    controls::section_heading,
    design::{BODY, GROUP, Icon, SMALL, icon, ink, on_primary, quiet},
    live::Live,
    portrait::{self, Portrait},
};

/// Also the column of the plus.
const FACE: Points = px(36.);

/// The bots of `machine`, which the app calls `label`.
pub(crate) fn section(live: Live, machine: String, label: String) -> impl IntoElement {
    let id = machine.clone();
    let bots = computed(move || {
        live.bots.get();
        live.client.get().machine_bots(&id)
    });
    dynamic(move || {
        let group = view().child(section_heading("Bots").pt(px(24.)).pb(px(4.)));
        let (bots, can_add) = match bots.get()? {
            MachineBots::Reading => return Some(group.child(note("Loading…".into()))),
            MachineBots::Failed => {
                return Some(group.child(note(format!("Can’t read bots on {label}."))));
            }
            MachineBots::TooOld => {
                let words = format!("Update Rho on {label} to add a bot here.");
                return Some(group.child(note(words)));
            }
            MachineBots::Known { bots, can_add } => (bots, can_add),
        };
        Some(
            group
                .children(bots.into_iter().map(|bot| row(&machine, bot)))
                .children(can_add.then(|| add(machine.clone()))),
        )
    })
}

fn note(words: String) -> impl IntoElement {
    text(words)
        .text_size(SMALL)
        .line_height(px(20.))
        .text_color(quiet)
}

fn opens(machine: String, target: BotTarget) -> impl Fn() + 'static {
    let editors = use_context::<Editors>();
    move || {
        if let Some(editors) = editors {
            editors.show(&machine, target.clone());
        }
    }
}

fn row(machine: &str, bot: ListedBot) -> impl IntoElement {
    let portrait = Portrait::from_bot(bot.face, bot.look.as_ref());
    button()
        .accessibility_label(bot.name.clone())
        .when_some(bot.picture_waits.clone(), |row, why| {
            row.accessibility_description(why)
        })
        .min_h(px(60.))
        .flex_row()
        .items_center()
        .gap(GROUP)
        .active(|s| s.opacity(0.65))
        .on_press(opens(machine.to_owned(), BotTarget::Kept(bot.id)))
        .child(
            view()
                .size(FACE)
                .flex_shrink_0()
                .child(portrait::still(108, move || portrait)),
        )
        .child(
            view()
                .flex_1()
                .when(bot.picture_waits.is_some(), |words| words.py(px(9.)))
                .child(
                    text(bot.name)
                        .text_size(BODY)
                        .line_height(px(22.))
                        .text_color(ink),
                )
                .children(bot.picture_waits.map(note)),
        )
        // Its tip, not its empty square, ends at the margin.
        .child(view().mr(px(-5.)).child(icon(Icon::Folded, 16., quiet)))
}

fn add(machine: String) -> impl IntoElement {
    let plus = view()
        .size(px(24.))
        .rounded(px(12.))
        .items_center()
        .justify_center()
        .bg(|| theme().primary)
        .child(icon(Icon::Plus, 16., on_primary));
    button()
        .accessibility_label("Add bot")
        .min_h(px(52.))
        .flex_row()
        .items_center()
        .gap(GROUP)
        .active(|s| s.opacity(0.65))
        .on_press(opens(machine, BotTarget::New))
        .child(view().w(FACE).items_center().flex_shrink_0().child(plus))
        .child(
            text("Add bot")
                .flex_1()
                .text_size(BODY)
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink),
        )
}
