//! The Triggers page: every trigger on the chosen machine (see
//! [`crate::triggers`]), with when and where it runs, its last and next
//! run, and how it stands. Its switch pauses it, and its menu edits it, in
//! the dialog that also adds one ([`form`]), or deletes it once the user
//! confirms. Its text opens the session of its last run, or
//! the one it runs in. The daemon pushes every change, so there is nothing
//! to refresh.

mod form;

use std::rc::Rc;

use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    setting::{RenderOptions, SettingItem},
    switch::Switch,
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Rems, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{ListedTrigger, TriggerTarget};

use super::{
    controls::more_button,
    navigation::{add_button, refresh_button},
    nothing, outdated_item, unreachable_section, value, AppState, Destination, Section,
    SettingsView, Tone,
};
use crate::{
    design::space,
    machines::{MachineId, Place, SessionKey},
    menus::DropdownMenu as _,
    projects::Projects,
    pull_requests,
    repo::folder_name,
    sidebar::SidebarView,
    triggers::{ask_to_delete, last_ran, next_runs, when, Ask, Listing, Standing, Triggers},
    workspaces::Workspaces,
};

/// Opens a listed session.
pub(crate) type OpenSession = Rc<dyn Fn(&SessionKey, &mut Window, &mut App)>;

/// How wide the column of how each stands is: "Ran 15:20 · due 09:00" on a
/// line.
const STATUS_WIDTH: Rems = rems(9.5);

/// The height of a line of a row's text.
const LINE: Rems = rems(1.25);

/// What the page reads.
pub(super) struct TriggersFields {
    triggers: Entity<Triggers>,
    /// The listed sessions, whose titles say where a trigger runs.
    sidebar: Entity<SidebarView>,
    /// The projects' names, for triggers that start sessions in one.
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    /// The project on screen, which a new trigger starts sessions in first.
    project: Option<Place>,
    open: OpenSession,
    _changes: [Subscription; 2],
}

impl TriggersFields {
    pub(super) fn new(app: &AppState, cx: &mut Context<'_, SettingsView>) -> Self {
        let changes = [
            cx.observe(&app.triggers, |_, _, cx| cx.notify()),
            // A run's new session is listed a moment after the run.
            cx.observe(&app.sidebar, |_, _, cx| cx.notify()),
        ];
        Self {
            triggers: app.triggers.clone(),
            sidebar: app.sidebar.clone(),
            workspaces: app.workspaces.clone(),
            projects: app.projects.clone(),
            project: app.project.clone(),
            open: Rc::clone(&app.open_session),
            _changes: changes,
        }
    }

    /// Where `machine`'s `listed` runs: its session's title, or the project
    /// it starts sessions in.
    fn place(&self, machine: &MachineId, listed: &ListedTrigger, cx: &App) -> String {
        match &listed.trigger.target {
            TriggerTarget::Session { session } => {
                let key = SessionKey::new(machine.clone(), session.clone().into());
                match self.sidebar.read(cx).row(&key) {
                    Some(row) => row.display_title().to_string(),
                    None => format!("Session {}", short_id(session.as_str())),
                }
            }
            TriggerTarget::Workspace { path } => {
                let workspaces = self.workspaces.read(cx);
                let place = Place::new(machine.clone(), path.clone());
                let name = workspaces.find(&[&place]).map_or_else(
                    || folder_name(path),
                    |ix| workspaces.get(ix).name.to_string(),
                );
                format!("New session in {name}")
            }
            // A kind a newer rho sends.
            _ => "Elsewhere".to_owned(),
        }
    }
}

impl SettingsView {
    pub(super) fn triggers_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = self.machine(cx);
        let machines = self.machine_list.read(cx);
        let page = Destination::new();
        if let Some(status) = unreachable_section(machines, &machine) {
            return page.group(status);
        }
        let fields = &self.triggers;
        let state = fields.triggers.read(cx);
        let said = |text: String| {
            Section::new().item(SettingItem::new("Status", value(text, Tone::Muted)))
        };
        match state.listing(&machine) {
            Some(Listing::Reading) | None => page.group(said("Loading…".to_owned()).reading()),
            Some(Listing::Failed(why)) => {
                let (triggers, shown) = (fields.triggers.clone(), machine.clone());
                page.group(said(format!("Couldn't read: {why}")))
                    .tools(move |_, _| {
                        let (triggers, machine) = (triggers.clone(), shown.clone());
                        let refresh = refresh_button("triggers-refresh");
                        h_flex().child(refresh.on_click(move |_, _, cx| {
                            triggers.update(cx, |triggers, cx| triggers.read_again(&machine, cx));
                        }))
                    })
            }
            Some(Listing::TooOld) => {
                let on = pull_requests::on(&machine);
                let text = format!("Update Rho on {on} to see its triggers here.");
                page.group(Section::new().item(outdated_item("triggers-too-old", text, &machine)))
            }
            Some(Listing::Listed(listed)) => {
                let view = cx.entity().downgrade();
                let rows = listed.iter().map(|listed| {
                    let place = fields.place(&machine, listed, cx);
                    Row::new(fields, &machine, listed, place, view.clone(), cx).item()
                });
                let none = listed.is_empty().then(|| nothing("No triggers"));
                page.group(Section::new().items(rows.chain(none)))
                    .action(&["Add a trigger", "Schedule"], add(&machine, view.clone()))
            }
        }
    }
}

/// What adds a trigger on `machine`.
fn add(
    machine: &MachineId,
    view: WeakEntity<SettingsView>,
) -> impl Fn(&Window, &App) -> Button + 'static {
    let machine = machine.clone();
    move |window, cx| {
        let (machine, view) = (machine.clone(), view.clone());
        add_button("trigger-add", "Add trigger…", window, cx).on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| {
                form::open(&this.triggers, &machine, None, window, cx);
            });
        })
    }
}

/// A run of a trigger, which keeps another from being asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    None,
    /// The user asked for it, and it has no answer yet.
    Asked,
    UnderWay,
}

/// A trigger's row.
struct Row {
    triggers: Entity<Triggers>,
    /// The page, whose fields the dialog that edits it reads.
    view: WeakEntity<SettingsView>,
    /// Whether the dialog can show all of it.
    editable: bool,
    machine: MachineId,
    name: SharedString,
    /// When it runs, next, and where.
    schedule: SharedString,
    /// How it stands, and its color, then its last run.
    standing: Vec<(SharedString, Hsla)>,
    why: Option<SharedString>,
    /// The session its text opens, while that is listed: a run's new one is
    /// a moment later, and a deleted one no longer.
    session: Option<SessionKey>,
    open: OpenSession,
    paused: bool,
    run: Run,
    /// Whether a pause or resume the user asked for has no answer yet.
    switching: bool,
}

impl Row {
    fn new(
        fields: &TriggersFields,
        machine: &MachineId,
        listed: &ListedTrigger,
        place: String,
        view: WeakEntity<SettingsView>,
        cx: &App,
    ) -> Self {
        let muted = cx.theme().muted_foreground;
        let standing = Standing::of(listed);
        let schedule: Vec<String> = [Some(when(listed.trigger.when.as_ref())), next_runs(listed)]
            .into_iter()
            .flatten()
            .chain([place])
            .collect();
        let label = standing.label().map(|label| {
            let color = standing.alert(cx.theme()).unwrap_or(muted);
            (label.into(), color)
        });
        let ran = last_ran(listed).map(|ran| (ran.into(), muted));
        let state = fields.triggers.read(cx);
        let asked = |ask| state.asked(machine, &listed.trigger.name, ask);
        let session = match (&listed.last_run, &listed.trigger.target) {
            (Some(run), _) => Some(&run.session),
            (None, TriggerTarget::Session { session }) => Some(session),
            (None, _) => None,
        };
        Self {
            triggers: fields.triggers.clone(),
            view,
            editable: form::can_edit(&listed.trigger),
            machine: machine.clone(),
            name: listed.trigger.name.clone().into(),
            schedule: schedule.join(" · ").into(),
            standing: label.into_iter().chain(ran).collect(),
            why: standing.why().map(SharedString::from),
            session: session
                .map(|session| SessionKey::new(machine.clone(), session.clone().into()))
                .filter(|key| fields.sidebar.read(cx).row(key).is_some()),
            open: Rc::clone(&fields.open),
            paused: listed.trigger.paused,
            run: if asked(Ask::Run) {
                Run::Asked
            } else if standing == Standing::Running {
                Run::UnderWay
            } else {
                Run::None
            },
            switching: asked(Ask::Pause) || asked(Ask::Resume),
        }
    }

    fn id(&self, part: &str) -> SharedString {
        format!("trigger-{part}-{}", self.name).into()
    }

    fn item(self) -> SettingItem {
        let keywords = [self.name.clone(), self.schedule.clone()];
        let keywords = keywords
            .into_iter()
            .chain(self.standing.iter().map(|(text, _)| text.clone()));
        let keywords: Vec<SharedString> = keywords.collect();
        SettingItem::render(move |options, _, cx| self.render(options, cx)).keywords(keywords)
    }

    fn render(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let narrow = options.layout().is_vertical();
        let status = if narrow {
            self.status().flex_1().min_w_0()
        } else {
            self.status().w(STATUS_WIDTH).flex_shrink_0()
        };
        let controls = h_flex()
            .gap(space::SIBLING)
            .child(status)
            .child(self.run_button(options))
            .child(self.switch(options))
            .child(self.menu(options));
        let row = if narrow {
            v_flex().gap(space::SIBLING).child(self.text(cx))
        } else {
            h_flex().gap(space::GROUP).child(self.text(cx))
        };
        v_flex()
            .id(self.id("row"))
            .test_support()
            .w_full()
            .gap(space::PART)
            .text_sm()
            .child(row.w_full().child(controls))
            .children(self.why.clone().map(|why| {
                div()
                    .id(self.id("why"))
                    .test_support()
                    .aria_label(why.clone())
                    .text_color(muted)
                    .child(why)
            }))
            .into_any_element()
    }

    /// Its name over when and where it runs, which open its session, if it
    /// has one.
    fn text(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        // A button would set these tighter than text elsewhere.
        let lines = v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .line_height(LINE)
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .max_w_full()
                    .whitespace_normal()
                    .line_clamp(2)
                    .text_color(theme.muted_foreground)
                    .child(self.schedule.clone()),
            );
        let Some(session) = self.session.clone() else {
            return div().flex_1().min_w_0().child(lines).into_any_element();
        };
        let open = Rc::clone(&self.open);
        Button::new(self.id("open"))
            .text()
            .flex_1()
            .min_w_0()
            .accessibility_label(format!("Open the session of {}", self.name))
            .child(lines)
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open(&session, window, cx);
            })
            .into_any_element()
    }

    fn status(&self) -> ObservedElement<Stateful<Div>> {
        let said: Vec<&str> = self.standing.iter().map(|(text, _)| &**text).collect();
        v_flex()
            .id(self.id("status"))
            .test_support()
            .aria_label(said.join("\n"))
            .children(
                self.standing
                    .iter()
                    .map(|(text, color)| div().text_color(*color).child(text.clone())),
            )
    }

    /// What asks `ask` of it.
    fn asks(&self, ask: Ask) -> impl Fn(&mut Window, &mut App) + 'static {
        let (triggers, machine, name) = (
            self.triggers.clone(),
            self.machine.clone(),
            self.name.clone(),
        );
        move |window, cx| {
            triggers.update(cx, |triggers, cx| {
                triggers.ask(&machine, &name, ask, window, cx);
            });
        }
    }

    fn run_button(&self, options: &RenderOptions) -> Button {
        let run = self.asks(Ask::Run);
        Button::new(self.id("run"))
            .outline()
            .with_size(options.size())
            .label("Run now")
            .accessibility_label(format!("Run {} now", self.name))
            .loading(self.run == Run::Asked)
            .disabled(self.run != Run::None)
            .on_click(move |_, window, cx| run(window, cx))
    }

    fn switch(&self, options: &RenderOptions) -> Switch {
        let toggle = self.asks(if self.paused { Ask::Resume } else { Ask::Pause });
        Switch::new(self.id("on"))
            .accessibility_label(if self.paused {
                format!("Resume {}", self.name)
            } else {
                format!("Pause {}", self.name)
            })
            .checked(!self.paused)
            .with_size(options.size())
            .disabled(self.switching)
            .on_click(move |_, window, cx| toggle(window, cx))
    }

    fn menu(&self, options: &RenderOptions) -> impl gpui_kit::IntoElement {
        let (triggers, machine, name) = (
            self.triggers.clone(),
            self.machine.clone(),
            self.name.clone(),
        );
        let (view, editable) = (self.view.clone(), self.editable);
        more_button(self.id("menu"), &self.name)
            .with_size(options.size())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let edit = {
                    let (view, machine, name) = (view.clone(), machine.clone(), name.clone());
                    move |window: &mut Window, cx: &mut App| {
                        let _ = view.update(cx, |this, cx| {
                            form::open(&this.triggers, &machine, Some(&name), window, cx);
                        });
                    }
                };
                let (triggers, machine, name) = (triggers.clone(), machine.clone(), name.clone());
                menu.item(
                    crate::menus::edit()
                        .disabled(!editable)
                        .on_click(move |_, window, cx| edit(window, cx)),
                )
                .item(crate::menus::delete().on_click(move |_, window, cx| {
                    ask_to_delete(&triggers, &machine, &name, window, cx);
                }))
            })
    }
}

/// The first eight characters of a session's id, which tell sessions
/// apart as Rho's own lists do.
fn short_id(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(end, _)| &id[..end])
}
