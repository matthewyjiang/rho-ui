//! Settings → Rho while machines keep settings the same: the page of All
//! machines, and what each setting says beside its control there and on the
//! page of one machine that syncs ([`super::shared_lines`]). The settings
//! that belong to one machine have a group of their own, with a control for
//! each. A machine that is asleep or can't be read is named once, above the
//! settings.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    menu::PopupMenuItem,
    setting::{RenderOptions, SelectIndex, SettingItem},
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Axis, Context, Div, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window,
};
use rho_ui_core::{
    agent_settings::{ListedModels, SettingKey, SettingSpec},
    shared_setup::{plain, Machine, Reach, Row, Shared, SharedValue, Standing, NOT_SET},
    AgentSettings,
};

use super::{
    category_sections, has_control, header_group, keywords, models_failed, problem_text,
    setting_description,
    shared_lines::{
        asks, differing_text, effects, from_names, lines, read_machine, review_lines, settles,
        use_verb, use_words, Answer, Does, Line, Settles,
    },
    specs, Control, Note, Place, SettingRef, Shows, CONTROL_REMS,
};
use crate::{
    confirm::{Chosen, Confirmation, Extras, Stakes},
    design::space,
    machines::MachineId,
    menus::{self, DropdownMenu as _},
    rho_settings::Loaded,
    session_settings::BYPASS_ALLOWS,
    settings_view::{
        narrow::row_width, picker_row, shared_setup, AllMachines, Destination, MachineDropdown,
        Section, SettingsView, PROVIDERS_PAGE,
    },
    shared_changes::{held_on, syncs, Offer, Offers, Question, Scope, SharedChanges},
    updates::UpdateRho,
    window_fit::Room,
    words::listed,
};

/// What a control says of a setting the machines keep separately.
pub(super) const SEPARATE: &str = "Separate";

/// The heading of the settings each machine has for itself.
const PER_MACHINE: &str = "Per machine";

/// The width of one machine's column.
const COLUMN_REMS: f32 = 7.;
/// The most machines that get a column each: three leave a setting's name
/// its room beside them.
const MOST_COLUMNS: usize = 3;

/// Asks before a value goes to all machines, naming what it changes.
pub(super) fn ask(
    question: Question,
    shared: &Entity<SharedChanges>,
    window: &mut Window,
    cx: &mut App,
) {
    let shared = shared.clone();
    let Question {
        label,
        value,
        changes,
        later,
        turns_on_bypass,
        along,
        ..
    } = &question;
    let later = later
        .iter()
        .map(|later| shared_setup::later_words(later).into());
    let consequence: Vec<String> = match along {
        Some(along) => along
            .from
            .clone()
            .into_iter()
            .chain(may_use(&along.users))
            .chain(later)
            .chain(changes.iter().cloned())
            .collect(),
        None => changes.iter().cloned().chain(later).collect(),
    };
    let extras = Extras {
        warning: turns_on_bypass.then(|| BYPASS_ALLOWS.into()),
        ..Extras::default()
    };
    let (title, confirm) = match along {
        Some(along) => (format!("Share {} with all machines?", along.what), "Share"),
        None if value == NOT_SET => (format!("{label}: unset on all machines?"), "Unset"),
        None => (format!("{label}: use {value} on all machines?"), "Use"),
    };
    Confirmation {
        icon: if *turns_on_bypass {
            Lucide::ShieldOff
        } else {
            Lucide::Server
        },
        stakes: Stakes::Change,
        title: title.into(),
        consequence: consequence.join("\n").into(),
        confirm: confirm.into(),
    }
    .ask_with(extras, window, cx, move |_, cx| {
        shared.update(cx, |shared, cx| shared.confirm(question, cx));
    });
}

/// That `machines`, which are away, may use a value once they wake: Rho asks
/// there first if they have another, and they may keep one unknown here.
fn may_use(machines: &[String]) -> Option<String> {
    if machines.is_empty() {
        return None;
    }
    let names: Vec<SharedString> = machines.iter().map(Into::into).collect();
    let wake = if machines.len() == 1 {
        "it wakes"
    } else {
        "they wake"
    };
    Some(format!("{} may use it when {wake}", listed(&names)))
}

/// A row's element ID, to reveal it by.
fn row_id(key: &SettingKey) -> SharedString {
    format!("rho-setting-{key}").into()
}

impl SettingsView {
    /// The page's machine picker, with all machines above each while any
    /// sync.
    pub(super) fn rho_picker(
        &self,
        scope: &Scope,
        cx: &Context<'_, Self>,
    ) -> impl Fn(&mut Window, &mut App) -> Div {
        let view = cx.entity().downgrade();
        let machines = self.machine_list.read(cx);
        let one = view.clone();
        let picker = MachineDropdown::new(
            "Machine",
            machines,
            &self.machine(cx),
            move |machine, window, cx| {
                let _ = one.update(cx, |this, cx| {
                    this.rho.shows = Shows::One;
                    this.pick_machine(machine, cx);
                    this.focus_view(window, cx);
                });
            },
        );
        if !self.rho.shared.read(cx).has_page_of_all() {
            return picker_row(picker);
        }
        picker_row(picker.with_all(AllMachines {
            shown: *scope == Scope::All,
            pick: Rc::new(move |window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.rho.shows = Shows::All;
                    this.focus_view(window, cx);
                    cx.notify();
                });
            }),
        }))
    }

    /// The page of every machine that syncs: which of them can't be read,
    /// the settings they share, then those of each machine.
    pub(super) fn all_machines_page(
        &self,
        page: Destination,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Destination {
        let shared = self.rho.shared.read(cx);
        let list = self.machine_list.read(cx);
        let mut notes: Vec<Note> = shared
            .syncing()
            .chain(shared.returning())
            .filter(|machine| match &machine.reach {
                Reach::Read(reading) => reading.trouble().is_some(),
                _ => true,
            })
            .filter_map(|machine| {
                let away = shared_setup::away(list, &machine.id, cx);
                let why = shared_setup::note(shared.overview(), machine, away)?;
                let note = format!("{}: {why}", machine.name);
                Some(match &machine.reach {
                    Reach::Loading => Note::Reading(note),
                    _ => Note::Status(note),
                })
            })
            .collect();
        for name in shared.unlisted() {
            notes.push(Note::Status(format!("{name}: Linked, not added")));
        }
        let Some(settings) = shared.settings(&Scope::All) else {
            // One with trouble in what it shares is named above.
            for machine in shared.syncing() {
                let is_fine = matches!(&machine.reach,
                    Reach::Read(reading) if reading.trouble().is_none());
                let name = &machine.name;
                notes.push(match self.rho_settings(cx).loaded(&machine.id) {
                    _ if !is_fine => continue,
                    Some(Loaded::Failed(why)) => Note::Status(format!("{name}: {}", plain(why))),
                    _ => Note::Reading(format!("{name}: Reading…")),
                });
            }
            return page.groups(header_group(notes));
        };
        if let ListedModels::Failed(why) = settings.models() {
            notes.push(models_failed(why));
        }
        let groups = self.syncing_groups(&Scope::All, settings, window, cx);
        page.groups(header_group(notes)).groups(groups)
    }

    /// The settings of `scope`, which syncs: those the machines share by
    /// category, then those each machine has for itself.
    pub(super) fn syncing_groups(
        &self,
        scope: &Scope,
        settings: &AgentSettings,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Vec<Section> {
        let shared = self.rho.shared.read(cx);
        let mut groups = Vec::new();
        for category in settings.categories() {
            let shown: Vec<&SettingSpec> = settings
                .settings(&category.id)
                .filter(|spec| has_control(spec) && syncs(spec))
                .collect();
            groups.extend(category_sections(category, shown, |spec, heading| {
                let setting = self.setting(scope, &spec.key);
                self.shared_item((spec, heading), settings, &setting, window, cx)
            }));
        }
        let own = specs(settings).filter(|spec| has_control(spec) && !syncs(spec));
        let items: Vec<SettingItem> = match scope {
            Scope::One(_) => own
                .filter_map(|spec| {
                    let setting = self.setting(scope, &spec.key);
                    let item = self.setting_item(spec, settings, setting, window, cx)?;
                    Some(item.keywords(keywords(spec, PER_MACHINE)))
                })
                .collect(),
            Scope::All => {
                let machines: Vec<&Machine> = shared.syncing().collect();
                let layout = Columns::fit(machines.len(), window, cx);
                let rows: Vec<SettingItem> = own
                    .map(|spec| self.columns_item(spec, &machines, layout, window, cx))
                    .collect();
                let heads = layout == Columns::Beside || layout == Columns::Below;
                let heads = (heads && !rows.is_empty()).then(|| heads_item(&machines, layout));
                heads.into_iter().chain(rows).collect()
            }
        };
        if !items.is_empty() {
            // A machine still being read may have settings the others lack.
            let is_reading = *scope == Scope::All
                && shared.syncing().any(|machine| {
                    shared.is_awake(&machine.id) && self.rho_settings(cx).is_reading(&machine.id)
                });
            let own = Section::named(PER_MACHINE).items(items);
            groups.push(own.when(is_reading, Section::reading));
        }
        groups
    }

    /// One setting that syncs: how it stands under its name, and its control
    /// or the values to settle it on. A machine that can't say what it has
    /// gets the control alone, where a change says why it can't be made.
    fn shared_item(
        &self,
        (spec, heading): (&SettingSpec, &str),
        settings: &AgentSettings,
        setting: &SettingRef,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<SettingItem> {
        let shared = self.rho.shared.read(cx);
        let Some(row) = shared.row(&spec.key) else {
            let item = self.setting_item(spec, settings, setting.clone(), window, cx)?;
            return Some(item.keywords(keywords(spec, heading)));
        };
        let view = cx.entity().downgrade();
        let on_all = setting.scope == Scope::All;
        let overridden = match &setting.scope {
            Scope::One(machine) => {
                held_on(row, machine).is_some_and(|held| held.standing == Standing::Override)
            }
            Scope::All => false,
        };
        let at = At {
            view: view.clone(),
            setting: setting.clone(),
            label: spec.label.clone().into(),
            busy: shared.is_busy(&row.item),
        };
        let lines = lines(shared, &setting.scope, &spec.key);
        // A badge without the line under it would say nothing of what
        // differs, as for the other settings of an overridden group.
        let overridden = overridden && !lines.is_empty();
        let settles = if on_all {
            settles(shared, &spec.key)
        } else {
            Settles::Control
        };
        let (control, axis): (Control, Axis) = match settles {
            Settles::Control => self.control(
                spec,
                settings,
                setting.clone(),
                Place::row(spec),
                window,
                cx,
            )?,
            Settles::Between(offers) => {
                let on = offers.on.clone();
                let choices = choices(shared, row, offers, &lines);
                (offered(at.clone(), choices, on), Axis::Horizontal)
            }
            Settles::Same(text) => {
                let control = Box::new(move |_: &RenderOptions, _: &mut Window, cx: &mut App| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(text.clone())
                        .into_any_element()
                });
                (control, Axis::Horizontal)
            }
        };
        let menu = on_all.then(|| {
            let machines = shared.syncing();
            let machines = machines.map(|machine| {
                let awake = shared.is_awake(&machine.id);
                (machine.id.clone(), SharedString::from(&machine.name), awake)
            });
            override_menu(view, spec, machines.collect())
        });
        let (is_set, reset) = self.resets(&spec.label, setting);
        let words: Vec<String> = keywords(spec, heading)
            .into_iter()
            .chain([spec.label.clone()])
            .chain(lines.iter().map(|line| line.text.clone()))
            .collect();
        let row = SharedRow {
            at,
            overridden,
            description: setting_description(spec, settings).map(SharedString::from),
            lines,
            control,
            axis,
            menu,
        };
        let item = SettingItem::render(move |options, window, cx| row.draw(options, window, cx))
            .on_reset(is_set, reset)
            .keywords(words)
            .id(row_id(&spec.key));
        Some(item)
    }

    /// A setting each of `machines` has for itself: a control for each that
    /// answers.
    fn columns_item(
        &self,
        spec: &SettingSpec,
        machines: &[&Machine],
        layout: Columns,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> SettingItem {
        let label = SharedString::from(spec.label.clone());
        let width = match layout {
            Columns::Beside | Columns::Below => COLUMN_REMS,
            Columns::List => CONTROL_REMS,
        };
        let list = self.machine_list.read(cx);
        let cells: Vec<_> = machines
            .iter()
            .map(|machine| {
                let setting = self.setting(&Scope::One(machine.id.clone()), &spec.key);
                let id = SharedString::from(format!("setting-{}-{}", spec.key, machine.id));
                let place = Place {
                    id: id.clone(),
                    name: format!("{} on {}", spec.label, machine.name).into(),
                    column: Some(width),
                };
                let own = setting.agent_settings(cx).filter(|_| {
                    // What one that fell asleep had isn't shown as if it
                    // could change.
                    self.rho.shared.read(cx).is_awake(&machine.id)
                });
                let control = own.and_then(|settings| {
                    let spec = settings.spec(&spec.key)?;
                    let control =
                        self.control(spec, settings, setting.clone(), place, window, cx)?;
                    Some(control.0)
                });
                let instead = match &machine.reach {
                    Reach::Asleep(_) => shared_setup::away(list, &machine.id, cx),
                    Reach::NeedsUpdate => "Rho update required",
                    Reach::Unreadable(_) => "Can't read",
                    _ if own.is_some() => "Rho update required",
                    _ => match self.rho_settings(cx).loaded(&machine.id) {
                        Some(Loaded::Failed(_)) => "Can't read",
                        _ => "Reading…",
                    },
                };
                let name = SharedString::from(&machine.name);
                (name, setting, control, instead, id)
            })
            .collect();
        let words = keywords(spec, PER_MACHINE).into_iter();
        let words: Vec<String> = words.chain([spec.label.clone()]).collect();
        SettingItem::render(move |options, window, cx| {
            let cells = cells.iter().map(|(name, setting, control, instead, id)| {
                let cell = match control {
                    Some(control) => control(options, window, cx),
                    None => div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(*instead)
                        .into_any_element(),
                };
                let problem_id = format!("{id}-problem").into();
                let cell = v_flex()
                    .w(rems(width))
                    .max_w_full()
                    .gap(space::PART)
                    .child(cell)
                    .children(problem_text(setting, problem_id, width, cx));
                match layout {
                    Columns::Beside | Columns::Below => cell,
                    Columns::List => h_flex()
                        .w_full()
                        .justify_between()
                        .gap(space::GROUP)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(name.clone()),
                        )
                        .child(cell),
                }
            });
            let cells: Vec<_> = cells.collect();
            let title = Label::new(label.clone()).text_sm();
            match layout {
                Columns::Beside => h_flex()
                    .w_full()
                    .justify_between()
                    .gap(space::GROUP)
                    .child(div().flex_1().min_w_0().child(title))
                    .children(cells),
                Columns::Below => v_flex()
                    .gap(space::SIBLING)
                    .child(title)
                    .child(h_flex().gap(space::GROUP).children(cells)),
                Columns::List => v_flex()
                    .w_full()
                    .gap(space::SIBLING)
                    .child(title)
                    .children(cells),
            }
        })
        .keywords(words)
    }

    /// Does what the button `answer` at setting `setting` says.
    fn answer_line(
        &mut self,
        answer: &Answer,
        setting: &SettingRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let at = (&setting.scope, &setting.key);
        match &answer.does {
            Does::RemoveOverride(machine)
            | Does::Use(machine, _)
            | Does::TryAgain(machine)
            | Does::Review(machine) => {
                self.use_shared(setting, machine, &answer.does, window, cx);
            }
            Does::KeepSeparate(machines) => {
                self.rho.shared.update(cx, |shared, cx| {
                    shared.keep(at, machines.clone(), cx);
                });
            }
            Does::PassOn(machine) => {
                self.rho.shared.update(cx, |shared, cx| {
                    shared.pass_on(at, machine.clone(), cx);
                });
            }
            Does::SignIn(machine) => {
                self.pick_machine(machine.clone(), cx);
                self.panel.update(cx, |panel, cx| {
                    let providers = SelectIndex {
                        page_ix: PROVIDERS_PAGE,
                        group_ix: None,
                    };
                    panel.set_selected_index(providers, cx);
                });
            }
            // Its button is `UpdateRho`'s own.
            Does::Update(_) => {}
        }
    }

    /// Has `machine` use the shared value of `setting`'s group. Where that
    /// allows agents more than the row says by itself, it is listed first.
    fn use_shared(
        &self,
        setting: &SettingRef,
        machine: &MachineId,
        does: &Does,
        window: &mut Window,
        cx: &mut App,
    ) {
        let shared = self.rho.shared.read(cx);
        let Some((named, reading)) = read_machine(shared, machine) else {
            return;
        };
        let Some(row) = shared.row(&setting.key) else {
            return;
        };
        let (Some(held), Shared::Value(side)) = (held_on(row, machine), &row.shared) else {
            return;
        };
        let Some(allows) = effects(held, side) else {
            return;
        };
        let at = (&setting.scope, &setting.key);
        let turns_on_bypass = reading.turns_on_bypass(held.local(), &side.value);
        let asks = asks(shared, at, does);
        let name = &named.name;
        // A person's own doing is asked about as that; a change from another
        // machine says from which, and can be turned down.
        let (title, confirm, is_theirs) = match does {
            Does::RemoveOverride(_) => (
                format!("Remove override on {name}?"),
                "Remove override",
                false,
            ),
            Does::Use(_, value) => (
                format!("{} on {name}?", use_words(value)),
                use_verb(value),
                false,
            ),
            _ => (format!("Allow this change on {name}?"), "Allow", true),
        };
        let Some(changes) = review_lines(reading, held, side, &allows) else {
            return;
        };
        let from =
            Some(from_names(shared, side, held)).filter(|from| is_theirs && !from.is_empty());
        let consequence: Vec<String> = from
            .map(|from| format!("From {from}"))
            .into_iter()
            .chain([changes])
            .collect();
        let kept = is_theirs.then(|| shared.keeping(at, vec![machine.clone()]));
        let (scope, key) = (setting.scope.clone(), setting.key.clone());
        // The machines as they are on screen now: a change that arrives
        // while the question is open is refused, not agreed to.
        let answer = shared.following((&scope, &key), machine.clone(), allows);
        let shared = self.rho.shared.clone();
        let sends = |work| {
            let shared = shared.clone();
            move |cx: &mut App| shared.update(cx, |shared, cx| shared.send(work, cx))
        };
        let go = sends(answer);
        if !asks {
            go(cx);
            return;
        }
        let question = Confirmation {
            icon: Lucide::Shield,
            stakes: Stakes::Change,
            title: title.into(),
            consequence: consequence.join("\n").into(),
            confirm: confirm.into(),
        };
        let other = kept.map(|keep| {
            let keep = sends(keep);
            let chosen: Chosen = Box::new(move |_, cx| keep(cx));
            // What that is, the change above says.
            ("Keep current".into(), chosen)
        });
        let warning = turns_on_bypass.then(|| BYPASS_ALLOWS.into());
        let extras = Extras { warning, other };
        question.ask_with(extras, window, cx, move |_, cx| go(cx));
    }

    /// Shows setting `key` on the page of `machine`, where a change is that
    /// machine's override.
    fn override_on(&mut self, machine: MachineId, key: &SettingKey, cx: &mut Context<'_, Self>) {
        self.rho.shows = Shows::One;
        self.pick_machine(machine, cx);
        self.panel
            .update(cx, |panel, cx| panel.reveal_item(row_id(key), cx));
    }
}

/// How the controls of each machine's own settings lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Columns {
    /// A column for each machine, beside the setting's name.
    Beside,
    /// The columns under the name.
    Below,
    /// A line for each machine under the name.
    List,
}

impl Columns {
    fn fit(machines: usize, window: &Window, cx: &App) -> Self {
        if machines > MOST_COLUMNS {
            return Self::List;
        }
        let Some(row) = row_width(window, cx) else {
            return Self::Beside;
        };
        let mut width = rems(0.).to_pixels(window.rem_size());
        for _ in 0..machines {
            width += rems(COLUMN_REMS + space::GROUP.0).to_pixels(window.rem_size());
        }
        if width <= row {
            Self::Below
        } else {
            Self::List
        }
    }
}

/// The names of `machines` over their columns.
fn heads_item(machines: &[&Machine], layout: Columns) -> SettingItem {
    let names: Vec<SharedString> = machines
        .iter()
        .map(|machine| SharedString::from(&machine.name))
        .collect();
    SettingItem::render(move |_, _, cx| {
        h_flex()
            .w_full()
            .gap(space::GROUP)
            .when(layout == Columns::Beside, gpui_kit::Styled::justify_end)
            .children(names.iter().map(|name| {
                div()
                    .w(rems(COLUMN_REMS))
                    .truncate()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(name.clone())
            }))
    })
}

/// The setting a row or a button is about.
#[derive(Clone)]
struct At {
    view: WeakEntity<SettingsView>,
    setting: SettingRef,
    label: SharedString,
    /// Whether an answer is on its way, so that no other can be given.
    busy: bool,
}

/// One setting that syncs, as its row draws it.
struct SharedRow {
    at: At,
    overridden: bool,
    description: Option<SharedString>,
    lines: Vec<Line>,
    control: Control,
    /// The side of its label the control goes, where there is room.
    axis: Axis,
    menu: Option<Menu>,
}

/// Draws a menu's button.
type Menu = Box<dyn Fn() -> AnyElement>;

impl SharedRow {
    fn draw(&self, options: &RenderOptions, window: &mut Window, cx: &mut App) -> Div {
        // Choices too wide for beside the label go under it.
        let wide = self.axis == Axis::Vertical;
        let beside = Room::of(window) == Room::Sides && !wide;
        let options = if wide {
            options.with_layout(self.axis)
        } else {
            *options
        };
        let title = h_flex()
            .gap(space::SIBLING)
            .child(Label::new(self.at.label.clone()).text_sm())
            .when(self.overridden, |row| {
                row.child(Tag::secondary().small().child("Override"))
            });
        let description = self.description.clone().map(|text| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
        });
        let lines = self.lines.iter().enumerate();
        let about = v_flex()
            .min_w_0()
            .map(|this| if beside { this.flex_1() } else { this.w_full() })
            .child(title)
            .children(description)
            .children(lines.map(|(ix, line)| self.at.line(ix, line, cx)));
        let setting = &self.at.setting;
        let problem_id = format!("setting-{}-problem", setting.key).into();
        let field = v_flex()
            .gap(space::PART)
            .min_w_0()
            .when(beside, gpui_kit::Styled::items_end)
            .when(wide, gpui_kit::Styled::flex_1)
            .child((self.control)(&options, window, cx))
            .children(problem_text(setting, problem_id, CONTROL_REMS, cx));
        let field = h_flex()
            .gap(space::SIBLING)
            .min_w_0()
            .child(field)
            .children(self.menu.as_ref().map(|menu| menu()));
        if beside {
            h_flex()
                .w_full()
                .justify_between()
                .gap_3()
                .child(about)
                .child(field.flex_shrink_0())
        } else {
            let field = field.when(wide, gpui_kit::Styled::w_full);
            v_flex().w_full().gap_3().child(about).child(field)
        }
    }
}

impl At {
    /// One [`Line`], with its buttons.
    fn line(&self, ix: usize, line: &Line, cx: &App) -> Div {
        let color = if line.warns {
            cx.theme().warning
        } else {
            cx.theme().muted_foreground
        };
        let key = &self.setting.key;
        let icon = line
            .icon
            .map(|icon| Icon::new(icon).small().flex_shrink_0().text_color(color));
        let text = h_flex()
            .id(SharedString::from(format!("setting-{key}-line-{ix}")))
            .test_support()
            .aria_label(line.text.clone())
            .min_w_0()
            .gap(space::PART)
            .text_sm()
            .text_color(color)
            .children(icon)
            .child(div().min_w_0().child(line.text.clone()));
        h_flex()
            .flex_wrap()
            .gap(space::SIBLING)
            .child(text)
            .children(line.answers.iter().map(|answer| self.button(answer)))
    }

    fn button(&self, answer: &Answer) -> AnyElement {
        let key = &self.setting.key;
        let machines = answer.does.machines().iter().map(ToString::to_string);
        let machines = machines.collect::<Vec<_>>().join("-");
        let id = SharedString::from(format!("{}-{key}-{machines}", answer.does.id()));
        if let Does::Update(machine) = &answer.does {
            return UpdateRho::new(&id, machine).into_any_element();
        }
        let name = answer.label();
        let (at, answer) = (self.clone(), answer.clone());
        Button::new(id)
            .outline()
            .small()
            .label(name.clone())
            .accessibility_label(format!("{name}: {}, {}", self.label, answer.on))
            .disabled(self.busy)
            .on_click(move |_, window, cx| {
                let _ = at.view.update(cx, |this, cx| {
                    this.answer_line(&answer, &at.setting, window, cx);
                });
            })
            .into_any_element()
    }
}

/// One value a conflict is settled on.
struct Choice {
    offer: Offer,
    /// How it reads beside the others.
    text: String,
    /// What picking it opens instead, where all it is still to do is to be
    /// approved: the review of the first machine that waits for that.
    review: Option<Answer>,
    /// Whether picking it opens a question first.
    asks: bool,
}

/// Each of `offers` for the group of `row`, whose `lines` have the reviews.
fn choices(shared: &SharedChanges, row: &Row, offers: Offers, lines: &[Line]) -> Vec<Choice> {
    let Some(reading) = shared.describes(&row.item) else {
        return Vec::new();
    };
    let values: Vec<_> = offers
        .values
        .iter()
        .map(|offer| offer.value.clone())
        .collect();
    let values: Vec<_> = values.iter().collect();
    let answers = lines.iter().flat_map(|line| &line.answers);
    let waits = |answer: &&Answer| matches!(&answer.does, Does::Review(id) if offers.unanswered.contains(id));
    let reviews: Vec<&Answer> = answers.filter(waits).collect();
    let is_only_that = reviews.len() == offers.unanswered.len();
    let choice = |offer: Offer| {
        let is_shared = matches!(&row.shared, Shared::Value(side) if side.value == offer.value);
        let review = reviews.first().filter(|_| is_shared && is_only_that);
        Choice {
            text: differing_text(reading, row, &offer.value, &values),
            asks: review.is_some() || shared.asks_to_pick(&row.item, &offer.value, &offers.on),
            review: review.map(|review| (*review).clone()),
            offer,
        }
    };
    offers.values.into_iter().map(choice).collect()
}

/// The values of a conflict, each beside the machines that have it. A pick
/// changes the machines `on`, each from what it has.
fn offered(at: At, choices: Vec<Choice>, on: Vec<(MachineId, SharedValue)>) -> Control {
    Box::new(move |_, _, cx| {
        let muted = cx.theme().muted_foreground;
        let row = |(ix, choice): (usize, &Choice)| {
            let (view, setting) = (at.view.clone(), at.setting.clone());
            let (value, on) = (choice.offer.value.clone(), on.clone());
            let review = choice.review.clone();
            let from = choice.offer.from.join(", ");
            let opens = if choice.asks { "…" } else { "" };
            let name = format!("{}{opens}", use_words(&choice.text));
            let says = format!("{from}: {}", choice.text);
            let id = format!("setting-{}-use-{ix}", setting.key);
            let button = Button::new(SharedString::from(id))
                .outline()
                .small()
                .label(format!("{}{opens}", use_verb(&choice.text)))
                .accessibility_label(format!("{name}, from {from}"))
                .disabled(at.busy)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if let Some(review) = &review {
                            this.answer_line(review, &setting, window, cx);
                            return;
                        }
                        this.rho.shared.update(cx, |shared, cx| {
                            shared.pick(&setting.key, value.clone(), on.clone(), cx);
                        });
                    });
                });
            h_flex()
                .justify_end()
                .gap(space::SIBLING)
                .child(
                    div()
                        .min_w_0()
                        // Longer ones wrap, to leave the setting's name its room.
                        .max_w(rems(CONTROL_REMS))
                        .text_sm()
                        .text_color(muted)
                        .child(says),
                )
                .child(button)
        };
        v_flex()
            .max_w_full()
            .gap(space::PART)
            .children(choices.iter().enumerate().map(row))
            .into_any_element()
    })
}

/// The menu at a setting of all machines, which adds an override on one of
/// `machines`; one that doesn't answer can't take it.
fn override_menu(
    view: WeakEntity<SettingsView>,
    spec: &SettingSpec,
    machines: Vec<(MachineId, SharedString, bool)>,
) -> Menu {
    let (key, label) = (spec.key.clone(), spec.label.clone());
    Box::new(move || {
        let (view, key, machines) = (view.clone(), key.clone(), machines.clone());
        Button::new(SharedString::from(format!("setting-{key}-menu")))
            .ghost()
            .small()
            .icon(Lucide::Ellipsis)
            .accessibility_label(format!("More: {label}"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let (view, key, machines) = (view.clone(), key.clone(), machines.clone());
                menu.submenu_with_icon(
                    Some(Icon::new(Lucide::Plus)),
                    "Add override…",
                    window,
                    cx,
                    move |menu, window, _| {
                        let menu = menus::fit(menu, window);
                        machines.iter().fold(menu, |menu, (machine, name, awake)| {
                            let (view, key, machine) = (view.clone(), key.clone(), machine.clone());
                            menu.item(PopupMenuItem::new(name.clone()).disabled(!awake).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.override_on(machine.clone(), &key, cx);
                                    });
                                },
                            ))
                        })
                    },
                )
            })
            .into_any_element()
    })
}
