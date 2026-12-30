//! Export Kit's resolved colors, not a second implementation of its defaults.
use super::{Hsla, Offered, Theme, ThemeMode, Themes};
use serde_json::{json, Value};
use std::fs;

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "rounded and clamped to a byte; GPUI's packed conversion truncates instead"
)]
fn byte(channel: f32) -> u8 {
    (channel.clamp(0., 1.) * 255.).round() as u8
}

fn hex(color: Hsla) -> String {
    let rgb = color.to_rgb();
    let [r, g, b, a] = [rgb.r, rgb.g, rgb.b, rgb.a].map(byte);
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn palette(offered: &Offered) -> Value {
    let mut t = Theme::default();
    t.apply_config(&offered.config);
    let mut syntax = json!({});
    for key in [
        "comment",
        "keyword",
        "string",
        "number",
        "title",
        "attribute",
        "type",
        "operator",
    ] {
        if let Some(style) = t.highlight_theme.style.syntax.style(key) {
            let mut item = json!({});
            if let Some(color) = style.color {
                item["color"] = hex(color).into();
            }
            if let Some(weight) = style.font_weight {
                item["font_weight"] = weight
                    .0
                    .to_string()
                    .parse::<u16>()
                    .expect("integer font weight")
                    .into();
            }
            if let Some(font) = style.font_style {
                item["font_style"] = format!("{font:?}").to_lowercase().into();
            }
            syntax[key] = item;
        }
    }
    // NSH shares a missing syntax color with the other mode. Word operators
    // normally follow keywords, not the other palette's operators.
    if syntax["operator"]["color"].is_null() {
        syntax["operator"] = syntax["keyword"].clone();
    }
    let mut colors = json!({"comment":syntax["comment"]["color"],"syntax":syntax});
    for (key, color) in [
        ("background", t.background),
        ("foreground", t.foreground),
        ("card", t.group_box),
        ("card-foreground", t.group_box_foreground),
        ("popover", t.popover),
        ("popover-foreground", t.popover_foreground),
        ("primary", t.primary),
        ("primary-foreground", t.primary_foreground),
        ("secondary", t.secondary),
        ("secondary-foreground", t.secondary_foreground),
        ("muted", t.muted),
        ("muted-foreground", t.muted_foreground),
        ("accent", t.accent),
        ("accent-foreground", t.accent_foreground),
        ("destructive", t.danger),
        ("border", t.border),
        ("input", t.input),
        ("ring", t.ring),
        ("link", t.link),
        ("thought", t.magenta),
        ("added", t.success),
        ("removed", t.danger),
        ("chrome", t.title_bar),
        ("selection", t.selection),
        ("overlay", t.overlay),
        ("red", t.red),
        ("green", t.green),
    ] {
        colors[key] = hex(color).into();
    }
    json!({"name":offered.name().to_string(), "colors": colors})
}

#[test]
fn phone_catalog_matches_bundled_themes() {
    let themes = Themes::bundled();
    let group = |mode| themes.of(mode).map(palette).collect::<Vec<_>>();
    let catalog = json!({"light":group(ThemeMode::Light),"dark":group(ThemeMode::Dark)});
    let path = "../../phone/catalog.json";
    if std::env::var_os("RHO_UPDATE_PHONE_THEMES").is_some() {
        let mut text = serde_json::to_string_pretty(&catalog).unwrap();
        text.push('\n');
        fs::write(path, text).unwrap();
    }
    let saved = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    assert!(saved.as_ref() == Some(&catalog), "Refresh phone/catalog.json: RHO_UPDATE_PHONE_THEMES=1 cargo test -p rho-ui phone_catalog_matches_bundled_themes");
}
