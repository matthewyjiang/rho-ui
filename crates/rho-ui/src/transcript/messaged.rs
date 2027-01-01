//! The line that stands for messages between this session and others
//! ([`super::told`] says which): it opens what was said with one, or lists
//! them. A message that didn't arrive has a line of its own.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Rems, SharedString, StatefulInteractiveElement as _, Styled, Window,
};
use rho_ui_core::{told::Contact, Entry, SessionId, ToolCall, ToolFact};

use super::{
    find::{CardPart, Field},
    Transcript,
};
use crate::{
    design::{self, space},
    link::{Link, OpenHandler},
    menus::DropdownMenu as _,
    path_links::PathLinks,
    session_list::{Row, Status},
};

/// How many sessions' marks the line shows.
const MARKS: usize = 3;

/// A mark in the line, and in the list and the conversation.
pub(super) const SMALL: Rems = Rems(1.);
pub(crate) const MARK: Rems = Rems(1.25);

/// A session messages went to or came from, as the sidebar's row has it.
#[derive(Clone)]
pub(crate) struct Party {
    pub(crate) name: SharedString,
    pub(crate) is_bot: bool,
    pub(crate) status: Option<Status>,
}

impl Party {
    /// `session`, called `otherwise` where the sidebar doesn't list it.
    pub(crate) fn of(
        session: &SessionId,
        otherwise: impl FnOnce() -> SharedString,
        links: &Entity<PathLinks>,
        cx: &App,
    ) -> Self {
        let row = links.read(cx).session(session.bare(), cx);
        let row = row.map(|(_, row)| row);
        Self {
            name: row.map_or_else(otherwise, |row| row.display_title().into()),
            is_bot: row.is_some_and(|row| row.bot.is_some() || row.in_channel),
            status: row.and_then(Row::status),
        }
    }
}

/// What leads `session`'s row in the sidebar, for element `id`.
pub(crate) fn mark(
    id: String,
    session: &SessionId,
    side: Rems,
    links: &Entity<PathLinks>,
    cx: &App,
) -> AnyElement {
    let row = links.read(cx).session(session.bare(), cx);
    row.and_then(|(sidebar, row)| sidebar.inline_mark(id, row, side, cx))
        .unwrap_or_else(|| {
            Icon::new(Lucide::MessageSquare)
                .size(side)
                .flex_shrink_0()
                .into_any_element()
        })
}

impl Transcript {
    /// What to call `session` where the sidebar doesn't list it: as the last
    /// message to it did.
    pub(crate) fn called(session: &SessionId, entries: &[Entry]) -> SharedString {
        let named = entries.iter().rev().find_map(|entry| {
            let Entry::Tool(tool) = entry else {
                return None;
            };
            tool.reached().filter(|to| to.bare() == session.bare())?;
            named_by(tool)
        });
        named.unwrap_or_else(|| "Session".into())
    }

    /// Those of `whom`, as the sidebar has them.
    pub(super) fn parties(&self, whom: &[Contact], entries: &[Entry], cx: &App) -> Vec<Party> {
        let party = |of: &Contact| {
            let called = || {
                of.name
                    .clone()
                    .map_or_else(|| Self::called(&of.session, entries), SharedString::from)
            };
            Party::of(&of.session, called, &self.links, cx)
        };
        whom.iter().map(party).collect()
    }

    pub(super) fn names_each(&self, line: usize, whom: &[Contact]) -> bool {
        self.is_plain_chat() && line == 0 && whom.len() > 1
    }

    /// The line of messages to or from `whom`, the `n`th of those at entry
    /// `ix`: `verb`, then their marks and name, or how many they are.
    pub(super) fn exchange_line(
        &self,
        (ix, n): (usize, usize),
        verb: SharedString,
        whom: &[Contact],
        entries: &[Entry],
        open: &OpenHandler,
        cx: &App,
    ) -> AnyElement {
        if self.names_each(n, whom) {
            return self.recipients(ix, verb, whom, entries, open, cx);
        }
        let kind = if n == 0 { "messaged" } else { "from" };
        let id = SharedString::from(format!("{kind}-{}", self.ix(ix)));
        let parties = self.parties(whom, entries, cx);
        let name = named(&parties);
        let label = format!("{verb} {name}");
        let field = Field::Card(n, CardPart::Text);
        let name = self.find.marks(self.ix(ix), field, cx).label(name, cx);
        // One for all the sessions of a project, which show the same.
        let mut leads = Vec::new();
        let marks = whom.iter().map(|of| &of.session).filter(|of| {
            let row = self.links.read(cx).session(of.bare(), cx);
            let lead = row.map(|(_, row)| {
                (
                    row.bot,
                    row.bot_look.as_ref(),
                    row.own_project(),
                    row.added.clone(),
                )
            });
            let is_new = !leads.contains(&lead);
            leads.push(lead);
            is_new
        });
        let marks: Vec<_> = (marks.take(MARKS).enumerate())
            .map(|(n, of)| mark(format!("{id}-mark-{n}"), of, SMALL, &self.links, cx))
            .collect();
        let button = Button::new(id)
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(label)
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .text_xs()
                    .when(whom.iter().any(|of| of.asks), |line| {
                        line.text_color(cx.theme().danger)
                    })
                    .child(verb)
                    .child(h_flex().flex_shrink_0().gap(space::PART).children(marks))
                    .child(div().min_w_0().truncate().child(name)),
            );
        let button = if let [one] = whom {
            let link = Link::Messages(one.session.clone(), one.entry);
            let open = Rc::clone(open);
            button
                .on_click(move |_, window, cx| open(&link, window, cx))
                .into_any_element()
        } else {
            let parties: Rc<[_]> = whom.iter().cloned().zip(parties).collect();
            let (open, links) = (Rc::clone(open), self.links.clone());
            let list = move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<'_, _>| {
                for (n, (of, party)) in parties.iter().cloned().enumerate() {
                    let (open, links) = (Rc::clone(&open), links.clone());
                    let name = party.name.clone();
                    let link = Link::Messages(of.session.clone(), of.entry);
                    let item = PopupMenuItem::element(move |_, cx| {
                        recipient(n, &of.session, &party, &links, cx)
                    });
                    let item = item.accessibility_label(name);
                    menu = menu.item(item.on_click(move |_, window, cx| {
                        // Once the list gave the keyboard back to the line.
                        let (open, link) = (Rc::clone(&open), link.clone());
                        window.defer(cx, move |window, cx| open(&link, window, cx));
                    }));
                }
                menu
            };
            button
                .dropdown_menu_with_anchor(Anchor::BottomCenter, list)
                .into_any_element()
        };
        h_flex()
            .w_full()
            .justify_center()
            .child(button)
            .into_any_element()
    }

    /// Each name opens its own exchange, including across hidden turns.
    fn recipients(
        &self,
        ix: usize,
        verb: SharedString,
        whom: &[Contact],
        entries: &[Entry],
        open: &OpenHandler,
        cx: &App,
    ) -> AnyElement {
        let id = format!("messaged-{}", self.ix(ix));
        let parties = self.parties(whom, entries, cx);
        let names = whom
            .iter()
            .zip(parties)
            .enumerate()
            .map(|(index, (of, party))| {
                let field = Field::Card(0, CardPart::Recipient(index));
                let marks = self.find.marks(self.ix(ix), field, cx);
                let link = Link::Messages(of.session.clone(), of.entry);
                let open = Rc::clone(open);
                let text = h_flex()
                    .min_w_0()
                    .text_xs()
                    .child(" ")
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(marks.label(party.name.clone(), cx)),
                    )
                    .when(index + 1 < whom.len(), |name| name.child(","));
                Button::new(SharedString::from(format!("{id}-{index}")))
                    .custom(design::quiet(cx))
                    .small()
                    .max_w_full()
                    .px_0()
                    .accessibility_label(party.name)
                    .child(text)
                    .on_click(move |_, window, cx| open(&link, window, cx))
            });
        aside(id.clone(), &verb, cx)
            .flex_wrap()
            .gap_0()
            .child(verb)
            .children(names)
            .into_any_element()
    }

    /// Entry `ix`: the message to session `to`, or to a new one, that `tool`
    /// failed to send, and why.
    pub(super) fn render_undelivered(
        &self,
        ix: usize,
        tool: &ToolCall,
        to: Option<&SessionId>,
        cx: &App,
    ) -> AnyElement {
        let named = || named_by(tool).unwrap_or_else(|| "a session".into());
        let to = to.map_or_else(
            || "a new session".into(),
            |to| Party::of(to, named, &self.links, cx).name,
        );
        let facts = tool.card().map_or(&[][..], |card| card.facts());
        let why = facts.iter().find_map(|fact| match fact {
            ToolFact::Error(why) => Some(format!(": {why}")),
            _ => None,
        });
        let said = format!("Couldn't message {to}{}", why.unwrap_or_default()).into();
        aside(format!("messaged-{}", self.ix(ix)), &said, cx)
            .py(space::PART)
            .text_color(cx.theme().danger)
            .child(Icon::new(Lucide::CircleX).xsmall().flex_shrink_0())
            .child(div().min_w_0().child(said))
            .into_any_element()
    }
}

/// `parties` in a word: one's name, or how many they are.
pub(super) fn named(parties: &[Party]) -> SharedString {
    let bots = parties.iter().filter(|party| party.is_bot).count();
    match parties {
        [one] => one.name.clone(),
        many if bots == many.len() => format!("{bots} bots").into(),
        many => format!("{} sessions", many.len()).into(),
    }
}

/// A line in the middle, for its text `said`.
pub(crate) fn aside(
    id: String,
    said: &SharedString,
    cx: &App,
) -> impl IntoElement + ParentElement + Styled {
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(said.clone())
        .w_full()
        .justify_center()
        .gap(space::SIBLING)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

/// What `tool`'s card calls the session it messaged.
fn named_by(tool: &ToolCall) -> Option<SharedString> {
    let card = tool.card()?;
    Some(card.header()[card.detail()?].to_owned().into())
}

/// `party`'s row in the list, with what it is doing now.
fn recipient(
    n: usize,
    session: &SessionId,
    party: &Party,
    links: &Entity<PathLinks>,
    cx: &App,
) -> impl IntoElement {
    let status = party.status.map(|status| {
        div()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(SharedString::from(status.word()))
    });
    h_flex()
        .id(SharedString::from(format!("messaged-to-{n}")))
        .test_support()
        .w(rems(18.))
        .gap(space::SIBLING)
        .text_sm()
        .child(mark(format!("to-mark-{n}"), session, MARK, links, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(party.name.clone()),
        )
        .children(status)
}
