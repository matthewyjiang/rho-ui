//! How much of the title bar shows. Its text gives way first, each part
//! cut with an ellipsis, the project names harder than the title, which
//! keeps about 20 characters; short of that, the bar's parts give way in
//! [`Step`]s, one a frame, the PR pill and
//! the triggers' button first. Each frame the bar measures
//! the width its step needs: the path's least at that step beside the
//! parts that never shrink, which keep their width even past the bar's
//! edge. Narrower than that, it steps on; as wide as the looser step
//! needed when it was measured, it steps back. A step's need that changes
//! means the bar's parts did, as does a path of another width at any step,
//! so the looser steps' are measured again.

use gpui_kit::Pixels;

/// What the bar shows, loosest first; each step gives up what the one
/// before it did, and more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Every part, its text cut to fit, the title keeping its least.
    Whole,
    /// The PR pill goes compact: it marks a watched PR with an eye, as the
    /// Agents list does, for "| watched". The triggers' button keeps its
    /// icon alone.
    Compact,
    /// The title gives up its least, down to a few characters.
    Tight,
    /// The projects, the path and the title go, but for the title of a
    /// phone's page; the PR pill and the controls stay.
    Bare,
}

/// The steps in order, loosest first.
const LADDER: [Step; 4] = [Step::Whole, Step::Compact, Step::Tight, Step::Bare];

impl Step {
    /// Whether the PR pill and the triggers' button are compact.
    pub(crate) fn is_compact(self) -> bool {
        self != Self::Whole
    }

    /// Whether the title keeps its least, about 20 characters.
    pub(crate) fn holds_title(self) -> bool {
        matches!(self, Self::Whole | Self::Compact)
    }

    /// Whether the bar shows the projects, the path and the title.
    pub(crate) fn shows_path(self) -> bool {
        self != Self::Bare
    }

    /// Its place in [`LADDER`].
    fn index(self) -> usize {
        LADDER
            .iter()
            .position(|&step| step == self)
            .unwrap_or_default()
    }
}

/// One bar's step, kept across frames, and the width each step needed
/// when the bar last showed it.
pub(crate) struct TitleFit {
    step: Step,
    /// By [`Step::index`]; `None` until measured, or once the bar's parts
    /// changed since.
    needs: [Option<Pixels>; LADDER.len()],
    /// The path's least while the title keeps its own, and once it is a
    /// stub.
    path: [Pixels; 2],
}

/// The most a need moves by rounding alone, in pixels: GPUI rounds edges to
/// device pixels, and a need adds two widths between them, each off by up to
/// one.
const ROUNDING: f32 = 2.;

impl TitleFit {
    pub(crate) fn new() -> Self {
        Self {
            step: Step::Whole,
            needs: [None; LADDER.len()],
            path: [Pixels::ZERO; 2],
        }
    }

    pub(crate) fn step(&self) -> Step {
        self.step
    }

    /// Takes the path's leasts, held and as a stub: a new title, other
    /// projects or another font can change what a looser step needs and not
    /// what the bar's own does.
    pub(crate) fn follow(&mut self, path: [Pixels; 2]) {
        if self.path != path {
            self.path = path;
            self.needs.fill(None);
        }
    }

    /// Takes a frame's measure: the bar is `bar` wide, and its step needs
    /// `need`. Steps on, or back, at most once; returns whether it did, so
    /// the bar is drawn again. A looser step not measured since the bar's
    /// parts changed is tried, and measured.
    pub(crate) fn measured(&mut self, bar: Pixels, need: Pixels) -> bool {
        let at = self.step.index();
        if self.needs[at].is_some_and(|known| f32::from(known - need).abs() > ROUNDING) {
            self.needs[..at].fill(None);
        }
        self.needs[at] = Some(need);
        let next = if bar < need {
            LADDER.get(at + 1)
        } else {
            at.checked_sub(1)
                .filter(|&looser| self.needs[looser].is_none_or(|needs| bar >= needs))
                .map(|looser| &LADDER[looser])
        };
        let Some(&next) = next else {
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

    /// Measures a bar `bar` wide until it settles, its steps needing
    /// `needs`; returns the step it settles at.
    fn settle(fit: &mut TitleFit, bar: f32, needs: [f32; 4]) -> Step {
        for _ in 0..8 {
            let need = needs[fit.step().index()];
            if !fit.measured(px(bar), px(need)) {
                break;
            }
        }
        fit.step()
    }

    /// Narrowing steps on until the bar fits, one step a frame, though the
    /// bar is narrower than its unshrinking parts; widening steps back at
    /// the widths the looser steps measured, and a width held still never
    /// flickers between two steps.
    #[test]
    fn steps_follow_the_bar_both_ways() {
        let needs = [380., 320., 280., 230.];
        let mut fit = TitleFit::new();
        let steps = [500., 370., 300., 176., 300., 330., 380., 500.]
            .map(|bar| settle(&mut fit, bar, needs));
        assert_eq!(
            steps,
            [
                Step::Whole,
                Step::Compact,
                Step::Tight,
                Step::Bare,
                Step::Tight,
                Step::Compact,
                Step::Whole,
                Step::Whole,
            ]
        );
        assert!(!fit.measured(px(380.), px(needs[0])));
    }

    /// Parts that grow at a held width step the bar on; parts that shrink
    /// let it step back at once, without a wider bar.
    #[test]
    fn changed_parts_are_measured_again() {
        let mut fit = TitleFit::new();
        assert_eq!(
            settle(&mut fit, 300., [380., 320., 280., 230.]),
            Step::Tight
        );
        // The PR goes: every step needs 120 px less.
        assert_eq!(
            settle(&mut fit, 300., [260., 200., 160., 110.]),
            Step::Whole
        );
        // It comes back.
        assert_eq!(
            settle(&mut fit, 300., [380., 320., 280., 230.]),
            Step::Tight
        );
    }

    /// A title renamed while the bar shows a stub of it, whose own need
    /// stays, is measured again at the looser steps.
    #[test]
    fn a_new_title_is_measured_again_behind_its_stub() {
        let mut fit = TitleFit::new();
        fit.follow([px(100.), px(60.)]);
        let settled = settle(&mut fit, 300., [380., 320., 280., 230.]);
        assert_eq!(settled, Step::Tight);
        fit.follow([px(70.), px(60.)]);
        let settled = settle(&mut fit, 300., [350., 290., 280., 230.]);
        assert_eq!(settled, Step::Compact);
    }

    /// A need that differs by rounding alone, here two device pixels at a
    /// scale of 125%, doesn't try the looser step.
    #[test]
    fn rounding_is_no_change() {
        let mut fit = TitleFit::new();
        let settled = settle(&mut fit, 330., [380., 320., 280., 230.]);
        assert_eq!(settled, Step::Compact);
        assert!(!fit.measured(px(330.), px(321.6)));
    }
}
