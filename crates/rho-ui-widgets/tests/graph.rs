//! The graph in a headless window, driven as a person drives it: clicks,
//! drags between elements with native hit testing, and keys.
#![expect(
    clippy::disallowed_methods,
    reason = "tests size the window and place the pointer in pixels"
)]

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    base::Root, div, point, prelude::*, px, rems, size, test::TestWindowExt as _, Bounds, Context,
    ElementId, Entity, InputEvent as _, Pixels, Point, Size, TestAppContext, Window, WindowBounds,
    WindowHandle, WindowOptions,
};
use rho_ui_widgets::graph::{
    Canvas, ConnectRole, Edge, Emphasis, Graph, GraphModel, GraphState, ItemState, Layout, Node,
    Satellite, Selection, Spotlight, Verdict, MOST_ZOOM,
};

type Id = &'static str;

/// Each connect the graph asked for: from where, to where.
type Connects = Rc<RefCell<Vec<(Id, Id)>>>;

/// Each move the graph told of: the node, and how far it went in rems.
type Moves = Rc<RefCell<Vec<(Id, Point<f32>)>>>;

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
    moves: Moves,
    canvas: Canvas,
    /// Each node's state as last drawn.
    drawn: Rc<RefCell<Vec<(Id, ItemState)>>>,
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let (connects, moves) = (Rc::clone(&self.connects), Rc::clone(&self.moves));
        let drawn = Rc::clone(&self.drawn);
        drawn.borrow_mut().clear();
        Graph::new(&self.graph, self.layout.clone(), self.canvas)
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
            .on_connect(move |from, to, _, _| {
                connects.borrow_mut().push((*from, *to));
            })
            .on_move(move |id, by, _| moves.borrow_mut().push((*id, by)))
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

/// A canvas as big as the window, 784 by 560 pixels, its world too.
const CANVAS: Canvas = Canvas {
    origin: Point { x: 0., y: 0. },
    world: Size {
        width: rems(49.),
        height: rems(35.),
    },
    view: Size {
        width: rems(49.),
        height: rems(35.),
    },
};

/// Opens `model` at 784 by 560 pixels on [`CANVAS`], with the layout
/// centred on `hub`.
fn open(cx: &mut TestAppContext, model: GraphModel<Id>) -> (WindowHandle<Root>, Entity<Fixture>) {
    let opening = cx.update(|cx| {
        gpui_kit::init(cx);
        rho_ui_widgets::init(cx);
        let bounds = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(784.), px(560.)),
        };
        gpui_kit::open_window(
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
                    moves: Rc::default(),
                    canvas: CANVAS,
                    drawn: Rc::default(),
                })
            },
        )
    });
    let (window, fixture) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open the window");
    (window.downcast::<Root>().expect("a Kit root"), fixture)
}

fn node(id: Id) -> ElementId {
    Selection::Node(id).element_id()
}

/// Node `id`'s connect handle.
fn handle(id: Id) -> ElementId {
    Selection::handle_element_id(id)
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

/// A drag from one node's handle onto another node connects them when the
/// owner allows it, and says why not, without connecting, when it doesn't.
/// Off every node it connects nothing.
#[gpui_kit::test]
fn a_drag_connects_where_the_owner_allows(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let connects = cx.read(|cx| Rc::clone(&fixture.read(cx).connects));

    on_window(cx, window, |window, cx| {
        window.drag_to(handle("hub"), node("lab"), cx);
    });
    assert_eq!(*connects.borrow(), [("hub", "lab")]);

    on_window(cx, window, |window, cx| {
        window.drag_to(handle("hub"), node("vps"), cx);
    });
    assert_eq!(connects.borrow().len(), 1, "a refused drop connected");
    assert_eq!(announcement(cx, &fixture), REFUSED);

    let empty = point(px(40.), px(500.));
    on_window(cx, window, |window, cx| {
        let from = window.find(handle("mac")).bounds().center();
        window.drag(from, empty, cx);
    });
    assert_eq!(
        connects.borrow().len(),
        1,
        "a drop on empty canvas connected"
    );
}

/// A drag on a node's body moves it and its satellite with the pointer,
/// and connects nothing; let go, the owner learns how far it went in the
/// world's rems, which at a zoom under 100% is further than the pointer
/// went. A press that wanders a few pixels is a click: it moves nothing.
#[gpui_kit::test]
fn a_drag_on_a_node_moves_it_and_its_satellites(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let (connects, moves) = cx.read(|cx| {
        let fixture = fixture.read(cx);
        (Rc::clone(&fixture.connects), Rc::clone(&fixture.moves))
    });
    // Past GPUI's 2-pixel drag threshold, short of a move.
    on_window(cx, window, |window, cx| {
        let from = window.find(node("hub")).bounds().center() - point(px(40.), px(0.));
        // The first step starts the drag, the second moves it: 3.5 pixels
        // from the press in all.
        mouse_down(window, from, cx);
        mouse_drag(window, from + point(px(2.5), px(0.)), cx);
        mouse_drag(window, from + point(px(3.5), px(0.)), cx);
        mouse_up(window, from + point(px(3.5), px(0.)), cx);
    });
    on_window(cx, window, |_, _| {});
    assert!(moves.borrow().is_empty(), "a wandering click moved");
    let zoom = zoom(cx, &fixture);
    assert!(zoom < 1., "fitted at {zoom}");
    let by = point(px(60.), px(30.));
    let boxes = |window: &mut Window| {
        [node("hub"), node("phone")].map(|id| window.find(id).bounds().center())
    };
    let (before, during) = on_window(cx, window, |window, cx| {
        let before = boxes(window);
        // Left of the middle, clear of the handle on the right edge.
        let from = before[0] - point(px(40.), px(0.));
        mouse_down(window, from, cx);
        mouse_drag(window, from + point(px(30.), px(15.)), cx);
        mouse_drag(window, from + by, cx);
        window.render_frame(cx);
        let during = boxes(window);
        mouse_up(window, from + by, cx);
        (before, during)
    });
    let after = on_window(cx, window, |window, _| boxes(window));
    for (was, now) in before.iter().zip(&during) {
        assert!(close(*now, *was + by), "at {now:?}, was at {was:?}");
    }
    assert!(connects.borrow().is_empty(), "a move connected");
    let moves = moves.borrow().clone();
    let [(id, went)] = moves[..] else {
        panic!("moves: {moves:?}");
    };
    assert_eq!(id, "hub");
    let rem = 16. * zoom;
    assert!(
        (went.x - 60. / rem).abs() < 0.01 && (went.y - 30. / rem).abs() < 0.01,
        "went {went:?} at {zoom}"
    );
    // This owner keeps no place, so hub goes back to its spot.
    assert_eq!(after, before);
}

/// A move that ends in a fitted view holds the view as its last step
/// showed it, though the world grew during the move, and grows again once
/// the owner keeps the node where it went.
#[gpui_kit::test]
fn a_move_holds_the_view_it_ends_in(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let from = on_window(cx, window, |window, cx| {
        let from = window.find(node("hub")).bounds().center() - point(px(40.), px(0.));
        mouse_down(window, from, cx);
        mouse_drag(window, from + point(px(20.), px(0.)), cx);
        from
    });
    let fitted = zoom(cx, &fixture);
    cx.update(|cx| {
        fixture.update(cx, |fixture, cx| {
            fixture.canvas.world.width = fixture.canvas.world.width * 2.;
            cx.notify();
        });
    });
    let to = from + point(px(30.), px(0.));
    on_window(cx, window, |window, cx| mouse_drag(window, to, cx));
    let grown = zoom(cx, &fixture);
    assert!(grown < fitted, "{grown} at {fitted}");
    on_window(cx, window, |window, cx| mouse_up(window, to, cx));
    on_window(cx, window, |_, _| {});
    assert_eq!(zoom(cx, &fixture), grown);
    // The owner keeps the node where it went, and the world grows again:
    // the view holds, where a fit would shrink it.
    cx.update(|cx| {
        fixture.update(cx, |fixture, cx| {
            fixture.canvas.world.width = fixture.canvas.world.width * 2.;
            cx.notify();
        });
    });
    on_window(cx, window, |_, _| {});
    assert_eq!(zoom(cx, &fixture), grown);
}

/// Escape during a drag, from a node's handle or its body, cancels it and
/// says so, with focus anywhere before the press: nothing connects, nothing
/// moves, and the view still fits.
#[gpui_kit::test]
fn escape_cancels_a_drag_from_a_handle_or_a_body(cx: &mut TestAppContext) {
    for from_handle in [true, false] {
        let (window, fixture) = open(cx, mesh());
        let (connects, moves) = cx.read(|cx| {
            let fixture = fixture.read(cx);
            (Rc::clone(&fixture.connects), Rc::clone(&fixture.moves))
        });
        let fitted = zoom(cx, &fixture);
        let lab = on_window(cx, window, |window, cx| {
            let from = if from_handle {
                window.find(handle("hub")).bounds().center()
            } else {
                window.find(node("hub")).bounds().center() - point(px(40.), px(0.))
            };
            let lab = window.find(node("lab")).bounds().center();
            mouse_down(window, from, cx);
            mouse_drag(window, from + point(px(20.), px(20.)), cx);
            mouse_drag(window, lab, cx);
            window.press("escape", cx);
            mouse_up(window, lab, cx);
            lab
        });
        on_window(cx, window, |window, _| {
            assert!(window.find(node("lab")).bounds().contains(&lab));
        });
        assert!(
            connects.borrow().is_empty(),
            "a cancelled connect connected"
        );
        assert!(moves.borrow().is_empty(), "a cancelled move moved");
        assert_eq!(announcement(cx, &fixture), "Cancelled");
        assert_eq!(zoom(cx, &fixture), fitted);
    }
}

/// While a drag is under way, every other node shows whether it would take
/// the drop, so a refused one can say why before the drop.
#[gpui_kit::test]
fn a_drag_shows_each_node_whether_it_takes_the_drop(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    on_window(cx, window, |window, cx| {
        let from = window.find(handle("hub")).bounds().center();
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
    assert_eq!(*connects.borrow(), [("mac", "hub")]);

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
        let from = window.find(handle("hub")).bounds().center();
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
/// nothing, from its handle, and moves nothing, from its body.
#[gpui_kit::test]
fn a_drag_from_a_node_that_went_connects_or_moves_nothing(cx: &mut TestAppContext) {
    for from_handle in [true, false] {
        let (window, fixture) = open(cx, mesh());
        let (connects, moves) = cx.read(|cx| {
            let fixture = fixture.read(cx);
            (Rc::clone(&fixture.connects), Rc::clone(&fixture.moves))
        });
        let lab = on_window(cx, window, |window, cx| {
            let from = if from_handle {
                window.find(handle("hub")).bounds().center()
            } else {
                window.find(node("hub")).bounds().center() - point(px(40.), px(0.))
            };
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
        // A frame, for the drag's release to run.
        on_window(cx, window, |_, _| {});
        assert!(connects.borrow().is_empty(), "a gone node connected");
        assert!(moves.borrow().is_empty(), "a gone node moved");
    }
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

/// The canvas's zoom now.
fn zoom(cx: &mut TestAppContext, fixture: &Entity<Fixture>) -> f32 {
    cx.read(|cx| {
        let fixture = fixture.read(cx);
        fixture.graph.read(cx).view(fixture.canvas).zoom()
    })
}

/// A wheel turned `by` pixels at `at`, with `modifiers` held.
fn wheel(
    window: &mut Window,
    at: Point<Pixels>,
    by: f32,
    modifiers: gpui_kit::Modifiers,
    cx: &mut gpui_kit::App,
) {
    let to = gpui_kit::MouseMoveEvent {
        position: at,
        pressed_button: None,
        modifiers,
    };
    window.dispatch_event(to.to_platform_input(), cx);
    let scroll = gpui_kit::ScrollEvent {
        position: at,
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(by))),
        modifiers,
        ..Default::default()
    };
    window.dispatch_event(scroll.to_platform_input(), cx);
}

fn close(a: Point<Pixels>, b: Point<Pixels>) -> bool {
    (a.x - b.x).abs() <= px(1.) && (a.y - b.y).abs() <= px(1.)
}

/// A drag on a canvas's empty space moves everything with it, but a press
/// on an item that wanders a few pixels clicks it. Ctrl+wheel (Cmd on
/// macOS) zooms about the pointer, the node under it staying put as it
/// grows, even through several turns in one frame; a plain wheel doesn't
/// zoom. A pinch zooms over a node too.
#[gpui_kit::test]
fn a_canvas_pans_by_its_empty_space_and_zooms_about_the_pointer(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let hub = |window: &mut Window| window.find(node("hub")).bounds();
    let before = on_window(cx, window, |window, _| hub(window));
    let by = point(px(60.), px(40.));
    let after = on_window(cx, window, |window, cx| {
        let empty = point(px(20.), px(20.));
        window.drag(empty, empty + by, cx);
        window.render_frame(cx);
        hub(window)
    });
    assert!(
        close(after.center(), before.center() + by),
        "hub at {after:?}, was at {before:?}"
    );
    assert_eq!(cx.read(|cx| fixture.read(cx).selected.clone()), None);

    let moved = on_window(cx, window, |window, cx| {
        let phone = window.find(node("phone")).bounds().center();
        mouse_down(window, phone, cx);
        for by in [3., 6.] {
            mouse_drag(window, phone + point(px(by), px(0.)), cx);
        }
        mouse_up(window, phone + point(px(6.), px(0.)), cx);
        window.render_frame(cx);
        hub(window)
    });
    assert_eq!(moved, after, "a press on phone panned");
    let selected = cx.read(|cx| fixture.read(cx).selected.clone());
    assert_eq!(selected, Some(Selection::Node("phone")));

    let was = zoom(cx, &fixture);
    let zoomed = on_window(cx, window, |window, cx| {
        let secondary = gpui_kit::Modifiers::secondary_key(cx);
        wheel(window, after.center(), 45., secondary, cx);
        wheel(window, after.center(), 45., secondary, cx);
        window.render_frame(cx);
        hub(window)
    });
    let grew = zoom(cx, &fixture) / was;
    assert!((grew - 1.5625).abs() < 0.01, "zoomed by {grew}");
    assert!(
        close(zoomed.center(), after.center()),
        "hub at {zoomed:?} left the pointer at {after:?}"
    );
    assert!((zoomed.size.width / after.size.width - grew).abs() < 0.01);

    let now = zoom(cx, &fixture);
    on_window(cx, window, |window, cx| {
        wheel(
            window,
            after.center(),
            45.,
            gpui_kit::Modifiers::default(),
            cx,
        );
    });
    assert_eq!(zoom(cx, &fixture), now, "a plain wheel doesn't zoom");

    // A pinch over a node, just after a key, zooms too.
    on_window(cx, window, |window, cx| window.press("-", cx));
    let was = zoom(cx, &fixture);
    on_window(cx, window, |window, cx| {
        let pinch = gpui_kit::PinchEvent {
            position: hub(window).center(),
            delta: 0.25,
            ..Default::default()
        };
        window.dispatch_event(pinch.to_platform_input(), cx);
    });
    let grew = zoom(cx, &fixture) / was;
    assert!(
        (grew - 1.25).abs() < 0.01,
        "a pinch over hub zoomed by {grew}"
    );
}

/// Fit shows every node inside the canvas, clear of the zoom controls, at
/// most at 100%; a press on the controls is theirs alone, even over a node.
#[gpui_kit::test]
fn fit_shows_every_node_clear_of_the_controls(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    // vps panned under Fit, then Fit pressed.
    on_window(cx, window, |window, cx| {
        let fit = window.find("graph-fit").bounds().center();
        let vps = window.find(node("vps")).bounds().center();
        let empty = point(px(20.), px(20.));
        window.drag(empty, empty + (fit - vps), cx);
        window.render_frame(cx);
        window.click("graph-fit", cx);
        window.render_frame(cx);
    });
    assert_eq!(
        cx.read(|cx| fixture.read(cx).selected.clone()),
        None,
        "the press selected the node under it"
    );
    assert!(zoom(cx, &fixture) <= 1.);
    let (controls, boxes) = on_window(cx, window, |window, _| {
        let boxes: Vec<_> = ["hub", "mac", "vps", "lab", "phone"]
            .map(|id| (id, window.find(node(id)).bounds()))
            .into();
        (window.find("graph-controls").bounds(), boxes)
    });
    for (id, bounds) in boxes {
        assert!(
            bounds.left() >= px(0.)
                && bounds.top() >= px(0.)
                && bounds.right() <= px(784.)
                && bounds.bottom() <= controls.top(),
            "{id} at {bounds:?} isn't clear above the controls at {controls:?}"
        );
    }
}

/// `=` and `-` zoom a step in and out, as far as the most zoom; an arrow
/// to a node out of sight pans it into sight above the controls, zoomed
/// in or out, as a zoom that would take the focused node out of sight
/// does; `0` fits again.
#[gpui_kit::test]
fn keys_zoom_and_an_arrow_pans_to_what_it_reaches(cx: &mut TestAppContext) {
    let (window, fixture) = open(cx, mesh());
    let fitted = zoom(cx, &fixture);
    on_window(cx, window, |window, cx| {
        window.click(node("hub"), cx);
        window.press("=", cx);
    });
    let stepped = zoom(cx, &fixture);
    assert!(
        (stepped / fitted - 1.25).abs() < 0.01,
        "{fitted} to {stepped}"
    );
    on_window(cx, window, |window, cx| window.press("-", cx));
    assert!((zoom(cx, &fixture) - fitted).abs() < 0.01);

    on_window(cx, window, |window, cx| {
        for _ in 0..6 {
            window.press("=", cx);
        }
    });
    assert!((zoom(cx, &fixture) - MOST_ZOOM).abs() < 1e-4);
    // Right of hub: the chip of its edge to mac, then mac.
    let (mac, controls) = on_window(cx, window, |window, cx| {
        window.press("right", cx);
        window.press("right", cx);
        window.render_frame(cx);
        (
            window.find(node("mac")),
            window.find("graph-controls").bounds(),
        )
    });
    assert_eq!(mac.focused(), Some(true));
    let mac = mac.bounds();
    assert!(
        mac.left() >= px(0.) && mac.right() <= px(784.) && mac.bottom() <= controls.top(),
        "mac at {mac:?} is out of sight"
    );

    on_window(cx, window, |window, cx| window.press("0", cx));
    assert!((zoom(cx, &fixture) - fitted).abs() < 1e-4, "fitted again");

    // Zoomed out, mac panned past the right edge, then reached from hub.
    let (mac, controls) = on_window(cx, window, |window, cx| {
        for _ in 0..3 {
            window.press("-", cx);
        }
        window.render_frame(cx);
        let empty = point(px(20.), px(20.));
        let mac = window.find(node("mac")).bounds();
        window.drag(
            empty,
            empty + point(px(784.) - mac.left() + px(10.), px(0.)),
            cx,
        );
        window.render_frame(cx);
        assert!(
            window.find(node("mac")).bounds().left() > px(784.),
            "mac still in sight"
        );
        for key in ["left", "left", "right", "right"] {
            window.press(key, cx);
            window.render_frame(cx);
        }
        (
            window.find(node("mac")),
            window.find("graph-controls").bounds(),
        )
    });
    assert!(zoom(cx, &fixture) < 0.5);
    assert_eq!(mac.focused(), Some(true));
    let mac = mac.bounds();
    assert!(
        mac.left() >= px(0.) && mac.right() <= px(784.) && mac.bottom() <= controls.top(),
        "zoomed out, mac at {mac:?} is out of sight"
    );

    // Zooming in about the middle would take mac, still focused, past the
    // edge: the view follows it.
    let mac = on_window(cx, window, |window, cx| {
        for _ in 0..6 {
            window.press("=", cx);
            window.render_frame(cx);
        }
        window.find(node("mac")).bounds()
    });
    assert!(
        mac.left() >= px(0.) && mac.right() <= px(784.) && mac.bottom() <= controls.top(),
        "zoomed in, mac at {mac:?} is out of sight"
    );
}
