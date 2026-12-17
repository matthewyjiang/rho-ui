use super::*;
use chrono::TimeDelta;

#[test]
fn only_identical_completed_hours_combine() {
    let now = "2026-12-16T00:59:59Z".parse().expect("UTC");
    let hour = TimeDelta::hours(1);
    let midnight = "2026-12-16T00:00:00Z"
        .parse::<DateTime<Utc>>()
        .expect("UTC");
    let grid = Range::Week.ending_at(now);
    assert_eq!(grid.edges()[0], midnight - TimeDelta::days(7));
    assert_eq!(grid.edges()[7], midnight);
    assert_eq!(
        Range::Day.ending_at(now + hour).edges()[0],
        midnight - TimeDelta::hours(23)
    );
    let later = Range::Week.ending_at(now + hour);
    assert_eq!(later.edges()[6..], [midnight, midnight + hour]);
    let mut report = Report::empty(grid);
    assert!(!report.include(&Report::empty(later)));
    assert!(report.include(&Report::empty(Range::Week.ending_at(midnight))));
}

/// Two providers share one session per home. One provider has no price but
/// leads in tokens. Neither the other provider nor an empty bucket fills gaps.
#[test]
fn providers_overlap_but_homes_do_not() {
    let grid = Range::Week.ending_at("2026-12-16T21:12:00Z".parse().expect("UTC"));
    let known = |known| Count { known, missing: 0 };
    let series = |id, tokens, unpriced| {
        let mut points = vec![Activity::default(); 7];
        points[2] = Activity {
            requests: 1,
            tokens: known(tokens),
            unpriced,
            reported: (1 - unpriced) * u128::from(u64::MAX),
            ..Activity::default()
        };
        Series {
            provider: Provider::new(id).unwrap(),
            sessions: known(1),
            points,
        }
    };
    let home = Report {
        grid,
        sessions: known(1),
        providers: BTreeMap::from([
            (UsageProvider::Other, series(UsageProvider::Other, 40, 1)),
            (UsageProvider::OpenAi, series(UsageProvider::OpenAi, 2, 0)),
        ]),
    };
    let mut both = home.clone();
    assert!(both.include(&home));
    let cost = both.select(None, Metric::Cost);
    assert_eq!(cost.sessions, known(2));
    assert_eq!(cost.rows[0].provider.label, "OpenAI");
    assert_eq!(
        cost.total.amount(Metric::Cost),
        Count {
            known: 2 * u128::from(u64::MAX),
            missing: 2
        }
    );
    let tokens = both.select(None, Metric::Tokens);
    assert_eq!(tokens.rows[0].provider.label, "Other");
    assert_eq!(tokens.total.tokens, known(84));
    let other = both.select(Provider::new(UsageProvider::Other), Metric::Cost);
    assert_eq!(other.sessions, known(2));
    assert_eq!(other.total.tokens, known(80));
    assert!(other.rows[0].points[1].complete(Metric::Cost));
    assert!(!other.rows[0].points[2].complete(Metric::Cost));
}

/// A bad home must not silently contribute some providers or a truncated day.
#[test]
fn reject_inconsistent_history() {
    use rho_protocol::{UsageHistoryReadResponse, UsageProvider, UsageSeries};
    let range = Range::Day;
    let mut response = UsageHistoryReadResponse::empty(range.period().edges_ms(0).unwrap());
    let mut series = UsageSeries::empty(UsageProvider::Other, 24);
    series.buckets[0].requests = 1;
    series.buckets[0].cost.unpriced_requests = 1;
    series.sessions.missing_requests = 1;
    response.sessions = series.sessions;
    response.providers.push(series);
    assert!(Report::validated(range, response.clone()).is_some());
    let corruptions: &[fn(&mut UsageHistoryReadResponse)] = &[
        |r| r.edges_ms[1] += 1,
        |r| r.providers[0].provider = UsageProvider::Unknown,
        |r| r.providers.push(r.providers[0].clone()),
        |r| r.providers[0].buckets.truncate(23),
        |r| r.sessions.distinct = 1,
        |r| r.providers[0].buckets[0].output.missing_requests = 2,
        |r| r.providers[0].buckets[0].cost.estimated_requests = u64::MAX,
    ];
    for corrupt in corruptions {
        let mut invalid = response.clone();
        corrupt(&mut invalid);
        assert!(Report::validated(range, invalid).is_none());
    }
}
