//! A row's card: every fact of its session the row leaves out. It shows
//! beside the row the pointer rests on or the arrow keys stop at, and in a
//! narrow window, where it would lie on the rows, at the top of the row's
//! menu, which a long press opens.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{Popup, TestSupportExt as _};
use gpui_kit::component::{
    description_list::DescriptionList, h_flex, hover_card::HoverCard, menu::PopupMenu, v_flex,
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, EntityId, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _,
};
use rho_ui_core::{
    session_list::{BotDoes, Ended, UNREAD},
    InputRequest, Runtime, TurnInstant,
};

use super::{
    badge,
    children::Under,
    elsewhere::origin_label,
    keys::{KeyCard, CARD_DELAY},
    question, status_icon, Clock, RowId, SidebarView, GUTTER_REMS, LEAD_ICON, LINE_REMS,
};
use crate::{
    badge::Mark,
    pr_mark::{note_shown, state_shown},
    previews,
    session_list::{DraftRow, Item, Progress, Row, Standing, Status},
    time,
    workspaces::Workspace,
};

/// From a row to its card, past the sidebar's edge.
const CARD_GAP: Rems = Rems(1.25);
/// A card's width beside the sidebar.
const WIDTH_REMS: f32 = 20.;
/// Its width in a menu, within a phone's page.
const MENU_WIDTH_REMS: f32 = 17.;
/// A line of its text.
const TEXT_REMS: f32 = 1.25;
/// Above and below each line, beside the gap between a list's items.
const PAD_REMS: f32 = 0.0625;
/// The most requests that wait it lists; the Agents tab lists them all.
const ASKS: usize = 3;

/// What leads a fact's line.
enum Sign {
    Badge(Mark),
    Icon(Lucide, Hsla),
}

/// What a card says: a title, then a line for each fact.
struct Card {
    title: SharedString,
    facts: Vec<(Sign, SharedString)>,
}

impl Card {
    fn new(title: SharedString) -> Self {
        Self {
            title,
            facts: Vec::new(),
        }
    }

    fn fact(&mut self, icon: Lucide, color: Hsla, text: impl Into<SharedString>) {
        self.facts.push((Sign::Icon(icon, color), text.into()));
    }

    /// Where a session works: each project on a line of its own, then the
    /// branch.
    fn place(&mut self, projects: &[&Workspace], branch: Option<&SharedString>, muted: Hsla) {
        for project in projects {
            self.facts
                .push((Sign::Badge(project.mark()), project.name.clone()));
        }
        if let Some(branch) = branch {
            self.fact(Lucide::GitBranch, muted, branch.clone());
        }
    }

    /// The runtime of a session that isn't on rho's own loop.
    fn runtime(&mut self, runtime: Option<Runtime>, muted: Hsla, cx: &App) {
        if let Some(runtime) = runtime.and_then(Runtime::external) {
            self.fact(Lucide::Cpu, muted, previews::label(runtime, cx));
        }
    }

    fn render(&self, width: f32) -> impl IntoElement {
        let facts = self.facts.iter().enumerate();
        let facts = facts.fold(
            DescriptionList::horizontal()
                .bordered(false)
                .columns(1)
                // The icon plus a gap: unbordered lists have no padding.
                .label_width(rems(LINE_REMS + 0.5)),
            |list, (ix, (sign, text))| {
                let sign = match sign {
                    Sign::Badge(mark) => badge(mark.clone()).into_any_element(),
                    Sign::Icon(icon, color) => Icon::new(*icon)
                        .small()
                        .text_color(*color)
                        .into_any_element(),
                };
                let sign = h_flex()
                    .w(rems(LINE_REMS))
                    .h(rems(TEXT_REMS + 2. * PAD_REMS))
                    .justify_center()
                    .child(sign);
                let text = div()
                    .id(SharedString::from(format!("session-card-{ix}")))
                    .test_support()
                    .aria_label(text.clone())
                    .py(rems(PAD_REMS))
                    .line_height(rems(TEXT_REMS))
                    .child(text.clone());
                list.item(sign.into_any_element(), text.into_any_element(), 1)
            },
        );
        v_flex()
            .id("session-card")
            .test_support()
            .w(rems(width))
            .gap(rems(0.4375))
            .text_sm()
            .child(div().font_medium().child(self.title.clone()))
            .child(facts)
    }
}

impl SidebarView {
    /// `row`, `height` tall and drawn as `inner`, with its card beside it
    /// while the pointer rests on it or the arrow keys stopped there. The
    /// element around both watches the pointer: without its card, `inner` is
    /// another element to GPUI, which tells it that it is hovered and only
    /// then the one it replaced that it isn't.
    pub(super) fn with_card(
        &self,
        element_id: &str,
        row: RowId,
        height: Rems,
        inner: impl IntoElement + 'static,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let shift = match &row {
            RowId::Session(id) => self.slides.get(id).map(|slide| slide.offset(cx)),
            _ => None,
        };
        let pointed = row.clone();
        // As tall as the row, which the element a card hangs on doesn't fill.
        let line = div()
            .w_full()
            .h(rems(height.0 - 2. * GUTTER_REMS))
            .child(inner);
        let hovering = div()
            .id(SharedString::from(format!("{element_id}-hover")))
            .when_some(shift, |line, dy| line.relative().top(dy))
            .size_full()
            .on_hover(cx.listener(
                move |this, hovered: &bool, _, cx| match (&pointed, *hovered) {
                    (RowId::Session(id), true) => this.hover(id, cx),
                    (RowId::Session(id), false) => this.unhover(id, cx),
                    (RowId::Draft(id), true) => this.hover_draft(EntityId::from(*id), cx),
                    (RowId::Draft(id), false) => this.unhover_draft(EntityId::from(*id), cx),
                    (RowId::Section(_) | RowId::Part(_) | RowId::More(_), _) => {}
                },
            ))
            .child(self.carded(element_id, row, line, cx));
        div()
            .w_full()
            .h(height)
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(hovering)
            .into_any_element()
    }

    /// `inner`, with the card of `row` while it shows one.
    fn carded(
        &self,
        element_id: &str,
        row: RowId,
        inner: impl IntoElement + 'static,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        if self.moving.is_some() || self.settling.is_some() || self.layout.squeeze().is_page() {
            return inner.into_any_element();
        }
        let shown = match &self.key_card {
            KeyCard::Shown(on) if self.cursor.at() == Some(on) => Some(on),
            _ => None,
        };
        // One card at a time: the pointer may rest on another row.
        if shown.is_some_and(|on| *on != row) {
            return inner.into_any_element();
        }
        if shown.is_some() {
            let card = self.card(&row, cx).map(|card| card.render(WIDTH_REMS));
            let content = v_flex()
                .id("content")
                .ml(CARD_GAP)
                .popover_style(cx)
                .p_3()
                .children(card);
            let popup = Popup::new(SharedString::from(format!("{element_id}-key-card")), inner)
                .size_full()
                .anchor(Anchor::LeftCenter)
                .content(content);
            return popup.into_any_element();
        }
        // What a click on the row opened is what the user looks at now.
        if self.clicked.as_ref() == Some(&row) || self.menu_row(cx) == Some(&row) {
            return inner.into_any_element();
        }
        let view = cx.weak_entity();
        HoverCard::new(SharedString::from(element_id.to_owned()))
            .anchor(Anchor::LeftCenter)
            .trigger_style(StyleRefinement::default().size_full())
            .ml(CARD_GAP)
            .open_delay(CARD_DELAY)
            .content(move |_, _, cx| {
                // Built only while it shows.
                let card = (view.upgrade()).and_then(|view| view.read(cx).card(&row, cx));
                div().children(card.map(|card| card.render(WIDTH_REMS)))
            })
            .trigger(inner)
            .into_any_element()
    }

    /// `menu`, a menu on `row`, with the row's card first in a narrow window,
    /// where nothing else shows it.
    pub(super) fn card_head(&self, menu: PopupMenu, row: &RowId, cx: &App) -> PopupMenu {
        if !self.layout.squeeze().is_page() {
            return menu;
        }
        let Some(card) = self.card(row, cx) else {
            return menu;
        };
        let card = Rc::new(card);
        let head = crate::menus::note(move |_, cx| {
            div()
                .py_2()
                .text_color(cx.theme().popover_foreground)
                .child(card.render(MENU_WIDTH_REMS))
        });
        // It does nothing, so the menu's keys pass it.
        menu.item(head)
    }

    fn card(&self, row: &RowId, cx: &App) -> Option<Card> {
        match row {
            RowId::Session(id) => Some(self.session_card(self.list.row(id)?, cx)),
            RowId::Draft(id) => {
                let mut items = self.list.items().iter();
                let draft = items.find_map(|item| match *item {
                    Item::Draft(ix) => Some(self.list.draft_at(ix)).filter(|draft| draft.id == *id),
                    _ => None,
                })?;
                Some(self.draft_card(draft, cx))
            }
            RowId::Section(_) | RowId::Part(_) | RowId::More(_) => None,
        }
    }

    fn draft_card(&self, draft: &DraftRow, cx: &App) -> Card {
        let muted = cx.theme().muted_foreground;
        let mut card = Card::new(draft.title().into());
        card.fact(Lucide::SquarePen, muted, "Draft");
        let workspaces = self.workspaces.read(cx);
        let branch = (draft.workspace).and_then(|ix| workspaces.get(ix).branch.as_ref());
        let projects = self.projects_of(draft.kind, draft.workspace, &draft.added, cx);
        card.place(&projects, branch, muted);
        let machines = self.machines.read(cx);
        if let Some(tag) = Self::tag_of(machines, &draft.cwd.machine, cx) {
            card.fact(tag.icon.lucide(), muted, tag.spoken());
        }
        card.runtime(draft.runtime, muted, cx);
        card
    }

    fn session_card(&self, row: &Row, cx: &App) -> Card {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let clock = Clock::now();
        let mut card = Card::new(row.title().into());
        self.state_facts(&mut card, row, clock, cx);
        self.under_facts(&mut card, row, cx);
        if row.pinned.is_some() {
            card.fact(Lucide::Pin, muted, "Pinned");
        }
        let workspaces = self.workspaces.read(cx);
        let projects = self.row_projects(row, cx);
        let branch = (row.own_project()).and_then(|ix| workspaces.get(ix).branch.as_ref());
        card.place(&projects, branch, muted);
        if let Some(mark) = self.row_pr(row, cx) {
            let (state, icon, color) = state_shown(mark.state, theme);
            let note = Standing::of(Some(mark), None).note;
            let mut text = format!("#{} · {state}", mark.id.number);
            if let Some((note, ..)) = note.map(|note| note_shown(note, theme)) {
                text = format!("{text} · {note}");
            }
            card.fact(icon, color, text);
        }
        if let Some((icon, spoken)) = self.machine_words(row, cx) {
            card.fact(icon.lucide(), muted, spoken);
        }
        card.runtime(row.runtime, muted, cx);
        if let Some(lead) = self.list.lead_left_out(&row.id) {
            card.fact(LEAD_ICON, muted, format!("From {}", lead.display_title()));
        } else if let Some(origin) = self.list.origin(row) {
            let label = origin_label(&origin, self.machines.read(cx));
            card.fact(Lucide::Plug, muted, format!("Started {label}"));
        } else if let Some(client) = self.list.client(row) {
            card.fact(Lucide::Plug, muted, format!("Started by {client}"));
        }
        card
    }

    /// Its own state with its clock, what it waits for, and when it wakes.
    fn state_facts(&self, card: &mut Card, row: &Row, clock: Clock, cx: &App) {
        let theme = cx.theme();
        let ran = |word: &str, since: Option<TurnInstant>| {
            let ran = since.and_then(|since| clock.ran(since));
            ran.map_or_else(|| word.to_owned(), |ran| format!("{word} {ran}"))
        };
        let ago = |word: &str| match row.updated {
            None => word.to_owned(),
            Some(updated) => format!("{word} {}", time::ago(clock.now - updated)),
        };
        let status = if row.is_started() {
            row.status_for_starter()
        } else {
            row.status()
        }
        .filter(|status| *status != Status::Watching || Self::shows_pr(row));
        match status {
            Some(status) => {
                let (icon, color) = status_icon(status, theme);
                let word = status.word();
                let types = row.bot.is_some() && self.list.bot_does(row) == BotDoes::Types;
                let text = match status {
                    Status::Working(_) if types => "Typing".to_owned(),
                    Status::Working(since) | Status::NeedsYou(since) => ran(&word, since),
                    Status::Background => "Waiting on background work".to_owned(),
                    Status::Watching => "Watching a pull request".to_owned(),
                    Status::Asking => match self.asked(row) {
                        Some(starter) => format!("Asks {starter}"),
                        None => "Asks the session that started it".to_owned(),
                    },
                    Status::Done if row.bot.is_some() => ago(UNREAD),
                    Status::Done | Status::Failed => ago(&word),
                    Status::CantRestore => {
                        "Can't restore: its runtime lost the conversation".to_owned()
                    }
                    Status::Queued(_) | Status::Ended(_) => word.to_string(),
                };
                card.fact(icon, color, text);
            }
            None => card.fact(Lucide::Clock, theme.muted_foreground, ago("Active")),
        }
        // Its row's dot says so whatever it does.
        if row.bot.is_some() && row.ended == Ended::Done && row.status() != Some(Status::Done) {
            card.fact(Lucide::CircleCheck, theme.blue, UNREAD);
        }
        if let Some(wakes) = clock.wakes(row) {
            card.fact(Lucide::AlarmClock, theme.blue, format!("Wakes in {wakes}"));
        }
    }

    /// What waits for the user, and what the sessions under it do.
    fn under_facts(&self, card: &mut Card, row: &Row, cx: &App) {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (needs, warning) = status_icon(Status::NeedsYou(None), theme);
        let (failed, danger) = status_icon(Status::Failed, theme);
        let tree = self.list.lead_tree(&row.id);
        let under = tree.iter().flat_map(|tree| &tree.asks);
        let asks: Vec<(&Row, &InputRequest)> = (row.asks.iter().map(|ask| (row, ask)))
            .chain(under.filter_map(|line| {
                let asker = self.list.row_at(line.row);
                Some((asker, asker.asks.get(line.ask)?))
            }))
            .collect();
        for (asker, ask) in asks.iter().take(ASKS) {
            card.fact(needs, warning, question(&self.list, asker, ask));
        }
        if asks.len() > ASKS {
            card.fact(needs, warning, format!("{} more", asks.len() - ASKS));
        }
        let Some(ix) = self.list.lead_ix(&row.id) else {
            let under = (self.list.agent_counts(&row.id))
                .and_then(|counts| Under::in_agents(counts, row.status(), theme));
            if let Some(under) = under {
                card.fact(under.icon, under.color, under.label);
            }
            return;
        };
        let prs = self.prs.read(cx);
        let summary = self.list.linked_lead_summary(ix, |id| prs.of(id));
        if summary.lost > 0 {
            let (icon, color) = status_icon(Status::CantRestore, theme);
            card.fact(icon, color, format!("{} can't restore", summary.lost));
        }
        if summary.working > 0 {
            let (icon, color) = status_icon(Status::Working(None), theme);
            card.fact(icon, color, format!("{} working", summary.working));
        }
        let yours = self.list.failed_for_user(row);
        let handled = summary.failed.saturating_sub(yours);
        if handled > 0 {
            card.fact(failed, muted, format!("{handled} failed"));
        }
        if yours > 0 {
            card.fact(failed, danger, format!("{yours} failed on your prompt"));
        }
        if summary.total > 0 {
            let merged = Progress::Merged {
                merged: summary.merged,
                of: summary.total,
            };
            let text = match summary.failing {
                0 => merged.label(),
                failing => format!("{}, {failing} failing", merged.label()),
            };
            card.fact(Lucide::GitPullRequest, muted, text);
        }
    }
}
