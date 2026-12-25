//! The rows of a long list of pull requests. Only those in view are laid
//! out: a lead can have hundreds, and all of them take longer than a frame.
//! A row is of one of two heights, as its title takes one line or two, which
//! the title's width tells without laying the row out.
//!
//! It isn't Kit's `v_virtual_list`, which scrolls by itself: these rows are
//! one part of a page that scrolls.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

use gpui_kit::{
    point, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId,
    FocusHandle, Font, GlobalElementId, InspectorElementId, LayoutId, Pixels, Rems, ScrollHandle,
    SharedString, Style, TextRun, Window,
};

use super::PrKey;

/// A row's title: its size, the height of each of its lines, and what the
/// row has beside it, which are its padding, its icon and the space after.
pub(super) const TITLE_SIZE: Rems = Rems(0.875);
pub(super) const TITLE_LINE: Rems = Rems(1.25);
const BESIDE_TITLE: Rems = Rems(1. + ICON.0 + AFTER_ICON.0);
pub(super) const ICON: Rems = Rems(0.875);
pub(super) const AFTER_ICON: Rems = Rems(0.625);

/// What tells where the keyboard is among the rows, kept between frames,
/// as a row out of view isn't drawn to keep it; and how wide each title is.
#[derive(Default)]
pub(super) struct RowKeys {
    handles: RefCell<HashMap<PrKey, FocusHandle>>,
    /// Those with a row in this frame.
    listed: RefCell<HashSet<PrKey>>,
    focused: Option<FocusHandle>,
    /// Whether the keyboard came to a row since the last frame, which then
    /// scrolls into view.
    has_moved: bool,
    titles: RefCell<Titles>,
}

/// How wide titles are on one line, in the font they were last drawn in.
#[derive(Default)]
struct Titles {
    font: Option<(Font, Pixels)>,
    widths: HashMap<SharedString, Pixels>,
}

impl Titles {
    /// How wide `title` is.
    fn width(&mut self, title: &SharedString, window: &Window) -> Pixels {
        let style = window.text_style();
        let font = (style.font(), TITLE_SIZE.to_pixels(window.rem_size()));
        if self.font.as_ref() != Some(&font) {
            self.widths.clear();
        }
        let (font, font_size) = &*self.font.insert(font);
        if let Some(&width) = self.widths.get(title) {
            return width;
        }
        // A title's own line ends would each be one.
        let line: SharedString = title.replace('\n', " ").into();
        let run = TextRun {
            len: line.len(),
            font: font.clone(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(line, *font_size, &[run], None);
        let width = line.width();
        self.widths.insert(title.clone(), width);
        width
    }
}

/// A row to draw.
pub(super) struct Row {
    pub(super) focus: FocusHandle,
    pub(super) title: SharedString,
    pub(super) element: AnyElement,
}

impl RowKeys {
    /// Starts a frame: notes which row has the keyboard.
    pub(super) fn follow(&mut self, window: &Window) {
        self.listed.get_mut().clear();
        let handles = self.handles.get_mut();
        let focused = handles.values().find(|handle| handle.is_focused(window));
        let focused = focused.cloned();
        self.has_moved = focused.is_some() && focused != self.focused;
        self.focused = focused;
    }

    /// The handle of `pr`'s row, which this frame has.
    pub(super) fn of(&self, pr: PrKey, cx: &App) -> FocusHandle {
        self.listed.borrow_mut().insert(pr.clone());
        let mut handles = self.handles.borrow_mut();
        let handle = handles.entry(pr).or_insert_with(|| cx.focus_handle());
        handle.clone()
    }

    /// The handle of `pr`'s row, if this frame has one.
    pub(super) fn listed(&self, pr: &PrKey) -> Option<FocusHandle> {
        let is_listed = self.listed.borrow().contains(pr);
        is_listed.then(|| self.handles.borrow().get(pr).cloned())?
    }

    /// `rows` on the page that `scroll` scrolls.
    pub(super) fn rows(&self, rows: Vec<Row>, scroll: &ScrollHandle, window: &Window) -> Rows {
        let mut titles = self.titles.borrow_mut();
        let widths = rows
            .iter()
            .map(|row| titles.width(&row.title, window))
            .collect();
        Rows {
            all: rows
                .into_iter()
                .map(|row| (row.focus, row.element))
                .collect(),
            heights: Heights {
                titles: widths,
                one: Pixels::ZERO,
            },
            scroll: scroll.clone(),
            reveals: self.has_moved,
        }
    }
}

/// How much less than its room a title on one line takes: GPUI rounds the
/// padding to whole pixels, so one that just fits may wrap.
const ROUNDING: Rems = Rems(0.125);

/// How tall the rows are.
#[derive(Clone, Default)]
struct Heights {
    /// How wide each one's title is.
    titles: Vec<Pixels>,
    /// The height of a row whose title is one line.
    one: Pixels,
}

impl Heights {
    /// Where each row starts and ends in a list `width` wide, from its top.
    fn spans(&self, width: Pixels, window: &Window) -> Vec<Range<Pixels>> {
        let rem = window.rem_size();
        let room = width - BESIDE_TITLE.to_pixels(rem);
        let two = self.one + TITLE_LINE.to_pixels(rem);
        let mut top = Pixels::ZERO;
        let span = |title: &Pixels| {
            let start = top;
            top += if *title + ROUNDING.to_pixels(rem) > room {
                two
            } else {
                self.one
            };
            start..top
        };
        self.titles.iter().map(span).collect()
    }
}

pub(super) struct Rows {
    all: Vec<(FocusHandle, AnyElement)>,
    heights: Heights,
    scroll: ScrollHandle,
    /// Whether the row with the keyboard scrolls into view.
    reveals: bool,
}

impl Rows {
    /// The rows to draw in `bounds`, each at its one of `spans`: those in
    /// view, and those Tab goes to next from any of them, from the row with
    /// the keyboard, and from what is above and below the list.
    fn drawn(
        &self,
        bounds: Bounds<Pixels>,
        spans: &[Range<Pixels>],
        window: &Window,
    ) -> BTreeSet<usize> {
        let Some(last) = spans.len().checked_sub(1) else {
            return BTreeSet::new();
        };
        let mut drawn = BTreeSet::from([0, last]);
        let view = window.content_mask().bounds;
        let (top, bottom) = (view.top() - bounds.top(), view.bottom() - bounds.top());
        let first = spans.partition_point(|span| span.end < top);
        let end = spans.partition_point(|span| span.start <= bottom);
        drawn.extend(first.saturating_sub(1)..=end);
        if let Some(focused) = self.focused(window) {
            drawn.extend(focused.saturating_sub(1)..=focused + 1);
        }
        drawn.split_off(&(last + 1));
        drawn
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.all
            .iter()
            .position(|(handle, _)| handle.is_focused(window))
    }
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = BTreeSet<usize>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Wide enough for its title to be one line.
        let space = size(AvailableSpace::MaxContent, AvailableSpace::MinContent);
        let first = self.all.first_mut();
        self.heights.one = first.map_or(Pixels::ZERO, |(_, row)| {
            row.layout_as_root(space, window, cx).height
        });
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.flex_shrink = 0.;
        let heights = self.heights.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent | AvailableSpace::MaxContent => Pixels::ZERO,
            });
            let spans = heights.spans(width, window);
            size(width, spans.last().map_or(Pixels::ZERO, |span| span.end))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let width = bounds.size.width;
        let spans = self.heights.spans(width, window);
        let drawn = self.drawn(bounds, &spans, window);
        for &ix in &drawn {
            let (_, row) = &mut self.all[ix];
            let height = spans[ix].end - spans[ix].start;
            let space = size(
                AvailableSpace::Definite(width),
                AvailableSpace::Definite(height),
            );
            row.layout_as_root(space, window, cx);
            row.prepaint_at(
                bounds.origin + point(Pixels::ZERO, spans[ix].start),
                window,
                cx,
            );
        }
        if let Some(focused) = self.focused(window).filter(|_| self.reveals) {
            let span = &spans[focused];
            let row = Bounds::new(
                point(bounds.left(), bounds.top() + span.start),
                size(width, span.end - span.start),
            );
            if crate::in_view::scroll_to(&self.scroll, row) {
                window.request_animation_frame();
            }
        }
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        drawn: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for &ix in &*drawn {
            self.all[ix].1.paint(window, cx);
        }
    }
}
