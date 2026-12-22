//! A pane of a [`super::TerminalTab`]: its shell's terminal, or what is there
//! without one ([`PaneShell`]).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader},
    h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, Context, Entity, EntityId, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window,
};
use rho_ui_core::ShellError;

use super::{
    program::{self, TERM},
    OpenLink, TerminalView,
};
use crate::{
    design::{space, TOOL},
    folders::NoHost,
    machines::Place,
    workspaces::Workspaces,
};

/// Emitted when the pane's shell exits, so the tab closes the pane.
pub(super) struct ShellExited;

/// A pane of a [`super::TerminalTab`]: one terminal in its session's folder.
pub(super) struct TerminalPane {
    workspaces: Entity<Workspaces>,
    /// The session's folder, where the shell starts.
    place: Place,
    open_link: OpenLink,
    shell: PaneShell,
    /// The program the terminal runs, as last read: each time the
    /// terminal changes.
    program: Option<SharedString>,
    /// Follows the terminal's changes into `program`.
    follow: Option<Subscription>,
    /// The keyboard focus of its terminal, which a restarted one keeps.
    focus: FocusHandle,
    /// The keyboard focus of a stopped shell's Restart.
    restart: FocusHandle,
}

/// What a pane's shell is doing.
enum PaneShell {
    /// It starts when the pane first shows.
    New,
    Running {
        view: Entity<TerminalView>,
        /// The stopped terminal it was started again from, until it prints:
        /// that one shows again if this one never does.
        before: Option<Entity<TerminalView>>,
    },
    /// It ran, then stopped other than by exiting: its last screen, and why.
    Stopped(Entity<TerminalView>, SharedString),
    /// Why it couldn't start.
    Refused(SharedString),
}

impl EventEmitter<ShellExited> for TerminalPane {}

impl TerminalPane {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
        place: Place,
        open_link: OpenLink,
        cx: &Context<'_, Self>,
    ) -> Self {
        Self {
            workspaces,
            place,
            open_link,
            shell: PaneShell::New,
            program: None,
            follow: None,
            focus: cx.focus_handle(),
            restart: cx.focus_handle(),
        }
    }

    /// The program the terminal runs, if it runs one this can name.
    pub(super) fn program(&self) -> Option<&SharedString> {
        self.program.as_ref()
    }

    /// Reads the program the terminal runs, and redraws if it changed.
    fn follow_program(&mut self, cx: &mut Context<'_, Self>) {
        let program = self.terminal().and_then(|view| view.read(cx).program());
        if program != self.program {
            self.program = program;
            cx.notify();
        }
    }

    /// The terminal, if it started: it stays once its shell stopped.
    pub(super) fn terminal(&self) -> Option<&Entity<TerminalView>> {
        match &self.shell {
            PaneShell::Running { view, .. } | PaneShell::Stopped(view, _) => Some(view),
            PaneShell::New | PaneShell::Refused(_) => None,
        }
    }

    /// Whether its terminal has the keyboard, or a stopped one's Restart.
    pub(super) fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || self.restart.is_focused(window)
    }

    /// Starts the shell if it hasn't been: when the pane shows or takes
    /// the keyboard, not for every pane as the tab opens.
    pub(super) fn start_if_new(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.shell, PaneShell::New) {
            self.start(cx);
        }
    }

    /// Starts the shell, in place of any it had. One that can't start
    /// leaves a stopped one's last screen.
    fn start(&mut self, cx: &mut Context<'_, Self>) {
        let place = &self.place;
        // The first frame sizes it to the panel.
        let grid = (80, 24);
        let shell = match self.workspaces.read(cx).shells(&place.machine) {
            Ok(shells) => Ok(shells.open(&place.path, TERM, grid, program::variables())),
            Err(NoHost::Unconnected) => Err("The session's machine isn't connected.".into()),
            Err(older @ NoHost::Older { .. }) => Err(older.to_string().into()),
        };
        let terminal = shell.and_then(|shell| {
            TerminalView::new(
                shell,
                grid,
                Rc::clone(&self.open_link),
                self.focus.clone(),
                cx,
            )
            .map_err(|why| SharedString::from(format!("Couldn't start: {why}")))
        });
        self.shell = match (terminal, std::mem::replace(&mut self.shell, PaneShell::New)) {
            (Ok(view), last) => {
                self.follow = Some(cx.observe(&view, |pane, view, cx| {
                    if let PaneShell::Running { before, .. } = &mut pane.shell {
                        if view.read(cx).printed {
                            *before = None;
                        }
                    }
                    pane.follow_program(cx);
                }));
                let before = match last {
                    PaneShell::Stopped(before, _) => Some(before),
                    _ => None,
                };
                PaneShell::Running { view, before }
            }
            (Err(why), PaneShell::Stopped(view, _)) => PaneShell::Stopped(view, why),
            (Err(why), _) => PaneShell::Refused(why),
        };
        self.follow_program(cx);
    }

    /// Starts the shell again, and gives it the keyboard.
    fn restart(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.start(cx);
        if matches!(self.shell, PaneShell::Running { .. }) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Follows terminal `view`'s shell ending: [`Self::shell_exited`] when
    /// it exited; when it couldn't start, the pane shows why in its place;
    /// when it stopped another way, as its daemon connection went, its last
    /// screen stays under why. One started again that never printed gives
    /// way to the last screen of the one before it.
    pub(super) fn shell_ended(
        &mut self,
        view: EntityId,
        ended: Result<(), ShellError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Err(error) = ended else {
            self.shell_exited(view, cx);
            return;
        };
        let PaneShell::Running {
            view: running,
            before,
        } = &mut self.shell
        else {
            return;
        };
        if running.entity_id() != view {
            return;
        }
        let why = program::why(&error);
        let last = before.take().or_else(|| match error {
            ShellError::NotStarted(_) => None,
            ShellError::Stopped(_) => {
                running.update(cx, TerminalView::stop);
                Some(running.clone())
            }
        });
        self.shell = match last {
            Some(last) => PaneShell::Stopped(last, why),
            None => PaneShell::Refused(why),
        };
        self.follow_program(cx);
        cx.notify();
    }

    /// Follows terminal `view`'s shell exiting: the pane closes, keeping
    /// the terminal until then so its keyboard goes on to the next pane.
    fn shell_exited(&mut self, view: EntityId, cx: &mut Context<'_, Self>) {
        if self
            .terminal()
            .is_some_and(|terminal| terminal.entity_id() == view)
        {
            cx.emit(ShellExited);
        }
    }
}

/// The button that starts the shell again.
fn restart(cx: &Context<'_, TerminalPane>) -> Button {
    Button::new("terminal-restart")
        .outline()
        .with_size(TOOL)
        .icon(IconName::RotateCw)
        .label("Restart")
        .on_click(cx.listener(|this, _, window, cx| this.restart(window, cx)))
}

/// Why the shell stopped, with a button to start another, over the last
/// screen of the one it had, `terminal`. Tab goes from the screen to the
/// button, as no shell takes it.
fn stopped(
    terminal: &Entity<TerminalView>,
    why: SharedString,
    focus: &FocusHandle,
    cx: &Context<'_, TerminalPane>,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .size_full()
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if this.focus.is_focused(window) && event.keystroke.key == "tab" {
                window.focus(&this.restart, cx);
                cx.stop_propagation();
            }
        }))
        .child(
            h_flex()
                .id("terminal-stopped")
                .test_support()
                .flex_shrink_0()
                .justify_between()
                .gap(space::GROUP)
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .min_w_0()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(why),
                )
                .child(div().flex_shrink_0().child(restart(cx).track_focus(focus))),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(terminal.clone()),
        )
        .into_any_element()
}

/// Why the shell couldn't start, with a button to try again.
fn refused(text: SharedString, cx: &Context<'_, TerminalPane>) -> AnyElement {
    div()
        .id("terminal-error")
        .test_support()
        .size_full()
        .child(
            Empty::new()
                .h_full()
                .header(EmptyHeader::new().description(EmptyDescription::new().child(text)))
                .content(EmptyContent::new().child(restart(cx))),
        )
        .into_any_element()
}

impl Render for TerminalPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.start_if_new(cx);
        match &self.shell {
            PaneShell::Running { view: terminal, .. } => terminal.clone().into_any_element(),
            PaneShell::Stopped(terminal, why) => stopped(terminal, why.clone(), &self.restart, cx),
            PaneShell::Refused(why) => refused(why.clone(), cx),
            PaneShell::New => div().into_any_element(),
        }
    }
}
