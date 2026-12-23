//! GPUI components that GPUI Kit lacks, drawn with Kit's theme. Nothing
//! here knows of rho: each component is generic, and its owner decides
//! what it shows and what its actions mean.
//!
//! - [`graph`]: an interactive node-link graph.

use gpui_kit::{App, Modifiers, OperatingSystem, PlatformTarget};

pub mod graph;

/// Binds the components' keys. Call it once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    graph::bind_keys(cx);
}

/// Whether a scroll zooms with `modifiers` held: with Cmd on a Mac or an
/// iPad's keyboard, else Ctrl. In a page also with Ctrl on a Mac: Chrome,
/// Edge and Firefox send it a pinch on a trackpad as that. Safari has events
/// of its own for one, which GPUI doesn't read.
pub fn zooms(modifiers: Modifiers, cx: &App) -> bool {
    let platform = cx.platform_info();
    let mac_keys = matches!(platform.os, OperatingSystem::Mac | OperatingSystem::Ios);
    let in_page = platform.target == PlatformTarget::Web;
    if mac_keys {
        modifiers.platform || (in_page && modifiers.control)
    } else {
        modifiers.control
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{PlatformInfo, TestAppContext};

    use super::*;

    /// A pinch zooms in a Mac's browser, and Ctrl with a scroll does nothing
    /// new in its app.
    #[test]
    fn a_pinch_in_a_page_zooms() {
        let (mac, linux) = (OperatingSystem::Mac, OperatingSystem::Linux);
        let (web, native) = (PlatformTarget::Web, PlatformTarget::Native);
        let mut cx = TestAppContext::single();
        for (os, target, held, zoomed) in [
            (mac, web, Modifiers::control(), true),
            (mac, web, Modifiers::command(), true),
            (mac, web, Modifiers::none(), false),
            (mac, native, Modifiers::control(), false),
            (linux, web, Modifiers::control(), true),
        ] {
            cx.set_platform_info(PlatformInfo { os, target });
            let case = format!("{held:?} on {os:?}, {target:?}");
            cx.update(|cx| assert_eq!(zooms(held, cx), zoomed, "{case}"));
        }
    }
}
