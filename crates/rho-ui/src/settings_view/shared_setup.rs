//! Settings → General → Experimental → Sync settings: its entry on that page, and the
//! page behind "Set up…", which compares the machines' settings and asks
//! which value each difference gets. Comparing only reads: what was picked
//! here is gone when the page closes, and nothing changes anywhere until
//! the person confirms. [`crate::shared_setup`] holds what the machines say
//! and runs what is confirmed.

use std::collections::BTreeMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::{Dialog, DialogEntrance, DialogFooter},
    group_box::GroupBoxVariant,
    h_flex,
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    setting::{SettingField, SettingItem, SettingPage},
    switch::Switch,
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Icon, Side, Sizable as _, Size,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Axis, Context, Div, Entity, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription, WeakEntity, Window,
};
use rho_ui_core::shared_setup::{
    Answer, Comparison, Difference, Later, LaterChanges, Machine, MachineChanges, Obstacle,
    Overview, Reach, Syncing, Trouble,
};

mod none_answers;

use none_answers::NoneAnswers;

use super::{experimental, narrow::Front, SettingsView, Tab, CLOSE_ROOM_REMS, CONTROL_REMS};
use crate::{
    confirm::{open_dialog, opened_on, Confirmation, Extras, Stakes},
    design::{space, ROW_LINE},
    experimental::SYNC_SETTINGS,
    machines::{Connection, KnownDaemons, MachineId, MachineStatus, Machines, Presence},
    menus::DropdownMenu as _,
    rho_settings::RhoSettings,
    session_settings::BYPASS_ALLOWS,
    settings::update,
    shared_setup::{Late, Leftover, RestoreQuestion, Run, SharedSetup},
    updates::UpdateRho,
    window_fit,
    words::{counted, listed},
};

/// How much of the window's height the list of changes takes before it
/// scrolls, as a list of losses does.
const CHANGES_SHARE: f32 = 0.4;
/// The dialog's width: room for a setting's name and both its values on a
/// line.
const CONFIRM_WIDTH_REMS: f32 = 28.;

/// The room a machine's name and what is said of it take before what updates
/// its Rho goes below them: "Rho update required" on one line.
const NAME_REMS: f32 = 10.;

/// Which value each difference gets, as the person picks them.
struct Compare {
    /// The machines the person ticked or unticked; the others are ticked as
    /// [`Compare::is_ticked`] says.
    picked: BTreeMap<MachineId, bool>,
    comparison: Comparison,
    matching_open: bool,
}

pub(super) struct SharedSetupFields {
    setup: Entity<SharedSetup>,
    /// While the comparison's page is open.
    compare: Option<Compare>,
    _subscription: Subscription,
}

impl SharedSetupFields {
    pub(super) fn new(
        machines: &Entity<Machines>,
        rho_settings: &Entity<RhoSettings>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let setup = SharedSetup::shared(machines, rho_settings, cx);
        setup.update(cx, SharedSetup::refresh);
        let subscription = cx.observe(&setup, |this, _, cx| {
            this.compare_again(cx);
            cx.notify();
        });
        Self {
            setup,
            compare: None,
            _subscription: subscription,
        }
    }
}

/// Where a row's control goes: under its text where they don't fit side by
/// side.
fn axis(front: Front) -> Axis {
    match front {
        Front::Page => Axis::Vertical,
        Front::Both | Front::List => Axis::Horizontal,
    }
}

/// Whether `machine` can be compared and start to sync.
fn is_ready(reach: &Reach) -> bool {
    matches!(reach, Reach::Read(reading) if reading.trouble().is_none())
}

/// What the list says of a machine, beside its name: `away` for one that
/// isn't connected.
pub(super) fn note(
    overview: &Overview,
    machine: &Machine,
    away: &'static str,
) -> Option<SharedString> {
    let trouble = match &machine.reach {
        Reach::Loading => return Some("Reading…".into()),
        Reach::Asleep(_) => return Some(away.into()),
        Reach::NeedsUpdate => return Some("Rho update required".into()),
        Reach::Unreadable(why) => return Some(why.into()),
        Reach::Read(reading) => reading.trouble(),
    };
    match trouble {
        Some(Trouble::Saving) => Some("Reading…".into()),
        Some(Trouble::Unreadable(why)) => Some(why.into()),
        Some(Trouble::UpdateRequired) => Some("Rho UI update required".into()),
        None => overview.obstacle(&machine.id).map(|obstacle| {
            let note = match obstacle {
                Obstacle::Restricted => "Restricted link",
                Obstacle::NotLinked => "Not linked",
            };
            note.into()
        }),
    }
}

/// Why `machine` isn't connected, in a word or two, as the Machines page has
/// the rest.
pub(super) fn away(machines: &Machines, machine: &MachineId, cx: &App) -> &'static str {
    if machines.status(machine) == Some(&MachineStatus::NewerDaemon) {
        return "Rho UI update required";
    }
    match machines.presence(machine, KnownDaemons::of(machine, cx).as_ref()) {
        Presence::Asleep(_) => "Asleep",
        Presence::Down(Connection::Stopped) => "Stopped",
        Presence::NoRho => "Rho isn't running",
        Presence::Online | Presence::UnreachableSince(_) | Presence::Down(_) => "Unreachable",
    }
}

/// The names of the machines of `overview` that are connected but unread, and
/// `among` those asked about.
fn names_unread(
    setup: &SharedSetup,
    overview: &Overview,
    among: impl Fn(&MachineId) -> bool,
) -> Vec<SharedString> {
    let machines = overview.machines().iter();
    machines
        .filter(|machine| setup.is_unread(&machine.id) && among(&machine.id))
        .map(|machine| SharedString::from(&machine.name))
        .collect()
}

/// Whether `machine` syncs already, so its tick stays.
fn syncs(overview: &Overview, machine: &MachineId) -> bool {
    overview
        .syncing()
        .iter()
        .any(|syncing| syncing.machine.as_ref() == Some(machine))
}

impl Compare {
    /// Whether `machine` is ticked: one that syncs is, one that can't be
    /// compared isn't, and before any syncs every other one is that can pass
    /// changes on, unless the person chose.
    fn is_ticked(&self, overview: &Overview, machine: &MachineId) -> bool {
        let ready = overview
            .machines()
            .iter()
            .any(|listed| listed.id == *machine && is_ready(&listed.reach));
        if !ready {
            return false;
        }
        if syncs(overview, machine) {
            return true;
        }
        self.picked.get(machine).copied().unwrap_or_else(|| {
            overview.syncing().is_empty() && overview.obstacle(machine).is_none()
        })
    }

    /// Compares the ticked machines of `overview`, keeping the answers that
    /// still read as they did.
    fn again(&mut self, overview: &Overview) {
        let ticked = overview.only(|machine| self.is_ticked(overview, &machine.id));
        let mut comparison = Comparison::new(&ticked);
        comparison.keep_answers(&self.comparison);
        self.comparison = comparison;
    }
}

impl SettingsView {
    pub(super) fn comparison(&self, front: Front, cx: &Context<'_, Self>) -> Option<SettingPage> {
        self.shared_setup
            .compare
            .as_ref()
            .map(|compare| self.compare_page(compare, front, cx))
    }

    pub(super) fn open_sync_settings(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.start_on(Tab::General, cx);
        self.panel.update(cx, |state, cx| {
            state.set_query("", window, cx);
            state.reveal_item("sync-entry", cx);
        });
    }

    pub(super) fn is_comparing(&self) -> bool {
        self.shared_setup.compare.is_some()
    }

    fn overview(&self, cx: &App) -> Overview {
        self.shared_setup.setup.read(cx).overview(cx)
    }

    fn compare_again(&mut self, cx: &mut Context<'_, Self>) {
        let overview = self.overview(cx);
        if let Some(compare) = &mut self.shared_setup.compare {
            compare.again(&overview);
        }
    }

    fn open_compare(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // A search that found the entry may not find the comparison.
        self.panel
            .update(cx, |panel, cx| panel.set_query("", window, cx));
        self.shared_setup.compare = Some(Compare {
            picked: BTreeMap::new(),
            comparison: Comparison::default(),
            matching_open: false,
        });
        self.compare_again(cx);
        self.focus_no_field(window, cx);
        cx.notify();
    }

    /// Drops the comparison once another page is picked.
    pub(super) fn leave_compare(&mut self, cx: &App) {
        if self.panel.read(cx).selected_index().page_ix != Tab::General.index() {
            self.shared_setup.compare = None;
        }
    }

    /// Leaves the comparison, with nothing changed.
    pub(super) fn close_compare(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.shared_setup.compare = None;
        self.focus_no_field(window, cx);
        cx.notify();
    }

    /// Ticks `machine`, or unticks it.
    fn toggle_compared(&mut self, machine: MachineId, cx: &mut Context<'_, Self>) {
        let overview = self.overview(cx);
        if let Some(compare) = &mut self.shared_setup.compare {
            let ticked = compare.is_ticked(&overview, &machine);
            compare.picked.insert(machine, !ticked);
        }
        self.compare_again(cx);
        cx.notify();
    }

    fn answer(&mut self, difference: &Difference, answer: Answer, cx: &mut Context<'_, Self>) {
        let Some(compare) = &mut self.shared_setup.compare else {
            return;
        };
        let mut shown = compare.comparison.differences.iter_mut();
        // The menu may show a difference that was read anew since.
        if let Some(shown) =
            shown.find(|shown| shown.item == difference.item && shown.choices == difference.choices)
        {
            shown.answer = answer;
            cx.notify();
        }
    }

    /// The entry on the Experimental page: the feature with its switch, then
    /// how it is doing.
    pub(super) fn sync_items(&self, front: Front, cx: &Context<'_, Self>) -> Vec<SettingItem> {
        let overview = self.overview(cx);
        let setup = self.shared_setup.setup.read(cx);
        let running = setup.running();
        let busy = running.is_some();
        let on = setup.shows_on(&overview, cx);
        let syncing = overview.syncing();
        let none_answers =
            NoneAnswers::of(&syncing, &overview, setup, self.machine_list.read(cx), cx);
        let several = overview.machines().len() > 1;
        let any_unread = !names_unread(setup, &overview, |_| true).is_empty();
        let view = cx.weak_entity();
        let entry = {
            let view = view.clone();
            let action = match (on && several, syncing.is_empty()) {
                (false, _) => None,
                (true, true) => Some("Set up…"),
                (true, false) => Some("Edit…"),
            };
            let stops = !syncing.is_empty();
            // Until one has answered, nothing says that none syncs, nor
            // until those that were just made to sync have.
            let is_read = |machine: &Machine| matches!(machine.reach, Reach::Read(_));
            let none_read = !overview.machines().iter().any(is_read);
            let why_none_stops = match &none_answers {
                Some(none) => Some(none.why()),
                None if stops => None,
                None => {
                    let may_sync = |id: &MachineId| none_read || setup.is_joining(id);
                    none_answers::unread(&names_unread(setup, &overview, may_sync))
                }
            };
            let name = SYNC_SETTINGS.name;
            SettingField::<SharedString>::render(move |options, _, _| {
                let why_none_stops = why_none_stops.clone();
                let (open, toggle) = (view.clone(), view.clone());
                h_flex()
                    .gap(space::SIBLING)
                    .child(experimental::guide(&SYNC_SETTINGS, options.size()))
                    .children(action.map(|label| {
                        Button::new("sync-settings-open")
                            .outline()
                            .with_size(options.size())
                            .label(label)
                            .loading(busy)
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                let _ = open.update(cx, |this, cx| this.open_compare(window, cx));
                            })
                    }))
                    .child(
                        Switch::new("experimental-sync")
                            .accessibility_label(name)
                            .checked(on)
                            .disabled(busy)
                            .with_size(options.size())
                            .on_click(move |on: &bool, window, cx| {
                                if let Some(why) = why_none_stops.as_ref().filter(|_| !*on) {
                                    none_answers::tell(why, window, cx);
                                    return;
                                }
                                if !*on && stops {
                                    ask_to_stop(toggle.clone(), window, cx);
                                    return;
                                }
                                let _ = toggle.update(cx, |this, cx| {
                                    let setup = &this.shared_setup.setup;
                                    setup.update(cx, SharedSetup::forget_leftovers);
                                });
                                update(cx, |settings| match on {
                                    true => settings.switch_on(&SYNC_SETTINGS),
                                    false => settings.switch_off(&SYNC_SETTINGS),
                                });
                            }),
                    )
            })
        };
        let entry = SettingItem::new(SYNC_SETTINGS.name, entry)
            .id("sync-entry")
            .description(SYNC_SETTINGS.about)
            .keywords(["preview", "share", "all machines", "experimental.sync"])
            .layout(axis(front));
        let mut items = vec![entry];
        if busy || !syncing.is_empty() || (on && any_unread) {
            items.push(self.syncing_item(&overview, &syncing, none_answers.as_ref(), cx));
        } else if on && !several {
            items.push(alone_item(view));
        }
        let leftovers = setup.leftovers(&overview);
        let unsaid = leftovers.iter().filter(|left| match left {
            // The line above says so, and why.
            Leftover::StillSyncing { machine, .. } => {
                none_answers.is_none() || !syncs(&overview, machine)
            }
            _ => true,
        });
        items.extend(unsaid.map(|left| leftover_item(left, &overview)));
        items
    }

    /// What machines are being made to do, or else which sync or are still to
    /// say so; and what gives them back what they had.
    fn syncing_item(
        &self,
        overview: &Overview,
        syncing: &[Syncing],
        none_answers: Option<&NoneAnswers>,
        cx: &Context<'_, Self>,
    ) -> SettingItem {
        let shared = self.shared_setup.setup.read(cx);
        let running = shared.running();
        let busy = running.is_some();
        // One that syncs would be missing from those named.
        let unread = names_unread(shared, overview, |id| !syncs(overview, id));
        let names: Vec<&str> = syncing.iter().map(|m| m.name.as_str()).collect();
        let is_synced = !busy && none_answers.is_none() && unread.is_empty();
        let text = match (running, none_answers) {
            (Some(Run::Sync), _) => "Syncing…".to_owned(),
            (Some(Run::Stop), _) => "Stopping…".to_owned(),
            (Some(Run::Restore), _) => "Restoring…".to_owned(),
            (None, Some(none)) => none.status(),
            (None, None) if !unread.is_empty() => format!("{}: Reading…", listed(&unread)),
            (None, None) => format!("Synced: {}", names.join(", ")),
        };
        let restorable = !overview.restorable().is_empty();
        let setup = self.shared_setup.setup.clone();
        SettingItem::render(move |options, _, cx| {
            let muted = cx.theme().muted_foreground;
            let restore = setup.clone();
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(space::SIBLING)
                .child(
                    h_flex()
                        .id("sync-settings-status")
                        .test_support()
                        .aria_label(text.clone())
                        .min_w_0()
                        .gap(space::PART)
                        .text_sm()
                        .text_color(muted)
                        .when(is_synced, |line| {
                            line.child(
                                Icon::new(Lucide::CircleCheck)
                                    .small()
                                    .flex_shrink_0()
                                    .text_color(cx.theme().success),
                            )
                        })
                        .child(div().min_w_0().child(text.clone())),
                )
                .when(restorable, |this| {
                    this.child(
                        Button::new("sync-settings-restore")
                            .outline()
                            .with_size(options.size())
                            .label("Restore previous settings…")
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                if let Some(question) = restore.read(cx).restore_question(cx) {
                                    ask_to_restore(restore.clone(), question, window, cx);
                                }
                            }),
                    )
                })
        })
        .keywords(["Sync settings"])
    }

    fn compare_page(&self, compare: &Compare, front: Front, cx: &Context<'_, Self>) -> SettingPage {
        let page = "Experimental";
        let overview = self.overview(cx);
        let heading = SettingItem::render({
            let view = cx.weak_entity();
            move |_, _, _| compare_title(view.clone())
        });
        let machines = self.compared_machines(compare, &overview, front, cx);
        let mut groups = vec![
            front
                .group(page, [heading])
                .variant(GroupBoxVariant::Normal),
            front.group(page, machines),
        ];
        let comparison = &compare.comparison;
        if !comparison.matching.is_empty() {
            groups.push(front.group(page, [matching_item(compare, cx)]));
        }
        if !comparison.differences.is_empty() {
            let count = u64::try_from(comparison.differences.len()).unwrap_or(u64::MAX);
            let conflicts = comparison
                .differences
                .iter()
                .map(|difference| conflict_item(difference, front, cx.weak_entity()));
            let title = section_title(counted(count, "conflict"));
            groups.push(front.group(page, [title].into_iter().chain(conflicts)));
        }
        let ticked: Vec<MachineId> = overview
            .machines()
            .iter()
            .filter(|machine| compare.is_ticked(&overview, &machine.id))
            .map(|machine| machine.id.clone())
            .collect();
        let view = cx.weak_entity();
        let submit = SettingItem::render(move |_, _, _| {
            let (view, ticked) = (view.clone(), ticked.clone());
            h_flex().w_full().justify_end().child(
                Button::new("sync-settings-sync")
                    .primary()
                    .label("Sync…")
                    .disabled(ticked.len() < 2)
                    .on_click(move |_, window, cx| ask_to_sync(&view, &ticked, window, cx)),
            )
        });
        groups.push(front.group(page, [submit]).variant(GroupBoxVariant::Normal));
        // Kit names the page's button in the list by its title, so the page
        // draws its own title in place of Kit's.
        SettingPage::new(page)
            .icon(Lucide::FlaskConical)
            .resettable(false)
            .header_style(&StyleRefinement::default().hidden())
            .groups(groups)
    }

    fn compared_machines(
        &self,
        compare: &Compare,
        overview: &Overview,
        front: Front,
        cx: &Context<'_, Self>,
    ) -> Vec<SettingItem> {
        let list = self.machine_list.read(cx);
        let mut rows = vec![section_title("Machines".to_owned())];
        rows.extend(overview.machines().iter().map(|machine| {
            let syncs = syncs(overview, &machine.id);
            let row = MachineRow {
                id: machine.id.clone(),
                front,
                name: machine.name.clone().into(),
                // One that syncs and can't be compared now still takes part.
                ticked: syncs || compare.is_ticked(overview, &machine.id),
                fixed: syncs || !is_ready(&machine.reach),
                note: note(overview, machine, away(list, &machine.id, cx)),
                update: machine.reach == Reach::NeedsUpdate,
                machines: self.machine_list.clone(),
                view: cx.weak_entity(),
            };
            SettingItem::render(move |_, _, cx| row.draw(cx))
        }));
        rows
    }
}

/// One of the machines to compare.
struct MachineRow {
    id: MachineId,
    front: Front,
    name: SharedString,
    ticked: bool,
    /// Its tick can't change.
    fixed: bool,
    note: Option<SharedString>,
    /// Its Rho is too old.
    update: bool,
    machines: Entity<Machines>,
    view: WeakEntity<SettingsView>,
}

impl MachineRow {
    fn draw(&self, cx: &App) -> AnyElement {
        let machines = self.machines.read(cx);
        let presence = machines.presence(&self.id, KnownDaemons::of(&self.id, cx).as_ref());
        let icon = machines
            .icon(&self.id)
            .with_status(Size::Small, presence.color(cx));
        let spoken = match &self.note {
            Some(note) => format!("{}, {note}", self.name),
            None => self.name.to_string(),
        };
        let (id, view) = (self.id.clone(), self.view.clone());
        h_flex()
            .w_full()
            .when(self.front == Front::Page, Styled::items_start)
            .gap(space::GROUP)
            .text_sm()
            .child(
                h_flex()
                    // On the name's line, whatever stands below that.
                    .h(ROW_LINE)
                    .flex_shrink_0()
                    .gap(space::GROUP)
                    .child(
                        Checkbox::new(SharedString::from(format!("sync-machine-{}", self.id)))
                            .accessibility_label(spoken)
                            .checked(self.ticked)
                            .disabled(self.fixed)
                            .on_click(move |_, _, cx| {
                                let _ = view
                                    .update(cx, |this, cx| this.toggle_compared(id.clone(), cx));
                            }),
                    )
                    .child(icon),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    // What updates its Rho goes below its name where both
                    // don't fit.
                    .flex_wrap()
                    .gap_x(space::GROUP)
                    .gap_y(space::PART)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(rems(NAME_REMS))
                            .flex_wrap()
                            .gap_x(space::GROUP)
                            .child(div().min_w_0().truncate().child(self.name.clone()))
                            .children(self.note.clone().map(|note| {
                                let muted = cx.theme().muted_foreground;
                                div().min_w_0().text_color(muted).child(note)
                            })),
                    )
                    .when(self.update, |row| {
                        row.child(UpdateRho::new(
                            &format!("sync-machine-{}", self.id),
                            &self.id,
                        ))
                    }),
            )
            .into_any_element()
    }
}

/// The comparison's title, after the way back.
fn compare_title(view: WeakEntity<SettingsView>) -> AnyElement {
    h_flex()
        .w_full()
        .gap(space::SIBLING)
        .pr(rems(CLOSE_ROOM_REMS))
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            Button::new("sync-settings-back")
                .ghost()
                // Its icon over the groups' edge, past its padding.
                .ml_neg_2()
                .icon(Lucide::ArrowLeft)
                .accessibility_label("Experimental")
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.close_compare(window, cx));
                }),
        )
        .child(SYNC_SETTINGS.name)
        .into_any_element()
}

fn section_title(title: String) -> SettingItem {
    let title = SharedString::from(title);
    SettingItem::render(move |_, _, _| {
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(title.clone())
    })
}

/// How many settings match, which opens to their names.
fn matching_item(compare: &Compare, cx: &Context<'_, SettingsView>) -> SettingItem {
    let open = compare.matching_open;
    let count = u64::try_from(compare.comparison.matching.len()).unwrap_or(u64::MAX);
    let label = SharedString::from(counted(count, "matching setting"));
    let names = SharedString::from(compare.comparison.matching.join(", "));
    let view = cx.weak_entity();
    SettingItem::render(move |_, _, cx| {
        let view = view.clone();
        v_flex()
            .w_full()
            .gap(space::SIBLING)
            .text_sm()
            .child(
                h_flex().child(
                    Button::new("sync-settings-matching")
                        .ghost()
                        .small()
                        // Its icon over the text of the rows around it.
                        .ml_neg_2()
                        .font_weight(FontWeight::NORMAL)
                        .icon(if open {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        })
                        .label(label.clone())
                        .aria_expanded(open)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if let Some(compare) = &mut this.shared_setup.compare {
                                    compare.matching_open = !open;
                                    cx.notify();
                                }
                            });
                        }),
                ),
            )
            .when(open, |this| {
                let muted = cx.theme().muted_foreground;
                this.child(div().text_color(muted).child(names.clone()))
            })
    })
}

/// A setting that differs: what each machine has, and what it gets.
fn conflict_item(
    difference: &Difference,
    front: Front,
    view: WeakEntity<SettingsView>,
) -> SettingItem {
    let text = |choice: usize| {
        let choice = difference.choices.get(choice);
        choice.map_or_default(|choice| choice.text.clone())
    };
    let held: Vec<String> = difference
        .machines
        .iter()
        .map(|machine| format!("{}: {}", machine.name, text(machine.choice)))
        .collect();
    let shown = SharedString::from(match difference.answer {
        Answer::KeepSeparate => KEEP_SEPARATE.to_owned(),
        Answer::Use(choice) => text(choice),
    });
    let asked = difference.clone();
    let field = SettingField::<SharedString>::render(move |options, _, _| {
        let (asked, view) = (asked.clone(), view.clone());
        let id = SharedString::from(format!("sync-setting-{}", asked.item));
        let wide = options.layout().is_vertical();
        Button::new(id)
            .outline()
            .with_size(options.size())
            .map(|button| {
                if wide {
                    button.w_full()
                } else {
                    button.w(rems(CONTROL_REMS))
                }
            })
            .justify_between()
            .child(div().min_w_0().truncate().child(shown.clone()))
            .accessibility_label(format!("{}: {shown}", asked.label))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let answers = (0..asked.choices.len())
                    .map(Answer::Use)
                    .chain([Answer::KeepSeparate]);
                answers.fold(
                    menu.scrollable(true).check_side(Side::Right),
                    |menu, answer| {
                        let label = match answer {
                            Answer::Use(choice) => asked
                                .choices
                                .get(choice)
                                .map_or_default(|choice| choice.text.clone()),
                            Answer::KeepSeparate => KEEP_SEPARATE.to_owned(),
                        };
                        let (asked, view) = (asked.clone(), view.clone());
                        menu.item(
                            PopupMenuItem::new(label)
                                .checked(answer == asked.answer)
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        view.update(cx, |this, cx| this.answer(&asked, answer, cx));
                                }),
                        )
                    },
                )
            })
    });
    SettingItem::new(difference.label.clone(), field)
        .description(held.join(" · "))
        .layout(axis(front))
}

const KEEP_SEPARATE: &str = "Keep separate";

/// With one machine alone, there is nothing to sync it with.
fn alone_item(view: WeakEntity<SettingsView>) -> SettingItem {
    SettingItem::render(move |options, _, cx| {
        let view = view.clone();
        h_flex()
            .w_full()
            .flex_wrap()
            .gap(space::SIBLING)
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("Add another machine to sync settings")
            .child(
                Button::new("sync-settings-add-machine")
                    .outline()
                    .with_size(options.size())
                    .label("Add machine")
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.start_add_machine(window, cx);
                        });
                    }),
            )
    })
}

/// What a sync, a stop or a restore left undone.
fn leftover_item(left: &Leftover, overview: &Overview) -> SettingItem {
    let name = |id: &MachineId| {
        let mut machines = overview.machines().iter();
        machines
            .find(|machine| machine.id == *id)
            .map_or_else(|| id.to_string(), |machine| machine.name.clone())
    };
    let (id, text) = match left {
        Leftover::Changed => {
            let text = "Nothing synced. Settings changed. Check them again.";
            (None, text.to_owned())
        }
        Leftover::SyncUnfinished { silent, .. } => {
            let names: Vec<SharedString> = silent.iter().map(|id| name(id).into()).collect();
            let text = format!(
                "{} didn't answer. The sync isn't finished. Check the settings again.",
                listed(&names)
            );
            (None, text)
        }
        Leftover::NoAnswer { machine, may_still } => {
            let may_still = match may_still {
                Some(Late::Restore) => " It may still restore its previous settings.",
                Some(Late::Stop) => " It may still stop syncing.",
                None => "",
            };
            let text = format!("{} didn't answer.{may_still}", name(machine));
            (Some(machine), text)
        }
        Leftover::Failed { machine, why } => {
            let text = format!("Nothing synced. {}: {why}", name(machine));
            (Some(machine), text)
        }
        Leftover::NotSynced {
            machine,
            settings,
            why,
        } => {
            let text = format!("{why} on {}: {}", name(machine), settings.join(", "));
            (Some(machine), text)
        }
        Leftover::StillSyncing { machine, why } => (
            Some(machine),
            format!("{} still syncs: {why}", name(machine)),
        ),
        Leftover::StoppedBefore { machine } => (
            Some(machine),
            format!("{} keeps its current settings", name(machine)),
        ),
        Leftover::NothingRestored { machines } => {
            let names: Vec<SharedString> = machines.iter().map(|id| name(id).into()).collect();
            let names = listed(&names);
            let text = format!("Nothing restored. Previous settings can't be restored on {names}");
            (None, text)
        }
        Leftover::PartlyRestored { machines, except } => {
            let names: Vec<SharedString> = machines.iter().map(|id| name(id).into()).collect();
            let except: Vec<SharedString> = except
                .iter()
                .map(|(id, settings)| format!("{} on {}", listed(settings), name(id)).into())
                .collect();
            let (names, except) = (listed(&names), listed(&except));
            let text = format!("Previous settings restored on {names}, except {except}");
            (None, text)
        }
    };
    let id = SharedString::from(match id {
        // One for each reason there.
        Some(id) if matches!(left, Leftover::NotSynced { .. }) => {
            format!("sync-settings-waits-{id}-{text}")
        }
        Some(id) => format!("sync-settings-left-{id}"),
        None => "sync-settings-left".to_owned(),
    });
    let text = SharedString::from(text);
    SettingItem::render(move |_, _, cx| {
        h_flex()
            .id(id.clone())
            .test_support()
            .aria_label(text.clone())
            .w_full()
            .gap(space::PART)
            .text_sm()
            .text_color(cx.theme().warning)
            .child(Icon::new(Lucide::TriangleAlert).small().flex_shrink_0())
            .child(div().min_w_0().child(text.clone()))
    })
}

/// Asks before the switch goes off while machines sync.
fn ask_to_stop(view: WeakEntity<SettingsView>, window: &mut Window, cx: &mut App) {
    Confirmation {
        icon: Lucide::RefreshCw,
        stakes: Stakes::Change,
        title: "Stop syncing settings?".into(),
        consequence: "Each machine keeps its current settings.".into(),
        confirm: "Stop syncing".into(),
    }
    .ask(window, cx, move |_, cx| {
        let _ = view.update(cx, |this, cx| {
            this.shared_setup.setup.update(cx, SharedSetup::stop);
        });
        update(cx, |settings| settings.switch_off(&SYNC_SETTINGS));
    });
}

/// Asks before machines stop syncing and get back what they had, and names
/// those that can't. The question comes again if it isn't true any more once
/// it is confirmed. Until every machine was read it isn't asked: nobody can
/// say before whether one can restore, and what that allows there. Nor does a
/// yes count while one that woke since is unread.
fn ask_to_restore(
    setup: Entity<SharedSetup>,
    question: RestoreQuestion,
    window: &mut Window,
    cx: &mut App,
) {
    if tells_of_unread(&setup, window, cx) {
        return;
    }
    let names = question.restores.iter().map(|(_, name)| name.clone());
    let names: Vec<SharedString> = names.collect();
    let kept = match question.keeps.as_slice() {
        [] => String::new(),
        [one] => format!(" {one} keeps its current settings."),
        several => format!(" {} keep their current settings.", listed(several)),
    };
    let warning = question
        .warns
        .then(|| format!("A machine that was in Bypass goes back to it. {BYPASS_ALLOWS}").into());
    let consequence = format!("Machines stop syncing and get back their previous settings.{kept}");
    Confirmation {
        icon: Lucide::Undo2,
        stakes: Stakes::Change,
        title: format!("Restore previous settings on {}?", listed(&names)).into(),
        consequence: consequence.into(),
        confirm: "Restore".into(),
    }
    .ask_with(
        Extras {
            warning,
            ..Extras::default()
        },
        window,
        cx,
        move |window, cx| {
            if tells_of_unread(&setup, window, cx) {
                return;
            }
            if let Some(now) = setup.update(cx, |setup, cx| setup.restore(&question, cx)) {
                ask_to_restore(setup, now, window, cx);
            }
        },
    );
}

/// Says which machines are unread, if any is, as nothing is restored then.
fn tells_of_unread(setup: &Entity<SharedSetup>, window: &mut Window, cx: &mut App) -> bool {
    let unread = {
        let setup = setup.read(cx);
        names_unread(setup, &setup.overview(cx), |_| true)
    };
    let why = none_answers::unread(&unread);
    if let Some(why) = &why {
        none_answers::tell(why, window, cx);
    }
    why.is_some()
}

/// Asks before `ticked` sync, with everything that changes on each.
fn ask_to_sync(
    view: &WeakEntity<SettingsView>,
    ticked: &[MachineId],
    window: &mut Window,
    cx: &mut App,
) {
    let Some(entity) = view.upgrade() else {
        return;
    };
    let Some(compare) = &entity.read(cx).shared_setup.compare else {
        return;
    };
    // What the person sees now is what is agreed to, whatever is read
    // meanwhile.
    let comparison = compare.comparison.clone();
    let changes = comparison.changes();
    let overview = entity.read(cx).overview(cx);
    let later = comparison.changes_later(&overview);
    let later: Vec<SharedString> = later.iter().map(later_words).collect();
    let all = overview.syncing_with(ticked);
    let count = all.len();
    let bypass = comparison.shares_bypass().then(|| {
        let already = all
            .iter()
            .all(|machine| machine.is_some_and(Machine::is_in_bypass));
        let mode = if already {
            "These machines are already in Bypass."
        } else {
            "Permission mode for all machines: Bypass."
        };
        SharedString::from(format!("{mode} {BYPASS_ALLOWS}"))
    });
    let (view, ticked) = (view.clone(), ticked.to_vec());
    let cancel = cx.focus_handle();
    let opens_on = cancel.clone();
    open_dialog(window, cx, move |dialog, window, cx| {
        let (view, ticked, comparison) = (view.clone(), ticked.clone(), comparison.clone());
        let height = window.viewport_size().height * CHANGES_SHARE;
        let muted = cx.theme().muted_foreground;
        let sync = Button::new("sync-settings-confirm")
            .primary()
            .label("Sync")
            .on_click(move |click, window, cx| {
                // The second click of a double-click on "Sync…".
                if click.click_count() > 1 {
                    return;
                }
                window.close_dialog(cx);
                let _ = view.update(cx, |this, cx| {
                    this.shared_setup.setup.update(cx, |setup, cx| {
                        setup.sync(&ticked, comparison.clone(), cx);
                    });
                    this.close_compare(window, cx);
                });
            });
        let cancel = Button::new("sync-settings-cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        let footer = DialogFooter::new()
            .child(opened_on(cancel, &opens_on, window, cx))
            .child(sync);
        // Buttons under the body leave it no height above a phone's
        // keyboard, so there they scroll with it, below the warning.
        let strip = window_fit::is_strip(window);
        let list = all_changes(&changes, &later, cx);
        let list = if strip {
            list.into_any_element()
        } else {
            list.max_h(height).overflow_y_scrollbar().into_any_element()
        };
        let (within, below) = if strip {
            (Some(footer), None)
        } else {
            (None, Some(footer))
        };
        dialog
            .entrance(DialogEntrance::Fade)
            .width(window.rem_size() * CONFIRM_WIDTH_REMS)
            .title(format!("Sync {count} machines?"))
            .child(
                v_flex()
                    .gap(space::GROUP)
                    .text_sm()
                    .when(!changes.is_empty() || !later.is_empty(), |this| {
                        this.child(list)
                    })
                    // Below the list, so that it shows however long that is.
                    .children(bypass.clone().map(|text| {
                        div()
                            .id("sync-bypass")
                            .test_support()
                            .aria_label(text.clone())
                            .text_color(cx.theme().warning)
                            .child(text)
                    }))
                    .child(
                        div()
                            .text_color(muted)
                            .child("Later changes sync both ways."),
                    )
                    .children(within),
            )
            .when_some(below, Dialog::footer)
    });
    cancel.focus(window, cx);
}

/// What a sync changes on each machine, now and `later`.
fn all_changes(changes: &[MachineChanges], later: &[SharedString], cx: &App) -> Div {
    v_flex()
        .gap(space::GROUP)
        .children(changes.iter().map(|changes| changed(changes, cx)))
        .children(later.iter().enumerate().map(|(ix, later)| {
            div()
                .id(("sync-changes-later", ix))
                .test_support()
                .aria_label(later.clone())
                .child(later.clone())
        }))
}

/// What changes on machines that sync but aren't compared now, or don't
/// answer. Which settings is left out where `later` names none.
pub(super) fn later_words(later: &LaterChanges) -> SharedString {
    let names: Vec<SharedString> = later.machines.iter().map(Into::into).collect();
    let names = listed(&names);
    let of = |alone: &str| match later.settings.as_slice() {
        [] => alone.to_owned(),
        settings => format!(": {}", settings.join(", ")),
    };
    let one = later.machines.len() == 1;
    let words = match (later.how, one) {
        (Later::Gets, true) => format!("When {names} wakes, it also gets{}.", of(" this")),
        (Later::Gets, false) => format!("When {names} wake, they also get{}.", of(" this")),
        (Later::Asks, true) => format!("When {names} wakes, it asks for approval{}.", of("")),
        (Later::Asks, false) => format!("When {names} wake, they ask for approval{}.", of("")),
        (Later::Chooses, true) => {
            format!(
                "When {names} wakes, it may ask which value to use{}.",
                of("")
            )
        }
        (Later::Chooses, false) => {
            format!(
                "When {names} wake, they may ask which value to use{}.",
                of("")
            )
        }
        (Later::Unread, true) => {
            format!("{names} can't be read now. It may also get{}.", of(" this"))
        }
        (Later::Unread, false) => {
            format!(
                "{names} can't be read now. They may also get{}.",
                of(" this")
            )
        }
    };
    words.into()
}

/// What changes on one machine, a line each.
fn changed(machine: &MachineChanges, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .id(SharedString::from(format!(
            "sync-changes-{}",
            machine.machine
        )))
        .test_support()
        .gap(space::PART)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(format!("Changes on {}", machine.name)),
        )
        .children(machine.changes.iter().enumerate().map(|(ix, change)| {
            let values = format!("{} → {}", change.from, change.to);
            h_flex()
                .id(("sync-change", ix))
                .test_support()
                .aria_label(format!("{}: {values}", change.label))
                .flex_wrap()
                .gap_x(space::GROUP)
                .child(
                    div()
                        .w(rems(10.))
                        .flex_shrink_0()
                        .text_color(muted)
                        .child(change.label.clone()),
                )
                .child(div().min_w_0().child(values))
        }))
        .into_any_element()
}
