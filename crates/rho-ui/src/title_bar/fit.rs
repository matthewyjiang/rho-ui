//! How much of the title bar shows. Its text gives way first, each part
//! cut with an ellipsis; when even that leaves the path too little room,
//! the bar's parts give way in [`Step`]s, one a frame, measured against
//! the width the bar is laid out at: a narrower pane steps on to the next
//! once the path's room falls short, and a wider one steps back once the
//! bar is as wide as the looser step needed when it fell short.

use gpui_kit::Pixels;

/// What the bar shows, loosest first; each step gives up what the one
/// before it did, and more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Step {
    /// Every part, its text cut to fit.
    Whole,
    /// A lead's projects button counts its projects, as a session's counts
    /// its directories: "2" for "2 projects".
    Counted,
    /// The PR pill marks a watched PR with an eye, as the Work list does,
    /// for "| watched".
    Marked,
    /// The projects, the path and the title go; the PR pill and the
    /// controls stay.
    Bare,
}

impl Step {
    fn tighter(self) -> Option<Self> {
        match self {
            Self::Whole => Some(Self::Counted),
            Self::Counted => Some(Self::Marked),
            Self::Marked => Some(Self::Bare),
            Self::Bare => None,
        }
    }

    fn looser(self) -> Option<Self> {
        match self {
            Self::Whole => None,
            Self::Counted => Some(Self::Whole),
            Self::Marked => Some(Self::Counted),
            Self::Bare => Some(Self::Marked),
        }
    }

    /// Its place among the steps, [`Step::Whole`] first.
    fn index(self) -> usize {
        match self {
            Self::Whole => 0,
            Self::Counted => 1,
            Self::Marked => 2,
            Self::Bare => 3,
        }
    }
}

/// One bar's step, kept across frames, and what each looser step needed.
pub(crate) struct TitleFit {
    step: Step,
    /// By step, the bar width the step needed when it fell short: the
    /// width it was laid out at, plus the room the path lacked. The last
    /// step never falls short.
    needs: [Pixels; 3],
}

impl TitleFit {
    pub(crate) fn new() -> Self {
        Self {
            step: Step::Whole,
            needs: [Pixels::ZERO; 3],
        }
    }

    pub(crate) fn step(&self) -> Step {
        self.step
    }

    /// Takes a frame's measure: the bar `bar` wide left the path `room`,
    /// or no path at [`Step::Bare`], where it needs `least`. Steps on, or
    /// back, at most once; returns whether it did, so the bar is drawn
    /// again.
    pub(crate) fn measured(&mut self, bar: Pixels, room: Option<Pixels>, least: Pixels) -> bool {
        let short = room.filter(|&room| room < least);
        let next = match (short, self.step.tighter()) {
            (Some(room), Some(tighter)) => {
                self.needs[self.step.index()] = bar + (least - room);
                Some(tighter)
            }
            _ => self
                .step
                .looser()
                .filter(|looser| bar >= self.needs[looser.index()]),
        };
        let Some(next) = next else {
            return false;
        };
        self.step = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::Pixels;

    use super::{Step, TitleFit};

    /// `n` pixels, as the bar is measured.
    #[expect(
        clippy::disallowed_methods,
        reason = "the steps follow the bar's laid-out width, in pixels"
    )]
    fn px(n: f32) -> Pixels {
        gpui_kit::px(n)
    }

    /// The path's room in a bar `bar` wide at `step`, where the bar's
    /// other parts take `taken`, by step.
    fn room(bar: f32, step: Step, taken: [f32; 4]) -> Option<Pixels> {
        (step != Step::Bare).then(|| px((bar - taken[step.index()]).max(0.)))
    }

    /// Narrowing steps on until the path has its room, one step a frame;
    /// widening steps back at the widths the looser steps measured, and a
    /// width held still never flickers between two steps.
    #[test]
    fn steps_follow_the_bar_both_ways() {
        let taken = [300., 240., 200., 150.];
        let least = px(80.);
        let mut fit = TitleFit::new();
        let settle = |fit: &mut TitleFit, bar: f32| {
            for _ in 0..8 {
                let room = room(bar, fit.step(), taken);
                if !fit.measured(px(bar), room, least) {
                    break;
                }
            }
            fit.step()
        };
        let steps =
            [500., 370., 300., 200., 300., 330., 380., 500.].map(|bar| settle(&mut fit, bar));
        assert_eq!(
            steps,
            [
                Step::Whole,
                Step::Counted,
                Step::Marked,
                Step::Bare,
                Step::Marked,
                Step::Counted,
                Step::Whole,
                Step::Whole,
            ]
        );
        assert!(!fit.measured(px(380.), room(380., fit.step(), taken), least));
    }
}
