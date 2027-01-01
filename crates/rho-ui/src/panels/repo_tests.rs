//! Panels from git repositories, and their programs, on each system: with
//! this machine's git and Python, and repositories of the test's own.

use std::{
    io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime},
};

use futures::{
    channel::oneshot,
    executor::block_on,
    future::{select, Either},
    FutureExt as _,
};
use rho_ui_core::{
    panel::{PanelCall, PanelChange, PanelsChanged},
    platform,
};
use serde_json::{json, Value};

use super::{folder::Here, program, repo};

/// Long enough for a child to start or end on a busy machine, but less than
/// the time limit that ends a `read` too.
const WAIT: Duration = Duration::from_secs(15);

/// A repository of a panel, and an empty panels folder.
pub(crate) struct Rig {
    pub(crate) here: Here,
    repository: PathBuf,
    _dir: tempfile::TempDir,
}

impl Rig {
    /// The repository `me/build` of a panel whose program is a script on
    /// each system, neither of which is there yet.
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let rig = Self {
            here: Here {
                panels: dir.path().join("panels"),
                path: None,
            },
            repository: dir.path().join("me/build"),
            _dir: dir,
        };
        std::fs::create_dir_all(&rig.repository).unwrap();
        rig.git(&["init", "--quiet"]);
        let config = json!({
            "title": "Build",
            "command": ["sh", "it.sh"],
            "windows": ["./it.cmd"],
        });
        rig.commit("panel.json", &config.to_string());
        rig
    }

    pub(crate) fn url(&self) -> String {
        platform::file_uri(&self.repository)
    }

    fn git(&self, args: &[&str]) {
        let mut git = Command::new("git");
        git.current_dir(&self.repository);
        for setting in ["user.name=T", "user.email=t@t", "commit.gpgSign=false"] {
            git.args(["-c", setting]);
        }
        assert!(git.args(args).status().unwrap().success(), "git {args:?}");
    }

    /// Commits `file`, which holds `text`, to the repository.
    pub(crate) fn commit(&self, file: &str, text: &str) {
        std::fs::write(self.repository.join(file), text).unwrap();
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", file]);
    }

    fn change(&self, change: PanelChange) -> Result<PanelsChanged, String> {
        block_on(repo::change(self.here.clone(), change))
    }

    fn add(&self, url: String) -> Result<PanelsChanged, String> {
        self.change(PanelChange::Add { url })
    }

    fn update(&self) -> Result<PanelsChanged, String> {
        let name = "build".to_owned();
        self.change(PanelChange::Update { name })
    }

    fn remove(&self) -> Result<PanelsChanged, String> {
        let name = "build".to_owned();
        self.change(PanelChange::Remove { name })
    }

    /// Everything in the panels folder, hidden or not.
    fn left(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.here.panels).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name());
        let mut names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
        names.sort();
        names
    }
}

/// A repository becomes a panel only if it is one, once, and beside another
/// of its name. Removing it takes its read-only files too.
#[test]
fn a_repository_is_added_once_and_removed_whole() {
    let rig = Rig::new();
    let (first, second) = std::thread::scope(|threads| {
        let first = threads.spawn(|| rig.add(rig.url()));
        let second = rig.add(rig.url());
        (first.join().unwrap(), second)
    });
    assert!(first.is_ok() != second.is_ok(), "both at once");
    let added = first.or(second).unwrap().panels;
    assert_eq!(added[0].origin, Some(rig.url()));
    let program = &added[0].config.as_ref().unwrap().command[0];
    assert_eq!(program, if cfg!(windows) { "./it.cmd" } else { "sh" });
    assert!(rig.add(format!("{}.git/", rig.url())).is_err());

    let other = Rig::new();
    rig.add(other.url()).unwrap();
    assert_eq!(rig.left(), ["build", "build-2"]);
    other.git(&["rm", "--quiet", "panel.json"]);
    other.commit("readme", "no panel");
    std::fs::remove_dir_all(rig.here.panels.join("build-2")).unwrap();
    assert!(rig.add(other.url()).is_err());
    assert!(rig.add("--upload-pack=true".to_owned()).is_err());
    assert_eq!(rig.left(), ["build"]);

    assert_eq!(rig.remove().unwrap().panels, []);
    assert_eq!(rig.left(), Vec::<String>::new());
    if cfg!(windows) {
        let url = format!("file://{}", rig.repository.display());
        rig.add(url.clone())
            .expect("a folder's URL, with backslashes");
        assert!(rig.add(url).is_err());
        assert_eq!(rig.left(), ["build"]);
        rig.remove().unwrap();
    }
    let own = rig.here.panels.join("build");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("panel.json"), "{}").unwrap();
    let no_clone = "This panel isn't a clone of a git repository.".to_owned();
    assert_eq!(rig.update(), Err(no_clone));
    rig.remove().unwrap();
    for name in ["build", "..", ""] {
        let name = name.to_owned();
        assert!(rig.change(PanelChange::Remove { name }).is_err());
    }
}

/// Quitting while a repository is cloned leaves its folder, which a later start
/// deletes, but not one that another Rho UI may be cloning to.
#[test]
fn a_clone_cut_short_is_cleared_once_git_must_have_ended() {
    let rig = Rig::new();
    rig.add(rig.url()).unwrap();
    std::fs::create_dir_all(rig.here.panels.join(".adding-1/.git")).unwrap();
    let now = SystemTime::now();
    repo::clear_unfinished(&rig.here.panels, now);
    assert_eq!(rig.left(), [".adding-1", "build"]);
    let later = now + PanelChange::DEADLINE + WAIT;
    repo::clear_unfinished(&rig.here.panels, later);
    assert_eq!(rig.left(), ["build"]);
}

/// An update takes what is new and leaves what was changed here. Where the
/// two are one file, git's words say so, and nothing is touched. However the
/// user has git pull elsewhere.
#[test]
fn an_update_keeps_local_edits() {
    let rig = Rig::new();
    rig.commit("theirs", "1");
    rig.commit("ours", "1");
    rig.add(rig.url()).unwrap();
    let file = |name| rig.here.panels.join("build").join(name);
    let read = |name| std::fs::read_to_string(file(name)).unwrap();
    let mut config = std::fs::read_to_string(file(".git/config")).unwrap();
    config.push_str("[pull]\n\trebase = true\n[merge]\n\tautoStash = true\n");
    std::fs::write(file(".git/config"), config).unwrap();
    std::fs::write(file("ours"), "edited").unwrap();
    rig.commit("theirs", "2");
    rig.update().unwrap();
    assert_eq!(
        (read("theirs"), read("ours")),
        ("2".into(), "edited".into())
    );

    rig.commit("theirs", "3");
    rig.commit("ours", "3");
    let why = rig.update().unwrap_err();
    assert!(why.contains("ours"), "{why}");
    assert_eq!(
        (read("theirs"), read("ours")),
        ("2".into(), "edited".into())
    );
}

/// Where git may not read a repository, a sentence says what to do, for a
/// panel that is there too.
#[test]
fn a_repository_out_of_reach_is_explained() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = server.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for client in server.incoming() {
            let mut client = client.unwrap();
            let mut asked = BufReader::new(client.try_clone().unwrap()).lines();
            let private = asked.next().unwrap().unwrap().contains("private");
            asked.find(|line| line.as_ref().map_or(true, String::is_empty));
            let status = if private {
                "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"it\""
            } else {
                "404 Not Found"
            };
            let end = "Content-Length: 0\r\nConnection: close\r\n\r\n";
            client
                .write_all(format!("HTTP/1.1 {status}\r\n{end}").as_bytes())
                .unwrap();
        }
    });
    let no_login = format!(
        "There is no repository at this address, or it is private \
         and Git on this computer isn't signed in to {host}."
    );
    let rig = Rig::new();
    let private = format!("http://{host}/me/private");
    assert_eq!(rig.add(private.clone()), Err(no_login.clone()));
    assert_eq!(
        rig.add(format!("http://{host}/me/gone")),
        Err(format!(
            "It isn't on {host}, or this computer's git login can't see it."
        ))
    );
    assert_eq!(rig.left(), Vec::<String>::new());

    rig.add(rig.url()).unwrap();
    let config = rig.here.panels.join("build/.git/config");
    let moved = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, moved.replace(&rig.url(), &private)).unwrap();
    assert_eq!(rig.update(), Err(no_login));
}

/// What git 2.47 and OpenSSH 10 print for an ssh address, explained. A host
/// whose key changed may be another: ssh's own warning says so.
#[test]
fn what_ssh_says_is_explained() {
    const END: &str = "\nfatal: Could not read from remote repository.\n\n\
        Please make sure you have the correct access rights\nand the repository exists.";
    let explained = |said: &str| {
        let url = "ssh://git@example.com:2222/me/build";
        repo::explained(format!("{said}{END}"), url, "add")
    };
    for (said, sentence) in [
        (
            "ssh_askpass: exec(): No such file or directory\nHost key verification failed.",
            "This computer doesn't know example.com's SSH key yet. \
             Connect to it once with ssh in a terminal, then add it again.",
        ),
        (
            "git@example.com: Permission denied (publickey,keyboard-interactive).",
            "example.com didn't accept this computer's SSH key, or the key is locked. \
             Add it to your account there, or unlock it with ssh-add, then add it again.",
        ),
        (
            "ssh: Could not resolve hostname example.com: Name or service not known",
            "This computer can't find example.com. Check the address and the network.",
        ),
        (
            "ERROR: Repository not found.",
            "It isn't on example.com, or this computer's git login can't see it.",
        ),
    ] {
        assert_eq!(explained(said), sentence);
    }
    let changed = "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
        Host key for [example.com]:2222 has changed and you have requested strict checking.\n\
        Host key verification failed.";
    assert_eq!(explained(changed), format!("{changed}{END}"));
}

/// A program that starts another: on `show` it leaves that running, on
/// `read` it waits for it, and on `act` it fails. The other one calls the
/// test, and answers once.
struct Starts {
    rig: Rig,
    calls: TcpListener,
}

impl Starts {
    fn new() -> Self {
        let rig = Rig::new();
        let calls = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = calls.local_addr().unwrap().port();
        rig.commit(
            "child.py",
            "import socket, sys\n\
             test = socket.create_connection(('127.0.0.1', int(sys.argv[1])))\n\
             test.sendall(b'x')\ntest.recv(1)\ntest.sendall(b'y')\n",
        );
        rig.commit(
            "it.sh",
            &format!(
                "case $1 in\nshow) python3 child.py {port} & echo '{{\"data\": 1}}';;\n\
                 read) python3 child.py {port}; true;;\nact) echo no login >&2; exit 3;;\nesac\n"
            ),
        );
        rig.commit(
            "it.cmd",
            &format!(
                "@echo off\r\nif %1==show start \"\" /b py child.py {port}\r\n\
                 if %1==show echo {{\"data\": 1}}\r\nif %1==read py child.py {port}\r\n\
                 if %1==act echo no login>&2\r\nif %1==act exit /b 3\r\n"
            ),
        );
        rig.add(rig.url()).unwrap();
        Self { rig, calls }
    }

    fn run(&self, call: PanelCall) -> impl std::future::Future<Output = Result<Value, String>> {
        program::run(self.rig.here.clone(), "build".to_owned(), call)
    }

    /// The program's child, once it runs.
    fn child(calls: &TcpListener) -> TcpStream {
        calls.set_nonblocking(true).unwrap();
        let limit = Instant::now() + WAIT;
        let mut child = loop {
            match calls.accept() {
                Ok((child, _)) => break child,
                Err(why) => {
                    let late = Instant::now() >= limit;
                    assert!(!late, "it doesn't run: {why}");
                }
            }
            // timing-ok: the poll interval inside the tripwire
            std::thread::sleep(Duration::from_millis(10));
        };
        child.set_nonblocking(false).unwrap();
        child.set_read_timeout(Some(WAIT)).unwrap();
        child.read_exact(&mut [0]).unwrap();
        child
    }
}

/// A program runs where it was cloned to, by a script's name, and what it
/// started outlives it. One cut short takes all it started with it, so its
/// folder can be removed.
#[test]
fn a_program_cut_short_takes_its_children_with_it() {
    let starts = Starts::new();
    assert_eq!(block_on(starts.run(PanelCall::Show)), Ok(json!(1)));
    let mut left = Starts::child(&starts.calls);
    left.write_all(b"x").unwrap();
    left.read_exact(&mut [0]).expect("it lives");

    let (name, args) = (String::new(), Value::Null);
    let failed = block_on(starts.run(PanelCall::Act {
        name: name.clone(),
        args: args.clone(),
    }));
    assert_eq!(failed, Err("no login".to_owned()));

    let (runs, running) = oneshot::channel();
    let calls = starts.calls.try_clone().unwrap();
    std::thread::spawn(move || runs.send(Starts::child(&calls)));
    let read = starts.run(PanelCall::Read { name, args }).boxed_local();
    let mut child = match block_on(select(read, running)) {
        Either::Right((child, _read)) => child.expect("it runs"),
        Either::Left((answer, _)) => panic!("it answered: {answer:?}"),
    };
    let ended = match child.read(&mut [0]) {
        Ok(read) => read == 0,
        Err(why) => !matches!(why.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
    };
    assert!(ended, "it is ended");
    assert_eq!(starts.rig.remove().unwrap().panels, []);
}

/// A repository is known again by whichever URL.
#[test]
fn one_repository_has_many_urls() {
    use crate::cloning::repository;

    let git = repository("https://forge.example/Team/App");
    assert_eq!(git, repository("git@FORGE.EXAMPLE:Team/App.git"));
    assert_ne!(git, repository("https://forge.example/team/app"));
    let same = [
        "https://github.com/me/build",
        "https://github.com/Me/Build.git",
        "https://token@github.com/me/build/",
        "git@github.com:me/build.git",
        "ssh://git@github.com/me/build",
        "ssh://git@github.com:22/me/build",
        "ssh://git:word@github.com/me/build",
    ];
    for url in same {
        assert_eq!(repository(url), repository(same[0]), "{url}");
    }
    for other in [
        "https://github.com/you/build",
        "ssh://git@github.com:2222/me/build",
    ] {
        assert_ne!(repository(other), repository(same[0]));
    }
}
