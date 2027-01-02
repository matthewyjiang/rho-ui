//! The board: a column for each stage, with a card for each piece of work
//! that has agents there.

use std::collections::HashMap;

use gpui_kit::component::{h_flex, list::ListItem};
use rho_ui_core::Kind;

use super::super::parts::name;
use super::agent_row::{item_id, opens, Name, Place};
use super::*;
use crate::design::space;

/// A stage's column.
struct Lane {
    stage: Stage,
    cards: Vec<Card>,
}

/// A piece of work in one column: a workstream with its agents that are at
/// this stage, or an agent without one.
struct Card {
    id: SessionKey,
    title: SharedString,
    /// Its own session, when that is at this stage.
    own: Option<Agent>,
    agents: Vec<Agent>,
}

impl Card {
    /// Whether its own session has a row, not just its name for a title.
    fn shows_own(&self) -> bool {
        let own = self.own.as_ref();
        own.is_some_and(|own| self.agents.is_empty() || own.presses())
    }

    /// What the keyboard is at on its title.
    fn title_row(&self, stage: Stage) -> RowId {
        if self.own.is_some() {
            RowId::Session(self.id.clone())
        } else {
            RowId::Title(self.id.clone(), stage)
        }
    }

    /// Its rows from the top.
    fn rows(&self, stage: Stage) -> impl Iterator<Item = RowId> + '_ {
        let agents = self.agents.iter();
        std::iter::once(self.title_row(stage))
            .chain(agents.map(|agent| RowId::Session(agent.id.clone())))
    }
}

impl Lane {
    /// How many agents it says it has: a card's title is none.
    fn count(&self) -> usize {
        let cards = self.cards.iter();
        cards
            .map(|card| card.agents.len() + usize::from(card.shows_own()))
            .sum()
    }
}

/// The workstreams and workers, plus any deeper session waiting on the user.
fn tree_rows(tree: &LeadTree) -> impl Iterator<Item = usize> + '_ {
    let streams = tree.active.iter().chain(&tree.done);
    let family = streams
        .flat_map(|stream| std::iter::once(stream.row).chain(stream.workers.iter().copied()));
    let mut seen = HashSet::new();
    family
        .chain(tree.waiting.iter().copied())
        .filter(move |ix| seen.insert(*ix))
}

impl AgentsSurface {
    fn lanes(&self, cx: &App) -> Vec<Lane> {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let stages = stages(list, prs);
        // Looking each up in the list would scan it every time.
        let rows: HashMap<_, _> = list.rows().map(|row| (&row.id, row)).collect();
        let above = |row: &Row| {
            let parent = row.folds_under().filter(|id| **id != self.session)?;
            rows.get(parent).copied()
        };
        let mut lanes = Stage::ALL.map(|stage| Lane {
            stage,
            cards: Vec::new(),
        });
        let mut add = |row: &Row| {
            if row.is_channels() {
                return;
            }
            let Some(agent) = Agent::of(list, row, prs, &stages) else {
                return;
            };
            if !self.filters.matches(row, &agent, prs)
                || !(self.matches(row, agent.rollup, cx)
                    || above(row).is_some_and(|parent| self.contains(&parent.display_title())))
            {
                return;
            }
            // The piece of work is what the lead or the bot started itself.
            let started = |row: &Row| above(row).filter(|parent| parent.kind != Kind::Lead);
            let mut work = row;
            while let Some(parent) = started(work) {
                work = parent;
            }
            let [waiting, working, finished] = &mut lanes;
            let cards = match agent.stage {
                Stage::NeedsYou => &mut waiting.cards,
                Stage::InProgress => &mut working.cards,
                Stage::Finished => &mut finished.cards,
            };
            let at = cards.iter().position(|card| card.id == work.id);
            let at = at.unwrap_or_else(|| {
                cards.push(Card {
                    id: work.id.clone(),
                    title: work.display_title().into(),
                    own: None,
                    agents: Vec::new(),
                });
                cards.len() - 1
            });
            if agent.id == work.id {
                cards[at].own = Some(agent);
            } else {
                cards[at].agents.push(agent);
            }
        };
        let tree = self.tree(list);
        if let Some(tree) = &tree {
            for ix in tree_rows(tree) {
                add(list.row_at(ix));
            }
        }
        for row in list.agents_of(&self.session) {
            if tree.is_none() || row.is_delegated() {
                add(row);
            }
        }
        if self.kind == Family::Bot {
            for lead in list.leads_started_by(&self.session) {
                delegated(list, lead).for_each(&mut add);
                if let Some(tree) = list.lead_tree(&lead.id) {
                    for ix in tree_rows(&tree) {
                        add(list.row_at(ix));
                    }
                }
            }
        }
        lanes
            .into_iter()
            .filter(|lane| !lane.cards.is_empty())
            .collect()
    }

    pub(super) fn board(&mut self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let lanes = self.lanes(cx);
        let heard = heard_only(self.sidebar.read(cx).list());
        let can_open = |id: &RowId| id.session().is_some_and(|id| !heard.contains(id));
        self.walked.clear();
        for lane in &lanes {
            let rows = lane.cards.iter().flat_map(|card| card.rows(lane.stage));
            self.walked.extend(rows.filter(can_open));
        }
        self.follow_matches();
        if lanes.is_empty() {
            return self.empty();
        }
        let lanes = lanes.into_iter().map(|lane| {
            let header = lane_header(lane.stage.into(), lane.count(), cx);
            let cards = lane.cards.into_iter().map(|card| {
                let rows = self.card_rows(card, lane.stage, cx).into_iter();
                let rows = rows.map(|mut item| {
                    item.row.take_if(|(id, _)| !can_open(id));
                    self.draw(item, cx)
                });
                // With each row's own padding, 12 px to its text.
                v_flex()
                    .px_1()
                    .py_1p5()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().background)
                    .children(rows)
            });
            v_flex()
                .flex_1()
                // As many side by side as have this much room.
                .flex_basis(rems(12.))
                .min_w_0()
                .p_2()
                .gap_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(header)
                .children(cards)
        });
        let board = h_flex()
            .id("agents-board")
            .test_support()
            .flex_wrap()
            .items_start()
            .gap_3()
            .px_3()
            .pt(space::SIBLING)
            .pb_3()
            .children(lanes);
        self.scrolled(board, window, cx)
    }

    /// `card`'s title, then its agents. A session that is all of its card,
    /// or that has to be seen itself, has its name for the title.
    fn card_rows(&self, mut card: Card, stage: Stage, cx: &Context<'_, Self>) -> Vec<Item> {
        let title = if card.shows_own() {
            let own = card.own.take();
            own.map(|own| self.agent_row(own, Name::Title, Place::Card, cx))
        } else {
            Some(card_title(&card, stage, cx))
        };
        let agents = card.agents.into_iter();
        title
            .into_iter()
            .chain(agents.map(|agent| self.agent_row(agent, Name::Plain, Place::Card, cx)))
            .collect()
    }
}

/// The name of `card`'s workstream, which opens it.
fn card_title(card: &Card, stage: Stage, cx: &Context<'_, AgentsSurface>) -> Item {
    let id = card.title_row(stage);
    let row_id = match &id {
        RowId::Title(..) => SharedString::from(format!("{}-item", id.element_id())),
        _ => item_id(&card.id),
    };
    let title = name(&row_id, card.title.clone()).font_semibold();
    let row = ListItem::new(row_id)
        .accessibility_label(card.title.clone())
        .px_2()
        .py_1()
        .rounded(cx.theme().radius)
        .child(title);
    Item::row(id, card.title.clone(), opens(row, &card.id, cx))
}

/// The header of `part`'s lane, over `count` agents: "Needs you · 5", which
/// stands out, as its cards don't each say that they wait.
fn lane_header(part: AgentsPart, count: usize, cx: &App) -> impl IntoElement {
    let label = SharedString::from(format!("{} · {count}", part.label()));
    let header = h_flex()
        .id(part_id(part))
        .test_support()
        .aria_label(label.clone())
        .gap(space::PART);
    header_type(header, cx)
        .pb_1()
        .when(part == AgentsPart::NeedsYou, |header| {
            let (icon, color) = sidebar::status_icon(Status::NeedsYou(None), cx.theme());
            header.text_color(color).child(Icon::new(icon).xsmall())
        })
        .child(label)
}
