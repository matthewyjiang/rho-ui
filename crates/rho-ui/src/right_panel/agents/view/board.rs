//! The board scrolls as one list, even with several lanes side by side.
//! Kit's virtual list needs heights up front; GPUI's list measures just
//! the rows it shows, including questions that wrap.

use gpui_kit::component::{button::ButtonVariants as _, h_flex, ElementExt as _};
use gpui_kit::{list, ListAlignment, ListOffset, ListState, Pixels};

use super::super::parts::question_text;
use super::*;
use crate::design::space;
use crate::session_list::{LeadTree, Status};

struct Lane {
    part: Part,
    cards: Vec<Agent>,
}

pub(super) struct Board {
    lanes: Vec<Lane>,
    columns: usize,
    scroll: ListState,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            lanes: Vec::new(),
            columns: 1,
            scroll: ListState::new(0, ListAlignment::Top, Pixels::ZERO),
        }
    }
}

fn height(group: &[Lane]) -> usize {
    group
        .iter()
        .map(|lane| lane.cards.len())
        .max()
        .unwrap_or_default()
}

impl Board {
    fn layout(&mut self, width: Pixels, rem: Pixels) {
        // The original board's 12 rem lane basis, with gap_3 between
        // lanes and the same inset at both edges.
        let gap = rems(0.75).to_pixels(rem);
        let lane = rems(12.).to_pixels(rem);
        let columns = (1..=self.lanes.len())
            .filter(|&n| (lane + gap) * n + gap <= width)
            .count()
            .max(1);
        let count = self.lanes.chunks(columns).map(height).sum();
        let old = self.scroll.item_count();
        if old == 0 || columns != self.columns {
            self.columns = columns;
            // Estimate two lines, their padding and the gap until each row is measured.
            self.scroll
                .reset_with_uniform_height(count, rems(4.).to_pixels(rem));
        } else if old != count {
            self.scroll
                .splice(count.min(old)..old, count.saturating_sub(old));
        }
    }

    pub(super) fn reveal(&self, id: &RowId) {
        let Some(id) = id.session() else { return };
        let mut start = 0;
        for group in self.lanes.chunks(self.columns) {
            for lane in group {
                if let Some(ix) = lane.cards.iter().position(|agent| agent.id == *id) {
                    let item_ix = start + ix;
                    // A height estimate can miss a lane heading or a wrapped question.
                    // Anchor an unmeasured row by index rather than its estimated bottom.
                    if self.scroll.bounds_for_item(item_ix).is_some() {
                        self.scroll.scroll_to_reveal_item(item_ix);
                    } else {
                        self.scroll.scroll_to(ListOffset {
                            item_ix,
                            offset_in_item: Pixels::ZERO,
                        });
                    }
                    return;
                }
            }
            start += height(group);
        }
    }

    fn row(&self, mut ix: usize) -> Option<(&[Lane], usize)> {
        for group in self.lanes.chunks(self.columns) {
            if ix < height(group) {
                return Some((group, ix));
            }
            ix -= height(group);
        }
        None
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
        let open = OpenWork::of(list, prs);
        let mut lanes = Stage::ALL.map(|stage| Lane {
            part: stage.into(),
            cards: Vec::new(),
        });
        let mut add = |row: &Row| {
            if row.is_channels() {
                return;
            }
            let Some(agent) = Agent::of(list, row, prs, &open) else {
                return;
            };
            if self.filters.matches(row, &agent, prs)
                && (self.matches(row, agent.rollup, cx)
                    || row
                        .folds_under()
                        .filter(|id| **id != self.session)
                        .and_then(|id| list.row(id))
                        .is_some_and(|parent| self.contains(&parent.display_title())))
            {
                let [waiting, working, finished] = &mut lanes;
                let lane = match agent.stage() {
                    Stage::NeedsYou => waiting,
                    Stage::InProgress => working,
                    Stage::Finished => finished,
                };
                lane.cards.push(agent);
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
        self.walked.clear();
        self.walked.extend(
            lanes
                .iter()
                .flat_map(|lane| &lane.cards)
                .filter(|card| !heard.contains(&card.id))
                .map(|card| RowId::Session(card.id.clone())),
        );
        self.follow_matches();
        let board = self.board.as_mut().expect("board selected");
        board.lanes = lanes;
        if board.lanes.is_empty() {
            return self.empty();
        }
        let scroll = board.scroll.clone();
        let view = cx.weak_entity();
        let render = cx.processor(|this, ix, _: &mut Window, cx| this.board_row(ix, cx));
        let body = div()
            .id("agents-board")
            .test_support()
            .aria_label(Surface::Agents.label())
            .relative()
            .size_full()
            // Measure before the list asks for its first row, including on resize.
            .on_prepaint(move |bounds, window, cx| {
                let _ = view.update(cx, |this, _| {
                    if let Some(board) = &mut this.board {
                        board.layout(bounds.size.width, window.rem_size());
                    }
                });
            })
            .child(list(scroll.clone(), render).size_full())
            .vertical_scrollbar(&scroll);
        self.cursor
            .list(row_keys::leaves(body), Self::row_key, window, cx)
            .into_any_element()
    }

    fn board_row(&self, at: usize, cx: &Context<'_, Self>) -> AnyElement {
        let Some((group, ix)) = self.board.as_ref().and_then(|board| board.row(at)) else {
            return div().into_any_element();
        };
        let sessions = self.sidebar.read(cx).list();
        let cells = group.iter().map(|lane| {
            let cell = v_flex().flex_1().min_w_0();
            let Some(agent) = lane.cards.get(ix) else {
                return cell;
            };
            let Some(row) = sessions.row(&agent.id) else {
                return cell;
            };
            let parent = row
                .folds_under()
                .filter(|id| **id != self.session)
                .and_then(|id| sessions.row(id));
            let mut card = self.card(agent, row, parent, cx);
            if row.only_heard() {
                card.row = None;
            }
            cell.bg(cx.theme().muted)
                .px_2()
                .pb_2()
                .gap_2()
                .when(ix == 0, |cell| {
                    cell.rounded_t(cx.theme().radius).pt_2().child(lane_header(
                        lane.part,
                        lane.cards.len(),
                        cx,
                    ))
                })
                .when(ix + 1 == lane.cards.len(), |cell| {
                    cell.rounded_b(cx.theme().radius)
                })
                .child(self.draw(card, cx))
        });
        h_flex()
            .w_full()
            .items_stretch()
            .px_3()
            .gap_3()
            .when(ix == 0, |row| row.pt(space::SIBLING))
            .when(ix + 1 == height(group), Styled::pb_3)
            .children(cells)
            .into_any_element()
    }
    /// `agent`'s card, from its `row`: its title, that of the `parent` it is
    /// under, what it asks the person, and its state, where its lane
    /// doesn't say it. It opens the agent.
    fn card(&self, agent: &Agent, row: &Row, parent: Option<&Row>, cx: &Context<'_, Self>) -> Item {
        let row_id: SharedString = format!("agents-item-{}", agent.id).into();
        let id = agent.id.clone();
        // The job list can still hold a request its open view saw answered.
        let waits = matches!(agent.status, Some(Status::NeedsYou(_)));
        let rollup = if waits {
            Rollup {
                says: None,
                under: None,
                ..agent.rollup
            }
        } else {
            agent.rollup
        };
        let state = self.agent_state(agent, rollup, &row_id, cx);
        let list = self.sidebar.read(cx).list();
        let asks = row.asks.iter().filter(|_| waits);
        let asks = asks.enumerate().map(|(ix, ask)| {
            question_text(
                format!("{row_id}-ask-{ix}").into(),
                sidebar::question(list, row, ask),
            )
            .into_any_element()
        });
        let parent = parent.map(|row| {
            div()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(row.display_title()))
                .into_any_element()
        });
        let lines = parent.into_iter().chain(asks).chain(state);
        let card = Button::new(row_id.clone())
            .ghost()
            .tab_stop(false)
            .h_auto()
            .w_full()
            .accessibility_label(agent.title.clone())
            .px_2()
            .py_2()
            .rounded(cx.theme().radius)
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().truncate().child(agent.title.clone()))
                    .children(lines),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(agent.id.clone()), agent.title.clone(), card)
    }
}

/// The header of `part`'s lane, over `count` cards: "Needs you · 5", which
/// stands out, as its cards don't each say that they wait.
fn lane_header(part: Part, count: usize, cx: &App) -> impl IntoElement {
    let label = SharedString::from(format!("{} · {count}", part.label()));
    let header = h_flex()
        .id(part.id())
        .test_support()
        .aria_label(label.clone())
        .gap(space::PART);
    header_type(header, cx)
        .pb_1()
        .when(part == Part::NeedsYou, |header| {
            let (icon, color) = sidebar::status_icon(Status::NeedsYou(None), cx.theme());
            header.text_color(color).child(Icon::new(icon).xsmall())
        })
        .child(label)
}
