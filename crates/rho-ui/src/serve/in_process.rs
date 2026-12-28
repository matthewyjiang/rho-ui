//! `rho-ui serve` in a test's own process, for a page or the app in a
//! headless window to reach, with folders of its own and a keychain in
//! memory. It knows no Rho of this machine's: a page reaches the one of the
//! `rho` its test gives. A test cuts it off, as a network that goes does.

use std::{
    io,
    net::{Shutdown, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::serve::Listener;
use rho_ui_core::{Keychain, ServerTarget};
use tokio::{
    io::{join, Join},
    net::{
        tcp::{OwnedReadHalf, OwnedWriteHalf},
        TcpListener, TcpStream,
    },
};

use super::{
    auth::{Entry, Token},
    files::Web,
    router, state,
    update::{Count, Updates},
};

/// The version its pages must be of.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A server that stops with the test. Its scripts run as this process's
/// user, in their login shell.
pub(crate) struct InProcess {
    /// The server, as its page reaches it.
    pub(crate) target: ServerTarget,
    origin: String,
    pub(crate) keychain: Keychain,
    /// Its settings file.
    pub(crate) settings: PathBuf,
    /// What its restart waits for.
    pub(super) scripts: Count,
    way: Way,
    _runtime: tokio::runtime::Runtime,
    _folder: tempfile::TempDir,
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
    /// Halves, as the write half's end tells the page that the server closed
    /// it, though the way holds the connection too.
    type Io = Join<OwnedReadHalf, OwnedWriteHalf>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, SocketAddr) {
        loop {
            if let Ok((stream, from)) = self.listener.accept().await {
                if let Ok(Some(stream)) = self.way.take(stream) {
                    let (read, write) = stream.into_split();
                    return (join(read, write), from);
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
        Self::on(None)
    }

    /// Another server of the same user, as another process: with the settings
    /// and the keychain this one has.
    pub(crate) fn beside(&self) -> Self {
        Self::on(Some((
            self.settings.clone(),
            self.keychain.in_another_process(),
        )))
    }

    fn on(others: Option<(PathBuf, Keychain)>) -> Self {
        let folder = tempfile::tempdir().expect("a folder for the server");
        std::fs::write(folder.path().join("index.html"), "").expect("a page");
        let web = Web::dir(folder.path().to_owned()).expect("a web build");
        let own = || (folder.path().join("settings"), Keychain::memory());
        let (settings, keychain) = others.unwrap_or_else(own);
        let shared = state::Shared::at(
            &folder.path().join("state.sqlite3"),
            Some(settings.clone()),
            Arc::default(),
        );
        let token = Arc::new(Token::new());
        let entry = Entry {
            token: Arc::clone(&token),
            version: VERSION.to_owned(),
        };
        let (updates, _never) = Updates::start(None, None);
        let scripts = updates.scripts.clone();
        let runtime = super::runtime();
        let listener = runtime
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("a free port");
        let origin = format!("http://{}", listener.local_addr().expect("its address"));
        let way = Way::default();
        let listening = Listening {
            listener,
            way: way.clone(),
        };
        let kept = keychain.clone();
        runtime.spawn(async move {
            // The router starts tasks of its own.
            let routes = router(entry, web, shared, updates, kept, None);
            axum::serve(listening, routes).await
        });
        Self {
            target: ServerTarget::new(origin.as_str(), token.as_str(), VERSION)
                .with_rho("/nonexistent/rho"),
            origin,
            keychain,
            settings,
            scripts,
            way,
            _runtime: runtime,
            _folder: folder,
        }
    }

    /// The server, as a page that holds `key` for its key reaches it.
    pub(crate) fn as_held_by(&self, key: &str) -> ServerTarget {
        ServerTarget::new(self.origin.as_str(), key, VERSION)
    }

    /// How many scripts and acts its restart waits for.
    pub(crate) fn running(&self) -> usize {
        self.scripts.now()
    }

    /// What its settings file says now.
    pub(crate) fn text(&self) -> String {
        std::fs::read_to_string(&self.settings).unwrap_or_default()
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
