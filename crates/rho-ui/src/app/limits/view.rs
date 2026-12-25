//! A provider heading is just a visual grouping. A refresh always belongs
//! to one machine and one original section underneath it.

mod groups;
mod subscriptions;

use chrono::{DateTime, Local};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    progress::Progress,
    scroll::ScrollableElement as _,
    separator::Separator,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use groups::{Member, Provider};
use rho_ui_core::{LimitsFailure, LimitsOrigin, LimitsWindow, Mark, ProviderLimit};
use std::collections::HashSet;

use super::{Limits, MachineId, Pane, RhoApp, Source, State};
use crate::{
    design::{space, Touch as _, CONTENT_WIDTH},
    logos,
    machines::Machines,
    menus::DropdownMenu as _,
    title_bar,
    window_chrome::{self, DragArea, MovesWindow as _},
};

impl RhoApp {
    pub(in crate::app) fn render_limits(
        &self,
        limits: &Limits,
        width: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let back = match self.pane {
            Pane::Session(_) => "Back to conversation",
            Pane::Draft(_) => "Back to draft",
            Pane::Empty => "Back",
        };
        let bar = h_flex()
            .px_2()
            .when_some(title_bar::page_row_start(window), |bar, start| {
                bar.pl(start + space::PART)
            })
            .h(title_bar::top_row_height(window))
            .flex_shrink_0()
            .child(
                Button::new("limits-back")
                    .ghost()
                    .icon(Lucide::ArrowLeft)
                    .label(back)
                    .touch_area(window)
                    .on_click(cx.listener(|this, _, window, cx| this.close_limits(window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .moves_window(DragArea::TopStrip, window, cx),
            )
            .children(window_chrome::caption_room(window, cx));
        let page = v_flex().flex_1().min_w_0().h_full().child(bar);
        let page = page.child(limits.usage.tabs(cx));
        let machines = machine_names(self.machines.read(cx));
        if let Some(body) = limits.usage.body(self, &machines, width, cx) {
            return page.child(body).into_any_element();
        }
        let title = h_flex()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .justify_end()
            .gap_2()
            .flex_wrap()
            .py_3();
        let title = title.child(
            h_flex()
                .min_w_0()
                .gap_2()
                .child(limits.picker(&machines, cx))
                .child(self.refresh_button(limits, cx)),
        );
        // At 35 rem the pane fits a 10 rem window name, reset, meter,
        // percentage and gutters side by side. Below it, stack the reset.
        let layout = if width < 35. {
            Layout::Compact
        } else {
            Layout::Wide
        };
        let list = self.limit_groups(limits, &machines, layout, window, cx);
        page.child(v_flex().items_center().px_4().flex_shrink_0().child(title))
            .child(
                v_flex()
                    .id("limits-list")
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .px_4()
                    .overflow_y_scrollbar()
                    .child(list),
            )
            .into_any_element()
    }

    fn refresh_button(
        &self,
        limits: &Limits,
        cx: &Context<'_, Self>,
    ) -> impl gpui_kit::IntoElement {
        let targets = self.refresh_targets(limits, cx);
        let busy = targets.is_none();
        let targets = targets.unwrap_or_default();
        // A held press belongs to the original selection, never newly arrived rows.
        div()
            .flex_shrink_0()
            .id(SharedString::from(format!("limits-batch-{targets:?}")))
            .child(
                Button::new("limits-refresh")
                    .outline()
                    .icon(Lucide::RotateCw)
                    .label("Refresh")
                    .loading(busy)
                    .disabled(targets.is_empty())
                    .on_click(cx.listener(move |app, _, _, cx| app.refresh_limits(&targets, cx))),
            )
    }

    fn limit_groups(
        &self,
        limits: &Limits,
        machines: &[(MachineId, SharedString)],
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        let compact = layout == Layout::Compact;
        let mut providers = Vec::new();
        let mut notices = h_flex().flex_wrap().gap_4().w_full();
        let mut has_notices = false;
        for (id, label) in machines.iter().filter(|(id, _)| limits.includes(id)) {
            let reading = limits
                .readings
                .get(id)
                .filter(|r| self.current_binding(&r.binding, cx));
            let (kind, status) = match reading.map(|r| &r.state) {
                None if self.auths.read(cx).changing_credentials(id) => {
                    ("status", "Updating credentials…")
                }
                None => ("status", "Offline"),
                Some(State::Loading { .. }) => ("status", "Loading limits…"),
                Some(State::Failed(error)) => (
                    "status",
                    match error {
                        rho_ui_core::LimitsError::Denied => "Access denied",
                        rho_ui_core::LimitsError::Unsupported => "Limits not supported",
                        rho_ui_core::LimitsError::Unavailable => "Limits unavailable",
                    },
                ),
                Some(State::Ready(rows)) if rows.is_empty() => ("empty", "No limits to show"),
                Some(State::Ready(rows)) => {
                    for (index, source) in rows.iter().enumerate() {
                        Provider::add(
                            &mut providers,
                            Member {
                                machine: id,
                                label: source_label(label, rows, index),
                                index,
                                source,
                            },
                        );
                    }
                    continue;
                }
            };
            has_notices = true;
            notices = notices.child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(machine_icon(id, cx))
                    .child(label.clone())
                    .child(
                        detail(status, cx)
                            .id(SharedString::from(format!("limits-{id}-{kind}")))
                            .test_support()
                            .aria_label(status),
                    ),
            );
        }
        v_flex()
            .w_full()
            .max_w(CONTENT_WIDTH)
            .gap_2()
            .pb_4()
            .when(!compact, gpui_kit::Styled::gap_3)
            .children(providers.into_iter().map(|provider| {
                let mut group = v_flex()
                    .gap_1()
                    .when(!compact, gpui_kit::Styled::gap_1p5)
                    .child(heading(provider.name));
                for block in provider.blocks() {
                    group = group.child(block.render(layout, window, cx));
                }
                v_flex()
                    .gap_2()
                    .when(!compact, gpui_kit::Styled::gap_3)
                    .child(Separator::horizontal())
                    .child(group)
            }))
            .when(has_notices, |list| {
                list.child(Separator::horizontal()).child(notices)
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Compact,
    Wide,
}

impl Limits {
    fn picker(
        &self,
        machines: &[(MachineId, SharedString)],
        cx: &Context<'_, RhoApp>,
    ) -> impl gpui_kit::IntoElement {
        let all = SharedString::from("All machines");
        let chosen = self.filter.clone();
        let label = machines
            .iter()
            .find(|(id, _)| chosen.as_ref() == Some(id))
            .map_or_else(|| all.clone(), |(_, name)| name.clone());
        let options = std::iter::once((None, all))
            .chain(
                machines
                    .iter()
                    .map(|(id, name)| (Some(id.clone()), name.clone())),
            )
            .collect::<Vec<_>>();
        let app = cx.entity().downgrade();
        Button::new("limits-filter")
            .outline()
            .icon(Lucide::Monitor)
            .min_w_0()
            .accessibility_label(format!("Machine: {label}"))
            .child(div().min_w_0().truncate().child(label))
            .child(Icon::new(IconName::ChevronDown).small())
            .dropdown_menu(move |menu, _, _| {
                options
                    .iter()
                    .fold(menu.scrollable(true), |menu, (id, name)| {
                        let (app, id) = (app.clone(), id.clone());
                        menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(id == chosen)
                                .on_click(move |_, _, cx| {
                                    let _ = app.update(cx, |app, cx| {
                                        if let Some(visit) = &mut app.limits {
                                            visit.filter.clone_from(&id);
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                    })
            })
    }
}

const SOURCE_SUFFIX: &str = " · Source ";

// IDs can be addresses. If names collide, number *all* choices before
// filtering: an unnumbered label could otherwise mimic a numbered one.
fn machine_names(machines: &Machines) -> Vec<(MachineId, SharedString)> {
    let mut labels = HashSet::from(["All machines"]);
    let number = machines.iter().any(|machine| {
        machine.label.contains(SOURCE_SUFFIX) || !labels.insert(machine.label.as_ref())
    });
    machines
        .iter()
        .enumerate()
        .map(|(index, machine)| {
            let label = if number {
                format!("{}. {}", index + 1, machine.label).into()
            } else {
                machine.label.clone()
            };
            (machine.id.clone(), label)
        })
        .collect()
}

fn source_label(label: &SharedString, rows: &[Source], index: usize) -> SharedString {
    let name = rows[index].row.label();
    let mut matches = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.row.label() == name);
    if matches.clone().nth(1).is_some() {
        if let Some(number) = matches.position(|(i, _)| i == index) {
            return format!("{label}{SOURCE_SUFFIX}{}", number + 1).into();
        }
    }
    label.clone()
}

fn heading(name: &str) -> Div {
    let mark = match name {
        "Codex" => Some(Mark::Codex),
        "Antigravity" => Some(Mark::Antigravity),
        "Claude Code" => Some(Mark::Claude),
        "Kimi Code" => Some(Mark::Kimi),
        "OpenCode Go" => Some(Mark::OpenCode),
        "SpaceXSI" => Some(Mark::Xai),
        _ => None,
    };
    h_flex()
        .gap_2()
        .font_weight(FontWeight::SEMIBOLD)
        .child(logos::provider_icon(mark))
        .child(div().min_w_0().child(name.to_owned()))
}

/// `icon` in the column a provider's logo leads, so the text after it
/// starts where the provider's name does: `pl_6` in, with a `gap_2`. A
/// toggle hangs its own padding outside the column.
fn leading(icon: impl Into<Icon>, cx: &App) -> Div {
    let icon = icon.into().small().text_color(cx.theme().muted_foreground);
    h_flex().w_4().flex_shrink_0().justify_center().child(icon)
}

fn machine_icon(machine: &super::MachineId, cx: &App) -> Div {
    let icon = if crate::workspaces::reads_here(machine) {
        Lucide::Laptop
    } else {
        Lucide::Server
    };
    leading(icon, cx)
}

fn detail(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

impl groups::Block<'_> {
    fn render(self, layout: Layout, window: &mut Window, cx: &mut App) -> Div {
        let group = v_flex().gap_1();
        let count = self.machine_count();
        if count < 2 {
            if let (Some(plan), Some(sample)) = (
                &self.first.source.subscriptions,
                self.first.source.row.sample(),
            ) {
                return group
                    .child(self.first.header(layout, cx))
                    .child(plan.render(&self.first, &sample.windows, layout, window, cx));
            }
            return self
                .first
                .add_meters(group.child(self.first.header(layout, cx)), layout, cx);
        }
        let instances: Vec<_> = self.members().map(|m| m.source.instance).collect();
        let key = SharedString::from(format!("limits-match-{instances:?}"));
        let expanded = window.use_keyed_state(key.clone(), cx, |_, _| false);
        let open = *expanded.read(cx);
        let chevron = if open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let title = format!("{count} machines reporting the same limits");
        let toggle = Button::new(SharedString::from(format!("{}-match", self.first.id())))
            .ghost()
            .small()
            .ml_neg_2()
            .accessibility_label(format!("{title} for {}", self.first.source.row.label()))
            .child(h_flex().gap_2().child(leading(chevron, cx)).child(title))
            .aria_expanded(open)
            .on_click(move |_, _, cx| {
                expanded.update(cx, |state, cx| {
                    *state = !*state;
                    cx.notify();
                });
            });
        let group = group.child(h_flex().id(key).child(toggle)).when(open, |g| {
            g.children(self.members().map(|m| m.header(layout, cx).pl_6()))
        });
        self.first.add_meters(group, layout, cx)
    }
}

impl Member<'_> {
    fn id(&self) -> String {
        format!("limits-{}-{}", self.machine, self.index)
    }

    fn header(&self, layout: Layout, cx: &App) -> Div {
        let mut status = status(&self.source.row, layout);
        if self.source.refresh.is_some() {
            status.insert_str(0, "Refreshing… · ");
        }
        h_flex()
            .w_full()
            .gap_2()
            .text_sm()
            .child(machine_icon(self.machine, cx))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.label.clone()),
            )
            .child(
                detail(status.clone(), cx)
                    .min_w_0()
                    .flex_1()
                    .id(SharedString::from(format!("source-{}", self.id())))
                    .test_support()
                    .aria_label(format!("{}: {status}", self.label)),
            )
    }

    fn add_meters(&self, group: Div, layout: Layout, cx: &App) -> Div {
        let id = self.id();
        group.when_some(self.source.row.sample(), |g, sample| {
            g.children(
                sample
                    .windows
                    .iter()
                    .enumerate()
                    .map(|(i, window)| meter(format!("{id}-{i}"), window, layout, cx)),
            )
        })
    }
}

fn date(at: i64) -> Option<String> {
    Some(
        DateTime::from_timestamp(at, 0)?
            .with_timezone(&Local)
            .format("%b %-d, %-I:%M %p")
            .to_string(),
    )
}

fn status(row: &ProviderLimit, layout: Layout) -> String {
    let failure = row.failure().map(|e| match e {
        LimitsFailure::RateLimited => "Refresh rate limited",
        _ => "Refresh failed",
    });
    let Some(sample) = row.sample() else {
        return failure.unwrap_or("Not checked yet").to_owned();
    };
    let origin = match sample.origin {
        LimitsOrigin::Live => "Live",
        LimitsOrigin::Cached => "Cached",
        LimitsOrigin::Observed => "Observed",
        _ => "Reading",
    };
    let mut parts = vec![origin.to_owned()];
    parts.extend(date(sample.at_unix));
    if sample.partial {
        parts.push("Partial".to_owned());
    }
    if sample.windows.is_empty() {
        parts.push("No windows reported".to_owned());
    }
    let mut status = parts.join(" · ");
    if let Some(failure) = failure {
        let separator = if layout == Layout::Compact {
            "\n"
        } else {
            " · "
        };
        status = format!("{failure}{separator}{status}");
    }
    status
}

fn window_times(window: &LimitsWindow) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(at) = window.observed_at_unix.and_then(date) {
        notes.push(format!("Observed {at}"));
    }
    if let Some(at) = window.resets_at_unix.and_then(date) {
        notes.push(format!("Resets {at}"));
    }
    notes
}

fn window_text(
    window: &LimitsWindow,
    mut notes: Vec<String>,
    percentage: impl FnOnce(f64) -> String,
) -> (String, String) {
    let amount = match window.remaining_percent {
        Some(left) => {
            notes.extend(window.note.clone());
            percentage(left)
        }
        None => match window.note.as_deref() {
            None | Some("unknown") => "Unknown".to_owned(),
            Some("unavailable") => "Unavailable".to_owned(),
            Some(note) => note.to_owned(),
        },
    };
    (amount, notes.join(" · "))
}

fn meter(
    id: String,
    window: &LimitsWindow,
    layout: Layout,
    cx: &App,
) -> impl gpui_kit::IntoElement {
    let compact = layout == Layout::Compact;
    let (amount, notes) = window_text(window, window_times(window), |left| {
        if left > 0. && left < 1. {
            "<1% left".to_owned()
        } else {
            format!("{left:.0}% left")
        }
    });
    let name = SharedString::from(window.label.clone());
    let meter_id = gpui_kit::hash(&(&id, &name, &amount));
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(format!("{name}: {amount}"))
        .w_full()
        .gap_2()
        .text_sm()
        .pl_6()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(name.clone())
                .when(compact && !notes.is_empty(), |v| {
                    v.child(detail(notes.clone(), cx))
                }),
        )
        .when(!compact, |r| r.child(detail(notes, cx).w(rems(11.))))
        .child(div().w(rems(if compact { 4. } else { 6. })).when_some(
            window.remaining_percent,
            |slot, left| {
                #[expect(clippy::cast_possible_truncation,clippy::as_conversions,reason="Kit uses f32 for the bar; core bounds percentages to 0..=100 and the label retains the original value")]
                let progress=left as f32;
                slot.child(
                    Progress::new(("limits-remaining", meter_id))
                        .xsmall()
                        .value(progress)
                        .accessibility_label(format!("{name} remaining")),
                )
            },
        ))
        .child(
            div()
                .w(rems(5.5))
                .text_right()
                .font_weight(FontWeight::MEDIUM)
                .child(amount),
        )
}
