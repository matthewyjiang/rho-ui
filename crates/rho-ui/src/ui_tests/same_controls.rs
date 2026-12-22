//! The desktop's half of the check that the page of `rho-ui serve` lacks no
//! control the desktop app has: `tests/browser/test_views.py` is the page's,
//! and `tests/browser/compare_views.py` compares them (docs/testing.md).

use std::{collections::BTreeMap, path::Path};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Window};
use rho_ui_core::fake_daemon::FakeDaemon;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{Harness, Machines, WAIT};
use crate::app::LaunchDir;

/// A view both halves open, the same way.
#[derive(Deserialize)]
struct View {
    /// The view it opens from, once that one shows.
    from: Option<String>,
    /// What to click there, by the ids as text.
    open: Vec<String>,
    /// What it shows once it is there.
    shows: String,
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
    for name in views.keys() {
        let home = tempfile::tempdir().expect("a folder for the session's");
        let mut ui = open(&home.path().join("tally"));
        // As the desktop app does once open: some controls need the folder.
        let themes = home.path().join("themes");
        ui.act(|_, cx| crate::themes::folder::watch(themes, cx));
        go_to(&mut ui, &views, name);
        let controls = json!(settled(&mut ui)).to_string();
        std::fs::write(out.join(format!("{name}.json")), controls).expect("write the view");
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

fn go_to(ui: &mut Harness, views: &BTreeMap<String, View>, name: &str) {
    let view = &views[name];
    if let Some(from) = &view.from {
        go_to(ui, views, from);
    }
    for id in &view.open {
        wait_for(ui, id);
        ui.act(|window, cx| {
            let id = usable(window, id).expect("it was there");
            window.click(id, cx);
        });
        ui.settle(); // The clock stands still, and what opens slides in.
    }
    wait_for(ui, &view.shows);
}

/// The enabled element on screen whose id reads `id`.
fn usable(window: &Window, id: &str) -> Option<ElementId> {
    let elements = window.elements();
    let mut usable = elements
        .iter()
        .filter(|element| element.visible() && element.disabled() != Some(true))
        .filter_map(|element| element.path().last());
    usable.find(|last| last.to_string() == id).cloned()
}

fn wait_for(ui: &mut Harness, id: &str) {
    ui.wait_until(id, |window, _, _| usable(window, id).is_some());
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
