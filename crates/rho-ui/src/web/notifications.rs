//! Posts the page's notifications through the browser, as GPUI's web
//! platform posts none. What they say, and when, `attention.rs` decides, as
//! on the desktop.
//!
//! Every page of one server hears the same news, so only one of them posts:
//! the one the user was last in ([`Turn`]).

use std::{
    cell::{Cell, RefCell},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    rc::Rc,
};

use gpui_kit::{App, SystemNotification};
use js_sys::{Function, Object, Promise, Reflect};
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast as _, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{Event, Notification, NotificationOptions, NotificationPermission};

use crate::attention::browser::{Browser, Impossible, Permission};

#[wasm_bindgen]
extern "C" {
    /// The browser's Web Locks, which web-sys has only as an unstable API.
    #[derive(Clone)]
    type LockManager;

    #[wasm_bindgen(thread_local_v2, js_namespace = navigator, js_name = locks)]
    static LOCKS: Option<LockManager>;

    #[wasm_bindgen(method)]
    fn request(
        this: &LockManager,
        name: &str,
        options: &Object,
        granted: &Function,
    ) -> Promise<JsValue>;
}

type Listener = Closure<dyn Fn(Event)>;

/// Posts this page's notifications.
#[derive(Clone, Debug)]
pub(crate) struct PageNotifier(Rc<Page>);

#[derive(Debug)]
struct Page {
    turn: Rc<Turn>,
    /// Answers a click on any of them.
    clicked: RefCell<Option<Listener>>,
}

impl PageNotifier {
    /// For a page of the server whose token is `token`.
    pub(crate) fn new(token: &str) -> Self {
        Self(Rc::new(Page {
            turn: Turn::follow(token),
            clicked: RefCell::default(),
        }))
    }

    /// Posts `notification`, if the browser lets this page and no other
    /// page of the server is the one to.
    pub(crate) fn post(&self, notification: &SystemNotification) {
        if self.0.turn.held.get().is_none() || permission() != Permission::Allowed {
            return;
        }
        let options = NotificationOptions::new();
        options.set_body(&notification.body);
        // One about the same session takes the place of the last, and
        // alerts again.
        options.set_tag(&notification.tag);
        options.set_renotify(true);
        match Notification::new_with_options(&notification.title, &options) {
            Ok(posted) => {
                let clicked = self.0.clicked.borrow();
                posted.set_onclick(
                    clicked
                        .as_ref()
                        .map(|clicked| clicked.as_ref().unchecked_ref()),
                );
            }
            Err(error) => {
                log::error!("rho-ui: the browser took no notification: {error:?}");
                TAKES_THEM.set(Some(false));
            }
        }
    }

    /// Has `clicked` answer a click on one, by its tag, with this page in
    /// front.
    pub(crate) fn on_click(&self, clicked: impl Fn(&str, &mut App) + 'static, cx: &App) {
        let cx = cx.to_async();
        let answer = move |event: Event| {
            let Some(posted) = event
                .target()
                .and_then(|target| target.dyn_into::<Notification>().ok())
            else {
                return;
            };
            if let Some(window) = web_sys::window() {
                let _ = window.focus();
            }
            posted.close();
            if let Some(tag) = posted.tag() {
                cx.update(|cx| clicked(&tag, cx));
            }
        };
        *self.0.clicked.borrow_mut() = Some(Closure::new(answer));
    }
}

/// Lets Settings show what the browser allows, and ask it.
pub(super) fn init(cx: &mut App) {
    cx.set_global(Browser {
        permission,
        ask: Rc::new(|cx| {
            let Ok(asked) = Notification::request_permission() else {
                return;
            };
            cx.spawn(async move |cx| {
                let _ = JsFuture::from(asked).await;
                cx.update(App::refresh_windows);
            })
            .detach();
        }),
    });
    if !matches!(permission(), Permission::Impossible(_)) {
        follow_permission(cx);
    }
}

/// Draws the page again when the user changes the permission in the
/// browser.
fn follow_permission(cx: &App) {
    let Some(permissions) =
        web_sys::window().and_then(|window| window.navigator().permissions().ok())
    else {
        return;
    };
    let query = Object::new();
    let _ = Reflect::set(&query, &"name".into(), &"notifications".into());
    // Safari before 16 has no such query; Settings then shows the change
    // when it is next drawn.
    let Ok(status) = permissions.query(&query) else {
        return;
    };
    cx.spawn(async move |cx| {
        let Some(status) = JsFuture::from(status)
            .await
            .ok()
            .and_then(|status| status.dyn_into::<web_sys::PermissionStatus>().ok())
        else {
            return;
        };
        let cx = cx.clone();
        let changed = Closure::<dyn Fn()>::new(move || cx.update(App::refresh_windows));
        status.set_onchange(Some(changed.as_ref().unchecked_ref()));
        changed.forget(); // It listens for as long as the page is open.
    })
    .detach();
}

thread_local! {
    /// Whether the browser takes a notification from a page at all, once
    /// known.
    static TAKES_THEM: Cell<Option<bool>> = const { Cell::new(None) };
}

fn permission() -> Permission {
    let secure = web_sys::window().is_some_and(|window| window.is_secure_context());
    if !secure {
        return Permission::Impossible(Impossible::PlainHttp);
    }
    if !Reflect::has(&js_sys::global(), &"Notification".into()).unwrap_or(false) {
        return Permission::Impossible(Impossible::Browser);
    }
    let permission = Notification::permission();
    if !takes_them(permission) {
        return Permission::Impossible(Impossible::Browser);
    }
    match permission {
        NotificationPermission::Granted => Permission::Allowed,
        NotificationPermission::Denied => Permission::Blocked,
        _ => Permission::NotAsked,
    }
}

/// Whether the browser takes a notification from a page. Chrome on Android
/// has the constructor, and says only when called that it is a service
/// worker's. Without the permission a call shows nothing and asks nothing,
/// so that is when to try it; with it, [`PageNotifier::post`] finds out.
fn takes_them(permission: NotificationPermission) -> bool {
    TAKES_THEM.get().unwrap_or_else(|| {
        if permission == NotificationPermission::Granted {
            return true;
        }
        let takes = Notification::new("Rho").is_ok();
        TAKES_THEM.set(Some(takes));
        takes
    })
}

/// Whose turn it is to post, among the server's pages open in this browser:
/// the page that holds a Web Lock. A page takes it from the others when the
/// user comes to it, so while they are in any, that one holds it and, being
/// in front, posts nothing. When the page that holds it closes, or the
/// browser discards it, the lock goes to one that waits for it.
#[derive(Debug)]
struct Turn {
    lock: String,
    /// The request that holds the lock, if this page does.
    held: Cell<Option<u32>>,
    /// A request of this page's waits for the lock.
    waits: Cell<bool>,
    requests: Cell<u32>,
}

/// How a page asks for the lock.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// After the pages that have it or asked before.
    Wait,
    /// Now, from whichever page has it.
    Take,
}

impl Turn {
    fn follow(token: &str) -> Rc<Self> {
        // A page of a server since restarted hears nothing, so it is no
        // rival of the new one's pages. Hashed, to keep the token out of
        // the lock's name.
        let mut server = DefaultHasher::new();
        token.hash(&mut server);
        let turn = Rc::new(Self {
            lock: format!("rho-ui-notifications-{:016x}", server.finish()),
            held: Cell::new(None),
            waits: Cell::new(false),
            requests: Cell::new(0),
        });
        let Some(window) = web_sys::window() else {
            return turn;
        };
        let in_front = window
            .document()
            .is_some_and(|document| document.has_focus().unwrap_or(false));
        turn.ask(if in_front { Ask::Take } else { Ask::Wait });
        let focused = Closure::<dyn Fn()>::new({
            let turn = Rc::clone(&turn);
            move || {
                if turn.held.get().is_none() {
                    turn.ask(Ask::Take);
                }
            }
        });
        let _ = window.add_event_listener_with_callback("focus", focused.as_ref().unchecked_ref());
        focused.forget(); // It listens for as long as the page is open.
        turn
    }

    fn ask(self: &Rc<Self>, ask: Ask) {
        let request = self.requests.get();
        self.requests.set(request + 1);
        let Some(locks) = LOCKS.with(Clone::clone) else {
            // Each page posts, and the browser shows one per tag.
            self.held.set(Some(request));
            return;
        };
        if ask == Ask::Wait && self.waits.replace(true) {
            return;
        }
        let was_granted = Rc::new(Cell::new(false));
        let granted = Closure::<dyn Fn() -> Promise>::new({
            let (turn, was_granted) = (Rc::clone(self), Rc::clone(&was_granted));
            move || {
                was_granted.set(true);
                turn.held.set(Some(request));
                if ask == Ask::Wait {
                    turn.waits.set(false);
                }
                // Never settles, so the page keeps the lock.
                Promise::new(&mut |_, _| {})
            }
        });
        let options = Object::new();
        let _ = Reflect::set(&options, &"steal".into(), &(ask == Ask::Take).into());
        let held = locks.request(&self.lock, &options, granted.as_ref().unchecked_ref());
        let turn = Rc::clone(self);
        spawn_local(async move {
            // Ends only when another page takes the lock, maybe before this
            // one heard it had it, or when the browser refuses it, as where
            // a page may store nothing.
            let ended = JsFuture::from(held).await;
            drop(granted);
            if ask == Ask::Wait && !was_granted.get() {
                turn.waits.set(false);
            }
            if !was_granted.get() && !is_abort(&ended) {
                log::warn!("rho-ui: no lock, so every tab may notify: {ended:?}");
                if turn.held.get().is_none() {
                    turn.held.set(Some(request));
                }
                return;
            }
            if turn.held.get() == Some(request) {
                turn.held.set(None);
            }
            if turn.held.get().is_none() {
                turn.ask(Ask::Wait);
            }
        });
    }
}

/// Whether a request for a lock ended because another took it: the only end
/// the browser names so, as the page never aborts one itself.
fn is_abort(ended: &Result<JsValue, JsValue>) -> bool {
    ended.as_ref().is_err_and(|error| {
        Reflect::get(error, &"name".into()).is_ok_and(|name| name == "AbortError")
    })
}
