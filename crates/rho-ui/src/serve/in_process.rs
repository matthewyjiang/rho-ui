//! `rho-ui serve` in a test's own process, for the app in a headless window
//! to reach as a page does. A test cuts it off, as a network that goes does.

use std::{
    io,
    net::{Shutdown, SocketAddr},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::serve::Listener;
use rho_ui_core::ServerTarget;
use tokio::net::{TcpListener, TcpStream};

use super::{
    auth::{Entry, Token},
    files::Web,
    router,
    update::Updates,
};

/// A server that stops with the test. Its scripts run as this process's
/// user, in their login shell.
pub(crate) struct InProcess {
    address: SocketAddr,
    token: Arc<Token>,
    way: Way,
    _runtime: tokio::runtime::Runtime,
    _page: tempfile::TempDir,
}

/// The way to the server, which a test cuts.
#[derive(Clone, Default)]
struct Way(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    cut: bool,
    /// How many connections it turned away.
    turned_away: usize,
    /// Each connection made, to end when it is cut.
    open: Vec<std::net::TcpStream>,
}

impl Way {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().expect("never held across a panic")
    }

    /// Takes `stream`, unless the way is cut.
    fn take(&self, stream: TcpStream) -> io::Result<Option<TcpStream>> {
        let mut state = self.state();
        if state.cut {
            state.turned_away += 1;
            return Ok(None);
        }
        let stream = stream.into_std()?;
        state.open.push(stream.try_clone()?);
        TcpStream::from_std(stream).map(Some)
    }
}

/// Listens on the server's address, the way to it cut or not, so no other
/// program takes the port meanwhile.
struct Listening {
    listener: TcpListener,
    way: Way,
}

impl Listener for Listening {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            if let Ok((stream, from)) = self.listener.accept().await {
                if let Ok(Some(stream)) = self.way.take(stream) {
                    return (stream, from);
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

impl InProcess {
    pub(crate) fn start() -> Self {
        let page = tempfile::tempdir().expect("a folder");
        std::fs::write(page.path().join("index.html"), "").expect("a page");
        let web = Web::dir(page.path().to_owned()).expect("a web build");
        let token = Arc::new(Token::new());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let listener = runtime
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("a free port");
        let address = listener.local_addr().expect("its address");
        let way = Way::default();
        let listening = Listening {
            listener,
            way: way.clone(),
        };
        let shared = Err("the test shares no state".to_owned());
        let version = env!("CARGO_PKG_VERSION").to_owned();
        let entry = Entry {
            token: Arc::clone(&token),
            version,
        };
        let (updates, _) = Updates::start(None, None);
        let routes = router(entry, web, shared, updates);
        runtime.spawn(async move { axum::serve(listening, routes).await });
        Self {
            address,
            token,
            way,
            _runtime: runtime,
            _page: page,
        }
    }

    /// Its machine, whose `rho` is the program at `rho`.
    pub(crate) fn target(&self, rho: &Path) -> ServerTarget {
        let address = format!("http://{}", self.address);
        ServerTarget::new(address, self.token.as_str(), env!("CARGO_PKG_VERSION"))
            .with_rho(rho.display().to_string())
    }

    /// Ends every connection, and turns new ones away until
    /// [`Self::reconnect`].
    pub(crate) fn cut_off(&self) {
        let mut state = self.way.state();
        state.cut = true;
        for stream in state.open.drain(..) {
            // It may have ended already.
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub(crate) fn reconnect(&self) {
        self.way.state().cut = false;
    }

    /// How many connections it turned away while cut off.
    pub(crate) fn turned_away(&self) -> usize {
        self.way.state().turned_away
    }
}
