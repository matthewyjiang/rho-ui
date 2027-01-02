//! An agent's row, in the list and in the board's cards: the icon of how it
//! stands, its whole name, what it does under that, and its pull request's
//! number at the right.

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{list::ListItem, StyledExt};
use gpui_kit::Hsla;
use rho_ui_core::PullRequestState;

use super::super::parts::{name, question_text, row, under, SIGN};
use super::*;
use crate::design::{space, INLINE};
use crate::pr_mark::{note_shown, state_shown};
use crate::session_list::{Check, Note};

/// How a row's name reads: a piece of work's is its title.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Name {
    Title,
    Plain,
}

/// What a row leaves to what is around it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// A row of the list.
    List,
    /// A row of the list for what has agents of its own: an orchestrator,
    /// whose workers' rows say what they do, or a lead.
    Team,
    /// A row in a card, whose column says that it waits on the person.
    Card,
}

impl Agent {
    /// Whether what it does itself has to be seen, also where its agents'
    /// rows stand for it.
    pub(super) fn presses(&self) -> bool {
        matches!(
            self.status,
            Some(Status::NeedsYou(_) | Status::CantRestore | Status::Failed)
        )
    }

    /// The icon that leads its row. A card's says what it does; the list,
    /// which says that in words, shows its pull request, as does what is
    /// finished.
    fn sign(&self, text: &sidebar::RollupText, place: Place, cx: &App) -> (Lucide, Hsla) {
        let theme = cx.theme();
        if place == Place::Team {
            return (sidebar::LEAD_ICON, theme.muted_foreground);
        }
        let pr = self.pr.as_ref().map(|pr| pr.state);
        let pr = pr
            .filter(|state| *state != PullRequestState::Unknown)
            .map(|state| {
                let (_, icon, color) = state_shown(state, theme);
                (icon, color)
            });
        let says = text.says.as_ref();
        let does = says
            .and_then(|(_, icon, color)| Some(((*icon)?, *color)))
            .or_else(|| text.under.as_ref().map(|under| (under.icon, under.color)));
        let shown = if place == Place::Card && self.stage != Stage::Finished {
            does.or(pr)
        } else {
            pr.or(does)
        };
        shown.unwrap_or_else(|| {
            let rests = match self.rollup.says {
                Some(_) => Lucide::Check,
                // Only a bot's channel at rest says nothing.
                None => Lucide::MessageSquare,
            };
            (rests, theme.muted_foreground)
        })
    }

    /// What stands under its name: how far its work got, what it does, that
    /// its checks fail meanwhile, and what waits under it. Nothing when it
    /// is finished, but for a workstream's progress.
    fn line(&self, text: sidebar::RollupText, place: Place, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let progress = match self.rollup.progress {
            Some(progress @ (Progress::Merged { .. } | Progress::NoWorkers)) => {
                Some(progress.label())
            }
            Some(Progress::Pr(_)) | None => None,
        };
        // Its workers' rows say how each of them stands.
        let over_workers =
            place == Place::Team && matches!(self.rollup.progress, Some(Progress::Merged { .. }));
        let quiet = match place {
            Place::List => false,
            Place::Team => over_workers && !self.presses(),
            Place::Card => matches!(self.status, Some(Status::NeedsYou(_))),
        };
        let quiet = quiet || self.stage == Stage::Finished;
        let fails = matches!(self.rollup.says, Some(Says::Status(_)))
            && self.rollup.check == Some(Check::Failing)
            && progress.is_none();
        let fails = fails.then(|| {
            let (words, _, color) = note_shown(Note::Checks(Check::Failing), theme);
            (words.into(), color)
        });
        let waits = text.under.filter(|_| !quiet && !over_workers);
        let (icon, words) = match waits {
            Some(waits) => match waits.words {
                Some(words) => (None, Some((words, waits.color))),
                None => (Some((waits.icon, waits.color)), None),
            },
            None => (None, None),
        };
        let does = text.says.map(|(word, _, color)| (word, color));
        let said = does.into_iter().chain(fails).chain(words);
        let parts: Vec<(SharedString, Hsla)> = progress
            .map(|progress| (progress.into(), theme.muted_foreground))
            .into_iter()
            .chain(said.filter(|_| !quiet))
            .collect();
        if parts.is_empty() {
            return None;
        }
        let parts = parts.into_iter().enumerate().flat_map(|(ix, part)| {
            let (words, color) = part;
            let dot = (ix > 0).then(|| div().child("·"));
            dot.into_iter()
                .chain([div().min_w_0().text_color(color).child(words)])
        });
        let icon = icon.map(|(icon, color)| Icon::new(icon).xsmall().text_color(color));
        Some(under(cx).children(parts).children(icon).into_any_element())
    }
}

impl AgentsSurface {
    /// `agent`'s row. Far from what shows, it only keeps the room it last
    /// took, as a search can uncover hundreds.
    pub(super) fn agent_row(
        &self,
        agent: Agent,
        called: Name,
        place: Place,
        cx: &Context<'_, Self>,
    ) -> Item {
        let id = RowId::Session(agent.id.clone());
        let title = agent.title.clone();
        let Some(height) = self.scroll.far(&id) else {
            return Item::row(id, title, self.render_agent(&agent, called, place, cx));
        };
        let render = cx.processor(move |this, (), _, cx| {
            this.render_agent(&agent, called, place, cx)
                .into_any_element()
        });
        let row = crate::decoded::near(move |window, cx| render((), window, cx))
            .w_full()
            .h(height);
        Item::row(id, title, row)
    }

    /// `agent`'s row, which opens it. The number in it opens its pull
    /// request.
    fn render_agent(
        &self,
        agent: &Agent,
        called: Name,
        place: Place,
        cx: &Context<'_, Self>,
    ) -> ListItem {
        let row_id = item_id(&agent.id);
        let text = sidebar::rollup_text(agent.rollup, cx.theme());
        let (icon, color) = agent.sign(&text, place, cx);
        let sign = Icon::new(icon).with_size(SIGN).text_color(color);
        let label = SharedString::from(text.label.clone());
        let sign = div()
            .id(SharedString::from(format!("{row_id}-rollup")))
            .test_support()
            .when(!label.is_empty(), |sign| sign.aria_label(label))
            .child(sign)
            .into_any_element();
        let mut lines = vec![name(&row_id, agent.title.clone())
            .when(called == Name::Title, StyledExt::font_semibold)
            .into_any_element()];
        if place == Place::Card {
            let asks = agent.asks.iter().enumerate();
            lines.extend(asks.map(|(ix, ask)| {
                question_text(format!("{row_id}-ask-{ix}").into(), ask.clone()).into_any_element()
            }));
        }
        lines.extend(agent.line(text, place, cx));
        let runtime = logos::runtime_mark(&row_id, agent.runtime, Size::XSmall, cx);
        let end = runtime.map(IntoElement::into_any_element).into_iter();
        let end = end.chain(self.pr_number(agent, &row_id, cx)).collect();
        let row = row(&row_id, agent.title.clone(), sign, lines, end, cx).w_full();
        opens(row, &agent.id, cx)
    }

    /// The number of `agent`'s pull request, which opens it; Tab goes to it
    /// from the row the keyboard is at.
    fn pr_number(
        &self,
        agent: &Agent,
        row_id: &SharedString,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let Some(progress @ Progress::Pr(_)) = agent.rollup.progress else {
            return None;
        };
        let here = self.cursor.at() == Some(&RowId::Session(agent.id.clone()));
        let label = progress.label();
        let (id, pr) = (agent.id.clone(), agent.pr.as_ref()?.id.clone());
        let number = Button::new(SharedString::from(format!("{row_id}-pr")))
            .ghost()
            .with_size(INLINE)
            // Its padding hangs outside the row's own.
            .mr(-space::PART)
            .text_color(cx.theme().muted_foreground)
            .accessibility_label(format!("Open {label}"))
            .label(label)
            .tab_stop(here)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                // The row under it opens the session.
                cx.stop_propagation();
                this.open_pull_request(&id, &pr, cx);
            }));
        Some(number.into_any_element())
    }
}

/// `row`, a click on which opens session `id`.
pub(super) fn opens(row: ListItem, id: &SessionKey, cx: &Context<'_, AgentsSurface>) -> ListItem {
    let id = id.clone();
    row.on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)))
}

/// The element ID of session `id`'s row.
pub(super) fn item_id(id: &SessionKey) -> SharedString {
    format!("agents-item-{id}").into()
}
