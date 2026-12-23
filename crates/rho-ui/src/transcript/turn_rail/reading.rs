//! Which turn is being read, told from where its rows are on screen.

use std::collections::BTreeMap;

use gpui_kit::{Bounds, Pixels};

use super::index;

/// What is on screen.
pub(super) struct Screen<'a> {
    /// The items on screen, and where.
    pub(super) drawn: &'a BTreeMap<usize, Bounds<Pixels>>,
    pub(super) view: Bounds<Pixels>,
    /// The conversation's first item, if that is loaded, and its last.
    pub(super) first: Option<usize>,
    pub(super) last: usize,
    pub(super) rem: Pixels,
}

/// Which turn is being read, and how far on to the next: `prompts` has the
/// loaded turns' indices, and their prompts' items.
///
/// A turn is read while its prompt is the last at or above a line three
/// tenths down the view. As the next prompt comes up from below to the line,
/// the reading moves on to it, so a long turn holds the hill still, and a
/// prompt passing by carries it. Near the start of the conversation the line
/// goes up to the view's top, and near its end down to the bottom, so that
/// the first turn and the last each get their time.
pub(super) fn reading(prompts: &[(usize, usize)], screen: &Screen<'_>) -> Option<f32> {
    let Screen {
        drawn, view, rem, ..
    } = *screen;
    let tall = view.size.height;
    let (&topmost, _) = drawn.first_key_value()?;
    let far = tall * 2.;
    // How far the view is from either end, if it is near.
    let above = (screen.first)
        .and_then(|first| drawn.get(&first))
        .map_or(far, |at| (view.top() - at.top()).max(Pixels::ZERO));
    let below = drawn
        .get(&screen.last)
        .map_or(far, |at| (at.bottom() - view.bottom()).max(Pixels::ZERO));
    let usual = tall * 0.3;
    let line = if above + below < tall {
        // Hardly taller than the view: from its top to its bottom.
        let all = (above + below).max(rem / 16.);
        tall * (above / all)
    } else {
        above.min(usual) + (tall - below).max(usual) - usual
    };
    let line = view.top() + line;
    let top = |item: usize| drawn.get(&item).map(Bounds::top);
    // The last prompt above the line: out of view, or drawn above it.
    let next = prompts
        .partition_point(|&(_, item)| item < topmost || top(item).is_some_and(|top| top <= line));
    let Some(now) = next.checked_sub(1) else {
        return prompts.first().map(|&(turn, _)| index(turn));
    };
    let (turn, item) = prompts[now];
    let Some((next, next_top)) = prompts
        .get(next)
        .and_then(|&(next, item)| Some((next, top(item)?)))
    else {
        return Some(index(turn));
    };
    let reach = (tall * 0.45).min(view.bottom() - line);
    let reach = top(item).map_or(reach, |top| reach.min(next_top - top));
    let on = 1. - ((next_top - line) / reach.max(rem / 16.)).clamp(0., 1.);
    Some(index(turn) + (index(next) - index(turn)) * on)
}
