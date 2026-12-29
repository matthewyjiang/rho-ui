//! The files one repository's patch changes, and how several repositories'
//! share a list. Kit's diff view tells files apart by their path alone, so
//! in a list with names each file's path there is its [`key`].

use std::path::PathBuf;

use gpui_kit::component::diff::DiffFile;
use gpui_kit::SharedString;

/// What parts the group's name from the path in a [`key`]: git writes no
/// path with an empty part, so no path or folder has it.
const PART: &str = "//";

/// The files one patch changes.
#[derive(Clone)]
pub(in crate::right_panel) struct Group {
    /// The heading over the files: no other group's in the list, and the
    /// same from one read to the next. `None` for a list's only group, which
    /// then has no heading.
    pub(in crate::right_panel) name: Option<SharedString>,
    /// The folder their paths are from, the top of their repository.
    pub(in crate::right_panel) top: PathBuf,
    /// The files, each at its [`key`], by folder.
    pub(in crate::right_panel) files: Vec<DiffFile>,
    /// What to say under the heading, as why its files couldn't be read.
    pub(in crate::right_panel) note: Option<SharedString>,
}

impl Group {
    /// The files `patch`, git's, changes in the repository at `top`. An
    /// 8 MiB patch takes long enough to parse
    /// ([`PATCH_LIMIT`](super::read::PATCH_LIMIT)) to do it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails, in words for people, if it isn't a patch.
    pub(in crate::right_panel) fn parse(
        name: Option<SharedString>,
        top: PathBuf,
        patch: &[u8],
    ) -> Result<Self, String> {
        let patch = String::from_utf8_lossy(patch);
        let files = match &name {
            Some(name) => named(name, &patch),
            None => DiffFile::parse(&patch).map_err(|error| error.to_string()),
        };
        let mut files = files.map_err(|error| format!("Couldn't read git's diff: {error}"))?;
        files.sort_by(|a, b| by_folder(a).cmp(&by_folder(b)));
        Ok(Self {
            name,
            top,
            files,
            note: None,
        })
    }

    /// How many files there are. One that turns into a link is one, though
    /// git writes it as two.
    pub(in crate::right_panel) fn count(&self) -> usize {
        let files = self.files.chunk_by(|a, b| a.path() == b.path());
        files.count()
    }
}

/// What a list's `group` calls its file at `path`.
fn key(group: &str, path: &str) -> String {
    format!("{group}{PART}{path}")
}

/// The group and the path `key` was made of; no group in a list without
/// names.
pub(in crate::right_panel) fn split(key: &str) -> (Option<&str>, &str) {
    match key.split_once(PART) {
        Some((group, path)) => (Some(group), path),
        None => (None, key),
    }
}

/// Orders files by folder, a folder's own before those of the folders in it.
fn by_folder(file: &DiffFile) -> (&str, &str) {
    let (_, path) = split(file.path());
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The files of `patch`, each at its [`key`] in `group`.
///
/// Kit takes a file's path from the patch and offers no way to change it
/// later, so the lines that name a file are written anew. A rename's and a
/// copy's own stay as git wrote them, since Kit shows them where there are
/// no lines to show, and takes the paths of the `---` and `+++` lines that
/// follow instead.
fn named(group: &str, patch: &str) -> Result<Vec<DiffFile>, String> {
    const START: &str = "diff --git ";
    let mut keyed = String::with_capacity(patch.len() + patch.len() / 8);
    // Kit passes over what comes before the first file, as git's words for a
    // submodule listed first with `diff.submodule` set. Elsewhere it can fail
    // on them.
    let first = if patch.starts_with(START) {
        0
    } else {
        patch.find(&format!("\n{START}")).map_or(0, |at| at + 1)
    };
    let mut rest = &patch[first..];
    while !rest.is_empty() {
        // Lines of source start with a space, a sign or a backslash.
        let end = rest
            .find(&format!("\n{START}"))
            .map_or(rest.len(), |at| at + 1);
        let (file, after) = rest.split_at(end);
        rest = after;
        let (head, hunks) = file.split_at(file.find("\n@@ ").map_or(file.len(), |at| at + 1));
        let read = DiffFile::parse(head).map_err(|error| error.to_string())?;
        let [read] = read.as_slice() else {
            return Err("a file's patch doesn't name one file".to_owned());
        };
        let side = |prefix: &str, at: Option<&SharedString>| match at {
            Some(at) => quoted(&format!("{prefix}/{}", key(group, at))),
            None => "/dev/null".to_owned(),
        };
        let (old, new) = (read.original_path(), read.modified_path());
        // An added or a deleted file has its one path on both sides here.
        let either = Some(read.path());
        let (from, to) = (side("a", old.or(either)), side("b", new.or(either)));
        keyed.extend([START, &from, " ", &to, "\n"]);
        keyed.extend(head.split_inclusive('\n').filter(|line| {
            [START, "--- ", "+++ "]
                .iter()
                .all(|names| !line.starts_with(names))
        }));
        let (from, to) = (side("a", old), side("b", new));
        keyed.extend(["--- ", &from, "\n+++ ", &to, "\n"]);
        keyed.push_str(hunks);
    }
    DiffFile::parse(&keyed).map_err(|error| error.to_string())
}

/// `path` as git quotes one.
fn quoted(path: &str) -> String {
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path, process::Command};

    use gpui_kit::component::diff::{DiffFileStatus, DiffSide};

    use super::*;
    use crate::local::test::git;

    /// What git prints for a repository with a file changed in each way it
    /// words differently, as Rho runs it, after what it says of a submodule
    /// with `diff.submodule` set.
    fn patch(repo: &Path) -> Vec<u8> {
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "core.quotepath", "off"]);
        std::fs::create_dir_all(repo.join("a b/src")).unwrap();
        let lines: Vec<String> = (1..=30).map(|n| format!("line {n}\n")).collect();
        let lines = lines.concat();
        let mut odd = vec!["main.rs", "a b/src/x b/y.rs", "été.txt", "gone.txt"];
        // Windows allows none of these.
        if cfg!(unix) {
            odd.extend([
                "say \"hi\".txt",
                "tab\there.txt",
                "back\\slash.txt",
                "new\nline.txt",
            ]);
        }
        let write = |name: &str, text: &str| {
            let file = repo.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        for name in &odd {
            write(name, &lines);
        }
        for name in ["moved.txt", "a b/moved too.txt", "mode.sh"] {
            write(name, &lines.replace("line", name));
        }
        // Lines that read as headers once git puts its sign before them.
        write("signs.sql", "-- a/one\n++ b/one\n@ -1 +1 @@\nkept\n");
        write("bytes.bin", "\0one");
        write("ends.txt", "no newline");
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", "x"]);
        for name in &odd {
            write(
                name,
                &lines
                    .replace("line 7\n", "line seven\n")
                    .replace("line 20\n", ""),
            );
        }
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        std::fs::create_dir_all(repo.join("a b/new b")).unwrap();
        git(repo, &["mv", "moved.txt", "a b/new b/moved.txt"]);
        git(repo, &["mv", "a b/moved too.txt", "moved too.txt"]);
        write(
            "moved too.txt",
            &lines
                .replace("line", "a b/moved too.txt")
                .replace("30", "31"),
        );
        git(repo, &["update-index", "--chmod=+x", "mode.sh"]);
        write(
            "signs.sql",
            "kept\n-- b/two\n++ a/two\ndiff --git a/x b/x\n",
        );
        write("bytes.bin", "\0two");
        write("ends.txt", "still no newline");
        write("empty.txt", "");
        write("added é.txt", "+++ new\n--- new\n");
        git(repo, &["add", "."]);
        git(repo, &["update-index", "--chmod=+x", "mode.sh"]);
        let args = [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        let out = Command::new("git")
            .args(args)
            .arg("HEAD")
            .current_dir(repo)
            .output();
        let words = b"Submodule libs/x 1a2b3c4..5d6e7f8:\n  > A commit\n";
        [words, out.unwrap().stdout.as_slice()].concat()
    }

    /// A file in a named group is the same file, whatever git wrote for it,
    /// at a path no other group's file has.
    #[test]
    fn a_named_groups_files_are_gits_at_paths_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let patch = patch(dir.path());
        let parse = |name: Option<&'static str>| {
            let group = Group::parse(name.map(SharedString::from), PathBuf::new(), &patch);
            group.unwrap().files
        };
        let plain = parse(None);
        let kinds: BTreeSet<String> = plain
            .iter()
            .map(|file| format!("{:?}", file.status()))
            .collect();
        assert_eq!(
            kinds,
            ["Added", "Deleted", "Modified", "Renamed"]
                .map(str::to_owned)
                .into()
        );

        let groups = ["app", "src/an \"odd\" one"];
        for name in groups {
            let named = parse(Some(name));
            assert_eq!(named.len(), plain.len());
            for (named, plain) in named.iter().zip(&plain) {
                let sides = |file: &DiffFile| {
                    [file.original_path().cloned(), file.modified_path().cloned()]
                };
                let paths = sides(plain).map(|path| path.map(|path| key(name, &path).into()));
                assert_eq!(sides(named), paths);
                assert_eq!(split(named.path()), (Some(name), plain.path().as_str()));
                let whole = |file: &DiffFile| {
                    let lines = file
                        .source_lines()
                        .map(|(at, text)| (at.side(), at.line(), text.clone()));
                    let lines: Vec<(DiffSide, usize, SharedString)> = lines.collect();
                    let status: DiffFileStatus = file.status();
                    let headers = file.extended_headers().to_vec();
                    (
                        status,
                        headers,
                        file.is_binary(),
                        file.additions(),
                        file.deletions(),
                        lines,
                    )
                };
                assert_eq!(whole(named), whole(plain), "{}", plain.path());
            }
        }
        let paths = groups.map(|name| parse(Some(name))).concat();
        let paths: BTreeSet<_> = paths.iter().map(|file| file.path().clone()).collect();
        assert_eq!(paths.len(), 2 * plain.len());
    }
}
