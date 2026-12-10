//! `cargo xtask check-test-timing`: fails on test code that synchronizes
//! on wall-clock time, the source of most CI flakes.
//!
//! It reads test code only: files named `*_tests.rs`, `tests.rs` or
//! `test_support*`, files under a `tests/` or `ui_tests/` directory, and
//! the inline `#[cfg(test)] mod name { .. }` modules of other files. Each
//! hit prints `<rule>: <file>:<line>: <what>` and a `fix:` line. A line is
//! exempt with `// timing-ok: <reason>` on it or on the line above; a
//! marker without a reason is itself a hit.
//!
//! It matches text, not syntax: a string literal holding `//` or an
//! unbalanced brace can confuse it, which is fine for test code.

use std::{fmt, fs, path::Path};

use anyhow::{Context as _, Result};

/// One rule of the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    Sleep,
    ElapsedAssert,
    ShortDeadline,
    Marker,
}

impl Rule {
    fn name(self) -> &'static str {
        match self {
            Self::Sleep => "timing/sleep",
            Self::ElapsedAssert => "timing/elapsed-assert",
            Self::ShortDeadline => "timing/short-deadline",
            Self::Marker => "timing/marker",
        }
    }

    fn fix(self) -> &'static str {
        match self {
            Self::Sleep => {
                "wait on an event, channel or condition behind the tripwire helper \
                 (`wait_until`, `WAIT`), or use a paused/fake clock"
            }
            Self::ElapsedAssert => {
                "assert the behavior; bound the wait with a tripwire `timeout` instead"
            }
            Self::ShortDeadline => {
                "use the tripwire constant (`WAIT`); replace a negative wait with a \
                 positive wait on what should appear"
            }
            Self::Marker => "give the marker a one-line reason: `// timing-ok: <reason>`",
        }
    }
}

/// A flagged line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) rule: Rule,
    /// 1-based.
    pub(crate) line: usize,
    pub(crate) what: String,
}

/// A hit with the file it is in, as the check prints it.
struct Located<'a> {
    file: &'a str,
    hit: &'a Hit,
}

impl fmt::Display for Located<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Hit { rule, line, what } = self.hit;
        write!(
            f,
            "{}: {}:{line}: {what}\n  fix: {}",
            rule.name(),
            self.file,
            rule.fix()
        )
    }
}

/// Runs the check over `crates/` under `root`; fails when anything is hit.
pub(crate) fn check(root: &Path) -> Result<()> {
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files)?;
    anyhow::ensure!(
        !files.is_empty(),
        "no Rust files under {}: the check would pass without reading anything",
        root.join("crates").display()
    );
    files.sort();
    let mut hit_rules = Vec::new();
    for path in &files {
        let source =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let relative = path.strip_prefix(root).unwrap_or(path);
        let file = relative.to_string_lossy().replace('\\', "/");
        for hit in scan(&file, &source) {
            println!(
                "{}",
                Located {
                    file: &file,
                    hit: &hit
                }
            );
            hit_rules.push(hit.rule);
        }
    }
    let count = |rule: Rule| hit_rules.iter().filter(|hit| **hit == rule).count();
    let total = hit_rules.len();
    anyhow::ensure!(
        total == 0,
        "{total} timing hit(s) in test code: {} sleep, {} elapsed-assert, {} short-deadline, \
         {} marker",
        count(Rule::Sleep),
        count(Rule::ElapsedAssert),
        count(Rule::ShortDeadline),
        count(Rule::Marker),
    );
    println!("check-test-timing: {} files, no hits", files.len());
    Ok(())
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<()> {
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

/// Whether all of `file` (a `/`-separated path) is test code.
fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_support")
        || file
            .split('/')
            .any(|dir| dir == "tests" || dir == "ui_tests")
}

/// The hits in `source`, the contents of `file`.
pub(crate) fn scan(file: &str, source: &str) -> Vec<Hit> {
    let lines: Vec<&str> = source.lines().collect();
    let code: Vec<String> = lines.iter().map(|line| strip_comment(line)).collect();
    let in_test = if is_test_file(file) {
        vec![true; lines.len()]
    } else {
        cfg_test_modules(&code)
    };
    let mut hits = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !in_test[index] {
            continue;
        }
        let number = index + 1;
        if let Some(rest) = line.split_once("timing-ok").map(|(_, rest)| rest) {
            let reason = rest.strip_prefix(':').map_or("", str::trim);
            if reason.is_empty() {
                hits.push(Hit {
                    rule: Rule::Marker,
                    line: number,
                    what: "`timing-ok` marker without a reason".into(),
                });
            }
        }
        let exempt = |hit: &Hit| {
            let marked = |at: usize| {
                lines
                    .get(at)
                    .and_then(|line| line.split_once("timing-ok:"))
                    .is_some_and(|(_, reason)| !reason.trim().is_empty())
            };
            hit.rule != Rule::Marker && (marked(index) || index > 0 && marked(index - 1))
        };
        let statement = || statement_from(&code, index);
        hits.extend(
            [
                sleep(&code[index]),
                elapsed_assert(&code[index], statement),
                short_deadline(&code[index], statement),
            ]
            .into_iter()
            .flatten()
            .map(|(rule, what)| Hit {
                rule,
                line: number,
                what,
            })
            .filter(|hit| !exempt(hit)),
        );
    }
    hits
}

/// Which lines lie in an inline `#[cfg(test)] mod name { .. }`.
fn cfg_test_modules(code: &[String]) -> Vec<bool> {
    let mut in_test = vec![false; code.len()];
    let mut index = 0;
    while index < code.len() {
        if code[index].trim() != "#[cfg(test)]" {
            index += 1;
            continue;
        }
        let mut item = index + 1;
        while code
            .get(item)
            .is_some_and(|line| line.trim_start().starts_with("#["))
        {
            item += 1;
        }
        let is_inline_mod = code.get(item).is_some_and(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("pub").map_or(line, |rest| {
                rest.trim_start()
                    .strip_prefix('(')
                    .and_then(|rest| rest.split_once(')'))
                    .map_or(rest, |(_, rest)| rest)
                    .trim_start()
            });
            line.starts_with("mod ") && line.contains('{')
        });
        if !is_inline_mod {
            index = item;
            continue;
        }
        let mut depth = 0_i64;
        let mut end = item;
        for (at, line) in code.iter().enumerate().skip(item) {
            depth += brace_delta(line);
            end = at;
            if depth <= 0 {
                break;
            }
        }
        in_test[item..=end].fill(true);
        index = end + 1;
    }
    in_test
}

fn brace_delta(line: &str) -> i64 {
    line.chars().fold(0, |depth, c| match c {
        '{' => depth + 1,
        '}' => depth - 1,
        _ => depth,
    })
}

/// `line` up to a `//` comment outside a string literal.
fn strip_comment(line: &str) -> String {
    let mut in_string = false;
    let mut escaped = false;
    let mut previous = '\0';
    for (at, c) in line.char_indices() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '/' && previous == '/' {
            return line[..at - 1].to_owned();
        }
        previous = c;
    }
    line.to_owned()
}

/// The code from line `index` until its parentheses close, at most 8
/// lines: one call or macro, however it is wrapped.
fn statement_from(code: &[String], index: usize) -> String {
    let mut depth = 0_i64;
    let mut text = String::new();
    for line in code.iter().skip(index).take(8) {
        text.push_str(line);
        text.push('\n');
        depth += line.chars().fold(0, |depth, c| match c {
            '(' => depth + 1,
            ')' => depth - 1,
            _ => depth,
        });
        if depth <= 0 {
            break;
        }
    }
    text
}

/// Whether `needle` occurs in `code` not right after an identifier
/// character, so `timeout(` doesn't match `recv_timeout(`.
fn has_word(code: &str, needle: &str) -> bool {
    code.match_indices(needle).any(|(at, _)| {
        !code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

fn sleep(code: &str) -> Option<(Rule, String)> {
    const CALLS: [&str; 6] = [
        "thread::sleep(",
        "time::sleep(",
        "sleep_until(",
        "Timer::after(",
        "Timer::at(",
        "async_io::Timer",
    ];
    CALLS.iter().find(|call| code.contains(**call)).map(|call| {
        (
            Rule::Sleep,
            format!("`{}` waits on wall-clock time", call.trim_end_matches('(')),
        )
    })
}

fn elapsed_assert(code: &str, statement: impl Fn() -> String) -> Option<(Rule, String)> {
    if !has_word(code, "assert") && !has_word(code, "debug_assert") {
        return None;
    }
    let statement = statement();
    ["Instant::now()", "SystemTime::now()", ".elapsed()"]
        .iter()
        .find(|clock| statement.contains(**clock))
        .map(|clock| {
            (
                Rule::ElapsedAssert,
                format!("an assertion reads `{clock}`, wall-clock time"),
            )
        })
}

fn short_deadline(code: &str, statement: impl Fn() -> String) -> Option<(Rule, String)> {
    if let Some(wait) = ["WaitQuiet", "wait_for_quiet"]
        .iter()
        .find(|wait| has_word(code, wait))
    {
        return Some((
            Rule::ShortDeadline,
            format!("`{wait}` is a negative wait: it passes by waiting out a clock"),
        ));
    }
    let call = ["timeout(", "recv_timeout(", "WaitTimeout"]
        .into_iter()
        .find(|call| has_word(code, call))?;
    let statement = statement();
    short_literal(&statement).map(|literal| {
        (
            Rule::ShortDeadline,
            format!(
                "`{}` given `{literal}`, a deadline under 1 s",
                call.trim_end_matches('(')
            ),
        )
    })
}

/// The first literal `Duration` under one second in `code`.
fn short_literal(code: &str) -> Option<String> {
    code.match_indices("Duration::from_").find_map(|(at, _)| {
        let rest = &code[at + "Duration::from_".len()..];
        let (unit, rest) = rest.split_once('(')?;
        let (argument, _) = rest.split_once(')')?;
        let value: f64 = argument.trim().replace('_', "").parse().ok()?;
        let seconds = match unit {
            "secs" | "secs_f32" | "secs_f64" => value,
            "millis" => value / 1e3,
            "micros" => value / 1e6,
            "nanos" => value / 1e9,
            _ => return None,
        };
        (seconds < 1.0).then(|| format!("Duration::from_{unit}({})", argument.trim()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(file: &str, source: &str) -> Vec<(Rule, usize)> {
        scan(file, source)
            .into_iter()
            .map(|hit| (hit.rule, hit.line))
            .collect()
    }

    /// A sleep in test code is flagged, a marked one is not, and product
    /// code outside `#[cfg(test)]` is never read.
    #[test]
    fn sleep_is_flagged_in_test_code_only() {
        let source = "\
fn product() { std::thread::sleep(D); }
#[cfg(test)]
mod tests {
    fn a() { std::thread::sleep(D); }
    // timing-ok: the poll interval of a tripwire helper
    fn b() { smol::Timer::after(D).await; }
}
";
        assert_eq!(rules("crates/x/src/lib.rs", source), [(Rule::Sleep, 4)]);
    }

    #[test]
    fn an_assertion_on_elapsed_time_is_flagged() {
        let source = "\
assert!(
    started.elapsed() < LIMIT
);
assert!(started.elapsed() < LIMIT); // timing-ok: measures the clock itself
";
        assert_eq!(
            rules("crates/x/tests/a.rs", source),
            [(Rule::ElapsedAssert, 1)]
        );
    }

    #[test]
    fn a_short_deadline_or_negative_wait_is_flagged() {
        let source = "\
let got = rx.recv_timeout(Duration::from_millis(200));
let got = tokio::time::timeout(
    Duration::from_millis(100),
    rx.recv(),
);
let got = rx.recv_timeout(Duration::from_secs(10));
ui.wait_for_quiet();
// timing-ok: the child must stay silent for its whole life
ui.wait_for_quiet();
";
        assert_eq!(
            rules("crates/x/src/a_tests.rs", source),
            [
                (Rule::ShortDeadline, 1),
                (Rule::ShortDeadline, 2),
                (Rule::ShortDeadline, 7)
            ]
        );
    }

    /// A root without `crates/` fails instead of passing on nothing read.
    #[test]
    fn a_missing_tree_fails() {
        let empty = std::env::temp_dir().join("rho-td-check-test-timing-missing");
        assert!(check(&empty).is_err());
    }

    /// A marker without a reason exempts nothing and is a hit itself.
    #[test]
    fn a_marker_needs_a_reason() {
        let source = "std::thread::sleep(D); // timing-ok:\n";
        assert_eq!(
            rules("crates/x/src/ui_tests/a.rs", source),
            [(Rule::Marker, 1), (Rule::Sleep, 1)]
        );
    }
}
