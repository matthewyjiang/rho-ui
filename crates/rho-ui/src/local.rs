//! For tests: programs run on this machine as a fixture needs them,
//! failing the test if they fail.

pub(crate) mod test {
    use std::{path::Path, process::Command};

    /// Runs `git` in `dir` with `args`, as a user with a name who doesn't
    /// sign commits.
    pub(crate) fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
}
