//! Custom themes: `.json` files in the `themes` folder beside the settings
//! file, in GPUI Kit's theme file format, which rho-ui reads at start and
//! again whenever the folder changes.
//!
//! A theme may name another in `extends`, a key only rho-ui reads: it
//! starts from that theme, bundled or custom, in any file, and its own keys
//! go over the other's, object by object. A file that doesn't read keeps
//! the themes it had last ([`super::Themes::load_custom`]).

use std::{collections::HashMap, fmt, rc::Rc};

use gpui_kit::component::{try_parse_color, ThemeConfig, ThemeConfigColors, ThemeSet};
use rho_ui_core::server::wire::MAX_THEME_BYTES;
use serde_json::{Map, Value};

use super::default_name;

/// Why a theme file doesn't read.
#[derive(Debug)]
pub(crate) enum Problem {
    /// It couldn't be read from the disk: why.
    Unreadable(String),
    /// It isn't JSON, or not Kit's theme format: where, and what.
    Json(serde_json::Error),
    /// It has no themes.
    Empty,
    /// The theme at this place in the list has no name.
    Unnamed(usize),
    /// A theme's name has a line break or spaces at an end, which the
    /// settings file can't keep.
    BadName(String),
    /// A theme by this name is on offer already.
    Taken(String),
    /// `theme` extends `base`, which isn't a theme.
    Extends { theme: String, base: String },
    /// These themes extend each other, round to the first.
    Loop(Vec<String>),
    /// It is this many bytes, more than a page may add
    /// ([`super::too_long`]).
    TooLong(usize),
}

impl fmt::Display for Problem {
    /// A sentence in plain words, with the line and column for JSON.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(why) => write!(f, "It can't be read: {why}."),
            Self::Json(error) if error.line() > 0 => write!(
                f,
                "Line {}, column {}: {}.",
                error.line(),
                error.column(),
                plain(error)
            ),
            Self::Json(error) => write!(f, "{}.", capitalized(&plain(error))),
            Self::Empty => write!(
                f,
                "No themes in it: a theme file lists them under \"themes\"."
            ),
            Self::Unnamed(index) => write!(f, "Theme {} has no \"name\".", index + 1),
            Self::BadName(name) => write!(
                f,
                "{name:?} can't be a name: no line breaks, and no spaces at either end."
            ),
            Self::Taken(name) => write!(f, "\"{name}\" is a theme already: rename it here."),
            Self::Extends { theme, base } => {
                write!(
                    f,
                    "\"{theme}\" extends \"{base}\", which isn't a theme here."
                )
            }
            Self::Loop(names) => write!(f, "{} extend each other.", names.join(" → ")),
            Self::TooLong(bytes) => write!(
                f,
                "It's {} KB; a theme added from a browser can be {} KB at most.",
                bytes.div_ceil(1024),
                MAX_THEME_BYTES / 1024
            ),
        }
    }
}

/// `error` in plain words, without the position `serde_json` ends it with.
fn plain(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let suffix = format!(" at line {} column {}", error.line(), error.column());
    let message = text.strip_suffix(&suffix).unwrap_or(&text);
    let plain = match message {
        "trailing comma" => "there's an extra comma",
        "expected `,` or `}`" => "a comma or } is missing",
        "expected `,` or `]`" => "a comma or ] is missing",
        "expected `:`" => "a colon is missing after a key",
        "key must be a string" => "a key needs double quotes",
        "expected value" | "expected ident" => "this isn't a JSON value: text needs double quotes",
        _ if message.starts_with("EOF while parsing") => {
            "the file ends too soon: a } or ] is missing"
        }
        _ if message.contains("expected `light` or `dark`") => "\"mode\" is \"light\" or \"dark\"",
        _ => message,
    };
    plain.to_owned()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// A file's themes, and what in it rho-ui passed over, one line each.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub(crate) themes: Vec<Rc<ThemeConfig>>,
    pub(crate) warnings: Vec<String>,
}

/// A theme as its file has it, before `extends`.
struct Raw {
    name: String,
    value: Value,
}

/// Finds a theme on offer by name, which a theme here can extend and whose
/// name it can't take.
pub(crate) type Known<'a> = &'a dyn Fn(&str) -> Option<Rc<ThemeConfig>>;

/// Reads the theme files `texts`, in order: each one's themes, or why it
/// doesn't read. A theme extends any theme `known` finds or any in these
/// files; where two take one name, the file that comes first keeps it.
pub(crate) fn load(
    texts: &[Result<&str, String>],
    known: Known<'_>,
) -> Vec<Result<Parsed, Problem>> {
    let mut problems: Vec<Option<Problem>> = Vec::new();
    let mut files: Vec<Vec<Raw>> = Vec::new();
    for text in texts {
        let file = match text {
            Ok(text) => read(text),
            Err(why) => Err(Problem::Unreadable(why.clone())),
        };
        let taken = |name: &str| {
            known(name).is_some() || files.iter().flatten().any(|theme| theme.name == name)
        };
        let file = file.and_then(|themes| {
            for (index, theme) in themes.iter().enumerate() {
                let twice = themes[..index]
                    .iter()
                    .any(|earlier| earlier.name == theme.name);
                if twice || taken(&theme.name) {
                    return Err(Problem::Taken(theme.name.clone()));
                }
            }
            Ok(themes)
        });
        match file {
            Ok(themes) => {
                files.push(themes);
                problems.push(None);
            }
            Err(problem) => {
                files.push(Vec::new());
                problems.push(Some(problem));
            }
        }
    }
    let raw: HashMap<&str, &Raw> = files
        .iter()
        .flatten()
        .map(|theme| (theme.name.as_str(), theme))
        .collect();
    let mut resolver = Resolver {
        raw,
        known,
        done: HashMap::new(),
    };
    problems
        .into_iter()
        .zip(&files)
        .map(|(problem, themes)| {
            if let Some(problem) = problem {
                return Err(problem);
            }
            let mut parsed = Parsed {
                themes: Vec::new(),
                warnings: Vec::new(),
            };
            for theme in themes {
                let (config, warnings) = resolver.theme(&theme.name)?;
                parsed.themes.push(config);
                parsed.warnings.extend(warnings);
            }
            Ok(parsed)
        })
        .collect()
}

/// `text`'s themes as written, with names checked.
fn read(text: &str) -> Result<Vec<Raw>, Problem> {
    // Kit's own schema first, for where a mistake is.
    serde_json::from_str::<ThemeSet>(text).map_err(Problem::Json)?;
    let file: Value = serde_json::from_str(text).map_err(Problem::Json)?;
    let themes = file["themes"]
        .as_array()
        .filter(|themes| !themes.is_empty());
    let themes = themes.ok_or(Problem::Empty)?;
    themes
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let name = value["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty());
            let name = name.ok_or(Problem::Unnamed(index))?;
            if name.trim() != name || name.chars().any(char::is_control) {
                return Err(Problem::BadName(name.to_owned()));
            }
            Ok(Raw {
                name: name.to_owned(),
                value: value.clone(),
            })
        })
        .collect()
}

/// A theme with its base under it, and its warnings.
type Resolved = (Rc<ThemeConfig>, Vec<String>);

/// Resolves `extends`, each theme once.
struct Resolver<'a> {
    raw: HashMap<&'a str, &'a Raw>,
    known: Known<'a>,
    done: HashMap<&'a str, Resolved>,
}

impl<'a> Resolver<'a> {
    /// The custom theme `name`, and first the ones it extends, base by base:
    /// a loop, as a file from a page can chain thousands.
    fn theme(&mut self, name: &'a str) -> Result<Resolved, Problem> {
        let mut chain: Vec<&str> = Vec::new();
        let mut next = Some(name);
        while let Some(name) = next.filter(|name| !self.done.contains_key(name)) {
            let Some(raw) = self.raw.get(name).copied() else {
                break;
            };
            if let Some(start) = chain.iter().position(|seen| *seen == name) {
                let names = chain[start..].iter().chain([&name]);
                return Err(Problem::Loop(names.map(ToString::to_string).collect()));
            }
            chain.push(name);
            next = raw.value.get("extends").and_then(Value::as_str);
        }
        for name in chain.into_iter().rev() {
            let resolved = self.resolve(name)?;
            self.done.insert(name, resolved);
        }
        Ok(self.done[name].clone())
    }

    /// The custom theme `name`, whose base is done if it is a custom one.
    fn resolve(&self, name: &str) -> Result<Resolved, Problem> {
        let raw = self.raw[name];
        let mut warnings = Vec::new();
        let mut merged = match raw.value.get("extends") {
            None => raw.value.clone(),
            Some(Value::String(base)) => {
                let base_config = match self.done.get(base.as_str()) {
                    Some((config, _)) => Rc::clone(config),
                    None => (self.known)(base).ok_or_else(|| Problem::Extends {
                        theme: name.to_owned(),
                        base: base.clone(),
                    })?,
                };
                let mut merged =
                    serde_json::to_value(&*base_config).expect("a theme is plain JSON");
                overlay(&mut merged, &raw.value);
                merged
            }
            Some(_) => {
                warnings.push(format!(
                    "{name}: \"extends\" isn't a theme's name, so it's left out"
                ));
                raw.value.clone()
            }
        };
        if let Some(object) = merged.as_object_mut() {
            object.remove("extends");
        }
        let mut config: ThemeConfig = serde_json::from_value(merged).map_err(Problem::Json)?;
        warnings.extend(check_keys(name, &raw.value));
        warnings.extend(drop_type(name, &mut config));
        if config.highlight.is_none() {
            config.highlight =
                (self.known)(default_name(config.mode)).and_then(|own| own.highlight.clone());
        }
        Ok((Rc::new(config), warnings))
    }
}

/// Puts `top`'s keys over `base`'s, merging objects key by key.
fn overlay(base: &mut Value, top: &Value) {
    match (base, top) {
        (Value::Object(base), Value::Object(top)) => {
            for (key, value) in top {
                match base.get_mut(key) {
                    Some(slot) if slot.is_object() => overlay(slot, value),
                    _ => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, top) => *base = top.clone(),
    }
}

/// The keys Kit reads in `value`, a serialized config part with every
/// field `null`.
fn keys(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(keys) => keys,
        other => panic!("a Kit theme part serializes as an object, not {other}"),
    }
}

/// Warnings for what in `theme` Kit would pass over without a word: a key
/// it doesn't know, at the top or among the colors, or a color it can't
/// read.
fn check_keys(name: &str, theme: &Value) -> Vec<String> {
    let config = keys(serde_json::to_value(ThemeConfig::default()).expect("plain JSON"));
    let colors = keys(serde_json::to_value(ThemeConfigColors::default()).expect("plain JSON"));
    let mut warnings = Vec::new();
    let top = theme.as_object().into_iter().flatten();
    for (key, _) in top.filter(|(key, _)| !config.contains_key(*key) && *key != "extends") {
        warnings.push(format!("{name}: no key is called \"{key}\""));
    }
    for (key, value) in theme["colors"].as_object().into_iter().flatten() {
        if !colors.contains_key(key) {
            warnings.push(format!("{name}: no color is called \"{key}\""));
        } else if let Some(color) = value.as_str() {
            if try_parse_color(color).is_err() {
                warnings.push(format!("{name}: {key}: \"{color}\" isn't a color"));
            }
        }
    }
    warnings
}

/// Takes out the fonts, sizes and shapes `config` sets, which rho-ui's
/// settings own: Kit puts a theme's back at each switch of mode. A warning
/// for each.
fn drop_type(name: &str, config: &mut ThemeConfig) -> Vec<String> {
    let set = [
        ("font.size", config.font_size.take().is_some()),
        ("font.family", config.font_family.take().is_some()),
        ("mono_font.size", config.mono_font_size.take().is_some()),
        ("mono_font.family", config.mono_font_family.take().is_some()),
        ("radius", config.radius.take().is_some()),
        ("radius.lg", config.radius_lg.take().is_some()),
        ("window.radius", config.window_radius.take().is_some()),
        ("shadow", config.shadow.take().is_some()),
    ];
    set.into_iter()
        .filter(|(_, was_set)| *was_set)
        .map(|(key, _)| format!("{name}: \"{key}\" is left out: Rho UI's settings choose that"))
        .collect()
}

/// A new theme file's text: a theme called `name` that extends `base`,
/// with a few of `base`'s colors to change.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn stub(name: &str, base: &ThemeConfig) -> String {
    let colors = serde_json::to_value(&base.colors).expect("plain JSON");
    let pick: Map<String, Value> = ["background", "foreground", "primary.background", "border"]
        .into_iter()
        .filter_map(|key| {
            Some((
                key.to_owned(),
                colors.get(key).filter(|v| !v.is_null())?.clone(),
            ))
        })
        .collect();
    let file = serde_json::json!({
        "name": name,
        "themes": [{
            "name": name,
            "mode": base.mode,
            "extends": base.name.as_ref(),
            "colors": pick,
        }],
    });
    let mut text = serde_json::to_string_pretty(&file).expect("plain JSON");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeMode;

    use super::*;
    use crate::themes::Themes;

    /// `texts` read as one folder, against the bundled themes.
    fn load_all(texts: &[&str]) -> Vec<Result<Parsed, Problem>> {
        let themes = Themes::bundled();
        let texts: Vec<Result<&str, String>> = texts.iter().map(|text| Ok(*text)).collect();
        load(&texts, &|name| {
            themes.get(name).map(|theme| Rc::clone(&theme.config))
        })
    }

    type Expected = fn(&Problem) -> bool;

    /// A file that doesn't read says why, and where when it's the JSON.
    #[test]
    fn a_broken_file_says_why() {
        // JSON mistakes, in plain words where they're common.
        let json = [
            (
                "{\n  \"themes\": [\n    {\"name\": \"A\",}\n  ]\n}",
                "Line 3, column 18: there's an extra comma.",
            ),
            (
                r#"{"themes": [{"name": "A" "mode": "dark"}]}"#,
                "Line 1, column 26: a comma or } is missing.",
            ),
            (
                "{themes: []}",
                "Line 1, column 2: a key needs double quotes.",
            ),
            (
                r#"{"themes": [{"name": "A"} {"name": "B"}]}"#,
                "Line 1, column 27: a comma or ] is missing.",
            ),
            (
                r#"{"themes" []}"#,
                "Line 1, column 11: a colon is missing after a key.",
            ),
            (
                r#"{"themes": [{"name": A}]}"#,
                "Line 1, column 22: this isn't a JSON value: text needs double quotes.",
            ),
            (
                r#"{"themes": [{"name": "A", "mode": "sepia"}]}"#,
                r#"Line 1, column 41: "mode" is "light" or "dark"."#,
            ),
            (
                r#"{"themes": [{"name": "A""#,
                "Line 1, column 24: the file ends too soon: a } or ] is missing.",
            ),
        ];
        for (text, said) in json {
            let problem = load_all(&[text]).remove(0).expect_err(text);
            assert_eq!(problem.to_string(), said, "{text}");
        }
        let cases: [(&str, Expected); 7] = [
            (r#"{"themes": []}"#, |p| matches!(p, Problem::Empty)),
            (r#"{"themes": [{"mode": "dark"}]}"#, |p| {
                matches!(p, Problem::Unnamed(0))
            }),
            (r#"{"themes": [{"name": "A\nb = c"}]}"#, |p| {
                matches!(p, Problem::BadName(_))
            }),
            (r#"{"themes": [{"name": "A "}]}"#, |p| {
                matches!(p, Problem::BadName(_))
            }),
            (r#"{"themes": [{"name": "rho Dark"}]}"#, |p| {
                matches!(p, Problem::Taken(_))
            }),
            (r#"{"themes": [{"name": "A", "extends": "Nope"}]}"#, |p| {
                matches!(p, Problem::Extends { .. })
            }),
            (
                r#"{"themes": [{"name": "A", "extends": "B"}, {"name": "B", "extends": "A"}]}"#,
                |p| matches!(p, Problem::Loop(names) if names == &["A", "B", "A"]),
            ),
        ];
        for (text, expected) in cases {
            let problem = load_all(&[text]).remove(0).expect_err(text);
            assert!(expected(&problem), "{text}: {problem:?}");
        }
    }

    /// A theme that extends another is the other with its own keys over
    /// it: colors key by key, the mode and syntax colors inherited, from a
    /// file before or after its own; one without syntax colors gets
    /// rho-ui's for its mode, not Kit's placeholders. A second file can't
    /// take a name the first has.
    #[test]
    fn extends_starts_from_the_base() {
        // Named as Customize names them: `mine-custom.json` before `mine.json`.
        let custom = r##"{"themes": [{"name": "Mine Custom", "extends": "Mine", "colors": {"border": "#405060"}}]}"##;
        let mine = r##"{"themes": [
            {"name": "Mine", "extends": "rho Dark", "colors": {"background": "#102030"}},
            {"name": "Plain", "mode": "light", "colors": {"background": "#ffffff"}}
        ]}"##;
        let again = r#"{"themes": [{"name": "Mine"}]}"#;
        let mut files = load_all(&[custom, mine, again]).into_iter();
        let (custom, mine) = (files.next(), files.next());
        let custom = custom
            .and_then(Result::ok)
            .expect("extends a theme in a later file");
        let mine = mine.and_then(Result::ok).expect("reads");
        assert!(matches!(files.next(), Some(Err(Problem::Taken(_)))));
        let themes = Themes::bundled();
        let base = &themes.get("rho Dark").expect("bundled").config;
        let (chained, [first, plain]) = (&custom.themes[0], &mine.themes[..]) else {
            panic!("two themes in mine.json");
        };
        assert_eq!(first.mode, ThemeMode::Dark);
        assert_eq!(first.colors.background.as_deref(), Some("#102030"));
        assert_eq!(first.colors.foreground, base.colors.foreground);
        assert_eq!(chained.colors.background.as_deref(), Some("#102030"));
        assert_eq!(chained.colors.border.as_deref(), Some("#405060"));
        let syntax = |theme: &ThemeConfig| serde_json::to_value(&theme.highlight).ok();
        assert_eq!(syntax(first), syntax(base));
        let light = &themes.get("rho Light").expect("bundled").config;
        assert_eq!(syntax(plain), syntax(light));
        assert!(mine.warnings.is_empty(), "{:?}", mine.warnings);
    }

    /// However many themes extend one another, and whichever end is read
    /// first: a page's file can chain thousands, on a thread's small stack.
    #[test]
    fn a_long_chain_reads_from_either_end() {
        let mut chain = vec![r#"{"name": "0", "extends": "rho Light"}"#.to_owned()];
        chain.extend((1..200).map(|n| format!(r#"{{"name": "{n}", "extends": "{}"}}"#, n - 1)));
        for _ in 0..2 {
            chain.reverse();
            let text = format!(r#"{{"themes": [{}]}}"#, chain.join(","));
            let parsed = load_all(&[&text]).remove(0).expect("reads");
            assert_eq!(parsed.themes.len(), 200);
            assert!(parsed.themes.iter().all(|theme| !theme.mode.is_dark()));
        }
    }

    /// What Kit would pass over without a word, and the fonts and sizes
    /// rho-ui's settings own, are each a warning, and the rest reads.
    #[test]
    fn what_kit_would_pass_over_is_a_warning() {
        let text = r##"{"themes": [{
            "name": "Loud", "mode": "dark", "font.size": 20, "colours": {}, "extends": 3,
            "colors": {"backgrund": "#000000", "border": "#zzz", "foreground": "#eeeeee"}
        }]}"##;
        let parsed = load_all(&[text]).remove(0).expect("reads");
        assert_eq!(parsed.themes[0].font_size, None);
        assert_eq!(
            parsed.themes[0].colors.foreground.as_deref(),
            Some("#eeeeee")
        );
        assert_eq!(
            parsed.warnings,
            [
                "Loud: \"extends\" isn't a theme's name, so it's left out",
                "Loud: no key is called \"colours\"",
                "Loud: no color is called \"backgrund\"",
                "Loud: border: \"#zzz\" isn't a color",
                "Loud: \"font.size\" is left out: Rho UI's settings choose that",
            ]
        );
    }

    /// Customize's stub reads, as a theme that extends the base.
    #[test]
    fn a_stub_extends_its_base() {
        let themes = Themes::bundled();
        let base = &themes.get("Tokyo Night").expect("bundled").config;
        let parsed = themes
            .check(Ok(&stub("Tokyo Night Custom", base)))
            .expect("reads");
        let theme = &parsed.themes[0];
        assert_eq!(
            (theme.name.as_ref(), theme.mode),
            ("Tokyo Night Custom", ThemeMode::Dark)
        );
        assert_eq!(theme.colors.background, base.colors.background);
    }
}
