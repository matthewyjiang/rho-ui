//! The controls beside a delivered bot-chat message.
use super::*;
use crate::design::Touch as _;
use rho_ui_core::chat::{AboutAuthor, Actions, PromptAbout, SearchLocation};

pub(crate) enum ChatAction {
    Reply(PromptAbout),
    React(String, String),
    Jump(SearchLocation),
}

pub(super) struct Controls {
    pub(super) id: String,
    pub(super) newest: bool,
    pub(super) room: Room,
    pub(super) buttons: AnyElement,
}

impl Transcript {
    pub(super) fn controls(
        &self,
        ix: Ix,
        entries: &[Entry],
        handlers: &Handlers,
        room: Room,
    ) -> Option<Controls> {
        let actions = Actions::new(&entries[ix.now], handlers.chat)?;
        let current = self.reactions.get(ix.now);
        let react = match &entries[ix.now] {
            Entry::Tool(tool) if actions.react => Some(tool.id().to_owned()),
            _ => None,
        };
        let newest = !entries[ix.now + 1..]
            .iter()
            .any(|e| Actions::new(e, handlers.chat).is_some());
        let buttons = MessageButtons {
            ix,
            react,
            current: current.map(|m| m.emoji.clone()),
            reply: actions.reply(),
            message: Rc::clone(&handlers.message),
        }
        .into_any_element();
        Some(Controls {
            id: actions.copy_id(&handlers.session),
            newest,
            room,
            buttons,
        })
    }
}

#[derive(gpui_kit::IntoElement)]
struct MessageButtons {
    ix: Ix,
    react: Option<String>,
    current: Option<String>,
    reply: Option<PromptAbout>,
    message: MessageHandler,
}

impl gpui_kit::RenderOnce for MessageButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ix = self.ix;
        let muted = cx.theme().muted_foreground;
        let action = |name: &'static str, icon: Lucide| {
            Button::new(SharedString::from(format!("{name}-{ix}")))
                .ghost()
                .xsmall()
                .touch_area(window)
                .when(Room::of(window) == Room::Page, |b| {
                    b.rounded(crate::design::FINGER / 2.)
                })
                .icon(Icon::new(icon).text_color(muted))
                .accessibility_label(name)
                .tooltip(name)
        };
        let trigger = action("React", Lucide::FaceSlightlySmiling);
        let reply_button = action("Reply", Lucide::Reply);
        let react = self.react.map(|id| {
            let message = Rc::clone(&self.message);
            emoji_picker::picker(
                SharedString::from(format!("picker-{ix}")),
                trigger,
                self.current.as_deref(),
                window,
                cx,
                move |emoji, w, cx| message(ChatAction::React(id.clone(), emoji.to_owned()), w, cx),
            )
        });
        let reply = self.reply.map(|about| {
            reply_button.on_click(move |_, window, cx| {
                (self.message)(ChatAction::Reply(about.clone()), window, cx);
            })
        });
        h_flex().children(react).children(reply)
    }
}

pub(super) fn quote(
    ix: Ix,
    about: &PromptAbout,
    handlers: &Handlers,
    cx: &App,
) -> impl IntoElement {
    let name = if about.author == AboutAuthor::Person {
        "You".into()
    } else {
        handlers.bot_name.clone().unwrap_or_else(|| "Bot".into())
    };
    let target = about.message.clone();
    let message = Rc::clone(&handlers.message);
    div()
        .id(SharedString::from(format!("quote-{ix}")))
        .test_support()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .line_clamp(2)
        .text_ellipsis()
        .child(format!(
            "{name}  {}",
            rho_ui_core::chat::quote_text(&about.text)
        ))
        .border_l_2()
        .border_color(cx.theme().muted_foreground)
        .ml(rems(2. / 16.))
        .pl(rems(6. / 16.))
        .mb_1()
        .cursor_pointer()
        .on_click(move |_, w, cx| message(ChatAction::Jump(target.clone()), w, cx))
}
