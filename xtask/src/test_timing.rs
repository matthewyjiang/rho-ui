//! `cargo xtask check-test-timing`: fails on test code that synchronizes
//! on wall-clock time, the source of most CI flakes.
//!
//! Test code is: files named `*_tests.rs`, `tests.rs` or `test_support*`,
//! files under a `tests/` or `ui_tests/` directory, the fake daemon
//! (`rho-ui-core/src/fake_daemon*`), the modules that `cfg(test)` or
//! `cfg(all(.., test, ..))` gates (inline, or a `mod x;` followed to its
//! file), and every module such a file declares. Each hit prints
//! `<rule>: <file>:<line>: <what>` and a `fix:` line. A line is exempt with
//! `// timing-ok: <reason>` on it, or on a comment-only line just above; a
//! marker without a reason is itself a hit.
//!
//! The rules read [`mask`]ed source, so comments and literals never match.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context as _, Result};

/// One rule of the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    Sleep,
    ElapsedAssert,
    ShortDeadline,
    Marker,
}

impl Rule {
    const ALL: [Self; 4] = [
        Self::Sleep,
        Self::ElapsedAssert,
        Self::ShortDeadline,
        Self::Marker,
    ];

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
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
    /// 1-based.
    line: usize,
    rule: Rule,
    what: String,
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
    let mut files = Vec::new();
    for path in paths {
        let raw =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let source = Source::new(raw);
        let mods = mod_decls(&source)
            .into_iter()
            .map(|decl| Ok((decl.test, resolve(&path, &decl)?)))
            .collect::<Result<Vec<_>>>()?;
        files.push((path, name, source, mods));
    }

    // Whole test files: by name, then every file a test file declares or a
    // `cfg(test)` declaration names, until nothing new turns up.
    let mut whole: BTreeSet<PathBuf> = files
        .iter()
        .filter(|(_, name, ..)| is_test_file(name))
        .map(|(path, ..)| path.clone())
        .collect();
    loop {
        let found: Vec<PathBuf> = files
            .iter()
            .flat_map(|(path, _, _, mods)| {
                let all = whole.contains(path);
                mods.iter()
                    .filter(move |(test, _)| all || *test)
                    .map(|(_, target)| target.clone())
            })
            .filter(|target| !whole.contains(target))
            .collect();
        if found.is_empty() {
            break;
        }
        whole.extend(found);
    }

    let mut report = Report {
        hits: Vec::new(),
        test_files: 0,
        test_lines: 0,
    };
    for (path, name, source, _) in &files {
        let in_test = if whole.contains(path) {
            vec![true; source.lines()]
        } else {
            source.inline_test_modules()
        };
        let lines = in_test.iter().filter(|line| **line).count();
        if lines > 0 {
            report.test_files += 1;
            report.test_lines += lines;
        }
        report.hits.extend(
            scan(source, &in_test)
                .into_iter()
                .map(|hit| (name.clone(), hit)),
        );
    }
    ensure!(
        report.test_files > 0 && report.test_lines > 0,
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

/// Whether all of `file` (a `/`-separated path) is test code by its name.
fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_support")
        || file
            .split('/')
            .any(|dir| dir == "tests" || dir == "ui_tests")
        || file.starts_with("crates/rho-ui-core/src/fake_daemon")
}

/// A file's text and its [`mask`]ed twin, which has the same bytes at
/// the same offsets except that comments and literals are spaces.
struct Source {
    raw: String,
    masked: String,
    /// The byte offset each line starts at.
    starts: Vec<usize>,
}

impl Source {
    fn new(raw: String) -> Self {
        let masked = mask(&raw);
        let starts = std::iter::once(0)
            .chain(raw.match_indices('\n').map(|(at, _)| at + 1))
            .filter(|at| *at < raw.len() || raw.is_empty())
            .collect();
        Self {
            raw,
            masked,
            starts,
        }
    }

    fn lines(&self) -> usize {
        self.starts.len()
    }

    /// Line `index` (0-based) of `text`, without its newline.
    fn line<'a>(&self, text: &'a str, index: usize) -> &'a str {
        let end = self
            .starts
            .get(index + 1)
            .map_or(text.len(), |next| next - 1);
        text[self.starts[index]..end].trim_end_matches('\r')
    }

    /// The 0-based line of byte offset `at`.
    fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at) - 1
    }

    /// Which lines lie in an inline module that a test `cfg` gates.
    fn inline_test_modules(&self) -> Vec<bool> {
        let mut in_test = vec![false; self.lines()];
        for item in items(self) {
            if let Item {
                test: true,
                inline: Some(open),
                ..
            } = item
            {
                let close = matching(&self.masked, open).unwrap_or(self.masked.len() - 1);
                let (from, to) = (self.line_of(open), self.line_of(close));
                in_test[from..=to].fill(true);
            }
        }
        in_test
    }
}

/// `source` with every comment, string, raw string and char literal
/// turned to spaces, newlines kept, so offsets and lines are unchanged.
fn mask(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let ident =
        |at: usize| at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
    let mut at = 0;
    while at < bytes.len() {
        let end = match &bytes[at..] {
            [b'/', b'/', ..] => source[at..].find('\n').map_or(bytes.len(), |n| at + n),
            [b'/', b'*', ..] => {
                let (mut depth, mut i) = (0_usize, at);
                loop {
                    match bytes.get(i..i + 2) {
                        Some(b"/*") => (depth, i) = (depth + 1, i + 2),
                        Some(b"*/") => {
                            (depth, i) = (depth - 1, i + 2);
                            if depth == 0 {
                                break i;
                            }
                        }
                        Some(_) => i += 1,
                        None => break bytes.len(),
                    }
                }
            }
            [b'r', b'"' | b'#', ..] | [b'b', b'r', b'"' | b'#', ..] if !ident(at) => {
                let open = at + if bytes[at] == b'b' { 2 } else { 1 };
                let hashes = bytes[open..].iter().take_while(|b| **b == b'#').count();
                if bytes.get(open + hashes) == Some(&b'"') {
                    let close = format!("\"{}", "#".repeat(hashes));
                    source[open + hashes + 1..]
                        .find(&close)
                        .map_or(bytes.len(), |n| open + hashes + 1 + n + close.len())
                } else {
                    at + 1
                }
            }
            [b'"', ..] => {
                let mut i = at + 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                (i + 1).min(bytes.len())
            }
            [b'\'', b'\\', ..] => source[at + 3..]
                .find('\'')
                .map_or(bytes.len(), |n| at + 3 + n + 1),
            [b'\'', ..] => {
                let width = source[at + 1..].chars().next().map_or(0, char::len_utf8);
                if width > 0 && bytes.get(at + 1 + width) == Some(&b'\'') {
                    at + 2 + width
                } else {
                    at + 1
                }
            }
            _ => at + 1,
        };
        if end > at + 1 {
            for byte in &mut out[at..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        at = end;
    }
    String::from_utf8(out).expect("masking writes only ASCII over whole characters")
}

/// The offset of the bracket that closes the one at `open` in masked text.
fn matching(masked: &str, open: usize) -> Option<usize> {
    let (opener, closer) = match masked.as_bytes()[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        _ => return None,
    };
    let mut depth = 0_usize;
    for (at, byte) in masked.bytes().enumerate().skip(open) {
        if byte == opener {
            depth += 1;
        } else if byte == closer {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// A `mod` item and the attributes above it.
struct Item {
    /// A `cfg` above it selects test builds only.
    test: bool,
    name: String,
    /// Its `#[path = ".."]`.
    path: Option<String>,
    /// The offset of its `{`, for an inline module.
    inline: Option<usize>,
    /// At the top level of the file, not inside another item.
    top: bool,
}

/// Every `mod` item in `source` whose `mod` starts a line.
fn items(source: &Source) -> Vec<Item> {
    let mut items = Vec::new();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut depth = 0_i64;
    for index in 0..source.lines() {
        let line = source.line(&source.masked, index);
        let code = line.trim();
        if code.starts_with("#[") {
            attrs.push((
                code.to_owned(),
                source.line(&source.raw, index).trim().to_owned(),
            ));
        } else if !code.is_empty() {
            if let Some(rest) = strip_visibility(code).strip_prefix("mod ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                let after = rest[name.len()..].trim_start();
                let inline = after
                    .starts_with('{')
                    .then(|| source.starts[index] + line.find('{').unwrap_or_default());
                if after.starts_with(';') || inline.is_some() {
                    items.push(Item {
                        test: attrs.iter().any(|(attr, _)| is_test_cfg(attr)),
                        name,
                        path: attrs.iter().find_map(|(_, raw)| path_attr(raw)),
                        inline,
                        top: depth == 0,
                    });
                }
            }
            attrs.clear();
        }
        depth += line.bytes().fold(0, |d, b| match b {
            b'{' => d + 1,
            b'}' => d - 1,
            _ => d,
        });
    }
    items
}

/// A top-level `mod x;` declaration.
struct ModDecl {
    test: bool,
    name: String,
    path: Option<String>,
}

fn mod_decls(source: &Source) -> Vec<ModDecl> {
    items(source)
        .into_iter()
        .filter(|item| item.top && item.inline.is_none())
        .map(
            |Item {
                 test, name, path, ..
             }| ModDecl { test, name, path },
        )
        .collect()
}

/// The file `decl`, declared in `file`, names; an error when there is none.
fn resolve(file: &Path, decl: &ModDecl) -> Result<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new(""));
    if let Some(path) = &decl.path {
        let path = dir.join(path);
        ensure!(
            path.is_file(),
            "{}: `#[path]` names no file: {}",
            file.display(),
            path.display()
        );
        return Ok(path);
    }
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
        base.join(format!("{}.rs", decl.name)),
        base.join(&decl.name).join("mod.rs"),
    ];
    match candidates.iter().find(|path| path.is_file()) {
        Some(path) => Ok(path.clone()),
        None => bail!("{}: `mod {};` names no file", file.display(), decl.name),
    }
}

fn strip_visibility(code: &str) -> &str {
    let Some(rest) = code.strip_prefix("pub") else {
        return code;
    };
    let rest = rest.trim_start();
    match rest.strip_prefix('(').and_then(|rest| rest.split_once(')')) {
        Some((_, rest)) => rest.trim_start(),
        None => rest,
    }
}

/// The value of a raw `#[path = "x"]` line.
fn path_attr(raw: &str) -> Option<String> {
    let rest = raw
        .strip_prefix("#[path")?
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    let rest = rest.strip_prefix('"')?;
    rest.split_once('"').map(|(path, _)| path.to_owned())
}

/// Whether the attribute is a `cfg` that holds in test builds only:
/// `test`, or an `all(..)` with such a term.
fn is_test_cfg(attr: &str) -> bool {
    attr.strip_prefix("#[cfg(")
        .and_then(|rest| rest.strip_suffix(")]"))
        .is_some_and(test_only)
}

fn test_only(predicate: &str) -> bool {
    let predicate = predicate.trim();
    predicate == "test"
        || predicate
            .strip_prefix("all")
            .and_then(|rest| rest.trim_start().strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|terms| split_top(terms).into_iter().any(test_only))
}

/// `list` split at its top-level commas.
fn split_top(list: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut from) = (Vec::new(), 0_i64, 0);
    for (at, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&list[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[from..]);
    parts
}

/// A `// timing-ok` marker on a line.
struct Marker {
    has_reason: bool,
    /// The line holds the comment and nothing else.
    alone: bool,
}

fn marker(raw: &str, masked: &str) -> Option<Marker> {
    let at = raw
        .match_indices("timing-ok")
        .map(|(at, _)| at)
        .find(|at| masked.as_bytes().get(*at) == Some(&b' ') && raw[..*at].contains("//"))?;
    let reason = raw[at + "timing-ok".len()..]
        .strip_prefix(':')
        .map_or("", str::trim);
    Some(Marker {
        has_reason: !reason.is_empty(),
        alone: masked.trim().is_empty(),
    })
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether [`calls`] counts a match right after a `.`.
#[derive(Clone, Copy)]
enum Dot {
    /// A method may have this name: `rx.recv_timeout(..)`.
    Allowed,
    /// A method of this name is something else: `input.timeout()`.
    Excluded,
}

/// The offsets of `needle` in `code` that start a word: not right after an
/// identifier character, nor after a `.` unless `dot` allows it, nor
/// right after `fn`.
fn calls<'a>(code: &'a str, needle: &'a str, dot: Dot) -> impl Iterator<Item = usize> + 'a {
    code.match_indices(needle)
        .map(|(at, _)| at)
        .filter(move |at| {
            let before = at.checked_sub(1).map(|i| code.as_bytes()[i]);
            let ok = match before {
                Some(b) if is_ident(b) => false,
                Some(b'.') => matches!(dot, Dot::Allowed),
                _ => true,
            };
            ok && !code[..*at].trim_end().ends_with("fn")
        })
}

/// The hits in the lines of `source` that `in_test` marks.
fn scan(source: &Source, in_test: &[bool]) -> Vec<Hit> {
    let code = source.masked.as_str();
    let found: BTreeSet<Hit> = [sleeps(code), elapsed_asserts(code), short_deadlines(code)]
        .into_iter()
        .flatten()
        .map(|(at, rule, what)| Hit {
            line: source.line_of(at),
            rule,
            what,
        })
        .collect();
    exempt(source, in_test, found)
}

/// A hit at a byte offset.
type Found = (usize, Rule, String);

fn sleeps(code: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut hit = |at, rule, what| found.push((at, rule, what));
    for needle in [
        "sleep(",
        "sleep_until(",
        "Timer::after(",
        "Timer::at(",
        "async_io::Timer",
    ] {
        for at in calls(code, needle, Dot::Excluded) {
            hit(
                at,
                Rule::Sleep,
                format!(
                    "`{}` waits on wall-clock time",
                    needle.trim_end_matches('(')
                ),
            );
        }
    }

    found
}

fn elapsed_asserts(code: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut hit = |at, rule, what| found.push((at, rule, what));
    let clocks = ["Instant::now()", "SystemTime::now()", ".elapsed()"];
    let timed: Vec<String> = calls(code, "let ", Dot::Excluded)
        .filter_map(|at| {
            let statement = &code[at..code[at..].find(';').map_or(code.len(), |n| at + n)];
            if !statement.contains(".elapsed()") {
                return None;
            }
            let rest = statement["let ".len()..].trim_start();
            let rest = rest.strip_prefix("mut ").unwrap_or(rest);
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect();
    for at in calls(code, "assert", Dot::Excluded).chain(calls(code, "debug_assert", Dot::Excluded))
    {
        let bang = at
            + code[at..]
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(0);
        if !code[bang..].starts_with("!(") {
            continue;
        }
        let open = bang + 1;
        let Some(close) = matching(code, open) else {
            continue;
        };
        let args = &code[open..close];
        let read = clocks
            .iter()
            .find(|clock| args.contains(**clock))
            .map(|clock| format!("`{clock}`"))
            .or_else(|| {
                timed
                    .iter()
                    .find(|name| {
                        calls(args, name, Dot::Excluded).any(|n| {
                            !args
                                .as_bytes()
                                .get(n + name.len())
                                .copied()
                                .is_some_and(is_ident)
                        })
                    })
                    .map(|name| format!("`{name}`, an elapsed time"))
            });
        if let Some(read) = read {
            hit(
                at,
                Rule::ElapsedAssert,
                format!("an assertion reads {read}, wall-clock time"),
            );
        }
    }

    found
}

fn short_deadlines(code: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut hit = |at, rule, what| found.push((at, rule, what));
    for wait in ["WaitQuiet", "wait_for_quiet"] {
        for at in calls(code, wait, Dot::Allowed) {
            hit(
                at,
                Rule::ShortDeadline,
                format!("`{wait}` is a negative wait: it passes by waiting out a clock"),
            );
        }
    }
    for (needle, method) in [
        ("timeout(", Dot::Excluded),
        ("recv_timeout(", Dot::Allowed),
        ("WaitTimeout(", Dot::Excluded),
    ] {
        for at in calls(code, needle, method) {
            let open = at + needle.len() - 1;
            let Some(close) = matching(code, open) else {
                continue;
            };
            let args = &code[open + 1..close];
            let deadline = split_top(args)[0];
            if let Some(literal) = short_literal(deadline) {
                hit(
                    at,
                    Rule::ShortDeadline,
                    format!(
                        "`{}` given `{literal}`, a deadline under 1 s",
                        needle.trim_end_matches('(')
                    ),
                );
            }
        }
    }

    found
}

/// The hits of `found` in test lines that no marker exempts, and every
/// marker there without a reason.
fn exempt(source: &Source, in_test: &[bool], found: BTreeSet<Hit>) -> Vec<Hit> {
    let code = source.masked.as_str();
    let mut hits = Vec::new();
    for hit in found {
        if !in_test[hit.line] {
            continue;
        }
        let here = marker(
            source.line(&source.raw, hit.line),
            source.line(code, hit.line),
        );
        let above = hit
            .line
            .checked_sub(1)
            .and_then(|line| marker(source.line(&source.raw, line), source.line(code, line)))
            .filter(|marker| marker.alone);
        if [here, above]
            .into_iter()
            .flatten()
            .any(|marker| marker.has_reason)
        {
            continue;
        }
        hits.push(Hit {
            line: hit.line + 1,
            ..hit
        });
    }
    for (line, test) in in_test.iter().enumerate() {
        let reasonless = marker(source.line(&source.raw, line), source.line(code, line))
            .is_some_and(|marker| !marker.has_reason);
        if *test && reasonless {
            hits.push(Hit {
                line: line + 1,
                rule: Rule::Marker,
                what: "`timing-ok` marker without a reason".into(),
            });
        }
    }
    hits.sort();
    hits
}

/// The first literal `Duration` under one second in `code`.
fn short_literal(code: &str) -> Option<String> {
    code.match_indices("from_").find_map(|(at, _)| {
        let rest = &code[at + "from_".len()..];
        let (unit, rest) = rest.split_once('(')?;
        let (argument, _) = rest.split_once(')')?;
        let digits: String = argument
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '_'))
            .filter(|c| *c != '_')
            .collect();
        let value: f64 = digits.parse().ok()?;
        let seconds = match unit {
            "secs" | "secs_f32" | "secs_f64" => value,
            "millis" => value / 1e3,
            "micros" => value / 1e6,
            "nanos" => value / 1e9,
            _ => return None,
        };
        (seconds < 1.0).then(|| format!("from_{unit}({})", argument.trim()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules hit in `source` as the file `file`, as (rule, line).
    fn rules(file: &str, source: &str) -> Vec<(Rule, usize)> {
        let source = Source::new(source.to_owned());
        let in_test = if is_test_file(file) {
            vec![true; source.lines()]
        } else {
            source.inline_test_modules()
        };
        scan(&source, &in_test)
            .into_iter()
            .map(|hit| (hit.rule, hit.line))
            .collect()
    }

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

    /// A sleep in a test module is flagged, whatever its literals hold and
    /// however it is imported; product code before and after it, and a
    /// marked one, are not.
    #[test]
    fn a_sleep_is_flagged_in_test_modules_only() {
        let source = r##"fn product() { std::thread::sleep(D); }
#[cfg(test)]
mod tests {
    const BRACE: &str = "}"; const RAW: &str = r#"/* } */"#; const C: char = '}';
    fn a() { std::thread::sleep(D); }
    // timing-ok: the poll interval of a tripwire helper
    fn b() { smol::Timer::after(D).await; }
    use tokio::time::sleep;
    async fn c() { sleep(D).await; }
}
fn after() { std::thread::sleep(D); }
"##;
        assert_eq!(
            rules("crates/x/src/lib.rs", source),
            [(Rule::Sleep, 5), (Rule::Sleep, 9)]
        );
    }

    /// `cfg(all(.., test))` gates test code; `cfg(any(.., test))` doesn't.
    #[test]
    fn only_a_test_only_cfg_is_test_code() {
        let source = "\
#[cfg(all(test, unix))]
mod a { fn a() { std::thread::sleep(D); } }
#[cfg(any(unix, test))]
mod b { fn b() { std::thread::sleep(D); } }
";
        assert_eq!(rules("crates/x/src/lib.rs", source), [(Rule::Sleep, 2)]);
    }

    /// A trailing marker exempts its own line, not the next.
    #[test]
    fn a_trailing_marker_exempts_only_its_line() {
        let source = "\
std::thread::sleep(D); // timing-ok: keeps the child alive for the kill
std::thread::sleep(D);
";
        assert_eq!(rules("crates/x/tests/a.rs", source), [(Rule::Sleep, 2)]);
    }

    #[test]
    fn an_assertion_on_elapsed_time_is_flagged() {
        let source = "\
assert!(
    started.elapsed() < LIMIT
);
let took = started.elapsed();
assert!(took < LIMIT);
assert!(started.elapsed() < LIMIT); // timing-ok: measures the clock itself
assert!(turn.turn_elapsed() >= Some(ran));
";
        assert_eq!(
            rules("crates/x/tests/a.rs", source),
            [(Rule::ElapsedAssert, 1), (Rule::ElapsedAssert, 5)]
        );
    }

    /// The deadline argument is read, not the future it bounds, nor a
    /// getter of the same name.
    #[test]
    fn a_short_deadline_is_flagged() {
        let source = "\
let got = rx.recv_timeout(Duration::from_millis(200u64));
let quiet = timeout(Duration::from_millis(200), rx.recv()).await;
let got = timeout(WAIT, async { poll(Duration::from_millis(10)).await }).await;
assert_eq!(input.timeout(), None);
// timing-ok: the child must stay silent for its whole life
let quiet = timeout(Duration::from_millis(200), rx.recv()).await;
";
        assert_eq!(
            rules("crates/x/src/a_tests.rs", source),
            [(Rule::ShortDeadline, 1), (Rule::ShortDeadline, 2)]
        );
    }

    /// A marker without a reason exempts nothing and is a hit itself.
    #[test]
    fn a_marker_needs_a_reason() {
        let source = "std::thread::sleep(D); // timing-ok:\n";
        assert_eq!(
            rules("crates/x/src/ui_tests/a.rs", source),
            [(Rule::Sleep, 1), (Rule::Marker, 1)]
        );
    }

    /// `#[cfg(test)] mod x;` makes all of `x.rs` test code.
    #[test]
    fn a_test_mod_declaration_is_followed_to_its_file() {
        let root = tree(
            "mod",
            &[
                (
                    "crates/x/src/main.rs",
                    "#[cfg(test)]\nmod local;\nmod product;\n",
                ),
                (
                    "crates/x/src/local.rs",
                    "fn a() { std::thread::sleep(D); }\n",
                ),
                (
                    "crates/x/src/product.rs",
                    "fn b() { std::thread::sleep(D); }\n",
                ),
            ],
        );
        let report = run(&root).expect("runs");
        fs::remove_dir_all(&root).expect("cleans up");
        let hits: Vec<_> = report
            .hits
            .iter()
            .map(|(file, hit)| (file.as_str(), hit.line))
            .collect();
        assert_eq!(hits, [("crates/x/src/local.rs", 1)]);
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
