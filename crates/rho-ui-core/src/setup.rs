//! Starting the Rho daemon on a machine rho-ui reaches through a [`Link`],
//! and reading what the client needs of it: where its socket is, the
//! machine's home, and its login environment.

use std::{path::PathBuf, time::Duration};

use rho_protocol::{ClientEnvironment, VersionFix, VersionMismatch, PROTOCOL_VERSION};
use serde::{Deserialize, Serialize};

use crate::{
    daemon::{DaemonError, Start},
    link::{self, quote, Link, ScriptError},
    rho_install::find_rho_sh,
    server::wire::OnRestart,
};

/// How long the setup script may take on the host. Over an ssh connection
/// already open (OpenSSH's `ControlMaster`, measured before rho-ui had a
/// client of its own), a whole connect to localhost, setup included, took
/// 29 ms with the daemon running; `rho daemon start` with none running
/// took 20 ms (5 runs), and `zsh -l -c env` over a fresh ssh connection
/// 2.1 s. 30 s is far past those: it catches a login profile that waits
/// for input or a home directory that hangs.
const SETUP_DEADLINE: Duration = Duration::from_secs(30);

/// The line the setup script prints before the login environment, so
/// whatever a login profile prints comes before it and is skipped.
const ENV_MARKER: &str = "rho-ui-login-environment-4f1c9a";

/// The line the setup script prints before what it reports, so whatever
/// the shell sshd runs it from prints first (bash reads `.bashrc` for an
/// ssh command, zsh reads `.zshenv`) is skipped.
const SETUP_MARKER: &str = "rho-ui-setup-7d2e40";

/// What the setup script reported, or a server says of itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Setup {
    /// The daemon's Unix socket on the host, as its own `rho daemon
    /// status` says: a path there, whatever this machine's paths are like.
    pub(crate) socket: String,
    /// The host's `HOME`.
    pub(crate) home: PathBuf,
    /// The login environment, for sessions to run in; from
    /// [`Setup::at`], this process's.
    pub(crate) environment: ClientEnvironment,
}

#[cfg(local)]
impl Setup {
    /// This machine's own: where the daemon of the rho home `rho_home`
    /// listens, and what the setup script would start from. `None` if no
    /// daemon ran in that home yet, or this user has no home.
    #[must_use]
    pub fn at(rho_home: PathBuf) -> Option<Self> {
        let daemon = rho_protocol::LocalDaemon::new(rho_home);
        let socket = daemon.endpoint().ok()??.socket;
        Some(Self {
            socket: socket.to_str()?.to_owned(),
            home: crate::platform::home_dir()?,
            environment: for_sessions(ClientEnvironment::of_this_process()),
        })
    }
}

/// Runs [`setup_script`] on `link`'s machine, starting the daemon through
/// `rho` there if `start` says to, and reads what it reports.
///
/// # Errors
///
/// Fails, in the script's words, if rho isn't there or its daemon doesn't
/// start, the login shell hangs, or the output is cut short. A daemon older
/// than the rho installed there that someone uses, which rho leaves
/// running, fails as [`DaemonError::Incompatible`], saying what restarting
/// it would cost, as a refusal of rho-ui's own handshake does (see
/// [`failed`]).
pub(crate) async fn run(link: &Link, rho: &str, start: Start) -> Result<Setup, DaemonError> {
    let host = link.name();
    let script = setup_script(rho, start);
    // Cut midway it leaves a daemon or none, and the next setup starts one.
    // Where it hangs it runs again and again, so a restart that waited for
    // it might never come.
    let stdout = link
        .script(script.into_bytes(), Some(SETUP_DEADLINE), OnRestart::Ends)
        .await
        .map_err(|error| {
            let why = match error {
                ScriptError::Session(error) => return error,
                ScriptError::TimedOut(deadline) => return no_answer(link, deadline),
                ScriptError::NoSlot { waited, at_once } => format!(
                    "couldn't start Rho: {}",
                    link::no_slot(host, waited, at_once)
                ),
                ScriptError::Cut => {
                    format!("the connection to {host} closed while starting Rho there")
                }
                ScriptError::Refused => {
                    format!("couldn't start Rho on {host}: sshd refused to run sh")
                }
                ScriptError::Failed(why) => return failed(host, &why),
            };
            DaemonError::Unreachable(why)
        })?;
    parse_setup(&String::from_utf8_lossy(&stdout)).map_err(|problem| {
        DaemonError::Unreachable(format!("couldn't read {host}'s Rho setup: {problem}"))
    })
}

/// What it means that `link`'s machine didn't answer within `deadline`. A
/// page tries again: it hears the server's heartbeat, but not that of the
/// ssh connection beyond it, and its deadline also runs out while its
/// computer sleeps. Over ssh, the connect turns this into
/// [`DaemonError::Offline`] if the heartbeat stalled meanwhile.
fn no_answer(link: &Link, deadline: Duration) -> DaemonError {
    let host = link.name();
    let why = format!(
        "{host} didn't finish starting Rho within {} s. Check that its login shell doesn't wait for input.",
        deadline.as_secs()
    );
    match link {
        Link::Server(server) if server.over_ssh() => DaemonError::Offline(format!(
            "Can't reach {host}. Check that it's awake and online."
        )),
        Link::Server(_) => DaemonError::Offline(why),
        #[cfg(ssh)]
        Link::Ssh(_) => DaemonError::Unreachable(why),
    }
}

/// The POSIX sh script [`run`] feeds `sh -s` on the host, so the user's
/// login shell, which may be zsh or fish, never parses it. It finds `rho`
/// as [`find_rho_sh`] says and, unless `start` is [`Start::Never`], starts
/// the daemon through it, as `rho daemon start` does locally, then prints,
/// after [`SETUP_MARKER`],
/// `HOME`, `rho daemon status --json` on one line (JSON keeps newlines
/// only between tokens), and after [`ENV_MARKER`], the login shell's
/// `env`. `env -0` would be easier to read, but macOS and the BSDs lack it.
///
/// It starts the daemon with `rho daemon start --json`, which from rho 3.9
/// on reports a daemon that refused it. When that fails, it fails with all
/// that said on stderr, the refusal and rho's words. A rho before 3.9 has
/// no `--json` and exits 2, as clap does for an unknown flag; then it
/// starts the daemon without it and fails with rho's words alone.
fn setup_script(rho: &str, start: Start) -> String {
    let rho = quote(rho);
    let (starting, no_status) = match start {
        Start::IfNone => (
            r#"said=$("$rho" daemon start --json </dev/null 2>&1)
code=$?
case $code in
  0) ;;
  2) "$rho" daemon start </dev/null >/dev/null || failed $? ;;
  *) printf '%s\n' "$said" >&2; exit "$code" ;;
esac
"#,
            "\\`$rho daemon status --json\\` failed; Rho UI reads Rho's socket from \
             it, so update Rho there",
        ),
        Start::Never => ("", "Rho isn't answering there yet"),
    };
    format!(
        r#"rho={rho}
{find_rho}if ! command -v "$rho" >/dev/null 2>&1; then
  echo '{{"outcome":"missing"}}' >&2
  exit 127
fi
failed() {{
  if [ "$1" = 2 ]; then echo '{{"outcome":"update"}}' >&2; fi
  exit "$1"
}}
{starting}status=$("$rho" daemon status --json </dev/null) || {{
  code=$?
  echo "{no_status}" >&2
  failed "$code"
}}
printf '\n%s\n%s\n' {SETUP_MARKER} "$HOME"
printf '%s\n' "$status" | tr '\n' ' '
echo
exec "${{SHELL:-/bin/sh}}" -l -c 'printf "\n%s\n" {ENV_MARKER}; env'
"#,
        find_rho = find_rho_sh!(),
    )
}

/// What rho says on stderr when no daemon runs. One that runs but doesn't
/// answer has it say something else.
const NOT_RUNNING: &str = "Error: rho daemon is not running";

/// What of `rho daemon status --json` the client reads.
#[derive(Deserialize)]
struct DaemonStatus {
    socket: String,
}

/// The line `rho daemon start --json` prints for a daemon that refused it
/// over its protocol version, which rho leaves running. Of what it prints,
/// rho-ui reads only this.
#[derive(Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum StartReport {
    Refused { mismatch: VersionMismatch },
    Missing,
    Update,
}

/// Why the setup script on `host` failed, from what it said on stderr,
/// `why`. `rho daemon start --json` prints there the refusal of a daemon
/// that speaks an older protocol than the rho installed there. If
/// restarting it into that rho lets rho-ui connect, or at least leaves a
/// daemon only as old as that rho, as restarting this machine's does, that
/// is [`DaemonError::Incompatible`], with its cost. No daemon there is
/// [`DaemonError::NotRunning`]. Anything else is rho's words: a daemon newer
/// than that rho, or a rho newer than rho-ui, whose daemon rho-ui couldn't
/// connect to.
fn failed(host: &str, why: &str) -> DaemonError {
    let (mut refusal, mut words) = (None, Vec::new());
    for line in why.lines() {
        match serde_json::from_str(line) {
            Ok(StartReport::Refused { mismatch }) => refusal = Some(mismatch),
            Ok(StartReport::Missing) => return crate::SshFailure::Missing(host.to_owned()).into(),
            Ok(StartReport::Update) => return crate::SshFailure::Update(host.to_owned()).into(),
            Err(_) => words.push(line),
        }
    }
    match refusal {
        Some(mismatch)
            if mismatch.fix == VersionFix::RestartDaemon
                && VersionMismatch::between(mismatch.client, PROTOCOL_VERSION)
                    .is_none_or(|rho_ui| rho_ui.fix == VersionFix::RestartDaemon) =>
        {
            DaemonError::Incompatible(mismatch)
        }
        _ => {
            let why = format!("couldn't start Rho on {host}: {}", words.join("\n").trim());
            if words.contains(&NOT_RUNNING) {
                DaemonError::NotRunning(why)
            } else {
                DaemonError::Unreachable(why)
            }
        }
    }
}

impl From<crate::SshFailure> for DaemonError {
    fn from(failure: crate::SshFailure) -> Self {
        #[cfg(feature = "ssh")]
        return Self::Ssh(failure);
        #[cfg(not(feature = "ssh"))]
        Self::Unreachable(failure.to_string())
    }
}

/// Reads [`setup_script`]'s output.
///
/// # Errors
///
/// Fails, saying what is missing, when the output is cut short.
fn parse_setup(output: &str) -> Result<Setup, String> {
    let (_, output) = output
        .rsplit_once(&format!("\n{SETUP_MARKER}\n"))
        .ok_or("it printed nothing it should")?;
    let mut lines = output.splitn(3, '\n');
    let mut line = || lines.next().ok_or("it printed less than it should");
    let home = line()?;
    let status = line()?;
    let login = line()?;
    if home.is_empty() {
        return Err("it printed no HOME".to_owned());
    }
    let status: DaemonStatus = serde_json::from_str(status).map_err(|error| {
        format!("`rho daemon status --json` printed no socket ({error}); update Rho there")
    })?;
    let (_, env) = login.split_once(&format!("\n{ENV_MARKER}\n")).ok_or(
        "its login shell printed no environment; check that `$SHELL -l -c env` works there",
    )?;
    Ok(Setup {
        socket: status.socket,
        home: PathBuf::from(home),
        environment: parse_env(env),
    })
}

/// Variables of the setup's own ssh session, wrong for any other.
const SETUP_SESSION_VARS: [&str; 3] = ["SSH_CLIENT", "SSH_CONNECTION", "SSH_TTY"];

/// Reads `env`'s output: `NAME=value` lines, where a line that does not
/// start with a word and `=` continues the value before it, which held a
/// newline. Entries whose name isn't a variable's, such as the
/// `BASH_FUNC_name%%=() {` lines of functions bash exports, are dropped
/// with the lines that continue them. A value whose own lines look like
/// `NAME=value` reads wrong; `env` gives no way to tell.
fn parse_env(output: &str) -> ClientEnvironment {
    let mut vars: Vec<(String, String)> = Vec::new();
    let output = output.strip_suffix('\n').unwrap_or(output);
    for line in output.split('\n') {
        match line.split_once('=') {
            Some((name, value)) if !name.is_empty() && !name.contains(char::is_whitespace) => {
                vars.push((name.to_owned(), value.to_owned()));
            }
            _ => {
                if let Some((_, value)) = vars.last_mut() {
                    value.push('\n');
                    value.push_str(line);
                }
            }
        }
    }
    for_sessions(vars)
}

/// The variables of `vars` a session may have.
fn for_sessions(vars: impl IntoIterator<Item = (String, String)>) -> ClientEnvironment {
    vars.into_iter()
        .filter(|(name, _)| is_name(name) && !SETUP_SESSION_VARS.contains(&name.as_str()))
        .collect()
}

/// Whether `name` is a shell variable name: `[A-Za-z_][A-Za-z0-9_]*`.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Redial;

    fn vars(environment: ClientEnvironment) -> Vec<(String, String)> {
        environment.into_iter().collect()
    }

    /// Runs the setup script's first lines, up to starting rho, in `sh` with
    /// a stub `rho` that prints the path it ran as and fails as a rho before
    /// 3.9 does for `--json`, so only the start without it speaks.
    #[cfg(unix)]
    #[test]
    fn the_script_quotes_the_rho_program_and_expands_a_leading_tilde() {
        use std::process::Command;

        use crate::fake_daemon::write_program;

        let dir = tempfile::tempdir().expect("a temporary directory");
        let home = dir.path();
        let odd = "it's rho";
        for path in [home.join(odd), home.join("bin/rho")] {
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("the parent");
            write_program(&path, "#!/bin/sh\necho \"ran $0\" >&2\nexit 2\n");
        }
        for (rho, ran) in [
            (home.join(odd).display().to_string(), home.join(odd)),
            ("~/bin/rho".to_owned(), home.join("bin/rho")),
        ] {
            let output = Command::new("sh")
                .arg("-c")
                .arg(setup_script(&rho, Start::IfNone))
                .env("HOME", home)
                .output()
                .expect("sh runs");
            assert_eq!(output.status.code(), Some(2), "rho {rho:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                stderr.lines().next(),
                Some(format!("ran {}", ran.display()).as_str()),
                "rho {rho:?}"
            );
            assert_eq!(
                failed("box", &stderr).to_string(),
                "Rho update required on box"
            );
        }

        let missing = Command::new("sh")
            .arg("-c")
            .arg(setup_script("no-such-rho-program", Start::IfNone))
            .output()
            .expect("sh runs");
        assert_eq!(missing.status.code(), Some(127));
        let error = failed("box", &String::from_utf8_lossy(&missing.stderr));
        assert_eq!(error.to_string(), "Rho isn't installed on box");
    }

    /// A page tries a server that didn't answer in time again: its deadline
    /// also runs out while its computer sleeps.
    #[test]
    fn a_page_tries_again_after_no_answer() {
        let server = crate::ServerTarget::new("http://127.0.0.1:8765", "token", "1.0.0");
        let error = no_answer(&Link::Server(server.link()), SETUP_DEADLINE);
        assert_eq!(error.redial(), Redial::Again, "{error}");
    }

    /// Connecting again to a daemon that restarts or is replaced runs
    /// the script with [`Start::Never`]: it asks the daemon for its socket
    /// but starts none.
    #[cfg(unix)]
    #[test]
    fn the_script_starts_the_daemon_only_when_asked() {
        use std::process::Command;

        use crate::fake_daemon::write_program;

        let dir = tempfile::tempdir().expect("a folder");
        let rho = dir.path().join("rho");
        // Logs each run's arguments; its daemon status fails, as with none
        // running.
        write_program(
            &rho,
            r#"#!/bin/sh
echo "$*" >> "$(dirname "$0")/ran"
[ "$2" = status ] && exit 1
exit 0
"#,
        );
        let ran = |start| {
            let _ = std::fs::remove_file(dir.path().join("ran"));
            let status = Command::new("sh")
                .arg("-c")
                .arg(setup_script(&rho.display().to_string(), start))
                .status()
                .expect("sh runs");
            assert!(!status.success(), "no daemon answers");
            std::fs::read_to_string(dir.path().join("ran")).unwrap_or_default()
        };
        assert_eq!(
            ran(Start::IfNone),
            "daemon start --json\ndaemon status --json\n"
        );
        assert_eq!(ran(Start::Never), "daemon status --json\n");
    }

    /// A machine where rho finds no daemon is told from one whose daemon
    /// doesn't answer.
    #[test]
    fn no_daemon_there_is_told_from_one_that_doesnt_answer() {
        let after = "Rho isn't answering there yet";
        let none = failed(
            "box",
            &format!("Error: rho daemon is not running\n{after}\n"),
        );
        assert!(matches!(none, DaemonError::NotRunning(_)), "{none:?}");
        let silent = failed("box", &format!("Error: timed out\n{after}\n"));
        assert!(matches!(silent, DaemonError::Unreachable(_)), "{silent:?}");
    }

    /// A start that fails offers to restart the daemon only where the
    /// refusal rho printed says a restart into the rho there fixes it and
    /// that rho isn't newer than rho-ui. Else it fails in rho's words,
    /// without the refusal.
    #[test]
    fn a_failed_start_offers_a_restart_only_where_it_helps() {
        use rho_protocol::{ProtocolVersion, RestartCost};

        let older = ProtocolVersion::new(PROTOCOL_VERSION.major, PROTOCOL_VERSION.minor - 1);
        let newer = ProtocolVersion::new(PROTOCOL_VERSION.major, PROTOCOL_VERSION.minor + 1);
        let refusal = |daemon, rho| {
            let mismatch = VersionMismatch {
                restart: Some(RestartCost {
                    in_progress: 2,
                    clients: 1,
                }),
                ..VersionMismatch::between(daemon, rho).expect("incompatible")
            };
            let report = serde_json::json!({"outcome": "refused", "mismatch": mismatch});
            (mismatch, format!("{report}\nError: refused there"))
        };
        let words =
            DaemonError::Unreachable("couldn't start Rho on box: Error: refused there".to_owned());
        let (fixed, said) = refusal(older, PROTOCOL_VERSION);
        assert_eq!(failed("box", &said), DaemonError::Incompatible(fixed));
        for (case, said) in [
            (
                "a rho newer than rho-ui",
                refusal(PROTOCOL_VERSION, newer).1,
            ),
            (
                "a daemon newer than the rho",
                refusal(newer, PROTOCOL_VERSION).1,
            ),
            ("no refusal", "Error: refused there\n".to_owned()),
        ] {
            assert_eq!(failed("box", &said), words, "{case}");
        }
    }

    #[test]
    fn env_output_reads_multiline_values_and_drops_the_setup_sessions_vars() {
        let env = "HOME=/home/me\nNOTE=one\n two\n\nSSH_CONNECTION=1 2 3 4\n_X=a=b\n\
                   BASH_FUNC_which%%=() {  ( alias;\n eval ${which_declare} ) | /usr/bin/which\n}\n\
                   PATH=/bin\n";
        assert_eq!(
            vars(parse_env(env)),
            [
                ("HOME".to_owned(), "/home/me".to_owned()),
                ("NOTE".to_owned(), "one\n two\n".to_owned()),
                ("PATH".to_owned(), "/bin".to_owned()),
                ("_X".to_owned(), "a=b".to_owned()),
            ],
            "an exported bash function goes, body and all"
        );
        assert_eq!(vars(parse_env("")), []);
    }

    /// The socket is the one the host's rho reports, and what login
    /// profiles print around the report is skipped.
    #[test]
    fn setup_output_reads_the_daemons_socket_and_skips_what_profiles_print() {
        let status =
            r#"{ "pid": 7, "version": "3.1.0", "socket": "/run/user/7/rho/ab/daemon.sock" } "#;
        let output = format!(
            "from .bashrc\n\n{SETUP_MARKER}\n/home/me\n{status}\nWelcome!\nNOT=a var\n{ENV_MARKER}\nPATH=/bin\nSSH_TTY=/dev/pts/1\n"
        );
        let setup = parse_setup(&output).expect("a full setup");
        assert_eq!(setup.socket, "/run/user/7/rho/ab/daemon.sock");
        assert_eq!(setup.home, Path::new("/home/me"));
        assert_eq!(
            vars(setup.environment),
            [("PATH".to_owned(), "/bin".to_owned())]
        );

        for (cut, output) in [
            ("no setup marker", "/home/me\n{}\n".to_owned()),
            ("no status", format!("\n{SETUP_MARKER}\n/home/me\n")),
            (
                "a status without a socket",
                format!("\n{SETUP_MARKER}\n/h\n{{\"pid\": 7}}\n\n{ENV_MARKER}\nA=1\n"),
            ),
            (
                "no environment",
                format!("\n{SETUP_MARKER}\n/h\n{status}\nno marker\n"),
            ),
        ] {
            assert!(parse_setup(&output).is_err(), "{cut}");
        }
    }
}
