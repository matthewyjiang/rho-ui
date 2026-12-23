//! How this page hears that an MCP sign-in's browser came back: from the
//! tab it came back in, which `rho-ui serve` answered with
//! `serve/oauth_return.html`, over a channel only pages of one origin hear.

use std::rc::{Rc, Weak};

use futures::{channel::mpsc, stream::LocalBoxStream, StreamExt as _};
use gpui_kit::App;
use js_sys::{Object, Reflect};
use rho_ui_core::{server::wire::DEFAULT_PORT, MCP_CALLBACK_PATH};
use wasm_bindgen::{closure::Closure, JsCast as _, JsValue};
use web_sys::{BroadcastChannel, MessageEvent};

use crate::mcp_return::{Device, Lands, ReturnPage, Returned};

/// The channel's name, as `serve/oauth_return.js` has it.
const CHANNEL: &str = "rho-ui-mcp-return";

/// The most a phone's screen measures across its short side, in CSS pixels:
/// the largest phones are about 480 and the smallest tablets about 600.
const PHONE_SIDE: i32 = 540;

pub(super) fn init(cx: &mut App) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let location = window.location();
    let read = |part: Result<String, JsValue>| part.unwrap_or_default();
    let (scheme, host) = (read(location.protocol()), read(location.hostname()));
    let port = read(location.port());
    // rho takes only an IP address with a port named.
    let own = scheme == "http:" && !port.is_empty();
    let (at, lands) = match &*host {
        "127.0.0.1" | "[::1]" if own => (format!("{host}:{port}"), Lands::Here),
        // The server's page still answers there, but as another origin,
        // whose channel this page doesn't hear.
        "localhost" if own => (format!("127.0.0.1:{port}"), Lands::Elsewhere),
        // Most likely nothing answers there, and the tab still shows the
        // address. The server's own default port, so a provider that wants
        // its return registered needs this one alone.
        _ => (format!("127.0.0.1:{DEFAULT_PORT}"), Lands::Elsewhere),
    };
    let short_side = window.screen().ok().and_then(|screen| {
        let (width, height) = (screen.width().ok()?, screen.height().ok()?);
        Some(width.min(height))
    });
    let phone = crate::keys::by_finger() && short_side.is_some_and(|side| side <= PHONE_SIDE);
    cx.set_global(ReturnPage {
        address: format!("http://{at}{MCP_CALLBACK_PATH}"),
        lands,
        device: if phone {
            Device::Phone
        } else {
            Device::Computer
        },
        listen: Rc::new(listen),
    });
}

/// The channel and what hears it, closed once neither the dialog nor an
/// answer needs it.
struct Channel {
    channel: BroadcastChannel,
    _on_message: Closure<dyn Fn(MessageEvent)>,
}

impl Channel {
    /// Sends each address a tab hands over to `sender`.
    fn open(sender: mpsc::UnboundedSender<Returned>) -> Option<Rc<Self>> {
        let channel = BroadcastChannel::new(CHANNEL).ok()?;
        Some(Rc::new_cyclic(|this: &Weak<Self>| {
            let this = Weak::clone(this);
            let on_message = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
                let returned = Reflect::get(&event.data(), &"returned".into());
                let address = returned.ok().and_then(|it| it.as_string());
                let (Some(address), Some(this)) = (address, this.upgrade()) else {
                    return;
                };
                let taken = {
                    let address = address.clone();
                    Box::new(move || this.say_taken(&address))
                };
                let _ = sender.unbounded_send(Returned { address, taken });
            });
            channel.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            Self {
                channel,
                _on_message: on_message,
            }
        }))
    }

    /// Tells the tab that handed `address` over that the daemon has it.
    fn say_taken(&self, address: &str) {
        let answer = Object::new();
        let _ = Reflect::set(&answer, &"taken".into(), &address.into());
        let _ = self.channel.post_message(&answer);
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.channel.set_onmessage(None);
        self.channel.close();
    }
}

/// Hears each address a tab hands over, until dropped. In a browser with no
/// such channel it hears none, and the address can still be pasted.
fn listen() -> LocalBoxStream<'static, Returned> {
    let (sender, arrived) = mpsc::unbounded();
    let channel = Channel::open(sender);
    arrived
        .map(move |returned| {
            // Closed with the stream, which keeps it.
            let _open = &channel;
            returned
        })
        .boxed_local()
}
