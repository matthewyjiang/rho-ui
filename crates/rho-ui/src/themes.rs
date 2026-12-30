//! The themes rho-ui offers: its own, `themes/rho-ui.json`, and a few of
//! GPUI Kit's, `themes/gpui-kit/`, all in Kit's theme file format. Which
//! ones show follows [`crate::settings::Settings`]: a theme for each mode,
//! and the mode.
//!
//! rho-ui keeps its own list rather than Kit's `ThemeRegistry`, and shows a
//! theme by putting it in [`Theme::light_theme`] or [`Theme::dark_theme`]
//! and loading that mode ([`show`]). The user's own themes join it from
//! the custom themes folder ([`custom`], [`folder`]).

pub(crate) mod custom;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod folder;
mod match_colors;
#[cfg(test)]
mod phone;
#[cfg(test)]
mod readable_tests;

pub(crate) use match_colors::{luminance, MatchColors};

use std::rc::Rc;

use futures::{future::LocalBoxFuture, FutureExt as _};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};
use gpui_kit::{App, BorrowAppContext as _, Global, Hsla, SharedString};
use rho_ui_core::server::wire::{ThemeFile, MAX_THEME_BYTES};

use crate::{
    settings::Settings,
    store::{Key, StateDb},
};

/// rho-ui's own themes, the defaults.
pub(crate) const DEFAULT_LIGHT: &str = "rho Light";
pub(crate) const DEFAULT_DARK: &str = "rho Dark";

const RHO_BLACK: &str = "rho Black";

/// The dark theme in the website's colors, which the docs' screenshots show.
pub(crate) const RHO_BLUE: &str = "rho Blue";

/// The themes in [`RHO_UI`], in the order they are listed.
const OWN: [&str; 4] = [DEFAULT_DARK, DEFAULT_LIGHT, RHO_BLUE, RHO_BLACK];

/// rho-ui's own theme file.
const RHO_UI: &str = include_str!("../themes/rho-ui.json");

/// The theme files, rho-ui's first. Kit's are copies with the colors that
/// were too faint to read moved; see `themes/gpui-kit/README.md`.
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
const BUNDLED: [&str; 16] = [
    DEFAULT_LIGHT,
    DEFAULT_DARK,
    RHO_BLUE,
    RHO_BLACK,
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
    fn new(config: Rc<ThemeConfig>) -> Self {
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

/// Every theme on offer: rho-ui's own first, then the rest by name, the
/// user's among them.
#[derive(Debug)]
pub(crate) struct Themes {
    bundled: Vec<Offered>,
    custom: Vec<CustomFile>,
    list: Vec<Offered>,
}

/// A custom theme file as it comes from the folder: its name there, and
/// its text, or why it couldn't be read.
#[derive(Debug)]
pub(crate) struct CustomText {
    pub(crate) name: String,
    pub(crate) text: Result<String, String>,
}

impl From<ThemeFile> for CustomText {
    fn from(file: ThemeFile) -> Self {
        Self {
            name: file.name,
            text: file.unreadable.map_or(Ok(file.text), Err),
        }
    }
}

/// A custom theme file, as last read.
#[derive(Debug)]
pub(crate) struct CustomFile {
    /// Its name in the folder.
    pub(crate) name: String,
    /// Its themes: as read, or when it doesn't read, those it had last.
    pub(crate) themes: Vec<Offered>,
    /// What in it was passed over, one line each.
    pub(crate) warnings: Vec<String>,
    /// Why it doesn't read, if it doesn't.
    pub(crate) problem: Option<custom::Problem>,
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
            .map(|theme| Offered::new(Rc::new(theme)))
            .collect();
        sort(&mut list);
        Self {
            bundled: list.clone(),
            custom: Vec::new(),
            list,
        }
    }

    /// The custom theme files, by name.
    pub(crate) fn custom(&self) -> &[CustomFile] {
        &self.custom
    }

    /// Puts the themes in `files` on offer in place of the custom ones
    /// before. A file that doesn't read keeps the themes it had, less any
    /// whose name another file has taken since.
    pub(crate) fn load_custom(&mut self, mut files: Vec<CustomText>) {
        files.sort_by(|a, b| a.name.cmp(&b.name));
        let texts: Vec<Result<&str, String>> = files
            .iter()
            .map(|file| file.text.as_deref().map_err(Clone::clone))
            .collect();
        let bundled = |name: &str| {
            let theme = self.bundled.iter().find(|theme| theme.name() == name);
            theme.map(|theme| Rc::clone(&theme.config))
        };
        let results = custom::load(&texts, &bundled);
        let mut before = std::mem::take(&mut self.custom);
        let mut custom: Vec<CustomFile> = files
            .into_iter()
            .zip(results)
            .map(|(file, result)| match result {
                Ok(parsed) => CustomFile {
                    name: file.name,
                    themes: parsed.themes.into_iter().map(Offered::new).collect(),
                    warnings: parsed.warnings,
                    problem: None,
                },
                Err(problem) => {
                    let had = before.iter_mut().find(|had| had.name == file.name);
                    let themes = had.map(|had| std::mem::take(&mut had.themes));
                    CustomFile {
                        name: file.name,
                        themes: themes.unwrap_or_default(),
                        warnings: Vec::new(),
                        problem: Some(problem),
                    }
                }
            })
            .collect();
        let read: Vec<SharedString> = custom
            .iter()
            .filter(|file| file.problem.is_none())
            .flat_map(|file| file.themes.iter().map(|theme| theme.name().clone()))
            .collect();
        for file in custom.iter_mut().filter(|file| file.problem.is_some()) {
            file.themes.retain(|theme| !read.contains(theme.name()));
        }
        self.custom = custom;
        self.relist();
    }

    /// Lists every source's themes again, after one changed.
    fn relist(&mut self) {
        let custom = self.custom.iter().flat_map(|file| &file.themes);
        let mut list: Vec<Offered> = self.bundled.iter().chain(custom).cloned().collect();
        sort(&mut list);
        self.list = list;
    }

    /// Reads the theme file `text`, or why it couldn't be read, as if it
    /// were added to the folder: its themes may extend any on offer, and
    /// take no name of theirs.
    pub(crate) fn check(
        &self,
        text: Result<&str, String>,
    ) -> Result<custom::Parsed, custom::Problem> {
        // As the folder reads it.
        let text = text.map(|text| text.strip_prefix('\u{feff}').unwrap_or(text));
        let known = |name: &str| self.get(name).map(|theme| Rc::clone(&theme.config));
        custom::load(&[text], &known)
            .pop()
            .expect("a result for each file")
    }

    /// The theme called `name`.
    pub(crate) fn get(&self, name: &str) -> Option<&Offered> {
        self.list.iter().find(|theme| theme.name() == name)
    }

    /// The custom theme file the theme called `name` comes from, if one does.
    pub(crate) fn file_of(&self, name: &str) -> Option<&str> {
        let file = self
            .custom
            .iter()
            .find(|file| file.themes.iter().any(|theme| theme.name() == name));
        file.map(|file| file.name.as_str())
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

/// rho-ui's own first, then the rest by name.
fn sort(list: &mut [Offered]) {
    list.sort_by_key(|theme| {
        let own = OWN.iter().position(|own| theme.name() == own);
        (own.unwrap_or(OWN.len()), theme.name().to_lowercase())
    });
}

/// Makes the bundled themes the ones on offer. Call once, after
/// `gpui_kit::init` and before the settings apply.
pub(crate) fn install(cx: &mut App) {
    cx.set_global(Themes::bundled());
}

/// The custom themes folder being watched: the desktop's, once loaded.
/// The browser has none.
pub(crate) fn watched(cx: &App) -> Option<&std::path::Path> {
    #[cfg(not(target_family = "wasm"))]
    return cx
        .try_global::<folder::Folder>()
        .map(|folder| folder.path.as_path());
    #[cfg(target_family = "wasm")]
    {
        let _ = cx;
        None
    }
}

/// What a page has of the custom themes folder on the machine `rho-ui serve`
/// runs on; `None` if that is too old to take a theme.
pub(crate) struct ServerThemes(pub(crate) Option<ServerFolder>);

impl Global for ServerThemes {}

/// That folder, which a page adds themes to through the server.
pub(crate) struct ServerFolder {
    /// To show a person.
    pub(crate) path: SharedString,
    /// Sends the server a theme file, and says why it wasn't added.
    pub(crate) add: Rc<dyn Fn(String) -> LocalBoxFuture<'static, Result<(), String>>>,
}

/// Why a page can't add the theme file `text`, if it is too long.
fn too_long(text: &str) -> Option<custom::Problem> {
    (text.len() > MAX_THEME_BYTES).then_some(custom::Problem::TooLong(text.len()))
}

/// Reads the theme file `text`, or why it couldn't be read, as [`add`] would
/// add it: a page's may only be so long.
pub(crate) fn check_to_add(
    text: Result<&str, String>,
    cx: &App,
) -> Result<custom::Parsed, custom::Problem> {
    let long = text.as_ref().ok().and_then(|text| too_long(text));
    match long.filter(|_| cx.has_global::<ServerThemes>()) {
        Some(problem) => Err(problem),
        None => cx.global::<Themes>().check(text),
    }
}

/// Adds the theme file `text`, whose first theme is `name`, to the custom
/// themes folder: this machine's at once, or the server's.
///
/// # Errors
///
/// Says why it wasn't added, in words for people.
pub(crate) fn add(
    name: &str,
    text: String,
    cx: &mut App,
) -> LocalBoxFuture<'static, Result<(), String>> {
    let server = cx.try_global::<ServerThemes>();
    if let Some(folder) = server.and_then(|server| server.0.as_ref()) {
        return (folder.add)(text);
    }
    #[cfg(not(target_family = "wasm"))]
    let added = folder::add(name, &text, cx)
        .map(drop)
        .map_err(|error| error.to_string());
    #[cfg(target_family = "wasm")]
    let added = {
        let _ = name;
        Err("nothing is saved in this page".to_owned())
    };
    futures::future::ready(added).boxed_local()
}

/// Puts `files` on offer in place of the custom themes before, and shows the
/// chosen themes anew.
#[cfg(target_family = "wasm")]
pub(crate) fn take_over(files: Vec<ThemeFile>, cx: &mut App) {
    CustomThemes::Files(files).load(cx);
    cx.global::<Settings>().clone().apply(cx);
}

/// Where the user's own themes come from.
pub(crate) enum CustomThemes {
    /// The custom themes folder on this machine, watched.
    #[cfg(not(target_family = "wasm"))]
    Folder(std::path::PathBuf),
    /// What the server read from its folder, and that to add to.
    #[cfg(target_family = "wasm")]
    Server {
        files: Vec<ThemeFile>,
        folder: Option<ServerFolder>,
    },
    /// These files; none where there's no config folder.
    Files(Vec<ThemeFile>),
}

impl CustomThemes {
    /// This machine's folder, if it has a config folder.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn here() -> Self {
        folder::path().map_or(Self::Files(Vec::new()), Self::Folder)
    }

    /// Puts them on offer. Call after [`install`], before the settings
    /// apply.
    pub(crate) fn load(self, cx: &mut App) {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Folder(path) => folder::watch(path, cx),
            #[cfg(target_family = "wasm")]
            Self::Server { files, folder } => {
                cx.set_global(ServerThemes(folder));
                Self::Files(files).load(cx);
            }
            Self::Files(files) => {
                let files = files.into_iter().map(CustomText::from).collect();
                cx.update_global(|themes: &mut Themes, _| themes.load_custom(files));
            }
        }
    }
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
        assert_eq!(names, OWN);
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

    /// A file that stops reading keeps offering the themes it had, and
    /// says why; once it reads again, its themes are the new ones.
    #[test]
    fn a_broken_file_keeps_its_last_themes() {
        let file = |text: &str| CustomText {
            name: "mine.json".to_owned(),
            text: Ok(text.to_owned()),
        };
        let good = r#"{"themes": [{"name": "Mine", "extends": "rho Dark"}]}"#;
        let mut themes = Themes::bundled();
        themes.load_custom(vec![file(good)]);
        themes.load_custom(vec![file("{")]);
        let [mine] = themes.custom() else {
            panic!("one file");
        };
        assert!(matches!(mine.problem, Some(custom::Problem::Json(_))));
        assert!(themes.get("Mine").is_some(), "the last version that read");
        themes.load_custom(vec![file(&good.replace("Mine", "Ours"))]);
        assert!(themes.get("Mine").is_none() && themes.get("Ours").is_some());
        assert!(themes.custom()[0].problem.is_none());

        let unreadable = CustomText {
            name: "mine.json".to_owned(),
            text: Err("not UTF-8".to_owned()),
        };
        themes.load_custom(vec![unreadable]);
        assert!(matches!(
            themes.custom()[0].problem,
            Some(custom::Problem::Unreadable(_))
        ));
        assert!(
            themes.get("Ours").is_some(),
            "a file that can't be read keeps its themes too"
        );

        // "Ours" moves to a.json, saved while mine.json is mid-edit.
        let moved = CustomText {
            name: "a.json".to_owned(),
            text: Ok(good.replace("Mine", "Ours")),
        };
        themes.load_custom(vec![moved, file("{")]);
        let ours = themes
            .of(ThemeMode::Dark)
            .filter(|theme| theme.name() == "Ours");
        assert_eq!(ours.count(), 1, "listed once");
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
