use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::Duration,
};

use super::super::tests::{ended, here, id, job, mark, named, rebuild, saved, shown};
use super::{Elsewhere, Landing, Spot, Step};
use crate::{
    session_list::{Filter, JobSession, SavedSession, SessionList},
    Bot, BotFace, BotId, JobActivity, Kind, MachineId, RowPlace, SessionKey, SessionMark,
    TurnInstant,
};

const NOW: u64 = 1_792_134_000;
const NOW_ROW: i64 = 1_792_134_000;

fn far() -> MachineId {
    MachineId::from("far")
}

/// Session `text` on machine `far` if it starts with one, last active `ago`
/// seconds ago, pinned at `pinned` if so.
fn session(text: &str, ago: i64, pinned: Option<u64>) -> SavedSession {
    SavedSession {
        id: key(text),
        mark: pinned.map(|at| SessionMark::Pinned { at }),
        ..saved(text, Some(text), NOW_ROW - ago)
    }
}

fn key(text: &str) -> SessionKey {
    match text.strip_prefix("far-") {
        Some(id) => SessionKey::new(far(), id.into()),
        None => id(text),
    }
}

/// The job of session `text`, at work for `ran` seconds, which has the title
/// its row does.
fn works(text: &str, ran: u64) -> JobSession {
    JobSession {
        title: Some(text.into()),
        ..job(text, JobActivity::Working, Some(ran))
    }
}

fn list_of(sessions: Vec<SavedSession>) -> SessionList {
    let mut list = SessionList::default();
    let (there, near) = sessions
        .into_iter()
        .partition(|session| session.id.machine == far());
    list.set_saved(&here(), near);
    list.set_saved(&far(), there);
    rebuild(&mut list, NOW_ROW);
    list
}

/// Two machines' pinned sessions, "far"'s clock ahead, then two of the
/// automatic order.
fn pinned_on_two_machines() -> SessionList {
    list_of(vec![
        session("c", 5, Some(NOW - 30)),
        session("far-a1", 1, Some(NOW + 50)),
        session("d", 4, Some(NOW - 30)),
        session("far-b", 3, Some(NOW - 40)),
        session("new", 10, None),
        session("old", 20, None),
    ])
}

/// Does what the daemons do with `landing` of `text`, as the app asks them.
fn save(list: &mut SessionList, text: &str, landing: Option<Landing>) {
    match landing {
        Some(Landing::Pin(place)) => {
            list.pin_at(&key(text), place, NOW);
        }
        Some(Landing::Lead(place)) => {
            list.place_at(&key(text), place);
        }
        Some(Landing::Unpin) => {
            list.set_mark(&key(text), SessionMark::Kept { at: NOW });
        }
        Some(Landing::Bot(_)) => panic!("{text} is no bot"),
        None => {}
    }
    rebuild(list, NOW_ROW);
}

/// Drags `text` to `spot`: what the list shows on the way and once let go.
fn drag(list: &mut SessionList, text: &str, spot: Spot) -> [Vec<String>; 2] {
    assert!(list.lift(&key(text), TurnInstant::now()), "{text} lifts");
    list.carry(spot);
    let on_the_way = shown(list);
    let landing = list.let_go(NOW);
    save(list, text, landing);
    [on_the_way, shown(list)]
}

/// Pins from before the user's order show as they did, the latest on top,
/// and those of one second in an order that a new status doesn't change.
#[test]
fn pins_that_were_never_moved_keep_their_order() {
    let mut list = pinned_on_two_machines();
    assert_eq!(shown(&list), ["far-a1", "d", "c", "far-b", "new", "old"]);
    list.set_last_turns(&here(), ended(&["c"]));
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["far-a1", "d", "c", "far-b", "new", "old"]);
}

/// A row lands where the list showed it on the way, next to rows of another
/// machine too, and no other row changes. One dropped below the pinned ones
/// goes back to its automatic place.
#[test]
fn a_row_lands_where_the_list_showed_it() {
    use Spot::{Automatic, Own};
    for (row, spot, after) in [
        ("old", Own(0), "old far-a1 d c far-b new"),
        ("old", Own(2), "far-a1 d old c far-b new"),
        ("new", Own(4), "far-a1 d c far-b new old"),
        ("far-a1", Own(3), "d c far-b far-a1 new old"),
        ("c", Own(0), "c far-a1 d far-b new old"),
        ("c", Own(9), "far-a1 d far-b c new old"),
        ("c", Automatic, "far-a1 d far-b c new old"),
        ("new", Automatic, "far-a1 d c far-b new old"),
        ("far-a1", Own(0), "far-a1 d c far-b new old"),
    ] {
        let mut list = pinned_on_two_machines();
        let after: Vec<_> = after.split(' ').map(str::to_owned).collect();
        let places = |list: &SessionList| -> Vec<_> {
            let others = list.rows().filter(|other| other.id != key(row));
            let mut places: Vec<_> =
                (others.map(|row| (row.id.clone(), row.pinned.clone()))).collect();
            places.sort_by(|a, b| a.0.cmp(&b.0));
            places
        };
        let before = places(&list);
        let shows = drag(&mut list, row, spot);
        assert_eq!(shows, [after.clone(), after], "{row} to {spot:?}");
        assert_eq!(places(&list), before, "{row} to {spot:?}");
        let pinned = list.row(&key(row)).is_some_and(|row| row.pinned.is_some());
        assert_eq!(pinned, spot != Automatic, "{row} to {spot:?}");
    }
}

/// A row goes on top even where another machine's clock put one ahead of
/// now, whether it is dragged there or pinned from its menu.
#[test]
fn the_newest_pin_is_on_top_of_one_ahead_of_the_clock() {
    let mut list = pinned_on_two_machines();
    drag(&mut list, "old", Spot::Own(0));
    let place = list.top_place(&key("new"), NOW);
    list.pin_at(&key("new"), place, NOW);
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["new", "old", "far-a1", "d", "c", "far-b"]);

    // One that kept its place while it was unpinned.
    mark(&mut list, "c", SessionMark::Kept { at: NOW });
    let place = list.top_place(&key("c"), NOW);
    list.pin_at(&key("c"), place, NOW);
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["c", "new", "old", "far-a1", "d", "far-b"]);
}

/// Letting go where the row was changes nothing.
#[test]
fn a_row_let_go_where_it_was_saves_nothing() {
    let mut list = pinned_on_two_machines();
    for (row, away) in [("c", Spot::Automatic), ("new", Spot::Own(1))] {
        assert!(list.lift(&key(row), TurnInstant::now()));
        let (_, home) = list.lifted().expect("it is lifted");
        assert!(list.carry(away));
        assert!(list.carry(home));
        assert_eq!(list.let_go(NOW), None, "{row}");
    }
}

/// With a filter on, the row goes right after the one it was dropped under,
/// before the pinned rows the filter hides.
#[test]
fn a_filtered_list_keeps_the_hidden_rows_together() {
    let mut list = list_of(vec![
        session("a", 1, Some(NOW - 10)),
        session("far-b", 1, Some(NOW - 20)),
        session("far-c", 1, Some(NOW - 30)),
        session("d", 1, Some(NOW - 40)),
        session("e", 1, None),
    ]);
    let mut filter = Filter::default();
    filter.toggle_machine(&far());
    list.set_filter(filter);
    rebuild(&mut list, NOW_ROW);
    let after = ["a", "e", "d"].map(str::to_owned).to_vec();
    assert_eq!(drag(&mut list, "e", Spot::Own(1)), [after.clone(), after]);
    list.set_filter(Filter::default());
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["a", "e", "far-b", "far-c", "d"]);
}

/// While a row is lifted, no other moves: not one that is done or needs the
/// user, one marked elsewhere, or a new one. All that shows once it lands.
#[test]
fn nothing_moves_under_a_lifted_row() {
    let mut list = pinned_on_two_machines();
    assert!(list.lift(&key("c"), TurnInstant::now()));
    list.carry(Spot::Own(0));
    let held = ["c", "far-a1", "d", "far-b", "new", "old"];
    assert_eq!(shown(&list), held);

    list.set_last_turns(&here(), ended(&["old"]));
    mark(&mut list, "d", SessionMark::Done { at: NOW });
    let clock = TurnInstant::now();
    let jobs = vec![works("new", 600), works("made", 1)];
    list.set_jobs(&here(), jobs, clock, NOW_ROW);
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), held);

    let landing = list.let_go(NOW);
    save(&mut list, "c", landing);
    let now = shown(&list);
    assert_eq!(now[..3], ["c", "far-a1", "far-b"]);
    assert!(!now.contains(&"d".to_owned()), "{now:?}");
    assert!(now.contains(&"made".to_owned()), "{now:?}");

    // One deleted meanwhile is no longer lifted, nor does it move among
    // pinned rows that aren't there.
    for deleted in ["far-b", "c"] {
        assert!(list.lift(&key("c"), TurnInstant::now()));
        list.remove(&key(deleted));
        rebuild(&mut list, NOW_ROW);
        assert_eq!(list.lifted(), None, "{deleted}");
        assert!(!shown(&list).contains(&deleted.to_owned()));
    }
}

/// A pinned session long at work has no spot under the pinned rows, as it
/// goes to Working: the list says so before it is let go.
#[test]
fn a_session_at_work_says_it_leaves_for_working() {
    let work = |elapsed| {
        let mut list = pinned_on_two_machines();
        let clock = TurnInstant::now();
        let jobs = vec![works("c", elapsed)];
        list.set_jobs(&here(), jobs, clock, NOW_ROW);
        rebuild(&mut list, NOW_ROW);
        assert!(list.lift(&key("c"), clock));
        list.carry(Spot::Automatic);
        (list, clock)
    };
    for (elapsed, leaves) in [(1, false), (600, true)] {
        let (list, _) = work(elapsed);
        assert_eq!(list.lands_elsewhere(), leaves.then_some(Elsewhere::Working));
        assert_eq!(shown(&list).contains(&"c".to_owned()), !leaves);
    }
    let (mut list, clock) = work(600);
    let landing = list.let_go(NOW);
    assert_eq!(landing, Some(Landing::Unpin));
    list.set_mark(&key("c"), SessionMark::Kept { at: NOW });
    list.rebuild(
        NOW_ROW,
        clock.after(Duration::from_secs(1)),
        &HashSet::new(),
        named(|_| ("atlas", Path::new("/w"))),
    );
    assert_eq!(
        shown(&list),
        ["far-a1", "d", "far-b", "new", "old", "~", "[Working 1]"]
    );
    let working = list.row(&key("c")).expect("its row");
    assert!(!list.can_lift(working), "it has no place there");
}

/// A session that left its Discord channel settles once unpinned: the list
/// says so before it is let go.
#[test]
fn a_session_only_its_pin_lists_says_it_settles() {
    let mut list = pinned_on_two_machines();
    list.note_bot_channels([(key("far-b"), "c-1".to_owned())]);
    rebuild(&mut list, NOW_ROW);
    let step = list.step(&key("far-b"), Step::Down, TurnInstant::now(), NOW);
    assert_eq!(step, None, "a key can't settle it");

    assert!(list.lift(&key("far-b"), TurnInstant::now()));
    assert_eq!(list.lands_elsewhere(), None);
    list.carry(Spot::Automatic);
    assert_eq!(list.lands_elsewhere(), Some(Elsewhere::Settled));
    let landing = list.let_go(NOW);
    save(&mut list, "far-b", landing);
    assert!(!shown(&list).contains(&"far-b".to_owned()));
}

fn lead(text: &str, ago: u32) -> SavedSession {
    SavedSession {
        kind: Kind::Lead,
        created: Some(NOW - u64::from(ago)),
        ..session(text, ago.into(), None)
    }
}

/// A lead goes to any place among the leads, of any machine, past one that is
/// settled, and no mark moves it: it is back there once restored. A pin from
/// before leads had an order neither puts it on top nor keeps it active.
#[test]
fn leads_go_in_any_order() {
    let pinned = SavedSession {
        mark: Some(SessionMark::Pinned { at: NOW }),
        ..lead("old", 30)
    };
    let sessions = vec![lead("a", 1), lead("far-b", 10), lead("gone", 15)];
    let mut list = list_of(
        sessions
            .into_iter()
            .chain([lead("c", 20), pinned])
            .collect(),
    );
    mark(&mut list, "gone", SessionMark::Done { at: NOW });
    rebuild(&mut list, NOW_ROW);
    let leads = |list: &SessionList| shown(list)[1..5].join(" ");
    assert_eq!(leads(&list), "a far-b c old");
    for (row, spot, after) in [
        ("a", Spot::Own(2), "far-b c a old"),
        ("a", Spot::Automatic, "far-b c old a"),
        ("old", Spot::Own(1), "far-b old c a"),
        ("c", Spot::Own(0), "c far-b old a"),
    ] {
        let [on_the_way, _] = drag(&mut list, row, spot);
        assert_eq!(on_the_way[1..5].join(" "), after, "{row} to {spot:?}");
        assert_eq!(leads(&list), after, "{row} to {spot:?}");
    }

    mark(&mut list, "old", SessionMark::Done { at: NOW });
    rebuild(&mut list, NOW_ROW);
    assert!(!shown(&list).contains(&"old".to_owned()));
    mark(&mut list, "old", SessionMark::Kept { at: NOW });
    rebuild(&mut list, NOW_ROW);
    assert_eq!(leads(&list), "c far-b old a");

    mark(&mut list, "a", SessionMark::Pinned { at: NOW });
    let quiet = NOW_ROW + 8 * 24 * 3600;
    rebuild(&mut list, quiet);
    assert!(!shown(&list).contains(&"a".to_owned()), "settled");
}

/// Leads move among leads alone, and what can't be pinned doesn't lift: a
/// settled session, one its daemon hasn't saved, or a search's finds.
#[test]
fn a_row_moves_only_in_its_own_section() {
    let mut list = list_of(vec![
        lead("top", 1),
        lead("low", 2),
        session("a", 1, Some(NOW)),
        session("b", 2, None),
        session("gone", 90 * 24 * 3600, None),
    ]);
    let shows = drag(&mut list, "low", Spot::Own(0));
    let leads = ["[Leads]", "low", "top", "[Sessions]", "a", "b"];
    assert_eq!(shows[1][..6], leads);
    let gone = list.row(&key("gone")).expect("its row");
    assert!(!list.can_lift(gone), "settled");

    let jobs = vec![works("unsaved", 1)];
    list.set_jobs(&here(), jobs, TurnInstant::now(), NOW_ROW);
    rebuild(&mut list, NOW_ROW);
    assert!(!list.lift(&key("unsaved"), TurnInstant::now()), "unsaved");
    list.set_query("a");
    rebuild(&mut list, NOW_ROW);
    assert!(!list.lift(&key("a"), TurnInstant::now()), "found");
}

/// The keyboard moves a row one place, into the pinned ones and out.
#[test]
fn a_step_goes_one_place() {
    let mut list = pinned_on_two_machines();
    let clock = TurnInstant::now();
    for (row, step, after) in [
        ("old", Step::Down, "far-a1 d c far-b new old"),
        ("old", Step::Up, "far-a1 d c far-b old new"),
        ("old", Step::Up, "far-a1 d c old far-b new"),
        ("far-a1", Step::Up, "far-a1 d c old far-b new"),
        ("far-a1", Step::Down, "d far-a1 c old far-b new"),
        ("far-b", Step::Down, "d far-a1 c old far-b new"),
        ("far-b", Step::Down, "d far-a1 c old far-b new"),
        ("old", Step::Down, "d far-a1 c far-b new old"),
    ] {
        let landing = list.step(&key(row), step, clock, NOW);
        save(&mut list, row, landing);
        assert_eq!(shown(&list).join(" "), after, "{row} {step:?}");
    }
}

/// Bots of two machines, one of them from before places, go in any order;
/// each move changes that bot's place alone. A lone bot stays put.
#[test]
fn bots_go_in_any_order() {
    const IDS: [&str; 3] = [
        "10000000-0000-4000-8000-000000000000",
        "20000000-0000-4000-8000-000000000000",
        "30000000-0000-4000-8000-000000000000",
    ];
    let bot = |name: &str, ix: usize, place| {
        let bot = Bot::new(name, BotFace::Cat, None, None).at_place(place);
        (Some(BotId::new(IDS[ix])), bot)
    };
    let added = RowPlace::since(NOW, IDS[0]);
    let mut near = BTreeMap::from([bot("new", 0, Some(added)), bot("one", 1, None)]);
    let mut list = SessionList::default();
    list.set_saved(&here(), vec![saved("a", Some("a"), NOW_ROW)]);
    let first = BTreeMap::from([bot("one", 1, None)]);
    list.set_bots(&here(), first);
    rebuild(&mut list, NOW_ROW);
    let lone = list.row_at_first().id.clone();
    assert!(!list.lift(&lone, TurnInstant::now()));

    list.set_bots(&here(), near.clone());
    list.set_bots(&far(), BTreeMap::from([bot("two", 2, None)]));
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["one", "two", "new", "a"]);
    let chat = |list: &SessionList, name: &str| {
        let row = list.rows.iter().find(|row| &*row.title() == name);
        row.expect("the bot's row").id.clone()
    };
    for (name, ix, spot, after) in [
        ("new", 0, Spot::Own(1), ["one", "new", "two", "a"]),
        ("one", 1, Spot::Own(2), ["new", "two", "one", "a"]),
        ("one", 1, Spot::Own(0), ["one", "new", "two", "a"]),
        ("new", 0, Spot::Automatic, ["one", "two", "new", "a"]),
    ] {
        let id = chat(&list, name);
        assert!(list.lift(&id, TurnInstant::now()), "{name}");
        list.carry(spot);
        assert_eq!(shown(&list), after, "{name}");
        let Some(Landing::Bot(place)) = list.let_go(NOW) else {
            panic!("{name} moves");
        };
        let key = Some(BotId::new(IDS[ix]));
        near.get_mut(&key).expect("a bot here").place = Some(place);
        list.set_bots(&here(), near.clone());
        rebuild(&mut list, NOW_ROW);
        assert_eq!(shown(&list), after, "{name}");
    }
}

/// A list read before the user moved a row, or marked it since, doesn't
/// move it back.
#[test]
fn a_list_from_before_a_move_keeps_it() {
    let mut list = pinned_on_two_machines();
    drag(&mut list, "old", Spot::Own(1));
    let changed = HashSet::from([key("old")]);
    let mut late = vec![session("old", 20, None)];
    list.keep_changed(&changed, &HashSet::new(), &mut late);
    list.set_saved(&here(), late);
    rebuild(&mut list, NOW_ROW);
    assert_eq!(shown(&list), ["far-a1", "old", "far-b"]);
}
