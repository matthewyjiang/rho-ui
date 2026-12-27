//! The trigger dialog's times: Kit's pickers, and what they are at in Unix
//! seconds, on this device's clock.

use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeDelta};
use gpui_kit::component::{
    date_picker::DatePickerState,
    time_field::{TimeFieldState, TimePrecision},
};
use gpui_kit::{App, AppContext as _, Context, Entity, Window};
use rho_ui_core::surface::{FieldKind, Moment};

use super::{TriggerForm, MORNING};

/// A field for a time of day, at `at`.
pub(super) fn of_day(
    at: &str,
    window: &mut Window,
    cx: &mut Context<'_, TriggerForm>,
) -> Entity<TimeFieldState> {
    cx.new(|cx| {
        let mut field = TimeFieldState::new(window, cx).precision(TimePrecision::Minute);
        // Read as rho does, which also takes 7:30.
        let at = NaiveTime::parse_from_str(at, "%H:%M").ok();
        let at = at.map(|at| at.format("%H:%M").to_string());
        let at = at.and_then(|at| FieldKind::Time.moment(&at));
        if let Some(Moment::Time(at)) = at {
            field.set_time(at, window, cx);
        }
        field
    })
}

/// A picker of a moment on this device's clock, at the Unix second `at`.
pub(super) fn picker(
    at: Option<u64>,
    window: &mut Window,
    cx: &mut Context<'_, TriggerForm>,
) -> Entity<DatePickerState> {
    let local = at
        .and_then(|at| DateTime::from_timestamp(i64::try_from(at).ok()?, 0))
        .map(|at| at.with_timezone(&Local).format(MOMENT).to_string());
    cx.new(|cx| {
        let mut picker = DatePickerState::new(window, cx)
            .date_format("%Y-%m-%d %H:%M")
            .time_precision(TimePrecision::Minute);
        if let Some(Moment::Time(morning)) = FieldKind::Time.moment(MORNING) {
            picker = picker.default_time(morning);
        }
        let shown = local.and_then(|local| FieldKind::DateTime.moment(&local));
        if let Some(Moment::DateTime(at)) = shown {
            picker.set_date_time(at, window, cx);
        }
        picker
    })
}

/// How a moment goes between the picker's time type and chrono's, which
/// knows this device's zone.
const MOMENT: &str = "%Y-%m-%dT%H:%M";

/// The Unix second `picker` is at, if it is at one. A time that this device's
/// clock skips is the one an hour on, as the clock has it.
pub(super) fn picked(picker: &Entity<DatePickerState>, cx: &App) -> Option<u64> {
    let at = picker.read(cx).date_time().start()?;
    let at = NaiveDateTime::parse_from_str(&Moment::DateTime(at).to_iso(), MOMENT).ok()?;
    let here = |at: NaiveDateTime| at.and_local_timezone(Local).earliest();
    let at = here(at).or_else(|| here(at + TimeDelta::hours(1)))?;
    u64::try_from(at.timestamp()).ok()
}
