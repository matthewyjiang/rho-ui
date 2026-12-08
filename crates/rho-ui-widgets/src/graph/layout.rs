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
    f32::consts::{FRAC_PI_3, PI, TAU},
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
    /// Each satellite of a node: the node, and the offset from it in rems.
    satellites: HashMap<Id, (Id, Point<f32>)>,
    node_size: Size<Rems>,
}

impl<Id: Clone + Eq + Hash> Placement<Id> {
    /// Places `model` by `layout`, with nodes of `node_size` and satellites
    /// `satellite` across, on `side` of their node if the owner picks one.
    pub(super) fn new(
        model: &GraphModel<Id>,
        layout: &Layout<Id>,
        node_size: Size<Rems>,
        satellite: Rems,
        side: Option<Side>,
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
        let satellites = satellites(model, &nodes, node_size, satellite, side);
        Self {
            nodes,
            satellites,
            node_size,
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
                let (parent, offset) = self.satellites.get(id)?;
                Some((self.spot(parent)?, *offset))
            }
            Item::Edge(a, b) => {
                let (a, b) = (self.spot(a)?, self.spot(b)?);
                let middle = point(f32::midpoint(a.x, b.x), f32::midpoint(a.y, b.y));
                Some((middle, point(0., 0.)))
            }
        }
    }

    /// Where the centre of node `id`'s connect handle is.
    pub(super) fn handle(&self, id: &Id) -> Option<(Spot, Point<f32>)> {
        let offset = self.node_size.width.0 / 2. - HANDLE_INSET.0;
        Some((self.spot(id)?, point(offset, 0.)))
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

/// Places each node's satellites, fanned out around one direction: toward
/// `side`, if the owner picks one. Otherwise a node
/// near the middle puts them on the side away from its edges, or below it
/// without any. A node further out turns them a sixth of a turn off the
/// way to the middle, which keeps them on the canvas and off the node's
/// edge to the middle.
fn satellites<Id: Clone + Eq + Hash>(
    model: &GraphModel<Id>,
    nodes: &[(Id, Spot)],
    node_size: Size<Rems>,
    satellite: Rems,
    side: Option<Side>,
) -> HashMap<Id, (Id, Point<f32>)> {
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
        let direction = if let Some(side) = side {
            side.angle()
        } else if near_middle {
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
        for (index, id) in ids.into_iter().enumerate() {
            let offset = clear_of(node_size, satellite, first + fan * count(index));
            placed.insert(id.clone(), (parent.clone(), offset));
        }
    }
    placed
}

impl Side {
    /// The angle pointing from a node to this side, with y growing down.
    fn angle(self) -> f32 {
        match self {
            Self::Right => 0.,
            Self::Below => TAU / 4.,
            Self::Left => PI,
            Self::Above => -TAU / 4.,
        }
    }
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
            None,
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
        let placed = Placement::new(&graph, &Layout::Fixed(spots), compact(), rems(1.875), None);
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
                None,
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
        graph.satellites = vec![
            Satellite::new("phone", "east", "phone"),
            Satellite::new("tablet", "east", "tablet"),
            Satellite::new("watch", "hub", "watch"),
        ];
        let node = compact();
        let placed = Placement::new(
            &graph,
            &Layout::Radial { center: "hub" },
            node,
            rems(1.875),
            Some(Side::Left),
        );
        for id in ["phone", "tablet", "watch"] {
            let (_, offset) = placed.locate(&Item::Satellite(id)).expect("placed");
            assert!(
                offset.x + 1.875 / 2. <= -node.width.0 / 2.,
                "{id} isn't clear on its node's left: {offset:?}"
            );
        }
    }
}
