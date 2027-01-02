//! The active inbox. A row says only what the user may act on: where its
//! session works, its state in a word or its age, its machine with
//! more than one set up, and a pull request whose checks fail. Its card ([`super::card`])
//! says the rest. Shelf actions share the title line on hover.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Div, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Rems, SharedString, StatefulInteractiveElement, Styled, Window,
};

use super::{
    bot_mark, children::Under, keys::RowId, pr_state, rail, says_mark, says_shown, status_icon,
    surface, title_line, Clock, SidebarEvent, SidebarView, GUTTER_REMS, LINE_REMS, TITLE_REMS,
};
use crate::design::space;
use crate::pr_mark::{dot, mark_label, state_icon};
use crate::project_stack::{self, Naming, ProjectStack};
use crate::session_list::{contains_ignore_case, Check, Headline, Row, Status};
use crate::time;
use crate::workspaces::Workspace;
use rho_ui_core::{Kind, PullRequestSummary};

/// The lines of a row in the active list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lines {
    /// Its title alone, as a lead's in no project.
    Title,
    /// And where it works.
    Compact,
    /// And one more, for what a line that narrow has no room for.
    Detail,
}

impl Lines {
    pub(super) fn height(self) -> Rems {
        let metadata = match self {
            Self::Title => 0.,
            Self::Compact => 1.,
            Self::Detail => 2.,
        };
        rems(
            TITLE_REMS
                + metadata * (LINE_REMS + space::PART.0)
                + 2. * (space::SIBLING.0 + GUTTER_REMS),
        )
    }
}

/// A line under a row's title.
pub(super) fn meta_line(theme: &Theme) -> Div {
    h_flex()
        .min_w_0()
        .h(rems(LINE_REMS))
        .gap(space::SIBLING)
        .text_xs()
        .text_color(theme.muted_foreground)
}

/// `mark`'s pull request with its checks' dot, its icon under the row's
/// first badge.
fn pr_line(mark: &PullRequestSummary, theme: &Theme) -> Div {
    h_flex()
        .gap(space::SIBLING)
        .child(
            h_flex()
                .w(rems(LINE_REMS))
                .flex_shrink_0()
                .justify_center()
                .child(state_icon(mark, theme)),
        )
        .child(format!("#{}", mark.id.number))
        .children(Check::of(mark).map(|check| dot(check, theme)))
}

/// The badges and names of `projects`, those of the row `element_id`, on a
/// row of `surface`'s color.
pub(super) fn project_names(
    element_id: &str,
    projects: &[&Workspace],
    naming: Naming,
    surface: Hsla,
) -> Div {
    let stack = ProjectStack::new(format!("{element_id}-projects"), projects, rems(LINE_REMS));
    named(
        stack.on(surface),
        format!("{element_id}-project-names"),
        project_stack::names(projects, naming),
    )
}

/// `icon`, then `name` as element `id`.
fn named(icon: impl IntoElement, id: String, name: SharedString) -> Div {
    h_flex()
        .min_w_0()
        .when(name.is_empty(), Styled::flex_1)
        .gap(space::SIBLING)
        .child(icon)
        .child(
            div()
                .id(SharedString::from(id))
                .test_support()
                .aria_label(name.clone())
                .min_w_0()
                .when(name.is_empty(), Styled::flex_1)
                .truncate()
                .font_medium()
                .child(name),
        )
}

impl SidebarView {
    /// Shared by the virtual list and the row. Never depend on hover or on
    /// what the session does: a row's height follows its pull request's
    /// checks alone.
    pub(super) fn inbox_layout(&self, row: &Row, cx: &App) -> Lines {
        if self.failing_pr(row, cx).is_some() || self.list.lead_left_out(&row.id).is_some() {
            return Lines::Detail;
        }
        let named = self.names_machine(row, cx);
        let nowhere = || {
            let projects = self.row_projects(row, cx);
            projects.is_empty() && self.found_client(row).is_none()
        };
        if named && self.is_tight(cx) {
            Lines::Detail
        } else if row.kind == Kind::Lead && !named && nowhere() {
            Lines::Title
        } else {
            Lines::Compact
        }
    }

    /// As [`Self::inbox_layout`], for a draft.
    pub(super) fn draft_layout(&self, cx: &App) -> Lines {
        if self.is_tight(cx) && self.machines.read(cx).several() {
            Lines::Detail
        } else {
            Lines::Compact
        }
    }

    /// Whether a machine a row names takes a line of its own: in a sidebar
    /// narrower than its default.
    fn is_tight(&self, cx: &App) -> bool {
        let (open, _) = self.widths(cx);
        open.0 < rail::DEFAULT_OPEN_REMS
    }

    /// A bot can watch many PRs, none the PR of its chat or channel.
    pub(super) fn shows_pr(row: &Row) -> bool {
        row.bot.is_none() && !row.in_channel
    }

    pub(super) fn row_pr<'a>(&self, row: &Row, cx: &'a App) -> Option<&'a PullRequestSummary> {
        if !Self::shows_pr(row) {
            return None;
        }
        self.prs.read(cx).card_mark(&row.id)
    }

    fn failing_pr<'a>(&self, row: &Row, cx: &'a App) -> Option<&'a PullRequestSummary> {
        self.row_pr(row, cx)
            .filter(|pr| Check::of(pr) == Some(Check::Failing))
    }

    /// How a row names its project: with its owner only in a search, which
    /// may have found it by that.
    pub(super) fn naming(&self) -> Naming {
        if self.list.query().is_empty() {
            Naming::Short
        } else {
            Naming::Full
        }
    }

    /// A session or a lead in the active list, and its accessible name from
    /// the same parts: a screen reader reads a row by that alone.
    pub(super) fn render_row(
        &self,
        row: &Row,
        clock: Clock,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let state = self.row_state(row, cx);
        let lines = self.inbox_layout(row, cx);
        let rename = self.rename_box(row, cx);
        let actions = state
            .hovered
            .then(|| self.render_actions(row, cx))
            .flatten();
        let (title_actions, end) = match actions {
            Some(actions) if rename.is_none() => (Some(actions), None),
            Some(actions) => (None, Some(actions)),
            None => (None, Some(self.state_mark(row, clock, cx))),
        };
        let pinned = self.is_pinned(row);
        let pin = pinned.then(|| {
            // The slot's padding hangs outside, so the icon ends near the
            // state under it.
            let pin = Self::pin_mark(row, state, window, cx);
            div().flex_shrink_0().mr(-space::PART).child(pin)
        });
        let small = |child| h_flex().flex_shrink_0().text_xs().child(child);
        let (title_actions, end) = (title_actions.map(small), end.map(small));
        let (place, place_words) = self.identity(row, state, cx);
        let (beside_title, end) = if lines == Lines::Title || place.is_none() {
            (title_actions.or(end), None)
        } else {
            (title_actions, end)
        };
        let moon = self.bot_moon(row, cx);
        let asleep = moon.is_some().then(|| "asleep".into());
        let title = rename.unwrap_or_else(|| {
            title_line(&row.element_id, row.title().into())
                .children(moon)
                .when(beside_title.is_some() || pin.is_some(), |line| {
                    line.child(div().flex_1())
                })
                .children(beside_title)
                .children(pin)
                .into_any_element()
        });
        let line = || meta_line(theme);
        let machine = self.row_machine(row, cx);
        let machine_words = machine.as_ref().and_then(|_| self.machine_words(row, cx));
        let pr = self.failing_pr(row, cx);
        let lead = self.list.lead_left_out(&row.id);
        let [says, does] = self.row_says(row, clock, cx);
        let words = spoken([
            Some(row.title().into()),
            Some(place_words),
            machine_words.map(|(_, words)| words).or(asleep),
            says,
            does,
            pr.map(|mark| mark_label(mark).into()),
            lead.map(|lead| format!("from {}", lead.display_title()).into()),
            pinned.then(|| "pinned".into()),
        ]);
        let inner = v_flex()
            .min_w_0()
            .flex_1()
            .gap(space::PART)
            .py(space::SIBLING)
            .child(title);
        let inner = match lines {
            Lines::Compact if place.is_some() || machine.is_some() => inner.child(
                line()
                    .children(place)
                    .children(machine)
                    .child(div().flex_1())
                    .children(end),
            ),
            Lines::Title | Lines::Compact => inner,
            Lines::Detail => {
                let pr = pr.map(|mark| {
                    pr_line(mark, theme)
                        .id(SharedString::from(format!("{}-pr", row.element_id)))
                        .test_support()
                        .aria_label(mark_label(mark))
                        .flex_shrink_0()
                });
                let lead = self.left_out_tag(row, cx);
                inner
                    .when_some(place, |inner, place| {
                        inner.child(line().child(place).child(div().flex_1()).children(end))
                    })
                    .when(
                        pr.is_some() || lead.is_some() || machine.is_some(),
                        |inner| inner.child(line().children(pr).children(lead).children(machine)),
                    )
            }
        };
        let inner = h_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .when(row.bot.is_some(), |line| {
                line.gap(space::SIBLING)
                    .children(self.faces.of(&row.element_id))
            })
            .child(inner);
        let inner = self.liftable(inner, row, cx);
        self.row_frame(row, lines.height(), state, words, inner, cx)
    }

    /// What `row` says of its state, and for a bot's what it does.
    fn row_says(&self, row: &Row, clock: Clock, cx: &App) -> [Option<SharedString>; 2] {
        if row.bot.is_none() {
            return [self.state_words(row, clock, cx), None];
        }
        let does = self.list.bot_does(row).word();
        [
            self.list.bot_calls(row).map(Into::into),
            does.map(Into::into),
        ]
    }

    /// The client that started `row`, where a search found the row by it.
    fn found_client<'a>(&'a self, row: &'a Row) -> Option<&'a str> {
        let query = self.list.query();
        (self.list.client(row))
            .filter(|name| !query.is_empty() && contains_ignore_case(name, query))
    }

    /// Where `row`'s session works, or the client a search found it by, and
    /// the same in words.
    fn identity(&self, row: &Row, state: super::RowState, cx: &App) -> (Option<Div>, SharedString) {
        if let Some(name) = self.found_client(row) {
            let name = SharedString::from(name.to_owned());
            let icon = Icon::new(Lucide::Plug).xsmall().flex_shrink_0();
            let id = format!("{}-client", row.element_id);
            return (Some(named(icon, id, name.clone())), name);
        }
        if row.bot.is_some() {
            return (None, "Rho chat".into());
        }
        if row.in_channel {
            let id = format!("{}-bot-name", row.element_id);
            let mark = bot_mark(&row.element_id);
            return (Some(named(mark, id, "Discord".into())), "Discord".into());
        }
        let projects = &self.row_projects(row, cx);
        let surface = surface(state, cx.theme());
        let names = project_names(&row.element_id, projects, self.naming(), surface);
        (Some(names), project_stack::names(projects, self.naming()))
    }

    fn row_headline(&self, row: &Row) -> Headline {
        match self.list.headline(row) {
            Headline::Is(Status::Watching) if !Self::shows_pr(row) => Headline::Rests,
            headline => headline,
        }
    }

    /// What `row` says of its state, and of those under it as one: a word
    /// with its icon and color, else its age. No clock: only the age of a
    /// row at rest counts on. Where others under it wait for the user, it
    /// opens the one that does, or the Agents tab. A bot's is a dot, if
    /// anything: its mascot shows what it does.
    pub(super) fn state_mark(&self, row: &Row, clock: Clock, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let id = SharedString::from(format!("{}-status", row.element_id));
        if let Some((words, icon, color)) = self.says_for_starter(row, cx) {
            return says_mark(icon, color, words.clone())
                .id(id)
                .test_support()
                .aria_label(words)
                .into_any_element();
        }
        let headline = self.row_headline(row);
        let [words, _] = self.row_says(row, clock, cx);
        let (Some(status), Some(words)) = (headline.status(), &words) else {
            return div()
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .children(words)
                .into_any_element();
        };
        let mark = if row.bot.is_some() {
            div().size_2().rounded_full().bg(theme.blue)
        } else {
            let (icon, color) = status_icon(status, theme);
            says_mark(Some(icon), color, words.clone())
        };
        if !matches!(headline, Headline::Asks(_)) {
            return mark
                .id(id)
                .test_support()
                .aria_label(words.clone())
                .into_any_element();
        }
        let row = row.id.clone();
        let one = headline == Headline::Asks(1);
        Button::new(id)
            .ghost()
            .tab_stop(false)
            .with_size(crate::design::INLINE)
            // Its padding hangs outside the line's own spacing.
            .mx(-space::PART)
            .accessibility_label(words.clone())
            .child(mark.text_xs())
            // It does something else than its row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                // As a click on a row does: its card would lie on what opens.
                this.clicked = Some(RowId::Session(row.clone()));
                let only = this.list.only_request(&row).filter(|_| one);
                if !only.is_some_and(|only| this.open(&only, cx)) {
                    cx.emit(SidebarEvent::Agents(row.clone()));
                }
            }))
            .into_any_element()
    }

    /// [`Self::state_mark`] of `row` in words; `None` for a row at rest whose
    /// last activity isn't known.
    pub(super) fn state_words(&self, row: &Row, clock: Clock, cx: &App) -> Option<SharedString> {
        match self.says_for_starter(row, cx) {
            Some((words, ..)) => Some(words),
            None => headline_words(self.row_headline(row), row, clock),
        }
    }

    /// What `row` says where it would say Done but the session that started it
    /// reads its result: what it says in that session's Agents tab, with its
    /// icon, if any, and color.
    fn says_for_starter(
        &self,
        row: &Row,
        cx: &App,
    ) -> Option<(SharedString, Option<Lucide>, Hsla)> {
        if !row.is_started() || self.row_headline(row) != Headline::Is(Status::Done) {
            return None;
        }
        let theme = cx.theme();
        let pr = pr_state(self.prs.read(cx), &row.id);
        let rollup = self.list.session_rollup(row, pr);
        let under = (rollup.under).and_then(|counts| Under::in_agents(counts, None, theme));
        let (word, icon, color) = match (under, rollup.says) {
            (Some(under), _) => (under.words, Some(under.icon), under.color),
            (None, Some(says)) => {
                let (word, icon, color) = says_shown(says, theme);
                (Some(word), icon, color)
            }
            // Its pull request isn't read yet: the number alone.
            (None, None) => (None, None, theme.muted_foreground),
        };
        let number = (rollup.progress).map(|progress| SharedString::from(progress.label()));
        let words = Vec::from_iter(number.into_iter().chain(word)).join(" · ");
        Some((words.into(), icon, color))
    }
}

/// `headline`, `row`'s, in words, or its age.
fn headline_words(headline: Headline, row: &Row, clock: Clock) -> Option<SharedString> {
    match headline.word() {
        Some(word) => Some(word.into()),
        None => (row.updated).map(|updated| time::relative_age(clock.now - updated).into()),
    }
}

/// The parts of a row's accessible name as one.
pub(super) fn spoken(parts: impl IntoIterator<Item = Option<SharedString>>) -> SharedString {
    let parts: Vec<_> = (parts.into_iter().flatten())
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(", ").into()
}
