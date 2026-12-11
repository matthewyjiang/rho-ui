//! The fake daemon's reads of a session's commands from their files,
//! `rho/session/commands/refresh`.
//!
//! [`FakeDaemon::write_template`] writes a prompt template file, which no
//! session lists until a refresh reads its files again: then it lists
//! `/prompt:<name>` after its other commands, and its attached clients get
//! its options when the list changed, as rho sends them; the fake sends
//! them before the answer.
//! With [`Script::command_refresh`] [`CommandRefresh::Missing`] it is a
//! daemon from before the method, which answers `MethodNotFound`; with
//! [`CommandRefresh::Failing`] every read fails, as when a file can't be
//! read.

use rho_protocol::{
    CommandAudience, CommandKind, ErrorCode, RpcError, SessionCommand,
    SessionCommandsRefreshParams, SessionCommandsRefreshResponse, SessionEvent,
    SESSION_COMMANDS_REFRESH,
};

use super::{FakeDaemon, Script, State};

/// Why every read fails with [`CommandRefresh::Failing`].
pub const UNREAD_COMMANDS: &str = "could not read ~/.rho/prompts: permission denied";

/// How the fake daemon answers `rho/session/commands/refresh`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandRefresh {
    /// It reads the files again.
    #[default]
    Served,
    /// As a daemon from before rho 3.19: it answers `MethodNotFound`.
    Missing,
    /// Every read fails with [`UNREAD_COMMANDS`].
    Failing,
}

/// The fake daemon's command files.
#[derive(Debug)]
pub(super) struct FakeCommands {
    refresh: CommandRefresh,
    /// The prompt templates written, in the order written.
    templates: Vec<String>,
    /// How many reads were asked for, answered or not.
    reads: usize,
}

impl FakeCommands {
    pub(super) fn new(script: &Script) -> Self {
        Self {
            refresh: script.command_refresh,
            templates: Vec::new(),
            reads: 0,
        }
    }
}

/// `/prompt:<name>` for each of `templates`, as a session lists them.
pub(super) fn template_commands(templates: &[String]) -> impl Iterator<Item = SessionCommand> + '_ {
    templates.iter().map(|name| SessionCommand {
        name: format!("prompt:{name}"),
        kind: CommandKind::Slash,
        description: format!("The {name} template"),
        audience: CommandAudience::Everyone,
        input_hint: None,
    })
}

impl State {
    pub(super) fn refresh_commands(
        &mut self,
        params: &SessionCommandsRefreshParams,
    ) -> Result<SessionCommandsRefreshResponse, RpcError> {
        self.commands.reads += 1;
        match self.commands.refresh {
            CommandRefresh::Served => {}
            CommandRefresh::Missing => {
                return Err(RpcError::new(
                    ErrorCode::MethodNotFound,
                    format!("unknown method {SESSION_COMMANDS_REFRESH}"),
                ))
            }
            CommandRefresh::Failing => {
                return Err(RpcError::new(ErrorCode::InternalError, UNREAD_COMMANDS))
            }
        }
        let templates = self.commands.templates.clone();
        let session = self.session(&params.session)?;
        let changed = session.settings.templates != templates;
        session.settings.templates = templates;
        let options = session.settings.options();
        if changed {
            session.publish(SessionEvent::OptionsChanged {
                options: Box::new(options.clone()),
            });
        }
        Ok(SessionCommandsRefreshResponse::new(options.commands))
    }
}

impl FakeDaemon {
    /// Writes prompt template `name`, which a session lists once a refresh
    /// of its commands reads it.
    pub fn write_template(&self, name: &str) {
        self.service.lock().commands.templates.push(name.to_owned());
    }

    /// How many reads of a session's commands clients asked for.
    pub fn command_reads(&self) -> usize {
        self.service.lock().commands.reads
    }
}
