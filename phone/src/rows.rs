//! The sidebar below the home header. Search never changes the saved folds.

mod moves;

use crate::design::{BODY, Icon, PART, SIBLING, SMALL, added, icon, ink, quiet, removed};
use crate::{live::Live, search::Filter};
use nsh_base::{button, theme};
use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{
    BridgeRefusal, ConnectionFailure, ConnectionState, ListBotKind, ListFold, ListItem, ListRow,
    ListToggle, Mark, MarkKind, SectionHeader,
};

pub(crate) const WARNING: AdaptiveColor = AdaptiveColor::rgb(0xa35a00, 0xffbd68);

#[derive(Clone, PartialEq)]
enum Line {
    Heading(String, u32, bool, Option<ListToggle>),
    Session(u32, bool, Option<rho_mobile_core::InboxActivity>),
    More(u32, ListToggle),
}

/// What a home row is built of. The rest of its record is read where it
/// shows, so that news of a session draws no row anew, its project's icon with
/// it.
#[derive(Clone, PartialEq)]
enum Shown {
    Line(Line),
    Session {
        /// The record without what a turn changes.
        fixed: Box<ListRow>,
        compact: bool,
        movable: bool,
        agents: bool,
    },
}

impl Shown {
    fn session(row: &ListRow, compact: bool, agents: bool) -> Self {
        Self::Session {
            movable: !row.moves.is_empty() && !row.heard_only,
            compact,
            agents,
            fixed: Box::new(ListRow {
                title: String::new(),
                plain_title: String::new(),
                status: None,
                wakes: None,
                finished: false,
                updated: None,
                moves: Vec::new(),
                ..row.clone()
            }),
        }
    }
}

/// The record a row shows now.
#[derive(Clone, Copy)]
struct Current(Memo<Option<ListRow>>);

impl Current {
    fn read<T: Default>(self, read: impl Fn(&ListRow) -> T) -> T {
        self.0
            .with(|row| row.as_ref().map(read).unwrap_or_default())
    }
}

type Agents = Memo<Option<(rho_mobile_core::InboxActivity, Option<ListRow>)>>;

pub fn rows(
    query: Signal<String>,
    filter: Signal<Option<Filter>>,
    open: impl Fn(ListRow) + Copy + 'static,
    controls: Signal<Points>,
) -> impl IntoElement {
    let live = use_context::<Live>().unwrap();
    let folded = signal(false);
    let now = minute_clock();
    let lines = computed(move || {
        let filter = filter.get();
        let searching = !query.get().is_empty();
        live.sessions.with(|listing| {
            let mut lines = Vec::new();
            if !searching && let Some(Filter::Project(name)) = &filter {
                let mut activities = vec![None; listing.rows.len()];
                for line in listing.sections.iter().flat_map(|section| &section.lines) {
                    match &line.item {
                        ListItem::Lead { row, activity, .. } => {
                            activities[*row as usize] = Some(activity);
                        }
                        ListItem::Session { row, activity, .. } => {
                            activities[*row as usize] = activity.as_ref();
                        }
                        _ => (),
                    }
                }
                return listing
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.projects.contains(name))
                    .map(|(i, row)| {
                        (
                            format!("{}:{}", row.machine, row.id),
                            Line::Session(i as u32, false, activities[i].cloned()),
                        )
                    })
                    .collect();
            }
            for section in &listing.sections {
                let mut compact = false;
                if !searching && section.id != "bots" {
                    let header = section.header.as_ref().unwrap_or(&SectionHeader::Sessions);
                    let (name, count, closed, toggle) = match header {
                        SectionHeader::Sessions => {
                            ("Sessions", section.lines.len() as u32, folded.get(), None)
                        }
                        SectionHeader::Leads {
                            count,
                            fold,
                            toggle,
                            ..
                        } => (
                            "Leads",
                            *count,
                            *fold == ListFold::Closed,
                            Some(toggle.clone()),
                        ),
                        SectionHeader::Shelf {
                            label,
                            count,
                            fold,
                            toggle,
                            ..
                        } => {
                            compact = true;
                            (
                                label.as_str(),
                                *count,
                                *fold == ListFold::Closed,
                                Some(toggle.clone()),
                            )
                        }
                    };
                    lines.push((
                        section.id.clone(),
                        Line::Heading(name.into(), count, closed, toggle),
                    ));
                    if closed {
                        continue;
                    }
                }
                for line in &section.lines {
                    let kind = match &line.item {
                        ListItem::Lead { row, .. }
                        | ListItem::Session { row, .. }
                        | ListItem::Shelved { row } => {
                            let record = &listing.rows[*row as usize];
                            if let Some(Filter::Project(name)) = &filter
                                && !record.projects.contains(name)
                            {
                                continue;
                            }
                            Line::Session(
                                *row,
                                compact,
                                match &line.item {
                                    ListItem::Lead { activity, .. } => Some(activity.clone()),
                                    ListItem::Session { activity, .. } => activity.clone(),
                                    _ => None,
                                },
                            )
                        }
                        ListItem::More { count, toggle } => Line::More(*count, toggle.clone()),
                    };
                    lines.push((line.id.clone(), kind));
                }
            }
            lines
        })
    });
    let actions = moves::Actions::new(live);
    let list = list(
        move || lines.with(Vec::len),
        move |at| {
            let chat = computed(move || {
                let (index, activity) = lines.with(|lines| match &lines.get(at.index())?.1 {
                    Line::Session(i, _, activity) => Some((*i, activity.clone())),
                    _ => None,
                })?;
                live.sessions.with(|list| {
                    let row = list.rows.get(index as usize)?;
                    matches!(row.bot, Some(ListBotKind::Chat { .. }))
                        .then(|| (row.clone(), activity))
                })
            });
            let identity = computed(move || {
                chat.with(|chat| {
                    chat.as_ref()
                        .map(|(row, _)| (row.machine.clone(), row.id.clone()))
                })
            });
            let line =
                computed(move || lines.with(|l| l.get(at.index()).map(|(_, line)| line.clone())));
            let current = Current(computed(move || {
                line.with(|line| match line {
                    Some(Line::Session(i, ..)) => {
                        live.sessions.with(|s| s.rows.get(*i as usize).cloned())
                    }
                    _ => None,
                })
            }));
            let agents = computed(move || {
                let Some(Line::Session(_, _, activity)) = line.get() else {
                    return None;
                };
                if activity.is_none() && !matches!(filter.get(), Some(Filter::Project(_))) {
                    return None;
                }
                live.sessions.with(|_| ());
                crate::agents::activity(live, &current.0.get()?, activity)
            });
            let shown = computed(move || match line.get()? {
                Line::Session(_, compact, _) => {
                    let agents = agents.with(Option::is_some);
                    current
                        .0
                        .with(|row| Some(Shown::session(row.as_ref()?, compact, agents)))
                }
                line => Some(Shown::Line(line)),
            });
            dynamic(move || {
                if identity.get().is_some() {
                    let stacked = font_scale() > 1.3;
                    let row = if stacked {
                        view()
                    } else {
                        view().flex_row().items_center()
                    };
                    let name = bot(chat, open);
                    return row
                        .child(if stacked { name } else { name.flex_1() })
                        .child(dynamic(move || {
                            let (row, activity) = chat.get()?;
                            if activity.is_some()
                                || matches!(filter.get(), Some(Filter::Project(_)))
                            {
                                let agents = crate::agents::activity(live, &row, activity)?;
                                let badge = crate::agents::badge(&row, agents, now);
                                Some(if stacked { badge.pl_4() } else { badge })
                            } else {
                                None
                            }
                        }));
                }
                let client = live.client.get();
                let mut cell = view();
                match shown.get() {
                    Some(Shown::Line(Line::Heading(name, count, closed, toggle))) => {
                        cell = cell.child(heading(name, count, closed, move || match &toggle {
                            Some(toggle) => client.toggle(toggle),
                            None => folded.update(|f| *f = !*f),
                        }))
                    }
                    Some(Shown::Line(Line::More(count, toggle))) => {
                        cell = cell.child(
                            button()
                                .min_h(scale(px(44.)))
                                .px_4()
                                .on_press(move || client.toggle(&toggle))
                                .child(
                                    text(format!("More · {count}"))
                                        .text_size(SMALL)
                                        .line_height(px(20.))
                                        .text_color(quiet),
                                ),
                        )
                    }
                    Some(Shown::Session {
                        fixed,
                        compact,
                        movable,
                        agents: has_agents,
                    }) => {
                        let row = actions.row(
                            (fixed.machine.clone(), fixed.id.clone()),
                            movable,
                            current,
                        );
                        let look = Look {
                            compact,
                            agents: has_agents.then_some(agents),
                        };
                        cell = session(row, live, *fixed, look, current, open, now);
                    }
                    Some(Shown::Line(Line::Session(..))) | None => (),
                }
                cell
            })
        },
    )
    .keys(move || lines.with(|lines| lines.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()))
    .estimated_item_size(scale(px(60.)))
    .content_padding_bottom(move || keyboard_height() + controls.get() + actions.height.get())
    .flex_1()
    .content_padding_top(px(4.))
    .fading_edge_length(|| nsh_core::FadingEdge {
        start: px(12.),
        end: px(0.),
    })
    .test_id("home-list");
    view()
        .flex_1()
        .pl(|| safe_area().left)
        .pr(|| safe_area().right)
        .child(list)
        .child(actions.sheet())
        .child(crate::agents::sheet_for(None))
        .child(actions.feedback(controls))
}

fn scale(size: Points) -> Points {
    size * font_scale().max(1.)
}

fn heading(
    name: String,
    count: u32,
    folded: bool,
    toggle: impl Fn() + 'static,
) -> impl IntoElement {
    let arrow = if folded { Icon::Folded } else { Icon::Open };
    button()
        .accessibility_label(name.clone())
        .on_press(toggle)
        .min_h(px(44.))
        .pt(px(14.))
        .px(px(16.0))
        .flex_row()
        .items_center()
        .gap(PART)
        .child(
            text(format!("{name} · {count}"))
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(quiet),
        )
        .child(icon(arrow, 12. * font_scale(), quiet))
}

fn bot(
    chat: Memo<Option<(ListRow, Option<rho_mobile_core::InboxActivity>)>>,
    open: impl Fn(ListRow) + 'static,
) -> nsh_base::ButtonElement {
    let name = move || {
        chat.with(|chat| {
            chat.as_ref()
                .map(|(row, _)| row.title.clone())
                .unwrap_or_default()
        })
    };
    let face = move || {
        chat.with(
            |chat| match chat.as_ref().and_then(|(row, _)| row.bot.as_ref()) {
                Some(ListBotKind::Chat { face, look, .. }) => {
                    crate::portrait::Portrait::from_bot(*face, look.as_ref())
                }
                _ => Default::default(),
            },
        )
    };
    button()
        .accessibility_label(move || Some(SharedString::from(name())))
        .on_press(move || {
            if let Some((row, _)) = chat.get_untracked() {
                open(row)
            }
        })
        .min_h(px(60.))
        .px(px(16.0))
        .flex_row()
        .items_center()
        .gap(px(10.))
        .child(
            view()
                .size(px(48.0))
                .flex_shrink_0()
                .child(crate::portrait::still(FACE_PIXELS, face)),
        )
        .child(
            text(name)
                .font_weight(FontWeight::MEDIUM)
                .text_size(BODY)
                .line_height(px(22.))
                .text_color(ink)
                .truncate()
                .flex_1(),
        )
        .child(when(
            move || {
                chat.with(|chat| {
                    matches!(
                        chat.as_ref().and_then(|(row, _)| row.bot.as_ref()),
                        Some(ListBotKind::Chat { unread: true, .. })
                    )
                })
            },
            || {
                view()
                    .size(SIBLING)
                    .rounded(PART)
                    .bg(|| theme().ring)
                    .label("Unread")
            },
        ))
}

/// A face is drawn once at this size, for 48 points at three pixels each, and
/// shared by every smaller place.
const FACE_PIXELS: u32 = 144;

struct Look {
    compact: bool,
    agents: Option<Agents>,
}

fn session(
    row: View,
    live: Live,
    fixed: ListRow,
    Look { compact, agents }: Look,
    current: Current,
    open: impl Fn(ListRow) + 'static,
    now: Signal<std::time::SystemTime>,
) -> View {
    let stacked = font_scale() > 1.3;
    let title = move || current.read(|row| row.title.clone());
    let row = row
        .label(title)
        .on_press(move || {
            if let Some(row) = current.0.get_untracked() {
                open(row)
            }
        })
        .px(px(16.0));
    let title = text(title)
        .text_size(BODY)
        .line_height(px(22.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink)
        .truncate();
    let mark = row_mark(live, &fixed, true);
    let state = move || {
        let (status, updated) = current.read(|row| (row.status.clone(), row.updated));
        self::status(status.as_ref(), updated, now)
    };
    if compact {
        let mounted = std::time::SystemTime::now();
        let trailing = dynamic(move || {
            let Some(wakes) = current.read(|row| row.wakes) else {
                return state().into_element();
            };
            let seconds = wakes - unix(now.get().max(mounted));
            if seconds <= 0 {
                return state().into_element();
            }
            view()
                .flex_row()
                .items_center()
                .gap(PART)
                .child(
                    image(asset!("rows/snooze.svg"))
                        .size(scale(SMALL))
                        .tint_color(quiet),
                )
                .child(
                    text(remaining(seconds))
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(quiet),
                )
                .into_element()
        });
        let name = view()
            .flex_row()
            .items_center()
            .gap(SIBLING)
            .children(mark.map(|badge| view().opacity(0.4).child(badge)))
            .child(title.flex_1());
        let row = row.min_h(px(44.));
        return if stacked {
            row.child(name).child(trailing)
        } else {
            row.flex_row()
                .items_center()
                .gap(SIBLING)
                .child(name.flex_1())
                .child(trailing)
        };
    }
    let asks = agents.map(|_| {
        dynamic(move || {
            current
                .read(|row| row.status.clone())
                .filter(|mark| matches!(mark.kind, MarkKind::NeedsYou | MarkKind::Asking))
                .map(|mark| {
                    image(asset!("rows/info.svg"))
                        .size(scale(SMALL))
                        .tint_color(WARNING)
                        .label(mark.word)
                })
        })
    });
    let id = fixed.machine;
    let machine = move || {
        live.machines()
            .with(|m| {
                m.iter()
                    .find(|m| m.saved.id == id)
                    .map(|m| m.saved.label.clone())
            })
            .unwrap_or_else(|| id.clone())
    };
    let project = !fixed.project_names.is_empty();
    let badge_width = (agents.is_some() && !stacked).then(|| signal(px(0.)));
    let mut row = row
        .min_h(px(60.))
        .py(px(8.))
        .flex_col()
        .justify_center()
        .gap(px(2.))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .children(fixed.pinned.then(|| {
                    image(asset!("rows/pin.svg"))
                        .size(scale(SMALL))
                        .tint_color(|| theme().primary)
                }))
                .children(asks)
                .child(title.flex_1()),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(7.))
                .pr(move || badge_width.map_or(px(0.), |width| width.get()))
                .children(mark)
                .children(project.then(|| {
                    text(fixed.project_names)
                        .max_w(relative(1. / 3.))
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(quiet)
                        .truncate()
                }))
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .gap(PART)
                        .pl(if project { px(3.) } else { px(0.) })
                        .child(
                            image(asset!("rows/laptop.svg"))
                                .flex_shrink_0()
                                .size(scale(SMALL))
                                .tint_color(quiet),
                        )
                        .child(
                            text(machine)
                                .flex_1()
                                .text_size(SMALL)
                                .line_height(px(20.))
                                .text_color(quiet)
                                .truncate(),
                        ),
                )
                .children((!stacked && agents.is_none()).then(|| dynamic(state))),
        );
    if let Some(agents) = agents {
        let badge = move || {
            let row = current.0.get()?;
            Some(crate::agents::badge(&row, agents.get()?, now))
        };
        let Some(width) = badge_width else {
            return view()
                .child(row)
                .child(dynamic(move || badge().map(|badge| badge.pl_4())));
        };
        // Only metadata gives up space. The transparent top of the target can span the title.
        let target = view()
            .absolute()
            .right(px(0.))
            .top(px(0.))
            .bottom(px(0.))
            .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width))
            .child(dynamic(move || {
                badge().map(|badge| badge.flex_1().pt(px(22.) * font_scale() + px(2.)))
            }));
        return view().child(row).child(target);
    }
    if stacked {
        row = row.child(dynamic(state));
    }
    row
}

fn session_mark(live: Live, record: &ListRow) -> Option<impl IntoElement + use<>> {
    row_mark(live, record, false)
}

fn row_mark(live: Live, record: &ListRow, home: bool) -> Option<impl IntoElement + use<>> {
    record.projects.first().map(|name| {
        project_badge(
            home,
            live,
            name,
            record
                .first_project_root
                .as_deref()
                .map(|root| (record.machine.as_str(), root)),
        )
    })
}

pub(crate) fn project_mark(
    live: Live,
    name: &str,
    project: Option<(&str, &str)>,
) -> impl IntoElement + use<> {
    project_badge(false, live, name, project)
}

/// What leads a session's name in a line of text.
#[derive(Clone, PartialEq)]
pub(crate) enum Lead {
    Bot(crate::portrait::Portrait),
    Channel,
    Project {
        machine: String,
        name: String,
        root: Option<String>,
    },
    Session,
}

impl Lead {
    /// Of a session as Home lists it, if it does.
    pub(crate) fn of(row: Option<&ListRow>) -> Self {
        let Some(row) = row else {
            return Self::Session;
        };
        match (&row.bot, row.projects.first()) {
            (Some(ListBotKind::Chat { face, look, .. }), _) => {
                Self::Bot(crate::portrait::Portrait::from_bot(*face, look.as_ref()))
            }
            (Some(ListBotKind::Channel { .. }), _) => Self::Channel,
            (None, Some(name)) => Self::Project {
                machine: row.machine.clone(),
                name: name.clone(),
                root: row.first_project_root.clone(),
            },
            (None, None) => Self::Session,
        }
    }

    pub(crate) fn draw(self, live: Live) -> AnyElement {
        let side = scale(px(18.));
        let glyph = |which| icon(which, side.0, quiet).into_element();
        match self {
            Self::Bot(portrait) => view()
                .size(side)
                .flex_shrink_0()
                .child(crate::portrait::still(FACE_PIXELS, move || portrait))
                .into_element(),
            Self::Channel => glyph(Icon::Hash),
            Self::Session => glyph(Icon::Sessions),
            Self::Project {
                machine,
                name,
                root,
            } => project_badge(
                true,
                live,
                &name,
                root.as_deref().map(|root| (machine.as_str(), root)),
            )
            .into_element(),
        }
    }
}

fn project_badge(
    home: bool,
    live: Live,
    name: &str,
    project: Option<(&str, &str)>,
) -> impl IntoElement + use<> {
    let client = live.client.get();
    let scheme = if dark() {
        rho_mobile_core::IconScheme::Dark
    } else {
        rho_mobile_core::IconScheme::Light
    };
    let badge = project.and_then(|(machine, root)| client.project_badge(machine, root, scheme));
    let art = signal(badge.as_ref().and_then(|badge| badge.current()));
    if let Some(badge) = badge {
        spawn(badge.watch(move |pixels| art.set(pixels)));
    }
    let name = name.to_owned();
    dynamic(move || {
        project_tile(
            home,
            &name,
            art.get()
                .map(|(w, h, rgba)| ImageSrc::from(crate::images::still(w, h, &rgba))),
        )
    })
}

fn project_tile(home: bool, name: &str, art: Option<ImageSrc>) -> impl IntoElement + use<> {
    let tile = view()
        .size(scale(px(18.0)))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(scale(PART))
        .border(if home { px(0.) } else { px(1.) })
        .border_color(|| theme().border);
    if let Some(src) = art {
        return tile.child(
            image(src)
                .size(scale(px(16.0)))
                .object_fit(nsh_core::ResizeMode::Contain),
        );
    }
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty());
    let first = words.next().unwrap_or("?");
    let last = words
        .next()
        .and_then(|w| w.chars().next())
        .or_else(|| first.chars().last())
        .unwrap();
    let letters = format!("{}{last}", first.chars().next().unwrap()).to_uppercase();
    let hash = letters.bytes().fold(14695981039346656037u64, |h, c| {
        (h ^ u64::from(c)).wrapping_mul(1099511628211)
    });
    let (light, dark) = PALETTE[(hash % 12) as usize];
    let color = AdaptiveColor::rgb(light, dark);
    let letters = text(letters)
        .text_size(px(9.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color);
    tile.bg(color.opacity(if home { 0.12 } else { 0.06 }))
        .border_color(color.opacity(0.2))
        .child(if home {
            letters.line_height(px(12.))
        } else {
            letters
        })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StatusPlace {
    Standard,
    Home,
    Agents,
}

pub(crate) fn status(
    mark: Option<&Mark>,
    updated: Option<i64>,
    now: Signal<std::time::SystemTime>,
) -> impl IntoElement + use<> {
    state(mark, updated, now, StatusPlace::Home)
}

pub(crate) fn visible_mark(mark: Option<&Mark>) -> Option<&Mark> {
    mark.filter(|mark| mark.kind != MarkKind::Idle)
}

pub(crate) fn state(
    mark: Option<&Mark>,
    updated: Option<i64>,
    now: Signal<std::time::SystemTime>,
    place: StatusPlace,
) -> impl IntoElement + use<> {
    if let Some(mark) = visible_mark(mark) {
        return mark_view(mark.kind, mark.word.clone(), place).into_element();
    }
    let Some(updated) = updated else {
        return view().into_element();
    };
    let time = text(move || age(updated, now.get()))
        .text_size(SMALL)
        .text_color(quiet);
    if place != StatusPlace::Standard {
        time.line_height(px(20.))
    } else {
        time
    }
    .into_element()
}

pub(crate) fn status_mark(kind: MarkKind, label: String) -> impl IntoElement {
    mark_view(kind, label, StatusPlace::Standard)
}

fn mark_view(kind: MarkKind, label: String, place: StatusPlace) -> impl IntoElement {
    use MarkKind::*;
    let home = place != StatusPlace::Standard;
    let (glyph, color) = match kind {
        Working | CiRunning => (Some(asset!("rows/circle-dashed.svg")), quiet()),
        Waiting | Queued => (Some(asset!("rows/hourglass.svg")), quiet()),
        NeedsYou | CantRestore => (Some(asset!("rows/info.svg")), WARNING),
        Asking => (
            Some(asset!("rows/chat.svg")),
            if home { WARNING } else { theme().primary },
        ),
        Failed | CiFailing | Conflicts => (Some(asset!("icons/circle-x.svg")), removed()),
        Stopped | Closed => (Some(asset!("icons/circle-x.svg")), quiet()),
        Done | CiPassed | Merged | Ready => (Some(asset!("rows/circle-check.svg")), added()),
        Finished => (Some(asset!("rows/circle-check.svg")), quiet()),
        Watching | CiUnknown | Draft | Open => (Some(asset!("rows/info.svg")), quiet()),
        Idle => (None, quiet()),
    };
    let glyph = glyph.filter(|_| place != StatusPlace::Agents);
    let label = text(label).text_size(SMALL).text_color(color);
    view()
        .flex_row()
        .items_center()
        .gap(if home { PART } else { scale(PART) })
        .flex_shrink_0()
        .children(glyph.map(|asset| image(asset).size(scale(SMALL)).tint_color(color)))
        .child(if home {
            label.line_height(px(20.))
        } else {
            label
        })
}

pub(crate) fn minute_clock() -> Signal<std::time::SystemTime> {
    let now = signal(std::time::SystemTime::now());
    effect(move || {
        if lifecycle() == nsh_core::platform::Lifecycle::Active {
            let refresh = move || now.set(std::time::SystemTime::now());
            refresh();
            set_interval(std::time::Duration::from_secs(60), refresh);
        }
    });
    now
}

fn remaining(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    match minutes {
        1 => "1 minute".into(),
        60 => "1 hour".into(),
        1440 => "1 day".into(),
        n if n % 60 == 0 => format!("{} hours", n / 60),
        n if n > 60 => format!("{}h {}m", n / 60, n % 60),
        n => format!("{n} minutes"),
    }
}

fn unix(now: std::time::SystemTime) -> i64 {
    now.duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) fn age(updated: i64, now: std::time::SystemTime) -> String {
    let seconds = unix(now).saturating_sub(updated);
    match seconds {
        ..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

pub(crate) fn failure_reason(failure: &ConnectionFailure) -> &'static str {
    use ConnectionFailure::*;
    match failure {
        Refused(BridgeRefusal::NoToken) => "Token missing",
        Refused(BridgeRefusal::Keychain(_)) => "Keychain locked",
        Refused(BridgeRefusal::Token) => "Token refused",
        Refused(BridgeRefusal::Certificate { .. }) => "Certificate refused",
        Refused(BridgeRefusal::Host { .. }) => "Host refused",
        Refused(_) => "Untrusted network",
        OlderDaemon { .. } | OlderRho => "Update rho",
        NewerDaemon => "Update app",
        Stopped => "Stopped",
        _ => "Unreachable",
    }
}

pub fn connections(live: Live) -> impl IntoElement {
    dynamic(move || {
        live.machines().with(|machines| {
            view()
                .pl(|| safe_area().left)
                .pr(|| safe_area().right)
                .children(machines.iter().filter_map(|machine| {
                    use ConnectionState::*;
                    let name = &machine.saved.label;
                    let label = match &machine.state {
                        Connected
                            if live
                                .unreadable_bots
                                .with(|ids| ids.contains(&machine.saved.id)) =>
                        {
                            return Some(
                                crate::design::notice(
                                    asset!("rows/info.svg"),
                                    || WARNING,
                                    text(format!("Can't read bots on {name}.")),
                                )
                                .px(px(16.))
                                .into_element(),
                            );
                        }
                        Connected | Suspended => return None,
                        Connecting => format!("Connecting to {name}"),
                        Reconnecting | Stalled => format!("Reconnecting to {name}"),
                        ConnectionState::Failed { failure } => {
                            let reason = failure_reason(failure);
                            format!("{name} · {reason}")
                        }
                    };
                    Some(offline_notice(label, live).into_element())
                }))
        })
    })
}

fn offline_notice(label: String, live: Live) -> impl IntoElement {
    button()
        .on_press(move || live.retry())
        .min_h(scale(px(60.0)))
        .flex_row()
        .items_center()
        .px(px(16.))
        .gap(scale(SIBLING))
        .child(
            image(asset!("rows/circle-dashed.svg"))
                .size(scale(px(16.)))
                .tint_color(quiet),
        )
        .child(
            text(label)
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(quiet)
                .flex_1(),
        )
        .child(
            image(asset!("rows/rotate-cw.svg"))
                .size(scale(px(18.)))
                .tint_color(quiet),
        )
}

// ProjectBadge foreground in sRGB: OKLCH (0.50, 0.145) and (0.82, 0.11), every 30°.
const PALETTE: [(u32, u32); 12] = [
    (0xa13760, 0xffa6c1),
    (0xa63a2d, 0xffa99a),
    (0x9c4900, 0xf9b379),
    (0x835c00, 0xe0c16d),
    (0x5a6e00, 0xbbcf7c),
    (0x007932, 0x8fd89e),
    (0x007c66, 0x68dcc7),
    (0x007790, 0x60d8eb),
    (0x006aac, 0x7eceff),
    (0x445ab5, 0xa8c1ff),
    (0x714ba8, 0xcfb4ff),
    (0x8f3e8a, 0xedaae6),
];
