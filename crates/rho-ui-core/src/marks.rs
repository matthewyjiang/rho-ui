//! Which brand mark names what serves a model: its provider's, a runtime's
//! for that runtime's models, keyed on the provider id each
//! [`ModelRef`](crate::ModelRef) carries and never on a display name.
//! GUI-free, so rho-ui and rho-mobile draw the same marks; each app bundles
//! the assets, all but Kiro's from lobe-icons (MIT), filed by [`Mark::name`].

use crate::{ProviderEntry, Runtime};

/// A brand mark a client draws, by name: the client bundles its asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// For `anthropic`.
    Anthropic,
    /// For `openai-codex`, the sign-in with an account.
    Codex,
    /// For `google`.
    Gemini,
    /// For `github-copilot`.
    GithubCopilot,
    /// For `kimi-code`.
    Kimi,
    /// For `meta`.
    Meta,
    /// For `minimax`.
    Minimax,
    /// For `mistral`.
    Mistral,
    /// For `moonshot`.
    Moonshot,
    /// For `ollama` and `ollama-cloud`.
    Ollama,
    /// For `openai`, the sign-in with an API key.
    OpenAi,
    /// For `opencode` (Zen) and `opencode-go`.
    OpenCode,
    /// For `openrouter`.
    OpenRouter,
    /// For `poolside`.
    Poolside,
    /// For `qwen-token-plan`.
    Qwen,
    /// For `typesafe`.
    TypeSafe,
    /// For `xai`.
    Xai,
    /// For the Claude Code runtime.
    Claude,
    /// For the Antigravity runtime.
    Antigravity,
    /// For the Devin runtime.
    Devin,
    /// For the Kiro runtime: a neutral mark of rho-ui's own, not from
    /// lobe-icons, as Kiro's brand rules keep its logo for itself.
    Kiro,
}

impl Mark {
    /// The asset's file stem in lobe-icons, such as `codex`: each app files
    /// the mark as `<name>.svg`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::GithubCopilot => "githubcopilot",
            Self::Kimi => "kimi",
            Self::Meta => "meta",
            Self::Minimax => "minimax",
            Self::Mistral => "mistral",
            Self::Moonshot => "moonshot",
            Self::Ollama => "ollama",
            Self::OpenAi => "openai",
            Self::OpenCode => "opencode",
            Self::OpenRouter => "openrouter",
            Self::Poolside => "poolside",
            Self::Qwen => "qwen",
            Self::TypeSafe => "typesafeai",
            Self::Xai => "xai",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
            Self::Devin => "devin",
            Self::Kiro => "kiro",
        }
    }

    /// The mark of rho provider `id` itself, by the names of rho's provider
    /// table and its runtimes: `openai-codex` and `openai` take different
    /// marks.
    fn of_provider(id: &str) -> Option<Self> {
        Some(match id {
            "anthropic" => Self::Anthropic,
            "openai" => Self::OpenAi,
            "openai-codex" => Self::Codex,
            "google" => Self::Gemini,
            "github-copilot" => Self::GithubCopilot,
            "kimi-code" => Self::Kimi,
            "meta" => Self::Meta,
            "minimax" => Self::Minimax,
            "mistral" => Self::Mistral,
            "moonshot" => Self::Moonshot,
            "ollama" | "ollama-cloud" => Self::Ollama,
            "opencode" | "opencode-go" => Self::OpenCode,
            "openrouter" => Self::OpenRouter,
            "poolside" => Self::Poolside,
            "qwen-token-plan" => Self::Qwen,
            "typesafe" => Self::TypeSafe,
            "xai" => Self::Xai,
            // A runtime's models name it as their provider: rho keeps
            // these names from custom providers. The marks are
            // `Runtime::mark`'s.
            "claude-code" => Self::Claude,
            "antigravity" => Self::Antigravity,
            "devin" => Self::Devin,
            "kiro" => Self::Kiro,
            _ => return None,
        })
    }
}

impl Runtime {
    /// The runtime's brand mark; none for rho's own loop, which has none.
    pub fn mark(self) -> Option<Mark> {
        match self {
            Self::Rho => None,
            Self::ClaudeCode => Some(Mark::Claude),
            Self::Antigravity => Some(Mark::Antigravity),
            Self::Devin => Some(Mark::Devin),
            Self::Kiro => Some(Mark::Kiro),
        }
    }
}

/// The mark of rho provider `provider`, as a model's
/// [`ModelRef`](crate::ModelRef) names it: its own, else that of the
/// `rho/provider/list` entry in `entries` that signs in to it, for a
/// provider a newer rho adds to an entry this table knows. `None` for a
/// custom or unknown provider, which a client draws as its neutral glyph.
pub fn provider_mark(provider: &str, entries: &[ProviderEntry]) -> Option<Mark> {
    Mark::of_provider(provider).or_else(|| {
        entries
            .iter()
            .find(|entry| {
                entry
                    .methods
                    .iter()
                    .any(|method| method.provider == provider)
            })
            .and_then(|entry| Mark::of_provider(&entry.id))
    })
}

#[cfg(test)]
mod tests {
    use crate::{AuthKind, SignInMethod};

    use super::*;

    /// A model takes its provider's mark, else its sign-in entry's, and
    /// none where neither names one.
    #[test]
    fn a_model_takes_the_first_mark_that_names_its_provider() {
        let entries = [
            ProviderEntry::new(
                "openai",
                "OpenAI",
                vec![
                    SignInMethod::new("codex", "openai-codex", "ChatGPT account", AuthKind::Login),
                    SignInMethod::new("openai", "openai", "API key", AuthKind::ApiKey),
                ],
            ),
            ProviderEntry::new(
                "mistral",
                "Mistral AI",
                vec![SignInMethod::new(
                    "mistral",
                    "mistral-eu",
                    "API key",
                    AuthKind::ApiKey,
                )],
            ),
            ProviderEntry::new(
                "cliproxyapi",
                "cliproxyapi",
                vec![SignInMethod::new(
                    "cliproxyapi",
                    "cliproxyapi",
                    "API key",
                    AuthKind::ApiKey,
                )],
            ),
        ];
        let cases = [
            ("openai-codex", Some(Mark::Codex)),
            ("openai", Some(Mark::OpenAi)),
            // One a newer rho added under a known entry: the entry's.
            ("mistral-eu", Some(Mark::Mistral)),
            // A runtime's models name the runtime as their provider.
            ("claude-code", Some(Mark::Claude)),
            ("cliproxyapi", None),
        ];
        for (provider, mark) in cases {
            assert_eq!(provider_mark(provider, &entries), mark, "{provider}");
        }
    }
}
