use std::{
    fmt::Write as _,
    io::{BufRead as _, BufReader, Write as _},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Barrier, Mutex},
};

use sha2::{Digest as _, Sha256};

use super::{here::Releases, *};

/// What the made-up release page does with a request.
enum Answer {
    Body(Vec<u8>),
    /// Names the newest release.
    Newest(&'static str),
    /// Sends less than it promised, as a connection that dropped.
    Cut,
    /// Never answers.
    Mute,
    NotFound,
}

/// A made-up release page on this machine. Each request goes to `answer`
/// with its path, on a thread of its own.
struct Page {
    address: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Page {
    fn start(answer: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let (answer, log) = (Arc::new(answer), Arc::clone(&asked));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (answer, log) = (Arc::clone(&answer), Arc::clone(&log));
                std::thread::spawn(move || serve(stream, &log, &*answer));
            }
        });
        Self { address, asked }
    }

    /// A page with release 0.27.0, the newest, whose pack is `pack`.
    fn with_pack(pack: &'static [u8]) -> Self {
        Self::start(move |path| match path {
            "/latest" => Answer::Newest("0.27.0"),
            "/download/v0.27.0/SHA256SUMS" => Answer::Body(sums(pack)),
            "/download/v0.27.0/rho-ui-guest-v1.zip" => Answer::Body(pack.to_vec()),
            _ => Answer::NotFound,
        })
    }

    fn asked(&self) -> usize {
        self.asked.lock().expect("the log").len()
    }
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<String>>, answer: &dyn Fn(&str) -> Answer) {
    let mut lines = BufReader::new(stream.try_clone().expect("the stream")).lines();
    let request = lines.next().and_then(Result::ok).unwrap_or_default();
    while lines
        .next()
        .and_then(Result::ok)
        .is_some_and(|line| !line.is_empty())
    {}
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    log.lock().expect("the log").push(path.clone());
    let reply = |status: &str, length: usize, body: &[u8]| {
        let head =
            format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        [head.as_bytes(), body].concat()
    };
    let bytes = match answer(&path) {
        Answer::Body(body) => reply("200 OK", body.len(), &body),
        Answer::Newest(version) => {
            let to = format!("302 Found\r\nLocation: http://127.0.0.1/releases/tag/v{version}");
            reply(&to, 0, b"")
        }
        Answer::Cut => reply("200 OK", 100, b"part"),
        Answer::NotFound => reply("404 Not Found", 0, b""),
        Answer::Mute => {
            // Until the client gives up.
            let _ = lines.next();
            return;
        }
    };
    let _ = stream.write_all(&bytes);
}

/// A release's `SHA256SUMS` that lists `pack` beside another file.
fn sums(pack: &[u8]) -> Vec<u8> {
    let mut sum = String::new();
    for byte in Sha256::digest(pack) {
        write!(sum, "{byte:02x}").expect("a string takes it");
    }
    format!("{}  other.zip\n{sum}  {PACK}\n", "0".repeat(64)).into_bytes()
}

/// The two ways rho-ui installs the pack, which must do the same.
#[derive(Clone, Copy, Debug)]
enum Way {
    Here,
    #[cfg(unix)]
    Script,
}

const WAYS: &[Way] = &[
    Way::Here,
    #[cfg(unix)]
    Way::Script,
];

/// Puts a `curl` in `folder` that takes GitHub's release page for `page`:
/// the script's own address can't be changed.
#[cfg(unix)]
fn stand_in_curl(folder: &Path, page: &Page) {
    std::fs::create_dir_all(folder).expect("a folder for curl");
    let script = r#"#!/bin/sh
for arg; do
  shift
  case $arg in
    https://github.com/matthewyjiang/rho-ui/releases/*) arg=PAGE/${arg#*/releases/} ;;
    =https) arg==http ;;
  esac
  set -- "$@" "$arg"
done
PATH=${PATH#*:} exec curl "$@"
"#;
    crate::fake_daemon::write_program(&folder.join("curl"), &script.replace("PAGE", &page.address));
}

impl Way {
    fn install(
        self,
        page: &Page,
        home: &Path,
        version: Option<&str>,
        stall_secs: &'static str,
    ) -> Result<(), GuestPackError> {
        match self {
            Self::Here => Releases {
                curl: "curl".into(),
                page: page.address.clone(),
                protocol: "=http",
                stall_secs,
            }
            .install(home, version),
            #[cfg(unix)]
            Self::Script => {
                let bin = tempfile::tempdir().expect("a folder for curl");
                stand_in_curl(bin.path(), page);
                run_script(
                    home,
                    version,
                    stall_secs,
                    &format!("{}:/usr/bin:/bin", bin.path().display()),
                )
            }
        }
    }
}

/// Runs the script as a machine with `path` as its `PATH` does.
#[cfg(unix)]
fn run_script(
    home: &Path,
    version: Option<&str>,
    stall_secs: &str,
    path: &str,
) -> Result<(), GuestPackError> {
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", INSTALL, "sh"])
        .arg(home)
        .args([version.unwrap_or_default(), CONNECT_SECS, stall_secs])
        .env_clear()
        .env("PATH", path)
        .output()
        .expect("sh runs");
    outcome(&String::from_utf8_lossy(&output.stdout))
}

/// A rho home whose path needs quoting, in a folder that outlasts it.
fn rho_home() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let home = folder.path().join("it's a home");
    std::fs::create_dir(&home).expect("a rho home");
    #[expect(
        clippy::disallowed_methods,
        reason = "rho names its home as std resolves it, prefix and all"
    )]
    let home = std::fs::canonicalize(home).expect("the home resolves");
    (folder, home)
}

/// What `guest` in `home` holds, by name.
fn installed(home: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(home.join("guest"))
        .expect("the guest folder")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, std::fs::read(entry.path()).unwrap_or_default())
        })
        .collect();
    files.sort();
    files
}

fn release(version: &str, pack: &[u8]) -> Vec<(String, Vec<u8>)> {
    vec![
        (RECORD.to_owned(), format!("{version}\n").into_bytes()),
        (PACK.to_owned(), pack.to_vec()),
    ]
}

/// A pack replaces the one there, with its record, in a folder no one else
/// may read, whether a release is named or the newest is looked up; what a
/// killed download left goes, and one under way stays.
#[test]
fn a_release_s_pack_replaces_the_one_there() {
    let page = Page::with_pack(b"new pack");
    for &way in WAYS {
        for version in [Some("0.27.0"), None] {
            let (_folder, home) = rho_home();
            let guest = home.join("guest");
            std::fs::create_dir(&guest).expect("the guest folder");
            #[cfg(unix)]
            std::fs::set_permissions(&guest, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .expect("a folder that is too open");
            std::fs::write(guest.join(PACK), "old pack").expect("the pack there");
            let left = guest.join(".rho-ui-left");
            std::fs::create_dir(&left).expect("a killed download's folder");
            let hours_ago = std::time::SystemTime::now() - std::time::Duration::from_hours(2);
            #[cfg(unix)]
            std::fs::File::open(&left)
                .and_then(|folder| folder.set_modified(hours_ago))
                .expect("an old folder");
            #[cfg(not(unix))]
            {
                let _ = hours_ago;
                std::fs::remove_dir(&left).expect("Windows opens no folder to age it");
            }
            std::fs::create_dir(guest.join(".rho-ui-live")).expect("another download's folder");

            assert_eq!(
                way.install(&page, &home, version, STALL_SECS),
                Ok(()),
                "{way:?}"
            );
            let live = [(".rho-ui-live".to_owned(), Vec::new())];
            let want = [&live[..], &release("0.27.0", b"new pack")].concat();
            assert_eq!(installed(&home), want, "{way:?}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = std::fs::metadata(&guest).expect("the folder").permissions();
                assert_eq!(mode.mode() & 0o777, 0o700, "{way:?}");
            }
        }
    }
}

/// Whatever goes wrong before the pack is checked, the one there stays,
/// with its record, and nothing of the download does.
#[test]
fn a_failed_download_changes_nothing() {
    const SUMS: &str = "/download/v0.27.0/SHA256SUMS";
    const ZIP: &str = "/download/v0.27.0/rho-ui-guest-v1.zip";
    type Failed = fn(&GuestPackError) -> bool;
    let unreleased: Failed = |error| *error == GuestPackError::Unreleased("0.27.0".to_owned());
    let download: Failed = |error| matches!(error, GuestPackError::Download(_));
    let pages: [(&str, &'static str, Page, Failed); 6] = [
        (
            "no such release",
            STALL_SECS,
            Page::start(|_| Answer::NotFound),
            unreleased,
        ),
        (
            "a release without a pack",
            STALL_SECS,
            Page::start(|path| match path {
                SUMS => Answer::Body(format!("{}  other.zip\n", "0".repeat(64)).into_bytes()),
                _ => Answer::NotFound,
            }),
            unreleased,
        ),
        (
            "two sums for the pack",
            STALL_SECS,
            Page::start(|path| match path {
                SUMS => Answer::Body(sums(b"new pack").repeat(2)),
                _ => Answer::Body(b"new pack".to_vec()),
            }),
            unreleased,
        ),
        (
            "another file's sum",
            STALL_SECS,
            Page::start(|path| match path {
                SUMS => Answer::Body(sums(b"new pack")),
                _ => Answer::Body(b"changed".to_vec()),
            }),
            |error| *error == GuestPackError::Mismatch,
        ),
        (
            "a download cut short",
            STALL_SECS,
            Page::start(|path| match path {
                ZIP => Answer::Cut,
                _ => Answer::Body(sums(b"new pack")),
            }),
            download,
        ),
        (
            "a download that stands still",
            "1",
            Page::start(|path| match path {
                ZIP => Answer::Mute,
                _ => Answer::Body(sums(b"new pack")),
            }),
            download,
        ),
    ];
    for (what, stall_secs, page, failed) in pages {
        for &way in WAYS {
            let (_folder, home) = rho_home();
            std::fs::create_dir(home.join("guest")).expect("the guest folder");
            for (name, bytes) in release("0.26.0", b"old pack") {
                std::fs::write(home.join("guest").join(name), bytes).expect("the pack there");
            }
            let error = way
                .install(&page, &home, Some("0.27.0"), stall_secs)
                .expect_err(&format!("{what}, {way:?}"));
            assert!(failed(&error), "{what}, {way:?}: {error:?}");
            assert_eq!(
                installed(&home),
                release("0.26.0", b"old pack"),
                "{what}, {way:?}"
            );
        }
    }
}

/// A machine without curl, or whose rho home takes no folder, says so
/// before it asks for anything.
#[test]
fn a_machine_that_cant_install_the_pack_says_why() {
    let page = Page::with_pack(b"new pack");
    let (folder, home) = rho_home();
    let without_curl = Releases {
        curl: folder.path().join("no-curl"),
        ..Releases::github()
    };
    assert_eq!(
        without_curl.install(&home, Some("0.27.0")),
        Err(GuestPackError::NoCurl)
    );
    #[cfg(unix)]
    assert_eq!(
        run_script(&home, Some("0.27.0"), STALL_SECS, "/nonexistent"),
        Err(GuestPackError::NoCurl)
    );
    let file = folder.path().join("a file");
    std::fs::write(&file, "").expect("a file");
    for &way in WAYS {
        let error = way.install(&page, &file, Some("0.27.0"), STALL_SECS);
        assert!(
            matches!(error, Err(GuestPackError::Folder(_))),
            "{way:?}: {error:?}"
        );
    }
    assert_eq!(page.asked(), 0);
}

/// Two people opening Share at once each download into a folder of their
/// own: whichever ends last, one release's whole pack is there.
#[test]
fn two_downloads_at_once_leave_one_whole_pack() {
    for &way in WAYS {
        let both = Barrier::new(2);
        let page = Page::start(move |path| {
            let pack: &[u8] = if path.contains("0.27.0") {
                b"one"
            } else {
                b"other"
            };
            if path.ends_with("SHA256SUMS") {
                return Answer::Body(sums(pack));
            }
            // Neither gets its pack until both have asked.
            both.wait();
            Answer::Body(pack.to_vec())
        });
        let (_folder, home) = rho_home();
        std::thread::scope(|scope| {
            let runs = ["0.27.0", "0.28.0"].map(|version| {
                scope.spawn(|| way.install(&page, &home, Some(version), STALL_SECS))
            });
            for run in runs {
                assert_eq!(run.join().expect("no panic"), Ok(()), "{way:?}");
            }
        });
        let files = installed(&home);
        let pack = files.iter().find(|(name, _)| name == PACK);
        assert!(
            pack.is_some_and(|(_, bytes)| bytes == b"one" || bytes == b"other"),
            "{way:?}: {files:?}"
        );
        assert!(
            !files.iter().any(|(name, _)| name.starts_with(".rho-ui-")),
            "{way:?}: {files:?}"
        );
    }
}

/// The record is found in the rho home as the daemon names it, which on
/// Windows is a path that takes no `/`.
#[test]
fn a_release_replaces_only_an_older_pack() {
    use crate::fake_daemon::{FakeDaemon, Script};

    let fake = FakeDaemon::start(Script {
        guest: Some(Ok(())),
        ..Script::default()
    });
    let (_folder, home) = rho_home();
    fake.set_rho_home(&home);
    std::fs::create_dir(home.join("guest")).expect("the guest folder");
    let record = home.join("guest").join(RECORD);
    let own = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    smol::block_on(async {
        let (daemon, _events) = Daemon::connect(fake.target())
            .await
            .expect("the fake daemon answers");
        let place = daemon.guest_pack_place().expect("this machine");
        let status = daemon.guest_status().await.expect("a status");
        for (version, replaced) in [
            (None, true),
            (Some("0.9.0"), true),
            (Some("garbled"), true),
            (Some("0.27.0"), false),
            (Some("0.28.0"), false),
        ] {
            if let Some(version) = version {
                std::fs::write(&record, version).expect("a record");
            }
            assert_eq!(
                place.needs_pack(&own, &status).await,
                replaced,
                "{version:?}"
            );
            let newest = GuestPackSource::Newest;
            assert!(!place.needs_pack(&newest, &status).await, "{version:?}");
        }
    });
}

/// `fake` behind a bridge, and the way there.
fn bridged(
    fake: &crate::fake_daemon::FakeDaemon,
) -> (crate::fake_bridge::FakeBridge, crate::DaemonTarget) {
    const TOKEN: &str =
        "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
    let bridge = crate::fake_bridge::FakeBridge::start(fake.socket(), TOKEN);
    let token = TOKEN.parse().expect("a token");
    let target = crate::bridge::BridgeTarget::with_token(bridge.address(), token);
    (bridge, crate::DaemonTarget::Bridge(target))
}

/// Over a bridge to an older rho nothing can download the pack: sharing
/// gives the line for that machine's system, not this one's, and none where
/// it knows no script; a pack there serves, however old.
#[test]
fn a_bridge_to_an_older_rho_shares_only_the_pack_there() {
    use crate::fake_daemon::{FakeDaemon, Script};

    let source = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    for (os, command) in [
        ("linux", Some(RUN_SH)),
        ("macos", Some(RUN_SH)),
        ("windows", Some(RUN_PS1)),
        ("freebsd", None),
    ] {
        let fake = FakeDaemon::start(Script {
            guest: Some(Err("no pack")),
            ..Script::default()
        });
        let (_folder, home) = rho_home();
        fake.set_rho_home(&home);
        fake.set_os(os);
        let (_bridge, target) = bridged(&fake);
        smol::block_on(async {
            let (daemon, _events) = Daemon::connect(target)
                .await
                .expect("the fake daemon answers through the bridge");
            let prepare = || daemon.prepare_guest(&source, || panic!("a download over a bridge"));
            let why = "no pack".to_owned();
            assert_eq!(
                prepare().await,
                Err(GuestPackError::Bridge { why, command }),
                "{os}"
            );
            std::fs::create_dir(home.join("guest")).expect("the guest folder");
            std::fs::write(home.join("guest").join(PACK), "by hand").expect("a pack");
            assert!(prepare()
                .await
                .is_ok_and(|status| status.pack_error.is_none()));
        });
        assert_eq!(fake.guest_packs_asked(), []);
    }
}

/// A rho that downloads the pack itself is asked to however rho-ui reaches
/// it, for this build's own release or the newest, and only where the
/// machine needs a pack: a usable one serves on when a newer one can't be
/// had, and without one sharing says why in rho's first line.
#[test]
fn a_rho_that_downloads_the_pack_is_asked_to() {
    use crate::fake_daemon::{FakeDaemon, GuestInstalls, Script};

    const WORKS: GuestInstalls = GuestInstalls::Works;
    const FAILS: GuestInstalls = GuestInstalls::Fails("no internet\nand more");
    let own = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    let newest = GuestPackSource::Newest;
    let asks_own = || vec![Some("0.27.0".to_owned())];
    let no_internet = || Err(GuestPackError::Rho("no internet".to_owned()));
    for (source, there, installs, asked, ends) in [
        (&own, None, WORKS, asks_own(), Ok(())),
        (&newest, None, WORKS, vec![None], Ok(())),
        (&own, Some("0.26.0"), WORKS, asks_own(), Ok(())),
        (&own, Some("0.26.0"), FAILS, asks_own(), Ok(())),
        (&own, Some("0.28.0"), FAILS, vec![], Ok(())),
        (&newest, Some("0.26.0"), FAILS, vec![], Ok(())),
        (&own, None, FAILS, asks_own(), no_internet()),
    ] {
        for over_bridge in [false, true] {
            let what = format!("{source:?}, {there:?}, {installs:?}, bridge: {over_bridge}");
            let fake = FakeDaemon::start(Script {
                guest: Some(Err("no pack")),
                guest_installs: installs,
                ..Script::default()
            });
            let (_folder, home) = rho_home();
            fake.set_rho_home(&home);
            if let Some(version) = there {
                std::fs::create_dir(home.join("guest")).expect("the guest folder");
                for (name, bytes) in release(version, b"old pack") {
                    std::fs::write(home.join("guest").join(name), bytes).expect("the pack there");
                }
            }
            let (_bridge, over) = bridged(&fake);
            let target = if over_bridge { over } else { fake.target() };
            smol::block_on(async {
                let (daemon, _events) = Daemon::connect(target).await.expect("the daemon answers");
                let mut downloading = false;
                let status = daemon.prepare_guest(source, || downloading = true).await;
                assert_eq!(status.map(|_| ()), ends, "{what}");
                assert_eq!(downloading, !asked.is_empty(), "{what}");
            });
            assert_eq!(fake.guest_packs_asked(), asked, "{what}");
        }
    }
}

/// Over ssh too, a rho that downloads the pack itself runs no script.
#[cfg(all(unix, ssh))]
#[test]
fn a_rho_that_downloads_the_pack_runs_no_script() {
    let page = Page::with_pack(b"new pack");
    let remote = Remote::start_with(&page, crate::fake_daemon::GuestInstalls::Works);
    smol::block_on(async {
        let (daemon, _events) = remote.connect().await;
        let shares = daemon.prepare_guest(&GuestPackSource::Newest, || ()).await;
        assert!(shares.is_ok(), "{shares:?}");
    });
    assert_eq!(
        (remote.fake.guest_packs_asked(), page.asked()),
        (vec![None], 0)
    );
}

/// A machine reached over ssh, whose daemon's rho home isn't the one its
/// scripts would find, and whose curl gets GitHub's releases from `page`.
#[cfg(all(unix, ssh))]
struct Remote {
    _folder: tempfile::TempDir,
    guest: PathBuf,
    fake: crate::fake_daemon::FakeDaemon,
    sshd: crate::fake_sshd::FakeSshd,
}

#[cfg(all(unix, ssh))]
impl Remote {
    /// Its rho only reads the pack, as before 3.35.
    fn start(page: &Page) -> Self {
        Self::start_with(page, crate::fake_daemon::GuestInstalls::Missing)
    }

    fn start_with(page: &Page, guest_installs: crate::fake_daemon::GuestInstalls) -> Self {
        use crate::fake_daemon::{write_program, FakeDaemon, Script};

        let (folder, rho_home) = rho_home();
        let home = folder.path().join("home");
        std::fs::create_dir_all(home.join(".local/bin")).expect("a home");
        let fake = FakeDaemon::start(Script {
            guest: Some(Err("no pack")),
            guest_installs,
            ..Script::default()
        });
        fake.set_rho_home(&rho_home);
        let status = format!(
            "#!/bin/sh\necho '{{\"pid\": 7, \"socket\": \"{}\"}}'\n",
            fake.socket().display()
        );
        write_program(&home.join(".local/bin/rho"), &status);
        stand_in_curl(&home.join("bin"), page);
        Self {
            guest: rho_home.join("guest"),
            fake,
            sshd: crate::fake_sshd::FakeSshd::start(&home),
            _folder: folder,
        }
    }

    /// Puts `pack` there, from release `version` if it has a record.
    fn put(&self, version: Option<&str>, pack: &[u8]) {
        std::fs::create_dir(&self.guest).expect("the guest folder");
        std::fs::write(self.guest.join(PACK), pack).expect("the pack");
        if let Some(version) = version {
            std::fs::write(self.guest.join(RECORD), format!("{version}\n")).expect("its record");
        }
    }

    async fn connect(&self) -> (Daemon, crate::DaemonEvents) {
        Daemon::connect(crate::DaemonTarget::Ssh(self.sshd.target()))
            .await
            .expect("the fake daemon answers")
    }
}

/// Opening Share downloads a pack only where the machine needs one, into
/// the rho home the daemon names, and tries once; a usable pack serves on
/// when a newer one can't be had.
#[cfg(all(unix, ssh))]
#[test]
fn sharing_gets_the_pack_a_machine_needs() {
    use crate::fake_daemon::REFUSED_PACK;

    const NEW: &[u8] = b"new pack";
    const OLD: &[u8] = b"old pack";
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Expect {
        /// Sharing starts with the pack there, and GitHub isn't asked.
        Keeps,
        Downloads,
        /// The download fails, and sharing starts with the pack there.
        FallsBack,
    }
    struct Case {
        source: GuestPackSource,
        /// The pack there, and the release its record names.
        there: Option<(Option<&'static str>, &'static [u8])>,
        released: bool,
        expect: Expect,
    }
    let own = || GuestPackSource::Release(semver::Version::new(0, 27, 0));
    let own_release = |there, expect| Case {
        source: own(),
        there,
        released: expect != Expect::FallsBack,
        expect,
    };
    let from_source = |there, expect| Case {
        source: GuestPackSource::Newest,
        ..own_release(there, expect)
    };
    let cases = [
        own_release(None, Expect::Downloads),
        own_release(Some((Some("0.26.0"), OLD)), Expect::Downloads),
        own_release(Some((Some("0.26.0"), OLD)), Expect::FallsBack),
        own_release(Some((Some("0.28.0"), OLD)), Expect::Keeps),
        own_release(Some((Some("0.28.0"), REFUSED_PACK)), Expect::Downloads),
        from_source(None, Expect::Downloads),
    ];
    for case in cases {
        let what = format!("{:?}, {:?}, {:?}", case.source, case.there, case.expect);
        let page = if case.released {
            Page::with_pack(NEW)
        } else {
            Page::start(|_| Answer::NotFound)
        };
        let remote = Remote::start(&page);
        if let Some((version, pack)) = case.there {
            remote.put(version, pack);
        }
        smol::block_on(async {
            let (daemon, _events) = remote.connect().await;
            let mut downloading = false;
            let status = daemon
                .prepare_guest(&case.source, || downloading = true)
                .await;
            assert_eq!(status.map(|status| status.pack_error), Ok(None), "{what}");
            let kept = case.expect == Expect::Keeps;
            assert_eq!((downloading, page.asked() > 0), (!kept, !kept), "{what}");
            let pack = std::fs::read(remote.guest.join(PACK)).expect("the pack");
            let want = if case.expect == Expect::Downloads {
                NEW
            } else {
                OLD
            };
            assert_eq!(pack, want, "{what}");
        });
    }
}

/// Without a pack the daemon takes, sharing tries once and says why.
#[cfg(all(unix, ssh))]
#[test]
fn sharing_without_a_usable_pack_says_why() {
    let source = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    let refused = GuestPackError::Refused("no pack".to_owned());
    let missing = GuestPackError::Unreleased("0.27.0".to_owned());
    for (page, asks, why) in [
        (
            Page::with_pack(crate::fake_daemon::REFUSED_PACK),
            2,
            refused,
        ),
        (Page::start(|_| Answer::NotFound), 1, missing),
    ] {
        let remote = Remote::start(&page);
        smol::block_on(async {
            let (daemon, _events) = remote.connect().await;
            assert_eq!(daemon.prepare_guest(&source, || ()).await, Err(why));
        });
        assert_eq!(page.asked(), asks);
    }
}

/// Share opened while it downloads waits for that download, and shares how
/// it went rather than try again.
#[cfg(all(unix, ssh))]
#[test]
fn sharing_twice_at_once_downloads_once() {
    let (open, opened) = std::sync::mpsc::channel();
    let opened = Mutex::new(opened);
    let page = Page::start(move |_| {
        let opened = opened.lock().expect("the channel");
        // Until both have asked for a download.
        let _: Vec<()> = opened.iter().take(2).collect();
        Answer::NotFound
    });
    let remote = Remote::start(&page);
    let source = GuestPackSource::Newest;
    let ask = || open.send(()).expect("the page listens");
    smol::block_on(async {
        let (daemon, _events) = remote.connect().await;
        let (one, other) = futures::join!(
            daemon.prepare_guest(&source, ask),
            daemon.prepare_guest(&source, ask)
        );
        assert!(matches!(one, Err(GuestPackError::Download(_))), "{one:?}");
        assert_eq!(one, other);
    });
    assert_eq!(page.asked(), 1);
}

/// Opened again, Share uses the pack it downloaded. An active link shows at
/// once, though the pack is gone since.
#[cfg(all(unix, ssh))]
#[test]
fn sharing_again_downloads_nothing() {
    let page = Page::with_pack(b"new pack");
    let remote = Remote::start(&page);
    let source = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    smol::block_on(async {
        let (daemon, _events) = remote.connect().await;
        assert!(daemon.prepare_guest(&source, || ()).await.is_ok());
        let again = || daemon.prepare_guest(&source, || panic!("a second download"));
        assert!(again().await.is_ok());
        daemon
            .guest_create(
                &crate::SessionId::from("old"),
                "https://guests.example.com".to_owned(),
                crate::GuestAccess::View,
            )
            .await
            .expect("a link");
        std::fs::remove_dir_all(&remote.guest).expect("the pack goes");
        let status = again().await.expect("the link's status");
        assert_eq!(status.active, remote.fake.guest_grant());
        assert!(status.active.is_some());
    });
}

/// Without arguments, as `curl | sh` runs it, the script takes the home and
/// the release from the environment, and its exit code says how it went.
/// Where there is no rho home it makes none, and one cut off on its way
/// runs nothing.
#[cfg(unix)]
#[test]
fn a_person_runs_the_script_without_arguments() {
    let page = Page::with_pack(b"new pack");
    let bin = tempfile::tempdir().expect("a folder for curl");
    stand_in_curl(bin.path(), &page);
    let run = |script: &str, home: &Path, version: &str| {
        let mut sh = std::process::Command::new("/bin/sh")
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
            .env("RHO_HOME", home)
            .env("RHO_UI_VERSION", version)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("sh runs");
        // A script that ends early leaves the rest unread.
        let _ = sh
            .stdin
            .take()
            .expect("its input")
            .write_all(script.as_bytes());
        sh.wait().expect("sh ends").success()
    };
    let (folder, home) = rho_home();

    let call = INSTALL.rfind("\nguest_pack").expect("the last line");
    for (end, _) in INSTALL[..=call].match_indices('\n') {
        run(&INSTALL[..end], &home, "");
    }
    assert!(!home.join("guest").exists());
    let missing = folder.path().join("no home");
    assert!(!run(INSTALL, &missing, ""));
    assert!(!missing.exists());
    assert_eq!(page.asked(), 0);

    std::fs::create_dir(home.join("guest")).expect("the guest folder");
    for (version, works) in [("0.28.0", false), ("", true), ("v0.27.0", true)] {
        for (name, bytes) in release("0.26.0", b"old pack") {
            std::fs::write(home.join("guest").join(name), bytes).expect("the pack there");
        }
        assert_eq!(run(INSTALL, &home, version), works, "{version:?}");
        let want = if works {
            release("0.27.0", b"new pack")
        } else {
            release("0.26.0", b"old pack")
        };
        assert_eq!(installed(&home), want, "{version:?}");
    }
}
