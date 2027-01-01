//! A project's own icon in place of its initials (`project_icon.rs`),
//! wherever its badge shows: the sidebar's rows, the title bar, the
//! filter's menu and chips, and the new-session picker.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use gpui_kit::component::{Theme, ThemeMode};
use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::{ExtendedColorType, ImageFormat, Rgba, RgbaImage};

use rho_ui_core::project_icon::{ProjectIcon, MAX_BYTES};

use super::*;

/// A black mark on nothing, which shows only its border on a dark theme.
const GLYPH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 20V4h4l8 10V4h4v16h-4L8 10v10z" fill="#000"/></svg>"##;

/// A mark drawn dark on a light theme and light on a dark one.
const THEMED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><style>.disc{fill:#1f2328} @media (prefers-color-scheme: dark){.disc{fill:#f0f6fc}}</style><circle class="disc" cx="16" cy="16" r="15"/><path d="M10 17l4 4 8-9" stroke="#2da44e" stroke-width="3" fill="none"/></svg>"##;

/// A white tile a thousand pixels square, which shows only its border on
/// a light theme.
const TILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><rect width="1000" height="1000" rx="200" fill="#fff"/><path d="M250 750L500 250L750 750z" fill="#6965db"/></svg>"##;

/// A PNG: a disc fading out from its middle.
fn png() -> Vec<u8> {
    let image = RgbaImage::from_fn(256, 256, |x, y| {
        let (dx, dy) = (f64::from(x) - 128., f64::from(y) - 128.);
        let reach = (dx.hypot(dy) / 128.).min(1.);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a share of 255"
        )]
        let alpha = ((1. - reach) * 255.) as u8;
        Rgba([232, 121, 49, alpha])
    });
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("a PNG encodes");
    bytes
}

/// An ICO of a red square at 16 px, a blue one at 32 and a green one at
/// 64: which shows says which image the badge drew.
fn ico() -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = [
        (16, [220, 38, 38, 255]),
        (32, [37, 99, 235, 255]),
        (64, [22, 163, 74, 255]),
    ]
    .into_iter()
    .map(|(side, color)| {
        (
            side,
            RgbaImage::from_pixel(side, side, Rgba(color)).into_raw(),
        )
    })
    .collect();
    let frames: Vec<IcoFrame<'_>> = images
        .iter()
        .map(|(side, pixels)| {
            IcoFrame::as_png(pixels, *side, *side, ExtendedColorType::Rgba8)
                .expect("a frame encodes")
        })
        .collect();
    let mut bytes = Vec::new();
    IcoEncoder::new(&mut bytes)
        .encode_images(&frames)
        .expect("an ICO encodes");
    bytes
}

/// An icon file: where it is in its project, and its bytes.
type IconFile = (&'static str, Vec<u8>);

/// The projects, oldest first, each with the icon file it holds, if any:
/// one of each format, a mark for each theme to lose, one too big to
/// read, and two with none.
fn projects() -> Vec<(&'static str, Option<IconFile>)> {
    let rho_ui = include_bytes!("../../../../assets/icon.svg").to_vec();
    vec![
        ("glyph", Some(("assets/logo.svg", GLYPH.into()))),
        ("themed", Some(("public/favicon.svg", THEMED.into()))),
        ("kuka-policy-deployment", None),
        ("tile", Some(("app/icon.svg", TILE.into()))),
        ("pixels", Some(("assets/icon.png", png()))),
        ("legacy", Some(("favicon.ico", ico()))),
        ("huge", Some(("favicon.svg", Vec::new()))),
        ("rho", None),
        ("rho-ui", Some(("assets/icon.svg", rho_ui))),
    ]
}

/// Lays out [`projects`] in `root`, the huge one's icon a byte over the
/// cap, and returns each project's folder.
fn lay_out(root: &Path) -> Vec<PathBuf> {
    projects()
        .into_iter()
        .map(|(name, icon)| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).expect("a project folder");
            if let Some((file, bytes)) = icon {
                let path = dir.join(file);
                std::fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
                std::fs::write(&path, bytes).expect("the icon");
                if name == "huge" {
                    std::fs::File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|file| file.set_len(MAX_BYTES + 1))
                        .expect("the icon grows");
                }
            }
            dir
        })
        .collect()
}

/// An element ID made at run time, as `Harness::click` takes them.
fn id(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn set_theme(ui: &mut Harness, mode: ThemeMode) {
    ui.act(|window, cx| Theme::change(mode, Some(window), cx));
}

/// Chooses `projects` in the filter's menu, shots the menu, closes it and
/// shots the chips, then clears the filter.
fn shot_filter(ui: &mut Harness, projects: &[&Path], theme: &str) {
    ui.click("sidebar-filter");
    ui.wait_until("the filter's menu", |window, _, _| {
        is_visible(window, "sidebar-filter-menu")
    });
    for project in projects {
        ui.click(id(format!("filter-project-local:{}", project.display())));
    }
    ui.shot(&format!("{theme}-filter-menu"));
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("the chips", |window, _, _| {
        is_visible(window, "sidebar-filter-chips") && !is_visible(window, "sidebar-filter-menu")
    });
    ui.shot(&format!("{theme}-filter-chips"));
    ui.click("sidebar-filter");
    ui.wait_until("the filter's menu", |window, _, _| {
        is_visible(window, "sidebar-filter-menu")
    });
    ui.click("sidebar-filter-clear");
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_until("no chips", |window, _, _| {
        !is_visible(window, "sidebar-filter-chips") && !is_visible(window, "sidebar-filter-menu")
    });
}

/// Projects whose root holds an icon file T3 Code looks for show it in
/// their badges, an SVG, a PNG and an ICO alike, in each theme; the rest,
/// and one too big to read, show their initials, the too big one saying
/// why on hover. Screenshots show each place a badge is.
#[test]
fn a_project_shows_its_own_icon_in_place_of_its_initials() {
    let root = tempfile::tempdir().expect("a folder of projects");
    let root = platform::canonicalize(root.path()).expect("the folder");
    let dirs = lay_out(&root);
    let daemon = FakeDaemon::start(Script::default());
    for (ix, dir) in dirs.iter().enumerate() {
        let name = dir.file_name().expect("a name").to_string_lossy();
        daemon.save_session(&format!("p{ix}"), dir, &format!("Work in {name}"));
    }
    let machines = Machines {
        projects: Projects::of(dirs.iter().cloned()),
        ..Machines::default()
    };
    let mut ui = Harness::open_with("project-icons", daemon.target(), Some(daemon), machines);
    let newest = id(format!("session-local-p{}", dirs.len() - 1));
    ui.wait_until("the newest session", |window, _, _| {
        is_visible(window, newest)
    });

    let expected: Vec<Option<(&str, bool)>> = projects()
        .into_iter()
        .map(|(name, icon)| icon.map(|(file, _)| (file, name != "huge")))
        .collect();
    let read = |cx: &App, app: &RhoApp| -> Vec<Option<(&'static str, bool)>> {
        dirs.iter()
            .map(|dir| {
                app.project_icon(&Place::local(dir.clone()), cx)
                    .map(|icon| match icon {
                        ProjectIcon::Read(file) => (file.file, true),
                        ProjectIcon::TooBig { file, .. } => (file, false),
                    })
            })
            .collect()
    };
    ui.wait_until("every project's icon read", |_, cx, app| {
        read(cx, app) == expected
    });

    set_theme(&mut ui, ThemeMode::Dark);
    ui.click(newest);
    ui.wait_until("its title bar", |window, _, _| {
        is_visible(window, "title-projects")
    });
    ui.shot("dark");
    let chosen = [dirs[0].as_path(), dirs[1].as_path(), dirs[2].as_path()];
    shot_filter(&mut ui, &chosen, "dark");

    ui.choose_new("Session");
    ui.wait_until("the project window", |window, _, _| {
        is_visible(window, "project-picker")
    });
    // Past the window's fade.
    ui.settle();
    ui.shot("dark-picker");
    ui.act(|window, cx| window.within("project-picker").hover("badge-HE", cx));
    // Past the tooltip's delay.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("dark-too-big");

    set_theme(&mut ui, ThemeMode::Light);
    ui.shot("light-picker");
    ui.click(newest);
    ui.wait_until("its title bar", |window, _, _| {
        is_visible(window, "title-projects")
    });
    ui.shot("light");
    shot_filter(&mut ui, &chosen, "light");
}
