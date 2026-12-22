//! Updating rho-ui itself. A release build looks for a newer release at
//! start and then hourly; the Updates dialog ([`crate::updates`]) installs
//! it, then restarts into it. [`rho_ui_core::release`] does both; this
//! keeps the offer the views show.

use gpui_kit::Context;
#[cfg(test)]
use gpui_kit::SharedString;
#[cfg(not(target_family = "wasm"))]
use gpui_kit::Task;
use rho_ui_core::AppOffer;
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::{
    release::{self, Installation, Replaced},
    OfferState,
};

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
    /// `None` in a build that doesn't update itself, or one the install
    /// scripts didn't put in place.
    #[cfg(not(target_family = "wasm"))]
    updater: Option<Updater>,
}

/// What installs an update and restarts into it, and the work on it.
#[cfg(not(target_family = "wasm"))]
struct Updater {
    installer: Installer,
    /// Hourly, for as long as rho-ui runs.
    _checks: Task<()>,
    /// The install under way, if one is.
    install: Option<Task<()>>,
}

impl AppUpdate {
    /// Starts checking for a newer release in a release build.
    pub(crate) fn new(cx: &mut Context<'_, Self>) -> Self {
        #[cfg(target_family = "wasm")]
        let _ = cx;
        Self {
            offer: None,
            #[cfg(not(target_family = "wasm"))]
            updater: Self::updater(cx),
        }
    }

    /// What to offer, if anything.
    pub(crate) fn offer(&self) -> Option<&AppOffer> {
        self.offer.as_ref()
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
            _checks: Self::check(cx),
            install: None,
        })
    }

    /// Checks now and hourly after, and offers what each check finds.
    #[cfg(not(target_family = "wasm"))]
    fn check(cx: &mut Context<'_, Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let timers = cx.background_executor().clone();
            release::watch(
                env!("CARGO_PKG_VERSION"),
                |wait| timers.timer(wait),
                |found| {
                    let Ok(newer) = found else { return };
                    let _ = this.update(cx, |this, cx| {
                        if AppOffer::check_found(&mut this.offer, newer) {
                            cx.notify();
                        }
                    });
                },
            )
            .await;
        })
    }

    /// Installs the release on offer over this rho-ui; the running one keeps
    /// running until [`Self::restart`].
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn install(&mut self, cx: &mut Context<'_, Self>) {
        let Some(offer) = self.offer.as_mut().filter(|offer| offer.installable()) else {
            return;
        };
        let Some(updater) = self.updater.as_mut() else {
            return;
        };
        let source = updater.installer.clone();
        let latest = offer.latest.clone();
        offer.state = OfferState::Installing;
        cx.notify();
        updater.install = Some(cx.spawn(async move |this, cx| {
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

    /// Quits, and starts the update installed, as `Installer::restart` says.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn restart(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(updater) = &self.updater {
            updater.installer.restart(cx);
        }
    }

    /// A page in a browser never updates itself.
    #[cfg(target_family = "wasm")]
    #[expect(
        clippy::unused_self,
        reason = "the views call the desktop's, which uses it"
    )]
    pub(crate) fn install(&mut self, _: &mut Context<'_, Self>) {}

    /// A page in a browser never updates itself.
    #[cfg(target_family = "wasm")]
    #[expect(
        clippy::unused_self,
        reason = "the views call the desktop's, which uses it"
    )]
    pub(crate) fn restart(&mut self, _: &mut Context<'_, Self>) {}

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
        self.updater = Some(Updater {
            installer: Installer::Fake(std::rc::Rc::new(release)),
            _checks: Task::ready(()),
            install: None,
        });
        cx.notify();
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
