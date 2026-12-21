use super::super::subscriptions::{Group, Kind, Provider as Service, Remaining, Row, Summary};
use super::{detail, leading, meter, window_text, window_times, Layout, Member};
use crate::logos;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress,
    v_flex, ActiveTheme as _, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, Div, FontWeight, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{LimitsWindow, Mark};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disclosure {
    Open,
    Closed,
}

impl Summary {
    pub(super) fn render(
        &self,
        member: &Member<'_>,
        windows: &[LimitsWindow],
        layout: Layout,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let id = member.id();
        let mut list = v_flex().gap_2();
        for &i in &self.ungrouped {
            list = list.child(meter(format!("{id}-{i}"), &windows[i], layout, cx));
        }
        for group in &self.groups {
            let (name, mark) = match group.provider {
                Service::Claude => ("Claude", Mark::Claude),
                Service::Codex => ("Codex", Mark::Codex),
                Service::Mistral => ("Mistral", Mark::Mistral),
            };
            if !group.rows.iter().any(|row| match row {
                Row::Comparable { .. } => true,
                Row::Individual(i) => !window_times(&windows[*i]).is_empty(),
            }) {
                let heading = h_flex()
                    .pl_6()
                    .gap_2()
                    .text_sm()
                    .child(logos::provider_icon(Some(mark)).small())
                    .child(name);
                list = list.child(group.rows(
                    v_flex().gap_1().child(heading),
                    &id,
                    windows,
                    Disclosure::Closed,
                    layout,
                    cx,
                ));
                continue;
            }
            let key = SharedString::from(format!("subscription-{}-{name}", member.source.instance));
            let expanded = window.use_keyed_state(key.clone(), cx, |_, _| Disclosure::Closed);
            let disclosure = *expanded.read(cx);
            let open = disclosure == Disclosure::Open;
            let chevron = if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            let accounts = match group.accounts {
                1 => "1 account".to_owned(),
                n => format!("{n} accounts"),
            };
            let toggle = Button::new(SharedString::from(format!("{id}-{name}")))
                .small()
                .ghost()
                .ml_neg_2()
                .accessibility_label(format!("{name}, {accounts}"))
                .aria_expanded(open)
                .child(
                    h_flex()
                        .gap_2()
                        .child(leading(chevron, cx))
                        .child(logos::provider_icon(Some(mark)).small())
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(detail(accounts, cx)),
                )
                .on_click(move |_, _, cx| {
                    expanded.update(cx, |value, cx| {
                        *value = match *value {
                            Disclosure::Closed => Disclosure::Open,
                            Disclosure::Open => Disclosure::Closed,
                        };
                        cx.notify();
                    });
                });
            let section = v_flex().gap_1().child(h_flex().id(key).child(toggle));
            list = list.child(group.rows(section, &id, windows, disclosure, layout, cx));
        }
        list
    }
}

impl Group {
    fn rows(
        &self,
        mut section: Div,
        id: &str,
        windows: &[LimitsWindow],
        disclosure: Disclosure,
        layout: Layout,
        cx: &App,
    ) -> Div {
        let mut details = v_flex()
            .gap_1()
            .ml_6()
            .pl_3()
            .border_l_1()
            .border_color(cx.theme().border);
        let mut has_details = false;
        for row in &self.rows {
            match row {
                Row::Individual(index) => {
                    let original = &windows[*index];
                    let left = original.remaining_percent;
                    let times = match disclosure {
                        Disclosure::Open => window_times(original),
                        Disclosure::Closed => Vec::new(),
                    };
                    let (amount, notes) = window_text(original, times, |p| format!("{p}% left"));
                    section = section.child(line(
                        format!("{id}-single-{index}"),
                        &original.label,
                        Caption::Individual(notes),
                        left,
                        amount,
                        layout,
                        cx,
                    ));
                }
                Row::Comparable {
                    kind,
                    originals,
                    reporting,
                    remaining,
                } => {
                    let name = match kind {
                        Kind::Weekly => "Weekly",
                        Kind::FiveHour => "5-hour",
                        Kind::WeeklyFable => "Weekly Fable",
                    };
                    let coverage = format!("{reporting} of {}", self.accounts);
                    let (value, amount) = match remaining {
                        Remaining::Unknown => (None, "Unknown".into()),
                        Remaining::Direct(left) => (Some(*left), format!("{left}% left")),
                        Remaining::WeightUnavailable => (None, "Plan weight unavailable".into()),
                        Remaining::AccountAverage(left) => (
                            Some(*left),
                            format!("Account avg. {}% left", estimate(*left)),
                        ),
                        Remaining::Estimate(left) => {
                            (Some(*left), format!("Est. {}% left", estimate(*left)))
                        }
                    };
                    let index = originals[0].index;
                    section = section.child(line(
                        format!("{id}-summary-{index}"),
                        name,
                        Caption::Reports(coverage),
                        value,
                        amount,
                        layout,
                        cx,
                    ));
                    if disclosure == Disclosure::Open {
                        has_details = true;
                        for original in originals {
                            let weight =
                                original.weight.map(|n| format!("Weight {n}×")).or_else(|| {
                                    matches!(remaining, Remaining::WeightUnavailable)
                                        .then(|| "Weight unavailable".to_owned())
                                });
                            details = details.child(original_row(
                                format!("{id}-original-{}", original.index),
                                &windows[original.index],
                                weight,
                                layout,
                                cx,
                            ));
                        }
                    }
                }
            }
        }
        section.when(has_details, |g| g.child(details))
    }
}

fn estimate(left: f64) -> String {
    if left > 0. && left < 0.01 {
        return "<0.01".into();
    }
    if left < 100. && left > 99.99 {
        return ">99.99".into();
    }
    format!("{left:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

enum Caption {
    Reports(String),
    Individual(String),
}

fn line(
    id: String,
    name: &str,
    caption: Caption,
    percent: Option<f64>,
    amount: String,
    layout: Layout,
    cx: &App,
) -> impl gpui_kit::IntoElement {
    let compact = layout == Layout::Compact;
    let (coverage, notes) = match caption {
        Caption::Reports(count) => (Some(count), String::new()),
        Caption::Individual(note) => (None, note),
    };
    let mut spoken = match &coverage {
        Some(count) => format!("{name}: {amount} {count} reporting"),
        None => format!("{name}: {amount}"),
    };
    if !notes.is_empty() {
        spoken.push_str(", ");
        spoken.push_str(&notes);
    }
    let bar = gpui_kit::hash(&(&id, &spoken));
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(spoken)
        .w_full()
        .pl_6()
        .gap_2()
        .text_sm()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(name.to_owned())
                .when(!notes.is_empty(), |g| g.child(detail(notes, cx))),
        )
        .when_some(coverage, |g, count| {
            g.child(
                detail(
                    if compact {
                        count
                    } else {
                        format!("{count} reporting")
                    },
                    cx,
                )
                .w(rems(if compact { 3. } else { 8. })),
            )
        })
        .when_some(percent, |g, left| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::as_conversions,
                reason = "Kit uses f32 for a bounded bar; text uses the original f64"
            )]
            let progress = left as f32;
            g.child(
                div().w(rems(if compact { 4. } else { 6. })).child(
                    Progress::new(("subscription", bar))
                        .xsmall()
                        .value(progress)
                        .accessibility_label(format!("{name} remaining")),
                ),
            )
        })
        .child(
            div()
                .w(rems(if percent.is_some() {
                    7.
                } else if compact {
                    11.5
                } else {
                    13.5
                }))
                .text_right()
                .font_weight(FontWeight::MEDIUM)
                .child(amount),
        )
}

fn original_row(
    id: String,
    original: &LimitsWindow,
    weight: Option<String>,
    layout: Layout,
    cx: &App,
) -> impl gpui_kit::IntoElement {
    let mut notes = Vec::from_iter(weight);
    notes.extend(window_times(original));
    let (amount, notes) = window_text(original, notes, |p| format!("{p}% left"));
    let spoken = if notes.is_empty() {
        format!("{}: {amount}", original.label)
    } else {
        format!("{}: {amount}, {notes}", original.label)
    };
    h_flex()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(spoken)
        .w_full()
        .gap_2()
        .text_sm()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(original.label.clone())
                .when(layout == Layout::Compact && !notes.is_empty(), |g| {
                    g.child(detail(notes.clone(), cx))
                }),
        )
        .when(layout == Layout::Wide, |g| {
            g.child(detail(notes, cx).w(rems(19.)))
        })
        .child(div().w(rems(7.)).text_right().child(amount))
}
