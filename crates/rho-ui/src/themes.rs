//! The themes rho-ui offers: its own light and dark ones,
//! `themes/rho-ui.json`, and a few of GPUI Kit's, `themes/gpui-kit/`, all
//! in Kit's theme file format. Which ones show follows
//! [`crate::settings::Settings`]: a theme for each mode, and the mode.
//!
//! rho-ui keeps its own list rather than Kit's `ThemeRegistry`, and shows a
//! theme by putting it in [`Theme::light_theme`] or [`Theme::dark_theme`]
//! and loading that mode ([`show`]).

use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};
use gpui_kit::{App, BorrowAppContext as _, Global, Hsla, SharedString};

use crate::{
    settings::Settings,
    store::{Key, StateDb},
};

/// rho-ui's own themes, the defaults.
pub(crate) const DEFAULT_LIGHT: &str = "rho Light";
pub(crate) const DEFAULT_DARK: &str = "rho Dark";

/// rho-ui's own theme file.
const RHO_UI: &str = include_str!("../themes/rho-ui.json");

/// The theme files, rho-ui's first. Kit's are copied unmodified; see
/// `themes/gpui-kit/README.md`.
const FILES: [&str; 9] = [
    RHO_UI,
    include_str!("../themes/gpui-kit/ayu.json"),
    include_str!("../themes/gpui-kit/catppuccin.json"),
    include_str!("../themes/gpui-kit/everforest.json"),
    include_str!("../themes/gpui-kit/flexoki.json"),
    include_str!("../themes/gpui-kit/gruvbox.json"),
    include_str!("../themes/gpui-kit/solarized.json"),
    include_str!("../themes/gpui-kit/spaceduck.json"),
    include_str!("../themes/gpui-kit/tokyonight.json"),
];

/// The themes rho-ui offers from those files: its own, and Kit's with
/// syntax colors of their own. Ten of Kit's dark themes share one
/// placeholder set (keyword `#E19773`), so they're left out.
const BUNDLED: [&str; 14] = [
    DEFAULT_LIGHT,
    DEFAULT_DARK,
    "Ayu Light",
    "Ayu Dark",
    "Catppuccin Latte",
    "Catppuccin Mocha",
    "Everforest Light",
    "Flexoki Light",
    "Flexoki Dark",
    "Gruvbox Light",
    "Solarized Light",
    "Spaceduck",
    "Tokyo Night",
    "Tokyo Moon",
];

/// rho-ui's own theme for `mode`, the default.
pub(crate) fn default_name(mode: ThemeMode) -> &'static str {
    if mode.is_dark() {
        DEFAULT_DARK
    } else {
        DEFAULT_LIGHT
    }
}

/// A theme on offer, with the colors its thumbnail draws with.
#[derive(Clone, Debug)]
pub(crate) struct Offered {
    pub(crate) config: Rc<ThemeConfig>,
    pub(crate) look: Look,
}

impl Offered {
    fn new(config: ThemeConfig) -> Self {
        let config = Rc::new(config);
        let look = Look::of(&config);
        Self { config, look }
    }

    pub(crate) fn name(&self) -> &SharedString {
        &self.config.name
    }

    pub(crate) fn mode(&self) -> ThemeMode {
        self.config.mode
    }
}

/// Every theme on offer: rho-ui's own first, then the rest by name.
#[derive(Debug)]
pub(crate) struct Themes {
    list: Vec<Offered>,
}

impl Global for Themes {}

impl Themes {
    /// The bundled themes, from [`FILES`].
    fn bundled() -> Self {
        let mut list: Vec<Offered> = FILES
            .iter()
            .flat_map(|file| {
                let set: ThemeSet = serde_json::from_str(file)
                    .expect("the bundled theme files parse: `bundled_themes_load` checks them");
                set.themes
            })
            .filter(|theme| BUNDLED.contains(&theme.name.as_ref()))
            .map(Offered::new)
            .collect();
        list.sort_by_key(|theme| {
            let own = matches!(theme.name().as_ref(), DEFAULT_LIGHT | DEFAULT_DARK);
            (!own, theme.name().to_lowercase())
        });
        Self { list }
    }

    /// The theme called `name`.
    pub(crate) fn get(&self, name: &str) -> Option<&Offered> {
        self.list.iter().find(|theme| theme.name() == name)
    }

    /// The themes for `mode`, in order.
    pub(crate) fn of(&self, mode: ThemeMode) -> impl Iterator<Item = &Offered> {
        self.list.iter().filter(move |theme| theme.mode() == mode)
    }

    /// The theme `settings` chose for `mode`, or rho-ui's own when there is
    /// no such theme for that mode.
    pub(crate) fn chosen(&self, settings: &Settings, mode: ThemeMode) -> &Offered {
        let default = default_name(mode);
        let found = |name: &str| self.get(name).filter(|theme| theme.mode() == mode);
        found(settings.theme(mode))
            .or_else(|| found(default))
            .unwrap_or_else(|| panic!("rho-ui's themes include {default}"))
    }
}

/// Makes the bundled themes the ones on offer. Call once, after
/// `gpui_kit::init` and before the settings apply.
pub(crate) fn install(cx: &mut App) {
    cx.set_global(Themes::bundled());
}

/// Shows the themes `settings` chose for light and dark, and `mode`'s.
pub(crate) fn show(settings: &Settings, mode: ThemeMode, cx: &mut App) {
    let themes = cx.global::<Themes>();
    let light = Rc::clone(&themes.chosen(settings, ThemeMode::Light).config);
    let dark = Rc::clone(&themes.chosen(settings, ThemeMode::Dark).config);
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    // Loads `mode`'s theme even when the mode is the one showing.
    Theme::change(mode, None, cx);
}

/// Shows `theme` in its mode's place, and that mode, without saving
/// anything: [`Settings::apply`] puts the saved ones back.
pub(crate) fn preview(theme: Rc<ThemeConfig>, cx: &mut App) {
    let mode = theme.mode;
    let current = Theme::global_mut(cx);
    if mode.is_dark() {
        current.dark_theme = theme;
    } else {
        current.light_theme = theme;
    }
    Theme::change(mode, None, cx);
}

/// The colors a theme thumbnail draws with, read off the theme as Kit
/// would show it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub(crate) background: Hsla,
    pub(crate) sidebar: Hsla,
    pub(crate) border: Hsla,
    pub(crate) foreground: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) secondary: Hsla,
    pub(crate) primary: Hsla,
    pub(crate) green: Hsla,
    pub(crate) red: Hsla,
    pub(crate) keyword: Hsla,
    pub(crate) string: Hsla,
    pub(crate) function: Hsla,
    pub(crate) comment: Hsla,
}

impl Look {
    /// `theme`'s colors, with the ones its file leaves out filled in as
    /// Kit does, on a theme of its own: the one showing stays as it is.
    pub(crate) fn of(theme: &Rc<ThemeConfig>) -> Self {
        let mut resolved = Theme::default();
        resolved.apply_config(theme);
        let syntax = &resolved.highlight_theme.style.syntax;
        let token = |name: &str| {
            syntax
                .style(name)
                .and_then(|style| style.color)
                .unwrap_or(resolved.foreground)
        };
        Self {
            background: resolved.background,
            sidebar: resolved.sidebar,
            border: resolved.border,
            foreground: resolved.foreground,
            muted: resolved.muted_foreground,
            secondary: resolved.secondary,
            primary: resolved.primary,
            green: resolved.green,
            red: resolved.red,
            keyword: token("keyword"),
            string: token("string"),
            function: token("function"),
            comment: token("comment"),
        }
    }
}

/// How many recently chosen themes the theme palette lists for each mode.
pub(crate) const RECENTS_PER_MODE: usize = 3;

/// The themes chosen last, newest first, at most [`RECENTS_PER_MODE`] of
/// each mode, remembered under [`Key::RecentThemes`] one name a line.
#[derive(Debug)]
pub(crate) struct RecentThemes {
    names: Vec<SharedString>,
    db: StateDb,
}

impl Global for RecentThemes {}

impl RecentThemes {
    pub(crate) fn load(db: &StateDb) -> Self {
        let names = db
            .get(Key::RecentThemes)
            .unwrap_or_default()
            .lines()
            .filter(|name| !name.is_empty())
            .map(|name| SharedString::from(name.to_owned()))
            .collect();
        Self {
            names,
            db: db.clone(),
        }
    }

    /// The recent themes for `mode` that are still on offer, newest first.
    pub(crate) fn of(mode: ThemeMode, cx: &App) -> Vec<Offered> {
        let themes = cx.global::<Themes>();
        cx.try_global::<Self>()
            .into_iter()
            .flat_map(|this| &this.names)
            .filter_map(|name| themes.get(name))
            .filter(|theme| theme.mode() == mode)
            .take(RECENTS_PER_MODE)
            .cloned()
            .collect()
    }

    /// Puts `theme` first, and saves the list.
    pub(crate) fn push(theme: &Offered, cx: &mut App) {
        let names = pushed(&cx.global::<Self>().names, theme, cx.global::<Themes>());
        let text = names.join("\n");
        cx.update_global(|this: &mut Self, _| {
            this.db.set(Key::RecentThemes, &text);
            this.names = names;
        });
    }
}

/// `names` with `theme` first, keeping at most [`RECENTS_PER_MODE`] of its
/// mode, the other mode's as they were, and none that `themes` lacks.
fn pushed(names: &[SharedString], theme: &Offered, themes: &Themes) -> Vec<SharedString> {
    let mut kept = vec![theme.name().clone()];
    let mut same = 1;
    for name in names.iter().filter(|name| *name != theme.name()) {
        let Some(other) = themes.get(name) else {
            continue;
        };
        if other.mode() == theme.mode() {
            if same == RECENTS_PER_MODE {
                continue;
            }
            same += 1;
        }
        kept.push(name.clone());
    }
    kept
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::try_parse_color;
    use serde_json::Value;

    use super::*;

    /// Every name in [`BUNDLED`] is in a file, and every bundled theme has
    /// syntax colors of its own and leaves fonts and sizes alone: loading a
    /// mode's theme puts back any font, size, radius or shadow its file
    /// sets, which would undo the user's settings at each switch.
    #[test]
    fn bundled_themes_load() {
        let themes = Themes::bundled();
        let mut names: Vec<&str> = themes
            .list
            .iter()
            .map(|theme| theme.name().as_ref())
            .collect();
        names.sort_unstable();
        let mut wanted = BUNDLED;
        wanted.sort_unstable();
        assert_eq!(names, wanted);
        assert_eq!(
            themes.list[0].name(),
            DEFAULT_DARK,
            "rho-ui's own come first"
        );
        for offered in &themes.list {
            let (theme, name) = (&offered.config, offered.name());
            let fonts = (theme.font_size, theme.mono_font_size);
            let families = (&theme.font_family, &theme.mono_font_family);
            assert_eq!(fonts, (None, None), "{name}");
            assert_eq!(families, (&None, &None), "{name}");
            let shape = (theme.radius, theme.radius_lg, theme.shadow);
            assert_eq!(shape, (None, None, None), "{name}");
            let keyword = offered.look.keyword;
            let placeholder = try_parse_color("#E19773").expect("a color");
            assert_ne!(
                keyword, placeholder,
                "{name} has Kit's placeholder syntax colors"
            );
            assert!(theme.highlight.is_some(), "{name} has syntax colors");
        }
    }

    /// GPUI Kit reads a theme leniently: a color key it doesn't know, or a
    /// color it can't parse, falls back to its default without a word. Every
    /// key of rho-ui's own must survive a round trip through Kit's own
    /// schema, and every color must parse.
    #[test]
    fn kit_reads_every_key_and_color() {
        let ours: Value = serde_json::from_str(RHO_UI).expect("valid JSON");
        let set: ThemeSet = serde_json::from_str(RHO_UI).expect("Kit's theme schema");
        let read = serde_json::to_value(&set).expect("Kit's schema serializes");
        let names: Vec<&str> = set.themes.iter().map(|theme| theme.name.as_ref()).collect();
        assert_eq!(names, [DEFAULT_DARK, DEFAULT_LIGHT]);
        let pairs = ours["themes"].as_array().into_iter().flatten();
        for (theme, kit) in pairs.zip(read["themes"].as_array().into_iter().flatten()) {
            let name = &theme["name"];
            for (key, value) in theme["colors"].as_object().expect("colors") {
                assert!(!kit["colors"][key].is_null(), "{name}: Kit ignores {key}");
                let value = value.as_str().expect("a color string");
                assert!(try_parse_color(value).is_ok(), "{name} {key}: {value}");
            }
        }
    }

    /// A choice goes first, once; each mode keeps its newest few, and the
    /// other mode's aren't pushed out.
    #[test]
    fn recents_keep_a_few_of_each_mode() {
        let themes = Themes::bundled();
        let theme = |name: &str| themes.get(name).expect("bundled");
        let mut names: Vec<SharedString> = Vec::new();
        for name in [
            "rho Light",
            "Tokyo Night",
            "Ayu Dark",
            "Spaceduck",
            "Flexoki Dark",
        ] {
            names = pushed(&names, theme(name), &themes);
        }
        names = pushed(&names, theme("Ayu Dark"), &themes);
        assert_eq!(
            names,
            ["Ayu Dark", "Flexoki Dark", "Spaceduck", "rho Light"],
            "three dark ones, newest first, and the light one"
        );
    }
}
