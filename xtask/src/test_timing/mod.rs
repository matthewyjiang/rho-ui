//! `cargo xtask check-test-timing`: fails on test code that synchronizes
//! on wall-clock time, the source of most CI flakes.
//!
//! Test code ([`scope`], found by parsing each file with syn; one that
//! doesn't parse fails the check) is: files named `*_tests.rs`, `tests.rs` or
//! `test_support*`, files under a `tests/` or `ui_tests/` directory, the
//! items a test-only `cfg` gates (`test` or `feature = "test-support"`,
//! alone, in an `all(..)`, or making up an `any(..)`), the file a gated
//! `mod x;` names, every module a test file declares, and a file whose own
//! `#![cfg(..)]` is test-only. Each hit prints
//! `<rule>: <file>:<line>: <what>` and a `fix:` line ([`rules`]). A line is
//! exempt with `// timing-ok: <reason>` on it, or on a comment-only line
//! just above; a marker without a reason is itself a hit. The rules read
//! masked source ([`source`]), so comments and literals never match.
//!
//! Known gaps: `duration_since` or subtraction on real instants;
//! `park_timeout`, `wait_timeout`, `timeout_at` and `interval`; C strings
//! (`cr"…"`) in the masked text; a deadline held in a `let`, or in a const of another file;
//! functions inside macro invocations.

mod rules;
mod scope;
mod source;

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context as _, Result};

use rules::{scan, Hit, Rule};
use source::Source;

/// A `.rs` file under `crates/`, read and parsed.
struct File {
    path: PathBuf,
    /// Its path from the workspace root, `/`-separated, as hits print it.
    name: String,
    source: Source,
    parsed: scope::Parsed,
}

/// What a run read and found.
struct Report {
    hits: Vec<(String, Hit)>,
    test_files: usize,
    test_lines: usize,
}

/// Runs the check over `crates/` under `root`; fails on any hit, and when
/// it read no test code at all.
pub(crate) fn check(root: &Path) -> Result<()> {
    let report = run(root)?;
    for (file, hit) in &report.hits {
        println!(
            "{}: {file}:{}: {}\n  fix: {}",
            hit.rule.name(),
            hit.line,
            hit.what,
            hit.rule.fix()
        );
    }
    let counts = Rule::ALL.map(|rule| {
        let n = report
            .hits
            .iter()
            .filter(|(_, hit)| hit.rule == rule)
            .count();
        format!("{n} {}", rule.name())
    });
    ensure!(
        report.hits.is_empty(),
        "{} timing hit(s) in test code: {}",
        report.hits.len(),
        counts.join(", ")
    );
    println!(
        "check-test-timing: {} test lines in {} files, no hits",
        report.test_lines, report.test_files
    );
    Ok(())
}

fn run(root: &Path) -> Result<Report> {
    let crates = root.join("crates");
    let mut paths = Vec::new();
    rust_files(&crates, &mut paths)?;
    paths.sort();
    let files = paths
        .into_iter()
        .map(|path| {
            let raw =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            let name = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let parsed = scope::parse(&name, &raw)?;
            Ok(File {
                path,
                name,
                source: Source::new(raw),
                parsed,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let in_test = scope::test_lines(&files)?;

    let mut report = Report {
        hits: Vec::new(),
        test_files: 0,
        test_lines: 0,
    };
    for (
        File {
            name,
            source,
            parsed,
            ..
        },
        in_test,
    ) in files.iter().zip(&in_test)
    {
        let lines = in_test.iter().filter(|line| **line).count();
        if lines > 0 {
            report.test_files += 1;
            report.test_lines += lines;
        }
        report.hits.extend(
            scan(source, in_test, &parsed.fns)
                .into_iter()
                .map(|hit| (name.clone(), hit)),
        );
    }
    ensure!(
        report.test_lines > 0,
        "read no test code under {}: the check would pass without checking anything",
        crates.display()
    );
    Ok(report)
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree under a fresh temp directory, from (path, contents) pairs.
    fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("xtask-test-timing-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, contents) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("a file has a parent")).expect("mkdir");
            fs::write(path, contents).expect("write");
        }
        root
    }

    /// The files and lines a run over `files` flags.
    fn flagged(name: &str, files: &[(&str, &str)]) -> Vec<(String, usize)> {
        let root = tree(name, files);
        let report = run(&root);
        fs::remove_dir_all(&root).expect("cleans up");
        report
            .expect("runs")
            .hits
            .into_iter()
            .map(|(file, hit)| (file, hit.line))
            .collect()
    }

    const SLEEP: &str = "fn a() { std::thread::sleep(D); }\n";

    /// Test-gated items are scanned, however their attributes wrap; code
    /// around them, and items `any(.., test)` or `not(test)` gate, isn't.
    #[test]
    fn test_gated_items_are_scanned_and_nothing_else() {
        let lib = "\
fn product() { std::thread::sleep(D); }
#[cfg(test)]
#[expect(
    clippy::x,
    reason = \"y\"
)]
mod tests {
    const BRACE: &str = \"}\";
    fn a() { std::thread::sleep(D); }
}
fn after() { std::thread::sleep(D); }
#[cfg(all(
    test,
    unix
))]
mod b { fn b() { std::thread::sleep(D); } }
#[cfg(test)] mod t { fn t() { std::thread::sleep(D); } }
#[cfg(any(unix, test))]
mod c { fn c() { std::thread::sleep(D); } }
#[cfg(not(test))]
mod d { fn d() { std::thread::sleep(D); } }
#[cfg(any(test, feature = \"test-support\"))]
pub fn local() { std::thread::sleep(D); }
struct S {
    #[cfg(test)]
    field: u8,
}
impl S { fn s() { std::thread::sleep(D); } }
fn arms(x: u8) {
    match x {
        #[cfg(test)]
        0 => {}
        _ => {}
    }
    std::thread::sleep(D);
}
#[cfg(test)]
fn png(rgba: [u8; 4]) { std::thread::sleep(D); }
struct R { name: &'static str, cb: fn(u8) }
const BIG: usize = 1 << 20;
fn spawn() { run(async move |cx| cx.go().await); }
#[cfg(test)]
mod late { fn l() { std::thread::sleep(D); } }
#[cfg(test)]
macro_rules! m { () => { std::thread::sleep(D) }; }
#[cfg(test)]
mod drifted;
impl S {
    #[cfg(test)]
    fn in_impl() { std::thread::sleep(D); }
}
trait T {
    #[cfg(test)]
    fn in_trait() { std::thread::sleep(D); }
}
mod inner;
";
        let lib_rs = "crates/x/src/lib.rs".to_owned();
        assert_eq!(
            flagged(
                "items",
                &[
                    ("crates/x/src/lib.rs", lib),
                    ("crates/x/src/drifted.rs", SLEEP),
                    (
                        "crates/x/src/inner.rs",
                        "#![cfg(test)]\nfn i() { std::thread::sleep(D); }\n"
                    ),
                ]
            ),
            [
                ("crates/x/src/drifted.rs".to_owned(), 1),
                ("crates/x/src/inner.rs".to_owned(), 2),
                (lib_rs.clone(), 9),
                (lib_rs.clone(), 16),
                (lib_rs.clone(), 17),
                (lib_rs.clone(), 23),
                (lib_rs.clone(), 38),
                (lib_rs.clone(), 43),
                (lib_rs.clone(), 45),
                (lib_rs.clone(), 50),
                (lib_rs, 54),
            ]
        );
    }

    /// A gated `mod x;` is followed to `x.rs`, `x/mod.rs` or its `#[path]`,
    /// and a test file's modules to theirs; a product module isn't, nor is
    /// a product `mod` that names no file an error.
    #[test]
    fn a_gated_mod_declaration_is_followed_to_its_file() {
        let found = flagged(
            "mod",
            &[
                (
                    "crates/x/src/lib.rs",
                    "#[cfg(test)]\nmod local;\n\
                     #[cfg(all(feature = \"test-support\", local))]\npub mod fake;\n\
                     #[cfg(test)]\n#[path = \"other_name.rs\"]\nmod named;\n\
                     mod product;\n#[cfg(windows)]\nmod missing;\n",
                ),
                ("crates/x/src/local.rs", "mod deeper;\n"),
                ("crates/x/src/local/deeper.rs", SLEEP),
                ("crates/x/src/fake/mod.rs", SLEEP),
                ("crates/x/src/other_name.rs", SLEEP),
                ("crates/x/src/product.rs", SLEEP),
            ],
        );
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(
            files,
            [
                "crates/x/src/fake/mod.rs",
                "crates/x/src/local/deeper.rs",
                "crates/x/src/other_name.rs"
            ]
        );
    }

    /// A file syn can't parse fails the run, named, rather than going
    /// unread.
    #[test]
    fn a_file_that_does_not_parse_fails() {
        let root = tree(
            "unparsed",
            &[
                ("crates/x/src/lib.rs", "fn a( {}\n"),
                ("crates/x/tests/t.rs", SLEEP),
            ],
        );
        let ran = run(&root);
        fs::remove_dir_all(&root).expect("cleans up");
        assert!(ran.is_err_and(|error| error.to_string().contains("crates/x/src/lib.rs:1")));
    }

    /// Reading no test code fails rather than passing.
    #[test]
    fn reading_no_test_code_fails() {
        let root = tree("empty", &[("crates/x/src/lib.rs", "fn a() {}\n")]);
        let ran = run(&root);
        fs::remove_dir_all(&root).expect("cleans up");
        assert!(ran.is_err_and(|error| error.to_string().contains("read no test code")));
    }
}
