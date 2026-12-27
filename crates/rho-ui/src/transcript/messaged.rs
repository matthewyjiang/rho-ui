//! The line that stands for the messages a turn sent to other sessions, in
//! place of their steps: it opens what was said with one, or lists them. One
//! that didn't arrive has a line of its own.

use std::{collections::BTreeSet, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Rems, SharedString, StatefulInteractiveElement as _, Styled, Window,
};
use rho_ui_core::{CallLink, Entry, Row as Drawn, SessionId, ToolCall, ToolFact};

use super::Transcript;
use crate::{
    design::{self, space},
    menus::DropdownMenu as _,
    path_links::PathLinks,
    rail::{Link, OpenHandler},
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

    /// The session a message went to with `entry`, if the line of its turn's
    /// messages counts it. Only a plain chat, which has no cards, counts one
    /// that the message started.
    pub(super) fn messaged<'a>(&self, entry: &'a Entry) -> Option<&'a SessionId> {
        match entry {
            Entry::Child(call) if self.is_plain_chat() => match call.link() {
                CallLink::Started(session) => Some(session),
                CallLink::Named(_) | CallLink::Subagent { .. } => None,
            },
            entry => entry.sent_to(),
        }
    }

    /// Whether `row` is a message to another session that the line of its
    /// turn's messages has: any but the turn's first, which is that line.
    pub(super) fn is_in_line(&self, row: usize, entries: &[Entry]) -> bool {
        let rows = self.timeline.rows();
        let messaged = |row: &Drawn| matches!(row, Drawn::Message(ix) if self.messaged(&entries[*ix]).is_some());
        let turn = self.timeline.turn_of(row);
        let first = turn.map_or(0, |turn| self.timeline.turns()[turn]);
        rows.get(row).is_some_and(messaged) && rows[first..row].iter().any(messaged)
    }

    /// Entry `ix`, at `row`: the line of its turn's messages.
    pub(super) fn render_messaged(
        &self,
        row: usize,
        ix: usize,
        entries: &[Entry],
        open: &OpenHandler,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(format!("messaged-{}", self.ix(ix)));
        let turn = match self.timeline.turn_of(row) {
            Some(turn) => self.timeline.entries_of(turn..turn + 1),
            // Its prompt is in older history.
            None => 0..self.timeline.entries_of(0..0).start,
        };
        let mut named = BTreeSet::new();
        let to: Vec<&SessionId> = (entries[turn].iter())
            .filter_map(|entry| self.messaged(entry))
            .filter(|to| named.insert(to.bare()))
            .collect();
        let to: Vec<_> = (to.into_iter())
            .map(|to| (to.clone(), Self::called(to, entries)))
            .collect();
        self.exchange_line(id.to_string(), "Messaged".into(), ix, &to, open, cx)
    }

    /// The line of messages to or from `to`, each with what to call it where
    /// the sidebar doesn't list it.
    pub(super) fn exchange_line(
        &self,
        id: String,
        verb: SharedString,
        ix: usize,
        to: &[(SessionId, SharedString)],
        open: &OpenHandler,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(id);
        let parties: Rc<[_]> = to
            .iter()
            .map(|(to, name)| (to.clone(), Party::of(to, || name.clone(), &self.links, cx)))
            .collect();
        let bots = parties.iter().filter(|(_, party)| party.is_bot).count();
        let whom: SharedString = match &*parties {
            [(_, one)] => one.name.clone(),
            many if bots == many.len() => format!("{bots} bots").into(),
            many => format!("{} sessions", many.len()).into(),
        };
        // One for all the sessions of a project, which show the same.
        let mut leads = Vec::new();
        let marks = to.iter().map(|(to, _)| to).filter(|to| {
            let row = self.links.read(cx).session(to.bare(), cx);
            let lead = row.map(|(_, row)| (row.bot, row.own_project(), row.added.clone()));
            let is_new = !leads.contains(&lead);
            leads.push(lead);
            is_new
        });
        let marks: Vec<_> = (marks.take(MARKS).enumerate())
            .map(|(n, to)| mark(format!("{id}-mark-{n}"), to, SMALL, &self.links, cx))
            .collect();
        let button = Button::new(id)
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(format!("{verb} {whom}"))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .text_xs()
                    .child(verb.clone())
                    .child(h_flex().flex_shrink_0().gap(space::PART).children(marks))
                    .child(div().min_w_0().truncate().child(whom)),
            );
        let button = if let [(one, _)] = to {
            let link = Link::Messages(one.clone(), ix);
            let open = Rc::clone(open);
            button
                .on_click(move |_, window, cx| open(&link, window, cx))
                .into_any_element()
        } else {
            let (open, links) = (Rc::clone(open), self.links.clone());
            let list = move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<'_, _>| {
                for (n, (session, party)) in parties.iter().cloned().enumerate() {
                    let (open, links) = (Rc::clone(&open), links.clone());
                    let (name, link) = (party.name.clone(), Link::Messages(session.clone(), ix));
                    let item = PopupMenuItem::element(move |_, cx| {
                        recipient(n, &session, &party, &links, cx)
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
