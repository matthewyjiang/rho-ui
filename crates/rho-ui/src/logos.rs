//! The brand marks rho-ui bundles, from lobe-icons (MIT, in
//! `assets/logos`): providers', in the onboarding and over their models,
//! and the runtimes' a session runs on besides rho's own loop. Each is an
//! asset at `logos/<file>`, drawn in the text colour.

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
