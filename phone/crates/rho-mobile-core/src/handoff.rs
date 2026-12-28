//! A context handoff's row: what it moves the session between, named as
//! rho-ui's desktop names them (its `transcript/handoff.rs`), and how far
//! it got. The app words it.

use std::sync::Arc;

use rho_ui_core::{
    provider_mark, Daemon, Entry, Handoff, HandoffMove, HandoffSide, HandoffState, Mark,
    ModelChoice, ModelOptions, ModelRef, ProviderEntry, Runtime, Session, SessionOptions,
};

use crate::{
    event::ClientError,
    start::{self, RuntimeChoice},
    timeline::index,
};

/// A context handoff: a model writes a summary, and the session goes on
/// from it, on another model or afresh on its own. Its row changes in
/// place from [`HandoffStage::Running`] to how it ended; a cancelled one's
/// goes.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HandoffRow {
    /// The entry it is.
    pub entry: u32,
    /// The model it moves the session from; `None` for a handoff that
    /// keeps the model and only starts over, as `/handoff` does.
    pub from: Option<HandoffModel>,
    /// The model it moves the session to. Both name their runtime too,
    /// "Claude Code · Sonnet", when they run on different ones.
    pub to: HandoffModel,
    /// How far it got.
    pub stage: HandoffStage,
}

/// A model a [`HandoffRow`] names.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HandoffModel {
    /// Its name, as the model picker shows it, else its ID.
    pub name: String,
    /// The asset of its provider's logo, such as `openai`, or its
    /// runtime's: rho-ui-core's [`Mark::name`], which the app files its
    /// copy by. `None` for a custom or unknown provider, which the app
    /// draws as its neutral glyph.
    pub logo: Option<String>,
}

/// How far a [`HandoffRow`] got.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HandoffStage {
    /// The summary is being written: the session is still on the model it
    /// was on.
    Running,
    /// The session goes on from the summary.
    Done {
        /// How many tokens the context held before.
        before: u64,
        /// How many it holds after.
        after: u64,
        /// The permission mode it changed, if it changed it.
        mode: Option<HandoffMode>,
    },
    /// It failed: the session stays on its model.
    Failed {
        /// Why, as the daemon says.
        reason: String,
        /// The model the session is still on. Not always `from`: rho also
        /// hands off before a turn, to the model the session runs on.
        kept: HandoffModel,
    },
}

/// The permission mode a handoff changed, by its labels.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HandoffMode {
    /// The mode before.
    pub from: String,
    /// The stricter one it moved to.
    pub to: String,
    /// The runtime it moved to, which can't run `from`; `None` when the
    /// runtime stayed.
    pub runtime: Option<String>,
}

/// A token count in at most three figures, as the desktop says it: "950",
/// "2.5k", "247k", "1.2M". Rounds down, so a count never reads as more
/// than it is.
// rho-ui-core: rho-ui's `usage::tokens`, restated here.
#[uniffi::export]
pub fn tokens_text(count: u64) -> String {
    let (unit, scale) = match count {
        0..1_000 => return count.to_string(),
        1_000..1_000_000 => ("k", 1_000),
        _ => ("M", 1_000_000),
    };
    let tenths = count / (scale / 10);
    if tenths < 100 && !tenths.is_multiple_of(10) {
        format!("{}.{}{unit}", tenths / 10, tenths % 10)
    } else {
        format!("{}{unit}", count / scale)
    }
}

/// What a machine lists that names its sessions' handoffs.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    /// Its runtimes, each with its models, as the model picker offers them.
    pub(crate) runtimes: Vec<RuntimeChoice>,
    /// The providers it signs in to, which name the logo of one newer than
    /// rho-ui-core's table.
    providers: Vec<ProviderEntry>,
}

impl Listed {
    /// Reads them from `daemon`, whole or not at all but for the providers,
    /// which one before rho 3.10 doesn't list.
    pub(crate) async fn read(daemon: &Daemon) -> Result<Self, ClientError> {
        let models = daemon.list_models().await?;
        Ok(Self {
            runtimes: start::runtimes(daemon, &models).await?,
            providers: daemon.providers().await.unwrap_or_default(),
        })
    }
}

/// What names a session's handoffs: what its machine lists, then what its
/// own options offer.
// rho-ui-core: rho-ui's `ModelLabels`, and `HandoffRow::of` its `Notice`,
// restated here.
#[derive(Debug, Default)]
pub(crate) struct ModelNames {
    listed: Arc<Listed>,
    offered: Vec<ModelChoice>,
    /// The model the session runs on, once it has options.
    current: Option<ModelRef>,
    /// The session's latest handoff, by its entry's index.
    pub(crate) latest: Option<usize>,
}

impl ModelNames {
    /// Brings the names up to date with `session` and `listed`. Returns the
    /// session's first handoff if its handoffs may read otherwise now.
    pub(crate) fn follow(&mut self, session: &Session, listed: &Arc<Listed>) -> Option<usize> {
        let entries = session.entries();
        let models = session.options().map(SessionOptions::model);
        let offered = models.map_or(&[][..], ModelOptions::available);
        let current = models.map(ModelOptions::current);
        let latest = entries.iter().rposition(is_handoff);
        if Arc::ptr_eq(&self.listed, listed)
            && self.offered == offered
            && self.current.as_ref() == current
            && self.latest == latest
        {
            return None;
        }
        self.listed = Arc::clone(listed);
        self.offered = offered.to_vec();
        self.current = current.cloned();
        self.latest = latest;
        entries.iter().position(is_handoff)
    }

    /// `added` entries came before those followed: the handoffs moved by as
    /// many, and read as before.
    pub(crate) fn prepended(&mut self, entries: &[Entry], added: usize) {
        self.latest = match self.latest {
            Some(latest) => Some(latest + added),
            None => entries[..added].iter().rposition(is_handoff),
        };
    }

    /// `model`'s label, else its ID. The machine's list comes first: an
    /// agent's session offers its model by its ID.
    fn label(&self, model: &ModelRef) -> String {
        let listed = self
            .listed
            .runtimes
            .iter()
            .flat_map(|runtime| &runtime.models)
            .find(|pick| pick.provider == model.provider() && pick.model == model.model())
            .map(|pick| &*pick.label);
        let offered = || {
            let choice = self.offered.iter().find(|choice| choice.model() == model)?;
            Some(choice.label())
        };
        listed
            .or_else(offered)
            .unwrap_or_else(|| model.model())
            .to_owned()
    }

    fn model(&self, model: &ModelRef) -> HandoffModel {
        HandoffModel {
            name: self.label(model),
            logo: logo(provider_mark(model.provider(), &self.listed.providers)),
        }
    }

    fn runtime(&self, runtime: Option<Runtime>) -> String {
        let Some(runtime) = runtime else {
            return "Another runtime".to_owned();
        };
        self.listed
            .runtimes
            .iter()
            .find(|choice| choice.runtime == runtime)
            .map_or_else(|| runtime.name().to_owned(), |choice| choice.label.clone())
    }

    /// `side` by its model, or by its runtime where it names no model; by
    /// both when `other` runs on another runtime.
    fn side(&self, side: &HandoffSide, other: &HandoffSide) -> HandoffModel {
        let Some(model) = &side.model else {
            return HandoffModel {
                name: self.runtime(side.runtime),
                logo: logo(side.runtime.and_then(Runtime::mark)),
            };
        };
        let mut named = self.model(model);
        if side.runtime != other.runtime {
            named.name = format!("{} · {}", self.runtime(side.runtime), named.name);
        }
        named
    }
}

fn logo(mark: Option<Mark>) -> Option<String> {
    mark.map(|mark| mark.name().to_owned())
}

fn is_handoff(entry: &Entry) -> bool {
    matches!(entry, Entry::Handoff(_))
}

impl HandoffRow {
    /// The row of `handoff`, entry `entry`, with the entries `after` it.
    pub(crate) fn of(entry: usize, handoff: &Handoff, after: &[Entry], names: &ModelNames) -> Self {
        let moves = &handoff.moves;
        let from = names.side(&moves.from, &moves.to);
        let to = names.side(&moves.to, &moves.from);
        let stage = match &handoff.state {
            HandoffState::Running => HandoffStage::Running,
            HandoffState::Done(counts) => HandoffStage::Done {
                before: counts.before.tokens,
                after: counts.after.tokens,
                mode: HandoffMode::of(moves),
            },
            HandoffState::Failed(reason) => HandoffStage::Failed {
                reason: reason.clone(),
                // After the latest handoff the session is on its own model;
                // an older one left it on `from`, then.
                kept: (names.current.as_ref())
                    .filter(|_| !after.iter().any(is_handoff))
                    .map_or_else(|| from.clone(), |current| names.model(current)),
            },
        };
        Self {
            entry: index(entry),
            from: (moves.from != moves.to).then_some(from),
            to,
            stage,
        }
    }
}

impl HandoffMode {
    fn of(moves: &HandoffMove) -> Option<Self> {
        let change = moves.mode_change?;
        Some(Self {
            from: change.from.label().to_owned(),
            to: change.to.label().to_owned(),
            // Only a runtime the session moved to can be what can't run it.
            runtime: moves
                .to
                .runtime
                .filter(|_| moves.from.runtime != moves.to.runtime)
                .map(|runtime| runtime.name().to_owned()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rho_ui_core::Mark;

    use super::tokens_text;

    /// Every mark; matching on [`Mark`], it doesn't build without one that
    /// rho-ui-core adds.
    macro_rules! marks {
        ($($mark:ident)+) => {{
            let _ = |mark: Mark| match mark { $(Mark::$mark => (),)+ };
            [$(Mark::$mark),+]
        }};
    }

    /// A logo the core names but the app doesn't bundle would draw as a gap.
    #[test]
    fn the_app_bundles_every_logo() {
        let logos = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apple/Rho/Resources/Logos.xcassets/Logos");
        for mark in marks![
            Anthropic Codex Gemini GithubCopilot Kimi Meta Minimax Mistral Moonshot Ollama OpenAi
            OpenCode OpenRouter Poolside Qwen TypeSafe Xai Claude Antigravity Devin Kiro
        ] {
            let name = mark.name();
            let set = logos.join(format!("{name}.imageset"));
            let contents =
                std::fs::read_to_string(set.join("Contents.json")).unwrap_or_else(|error| {
                    panic!("{name} has no image set, run scripts/build-logos.py: {error}")
                });
            let file = format!("{name}.svg");
            assert!(
                contents.contains(&format!("\"{file}\"")),
                "{name}: {contents}"
            );
            assert!(set.join(&file).is_file(), "{name} has no {file}");
        }
    }

    #[test]
    fn token_counts_shorten_without_rounding_up() {
        for (count, text) in [
            (950, "950"),
            (1_000, "1k"),
            (2_500, "2.5k"),
            (199_999, "199k"),
            (999_999, "999k"),
            (1_250_000, "1.2M"),
        ] {
            assert_eq!(tokens_text(count), text);
        }
    }
}
