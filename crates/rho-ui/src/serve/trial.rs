//! Trying the program an update installed beside the server that runs, before
//! that hands over to it (`restart.rs`): the new program serves its page to
//! this machine alone, and the old server loads it.

use std::{
    ffi::OsString,
    fmt, io,
    net::Ipv4Addr,
    process::{ExitCode, Stdio},
    time::Duration,
};

use axum::Router;
use rho_ui_core::{
    release::{Installation, ProgramFile},
    OfferState,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpStream,
};

use super::files::{self, Web};
use crate::store;

/// The argument that has `rho-ui serve` run as a trial. A version from
/// before it takes it for a mistake and stops, before it touches anything.
pub(super) const TRIAL: &str = "--trial";

/// How long the new program may take to start and serve its page. It took
/// 75 ms here in a debug build, so this only stops one that hangs.
const TRIAL_LIMIT: Duration = Duration::from_secs(30);

/// How much is read of each thing a program in trial says of itself.
const SAYS: u64 = 4096;

/// What a trial prints first on stdout, as one line of JSON. Servers of
/// earlier versions read it: change it only by adding to it. They also take
/// a file sent with no `Content-Length` for one cut short.
#[derive(Debug, Serialize, Deserialize)]
struct Trial {
    version: String,
    /// Its [`store::SCHEMA_VERSION`].
    schema: Option<i32>,
    /// Where it listens, on 127.0.0.1.
    port: u16,
    /// The page's files, which the server that tries it loads.
    files: Vec<String>,
}

/// A program that serves its page.
#[derive(Clone, Debug)]
pub(super) struct Tried {
    pub(super) version: semver::Version,
    /// The state databases it reads, if it says ([`store::SCHEMA_VERSION`]).
    pub(super) schema: Option<i32>,
}

/// Why an update came to nothing, as its offer says it
/// ([`OfferState::Failed`]).
#[derive(Debug)]
pub(super) struct Failure {
    why: String,
    command: Option<String>,
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self { why, command: None }
    }
}

impl From<Failure> for OfferState {
    fn from(Failure { why, command }: Failure) -> Self {
        Self::Failed { why, command }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.why)?;
        match &self.command {
            Some(command) => write!(f, ". To put the old version back, run: {command}"),
            None => Ok(()),
        }
    }
}

/// The program an update replaces, and how this server was started.
#[derive(Clone, Debug)]
pub(super) struct Program {
    pub(super) installation: Installation,
    /// This process's arguments, `serve` first.
    pub(super) args: Vec<OsString>,
    /// The version this server is.
    pub(super) version: semver::Version,
    /// Its file, as it was when this server started, or when someone put this
    /// version back.
    pub(super) file: Option<ProgramFile>,
}

impl Program {
    /// Tries the program installed now ([`Self::load`]), to restart into it.
    ///
    /// # Errors
    ///
    /// Says why it can't take over: it doesn't serve its page, or isn't newer.
    pub(super) async fn try_out(&self) -> Result<Tried, String> {
        let tried = self.load().await?;
        // An older one would start over with an empty state database.
        if tried.version <= self.version {
            return Err(format!(
                "the Rho UI installed is {}, and this one is {}",
                tried.version, self.version
            ));
        }
        Ok(tried)
    }

    /// Starts the program installed now beside this one, loads the page
    /// from it, and says which it is. It serves the page's files alone, to
    /// this machine, and opens no state.
    ///
    /// # Errors
    ///
    /// Says why it doesn't serve its page.
    pub(super) async fn load(&self) -> Result<Tried, String> {
        let mut child = tokio::process::Command::new(self.installation.exe())
            .args(&self.args)
            .arg(TRIAL)
            // It stops once this closes, so it never outlives this server.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("the Rho UI installed doesn't start here: {error}"))?;
        let tried = tokio::time::timeout(TRIAL_LIMIT, load_page(&mut child)).await;
        let _ = child.kill().await;
        tried.unwrap_or_else(|_| {
            Err(format!(
                "the Rho UI installed didn't serve its page within {} s",
                TRIAL_LIMIT.as_secs()
            ))
        })
    }

    /// `why` the program installed failed, and what the next start of the
    /// server runs: this one's program if that is back in its place, else
    /// the one that failed, until someone runs the command this names.
    pub(super) fn after_failure(&self, why: String) -> Failure {
        let version = &self.version;
        if self.file.is_some() && self.installation.program_file() == self.file {
            return format!("{why}. {version} is back in its place").into();
        }
        Failure {
            why,
            command: Some(self.installation.command_for(version)),
        }
    }
}

/// Reads what a program in trial says of itself, and loads its page.
async fn load_page(child: &mut tokio::process::Child) -> Result<Tried, String> {
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        unreachable!("`load` pipes both");
    };
    let mut line = String::new();
    let _ = BufReader::new(stdout.take(SAYS)).read_line(&mut line).await;
    let Ok(trial) = serde_json::from_str::<Trial>(&line) else {
        let mut said = Vec::new();
        let _ = stderr.take(SAYS).read_to_end(&mut said).await;
        let said = String::from_utf8_lossy(&said);
        let said = said.lines().next().unwrap_or("it stopped at once");
        return Err(if said.contains(TRIAL) {
            "the Rho UI installed is too old to take over from this one".to_owned()
        } else {
            format!("the Rho UI installed doesn't start here: {said}")
        });
    };
    if trial.files.is_empty() {
        return Err("the Rho UI installed serves no page".to_owned());
    }
    for path in &trial.files {
        load(trial.port, path)
            .await
            .map_err(|error| format!("the Rho UI installed doesn't serve {path}: {error}"))?;
    }
    let version = semver::Version::parse(&trial.version)
        .map_err(|error| format!("the Rho UI installed says no version: {error}"))?;
    Ok(Tried {
        version,
        schema: trial.schema,
    })
}

/// Loads `path` to its end from the server at `port` on this machine.
async fn load(port: u16, path: &str) -> io::Result<()> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
    let ask = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(ask.as_bytes()).await?;
    let mut answer = BufReader::new(stream);
    let mut headers = (&mut answer).take(SAYS).lines();
    let status = headers.next_line().await?.unwrap_or_default();
    if !status.starts_with("HTTP/1.1 200") {
        return Err(io::Error::other(status));
    }
    let mut length = None;
    while let Some(header) = headers.next_line().await?.filter(|line| !line.is_empty()) {
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<u64>().ok();
            }
        }
    }
    let sent = tokio::io::copy(&mut answer, &mut tokio::io::sink()).await?;
    // A program that died meanwhile closes the connection as one that is
    // done does.
    if length != Some(sent) {
        return Err(io::Error::other("it stopped halfway"));
    }
    Ok(())
}

/// Runs as a trial ([`Program::load`]) of rho-ui `version`: serves `web`'s
/// files, and nothing that needs a key, until stdin closes.
#[expect(
    clippy::print_stdout,
    reason = "the server that tries this one reads it"
)]
pub(super) fn serve_trial(web: Web, version: String) -> ExitCode {
    let runtime = super::runtime();
    let bound = runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        tokio::spawn(async move {
            axum::serve(listener, Router::new().fallback_service(files::serve(web))).await
        });
        io::Result::Ok(port)
    });
    let port = match bound {
        Ok(port) => port,
        Err(error) => {
            super::say(format_args!("can't listen on 127.0.0.1: {error}"));
            return ExitCode::FAILURE;
        }
    };
    let trial = Trial {
        version,
        schema: Some(store::SCHEMA_VERSION),
        port,
        files: files::PAGE.map(str::to_owned).to_vec(),
    };
    println!(
        "{}",
        serde_json::to_string(&trial).expect("a Trial is plain JSON")
    );
    let _ = io::copy(&mut io::stdin(), &mut io::sink());
    ExitCode::SUCCESS
}
