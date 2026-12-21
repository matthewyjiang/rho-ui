//! A grant owns both ends of a single, bounded handoff. Dropping it stops
//! the listener and cancels even a prompt waiting on the desktop executor.

use std::time::Duration;

use chrono::{DateTime, Local};
use gpui_kit::Task;
use rho_ui_core::{Entry, MAX_RESOURCE_TEXT_BYTES};
use tokio::sync::{mpsc, oneshot};

use super::{server::Listener, Line, Role, Snapshot};

pub(crate) const LIFETIME: Duration = Duration::from_hours(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    View,
    Prompt,
}

#[derive(Debug)]
pub(crate) enum Rejected {
    Closed,
    Busy,
}

pub(crate) struct Request {
    pub prompt: Option<String>,
    pub reply: oneshot::Sender<Result<Snapshot, Rejected>>,
}

pub(crate) struct Live {
    listener: Listener,
    access: Access,
    expires: DateTime<Local>,
    _pump: Task<()>,
}

impl Live {
    pub(crate) fn start(
        origin: &str,
        access: Access,
        pump: impl FnOnce(mpsc::Receiver<Request>) -> Task<()>,
    ) -> Result<Self, String> {
        let (send, receive) = mpsc::channel(1);
        let listener = Listener::start(origin, access, send)?;
        Ok(Self {
            listener,
            access,
            expires: Local::now() + LIFETIME,
            _pump: pump(receive),
        })
    }

    pub(crate) fn url(&self) -> &str {
        self.listener.url()
    }
    pub(crate) fn access(&self) -> Access {
        self.access
    }
    pub(crate) fn expires(&self) -> DateTime<Local> {
        self.expires
    }
    pub(crate) fn active(&self) -> bool {
        self.listener.active()
    }

    pub(crate) fn snapshot(&self, entries: &[Entry]) -> Snapshot {
        let mut messages = Vec::new();
        let mut truncated = false;
        // Keep each poll within the desktop's inline resource budget, charging
        // the row as well as the text so tiny messages are bounded too.
        let mut remaining = MAX_RESOURCE_TEXT_BYTES;
        for entry in entries.iter().rev() {
            let (role, text) = match entry {
                Entry::User(user) if user.origin().is_none() => (Role::User, user.text()),
                Entry::Agent(agent) => (Role::Assistant, agent.text()),
                _ => continue,
            };
            if text.is_empty() {
                continue;
            }
            remaining = remaining.saturating_sub(size_of::<Line>());
            let start = text.ceil_char_boundary(text.len().saturating_sub(remaining));
            if start < text.len() {
                messages.push(Line {
                    role,
                    text: text[start..].to_owned(),
                });
            }
            if start != 0 {
                truncated = true;
                break;
            }
            remaining -= text.len();
        }
        messages.reverse();
        Snapshot {
            messages,
            writable: self.access == Access::Prompt,
            truncated,
        }
    }
}
