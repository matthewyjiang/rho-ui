//! Whether the bundled themes can be read: the contrast of their text on
//! everything rho-ui draws it on.

use gpui_kit::component::Theme;
use gpui_kit::Hsla;

use crate::right_panel::BrowserSurface;

use super::{match_colors::contrast, MatchColors, Themes, OWN};

/// WCAG's least contrast for text of a normal size (success criterion 1.4.3).
const READABLE: f32 = 4.5;

/// The least a selected row's background differs from the list's. rho Light's
/// own open sidebar row, the faintest of rho-ui's own, is at 1.13.
const STANDS_OUT: f32 = 1.1;

/// The opacity Kit draws a sidebar's section headings at
/// (gpui-component 1.1.0's `sidebar/group.rs`).
const HEADING: f32 = 0.7;

/// The tint of its own color behind a session card that asks
/// (`transcript/child_card.rs`).
const ASKS_TINT: f32 = 0.08;

/// The tint of its own color behind a lit Delete in a menu (gpui-component
/// 1.1.0's `menu/menu_item.rs`).
const MENU_TINT: f32 = 0.12;

/// The opacity of the border color that fills a hovered outline button
/// (gpui-component 1.1.0's `button/button.rs`, `outline_background`).
const OUTLINE_HOVER: f32 = 0.5;

/// The least find's current match differs from the others in a borrowed
/// theme. Before it had a color of its own, 1.05 to 1.09 in rho-ui's.
const FIND_APART: f32 = 1.6;

/// A background, opaque, and what it is called when text on it fails.
type Ground = (&'static str, Hsla);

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
        (
            "a hovered outline button",
            page.blend(theme.input.opacity(OUTLINE_HOVER)),
        ),
        ("the sidebar's field", sidebar_rows(theme)[0].1.blend(input)),
    ]
}

/// What an unselected tab's label is drawn on: what holds its bar.
fn tab_grounds(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    [page, page.blend(theme.popover), page.blend(theme.group_box)]
        .into_iter()
        .map(|under| ("a tab bar", under))
        .collect()
}

/// What a button's label is drawn on.
fn button_grounds(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    vec![
        ("the page", page),
        ("a filled button", page.blend(theme.secondary)),
        (
            "the selected machine's row",
            page.blend(theme.group_box).blend(theme.secondary_active),
        ),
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

/// What outlined Remove and Unlink buttons are drawn on, at rest and
/// hovered (gpui-component 1.1.0's `button/button.rs`,
/// `outline_background`).
fn outlined_delete_buttons(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    [page, page.blend(theme.group_box)]
        .into_iter()
        .flat_map(|under| {
            [
                (
                    "the outlined button",
                    under.blend(theme.danger.opacity(0.1)),
                ),
                (
                    "the hovered outlined button",
                    under.blend(theme.danger_hover.opacity(0.2)),
                ),
            ]
        })
        .collect()
}

/// What Hand back is drawn on, at rest, hovered and pressed: the Browser
/// panel's toolbar with one tab, and with more.
fn hand_back(theme: &Theme) -> Vec<Ground> {
    let page = theme.background;
    [page, page.blend(theme.tab_active)]
        .into_iter()
        .flat_map(|under| {
            BrowserSurface::HAND_BACK_TINTS
                .map(|tint| ("its button", under.blend(theme.success.opacity(tint))))
        })
        .collect()
}

/// Kit 1.1.0's `diff/mod.rs` tints each changed line, then changed words again.
/// Comments and text on the stronger word tint may be quieter, at 3 to 1.
fn check_code(theme: &Theme, mut check: impl FnMut(&str, Hsla, &str, Hsla, f32)) {
    let page = theme.background;
    let style = &theme.highlight_theme.style;
    let editor = page.blend(
        style
            .editor_background
            .unwrap_or_else(|| theme.input_background()),
    );
    let mut grounds = vec![
        ("the page", page, READABLE),
        ("a code block", page.blend(theme.muted), READABLE),
        ("a file", editor, READABLE),
    ];
    if let Some(active) = style.editor_active_line {
        grounds.push(("the current line", editor.blend(active), READABLE));
    }
    for (sign, color, line, word) in [
        ("+", theme.success, "an added line", "an added word"),
        ("−", theme.danger, "a removed line", "a removed word"),
    ] {
        let fill = page.blend(color.opacity(0.12));
        check(sign, color, line, fill, READABLE);
        check(
            "a line number",
            theme.muted_foreground,
            line,
            fill,
            READABLE,
        );
        grounds.push((line, fill, READABLE));
        grounds.push((word, fill.blend(color.opacity(0.3)), 3.));
    }
    let tokens = crate::highlight::token_names();
    for (ground, under, least) in grounds {
        check("plain code", theme.foreground, ground, under, least);
        for &token in &tokens {
            if let Some(color) = style.syntax.style(token).and_then(|style| style.color) {
                let floor = if token.starts_with("comment") {
                    3.
                } else {
                    least
                };
                check(token, color, ground, under, floor);
            }
        }
    }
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
        ("a tab", theme.tab_foreground, tab_grounds(theme)),
        (
            "a button's label",
            theme.secondary_foreground,
            button_grounds(theme),
        ),
        (
            "Delete",
            theme.button_danger_foreground,
            delete_buttons(theme),
        ),
        ("Remove", theme.danger, outlined_delete_buttons(theme)),
        ("Hand back", theme.success, hand_back(theme)),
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
    let page = theme.background;
    for (text, color) in [
        ("a link", theme.link),
        ("a hovered link", theme.link_hover),
        ("a pressed link", theme.link_active),
    ] {
        drawn.push((text, color, vec![("the page", page)]));
    }
    drawn.push((
        "inline code",
        theme.foreground,
        vec![("its fill", page.blend(theme.accent))],
    ));
    let mut problems = Vec::new();
    let mut check = |text: &str, color: Hsla, ground: &str, under: Hsla, least: f32| {
        let ratio = contrast(under.blend(color), under);
        if ratio < least {
            problems.push(format!("{text} on {ground}: {ratio:.2}"));
        }
    };
    for (text, color, grounds) in drawn {
        for (ground, under) in grounds {
            check(text, color, ground, under, READABLE);
        }
    }
    check_code(theme, check);
    problems
}

/// Code (except comments and changed words), links and UI text reach
/// [`READABLE`] on what they are drawn on, lit rows included; muted text
/// stays fainter than main text and buttons; a selected settings page
/// or tab is no fainter than its neighbours; and a selected row stands out
/// from its list. A theme file copied anew from Kit brings its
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
        let on_page = |text| contrast(text, page);
        let muted = on_page(theme.muted_foreground);
        for (text, color) in [
            ("main text", theme.foreground),
            ("a button's label", theme.secondary_foreground),
        ] {
            let ratio = on_page(color);
            if ratio <= muted {
                problems.push(format!("{name}: {text} {ratio:.2}, muted text {muted:.2}"));
            }
        }
        if theme.sidebar_accent_foreground != theme.sidebar_foreground {
            problems.push(format!("{name}: the selected settings page changes color"));
        }
        if on_page(theme.tab_active_foreground) < on_page(theme.tab_foreground) {
            problems.push(format!("{name}: the selected tab is the faintest"));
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

/// In every bundled theme, main text reads on find's current match, main and
/// muted text on the others, and the current one stands apart from them: by
/// WCAG's 3 to 1 in rho-ui's own themes. A borrowed theme's softer text
/// leaves less room, so there it is by [`FIND_APART`], and by its hue.
#[test]
fn finds_current_match_stands_out() {
    let mut problems = Vec::new();
    for offered in &Themes::bundled().list {
        let mut theme = Theme::default();
        theme.apply_config(&offered.config);
        let name = offered.name();
        let MatchColors { current, other } = MatchColors::of(&theme);
        let own = OWN.contains(&name.as_ref());
        let apart = if own { 3. } else { FIND_APART };
        for (what, a, b, least) in [
            (
                "text on the current match",
                theme.foreground,
                current,
                READABLE,
            ),
            ("text on another match", theme.foreground, other, READABLE),
            (
                "muted text on another match",
                theme.muted_foreground,
                other,
                READABLE,
            ),
            ("the current match from the others", current, other, apart),
            (
                "the current match from the page",
                current,
                theme.background,
                apart,
            ),
        ] {
            let ratio = contrast(a, b);
            if ratio < least {
                problems.push(format!("{name}: {what}: {ratio:.2}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
