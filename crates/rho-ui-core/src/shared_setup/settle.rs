//! One value for all machines, as a person chose it on screen: publishing
//! it, passing it on, and using it on the machines the screen named.

use std::collections::BTreeMap;

use futures::future::join_all;
use rho_protocol::{
    methods::{
        SharedFollowParams, SharedItem, SharedOnlyHereParams, SharedRecord, SharedSetParams,
        SharedStatus, SharedWriter,
    },
    ModelSelection, SettingKey, SettingValue,
};

use super::{
    allows, current, pending, rules::Specs, seen, Allows, Difference, Effect, Moved, Overview,
    Pending, Reach, Refusal, Shared, SharedValue, Side, Standing,
};
use crate::{Daemon, DaemonError, MachineId};

/// The machines' connections, by the client's name for each.
pub type Daemons = BTreeMap<MachineId, Daemon>;

/// A value a person chose for all machines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// The setting's key, or the one that leads its group.
    pub item: SettingKey,
    /// The value of the whole group.
    pub value: SharedValue,
    /// The machines the screen said would change to it, each with the value
    /// the person saw there: an override it has ends, also one that a
    /// conflict hides. Any other machine keeps its override.
    pub on: Vec<(MachineId, SharedValue)>,
}

/// How a machine came out of [`use_on`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    /// Which machine.
    pub machine: MachineId,
    /// The setting as it stands there now, for [`super::Reading::take`];
    /// `None` when the machine didn't say.
    pub item: Option<SharedItem>,
    /// What keeps the value from being in use there; `None` once it is, and
    /// for a machine that [`Wanted::on`] left its own.
    pub left: Option<Left>,
}

/// What keeps a machine from using the value a person chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
    /// It would allow more there than the screen said: a person must see
    /// what, and agree.
    ApprovalRequired,
    /// It is waiting, and why.
    Pending(Pending),
    /// The machine refused.
    Refused(Refusal),
}

/// One machine that syncs and answers, with the setting as it last said.
struct Party<'a> {
    overview: &'a Overview,
    machine: &'a MachineId,
    daemon: &'a Daemon,
    writer: SharedWriter,
    item: SharedItem,
    specs: &'a Specs,
}

impl Party<'_> {
    /// Takes in `record`, unless the machine has it.
    async fn deliver(&mut self, record: &SharedRecord) -> Result<(), Refusal> {
        if self.item.records.iter().any(|held| held.covers(record)) {
            return Ok(());
        }
        self.item = self
            .daemon
            .share(&SharedSetParams::Deliver {
                writer: self.writer.clone(),
                record: record.clone(),
            })
            .await?;
        Ok(())
    }

    /// Whether every change it holds is one of `known`, or older.
    fn holds_only(&self, known: &[SharedRecord]) -> bool {
        self.item
            .records
            .iter()
            .all(|held| known.iter().any(|record| record.covers(held)))
    }
}

/// Makes `wanted` the value for all machines that sync, and has the machines
/// it names use it. Every machine of `overview` that syncs and answers is in
/// the result; those that don't answer hear of it from the others.
///
/// Nothing is written over what the person didn't see: a change, a value or
/// an effect that isn't as `overview` and `wanted` have it is
/// [`Refusal::Moved`], or [`Left::ApprovalRequired`] for an effect.
pub async fn use_on(overview: &Overview, daemons: &Daemons, wanted: &Wanted) -> Vec<Settled> {
    let mut parties = parties(overview, daemons, &wanted.item);
    let shared = shared_changes(overview, &wanted.item);
    let holds = !shared.is_empty() && shared.iter().all(|record| record.value == wanted.value);
    let known = if holds {
        shared
    } else {
        match publish(&mut parties, &shared, wanted).await {
            Ok(record) => vec![record],
            Err(why) => {
                let is_unanswered = why == Refusal::Failed(DaemonError::NoAnswer);
                return parties
                    .into_iter()
                    .map(|party| Settled {
                        machine: party.machine.clone(),
                        left: Some(if is_unanswered && !party.daemon.missed_answer() {
                            // It only lacks what another was to pass on.
                            Left::Pending(Pending::NotThere)
                        } else {
                            Left::Refused(why.clone())
                        }),
                        item: Some(party.item),
                    })
                    .collect();
            }
        }
    };
    let settled = parties
        .into_iter()
        .map(|party| settle(party, &known, wanted));
    join_all(settled).await
}

/// The changes to `key` that hold on all machines, as far as any knows.
fn shared_changes(overview: &Overview, key: &SettingKey) -> Vec<SharedRecord> {
    let held = overview.machines().iter().filter_map(|machine| {
        let item = machine.reach.reading()?.item(key)?;
        Some(&item.records)
    });
    current(held.flatten()).into_iter().cloned().collect()
}

fn parties<'a>(overview: &'a Overview, daemons: &'a Daemons, key: &SettingKey) -> Vec<Party<'a>> {
    let machines = overview.machines().iter();
    machines
        .filter_map(|machine| {
            let Reach::Read(reading) = &machine.reach else {
                return None;
            };
            reading.trouble().is_none().then_some(())?;
            let item = reading.item(key).cloned();
            Some(Party {
                overview,
                machine: &machine.id,
                daemon: daemons.get(&machine.id)?,
                writer: reading.setup.writer.clone()?,
                // One that doesn't know the setting still passes it on.
                item: item.unwrap_or_else(|| {
                    SharedItem::new(key.clone(), None, Vec::new(), SharedStatus::Separate)
                }),
                specs: &reading.specs,
            })
        })
        .collect()
}

/// Has one of `parties` stamp the wanted value over the changes in `shared`,
/// and returns the new change. It must hold those changes first, as Rho
/// refuses an edit made over others than it holds.
async fn publish(
    parties: &mut [Party<'_>],
    shared: &[SharedRecord],
    wanted: &Wanted,
) -> Result<SharedRecord, Refusal> {
    let has_it = |party: &Party<'_>| {
        let local = party.item.local.as_ref();
        local.is_some_and(|local| local.value == wanted.value)
    };
    let at = parties
        .iter()
        .position(has_it)
        .or_else(|| parties.iter().position(|party| party.item.local.is_some()));
    let party = at
        .and_then(|at| parties.get_mut(at))
        .ok_or(Refusal::Unusable(Pending::UpdateRequired))?;
    for record in shared {
        party.deliver(record).await?;
    }
    if !party.holds_only(shared) {
        return Err(Refusal::Moved(Moved::Shared));
    }
    let local = party.item.local.clone();
    let edit = SharedSetParams::Edit {
        writer: party.writer.clone(),
        item: wanted.item.clone(),
        seen: seen(&party.item),
        value: wanted.value.clone(),
        replaces: None,
        local: local.filter(|local| local.value == wanted.value),
    };
    party.item = party.daemon.share(&edit).await?;
    // It covers every change the machine held, so it is the only one left.
    match party.item.records.as_slice() {
        [made] if made.value == wanted.value => Ok(made.clone()),
        _ => Err(Refusal::Moved(Moved::Shared)),
    }
}

/// Carries out that `kept`, a difference, stays separate where a value is
/// shared already. A machine that nobody asked before keeps its own as an
/// override, also if the shared one hasn't arrived there yet, or follows if
/// it has the same in other words. One that waits for an approval or a
/// sign-in goes on waiting. Returns what couldn't be done.
pub(super) async fn keep_separate(
    overview: &Overview,
    daemons: &Daemons,
    kept: &Difference,
) -> Vec<(MachineId, Left)> {
    let row = overview.row(&kept.item);
    let shared: &[Side] = match &row.shared {
        Shared::Separate => return Vec::new(),
        Shared::Value(side) => std::slice::from_ref(side),
        Shared::Conflict(sides) => sides,
    };
    let (same, own): (Vec<_>, Vec<_>) = parties(overview, daemons, &kept.item)
        .into_iter()
        .filter_map(|party| {
            let held = kept.machines.iter().find(|m| m.machine == *party.machine)?;
            Some((party, &held.value))
        })
        .partition(|(party, value)| {
            let mut sides = shared.iter();
            sides.any(|side| party.specs.same(&side.value, value))
        });
    let changes = shared_changes(overview, &kept.item);
    let mut left = Vec::new();
    if let [side] = shared {
        let wanted = Wanted {
            item: kept.item.clone(),
            value: side.value.clone(),
            on: same
                .iter()
                .map(|(party, value)| (party.machine.clone(), (*value).clone()))
                .collect(),
        };
        let same = same.into_iter();
        let settled = same.map(|(party, _)| settle(party, &changes, &wanted));
        let settled = join_all(settled).await.into_iter();
        left.extend(settled.filter_map(|settled| Some((settled.machine, settled.left?))));
    }
    let unasked = |party: &Party<'_>| {
        let held = row.machines.iter().find(|m| m.machine == *party.machine);
        match held.map(|held| &held.standing) {
            Some(Standing::Unanswered) => true,
            // Without a revision it never used a shared value.
            Some(Standing::Pending(Pending::NotThere)) => {
                let local = party.item.local.as_ref();
                local.is_some_and(|local| local.revision.is_none())
            }
            _ => false,
        }
    };
    let pinned = own
        .into_iter()
        .filter(|(party, _)| unasked(party))
        .map(|(party, value)| {
            let changes = &changes;
            async move {
                let machine = party.machine.clone();
                let refused = pin(party, changes, value).await.err()?;
                Some((machine, Left::Refused(refused)))
            }
        });
    left.extend(join_all(pinned).await.into_iter().flatten());
    left
}

/// Makes `value`, which the person saw on `party`, its own beside `changes`.
async fn pin(
    mut party: Party<'_>,
    changes: &[SharedRecord],
    value: &SharedValue,
) -> Result<(), Refusal> {
    // It takes them in without using them, as nobody was asked there yet, so
    // that one on its way doesn't cross this call.
    for record in changes {
        party.deliver(record).await?;
    }
    let local = party.item.local.clone();
    let local = local.filter(|local| local.value == *value);
    let pin = SharedOnlyHereParams::new(
        party.writer.clone(),
        party.item.item.clone(),
        seen(&party.item),
        local.ok_or(Refusal::Moved(Moved::Local))?,
        value.clone(),
    );
    party.daemon.override_setting(&pin).await?;
    Ok(())
}

/// Passes `known`, the wanted value's changes, to `party`, and has it use the
/// value if `wanted` names it.
async fn settle(mut party: Party<'_>, known: &[SharedRecord], wanted: &Wanted) -> Settled {
    let left = match bring(&mut party, known, wanted).await {
        Ok(left) => left,
        Err(why) => Some(Left::Refused(why)),
    };
    Settled {
        machine: party.machine.clone(),
        item: Some(party.item),
        left,
    }
}

async fn bring(
    party: &mut Party<'_>,
    known: &[SharedRecord],
    wanted: &Wanted,
) -> Result<Option<Left>, Refusal> {
    for record in known {
        party.deliver(record).await?;
    }
    if !party.holds_only(known) {
        return Err(Refusal::Moved(Moved::Shared));
    }
    if party.item.status == SharedStatus::Following {
        return Ok(None);
    }
    let Some((_, shown)) = wanted
        .on
        .iter()
        .find(|(machine, _)| machine == party.machine)
    else {
        // It keeps a value of its own, as the screen left it.
        let keeps = party.item.status == SharedStatus::Override;
        return Ok(if keeps { None } else { waits(&party.item) });
    };
    let Some(local) = party.item.local.clone() else {
        return Ok(Some(Left::Pending(Pending::UpdateRequired)));
    };
    if local.value != *shown {
        return Err(Refusal::Moved(Moved::Local));
    }
    let agreed = match allows(&party.item, &wanted.value) {
        Allows::Effects(effects) => effects,
        Allows::UpdateRequired => return Ok(Some(Left::Pending(Pending::UpdateRequired))),
        // Asked with a yes to nothing, Rho there says what is in the way.
        Allows::Unknown => Vec::new(),
    };
    let said = party
        .overview
        .says(party.machine, &wanted.item, shown, &wanted.value, &agreed);
    if !said {
        return Ok(Some(Left::ApprovalRequired));
    }
    let follow = SharedFollowParams::new(
        party.writer.clone(),
        wanted.item.clone(),
        party.item.records.clone(),
        local,
        agreed,
    );
    party.item = party.daemon.follow_shared(&follow).await?;
    Ok(waits(&party.item))
}

/// What `item` says keeps the shared value out of use, if anything.
fn waits(item: &SharedItem) -> Option<Left> {
    match &item.status {
        SharedStatus::Following => None,
        SharedStatus::ApprovalRequired => Some(Left::ApprovalRequired),
        status => Some(Left::Pending(pending(status).unwrap_or(Pending::NotThere))),
    }
}

impl Overview {
    /// Whether "from `before` to `after`" of the group `item`, as a screen
    /// puts it, says all of `effects`, so that [`use_on`] has `machine` use
    /// `after` without asking. Never when these machines don't all read both
    /// values alike, as with another default: the screen has the words of
    /// one of them. Nor when both values read the same.
    ///
    /// A screen may use it only to decide what to show: nobody agreed to
    /// anything by it. `effects` are those of [`Allows::Effects`]; an answer
    /// that isn't known is never an empty list.
    pub fn says(
        &self,
        machine: &MachineId,
        item: &SettingKey,
        before: &SharedValue,
        after: &SharedValue,
        effects: &[Effect],
    ) -> bool {
        if effects.is_empty() {
            return true;
        }
        let words = |specs: &Specs| {
            let from = specs.text(item, before, &[after]);
            (from, specs.text(item, after, &[before]))
        };
        let machines = self.machines().iter();
        let mut own = None;
        let mut read = Vec::new();
        for (listed, reading) in machines.filter_map(|m| Some((m, m.reach.reading()?))) {
            if listed.id == *machine {
                own = Some(&reading.specs);
            }
            if reading.spec(item).is_some() {
                read.push(words(&reading.specs));
            }
        }
        own.is_some_and(|own| {
            let shown = words(own);
            shown.0 != shown.1
                && read.iter().all(|theirs| *theirs == shown)
                && effects
                    .iter()
                    .all(|effect| says(own, before, after, effect))
        })
    }
}

/// Whether "from `before` to `after`", as the screen put it, says all of
/// `effect`. One that comes from another setting, or from how a model is
/// signed in to, isn't on the screen, and neither is that a new address gets
/// the machine's saved API key.
fn says(specs: &Specs, before: &SharedValue, after: &SharedValue, effect: &Effect) -> bool {
    let of = |value: &SharedValue, key: &SettingKey| {
        let change = value.iter().find(|change| change.key() == key)?;
        specs.effect(change).cloned()
    };
    let text = |value: &SharedValue, key: &SettingKey| match of(value, key) {
        Some(SettingValue::Text(text)) => Some(text),
        _ => None,
    };
    let model = |value: &SharedValue, key: &SettingKey| match of(value, key) {
        Some(SettingValue::Model(model)) => Some(model),
        _ => None,
    };
    match effect {
        Effect::Mode { key, from, to } => {
            text(before, key).as_ref() == Some(from) && text(after, key).as_ref() == Some(to)
        }
        Effect::Classifier {
            key,
            from: Some(from),
            to: Some(to),
        } => {
            let named = |value: &SharedValue, model_named: &ModelSelection| {
                model(value, key).as_ref() == Some(model_named)
            };
            let reasoning = SettingKey::new(format!("{key}.reasoning"));
            let reasons = from.reasoning == to.reasoning
                || (text(before, &reasoning) == from.reasoning
                    && text(after, &reasoning) == to.reasoning);
            // What the screen doesn't say must stay as it is.
            let mut unsaid = from.clone();
            unsaid.model.clone_from(&to.model);
            unsaid.reasoning.clone_from(&to.reasoning);
            named(before, &from.model) && named(after, &to.model) && reasons && unsaid == *to
        }
        _ => false,
    }
}
