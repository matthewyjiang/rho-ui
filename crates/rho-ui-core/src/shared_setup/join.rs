//! Having machines sync, as a person confirmed it: read them once more,
//! start on each, then settle every setting as the comparison says.

use futures::future::{join, join_all};
use rho_protocol::{
    methods::{SharedStopParams, SharedWriter},
    SettingKey,
};

use super::{
    plain, settle::keep_separate, use_on, Answer, Comparison, Daemons, Left, Machine, Overview,
    Reach, Stopped, Wanted,
};
use crate::{Daemon, DaemonError, MachineId};

/// Machines didn't start to sync. No setting has changed then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotSynced {
    /// Why.
    pub why: WhyNot,
    /// Those that may sync all the same: the answer was lost with which they
    /// started, or stopped again.
    pub unanswered: Vec<MachineId>,
}

/// Why machines didn't start to sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhyNot {
    /// What the person agreed to isn't what holds now: compare again.
    Changed,
    /// This machine couldn't be asked.
    Failed {
        /// Which machine.
        machine: MachineId,
        /// Why.
        error: DaemonError,
    },
}

/// A setting that isn't yet as the person chose on one machine. It shows
/// again as a difference when the machines are compared the next time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    /// Which machine.
    pub machine: MachineId,
    /// The setting's key, or the one that leads its group.
    pub item: SettingKey,
    /// Its label.
    pub setting: String,
    /// Why.
    pub left: Left,
}

/// Has `machines`, each with its name, sync their settings as `agreed` says.
/// The settings that match are shared, those with an answer get it on every
/// machine, and the rest stay as they are on each. Returns what couldn't be
/// done yet.
///
/// # Errors
///
/// When a machine can't be read or started, or the machines don't compare as
/// in `agreed` any more. Those that this had start are stopped again.
pub async fn sync(
    machines: &[(MachineId, String)],
    daemons: &Daemons,
    agreed: &Comparison,
) -> Result<Vec<Unfinished>, NotSynced> {
    let before = read(machines, daemons, agreed).await;
    let before = before.map_err(|why| NotSynced {
        why,
        unanswered: Vec::new(),
    })?;
    let started = start(&before, daemons).await?;
    // With the names they sync under, which every change needs.
    match read(machines, daemons, agreed).await {
        Ok(now) => Ok(settle_all(&now, daemons, agreed).await),
        Err(why) => {
            let unanswered = stop(started).await;
            Err(NotSynced { why, unanswered })
        }
    }
}

/// Reads every machine, as long as all of them still compare as in `agreed`.
async fn read(
    machines: &[(MachineId, String)],
    daemons: &Daemons,
    agreed: &Comparison,
) -> Result<Overview, WhyNot> {
    let read = machines.iter().map(|(id, name)| async move {
        let failed = |error| WhyNot::Failed {
            machine: id.clone(),
            error,
        };
        let daemon = daemons.get(id).ok_or_else(|| failed(DaemonError::Closed))?;
        let reading = daemon.shared_setup().await.map_err(failed)?;
        if reading.trouble().is_some() {
            return Err(WhyNot::Changed);
        }
        Ok(Machine {
            id: id.clone(),
            name: name.clone(),
            daemon: None,
            reach: Reach::Read(reading),
        })
    });
    let read: Result<Vec<_>, _> = join_all(read).await.into_iter().collect();
    let overview = Overview::new(read?);
    let mut comparison = Comparison::new(&overview);
    comparison.keep_answers(agreed);
    if comparison == *agreed {
        Ok(overview)
    } else {
        Err(WhyNot::Changed)
    }
}

/// A machine that [`start`] started, with the name it syncs under.
type Started<'a> = (&'a MachineId, &'a Daemon, SharedWriter);

/// Starts each machine that doesn't sync yet, all of them or none, and
/// returns those it started.
async fn start<'a>(
    overview: &'a Overview,
    daemons: &'a Daemons,
) -> Result<Vec<Started<'a>>, NotSynced> {
    let joining = overview.machines().iter().filter_map(|machine| {
        let syncs = machine.reach.reading()?.is_syncing();
        let daemon = daemons.get(&machine.id)?;
        (!syncs).then_some((&machine.id, daemon))
    });
    let answers = joining.map(|(id, daemon)| async move {
        let writer = daemon.start_sharing().await;
        (id, daemon, writer)
    });
    let mut started = Vec::new();
    let mut unanswered = Vec::new();
    let mut failed = None;
    for (machine, daemon, writer) in join_all(answers).await {
        match writer {
            Ok(writer) => started.push((machine, daemon, writer)),
            Err(error) => {
                if error.lost_answer() {
                    unanswered.push(machine.clone());
                }
                failed.get_or_insert_with(|| WhyNot::Failed {
                    machine: machine.clone(),
                    error,
                });
            }
        }
    }
    match failed {
        None => Ok(started),
        Some(why) => {
            unanswered.extend(stop(started).await);
            Err(NotSynced { why, unanswered })
        }
    }
}

/// Has the machines that [`start`] started stop again, and returns those
/// that didn't answer. They share nothing, and may show as syncing.
async fn stop(started: Vec<Started<'_>>) -> Vec<MachineId> {
    let stops = started.into_iter().map(|(id, daemon, writer)| async move {
        let params = SharedStopParams::new(writer);
        let is_unanswered = match daemon.stop_sharing(&params).await {
            Ok(stopped) => stopped == Stopped::Unknown,
            Err(error) => error.lost_answer(),
        };
        is_unanswered.then(|| id.clone())
    });
    join_all(stops).await.into_iter().flatten().collect()
}

/// Carries out `agreed`, all settings at once. Rare is one whose value hangs
/// on another's, such as an agent's model without a provider of its own: it
/// may end as moved, and shows as a difference again.
async fn settle_all(
    overview: &Overview,
    daemons: &Daemons,
    agreed: &Comparison,
) -> Vec<Unfinished> {
    let label = |key: &SettingKey| {
        let mut readings = overview.machines().iter().filter_map(|m| m.reach.reading());
        readings
            .find(|reading| reading.spec(key).is_some())
            .map_or_else(|| plain(key.as_str()), |reading| reading.label(key))
    };
    let unfinished = |machine: MachineId, item: &SettingKey, left: Left| Unfinished {
        machine,
        item: item.clone(),
        setting: label(item),
        left,
    };
    let matched = agreed.matched.iter().map(|matched| Wanted {
        item: matched.item.clone(),
        value: matched.value.clone(),
        on: matched.machines.clone(),
    });
    let chosen = agreed.differences.iter().filter_map(|difference| {
        let Answer::Use(chosen) = difference.answer else {
            return None;
        };
        let machines = difference.machines.iter();
        Some(Wanted {
            item: difference.item.clone(),
            value: difference.choices.get(chosen)?.value.clone(),
            on: machines
                .map(|held| (held.machine.clone(), held.value.clone()))
                .collect(),
        })
    });
    let used = matched.chain(chosen).map(|wanted| async move {
        let settled = use_on(overview, daemons, &wanted).await;
        settled
            .into_iter()
            // Only those compared have an answer to carry out.
            .filter(|settled| wanted.on.iter().any(|(id, _)| *id == settled.machine))
            .filter_map(|settled| Some(unfinished(settled.machine, &wanted.item, settled.left?)))
            .collect::<Vec<_>>()
    });
    let separate = agreed
        .differences
        .iter()
        .filter(|difference| difference.answer == Answer::KeepSeparate);
    let kept = separate.map(|kept| async move {
        let left = keep_separate(overview, daemons, kept).await;
        left.into_iter()
            .map(|(machine, left)| unfinished(machine, &kept.item, left))
            .collect::<Vec<_>>()
    });
    let (used, kept) = join(join_all(used), join_all(kept)).await;
    used.into_iter().chain(kept).flatten().collect()
}
