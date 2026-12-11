//! Where each item of a graph sits: a pure function of the model and the
//! layout, so the same graph always looks the same.
//!
//! Nodes sit at spots: points in the graph's area, each axis running from
//! 0 to 1. The area is the canvas inset by half a node on each side, so a
//! node at any spot stays inside the canvas whatever its size. A satellite
//! sits at an offset in rems from its parent's centre. Elements and the
//! painted lines both take their places from [`Placement::locate`].

use std::{
    collections::HashMap,
    f32::consts::{FRAC_PI_3, TAU},
    hash::Hash,
};

use gpui_kit::{point, rems, size, Point, Rems, Size};

use super::{state::Item, GraphModel, Layout, Side};

/// A point in the graph's area, each axis from 0 to 1.
pub(super) type Spot = Point<f32>;

/// The middle of the area.
const MIDDLE: Spot = Point { x: 0.5, y: 0.5 };

/// The room between a node's edge and its satellites, and between two
/// satellites, in rems.
const SATELLITE_GAP: f32 = 1.0;

/// How far a node may sit from the middle, on either axis, and still put
/// its satellites on the side away from its edges, as the middle node of a
/// radial layout does. Further out that side is often off the canvas.
const NEAR_MIDDLE: f32 = 0.25;

/// The diameter of a node's connect handle, 12 pixels. It sits just
/// inside the node's right edge, so all of it starts a drag.
pub(super) const HANDLE_SIZE: Rems = rems(0.75);

/// How far the handle's centre sits in from the node's right edge.
pub(super) const HANDLE_INSET: Rems = rems(HANDLE_SIZE.0 / 2.);

/// Where everything of one model goes.
#[derive(Debug, Clone)]
pub(super) struct Placement<Id> {
    /// Each node's spot, in the model's order.
    nodes: Vec<(Id, Spot)>,
    /// Each satellite of a node: the node, the offset from it in rems,
    /// and the side of it the satellite sits on.
    satellites: HashMap<Id, (Id, Point<f32>, Side)>,
    node_size: Size<Rems>,
    satellite: Rems,
}

impl<Id: Clone + Eq + Hash> Placement<Id> {
    /// Places `model` by `layout`, with nodes of `node_size` and satellites
    /// `satellite` across, on the side of their node the owner picks in
    /// `sides`, if it does.
    pub(super) fn new(
        model: &GraphModel<Id>,
        layout: &Layout<Id>,
        node_size: Size<Rems>,
        satellite: Rems,
        sides: &HashMap<Id, Side>,
    ) -> Self {
        let nodes = match layout {
            Layout::Radial { center } => radial(model, center),
            Layout::Fixed(spots) => model
                .nodes
                .iter()
                .map(|node| {
                    let spot = spots.get(&node.id).copied().unwrap_or(MIDDLE);
                    (node.id.clone(), spot)
                })
                .collect(),
        };
        let satellites = satellites(model, &nodes, node_size, satellite, sides);
        Self {
            nodes,
            satellites,
            node_size,
            satellite,
        }
    }

    /// The spot of node `id`, if it is one.
    pub(super) fn spot(&self, id: &Id) -> Option<Spot> {
        self.nodes
            .iter()
            .find(|(node, _)| node == id)
            .map(|(_, spot)| *spot)
    }

    /// Where `item`'s centre is: a spot, and an offset from it in rems.
    pub(super) fn locate(&self, item: &Item<Id>) -> Option<(Spot, Point<f32>)> {
        match item {
            Item::Node(id) => Some((self.spot(id)?, point(0., 0.))),
            Item::Satellite(id) => {
                let (parent, offset, _) = self.satellites.get(id)?;
                Some((self.spot(parent)?, *offset))
            }
            Item::Edge(a, b) => {
                let (a, b) = (self.spot(a)?, self.spot(b)?);
                let middle = point(f32::midpoint(a.x, b.x), f32::midpoint(a.y, b.y));
                Some((middle, point(0., 0.)))
            }
        }
    }

    /// The side of its node satellite `id` sits on.
    pub(super) fn side(&self, id: &Id) -> Option<Side> {
        self.satellites.get(id).map(|(_, _, side)| *side)
    }

    /// Where the centre of node `id`'s connect handle is.
    pub(super) fn handle(&self, id: &Id) -> Option<(Spot, Point<f32>)> {
        let offset = self.node_size.width.0 / 2. - HANDLE_INSET.0;
        Some((self.spot(id)?, point(offset, 0.)))
    }

    /// Where `item`'s centre is in a world `world` big, in rems from its
    /// top-left corner.
    pub(super) fn center_in(&self, item: &Item<Id>, world: Size<Rems>) -> Option<Point<f32>> {
        let (spot, offset) = self.locate(item)?;
        let inset = self.inset();
        let across = world.width.0 - inset.width.0 * 2.;
        let down = world.height.0 - inset.height.0 * 2.;
        Some(point(
            inset.width.0 + across * spot.x + offset.x,
            inset.height.0 + down * spot.y + offset.y,
        ))
    }

    /// How big `item` is drawn: a node, a satellite, or an edge's chip,
    /// which its owner draws and is taken as big as a node.
    pub(super) fn size_of(&self, item: &Item<Id>) -> Size<Rems> {
        match item {
            Item::Satellite(_) => size(self.satellite, self.satellite),
            Item::Node(_) | Item::Edge(..) => self.node_size,
        }
    }

    /// How far the area is inset from the canvas: half a node each way.
    pub(super) fn inset(&self) -> Size<Rems> {
        size(
            rems(self.node_size.width.0 / 2.),
            rems(self.node_size.height.0 / 2.),
        )
    }
}

/// `center` in the middle and every other node on the ellipse that touches
/// the area's edges, evenly spaced in the model's order, from the right
/// going clockwise. Without `center` among the nodes, all go on the ellipse.
fn radial<Id: Clone + Eq>(model: &GraphModel<Id>, center: &Id) -> Vec<(Id, Spot)> {
    let ring = model.nodes.iter().filter(|node| node.id != *center).count();
    let mut on_ring = 0;
    model
        .nodes
        .iter()
        .map(|node| {
            if node.id == *center {
                return (node.id.clone(), MIDDLE);
            }
            let angle = TAU * count(on_ring) / count(ring);
            on_ring += 1;
            let spot = point(0.5 + 0.5 * angle.cos(), 0.5 + 0.5 * angle.sin());
            (node.id.clone(), spot)
        })
        .collect()
}

/// Places each node's satellites. On the side the owner picks for the
/// node in `sides`, they stand in a line along it, centred on it.
/// Otherwise they fan out around one direction: a node near the middle
/// puts them on the side away from its edges, or below it without any, and
/// a node further out turns them a sixth of a turn off the way to the
/// middle, which keeps them on the canvas and off the node's edge to the
/// middle. They read in the model's order, top to bottom along a line or
/// fan that runs down, else left to right.
fn satellites<Id: Clone + Eq + Hash>(
    model: &GraphModel<Id>,
    nodes: &[(Id, Spot)],
    node_size: Size<Rems>,
    satellite: Rems,
    sides: &HashMap<Id, Side>,
) -> HashMap<Id, (Id, Point<f32>, Side)> {
    let spots: HashMap<&Id, Spot> = nodes.iter().map(|(id, spot)| (id, *spot)).collect();
    let mut children: HashMap<&Id, Vec<&Id>> = HashMap::new();
    for each in &model.satellites {
        if spots.contains_key(&each.parent) {
            children.entry(&each.parent).or_default().push(&each.id);
        }
    }
    let mut placed = HashMap::new();
    for (parent, ids) in children {
        let spot = spots[parent];
        let near_middle =
            (spot.x - MIDDLE.x).abs() <= NEAR_MIDDLE && (spot.y - MIDDLE.y).abs() <= NEAR_MIDDLE;
        if let Some(side) = sides.get(parent) {
            for (id, offset) in ids
                .iter()
                .zip(along(*side, ids.len(), node_size, satellite))
            {
                placed.insert((*id).clone(), (parent.clone(), offset, *side));
            }
            continue;
        }
        let direction = if near_middle {
            let neighbours: Vec<Spot> = model
                .edges
                .iter()
                .filter_map(|edge| match (&edge.a, &edge.b) {
                    (a, b) if a == parent => spots.get(b).copied(),
                    (a, b) if b == parent => spots.get(a).copied(),
                    _ => None,
                })
                .collect();
            away_from(spot, &neighbours)
        } else {
            angle(MIDDLE.x - spot.x, MIDDLE.y - spot.y) + FRAC_PI_3
        };
        let fan = fan(node_size, satellite);
        let first = direction - fan * (count(ids.len()) - 1.) / 2.;
        let mut offsets: Vec<Point<f32>> = (0..ids.len())
            .map(|index| clear_of(node_size, satellite, first + fan * count(index)))
            .collect();
        // A fan pointing sideways runs down, one pointing up or down runs
        // across.
        let runs_down = direction.cos().abs() >= direction.sin().abs();
        offsets.sort_by(|a, b| {
            let (a, b) = if runs_down { (a.y, b.y) } else { (a.x, b.x) };
            a.total_cmp(&b)
        });
        for (id, offset) in ids.into_iter().zip(offsets) {
            let side = fanned_side(offset, node_size, satellite);
            placed.insert(id.clone(), (parent.clone(), offset, side));
        }
    }
    placed
}

/// The side of its node a fanned satellite `satellite` across sits on, at
/// `offset` from it: left or right where it is clear of the node across,
/// else above or below.
fn fanned_side(offset: Point<f32>, node_size: Size<Rems>, satellite: Rems) -> Side {
    if offset.x.abs() - satellite.0 / 2. >= node_size.width.0 / 2. {
        if offset.x < 0. {
            Side::Left
        } else {
            Side::Right
        }
    } else if offset.y < 0. {
        Side::Above
    } else {
        Side::Below
    }
}

/// The offsets of `many` satellites `satellite` across in a line along a
/// node's `side`, [`SATELLITE_GAP`] clear of it and of one another,
/// centred on the node: top to bottom, or left to right.
fn along(side: Side, many: usize, node_size: Size<Rems>, satellite: Rems) -> Vec<Point<f32>> {
    let out = SATELLITE_GAP + satellite.0 / 2.;
    let pitch = satellite.0 + SATELLITE_GAP;
    let first = -pitch * (count(many) - 1.) / 2.;
    (0..many)
        .map(|index| {
            let step = first + pitch * count(index);
            match side {
                Side::Left => point(-(node_size.width.0 / 2. + out), step),
                Side::Right => point(node_size.width.0 / 2. + out, step),
                Side::Above => point(step, -(node_size.height.0 / 2. + out)),
                Side::Below => point(step, node_size.height.0 / 2. + out),
            }
        })
        .collect()
}

/// The angle pointing from the mean of `neighbours` (or the middle, without
/// any) to `spot`.
fn away_from(spot: Spot, neighbours: &[Spot]) -> f32 {
    let from = if neighbours.is_empty() {
        MIDDLE
    } else {
        let sum = neighbours.iter().fold(point(0., 0.), |sum, each| {
            point(sum.x + each.x, sum.y + each.y)
        });
        let many = count(neighbours.len());
        point(sum.x / many, sum.y / many)
    };
    angle(spot.x - from.x, spot.y - from.y)
}

/// The angle of the vector (`dx`, `dy`), with y growing down; straight down
/// for no vector at all.
fn angle(dx: f32, dy: f32) -> f32 {
    if dx.hypot(dy) < f32::EPSILON {
        TAU / 4.
    } else {
        dy.atan2(dx)
    }
}

/// The angle between two satellites of one node: wide enough that two at
/// the closest they sit to a node, half its shorter side plus the gap out,
/// stay [`SATELLITE_GAP`] apart.
fn fan(node_size: Size<Rems>, satellite: Rems) -> f32 {
    let shorter = node_size.width.0.min(node_size.height.0);
    let closest = shorter / 2. + SATELLITE_GAP + satellite.0 / 2.;
    let apart = satellite.0 + SATELLITE_GAP;
    2. * (apart / (2. * closest)).min(1.).asin()
}

/// The offset at `angle` from a node's centre where a satellite clears the
/// node by [`SATELLITE_GAP`]: on the node's box grown by the gap and the
/// satellite's radius.
fn clear_of(node_size: Size<Rems>, satellite: Rems, angle: f32) -> Point<f32> {
    let reach = satellite.0 / 2. + SATELLITE_GAP;
    let half_width = node_size.width.0 / 2. + reach;
    let half_height = node_size.height.0 / 2. + reach;
    let (cos, sin) = (angle.cos(), angle.sin());
    let across = half_width / cos.abs().max(f32::EPSILON);
    let down = half_height / sin.abs().max(f32::EPSILON);
    let distance = across.min(down);
    point(cos * distance, sin * distance)
}

/// A count of things on screen as a float, far below where `f32` loses
/// whole numbers.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "counts of nodes on screen, far below 2^24"
)]
fn count(things: usize) -> f32 {
    things as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Edge, Node, Satellite};

    fn model(nodes: &[&'static str]) -> GraphModel<&'static str> {
        GraphModel {
            nodes: nodes.iter().map(|id| Node::new(*id, *id)).collect(),
            edges: Vec::new(),
            satellites: Vec::new(),
        }
    }

    fn compact() -> Size<Rems> {
        size(rems(11.25), rems(2.75))
    }

    #[test]
    fn radial_keeps_the_center_in_the_middle_and_the_rest_on_the_rim() {
        let graph = model(&["a", "hub", "b", "c"]);
        let placed = Placement::new(
            &graph,
            &Layout::Radial { center: "hub" },
            compact(),
            rems(1.875),
            &HashMap::new(),
        );
        assert_eq!(placed.spot(&"hub"), Some(MIDDLE));
        for id in ["a", "b", "c"] {
            let spot = placed.spot(&id).expect("placed");
            let (x, y) = (spot.x - 0.5, spot.y - 0.5);
            assert!(
                (x.hypot(y) - 0.5).abs() < 1e-5,
                "{id} at {spot:?} is off the rim"
            );
        }
        let a = placed.spot(&"a").expect("placed");
        assert!((a.x - 1.).abs() < 1e-5, "the first goes right: {a:?}");
    }

    #[test]
    fn a_fixed_layout_puts_a_node_it_leaves_out_in_the_middle() {
        let graph = model(&["a", "b"]);
        let spots = HashMap::from([("a", point(0.25, 0.5))]);
        let placed = Placement::new(
            &graph,
            &Layout::Fixed(spots),
            compact(),
            rems(1.875),
            &HashMap::new(),
        );
        assert_eq!(placed.spot(&"a"), Some(point(0.25, 0.5)));
        assert_eq!(placed.spot(&"b"), Some(MIDDLE));
    }

    /// Satellites of the middle node clear it and each other, on the side
    /// away from its edges, whatever their size.
    #[test]
    fn satellites_clear_their_parent_away_from_its_edges() {
        let mut graph = model(&["hub", "east"]);
        graph.edges.push(Edge::new("hub", "east", "link"));
        graph.satellites = vec![
            Satellite::new("phone", "hub", "phone"),
            Satellite::new("tablet", "hub", "tablet"),
            Satellite::new("lost", "nowhere", "lost"),
        ];
        let node = compact();
        for across in [rems(1.875), rems(3.)] {
            let placed = Placement::new(
                &graph,
                &Layout::Radial { center: "hub" },
                node,
                across,
                &HashMap::new(),
            );
            assert!(placed.locate(&Item::Satellite("lost")).is_none());
            let radius = across.0 / 2.;
            let offsets = ["phone", "tablet"].map(|id| {
                let (spot, offset) = placed.locate(&Item::Satellite(id)).expect("placed");
                assert_eq!(spot, MIDDLE, "{id} isn't on hub");
                assert!(offset.x < 0., "{id} faces hub's edge: {offset:?}");
                let clear_x = offset.x.abs() - radius >= node.width.0 / 2.;
                let clear_y = offset.y.abs() - radius >= node.height.0 / 2.;
                assert!(clear_x || clear_y, "{id} overlaps hub: {offset:?}");
                offset
            });
            let apart = (offsets[0].x - offsets[1].x).hypot(offsets[0].y - offsets[1].y);
            assert!(
                apart >= across.0,
                "{across:?} satellites overlap: {apart} rems apart"
            );
        }
    }

    /// Satellites go on the side their owner picks, clear of their node,
    /// wherever the layout puts it.
    #[test]
    fn satellites_go_on_the_side_their_owner_picks() {
        let mut graph = model(&["hub", "east"]);
        let row = ["a", "b", "c", "d", "e", "f"];
        graph.satellites = vec![
            Satellite::new("phone", "east", "phone"),
            Satellite::new("tablet", "east", "tablet"),
        ];
        graph
            .satellites
            .extend(row.map(|id| Satellite::new(id, "hub", id)));
        let node = compact();
        let half = 1.875 / 2.;
        let sides = HashMap::from([("hub", Side::Below), ("east", Side::Left)]);
        let placed = Placement::new(
            &graph,
            &Layout::Radial { center: "hub" },
            node,
            rems(1.875),
            &sides,
        );
        let offset = |id| placed.locate(&Item::Satellite(id)).expect("placed").1;
        assert!(
            offset("phone").y < offset("tablet").y,
            "the line reads in the model's order"
        );
        for id in ["phone", "tablet"] {
            assert!(
                offset(id).x + half <= -node.width.0 / 2.,
                "{id} isn't clear on its node's left: {:?}",
                offset(id)
            );
            assert_eq!(placed.side(&id), Some(Side::Left), "{id}'s label side");
        }
        // A row wider than its node still reads as below it.
        for id in row {
            assert!(
                offset(id).y - half >= node.height.0 / 2.,
                "{id} isn't clear below its node: {:?}",
                offset(id)
            );
            assert_eq!(placed.side(&id), Some(Side::Below), "{id}'s label side");
        }
    }
}
