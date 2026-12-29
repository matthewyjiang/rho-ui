//! rho-ui in a browser: the page `rho-ui serve` serves loads this build,
//! which reaches the server's machine through the server, as the desktop
//! app reaches a remote machine over ssh (`rho_ui_core::server`). That
//! machine is the one rho-ui calls this machine. The remote machines the
//! settings list, the server reaches for the page, over ssh or their bridges.
//!
//! A browser has no fonts GPUI can read, so the page's fonts come from the
//! server, at `/fonts/` (`cargo xtask web` puts them there), before
//! the window opens, and so do the desktop app's settings and state
//! database, as the server shares them: the page keeps a copy, and sends
//! its changes back.

mod address;
mod back;
mod copy;
mod copy_frame;
pub(crate) mod copy_image;
pub(crate) mod files;
mod mcp_return;
mod notifications;
mod paste;
mod reduce_motion;
pub(crate) mod save;
#[cfg(feature = "browser-test")]
mod seen;
mod start_word;
mod tab;
mod typing;
pub(crate) mod video;
pub(crate) mod webp;

pub(crate) use typing::follow_focus;

use std::{borrow::Cow, future::Future, rc::Rc, time::Duration};

use futures::{
    channel::mpsc,
    future::{join_all, select, Either, RemoteHandle},
    FutureExt as _, StreamExt as _,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, AsyncApp};
use js_sys::Uint8Array;
use rho_ui_core::{
    server::{wire::StateWrite, SharedNews},
    Daemon, DaemonTarget, RhoInstall, ServerTarget,
};
use wasm_bindgen::{closure::Closure, JsCast as _};
use wasm_bindgen_futures::JsFuture;

use crate::{
    app::{LaunchConfig, LaunchDir},
    attention::Notifier,
    machines::{RemoteMachine, Targets},
    open_app,
    panels::{self, Panels},
    settings::Settings,
    store::StateDb,
    themes::{self, CustomThemes, ServerFolder},
    Assets,
};

pub(crate) use notifications::PageNotifier;

/// The fonts the page loads, from the server's `/fonts/`: its default UI
/// and code fonts (`settings.rs`), in the styles rho-ui draws. A guest's
/// page loads these alone: Rho takes no guest pack with another file in it
/// (`scripts/package-guest.py`).
const FONTS: [&str; 8] = [
    "NotoSans-Regular.ttf",
    "NotoSans-Bold.ttf",
    "NotoSans-Italic.ttf",
    "NotoSans-BoldItalic.ttf",
    "JetBrainsMonoNerdFont-Regular.ttf",
    "JetBrainsMonoNerdFont-Bold.ttf",
    "JetBrainsMonoNerdFont-Italic.ttf",
    "JetBrainsMonoNerdFont-BoldItalic.ttf",
];

/// The UI font's medium weight, for titles, which a guest sees in regular.
/// It goes to GPUI after [`FONTS`]: semibold is as near to it as to bold,
/// and GPUI takes the first of the two.
const MEDIUM_FONT: &str = "NotoSans-Medium.ttf";

/// The fonts GPUI's SVG renderer asks the assets for, in place of the
/// system's, which a browser has none of: for a diagram's text. They are
/// the page's own regular faces (`FONTS`), which a drawing names by family.
const SVG_FONTS: [(&str, &str); 2] = [
    (
        "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf",
        "NotoSans-Regular.ttf",
    ),
    (
        "fonts/lilex/Lilex-Regular.ttf",
        "JetBrainsMonoNerdFont-Regular.ttf",
    ),
];

pub(crate) use paste::Pasted;

thread_local! {
    /// The page's fonts, by file name, once loaded: before the window
    /// opens, so before any diagram is drawn.
    static LOADED: std::cell::RefCell<std::collections::HashMap<&'static str, Cow<'static, [u8]>>> =
        std::cell::RefCell::default();
}

/// The font GPUI's SVG renderer asks for at `path`, as [`SVG_FONTS`] says;
/// `None` for any other path.
pub(crate) fn svg_font(path: &str) -> Option<Cow<'static, [u8]>> {
    let (_, file) = SVG_FONTS.iter().find(|(asked, _)| *asked == path)?;
    LOADED.with_borrow(|loaded| loaded.get(file).cloned())
}

/// Starts the web build: loads the fonts, then opens the window on the
/// page's canvas, with the server's machine as this machine, which it
/// connects to meanwhile.
pub(crate) fn main() {
    gpui_kit::platform::web_init();
    // For the page's report when rho-ui stops working (`web/index.html`).
    let _ = js_sys::Reflect::set(
        &js_sys::global(),
        &"rhoUiVersion".into(),
        &env!("CARGO_PKG_VERSION").into(),
    );
    let window = web_sys::window().expect("rho-ui runs in a browser window");
    let origin = window.location().origin().expect("the page has an origin");
    // The path, not the presence of a fragment, selects the guest app.
    // A reload without the key must never try to restore an owner session.
    if window.location().pathname().expect("the page has a path") == "/guest" {
        let token = crate::guest::browser::take_token(&window);
        run(FONTS, async move |cx| {
            cx.update(|cx| crate::guest::browser::open(token, cx));
        });
        return;
    }
    let tab = tab::tab(&window);
    let token = token(&window);
    let notifier = Notifier::Page(PageNotifier::new(&token));
    let server = ServerTarget::new(origin, token, env!("CARGO_PKG_VERSION"));
    reload_on_new_token(&window);
    let connecting = begin(Daemon::connect(DaemonTarget::Server(server.clone())));
    let state = begin({
        let server = server.clone();
        async move { shared_state(&server).await }
    });
    let launch = LaunchConfig {
        plain: true,
        tab: Some(tab),
        dir: LaunchDir::Default(None),
        local: Targets {
            daemon: DaemonTarget::Server(server.clone()),
            rho: Some(RhoInstall::Server(server.clone())),
        },
        connecting: Some(connecting),
        remote: {
            let server = server.clone();
            Rc::new(move |remote: &RemoteMachine| remote.server_targets(&server))
        },
        notifier,
    };
    run(FONTS.into_iter().chain([MEDIUM_FONT]), async move |cx| {
        let (db, settings, custom, news) = state.await;
        cx.update(|cx| {
            notifications::init(cx);
            tab::listen(cx);
            mcp_return::init(cx);
            panels::start(server, cx);
            open_app(launch, &db, settings, custom, cx);
            address::listen(cx);
            back::listen(cx);
            files::listen(cx);
            paste::listen(cx);
        });
        follow_others(news, cx).await;
    });
}

/// Begins `load` now, as it needs neither the graphics nor the fonts. The
/// handle gives what it loads, and dropped, as when the graphics fail, ends
/// it.
fn begin<T: 'static>(load: impl Future<Output = T> + 'static) -> RemoteHandle<T> {
    let (load, handle) = load.remote_handle();
    wasm_bindgen_futures::spawn_local(load);
    handle
}

fn run(
    fonts: impl IntoIterator<Item = &'static str> + 'static,
    open: impl AsyncFnOnce(&mut AsyncApp) + 'static,
) {
    gpui_kit::platform::single_threaded_web()
        .with_assets(Assets)
        .run(move |cx| {
            copy::init(cx);
            reduce_motion::init(cx);
            typing::init(cx);
            start_word::init(cx);
            #[cfg(feature = "browser-test")]
            seen::init(cx);
            cx.spawn(async move |cx: &mut AsyncApp| {
                let fonts = load_fonts(fonts).await;
                cx.update(|cx| {
                    if let Err(error) = cx.text_system().add_fonts(fonts) {
                        log::error!("rho-ui: the fonts didn't load: {error}");
                    }
                });
                open(cx).await;
            })
            .detach();
        });
}

/// The desktop app's state database, settings and custom themes on the
/// server's machine; the page writes the first two back, adds themes to the
/// folder, and hears of the settings and themes from then on. If they can't
/// be had, ones in memory, which the page forgets, and it says why.
async fn shared_state(
    server: &ServerTarget,
) -> (
    StateDb,
    Settings,
    CustomThemes,
    mpsc::UnboundedReceiver<SharedNews>,
) {
    let shared = match server.open_state().await {
        Ok(shared) => shared,
        Err(error) => {
            log::error!("rho-ui: {error}; nothing will be remembered");
            let (_, no_news) = mpsc::unbounded();
            return (
                StateDb::in_memory(),
                Settings::unreadable(error.to_string()),
                CustomThemes::Files(Vec::new()),
                no_news,
            );
        }
    };
    let writer = shared.writer.clone();
    let forward = move |sql| {
        writer.write(StateWrite::Sql { sql });
    };
    let db = match StateDb::from_image(&shared.database) {
        Ok(db) => db.forwarding(forward),
        Err(error) => {
            log::error!(
                "rho-ui: the state database didn't load: {error}; nothing will be remembered"
            );
            StateDb::in_memory()
        }
    };
    let writer = shared.writer.clone();
    let folder = shared.themes_folder.map(|path| ServerFolder {
        path: path.into(),
        add: Rc::new(move |text| writer.add_theme(text).boxed_local()),
    });
    let custom = CustomThemes::Server {
        files: shared.themes,
        folder,
    };
    let settings = Settings::shared(shared.settings, shared.writer);
    let done = shared.done;
    wasm_bindgen_futures::spawn_local(async move {
        // The page holds its writer while open, and lets it go if the graphics
        // fail.
        if !done.wait().await {
            log::error!(
                "rho-ui: rho-ui serve refused a new connection; changes from now on aren't saved"
            );
        }
    });
    (db, settings, custom, shared.news)
}

/// How long to wait before looking again whether the dialog has closed.
const DIALOG_LOOK: Duration = Duration::from_millis(500);

/// Shows the settings and the custom themes as other apps change them, and
/// says when the server can't save the page's, for as long as the page is
/// open. The settings leave an open dialog alone until it closes: its boxes
/// hold what is typed, and the theme picker shows a theme that isn't saved.
/// Only the linked machines don't wait ([`Settings::take_linked`]).
/// The themes don't wait, as on the desktop.
async fn follow_others(mut news: mpsc::UnboundedReceiver<SharedNews>, cx: &mut AsyncApp) {
    let mut held: Option<(String, u64)> = None;
    loop {
        let next = if held.is_some() {
            let look = cx.background_executor().timer(DIALOG_LOOK);
            match select(news.next(), std::pin::pin!(look)).await {
                Either::Left((next, _)) => Some(next),
                Either::Right(_) => None,
            }
        } else {
            Some(news.next().await)
        };
        match next {
            Some(None) => return,
            Some(Some(SharedNews::Settings { text, writes })) => held = Some((text, writes)),
            Some(Some(SharedNews::Unsaved(why))) => cx.update(|cx| {
                let mut settings = cx.global::<Settings>().clone();
                settings.unsaved = why.map(Into::into);
                cx.set_global(settings);
            }),
            Some(Some(SharedNews::Refused(why))) => cx.update(|cx| {
                if let Some(window) = cx.windows().into_iter().next() {
                    let _ = window.update(cx, |_, window, cx| {
                        crate::failure::tell("Change not saved", why, window, cx);
                    });
                }
            }),
            Some(Some(SharedNews::Themes(files))) => cx.update(|cx| themes::take_over(files, cx)),
            Some(Some(SharedNews::Panels(listed))) => cx.update(|cx| Panels::take(listed, cx)),
            Some(Some(SharedNews::Garbled(why))) => {
                log::error!("rho-ui: the server said something that doesn't read: {why}");
            }
            None => {}
        }
        cx.update(|cx| {
            if held.is_none() {
                return;
            }
            if dialog_is_open(cx) {
                if let Some((text, _)) = held
                    .as_ref()
                    .filter(|(_, writes)| !cx.global::<Settings>().wrote_since(*writes))
                {
                    Settings::take_linked(text, cx);
                }
                return;
            }
            // Else newer news follows, with what the page wrote.
            held.take()
                .filter(|(_, writes)| !cx.global::<Settings>().wrote_since(*writes))
                .into_iter()
                .for_each(|(text, _)| Settings::take_over(&text, cx));
        });
    }
}

fn dialog_is_open(cx: &mut App) -> bool {
    cx.windows().into_iter().any(|window| {
        window
            .update(cx, |_, window, cx| window.has_active_dialog(cx))
            .unwrap_or(false)
    })
}

/// The key the tab keeps the server's token under.
const TOKEN_KEY: &str = "rho-ui-token";

/// The server's token: from the address's `#token=`, as `rho-ui serve`
/// prints it, which this then keeps for the tab and takes out of the
/// address, so a reload still has it and the address bar doesn't show it;
/// else the one the tab kept. Empty if neither, which the server refuses,
/// and the page says it can't reach the machine.
fn token(window: &web_sys::Window) -> String {
    let storage = window.session_storage().ok().flatten();
    let (token, session) = address::read(window);
    if let Some(token) = token {
        if let Some(storage) = &storage {
            let _ = storage.set_item(TOKEN_KEY, &token);
        }
        address::show(window, session.as_ref());
        return token;
    }
    storage
        .and_then(|storage| storage.get_item(TOKEN_KEY).ok().flatten())
        .unwrap_or_else(|| {
            log::error!("rho-ui: no token: open the URL `rho-ui serve` printed");
            String::new()
        })
}

/// Loads the page again when the address `rho-ui serve` printed is opened
/// in its tab: only the fragment differs, so the browser wouldn't.
/// [`token`] then takes it as on any load.
fn reload_on_new_token(window: &web_sys::Window) {
    let page = window.clone();
    let changed = Closure::<dyn Fn()>::new(move || {
        if address::read(&page).0.is_some() {
            let _ = page.location().reload();
        }
    });
    window.set_onhashchange(Some(changed.as_ref().unchecked_ref()));
    changed.forget(); // It listens for as long as the page is open.
}

/// `files`, asked for at once, each as the server sent it, in their order;
/// one that didn't come is left out, and said in the browser's console.
async fn load_fonts(files: impl IntoIterator<Item = &'static str>) -> Vec<Cow<'static, [u8]>> {
    let loads = files
        .into_iter()
        .map(async |font| (font, fetch(&format!("/fonts/{font}")).await));
    let mut fonts = Vec::new();
    for (font, loaded) in join_all(loads).await {
        match loaded {
            Ok(bytes) => {
                if SVG_FONTS.iter().any(|(_, file)| *file == font) {
                    LOADED.with_borrow_mut(|loaded| loaded.insert(font, Cow::Owned(bytes.clone())));
                }
                fonts.push(Cow::Owned(bytes));
            }
            Err(why) => log::error!("rho-ui: couldn't load the font {font}: {why}"),
        }
    }
    fonts
}

/// The body of `url`, from the page's server.
async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("no browser window")?;
    let response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|error| format!("{error:?}"))?;
    let response: web_sys::Response = response.dyn_into().map_err(|_| "no response".to_owned())?;
    if !response.ok() {
        return Err(format!("HTTP {}", response.status()));
    }
    let body = response
        .array_buffer()
        .map_err(|error| format!("{error:?}"))?;
    let body = JsFuture::from(body)
        .await
        .map_err(|error| format!("{error:?}"))?;
    Ok(Uint8Array::new(&body).to_vec())
}
