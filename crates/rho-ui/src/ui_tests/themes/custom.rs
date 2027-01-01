//! Custom themes: the folder's files on the Appearance page and in the
//! palette, reloaded as they change, and Import.

use std::{cell::RefCell, path::Path, rc::Rc, time::Duration};

use futures::FutureExt as _;
use gpui_kit::component::{try_parse_color, Theme};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, ExternalPaths, FileDropEvent, Hsla, PlatformInput};
use rho_ui_core::{fake_daemon::Script, server::wire::MAX_THEME_BYTES};

use super::{open_palette, press, saved, showing};
use crate::{
    themes::{self, custom::Problem, ServerFolder, ServerThemes, Themes},
    ui_tests::{
        configured::{scroll_page, End},
        is_visible, open_settings, open_settings_page, Harness, WAIT,
    },
};

/// A theme file in the folder.
fn theme_file(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).expect("write a theme file");
}

/// "Midnight", rho Dark with `background`.
fn midnight(background: &str) -> String {
    format!(
        r#"{{"themes": [{{"name": "Midnight", "extends": "rho Dark", "colors": {{"background": "{background}"}}}}]}}"#
    )
}

/// "Moss", with a color Kit has no key for, which is skipped.
const MOSS: &str = r##"{"themes": [{"name": "Moss", "extends": "rho Dark", "colors": {"background": "#1d2421", "primary.background": "#8fb573", "accent.colour": "#000000"}}]}"##;

fn background(ui: &mut Harness) -> Hsla {
    ui.cx.update(|cx| Theme::global(cx).background)
}

fn color(hex: &str) -> Hsla {
    try_parse_color(hex).expect("a color")
}

/// Makes the window tall enough to show the whole Appearance page, the
/// custom themes last.
fn tall(ui: &mut Harness) {
    ui.act(|window, cx| {
        window.resize(size(px(1024.), px(1000.)));
        window.bounds_changed(cx);
    });
}

/// Advances the clock past the watcher's settle, and draws.
fn settle(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_millis(200));
    ui.frame();
}

/// Whether broken.json reads, and if not, whether for its JSON.
fn broken_json(ui: &mut Harness) -> Option<bool> {
    ui.cx.update(|cx| {
        let files = cx.global::<Themes>().custom();
        let broken = files.iter().find(|file| file.name == "broken.json");
        broken.and_then(|file| {
            file.problem
                .as_ref()
                .map(|problem| matches!(problem, Problem::Json(_)))
        })
    })
}

/// The background, once settled, checking Midnight still shows and no
/// file has a problem.
fn steady(ui: &mut Harness) -> Hsla {
    settle(ui);
    assert_eq!(showing(ui).0, "Midnight", "no other theme in between");
    let problems = ui.cx.update(|cx| {
        let files = cx.global::<Themes>().custom();
        files.iter().filter(|file| file.problem.is_some()).count()
    });
    assert_eq!(problems, 0, "no problem in between");
    background(ui)
}

/// The custom themes folder, empty at first: files put in it are listed;
/// a broken one says where it broke and costs nothing else; a theme that
/// extends a bundled one shows with its own colors over it; saving either
/// file shows the change without a restart, as does another tool renaming
/// a new file over the one in use, with no other theme or problem between.
#[test]
fn custom_themes_read_and_reload() {
    let dir = tempfile::tempdir().expect("a config folder");
    let folder = dir.path().join("themes");
    let mut ui = Harness::start("custom-themes", Script::default());
    tall(&mut ui);
    let watched = folder.clone();
    ui.cx.update(|cx| themes::folder::watch(watched, cx));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    scroll_page(&mut ui, End::Bottom);
    ui.wait_until("the empty state", |window, _, _| {
        is_visible(window, "no-custom-themes")
    });
    ui.shot("empty");

    theme_file(&folder, "midnight.json", &midnight("#102030"));
    theme_file(&folder, "moss.json", MOSS);
    ui.poll(
        WAIT,
        "both themes",
        |ui| {
            settle(ui);
            ui.cx.update(|cx| {
                let themes = cx.global::<Themes>();
                themes.get("Midnight").is_some() && themes.get("Moss").is_some()
            })
        },
        Harness::labels_seen,
    );
    scroll_page(&mut ui, End::Bottom);
    ui.act(|window, _| {
        assert!(is_visible(window, "custom-theme-Midnight"));
        assert!(is_visible(window, "custom-theme-Moss"));
    });
    ui.shot("two-themes");

    let broken = "{\n  \"themes\": [\n    {\"name\": \"Oops\",}\n  ]\n}";
    theme_file(&folder, "broken.json", broken);
    ui.poll(
        WAIT,
        "the broken file",
        |ui| {
            settle(ui);
            broken_json(ui) == Some(true)
        },
        Harness::labels_seen,
    );
    ui.act(|window, _| assert!(is_visible(window, "open-theme-broken.json")));
    scroll_page(&mut ui, End::Bottom);
    ui.shot("broken");

    scroll_page(&mut ui, End::Top);
    open_palette(&mut ui, "change-dark-theme");
    ui.act(|window, _| assert!(is_visible(window, "customize-theme")));
    ui.shot("palette");
    ui.act(|window, cx| window.input("midnight", cx));
    press(&mut ui, "enter");
    ui.cx.advance_clock(Duration::from_secs(1));
    assert_eq!(saved(&mut ui).dark_theme, "Midnight");
    assert_eq!(background(&mut ui), color("#102030"), "its own background");
    ui.shot("extends");

    theme_file(&folder, "midnight.json", &midnight("#1b2a3a"));
    theme_file(&folder, "broken.json", &broken.replace(",}", "}"));
    ui.poll(
        WAIT,
        "the edits to show",
        |ui| {
            settle(ui);
            background(ui) == color("#1b2a3a") && broken_json(ui).is_none()
        },
        Harness::labels_seen,
    );
    scroll_page(&mut ui, End::Bottom);
    ui.shot("reloaded");

    // A tool rewrites the theme in use as Qt's QSaveFile does: a temporary
    // file beside it, read as nothing, then renamed over it, which alone
    // shows the new colors. No other theme or problem shows in between.
    let temporary = folder.join("midnight.json.Xq3fTz");
    std::fs::write(&temporary, midnight("#0d2a24")).expect("write the temporary file");
    for _ in 0..10 {
        assert_eq!(
            steady(&mut ui),
            color("#1b2a3a"),
            "the temporary file isn't read"
        );
    }
    std::fs::rename(&temporary, folder.join("midnight.json")).expect("rename it over");
    ui.poll(
        WAIT,
        "the rename to show",
        |ui| steady(ui) == color("#0d2a24"),
        Harness::labels_seen,
    );
}

/// Whether the folder offers a theme named `name`, once settled.
fn offers(ui: &mut Harness, name: &str) -> bool {
    settle(ui);
    ui.cx.update(|cx| cx.global::<Themes>().get(name).is_some())
}

/// The folder removed takes its themes; made again, it is read, and
/// watched: a theme saved in it later shows without a restart.
#[test]
fn a_themes_folder_made_again_is_watched() {
    let dir = tempfile::tempdir().expect("a config folder");
    let folder = dir.path().join("themes");
    let mut ui = Harness::start("themes-folder-again", Script::default());
    tall(&mut ui);
    let watched = folder.clone();
    ui.cx.update(|cx| themes::folder::watch(watched, cx));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    theme_file(&folder, "moss.json", MOSS);
    ui.poll(WAIT, "Moss", |ui| offers(ui, "Moss"), Harness::labels_seen);

    std::fs::remove_dir_all(&folder).expect("remove the folder");
    ui.poll(
        WAIT,
        "Moss gone",
        |ui| !offers(ui, "Moss"),
        Harness::labels_seen,
    );

    std::fs::create_dir(&folder).expect("make the folder again");
    theme_file(&folder, "moss.json", MOSS);
    ui.poll(
        WAIT,
        "Moss from the new folder",
        |ui| offers(ui, "Moss"),
        Harness::labels_seen,
    );
    theme_file(&folder, "midnight.json", &midnight("#102030"));
    ui.poll(
        WAIT,
        "Midnight saved in the new folder",
        |ui| offers(ui, "Midnight"),
        Harness::labels_seen,
    );
    scroll_page(&mut ui, End::Bottom);
    ui.act(|window, _| assert!(is_visible(window, "custom-theme-Midnight")));
}

/// Drags `path` over the import dialog's drop target, shooting `shot`
/// while it's over, then drops it.
fn drop_file(ui: &mut Harness, path: &Path, shot: Option<&str>) {
    let position = ui.bounds_of("theme-drop").center();
    let paths = ExternalPaths([path.to_owned()].into_iter().collect());
    let event = |event| PlatformInput::FileDrop(event);
    ui.act(|window, cx| {
        window.dispatch_event(event(FileDropEvent::Entered { position, paths }), cx);
    });
    if let Some(shot) = shot {
        ui.shot(shot);
    }
    ui.act(|window, cx| {
        window.dispatch_event(event(FileDropEvent::Submit { position }), cx);
    });
}

/// Import: a dropped file shows its theme and is added as a file in the
/// folder; a broken one says why and adds nothing; a pasted theme is
/// checked as it's typed, and added too.
#[test]
fn a_theme_file_is_imported_by_drop_or_paste() {
    let dir = tempfile::tempdir().expect("a config folder");
    let folder = dir.path().join("themes");
    let downloads = tempfile::tempdir().expect("a downloads folder");
    let paper = r##"{"themes": [{"name": "Paper", "extends": "rho Light", "colors": {"background": "#fbf7ee", "primary.background": "#9a6f00"}}]}"##;
    theme_file(downloads.path(), "paper.json", paper);
    let broken = "{\n  \"themes\": [\n    {\"name\": \"Oops\",}\n  ]\n}";
    theme_file(downloads.path(), "broken.json", broken);
    let mut ui = Harness::start("import-theme", Script::default());
    tall(&mut ui);
    let watched = folder.clone();
    ui.cx.update(|cx| themes::folder::watch(watched, cx));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    scroll_page(&mut ui, End::Bottom);
    let open = |ui: &mut Harness| {
        ui.click("import-theme");
        ui.wait_until("the import dialog", |window, _, _| {
            is_visible(window, "theme-drop")
        });
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
    };
    let picked = |ui: &mut Harness| {
        ui.wait_until("the file read", |window, _, _| {
            is_visible(window, "clear-theme-file")
        });
    };

    open(&mut ui);
    drop_file(&mut ui, &downloads.path().join("paper.json"), Some("drag"));
    picked(&mut ui);
    ui.shot("file");
    ui.click("add-theme");
    ui.wait_until("Paper on offer", |_, cx, _| {
        cx.global::<Themes>().get("Paper").is_some()
    });
    let added = std::fs::read_to_string(folder.join("paper.json"));
    assert_eq!(added.ok().as_deref(), Some(paper), "added as a file");
    assert_eq!(saved(&mut ui).light_theme, "rho Light", "added, not used");
    // Past the dialog's exit.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();

    open(&mut ui);
    drop_file(&mut ui, &downloads.path().join("broken.json"), None);
    picked(&mut ui);
    ui.shot("broken");
    // Pressed while disabled, which `click` would wait out.
    ui.act(|window, cx| window.click("add-theme", cx));
    let files = |dir: &Path| {
        let entries = std::fs::read_dir(dir).expect("the folder");
        let mut names: Vec<String> = entries
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    };
    assert_eq!(files(&folder), ["paper.json"], "nothing added");

    ui.click("clear-theme-file");
    ui.click("paste-theme");
    let ink = r##"{"themes": [{"name": "Ink", "extends": "rho Dark", "colors": {"background": "#14161c"}}]}"##;
    ui.act(|window, cx| window.input(ink, cx));
    ui.shot("paste");
    ui.click("add-theme");
    ui.wait_until("Ink on offer", |_, cx, _| {
        cx.global::<Themes>().get("Ink").is_some()
    });
}

/// A page's Import: a pasted theme goes to the server as it is, and one the
/// server refuses stays in the dialog, with why, to change and add again.
/// The page can open no folder, and with a server too old it adds nothing.
#[test]
fn a_page_adds_a_pasted_theme_through_its_server() {
    let mut ui = Harness::start("page-theme", Script::default());
    tall(&mut ui);
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    ui.cx.update(|cx| cx.set_global(ServerThemes(None)));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Appearance");
    scroll_page(&mut ui, End::Bottom);
    ui.act(|window, _| assert!(!is_visible(window, "import-theme")));
    ui.shot("old-server");

    let log = Rc::clone(&sent);
    let new = move |text| {
        log.borrow_mut().push(text);
        let added = match log.borrow().len() {
            1 => Err("the disk is full".to_owned()),
            _ => Ok(()),
        };
        futures::future::ready(added).boxed_local()
    };
    let new = ServerFolder {
        path: "/home/me/.config/rho-ui/themes".into(),
        add: Rc::new(new),
    };
    ui.cx.update(|cx| cx.set_global(ServerThemes(Some(new))));
    ui.frame();
    ui.act(|window, _| assert!(!is_visible(window, "open-themes-folder")));
    ui.shot("server-folder");
    ui.click("import-theme");
    ui.wait_until("the import dialog", |window, _, _| {
        is_visible(window, "paste-theme")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    let dir = tempfile::tempdir().expect("a folder");
    let large = dir.path().join("large.json");
    std::fs::write(&large, " ".repeat(MAX_THEME_BYTES + 1)).expect("a file");
    drop_file(&mut ui, &large, None);
    ui.wait_until("that it is too large", |window, _, _| {
        is_visible(window, "theme-file-problem-notice")
    });
    ui.shot("too-large");
    let (said, room) = ("theme-file-problem-notice", "theme-drop");
    assert!(ui.bounds_of(said).right() <= ui.bounds_of(room).right());
    ui.click("clear-theme-file");
    ui.click("paste-theme");
    ui.act(|window, cx| window.input(MOSS, cx));
    ui.shot("paste");
    ui.click("add-theme");
    ui.wait_until("why not", |window, _, _| {
        is_visible(window, "import-trouble-notice")
    });
    ui.shot("refused");
    ui.click("add-theme");
    ui.settle();
    // Past the dialog's exit.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.frame();
    ui.act(|window, _| assert!(!is_visible(window, "add-theme")));
    assert_eq!(*sent.borrow(), [MOSS, MOSS]);
}
