//! Add server… and Edit…: one dialog over Settings for both, that writes
//! a server of the page's machine's `config.toml` through its daemon. It
//! takes a name, a command (with its folder and environment) or a URL
//! (with its headers); each value typed goes to that machine's credential
//! store, never into the file. Paste config… opens it filled in.
//!
//! The dialog says what a field lacks beside it once the user typed there
//! or tried to save; what the daemon refused, it says above its buttons.
//! Test connection starts the server as the fields hold it
//! (`rho/mcp/probe`), saving nothing; its result shows until a field
//! changes. A server it found needing an OAuth sign-in is saved, then
//! signed in ([`crate::mcp_sign_in`]).

mod keys;
mod values;
mod view;

use std::cell::Cell;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, Subscription, Task, Window};
use rho_ui_core::{
    Became, DraftProblem, McpEditError, McpRuns, McpSave, McpServerDraft, McpServerEntry,
};

use super::tested::Tested;
use crate::settings_view::configured::form::Tried;
use crate::settings_view::exit::{self, Exit, Leaves};
use crate::settings_view::settle::{self, Reading, Saves, Settles, Trouble, DISCONNECTED};
use crate::{
    auths::Auths,
    configured::{Configured, Lacking},
    machines::MachineId,
    mcp_sign_in,
    mcp_status::McpStatus,
};
use values::{Held, Rows, Source};

/// The dialog's width, in rems so it follows the UI scale: room for a
/// variable's name, where its value comes from, and the value.
const WIDTH_REMS: f32 = 38.;

/// The width of the form's labels, in rems.
const LABEL_REMS: f32 = 6.;

/// Where the dialog writes: the page's machine and its `config.toml`.
#[derive(Clone)]
pub(super) struct Where {
    pub(super) machine: MachineId,
    /// The machine, as a sentence names it.
    pub(super) place: String,
    /// The names its servers have, which a new one can't take.
    pub(super) taken: Vec<String>,
    pub(super) configured: Entity<Configured>,
    pub(super) auths: Entity<Auths>,
    /// The MCP mark of the session on screen, when it runs on the
    /// machine, which reads its servers again once one signs in.
    pub(super) session: Option<Entity<McpStatus>>,
}

impl Where {
    /// Signs server `identity` in, then reads the servers again, here and
    /// in the session on screen, which rho starts it again in.
    pub(super) fn sign_in(&self, identity: &str, window: &mut Window, cx: &mut App) {
        let (machine, configured, session) = (
            self.machine.clone(),
            self.configured.clone(),
            self.session.clone(),
        );
        let after = move |_: &mut Window, cx: &mut App| {
            configured.update(cx, |configured, cx| configured.reread(&machine, cx));
            if let Some(session) = &session {
                session.update(cx, McpStatus::refresh);
            }
        };
        mcp_sign_in::open(&self.auths, &self.machine, identity, after, window, cx);
    }
}

/// What the dialog opens on.
pub(super) enum Opened {
    /// A new server: empty, or as pasted.
    Add(McpServerDraft),
    /// A server of `config.toml`, `missing` naming the stored values it
    /// lacks.
    Edit {
        draft: McpServerDraft,
        missing: Lacking,
    },
}

/// A server as a save sends it.
pub(super) struct Sent {
    draft: McpServerDraft,
    /// Whether saving it signs in to it after.
    signs_in: bool,
}

/// Where Test connection stands.
enum Test {
    Idle,
    /// On its way; dropping it, as an edit does, drops its answer.
    Running {
        _task: Task<()>,
    },
    Said(Tested),
}

/// The dialog's content.
pub(super) struct ServerForm {
    target: Where,
    save: McpSave,
    /// The draft it opened on, or that a save of it left in `config.toml`,
    /// which keeps the fields the form doesn't show.
    base: McpServerDraft,
    name: Entity<InputState>,
    runs: McpRuns,
    command: Entity<InputState>,
    folder: Entity<InputState>,
    url: Entity<InputState>,
    env: Rows,
    headers: Rows,
    saves: Saves<Sent, McpEditError>,
    /// Whether Save or Test connection was tried, after which every
    /// problem shows.
    tried: Tried,
    exit: Exit,
    test: Test,
    checking: Option<Task<()>>,
    blocked: Vec<String>,
    _edits: Vec<Subscription>,
}

/// Opens the dialog over Settings, its first empty field focused.
pub(super) fn open(target: Where, opened: Opened, window: &mut Window, cx: &mut App) {
    let title = match &opened {
        Opened::Add(_) => format!("Add MCP server on {}", target.place),
        Opened::Edit { draft, .. } => format!("Edit {} on {}", draft.identity, target.place),
    };
    let view = cx.new(|cx| ServerForm::new(target, opened, window, cx));
    let focus = view.read(cx).first_focus(cx);
    let initial_focus = Cell::new(true);
    exit::open(view, window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus_handle(cx).focus(window, cx);
        }
        dialog
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
    });
}

impl Leaves for ServerForm {
    fn exit(&mut self) -> &mut Exit {
        &mut self.exit
    }

    fn is_saving(&self) -> bool {
        self.saves.is_saving()
    }

    fn stop(&mut self) {
        self.checking = None;
        self.saves.stop();
    }
}

impl Settles for ServerForm {
    type Sent = Sent;
    type Now = Vec<McpServerEntry>;
    /// The keys to store, then those to delete.
    type Base = (Vec<String>, Vec<String>);
    type Conflict = McpEditError;

    const NOUN: &'static str = "server";

    fn saves(&mut self) -> &mut Saves<Sent, McpEditError> {
        &mut self.saves
    }

    fn look(&self, _: &Sent, cx: &mut App) -> Option<Reading<Vec<McpServerEntry>>> {
        let target = &self.target;
        target.configured.update(cx, |configured, cx| {
            configured.read_mcp_servers(&target.machine, cx)
        })
    }

    fn became(&self, sent: &Sent, now: Vec<McpServerEntry>) -> Became<Self::Base, McpEditError> {
        sent.draft.became(&now)
    }

    fn go_on_from(
        &mut self,
        (store, delete): Self::Base,
        sent: Sent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let edited = self.draft(cx) != sent.draft;
        let title = if store.is_empty() {
            "Old key not deleted"
        } else {
            "Key not stored"
        };
        let left: Vec<_> = [("stored", store), ("deleted", delete)]
            .into_iter()
            .filter(|(_, keys)| !keys.is_empty())
            .map(|(did, keys)| format!("{did} {}", keys.join(", ")))
            .collect();
        let unsaved = edited || !left.is_empty();
        if !unsaved {
            self.after_save(&sent, window, cx);
        }
        self.landed(sent.draft, window, cx);
        let target = &self.target;
        target
            .configured
            .update(cx, |configured, cx| configured.reread(&target.machine, cx));
        if !left.is_empty() {
            let left = left.join(" and ");
            let why = format!("The connection dropped before Rho {left}. Save again.");
            settle::say(self, Trouble::Keys(title, why.into()), window, cx);
        }
        unsaved
    }

    /// The save that landed may have taken a value this one counts on.
    fn asks_first(&self, cx: &App) -> bool {
        self.rows().has_blank(cx)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let draft = self.draft(cx);
        if !self.problems(&draft).is_empty() {
            self.tried = Tried::Yes;
            cx.notify();
            return;
        }
        self.check_keys(draft, window, cx);
    }
}

impl ServerForm {
    fn busy(&self) -> bool {
        self.saves.is_busy() || self.checking.is_some()
    }

    fn save_checked(
        &mut self,
        draft: McpServerDraft,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (machine, save) = (&self.target.machine, self.save);
        let sent = Sent {
            draft: draft.clone(),
            signs_in: self.signs_in(),
        };
        let task = self.target.configured.update(cx, |configured, cx| {
            configured.save_mcp_server(machine, draft, save, cx)
        });
        let Some(task) = task else {
            let said = if self.target.configured.read(cx).mcp_busy(machine) {
                let place = &self.target.place;
                format!("Another change on {place} is on its way; save once it lands.").into()
            } else {
                DISCONNECTED.into()
            };
            settle::say(self, Trouble::Refused(said), window, cx);
            return;
        };
        self.saves
            .keep_lost_if(|lost| lost.draft.identity == sent.draft.identity);
        settle::sent(
            self,
            task,
            sent,
            window,
            cx,
            |this, keys, sent, window, cx| {
                if this.exit.is_closed() {
                    return;
                }
                if let Some((title, why)) = keys {
                    this.landed(sent.draft, window, cx);
                    settle::say(this, Trouble::Keys(title, why), window, cx);
                } else {
                    this.after_save(&sent, window, cx);
                    exit::close(this, window, cx);
                }
            },
        );
    }

    fn new(target: Where, opened: Opened, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let (save, base, missing) = match opened {
            Opened::Add(draft) => (McpSave::Add, draft, Lacking::new()),
            Opened::Edit { draft, missing } => (McpSave::Edit, draft, missing),
        };
        let input =
            |text: &str, placeholder: &str, window: &mut Window, cx: &mut Context<'_, Self>| {
                let (text, placeholder) = (text.to_owned(), placeholder.to_owned());
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .default_value(text)
                })
            };
        let name = input(&base.identity, "docs", window, cx);
        let command = input(&base.command, "npx -y @acme/docs-mcp", window, cx);
        let folder = input(&base.folder, "The session's folder", window, cx);
        let url = input(&base.url, "https://mcp.example.com/mcp", window, cx);
        let follows = settle::follow(&target.configured, window, cx);
        // A save says which keys it left the server without before it answers.
        let lacks = cx.observe_in(
            &target.configured,
            window,
            |this: &mut Self, _, window, cx| {
                this.lack(window, cx);
            },
        );
        let edits = [&name, &command, &folder, &url]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this: &mut Self, _, event, window, cx| {
                    this.typed(event, window, cx);
                })
            })
            .chain([follows, lacks])
            .collect();
        // Both lists are kept, so switching how it runs and back loses
        // nothing; the draft's values are those of how it runs.
        let (env, headers) = match base.runs {
            McpRuns::Command => (&base.values[..], &[][..]),
            McpRuns::Url => (&[][..], &base.values[..]),
        };
        let env = Rows::new(env, &missing, save, window, cx);
        let headers = Rows::new(headers, &missing, save, window, cx);
        Self {
            target,
            save,
            runs: base.runs,
            base,
            name,
            command,
            folder,
            url,
            env,
            headers,
            saves: Saves::default(),
            tried: Tried::Not,
            exit: Exit::default(),
            test: Test::Idle,
            checking: None,
            blocked: Vec::new(),
            _edits: edits,
        }
    }

    /// The field to type in first: the name, unless it's there, then a
    /// value a session found missing, then the command or URL.
    fn first_focus(&self, cx: &App) -> Entity<InputState> {
        if self.save == McpSave::Add && self.name.read(cx).value().is_empty() {
            return self.name.clone();
        }
        if let Some(missing) = self.rows().missing() {
            return missing;
        }
        match self.runs {
            McpRuns::Command => self.command.clone(),
            McpRuns::Url => self.url.clone(),
        }
    }

    /// What `event` in one of the text fields does: Enter saves.
    fn typed(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        match event {
            InputEvent::Change => self.edited(cx),
            InputEvent::PressEnter { .. } => settle::save(self, window, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    /// A field changed: what the daemon said of the last save no longer
    /// applies.
    fn edited(&mut self, cx: &mut Context<'_, Self>) {
        // A test's result is of what the fields held then.
        self.checking = None;
        self.blocked.clear();
        self.test = Test::Idle;
        self.saves.edited();
        cx.notify();
    }

    fn rows(&self) -> &Rows {
        match self.runs {
            McpRuns::Command => &self.env,
            McpRuns::Url => &self.headers,
        }
    }

    fn rows_mut(&mut self) -> &mut Rows {
        match self.runs {
            McpRuns::Command => &mut self.env,
            McpRuns::Url => &mut self.headers,
        }
    }

    fn add_value(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let rows = match self.runs {
            McpRuns::Command => &mut self.env,
            McpRuns::Url => &mut self.headers,
        };
        // `rows_mut` would borrow all of `self`, which `push` needs a
        // window and context beside.
        rows.push("", Source::Value, "", Held::Nothing, window, cx);
        self.edited(cx);
    }

    fn remove_value(&mut self, key: usize, cx: &mut Context<'_, Self>) {
        self.rows_mut().remove(key);
        self.edited(cx);
    }

    fn set_from(&mut self, key: usize, from: Source, cx: &mut Context<'_, Self>) {
        if let Some(row) = self.rows_mut().row_mut(key) {
            row.set_from(from);
        }
        self.edited(cx);
    }

    /// The server as the fields hold it.
    fn draft(&self, cx: &App) -> McpServerDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut draft = self.base.clone();
        text(&self.name).trim().clone_into(&mut draft.identity);
        draft.runs = self.runs;
        draft.command = text(&self.command);
        draft.folder = text(&self.folder);
        draft.url = text(&self.url);
        draft.values = self.rows().values(cx);
        draft
    }

    fn problems(&self, draft: &McpServerDraft) -> Vec<DraftProblem> {
        let adding = self.save == McpSave::Add;
        draft.problems(|name| adding && self.target.taken.iter().any(|it| it == name))
    }

    /// All of `sent` is saved: signs in, if that was to follow.
    fn after_save(&self, sent: &Sent, window: &mut Window, cx: &mut Context<'_, Self>) {
        crate::view_focus::secret_over(cx);
        if sent.signs_in {
            let (target, identity) = (self.target.clone(), sent.draft.identity.clone());
            window.defer(cx, move |window, cx| {
                target.sign_in(&identity, window, cx);
            });
        }
    }

    /// `sent` is in `config.toml`, though maybe not every key is stored: the
    /// next save goes over it.
    fn landed(&mut self, sent: McpServerDraft, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.saves.forget();
        self.save = McpSave::Edit;
        let (now, other) = match sent.runs {
            McpRuns::Command => (&mut self.env, &mut self.headers),
            McpRuns::Url => (&mut self.headers, &mut self.env),
        };
        now.landed(&sent.values, window, cx);
        other.leave(window, cx);
        self.base = sent.landed();
    }

    /// Has no row say that a value is stored which saves left the server
    /// without.
    fn lack(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let configured = self.target.configured.read(cx);
        let identity = self.name.read(cx).value();
        let lacking = configured.mcp_lacking(&self.target.machine, identity.trim());
        self.rows_mut().lack(&lacking, window, cx);
    }

    /// Whether saving signs the server in after, as Test connection found
    /// it needs a sign-in.
    fn signs_in(&self) -> bool {
        matches!(&self.test, Test::Said(tested) if tested.needs_sign_in())
    }

    /// Starts the server as the fields hold it (`rho/mcp/probe`), unless it
    /// lacks what it needs to start, which then shows by its fields. Its
    /// answer shows until a field changes.
    fn test_connection(&mut self, cx: &mut Context<'_, Self>) {
        let draft = self.draft(cx);
        if !draft.start_problems().is_empty() {
            self.tried = Tried::Yes;
            cx.notify();
            return;
        }
        self.blocked.clear();
        let target = &self.target;
        let Some(daemon) = target
            .configured
            .read(cx)
            .mcp_daemon(&target.machine)
            .cloned()
        else {
            self.test = Test::Said(Tested::unreachable(&target.place));
            cx.notify();
            return;
        };
        let place = self.target.place.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = daemon.probe_mcp_draft(&draft).await;
            let _ = this.update(cx, |this, cx| {
                this.test = match answer {
                    Err(rho_ui_core::McpProbeError::StoredKeys(keys)) => {
                        this.blocked = keys;
                        Test::Idle
                    }
                    answer => Test::Said(Tested::of(&answer, &this.target.machine, &place)),
                };
                cx.notify();
            });
        });
        self.test = Test::Running { _task: task };
        cx.notify();
    }

    fn set_runs(&mut self, runs: McpRuns, cx: &mut Context<'_, Self>) {
        self.runs = runs;
        self.edited(cx);
    }
}
