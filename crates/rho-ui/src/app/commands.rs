//! App commands, dispatched on the main window rather than the palette's field.

use std::cell::Cell;

use gpui_kit::component::{
    command::{Command, CommandItem, CommandState},
    dialog::DialogEntrance,
    h_flex,
    kbd::Kbd,
    WindowExt as _,
};
use gpui_kit::{Action, App, AppContext as _, ParentElement as _, Styled as _, Window};

use super::{Pane, RhoApp};
use crate::{
    FilterSessions, FindInTranscript, FocusPrompt, GoBack, NewLead, NewSession, OpenSettings,
    SearchSessions, ToggleRightPanel, ToggleSidebar,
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

    pub(super) fn show_commands(&self, window: &mut Window, cx: &mut App) {
        if window.has_active_dialog(cx) {
            return;
        }
        let mut commands: Vec<(&str, &'static dyn Action)> = vec![
            ("New session", &NewSession),
            ("New lead", &NewLead),
            ("Filter sessions", &FilterSessions),
            ("Search sessions", &SearchSessions),
        ];
        if self.has_back(cx) {
            commands.push(("Back", &GoBack));
        }
        if self.limits.is_none() && matches!(self.pane, Pane::Session(_)) {
            commands.push(("Find in transcript", &FindInTranscript));
        }
        if self.has_prompt(cx) {
            commands.push(("Focus prompt", &FocusPrompt));
        }
        commands.push(("Toggle sidebar", &ToggleSidebar));
        if self.limits.is_none() {
            commands.push(("Toggle right panel", &ToggleRightPanel));
        }
        commands.push(("Settings", &OpenSettings));
        let root = self.focus_handle.clone();
        let state = cx.new(|cx| CommandState::new(window, cx));
        let first = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                state.update(cx, |state, cx| state.focus(window, cx));
            }
            let state = state.clone();
            let root = root.clone();
            let commands = commands.clone();
            dialog
                .entrance(DialogEntrance::Fade)
                .p_0()
                .content(move |content, _, _| {
                    // Kit's item.action dispatches before the dialog closes, with
                    // the palette's key context rather than the app's.
                    let items =
                        commands.iter().map(|&(label, action)| {
                            CommandItem::new().label(label).child(move |window, _| {
                                h_flex().w_full().justify_between().child(label).children(
                                    Kbd::binding_for_action(action, Some("RhoApp"), window),
                                )
                            })
                        });
                    let root = root.clone();
                    let palette = Command::new(&state)
                        .bordered(false)
                        .placeholder("Search commands")
                        .max_h(gpui_kit::rems(21.))
                        .items(items);
                    let commands = commands.clone();
                    content.child(palette.on_confirm(move |index, window, cx| {
                        window.close_dialog(cx);
                        root.dispatch_action(commands[index.row].1, window, cx);
                    }))
                })
        });
    }
}
