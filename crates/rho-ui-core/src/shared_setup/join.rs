//! Having machines sync, as a person confirmed it: read them once more,
//! start on each, then settle every setting as the comparison says.

use futures::future::join_all;

use super::{
    plain, use_on, Answer, Comparison, Daemons, Left, Machine, Overview, Reach, Shared, Standing,
    Wanted,
};
use crate::{DaemonError, MachineId};

/// Why machines didn't start to sync. No setting has changed then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotSynced {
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
    /// The setting's label.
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
/// When a machine can't be read or started, or what `agreed` changes isn't
/// what it would change now. The machines that this had start are stopped
/// again.
pub async fn sync(
    machines: &[(MachineId, String)],
    daemons: &Daemons,
    agreed: &Comparison,
) -> Result<Vec<Unfinished>, NotSynced> {
    let before = read(machines, daemons).await?;
    let mut comparison = Comparison::new(&before);
    if !comparison.keep_answers(agreed) || comparison.changes() != agreed.changes() {
        return Err(NotSynced::Changed);
    }
    start(&before, daemons).await?;
    // With the names they sync under, which every change needs.
    let now = read(machines, daemons).await?;
    Ok(settle_all(&now, daemons, &comparison).await)
}

/// Reads every machine: one whose settings aren't known can't join.
async fn read(machines: &[(MachineId, String)], daemons: &Daemons) -> Result<Overview, NotSynced> {
    let read = machines.iter().map(|(id, name)| async move {
        let failed = |error| NotSynced::Failed {
            machine: id.clone(),
            error,
        };
        let daemon = daemons.get(id).ok_or_else(|| failed(DaemonError::Closed))?;
        let reading = daemon.shared_setup().await.map_err(failed)?;
        if reading.trouble().is_some() {
            return Err(NotSynced::Changed);
        }
        Ok(Machine {
            id: id.clone(),
            name: name.clone(),
            reach: Reach::Read(reading),
        })
    });
    let read: Result<Vec<_>, _> = join_all(read).await.into_iter().collect();
    Ok(Overview::new(read?))
}

/// Starts each machine that doesn't sync yet: all of them, or none.
async fn start(overview: &Overview, daemons: &Daemons) -> Result<(), NotSynced> {
    let joining = overview.machines().iter().filter_map(|machine| {
        let syncs = machine.reach.reading()?.is_syncing();
        let daemon = daemons.get(&machine.id)?;
        (!syncs).then_some((&machine.id, daemon))
    });
    let started = joining.map(|(id, daemon)| async move {
        let writer = daemon.start_sharing().await;
        (id, daemon, writer)
    });
    let started = join_all(started).await;
    let Some((machine, error)) = started
        .iter()
        .find_map(|(id, _, writer)| Some((*id, writer.as_ref().err()?)))
    else {
        return Ok(());
    };
    let undo = started.iter().filter_map(|(_, daemon, writer)| {
        let writer = writer.as_ref().ok()?.clone();
        Some(async move {
            let stop = rho_protocol::methods::SharedStopParams::new(writer);
            daemon.stop_sharing(&stop).await
        })
    });
    // One that can't be stopped shares nothing, and shows as syncing.
    join_all(undo).await;
    Err(NotSynced::Failed {
        machine: machine.clone(),
        error: error.clone(),
    })
}

async fn settle_all(
    overview: &Overview,
    daemons: &Daemons,
    comparison: &Comparison,
) -> Vec<Unfinished> {
    let mut unfinished = Vec::new();
    let label = |key| {
        let mut readings = overview.machines().iter().filter_map(|m| m.reach.reading());
        readings
            .find(|reading| reading.spec(key).is_some())
            .map_or_else(|| plain(key.as_str()), |reading| reading.label(key))
    };
    let mut wanted: Vec<Wanted> = Vec::new();
    for matched in &comparison.matched {
        wanted.push(Wanted {
            item: matched.item.clone(),
            value: matched.value.clone(),
            on: matched.machines.clone(),
        });
    }
    for difference in &comparison.differences {
        let value = |choice: usize| Some(difference.choices.get(choice)?.value.clone());
        if let Answer::Use(chosen) = difference.answer {
            let on = difference
                .machines
                .iter()
                .filter_map(|held| Some((held.machine.clone(), value(held.choice)?)));
            wanted.extend(value(chosen).map(|value| Wanted {
                item: difference.item.clone(),
                value,
                on: on.collect(),
            }));
            continue;
        }
        // Kept separate: nothing to say, unless a value is shared already.
        let row = overview.row(&difference.item);
        if row.shared == Shared::Separate {
            continue;
        }
        let keep = row
            .machines
            .iter()
            .filter(|held| held.standing == Standing::Unanswered)
            .filter_map(|held| Some((held, daemons.get(&held.machine)?, held.keep()?)));
        for (held, daemon, params) in keep {
            if let Err(why) = daemon.override_setting(&params).await {
                unfinished.push(Unfinished {
                    machine: held.machine.clone(),
                    setting: difference.label.clone(),
                    left: Left::Refused(why),
                });
            }
        }
    }
    for wanted in &wanted {
        let settled = use_on(overview, daemons, wanted).await;
        unfinished.extend(settled.into_iter().filter_map(|settled| {
            // Only those compared have an answer to carry out.
            wanted
                .on
                .iter()
                .any(|(machine, _)| *machine == settled.machine)
                .then_some(())?;
            Some(Unfinished {
                machine: settled.machine,
                setting: label(&wanted.item),
                left: settled.left?,
            })
        }));
    }
    unfinished
}
