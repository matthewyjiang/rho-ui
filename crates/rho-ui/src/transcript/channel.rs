//! What a bot's session shows of the channel it answers in: the messages a
//! turn read there, and what the bot posted. Others' messages are drawn as
//! they were typed, never as Markdown.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{
    Asked, DiscordMessage, Entry, Post, ToolCall, ToolContent, ToolStatus, UserMessage,
};

use super::{
    code_actions,
    find::{CardPart, Field},
    message_style, small_text, Action, ActionHandler, Transcript,
};
use crate::{decoded, design::space, link_menu, rail, words::counted};

/// How many of the messages a turn read show before the rest open.
const SHOWN: usize = 4;

/// The column the writers' names are in, a bot's with its tag.
const NAMES: Rems = Rems(7.);

/// The group a block shows its time through.
const GROUP: &str = "channel-block";

/// The messages of `entry`, if it came from Discord.
pub(super) fn messages(entry: &Entry) -> &[DiscordMessage] {
    match entry {
        Entry::User(message) => message.asked().map_or(&[], |asked| &asked.messages),
        _ => &[],
    }
}

/// What `entry` posts in the bot's channel, if it does.
pub(super) fn post(entry: &Entry) -> Option<&Post> {
    match entry {
        Entry::Tool(tool) => tool.post(),
        _ => None,
    }
}

/// How many of these `messages`, the oldest, fold.
pub(super) fn folded(messages: &[DiscordMessage]) -> usize {
    messages.len().saturating_sub(SHOWN)
}

impl Transcript {
    /// Entry `ix`, a `message` from Discord: the messages the turn read.
    pub(super) fn render_asked(
        &self,
        ix: usize,
        message: &UserMessage,
        act: &ActionHandler,
        cx: &App,
    ) -> AnyElement {
        let Some(Asked {
            name,
            channel,
            messages,
            older_left_out,
        }) = message.asked()
        else {
            return div().into_any_element();
        };
        let at = self.ix(ix);
        let key = SharedString::from(format!("asked-{at}"));
        let muted = cx.theme().muted_foreground;
        let opens = folded(messages);
        let open = self.details.get(ix).is_some_and(|shows| shows.is_open());
        let toggle = (opens > 0).then(|| {
            let act = Rc::clone(act);
            h_flex().child(
                Button::new(SharedString::from(format!("{key}-earlier")))
                    .ghost()
                    .xsmall()
                    // Its frame's padding out, its glyph is on the text's edge.
                    .ml(-space::PART)
                    .icon(if open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .label(counted(opens, "earlier message"))
                    .on_click(move |_, window, cx| act(Action::Card { entry: ix }, window, cx)),
            )
        });
        let left_out = (*older_left_out && (open || opens == 0))
            .then(|| div().text_color(muted).child("Older messages left out"));
        let lines = messages
            .iter()
            .enumerate()
            .skip(if open { 0 } else { opens })
            .map(|(n, said)| {
                let part = |part, text: &str| {
                    let marks = self.find.marks(at, Field::Card(n, part), cx);
                    marks.text(text.to_owned(), cx)
                };
                let bot = if said.bot { " (bot)" } else { "" };
                h_flex()
                    .items_start()
                    .gap(space::GROUP)
                    .child(
                        h_flex()
                            .w(NAMES)
                            .flex_none()
                            .gap(space::PART)
                            .text_color(muted)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(part(CardPart::Chip, &said.name)),
                            )
                            // A webhook takes any name, the person's too.
                            .children(
                                said.bot
                                    .then(|| Tag::secondary().small().flex_none().child("Bot")),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{key}-message-{n}")))
                            .test_support()
                            .aria_label(format!("{}{bot}: {}", said.name, said.text))
                            .flex_1()
                            .min_w_0()
                            .child(part(CardPart::Text, &said.text)),
                    )
            });
        let body = v_flex()
            .gap(space::PART)
            .children(toggle)
            .children(left_out)
            .children(lines);
        let title = format!("{name} in #{channel}");
        let time = rail::clock(format!("{key}-time"), message.arrived(), GROUP, cx);
        block(key, Lucide::Hash, title, None, time, body, cx)
    }

    /// Entry `ix`: what `tool` posts in the channel the last message from
    /// Discord names, and why it couldn't, if it failed.
    pub(super) fn render_post(
        &self,
        ix: usize,
        tool: &ToolCall,
        entries: &[Entry],
        cx: &App,
    ) -> AnyElement {
        let key = SharedString::from(format!("post-{}", self.ix(ix)));
        let channel = (entries.iter().take(ix).rev())
            .find_map(|entry| match entry {
                Entry::User(message) => Some(format!("#{}", message.asked()?.channel)),
                _ => None,
            })
            .unwrap_or_else(|| "Discord".to_owned());
        let danger = cx.theme().danger;
        let (did, color) = match tool.status() {
            ToolStatus::Done => ("Sent to", None),
            ToolStatus::Pending | ToolStatus::Running => ("Sending to", None),
            ToolStatus::Failed | ToolStatus::Cancelled => ("Couldn't send to", Some(danger)),
        };
        let why = tool.content().iter().find_map(|content| match content {
            ToolContent::Text(why) if tool.status() == ToolStatus::Failed => Some(why.clone()),
            _ => None,
        });
        let text = self.text(ix, 0).map(|text| {
            decoded::text_view(text)
                .style(message_style(small_text(cx), cx))
                .code_block_actions(code_actions)
                .on_link_click(link_menu::on_url_click(&self.links))
                .selectable(true)
        });
        // The names are other people's text, so not part of the Markdown.
        let mentions = tool.post().map_or("", |post| &post.mentions);
        let mentions = (!mentions.is_empty()).then(|| {
            let marks = (self.find).marks(self.ix(ix), Field::Card(0, CardPart::Chip), cx);
            div()
                .id(SharedString::from(format!("{key}-mentions")))
                .test_support()
                .aria_label(mentions.to_owned())
                .truncate()
                .child(marks.text(mentions.to_owned(), cx))
        });
        let body = v_flex()
            .gap(space::PART)
            .children(mentions)
            .children(text)
            .children(why.map(|why| {
                div()
                    .id(SharedString::from(format!("{key}-why")))
                    .test_support()
                    .aria_label(why.clone())
                    .text_xs()
                    .text_color(danger)
                    .child(why)
            }));
        let title = format!("{did} {channel}");
        let time = rail::clock(format!("{key}-time"), tool.updated(), GROUP, cx);
        block(key, Lucide::Send, title, color, time, body, cx)
    }
}

/// `body` under its `title` and `time`.
fn block(
    key: SharedString,
    icon: Lucide,
    title: String,
    color: Option<Hsla>,
    time: impl IntoElement,
    body: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(key)
        .test_support()
        .aria_label(title.clone())
        .group(GROUP)
        .w_full()
        .gap(space::PART)
        .text_sm()
        .child(
            h_flex()
                .gap(space::SIBLING)
                .text_color(color.unwrap_or(theme.foreground))
                .child(Icon::new(icon).xsmall().flex_shrink_0())
                .child(div().min_w_0().truncate().child(title))
                .child(time),
        )
        .child(
            div()
                .ml(space::SIBLING)
                .px_3()
                .py_1p5()
                .border_l_2()
                .border_color(theme.border)
                .rounded_r(theme.radius)
                .bg(theme.muted.opacity(0.3))
                .child(body),
        )
        .into_any_element()
}
