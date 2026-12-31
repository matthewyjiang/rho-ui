//! A menu belongs to the mounted message, not a list position reused by another row.
use std::{rc::Rc, time::SystemTime};

use nsh_base::{EmojiPickerEvent, SheetEvent, button, emoji_picker, sheet, theme};
use nsh_core::{
    AccessibilityActionDef, AccessibilityState, Haptic, HapticImpact, element::modal, prelude::*,
};
use rho_mobile_core::MessageActions;
use rho_ui_core::chat::QUICK;

use crate::{
    design::{self, Icon, icon, ink, quiet},
    session::Open,
};

pub(crate) const MENU_MS: f32 = 200.;

/// A held bubble presses in until the menu opens. NSH reports a finger in a
/// scroll view after 130 ms and a long press after 500, UIKit's own time. So
/// this starts 200 ms after touch, past a tap or a flick. Its last 150 ms
/// would fall after the long press, so that the bubble is still going in when
/// the menu lets it go, not resting.
const PRESS_DELAY_MS: f32 = 70.;
const PRESS_MS: f32 = 450.;
const PRESS_SCALE: f32 = 0.96;

#[derive(Clone, Copy)]
pub(crate) struct Menu {
    current: Signal<Option<Dialog>>,
    pub editor: ElementRef,
    owner: Owner,
}

#[derive(Clone)]
enum Dialog {
    Opening(Rc<Message>),
    Choices(Rc<Message>, Points),
    Picker(Rc<Message>),
    Select(Rc<Message>),
}

impl Dialog {
    fn message(&self) -> &Rc<Message> {
        match self {
            Self::Opening(m) | Self::Choices(m, _) | Self::Picker(m) | Self::Select(m) => m,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Hold {
    message: Stored<Rc<Message>>,
    /// A finger is down and the menu hasn't opened for it.
    pressed: Signal<bool>,
}

struct Message {
    open: Open,
    entry: Option<u32>,
    anchor: ElementRef,
    mine: bool,
    time: Option<SystemTime>,
    text: String,
    mark: Option<super::Mark>,
}

#[derive(Clone)]
enum Command {
    Reply,
    Copy,
    Select,
    Id,
    More,
    Emoji(String),
}

impl Command {
    fn label(&self) -> &'static str {
        match self {
            Self::Reply => "Reply",
            Self::Copy => "Copy text",
            Self::Select => "Select text",
            Self::Id => "Copy message ID",
            Self::More => "More emoji",
            Self::Emoji(value) => emoji_name(value),
        }
    }
}

fn emoji_name(value: &str) -> &'static str {
    nsh_base::EMOJI_DATA
        .lines()
        .find_map(|line| {
            let mut fields = line.split('\t');
            (fields.next()? == value).then(|| fields.nth(3)).flatten()
        })
        .unwrap_or("Emoji")
}

impl Message {
    fn actions(&self) -> Option<MessageActions> {
        let (machine, session) = self.open.target.get_untracked();
        self.open
            .client
            .get_untracked()
            .message_actions(&machine, &session, self.entry?)
    }

    /// The reaction this person gave it.
    fn current(&self) -> Option<String> {
        self.mark?.with(|mark| {
            mark.as_ref()
                .filter(|mark| mark.mine)
                .map(|mark| mark.shown.clone())
        })
    }

    fn commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        let actions = self.actions();
        if actions.as_ref().is_some_and(|a| a.react) {
            commands.extend(QUICK.map(|emoji| Command::Emoji(emoji.to_owned())));
            if let Some(emoji) = self.current().filter(|e| !QUICK.contains(&e.as_str())) {
                commands.push(Command::Emoji(emoji));
            }
            commands.push(Command::More);
        }
        if actions.as_ref().is_some_and(|a| a.reply.is_some())
            && self.open.writable()
            && !self.open.editor_locked()
        {
            commands.push(Command::Reply);
        }
        if !self.text.is_empty() {
            commands.extend([Command::Copy, Command::Select]);
        }
        if actions.is_some() {
            commands.push(Command::Id);
        }
        commands
    }

    fn apply(self: &Rc<Self>, command: Command) {
        let menu = self.open.menu;
        menu.close();
        match command {
            Command::Reply => {
                if let Some(reply) = self.actions().and_then(|a| a.reply)
                    && self.open.edit_reply(Some(reply))
                {
                    menu.editor.focus();
                }
            }
            Command::Id => {
                if let Some(a) = self.actions() {
                    drop(set_clipboard_text(a.copy_id));
                }
            }
            Command::Copy => drop(set_clipboard_text(self.text.clone())),
            Command::Select => menu.current.set(Some(Dialog::Select(Rc::clone(self)))),
            Command::More => menu.current.set(Some(Dialog::Picker(Rc::clone(self)))),
            Command::Emoji(emoji) => self.react(emoji),
        }
    }

    fn react(&self, emoji: String) {
        let Some(entry) = self.entry else { return };
        let open = self.open;
        let (machine, session) = open.target.get_untracked();
        open.menu.close();
        open.error.set(String::new());
        open.menu.owner.run(|| {
            spawn(async move {
                if let Err(error) = open
                    .client
                    .get()
                    .react(&machine, &session, entry, &emoji)
                    .await
                {
                    open.error.set(format!("Couldn't react: {error}"));
                }
            })
        });
    }
}

impl Hold {
    pub(super) fn new(
        open: Open,
        entry: Option<u32>,
        mine: bool,
        text: String,
        time: Option<SystemTime>,
        mark: Option<super::Mark>,
    ) -> Self {
        let message = Rc::new(Message {
            open,
            entry,
            mine,
            text,
            time,
            anchor: element_ref(),
            mark,
        });
        let held = Self {
            message: stored(Rc::clone(&message)),
            pressed: signal(false),
        };
        cleanup(move || {
            if open.menu.current.with_untracked(|current| {
                current
                    .as_ref()
                    .is_some_and(|d| Rc::ptr_eq(d.message(), &message))
            }) {
                open.menu.close();
            }
        });
        held
    }

    pub(crate) fn show(self) {
        self.pressed.set(false);
        self.message.with(|message| {
            dismiss_keyboard();
            haptic(Haptic::Impact(HapticImpact::Light));
            message
                .open
                .menu
                .current
                .set(Some(Dialog::Opening(Rc::clone(message))));
        });
    }

    /// A finger went down on the bubble, or left it. A part of it that takes
    /// taps reports its own: the bubble doesn't hear those.
    pub(crate) fn press(self, down: bool) {
        self.pressed.set(down);
    }

    pub(super) fn bind(self, frame: View) -> View {
        let pressed = self.pressed;
        let message = self.message.with(|m| Rc::clone(m));
        if let Some(entry) = message.entry
            && let Some(search) = use_context::<super::navigation::Search>()
        {
            search.mounted(entry, message.anchor);
        }
        let menu = message.open.menu;
        let target = Rc::clone(&message);
        let offered = Rc::clone(&message);
        frame
            .element_ref(&message.anchor)
            .on_press_down(move || self.press(true))
            .on_press_up(move || self.press(false))
            .on_long_press(move || self.show())
            .opacity(move || {
                menu.current.with(|d| match d {
                    Some(Dialog::Choices(other, _)) if !Rc::ptr_eq(other, &target) => 0.3,
                    _ => 1.0_f32,
                })
            })
            .when(message.mine, Styled::origin_right)
            .when(!message.mine, Styled::origin_left)
            .when(!reduce_motion(), |v| {
                v.scale(move || if pressed.get() { PRESS_SCALE } else { 1. })
                    .transition()
                    .delay(move || if pressed.get() { PRESS_DELAY_MS } else { 0. })
                    .duration(move || if pressed.get() { PRESS_MS } else { MENU_MS })
            })
            // What a message offers follows the whole chat. Only this prop
            // does: read any wider, each event would draw every bubble anew.
            .accessibility_actions(move || {
                offered
                    .commands()
                    .iter()
                    .map(|c| {
                        let label = c.label();
                        AccessibilityActionDef {
                            name: label.into(),
                            label: Some(label.into()),
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .on_accessibility_action(move |name: &str| {
                if let Some(command) = message.commands().into_iter().find(|c| c.label() == name) {
                    message.apply(command);
                }
            })
    }
}

impl Menu {
    pub(crate) fn new() -> Self {
        Self {
            current: signal_with(None, SignalEquals::Never),
            editor: element_ref(),
            owner: Owner::current(),
        }
    }

    fn close(self) {
        self.current.set(None);
    }

    pub(crate) fn fade(self, frame: View) -> View {
        frame
            .opacity(move || self.opacity())
            .when(!reduce_motion(), |v| {
                v.transition_opacity().duration(MENU_MS)
            })
    }

    pub(crate) fn opacity(self) -> f32 {
        if self
            .current
            .with(|d| matches!(d, Some(Dialog::Choices(..))))
        {
            0.3
        } else {
            1.
        }
    }

    pub(crate) fn shift(self) -> Points {
        self.current.with(|d| match d {
            Some(Dialog::Choices(m, bottom)) => (window().height
                - safe_area().bottom
                - menu_height(m, &m.commands())
                - *bottom
                - px(8.))
            .min(px(0.)),
            _ => px(0.),
        })
    }

    pub(crate) fn layer(self) -> impl IntoElement {
        effect(move || {
            let Some(Dialog::Opening(message)) = self.current.get() else {
                return;
            };
            if keyboard_height() > px(0.) {
                return;
            }
            spawn(async move {
                let Some(bounds) = message.anchor.measure().await else {
                    self.close();
                    return;
                };
                if self.current.with_untracked(
                    |d| matches!(d, Some(Dialog::Opening(m)) if Rc::ptr_eq(m,&message)),
                ) {
                    self.current.set(Some(Dialog::Choices(
                        message,
                        bounds.page.y + bounds.frame.size.height,
                    )));
                }
            });
        });
        dynamic(move || match self.current.get()? {
            Dialog::Opening(_) => None,
            Dialog::Choices(message, bottom) => Some(self.popup(message, bottom).into_element()),
            Dialog::Picker(message) => Some(
                self.sheet(
                    "Emoji",
                    emoji_picker()
                        .searchable(true)
                        .columns(7)
                        .placeholder("Search emoji")
                        .search_accessibility_label("Search emoji")
                        .search_style(|s| {
                            s.h(|| px(44.).max(px(22.) * font_scale()))
                                .px_3()
                                .text_size(px(16.))
                                .text_color(ink)
                                .bg(|| theme().input)
                                .rounded(px(12.))
                        })
                        .group_style(|s| {
                            s.h(|| px(36.).max(px(20.) * font_scale()))
                                .justify_center()
                                .text_size(px(14.))
                                .text_color(quiet)
                        })
                        .row_style(|s| s.h(px(44.)))
                        .item_style(|s| {
                            s.flex_1()
                                .h(px(44.))
                                .items_center()
                                .justify_center()
                                .text_size(|| px(26.) / font_scale())
                        })
                        .accessibility_label("Emoji")
                        .on_select(move |e: &EmojiPickerEvent| {
                            if let EmojiPickerEvent::Select(emoji, ..) = e {
                                message.react(emoji.to_string());
                            }
                        })
                        .flex_1(),
                )
                .into_element(),
            ),
            Dialog::Select(message) => Some(
                self.sheet(
                    "Select text",
                    scroll()
                        .flex_1()
                        .child(crate::transcript::reply(message.text.clone())),
                )
                .into_element(),
            ),
        })
    }

    fn popup(self, message: Rc<Message>, bottom: Points) -> impl IntoElement {
        let commands = message.commands();
        let reacts = matches!(commands.first(), Some(Command::Emoji(_)));
        let emoji = commands
            .iter()
            .filter_map(|c| {
                if let Command::Emoji(value) = c {
                    Some(value.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        let width = if emoji.len() > QUICK.len() {
            324.
        } else {
            280.
        };
        let height = menu_height(&message, &commands);
        let mine = message.mine;
        let panel = view()
            .absolute()
            .w(px(width))
            .max_w_full()
            .max_h(height)
            .top(move || bottom + self.shift() + px(8.))
            .when(mine, |v| v.right(|| safe_area().right + px(16.)))
            .when(!mine, |v| v.left(|| safe_area().left + px(16.)))
            .bg(|| theme().popover)
            .rounded(px(22.))
            .shadow([design::menu_shadow()])
            .when(!reduce_motion(), |v| {
                v.bind_motion(
                    &motion().entering(
                        MotionSpec::new(KeyframeTiming::new(MENU_MS))
                            .values(MotionChannel::Opacity, [0., 1.]),
                    ),
                )
            })
            .p(px(8.));
        let rows = view()
            .children(reacts.then(|| {
                view()
                    .flex_row()
                    .mb(px(4.))
                    .children(
                        emoji
                            .into_iter()
                            .map(|emoji| emoji_button(Rc::clone(&message), emoji)),
                    )
                    .child(more(Rc::clone(&message)))
            }))
            .children(commands.into_iter().filter_map(|command| {
                let glyph = match command {
                    Command::Reply => Icon::Reply,
                    Command::Copy => Icon::Copy,
                    Command::Select => Icon::Cursor,
                    Command::Id => Icon::Hash,
                    Command::More | Command::Emoji(_) => return None,
                };
                let target = Rc::clone(&message);
                let label = command.label();
                Some(
                    button()
                        .min_h(px(44.))
                        .flex_row()
                        .items_center()
                        .on_press(move || target.apply(command.clone()))
                        .child(
                            view()
                                .w(px(44.))
                                .items_center()
                                .child(icon(glyph, 18., quiet)),
                        )
                        .child(
                            text(label)
                                .flex_1()
                                .text_size(px(16.))
                                .line_height(px(22.))
                                .text_color(ink),
                        ),
                )
            }))
            .children(message.time.map(|at| {
                view().pl(px(44.)).min_h(px(32.)).justify_center().child(
                    text(design::clock(at.into()))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(quiet),
                )
            }));
        modal()
            // The panel fades in where it stays.
            .animation(ModalAnimation::None)
            .on_cancel(move || self.close())
            .child(
                view()
                    .flex_1()
                    .child(view().absolute().size_full().on_press(move || self.close()))
                    .child(panel.child(scroll().max_h(height - px(16.)).child(rows))),
            )
    }

    fn sheet(self, title: &'static str, content: impl IntoElement) -> impl IntoElement {
        sheet()
            .open(Some(true))
            .close_on_swipe(true)
            .accessibility_label(title)
            .on_open_change(move |event: &SheetEvent| {
                if matches!(event, SheetEvent::OpenChange(false, _)) {
                    self.close()
                }
            })
            .backdrop_style(|s| s.bg(design::backdrop))
            .child(
                design::sheet_body()
                    .rounded_t(px(20.))
                    .bg(|| theme().background)
                    .pl(|| safe_area().left + px(16.))
                    .pr(|| safe_area().right + px(16.))
                    .pt(px(8.))
                    .pb(|| safe_area().bottom + px(8.))
                    .h(|| window().height * 0.75)
                    .child(
                        view().items_center().child(
                            view()
                                .w(px(48.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(|| theme().input),
                        ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .min_h(px(52.))
                            .child(text(title).text_color(ink).flex_1())
                            .child(
                                button()
                                    .min_h(px(44.))
                                    .min_w(px(44.))
                                    .justify_center()
                                    .on_press(move || self.close())
                                    .child(text("Done").text_color(|| theme().primary)),
                            ),
                    )
                    .child(content),
            )
    }
}

fn menu_height(message: &Message, commands: &[Command]) -> Points {
    let line = px(22.) * font_scale();
    let mut height = px(16.);
    for command in commands {
        height += match command {
            Command::Emoji(_) => px(0.),
            Command::More => px(48.),
            _ => px(44.).max(line),
        };
    }
    if message.time.is_some() {
        height += px(32.).max(px(18.) * font_scale());
    }
    let room =
        window().height - safe_area().top - safe_area().bottom - crate::composer::header_height();
    let bubble = line + px(18.);
    height.min((room - bubble - px(8.)).max(px(60.)))
}

fn more(message: Rc<Message>) -> impl IntoElement {
    button()
        .size(px(44.))
        .accessibility_label("More emoji")
        .items_center()
        .justify_center()
        .on_press(move || message.apply(Command::More))
        .child(icon(Icon::Plus, 20., quiet))
}

fn emoji_button(message: Rc<Message>, emoji: &str) -> impl IntoElement {
    let selected = message.current().as_deref() == Some(emoji);
    let value = emoji.to_owned();
    button()
        .size(px(44.))
        .items_center()
        .justify_center()
        .accessibility_label(emoji_name(emoji))
        .accessibility_state(AccessibilityState {
            selected,
            ..Default::default()
        })
        .on_press(move || message.react(value.clone()))
        .child(
            view()
                .size(px(40.))
                .rounded_full()
                .items_center()
                .justify_center()
                .when(selected, |v| v.bg(design::picked_emoji))
                .child(text(emoji.to_owned()).text_size(|| px(26.) / font_scale())),
        )
}
