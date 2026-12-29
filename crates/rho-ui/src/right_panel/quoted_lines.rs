//! How lines of a change or a file read in a message: where they are, as
//! `path:12-20`, which links and agents go by, and then the code.

use crate::{composer::Quoted, words::size};

/// The most code a quote holds, if the agent can read it for itself: past
/// that, the message has its path and lines alone. The largest change to one
/// file in 300 of Rho UI's merges is 190 KB, and 99 of 100 are under 36 KB.
const MOST_CODE: usize = 64_000;

/// What the lines are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Of<'a> {
    /// The file on disk.
    File,
    /// The user's text of it, which the file may differ from.
    Unsaved,
    /// A pull request, by its name.
    PullRequest(&'a str),
}

/// A line of a file, or one that a change removed from it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line<'a> {
    /// Its number, of a removed one before the change.
    pub(super) number: usize,
    pub(super) is_removed: bool,
    pub(super) text: &'a str,
}

/// Where lines are, for a message about them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place<'a> {
    pub(super) path: &'a str,
    pub(super) of: Of<'a>,
    /// The code's language, as a Markdown fence names it.
    pub(super) language: &'a str,
}

impl Place<'_> {
    /// Quotes `lines`, in their order; `None` if they are blank. Those apart
    /// from each other in the file each say where they are.
    pub(super) fn quote(self, lines: &[Line<'_>]) -> Option<Quoted> {
        if lines.iter().all(|line| line.text.trim().is_empty()) {
            return None;
        }
        let runs = runs(lines);
        let mut name = self.file_name().to_owned();
        for (ix, run) in runs.iter().enumerate() {
            let before = match (is_all_removed(run), ix) {
                (true, _) => ", removed ",
                (false, 0) => ":",
                (false, _) => ", ",
            };
            name.push_str(before);
            name.push_str(&span(run));
        }
        let code: usize = lines.iter().map(|line| line.text.len() + 1).sum();
        let has_removed = lines.iter().any(|line| line.is_removed);
        if !has_removed && self.is_too_long(code) {
            let labels: Vec<_> = runs.iter().map(|run| self.label(run)).collect();
            return Some(left_out(name, labels.join("\n"), code));
        }
        let blocks: Vec<_> = runs
            .iter()
            .map(|run| {
                let is_change = run.iter().any(|line| line.is_removed);
                let language = if is_change { "diff" } else { self.language };
                let code: Vec<_> = run
                    .iter()
                    .map(|line| match (is_change, line.is_removed) {
                        (false, _) => line.text.to_owned(),
                        (true, true) => format!("-{}", line.text),
                        // Not every one of them is new.
                        (true, false) => format!(" {}", line.text),
                    })
                    .collect();
                format!(
                    "{}\n{}",
                    self.label(run),
                    fenced(language, &code.join("\n"))
                )
            })
            .collect();
        Some(Quoted::lines(name, blocks.join("\n\n")))
    }

    /// Quotes `text`, lines `first` to `last` of the file before the change,
    /// some of which are still there under other numbers.
    pub(super) fn quote_before(self, first: usize, last: usize, text: &str) -> Quoted {
        let lines = numbers(first, last);
        let name = format!("{}, before {lines}", self.file_name());
        let place = self.place(&format!("{}, lines {lines} before the change", self.path));
        let text = text.trim_end_matches('\n');
        Quoted::lines(name, format!("{place}\n{}", fenced(self.language, text)))
    }

    /// Quotes `text`, somewhere in the file; `None` if it is blank.
    pub(super) fn quote_text(self, text: &str) -> Option<Quoted> {
        let name = self.file_name().to_owned();
        let place = self.place(self.path);
        let text = text.trim_matches('\n');
        if self.is_too_long(text.len()) {
            return Some(left_out(name, place, text.len()));
        }
        let quoted = format!("{place}\n{}", fenced(self.language, text));
        (!text.trim().is_empty()).then(|| Quoted::lines(name, quoted))
    }

    /// Whether `code` bytes of it are too many, and the agent has another way
    /// to read them.
    fn is_too_long(&self, code: usize) -> bool {
        self.of != Of::Unsaved && code > MOST_CODE
    }

    fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }

    /// Where `run` is.
    fn label(&self, run: &[Line<'_>]) -> String {
        let (path, lines) = (self.path, span(run));
        if is_all_removed(run) {
            let word = if run.len() == 1 { "line" } else { "lines" };
            return self.place(&format!("{path}, removed {word} {lines}"));
        }
        let place = self.place(&format!("{path}:{lines}"));
        if run.iter().any(|line| line.is_removed) {
            format!("{place}, with the removed lines marked -")
        } else {
            place
        }
    }

    fn place(&self, lines: &str) -> String {
        match self.of {
            Of::File => lines.to_owned(),
            Of::Unsaved => format!("{lines} (unsaved)"),
            Of::PullRequest(name) => format!("{lines} in {name}"),
        }
    }
}

/// Quotes only the `place` of `code` bytes in the file `name`.
fn left_out(name: String, place: String, code: usize) -> Quoted {
    let [has, most] = [code, MOST_CODE].map(|it| size(u64::try_from(it).unwrap_or(u64::MAX)));
    let why = format!(
        "What you selected in {name} is {has}, over the {most} a quote holds. \
         The message says where it is, for the agent to read it."
    );
    Quoted::lines(name, place).leaving_out(why)
}

/// `lines` as the stretches of the file they are.
fn runs<'a, 'b>(lines: &'b [Line<'a>]) -> Vec<&'b [Line<'a>]> {
    // The last line of each kind, and how many of the other came since a
    // removed one, some of which may have been there before.
    let (mut last, mut last_removed, mut since) = (None, None, 0);
    lines
        .chunk_by(|line, next| {
            if line.is_removed {
                (last_removed, since) = (Some(line.number), 0);
            } else {
                last = Some(line.number);
                since += 1;
            }
            let (before, most) = if next.is_removed {
                (last_removed, since + 1)
            } else {
                (last, 1)
            };
            let goes_on = before.is_none_or(|before| next.number <= before + most);
            if !goes_on {
                (last, last_removed, since) = (None, None, 0);
            }
            goes_on
        })
        .collect()
}

fn is_all_removed(run: &[Line<'_>]) -> bool {
    run.iter().all(|line| line.is_removed)
}

/// The numbers of `run`: of the lines in the file, if any.
fn span(run: &[Line<'_>]) -> String {
    let is_removed = is_all_removed(run);
    let mut lines = run.iter().filter(|line| line.is_removed == is_removed);
    let first = lines.next().map_or(0, |line| line.number);
    let last = lines.next_back().map_or(first, |line| line.number);
    numbers(first, last)
}

fn numbers(first: usize, last: usize) -> String {
    if first == last {
        first.to_string()
    } else {
        format!("{first}-{last}")
    }
}

/// `code` as a Markdown block, whose fence none of its own ends.
fn fenced(language: &str, code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{code}\n{fence}")
}

/// The first and the last of `lines`, from 0, that `text` is part of, where it
/// was selected: nearest to line `near`, or where it only is once.
pub(super) fn find(lines: &[&str], text: &str, near: Option<usize>) -> Option<(usize, usize)> {
    let whole = lines.join("\n");
    let mut found = whole.match_indices(text).map(|(at, _)| {
        let first = whole[..at].matches('\n').count();
        (first, first + text.matches('\n').count())
    });
    match near {
        Some(near) => found
            .min_by_key(|(first, last)| first.saturating_sub(near) + near.saturating_sub(*last)),
        None => found.next().filter(|_| found.next().is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::{find, Line, Of, Place, MOST_CODE};

    fn there(number: usize, text: &str) -> Line<'_> {
        Line {
            number,
            is_removed: false,
            text,
        }
    }

    fn removed(number: usize, text: &str) -> Line<'_> {
        Line {
            is_removed: true,
            ..there(number, text)
        }
    }

    const RUST: Place<'_> = Place {
        path: "src/a.rs",
        of: Of::File,
        language: "rs",
    };

    /// An agent finds the lines by what the message says, and takes no removed
    /// or unsaved one for one in the file.
    #[test]
    fn a_quote_says_where_its_lines_are() {
        let unsaved = Place {
            of: Of::Unsaved,
            ..RUST
        };
        let in_pr = Place {
            of: Of::PullRequest("acme/widgets#12"),
            ..RUST
        };
        let cases: [(Place<'_>, &[Line<'_>], &str, &str); 9] = [
            (
                RUST,
                &[there(7, "a")],
                "a.rs:7",
                "src/a.rs:7\n```rs\na\n```",
            ),
            (
                unsaved,
                &[there(7, "a"), there(8, "")],
                "a.rs:7-8",
                "src/a.rs:7-8 (unsaved)\n```rs\na\n\n```",
            ),
            (
                in_pr,
                &[removed(3, "a"), removed(4, "b")],
                "a.rs, removed 3-4",
                "src/a.rs, removed lines 3-4 in acme/widgets#12\n```diff\n-a\n-b\n```",
            ),
            (
                RUST,
                &[there(7, "a"), removed(3, "b"), there(8, "c")],
                "a.rs:7-8",
                "src/a.rs:7-8, with the removed lines marked -\n```diff\n a\n-b\n c\n```",
            ),
            // The change after a gap goes with the lines around it.
            (
                RUST,
                &[
                    removed(5, "a"),
                    there(5, "b"),
                    there(97, "c"),
                    removed(98, "d"),
                ],
                "a.rs:5, 97",
                "src/a.rs:5, with the removed lines marked -\n```diff\n-a\n b\n```\n\n\
                 src/a.rs:97, with the removed lines marked -\n```diff\n c\n-d\n```",
            ),
            // Apart in the file, as from one part of a change to the next.
            (
                RUST,
                &[there(7, "a"), there(20, "b"), there(21, "c")],
                "a.rs:7, 20-21",
                "src/a.rs:7\n```rs\na\n```\n\nsrc/a.rs:20-21\n```rs\nb\nc\n```",
            ),
            (
                RUST,
                &[
                    removed(3, "a"),
                    there(7, "b"),
                    removed(5, "c"),
                    removed(9, "d"),
                ],
                "a.rs:7, removed 9",
                "src/a.rs:7, with the removed lines marked -\n```diff\n-a\n b\n-c\n```\n\n\
                 src/a.rs, removed line 9\n```diff\n-d\n```",
            ),
            (
                RUST,
                &[there(1, "/// ```"), there(2, "/// ````")],
                "a.rs:1-2",
                "src/a.rs:1-2\n`````rs\n/// ```\n/// ````\n`````",
            ),
            (
                Place {
                    path: "Makefile",
                    language: "Makefile",
                    ..RUST
                },
                &[there(1, "all:")],
                "Makefile:1",
                "Makefile:1\n```Makefile\nall:\n```",
            ),
        ];
        for (place, lines, name, text) in cases {
            let quoted = place.quote(lines).expect("it isn't blank");
            assert_eq!((quoted.name(), quoted.text()), (name, text));
        }
        assert_eq!(RUST.quote(&[there(1, "  "), there(2, "")]), None);
    }

    /// A quote too long for the message says so, unless the agent has no other
    /// way to read it.
    #[test]
    fn long_code_stays_in_its_file() {
        let long = "x".repeat(MOST_CODE + 1);
        let quoted = RUST.quote(&[there(1, &long)]).expect("it isn't blank");
        assert_eq!(quoted.text(), "src/a.rs:1");
        assert!(quoted.left_out().is_some_and(|why| why.contains("64 KB")));
        let quoted = RUST.quote_text(&long).expect("it isn't blank");
        assert_eq!(quoted.text(), "src/a.rs");
        let unsaved = Place {
            of: Of::Unsaved,
            ..RUST
        };
        for quoted in [
            RUST.quote(&[removed(1, &long)]),
            unsaved.quote(&[there(1, &long)]),
        ] {
            let quoted = quoted.expect("it isn't blank");
            assert!(quoted.text().contains(&long) && quoted.left_out().is_none());
        }
    }

    /// Text selected by its letters is found where it was selected, or not at
    /// all where that isn't known and it is there twice.
    #[test]
    fn selected_text_is_found_in_its_lines() {
        let lines = ["{", "  a", "}", "{", "  b", "}"];
        let cases = [
            ("}", Some(5), Some((5, 5))),
            ("}", Some(1), Some((2, 2))),
            ("}\n{\n  b", None, Some((2, 4))),
            ("}", None, None),
            ("c", Some(1), None),
        ];
        for (text, near, found) in cases {
            assert_eq!(find(&lines, text, near), found, "{text:?} near {near:?}");
        }
    }
}
