//! The line that stands for the messages a turn sent to other sessions, in
//! place of their steps: it opens what was said with one, or lists them. One
//! that didn't arrive has a line of its own.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    list::ListItem,
    popover::Popover,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{Entry, SessionId, ToolCall, ToolFact};

use super::Transcript;
use crate::{
    design::{self, space},
    menus::{fit_popover, scrolled},
    path_links::PathLinks,
    rail::{Link, OpenHandler},
    session_list::{Row, Status},
};

/// How many sessions' marks the line shows.
const MARKS: usize = 3;

/// A mark in the line, and in the list and the conversation.
const SMALL: Rems = Rems(1.);
pub(crate) const MARK: Rems = Rems(1.25);

/// A session messages went to or came from, as the sidebar's row has it.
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
        let row = links
            .read(cx)
            .session(bare(session), cx)
            .map(|(_, row)| row);
        Self {
            name: row.map_or_else(otherwise, |row| row.display_title().into()),
            is_bot: row.is_some_and(|row| row.bot.is_some() || row.in_channel),
            status: row.and_then(Row::status),
        }
    }
}

/// The ID `session` has on its own machine: rho's tools name one on another
/// `machine:id`.
pub(crate) fn bare(session: &SessionId) -> &str {
    let id = session.as_str();
    id.rsplit_once(':').map_or(id, |(_, id)| id)
}

/// What leads `session`'s row in the sidebar, for element `id`.
pub(crate) fn mark(
    id: String,
    session: &SessionId,
    side: Rems,
    links: &Entity<PathLinks>,
    cx: &App,
) -> AnyElement {
    let row = links.read(cx).session(bare(session), cx);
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
    /// call that named it did.
    pub(crate) fn called(session: &SessionId, entries: &[Entry]) -> SharedString {
        let named = entries.iter().rev().find_map(|entry| {
            let Entry::Tool(tool) = entry else {
                return None;
            };
            entry.sent_to().filter(|to| *to == session)?;
            named_by(tool)
        });
        named.unwrap_or_else(|| "Session".into())
    }

    /// Entry `ix`, at `row`: the line of its turn's messages.
    pub(super) fn render_messaged(
        &self,
        row: usize,
        ix: usize,
        entries: &[Entry],
        open: &OpenHandler,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let id = SharedString::from(format!("messaged-{}", self.ix(ix)));
        let party = |session: &SessionId| {
            Party::of(session, || Self::called(session, entries), &self.links, cx)
        };
        let to = self.timeline.sent_to(row, entries);
        let bots = to.iter().filter(|to| party(to).is_bot).count();
        let whom: SharedString = match to.as_slice() {
            [one] => party(one).name,
            many if bots == many.len() => format!("{bots} bots").into(),
            many => format!("{} sessions", many.len()).into(),
        };
        // One for all the sessions of a project, which show the same.
        let mut leads = Vec::new();
        let mut marks = Vec::new();
        for to in &to {
            let row = self
                .links
                .read(cx)
                .session(bare(to), cx)
                .map(|(_, row)| row);
            let lead = row.map(|row| (row.bot, row.own_project(), row.added.clone()));
            if marks.len() < MARKS && !leads.contains(&lead) {
                let id = format!("{id}-mark-{}", marks.len());
                marks.push(mark(id, to, SMALL, &self.links, cx));
                leads.push(lead);
            }
        }
        let button = Button::new(id.clone())
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(format!("Messaged {whom}"))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .text_xs()
                    .child("Messaged")
                    .child(h_flex().flex_shrink_0().gap(space::PART).children(marks))
                    .child(div().min_w_0().truncate().child(whom)),
            );
        let button = if let [one] = to.as_slice() {
            let link = Link::Messages((*one).clone(), ix);
            let open = Rc::clone(open);
            button
                .on_click(move |_, window, cx| open(&link, window, cx))
                .into_any_element()
        } else {
            let parties: Rc<[_]> = to.iter().map(|to| ((*to).clone(), party(to))).collect();
            let (open, links) = (Rc::clone(open), self.links.clone());
            fit_popover(Popover::new(format!("{id}-list")), window)
                .anchor(Anchor::BottomCenter)
                .p_1()
                .trigger(button)
                .content(move |_, _, cx| {
                    let popover = cx.entity();
                    let rows = parties.iter().enumerate().map(|(n, (session, party))| {
                        let (open, popover) = (Rc::clone(&open), popover.clone());
                        let link = Link::Messages(session.clone(), ix);
                        ListItem::new(SharedString::from(format!("messaged-to-{n}")))
                            .accessibility_label(party.name.clone())
                            .rounded(cx.theme().radius)
                            .on_click(move |_, window, cx| {
                                popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                                open(&link, window, cx);
                            })
                            .child(recipient(n, session, party, &links, cx))
                    });
                    scrolled(v_flex().w(rems(20.)).max_w_full().children(rows))
                })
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
        let why = tool.card().and_then(|card| {
            card.facts().iter().find_map(|fact| match fact {
                ToolFact::Error(why) => Some(why.as_str()),
                _ => None,
            })
        });
        let said = SharedString::from(match why {
            Some(why) => format!("Couldn't message {to}: {why}"),
            None => format!("Couldn't message {to}"),
        });
        h_flex()
            .id(SharedString::from(format!("messaged-{}", self.ix(ix))))
            .test_support()
            .aria_label(said.clone())
            .w_full()
            .justify_center()
            .py(space::PART)
            .gap(space::SIBLING)
            .text_xs()
            .text_color(cx.theme().danger)
            .child(Icon::new(Lucide::CircleX).xsmall().flex_shrink_0())
            .child(div().min_w_0().child(said))
            .into_any_element()
    }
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
        .w_full()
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
