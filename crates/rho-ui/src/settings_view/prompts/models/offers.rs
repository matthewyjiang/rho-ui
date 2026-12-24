//! The models a per-model prompt's dialog offers: those its Rho lists, and
//! any other the user types as `provider/model` in the search.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    searchable_list::SearchableListChange,
    select::{SelectDelegate, SelectItem},
    IndexPath,
};
use gpui_kit::{
    div, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Task, Window,
};
use rho_ui_core::ModelRef;

/// A model the dialog offers.
#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    pub(super) model: ModelRef,
    /// The model as rho writes it.
    title: SharedString,
    /// What the daemon calls it, which a search matches too.
    label: String,
}

impl Offer {
    pub(super) fn new(model: ModelRef, label: String) -> Self {
        let title = model.to_string().into();
        Self {
            model,
            title,
            label,
        }
    }
}

impl SelectItem for Offer {
    type Value = ModelRef;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &ModelRef {
        &self.model
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(SharedString::from(format!(
                "model-prompt-choice/{}",
                self.title
            )))
            .test_support()
            .child(self.title.clone())
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.title.to_lowercase().contains(&query) || self.label.to_lowercase().contains(&query)
    }
}

/// The models offered, and, as the user searches for one that isn't there,
/// the model they typed.
pub(super) struct Offers {
    all: Vec<Offer>,
    /// Those the search matches.
    shown: Vec<Offer>,
}

impl Offers {
    pub(super) fn new(all: Vec<Offer>) -> Self {
        Self {
            shown: all.clone(),
            all,
        }
    }
}

impl SelectDelegate for Offers {
    type Item = Offer;

    fn items_count(&self, _: usize) -> usize {
        self.shown.len()
    }

    fn item(&self, ix: IndexPath) -> Option<&Offer> {
        self.shown.get(ix.row)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        Offer: SelectItem<Value = V>,
        V: PartialEq,
    {
        self.shown
            .iter()
            .position(|it| it.value() == value)
            .map(|row| IndexPath::default().row(row))
    }

    fn perform_search(&mut self, query: &str, _: &mut Window, _: &mut App) -> Task<()> {
        let matched = self.all.iter().filter(|it| it.matches(query));
        let typed = typed_model(query).filter(|typed| self.all.iter().all(|it| it.model != *typed));
        self.shown = matched
            .cloned()
            .chain(typed.map(|typed| Offer::new(typed, String::new())))
            .collect();
        Task::ready(())
    }

    /// Picks the one model, and offers it from then on, though it was typed.
    fn on_will_change(
        &mut self,
        selection: &mut Vec<(IndexPath, Offer)>,
        changes: &[SearchableListChange],
    ) {
        let picked = changes.iter().find_map(|change| match change {
            SearchableListChange::Select { index } => Some((*index, self.item(*index)?.clone())),
            SearchableListChange::Deselect { .. } => None,
        });
        let Some((ix, picked)) = picked else {
            return;
        };
        if self.all.iter().all(|it| it.model != picked.model) {
            self.all.push(picked.clone());
        }
        *selection = vec![(ix, picked)];
    }
}

/// The model `text` names as `provider/model`, if it does.
fn typed_model(text: &str) -> Option<ModelRef> {
    let (provider, model) = text.trim().split_once('/')?;
    let named = |part: &str| !part.is_empty() && !part.contains(char::is_whitespace);
    (named(provider) && named(model)).then(|| ModelRef::new(provider, model))
}
