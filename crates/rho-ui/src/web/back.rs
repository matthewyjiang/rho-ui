//! Has the page try its lost connections again as soon as it comes back: a
//! browser slows the timers of a page behind another tab, and stops them in
//! one it froze, so the tries' own waits may be long.

use gpui_kit::{App, AsyncApp};
use web_sys::Event;

use super::files::{document, listen_to, page_app};

/// Listens for as long as the page is open.
pub(super) fn listen(cx: &App) {
    let Some((window, document)) = web_sys::window().zip(document()) else {
        return;
    };
    let app = cx.to_async();
    // `resume` ends a freeze, `pageshow` a stay in the browser's history. Of
    // several for one return, the first tries.
    let page: [(&web_sys::EventTarget, _); 4] = [
        (&document, "visibilitychange"),
        (&document, "resume"),
        (&window, "pageshow"),
        (&window, "online"),
    ];
    for (target, event) in page {
        let app = app.clone();
        listen_to(target, event, move |event: Event| {
            // The page also hears that when it hides.
            if event.type_() == "visibilitychange" && super::tab::is_hidden() {
                return;
            }
            try_now(&app);
        });
    }
}

fn try_now(app: &AsyncApp) {
    app.update(|cx| {
        let window = cx.windows().first().copied();
        let (Some(window), Some(app)) = (window, page_app(cx)) else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            app.update(cx, |app, cx| app.try_now(window, cx));
        });
    });
}
