//! What [`super::Daemon::list_sessions`] listed as text an app keeps across
//! runs, so it can show the last list until the daemon answers.

use std::{cmp::Reverse, collections::BTreeMap};

use rho_protocol::{DetailedSessionSummary, HolderRemoteSession, RemoteSessionSummary};
use serde::{Deserialize, Serialize};

use super::{SessionListing, SessionSummary};

/// One entry, as the daemon sends it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Entry {
    Session {
        #[serde(flatten)]
        row: Box<DetailedSessionSummary>,
        /// Its place among the sessions saved in the same second, which
        /// nothing else in the row orders.
        #[serde(default, skip_serializing_if = "is_first")]
        tie: usize,
    },
    Remote(Box<RemoteSessionSummary>),
    ByHolder(Box<HolderRemoteSession>),
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_first(tie: &usize) -> bool {
    *tie == 0
}

impl SessionListing {
    /// Each entry as text for [`Self::from_kept`], by a key of its own: a
    /// session's ID, or the address of one on another machine. Leaves out
    /// the messages and what the entry's work is doing. An entry in a folder
    /// whose name isn't text is left out.
    pub fn to_kept(&self) -> BTreeMap<String, String> {
        let mut last = None;
        let sessions = self.sessions.iter().map(|session| {
            let tie = match last {
                Some((updated, tie)) if updated == session.updated_at => tie + 1,
                _ => 0,
            };
            last = Some((session.updated_at, tie));
            let row = Box::new(session.to_wire());
            (session.id().to_string(), Entry::Session { row, tie })
        });
        let remote = self.remote.iter().map(|session| {
            let key = format!("{}/{}", session.address.machine, session.address.session);
            let mut session = session.clone();
            session.state = None;
            (key, Entry::Remote(Box::new(session)))
        });
        let by_holder = self.by_holder.iter().map(|session| {
            let key = format!("{}/{}", session.address.machine, session.address.session);
            let mut session = session.clone();
            session.state = None;
            (key, Entry::ByHolder(Box::new(session)))
        });
        sessions
            .chain(remote)
            .chain(by_holder)
            .filter_map(|(key, entry)| Some((key, serde_json::to_string(&entry).ok()?)))
            .collect()
    }

    /// The listing of the `kept` entries, without those this build can't
    /// read.
    pub fn from_kept<'a>(kept: impl IntoIterator<Item = &'a str>) -> Self {
        let mut listing = Self::default();
        let mut sessions = Vec::new();
        for entry in kept {
            match serde_json::from_str(entry) {
                Ok(Entry::Session { row, tie }) => {
                    sessions.push((SessionSummary::from_detailed(*row), tie));
                }
                Ok(Entry::Remote(session)) => listing.remote.push(*session),
                Ok(Entry::ByHolder(session)) => listing.by_holder.push(*session),
                Err(_) => {}
            }
        }
        sessions.sort_by_key(|(session, tie)| (Reverse(session.updated_at), *tie));
        listing.sessions = sessions.into_iter().map(|(session, _)| session).collect();
        listing
    }
}

impl SessionSummary {
    /// The row [`Self::from_detailed`] reads as this one, but for the
    /// session's first message.
    fn to_wire(&self) -> DetailedSessionSummary {
        let row = DetailedSessionSummary::new(
            rho_protocol::SessionSummary {
                session: self.id.to_wire(),
                cwd: self.cwd.clone(),
                added_dirs: self.added_dirs.clone(),
                title: self.title.clone(),
                first_user_message: None,
                last_user_message: None,
                updated_at: self.updated_at,
            },
            self.agent.clone(),
            self.parent.as_ref().map(super::SessionId::to_wire),
            self.mark.map(super::SessionMark::to_wire),
        )
        .with_parent_address(self.parent_address.clone())
        .with_started_by_machine(self.started_by_machine.clone());
        match self.runtime {
            Some(runtime) => row.on_engine(runtime.to_wire()),
            None => row,
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{DaemonId, JobState, MachineStarter, SessionAddress, SessionId};

    use super::*;
    use crate::{Runtime, SessionMark};

    /// What places a row comes back as it was listed, and no message or
    /// work is kept: a remembered row that said either would show a prompt
    /// or a turn that may be long gone.
    #[test]
    fn a_kept_list_places_its_rows_and_holds_no_message() {
        let daemon = DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a UUID");
        let address = |id: &str| SessionAddress::new(daemon.clone(), SessionId::new(id));
        let row = |id: &str, mark| SessionSummary {
            id: id.into(),
            cwd: "/w/app".into(),
            added_dirs: vec!["/w/lib".into()],
            title: Some("Ship \"it\"".to_owned()),
            first_message: None,
            updated_at: 7,
            agent: Some("lead".to_owned()),
            parent: Some("lead".into()),
            parent_address: Some(address("far")),
            started_by_machine: Some(MachineStarter::new(daemon.clone(), Some("grok".into()))),
            mark: Some(mark),
            runtime: Some(Runtime::ClaudeCode),
        };
        let mut remote = RemoteSessionSummary::new(
            address("r"),
            "mac",
            SessionId::new("lead"),
            "/Users/m".into(),
            9,
        );
        let mut held = HolderRemoteSession::new(address("h"), "mac", "grok", "/Users/m".into(), 9);
        let mut listing = SessionListing {
            sessions: vec![
                // Saved in one second, not in the order of their IDs.
                row("b", SessionMark::Snoozed { until: 2 }),
                row("a", SessionMark::Done { at: 1 }),
                row("c", SessionMark::Pinned { at: 3 }),
                row("d", SessionMark::Kept { at: 4 }),
            ],
            remote: vec![remote.clone()],
            by_holder: vec![held.clone()],
        };
        let kept = listing.to_kept();
        assert_eq!(
            SessionListing::from_kept(kept.values().map(String::as_str)),
            listing
        );

        let untitled = &mut listing.sessions[1];
        untitled.title = None;
        untitled.first_message = Some("my secret".to_owned());
        remote.state = Some(JobState::Running);
        held.state = Some(JobState::Running);
        listing.remote = vec![remote];
        listing.by_holder = vec![held];
        let again = listing.to_kept();
        assert!(!again["a"].contains("my secret"), "{}", again["a"]);
        let differ: Vec<&String> = again
            .keys()
            .filter(|key| again[*key] != kept[*key])
            .collect();
        assert_eq!(differ, ["a"], "work alone changes nothing kept");
    }

    /// An entry a newer build kept another way is passed by, not the list.
    #[test]
    fn an_entry_that_does_not_read_leaves_the_others() {
        let listing = SessionListing::from_kept([
            r#"{"novel":{}}"#,
            r#"{"session":{"session":"a","cwd":"/w","added_dirs":[],"updated_at":1,"newer":2}}"#,
            "",
        ]);
        let ids: Vec<&str> = (listing.sessions.iter())
            .map(|session| session.id().as_str())
            .collect();
        assert_eq!(ids, ["a"]);
    }
}
