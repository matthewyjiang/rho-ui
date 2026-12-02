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

use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    input::{InputEvent, InputState},
    setting::{SettingField, SettingItem},
    Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, ParentElement as _, SharedString,
    Subscription, Window,
};
use rho_ui_core::{
    suggested_hook_id, HookDraft, HookEvent, HookFile, HookProblem, HookSave, HooksFileScope,
    HooksFileStatus, HooksListResponse, TimeUnit,
};

use super::{HooksPage, Shown};
use crate::{
    configured::{Configured, HookResult},
    machines::MachineId,
    workspaces::tilde,
};

/// The dialog's width, in rems: room for a command line.
const WIDTH_REMS: f32 = 38.;

/// The width of the form's labels, in rems.
const LABEL_REMS: f32 = 6.;

/// One hooks file a hook can go in.
#[derive(Clone)]
pub(super) struct FileSpot {
    pub(super) file: HookFile,
    /// Its path, `~` for its home.
    pub(super) path: String,
    /// The names its hooks have, which a new one can't take.
    pub(super) taken: Vec<String>,
    /// How to trust project hooks on the machine, while they aren't.
    pub(super) untrusted: Option<String>,
}

/// Where the dialog writes: the page's machine and its hooks files.
#[derive(Clone)]
pub(super) struct Where {
    pub(super) machine: MachineId,
    /// The machine, as a sentence names it.
    pub(super) place: String,
    pub(super) user: FileSpot,
    /// The project's file, when the page reads for one whose file its rho
    /// reads.
    pub(super) project: Option<FileSpot>,
    pub(super) configured: Entity<Configured>,
}

impl Where {
    /// Where the page's hooks go, when its rho reads the user's file.
    pub(super) fn of(list: &HooksListResponse, page: &HooksPage<'_>) -> Option<Self> {
        let spot = |file: HookFile| {
            let entries = page.entries(&file)?;
            let listed = list.files.iter().find(|it| match file {
                HookFile::User => it.scope == HooksFileScope::User,
                HookFile::Project(_) => it.scope == HooksFileScope::Project,
            });
            let untrusted = listed
                .filter(|it| matches!(it.status, HooksFileStatus::Untrusted { .. }))
                .map(|_| untrusted_hint(page.shown));
            Some(FileSpot {
                path: tilde(&entries.path, page.shown.home),
                taken: entries.hooks.iter().map(|it| it.id.clone()).collect(),
                untrusted,
                file,
            })
        };
        Some(Self {
            machine: page.shown.machine.clone(),
            place: page.shown.place(),
            user: spot(HookFile::User)?,
            project: page
                .workspace
                .and_then(|it| spot(HookFile::Project(it.to_path_buf()))),
            configured: page.configured.clone(),
        })
    }

    fn spot(&self, file: &HookFile) -> &FileSpot {
        match (file, &self.project) {
            (HookFile::Project(_), Some(project)) => project,
            _ => &self.user,
        }
    }
}

fn untrusted_hint(shown: &Shown<'_>) -> String {
    super::trust_hint(
        shown,
        "RHO_TRUST_PROJECT_HOOKS",
        "every project's hooks file",
    )
}

/// The row heading the group, with Add hook….
pub(super) fn item(target: Where) -> SettingItem {
    let about = format!(
        "Rho runs your command when a session on {} does what it waits for.",
        target.place
    );
    let field = SettingField::render(move |options, _, cx| {
        let held = target.configured.read(cx).hooks_busy(&target.machine);
        let target = target.clone();
        h_flex().child(
            Button::new("hooks-add")
                .primary()
                .with_size(options.size())
                .icon(gpui_kit::assets::IconName::Plus)
                .label("Add hook…")
                .disabled(held)
                .on_click(move |_, window, cx| {
                    let opened = Opened {
                        draft: HookDraft::default(),
                        file: HookFile::User,
                        save: HookSave::Add,
                    };
                    open(target.clone(), opened, window, cx);
                }),
        )
    });
    SettingItem::new("Add a hook", field).description(about)
}

/// What the dialog opens on.
pub(super) struct Opened {
    pub(super) draft: HookDraft,
    /// The file it's in, or goes in first.
    pub(super) file: HookFile,
    pub(super) save: HookSave,
}

/// Where the dialog stands.
enum Phase {
    /// Being filled in; why the daemon refused the last save, if it did.
    Editing(Option<SharedString>),
    Saving,
}

/// The dialog's content.
pub(super) struct HookForm {
    target: Where,
    save: HookSave,
    /// The draft it opened on, which keeps the keys the form doesn't show.
    base: HookDraft,
    file: HookFile,
    event: HookEvent,
    unit: TimeUnit,
    name: Entity<InputState>,
    tools: Entity<InputState>,
    command: Entity<InputState>,
    timeout: Entity<InputState>,
    env: Entity<InputState>,
    /// Whether the name is the user's, which the command then no longer
    /// names.
    named: bool,
    phase: Phase,
    /// Whether Save was tried, after which every problem shows.
    tried: bool,
    /// Whether the dialog closed, so a late answer doesn't close another.
    closed: bool,
    _edits: Vec<Subscription>,
}

/// Opens the dialog over Settings, the command focused for a new hook.
pub(super) fn open(target: Where, opened: Opened, window: &mut Window, cx: &mut App) {
    let title = match opened.save {
        HookSave::Add => format!("Add hook on {}", target.place),
        HookSave::Edit => format!("Edit {}", opened.draft.id),
    };
    let view = cx.new(|cx| HookForm::new(target, opened, window, cx));
    let focus = view.read(cx).command.clone();
    let initial_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            focus.focus_handle(cx).focus(window, cx);
        }
        let (content, closing, entered) = (view.clone(), view.downgrade(), view.downgrade());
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
            .on_ok(move |_, window, cx| {
                let _ = entered.update(cx, |this, cx| this.submit(window, cx));
                false
            })
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, |this, _| this.closed = true);
            })
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl HookForm {
    fn new(target: Where, opened: Opened, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let Opened { draft, file, save } = opened;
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
                cx.subscribe(input, |this: &mut Self, _, event, cx| {
                    if let InputEvent::Change = event {
                        this.edited(cx);
                    }
                })
            })
            .collect();
        edits.push(cx.subscribe(&name, |this: &mut Self, _, event, cx| {
            if let InputEvent::Change = event {
                this.named = true;
                this.edited(cx);
            }
        }));
        edits.push(
            cx.subscribe_in(&command, window, |this, _, event, window, cx| {
                if let InputEvent::Change = event {
                    this.name_from_command(window, cx);
                    this.edited(cx);
                }
            }),
        );
        Self {
            target,
            named: save == HookSave::Edit || !draft.id.is_empty(),
            save,
            event: draft.event,
            unit: draft.unit,
            base: draft,
            file,
            name,
            tools,
            command,
            timeout,
            env,
            phase: Phase::Editing(None),
            tried: false,
            closed: false,
            _edits: edits,
        }
    }

    /// Names a new hook after its command, until the user names it.
    fn name_from_command(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.named {
            return;
        }
        let command = self.command.read(cx).value().to_string();
        self.name.update(cx, |name, cx| {
            name.set_value(suggested_hook_id(&command), window, cx);
        });
    }

    /// A field changed: what the daemon said of the last save no longer
    /// applies.
    fn edited(&mut self, cx: &mut Context<'_, Self>) {
        if let Phase::Editing(Some(_)) = self.phase {
            self.phase = Phase::Editing(None);
        }
        cx.notify();
    }

    fn set_event(&mut self, event: HookEvent, cx: &mut Context<'_, Self>) {
        self.event = event;
        self.edited(cx);
    }

    fn set_unit(&mut self, unit: TimeUnit, cx: &mut Context<'_, Self>) {
        self.unit = unit;
        self.edited(cx);
    }

    fn set_file(&mut self, file: HookFile, cx: &mut Context<'_, Self>) {
        self.file = file;
        self.edited(cx);
    }

    /// The hook as the fields hold it.
    fn draft(&self, cx: &App) -> HookDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut draft = self.base.clone();
        text(&self.name).trim().clone_into(&mut draft.id);
        draft.event = self.event;
        draft.tools = text(&self.tools);
        draft.command = text(&self.command);
        draft.timeout = text(&self.timeout);
        draft.unit = self.unit;
        draft.env = text(&self.env);
        draft
    }

    fn problems(&self, draft: &HookDraft) -> Vec<HookProblem> {
        let adding = self.save == HookSave::Add;
        let taken = &self.target.spot(&self.file).taken;
        draft.problems(&self.file, |id| adding && taken.iter().any(|it| it == id))
    }

    /// Sends the draft, unless it lacks something, which then shows.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if matches!(self.phase, Phase::Saving) {
            return;
        }
        let draft = self.draft(cx);
        if !self.problems(&draft).is_empty() {
            self.tried = true;
            cx.notify();
            return;
        }
        let (machine, file, save) = (self.target.machine.clone(), self.file.clone(), self.save);
        let task = self.target.configured.update(cx, |configured, cx| {
            configured.save_hook(&machine, file, draft, save, cx)
        });
        let Some(task) = task else {
            let said = format!(
                "Another change to a hook on {} is on its way; save once it lands.",
                self.target.place
            );
            self.phase = Phase::Editing(Some(said.into()));
            cx.notify();
            return;
        };
        self.phase = Phase::Saving;
        cx.notify();
        // Kit drops the dialog's content once it closes; the save still
        // answers to it.
        let view = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |this, window, cx| {
                match result {
                    HookResult::Done if this.closed => {}
                    HookResult::Done => {
                        this.closed = true;
                        window.close_dialog(cx);
                    }
                    HookResult::Failed(why) if this.closed => {
                        // The dialog is gone; say it somewhere.
                        window.push_notification(
                            Notification::error(why).title("Couldn't save the hook"),
                            cx,
                        );
                    }
                    HookResult::Failed(why) => this.phase = Phase::Editing(Some(why)),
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
