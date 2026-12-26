//! The notice right above the composer about the session's hooks: that some
//! don't run because something in their file is wrong ([`missing_hooks`]),
//! or else that its project has hooks and they don't run, as nobody chose
//! whether to trust them, with the way to do so. Closed, that one stays
//! away from that session.
//!
//! The conversation above it never moves for it: it comes and goes only
//! while nothing is drawn there yet, while what is drawn leaves the room
//! free, or as a message sent scrolls it anyway. Until then
//! it waits, or leaves its room empty. Only a hook that may block tools and
//! doesn't run is said at once, wherever the conversation is: its session may
//! be at work.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button, tooltip::Tooltip, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, Context, Entity, Global, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, Window,
};
use rho_ui_core::{
    Daemon, Entry, HooksReloadOutcome, MissingHook, ReportError, SessionHooksReport, SessionId,
};

use super::SessionView;
use crate::configured::Configured;
use crate::design::{notice_row, space, TOOL};
use crate::input_card::Shape;
use crate::machines::place;
use crate::missing_hooks::{self, Says};
use crate::rho_settings::{HookSwitch, RhoSettings};
use crate::settings_view::ask_to_trust_hooks;
use crate::store::StateDb;

/// The notice's height, a small button and its padding, whatever it says:
/// what the conversation has to spare for it.
const HEIGHT: Rems = Rems(3.);

/// How many sessions stay noted as closed. Each is one a person closed by
/// hand, at about 100 bytes with its index, so a page's copy of the database
/// grows by 50 KB at most.
const CLOSED_MOST: usize = 500;

/// The sessions whose notice was closed, the last [`CLOSED_MOST`].
pub(crate) struct ClosedHooksNotices(pub(crate) StateDb);

impl Global for ClosedHooksNotices {}

impl ClosedHooksNotices {
    fn has(&self, session: &SessionId) -> bool {
        let sql = "SELECT 1 FROM closed_hooks_notices WHERE session = ?";
        !self.0.query(sql, [session.as_str()], |_| Ok(())).is_empty()
    }

    fn add(&self, session: &SessionId) {
        self.0.execute(
            "INSERT OR IGNORE INTO closed_hooks_notices (session) VALUES (?)",
            [session.as_str()],
        );
        self.0.execute(
            &format!(
                "DELETE FROM closed_hooks_notices WHERE rowid <= \
                 (SELECT max(rowid) FROM closed_hooks_notices) - {CLOSED_MOST}"
            ),
            [],
        );
    }
}

/// What stands above the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Nothing,
    Notice,
    /// The room of a notice that went while the conversation needed it to
    /// stay where it is.
    Room,
}

/// What the conversation does as the notice is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Conversation {
    Stays,
    /// It scrolls to a message sent now, if its end was in view.
    FollowsAMessage,
}

/// Where the session's missing hooks are.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Files {
    /// Still wrong, as far as is known.
    Wrong,
    /// Right by now: the session runs the hooks once it loads them again.
    Fixed,
    /// The session is asked to load them.
    Reloading,
    /// It didn't, and why: as a file is wrong again, unless `right`.
    Refused { why: SharedString, right: bool },
    /// It did, but a session or subagent it started still runs without them.
    /// Once that one ended, rho drops them as this one loads its own again.
    InStarted,
}

/// Who named the hooks the session runs without.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NamedBy {
    /// The latest attach or observe.
    LatestAnswer,
    /// None, or something before it.
    Earlier,
}

pub(super) struct HooksNotice {
    settings: Entity<RhoSettings>,
    files: Files,
    /// The session's missing hooks, by what is wrong in their files now
    /// ([`missing_hooks::still_wrong_first`]); empty until that is read.
    by_file: Vec<MissingHook>,
    named_by: NamedBy,
    /// The missing hooks the notice was closed on: others bring it back.
    closed_missing: Vec<MissingHook>,
    /// Whether the session skips its project's hooks, as it was last read;
    /// `None` until then, as while a turn runs.
    skips: Option<bool>,
    closed: bool,
    stands: Stands,
    read: Task<()>,
}

impl HooksNotice {
    pub(super) fn new(
        settings: Entity<RhoSettings>,
        configured: &Entity<Configured>,
        session: &SessionId,
        cx: &mut Context<'_, SessionView>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        // As a hooks file is fixed in Settings.
        cx.observe(configured, |view, _, cx| {
            view.recheck_missing_hooks(cx);
        })
        .detach();
        Self {
            settings,
            files: Files::Wrong,
            by_file: Vec::new(),
            named_by: NamedBy::Earlier,
            closed_missing: Vec::new(),
            skips: None,
            closed: cx.global::<ClosedHooksNotices>().has(session),
            stands: Stands::Nothing,
            read: Task::ready(()),
        }
    }

    /// Whether the notice is of `missing`, before any other.
    fn shows_missing(&self, missing: &[MissingHook]) -> bool {
        !missing.is_empty()
            && (missing.iter().any(|hook| hook.may_block) || self.closed_missing != missing)
    }
}

/// Whether a session whose files are `own`, with what is wrong in them `now`,
/// would be better off loading them again: the hook its notice names is right
/// by now, or no longer blocks, and none is wrong for which rho refuses.
async fn can_reload(
    daemon: &Daemon,
    own: &[PathBuf],
    now: &[MissingHook],
    missing: &[MissingHook],
) -> bool {
    let Some(hook) = missing_hooks::first(missing) else {
        return false;
    };
    if now.iter().any(|wrong| wrong.may_block) {
        return false;
    }
    if own.contains(&hook.path) {
        return hook.may_block || missing_hooks::is_fixed(hook, now);
    }
    // One of a session it started, in another project.
    let home = daemon.info().home().map(Path::new);
    let project = missing_hooks::project_of(&hook.path, home);
    let Ok(Some(list)) = daemon.configured_hooks(project).await else {
        return false;
    };
    list.files.iter().any(|file| file.path == hook.path)
        && missing_hooks::is_fixed(hook, &missing_hooks::listed(list))
}

/// What a session's report says of its hooks, and whether loading them
/// again helps.
struct Read {
    missing: Vec<MissingHook>,
    /// [`HooksNotice::by_file`].
    by_file: Vec<MissingHook>,
    /// `None` while a turn runs.
    skips: Option<bool>,
    can_reload: bool,
}

impl Read {
    /// Reads it. While a turn runs, rho reports none: the session still runs
    /// without `known`, if that is known, and only their files are read. Of
    /// one it hasn't loaded, it runs without `unloaded`: nothing, unless a
    /// subagent's run writes it.
    async fn of(
        daemon: &Daemon,
        session: &SessionId,
        workspace: &Path,
        known: Option<Vec<MissingHook>>,
        unloaded: Vec<MissingHook>,
    ) -> Option<Self> {
        let (missing, skips) = match daemon.session_report::<SessionHooksReport>(session).await {
            Ok(report) => (report.missing, Some(report.skipped_untrusted.is_some())),
            Err(ReportError::Busy) => (known?, None),
            Err(ReportError::NotLoaded) => (unloaded, None),
            Err(_) => return None,
        };
        let mut read = Self {
            missing,
            by_file: Vec::new(),
            skips,
            can_reload: false,
        };
        if read.missing.is_empty() {
            return Some(read);
        }
        if let Ok(Some(own)) = daemon.configured_hooks(Some(workspace)).await {
            let paths: Vec<PathBuf> = own.files.iter().map(|file| file.path.clone()).collect();
            let now = missing_hooks::listed(own);
            read.can_reload = can_reload(daemon, &paths, &now, &read.missing).await;
            read.by_file = missing_hooks::still_wrong_first(&read.missing, &now);
        }
        Some(read)
    }
}

impl SessionView {
    /// Reads which hooks the session, loaded now, runs without, and whether
    /// loading them again helps. A reload under way reads them itself.
    pub(crate) fn read_hooks(&mut self, cx: &mut Context<'_, Self>) {
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        if notice.files == Files::Reloading {
            return;
        }
        let (daemon, session) = (self.daemon.clone(), self.session.id().clone());
        let workspace = self.cwd.path.clone();
        let known = self.session.missing_hooks().to_vec();
        // An attach's word from before the session was let go is out of date.
        let is_run = notice.named_by == NamedBy::LatestAnswer && self.session.state().is_busy();
        let unloaded = if is_run { known.clone() } else { Vec::new() };
        notice.read = cx.spawn(async move |this, cx| {
            let read = Read::of(&daemon, &session, &workspace, Some(known), unloaded);
            let Some(read) = read.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let same = this.session.missing_hooks() == read.missing;
                let said = this.hooks_notice.as_ref().map(|notice| &notice.files);
                let files = match said {
                    _ if !read.can_reload => Files::Wrong,
                    Some(said @ (Files::Refused { right: true, .. } | Files::InStarted))
                        if same =>
                    {
                        said.clone()
                    }
                    _ => Files::Fixed,
                };
                this.show_hooks(read, files, cx);
            });
        });
    }

    /// Takes in `read`, with the missing hooks at `files`.
    fn show_hooks(&mut self, read: Read, files: Files, cx: &mut Context<'_, Self>) {
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        notice.skips = read.skips.or(notice.skips);
        notice.files = files;
        notice.by_file = read.by_file;
        self.session.set_missing_hooks(read.missing);
        cx.notify();
    }

    /// The session was attached to or observed, with the hooks it runs without
    /// `named_by` that or earlier.
    pub(super) fn hooks_attached(&mut self, named_by: NamedBy, cx: &mut Context<'_, Self>) {
        if let Some(notice) = &mut self.hooks_notice {
            notice.named_by = named_by;
            notice.files = Files::Wrong;
            notice.by_file.clear();
        }
        self.read_hooks(cx);
    }

    /// Reads them again if some are missing, as their file may have been
    /// fixed elsewhere.
    pub(crate) fn recheck_missing_hooks(&mut self, cx: &mut Context<'_, Self>) {
        if !self.session.missing_hooks().is_empty() {
            self.read_hooks(cx);
        }
    }

    /// Whether the session was last read to skip its project's hooks.
    #[cfg(test)]
    pub(crate) fn skips_hooks(&self) -> bool {
        self.hooks_notice
            .as_ref()
            .is_some_and(|notice| notice.skips == Some(true))
    }

    /// Has the notice come or go, if it should and `conversation` lets it.
    pub(super) fn settle_hooks_notice(
        &mut self,
        conversation: Conversation,
        window: &mut Window,
        cx: &Context<'_, Self>,
    ) {
        let drawn = self.loading.drawn(&self.session).unwrap_or_default();
        let main = self.is_listed();
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        let switch = notice.settings.read(cx).hook_switch(&self.cwd.machine);
        // Who turned it off has answered; Settings has the way back.
        let unset = switch == HookSwitch::Unset;
        // Rho's own card says it before a report can, in a first turn.
        let skips = notice.skips.unwrap_or_else(|| {
            (drawn.iter())
                .any(|entry| matches!(entry, Entry::Notice(card) if card.says_hooks_are_off()))
        });
        let trust = main && skips && unset && !notice.closed;
        let missing = self.session.missing_hooks();
        if missing.iter().any(|hook| hook.may_block) {
            notice.stands = Stands::Notice;
            return;
        }
        let wanted = notice.shows_missing(missing) || trust;
        notice.stands = match (wanted, notice.stands) {
            (true, Stands::Notice | Stands::Room) => Stands::Notice,
            (false, Stands::Nothing) => Stands::Nothing,
            (true, Stands::Nothing) | (false, Stands::Notice | Stands::Room) => {
                let follows = conversation == Conversation::FollowsAMessage
                    && !self.transcript.scroller().read(cx).is_scrolled_up();
                let takes = if wanted {
                    (HEIGHT + space::SIBLING).to_pixels(window.rem_size())
                } else {
                    Pixels::ZERO
                };
                let free = if drawn.is_empty() || follows {
                    Some(true)
                } else {
                    self.transcript.has_room(takes, cx)
                };
                if free.is_none() {
                    cx.on_next_frame(window, |_, _, cx| cx.notify());
                }
                match (wanted, free == Some(true)) {
                    (true, true) => Stands::Notice,
                    (false, false) => Stands::Room,
                    (true, false) | (false, true) => Stands::Nothing,
                }
            }
        };
    }

    pub(super) fn render_hooks_notice(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let notice = self.hooks_notice.as_ref()?;
        // On a low page a request that waits needs the notice's room for its
        // words and answers.
        let shape = self.card.as_ref().map(|(card, _)| card.read(cx).shape());
        if matches!(shape, Some(Shape::Folded | Shape::Alone)) {
            return None;
        }
        match notice.stands {
            Stands::Nothing => return None,
            Stands::Room => {
                return Some(div().flex_none().h(HEIGHT).into_any_element());
            }
            Stands::Notice => {}
        }
        let machine = &self.cwd.machine;
        let missing = self.session.missing_hooks();
        if notice.shows_missing(missing) {
            let home = self.daemon.info().home().map(Path::new);
            let named = match notice.files {
                Files::Wrong | Files::Refused { right: false, .. }
                    if !notice.by_file.is_empty() =>
                {
                    &notice.by_file
                }
                _ => missing,
            };
            let says = Says::of(named, home)?;
            let says = match &notice.files {
                Files::Wrong => says,
                Files::Fixed | Files::Reloading => says.fixed(),
                Files::Refused { why, .. } => says.but(format!("couldn't reload: {why}")),
                Files::InStarted => says.but("still off in an agent it started".to_owned()),
            };
            return Some(self.render_missing(notice, &says, cx));
        }
        let problem = notice.settings.read(cx).hook_trust_problem(machine);
        let failed = problem.is_some();
        let says = problem.map_or_else(
            || SharedString::from("Project hooks are off"),
            |why| format!("Couldn't trust hooks: {why}").into(),
        );
        let trust = Button::new("hooks-notice-trust")
            .outline()
            .with_size(TOOL)
            .label("Trust hooks…")
            .on_click(cx.listener(|this, _, window, cx| {
                let machine = this.cwd.machine.clone();
                let place = place(&machine, &this.machines.read(cx).label(&machine));
                if let Some(notice) = &this.hooks_notice {
                    ask_to_trust_hooks(&place, machine, notice.settings.clone(), window, cx);
                }
            }));
        let close = Button::new("hooks-notice-close").on_click(cx.listener(|this, _, _, cx| {
            cx.global::<ClosedHooksNotices>().add(this.session.id());
            if let Some(notice) = &mut this.hooks_notice {
                notice.closed = true;
                cx.notify();
            }
        }));
        // One line, as its height is fixed.
        let line = div()
            .id("hooks-notice-line")
            .truncate()
            .child(says.clone())
            .when(failed, |line| {
                let says = says.clone();
                line.tooltip(move |window, cx| Tooltip::new(says.clone()).build(window, cx))
            });
        let mark = (Lucide::TriangleAlert, cx.theme().warning);
        let row = notice_row(
            "hooks-notice",
            mark,
            says,
            line,
            Some(trust),
            Some(close),
            cx,
        );
        Some(row.flex_none().h(HEIGHT).into_any_element())
    }

    /// The notice of hooks the session runs without, as `says`.
    fn render_missing(
        &self,
        notice: &HooksNotice,
        says: &Says,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let reload = |asking| {
            Button::new("missing-hooks-reload")
                .outline()
                .with_size(TOOL)
                .label("Reload hooks")
                .loading(asking)
                .disabled(asking || self.session.state().is_busy())
                .on_click(cx.listener(|this, _, _, cx| this.reload_missing(cx)))
        };
        let action = match &notice.files {
            Files::Wrong | Files::Refused { right: false, .. } => says.fix(&self.cwd.machine),
            Files::Fixed | Files::Refused { right: true, .. } | Files::InStarted => reload(false),
            Files::Reloading => reload(true),
        };
        let close = Button::new("missing-hooks-close").on_click(cx.listener(|this, _, _, cx| {
            let missing = this.session.missing_hooks().to_vec();
            if let Some(notice) = &mut this.hooks_notice {
                notice.closed_missing = missing;
                cx.notify();
            }
        }));
        let row = says.row(&self.cwd.machine, action, close, cx);
        row.flex_none().h(HEIGHT).into_any_element()
    }

    /// Has the session load its hooks files again.
    fn reload_missing(&mut self, cx: &mut Context<'_, Self>) {
        let Some(notice) = &mut self.hooks_notice else {
            return;
        };
        notice.files = Files::Reloading;
        let (daemon, session) = (self.daemon.clone(), self.session.id().clone());
        let workspace = self.cwd.path.clone();
        let known = self.session.missing_hooks().to_vec();
        notice.read = cx.spawn(async move |this, cx| {
            let refused = match daemon.reload_hooks(&session).await {
                Ok(HooksReloadOutcome::Refused { reason }) => Some(reason),
                Ok(_) => None,
                Err(error) => Some(error.to_string()),
            };
            let refused = refused.map(SharedString::from);
            // What it lacked before says nothing once it loaded them.
            let known = refused.is_some().then_some(known);
            let read = Read::of(&daemon, &session, &workspace, known, Vec::new()).await;
            let _ = this.update(cx, |this, cx| match (read, &mut this.hooks_notice) {
                (Some(read), _) => {
                    let files = match refused {
                        Some(why) => Files::Refused {
                            why,
                            right: read.can_reload,
                        },
                        None if read.can_reload => Files::InStarted,
                        None => Files::Wrong,
                    };
                    this.show_hooks(read, files, cx);
                }
                (None, Some(notice)) => {
                    notice.files =
                        refused.map_or(Files::Fixed, |why| Files::Refused { why, right: true });
                    cx.notify();
                }
                (None, None) => {}
            });
        });
        cx.notify();
    }
}
