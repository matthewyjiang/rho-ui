//! The brand marks rho-ui bundles, from lobe-icons (MIT, in
//! `assets/logos`): providers' in the onboarding, and the runtimes' a
//! session runs on, beside their names. Each is an asset at `logos/<file>`,
//! drawn in the text colour.

use rho_ui_core::Runtime;

/// One bundled mark: the rho provider IDs it stands for, none for a
/// runtime's, and its file in `assets/logos`.
macro_rules! logos {
    ($([$($id:literal),*] => $file:literal,)+) => {
        const LOGOS: &[(&[&str], &str, &[u8])] = &[$((
            &[$($id),*],
            concat!("logos/", $file),
            include_bytes!(concat!("../../../assets/logos/", $file)),
        ),)+];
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
    [] => "claude.svg",
    [] => "antigravity.svg",
}

/// A bundled mark, by its asset path.
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    LOGOS
        .iter()
        .find(|(_, logo, _)| *logo == path)
        .map(|(_, _, bytes)| *bytes)
}

/// The mark of rho provider `id`, if one is bundled.
pub(crate) fn provider(id: &str) -> Option<&'static str> {
    LOGOS
        .iter()
        .find(|(ids, _, _)| ids.contains(&id))
        .map(|(_, logo, _)| *logo)
}

/// The mark of a runtime other than rho's own loop, which has none here:
/// Claude's for Claude Code, Antigravity's own for Antigravity.
pub(crate) fn runtime(runtime: Runtime) -> Option<&'static str> {
    match runtime {
        Runtime::Rho => None,
        Runtime::ClaudeCode => Some("logos/claude.svg"),
        Runtime::Antigravity => Some("logos/antigravity.svg"),
    }
}
