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
    ) -> Result<(), GuestPackError> {
        match self {
            Self::Here => Releases {
                curl: "curl".into(),
                page: page.address.clone(),
                protocol: "=http",
                stall_secs: "1",
            }
            .install(home, version),
            #[cfg(unix)]
            Self::Script => {
                let bin = tempfile::tempdir().expect("a folder for curl");
                stand_in_curl(bin.path(), page);
                run_script(
                    home,
                    version,
                    &format!("{}:/usr/bin:/bin", bin.path().display()),
                )
            }
        }
    }
}

/// Runs the script as a machine with `path` as its `PATH` does.
#[cfg(unix)]
fn run_script(home: &Path, version: Option<&str>, path: &str) -> Result<(), GuestPackError> {
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", INSTALL, "sh"])
        .arg(home)
        .args([version.unwrap_or_default(), CONNECT_SECS, "1"])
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

            assert_eq!(way.install(&page, &home, version), Ok(()), "{way:?}");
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
    let pages: [(&str, Page, Failed); 6] = [
        (
            "no such release",
            Page::start(|_| Answer::NotFound),
            unreleased,
        ),
        (
            "a release without a pack",
            Page::start(|path| match path {
                SUMS => Answer::Body(format!("{}  other.zip\n", "0".repeat(64)).into_bytes()),
                _ => Answer::NotFound,
            }),
            unreleased,
        ),
        (
            "two sums for the pack",
            Page::start(|path| match path {
                SUMS => Answer::Body(sums(b"new pack").repeat(2)),
                _ => Answer::Body(b"new pack".to_vec()),
            }),
            unreleased,
        ),
        (
            "another file's sum",
            Page::start(|path| match path {
                SUMS => Answer::Body(sums(b"new pack")),
                _ => Answer::Body(b"changed".to_vec()),
            }),
            |error| *error == GuestPackError::Mismatch,
        ),
        (
            "a download cut short",
            Page::start(|path| match path {
                ZIP => Answer::Cut,
                _ => Answer::Body(sums(b"new pack")),
            }),
            download,
        ),
        (
            "a download that stands still",
            Page::start(|path| match path {
                ZIP => Answer::Mute,
                _ => Answer::Body(sums(b"new pack")),
            }),
            download,
        ),
    ];
    for (what, page, failed) in pages {
        for &way in WAYS {
            let (_folder, home) = rho_home();
            std::fs::create_dir(home.join("guest")).expect("the guest folder");
            for (name, bytes) in release("0.26.0", b"old pack") {
                std::fs::write(home.join("guest").join(name), bytes).expect("the pack there");
            }
            let error = way
                .install(&page, &home, Some("0.27.0"))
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
        run_script(&home, Some("0.27.0"), "/nonexistent"),
        Err(GuestPackError::NoCurl)
    );
    let file = folder.path().join("a file");
    std::fs::write(&file, "").expect("a file");
    for &way in WAYS {
        let error = way.install(&page, &file, Some("0.27.0"));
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
            let runs = ["0.27.0", "0.28.0"]
                .map(|version| scope.spawn(|| way.install(&page, &home, Some(version))));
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

/// Opening Share asks GitHub for a pack only where the machine needs one,
/// puts it in the rho home the daemon names, not the script's, and tries
/// once; a usable pack serves on when a newer one can't be had.
#[cfg(all(unix, ssh))]
#[test]
fn sharing_gets_the_pack_a_machine_needs() {
    use crate::{
        fake_daemon::{write_program, FakeDaemon, Script, REFUSED_PACK},
        fake_sshd::FakeSshd,
        DaemonTarget, GuestAccess, SessionId,
    };

    struct Case {
        what: &'static str,
        there: Option<(Option<&'static str>, &'static [u8])>,
        source: GuestPackSource,
        serves: Option<&'static [u8]>,
        /// The pack there after, if sharing can start.
        then: Result<&'static [u8], GuestPackError>,
        downloads: bool,
    }
    let own = || GuestPackSource::Release(semver::Version::new(0, 27, 0));
    let case = |what, there, source, serves, then, downloads| Case {
        what,
        there,
        source,
        serves,
        then,
        downloads,
    };
    let new: &[u8] = b"new pack";
    let old: &[u8] = b"old pack";
    let refused = GuestPackError::Refused("no pack".to_owned());
    let gone = GuestPackError::Unreleased("0.27.0".to_owned());
    let cases = [
        case("none", None, own(), Some(new), Ok(new), true),
        case(
            "none, from source",
            None,
            GuestPackSource::Newest,
            Some(new),
            Ok(new),
            true,
        ),
        case("none to be had", None, own(), None, Err(gone), true),
        case(
            "older",
            Some((Some("0.26.0"), old)),
            own(),
            Some(new),
            Ok(new),
            true,
        ),
        case(
            "older, kept",
            Some((Some("0.26.0"), old)),
            own(),
            None,
            Ok(old),
            true,
        ),
        case(
            "by hand",
            Some((None, old)),
            own(),
            Some(new),
            Ok(new),
            true,
        ),
        case(
            "its own",
            Some((Some("0.27.0"), old)),
            own(),
            Some(new),
            Ok(old),
            false,
        ),
        case(
            "newer",
            Some((Some("0.28.0"), old)),
            own(),
            Some(new),
            Ok(old),
            false,
        ),
        case(
            "older, from source",
            Some((Some("0.26.0"), old)),
            GuestPackSource::Newest,
            Some(new),
            Ok(old),
            false,
        ),
        case(
            "newer, refused",
            Some((Some("0.28.0"), REFUSED_PACK)),
            own(),
            Some(new),
            Ok(new),
            true,
        ),
        case(
            "refused again",
            None,
            own(),
            Some(REFUSED_PACK),
            Err(refused),
            true,
        ),
    ];
    for case in cases {
        let what = case.what;
        let (folder, rho_home) = rho_home();
        let home = folder.path().join("home");
        std::fs::create_dir_all(home.join(".local/bin")).expect("a home");
        let fake = FakeDaemon::start(Script {
            guest: Some(Err("no pack")),
            ..Script::default()
        });
        fake.set_rho_home(&rho_home);
        write_program(
            &home.join(".local/bin/rho"),
            &format!(
                "#!/bin/sh\necho '{{\"pid\": 7, \"socket\": \"{}\"}}'\n",
                fake.socket().display()
            ),
        );
        let page = case
            .serves
            .map_or_else(|| Page::start(|_| Answer::NotFound), Page::with_pack);
        stand_in_curl(&home.join("bin"), &page);
        if let Some((record, pack)) = case.there {
            let guest = rho_home.join("guest");
            std::fs::create_dir(&guest).expect("the guest folder");
            std::fs::write(guest.join(PACK), pack).expect("the pack there");
            if let Some(record) = record {
                std::fs::write(guest.join(RECORD), format!("{record}\n")).expect("its record");
            }
        }
        let sshd = FakeSshd::start(&home);
        smol::block_on(async {
            let (daemon, _events) = Daemon::connect(DaemonTarget::Ssh(sshd.target()))
                .await
                .expect("the fake daemon answers");
            let prepare = async || {
                let (downloading, mut started) = oneshot::channel();
                let status = daemon.prepare_guest(&case.source, downloading).await;
                (status, started.try_recv() == Ok(Some(())))
            };
            let (status, downloaded) = prepare().await;
            assert_eq!(downloaded, case.downloads, "{what}");
            assert_eq!(page.asked() > 0, case.downloads, "{what}");
            let pack = std::fs::read(rho_home.join("guest").join(PACK));
            match (status, case.then) {
                (Ok(status), Ok(want)) => {
                    assert_eq!(status.pack_error, None, "{what}");
                    assert_eq!(pack.expect("the pack"), want, "{what}");
                }
                (status, want) => {
                    assert_eq!(status.map(drop), want.map(drop), "{what}");
                    assert!(page.asked() <= 2, "{what} tries once");
                    return;
                }
            }
            if case.serves.is_none() {
                return;
            }
            // The pack is as new as it gets: nothing more to download.
            let asked = page.asked();
            assert!(!prepare().await.1, "{what}, again");
            assert_eq!(page.asked(), asked, "{what}, again");

            // An active link shows at once, whatever became of the pack.
            daemon
                .guest_create(
                    &SessionId::from("old"),
                    "https://guests.example.com".to_owned(),
                    GuestAccess::View,
                )
                .await
                .expect("a link");
            std::fs::remove_dir_all(rho_home.join("guest")).expect("the pack goes");
            let (status, downloaded) = prepare().await;
            assert!(status.is_ok_and(|status| status.active.is_some()), "{what}");
            assert!(!downloaded, "{what}, with a link");
        });
    }
}
