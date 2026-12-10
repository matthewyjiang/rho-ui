//! The rules, run over a [`Source`]'s masked text, and the markers that
//! exempt a line from them.

use std::{collections::BTreeSet, ops::Range};

use super::source::{is_ident, matching, split_top, Source};

/// One rule of the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rule {
    Sleep,
    ElapsedAssert,
    ShortDeadline,
    Marker,
}

impl Rule {
    pub(super) const ALL: [Self; 4] = [
        Self::Sleep,
        Self::ElapsedAssert,
        Self::ShortDeadline,
        Self::Marker,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Sleep => "timing/sleep",
            Self::ElapsedAssert => "timing/elapsed-assert",
            Self::ShortDeadline => "timing/short-deadline",
            Self::Marker => "timing/marker",
        }
    }

    pub(super) fn fix(self) -> &'static str {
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
pub(super) struct Hit {
    /// 1-based, as printed.
    pub(super) line: usize,
    pub(super) rule: Rule,
    pub(super) what: String,
}

/// The hits in the lines of `source` that `in_test` marks; `fns` are its
/// functions' bodies, as 1-based inclusive lines.
pub(super) fn scan(source: &Source, in_test: &[bool], fns: &[(usize, usize)]) -> Vec<Hit> {
    let code = source.masked.as_str();
    let fns: Vec<Range<usize>> = fns
        .iter()
        .map(|(from, to)| source.span(from - 1).start..source.span(to - 1).end)
        .collect();
    let rules: [(Rule, Vec<(usize, String)>); 3] = [
        (Rule::Sleep, sleeps(code)),
        (Rule::ElapsedAssert, elapsed_asserts(code, &fns)),
        (Rule::ShortDeadline, short_deadlines(code)),
    ];
    let found: BTreeSet<Hit> = rules
        .into_iter()
        .flat_map(|(rule, found)| {
            found.into_iter().map(move |(at, what)| Hit {
                line: source.line_of(at) + 1,
                rule,
                what,
            })
        })
        .collect();
    let mut hits: Vec<Hit> = found
        .into_iter()
        .filter(|hit| in_test[hit.line - 1] && !exempt(source, hit.line - 1))
        .collect();
    for (line, test) in in_test.iter().enumerate() {
        if *test && marker(source, line).is_some_and(|marker| !marker.has_reason) {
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

/// A `// timing-ok` marker on a line.
struct Marker {
    has_reason: bool,
    /// The line holds comments and nothing else.
    alone: bool,
}

fn marker(source: &Source, line: usize) -> Option<Marker> {
    let (comments, alone) = source.comments_on(line);
    let rest = comments
        .into_iter()
        .find_map(|comment| comment.split_once("timing-ok").map(|(_, rest)| rest))?;
    let reason = rest.strip_prefix(':').map_or("", str::trim);
    Some(Marker {
        has_reason: !reason.is_empty(),
        alone,
    })
}

/// Whether a marker with a reason is on 0-based `line`, or alone on the
/// line above.
fn exempt(source: &Source, line: usize) -> bool {
    let here = marker(source, line);
    let above = line
        .checked_sub(1)
        .and_then(|above| marker(source, above))
        .filter(|marker| marker.alone);
    [here, above]
        .into_iter()
        .flatten()
        .any(|marker| marker.has_reason)
}

/// Whether [`calls`] counts a match right after a `.`.
#[derive(Clone, Copy)]
enum Dot {
    /// A method of this name counts: `fut.timeout(..)`.
    Allowed,
    /// A method of this name is something else: a fake clock's `.sleep(..)`,
    /// a field `x.took`.
    Excluded,
}

/// The offsets of `needle` in `code` that start a word: not right after an
/// identifier character, nor after a `.` unless `dot` allows it, nor
/// right after `fn`.
fn calls<'a>(code: &'a str, needle: &'a str, dot: Dot) -> impl Iterator<Item = usize> + 'a {
    code.match_indices(needle)
        .map(|(at, _)| at)
        .filter(move |at| {
            let ok = match at.checked_sub(1).map(|i| code.as_bytes()[i]) {
                Some(b) if is_ident(b) => false,
                Some(b'.') => matches!(dot, Dot::Allowed),
                _ => true,
            };
            ok && !code[..*at].trim_end().ends_with("fn")
        })
}

/// Whether the identifier `name` appears in `code` as a whole word.
fn has_word(code: &str, name: &str) -> bool {
    calls(code, name, Dot::Excluded).any(|at| {
        !code
            .as_bytes()
            .get(at + name.len())
            .copied()
            .is_some_and(is_ident)
    })
}

fn sleeps(code: &str) -> Vec<(usize, String)> {
    [
        "sleep(",
        "sleep_until(",
        "Timer::after(",
        "Timer::at(",
        "async_io::Timer",
    ]
    .into_iter()
    .flat_map(|needle| {
        calls(code, needle, Dot::Excluded)
            // `async_io::Timer::after(` is one call, reported once.
            .filter(move |at| {
                let rest = &code[at + needle.len()..];
                !(rest.starts_with("::after(") || rest.starts_with("::at("))
            })
            .map(move |at| {
                let name = needle.trim_end_matches('(');
                (at, format!("`{name}` waits on wall-clock time"))
            })
    })
    .collect()
}

/// Assertions that read the clock, or a `let` of the same function that
/// holds an `.elapsed()`.
fn elapsed_asserts(code: &str, fns: &[Range<usize>]) -> Vec<(usize, String)> {
    let mut found = BTreeSet::new();
    for body in fns.iter().cloned() {
        let code_in = &code[body.clone()];
        let timed: Vec<&str> = calls(code_in, "let ", Dot::Excluded)
            .filter_map(|at| {
                let statement =
                    &code_in[at..code_in[at..].find(';').map_or(code_in.len(), |n| at + n)];
                let rest = statement["let ".len()..].trim_start();
                let rest = rest.strip_prefix("mut ").unwrap_or(rest);
                let len = rest.bytes().take_while(|b| is_ident(*b)).count();
                let next = rest[len..].trim_start();
                let binds = len > 0 && (next.starts_with('=') || next.starts_with(':'));
                (binds && statement.contains(".elapsed()")).then(|| &rest[..len])
            })
            .collect();
        for at in calls(code_in, "assert", Dot::Excluded).chain(calls(
            code_in,
            "debug_assert",
            Dot::Excluded,
        )) {
            let bang = at + code_in[at..].bytes().take_while(|b| is_ident(*b)).count();
            if !code_in[bang..].starts_with("!(") {
                continue;
            }
            let Some(close) = matching(code_in, bang + 1) else {
                continue;
            };
            let args = &code_in[bang + 1..close];
            let clock = ["Instant::now()", "SystemTime::now()"]
                .into_iter()
                .find(|clock| calls(args, clock, Dot::Excluded).next().is_some())
                .or_else(|| args.contains(".elapsed()").then_some(".elapsed()"))
                .map(|clock| format!("`{clock}`"))
                .or_else(|| {
                    timed
                        .iter()
                        .find(|name| has_word(args, name))
                        .map(|name| format!("`{name}`, an elapsed time,"))
                });
            if let Some(read) = clock {
                found.insert((
                    body.start + at,
                    format!("an assertion reads {read} wall-clock time"),
                ));
            }
        }
    }
    found.into_iter().collect()
}

fn short_deadlines(code: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for wait in ["WaitQuiet", "wait_for_quiet"] {
        for at in calls(code, wait, Dot::Allowed) {
            found.push((
                at,
                format!("`{wait}` is a negative wait: it passes by waiting out a clock"),
            ));
        }
    }
    for needle in ["timeout(", "recv_timeout(", "WaitTimeout("] {
        for at in calls(code, needle, Dot::Allowed) {
            let open = at + needle.len() - 1;
            let Some(close) = matching(code, open) else {
                continue;
            };
            let deadline = split_top(&code[open + 1..close])[0].trim();
            let literal = short_literal(deadline).or_else(|| {
                let name = deadline.rsplit("::").next()?;
                let defined = calls(code, "const ", Dot::Excluded).find_map(|at| {
                    let rest = code[at + "const ".len()..].strip_prefix(name)?;
                    rest.trim_start().starts_with(':').then_some(at)
                })?;
                let end = code[defined..]
                    .find(';')
                    .map_or(code.len(), |n| defined + n);
                short_literal(&code[defined..end]).map(|literal| format!("{name} = {literal}"))
            });
            if let Some(literal) = literal {
                let call = needle.trim_end_matches('(');
                found.push((
                    at,
                    format!("`{call}` given `{literal}`, a deadline under 1 s"),
                ));
            }
        }
    }
    found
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

    /// The rules hit in `source`, all of it test code, as (rule, line).
    /// Its functions are what syn finds; a snippet syn can't parse is one.
    fn rules(source: &str) -> Vec<(Rule, usize)> {
        let fns = super::super::scope::parse("snippet.rs", source)
            .map_or_else(|_| vec![(1, source.lines().count())], |parsed| parsed.fns);
        let source = Source::new(source.to_owned());
        let in_test = vec![true; source.lines()];
        scan(&source, &in_test, &fns)
            .into_iter()
            .map(|hit| (hit.rule, hit.line))
            .collect()
    }

    /// A sleep is flagged however it is imported, but not in a literal, a
    /// fake clock's method or a definition.
    #[test]
    fn a_sleep_is_flagged() {
        let source = r#"std::thread::sleep(D);
smol::Timer::after(D).await;
sleep(D).await;
let s = "sleep(D)"; clock.sleep(D); fn sleep(d: Duration) {}
"#;
        assert_eq!(
            rules(source),
            [(Rule::Sleep, 1), (Rule::Sleep, 2), (Rule::Sleep, 3)]
        );
    }

    /// A marker exempts its own line, or the next when alone on its line;
    /// a trailing marker doesn't reach the next line.
    #[test]
    fn a_marker_exempts_its_line() {
        let source = "\
// timing-ok: the poll interval of a tripwire helper
std::thread::sleep(D);
std::thread::sleep(D); // timing-ok: keeps the child alive for the kill
std::thread::sleep(D);
let s = \"// timing-ok: in a string\"; std::thread::sleep(D);
";
        assert_eq!(rules(source), [(Rule::Sleep, 4), (Rule::Sleep, 5)]);
    }

    /// A marker without a reason exempts nothing and is a hit itself.
    #[test]
    fn a_marker_needs_a_reason() {
        assert_eq!(
            rules("std::thread::sleep(D); // timing-ok:\n"),
            [(Rule::Sleep, 1), (Rule::Marker, 1)]
        );
    }

    #[test]
    fn an_assertion_on_elapsed_time_is_flagged() {
        let source = "\
fn a() {
    assert!(
        started.elapsed() < LIMIT
    );
    let took = started.elapsed();
    assert!(took < LIMIT);
    assert!(Instant::now() < deadline);
}
fn b() {
    if let Some(took) = x { assert!(took < LIMIT); }
    assert!(turn.turn_elapsed() >= Some(ran));
    assert!(TurnInstant::now() < deadline);
    assert!(took < LIMIT);
}
trait T {
    fn d(&self) { assert!(t.elapsed() < D); }
}
";
        assert_eq!(
            rules(source),
            [
                (Rule::ElapsedAssert, 2),
                (Rule::ElapsedAssert, 6),
                (Rule::ElapsedAssert, 7),
                (Rule::ElapsedAssert, 16)
            ]
        );
    }

    /// The deadline argument is read, a literal or a same-file const, not
    /// the future it bounds, nor a getter of the same name.
    #[test]
    fn a_short_deadline_is_flagged() {
        let source = "\
const QUIET: Duration = Duration::from_millis(100);
let got = rx.recv_timeout(Duration::from_millis(200u64));
let quiet = timeout(Duration::from_millis(200), rx.recv()).await;
let got = timeout(WAIT, async { poll(Duration::from_millis(10)).await }).await;
assert_eq!(input.timeout(), None);
let got = fut.timeout(Duration::from_millis(100)).await;
let got = tokio::time::timeout(QUIET, rx.recv()).await;
// timing-ok: the child must stay silent for its whole life
let quiet = timeout(Duration::from_millis(200), rx.recv()).await;
";
        assert_eq!(
            rules(source),
            [
                (Rule::ShortDeadline, 2),
                (Rule::ShortDeadline, 3),
                (Rule::ShortDeadline, 6),
                (Rule::ShortDeadline, 7)
            ]
        );
    }
}
