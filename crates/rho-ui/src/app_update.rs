//! Updating rho-ui itself. A release build looks for a newer release at
//! start and then every [`CHECK_EVERY`]; the Updates dialog
//! ([`crate::updates`]) installs it, then restarts into it. Installing runs
//! the release's own install script ([`rho_ui_core::release`]).

#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
use gpui_kit::Task;
use gpui_kit::{Context, SharedString};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::release::{self, Installation};

/// How long a release build waits between checks. Each is one request to
/// github.com, not its API, and a second, for the Rho it needs, to
/// raw.githubusercontent.com when a newer release is out. Releases come
/// days apart.
#[cfg(not(target_family = "wasm"))]
const CHECK_EVERY: Duration = Duration::from_hours(1);

/// Whether this build updates itself: only the release builds, which
/// `.github/workflows/release.yml` makes with `RHO_UI_RELEASE` set, and
/// which the install scripts put where an update puts the next one. A
/// build from source never replaces itself with a release.
#[cfg(not(target_family = "wasm"))]
const UPDATES: bool = option_env!("RHO_UI_RELEASE").is_some();

/// A newer rho-ui, and how installing it is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppOffer {
    /// The release.
    pub(crate) latest: SharedString,
    /// The Rho it needs, when it says (the `needs-rho` file at its tag).
    pub(crate) needs_rho: Option<semver::Version>,
    pub(crate) state: OfferState,
}

/// How installing an [`AppOffer`] is going.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    target_family = "wasm",
    expect(dead_code, reason = "a page in a browser never updates itself")
)]
pub(crate) enum OfferState {
    /// It's out: install it.
    Available,
    /// It's installing.
    Installing,
    /// Installing it failed: try again. Why, in the script's words.
    Failed { why: SharedString },
    /// It's installed: restart into it.
    Installed,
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
    /// Every [`CHECK_EVERY`], for as long as rho-ui runs.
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
    /// scripts put it in place. Says why not on stderr, where a launch from
    /// a terminal shows it.
    #[cfg(not(target_family = "wasm"))]
    #[expect(clippy::print_stderr, reason = "the desktop app has no log")]
    fn updater(cx: &mut Context<'_, Self>) -> Option<Updater> {
        if !UPDATES {
            return None;
        }
        // Without symlinks, as macOS's `rho-ui` on PATH is one.
        let exe = std::env::current_exe().and_then(|exe| rho_ui_core::platform::canonicalize(&exe));
        let Some(installation) = exe.as_deref().ok().and_then(Installation::of) else {
            eprintln!(
                "rho-ui: not updating itself: {exe:?} isn't laid out as the install scripts lay it out"
            );
            return None;
        };
        Some(Updater {
            installer: Installer::Release(installation),
            _checks: Self::check(cx),
            install: None,
        })
    }

    /// Checks now and every [`CHECK_EVERY`] after. A newer release replaces
    /// an offer to install an older one, or one that failed to, with the
    /// Rho it needs; a failed check, as when GitHub is out of reach, leaves
    /// the offer as it was, and says why on stderr. When only the Rho it
    /// needs can't be read, the offer keeps what it knew of that, if it is
    /// of the same release.
    #[cfg(not(target_family = "wasm"))]
    #[expect(clippy::print_stderr, reason = "the desktop app has no log")]
    fn check(cx: &mut Context<'_, Self>) -> Task<()> {
        cx.spawn(async move |this, cx| loop {
            match release::newer_release(env!("CARGO_PKG_VERSION")).await {
                Ok(newer) => {
                    let needs_rho = match &newer {
                        Some(latest) => release::rho_needed(latest).await.inspect_err(|error| {
                            eprintln!("rho-ui: {error}");
                        }),
                        None => Ok(None),
                    };
                    let updated = this.update(cx, |this, cx| {
                        let replaceable = this.offer.as_ref().is_none_or(|offer| {
                            matches!(
                                offer.state,
                                OfferState::Available | OfferState::Failed { .. }
                            )
                        });
                        if replaceable {
                            let known = this
                                .offer
                                .take()
                                .filter(|offer| Some(offer.latest.as_ref()) == newer.as_deref())
                                .and_then(|offer| offer.needs_rho);
                            this.offer = newer.map(|latest| AppOffer {
                                latest: latest.into(),
                                needs_rho: needs_rho.unwrap_or(known),
                                state: OfferState::Available,
                            });
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        break;
                    }
                }
                Err(error) => eprintln!("rho-ui: {error}"),
            }
            cx.background_executor().timer(CHECK_EVERY).await;
        })
    }

    /// Installs the release on offer over this rho-ui; the running one keeps
    /// running until [`Self::restart`].
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn install(&mut self, cx: &mut Context<'_, Self>) {
        let Some(offer) = self.offer.as_mut().filter(|offer| {
            matches!(
                offer.state,
                OfferState::Available | OfferState::Failed { .. }
            )
        }) else {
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
                        Err(why) => OfferState::Failed { why },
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
            latest: latest.to_owned().into(),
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
    async fn install(&self, latest: &str) -> Result<(), SharedString> {
        match self {
            Self::Release(installation) => release::install_release(latest, installation)
                .await
                .map_err(|error| error.to_string().into()),
            #[cfg(test)]
            Self::Fake(release) => release.install().await,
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
