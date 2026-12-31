//! A row number is only meaningful after finding the typed target on the current page.
use crate::session::{History, Open};
use nsh_core::prelude::*;
use rho_ui_core::chat::SearchLocation;

#[derive(Clone, Copy)]
pub(crate) struct Search {
    state: Signal<Option<Step>>,
    list: ElementRef,
    viewport: Signal<Points>,
}

#[derive(Clone, PartialEq)]
enum Step {
    Find(SearchLocation),
    Measure { index: u32, entry: u32 },
}

impl Search {
    pub(crate) fn new(
        open: Open,
        list: ElementRef,
        viewport: Signal<Points>,
        details: bool,
    ) -> Self {
        let owner = Owner::current();
        let search = Self {
            state: signal(None),
            list,
            viewport,
        };
        if !details {
            provide_context(search);
            effect(move || {
                if let Some(Step::Find(target)) = search.state.get() {
                    search.advance(open, &target, owner);
                }
            });
        }
        search
    }

    pub(super) fn find(self, target: SearchLocation) {
        self.state.set(Some(Step::Find(target)));
    }

    pub(crate) fn cancel(self) {
        self.state.set(None);
    }

    fn advance(self, open: Open, target: &SearchLocation, owner: Owner) {
        let (machine, session) = open.target.get();
        let (found, earlier) = open.timeline.with(|t| {
            let Some(t) = t else { return (None, false) };
            let Some(chat) = &t.bot_chat else {
                return (None, false);
            };
            (
                open.client
                    .get()
                    .chat_original(&machine, &session, &chat.rows, target),
                t.earlier.is_some(),
            )
        });
        if let Some((index, entry)) = found {
            self.state.set(Some(Step::Measure { index, entry }));
            self.list
                .scroll_to_index(index, percentage(0.5), px(0.), !reduce_motion());
        } else if !earlier || open.detached.get() || open.history.get() == History::Failed {
            self.cancel();
        } else if open.history.get() == History::Ready {
            owner.run(|| untracked(|| open.earlier()));
        }
    }

    pub(super) fn mounted(self, entry: u32, anchor: ElementRef) {
        effect(move || {
            let Some(Step::Measure {
                index,
                entry: wanted,
            }) = self.state.get()
            else {
                return;
            };
            if wanted != entry {
                return;
            }
            spawn(async move {
                let bounds = anchor.measure().await;
                if self.state.get_untracked() != Some(Step::Measure { index, entry }) {
                    return;
                }
                self.cancel();
                if bounds.is_some_and(|b| b.frame.size.height > self.viewport.get_untracked()) {
                    self.list
                        .scroll_to_index(index, percentage(0.), px(0.), !reduce_motion());
                }
            });
        });
    }
}
