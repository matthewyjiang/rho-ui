//! Agents searches the sidebar's loaded family, independently of its own
//! filter and of which cards the board has drawn.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::AppContext as _;

use super::*;

pub(super) struct Search {
    pub(super) input: Entity<InputState>,
    _events: Subscription,
    query: String,
    /// Searching uses a scroll handle of its own, so an empty result can't
    /// clamp the unfiltered rows to the top.
    before: Option<InView<RowId>>,
}

impl Search {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, AgentsSurface>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let events = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_for(input.read(cx).value().trim().to_lowercase());
                cx.notify();
            }
        });
        Self {
            input,
            _events: events,
            query: String::new(),
            before: None,
        }
    }
}

impl AgentsSurface {
    fn search_for(&mut self, query: String) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.query == query {
            return;
        }
        self.cursor.clear();
        let started = search.query.is_empty();
        search.query = query;
        if started {
            search.before = Some(std::mem::take(&mut self.scroll));
        } else if let Some(before) = search.before.take_if(|_| search.query.is_empty()) {
            self.scroll = before;
        } else {
            self.scroll.scroll_to_top();
        }
    }

    /// Shows the agents in `layout`, from its top.
    pub(super) fn show_as(&mut self, layout: Layout) {
        self.layout = layout;
        self.scroll = InView::default();
        if let Some(search) = &mut self.search {
            search.before = None;
        }
    }

    pub(super) fn clear_search(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if search.input.read(cx).value().is_empty() {
            return false;
        }
        // From the results, return focus to the field so the list doesn't
        // reveal its first row over the position we just restored.
        search.input.update(cx, |input, cx| {
            input.clean(window, cx);
            input.focus(window, cx);
        });
        true
    }

    pub(super) fn query(&self) -> &str {
        self.search.as_ref().map_or("", |search| &search.query)
    }

    pub(super) fn filtering(&self) -> bool {
        self.filters.active() || !self.query().is_empty()
    }

    pub(super) fn contains(&self, text: &str) -> bool {
        self.query().is_empty() || text.to_lowercase().contains(self.query())
    }

    pub(super) fn matches(&self, row: &Row, rollup: Rollup, cx: &App) -> bool {
        self.query().is_empty()
            || self.contains(&row.display_title())
            || self.contains(&sidebar::rollup_text(rollup, cx.theme()).label)
            || (matches!(row.status(), Some(Status::NeedsYou(_)))
                && row.asks.iter().any(|ask| {
                    self.contains(&sidebar::question(self.sidebar.read(cx).list(), row, ask))
                }))
            || row
                .runtime
                .and_then(rho_ui_core::Runtime::external)
                .is_some_and(|runtime| self.contains(&crate::previews::label(runtime, cx)))
    }
}
