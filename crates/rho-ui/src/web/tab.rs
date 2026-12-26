//! What this tab takes up again when it reloads: the messages not sent, the
//! text typed in files and what was on screen, in a state database of its
//! own, kept in the tab's `sessionStorage`. Other tabs and the desktop app
//! have theirs.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use gpui_kit::{App, AsyncApp};
use web_sys::{Event, Storage, VisibilityState};

use super::files::{document, listen_to, page_app};
use crate::{
    app::{Kept, Tab},
    store::{Key, StateDb, UNSENT, UNSENT_MESSAGES, UNSENT_TEXT},
};

/// The key the tab keeps the database under, as base64.
const KEY: &str = "rho-ui-tab";

/// The key that is there from when the app opens until it has [`SETTLED`].
const STARTING: &str = "rho-ui-tab-starting";

/// After this the page works with what it opened again: well over the second
/// or so that takes.
const SETTLED: Duration = Duration::from_secs(10);

thread_local! {
    /// A write is about to be kept, with every other of the same change.
    static WAITS: Cell<bool> = const { Cell::new(false) };
    /// The page loads itself anew, having said what that costs.
    static RELOADS: Cell<bool> = const { Cell::new(false) };
    /// The app, from when it opens.
    static APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

/// The tab, for the app.
pub(super) fn tab(window: &web_sys::Window) -> Tab {
    let (page, shown) = (window.clone(), window.clone());
    let db = open(window);
    Tab {
        db,
        asked: super::address::read(window).session,
        show: Rc::new(move |session| super::address::show(&shown, session)),
        keep: Rc::new(keep),
        reload: Rc::new(move || {
            RELOADS.set(true);
            let _ = page.location().reload();
        }),
    }
}

/// Whether the page loads itself anew, so nothing need be asked.
pub(super) fn reloads() -> bool {
    RELOADS.get()
}

/// This tab's own database, as it was when the page last went, or empty.
/// Nothing opens by itself again if the last page stopped while it did, or
/// if the address is a link, which may be to another server; the text is
/// still in the sidebar.
///
/// Each write to it is kept: while the page shows, but for what is attached,
/// so that typing stays smooth, and in a hidden page all of it. With text
/// typed in files that took 3 ms for 64 KiB, 27 ms for 1 MiB and 79 ms for
/// 3 MiB, most a second after a change, in Chromium.
fn open(window: &web_sys::Window) -> StateDb {
    let storage = storage();
    let kept = storage
        .as_ref()
        .and_then(|storage| storage.get_item(KEY).ok().flatten());
    let db = kept.and_then(|kept| {
        let image = STANDARD.decode(kept).ok()?;
        StateDb::from_image(&image)
            .inspect_err(|error| log::error!("rho-ui: what the tab kept didn't load: {error}"))
            .ok()
    });
    let db = db.unwrap_or_else(StateDb::in_memory);
    if let Some(storage) = &storage {
        let stopped = storage.get_item(STARTING).ok().flatten().is_some();
        if stopped {
            super::address::show(window, None);
        }
        if stopped || super::address::read(window).token.is_some() {
            db.remove(Key::LastSession);
            db.remove(Key::LastDraft);
            // Also for a page that reloads before its window opens.
            keep(&db);
        }
    }
    let own = db.clone();
    db.forwarding(move |_| {
        if WAITS.replace(true) {
            return;
        }
        let own = own.clone();
        wasm_bindgen_futures::spawn_local(async move {
            // Unless all of it was kept meanwhile.
            if !WAITS.take() {
                return;
            }
            if is_hidden() {
                keep(&own);
            } else {
                keep_text(&own);
            }
        });
    })
}

/// Marks that the app opens now, and has the tab keep all of its database as
/// the page is hidden, or goes as it reloads, for as long as it is open. A
/// phone may drop a hidden page without another word.
pub(super) fn listen(cx: &App) {
    let Some((window, document)) = web_sys::window().zip(document()) else {
        return;
    };
    if let Some(storage) = storage() {
        let _ = storage.set_item(STARTING, "");
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLED).await;
        cx.update(|_| settled());
    })
    .detach();
    let app = cx.to_async();
    APP.set(Some(app.clone()));
    listen_to(&window, "pagehide", {
        let app = app.clone();
        move |_: Event| {
            app.update(keep_all);
        }
    });
    listen_to(&document, "visibilitychange", move |_: Event| {
        if is_hidden() {
            app.update(keep_all);
        }
    });
}

/// Has the tab keep all of its database, with what changed last.
fn keep_all(cx: &mut App) {
    let own = page_app(cx).map(|app| app.update(cx, |app, cx| app.saved_tab(cx)));
    settled();
    if let Some(own) = own {
        keep(&own);
    }
}

/// Keeps all of `own`, or as much as the tab has room for: attachments go
/// first, then what was typed in files.
fn keep(own: &StateDb) -> Kept {
    if put(own, UNSENT) {
        tell(Kept::All)
    } else {
        keep_text(own)
    }
}

/// Keeps what was typed in `own`, without the attachments.
fn keep_text(own: &StateDb) -> Kept {
    tell(if put(own, UNSENT_TEXT) {
        Kept::WithoutFiles
    } else if put(own, UNSENT_MESSAGES) {
        Kept::WithoutEdits
    } else {
        Kept::Nothing
    })
}

/// Tells the app what the tab `kept`, once it is done with what it does now.
fn tell(kept: Kept) -> Kept {
    WAITS.set(false);
    APP.with_borrow(|app| {
        let Some(app) = app.clone() else {
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            app.update(|cx| {
                if let Some(page) = page_app(cx) {
                    page.update(cx, |page, cx| page.tab_kept(kept, cx));
                }
            });
        });
    });
    kept
}

/// Puts `own` in the tab's storage, with only the tables in `unsent` of what
/// isn't sent, in place of what was there. Says whether there was room.
fn put(own: &StateDb, unsent: &[&str]) -> bool {
    let Some(storage) = storage() else {
        return false;
    };
    match own.image(unsent) {
        Ok(image) => storage.set_item(KEY, &STANDARD.encode(image)).is_ok(),
        Err(error) => {
            log::error!("rho-ui: couldn't keep what isn't sent: {error}");
            false
        }
    }
}

/// Takes the mark away, unless the page stopped: what is left of it may
/// still run.
fn settled() {
    let stopped = js_sys::Reflect::has(&js_sys::global(), &"rhoUiStopped".into());
    if stopped.unwrap_or(false) {
        return;
    }
    if let Some(storage) = storage() {
        let _ = storage.remove_item(STARTING);
    }
}

pub(super) fn is_hidden() -> bool {
    document().is_some_and(|page| page.visibility_state() == VisibilityState::Hidden)
}

fn storage() -> Option<Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}
