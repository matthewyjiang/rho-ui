//! What a finished turn leaves behind: a line under its prompt that sums up
//! its steps and folds them, if it took any, or says that it was cut short.
//! Opened, it says whole why the turn failed.

use std::{borrow::Cow, rc::Rc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{presentation, CutShort, Entry, Row};

use super::{reason, Action, ActionHandler, Feed, Transcript};
use crate::design::{space, tabular};
use crate::fold::Folding;
use crate::work::{self, Disclosure, Height};

/// How a finished turn's working shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Working {
    /// Behind the turn's line.
    Folded,
    /// Folded without motion, off screen or in place of a folded row.
    Past,
    /// The person opened it.
    Open,
    /// The turn ended as the person read there: show its steps without motion.
    Kept,
    /// The same, with its prompt in view: the line waits, as it would push
    /// down what they read.
    Unsaid,
    /// It is the part of the daemon's turn before a steer: it stays as it
    /// was until that turn ends.
    Joined,
}

impl Working {
    pub(super) fn is_open(self) -> bool {
        !matches!(self, Self::Folded | Self::Past)
    }

    /// Whether the turn's line shows.
    pub(super) fn is_said(self) -> bool {
        !matches!(self, Self::Unsaid | Self::Joined)
    }

    /// Whether it came to be so at once, with nothing to see move.
    pub(super) fn is_still(self) -> bool {
        matches!(self, Self::Past | Self::Kept | Self::Unsaid | Self::Joined)
    }

    pub(super) fn disclosure(self) -> Disclosure {
        if self.is_open() {
            Disclosure::Open
        } else {
            Disclosure::Folded
        }
    }
}

/// How a turn was cut short, as its line says it.
pub(super) struct Cut<'a> {
    word: &'static str,
    failed: bool,
    why: Option<Cow<'a, str>>,
}

impl<'a> Cut<'a> {
    /// `reason` is why it failed, where the line says so.
    pub(super) fn new(cut: &CutShort, reason: Option<&'a str>) -> Self {
        let stopped = |why: &'static str| Self {
            word: "Stopped",
            failed: false,
            why: Some(why.into()),
        };
        match cut {
            CutShort::Stopped => Self {
                word: "Stopped",
                failed: false,
                why: None,
            },
            CutShort::Refused => stopped("content filter"),
            CutShort::TokenLimit => stopped("token limit"),
            CutShort::StepLimit => stopped("step limit"),
            CutShort::TimedOut => stopped("time limit"),
            CutShort::Failed { .. } => Self {
                word: "Failed",
                failed: true,
                why: reason.map(reason::in_short),
            },
        }
    }

    /// All of it, as "Stopped: time limit".
    pub(super) fn words(&self) -> String {
        match &self.why {
            Some(why) => format!("{}: {why}", self.word),
            None => self.word.to_owned(),
        }
    }

    fn render(self, cx: &App) -> gpui_kit::Div {
        let theme = cx.theme();
        let color = if self.failed {
            theme.danger
        } else {
            theme.muted_foreground
        };
        let word = match self.why {
            Some(_) => format!("{}:", self.word),
            None => self.word.to_owned(),
        };
        let mut said = h_flex().min_w_0().gap_1();
        // The reason gives way before what the turn did.
        said.style().flex_shrink = Some(1000.);
        said.child(div().flex_shrink_0().text_color(color).child(word))
            .children((self.why).map(|why| div().min_w_0().truncate().child(why.into_owned())))
    }
}

/// The accessible name of a turn's line: all of it, with why it failed whole
/// and the time, which shows with the steps.
fn name(
    cut: Option<&Cut<'_>>,
    reason: Option<&str>,
    did: Option<&str>,
    took: Option<&str>,
) -> String {
    let cut = cut.map(|cut| match reason.or(cut.why.as_deref()) {
        Some(why) => format!("{}: {why}", cut.word),
        None => cut.word.to_owned(),
    });
    let said: Vec<&str> = cut.as_deref().into_iter().chain(did).collect();
    let took = took.map_or_else(String::new, |took| format!(", took {took}"));
    format!("{}{took}", said.join(" · "))
}

impl Transcript {
    /// The box over the composer says how the latest turn was `cut` short, or
    /// there is none.
    pub(crate) fn set_boxed(&mut self, cut: Option<&CutShort>) {
        self.boxed = cut.cloned();
    }

    /// `turn` finished: its working folds, unless the person reads there. So
    /// does what came before a steer that joined it.
    pub(super) fn finish(&mut self, turn: usize, entries: &[Entry], cx: &mut App) {
        if let Some(before) = turn
            .checked_sub(1)
            .filter(|&before| self.worked[before] == Working::Joined)
        {
            self.finish(before, entries, cx);
        }
        let rows = self.timeline.turn_rows(turn);
        if let Some(prompt) = rows.clone().next() {
            let reads = |row: usize| {
                let mut items = self.items.borrow().of(row..row + 1);
                items.any(|item| self.scroll.on_screen(item))
            };
            let mut after = prompt + 1..rows.end;
            let working = if !self.scroll.is_read(cx) {
                Working::Folded
            } else if self.lone_summary(turn) {
                if !self.steps[prompt + 1].is_open() || !reads(prompt + 1) {
                    Working::Past
                } else {
                    Working::Kept
                }
            } else if reads(prompt) && after.clone().any(reads) {
                Working::Unsaid
            } else if after.any(|row| reads(row) && self.folds(row, entries).is_some()) {
                Working::Kept
            } else {
                Working::Past
            };
            if matches!(working, Working::Kept | Working::Past) {
                self.keep_steps(turn, working, cx);
            }
            self.worked[turn] = working;
        }
        self.ending_changed(turn, entries, cx);
        self.remeasure(rows, cx);
    }

    /// The lines that waited show once nothing being read moves for them:
    /// their prompt is out of view, or the person went to the end.
    pub(crate) fn say_finished(&mut self, cx: &mut App) {
        let height = self.scroll.view().size.height;
        for turn in 0..self.worked.len() {
            if self.worked[turn] != Working::Unsaid {
                continue;
            }
            let prompt = self.timeline.turn_rows(turn).start;
            let items = self.items.borrow().of(prompt..prompt + 1);
            let in_view = self.scroll.down(items.end, cx) > Pixels::ZERO
                && self.scroll.down(items.start, cx) < height;
            if in_view && self.scroll.is_read(cx) {
                continue;
            }
            if self.scroll.is_read(cx) {
                self.keep_steps(turn, Working::Kept, cx);
            }
            self.worked[turn] = Working::Kept;
            self.remeasure(self.timeline.turn_rows(turn), cx);
        }
    }

    /// A turn line can replace a lone summary in place, open or closed.
    pub(super) fn lone_summary(&self, turn: usize) -> bool {
        self.timeline
            .working(turn)
            .is_some_and(|rows| rows.len() == 1 && self.has_summary(rows.start))
    }

    /// If the top item loses its summary, hold the first step below it,
    /// or the following answer when the whole row folds away.
    fn keep_steps(&self, turn: usize, working: Working, cx: &mut App) {
        let top = self.scroll.top(cx);
        if let Some(down) = self.after_summary(turn, top.item_ix, -top.offset_in_item, working, cx)
        {
            self.scroll.put(top.item_ix, down, cx);
        }
    }

    /// Where the same item starts after the turn takes over its summary.
    pub(super) fn after_summary(
        &self,
        turn: usize,
        item: usize,
        down: Pixels,
        working: Working,
        cx: &App,
    ) -> Option<Pixels> {
        let row = self.items.borrow().locate(item)?.row;
        if self.timeline.turn_of(row) != Some(turn) || !self.has_summary(row) {
            return None;
        }
        if working == Working::Past {
            return Some(self.scroll.down(item + 1, cx));
        }
        self.steps[row]
            .is_open()
            .then(|| down + cx.theme().font_size * work::ICON_REMS)
    }

    pub(super) fn has_summary(&self, row: usize) -> bool {
        matches!(self.timeline.rows().get(row), Some(Row::Work(run)) if run.len() > 1)
    }

    pub(super) fn lists_steps(&self, row: usize) -> bool {
        self.step_fold(row).is_none_or(Disclosure::is_open)
    }

    /// Only a run with several steps and no turn line has its own fold.
    pub(super) fn step_fold(&self, row: usize) -> Option<Disclosure> {
        let summed = !self.is_plain_chat()
            && self
                .timeline
                .turn_of(row)
                .is_some_and(|turn| self.clock.is_finished(turn) && self.worked[turn].is_said());
        (self.has_summary(row) && !summed).then(|| self.steps[row])
    }

    /// Whether `turn` has a line that opens its working, or why it failed.
    pub(super) fn has_line(&self, turn: usize, entries: &[Entry]) -> bool {
        !self.is_plain_chat()
            && self.clock.is_finished(turn)
            && self.worked[turn].is_said()
            && (self.timeline.working(turn).is_some() || self.reason(turn, entries).is_some())
    }

    /// Whether `turn`'s line is open.
    pub(super) fn is_unfolded(&self, turn: usize) -> bool {
        let working = self.worked[turn];
        // What a turn without working opens is the reason alone, which only
        // the person opens.
        working == Working::Open || (working.is_open() && self.timeline.working(turn).is_some())
    }

    /// Why `turn` failed, if it did and the daemon says.
    pub(super) fn reason<'a>(&self, turn: usize, entries: &'a [Entry]) -> Option<&'a str> {
        match self.timeline.cut_short(turn, entries)? {
            CutShort::Failed { reason } => reason.as_deref().filter(|why| !why.trim().is_empty()),
            _ => None,
        }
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
        let shows = !self.is_plain_chat()
            && self.clock.is_finished(turn)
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
        let fold = self.scroll.folds(fold);
        // A replay's working comes after its prompt, and is not news.
        if self.feed == Feed::Replay || self.worked[turn].is_still() {
            fold.at_once().into_any_element()
        } else {
            fold.into_any_element()
        }
    }

    fn finished_line(
        &self,
        turn: usize,
        cut: Option<&CutShort>,
        entries: &[Entry],
        act: &ActionHandler,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let reason = self.reason(turn, entries);
        let did = self.did(turn, entries);
        let has_working = did.is_some();
        let opens = has_working || reason.is_some();
        let is_open = self.is_unfolded(turn);
        // Open for the person, the line leaves the reason to the text under
        // it, and the latest turn's to the box over the composer.
        let says_whole = self.worked[turn] == Working::Open;
        let boxed = turn + 1 == self.timeline.turns().len() && cut == self.boxed.as_ref();
        let why = reason.filter(|_| !says_whole && !boxed);
        let cut = cut.map(|cut| Cut::new(cut, why));
        let took = (self.timeline.worked(turn, entries)).map(presentation::running);
        let name = name(cut.as_ref(), reason, did.as_deref(), took.as_deref());
        let dot = (cut.is_some() && has_working).then_some("·");
        let label = h_flex()
            .min_w_0()
            .gap(space::PART)
            .children(cut.map(|cut| cut.render(cx)))
            .children(dot)
            .children(did.map(|did| div().min_w_0().truncate().child(did)));
        let time = took.filter(|_| has_working && is_open).map(|took| {
            div()
                .flex_shrink_0()
                .font_features(tabular())
                .child(format!("· {took}"))
                .into_any_element()
        });
        let shows = if is_open {
            Disclosure::Open
        } else {
            Disclosure::Folded
        };
        let id = self.turn_ix(turn);
        let line = work::line(
            None,
            label.into_any_element(),
            time,
            opens.then_some(shows),
            cx,
        )
        .id(SharedString::from(format!("worked-{id}")))
        .test_support()
        .aria_label(name);
        let whole = reason.map(|reason| SharedString::from(reason.trim().to_owned()));
        let line = if opens {
            let act = Rc::clone(act);
            let action = Action::Worked { turn };
            let line = line
                .aria_expanded(is_open)
                .w_auto()
                .max_w_full()
                .mx(-space::SIBLING)
                .px(space::SIBLING)
                .when_some(whole.clone().filter(|_| !says_whole), |line, whole| {
                    line.tooltip(reason::tooltip(whole))
                })
                .on_click(move |_, window, cx| act(action, window, cx));
            self.keys.mark(line, action, cx).into_any_element()
        } else {
            line.into_any_element()
        };
        let whole = whole.map(|whole| {
            let shows = if says_whole {
                Disclosure::Open
            } else {
                Disclosure::Folded
            };
            let color = theme.muted_foreground;
            self.scroll.folds(Folding::new(
                SharedString::from(format!("turn-reason-{id}")),
                shows,
                move |_, cx| {
                    let text = div().text_color(color).child(whole).into_any_element();
                    work::part("why", id, Height::Capped, text, cx).into_any_element()
                },
            ))
        });
        // When this replaces a running summary, move the gap from above
        // the line to below it so the steps stay where they were.
        let replaces = self.worked[turn] == Working::Kept && self.lone_summary(turn);
        div()
            .when(!replaces, gpui_kit::Styled::pt_3)
            .child(div().flex().child(line))
            .children(whole)
            .into_any_element()
    }
}
