//! The example panels, copied as the guide says and run with their own
//! programs. The guide's pictures are of them.

use rho_ui_core::panel::PanelCall;
use serde_json::json;

use super::{
    custom_panel::{alone, drawn},
    *,
};
use crate::panels::{self, folder, Panel, Panels};

/// How long a panel's real program may take to show its data: its own limit,
/// then [`WAIT`]. The first Python on a machine can take over 10 s to start. An
/// act here runs after that one.
pub(super) fn program_wait() -> Duration {
    PanelCall::Show.deadline() + WAIT
}

/// The app with the panel that `row` opens on screen, a copy of the example
/// `name` in the folder `panels`.
fn open(name: &str, row: &'static str, panels: &Path) -> (Harness, Entity<Panel>) {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/panels");
    let copy = panels.join(name);
    std::fs::create_dir(&copy).unwrap();
    for file in std::fs::read_dir(examples.join(name)).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), copy.join(file.file_name())).unwrap();
    }
    let script = Script {
        replay_turns: 4,
        ..Script::default()
    };
    let mut ui = Harness::start("panel-example", script);
    ui.use_docs_theme();
    ui.open_old_session();
    let at = panels.to_owned();
    let panel = ui.cx.update(|cx| {
        Panels::take(folder::read(&at).unwrap(), cx);
        panels::keep_in(at, cx);
        Panels::all(cx).remove(0)
    });
    ui.toggle_panel_key();
    ui.click(row);
    (ui, panel)
}

/// The view, once it is drawn with nothing wrong. It is a picture of the
/// gallery `RHO_UI_SHOTS=1` asks for, as `panel-example-` and `step`.
fn view(ui: &mut Harness, step: &str) -> image::RgbaImage {
    ui.wait_within(program_wait(), "the view", |window, _, _| {
        is_visible(window, "panel-view")
    });
    let view = drawn(ui);
    for trouble in ["panel-trouble", "panel-old", "panel-failed"] {
        assert_eq!(ui.label(trouble), None);
    }
    ui.shot(step);
    if std::env::var("RHO_UI_SHOTS").as_deref() == Ok("1") {
        let file = format!("../../target/ui-shots/panel-example-{step}-alone.png");
        // The examples leave the rest empty.
        let (width, height) = (view.width(), view.width() * 7 / 10);
        image::imageops::crop_imm(&view, 0, 0, width, height)
            .to_image()
            .save(Path::new(env!("CARGO_MANIFEST_DIR")).join(file))
            .expect("the picture is saved");
    }
    view
}

/// Waits until the view is drawn otherwise than `before`: what ran stays on
/// screen until there is data for an edit.
fn changed(ui: &mut Harness, before: &image::RgbaImage) -> image::RgbaImage {
    let mut now = image::RgbaImage::default();
    ui.poll(
        program_wait(),
        "the view to change",
        |ui| {
            now = drawn(ui);
            now != *before
        },
        Harness::labels_seen,
    );
    now
}

/// The panel that the guide has its reader copy keeps what they add, in any
/// letters.
#[test]
fn the_starter_works_as_it_is_copied() {
    alone(|| {
        let panels = tempfile::tempdir().unwrap();
        let (mut ui, panel) = open("starter", "open-panel-starter", panels.path());
        let mut last = view(&mut ui, "empty");
        for title in ["Water the plants", "Call José back"] {
            let add = json!({ "title": title });
            drop(
                ui.cx.update(|cx| {
                    panel.update(cx, |panel, cx| panel.act("add".to_owned(), add, cx))
                }),
            );
            let panel = panel.clone();
            ui.wait_within(program_wait(), "what was added", move |_, cx, _| {
                let todos = panel.read(cx).data().and_then(serde_json::Value::as_array);
                todos.is_some_and(|todos| todos.iter().any(|todo| todo["title"] == title))
            });
            last = changed(&mut ui, &last);
        }
        view(&mut ui, "starter");
    });
}

/// The panel with every component works as it is copied, and shows an edit
/// that is saved.
#[test]
fn the_gallery_works_as_it_is_copied() {
    alone(|| {
        let panels = tempfile::tempdir().unwrap();
        let (mut ui, _) = open("gallery", "open-panel-gallery", panels.path());
        let before = view(&mut ui, "gallery");
        let file = panels.path().join("gallery/view.tsx");
        let code = std::fs::read_to_string(&file).unwrap();
        let asks = code
            .replace("adding = signal(false)", "adding = signal(true)")
            .replace(
                "title = signal(\"\")",
                "title = signal(\"Sign the installer\")",
            );
        std::fs::write(&file, asks).unwrap();
        let folders = folder::read(panels.path()).unwrap();
        ui.cx.update(|cx| Panels::take(folders, cx));
        changed(&mut ui, &before);
        view(&mut ui, "dialog");
    });
}
