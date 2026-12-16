use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    chart::AreaChart, h_flex, v_flex, ActiveTheme as _, ColorName, Sizable as _,
};
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::{
    div, rems, App, Div, FontWeight, Hsla, InteractiveElement as _, ParentElement as _, Styled as _,
};
use rho_ui_core::{
    usage::{Count, Grid, Metric, Selection},
    Mark,
};

use crate::logos;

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

fn style(name: &str, cx: &App) -> (Option<Mark>, Hsla) {
    let (mark, color) = match name {
        "Anthropic" => (Some(Mark::Anthropic), ColorName::Orange),
        "OpenAI" => (Some(Mark::OpenAi), ColorName::Blue),
        "Google" => (Some(Mark::Gemini), ColorName::Purple),
        "OpenAI Codex" => (Some(Mark::Codex), ColorName::Teal),
        "Ollama" => (Some(Mark::Ollama), ColorName::Green),
        "Ollama Cloud" => (Some(Mark::Ollama), ColorName::Emerald),
        "GitHub Copilot" => (Some(Mark::GithubCopilot), ColorName::Rose),
        "xAI" => return (Some(Mark::Xai), cx.theme().foreground),
        "Moonshot" => (Some(Mark::Moonshot), ColorName::Cyan),
        "Poolside" => (Some(Mark::Poolside), ColorName::Lime),
        "OpenRouter" => (Some(Mark::OpenRouter), ColorName::Pink),
        "Kimi Code" => (Some(Mark::Kimi), ColorName::Fuchsia),
        "Qwen Token Plan" => (Some(Mark::Qwen), ColorName::Indigo),
        "Meta" => (Some(Mark::Meta), ColorName::Violet),
        "OpenCode Go" => (Some(Mark::OpenCode), ColorName::Sky),
        "OpenCode" => (Some(Mark::OpenCode), ColorName::Yellow),
        "MiniMax" => (Some(Mark::Minimax), ColorName::Red),
        "TypeSafe" => (Some(Mark::TypeSafe), ColorName::Neutral),
        "Mistral" => (Some(Mark::Mistral), ColorName::Amber),
        _ => (None, ColorName::Gray),
    };
    (
        mark,
        color.scale(if cx.theme().is_dark() { 400 } else { 600 }),
    )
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
        Count {
            known: 1,
            missing: 0,
        } => "1 session".into(),
        Count { known, missing: 0 } => format!("{known} sessions"),
        Count { known, missing } => {
            format!("{known} known sessions · {missing} requests without ID")
        }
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
            let (mark, color) = style(row.name, cx);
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
                .child(logos::provider_icon(mark).small())
                .child(div().flex_1().min_w_0().child(row.name))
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

fn plot(s: &Selection<'_>, grid: &Grid, metric: Metric, width: f32, cx: &App) -> Div {
    let n = grid.edges().len() - 1;
    let labels = grid.edges()[..n]
        .iter()
        .map(|date| {
            date.format(if n == 24 { "%H:%M" } else { "%b %-d" })
                .to_string()
        })
        .collect::<Vec<_>>();
    let series = s.rows.iter().filter(|r| r.sum.complete(metric));
    let peak = series
        .clone()
        .flat_map(|r| r.points)
        .map(|p| p.amount(metric).known)
        .max();
    let Some(peak) = peak else {
        return div();
    };
    let max = display(peak.max(1));
    let scale = 10f64.powf(max.log10().floor());
    let step = [0.25, 0.5, 1., 2., 2.5]
        .into_iter()
        .map(|factor| scale * factor)
        .find(|&x| x * 4. >= max)
        .unwrap_or(scale * 2.5)
        .ceil();
    let mut chart = AreaChart::new(0..n)
        .x(move |&i: &usize| labels[i].clone())
        .x_tick_count(n.min(if width < 32. { 4 } else { 7 }))
        .appear(false)
        .accessibility_label(match metric {
            Metric::Cost => "Estimated API cost by provider",
            Metric::Tokens => "Tokens by provider",
        })
        .y_domain(0., step * 4.)
        .y_padding(0., 0.)
        .y_axis(true)
        .y_tick_count(5)
        .y_tick_format(move |n| {
            if metric == Metric::Cost && step < 10_000. {
                format!("${:.6}", n / 1e6)
            } else {
                compact(n, metric)
            }
        })
        .tooltip_value(move |_, _, n| compact(n, metric).into());
    for row in series {
        let (_, color) = style(row.name, cx);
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
            .name(row.name);
    }
    div()
        .w_full()
        .h(rems(if width < 35. {
            10.5
        } else if width < 49. {
            14.5
        } else {
            18.
        }))
        .child(chart)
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
