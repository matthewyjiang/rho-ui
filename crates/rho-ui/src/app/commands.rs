//! App commands, dispatched on the main window rather than the palette's field.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    command::{Command, CommandItem, CommandState},
    dialog::DialogEntrance,
    h_flex,
    kbd::Kbd,
    WindowExt as _,
};
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, ParentElement as _, Styled as _, Window,
};

use super::{Pane, RhoApp};
use crate::draft::DraftView;
use crate::machines::MachineId;
use crate::right_panel::{OpenSurface, Surface};
use crate::settings::Settings;
use crate::title_bar::ProjectCard;
use crate::{
    FilterSessions, FindInTranscript, FocusPrompt, GoBack, NewLead, NewSession, NextTurn,
    OpenSettings, PreviousTurn, SearchSessions, ShowProject, ToggleRightPanel, ToggleSidebar,
};

impl RhoApp {
    pub(super) fn has_prompt(&self, cx: &App) -> bool {
        self.limits.is_none()
            && match &self.pane {
                Pane::Draft(view) => {
                    let draft = view.read(cx);
                    draft.has_prompt() && self.shows_draft(draft, cx)
                }
                Pane::Session(view) => view.read(cx).has_prompt(),
                Pane::Empty => false,
            }
    }

    /// Whether `draft`'s page shows, rather than the setup of its machine.
    fn shows_draft(&self, draft: &DraftView, cx: &App) -> bool {
        let onboarding = self.onboarding.read(cx);
        onboarding.journey(&draft.cwd().machine).is_none()
    }

    /// The card of the pane's projects, if its title bar names any, even
    /// where the limits or a machine's setup show in the pane's place.
    pub(super) fn pane_card(&self, cx: &App) -> Option<Entity<ProjectCard>> {
        match &self.pane {
            Pane::Draft(view) => view.read(cx).project_card(cx).cloned(),
            Pane::Session(view) => view.read(cx).project_card(cx).cloned(),
            Pane::Empty => None,
        }
    }

    /// Whether the pane shows, with nothing in its place.
    fn shows_pane(&self, cx: &App) -> bool {
        // The setup of the only machine there is covers the whole window.
        let window_set_up = !cx.global::<Settings>().machines.is_empty()
            || self
                .onboarding
                .read(cx)
                .journey(&MachineId::local())
                .is_none();
        self.limits.is_none()
            && window_set_up
            && match &self.pane {
                Pane::Draft(view) => self.shows_draft(view.read(cx), cx),
                Pane::Session(_) | Pane::Empty => true,
            }
    }

    /// Puts the pane's card away while something shows in the pane's place,
    /// so it doesn't come back with it.
    pub(super) fn put_covered_card_away(&self, cx: &mut Context<'_, Self>) {
        if self.shows_pane(cx) {
            return;
        }
        if let Some(card) = self.pane_card(cx) {
            card.update(cx, |card, _| card.undrawn());
        }
    }

    /// Opens the card of the title bar's projects for the keyboard, or
    /// closes it.
    pub(super) fn show_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        if let Some(card) = self.pane_card(cx).filter(|_| self.shows_pane(cx)) {
            self.uncover(window, cx);
            card.update(cx, |card, cx| card.toggle(window, cx));
        }
    }

    /// Opens `surface` in the right panel, shown if it was hidden, for the
    /// session on screen.
    pub(super) fn open_surface(
        &self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.reveal_panel(window, cx);
        self.panel
            .update(cx, |panel, cx| panel.pick(surface, window, cx));
    }

    pub(super) fn show_commands(&self, window: &mut Window, cx: &mut App) {
        if window.has_active_dialog(cx) {
            return;
        }
        let mut commands: Vec<(&'static str, Box<dyn Action>)> = vec![
            ("New session", Box::new(NewSession)),
            ("New lead", Box::new(NewLead)),
            ("Filter sessions", Box::new(FilterSessions)),
            ("Search conversations", Box::new(SearchSessions)),
        ];
        if self.has_back(cx) {
            commands.push(("Back", Box::new(GoBack)));
        }
        if self.limits.is_none() && matches!(self.pane, Pane::Session(_)) {
            commands.push(("Find in transcript", Box::new(FindInTranscript)));
            commands.push(("Previous turn", Box::new(PreviousTurn)));
            commands.push(("Next turn", Box::new(NextTurn)));
        }
        if self.shows_pane(cx) && self.pane_card(cx).is_some() {
            commands.push(("Show project", Box::new(ShowProject)));
        }
        if self.has_prompt(cx) {
            commands.push(("Focus prompt", Box::new(FocusPrompt)));
        }
        commands.push(("Toggle sidebar", Box::new(ToggleSidebar)));
        if self.limits.is_none() {
            commands.push(("Toggle right panel", Box::new(ToggleRightPanel)));
            for surface in self.panel.read(cx).tools(cx) {
                commands.push((surface.label(), Box::new(OpenSurface(surface))));
            }
        }
        commands.push(("Settings", Box::new(OpenSettings)));
        let commands: Rc<[_]> = commands.into();
        let root = self.focus_handle.clone();
        let state = cx.new(|cx| CommandState::new(window, cx));
        let first = Cell::new(true);
        crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
            if first.replace(false) {
                state.update(cx, |state, cx| state.focus(window, cx));
            }
            let state = state.clone();
            let root = root.clone();
            let commands = Rc::clone(&commands);
            dialog
                .entrance(DialogEntrance::Fade)
                .p_0()
                .content(move |content, _, _| {
                    // Kit's item.action dispatches before the dialog closes, with
                    // the palette's key context rather than the app's.
                    let items = commands.iter().map(|(label, action)| {
                        let (label, action) = (*label, action.boxed_clone());
                        CommandItem::new().label(label).child(move |window, _| {
                            let key = ["RhoApp", "SessionView"].into_iter().find_map(|context| {
                                Kbd::binding_for_action(action.as_ref(), Some(context), window)
                            });
                            h_flex()
                                .w_full()
                                .justify_between()
                                .child(label)
                                .children(key)
                        })
                    });
                    let root = root.clone();
                    let palette = Command::new(&state)
                        .bordered(false)
                        .placeholder("Search commands")
                        .max_h(gpui_kit::rems(21.))
                        .items(items);
                    let commands = Rc::clone(&commands);
                    content.child(palette.on_confirm(move |index, window, cx| {
                        window.close_dialog(cx);
                        root.dispatch_action(commands[index.row].1.as_ref(), window, cx);
                    }))
                })
        });
    }
}
