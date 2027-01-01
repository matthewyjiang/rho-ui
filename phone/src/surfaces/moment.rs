//! Dates use the NSH calendar. TimeField needs keys to type a value, so
//! offer hours and minutes as touch choices instead, in local civil time.

use super::Form;
use crate::{
    controls::{field_height, page_width, row_title},
    design::{
        BODY, GROUP, Icon, PART, ROW, SIBLING, SMALL, backdrop, chat_fill, icon, ink,
        outline_button,
    },
};
use chrono::{Month, Weekday};
use nsh_base::{
    CalendarEntry, CalendarItemKind, DateTime, MenuPresentation, PickedDate, SelectItem,
    date_picker, select, theme,
};
use nsh_core::{element::StyleRefinement, prelude::*};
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
            // As NSH's own choice on a phone, so the desktop shows the same.
            .presentation(MenuPresentation::Sheet)
            .backdrop_style(|s| s.bg(backdrop))
            .popup_style(|s| sheet_look(s).items_center())
            .calendar_style(|s| s.w(|| day_width() * 7.))
            .month_class("flex-1")
            .render_item(calendar_item)
            .item_class("flex-1 items-center justify-center min-h-11 rounded-lg text-foreground selected:bg-foreground selected:text-background disabled:opacity-50 data-outside:opacity-50")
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
                .child(row_title(":"))
                .child(clock(form.clone(), input, value, false)),
        );
    }
    if value.is_some() && input.editable {
        let target = input.target.clone();
        row = row.child(
            outline_button("Clear".into())
                .accessibility_label(format!("Clear {}", input.accessible_name))
                .px(GROUP)
                .on_press(move || form.edit(&target, SurfaceEdit::Moment { moment: None })),
        );
    }
    row.into_element()
}

fn sheet_look(style: StyleRefinement) -> StyleRefinement {
    style
        .bg(|| theme().background)
        .pt(ROW)
        .pb(|| safe_area().bottom + GROUP)
        .rounded_t(px(22.))
}

/// A day's column in the calendar: a finger's width, and more for larger
/// text as far as the page goes.
fn day_width() -> Points {
    (px(44.) * font_scale()).min((page_width() - SIBLING * 2.) / 7.)
}

/// NSH draws weekdays and months as numbers unless the app names them.
fn calendar_item(item: &CalendarEntry) -> AnyElement {
    let number = u8::try_from(item.value).unwrap_or_default();
    let (label, size, ems) = match item.kind {
        CalendarItemKind::Previous | CalendarItemKind::Next => {
            // Over the first and the last day's column. The header's four
            // parts are equally wide.
            let back = item.kind == CalendarItemKind::Previous;
            let arrow = view().w(day_width).items_center().child(icon(
                if back { Icon::Back } else { Icon::Folded },
                20.,
                ink,
            ));
            return view()
                .w(|| day_width() * 7. / 4.)
                .when(back, |row| row.items_start())
                .when(!back, |row| row.items_end())
                .child(arrow)
                .into_element();
        }
        CalendarItemKind::Weekday => {
            // 0 is Sunday, which chrono counts from Monday.
            let day = Weekday::try_from((number + 6) % 7).map(|day| day.to_string());
            (day.unwrap_or_default(), SMALL, 2.3)
        }
        CalendarItemKind::Month | CalendarItemKind::MonthToggle => {
            let month = Month::try_from(number).map(|month| month.name()[..3].to_owned());
            (month.unwrap_or_default(), BODY, 1.5)
        }
        CalendarItemKind::Day | CalendarItemKind::Year | CalendarItemKind::YearToggle => {
            (item.value.to_string(), BODY, 1.5)
        }
    };
    // Larger only while what is beside it stays apart: `ems` is the width of
    // the label in a day's column, and the gap after it.
    let label = text(label)
        .text_size(size)
        .max_font_size_multiplier(move || day_width() / (size * ems));
    match item.kind {
        // One title in the middle, in two parts that each open a list.
        CalendarItemKind::MonthToggle => view()
            .w(|| day_width() * 7. / 4.)
            .items_end()
            .pr(PART)
            .child(label)
            .into_element(),
        CalendarItemKind::YearToggle => view()
            .w(|| day_width() * 7. / 4.)
            .items_start()
            .pl(PART)
            .child(label)
            .into_element(),
        _ => label.into_element(),
    }
}

fn trigger(label: String) -> impl IntoElement {
    view()
        .min_h(field_height)
        .min_w(px(44.0))
        .px(px(14.))
        .items_center()
        .justify_center()
        .rounded(px(14.))
        .bg(chat_fill)
        .child(row_title(label))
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
        .presentation(MenuPresentation::Sheet)
        .backdrop_style(|s| s.bg(backdrop))
        .popup_style(sheet_look)
        .item_class("min-h-11 items-center justify-center text-foreground selected:bg-foreground selected:text-background")
        .on_change(move |next: &Option<SharedString>| {
            let Some(n) = next.as_ref().and_then(|v| v.parse().ok()) else { return };
            let mut moment = value.unwrap_or(SurfaceMoment { year: 0, month: 0, day: 0, hour: 0, minute: 0 });
            if hour { moment.hour = n; } else { moment.minute = n; }
            form.edit(&target, SurfaceEdit::Moment { moment: Some(moment) });
        }).into_element()
}
