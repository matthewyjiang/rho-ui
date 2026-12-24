//! One value for all machines, as a person chose it on screen: publishing
//! it, passing it on, and using it on the machines the screen named.

use std::collections::BTreeMap;

use futures::future::join_all;
use rho_protocol::{
    methods::{
        SharedFollowParams, SharedItem, SharedLocal, SharedOnlyHereParams, SharedRecord,
        SharedSetParams, SharedStatus, SharedWriter,
    },
    ModelSelection, SettingKey, SettingValue,
};

use super::{
    allows, current, pending, rules::Specs, seen, Allows, Difference, Effect, Moved, Overview,
    Pending, Reach, Refusal, Shared, SharedValue, Side,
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
    /// the person saw there. Any other keeps an override it has.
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
    machine: &'a MachineId,
    daemon: &'a Daemon,
    writer: SharedWriter,
    item: SharedItem,
    specs: &'a Specs,
}

impl Party<'_> {
    /// Takes in `record`, unless the machine has it.
    async fn deliver(&mut self, record: &SharedRecord) -> Result<(), DaemonError> {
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
                return parties
                    .into_iter()
                    .map(|party| Settled {
                        machine: party.machine.clone(),
                        item: Some(party.item),
                        left: Some(Left::Refused(why.clone())),
                    })
                    .collect()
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
        local: local.filter(|local| local.value == wanted.value),
    };
    party.item = match party.daemon.share(&edit).await {
        Err(DaemonError::Conflict(_)) => return Err(Refusal::Moved(Moved::Shared)),
        item => item?,
    };
    // It covers every change the machine held, so it is the only one left.
    match party.item.records.as_slice() {
        [made] if made.value == wanted.value => Ok(made.clone()),
        _ => Err(Refusal::Moved(Moved::Shared)),
    }
}

/// Has the machines of `kept`, a difference that stays separate, keep their
/// values as overrides where another value is shared, also where that one
/// hasn't arrived yet. Returns those that couldn't.
pub(super) async fn keep_separate(
    overview: &Overview,
    daemons: &Daemons,
    kept: &Difference,
) -> Vec<(MachineId, Refusal)> {
    let row = overview.row(&kept.item);
    let shared: &[Side] = match &row.shared {
        Shared::Separate => return Vec::new(),
        Shared::Value(side) => std::slice::from_ref(side),
        Shared::Conflict(sides) => sides,
    };
    let changes = shared_changes(overview, &kept.item);
    let own = parties(overview, daemons, &kept.item)
        .into_iter()
        .filter_map(|party| {
            let held = kept.machines.iter().find(|m| m.machine == *party.machine)?;
            let has_shared = |side: &Side| party.specs.same(&side.value, &held.value);
            (!shared.iter().any(has_shared)).then_some((party, &held.value))
        });
    let pinned = own.map(|(party, value)| {
        let changes = &changes;
        async move {
            let machine = party.machine.clone();
            Some((machine, pin(party, changes, value).await.err()?))
        }
    });
    join_all(pinned).await.into_iter().flatten().collect()
}

/// Makes `value`, which the person saw on `party`, its own beside `changes`.
async fn pin(
    mut party: Party<'_>,
    changes: &[SharedRecord],
    value: &SharedValue,
) -> Result<(), Refusal> {
    // A machine that has used no shared value yet takes these in without
    // using them, so that one on its way doesn't cross this call.
    let is_new = |local: &SharedLocal| local.revision.is_none();
    if party.item.local.as_ref().is_some_and(is_new) {
        for record in changes {
            party.deliver(record).await?;
        }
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
    let was_shown = |effect: &Effect| says(party.specs, shown, &wanted.value, effect);
    if !agreed.iter().all(was_shown) {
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

/// Whether "from `before` to `after`", as the screen put it, says all of
/// `effect`. One that comes from another setting, or from how a model is
/// signed in to, isn't on the screen.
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
        Effect::Endpoint { key, from, to } => text(before, key) == *from && text(after, key) == *to,
        _ => false,
    }
}
