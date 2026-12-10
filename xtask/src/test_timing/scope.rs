//! Which lines of which files are test code.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use anyhow::{ensure, Result};

use syn::{
    spanned::Spanned,
    visit::{self, Visit},
};

use super::File;

/// Whether all of `file` (a `/`-separated path) is test code by its name.
fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_support")
        || file
            .split('/')
            .any(|dir| dir == "tests" || dir == "ui_tests")
}

/// What the check needs of a parsed file; lines are 1-based and inclusive.
pub(super) struct Parsed {
    /// The items a test-only `cfg` gates, attributes included.
    gated: Vec<(usize, usize)>,
    /// Every function's body, for the rules that read one function.
    pub(super) fns: Vec<(usize, usize)>,
    /// Its top-level `mod x;` declarations.
    decls: Vec<Decl>,
    /// Its own `#![cfg(..)]` holds only in test builds.
    gated_whole: bool,
}

/// A top-level `mod x;`.
struct Decl {
    test: bool,
    name: String,
    path: Option<String>,
}

/// Parses `raw`, the text of `file`, with syn; an error names the file.
pub(super) fn parse(file: &str, raw: &str) -> Result<Parsed> {
    let parsed = syn::parse_file(raw).map_err(|error| {
        let at = error.span().start();
        anyhow::anyhow!(
            "{file}:{}:{}: syn can't parse it: {error} (the check's parser may be \
             behind the language; try `cargo update -p syn@3`)",
            at.line,
            at.column + 1
        )
    })?;
    let mut visitor = Visitor {
        gated: Vec::new(),
        fns: Vec::new(),
    };
    visitor.visit_file(&parsed);
    let decls = parsed
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(module) if module.content.is_none() => Some(Decl {
                test: is_test_gated(&module.attrs),
                name: module.ident.to_string(),
                path: module.attrs.iter().find_map(path_attr),
            }),
            _ => None,
        })
        .collect();
    Ok(Parsed {
        gated_whole: is_test_gated(&parsed.attrs),
        gated: visitor.gated,
        fns: visitor.fns,
        decls,
    })
}

struct Visitor {
    gated: Vec<(usize, usize)>,
    fns: Vec<(usize, usize)>,
}

fn lines(span: proc_macro2::Span) -> (usize, usize) {
    (span.start().line, span.end().line)
}

impl Visitor {
    fn gate(&mut self, attrs: &[syn::Attribute], node: &impl Spanned) {
        if is_test_gated(attrs) {
            self.gated.push(lines(node.span()));
        }
    }
}

impl<'ast> Visit<'ast> for Visitor {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if let Some(attrs) = item_attrs(item) {
            self.gate(attrs, item);
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs = match item {
            syn::ImplItem::Const(item) => &item.attrs,
            syn::ImplItem::Fn(item) => &item.attrs,
            syn::ImplItem::Type(item) => &item.attrs,
            syn::ImplItem::Macro(item) => &item.attrs,
            _ => &Vec::new(),
        };
        self.gate(attrs, item);
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        let attrs = match item {
            syn::TraitItem::Const(item) => &item.attrs,
            syn::TraitItem::Fn(item) => &item.attrs,
            syn::TraitItem::Type(item) => &item.attrs,
            syn::TraitItem::Macro(item) => &item.attrs,
            _ => &Vec::new(),
        };
        self.gate(attrs, item);
        visit::visit_trait_item(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.fns.push(lines(item.block.span()));
        visit::visit_item_fn(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.fns.push(lines(item.block.span()));
        visit::visit_impl_item_fn(self, item);
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(body) = &item.default {
            self.fns.push(lines(body.span()));
        }
        visit::visit_trait_item_fn(self, item);
    }
}

fn item_attrs(item: &syn::Item) -> Option<&Vec<syn::Attribute>> {
    use syn::Item;
    Some(match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => return None,
    })
}

/// The `#[path = ".."]` among `attr`.
fn path_attr(attr: &syn::Attribute) -> Option<String> {
    let syn::Meta::NameValue(pair) = &attr.meta else {
        return None;
    };
    if !pair.path.is_ident("path") {
        return None;
    }
    str_lit(&pair.value)
}

/// The test lines of each of `files`:
/// all of a test file, which is one [`is_test_file`] names, a test-gated
/// `mod x;` (or a test file's `mod x;`) leads to, or a file whose own
/// `#![cfg(..)]` is test-only; and the test-gated items of the others.
pub(super) fn test_lines(files: &[File]) -> Result<Vec<Vec<bool>>> {
    let index: BTreeMap<PathBuf, usize> = files
        .iter()
        .enumerate()
        .map(|(i, file)| (normalize(&file.path), i))
        .collect();
    let mut whole: BTreeSet<usize> = files
        .iter()
        .enumerate()
        .filter(|(_, file)| file.parsed.gated_whole || is_test_file(&file.name))
        .map(|(i, _)| i)
        .collect();
    // Each file once as a test file, once for its test-gated `mod x;`.
    let mut followed: BTreeSet<(usize, bool)> = BTreeSet::new();
    loop {
        let mut found = Vec::new();
        for (i, File { path, parsed, .. }) in files.iter().enumerate() {
            let all = whole.contains(&i);
            if !followed.insert((i, all)) {
                continue;
            }
            for decl in parsed.decls.iter().filter(|decl| all || decl.test) {
                let target = normalize(&resolve(path, decl)?);
                let target = *index.get(&target).ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}: `mod` names {}, outside crates/",
                        path.display(),
                        target.display()
                    )
                })?;
                found.push(target);
            }
        }
        let before = whole.len();
        whole.extend(found);
        if whole.len() == before {
            break;
        }
    }
    Ok(files
        .iter()
        .enumerate()
        .map(|(i, file)| {
            let mut lines = vec![whole.contains(&i); file.source.lines()];
            for (from, to) in &file.parsed.gated {
                let end = (*to).min(lines.len());
                lines[from - 1..end].fill(true);
            }
            lines
        })
        .collect())
}

/// `path` with its `.` and `..` resolved, as a `#[path = "../x.rs"]` has.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// The value of a string literal.
fn str_lit(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(text),
            ..
        }) => Some(text.value()),
        _ => None,
    }
}

/// Whether a `#[cfg(..)]` (or `#![cfg(..)]`) among `attrs` holds only in
/// test builds.
fn is_test_gated(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .is_ok_and(|predicate| test_only(&predicate))
    })
}

/// Whether a `cfg` predicate holds only in test builds: `test` or
/// `feature = "test-support"`, alone, in an `all(..)`, or as every term of
/// an `any(..)`.
fn test_only(predicate: &syn::Meta) -> bool {
    let test_term = |meta: &syn::Meta| match meta {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::NameValue(pair) => {
            pair.path.is_ident("feature")
                && str_lit(&pair.value).is_some_and(|name| name == "test-support")
        }
        syn::Meta::List(_) => false,
    };
    if test_term(predicate) {
        return true;
    }
    let syn::Meta::List(list) = predicate else {
        return false;
    };
    let Ok(terms) = list.parse_args_with(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
    ) else {
        return false;
    };
    if list.path.is_ident("all") {
        terms.iter().any(test_only)
    } else if list.path.is_ident("any") {
        !terms.is_empty() && terms.iter().all(test_term)
    } else {
        false
    }
}

/// The file the `mod x;` `decl`, declared in `file`, names; an error when
/// there is none.
fn resolve(file: &Path, decl: &Decl) -> Result<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new(""));
    if let Some(path) = &decl.path {
        let path = dir.join(path);
        ensure!(
            path.is_file(),
            "{}: `#[path]` names no file: {}",
            file.display(),
            path.display()
        );
        return Ok(path);
    }
    let name = &decl.name;
    // A crate root, or an integration test's, declares modules beside it.
    let root = matches!(
        file.file_name().and_then(|name| name.to_str()),
        Some("mod.rs" | "lib.rs" | "main.rs")
    ) || dir.file_name().is_some_and(|name| name == "tests");
    let base = if root {
        dir.to_path_buf()
    } else {
        dir.join(file.file_stem().unwrap_or_default())
    };
    let candidates = [
        base.join(format!("{name}.rs")),
        base.join(name).join("mod.rs"),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow::anyhow!("{}: `mod {name};` names no file", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_test_only_cfg_gates_test_code() {
        let cases = [
            ("test", true),
            ("all(test, unix)", true),
            ("all(feature = \"test-support\", local)", true),
            ("any(test, feature = \"test-support\")", true),
            ("feature = \"test-support\"", true),
            ("any(unix, test)", false),
            ("not(test)", false),
            ("all(not(test), unix)", false),
            ("feature = \"other\"", false),
            ("unix", false),
        ];
        for (predicate, want) in cases {
            let meta: syn::Meta = syn::parse_str(predicate).expect("a cfg predicate");
            assert_eq!(test_only(&meta), want, "{predicate}");
        }
    }
}
