use rho_ui_core::{
    fake_daemon::{
        FakeDaemon, LimitsReadParams, LimitsScope, LimitsSection, LimitsSectionId, Script,
    },
    LimitsError, LimitsFailure, LimitsOrigin, LimitsProxyProvider, LimitsProxyWindow, LimitsSample,
    LimitsWindow,
};

use super::{block_on, connect};

/// Equal display names don't join sources. Only an explicit refresh of
/// the second row should send its exact ID, on the original connection.
#[test]
fn provider_limits_follow_the_returned_source() {
    let fake = FakeDaemon::start(Script::default());
    let mut first = LimitsSection::new(LimitsSectionId::new("z".into()), "Same".into());
    let mut zero = LimitsWindow::new("Weekly".into());
    zero.remaining_percent = Some(0.0);
    zero.observed_at_unix = Some(20);
    zero.resets_at_unix = Some(90);
    zero.note = Some("critical".into());
    let mut unknown = LimitsWindow::new("Daily".into());
    unknown.note = Some("1 skipped: private diagnostic".into());
    let mut notice = LimitsWindow::new("Monitor".into());
    notice.note = Some("management request failed; check the service".into());
    let mut skipped = LimitsWindow::new("Monitor".into());
    skipped.note = Some("4 skipped: no usable quota plugin".into());
    let mut observed = LimitsSample::new(
        LimitsOrigin::Observed,
        25,
        vec![zero, unknown, notice, skipped],
    );
    observed.partial = true;
    first.sample = Some(observed.clone());
    first.sample.as_mut().unwrap().windows[0].proxy = Some(LimitsProxyWindow::new(
        LimitsProxyProvider::Codex,
        std::num::NonZeroUsize::MIN,
    ));
    let id = LimitsSectionId::new("a:opaque / 2".into());
    let mut second = LimitsSection::new(id.clone(), first.label.clone());
    second.refreshable = true;
    fake.answer_limits(vec![first, second.clone()]);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let rows = daemon.provider_limits().await.expect("snapshot");
        let [a, b] = rows.as_slice() else {
            panic!("two sources")
        };
        assert!(!a.same_source(b));
        observed.windows[1].note = None;
        observed.windows[2].note = Some("unavailable".into());
        assert_eq!(a.sample(), Some(&observed));
        assert!(!a.can_refresh());
        assert!(a.refresh().await.is_err());
        assert!(b.sample().is_none());
        let passive = LimitsReadParams::snapshot(LimitsScope::Stored);
        assert_eq!(fake.limits_reads(), std::slice::from_ref(&passive));

        second.refreshable = false;
        second.sample = Some(LimitsSample::new(LimitsOrigin::Cached, 17, vec![]));
        second.failure = Some(LimitsFailure::RateLimited);
        fake.answer_limits(vec![second.clone()]);
        let cached = b.refresh().await.expect("refresh").expect("still present");
        assert_eq!(
            fake.limits_reads(),
            [passive, LimitsReadParams::refresh(LimitsScope::Stored, id)]
        );
        assert!(cached.same_source(b));
        assert!(!cached.can_refresh());
        assert_eq!(cached.failure(), Some(LimitsFailure::RateLimited));
        assert_eq!(cached.sample(), second.sample.as_ref());
        let (other, _other_events) = connect(&fake).await;
        assert!(!cached.same_source(&other.provider_limits().await.expect("new view")[0]));
    });
}

/// A stale or ambiguous reply is neither a replacement nor a removal.
#[test]
fn provider_limits_only_remove_on_an_empty_reply() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        assert_eq!(
            daemon.provider_limits().await.unwrap_err(),
            LimitsError::Unsupported
        );
        let mut one = LimitsSection::new(LimitsSectionId::new("one".into()), "Example".into());
        one.refreshable = true;
        fake.answer_limits(vec![one.clone(), one.clone()]);
        assert_eq!(
            daemon.provider_limits().await.unwrap_err(),
            LimitsError::Unavailable
        );
        fake.answer_limits(vec![one.clone()]);
        let row = daemon.provider_limits().await.expect("snapshot").remove(0);
        let mut other = one.clone();
        other.id = LimitsSectionId::new("other".into());
        for answer in [
            vec![one.clone(), other.clone()],
            vec![other.clone(), one],
            vec![other],
        ] {
            fake.answer_refresh(answer);
            assert_eq!(row.refresh().await.unwrap_err(), LimitsError::Unavailable);
        }
        fake.answer_refresh(vec![]);
        assert!(row.refresh().await.expect("removed").is_none());
    });
}
