//! Add hook… and Edit…: one dialog over Settings for both, that writes a
//! hook to the user's hooks file or the project's, through the page's
//! machine's rho (`rho/hooks/config/set`). It takes the event, the tools
//! for a tool event, the command, the timeout, the variables the command
//! may read, the name, and, for a new hook, which file it goes in. rho
//! checks the whole file as a session would load it before writing it.
//!
//! The dialog says what a field lacks beside it once the user typed there
//! or tried to save; what the daemon refused, it says above its buttons.

mod view;

use std::cell::Cell;

use gpui_kit::component::{
    button::Button,
    h_flex,
    input::{InputEvent, InputState},
    select::{SearchableVec, SelectEvent, SelectItem, SelectState},
    setting::{SettingField, SettingItem},
    Disableable as _, IndexPath, Sizable as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, ParentElement as _, SharedString,
    Subscription, Window,
};
use rho_ui_core::{
    suggested_hook_id, Became, HookConfigEntry, HookDraft, HookEditError, HookEvent, HookProblem,
    HooksConfigScope, HooksFileScope, HooksFileStatus, HooksListResponse, HooksProjectTrust,
    TimeUnit,
};

use super::{HooksPage, EVENTS};
use crate::settings_view::configured::form::Tried;
use crate::settings_view::exit::{self, Exit, Leaves};
use crate::settings_view::settle::{self, Reading, Saves, Settles, Trouble, DISCONNECTED};
use crate::{configured::Configured, machines::MachineId, workspaces::tilde};

/// The dialog's width, in rems: room for a command line.
const WIDTH_REMS: f32 = 38.;

/// The width of the form's labels, in rems.
const LABEL_REMS: f32 = 6.;

/// One hooks file a hook can go in.
#[derive(Clone)]
pub(super) struct FileSpot {
    pub(super) file: HooksConfigScope,
    /// Its path, `~` for its home.
    pub(super) path: String,
    /// The names its hooks have, which a new one can't take.
    pub(super) taken: Vec<String>,
    /// Whether rho said it doesn't trust the project, so its sessions
    /// skip the file.
    pub(super) untrusted: bool,
}

/// Where the dialog writes: the page's machine and its hooks files.
#[derive(Clone)]
pub(super) struct Where {
    pub(super) machine: MachineId,
    /// The machine, as a sentence names it.
    pub(super) place: String,
    pub(super) user: FileSpot,
    /// The project's file, when the page reads for one whose file its rho
    /// reads; else why a hook can't go there.
    pub(super) project: Result<FileSpot, &'static str>,
    pub(super) configured: Entity<Configured>,
}

impl Where {
    /// Where the page's hooks go, when its rho reads the user's file.
    pub(super) fn of(list: &HooksListResponse, page: &HooksPage<'_>) -> Option<Self> {
        let spot = |file: HooksConfigScope| {
            let entries = page.entries(&file)?;
            let listed = list.files.iter().find(|it| match file {
                HooksConfigScope::User => it.scope == HooksFileScope::User,
                HooksConfigScope::Project { .. } => it.scope == HooksFileScope::Project,
            });
            // rho gives `trust` for a project's file only, from 3.10; an
            // older rho says so in the file's status.
            let untrusted = listed.is_some_and(|it| {
                it.trust == Some(HooksProjectTrust::Untrusted)
                    || matches!(it.status, HooksFileStatus::Untrusted { .. })
            });
            Some(FileSpot {
                path: tilde(&entries.path, page.shown.home),
                taken: entries.hooks.iter().map(|it| it.id.clone()).collect(),
                untrusted,
                file,
            })
        };
        let project = match page.workspace {
            None => Err("pick a project above"),
            Some(workspace) => spot(HooksConfigScope::Project {
                workspace: workspace.to_path_buf(),
            })
            .ok_or("its file doesn't load; fix it in the project"),
        };
        Some(Self {
            machine: page.shown.machine.clone(),
            place: page.shown.place(),
            user: spot(HooksConfigScope::User)?,
            project,
            configured: page.configured.clone(),
        })
    }

    /// The spot of `file`: the dialog offers the project's only while it
    /// has one.
    fn spot(&self, file: &HooksConfigScope) -> &FileSpot {
        match (file, &self.project) {
            (HooksConfigScope::Project { .. }, Ok(project)) => project,
            _ => &self.user,
        }
    }
}

/// The row heading the group, with Add hook….
pub(super) fn item(target: Where) -> SettingItem {
    let field = SettingField::render(move |options, _, cx| {
        let held = target.configured.read(cx).hooks_busy(&target.machine);
        let target = target.clone();
        h_flex().child(
            Button::new("hooks-add")
                .outline()
                .with_size(options.size())
                .icon(gpui_kit::assets::IconName::Plus)
                .label("Add hook…")
                .disabled(held)
                .on_click(move |_, window, cx| {
                    let opened = Opened {
                        draft: HookDraft::default(),
                        file: HooksConfigScope::User,
                    };
                    open(target.clone(), opened, window, cx);
                }),
        )
    });
    SettingItem::new("Hook files", field).keywords(["Add a hook", "hooks.toml"])
}

/// What the dialog opens on: a new draft adds a hook, one read from its
/// file edits it ([`HookDraft::is_new`]).
pub(super) struct Opened {
    pub(super) draft: HookDraft,
    /// The file it's in, or goes in first.
    pub(super) file: HooksConfigScope,
}

/// A hook as a save sends it, and the file it goes in.
pub(super) struct Sent {
    draft: HookDraft,
    file: HooksConfigScope,
}

#[derive(Clone)]
struct EventChoice(HookEvent);

impl SelectItem for EventChoice {
    type Value = HookEvent;

    fn value(&self) -> &Self::Value {
        &self.0
    }

    fn title(&self) -> SharedString {
        super::heading(self.0).into()
    }
}

/// The dialog's content.
pub(super) struct HookForm {
    target: Where,
    /// The draft it opened on, or that a save it lost the answer to left,
    /// which keeps the keys the form doesn't show.
    base: HookDraft,
    file: HooksConfigScope,
    events: Entity<SelectState<SearchableVec<EventChoice>>>,
    unit: TimeUnit,
    name: Entity<InputState>,
    tools: Entity<InputState>,
    command: Entity<InputState>,
    timeout: Entity<InputState>,
    env: Entity<InputState>,
    /// Whether the name is the user's, which the command then no longer
    /// names.
    named: bool,
    saves: Saves<Sent, HookEditError>,
    /// Whether Save was tried, after which every problem shows.
    tried: Tried,
    exit: Exit,
    _edits: Vec<Subscription>,
}

/// Opens the dialog over Settings, the command focused for a new hook.
pub(super) fn open(target: Where, opened: Opened, window: &mut Window, cx: &mut App) {
    let title = if opened.draft.is_new() {
        format!("Add hook on {}", target.place)
    } else {
        format!("Edit {}", opened.draft.id)
    };
    let view = cx.new(|cx| HookForm::new(target, opened, window, cx));
    let focus = view.read(cx).command.clone();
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

impl Leaves for HookForm {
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

impl Settles for HookForm {
    type Sent = Sent;
    type Now = Vec<HookConfigEntry>;
    type Base = HookDraft;
    type Conflict = HookEditError;

    const NOUN: &'static str = "hook";

    fn saves(&mut self) -> &mut Saves<Sent, HookEditError> {
        &mut self.saves
    }

    fn look(&self, sent: &Sent, cx: &mut App) -> Option<Reading<Vec<HookConfigEntry>>> {
        let (machine, file) = (&self.target.machine, sent.file.clone());
        let read = self.target.configured.update(cx, |configured, cx| {
            configured.read_hooks(machine, file, cx)
        })?;
        Some(cx.spawn(async move |_| read.await.map_err(|why| why.to_string().into())))
    }

    fn became(&self, sent: &Sent, now: Vec<HookConfigEntry>) -> Became<HookDraft, HookEditError> {
        sent.draft.became(&sent.file, &now)
    }

    fn go_on_from(
        &mut self,
        base: HookDraft,
        sent: Sent,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let edited = self.draft(cx) != sent.draft;
        self.base = base;
        let target = &self.target;
        target
            .configured
            .update(cx, |configured, cx| configured.reread(&target.machine, cx));
        edited
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let draft = self.draft(cx);
        if !self.problems(&draft).is_empty() {
            self.tried = Tried::Yes;
            cx.notify();
            return;
        }
        let (machine, file) = (&self.target.machine, self.file.clone());
        let sent = Sent {
            draft: draft.clone(),
            file: file.clone(),
        };
        let answer = self.target.configured.update(cx, |configured, cx| {
            configured.save_hook(machine, file, draft, cx)
        });
        if let Some(answer) = answer {
            // A hook can't be renamed or moved, so another name is another.
            self.saves
                .keep_lost_if(|lost| lost.file == sent.file && lost.draft.id == sent.draft.id);
            settle::sent(self, answer, sent, window, cx, |this, (), _, window, cx| {
                exit::close(this, window, cx);
            });
            return;
        }
        let why = if self.target.configured.read(cx).hooks_busy(machine) {
            let place = &self.target.place;
            format!("A change to a hook on {place} is still landing; save again in a moment.")
                .into()
        } else {
            DISCONNECTED.into()
        };
        settle::say(self, Trouble::Refused(why), window, cx);
    }
}

impl HookForm {
    fn new(target: Where, opened: Opened, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let Opened { draft, file } = opened;
        let mut input = |text: &str, placeholder: &str| {
            let (text, placeholder) = (text.to_owned(), placeholder.to_owned());
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            })
        };
        let name = input(&draft.id, "lint");
        let tools = input(&draft.tools, "Add a tool, or a prefix such as mcp/github/*");
        let command = input(&draft.command, "./scripts/lint.sh --changed");
        let timeout = input(&draft.timeout, "30");
        let env = input(&draft.env, "Names it may read from Rho's environment");
        let mut edits: Vec<Subscription> = [&tools, &timeout, &env]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this: &mut Self, _, event, window, cx| {
                    this.typed(event, window, cx);
                })
            })
            .collect();
        edits.push(
            cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                if let InputEvent::Change = event {
                    this.named = true;
                }
                this.typed(event, window, cx);
            }),
        );
        edits.push(
            cx.subscribe_in(&command, window, |this, _, event, window, cx| {
                if let InputEvent::Change = event {
                    this.name_from_command(window, cx);
                }
                this.typed(event, window, cx);
            }),
        );
        let selected = EVENTS
            .iter()
            .position(|(event, _)| *event == draft.event)
            .map(|row| IndexPath::default().row(row));
        let events = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(EVENTS.map(|(event, _)| EventChoice(event))),
                selected,
                window,
                cx,
            )
            .searchable(true)
        });
        edits.push(cx.subscribe(&events, |this, _, event, cx| {
            if let SelectEvent::Confirm(Some(_)) = event {
                this.edited(cx);
            }
        }));
        edits.push(settle::follow(&target.configured, window, cx));
        Self {
            events,
            target,
            named: !draft.id.is_empty(),
            unit: draft.unit,
            base: draft,
            file,
            name,
            tools,
            command,
            timeout,
            env,
            saves: Saves::default(),
            tried: Tried::Not,
            exit: Exit::default(),
            _edits: edits,
        }
    }

    /// Whether which hook it is, by its name and file, is settled: one in its
    /// file can't be renamed, and one just sent may be there.
    fn is_placed(&self) -> bool {
        !self.base.is_new() || self.saves.is_unanswered()
    }

    /// Names a new hook after its command, until the user names it.
    fn name_from_command(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.named || self.is_placed() {
            return;
        }
        let command = self.command.read(cx).value().to_string();
        self.name.update(cx, |name, cx| {
            name.set_value(suggested_hook_id(&command), window, cx);
        });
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
        self.saves.edited();
        cx.notify();
    }

    fn set_unit(&mut self, unit: TimeUnit, cx: &mut Context<'_, Self>) {
        self.unit = unit;
        self.edited(cx);
    }

    fn set_file(&mut self, file: HooksConfigScope, cx: &mut Context<'_, Self>) {
        self.file = file;
        self.edited(cx);
    }

    /// The hook as the fields hold it.
    fn draft(&self, cx: &App) -> HookDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut draft = self.base.clone();
        text(&self.name).trim().clone_into(&mut draft.id);
        draft.event = self
            .events
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(self.base.event);
        draft.tools = text(&self.tools);
        draft.command = text(&self.command);
        draft.timeout = text(&self.timeout);
        draft.unit = self.unit;
        draft.env = text(&self.env);
        draft
    }

    fn problems(&self, draft: &HookDraft) -> Vec<HookProblem> {
        let adding = self.base.is_new();
        let taken = &self.target.spot(&self.file).taken;
        draft.problems(&self.file, |id| adding && taken.iter().any(|it| it == id))
    }
}
