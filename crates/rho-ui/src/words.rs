//! How the app puts names and phrases into its sentences.

use std::fmt::Display;

use gpui_kit::SharedString;
use rho_ui_core::Attachment;

/// `names` as a sentence lists them: "a", "a and b", "a, b and c".
pub(crate) fn listed(names: &[SharedString]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(SharedString::as_ref).collect();
            format!("{} and {last}", rest.join(", "))
        }
    }
}

/// How many of `attachments` there are, such as "1 image, 2 files"; nothing
/// for none.
pub(crate) fn attached(attachments: &[Attachment]) -> Option<String> {
    let images = attachments
        .iter()
        .filter(|attachment| matches!(attachment, Attachment::Image(_)))
        .count();
    let count = |count: usize, one: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        count => Some(format!("{count} {one}s")),
    };
    let counts: Vec<_> = [
        count(images, "image"),
        count(attachments.len() - images, "file"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!counts.is_empty()).then(|| counts.join(", "))
}

/// `words` with its first letter in upper case, to lead a sentence.
pub(crate) fn leading(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// `words` with its first letter in lower case, to follow a comma.
pub(crate) fn following(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// `bytes` as people read a download's size: "840 B", "227 KB", "1.4 MB",
/// "9.8 GB".
pub(crate) fn size(bytes: u64) -> String {
    let tenths = |unit: u64| {
        let tenths = (bytes + unit / 20) / (unit / 10);
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} KB", (bytes + 500) / 1_000),
        1_000_000..1_000_000_000 => format!("{} MB", tenths(1_000_000)),
        _ => format!("{} GB", tenths(1_000_000_000)),
    }
}

/// `count` of what `one` names: "1 file", "3 files", "2 branches".
pub(crate) fn counted<N>(count: N, one: &str) -> String
where
    N: Copy + Display + PartialEq + From<u8>,
{
    let ending = if count == N::from(1) {
        ""
    } else if one.ends_with("ch") {
        "es"
    } else {
        "s"
    };
    format!("{count} {one}{ending}")
}

/// When what waits for `n` tasks restarts: "when 1 task ends" or
/// "when {n} tasks end".
pub(crate) fn when_tasks_end(n: u64) -> String {
    let end = if n == 1 { "ends" } else { "end" };
    format!("when {} {end}", counted(n, "task"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sizes read as a download's do, rounded to what fits on the line.
    #[test]
    fn a_size_reads_as_a_download() {
        assert_eq!(size(840), "840 B");
        assert_eq!(size(16_384), "16 KB");
        assert_eq!(size(227_499), "227 KB");
        assert_eq!(size(1_449_999), "1.4 MB");
        assert_eq!(size(1_450_000), "1.5 MB");
        assert_eq!(size(9_849_999_999), "9.8 GB");
    }

    /// A count reads right for one as for none and several.
    #[test]
    fn a_count_reads_right_for_one_and_for_several() {
        for (count, one, said) in [
            (0, "file", "0 files"),
            (1, "borrowed rate", "1 borrowed rate"),
            (2, "borrowed rate", "2 borrowed rates"),
            (1, "branch", "1 branch"),
            (2, "branch", "2 branches"),
        ] {
            assert_eq!(counted(count, one), said);
        }
    }

    /// Lists read as a sentence does, however long.
    #[test]
    fn names_list_as_a_sentence_does() {
        for (names, said) in [
            (&[][..], ""),
            (&["mac"][..], "mac"),
            (&["mac", "vps"][..], "mac and vps"),
            (&["mac", "vps", "nas"][..], "mac, vps and nas"),
        ] {
            let names: Vec<SharedString> = names.iter().map(|&name| name.into()).collect();
            assert_eq!(listed(&names), said);
        }
    }
}
