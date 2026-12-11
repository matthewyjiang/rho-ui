//! The brand marks rho-ui bundles, from lobe-icons (MIT, in
//! `assets/logos`): providers', in the onboarding and over their models,
//! and the runtimes' a session runs on besides rho's own loop. Each is an
//! asset at `logos/<file>`, drawn in the text colour.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{tooltip::Tooltip, ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit::{
    div, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::Runtime;

use crate::previews;

/// One bundled mark: the rho provider IDs it stands for, its file in
/// `assets/logos`, and for a runtime's, which no provider ID names, the
/// constant its asset path is under.
macro_rules! logos {
    ($([$($id:literal),*] => $file:literal $(as $name:ident)?,)+) => {
        const LOGOS: &[(&[&str], &str, &[u8])] = &[$((
            &[$($id),*],
            concat!("logos/", $file),
            include_bytes!(concat!("../../../assets/logos/", $file)),
        ),)+];
        $($(pub(crate) const $name: &str = concat!("logos/", $file);)?)+
    };
}

logos! {
    ["anthropic"] => "anthropic.svg",
    ["openai", "openai-codex"] => "openai.svg",
    ["google", "gemini"] => "gemini.svg",
    ["github-copilot"] => "githubcopilot.svg",
    ["kimi-code"] => "kimi.svg",
    ["meta"] => "meta.svg",
    ["minimax"] => "minimax.svg",
    ["mistral"] => "mistral.svg",
    ["moonshot"] => "moonshot.svg",
    ["ollama", "ollama-cloud"] => "ollama.svg",
    ["opencode-go"] => "opencode.svg",
    ["openrouter"] => "openrouter.svg",
    ["poolside"] => "poolside.svg",
    ["qwen-token-plan"] => "qwen.svg",
    ["xai"] => "xai.svg",
    [] => "claude.svg" as CLAUDE,
    [] => "antigravity.svg" as ANTIGRAVITY,
    [] => "devin.svg" as DEVIN,
}

/// A bundled mark, by its asset path.
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    LOGOS
        .iter()
        .find(|(_, logo, _)| *logo == path)
        .map(|(_, _, bytes)| *bytes)
}

/// The mark of `runtime`; none for rho's own loop, which has no brand
/// mark of its own.
pub(crate) fn runtime(runtime: Runtime) -> Option<&'static str> {
    match runtime {
        Runtime::Rho => None,
        Runtime::ClaudeCode => Some(CLAUDE),
        Runtime::Antigravity => Some(ANTIGRAVITY),
        Runtime::Devin => Some(DEVIN),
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
    let mark = self::runtime(runtime)?;
    let name = previews::label(runtime, cx);
    let theme = cx.theme();
    Some(
        div()
            .id(SharedString::from(format!("{element_id}-runtime")))
            .test_support()
            .aria_label(name.clone())
            .flex_shrink_0()
            .text_color(theme.muted_foreground)
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .child(Icon::empty().path(mark).with_size(size)),
    )
}

/// The mark of rho provider `id`, if one is bundled.
pub(crate) fn provider(id: &str) -> Option<&'static str> {
    LOGOS
        .iter()
        .find(|(ids, _, _)| ids.contains(&id))
        .map(|(_, logo, _)| *logo)
}
