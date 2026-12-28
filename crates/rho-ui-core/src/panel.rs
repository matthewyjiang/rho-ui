//! A custom panel: a folder of the user's beside Rho UI's settings, with the
//! program that gives its data and the code that draws it. Rho UI runs the
//! program on its own machine, and a page asks its server to
//! ([`ServerTarget::panel`]).

use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::{
    exec::{on_io, within},
    server::wire::{PanelAsk, PANEL, PANELS},
    ServerTarget,
};

/// A panel's `panel.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PanelConfig {
    /// What its tab says.
    pub title: String,
    /// Its program and that one's arguments.
    pub command: Vec<String>,
    /// Its program and that one's arguments on Windows, where they differ.
    pub windows: Option<Vec<String>>,
    /// The name of its tab's icon.
    pub icon: Option<String>,
    /// Whether it also shows in a session it opens with `openSession`, where
    /// there is room.
    #[serde(rename = "showInOpenedSession", default = "yes")]
    pub show_in_opened_session: bool,
}

fn yes() -> bool {
    true
}

/// A panel's folder, as read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelFolder {
    /// The folder's name, which is the panel's.
    pub name: String,
    /// Its `panel.json`, or why that can't be used, for people.
    pub config: Result<PanelConfig, String>,
    /// Differs once its `view.tsx` was written again.
    pub view_written: String,
    /// The URL of the git repository it is a clone of, if it is one.
    pub origin: Option<String>,
}

/// What a person changes of the panels in Settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelChange {
    /// Clones the git repository at `url` as a new panel.
    Add {
        /// What `git clone` takes.
        url: String,
    },
    /// Pulls what is new in the repository a panel is a clone of.
    Update {
        /// The panel's name.
        name: String,
    },
    /// Deletes a panel's folder.
    Remove {
        /// The panel's name.
        name: String,
    },
}

impl PanelChange {
    /// How long git may take. A clone takes as long as its repository is
    /// large, so this only stops one whose server no longer answers.
    pub const DEADLINE: Duration = Duration::from_mins(10);
}

/// What a [`PanelChange`] left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelsChanged {
    /// All the panels there are now.
    pub panels: Vec<PanelFolder>,
    /// What there is to say of it, for people.
    pub said: Option<String>,
}

/// The code that draws a panel, compiled where its folder is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelCode {
    /// Its `view.tsx`.
    pub view: String,
    /// Rho UI's own modules, which that imports, by name.
    pub rho_ui: Vec<(String, String)>,
}

/// What a panel is asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelCall {
    /// Its [`PanelCode`], which no program is run for, or why that can't be
    /// used, as a `Result` of its own. There is no answer while its file can't
    /// be read.
    View,
    /// Its data.
    Show,
    /// The details of one thing.
    Read {
        /// What to read, in the panel's own words.
        name: String,
        /// More about it.
        args: Value,
    },
    /// Something the person did.
    Act {
        /// What to do, in the panel's own words.
        name: String,
        /// More about it.
        args: Value,
    },
}

impl PanelCall {
    /// How long the program may take.
    pub fn deadline(&self) -> Duration {
        Duration::from_secs(match self {
            Self::View | Self::Show | Self::Read { .. } => 20,
            Self::Act { .. } => 60,
        })
    }

    /// `why` there is no answer, though an act may have been done.
    pub fn cut_short(&self, why: &str) -> String {
        match self {
            Self::Act { .. } => format!("{why} It isn't known whether this was done."),
            Self::View | Self::Show | Self::Read { .. } => why.to_owned(),
        }
    }
}

impl ServerTarget {
    /// What the server's `panel` answers to `call`. Dropping the future ends
    /// the program, but not one that acts.
    ///
    /// # Errors
    ///
    /// Says why there is no answer, for people.
    pub async fn panel(&self, panel: String, call: PanelCall) -> Result<Value, String> {
        let (limit, lost) = (call.deadline(), call.cut_short(LOST));
        self.ask_within(limit, PANEL, PanelAsk { panel, call }, lost)
            .await
    }

    /// Has the server make `change` to its panels. It goes on when the
    /// future is dropped.
    ///
    /// # Errors
    ///
    /// Says why it didn't, for people.
    pub async fn change_panels(&self, change: PanelChange) -> Result<PanelsChanged, String> {
        let lost = format!("{LOST} It isn't known whether this was done.");
        self.ask_within(PanelChange::DEADLINE, PANELS, change, lost)
            .await
    }

    /// What `endpoint` answers to `asked`, which takes it up to `limit`, or
    /// `lost`.
    async fn ask_within<R: DeserializeOwned + Send + 'static>(
        &self,
        limit: Duration,
        endpoint: &'static str,
        asked: impl Serialize + Send + Sync + 'static,
        lost: String,
    ) -> Result<R, String> {
        // And the way there and back.
        let limit = limit + Duration::from_secs(10);
        let server = self.clone();
        let ask = async move { within(limit, server.ask(endpoint, &asked)).await };
        match on_io(ask).await {
            Ok(Ok(Ok(answer))) => answer,
            _ => Err(lost),
        }
    }
}

/// Why a page has no answer.
const LOST: &str = "The connection to Rho UI's server was lost.";

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;

    /// Editors check a `panel.json` against the schema the docs site serves,
    /// which has to take what Rho UI takes. `RHO_UI_WRITE_SCHEMA=1` writes
    /// it anew.
    #[test]
    fn the_published_schema_is_the_types() {
        let mut made = schemars::schema_for!(PanelConfig).to_value();
        // The names of the icons Rho UI has.
        let types = include_str!("../../rho-ui/panel/rho-ui.d.ts");
        let (_, icons) = types.split_once("export type Icon =").unwrap();
        let (icons, _) = icons.split_once(';').unwrap();
        let icons: Vec<_> = icons.split('"').skip(1).step_by(2).collect();
        made["properties"]["icon"]["type"] = json!("string");
        made["properties"]["icon"]["enum"] = json!(icons);
        // Read before the rest, so the type lacks them.
        made["properties"]["$schema"] = json!({
            "description": "Where this schema is, for editors.",
            "type": "string",
        });
        made["properties"]["components"] = json!({
            "description": "The version of Rho UI's components it is made for, now 1.",
            "type": "integer",
            "minimum": 0,
        });
        let file =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/public/schemas/panel.json");
        if std::env::var_os("RHO_UI_WRITE_SCHEMA").is_some() {
            let text = serde_json::to_string_pretty(&made).unwrap();
            std::fs::write(&file, format!("{text}\n")).unwrap();
        }
        let published: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(published, made, "run this test with RHO_UI_WRITE_SCHEMA=1");
    }
}
