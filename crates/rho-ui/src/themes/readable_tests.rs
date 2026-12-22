//! Whether the bundled themes can be read: the contrast of their text on
//! everything rho-ui draws it on.

use gpui_kit::component::Theme;
use gpui_kit::{Hsla, Rgba};

use super::Themes;

/// WCAG's least contrast for text of a normal size (success criterion 1.4.3).
const READABLE: f32 = 4.5;

/// The least a selected row's background differs from the list's. rho Light's
/// own open sidebar row, the faintest of rho-ui's own, is at 1.13.
const STANDS_OUT: f32 = 1.1;

/// The opacity Kit draws a sidebar's section headings at
/// (gpui-component 0.13.0's `sidebar/group.rs`).
const HEADING: f32 = 0.7;

/// The tint of its own color behind a session card that asks
/// (`transcript/child_card.rs`).
const ASKS_TINT: f32 = 0.08;

/// The tint of its own color behind a lit Delete in a menu (gpui-component
/// 0.13.0's `menu/menu_item.rs`).
const MENU_TINT: f32 = 0.12;

/// A background, opaque, and what it is called when text on it fails.
type Ground = (&'static str, Hsla);

/// The contrast of two opaque colors, as WCAG 2 defines it.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let luminance = |color: Hsla| {
        let Rgba { r, g, b, .. } = color.to_rgb();
        let linear = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The sidebar with nothing, the pointer and the open session on a row.
fn sidebar_rows(theme: &Theme) -> [Ground; 3] {
    let accent = theme.sidebar_accent;
    let sidebar = theme.background.blend(theme.sidebar);
    [
        ("the sidebar", sidebar),
        ("a hovered sidebar row", sidebar.blend(accent.opacity(0.5))),
        ("the open sidebar row", sidebar.blend(accent)),
    ]
}

/// What status words are drawn on, and muted text too.
fn grounds(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    let popover = page.blend(theme.popover);
    let group = page.blend(theme.group_box);
    // A hovered ghost button's fill, as Kit draws it.
    let ghost = if theme.is_dark() {
        theme.accent.opacity(0.5)
    } else {
        theme.accent
    };
    let [sidebar, hovered, open] = sidebar_rows(theme);
    vec![
        ("the page", page),
        ("a popover", popover),
        ("a settings group", group),
        ("the title bar", page.blend(theme.title_bar)),
        ("a card", page.blend(theme.secondary)),
        ("a code block", page.blend(theme.muted)),
        ("a selected row", page.blend(theme.list_active)),
        ("a popover's selected row", popover.blend(theme.list_active)),
        ("a hovered row", page.blend(theme.list_hover)),
        ("a popover's hovered row", popover.blend(theme.list_hover)),
        (
            "the selected machine's row",
            group.blend(theme.secondary_active),
        ),
        ("a hovered button", page.blend(ghost)),
        ("a group's hovered button", group.blend(ghost)),
        ("a hovered button in the sidebar", sidebar.1.blend(ghost)),
        ("a hovered button on the open row", open.1.blend(ghost)),
        sidebar,
        hovered,
        open,
    ]
}

/// What only muted text, such as a shortcut or a placeholder, is drawn on.
fn muted_grounds(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    let popover = page.blend(theme.popover);
    let lit = popover.blend(theme.accent);
    let input = theme.input_background();
    vec![
        ("a menu's lit row", lit),
        ("a shortcut", popover.blend(theme.muted)),
        ("a shortcut on a lit row", lit.blend(theme.muted)),
        ("a field", page.blend(input)),
        ("a popover's field", popover.blend(input)),
        ("a group's field", page.blend(theme.group_box).blend(input)),
        ("a card's field", page.blend(theme.secondary).blend(input)),
        ("the sidebar's field", sidebar_rows(theme)[0].1.blend(input)),
    ]
}

/// What Delete and Remove buttons are drawn on, at rest and hovered.
fn delete_buttons(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    [page, page.blend(theme.popover), page.blend(theme.group_box)]
        .into_iter()
        .flat_map(|under| {
            [
                ("the button", under.blend(theme.button_danger)),
                ("the hovered button", under.blend(theme.button_danger_hover)),
            ]
        })
        .collect()
}

/// Every text `theme` draws too faint, one line each.
fn faint(theme: &Theme) -> Vec<String> {
    let grounds = grounds(theme);
    let mut drawn: Vec<(&str, Hsla, Vec<Ground>)> = vec![
        (
            "muted text",
            theme.muted_foreground,
            [grounds.clone(), muted_grounds(theme)].concat(),
        ),
        (
            "sidebar text",
            theme.sidebar_foreground,
            sidebar_rows(theme).to_vec(),
        ),
        (
            "a sidebar heading",
            theme.sidebar_foreground.opacity(HEADING),
            vec![sidebar_rows(theme)[0]],
        ),
        (
            "Delete",
            theme.button_danger_foreground,
            delete_buttons(theme),
        ),
    ];
    let popover = theme.background.blend(theme.popover);
    for (name, color) in [
        ("warning", theme.warning),
        ("success", theme.success),
        ("danger", theme.danger),
        ("blue", theme.blue),
        ("green", theme.green),
        ("red", theme.red),
    ] {
        let tints = [
            (
                "its own tint",
                theme.background.blend(color.opacity(ASKS_TINT)),
            ),
            ("a lit menu item", popover.blend(color.opacity(MENU_TINT))),
        ];
        drawn.push((name, color, [grounds.clone(), tints.to_vec()].concat()));
    }
    drawn
        .into_iter()
        .flat_map(|(text, color, grounds)| {
            grounds.into_iter().filter_map(move |(ground, under)| {
                let ratio = contrast(under.blend(color), under);
                (ratio < READABLE).then(|| format!("{text} on {ground}: {ratio:.2}"))
            })
        })
        .collect()
}

/// In every bundled theme, muted, status and sidebar text and Delete reach
/// [`READABLE`] on what they are drawn on, lit rows included; muted text
/// stays fainter than the text it is set back from; and a selected row
/// stands out from its list. A theme file copied anew from Kit brings its
/// faint colors back without a word otherwise.
#[test]
fn bundled_themes_are_readable() {
    let mut problems = Vec::new();
    for offered in &Themes::bundled().list {
        let mut theme = Theme::default();
        theme.apply_config(&offered.config);
        let name = offered.name();
        problems.extend(
            faint(&theme)
                .into_iter()
                .map(|line| format!("{name}: {line}")),
        );

        let page = theme.background;
        let (main, muted) = (
            contrast(theme.foreground, page),
            contrast(theme.muted_foreground, page),
        );
        if main <= muted {
            problems.push(format!("{name}: main text {main:.2}, muted {muted:.2}"));
        }

        let popover = page.blend(theme.popover);
        let [sidebar, _, open] = sidebar_rows(&theme);
        for (list, under, row) in [
            ("a page's list", page, page.blend(theme.list_active)),
            ("a popover", popover, popover.blend(theme.list_active)),
            ("the sidebar", sidebar.1, open.1),
        ] {
            let ratio = contrast(row, under);
            if ratio < STANDS_OUT {
                problems.push(format!("{name}: the selected row in {list}: {ratio:.3}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
