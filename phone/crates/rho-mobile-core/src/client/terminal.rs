use super::{Client, MachineLink};
use crate::lock;
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{test::TermSize, TermMode},
    vte::ansi::Processor,
    Term,
};
use rho_ui_core::{ShellControl, ShellInput};
use std::{
    fmt,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::watch;

/// A session's terminal. Its screen survives the connection, but its input
/// belongs only to the shell that produced it.
pub struct Terminal {
    machine: Weak<MachineLink>,
    session: String,
    number: usize,
    input: ShellInput,
    control: Mutex<Option<ShellControl>>,
    screen: Mutex<Term<Replies>>,
    changed: watch::Sender<()>,
    finished: watch::Sender<bool>,
    failure: std::sync::OnceLock<String>,
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Terminal")
            .field("number", &self.number)
            .field("ended", &self.ended())
            .finish_non_exhaustive()
    }
}

/// Sends terminal protocol replies back on the same input stream as keys.
#[derive(Debug)]
pub struct Replies(ShellInput);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0.write(text.as_bytes());
        }
    }
}

impl Client {
    /// The session's working folder on its machine.
    pub fn terminal_folder(&self, machine: &str, session: &str) -> Option<String> {
        Some(
            lock(&self.inner.machines)
                .sessions
                .folder(machine, session)?
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// Whether the current connection can start shells here.
    pub fn can_open_terminal(&self, machine: &str, session: &str) -> bool {
        self.daemon(machine).is_ok_and(|d| d.shells().is_some())
            && self.terminal_folder(machine, session).is_some()
    }

    /// The most recently selected terminal is last.
    pub fn terminals(&self, machine: &str, session: &str) -> Vec<Arc<Terminal>> {
        let Ok(link) = self.inner.machine(machine) else {
            return vec![];
        };
        let terminals = lock(&link.terminals);
        terminals
            .iter()
            .filter(|t| t.session == session)
            .cloned()
            .collect()
    }

    /// Starts a shell in the session's folder, sized in columns and rows.
    /// # Errors
    /// Returns the reason the machine or shell is unavailable.
    pub fn open_terminal(
        &self,
        machine: &str,
        session: &str,
        size: (u16, u16),
    ) -> Result<Arc<Terminal>, String> {
        let folder = lock(&self.inner.machines)
            .sessions
            .folder(machine, session)
            .ok_or("Session unavailable")?;
        let link = self.inner.machine(machine).map_err(|e| e.to_string())?;
        // Hold the connection through a short suspension. Expiration still
        // forces it closed, which ends the reader and releases this lease.
        let (daemon, lease) = link.daemon_for_write(machine).map_err(|e| e.to_string())?;
        let shells = daemon.shells().ok_or("Shells unavailable")?;
        let mut terminals = lock(&link.terminals);
        if let Some(reason) = shells.refusal() {
            return Err(reason);
        }
        let columns = size.0.max(2);
        let rows = size.1.max(1);
        let mut shell = shells.open(
            &folder,
            "xterm-256color",
            (columns, rows),
            vec![("COLORTERM".into(), "truecolor".into())],
        );
        let number = terminals
            .iter()
            .filter(|t| t.session == session)
            .map(|t| t.number)
            .max()
            .unwrap_or(0)
            + 1;
        let terminal = Arc::new(Terminal {
            machine: Arc::downgrade(&link),
            session: session.to_owned(),
            number,
            screen: Mutex::new(Term::new(
                alacritty_terminal::term::Config::default(),
                &TermSize::new(columns.into(), rows.into()),
                Replies(shell.input.clone()),
            )),
            input: shell.input,
            control: Mutex::new(Some(shell.control)),
            changed: watch::channel(()).0,
            finished: watch::channel(false).0,
            failure: std::sync::OnceLock::new(),
        });
        terminals.push(Arc::clone(&terminal));
        let reader = Arc::clone(&terminal);
        self.inner.spawn(async move {
            let mut parser: Processor = Processor::new();
            loop {
                let next = if let Some(deadline) = parser.sync_timeout().sync_timeout() {
                    tokio::time::timeout_at(deadline.into(), shell.output.recv()).await
                } else {
                    Ok(shell.output.recv().await)
                };
                match next {
                    Ok(Some(bytes)) => parser.advance(&mut *lock(&reader.screen), &bytes),
                    // A program can be interrupted halfway through a synchronized redraw.
                    Err(_) => parser.stop_sync(&mut *lock(&reader.screen)),
                    Ok(None) => {
                        parser.stop_sync(&mut *lock(&reader.screen));
                        break;
                    }
                }
                reader.changed.send_replace(());
            }
            if let Err(rho_ui_core::ShellError::NotStarted(reason)) = shell.ended.wait().await {
                let _ = reader.failure.set(reason);
            }
            reader.end();
            drop(lease);
        });
        Ok(terminal)
    }

    /// Remember this shell when the session's terminal page opens again.
    pub fn select_terminal(&self, terminal: &Arc<Terminal>) {
        if let Some(link) = terminal.machine.upgrade() {
            let mut terminals = lock(&link.terminals);
            if let Some(i) = terminals.iter().position(|t| Arc::ptr_eq(t, terminal)) {
                terminals[i..].rotate_left(1);
            }
        }
    }

    /// Hang up the selected shell and forget its output.
    pub fn close_terminal(&self, terminal: &Arc<Terminal>) {
        terminal.end();
        if let Some(link) = terminal.machine.upgrade() {
            lock(&link.terminals).retain(|t| !Arc::ptr_eq(t, terminal));
        }
    }
}

impl Terminal {
    /// Shell number within the session.
    pub fn number(&self) -> usize {
        self.number
    }
    fn end(&self) {
        lock(&self.control).take();
        self.finished.send_replace(true);
        self.changed.send_replace(());
    }
    /// Whether the shell has closed or lost its connection.
    pub fn ended(&self) -> bool {
        lock(&self.control).is_none()
    }
    /// Wait until the last output has been read.
    pub async fn wait_ended(&self) {
        let mut finished = self.finished.subscribe();
        if !self.ended() {
            let _ = finished.changed().await;
        }
    }
    /// Why the machine refused to start the shell, if it never ran.
    pub fn startup_error(&self) -> Option<&str> {
        self.failure.get().map(String::as_str)
    }
    /// Coalesced updates; the app draws the latest screen once per frame.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
    /// Read the grid and its selection together.
    pub fn screen<R>(&self, read: impl FnOnce(&mut Term<Replies>) -> R) -> R {
        read(&mut lock(&self.screen))
    }
    /// The program at the terminal, when the daemon can tell.
    pub async fn foreground(&self) -> Option<String> {
        let ask = lock(&self.control).as_ref()?.foreground();
        ask.await
    }
    /// Resize only when the settled cell count changes.
    pub fn resize(&self, columns: u16, rows: u16) {
        let size = TermSize::new(columns.max(2).into(), rows.max(1).into());
        let mut screen = lock(&self.screen);
        if screen.columns() == size.columns() && screen.screen_lines() == size.screen_lines() {
            return;
        }
        screen.resize(size);
        if let Some(control) = lock(&self.control).as_ref() {
            control.resize(columns.max(2), rows.max(1));
        }
        self.changed.send_replace(());
    }
    /// Whether arrows should send application sequences.
    pub fn application_cursor(&self) -> bool {
        lock(&self.screen).mode().contains(TermMode::APP_CURSOR)
    }
    /// Whether the foreground program wants paste delimiters.
    pub fn bracketed_paste(&self) -> bool {
        lock(&self.screen)
            .mode()
            .contains(TermMode::BRACKETED_PASTE)
    }
    /// A swipe over a zero-based viewport cell. Positive lines scroll up.
    pub fn scroll(&self, lines: i32, column: usize, row: usize) {
        let mut screen = lock(&self.screen);
        let mode = *screen.mode();
        let report = if mode.intersects(TermMode::MOUSE_MODE) {
            let button = if lines > 0 { 64 } else { 65 };
            let x = column.min(screen.columns() - 1) + 1;
            let y = row.min(screen.screen_lines() - 1) + 1;
            if mode.contains(TermMode::SGR_MOUSE) {
                format!("\x1b[<{button};{x};{y}M").into_bytes()
            } else {
                let mut bytes = vec![0x1b, b'[', b'M', 32 + button];
                for value in [x, y] {
                    if mode.contains(TermMode::UTF8_MOUSE) {
                        let Ok(code) = u32::try_from(value + 32) else {
                            return;
                        };
                        let Some(c) = char::from_u32(code) else {
                            return;
                        };
                        bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                    } else if let Ok(byte) = u8::try_from(value + 32) {
                        bytes.push(byte);
                    } else {
                        return;
                    }
                }
                bytes
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let prefix = if mode.contains(TermMode::APP_CURSOR) {
                b'O'
            } else {
                b'['
            };
            vec![0x1b, prefix, if lines > 0 { b'A' } else { b'B' }]
        } else {
            screen.scroll_display(Scroll::Delta(lines));
            return;
        };
        drop(screen);
        if let Ok(count) = usize::try_from(lines.unsigned_abs()) {
            self.write(&report.repeat(count));
        }
    }
    /// Send a key to this shell, never a replacement.
    pub fn write(&self, bytes: &[u8]) {
        self.input.write(bytes);
        if let Ok(mut screen) = self.screen.try_lock() {
            if screen.grid().display_offset() != 0 {
                screen.scroll_display(Scroll::Bottom);
                self.changed.send_replace(());
            }
        }
    }
}
