//! Installing over an [`Installation`]: one install at a time in a folder,
//! and, where a release is built, the repository's own `scripts/install.sh`
//! on a made-up release, which a fake `curl` hands it.

use std::{
    fs::{self, File},
    path::Path,
    sync::mpsc,
    thread,
    time::UNIX_EPOCH,
};

use super::{lock_file, Installation};
use crate::platform;

/// Where the install scripts put rho-ui in `dir`.
fn program_in(dir: &Path) -> std::path::PathBuf {
    if cfg!(target_os = "macos") {
        dir.join("Rho.app/Contents/MacOS/rho-ui")
    } else {
        dir.join(format!("rho-ui{}", std::env::consts::EXE_SUFFIX))
    }
}

/// `text` as the program installed in `dir`.
fn installed(dir: &Path, text: &str) -> Installation {
    let program = program_in(dir);
    fs::create_dir_all(program.parent().expect("a folder")).expect("the program's folder");
    fs::write(&program, text).expect("the program");
    Installation::of(&program).expect("the scripts' layout")
}

/// An install that finds another under way in its folder waits for it, then
/// takes the program that one put there, and installs only if that one
/// failed, or put back what it had replaced.
#[test]
fn an_install_waits_for_the_one_under_way() {
    for (first, second_runs) in [("installs", false), ("fails", true), ("puts back", true)] {
        let dir = tempfile::tempdir().expect("a folder");
        let installation = installed(dir.path(), "old");
        let lock = lock_file(dir.path()).expect("the folder opens");
        lock.lock().expect("no other install");
        // Fails if it runs.
        let mut script = platform::background_command(dir.path().join("no-such-script"));
        let (waiting, waits) = mpsc::channel();
        let second = thread::scope(|scope| {
            let folder = dir.path();
            scope.spawn(move || {
                waits.recv().expect("the second waits");
                if first != "fails" {
                    installed(folder, "another one");
                }
                if first == "puts back" {
                    let program = File::options().write(true).open(program_in(folder));
                    let program = program.expect("the program");
                    program.set_modified(UNIX_EPOCH).expect("an older one");
                }
                lock.unlock().expect("the first install ends");
            });
            installation.install_with(&mut script, move || {
                waiting.send(()).expect("the first is under way");
            })
        });
        assert_eq!(second.is_err(), second_runs, "{first}: {second:?}");
    }
}

/// The install script itself, where a release has a build for this machine.
#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
mod script {
    use std::{
        fmt::Write as _,
        fs,
        os::unix::process::CommandExt as _,
        path::{Path, PathBuf},
        process::Command,
    };

    use sha2::{Digest as _, Sha256};

    use super::{installed, program_in};
    use crate::{fake_daemon::write_program, platform};

    const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/install.sh");

    /// Hands the script the file its URL names out of the folder it is in.
    const CURL: &str = r#"#!/bin/sh
for arg; do
  case $arg in https:*) url=$arg ;; esac
  out=$arg
done
cp "$(dirname "$0")/${url##*/}" "$out"
"#;

    /// An `mv` that can't put the new rho-ui in the old one's place, but
    /// does all else, such as putting the old one back.
    const MV: &str = r#"#!/bin/sh
for arg; do from=$to to=$arg; done
case $from in
  */old.app) ;;
  *) case $to in
    "$RHO_UI_APP_DIR/Rho.app" | "$RHO_UI_INSTALL_DIR/rho-ui") exit 1 ;;
  esac ;;
esac
exec /bin/mv "$@"
"#;

    /// Makes a release whose `rho-ui` is the `sh` script `program`, with the
    /// `curl` that downloads it, in `dir`.
    fn release(dir: &Path, program: &str) {
        let (name, asset, build) = if cfg!(target_os = "macos") {
            (
                "rho-ui-aarch64-macos",
                "rho-ui-aarch64-macos.zip",
                "Rho.app/Contents/MacOS",
            )
        } else {
            ("rho-ui-x86_64-linux", "rho-ui-x86_64-linux.tar.gz", "")
        };
        let files = dir.join(name);
        fs::create_dir_all(files.join(build)).expect("the release's folders");
        write_program(&files.join(build).join("rho-ui"), program);
        fs::write(files.join("rho-ui.desktop"), "Exec=rho-ui\n").expect("the menu's entry");
        fs::write(files.join("icon.svg"), "<svg/>").expect("the icon");
        let mut pack = if cfg!(target_os = "macos") {
            let mut ditto = Command::new("ditto");
            ditto.args(["-c", "-k", "--keepParent", name, asset]);
            ditto
        } else {
            let mut tar = Command::new("tar");
            tar.args(["-czf", asset, name]);
            tar
        };
        assert!(pack.current_dir(dir).status().expect("it packs").success());
        let packed = fs::read(dir.join(asset)).expect("the package");
        let mut sum = String::new();
        for byte in Sha256::digest(packed) {
            write!(sum, "{byte:02x}").expect("a string takes it");
        }
        fs::write(dir.join("SHA256SUMS"), format!("{sum}  {asset}\n")).expect("its checksum");
        write_program(&dir.join("curl"), CURL);
    }

    /// The command that installs the release in `release` into `apps`, with
    /// `home` for all else the script writes.
    fn install(release: &Path, apps: &Path, home: &Path) -> Command {
        let path = std::env::var("PATH").expect("a PATH");
        // On macOS the script links the app's program from here.
        let bin = if cfg!(target_os = "macos") {
            home.join("bin")
        } else {
            apps.to_path_buf()
        };
        let mut command = platform::background_command("sh");
        command
            .arg(SCRIPT)
            .env("PATH", format!("{}:{path}", release.display()))
            .env("HOME", home)
            // Never the caller's, whatever the script comes to run.
            .env("RHO_HOME", home.join("rho"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("TMPDIR", home)
            .env("RHO_UI_VERSION", "v0.2.0")
            .env("RHO_UI_APP_DIR", apps)
            .env("RHO_UI_INSTALL_DIR", bin)
            .env("INSTALL_SCRIPT", SCRIPT)
            // Its own, so a signal to its group ends the script alone.
            .process_group(0);
        command
    }

    /// Everything in `dir`.
    fn entries(dir: &Path) -> Vec<PathBuf> {
        let entries = fs::read_dir(dir).expect("the folder");
        entries
            .map(|entry| entry.expect("an entry").path())
            .collect()
    }

    /// An update while someone runs the script by hand, which takes no
    /// lock: both install, and leave one whole rho-ui. The new program is
    /// asked for `--help` once it is in place under its temporary name, and
    /// there runs the other install from start to end. Neither touches what
    /// a third has under way.
    #[test]
    fn two_scripts_at_once_both_install() {
        let program = r#"#!/bin/sh
if mkdir "$HOME/second" 2>/dev/null; then
  sh "$INSTALL_SCRIPT" >"$HOME/second/said" 2>&1 && mkdir "$HOME/second/installed"
fi
exit 2
"#;
        let release_dir = tempfile::tempdir().expect("a folder");
        let (apps, home) = (
            tempfile::tempdir().expect("apps"),
            tempfile::tempdir().expect("home"),
        );
        release(release_dir.path(), program);
        let installation = installed(apps.path(), "old");
        let third = apps.path().join(if cfg!(target_os = "macos") {
            ".Rho.app.new.third"
        } else {
            "rho-ui.new.third"
        });
        fs::write(&third, "whole soon").expect("a third install's file");

        let mut script = install(release_dir.path(), apps.path(), home.path());
        let first = installation.install_with(&mut script, || panic!("nothing else installs"));

        first.expect("it installed").accept();
        let second = home.path().join("second");
        let said = fs::read_to_string(second.join("said"));
        assert!(second.join("installed").exists(), "{said:?}");
        let now = fs::read_to_string(program_in(apps.path())).expect("the program");
        assert_eq!(now, program);
        assert!(third.exists(), "the third's file");
        assert_eq!(entries(apps.path()).len(), 2, "{:?}", entries(apps.path()));
    }

    /// An install that isn't accepted is undone, and leaves one whole rho-ui:
    /// the old one, or what someone else put there meanwhile.
    #[test]
    fn an_install_not_accepted_is_undone() {
        let new = "#!/bin/sh\nexit 2\n";
        for (replaced_since, left) in [(false, "old"), (true, "another")] {
            let release_dir = tempfile::tempdir().expect("a folder");
            let (apps, home) = (
                tempfile::tempdir().expect("apps"),
                tempfile::tempdir().expect("home"),
            );
            release(release_dir.path(), new);
            let installation = installed(apps.path(), "old");
            let mut script = install(release_dir.path(), apps.path(), home.path());
            let replaced = installation
                .install_with(&mut script, || panic!("nothing else installs"))
                .expect("it installs");
            let now = fs::read_to_string(program_in(apps.path())).expect("the program");
            assert_eq!(now, new);
            if replaced_since {
                installed(apps.path(), left);
            }
            drop(replaced);
            let now = fs::read_to_string(program_in(apps.path())).expect("the program");
            assert_eq!(now, left);
            assert_eq!(entries(apps.path()).len(), 1, "{:?}", entries(apps.path()));
        }
    }

    /// A build that doesn't run here, a script told to stop, a new rho-ui
    /// that can't take the old one's place, and a script that fails after it
    /// did leave the one that was there, and nothing beside it.
    #[test]
    fn an_install_that_doesnt_finish_leaves_the_old_one_alone() {
        for (case, ends) in [
            ("doesn't run", "exit 1"),
            ("stopped", "kill -TERM 0"),
            ("doesn't move", "exit 2"),
            ("fails once it moved", "exit 2"),
        ] {
            let release_dir = tempfile::tempdir().expect("a folder");
            let (apps, home) = (
                tempfile::tempdir().expect("apps"),
                tempfile::tempdir().expect("home"),
            );
            release(release_dir.path(), &format!("#!/bin/sh\n{ends}\n"));
            if case == "doesn't move" {
                write_program(&release_dir.path().join("mv"), MV);
            }
            if case == "fails once it moved" {
                // What it runs last: on Linux, and on macOS.
                for last in ["sed", "ln"] {
                    write_program(&release_dir.path().join(last), "#!/bin/sh\nexit 1\n");
                }
            }
            let installation = installed(apps.path(), "old");

            let mut script = install(release_dir.path(), apps.path(), home.path());
            let ended = installation.install_with(&mut script, || panic!("nothing else installs"));

            assert!(ended.is_err(), "{case}");
            let now = fs::read_to_string(program_in(apps.path())).expect("the program");
            assert_eq!(now, "old", "{case}");
            assert_eq!(
                entries(apps.path()).len(),
                1,
                "{case}: {:?}",
                entries(apps.path())
            );
            let left = entries(home.path());
            assert!(
                left.iter()
                    .all(|path| path.ends_with("bin") || path.ends_with("data")),
                "{case}: {left:?}"
            );
        }
    }
}
