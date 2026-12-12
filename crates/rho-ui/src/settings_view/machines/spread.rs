//! Where the Machines graph puts each machine: a pure function of the
//! machines, their links and the room the page gives the graph, so the
//! same machines always look the same and nothing jitters.
//!
//! - **One to four machines** stand in fixed slots: this machine left of
//!   the middle, the machines linked with any other to its right, and the
//!   rest along the bottom. In a room too narrow for their cards and a
//!   link's chip between, the cards are compact.
//! - **Five or more** shrink to compact cards. This machine is in the
//!   middle and the linked machines on an ellipse around it, each next to
//!   the one it links with; the machines linked with none sit in a tray
//!   along the bottom.
//!
//! In less room than its layout needs, the graph keeps the layout on a
//! canvas that zooms out to fit it; it never falls back to a column.
//!
//! Lengths are in rems, so the layout follows the UI scale; the graph
//! widget takes a node's spot as a fraction of its canvas
//! ([`Layout::Fixed`](rho_ui_widgets::graph::Layout::Fixed)).

use std::{collections::HashMap, f32::consts::TAU, hash::Hash};

use gpui_kit::{point, rems, size, Point, Rems, Size};

/// A machine's card while there are four machines or fewer: its icon, and
/// its name over how it is doing, 212 by 60 pixels.
pub(super) const CARD: Size<Rems> = Size {
    width: rems(13.25),
    height: rems(3.75),
};

/// A card from five machines on, or in a room too narrow for two cards,
/// 168 by 44 pixels: its longest status, "Update Rho to link", takes 134
/// with the icon, and two fit the smallest window's graph, 446 pixels
/// inside its padding, with a link's chip between.
pub(super) const COMPACT: Size<Rems> = Size {
    width: rems(10.5),
    height: rems(2.75),
};

/// The least room between two cards, 16 pixels.
const GAP: f32 = 1.;

/// The least room between this machine's card and the linked ones' beside
/// it, 108 pixels: a link's chip, the widest, "Relayed · 84 ms", measures
/// 100, and 4 either side of it.
const CHIP_ROOM: f32 = 6.75;

/// How many machines take fixed slots; from one more, the ellipse.
const SLOTS: usize = 4;

/// The ellipse needs three compact cards with a link chip between each
/// pair. A skinnier ellipse grows tall to clear the centre, shrinking all
/// cards even when the viewport has spare width (37% vs 62% for ten).
const LEAST_WIDTH: Rems = rems(3. * COMPACT.width.0 + 2. * CHIP_ROOM);

/// A pixel, in rems: how close the graph's height comes to the least its
/// layout fits in.
pub(super) const PIXEL: f32 = 1. / 16.;

/// How many times the graph's height doubles, looking for one its layout
/// fits in: far more than any number of machines needs.
const DOUBLINGS: usize = 32;

/// How many straight pieces the ellipse's length is measured in: half a
/// degree each, so the sum is within a fraction of a card of the curve.
const PIECES: usize = 720;

/// Where every machine goes, and how big its card is.
#[derive(Debug, Clone)]
pub(super) struct Spread<Id> {
    /// Each machine's spot: the fraction of the canvas, less one card, its
    /// card's top-left corner is from the canvas's.
    pub(super) spots: HashMap<Id, Point<f32>>,
    /// Every card's size.
    pub(super) card: Size<Rems>,
    /// The canvas the cards are spread on: `room`, or wider or taller where
    /// the layout needs more.
    pub(super) canvas: Size<Rems>,
}

impl<Id: Eq + Hash> Spread<Id> {
    /// Where card `id`'s top-left corner is, in rems from the canvas's: its
    /// spot of the way across and down what the card leaves of the canvas,
    /// as the graph widget's `Layout::Fixed` puts it, given the card as the
    /// node size.
    pub(super) fn corner(&self, id: &Id) -> Option<Point<f32>> {
        let spot = self.spots.get(id)?;
        Some(point(
            spot.x * (self.canvas.width.0 - self.card.width.0),
            spot.y * (self.canvas.height.0 - self.card.height.0),
        ))
    }
}

/// Places `this` machine and the `others`, in the order an ellipse goes
/// round (by name), in `room`, or in as much more as the layout needs.
/// Two machines are linked when `linked` says so of them, in either
/// order. In its slot, `this` machine's card keeps `left` clear on its
/// left where the room allows, for what sits beside it there.
pub(super) fn spread<Id: Clone + Eq + Hash>(
    this: &Id,
    others: &[Id],
    linked: impl Fn(&Id, &Id) -> bool,
    room: Size<Rems>,
    left: Rems,
) -> Spread<Id> {
    let count = others.len() + 1;
    let (ring, tray): (Vec<&Id>, Vec<&Id>) = others.iter().partition(|id| {
        std::iter::once(this)
            .chain(others)
            .any(|other| linked(id, other))
    });
    let card = card_for(count, ring.len(), room.width.0);
    let box_ = size(card.width.0, card.height.0);
    let ring = round(this, &ring, &linked);
    let order: Vec<&Id> = std::iter::once(this)
        .chain(ring.iter().copied())
        .chain(tray.iter().copied())
        .collect();
    let width = room.width.0.max(least_width(count, ring.len(), box_));
    let place = |height: f32| {
        let canvas = size(width, height);
        if count == 1 {
            Some(vec![point(width / 2., height / 2.)])
        } else if count <= SLOTS {
            slots(ring.len(), tray.len(), box_, canvas, left.0)
        } else {
            ellipse(ring.len(), tray.len(), box_, canvas)
        }
    };
    let (height, centers) = fitted(room.height.0, box_, place).unwrap_or_else(|| {
        // Not reached: every layout fits a canvas tall enough. One column.
        let pitch = box_.height + GAP;
        let centers = (0..count)
            .map(|index| point(width / 2., (float(index) + 0.5) * pitch))
            .collect();
        (float(count) * pitch, centers)
    });
    let canvas = size(width, height);
    let spots = order
        .into_iter()
        .zip(centers)
        .map(|(id, center)| (id.clone(), spot(center, box_, canvas)))
        .collect();
    Spread {
        spots,
        card,
        canvas: size(rems(width), rems(height)),
    }
}

/// The least width the layout of `count` machines needs, `ring` of them
/// linked: the ellipse's three cards across, this machine with the linked
/// ones' column beside it, or one card.
fn least_width(count: usize, ring: usize, card: Size<f32>) -> f32 {
    if count > SLOTS {
        LEAST_WIDTH.0
    } else if ring > 0 {
        2. * card.width + CHIP_ROOM
    } else {
        card.width
    }
}

/// `room` tall, at least a `card` tall, where `place` fits the cards in
/// that; else the least height they fit in, to a [`PIXEL`]: with the
/// centres `place` gives there. `None` if they fit in no height.
fn fitted(
    room: f32,
    card: Size<f32>,
    place: impl Fn(f32) -> Option<Vec<Point<f32>>>,
) -> Option<(f32, Vec<Point<f32>>)> {
    let room = room.max(card.height);
    if let Some(centers) = place(room) {
        return Some((room, centers));
    }
    let (mut short, mut tall) = (room, 2. * room);
    let mut fits = None;
    for _ in 0..DOUBLINGS {
        fits = place(tall);
        if fits.is_some() {
            break;
        }
        (short, tall) = (tall, 2. * tall);
    }
    let mut fits = fits?;
    while tall - short > PIXEL {
        let middle = short.midpoint(tall);
        match place(middle) {
            Some(centers) => (tall, fits) = (middle, centers),
            None => short = middle,
        }
    }
    Some((tall, fits))
}

/// The card of each of `count` machines, `ring` of them linked, in a
/// room `width` wide: compact for the ellipse, and for slots too narrow
/// for two cards and a chip between.
fn card_for(count: usize, ring: usize, width: f32) -> Size<Rems> {
    let card = size(CARD.width.0, CARD.height.0);
    if count > SLOTS || width < least_width(count, ring, card) {
        COMPACT
    } else {
        CARD
    }
}

/// `ring` in the order it goes round: each machine linked with `this`,
/// in turn, followed by those linked only with machines placed before it,
/// so each sits next to a machine it links with.
fn round<'a, Id: Eq>(this: &Id, ring: &[&'a Id], linked: impl Fn(&Id, &Id) -> bool) -> Vec<&'a Id> {
    let (placed, mut left): (Vec<&Id>, Vec<&Id>) =
        ring.iter().copied().partition(|id| linked(id, this));
    let mut order = Vec::new();
    for id in placed {
        order.push(id);
        let mut index = 0;
        while index < left.len() {
            if order.iter().any(|placed| linked(left[index], placed)) {
                order.push(left.remove(index));
                index = 0;
            } else {
                index += 1;
            }
        }
    }
    order.extend(left);
    order
}

/// The fixed slots, as centres: this machine left of the middle, `ring`
/// machines in a column to its right, `tray` machines in a row along the
/// bottom. Where the column is too close, the two stand a card and a
/// [`CHIP_ROOM`] apart about the middle; where the row is too tight, the
/// tray goes in rows down from it, as many to a row as fit. This machine
/// moves right, as far as the column allows, to keep `left` clear on its
/// left. `None` when `card`s there would cover one another.
fn slots(
    ring: usize,
    tray: usize,
    card: Size<f32>,
    canvas: Size<f32>,
    left: f32,
) -> Option<Vec<Point<f32>>> {
    let right = [&[0.3][..], &[0.2, 0.55], &[0.15, 0.45, 0.75]];
    let bottom = [&[0.75][..], &[0.3, 0.75], &[0.17, 0.5, 0.83]];
    let (width, height) = (canvas.width, canvas.height);
    let apart = card.width + CHIP_ROOM;
    let (this_x, column_x) = if 0.45 * width >= apart {
        (0.3 * width, 0.75 * width)
    } else {
        ((width - apart) / 2., width.midpoint(apart))
    };
    let this_x = this_x.max((left + card.width / 2.).min(column_x - apart));
    let column = ring.checked_sub(1).map_or(&[][..], |row| right[row]);
    let top: Vec<Point<f32>> = std::iter::once(point(this_x, 0.45 * height))
        .chain(column.iter().map(|&y| point(column_x, y * height)))
        .collect();
    let row = tray.checked_sub(1).map_or(&[][..], |row| bottom[row]);
    let in_a_row: Vec<Point<f32>> = (top.iter().copied())
        .chain(row.iter().map(|&x| point(width * x, 0.8 * height)))
        .collect();
    let per_row = row_room(card, canvas);
    let in_rows: Vec<Point<f32>> = (top.iter().copied())
        .chain((0..tray).map(|index| {
            let row = index / per_row;
            let in_row = per_row.min(tray - row * per_row);
            point(
                spaced(index % per_row, in_row, card.width, width),
                0.8 * height + float(row) * (card.height + GAP),
            )
        }))
        .collect();
    [in_a_row, in_rows]
        .into_iter()
        .find(|centers| clear(centers, card, canvas))
}

/// Whether `card`s centred at `centers`, each kept inside `canvas`, stand
/// [`GAP`] clear of one another.
fn clear(centers: &[Point<f32>], card: Size<f32>, canvas: Size<f32>) -> bool {
    let corners: Vec<Point<f32>> = centers
        .iter()
        .map(|&center| {
            let spot = spot(center, card, canvas);
            point(
                spot.x * (canvas.width - card.width),
                spot.y * (canvas.height - card.height),
            )
        })
        .collect();
    corners.iter().enumerate().all(|(index, a)| {
        corners[index + 1..].iter().all(|b| {
            (a.x - b.x).abs() >= card.width + GAP || (a.y - b.y).abs() >= card.height + GAP
        })
    })
}

/// This machine in the middle of the ellipse, `ring` machines round it,
/// clockwise from just right of the top, and `tray` machines in rows along
/// the bottom, as centres. `None` when the ellipse is too small for its
/// cards to clear one another.
///
/// The ring is spaced evenly by its length counted in cards, a card's
/// width across and its height down, plus [`GAP`]: two cards that far
/// apart on it never overlap, wherever they are.
fn ellipse(
    ring: usize,
    tray: usize,
    card: Size<f32>,
    canvas: Size<f32>,
) -> Option<Vec<Point<f32>>> {
    let per_row = row_room(card, canvas);
    let tray_rows = tray.div_ceil(per_row);
    let ring_height = canvas.height - float(tray_rows) * (card.height + GAP);
    let center = point(canvas.width / 2., ring_height / 2.);
    let radius = point(
        (canvas.width - card.width) / 2.,
        (ring_height - card.height) / 2.,
    );
    let step = point(card.width + GAP, card.height + GAP);
    // The radii in cards: under one, the ring's cards would cover this
    // machine's.
    if radius.x < step.x || radius.y < step.y {
        return None;
    }
    let along = |turn: f32| {
        let angle = turn * TAU;
        point(radius.x * angle.sin(), -radius.y * angle.cos())
    };
    // The ring's length in cards, measured in short straight pieces.
    let mut lengths = vec![0.];
    for piece in 1..=PIECES {
        let (from, to) = (
            along(float(piece - 1) / float(PIECES)),
            along(float(piece) / float(PIECES)),
        );
        let d = point((to.x - from.x) / step.x, (to.y - from.y) / step.y);
        let last = lengths.last().copied().unwrap_or(0.);
        lengths.push(last + d.x.hypot(d.y));
    }
    let total = lengths.last().copied().unwrap_or(0.);
    // Two cards at least `SQRT_2` cards apart along both axes at once
    // are at least one card apart along one of them.
    if ring > 0 && total / float(ring) < std::f32::consts::SQRT_2 {
        return None;
    }
    let ring_spots = (0..ring).map(|index| {
        let want = total * (float(index) + 0.5) / float(ring);
        let piece = lengths.partition_point(|&length| length < want);
        let at = along(float(piece) / float(PIECES));
        point(center.x + at.x, center.y + at.y)
    });
    let tray_spots = (0..tray).map(|index| {
        let row = index / per_row;
        let in_row = if row + 1 == tray_rows {
            tray - row * per_row
        } else {
            per_row
        };
        let y = canvas.height - card.height / 2. - float(row) * (card.height + GAP);
        point(spaced(index % per_row, in_row, card.width, canvas.width), y)
    });
    let centers: Vec<Point<f32>> = std::iter::once(center)
        .chain(ring_spots)
        .chain(tray_spots)
        .collect();
    // A flat ellipse can still bring a ring card over this machine's.
    clear(&centers, card, canvas).then_some(centers)
}

/// How many cards fit side by side across `canvas`, [`GAP`] apart; one at
/// least.
fn row_room(card: Size<f32>, canvas: Size<f32>) -> usize {
    let room = ((canvas.width + GAP) / (card.width + GAP)).floor();
    if room >= 1. {
        // A count of cards across a dialog, far from the cast's limits.
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive whole count of cards, far below usize::MAX"
        )]
        let room = room as usize;
        room
    } else {
        1
    }
}

/// The centre of the `index`th of `of` cards `width` wide, spread evenly
/// across `across`, edge to edge; one alone in the middle.
fn spaced(index: usize, of: usize, width: f32, across: f32) -> f32 {
    if of <= 1 {
        return across / 2.;
    }
    width / 2. + (across - width) * float(index) / float(of - 1)
}

/// The spot of a card `card` big centred at `center` on `canvas`: where its
/// top-left corner is, as a fraction of the canvas less the card, kept
/// inside the canvas.
fn spot(center: Point<f32>, card: Size<f32>, canvas: Size<f32>) -> Point<f32> {
    let along = |center: f32, card: f32, canvas: f32| {
        if canvas > card {
            ((center - card / 2.) / (canvas - card)).clamp(0., 1.)
        } else {
            0.5
        }
    };
    point(
        along(center.x, card.width, canvas.width),
        along(center.y, card.height, canvas.height),
    )
}

/// A count of cards as a float, far below where `f32` loses whole
/// numbers.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "counts of machines on screen, far below 2^24"
)]
fn float(things: usize) -> f32 {
    things as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room the graph has in the UI tests' default window, 1200 by
    /// 800 pixels, and in the smallest window, in rems, inside its
    /// padding; and a room too short for any layout, which the canvas
    /// grows from to the least height its machines need.
    const WIDE: Size<Rems> = Size {
        width: rems(41.25),
        height: rems(27.6875),
    };
    const SMALLEST: Size<Rems> = Size {
        width: rems(27.875),
        height: rems(14.1875),
    };
    const SHORT: Size<Rems> = Size {
        width: rems(41.25),
        height: rems(0.),
    };

    /// Each machine's card, in rems from the canvas's corner.
    fn boxes(spread: &Spread<usize>) -> Vec<(usize, [f32; 4])> {
        let (card, canvas) = (spread.card, spread.canvas);
        let mut boxes: Vec<_> = spread
            .spots
            .iter()
            .map(|(id, spot)| {
                let left = spot.x * (canvas.width.0 - card.width.0);
                let top = spot.y * (canvas.height.0 - card.height.0);
                (*id, [left, top, left + card.width.0, top + card.height.0])
            })
            .collect();
        boxes.sort_by_key(|(id, _)| *id);
        boxes
    }

    /// Asserts no card covers another.
    fn assert_clear(spread: &Spread<usize>) {
        let boxes = boxes(spread);
        for (index, (a, [l1, t1, r1, b1])) in boxes.iter().enumerate() {
            for (b, [l2, t2, r2, b2]) in &boxes[index + 1..] {
                let apart = r1 <= l2 || r2 <= l1 || b1 <= t2 || b2 <= t1;
                assert!(apart, "{a} and {b} overlap: {boxes:?}");
            }
        }
    }

    /// Machine 0 is this one; `links` join the rest.
    fn spread_of(count: usize, links: &[(usize, usize)], room: Size<Rems>) -> Spread<usize> {
        let others: Vec<usize> = (1..count).collect();
        let linked = |a: &usize, b: &usize| {
            links
                .iter()
                .any(|&(x, y)| (x, y) == (*a, *b) || (y, x) == (*a, *b))
        };
        spread(&0, &others, linked, room, rems(0.))
    }

    /// One to sixteen machines, linked with this one or not, clear one
    /// another in every room, on a canvas at least that big.
    #[test]
    fn no_card_covers_another() {
        for count in 1..=16 {
            for linked_with_this in 0..count {
                let links: Vec<_> = (1..=linked_with_this).map(|other| (0, other)).collect();
                for room in [WIDE, SMALLEST, SHORT] {
                    let spread = spread_of(count, &links, room);
                    assert_eq!(spread.spots.len(), count);
                    assert!(
                        spread.canvas.width.0 >= room.width.0
                            && spread.canvas.height.0 >= room.height.0
                    );
                    assert_clear(&spread);
                }
            }
        }
    }

    /// With four machines: this one left of the middle, the one it links
    /// with to its right, the others below; in the smallest window too, on
    /// compact cards, and in a short room, no taller than they need.
    #[test]
    fn four_machines_take_their_slots() {
        for (room, card) in [(WIDE, CARD), (SMALLEST, COMPACT), (SHORT, CARD)] {
            let spread = spread_of(4, &[(0, 1)], room);
            assert_eq!(spread.card, card);
            assert_eq!(spread.canvas.width, room.width, "no wider than the room");
            let boxes = boxes(&spread);
            let [this, linked, below @ ..] = &boxes[..] else {
                panic!("four");
            };
            assert!(
                linked.1[0] - this.1[2] >= CHIP_ROOM,
                "the linked one right of this one, a chip between"
            );
            for (id, other) in below {
                assert!(
                    other[1] >= this.1[3] && other[1] >= linked.1[3],
                    "{id} below"
                );
            }
        }
        let short = spread_of(4, &[(0, 1)], SHORT);
        assert!(short.canvas.height.0 < WIDE.height.0, "{:?}", short.canvas);
    }

    /// Asked to keep room on its left, this machine's card moves right in
    /// its slot until it has the room, or until only a chip's room is left
    /// between it and the column, clear of every card. In the rooms the
    /// page has, with four machines, that is as far as the chip.
    #[test]
    fn this_machine_keeps_room_on_its_left() {
        let left = rems(9.25);
        let linked = |a: &usize, b: &usize| (*a, *b) == (0, 1) || (*a, *b) == (1, 0);
        for room in [WIDE, SMALLEST, SHORT] {
            let spread = spread(&0, &[1, 2, 3], linked, room, left);
            assert_clear(&spread);
            let boxes = boxes(&spread);
            let (this, column) = (boxes[0].1, boxes[1].1);
            let room_kept = this[0] >= left.0 - 0.01;
            let at_the_chip = (column[0] - this[2] - CHIP_ROOM).abs() < 0.01;
            assert!(room_kept || at_the_chip, "{room:?}: {boxes:?}");
        }
        // 60 rems across, this machine's slot puts its card 11.375 rems
        // in, and it can move 7 rems right before the column's chip room.
        let wider = Size {
            width: rems(60.),
            ..WIDE
        };
        let moved = spread(&0, &[1, 2, 3], linked, wider, rems(14.));
        assert!(
            (boxes(&moved)[0].1[0] - 14.).abs() < 0.01,
            "moved right to keep its room: {:?}",
            boxes(&moved)
        );
    }

    /// From five machines, this one is in the middle of the ellipse, the
    /// linked ones round it, the one linked only with another next to it,
    /// and the unlinked ones in the tray along the bottom; where the
    /// room is narrower than the ellipse, the canvas is as wide as it.
    #[test]
    fn five_and_more_go_round_this_machine() {
        // 1..=5 linked with this one, 6 only with 2, 7..=9 with none.
        let links: Vec<_> = (1..=5).map(|id| (0, id)).chain([(6, 2)]).collect();
        for room in [WIDE, SMALLEST, SHORT] {
            let spread = spread_of(10, &links, room);
            assert_eq!(spread.card, COMPACT);
            assert_eq!(spread.canvas.width.0, room.width.0.max(LEAST_WIDTH.0));
            let at = |id| spread.spots[&id];
            assert!((at(0).x - 0.5).abs() < 0.01, "this machine in the middle");
            for id in 7..=9 {
                assert!((at(id).y - 1.).abs() < 0.01, "{id} in the tray");
            }
            // The ring in the order it goes round this machine.
            let canvas = spread.canvas;
            let center = |id| point(at(id).x * canvas.width.0, at(id).y * canvas.height.0);
            let mut ring: Vec<usize> = (1..=6).collect();
            let turn = |id| {
                let (a, this): (Point<f32>, Point<f32>) = (center(id), center(0));
                (a.x - this.x).atan2(this.y - a.y)
            };
            ring.sort_by(|&a, &b| turn(a).total_cmp(&turn(b)));
            let six = ring.iter().position(|&id| id == 6).expect("on the ring");
            let beside_six = [ring[(six + 5) % 6], ring[(six + 1) % 6]];
            assert!(
                beside_six.contains(&2),
                "6 sits next to 2, which it links with"
            );
        }
    }
}
