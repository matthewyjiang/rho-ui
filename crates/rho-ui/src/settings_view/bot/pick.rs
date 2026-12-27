//! The palette that adds something to a bot: a channel to answer in, or an
//! account or a folder to one of its channels, or chooses a channel's lead.
//! It opens at once and lists what it offers when the daemon has answered.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    command::{Command, CommandItem, CommandState},
    dialog::DialogEntrance,
    h_flex,
    spinner::Spinner,
    tag::Tag,
    v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, AsyncWindowContext, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::{BotChannelChange, BotClient, DaemonError};

use crate::{
    bot::{BotKey, Bots},
    design::space,
    failure,
    machines::MachineTag,
    pull_requests::not_connected,
};

/// The palette's width, in rems.
const WIDTH_REMS: f32 = 30.;

/// The most of a row a machine's name takes.
pub(super) const MACHINE_WIDTH: Rems = rems(8.);

/// Something to add, and the change that does.
#[derive(Clone)]
pub(super) struct Choice {
    pub(super) icon: Lucide,
    /// Its name, which another may share.
    pub(super) label: SharedString,
    /// What tells it from another of its name.
    pub(super) detail: Option<SharedString>,
    pub(super) tag: Option<&'static str>,
    /// The machine it is on, where that tells something.
    pub(super) machine: Option<MachineTag>,
    /// Its own id, for its row.
    pub(super) id: String,
    pub(super) channel: String,
    pub(super) change: BotChannelChange,
}

/// What the palette offers.
enum Offers {
    Reading,
    Failed(SharedString),
    Read(Vec<Choice>),
}

/// What the palette says.
#[derive(Clone, Copy)]
pub(super) struct Words {
    pub(super) placeholder: &'static str,
    /// With nothing to offer.
    pub(super) nothing: &'static str,
    /// What to know before picking, under the list.
    pub(super) note: Option<&'static str>,
}

struct Picker {
    state: Entity<CommandState>,
    bots: Entity<Bots>,
    key: BotKey,
    revision: std::rc::Weak<()>,
    offers: Offers,
    words: Words,
}

/// Opens the palette for what `read` offers of `machine`'s bot.
pub(super) fn open(
    bots: &Entity<Bots>,
    machine: &BotKey,
    words: Words,
    window: &mut Window,
    cx: &mut App,
    read: impl AsyncFnOnce(BotClient, &mut AsyncWindowContext) -> Result<Vec<Choice>, DaemonError>
        + 'static,
) {
    let Some(daemon) = bots.read(cx).client(machine) else {
        failure::explain(not_connected(&machine.machine), window, cx);
        return;
    };
    let view = cx.new(|cx| {
        cx.spawn_in(window, async move |this, cx| {
            let read = read(daemon, cx).await;
            let _ = this.update_in(cx, |this: &mut Picker, window, cx| {
                // Enter alone doesn't take the lead away.
                let removes = |choice: &Choice| choice.change == BotChannelChange::Lead(None);
                if matches!(&read, Ok(choices) if choices.first().is_some_and(removes)) {
                    this.state
                        .update(cx, |state, cx| state.set_selected_index(None, window, cx));
                }
                this.offers = match read {
                    Ok(choices) => Offers::Read(choices),
                    Err(error) => Offers::Failed(error.to_string().into()),
                };
                cx.notify();
            });
        })
        .detach();
        Picker {
            state: cx.new(|cx| CommandState::new(window, cx)),
            bots: bots.clone(),
            key: machine.clone(),
            revision: bots.read(cx).revision(machine),
            offers: Offers::Reading,
            words,
        }
    });
    let state = view.read(cx).state.clone();
    crate::confirm::open_dialog(window, cx, move |dialog, window, _| {
        let view = view.clone();
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * WIDTH_REMS)
            .p_0();
        crate::confirm::holding(dialog, move || view.clone())
    });
    state.update(cx, |state, cx| state.focus(window, cx));
}

impl Picker {
    /// Adds the one at `row`, and closes.
    fn add(&self, row: usize, window: &mut Window, cx: &mut App) {
        let Offers::Read(choices) = &self.offers else {
            return;
        };
        let Some(choice) = choices.get(row) else {
            return;
        };
        if self.revision.upgrade().is_none() {
            window.close_dialog(cx);
            failure::explain("This bot changed. Try again.", window, cx);
            return;
        }
        let failed = match choice.change {
            BotChannelChange::Lead(None) => "Couldn't remove the lead".to_owned(),
            BotChannelChange::Lead(Some(_)) => format!("Couldn't make {} the lead", choice.label),
            _ => format!("Couldn't add {}", choice.label),
        };
        self.bots.update(cx, |bots, cx| {
            bots.change(
                &self.key,
                &choice.channel,
                choice.change.clone(),
                failed,
                window,
                cx,
            );
        });
        window.close_dialog(cx);
    }
}

fn item(choice: &Choice) -> CommandItem {
    let (icon, label, detail, tag) = (
        choice.icon,
        choice.label.clone(),
        choice.detail.clone(),
        choice.tag,
    );
    let machine = choice.machine.clone();
    let id = SharedString::from(format!("bot-pick-{}", choice.id));
    CommandItem::new()
        .label(label.clone())
        .keywords(
            detail
                .clone()
                .into_iter()
                .chain(machine.iter().map(|on| on.label.clone())),
        )
        .child(move |_, cx| {
            h_flex()
                .id(id.clone())
                .test_support()
                .aria_label(label.clone())
                .w_full()
                .gap(space::SIBLING)
                .child(Icon::new(icon).small().flex_shrink_0())
                .child(div().min_w_0().truncate().child(label.clone()))
                .children(tag.map(|tag| Tag::secondary().small().flex_shrink_0().child(tag)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .children(detail.clone()),
                )
                .children(machine.clone().map(|machine| {
                    let id = SharedString::from(format!("{id}-machine"));
                    machine.element(id, Some(MACHINE_WIDTH), cx.theme())
                }))
        })
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let (items, said, reading) = match &self.offers {
            Offers::Reading => (Vec::new(), "Loading…".into(), true),
            Offers::Failed(why) => (Vec::new(), why.clone(), false),
            Offers::Read(choices) if choices.is_empty() => {
                (Vec::new(), self.words.nothing.into(), false)
            }
            Offers::Read(choices) => (
                choices.iter().map(item).collect(),
                "No matches".into(),
                false,
            ),
        };
        // Weak: Kit's state keeps this callback, and this view keeps it.
        let view = cx.weak_entity();
        let command = Command::new(&self.state)
            .bordered(false)
            .placeholder(self.words.placeholder)
            .max_h(rems(20.))
            .items(items)
            .empty(move |_, _, cx| {
                h_flex()
                    .id("bot-pick-status")
                    .test_support()
                    .aria_label(said.clone())
                    .p_4()
                    .gap(space::SIBLING)
                    .justify_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .children(reading.then(|| Spinner::new().small()))
                    .child(SharedString::clone(&said))
            })
            .on_confirm(move |index, window, cx| {
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| this.add(index.row, window, cx));
                }
            });
        let note = self.words.note.map(|note| {
            div()
                .px_4()
                .py_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(note)
        });
        v_flex().child(command).children(note)
    }
}
