//! How the model list names rho's providers over their models: as the
//! machine's setup lists them (`rho/provider/list`), with their marks.

use gpui_kit::SharedString;
use rho_ui_core::ProviderEntry;

use crate::logos;

/// The providers the session's machine lists, to name the model list's
/// provider groups by. Empty until they're read, or from a rho too old to
/// list them: the groups then go by their IDs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ProviderNames(pub(super) Vec<ProviderEntry>);

/// A provider group's label.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ProviderLabel {
    /// rho's ID of the provider, as its models name it.
    pub(super) id: SharedString,
    /// What a person reads, such as `OpenAI`.
    pub(super) name: SharedString,
    /// Its mark's asset path, when one is bundled.
    pub(super) mark: Option<&'static str>,
}

impl ProviderNames {
    /// Provider `id`'s label: the name of the setup entry that signs in to
    /// it, and where that entry signs in to several providers, as `openai`
    /// and `openai-codex` share `openai`'s, the way to it, so the groups
    /// differ.
    ///
    /// Its mark is its own, else its entry's.
    pub(super) fn label(&self, id: &str) -> ProviderLabel {
        let found = self.0.iter().find_map(|entry| {
            let method = entry.methods.iter().find(|method| method.provider == id)?;
            Some((entry, method))
        });
        let name = match found {
            Some((entry, method)) if signs_in_to_several(entry) => {
                format!("{} · {}", entry.name, method.label)
            }
            Some((entry, _)) => entry.name.clone(),
            None => id.to_owned(),
        };
        ProviderLabel {
            id: SharedString::from(id.to_owned()),
            name: name.into(),
            mark: logos::provider(id)
                .or_else(|| found.and_then(|(entry, _)| logos::provider(&entry.id))),
        }
    }
}

/// Whether `entry`'s methods sign in to more than one provider.
fn signs_in_to_several(entry: &ProviderEntry) -> bool {
    entry
        .methods
        .split_first()
        .is_some_and(|(first, rest)| rest.iter().any(|method| method.provider != first.provider))
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{AuthKind, SignInMethod};

    use super::*;

    /// A group reads as its setup entry, told apart by the way in only
    /// where the entry leads to several providers, and by its ID where no
    /// entry leads to it.
    #[test]
    fn a_provider_reads_as_its_setup_entry() {
        let key = |auth: &str, provider: &str, label: &str| {
            SignInMethod::new(auth, provider, label, AuthKind::ApiKey)
        };
        let names = ProviderNames(vec![
            ProviderEntry::new(
                "openai",
                "OpenAI",
                vec![
                    key("codex", "openai-codex", "ChatGPT account"),
                    key("openai", "openai", "API key"),
                ],
            ),
            ProviderEntry::new(
                "ollama",
                "Ollama",
                vec![
                    key("none", "ollama", "No sign-in"),
                    key("ollama", "ollama", "API key"),
                ],
            ),
        ]);
        let cases = [
            (
                "openai-codex",
                "OpenAI · ChatGPT account",
                Some("logos/openai.svg"),
            ),
            ("ollama", "Ollama", Some("logos/ollama.svg")),
            ("cliproxyapi", "cliproxyapi", None),
        ];
        for (id, name, mark) in cases {
            let label = names.label(id);
            assert_eq!((label.name.as_ref(), label.mark), (name, mark), "{id}");
        }
    }
}
