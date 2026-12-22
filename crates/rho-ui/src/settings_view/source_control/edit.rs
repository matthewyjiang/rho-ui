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

use gpui_kit::component::{
    dialog::DialogEntrance,
    input::{InputEvent, InputState},
    WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, ParentElement as _, SharedString,
    Subscription, Window,
};
use rho_ui_core::{forge_host, ForgeDraft, ForgeProblem, ForgeServer, ForgeVariable};

use crate::settings_view::configured::form::Tried;
use crate::{confirm, failure, forge::Forges, machines::MachineId};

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

/// Where the dialog stands.
enum Phase {
    /// Being filled in; why the last save didn't land, if it didn't.
    Editing(Option<SharedString>),
    Saving,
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
    /// The draft it opened on, which keeps the fields the form doesn't
    /// show.
    base: ForgeDraft,
    host: Entity<InputState>,
    /// What was picked to serve the host ([`ForgeDraft::served_by`]).
    server: ForgeServer,
    gh: Entity<InputState>,
    command: Entity<InputState>,
    variables: Vec<Row>,
    next_key: usize,
    phase: Phase,
    /// Whether Save was tried, after which every problem shows.
    tried: Tried,
    /// Whether the dialog closed, so a late answer doesn't close another.
    closed: bool,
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
    confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus_handle(cx).focus(window, cx);
        }
        let (content, closing) = (view.clone(), view.downgrade());
        // A save under way can't be cancelled: it closes the dialog
        // itself, or says why it failed there.
        let saving = matches!(view.read(cx).phase, Phase::Saving);
        dialog
            .keyboard(!saving)
            .overlay_closable(!saving)
            .close_button(!saving)
            .entrance(DialogEntrance::Fade)
            .title(title.clone())
            .w(window.rem_size() * WIDTH_REMS)
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, |this, _| this.closed = true);
            })
            .content(move |body, _, _| body.child(content.clone()))
    });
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
        let mut form = Self {
            target,
            server: base.server,
            host,
            gh,
            command,
            variables: Vec::new(),
            next_key: 0,
            phase: Phase::Editing(None),
            tried: Tried::Not,
            closed: false,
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
        if let Phase::Editing(Some(_)) = self.phase {
            self.phase = Phase::Editing(None);
        }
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
        // Those that can't be read, the save says.
        let entries = forges.entries(&self.target.machine).unwrap_or_default();
        draft.problems(|host| entries.iter().any(|entry| entry.key == host))
    }

    /// Sends the draft, unless it lacks something, which then shows.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.phase, Phase::Saving) {
            return;
        }
        let draft = self.draft(cx);
        if !self.problems(&draft, cx).is_empty() {
            self.tried = Tried::Yes;
            cx.notify();
            return;
        }
        let machine = &self.target.machine;
        let task = self
            .target
            .forges
            .update(cx, |forges, cx| forges.save(machine, draft, cx));
        self.phase = Phase::Saving;
        cx.notify();
        // Kit drops the dialog's content once it closes; the save still
        // answers to it.
        let view = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let saved = task.await;
            let _ = view.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(()) if this.closed => {}
                    Ok(()) => {
                        this.closed = true;
                        window.close_dialog(cx);
                    }
                    // The dialog is gone; say it somewhere.
                    Err(why) if this.closed => {
                        failure::tell("Couldn't save the forge", why, window, cx);
                    }
                    Err(why) => this.phase = Phase::Editing(Some(why)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.closed = true;
        window.close_dialog(cx);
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
