//! The Hooks surface: the hooks a session runs, what each one runs, and
//! their latest runs, as its daemon reports between turns
//! (`rho/session/report`), with a reload of its hooks files
//! (`rho/session/hooks/reload`), as rho's TUI offers with `/hooks`.
//!
//! [`super::RightPanel`] asks it to read the report when its tab opens,
//! when the session's turn ends or it comes back on screen, and when the
//! session view's live state changes while a read may predate the
//! session's load, as it does Context. Reading the report changes
//! nothing: only Reload loads the files again, so an edit to them shows
//! as hooks the session doesn't run yet until then.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    accordion::Accordion, alert::Alert, button::Button, description_list::DescriptionList, h_flex,
    spinner::Spinner, tag::Tag, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window,
};
use rho_ui_core::{
    Daemon, HookActivityRecord, HookContract, HookEvent, HookOutcome, HookStatus, HookTools,
    HooksReloadOutcome, Report, ReportError, SessionHooksReport, SessionId,
};

use super::{context::status_line, message};
use crate::{
    configured::{event_name, trust_hint, warning_line},
    design::TOOL,
    machines::MachineId,
    time::took,
    workspaces::tilde,
};

/// The width of a hook's field names, "Timeout" the longest.
const LABEL_REMS: f32 = 4.5;

/// The report, as one read found it.
struct Read {
    report: SessionHooksReport,
    /// The home folder of the session's machine, so paths show with `~`.
    home: Option<PathBuf>,
}

/// What the surface last read, for UI tests.
#[cfg(test)]
pub(crate) struct HooksRead {
    /// Why the latest read found nothing.
    pub(crate) failed: Option<ReportError>,
    /// The ids and statuses of the hooks it last found.
    pub(crate) hooks: Vec<(String, HookStatus)>,
    /// How many reads have landed.
    pub(crate) landed: usize,
}

/// Why [`HooksSurface::read`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The tab opened, the turn ended, or the session came back on screen.
    Again,
    /// The latest read may predate the session's load: this one replaces
    /// it, and what a reload answered stays.
    CatchUp,
}

/// Where the latest reload of the session's hooks is.
enum Reloading {
    /// None since the last read from outside.
    Idle,
    /// Asked, and not answered yet.
    Asking,
    /// What it answered, until the next read from outside or until closed.
    Answered(Result<HooksReloadOutcome, ReportError>),
}

/// The Hooks surface of [`super::RightPanel`], for one session, which
/// says which daemon to read and when.
pub(super) struct HooksSurface {
    /// What the latest read that found it found, which shows through
    /// later reads that find nothing.
    read: Option<Read>,
    /// Why the latest read found nothing, until the next read starts.
    failed: Option<ReportError>,
    /// The daemon and session the latest read asked, which Reload asks.
    target: Option<(Daemon, SessionId)>,
    /// The session's machine, for how to trust its projects' hooks.
    machine: MachineId,
    /// The hooks shown open, by their id and status: rho lists an edited
    /// hook twice under its id.
    open: Vec<(String, HookStatus)>,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
    reloading: Reloading,
    /// The reload under way.
    reload_task: Task<()>,
    /// Reads landed, for UI tests.
    #[cfg(test)]
    landed: usize,
}

impl HooksSurface {
    pub(super) fn new(machine: MachineId) -> Self {
        Self {
            read: None,
            failed: None,
            target: None,
            machine,
            open: Vec::new(),
            load: Task::ready(()),
            reading: false,
            reloading: Reloading::Idle,
            reload_task: Task::ready(()),
            #[cfg(test)]
            landed: 0,
        }
    }

    /// Reads `session`'s hooks report from `daemon`, keeping what shows
    /// until the read lands. [`Why::Again`] clears what the last reload
    /// answered, as the session may have changed since.
    pub(super) fn read(
        &mut self,
        daemon: Daemon,
        session: SessionId,
        why: Why,
        cx: &mut Context<'_, Self>,
    ) {
        if why == Why::Again && matches!(self.reloading, Reloading::Answered(_)) {
            self.reloading = Reloading::Idle;
        }
        self.target = Some((daemon, session));
        self.read_again(cx);
    }

    /// Reads the report from the latest read's target.
    fn read_again(&mut self, cx: &mut Context<'_, Self>) {
        let Some((daemon, session)) = self.target.clone() else {
            return;
        };
        self.failed = None;
        self.reading = true;
        cx.notify();
        self.load = cx.spawn(async move |this, cx| {
            let home = daemon.info().home().map(PathBuf::from);
            let read = daemon
                .session_report::<SessionHooksReport>(&session)
                .await
                .map(|report| Read { report, home });
            let _ = this.update(cx, |this, cx| this.landed(read, cx));
        });
    }

    /// Whether the latest read may have gone out before the daemon loaded
    /// the session, as [`super::context::ContextSurface::may_predate_load`].
    pub(super) fn may_predate_load(&self) -> bool {
        self.reading || self.failed == Some(ReportError::NotLoaded)
    }

    fn landed(&mut self, read: Result<Read, ReportError>, cx: &mut Context<'_, Self>) {
        self.reading = false;
        match read {
            Ok(read) => self.read = Some(read),
            Err(error) => self.failed = Some(error),
        }
        #[cfg(test)]
        {
            self.landed += 1;
        }
        cx.notify();
    }

    /// Asks the session's daemon to load its hooks files again, then
    /// reads the report once it answers, as rho's TUI does for `/hooks`:
    /// a refusal names a file the report now shows.
    fn reload_hooks(&mut self, cx: &mut Context<'_, Self>) {
        let Some((daemon, session)) = self.target.clone() else {
            return;
        };
        self.reloading = Reloading::Asking;
        cx.notify();
        self.reload_task = cx.spawn(async move |this, cx| {
            let answer = daemon.reload_hooks(&session).await;
            let _ = this.update(cx, |this, cx| {
                if answer.is_ok() {
                    this.read_again(cx);
                }
                this.reloading = Reloading::Answered(answer);
                cx.notify();
            });
        });
    }

    /// What the surface last read, for UI tests.
    #[cfg(test)]
    pub(super) fn state(&self) -> HooksRead {
        let hooks = self.read.as_ref().map_or_else(Vec::new, |read| {
            let hooks = read.report.hooks.iter();
            hooks.map(|hook| (hook.id.clone(), hook.status)).collect()
        });
        HooksRead {
            failed: self.failed.clone(),
            hooks,
            landed: self.landed,
        }
    }

    /// The figure, the files, and what changed or what Reload answered.
    fn render_summary(&self, read: &Read, cx: &Context<'_, Self>) -> AnyElement {
        let report = &read.report;
        let runs = report
            .hooks
            .iter()
            .filter(|hook| matches!(hook.status, HookStatus::Active | HookStatus::Stale))
            .count();
        let figure = match (report.enabled && runs > 0, report.files.len()) {
            (false, _) => "No hooks run".to_owned(),
            (true, files) => format!("{} · {}", count(runs, "hook"), count(files, "file")),
        };
        let asking = matches!(self.reloading, Reloading::Asking);
        let button = Button::new("hooks-reload")
            .outline()
            .with_size(TOOL)
            .icon(Lucide::RotateCw)
            .label("Reload hooks")
            .loading(asking)
            .on_click(cx.listener(|this, _, _, cx| this.reload_hooks(cx)));
        let theme = cx.theme();
        let files = report.files.iter().enumerate().map(|(ix, file)| {
            status_line(
                format!("hooks-file-{ix}"),
                Lucide::FileCode,
                tilde(file, read.home.as_deref()),
                theme.muted_foreground,
                None,
            )
        });
        v_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .id("hooks-figure")
                            .test_support()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .child(figure),
                    )
                    .child(button),
            )
            .children(files)
            .children(changed(report, cx))
            .children(self.render_answer(cx))
            .children(self.render_unread(cx))
            .into_any_element()
    }

    /// Why the latest read found nothing, when the list is an older read's.
    fn render_unread(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let text = match self.failed.as_ref()? {
            ReportError::Busy => {
                "A turn is running, so this is from before it. It reads again once the turn ends."
                    .to_owned()
            }
            // It reads again once the session is loaded.
            ReportError::NotLoaded => return None,
            ReportError::Unserved => format!(
                "This machine's rho is too old to report hooks without reloading them. {}",
                update_rho()
            ),
            ReportError::Daemon(error) => format!("Couldn't read the hooks again: {error}"),
        };
        let color = cx.theme().warning;
        Some(note("hooks-unread", Lucide::TriangleAlert, &text, color))
    }

    /// What the latest reload answered, if it answered.
    fn render_answer(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let Reloading::Answered(answer) = &self.reloading else {
            return None;
        };
        let theme = cx.theme();
        let close = cx.listener(|this, _, _, cx| {
            this.reloading = Reloading::Idle;
            cx.notify();
        });
        let line = |icon, text: &str, color| Some(note("hooks-reload-answer", icon, text, color));
        match answer {
            Ok(HooksReloadOutcome::Reloaded) => line(
                Lucide::CircleCheck,
                "Reloaded. The session runs what its files define.",
                theme.success,
            ),
            Ok(HooksReloadOutcome::Refused { reason }) => Some(tested(
                "hooks-refused",
                Alert::warning(
                    "hooks-refused-alert",
                    format!("Rho kept the session's hooks: {reason}"),
                )
                .title("Didn't reload")
                .small()
                .on_close(close),
            )),
            Ok(_) => line(
                Lucide::Info,
                "Rho answered in a way this rho-ui doesn't know.",
                theme.muted_foreground,
            ),
            Err(ReportError::Busy) => line(
                Lucide::TriangleAlert,
                "A turn is running. Reload once it ends.",
                theme.warning,
            ),
            Err(ReportError::NotLoaded) => line(
                Lucide::TriangleAlert,
                "Rho hasn't loaded the session yet. Reload once it has.",
                theme.warning,
            ),
            Err(ReportError::Unserved) => line(
                Lucide::TriangleAlert,
                &format!(
                    "This machine's rho is too old to reload hooks. {}",
                    update_rho()
                ),
                theme.warning,
            ),
            Err(ReportError::Daemon(error)) => Some(tested(
                "hooks-reload-failed",
                Alert::error("hooks-reload-failed-alert", error.to_string())
                    .title("Couldn't reload")
                    .small()
                    .on_close(close),
            )),
        }
    }

    /// A file rho skips or can't read, as alerts.
    fn render_files(&self, read: &Read) -> impl Iterator<Item = AnyElement> {
        let home = read.home.as_deref();
        let invalid = read.report.invalid.as_ref().map(|file| {
            tested(
                "hooks-invalid",
                Alert::error(
                    "hooks-invalid-alert",
                    format!(
                        "{}. The session keeps the hooks it loaded before.",
                        file.error.trim_end_matches('.')
                    ),
                )
                .title(format!("Can't load {}", tilde(&file.path, home)))
                .small(),
            )
        });
        let place = if self.machine.is_local() {
            "rho-ui's environment"
        } else {
            "the login environment on the session's machine"
        };
        let skipped = read.report.skipped_untrusted.as_ref().map(|file| {
            let hint = trust_hint(
                place,
                "RHO_TRUST_PROJECT_HOOKS",
                "every project's hooks file",
            );
            let error = file
                .error
                .as_ref()
                .map_or_else(String::new, |error| format!(" It can't be loaded: {error}"));
            let text = format!(
                "The session doesn't trust its project's hooks. To trust them, {hint}{error}"
            );
            tested(
                "hooks-untrusted",
                Alert::warning("hooks-untrusted-alert", text)
                    .title(format!("Skipped {}", tilde(&file.path, home)))
                    .small(),
            )
        });
        invalid.into_iter().chain(skipped)
    }

    /// The hooks the files define; a hook opens to what it runs.
    fn render_hooks(&self, read: &Read, cx: &Context<'_, Self>) -> AnyElement {
        let hooks = &read.report.hooks;
        let order: Vec<(String, HookStatus)> = hooks
            .iter()
            .map(|hook| (hook.id.clone(), hook.status))
            .collect();
        let surface = cx.entity().downgrade();
        hooks
            .iter()
            .fold(
                // Kit's Accordion fills its parent; this one takes its rows'.
                Accordion::new("hooks-list")
                    .multiple(true)
                    .small()
                    .h_auto()
                    .flex_none(),
                |accordion, hook| {
                    let key = (hook.id.clone(), hook.status);
                    let open = self.open.contains(&key);
                    let id = format!("hooks-hook-{}{}", hook.id, status_suffix(hook.status));
                    let title = h_flex()
                        .id(SharedString::from(id.clone()))
                        .test_support()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1().min_w_0().truncate().child(hook.id.clone()))
                        .children(status_tag(hook.status))
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(event_name(hook.event)),
                        );
                    let body = div()
                        .id(SharedString::from(format!("{id}-contract")))
                        .test_support()
                        .child(contract(hook, read.home.as_deref(), cx));
                    accordion.item(|item| item.open(open).title(title).child(body))
                },
            )
            .on_toggle_click(move |open, _, cx| {
                let open: Vec<_> = open
                    .iter()
                    .filter_map(|&ix| order.get(ix).cloned())
                    .collect();
                let _ = surface.update(cx, |this, cx| {
                    this.open = open;
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

impl Render for HooksSurface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(read) = &self.read else {
            let spinner = || Some(Spinner::new().into_any_element());
            let body = match &self.failed {
                None => message("Reading the session's hooks…", spinner()),
                Some(ReportError::Busy) => {
                    message("A turn is running. The hooks show once it ends.", None)
                }
                // It reads again once the session is loaded.
                Some(ReportError::NotLoaded) => {
                    message("Waiting for rho to load the session…", spinner())
                }
                Some(ReportError::Unserved) => message(
                    format!(
                        "This machine's rho is too old to report hooks without reloading \
                         them. {}",
                        update_rho()
                    ),
                    None,
                ),
                Some(ReportError::Daemon(error)) => message(error.to_string(), None),
            };
            return empty(body);
        };
        let report = &read.report;
        if report.hooks.is_empty() && report.invalid.is_none() && report.skipped_untrusted.is_none()
        {
            let icon = Icon::new(Lucide::Webhook).into_any_element();
            return empty(message(
                "This session runs no hooks. Hooks run your programs on its events, such as \
                 checking a command before it runs. Settings → MCP & hooks shows the hooks \
                 files rho reads.",
                Some(icon),
            ));
        }
        let runs = recent_runs(&report.recent_activity, cx);
        v_flex()
            .id("hooks-page")
            .overflow_y_scroll()
            .test_support()
            .size_full()
            .px_4()
            .py_3()
            .gap_4()
            .text_sm()
            .child(self.render_summary(read, cx))
            .children(self.render_files(read))
            .child(self.render_hooks(read, cx))
            .children(runs)
            .into_any_element()
    }
}

/// `alert` under `id`, which UI tests find: Kit's Alert doesn't register
/// its own.
fn tested(id: &'static str, alert: Alert) -> AnyElement {
    div().id(id).test_support().child(alert).into_any_element()
}

/// What to do about a rho too old for the hooks report.
fn update_rho() -> String {
    let (major, minor) = SessionHooksReport::READ_ONLY_SINCE;
    format!("Update rho to {major}.{minor} or newer.")
}

/// `body` in place of the page.
fn empty(body: AnyElement) -> AnyElement {
    div()
        .id("hooks-empty")
        .test_support()
        .size_full()
        .child(body)
        .into_any_element()
}

/// "1 hook", "2 files".
fn count(n: usize, noun: &str) -> String {
    match n {
        1 => format!("1 {noun}"),
        n => format!("{n} {noun}s"),
    }
}

/// What a reload would add and drop, when a file changed since the
/// session loaded its hooks, and what one can't add.
fn changed(report: &SessionHooksReport, cx: &App) -> Option<AnyElement> {
    let with = |status| {
        report
            .hooks
            .iter()
            .filter(|hook| hook.status == status)
            .count()
    };
    let changed = "A file changed since the session loaded its hooks";
    let reopen = with(HookStatus::NeedsReopen);
    let text = if reopen > 0 {
        format!(
            "{changed}, adding {} it started without. They load when the session is opened \
             again.",
            count(reopen, "hook")
        )
    } else {
        let parts = [
            (with(HookStatus::Pending), "adds"),
            (with(HookStatus::Stale), "drops"),
        ];
        let parts: Vec<String> = parts
            .into_iter()
            .filter(|&(n, _)| n > 0)
            .map(|(n, verb)| format!("{verb} {}", count(n, "hook")))
            .collect();
        if parts.is_empty() {
            return None;
        }
        format!("{changed}: Reload {}.", parts.join(" and "))
    };
    Some(note(
        "hooks-changed",
        Lucide::TriangleAlert,
        &text,
        cx.theme().warning,
    ))
}

/// A line of the surface's status that wraps, as it says what to do.
fn note(id: &'static str, icon: Lucide, text: &str, color: gpui_kit::Hsla) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .items_start()
        .gap_1p5()
        .text_xs()
        .text_color(color)
        .child(Icon::new(icon).xsmall().mt_0p5())
        .child(div().flex_1().min_w_0().child(text.to_owned()))
        .into_any_element()
}

/// The part of a hook's element ID its status adds: rho lists an edited
/// hook twice under its id.
fn status_suffix(status: HookStatus) -> &'static str {
    match status {
        HookStatus::Pending => "-pending",
        HookStatus::Stale => "-stale",
        _ => "",
    }
}

/// A hook's status as a tag, for one that doesn't run as its file has
/// it. Every tag of the surface is made here, so it takes one shape.
fn status_tag(status: HookStatus) -> Option<Tag> {
    let (tag, label) = match status {
        HookStatus::Active => return None,
        HookStatus::Pending => (Tag::warning(), "Not loaded"),
        HookStatus::Stale => (Tag::warning(), "Dropped on reload"),
        HookStatus::NeedsReopen => (Tag::warning(), "Needs reopening"),
        HookStatus::Untrusted => (Tag::secondary(), "Untrusted"),
        HookStatus::Disabled => (Tag::secondary(), "Disabled"),
        _ => (Tag::secondary(), "Unknown"),
    };
    Some(tag.small().flex_none().child(label))
}

/// Why a hook doesn't run as its file has it.
fn status_note(status: HookStatus) -> Option<&'static str> {
    match status {
        HookStatus::Pending => {
            Some("Its file added it after the session loaded its hooks. Reload hooks loads it.")
        }
        HookStatus::Stale => Some(
            "Still runs as its file once had it. The file no longer does, so Reload hooks drops \
             it, unless rho refuses the reload.",
        ),
        HookStatus::NeedsReopen => Some(
            "The session started without hooks of its kind, so a reload can't add it. It loads \
             when the session is opened again.",
        ),
        HookStatus::Untrusted => Some("Its project isn't trusted, so it doesn't run."),
        _ => None,
    }
}

/// What `hook` runs, where, when, and with what.
fn contract(hook: &HookContract, home: Option<&std::path::Path>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mono = |text: String| {
        div()
            .font_family(theme.mono_font_family.clone())
            .child(text)
    };
    let kind = match hook.event {
        HookEvent::BeforeToolUse => "Blocking: it can stop the tool call",
        HookEvent::Unknown => "A kind this rho-ui doesn't know",
        _ => "Observing: it can't stop anything",
    };
    let tools = matches!(
        hook.event,
        HookEvent::BeforeToolUse | HookEvent::AfterToolUse
    )
    .then(|| match &hook.tools {
        HookTools::Matching { patterns } => patterns.join(", "),
        HookTools::All => "Every tool".to_owned(),
        _ => "Tools this rho-ui doesn't know".to_owned(),
    });
    let argv = v_flex().children(hook.command.iter().map(|arg| mono(quoted(arg))));
    let mut fields = DescriptionList::horizontal()
        .bordered(false)
        .columns(1)
        .label_width(rems(LABEL_REMS))
        .item("Kind", kind, 1);
    if let Some(tools) = tools {
        fields = fields.item("Tools", tools, 1);
    }
    fields = fields
        .item("Runs", argv.into_any_element(), 1)
        .item(
            "In",
            mono(tilde(&hook.working_directory, home)).into_any_element(),
            1,
        )
        .item("Timeout", took(Duration::from_millis(hook.timeout_ms)), 1);
    if !hook.environment.is_empty() {
        let names = mono(hook.environment.join(" ")).into_any_element();
        fields = fields.item("Gets", names, 1);
    }
    let warnings = hook.warnings.iter().filter_map(warning_line);
    v_flex()
        .gap_1p5()
        .children(status_note(hook.status).map(|note| {
            let color = match hook.status {
                HookStatus::Untrusted => theme.muted_foreground,
                _ => theme.warning,
            };
            div().text_color(color).child(note)
        }))
        .children(warnings.map(|line| div().text_color(theme.warning).child(line)))
        .child(fields)
        .into_any_element()
}

/// `arg` as a shell would need it, when it has a space or quote.
fn quoted(arg: &str) -> String {
    if arg.is_empty() || arg.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') {
        format!("'{}'", arg.replace('\'', r"'\''"))
    } else {
        arg.to_owned()
    }
}

/// The hooks' latest runs, latest first, once there are any.
fn recent_runs(activity: &[HookActivityRecord], cx: &App) -> Option<AnyElement> {
    if activity.is_empty() {
        return None;
    }
    let theme = cx.theme();
    let rows = activity.iter().rev().enumerate().map(|(ix, record)| {
        let (icon, word, color, reason) = match &record.outcome {
            HookOutcome::Continued => (Lucide::CircleCheck, "Let it go ahead", theme.success, None),
            HookOutcome::Denied { reason } => {
                (Lucide::Ban, "Stopped it", theme.warning, Some(reason))
            }
            HookOutcome::Observed => (Lucide::CircleCheck, "Ran", theme.muted_foreground, None),
            HookOutcome::Failed { reason } => {
                (Lucide::CircleX, "Failed", theme.danger, Some(reason))
            }
            HookOutcome::Dropped => (
                Lucide::CircleMinus,
                "Dropped an event",
                theme.muted_foreground,
                None,
            ),
            _ => (Lucide::Info, "Unknown", theme.muted_foreground, None),
        };
        let hook = match &record.hook {
            Some(hook) => div().font_weight(FontWeight::MEDIUM).child(hook.clone()),
            None => div().text_color(theme.muted_foreground).child("No hook"),
        };
        let took = record.duration_ms.map(|ms| took(Duration::from_millis(ms)));
        let head = h_flex()
            .gap_1p5()
            .child(hook.min_w_0().truncate())
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(event_name(record.event)),
            )
            .child(div().flex_1())
            .child(div().flex_none().text_xs().text_color(color).child(word))
            .children(took.map(|took| {
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(took)
            }));
        let cut = record.output_truncated.then(|| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Its output was cut short.")
        });
        h_flex()
            .id(SharedString::from(format!("hooks-run-{ix}")))
            .test_support()
            .items_start()
            .gap_2()
            .child(Icon::new(icon).small().text_color(color).mt_0p5())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(head)
                    .children(
                        reason
                            .map(|reason| div().text_xs().text_color(color).child(reason.clone())),
                    )
                    .children(cut),
            )
    });
    Some(
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child("Recent runs, latest first"),
            )
            .children(rows)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::quoted;

    /// An argument shows as a shell would need it: quoted when it is
    /// empty or holds a space or a quote, with a single quote escaped.
    #[test]
    fn an_argument_is_quoted_as_a_shell_needs_it() {
        for (arg, shown) in [
            ("--strict", "--strict"),
            ("", "''"),
            ("A turn ended", "'A turn ended'"),
            ("it's", r"'it'\''s'"),
            ("say \"hi\"", "'say \"hi\"'"),
        ] {
            assert_eq!(quoted(arg), shown, "{arg:?}");
        }
    }
}
