//! A machine's files and folders, read and made, its forge CLI, and a
//! terminal's shell there, through its daemon's host calls (`rho/host/*`,
//! `rho/fs/*`, `rho/forge/*`, rho 3.11 on; `rho/host/shell/*`, rho 3.12
//! on), whichever way rho-ui
//! reaches that daemon: its local socket, ssh, or `rho-ui serve`. Each call
//! is one request on the connection already open; what is too big for one
//! answer comes on a host stream, which [`Host`] reads to its end and
//! closes if its caller stops waiting.
//!
//! A path a host call names travels as text, so a path that isn't UTF-8
//! can't be asked about. Paths are spelled as the daemon's machine spells
//! them, which rho-ui's callers already do.
//!
//! The machine's login environment, from `rho/host/info`, is also what a
//! connection's sessions run in elsewhere; on this machine they run in
//! rho-ui's own, with the login PATH's folders first
//! ([`local_environment`]).

use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::Engine as _;
use futures::channel::oneshot;
use rho_protocol::{
    methods::{self, Method},
    Client, ClientEnvironment, ClientError, DaemonFeature, FrameError, FsIsFileParams,
    FsLookParams, FsLookResponse, FsMakeFolderParams, FsRead, FsReadContent, FsReadParams,
    FsRemoveEmptyFolderParams, FsWrite, FsWriteOver, FsWriteParams, HelloResponse, HostInfo,
    HostInfoParams, HostPath, HostStreamCloseParams, HostStreamEnd, HostStreamId,
    HostStreamReadParams, FS_READ_INLINE_MAX_BYTES,
};

use crate::{daemon::MACHINE_DEADLINE, exec, prompt::mebibytes, DaemonError};

mod forge;
mod git;
mod shell;

pub use forge::{ForgeFetchError, OpenedChanges, PullRequestChanges};
pub use git::Patch;
pub use shell::{
    HostShell, ShellControl, ShellEnded, ShellError, ShellInput, ShellOutput, Shells, MAX_SHELLS,
};

/// The most bytes one stream read asks for. The daemon holds at most
/// 1 MiB of a stream that no read took yet (rho-protocol's
/// `host_streams.rs`), so a read never gets more than that; asking for it
/// takes all the daemon has in one round trip.
pub(crate) const READ_BYTES: NonZeroU32 = NonZeroU32::new(1 << 20).expect("1 MiB isn't zero");

/// A machine's files, folders, git repositories, forge CLI and terminals,
/// through its daemon. Cheap to clone: it shares the daemon's connection,
/// and goes with it.
#[derive(Clone)]
pub struct Host {
    client: Arc<Client>,
    /// The machine, once known ([`Host::info`]): it holds until the daemon
    /// restarts, which ends this connection.
    info: Arc<Mutex<Option<Arc<HostInfo>>>>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host").finish_non_exhaustive()
    }
}

/// Why a host call failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    /// The daemon refused the call, in its words, or the connection is
    /// gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
    /// A path that isn't UTF-8, which no host call can name.
    #[error("{} isn't UTF-8, so Rho can't look at it", .0.display())]
    Unnamable(PathBuf),
    /// A text over what one message to the daemon holds.
    #[error(
        "The text is {} as Rho gets it. The limit is {}.",
        mebibytes(*.observed),
        mebibytes(*.limit)
    )]
    TooLong {
        /// The most bytes a message holds.
        limit: usize,
        /// How many this one would take.
        observed: usize,
    },
    /// An answer this rho-ui can't read, as a newer daemon's.
    #[error("Rho answered in a way Rho UI doesn't know; update Rho UI.")]
    Unknown,
}

impl HostError {
    /// Whether the call may have been carried out, with its answer lost on
    /// the way.
    #[must_use]
    pub fn loses_answer(&self) -> bool {
        matches!(
            self,
            Self::Daemon(
                DaemonError::Closed
                    | DaemonError::Unreachable(_)
                    | DaemonError::Offline(_)
                    | DaemonError::Stopping(_)
            )
        )
    }
}

impl From<ClientError> for HostError {
    fn from(error: ClientError) -> Self {
        Self::Daemon(error.into())
    }
}

/// The files [`Host::files`] listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    /// Each file's path from the folder, `/` between its parts.
    pub paths: Vec<String>,
    /// The list stopped at the limit asked for, with more left.
    pub truncated: bool,
}

/// What [`Host::read`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostFile {
    /// A file, through any symlink, of no more than the limit read.
    Bytes(Vec<u8>),
    /// A file larger than the limit read.
    TooLarge,
    /// Nothing is there, or something other than a file.
    Gone,
}

/// How [`Host::write`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostWrite {
    /// The file holds the text: written now, or found to hold it already.
    Written,
    /// Something other than what the caller said is there; nothing was
    /// written.
    Changed,
    /// The caller said a file is there, and none is; nothing was written.
    Gone,
}

/// A file [`Host::read_whole`] reads, piece by piece as it comes, so a
/// caller can write it out and tell how far along it is. Dropping it
/// closes its stream, which stops the read on the machine.
pub struct WholeFile {
    size: u64,
    rest: Rest,
}

/// The SHA-256 of `bytes`, in lowercase hex, which names a version of a
/// file a save replaces.
#[must_use]
pub fn file_digest(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        // Writing to a String can't fail.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// What of a [`WholeFile`] is still to come.
enum Rest {
    /// What came in the answer itself.
    Inline(Vec<u8>),
    Stream(Pieces),
    Done,
}

impl std::fmt::Debug for WholeFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WholeFile")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl WholeFile {
    /// How big the file was when it opened; one that grows or shrinks as
    /// it is read comes as it reads.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The next piece, at most 1 MiB, or `None` once all of it came.
    ///
    /// # Errors
    ///
    /// Fails with the daemon's words if reading the file failed partway,
    /// and if the connection is gone.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, HostError> {
        match std::mem::replace(&mut self.rest, Rest::Done) {
            Rest::Inline(bytes) => Ok(Some(bytes)),
            Rest::Stream(mut pieces) => {
                let piece = pieces.next(ReadMode::KeepPrefix).await?;
                if piece.is_some() {
                    self.rest = Rest::Stream(pieces);
                }
                Ok(piece)
            }
            Rest::Done => Ok(None),
        }
    }
}

/// What a host stream carried.
struct Streamed {
    /// What it carried, whole.
    bytes: Vec<u8>,
    /// It stopped at the limit its call asked for, with more left.
    truncated: bool,
}

/// The machine `client`'s daemon runs on: `hello`'s, where the hello asked
/// for it (rho 3.12, over a bridge), else asked with
/// `rho/host/info` (rho 3.11), which the daemon must answer within
/// `limit`. Every ask goes through here. Call it on the I/O runtime.
///
/// # Errors
///
/// Fails if the daemon refuses the call, doesn't answer within `limit`,
/// or the connection is gone.
pub(crate) async fn machine_info(
    client: &Client,
    hello: Option<&HostInfo>,
    limit: Duration,
) -> Result<HostInfo, DaemonError> {
    if let Some(info) = hello {
        return Ok(info.clone());
    }
    let params = HostInfoParams::default();
    let asked = client.request::<methods::HostInfoMethod>(&params);
    exec::within(limit, asked)
        .await
        .map_err(|_| {
            DaemonError::Unreachable(format!(
                "Rho didn't say which machine it runs on within {} s",
                limit.as_secs()
            ))
        })?
        .map_err(DaemonError::from)
}

/// The machine `client`'s daemon runs on, as [`machine_info`] gives it;
/// `None` from a daemon before rho 3.11, which serves no host calls. What
/// a connection reads its sessions' environment from, over a bridge and
/// on this machine alike.
///
/// # Errors
///
/// As [`machine_info`].
pub(crate) async fn served_machine_info(
    client: &Client,
    hello: &HelloResponse,
    limit: Duration,
) -> Result<Option<HostInfo>, DaemonError> {
    if client.daemon_features().contains(&DaemonFeature::Host) {
        machine_info(client, hello.host_info.as_ref(), limit)
            .await
            .map(Some)
    } else {
        Ok(None)
    }
}

/// The environment the sessions of a daemon on this machine run in:
/// this process's, `process`, with its PATH made the folders of the login
/// shell's, `login_path`, then those of its own the login one lacks, each
/// once. rho-ui started from the desktop has the desktop session's PATH,
/// without what the login profile adds, such as mise's shims, where rho
/// looks for an agent's program, such as Claude Code's `claude-agent-acp`.
/// Only PATH comes from the login shell: a key a profile exports would
/// otherwise override the user's sign-in. An empty entry, which would
/// make the working directory a place to find programs in, is left out.
/// With no login PATH, it is `process`. Unix only: Windows has no login
/// shell.
#[cfg(local)]
pub(crate) fn local_environment(
    process: ClientEnvironment,
    login_path: Option<&str>,
) -> ClientEnvironment {
    let Some(login_path) = login_path else {
        return process;
    };
    let own_path = process
        .iter()
        .find(|(name, _)| *name == "PATH")
        .map_or_default(|(_, path)| path.to_owned());
    let mut entries: Vec<&str> = Vec::new();
    for entry in login_path.split(':').chain(own_path.split(':')) {
        if !entry.is_empty() && !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    let path = ("PATH".to_owned(), entries.join(":"));
    process
        .into_iter()
        .filter(|(name, _)| name != "PATH")
        .chain([path])
        .collect()
}

/// The environment the sessions of a page's daemon run in: that of its
/// `rho-ui serve`, `server`, and the variables only `login` has, whose shell
/// started from almost nothing. PATH is the login folders the server's lacks,
/// then the server's.
pub(crate) fn served_environment(
    server: ClientEnvironment,
    login: ClientEnvironment,
) -> ClientEnvironment {
    let folders = |environment: &ClientEnvironment| -> Vec<String> {
        let path = environment.iter().find(|(name, _)| *name == "PATH");
        let folders = path.into_iter().flat_map(|(_, path)| path.split(':'));
        folders
            .filter(|folder| !folder.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (own, mut path) = (folders(&server), folders(&login));
    path.retain(|folder| !own.contains(folder));
    path.extend(own);
    let path = ("PATH".to_owned(), path.join(":"));
    login.into_iter().chain(server).chain([path]).collect()
}

impl Host {
    /// The host calls of the daemon `client` reaches, for one that serves
    /// them ([`crate::DaemonInfo::serves_host`]).
    /// `info` is the machine, where the hello's answer said it.
    pub(crate) fn new(client: &Arc<Client>, info: Option<HostInfo>) -> Self {
        Self {
            client: Arc::clone(client),
            info: Arc::new(Mutex::new(info.map(Arc::new))),
        }
    }

    /// What the machine is: its home, rho's home, and its login
    /// environment (`machine_info`), at most once per connection. Free
    /// where the hello's answer said it (rho 3.12, over a bridge); else
    /// one `rho/host/info`, which the daemon must answer within a minute
    /// (`MACHINE_DEADLINE`).
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the call, doesn't answer in time, or
    /// the connection is gone.
    pub async fn info(&self) -> Result<Arc<HostInfo>, HostError> {
        self.info_within(MACHINE_DEADLINE).await
    }

    /// [`Self::info`], where the daemon must answer within `limit`.
    async fn info_within(&self, limit: Duration) -> Result<Arc<HostInfo>, HostError> {
        if let Some(info) = self.cached_info() {
            return Ok(info);
        }
        let client = Arc::clone(&self.client);
        let info = exec::on_io(async move { machine_info(&client, None, limit).await }).await??;
        let info = Arc::new(info);
        *self
            .info
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&info));
        Ok(info)
    }

    fn cached_info(&self) -> Option<Arc<HostInfo>> {
        self.info
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Resolves `resolve` to its real path and project, and lists
    /// `list`'s subfolders, each if given, in one call.
    ///
    /// # Errors
    ///
    /// Fails if a path isn't UTF-8, the daemon refuses the call, or the
    /// connection is gone. Neither part failing fails the call: each says
    /// what it found.
    pub async fn look(
        &self,
        resolve: Option<&Path>,
        list: Option<&Path>,
    ) -> Result<FsLookResponse, HostError> {
        let params = FsLookParams::new(
            resolve.map(host_path).transpose()?,
            list.map(host_path).transpose()?,
        );
        Ok(self.client.request::<methods::FsLook>(&params).await?)
    }

    /// The files in `folder`, as many as `limit` bytes of their paths
    /// hold: in a git work tree, those git tracks that are there and those
    /// it doesn't ignore; elsewhere every file.
    ///
    /// # Errors
    ///
    /// Fails if `folder` isn't UTF-8 or isn't a folder, the listing fails
    /// partway, or the connection is gone.
    pub async fn files(&self, folder: &Path, limit: u64) -> Result<Files, HostError> {
        let params = rho_protocol::FsFilesParams::new(host_path(folder)?, limit);
        let listed = self
            .opening::<methods::FsFiles>(params, |listed| Some(listed.stream.clone()))
            .await?;
        let Streamed { bytes, truncated } = self.read_stream(listed.stream).await?;
        // Each path is ended by a NUL.
        let paths = bytes
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect();
        Ok(Files { paths, truncated })
    }

    /// Reads the file at `path`, from `folder` when relative, if it holds
    /// at most `limit` bytes.
    ///
    /// # Errors
    ///
    /// Fails if a path isn't UTF-8, `folder` isn't a folder, the file
    /// can't be read, or the connection is gone.
    pub async fn read(&self, folder: &Path, path: &str, limit: u64) -> Result<HostFile, HostError> {
        let read = self.fs_read(host_path(folder)?, path, limit).await?;
        let content = match read {
            FsRead::Gone => return Ok(HostFile::Gone),
            FsRead::File { content, .. } => content,
            _ => return Err(HostError::Unknown),
        };
        match content {
            FsReadContent::Inline { data, truncated } => {
                if truncated {
                    return Ok(HostFile::TooLarge);
                }
                Ok(decode_within(&data, FS_READ_INLINE_MAX_BYTES, limit)?
                    .map_or(HostFile::TooLarge, HostFile::Bytes))
            }
            FsReadContent::Stream { stream } => {
                let file = self
                    .pieces(stream)
                    .collect(ReadMode::WholeWithin(limit))
                    .await?;
                Ok(if file.truncated {
                    HostFile::TooLarge
                } else {
                    HostFile::Bytes(file.bytes)
                })
            }
            _ => Err(HostError::Unknown),
        }
    }

    /// Opens the file at `path`, absolute, to read whole however big it
    /// is ([`WholeFile`]); `None` if nothing is there, or something other
    /// than a file.
    ///
    /// # Errors
    ///
    /// Fails if `path` has no folder, the file can't be read, or the
    /// connection is gone.
    pub async fn read_whole(&self, path: &str) -> Result<Option<WholeFile>, HostError> {
        // The daemon takes the folder a path is in; an absolute path holds
        // its own: `/` or a drive's root, as `C:/`, for a file at the top.
        let folder = match path.rfind('/') {
            Some(end) if path[..end].is_empty() || path[..end].ends_with(':') => &path[..=end],
            Some(end) => &path[..end],
            None => return Err(HostError::Unnamable(PathBuf::from(path))),
        };
        let read = self.fs_read(HostPath::new(folder), path, u64::MAX).await?;
        let (size, content) = match read {
            FsRead::Gone => return Ok(None),
            FsRead::File { size, content, .. } => (size, content),
            _ => return Err(HostError::Unknown),
        };
        let rest = match content {
            FsReadContent::Inline { data, .. } => Rest::Inline(decode(&data)?),
            FsReadContent::Stream { stream } => Rest::Stream(self.pieces(stream)),
            _ => return Err(HostError::Unknown),
        };
        Ok(Some(WholeFile { size, rest }))
    }

    /// Asks for the file at `path`, from `folder` when relative, up to
    /// `limit` bytes: as much inline as the daemon carries, which spares a
    /// small file a stream read's round trip, and the rest as a stream.
    async fn fs_read(&self, folder: HostPath, path: &str, limit: u64) -> Result<FsRead, HostError> {
        let params =
            FsReadParams::new(folder, HostPath::new(path), limit, FS_READ_INLINE_MAX_BYTES);
        self.opening::<methods::FsReadMethod>(params, |read| match read {
            FsRead::File {
                content: FsReadContent::Stream { stream },
                ..
            } => Some(stream.clone()),
            _ => None,
        })
        .await
        .map_err(HostError::from)
    }

    /// Saves `text` as the whole file at `path`, from `folder` when
    /// relative, if what is there is what `over` says. Call it only of a
    /// daemon that serves it ([`crate::DaemonInfo::writes_files`]).
    ///
    /// # Errors
    ///
    /// Fails if `folder` isn't UTF-8 or a folder, the file can't be
    /// written, `text` is too long for one message to the daemon, or the
    /// connection is gone, which may be after the text was written
    /// ([`HostError::loses_answer`]).
    pub async fn write(
        &self,
        folder: &Path,
        path: &str,
        text: String,
        over: FsWriteOver,
    ) -> Result<HostWrite, HostError> {
        let params = FsWriteParams::new(host_path(folder)?, HostPath::new(path), text, over);
        match self.client.request::<methods::FsWriteMethod>(&params).await {
            Ok(FsWrite::Written { .. }) => Ok(HostWrite::Written),
            Ok(FsWrite::Changed) => Ok(HostWrite::Changed),
            Ok(FsWrite::Gone) => Ok(HostWrite::Gone),
            Ok(_) => Err(HostError::Unknown),
            // Found before any of it was sent.
            Err(ClientError::Frame(FrameError::LineTooLong { limit, observed })) => {
                Err(HostError::TooLong { limit, observed })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Which of `paths`, absolute, are files, through any symlink, in
    /// their order.
    ///
    /// # Errors
    ///
    /// Fails if the daemon refuses the call or the connection is gone.
    pub async fn is_file(&self, paths: &[String]) -> Result<Vec<bool>, HostError> {
        let paths = paths.iter().map(HostPath::new).collect();
        let checked = self
            .client
            .request::<methods::FsIsFile>(&FsIsFileParams::new(paths))
            .await?;
        Ok(checked.is_file)
    }

    /// Makes a folder in `parent`, made with its parents if missing: the
    /// first of `name`, `name-2`, `name-3`, … that nothing holds, or
    /// `parent` itself without a `name`. Returns it, resolved.
    ///
    /// # Errors
    ///
    /// Fails if `parent` isn't UTF-8, the folder can't be made, or the
    /// connection is gone.
    pub async fn make_folder(
        &self,
        parent: &Path,
        name: Option<&str>,
    ) -> Result<PathBuf, HostError> {
        let params = FsMakeFolderParams::new(host_path(parent)?, name.map(str::to_owned));
        let made = self
            .client
            .request::<methods::FsMakeFolder>(&params)
            .await?;
        Ok(PathBuf::from(made.path.as_str()))
    }

    /// Removes the folder at `path` if it is empty.
    ///
    /// # Errors
    ///
    /// Fails if `path` isn't UTF-8, the folder isn't empty or can't be
    /// removed, or the connection is gone.
    pub async fn remove_empty_folder(&self, path: &Path) -> Result<(), HostError> {
        let params = FsRemoveEmptyFolderParams::new(host_path(path)?);
        self.client
            .request::<methods::FsRemoveEmptyFolder>(&params)
            .await?;
        Ok(())
    }

    /// Asks `M`, whose answer may name a stream, as `stream_of` finds it,
    /// so that the stream is closed even if the caller stops waiting
    /// before the answer comes: the request goes on without it, and closes
    /// the stream it answers with. Once answered, [`Self::read_stream`]
    /// closes it if dropped.
    ///
    /// # Errors
    ///
    /// The client's error if the daemon refuses the call or the connection
    /// is gone, for a caller that tells refusals apart by their code.
    async fn opening<M>(
        &self,
        params: M::Params,
        stream_of: fn(&M::Result) -> Option<HostStreamId>,
    ) -> Result<M::Result, ClientError>
    where
        M: Method,
        M::Params: Send + Sync + 'static,
        M::Result: Send + 'static,
    {
        let client = Arc::clone(&self.client);
        let (answer, answered) = oneshot::channel();
        exec::spawn_io(async move {
            let result = client.request::<M>(&params).await;
            // A successful send can still be dropped before the caller polls again.
            let guard = OpenStream {
                stream: result.as_ref().ok().and_then(stream_of),
                client,
            };
            let _ = answer.send((result, guard));
        });
        let (result, mut guard) = answered.await.map_err(|_| ClientError::Closed)?;
        guard.stream = None;
        result
    }

    /// Reads `stream` to its end. Dropping the future closes the stream,
    /// which stops the work that feeds it on the machine.
    ///
    /// # Errors
    ///
    /// Fails with the daemon's words if the work feeding the stream
    /// failed, and if the connection is gone.
    async fn read_stream(&self, stream: HostStreamId) -> Result<Streamed, HostError> {
        self.pieces(stream).collect(ReadMode::KeepPrefix).await
    }

    fn pieces(&self, stream: HostStreamId) -> Pieces {
        Pieces {
            open: OpenStream {
                client: Arc::clone(&self.client),
                stream: Some(stream),
            },
            offset: 0,
            truncated: false,
        }
    }
}

/// A host stream, read a piece at a time.
struct Pieces {
    open: OpenStream,
    /// How much of it came.
    offset: u64,
    /// It stopped at the limit its call asked for, with more left.
    truncated: bool,
}

#[derive(Clone, Copy)]
enum ReadMode {
    WholeWithin(u64),
    KeepPrefix,
}

impl Pieces {
    async fn collect(mut self, mode: ReadMode) -> Result<Streamed, HostError> {
        let mut bytes = Vec::new();
        while let Some(piece) = self.next(mode).await? {
            bytes.extend(piece);
        }
        Ok(Streamed {
            bytes,
            truncated: self.truncated,
        })
    }

    /// The next piece, or `None` once the stream ended.
    ///
    /// # Errors
    ///
    /// Fails with the daemon's words if the work feeding the stream
    /// failed, and if the connection is gone.
    async fn next(&mut self, mode: ReadMode) -> Result<Option<Vec<u8>>, HostError> {
        let Some(stream) = self.open.stream.clone() else {
            return Ok(None);
        };
        let remaining = match mode {
            ReadMode::WholeWithin(limit) => limit,
            ReadMode::KeepPrefix => u64::MAX,
        } - self.offset;
        // An exact fit may still need a final empty read carrying the end.
        let ask = u32::try_from(remaining)
            .unwrap_or(u32::MAX)
            .clamp(1, READ_BYTES.get());
        let params = HostStreamReadParams::new(
            stream,
            self.offset,
            NonZeroU32::new(ask).expect("at least one byte"),
        );
        let read = self
            .open
            .client
            .request::<methods::HostStreamRead>(&params)
            .await?;
        let needs_offset = self
            .open
            .client
            .daemon_features()
            .contains(&DaemonFeature::HostStreamQueuedReads);
        if read
            .offset
            .map_or(needs_offset, |offset| offset != self.offset)
            || (read.data.is_empty() && read.end.is_none())
        {
            return Err(HostError::Unknown);
        }
        if let Some(end) = read.end {
            // The daemon closed it with its last read.
            self.open.stream = None;
            match end {
                HostStreamEnd::Done => {}
                HostStreamEnd::Truncated => {
                    self.truncated = true;
                    if matches!(mode, ReadMode::WholeWithin(_)) {
                        return Ok(None);
                    }
                }
                HostStreamEnd::Failed { message, .. } => {
                    return Err(DaemonError::Refused(message).into());
                }
                HostStreamEnd::Closed => return Err(DaemonError::Closed.into()),
                _ => return Err(HostError::Unknown),
            }
        }
        let Some(piece) = decode_within(&read.data, READ_BYTES.get(), remaining)? else {
            self.truncated = true;
            return Ok(None);
        };
        self.offset += u64::try_from(piece.len()).map_err(|_| HostError::Unknown)?;
        Ok(Some(piece))
    }
}

/// A stream not read to its end, which closes on the daemon when dropped,
/// as when its reader stops waiting.
struct OpenStream {
    client: Arc<Client>,
    stream: Option<HostStreamId>,
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        if let Some(stream) = self.stream.take() {
            let client = Arc::clone(&self.client);
            exec::spawn_io(async move { close(&client, stream).await });
        }
    }
}

/// Closes `stream` on the daemon, which stops the work feeding it.
async fn close(client: &Client, stream: HostStreamId) {
    let params = HostStreamCloseParams::new(stream);
    // A connection that went closed its streams with it.
    let _ = client.request::<methods::HostStreamClose>(&params).await;
}

/// `path` as a host call names it.
///
/// # Errors
///
/// [`HostError::Unnamable`] for a path that isn't UTF-8.
fn host_path(path: &Path) -> Result<HostPath, HostError> {
    path.to_str()
        .map(HostPath::new)
        .ok_or_else(|| HostError::Unnamable(path.to_path_buf()))
}

/// `None` for caller excess; a malformed reply is an error. Base64's
/// decoded length estimate overcounts by up to two bytes of padding.
fn decode_within(data: &str, max_bytes: u32, remaining: u64) -> Result<Option<Vec<u8>>, HostError> {
    let cap = remaining.min(u64::from(max_bytes));
    let excess = if remaining == cap {
        Ok(None)
    } else {
        Err(HostError::Unknown)
    };
    let cap = usize::try_from(cap).map_err(|_| HostError::Unknown)?;
    let estimate = base64::decoded_len_estimate(data.len());
    if estimate.saturating_sub(2) > cap {
        return excess;
    }
    let mut bytes = vec![0; estimate.min(cap)];
    match base64::engine::general_purpose::STANDARD.decode_slice(data, &mut bytes) {
        Ok(len) => {
            bytes.truncate(len);
            Ok(Some(bytes))
        }
        Err(base64::DecodeSliceError::OutputSliceTooSmall) => excess,
        Err(base64::DecodeSliceError::DecodeError(_)) => Err(HostError::Unknown),
    }
}

/// The bytes `data`, base64 on the wire, carries.
///
/// # Errors
///
/// [`HostError::Unknown`] if it isn't base64.
pub(crate) fn decode(data: &str) -> Result<Vec<u8>, HostError> {
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| HostError::Unknown)
}

#[cfg(all(test, local))]
mod tests {
    use rho_protocol::ClientEnvironment;

    use super::local_environment;

    /// An environment of `variables`.
    fn env(variables: &[(&str, &str)]) -> ClientEnvironment {
        variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// Where the hello didn't say the machine, asking for it fails within
    /// its limit when the daemon never answers, saying what it waited on
    /// and how long, rather than holding the caller forever.
    #[test]
    fn a_daemon_that_never_says_its_machine_fails_the_ask_within_the_limit() {
        use std::time::Duration;

        use rho_protocol::methods::HOST_INFO;

        use crate::{
            fake_bridge::FakeBridge,
            fake_daemon::{FakeDaemon, Script},
            BridgeTarget, Daemon, DaemonError, DaemonTarget,
        };

        const TOKEN: &str =
            "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
        let daemon = FakeDaemon::start(Script::default());
        let bridge = FakeBridge::start(daemon.socket(), TOKEN);
        bridge.as_before_3_12();
        let target = BridgeTarget::with_token(bridge.address(), TOKEN.parse().expect("a token"));
        smol::block_on(async {
            let (daemon, _events) = Daemon::connect(DaemonTarget::Bridge(target))
                .await
                .expect("the fake daemon answers through the bridge");
            bridge.swallow(HOST_INFO);
            let host = daemon.host().expect("a daemon that serves host calls");
            match host.info_within(Duration::from_secs(1)).await {
                Err(super::HostError::Daemon(DaemonError::Unreachable(why))) => {
                    assert_eq!(why, "Rho didn't say which machine it runs on within 1 s");
                }
                other => panic!("a daemon that doesn't answer, not {other:?}"),
            }
        });
        assert_eq!(bridge.asked(HOST_INFO), 2, "the connect's, then the host's");
    }

    /// A local daemon's sessions find a program on the login PATH first,
    /// then on rho-ui's own, each folder once; every other variable is
    /// rho-ui's; and without a login PATH they get rho-ui's environment
    /// as it is.
    #[test]
    fn a_local_environment_takes_its_path_from_the_login_shell_first() {
        let shims = "/home/me/.local/share/mise/shims";
        let login = format!("{shims}:/usr/bin:{shims}");
        let desktop = "/usr/bin:/opt/desktop/bin:/usr/bin";
        let cases = [
            (
                "the login PATH first, then rho-ui's extra folders, each once",
                env(&[("PATH", desktop), ("EDITOR", "code")]),
                Some(login.as_str()),
                env(&[
                    ("PATH", &format!("{shims}:/usr/bin:/opt/desktop/bin")),
                    ("EDITOR", "code"),
                ]),
            ),
            (
                "rho-ui without a PATH, and no empty entry",
                env(&[("EDITOR", "code")]),
                Some("::/usr/bin:"),
                env(&[("PATH", "/usr/bin"), ("EDITOR", "code")]),
            ),
            (
                "no login PATH: rho-ui's environment, as it is",
                env(&[("PATH", desktop), ("EDITOR", "code")]),
                None,
                env(&[("PATH", desktop), ("EDITOR", "code")]),
            ),
        ];
        // As lists: an environment's `Debug` hides its values.
        let listed = |environment: ClientEnvironment| environment.into_iter().collect::<Vec<_>>();
        for (case, process, login, expected) in cases {
            assert_eq!(
                listed(local_environment(process, login)),
                listed(expected),
                "{case}"
            );
        }
    }
}
