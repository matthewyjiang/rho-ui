//! Starts a window's dialog layers again once its dialogs have all closed, so
//! that a later dialog stays under its own popups.
//!
//! GPUI Kit 0.13.0 draws the Nth dialog a window ever opened at layer 9 + N,
//! though a dialog's popups stay at layer 100 and its tooltips at 200: from
//! the 92nd on, a dialog covers its own dropdowns and menus. Notices, a layer
//! over the dialogs open now, go under one far sooner. Kit has no way to
//! start its count again, so this gives the window's root new Kit layers,
//! which count from 0.
//!
//! Kit 1.1.0 fixes this (longbridge/gpui-kit #4824 and #4722): delete this
//! module once Rho UI is on it.

use gpui_kit::base::Root;
use gpui_kit::component::{dialog::ANIMATION_DURATION, WindowExt as _};
use gpui_kit::{App, Task, Window};

/// Counts each window's dialogs afresh whenever its last one has closed.
/// Call it before the window opens.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|_: &mut Root, window, cx| {
        let Some(window) = window else { return };
        let mut opened = false;
        let mut renewal: Option<Task<()>> = None;
        // Kit's layers notify the root as a dialog opens, closes or leaves.
        window
            .observe(&cx.entity(), cx, move |_, window, cx| {
                if window.has_active_dialog(cx) {
                    opened = true;
                    // Dropping it cancels it.
                    drop(renewal.take());
                    return;
                }
                if !std::mem::take(&mut opened) {
                    return;
                }
                renewal.replace(window.spawn(cx, async move |cx| {
                    // Past the dialog's exit and Kit's handing the keyboard
                    // back, each of which takes at most the one duration.
                    let gone = *ANIMATION_DURATION * 2;
                    loop {
                        cx.background_executor().timer(gone).await;
                        // An error means the window is gone.
                        if cx.update(renew).unwrap_or(true) {
                            break;
                        }
                    }
                }));
            })
            .detach();
    })
    .detach();
}

/// Gives `window`'s root new Kit layers around the same view, and says
/// whether it did. Not while a notice or a menu shows, as a notice and a text
/// field's menu (on Linux and the web) would go with the old layers. A
/// tooltip showing or about to show does go: Kit doesn't tell of one.
fn renew(window: &mut Window, cx: &mut App) -> bool {
    let menu = window
        .context_stack()
        .iter()
        .any(|context| context.contains("PopupMenu"));
    if menu || !window.notifications(cx).is_empty() {
        return false;
    }
    Root::update(window, cx, |root, window, cx| {
        *root = Root::new(root.view().clone(), window, cx);
        cx.notify();
    });
    true
}
