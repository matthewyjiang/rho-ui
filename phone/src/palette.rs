//! The app follows one appearance; the picker can preview either half of the pair.
mod page;
pub(super) use page::{page, row};

use nsh_core::element::{Tokens, set_color_scheme, set_tokens};
use nsh_core::platform::Appearance;
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[derive(Deserialize)]
struct Paint {
    name: String,
    colors: Value,
}

#[derive(Deserialize)]
struct Catalog {
    light: Vec<Paint>,
    dark: Vec<Paint>,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../catalog.json")).expect("bundled phone themes")
});

fn group(dark: bool) -> &'static [Paint] {
    if dark { &CATALOG.dark } else { &CATALOG.light }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Appearance")]
enum Mode {
    System,
    Light,
    Dark,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
struct Choice {
    #[serde(with = "Mode")]
    mode: Appearance,
    light: String,
    dark: String,
}

impl Paint {
    fn chat_colors(&self) -> Value {
        let mut colors = self.colors.clone();
        let (person, bot) = match self.name.as_str() {
            "rho Light" | "rho Dark" => ("muted", "secondary"),
            "rho Blue" => ("muted", "popover"),
            "rho Black" | "Catppuccin Mocha" => ("muted", "card"),
            "Gruvbox Light" => ("secondary", "card"),
            "Ayu Light" | "Catppuccin Latte" | "Flexoki Light" => ("accent", "secondary"),
            "Tokyo Moon" => ("accent", "muted"),
            "Solarized Light" => ("accent", "chrome"),
            _ => ("secondary", "muted"),
        };
        colors["chat-fill"] = self.colors[person].clone();
        colors["bot-fill"] = self.colors[bot].clone();
        let selected = match self.name.as_str() {
            "Ayu Light" | "Everforest Light" | "Flexoki Light" | "Flexoki Dark"
            | "Solarized Light" | "Spaceduck" | "Tokyo Night" => "background",
            _ => "input",
        };
        colors["picked-emoji"] = self.colors[selected].clone();
        colors
    }
}

impl Choice {
    fn paint(&self, dark: bool) -> &'static Paint {
        let name = if dark { &self.dark } else { &self.light };
        let paints = group(dark);
        paints
            .iter()
            .find(|p| p.name == *name)
            .unwrap_or(&paints[0])
    }

    fn select(&mut self, dark: bool, paint: &Paint) {
        if dark {
            self.dark.clone_from(&paint.name);
        } else {
            self.light.clone_from(&paint.name);
        }
        if self.mode != Appearance::System {
            self.mode = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
        }
    }

    fn tokens(&self) -> Tokens {
        let mut light = self.paint(false).chat_colors();
        let mut dark = self.paint(true).chat_colors();
        light["menu-shadow"] = json!("#1a1d2b33");
        dark["menu-shadow"] = json!("#00000080");
        let css = json!({"cssVars":{"light":light,"dark":dark,"theme":{"radius":"6px"}}});
        nsh_base::tokens_of(Some(&css.to_string())).expect("bundled phone tokens")
    }

    fn read(path: Option<&Path>) -> Self {
        path.and_then(|p| fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
}

fn path() -> Option<PathBuf> {
    #[cfg(target_os = "ios")]
    return Some(crate::phone::machines_path().with_file_name("theme.json"));
    #[cfg(target_os = "android")]
    return crate::machines::private_dir()
        .ok()
        .map(|dir| dir.join("theme.json"));
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    None
}

#[cfg(target_os = "ios")]
static INITIAL: LazyLock<Choice> = LazyLock::new(|| Choice::read(path().as_deref()));

#[cfg(target_os = "ios")]
pub fn root(root: nsh_core::element::Root) -> nsh_core::element::Root {
    root.tokens(INITIAL.tokens()).appearance(INITIAL.mode)
}

pub(super) fn install() {
    #[cfg(target_os = "ios")]
    let choice = INITIAL.clone();
    #[cfg(not(target_os = "ios"))]
    let choice = {
        let choice = Choice::read(path().as_deref());
        set_tokens(choice.tokens());
        set_color_scheme(choice.mode);
        choice
    };
    provide_context(signal(choice));
}

fn apply(pair: Signal<Choice>, mut choice: Choice) {
    choice.light = choice.paint(false).name.clone();
    choice.dark = choice.paint(true).name.clone();
    if let Some(path) = path()
        && choice.save(&path).is_err()
    {
        log::warn!("Couldn't save the theme");
    }
    set_tokens(choice.tokens());
    set_color_scheme(choice.mode);
    pair.set(choice);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;

    #[component]
    fn ThemePage() -> impl IntoElement {
        let pair = signal(Choice::default());
        provide_context(pair);
        crate::app_window().id("main").content(move || {
            view()
                .flex_1()
                .child(text(move || format!("{:?}", pair.get().mode)).test_id("mode"))
                .child(page())
        })
    }

    /// On a phone with a keyboard, the arrow that scrolls the page must not
    /// change the appearance of the whole app.
    #[test]
    fn only_arrows_along_the_words_change_the_appearance() -> Result<(), String> {
        for (scale, across, along) in [(1., "down", "right"), (3., "right", "down")] {
            let mut config = EngineConfig::new(Root::of::<ThemePage>());
            // Where the driver's Tab stops at views, not only at fields.
            config.environment.os = Os::Linux;
            let mut app = Headless::start(config).unwrap();
            app.set_environment("text size", |e| e.font_scale = scale)?;
            app.press_key("tab")?;
            app.press_key(across)?;
            assert_eq!(app.screen().match_texts("id:mode")?, ["System"], "{across}");
            app.press_key(along)?;
            assert_eq!(app.screen().match_texts("id:mode")?, ["Light"], "{along}");
        }
        Ok(())
    }

    #[test]
    fn system_keeps_both_themes_across_restarts_and_recovers_each_separately() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.json");
        let read = || Choice::read(Some(&path));
        let mut pair = read();
        pair.select(false, &group(false)[1]);
        pair.select(true, &group(true)[1]);
        pair.save(&path).unwrap();
        let mut restored = read();
        assert_eq!(restored.mode, Appearance::System);
        assert_eq!(restored.paint(false).name, group(false)[1].name);
        assert_eq!(restored.paint(true).name, group(true)[1].name);
        restored.light = restored.dark.clone();
        restored.mode = Appearance::Light;
        restored.save(&path).unwrap();
        assert_eq!(read().paint(false).name, "rho Light");
        assert_eq!(read().paint(true).name, group(true)[1].name);
        restored.select(true, &group(true)[0]);
        assert_eq!(restored.mode, Appearance::Dark);
        fs::write(&path, b"{").unwrap();
        assert_eq!(read().mode, Appearance::System);
        assert_eq!(read().paint(true).name, "rho Dark");
    }
}
