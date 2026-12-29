//! Dates use the NSH calendar. TimeField needs keys to type a value, so
//! offer hours and minutes as touch choices instead, in local civil time.

use super::Form;
use crate::design::{BODY, GROUP, SIBLING, ink, link};
use nsh_base::{DateTime, PickedDate, SelectItem, button, date_picker, select, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{SurfaceEdit, SurfaceInput, SurfaceMoment, SurfaceMomentKind};

pub(super) fn picker(
    form: Form,
    input: &SurfaceInput,
    kind: SurfaceMomentKind,
    value: Option<SurfaceMoment>,
) -> AnyElement {
    let mut row = view().flex_row().flex_wrap().items_center().gap(SIBLING);
    if kind != SurfaceMomentKind::Time {
        let date = value.map(|m| format!("{:04}-{:02}-{:02}", m.year, m.month, m.day));
        let selected = DateTime::Single(
            date.as_ref()
                .and_then(|d| format!("{d}T00:00:00").parse().ok()),
        );
        let target = input.target.clone();
        let form = form.clone();
        row = row.child(date_picker()
            .accessibility_label(input.accessible_name.clone())
            .disabled(!input.editable)
            .value(selected)
            .trigger(trigger(date.unwrap_or_else(|| "Date…".into())))
            .popup_style(|s| s.bg(|| theme().card).p(SIBLING).rounded(GROUP))
            .month_class("flex-1")
            .item_class("flex-1 items-center justify-center min-h-11 rounded-lg text-foreground selected:bg-primary selected:text-primary-foreground disabled:opacity-50 data-outside:opacity-50")
            .on_change(move |picked: &PickedDate| {
                if let Some(moment) = picked_day(picked.value, value) {
                    form.edit(&target, SurfaceEdit::Moment { moment: Some(moment) });
                }
            }));
    }
    // A datetime has no partial representation. Pick the date first; the
    // initial clock reads midnight. Changing the date keeps the clock.
    if kind == SurfaceMomentKind::Time || (kind == SurfaceMomentKind::DateTime && value.is_some()) {
        row = row.child(
            view()
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .child(clock(form.clone(), input, value, true))
                .child(text(":").text_color(ink).text_size(BODY))
                .child(clock(form.clone(), input, value, false)),
        );
    }
    if value.is_some() && input.editable {
        let target = input.target.clone();
        row = row.child(
            button()
                .accessibility_label(format!("Clear {}", input.accessible_name))
                .min_h(px(44.0))
                .min_w(px(44.0))
                .justify_center()
                .on_press(move || form.edit(&target, SurfaceEdit::Moment { moment: None }))
                .child(text("Clear").text_size(BODY).text_color(link)),
        );
    }
    row.into_element()
}

fn trigger(label: String) -> impl IntoElement {
    view()
        .min_h(px(44.0))
        .min_w(px(44.0))
        .px(GROUP)
        .items_center()
        .justify_center()
        .rounded(SIBLING)
        .border_1()
        .border_color(|| theme().input)
        .child(text(label).text_color(ink).text_size(BODY))
}

fn picked_day(date: DateTime, previous: Option<SurfaceMoment>) -> Option<SurfaceMoment> {
    Some(SurfaceMoment {
        year: date.format("%Y")?.parse().ok()?,
        month: date.format("%m")?.parse().ok()?,
        day: date.format("%d")?.parse().ok()?,
        hour: previous.map_or(0, |m| m.hour),
        minute: previous.map_or(0, |m| m.minute),
    })
}

fn clock(form: Form, input: &SurfaceInput, value: Option<SurfaceMoment>, hour: bool) -> AnyElement {
    let (part, count) = if hour { ("Hour", 24) } else { ("Minute", 60) };
    let target = input.target.clone();
    let current = value.map(|m| format!("{:02}", if hour { m.hour } else { m.minute }));
    let items = (0..count)
        .map(|n| SelectItem::new(format!("{n:02}"), format!("{n:02}")))
        .collect::<Vec<_>>();
    select().accessibility_label(format!("{}, {part}", input.accessible_name))
        .disabled(!input.editable)
        .items(items)
        .value(current.clone().map(SharedString::from))
        .trigger(trigger(current.unwrap_or_else(|| "–".into())))
        .popup_style(|s| s.bg(|| theme().card).rounded(GROUP))
        .item_class("min-h-11 items-center justify-center text-foreground selected:bg-primary selected:text-primary-foreground")
        .on_change(move |next: &Option<SharedString>| {
            let Some(n) = next.as_ref().and_then(|v| v.parse().ok()) else { return };
            let mut moment = value.unwrap_or(SurfaceMoment { year: 0, month: 0, day: 0, hour: 0, minute: 0 });
            if hour { moment.hour = n; } else { moment.minute = n; }
            form.edit(&target, SurfaceEdit::Moment { moment: Some(moment) });
        }).into_element()
}
