//! Updating rho-ui itself. A release build looks for a newer release at
//! start and then hourly, and when the user opens the Updates dialog
//! ([`crate::updates`]), which installs it, then restarts into it. [`rho_ui_core::release`] does both; this
//! keeps the offer the views show. In a browser it is the update of the
//! server the page came from ([`server`]).

mod server;

use futures::future::LocalBoxFuture;
#[cfg(not(target_family = "wasm"))]
use futures::FutureExt as _;
#[cfg(test)]
use gpui_kit::SharedString;
#[cfg(not(target_family = "wasm"))]
use gpui_kit::Task;
use gpui_kit::{Context, Entity};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::release::{self, Installation, Replaced};
use rho_ui_core::{
    server::wire::Check, AppOffer, DaemonError, NewerRelease, OfferState, ReleaseChannel,
    ServerTarget,
};

#[cfg(not(target_family = "wasm"))]
use crate::updates;
use crate::{
    machines::{MachineStatus, Machines},
    settings,
};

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

/// Looks up the release a switch of rho-ui would install.
type LookUp = LocalBoxFuture<'static, Result<Option<NewerRelease>, DaemonError>>;

/// rho-ui's own updates.
pub(crate) struct AppUpdate {
    offer: Option<AppOffer>,
    /// The releases that installing this version switches rho-ui to, which
    /// is saved once it is installed.
    switching: Option<(String, ReleaseChannel)>,
    /// The version on disk before the offer's, if an install put it there
    /// since this rho-ui started.
    before: Option<String>,
    /// Whether some machine's Rho refuses this rho-ui as too old.
    refused: bool,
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
    /// How the last check went, or that one is under way.
    check: Check,
    /// Checks now and hourly after; replacing it checks again at once.
    checks: Task<()>,
    /// The install under way, if one is.
    install: Option<Task<()>>,
}

impl AppUpdate {
    /// Starts checking for a newer release in a release build, or follows
    /// the update of `server`, a page's.
    pub(crate) fn new(server: Option<ServerTarget>, cx: &mut Context<'_, Self>) -> Self {
        Self {
            offer: None,
            switching: None,
            before: None,
            refused: false,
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
        let installer = Installer::Release(installation()?);
        Some(Updater {
            check: Check::Pending,
            checks: installer.start_checks(cx),
            installer,
            install: None,
        })
    }

    /// Checks for a newer release now, unless a check is under way, or the
    /// one on offer is installed or installing, which no check replaces.
    pub(crate) fn check_now(&mut self, cx: &mut Context<'_, Self>) {
        if !self.offer.as_ref().is_none_or(AppOffer::installable) {
            return;
        }
        match &mut self.source {
            Source::Never => {}
            #[cfg(not(target_family = "wasm"))]
            Source::Here(updater) => {
                if updater.check != Check::Pending {
                    updater.check = Check::Pending;
                    updater.checks = updater.installer.start_checks(cx);
                }
            }
            Source::Server(server) => server.check_now(),
        }
        cx.notify();
    }

    /// Checks now once the Rho on one of `machines` refuses this rho-ui as
    /// too old: only an update helps then, and the next hourly check may be
    /// far.
    pub(crate) fn check_if_refused(
        &mut self,
        machines: &Entity<Machines>,
        cx: &mut Context<'_, Self>,
    ) {
        let machines = machines.read(cx);
        let refused = machines
            .iter()
            .any(|machine| machines.status(&machine.id) == Some(&MachineStatus::NewerDaemon));
        if refused && !self.refused {
            self.check_now(cx);
        }
        self.refused = refused;
    }

    /// A check started: names the releases it looks at.
    #[cfg(not(target_family = "wasm"))]
    fn checking(&mut self, cx: &mut Context<'_, Self>) -> ReleaseChannel {
        if let Source::Here(updater) = &mut self.source {
            updater.check = Check::Pending;
        }
        cx.notify();
        updates::followed(cx)
    }

    /// Offers what a check of the releases of `channel` `found`, unless
    /// rho-ui went to others meanwhile, or a switch is on offer.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn checked(
        &mut self,
        channel: ReleaseChannel,
        found: Result<Option<NewerRelease>, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Source::Here(updater) = &mut self.source {
            updater.check = found.as_ref().map_or(Check::Failed, |_| Check::Done);
        }
        if let Ok(newer) = found {
            if channel == updates::followed(cx) && self.switching.is_none() {
                AppOffer::check_found(&mut self.offer, newer);
            }
        }
        cx.notify();
    }

    /// Whether rho-ui chooses its releases: not on a page, nor in a build
    /// that doesn't update itself.
    pub(crate) fn can_switch(&self) -> bool {
        match &self.source {
            #[cfg(not(target_family = "wasm"))]
            Source::Here(_) => true,
            Source::Never | Source::Server(_) => false,
        }
    }

    /// The version the offer replaces: this rho-ui's, unless an install put
    /// another on disk.
    pub(crate) fn before(&self) -> &str {
        self.before.as_deref().unwrap_or(env!("CARGO_PKG_VERSION"))
    }

    /// The version on disk, which a restart runs.
    pub(crate) fn installed(&self) -> &str {
        let offer = self.offer.as_ref();
        offer
            .filter(|offer| offer.state == OfferState::Installed)
            .map_or_else(|| self.before(), |offer| &offer.latest)
    }

    /// What switching rho-ui to the releases of `to` would install, if
    /// anything. `None` where it can't switch: a page's server doesn't, nor
    /// does a build that doesn't update itself.
    #[cfg_attr(
        target_family = "wasm",
        expect(unused_variables, reason = "a page never switches rho-ui")
    )]
    pub(crate) fn look_up_switch(&self, to: ReleaseChannel) -> Option<LookUp> {
        match &self.source {
            #[cfg(not(target_family = "wasm"))]
            Source::Here(updater) => {
                let installer = updater.installer.clone();
                let on_disk = self.installed().to_owned();
                Some(async move { installer.switch_to(&on_disk, to).await }.boxed_local())
            }
            Source::Never | Source::Server(_) => None,
        }
    }

    /// Puts `newer` on offer, which installs as a switch to the releases of
    /// `to`.
    pub(crate) fn offer_switch(&mut self, newer: NewerRelease, to: ReleaseChannel) {
        self.before = Some(self.installed().to_owned());
        self.switching = Some((newer.version.clone(), to));
        self.offer = None;
        AppOffer::check_found(&mut self.offer, Some(newer));
    }

    /// Has rho-ui follow the releases of `to`, which have nothing newer to
    /// install. What was on offer, unless it is installed, goes.
    pub(crate) fn follow(&mut self, to: ReleaseChannel, cx: &mut Context<'_, Self>) {
        self.switching = None;
        self.offer.take_if(|offer| offer.installable());
        settings::update(cx, |settings| settings.releases = to);
        cx.notify();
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
        self.pretend_release(release, cx);
    }

    /// Has the next install replace rho-ui `version`: for UI tests.
    #[cfg(test)]
    pub(crate) fn pretend_before(&mut self, version: &str) {
        self.before = Some(version.to_owned());
    }

    /// Updates as a release build does, with nothing newer out: for UI tests.
    #[cfg(test)]
    pub(crate) fn pretend_release(&mut self, release: FakeRelease, cx: &mut Context<'_, Self>) {
        self.source = Source::Here(Updater {
            installer: Installer::Fake(std::rc::Rc::new(release)),
            check: Check::Done,
            checks: Task::ready(()),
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
                if installed.is_ok() {
                    let switched = this.switching.take().filter(|(to, _)| *to == latest);
                    let ended = || {
                        release::ends_beta(this.before(), &latest).then_some(ReleaseChannel::Stable)
                    };
                    if let Some(releases) = switched.map(|(_, to)| to).or_else(ended) {
                        settings::update(cx, |settings| settings.releases = releases);
                    }
                }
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
    /// Checks now and hourly after, and offers what each check finds.
    fn start_checks(&self, cx: &Context<'_, AppUpdate>) -> Task<()> {
        match self {
            Self::Release(_) => cx.spawn(async move |this, cx| {
                let timers = cx.background_executor().clone();
                let app = cx.clone();
                release::watch(
                    env!("CARGO_PKG_VERSION"),
                    || {
                        let mut app = app.clone();
                        this.update(&mut app, AppUpdate::checking)
                            .unwrap_or(ReleaseChannel::Stable)
                    },
                    |wait| timers.timer(wait),
                    |channel, found| {
                        let _ = this.update(cx, |this, cx| this.checked(channel, found, cx));
                    },
                )
                .await;
            }),
            #[cfg(test)]
            Self::Fake(release) => {
                let release = std::rc::Rc::clone(release);
                cx.spawn(async move |this, cx| {
                    let found = release.check().await;
                    let _ = this.update(cx, |this, cx| {
                        let found = found.unwrap_or_else(|| {
                            Ok(this.offer.as_ref().map(|offer| NewerRelease {
                                version: offer.latest.clone(),
                                needs_rho: Ok(offer.needs_rho.clone()),
                            }))
                        });
                        this.checked(updates::followed(cx), found, cx);
                    });
                })
            }
        }
    }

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

    /// What switching from `installed` to the releases of `channel` would
    /// install, if anything.
    async fn switch_to(
        &self,
        installed: &str,
        channel: ReleaseChannel,
    ) -> Result<Option<NewerRelease>, DaemonError> {
        match self {
            Self::Release(_) => release::switch_to(installed, channel).await,
            #[cfg(test)]
            Self::Fake(release) => {
                let version = |version: &str| semver::Version::parse(version).expect("a version");
                let newest = release.switches_to.borrow().clone();
                newest.map(|newest| {
                    newest.filter(|newest| {
                        release::switches(&version(installed), &version(&newest.version), channel)
                    })
                })
            }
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

/// What a check, or looking a switch up, finds.
#[cfg(test)]
pub(crate) type Switches = Result<Option<NewerRelease>, DaemonError>;

/// A release for UI tests: each install ends as the test sends, and
/// restarts are counted instead of done.
#[cfg(test)]
pub(crate) struct FakeRelease {
    /// How each install ends, in order.
    outcomes: std::cell::RefCell<
        Option<futures::channel::mpsc::UnboundedReceiver<Result<(), SharedString>>>,
    >,
    /// What each check finds, in order; what is on offer already, at once,
    /// with none.
    pub(crate) checks:
        std::cell::RefCell<Option<futures::channel::mpsc::UnboundedReceiver<Switches>>>,
    /// How many checks started.
    pub(crate) checked: std::rc::Rc<std::cell::Cell<usize>>,
    /// How many times rho-ui restarted into it.
    pub(crate) restarts: std::rc::Rc<std::cell::Cell<usize>>,
    /// The newest of the releases it switches to.
    pub(crate) switches_to: std::rc::Rc<std::cell::RefCell<Switches>>,
}

#[cfg(test)]
impl FakeRelease {
    /// A release whose installs end as `outcomes` says, one each.
    pub(crate) fn new(
        outcomes: futures::channel::mpsc::UnboundedReceiver<Result<(), SharedString>>,
    ) -> Self {
        Self {
            outcomes: std::cell::RefCell::new(Some(outcomes)),
            checks: std::cell::RefCell::default(),
            checked: std::rc::Rc::default(),
            restarts: std::rc::Rc::default(),
            switches_to: std::rc::Rc::new(std::cell::RefCell::new(Ok(None))),
        }
    }

    async fn check(&self) -> Option<Switches> {
        use futures::StreamExt as _;
        self.checked.set(self.checked.get() + 1);
        let mut checks = self.checks.take()?;
        let found = checks.next().await;
        self.checks.replace(Some(checks));
        found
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
