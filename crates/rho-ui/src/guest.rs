//! Guest wire types. Nothing here identifies a machine, session or daemon.

#[cfg(target_family = "wasm")]
pub(crate) mod browser;
mod view;

use serde::{Deserialize, Serialize};

pub(crate) const MAX_PROMPT: usize = rho_ui_core::MAX_RESOURCE_TEXT_BYTES;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Snapshot {
    pub messages: Vec<Line>,
    pub writable: bool,
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Line {
    pub role: Role,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum Role {
    User,
    Assistant,
}
