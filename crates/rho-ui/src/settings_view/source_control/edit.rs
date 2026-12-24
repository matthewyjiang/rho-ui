//! Add forge… and Edit…: one dialog over Settings for both, that writes a
//! forge of the page's machine's `config.toml` through its daemon. It
//! takes the host, and the `gh` or the adapter that serves it, with the
//! names of the variables an adapter gets, never their values.
//!
//! A save makes that machine run a program as its user, so only the
//! dialog's own button saves: not Enter in a field, which a dialog that
//! opened filled in would take too easily. The dialog says so of an
//! adapter, which is any program at all.
//!
//! It says what a field lacks beside it once the user typed there or tried
//! to save; what the daemon refused, it says above its buttons.

mod view;

use std::cell::Cell;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, Subscription, Window};
use rho_ui_core::{
    forge_host, Became, ForgeDraft, ForgeEditError, ForgeProblem, ForgeServer, ForgeVariable,
    TableEntry,
};

use crate::settings_view::configured::form::Tried;
use crate::settings_view::exit::{self, Exit, Leaves};
use crate::settings_view::settle::{self, Reading, Saves, Settles, Trouble, DISCONNECTED};
use crate::{forge::Forges, machines::MachineId};

/// The dialog's width, in rems: room for a command line, as the MCP
/// server's dialog has.
const WIDTH_REMS: f32 = 38.;

/// The width of the form's labels, in rems: "Environment".
const LABEL_REMS: f32 = 6.;

/// Where the dialog writes: the page's machine.
#[derive(Clone)]
pub(super) struct Where {
    pub(super) machine: MachineId,
    /// The machine, as a sentence names it.
    pub(super) place: String,
    pub(super) forges: Entity<Forges>,
}

/// One variable an adapter gets.
struct Row {
    /// Tells it from the others, for its elements' ids.
    key: usize,
    name: Entity<InputState>,
    source: Entity<InputState>,
    _edits: [Subscription; 2],
}

/// The dialog's content.
struct ForgeForm {
    target: Where,
    /// The draft it opened on, or that a save it lost the answer to left,
    /// which keeps the fields the form doesn't show.
    base: ForgeDraft,
    host: Entity<InputState>,
    /// What was picked to serve the host ([`ForgeDraft::served_by`]).
    server: ForgeServer,
    gh: Entity<InputState>,
    command: Entity<InputState>,
    variables: Vec<Row>,
    next_key: usize,
    saves: Saves<ForgeDraft, ForgeEditError>,
    /// Whether Save was tried, after which every problem shows.
    tried: Tried,
    exit: Exit,
    /// The host it opened on, if that came from a pull request's link.
    linked: Option<String>,
    _edits: Vec<Subscription>,
}

/// Opens the dialog on `draft`, its first field to fill in focused.
pub(super) fn open(target: Where, draft: ForgeDraft, window: &mut Window, cx: &mut App) {
    show(target, draft, None, window, cx);
}

/// Opens the dialog to add a forge for `host`, which a pull request's link
/// names: not one the person typed, so the dialog says what `gh` sends it.
pub(super) fn open_linked(target: Where, host: &str, window: &mut Window, cx: &mut App) {
    let linked = Some(host.to_owned());
    show(target, ForgeDraft::for_host(host), linked, window, cx);
}

fn show(
    target: Where,
    draft: ForgeDraft,
    linked: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    // The page may have been open a while.
    target.forges.update(cx, |forges, cx| {
        forges.follow_config(&target.machine, cx);
    });
    let title = if draft.is_new() {
        format!("Add forge on {}", target.place)
    } else {
        format!("Edit {} on {}", draft.host, target.place)
    };
    let view = cx.new(|cx| ForgeForm::new(target, draft, linked, window, cx));
    let focus = view.read(cx).first_focus();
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

impl Leaves for ForgeForm {
    fn exit(&mut self) -> &mut Exit {
        &mut self.exit
    }

    fn is_saving(&self) -> bool {
        self.saves.is_saving()
    }

    fn stop(&mut self) {
        self.saves.stop();
    }
}

impl Settles for ForgeForm {
    type Sent = ForgeDraft;
    type Now = Vec<TableEntry>;
    type Base = ForgeDraft;
    type Conflict = ForgeEditError;

    const NOUN: &'static str = "forge";

    fn saves(&mut self) -> &mut Saves<ForgeDraft, ForgeEditError> {
        &mut self.saves
    }

    fn look(&self, _: &ForgeDraft, cx: &mut App) -> Option<Reading<Vec<TableEntry>>> {
        let target = &self.target;
        target
            .forges
            .update(cx, |forges, cx| forges.read_entries(&target.machine, cx))
    }

    fn became(
        &self,
        sent: &ForgeDraft,
        now: Vec<TableEntry>,
    ) -> Became<ForgeDraft, ForgeEditError> {
        sent.became(&now)
    }

    fn go_on_from(
        &mut self,
        base: ForgeDraft,
        sent: ForgeDraft,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let edited = self.draft(cx) != sent;
        self.base = base;
        let target = &self.target;
        target
            .forges
            .update(cx, |forges, cx| forges.follow_config(&target.machine, cx));
        edited
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // Now, or leaving the field later would look like an edit since.
        self.host_from_url(window, cx);
        let draft = self.draft(cx);
        if !self.problems(&draft, cx).is_empty() {
            // Over a save that was refused, whose host someone took.
            exit::take_back(self, window, cx);
            self.tried = Tried::Yes;
            cx.notify();
            return;
        }
        let target = &self.target;
        let sent = draft.clone();
        let answer = target
            .forges
            .update(cx, |forges, cx| forges.save(&target.machine, draft, cx));
        match answer {
            Some(answer) => {
                settle::sent(self, answer, sent, window, cx, |this, (), _, window, cx| {
                    exit::close(this, window, cx);
                });
            }
            None => settle::say(self, Trouble::Refused(DISCONNECTED.into()), window, cx),
        }
    }
}

impl ForgeForm {
    fn new(
        target: Where,
        base: ForgeDraft,
        linked: Option<String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let host = input(&base.host, "git.example.com", window, cx);
        let gh = input(&base.gh, "gh", window, cx);
        let command = input(
            &base.command,
            "rho-forge-gitea --url https://git.example.com",
            window,
            cx,
        );
        let mut edits: Vec<Subscription> = [&host, &gh, &command]
            .into_iter()
            .map(|input| follow(input, cx))
            .collect();
        edits.push(
            cx.subscribe_in(&host, window, |this, _, event, window, cx| {
                if let InputEvent::Blur = event {
                    this.host_from_url(window, cx);
                }
            }),
        );
        // Which hosts are taken.
        edits.push(cx.observe(&target.forges, |_, _, cx| cx.notify()));
        edits.push(settle::follow(&target.forges, window, cx));
        let mut form = Self {
            target,
            server: base.server,
            host,
            gh,
            command,
            variables: Vec::new(),
            next_key: 0,
            saves: Saves::default(),
            tried: Tried::Not,
            exit: Exit::default(),
            linked,
            _edits: edits,
            base,
        };
        for variable in form.base.variables.clone() {
            form.push_variable(&variable, window, cx);
        }
        form
    }

    /// The field to type in first: the host, unless it's there, then what
    /// serves it.
    fn first_focus(&self) -> Entity<InputState> {
        if self.base.host.is_empty() {
            return self.host.clone();
        }
        match self.server {
            ForgeServer::Gh => self.gh.clone(),
            ForgeServer::Adapter => self.command.clone(),
        }
    }

    /// Shows the host alone once the user leaves a URL there, as a save
    /// takes it.
    fn host_from_url(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let typed = self.host.read(cx).value();
        let host = forge_host(&typed);
        if typed.contains("://") && host != typed.as_ref() {
            self.host
                .update(cx, |input, cx| input.set_value(host, window, cx));
            cx.notify();
        }
    }

    /// A field changed: why the last save didn't land no longer applies.
    fn edited(&mut self, cx: &mut Context<'_, Self>) {
        self.saves.edited();
        cx.notify();
    }

    fn set_server(&mut self, server: ForgeServer, cx: &mut Context<'_, Self>) {
        self.server = server;
        self.edited(cx);
    }

    fn push_variable(
        &mut self,
        variable: &ForgeVariable,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // The same name twice reads as one: the field says so empty.
        let source = if variable.source == variable.name {
            ""
        } else {
            &variable.source
        };
        let name = input(&variable.name, "GITEA_TOKEN", window, cx);
        let source = input(source, "Same name", window, cx);
        self.variables.push(Row {
            key: self.next_key,
            _edits: [follow(&name, cx), follow(&source, cx)],
            name,
            source,
        });
        self.next_key += 1;
    }

    fn add_variable(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.push_variable(&ForgeVariable::default(), window, cx);
        if let Some(row) = self.variables.last() {
            row.name.focus_handle(cx).focus(window, cx);
        }
        self.edited(cx);
    }

    fn remove_variable(&mut self, key: usize, cx: &mut Context<'_, Self>) {
        self.variables.retain(|row| row.key != key);
        self.edited(cx);
    }

    /// The forge as the fields hold it.
    fn draft(&self, cx: &App) -> ForgeDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut draft = self.base.clone();
        draft.host = text(&self.host);
        draft.server = self.server;
        draft.gh = text(&self.gh);
        draft.command = text(&self.command);
        draft.variables = self
            .variables
            .iter()
            .map(|row| ForgeVariable {
                name: text(&row.name),
                source: text(&row.source),
            })
            .collect();
        draft
    }

    fn problems(&self, draft: &ForgeDraft, cx: &App) -> Vec<ForgeProblem> {
        let forges = self.target.forges.read(cx);
        // Those that can't be read, the save says, and whether the host is
        // taken by what an earlier one sent.
        let entries = forges.entries(&self.target.machine).unwrap_or_default();
        let entries = if self.saves.may_land() { &[] } else { entries };
        draft.problems(|host| entries.iter().any(|entry| entry.key == host))
    }
}

/// A text field holding `text`.
fn input(
    text: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<'_, ForgeForm>,
) -> Entity<InputState> {
    let text = text.to_owned();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(text)
    })
}

/// Tells the form of each change to `input`.
fn follow(input: &Entity<InputState>, cx: &mut Context<'_, ForgeForm>) -> Subscription {
    cx.subscribe(input, |this, _, event, cx| {
        if let InputEvent::Change = event {
            this.edited(cx);
        }
    })
}
