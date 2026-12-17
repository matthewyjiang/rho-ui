//! Comparable, per-home usage. Only additive quantities cross time buckets;
//! distinct sessions always come from the whole period for the chosen scope.

use std::collections::BTreeMap;
use std::ops::AddAssign;

mod validate;
use chrono::{DateTime, Utc};
use rho_protocol::UsagePeriod;
pub use rho_protocol::UsageProvider;

/// Failures have no usable history, including on a previously working route.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UsageError {
    /// Predates history reads.
    #[error("Usage not supported")]
    Unsupported,
    /// This connection does not have access.
    #[error("Access denied")]
    Denied,
    /// No usable snapshot.
    #[error("Usage unavailable")]
    Unavailable,
}

/// The most recent completed UTC hours or calendar dates.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Range {
    /// Rolling hours.
    Day,
    /// Seven dates.
    #[default]
    Week,
    /// Thirty dates.
    ThirtyDays,
    /// Ninety dates.
    NinetyDays,
}

/// Exact UTC bucket boundaries, including the exclusive end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid(Vec<DateTime<Utc>>);

impl Range {
    pub(crate) fn period(self) -> UsagePeriod {
        match self {
            Self::Day => UsagePeriod::Hours24,
            Self::Week => UsagePeriod::Days7,
            Self::ThirtyDays => UsagePeriod::Days30,
            Self::NinetyDays => UsagePeriod::Days90,
        }
    }

    /// The last date can be partial. Midnight closes the previous date.
    ///
    /// # Panics
    /// If the range would predate chrono's minimum date.
    pub fn ending_at(self, now: DateTime<Utc>) -> Grid {
        Grid(
            self.period()
                .edges_ms(now.timestamp_millis())
                .expect("chrono timestamp fits Unix milliseconds")
                .into_iter()
                .map(|ms| DateTime::from_timestamp_millis(ms).expect("range within UTC calendar"))
                .collect(),
        )
    }
}

impl Grid {
    /// Start of each bucket and the exclusive end, in order.
    pub fn edges(&self) -> &[DateTime<Utc>] {
        &self.0
    }
}

/// One subtotal with independent coverage. Missing requests contribute
/// neither a zero nor an estimate to the known amount.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    /// Known amount (integer USD micros for cost).
    pub known: u128,
    /// Requests with no value.
    pub missing: u128,
}

impl AddAssign for Count {
    fn add_assign(&mut self, rhs: Self) {
        self.known += rhs.known;
        self.missing += rhs.missing;
    }
}

/// A ranking and chart measure.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Metric {
    /// Reported plus estimated USD micros.
    #[default]
    Cost,
    /// Recorded totals, independent of the split.
    Tokens,
}

/// Additive activity for any number of homes, providers and buckets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Activity {
    /// Recorded attempts, including retries and failures.
    pub requests: u128,
    /// Reported USD micros.
    pub reported: u128,
    /// Estimated USD micros.
    pub estimated: u128,
    /// Attempts with no usable price.
    pub unpriced: u128,
    /// Estimates missing some counts or rates.
    pub incomplete: u128,
    /// Estimates using another route's rates.
    pub borrowed: u128,
    /// Overall tokens, not necessarily the sum of the split.
    pub tokens: Count,
    /// Uncached input, output, cache reads, cache writes.
    pub split: [Count; 4],
}

impl Activity {
    /// A known subtotal can include incomplete estimates. Inspect [`Self::complete`]
    /// before comparing it with other providers or charting a series.
    pub fn amount(self, metric: Metric) -> Count {
        match metric {
            Metric::Cost => Count {
                known: self.reported + self.estimated,
                missing: self.unpriced,
            },
            Metric::Tokens => self.tokens,
        }
    }

    /// A zero-request bucket is known empty, unlike a price or token gap.
    pub fn complete(self, metric: Metric) -> bool {
        self.amount(metric).missing == 0 && (metric == Metric::Tokens || self.incomplete == 0)
    }
}

impl AddAssign for Activity {
    fn add_assign(&mut self, rhs: Self) {
        self.requests += rhs.requests;
        self.reported += rhs.reported;
        self.estimated += rhs.estimated;
        self.unpriced += rhs.unpriced;
        self.incomplete += rhs.incomplete;
        self.borrowed += rhs.borrowed;
        self.tokens += rhs.tokens;
        for (value, other) in self.split.iter_mut().zip(rhs.split) {
            *value += other;
        }
    }
}

/// A recognized public group, with its label and canonical logo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Provider {
    /// Identity for aggregation and filtering.
    pub id: UsageProvider,
    /// Safe name, independent of local provider settings.
    pub label: &'static str,
    /// The generic group has no brand.
    pub mark: Option<crate::Mark>,
}

/// One provider over a whole period.
#[derive(Debug, Clone)]
struct Series {
    provider: Provider,
    /// Known distinct workspace/session pairs and attempts with missing identity.
    pub sessions: Count,
    /// Activity on the report's grid.
    pub points: Vec<Activity>,
}

/// A selection over one or more independent homes on the same grid.
#[derive(Debug, Clone)]
pub struct Report {
    grid: Grid,
    sessions: Count,
    providers: BTreeMap<UsageProvider, Series>,
}

impl Report {
    /// A home with no activity, or the starting point for a combined selection.
    pub fn empty(grid: Grid) -> Self {
        Self {
            grid,
            sessions: Count::default(),
            providers: BTreeMap::new(),
        }
    }

    /// Grid of every contributing home.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Fold a distinct home into this selection. A mismatched clock or period
    /// leaves the selection untouched.
    #[must_use]
    pub fn include(&mut self, home: &Self) -> bool {
        if self.grid != home.grid {
            return false;
        }
        self.sessions += home.sessions;
        for (&provider, series) in &home.providers {
            let dest = self.providers.entry(provider).or_insert_with(|| Series {
                provider: series.provider,
                sessions: Count::default(),
                points: vec![Activity::default(); series.points.len()],
            });
            dest.sessions += series.sessions;
            for (point, &other) in dest.points.iter_mut().zip(&series.points) {
                *point += other;
            }
        }
        true
    }

    /// Safe provider labels for the picker, independent of metric or ranking.
    pub fn providers(&self) -> impl Iterator<Item = Provider> + '_ {
        self.providers.values().map(|s| s.provider)
    }

    /// Distinct sessions and activity for a provider, or all providers.
    /// Never add session counts across providers.
    pub fn select(&self, provider: Option<Provider>, metric: Metric) -> Selection<'_> {
        let mut total = Activity::default();
        let mut rows = Vec::new();
        for (&id, series) in &self.providers {
            if provider.is_some_and(|p| p.id != id) {
                continue;
            }
            let mut sum = Activity::default();
            for &point in &series.points {
                sum += point;
            }
            total += sum;
            rows.push(Row {
                provider: series.provider,
                sum,
                points: &series.points,
            });
        }
        rows.sort_by_key(|row| {
            let count = row.sum.amount(metric);
            (
                count.missing == row.sum.requests,
                std::cmp::Reverse(count.known),
            )
        });
        Selection {
            sessions: provider.map_or(self.sessions, |selected| {
                self.providers
                    .get(&selected.id)
                    .map_or_else(Count::default, |s| s.sessions)
            }),
            total,
            rows,
        }
    }
}

/// A provider contributing to a selection.
#[derive(Debug)]
pub struct Row<'a> {
    /// Public group.
    pub provider: Provider,
    /// Whole-period activity.
    pub sum: Activity,
    /// Bucket activity, in order.
    pub points: &'a [Activity],
}

/// Period totals and providers ranked by known amount (unavailable last).
#[derive(Debug)]
pub struct Selection<'a> {
    /// Distinct sessions across the entire selection.
    pub sessions: Count,
    /// Activity across the entire selection.
    pub total: Activity,
    /// Ranked series for this selection.
    pub rows: Vec<Row<'a>>,
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
