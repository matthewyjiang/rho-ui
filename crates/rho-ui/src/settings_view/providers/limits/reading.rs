//! Display only anonymous names and statuses Rho assigns, never arbitrary
//! strings supplied by a proxy, plugin or failed request.

use chrono::{DateTime, Local};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex, separator::Separator, setting::SettingItem, v_flex, ActiveTheme as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{LimitsFailure, LimitsOrigin, LimitsWindow, ProxyQuota};

fn date(seconds: i64) -> Option<String> {
    Some(
        DateTime::from_timestamp(seconds, 0)?
            .with_timezone(&Local)
            .format("%b %-d, %-I:%M %p")
            .to_string(),
    )
}

pub(super) fn status(quota: &ProxyQuota) -> String {
    let failure = quota.failure.map(|why| match why {
        LimitsFailure::RateLimited => "Refresh rate limited",
        _ => "Quota unavailable",
    });
    let Some(sample) = &quota.sample else {
        return failure.unwrap_or("Not checked yet").into();
    };
    let mut parts = Vec::from_iter(failure);
    if sample.partial {
        parts.push("Partial");
    }
    if sample.windows.is_empty() {
        parts.push("No readings");
    }
    if sample.origin == LimitsOrigin::Cached || failure.is_some() {
        parts.push("Cached");
    }
    if let Some(date) = date(sample.at_unix) {
        if parts.is_empty() {
            return format!("Updated {date}");
        }
        parts.push(&date);
        return parts.join(" · ");
    }
    if parts.is_empty() {
        return "Quota".into();
    }
    parts.join(" · ")
}

fn ordinal(number: &str) -> bool {
    !number.starts_with(['0', '+']) && number.parse::<u32>().is_ok()
}

fn numbered(name: &str, kinds: &[&str]) -> bool {
    name.split_once(' ')
        .is_some_and(|(kind, number)| kinds.contains(&kind) && ordinal(number))
}

fn known_meter(meter: &str) -> bool {
    if numbered(meter, &["Window"]) {
        return true;
    }
    let name = match meter.split_once(" (") {
        Some((name, suffix)) if suffix.strip_suffix(')').is_some_and(ordinal) => name,
        _ => meter,
    };
    matches!(
        name,
        "5-hour"
            | "Daily"
            | "Weekly"
            | "Weekly Fable"
            | "Monthly"
            | "API allowance"
            | "Vibe Code allowance"
    )
}

fn label(raw: &str) -> String {
    if raw == "Monitor" {
        return raw.into();
    }
    let (account, meter) = raw
        .split_once(" / ")
        .map_or((raw, None), |(a, m)| (a, Some(m)));
    if !numbered(account, &["Account", "Codex", "Claude", "Mistral"]) {
        return "Quota".into();
    }
    match meter {
        Some(name) if known_meter(name) => format!("{account} · {name}"),
        _ => account.into(),
    }
}

fn budget(note: &str) -> Option<String> {
    let (name, counts) = note.split_once(": ")?;
    if !matches!(name, "inventory" | "inventory index" | "quota" | "windows") {
        return None;
    }
    let (used, allowed) = counts.strip_suffix(" B")?.split_once(" B > ")?;
    let text = format!(
        "{name}: {} B > {} B",
        used.parse::<u64>().ok()?,
        allowed.parse::<u64>().ok()?
    );
    (text == note).then_some(text)
}

fn amount(window: &LimitsWindow) -> String {
    if let Some(left) = window
        .remaining_percent
        .filter(|v| (0.0..=100.0).contains(v))
    {
        if left > 0.0 && left < 1.0 {
            return "<1% left".into();
        }
        return format!("{left:.0}% left");
    }
    let note = window.note.as_deref().unwrap_or("unknown");
    if let Some((count, reason)) = note.split_once(" skipped: ") {
        if ordinal(count)
            && matches!(
                reason,
                "no usable quota plugin" | "ambiguous index" | "invalid index or eligibility"
            )
        {
            return note.to_owned();
        }
    }
    match note {
        "unknown" => "Unknown",
        "rate limited" => "Refresh rate limited",
        "unsupported or ambiguous accounts" => "Some accounts unsupported or ambiguous",
        "v8 plugin quota unsupported" => "Quota unsupported",
        "incomplete account list" => "Incomplete account list",
        "no windows reported" => "No windows reported",
        "refresh exceeded 30 s" => "Refresh timed out after 30 seconds",
        "access denied; check the management key and access rules" => {
            "Access denied. Check the management key and access rules."
        }
        "could not read the saved monitoring credential" => {
            "Couldn't read the saved monitoring credential"
        }
        "connection failed; check the address and TLS trust" => {
            "Connection failed. Check the address and TLS trust."
        }
        "redirect refused; use the final management address" => {
            "Redirect refused. Use the final management address."
        }
        "management request failed; check the service" => {
            "Management request failed. Check the service."
        }
        "quota request failed; check the plugin" => "Quota request failed. Check the plugin.",
        _ => return budget(note).unwrap_or_else(|| "Unavailable".into()),
    }
    .into()
}

pub(super) fn rows(quota: &ProxyQuota) -> Option<SettingItem> {
    let windows = &quota.sample.as_ref()?.windows;
    if windows.is_empty() {
        return None;
    }
    let readings: Vec<_> = windows
        .iter()
        .map(|w| (label(&w.label), amount(w), w.resets_at_unix.and_then(date)))
        .collect();
    Some(
        SettingItem::render(move |_, _, cx| {
            v_flex()
                .w_full()
                .gap_2()
                .text_sm()
                .child(Separator::horizontal())
                .children(
                    readings
                        .iter()
                        .enumerate()
                        .map(|(ix, (name, left, reset))| {
                            h_flex()
                                .id(SharedString::from(format!("providers-quota-{ix}")))
                                .test_support()
                                .aria_label(format!("{name}: {left}"))
                                .w_full()
                                .flex_wrap()
                                .justify_between()
                                .gap_2()
                                .child(div().min_w_0().child(name.clone()))
                                .child(v_flex().items_end().child(left.clone()).when_some(
                                    reset.as_ref(),
                                    |r, time| {
                                        r.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("Resets {time}")),
                                        )
                                    },
                                ))
                        }),
                )
        })
        .keywords(super::TERMS),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeated names and skip counts are useful, but a similarly named
    /// plugin or a reason with a private suffix must not reach the window.
    #[test]
    fn only_recognized_quota_text_survives() {
        for (input, expected) in [
            (
                "Mistral 1 / API allowance (2)",
                "Mistral 1 · API allowance (2)",
            ),
            ("Claude 2 / Weekly Fable", "Claude 2 · Weekly Fable"),
            ("Codex 1 / Daily (private)", "Codex 1"),
            ("Account +3 / Window 1", "Quota"),
        ] {
            assert_eq!(label(input), expected);
        }
        for (note, expected) in [
            (
                "4 skipped: no usable quota plugin",
                "4 skipped: no usable quota plugin",
            ),
            (
                "quota request failed; check the plugin",
                "Quota request failed. Check the plugin.",
            ),
            (
                "quota request failed; check the plugin: private",
                "Unavailable",
            ),
            ("4 skipped: private", "Unavailable"),
            (
                "inventory index: 124 B > 123 B",
                "inventory index: 124 B > 123 B",
            ),
            ("windows: 124 B > 123 B: private", "Unavailable"),
        ] {
            let mut window = LimitsWindow::new("Monitor".into());
            window.note = Some(note.into());
            assert_eq!(amount(&window), expected);
        }
    }
}
