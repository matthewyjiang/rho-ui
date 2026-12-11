//! Where the person put the Machines graph's cards, kept on this computer
//! in the `graph_positions` table. Until a card moves, every card stands
//! where [`super::spread`] puts it. A move keeps every card's centre, so
//! from then on nothing else shifts when the window or the other machines
//! change. A machine that comes later takes its spot in the spread, or
//! the nearest clear one right and down of it.

use std::{cell::RefCell, collections::HashMap, hash::Hash};

use gpui_kit::{point, rems, size, App, BorrowAppContext as _, Global, Point, Rems, Size};

use super::graph::Item;
use super::spread::Spread;
use crate::machines::MachineId;
use crate::store::{Key, StateDb};

/// How a centre is kept: in thousandths of a rem, under a fiftieth of a
/// pixel, as the schema keeps no REAL.
const PER_REM: f32 = 1000.;

/// The cards' kept centres, by [`key`], in rems from the point the
/// default spread's corner is at; the spread's canvas when the first was
/// kept, which the world keeps holding, so a bigger window later doesn't
/// leave the cards in a corner of it; and the cards as last drawn, which
/// a move keeps.
pub(crate) struct Places {
    kept: HashMap<String, Point<f32>>,
    world: Option<Size<Rems>>,
    drawn: RefCell<LastLaid>,
    db: StateDb,
}

/// The cards as last laid out: each one's centre, and the spread's canvas.
#[derive(Default)]
struct LastLaid {
    centres: Vec<(Item, Point<f32>)>,
    canvas: Size<Rems>,
}

impl Global for Places {}

/// The row `item`'s centre is kept in: a machine's or a peer's card.
/// Satellites follow their card, so keep nothing of their own.
fn key(item: &Item) -> Option<String> {
    match item {
        Item::Machine(id) => Some(machine_key(id)),
        Item::Peer(daemon) => Some(format!("peer:{daemon}")),
        Item::Devices(_) | Item::Client(..) | Item::MoreClients(_) => None,
    }
}

fn machine_key(id: &MachineId) -> String {
    format!("machine:{id}")
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a centre is within a few thousand rems of the spread's corner, and f32 has no lossless conversion to i64"
)]
fn to_thousandths(length: f32) -> i64 {
    (length * PER_REM).round() as i64
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a kept centre is far below 2^24 thousandths of a rem, and i64 has no lossless conversion to f32"
)]
fn from_thousandths(length: i64) -> f32 {
    length as f32 / PER_REM
}

impl Places {
    /// Loads the kept centres.
    pub(crate) fn load(db: &StateDb) -> Self {
        let rows = db.query("SELECT node, x, y FROM graph_positions", [], |row| {
            Ok((
                row.get(0)?,
                point(from_thousandths(row.get(1)?), from_thousandths(row.get(2)?)),
            ))
        });
        let world = db.get(Key::MachinesGraphWorld).and_then(|world| {
            let (width, height) = world.split_once(' ')?;
            let length = |text: &str| text.parse().ok().map(from_thousandths);
            Some(size(rems(length(width)?), rems(length(height)?)))
        });
        Self {
            kept: rows.into_iter().collect(),
            world,
            drawn: RefCell::default(),
            db: db.clone(),
        }
    }

    /// Runs `f` on the kept centres, where the app keeps any: not in
    /// tests that open no app.
    fn update(cx: &mut App, f: impl FnOnce(&mut Self)) {
        if cx.has_global::<Self>() {
            cx.update_global(|this: &mut Self, _| f(this));
        }
    }

    /// Lays `spread`'s cards out where they were put: see [`lay_out`].
    /// `around` is the room satellites take round a card. Notes them as
    /// drawn, for [`Places::keep`].
    pub(super) fn laid_out(spread: Spread<Item>, around: Rems, cx: &App) -> Laid<Item> {
        let Some(this) = cx.try_global::<Self>() else {
            return lay_out(spread, |_| None, around, None);
        };
        let canvas = spread.canvas;
        let at = |item: &Item| this.kept.get(&key(item)?).copied();
        let laid = lay_out(spread, at, around, this.world);
        *this.drawn.borrow_mut() = LastLaid {
            centres: centres(&laid.spread, laid.origin),
            canvas,
        };
        laid
    }

    /// Keeps every card's centre as last drawn, with `moved`'s `by` rems
    /// further on, as after a card was let go there. A card not drawn, as
    /// a peer whose machine is away, keeps its place.
    pub(super) fn keep(moved: &Item, by: Point<f32>, cx: &mut App) {
        Self::update(cx, |this| {
            let drawn = this.drawn.get_mut();
            if this.world.is_none() {
                let world = drawn.canvas;
                let (width, height) = (world.width.0, world.height.0);
                let text = format!("{} {}", to_thousandths(width), to_thousandths(height));
                this.db.set(Key::MachinesGraphWorld, &text);
                this.world = Some(world);
            }
            // As drawn, until the next frame draws it there.
            for (item, centre) in &mut drawn.centres {
                if item == moved {
                    *centre += by;
                }
                let (Some(key), centre) = (key(item), *centre) else {
                    continue;
                };
                this.db.execute(
                    "INSERT OR REPLACE INTO graph_positions (node, x, y) VALUES (?1, ?2, ?3)",
                    (&key, to_thousandths(centre.x), to_thousandths(centre.y)),
                );
                this.kept.insert(key, centre);
            }
        });
    }

    /// Forgets where machine `id`'s card was put, as once it is removed.
    pub(crate) fn forget(id: &MachineId, cx: &mut App) {
        Self::update(cx, |this| {
            let key = machine_key(id);
            this.db
                .execute("DELETE FROM graph_positions WHERE node = ?1", [&key]);
            this.kept.remove(&key);
        });
    }

    /// Forgets every card's place: the graph is the spread again.
    pub(super) fn reset(cx: &mut App) {
        Self::update(cx, |this| {
            // The world first: cut short, rows left without it record the
            // canvas afresh at the next move.
            this.db.remove(Key::MachinesGraphWorld);
            this.db.execute("DELETE FROM graph_positions", []);
            this.kept.clear();
            this.world = None;
        });
    }
}

/// Cards laid out where they were put.
pub(super) struct Laid<Id> {
    /// Their spots, in a world just big enough for them.
    pub(super) spread: Spread<Id>,
    /// Where that world's corner is from the spread's.
    pub(super) origin: Point<f32>,
    /// Whether any card stands where it was put, not where the spread
    /// puts it.
    pub(super) any_kept: bool,
}

/// Each card's centre in `spread`, its world's corner at `origin`, in
/// rems from the default spread's corner.
pub(super) fn centres<Id: Clone + Eq + Hash>(
    spread: &Spread<Id>,
    origin: Point<f32>,
) -> Vec<(Id, Point<f32>)> {
    spread
        .spots
        .keys()
        .filter_map(|id| Some((id.clone(), origin + centre(spread, id)?)))
        .collect()
}

/// The centre of card `id` in `spread`, from its world's corner.
fn centre<Id: Eq + Hash>(spread: &Spread<Id>, id: &Id) -> Option<Point<f32>> {
    let card = spread.card;
    Some(spread.corner(id)? + point(card.width.0 / 2., card.height.0 / 2.))
}

/// Lays `spread`'s cards out at the centres `kept` gives, with `around`
/// rems round each card for its satellites: the most any card's take,
/// this machine's with its clients' names on its left, so that room
/// stays where the cards were put. While none is kept, that is
/// the spread itself. Otherwise each card not kept starts at its spot in
/// the spread and steps a card and its room right, then down, and so on,
/// until it is clear of every card placed before it; and the world holds
/// `world` (the spread's canvas when the first card was kept; until then,
/// the spread's), the cards and their room. It only grows from that
/// canvas, so a line of satellites beside a card only gains room.
pub(super) fn lay_out<Id: Clone + Eq + Hash>(
    spread: Spread<Id>,
    kept: impl Fn(&Id) -> Option<Point<f32>>,
    around: Rems,
    world: Option<Size<Rems>>,
) -> Laid<Id> {
    let mut placed: Vec<(Id, Point<f32>)> = Vec::new();
    let mut loose: Vec<(Id, Point<f32>)> = Vec::new();
    for id in spread.spots.keys() {
        match (kept(id), centre(&spread, id)) {
            (Some(at), _) => placed.push((id.clone(), at)),
            (None, Some(at)) => loose.push((id.clone(), at)),
            (None, None) => {}
        }
    }
    if placed.is_empty() {
        return Laid {
            spread,
            origin: point(0., 0.),
            any_kept: false,
        };
    }
    let card = spread.card;
    let pitch = point(card.width.0 + around.0 * 2., card.height.0 + around.0 * 2.);
    // Top to bottom, then left to right, so the order is the same each
    // time.
    loose.sort_by(|(_, a), (_, b)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    for (id, start) in loose {
        let clear = |at: Point<f32>| {
            placed.iter().all(|(_, other)| {
                (at.x - other.x).abs() >= pitch.x || (at.y - other.y).abs() >= pitch.y
            })
        };
        // A card blocks at most three of the staircase's steps: with one
        // more than three for each card, one is clear.
        let mut at = start;
        for step in 0..=placed.len() * 3 {
            if clear(at) {
                break;
            }
            if step % 2 == 0 {
                at.x += pitch.x;
            } else {
                at.y += pitch.y;
            }
        }
        placed.push((id, at));
    }
    // The spread's canvas stays in the world, so keeping every card where
    // the spread put it changes nothing.
    let reach = point(pitch.x / 2., pitch.y / 2.);
    let base = world.unwrap_or(spread.canvas);
    let (mut least, mut most) = (point(0_f32, 0.), point(base.width.0, base.height.0));
    for (_, at) in &placed {
        least = point(least.x.min(at.x - reach.x), least.y.min(at.y - reach.y));
        most = point(most.x.max(at.x + reach.x), most.y.max(at.y + reach.y));
    }
    let world = size(rems(most.x - least.x), rems(most.y - least.y));
    let free = point(world.width.0 - card.width.0, world.height.0 - card.height.0);
    let spots = placed
        .into_iter()
        .map(|(id, at)| {
            let corner = at - least - point(card.width.0 / 2., card.height.0 / 2.);
            (id, point(corner.x / free.x, corner.y / free.y))
        })
        .collect();
    Laid {
        spread: Spread {
            spots,
            card,
            canvas: world,
        },
        origin: least,
        any_kept: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_view::machines::spread::CARD;

    /// Four cards in a row, a card's width and a rem apart, on a canvas
    /// that just holds them.
    fn row() -> Spread<usize> {
        let canvas = size(rems(CARD.width.0 * 4. + 3.), CARD.height);
        let spots = [0., 1. / 3., 2. / 3., 1.]
            .into_iter()
            .enumerate()
            .map(|(at, x)| (at, point(x, 0.)))
            .collect();
        Spread {
            spots,
            card: CARD,
            canvas,
        }
    }

    /// Each card's box, in rems from the spread's corner.
    fn boxes(laid: &Laid<usize>) -> HashMap<usize, (Point<f32>, Point<f32>)> {
        let half = point(CARD.width.0 / 2., CARD.height.0 / 2.);
        centres(&laid.spread, laid.origin)
            .into_iter()
            .map(|(id, at)| (id, (at - half, at + half)))
            .collect()
    }

    /// Keeping every card where a spread with room round its cards put it
    /// changes nothing, as on the first move.
    #[test]
    fn keeping_the_spread_changes_nothing() {
        let spread = Spread {
            spots: HashMap::from([(0, point(0.25, 0.5)), (1, point(0.75, 0.5))]),
            card: CARD,
            canvas: size(rems(60.), rems(30.)),
        };
        let unmoved = lay_out(spread.clone(), |_| None, rems(2.), None);
        let centres = centres(&unmoved.spread, unmoved.origin);
        let kept = |id: &usize| {
            centres
                .iter()
                .find(|(each, _)| each == id)
                .map(|(_, at)| *at)
        };
        let laid = lay_out(spread.clone(), kept, rems(2.), None);
        assert!(laid.any_kept);
        assert_eq!(laid.origin, point(0., 0.));
        assert_eq!(laid.spread.canvas, spread.canvas);
        for (id, spot) in &spread.spots {
            let now = laid.spread.spots[id];
            assert!(
                (now - *spot).x.abs() < 1e-5 && (now - *spot).y.abs() < 1e-5,
                "{id}"
            );
        }
    }

    /// Kept cards stand exactly where they were put; one not kept starts
    /// at its spot in the spread and steps right and down until it is
    /// clear of them, with room for satellites between.
    #[test]
    fn a_new_machine_takes_a_clear_spot_beside_saved_ones() {
        let around = rems(2.);
        let spread = row();
        let unmoved = lay_out(spread.clone(), |_| None, around, None);
        let unmoved = centres(&unmoved.spread, unmoved.origin);
        let at = |id| {
            unmoved
                .iter()
                .find(|(each, _)| *each == id)
                .map(|(_, at)| *at)
        };
        // 0 stays; 1 went 5 rems down; 2 went onto 3's spot; 3 is new.
        let kept = |id: &usize| match id {
            0 => at(0),
            1 => at(1).map(|at| at + point(0., 5.)),
            2 => at(3),
            _ => None,
        };
        let laid = lay_out(spread, kept, around, None);
        assert!(laid.any_kept);
        let boxes = boxes(&laid);
        for id in 0..3 {
            let (low, _) = boxes[&id];
            let want = kept(&id).expect("kept") - point(CARD.width.0 / 2., CARD.height.0 / 2.);
            assert!(
                (low - want).x.abs() < 1e-3 && (low - want).y.abs() < 1e-3,
                "{id}"
            );
        }
        let (low, high) = boxes[&3];
        for id in 0..3 {
            let (other_low, other_high) = boxes[&id];
            let apart = low.x >= other_high.x + around.0 * 2. - 1e-3
                || other_low.x >= high.x + around.0 * 2. - 1e-3
                || low.y >= other_high.y + around.0 * 2. - 1e-3
                || other_low.y >= high.y + around.0 * 2. - 1e-3;
            assert!(apart, "3 at {low:?} is on {id} at {other_low:?}");
        }
        assert!(
            low.x >= boxes[&2].0.x && low.y >= boxes[&2].0.y,
            "3 went left or up of its spot: {low:?}"
        );
        // The world holds every card and its room, from its corner.
        let world = laid.spread.canvas;
        for (low, high) in boxes.values() {
            let (low, high) = (*low - laid.origin, *high - laid.origin);
            assert!(low.x >= around.0 - 1e-3 && low.y >= around.0 - 1e-3);
            assert!(high.x <= world.width.0 - around.0 + 1e-3);
            assert!(high.y <= world.height.0 - around.0 + 1e-3);
        }
    }
}
