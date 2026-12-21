//! Window identity and relative capacity are local to a single monitor sample.
//! Neither a display label nor a missing factor can establish comparability.

use std::collections::HashSet;
use std::num::NonZeroU8;

use rho_ui_core::{LimitsProxyKind, LimitsProxyProvider, LimitsProxyWindow, LimitsWindow};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Provider {
    Claude,
    Codex,
    Mistral,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Weekly,
    WeeklyFable,
    FiveHour,
}

fn provider(id: LimitsProxyProvider) -> Option<Provider> {
    match id {
        LimitsProxyProvider::Claude => Some(Provider::Claude),
        LimitsProxyProvider::Codex => Some(Provider::Codex),
        LimitsProxyProvider::Mistral => Some(Provider::Mistral),
        _ => None,
    }
}

fn comparable(service: Provider, scope: Option<LimitsProxyKind>) -> Option<Kind> {
    match (service, scope?) {
        (Provider::Claude | Provider::Codex, LimitsProxyKind::Weekly) => Some(Kind::Weekly),
        (Provider::Claude | Provider::Codex, LimitsProxyKind::FiveHour) => Some(Kind::FiveHour),
        (Provider::Claude, LimitsProxyKind::WeeklyFable) => Some(Kind::WeeklyFable),
        _ => None,
    }
}

pub(super) struct Summary {
    pub(super) groups: Vec<Group>,
    pub(super) ungrouped: Vec<usize>,
}

pub(super) struct Group {
    pub provider: Provider,
    pub accounts: usize,
    pub rows: Vec<Row>,
}

pub(super) enum Row {
    Individual(usize),
    Comparable {
        kind: Kind,
        originals: Vec<Original>,
        reporting: usize,
        remaining: Remaining,
    },
}

pub(super) struct Original {
    pub index: usize,
    pub weight: Option<NonZeroU8>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Remaining {
    Unknown,
    Direct(f64),
    Estimate(f64),
    AccountAverage(f64),
    WeightUnavailable,
}

impl Summary {
    pub(super) fn new(windows: &[LimitsWindow]) -> Option<Self> {
        let mut ungrouped = Vec::new();
        let mut groups = Vec::new();
        let mut seen = HashSet::new();
        for (index, window) in windows.iter().enumerate() {
            let Some(service) = window.proxy.and_then(|p| provider(p.provider)) else {
                ungrouped.push(index);
                continue;
            };
            if seen.insert(service) {
                let entries: Vec<_> = windows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, w)| {
                        let proxy = w.proxy?;
                        (provider(proxy.provider) == Some(service))
                            .then(|| (i, proxy, comparable(service, proxy.kind)))
                    })
                    .collect();
                groups.push(Group::new(service, &entries, windows));
            }
        }
        if groups.is_empty() {
            return None;
        }
        Some(Self { groups, ungrouped })
    }
}

impl Group {
    fn new(
        provider: Provider,
        entries: &[(usize, LimitsProxyWindow, Option<Kind>)],
        windows: &[LimitsWindow],
    ) -> Self {
        let mut accounts = HashSet::new();
        // A duplicate on one account makes that whole kind ambiguous.
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        for &(_, entry, scope) in entries {
            accounts.insert(entry.account);
            if let Some(kind) = scope {
                if !seen.insert((entry.account, kind)) {
                    ambiguous.insert(kind);
                }
            }
        }
        let mut rows = Vec::new();
        let mut emitted = HashSet::new();
        for &(index, _, scope) in entries {
            let Some(kind) = scope.filter(|k| !ambiguous.contains(k)) else {
                rows.push(Row::Individual(index));
                continue;
            };
            if !emitted.insert(kind) {
                continue;
            }
            let originals: Vec<_> = entries
                .iter()
                .filter(|(_, _, k)| *k == Some(kind))
                .map(|&(index, e, _)| Original {
                    index,
                    weight: e.estimated_weight,
                })
                .collect();
            let reports: Vec<_> = originals
                .iter()
                .filter_map(|original| {
                    let left = windows[original.index].remaining_percent?;
                    Some((left, original.weight))
                })
                .collect();
            rows.push(Row::Comparable {
                kind,
                originals,
                reporting: reports.len(),
                remaining: summarize(provider, &reports),
            });
        }
        Self {
            provider,
            accounts: accounts.len(),
            rows,
        }
    }
}

fn summarize(provider: Provider, reports: &[(f64, Option<NonZeroU8>)]) -> Remaining {
    match reports {
        [] => Remaining::Unknown,
        [(left, _)] => Remaining::Direct(*left),
        _ => {
            let (mut weighted, mut capacity) = (0., 0.);
            for (left, weight) in reports {
                let Some(factor) = weight else {
                    if provider != Provider::Claude {
                        return Remaining::WeightUnavailable;
                    }
                    let (sum, count) = reports
                        .iter()
                        .fold((0., 0.), |(sum, count), (left, _)| (sum + left, count + 1.));
                    return Remaining::AccountAverage(sum / count);
                };
                let factor = f64::from(factor.get());
                weighted += left * factor;
                capacity += factor;
            }
            Remaining::Estimate(weighted / capacity)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroUsize;
    use LimitsProxyKind::{FiveHour, Weekly, WeeklyFable};

    fn reading(
        account: usize,
        scope: LimitsProxyKind,
        left: Option<f64>,
        weight: u8,
    ) -> LimitsWindow {
        let mut window = LimitsWindow::new("Same label".into());
        let mut proxy = LimitsProxyWindow::new(
            LimitsProxyProvider::Claude,
            NonZeroUsize::new(account).expect("account"),
        );
        proxy.kind = Some(scope);
        proxy.estimated_weight = NonZeroU8::new(weight);
        window.proxy = Some(proxy);
        window.remaining_percent = left;
        window
    }

    /// A repeated window has no cross-account identity. Leave all of that
    /// kind individual while preserving untyped rows and independent kinds.
    #[test]
    fn ambiguous_windows() {
        let other = |service, scope| {
            let mut window = reading(3, scope, Some(10.), 1);
            window.proxy.as_mut().unwrap().provider = service;
            window
        };
        let windows = [
            reading(1, Weekly, Some(10.), 1),
            LimitsWindow::new("Claude 1 / Weekly".into()),
            reading(2, Weekly, Some(10.), 1),
            reading(1, Weekly, Some(10.), 1),
            reading(2, FiveHour, Some(10.), 1),
            reading(1, LimitsProxyKind::Unknown, Some(10.), 1),
            other(LimitsProxyProvider::Unknown, Weekly),
            other(LimitsProxyProvider::Mistral, Weekly),
            other(LimitsProxyProvider::Codex, WeeklyFable),
        ];
        let result = Summary::new(&windows).expect("known subscriptions");
        assert_eq!(result.ungrouped, [1, 6]);
        let [group, mistral, codex] = result.groups.as_slice() else {
            panic!("three recognized providers")
        };
        assert!(matches!(mistral.rows.as_slice(), [Row::Individual(7)]));
        assert!(matches!(codex.rows.as_slice(), [Row::Individual(8)]));
        assert_eq!(group.accounts, 2);
        assert!(matches!(
            &group.rows[..],
            [
                Row::Individual(0),
                Row::Individual(2),
                Row::Individual(3),
                Row::Comparable {
                    kind: Kind::FiveHour,
                    reporting: 1,
                    ..
                },
                Row::Individual(5),
            ]
        ));
    }

    /// Fable cannot borrow an estimate from the same accounts' general limits.
    #[test]
    fn weekly_scopes() {
        let windows = [
            reading(1, Weekly, Some(99.), 5),
            reading(1, WeeklyFable, Some(100.), 0),
            reading(2, Weekly, Some(95.), 10),
            reading(2, WeeklyFable, Some(91.), 0),
        ];
        let summary = Summary::new(&windows).expect("typed windows");
        let [Row::Comparable {
            kind: Kind::Weekly,
            remaining: weekly,
            ..
        }, Row::Comparable {
            kind: Kind::WeeklyFable,
            remaining: fable,
            ..
        }] = summary.groups[0].rows.as_slice()
        else {
            panic!("two scopes")
        };
        assert_eq!(*weekly, Remaining::Estimate(1445. / 15.));
        assert_eq!(*fable, Remaining::AccountAverage(95.5));
    }

    /// Missing capacity is not a unit weight; a missing report is not zero.
    #[test]
    fn reporting_accounts() {
        use Remaining::{AccountAverage, Direct, Estimate, Unknown};
        assert_eq!(
            summarize(Provider::Codex, &[(0., NonZeroU8::new(1)), (29., None)]),
            Remaining::WeightUnavailable
        );
        for (left, weights, count, expected) in [
            ([None, None, None], [1, 5, 10], 0, Unknown),
            (
                [Some(0.), Some(29.), None],
                [10, 1, 0],
                2,
                Estimate(29. / 11.),
            ),
            ([Some(0.), None, None], [0, 5, 10], 1, Direct(0.)),
            ([None, Some(74.), None], [0, 0, 0], 1, Direct(74.)),
            (
                [Some(0.), Some(29.), None],
                [5, 1, 10],
                2,
                Estimate(29. / 6.),
            ),
            (
                [Some(0.), Some(29.), None],
                [1, 5, 0],
                2,
                Estimate(145. / 6.),
            ),
            (
                [Some(99.25), Some(95.5), None],
                [5, 10, 0],
                2,
                Estimate(96.75),
            ),
            (
                [Some(0.), Some(29.), None],
                [5, 0, 0],
                2,
                AccountAverage(14.5),
            ),
            (
                [Some(99.), Some(95.), None],
                [0, 0, 0],
                2,
                AccountAverage(97.),
            ),
            (
                [Some(0.), Some(29.), Some(51.)],
                [5, 1, 10],
                3,
                Estimate(539. / 16.),
            ),
        ] {
            let windows = [0, 1, 2].map(|i| reading(i + 1, Weekly, left[i], weights[i]));
            let projection = Summary::new(&windows).expect("typed windows");
            let [group] = projection.groups.as_slice() else {
                panic!("one provider")
            };
            let [Row::Comparable {
                reporting,
                remaining,
                originals,
                ..
            }] = group.rows.as_slice()
            else {
                panic!("one weekly summary")
            };
            assert_eq!((*reporting, group.accounts, originals.len()), (count, 3, 3));
            assert_eq!(remaining, &expected);
        }
    }
}
