//! `wire::UPDATE`: the server's own update, which every page follows and
//! any may ask for. [`Course`] decides what follows what, with no process or
//! clock; [`run`] does what it says. `trial.rs` tries the program installed,
//! and `restart.rs` hands over to it.

use std::{cmp::Ordering, net::TcpListener, sync::Arc, time::Duration};

use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
use rho_ui_core::{
    platform,
    release::{self, ProgramFile},
    server::wire::{Check, Holds, RestartState, UpdateAsk, UpdateStatus},
    AppOffer, DaemonError, NewerRelease, OfferState, ReleaseChannel,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

use crate::updates::switch::followed_by;

use super::{
    auth::Token,
    restart::{self, REPLACED},
    trial::{Failure, Program, Tried},
};

/// How often the server looks whether something else, such as the desktop
/// app, installed another rho-ui in its place; each page that opens has it
/// look too. One look is one `stat`.
const LOOK_EVERY: Duration = Duration::from_mins(1);

/// How long pages may take to keep what they need before a restart. They
/// keep it in memory, so this only stops one that sleeps in its tab.
const READY_LIMIT: Duration = Duration::from_secs(2);

/// How many of something there are now.
#[derive(Clone, Debug, Default)]
pub(super) struct Count(Arc<watch::Sender<usize>>);

impl Count {
    /// Counts one more until the answer is dropped.
    pub(super) fn one(&self) -> Counted {
        self.0.send_modify(|count| *count += 1);
        Counted(Arc::clone(&self.0))
    }

    #[cfg(test)]
    pub(super) fn now(&self) -> usize {
        *self.0.borrow()
    }

    /// Resolves once none is left.
    #[cfg(test)]
    pub(super) async fn none(&self) {
        let mut count = self.0.subscribe();
        count
            .wait_for(|count| *count == 0)
            .await
            .expect("it counts");
    }
}

/// One of a [`Count`].
#[derive(Debug)]
pub(super) struct Counted(Arc<watch::Sender<usize>>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

/// Something that moves the update along.
#[derive(Debug)]
enum Event {
    /// A page asked to check for a newer release now.
    Check,
    /// A check for a newer release started.
    Checking,
    /// A check for a newer release ended.
    Checked(Result<Option<NewerRelease>, DaemonError>),
    /// See whether another rho-ui is installed in this one's place.
    Look,
    /// A newer one is, and serves its page.
    Found(Tried),
    /// This server's own version is, installed again as this file.
    PutBack(ProgramFile),
    /// A page asked to install the release on offer.
    Install,
    /// The install ended, and what it put there passed its trial, so a page
    /// doesn't offer to restart into one that can't.
    Installed(Result<Tried, Failure>),
    /// A page asked to restart, at once or once no script runs.
    Restart { now: bool },
    /// The program installed was tried, to restart into it.
    Tried(Result<Tried, Failure>),
    /// A script that a restart waits for started or ended.
    Scripts,
    /// The pages kept what they need, or took too long. `Err` says why the
    /// program tried can't take over after all.
    PagesReady(Result<(), Failure>),
}

/// What an [`Event`] calls for.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// Check for a newer release.
    Check,
    /// Install this release.
    Install(String),
    /// Try the program installed, for its version alone.
    Look,
    /// Try the program installed, to restart into it.
    Try,
    /// Wait for the pages to be ready for it.
    Ready,
    /// Hand over to it.
    HandOver,
}

/// Where the update stands.
#[derive(Debug)]
struct Course {
    status: UpdateStatus,
    /// Whether the restart under way waits for no script.
    now: bool,
    /// How many scripts run that a restart waits for.
    scripts: usize,
}

impl Course {
    fn follow(&mut self, event: Event) -> Option<Next> {
        match event {
            Event::Check => {
                let ended = matches!(self.status.check, Check::Done | Check::Failed);
                ended.then(|| {
                    self.status.check = Check::Pending;
                    Next::Check
                })
            }
            Event::Checking => {
                self.status.check = Check::Pending;
                None
            }
            Event::Checked(Ok(newer)) => {
                self.status.check = Check::Done;
                AppOffer::check_found(&mut self.status.offer, newer);
                None
            }
            Event::Checked(Err(_)) => {
                self.status.check = Check::Failed;
                None
            }
            Event::Look => self.may_be_replaced().then_some(Next::Look),
            Event::Found(tried) => {
                if self.may_be_replaced() {
                    self.installed(&tried);
                }
                None
            }
            Event::PutBack(_) => {
                if let Some(OfferState::Failed { command, .. }) =
                    self.status.offer.as_mut().map(|offer| &mut offer.state)
                {
                    *command = None;
                }
                None
            }
            Event::Install => {
                let offer = self.status.offer.as_mut()?;
                if !offer.installable() {
                    return None;
                }
                offer.state = OfferState::Installing;
                Some(Next::Install(offer.latest.clone()))
            }
            Event::Installed(ended) => {
                match ended {
                    Ok(tried) => self.installed(&tried),
                    Err(why) => self.failed(why),
                }
                None
            }
            Event::Restart { now } => match self.status.restart {
                RestartState::Idle => {
                    let offer = self.status.offer.as_ref()?;
                    if offer.state != OfferState::Installed {
                        return None;
                    }
                    self.now = now;
                    self.status.restart = RestartState::Trying;
                    Some(Next::Try)
                }
                RestartState::Trying | RestartState::Restarting => {
                    self.now |= now;
                    None
                }
                RestartState::Waiting { .. } => {
                    self.now |= now;
                    self.restart_when_quiet(Next::Ready)
                }
            },
            Event::Tried(tried) => match tried {
                Ok(tried) => {
                    self.installed(&tried);
                    self.restart_when_quiet(Next::Ready)
                }
                Err(why) => {
                    self.failed(why);
                    None
                }
            },
            Event::Scripts => match self.status.restart {
                RestartState::Waiting { .. } => self.restart_when_quiet(Next::Ready),
                _ => None,
            },
            Event::PagesReady(Err(why)) => {
                self.failed(why);
                None
            }
            // A script may have started meanwhile.
            Event::PagesReady(Ok(())) => self.restart_when_quiet(Next::HandOver),
        }
    }

    /// Whether another rho-ui in this one's place would be news: not the
    /// one being installed, or that this server restarts into.
    fn may_be_replaced(&self) -> bool {
        self.status.offer.as_ref().is_none_or(AppOffer::installable)
    }

    /// Offers to restart into `tried`, the program installed.
    fn installed(&mut self, tried: &Tried) {
        let latest = tried.version.to_string();
        let known = self.status.offer.take();
        self.status.offer = Some(AppOffer {
            needs_rho: known
                .filter(|known| known.latest == latest)
                .and_then(|known| known.needs_rho),
            latest,
            state: OfferState::Installed,
        });
        self.status.schema = tried.schema;
    }

    /// Says on the offer that the install or the restart failed.
    fn failed(&mut self, why: Failure) {
        self.status.restart = RestartState::Idle;
        self.status.schema = None;
        if let Some(offer) = &mut self.status.offer {
            offer.state = why.into();
        }
    }

    /// Restarts, with `next`, once no script runs that it waits for.
    fn restart_when_quiet(&mut self, next: Next) -> Option<Next> {
        if self.scripts > 0 && !self.now {
            let scripts = self.scripts;
            self.status.restart = RestartState::Waiting { scripts };
            return None;
        }
        self.status.restart = RestartState::Restarting;
        Some(next)
    }
}

/// What a server hands over to.
#[derive(Debug)]
pub(super) struct Leaving {
    program: Program,
    /// The file it tried.
    tried_file: ProgramFile,
    offer: AppOffer,
}

impl Leaving {
    /// Hands over `listener` and `token` ([`restart::hand_over`]). Returns
    /// only if that failed, with an offer that says why.
    pub(super) fn hand_over(mut self, listener: &TcpListener, token: &Token) -> AppOffer {
        let why = restart::hand_over(&self.program, self.tried_file, listener, token);
        super::say(format_args!("couldn't restart into the update: {why}"));
        self.offer.state = why.into();
        self.offer
    }
}

/// The server's own update, as its endpoints reach it.
#[derive(Clone, Debug)]
pub(super) struct Updates {
    status: Arc<watch::Sender<UpdateStatus>>,
    events: mpsc::UnboundedSender<Event>,
    /// The scripts that run now and that a restart waits for.
    pub(super) scripts: Count,
    /// The pages that a restart waits for.
    pages: Count,
    /// Those with something in [`Holds::unsaved`].
    unsaved: Count,
    /// Those with something in [`Holds::terminal`].
    terminals: Count,
}

impl Updates {
    /// Follows the update of `program` from `offer` on; `None` never checks
    /// for one. The second answer resolves once the server may hand over.
    /// Call it on the server's runtime.
    pub(super) fn start(
        program: Option<Program>,
        offer: Option<AppOffer>,
    ) -> (Self, oneshot::Receiver<Leaving>) {
        let (events, received) = mpsc::unbounded_channel();
        let (leave, left) = oneshot::channel();
        let course = Course {
            status: UpdateStatus {
                offer,
                check: program.as_ref().map_or(Check::Never, |_| Check::Pending),
                ..UpdateStatus::default()
            },
            now: false,
            scripts: 0,
        };
        let updates = Self {
            status: Arc::new(watch::Sender::new(course.status.clone())),
            events,
            scripts: Count::default(),
            pages: Count::default(),
            unsaved: Count::default(),
            terminals: Count::default(),
        };
        if let Some(program) = program {
            tokio::spawn(run(program, course, updates.clone(), received, leave));
        }
        (updates, left)
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

/// Checks for a release newer than `program`, now and hourly after.
fn watch_releases(program: &Program, updates: &Updates) -> JoinHandle<()> {
    let (current, updates) = (program.version.to_string(), updates.clone());
    tokio::spawn(async move {
        let starts = || {
            updates.send(Event::Checking);
            // The desktop app on this machine may switch them.
            followed_by(&current, &crate::settings::Settings::load())
        };
        let checked = |_, found| updates.send(Event::Checked(found));
        release::watch(&current, starts, tokio::time::sleep, checked).await;
    })
}

/// Carries out the update of `program` until the server may hand over.
async fn run(
    mut program: Program,
    mut course: Course,
    updates: Updates,
    mut events: mpsc::UnboundedReceiver<Event>,
    leave: oneshot::Sender<Leaving>,
) {
    let mut checks = watch_releases(&program, &updates);
    let mut looks = tokio::time::interval(LOOK_EVERY);
    let mut scripts = updates.scripts.0.subscribe();
    // The file last known to be there: at first, the one that runs.
    let mut known = program.installation.program_file();
    // The file last tried, to restart into.
    let mut tried_file = None;
    loop {
        let event = tokio::select! {
            Some(event) = events.recv() => event,
            _ = looks.tick() => Event::Look,
            Ok(()) = scripts.changed() => Event::Scripts,
        };
        match event {
            Event::Installed(Ok(_)) => known = program.installation.program_file(),
            // Whatever it left there, the next look tries it: on macOS a
            // program put back by hand can have the times of the one before.
            Event::Installed(Err(_)) => known = None,
            // Another may be there since: the next look finds it.
            Event::PutBack(file) if program.installation.program_file() != Some(file) => continue,
            Event::PutBack(file) => program.file = Some(file),
            _ => {}
        }
        // Not marked as seen: a waiting restart follows only `Scripts`.
        course.scripts = *scripts.borrow();
        let next = course.follow(event);
        updates.status.send_if_modified(|status| {
            let changed = *status != course.status;
            status.clone_from(&course.status);
            changed
        });
        match next {
            None => {}
            Some(Next::Check) => {
                checks.abort();
                checks = watch_releases(&program, &updates);
            }
            Some(Next::Look) => {
                let Some(now) = program.installation.program_file() else {
                    continue;
                };
                if known == Some(now) {
                    continue;
                }
                known = Some(now);
                let (program, updates) = (program.clone(), updates.clone());
                tokio::spawn(async move {
                    let Ok(tried) = program.load().await else {
                        return;
                    };
                    match tried.version.cmp(&program.version) {
                        Ordering::Greater => updates.send(Event::Found(tried)),
                        Ordering::Equal => updates.send(Event::PutBack(now)),
                        Ordering::Less => {}
                    }
                });
            }
            Some(Next::Install(version)) => {
                let (program, updates) = (program.clone(), updates.clone());
                tokio::spawn(async move {
                    updates.send(Event::Installed(install(&program, &version).await));
                });
            }
            Some(Next::Try) => {
                // Again: another may be there since, and nothing brings this
                // server back once it handed over.
                tried_file = program.installation.program_file();
                let (program, updates) = (program.clone(), updates.clone());
                tokio::spawn(async move {
                    let tried = program.try_out().await;
                    let tried = tried.map_err(|why| program.after_failure(why));
                    updates.send(Event::Tried(tried));
                });
            }
            Some(Next::Ready) => {
                let (program, updates) = (program.clone(), updates.clone());
                tokio::spawn(async move {
                    let mut pages = updates.pages.0.subscribe();
                    let ready = pages.wait_for(|pages| *pages == 0);
                    let _ = tokio::time::timeout(READY_LIMIT, ready).await;
                    // `hand_over` looks again, but only once every script
                    // and connection has ended.
                    let same =
                        tried_file.is_some() && program.installation.program_file() == tried_file;
                    let ended = same.then_some(()).ok_or_else(|| REPLACED.to_owned().into());
                    updates.send(Event::PagesReady(ended));
                });
            }
            Some(Next::HandOver) => {
                let (Some(tried_file), Some(offer)) = (tried_file, course.status.offer) else {
                    unreachable!("only a program on offer, once tried, takes over");
                };
                let _ = leave.send(Leaving {
                    program,
                    tried_file,
                    offer,
                });
                return;
            }
        }
    }
}

/// Installs release `version` in the place of `program`, and tries it. If it
/// can't take over, or Ctrl-C ends the server first, what was there before
/// goes back. The error says how to get `program` back if it isn't there.
async fn install(program: &Program, version: &str) -> Result<Tried, Failure> {
    let replaced = release::install_release(version, &program.installation)
        .await
        .map_err(|error| {
            let why = error.to_string();
            // One that failed before may still be there.
            if program.installation.program_file() == program.file {
                why.into()
            } else {
                program.after_failure(why)
            }
        })?;
    match program.try_out().await {
        Ok(tried) => {
            replaced.accept();
            if release::ends_beta(&program.version.to_string(), version) {
                let mut settings = crate::settings::Settings::load();
                settings.releases = ReleaseChannel::Stable;
                settings.save();
                if let Some(why) = &settings.unsaved {
                    platform::say(format_args!(
                        "rho-ui: couldn't save the switch back to Stable, so it still gets betas: {why}"
                    ));
                }
            }
            Ok(tried)
        }
        Err(why) => {
            drop(replaced);
            Err(program.after_failure(why))
        }
    }
}

pub(super) fn open(updates: Updates, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_page(updates, socket))
}

/// Tells the page at `socket` how the update stands, and does what it asks,
/// until it closes.
async fn serve_page(updates: Updates, mut socket: WebSocket) {
    let mut status = updates.status.subscribe();
    let mut unsaved = updates.unsaved.0.subscribe();
    let mut terminals = updates.terminals.0.subscribe();
    let mut waited_for = None;
    // What this page holds itself, among those counts.
    let (mut its_unsaved, mut its_terminal) = (None, None);
    let mut told = None;
    updates.send(Event::Look);
    loop {
        let mut now = status.borrow_and_update().clone();
        now.others = Holds {
            unsaved: *unsaved.borrow_and_update() > usize::from(its_unsaved.is_some()),
            terminal: *terminals.borrow_and_update() > usize::from(its_terminal.is_some()),
        };
        if told.as_ref() != Some(&now) {
            // Also after a restart that came to nothing.
            if now.restart != RestartState::Restarting && waited_for.is_none() {
                waited_for = Some(updates.pages.one());
            }
            let json = serde_json::to_string(&now).expect("an UpdateStatus is plain JSON");
            if socket.send(Message::Text(json.into())).await.is_err() {
                return;
            }
            told = Some(now);
        }
        let message = tokio::select! {
            Ok(()) = status.changed() => continue,
            Ok(()) = unsaved.changed() => continue,
            Ok(()) = terminals.changed() => continue,
            message = socket.recv() => message,
        };
        let text = match message {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            Some(Ok(Message::Close(_)) | Err(_)) | None => return,
        };
        match serde_json::from_str(&text) {
            Ok(UpdateAsk::Check) => updates.send(Event::Check),
            Ok(UpdateAsk::Install) => updates.send(Event::Install),
            Ok(UpdateAsk::Restart { now }) => updates.send(Event::Restart { now }),
            Ok(UpdateAsk::Ready) if status.borrow().restart == RestartState::Restarting => {
                waited_for = None;
            }
            Ok(UpdateAsk::Holds(holds)) => {
                its_unsaved = holds.unsaved.then(|| updates.unsaved.one());
                its_terminal = holds.terminal.then(|| updates.terminals.one());
            }
            Ok(UpdateAsk::Ready) | Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{
        server::wire::{Check, RestartState, UpdateStatus},
        DaemonError, NewerRelease, OfferState,
    };
    use semver::Version;

    use super::{Course, Event, Next, Tried, Updates};

    /// Rho-ui 0.2.0, which was offered 0.3.0.
    fn offered() -> Course {
        let mut course = Course {
            status: UpdateStatus::default(),
            now: false,
            scripts: 0,
        };
        let newer = NewerRelease {
            version: "0.3.0".into(),
            needs_rho: Ok(None),
        };
        assert_eq!(course.follow(Event::Checked(Ok(Some(newer)))), None);
        course
    }

    /// Rho-ui 0.`minor`.0, which passed its trial.
    fn tried(minor: u64) -> Tried {
        Tried {
            version: Version::new(0, minor, 0),
            schema: Some(16),
        }
    }

    fn installed() -> Course {
        let mut course = offered();
        course.follow(Event::Install);
        course.follow(Event::Installed(Ok(tried(3))));
        assert_eq!(course.status.schema, Some(16));
        course
    }

    fn offer(course: &Course) -> Option<(&str, &OfferState)> {
        let offer = course.status.offer.as_ref()?;
        Some((&offer.latest, &offer.state))
    }

    /// A page may say that nothing newer is out only once a check found that,
    /// not when the check failed or this server never checks.
    #[test]
    fn a_page_can_tell_nothing_found_from_no_answer() {
        let mut course = offered();
        course.status = UpdateStatus::default();
        let unreachable = DaemonError::Unreachable("no network".into());
        for (found, check) in [
            (Err(unreachable.clone()), Check::Failed),
            (Ok(None), Check::Done),
            (Err(unreachable), Check::Failed),
        ] {
            course.follow(Event::Checked(found));
            assert_eq!((course.status.check, offer(&course)), (check, None));
        }
        let (updates, _) = Updates::start(None, None);
        assert_eq!(updates.status.borrow().check, Check::Never);
    }

    /// Pages that ask for a check share one, also one that the hour started.
    #[test]
    fn pages_asking_for_a_check_share_the_one_under_way() {
        let mut course = offered();
        assert_eq!(course.follow(Event::Check), Some(Next::Check));
        assert_eq!(course.status.check, Check::Pending);
        assert!(offer(&course).is_some(), "what is known stays");
        assert_eq!(course.follow(Event::Check), None);
        course.follow(Event::Checked(Ok(None)));
        course.follow(Event::Checking);
        assert_eq!(course.follow(Event::Check), None);
    }

    /// Two pages that press Install, then Restart, at the same moment start
    /// one install and one restart.
    #[test]
    fn two_pages_asking_at_once_ask_once() {
        let mut course = offered();
        // Nothing is installed yet.
        assert_eq!(course.follow(Event::Restart { now: true }), None);
        let install = Next::Install("0.3.0".into());
        assert_eq!(course.follow(Event::Install), Some(install));
        assert_eq!(course.follow(Event::Install), None);
        course.follow(Event::Installed(Ok(tried(3))));
        assert_eq!(course.follow(Event::Install), None);

        assert_eq!(
            course.follow(Event::Restart { now: false }),
            Some(Next::Try)
        );
        assert_eq!(course.follow(Event::Restart { now: false }), None);
        assert_eq!(course.follow(Event::Tried(Ok(tried(3)))), Some(Next::Ready));
        assert_eq!(course.follow(Event::Restart { now: true }), None);
    }

    /// A page may restart into a newer rho-ui that something else installed.
    #[test]
    fn a_program_found_in_its_place_is_offered() {
        let mut course = offered();
        course.follow(Event::Found(tried(4)));
        assert_eq!(offer(&course), Some(("0.4.0", &OfferState::Installed)));
    }

    /// The server goes on, and the release on offer says why and can be
    /// installed again, not restarted into.
    fn assert_failed(course: &mut Course) {
        assert!(matches!(
            offer(course),
            Some(("0.3.0", OfferState::Failed { .. }))
        ));
        assert_eq!(course.status.restart, RestartState::Idle);
        assert_eq!(course.status.schema, None);
        assert_eq!(course.follow(Event::Restart { now: true }), None);
        let install = Next::Install("0.3.0".into());
        assert_eq!(course.follow(Event::Install), Some(install));
    }

    /// A restart waits for the scripts that run, one that started while the
    /// pages got ready too, unless told not to.
    #[test]
    fn a_restart_waits_for_scripts() {
        let mut course = installed();
        course.scripts = 2;
        course.follow(Event::Restart { now: false });
        assert_eq!(course.follow(Event::Tried(Ok(tried(3)))), None);
        course.scripts = 1;
        assert_eq!(course.follow(Event::Scripts), None);
        assert_eq!(course.status.restart, RestartState::Waiting { scripts: 1 });
        course.scripts = 0;
        assert_eq!(course.follow(Event::Scripts), Some(Next::Ready));
        course.scripts = 1;
        assert_eq!(course.follow(Event::PagesReady(Ok(()))), None);
        assert_eq!(course.status.restart, RestartState::Waiting { scripts: 1 });
        assert_eq!(
            course.follow(Event::Restart { now: true }),
            Some(Next::Ready)
        );
        assert_eq!(
            course.follow(Event::PagesReady(Ok(()))),
            Some(Next::HandOver)
        );
    }

    /// A program that failed a trial, or was replaced after it, leaves the
    /// old server as it was.
    #[test]
    fn a_program_that_cant_take_over_can_be_installed_again() {
        let mut course = offered();
        course.follow(Event::Install);
        course.follow(Event::Installed(Err(String::from("why").into())));
        assert_failed(&mut course);
        for last in [
            Event::Tried(Err(String::from("why").into())),
            Event::PagesReady(Err(String::from("why").into())),
        ] {
            let mut course = installed();
            course.follow(Event::Restart { now: false });
            assert_eq!(course.follow(last), None);
            assert_failed(&mut course);
        }
    }
}
