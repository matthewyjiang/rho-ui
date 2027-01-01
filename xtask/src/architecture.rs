//! Production files count whole lines, including inline tests. Dedicated test
//! files, fakes and the separate phone workspace have no budget here.

use std::{collections::BTreeMap, env, fs, path::Path, process::Command};

use anyhow::{ensure, Context as _, Result};

const MANIFEST: &str = "xtask/architecture.json";
const LINES: usize = 1_000;
const VIEWS: [(&str, &str); 2] = [
    ("crates/rho-ui/src/app.rs", "RhoApp"),
    ("crates/rho-ui/src/session_view.rs", "SessionView"),
];

type Sizes = BTreeMap<String, usize>;

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    Check,
    Refresh,
}

pub(crate) fn check(root: &Path, mode: Mode) -> Result<()> {
    let path = root.join(MANIFEST);
    let ceilings: Sizes = serde_json::from_slice(&fs::read(&path)?)?;
    if let Some(base) = base_ceilings(root)? {
        check_ceilings(&base, &ceilings)?;
    }
    let measured = measure(root)?;
    check_sizes(&measured, &ceilings)?;
    if matches!(mode, Mode::Refresh) {
        let mut json = serde_json::to_string_pretty(&measured)?;
        json.push('\n');
        fs::write(path, json)?;
    }
    println!(
        "check-architecture: {} files over {LINES} lines, {} view types within budget",
        measured.len() - VIEWS.len(),
        VIEWS.len()
    );
    Ok(())
}

/// Compare local edits with HEAD. CI checks the whole PR against its base.
fn base_ceilings(root: &Path) -> Result<Option<Sizes>> {
    let base = env::var("ARCHITECTURE_BASE").unwrap_or_else(|_| "HEAD".into());
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let output = Command::new("git").current_dir(root).args(args).output()?;
        ensure!(
            output.status.success(),
            "reading {MANIFEST} at {base}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output.stdout)
    };
    if git(&["ls-tree", &base, "--", MANIFEST])?.is_empty() {
        // The change introducing the check has no previous manifest.
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&git(&[
        "show",
        &format!("{base}:{MANIFEST}"),
    ])?)?))
}

fn measure(root: &Path) -> Result<Sizes> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root.join("crates"))? {
        let dir = entry?.path();
        if dir.join("src").is_dir() {
            crate::rust_files(&dir.join("src"), &mut paths)?;
        }
        let build = dir.join("build.rs");
        if build.is_file() {
            paths.push(build);
        }
    }
    crate::rust_files(&root.join("xtask/src"), &mut paths)?;
    let mut sizes = Sizes::new();
    for path in paths {
        let file = path
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        if crate::is_test_file(&file)
            || file.ends_with("_test.rs")
            || file.split('/').any(|part| part.starts_with("fake_"))
        {
            continue;
        }
        let source = fs::read_to_string(&path).with_context(|| format!("reading {file}"))?;
        let lines = source.lines().count();
        if lines > LINES {
            sizes.insert(file, lines);
        }
    }
    for (file, name) in VIEWS {
        let source =
            fs::read_to_string(root.join(file)).with_context(|| format!("reading {file}"))?;
        let parsed = syn::parse_file(&source).with_context(|| format!("parsing {file}"))?;
        let fields = parsed
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Struct(view) if view.ident == name => Some(view.fields.len()),
                _ => None,
            })
            .with_context(|| {
                format!("{file}: missing struct {name}; update its location in VIEWS")
            })?;
        sizes.insert(name.into(), fields);
    }
    Ok(sizes)
}

fn check_ceilings(base: &Sizes, ceilings: &Sizes) -> Result<()> {
    for (key, size) in ceilings {
        let previous = base.get(key).with_context(|| {
            format!("{key}: new ceiling {size}; don't add exceptions to {MANIFEST}")
        })?;
        ensure!(
            size <= previous,
            "{key}: ceiling raised from {previous} to {size}; restore or lower it"
        );
    }
    Ok(())
}

fn check_sizes(measured: &Sizes, ceilings: &Sizes) -> Result<()> {
    let mut errors = Vec::new();
    for (key, &size) in measured {
        let (unit, ceiling) = if Path::new(key).extension().is_some() {
            ("lines", ceilings.get(key).copied().unwrap_or(LINES))
        } else {
            (
                "fields",
                *ceilings
                    .get(key)
                    .with_context(|| format!("{key}: restore its field ceiling in {MANIFEST}"))?,
            )
        };
        if size > ceiling {
            errors.push(format!(
                "{key}: {size} {unit}, ceiling {ceiling} ({} over)",
                size - ceiling
            ));
        }
    }
    ensure!(
        errors.is_empty(),
        "{}\nRemove duplication or move a responsibility and its state behind a private API. \
         See docs/architecture.md#splitting-a-view.\n\
         Run `cargo xtask check-architecture` again. `--refresh` only lowers ceilings.",
        errors.join("\n")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_view_needs_no_manifest_edit_but_refresh_locks_in_the_gain() {
        let before = Sizes::from([("view.rs".into(), LINES + 1), ("View".into(), 3)]);
        let smaller = Sizes::from([("View".into(), 2)]);
        check_sizes(&smaller, &before).expect("a smaller view fits the existing ceilings");
        check_ceilings(&before, &smaller).expect("a refresh can lower or remove ceilings");
        let error = check_sizes(&before, &smaller)
            .expect_err("both sizes grew")
            .to_string();
        assert!(error.contains("view.rs") && error.contains("3 fields"));
        assert!(check_ceilings(&smaller, &before).is_err());
        assert!(check_ceilings(&smaller, &Sizes::from([("view.rs".into(), LINES + 1)])).is_err());
    }
}
