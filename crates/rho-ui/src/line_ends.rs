//! How a text file ends its lines, for the editors of one: a text box types
//! `\n` ([`crate::settings_view`]'s file dialog, and the Files surface).

/// How a file ends its lines. The text box types `\n`, so it shows a file
/// whose lines all end in `\r\n` with `\n`, and a save puts the file's own
/// back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineEnds {
    Lf,
    CrLf,
    /// Some of each, or a lone `\r`: shown and saved as they are.
    Mixed,
}

impl LineEnds {
    pub(crate) fn of(text: &str) -> Self {
        let returns = text.matches('\r').count();
        let pairs = text.matches("\r\n").count();
        if returns == 0 {
            Self::Lf
        } else if returns == pairs && pairs == text.matches('\n').count() {
            Self::CrLf
        } else {
            Self::Mixed
        }
    }

    /// `text`, a file's, as the box shows it.
    pub(crate) fn shown(self, text: &str) -> String {
        match self {
            Self::CrLf => text.replace("\r\n", "\n"),
            Self::Lf | Self::Mixed => text.to_owned(),
        }
    }

    /// `shown`, the box's text, as the file holds it.
    pub(crate) fn saved(self, shown: &str) -> String {
        match self {
            Self::Lf => shown.replace("\r\n", "\n"),
            Self::CrLf => shown.replace("\r\n", "\n").replace('\n', "\r\n"),
            Self::Mixed => shown.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LineEnds;

    /// A file saved without an edit keeps its bytes, whatever ends its
    /// lines, and a line added in the box ends as the file's others do.
    #[test]
    fn a_save_keeps_the_files_line_ends() {
        let cases = [
            ("one\n\ttwo", "one\n\ttwo\nmore"),
            ("one\r\n\ttwo\r\n", "one\r\n\ttwo\r\n\r\nmore"),
            ("one\r\ntwo\nthree\r", "one\r\ntwo\nthree\r\nmore"),
            ("\u{feff}one", "\u{feff}one\nmore"),
            ("", "\nmore"),
        ];
        for (file, added) in cases {
            let ends = LineEnds::of(file);
            let shown = ends.shown(file);
            assert_eq!(ends.saved(&shown), file, "unedited");
            assert_eq!(ends.saved(&format!("{shown}\nmore")), added, "{file:?}");
        }
        assert_eq!(LineEnds::Lf.saved("pasted\r\ntext"), "pasted\ntext");
    }
}
