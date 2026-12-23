//! A draft as it is kept across runs ([`crate::unsent`]): where it starts,
//! its settings and its message. One from an earlier run is asleep until it
//! is shown: only then does it open a session, which starts the MCP servers
//! of its project, and read its files again.

use std::path::{Path, PathBuf};

use gpui_kit::{App, Context, Window};
use rho_ui_core::{
    platform, Daemon, Kind, OptionChange, PermissionMode, Runtime, Session, SessionOptions,
    StartedSessionDefaults,
};
use serde::{Deserialize, Serialize};

use super::{Continued, DraftView, Kept, Picked, SessionState};
use crate::{
    machines::{MachineId, Place},
    project_picker::{Pick, Start},
    unsent::Message,
    workspaces::WorkspaceRef,
};

/// A path's bytes, as a path needn't be UTF-8.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SavedPath(Vec<u8>);

impl SavedPath {
    fn new(path: &Path) -> Self {
        Self(platform::path_to_bytes(path.as_os_str()))
    }

    fn path(&self) -> PathBuf {
        platform::path_from_bytes(&self.0)
    }
}

/// A [`Continued`] lead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SavedLead {
    machine: String,
    folder: SavedPath,
    runtime: Runtime,
    mode: Option<PermissionMode>,
}

/// Where a draft starts and its settings, as JSON in the database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedDraft {
    kind: Kind,
    /// A session's draft's folder; `None` in no project, or for a lead.
    folder: Option<SavedPath>,
    /// The lead a lead's draft goes on from.
    continued: Option<SavedLead>,
    /// The projects it reaches besides, or a lead's draft picked, each by
    /// its machine.
    projects: Vec<(String, SavedPath)>,
    /// What it runs on, which its last session's settings needn't be from.
    runtime: Runtime,
    runtime_picked: bool,
    picked: Picked,
    settings: Kept,
}

impl Default for SavedDraft {
    fn default() -> Self {
        Self {
            kind: Kind::Session,
            folder: None,
            continued: None,
            projects: Vec::new(),
            runtime: Runtime::Rho,
            runtime_picked: false,
            picked: Picked::default(),
            settings: Kept::default(),
        }
    }
}

impl SavedDraft {
    pub(crate) fn kind(&self) -> Kind {
        self.kind
    }

    /// Where it starts, on `machine`.
    pub(crate) fn start(&self, machine: &MachineId) -> Pick {
        match &self.folder {
            Some(folder) => Pick::Folder(Place::new(machine.clone(), folder.path())),
            None => Pick::NoProject(machine.clone()),
        }
    }
}

impl DraftView {
    /// The draft to keep, if it has a message and wasn't sent.
    pub(crate) fn unsent(&self, cx: &App) -> Option<(SavedDraft, Message)> {
        match &self.state {
            SessionState::Started => None,
            SessionState::Asleep(kept) => Some(kept.as_ref().clone()),
            SessionState::Open { .. } | SessionState::Opening | SessionState::Failed => {
                let message = self.composer.read(cx).unsent(cx)?;
                Some((self.saved(cx), message))
            }
        }
    }

    /// Where the draft starts and its settings.
    pub(crate) fn saved(&self, cx: &App) -> SavedDraft {
        let picker = self.picker.read(cx);
        let workspaces = self.workspaces.read(cx);
        let projects = picker.checked_projects(cx).into_iter().map(|ix| {
            let place = workspaces.get(ix).place();
            (place.machine.to_string(), SavedPath::new(&place.path))
        });
        let folder =
            (picker.current(cx).and_then(Pick::folder)).filter(|_| self.kind == Kind::Session);
        let continued = self.continued.as_ref().map(|lead| SavedLead {
            machine: lead.folder.machine.to_string(),
            folder: SavedPath::new(&lead.folder.path),
            runtime: lead.runtime,
            mode: lead.mode,
        });
        SavedDraft {
            kind: self.kind,
            folder: folder.map(|at| SavedPath::new(&at.path)),
            continued,
            projects: projects.collect(),
            runtime: self.runtime,
            runtime_picked: self.runtime_picked,
            picked: self.picked.clone(),
            settings: self.shown(cx),
        }
    }

    /// Makes this new draft on `machine` the `draft` an earlier run left
    /// with `message`, asleep.
    pub(crate) fn restore(
        &mut self,
        machine: &MachineId,
        draft: SavedDraft,
        message: Message,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let start = draft.start(machine);
        let projects: Vec<usize> = draft
            .projects
            .iter()
            .map(|(machine, path)| {
                let place = Place::new(MachineId::from(machine.as_str()), path.path());
                WorkspaceRef::new(&self.workspaces, &place, cx).index()
            })
            .collect();
        match (draft.kind, &draft.continued) {
            (Kind::Session, _) => {
                let start = Start {
                    pick: start,
                    added: projects,
                };
                self.picker
                    .update(cx, |picker, cx| picker.set_current(start, window, cx));
            }
            (Kind::Lead, Some(lead)) => {
                let machine = MachineId::from(lead.machine.as_str());
                let lead = Continued {
                    folder: Place::new(machine, lead.folder.path()),
                    runtime: lead.runtime,
                    mode: lead.mode,
                };
                self.continue_lead(lead, projects, window, cx);
            }
            (Kind::Lead, None) => self
                .picker
                .update(cx, |picker, cx| picker.set_picks(projects, window, cx)),
        }
        self.set_runtime(draft.runtime, window, cx);
        self.runtime_picked = draft.runtime_picked;
        self.picked.clone_from(&draft.picked);
        self.kept = draft.settings.clone();
        self.restored = Some(draft.settings.clone());
        self.state = SessionState::Asleep(Box::new((draft, message)));
        cx.notify();
    }

    /// Whether the draft is as an earlier run left it, not shown yet.
    pub(crate) fn asleep(&self) -> bool {
        matches!(self.state, SessionState::Asleep(_))
    }

    /// Puts the message in the composer as the draft is first shown; says
    /// whether it was asleep, and so needs its session.
    pub(crate) fn wake(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if !self.asleep() {
            return false;
        }
        let state = std::mem::replace(&mut self.state, SessionState::Opening);
        let SessionState::Asleep(kept) = state else {
            return false;
        };
        let (_, message) = *kept;
        self.composer
            .update(cx, |composer, cx| composer.put_back(message, window, cx));
        cx.notify();
        true
    }

    /// Whether the first message is on its way.
    pub(crate) fn sending(&self) -> bool {
        self.queued.is_some() || self.launching.is_some()
    }

    /// The settings an earlier run left, for the first session the draft
    /// opens in this one, unless they are another runtime's.
    pub(crate) fn restored_settings(&self) -> Option<Kept> {
        let restored = self.restored.as_ref();
        restored
            .filter(|kept| kept.runtime == self.runtime)
            .cloned()
    }
}

impl Kept {
    /// Whether a session with `options` runs a message as these settings
    /// showed it: in the same mode, on the same model.
    pub(super) fn fits(&self, options: Option<&SessionOptions>) -> bool {
        let mode = options.and_then(SessionOptions::permission_mode);
        let model = options.map(|options| options.model().current());
        (self.mode).is_none_or(|kept| mode.is_some_and(|now| now.current() == kept))
            && (self.model.as_ref()).is_none_or(|kept| model == Some(kept))
    }

    /// Gives `session`, just opened with its runtime and options, the rest
    /// of these settings. One the daemon refuses, as a model no longer on
    /// offer, stays as it opened, which the draft's controls show.
    pub(crate) async fn give(&self, daemon: &Daemon, session: &mut Session) {
        let changes: [fn(&Self, &SessionOptions) -> Option<OptionChange>; 4] = [
            |kept, now| {
                let model = kept.model.clone()?;
                (*now.model().current() != model).then_some(OptionChange::Model(model))
            },
            |kept, now| {
                let level = kept.reasoning?;
                (now.reasoning()?.current() != level).then_some(OptionChange::Reasoning(level))
            },
            |kept, now| {
                let fast = kept.fast_mode?;
                (now.fast_mode()? != fast).then_some(OptionChange::FastMode(fast))
            },
            |kept, now| {
                let mode = kept.mode?;
                (now.permission_mode()?.current() != mode)
                    .then_some(OptionChange::PermissionMode(mode))
            },
        ];
        // In turn: a model has its own levels.
        for change in changes {
            let Some(change) = session.options().and_then(|now| change(self, now)) else {
                continue;
            };
            if let Ok(options) = daemon.set_option(session.id(), change).await {
                session.set_options(options);
            }
        }
        if let Some(started) = &self.started {
            let current = StartedSessionDefaults::of_new(session.agent(), self.runtime);
            let _ = daemon
                .match_started_session_defaults(session.id(), &current, started)
                .await;
        }
    }
}
