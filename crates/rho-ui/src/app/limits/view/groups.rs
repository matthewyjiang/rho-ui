//! Equal windows can share meters. The members still own their source,
//! permissions and timestamps, even when their display names coincide.

use chrono::DateTime;
use gpui_kit::SharedString;
use rho_ui_core::{LimitsOrigin, LimitsSample, LimitsWindow};

use super::{MachineId, Source};

pub(super) struct Provider<'a> {
    pub name: &'a str,
    rows: Vec<Member<'a>>,
}

pub(super) struct Member<'a> {
    pub machine: &'a MachineId,
    pub label: SharedString,
    /// Whether it needs no name: the page shows one machine, which reads it
    /// once.
    pub is_plain: bool,
    pub index: usize,
    pub source: &'a Source,
}

pub(super) struct Block<'a> {
    pub first: Member<'a>,
    others: Vec<Member<'a>>,
}

impl<'a> Provider<'a> {
    pub(super) fn add(providers: &mut Vec<Self>, member: Member<'a>) {
        let name = member.source.row.label();
        if let Some(provider) = providers.iter_mut().find(|p| p.name == name) {
            provider.rows.push(member);
        } else {
            providers.push(Self {
                name,
                rows: vec![member],
            });
        }
    }

    pub(super) fn blocks(self) -> Vec<Block<'a>> {
        if self.name.trim().is_empty()
            || !self
                .rows
                .windows(2)
                .any(|pair| pair[0].machine != pair[1].machine)
        {
            return self
                .rows
                .into_iter()
                .map(|first| Block {
                    first,
                    others: Vec::new(),
                })
                .collect();
        }
        let mut remaining: Vec<_> = self
            .rows
            .into_iter()
            .map(|member| {
                let row = &member.source.row;
                let windows = row
                    .sample()
                    .filter(|_| row.failure().is_none())
                    .and_then(complete);
                (member, windows)
            })
            .collect();
        let mut blocks = Vec::new();
        // Only extract a match when a different machine participates. Otherwise
        // interleaved equal sources on one machine must stay in daemon order.
        while !remaining.is_empty() {
            let (first, windows) = remaining.remove(0);
            let shared = windows.is_some()
                && remaining
                    .iter()
                    .any(|(other, w)| first.machine != other.machine && *w == windows);
            let others = if shared {
                remaining
                    .extract_if(.., |(_, w)| *w == windows)
                    .map(|(member, _)| member)
                    .collect()
            } else {
                Vec::new()
            };
            blocks.push(Block { first, others });
        }
        blocks
    }
}

impl<'a> Block<'a> {
    pub(super) fn members(&self) -> impl Iterator<Item = &Member<'a>> {
        std::iter::once(&self.first).chain(&self.others)
    }

    pub(super) fn machine_count(&self) -> usize {
        // Members arrive in machine order, including same-machine duplicates.
        1 + self
            .members()
            .zip(&self.others)
            .filter(|(a, b)| a.machine != b.machine)
            .count()
    }
}

// Sort references only. LimitsWindow equality includes the original percentage,
// exact reset, observation and note. Display order stays the daemon's.
fn complete(sample: &LimitsSample) -> Option<Vec<&LimitsWindow>> {
    if sample.partial
        || sample.windows.is_empty()
        || !matches!(
            sample.origin,
            LimitsOrigin::Cached | LimitsOrigin::Live | LimitsOrigin::Observed
        )
        || DateTime::from_timestamp(sample.at_unix, 0).is_none()
    {
        return None;
    }
    let mut windows = Vec::with_capacity(sample.windows.len());
    for window in &sample.windows {
        DateTime::from_timestamp(window.resets_at_unix?, 0)?;
        if let Some(at) = window.observed_at_unix {
            DateTime::from_timestamp(at, 0)?;
        }
        // Anonymous and subscription account numbers are local to one reading. They cannot
        // establish that another machine is reporting the same window.
        let anonymous = window.label.strip_prefix("Account ").is_some_and(|rest| {
            rest.split(" / ")
                .next()
                .is_some_and(|n| n.parse::<u32>().is_ok())
        });
        if window.proxy.is_some()
            || anonymous
            || window.label.trim().is_empty()
            || !window.remaining_percent?.is_finite()
            || !matches!(
                window.note.as_deref(),
                None | Some(
                    "warning"
                        | "critical"
                        | "limited"
                        | "using overage"
                        | "warning, using overage"
                        | "critical, using overage"
                        | "limited, using overage"
                )
            )
        {
            return None;
        }
        windows.push(window);
    }
    windows.sort_unstable_by(|a, b| {
        (&a.label, a.resets_at_unix, a.observed_at_unix, &a.note)
            .cmp(&(&b.label, b.resets_at_unix, b.observed_at_unix, &b.note))
            .then_with(|| {
                a.remaining_percent
                    .partial_cmp(&b.remaining_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    Some(windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep repeated meters and exact values, not what rounds to the same text.
    #[test]
    fn whole_readings() {
        let mut zero = LimitsWindow::new("Weekly".into());
        zero.remaining_percent = Some(0.);
        zero.resets_at_unix = Some(1000);
        let mut other = zero.clone();
        other.remaining_percent = Some(64.1);
        let sample = LimitsSample::new(
            LimitsOrigin::Live,
            500,
            vec![zero.clone(), other.clone(), zero],
        );
        let expected = complete(&sample).unwrap();
        let mut next = sample.clone();
        next.windows.rotate_left(1);
        assert_eq!(complete(&next).unwrap(), expected);
        next.windows[1] = other;
        assert_ne!(complete(&next).unwrap(), expected);
        let changes: [fn(&mut LimitsWindow); 5] = [
            |w| w.remaining_percent = Some(64.2),
            |w| w.resets_at_unix = Some(1001),
            |w| w.note = Some("warning".into()),
            |w| w.observed_at_unix = Some(300),
            |w| w.label = "Daily".into(),
        ];
        for change in changes {
            let mut next = sample.clone();
            change(&mut next.windows[1]);
            assert_ne!(complete(&next).unwrap(), expected);
        }
    }

    /// Missing information or reading-local ordinals cannot establish a match.
    #[test]
    fn incomparable_readings() {
        let mut window = LimitsWindow::new("Weekly".into());
        window.remaining_percent = Some(0.);
        window.resets_at_unix = Some(1000);
        let sample = LimitsSample::new(LimitsOrigin::Live, 500, vec![window]);
        let changes: [fn(&mut LimitsSample); 9] = [
            |s| {
                s.windows[0].proxy = Some(rho_ui_core::LimitsProxyWindow::new(
                    rho_ui_core::LimitsProxyProvider::Codex,
                    std::num::NonZeroUsize::MIN,
                ));
            },
            |s| s.windows[0].label = "Account 1 / Window 1".into(),
            |s| s.partial = true,
            |s| s.origin = LimitsOrigin::Unknown,
            |s| s.windows.clear(),
            |s| s.windows[0].remaining_percent = None,
            |s| s.windows[0].remaining_percent = Some(f64::NAN),
            |s| s.windows[0].resets_at_unix = None,
            |s| s.windows[0].note = Some("unavailable".into()),
        ];
        for change in changes {
            let mut next = sample.clone();
            change(&mut next);
            assert!(complete(&next).is_none());
        }
    }
}
