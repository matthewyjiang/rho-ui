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
    Action, App, AppContext as _, Context, Entity, ParentElement as _, SharedString, Styled as _,
    Window,
};

use super::{Pane, RhoApp};
use crate::composer::Quotes as _;
use crate::panels::Panels;
use crate::right_panel::{OpenPanel, OpenSurface, PanelLayout, Surface};
use crate::session_view::SessionView;
use crate::title_bar::ProjectCard;
use crate::{
    FilterSessions, FindInTranscript, FocusPrompt, GoBack, NewLead, NewSession, NextNeedsYou,
    NextTurn, OpenSettings, PreviousTurn, SearchSessions, ShowProject, ToggleRightPanel,
    ToggleSidebar,
};

impl RhoApp {
    pub(super) fn has_prompt(&self, cx: &App) -> bool {
        self.limits.is_none()
            && match &self.pane {
                Pane::Draft(view) => {
                    let draft = view.read(cx);
                    draft.has_prompt()
                        && self
                            .onboarding
                            .read(cx)
                            .journey(&draft.cwd().machine)
                            .is_none()
                }
                Pane::Session(view) => view.read(cx).has_prompt(),
                Pane::Empty => false,
            }
    }

    /// The view on screen whose message box offers what is selected.
    fn offering(&self, cx: &App) -> Option<Entity<SessionView>> {
        let session = match &self.pane {
            Pane::Session(view) => Some(view.clone()),
            Pane::Draft(_) | Pane::Empty => None,
        };
        let panel = self.panel.read(cx);
        let side_chat = panel.side_chat().filter(|_| PanelLayout::get(cx));
        let mut views = side_chat.into_iter().chain(session);
        views.find(|view| {
            let composer = view.read(cx).composer(cx);
            composer.is_some_and(|composer| composer.read(cx).has_offer())
        })
    }

    /// Adds what is selected to the message whose box offers it, brought in
    /// sight.
    pub(super) fn add_to_prompt(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(view) = self.offering(cx) else {
            return cx.propagate();
        };
        if self.panel.read(cx).side_chat().as_ref() != Some(&view) {
            self.uncover(window, cx);
        }
        if let Some(composer) = view.read(cx).composer(cx) {
            crate::composer::add_to_prompt(&composer, window, cx);
        }
    }

    /// Opens the card of the title bar's projects for the keyboard, or
    /// closes it.
    pub(super) fn show_project(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        if let Some(card) = ProjectCard::on_screen(cx) {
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

    /// Opens the user's panel `name` as [`Self::open_surface`] does a surface.
    pub(super) fn open_panel(&self, name: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.reveal_panel(window, cx);
        self.panel
            .update(cx, |panel, cx| panel.pick_panel(name, window, cx));
    }

    pub(super) fn show_commands(&self, window: &mut Window, cx: &mut App) {
        if window.has_active_dialog(cx) {
            return;
        }
        let mut commands: Vec<(&'static str, Box<dyn Action>)> = vec![
            ("New session", Box::new(NewSession)),
            ("New lead", Box::new(NewLead)),
            ("New bot", Box::new(crate::NewBot)),
            ("Add a project…", Box::new(crate::keys::AddProject)),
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
            commands.push(("Next that needs you", Box::new(NextNeedsYou)));
        }
        if ProjectCard::on_screen(cx).is_some() {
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
        let mut panels = Vec::new();
        if self.limits.is_none() && matches!(self.pane, Pane::Session(_)) {
            panels = Panels::all(cx);
        }
        let panels = panels.iter().map(|panel| {
            let panel = panel.read(cx);
            let open: Box<dyn Action> = Box::new(OpenPanel(panel.name().to_owned().into()));
            (panel.title(), open)
        });
        let own = commands
            .into_iter()
            .map(|(label, action)| (label.into(), action));
        let commands: Rc<[(SharedString, Box<dyn Action>)]> = own.chain(panels).collect();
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
            let dialog = dialog.entrance(DialogEntrance::Fade).p_0();
            crate::confirm::holding(dialog, move || {
                // Kit's item.action dispatches before the dialog closes, with
                // the palette's key context rather than the app's.
                let items = commands.iter().map(|(label, action)| {
                    let (label, action) = (label.clone(), action.boxed_clone());
                    CommandItem::new()
                        .label(label.clone())
                        .child(move |window, _| {
                            let key = ["RhoApp", "SessionView"].into_iter().find_map(|context| {
                                Kbd::binding_for_action(action.as_ref(), Some(context), window)
                            });
                            h_flex()
                                .w_full()
                                .justify_between()
                                .child(label.clone())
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
                palette.on_confirm(move |index, window, cx| {
                    window.close_dialog(cx);
                    root.dispatch_action(commands[index.row].1.as_ref(), window, cx);
                })
            })
        });
    }
}
