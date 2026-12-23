//! How the app puts names and phrases into its sentences.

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

#[cfg(test)]
mod tests {
    use super::*;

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
