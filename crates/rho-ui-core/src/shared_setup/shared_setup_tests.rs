//! What several machines' answers make together, from answers written out by
//! hand: states two real machines reach only at the right moment.

use std::num::NonZeroU64;

use rho_protocol::{
    methods::{SharedClassifier, SharedCount, SharedLocal, SharedMachine},
    Applies, ConfigSchema, IntegerUnit, LinkState, ModelSelection, SettingKind,
};

use super::*;

const THRESHOLD: &str = "compaction.compact_threshold_percent";
const TARGET: &str = "compaction.compact_target_percent";

fn daemon(n: u32) -> DaemonId {
    DaemonId::new(format!("00000000-0000-4000-8000-{n:012x}")).expect("a UUID")
}

fn writer(n: u32) -> SharedWriter {
    SharedWriter::new(daemon(n), format!("run-{n}"))
}

fn percent(key: &str, label: &str, default: u64) -> SettingSpec {
    SettingSpec {
        key: SettingKey::new(key),
        kind: SettingKind::Integer {
            min: 1,
            max: Some(100),
            unit: Some(IntegerUnit::Percent),
        },
        default: Some(SettingValue::Integer(default)),
        category: "agent".to_owned(),
        section: None,
        label: label.to_owned(),
        help: String::new(),
        applies: Applies::NextTurn,
        overridable_per_project: false,
        per_machine: false,
        read_only: false,
    }
}

/// The group's value: `None` for a setting left at its default.
fn value(threshold: Option<u64>, target: Option<u64>) -> SharedValue {
    [(TARGET, target), (THRESHOLD, threshold)]
        .into_iter()
        .map(|(key, number)| match number {
            Some(number) => SettingChange::Set {
                key: SettingKey::new(key),
                value: SettingValue::Integer(number),
            },
            None => SettingChange::Reset {
                key: SettingKey::new(key),
            },
        })
        .collect()
}

/// `value` as machine `by` changed it, knowing `counts` of each machine.
fn change(by: u32, counts: &[(u32, u64)], value: SharedValue) -> SharedRecord {
    let counts = counts
        .iter()
        .map(|(n, count)| {
            let count = NonZeroU64::new(*count).expect("a count from 1");
            SharedCount::new(writer(*n), count)
        })
        .collect();
    SharedRecord::new(SettingKey::new(THRESHOLD), value, writer(by), counts)
}

/// What a Rho says of its settings `settings`, none of them automatic.
fn specs(settings: Vec<SettingSpec>) -> Specs {
    Specs {
        settings,
        automatic: Vec::new(),
    }
}

fn answer(settings: Vec<SettingSpec>) -> ConfigSchemaAnswer {
    let schema = ConfigSchema {
        categories: Vec::new(),
        settings,
        file_only: Vec::new(),
    };
    ConfigSchemaAnswer::new(schema, Vec::new())
}

fn reading(
    n: u32,
    local: SharedValue,
    records: Vec<SharedRecord>,
    status: SharedStatus,
) -> Reading {
    let local = SharedLocal::new(local, None);
    let item = SharedItem::new(SettingKey::new(THRESHOLD), Some(local), records, status);
    let specs = vec![
        percent(THRESHOLD, "Compact threshold", 85),
        percent(TARGET, "Compact target", 50),
    ];
    let setup = SharedSetup::new(Some(writer(n)), vec![item]);
    Reading::new(setup, answer(specs), Some(daemon(n)), Vec::new())
}

fn machine(name: &str, reach: Reach) -> Machine {
    Machine {
        id: MachineId::remote(name),
        name: name.to_owned(),
        daemon: None,
        reach,
    }
}

fn overview(readings: Vec<Reading>) -> Overview {
    let names = ["workstation", "node0", "Mac"];
    Overview::new(
        names
            .into_iter()
            .zip(readings)
            .map(|(name, reading)| machine(name, Reach::Read(reading)))
            .collect(),
    )
}

/// One group as two machines hold it.
struct Case {
    name: &'static str,
    /// What each has, the changes it holds, and what it says of them.
    machines: [(SharedValue, Vec<SharedRecord>, SharedStatus); 2],
    /// How many values they share.
    shared: usize,
    expected: [Standing; 2],
}

impl Case {
    fn check(self) {
        let name = self.name;
        let [a, b] = self.machines;
        let rows = overview(vec![reading(1, a.0, a.1, a.2), reading(2, b.0, b.1, b.2)]).rows();
        let [row] = rows.as_slice() else {
            panic!("{name}: one group, not {rows:?}");
        };
        let found = match &row.shared {
            Shared::Separate => 0,
            Shared::Value(_) => 1,
            Shared::Conflict(sides) => sides.len(),
        };
        assert_eq!(found, self.shared, "{name}: the shared values");
        let standings = [0, 1].map(|at: usize| row.machines[at].standing.clone());
        assert_eq!(standings, self.expected, "{name}");
    }
}

/// What each machine answers for itself, beside what the others hold: only
/// the two together tell a change that hasn't arrived from two made apart.
#[test]
fn changes_held_in_different_places_are_told_apart() {
    let [low, high] = [70, 80].map(|percent| value(Some(percent), None));
    let first = change(1, &[(1, 1)], low.clone());
    let second = change(1, &[(1, 2)], high.clone());
    let apart = change(2, &[(2, 1)], high.clone());
    let same_apart = change(2, &[(2, 1)], low.clone());
    let follows = |value: &SharedValue, records: &[&SharedRecord]| {
        let records = records.iter().map(|record| (*record).clone()).collect();
        (value.clone(), records, SharedStatus::Following)
    };
    let says = |status: SharedStatus, value: &SharedValue, records: &[&SharedRecord]| {
        let (value, records, _) = follows(value, records);
        (value, records, status)
    };
    let not_there = Standing::Pending(Pending::NotThere);
    let own = value(Some(60), None);
    let cases = [
        Case {
            name: "an older change that hasn't arrived",
            machines: [follows(&high, &[&second]), follows(&low, &[&first])],
            shared: 1,
            expected: [Standing::Synced, not_there.clone()],
        },
        Case {
            name: "two made apart, which neither machine knows of the other",
            machines: [follows(&low, &[&first]), follows(&high, &[&apart])],
            shared: 2,
            expected: [not_there.clone(), not_there],
        },
        Case {
            name: "two made apart that both know",
            machines: [&low, &high]
                .map(|value| says(SharedStatus::Conflict, value, &[&first, &apart])),
            shared: 2,
            expected: [Standing::Conflict, Standing::Conflict],
        },
        Case {
            name: "one value chosen twice",
            machines: [
                follows(&low, &[&first, &same_apart]),
                says(SharedStatus::Override, &high, &[&first, &same_apart]),
            ],
            shared: 1,
            expected: [Standing::Synced, Standing::Override],
        },
        Case {
            name: "an override that also misses the newest change",
            machines: [
                follows(&high, &[&second]),
                says(SharedStatus::Override, &own, &[&first]),
            ],
            shared: 1,
            expected: [Standing::Synced, Standing::Override],
        },
        Case {
            name: "nothing shared",
            machines: [&low, &high].map(|value| says(SharedStatus::Separate, value, &[])),
            shared: 0,
            expected: [Standing::Separate, Standing::Separate],
        },
    ];
    for case in cases {
        case.check();
    }
}

/// What a machine says holds a value back shows, with another machine's
/// words made safe, but not where the value is in use all the same.
#[test]
fn a_value_held_back_says_why() {
    let [low, high] = [70, 80].map(|percent| value(Some(percent), None));
    let first = change(1, &[(1, 1)], low);
    let named_default = change(1, &[(1, 1)], value(Some(85), None));
    let sign_in = || SharedStatus::SignInRequired {
        provider: "openai\u{202e}\n".to_owned(),
    };
    Case {
        name: "approval and sign-in",
        machines: [SharedStatus::ApprovalRequired, sign_in()]
            .map(|status| (high.clone(), vec![first.clone()], status)),
        shared: 1,
        expected: [
            Standing::ApprovalRequired,
            Standing::Pending(Pending::SignInRequired {
                provider: "openai ".to_owned(),
            }),
        ],
    }
    .check();
    Case {
        name: "the default, named by one and left alone by the other",
        machines: [
            (
                value(Some(85), None),
                vec![named_default.clone()],
                SharedStatus::Following,
            ),
            (value(None, None), vec![named_default], sign_in()),
        ],
        shared: 1,
        expected: [Standing::Synced, Standing::Synced],
    }
    .check();
    let shared = change(1, &[(1, 1)], value(Some(80), None));
    let stranded = SharedStatus::Invalid {
        message: "not saved".to_owned(),
    };
    Case {
        name: "the shared value, which it may keep as its own",
        machines: [SharedStatus::Following, stranded]
            .map(|status| (value(Some(80), None), vec![shared.clone()], status)),
        shared: 1,
        expected: [
            Standing::Synced,
            Standing::Pending(Pending::Refused("not saved".to_owned())),
        ],
    }
    .check();
}

/// A machine whose settings aren't known never counts as having the same
/// ones, nor as having none.
#[test]
fn an_unread_machine_is_unknown() {
    let shared = change(1, &[(1, 1)], value(Some(70), None));
    let read = reading(
        1,
        value(Some(70), None),
        vec![shared],
        SharedStatus::Following,
    );
    for reach in [
        Reach::Loading,
        Reach::Asleep(None),
        Reach::NeedsUpdate,
        Reach::Unreadable("check config.toml".to_owned()),
    ] {
        let both = Overview::new(vec![
            machine("workstation", Reach::Read(read.clone())),
            machine("node0", reach.clone()),
        ]);
        let rows = both.rows();
        assert_eq!(rows[0].machines[1].standing, Standing::Unknown, "{reach:?}");
        assert_eq!(rows[0].machines[1].local(), None, "{reach:?}");
        assert_eq!(Comparison::new(&both), Comparison::default(), "{reach:?}");
    }
}

/// The comparison counts what does the same as matching, starts every
/// difference at "keep separate", and lists exactly what an answer changes.
/// Read again, an answer stays only while its values do.
#[test]
fn a_comparison_lists_what_its_answers_change() {
    let separate = |n, local| reading(n, local, Vec::new(), SharedStatus::Separate);
    let same = overview(vec![
        separate(1, value(None, None)),
        separate(2, value(Some(85), Some(50))),
    ]);
    let comparison = Comparison::new(&same);
    assert_eq!(
        comparison.matching,
        ["Compact threshold"],
        "a group counts once"
    );
    assert_eq!(comparison.differences, []);

    let differ = |third| {
        overview(vec![
            separate(1, value(None, None)),
            separate(2, value(Some(70), Some(40))),
            separate(3, third),
        ])
    };
    let mut comparison = Comparison::new(&differ(value(Some(85), None)));
    assert_eq!(comparison.changes(), [], "nothing chosen changes nothing");
    let choices: Vec<_> = comparison.differences[0]
        .choices
        .iter()
        .map(|choice| choice.text.as_str())
        .collect();
    assert_eq!(choices, ["85%, target 50%", "70%, target 40%"]);

    comparison.differences[0].answer = Answer::Use(0);
    assert_eq!(
        comparison.changes(),
        [MachineChanges {
            machine: MachineId::remote("node0"),
            name: "node0".to_owned(),
            changes: vec![Change {
                label: "Compact threshold".to_owned(),
                from: "70%, target 40%".to_owned(),
                to: "85%, target 50%".to_owned(),
            }],
        }]
    );

    let mut unchanged = Comparison::new(&differ(value(Some(85), None)));
    unchanged.keep_answers(&comparison);
    assert_eq!(unchanged, comparison);
    let mut moved = Comparison::new(&differ(value(Some(60), None)));
    moved.keep_answers(&comparison);
    assert_eq!(moved.differences[0].answer, Answer::KeepSeparate);
}

/// Values chosen apart are a question, though every machine that answers has
/// the same one: settling it changes the one asleep, which is named.
#[test]
fn a_conflict_with_a_sleeping_machine_is_asked_about() {
    let (high, low) = (value(Some(85), None), value(Some(70), None));
    let apart = vec![
        change(1, &[(1, 1)], high.clone()),
        change(2, &[(2, 1)], low.clone()),
    ];
    let conflict = |n, local| {
        let mut reading = reading(n, local, apart.clone(), SharedStatus::Conflict);
        if let SharedSettings::Available { items } = &mut reading.setup.settings {
            let local = items[0].local.as_mut().expect("it has the setting");
            local.revision = Some("w1".to_owned());
        }
        reading
    };
    let joins = reading(3, high.clone(), Vec::new(), SharedStatus::Separate);
    let all = Overview::new(vec![
        machine("workstation", Reach::Read(conflict(1, high))),
        machine("Mac", Reach::Asleep(Some(conflict(2, low)))),
        machine("node0", Reach::Read(joins)),
    ]);
    let awake = all.only(|machine| matches!(machine.reach, Reach::Read(_)));
    let mut comparison = Comparison::new(&awake);
    assert_eq!(comparison.matching, Vec::<String>::new());
    let [difference] = comparison.differences.as_mut_slice() else {
        panic!("the threshold is asked about");
    };
    let texts: Vec<_> = difference.choices.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["85%", "70%"]);
    assert_eq!(difference.answer, Answer::KeepSeparate);
    difference.answer = Answer::Use(0);
    let later = |names: &[&str], how| LaterChanges {
        machines: names.iter().map(|name| (*name).to_owned()).collect(),
        how,
        settings: vec!["Compact threshold".to_owned()],
    };
    assert_eq!(
        comparison.changes_later(&all),
        [later(&["Mac"], Later::Gets)]
    );

    // Two never read in this run, one of which can't be: only what is shared
    // tells what they have.
    let mut told = all;
    if let Reach::Read(first) = &mut told.machines[0].reach {
        let heard = [4, 5].map(|n| SharedMachine::new(writer(n), true));
        first.setup.machines.extend(heard);
    }
    let known = |n, name, reach| Machine {
        daemon: Some(daemon(n)),
        ..machine(name, reach)
    };
    told.machines.extend([
        known(4, "lab", Reach::Asleep(None)),
        known(5, "nuc", Reach::Unreadable("check config.toml".to_owned())),
    ]);
    assert_eq!(
        comparison.changes_later(&told),
        [
            later(&["Mac", "lab"], Later::Gets),
            later(&["nuc"], Later::Unread)
        ]
    );

    // Once the Mac stopped, its 70% is no part of what they share, so
    // sharing 85% changes nothing.
    if let Reach::Read(first) = &mut told.machines[0].reach {
        first.setup.not_syncing.push(daemon(2));
        if let SharedSettings::Available { items } = &mut first.setup.settings {
            items[0].records.truncate(1);
        }
    }
    assert_eq!(comparison.changes_later(&told), []);
}

/// A value that someone keeps on one machine, before any is shared, isn't
/// compared: where the others have the same, it would be shared unasked.
#[test]
fn a_value_kept_before_any_is_shared_is_not_compared() {
    let own = |n, status| reading(n, value(Some(60), None), Vec::new(), status);
    let matching = |kept| {
        let all = overview(vec![own(1, kept), own(2, SharedStatus::Separate)]);
        Comparison::new(&all).matching.len()
    };
    // One that can't say so, as its last write didn't finish.
    let stranded = SharedStatus::Invalid {
        message: String::new(),
    };
    let found = [SharedStatus::Separate, SharedStatus::Override, stranded].map(matching);
    assert_eq!(found, [1, 0, 0]);
}

/// What a value for all does on machines that are asleep: one with an
/// override of its own is never said to ask, nor any to get what is shared
/// already.
#[test]
fn a_sleeping_machine_is_told_of_only_where_a_new_value_reaches_it() {
    let (high, low) = (value(Some(85), Some(50)), value(Some(70), None));
    let new = |value: &SharedValue| NewValue {
        item: SettingKey::new(THRESHOLD),
        value: value.clone(),
        settings: vec!["Compact target".to_owned()],
    };
    let asleep = |name, reading| machine(name, Reach::Asleep(Some(reading)));
    let separate = |n, local: &SharedValue, status| reading(n, local.clone(), Vec::new(), status);
    let apart = Overview::new(vec![
        machine(
            "workstation",
            Reach::Read(separate(1, &low, SharedStatus::Separate)),
        ),
        asleep("pinned", separate(2, &low, SharedStatus::Override)),
        asleep("Mac", separate(3, &low, SharedStatus::Separate)),
        asleep("same", separate(4, &high, SharedStatus::Separate)),
    ]);
    let chooses = LaterChanges {
        machines: vec!["Mac".to_owned()],
        how: Later::Chooses,
        settings: vec!["Compact target".to_owned()],
    };
    assert_eq!(
        apart.changes_later(&[new(&high)]),
        std::slice::from_ref(&chooses)
    );

    // One that stopped, and last had a value that was shared then.
    let shared = vec![change(6, &[(6, 1)], high.clone())];
    let stopped = reading(6, high.clone(), shared, SharedStatus::Following);
    let mut hears = separate(1, &low, SharedStatus::Separate);
    hears.setup.not_syncing = vec![daemon(6)];
    let left = Overview::new(vec![
        machine("workstation", Reach::Read(hears)),
        Machine {
            daemon: Some(daemon(6)),
            ..asleep("stopped", stopped)
        },
        asleep("Mac", separate(3, &low, SharedStatus::Separate)),
    ]);
    assert_eq!(left.changes_later(&[new(&high)]), [chooses]);

    let shared = vec![change(1, &[(1, 1)], high.clone())];
    let mut awake = reading(1, high.clone(), shared, SharedStatus::Following);
    awake.setup.machines = vec![SharedMachine::new(writer(5), true)];
    let all = Overview::new(vec![
        machine("workstation", Reach::Read(awake)),
        Machine {
            daemon: Some(daemon(5)),
            ..machine("never read", Reach::Asleep(None))
        },
    ]);
    assert_eq!(all.changes_later(&[new(&high)]), []);
    let [change] = all.changes_later(&[new(&low)]).try_into().expect("one");
    assert_eq!(
        (change.how, change.machines),
        (Later::Gets, vec!["never read".to_owned()])
    );
}

/// Machines that sync are found through each other: one asleep by what
/// another last heard, which also names it for the stop to pass on.
#[test]
fn a_sleeping_machine_syncs_and_is_stopped_through_another() {
    let mut awake = reading(1, value(None, None), Vec::new(), SharedStatus::Separate);
    let asleep = reading(2, value(None, None), Vec::new(), SharedStatus::Separate);
    let anew = SharedWriter::new(daemon(2), "run-2-again".to_owned());
    let unknown = writer(3);
    let heard = [&anew, &unknown].map(|writer| SharedMachine::new(writer.clone(), true));
    awake.setup.machines.extend(heard);
    awake.setup.can_undo = true;
    awake.links = vec![MachineLink {
        machine: daemon(3),
        name: "lab\u{202e}\ngpu".to_owned(),
        state: LinkState::Connecting,
        update_here: false,
        path: None,
        may_here: Grant::default(),
        may_there: None,
        vouch_accepted: None,
    }];
    let all = Overview::new(vec![
        machine("workstation", Reach::Read(awake)),
        machine("Mac", Reach::Asleep(Some(asleep))),
    ]);
    let syncing: Vec<_> = all
        .syncing()
        .into_iter()
        .map(|machine| (machine.name, machine.awake))
        .collect();
    let expected = [("workstation", true), ("Mac", false), ("lab gpu", false)];
    assert_eq!(
        syncing,
        expected.map(|(name, awake)| (name.to_owned(), awake))
    );

    // Known from an earlier run, and not read in this one.
    let mut known = all.clone();
    known.machines.push(Machine {
        daemon: Some(daemon(3)),
        ..machine("lab", Reach::Asleep(None))
    });
    let lab = known.syncing().pop().expect("three sync");
    let found = (lab.name.as_str(), lab.machine, lab.awake);
    assert_eq!(found, ("lab", Some(MachineId::remote("lab")), false));

    // Each counts once, ticked or not.
    let with_mac = all.syncing_with(&[MachineId::remote("Mac")]);
    let names: Vec<_> = with_mac
        .iter()
        .map(|m| m.map(|m| m.name.as_str()))
        .collect();
    assert_eq!(names, [Some("Mac"), Some("workstation"), None]);

    let stops = all.stops(&all.restorable());
    let [(id, params)] = stops.as_slice() else {
        panic!("only the machine that answers is asked: {stops:?}");
    };
    assert_eq!(*id, MachineId::remote("workstation"));
    assert!(params.undo);
    assert!(
        !all.stops(&[])[0].1.undo,
        "only a machine that was asked about"
    );
    assert_eq!(params.stop_others, [writer(2), anew, unknown]);

    // The Mac heard of the stop, and told workstation.
    let mut told = all;
    if let Reach::Read(awake) = &mut told.machines[0].reach {
        awake.setup.machines.clear();
        awake.setup.not_syncing.push(daemon(2));
    }
    let names: Vec<_> = told.syncing().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["workstation"]);
}

fn model(provider: &str, model: &str) -> ModelSelection {
    ModelSelection::Rho {
        provider: provider.to_owned(),
        model: model.to_owned(),
    }
}

/// The words an approval rests on name the provider when it changes, though
/// the models' names differ too.
#[test]
fn a_change_of_provider_shows() {
    let key = SettingKey::new("internal_agents.permission-classifier");
    let specs = specs(Vec::new());
    let set = |provider, name| {
        vec![SettingChange::Set {
            key: key.clone(),
            value: SettingValue::Model(model(provider, name)),
        }]
    };
    let from = set("one", "small");
    for (to, says) in [
        (set("one", "large"), ["small", "large"]),
        (set("two", "large"), ["one/small", "two/large"]),
    ] {
        let words = [(&from, &to), (&to, &from)];
        let words = words.map(|(value, other)| specs.text(&key, value, &[other]));
        assert_eq!(words, says);
    }
}

/// Two percentages are shared as a pair, and Rho chooses freely only while
/// neither is set: beside a set one, the other isn't automatic, also where it
/// is spoken of alone. An older Rho has none that are.
#[test]
fn half_a_pair_is_not_automatic() {
    let pair = vec![
        SettingSpec {
            default: None,
            ..percent(THRESHOLD, "Compact threshold", 0)
        },
        SettingSpec {
            default: None,
            ..percent(TARGET, "Compact target", 0)
        },
    ];
    let mut specs = specs(pair);
    let item = SettingKey::new(THRESHOLD);
    let target = |value: &SharedValue| {
        let key = SettingKey::new(TARGET);
        let part = value.iter().filter(|change| *change.key() == key);
        part.cloned().collect::<SharedValue>()
    };
    let own = value(Some(40), Some(6));
    let mut words = |automatic: &[&str], reset: &SharedValue| {
        specs.automatic = automatic.iter().copied().map(SettingKey::new).collect();
        let alone = specs.text_of(&SettingKey::new(TARGET), &target(reset), reset, &[&own]);
        (specs.text(&item, reset, &[&own]), alone)
    };
    let both = [THRESHOLD, TARGET];
    let text = |all: &str, alone: &str| (all.to_owned(), alone.to_owned());
    assert_eq!(
        words(&both, &value(None, None)),
        text("Automatic", "Automatic")
    );
    assert_eq!(
        words(&both, &value(Some(40), None)),
        text("40%, target Not set", "Not set")
    );
    assert_eq!(
        words(&both, &value(None, Some(9))),
        text("Not set, target 9%", "9%")
    );
    assert_eq!(
        words(&[], &value(None, None)),
        text("Not set, target Not set", "Not set")
    );
}

/// A looser mode counts as said only while every machine reads the change
/// alike: a default may be another mode on an older Rho.
#[test]
fn what_machines_read_apart_was_not_said() {
    let key = SettingKey::new("behavior.permission_mode");
    let with_default = |n, default: &str| {
        let mut reading = reading(n, Vec::new(), Vec::new(), SharedStatus::Separate);
        reading.specs = specs(vec![SettingSpec {
            key: key.clone(),
            kind: SettingKind::Text,
            default: Some(SettingValue::Text(default.to_owned())),
            ..percent(THRESHOLD, "Permission mode", 0)
        }]);
        reading
    };
    let before = vec![SettingChange::Set {
        key: key.clone(),
        value: SettingValue::Text("supervised".to_owned()),
    }];
    let after = vec![SettingChange::Reset { key: key.clone() }];
    let effect = Effect::Mode {
        key: key.clone(),
        from: "supervised".to_owned(),
        to: "auto".to_owned(),
    };
    for (first, said) in [("auto", true), ("plan", false)] {
        let all = overview(vec![with_default(1, first), with_default(2, "auto")]);
        let node0 = MachineId::remote("node0");
        let effects = std::slice::from_ref(&effect);
        assert_eq!(
            all.says(&node0, &key, &before, &after, effects),
            said,
            "{first}"
        );
    }
}

/// Two models that read the same, by where the provider ends, were not told
/// apart on the screen.
#[test]
fn two_values_that_read_alike_were_not_said() {
    let key = SettingKey::new("internal_agents.permission-classifier");
    let set = |provider, name| {
        vec![SettingChange::Set {
            key: key.clone(),
            value: SettingValue::Model(model(provider, name)),
        }]
    };
    let named = |provider, name| {
        let model = model(provider, name);
        Some(Box::new(SharedClassifier::new(model, None, None)))
    };
    let mut only = reading(1, Vec::new(), Vec::new(), SharedStatus::Separate);
    only.specs = specs(vec![SettingSpec {
        key: key.clone(),
        default: None,
        ..percent(THRESHOLD, "Permission classifier model", 0)
    }]);
    let all = overview(vec![only]);
    let workstation = MachineId::remote("workstation");
    for ((provider, name), said) in [(("a", "b/c"), false), (("a", "d"), true)] {
        let effect = Effect::Classifier {
            key: key.clone(),
            from: named("a/b", "c"),
            to: named(provider, name),
        };
        let (before, after) = (set("a/b", "c"), set(provider, name));
        let found = all.says(&workstation, &key, &before, &after, &[effect]);
        assert_eq!(found, said, "{provider}/{name}");
    }
}

/// A sleeping machine is said to ask first for what Rho asks about: a looser
/// mode, another classifier and a new address, but no stricter mode.
#[test]
fn a_looser_value_asks_a_sleeping_machine() {
    let specs = specs(Vec::new());
    let mode = "behavior.permission_mode";
    let url = "web_search.searxng_url";
    let classifier = "internal_agents.permission-classifier";
    for (key, from, to, asks) in [
        (mode, "plan", "auto", true),
        (mode, "auto", "plan", false),
        (mode, "auto", "auto", false),
        (mode, "auto", "a newer one", true),
        (url, "https://one.test", "https://two.test", true),
        (classifier, "one", "two", true),
        ("tools.edit", "one", "two", false),
    ] {
        let set = |text: &str| {
            vec![SettingChange::Set {
                key: SettingKey::new(key),
                value: SettingValue::Text(text.to_owned()),
            }]
        };
        assert_eq!(
            specs.asks(&set(from), &set(to)),
            asks,
            "{key}: {from} to {to}"
        );
    }
}

/// Bypass is told of before machines share it, also where it is only the
/// default nobody set, and where they all have it already.
#[test]
fn bypass_is_told_of_also_as_a_default() {
    let key = SettingKey::new("behavior.permission_mode");
    let mode = |n, local: Option<&str>| {
        let value = vec![match local {
            Some(mode) => SettingChange::Set {
                key: key.clone(),
                value: SettingValue::Text(mode.to_owned()),
            },
            None => SettingChange::Reset { key: key.clone() },
        }];
        let item = SharedItem::new(
            key.clone(),
            Some(SharedLocal::new(value, None)),
            Vec::new(),
            SharedStatus::Separate,
        );
        let specs = vec![SettingSpec {
            key: key.clone(),
            kind: SettingKind::Text,
            default: Some(SettingValue::Text("bypass".to_owned())),
            ..percent(THRESHOLD, "Permission mode", 0)
        }];
        let setup = SharedSetup::new(Some(writer(n)), vec![item]);
        Reading::new(setup, answer(specs), Some(daemon(n)), Vec::new())
    };
    let both = |first, second| Comparison::new(&overview(vec![mode(1, first), mode(2, second)]));

    let mut differ = both(Some("supervised"), None);
    assert!(!differ.shares_bypass(), "nothing is chosen");
    for (chosen, bypass) in [(0, false), (1, true)] {
        differ.differences[0].answer = Answer::Use(chosen);
        assert_eq!(differ.shares_bypass(), bypass);
    }
    assert!(both(None, Some("bypass")).shares_bypass());
    assert!(!both(Some("plan"), Some("plan")).shares_bypass());

    // Rho doesn't say what a restore brings back.
    for (now, had_undo, may) in [
        (Some("plan"), true, true),
        (Some("plan"), false, false),
        (None, true, false),
    ] {
        let mut reading = mode(1, now);
        reading.setup.can_undo = had_undo;
        let found = overview(vec![reading]).may_restore_bypass();
        assert_eq!(found, may, "{now:?}, {had_undo}");
    }
}
