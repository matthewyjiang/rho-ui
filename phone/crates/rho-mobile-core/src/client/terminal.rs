use super::{Client, MachineLink, WriteLease};
mod reader;
use crate::lock;
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{test::TermSize, TermMode},
    vte::ansi::Processor,
    Term,
};
use rho_ui_core::{HostShell, KeptShell, ShellControl, ShellInput};
use std::{
    fmt,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::watch;

/// A shell may still be running even when the machine cannot name its job.
#[derive(Debug)]
pub enum ShellForeground {
    /// The shell has exited or no longer appears on the machine.
    Gone,
    /// The shell is live. Some machines cannot name its foreground program.
    Running(Option<String>),
}

/// A session's terminal. Its screen survives the connection, but its input
/// belongs only to the shell that produced it.
pub struct Terminal {
    machine: Weak<MachineLink>,
    sessions: Mutex<Vec<String>>,
    exited: bool,
    number: usize,
    folder: String,
    id: Option<String>,
    opened_at: Option<u64>,
    program: Mutex<Option<String>>,
    input: Mutex<Option<Arc<ShellInput>>>,
    replies: Arc<Mutex<Option<ShellInput>>>,
    stop_reader: std::sync::OnceLock<tokio::sync::Notify>,
    control: Mutex<Option<ShellControl>>,
    screen: Mutex<Term<Replies>>,
    changed: watch::Sender<()>,
    finished: watch::Sender<bool>,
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
pub struct Replies(Arc<Mutex<Option<ShellInput>>>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            if let Some(input) = lock(&self.0).as_ref() {
                input.write(text.as_bytes());
            }
        }
    }
}

impl Client {
    /// The session's working folder on its machine, as the session itself
    /// says once it is open, else as the list has it. A bot's private chat
    /// can be missing from the list the machine sends.
    pub fn terminal_folder(&self, machine: &str, session: &str) -> Option<String> {
        let open = (self.inner.machine(machine).ok())
            .and_then(|link| link.state().workspace(session).cloned());
        let folder = match open {
            Some(folder) => folder,
            None => lock(&self.inner.machines)
                .sessions
                .folder(machine, session)?,
        };
        Some(folder.to_string_lossy().into_owned())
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
            .filter(|t| lock(&t.sessions).iter().any(|s| s == session))
            .cloned()
            .collect()
    }

    /// All shells on this machine, with the current folder first.
    /// # Errors
    /// Returns a connection or listing error rather than opening duplicates.
    pub async fn machine_terminals(
        &self,
        machine: &str,
        session: &str,
    ) -> Result<Vec<Arc<Terminal>>, String> {
        let link = self.inner.machine(machine).map_err(|e| e.to_string())?;
        let daemon = link.daemon(machine).map_err(|e| e.to_string())?;
        let shells = daemon.shells().ok_or("Shells unavailable")?;
        if !shells.keeps_shells() {
            return Ok(self.terminals(machine, session));
        }
        let folder = self
            .terminal_folder(machine, session)
            .ok_or("Session unavailable")?;
        let mut listed = shells.list().await.map_err(|e| e.to_string())?;
        listed.sort_by_key(|s| {
            (
                s.cwd.as_str() != folder,
                s.end.is_some(),
                std::cmp::Reverse(s.opened_at),
            )
        });
        let terminals = lock(&link.terminals).clone();
        Ok(listed
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                if let Some(t) = terminals
                    .iter()
                    .find(|t| t.id.as_ref() == Some(&entry.shell.id))
                {
                    *lock(&t.program) = entry.program;
                    return Arc::clone(t);
                }
                let mut t = Terminal::new(
                    &link,
                    session,
                    entry.cwd.to_string(),
                    (entry.shell.columns, entry.shell.rows),
                );
                t.number += index;
                t.exited = entry.end.is_some();
                t.id = Some(entry.shell.id);
                t.opened_at = Some(entry.opened_at);
                *lock(&t.program) = entry.program;
                Arc::new(t)
            })
            .collect())
    }

    /// Prefer a running shell here; otherwise show the last unread exit.
    /// # Errors
    /// Returns a connection, listing or startup error.
    pub async fn resume_terminal(
        &self,
        machine: &str,
        session: &str,
        size: (u16, u16),
    ) -> Result<Arc<Terminal>, String> {
        let folder = self
            .terminal_folder(machine, session)
            .ok_or("Session unavailable")?;
        if let Some(shell) = self
            .machine_terminals(machine, session)
            .await?
            .into_iter()
            .find(|s| s.folder == folder)
        {
            self.select_terminal(session, &shell);
            shell.resize(size.0, size.1);
            return Ok(shell);
        }
        self.open_terminal(machine, session, size).await
    }

    /// Starts a shell in the session's folder, sized in columns and rows.
    /// # Errors
    /// Returns the reason the machine or shell is unavailable.
    pub async fn open_terminal(
        &self,
        machine: &str,
        session: &str,
        size: (u16, u16),
    ) -> Result<Arc<Terminal>, String> {
        let folder = self
            .terminal_folder(machine, session)
            .ok_or("Session unavailable")?;
        let link = self.inner.machine(machine).map_err(|e| e.to_string())?;
        let (daemon, lease) = link.daemon_for_write(machine).map_err(|e| e.to_string())?;
        let shells = daemon.shells().ok_or("Shells unavailable")?;
        let size = (size.0.max(2), size.1.max(1));
        let (shell, window) = shells
            .open_kept(
                std::path::Path::new(&folder),
                "xterm-256color",
                size,
                vec![("COLORTERM".into(), "truecolor".into())],
            )
            .await
            .map_err(|e| e.to_string())?;
        let mut terminal = Terminal::new(&link, session, folder, size);
        if let Some(window) = window {
            terminal.id = Some(window.id);
            terminal.opened_at = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            );
        }
        *lock(&terminal.input) = Some(Arc::new(shell.input.clone()));
        let terminal = Arc::new(terminal);
        self.start_reader(&terminal, Some((shell, lease)));
        Ok(terminal)
    }

    fn start_reader(&self, terminal: &Arc<Terminal>, first: Option<(HostShell, WriteLease)>) {
        let Some(link) = terminal.machine.upgrade() else {
            return;
        };
        if terminal
            .stop_reader
            .set(tokio::sync::Notify::new())
            .is_err()
        {
            return;
        }
        lock(&link.terminals).push(Arc::clone(terminal));
        let reader = Arc::clone(terminal);
        self.inner.spawn(async move {
            let stop = reader.stop_reader.get().expect("reader started");
            tokio::select! {
                () = reader.follow(first) => (),
                () = stop.notified() => (),
            }
            reader.end();
        });
    }

    /// Remember this shell when the session's terminal page opens again.
    pub fn select_terminal(&self, session: &str, terminal: &Arc<Terminal>) {
        self.start_reader(terminal, None);
        if let Some(link) = terminal.machine.upgrade() {
            let mut terminals = lock(&link.terminals);
            let mut sessions = lock(&terminal.sessions);
            if !sessions.iter().any(|s| s == session) {
                sessions.push(session.to_owned());
            }
            if let Some(i) = terminals.iter().position(|t| Arc::ptr_eq(t, terminal)) {
                terminals[i..].rotate_left(1);
            }
        }
    }

    /// Hang up the selected shell and forget its output.
    /// # Errors
    /// A failed end leaves the shell in the list.
    pub async fn close_terminal(&self, terminal: &Arc<Terminal>) -> Result<(), String> {
        if let Some(id) = &terminal.id {
            let link = terminal.machine.upgrade().ok_or("Machine unavailable")?;
            let (daemon, _lease) = link.daemon_for_write(&link.id).map_err(|e| e.to_string())?;
            daemon
                .shells()
                .ok_or("Shells unavailable")?
                .end(id.clone())
                .await
                .map_err(|e| e.to_string())?;
        }
        // An in-flight reattach can still own a slot after the machine has closed the shell.
        if let Some(stop) = terminal.stop_reader.get() {
            stop.notify_one();
            terminal.wait_ended().await;
        } else {
            terminal.end();
        }
        if let Some(link) = terminal.machine.upgrade() {
            lock(&link.terminals).retain(|t| !Arc::ptr_eq(t, terminal));
        }
        Ok(())
    }
}

impl Terminal {
    fn new(
        link: &Arc<MachineLink>,
        session: &str,
        folder: String,
        (columns, rows): (u16, u16),
    ) -> Self {
        let number = lock(&link.terminals)
            .iter()
            .map(|t| t.number)
            .max()
            .unwrap_or(0)
            + 1;
        let replies: Arc<Mutex<Option<ShellInput>>> = Arc::default();
        Self {
            machine: Arc::downgrade(link),
            sessions: Mutex::new(vec![session.into()]),
            exited: false,
            number,
            folder,
            id: None,
            opened_at: None,
            program: Mutex::default(),
            stop_reader: std::sync::OnceLock::new(),
            input: Mutex::default(),
            control: Mutex::default(),
            screen: Mutex::new(Term::new(
                alacritty_terminal::term::Config::default(),
                &TermSize::new(columns.max(2).into(), rows.max(1).into()),
                Replies(Arc::clone(&replies)),
            )),
            changed: watch::channel(()).0,
            finished: watch::channel(false).0,
            replies,
        }
    }
    /// The folder this shell started in.
    pub fn folder(&self) -> &str {
        &self.folder
    }
    /// The time a kept shell started, in Unix seconds.
    pub fn opened_at(&self) -> Option<u64> {
        self.opened_at
    }

    /// The foreground program of a running kept shell, as the machine last
    /// listed it. Some machines can't name it.
    pub fn listed_program(&self) -> Option<String> {
        lock(&self.program).clone().filter(|_| !self.ended())
    }

    /// Shell number within the session.
    pub fn number(&self) -> usize {
        self.number
    }
    fn end(&self) {
        lock(&self.input).take();
        lock(&self.control).take();
        self.finished.send_replace(true);
        self.changed.send_replace(());
    }
    /// A kept shell can lose input without ending. See [`Self::changes`].
    pub fn attached(&self) -> bool {
        lock(&self.input).is_some()
    }
    /// Whether the last output has been read and no new attachment will follow.
    pub fn ended(&self) -> bool {
        (self.exited && self.stop_reader.get().is_none()) || *self.finished.borrow()
    }
    /// Wait until the last output has been read.
    pub async fn wait_ended(&self) {
        let mut finished = self.finished.subscribe();
        if !self.ended() {
            let _ = finished.changed().await;
        }
    }
    /// Coalesced updates; the app draws the latest screen once per frame.
    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
    /// Read the grid and its selection together.
    pub fn screen<R>(&self, read: impl FnOnce(&mut Term<Replies>) -> R) -> R {
        read(&mut lock(&self.screen))
    }
    /// Refresh the foreground job at the time of an explicit close, even
    /// when the shell has no live stream on this device.
    /// # Errors
    /// If the machine cannot verify the current job, do not close the shell.
    pub async fn check_foreground(&self) -> Result<ShellForeground, String> {
        let Some(id) = self.id.as_ref() else {
            return Ok(ShellForeground::Running(self.foreground().await));
        };
        let link = self.machine.upgrade().ok_or("Machine unavailable")?;
        let daemon = link.daemon(&link.id).map_err(|e| e.to_string())?;
        Ok(daemon
            .shells()
            .ok_or("Shells unavailable")?
            .list()
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|s| s.shell.id == *id && s.end.is_none())
            .map_or(ShellForeground::Gone, |s| {
                ShellForeground::Running(s.program)
            }))
    }
    /// The program at the terminal, when the daemon can tell.
    pub async fn foreground(&self) -> Option<String> {
        let Some(ask) = lock(&self.control).as_ref().map(ShellControl::foreground) else {
            return lock(&self.program).clone();
        };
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
    /// Pin delayed input (a paste confirmation or held key) to this attachment.
    pub fn writer(self: &Arc<Self>) -> Option<impl Fn(&[u8]) + use<>> {
        let terminal = Arc::clone(self);
        let input = Arc::downgrade(lock(&self.input).as_ref()?);
        Some(move |bytes: &[u8]| {
            if let Some(input) = input.upgrade() {
                terminal.send(&input, bytes);
            }
        })
    }
    /// Send a key to this shell, never a replacement.
    pub fn write(&self, bytes: &[u8]) {
        if let Some(input) = lock(&self.input).as_ref() {
            self.send(input, bytes);
        }
    }
    fn send(&self, input: &ShellInput, bytes: &[u8]) {
        input.write(bytes);
        if let Ok(mut screen) = self.screen.try_lock() {
            if screen.grid().display_offset() != 0 {
                screen.scroll_display(Scroll::Bottom);
                self.changed.send_replace(());
            }
        }
    }
}
