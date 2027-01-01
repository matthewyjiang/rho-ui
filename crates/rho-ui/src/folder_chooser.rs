//! rho-ui's own folder chooser, the same for this machine and a remote
//! one: a dialog that browses one machine's folders and tells its caller
//! the folder the user chose (`on_chosen` in [`open`]). The path bar goes back, forward
//! and up, shows the folder as clickable segments, the ones too many to
//! fit behind a "…" menu, and takes a typed path by its machine's rules
//! ([`PathStyle`]); what follows the last separator filters the folders,
//! and Tab completes it. Places lead to home, the folders the machine's
//! projects are in, and its recent projects. Folders are read with
//! [`folders::list`], one call to the machine's daemon a folder, which
//! also tells its git checkouts and their branches. Add waits for the
//! folder shown to be read; one that can't be offers Go up.
//!
//! While its machine isn't connected, the chooser says why in place
//! of its folders, with Reconnect, and adds nothing; once it connects again,
//! it reads the folder shown again, keeping what was typed and the
//! selected folder if it is still there.
//!
//! Add project… in the project picker opens it ([`open`]); what choosing a
//! folder does is the caller's.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    breadcrumb::{Breadcrumb, BreadcrumbItem},
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogTitle},
    h_flex,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
    list::{List, ListEvent, ListItem, ListState},
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    actions, div, px, rems, App, AppContext as _, ClickEvent, Context, Entity, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Pixels,
    Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window,
};

mod list;

use list::{message, Contents, FolderList, Mark};

use crate::failure;
use crate::{
    design::{self, pill, space, Pill as _},
    folders::{self, PathStyle, Subfolder},
    machines::{
        self, Connection, DaemonAction, MachineId, MachineStatus, Machines, Place, Unreached,
    },
    menus::DropdownMenu as _,
    repo,
    window_fit::Room,
    workspaces::{self, Workspaces},
};

actions!(
    folder_chooser,
    [
        /// Go into the selected folder.
        Open,
        /// Choose the selected folder, or the one shown.
        Choose,
        /// Complete the name typed in the path bar.
        Complete,
        /// Select the folder above.
        SelectPrev,
        /// Select the folder below.
        SelectNext,
        /// Go to the folder the one shown is in.
        Up,
        /// Go back to the folder shown before.
        Back,
        /// Go forward again.
        Forward
    ]
);

/// The chooser's key context.
const CONTEXT: &str = "FolderChooser";

/// The dialog's width: the mockup's 760 px at a 16 px rem, which leaves
/// room at the smallest window (720 px wide) only once clamped to it.
const WIDTH_REMS: f32 = 47.5;
/// Kit's dialog padding (`Edges::all(px(16.))` in gpui-component's
/// `dialog.rs`), a fixed size, not a rem: the places and folders band runs
/// edge to edge through it.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's dialog padding is in pixels"
)]
const DIALOG_INSET: Pixels = px(16.);
/// One row of places or folders, and a column's heading: the mockup's
/// 28 px, Kit's compact list row.
const ROW_REMS: f32 = 1.75;
/// Folder rows the list shows at most before it scrolls: 280 px, about
/// the mockup's 300 px list. The band is a whole number of rows tall, so a
/// list scrolled to either end stops on a row's edge.
const ROWS: u8 = 10;
/// Fewest folder rows, a floor for a large zoom: the smallest window
/// (720 x 480) shows 7 at a 16 px rem.
const MIN_ROWS: u8 = 3;
/// The band's padding above and below its rows (`py_1`).
const BAND_PAD_REMS: f32 = 0.5;
/// The width of the places, their padding in: the mockup's 184 px.
const PLACES_REMS: f32 = 11.5;
/// Room the folder rows keep clear of the list's scrollbar.
const GUTTER_REMS: f32 = 1.;
/// The widest and the narrowest a segment above the folder shown shows:
/// short of room, it gives way down to a few letters.
const CRUMB_REMS: (f32, f32) = (8., 2.5);
/// The widest and the narrowest the folder shown's segment shows. With the
/// others at their narrowest, the smallest window's path bar has room for
/// it at its narrowest.
const CURRENT_REMS: (f32, f32) = (12., 6.);
/// The widest the Adds line's name shows, a share of the line, and the
/// narrowest in rems.
const ADDS_NAME: (f32, f32) = (0.6, 6.);
/// The narrowest the Adds line's folder shows, in rems: enough for more
/// than its last segment.
const ADDS_PARENT_REMS: f32 = 10.;
/// The narrowest the Adds line beside the buttons, in rems: its parts at
/// theirs. With less, the buttons go under it.
const ADDS_REMS: f32 = 20.;
/// The room the path bar keeps to type in, however long the path.
const TYPING_REMS: f32 = 8.;
/// The nav buttons and their gaps before the path bar: three 2 rem
/// buttons, `space::PART` (0.25 rem) apart, then `space::SIBLING` (0.5 rem)
/// to the input.
const NAV_REMS: f32 = 7.;
/// Kit's medium input's border and padding on each side and the gap after
/// its prefix, fixed sizes: 1 + 10, 10 + 1 and 6 px (`border_1`,
/// `Size::input_px` and `gap_x` in gpui-component).
#[expect(
    clippy::disallowed_methods,
    reason = "Kit's input padding is in pixels"
)]
const INPUT_PAD: Pixels = px(28.);
/// The recent projects the places list; the rest are a search away in
/// the project window. Five is the rows a lead's draft's inline project
/// list showed before it scrolled, which this matched until that list
/// moved into the project window.
const RECENT: usize = 5;
/// Path segments the path bar shows before it leaves out the middle ones:
/// the top, then the last three. Each is a click target, so deep paths
/// keep the ones near the folder shown, and the bar keeps room to type.
const CRUMBS: usize = 4;

/// Binds the chooser's keys. Its path bar holds the keyboard, so Tab and
/// the arrows reach these through Kit's single-line input, which leaves
/// them alone. Call it after `gpui_kit::init`, whose bindings it
/// overrides.
pub(crate) fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    let mac = crate::keys::mac_keys(cx);
    // A dialog takes the Enter its field passes on, before a binding around
    // the field gets it.
    let in_field = Some("FolderChooser > Input");
    // Kit's input takes Cmd+Up to its start on macOS, single-line too; a
    // binding as deep as its own, bound after it, wins.
    let up_context = if mac { in_field } else { context };
    cx.bind_keys([
        KeyBinding::new("enter", Open, context),
        KeyBinding::new("enter", Open, in_field),
        KeyBinding::new(
            if mac { "cmd-enter" } else { "ctrl-enter" },
            Choose,
            context,
        ),
        KeyBinding::new("tab", Complete, context),
        KeyBinding::new("up", SelectPrev, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new(if mac { "cmd-up" } else { "alt-up" }, Up, up_context),
        KeyBinding::new(if mac { "cmd-[" } else { "alt-left" }, Back, context),
        KeyBinding::new(if mac { "cmd-]" } else { "alt-right" }, Forward, context),
    ]);
}

/// What the chooser's caller does with the folder the user chose, on the
/// chooser's machine. A call, not an event: with reduced motion (Windows
/// with its animation effects off), Kit drops a closed dialog's content at
/// once, the chooser with it, before an event it emitted would be handed
/// out. It runs once the dialog has closed, while the chooser is still
/// being updated, so it mustn't read the chooser.
type OnChosen = Box<dyn Fn(Place, &mut Window, &mut App)>;

/// Opens the chooser on `machine`, at `start`, else in the folder its most recently used
/// project is in, else its home folder, to hand the folder chosen to
/// `on_chosen`. `projects` are its projects' folders there, the most
/// recently used first: the places list the folders they are in and the
/// first few, and the folders they are show as added. Does nothing while
/// another dialog is open.
pub(crate) fn open(
    (machine, start): (MachineId, Option<PathBuf>),
    projects: Vec<PathBuf>,
    workspaces: &Entity<Workspaces>,
    machines: &Entity<Machines>,
    on_chosen: impl Fn(Place, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let spaces = workspaces.read(cx);
    let start = start
        .or_else(|| {
            projects
                .first()
                .and_then(|project| spaces.path_style(&machine).parent(project))
        })
        .or_else(|| spaces.home(&machine))
        .or_else(|| projects.first().cloned());
    let Some(start) = start else {
        let why = machines::unreachable_note(machines.read(cx), &machine)
            .unwrap_or_else(|| "The machine didn't report its home folder.".to_owned());
        failure::tell("Couldn't browse folders", why, window, cx);
        return;
    };
    let view = cx.new(|cx| {
        FolderChooser::new(
            Place::new(machine, start),
            projects,
            workspaces,
            machines,
            Box::new(on_chosen),
            window,
            cx,
        )
    });
    let first = std::cell::Cell::new(true);
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if first.replace(false) {
            let path = view.read(cx).path.clone();
            path.update(cx, |path, cx| path.focus(window, cx));
        }
        let view = view.clone();
        // The chooser draws its own close button, on its title's center
        // line: Kit's sits at a fixed offset from the corner.
        dialog
            .entrance(DialogEntrance::Fade)
            .w(dialog_width(window, cx))
            .close_button(false)
            .child(view)
    });
}

/// The dialog's width, as Kit's dialog lays it out: no wider than the
/// window's frame less the dialog's margin on each side.
fn dialog_width(window: &Window, cx: &App) -> Pixels {
    let frame = gpui_kit::component::window_paddings(window);
    let room = window.viewport_size().width
        - frame.left
        - frame.right
        - cx.theme().spacing_tokens().lg * 2.;
    (window.rem_size() * WIDTH_REMS).min(room.max(Pixels::ZERO))
}

/// The chooser: one machine's folders, one at a time.
pub(crate) struct FolderChooser {
    machine: MachineId,
    style: PathStyle,
    home: Option<PathBuf>,
    places: Places,
    workspaces: Entity<Workspaces>,
    machines: Entity<Machines>,
    /// The folders shown before the one shown, and after it, once back.
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// The path bar: what is typed after the folder shown.
    path: Entity<InputState>,
    list: Entity<ListState<FolderList>>,
    /// The read of the folder shown; dropped with the next.
    reading: Task<()>,
    /// What the caller does with the folder chosen.
    on_chosen: OnChosen,
    _subscriptions: [Subscription; 4],
}

/// The places beside the folders.
struct Places {
    /// The folders the machine's projects are in, by their most recent
    /// project, home left out, as it has a place of its own.
    parents: Vec<PathBuf>,
    /// The most recently used projects.
    recent: Vec<PathBuf>,
}

impl Places {
    fn new(projects: &[PathBuf], home: Option<&Path>, style: PathStyle) -> Self {
        let mut parents: Vec<PathBuf> = Vec::new();
        for parent in projects.iter().filter_map(|project| style.parent(project)) {
            if Some(parent.as_path()) != home && !parents.contains(&parent) {
                parents.push(parent);
            }
        }
        Self {
            parents,
            recent: projects.iter().take(RECENT).cloned().collect(),
        }
    }
}

impl FolderChooser {
    fn new(
        start: Place,
        projects: Vec<PathBuf>,
        workspaces: &Entity<Workspaces>,
        machines: &Entity<Machines>,
        on_chosen: OnChosen,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let machine = start.machine;
        let style = workspaces.read(cx).path_style(&machine);
        let home = workspaces.read(cx).home(&machine);
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("Filter or type a path"));
        let places = Places::new(&projects, home.as_deref(), style);
        let delegate = FolderList::new(cx.weak_entity(), style, home.clone(), start.path, projects);
        let list = cx.new(|cx| ListState::new(delegate, window, cx));
        let list_focus = list.read(cx).focus_handle(cx);
        let subscriptions = [
            cx.subscribe_in(&path, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.typed(window, cx);
                }
            }),
            cx.subscribe_in(&list, window, |this, _, event: &ListEvent, window, cx| {
                if let ListEvent::Confirm(_) = event {
                    this.open_selected(window, cx);
                }
            }),
            // The keyboard stays in the path bar, which a click in the list
            // would take it from. Focus events need an active window, which
            // headless UI tests lack.
            cx.on_focus(&list_focus, window, |this, window, cx| {
                this.path.update(cx, |path, cx| path.focus(window, cx));
            }),
            // The title's dot follows the machine's connection; a drop
            // shows why in place of the folders, and a reconnect reads the
            // folder shown again.
            cx.observe_in(machines, window, |this, _, window, cx| {
                let away = this.away_note(cx).is_some();
                let contents = this.list.read(cx).delegate().contents();
                if away != matches!(contents, Contents::Away { .. }) {
                    let keep = match contents {
                        Contents::Away { keep } | Contents::Reading { keep } => keep.clone(),
                        Contents::Listed(_) | Contents::Unread { .. } => this.selected(cx),
                    };
                    this.read(keep, window, cx);
                }
                cx.notify();
            }),
        ];
        let mut chooser = Self {
            machine,
            style,
            home,
            places,
            workspaces: workspaces.clone(),
            machines: machines.clone(),
            back: Vec::new(),
            forward: Vec::new(),
            path,
            list,
            reading: Task::ready(()),
            on_chosen,
            _subscriptions: subscriptions,
        };
        chooser.read(None, window, cx);
        chooser
    }

    fn folder<'a>(&self, cx: &'a App) -> &'a Path {
        self.list.read(cx).delegate().folder()
    }

    /// Goes to `folder`, from which Back returns, with `filter` typed.
    fn visit(
        &mut self,
        folder: PathBuf,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let from = self.folder(cx).to_path_buf();
        if folder != from {
            self.back.push(from);
            self.forward.clear();
        }
        self.show(folder, filter, window, cx);
    }

    /// Shows `folder` with `filter` typed after it, and reads it.
    fn show(
        &mut self,
        folder: PathBuf,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // Setting the text doesn't report a change, so this isn't typed.
        self.path
            .update(cx, |path, cx| path.set_value(filter.to_owned(), window, cx));
        self.list
            .update(cx, |list, _| list.delegate_mut().set_folder(folder, filter));
        // The keyboard stays in the path bar, wherever the click was that
        // came here.
        self.path.update(cx, |path, cx| path.focus(window, cx));
        self.read(None, window, cx);
    }

    /// Why the chooser can't read its machine now: until its daemon is
    /// connected, as every machine's folders, this one's too, are read
    /// through its daemon.
    fn away_note(&self, cx: &App) -> Option<String> {
        machines::unreachable_note(self.machines.read(cx), &self.machine)
    }

    /// Reads the folder shown, in place of any read under way, then selects
    /// its subfolder `keep` if it is still there. A machine that isn't
    /// connected is read once it is ([`Contents::Away`]).
    fn read(&mut self, keep: Option<PathBuf>, window: &mut Window, cx: &mut Context<'_, Self>) {
        let folder = self.folder(cx).to_path_buf();
        let away = self.away_note(cx).is_some();
        self.list.update(cx, |list, cx| {
            list.delegate_mut().set_contents(if away {
                Contents::Away { keep: keep.clone() }
            } else {
                Contents::Reading { keep: keep.clone() }
            });
            list.set_selected_index(None, window, cx);
            cx.notify();
        });
        if away {
            self.reading = Task::ready(());
            return;
        }
        let host = self.workspaces.read(cx).host(&self.machine);
        let label = self.machines.read(cx).label(&self.machine);
        let name = self.list.read(cx).delegate().name(&folder);
        let (style, executor) = (self.style, cx.background_executor().clone());
        let list = self.list.downgrade();
        self.reading = cx.spawn_in(window, async move |_, cx| {
            let listing = folders::list(host, folder, style, executor).await;
            let _ = list.update_in(cx, |list, window, cx| {
                let delegate = list.delegate_mut();
                delegate.set_contents(match listing {
                    Ok(Ok(listing)) => Contents::Listed(listing),
                    Ok(Err(why)) => Contents::Unread {
                        title: format!("Can't read {name}").into(),
                        why: sentence(&why.to_string()).into(),
                    },
                    Err(why) => Contents::Unread {
                        title: format!("Can't read {label}'s folders").into(),
                        why: sentence(&why.to_string()).into(),
                    },
                });
                let selected = keep
                    .and_then(|keep| delegate.row_of(&keep))
                    .or_else(|| delegate.first_match());
                list.set_selected_index(selected, window, cx);
                if selected.is_some() {
                    list.scroll_to_selected_item(window, cx);
                } else {
                    // A new folder's list starts at its top.
                    list.scroll_to_item(IndexPath::default(), ScrollStrategy::Top, window, cx);
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    /// Takes what the path bar holds: folders typed before its last
    /// separator are gone to, and the rest filters the folders.
    fn typed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let text = self.path.read(cx).value().to_string();
        let to = self.style.split_typed(&text).and_then(|(head, tail)| {
            let folder = self
                .style
                .resolve(self.folder(cx), self.home.as_deref(), head)?;
            Some((folder, tail.to_owned()))
        });
        if let Some((folder, tail)) = to {
            self.visit(folder, &tail, window, cx);
            return;
        }
        self.filter(text, window, cx);
    }

    fn filter(&mut self, filter: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.list.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            delegate.set_filter(filter);
            let first = delegate.first_match();
            list.set_selected_index(first, window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
        });
    }

    /// The selected folder's path.
    fn selected(&self, cx: &App) -> Option<PathBuf> {
        let list = self.list.read(cx);
        list.delegate().path_at(list.selected_index()?.row)
    }

    /// What Add adds: the selected folder, else the one shown, once it is
    /// read: not while it is read, nor if it couldn't be or its machine
    /// isn't connected.
    fn target(&self, cx: &App) -> Option<PathBuf> {
        self.selected(cx).or_else(|| {
            let delegate = self.list.read(cx).delegate();
            matches!(delegate.contents(), Contents::Listed(_))
                .then(|| delegate.folder().to_path_buf())
        })
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(folder) = self.selected(cx) {
            self.visit(folder, "", window, cx);
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(folder) = self.target(cx) {
            window.close_dialog(cx);
            (self.on_chosen)(Place::new(self.machine.clone(), folder), window, cx);
        }
    }

    /// Completes the name typed: goes into the one folder it matches, or
    /// types on to what all its matches start with. With nothing to
    /// complete, Tab moves the focus on, as elsewhere.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let delegate = self.list.read(cx).delegate();
        let matches: Vec<&Subfolder> = delegate.matches().collect();
        match matches.as_slice() {
            [] => cx.propagate(),
            [only] => {
                let folder = self.style.join(delegate.folder(), &only.name);
                self.visit(folder, "", window, cx);
            }
            several => {
                let names: Vec<String> = several
                    .iter()
                    .map(|subfolder| subfolder.name.to_string_lossy().into_owned())
                    .collect();
                let common = common_prefix(&names);
                if common.chars().count() > delegate.filter().chars().count() {
                    self.path
                        .update(cx, |path, cx| path.set_value(common.clone(), window, cx));
                    self.filter(common, window, cx);
                } else {
                    cx.propagate();
                }
            }
        }
    }

    /// Moves the selection `step` folders, round the ends.
    fn step(&mut self, step: isize, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.list.update(cx, |list, cx| {
            let count = list.delegate().folder_rows();
            if count == 0 {
                return;
            }
            let row = match list.selected_index() {
                Some(at) => at
                    .row
                    .cast_signed()
                    .saturating_add(step)
                    .rem_euclid(count.cast_signed()),
                None if step < 0 => count.cast_signed() - 1,
                None => 0,
            };
            list.set_selected_index(Some(IndexPath::new(row.cast_unsigned())), window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
        });
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(parent) = self.style.parent(self.folder(cx)) {
            self.visit(parent, "", window, cx);
        }
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(folder) = self.back.pop() {
            self.forward.push(self.folder(cx).to_path_buf());
            self.show(folder, "", window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(folder) = self.forward.pop() {
            self.back.push(self.folder(cx).to_path_buf());
            self.show(folder, "", window, cx);
        }
    }

    /// A folder's path as the chooser shows it: home as `~`.
    fn shown(&self, path: &Path) -> String {
        workspaces::tilde(path, self.home.as_deref())
    }

    /// The title row, as tall as its close button so the two share a
    /// center line: "Add a project on", then the machine's tag.
    fn render_title(&self, cx: &App) -> impl IntoElement {
        let machines = self.machines.read(cx);
        let color = Connection::of(machines.status(&self.machine)).color(cx);
        h_flex()
            .h(rems(1.5))
            .gap(space::SIBLING)
            .child(DialogTitle::new().child("Add a project on"))
            .child(
                // The machine's icon, its dot saying how its connection is
                // doing, beside its label.
                Tag::secondary()
                    .pill(cx.theme())
                    .min_w_0()
                    .child(machines.icon(&self.machine).with_status(pill::ICON, color))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(machines.label(&self.machine)),
                    ),
            )
            .child(div().flex_1())
            .child(
                Button::new("folder-close")
                    .ghost()
                    .with_size(design::TOOL)
                    .icon(IconName::Close)
                    .accessibility_label("Close")
                    .tooltip("Close")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    }

    /// The path bar's segments for `folder`, then a separator, so what is
    /// typed takes the next segment's place. The top of the path is an
    /// icon, and the segments that don't fit between it and the last few
    /// are behind "…", a menu.
    fn render_crumbs(&self, folder: &Path, cx: &mut Context<'_, Self>) -> gpui_kit::Div {
        let mut crumbs = self.style.crumbs(folder, self.home.as_deref());
        let view = cx.weak_entity();
        let go = move |path: PathBuf| {
            let view = view.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| this.visit(path.clone(), "", window, cx));
            }
        };
        let crumb = |(name, path): (String, PathBuf)| {
            let (widest, narrowest) = CRUMB_REMS;
            fitted(
                BreadcrumbItem::new(name.clone()).max_w(rems(widest)),
                &name,
                narrowest,
            )
            .on_click(go(path))
        };
        let muted = cx.theme().muted_foreground;
        // As Kit's Breadcrumb draws between its items, left to right, as
        // the app lays out.
        let separator = || {
            Icon::new(IconName::ChevronRight)
                .text_color(muted)
                .xsmall()
                .flex_shrink_0()
        };
        // A press here that no segment takes would focus the input's frame,
        // not its text, so typing would go nowhere.
        let mut prefix = h_flex()
            .gap(space::PART)
            .min_w_0()
            .overflow_hidden()
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| {
                window.prevent_default();
            });
        // The top: an icon for a root ("/", "C:\"), home as its "~".
        let rooted = crumbs.first().is_some_and(|(name, _)| name != "~");
        if rooted {
            let (name, path) = crumbs.remove(0);
            prefix = prefix.child(
                Button::new("folder-crumb-root")
                    .ghost()
                    .xsmall()
                    .icon(Lucide::HardDrive)
                    .accessibility_label(name.clone())
                    .tooltip(name)
                    .on_click(go(path)),
            );
            if !crumbs.is_empty() {
                prefix = prefix.child(separator());
            }
        }
        let current = crumbs.pop();
        let mut items: Vec<BreadcrumbItem> = Vec::new();
        if crumbs.len() + usize::from(rooted) > CRUMBS {
            let tail = crumbs.split_off(crumbs.len() - (CRUMBS - 2));
            let mut hidden = std::mem::take(&mut crumbs);
            if !rooted {
                let first = hidden.remove(0);
                // Kit's Breadcrumb colors its last item as the current one.
                prefix = prefix
                    .child(Breadcrumb::new().child(crumb(first).text_color(muted)))
                    .child(separator());
            }
            let go = go.clone();
            prefix = prefix
                .child(
                    Button::new("folder-crumbs-hidden")
                        .ghost()
                        .with_size(crate::design::INLINE)
                        .label("…")
                        .accessibility_label("Folders above")
                        .tooltip("Folders above")
                        .dropdown_menu(move |menu, _, _| {
                            hidden.iter().fold(menu, |menu, (name, path)| {
                                menu.item(
                                    PopupMenuItem::new(name.clone()).on_click(go(path.clone())),
                                )
                            })
                        }),
                )
                .child(separator());
            items.extend(tail.into_iter().map(crumb));
        } else {
            items.extend(crumbs.into_iter().map(crumb));
        }
        items.extend(current.map(|(name, _)| {
            let (widest, narrowest) = CURRENT_REMS;
            fitted(
                BreadcrumbItem::new(name.clone()).max_w(rems(widest)),
                &name,
                narrowest,
            )
        }));
        if !items.is_empty() {
            // Kit's Breadcrumb ids its items by index: an id of their own
            // keeps these apart from the top's, or the first takes no
            // click.
            prefix = prefix.child(
                h_flex()
                    .id("folder-crumbs")
                    .test_support()
                    .min_w_0()
                    .child(Breadcrumb::new().children(items).min_w_0()),
            );
        }
        prefix.child(separator())
    }

    /// The nav buttons, then the path bar: the folder shown as segments,
    /// and what is typed after them.
    fn render_path_bar(&self, window: &Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let folder = self.folder(cx).to_path_buf();
        let prefix = self.render_crumbs(&folder, cx);
        // The path takes what the input leaves after the room to type.
        let input =
            dialog_width(window, cx) - DIALOG_INSET * 2. - INPUT_PAD - window.rem_size() * NAV_REMS;
        let room = (input - window.rem_size() * TYPING_REMS).max(Pixels::ZERO);
        let nav = |id: &'static str,
                   icon: IconName,
                   label: &'static str,
                   action: &dyn gpui_kit::Action,
                   enabled: bool| {
            Button::new(id)
                .ghost()
                .icon(icon)
                .accessibility_label(label)
                .tooltip_with_action(label, action, Some(CONTEXT))
                .disabled(!enabled)
        };
        h_flex()
            .gap(space::SIBLING)
            .child(
                h_flex()
                    .gap(space::PART)
                    .child(
                        nav(
                            "folder-back",
                            IconName::ArrowLeft,
                            "Back",
                            &Back,
                            !self.back.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
                    )
                    .child(
                        nav(
                            "folder-forward",
                            IconName::ArrowRight,
                            "Forward",
                            &Forward,
                            !self.forward.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.go_forward(window, cx))),
                    )
                    .child(
                        nav(
                            "folder-up",
                            IconName::ArrowUp,
                            "Up",
                            &Up,
                            self.style.parent(&folder).is_some(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.up(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("folder-path")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Input::new(&self.path)
                            .prefix(prefix.max_w(room))
                            .cleanable(false),
                    ),
            )
    }

    /// The places column: home, the folders the machine's projects are
    /// in, and its recent projects, each by name, its path in a tooltip.
    /// The folder shown is marked as where the chooser is, apart from the
    /// list's selection.
    fn render_places(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let folder = self.folder(cx).to_path_buf();
        let place =
            |id: String, icon: Icon, label: String, path: &Path, cx: &mut Context<'_, Self>| {
                let to = path.to_path_buf();
                let here = folder == path;
                let theme = cx.theme();
                let whole = SharedString::from(self.shown(path));
                row_item(SharedString::from(id.clone()), cx)
                    .when(here, |item| item.bg(theme.secondary_active))
                    // Read out with its path, which tells two of a name
                    // apart as the tooltip does.
                    .accessibility_label(if *label == *whole {
                        whole.clone()
                    } else {
                        format!("{label}, {whole}").into()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.visit(to.clone(), "", window, cx);
                    }))
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("{id}:label")))
                            .gap(space::SIBLING)
                            .min_w_0()
                            .tooltip(move |window, cx| {
                                Tooltip::new(whole.clone()).build(window, cx)
                            })
                            .child(icon.small().flex_shrink_0().text_color(if here {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            }))
                            .child(div().flex_1().min_w_0().truncate().child(label)),
                    )
            };
        let mut column = v_flex().child(heading("Places", cx));
        if let Some(home) = self.home.clone() {
            column = column.child(place(
                format!("folder-place:{}", home.display()),
                Icon::new(Lucide::House),
                "Home".to_owned(),
                &home,
                cx,
            ));
        }
        for parent in self.places.parents.clone() {
            column = column.child(place(
                format!("folder-place:{}", parent.display()),
                Icon::new(IconName::Folder),
                repo::folder_name(&parent),
                &parent,
                cx,
            ));
        }
        if !self.places.recent.is_empty() {
            column = column.child(heading("Recent projects", cx).mt_2());
        }
        for project in self.places.recent.clone() {
            column = column.child(place(
                format!("folder-recent:{}", project.display()),
                Icon::new(IconName::Folder),
                repo::folder_name(&project),
                &project,
                cx,
            ));
        }
        div()
            .id("folder-places")
            .w(rems(PLACES_REMS))
            .flex_shrink_0()
            .h_full()
            .pl(DIALOG_INSET)
            .pr_2()
            .py_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(column)
            .overflow_y_scrollbar()
    }

    /// The folder column's heading: how many folders the one shown holds
    /// and how many match, and the keys that act on them.
    fn render_folders_heading(&self, window: &Window, cx: &App) -> impl IntoElement {
        let delegate = self.list.read(cx).delegate();
        let count = delegate.count();
        let on_phone = Room::of(window) == Room::Page
            && (crate::keys::by_touch(cx)
                || dialog_width(window, cx) < window.rem_size() * (PLACES_REMS + ADDS_REMS));
        let hint = |action: &dyn gpui_kit::Action, what: &'static str| {
            h_flex()
                .gap_1()
                .children(Kbd::binding_for_action(action, Some(CONTEXT), window))
                .child(what)
        };
        // Hidden folders show once a "." is typed, which the count says.
        let count = div()
            .id("folder-count")
            .test_support()
            .min_w_0()
            .truncate()
            .child(count.unwrap_or_default())
            .when(delegate.hides_folders(), |count| {
                count.tooltip(|window, cx| Tooltip::new("Type . to show them").build(window, cx))
            });
        heading(count, cx)
            .mr(rems(GUTTER_REMS))
            .gap(space::SIBLING)
            .justify_between()
            // A phone has no keys to press, nor the room.
            .children((delegate.folder_rows() > 0 && !on_phone).then(|| {
                h_flex()
                    .id("folder-keys")
                    .test_support()
                    .flex_shrink_0()
                    .gap_3()
                    .child(hint(&Open, "Open"))
                    .child(hint(&Complete, "Complete"))
            }))
    }

    /// What Add would add, its name first, then the folder it is in, which
    /// gives way first; or why there is nothing to add.
    fn render_adds(&self, target: Option<&Path>, cx: &App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let shown = h_flex()
            .id("folder-adds")
            .test_support()
            .aria_label(SharedString::from(
                target.map_or_else(String::new, |path| path.display().to_string()),
            ))
            .flex_grow(1.)
            .flex_basis(rems(ADDS_REMS))
            .min_w_0()
            .gap(space::PART)
            .text_sm()
            .whitespace_nowrap();
        let Some(path) = target else {
            let reading = matches!(
                self.list.read(cx).delegate().contents(),
                Contents::Reading { .. }
            );
            return shown.text_color(muted).child(if reading {
                "Reading…"
            } else {
                "Nothing to add"
            });
        };
        let name = self.list.read(cx).delegate().name(path);
        let parent = self.style.parent(path).map(|parent| self.shown(&parent));
        // Short of room, the name and its folder both give way, each down
        // to a floor, and "in" between them stays.
        let (widest, narrowest) = ADDS_NAME;
        shown
            .child(div().flex_shrink_0().text_color(muted).child("Adds"))
            .child(
                fitted(div().max_w(gpui_kit::relative(widest)), &name, narrowest)
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .when_some(parent, |line, parent| {
                line.child(div().flex_shrink_0().text_color(muted).child("in"))
                    .child(
                        fitted(div().text_color(muted), &parent, ADDS_PARENT_REMS)
                            .text_ellipsis_start()
                            .child(parent),
                    )
            })
    }

    fn render_footer(&self, window: &Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let target = self.target(cx);
        let theme = cx.theme();
        let on_primary = theme.primary_foreground;
        h_flex()
            .flex_wrap()
            .justify_end()
            .gap_3()
            .child(self.render_adds(target.as_deref(), cx))
            .child(
                DialogFooter::new()
                    .flex_shrink_0()
                    .child(
                        Button::new("folder-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("folder-add")
                            .primary()
                            .label("Add")
                            .disabled(target.is_none())
                            .children(Kbd::binding_for_action(&Choose, Some(CONTEXT), window).map(
                                |kbd| {
                                    kbd.bg(on_primary.opacity(0.08))
                                        .text_color(on_primary.opacity(0.65))
                                },
                            ))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.choose(window, cx);
                            })),
                    ),
            )
    }

    /// Why the machine can't be read, in place of its folders, with what
    /// would connect it.
    fn render_away(&self, cx: &App) -> impl IntoElement {
        let why = self.away_note(cx).unwrap_or_default();
        let status = self.machines.read(cx).status(&self.machine);
        let connecting = matches!(status, None | Some(MachineStatus::Connecting));
        let (verb, icon) = self.machines.read(cx).connect_label(&self.machine);
        let entity = self.machines.clone();
        let action = DaemonAction::Connect(self.machine.clone());
        let label = self.machines.read(cx).label(&self.machine);
        // The note leads with what its title says; a failure's detail
        // doesn't.
        let (title, detail) = match self.machines.read(cx).unreached(&self.machine, cx) {
            Some(Unreached { title, why }) => (title, Some(sentence(&why))),
            None if connecting => (why, None),
            None => (format!("Can't connect to {label}"), Some(why)),
        };
        let spoken = detail
            .as_ref()
            .map_or_else(|| title.clone(), |detail| format!("{title}: {detail}"));
        message(
            if connecting {
                Mark::Busy
            } else {
                Mark::Error(Lucide::Unplug)
            },
            title,
            detail.map(IntoElement::into_any_element),
            (!connecting).then(|| {
                Button::new("folder-retry")
                    .outline()
                    .with_size(design::TOOL)
                    .icon(icon)
                    .label(verb)
                    .on_click(move |_, _, cx| machines::ask(&entity, action.clone(), cx))
                    .into_any_element()
            }),
            cx,
        )
        .id("folder-away")
        .test_support()
        .aria_label(SharedString::from(spoken))
    }
}

impl Render for FolderChooser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        // A whole number of rows, as many as fit in half the window.
        let rem = window.rem_size();
        // Its height holds its two hairlines too.
        #[expect(
            clippy::disallowed_methods,
            reason = "the band's two hairlines are a pixel each"
        )]
        let band = |rows: u8| rem * (ROW_REMS * (f32::from(rows) + 1.) + BAND_PAD_REMS) + px(2.);
        let half = window.viewport_size().height * 0.5;
        let band = band(
            (MIN_ROWS..=ROWS)
                .rev()
                .find(|&rows| band(rows) <= half)
                .unwrap_or(MIN_ROWS),
        );
        // No thumb over a message, from a list scrolled before.
        let listed = matches!(
            self.list.read(cx).delegate().contents(),
            Contents::Listed(_)
        );
        let folders = List::new(&self.list)
            .pr(rems(GUTTER_REMS))
            .scrollbar_visible(listed);
        v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Open, window, cx| {
                if this.path.focus_handle(cx).is_focused(window) {
                    this.open_selected(window, cx);
                } else {
                    // A button with the keyboard takes its own Enter.
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Choose, window, cx| this.choose(window, cx)))
            .on_action(cx.listener(|this, _: &Complete, window, cx| this.complete(window, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.up(window, cx)))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.go_back(window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.go_forward(window, cx)))
            .gap_3()
            .child(self.render_title(cx))
            .child(self.render_path_bar(window, cx))
            .child(
                // The band runs edge to edge, through the dialog's padding,
                // and owns the hairlines that bound it.
                h_flex()
                    .h(band)
                    .mx(-DIALOG_INSET)
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_places(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl_2()
                            .py_1()
                            .child(self.render_folders_heading(window, cx))
                            .child(div().flex_1().min_h_0().child(folders)),
                    ),
            )
            .child(self.render_footer(window, cx))
    }
}

/// `item`, showing `text`, truncated to fit down to `narrowest` rems;
/// text too short to need truncating keeps its width, as a floor wider
/// than it would pad it.
fn fitted<E: gpui_kit::Styled>(item: E, text: &str, narrowest: f32) -> E {
    // About two letters a rem, in 14 px text.
    let letters = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
    let item = item.truncate();
    if f32::from(letters) <= narrowest * 2. {
        item.flex_shrink_0()
    } else {
        item.min_w(rems(narrowest))
    }
}

/// A heading in the places or folders column, a row tall.
fn heading(text: impl IntoElement, cx: &App) -> gpui_kit::Div {
    h_flex()
        .h(rems(ROW_REMS))
        .flex_shrink_0()
        .px_2()
        .gap_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// A row of places or folders: Kit's list item, a row tall, rounded, and
/// bordered so the selected row's outline shifts nothing.
fn row_item(id: impl Into<gpui_kit::ElementId>, cx: &App) -> ListItem {
    ListItem::new(id)
        .h(rems(ROW_REMS))
        .py_0()
        .px_2()
        .text_sm()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(gpui_kit::transparent_black())
}

/// What all of `names` start with, ignoring case, cased as the first.
fn common_prefix(names: &[String]) -> String {
    let Some((first, rest)) = names.split_first() else {
        return String::new();
    };
    // A byte offset in `first`, after the last character all share: two
    // names' characters can differ in width where they match in case.
    let mut end = first.len();
    for name in rest {
        let mut name = name.chars();
        let same = first
            .char_indices()
            .find(|&(_, a)| {
                name.next()
                    .is_none_or(|b| !a.to_lowercase().eq(b.to_lowercase()))
            })
            .map_or(first.len(), |(at, _)| at);
        end = end.min(same);
    }
    first[..end].to_owned()
}

/// `text` as a sentence: its first letter upper case, as an OS error
/// isn't.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tab types on to what every match starts with, ignoring case, in the
    /// first match's casing, and stops at a name that ends sooner.
    #[test]
    fn completion_types_the_prefix_every_match_shares() {
        let names = |list: &[&str]| -> Vec<String> { list.iter().map(|&n| n.to_owned()).collect() };
        assert_eq!(
            common_prefix(&names(&["Projects", "proj-old", "PROJx"])),
            "Proj"
        );
        assert_eq!(common_prefix(&names(&["rust-viz", "rust"])), "rust");
        assert_eq!(common_prefix(&names(&["a", "b"])), "");
        assert_eq!(common_prefix(&names(&["éa", "Éb"])), "é");
        // Characters that match in case but not in width.
        assert_eq!(common_prefix(&names(&["ẞx", "ß"])), "ẞ");
        assert_eq!(common_prefix(&names(&["\u{212A}x", "k"])), "\u{212A}");
    }
}
