//! Leads: sessions opened as rho's [`LEAD_AGENT`], which run a goal
//! through sessions they start. A lead works in a folder of its own, in no
//! project; rho-ui's `no_project` makes it.

use serde::{Deserialize, Serialize};

use crate::{Runtime, LEAD_AGENT};

/// Whether a session is a lead: one opened as rho's [`LEAD_AGENT`], which
/// runs a goal through sessions it starts. A lead works in a folder of its
/// own, in no project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A plain session.
    Session,
    /// A lead.
    Lead,
}

impl Kind {
    /// The kind of a session that runs as `agent`, by id.
    pub fn of(agent: &str) -> Self {
        if agent == LEAD_AGENT {
            Kind::Lead
        } else {
            Kind::Session
        }
    }

    /// What the empty composer of such a session reads.
    pub fn placeholder(self) -> &'static str {
        match self {
            Kind::Session => "Ask Rho to do something",
            Kind::Lead => "What should this lead get done?",
        }
    }

    /// [`Self::placeholder`] for a session on `external`, a runtime other
    /// than rho's own loop ([`Runtime::external`]), which it names.
    pub fn placeholder_on(self, external: Option<Runtime>) -> String {
        match (self, external) {
            (Kind::Session, Some(runtime)) => {
                format!("Ask {} to do something", runtime.name())
            }
            _ => self.placeholder().to_owned(),
        }
    }
}
