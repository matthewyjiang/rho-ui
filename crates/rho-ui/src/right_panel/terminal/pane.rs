//! A pane of a [`super::TerminalTab`]: its shell's terminal, or what is there
//! without one ([`PaneShell`]).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader},
    h_flex,
    scroll::Scrollbar,
    v_flex, ActiveTheme as _, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, Context, Entity, EntityId, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use rho_ui_core::ShellError;

use super::{
    program::{self, TERM},
    scrollback::{in_gutter, GUTTER},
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
        before: Option<LastScreen>,
    },
    /// It ran, then stopped other than by exiting.
    Stopped(LastScreen),
    /// Why it couldn't start.
    Refused(SharedString),
}

/// What a shell that stopped leaves.
struct LastScreen {
    view: Entity<TerminalView>,
    /// Why it stopped. The line over the screen keeps the height this takes,
    /// so the screen stays where it is whatever `why` says next.
    stopped: SharedString,
    /// What the line says: `stopped`, or why the last Restart failed.
    why: SharedString,
    /// Where a `why` that takes more than that height is scrolled to.
    scroll: ScrollHandle,
}

impl LastScreen {
    /// `view`'s, as its shell stopped for the reason `why`.
    fn new(view: Entity<TerminalView>, why: SharedString) -> Self {
        Self {
            view,
            stopped: why.clone(),
            why,
            scroll: ScrollHandle::new(),
        }
    }

    /// The same screen, once Restart failed for the reason `why`.
    fn restart_failed(self, why: SharedString) -> Self {
        Self {
            why,
            scroll: ScrollHandle::new(),
            ..self
        }
    }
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
            PaneShell::Running { view, .. } | PaneShell::Stopped(LastScreen { view, .. }) => {
                Some(view)
            }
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
                    PaneShell::Stopped(before) => Some(before),
                    _ => None,
                };
                PaneShell::Running { view, before }
            }
            (Err(why), PaneShell::Stopped(last)) => PaneShell::Stopped(last.restart_failed(why)),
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
        self.shell = match (before.take(), error) {
            (Some(before), _) => PaneShell::Stopped(before.restart_failed(why)),
            (None, ShellError::NotStarted(_)) => PaneShell::Refused(why),
            (None, ShellError::Stopped(_)) => {
                running.update(cx, TerminalView::stop);
                PaneShell::Stopped(LastScreen::new(running.clone(), why))
            }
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

/// Why the shell stopped, or couldn't start again, with a button to start
/// another, over the `last` screen it left. Tab goes from the screen to the
/// button, as no shell takes it.
fn stopped(
    last: &LastScreen,
    focus: &FocusHandle,
    window: &Window,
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
                .gap(space::GROUP)
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(div().pr(GUTTER).invisible().child(last.stopped.clone()))
                        .child(
                            div()
                                .id("terminal-stopped-why")
                                .absolute()
                                .inset_0()
                                .pr(GUTTER)
                                .overflow_y_scroll()
                                .track_scroll(&last.scroll)
                                .child(last.why.clone()),
                        )
                        .child(
                            in_gutter(Scrollbar::vertical(&last.scroll), window)
                                // Kit's least, 48 px, would fill a line or two.
                                .styles(|styles| {
                                    styles.thumb(|thumb| thumb.min_length(window.rem_size() * 0.75))
                                }),
                        ),
                )
                .child(div().flex_shrink_0().child(restart(cx).track_focus(focus))),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(last.view.clone()),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.start_if_new(cx);
        match &self.shell {
            // In a box of its own: when a view draws only another view, and
            // that one moves in the element tree as its clip changes, GPUI
            // Fast can panic ("invalid SlotMap key used").
            PaneShell::Running { view: terminal, .. } => {
                div().size_full().child(terminal.clone()).into_any_element()
            }
            PaneShell::Stopped(last) => stopped(last, &self.restart, window, cx),
            PaneShell::Refused(why) => refused(why.clone(), cx),
            PaneShell::New => div().into_any_element(),
        }
    }
}
