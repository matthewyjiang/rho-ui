//! A child's card in its parent's transcript, after the call that started
//! it: the same for a subagent and a session the parent started. On one
//! line, as its row in the Agents tab: how it ends, its title, the agent
//! it names and its runtime, its PR and what it is doing, then a button
//! that opens it, as the whole row does. A subagent's result takes a
//! second line. Children started back to back share one box, under a
//! header that counts them ([`Stretch`]).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    list::ListItem,
    v_flex, ActiveTheme as _, Icon, Sizable as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled,
};
use rho_ui_core::{
    CallLink, Child, ChildCall, ChildRole, Entry, NoticeTone, PullRequestSummary, Row, RunEnd,
    Runtime,
};

use super::Transcript;
use crate::design::{self, space};
use crate::pr_mark::{mark_label, pr_mark};
use crate::pull_requests::Mark;
use crate::rail::{Link, OpenHandler};
use crate::session_list::{plain_title, Status};
use crate::sidebar::{self, child_marks, ends_mark, tally_words};

/// How strongly a card that needs the user is tinted with the theme's
/// warning color: as faint as a hover, so its state word still reads.
const ASKS_TINT: f32 = 0.08;

/// A session the transcript links to, as its row in the sidebar says it,
/// or last said it once the sidebar no longer lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Linked {
    /// Its title, once it has one.
    pub(crate) title: Option<SharedString>,
    /// What it is doing; none at rest.
    pub(crate) status: Option<Status>,
    /// Whether the sidebar lists it now, rather than last did.
    pub(crate) listed: bool,
    pub(crate) runtime: Option<Runtime>,
    /// What it is to the session on screen, when that one started it.
    pub(crate) child: Option<Child>,
    /// Its pull request, as its sidebar row marks it.
    pub(crate) pr: Option<LinkedPr>,
}

/// What a card shows of a session's [`Mark`], kept: the transcript holds
/// it past the frame that read it. Whether the agent watches the PR, which
/// the card doesn't say, is left out, so it changes nothing here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkedPr {
    pr: PullRequestSummary,
    more: usize,
}

impl LinkedPr {
    pub(crate) fn of(mark: &Mark<'_>) -> Self {
        Self {
            pr: mark.pr.clone(),
            more: mark.more,
        }
    }

    fn mark(&self) -> Mark<'_> {
        Mark {
            pr: &self.pr,
            watched: false,
            more: self.more,
        }
    }
}

/// Where a child's card stands in its box: children whose cards follow
/// one another, with nothing between them but what folded away, share
/// one. Each card is a row of the transcript, so each draws its own
/// stretch of the box: its sides, the line above it, and the box's top or
/// bottom at its ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stretch {
    /// A child alone, in a box of its own.
    Alone,
    /// The first of several, under the box's header, which counts them.
    First(Tally),
    /// Between two others.
    Middle,
    /// The last of several.
    Last,
}

/// How many children a box holds, and how many of them need the user,
/// failed, are done and work: its header says them as the sidebar's fold
/// line does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    agents: usize,
    needs_you: usize,
    failed: usize,
    done: usize,
    working: usize,
}

impl Tally {
    /// The tally of children doing `statuses`.
    pub(crate) fn of(statuses: impl IntoIterator<Item = Option<Status>>) -> Self {
        statuses
            .into_iter()
            .fold(Self::default(), |mut tally, status| {
                tally.agents += 1;
                // As the sidebar's fold line counts its rows: one that
                // can't restore needs the user, and one that waits for a
                // slot, or asks its starter, works as soon as it can.
                let Some(status) = status else {
                    return tally;
                };
                match status {
                    Status::NeedsYou(_) | Status::CantRestore => tally.needs_you += 1,
                    Status::Ended(RunEnd::Failed) => tally.failed += 1,
                    Status::Done | Status::Ended(RunEnd::Done) => tally.done += 1,
                    Status::Working(_) | Status::Asking | Status::Queued(_) => {
                        tally.working += 1;
                    }
                    Status::Background | Status::Watching | Status::Ended(RunEnd::Stopped) => {}
                }
                tally
            })
    }
}

/// What `call`'s child is doing: as the sidebar says, else, once rho no
/// longer lists a subagent's run, as its result says it ended.
pub(crate) fn status(call: &ChildCall, linked: Option<&Linked>) -> Option<Status> {
    match linked {
        Some(linked) if linked.listed => linked.status,
        _ => call.result().map(|result| Status::Ended(result.end)),
    }
}

/// What `call`'s child is called: as the sidebar titles its session, else
/// as the call does until it lists it; without the Markdown a first
/// prompt brings ([`plain_title`]).
pub(crate) fn title(call: &ChildCall, linked: Option<&Linked>) -> SharedString {
    let title = linked
        .and_then(|linked| linked.title.clone())
        .unwrap_or_else(|| SharedString::from(call.label().to_owned()));
    plain_title(title)
}

/// The card of `call`, entry `ix`, with what the sidebar says or last said
/// of its session, if it ever listed it: titled by the call until it does.
/// It shows [`excerpt`] of a result, and how the run ended once the
/// sidebar no longer says. `stretch` is its place in its box; `open`
/// opens its session.
pub(crate) fn render(
    ix: usize,
    call: &ChildCall,
    linked: Option<&Linked>,
    excerpt: Option<SharedString>,
    stretch: Stretch,
    open: &OpenHandler,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let id = SharedString::from(format!("child-{ix}"));
    // As the sidebar says a failed run, should it no longer list it.
    let failed = call
        .result()
        .is_some_and(|result| result.tone == NoticeTone::Error);
    let status = status(call, linked);
    let asks = matches!(status, Some(Status::NeedsYou(_)));
    let open_label = if asks { "Open to answer" } else { "Open" };
    let title = title(call, linked);
    let runtime = linked.and_then(|linked| linked.runtime);
    let marks = linked
        .and_then(|linked| linked.child.as_ref())
        .map(|child| child_marks(&id, child, runtime, theme))
        .unwrap_or_default();
    let pr = linked
        .and_then(|linked| linked.pr.as_ref())
        .map(|pr| pr_part(&id, &pr.mark(), cx));
    let target = match call.link() {
        CallLink::Subagent { session, .. } => session.clone().map(|session| Link::Subagent {
            session,
            title: title.clone(),
        }),
        CallLink::Started(session) | CallLink::Named(session) => {
            Some(Link::Session(session.clone()))
        }
    };
    let result_color = if failed {
        theme.danger
    } else {
        theme.muted_foreground
    };
    let result = excerpt.map(|text| {
        div()
            .id(SharedString::from(format!("{id}-result")))
            .test_support()
            .aria_label(text.clone())
            .text_xs()
            .text_color(result_color)
            .line_clamp(2)
            .child(text)
    });
    let shown = div()
        .id(SharedString::from(format!("{id}-title")))
        .test_support()
        .child(title.clone());
    let line = h_flex()
        .min_w_0()
        .gap(space::PART)
        .child(design::title_and_marks(shown, marks))
        .children(pr)
        .children(status.map(|status| sidebar::status_mark(&id, status, theme)))
        .when_some(target.clone(), |line, target| {
            line.child(
                div()
                    .flex_shrink_0()
                    .ml(space::SIBLING)
                    .child(open_button(&id, target, open_label, open)),
            )
        });
    let glyph = lead(&id, call.link(), theme);
    let header = match stretch {
        Stretch::First(tally) => Some(header(&id, tally, cx)),
        Stretch::Alone | Stretch::Middle | Stretch::Last => None,
    };
    let radius = theme.radius_lg;
    let item = ListItem::new(id)
        .accessibility_label(title)
        .min_h(design::LIST_ROW)
        .pl_3()
        .pr_1p5()
        .border_x_1()
        .border_color(theme.border)
        .map(|item| match stretch {
            // The header draws the line above it.
            Stretch::First(_) => item,
            Stretch::Alone => item.border_t_1().rounded_t(radius),
            // The line between it and the one above.
            Stretch::Middle | Stretch::Last => item.border_t_1(),
        })
        .when(matches!(stretch, Stretch::Alone | Stretch::Last), |item| {
            item.border_b_1().rounded_b(radius)
        })
        // One that can't open yet, as a subagent rho hasn't named a
        // session for, takes no hover or click.
        .disabled(target.is_none())
        .when(asks, |item| item.bg(theme.warning.opacity(ASKS_TINT)))
        .child(
            h_flex()
                .items_start()
                .gap(space::PART)
                .text_sm()
                .child(glyph)
                .child(v_flex().flex_1().min_w_0().child(line).children(result)),
        )
        .when_some(target, |item, target| {
            let open = Rc::clone(open);
            item.on_click(move |_, window, cx| open(&target, window, cx))
        });
    v_flex().children(header).child(item).into_any_element()
}

/// How the child ends, leading its card on its title's line.
fn lead(id: &SharedString, link: &CallLink, theme: &Theme) -> impl IntoElement {
    // A card shows only a child a call started.
    let role = match link {
        CallLink::Subagent { .. } => ChildRole::Delegated,
        CallLink::Started(_) | CallLink::Named(_) => ChildRole::Started,
    };
    ends_mark(id, role, theme)
        .h(design::ROW_LINE)
        .flex()
        .items_center()
        .mr(space::PART)
}

/// The top of a box of several children, `id` the first's: how many it
/// holds, and how many need the user, failed, are done and work, in their
/// state's colors, as the sidebar's fold line counts them.
fn header(id: &SharedString, tally: Tally, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (label, words) = tally_words(
        tally.agents,
        &[
            (tally.needs_you, theme.warning, "needs you", "need you"),
            (tally.failed, theme.danger, "failed", "failed"),
            (tally.done, theme.success, "done", "done"),
            (tally.working, theme.blue, "working", "working"),
        ],
    );
    h_flex()
        .id(SharedString::from(format!("{id}-group")))
        .test_support()
        .aria_label(label)
        .min_w_0()
        .flex_wrap()
        .gap_1()
        .px_3()
        .py_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded_t(theme.radius_lg)
        .children(words)
        .into_any_element()
}

/// The child's PR in its card, marked as a session's row in the sidebar
/// marks its own.
fn pr_part(id: &SharedString, mark: &Mark<'_>, cx: &App) -> AnyElement {
    div()
        .id(SharedString::from(format!("{id}-pr")))
        .test_support()
        .aria_label(mark_label(mark))
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(pr_mark(mark, cx.theme()))
        .into_any_element()
}

impl Transcript {
    /// The child's card row `row` shows, if it shows one, with its entry.
    pub(super) fn child_at<'a>(
        &self,
        row: usize,
        entries: &'a [Entry],
    ) -> Option<(usize, &'a ChildCall)> {
        let Row::Message(entry) = self.timeline.rows().get(row)? else {
            return None;
        };
        match entries.get(*entry)? {
            Entry::Child(call) => Some((*entry, call)),
            _ => None,
        }
    }

    /// Whether `row` takes no room: it folded away with its finished
    /// turn's working.
    fn is_folded_away(&self, row: usize, entries: &[Entry]) -> bool {
        self.timeline.turn_of(row).is_some_and(|turn| {
            self.is_finished(turn)
                && self
                    .worked
                    .get(turn)
                    .is_some_and(|worked| !worked.is_open())
                && self.folds_in_working(turn, row, entries)
        })
    }

    /// The nearest row above `row` that takes room. It costs the rows that
    /// folded away between them, each a walk of its turn's working.
    pub(super) fn shown_above(&self, row: usize, entries: &[Entry]) -> Option<usize> {
        (0..row)
            .rev()
            .find(|&above| !self.is_folded_away(above, entries))
    }

    /// The nearest row below `row` that takes room.
    fn shown_below(&self, row: usize, entries: &[Entry]) -> Option<usize> {
        (row + 1..self.timeline.rows().len()).find(|&below| !self.is_folded_away(below, entries))
    }

    /// The child's card that shares a box with the one at `row`, above it:
    /// the row that shows above it, if that is a child's card too.
    pub(super) fn box_above(&self, row: usize, entries: &[Entry]) -> Option<usize> {
        self.shown_above(row, entries)
            .filter(|&above| self.child_at(above, entries).is_some())
    }

    /// The child's card that shares a box with the one at `row`, below it.
    pub(super) fn box_below(&self, row: usize, entries: &[Entry]) -> Option<usize> {
        self.shown_below(row, entries)
            .filter(|&below| self.child_at(below, entries).is_some())
    }

    /// The first row of the box of the child's card at `row`.
    pub(super) fn box_start(&self, row: usize, entries: &[Entry]) -> usize {
        std::iter::successors(Some(row), |&row| self.box_above(row, entries))
            .last()
            .unwrap_or(row)
    }

    /// Where the child's card at `row` stands in its box. The first of
    /// several counts what the box holds, which walks the box.
    pub(super) fn stretch(&self, row: usize, entries: &[Entry]) -> Stretch {
        let above = self.box_above(row, entries).is_some();
        let below = self.box_below(row, entries).is_some();
        match (above, below) {
            (false, false) => Stretch::Alone,
            (false, true) => {
                let statuses =
                    std::iter::successors(Some(row), |&row| self.box_below(row, entries))
                        .filter_map(|row| self.child_at(row, entries))
                        .map(|(_, call)| status(call, self.linked(call)));
                Stretch::First(Tally::of(statuses))
            }
            (true, true) => Stretch::Middle,
            (true, false) => Stretch::Last,
        }
    }
}

/// The gist of what `call`'s subagent returned, if it did: the result's
/// first paragraph of prose, as plain text, past headings, lists and code.
/// The card is a glance; the child's session holds the rest.
pub(crate) fn excerpt(call: &ChildCall) -> Option<SharedString> {
    first_paragraph(call.result()?.text.as_deref()?)
}

/// The first top-level paragraph of Markdown `text`, as plain text, read
/// as Kit reads it. Text that panics the parser has none (see
/// [`crate::figures::diagram_sources`]).
fn first_paragraph(text: &str) -> Option<SharedString> {
    let parsed =
        std::panic::catch_unwind(|| markdown::to_mdast(text, &crate::figures::parse_options()));
    let Ok(Ok(root)) = parsed else {
        return None;
    };
    let paragraph = root
        .children()?
        .iter()
        .find(|node| matches!(node, markdown::mdast::Node::Paragraph(_)))?;
    let plain = paragraph
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!plain.is_empty()).then(|| plain.into())
}

/// Opens the child, as a click anywhere on its card does: a button, so
/// the keyboard reaches it too. `label` says what for.
fn open_button(id: &SharedString, target: Link, label: &'static str, open: &OpenHandler) -> Button {
    let open = Rc::clone(open);
    Button::new(SharedString::from(format!("{id}-open")))
        .ghost()
        .xsmall()
        .icon(Icon::new(Lucide::PanelLeftOpen))
        .accessibility_label(label)
        .tooltip(label)
        .on_click(move |_, window, cx| {
            // The card under it opens the child too.
            cx.stop_propagation();
            open(&target, window, cx);
        })
}

#[cfg(test)]
mod tests {
    use super::first_paragraph;

    /// A card shows a result's first prose, whatever comes first: a
    /// heading, code, or inline marks would read as noise at a glance.
    #[test]
    fn an_excerpt_is_the_first_prose_of_a_result() {
        let cases = [
            (
                "Found it.\nIn two files.\n\nMore.",
                Some("Found it. In two files."),
            ),
            (
                "## Summary\n\n**14** callers in `src/`.",
                Some("14 callers in src/."),
            ),
            (
                "```rust\nfn a() {}\n```\nIt compiles.",
                Some("It compiles."),
            ),
            (
                "#12 is ready, see `__init__.py`.",
                Some("#12 is ready, see __init__.py."),
            ),
            ("## Only a heading\n", None),
        ];
        for (text, want) in cases {
            assert_eq!(first_paragraph(text).as_deref(), want, "{text:?}");
        }
    }
}
