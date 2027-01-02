//! The fake daemon's host calls (`rho/host/info`, `rho/fs/*`; `rho/git/*`
//! and `rho/forge/*` are in [`super::git`] and [`super::forge`]), done on the
//! test's own files as rho does them on its machine, simply: a test makes
//! a folder or a repository in a temporary directory, and the app reads it
//! through the daemon. A test gives the machine's home and rho home
//! ([`super::FakeDaemon::set_home`], [`super::FakeDaemon::set_rho_home`]);
//! a daemon from before host calls
//! ([`HostMethods::Missing`]) names none of their features. Its terminals
//! are in [`super::shell`].

use std::{
    collections::BTreeSet,
    io::{ErrorKind, Read as _},
    path::{Path, PathBuf},
    process::Command,
};

use base64::Engine as _;
use rho_protocol::{
    Caller, ClientEnvironment, DaemonFeature, ErrorCode, FsFilesParams, FsFilesResponse,
    FsGitCheckout, FsIsFileParams, FsIsFileResponse, FsListing, FsLookParams, FsLookResponse,
    FsMakeFolderParams, FsMakeFolderResponse, FsRead, FsReadContent, FsReadParams,
    FsRemoveEmptyFolderParams, FsRemoveEmptyFolderResponse, FsResolved, FsService, FsSubfolder,
    FsWrite, FsWriteOver, FsWriteParams, GitHead, HostInfo, HostInfoParams, HostPath, HostService,
    HostStreamWriter, LoginStream, ReleaseChannel, RpcError, UpdateMethod,
};

use super::{
    forge::FakeForge,
    hold::{released, Answers},
    service::Fake,
    State,
};

/// The version a fake daemon without host calls says it runs: one from
/// before them.
pub const OLDER_RHO: &str = "3.10.0";

/// The version a fake daemon with host calls but no terminals says it
/// runs: one from before those.
pub const RHO_WITHOUT_SHELL: &str = "3.11.0";

/// The version a fake daemon that takes the forge's program from its
/// client says it runs: one from before it chose the forge itself.
pub const RHO_WITHOUT_FORGES: &str = "3.28.0";

/// The version a fake daemon that saves no files says it runs: one from
/// before it did.
pub const RHO_WITHOUT_WRITE: &str = "3.31.0";

/// Whether the fake daemon serves host calls, and updates its rho
/// ([`super::FakeUpdate`]), as rho does from 3.11, runs terminals, as from
/// 3.12, chooses forges, as from 3.29, saves files, as from 3.32, and reads
/// what pull requests change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostMethods {
    /// It names `host`, `host_fs`, `host_git`, `host_forge`, `host_shell`,
    /// `host_stream_queued_reads`, `host_shell_foreground`, `forges`,
    /// `host_fs_write`, `forge_diff` and `forge_show`, and serves those it has
    /// on the test's files.
    #[default]
    Served,
    /// As rho 3.31, of version [`RHO_WITHOUT_WRITE`]: it names them all but
    /// `host_fs_write`, `forge_diff` and `forge_show`.
    NoWrite,
    /// As rho 3.28, of version [`RHO_WITHOUT_FORGES`]: it names
    /// none of `host_fs_write`, `forge_diff`, `forge_show` and `forges`, and
    /// says of no pull request what can be done to it. It still serves those calls, which rho-ui
    /// doesn't make without the feature.
    NoForges,
    /// As rho main between its shell (rho#2301) and its queued reads
    /// (#2309): it names `host_shell` but neither
    /// `host_stream_queued_reads` nor `host_shell_foreground`.
    ShellAlone,
    /// As rho 3.11, of version [`RHO_WITHOUT_SHELL`]: it names them all but
    /// `host_shell`. It still serves the shell calls, which rho-ui doesn't
    /// make without the feature.
    NoShell,
    /// As a daemon before rho 3.11, of version [`OLDER_RHO`]: it names
    /// none. It still serves the
    /// calls, which rho-ui doesn't make without the features.
    Missing,
}

impl HostMethods {
    /// The version of rho the daemon says it is.
    pub(super) fn version(self) -> &'static str {
        match self {
            Self::Served | Self::ShellAlone => "9.9.9",
            Self::NoWrite => RHO_WITHOUT_WRITE,
            Self::NoForges => RHO_WITHOUT_FORGES,
            Self::NoShell => RHO_WITHOUT_SHELL,
            Self::Missing => OLDER_RHO,
        }
    }

    /// Adds the features the daemon names for its host calls: those of each
    /// older rho, and its own.
    pub(super) fn add_features(self, features: &mut BTreeSet<DaemonFeature>) {
        if self == Self::Missing {
            return;
        }
        features.extend([
            DaemonFeature::Host,
            DaemonFeature::HostFs,
            DaemonFeature::HostGit,
            DaemonFeature::HostForge,
            DaemonFeature::DaemonUpdate,
        ]);
        if self == Self::NoShell {
            return;
        }
        features.insert(DaemonFeature::HostShell);
        if self == Self::ShellAlone {
            return;
        }
        features.insert(DaemonFeature::HostStreamQueuedReads);
        features.insert(DaemonFeature::HostShellForeground);
        if self == Self::NoForges {
            return;
        }
        features.insert(DaemonFeature::Forges);
        if self == Self::Served {
            features.insert(DaemonFeature::HostFsWrite);
            features.insert(DaemonFeature::ForgeDiff);
            features.insert(DaemonFeature::ForgeShow);
        }
    }
}

/// What comes of the fake daemon's `rho/host/guest/install`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuestInstalls {
    /// As rho before 3.35: it neither names nor serves it.
    #[default]
    Missing,
    /// Its rho home then has a pack of the release asked for, or of
    /// [`NEWEST_PACK`], with its record.
    Works,
    /// It fails with this message.
    Fails(&'static str),
}

/// The release whose pack [`GuestInstalls::Works`] installs when none is
/// named.
pub const NEWEST_PACK: &str = "0.99.0";

/// What the fake daemon's machine is, for its host calls.
#[derive(Debug)]
pub(super) struct FakeHost {
    pub(super) methods: HostMethods,
    /// Its home, which `~` names there.
    pub(super) home: PathBuf,
    /// Its rho home, where leads and scratch sessions keep their folders.
    pub(super) rho_home: PathBuf,
    /// Its system, as Rust names it: this one's, until a test says another.
    pub(super) os: String,
    /// What installing a guest pack does.
    guest_installs: GuestInstalls,
    /// The release each guest pack install asked for.
    guest_packs_asked: Vec<Option<String>>,
    /// Its forges, and what was done through them.
    pub(super) forge: FakeForge,
    /// What its updater does.
    pub(super) update: super::FakeUpdate,
    /// How many updates clients started.
    pub(super) updates: usize,
    /// What it finds when asked whether a newer rho is out; `None` for a
    /// daemon that can't tell, as rho 3.11.0.
    pub(super) check: Option<super::FakeCheck>,
    /// How many times clients asked.
    pub(super) checks: usize,
    /// How its rho was installed, once it knows of Stable and the beta.
    pub(super) releases: Option<UpdateMethod>,
    /// The releases updates switched it to.
    pub(super) switches: Vec<ReleaseChannel>,
    /// Its terminals.
    pub(super) shells: super::shell::FakeShells,
    /// The environment a login shell there starts with
    /// ([`super::FakeDaemon::set_login_environment`]); none until a test
    /// gives one, as where the login shell printed nothing.
    pub(super) login_environment: ClientEnvironment,
}

impl FakeHost {
    pub(super) fn new(script: &super::Script) -> Self {
        Self {
            methods: script.host,
            home: PathBuf::from("/nonexistent/home"),
            rho_home: PathBuf::from("/nonexistent/rho"),
            os: std::env::consts::OS.to_owned(),
            guest_installs: script.guest_installs,
            guest_packs_asked: Vec::new(),
            forge: FakeForge::default(),
            update: super::FakeUpdate::default(),
            updates: 0,
            check: None,
            releases: None,
            switches: Vec::new(),
            checks: 0,
            shells: super::shell::FakeShells::default(),
            login_environment: ClientEnvironment::default(),
        }
    }
}

/// A host call that failed this time, saying why.
pub(super) fn failed(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::HostCallFailed, message)
}

pub(super) fn host_path(path: &Path) -> HostPath {
    HostPath::new(path.to_string_lossy())
}

pub(super) fn path(path: &HostPath) -> PathBuf {
    PathBuf::from(path.as_str())
}

/// Runs `work`, which touches the files, off the fake's one worker.
pub(super) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("the fake daemon's file work doesn't panic")
}

/// What `git` prints for `args` in `folder`, less its newline, when it
/// succeeds.
pub(super) fn git_line(folder: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .ok()?;
    let line = String::from_utf8(output.stdout).ok()?;
    output
        .status
        .success()
        .then(|| line.trim_end_matches('\n').to_owned())
}

/// The project `folder` belongs to, as rho finds it from the `.git` files
/// alone: its repository's main checkout, else the checkout it is in, else
/// itself.
pub(super) fn project(folder: &Path) -> PathBuf {
    let Some((top, git_dir)) = folder
        .ancestors()
        .find_map(|top| Some((top, git_dir(top)?)))
    else {
        return folder.to_path_buf();
    };
    let common = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => {
            crate::platform::canonicalize(&git_dir.join(common.trim())).unwrap_or(git_dir)
        }
        Err(_) => git_dir,
    };
    match common.parent() {
        Some(main) if common.file_name().is_some_and(|name| name == ".git") => main.to_path_buf(),
        _ => top.to_path_buf(),
    }
}

/// The git dir `folder`'s `.git` names, when it is a checkout's top: the
/// folder itself, or the one a `.git` file points to.
pub(super) fn git_dir(folder: &Path) -> Option<PathBuf> {
    let dot_git = folder.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let pointer = std::fs::read_to_string(&dot_git).ok()?;
    let dir = Path::new(pointer.strip_prefix("gitdir:")?.trim());
    Some(folder.join(dir))
}

/// What `folder`'s `.git` says its `HEAD` is, when it is a checkout's top.
pub(super) fn checkout(folder: &Path) -> Option<FsGitCheckout> {
    let head = std::fs::read_to_string(git_dir(folder)?.join("HEAD")).ok();
    let head = head.map(|head| match head.trim().strip_prefix("ref:") {
        Some(reference) => GitHead::Branch {
            reference: reference.trim().to_owned(),
        },
        None => GitHead::Detached {
            commit: head.trim().to_owned(),
        },
    });
    Some(FsGitCheckout::new(head))
}

fn list(folder: &Path) -> FsListing {
    match std::fs::metadata(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return FsListing::Gone,
        Ok(metadata) if !metadata.is_dir() => return FsListing::NotFolder,
        _ => {}
    }
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::PermissionDenied => return FsListing::Denied,
        Err(error) => {
            return FsListing::Failed {
                message: error.to_string(),
            }
        }
    };
    let subfolders = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_owned();
            Some(FsSubfolder::new(name, checkout(&path)))
        })
        .collect();
    FsListing::Listed {
        real: crate::platform::canonicalize(folder)
            .ok()
            .map(|real| host_path(&real)),
        subfolders,
    }
}

/// The files of `folder` as `rho/fs/files` streams them: what git sees in
/// a work tree, else every file under it.
fn files(folder: &Path) -> Vec<String> {
    let inside = git_line(folder, &["rev-parse", "--is-inside-work-tree"]);
    if inside.as_deref() == Some("true") {
        let listed = Command::new("git")
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .current_dir(folder)
            .output()
            .map_or_default(|output| output.stdout);
        return listed
            .split(|&byte| byte == 0)
            .filter_map(|path| std::str::from_utf8(path).ok())
            .filter(|path| !path.is_empty() && folder.join(path).exists())
            .map(str::to_owned)
            .collect();
    }
    let mut found = Vec::new();
    let mut unvisited = vec![PathBuf::new()];
    while let Some(dir) = unvisited.pop() {
        let Ok(entries) = std::fs::read_dir(folder.join(&dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = dir.join(entry.file_name());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                unvisited.push(path);
            } else if let Some(path) = path.to_str() {
                found.push(path.replace('\\', "/"));
            }
        }
    }
    found
}

/// How much of a streamed file read goes before
/// [`super::Answers::FileStreams`] holds the rest: what the daemon holds
/// unread on one stream (rho-protocol's `host_streams.rs`).
const FIRST_PIECE: usize = 1 << 20;

/// Writes `bytes` to a stream, then ends it with `end`: cut at its call's
/// limit, or whole.
pub(super) fn stream_out(mut writer: HostStreamWriter, bytes: Vec<u8>, end: fn(HostStreamWriter)) {
    tokio::spawn(async move {
        if writer.write(bytes).await.is_ok() {
            end(writer);
        }
    });
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; a read of the state has nothing to await"
)]
impl HostService for Fake {
    async fn guest_status(
        &self,
        _: Caller,
        _: rho_protocol::GuestStatusParams,
    ) -> Result<rho_protocol::GuestStatusResponse, RpcError> {
        self.lock().guest_status()
    }

    async fn guest_install(
        &self,
        _: Caller,
        params: rho_protocol::GuestInstallParams,
    ) -> Result<rho_protocol::GuestInstallResponse, RpcError> {
        let wait = self.lock().answer_holds.of(Answers::GuestInstalls).arrive();
        released(wait).await?;
        self.lock().install_guest_pack(params.version)
    }

    async fn guest_create(
        &self,
        _: Caller,
        params: rho_protocol::GuestCreateParams,
    ) -> Result<rho_protocol::GuestCreateResponse, RpcError> {
        let mut state = self.lock();
        let status = state.guest_status()?;
        if status.active.is_some() || status.pack_error.is_some() {
            return Err(failed("Cannot start sharing"));
        }
        let url = format!("{}/guest#test", params.origin);
        let grant = rho_protocol::GuestGrant::new(
            "first".into(),
            params.session,
            params.origin,
            params.access,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                + 3600,
        );
        if let Some(status) = &mut state.guest {
            status.active = Some(grant.clone());
        }
        Ok(rho_protocol::GuestCreateResponse::new(grant, url))
    }

    async fn guest_revoke(
        &self,
        _: Caller,
        params: rho_protocol::GuestRevokeParams,
    ) -> Result<rho_protocol::GuestRevokeResponse, RpcError> {
        let mut state = self.lock();
        let status = state
            .guest
            .as_mut()
            .ok_or_else(|| failed("Guest hosting not advertised"))?;
        if status
            .active
            .as_ref()
            .is_some_and(|grant| grant.id == params.id)
        {
            status.active = None;
        }
        Ok(rho_protocol::GuestRevokeResponse::default())
    }

    async fn export_session(
        &self,
        _: Caller,
        params: rho_protocol::SessionExportBeginParams,
    ) -> Result<rho_protocol::TranscriptStream, RpcError> {
        // Two data parts and their receipt can be queued in the same UI turn.
        let (reply, read) = tokio::sync::mpsc::channel(3);
        self.lock().pending_export = Some((params, reply));
        Ok(read)
    }

    fn uploads(&self) -> &impl rho_protocol::UploadService {
        self
    }

    async fn host_info(&self, _: Caller, _: HostInfoParams) -> Result<HostInfo, RpcError> {
        let state = self.lock();
        let mut info = HostInfo::new(
            host_path(&state.host.home),
            host_path(&state.host.rho_home),
            state.host.login_environment.clone(),
        );
        info.os.clone_from(&state.host.os);
        Ok(info)
    }

    fn fs(&self) -> &impl FsService {
        self
    }

    fn git(&self) -> &impl rho_protocol::GitService {
        self
    }

    fn forge(&self) -> &impl rho_protocol::ForgeService {
        self
    }

    fn shell(&self) -> &impl rho_protocol::ShellService {
        self
    }

    fn worktrees(&self) -> &impl rho_protocol::WorktreeService {
        self
    }

    fn devices(&self) -> &impl rho_protocol::DeviceService {
        self
    }

    fn triggers(&self) -> &impl rho_protocol::TriggerService {
        self
    }

    fn mesh(&self) -> &impl rho_protocol::MeshService {
        self
    }

    fn queue(&self) -> &impl rho_protocol::QueueService {
        self
    }

    fn bot(&self) -> &impl rho_protocol::BotService {
        self
    }

    fn mcp_status(&self) -> &impl rho_protocol::McpStatusService {
        self
    }

    async fn update(
        &self,
        caller: Caller,
        params: rho_protocol::DaemonUpdateParams,
    ) -> Result<rho_protocol::DaemonUpdateResponse, RpcError> {
        self.start_update(&caller, &params)
    }

    async fn update_result(
        &self,
        _: Caller,
        params: rho_protocol::DaemonUpdateResultParams,
    ) -> Result<rho_protocol::DaemonUpdateResult, RpcError> {
        self.finish_update(&params)
    }

    async fn update_check(
        &self,
        _: Caller,
        params: rho_protocol::DaemonUpdateCheckParams,
    ) -> Result<rho_protocol::DaemonUpdateCheck, RpcError> {
        self.check_update(&params)
    }

    async fn runtime_sign_in_status(
        &self,
        _: Caller,
        params: rho_protocol::RuntimeSignInStatusParams,
    ) -> Result<rho_protocol::RuntimeSignInStatusResponse, RpcError> {
        let (status, wait) = {
            let mut state = self.lock();
            let status = state.agent_logins.status(&params);
            (
                status,
                state.answer_holds.of(Answers::AgentSignIns).arrive(),
            )
        };
        released(wait).await?;
        status
    }

    async fn runtime_logout(
        &self,
        _: Caller,
        params: rho_protocol::RuntimeLogoutParams,
    ) -> Result<rho_protocol::RuntimeLogoutResponse, RpcError> {
        self.lock().agent_logins.logout(&params)
    }

    async fn login_runtime(
        &self,
        _: Caller,
        params: rho_protocol::RuntimeLoginParams,
    ) -> Result<(rho_protocol::RuntimeLoginResponse, LoginStream), RpcError> {
        let wait = self.lock().answer_holds.of(Answers::AgentLogins).arrive();
        released(wait).await?;
        self.lock().agent_logins.login(&params)
    }

    async fn runtime_login_code(
        &self,
        _: Caller,
        params: rho_protocol::RuntimeLoginCodeParams,
    ) -> Result<rho_protocol::RuntimeLoginCodeResponse, RpcError> {
        let hold = Answers::AgentLoginCodes;
        let wait = self.lock().answer_holds.of(hold).arrive();
        released(wait).await?;
        self.lock().agent_logins.code(&params)
    }

    async fn install_runtime(
        &self,
        _: Caller,
        params: rho_protocol::RuntimeInstallParams,
    ) -> Result<rho_protocol::RuntimeInstallResponse, RpcError> {
        let mut closed = self.closed.subscribe();
        let wait = self
            .lock()
            .answer_holds
            .of(Answers::RuntimeInstalls)
            .arrive();
        let answers = tokio::select! {
            released = released(wait) => released,
            _ = closed.changed() => Err(RpcError::new(
                ErrorCode::DaemonStopping,
                "the connection closed before the install was over",
            )),
        };
        // It goes on without the connection, and is over by the next one.
        let installed = self.lock().install_runtime(params.runtime);
        answers?;
        installed
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "the trait's methods return futures; some answer at once"
)]
impl FsService for Fake {
    async fn look(&self, _: Caller, params: FsLookParams) -> Result<FsLookResponse, RpcError> {
        let FsLookParams {
            resolve,
            list: listed,
            ..
        } = params;
        // The skills are on no disk.
        let skills = resolve
            .as_ref()
            .and_then(|folder| self.lock().skills.resolve(&path(folder)));
        if skills.is_some() {
            return Ok(FsLookResponse::new(skills, None));
        }
        Ok(blocking(move || {
            let resolved =
                resolve.map(
                    |folder| match crate::platform::canonicalize(&path(&folder)) {
                        Ok(real) if real.is_dir() => FsResolved::Folder {
                            project: host_path(&project(&real)),
                            real: host_path(&real),
                        },
                        _ => FsResolved::NotFolder,
                    },
                );
            FsLookResponse::new(resolved, listed.map(|folder| list(&path(&folder))))
        })
        .await)
    }

    async fn files(
        &self,
        caller: Caller,
        params: FsFilesParams,
    ) -> Result<FsFilesResponse, RpcError> {
        let folder = path(&params.folder);
        if !folder.is_dir() {
            return Err(failed(format!("{} isn't a folder", folder.display())));
        }
        let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
        let paths = blocking(move || files(&folder)).await;
        let mut bytes = Vec::new();
        let mut truncated = false;
        for path in paths {
            if bytes.len() + path.len() + 1 > limit {
                truncated = true;
                break;
            }
            bytes.extend(path.as_bytes());
            bytes.push(0);
        }
        let writer = caller.open_stream()?;
        let stream = writer.id().clone();
        let end = if truncated {
            HostStreamWriter::truncate
        } else {
            HostStreamWriter::finish
        };
        stream_out(writer, bytes, end);
        Ok(FsFilesResponse::new(stream))
    }

    async fn read(&self, caller: Caller, params: FsReadParams) -> Result<FsRead, RpcError> {
        let folder = path(&params.folder);
        // The skills are on no disk.
        let skill_file = self.lock().skills.file(&folder, params.path.as_str());
        if skill_file.is_none() && !folder.is_dir() {
            return Err(failed(format!("{} isn't a folder", folder.display())));
        }
        let file = folder.join(params.path.as_str());
        let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
        let inline = usize::try_from(params.inline_limit()).unwrap_or(usize::MAX);
        let read = blocking(move || -> Result<Option<(u64, Vec<u8>)>, String> {
            if let Some(mut bytes) = skill_file {
                let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                bytes.truncate(limit.saturating_add(1));
                return Ok(Some((size, bytes)));
            }
            if !file.is_file() {
                return Ok(None);
            }
            let couldnt =
                |error: std::io::Error| format!("couldn't read {}: {error}", file.display());
            let opened = std::fs::File::open(&file).map_err(couldnt)?;
            let size = opened.metadata().map_err(couldnt)?.len();
            let mut bytes = Vec::new();
            opened
                .take(u64::try_from(limit).map_or(u64::MAX, |limit| limit.saturating_add(1)))
                .read_to_end(&mut bytes)
                .map_err(couldnt)?;
            Ok(Some((size, bytes)))
        })
        .await
        .map_err(failed)?;
        let wait = self.lock().answer_holds.of(Answers::FileReads).arrive();
        super::hold::released(wait).await?;
        let Some((size, mut bytes)) = read else {
            return Ok(FsRead::Gone);
        };
        let truncated = bytes.len() > limit;
        bytes.truncate(limit);
        let content = if bytes.len() <= inline {
            FsReadContent::Inline {
                data: base64::engine::general_purpose::STANDARD.encode(&bytes),
                truncated,
            }
        } else {
            let mut writer = caller.open_stream()?;
            let stream = writer.id().clone();
            let end = if truncated {
                HostStreamWriter::truncate
            } else {
                HostStreamWriter::finish
            };
            let wait = self
                .lock()
                .answer_holds
                .of(super::Answers::FileStreams)
                .arrive();
            tokio::spawn(async move {
                // The first mebibyte at once, the rest once released.
                let mut first = bytes;
                let rest = (first.len() > FIRST_PIECE).then(|| first.split_off(FIRST_PIECE));
                if writer.write(first).await.is_err() {
                    return;
                }
                if super::hold::released(wait).await.is_err() {
                    return;
                }
                if let Some(rest) = rest {
                    if writer.write(rest).await.is_err() {
                        return;
                    }
                }
                end(writer);
            });
            FsReadContent::Stream { stream }
        };
        Ok(FsRead::File {
            size,
            modified_ns: None,
            content,
        })
    }

    /// Writes over what is there without rho's lock or its temporary file:
    /// a test's agent isn't writing at that very moment.
    async fn write(&self, _: Caller, params: FsWriteParams) -> Result<FsWrite, RpcError> {
        let folder = path(&params.folder);
        if !folder.is_dir() {
            return Err(failed(format!("{} isn't a folder", folder.display())));
        }
        let file = folder.join(params.path.as_str());
        let answer = blocking(move || -> Result<FsWrite, String> {
            let couldnt =
                |error: std::io::Error| format!("Couldn't write {}: {error}", file.display());
            let there = match std::fs::metadata(&file) {
                Ok(there) => there.is_file().then(|| std::fs::read(&file)),
                Err(error) if error.kind() == ErrorKind::NotFound => None,
                Err(error) => return Err(couldnt(error)),
            };
            let there = there.transpose().map_err(couldnt)?;
            let same = there.as_deref() == Some(params.text.as_bytes());
            match (&there, &params.over) {
                (None, FsWriteOver::File { .. }) => return Ok(FsWrite::Gone),
                (Some(there), FsWriteOver::File { sha256 })
                    if !same && crate::file_digest(there) != *sha256 =>
                {
                    return Ok(FsWrite::Changed)
                }
                (Some(_), FsWriteOver::Nothing) if !same => return Ok(FsWrite::Changed),
                _ => {}
            }
            // Fails for a read-only file, even with the same text.
            std::fs::write(&file, &params.text).map_err(couldnt)?;
            Ok(FsWrite::Written {
                size: u64::try_from(params.text.len()).unwrap_or(u64::MAX),
                modified_ns: None,
            })
        })
        .await
        .map_err(failed);
        let wait = self.lock().answer_holds.of(Answers::FileWrites).arrive();
        released(wait).await?;
        answer
    }

    async fn is_file(
        &self,
        _: Caller,
        params: FsIsFileParams,
    ) -> Result<FsIsFileResponse, RpcError> {
        let is_file = params
            .paths
            .iter()
            .map(|file| path(file).is_file())
            .collect();
        Ok(FsIsFileResponse::new(is_file))
    }

    async fn make_folder(
        &self,
        _: Caller,
        params: FsMakeFolderParams,
    ) -> Result<FsMakeFolderResponse, RpcError> {
        let parent = path(&params.parent);
        let name = params.name;
        let made = blocking(move || -> Result<PathBuf, String> {
            std::fs::create_dir_all(&parent)
                .map_err(|error| format!("couldn't make {}: {error}", parent.display()))?;
            let parent = crate::platform::canonicalize(&parent)
                .map_err(|error| format!("couldn't open {}: {error}", parent.display()))?;
            let Some(name) = name else {
                return Ok(parent);
            };
            let mut n = 1;
            let mut made = parent.join(&name);
            loop {
                match std::fs::create_dir(&made) {
                    Ok(()) => return Ok(made),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                        n += 1;
                        made = parent.join(format!("{name}-{n}"));
                    }
                    Err(error) => return Err(format!("couldn't make {}: {error}", made.display())),
                }
            }
        })
        .await
        .map_err(failed)?;
        Ok(FsMakeFolderResponse::new(host_path(&made)))
    }

    async fn remove_empty_folder(
        &self,
        _: Caller,
        params: FsRemoveEmptyFolderParams,
    ) -> Result<FsRemoveEmptyFolderResponse, RpcError> {
        std::fs::remove_dir(path(&params.path)).map_err(|error| failed(error.to_string()))?;
        Ok(FsRemoveEmptyFolderResponse::default())
    }
}

impl super::FakeDaemon {
    /// The current grant, without its link.
    pub fn guest_grant(&self) -> Option<rho_protocol::GuestGrant> {
        self.service.lock().guest.as_ref()?.active.clone()
    }

    /// The release each guest pack install asked for, in order.
    pub fn guest_packs_asked(&self) -> Vec<Option<String>> {
        self.service.lock().host.guest_packs_asked.clone()
    }

    /// Makes the guest pack installs from here on do `installs`. The
    /// feature is named, or not, at each hello.
    pub fn set_guest_installs(&self, installs: GuestInstalls) {
        self.service.lock().host.guest_installs = installs;
    }

    /// Another owner replaced the grant while the dialog was open.
    pub fn replace_guest(&self) {
        let mut state = self.service.lock();
        let Some(grant) = state.guest.as_mut().and_then(|s| s.active.as_mut()) else {
            return;
        };
        grant.id.push_str("-replacement");
        grant.session = rho_protocol::SessionId::new("another");
    }
}

impl State {
    /// The features the daemon names for sharing.
    pub(super) fn guest_features(&self) -> impl Iterator<Item = DaemonFeature> {
        let hosts = self.guest.is_some().then_some(DaemonFeature::GuestHost);
        let installs = (self.host.guest_installs != GuestInstalls::Missing)
            .then_some(DaemonFeature::GuestPackInstall);
        hosts.into_iter().chain(installs)
    }

    /// Answers `rho/host/guest/install`, as [`GuestInstalls`] says.
    fn install_guest_pack(
        &mut self,
        version: Option<String>,
    ) -> Result<rho_protocol::GuestInstallResponse, RpcError> {
        self.host.guest_packs_asked.push(version.clone());
        match self.host.guest_installs {
            GuestInstalls::Missing => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this rho daemon does not serve rho/host/guest/install",
            )),
            GuestInstalls::Fails(why) => Err(failed(why)),
            GuestInstalls::Works => {
                let version = version.unwrap_or_else(|| NEWEST_PACK.to_owned());
                let guest = self.host.rho_home.join("guest");
                std::fs::create_dir_all(&guest)
                    .and_then(|()| std::fs::write(guest.join("rho-ui-guest-v1.zip"), "pack"))
                    .and_then(|()| std::fs::write(guest.join("rho-ui-guest-v1.release"), &version))
                    .map_err(|error| failed(error.to_string()))?;
                Ok(rho_protocol::GuestInstallResponse::new(version))
            }
        }
    }

    /// Its rho home's pack, if there is one, says whether sharing can start.
    fn guest_status(&self) -> Result<rho_protocol::GuestStatusResponse, RpcError> {
        let mut status = self
            .guest
            .clone()
            .ok_or_else(|| failed("Guest hosting not advertised"))?;
        let pack = self.host.rho_home.join("guest/rho-ui-guest-v1.zip");
        if std::fs::read(pack).is_ok_and(|pack| pack != REFUSED_PACK) {
            status.pack_error = None;
        }
        Ok(status)
    }
}

/// A guest pack the fake daemon can't use: it takes any other.
pub const REFUSED_PACK: &[u8] = b"refused";

pub(super) fn guest_status(pack: Result<(), &str>) -> rho_protocol::GuestStatusResponse {
    rho_protocol::GuestStatusResponse::new(None, pack.err().map(str::to_owned))
}
