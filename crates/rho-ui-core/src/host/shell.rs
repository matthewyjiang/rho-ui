//! A terminal's shell on a machine, through its daemon (`rho/host/shell/*`,
//! rho 3.12 on): the user's login shell under a pseudo-terminal there,
//! whichever way rho-ui reaches the daemon, this machine's included.
//!
//! [`Shells::open`] starts it: a task on the I/O runtime opens it, then
//! reads what it prints off its host stream into [`ShellOutput`], and sends
//! what [`ShellInput`] and [`ShellControl`] ask, side by side. Input goes
//! without waiting for the daemon's answer to the input before it, in the
//! order typed, as rho-protocol's client writes requests in the order they
//! were first polled; the daemon hands them to the shell in that order. A
//! paste goes [`INPUT_BYTES`] at a time, each once the one before was
//! answered, so it never holds the connection for longer than one.
//!
//! What it prints comes on reads that wait on the daemon for it: three at
//! once on a daemon that queues them (`host_stream_queued_reads`), so an
//! echo finds a read waiting there rather than one crossing the link,
//! else one.
//!
//! The output stream is the shell's life: [`ShellControl`] or
//! [`ShellOutput`] going closes it. For a kept shell this detaches the
//! stream; otherwise the daemon hangs up on the shell.
//! Unread output waits in the daemon (64 KiB, rho-protocol's interactive
//! pacing) and then in the shell, never on the connection, so a terminal
//! that stops reading holds up nothing else.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    convert::Infallible,
    future::Future,
    num::NonZeroU16,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::Poll,
    time::Duration,
};

use futures::{
    future::{self, Either},
    stream::{FuturesOrdered, FuturesUnordered},
    FutureExt as _, StreamExt as _,
};
use rho_protocol::{
    methods, Client, ClientEnvironment, DaemonFeature, ErrorCode, HostShellAttachParams,
    HostShellEndParams, HostShellForegroundParams, HostShellInputParams, HostShellListParams,
    HostShellOpenParams, HostShellResizeParams, HostStreamEnd, HostStreamId, HostStreamReadParams,
    KeptShell, ListedShell,
};
use tokio::sync::{mpsc, oneshot};

use super::{decode, host_path, Host, HostError, OpenStream, READ_BYTES};
use crate::{exec, DaemonError};

/// Reads of the shell's output that wait for the terminal, each at most
/// the 64 KiB the daemon holds of a shell's stream: up to 1 MiB, which the
/// terminal takes in one frame (`OUTPUT_QUEUE` in rho-ui's terminal, whose
/// receipt this shares).
const OUTPUT_QUEUE: usize = 16;

/// The most input bytes that wait on the daemon's answer at once, and so
/// the most one input carries: a longer paste goes as several, in order,
/// each once the one before was answered. What waits goes ahead of every
/// later request on the connection, a session's prompt or this terminal's
/// next read included, so it is what the daemon holds of a shell's
/// output: 64 KiB crosses plane wifi (25 to 75 KB/s, rho-ui's slow-link
/// study) in 0.9 to 2.6 s, and a 65 ms link at 1 MB/s. Keys typed alone
/// never wait on one another.
const INPUT_BYTES: usize = 64 * 1024;

/// How long input the daemon refused as full ([`ErrorCode::ShellInputFull`],
/// past about 12 MiB the shell hasn't read) first waits before it is
/// offered again: a program that reads at all drains 12 MiB in seconds.
/// Each refusal in a row doubles the wait, up to [`FULL_RETRY_MAX`].
const FULL_RETRY: Duration = Duration::from_millis(100);

/// The longest refused input waits before it is offered again, so a
/// program that never reads, as `sleep` in the foreground, costs one
/// [`INPUT_BYTES`] offer every 6.4 s (14 KB/s once base64), not ten a
/// second.
const FULL_RETRY_MAX: Duration = Duration::from_millis(6400);

/// A terminal's shell on a machine, through its daemon: what it prints,
/// where to type, its terminal's size and life, and how it ended.
#[derive(Debug)]
pub struct HostShell {
    /// What it prints. Dropping it hangs up on the shell.
    pub output: ShellOutput,
    /// What it reads; clones go to the same shell.
    pub input: ShellInput,
    /// The size of its terminal. Dropping it hangs up on the shell.
    pub control: ShellControl,
    /// How it ended.
    pub ended: ShellEnded,
}

/// What a [`HostShell`] prints, as the daemon sends it.
#[derive(Debug)]
pub struct ShellOutput(mpsc::Receiver<(u64, Vec<u8>)>);

impl ShellOutput {
    /// The next bytes the shell printed; `None` once it is done printing.
    pub async fn recv(&mut self) -> Option<Vec<u8>> {
        self.recv_at().await.map(|(_, bytes)| bytes)
    }

    /// The absolute offset and bytes. An offset past the next byte expected
    /// means the shell printed more than the machine could keep.
    pub async fn recv_at(&mut self) -> Option<(u64, Vec<u8>)> {
        self.0.recv().await
    }
}

/// Types into a [`HostShell`], in the order called, and in order with its
/// [`ShellControl`]'s resizes. Clones go to the same shell, and don't keep
/// it running.
#[derive(Clone, Debug)]
pub struct ShellInput(mpsc::UnboundedSender<Request>);

impl ShellInput {
    /// Sends `bytes` to the shell, as typed. Does nothing once it is gone.
    pub fn write(&self, bytes: &[u8]) {
        for piece in bytes.chunks(INPUT_BYTES) {
            let _ = self.0.send(Request::Write(piece.to_vec()));
        }
    }
}

/// Sizes a [`HostShell`]'s terminal, and owns the shell's life: dropping it
/// closes the shell's stream at once, without sending the input still
/// queued, and the daemon hangs up on the shell, as on a terminal closed.
#[derive(Debug)]
pub struct ShellControl {
    requests: mpsc::UnboundedSender<Request>,
    /// Where [`Self::foreground`] asks, for a daemon that names it.
    foreground: Option<mpsc::UnboundedSender<oneshot::Sender<Option<String>>>>,
    /// Never sent: the shell's task hangs up when it is dropped.
    _owner: oneshot::Sender<Infallible>,
    /// Its machine's room for it, freed as it is dropped, on the thread
    /// that drops it, so the terminal's room shows free the moment it
    /// closes. `None` for one refused as there was none.
    _slot: Option<Slot>,
}

impl ShellControl {
    /// Tells the shell its terminal is now `columns` by `rows`, each at
    /// least 1; the daemon resizes the pseudo-terminal, which signals the
    /// program in it. Does nothing once the shell is gone.
    pub fn resize(&self, columns: u16, rows: u16) {
        let _ = self.requests.send(Request::Resize {
            columns: NonZeroU16::new(columns).unwrap_or(NonZeroU16::MIN),
            rows: NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN),
        });
    }

    /// The name of the program in the foreground of the shell's terminal,
    /// such as `vim`, or the shell's own at its prompt, as the machine
    /// names it, without control characters. `None` when the machine
    /// doesn't say: its rho is before 3.12's `host_shell_foreground`, it
    /// runs Windows, a job runs whose leader exited, or the shell is gone.
    /// Each call is a request to the daemon: ask every few seconds, not on
    /// every key.
    pub fn foreground(&self) -> impl Future<Output = Option<String>> + Send + 'static {
        let (answer, answered) = oneshot::channel();
        let asked = self
            .foreground
            .as_ref()
            .is_some_and(|asks| asks.send(answer).is_ok());
        async move {
            if !asked {
                return None;
            }
            answered.await.ok().flatten()
        }
    }
}

/// Why a [`HostShell`] ended other than by exiting. Each holds why, in
/// words for people.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShellError {
    /// It never ran: [`MAX_SHELLS`] run already, the connection is gone,
    /// the connection has as many streams open as the daemon allows, or
    /// the daemon couldn't start it.
    #[error("{0}")]
    NotStarted(String),
    /// It ran, then its connection went, the daemon lost its
    /// pseudo-terminal, or rho-ui lost its task.
    #[error("{0}")]
    Stopped(String),
}

/// How a [`HostShell`] ended.
#[derive(Debug)]
pub struct ShellEnded(oneshot::Receiver<Result<(), ShellError>>);

impl ShellEnded {
    /// Waits for the shell to end: it exited, a signal killed it, or its
    /// [`ShellControl`] or [`ShellOutput`] went. A job it left running in
    /// the background doesn't hold it.
    ///
    /// # Errors
    ///
    /// [`ShellError::NotStarted`] if it couldn't start, and
    /// [`ShellError::Stopped`] if it stopped for another reason than its
    /// own.
    pub async fn wait(self) -> Result<(), ShellError> {
        self.0.await.unwrap_or_else(|_| {
            Err(ShellError::Stopped(
                "the task that ran it in Rho UI stopped unexpectedly".to_owned(),
            ))
        })
    }
}

/// What a [`ShellInput`] or [`ShellControl`] asks of the shell.
#[derive(Debug)]
pub(crate) enum Request {
    Write(Vec<u8>),
    Resize {
        columns: NonZeroU16,
        rows: NonZeroU16,
    },
}

impl Request {
    /// The input bytes it carries.
    fn bytes(&self) -> usize {
        match self {
            Self::Write(bytes) => bytes.len(),
            Self::Resize { .. } => 0,
        }
    }
}

/// The most terminals rho-ui runs at once on one machine. Each holds one
/// of the connection's 64 host streams for its whole life, which file
/// reads, diffs and forge fetches share; rho sized that budget
/// (`HOST_STREAM_LIMIT`) for at most 10 terminals and 5 scripts, the
/// limit sshd's default `MaxSessions` set on terminals over ssh before.
pub const MAX_SHELLS: usize = 10;

/// A machine's terminals, through a daemon that runs them (`host_shell`,
/// rho 3.12 on): [`crate::Daemon::shells`]. Cheap to clone: it shares the
/// daemon's connection, and goes with it, and its clones count the same
/// running shells.
#[derive(Clone, Debug)]
pub struct Shells {
    host: Host,
    /// How many of its shells run, or their terminals hold them: [`Slot`]s
    /// taken.
    running: Arc<AtomicUsize>,
    /// The environment the daemon's sessions get from this client: on this
    /// machine this process's, its PATH the login shell's folders first
    /// ([`crate::host::local_environment`]), the login one elsewhere.
    environment: Arc<ClientEnvironment>,
    /// How a shell's output is read.
    reads: Reads,
    /// Whether the daemon names a shell's foreground program
    /// (`host_shell_foreground`).
    names_foreground: bool,
    keeps: bool,
}

/// How a shell's output is read: one read waiting on the daemon at a time,
/// or several queued behind one another (`host_stream_queued_reads`).
#[derive(Clone, Copy, Debug)]
enum Reads {
    One,
    Queued,
    // A forward jump is a gap, never an earlier read still in flight.
    Kept(u64),
}

impl Reads {
    /// How many wait at once: as many as the daemon queues. Over a 65 ms
    /// link, with keys typed 30 ms apart, the echo came back in 104 to 107
    /// ms (p50) with one waiting, 85 with two, and 73 to 74 with three,
    /// where ssh takes 67 (rho-protocol's `HOST_STREAM_READS_WAITING`).
    fn waiting(self) -> usize {
        match self {
            Self::One | Self::Kept(_) => 1,
            Self::Queued => usize::try_from(methods::HOST_STREAM_READS_WAITING).unwrap_or(1),
        }
    }
}

impl Shells {
    /// The terminals of `host`, whose daemon names `features`, sharing
    /// `environment` with the daemon's sessions: `None` if it runs none
    /// (`host_shell`).
    pub(crate) fn new(
        host: Host,
        environment: Arc<ClientEnvironment>,
        features: &BTreeSet<DaemonFeature>,
    ) -> Option<Self> {
        let reads = if features.contains(&DaemonFeature::HostStreamQueuedReads) {
            Reads::Queued
        } else {
            Reads::One
        };
        features.contains(&DaemonFeature::HostShell).then(|| Self {
            host,
            running: Arc::default(),
            environment,
            reads,
            keeps: features.contains(&DaemonFeature::HostKeptShells),
            names_foreground: features.contains(&DaemonFeature::HostShellForeground),
        })
    }

    /// Starts the user's login shell in `dir` on the machine, under a
    /// pseudo-terminal there of `grid`, columns by rows, that is a `term`
    /// (`TERM`, such as `xterm-256color`). It runs in the environment the
    /// daemon's sessions get from this client, as a terminal opened from
    /// this rho-ui would, with `variables`, such as `COLORTERM`, over it.
    /// Returns at once: the shell starts on the I/O runtime, and
    /// [`HostShell::ended`] says if it couldn't, as when [`MAX_SHELLS`] run
    /// already ([`Self::refusal`]). It ends when it exits, the connection
    /// goes, or [`HostShell::control`] goes.
    pub fn open(
        &self,
        dir: &Path,
        term: &str,
        (columns, rows): (u16, u16),
        variables: Vec<(String, String)>,
    ) -> HostShell {
        self.spawn(
            Start::Open(self.params(dir, term, (columns, rows), variables)),
            None,
        )
    }

    fn params(
        &self,
        dir: &Path,
        term: &str,
        (columns, rows): (u16, u16),
        variables: Vec<(String, String)>,
    ) -> Result<HostShellOpenParams, HostError> {
        host_path(dir).map(|cwd| {
            HostShellOpenParams::new(
                cwd,
                term,
                NonZeroU16::new(columns).unwrap_or(NonZeroU16::MIN),
                NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN),
            )
            // The daemon sets `variables` after `TERM`, so `term` goes
            // last, over any `TERM` rho-ui itself was started with.
            .with_variables(
                ClientEnvironment::clone(&self.environment)
                    .into_iter()
                    .chain(variables)
                    .chain([("TERM".to_owned(), term.to_owned())])
                    .collect::<ClientEnvironment>(),
            )
        })
    }

    /// Whether this daemon advertises shells that survive disconnects.
    pub fn keeps_shells(&self) -> bool {
        self.keeps
    }

    /// As [`Self::open`], asking a capable daemon to keep the shell. Only a
    /// returned window proves the machine will keep it.
    /// # Errors
    /// Returns the machine's refusal if the shell could not start.
    pub async fn open_kept(
        &self,
        dir: &Path,
        term: &str,
        grid: (u16, u16),
        variables: Vec<(String, String)>,
    ) -> Result<(HostShell, Option<KeptShell>), ShellError> {
        let mut params = self
            .params(dir, term, grid, variables)
            .map_err(|e| ShellError::NotStarted(e.to_string()))?;
        params.keep = self.keeps;
        self.connect(Start::Open(Ok(params))).await
    }

    /// Shells kept for this device, including any unread endings.
    /// # Errors
    /// Returns the machine's refusal or the connection error.
    pub async fn list(&self) -> Result<Vec<ListedShell>, HostError> {
        if !self.keeps {
            return Ok(Vec::new());
        }
        Ok(self
            .host
            .client
            .request::<methods::HostShellList>(&HostShellListParams::new())
            .await?
            .shells)
    }

    /// Take over `id` starting at the next byte not yet applied to the screen.
    /// # Errors
    /// Returns the refusal if the shell is gone or cannot be reached.
    pub async fn attach(
        &self,
        id: String,
        offset: u64,
    ) -> Result<(HostShell, KeptShell), ShellError> {
        if !self.keeps {
            return Err(ShellError::NotStarted("Shell ended".into()));
        }
        let (shell, window) = self
            .connect(Start::Attach(HostShellAttachParams::new(id, offset)))
            .await?;
        Ok((
            shell,
            window.ok_or_else(|| ShellError::NotStarted("Shell ended".into()))?,
        ))
    }

    /// Stop the shell, even if detached, and discard its retained output.
    /// # Errors
    /// Returns the machine's refusal or the connection error.
    pub async fn end(&self, id: String) -> Result<(), HostError> {
        if !self.keeps {
            return Err(
                DaemonError::Refused("This version of Rho cannot keep shells".into()).into(),
            );
        }
        self.host
            .client
            .request::<methods::HostShellEnd>(&HostShellEndParams::new(id))
            .await?;
        Ok(())
    }

    async fn connect(&self, start: Start) -> Result<(HostShell, Option<KeptShell>), ShellError> {
        let (tx, rx) = oneshot::channel();
        let shell = self.spawn(start, Some(tx));
        let Ok(window) = rx.await else {
            shell.ended.wait().await?;
            return Err(ShellError::NotStarted("Shell ended".into()));
        };
        Ok((shell, window))
    }

    fn spawn(
        &self,
        start: Start,
        started: Option<oneshot::Sender<Option<KeptShell>>>,
    ) -> HostShell {
        let (printed, output) = mpsc::channel(OUTPUT_QUEUE);
        let (input, mut requests) = mpsc::unbounded_channel();
        let (owner, disowned) = oneshot::channel();
        let (end, ended) = oneshot::channel();
        let (foreground, mut asks) = mpsc::unbounded_channel();
        let slot = Slot::take(&self.running);
        let refused = slot.is_none();
        let shell = HostShell {
            output: ShellOutput(output),
            input: ShellInput(input.clone()),
            control: ShellControl {
                requests: input,
                foreground: self.names_foreground.then_some(foreground),
                _owner: owner,
                _slot: slot,
            },
            ended: ShellEnded(ended),
        };
        let host = self.host.clone();
        let reads = self.reads;
        exec::spawn_io(async move {
            let ran = async {
                if refused {
                    return Err(ShellError::NotStarted(at_limit()));
                }
                host.run_shell((start, started), reads, &printed, &mut requests, &mut asks)
                    .await
            };
            let ended = futures::select_biased! {
                ended = ran.fuse() => ended,
                // The terminal went. Dropping `ran` closes the shell's
                // stream, detaching a kept shell.
                _ = disowned.fuse() => Ok(()),
                () = printed.closed().fuse() => Ok(()),
            };
            let _ = end.send(ended);
        });
        shell
    }

    /// Why [`Self::open`] would refuse another shell, as the user reads
    /// it: [`MAX_SHELLS`] run already. `None` while it wouldn't.
    pub fn refusal(&self) -> Option<String> {
        (self.running.load(Ordering::Acquire) >= MAX_SHELLS).then(at_limit)
    }
}

/// Why [`Shells::open`] refuses a shell past [`MAX_SHELLS`].
fn at_limit() -> String {
    format!("{MAX_SHELLS} terminals are open there already")
}

/// One of [`MAX_SHELLS`], held by a shell's [`ShellControl`].
#[derive(Debug)]
struct Slot(Arc<AtomicUsize>);

impl Slot {
    /// Takes one of `running`'s, if one is free.
    fn take(running: &Arc<AtomicUsize>) -> Option<Self> {
        running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
                (taken < MAX_SHELLS).then_some(taken + 1)
            })
            .ok()
            .map(|_| Self(Arc::clone(running)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

enum Start {
    Open(Result<HostShellOpenParams, HostError>),
    Attach(HostShellAttachParams),
}

impl Host {
    /// Opens the shell `params` asks for, then reads what it prints into
    /// `printed`, as `reads` says, sends it `requests`, and answers `asks`
    /// for its foreground program, until it ends or every request's
    /// sender went, as the terminal did. Dropped, it closes the shell's
    /// stream, detaching a kept shell.
    ///
    /// # Errors
    ///
    /// As [`ShellEnded::wait`].
    async fn run_shell(
        &self,
        (start, started): (Start, Option<oneshot::Sender<Option<KeptShell>>>),
        reads: Reads,
        printed: &mpsc::Sender<(u64, Vec<u8>)>,
        requests: &mut mpsc::UnboundedReceiver<Request>,
        asks: &mut mpsc::UnboundedReceiver<oneshot::Sender<Option<String>>>,
    ) -> Result<(), ShellError> {
        let offset = match &start {
            Start::Open(_) => 0,
            Start::Attach(p) => p.offset,
        };
        let opened = match start {
            Start::Open(params) => {
                self.opening::<methods::HostShellOpen>(
                    params.map_err(|error| ShellError::NotStarted(error.to_string()))?,
                    |r| Some(r.shell.clone()),
                )
                .await
            }
            Start::Attach(params) => {
                self.opening::<methods::HostShellAttach>(params, |r| Some(r.shell.clone()))
                    .await
            }
        }
        .map_err(|error| ShellError::NotStarted(DaemonError::from(error).to_string()))?;
        let reads = match &opened.kept {
            Some(window) => Reads::Kept(offset.max(window.first)),
            None => reads,
        };
        if let Some(started) = started {
            let _ = started.send(opened.kept);
        }
        let mut open = OpenStream {
            client: Arc::clone(&self.client),
            stream: Some(opened.shell.clone()),
        };
        // Only the shell's stream says it ended: the senders and askers go
        // with the terminal, which `open_shell`'s task sees itself, and a
        // daemon that names no foreground program has no askers at all.
        let serve = async {
            futures::join!(
                send(&self.client, &opened.shell, requests),
                name_foreground(&self.client, &opened.shell, asks),
            );
            future::pending().await
        };
        futures::select_biased! {
            ended = self.print(&mut open, &opened.shell, reads, printed).fuse() => ended,
            ended = serve.fuse() => ended,
        }
    }

    /// Reads `shell`'s stream, which `open` holds, into `printed` until it
    /// ends or the reader goes, with as many reads waiting as `reads` says.
    /// Queued reads may be answered out of order, so each answer's bytes go
    /// on once those before them did, by where its answer says they start.
    ///
    /// # Errors
    ///
    /// [`ShellError::Stopped`] if the daemon lost the shell or the
    /// connection went.
    async fn print(
        &self,
        open: &mut OpenStream,
        shell: &HostStreamId,
        reads: Reads,
        printed: &mpsc::Sender<(u64, Vec<u8>)>,
    ) -> Result<(), ShellError> {
        let mut waiting = FuturesUnordered::new();
        // Where the bytes passed on so far end.
        let mut taken = if let Reads::Kept(start) = reads {
            start
        } else {
            0
        };
        // Answers that came before those ahead of them, by where they start.
        let mut ahead: BTreeMap<u64, (Vec<u8>, Option<HostStreamEnd>)> = BTreeMap::new();
        loop {
            while waiting.len() < reads.waiting() {
                let params = HostStreamReadParams::new(shell.clone(), taken, READ_BYTES);
                let params = match reads {
                    Reads::One | Reads::Kept(_) => params,
                    Reads::Queued => params.queued(),
                };
                let client = Arc::clone(&self.client);
                waiting.push(async move {
                    let read = client.request::<methods::HostStreamRead>(&params).await;
                    (params.offset, read)
                });
            }
            let (asked, read) = waiting.select_next_some().await;
            let read =
                read.map_err(|error| ShellError::Stopped(DaemonError::from(error).to_string()))?;
            let at = match (read.offset, reads) {
                (Some(at), _) => at,
                // A daemon that queues no reads answers where it was asked.
                (None, Reads::One | Reads::Kept(_)) => asked,
                // A queued read that found the stream gone after another
                // answered its end, which that answer carries.
                (None, Reads::Queued) => continue,
            };
            let bytes =
                decode(&read.data).map_err(|error| ShellError::Stopped(error.to_string()))?;
            if bytes.is_empty() && read.end.is_none() {
                continue;
            }
            if matches!(reads, Reads::Kept(_)) {
                taken = at;
            }
            ahead.insert(at, (bytes, read.end));
            while let Some((bytes, end)) = ahead.remove(&taken) {
                let offset = taken;
                taken += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                if !bytes.is_empty() && printed.send((offset, bytes)).await.is_err() {
                    // The reader went, and the terminal with it.
                    return Ok(());
                }
                let Some(end) = end else { continue };
                // The daemon closed it with its last read.
                open.stream = None;
                return match end {
                    HostStreamEnd::Exited { .. } | HostStreamEnd::Signaled { .. } => Ok(()),
                    HostStreamEnd::Failed { message, .. } => Err(ShellError::Stopped(message)),
                    HostStreamEnd::Closed => {
                        Err(ShellError::Stopped(DaemonError::Closed.to_string()))
                    }
                    _ => Err(ShellError::Stopped(HostError::Unknown.to_string())),
                };
            }
        }
    }
}

/// An input or resize the daemon answered: what it asked, and whether
/// the daemon refused it as full.
struct Answer {
    request: Request,
    full: bool,
}

/// Sends `requests` to `shell` in order, each without waiting for the
/// answer to the one before while those waiting carry no more than
/// [`INPUT_BYTES`] between them, until every sender is gone.
///
/// Input the daemon refuses as full goes again, before anything not yet
/// sent, after [`FULL_RETRY`] and longer for each refusal in a row. What
/// was sent behind it, at most [`INPUT_BYTES`] of it, may have been taken
/// already: the daemon judges each input on its own size, so a short one
/// can fit where a refused one didn't. Only a shell that hasn't read 12 MiB
/// of what it was sent gets there.
async fn send(
    client: &Arc<Client>,
    shell: &HostStreamId,
    requests: &mut mpsc::UnboundedReceiver<Request>,
) {
    // Not sent yet, in order; refused input goes back to the front.
    let mut queued: VecDeque<Request> = VecDeque::new();
    let mut waiting = FuturesOrdered::new();
    let mut waiting_bytes = 0;
    // Refused since the last offer, in order, to offer again once nothing
    // sent before them waits.
    let mut refused: Vec<Request> = Vec::new();
    let mut retry = FULL_RETRY;
    loop {
        while refused.is_empty() {
            let Some(next) = queued.front() else { break };
            if !waiting.is_empty() && waiting_bytes + next.bytes() > INPUT_BYTES {
                break;
            }
            let request = queued.pop_front().expect("queued has a front");
            waiting_bytes += request.bytes();
            let mut answer = Box::pin(ask(Arc::clone(client), shell.clone(), request));
            // rho-protocol's client queues a request's write on its first
            // poll, so polling each once as it comes writes them in order.
            waiting.push_back(match futures::poll!(answer.as_mut()) {
                Poll::Pending => Either::Left(answer),
                Poll::Ready(answer) => Either::Right(future::ready(answer)),
            });
        }
        if waiting.is_empty() && !refused.is_empty() {
            let _ = exec::within(retry, future::pending::<()>()).await;
            retry = (retry * 2).min(FULL_RETRY_MAX);
            for request in refused.drain(..).rev() {
                queued.push_front(request);
            }
            continue;
        }
        futures::select_biased! {
            answer = waiting.select_next_some() => {
                let Answer { request, full } = answer;
                waiting_bytes -= request.bytes();
                if full {
                    refused.push(request);
                } else if refused.is_empty() {
                    retry = FULL_RETRY;
                }
            }
            request = requests.recv().fuse() => {
                let Some(request) = request else { break };
                queued.push_back(request);
            }
        }
    }
}

/// Answers each of `asks` with the name of the program in the foreground
/// of `shell`'s terminal, as the daemon says, until every asker is gone.
async fn name_foreground(
    client: &Client,
    shell: &HostStreamId,
    asks: &mut mpsc::UnboundedReceiver<oneshot::Sender<Option<String>>>,
) {
    while let Some(answer) = asks.recv().await {
        // Its asker stopped waiting, as for an Enter followed by another.
        if answer.is_closed() {
            continue;
        }
        let params = HostShellForegroundParams::new(shell.clone());
        let program = client
            .request::<methods::HostShellForeground>(&params)
            .await
            .ok()
            .and_then(|named| named.program)
            .map(|program| {
                program
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
            })
            .filter(|program| !program.trim().is_empty());
        let _ = answer.send(program);
    }
}

/// Sends `request` to `shell`, and waits for its answer.
async fn ask(client: Arc<Client>, shell: HostStreamId, request: Request) -> Answer {
    let answered = match &request {
        Request::Write(bytes) => client
            .request::<methods::HostShellInput>(&HostShellInputParams::new(shell, bytes))
            .await
            .map(drop),
        Request::Resize { columns, rows } => client
            .request::<methods::HostShellResize>(&HostShellResizeParams::new(
                shell, *columns, *rows,
            ))
            .await
            .map(drop),
    };
    let full =
        matches!(&answered, Err(error) if error.error_code() == Some(ErrorCode::ShellInputFull));
    Answer { request, full }
}
