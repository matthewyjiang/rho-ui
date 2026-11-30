//! A refresh of a machine's model lists (`rho/model/refresh`), as
//! Settings → Providers and the model picker run it and show how it went.

use std::future::Future;

use gpui_kit::SharedString;
use rho_ui_core::{DaemonError, ModelRefreshResponse};

#[derive(Clone)]
pub(crate) enum ModelRefresh {
    Running,
    /// The daemon's answer, or why it gave none.
    Done(Result<ModelRefreshResponse, SharedString>),
}

impl ModelRefresh {
    pub(crate) fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }

    /// Waits for `refresh` to end.
    pub(crate) async fn finish(
        refresh: impl Future<Output = Result<ModelRefreshResponse, DaemonError>>,
    ) -> Self {
        Self::Done(refresh.await.map_err(|error| error.to_string().into()))
    }
}

/// `text` ended as a sentence, as a daemon's message may not be, so more
/// can follow it.
pub(crate) fn sentence(text: &str) -> String {
    let text = text.trim_end();
    if text.ends_with(['.', '!', '?']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}
