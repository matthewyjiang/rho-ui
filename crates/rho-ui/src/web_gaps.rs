//! What the page of `rho-ui serve` lacks beside the desktop app: one list,
//! which the guide's "What a browser can't do" repeats.
//!
//! Where nothing in the page does a control's job, the control stays and
//! says why ([`Gap`]). Else the page leaves it out (`LEFT_OUT`). CI fails
//! when the page lacks any other control the desktop app has, in the views
//! of `tests/browser/views.json`.

use gpui_kit::component::{notification::NotificationType, WindowExt as _};
use gpui_kit::{App, Window};

use crate::{failure, keys::in_page};

/// Names each gap with its sentence, for its notice and the guide.
macro_rules! gaps {
    ($($gap:ident => $why:literal,)+) => {
        /// A control that works only in the desktop app.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Gap {
            $($gap,)+
        }

        impl Gap {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$gap,)+];

            /// Why, in one sentence.
            pub(crate) const fn why(self) -> &'static str {
                match self {
                    $(Self::$gap => $why,)+
                }
            }
        }
    };
}

gaps! {
    Video => "Videos in replies play only in the desktop app.",
    Pdf => "PDF previews work only in the desktop app.",
    Bridge => "Machines reached over a WebSocket bridge work only in the desktop app, which keeps their tokens in your keychain.",
}

impl Gap {
    /// Whether this is the page, where a click on the control says why
    /// instead of doing what it does.
    pub(crate) fn stops(self, window: &mut Window, cx: &mut App) -> bool {
        struct Told;
        if !in_page(cx) {
            return false;
        }
        let notice = failure::closed_by_tap(NotificationType::Info, self.why(), None, |_, _| None)
            .id1::<Told>(self.why())
            .autohide(false);
        window.push_notification(notice, cx);
        true
    }
}

/// What the page leaves out: why, and the controls' ids or labels.
#[cfg(test)]
pub(crate) const LEFT_OUT: &[(&str, &[&str])] = &[
    (
        "Exporting a conversation works only in the desktop app.",
        &["Export conversation…"],
    ),
    (
        "A browser can't open files in your computer's apps or folders. Download the file instead.",
        &[
            "Open in default app",
            "Show in folder",
            "Open a copy in default app",
        ],
    ),
    (
        "Custom themes come from the themes folder on the server's machine. A browser can't open or change it.",
        &[
            "import-theme",
            "open-themes-folder",
            "customize-theme",
            "Open in your editor",
        ],
    ),
    (
        "Scrolling follows your browser and system, so Settings has no Smooth scrolling.",
        &["scroll-system", "scroll-on", "scroll-off"],
    ),
];

/// What the page can't do that no control stands for.
#[cfg(test)]
const NO_CONTROL: &[&str] = &[
    "Browsers on iPhone and Chrome on Android don't let a page send notifications.",
    "The browser keeps some shortcuts for itself.",
    "On an address that is neither https nor localhost, Paste in a menu doesn't work, but the keyboard's does.",
    "Signing in to an MCP server on a remote machine takes a browser on that machine.",
    "Screen readers can't read the page.",
    "Chinese, Japanese, Korean, Arabic, Hebrew, Hindi and Thai text shows as boxes.",
    "An input method's list of words opens in the window's top left corner, not at the cursor.",
    "On a touch screen, you can't drag the edge of the sidebar or the right panel, or zoom a picture with two fingers.",
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The guide's list and this one are the same, whichever a change
    /// forgets. The guide may link words of a sentence.
    #[test]
    fn the_guide_lists_every_gap() {
        let link = regex::Regex::new(r"\[([^\]]+)\]\([^)]+\)").expect("a link's pattern");
        let page = include_str!("../../../docs/guide/browser-limits.md");
        let page = link.replace_all(page, "$1");
        let guide: BTreeSet<&str> = page
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
            .collect();
        let code: BTreeSet<&str> = Gap::ALL
            .iter()
            .map(|gap| gap.why())
            .chain(LEFT_OUT.iter().map(|(why, _)| *why))
            .chain(NO_CONTROL.iter().copied())
            .collect();
        assert_eq!(
            guide, code,
            "docs/guide/browser-limits.md, then web_gaps.rs"
        );
    }
}
