//! How the user arranged the model list's groups: the order of rho's
//! provider groups, and which groups are folded, a runtime's section or a
//! provider's. One arrangement for every picker and machine, keyed by
//! provider ID and runtime, remembered in the state database one ID a line.

use std::collections::HashSet;

use gpui_kit::{App, BorrowAppContext as _, Global, SharedString};
use rho_ui_core::Runtime;

use super::model_list::runtime_id;
use crate::store::{Key, StateDb};

/// A group of the model list the user can fold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Group {
    /// A runtime's section.
    Runtime(Runtime),
    /// One of rho's providers, by ID.
    Provider(SharedString),
}

/// Where a dragged provider group lands beside the one it was dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Before,
    After,
}

/// The arrangement, a global.
#[derive(Debug)]
pub(crate) struct ModelGroups {
    /// Provider IDs in the order the user put them; a provider missing
    /// here follows them, in rho's order.
    order: Vec<SharedString>,
    folded_providers: HashSet<SharedString>,
    /// By [`runtime_id`].
    folded_runtimes: HashSet<String>,
    db: StateDb,
}

impl Global for ModelGroups {}

impl ModelGroups {
    pub(crate) fn load(db: &StateDb) -> Self {
        let ids = |key: Key| -> Vec<String> {
            db.get(key)
                .unwrap_or_default()
                .lines()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect()
        };
        Self {
            order: ids(Key::ModelProviderOrder)
                .into_iter()
                .map(SharedString::from)
                .collect(),
            folded_providers: ids(Key::FoldedModelProviders)
                .into_iter()
                .map(SharedString::from)
                .collect(),
            folded_runtimes: ids(Key::FoldedModelRuntimes).into_iter().collect(),
            db: db.clone(),
        }
    }

    /// Whether `group` is folded.
    pub(super) fn is_folded(&self, group: &Group) -> bool {
        match group {
            Group::Runtime(runtime) => self.folded_runtimes.contains(runtime_id(*runtime)),
            Group::Provider(id) => self.folded_providers.contains(id),
        }
    }

    /// Where provider `id` goes among the groups: its place in the user's
    /// order, or after every placed one.
    pub(super) fn place(&self, id: &str) -> usize {
        self.order
            .iter()
            .position(|placed| placed == id)
            .unwrap_or(usize::MAX)
    }

    /// Folds `group`, or opens it, and saves the folds.
    pub(super) fn toggle(group: &Group, cx: &mut App) {
        cx.update_global(|this: &mut Self, _| match group {
            Group::Runtime(runtime) => {
                let id = runtime_id(*runtime);
                if !this.folded_runtimes.remove(id) {
                    this.folded_runtimes.insert(id.to_owned());
                }
                this.db
                    .set(Key::FoldedModelRuntimes, &lines(&this.folded_runtimes));
            }
            Group::Provider(id) => {
                if !this.folded_providers.remove(id) {
                    this.folded_providers.insert(id.clone());
                }
                this.db
                    .set(Key::FoldedModelProviders, &lines(&this.folded_providers));
            }
        });
    }

    /// Moves provider `moved` to `side` of `target`, where a drag dropped
    /// it, given the providers `shown` in the order shown, and saves the
    /// order.
    pub(super) fn reorder(
        moved: &SharedString,
        side: Side,
        target: &SharedString,
        shown: &[SharedString],
        cx: &mut App,
    ) {
        cx.update_global(|this: &mut Self, _| {
            this.order = reordered(&this.order, shown, moved, side, target);
            this.db.set(Key::ModelProviderOrder, &this.order.join("\n"));
        });
    }
}

/// `ids` one a line, sorted so the saved text doesn't churn.
fn lines(ids: &HashSet<impl AsRef<str>>) -> String {
    let mut ids: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
    ids.sort_unstable();
    ids.join("\n")
}

/// The order `order` becomes when `moved` lands at `side` of `target`,
/// with the providers `shown` that it lacks added after it, in the order
/// shown. Providers this machine doesn't list keep their places, for the
/// machines that do.
fn reordered(
    order: &[SharedString],
    shown: &[SharedString],
    moved: &SharedString,
    side: Side,
    target: &SharedString,
) -> Vec<SharedString> {
    let unplaced: Vec<SharedString> = shown
        .iter()
        .filter(|id| !order.contains(id))
        .cloned()
        .collect();
    let mut order: Vec<SharedString> = order.iter().cloned().chain(unplaced).collect();
    // Where `target` is once `moved` is out; nowhere on itself.
    let Some(at) = order
        .iter()
        .filter(|id| *id != moved)
        .position(|id| id == target)
    else {
        return order;
    };
    order.retain(|id| id != moved);
    let at = match side {
        Side::Before => at,
        Side::After => at + 1,
    };
    order.insert(at, moved.clone());
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[&str]) -> Vec<SharedString> {
        ids.iter()
            .map(|id| SharedString::from(id.to_string()))
            .collect()
    }

    /// A drop of `moved` at `side` of `target`, and the order it makes.
    struct Drop {
        why: &'static str,
        saved: &'static [&'static str],
        shown: &'static [&'static str],
        moved: &'static str,
        side: Side,
        target: &'static str,
        after: &'static [&'static str],
    }

    /// A drop puts the group beside its target, and a provider another
    /// machine lists keeps its place among the rest.
    #[test]
    fn a_drop_moves_one_group_and_keeps_the_others_places() {
        let cases = [
            Drop {
                why: "first drag: rho's order, saved",
                saved: &[],
                shown: &["a", "b", "c"],
                moved: "c",
                side: Side::Before,
                target: "a",
                after: &["c", "a", "b"],
            },
            Drop {
                why: "down past its neighbour",
                saved: &["a", "b", "c"],
                shown: &["a", "b", "c"],
                moved: "a",
                side: Side::After,
                target: "b",
                after: &["b", "a", "c"],
            },
            Drop {
                why: "another machine's provider stays put",
                saved: &["x", "a", "b"],
                shown: &["a", "b"],
                moved: "b",
                side: Side::Before,
                target: "a",
                after: &["x", "b", "a"],
            },
            Drop {
                why: "dropped on itself: nothing moves",
                saved: &["a", "b"],
                shown: &["a", "b"],
                moved: "b",
                side: Side::Before,
                target: "b",
                after: &["a", "b"],
            },
            Drop {
                why: "a new provider joins after the saved ones",
                saved: &["b", "a"],
                shown: &["b", "a", "n"],
                moved: "n",
                side: Side::Before,
                target: "b",
                after: &["n", "b", "a"],
            },
        ];
        for case in cases {
            let got = reordered(
                &ids(case.saved),
                &ids(case.shown),
                &case.moved.into(),
                case.side,
                &case.target.into(),
            );
            assert_eq!(got, ids(case.after), "{}", case.why);
        }
    }
}
