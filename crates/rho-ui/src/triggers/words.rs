//! A trigger in words: when it runs, as the form that sets it says it, and
//! how it stands, as rho's own (`app/triggers/wording.rs` there).

use gpui_kit::{component::Theme, Hsla};
use rho_ui_core::{JobState, ListedTrigger, TriggerHold, TriggerTime};

use crate::time::{clock_beside, now_unix};

/// What runs only when a person runs it.
pub(crate) const BY_HAND: &str = "Only when I run it";

/// What runs once, as soon as its check prints something.
pub(crate) const ONCE_FOUND: &str = "Once, when a check finds something";

/// "Every hour", "Every 5 minutes", "Every day at 09:00", "Once, at Dec 27
/// 09:00", [`ONCE_FOUND`] or [`BY_HAND`].
pub(crate) fn when(time: Option<&TriggerTime>) -> String {
    match time {
        None => BY_HAND.to_owned(),
        Some(TriggerTime::Every { seconds }) => every(*seconds),
        Some(TriggerTime::Daily { at }) => format!("Every day at {at}"),
        Some(TriggerTime::Once {
            at: Some(at),
            every_seconds: None,
        }) => format!("Once, at {}", clock_beside(*at, now())),
        Some(TriggerTime::Once { .. }) => ONCE_FOUND.to_owned(),
        // A kind a newer rho sends.
        Some(_) => "On a schedule".to_owned(),
    }
}

fn every(seconds: u64) -> String {
    let units = [(86_400, "day"), (3_600, "hour"), (60, "minute")];
    let (unit, name) = units
        .into_iter()
        .find(|(unit, _)| seconds >= *unit && seconds.is_multiple_of(*unit))
        .unwrap_or((1, "second"));
    match seconds / unit {
        1 => format!("Every {name}"),
        count => format!("Every {count} {name}s"),
    }
}

/// When `listed` last ran, and when that was due if it ran late: "Ran
/// 15:20 · due 09:00".
pub(crate) fn last_ran(listed: &ListedTrigger) -> Option<String> {
    let run = listed.last_run.as_ref()?;
    let ran = clock_beside(run.at, now());
    Some(match run.due {
        None => format!("Ran {ran}"),
        Some(due) => format!("Ran {ran} · due {}", clock_beside(due, run.at)),
    })
}

/// When `listed` next runs by itself: "next 16:00". Nothing for one that
/// runs once at a time, which [`when`] says.
pub(crate) fn next_runs(listed: &ListedTrigger) -> Option<String> {
    if let Some(TriggerTime::Once {
        every_seconds: None,
        ..
    }) = listed.trigger.when
    {
        return None;
    }
    let next = clock_beside(listed.next_run?, now());
    Some(format!("next {next}"))
}

fn now() -> u64 {
    now_unix().unsigned_abs()
}

/// How a trigger stands, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Standing<'a> {
    /// Its last run waits for a person's answer.
    NeedsYou,
    CheckFailed(&'a str),
    NotOpened(&'a str),
    Running,
    /// A run waits for its busy session.
    Waiting,
    /// The last turn in its last run's session failed.
    Failed,
    Paused,
    /// Until this Unix second.
    LimitReached(u64),
    /// All is well.
    Ready,
}

impl<'a> Standing<'a> {
    pub(crate) fn of(listed: &'a ListedTrigger) -> Self {
        let last = listed.last_run.as_ref().map(|run| run.state);
        match &listed.held {
            _ if last == Some(JobState::WaitingForInput) => Self::NeedsYou,
            Some(TriggerHold::CheckFailed { message }) => Self::CheckFailed(message),
            Some(TriggerHold::NotOpened { message }) => Self::NotOpened(message),
            _ if last.is_some_and(JobState::in_progress) => Self::Running,
            Some(TriggerHold::Waiting) => Self::Waiting,
            _ if matches!(last, Some(JobState::Failed | JobState::TimedOut)) => Self::Failed,
            _ if listed.trigger.paused => Self::Paused,
            Some(TriggerHold::Limit { until }) => Self::LimitReached(*until),
            None | Some(_) => Self::Ready,
        }
    }

    /// What it says; nothing when all is well.
    pub(crate) fn label(self) -> Option<&'static str> {
        Some(match self {
            Self::NeedsYou => "Needs you",
            Self::CheckFailed(_) => "Check failed",
            Self::NotOpened(_) => "Not opened",
            Self::Running => "Running",
            Self::Waiting => "Waiting",
            Self::Failed => "Turn failed",
            Self::Paused => "Paused",
            Self::LimitReached(_) => "Limit reached",
            Self::Ready => return None,
        })
    }

    /// Why, where the label leaves that open.
    pub(crate) fn why(self) -> Option<String> {
        match self {
            Self::CheckFailed(message) | Self::NotOpened(message) => Some(message.to_owned()),
            Self::LimitReached(until) => {
                Some(format!("Runs again from {}", clock_beside(until, now())))
            }
            _ => None,
        }
    }

    /// The color of one that asks for the person.
    pub(crate) fn alert(self, theme: &Theme) -> Option<Hsla> {
        match self {
            Self::NeedsYou | Self::LimitReached(_) => Some(theme.warning),
            Self::CheckFailed(_) | Self::NotOpened(_) | Self::Failed => Some(theme.danger),
            Self::Running | Self::Waiting | Self::Paused | Self::Ready => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{SessionId, Trigger, TriggerRun, TriggerTarget};

    use super::*;

    /// The most pressing of what is so at once shows: a run that waits for
    /// the person before the check that failed since, and a run under way
    /// before the pause.
    #[test]
    fn a_trigger_stands_as_the_most_pressing_says() {
        let failed = || TriggerHold::CheckFailed {
            message: "exit 1".to_owned(),
        };
        let limit = || TriggerHold::Limit { until: 9 };
        let (paused, on) = (true, false);
        let cases = [
            (
                Some(JobState::WaitingForInput),
                Some(failed()),
                paused,
                Standing::NeedsYou,
            ),
            (
                Some(JobState::Running),
                Some(failed()),
                on,
                Standing::CheckFailed("exit 1"),
            ),
            (
                Some(JobState::Queued),
                Some(TriggerHold::Waiting),
                paused,
                Standing::Running,
            ),
            (
                Some(JobState::Failed),
                Some(TriggerHold::Waiting),
                on,
                Standing::Waiting,
            ),
            (Some(JobState::TimedOut), None, paused, Standing::Failed),
            (
                Some(JobState::Completed),
                Some(limit()),
                paused,
                Standing::Paused,
            ),
            (None, Some(limit()), on, Standing::LimitReached(9)),
            (Some(JobState::Cancelled), None, on, Standing::Ready),
        ];
        for (state, held, paused, want) in cases {
            let session = || SessionId::from("s1").into();
            let mut trigger = Trigger::new("a", "b", TriggerTarget::Session { session: session() });
            trigger.paused = paused;
            let run = state.map(|state| TriggerRun::new(1, None, session(), state));
            let listed = ListedTrigger::new(trigger, None, run, held);
            assert_eq!(Standing::of(&listed), want);
        }
    }

    #[test]
    fn a_time_reads_in_its_largest_whole_unit() {
        for (seconds, want) in [
            (60, "Every minute"),
            (90, "Every 90 seconds"),
            (5_400, "Every 90 minutes"),
            (3_600, "Every hour"),
            (172_800, "Every 2 days"),
        ] {
            assert_eq!(when(Some(&TriggerTime::Every { seconds })), want);
        }
    }
}
