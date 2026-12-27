//! The Appearance page's custom themes group: Import… and Open folder in
//! its title, then a row for each theme in the folder, name first, and one
//! for each file that doesn't read, saying why in plain words. A page has
//! Import… alone, and says where the folder is.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    list::ListItem,
    setting::SettingItem,
    v_flex, ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StyleRefinement, Styled as _,
};

use super::appearance::{swatches, SWATCHES_PX};
use crate::{
    design::space,
    settings::Settings,
    themes::{self, custom::Problem, CustomFile, Offered, ServerThemes, Themes},
};

pub(super) mod import;

/// The group, as one item of an untitled, unboxed setting group.
pub(super) fn item(cx: &App) -> SettingItem {
    let names = cx.global::<Themes>().custom().iter().flat_map(|file| {
        std::iter::once(file.name.as_str())
            .chain(file.themes.iter().map(|theme| theme.name().as_ref()))
    });
    SettingItem::render(|options, _, cx| section(options.size(), cx)).keywords(
        ["custom themes", "import", "json", "folder"]
            .into_iter()
            .chain(names),
    )
}

/// The group, its buttons at the page's `size`.
fn section(size: Size, cx: &App) -> GroupBox {
    // As a page's section has its title, in from the rows' edge as they are.
    let title = h_flex()
        .w_full()
        .px_3()
        .py_1()
        .gap(space::SIBLING)
        .text_sm()
        .child(div().flex_1().font_semibold().child("Custom themes"))
        .children(buttons(size, cx));
    // The rows' own padding takes them in to Kit's labels and controls: the
    // box adds only a part's space.
    GroupBox::new()
        .id("custom-themes")
        .fill()
        .content_style(StyleRefinement::default().p(space::PART))
        .child(title)
        .child(rows(size, cx))
        .children(on_server(cx))
}

/// Import… and Open folder at `size`, where there's a folder: a page can't
/// open the server's.
fn buttons(size: Size, cx: &App) -> Option<impl IntoElement> {
    let folder = themes::watched(cx).map(std::path::Path::to_owned);
    let server = cx.try_global::<ServerThemes>();
    if folder.is_none() && server.is_none_or(|server| server.0.is_none()) {
        return None;
    }
    let open_folder = folder.map(|folder| {
        Button::new("open-themes-folder")
            .ghost()
            .with_size(size)
            .icon(Lucide::FolderOpen)
            .label("Open folder")
            .on_click(move |_, _, cx| cx.open_with_system(&folder))
    });
    Some(
        h_flex()
            .gap(space::SIBLING)
            .child(
                Button::new("import-theme")
                    .outline()
                    .with_size(size)
                    .icon(Lucide::Upload)
                    .label("Import…")
                    .on_click(|_, window, cx| import::open(window, cx)),
            )
            .children(open_folder),
    )
}

/// In a page, how to do what it can't.
fn on_server(cx: &App) -> Option<impl IntoElement> {
    let server = cx.try_global::<ServerThemes>()?;
    let how = match &server.0 {
        Some(folder) => format!(
            "To edit a theme, open {} on the computer running rho-ui serve.",
            folder.path
        ),
        None => "Update Rho UI on the computer running rho-ui serve to add themes here.".to_owned(),
    };
    // A row's inset, as Kit's ListItem pads the theme rows.
    Some(div().px_3().py_1().child(detail(how, cx)))
}

fn rows(size: Size, cx: &App) -> AnyElement {
    let files = cx.global::<Themes>().custom();
    if files.is_empty() {
        let muted = cx.theme().muted_foreground;
        // A row's inset, as Kit's ListItem pads the theme rows.
        return h_flex()
            .id("no-custom-themes")
            .test_support()
            .px_3()
            .py_1()
            .gap(space::SIBLING)
            .text_sm()
            .text_color(muted)
            .child(Icon::new(Lucide::File).small().flex_shrink_0())
            .child("No custom themes")
            .into_any_element();
    }
    let rows = files.iter().flat_map(|file| match &file.problem {
        Some(problem) => vec![problem_row(file, problem, size, cx)],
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
                theme_row(file, theme, warnings, size, cx)
            })
            .collect(),
    });
    v_flex().children(rows).into_any_element()
}

/// A theme's row: swatches, its name, its file; whether it's in use; and
/// `warnings`, what in the file was passed over.
fn theme_row(
    file: &CustomFile,
    theme: &Offered,
    warnings: &[String],
    size: Size,
    cx: &App,
) -> ListItem {
    let in_use = cx.global::<Settings>().theme(theme.mode()) == theme.name().as_ref();
    let skipped = (!warnings.is_empty()).then(|| {
        beside_swatches(
            div(),
            detail(format!("Skipped: {}.", warnings.join("; ")), cx),
        )
    });
    let line = h_flex()
        .gap(space::SIBLING)
        .child(swatches(theme.look))
        .child(div().text_sm().truncate().child(theme.name().clone()))
        .child(file_name(file, cx));
    row(
        format!("custom-theme-{}", theme.name()),
        v_flex().gap_0p5().child(line).children(skipped),
        file,
        in_use.then_some("In use"),
        size,
        cx,
    )
}

/// A file that doesn't read: the themes it still offers, or its name, and
/// `problem` in plain words.
fn problem_row(file: &CustomFile, problem: &Problem, size: Size, cx: &App) -> ListItem {
    let names: Vec<&str> = file
        .themes
        .iter()
        .map(|theme| theme.name().as_ref())
        .collect();
    let title = if names.is_empty() {
        div().text_sm().child(file.name.clone())
    } else {
        h_flex()
            .gap(space::SIBLING)
            .child(div().text_sm().child(names.join(", ")))
            .child(file_name(file, cx))
    };
    let why = problem.to_string();
    let icon = Icon::new(Lucide::TriangleAlert)
        .small()
        .mt_0p5()
        .text_color(cx.theme().warning);
    let body = beside_swatches(icon, v_flex().gap_0p5().child(title).child(detail(why, cx)));
    row(
        format!("theme-problem-{}", file.name),
        body,
        file,
        None,
        size,
        cx,
    )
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
        .gap(space::SIBLING)
        .child(div().w(px(SWATCHES_PX)).flex_none().child(slot))
        .child(div().min_w_0().child(body))
}

/// A row with `body`, then `status` ("In use") and the button that opens
/// `file`, as clicking the row does. The two share one trailing lane, so
/// they center together on a row of any height.
fn row(
    id: String,
    body: impl IntoElement,
    file: &CustomFile,
    status: Option<&'static str>,
    size: Size,
    cx: &App,
) -> ListItem {
    let muted = cx.theme().muted_foreground;
    // Inside the box's part of padding, its corners nest in the box's.
    let item = ListItem::new(SharedString::from(id))
        .rounded(cx.theme().radius_tokens().sm)
        .gap_x(space::GROUP)
        .child(body);
    let path = themes::watched(cx).map(|folder| folder.join(&file.name));
    let button = SharedString::from(format!("open-theme-{}", file.name));
    let lane = status.is_some() || path.is_some();
    item.when_some(path.clone(), |item, open| {
        item.on_click(move |_, _, cx| cx.open_with_system(&open))
    })
    // An empty lane would still take its gap from the body.
    .when(lane, |item| {
        item.suffix(move |_, _| {
            h_flex()
                .gap(space::SIBLING)
                .children(status.map(|status| div().text_xs().text_color(muted).child(status)))
                .children(path.clone().map(|path| {
                    Button::new(button.clone())
                        .ghost()
                        .with_size(size)
                        .icon(Lucide::ExternalLink)
                        .accessibility_label("Open in your editor")
                        .tooltip("Open in your editor")
                        .on_click(move |_, _, cx| {
                            // The row opens the file too.
                            cx.stop_propagation();
                            cx.open_with_system(&path);
                        })
                }))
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
