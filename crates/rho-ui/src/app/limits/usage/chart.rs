use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    chart::AreaChart, h_flex, v_flex, ActiveTheme as _, ColorName, Sizable as _,
};
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::{
    div, rems, AnyElement, App, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Role, Styled as _,
};
use rho_ui_core::usage::{Count, Grid, Metric, Selection, UsageProvider};

use crate::{logos, time, words::counted};

// Only the final, rounded labels and Kit coordinates use floating point.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "chart coordinates and compact display round to far fewer than 15 digits"
)]
fn display(n: u128) -> f64 {
    n as f64
}

fn compact(n: f64, metric: Metric) -> String {
    let units = if metric == Metric::Cost { n / 1e6 } else { n };
    let prefix = if metric == Metric::Cost { "$" } else { "" };
    if units >= 1e12 {
        return format!("{prefix}{units:.2e}");
    }
    for (scale, suffix) in [(1e9, "B"), (1e6, "M"), (1e3, "K")] {
        if units >= scale {
            let digits = usize::from(units < 10. * scale) + 1;
            return format!("{prefix}{:.digits$}{suffix}", units / scale);
        }
    }
    match metric {
        Metric::Cost if units > 0. && units < 0.01 => "<$0.01".into(),
        Metric::Cost => format!("${units:.2}"),
        Metric::Tokens => format!("{units:.0}"),
    }
}

pub(super) fn amount(n: u128, metric: Metric) -> String {
    compact(display(n), metric)
}

pub(super) fn value(count: Count, requests: u128, metric: Metric) -> String {
    if count.missing == requests {
        "Unknown".into()
    } else {
        amount(count.known, metric)
    }
}

fn color(id: UsageProvider, cx: &App) -> Hsla {
    use UsageProvider as P;
    let name = match id {
        P::Ollama => ColorName::Green,
        P::OllamaCloud => ColorName::Emerald,
        P::OpenAi => ColorName::Blue,
        P::OpenAiCodex => ColorName::Teal,
        P::Anthropic => ColorName::Orange,
        P::Google => ColorName::Purple,
        P::GithubCopilot => ColorName::Rose,
        P::Xai => return cx.theme().foreground,
        P::Moonshot => ColorName::Cyan,
        P::Poolside => ColorName::Lime,
        P::OpenRouter => ColorName::Pink,
        P::KimiCode => ColorName::Fuchsia,
        P::QwenTokenPlan => ColorName::Indigo,
        P::Meta => ColorName::Violet,
        P::OpenCodeGo => ColorName::Sky,
        P::OpenCode => ColorName::Yellow,
        P::MiniMax => ColorName::Red,
        P::TypeSafe => ColorName::Neutral,
        P::Mistral => ColorName::Amber,
        _ => ColorName::Gray,
    };
    name.scale(if cx.theme().is_dark() { 400 } else { 600 })
}

fn headline(s: &Selection<'_>, metric: Metric, width: f32, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let amount = value(s.total.amount(metric), s.total.requests, metric);
    let label = match (metric, s.total.complete(metric)) {
        (Metric::Tokens, true) => "Total tokens",
        (Metric::Tokens, false) => "Known tokens",
        (Metric::Cost, true) => "Estimated API cost",
        (Metric::Cost, false) => "API cost · partial",
    };
    let sessions = match s.sessions {
        Count { known, missing: 0 } => counted(known, "session"),
        Count { known, missing } => format!(
            "{} · {} without ID",
            counted(known, "known session"),
            counted(missing, "request")
        ),
    };
    v_flex()
        .min_w_0()
        .child(div().text_sm().text_color(muted).child(label))
        .child(
            div()
                .id("usage-total")
                .test_support()
                .aria_label(amount.clone())
                .text_size(rems(if width < 35. { 1.75 } else { 2.25 }))
                .line_height(rems(3.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(amount),
        )
        .child(div().text_sm().text_color(muted).child(sessions))
}

fn legend(s: &Selection<'_>, metric: Metric, width: f32, cx: &App) -> Div {
    let total = s.total.amount(metric).known;
    let shares = s.total.complete(metric) && total > 0;
    v_flex()
        .w(rems(if width < 49. { 14.5 } else { 17. }))
        .flex_shrink_0()
        .children(s.rows.iter().map(|row| {
            let color = color(row.provider.id, cx);
            let count = row.sum.amount(metric);
            let mut label = value(count, row.sum.requests, metric);
            if !row.sum.complete(metric) && row.sum.requests > count.missing {
                label.push('+');
            }
            let share =
                shares.then(|| format!("{:.0}%", 100. * display(count.known) / display(total)));
            h_flex()
                .w_full()
                .gap_2()
                .text_sm()
                .min_h(rems(if width < 35. {
                    2.
                } else if width < 49. {
                    2.375
                } else {
                    2.75
                }))
                .child(div().size_2().rounded_full().bg(color))
                .child(logos::provider_icon(row.provider.mark).small())
                .child(div().flex_1().min_w_0().child(row.provider.label))
                .children(share.map(|v| div().text_color(cx.theme().muted_foreground).child(v)))
                .child(
                    div()
                        .min_w(rems(4.))
                        .text_right()
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
        }))
}

fn plot(s: &Selection<'_>, grid: &Grid, metric: Metric, width: f32, cx: &App) -> AnyElement {
    let n = grid.edges().len() - 1;
    let labels = grid.edges()[..n]
        .iter()
        .map(|date| {
            if n == 24 {
                time::clock(*date)
            } else {
                date.format("%b %-d").to_string()
            }
        })
        .collect::<Vec<_>>();
    // A partial series is drawn as far as it is known: its amounts say so.
    let series = (s.rows.iter()).filter(|r| r.sum.amount(metric).missing < r.sum.requests);
    let peak = series
        .clone()
        .flat_map(|r| r.points)
        .map(|p| p.amount(metric).known)
        .max();
    let Some(peak) = peak else {
        return div().into_any_element();
    };
    // Ticks a cent or a token apart at least, also when all was free.
    let least = match metric {
        Metric::Cost => 40_000,
        Metric::Tokens => 4,
    };
    let max = display(peak.max(least));
    let scale = 10f64.powf(max.log10().floor());
    let step = [0.25, 0.5, 1., 2., 2.5]
        .into_iter()
        .map(|factor| scale * factor)
        .find(|&x| x * 4. >= max)
        .unwrap_or(scale * 2.5)
        .ceil();
    let drawn = series.clone().map(|r| r.provider.label).collect::<Vec<_>>();
    let what = match metric {
        Metric::Cost => "Estimated API cost",
        Metric::Tokens => "Tokens",
    };
    let mut chart = AreaChart::new(0..n)
        .x(move |&i: &usize| labels[i].clone())
        .x_tick_count(n.min(if width < 32. { 4 } else { 7 }))
        .appear(false)
        .y_domain(0., step * 4.)
        .y_padding(0., 0.)
        .y_axis(true)
        .y_tick_count(5)
        .y_tick_format(move |n| compact(n, metric))
        .tooltip_value(move |_, _, n| compact(n, metric).into());
    for row in series {
        let color = color(row.provider.id, cx);
        let values: Vec<_> = row
            .points
            .iter()
            .map(|point| display(point.amount(metric).known))
            .collect();
        chart = chart
            .y(move |&day| values[day])
            .linear()
            .stroke(color)
            .fill(color.opacity(0.085))
            .name(row.provider.label);
    }
    div()
        .id("usage-chart")
        .role(Role::Image)
        .test_support()
        .aria_label(format!("{what} of {}", drawn.join(", ")))
        .w_full()
        .h(rems(if width < 35. {
            10.5
        } else if width < 49. {
            14.5
        } else {
            18.
        }))
        .child(chart)
        .into_any_element()
}

pub(super) fn summary(s: &Selection<'_>, grid: &Grid, metric: Metric, width: f32, cx: &App) -> Div {
    let headline = headline(s, metric, width, cx);
    let legend = legend(s, metric, width, cx);
    let plot = plot(s, grid, metric, width, cx);
    if width < 35. {
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .child(headline)
                    .child(legend),
            )
            .child(plot)
    } else {
        let gap = rems(if width < 49. { 1. } else { 1.75 });
        h_flex()
            .items_start()
            .gap(gap)
            .child(v_flex().gap(gap).child(headline).child(legend))
            .child(div().flex_1().min_w_0().child(plot))
    }
}
