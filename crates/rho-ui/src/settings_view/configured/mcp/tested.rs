//! What a test of a server (Test connection, `rho/mcp/probe`) came to,
//! in words, and as the alert the dialog shows or the notification a
//! row's menu pushes: how it connected, or what stopped it, with the end
//! of what a command wrote to its standard error.

use gpui_kit::component::alert::AlertVariant;
use gpui_kit::component::{notification::Notification, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, App, IntoElement, ParentElement as _, SharedString, Styled as _};
use rho_ui_core::{McpProbeError, McpProbeOutcome};

use crate::{
    machines::MachineId,
    settings_view::configured::form::alerted,
    updates::{update_button, Remedy, UpdateRho},
};

/// How many tools a result names before it says how many more.
const TOOLS_NAMED: usize = 4;

/// How a test went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Good,
    /// It didn't start, for something the user can give it.
    Missing,
    Bad,
}

/// A test's result, in words.
#[derive(Clone, Debug)]
pub(super) struct Tested {
    tone: Tone,
    title: SharedString,
    text: SharedString,
    /// The end of what its command wrote to its standard error.
    tail: Option<SharedString>,
    /// It didn't start for want of an OAuth sign-in, which saving the
    /// dialog then starts.
    needs_sign_in: bool,
    /// The machine whose Rho is too old to test it.
    outdated: Option<MachineId>,
}

impl Tested {
    /// What `answer` says, for a server on `machine`, which a sentence
    /// names `place`.
    pub(super) fn of(
        answer: &Result<McpProbeOutcome, McpProbeError>,
        machine: &MachineId,
        place: &str,
    ) -> Self {
        let outcome = match answer {
            Ok(outcome) => outcome,
            Err(McpProbeError::TooOld) => {
                let why = format!("Rho on {place} is too old to test a server.");
                return Self {
                    outdated: Some(machine.clone()),
                    ..Self::bad("Not tested", why, None)
                };
            }
            Err(error) => return Self::bad("Not tested", error.to_string(), None),
        };
        match outcome {
            McpProbeOutcome::Connected {
                server_name,
                server_version,
                tools,
                elapsed_ms,
            } => {
                let mut parts = vec![format!("in {}", seconds(*elapsed_ms))];
                parts.extend(server_name.as_ref().map(|name| match server_version {
                    Some(version) => format!("{name} {version}"),
                    None => name.clone(),
                }));
                parts.push(tool_list(tools));
                Self {
                    tone: Tone::Good,
                    title: "Connected".into(),
                    text: parts.join(" · ").into(),
                    tail: None,
                    needs_sign_in: false,
                    outdated: None,
                }
            }
            McpProbeOutcome::NeedsSecret { missing } => {
                let names: Vec<&str> = missing.iter().map(|it| it.name.as_str()).collect();
                Self {
                    tone: Tone::Missing,
                    title: "Needs a value".into(),
                    text: format!(
                        "No value for {}, typed or stored on {place}.",
                        names.join(", ")
                    )
                    .into(),
                    tail: None,
                    needs_sign_in: false,
                    outdated: None,
                }
            }
            McpProbeOutcome::NeedsLogin { .. } => Self {
                tone: Tone::Missing,
                title: "Needs a sign-in".into(),
                text: "Sign it in from its row, or from Edit…".into(),
                tail: None,
                needs_sign_in: true,
                outdated: None,
            },
            McpProbeOutcome::SpawnFailed { error } => Self::bad("Couldn't start it", error, None),
            McpProbeOutcome::Exited {
                exit_code,
                stderr_tail,
            } => {
                let why = match exit_code {
                    Some(code) => format!("It exited with code {code} before it answered."),
                    None => "A signal ended it before it answered.".to_owned(),
                };
                Self::bad("It exited", why, stderr_tail.as_deref())
            }
            McpProbeOutcome::Failed { error, stderr_tail } => {
                Self::bad("Didn't connect", error, stderr_tail.as_deref())
            }
            McpProbeOutcome::TimedOut {
                limit_secs,
                stderr_tail,
            } => Self::bad(
                "Timed out",
                format!("It didn't list its tools within {limit_secs} s, as a session waits."),
                stderr_tail.as_deref(),
            ),
            _ => Self::bad(
                "Not understood",
                "Rho said something this rho-ui doesn't know. Update rho-ui.",
                None,
            ),
        }
    }

    /// Whether the server needs an OAuth sign-in to start.
    pub(super) fn needs_sign_in(&self) -> bool {
        self.needs_sign_in
    }

    /// A test that couldn't be sent: `place` is no longer connected.
    pub(super) fn unreachable(place: &str) -> Self {
        Self::bad("Not tested", format!("Not connected to {place}."), None)
    }

    fn bad(title: &str, text: impl Into<String>, tail: Option<&str>) -> Self {
        Self {
            tone: Tone::Bad,
            title: title.to_owned().into(),
            text: text.into().into(),
            tail: tail.map(|it| it.trim_end().to_owned().into()),
            needs_sign_in: false,
            outdated: None,
        }
    }

    /// Its alert, `id`, labelled with its title and text for tests.
    pub(super) fn alert(&self, id: &'static str, cx: &App) -> impl IntoElement {
        let variant = match self.tone {
            Tone::Good => AlertVariant::Success,
            Tone::Missing => AlertVariant::Warning,
            Tone::Bad => AlertVariant::Error,
        };
        // Kit has no block of preformatted output.
        let tail = self.tail.clone().map(|tail| {
            div()
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .child(tail)
        });
        // The dialog's save button signs it in, which says what to do.
        let alert = if self.needs_sign_in {
            alerted(id, variant, None, self.title.clone())
        } else {
            alerted(id, variant, Some(&self.title), self.text.clone())
        };
        let update = (self.outdated.as_ref()).map(|machine| UpdateRho::new(id, machine));
        v_flex()
            .gap_2()
            .child(alert)
            .children(tail)
            .children(update)
    }

    /// The notification a test of `server` from its row shows while it
    /// runs, which its result replaces.
    pub(super) fn running(server: &str) -> Notification {
        Notification::info("Connecting…")
            .title(format!("{server}: Testing"))
            .id1::<Self>(server.to_owned())
            .autohide(false)
    }

    /// Its notification, for a test of `server` from its row: one that
    /// went wrong stays until dismissed, as it may carry output to read.
    pub(super) fn notification(&self, server: &str, cx: &App) -> Notification {
        let title = format!("{server}: {}", self.title);
        let offered =
            (self.outdated.clone()).filter(|machine| Remedy::of(machine, cx) == Remedy::Dialog);
        let text = match &self.tail {
            Some(tail) => format!("{}\n{tail}", self.text),
            None => match self.outdated.as_ref().map(|it| Remedy::of(it, cx)) {
                Some(Remedy::ByHand(command)) => {
                    format!("{} Run {command} in a terminal there.", self.text)
                }
                _ => self.text.to_string(),
            },
        };
        let notification = match self.tone {
            Tone::Good => Notification::success(text),
            Tone::Missing => Notification::warning(text),
            Tone::Bad => Notification::error(text),
        };
        notification
            .title(title)
            .id1::<Self>(server.to_owned())
            .autohide(self.tone == Tone::Good)
            .when_some(offered, |notification, machine| {
                notification
                    .action(move |_, _, cx| update_button("mcp-tested-update", &machine, cx))
            })
    }
}

/// `ms` in seconds, to a tenth.
fn seconds(ms: u64) -> String {
    format!("{}.{} s", ms / 1000, ms % 1000 / 100)
}

/// How many tools, naming the first few.
fn tool_list(tools: &[String]) -> String {
    match tools.len() {
        0 => "no tools".to_owned(),
        count => {
            let named = tools[..count.min(TOOLS_NAMED)].join(", ");
            let more = if count > TOOLS_NAMED { ", …" } else { "" };
            let noun = if count == 1 { "tool" } else { "tools" };
            format!("{count} {noun}: {named}{more}")
        }
    }
}
