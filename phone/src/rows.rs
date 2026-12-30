//! The sidebar below the home header. Search never changes the saved folds.

mod moves;

use crate::design::{BODY, Icon, PART, SIBLING, SMALL, added, icon, quiet, removed};
use crate::{live::Live, search::Filter};
use nsh_base::{button, theme};
use nsh_core::{element::ImageSrc, prelude::*};
use rho_mobile_core::{
    BridgeRefusal, ConnectionFailure, ConnectionState, ListBotKind, ListFold, ListItem, ListRow,
    ListToggle, Mark, MarkKind, SectionHeader,
};

const TITLE: AdaptiveColor = AdaptiveColor::rgb(0x303341, 0xdbdde5);
pub(crate) const WARNING: AdaptiveColor = AdaptiveColor::rgb(0xa35a00, 0xffbd68);

#[derive(Clone, PartialEq)]
enum Line {
    Heading(String, u32, bool, Option<ListToggle>),
    Session(u32, bool, Option<rho_mobile_core::InboxActivity>),
    More(u32, ListToggle),
}

pub fn rows(
    query: Signal<String>,
    filter: Signal<Option<Filter>>,
    open: impl Fn(ListRow) + Copy + 'static,
    controls: Signal<Points>,
    scrolled: Signal<bool>,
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
            dynamic(move || {
                if identity.get().is_some() {
                    return view()
                        .flex_row()
                        .items_center()
                        .child(bot(chat, open))
                        .child(dynamic(move || {
                            let (row, activity) = chat.get()?;
                            if activity.is_some()
                                || matches!(filter.get(), Some(Filter::Project(_)))
                            {
                                crate::agents::activity(live, &row, activity)
                            } else {
                                None
                            }
                        }));
                }
                let line = lines.with(|l| l.get(at.index()).map(|(_, line)| line.clone()));
                let client = live.client.get();
                let mut cell = view();
                match line {
                    Some(Line::Heading(name, count, closed, toggle)) => {
                        cell = cell.child(heading(name, count, closed, move || match &toggle {
                            Some(toggle) => client.toggle(toggle),
                            None => folded.update(|f| *f = !*f),
                        }))
                    }
                    Some(Line::More(count, toggle)) => {
                        cell = cell.child(
                            button()
                                .min_h(scale(px(44.)))
                                .px_4()
                                .on_press(move || client.toggle(&toggle))
                                .child(text(format!("More · {count}")).text_color(quiet)),
                        )
                    }
                    Some(Line::Session(i, compact, activity)) => {
                        if let Some(row) = live.sessions.with(|s| s.rows.get(i as usize).cloned()) {
                            let label = live
                                .machines()
                                .with(|m| {
                                    m.iter()
                                        .find(|m| m.saved.id == row.machine)
                                        .map(|m| m.saved.label.clone())
                                })
                                .unwrap_or_else(|| row.machine.clone());
                            let badge = if activity.is_some()
                                || matches!(filter.get(), Some(Filter::Project(_)))
                            {
                                crate::agents::activity(live, &row, activity)
                            } else {
                                None
                            };
                            let content =
                                session(row, label, compact, open, now, actions, badge.is_some());
                            cell = cell
                                .flex_row()
                                .items_center()
                                .child(content)
                                .children(badge);
                        }
                    }
                    None => (),
                }
                cell
            })
        },
    )
    .keys(move || lines.with(|lines| lines.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()))
    .estimated_item_size(scale(px(60.)))
    .content_padding_bottom(move || keyboard_height() + controls.get() + actions.height.get())
    .flex_1()
    .test_id("home-list")
    .on_scroll(move |event: &ScrollEvent| scrolled.set(event.offset.y > Points::ZERO));
    view()
        .flex_1()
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
        .min_h(scale(px(44.0)))
        .px(px(16.0))
        .flex_row()
        .items_center()
        .gap(scale(PART))
        .child(
            text(format!("{name} · {count}"))
                .text_size(SMALL)
                .text_color(quiet),
        )
        .child(icon(arrow, 12. * font_scale(), quiet))
}

fn bot(
    chat: Memo<Option<(ListRow, Option<rho_mobile_core::InboxActivity>)>>,
    open: impl Fn(ListRow) + 'static,
) -> impl IntoElement {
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
        .flex_1()
        .accessibility_label(move || Some(SharedString::from(name())))
        .on_press(move || {
            if let Some((row, _)) = chat.get_untracked() {
                open(row)
            }
        })
        .min_h(scale(px(60.0)))
        .px(px(16.0))
        .flex_row()
        .items_center()
        .gap(scale(SIBLING))
        .child(
            view()
                .size(scale(px(48.0)))
                .child(crate::portrait::still(144, face)),
        )
        .child(
            text(name)
                .text_size(BODY)
                .text_color(TITLE)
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
                    .size(scale(SIBLING))
                    .rounded(scale(PART))
                    .bg(|| theme().ring)
                    .label("Unread")
            },
        ))
}

fn session(
    record: ListRow,
    label: String,
    compact: bool,
    open: impl Fn(ListRow) + 'static,
    now: Signal<std::time::SystemTime>,
    actions: moves::Actions,
    has_agents: bool,
) -> impl IntoElement {
    let title = record.title.clone();
    let target = record.clone();
    let row = actions
        .row(&record)
        .flex_1()
        .label(title.clone())
        .on_press(move || open(target.clone()))
        .px(px(16.0));
    let title = text(title)
        .text_size(BODY)
        .font_weight(FontWeight::MEDIUM)
        .text_color(TITLE)
        .truncate();
    let mark = session_mark(actions.live, &record);
    if compact {
        let mounted = std::time::SystemTime::now();
        let trailing = dynamic(move || {
            let Some(wakes) = record.wakes else {
                return status(record.status.as_ref(), record.updated, now).into_element();
            };
            let seconds = wakes - unix(now.get().max(mounted));
            if seconds <= 0 {
                return status(record.status.as_ref(), record.updated, now).into_element();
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
                .child(text(remaining(seconds)).text_size(SMALL).text_color(quiet))
                .into_element()
        });
        return row
            .min_h(scale(px(44.0)))
            .flex_row()
            .items_center()
            .gap(scale(SIBLING))
            .children(mark.map(|badge| view().opacity(0.4).child(badge)))
            .child(title.flex_1())
            .child(trailing);
    }
    let request = record
        .status
        .as_ref()
        .filter(|mark| has_agents && matches!(mark.kind, MarkKind::NeedsYou | MarkKind::Asking));
    let machine = asset!("rows/laptop.svg");
    row.min_h(scale(px(60.0)))
        .flex_col()
        .justify_center()
        .gap(scale(PART))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(PART)
                .children(record.pinned.then(|| {
                    image(asset!("rows/pin.svg"))
                        .size(scale(BODY))
                        .tint_color(|| theme().primary)
                }))
                .children(request.map(|mark| {
                    image(asset!("rows/info.svg"))
                        .size(scale(SMALL))
                        .tint_color(WARNING)
                        .label(mark.word.clone())
                }))
                .child(title.flex_1()),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(scale(SIBLING))
                .children(mark)
                .children((!record.project_names.is_empty()).then(|| {
                    text(record.project_names)
                        .max_w(relative(1. / 3.))
                        .text_size(SMALL)
                        .text_color(quiet)
                        .truncate()
                }))
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .gap(scale(PART))
                        .child(
                            image(machine)
                                .flex_shrink_0()
                                .size(scale(SMALL))
                                .tint_color(quiet),
                        )
                        .child(
                            text(label)
                                .flex_1()
                                .text_size(SMALL)
                                .text_color(quiet)
                                .truncate(),
                        ),
                )
                .children(
                    (!has_agents).then(|| status(record.status.as_ref(), record.updated, now)),
                ),
        )
}

fn session_mark(live: Live, record: &ListRow) -> Option<impl IntoElement + use<>> {
    record.projects.first().map(|name| {
        project_mark(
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
            &name,
            art.get().map(|(w, h, rgba)| ImageSrc::rgba(w, h, rgba)),
        )
    })
}

fn project_tile(name: &str, art: Option<ImageSrc>) -> impl IntoElement + use<> {
    let tile = view()
        .size(scale(px(18.0)))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(scale(PART))
        .border(px(1.))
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
    tile.bg(color.opacity(0.06))
        .border_color(color.opacity(0.2))
        .child(
            text(letters)
                .text_size(px(9.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color),
        )
}
pub(crate) fn status(
    mark: Option<&Mark>,
    updated: i64,
    now: Signal<std::time::SystemTime>,
) -> impl IntoElement {
    if let Some(mark) = mark.filter(|mark| mark.kind != MarkKind::Idle) {
        return status_mark(mark.kind, mark.word.clone()).into_element();
    }
    text(move || age(updated, now.get()))
        .text_size(SMALL)
        .text_color(quiet)
        .into_element()
}

pub(crate) fn status_mark(kind: MarkKind, label: String) -> impl IntoElement {
    use MarkKind::*;
    let (glyph, color) = match kind {
        Working | CiRunning => (Some(asset!("rows/circle-dashed.svg")), quiet()),
        Waiting | Queued => (Some(asset!("rows/hourglass.svg")), quiet()),
        NeedsYou | CantRestore => (Some(asset!("rows/info.svg")), WARNING),
        Asking => (Some(asset!("rows/chat.svg")), theme().primary),
        Failed | CiFailing | Conflicts => (Some(asset!("icons/circle-x.svg")), removed()),
        Stopped | Closed => (Some(asset!("icons/circle-x.svg")), quiet()),
        Done | CiPassed | Merged | Ready => (Some(asset!("rows/circle-check.svg")), added()),
        Finished => (Some(asset!("rows/circle-check.svg")), quiet()),
        Watching | CiUnknown | Draft | Open => (Some(asset!("rows/info.svg")), quiet()),
        Idle => (None, quiet()),
    };
    view()
        .flex_row()
        .items_center()
        .gap(scale(PART))
        .flex_shrink_0()
        .children(glyph.map(|asset| image(asset).size(scale(SMALL)).tint_color(color)))
        .child(text(label).text_size(SMALL).text_color(color))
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

pub fn connections(live: Live) -> impl IntoElement {
    dynamic(move || {
        live.machines().with(|machines| {
            view().children(machines.iter().filter_map(|machine| {
                use ConnectionFailure::*;
                use ConnectionState::*;
                let name = &machine.saved.label;
                let label = match &machine.state {
                    Connected
                        if live
                            .unreadable_bots
                            .with(|ids| ids.contains(&machine.saved.id)) =>
                    {
                        return Some(
                            text(format!("Can't read bots on {name}."))
                                .px_4()
                                .text_color(crate::design::ink)
                                .text_size(BODY)
                                .into_element(),
                        );
                    }
                    Connected | Suspended => return None,
                    Connecting => format!("Connecting to {name}"),
                    Reconnecting | Stalled => format!("Reconnecting to {name}"),
                    ConnectionState::Failed { failure } => {
                        let reason = match failure {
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
                        };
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
        .child(text(label).text_size(SMALL).text_color(quiet).flex_1())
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
