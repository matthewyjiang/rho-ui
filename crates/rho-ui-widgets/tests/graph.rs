//! The graph in a headless window, clicked as a person clicks it.
#![expect(
    clippy::disallowed_methods,
    reason = "tests size the window and place the pointer in pixels"
)]

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    base::Root, div, point, prelude::*, px, rems, size, test::TestWindowExt as _, Bounds, Context,
    ElementId, Entity, Pixels, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
};
use rho_ui_widgets::graph::{
    Edge, Graph, GraphModel, GraphState, ItemState, Layout, Node, Satellite, Selection,
};

type Id = &'static str;

/// A view showing one graph, which keeps the selection it is asked for.
struct Fixture {
    graph: Entity<GraphState<Id>>,
    layout: Layout<Id>,
    selected: Option<Selection<Id>>,
    /// Each node's state as last drawn.
    drawn: Rc<RefCell<Vec<(Id, ItemState)>>>,
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let drawn = Rc::clone(&self.drawn);
        drawn.borrow_mut().clear();
        Graph::new(&self.graph, self.layout.clone())
            .node_size(size(rems(11.25), rems(2.75)))
            .selected(self.selected.clone())
            .render_node(move |id, state, _, _| {
                drawn.borrow_mut().push((*id, state));
                div().size_full().child(*id).into_any_element()
            })
            .render_chip(|edge, _, _, _| div().p_1().child(edge.label.clone()).into_any_element())
            .on_select(cx.listener(|fixture, selection: &Selection<Id>, _, cx| {
                fixture.selected = Some(selection.clone());
                cx.notify();
            }))
    }
}

/// `hub` in the middle linked to `mac`, with `phone` on `hub`, and `vps`
/// and `lab` on their own.
fn mesh() -> GraphModel<Id> {
    GraphModel {
        nodes: ["hub", "mac", "vps", "lab"]
            .map(|id| Node::new(id, id))
            .into(),
        edges: vec![Edge::new("hub", "mac", "hub to mac").dashed()],
        satellites: vec![Satellite::new("phone", "hub", "phone")],
    }
}

/// Opens `model` at 784 by 560 pixels with the layout centred on `hub`.
fn open(cx: &mut TestAppContext, model: GraphModel<Id>) -> (WindowHandle<Root>, Entity<Fixture>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(784.), px(560.)),
        };
        let (window, fixture) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| {
                let graph = cx.new(|cx| GraphState::new(model, cx));
                cx.new(|_| Fixture {
                    graph,
                    layout: Layout::Radial { center: "hub" },
                    selected: None,
                    drawn: Rc::default(),
                })
            },
        )
        .expect("open the window");
        (window.downcast::<Root>().expect("a Kit root"), fixture)
    })
}

fn node(id: Id) -> ElementId {
    Selection::Node(id).element_id()
}

fn edge(a: Id, b: Id) -> ElementId {
    Selection::Edge(a, b).element_id()
}

/// Runs `f` on the window, after a frame.
fn on_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .expect("the window is open")
}

#[gpui_kit::test]
fn a_click_selects_a_node_a_satellite_or_an_edge(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    for (target, selection) in [
        (node("mac"), Selection::Node("mac")),
        (node("phone"), Selection::Node("phone")),
        (edge("hub", "mac"), Selection::Edge("hub", "mac")),
    ] {
        let shown = on_window(cx, window, |window, cx| {
            window.click(target.clone(), cx);
            window.render_frame(cx);
            window.find(target.clone()).selected()
        });
        assert_eq!(shown, Some(true), "{target:?} doesn't show selected");
        let selected = cx.read(|cx| fixture.read(cx).selected.clone());
        assert_eq!(selected, Some(selection));
    }
    let drawn = cx.read(|cx| fixture.read(cx).drawn.borrow().clone());
    assert!(
        drawn.iter().all(|(_, state)| !state.selected),
        "a node stays selected after its edge was: {drawn:?}"
    );
}

/// Ten nodes, with satellites on the middle one and on two on the rim,
/// keep apart and inside the canvas.
#[gpui_kit::test]
fn ten_nodes_keep_apart_inside_the_canvas(cx: &mut TestAppContext) {
    let ids: [Id; 10] = ["hub", "n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8", "n9"];
    let model = GraphModel {
        nodes: ids.map(|id| Node::new(id, id)).into(),
        edges: ids[1..]
            .iter()
            .map(|id| Edge::new("hub", *id, *id))
            .collect(),
        satellites: vec![
            Satellite::new("phone", "hub", "phone"),
            Satellite::new("tablet", "hub", "tablet"),
            Satellite::new("watch", "n1", "watch"),
            Satellite::new("pad", "n5", "pad"),
        ],
    };
    let (window, _) = open(cx, model);
    let boxes: Vec<(Id, Bounds<Pixels>)> = on_window(cx, window, |window, _| {
        ids.iter()
            .chain(&["phone", "tablet", "watch", "pad"])
            .map(|id| (*id, window.find(node(id)).bounds()))
            .collect()
    });
    let canvas = Bounds {
        origin: point(px(0.), px(0.)),
        size: size(px(784.), px(560.)),
    };
    for (i, (a, first)) in boxes.iter().enumerate() {
        assert!(
            first.origin.x >= canvas.left()
                && first.origin.y >= canvas.top()
                && first.right() <= canvas.right()
                && first.bottom() <= canvas.bottom(),
            "{a} at {first:?} leaves the canvas"
        );
        for (b, second) in &boxes[i + 1..] {
            assert!(
                !first.intersects(second),
                "{a} at {first:?} overlaps {b} at {second:?}"
            );
        }
    }
}
