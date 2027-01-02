//! That the app bundles each icon it draws.

use std::collections::BTreeSet;

use gpui_kit::{AssetSource as _, SharedString};

use crate::Assets;

/// Every icon of Lucide's full catalog the source names (imported as
/// `Lucide`) is in the app's assets: one left out of [`ExtraIcons`]
/// draws nothing, without a word.
#[test]
fn every_lucide_icon_named_is_bundled() {
    fn sources(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("the source directory reads") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(std::fs::read_to_string(&path).expect("a source file reads"));
            }
        }
    }
    let mut texts = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut texts,
    );
    let mut names: Vec<&str> = texts
        .iter()
        .flat_map(|text| text.split("Lucide::").skip(1))
        .filter_map(|rest| {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric())?;
            Some(&rest[..end]).filter(|name| !name.is_empty())
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    assert!(
        names.contains(&"Timer"),
        "the scan finds the names: {names:?}"
    );
    let missing: Vec<&str> = names
        .into_iter()
        .filter(|name| {
            // Lucide's file names: `Columns2` is `columns-2.svg`.
            let mut stem = String::new();
            let mut last: Option<char> = None;
            for c in name.chars() {
                let starts_word = c.is_ascii_uppercase()
                    || (c.is_ascii_digit() && !last.is_some_and(|l| l.is_ascii_digit()));
                if starts_word && last.is_some() {
                    stem.push('-');
                }
                stem.push(c.to_ascii_lowercase());
                last = Some(c);
            }
            let path = format!("icons/{stem}.svg");
            !Assets.load(&path).is_ok_and(|icon| icon.is_some())
        })
        .collect();
    assert_eq!(missing, Vec::<&str>::new(), "add them to `ExtraIcons`");
}

/// Every icon of Kit's default bundle, which its components draw from,
/// is in the app's assets: one a newer Kit adds would be blank in a
/// browser.
#[test]
fn every_icon_of_kits_bundle_is_bundled() {
    let kit = gpui_kit::assets::Assets::new("")
        .list("icons/")
        .expect("Kit lists its icons");
    assert!(!kit.is_empty(), "Kit has a default bundle");
    let missing: Vec<_> = kit
        .into_iter()
        .filter(|path| !Assets.load(path).is_ok_and(|icon| icon.is_some()))
        .collect();
    assert_eq!(
        missing,
        Vec::<SharedString>::new(),
        "add them to `KitIcons`"
    );
}

/// `rho-ui.d.ts` names each icon that a custom panel can draw, and no
/// other: an editor completes and checks them by it.
#[test]
fn a_panels_icons_are_the_bundled_ones() {
    let types = include_str!("../panel/rho-ui.d.ts");
    let (_, icons) = types.split_once("export type Icon =").expect("the type");
    let (icons, _) = icons.split_once(';').expect("its end");
    let named: BTreeSet<&str> = icons.split('"').skip(1).step_by(2).collect();
    let paths = Assets.list("icons/").expect("the app lists its icons");
    let bundled: BTreeSet<&str> = paths
        .iter()
        .filter_map(|path| path.strip_prefix("icons/")?.strip_suffix(".svg"))
        .collect();
    assert_eq!(named, bundled);
}
