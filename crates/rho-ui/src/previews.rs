//! Which runtimes rho ships as a preview, as the daemons' runtime lists
//! mark them: rho-ui names such a runtime "Devin preview" wherever it names
//! what runs a session. Each connection reads its daemon's list as it
//! starts, and each list a session's settings read updates the marks. A
//! runtime any daemon marked stays marked for the run; a daemon before rho
//! 3.19 marks none.

use gpui_kit::{App, Global, SharedString};
use rho_ui_core::{Daemon, Runtime, RuntimeInfo};

/// The runtimes a daemon's list marked a preview, as a set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Previews(u8);

impl Global for Previews {}

impl Previews {
    fn bit(runtime: Runtime) -> u8 {
        match runtime {
            Runtime::Rho => 1,
            Runtime::ClaudeCode => 1 << 1,
            Runtime::Antigravity => 1 << 2,
            Runtime::Devin => 1 << 3,
        }
    }

    fn contains(self, runtime: Runtime) -> bool {
        self.0 & Self::bit(runtime) != 0
    }

    /// `runtime`'s name, for where rho-ui names what runs a session:
    /// marked "preview" while a daemon says rho ships it as one.
    pub(crate) fn label(self, runtime: Runtime) -> SharedString {
        if self.contains(runtime) {
            format!("{} preview", runtime.name()).into()
        } else {
            runtime.name().into()
        }
    }
}

/// The runtimes marked so far.
pub(crate) fn previews(cx: &App) -> Previews {
    cx.try_global::<Previews>().copied().unwrap_or_default()
}

/// `runtime`'s name, marked as [`Previews::label`] says.
pub(crate) fn label(runtime: Runtime, cx: &App) -> SharedString {
    previews(cx).label(runtime)
}

/// Takes the preview marks of `runtimes`, a daemon's list, and draws the
/// windows again where they add one.
pub(crate) fn note(runtimes: &[RuntimeInfo], cx: &mut App) {
    let before = previews(cx);
    let after = runtimes
        .iter()
        .filter(|info| info.preview())
        .fold(before, |marks, info| {
            Previews(marks.0 | Previews::bit(info.runtime()))
        });
    if after != before {
        cx.set_global(after);
        cx.refresh_windows();
    }
}

/// Reads which runtimes `daemon`'s rho ships as previews, for a connection
/// that starts, before any session's settings list them. A list that fails
/// marks nothing.
pub(crate) fn learn(daemon: Daemon, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Ok(Some(runtimes)) = daemon.list_runtimes().await {
            cx.update(|cx| note(&runtimes, cx));
        }
    })
    .detach();
}
