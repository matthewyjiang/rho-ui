//! Scripted shells. Only the attachment belongs to a connection.

use std::sync::{Arc, Mutex};

use rho_protocol::{
    Caller, ErrorCode, HostPath, HostShellAttachParams, HostShellListResponse, HostShellOpenParams,
    HostShellOpenResponse, HostStreamId, KeptShell, ListedShell, RpcError,
};
use tokio::sync::Notify;

use super::{lock, FakeShells};
use crate::fake_daemon::FakeDaemon;

impl FakeDaemon {
    /// Advertises kept shells from the next hello. They run no program:
    /// tests supply output and inspect input, even across [`Self::crash`].
    pub fn enable_kept_shells(&self) {
        self.service.lock().host.shells.kept.get_or_insert_default();
    }

    /// Appends output to a kept shell, even while detached.
    ///
    /// # Panics
    /// If `id` isn't a kept shell on this machine.
    pub fn print_shell(&self, id: &str, bytes: &[u8]) {
        let mut state = self.service.lock();
        let shell = state.host.shells.script(id);
        let mut output = lock(&shell.output);
        output.bytes.extend_from_slice(bytes);
        shell.info.next = output.first
            + u64::try_from(output.bytes.len()).expect("shell output fits a protocol offset");
        drop(output);
        shell.changed.notify_waiters();
    }

    /// Names the program in the foreground of a kept shell, which has none
    /// until then.
    ///
    /// # Panics
    /// If `id` isn't a kept shell on this machine.
    pub fn run_in_shell(&self, id: &str, program: &str) {
        self.service.lock().host.shells.script(id).program = Some(program.to_owned());
    }

    /// Leave a final status for the next reader, as when a job finishes offline.
    /// # Panics
    /// If `id` isn't a kept shell on this machine.
    pub fn exit_shell(&self, id: &str) {
        let mut state = self.service.lock();
        let shell = state.host.shells.script(id);
        lock(&shell.output).end = Some(rho_protocol::HostStreamEnd::exited(0));
        shell.changed.notify_waiters();
    }

    /// Forget a shell and its output, as after the detached lifetime passes.
    pub fn expire_shell(&self, id: &str) {
        if let Some(shells) = self.service.lock().host.shells.kept.as_mut() {
            shells.end(id);
        }
    }

    /// Simulate a burst that pushed the reader behind the retained window.
    /// # Panics
    /// If `id` isn't a kept shell on this machine.
    pub fn skip_shell_output(&self, id: &str, missed: u64) {
        let mut state = self.service.lock();
        let shell = state.host.shells.script(id);
        let mut output = lock(&shell.output);
        output.bytes.clear();
        output.first = shell.info.next + missed;
        shell.info.first = output.first;
        shell.info.next = output.first;
    }

    /// Refusals left from [`Self::refuse_shell_input`]. Wait for this to
    /// decrease before cutting the connection with keys still pending.
    pub fn remaining_shell_refusals(&self) -> usize {
        self.service.lock().host.shells.refuse_input
    }

    /// All bytes accepted by a kept shell across its attachments.
    ///
    /// # Panics
    /// If `id` isn't a kept shell on this machine.
    pub fn shell_input(&self, id: &str) -> Vec<u8> {
        self.service.lock().host.shells.script(id).input.clone()
    }
}

impl FakeShells {
    fn script(&mut self, id: &str) -> &mut Shell {
        self.kept
            .as_mut()
            .and_then(|kept| kept.find(id))
            .unwrap_or_else(|| panic!("no kept shell {id}"))
    }
}

#[derive(Debug, Default)]
pub(in crate::fake_daemon) struct Shells {
    serial: u64,
    running: Vec<Shell>,
}

#[derive(Debug, Default)]
struct Output {
    end: Option<rho_protocol::HostStreamEnd>,
    first: u64,
    bytes: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct Shell {
    pub(super) info: KeptShell,
    cwd: HostPath,
    opened_at: u64,
    pub(super) program: Option<String>,
    pub(super) input: Vec<u8>,
    output: Arc<Mutex<Output>>,
    changed: Arc<Notify>,
    attachment: Option<Attachment>,
}

#[derive(Debug)]
struct Attachment {
    caller: Caller,
    stream: HostStreamId,
    closed: tokio::task::JoinHandle<bool>,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.caller.close_stream(&self.stream);
    }
}

pub(super) fn unsupported() -> RpcError {
    RpcError::new(ErrorCode::MethodNotFound, "kept shells not supported")
}

pub(super) fn attached<'a>(
    shells: &'a mut FakeShells,
    caller: &Caller,
    stream: &HostStreamId,
) -> Option<&'a mut Shell> {
    shells.kept.as_mut()?.running.iter_mut().find(|shell| {
        shell
            .attachment
            .as_ref()
            .is_some_and(|a| a.caller.connection == caller.connection && a.stream == *stream)
    })
}

impl Shells {
    pub(super) fn len(&self) -> usize {
        self.running.len()
    }

    fn find(&mut self, id: &str) -> Option<&mut Shell> {
        self.running.iter_mut().find(|shell| shell.info.id == id)
    }

    pub(super) fn open(
        &mut self,
        caller: Caller,
        params: HostShellOpenParams,
    ) -> Result<HostShellOpenResponse, RpcError> {
        self.serial += 1;
        let mut shell = Shell {
            info: KeptShell::new(
                format!("shell-{}", self.serial),
                0,
                0,
                params.columns.get(),
                params.rows.get(),
            ),
            cwd: params.cwd,
            opened_at: self.serial,
            program: None,
            input: Vec::new(),
            output: Arc::default(),
            changed: Arc::default(),
            attachment: None,
        };
        let response = shell.attach(caller, 0)?;
        self.running.push(shell);
        Ok(response)
    }

    pub(super) fn list(&self) -> HostShellListResponse {
        HostShellListResponse::new(
            self.running
                .iter()
                .map(|shell| {
                    let attached = shell
                        .attachment
                        .as_ref()
                        .is_some_and(|a| !a.closed.is_finished());
                    let mut row = ListedShell::new(
                        shell.info.clone(),
                        shell.cwd.clone(),
                        shell.opened_at,
                        attached,
                    );
                    row.program.clone_from(&shell.program);
                    row.end.clone_from(&lock(&shell.output).end);
                    row
                })
                .collect(),
        )
    }

    pub(super) fn attach(
        &mut self,
        caller: Caller,
        params: &HostShellAttachParams,
    ) -> Result<HostShellOpenResponse, RpcError> {
        self.find(&params.id)
            .ok_or_else(|| RpcError::new(ErrorCode::InvalidParams, "unknown kept shell"))?
            .attach(caller, params.offset)
    }

    pub(super) fn end(&mut self, id: &str) {
        self.running.retain(|shell| shell.info.id != id);
    }
}

impl Shell {
    fn attach(&mut self, caller: Caller, offset: u64) -> Result<HostShellOpenResponse, RpcError> {
        if offset > self.info.next {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "offset past shell output",
            ));
        }
        let output = Arc::clone(&self.output);
        let (stream, closed) = caller.open_replay_stream(
            offset.max(self.info.first),
            Arc::clone(&self.changed),
            move |at, max| {
                let output = lock(&output);
                let at = at.max(output.first);
                let rest = output
                    .bytes
                    .get(usize::try_from(at - output.first).ok()?..)?;
                let end = if rest.len() <= max {
                    output.end.clone()
                } else {
                    None
                };
                (!rest.is_empty() || end.is_some())
                    .then(|| (at, rest[..rest.len().min(max)].to_vec(), end))
            },
        )?;
        self.attachment = Some(Attachment {
            caller,
            stream: stream.clone(),
            closed: tokio::spawn(closed),
        });
        let mut response = HostShellOpenResponse::new(stream);
        response.kept = Some(self.info.clone());
        Ok(response)
    }
}
