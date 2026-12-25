//! What an agent asks to do to another session, as an approval shows it.

use std::path::PathBuf;

use rho_protocol::{Operation, SessionControlAction};

use crate::{
    daemon::SessionId,
    visible::{visible, visible_line},
};

/// An approval to start, prompt, steer, stop or answer another session.
///
/// rho also asks to pause or remove a trigger this way, as [`Self::text`]
/// then says in rho's own words: nothing else in the request tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionControl {
    action: SessionControlAction,
    /// The session it acts on; `None` for one it starts.
    pub session: Option<SessionId>,
    /// That session's folder: `@machine:path` on another machine.
    pub folder: PathBuf,
    /// What it sends, whole, with each character that would hide or reorder
    /// others written as its code. An agent wrote it: it can say anything,
    /// also what reads like rho's own words.
    pub text: Option<String>,
}

/// Where a session is, as the machine that asks sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whereabouts {
    Here,
    Elsewhere,
}

impl SessionControl {
    /// What `operation` does to another session, if that is what it does.
    pub(crate) fn of(operation: &Operation) -> Option<Self> {
        let Operation::ControlSession {
            action,
            session,
            workspace,
            text,
        } = operation
        else {
            return None;
        };
        let folder = match workspace.to_str() {
            Some(path) => visible_line(path).into(),
            None => workspace.clone(),
        };
        Some(Self {
            action: *action,
            session: session.clone().map(SessionId::from),
            folder,
            text: text.as_deref().filter(|it| !it.is_empty()).map(visible),
        })
    }

    /// rho's own line, `reason`, for a request that sends `sent`. A trigger's
    /// quotes the whole prompt (`Every hour, as trigger ci: …`), which the
    /// agent wrote: the line points to it instead, as it shows below.
    pub(crate) fn own_line(reason: &str, sent: Option<&str>) -> String {
        // Last, or before why rho asks, in parentheses.
        let quoted = sent
            .filter(|sent| !sent.trim().is_empty())
            .and_then(|sent| {
                let quote = format!(": {sent}");
                let mut found = reason.rmatch_indices(&quote);
                found.find_map(|(at, _)| {
                    let (before, after) = (&reason[..at], &reason[at + quote.len()..]);
                    (after.is_empty() || after.starts_with(" (")).then_some((before, after))
                })
            });
        match quoted {
            Some((before, after)) => visible_line(&format!("{before}: the text below{after}")),
            None => visible_line(reason),
        }
    }

    /// The ID its own machine knows the session by, and where that is. rho
    /// names one on another machine `machine:id`; an ID holds no colon.
    pub(crate) fn acts_on(&self) -> Option<(&str, Whereabouts)> {
        let session = self.session.as_ref()?.as_str();
        if self.folder.to_string_lossy().starts_with('@') {
            let id = session.rsplit(':').next().unwrap_or(session);
            Some((id, Whereabouts::Elsewhere))
        } else {
            Some((session, Whereabouts::Here))
        }
    }

    /// The question, for a card that shows the session and folder under it.
    pub fn question(&self) -> &'static str {
        match self.action {
            SessionControlAction::New => "Start a new session?",
            SessionControlAction::Prompt => "Prompt this session?",
            SessionControlAction::Steer => "Steer this session?",
            SessionControlAction::Cancel => "Stop this session's turn?",
            SessionControlAction::Answer => "Answer this session's question?",
            // One a newer rho sends.
            _ => "Act on a session?",
        }
    }

    /// The question with where it goes, on its own, as in a list. `name` is
    /// the title of [`Self::session`], if the app knows it.
    pub fn title(&self, name: Option<&str>) -> String {
        let session = name.map_or_else(|| "a session".to_owned(), |name| format!("“{name}”"));
        let does = match self.action {
            SessionControlAction::New => "Start a new session".to_owned(),
            SessionControlAction::Prompt => format!("Prompt {session}"),
            SessionControlAction::Steer => format!("Steer {session}"),
            SessionControlAction::Cancel => format!("Stop the turn of {session}"),
            SessionControlAction::Answer => format!("Answer the question of {session}"),
            _ => format!("Act on {session}"),
        };
        format!("{does} in {}?", self.folder.display())
    }
}
