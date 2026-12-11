//! The graph in a headless window, driven as a person drives it: clicks,
//! drags between elements with native hit testing, and keys.
#![expect(
    clippy::disallowed_methods,
    reason = "tests size the window and place the pointer in pixels"
)]

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    base::Root, div, point, prelude::*, px, rems, size, test::TestWindowExt as _, Bounds, Context,
    ElementId, Entity, InputEvent as _, Pixels, Point, TestAppContext, Window, WindowBounds,
    WindowHandle, WindowOptions,
};
use rho_ui_widgets::graph::{
    ConnectRole, ConnectTarget, Edge, Emphasis, Graph, GraphModel, GraphState, ItemState, Layout,
    Node, Satellite, Selection, Spotlight, Verdict,
};

type Id = &'static str;

/// Each connect the graph asked for: from where, to what.
type Connects = Rc<RefCell<Vec<(Id, ConnectTarget<Id>)>>>;

/// Why `vps` refuses every connect.
const REFUSED: &str = "vps takes no connects";

/// A view showing one graph, which keeps the selection it is asked for and
/// records what it was asked.
struct Fixture {
    graph: Entity<GraphState<Id>>,
    layout: Layout<Id>,
    selected: Option<Selection<Id>>,
    spotlight: Option<Spotlight<Id>>,
    connects: Connects,
    /// Each node's state as last drawn.
    drawn: Rc<RefCell<Vec<(Id, ItemState)>>>,
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let connects = Rc::clone(&self.connects);
        let drawn = Rc::clone(&self.drawn);
        drawn.borrow_mut().clear();
        Graph::new(&self.graph, self.layout.clone())
            .node_size(size(rems(11.25), rems(2.75)))
            .selected(self.selected.clone())
            .spotlight(self.spotlight.clone())
            .render_node(move |id, state, _, _| {
                drawn.borrow_mut().push((*id, state));
                div().size_full().child(*id).into_any_element()
            })
            .render_chip(|edge, _, _, _| div().p_1().child(edge.label.clone()).into_any_element())
            .on_select(cx.listener(|fixture, selection: &Selection<Id>, _, cx| {
                fixture.selected = Some(selection.clone());
                cx.notify();
            }))
            .can_connect(|_, to, _| {
                if *to == "vps" {
                    Verdict::Refuse(REFUSED.into())
                } else {
                    Verdict::Allow
                }
            })
            .on_connect(move |from, target, _, _| {
                connects.borrow_mut().push((*from, target.clone()));
            })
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
        rho_ui_widgets::init(cx);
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
            |window, cx| {
                let graph = cx.new(|cx| GraphState::new(model, window, cx));
                cx.new(|_| Fixture {
                    graph,
                    layout: Layout::Radial { center: "hub" },
                    selected: None,
                    spotlight: None,
                    connects: Rc::default(),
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

/// Presses the left button at `at`, with no button up yet.
fn mouse_down(window: &mut Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let down = gpui_kit::MouseDownEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: gpui_kit::Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    window.dispatch_event(down.to_platform_input(), cx);
}

/// Moves the pointer to `at` with the left button held.
fn mouse_drag(window: &mut Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let to = gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: Some(gpui_kit::MouseButton::Left),
        modifiers: gpui_kit::Modifiers::default(),
    };
    window.dispatch_event(to.to_platform_input(), cx);
}

/// Lets the left button go at `at`.
fn mouse_up(window: &mut Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
    let up = gpui_kit::MouseUpEvent {
        button: gpui_kit::MouseButton::Left,
        position: at,
        modifiers: gpui_kit::Modifiers::default(),
        click_count: 1,
    };
    window.dispatch_event(up.to_platform_input(), cx);
}

fn announcement(cx: &mut TestAppContext, fixture: &Entity<Fixture>) -> String {
    cx.read(|cx| {
        let graph = fixture.read(cx).graph.clone();
        graph.read(cx).announcement().to_string()
    })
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

/// A spotlight lights the items on its path and fades every other, and
/// says which each is to assistive technology; without one, every item is
/// plain again.
#[gpui_kit::test]
fn a_spotlight_lights_its_path_and_fades_the_rest(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let lit = [
        Selection::Node("phone"),
        Selection::Node("hub"),
        Selection::Edge("hub", "mac"),
        Selection::Node("mac"),
    ];
    let spotlight = Spotlight {
        lit: lit.into_iter().collect(),
        lit_description: "on the path".into(),
        faded_description: "off the path".into(),
    };
    for (spotlight, lit, faded) in [
        (Some(spotlight), Emphasis::Lit, Emphasis::Faded),
        (None, Emphasis::Plain, Emphasis::Plain),
    ] {
        let words = spotlight.as_ref().map(|spotlight| {
            (
                spotlight.lit_description.clone(),
                spotlight.faded_description.clone(),
            )
        });
        cx.update(|cx| {
            fixture.update(cx, |fixture, cx| {
                fixture.spotlight = spotlight;
                cx.notify();
            });
        });
        let described = on_window(cx, window, |window, _| {
            [node("hub"), edge("hub", "mac"), node("vps")]
                .map(|id| window.find(id).description().map(str::to_owned))
        });
        let (on, off) = words.map_or((None, None), |(on, off)| {
            (Some(on.to_string()), Some(off.to_string()))
        });
        assert_eq!(described, [on.clone(), on, off]);
        let drawn = cx.read(|cx| fixture.read(cx).drawn.borrow().clone());
        for (id, state) in drawn {
            let want = if ["hub", "mac", "phone"].contains(&id) {
                lit
            } else {
                faded
            };
            assert_eq!(state.emphasis, want, "{id}");
        }
    }
}

/// A drag from one node onto another connects them when the owner allows
/// it, and says why not, without connecting, when it doesn't. Off every
/// node it connects to the empty canvas where it was dropped.
#[gpui_kit::test]
fn a_drag_connects_where_the_owner_allows(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));

    on_window(cx, window, |window, cx| {
        window.drag_to(node("hub"), node("lab"), cx);
    });
    assert_eq!(*connects.borrow(), [("hub", ConnectTarget::Node("lab"))]);

    on_window(cx, window, |window, cx| {
        window.drag_to(node("hub"), node("vps"), cx);
    });
    assert_eq!(connects.borrow().len(), 1, "a refused drop connected");
    assert_eq!(announcement(cx, &fixture), REFUSED);

    let empty = point(px(40.), px(500.));
    on_window(cx, window, |window, cx| {
        let from = window.find(node("mac")).bounds().center();
        window.drag(from, empty, cx);
    });
    assert_eq!(connects.borrow()[1], ("mac", ConnectTarget::Empty(empty)));
}

/// While a drag is under way, every other node shows whether it would take
/// the drop, so a refused one can say why before the drop.
#[gpui_kit::test]
fn a_drag_shows_each_node_whether_it_takes_the_drop(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    on_window(cx, window, |window, cx| {
        let from = window.find(node("hub")).bounds().center();
        mouse_down(window, from, cx);
        mouse_drag(window, from + point(px(40.), px(40.)), cx);
        window.render_frame(cx);
    });
    let drawn = cx.read(|cx| fixture.read(cx).drawn.borrow().clone());
    let role = |id: Id| {
        drawn
            .iter()
            .find(|(drawn, _)| *drawn == id)
            .and_then(|(_, state)| state.connect.clone())
    };
    assert_eq!(role("hub"), Some(ConnectRole::Source));
    assert_eq!(role("lab"), Some(ConnectRole::Target(Verdict::Allow)));
    assert_eq!(
        role("vps"),
        Some(ConnectRole::Target(Verdict::Refuse(REFUSED.into())))
    );
    assert_eq!(role("phone"), None, "a satellite takes no connect");
}

/// Tab reaches the graph in one stop; arrows move between items by where
/// they are; `c` starts a connect, arrows pick its target and Enter
/// connects, refused targets say why, and Escape cancels.
#[gpui_kit::test]
fn the_keyboard_selects_and_connects(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));
    let focused = |cx: &mut TestAppContext, id: Id| {
        on_window(cx, window, |window, _| window.find(node(id)).focused())
    };

    on_window(cx, window, |window, cx| window.press("tab", cx));
    assert_eq!(
        focused(cx, "hub"),
        Some(true),
        "Tab lands on the first node"
    );

    // Right of hub is its edge's chip, then mac, the first on the ring;
    // vps is next on the ring, below.
    on_window(cx, window, |window, cx| window.press("right", cx));
    let chip = on_window(cx, window, |window, _| {
        window.find(edge("hub", "mac")).focused()
    });
    assert_eq!(chip, Some(true), "arrows reach an edge's chip");
    on_window(cx, window, |window, cx| window.press("right", cx));
    assert_eq!(focused(cx, "mac"), Some(true));
    on_window(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(
        cx.read(|cx| fixture.read(cx).selected.clone()),
        Some(Selection::Node("mac"))
    );

    on_window(cx, window, |window, cx| window.press("c", cx));
    assert!(
        announcement(cx, &fixture).contains("mac"),
        "a keyboard connect doesn't say where it starts"
    );
    on_window(cx, window, |window, cx| window.press("left", cx));
    assert_eq!(
        focused(cx, "hub"),
        Some(true),
        "a connect moves between nodes"
    );
    on_window(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(*connects.borrow(), [("mac", ConnectTarget::Node("hub"))]);

    on_window(cx, window, |window, cx| {
        window.press("c", cx);
        window.press("down", cx);
    });
    assert_eq!(focused(cx, "vps"), Some(true));
    on_window(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(connects.borrow().len(), 1, "a refused target connected");
    assert_eq!(announcement(cx, &fixture), REFUSED);

    on_window(cx, window, |window, cx| {
        window.press("c", cx);
        window.press("escape", cx);
        window.press("enter", cx);
    });
    assert_eq!(connects.borrow().len(), 1, "a cancelled connect connected");
    assert_eq!(
        cx.read(|cx| fixture.read(cx).selected.clone()),
        Some(Selection::Node("vps")),
        "after Escape, Enter selects again"
    );
}

/// A click while a keyboard connect waits for its target is a click: it
/// cancels the connect and selects, so a connect can't finish by accident.
#[gpui_kit::test]
fn a_click_during_a_keyboard_connect_selects(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));
    on_window(cx, window, |window, cx| {
        window.press("tab", cx);
        window.press("c", cx);
        window.click(node("lab"), cx);
    });
    assert!(connects.borrow().is_empty(), "the click connected");
    assert_eq!(
        cx.read(|cx| fixture.read(cx).selected.clone()),
        Some(Selection::Node("lab"))
    );
    assert_ne!(announcement(cx, &fixture), "", "the cancel isn't announced");
}

/// A drag let go outside the graph ends its connect: no node is left
/// showing a part in it.
#[gpui_kit::test]
fn a_drag_let_go_outside_the_graph_ends_its_connect(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));
    on_window(cx, window, |window, cx| {
        let from = window.find(node("hub")).bounds().center();
        window.drag(from, point(px(900.), px(900.)), cx);
        window.render_frame(cx);
    });
    let drawn = cx.read(|cx| fixture.read(cx).drawn.borrow().clone());
    assert!(
        drawn.iter().all(|(_, state)| state.connect.is_none()),
        "a connect outlived its drag: {drawn:?}"
    );
    assert!(connects.borrow().is_empty(), "a drop outside connected");
}

/// A drag whose node goes from the model before its drop connects
/// nothing.
#[gpui_kit::test]
fn a_drag_from_a_node_that_went_connects_nothing(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));
    let lab = on_window(cx, window, |window, cx| {
        let from = window.find(node("hub")).bounds().center();
        mouse_down(window, from, cx);
        mouse_drag(window, from + point(px(40.), px(40.)), cx);
        window.find(node("lab")).bounds().center()
    });
    cx.update(|cx| {
        let graph = fixture.read(cx).graph.clone();
        graph.update(cx, |graph, cx| {
            let mut model = mesh();
            model.nodes.retain(|node| node.id != "hub");
            graph.set_model(model, cx);
        });
    });
    on_window(cx, window, |window, cx| {
        mouse_drag(window, lab, cx);
        mouse_up(window, lab, cx);
    });
    assert!(connects.borrow().is_empty(), "a gone node connected");
}

/// After a click on empty canvas, which focuses the graph but no item, an
/// arrow key reaches the graph's Tab stop.
#[gpui_kit::test]
fn an_arrow_after_a_click_on_empty_canvas_focuses_an_item(cx: &mut TestAppContext) {
    let (window, _) = open(cx, mesh());
    on_window(cx, window, |window, cx| {
        let empty = point(px(40.), px(500.));
        mouse_down(window, empty, cx);
        mouse_up(window, empty, cx);
        window.render_frame(cx);
        window.press("right", cx);
    });
    let hub = on_window(cx, window, |window, _| window.find(node("hub")).focused());
    assert_eq!(hub, Some(true));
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
