use chrono::Local;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    separator::Separator,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::usage::{Metric, Range, Report, Selection};

use super::super::view::PAGE_WIDTH;
use super::{chart, MachineId, RhoApp, Usage};
use crate::menus::DropdownMenu as _;
use crate::words::counted;

const RANGES: [(Range, &str); 4] = [
    (Range::Day, "24h"),
    (Range::Week, "7d"),
    (Range::ThirtyDays, "30d"),
    (Range::NinetyDays, "90d"),
];

impl Usage {
    pub(in crate::app::limits) fn tabs(&self, cx: &Context<'_, RhoApp>) -> Div {
        v_flex().items_center().px_4().flex_shrink_0().child(
            div().w_full().max_w(PAGE_WIDTH).child(
                TabBar::new("monitor")
                    .underline()
                    .selected_index(usize::from(self.batch.is_some()))
                    .child(Tab::new().label("Limits"))
                    .child(Tab::new().label("Usage"))
                    .on_click(cx.listener(|app, i: &usize, _, cx| {
                        app.change_usage(cx, |usage| match *i {
                            0 => usage.batch = None,
                            1 if usage.batch.is_none() => usage.open(usage.range),
                            _ => (),
                        });
                    })),
            ),
        )
    }

    /// What `report` covers, in local time. Rho counts by whole UTC days
    /// over more than one, which is said, as they may start here at any hour.
    fn dates(&self, report: &Report) -> String {
        let [first, .., last, end] = report.grid().edges() else {
            return String::new();
        };
        if self.range == Range::Day {
            let [first, end] = [first, end].map(|at| at.with_timezone(&Local));
            let format = "%b %-d %H:%M";
            format!("{} – {}", first.format(format), end.format(format))
        } else {
            let format = "%b %-d";
            format!(
                "{} – {} · UTC days",
                first.format(format),
                last.format(format)
            )
        }
    }

    fn mode(&self, cx: &Context<'_, RhoApp>) -> TabBar {
        TabBar::new("usage-metric")
            .segmented()
            .selected_index(usize::from(self.metric == Metric::Tokens))
            .child(Tab::new().label("Cost"))
            .child(Tab::new().label("Tokens"))
            .on_click(cx.listener(|app, i: &usize, _, cx| {
                app.change_usage(cx, |usage| {
                    usage.metric = if *i == 0 {
                        Metric::Cost
                    } else {
                        Metric::Tokens
                    }
                });
            }))
    }

    fn controls(
        &self,
        machines: &[(MachineId, SharedString)],
        report: &Report,
        cx: &Context<'_, RhoApp>,
    ) -> Div {
        let machine = picker(
            "usage-machine",
            "All machines",
            machines.to_vec(),
            self.machine.clone(),
            |usage, machine| usage.machine = machine,
            cx,
        );
        let providers = report
            .providers()
            .chain(
                self.provider
                    .filter(|p| !report.providers().any(|name| name == *p)),
            )
            .map(|provider| (provider, provider.label.into()))
            .collect();
        let provider = picker(
            "usage-provider",
            "All providers",
            providers,
            self.provider,
            |usage, provider| usage.provider = provider,
            cx,
        );
        let range = TabBar::new("usage-range")
            .segmented()
            .selected_index(
                RANGES
                    .iter()
                    .position(|(r, _)| *r == self.range)
                    .expect("all ranges"),
            )
            .children(RANGES.map(|(_, label)| Tab::new().label(label)))
            .on_click(cx.listener(|app, i: &usize, _, cx| {
                app.change_usage(cx, |usage| usage.open(RANGES[*i].0));
            }));
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .flex_wrap()
                    .child(machine)
                    .child(provider),
            )
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Past")
                    .child(range),
            )
    }

    pub(in crate::app::limits) fn body(
        &self,
        app: &RhoApp,
        machines: &[(MachineId, SharedString)],
        width: f32,
        cx: &Context<'_, RhoApp>,
    ) -> Option<AnyElement> {
        let batch = self.batch.as_ref()?;
        let mut machines: Vec<_> = machines
            .iter()
            .filter(|(id, _)| id.linked_daemon().is_none())
            .cloned()
            .collect();
        let overview = batch.overview(app, &machines, self.machine.as_ref(), cx);
        machines.retain(|(id, _)| batch.alias_of(id, app, cx).is_none());
        let report = &overview.report;
        let selected = report.select(self.provider, self.metric);
        let gap = rems(if width < 35. {
            0.5
        } else if width < 49. {
            1.
        } else {
            1.5
        });
        let mut body = v_flex()
            .w_full()
            .max_w(PAGE_WIDTH)
            .py_4()
            .when(width < 35., gpui_kit::Styled::py_2)
            .gap(gap)
            .child(self.controls(&machines, report, cx));
        let has_notices = !overview.notices.is_empty();
        if has_notices {
            let partial = overview.missing && overview.received > 0;
            body = body.child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .text_sm()
                    .id(if partial {
                        "usage-partial"
                    } else {
                        "usage-status"
                    })
                    .test_support()
                    .when(partial, |v| v.child("Partial ·"))
                    .children(overview.notices.into_iter().map(|(id, label)| {
                        div()
                            .id(SharedString::from(id))
                            .test_support()
                            .aria_label(label.clone())
                            .child(label)
                    })),
            );
        }
        if overview.received > 0 {
            let dates = self.dates(report);
            let mode = self.mode(cx);
            body = body.child(
                h_flex()
                    .justify_between()
                    .flex_wrap()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(dates))
                    .child(mode),
            );
            if selected.total.requests == 0 {
                body = body.child(
                    div()
                        .id("usage-empty")
                        .test_support()
                        .child("No recorded usage"),
                );
            } else {
                body = body
                    .child(chart::summary(
                        &selected,
                        report.grid(),
                        self.metric,
                        width,
                        cx,
                    ))
                    .child(Separator::horizontal())
                    .child(details(&selected, self.metric, cx));
            }
        } else if !has_notices {
            body = body.child("Machine unavailable");
        }
        Some(
            v_flex()
                .id("usage-list")
                .flex_1()
                .min_h_0()
                .items_center()
                .px_4()
                .overflow_y_scrollbar()
                .child(body)
                .into_any_element(),
        )
    }
}

fn picker<T: Clone + Eq + 'static>(
    id: &'static str,
    all: &'static str,
    items: Vec<(T, SharedString)>,
    chosen: Option<T>,
    set: fn(&mut Usage, Option<T>),
    cx: &Context<'_, RhoApp>,
) -> impl IntoElement {
    let app = cx.entity().downgrade();
    let label = chosen.as_ref().map_or_else(
        || all.into(),
        |key| {
            items
                .iter()
                .find(|(k, _)| k == key)
                .map_or_else(|| "Unavailable".into(), |(_, label)| label.clone())
        },
    );
    Button::new(id)
        .outline()
        .when(id == "usage-machine", |b| b.icon(Lucide::Monitor))
        .min_w_0()
        .max_w(rems(15.))
        .accessibility_label(format!("{all}: {label}"))
        .child(div().min_w_0().truncate().child(label))
        .child(Icon::new(IconName::ChevronDown).small())
        .dropdown_menu(move |menu, _, _| {
            std::iter::once((None, all.into()))
                .chain(
                    items
                        .iter()
                        .map(|(key, name)| (Some(key.clone()), name.clone())),
                )
                .fold(menu.scrollable(true), |menu, (key, name)| {
                    let app = app.clone();
                    menu.item(PopupMenuItem::new(name).checked(key == chosen).on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.change_usage(cx, |usage| set(usage, key.clone()));
                            });
                        },
                    ))
                })
        })
}

fn details(s: &Selection<'_>, metric: Metric, cx: &Context<'_, RhoApp>) -> Div {
    let muted = cx.theme().muted_foreground;
    let t = &s.total;
    let labels = [
        ("Uncached input", 6.5),
        ("Output", 4.25),
        ("Cache reads", 5.75),
        ("Cache writes", 5.75),
    ];
    let breakdown =
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .children(
                labels
                    .into_iter()
                    .zip(t.split)
                    .map(|((label, width), count)| {
                        v_flex()
                            .flex_1()
                            .min_w(rems(width))
                            .gap_1()
                            .child(div().text_sm().text_color(muted).child(label))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(chart::value(count, t.requests, Metric::Tokens)),
                            )
                            .when(count.missing > 0, |v| {
                                v.child(
                                    div()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(format!("{} missing", count.missing)),
                                )
                            })
                    }),
            );
    let mut facts = vec![counted(t.requests, "request")];
    if metric == Metric::Cost {
        if t.unpriced < t.requests {
            facts.push(format!("{} reported", chart::amount(t.reported, metric)));
            facts.push(format!("{} estimated", chart::amount(t.estimated, metric)));
        }
        for (n, one) in [
            (t.incomplete, "incomplete estimate"),
            (t.borrowed, "borrowed rate"),
        ] {
            if n > 0 {
                facts.push(counted(n, one));
            }
        }
        if t.unpriced > 0 {
            facts.push(format!("{} unpriced", t.unpriced));
        }
    } else if t.tokens.missing > 0 {
        facts.push(counted(t.tokens.missing, "missing total"));
    }
    if !s.total.complete(metric) {
        facts.push("Incomplete series omitted from chart".to_owned());
    }
    v_flex()
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Token breakdown"),
        )
        .child(breakdown)
        .child(div().text_sm().text_color(muted).child(facts.join(" · ")))
}
