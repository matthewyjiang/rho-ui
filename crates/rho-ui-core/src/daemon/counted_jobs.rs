//! The job list a [`super::JobFeed`] follows, with the time of each running
//! turn counted here between the daemon's messages. [`TurnInstant`] goes on
//! while the device sleeps, so a sleep needs no new follow.

use std::collections::HashMap;

use rho_protocol::{JobChangedParams, JobId, JobListResponse, JobSummary};

use crate::TurnInstant;

/// The jobs as the daemon sent them, and when each came.
pub(super) struct CountedJobs {
    list: JobListResponse,
    came: HashMap<JobId, TurnInstant>,
}

impl CountedJobs {
    /// `list`, which came at `now`.
    pub(super) fn new(list: JobListResponse, now: TurnInstant) -> Self {
        let came = list.jobs.iter().map(|job| (job.id.clone(), now)).collect();
        Self { list, came }
    }

    /// Applies `changed`, which came at `now`.
    pub(super) fn apply(&mut self, changed: JobChangedParams, now: TurnInstant) {
        let sent = changed.jobs.iter().map(|job| (job.id.clone(), now));
        self.came.extend(sent);
        for id in &changed.removed {
            self.came.remove(id);
        }
        self.list.apply(changed);
    }

    /// The jobs as the daemon last sent them, each turn's time as of then.
    pub(super) fn as_sent(&self) -> &JobListResponse {
        &self.list
    }

    /// When the job of session `session` last came.
    #[cfg(test)]
    pub(super) fn came_of(&self, session: &str) -> Option<TurnInstant> {
        let runs = |job: &&JobSummary| {
            job.session
                .as_ref()
                .is_some_and(|id| id.as_str() == session)
        };
        let job = self.list.jobs.iter().find(runs)?;
        self.came.get(&job.id).copied()
    }

    /// The jobs at `now`: each running turn has run on since its job came.
    pub(super) fn at(&self, now: TurnInstant) -> Vec<JobSummary> {
        let mut jobs = self.list.jobs.clone();
        for job in &mut jobs {
            let live = job.live.as_mut();
            let turn = live.and_then(|live| live.turn_elapsed_ms.as_mut());
            if let (Some(turn), Some(came)) = (turn, self.came.get(&job.id)) {
                let since = now.saturating_duration_since(*came).as_millis();
                *turn = turn.saturating_add(u64::try_from(since).unwrap_or(u64::MAX));
            }
        }
        jobs
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    /// Job `id`, whose turn has run for `ran` seconds.
    fn job(id: &str, ran: Option<u64>) -> JobSummary {
        let ran = ran.map(|ran| ran * 1000);
        serde_json::from_value(json!({"id": id, "kind": "session", "state": "running",
            "workspace": "/w", "created_at": 0, "updated_at": 0,
            "live": {"model": {"provider": "p", "model": "m"}, "turn_elapsed_ms": ran,
                "inputs": []}}))
        .expect("a job")
    }

    /// How many seconds each of `jobs`' turns has run at `now`.
    fn ran(jobs: &CountedJobs, now: TurnInstant) -> Vec<Option<u64>> {
        let ran = |job: &JobSummary| job.live.as_ref()?.turn_elapsed_ms;
        let jobs = jobs.at(now);
        jobs.iter()
            .map(|job| ran(job).map(|ms| ms / 1000))
            .collect()
    }

    /// Each turn runs on from when its own job came: one not sent since
    /// keeps its start, and one sent again, as an older daemon does for its
    /// time alone, counts from the time it carries.
    #[test]
    fn a_turn_runs_on_from_when_its_job_came() {
        let start = TurnInstant::now();
        let at = |seconds| {
            let later = start.checked_add(Duration::from_secs(seconds));
            later.expect("in range")
        };
        let list = vec![job("a", Some(90)), job("b", Some(5)), job("c", None)];
        let mut jobs = CountedJobs::new(JobListResponse { jobs: list }, start);
        assert_eq!(ran(&jobs, at(60)), [Some(150), Some(65), None]);

        let sent = JobChangedParams::new(vec![job("b", Some(65))], Vec::new());
        jobs.apply(sent, at(60));
        assert_eq!(ran(&jobs, at(100)), [Some(190), Some(105), None]);

        // "b" goes, and its ID comes back with a new turn.
        jobs.apply(
            JobChangedParams::new(Vec::new(), vec![JobId::new("b")]),
            at(100),
        );
        jobs.apply(
            JobChangedParams::new(vec![job("b", Some(0))], Vec::new()),
            at(200),
        );
        assert_eq!(ran(&jobs, at(210)), [Some(300), Some(10), None]);
    }
}
