//! The Appearance page's custom themes group: Import… and Open folder in
//! its title, then a row for each theme in the folder, name first, and one
//! for each file that doesn't read, saying why in plain words.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    list::ListItem,
    setting::SettingItem,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, px, AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _,
};

use super::appearance::{swatches, SWATCHES_PX};
use crate::{
    settings::Settings,
    themes::{self, custom::Problem, CustomFile, Offered, Themes},
};

#[cfg(not(target_family = "wasm"))]
pub(super) mod import;

/// The group, as one item of an untitled, unboxed setting group.
pub(super) fn item() -> SettingItem {
    SettingItem::render(|_, _, cx| section(cx)).keywords([
        "custom themes",
        "import",
        "json",
        "folder",
    ])
}

fn section(cx: &App) -> GroupBox {
    // Kit's setting group takes a title as text only: this draws Kit's group
    // box itself, to have the buttons in its title.
    let title = h_flex()
        .w_full()
        .gap_1()
        .child(div().flex_1().child("Custom themes"))
        .children(buttons(cx));
    GroupBox::new()
        .id("custom-themes")
        .fill()
        .title(title)
        .footer(about(cx))
        .child(rows(cx))
}

/// Where the files are: the folder being watched.
#[cfg(not(target_family = "wasm"))]
fn about(cx: &App) -> String {
    let home = rho_ui_core::platform::home_dir();
    match themes::watched(cx) {
        Some(path) => format!(
            "GPUI Kit theme files in {}. Saving one shows the change.",
            crate::workspaces::tilde(path, home.as_deref())
        ),
        None => "Set HOME to have a themes folder.".to_owned(),
    }
}

#[cfg(target_family = "wasm")]
fn about(_: &App) -> String {
    "GPUI Kit theme files in the themes folder on rho-ui serve's machine, read when the page opens."
        .to_owned()
}

/// Import… and Open folder, where there's a folder.
#[cfg(not(target_family = "wasm"))]
fn buttons(cx: &App) -> Option<impl IntoElement> {
    let folder = themes::watched(cx)?.to_owned();
    Some(
        h_flex()
            .gap_1()
            .child(
                Button::new("import-theme")
                    .ghost()
                    .small()
                    .icon(Lucide::Upload)
                    .label("Import…")
                    .on_click(|_, window, cx| import::open(window, cx)),
            )
            .child(
                Button::new("open-themes-folder")
                    .ghost()
                    .small()
                    .icon(Lucide::FolderOpen)
                    .label("Open folder")
                    .on_click(move |_, _, cx| cx.open_with_system(&folder)),
            ),
    )
}

#[cfg(target_family = "wasm")]
fn buttons(_: &App) -> Option<gpui_kit::Div> {
    None
}

fn rows(cx: &App) -> AnyElement {
    let files = cx.global::<Themes>().custom();
    if files.is_empty() {
        let muted = cx.theme().muted_foreground;
        return h_flex()
            .id("no-custom-themes")
            .test_support()
            .gap_2()
            .text_sm()
            .text_color(muted)
            .child(Icon::new(Lucide::File).small())
            .child("No custom themes yet. Import a GPUI Kit theme file, or put one in the folder.")
            .into_any_element();
    }
    let rows = files.iter().flat_map(|file| match &file.problem {
        Some(problem) => vec![problem_row(file, problem, cx)],
        None => file
            .themes
            .iter()
            .enumerate()
            .map(|(index, theme)| {
                // What the file passed over, on its first theme's row.
                let warnings = if index == 0 {
                    file.warnings.as_slice()
                } else {
                    &[]
                };
                theme_row(file, theme, warnings, cx)
            })
            .collect(),
    });
    v_flex().children(rows).into_any_element()
}

/// A theme's row: swatches, its name, its file; whether it's in use; and
/// `warnings`, what in the file was passed over.
fn theme_row(file: &CustomFile, theme: &Offered, warnings: &[String], cx: &App) -> ListItem {
    let muted = cx.theme().muted_foreground;
    let in_use = cx.global::<Settings>().theme(theme.mode()) == theme.name().as_ref();
    let skipped = (!warnings.is_empty()).then(|| {
        beside_swatches(
            div(),
            detail(format!("Skipped: {}.", warnings.join("; ")), cx),
        )
    });
    let line = h_flex()
        .gap_2()
        .child(swatches(theme.look))
        .child(div().text_sm().truncate().child(theme.name().clone()))
        .child(file_name(file, cx))
        .child(div().flex_1())
        .children(in_use.then(|| div().text_xs().text_color(muted).child("In use")));
    row(
        format!("custom-theme-{}", theme.name()),
        v_flex().gap_0p5().child(line).children(skipped),
        file,
        cx,
    )
}

/// A file that doesn't read: the themes it still offers, or its name, and
/// `problem` in plain words.
fn problem_row(file: &CustomFile, problem: &Problem, cx: &App) -> ListItem {
    let names: Vec<&str> = file
        .themes
        .iter()
        .map(|theme| theme.name().as_ref())
        .collect();
    let title = if names.is_empty() {
        div().text_sm().child(file.name.clone())
    } else {
        h_flex()
            .gap_2()
            .child(div().text_sm().child(names.join(", ")))
            .child(file_name(file, cx))
    };
    let why = if names.is_empty() {
        problem.to_string()
    } else {
        format!("{problem} Showing the last version that read.")
    };
    let icon = Icon::new(Lucide::TriangleAlert)
        .small()
        .mt_0p5()
        .text_color(cx.theme().warning);
    let body = beside_swatches(icon, v_flex().gap_0p5().child(title).child(detail(why, cx)));
    row(format!("theme-problem-{}", file.name), body, file, cx)
}

/// `body` after `slot`, which takes the swatches' place, so `body` lines up
/// with the theme names.
#[expect(
    clippy::disallowed_methods,
    reason = "the slot is as wide as the swatches, which are drawn in pixels"
)]
fn beside_swatches(slot: impl IntoElement, body: impl IntoElement) -> Div {
    h_flex()
        .items_start()
        .gap_2()
        .child(div().w(px(SWATCHES_PX)).flex_none().child(slot))
        .child(div().min_w_0().child(body))
}

/// A row with `body`; clicking it, or the button at its end, opens `file`.
fn row(id: String, body: impl IntoElement, file: &CustomFile, cx: &App) -> ListItem {
    let item = ListItem::new(SharedString::from(id))
        .rounded(cx.theme().radius)
        .child(body);
    let Some(path) = themes::watched(cx).map(|folder| folder.join(&file.name)) else {
        return item;
    };
    let button = SharedString::from(format!("open-theme-{}", file.name));
    let open = path.clone();
    item.on_click(move |_, _, cx| cx.open_with_system(&open))
        .suffix(move |_, _| {
            let path = path.clone();
            Button::new(button.clone())
                .ghost()
                .small()
                .icon(Lucide::ExternalLink)
                .tooltip("Open in your editor")
                .on_click(move |_, _, cx| {
                    // The row opens the file too.
                    cx.stop_propagation();
                    cx.open_with_system(&path);
                })
        })
}

fn file_name(file: &CustomFile, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .flex_none()
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(cx.theme().muted_foreground)
        .child(file.name.clone())
}

fn detail(text: String, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}
