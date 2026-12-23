//! Updating rho-ui itself. A release build looks for a newer release at
//! start and then hourly; the Updates dialog ([`crate::updates`]) installs
//! it, then restarts into it. [`rho_ui_core::release`] does both; this
//! keeps the offer the views show. In a browser it is the update of the
//! server the page came from ([`server`]).

mod server;

use gpui_kit::Context;
#[cfg(test)]
use gpui_kit::SharedString;
#[cfg(not(target_family = "wasm"))]
use gpui_kit::Task;
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{
    release::{self, Installation, Replaced},
    OfferState,
};
use rho_ui_core::{server::wire::Check, AppOffer, ServerTarget};

pub(crate) use self::server::{Loses, Restart, Server};

/// Whether this build updates itself: only the release builds, which
/// `.github/workflows/release.yml` makes with `RHO_UI_RELEASE` set, and
/// which the install scripts put where an update puts the next one. A
/// build from source never replaces itself with a release.
#[cfg(not(target_family = "wasm"))]
pub(crate) const UPDATES: bool = option_env!("RHO_UI_RELEASE").is_some();

/// This rho-ui as the install scripts put it in place, which an update
/// replaces. `None` if they didn't, which it says on stderr, where a launch
/// from a terminal shows it.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn installation() -> Option<Installation> {
    // Without symlinks, as macOS's `rho-ui` on PATH is one.
    let exe = std::env::current_exe().and_then(|exe| rho_ui_core::platform::canonicalize(&exe));
    let installation = exe.as_deref().ok().and_then(Installation::of);
    if installation.is_none() {
        rho_ui_core::platform::say(format_args!(
            "rho-ui: not updating itself: {exe:?} isn't laid out as the install scripts lay it out"
        ));
    }
    installation
}

/// rho-ui's own updates.
pub(crate) struct AppUpdate {
    offer: Option<AppOffer>,
    source: Source,
}

/// What finds an update and installs it.
enum Source {
    /// Nothing: a build that doesn't update itself, or one the install
    /// scripts didn't put in place.
    Never,
    /// This rho-ui.
    #[cfg(not(target_family = "wasm"))]
    Here(Updater),
    /// The server a page came from, which updates itself for its pages.
    Server(Server),
}

/// What installs an update and restarts into it, and the work on it.
#[cfg(not(target_family = "wasm"))]
struct Updater {
    installer: Installer,
    /// How the last check went.
    check: Check,
    /// Hourly, for as long as rho-ui runs.
    _checks: Task<()>,
    /// The install under way, if one is.
    install: Option<Task<()>>,
}

impl AppUpdate {
    /// Starts checking for a newer release in a release build, or follows
    /// the update of `server`, a page's.
    pub(crate) fn new(server: Option<ServerTarget>, cx: &mut Context<'_, Self>) -> Self {
        Self {
            offer: None,
            source: match server {
                Some(server) => Source::Server(Server::follow(server, cx)),
                #[cfg(not(target_family = "wasm"))]
                None => Self::updater(cx).map_or(Source::Never, Source::Here),
                #[cfg(target_family = "wasm")]
                None => Source::Never,
            },
        }
    }

    /// What to offer, if anything.
    pub(crate) fn offer(&self) -> Option<&AppOffer> {
        self.offer.as_ref()
    }

    /// How the last check for a newer release went, the server's on a page.
    pub(crate) fn check(&self) -> Check {
        match &self.source {
            Source::Never => Check::Never,
            #[cfg(not(target_family = "wasm"))]
            Source::Here(updater) => updater.check,
            Source::Server(server) => server.check(),
        }
    }

    /// Starts the checks, if this build updates itself and the install
    /// scripts put it in place.
    #[cfg(not(target_family = "wasm"))]
    fn updater(cx: &mut Context<'_, Self>) -> Option<Updater> {
        if !UPDATES {
            return None;
        }
        Some(Updater {
            installer: Installer::Release(installation()?),
            check: Check::Pending,
            _checks: Self::start_checks(cx),
            install: None,
        })
    }

    /// Checks now and hourly after, and offers what each check finds.
    #[cfg(not(target_family = "wasm"))]
    fn start_checks(cx: &mut Context<'_, Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let timers = cx.background_executor().clone();
            release::watch(
                env!("CARGO_PKG_VERSION"),
                |wait| timers.timer(wait),
                |found| {
                    let _ = this.update(cx, |this, cx| {
                        if let Source::Here(updater) = &mut this.source {
                            updater.check = found.as_ref().map_or(Check::Failed, |_| Check::Done);
                        }
                        if let Ok(newer) = found {
                            AppOffer::check_found(&mut this.offer, newer);
                        }
                        cx.notify();
                    });
                },
            )
            .await;
        })
    }

    /// Installs the release on offer over this rho-ui, or the server's; the
    /// running one keeps running until [`Self::restart`].
    pub(crate) fn install(&mut self, cx: &mut Context<'_, Self>) {
        let Some(offer) = self.offer.as_mut().filter(|offer| offer.installable()) else {
            return;
        };
        match &mut self.source {
            Source::Never => {}
            #[cfg(not(target_family = "wasm"))]
            Source::Here(updater) => updater.install(offer, cx),
            Source::Server(server) => server.install(offer),
        }
        cx.notify();
    }

    /// Quits, and starts the update installed, as `Installer::restart` says,
    /// or has the server restart into it.
    pub(crate) fn restart(&mut self, cx: &mut Context<'_, Self>) {
        match (&mut self.source, &mut self.offer) {
            #[cfg(not(target_family = "wasm"))]
            (Source::Here(updater), _) => updater.installer.restart(cx),
            (Source::Server(server), Some(offer)) => {
                server.restart_into(offer);
                cx.notify();
            }
            (Source::Never | Source::Server(_), _) => {}
        }
    }

    /// Has the page follow a server whose asks go to `asks`, and which says
    /// what the test hands [`Self::pretend_status`].
    #[cfg(test)]
    pub(crate) fn pretend_server(
        &mut self,
        asks: futures::channel::mpsc::UnboundedSender<rho_ui_core::server::wire::UpdateAsk>,
    ) {
        self.source = Source::Server(Server::new(Task::ready(())));
        self.linked(asks);
    }

    /// What that server says next, or why it says nothing.
    #[cfg(test)]
    pub(crate) fn pretend_status(
        &mut self,
        status: Result<rho_ui_core::server::wire::UpdateStatus, rho_ui_core::server::NoUpdate>,
        cx: &mut Context<'_, Self>,
    ) {
        match status {
            Ok(status) => self.heard(status, cx),
            Err(missed) => self.missed(missed, std::time::Duration::ZERO, cx),
        }
    }

    /// Offers rho-ui `latest`, needing Rho `needs_rho`, as a check in a
    /// release build does, with `release` to install it and to restart:
    /// for UI tests.
    #[cfg(test)]
    pub(crate) fn pretend(
        &mut self,
        latest: &str,
        needs_rho: Option<&str>,
        release: FakeRelease,
        cx: &mut Context<'_, Self>,
    ) {
        self.offer = Some(AppOffer {
            latest: latest.to_owned(),
            needs_rho: needs_rho.map(|needs| semver::Version::parse(needs).expect("a version")),
            state: OfferState::Available,
        });
        self.source = Source::Here(Updater {
            installer: Installer::Fake(std::rc::Rc::new(release)),
            check: Check::Done,
            _checks: Task::ready(()),
            install: None,
        });
        cx.notify();
    }
}

#[cfg(not(target_family = "wasm"))]
impl Updater {
    /// Installs `offer` over this rho-ui.
    fn install(&mut self, offer: &mut AppOffer, cx: &Context<'_, AppUpdate>) {
        let source = self.installer.clone();
        let latest = offer.latest.clone();
        offer.state = OfferState::Installing;
        self.install = Some(cx.spawn(async move |this, cx| {
            let installed = source.install(&latest).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(offer) = &mut this.offer {
                    offer.state = match installed {
                        Ok(()) => OfferState::Installed,
                        Err(why) => OfferState::Failed { why, command: None },
                    };
                }
                cx.notify();
            });
        }));
    }
}

/// What installs a release and restarts into it.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
enum Installer {
    /// The install scripts' layout, found at start: on Linux, once an
    /// update renames the new program over the old, the running one's
    /// path names a deleted file.
    Release(Installation),
    /// A UI test's.
    #[cfg(test)]
    Fake(std::rc::Rc<FakeRelease>),
}

#[cfg(not(target_family = "wasm"))]
impl Installer {
    /// Installs release `latest`; why not, in the script's words.
    async fn install(&self, latest: &str) -> Result<(), String> {
        match self {
            Self::Release(installation) => release::install_release(latest, installation)
                .await
                .map(Replaced::accept)
                .map_err(|error| error.to_string()),
            #[cfg(test)]
            Self::Fake(release) => release.install().await.map_err(|why| why.to_string()),
        }
    }

    /// Quits, and starts the program installed with the arguments this one
    /// started with. On Unix it starts in this one's folder and
    /// environment, so relative arguments and `RHO_HOME` mean what they
    /// did; GPUI's own restart would reopen a macOS app as the Finder
    /// does, without them. On Windows, GPUI's restart does, with the
    /// arguments from `main`.
    #[cfg_attr(
        unix,
        expect(clippy::print_stderr, reason = "the desktop app has no log")
    )]
    fn restart(&self, cx: &mut gpui_kit::App) {
        match self {
            #[cfg(unix)]
            Self::Release(installation) => {
                match release::relaunch(installation, std::env::args_os().skip(1)) {
                    Ok(()) => cx.quit(),
                    Err(error) => eprintln!("rho-ui: couldn't restart into the update: {error}"),
                }
            }
            #[cfg(windows)]
            Self::Release(installation) => {
                cx.set_restart_path(installation.exe().to_path_buf());
                cx.restart();
            }
            #[cfg(test)]
            Self::Fake(release) => release.restarts.set(release.restarts.get() + 1),
        }
    }
}

/// A release for UI tests: each install ends as the test sends, and
/// restarts are counted instead of done.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct FakeRelease {
    /// How each install ends, in order.
    outcomes: std::cell::RefCell<
        Option<futures::channel::mpsc::UnboundedReceiver<Result<(), SharedString>>>,
    >,
    /// How many times rho-ui restarted into it.
    pub(crate) restarts: std::rc::Rc<std::cell::Cell<usize>>,
}

#[cfg(test)]
impl FakeRelease {
    /// A release whose installs end as `outcomes` says, one each.
    pub(crate) fn new(
        outcomes: futures::channel::mpsc::UnboundedReceiver<Result<(), SharedString>>,
    ) -> Self {
        Self {
            outcomes: std::cell::RefCell::new(Some(outcomes)),
            restarts: std::rc::Rc::default(),
        }
    }

    async fn install(&self) -> Result<(), SharedString> {
        use futures::StreamExt as _;
        let mut outcomes = self.outcomes.take().expect("one install at a time");
        let outcome = outcomes
            .next()
            .await
            .unwrap_or_else(|| Err("the test ended".into()));
        self.outcomes.replace(Some(outcomes));
        outcome
    }
}
