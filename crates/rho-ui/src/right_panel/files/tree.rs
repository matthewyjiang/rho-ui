//! The files of a session's folder, listed and sorted into the tree the
//! Files surface shows.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use gpui_kit::component::tree::TreeItem;
use gpui_kit::{BackgroundExecutor, SharedString};
use rho_ui_core::{Files, Host};

use super::find::Index;
use crate::folders::{NoHost, ReadError};

/// The most of the file list the surface reads, in bytes of paths; past
/// it the list says it stopped. 8 MiB held 114,000 paths copied from a
/// 32,000-file monorepo (t3code); in a debug build, parsing and sorting
/// them off the UI thread took 235 ms and making the tree's items on it
/// 46 ms.
pub(super) const LIST_LIMIT: usize = 8 << 20;

/// A folder or file of the tree, as [`nodes`] sorts them.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) name: String,
    /// From the session's folder: the tree's ID for it.
    pub(super) path: String,
    /// What a folder holds; `None` for a file.
    pub(super) children: Option<Vec<Node>>,
}

/// A folder's files, and what shows them.
pub(super) struct Listed {
    pub(super) files: Files,
    pub(super) nodes: Vec<Node>,
    pub(super) index: Index,
}

/// Lists the files in `folder` through `host`, up to [`LIST_LIMIT`], and
/// sorts them on `executor`.
pub(super) async fn list(
    host: Result<Host, NoHost>,
    folder: PathBuf,
    executor: BackgroundExecutor,
) -> Result<Listed, ReadError> {
    let limit = u64::try_from(LIST_LIMIT).unwrap_or(u64::MAX);
    let files = host?.files(&folder, limit).await?;
    executor
        .spawn(async move {
            Ok(Listed {
                nodes: nodes(&files.paths),
                index: Index::of(&files.paths),
                files,
            })
        })
        .await
}

/// `paths` as a tree: in each folder, its folders and then its files, each
/// by name, ignoring case.
pub(super) fn nodes(paths: &[String]) -> Vec<Node> {
    #[derive(Default)]
    struct Folder<'a> {
        folders: BTreeMap<&'a str, Folder<'a>>,
        files: Vec<&'a str>,
    }

    fn sorted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        let mut names: Vec<&str> = names.collect();
        names.sort_by_cached_key(|name| (name.to_lowercase(), *name));
        names
    }

    fn into_nodes(mut folder: Folder<'_>, prefix: &str) -> Vec<Node> {
        let path = |name: &str| {
            if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            }
        };
        let names = sorted(folder.folders.keys().copied());
        let folders = names.into_iter().map(|name| {
            let inner = folder.folders.remove(name).unwrap_or_default();
            let path = path(name);
            Node {
                name: name.to_owned(),
                children: Some(into_nodes(inner, &path)),
                path,
            }
        });
        let mut nodes: Vec<Node> = folders.collect();
        nodes.extend(
            sorted(folder.files.into_iter())
                .into_iter()
                .map(|name| Node {
                    name: name.to_owned(),
                    path: path(name),
                    children: None,
                }),
        );
        nodes
    }

    let mut root = Folder::default();
    for path in paths {
        let (parents, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut folder = &mut root;
        for part in parents.split('/').filter(|part| !part.is_empty()) {
            folder = folder.folders.entry(part).or_default();
        }
        folder.files.push(name);
    }
    into_nodes(root, "")
}

/// [`nodes`] of `paths` and `unlisted`: those outside the folder first, by
/// their whole paths.
pub(super) fn nodes_with(paths: &[String], unlisted: &[String]) -> Vec<Node> {
    let (outside, inside): (Vec<&String>, Vec<&String>) =
        (unlisted.iter()).partition(|path| Path::new(path).has_root());
    let all: Vec<String> = paths.iter().chain(inside).cloned().collect();
    let outside = outside.into_iter().map(|path| Node {
        name: path.clone(),
        path: path.clone(),
        children: None,
    });
    outside.chain(nodes(&all)).collect()
}

/// The tree's items for `nodes`, the folders in `expanded` open.
pub(super) fn items(nodes: &[Node], expanded: &HashSet<SharedString>) -> Vec<TreeItem> {
    nodes
        .iter()
        .map(|node| {
            let id = SharedString::from(node.path.clone());
            let item = TreeItem::new(id.clone(), node.name.clone());
            match &node.children {
                None => item,
                Some(children) => item
                    .expanded(expanded.contains(&id))
                    .children(items(children, expanded)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Folders come before files, and names sort ignoring case.
    #[test]
    fn the_tree_puts_folders_first_by_name() {
        let paths = ["b.txt", "src/z.rs", "A.txt", "Docs/x.md", "src/a/b.rs"];
        let paths: Vec<String> = paths.iter().map(|&path| path.to_owned()).collect();
        let names = |nodes: &[Node]| -> Vec<String> {
            nodes.iter().map(|node| node.path.clone()).collect()
        };
        let tree = nodes(&paths);
        assert_eq!(names(&tree), ["Docs", "src", "A.txt", "b.txt"]);
        let src = tree[1].children.as_deref().unwrap();
        assert_eq!(names(src), ["src/a", "src/z.rs"]);
        assert_eq!(names(src[0].children.as_deref().unwrap()), ["src/a/b.rs"]);
    }
}
