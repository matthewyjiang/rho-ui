//! Adds a bot to a machine, or changes one's name and look. An older Rho
//! takes a name only, and one of six faces for a new bot.

mod color;
mod look;
mod pictures;
mod room;
mod section;
#[cfg(test)]
mod tests;
mod tiles;

use std::{rc::Rc, time::Duration};

use nsh_base::{button, input, nav_page, theme};
use nsh_core::{element::text_metrics, prelude::*};
use rho_mobile_core::{BotChange, BotEditor, BotFace, BotSaveError, BotSaved, BotTarget};
use rho_ui_mascot::{Material, Shape};
use tokio::task::spawn_blocking;

use self::{
    look::{Draft, Part, saved},
    pictures::{Pictures, Rank},
    room::{GAP, OVER_BOT, OVER_SAVE, Parts, Plan, Typing, UNDER_BOT},
};
use crate::{
    controls::{self, MARGIN, field_frame, field_height, field_input},
    design::{self, BODY, COMPOSER_FOCUS, GROUP, Icon, SIBLING, SMALL, chat_fill, icon, ink},
    live::Live,
    portrait,
};
pub(crate) use section::section;

const DISCORD: &str = "Update Discord picture";
const TABS: [(Tab, &str); 3] = [
    (Tab::Shape, "Shape"),
    (Tab::Color, "Color"),
    (Tab::Material, "Material"),
];

/// The editor over the app's other pages, and its last message.
#[derive(Clone, Copy)]
pub(crate) struct Editors {
    live: Live,
    open: Signal<Option<Rc<Opening>>>,
    missed_picture: Signal<bool>,
}

struct Opening {
    editor: BotEditor,
    /// What the app calls the machine.
    machine: String,
}

impl Editors {
    pub(crate) fn new(live: Live) -> Self {
        Self {
            live,
            open: signal_with(None, SignalEquals::Never),
            missed_picture: signal(false),
        }
    }

    /// Opens on `target`, unless it is gone by now.
    pub(crate) fn show(self, machine: &str, target: BotTarget) {
        let client = self.live.client.get_untracked();
        let label = self.live.machines().with_untracked(|rows| {
            rows.iter()
                .find(|row| row.saved.id == machine)
                .map(|row| row.saved.label.clone())
        });
        if let (Some(editor), Some(label)) = (client.bot_editor(machine, target), label) {
            dismiss_keyboard();
            self.missed_picture.set(false);
            self.open.set(Some(Rc::new(Opening {
                editor,
                machine: label,
            })));
        }
    }

    pub(crate) fn close(self) {
        if self.open.with_untracked(Option::is_some) {
            self.open.set(None);
        }
    }

    /// Leaves the editor of a machine that was removed.
    pub(crate) fn removed(self, machine: &str) {
        if (self.open).with_untracked(|open| {
            (open.as_ref()).is_some_and(|open| open.editor.machine() == machine)
        }) {
            self.close();
        }
    }

    pub(crate) fn page(self) -> impl IntoElement {
        let leave = move || self.close();
        when(
            move || self.open.with(Option::is_some),
            move || {
                let opening = self.open.get_untracked();
                nav_page()
                    .header_visible(false)
                    .on_dismiss(leave)
                    .children(opening.map(|opening| Editing::new(self, opening).page()))
            },
        )
    }

    /// Says what a closed editor couldn't do.
    pub(crate) fn notice(self) -> impl IntoElement {
        when(
            move || self.missed_picture.get(),
            move || {
                let dismiss = move || self.missed_picture.set(false);
                set_timeout(Duration::from_secs(6), dismiss);
                overlay()
                    .left(|| MARGIN + safe_area().left)
                    .right(|| MARGIN + safe_area().right)
                    // A message box has the bottom safe area in it.
                    .bottom(move || {
                        let open = self.live.open.get();
                        let message_box = open.map_or(px(0.), |open| open.message_box.get());
                        GROUP + (keyboard_height() + message_box).max(safe_area().bottom)
                    })
                    .child(controls::notice(
                        "Saved the look, but couldn’t make the Discord picture.",
                        dismiss,
                        None::<View>,
                    ))
            },
        )
    }

    /// The chat menu's way in, as its words and where it goes.
    pub(crate) fn of_chat(self, machine: &str, session: &str) -> Option<(&'static str, BotTarget)> {
        self.live.bots.get();
        self.live.machines().with(|_| ());
        let client = self.live.client.get();
        let target = client.bot_in(machine, session)?;
        let words = if client.saves_looks(machine) {
            "Edit bot"
        } else {
            "Rename bot"
        };
        Some((words, target))
    }
}

/// What the page is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Add,
    /// `Add` for an older Rho.
    AddFace,
    Edit,
    Rename,
}

impl Asks {
    fn of(editor: &BotEditor) -> Self {
        match (editor.bot(), editor.looks()) {
            (None, true) => Self::Add,
            (None, false) => Self::AddFace,
            (Some(_), true) => Self::Edit,
            (Some(_), false) => Self::Rename,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Add | Self::AddFace => "Add bot",
            Self::Edit => "Edit bot",
            Self::Rename => "Rename bot",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Add | Self::AddFace => "Add",
            Self::Edit => "Save",
            Self::Rename => "Rename",
        }
    }

    fn looks(self) -> bool {
        matches!(self, Self::Add | Self::Edit)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Shape,
    Color,
    Material,
}

#[derive(Clone, Debug, PartialEq)]
enum Problem {
    NoName,
    Save(String),
}

/// What one page holds.
#[derive(Clone, Copy)]
struct Editing {
    editors: Editors,
    opening: Stored<Rc<Opening>>,
    asks: Asks,
    first: Draft,
    draft: Signal<Draft>,
    /// What the tiles show: `draft`, but not while the depth is dragged.
    tiles: Signal<Draft>,
    face: Signal<BotFace>,
    name: Signal<String>,
    /// His own choice, once he made one.
    on_discord: Signal<Option<bool>>,
    problem: Signal<Option<Problem>>,
    saving: Signal<bool>,
    /// Whether the sheet for a color is open, and for which one.
    coloring: Signal<bool>,
    part: Signal<Part>,
    /// Whether the name has the focus.
    naming: Signal<bool>,
    /// Whether the keyboard is up for the name.
    typing: Memo<bool>,
    plan: Memo<Plan>,
}

impl Editing {
    fn new(editors: Editors, opening: Rc<Opening>) -> Self {
        let asks = Asks::of(&opening.editor);
        let bot = opening.editor.bot();
        let first = Draft::new(bot.as_ref());
        let on_discord = opening.editor.on_discord();
        let naming = signal(false);
        Self {
            editors,
            opening: stored(opening),
            asks,
            first,
            draft: signal(first),
            tiles: signal(first),
            face: signal(BotFace::Chat),
            name: signal(bot.map_or_else(String::new, |bot| bot.name)),
            on_discord: signal(None),
            problem: signal(None),
            saving: signal(false),
            coloring: signal(false),
            part: signal(Part::Body),
            naming,
            typing: computed(move || naming.get() && keyboard_height() > px(0.)),
            plan: computed(move || {
                let height = window().height - safe_area().top - bottom_inset();
                let parts = parts(on_discord);
                match asks {
                    Asks::Add | Asks::Edit => Plan::new(height, parts, font_scale()),
                    Asks::Rename => Plan::plain(height, parts, px(0.)),
                    // Two rows of faces, 72 high.
                    Asks::AddFace => Plan::plain(height, parts, GAP + px(150.)),
                }
            }),
        }
    }

    fn change(self, to: impl FnOnce(Draft) -> Draft) {
        self.problem.set(None);
        self.draft.set(to(self.draft.get_untracked()));
        self.settle();
    }

    /// Changes the big bot alone: the tiles follow once he lets go.
    fn drag_depth(self, depth: u8) {
        self.problem.set(None);
        self.draft.update(|draft| *draft = draft.with_depth(depth));
    }

    fn settle(self) {
        self.tiles.set(self.draft.get_untracked());
    }

    fn pick_face(self, face: BotFace) {
        self.problem.set(None);
        self.face.set(face);
    }

    fn changed(self) -> bool {
        self.draft.get().changed(self.first)
    }

    fn picked(self) -> (Option<Shape>, Option<Material>) {
        self.draft.get().picked(self.first)
    }

    /// Whether the look on screen is the bot's, and not one that stands in
    /// for what this app can't draw.
    fn can_send_picture(self) -> bool {
        self.changed()
            || self.opening.with(|opening| {
                let look = opening.editor.bot().and_then(|bot| bot.look);
                look.is_none_or(|look| look == saved(self.first.look()))
            })
    }

    fn sends_picture(self) -> bool {
        self.opening.with(|opening| opening.editor.on_discord())
            && self.can_send_picture()
            && self.on_discord.get().unwrap_or_else(|| self.changed())
    }

    /// What is left of the page while the keyboard is up for the name.
    fn over_keyboard(self) -> Option<Typing> {
        self.typing.get().then(|| {
            let height = window().height - safe_area().top - keyboard_height();
            self.plan.get().typing(height, parts(false))
        })
    }

    fn bot_size(self) -> Points {
        self.over_keyboard()
            .map_or_else(|| self.plan.get().bot, |typing| typing.bot)
    }

    /// Where the name field ends while the page isn't scrolled.
    fn name_bottom(self) -> Points {
        safe_area().top
            + room::header_height()
            + OVER_BOT
            + self.plan.get().bot
            + UNDER_BOT
            + field_height()
    }

    fn save(self) {
        if self.saving.get_untracked() {
            return;
        }
        let name = self.name.get_untracked().trim().to_owned();
        if name.is_empty() {
            self.fail(Problem::NoName);
            return;
        }
        self.problem.set(None);
        dismiss_keyboard();
        let look = self.draft.get_untracked().look();
        let on_discord = untracked(|| self.sends_picture());
        let sends_look = match self.asks {
            Asks::Add => true,
            Asks::Edit => on_discord || untracked(|| self.changed()),
            Asks::AddFace | Asks::Rename => false,
        };
        let change = BotChange {
            name,
            face: self.face.get_untracked(),
            look: sends_look.then(|| saved(look)),
            on_discord,
        };
        let opening = self.opening.get();
        let client = self.editors.live.client.get_untracked();
        self.saving.set(true);
        spawn(async move {
            let draw = async move {
                let drawn = spawn_blocking(move || rho_ui_mascot::discord_png(&look)).await;
                drawn.map_err(|error| error.to_string())?
            };
            match client.save_bot(&opening.editor, change, draw).await {
                Ok(saved) => {
                    if saved == BotSaved::WithoutPicture {
                        self.editors.missed_picture.set(true);
                    }
                    self.editors.close();
                }
                Err(error) => {
                    self.saving.set(false);
                    self.fail(Problem::Save(match error {
                        BotSaveError::NotConnected => {
                            format!("Not connected to {}.", opening.machine)
                        }
                        error => error.to_string(),
                    }));
                }
            }
        });
    }

    fn fail(self, problem: Problem) {
        // NSH's live regions don't reach VoiceOver on an iPhone.
        announce_for_accessibility(problem.words());
        self.problem.set(Some(problem));
    }

    fn page(self) -> View {
        let pictures = Pictures::new();
        let page = element_ref();
        let was = stored(false);
        effect(move || {
            let up = self.typing.get();
            if was.with(|was| std::mem::replace(was, up)) != up && !untracked(reduce_motion) {
                page.animate_layout(COMPOSER_FOCUS);
            }
        });
        let viewport = signal(px(0.));
        let scrolls = move || self.plan.get().scrolls && !self.typing.get();
        let mut body = view()
            .style_with(move |s| {
                if scrolls() || viewport.get() == px(0.) {
                    s
                } else {
                    s.h(viewport.get())
                }
            })
            .child(self.bot(pictures))
            .child(self.name_field());
        match self.asks {
            Asks::Add | Asks::Edit => body = body.child(self.choices(pictures, scrolls)),
            Asks::AddFace => {
                body = body.child(
                    view()
                        .pt(GAP)
                        .style_when(move || self.typing.get(), |s| s.hidden())
                        .child(tiles::faces(self, pictures)),
                );
            }
            Asks::Rename => {}
        }
        view()
            .element_ref(&page)
            .flex_1()
            .bg(|| theme().background)
            .pt(|| safe_area().top)
            .child(self.header())
            .child(
                scroll()
                    .flex_1()
                    .scrollable(scrolls)
                    .bounces(false)
                    .keyboard_taps(KeyboardTaps::Handled)
                    .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size.height))
                    .child(body),
            )
            .child(self.footer())
            .child(when(move || self.asks.looks(), move || color::sheet(self)))
    }

    fn header(self) -> impl IntoElement {
        const CANCEL: &str = "Cancel";
        let title = self.asks.title();
        // In the middle of the screen, unless it would touch the button.
        let centered = move || {
            let size = BODY.0 * font_scale();
            let cancel = text_metrics(&format!("{size}px system-ui"), CANCEL).width;
            let title = text_metrics(&format!("600 {size}px system-ui"), title).width;
            let side = safe_area().left.max(safe_area().right) + MARGIN + cancel + GROUP;
            side * 2. + title <= window().width
        };
        view()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .min_h(room::header_height)
            .style_when(
                move || self.over_keyboard().is_some_and(|typing| !typing.header),
                |s| s.hidden(),
            )
            .child(
                view()
                    .flex_row()
                    .style_when(centered, |s| s.flex_1())
                    .child(
                        button()
                            .accessibility_label(CANCEL)
                            .min_h(|| room::header_height().max(px(44.)))
                            .justify_center()
                            .pl(|| safe_area().left + MARGIN)
                            .pr(GROUP)
                            .active(|s| s.opacity(0.65))
                            .on_press(move || self.editors.close())
                            .child(
                                text(CANCEL)
                                    .text_size(BODY)
                                    .line_height(px(22.))
                                    .text_color(ink),
                            ),
                    ),
            )
            .child(
                text(title)
                    .role(AccessibilityRole::Header)
                    .flex_shrink_1()
                    .text_size(BODY)
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .number_of_lines(1),
            )
            .child(view().style_when(centered, |s| s.flex_1()))
    }

    fn bot(self, pictures: Pictures) -> impl IntoElement {
        let look = move || match self.asks {
            Asks::AddFace => portrait::original(self.face.get()),
            Asks::Add | Asks::Edit | Asks::Rename => self.draft.get().look(),
        };
        view()
            .style_when(move || self.bot_size() == px(0.), |s| s.hidden())
            .items_center()
            .flex_shrink_0()
            .pt(OVER_BOT)
            .pb(UNDER_BOT)
            .child(
                pictures
                    .view(move || self.plan.get().bot, || Rank::Big, look)
                    .size(move || self.bot_size()),
            )
            .child(when(
                move || self.asks.looks(),
                move || {
                    button()
                        .accessibility_label("Surprise me")
                        .disabled(move || self.saving.get())
                        .on_press(move || {
                            haptic(Haptic::Impact(HapticImpact::Light));
                            self.change(Draft::surprise);
                        })
                        .absolute()
                        .right(|| safe_area().right + MARGIN)
                        // Beside the bot's feet.
                        .bottom(UNDER_BOT + px(18.))
                        .size(px(44.))
                        .rounded(px(22.))
                        .items_center()
                        .justify_center()
                        .bg(chat_fill)
                        .active(|s| s.opacity(0.65))
                        .child(icon(Icon::Dice, 20., ink))
                },
            ))
    }

    fn name_field(self) -> impl IntoElement {
        let field = element_ref();
        view()
            .element_ref(&field)
            .flex_shrink_0()
            .pl(|| safe_area().left + MARGIN)
            .pr(|| safe_area().right + MARGIN)
            .child(
                field_frame(
                    chat_fill,
                    move || self.naming.get(),
                    move || self.problem.with(|p| *p == Some(Problem::NoName)),
                )
                .child(
                    field_input(input())
                        .test_id("bot-name")
                        .label("Name")
                        .placeholder("Name")
                        .disabled(move || self.saving.get())
                        .return_key_type(ReturnKeyType::Done)
                        .value(self.name)
                        .on_change(move |text: &str| {
                            self.problem.set(None);
                            self.name.set(text.to_owned());
                        })
                        .on_focus(move || self.naming.set(true))
                        .on_blur(move || self.naming.set(false)),
                ),
            )
            .child(dynamic(move || {
                let words = self.problem.get()?.words();
                Some(
                    text(words)
                        .on_layout(move |_: &Bounds<Points>| field.reveal(RevealOptions::default()))
                        .pt(px(6.))
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(|| theme().destructive),
                )
            }))
    }

    fn choices(
        self,
        pictures: Pictures,
        scrolls: impl Fn() -> bool + Copy + 'static,
    ) -> impl IntoElement {
        let tab = signal(Tab::Shape);
        let sides = |inner: View| inner.pl(|| safe_area().left).pr(|| safe_area().right);
        view()
            .style_with(move |s| {
                if self.typing.get() {
                    s.hidden()
                } else if scrolls() {
                    s
                } else {
                    s.flex_1().min_h(px(0.))
                }
            })
            .child(
                sides(view()).pt(GAP).flex_shrink_0().child(
                    controls::segmented(&TABS, move || tab.get(), tabs_fit, move |to| tab.set(to))
                        .mx(MARGIN),
                ),
            )
            .child(
                scroll()
                    .scrollable(move || !scrolls())
                    .bounces(false)
                    .mt(GAP)
                    .style_with(move |s| {
                        if scrolls() {
                            let tiles = self.plan.get().tiles;
                            s.h(match tab.get() {
                                Tab::Shape => tiles.shapes,
                                Tab::Color => tiles.colors,
                                Tab::Material => tiles.materials,
                            })
                        } else {
                            s.flex_1()
                        }
                    })
                    .child(sides(view()).child(dynamic(move || match tab.get() {
                        Tab::Shape => tiles::shapes(self, pictures).into_element(),
                        Tab::Color => tiles::colors(self).into_element(),
                        Tab::Material => tiles::materials(self, pictures).into_element(),
                    }))),
            )
    }

    fn footer(self) -> impl IntoElement {
        let verb = self.asks.verb();
        let on_discord = self.opening.with(|opening| opening.editor.on_discord());
        view()
            .flex_shrink_0()
            .pl(|| safe_area().left + MARGIN)
            .pr(|| safe_area().right + MARGIN)
            .pb(move || {
                if self.typing.get() {
                    keyboard_height() + GAP
                } else {
                    bottom_inset()
                }
            })
            .children(on_discord.then(|| {
                view()
                    .pt(GAP)
                    .style_when(move || self.typing.get(), |s| s.hidden())
                    .child(
                        controls::check_row(
                            DISCORD,
                            move || self.sends_picture(),
                            move |on| {
                                self.problem.set(None);
                                self.on_discord.set(Some(on));
                            },
                        )
                        .disabled(move || self.saving.get() || !self.can_send_picture())
                        .opacity(move || if self.can_send_picture() { 1_f32 } else { 0.5 }),
                    )
            }))
            .child(
                view()
                    .pt(OVER_SAVE)
                    .style_when(
                        move || self.over_keyboard().is_some_and(|typing| !typing.save),
                        |s| s.hidden(),
                    )
                    .child(
                        design::main_button(verb.into(), None)
                            // The icon comes before the word.
                            .flex_row_reverse()
                            .gap(SIBLING)
                            .disabled(move || self.saving.get())
                            .opacity(move || if self.saving.get() { 0.5 } else { 1_f32 })
                            .on_press(move || self.save())
                            .child(when(
                                move || self.saving.get(),
                                || {
                                    image(asset!("rows/circle-dashed.svg"))
                                        .size(px(20.))
                                        .tint_color(design::on_primary)
                                        .when(!reduce_motion(), |image| image.animate_spin())
                                },
                            )),
                    ),
            )
    }
}

impl Problem {
    fn words(&self) -> String {
        match self {
            Self::NoName => "Name it.".into(),
            Self::Save(why) => why.clone(),
        }
    }
}

fn bottom_inset() -> Points {
    match safe_area().bottom {
        none if none == px(0.) => px(12.),
        home_bar => home_bar,
    }
}

fn tabs_fit() -> bool {
    controls::segments_fit(&TABS.map(|(_, label)| label), room::width())
}

/// The heights of the page's parts at this text size.
fn parts(on_discord: bool) -> Parts {
    let line = px(22.) * font_scale();
    let discord = || {
        let font = format!("{}px system-ui", BODY.0 * font_scale());
        let words = room::width() - px(20.) - GROUP;
        let lines = (text_metrics(&font, DISCORD).width / words).ceil();
        px(44.).max(line * lines)
    };
    Parts {
        header: room::header_height(),
        name: field_height(),
        tabs: controls::segments_height(TABS.len(), tabs_fit()),
        discord: on_discord.then(discord),
        save: room::button_height(),
    }
}
