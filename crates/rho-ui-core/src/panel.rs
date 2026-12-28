//! A custom panel: a folder of the user's beside Rho UI's settings, with the
//! program that gives its data and the code that draws it. Rho UI runs the
//! program on its own machine, and a page asks its server to
//! ([`ServerTarget::panel`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    exec::{on_io, within},
    server::wire::{PanelAsk, PANEL},
    ServerTarget,
};

/// A panel's `panel.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelConfig {
    /// What its tab says.
    pub title: String,
    /// Its program and that one's arguments.
    pub command: Vec<String>,
    /// The name of its tab's icon.
    pub icon: Option<String>,
    /// Whether it also shows in a session that its view opens, where there is
    /// room beside that.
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
    /// Its [`PanelCode`], which no program is run for.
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
        // The program's, and the way there and back.
        let limit = call.deadline() + Duration::from_secs(10);
        let lost = call.cut_short("The connection to Rho UI's server was lost.");
        let server = self.clone();
        let asked = PanelAsk { panel, call };
        let ask = async move { within(limit, server.ask(PANEL, &asked)).await };
        match on_io(ask).await {
            Ok(Ok(Ok(answer))) => answer,
            _ => Err(lost),
        }
    }
}
