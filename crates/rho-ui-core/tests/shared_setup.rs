//! Settings kept the same on several machines, against fake daemons that
//! follow the rules of rho's own store.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingValue},
    fake_daemon::{
        Answers, FakeDaemon, FileTrouble, MeshMethods, Script, SharedSettings, COMPACT_THRESHOLD,
    },
    shared_setup::{
        sync, use_on, Allows, Answer, Comparison, Daemons, Effect, Later, LaterChanges, Left,
        Machine, Moved, Obstacle, Overview, Pending, Reach, Refusal, Standing, Stopped, Trouble,
        Wanted, WhyNot,
    },
    Daemon, DaemonError, DaemonEvent, Folders, Grant, LinkState, MachineId,
};
use smol::block_on;

fn fake() -> FakeDaemon {
    FakeDaemon::start(Script {
        mesh: MeshMethods::JoinOnce,
        shared_settings: SharedSettings::Served,
        ..Script::default()
    })
}

async fn connect(fake: &FakeDaemon) -> Daemon {
    let (daemon, _) = Daemon::connect(fake.target())
        .await
        .expect("the fake daemon answers the handshake");
    daemon
}

fn machine(name: &str, reach: Reach) -> Machine {
    Machine {
        id: MachineId::remote(name),
        name: name.to_owned(),
        daemon: None,
        reach,
    }
}

async fn read(name: &str, daemon: &Daemon) -> Machine {
    let reading = daemon.shared_setup().await.expect("the fake reads");
    machine(name, Reach::Read(reading))
}

fn threshold(percent: u64) -> SettingChange {
    SettingChange::Set {
        key: SettingKey::new(COMPACT_THRESHOLD),
        value: SettingValue::Integer(percent),
    }
}

/// How the compaction settings stand on each machine.
fn standings(overview: &Overview) -> Vec<Standing> {
    let rows = overview.rows();
    let row = rows
        .iter()
        .find(|row| row.item.as_str() == COMPACT_THRESHOLD)
        .expect("the group is listed");
    row.machines
        .iter()
        .map(|held| held.standing.clone())
        .collect()
}

/// Starting changes no setting; an override is made on one machine only, and
/// refused once what the person saw there has changed.
#[test]
fn an_override_is_for_one_machine_as_it_was_seen() {
    block_on(async {
        let fake = fake();
        let daemon = connect(&fake).await;
        fake.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
        let before = fake.agent_setting(COMPACT_THRESHOLD);
        daemon.start_sharing().await.expect("it starts");
        assert_eq!(fake.agent_setting(COMPACT_THRESHOLD), before);

        let seen = Overview::new(vec![read("workstation", &daemon).await]);
        assert_eq!(standings(&seen), [Standing::Separate]);
        let rows = seen.rows();
        let row = rows
            .iter()
            .find(|row| row.item.as_str() == COMPACT_THRESHOLD)
            .expect("the group is listed");
        let own = row.machines[0]
            .only_here(&threshold(60))
            .expect("it syncs and has the setting");
        daemon.override_setting(&own).await.expect("it is taken");
        assert_eq!(
            fake.agent_setting(COMPACT_THRESHOLD),
            Some(SettingValue::Integer(60))
        );
        // Also with nothing shared yet, so that no one shares it unasked.
        let now = Overview::new(vec![read("workstation", &daemon).await]);
        assert_eq!(standings(&now), [Standing::Override]);

        fake.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(65));
        let stale = daemon.override_setting(&own).await;
        assert!(matches!(stale, Err(Refusal::Moved(_))), "{stale:?}");
        assert_eq!(
            fake.agent_setting(COMPACT_THRESHOLD),
            Some(SettingValue::Integer(65))
        );
    });
}

/// Whoever read a machine's settings hears that they changed, by an edit of
/// its file too.
#[test]
fn a_change_made_elsewhere_is_heard_of() {
    block_on(async {
        let fake = fake();
        let (daemon, mut events) = Daemon::connect(fake.target())
            .await
            .expect("the fake daemon answers the handshake");
        daemon.shared_setup().await.expect("the fake reads");
        fake.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
        let heard = events.recv().await;
        assert!(
            matches!(heard, Some(DaemonEvent::SharedSetupChanged)),
            "{heard:?}"
        );
    });
}

/// A machine whose settings can't be read says so, and which way, and never
/// that it has none: it can still be stopped.
#[test]
fn an_unreadable_file_is_no_empty_answer() {
    block_on(async {
        let fake = fake();
        let daemon = connect(&fake).await;
        daemon.start_sharing().await.expect("it starts");
        let broken = Trouble::Unreadable("check config.toml before sharing settings".to_owned());
        for (file, says) in [
            (FileTrouble::BeingSaved, Trouble::Saving),
            (FileTrouble::Broken, broken),
        ] {
            fake.set_file_trouble(Some(file));
            let read = read("workstation", &daemon).await;
            let reading = read.reach.reading().expect("it answered");
            assert_eq!(reading.trouble(), Some(says));
        }
        let all = Overview::new(vec![read("workstation", &daemon).await]);
        let [(_, stop)] = &all.stops(&[])[..] else {
            panic!("it syncs");
        };
        daemon.stop_sharing(stop).await.expect("it stops");
        assert!(!fake.shares_settings());
    });
}

/// Stopping reaches a machine that is asleep through one that isn't.
#[test]
fn a_stop_reaches_a_machine_that_was_asleep() {
    block_on(async {
        let (first, mac) = (fake(), fake());
        first.link_with(&mac);
        let (daemon, there) = (connect(&first).await, connect(&mac).await);
        for daemon in [&daemon, &there] {
            daemon.start_sharing().await.expect("it starts");
        }
        mac.pass_settings_to(&first);

        // Mac slept before Rho UI ever read it.
        let all = Overview::new(vec![
            read("workstation", &daemon).await,
            machine("Mac", Reach::Asleep(None)),
        ]);
        let stops = all.stops(&[]);
        let [(_, params)] = stops.as_slice() else {
            panic!("only the machine that answers is asked: {stops:?}");
        };
        let stopped = daemon.stop_sharing(params).await;
        assert_eq!(stopped, Ok(Stopped::Now { kept: Vec::new() }));
        assert!(!first.shares_settings());
        assert!(mac.shares_settings());

        first.pass_settings_to(&mac);
        assert!(!mac.shares_settings());
    });
}

/// `daemon`, which gives up at once each answer it asks for while `gives_up`
/// says so, and else none.
fn impatient(daemon: &Daemon, gives_up: &Arc<AtomicBool>) -> Daemon {
    let gives_up = Arc::clone(gives_up);
    daemon.answering_within(move || {
        let waits = !gives_up.load(Ordering::Relaxed);
        async move {
            if waits {
                std::future::pending::<()>().await;
            }
        }
    })
}

/// Once a machine left one call of a run unanswered it is asked nothing
/// more, though it would answer again, but to stop.
#[test]
fn a_machine_that_missed_an_answer_is_only_asked_to_stop() {
    block_on(async {
        let fake = fake();
        let daemon = connect(&fake).await;
        let gives_up = Arc::new(AtomicBool::new(true));
        let limited = impatient(&daemon, &gives_up);
        fake.hold(Answers::SharedReads);
        assert_eq!(
            limited.shared_setup().await.err(),
            Some(DaemonError::NoAnswer)
        );
        assert!(limited.missed_answer() && !daemon.missed_answer());

        gives_up.store(false, Ordering::Relaxed);
        fake.release(Answers::SharedReads);
        let started = limited.start_sharing().await;
        assert_eq!(started, Err(DaemonError::NoAnswer));
        assert!(!fake.shares_settings());

        daemon.start_sharing().await.expect("it starts");
        let all = Overview::new(vec![read("node0", &daemon).await]);
        let (_, params) = all.stops(&[]).swap_remove(0);
        let stopped = limited.stop_sharing(&params).await;
        assert_eq!(stopped, Ok(Stopped::Now { kept: Vec::new() }));
    });
}

/// A machine that fell asleep unnoticed never answers its own stop, so the
/// others pass it on; but not to one that is to restore, which would then
/// stop without its previous settings.
#[test]
fn a_stop_is_passed_on_to_a_machine_that_seems_awake() {
    block_on(async {
        for restores in [false, true] {
            let (first, mac) = (fake(), fake());
            first.link_with(&mac);
            let (daemon, there) = (connect(&first).await, connect(&mac).await);
            for daemon in [&daemon, &there] {
                daemon.start_sharing().await.expect("it starts");
            }
            let on_mac = read("Mac", &there).await;
            // Listed twice, as over ssh and over a bridge that is down.
            let last = on_mac.reach.reading().cloned();
            let all = Overview::new(vec![
                read("workstation", &daemon).await,
                on_mac,
                machine("Mac's bridge", Reach::Asleep(last)),
            ]);
            let restore = [MachineId::remote("Mac")];
            let stops = all.stops(if restores { &restore } else { &[] });
            let [(_, params), (_, unanswered)] = stops.as_slice() else {
                panic!("both are asked: {stops:?}");
            };
            assert_eq!(unanswered.undo, restores);
            let stopped = daemon.stop_sharing(params).await;
            assert_eq!(stopped, Ok(Stopped::Now { kept: Vec::new() }));
            first.pass_settings_to(&mac);
            assert_eq!(mac.shares_settings(), restores);
            // Its own call arrives late: a second stop, or the restore.
            let late = there.stop_sharing(unanswered).await;
            let expected = if restores {
                Stopped::Now { kept: Vec::new() }
            } else {
                Stopped::Before
            };
            assert_eq!(late, Ok(expected));
        }
    });
}

/// No link, or one that lets either side do less than a new one, marks the
/// machine listed later, whichever of the two limits the other.
#[test]
fn a_link_that_passes_nothing_on_marks_the_later_machine() {
    block_on(async {
        let (first, second) = (fake(), fake());
        let (here, there) = (connect(&first).await, connect(&second).await);
        let limited = Grant {
            folders: Folders::Only(vec!["/srv".into()]),
            ..Grant::default()
        };
        let marks = async || {
            let all = Overview::new(vec![
                read("workstation", &here).await,
                read("lab-gpu", &there).await,
            ]);
            ["workstation", "lab-gpu"].map(|name| all.obstacle(&MachineId::remote(name)))
        };
        assert_eq!(marks().await, [None, Some(Obstacle::NotLinked)]);
        first.link_with(&second);
        first.set_link(&second, &LinkState::Connecting, None);
        assert_eq!(marks().await, [None, None]);
        for (limits, other) in [(&first, &second), (&second, &first)] {
            limits.allow(other, &limited);
            assert_eq!(marks().await, [None, Some(Obstacle::Restricted)]);
            limits.allow(other, &Grant::default());
        }
    });
}

const PERMISSION_MODE: &str = "behavior.permission_mode";

fn mode(mode: &str) -> SettingValue {
    SettingValue::Text(mode.to_owned())
}

/// Several fake machines, as a client connected to all of them holds them.
struct Fleet {
    machines: Vec<(MachineId, String)>,
    daemons: Daemons,
}

impl Fleet {
    async fn new<const N: usize>(fakes: [(&str, &FakeDaemon); N]) -> Self {
        let mut machines = Vec::new();
        let mut daemons = Daemons::new();
        for (name, fake) in fakes {
            let id = MachineId::remote(name);
            daemons.insert(id.clone(), connect(fake).await);
            machines.push((id, name.to_owned()));
        }
        Self { machines, daemons }
    }

    async fn read(&self) -> Overview {
        let mut read_all = Vec::new();
        for (id, name) in &self.machines {
            read_all.push(read(name, &self.daemons[id]).await);
        }
        Overview::new(read_all)
    }

    /// Syncs them, with `answer` to the difference in `setting`.
    async fn sync(&self, setting: &str, answer: Answer) {
        let mut agreed = Comparison::new(&self.read().await);
        for difference in &mut agreed.differences {
            if difference.item.as_str() == setting {
                difference.answer = answer;
            }
        }
        let synced = sync(&self.machines, &self.daemons, &agreed).await;
        assert_eq!(synced, Ok(Vec::new()), "all of it is done");
    }
}

fn wanted(overview: &Overview, setting: &str, change: SettingChange, on: &[usize]) -> Wanted {
    let row = overview.row(&SettingKey::new(setting));
    let local = |at: usize| {
        let local = row.machines[at].local().expect("it has the setting");
        (row.machines[at].machine.clone(), local.clone())
    };
    let (_, mut value) = local(0);
    let member = value.iter_mut().find(|member| member.key() == change.key());
    *member.expect("a member of the group") = change;
    Wanted {
        item: row.item.clone(),
        value,
        on: on.iter().map(|at| local(*at)).collect(),
    }
}

/// Machines that start to sync get what the person chose, looser modes among
/// it as the list named them, however each machine writes the value. They
/// keep what was to stay separate, and say so once compared again: nothing
/// is left to ask.
#[test]
fn starting_to_sync_does_what_the_comparison_said() {
    block_on(async {
        let (first, second, third) = (fake(), fake(), fake());
        // The first has the default, which the third names.
        second.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
        third.edit_agent_setting(PERMISSION_MODE, mode("auto"));
        first.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(80));
        let all = [("workstation", &first), ("node0", &second), ("Mac", &third)];
        let fleet = Fleet::new(all).await;
        fleet.sync(PERMISSION_MODE, Answer::Use(0)).await;

        assert_eq!(second.agent_setting(PERMISSION_MODE), Some(mode("auto")));
        let threshold = |fake: &FakeDaemon| fake.agent_setting(COMPACT_THRESHOLD);
        assert_ne!(threshold(&first), threshold(&second));
        let now = fleet.read().await;
        assert_eq!(standings(&now), [const { Standing::Separate }; 3]);
        let modes = now.row(&SettingKey::new(PERMISSION_MODE)).machines;
        assert!(modes.iter().all(|held| held.standing == Standing::Synced));
    });
}

/// A setting that changed between the question and the yes changes nothing,
/// and leaves no machine syncing: neither one with an answer, nor one kept
/// separate that matches now, nor what changes as the machines start.
#[test]
fn a_change_after_the_question_is_asked_about_again() {
    for (answer, now) in [
        (Answer::Use(0), Some(60)),
        (Answer::KeepSeparate, Some(80)),
        (Answer::Use(0), None),
    ] {
        block_on(async {
            let (first, second) = (fake(), fake());
            first.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(80));
            second.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
            let fleet = Fleet::new([("workstation", &first), ("node0", &second)]).await;
            let mut agreed = Comparison::new(&fleet.read().await);
            agreed.differences[0].answer = answer;
            match now {
                Some(now) => {
                    second.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(now));
                }
                None => second.break_file_on_start(),
            }
            let synced = sync(&fleet.machines, &fleet.daemons, &agreed).await;
            let why = synced.map_err(|not| not.why);
            assert_eq!(why, Err(WhyNot::Changed), "{answer:?}, {now:?}");
            assert!(!first.shares_settings() && !second.shares_settings());
            assert_eq!(
                second.agent_setting(COMPACT_THRESHOLD),
                Some(SettingValue::Integer(now.unwrap_or(70)))
            );
        });
    }
}

/// A machine lost as it was asked to start may sync all the same, and is
/// named; the one that did start is stopped again, and isn't.
#[test]
fn a_machine_lost_as_it_starts_may_sync() {
    block_on(async {
        let (first, second) = (fake(), fake());
        let fleet = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        let agreed = Comparison::new(&fleet.read().await);
        second.hold(Answers::SharedStarts);
        let lost = async {
            while second.waiting(Answers::SharedStarts) == 0 {
                smol::future::yield_now().await;
            }
            second.stop();
        };
        let synced = sync(&fleet.machines, &fleet.daemons, &agreed);
        let (synced, ()) = smol::future::zip(synced, lost).await;
        let unanswered = synced.map_err(|not| not.unanswered);
        assert_eq!(unanswered, Err(vec![MachineId::remote("node0")]));
        assert!(!first.shares_settings());
    });
}

/// Only the machine that didn't answer a change is said not to have: the
/// others just lack what it was to pass on.
#[test]
fn a_change_left_unanswered_is_pending_on_the_others() {
    block_on(async {
        let (first, second) = (fake(), fake());
        let fleet = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        fleet.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        let seen = fleet.read().await;
        let mut daemons = fleet.daemons.clone();
        for (id, daemon) in &mut daemons {
            let gives_up = Arc::new(AtomicBool::new(*id == MachineId::remote("workstation")));
            *daemon = impatient(daemon, &gives_up);
        }
        first.hold(Answers::SharedWrites);
        let change = wanted(&seen, COMPACT_THRESHOLD, threshold(70), &[0, 1]);
        let settled = use_on(&seen, &daemons, &change).await;
        let left: Vec<_> = settled.into_iter().map(|settled| settled.left).collect();
        let unanswered = Left::Refused(Refusal::Failed(DaemonError::NoAnswer));
        let lacks_it = Left::Pending(Pending::NotThere);
        assert_eq!(left, [Some(unanswered), Some(lacks_it)]);
    });
}

/// A machine that joins a value already shared, and is to stay separate,
/// has its own as an override, which nothing asks about again: whether it
/// heard of the value before anyone answered, which alone is a question and
/// no override, or hears of it only later.
#[test]
fn a_difference_nobody_answered_is_not_an_override() {
    block_on(async {
        let (first, second, third, late) = (fake(), fake(), fake(), fake());
        for own in [&third, &late] {
            own.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
            first.link_with(own);
        }
        let two = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        two.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;

        let all = [("workstation", &first), ("node0", &second), ("Mac", &third)];
        let all = Fleet::new(all).await;
        let mac = &all.daemons[&MachineId::remote("Mac")];
        mac.start_sharing().await.expect("it starts");
        first.pass_settings_to(&third);
        let joined = all.read().await;
        assert_eq!(standings(&joined)[2], Standing::Unanswered);
        assert_eq!(Comparison::new(&joined).differences.len(), 1);

        all.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        let kept = all.read().await;
        assert_eq!(standings(&kept)[2], Standing::Override);
        assert_eq!(Comparison::new(&kept).differences, []);

        let join = Fleet::new([("workstation", &first), ("lab-gpu", &late)]).await;
        join.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        first.pass_settings_to(&late);
        assert_eq!(standings(&join.read().await)[1], Standing::Override);
    });
}

/// Adding machines leaves alone what the person didn't touch: a value that
/// waits for approval goes on waiting. A machine that joins with the shared
/// value in other words follows it from then on.
#[test]
fn adding_a_machine_leaves_what_waits_waiting() {
    block_on(async {
        let (first, second, third, fourth) = (fake(), fake(), fake(), fake());
        for fake in [&first, &second] {
            fake.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
        }
        third.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(85));
        fourth.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
        first.link_with(&third);
        let two = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        two.sync(PERMISSION_MODE, Answer::KeepSeparate).await;
        let seen = two.read().await;
        let bypass = SettingChange::Set {
            key: SettingKey::new(PERMISSION_MODE),
            value: mode("bypass"),
        };
        let looser = wanted(&seen, PERMISSION_MODE, bypass, &[0]);
        use_on(&seen, &two.daemons, &looser).await;

        let all = Fleet::new([
            ("workstation", &first),
            ("node0", &second),
            ("Mac", &third),
            ("lab-gpu", &fourth),
        ])
        .await;
        all.sync(PERMISSION_MODE, Answer::KeepSeparate).await;
        let now = all.read().await;
        let modes = now.row(&SettingKey::new(PERMISSION_MODE)).machines;
        assert_eq!(modes[1].standing, Standing::ApprovalRequired);
        assert_eq!(modes[2].standing, Standing::Override);
        assert_eq!(standings(&now)[3], Standing::Override);

        let alone = Overview::new(vec![now.machines()[0].clone()]);
        let next = wanted(&alone, COMPACT_THRESHOLD, threshold(80), &[0]);
        use_on(&alone, &all.daemons, &next).await;
        first.pass_settings_to(&third);
        assert_eq!(
            third.agent_setting(COMPACT_THRESHOLD),
            Some(SettingValue::Integer(80))
        );
    });
}

/// A change for all machines reaches those the screen named, settles what
/// two of them changed apart, and leaves an override alone.
#[test]
fn a_value_for_all_settles_a_conflict_and_spares_an_override() {
    block_on(async {
        let (first, second, third) = (fake(), fake(), fake());
        let fleet = [("workstation", &first), ("node0", &second), ("Mac", &third)];
        let fleet = Fleet::new(fleet).await;
        fleet.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        let mac = &fleet.daemons[&MachineId::remote("Mac")];
        let own = fleet.read().await.row(&SettingKey::new(COMPACT_THRESHOLD));
        let own = own.machines[2].only_here(&threshold(60)).expect("it syncs");
        mac.override_setting(&own).await.expect("it is taken");

        // Changed on each of two machines that can't hear each other.
        for (at, percent) in [(0, 70), (1, 75)] {
            let apart = fleet.read().await;
            let id = &fleet.machines[at].0;
            let alone = Overview::new(vec![apart.machines()[at].clone()]);
            let only = wanted(&alone, COMPACT_THRESHOLD, threshold(percent), &[0]);
            let daemons = Daemons::from([(id.clone(), fleet.daemons[id].clone())]);
            let made = use_on(&alone, &daemons, &only).await;
            assert_eq!(made[0].left, None);
        }
        let apart = fleet.read().await;
        let both = wanted(&apart, COMPACT_THRESHOLD, threshold(70), &[0, 1]);
        let settled = use_on(&apart, &fleet.daemons, &both).await;
        let left: Vec<_> = settled.iter().map(|settled| &settled.left).collect();
        assert_eq!(left, [&None, &None, &None], "an override is no failure");
        assert_eq!(
            standings(&fleet.read().await),
            [Standing::Synced, Standing::Synced, Standing::Override]
        );
        assert_eq!(
            third.agent_setting(COMPACT_THRESHOLD),
            Some(SettingValue::Integer(60))
        );
    });
}

/// A value that lets agents do more than the screen said waits for a person
/// who sees what, and their yes holds only for what they saw.
#[test]
fn what_the_screen_did_not_say_waits_for_a_person() {
    block_on(async {
        let (first, second) = (fake(), fake());
        for fake in [&first, &second] {
            fake.edit_agent_setting(PERMISSION_MODE, mode("supervised"));
        }
        let fleet = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        fleet.sync(PERMISSION_MODE, Answer::KeepSeparate).await;
        let bypass = |overview: &Overview, on: &[usize]| {
            let key = SettingKey::new(PERMISSION_MODE);
            let change = SettingChange::Set {
                key,
                value: mode("bypass"),
            };
            wanted(overview, PERMISSION_MODE, change, on)
        };
        let seen = fleet.read().await;
        // The screen named the first machine only.
        let settled = use_on(&seen, &fleet.daemons, &bypass(&seen, &[0])).await;
        assert_eq!(settled[0].left, None);
        assert_eq!(settled[1].left, Some(Left::ApprovalRequired));
        assert_eq!(
            second.agent_setting(PERMISSION_MODE),
            Some(mode("supervised"))
        );

        let waiting = fleet.read().await;
        let row = waiting.row(&SettingKey::new(PERMISSION_MODE));
        let held = &row.machines[1];
        assert_eq!(held.standing, Standing::ApprovalRequired);
        let shared = row.machines[0].local().expect("it has the mode");
        let Allows::Effects(effects) = held.allows(shared) else {
            panic!("the machine can say");
        };
        let named = Effect::Mode {
            key: SettingKey::new(PERMISSION_MODE),
            from: "supervised".to_owned(),
            to: "bypass".to_owned(),
        };
        assert_eq!(effects, [named]);
        let node0 = &fleet.daemons[&held.machine];
        let yes = held.follow(effects).expect("a value is shared");
        let unseen = held.follow(Vec::new()).expect("a value is shared");
        let refused = node0.follow_shared(&unseen).await;
        assert_eq!(refused, Err(Refusal::Moved(Moved::Allows)));
        second.edit_agent_setting(PERMISSION_MODE, mode("plan"));
        let stale = node0.follow_shared(&yes).await;
        assert_eq!(stale, Err(Refusal::Moved(Moved::Local)));
        assert_eq!(second.agent_setting(PERMISSION_MODE), Some(mode("plan")));
    });
}

/// A value that is wrong on every machine is refused with Rho's own reason,
/// and changes nothing.
#[test]
fn an_impossible_value_is_refused_with_the_reason() {
    block_on(async {
        let (first, second) = (fake(), fake());
        let fleet = Fleet::new([("workstation", &first), ("node0", &second)]).await;
        fleet.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        let before = first.agent_setting(COMPACT_THRESHOLD);
        let seen = fleet.read().await;
        // Below the target.
        let below = wanted(&seen, COMPACT_THRESHOLD, threshold(40), &[0, 1]);
        let why = Pending::Refused("these settings are not valid on this machine".to_owned());
        let refused = Some(Left::Refused(Refusal::Unusable(why)));
        for settled in use_on(&seen, &fleet.daemons, &below).await {
            assert_eq!(settled.left, refused);
        }
        assert_eq!(first.agent_setting(COMPACT_THRESHOLD), before);
    });
}

/// The machines asleep that a choice changes later are named: not one with
/// an override, nor any when the choice is what they share already.
#[test]
fn a_choice_names_the_sleeping_machines_it_changes() {
    block_on(async {
        let (first, second, third, joins) = (fake(), fake(), fake(), fake());
        joins.edit_agent_setting(COMPACT_THRESHOLD, SettingValue::Integer(70));
        let synced = [("workstation", &first), ("Mac", &second), ("lab", &third)];
        let synced = Fleet::new(synced).await;
        synced.sync(COMPACT_THRESHOLD, Answer::KeepSeparate).await;
        let row = synced.read().await.row(&SettingKey::new(COMPACT_THRESHOLD));
        let own = row.machines[2].only_here(&threshold(60)).expect("it syncs");
        let lab = &synced.daemons[&MachineId::remote("lab")];
        lab.override_setting(&own).await.expect("it is taken");

        let mut machines = synced.read().await.machines().to_vec();
        for machine in &mut machines[1..] {
            let reading = machine.reach.reading().cloned();
            machine.reach = Reach::Asleep(reading);
        }
        machines.push(read("node0", &connect(&joins).await).await);
        let all = Overview::new(machines);
        let awake = all.only(|machine| matches!(machine.reach, Reach::Read(_)));
        let mut comparison = Comparison::new(&awake);
        assert_eq!(comparison.changes_later(&all), []);
        let mut later = |choice: &str| {
            let [difference] = comparison.differences.as_mut_slice() else {
                panic!("only the threshold differs");
            };
            let mut choices = difference.choices.iter();
            let at = choices.position(|c| c.text == choice);
            difference.answer = Answer::Use(at.expect("a choice"));
            comparison.changes_later(&all)
        };
        let mac = LaterChanges {
            machines: vec!["Mac".to_owned()],
            how: Later::Gets,
            settings: vec!["Compact threshold".to_owned()],
        };
        assert_eq!(later("70%"), [mac]);
        assert_eq!(later("85%"), []);
    });
}
