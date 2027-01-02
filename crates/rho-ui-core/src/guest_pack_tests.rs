use std::{cell::Cell, path::PathBuf};

use super::*;
use crate::fake_daemon::{Answers, FakeDaemon, GuestInstalls, Script, REFUSED_PACK};

/// The pack's name, in a release and in `guest`, as rho reads it.
const PACK: &str = "rho-ui-guest-v1.zip";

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
#[cfg(unix)]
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

/// The record is found in the rho home as the daemon names it, which on
/// Windows is a path that takes no `/`.
#[test]
fn a_release_replaces_only_an_older_pack() {
    let fake = FakeDaemon::start(Script::default());
    let (_folder, home) = rho_home();
    fake.set_rho_home(&home);
    std::fs::create_dir(home.join("guest")).expect("the guest folder");
    let record = home.join("guest").join(RECORD);
    let own = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    smol::block_on(async {
        let (daemon, _events) = Daemon::connect(fake.target())
            .await
            .expect("the fake daemon answers");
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
                daemon.needs_guest_pack(&own, &status).await,
                replaced,
                "{version:?}"
            );
            let newest = GuestPackSource::Newest;
            assert!(
                !daemon.needs_guest_pack(&newest, &status).await,
                "{version:?}"
            );
        }
    });
}

/// A fake daemon without a pack, whose installs do `installs`, in a rho home
/// that the folder outlasts.
fn without_a_pack(installs: GuestInstalls) -> (FakeDaemon, tempfile::TempDir, PathBuf) {
    let fake = FakeDaemon::start(Script {
        no_guest_pack: Some("no pack"),
        guest_installs: installs,
        ..Script::default()
    });
    let (folder, home) = rho_home();
    fake.set_rho_home(&home);
    (fake, folder, home)
}

/// rho is asked for the pack of this build's own release or the newest, and
/// only where the machine needs one: a usable one serves on when a newer one
/// can't be had, and without one sharing says why in rho's first line, or
/// why rho can't use what it installed.
#[test]
fn rho_is_asked_for_the_pack_a_machine_needs() {
    const WORKS: GuestInstalls = GuestInstalls::Works;
    const FAILS: GuestInstalls = GuestInstalls::Fails("no internet\nand more");
    const OLD: &[u8] = b"old pack";
    let own = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    let newest = GuestPackSource::Newest;
    let asks_own = || vec![Some("0.27.0".to_owned())];
    let no_internet = || Err(GuestPackError::Rho("no internet".to_owned()));
    let refused = || Err(GuestPackError::Refused("no pack".to_owned()));
    for (source, there, installs, asked, ends) in [
        (&own, None, WORKS, asks_own(), Ok(())),
        (&newest, None, WORKS, vec![None], Ok(())),
        (&own, Some(("0.26.0", OLD)), WORKS, asks_own(), Ok(())),
        (&own, Some(("0.26.0", OLD)), FAILS, asks_own(), Ok(())),
        (&own, Some(("0.28.0", OLD)), FAILS, vec![], Ok(())),
        (
            &own,
            Some(("0.28.0", REFUSED_PACK)),
            WORKS,
            asks_own(),
            Ok(()),
        ),
        (&newest, Some(("0.26.0", OLD)), FAILS, vec![], Ok(())),
        (&own, None, FAILS, asks_own(), no_internet()),
        (&own, None, GuestInstalls::Unusable, asks_own(), refused()),
    ] {
        let what = format!("{source:?}, {there:?}, {installs:?}");
        let (fake, _folder, home) = without_a_pack(installs);
        if let Some((version, pack)) = there {
            std::fs::create_dir(home.join("guest")).expect("the guest folder");
            for (name, bytes) in release(version, pack) {
                std::fs::write(home.join("guest").join(name), bytes).expect("the pack there");
            }
        }
        smol::block_on(async {
            let (daemon, _events) = Daemon::connect(fake.target())
                .await
                .expect("the fake daemon answers");
            let mut downloading = false;
            let status = daemon.prepare_guest(source, || downloading = true).await;
            assert_eq!(status.map(|_| ()), ends, "{what}");
            assert_eq!(downloading, !asked.is_empty(), "{what}");
        });
        assert_eq!(fake.guest_packs_asked(), asked, "{what}");
    }
}

/// Share opened while it downloads waits for that download, and shares how
/// it went rather than try again.
#[test]
fn sharing_twice_at_once_downloads_once() {
    let (fake, _folder, _home) = without_a_pack(GuestInstalls::Fails("no internet"));
    fake.hold(Answers::GuestInstalls);
    let source = GuestPackSource::Newest;
    let asked = Cell::new(0);
    // The download ends once both have asked for one.
    let ask = || {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            fake.release(Answers::GuestInstalls);
        }
    };
    smol::block_on(async {
        let (daemon, _events) = Daemon::connect(fake.target())
            .await
            .expect("the fake daemon answers");
        let (one, other) = futures::join!(
            daemon.prepare_guest(&source, ask),
            daemon.prepare_guest(&source, ask)
        );
        assert_eq!(one, Err(GuestPackError::Rho("no internet".to_owned())));
        assert_eq!(one, other);
    });
    assert_eq!(fake.guest_packs_asked(), [None]);
}

/// Opened again, Share uses the pack it downloaded. An active link shows at
/// once, though the pack is gone since.
#[test]
fn sharing_again_downloads_nothing() {
    let (fake, _folder, home) = without_a_pack(GuestInstalls::Works);
    let source = GuestPackSource::Release(semver::Version::new(0, 27, 0));
    smol::block_on(async {
        let (daemon, _events) = Daemon::connect(fake.target())
            .await
            .expect("the fake daemon answers");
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
        std::fs::remove_dir_all(home.join("guest")).expect("the pack goes");
        let status = again().await.expect("the link's status");
        assert_eq!(status.active, fake.guest_grant());
        assert!(status.active.is_some());
    });
}

/// The script takes the home and the release from the environment, and its
/// exit code says how it went. Where there is no rho home it makes none, and
/// one cut off on its way runs nothing.
#[cfg(unix)]
#[test]
fn a_person_installs_the_pack_by_hand() {
    use std::io::Write as _;

    const INSTALL: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/install-guest.sh"
    ));
    /// Has release 0.27.0 alone, the newest, whose files are beside it.
    const CURL: &str = r#"#!/bin/sh
echo asked >>"$0.log"
for arg; do [ "$last" = -o ] && out=$arg; last=$arg; done
case $last in
  */latest) printf %s https://github.com/matthewyjiang/rho-ui/releases/tag/v0.27.0 ;;
  */v0.27.0/*) cp "$(dirname "$0")/${last##*/}" "$out" ;;
  *) printf 404; exit 22 ;;
esac
"#;
    let bin = tempfile::tempdir().expect("a folder for curl");
    crate::fake_daemon::write_program(&bin.path().join("curl"), CURL);
    std::fs::write(bin.path().join(PACK), "new pack").expect("the release's pack");
    let sum = crate::file_digest(b"new pack");
    std::fs::write(bin.path().join("SHA256SUMS"), format!("{sum}  {PACK}\n")).expect("its sum");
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
    assert!(!bin.path().join("curl.log").exists());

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
