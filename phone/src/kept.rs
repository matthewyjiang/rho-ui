//! A row that didn't change keeps its native views, whatever the rest of its
//! list does. A view made anew blinks on the iPhone, a picture most of all:
//! its pixels take a frame to arrive.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use nsh_core::{MountItem, NodeId, ViewKind, element::PastedFile, platform::Lifecycle, prelude::*};
use nsh_testing::Headless;
use rho_mobile_core::FakeMachine;

const LIMIT: Duration = Duration::from_secs(5);
const SETTLED: Duration = Duration::from_millis(500);

/// List rows, by what each was found by, and the views in each.
struct Rows {
    rows: Vec<(&'static str, NodeId, Vec<NodeId>)>,
    drawn: Arc<Mutex<Vec<(NodeId, String)>>>,
}

impl Rows {
    /// The list cells that hold what `selectors` find.
    fn of(app: &mut Headless, selectors: &[&'static str]) -> Self {
        let drawn = Arc::<Mutex<Vec<(NodeId, String)>>>::default();
        let seen = Arc::clone(&drawn);
        app.observe(move |_, batch| {
            let mut seen = seen.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::Create { id, .. }
                    | MountItem::Delete { id }
                    | MountItem::Image { id, .. }
                    | MountItem::Text { id, .. }
                    | MountItem::ViewStyle { id, .. } => seen.push((*id, format!("{item:.80?}"))),
                    _ => {}
                }
            }
        });
        let nodes = app.screen().layout_nodes();
        let up: HashMap<_, _> = nodes.iter().map(|node| (node.id, node.parent)).collect();
        let lists: Vec<_> = nodes
            .iter()
            .filter(|n| n.scroll.is_some())
            .map(|n| n.id)
            .collect();
        let rows = selectors
            .iter()
            .map(|&name| {
                let mut cell = app.screen().id(name).unwrap();
                while !lists.contains(&up[&cell]) {
                    cell = up[&cell];
                }
                (name, cell, within(app, cell))
            })
            .collect();
        Self { rows, drawn }
    }

    fn assert_kept(&self, app: &Headless, what: &str) {
        let drawn = std::mem::take(&mut *self.drawn.lock().unwrap());
        for (name, cell, views) in &self.rows {
            let again: Vec<_> = drawn
                .iter()
                .filter(|(id, _)| views.contains(id))
                .map(|(_, item)| item)
                .collect();
            assert!(again.is_empty(), "{what} drew {name} again: {again:#?}");
            // A reaction adds views of its own.
            let now = within(app, *cell);
            let gone = views.iter().filter(|id| !now.contains(id)).count();
            assert_eq!(gone, 0, "{what} rebuilt {name}");
        }
    }
}

/// `cell` and the views in it.
fn within(app: &Headless, cell: NodeId) -> Vec<NodeId> {
    let nodes = app.screen().layout_nodes();
    let mut found = vec![cell];
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        found.extend(nodes.iter().filter(|n| n.parent == parent).map(|n| n.id));
        at += 1;
    }
    found
}

fn leave_and_return(
    app: &mut Headless,
    desk: &FakeMachine,
    session: &str,
    away: impl FnOnce(),
) -> Result<(), String> {
    app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
    crate::tests::wait_for_followers(app, desk, session, 0);
    away();
    app.set_environment("foreground", |e| e.lifecycle = Lifecycle::Active)?;
    crate::tests::wait_for_followers(app, desk, session, 1);
    app.wait(SETTLED)
}

fn paste_picture(app: &mut Headless) -> Result<(), String> {
    let mut paste = PasteEvent::default();
    paste.files.push(PastedFile::new(
        "map.png",
        "image/png",
        include_bytes!("../crates/rho-mobile-core/src/testing/plot.png").to_vec(),
    ));
    app.paste("id:composer", &paste)?;
    app.wait_for("label:Remove attachment 1")
}

#[test]
fn messages_of_a_bot_chat_keep_their_views() -> Result<(), String> {
    let desk = FakeMachine::picture_chat();
    desk.post("atlas", "![Map](plot.png)");
    desk.post("atlas", "Map ready");
    let mut app = crate::tests::phone(&desk, None);
    app.wait_for("label:Atlas")?;
    app.press("label:Atlas")?;
    app.wait_for("text:Map ready")?;
    paste_picture(&mut app)?;
    app.type_text("id:composer", "Compare this")?;
    app.press("id:send")?;
    app.wait_for("text:Compare this >> nth=0")?;
    app.wait_for_gone("label:Remove attachment 1", LIMIT)?;
    app.wait_for("id:markdown-picture")?;
    app.wait_for("text:Run ls?")?;
    app.wait(SETTLED)?;

    let rows = Rows::of(
        &mut app,
        &["id:markdown-picture", "text:Map ready", "text:Compare this"],
    );
    desk.decline_elsewhere("atlas");
    app.wait_for_gone("text:Run ls?", LIMIT)?;
    rows.assert_kept(&app, "a turn's end");
    desk.react("atlas", "👍");
    app.wait_for("text:👍")?;
    rows.assert_kept(&app, "a reaction");
    desk.post("atlas", "Second map");
    app.wait_for("text:Second map")?;
    rows.assert_kept(&app, "a new message");
    desk.fall_behind("atlas");
    app.wait(SETTLED)?;
    rows.assert_kept(&app, "a timeline read again");
    leave_and_return(&mut app, &desk, "atlas", || desk.post("atlas", "Third map"))?;
    app.wait_for("text:Third map")?;
    rows.assert_kept(&app, "coming back");
    Ok(())
}

#[test]
fn messages_of_a_session_keep_their_views() -> Result<(), String> {
    let desk = FakeMachine::start();
    desk.save_pictures_session("maps", "Maps");
    desk.deliver("maps", "First map\n\n![Map](plot.png)");
    let mut app = crate::tests::phone(&desk, None);
    app.wait_for("label:Maps")?;
    app.press("label:Maps")?;
    app.wait_for("text:First map")?;
    app.wait_for("id:markdown-picture")?;
    desk.begin("maps", "Compare them");
    app.wait_for("text:Compare them")?;
    app.wait(SETTLED)?;

    desk.stream("maps", "The first part.\n\n");
    app.wait_for("text:The first part.")?;
    let rows = Rows::of(
        &mut app,
        &[
            "id:markdown-picture",
            "text:Compare them",
            "text:The first part.",
        ],
    );
    let mut reply = String::from("The first part.\n\n");
    for piece in ["And ", "the ", "second."] {
        desk.stream("maps", piece);
        reply.push_str(piece);
    }
    app.wait_for("text:And the second.")?;
    rows.assert_kept(&app, "a streamed piece");
    desk.end("maps", &reply);
    app.wait_for_gone("text:Working", LIMIT)?;
    rows.assert_kept(&app, "a turn's end");
    desk.fall_behind("maps");
    app.wait(SETTLED)?;
    rows.assert_kept(&app, "a timeline read again");
    leave_and_return(&mut app, &desk, "maps", || {
        desk.deliver("maps", "Third map")
    })?;
    app.wait_for("text:Third map")?;
    rows.assert_kept(&app, "coming back");
    Ok(())
}

#[test]
fn sessions_on_home_keep_their_views() -> Result<(), String> {
    let desk = FakeMachine::start();
    for (id, title) in [("maps", "Maps"), ("routes", "Routes")] {
        desk.save_pictures_session(id, title);
        let folder = std::path::PathBuf::from(desk.cwd(id).unwrap());
        std::fs::copy(folder.join("plot.png"), folder.join("favicon.png")).unwrap();
    }
    let mut app = crate::tests::phone(&desk, None);
    app.wait_for("label:Maps")?;
    app.wait(SETTLED)?;
    let mut rows = Rows::of(&mut app, &["label:Maps", "label:Routes"]);
    // The answered session's own status changes. Its icons don't.
    let nodes = app.screen().layout_nodes();
    let icon = |id: &NodeId| {
        let node = nodes.iter().find(|node| node.id == *id);
        node.is_some_and(|node| node.kind == ViewKind::Image)
    };
    rows.rows[0].2.retain(icon);
    assert_eq!(rows.rows[0].2.len(), 2, "the project's and the machine's");
    desk.deliver("maps", "First map");
    app.wait_for("text:Done")?;
    rows.assert_kept(&app, "an answer");
    Ok(())
}

/// Until its pixels are there, a picture takes the space they will.
#[test]
fn a_loading_picture_has_its_final_size() -> Result<(), String> {
    let desk = FakeMachine::picture_chat();
    let mut sender = crate::tests::phone(&desk, None);
    sender.wait_for("label:Atlas")?;
    sender.press("label:Atlas")?;
    sender.wait_for("id:composer")?;
    paste_picture(&mut sender)?;
    sender.press("id:send")?;
    sender.wait_for("label:Image 1")?;

    // This phone has yet to see the picture.
    let mut app = crate::tests::phone(&desk, None);
    let loading = Arc::<Mutex<Vec<Size<Points>>>>::default();
    let sizes = Arc::clone(&loading);
    let (mut up, mut frames) = (HashMap::new(), HashMap::new());
    app.observe(move |_, batch| {
        for item in &batch.items {
            match item {
                MountItem::Insert { parent, child, .. } => {
                    up.insert(*child, *parent);
                }
                MountItem::Frame { id, frame } => {
                    frames.insert(*id, frame.size);
                }
                _ => {}
            }
        }
        for item in &batch.items {
            if let MountItem::Image { id, .. } = item
                && format!("{item:?}").contains("circle-dashed")
            {
                sizes.lock().unwrap().push(frames[&up[id]]);
            }
        }
    });
    app.wait_for("label:Atlas")?;
    loading.lock().unwrap().clear();
    app.press("label:Atlas")?;
    app.wait_for("label:Image 1")?;
    let shown = app.screen().layout("label:Image 1")?.unwrap().bounds.size;
    assert_eq!(*loading.lock().unwrap(), [shown]);
    Ok(())
}

/// Coming back to a chat shows it as it was, before the machine answers, and
/// goes on from there.
#[test]
fn a_chat_opened_again_shows_at_once() -> Result<(), String> {
    let desk = FakeMachine::picture_chat();
    desk.post("atlas", "![Map](plot.png)");
    desk.post("atlas", "Map ready");
    let mut app = crate::tests::phone(&desk, None);
    app.wait_for("label:Atlas")?;
    app.press("label:Atlas")?;
    app.wait_for("text:Map ready")?;
    app.wait_for("id:markdown-picture")?;
    app.press("label:Back")?;
    crate::tests::wait_for_followers(&mut app, &desk, "atlas", 0);
    app.wait(SETTLED)?;
    desk.post("atlas", "Second map");

    desk.hold(rho_mobile_core::Answers::Attaches);
    app.press("label:Atlas")?;
    app.wait_until("the chat asked for again", LIMIT, |_| {
        desk.waiting(rho_mobile_core::Answers::Attaches)
    })?;
    app.wait_for("text:Map ready")?;
    assert!(app.screen().matches("id:markdown-picture")?);
    assert!(app.screen().matches("id:composer")?);
    assert!(!app.screen().shows("Couldn't load older messages"));
    app.wait(SETTLED)?;
    let rows = Rows::of(&mut app, &["id:markdown-picture", "text:Map ready"]);
    desk.release(rho_mobile_core::Answers::Attaches);
    app.wait_for("text:Second map")?;
    rows.assert_kept(&app, "the machine's answer");
    Ok(())
}

/// Someone at the end of a chat stays there as the Working line comes and
/// goes, and the list keeps its height, so nothing else moves.
#[test]
fn the_end_stays_in_view_as_a_turn_starts_and_ends() -> Result<(), String> {
    let desk = FakeMachine::start();
    desk.save_session("maps", "Maps");
    desk.deliver("maps", &"A line of the first map.\n\n".repeat(40));
    let mut app = crate::tests::phone(&desk, None);
    app.wait_for("label:Maps")?;
    app.press("label:Maps")?;
    app.wait_for("text:A line of the first map.")?;
    app.wait(SETTLED)?;
    let bounds = |app: &Headless, name: &str| app.screen().layout(name).unwrap().unwrap().bounds;
    let list = bounds(&app, "id:transcript");
    // Whether `last` is the lowest thing in the list, right above its end.
    let at_end = |app: &Headless, last: &str| {
        assert_eq!(bounds(app, "id:transcript"), list, "the list moved");
        let below = list.bottom() - bounds(app, last).bottom();
        assert!(below >= px(0.) && below < px(24.), "{last}: {below:?}");
    };
    desk.begin("maps", "Compare them");
    app.wait_for("text:Working")?;
    app.wait(SETTLED)?;
    at_end(&app, "text:Working");
    desk.end("maps", "Both agree.");
    app.wait_for_gone("text:Working", LIMIT)?;
    app.wait_for("text:Both agree.")?;
    app.wait(SETTLED)?;
    at_end(&app, "text:Both agree.");
    Ok(())
}
