//! Settings → Panels: a panel from a git repository of the test's own.

use super::*;
use crate::panels::{self, repo_tests::Rig, Panels};

/// The app on Settings → Panels, whose panels are `rig`'s.
fn open(name: &'static str, rig: &Rig) -> Harness {
    let mut ui = Harness::start(name, Script::default());
    let folder = rig.here.panels.clone();
    ui.cx.update(|cx| panels::keep_in(folder, cx));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Panels");
    ui
}

/// Pictures of `step` once a dialog has faded in, in a wide window and on a
/// phone.
fn shoot(ui: &mut Harness, step: &str) {
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(ui, step);
    scale_window(ui, 100, (390., 844.));
    ui.shot(&format!("{step}-phone"));
    scale_window(ui, 100, (1200., 800.));
}

/// Has the dialog Add… opens add `url`.
fn add(ui: &mut Harness, url: &str) {
    ui.click("panels-add");
    ui.wait_until("the dialog", |window, _, _| is_visible(window, "panel-url"));
    ui.act(|window, cx| window.input(url, cx));
    ui.click("panel-add-submit");
}

/// A pasted URL makes a panel, which says why it can't update, in git's
/// words, and is there until the user confirms that it goes.
#[test]
fn a_panel_is_added_updated_and_removed() {
    let rig = Rig::new();
    let mut ui = open("panels", &rig);
    shots(&mut ui, "none");
    add(&mut ui, &rig.url());
    ui.wait_for_label("panel-build", "Build: Loaded");
    assert_eq!(ui.cx.update(|cx| Panels::all(cx).len()), 1);
    shots(&mut ui, "added");
    // The dialog is gone before it opens again.
    ui.cx.advance_clock(Duration::from_secs(1));

    add(&mut ui, &rig.url());
    ui.wait_until("why not twice", |window, _, _| {
        is_visible(window, "panel-add-note")
    });
    shoot(&mut ui, "twice");
    ui.click("panel-add-cancel");
    ui.cx.advance_clock(Duration::from_secs(1));

    std::fs::write(rig.here.panels.join("build/panel.json"), "{").unwrap();
    rig.commit("panel.json", "{}");
    ui.click("panel-menu-build");
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Update");
    ui.wait_for_label("panel-build", "Build: Update failed");
    shoot(&mut ui, "clash");

    ui.click("panel-menu-build");
    click_menu_item(&mut ui, "Remove…");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    shoot(&mut ui, "remove");
    assert!(rig.here.panels.join("build").exists());
    let kept = ui
        .cx
        .update(|cx| panels::Kept(cx.global::<panels::Kept>().0.clone()));
    kept.keep("build", "filter", &serde_json::json!("open"));
    kept.keep("other", "filter", &serde_json::json!("open"));
    ui.click("confirm-ok");
    ui.wait_until("no panel", |window, cx, _| {
        Panels::all(cx).is_empty() && !is_visible(window, "panel-build")
    });
    assert!(!rig.here.panels.join("build").exists());
    assert_eq!(
        kept.of("build"),
        serde_json::json!({}),
        "for another of its name"
    );
    assert_eq!(kept.of("other"), serde_json::json!({ "filter": "open" }));
}

/// With two clones, one button updates both.
#[test]
fn every_clone_updates_at_once() {
    let (rig, other) = (Rig::new(), Rig::new());
    let mut ui = open("panels-update-all", &rig);
    for (rig, row) in [(&rig, "panel-build"), (&other, "panel-build-2")] {
        ui.act(|window, _| assert!(!is_visible(window, "panels-update-all")));
        add(&mut ui, &rig.url());
        ui.wait_for_label(row, "Build: Loaded");
        ui.cx.advance_clock(Duration::from_secs(1));
    }
    rig.commit("new", "1");
    other.commit("new", "1");
    shoot(&mut ui, "both");
    ui.click("panels-update-all");
    let panels = &rig.here.panels;
    ui.wait_until("both updated", |window, _, _| {
        ["build", "build-2"]
            .iter()
            .all(|name| panels.join(name).join("new").exists())
            && window.find("panels-update-all").disabled() != Some(true)
    });
    shoot(&mut ui, "updated");
}

/// A panel that went elsewhere while the user was asked leaves its failure to
/// a notification, not to the next panel of its name.
#[test]
fn a_new_panel_has_no_failure_of_an_earlier_one() {
    let rig = Rig::new();
    let mut ui = open("panels-again", &rig);
    add(&mut ui, &rig.url());
    ui.wait_for_label("panel-build", "Build: Loaded");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.click("panel-menu-build");
    click_menu_item(&mut ui, "Remove…");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    std::fs::remove_dir_all(rig.here.panels.join("build")).unwrap();
    ui.cx.update(|cx| Panels::take(Vec::new(), cx));
    ui.click("confirm-ok");
    ui.poll(
        WAIT,
        "a notification of the failure",
        |ui| pr_under_way::notices(ui) == 1,
        |_| String::new(),
    );
    ui.act(gpui_kit::component::WindowExt::clear_notifications);
    ui.cx.advance_clock(Duration::from_secs(1));
    add(&mut ui, &rig.url());
    ui.wait_for_label("panel-build", "Build: Loaded");
}

/// A panel's program is found where the machine's sessions find theirs,
/// though the app, opened from the desktop, has a shorter PATH.
#[cfg(unix)]
#[test]
fn a_program_is_found_on_the_login_path() {
    use futures::FutureExt as _;
    use rho_ui_core::panel::PanelCall::Show;

    let bin = tempfile::tempdir().unwrap();
    write_program(
        &bin.path().join("of-login"),
        "#!/bin/sh\necho '{\"data\": 1}'\n",
    );
    let daemon = FakeDaemon::start(Script::default());
    let path = bin.path().display().to_string();
    daemon.set_login_environment([("PATH".to_owned(), path)].into_iter().collect());
    let target = daemon.target();
    let mut ui = Harness::open("panels-path", target, Some(daemon), Projects::default());
    let panels = tempfile::tempdir().unwrap();
    let panel = panels.path().join("it");
    std::fs::create_dir(&panel).unwrap();
    std::fs::write(
        panel.join("panel.json"),
        r#"{"title": "It", "command": ["of-login"]}"#,
    )
    .unwrap();
    ui.cx
        .update(|cx| panels::keep_in(panels.path().to_owned(), cx));
    // Until the daemon is connected, the program isn't found.
    let mut shown = None;
    ui.poll(
        panel_examples::program_wait(),
        "the program's answer",
        |ui| {
            let answer = shown.get_or_insert_with(|| {
                let ask = |cx: &mut App| cx.global::<panels::Host>().0("it".to_owned(), Show);
                ui.cx.update(ask)
            });
            ui.frame();
            let answered = answer.now_or_never();
            if answered.is_some() {
                shown = None;
            }
            answered == Some(Ok(serde_json::json!(1)))
        },
        |_| String::new(),
    );
}
