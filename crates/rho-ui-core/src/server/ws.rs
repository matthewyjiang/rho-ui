//! One WebSocket to `rho-ui serve`, as two halves: what sends bytes, and
//! what receives messages. In a browser it is the browser's own
//! `WebSocket`; elsewhere, tokio-tungstenite on the I/O runtime. Either
//! offers the server's token and the page's version as its subprotocols
//! (`wire::token_protocol`, `wire::version_protocol`).

use futures::future::poll_fn;

pub(crate) use self::imp::{Receive, Send};
use super::{
    wire::{HOST_HEADER, SCHEMA_HEADER},
    ServerTarget,
};
use crate::{connection::CONNECT_TIMEOUT, exec::within};

/// Why a WebSocket didn't open, in words for people.
#[derive(Debug)]
pub(crate) enum Unopened {
    /// The server couldn't be reached: trying again may.
    Away(String),
    /// The server answered, and refused.
    Refused(String),
    /// The server refuses this page for good: what the page is told.
    Page(&'static str),
    /// The server is of another version than the page, and reads the state
    /// databases of this one, if it says ([`SCHEMA_HEADER`]).
    Updated(Option<i32>),
}

impl Unopened {
    /// What an answer with `status` tells the page, if the server refuses it
    /// for good; `header` gives a header of the answer.
    fn page(status: u16, header: impl Fn(&str) -> Option<String>) -> Option<Self> {
        match status {
            403 if header(HOST_HEADER).is_some() => Some(Self::Page(super::CHANGED_HOST)),
            409 => {
                let schema = header(SCHEMA_HEADER);
                Some(Self::Updated(schema.and_then(|schema| schema.parse().ok())))
            }
            _ => None,
        }
    }

    /// Why a browser's WebSocket at `url` didn't open, by the `status` of the
    /// answer to whether the server takes the page, `None` without one, and
    /// its headers. The server refuses a token with 401 alone: a status that
    /// says nothing else here is what a tunnel or proxy in front of it says
    /// while the server is away.
    #[cfg(any(target_family = "wasm", test))]
    fn asked(status: Option<u16>, header: impl Fn(&str) -> Option<String>, url: &str) -> Self {
        match status {
            Some(401) => Self::Refused(format!("the server refused {url}")),
            _ => status
                .and_then(|status| Self::page(status, header))
                .unwrap_or_else(|| Self::Away("the browser couldn't connect".to_owned())),
        }
    }
}

impl std::fmt::Display for Unopened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Away(why) | Self::Refused(why) => why,
            Self::Page(why) => why,
            Self::Updated(_) => super::UPDATED,
        })
    }
}

/// Opens the WebSocket at `url` of `server`, as its page, within
/// [`CONNECT_TIMEOUT`]. Off the browser, call it on the I/O runtime.
///
/// # Errors
///
/// As [`Unopened`] says.
pub(crate) async fn open(url: &str, server: &ServerTarget) -> Result<(Send, Receive), Unopened> {
    within(CONNECT_TIMEOUT, imp::open(url, server))
        .await
        .unwrap_or_else(|_| {
            Err(Unopened::Away(format!(
                "no answer within {} s",
                CONNECT_TIMEOUT.as_secs()
            )))
        })
}

/// A message from the server.
#[derive(Debug)]
pub(crate) enum Frame {
    Binary(Vec<u8>),
    Text(String),
}

impl Send {
    /// Sends `bytes` as one binary message, and waits until it is flushed:
    /// a caller that sends nothing after still gets it to the server.
    ///
    /// # Errors
    ///
    /// Fails once the WebSocket has closed.
    pub(crate) async fn send(&mut self, bytes: Vec<u8>) -> Result<(), Closed> {
        poll_fn(|cx| self.poll_send(cx, &bytes)).await?;
        poll_fn(|cx| self.poll_flush(cx)).await
    }

    /// Closes the WebSocket, as a close frame the server sees; the server
    /// closes its side in turn.
    pub(crate) async fn close(&mut self) {
        let _ = poll_fn(|cx| self.poll_close(cx)).await;
    }
}

impl Receive {
    /// The next message; `None` once the WebSocket has closed.
    pub(crate) async fn recv(&mut self) -> Option<Frame> {
        poll_fn(|cx| self.poll_recv(cx)).await
    }
}

/// The WebSocket closed.
#[derive(Debug)]
pub(crate) struct Closed;

#[cfg(not(target_family = "wasm"))]
mod imp {
    use std::{
        pin::Pin,
        task::{ready, Context, Poll},
    };

    use futures::{
        stream::{SplitSink, SplitStream},
        Sink, SinkExt as _, Stream, StreamExt as _,
    };
    use tokio::net::TcpStream;
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{
            client::IntoClientRequest as _,
            http::{header, HeaderValue},
            Error, Message,
        },
        MaybeTlsStream, WebSocketStream,
    };

    use super::{Closed, Frame, Unopened};
    use crate::server::ServerTarget;

    type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

    pub(crate) struct Send(SplitSink<Socket, Message>);

    pub(crate) struct Receive(SplitStream<Socket>);

    /// Opens the WebSocket at `url` of `server`, with the `Origin` of a page
    /// the server served, which it checks.
    pub(super) async fn open(
        url: &str,
        server: &ServerTarget,
    ) -> Result<(Send, Receive), Unopened> {
        let invalid = |error: &dyn std::fmt::Display| Unopened::Refused(error.to_string());
        let mut request = url.into_client_request().map_err(|error| invalid(&error))?;
        let origin = request
            .uri()
            .authority()
            .map(|authority| format!("http://{authority}"))
            .ok_or_else(|| Unopened::Refused(format!("{url} names no server")))?;
        let headers = request.headers_mut();
        let header = |value: String| HeaderValue::from_str(&value).map_err(|error| invalid(&error));
        headers.insert(header::ORIGIN, header(origin)?);
        headers.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            header(server.protocols().join(", "))?,
        );
        let (socket, _) = connect_async(request).await.map_err(|error| match error {
            Error::Http(ref answer) => {
                let header = |name: &str| {
                    let value = answer.headers().get(name)?;
                    Some(value.to_str().unwrap_or_default().to_owned())
                };
                Unopened::page(answer.status().as_u16(), header)
                    .unwrap_or_else(|| Unopened::Refused(error.to_string()))
            }
            _ => Unopened::Away(error.to_string()),
        })?;
        let (send, receive) = socket.split();
        Ok((Send(send), Receive(receive)))
    }

    impl Send {
        /// Sends `text` as one text message.
        pub(crate) async fn send_text(&mut self, text: &str) -> Result<(), Closed> {
            self.0
                .send(Message::Text(text.into()))
                .await
                .map_err(|_| Closed)
        }

        pub(crate) fn poll_send(
            &mut self,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<Result<(), Closed>> {
            let mut sink = Pin::new(&mut self.0);
            ready!(sink.as_mut().poll_ready(cx)).map_err(|_| Closed)?;
            sink.as_mut()
                .start_send(Message::Binary(bytes.to_vec().into()))
                .map_err(|_| Closed)?;
            // Queued; a flush still under way finishes with the next send
            // or flush, as `AsyncWrite` lets a write leave it to them.
            match sink.poll_flush(cx) {
                Poll::Ready(Err(_)) => Poll::Ready(Err(Closed)),
                _ => Poll::Ready(Ok(())),
            }
        }

        pub(crate) fn poll_flush(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Closed>> {
            Pin::new(&mut self.0).poll_flush(cx).map_err(|_| Closed)
        }

        pub(crate) fn poll_close(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Closed>> {
            Pin::new(&mut self.0).poll_close(cx).map_err(|_| Closed)
        }
    }

    impl Receive {
        pub(crate) fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<Frame>> {
            loop {
                return match ready!(Pin::new(&mut self.0).poll_next(cx)) {
                    Some(Ok(Message::Binary(bytes))) => {
                        Poll::Ready(Some(Frame::Binary(bytes.into())))
                    }
                    Some(Ok(Message::Text(text))) => {
                        Poll::Ready(Some(Frame::Text(text.to_string())))
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => Poll::Ready(None),
                    // Pings and pongs, which tungstenite answers itself.
                    Some(Ok(_)) => continue,
                };
            }
        }
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use std::{
        cell::Cell,
        rc::Rc,
        task::{Context, Poll},
    };

    use futures::{
        channel::{mpsc, oneshot},
        Stream as _,
    };
    use js_sys::{ArrayBuffer, Uint8Array};
    use wasm_bindgen::{closure::Closure, JsCast as _};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        BinaryType, CloseEvent, Event, MessageEvent, RequestCache, RequestInit, WebSocket,
    };

    use super::{Closed, Frame, Unopened};
    use crate::server::{
        wire::{PULSE, VERSION_HEADER},
        ServerTarget,
    };

    /// Sends on the browser's WebSocket, which queues what it can't send
    /// yet, so a send never waits. Dropping it closes the WebSocket.
    pub(crate) struct Send(WebSocket);

    /// What the browser's WebSocket received, in order.
    pub(crate) struct Receive {
        messages: mpsc::UnboundedReceiver<Frame>,
        _hooks: Hooks,
    }

    /// The socket's callbacks, which it calls until they are unhooked:
    /// dropping this unhooks them, as the browser throws when it calls one
    /// Rust has dropped, and the socket may yet close or fail after.
    struct Hooks {
        socket: WebSocket,
        on_message: Closure<dyn FnMut(MessageEvent)>,
        on_close: Closure<dyn FnMut(CloseEvent)>,
        on_open: Closure<dyn FnMut(Event)>,
        on_error: Closure<dyn FnMut(Event)>,
    }

    impl Drop for Hooks {
        fn drop(&mut self) {
            self.socket.set_onmessage(None);
            self.socket.set_onclose(None);
            self.socket.set_onopen(None);
            self.socket.set_onerror(None);
        }
    }

    /// Opens the browser's WebSocket at `url` of `server`. The browser never
    /// says why one failed, so the server is asked over plain HTTP whether
    /// it takes this page.
    pub(super) async fn open(
        url: &str,
        server: &ServerTarget,
    ) -> Result<(Send, Receive), Unopened> {
        if let Some(opened) = dial(url, server).await? {
            return Ok(opened);
        }
        let answer = ask(server).await;
        let status = answer.as_ref().map(web_sys::Response::status);
        let header = |name: &str| answer.as_ref()?.headers().get(name).ok().flatten();
        Err(Unopened::asked(status, header, url))
    }

    /// What `server`, the page's own, answers when asked whether it
    /// takes this page; `None` if it can't be reached.
    async fn ask(server: &ServerTarget) -> Option<web_sys::Response> {
        let headers = js_sys::Object::new();
        let bearer = format!("Bearer {}", server.token);
        let _ = js_sys::Reflect::set(&headers, &"authorization".into(), &bearer.into());
        let version = server.version.as_str().into();
        let _ = js_sys::Reflect::set(&headers, &VERSION_HEADER.into(), &version);
        let request = RequestInit::new();
        // A browser names the page's origin on a POST, not on a HEAD.
        request.set_method("POST");
        request.set_cache(RequestCache::NoStore);
        request.set_headers(&headers);
        let asked = web_sys::window()?.fetch_with_str_and_init(PULSE, &request);
        JsFuture::from(asked).await.ok()?.dyn_into().ok()
    }

    /// One try at the WebSocket at `url`: `None` if it failed.
    ///
    /// # Errors
    ///
    /// The browser won't try, as for a URL it can't read.
    async fn dial(url: &str, server: &ServerTarget) -> Result<Option<(Send, Receive)>, Unopened> {
        let protocols: js_sys::Array = server
            .protocols()
            .iter()
            .map(wasm_bindgen::JsValue::from)
            .collect();
        let socket = WebSocket::new_with_str_sequence(url, &protocols)
            .map_err(|error| Unopened::Refused(format!("{error:?}")))?;
        // Closes it if this is given up before it opens.
        let send = Send(socket.clone());
        socket.set_binary_type(BinaryType::Arraybuffer);
        let (sender, messages) = mpsc::unbounded();
        let received = sender.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            let frame = if let Some(text) = data.as_string() {
                Frame::Text(text)
            } else if let Ok(buffer) = data.dyn_into::<ArrayBuffer>() {
                Frame::Binary(Uint8Array::new(&buffer).to_vec())
            } else {
                return;
            };
            let _ = received.unbounded_send(frame);
        });
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |_: CloseEvent| {
            sender.close_channel();
        });
        let (opened, open) = oneshot::channel::<bool>();
        let opened = Rc::new(Cell::new(Some(opened)));
        let settle = move |ok| {
            let opened = Rc::clone(&opened);
            Closure::<dyn FnMut(Event)>::new(move |_: Event| {
                if let Some(opened) = opened.take() {
                    let _ = opened.send(ok);
                }
            })
        };
        let hooks = Hooks {
            socket: socket.clone(),
            on_message,
            on_close,
            on_open: settle(true),
            on_error: settle(false),
        };
        socket.set_onmessage(Some(hooks.on_message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(hooks.on_close.as_ref().unchecked_ref()));
        socket.set_onopen(Some(hooks.on_open.as_ref().unchecked_ref()));
        socket.set_onerror(Some(hooks.on_error.as_ref().unchecked_ref()));
        if !open.await.unwrap_or(false) {
            return Ok(None);
        }
        Ok(Some((
            send,
            Receive {
                messages,
                _hooks: hooks,
            },
        )))
    }

    impl Send {
        /// Sends `text` as one text message. The browser queues it, so
        /// this is ready at once; off the browser a send waits.
        pub(crate) fn send_text(&mut self, text: &str) -> std::future::Ready<Result<(), Closed>> {
            std::future::ready(self.0.send_with_str(text).map_err(|_| Closed))
        }

        pub(crate) fn poll_send(
            &mut self,
            _: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<Result<(), Closed>> {
            Poll::Ready(self.0.send_with_u8_array(bytes).map_err(|_| Closed))
        }

        #[expect(
            clippy::unused_self,
            reason = "the shape `WsStream` calls off the browser too"
        )]
        pub(crate) fn poll_flush(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
            Poll::Ready(Ok(()))
        }

        pub(crate) fn poll_close(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Closed>> {
            Poll::Ready(self.0.close().map_err(|_| Closed))
        }
    }

    impl Drop for Send {
        fn drop(&mut self) {
            let _ = self.0.close();
        }
    }

    impl Receive {
        pub(crate) fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<Frame>> {
            std::pin::Pin::new(&mut self.messages).poll_next(cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page whose tunnel answers for a server that is away tries again,
    /// rather than say its token is out of date.
    #[test]
    fn only_a_401_refuses_the_token() {
        let asked = |status| Unopened::asked(status, |_| None, "url");
        assert!(matches!(asked(Some(401)), Unopened::Refused(_)));
        for status in [None, Some(200), Some(403), Some(404), Some(405), Some(502)] {
            assert!(matches!(asked(status), Unopened::Away(_)), "{status:?}");
        }
    }
}
