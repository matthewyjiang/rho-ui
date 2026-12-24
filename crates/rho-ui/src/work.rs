//! A work row: a run of tool calls and thoughts, drawn as one summary line
//! ("Ran 3 commands and read 2 files") that opens into a line per step, each
//! of which opens into its details: what rho's card for a tool shows (its
//! command, notes, output or diff), or the whole thought. A row with one step
//! is just that step's line. While the turn runs, the folded summary line
//! shows the newest step instead. A step that acted on another session, as
//! a lead's `sessions` calls do, links to it, with what it is doing now.

use std::{borrow::Cow, cell::Cell, collections::HashMap, ops::Range, rc::Rc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{TestSupportExt as _, TextSelection};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    collapsible::Collapsible,
    diff::{Diff, DiffFile, DiffFileStatus, DiffState},
    h_flex,
    link::Link,
    scroll::ScrollableElement as _,
    separator::Separator,
    shimmer::ShimmerText,
    spinner::Spinner,
    text::{RenderedText, TextView, TextViewState, TextViewStyle},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, ClickEvent, Entity, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Subscription, Window,
};
use rho_ui_core::{
    presentation, CutShort, Delay, Entry, Lead, OutputKind, RetryReason, SearchLine, SessionId,
    ToolBody, ToolCall, ToolFact, ToolKind, ToolStatus, TurnInstant,
};

use crate::design::space;
use crate::{
    attachments::Preview,
    lightbox,
    live_diff::LiveDiff,
    path_links::{self, PathLinks},
    rail::{self, OpenHandler},
    session_list::Status,
    sidebar,
    transcript::{
        find::{Field, Find, Marks},
        message_style, small_text,
        streaming::Release,
        Action, Ix, Keys, Linked, Phase, IMAGE_HEIGHT,
    },
    words::counted,
};

pub(crate) mod deferred;

/// Output past this many lines shows only its tail: a card's text and code
/// bodies (a file a `read_file` shows is code), a call's text content when
/// it has no card, and patches shown as text. Markdown and search bodies
/// show whole. At `text_xs` that is about seven screens of text, more than
/// anyone reads inline, and it keeps a huge `cat` from stalling layout. The
/// line that says how many it hides copies the whole text ([`tailed`]).
const MAX_OUTPUT_LINES: usize = 400;

/// Details taller than this scroll inside the row, as in T3 Code.
const MAX_DETAILS_REMS: f32 = 24.;

/// The icon column every line starts with, so labels line up.
const ICON_REMS: f32 = 1.5;

/// The gap between a line's icon column and its label: `space::PART`.
const LABEL_GAP_REMS: f32 = space::PART.0;

/// A search hit's line-number column: five digits of `text_xs` monospace
/// (0.75rem, a digit about 0.6em wide, so 2.25rem) and `pr_2`'s 0.5rem.
const SEARCH_GUTTER_REMS: f32 = 2.75;

/// Whether something that opens is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Disclosure {
    Open,
    #[default]
    Folded,
}

impl Disclosure {
    pub(crate) fn toggle(&mut self) {
        *self = match self {
            Disclosure::Open => Disclosure::Folded,
            Disclosure::Folded => Disclosure::Open,
        };
    }

    pub(crate) fn is_open(self) -> bool {
        self == Disclosure::Open
    }
}

/// What a click opens or folds in a work row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fold {
    /// The row's list of steps.
    Steps,
    /// One step's details, by entry index.
    Details(usize),
}

/// Opens or folds part of a row.
pub(crate) type FoldHandler = Rc<dyn Fn(Fold, &mut Window, &mut App)>;

/// A text of a tool call that may be cut to its tail ([`tail`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cut {
    /// The command as written.
    Command,
    /// The card's text or code body.
    Body,
    /// Text `n` of a call without a card ([`presentation::shown_texts`]).
    Text(usize),
    /// Patch `n` of the call ([`presentation::shown_patches`]), shown as
    /// text.
    Patch(usize),
}

impl Cut {
    /// The whole text in `tool`, if it has it.
    pub(crate) fn whole(self, tool: &ToolCall) -> Option<&str> {
        match self {
            Self::Command => presentation::full_title(tool),
            Self::Body => match tool.card()?.body() {
                ToolBody::Text(text) | ToolBody::Code { text, .. } => Some(text),
                ToolBody::None
                | ToolBody::Markdown(_)
                | ToolBody::Search(_)
                | ToolBody::Diff(_) => None,
            },
            Self::Text(n) => presentation::shown_texts(tool).nth(n),
            Self::Patch(n) => presentation::shown_patches(tool)
                .nth(n)
                .map(|(_, patch)| patch),
        }
    }
}

/// Reads a cut text of entry `usize` whole, as Copy all is pressed: drawing
/// it copies nothing.
pub(crate) type WholeText = Rc<dyn Fn(usize, Cut, &App) -> SharedString>;

/// A cut text's whole, for its Copy all.
#[derive(Clone, Copy)]
struct CopyAll<'a> {
    /// The call's entry.
    ix: Ix,
    cut: Cut,
    whole: &'a WholeText,
}

impl CopyAll<'_> {
    fn button(self) -> impl IntoElement {
        let Self { ix, cut, whole } = self;
        let whole = Rc::clone(whole);
        Clipboard::new(SharedString::from(format!("copy-all-{ix}-{cut:?}")))
            .label("Copy all")
            .value_fn(move |_, cx| whole(ix.now, cut, cx))
    }
}

/// Kit's diff viewer for one tool call's patches, made when its details
/// first open.
pub(crate) struct DiffView {
    /// The tool call's entry index.
    pub(crate) entry: usize,
    state: Entity<DiffState>,
    /// Which of the tool's patches it shows, by index
    /// ([`presentation::shown_patches`]). The rest show as plain text.
    shown: Vec<usize>,
    /// Rows the patches take, counting a file header as two and a half:
    /// Kit's viewer scrolls its own rows, so it needs a height.
    rows: f32,
    /// Whether it heads each file with its name: for several files, a
    /// moved one, whose header says from where, or one the step's line
    /// doesn't name.
    headers: bool,
}

impl DiffView {
    /// The viewer for `tool`, if any of its patches parse.
    pub(crate) fn new(entry: usize, tool: &ToolCall, cx: &mut App) -> Option<Self> {
        let Patches {
            files,
            shown,
            rows,
            headers,
        } = parse_patches(tool);
        if files.is_empty() {
            return None;
        }
        let state = cx.new(|cx| DiffState::new(files, cx));
        Some(Self {
            entry,
            state,
            shown,
            rows,
            headers,
        })
    }

    /// Shows `tool`'s patches after the call changed.
    pub(crate) fn update(&mut self, tool: &ToolCall, cx: &mut App) {
        let Patches {
            files,
            shown,
            rows,
            headers,
        } = parse_patches(tool);
        self.shown = shown;
        self.rows = rows;
        self.headers = headers;
        self.state
            .update(cx, |state, cx| state.set_files(files, cx));
    }

    fn render(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let rem = theme.font_size;
        // As Kit's diff sizes its rows (gpui-component diff/mod.rs).
        let row = rem * (f32::from(theme.mono_font_size) / 16.) * 1.6;
        let state = self.state.read(cx);
        let height = if self.headers
            && state
                .files()
                .iter()
                .all(|file| state.is_file_collapsed(file.path()))
        {
            let headers = u16::try_from(state.files().len()).unwrap_or(u16::MAX);
            // Kit's file bars take about two rem each, plus the dividers and frame.
            rem * 2.125 * f32::from(headers)
        } else {
            row * self.rows
        };
        let diff = Diff::new(&self.state)
            .header_visible(self.headers)
            .w_full()
            .h(height.min(rem * MAX_DETAILS_REMS))
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border);
        LiveDiff::new(&self.state, diff).into_any_element()
    }
}

/// A tool call's patches, as Kit parsed them.
struct Patches {
    files: Vec<DiffFile>,
    /// The patches they came from, by index.
    shown: Vec<usize>,
    rows: f32,
    headers: bool,
}

/// The rows a one-file `patch` takes below its header: its hunks' lines, a
/// removed `-- x` too, which reads `--- x` there as a header does.
fn patch_rows(patch: &str) -> usize {
    patch
        .lines()
        .skip_while(|line| !line.starts_with("@@"))
        .filter(|line| !line.starts_with('\\'))
        .count()
}

/// The files in `tool`'s patches, and the rows they take. A patch Kit can't
/// parse is left out, and shows as plain text instead.
fn parse_patches(tool: &ToolCall) -> Patches {
    let mut files = Vec::new();
    let mut shown = Vec::new();
    let mut rows = 0usize;
    for (ix, (_, patch)) in presentation::shown_patches(tool).enumerate() {
        let Ok(parsed) = DiffFile::parse(patch) else {
            continue;
        };
        files.extend(parsed);
        shown.push(ix);
        rows += patch_rows(patch);
    }
    let count = |n: usize| f32::from(u16::try_from(n).unwrap_or(u16::MAX));
    let from_card = match tool.card().map(rho_ui_core::ToolCard::body) {
        Some(ToolBody::Diff(files)) => files.as_slice(),
        _ => &[],
    };
    let headers = files.len() > 1
        || files
            .iter()
            .any(|file| file.status() == DiffFileStatus::Renamed)
        || from_card
            .iter()
            .any(|file| !tool.label().contains(&*file.path.to_string_lossy()));
    // With no header, one row more for the borders and the taller `@@` rows.
    let chrome = if headers {
        2.5 * count(files.len())
    } else {
        1.
    };
    let rows = count(rows) + chrome;
    Patches {
        files,
        shown,
        rows,
        headers,
    }
}

/// What a step's details draw as Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BodyKind {
    Thought,
    /// A tool's Markdown body, such as an agent's message.
    Markdown,
    /// A tool's code body, highlighted in a fenced block.
    Code {
        /// Where in the view's source the code [`searched`] gives lies:
        /// its fence comes before it.
        shown: Range<usize>,
        /// How many earlier lines [`tail`] hid.
        hidden: usize,
    },
}

impl BodyKind {
    /// Whether find searches the body as its view renders it, rather than
    /// in the code [`searched`] gives.
    fn searched_rendered(&self) -> bool {
        match self {
            Self::Thought | Self::Markdown => true,
            Self::Code { .. } => false,
        }
    }
}

/// The text a step's details draw as Markdown, as the step holds it.
#[derive(Clone, Copy)]
enum Details<'a> {
    Thought(&'a str),
    Markdown(&'a str),
    Code { language: &'a str, text: &'a str },
}

/// What `step`'s details draw as Markdown, if they draw any: a thought, or
/// a tool card's Markdown or code body. [`BodyView`] and find tell which
/// by it.
fn details(step: Step<'_>) -> Option<Details<'_>> {
    match step {
        Step::Thought(thought) => Some(Details::Thought(thought)),
        Step::Tool(tool) => match tool.card().map(rho_ui_core::ToolCard::body)? {
            ToolBody::Markdown(text) => Some(Details::Markdown(text)),
            ToolBody::Code { language, text } => Some(Details::Code { language, text }),
            ToolBody::None | ToolBody::Text(_) | ToolBody::Search(_) | ToolBody::Diff(_) => None,
        },
    }
}

/// A step's details as Markdown, as its text view is given it.
struct MarkdownBody<'a> {
    kind: BodyKind,
    source: Cow<'a, str>,
}

/// The Markdown `step`'s details draw, if they draw any.
fn markdown_body(step: Step<'_>) -> Option<MarkdownBody<'_>> {
    let whole = |kind, text| MarkdownBody {
        kind,
        source: Cow::Borrowed(text),
    };
    Some(match details(step)? {
        Details::Thought(text) => whole(BodyKind::Thought, text),
        Details::Markdown(text) => whole(BodyKind::Markdown, text),
        Details::Code { language, text } => markdown_body_of_code(language, text),
    })
}

/// The text view of a step's Markdown details, made when they first open,
/// which find marks its matches in (Kit's highlights live on a view's
/// state).
pub(crate) struct BodyView {
    /// The step's entry index.
    pub(crate) entry: usize,
    /// The step's row, which moves as older history loads before it.
    row: Rc<Cell<usize>>,
    kind: BodyKind,
    state: Entity<TextViewState>,
    source: String,
    _relayout: Subscription,
}

impl BodyView {
    /// The view for step `entry`, on `row`, if its details draw Markdown.
    /// `relayout` runs with the step's row when the view lays out anew, as
    /// once a long text's parse arrives.
    pub(crate) fn new(
        (entry, row): (usize, usize),
        step: Step<'_>,
        relayout: impl Fn(usize, &mut App) + 'static,
        cx: &mut App,
    ) -> Option<Self> {
        let MarkdownBody { kind, source } = markdown_body(step)?;
        let state = cx.new(|cx| TextViewState::markdown(&source, cx));
        let row = Rc::new(Cell::new(row));
        let moved = Rc::clone(&row);
        let relayout = cx.observe(&state, move |_, cx| relayout(moved.get(), cx));
        Some(Self {
            entry,
            row,
            kind,
            state,
            source: source.into_owned(),
            _relayout: relayout,
        })
    }

    /// The step moved to entry `entry`, on `row`, as older history loaded
    /// before it.
    pub(crate) fn moved(&mut self, entry: usize, row: Option<usize>) {
        self.entry = entry;
        if let Some(row) = row {
            self.row.set(row);
        }
    }

    /// Shows `step`'s details as they are now.
    pub(crate) fn update(&mut self, step: Step<'_>, cx: &mut App) {
        let Some(body) = markdown_body(step) else {
            return;
        };
        if body.source != self.source {
            self.state
                .update(cx, |state, cx| state.set_text(&body.source, cx));
            self.source = body.source.into_owned();
        }
        self.kind = body.kind;
    }

    pub(crate) fn state(&self) -> &Entity<TextViewState> {
        &self.state
    }

    pub(crate) fn row(&self) -> usize {
        self.row.get()
    }

    /// The view's text as it parsed it, if it has parsed what it was last
    /// given: until then find's matches in it may index older text, and a
    /// code body's can't map onto it ([`Self::marked_range`]).
    pub(crate) fn rendered(&self, cx: &App) -> Option<RenderedText> {
        let rendered = self.state.read(cx).rendered_text();
        (rendered.source() == self.source).then_some(rendered)
    }

    /// The text find searches for a thought or a tool's Markdown body: what
    /// the view renders, as of its last parse. `None` for a code body,
    /// searched in its code ([`searched`]).
    pub(crate) fn searched_text(&self, cx: &App) -> Option<RenderedText> {
        self.kind
            .searched_rendered()
            .then(|| self.state.read(cx).rendered_text())
    }

    /// Where find's match `range` in `field` lies in `rendered`, the view's
    /// parsed text, if it draws any of it: a [`Field::Body`] match as it
    /// is, a [`Field::Code`] match mapped from the code [`searched`] gives.
    pub(crate) fn marked_range(
        &self,
        rendered: &RenderedText,
        field: Field,
        range: &Range<usize>,
    ) -> Option<Range<usize>> {
        match (field, &self.kind) {
            (Field::Body, kind) if kind.searched_rendered() => Some(range.clone()),
            (Field::Code, BodyKind::Code { shown, .. }) => {
                let start = shown.start;
                rendered.range_for_source(start + range.start..start + range.end)
            }
            _ => None,
        }
    }

    fn render(&self, ix: Ix, links: &Entity<PathLinks>, whole: &WholeText, cx: &App) -> AnyElement {
        let view = crate::decoded::text_view(&self.state)
            .on_link_click(crate::link_menu::on_url_click(links))
            .selectable(true);
        match self.kind {
            BodyKind::Thought | BodyKind::Markdown => view
                .style(message_style(small_text(cx), cx))
                .into_any_element(),
            BodyKind::Code { hidden, .. } => {
                let copy = CopyAll {
                    ix,
                    cut: Cut::Body,
                    whole,
                };
                tailed(hidden, copy, code_view(view)).into_any_element()
            }
        }
    }
}

/// What the transcript needs of the session's browser for its browser
/// calls: whether they wait, and the tabs Show can show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Browsing {
    pub(crate) calls: BrowserCalls,
    /// The tabs of the running browser; `None` where Show has no panel to
    /// show them in: a side chat's browser is its own, and the panel shows
    /// the session's.
    pub(crate) tabs: Option<Vec<String>>,
}

/// What the session's running browser calls do: rho holds them while a
/// person drives the session's browser.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BrowserCalls {
    #[default]
    Run,
    /// A person drives: they wait until the browser is handed back.
    Wait,
}

/// A work step with only the reasoning released for display.
#[derive(Clone, Copy)]
pub(crate) enum Step<'a> {
    Thought(&'a str),
    Tool(&'a ToolCall),
}

impl<'a> Step<'a> {
    pub(crate) fn shown(entry: &'a Entry, ix: usize, release: Option<&Release>) -> Option<Self> {
        Some(match entry.as_step()? {
            rho_ui_core::Step::Thought(message) => {
                Self::Thought(Release::shown(release, ix, message.text()))
            }
            rho_ui_core::Step::Tool(tool) => Self::Tool(tool),
        })
    }

    fn label(self) -> String {
        match self {
            Self::Thought(text) => {
                let line = rho_ui_core::thought_line(text);
                if line.is_empty() {
                    "Thinking".into()
                } else {
                    line
                }
            }
            Self::Tool(tool) => presentation::step_label(rho_ui_core::Step::Tool(tool)),
        }
    }
}

/// Everything a work row needs to draw.
pub(crate) struct WorkRow<'a> {
    pub(crate) release: Option<&'a Release>,
    pub(crate) entries: &'a [Entry],
    pub(crate) start: Ix,
    /// The entry that names it: the first, but in a run older history
    /// joined.
    pub(crate) name: Ix,
    /// Whether the steps are listed.
    pub(crate) steps: Disclosure,
    /// Whether each step shows its details, one per entry.
    pub(crate) details: &'a [Disclosure],
    /// The images each tool made, ready to draw, one list per entry.
    pub(crate) images: &'a [Vec<Preview>],
    pub(crate) diffs: &'a [DiffView],
    pub(crate) bodies: &'a [BodyView],
    /// What the find bar found, to mark in the steps.
    pub(crate) find: &'a Find,
    /// Which paths the steps' lines name are files, to link them.
    pub(crate) links: &'a Entity<PathLinks>,
    /// The sessions the steps acted on, as the sidebar says them.
    pub(crate) sessions: &'a HashMap<SessionId, Linked>,
    /// Opens a session a step links to.
    pub(crate) open: &'a OpenHandler,
    pub(crate) phase: Phase,
    pub(crate) browsing: &'a Browsing,
    pub(crate) fetches: deferred::Fetches<'a>,
    pub(crate) whole: &'a WholeText,
    /// What marks its lines for the keyboard.
    pub(crate) lines: Lines<'a>,
    pub(crate) on_fold: FoldHandler,
}

/// Marks the lines of work row `row` that open or fold for the keyboard.
#[derive(Clone, Copy)]
pub(crate) struct Lines<'a> {
    keys: &'a Keys,
    row: usize,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(keys: &'a Keys, row: usize) -> Self {
        Self { keys, row }
    }

    fn mark<E>(self, line: E, fold: Fold, cx: &App) -> E
    where
        E: StatefulInteractiveElement + ParentElement + Styled,
    {
        let row = self.row;
        self.keys.mark(line, Action::Fold { row, fold }, cx)
    }
}

pub(crate) fn render(row: WorkRow<'_>, cx: &App) -> AnyElement {
    let WorkRow {
        release,
        entries,
        start,
        name,
        steps: listed,
        details,
        images,
        diffs,
        bodies,
        find,
        links,
        sessions,
        open,
        phase,
        browsing,
        fetches,
        whole,
        lines,
        on_fold,
    } = row;
    let live = phase == Phase::Live;
    let steps = || {
        entries
            .iter()
            .zip(details)
            .enumerate()
            .filter_map(|(n, (entry, &details))| {
                let ix = start.plus(n);
                let state = StepState {
                    ix,
                    details,
                    newest: live && n + 1 == entries.len(),
                    images: images.get(n).map_or(&[], Vec::as_slice),
                    diff: diffs.iter().find(|diff| diff.entry == ix.now),
                    body: bodies.iter().find(|body| body.entry == ix.now),
                    find,
                    links,
                    sessions,
                    open,
                    browsing,
                    fetches,
                    whole,
                    lines,
                };
                Some(step(
                    Step::shown(entry, ix.now, release)?,
                    state,
                    &on_fold,
                    cx,
                ))
            })
    };
    let id = SharedString::from(format!("work-{name}"));
    if entries.len() == 1 {
        // Under the same ID as with the steps that may join it.
        return v_flex()
            .id(id)
            .w_full()
            .children(steps())
            .into_any_element();
    }

    let summary = rho_ui_core::summary(entries);
    let says = SharedString::from(summary.text.clone());
    let last = |entry| Step::shown(entry, start.now + entries.len() - 1, release);
    let (icon, label) = match entries.last().and_then(last) {
        // Folded, the line shows what runs now; listed, that step is right
        // below, so the line sums up the row instead.
        Some(newest) if live && !listed.is_open() => (
            Spinner::new().xsmall().into_any_element(),
            waiting_label(newest, browsing.calls, cx)
                .unwrap_or_else(|| ShimmerText::new(newest.label()).into_any_element()),
        ),
        _ if live => (
            Spinner::new().xsmall().into_any_element(),
            summary.text.into_any_element(),
        ),
        _ => (
            summary_icon(entries, summary.lead, cx),
            summary.text.into_any_element(),
        ),
    };
    let toggle = Rc::clone(&on_fold);
    let summary = line(Some(icon), label, None, Some(listed), cx)
        .id("work-summary")
        .test_support()
        .aria_label(says)
        .aria_expanded(listed.is_open())
        .font_medium()
        .text_color(cx.theme().foreground)
        .on_click(move |_, window, cx| toggle(Fold::Steps, window, cx));
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .child(lines.mark(summary, Fold::Steps, cx))
        .child(
            Collapsible::new()
                .open(listed.is_open())
                .when(listed.is_open(), |this| this.content(list(steps(), cx))),
        )
        .into_any_element()
}

/// A row's `steps` under its summary line, on a guide that hangs under the
/// summary's icon and keeps each step's icon in its original column.
fn list(steps: impl Iterator<Item = AnyElement>, cx: &App) -> impl IntoElement {
    v_flex()
        .gap(space::SIBLING)
        .child(
            v_flex()
                .ml(rems(ICON_REMS / 2.))
                .border_l_1()
                .border_color(cx.theme().border)
                .pl(rems(ICON_REMS / 2.))
                .children(steps),
        )
        .child(Separator::horizontal())
}

/// The icon of a settled row's summary line: how its steps ended, if not
/// well, or else what they mostly did, `lead`.
fn summary_icon(entries: &[Entry], lead: Option<Lead>, cx: &App) -> AnyElement {
    let ended = rho_ui_core::worst_ending(entries).and_then(|ended| ended_icon(ended, cx));
    match ended {
        Some(icon) => icon.into_any_element(),
        None => lead_icon(lead.unwrap_or(Lead::Tool(ToolKind::Think)), cx),
    }
}

/// Where a step is: its entry index, whether its details are open, whether
/// it is the newest step of a running turn, the images it made, its diff
/// viewer and Markdown view if any, what find marks in it, and what it
/// links to.
#[derive(Clone, Copy)]
struct StepState<'a> {
    ix: Ix,
    details: Disclosure,
    newest: bool,
    images: &'a [Preview],
    diff: Option<&'a DiffView>,
    body: Option<&'a BodyView>,
    find: &'a Find,
    links: &'a Entity<PathLinks>,
    sessions: &'a HashMap<SessionId, Linked>,
    open: &'a OpenHandler,
    browsing: &'a Browsing,
    fetches: deferred::Fetches<'a>,
    whole: &'a WholeText,
    lines: Lines<'a>,
}

impl StepState<'_> {
    /// Copies `cut` of the step's call whole.
    fn copy_all(&self, cut: Cut) -> CopyAll<'_> {
        CopyAll {
            ix: self.ix,
            cut,
            whole: self.whole,
        }
    }

    /// How tall a part of the details holding `fields` may grow: all of it
    /// while it holds find's current match, so the transcript can scroll
    /// to it.
    fn height(&self, fields: impl Fn(Field) -> bool) -> Height {
        if self.find.current_in(self.ix.now).is_some_and(fields) {
            Height::Whole
        } else {
            Height::Capped
        }
    }
}

/// Whether `step`, which made `images`, has details its line opens.
pub(crate) fn opens(step: Step<'_>, images: &[Preview]) -> bool {
    match step {
        Step::Thought(thought) => !thought.trim().is_empty(),
        Step::Tool(tool) => presentation::has_details(tool) || !images.is_empty(),
    }
}

/// One step: its line, and its details when open.
fn step(step: Step<'_>, state: StepState<'_>, on_fold: &FoldHandler, cx: &App) -> AnyElement {
    let StepState {
        ix,
        details,
        newest,
        images,
        ..
    } = state;
    let has_details = opens(step, images);
    let icon = match step {
        Step::Thought(_) => lead_icon(Lead::Tool(ToolKind::Think), cx),
        Step::Tool(tool) => status_icon(tool, cx),
    };
    let facts = match step {
        Step::Tool(tool) => line_facts(tool, cx),
        Step::Thought(_) => None,
    };
    let facts = match show_button(step, state) {
        Some(show) => Some(
            h_flex()
                .gap(space::PART)
                .children(facts)
                .child(show)
                .into_any_element(),
        ),
        None => facts,
    };
    // An open thought's text is right below, so its line just says so.
    let label: SharedString = match step {
        Step::Thought(_) if details.is_open() => "Thought".into(),
        _ => step.label().into(),
    };
    let marks = state.find.marks(ix, Field::Line, cx);
    let name = label.clone();
    let label = if let Some(waiting) = waiting_label(step, state.browsing.calls, cx) {
        waiting
    } else if newest && is_running(step) {
        ShimmerText::new(label).into_any_element()
    } else if let Some(linked) = session_label(step, &label, &marks, state, cx) {
        linked
    } else if let Some(linked) = linked_label(step, &label, &marks, state.links, cx) {
        linked
    } else {
        marks.text(label, cx)
    };
    let toggle = Rc::clone(on_fold);
    let line = line(Some(icon), label, facts, has_details.then_some(details), cx)
        .id("step-line")
        .test_support()
        .aria_label(name)
        .map(|line| match step {
            Step::Thought(_) => line.italic(),
            Step::Tool(tool) if Lead::of(tool) == Lead::Tool(ToolKind::Execute) => line
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone()),
            Step::Tool(_) => line,
        });
    let line = if has_details {
        let line = line
            .aria_expanded(details.is_open())
            .on_click(unless_selecting(move |window, cx| {
                toggle(Fold::Details(ix.now), window, cx);
            }));
        state.lines.mark(line, Fold::Details(ix.now), cx)
    } else {
        line
    };
    v_flex()
        .id(SharedString::from(format!("step-{ix}")))
        .test_support()
        .w_full()
        .child(line)
        .when(has_details, |this| {
            this.child(
                Collapsible::new()
                    .open(details.is_open())
                    // From the middle of the icon column, so the rule hangs
                    // under the icon.
                    .pl(rems(ICON_REMS / 2.))
                    .when(details.is_open(), |this| {
                        this.content(
                            div()
                                .id(SharedString::from(format!("details-{ix}")))
                                .test_support()
                                // Straight under the line, whose own box
                                // already spaces it as from the next line;
                                // a gap only below, before the next step.
                                .mb_1()
                                .border_l_1()
                                .border_color(cx.theme().border)
                                // The rest of the icon column and the line's
                                // gap, so the text starts under the label.
                                .pl(rems(ICON_REMS / 2. + LABEL_GAP_REMS))
                                .text_color(cx.theme().muted_foreground)
                                // Built only when open: a folded step
                                // copies none of its text.
                                .child(details_body(step, state, cx)),
                        )
                    }),
            )
        })
        .into_any_element()
}

/// How far, in pixels, a press may move and still be a click on a row of
/// selectable text: GPUI's own threshold for a drag (`DRAG_THRESHOLD` in
/// its `div.rs`, which it doesn't export).
const CLICK_SLOP: f64 = 2.;

/// A click handler for a row of selectable text: it runs `f`, unless the
/// press dragged across the row's text and selected some, which it keeps
/// instead. A press that moved no further than [`CLICK_SLOP`] is a click,
/// though Kit, which has no threshold, may have selected a letter it
/// crossed.
pub(crate) fn unless_selecting(
    f: impl Fn(&mut Window, &mut App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        let dragged = match event {
            ClickEvent::Mouse(click) => {
                (click.up.position - click.down.position).magnitude() > CLICK_SLOP
            }
            ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => false,
        };
        if !dragged || TextSelection::selected_text(window, cx).is_empty() {
            f(window, cx);
        }
    }
}

/// What an open step shows: a thought's text, or a tool's command, notes,
/// output, images and diff. A Markdown or code body draws in the text view
/// the transcript makes as the details open ([`BodyView`]).
fn details_body(step: Step<'_>, state: StepState<'_>, cx: &App) -> AnyElement {
    let StepState {
        ix,
        images,
        diff,
        body,
        find,
        ..
    } = state;
    let output_height =
        state.height(|field| matches!(field, Field::Output(_) | Field::Body | Field::Code));
    match step {
        Step::Thought(_) => {
            let text = body.map_or_else(
                || div().into_any_element(),
                |body| body.render(ix, state.links, state.whole, cx),
            );
            part("output", ix, output_height, text, cx).into_any_element()
        }
        Step::Tool(tool) => v_flex()
            .gap(space::PART)
            // The command as written, then what it printed, dimmer.
            .when_some(presentation::full_title(tool), |this, title| {
                let command = div().text_color(cx.theme().foreground).child(monospace(
                    title,
                    find.marks(ix, Field::Command, cx),
                    state.copy_all(Cut::Command),
                    cx,
                ));
                let height = state.height(|field| field == Field::Command);
                this.child(part("command", ix, height, command.into_any_element(), cx))
            })
            .children(notes(tool, ix, find, cx))
            .when_some(output(tool, state, cx), |this, output| {
                this.child(part("output", ix, output_height, output, cx))
            })
            .when(!images.is_empty(), |this| {
                this.child(tool_images(tool, ix, images))
            })
            .when_some(diff, |this, diff| this.child(diff.render(cx)))
            .children(deferred::placeholders(tool, ix, state.fetches, cx))
            .into_any_element(),
    }
}

/// How tall a part of a step's details may grow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Height {
    /// Up to [`MAX_DETAILS_REMS`], scrolling past it.
    Capped,
    /// All of it, as while it holds find's current match: the transcript
    /// scrolls to the match, which can't reach into the part's own scroll.
    /// Its text is main text then, which the match's color can be read
    /// under ([`crate::themes::MatchColors`]).
    Whole,
}

/// A part of step `ix`'s details, scrolling past `MAX_DETAILS_REMS` unless
/// `height` lets it grow. Kit's scroll area, not a raw `overflow_y_scroll`:
/// the transcript takes every wheel event no scroll area inside it claims,
/// and only Kit's areas claim them.
fn part(name: &str, ix: Ix, height: Height, content: AnyElement, cx: &App) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("{name}-{ix}")))
        .test_support()
        .text_sm()
        .when(height == Height::Whole, |this| {
            this.text_color(cx.theme().foreground)
        })
        .child(
            div()
                .child(
                    div()
                        .id(SharedString::from(format!("{name}-text-{ix}")))
                        .test_support()
                        .child(content),
                )
                .overflow_y_scrollbar()
                // One call site makes every part, so each needs its own id or
                // they would share one scroll position.
                .id(SharedString::from(format!("{name}-scroll-{ix}")))
                .when(height == Height::Capped, |this| {
                    this.max_h(rems(MAX_DETAILS_REMS))
                }),
        )
}

/// What a turn's header, under its prompt, says.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Header {
    /// "Working for 38s": the turn runs, and has for this long, after
    /// what holds it up, if anything does: "· compacting the context",
    /// "· rate limited, retrying in 12s".
    Working {
        running: Duration,
        delay: Option<Delay>,
    },
    /// "Worked for 1m 20s". `took` is how long the turn worked, by the
    /// daemon's times ([`rho_ui_core::Timeline::worked`]), which a replay
    /// gives to the second, so it reads in whole seconds, live or replayed.
    /// A daemon that times no events gives none in a replay: the line
    /// then reads "Worked", as it still folds the turn's working. A turn
    /// that was `cut` short reads "Stopped after 4s" or "Failed after 4s".
    /// `fold` is whether its working shows, if it has any to fold.
    Worked {
        took: Option<Duration>,
        cut: Option<CutShort>,
        fold: Option<Disclosure>,
    },
}

/// What holds a turn up, in words: "waiting for a slot", "compacting the
/// context", "rate limited, retrying in 12s", "retrying" once the wait is
/// over.
fn delay_text(delay: Delay) -> String {
    let (reason, until) = match delay {
        Delay::Queued => return "waiting for a slot".to_owned(),
        Delay::Compacting => return "compacting the context".to_owned(),
        Delay::Retrying { reason, until } => (reason, until),
    };
    let why = match reason {
        RetryReason::RateLimit => Some("rate limited"),
        RetryReason::ProviderError => Some("provider error"),
        RetryReason::InvalidResponse => Some("bad response"),
        RetryReason::ContextOverflow => Some("context full"),
        RetryReason::RequestFailed => Some("request failed"),
        RetryReason::Other => None,
    };
    // Rounded up, so the count reaches 1s, not 0s, before the retry.
    let left = until
        .map(TurnInstant::remaining)
        .filter(|left| !left.is_zero())
        .map(|left| Duration::from_secs(left.as_secs() + u64::from(left.subsec_nanos() > 0)));
    let retrying = match left {
        Some(left) => format!("retrying in {}", presentation::running(left)),
        None => "retrying".to_owned(),
    };
    match why {
        Some(why) => format!("{why}, {retrying}"),
        None => retrying,
    }
}

/// A turn's header: a line with a rule to its right, so it reads as a
/// divider. Once the turn finishes it opens and folds the turn's working.
/// It is keyed by `turn`, the same element while the turn runs and after,
/// and GPUI keeps hover and click state per element id, so turns sharing
/// one id would hover and open as one. `keys` marks it for the keyboard.
pub(crate) fn turn_header(
    turn: Ix,
    header: Header,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    keys: &Keys,
    cx: &App,
) -> AnyElement {
    let (label, color, fold) = match header {
        Header::Working { running, delay } => {
            let running = format!("Working for {}", presentation::running(running));
            let label = match delay {
                Some(delay) => format!("{running} · {}", delay_text(delay)),
                None => running,
            };
            (label, None, None)
        }
        Header::Worked { took, cut, fold } => {
            let (ended, linked, color) = match cut {
                None => ("Worked", "for", None),
                Some(CutShort::Stopped) => ("Stopped", "after", None),
                Some(CutShort::Failed) => ("Failed", "after", Some(cx.theme().danger)),
            };
            let label = match took {
                Some(took) => format!("{ended} {linked} {}", presentation::running(took)),
                None => ended.to_owned(),
            };
            (label, color, fold)
        }
    };
    let text = div()
        .when_some(color, Styled::text_color)
        .child(label.clone());
    let line = line(None, text.into_any_element(), None, fold, cx)
        .id(SharedString::from(format!("worked-{turn}")))
        .test_support()
        .aria_label(label)
        .child(Separator::horizontal().flex_1());
    let Some(fold) = fold else {
        return line.into_any_element();
    };
    let line = line
        .aria_expanded(fold.is_open())
        .w_auto()
        .mx(-space::SIBLING)
        .px(space::SIBLING)
        .on_click(move |_, window, cx| on_click(window, cx));
    keys.mark(line, Action::Worked { turn: turn.now }, cx)
        .into_any_element()
}

/// An icon column, a label, `facts` that never truncate and, when the line
/// opens something, a chevron saying which way. Kit's `Button` centres and
/// pads its content; these lines need a fixed icon column so labels stack,
/// so they're laid out here.
fn line(
    icon: Option<AnyElement>,
    label: AnyElement,
    facts: Option<AnyElement>,
    chevron: Option<Disclosure>,
    cx: &App,
) -> gpui_kit::Div {
    let theme = cx.theme();
    let hover = theme.foreground;
    let highlight = theme.list_hover;
    h_flex()
        .w_full()
        .min_h(rems(ICON_REMS))
        .gap(space::PART)
        .text_sm()
        .text_color(theme.muted_foreground)
        .when(chevron.is_some(), |this| {
            this.cursor_pointer()
                .rounded(theme.radius)
                .hover(move |style| style.text_color(hover).bg(highlight))
        })
        .when_some(icon, |this, icon| {
            this.child(
                div()
                    .flex_shrink_0()
                    .w(rems(ICON_REMS))
                    .flex()
                    .justify_center()
                    .child(icon),
            )
        })
        .child(div().min_w_0().truncate().child(label))
        .children(facts)
        .when_some(chevron, |this, disclosure| {
            this.child(
                Icon::new(match disclosure {
                    Disclosure::Open => IconName::ChevronDown,
                    Disclosure::Folded => IconName::ChevronRight,
                })
                .xsmall()
                .flex_shrink_0()
                .opacity(0.7),
            )
        })
}

/// `label`, the line of `step`, with the file it names as a link, if it
/// names one in its card's `verb(path)` and the path is a file. Not while
/// find marks the line, whose matches lie in the whole path.
fn linked_label(
    step: Step<'_>,
    label: &str,
    marks: &Marks,
    links: &Entity<PathLinks>,
    cx: &App,
) -> Option<AnyElement> {
    let Step::Tool(tool) = step else {
        return None;
    };
    let (range, written) = path_links::card_target(tool)?;
    if label != tool.label() || !marks.is_empty() {
        return None;
    }
    let located = links.read(cx).resolve(&written)?;
    let file = std::path::Path::new(&located.target().path);
    let name = file
        .file_name()
        .map_or_default(|name| name.to_string_lossy());
    let style = path_links::Style {
        written: path_links::Written::Prose,
        size: small_text(cx),
    };
    Some(
        h_flex()
            .min_w_0()
            .child(div().flex_shrink_0().child(label[..range.start].to_owned()))
            .child(div().min_w_0().truncate().child(path_links::link(
                "path-link".into(),
                &located,
                &name,
                style,
                links,
                cx,
            )))
            .child(div().flex_shrink_0().child(label[range.end..].to_owned()))
            .into_any_element(),
    )
}

/// `label`, the line of a call that acted on a session
/// ([`ToolCall::session`]), with its card header's detail, which names that
/// session, perhaps with how it stood ([`rho_ui_core::ToolCard::detail`]),
/// as a link that opens it, and after that what the session is doing now,
/// as its row in the sidebar says. Not while find marks the line, nor for a
/// line cut short.
fn session_label(
    step: Step<'_>,
    label: &str,
    marks: &Marks,
    state: StepState<'_>,
    cx: &App,
) -> Option<AnyElement> {
    let Step::Tool(tool) = step else {
        return None;
    };
    let session = tool.session()?;
    let range = tool.card()?.detail()?;
    if label != tool.label() || !marks.is_empty() {
        return None;
    }
    let name = &label[range.clone()];
    let (open, target) = (Rc::clone(state.open), rail::Link::Session(session.clone()));
    let link = div()
        .id("session-link")
        .test_support()
        .aria_label(SharedString::from(format!("Open {name}")))
        .tooltip(|window, cx| Tooltip::new("Open session").build(window, cx))
        .min_w_0()
        .truncate()
        .child(
            Link::new("link")
                // Underlined only under the pointer, as a file's link.
                .text_decoration_none()
                .text_size(small_text(cx))
                .on_click(move |_, window, cx| {
                    // The line's own click would open its details.
                    cx.stop_propagation();
                    open(&target, window, cx);
                })
                .child(name.to_owned()),
        );
    Some(
        h_flex()
            .min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .min_w_0()
                    .child(div().flex_shrink_0().child(label[..range.start].to_owned()))
                    .child(link)
                    .child(label[range.end..].to_owned()),
            )
            .children(
                state
                    .sessions
                    .get(session)
                    .and_then(|linked| linked.status)
                    .map(|status| session_status(status, cx)),
            )
            .into_any_element(),
    )
}

/// What a linked session is doing, as the icon its row in the sidebar
/// shows it with; the word is in its tooltip.
fn session_status(status: Status, cx: &App) -> AnyElement {
    let (icon, color) = sidebar::status_icon(status, cx.theme());
    let word = SharedString::from(status.word());
    div()
        .id("session-status")
        .test_support()
        .aria_label(word.clone())
        .tooltip(move |window, cx| Tooltip::new(word.clone()).build(window, cx))
        .flex_shrink_0()
        .child(Icon::new(icon).xsmall().text_color(color))
        .into_any_element()
}

/// Show, after a finished browser call's line, which shows the tab it
/// acted in in the panel; greyed out once the tab closed.
fn show_button(step: Step<'_>, state: StepState<'_>) -> Option<AnyElement> {
    let Step::Tool(tool) = step else {
        return None;
    };
    let tab = tool.browser_step()?.tab()?.to_owned();
    let listed = state.browsing.tabs.as_ref()?.contains(&tab);
    let (open, target) = (Rc::clone(state.open), rail::Link::BrowserTab(tab));
    Some(
        Button::new("browser-show")
            .ghost()
            .xsmall()
            .icon(Lucide::PanelRight)
            .label("Show")
            .disabled(!listed)
            .tooltip(if listed {
                "Show this tab in the panel"
            } else {
                "This tab closed"
            })
            .on_click(move |_, window, cx| {
                // The line's own click would open its details.
                cx.stop_propagation();
                open(&target, window, cx);
            })
            .into_any_element(),
    )
}

/// What a browser call running while a person drives the browser says in
/// place of its label: rho holds it until they hand the browser back.
fn waiting_label(step: Step<'_>, calls: BrowserCalls, cx: &App) -> Option<AnyElement> {
    let Step::Tool(tool) = step else {
        return None;
    };
    let waits = calls == BrowserCalls::Wait && is_running(step) && tool.browser_step().is_some();
    waits.then(|| {
        h_flex()
            .id("browser-call-waiting")
            .test_support()
            .min_w_0()
            .gap(space::SIBLING)
            .child(div().flex_none().child("Waiting"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child("hand back the browser to continue"),
            )
            .into_any_element()
    })
}

fn is_running(step: Step<'_>) -> bool {
    match step {
        Step::Tool(tool) => matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running),
        // A thought is the newest step only while it is being written.
        Step::Thought(_) => true,
    }
}

fn lead_icon(lead: Lead, cx: &App) -> AnyElement {
    let icon = match lead {
        Lead::Sessions => Icon::new(Lucide::MessagesSquare),
        Lead::Tool(ToolKind::Read) => Icon::new(Lucide::Eye),
        Lead::Tool(ToolKind::Edit) => Icon::new(Lucide::SquarePen),
        Lead::Tool(ToolKind::Search) => Icon::new(IconName::Search),
        Lead::Tool(ToolKind::Execute) => Icon::new(Lucide::Terminal),
        Lead::Tool(ToolKind::Think) => Icon::new(Lucide::Brain),
        Lead::Tool(ToolKind::Fetch) => Icon::new(Lucide::Globe),
        Lead::Tool(ToolKind::Other) => Icon::new(Lucide::Wrench),
    };
    let color = match lead {
        Lead::Tool(ToolKind::Think) => cx.theme().magenta,
        _ => cx.theme().muted_foreground,
    };
    icon.small().text_color(color).into_any_element()
}

/// The icon of a tool that ended `status`, if not well: with an error,
/// or stopped by a cancel, in the warning color rho's terminal UI marks
/// that with.
fn ended_icon(status: ToolStatus, cx: &App) -> Option<Icon> {
    let theme = cx.theme();
    let (icon, color) = match status {
        ToolStatus::Failed => (Icon::new(IconName::CircleX), theme.danger),
        ToolStatus::Cancelled => (Icon::new(Lucide::CircleSlash), theme.warning),
        ToolStatus::Pending | ToolStatus::Running | ToolStatus::Done => return None,
    };
    Some(icon.small().text_color(color))
}

/// A tool's kind, or how it ended if not well.
fn status_icon(tool: &ToolCall, cx: &App) -> AnyElement {
    let (id, label) = match tool.status() {
        ToolStatus::Pending | ToolStatus::Running => {
            return Spinner::new().small().into_any_element()
        }
        ToolStatus::Done => return lead_icon(Lead::of(tool), cx),
        ToolStatus::Failed => ("step-failed", "Failed"),
        ToolStatus::Cancelled => ("step-cancelled", "Cancelled"),
    };
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .children(ended_icon(tool.status(), cx))
        .into_any_element()
}

/// The facts short enough for a step's line: lines added and removed, and
/// counts such as "32 lines" or "exit 1".
fn line_facts(tool: &ToolCall, cx: &App) -> Option<AnyElement> {
    let theme = cx.theme();
    let facts: Vec<AnyElement> = tool
        .card()?
        .facts()
        .iter()
        .filter_map(|fact| match fact {
            ToolFact::Changed { added, removed } => Some(
                h_flex()
                    .gap_1()
                    .child(div().text_color(theme.success).child(format!("+{added}")))
                    .child(div().text_color(theme.danger).child(format!("−{removed}")))
                    .into_any_element(),
            ),
            ToolFact::Stat(stat) => Some(div().child(stat.clone()).into_any_element()),
            ToolFact::Note(_) | ToolFact::Error(_) => None,
        })
        .collect();
    (!facts.is_empty()).then(|| {
        h_flex()
            .flex_shrink_0()
            .gap_2()
            .text_xs()
            .children(facts)
            .into_any_element()
    })
}

/// A tool's notes, such as the items of a checklist, and what went wrong:
/// its card's [`ToolFact::Note`]s and [`ToolFact::Error`]s, in order.
fn note_texts(tool: &ToolCall) -> impl Iterator<Item = (&str, &ToolFact)> {
    let facts = tool.card().map_or(&[][..], rho_ui_core::ToolCard::facts);
    facts.iter().filter_map(|fact| match fact {
        ToolFact::Note(text) | ToolFact::Error(text) => Some((text.as_str(), fact)),
        ToolFact::Changed { .. } | ToolFact::Stat(_) => None,
    })
}

/// Step `ix`'s notes ([`note_texts`]), with what find marks in them.
fn notes(tool: &ToolCall, ix: Ix, find: &Find, cx: &App) -> Option<AnyElement> {
    let notes: Vec<AnyElement> = note_texts(tool)
        .enumerate()
        .map(|(n, (text, fact))| {
            div()
                .when(matches!(fact, ToolFact::Error(_)), |this| {
                    this.text_color(cx.theme().danger)
                })
                .child(find.marks(ix, Field::Note(n), cx).text(text.to_owned(), cx))
                .into_any_element()
        })
        .collect();
    (!notes.is_empty()).then(|| v_flex().text_sm().children(notes).into_any_element())
}

/// The Markdown of `step`'s details if find searches them as they render
/// ([`BodyKind::searched_rendered`]): a thought's, or a tool card's
/// Markdown body.
pub(crate) fn rendered_body(step: Step<'_>) -> Option<&str> {
    match details(step)? {
        Details::Thought(text) | Details::Markdown(text) => Some(text),
        Details::Code { .. } => None,
    }
}

/// What find searches in a step.
pub(crate) struct Searched<'a> {
    pub(crate) texts: Vec<(Field, Cow<'a, str>)>,
    /// Whether they leave out output the step doesn't show: the lines
    /// [`tail`] hides, or a text the daemon deferred, which the step
    /// fetches as it opens.
    pub(crate) skipped: bool,
}

/// What find searches in `step`, each text as its part of the transcript
/// draws it: a tool's line, its command, notes, output and code body. A
/// thought and a Markdown body are searched as they render instead
/// ([`rendered_body`]). The file changes a call shows in a diff
/// aren't searched.
pub(crate) fn searched(step: Step<'_>) -> Searched<'_> {
    let tool = match step {
        Step::Thought(_) => {
            return Searched {
                texts: Vec::new(),
                skipped: false,
            }
        }
        Step::Tool(tool) => tool,
    };
    let mut skipped =
        presentation::shown_deferred(tool).any(|deferred| deferred.kind() == OutputKind::Text);
    let mut shown_tail = |text| {
        let (shown, hidden) = tail(str::trim_end(text));
        skipped |= hidden > 0;
        shown
    };
    let mut texts = vec![(Field::Line, Cow::Owned(step.label()))];
    let command = presentation::full_title(tool).map(&mut shown_tail);
    texts.extend(command.map(|title| (Field::Command, Cow::Borrowed(title))));
    let notes = note_texts(tool).enumerate();
    texts.extend(notes.map(|(n, (text, _))| (Field::Note(n), Cow::Borrowed(text))));
    match tool.card().map(rho_ui_core::ToolCard::body) {
        // A Markdown body is searched as it renders ([`rendered_body`]).
        Some(ToolBody::None | ToolBody::Markdown(_) | ToolBody::Diff(_)) => {}
        Some(ToolBody::Text(text)) => {
            texts.push((Field::Output(0), Cow::Borrowed(shown_tail(text))));
        }
        // As [`markdown_body_of_code`] shows it.
        Some(ToolBody::Code { text, .. }) => {
            texts.push((Field::Code, Cow::Borrowed(shown_tail(text))));
        }
        Some(ToolBody::Search(lines)) => {
            texts.extend(lines.iter().enumerate().map(|(n, line)| {
                let text = match line {
                    SearchLine::File(text)
                    | SearchLine::Note(text)
                    | SearchLine::Hit { text, .. } => text,
                };
                (Field::Output(n), Cow::Borrowed(text.as_str()))
            }));
        }
        None => {
            let outputs = presentation::shown_texts(tool).map(shown_tail).enumerate();
            texts.extend(outputs.map(|(n, text)| (Field::Output(n), Cow::Borrowed(text))));
        }
    }
    Searched { texts, skipped }
}

/// What a tool printed, as its card shows it, and its file changes as plain
/// text where `diff` doesn't show them; `None` when that leaves nothing. A
/// call without a card shows its content as the model read it.
fn output(tool: &ToolCall, state: StepState<'_>, cx: &App) -> Option<AnyElement> {
    let StepState {
        ix,
        diff,
        body,
        find,
        links,
        ..
    } = state;
    let mut parts: Vec<AnyElement> = match tool.card().map(rho_ui_core::ToolCard::body) {
        // Its patches follow.
        Some(ToolBody::None | ToolBody::Diff(_)) => Vec::new(),
        Some(ToolBody::Text(text)) => {
            let marks = find.marks(ix, Field::Output(0), cx);
            let copy = state.copy_all(Cut::Body);
            vec![monospace(text, marks, copy, cx).into_any_element()]
        }
        Some(ToolBody::Markdown(_) | ToolBody::Code { .. }) => body
            .map(|body| body.render(ix, links, state.whole, cx))
            .into_iter()
            .collect(),
        Some(ToolBody::Search(lines)) => vec![search_results(lines, ix, find, cx)],
        // [`monospace`] cuts each to its tail.
        None => presentation::shown_texts(tool)
            .enumerate()
            .map(|(n, text)| {
                let marks = find.marks(ix, Field::Output(n), cx);
                monospace(text, marks, state.copy_all(Cut::Text(n)), cx).into_any_element()
            })
            .collect(),
    };
    parts.extend(
        presentation::shown_patches(tool)
            .enumerate()
            .filter(|(n, _)| diff.is_none_or(|diff| !diff.shown.contains(n)))
            .map(|(n, (file, patch))| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(file.display().to_string()),
                    )
                    .child(monospace(
                        patch,
                        Marks::unmarked(SharedString::from(format!("patch-{n}"))),
                        state.copy_all(Cut::Patch(n)),
                        cx,
                    ))
                    .into_any_element()
            }),
    );
    (!parts.is_empty()).then(|| v_flex().gap_2().children(parts).into_any_element())
}

/// The images step `ix`, a call of `tool`, made, as tiles in a row that
/// wraps; each opens in the lightbox, captioned with the call, when
/// clicked.
fn tool_images(tool: &ToolCall, ix: Ix, images: &[Preview]) -> AnyElement {
    let caption = SharedString::from(tool.label().to_owned());
    let tiles = images.iter().enumerate().map(|(n, preview)| {
        let id = SharedString::from(format!("step-{ix}-image-{n}"));
        match preview.image() {
            Some(image) => lightbox::opens(id, image, caption.clone(), image.tile(IMAGE_HEIGHT))
                .into_any_element(),
            // Too large to preview: its chip says so.
            None => div()
                .id(id)
                .aria_label(preview.label())
                .test_support()
                .child(preview.card())
                .into_any_element(),
        }
    });
    h_flex()
        .flex_wrap()
        .gap_2()
        .children(tiles)
        .into_any_element()
}

/// [`markdown_body`] of a code body: its tail only when long (see
/// [`tail`]), fenced as `language`. Kit highlights code only in a text
/// view's code blocks, so it is one, drawn without the block's frame
/// ([`code_view`]): the details are framed already.
fn markdown_body_of_code<'a>(language: &str, text: &'a str) -> MarkdownBody<'a> {
    let (text, hidden) = tail(text.trim_end());
    let longest_ticks = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest_ticks.max(2) + 1);
    let start = fence.len() + language.len() + 1;
    MarkdownBody {
        kind: BodyKind::Code {
            shown: start..start + text.len(),
            hidden,
        },
        source: Cow::Owned(format!("{fence}{language}\n{text}\n{fence}")),
    }
}

/// `view`, a code body's fenced block, drawn without the block's frame.
fn code_view(view: TextView) -> TextView {
    let style = TextViewStyle {
        code_block: StyleRefinement::default()
            .p_0()
            .border_0()
            .bg(gpui_kit::transparent_black())
            .text_xs(),
        ..TextViewStyle::default()
    };
    view.style(style)
        // Actions take the corner the language name would; none, so neither
        // shows.
        .code_block_actions(|_, _, _| div())
        .selectable(true)
}

/// What a search found, step `ix`'s output: each file, then its matching
/// lines under it, each with its line number and what matched marked, cut
/// at the edge rather than wrapped.
fn search_results(lines: &[SearchLine], ix: Ix, find: &Find, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mark = HighlightStyle {
        color: Some(theme.foreground),
        background_color: Some(theme.warning.opacity(0.25)),
        ..HighlightStyle::default()
    };
    let rows = lines.iter().enumerate().map(|(n, line)| match line {
        SearchLine::File(path) => div()
            .when(n > 0, gpui_kit::Styled::mt_1)
            .text_color(theme.foreground)
            .truncate()
            .child(find.marks(ix, Field::Output(n), cx).text(path.clone(), cx))
            .into_any_element(),
        SearchLine::Hit {
            line,
            text,
            matches,
        } => h_flex()
            .child(
                div()
                    .flex_shrink_0()
                    .w(rems(SEARCH_GUTTER_REMS))
                    .pr_2()
                    .text_right()
                    .opacity(0.6)
                    .child(line.to_string()),
            )
            .child(div().min_w_0().flex_1().truncate().child(
                find.marks(ix, Field::Output(n), cx).text_over(
                    text.clone().into(),
                    matches.iter().map(|range| (range.clone(), mark)).collect(),
                    cx,
                ),
            ))
            .into_any_element(),
        SearchLine::Note(note) => div()
            .when(n > 0, gpui_kit::Styled::mt_1)
            .font_family(theme.font_family.clone())
            .child(find.marks(ix, Field::Output(n), cx).text(note.clone(), cx))
            .into_any_element(),
    });
    v_flex()
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .children(rows)
        .into_any_element()
}

/// The last `MAX_OUTPUT_LINES` lines of `text`, and how many were hidden.
fn tail(text: &str) -> (&str, usize) {
    let total = text.lines().count();
    if total <= MAX_OUTPUT_LINES {
        return (text, 0);
    }
    let hidden = total - MAX_OUTPUT_LINES;
    let start = text
        .match_indices('\n')
        .nth(hidden - 1)
        .map_or(0, |(at, _)| at + 1);
    (&text[start..], hidden)
}

/// `body`, under a line saying how many earlier lines [`tail`] hid from
/// it, if any, with `copy`, which copies them too.
fn tailed(hidden: usize, copy: CopyAll<'_>, body: impl IntoElement) -> impl IntoElement {
    v_flex()
        .gap_1()
        .when(hidden > 0, |this| {
            this.child(
                h_flex()
                    .gap(space::SIBLING)
                    .text_xs()
                    .child(format!("{} hidden", counted(hidden, "earlier line")))
                    .child(copy.button()),
            )
        })
        .child(body)
}

/// `text` in monospace, its tail only when long (see [`tail`]), with what
/// `marks` marks in that tail, and `copy` for the whole.
fn monospace(text: &str, marks: Marks, copy: CopyAll<'_>, cx: &App) -> impl IntoElement {
    let (shown, hidden) = tail(text.trim_end());
    tailed(
        hidden,
        copy,
        div()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .child(marks.text(shown.to_owned(), cx)),
    )
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    /// A changed line that reads like a file header still takes a row, so
    /// the diff isn't drawn too short for it.
    #[test]
    fn a_changed_line_like_a_header_takes_a_row() {
        let patch = "diff --git a/q b/q\n--- a/q\n+++ b/q\n@@ -1,2 +1,1 @@\n a\n--- c\n\\ No newline at end of file\n+++ d\n";
        assert_eq!(patch_rows(patch), 4);
    }

    #[test]
    fn tail_keeps_the_last_lines() {
        let text = (0..MAX_OUTPUT_LINES + 3).fold(String::new(), |mut text, n| {
            writeln!(text, "line {n}").expect("writing to a String cannot fail");
            text
        });
        let (shown, hidden) = tail(text.trim_end());
        assert_eq!(hidden, 3);
        assert!(shown.starts_with("line 3\n"));
        assert_eq!(tail("short"), ("short", 0));
    }
}
