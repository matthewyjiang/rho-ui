//! A text file's versions as a sync's rows show them: short, and told
//! apart by the first line in which they differ.

/// The most characters of a line a row shows, about a line of the page.
const SHOWN: usize = 60;

/// How far into a line its first difference may be for the line to show
/// from its start.
const LEAD: usize = 30;

/// What to show of each version of a text, so the versions read apart; the
/// greater, the further on they first differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Excerpt {
    /// The first line that isn't blank: there is nothing to tell apart.
    Start,
    /// The line, and the character of it, where two versions first differ,
    /// both from 0.
    Line { line: usize, column: usize },
    /// The size: only the line ends differ.
    Size,
}

impl Excerpt {
    /// What tells apart the first of `pairs` that has two versions which
    /// differ.
    pub(super) fn of<'a>(pairs: impl IntoIterator<Item = [Option<&'a str>; 2]>) -> Self {
        Self::each(pairs).next().unwrap_or(Self::Start)
    }

    /// What tells apart the one of `pairs` whose versions first differ
    /// furthest on. Of three versions, two pairs part at the same place, so
    /// a version shown by the further of its two pairs reads apart from
    /// both others, shown by theirs.
    pub(super) fn furthest<'a>(pairs: impl IntoIterator<Item = [Option<&'a str>; 2]>) -> Self {
        Self::each(pairs).max().unwrap_or(Self::Start)
    }

    /// What tells apart each of `pairs` that has two versions which differ.
    fn each<'a, P>(pairs: P) -> impl Iterator<Item = Self> + use<'a, P>
    where
        P: IntoIterator<Item = [Option<&'a str>; 2]>,
    {
        pairs.into_iter().filter_map(|pair| match pair {
            [Some(a), Some(b)] if a != b => Some(Self::between(a, b)),
            _ => None,
        })
    }

    /// What tells `a` from `b`, which differ.
    fn between(a: &str, b: &str) -> Self {
        let same = a.lines().zip(b.lines()).take_while(|(a, b)| a == b).count();
        match (a.lines().nth(same), b.lines().nth(same)) {
            (None, None) => Self::Size,
            (a, b) => {
                let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
                let column = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
                Self::Line { line: same, column }
            }
        }
    }

    /// `text`, a version, for people: how long it is, and what tells it
    /// from the others.
    pub(super) fn show(self, text: &str) -> String {
        if text.is_empty() {
            return "Empty".to_owned();
        }
        let length = match text.lines().count() {
            1 => "1 line".to_owned(),
            lines => format!("{lines} lines"),
        };
        match self {
            Self::Start => match text.lines().find(|line| !line.trim().is_empty()) {
                Some(line) => format!("{length}: {}", quoted(line, 0)),
                None => length,
            },
            Self::Line { line, column } => match text.lines().nth(line) {
                Some(shown) if text.lines().count() == 1 => {
                    format!("{length}: {}", quoted(shown, column))
                }
                Some(shown) => format!("{length}, line {}: {}", line + 1, quoted(shown, column)),
                // It ends before that line.
                None => length,
            },
            Self::Size if text.len() == 1 => format!("{length}, 1 byte"),
            Self::Size => format!("{length}, {} bytes", text.len()),
        }
    }
}

/// `line` in quotes, cut to [`SHOWN`] characters around character `column`.
fn quoted(line: &str, column: usize) -> String {
    let skipped = if column > LEAD { column - LEAD / 2 } else { 0 };
    let mut rest = line.chars().skip(skipped);
    let shown: String = rest.by_ref().take(SHOWN).collect();
    let before = if skipped > 0 { "…" } else { "" };
    let after = if rest.next().is_some() { "…" } else { "" };
    format!("“{before}{shown}{after}”")
}

#[cfg(test)]
mod tests {
    use super::Excerpt;

    /// Two versions of a text read apart, wherever they differ.
    #[test]
    fn two_versions_read_apart() {
        let long = "word ".repeat(40);
        let cases = [
            ("one line", "Be brief.\n", "Be thorough.\n"),
            (
                "a later line",
                "# Rules\nBe brief.\n",
                "# Rules\nBe kind.\n",
            ),
            ("a line more", "# Rules\n", "# Rules\nBe kind.\n"),
            ("nothing", "", "# Rules\n"),
            ("far along a line", &format!("{long}a"), &format!("{long}b")),
            ("only the last line's end", "# Rules", "# Rules\n"),
            ("only the line ends", "a\r\nb\r\n", "a\nb\n"),
        ];
        for (case, a, b) in cases {
            let excerpt = Excerpt::of([[Some(a), Some(b)]]);
            assert_ne!(excerpt.show(a), excerpt.show(b), "{case}");
        }
    }
}
