//! GPUI components that GPUI Kit lacks, drawn with Kit's theme. Nothing
//! here knows of rho: each component is generic, and its owner decides
//! what it shows and what its actions mean.
//!
//! - [`graph`]: an interactive node-link graph.

use gpui_kit::App;

pub mod graph;

/// Binds the components' keys. Call it once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    graph::bind_keys(cx);
}
