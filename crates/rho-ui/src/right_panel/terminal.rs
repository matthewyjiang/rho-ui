//! The Terminal surface: shells in the folder of the session its tab
//! belongs to, on the session's machine. Ghostty's libghostty-vt keeps the
//! screen: it parses what the shell prints and encodes keys the way the
//! program in it asked. rho-ui draws the cells with GPUI.
//!
//! The shell is the user's login shell on the session's machine, under a
//! pseudo-terminal the machine's daemon makes, this machine's included
//! ([`rho_ui_core::Shells::open`] says how it runs).
//!
//! Each Terminal tab ([`TerminalTab`]) splits into panes ([`TerminalPane`]),
//! side by side or one above another. Each pane runs one terminal, started
//! the first time the pane shows. When its shell exits, the pane closes
//! ([`ShellExited`]), as a terminal window does, though a job it left
//! running in the background still holds the pseudo-terminal open. A shell
//! that couldn't start leaves why in its place, with Restart; so does a
//! machine whose rho is too old to run one. One that stops any other way, as
//! when its daemon connection goes, keeps its last screen, dimmed and
//! read-only, under why and Restart ([`pane::PaneShell::Stopped`]).
//! Closing one that runs a program other than a shell asks first
//! ([`TerminalTab::ask_to_close`]).
//!
//! A tab is named for the program its shell runs now
//! ([`TerminalView::program`]): the one in the shell's foreground, as the
//! machine's daemon names it, else the title the program sets.
//!
//! The mouse goes to a program that asks for it, such as vim or htop, and
//! otherwise selects text ([`mouse`]), scrolling while a drag is past the
//! top or bottom. The wheel, Shift+Page Up and Shift+Page Down, and the
//! scrollbar ([`scrollback`]) go through the lines above the screen; a
//! full-screen program has none, and gets the wheel as arrow keys. A click
//! with Ctrl held (Cmd on macOS) opens the web page under it ([`link`]).
//! Ctrl+Shift+C copies the selection and Ctrl+Shift+V pastes
//! (Cmd+C and Cmd+V on macOS); on Linux a selection also goes to the
//! primary selection, which a middle click pastes. Text an input method
//! commits goes to the shell as typed, and what it composes shows at the
//! cursor until then ([`EntityInputHandler`]).

mod link;
mod mouse;
mod pane;
mod program;
mod scrollback;
mod symbols;
mod tab;

use std::{future::Future, ops::Range, pin::pin, rc::Rc, sync::Arc, time::Duration};

use futures::{
    channel::oneshot,
    future::{select, Either},
    FutureExt as _,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    input::{Copy, Paste},
    scroll::ScrollableElement as _,
    ActiveTheme as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, fill, point, px, size, AnyView, App, AppContext as _, AsyncApp, Bounds,
    ClipboardItem, Context, CursorStyle, DispatchPhase, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, Font, FontStyle, FontWeight, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, Render, RenderImage, ScrollEvent, SharedString, Size, Styled, Task, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, WeakEntity, Window,
};
use libghostty_vt::{
    color::Rgb,
    fmt::{Format, Formatter},
    key::{self, Key},
    mode::Mode,
    paste,
    render::{CellIterator, RowIterator},
    screen::{self, CellWide, Screen},
    style::Underline,
    terminal::ScrollViewport,
    RenderState, Terminal,
};
use rho_ui_core::{HostShell, ShellControl, ShellInput, ShellOutput};

use self::link::{underline, Link};
use self::mouse::{Mouse, Pressed, RectangleKeys, Released};
use self::pane::{ShellExited, TerminalPane};
use self::program::{OUTPUT_QUEUE, TERM};
use self::scrollback::Scrollback;
#[cfg(not(target_family = "wasm"))]
pub(crate) use self::symbols::add_symbols_font;
#[cfg(test)]
pub(crate) use self::symbols::SYMBOLS_FONT;
use self::symbols::{IconFont, Symbol};
pub(super) use self::tab::{Closed, Closing, TerminalTab};
pub(crate) use self::tab::{Direction, PaneCommand};
use crate::emoji::{self, EmojiImages};
use crate::keys::{browser_keeps, browser_types, couldnt_paste, in_page, Panel};

/// Autoscroll ticks in a row with no frame drawn, after which the terminal
/// counts as hidden: 8 ticks of 15 ms is 120 ms, where a shown terminal,
/// notified each tick, draws every 16.7 ms at 60 Hz.
const HIDDEN_AFTER_TICKS: u8 = 8;

/// How often a terminal that is drawn asks its daemon for the program in
/// its foreground, which the tab is named for, as rho's protocol asks:
/// "every few seconds", not on every key. A tab's name lags a program that
/// starts other than from Enter by up to this.
const FOREGROUND_POLL: Duration = Duration::from_secs(2);

/// How long after Enter a terminal asks for the program in its
/// foreground: the command typed has started by then, and no longer bears
/// the shell's name, as it may just after its fork.
const AFTER_ENTER: Duration = Duration::from_millis(250);

/// Lines kept above the screen.
const SCROLLBACK_LINES: usize = 10_000;

/// How much of its color a stopped terminal's last screen keeps: as much
/// as the text a program prints faint.
const STOPPED_OPACITY: f32 = 0.6;

/// Ends what a program that is gone left on: the escape sequence it was in
/// the middle of, the mouse, output held back for a whole frame, the cursor,
/// and a prompt marked with OSC 133, which a resize would erase for the shell
/// to print again. Its last screen can then be selected.
const LET_GO: &[u8] =
    b"\x18\x1b[?9l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?2026l\x1b[?25l\x1b]133;C\x1b\\";

/// Opens a web page a terminal links to, as a link in its session's
/// messages opens.
pub(crate) type OpenLink = Rc<dyn Fn(String, &mut App)>;

/// One terminal: a [`HostShell`], and libghostty-vt's screen of it. All on
/// the UI thread, as libghostty's handles must stay on one; rho-ui-core's
/// I/O runtime reads, writes and waits for the shell.
pub(crate) struct TerminalView {
    terminal: Terminal<'static, 'static>,
    render: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    keys: Keys,
    /// What is written to the program, in order; the terminal's replies
    /// to the program's queries go here too.
    input: ShellInput,
    /// Sizes the program's terminal; hangs up on the shell when the view
    /// goes. `None` once the shell stopped: the screen is then read-only.
    control: Option<ShellControl>,
    mouse: Mouse,
    /// Where the grid was last drawn; its size is what the shell was told.
    layout: Option<Grid>,
    /// The cursor's column and row on screen, shown or not: where the
    /// input method's window goes. Set by [`Self::frame`] each frame.
    cursor: Option<(u16, u16)>,
    /// What an input method is composing, not yet sent.
    marked: Option<String>,
    /// The default colors last given the terminal, from the theme.
    colors: Option<(Rgb, Rgb)>,
    /// Whether the program printed anything.
    printed: bool,
    /// Wheel movement short of a line.
    scrolled: Pixels,
    scrollback: Scrollback,
    open_link: OpenLink,
    /// Where the pointer is, while over the grid.
    pointer: Option<Point<Pixels>>,
    /// The link a click would open now, as last drawn, and its address in a
    /// tooltip.
    link: Option<(Link, AnyView)>,
    /// The page the last press would open, if its release is a click.
    pressed_link: Option<String>,
    /// Scrolls while a selection drag is past the top or bottom.
    autoscroll: Option<Task<()>>,
    /// The images of the emoji on screen.
    emoji: EmojiImages,
    /// Autoscroll ticks since the grid was last drawn.
    undrawn_ticks: u8,
    focus: FocusHandle,
    /// Feeds the terminal what the program prints; dropped with it.
    reader: Task<()>,
    /// Tells the pane when the shell ends; dropped with the view.
    waiter: Task<()>,
    /// The program in the shell's foreground, as its daemon last named it.
    foreground: Option<SharedString>,
    /// Whether the grid was drawn since [`Self::namer`] last looked.
    drawn: bool,
    /// Asks for `foreground` every [`FOREGROUND_POLL`] while the terminal
    /// is drawn; dropped with the view.
    namer: Task<()>,
    /// Asks for it [`AFTER_ENTER`] after the last Enter.
    after_enter: Task<()>,
}

impl TerminalView {
    /// The terminal of `shell`, sized as the `grid` it started in, columns
    /// by rows; the first frame sizes it to the panel.
    fn new(
        shell: HostShell,
        grid: (u16, u16),
        open_link: OpenLink,
        focus: FocusHandle,
        cx: &mut Context<'_, TerminalPane>,
    ) -> Result<Entity<Self>, String> {
        let HostShell {
            output,
            input,
            control,
            ended,
        } = shell;
        let mut terminal = Terminal::new(grid.0, grid.1).map_err(|error| error.to_string())?;
        let replies = input.clone();
        terminal
            .set_scrollback_max_lines(Some(SCROLLBACK_LINES))
            .and_then(|terminal| terminal.set_terminfo_name(TERM))
            .and_then(|terminal| terminal.on_pty_write(move |_, data| replies.write(data)))
            .and_then(|terminal| terminal.on_xtversion(|_| Some(program::XTVERSION)))
            // An emoji sequence, a flag or a skin tone takes one cell pair,
            // as in Ghostty, rather than a pair for each of its characters,
            // after a reset too. Only where emoji draw as images: in a row's
            // text, a sequence the emoji font lacks would shape to more
            // glyphs than cells, and push the rest of the row out of line.
            .and_then(|terminal| {
                terminal.set_default_mode(Mode::GRAPHEME_CLUSTER, emoji::AS_IMAGES)
            })
            .map_err(|error| error.to_string())?;

        let ghostty = |error: libghostty_vt::Error| error.to_string();
        let view = Self {
            terminal,
            render: RenderState::new().map_err(ghostty)?,
            rows: RowIterator::new().map_err(ghostty)?,
            cells: CellIterator::new().map_err(ghostty)?,
            keys: Keys::new().map_err(ghostty)?,
            input,
            control: Some(control),
            mouse: Mouse::new(RectangleKeys::of(cx)).map_err(ghostty)?,
            layout: None,
            cursor: None,
            marked: None,
            colors: None,
            printed: false,
            scrolled: Pixels::ZERO,
            scrollback: Scrollback::default(),
            open_link,
            pointer: None,
            link: None,
            pressed_link: None,
            autoscroll: None,
            emoji: EmojiImages::default(),
            undrawn_ticks: 0,
            focus,
            reader: Task::ready(()),
            waiter: Task::ready(()),
            foreground: None,
            // It opens as its pane shows.
            drawn: true,
            namer: Task::ready(()),
            after_enter: Task::ready(()),
        };
        let view = cx.new(|cx| {
            // Its emoji images go with it.
            cx.on_release(|view: &mut Self, cx| view.emoji.clear(cx))
                .detach();
            view
        });
        let (reading, read_all) = oneshot::channel::<()>();
        let read = Self::read(view.downgrade(), output, reading, cx);
        // The shell exiting closes the pane, not the end of its output: a
        // job it left in the background may keep the pseudo-terminal open.
        let wait = cx.spawn({
            let view = view.downgrade();
            async move |pane, cx| {
                let ended = ended.wait().await;
                if ended.is_err() {
                    // The last screen holds all it printed.
                    let _ = read_all.await;
                }
                let _ = pane.update(cx, |pane, cx| pane.shell_ended(view.entity_id(), ended, cx));
            }
        });
        view.update(cx, |view, cx| {
            view.reader = read;
            view.waiter = wait;
            // The first look comes as soon as after Enter, so a new tab
            // soon names the shell.
            let mut wait = AFTER_ENTER;
            view.namer = cx.spawn(async move |view, cx| loop {
                cx.background_executor().timer(wait).await;
                wait = FOREGROUND_POLL;
                // Drawn since the last look, it shows; notified, it draws
                // again by the next if it still does.
                let asked = view.update(cx, |view, cx| {
                    cx.notify();
                    std::mem::take(&mut view.drawn).then(|| view.foreground())
                });
                match asked {
                    Ok(Some(asked)) => Self::named(&view, asked.await, cx),
                    Ok(None) => {}
                    Err(_) => break,
                }
            });
        });
        Ok(view)
    }

    /// Puts what the program prints on `view`'s screen, dropping `reading`
    /// once all of it is.
    fn read(
        view: WeakEntity<Self>,
        mut output: ShellOutput,
        reading: oneshot::Sender<()>,
        cx: &Context<'_, TerminalPane>,
    ) -> Task<()> {
        cx.spawn(async move |_, cx| {
            let _reading = reading;
            while let Some(mut bytes) = output.recv().await {
                // What was queued, in one write and one frame; no more,
                // as the reader refills the queue meanwhile.
                for _ in 0..OUTPUT_QUEUE {
                    let Some(more) = output.recv().now_or_never().flatten() else {
                        break;
                    };
                    bytes.extend(more);
                }
                let wrote = view.update(cx, |view, cx| {
                    view.terminal.vt_write(&bytes);
                    view.printed = true;
                    cx.notify();
                });
                if wrote.is_err() {
                    return;
                }
            }
        })
    }

    /// Keeps `program`, as the daemon named the one in the shell's
    /// foreground, if it named one: while a job runs whose leader exited
    /// it names none, and the last name holds.
    fn named(view: &WeakEntity<Self>, program: Option<String>, cx: &mut AsyncApp) {
        let Some(program) = program.map(SharedString::from) else {
            return;
        };
        let _ = view.update(cx, |view, cx| {
            if view.foreground.as_ref() != Some(&program) {
                view.foreground = Some(program);
                cx.notify();
            }
        });
    }

    /// Keeps the screen as it is, read-only, once the shell stopped.
    fn stop(&mut self, cx: &mut Context<'_, Self>) {
        self.control = None;
        self.terminal.vt_write(LET_GO);
        self.marked = None;
        self.foreground = None;
        self.namer = Task::ready(());
        self.after_enter = Task::ready(());
        cx.notify();
    }

    /// Whether the shell stopped, so the screen takes no input.
    fn is_stopped(&self) -> bool {
        self.control.is_none()
    }

    /// Asks the daemon for the program in the shell's foreground.
    fn foreground(&self) -> impl Future<Output = Option<String>> + 'static {
        let asked = self.control.as_ref().map(ShellControl::foreground);
        async move { asked?.await }
    }

    /// The program other than a shell in the shell's foreground, as its
    /// daemon last named it, which closing the terminal would end. `None`
    /// for a daemon that names none, as one before rho 3.12 or on Windows.
    fn running(&self) -> Option<SharedString> {
        self.foreground
            .clone()
            .filter(|program| !program::is_shell(program))
    }

    /// Whether a program other than a shell may run, so closing asks the
    /// daemon first: the last name says so, or it says a shell but may be
    /// old, as the terminal isn't on screen to be asked about.
    fn may_run(&self) -> bool {
        self.running().is_some() || (self.foreground.is_some() && !self.drawn)
    }

    /// [`Self::running`], asking the daemon again first, as a terminal not
    /// drawn keeps an old name. A daemon that takes longer than the name
    /// may lag anyway ([`FOREGROUND_POLL`]) leaves the last one.
    fn still_running(&self, cx: &mut Context<'_, Self>) -> Task<Option<SharedString>> {
        let asked = self.foreground();
        cx.spawn(async move |view, cx| {
            let late = cx.background_executor().timer(FOREGROUND_POLL);
            let program = match select(pin!(asked), pin!(late)).await {
                Either::Left((program, _)) => program,
                Either::Right(_) => None,
            };
            Self::named(&view, program, cx);
            view.read_with(cx, |view, _| view.running()).ok().flatten()
        })
    }

    /// The name of the program the shell runs now: the one in its
    /// foreground, as its daemon named it, else the title it set; `None`
    /// when it has neither, as on Windows before a title, or stopped.
    fn program(&self) -> Option<SharedString> {
        if self.is_stopped() {
            return None;
        }
        if let Some(foreground) = &self.foreground {
            return Some(foreground.clone());
        }
        let title = self.terminal.title().ok()?;
        let title = String::from_utf8_lossy(title).trim().to_owned();
        Some(title)
            .filter(|title| !title.is_empty())
            .map(SharedString::from)
    }

    /// Queues `bytes` for the program.
    fn write(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.input.write(bytes);
        }
    }

    /// Writes what a key, a paste or an input method types.
    fn send(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.is_stopped() {
            return;
        }
        self.write(bytes);
        // Typing goes back to the bottom and drops the selection, as in
        // Ghostty.
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
        let _ = self.terminal.set_selection(None);
    }

    /// The selected text, unwrapped where the program's lines wrapped,
    /// without trailing blanks.
    fn selected_text(&self) -> Option<String> {
        let mut formatter = Formatter::new_selection(&self.terminal).ok()??;
        formatter
            .set_format(Format::Plain)
            .and_then(|formatter| formatter.set_unwrap(true))
            .and_then(|formatter| formatter.set_trim(true))
            .ok()?;
        let text = formatter.format_alloc(None).ok()?;
        Some(String::from_utf8_lossy(&text).into_owned()).filter(|text| !text.is_empty())
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<'_, Self>) {
        let keystroke = &event.keystroke;
        if let Some(rows) = self.page(keystroke) {
            self.terminal.scroll_viewport(ScrollViewport::Delta(rows));
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.is_stopped()
            || browser_keeps(keystroke, Panel::Terminal, cx)
            || browser_types(keystroke, cx)
        {
            return;
        }
        if keystroke.key_char.is_some() {
            // A dead key's accent, composed by the platform rather than an
            // input method, ends with a keystroke typing the letter: as the
            // platform would, that replaces the accent shown.
            self.marked = None;
        }
        let action = if event.is_held {
            key::Action::Repeat
        } else {
            key::Action::Press
        };
        let mut encoded = keystroke.clone();
        if keystroke.key == "enter" && in_page(cx) {
            // The text `web/typing.rs` gives a page's Enter would hide its
            // Shift from a program that asks for modifiers.
            encoded.key_char = None;
        }
        let bytes = self.keys.encode(&self.terminal, &encoded, action);
        self.send(&bytes);
        if keystroke.key == "enter" {
            // A command may start, or the one running end.
            self.after_enter = cx.spawn(async move |view, cx| {
                cx.background_executor().timer(AFTER_ENTER).await;
                let Ok(asked) = view.update(cx, |view, _| view.foreground()) else {
                    return;
                };
                Self::named(&view, asked.await, cx);
            });
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The rows `keystroke` scrolls by, down when positive: a screen for
    /// Shift+Page Up and Shift+Page Down, which go to a full-screen program
    /// instead, as it has no lines above the screen.
    fn page(&self, keystroke: &Keystroke) -> Option<isize> {
        if keystroke.modifiers != Modifiers::shift() || self.is_full_screen() {
            return None;
        }
        let rows = isize::try_from(self.terminal.rows().ok()?).ok()?;
        match keystroke.key.as_str() {
            "pageup" => Some(-rows),
            "pagedown" => Some(rows),
            _ => None,
        }
    }

    /// Whether a full-screen program runs, on the alternate screen.
    fn is_full_screen(&self) -> bool {
        matches!(self.terminal.active_screen(), Ok(Screen::Alternate))
    }

    /// Whether the screen keeps its size, whatever the pane's: a stopped
    /// full-screen program's, which would lose the rows that don't fit, with
    /// no program to draw them again.
    fn keeps_size(&self) -> bool {
        self.is_stopped() && self.is_full_screen()
    }

    /// `screen`, with rows of `line`, over its pane: dimmed once stopped, and
    /// scrolled where it [keeps its size](Self::keeps_size).
    fn fit_pane(&self, screen: impl Styled + IntoElement, line: Pixels) -> impl IntoElement {
        let pane = div()
            .size_full()
            .when(self.is_stopped(), |pane| pane.opacity(STOPPED_OPACITY));
        if !self.keeps_size() {
            return pane.child(screen.size_full());
        }
        let height = line * f32::from(self.terminal.rows().unwrap_or(0));
        pane.child(
            div()
                .size_full()
                .child(screen.w_full().h(height))
                .overflow_y_scrollbar(),
        )
    }

    /// Copies the selection to the clipboard, as the copy key does.
    fn copy(&self, cx: &mut App) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Pastes the clipboard's text, as the paste key does. A browser reads
    /// it only later, once the user allows it.
    fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !in_page(cx) {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste(text);
            }
            return;
        }
        let read = cx.read_from_clipboard_async();
        cx.spawn_in(window, async move |view, cx| {
            let read = read.await;
            let _ = view.update_in(cx, |view, window, cx| match read {
                Ok(item) => {
                    if let Some(text) = item.and_then(|item| item.text()) {
                        view.paste(text);
                        cx.notify();
                    }
                }
                Err(_) => window.push_notification(couldnt_paste(), cx),
            });
        })
        .detach();
    }

    /// Pastes `text`, bracketed if the program asked.
    fn paste(&mut self, text: String) {
        let bracketed = self.terminal.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
        let mut data = text.into_bytes();
        let mut buffer = vec![0; data.len() + 16];
        if let Ok(written) = paste::encode(&mut data, bracketed, &mut buffer) {
            buffer.truncate(written);
            self.send(&buffer);
        }
    }

    /// Sends the wheel to a program that tracks the mouse, or, as arrow
    /// keys, to any other full-screen one that hasn't turned that off, or
    /// scrolls back.
    fn scroll(&mut self, event: &ScrollEvent, line: Pixels, cx: &mut Context<'_, Self>) {
        let page = self.layout.map_or(Size::default(), |grid| grid.bounds.size);
        self.scrolled += event.delta.pixel_delta_for_viewport(line, page).y;
        let lines = (self.scrolled / line).trunc();
        if lines == 0. {
            return;
        }
        self.scrolled -= line * lines;
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a wheel moves a few lines at a time"
        )]
        let lines = lines as i32;
        let at = (event.position, event.modifiers);
        let report = self
            .layout
            .and_then(|grid| self.mouse.wheel(&self.terminal, &grid, lines, at));
        if let Some(bytes) = report {
            self.write(&bytes);
        } else if self.is_full_screen()
            && !mouse::tracking(&self.terminal)
            && self.terminal.mode(Mode::ALT_SCROLL).unwrap_or(false)
        {
            let arrow = Keystroke {
                key: if lines > 0 { "up" } else { "down" }.to_owned(),
                ..Keystroke::default()
            };
            let press = self.keys.encode(&self.terminal, &arrow, key::Action::Press);
            let count = usize::try_from(lines.unsigned_abs()).unwrap_or_default();
            self.send(&press.repeat(count));
            cx.notify();
        } else {
            self.terminal.scroll_viewport(ScrollViewport::Delta(
                isize::try_from(-lines).unwrap_or_default(),
            ));
            cx.notify();
        }
    }

    fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some(grid) = self.layout else {
            return;
        };
        self.pressed_link = self
            .link_at(event.position, event.modifiers, cx)
            .filter(|_| event.button == MouseButton::Left)
            .map(|link| link.url);
        if self.pressed_link.is_some() {
            // A second click opens it again, rather than selecting a word.
            self.mouse.end_clicks(&self.terminal);
        }
        match self.mouse.down(&self.terminal, &grid, event) {
            Pressed::Nothing => {}
            Pressed::Report(bytes) => {
                self.write(&bytes);
                // The program's, not the pane's menu.
                cx.stop_propagation();
            }
            Pressed::PastePrimary => {
                if let Some(text) = read_primary(cx) {
                    self.paste(text);
                }
            }
        }
        cx.notify();
    }

    /// Follows the pointer's motion for the program and the selection: the
    /// paint listener calls this over the grid, or anywhere while a button
    /// pressed in it is down.
    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<'_, Self>) {
        let Some(grid) = self.layout else {
            return;
        };
        let held = self.mouse.is_held();
        let bytes = self.mouse.moved(&self.terminal, &grid, event);
        self.write(&bytes);
        if held {
            self.follow_autoscroll(cx);
            cx.notify();
        }
    }

    /// Starts scrolling a row every [`mouse::AUTOSCROLL_INTERVAL`] while a
    /// selection drag is past the top or bottom, as the pointer may sit
    /// still there.
    fn follow_autoscroll(&mut self, cx: &mut Context<'_, Self>) {
        if self.autoscroll.is_some() || !self.mouse.autoscrolls(&self.terminal) {
            return;
        }
        self.autoscroll = Some(cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(mouse::AUTOSCROLL_INTERVAL)
                .await;
            let more = view.update(cx, TerminalView::autoscroll_tick);
            if !more.unwrap_or(false) {
                break;
            }
        }));
    }

    /// One tick of [`Self::follow_autoscroll`]; returns whether to go on,
    /// and drops the task when not. A terminal that stops being drawn,
    /// hidden mid-drag, stops scrolling: its button may come up unseen.
    fn autoscroll_tick(&mut self, cx: &mut Context<'_, Self>) -> bool {
        self.undrawn_ticks = self.undrawn_ticks.saturating_add(1);
        let shown = self.undrawn_ticks <= HIDDEN_AFTER_TICKS;
        let more = shown
            && self
                .layout
                .is_some_and(|grid| self.mouse.autoscroll(&self.terminal, &grid));
        cx.notify();
        if !more {
            self.autoscroll = None;
        }
        more
    }

    /// Ends a press, wherever the button comes up: the paint listener
    /// calls this while a button pressed in the terminal is down.
    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<'_, Self>) {
        let Some(grid) = self.layout else {
            return;
        };
        match self.mouse.up(&self.terminal, &grid, event) {
            Released::Nothing => return,
            Released::Report(bytes) => self.write(&bytes),
            Released::Selection => {
                let link = self.pressed_link.take();
                if let Some(text) = self.selected_text() {
                    write_primary(text, cx);
                } else if let Some(url) = link.filter(|url| {
                    let under = self.link_at(event.position, event.modifiers, cx);
                    under.is_some_and(|link| link.url == *url)
                }) {
                    (self.open_link)(url, cx);
                }
            }
        }
        cx.notify();
    }

    /// Records where the grid is drawn, and tells the terminal and the
    /// shell when the grid that fits the panel changes. Says whether it
    /// did.
    fn resize(&mut self, mut layout: Grid) -> bool {
        self.undrawn_ticks = 0;
        self.drawn = true;
        if self.keeps_size() {
            // The cells there are, for the pointer: the pane may fit others.
            layout.columns = self.terminal.cols().unwrap_or(layout.columns);
            layout.rows = self.terminal.rows().unwrap_or(layout.rows);
            self.layout = Some(layout);
            return false;
        }
        let size = |grid: &Grid| (grid.columns, grid.rows, grid.unit());
        let resized = self.layout.is_none_or(|last| size(&last) != size(&layout));
        self.layout = Some(layout);
        if !resized {
            return false;
        }
        let (columns, rows) = (layout.columns, layout.rows);
        // The cell size the mouse encoder counts in, so a program that asks
        // for both sees them agree.
        let (width, height) = layout.unit();
        let _ = self
            .terminal
            .resize(columns, rows, u32::from(width), u32::from(height));
        if let Some(control) = &self.control {
            control.resize(columns, rows);
        }
        true
    }

    /// Lays the terminal out on `grid`, with `gutter` at its right, as it is
    /// drawn. A grid of another size is drawn again: this frame holds the
    /// rows of the last one.
    fn place(&mut self, grid: Grid, gutter: Pixels, window: &Window, cx: &mut Context<'_, Self>) {
        let resized = self.resize(grid);
        self.scrollback.follow(&self.terminal, &grid, gutter);
        if resized {
            // Not now: a redraw asked for while drawing is dropped.
            let view = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
    }

    /// Gives the terminal the theme's colors when they change.
    fn follow_theme(&mut self, background: Hsla, foreground: Hsla) {
        let colors = (to_rgb(background), to_rgb(foreground));
        if self.colors == Some(colors) {
            return;
        }
        self.colors = Some(colors);
        let _ = self
            .terminal
            .set_default_bg_color(Some(colors.0))
            .and_then(|terminal| terminal.set_default_fg_color(Some(colors.1)));
    }

    /// What the screen shows, copied out of libghostty for one frame.
    /// Selected cells get `selection` over their background; `has_glyph`
    /// says whether `font` draws a character, for [`Symbol::of`], and
    /// `image_of` gives an emoji's image, `cells` wide in a color, or
    /// `None` to keep it in the text.
    #[expect(
        clippy::disallowed_methods,
        reason = "an underline is a pixel thick, a stroke"
    )]
    fn frame(
        &mut self,
        font: &Font,
        selection: Hsla,
        has_glyph: impl Fn(char) -> bool,
        mut image_of: impl FnMut(&str, u8, Hsla) -> Option<Arc<RenderImage>>,
    ) -> Frame {
        let mut frame = Frame::default();
        let Ok(snapshot) = self.render.update(&self.terminal) else {
            return frame;
        };
        let colors = snapshot.colors().ok();
        let (background, foreground) = colors.map_or((Hsla::black(), Hsla::white()), |colors| {
            (to_hsla(colors.background), to_hsla(colors.foreground))
        });
        frame.background = background;
        let cursor = snapshot.cursor().ok();
        self.cursor = cursor
            .as_ref()
            .and_then(|cursor| cursor.viewport)
            .map(|at| (at.x, at.y));
        frame.cursor = self
            .cursor
            .filter(|_| cursor.as_ref().is_some_and(|cursor| cursor.visible));
        frame.marked = self.marked.as_deref().zip(self.cursor).map(|(text, at)| {
            let mut line = Line::default();
            let underline = UnderlineStyle {
                thickness: px(1.),
                color: Some(foreground),
                wavy: false,
            };
            line.push(text, font.clone(), foreground, Some(underline));
            (line, at)
        });
        let Ok(mut rows) = self.rows.update(&snapshot) else {
            return frame;
        };
        let mut text = String::new();
        while let Some(row) = rows.next() {
            let mut line = Line::default();
            let Ok(mut cells) = self.cells.update(row) else {
                break;
            };
            let mut column = 0u16;
            while let Some(cell) = cells.next() {
                let style = cell.style().ok();
                let inverse = style.is_some_and(|style| style.inverse);
                let mut fg = cell.fg_color().ok().flatten().map_or(foreground, to_hsla);
                let mut bg = cell.bg_color().ok().flatten().map(to_hsla);
                if inverse {
                    let swapped = bg.unwrap_or(background);
                    bg = Some(fg);
                    fg = swapped;
                }
                if let Some(bg) = bg {
                    line.backgrounds.push((column, bg));
                }
                if cell.is_selected().unwrap_or(false) {
                    line.backgrounds.push((column, selection));
                }
                if cell.graphemes_len().unwrap_or(0) == 0 || cell.graphemes_utf8(&mut text).is_err()
                {
                    text.clear();
                    text.push(' ');
                }
                let mut run_font = font.clone();
                if style.is_some_and(|style| style.bold) {
                    run_font.weight = FontWeight::BOLD;
                }
                if style.is_some_and(|style| style.italic) {
                    run_font.style = FontStyle::Italic;
                }
                if style.is_some_and(|style| style.faint) {
                    fg = fg.opacity(0.6);
                }
                let underline = style
                    .filter(|style| style.underline != Underline::None)
                    .map(|_| UnderlineStyle {
                        thickness: px(1.),
                        color: Some(fg),
                        wavy: false,
                    });
                let cells = || {
                    let wide = cell.raw_cell().and_then(screen::Cell::wide);
                    if matches!(wide, Ok(CellWide::Wide)) {
                        2
                    } else {
                        1
                    }
                };
                let apart = (&has_glyph, &mut image_of);
                line.set_apart((column, cells), &mut text, fg, apart);
                line.push(&text, run_font, fg, underline);
                column += 1;
            }
            frame.lines.push(line);
        }
        frame
    }

    /// The length of the composed text, in the UTF-16 units input
    /// methods count in.
    fn marked_len(&self) -> usize {
        self.marked
            .as_deref()
            .map_or(0, |text| text.encode_utf16().count())
    }

    /// Where the cell at `column` and `row` is drawn, for UI tests.
    #[cfg(test)]
    pub(crate) fn cell_bounds(&self, column: u16, row: u16) -> Option<Bounds<Pixels>> {
        Some(self.layout?.cell_bounds(column, row))
    }

    /// The screen as text, a line a row, for UI tests.
    #[cfg(test)]
    pub(crate) fn text(&mut self) -> Vec<String> {
        let font = gpui_kit::font("monospace");
        self.frame(&font, Hsla::default(), |_| false, |_, _, _| None)
            .lines
            .into_iter()
            .map(|line| {
                let mut text = line.text;
                for cell in line.symbols.iter().rev() {
                    let symbol = cell.symbol.char().to_string();
                    text.replace_range(cell.at..=cell.at, &symbol);
                }
                text.trim_end().to_owned()
            })
            .collect()
    }
}

/// libghostty's key encoder and the event it encodes, kept for the next
/// key.
struct Keys {
    encoder: key::Encoder<'static>,
    event: key::Event<'static>,
}

impl Keys {
    fn new() -> Result<Self, libghostty_vt::Error> {
        Ok(Self {
            encoder: key::Encoder::new()?,
            event: key::Event::new()?,
        })
    }

    /// The bytes `keystroke` sends the program, encoded as the program in
    /// `terminal` asked. Shift that typed the text counts as consumed, and
    /// a key libghostty doesn't know still types its text.
    fn encode(
        &mut self,
        terminal: &Terminal<'_, '_>,
        keystroke: &Keystroke,
        action: key::Action,
    ) -> Vec<u8> {
        let modifiers = keystroke.modifiers;
        let (key, unshifted) = key_of(&keystroke.key);
        let text = typed(keystroke);
        let consumed = if text.is_some() && modifiers.shift {
            key::Mods::SHIFT
        } else {
            key::Mods::empty()
        };
        self.event
            .set_action(action)
            .set_key(key)
            .set_mods(mods(modifiers))
            .set_consumed_mods(consumed)
            .set_unshifted_codepoint(unshifted)
            .set_utf8(text.as_deref());
        let mut bytes = Vec::new();
        let encoded = self
            .encoder
            .set_options_from_terminal(terminal)
            .encode_to_vec(&self.event, &mut bytes);
        if encoded.is_err() || bytes.is_empty() {
            if let Some(text) = text.filter(|_| !modifiers.control && !modifiers.alt) {
                bytes = text.into_bytes();
            }
        }
        bytes
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Input methods. A terminal has no text to edit, so the only text the
/// handler knows is what is being composed; committed text goes straight to
/// the program. Keys an input method doesn't take reach [`TerminalView::key_down`],
/// which stops them there, so the platform doesn't type them again.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked_len();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<'_, Self>) -> Option<Range<usize>> {
        self.marked.is_some().then(|| 0..self.marked_len())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.marked = None;
        self.send(text.as_bytes());
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.marked = Some(text.to_owned()).filter(|text| !text.is_empty());
        cx.notify();
    }

    /// What a browser pastes, in a page ([`browser_keeps`]).
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(text) = item.text() {
            self.marked = None;
            self.paste(text);
            cx.notify();
        }
    }

    /// The cursor's cell, where the input method's window goes.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let (column, row) = self.cursor?;
        Some(self.layout?.cell_bounds(column, row))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<usize> {
        None
    }
}

/// One row of the screen: its text, styled in runs, the cells whose
/// background isn't the terminal's, and the cells drawn apart from the text.
#[derive(Default)]
struct Line {
    text: String,
    runs: Vec<TextRun>,
    backgrounds: Vec<(u16, Hsla)>,
    symbols: Vec<SymbolCell>,
    emoji: Vec<EmojiCell>,
}

/// A cell of a [`Line`] drawn as a [`Symbol`]: the line's text holds a
/// space in its place, at byte `at`.
struct SymbolCell {
    column: u16,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only tests read the screen as text")
    )]
    at: usize,
    symbol: Symbol,
    color: Hsla,
}

/// A cell of a [`Line`] that holds an emoji, drawn as its image: the
/// line's text holds a space in its place.
struct EmojiCell {
    column: u16,
    /// How many cells it covers: 2 when wide.
    cells: u8,
    image: Arc<RenderImage>,
}

impl Line {
    /// Takes the cell at `column`, `cells` wide, out of the text when it is
    /// drawn apart, as an emoji with an image or as a symbol, in `color`:
    /// its `text` becomes a space, which keeps its underline. `has_glyph`
    /// and `image_of` are [`TerminalView::frame`]'s.
    fn set_apart(
        &mut self,
        (column, cells): (u16, impl FnOnce() -> u8),
        text: &mut String,
        color: Hsla,
        (has_glyph, image_of): (
            impl FnOnce(char) -> bool,
            impl FnOnce(&str, u8, Hsla) -> Option<Arc<RenderImage>>,
        ),
    ) {
        if emoji::is_emoji(text) {
            let cells = cells();
            if let Some(image) = image_of(text, cells, color) {
                self.emoji.push(EmojiCell {
                    column,
                    cells,
                    image,
                });
                text.clear();
                text.push(' ');
            }
        } else if let Some(symbol) = Symbol::of(text, has_glyph) {
            self.symbols.push(SymbolCell {
                column,
                at: self.text.len(),
                symbol,
                color,
            });
            text.clear();
            text.push(' ');
        }
    }

    /// Adds a cell's text, joining the last run if it looks the same.
    fn push(&mut self, text: &str, font: Font, color: Hsla, underline: Option<UnderlineStyle>) {
        self.text.push_str(text);
        if let Some(last) = self.runs.last_mut() {
            if last.font == font && last.color == color && last.underline == underline {
                last.len += text.len();
                return;
            }
        }
        self.runs.push(TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline,
            strikethrough: None,
        });
    }
}

/// What one frame draws.
#[derive(Default)]
struct Frame {
    background: Hsla,
    lines: Vec<Line>,
    /// The cursor's column and row, while it shows on screen.
    cursor: Option<(u16, u16)>,
    /// What an input method is composing, and the cell it is drawn at:
    /// the cursor's, shown or not.
    marked: Option<(Line, (u16, u16))>,
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.scrollback.apply(&mut self.terminal);
        self.follow_link(window, cx);
        let theme = cx.theme();
        let (background, foreground, cursor) = (theme.background, theme.foreground, theme.caret);
        let selection = theme.selection;
        let link_color = theme.link;
        self.follow_theme(background, foreground);
        let font_size = window.rem_size() * 0.875;
        let line_height = (font_size * 1.4).round();
        let font = gpui_kit::font(theme.mono_font_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map_or(font_size * 0.6, |advance| advance.width);
        let cell = size(cell_width, line_height);
        let mut emoji = std::mem::take(&mut self.emoji);
        emoji.begin(cell, window, cx);
        let frame = self.frame(
            &font,
            selection,
            |c| symbols::has_glyph(&font, font_size, c, window),
            |grapheme, cells, color| emoji.image(grapheme, cells, color, window, cx),
        );
        emoji.finish(cx);
        self.emoji = emoji;
        let icons = IconFont::new(cell_width, window);
        let focus = self.focus.clone();
        let focused = focus.is_focused(window);
        let view = cx.entity();
        let stopped = self.is_stopped();
        let gutter = window.rem_size() * scrollback::GUTTER.0;
        let underlines = self
            .link
            .as_ref()
            .map(|(link, _)| (link.cells.clone(), link_color));
        let screen_background = frame.background;
        let screen = canvas(
            {
                let view = view.downgrade();
                move |bounds: Bounds<Pixels>, window, cx| {
                    let grid = Grid::new(bounds, cell);
                    let _ = view.update(cx, |view, cx| {
                        view.place(grid, gutter, window, cx);
                    });
                    (grid, window.insert_hitbox(bounds, HitboxBehavior::Normal))
                }
            },
            move |bounds, (grid, hitbox), window, cx| {
                if !stopped {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                }
                listen_to_mouse(&view, hitbox, window);
                let fonts = (font_size, &icons);

                paint(&frame, &grid, fonts, (focused, cursor), window, cx);
                if let Some((cells, color)) = &underlines {
                    underline(cells, &grid, *color, window);
                }
            },
        );
        div()
            .id("terminal")
            .test_support()
            .key_context(if stopped {
                "StoppedTerminal"
            } else {
                "Terminal"
            })
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .pl_2()
            .pr(scrollback::GUTTER)
            .py_1()
            .bg(screen_background)
            .cursor(if self.link.is_some() {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .on_any_mouse_down(cx.listener(Self::mouse_down))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                this.paste_clipboard(window, cx);
            }))
            .on_key_down(cx.listener(|this, event, _, cx| this.key_down(event, cx)))
            .on_scroll(cx.listener(move |this, event, _, cx| {
                this.scroll(event, line_height, cx);
            }))
            .child(self.fit_pane(screen, line_height))
            .child(self.scrollback.bar(window))
            .children(self.link_address())
    }
}

/// Follows the mouse over the grid, and anywhere while a button pressed in
/// it is down, so a drag goes on past the terminal and ends wherever the
/// button comes up. Raw GPUI: a div's listeners hear only the pointer over
/// it.
fn listen_to_mouse(view: &Entity<TerminalView>, hitbox: Hitbox, window: &mut Window) {
    let moves = view.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            let hovered = hitbox.is_hovered(window);
            moves.update(cx, |view, cx| {
                view.follow_pointer(hovered.then_some(event.position), event.modifiers, cx);
                if hovered || view.mouse.is_held() {
                    view.mouse_move(event, cx);
                }
            });
        }
    });
    let exits = view.clone();
    window.on_mouse_event(move |event: &MouseExitEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            exits.update(cx, |view, cx| {
                view.follow_pointer(None, event.modifiers, cx);
            });
        }
    });
    let ups = view.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            ups.update(cx, |view, cx| {
                if view.mouse.is_held() {
                    view.mouse_up(event, cx);
                }
            });
        }
    });
}

/// Draws `frame` on `grid`, its text at `font_size` and its icons in
/// `icons`.
fn paint(
    frame: &Frame,
    grid: &Grid,
    (font_size, icons): (Pixels, &IconFont),
    (focused, cursor_color): (bool, Hsla),
    window: &mut Window,
    cx: &mut App,
) {
    let (width, height) = (grid.cell.width, grid.cell.height);
    for (row, line) in (0..).zip(&frame.lines) {
        for &(column, color) in &line.backgrounds {
            window.paint_quad(fill(grid.cell_bounds(column, row), color));
        }
    }
    if let Some((column, row)) = frame.cursor {
        let cursor = grid.cell_bounds(column, row);
        let color = if focused {
            cursor_color.opacity(0.7)
        } else {
            cursor_color.opacity(0.25)
        };
        window.paint_quad(fill(cursor, color));
    }
    for (row, line) in (0..).zip(&frame.lines) {
        if line.text.trim_end().is_empty() {
            continue;
        }
        let shaped = window.text_system().shape_line(
            line.text.clone().into(),
            font_size,
            &line.runs,
            Some(width),
        );
        let origin = grid.cell_bounds(0, row).origin;
        let _ = shaped.paint(origin, height, TextAlign::Left, None, window, cx);
    }
    for (row, line) in (0..).zip(&frame.lines) {
        for cell in &line.symbols {
            let bounds = grid.cell_bounds(cell.column, row);
            cell.symbol.paint(bounds, cell.color, icons, window, cx);
        }
        for cell in &line.emoji {
            let first = grid.cell_bounds(cell.column, row);
            let last = grid.cell_bounds(cell.column + u16::from(cell.cells) - 1, row);
            emoji::paint(&cell.image, first.union(&last), window);
        }
    }
    if let Some((marked, (column, row))) = &frame.marked {
        // Unforced widths, as composed text may hold wide characters.
        let shaped = window.text_system().shape_line(
            marked.text.clone().into(),
            font_size,
            &marked.runs,
            None,
        );
        let origin = grid.cell_bounds(*column, *row).origin;
        window.paint_quad(fill(
            Bounds::new(origin, size(shaped.width, height)),
            frame.background,
        ));
        let _ = shaped.paint(origin, height, TextAlign::Left, None, window, cx);
    }
}

/// Where the grid is drawn, from the last prepaint: the canvas, a cell's
/// size, and the columns and rows that fit. [`mouse`] adds its mapping of
/// pointer positions to libghostty's.
#[derive(Clone, Copy, Debug)]
struct Grid {
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    columns: u16,
    rows: u16,
}

impl Grid {
    /// The grid of `cell`s that fits `bounds`.
    fn new(bounds: Bounds<Pixels>, cell: Size<Pixels>) -> Self {
        Self {
            bounds,
            cell,
            columns: fit(bounds.size.width / cell.width),
            rows: fit(bounds.size.height / cell.height),
        }
    }

    /// Whether a cell is at `position`, rather than the space left beside them.
    fn has_cell(&self, position: Point<Pixels>) -> bool {
        let cells = size(
            self.cell.width * f32::from(self.columns),
            self.cell.height * f32::from(self.rows),
        );
        Bounds::new(self.bounds.origin, cells).contains(&position)
    }

    /// The cell at `column` and `row`, in window coordinates.
    fn cell_bounds(&self, column: u16, row: u16) -> Bounds<Pixels> {
        let offset = point(
            self.cell.width * f32::from(column),
            self.cell.height * f32::from(row),
        );
        Bounds::new(self.bounds.origin + offset, self.cell)
    }
}

/// libghostty's modifiers for GPUI's.
fn mods(modifiers: Modifiers) -> key::Mods {
    let mut mods = key::Mods::empty();
    for (held, mod_) in [
        (modifiers.shift, key::Mods::SHIFT),
        (modifiers.control, key::Mods::CTRL),
        (modifiers.alt, key::Mods::ALT),
        (modifiers.platform, key::Mods::SUPER),
    ] {
        if held {
            mods |= mod_;
        }
    }
    mods
}

// The primary selection: what a selection puts there, and a middle click
// pastes. Only Linux and FreeBSD have one; elsewhere these do nothing.

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn write_primary(text: String, cx: &App) {
    cx.write_to_primary(ClipboardItem::new_string(text));
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn read_primary(cx: &App) -> Option<String> {
    cx.read_from_primary().and_then(|item| item.text())
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn write_primary(_: String, _: &App) {}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn read_primary(_: &App) -> Option<String> {
    None
}

/// How many whole cells fit, at least one.
fn fit(cells: f32) -> u16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to u16's range first"
    )]
    let cells = cells.floor().clamp(1., f32::from(u16::MAX)) as u16;
    cells
}

fn to_hsla(color: Rgb) -> Hsla {
    gpui_kit::rgb(u32::from_be_bytes([0, color.r, color.g, color.b])).into()
}

fn to_rgb(color: Hsla) -> Rgb {
    let rgba = color.to_rgb();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "each channel is between 0 and 1"
    )]
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    Rgb {
        r: byte(rgba.r),
        g: byte(rgba.g),
        b: byte(rgba.b),
    }
}

/// The text a keystroke types: what the platform says it types, else the
/// key itself when it is one character, as simulated keys carry no text.
/// A key held with Control, Alt or Super types nothing of its own.
fn typed(keystroke: &Keystroke) -> Option<String> {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.platform {
        return None;
    }
    if let Some(text) = &keystroke.key_char {
        return Some(text.clone());
    }
    let mut chars = keystroke.key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if modifiers.shift => Some(c.to_uppercase().collect()),
        (Some(c), None) => Some(c.to_string()),
        _ if keystroke.key == "space" => Some(" ".to_owned()),
        _ => None,
    }
}

/// libghostty's key for GPUI's key name, and the character it types with no
/// modifier held, or `'\0'` for a key that types none.
fn key_of(name: &str) -> (Key, char) {
    let named = match name {
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "escape" => Key::Escape,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "space" => return (Key::Space, ' '),
        _ => Key::Unidentified,
    };
    if named != Key::Unidentified {
        return (named, '\0');
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return (Key::Unidentified, '\0');
    };
    let key = match c.to_ascii_lowercase() {
        'a' => Key::A,
        'b' => Key::B,
        'c' => Key::C,
        'd' => Key::D,
        'e' => Key::E,
        'f' => Key::F,
        'g' => Key::G,
        'h' => Key::H,
        'i' => Key::I,
        'j' => Key::J,
        'k' => Key::K,
        'l' => Key::L,
        'm' => Key::M,
        'n' => Key::N,
        'o' => Key::O,
        'p' => Key::P,
        'q' => Key::Q,
        'r' => Key::R,
        's' => Key::S,
        't' => Key::T,
        'u' => Key::U,
        'v' => Key::V,
        'w' => Key::W,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        '0' => Key::Digit0,
        '1' => Key::Digit1,
        '2' => Key::Digit2,
        '3' => Key::Digit3,
        '4' => Key::Digit4,
        '5' => Key::Digit5,
        '6' => Key::Digit6,
        '7' => Key::Digit7,
        '8' => Key::Digit8,
        '9' => Key::Digit9,
        '-' => Key::Minus,
        '=' => Key::Equal,
        '[' => Key::BracketLeft,
        ']' => Key::BracketRight,
        '\\' => Key::Backslash,
        ';' => Key::Semicolon,
        '\'' => Key::Quote,
        ',' => Key::Comma,
        '.' => Key::Period,
        '/' => Key::Slash,
        '`' => Key::Backquote,
        _ => Key::Unidentified,
    };
    (key, c.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keys reach libghostty as the program expects them: control
    /// characters for Ctrl+letters and Enter, escape sequences for arrows,
    /// and text for what has no key of its own. Through [`Keys::encode`],
    /// as [`TerminalView::key_down`] sends them.
    #[test]
    fn keys_encode_as_a_terminal_sends_them() {
        let terminal = Terminal::new(80, 24).unwrap();
        let mut keys = Keys::new().unwrap();
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let mut encode = |name: &str, modifiers: Modifiers| {
            let keystroke = Keystroke {
                modifiers,
                key: name.to_owned(),
                key_char: None,
            };
            keys.encode(&terminal, &keystroke, key::Action::Press)
        };
        let none = Modifiers::default();
        assert_eq!(encode("a", none), b"a");
        assert_eq!(encode("c", ctrl), [0x03]);
        assert_eq!(encode("enter", none), b"\r");
        assert_eq!(encode("up", none), b"\x1b[A");
        assert_eq!(encode("space", none), b" ");
    }
}
