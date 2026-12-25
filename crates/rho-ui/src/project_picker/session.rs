//! The project window, over the draft's page, which both kinds of draft
//! share, with its checkboxes and Space; and the quiet controls under the
//! page's composer, the machine and, for a session's draft, the checkout.
//! What a lead's draft's checks mean is [`super::lead`]'s.
//!
//! The window lists, on one line each, every checkout on the draft's
//! machine while that machine takes drafts, and each other project once:
//! its newest checkout on a machine that takes drafts, else its newest
//! ([`Presence::takes_drafts`]). A row on another machine says which, and
//! picking it moves the draft there; one on a machine asleep or that
//! rho-ui can't reach is dimmed and can't be picked. Space checks the
//! selected project, and from then each row has a checkbox: the session
//! starts in the first checked and reaches the others, which must be on
//! its machine, so the rows on the others dim. The picker owns the window:
//! it opens it, and closes it as it picks, so it never closes a dialog of
//! anyone else's.

use std::cell::Cell;
use std::collections::HashMap;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    kbd::Kbd,
    list::{List, ListItem, ListState},
    menu::PopupMenuItem,
    separator::Separator,
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    accesskit::Toggled, div, rems, Anchor, AnyElement, App, Context, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{
    checkbox, element_id, folder_tile, line, machine_menu, with_remove, CheckProject, Pick,
    ProjectList, ProjectPicker, Row, Start, Tone, CONTEXT, LINE_TILE_REMS, SEARCH_BORDER,
    SEARCH_REMS,
};
use rho_ui_core::Checkout;

use crate::{
    badge::Badge,
    cloning::Source,
    design::{quiet, space, TOOL},
    folders::Typed,
    held_menu::HeldMenuExt as _,
    keys,
    machines::{self, MachineId, Presence},
    menus::DropdownMenu as _,
    project_stack::{self, Naming},
    session_list::contains_ignore_case,
    view_focus::StartWord,
    workspaces,
};

/// The window's width, in rems: as wide as Search across sessions' less a
/// tenth, which holds a project's name, path, machine and age on one line.
/// It measured 574 px at a 16 px rem, in rho-ui's narrowest window, 720 px.
const WINDOW_REMS: f32 = 36.;
/// Rows the window shows before it scrolls: about a week of projects for
/// someone in a handful. At eight, with No project and Add project… under
/// them, the window measured 369 px tall at a 16 px rem, and in rho-ui's
/// smallest window, 720 by 480 px, ran from 48.5 px (Kit's offset of a
/// tenth) to 417.5 px.
const WINDOW_ROWS: u8 = 8;
/// A row's height: measured at 32 px with a 16 px rem and 40 px with a
/// 20 px rem.
const LINE_ROW_REMS: f32 = 2.;
/// What the row that starts a session in no project reads.
const NO_PROJECT: &str = "No project";
/// The No project row's element ID.
const NO_PROJECT_ID: &str = "project-none";
/// The age column's width, which keeps the machine tags in line: the
/// widest age, "11mo" in `text_xs`, measured 30.9 px at a 16 px rem.
const AGE_REMS: f32 = 2.;

impl ProjectPicker {
    /// Opens the project window over the page, the keyboard in its search
    /// on the draft's own project, so Enter keeps it, or after a tap in a
    /// page on the window alone ([`keys::raises_keyboard`]). A search left
    /// there last time goes, or Enter could take another project. Closing
    /// it gives the keyboard back to `return_to`. Nothing with no projects
    /// to list, or with a dialog open.
    pub(crate) fn open_window(
        &mut self,
        return_to: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.window_open || window.has_active_dialog(cx) || !self.has_projects(cx) {
            return;
        }
        self.list.update(cx, |list, cx| {
            list.set_query("", window, cx);
            // A draft in several projects opens with them checked: those
            // still on the list, as sync keeps them, since one removed has
            // no row to uncheck.
            let this = list.delegate_mut();
            this.checks = if this.start_added().is_empty() {
                Vec::new()
            } else {
                let workspaces = this.workspaces.read(cx);
                let own = this
                    .start()
                    .and_then(Pick::folder)
                    .and_then(|folder| workspaces.find(&[folder]));
                own.into_iter()
                    .chain(this.start_added().iter().copied())
                    .filter(|ix| this.known.contains(ix))
                    .collect()
            };
        });
        // Kit gives the keyboard back to what had it when the window closes.
        window.focus(return_to, cx);
        self.window_open = true;
        let picker = cx.entity();
        let first = Cell::new(true);
        crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
            if first.replace(false) {
                picker.update(cx, |picker, cx| {
                    if keys::raises_keyboard(window, cx) {
                        // A first letter typed there searches.
                        window.focus(&picker.window_focus, cx);
                    } else {
                        picker.focus(window, cx);
                    }
                });
            }
            let (content, closed) = (picker.clone(), picker.downgrade());
            // Kit's search field draws its spinner, or with text its own
            // ×, where the window's × sits: one at a time.
            let quiet = picker.read(cx).quiet_search(cx);
            let dialog = dialog
                .entrance(DialogEntrance::Fade)
                .w(window.rem_size() * WINDOW_REMS)
                .p_0()
                .close_button(quiet)
                // Escape, or a click outside.
                .on_close(move |_, _, cx| {
                    let _ = closed.update(cx, ProjectPicker::dismissed);
                });
            crate::confirm::holding(dialog, move || content.clone())
        });
    }

    /// Shows `source`, which is being cloned, in the project window, if it
    /// is open. One whose URL is no search shows on its project's row.
    pub(crate) fn show_clone(
        &mut self,
        source: &Source,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.window_open && Source::typed(&source.url).is_some() {
            self.search(&source.url, window, cx);
        }
    }

    /// Puts the first letter typed with the keyboard on the window alone in
    /// its search, which takes the keyboard.
    fn first_letter(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.window_focus.is_focused(window) {
            return;
        }
        if let Some(text) = keys::written(&event.keystroke, cx) {
            self.search(&text, window, cx);
            cx.stop_propagation();
        }
    }

    /// Forgets the project window the user closed without picking, and the
    /// projects checked in it, so a clone landing later doesn't start in
    /// them.
    pub(super) fn dismissed(&mut self, cx: &mut Context<'_, Self>) {
        self.window_open = false;
        self.list
            .update(cx, |list, _| list.delegate_mut().checks.clear());
    }

    /// Whether the window's search is empty and still, so its field has
    /// nothing at its right end.
    fn quiet_search(&self, cx: &App) -> bool {
        let list = self.list.read(cx).delegate();
        list.query.is_empty() && !list.searching
    }

    /// Closes the project window, if it is open: only then is the newest
    /// dialog the window, as no dialog opens over another.
    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut App) {
        if self.window_open {
            self.window_open = false;
            window.close_dialog(cx);
        }
    }

    /// The window's content: the search and the projects, then No project
    /// and Add project…, which stay in sight however long the list, with
    /// Space's hint, or once projects are checked, Start in them. A lead's
    /// draft has no No project, as a lead always works in its own folder,
    /// and says how many it picked instead. The list is as tall as its
    /// matches, up to [`WINDOW_ROWS`].
    pub(super) fn render_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let rem = window.rem_size();
        let lead = self.list.read(cx).delegate().lead().is_some();
        let rows = self.list.read(cx).delegate().rows.len();
        let rows = f32::from(u8::try_from(rows).unwrap_or(u8::MAX).clamp(1, WINDOW_ROWS));
        v_flex()
            .id("project-picker")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.window_focus)
            .on_key_down(cx.listener(Self::first_letter))
            .on_action(cx.listener(|this, _: &StartWord, window, cx| {
                if this.window_focus.is_focused(window) {
                    this.focus(window, cx);
                }
            }))
            .on_action(cx.listener(Self::check_selected))
            .w_full()
            .min_h_0()
            .child(self.list.read(cx).delegate().menu.clone())
            .child(
                // The padding sits outside the list's height, which holds
                // its rows whole.
                v_flex().min_h_0().p_1().child(
                    v_flex()
                        .h(rem * (SEARCH_REMS + rows * LINE_ROW_REMS) + SEARCH_BORDER)
                        .min_h(rem * (SEARCH_REMS + LINE_ROW_REMS) + SEARCH_BORDER)
                        .flex_shrink(1.)
                        .child(
                            List::new(&self.list)
                                .search_placeholder("Search projects or type a path"),
                        ),
                ),
            )
            .child(Separator::horizontal())
            .when(!lead, |this| {
                this.child(div().px_1().pt_1().child(self.render_no_project(cx)))
            })
            .child(
                h_flex()
                    .px_2()
                    .py_1p5()
                    .justify_between()
                    .gap(space::SIBLING)
                    .child(self.render_add(cx))
                    .map(|this| {
                        if lead {
                            this.child(self.render_count(cx))
                        } else {
                            this.child(self.render_start(window, cx))
                        }
                    }),
            )
    }

    /// The footer's right: Space's hint, or with projects checked, Start
    /// in them.
    fn render_start(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let list = self.list.read(cx).delegate();
        if list.checks.is_empty() {
            return h_flex()
                .flex_shrink_0()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .children(Kbd::binding_for_action(
                    &CheckProject,
                    Some(CONTEXT),
                    window,
                ))
                .child("adds another")
                .into_any_element();
        }
        let workspaces = list.workspaces.read(cx);
        let checked: Vec<_> = list.checks.iter().map(|&ix| workspaces.get(ix)).collect();
        let names = project_stack::names(&checked, Naming::Short);
        Button::new("project-start")
            .primary()
            .with_size(TOOL)
            .flex_shrink_0()
            .label(format!("Start in {names}"))
            .on_click(cx.listener(|this, _, window, cx| this.start_checked(None, window, cx)))
            .into_any_element()
    }

    /// Space: checks or unchecks the selected project, as its checkbox
    /// does; in a lead's draft, as a click does. In a typed path, which may
    /// hold spaces, it types one instead.
    fn check_selected(
        &mut self,
        _: &CheckProject,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let list = self.list.read(cx);
        let delegate = list.delegate();
        let selected = list.selected_index();
        let row = selected.and_then(|ix| delegate.rows.get(ix.row).cloned());
        if delegate.types_path(cx) {
            cx.propagate();
            return;
        }
        match (row, selected) {
            (Some(Row::Project(ix)), _) => self.toggle_check(ix, window, cx),
            // A lead's pick its machine lacks: unchecks it.
            (Some(Row::Missing(_)), Some(selected)) => self.pick(selected, window, cx),
            _ => cx.propagate(),
        }
    }

    /// Checks the project at `ix`, or unchecks it. The first checked is
    /// where the session starts; the others must be on its machine. In a
    /// lead's draft, picks it or unpicks it.
    pub(super) fn toggle_check(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.list.read(cx).delegate().lead().is_some() {
            self.change_picks(window, cx, |picks, landing, _| picks.toggle(ix, landing));
            return;
        }
        self.relist(window, cx, |list, cx| {
            if let Some(at) = list.checks.iter().position(|&checked| checked == ix) {
                list.checks.remove(at);
            } else if list.checkable(ix, cx) {
                list.checks.push(ix);
            }
        });
    }

    /// Starts the session in the projects checked, and `also` if it can
    /// join them: the first checked is its own, the rest added.
    pub(super) fn start_checked(
        &mut self,
        also: Option<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let list = self.list.read(cx).delegate();
        // One checked whose machine went to sleep since can't be reached.
        let workspaces = list.workspaces.read(cx);
        let mut checks: Vec<usize> = list
            .checks
            .iter()
            .copied()
            .filter(|&ix| list.takes_drafts(workspaces.get(ix).machine(), cx))
            .collect();
        if let Some(ix) = also.filter(|ix| !checks.contains(ix) && list.joins(*ix, cx)) {
            checks.push(ix);
        }
        let Some((&first, added)) = checks.split_first() else {
            return;
        };
        let place = list.workspaces.read(cx).get(first).place().clone();
        let start = Start {
            pick: Pick::Folder(place),
            added: added.to_vec(),
        };
        self.picked(start, window, cx);
    }

    /// No project's row, under the list: picks it.
    fn render_no_project(&self, cx: &mut Context<'_, Self>) -> ListItem {
        let radius = cx.theme().radius;
        self.list
            .read(cx)
            .delegate()
            .no_project_item(cx)
            .rounded(radius)
            .on_click(cx.listener(|this, _, window, cx| {
                let machine = this.list.read(cx).delegate().machine().clone();
                this.picked(Start::alone(Pick::NoProject(machine)), window, cx);
            }))
    }

    /// The quiet controls under a session's draft's composer: with more
    /// than one machine, the machine the session runs on, and in a git
    /// project, where it works.
    pub(crate) fn render_page_controls(&self, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let mut controls = Vec::new();
        if let Some(machine) = self.render_page_machine(cx) {
            controls.push(machine);
        }
        if let Some(checkout) = self.render_checkout(cx) {
            controls.push(checkout.into_any_element());
        }
        controls
    }

    /// The button naming where the session works, with a menu to choose:
    /// the project's checkout, or a new worktree. Nothing outside git.
    fn render_checkout(&self, cx: &mut Context<'_, Self>) -> Option<impl IntoElement> {
        if !self.in_repository(cx) {
            return None;
        }
        let current = self.checkout(cx);
        let label = match current {
            Checkout::NewWorktree => "New worktree",
            Checkout::Local => "Local",
        };
        let view = cx.entity().downgrade();
        let button = Button::new("project-checkout")
            .custom(quiet(cx))
            .with_size(TOOL)
            .flex_shrink_0()
            .icon(
                Icon::new(gpui_kit::assets::IconName::GitBranch)
                    .text_color(cx.theme().muted_foreground),
            )
            .label(label)
            .accessibility_label("Checkout")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                [
                    (Checkout::Local, "Local"),
                    (Checkout::NewWorktree, "New worktree"),
                ]
                .into_iter()
                .fold(menu, |menu, (checkout, name)| {
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(name)
                            .checked(checkout == current)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |_, cx| Self::set_checkout(checkout, cx));
                            }),
                    )
                })
            });
        Some(button)
    }

    /// Why the draft's machine can't take its session, while rho-ui can't
    /// reach it. One asleep says so beside its name instead.
    pub(crate) fn reach_note(&self, cx: &App) -> Option<SharedString> {
        let list = self.list.read(cx).delegate();
        let machine = list.machine();
        let presence = list.presence(machine, cx);
        if presence.takes_drafts() || presence.is_asleep() {
            return None;
        }
        let machines = list.machines.read(cx);
        let note = machines::unreachable_note(machines, machine).or_else(|| presence.words())?;
        Some(note.into())
    }

    /// The machine a session's draft runs on, with more than one: a menu of
    /// the machines that hold a checkout of its project, or outside the
    /// user's projects of every machine, unless that leaves no other. One
    /// asleep says since when, after its moon.
    fn render_page_machine(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let list = self.list.read(cx).delegate();
        let machines = list.machines.read(cx);
        if !machines.several() {
            return None;
        }
        let current = list.machine().clone();
        // In one of the user's projects, the machines that hold it; in any
        // other folder, or none, every machine, whose home it moves to.
        let in_project = self.in_project(cx);
        let choices = self.machine_choices(
            |machine| *machine == current || !in_project || list.checkout_on(machine, cx).is_some(),
            cx,
        );
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let button = Button::new("project-machine")
            .custom(quiet(cx))
            .with_size(TOOL)
            .flex_shrink_0()
            .icon(Icon::new(machines.icon(&current)).text_color(muted))
            .label(machines.label(&current))
            .accessibility_label("Machine");
        let presence = list.presence(&current, cx);
        let button = if choices.len() > 1 {
            let view = cx.entity().downgrade();
            button
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    machine_menu(menu, &choices, &current, &view)
                })
                .into_any_element()
        } else {
            button.into_any_element()
        };
        let asleep = presence.words().filter(|_| presence.is_asleep());
        Some(
            h_flex()
                .gap_1()
                .child(button)
                .when_some(asleep, |this, words| {
                    this.child(
                        h_flex()
                            .id("project-machine-asleep")
                            .test_support()
                            .aria_label(SharedString::from(words.clone()))
                            .gap_1()
                            .text_xs()
                            .text_color(muted)
                            .child(machines::moon(theme))
                            .child(words),
                    )
                })
                .into_any_element(),
        )
    }
}

impl ProjectList {
    /// Whether the project at `ix` can be checked: on a machine that takes
    /// drafts, and the machine of those checked already, as the projects a
    /// session reaches are all on its machine.
    pub(super) fn checkable(&self, ix: usize, cx: &App) -> bool {
        let workspaces = self.workspaces.read(cx);
        let workspace = workspaces.get(ix);
        let machine = workspace.machine();
        let first = self
            .checks
            .first()
            .map(|&first| workspaces.get(first).machine());
        // One checkout of each project: another of one checked adds nothing.
        let repeats = self.checks.iter().any(|&checked| {
            checked != ix && workspaces.get(checked).project_key() == workspace.project_key()
        });
        self.takes_drafts(machine, cx) && first.is_none_or(|first| first == machine) && !repeats
    }

    /// Whether the project at `ix` is checked, or can join those checked,
    /// on a machine that takes drafts still.
    pub(super) fn joins(&self, ix: usize, cx: &App) -> bool {
        let machine = self.workspaces.read(cx).get(ix).machine();
        self.takes_drafts(machine, cx) && (self.checks.contains(&ix) || self.checkable(ix, cx))
    }

    /// Whether the search holds a path on the draft's machine.
    fn types_path(&self, cx: &App) -> bool {
        let machine = self.machine();
        let home = self.workspaces.read(cx).home(machine);
        Typed::parse(
            &self.query,
            home.as_deref(),
            self.workspaces.read(cx).path_style(machine),
        )
        .is_some()
    }

    /// The draft's machine's scratch root, with the home directory as `~`,
    /// once found; what No project's row says it works in.
    fn scratch_path(&self, cx: &App) -> Option<SharedString> {
        let workspaces = self.workspaces.read(cx);
        let machine = self.machine();
        let root = workspaces.scratch_root(machine)?;
        Some(workspaces::tilde(root, workspaces.home(machine).as_deref()).into())
    }

    /// No project's row: a tile without a badge, and its scratch root.
    fn no_project_item(&self, cx: &App) -> ListItem {
        let toggled = if matches!(self.start(), Some(Pick::NoProject(_))) {
            Toggled::True
        } else {
            Toggled::False
        };
        ListItem::new(NO_PROJECT_ID)
            .accessibility_label(NO_PROJECT)
            .aria_toggled(toggled)
            .child(line(
                folder_tile(
                    Icon::new(gpui_kit::assets::IconName::SquareDashed),
                    LINE_TILE_REMS,
                    cx,
                )
                .into_any_element(),
                NO_PROJECT.into(),
                self.scratch_path(cx).unwrap_or_default(),
                cx,
            ))
    }

    /// A session's draft's rows, of the checkouts in `order`, most recently
    /// used first: what the search names as a path, then the draft's own
    /// project, so Enter keeps it, then every other project. Checks the
    /// draft's own. A checkout on another machine
    /// matches by name only: a typed path names the draft's machine.
    pub(super) fn session_rows(&mut self, order: &[usize], cx: &App) -> Vec<Row> {
        let workspaces = self.workspaces.read(cx);
        let machine = self.machine().clone();
        let current = self.start().and_then(Pick::folder).map(|folder| {
            workspaces
                .find(&[folder])
                .map_or_else(|| folder.clone(), |ix| workspaces.get(ix).root())
        });
        self.checked = order
            .iter()
            .copied()
            .find(|&ix| current.as_ref() == Some(workspaces.get(ix).place()));
        // Every checkout on the draft's machine, while it takes drafts; for
        // each other project, its newest checkout on a machine that takes
        // drafts, else its newest.
        let here_takes = self.takes_drafts(&machine, cx);
        let ranks: HashMap<usize, u8> = order
            .iter()
            .map(|&ix| {
                let held = workspaces.get(ix).machine();
                let rank = if *held == machine && here_takes {
                    0
                } else if self.takes_drafts(held, cx) {
                    1
                } else {
                    2
                };
                (ix, rank)
            })
            .collect();
        let mut best: HashMap<&str, (u8, usize)> = HashMap::new();
        for &ix in order {
            let rank = ranks[&ix];
            let kept = best
                .entry(workspaces.get(ix).project_key())
                .or_insert((rank, ix));
            if rank < kept.0 {
                *kept = (rank, ix);
            }
        }
        let query = self.query.as_str();
        let listed = |ix: usize| {
            let workspace = workspaces.get(ix);
            let first = ranks[&ix];
            (first == 0 || best.get(workspace.project_key()) == Some(&(first, ix)))
                && !self.found.contains(&Row::Project(ix))
                && (contains_ignore_case(&workspace.name, query)
                    || *workspace.machine() == machine
                        && contains_ignore_case(&workspace.path, query))
        };
        let own = self.checked.filter(|&ix| listed(ix));
        self.found
            .iter()
            .cloned()
            .chain(own.map(Row::Project))
            .chain(
                order
                    .iter()
                    .copied()
                    .filter(|&ix| Some(ix) != own && listed(ix))
                    .map(Row::Project),
            )
            .collect()
    }

    /// A project's row in the window, of its checkout `ix`: its badge, name
    /// and path, then its machine's tag when that isn't the draft's, and
    /// its age, or under the mouse, Remove. One on another machine can be
    /// cloned to the draft's from its right-click menu.
    pub(super) fn line_item(&self, ix: usize, cx: &mut Context<'_, ListState<Self>>) -> ListItem {
        let hover = Self::track_hover(ix, cx);
        let workspace = self.workspaces.read(cx).get(ix);
        let held = workspace.machine().clone();
        let presence = self.presence(&held, cx);
        let takes = presence.takes_drafts();
        let root = workspace.place().clone();
        let elsewhere = held != *self.machine();
        let tag = elsewhere.then(|| self.machine_tag(&held, presence, cx));
        let trailing = self.age_or_remove(ix, &root, Size::XSmall, cx);
        // Cloned to the draft's machine from its right-click menu: says so
        // until the clone lands.
        let cloning = workspace
            .origin()
            .filter(|origin| self.clones(origin, cx))
            .map(|_| Self::cloning_tag(cx));
        let unread = self.unread_mark(workspace, &element_id(&root), cx);
        let projects = self.projects.clone();
        let clone = elsewhere
            .then(|| workspace.origin().and_then(Source::new))
            .flatten()
            .map(|source| (source, self.machines.read(cx).label(self.machine())));
        let picker = self.picker.clone();
        // In a lead's draft, or with projects checked, each row has its
        // checkbox, and one that can't join them is dimmed. Else the row is
        // checked for assistive technology and tests only; the window shows
        // the draft's own project by putting the keyboard on it.
        let landing = self.landing(cx);
        let checking = landing.is_some() || !self.checks.is_empty();
        let is_checked = match &landing {
            Some(landing) => landing.reaches(ix),
            None if checking => self.checks.contains(&ix),
            None => self.checked == Some(ix),
        };
        let toggled = if is_checked {
            Toggled::True
        } else {
            Toggled::False
        };
        // A lead's rows are all on its machine, which it may wait for.
        let pickable = landing.is_some() || (takes && (!checking || self.joins(ix, cx)));
        let badge = Badge::new(workspace.mark(), rems(LINE_TILE_REMS)).into_any_element();
        let tile = if checking {
            let view = self.picker.clone();
            h_flex()
                .gap(space::SIBLING)
                .flex_shrink_0()
                .child(
                    div()
                        .id(SharedString::from(format!("{}-check", element_id(&root))))
                        .test_support()
                        // The box checks the row; it must not also pick it.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            let _ =
                                view.update(cx, |picker, cx| picker.toggle_check(ix, window, cx));
                        })
                        .child(checkbox(toggled, Tone::Plain, cx)),
                )
                .child(badge)
                .into_any_element()
        } else {
            badge
        };
        ListItem::new(element_id(&root))
            .accessibility_label(workspace.name.clone())
            .aria_toggled(toggled)
            .disabled(!pickable)
            .on_hover(hover)
            .child(
                line(tile, workspace.name.clone(), workspace.path.clone(), cx)
                    .when(!pickable, |this| this.opacity(super::UNAVAILABLE_OPACITY))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_2()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .children(unread)
                            .children(cloning)
                            .children(tag)
                            .child(div().w(rems(AGE_REMS)).flex().justify_end().child(trailing)),
                    )
                    .held_menu(&self.menu, move |menu, _, cx| {
                        let menu = with_remove(menu, &projects, &root, cx);
                        let Some((source, here)) = clone.clone() else {
                            return menu;
                        };
                        let picker = picker.clone();
                        menu.item(
                            PopupMenuItem::new(format!("Clone to {here}"))
                                .icon(Icon::new(gpui_kit::assets::IconName::Download))
                                .on_click(move |_, window, cx| {
                                    let _ = picker.update(cx, |picker, cx| {
                                        picker.clone_repo(source.clone(), window, cx);
                                    });
                                }),
                        )
                    }),
            )
    }

    /// Another machine's tag on a row, `machine-tag-<machine>`: its icon
    /// and label, then its moon while it sleeps, or "can't reach" while
    /// rho-ui can't reach it otherwise.
    pub(super) fn machine_tag(
        &self,
        machine: &MachineId,
        presence: Presence,
        cx: &App,
    ) -> AnyElement {
        let machines = self.machines.read(cx);
        let label = machines.label(machine);
        let asleep = presence.is_asleep();
        let unreachable = !asleep && !presence.takes_drafts();
        let says = if asleep {
            format!("{label}, asleep")
        } else if unreachable {
            format!("{label} · can't reach")
        } else {
            label.to_string()
        };
        h_flex()
            .id(SharedString::from(format!("machine-tag-{machine}")))
            .test_support()
            .aria_label(SharedString::from(says))
            .flex_shrink_0()
            .gap_1()
            .child(Icon::new(machines.icon(machine)).xsmall())
            .child(label)
            .when(asleep, |tag| tag.child(machines::moon(cx.theme())))
            .when(unreachable, |tag| tag.child("· can't reach"))
            .into_any_element()
    }
}
