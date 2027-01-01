//! The desktop's half of the check that the page of `rho-ui serve` lacks no
//! control the desktop app has: `tests/browser/test_views.py` is the page's,
//! and `tests/browser/compare_views.py` compares them (docs/testing.md).

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    rc::Rc,
    time::Duration,
};

use futures::FutureExt as _;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{MouseButton, Pixels, Point, Window};
use rho_ui_core::fake_daemon::FakeDaemon;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{panel_examples::program_wait, scale_window, Harness, Machines, WAIT};
use crate::{
    app::LaunchDir,
    panels::{folder, program, Host, Panels},
    settings::Settings,
};

/// The window's size unless a view says another, as the page's half has it:
/// tall enough for all of each settings page, which draws only what is in
/// view.
const TALL: (f32, f32) = (1200., 1600.);

/// A view both halves open, the same way.
#[derive(Deserialize)]
struct View {
    /// The view it opens from, once that one shows.
    from: Option<String>,
    /// Whether another client has the machine sync its settings first.
    #[serde(default)]
    syncs: bool,
    /// Whether another client gives the machine a bot first.
    #[serde(default)]
    bot: bool,
    /// Whether the user has the example panel, "tickets".
    #[serde(default)]
    panel: bool,
    /// What to click there, by id as text or by label.
    open: Vec<String>,
    search: Option<String>,
    /// What to right-click then.
    menu: Option<String>,
    /// The window's width and height, for one that opens from none.
    window: Option<(f32, f32)>,
    /// The last thing it shows, once the daemon has answered.
    shows: String,
    /// What holds that, where the rest of the window has one too.
    within: Option<String>,
}

/// Every view opens, and writes down the controls it draws.
#[test]
fn every_view_shows_its_controls() {
    let views: BTreeMap<String, View> =
        serde_json::from_str(include_str!("../../../../tests/browser/views.json"))
            .expect("views.json names views");
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/views-desktop");
    std::fs::create_dir_all(&out).expect("create the views' folder");
    let left_out = crate::web_gaps::LEFT_OUT;
    let left_out: Vec<&str> = left_out.iter().flat_map(|(_, ids)| *ids).copied().collect();
    std::fs::write(out.join("left-out.json"), json!(left_out).to_string())
        .expect("write what the page leaves out");
    // Walks through all the views on its way to one that no other opens from.
    let on_the_way: HashSet<&String> = views.values().filter_map(|v| v.from.as_ref()).collect();
    for end in views.keys().filter(|name| !on_the_way.contains(name)) {
        let home = tempfile::tempdir().expect("a folder for the session's");
        let folder = home.path().join("tally");
        let mut ui = open(&folder);
        // As the desktop app does once open: some controls need the folder.
        let themes = home.path().join("themes");
        ui.act(|_, cx| {
            crate::themes::folder::watch(themes, cx);
            // A page calls it what its Rho does: `machine-` and a number.
            let mut settings = cx.global::<Settings>().clone();
            settings.local_label = "machine-1".into();
            settings.apply(cx);
        });
        walk(&mut ui, &views, end, &folder, &out);
    }
}

/// The app on the daemon that `tests/browser/daemon.rs` runs for the page.
fn open(folder: &Path) -> Harness {
    let daemon = FakeDaemon::start_with_tally(folder);
    let rho_home = folder.with_file_name(".rho");
    std::fs::create_dir(&rho_home).expect("create the Rho home");
    let machines = Machines {
        rho_home: Some(rho_home),
        dir: Some(LaunchDir::Default(None)), // As a page, which has no DIR.
        ..Machines::default()
    };
    Harness::open_with("views", daemon.target(), Some(daemon), machines)
}

/// Gives the app the example panel, in the folder `panels`.
fn add_panel(ui: &mut Harness, panels: &Path) {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/panels/tickets");
    let own = panels.join("tickets");
    std::fs::create_dir_all(&own).expect("create the panel's folder");
    for file in ["panel.json", "tickets.py", "view.tsx"] {
        std::fs::copy(example.join(file), own.join(file)).expect("copy the example");
    }
    let folders = folder::read(panels).expect("the panels list");
    let here = folder::Here {
        panels: panels.to_owned(),
        path: None,
    };
    ui.act(|_, cx| {
        cx.set_global(Host(Rc::new(move |name, call| {
            program::run(here.clone(), name, call).boxed_local()
        })));
        Panels::take(folders, cx);
    });
}

/// Opens each view on the way to `name` on the daemon that `open` started in
/// `folder`, and writes down its controls.
fn walk(ui: &mut Harness, views: &BTreeMap<String, View>, name: &str, folder: &Path, out: &Path) {
    let view = &views[name];
    if let Some(from) = &view.from {
        walk(ui, views, from, folder, out);
    } else {
        scale_window(ui, 100, view.window.unwrap_or(TALL));
    }
    if view.syncs {
        let fake = ui.daemon.as_ref().expect("the views' daemon");
        fake.share_settings();
    }
    if view.bot {
        let fake = ui.daemon.as_ref().expect("the views' daemon");
        fake.keep_bot(folder);
    }
    if view.panel {
        add_panel(ui, &folder.with_file_name("panels"));
    }
    let within = view.within.as_deref();
    if !view.open.is_empty() || view.menu.is_some() {
        ui.act(|window, _| {
            let early = usable(window, &view.shows, within).is_some();
            assert!(!early, "{} shows before {name} opens", view.shows);
        });
    }
    let presses = view.open.iter().map(|id| (id, MouseButton::Left));
    let menu = view.menu.iter().map(|id| (id, MouseButton::Right));
    let mut search = false;
    for (id, button) in presses.chain(menu) {
        // A command can be below the fold or only partly visible.
        if search {
            ui.act(|window, cx| window.input(id, cx));
        }
        search = id == "show-commands";
        wait_for(ui, WAIT, name, id, None);
        ui.act(|window, cx| {
            let at = usable(window, id, None).expect("it was there");
            window.pointer_move(at, None, cx);
            window.pointer_down(at, button, cx);
            window.pointer_up(at, button, cx);
        });
        ui.settle(); // The clock stands still, and what opens slides in.
    }
    if let Some(words) = &view.search {
        super::search_settings(ui, words);
    }
    // Off what it pressed, whose hover may or may not outlast a menu.
    ui.act(|window, cx| window.pointer_move(Point::default(), None, cx));
    let limit = if view.panel { program_wait() } else { WAIT };
    wait_for(ui, limit, name, &view.shows, within);
    let controls = json!(settled(ui)).to_string();
    std::fs::write(out.join(format!("{name}.json")), controls).expect("write the view");
}

/// The middle of the enabled element on screen whose id reads `id`, or with
/// that label, and `within` another. Of several, the topmost, as the page's
/// half picks it.
fn usable(window: &Window, id: &str, within: Option<&str>) -> Option<Point<Pixels>> {
    let elements = window.elements();
    let named = elements.iter().filter(|element| {
        element.visible()
            && element.disabled() != Some(true)
            && within.is_none_or(|within| {
                let mut path = element.path().iter();
                path.any(|part| part.to_string() == within)
            })
            && (element.label() == Some(id)
                || element
                    .path()
                    .last()
                    .is_some_and(|last| last.to_string() == id))
    });
    named
        .map(ElementSnapshot::bounds)
        .min_by(|a, b| {
            (a.top(), a.left())
                .partial_cmp(&(b.top(), b.left()))
                .expect("a place")
        })
        .map(|bounds| bounds.center())
}

fn wait_for(ui: &mut Harness, limit: Duration, view: &str, id: &str, within: Option<&str>) {
    ui.wait_within(limit, &format!("{view} to show {id}"), |window, _, _| {
        usable(window, id, within).is_some()
    });
}

/// The elements drawn, once two frames a second apart on the test's clock
/// draw the same. That waits for no answer from the daemon: `shows` does.
fn settled(ui: &mut Harness) -> Vec<Value> {
    let mut last = Vec::new();
    ui.poll(
        WAIT,
        "the view to stay as it is",
        |ui| {
            ui.settle();
            let now = ui
                .cx
                .update_window(ui.window, |_, window, _| drawn(window))
                .expect("window is open");
            let same = now == last;
            last = now;
            same
        },
        Harness::labels_seen,
    );
    last
}

fn drawn(window: &Window) -> Vec<Value> {
    let elements = window.elements();
    let drawn = elements.iter().filter_map(|element| {
        Some(json!({
            "id": element.path().last()?.to_string(),
            "label": element.label().unwrap_or_default(),
            "disabled": element.disabled() == Some(true),
        }))
    });
    drawn.collect()
}
