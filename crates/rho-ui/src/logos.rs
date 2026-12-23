//! The brand marks rho-ui bundles, from lobe-icons (MIT, in
//! `assets/logos`): providers', in the onboarding, over their models and on
//! the model button, and the runtimes' a session runs on besides rho's own
//! loop. Kiro's is a neutral one of rho-ui's own. Which mark names what is rho-ui-core's ([`Mark`],
//! [`rho_ui_core::provider_mark`]); each is an asset at
//! `logos/<name>.svg`, drawn in the text colour.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{tooltip::Tooltip, ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::{
    div, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{Mark, Runtime};

use crate::previews;

/// Every bundled mark, with its asset path and bytes, listed by
/// [`Mark::name`]: `path` matches on [`Mark`], so a mark without its asset
/// doesn't build.
macro_rules! logos {
    ($($mark:ident => $name:literal,)+) => {
        const LOGOS: &[(&str, &[u8])] = &[$((
            concat!("logos/", $name, ".svg"),
            include_bytes!(concat!("../../../assets/logos/", $name, ".svg")),
        ),)+];

        /// Every mark the table lists.
        #[cfg(test)]
        const MARKS: &[Mark] = &[$(Mark::$mark,)+];

        /// The asset path of `mark`.
        pub(crate) fn path(mark: Mark) -> &'static str {
            match mark {
                $(Mark::$mark => concat!("logos/", $name, ".svg"),)+
            }
        }
    };
}

logos! {
    Anthropic => "anthropic",
    Codex => "codex",
    Gemini => "gemini",
    GithubCopilot => "githubcopilot",
    Kimi => "kimi",
    Meta => "meta",
    Minimax => "minimax",
    Mistral => "mistral",
    Moonshot => "moonshot",
    Ollama => "ollama",
    OpenAi => "openai",
    OpenCode => "opencode",
    OpenRouter => "openrouter",
    Poolside => "poolside",
    Qwen => "qwen",
    TypeSafe => "typesafeai",
    Xai => "xai",
    Claude => "claude",
    Antigravity => "antigravity",
    Devin => "devin",
    Kiro => "kiro",
}

/// A bundled mark, by its asset path.
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    LOGOS
        .iter()
        .find(|(logo, _)| *logo == path)
        .map(|(_, bytes)| *bytes)
}

/// A provider's mark ([`rho_ui_core::provider_mark`]): its logo, or a
/// server for a provider with none, as a custom one is.
pub(crate) fn provider_icon(mark: Option<Mark>) -> Icon {
    match mark {
        Some(mark) => Icon::empty().path(path(mark)),
        None => Icon::new(Lucide::Server),
    }
}

/// The mark of what runs `element_id`'s session, `size`, muted, as
/// `{element_id}-runtime`: an unfamiliar symbol, so the runtime's name is
/// its accessible name and shows in a tooltip. None for rho's own loop, or
/// when the runtime is unknown.
pub(crate) fn runtime_mark(
    element_id: &str,
    runtime: Option<Runtime>,
    size: Size,
    cx: &App,
) -> Option<impl IntoElement> {
    let runtime = runtime.and_then(Runtime::external)?;
    let mark = runtime.mark()?;
    let name = previews::label(runtime, cx);
    let theme = cx.theme();
    Some(
        div()
            .id(SharedString::from(format!("{element_id}-runtime")))
            .test_support()
            .aria_label(name.clone())
            .flex_shrink_0()
            .text_color(theme.muted_foreground)
            .tooltip(crate::tooltip::unless_menu(move || {
                Tooltip::new(name.clone())
            }))
            .child(Icon::empty().path(path(mark)).with_size(size)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mark is bundled under the name rho-ui-core gives it, which
    /// rho-mobile files its own copy by.
    #[test]
    fn each_mark_is_bundled_under_its_name() {
        for &mark in MARKS {
            let path = path(mark);
            assert_eq!(path, format!("logos/{}.svg", mark.name()), "{mark:?}");
            assert!(asset(path).is_some(), "{mark:?}");
        }
    }
}
