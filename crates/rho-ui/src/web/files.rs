//! The files a person gives the page: those chosen in the browser's picker,
//! and those dropped on it, which GPUI's web platform throws away; [`paste`]
//! takes the pasted ones. A guest's page starts none of this.
//!
//! [`paste`]: super::paste

use std::cell::{Cell, RefCell};

use gpui_kit::{
    point, px, App, AsyncApp, Entity, ExternalPaths, FileDropEvent, PlatformInput, WeakEntity,
};
use rho_ui_core::SelectedFile;
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};
use web_sys::{BeforeUnloadEvent, DataTransfer, Document, DragEvent, Event, HtmlInputElement};

use crate::{app::RhoApp, composer::ComposerState};

thread_local! {
    /// The page's one file input, kept in it: iOS forgets what was chosen
    /// in one that isn't.
    static PICKER: RefCell<Option<HtmlInputElement>> = const { RefCell::new(None) };
    /// The composer the picker was last opened for.
    static CHOOSING: RefCell<Option<WeakEntity<ComposerState>>> = const { RefCell::new(None) };
    /// What was dropped, for the box it was dropped on to take.
    static DROPPED: RefCell<Vec<SelectedFile>> = const { RefCell::new(Vec::new()) };
    /// Files are being dragged over the page, as GPUI knows.
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
}

/// Opens the browser's file picker, whose files `composer` attaches. A
/// browser opens it only in a click's or key's own handler.
pub(crate) fn choose(composer: WeakEntity<ComposerState>, cx: &App) {
    CHOOSING.set(Some(composer));
    PICKER.with_borrow_mut(|picker| {
        if picker.is_none() {
            *picker = add_picker(cx);
        }
        match picker {
            Some(picker) => picker.click(),
            None => log::error!("rho-ui: the page has no place for a file picker"),
        }
    });
}

/// Adds the file input, which nothing shows, to the page.
fn add_picker(cx: &App) -> Option<HtmlInputElement> {
    let document = document()?;
    let picker = document.create_element("input").ok()?;
    let picker: HtmlInputElement = picker.dyn_into().ok()?;
    picker.set_type("file");
    picker.set_multiple(true);
    picker.set_hidden(true);
    document.body()?.append_child(&picker).ok()?;
    let app = cx.to_async();
    let chosen = picker.clone();
    listen_to(&picker, "change", move |_: Event| {
        let files = chosen.files().map_or_else(Vec::new, |files| {
            (0..files.length())
                .filter_map(|ix| files.get(ix))
                .map(SelectedFile::new)
                .collect()
        });
        // Else choosing the same file again would change nothing.
        chosen.set_value("");
        let composer = CHOOSING.take();
        app.update(|cx| {
            if let Some(composer) = composer.and_then(|composer| composer.upgrade()) {
                composer.update(cx, |composer, cx| composer.attach_files(files, cx));
            }
        });
    });
    Some(picker)
}

/// Takes the files last dropped, as the box they were dropped on does.
pub(crate) fn take_dropped() -> Vec<SelectedFile> {
    DROPPED.take()
}

/// Has the page take dropped files, as the desktop's window does, and ask
/// before it closes on files not sent, for as long as it is open.
pub(super) fn listen(cx: &App) {
    let Some(document) = document() else {
        return;
    };
    let app = cx.to_async();
    listen_to(&document, "dragover", {
        let app = app.clone();
        move |event: DragEvent| {
            let Some(data) = event.data_transfer().filter(has_files) else {
                return;
            };
            data.set_drop_effect("copy");
            let position = position(&event);
            let event = if DRAGGING.replace(true) {
                FileDropEvent::Pending { position }
            } else {
                FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths::default(),
                }
            };
            tell_window(&app, event);
        }
    });
    listen_to(&document, "dragleave", {
        let app = app.clone();
        move |event: DragEvent| {
            // Else it only went from one of the page's elements to another.
            if event.related_target().is_none() && DRAGGING.replace(false) {
                tell_window(&app, FileDropEvent::Exited);
            }
        }
    });
    listen_to(&document, "drop", {
        let app = app.clone();
        move |event: DragEvent| {
            let Some(data) = event.data_transfer().filter(has_files) else {
                return;
            };
            DROPPED.set(held(&data));
            DRAGGING.set(false);
            let position = position(&event);
            tell_window(&app, FileDropEvent::Submit { position });
            tell_window(&app, FileDropEvent::Exited);
            // Outside a box that takes files, as on the desktop.
            drop(take_dropped());
        }
    });
    let window = web_sys::window().expect("rho-ui runs in a browser window");
    listen_to(&window, "beforeunload", move |event: BeforeUnloadEvent| {
        if app.update(loses_files) {
            event.prevent_default();
            // What browsers before 2024 ask for.
            event.set_return_value("unsent files");
        }
    });
}

/// Whether closing the page would lose files attached and not sent.
fn loses_files(cx: &mut App) -> bool {
    page_app(cx).is_some_and(|app| app.read(cx).closing_loses_files(cx))
}

/// The app in the page's window.
pub(super) fn page_app(cx: &App) -> Option<Entity<RhoApp>> {
    let window = cx.windows().first().copied()?;
    let root = window.downcast::<gpui_kit::base::Root>()?;
    let view = root.read(cx).ok()?.view().clone();
    view.downcast::<RhoApp>().ok()
}

/// The files `data` holds, folders too, so they can be refused by name.
/// They stay readable after its event, which `data` doesn't.
pub(super) fn held(data: &DataTransfer) -> Vec<SelectedFile> {
    let items = data.items();
    (0..items.length())
        .filter_map(|ix| items.get(ix))
        .filter(|item| item.kind() == "file")
        .filter_map(|item| {
            // `None` for a file a script made, which is one all the same.
            let entry = item.webkit_get_as_entry().ok().flatten();
            match entry.filter(web_sys::FileSystemEntry::is_directory) {
                Some(folder) => Some(SelectedFile::folder(&folder.name())),
                None => item.get_as_file().ok().flatten().map(SelectedFile::new),
            }
        })
        .collect()
}

/// Whether `data` holds files, which is all a browser says before the drop.
fn has_files(data: &DataTransfer) -> bool {
    data.types().includes(&JsValue::from_str("Files"), 0)
}

/// Where `event` is in the window, which fills the page.
#[expect(
    clippy::disallowed_methods,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the browser says where in CSS pixels, small numbers"
)]
fn position(event: &DragEvent) -> gpui_kit::Point<gpui_kit::Pixels> {
    point(px(event.client_x() as f32), px(event.client_y() as f32))
}

fn tell_window(app: &AsyncApp, event: FileDropEvent) {
    app.update(|cx| {
        if let Some(window) = cx.windows().first().copied() {
            let _ = window.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::FileDrop(event), cx);
            });
        }
    });
}

pub(super) fn document() -> Option<Document> {
    web_sys::window()?.document()
}

/// Calls `on_event` for each `name` event of `target`, before any element
/// inside it sees one, for as long as the page is open.
pub(super) fn listen_to<E: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    on_event: impl FnMut(E) + 'static,
) {
    let on_event = Closure::<dyn FnMut(E)>::new(on_event);
    let function = on_event.as_ref().unchecked_ref();
    if let Err(error) = target.add_event_listener_with_callback_and_bool(name, function, true) {
        log::error!("rho-ui: the page can't hear {name}: {error:?}");
    }
    on_event.forget();
}
