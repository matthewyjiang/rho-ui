//! Which lines of which files are test code.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use anyhow::{ensure, Result};

use super::source::{items, split_top, Item, Source};

/// Whether all of `file` (a `/`-separated path) is test code by its name.
pub(super) fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_support")
        || file
            .split('/')
            .any(|dir| dir == "tests" || dir == "ui_tests")
}

/// The test lines of each file of `files`, (path, name, source):
/// all of a test file, which is one [`is_test_file`] names or a test-gated
/// `mod x;` (or a test file's `mod x;`) leads to, and the bodies of the
/// test-gated items of the others.
pub(super) fn test_lines(files: &[(PathBuf, String, Source)]) -> Result<Vec<Vec<bool>>> {
    let index: BTreeMap<PathBuf, usize> = files
        .iter()
        .enumerate()
        .map(|(i, (path, ..))| (normalize(path), i))
        .collect();
    let items: Vec<Vec<Item>> = files.iter().map(|(.., source)| items(source)).collect();
    let mut whole: BTreeSet<usize> = files
        .iter()
        .enumerate()
        .filter(|(_, (_, name, _))| is_test_file(name))
        .map(|(i, _)| i)
        .collect();
    // Each file once as a test file, once for its test-gated `mod x;`.
    let mut followed: BTreeSet<(usize, bool)> = BTreeSet::new();
    loop {
        let mut found = Vec::new();
        for (i, (path, ..)) in files.iter().enumerate() {
            let all = whole.contains(&i);
            if !followed.insert((i, all)) {
                continue;
            }
            for item in &items[i] {
                let declared = item.top && item.body.is_none() && item.module.is_some();
                if declared && (all || is_test_gated(item)) {
                    let target = normalize(&resolve(path, item)?);
                    let target = *index.get(&target).ok_or_else(|| {
                        anyhow::anyhow!(
                            "{}: `mod` names {}, outside crates/",
                            path.display(),
                            target.display()
                        )
                    })?;
                    found.push(target);
                }
            }
        }
        let before = whole.len();
        whole.extend(found);
        if whole.len() == before {
            break;
        }
    }
    Ok(files
        .iter()
        .enumerate()
        .map(|(i, (.., source))| {
            let mut lines = vec![whole.contains(&i); source.lines()];
            for item in items[i].iter().filter(|item| is_test_gated(item)) {
                if let Some(body) = &item.body {
                    lines[source.line_of(body.start)..=source.line_of(body.end)].fill(true);
                }
            }
            lines
        })
        .collect())
}

/// `path` with its `.` and `..` resolved, as a `#[path = "../x.rs"]` has.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

fn is_test_gated(item: &Item) -> bool {
    item.attrs.iter().any(|attr| {
        attr.strip_prefix("#[cfg(")
            .and_then(|rest| rest.strip_suffix(")]"))
            .is_some_and(test_only)
    })
}

/// Whether a `cfg` predicate, whitespace left out, holds only in test
/// builds: `test` or `feature="test-support"`, alone, in an `all(..)`,
/// or as every term of an `any(..)`.
fn test_only(predicate: &str) -> bool {
    let test_term = |term: &str| matches!(term, "test" | "feature=\"test-support\"");
    if test_term(predicate) {
        return true;
    }
    let terms = |name: &str| {
        predicate
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
            .map(split_top)
    };
    terms("all").is_some_and(|terms| terms.into_iter().any(test_only))
        || terms("any").is_some_and(|terms| terms.into_iter().all(test_term))
}

/// The file the `mod x;` `item`, declared in `file`, names; an error when
/// there is none.
fn resolve(file: &Path, item: &Item) -> Result<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new(""));
    if let Some(path) = item.path() {
        let path = dir.join(path);
        ensure!(
            path.is_file(),
            "{}: `#[path]` names no file: {}",
            file.display(),
            path.display()
        );
        return Ok(path);
    }
    let name = item.module.as_deref().unwrap_or_default();
    // A crate root, or an integration test's, declares modules beside it.
    let root = matches!(
        file.file_name().and_then(|name| name.to_str()),
        Some("mod.rs" | "lib.rs" | "main.rs")
    ) || dir.file_name().is_some_and(|name| name == "tests");
    let base = if root {
        dir.to_path_buf()
    } else {
        dir.join(file.file_stem().unwrap_or_default())
    };
    let candidates = [
        base.join(format!("{name}.rs")),
        base.join(name).join("mod.rs"),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("{}: `mod {name};` names no file", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_test_only_cfg_gates_test_code() {
        let cases = [
            ("test", true),
            ("all(test,unix)", true),
            ("all(feature=\"test-support\",local)", true),
            ("any(test,feature=\"test-support\")", true),
            ("feature=\"test-support\"", true),
            ("any(unix,test)", false),
            ("not(test)", false),
            ("all(not(test),unix)", false),
            ("unix", false),
        ];
        for (predicate, want) in cases {
            assert_eq!(test_only(predicate), want, "{predicate}");
        }
    }
}
