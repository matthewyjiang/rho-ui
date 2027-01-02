//! Adding a project. The dialog, sidebar and initiating draft all refer to
//! the same operation. Projects keeps it alive while Git is running.

mod view;

use std::{cell::Cell, path::PathBuf, rc::Rc};

use gpui_kit::component::{
    button::Button,
    dialog::{DialogEntrance, DialogId},
    input::{InputEvent, InputState},
    notification::NotificationType,
    Sizable as _, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
};

use super::{join, ProjectPicker};
use crate::{
    app::RhoApp,
    cloning::{self, Source},
    failure, folder_chooser, folders,
    machines::{MachineId, Machines, Place},
    projects::Projects,
    workspaces::Workspaces,
};

enum Recipient {
    New(WeakEntity<RhoApp>),
    Draft(WeakEntity<ProjectPicker>, u64),
}

#[derive(Clone)]
enum Request {
    Clone(Source),
    Folder(Place),
}

struct Failure {
    request: Request,
    why: SharedString,
    expanded: bool,
}

impl Failure {
    fn explain(&self, machine: &str) -> (String, String) {
        let mut lines: Vec<_> = self
            .why
            .lines()
            .filter(|line| !line.starts_with("Cloning into ") && !line.trim().is_empty())
            .collect();
        if let Request::Clone(source) = &self.request {
            if let Some(host) = source.host() {
                let github = host.eq_ignore_ascii_case("github.com");
                if github
                    && self
                        .why
                        .to_ascii_lowercase()
                        .contains("repository not found")
                {
                    let advice = format!("Check the repo name. If it's private, sign in on {machine} with gh auth login, or use the SSH link.");
                    return (advice, lines.join("\n"));
                }
                if self.why.contains("terminal prompts disabled") {
                    let advice = if github {
                        format!("Sign in to GitHub on {machine} with gh auth login, or use the SSH link.")
                    } else {
                        format!("Sign in to {host} on {machine}, or use the SSH link.")
                    };
                    return (advice, lines.join("\n"));
                }
            }
        }
        let reason = lines
            .iter()
            .rposition(|line| line.starts_with("fatal:") || line.starts_with("ERROR:"))
            .unwrap_or_else(|| lines.len().saturating_sub(1));
        let advice = if lines.is_empty() {
            self.why.to_string()
        } else {
            lines.remove(reason).to_owned()
        };
        (advice, lines.join("\n"))
    }
}

enum State {
    Choosing(Option<Source>),
    Cloning { source: Source, _task: Task<()> },
    Opening,
    Failed(Failure),
    Done(Place),
}

pub(crate) struct AddProject {
    recipients: Vec<Recipient>,
    projects: WeakEntity<Projects>,
    workspaces: Entity<Workspaces>,
    machines: Entity<Machines>,
    machine: MachineId,
    input: Entity<InputState>,
    state: State,
    dialog: Rc<Cell<Option<DialogId>>>,
    folder: Option<rho_ui_core::folders::CloneRoot>,
    _subscriptions: [Subscription; 3],
}

impl AddProject {
    pub(crate) fn open(
        machine: MachineId,
        projects: &Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        machines: &Entity<Machines>,
        window: &mut Window,
        cx: &mut Context<'_, RhoApp>,
    ) {
        let recipient = Recipient::New(cx.weak_entity());
        let view = cx.new(|cx| {
            Self::new(
                recipient,
                projects,
                workspaces,
                machines,
                (machine, String::new()),
                window,
                cx,
            )
        });
        Self::show(&view, window, cx);
    }

    pub(super) fn for_draft(
        picker: &ProjectPicker,
        machine: MachineId,
        input: String,
        window: &mut Window,
        cx: &mut Context<'_, ProjectPicker>,
    ) -> Entity<Self> {
        let list = picker.list.read(cx).delegate();
        let (spaces, machines) = (list.workspaces.clone(), list.machines.clone());
        let recipient = Recipient::Draft(cx.weak_entity(), picker.moves);
        cx.new(|cx| {
            Self::new(
                recipient,
                &picker.projects,
                &spaces,
                &machines,
                (machine, input),
                window,
                cx,
            )
        })
    }

    fn new(
        recipient: Recipient,
        projects: &Entity<Projects>,
        workspaces: &Entity<Workspaces>,
        machines: &Entity<Machines>,
        (machine, value): (MachineId, String),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Paste a Git link or owner/repo")
                .default_value(value)
        });
        let mut this = Self {
            recipients: vec![recipient],
            projects: projects.downgrade(),
            workspaces: workspaces.clone(),
            machines: machines.clone(),
            machine,
            state: State::Choosing(None),
            dialog: Rc::default(),
            folder: None,
            _subscriptions: [
                cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change if !this.busy() => {
                        this.state = State::Choosing(None);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    _ => {}
                }),
                cx.observe(machines, |_, _, cx| cx.notify()),
                cx.observe(workspaces, |_, _, cx| cx.notify()),
            ],
            input,
        };
        this.preview(cx);
        this
    }

    pub(crate) fn show(view: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let dialog_id = Rc::clone(&view.read(cx).dialog);
        if dialog_id.get().is_some() || window.has_active_dialog(cx) {
            return;
        }
        let view = view.clone();
        let focus = Cell::new(true);
        let id = crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
            if focus.replace(false) && !view.read(cx).busy() {
                view.read(cx).input.focus_handle(cx).focus(window, cx);
            }
            let closing = Rc::clone(&view.read(cx).dialog);
            dialog
                .entrance(DialogEntrance::Fade)
                .close_button(false)
                .p_4()
                .w(window.rem_size() * 34.)
                .on_close(move |_, _, _| closing.set(None))
                .child(view.clone())
        });
        dialog_id.set(Some(id));
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        if let Some(id) = self.dialog.take() {
            window.close_dialog_by_id(id, cx);
        }
    }

    pub(super) fn for_picker(&self, picker: &WeakEntity<ProjectPicker>, moves: u64) -> bool {
        self.recipients.iter().any(|recipient| matches!(recipient, Recipient::Draft(view, start) if view == picker && *start == moves))
    }

    pub(super) fn follow(&mut self, picker: WeakEntity<ProjectPicker>, moves: u64) {
        self.recipients
            .retain(|recipient| matches!(recipient, Recipient::Draft(view, _) if *view != picker));
        self.recipients.push(Recipient::Draft(picker, moves));
    }

    pub(crate) fn machine(&self) -> &MachineId {
        &self.machine
    }

    pub(crate) fn cloning(&self) -> Option<&Source> {
        match &self.state {
            State::Cloning { source, .. } => Some(source),
            _ => None,
        }
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Cloning { .. } | State::Opening)
    }

    pub(crate) fn progress(&self, cx: &App) -> SharedString {
        let Some(source) = self.cloning() else {
            return SharedString::default();
        };
        format!(
            "Cloning {} on {}…",
            source.folder(),
            self.machines.read(cx).label(&self.machine)
        )
        .into()
    }

    fn preview(&mut self, cx: &mut Context<'_, Self>) {
        self.folder = None;
        let machine = self.machine.clone();
        let spaces = self.workspaces.read(cx);
        let Ok(host) = spaces.host(&machine) else {
            return;
        };
        let style = spaces.path_style(&machine);
        let folder = self.machines.read(cx).clone_folder(&machine);
        cx.spawn(async move |view, cx| {
            let root = rho_ui_core::folders::clone_root(&host, &folder, style)
                .await
                .ok();
            let _ = view.update(cx, |view, cx| {
                if view.machine == machine {
                    view.folder = root;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn existing(&self, source: &Source, cx: &App) -> Option<Place> {
        let spaces = self.workspaces.read(cx);
        let projects = self.projects.upgrade()?;
        projects
            .read(cx)
            .roots()
            .find(|place| {
                place.machine == self.machine
                    && spaces
                        .find(&[place])
                        .and_then(|ix| spaces.get(ix).origin())
                        .and_then(Source::new)
                        .is_some_and(|held| held.same_repo(source))
            })
            .cloned()
    }

    fn source(&self, cx: &App) -> Option<Source> {
        match &self.state {
            State::Choosing(Some(source)) => Some(source.clone()),
            _ => Source::project(&self.input.read(cx).value()),
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.workspaces.read(cx).host(&self.machine).is_err() {
            return;
        }
        let request = match &self.state {
            State::Choosing(_) => {
                let Some(source) = self.source(cx) else {
                    return;
                };
                if let Some(place) = self.existing(&source, cx) {
                    self.done(place, window, cx);
                    return;
                }
                Request::Clone(source)
            }
            State::Failed(failure) => failure.request.clone(),
            State::Cloning { .. } | State::Opening | State::Done(_) => return,
        };
        self.begin(request, window, cx);
    }

    pub(super) fn clone_repo(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.begin(Request::Clone(source), window, cx);
    }

    /// A draft that picks a running clone waits for that same checkout.
    fn track_clone(
        &mut self,
        projects: &Entity<Projects>,
        source: &Source,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let active = projects.read(cx).running(&self.machine, source, cx);
        if self.dialog.get().is_some() {
            for recipient in &mut self.recipients {
                let Recipient::Draft(view, moves) = recipient else {
                    continue;
                };
                let _ = view.update(cx, |picker, cx| {
                    if picker.moves == *moves {
                        if let Some(other) = &active {
                            picker.follow_clone(other, cx);
                        } else {
                            picker.start_clone(cx);
                        }
                        *moves = picker.moves;
                    }
                });
            }
        }
        if let Some(active) = active {
            self.close(window, cx);
            Self::show(&active, window, cx);
            return true;
        }
        false
    }

    fn begin(&mut self, request: Request, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(projects) = self.projects.upgrade() else {
            return;
        };
        let machine = self.machine.clone();
        let spaces = self.workspaces.read(cx);
        let host = spaces.host(&machine);
        let epoch = spaces.epoch(&machine);
        let style = spaces.path_style(&machine);
        let folder = self.machines.read(cx).clone_folder(&machine).to_string();
        if let Request::Clone(source) = &request {
            if self.track_clone(&projects, source, window, cx) {
                return;
            }
            let view = cx.entity();
            projects.update(cx, |projects, cx| {
                projects.clone_started(view);
                cx.notify();
            });
        }
        // The chooser has closed. Only a folder lookup needs to keep its
        // own view alive; Projects owns clones until completion or Cancel.
        let lookup = matches!(request, Request::Folder(_)).then(|| cx.entity());
        let work = request.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let request = work;
            let result = match &request {
                Request::Clone(source) => cloning::clone(host, source.clone(), folder, style).await,
                Request::Folder(place) => folders::resolve(host, place.path.clone())
                    .await
                    .map_err(|why| why.to_string())
                    .and_then(|found| {
                        found
                            .map(|folder| folder.root)
                            .ok_or_else(|| format!("Couldn't open {}", place.path.display()))
                    }),
            };
            let Some(view) = lookup.or_else(|| view.upgrade()) else {
                return;
            };
            let _ = view.update_in(cx, |this, window, cx| {
                let Some(projects) = this.projects.upgrade() else {
                    return;
                };
                this.unregister(cx);
                let result = result.map(|path| Place::new(machine, path));
                match result {
                    Ok(place) if join(&projects, &this.workspaces, &place, epoch, cx) => {
                        this.done(place, window, cx);
                    }
                    Ok(_) => this.failed(request, this.away(cx), window, cx),
                    Err(why) => this.failed(request, why, window, cx),
                }
            });
        });
        self.state = match request {
            Request::Clone(source) => State::Cloning {
                source,
                _task: task,
            },
            Request::Folder(_) => {
                task.detach();
                State::Opening
            }
        };
        cx.notify();
    }

    fn unregister(&self, cx: &mut Context<'_, Self>) {
        if let (Some(_), Some(projects)) = (self.cloning(), self.projects.upgrade()) {
            let id = cx.entity_id();
            projects.update(cx, |projects, cx| {
                projects.clone_ended(id);
                cx.notify();
            });
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.unregister(cx);
        self.state = State::Choosing(self.cloning().cloned());
        self.call_off_send(cx);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn call_off_send(&self, cx: &mut App) {
        for recipient in &self.recipients {
            let Recipient::Draft(picker, moves) = recipient else {
                continue;
            };
            let _ = picker.update(cx, |picker, cx| {
                if picker.moves == *moves {
                    cx.emit(super::PickerEvent::CloneStopped);
                }
            });
        }
    }

    fn done(&mut self, place: Place, window: &mut Window, cx: &mut Context<'_, Self>) {
        let background = self.dialog.get().is_none() && self.cloning().is_some();
        if let Some(source) = self.cloning() {
            self.workspaces
                .update(cx, |spaces, cx| spaces.cloned(&place, &source.url, cx));
            if background {
                let on = self.machines.read(cx).label(&self.machine);
                failure::tell_done(
                    format!("{} is cloned on {on} and ready for sessions.", source.name),
                    window,
                    cx,
                );
            }
        }
        self.close(window, cx);
        for recipient in &self.recipients {
            match recipient {
                Recipient::New(app) if !background => {
                    let _ = app.update(cx, |app, cx| app.project_added(place.clone(), window, cx));
                }
                Recipient::New(_) => {}
                Recipient::Draft(picker, moves) => {
                    let id = cx.entity_id();
                    let _ = picker.update(cx, |picker, cx| {
                        picker.landed(place.clone(), *moves, id, window, cx);
                    });
                }
            }
        }
        self.state = State::Done(place);
        cx.notify();
    }

    fn failed(
        &mut self,
        request: Request,
        why: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let title = match &request {
            Request::Clone(source) => format!(
                "Couldn't clone {} on {}.",
                source.name,
                self.machines.read(cx).label(&self.machine)
            ),
            Request::Folder(place) => format!("Couldn't open {}", place.path.display()),
        };
        self.state = State::Failed(Failure {
            request,
            why: why.into(),
            expanded: false,
        });
        cx.notify();
        self.call_off_send(cx);
        if self.dialog.get().is_some() {
            return;
        }
        let view = cx.entity();
        let id = cx.entity_id().to_string();
        let key = SharedString::from(id);
        let review = key.clone();
        let notice = failure::closed_by_tap(NotificationType::Error, title, None, move |_, _| {
            let (view, key) = (view.clone(), review.clone());
            Some(
                Button::new("review-clone")
                    .small()
                    .label("See why…")
                    .on_click(move |_, window, cx| {
                        if !window.has_active_dialog(cx) {
                            window.remove_notification1::<Self>(key.clone(), cx);
                            Self::show(&view, window, cx);
                        }
                    })
                    .into_any_element(),
            )
        })
        .id1::<Self>(key)
        .autohide(false);
        window.push_notification(notice, cx);
    }

    fn away(&self, cx: &App) -> String {
        format!(
            "Can't reach {}. Check that it's online or choose another machine.",
            self.machines.read(cx).label(&self.machine)
        )
    }

    pub(super) fn choose_folder(
        &self,
        start: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(projects) = self.projects.upgrade() else {
            return;
        };
        let spaces = self.workspaces.read(cx);
        let mut order: Vec<_> = projects
            .read(cx)
            .roots()
            .filter(|p| p.machine == self.machine)
            .filter_map(|p| spaces.find(&[p]))
            .collect();
        spaces.sort_by_use(&mut order);
        let paths = order
            .into_iter()
            .map(|ix| spaces.get(ix).place().path.clone())
            .collect();
        let view = cx.entity();
        self.close(window, cx);
        folder_chooser::open(
            (self.machine.clone(), start),
            paths,
            &self.workspaces,
            &self.machines,
            move |place, window, cx| {
                view.update(cx, |this, cx| {
                    this.begin(Request::Folder(place), window, cx);
                });
            },
            window,
            cx,
        );
    }
}
