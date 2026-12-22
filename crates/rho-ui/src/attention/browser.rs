//! Whether the browser a page is open in lets it send notifications, which
//! Settings → Notifications shows. The permission is the browser's to keep:
//! rho-ui reads it and never saves it.

use std::rc::Rc;

use gpui_kit::{App, Global};

/// What the browser lets this page send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permission {
    /// The browser asks the user once the page does.
    NotAsked,
    Allowed,
    /// The browser refuses without asking, until the user changes that in it.
    Blocked,
    Impossible(Impossible),
}

/// Why no answer of the user's would let this page send any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Impossible {
    /// It came over plain http, from an address other than localhost.
    PlainHttp,
    /// The browser has none for a page, as on iPhones, or takes them only
    /// from a service worker, as Chrome on Android.
    Browser,
}

/// The browser rho-ui runs in; on the desktop there is none.
pub(crate) struct Browser {
    /// What it says now: the user can change it in the browser at any time.
    pub(crate) permission: fn() -> Permission,
    /// Has the browser ask the user. Only a click may call this.
    pub(crate) ask: Rc<dyn Fn(&mut App)>,
}

impl Global for Browser {}
