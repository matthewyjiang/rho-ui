//! Files pasted in the page, images too. GPUI hands what a browser pastes
//! to the focused text field, and GPUI Kit's fields insert its text and
//! drop its files, so this takes pasted files first, and gives them to the
//! composer when it has the keyboard.

use gpui_kit::{Action, App};
use rho_ui_core::SelectedFile;

use super::files;

/// Files the browser pasted.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct Pasted(pub(crate) Vec<SelectedFile>);

/// Listens for pastes for as long as the page is open.
pub(super) fn listen(cx: &App) {
    let Some(document) = files::document() else {
        return;
    };
    let app = cx.to_async();
    // Ahead of GPUI's own listener, which is on an element inside.
    files::listen_to(&document, "paste", move |event: web_sys::ClipboardEvent| {
        let Some(data) = event.clipboard_data() else {
            return;
        };
        let pasted = Pasted(pasted(&data));
        if pasted.0.is_empty() {
            return;
        }
        let taken = app.update(|cx| {
            let window = cx.windows().first().copied()?;
            let taken = window.update(cx, |_, window, cx| {
                let taken = window.is_action_available(&pasted, cx);
                if taken {
                    window.dispatch_action(Box::new(pasted), cx);
                }
                taken
            });
            taken.ok()
        });
        if taken == Some(true) {
            event.prevent_default();
            event.stop_propagation();
        }
    });
}

/// The files `data` holds, unless they picture the text beside them, as a
/// spreadsheet copies its cells. The files' own names or paths aren't such
/// text, nor is the address of a picture copied from a page of its own
/// ([`super::copy_frame`]), which Chromium may put in an `<img>` tag.
fn pasted(data: &web_sys::DataTransfer) -> Vec<SelectedFile> {
    let mut files = files::held(data);
    let text = data.get_data("text/plain").unwrap_or_default();
    // A Mac may part the names with a carriage return alone.
    let mut lines = text.split(['\r', '\n']).filter(|line| !line.is_empty());
    let names_them = lines.all(|line| {
        if line.trim_start_matches("<img src=\"").starts_with("blob:") {
            return true;
        }
        let name = line.rsplit(['/', '\\']).next();
        files.iter().any(|file| Some(file.name()) == name)
    });
    if !names_them {
        files.clear();
    }
    files
}
