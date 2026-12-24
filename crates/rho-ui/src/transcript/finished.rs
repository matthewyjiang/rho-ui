//! What a finished turn leaves behind: a line under its prompt that sums up
//! its steps and folds them, if it took any, or says that it was cut short.

use std::{ops::Range, rc::Rc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _};
use gpui_kit::{
    div, AnyElement, App, Bounds, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{presentation, CutShort, Entry, Row};

use super::{scroll::Scroll, Action, ActionHandler, Feed, Transcript};
use crate::design::{space, tabular};
use crate::fold::Folding;
use crate::live;
use crate::parts::Items;
use crate::work::{self, Disclosure};

/// How a finished turn's working shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Working {
    /// Behind the turn's line.
    #[default]
    Folded,
    /// The person opened it.
    Open,
    /// The turn ended as the person read there: it stays as it was, under
    /// its line.
    Kept,
    /// The same, with its prompt in view: the line waits, as it would push
    /// down what they read.
    Unsaid,
}

impl Working {
    pub(super) fn is_open(self) -> bool {
        self != Self::Folded
    }

    /// Whether the turn's line shows.
    pub(super) fn is_said(self) -> bool {
        self != Self::Unsaid
    }

    pub(super) fn disclosure(self) -> Disclosure {
        if self.is_open() {
            Disclosure::Open
        } else {
            Disclosure::Folded
        }
    }
}

/// Where the live line goes: the end of the transcript's last item.
#[derive(Clone)]
pub(crate) struct Foot {
    scroll: Scroll,
    items: Rc<std::cell::RefCell<Items>>,
}

impl Foot {
    /// Where it was last drawn, if its item was on screen.
    pub(crate) fn at(&self, window: &Window) -> Option<Bounds<Pixels>> {
        let last = self.items.borrow().len().checked_sub(1)?;
        let row = *self.scroll.drawn().get(&last)?;
        Some(live::foot_of(row, window))
    }

    /// Where the transcript shows.
    pub(crate) fn view(&self) -> Bounds<Pixels> {
        self.scroll.view()
    }
}

impl Transcript {
    pub(crate) fn foot(&self) -> Foot {
        Foot {
            scroll: self.scroll.clone(),
            items: Rc::clone(&self.items),
        }
    }

    /// Goes to the end, as the button that jumps there does.
    pub(crate) fn jump_to_end(&self, cx: &mut App) {
        self.let_scroll();
        self.scroll.to_end(cx);
    }

    /// `turn` finished: its working folds, unless the person reads there.
    pub(super) fn finish(&mut self, turn: usize, entries: &[Entry], cx: &mut App) {
        let rows = self.timeline.turn_rows(turn);
        if let Some(prompt) = rows.clone().next() {
            let reads = |row: usize| {
                let mut items = self.items.borrow().of(row..row + 1);
                items.any(|item| self.scroll.on_screen(item))
            };
            let mut after = prompt + 1..rows.end;
            let working = if !self.scroll.is_scrolled_up(cx) {
                Working::Folded
            } else if reads(prompt) && after.clone().any(reads) {
                Working::Unsaid
            } else if after
                .any(|row| reads(row) && self.timeline.folds_in_working(turn, row, entries))
            {
                Working::Kept
            } else {
                Working::Folded
            };
            self.worked[turn] = working;
        }
        self.remeasure(rows, cx);
    }

    /// The lines that waited show once nothing being read moves for them:
    /// their prompt is out of view, or the person went to the end.
    pub(crate) fn say_finished(&mut self, cx: &mut App) {
        let height = self.scroll.view().size.height;
        for turn in 0..self.worked.len() {
            if self.worked[turn].is_said() {
                continue;
            }
            let prompt = self.timeline.turn_rows(turn).start;
            let items = self.items.borrow().of(prompt..prompt + 1);
            let in_view = self.scroll.down(items.end, cx) > Pixels::ZERO
                && self.scroll.down(items.start, cx) < height;
            if in_view && self.scroll.is_scrolled_up(cx) {
                continue;
            }
            self.worked[turn] = Working::Kept;
            self.remeasure(prompt..prompt + 1, cx);
        }
    }

    /// Opens `turn`'s working. All in one row, it opens as that row's steps,
    /// which the turn's line sums up already.
    pub(super) fn open_working(&mut self, turn: usize) {
        self.worked[turn] = Working::Open;
        if let Some(Range { start, end }) = self.timeline.working(turn) {
            if start + 1 == end {
                self.steps[start] = Disclosure::Open;
            }
        }
    }

    /// Whether the line of `row`'s turn sums up just what its own would.
    pub(super) fn is_said_above(&self, row: usize) -> bool {
        self.timeline.turn_of(row).is_some_and(|turn| {
            self.clock.is_finished(turn)
                && matches!(self.worked[turn], Working::Folded | Working::Open)
                && self.steps[row].is_open()
                && self.timeline.working(turn) == Some(row..row + 1)
        })
    }

    /// Whether `turn` has a line that opens its working.
    pub(super) fn has_line(&self, turn: usize) -> bool {
        self.clock.is_finished(turn)
            && self.worked[turn].is_said()
            && self.timeline.working(turn).is_some()
    }

    /// What `turn` did, summed up from its steps: "Ran 2 commands and read 4
    /// files".
    fn did(&self, turn: usize, entries: &[Entry]) -> Option<SharedString> {
        let rows = self.timeline.rows().get(self.timeline.working(turn)?)?;
        let entries_of = |row: &Row| match row {
            Row::Message(entry) => *entry..*entry + 1,
            Row::Work(run) => run.clone(),
        };
        let run = entries_of(rows.first()?).start..entries_of(rows.last()?).end;
        Some(rho_ui_core::summary(entries.get(run)?).text.into())
    }

    /// The line under `turn`'s prompt once it finished, if it took steps or
    /// was cut short.
    pub(super) fn render_finished(
        &self,
        turn: usize,
        entries: &[Entry],
        act: &ActionHandler,
        cx: &App,
    ) -> AnyElement {
        let cut = self.timeline.cut_short(turn, entries);
        let shows = self.clock.is_finished(turn)
            && self.worked[turn].is_said()
            && (cut.is_some() || self.timeline.working(turn).is_some());
        let line = if shows {
            self.finished_line(turn, cut, entries, act, cx)
        } else {
            div().into_any_element()
        };
        let fold = Folding::new(
            ElementId::Name(format!("turn-finished-{}", self.turn_ix(turn)).into()),
            if shows {
                Disclosure::Open
            } else {
                Disclosure::Folded
            },
            move |_, _| line,
        );
        // A replay's working comes after its prompt, and is not news.
        if self.feed == Feed::Replay {
            fold.at_once().into_any_element()
        } else {
            fold.into_any_element()
        }
    }

    fn finished_line(
        &self,
        turn: usize,
        cut: Option<CutShort>,
        entries: &[Entry],
        act: &ActionHandler,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let cut = cut.map(|cut| match cut {
            CutShort::Stopped => ("Stopped", theme.muted_foreground),
            CutShort::Failed => ("Failed", theme.danger),
        });
        let did = self.did(turn, entries);
        let took = (self.timeline.worked(turn, entries)).map(presentation::running);
        let said = match (cut, &did) {
            (Some((cut, _)), Some(did)) => format!("{cut} · {did}"),
            (Some((cut, _)), None) => cut.to_owned(),
            (None, did) => did.clone().unwrap_or_default().to_string(),
        };
        // The time shows with the steps; its name always has it.
        let name = match &took {
            Some(took) => format!("{said}, took {took}"),
            None => said,
        };
        let has_working = did.is_some();
        let working = self.worked[turn];
        let label = h_flex()
            .min_w_0()
            .gap(space::PART)
            .children(cut.map(|(cut, color)| div().flex_shrink_0().text_color(color).child(cut)))
            .children((cut.is_some() && has_working).then_some("·"))
            .children(did.map(|did| div().min_w_0().truncate().child(did)));
        let time = took
            .filter(|_| has_working && working.is_open())
            .map(|took| {
                div()
                    .flex_shrink_0()
                    .font_features(tabular())
                    .child(format!("· {took}"))
                    .into_any_element()
            });
        let fold = has_working.then_some(working.disclosure());
        let line = work::line(None, label.into_any_element(), time, fold, cx)
            .id(SharedString::from(format!("worked-{}", self.turn_ix(turn))))
            .test_support()
            .aria_label(name);
        let line = if has_working {
            let act = Rc::clone(act);
            let action = Action::Worked { turn };
            let line = line
                .aria_expanded(working.is_open())
                .w_auto()
                .max_w_full()
                .mx(-space::SIBLING)
                .px(space::SIBLING)
                .on_click(move |_, window, cx| act(action, window, cx));
            self.keys.mark(line, action, cx).into_any_element()
        } else {
            line.into_any_element()
        };
        div().pt_3().flex().child(line).into_any_element()
    }
}
