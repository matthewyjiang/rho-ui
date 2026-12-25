//! The features that still need testing, each shown only once the user
//! switches it on in Settings → Experimental ([`FEATURES`]). Off hides one
//! only where it is offered for something new, as a preview runtime in the
//! model picker and first-run setup: what already uses it, such as a
//! session, a draft, an agent or a remembered choice, shows and runs as
//! ever. rho has no such switch, and always runs them.
//!
//! One leaves Experimental as its entry goes. The line that switched it on
//! may stay in someone's settings file, where nothing reads it.

use gpui_kit::App;
use rho_ui_core::Runtime;

use crate::settings::Settings;

/// A feature Settings → Experimental lists.
#[derive(Debug)]
pub(crate) struct Feature {
    /// What the settings file calls it, after `experimental.`.
    pub(crate) key: &'static str,
    pub(crate) name: &'static str,
    /// What it does, and what hasn't been tested.
    pub(crate) about: &'static str,
    /// Its page of the guide.
    pub(crate) guide: &'static str,
}

static KIRO: Feature = Feature {
    key: "kiro",
    name: "Kiro",
    about: "Runs the Kiro CLI. Not yet tested with a Kiro account.",
    guide: "https://matthewyjiang.github.io/rho-ui/guide/kiro",
};

static DEVIN: Feature = Feature {
    key: "devin",
    name: "Devin",
    about: "Runs in Devin Cloud, in Bypass only. Not yet tested with a Devin account.",
    guide: "https://matthewyjiang.github.io/rho-ui/guide/devin",
};

/// Settings kept the same on several machines ([`crate::shared_setup`]).
/// Switched off while machines still sync, it says so until they stop.
pub(crate) static SYNC_SETTINGS: Feature = Feature {
    key: "sync",
    name: "Sync settings",
    about: "Keeps settings the same on all your machines.",
    guide: "https://matthewyjiang.github.io/rho-ui/guide/sync-settings",
};

/// Every one, in the order the page lists them.
pub(crate) static FEATURES: [&Feature; 3] = [&KIRO, &DEVIN, &SYNC_SETTINGS];

/// The feature that `runtime` is, while it is experimental.
pub(crate) const fn covering(runtime: Runtime) -> Option<&'static Feature> {
    match runtime {
        Runtime::Kiro => Some(&KIRO),
        Runtime::Devin => Some(&DEVIN),
        Runtime::Rho | Runtime::ClaudeCode | Runtime::Antigravity => None,
    }
}

/// Whether `runtime` is offered for something new: any but one whose
/// [`Feature`] is off.
pub(crate) fn offers(runtime: Runtime, cx: &App) -> bool {
    covering(runtime).is_none_or(|feature| cx.global::<Settings>().is_on(feature))
}
