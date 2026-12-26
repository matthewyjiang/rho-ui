//! The MCP & hooks page: what the chosen machine's rho configuration sets
//! up for a session in the chosen project (see [`crate::configured`]). Its
//! MCP servers, from `config.toml` and the plugins that apply, each with
//! how a session reaches it and how it stands, which `config.toml`'s can
//! be added, edited, turned on or off and removed ([`mcp`]); then, for
//! hooks, the switch that trusts projects' ([`hooks::trust`]) and its
//! hooks files, the user's and the project's, each saying whether it loads
//! and, when it doesn't, why, and their hooks by event,
//! which can be added, edited, turned on or off and removed ([`hooks`]).
//!
//! A project's plugins and hooks file apply only to sessions in it, so the
//! page reads them for one project: the one of the session or draft on
//! screen when Settings opened, on its machine; else none, which lists the
//! user's own alone. A picker offers the
//! machine's other projects. Opening Settings, or picking a machine or a
//! project, reads afresh; the refresh beside the title reads again.

pub(super) mod form;
mod hooks;
pub(crate) use hooks::trust::ask as ask_to_trust_hooks;
mod mcp;

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::settings_view::{Destination, Section};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState},
    setting::{RenderOptions, SettingItem},
    tooltip::Tooltip,
    Disableable as _, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window,
};

use super::{
    detailed::DetailedRow, machine_picker, narrow::menu_width, outdated_item, status_mark,
    unreachable_section, value, Mark, SettingsView, Tone, CONTROL_REMS,
};
use crate::{
    configured::{Answer, Configured, Reading},
    machines::{MachineId, Machines, Place},
    mcp_status::McpStatus,
    projects::Projects,
    session_view::SessionView,
    window_fit::Room,
    workspaces::{tilde, Workspaces},
};

/// The machine a page shows, and the project it reads there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spot {
    pub(super) machine: MachineId,
    pub(super) workspace: Option<PathBuf>,
}

/// What Settings opens the hooks at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Reveal {
    /// The switch that trusts projects' hooks.
    Trust,
    /// The row of the hooks file at this path.
    File(PathBuf),
}

/// The top of a page of what a machine's rho reads, as MCP & hooks,
/// Plugins and Agents each start: the machine and project pickers and
/// Refresh, over the read the page shows.
pub(super) struct Head<'a> {
    page: Destination,
    /// Its first group: the pickers, then what the page adds.
    pub(super) items: Vec<SettingItem>,
    pub(super) spot: Spot,
    label: SharedString,
    home: Option<PathBuf>,
    pub(super) configured: &'a Configured,
    pub(super) reading: &'a Reading,
}

impl Head<'_> {
    pub(super) fn shown(&self) -> Shown<'_> {
        Shown {
            machine: &self.spot.machine,
            label: &self.label,
            home: self.home.as_deref(),
        }
    }

    /// The page: its first group, then `groups`.
    pub(super) fn page(self, groups: impl IntoIterator<Item = Section>) -> Destination {
        let actions = (!self.items.is_empty()).then(|| Section::new().items(self.items));
        self.page.groups(actions).groups(groups)
    }

    /// The page of a rho that couldn't list `what` (`unread`), saying why.
    pub(super) fn unlisted<T>(self, unread: &Answer<T>, what: &str) -> Destination {
        let status = unlisted(unread, what, &self.shown());
        self.page([Section::named("Status").items(status)])
    }
}

/// The machine a page shows, as its rows name it.
pub(super) struct Shown<'a> {
    pub(super) machine: &'a MachineId,
    pub(super) label: &'a str,
    /// Its home, which paths show as `~`.
    pub(super) home: Option<&'a Path>,
}

impl Shown<'_> {
    /// The machine, as a sentence names it.
    pub(super) fn place(&self) -> String {
        crate::machines::place(self.machine, self.label)
    }
}

/// The page's own state: which project it shows on each machine. Plugins
/// shows the same.
pub(super) struct ConfiguredFields {
    pub(super) configured: Entity<Configured>,
    pub(super) projects: Entity<Projects>,
    pub(super) workspaces: Entity<Workspaces>,
    /// The project on screen when Settings opened, which its machine shows
    /// until another is picked there.
    shown: Option<Place>,
    /// The project picked on each machine; `None` picks none.
    picked: Vec<(MachineId, Option<PathBuf>)>,
    /// The MCP mark of the session on screen, in `shown`, which says how
    /// that session sees each server. The session makes it once its replay
    /// catches up, and anew after a reconnect, so this follows it, with
    /// what redraws the page as it changes.
    session_mcp: Option<(Entity<McpStatus>, Subscription)>,
    /// The row Settings opened at, while the page's read isn't in yet
    /// ([`SettingsView::keep_hooks_revealed`]).
    revealing: Option<Reveal>,
    _subscriptions: Vec<Subscription>,
}

impl ConfiguredFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        configured: Entity<Configured>,
        shown: Option<Place>,
        session: Option<Entity<SessionView>>,
        projects: Entity<Projects>,
        workspaces: Entity<Workspaces>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let mut subscriptions = vec![
            cx.observe(&configured, |_, _, cx| cx.notify()),
            cx.observe(&projects, |_, _, cx| cx.notify()),
            // A machine connecting: read it, if it is the one shown.
            cx.observe(machines, |this, _, cx| {
                let Spot { machine, workspace } = this.configured_target(cx);
                this.configured.configured.update(cx, |configured, cx| {
                    configured.ensure_read(&machine, workspace, cx);
                });
                cx.notify();
            }),
        ];
        subscriptions.extend(session.as_ref().map(|session| {
            cx.observe(session, |this, session, cx| {
                let mark = session.read(cx).mcp_status().cloned();
                this.configured.follow_mark(mark, cx);
            })
        }));
        let mark = session.and_then(|session| session.read(cx).mcp_status().cloned());
        let mut fields = Self {
            _subscriptions: subscriptions,
            configured,
            projects,
            workspaces,
            shown,
            picked: Vec::new(),
            session_mcp: None,
            revealing: None,
        };
        fields.follow_mark(mark, cx);
        fields
    }

    /// Reads `machine` afresh, for its project.
    pub(super) fn read(&self, machine: &MachineId, cx: &mut App) {
        let workspace = self.workspace(machine);
        self.configured.update(cx, |configured, cx| {
            configured.read(machine, workspace, cx);
        });
    }

    /// Shows how `mark` sees each server, and redraws as it changes.
    fn follow_mark(&mut self, mark: Option<Entity<McpStatus>>, cx: &mut Context<'_, SettingsView>) {
        if mark.as_ref() == self.session_mcp.as_ref().map(|(shown, _)| shown) {
            return;
        }
        self.session_mcp = mark.map(|mark| {
            let redraw = cx.observe(&mark, |_, _, cx| cx.notify());
            (mark, redraw)
        });
        cx.notify();
    }

    /// The project `machine` shows: the one picked there, else the one on
    /// screen if it is there.
    fn workspace(&self, machine: &MachineId) -> Option<PathBuf> {
        match self.picked.iter().find(|(on, _)| on == machine) {
            Some((_, picked)) => picked.clone(),
            None => self
                .shown
                .as_ref()
                .filter(|place| place.machine == *machine)
                .map(|place| place.path.clone()),
        }
    }
}

impl SettingsView {
    /// The machine the page shows, and the project it reads there.
    pub(super) fn configured_target(&self, cx: &App) -> Spot {
        let machine = self.machine(cx);
        let workspace = self.configured.workspace(&machine);
        Spot { machine, workspace }
    }

    /// Shows `what` of the hooks.
    pub(super) fn reveal_hooks(&mut self, what: Reveal, cx: &mut Context<'_, Self>) {
        self.configured.revealing = Some(what);
        self.show_page();
        // The page has the switch before its read, and a file's row not.
        self.panel
            .update(cx, |panel, cx| panel.reveal_item(hooks::trust::ROW, cx));
    }

    /// Shows that row again once the page's read is in, whose MCP servers
    /// push it down, unless the user went to a page other than `page_ix`,
    /// this one, or typed a search meanwhile, which showing it would clear.
    pub(super) fn keep_hooks_revealed(&mut self, page_ix: usize, cx: &mut Context<'_, Self>) {
        let Spot { machine, workspace } = self.configured_target(cx);
        let read = self.configured.configured.read(cx);
        let row = match &self.configured.revealing {
            None => return,
            Some(Reveal::Trust) => hooks::trust::ROW.into(),
            Some(Reveal::File(path)) => hooks::file_row(path),
        };
        if read.asking(&machine) || read.reading_in(&machine, workspace.as_deref()).is_none() {
            return;
        }
        self.configured.revealing = None;
        let panel = self.panel.read(cx);
        if panel.selected_index().page_ix == page_ix && panel.query(cx).is_empty() {
            self.panel
                .update(cx, |panel, cx| panel.reveal_item(row, cx));
        }
    }

    /// Reads the machine shown for `workspace`, and keeps it picked there.
    fn pick_configured_project(&mut self, workspace: Option<PathBuf>, cx: &mut Context<'_, Self>) {
        let machine = self.machine(cx);
        let fields = &mut self.configured;
        fields.picked.retain(|(on, _)| *on != machine);
        fields.picked.push((machine.clone(), workspace.clone()));
        fields.configured.update(cx, |configured, cx| {
            configured.read(&machine, workspace, cx);
        });
        cx.notify();
    }

    /// `page`'s [`Head`]; or the page as it stands while its machine
    /// can't be reached or its read isn't in.
    pub(super) fn configured_head<'a>(
        &'a self,
        page: Destination,
        view: WeakEntity<Self>,
        cx: &'a App,
    ) -> Result<Head<'a>, Box<Destination>> {
        let spot = self.configured_target(cx);
        let machines = self.machine_list.read(cx);

        let scope = machine_picker(machines, &spot.machine, view.clone());
        if let Some(status) = unreachable_section(machines, &spot.machine) {
            return Err(Box::new(page.tools(scope).group(status)));
        }
        let fields = &self.configured;
        let home = fields.workspaces.read(cx).home(&spot.machine);
        let project = project_picker(
            fields.projects.read(cx),
            &spot.machine,
            spot.workspace.as_deref(),
            home.as_deref(),
            view,
        );
        let refresh = refresh_button(&fields.configured, &spot.machine, spot.workspace.clone());
        let page = page
            .tools(move |window, cx| {
                scope(window, cx)
                    .child(project(window, cx))
                    .child(refresh(window, cx))
            })
            .with_project();
        let configured = fields.configured.read(cx);
        let reading = configured.reading_in(&spot.machine, spot.workspace.as_deref());
        let Some(reading) = reading else {
            let status = SettingItem::new("Status", value("Reading…", Tone::Muted));
            return Err(Box::new(page.group(Section::new().item(status).reading())));
        };
        Ok(Head {
            page,
            items: Vec::new(),
            label: machines.label(&spot.machine),
            home,
            spot,
            configured,
            reading,
        })
    }

    pub(super) fn configured_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let view = cx.entity().downgrade();
        let page = Destination::new("MCP & hooks", Lucide::Plug);
        let trust = {
            let machine = self.machine(cx);
            let shown = Shown {
                machine: &machine,
                label: &self.machine_list.read(cx).label(&machine),
                home: None,
            };
            hooks::trust::item(&shown, &self.rho.settings, cx)
        };
        let head = match self.configured_head(page, view, cx) {
            Ok(head) => head,
            Err(page) => {
                return page.groups(trust.map(|trust| Section::named("Hooks").item(trust)))
            }
        };
        let reading = head.reading;
        if let Reading {
            mcp: Answer::TooOld,
            hooks: Answer::TooOld,
            ..
        } = reading
        {
            let status = too_old(&head.shown(), "its MCP servers and hooks");
            return head.page([Section::named("Status").item(status)]);
        }
        let fields = &self.configured;
        let machine = &head.spot.machine;
        let shown = head.shown();
        let session = fields
            .shown
            .as_ref()
            .filter(|place| place.machine == *machine)
            .and(fields.session_mcp.as_ref().map(|(mark, _)| mark));
        let mcp = mcp::mcp_group(
            &reading.mcp,
            &mcp::McpPage {
                shown: &shown,
                configured: &fields.configured,
                auths: &self.providers.auths,
                session,
                held: head.configured.mcp_busy(machine),
                entries: &reading.mcp_entries,
            },
            cx,
        );
        // The switch that trusts projects' hooks comes with Rho's settings.
        let is_reading = trust.is_none() && self.rho_settings(cx).is_reading(machine);
        let hooks = hooks::hooks_groups(
            &reading.hooks,
            &hooks::HooksPage {
                shown: &shown,
                configured: &fields.configured,
                workspace: reading.workspace.as_deref(),
                held: head.configured.hooks_busy(machine),
                entries: &reading.hook_entries,
            },
            trust,
            cx,
        );
        head.page(std::iter::once(mcp.when(is_reading, Section::reading)).chain(hooks))
    }
}

/// The quiet line of a rho too old to list `what`, and what updates it.
pub(super) fn too_old(shown: &Shown<'_>, what: &str) -> SettingItem {
    let text = format!("Rho on {} is too old to list {what}.", shown.label);
    outdated_item("configured-too-old", text, shown.machine)
}

#[derive(Clone, PartialEq)]
struct ProjectChoice {
    short: SharedString,
    title: SharedString,
    path: Option<PathBuf>,
}

impl ProjectChoice {
    fn label(&self, text: SharedString) -> gpui_kit::AnyElement {
        let full = self.title.clone();
        div()
            .id("project-path")
            .min_w_0()
            .truncate()
            .child(text)
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .into_any_element()
    }
}

impl SelectItem for ProjectChoice {
    fn display_title(&self) -> Option<gpui_kit::AnyElement> {
        Some(self.label(self.short.clone()))
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.label(self.title.clone())
    }

    type Value = Option<PathBuf>;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.path
    }
}

struct ProjectPicker {
    state: Entity<SelectState<SearchableVec<ProjectChoice>>>,
    choices: Vec<ProjectChoice>,
    machine: MachineId,
    _subscription: Subscription,
}

/// The project picker's width in a narrow window before it grows: enough for
/// "No project" and its caret.
const PROJECT_REMS: f32 = 7.;

/// The picker of the project to read for, among `machine`'s projects,
/// set to `workspace`; "No project" shows only user settings.
fn project_picker(
    projects: &Projects,
    machine: &MachineId,
    workspace: Option<&Path>,
    home: Option<&Path>,
    view: WeakEntity<SettingsView>,
) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyElement {
    let mut paths: Vec<PathBuf> = projects
        .roots()
        .filter(|root| root.machine == *machine)
        .map(|root| root.path.clone())
        .collect();
    // The project on screen, even if it is no longer on the list.
    if let Some(workspace) = workspace.filter(|shown| !paths.iter().any(|path| path == shown)) {
        paths.push(workspace.to_path_buf());
    }
    let mut choices = vec![ProjectChoice {
        title: "No project".into(),
        short: "No project".into(),
        path: None,
    }];
    let mut names = std::collections::HashMap::new();
    names.insert(Some(std::ffi::OsStr::new("No project")), 1);
    for path in &paths {
        *names.entry(path.file_name()).or_insert(0) += 1;
    }
    choices.extend(paths.iter().map(|path| {
        let title = SharedString::from(tilde(path, home));
        let short = if names[&path.file_name()] > 1 {
            title.clone()
        } else {
            crate::repo::folder_name(path).into()
        };
        ProjectChoice {
            title,
            short,
            path: Some(path.clone()),
        }
    }));
    let current = workspace.map(Path::to_path_buf);
    let machine = machine.clone();
    move |window, cx| {
        let picker = window.use_keyed_state("extension-project", cx, |window, cx| {
            let state = cx.new(|cx| {
                SelectState::new(SearchableVec::new(choices.clone()), None, window, cx)
                    .searchable(true)
            });
            let view = view.clone();
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |_, _, event: &SelectEvent<SearchableVec<ProjectChoice>>, window, cx| {
                    if let SelectEvent::Confirm(Some(path)) = event {
                        let _ = view.update(cx, |this, cx| {
                            this.pick_configured_project(path.clone(), cx);
                            this.focus_view(window, cx);
                        });
                    }
                },
            );
            ProjectPicker {
                state,
                choices: choices.clone(),
                machine: machine.clone(),
                _subscription: subscription,
            }
        });
        let listed = picker.read(cx);
        let state = listed.state.clone();
        let relist = listed.machine != machine || listed.choices != choices;
        if relist {
            picker.update(cx, |picker, _| {
                picker.choices.clone_from(&choices);
                picker.machine.clone_from(&machine);
            });
        }
        if relist || state.read(cx).selected_value() != Some(&current) {
            state.update(cx, |state, cx| {
                if relist {
                    state.set_items(SearchableVec::new(choices.clone()), window, cx);
                }
                state.set_selected_value(&current, window, cx);
            });
        }
        div()
            .min_w_0()
            .map(|this| match Room::of(window) {
                Room::Sides => this.w(rems(CONTROL_REMS)).max_w_full(),
                // On the machine's line, it takes the room the name leaves.
                Room::Page => this.flex_basis(rems(PROJECT_REMS)).flex_grow(1.),
            })
            .child(
                Select::new(&state)
                    .id("configured-project")
                    .menu_width(menu_width(31.25, window))
                    .accessibility_label("Project")
                    .search_placeholder("Find a project…")
                    .small(),
            )
            .into_any_element()
    }
}

/// Reads `machine`'s again for `workspace`; it spins while a read runs.
pub(super) fn refresh_button(
    configured: &Entity<Configured>,
    machine: &MachineId,
    workspace: Option<PathBuf>,
) -> impl Fn(&mut gpui_kit::Window, &mut App) -> Button + 'static {
    let (configured, machine) = (configured.clone(), machine.clone());
    let read = {
        let (configured, machine) = (configured.clone(), machine.clone());
        Rc::new(move |cx: &mut App| {
            configured.update(cx, |configured, cx| {
                configured.read(&machine, workspace.clone(), cx);
            });
        })
    };
    move |_, cx| {
        let asking = configured.read(cx).asking(&machine);
        let read = Rc::clone(&read);
        // Small, as Kit's own Reset in the page's header is.
        Button::new("configured-refresh")
            .ghost()
            .small()
            .icon(IconName::RotateCw)
            .accessibility_label("Refresh")
            .tooltip("Refresh")
            .loading(asking)
            .disabled(asking)
            .on_click(move |_, _, cx| read(cx))
    }
}

/// A row titled `title`, whose control says `status` as `mark` reads, its
/// `lines` under the title. `id` names the status for tests, labelled
/// "title: status".
fn status_item(
    id: String,
    title: impl Into<SharedString>,
    (mark, status): (Mark, &'static str),
    lines: impl IntoIterator<Item = String>,
) -> SettingItem {
    let title: SharedString = title.into();
    let details = format!("{id}-details");
    let (id, label) = (SharedString::from(id), format!("{title}: {status}"));
    let controls = move |_: &RenderOptions, _: &mut Window, cx: &mut App| {
        status_mark(id.clone(), label.clone(), mark, status, cx)
    };
    DetailedRow::new(details, title, lines, [], controls).item()
}

/// A section that couldn't be read: `failed`'s reason, or that the rho is
/// too old for it, as `what` names it.
pub(super) fn unlisted<T>(
    listed: &Answer<T>,
    what: &str,
    shown: &Shown<'_>,
) -> Option<SettingItem> {
    match listed {
        Answer::Listed(_) => None,
        Answer::TooOld => Some(too_old(shown, what)),
        Answer::Failed(why) => Some(status_item(
            format!("configured-failed-{what}"),
            format!("Couldn't list {what}"),
            (Mark::Bad, "Failed"),
            vec![why.to_string()],
        )),
    }
}

/// `url` with what most often holds a token by accident left out, as the
/// page may be screen-shared: its user and password, its query's values,
/// and its fragment, each as "…". The host, path and query keys stay, so
/// servers can still be told apart. A string that isn't a URL keeps its
/// query and fragment the same way.
pub(super) fn redacted_url(url: &str) -> String {
    const HIDDEN: &str = "…";
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (url, None),
    };
    let (rest, query) = match rest.split_once('?') {
        Some((rest, query)) => (rest, Some(query)),
        None => (rest, None),
    };
    let mut out = match rest.split_once("://") {
        Some((scheme, after)) => {
            let (authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
            let host = match authority.rsplit_once('@') {
                Some((_, host)) => format!("{HIDDEN}@{host}"),
                None => authority.to_owned(),
            };
            format!("{scheme}://{host}{path}")
        }
        None => rest.to_owned(),
    };
    if let Some(query) = query {
        let pairs: Vec<String> = query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((key, "")) => format!("{key}="),
                Some((key, _)) => format!("{key}={HIDDEN}"),
                // A bare item may be the token itself.
                None if pair.is_empty() => String::new(),
                None => HIDDEN.to_owned(),
            })
            .collect();
        out.push('?');
        out.push_str(&pairs.join("&"));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        if !fragment.is_empty() {
            out.push_str(HIDDEN);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::redacted_url;

    /// A token in an HTTP server's URL doesn't show; what tells servers
    /// apart does.
    #[test]
    fn urls_hide_their_credentials_and_query_values() {
        let cases = [
            ("https://api.example.com/mcp", "https://api.example.com/mcp"),
            ("http://localhost:8080", "http://localhost:8080"),
            (
                "https://api.example.com/mcp?key=sk-123",
                "https://api.example.com/mcp?key=…",
            ),
            (
                "https://h.example/mcp?a=1&b=&token",
                "https://h.example/mcp?a=…&b=&…",
            ),
            (
                "https://user:pass@h.example:443/mcp",
                "https://…@h.example:443/mcp",
            ),
            ("https://tok@h.example?x=1", "https://…@h.example?x=…"),
            // An @ in the path is no user.
            ("https://h.example/@team/mcp", "https://h.example/@team/mcp"),
            (
                "https://h.example/cb#access_token=abc",
                "https://h.example/cb#…",
            ),
            ("https://h.example/mcp?", "https://h.example/mcp?"),
        ];
        for (url, shown) in cases {
            assert_eq!(redacted_url(url), shown, "{url}");
        }
    }
}
