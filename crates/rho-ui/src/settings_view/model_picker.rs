//! A searchable picker of the models a machine's daemon lists
//! (`rho/model/list`), as far as a model's runtimes allow, kept current as
//! the daemon's list and the value it shows change. The rho page's model
//! settings use one each ([`super::rho`]), and so do the agents whose model
//! Agents overrides ([`super::agents`]), whose list starts with the choice
//! that clears the override. A page keeps its own as [`ModelPickers`].

use std::collections::HashSet;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    select::{SearchableVec, SelectEvent, SelectItem, SelectState},
    IndexPath,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Subscription, Window,
};
use rho_ui_core::{
    agent_settings::{selection_name, ModelList, ModelRuntime, ModelSelection},
    shared_setup::plain,
};

use super::SettingsView;

pub(super) type ModelSelect = Entity<SelectState<SearchableVec<ModelItem>>>;

/// One choice of a model picker: a model, or `None` for the one that
/// clears what is set.
#[derive(Clone, PartialEq)]
pub(super) struct ModelItem {
    title: SharedString,
    value: Option<ModelSelection>,
    /// Its row's element ID, which tests find it by.
    id: SharedString,
}

impl ModelItem {
    /// Called by its provider and name, which a label may leave out.
    pub(super) fn in_full(mut self) -> Self {
        if let Some(value) = &self.value {
            self.title = plain(&selection_name(value)).into();
        }
        self
    }
}

impl SelectItem for ModelItem {
    type Value = Option<ModelSelection>;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Option<ModelSelection> {
        &self.value
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(self.id.clone())
            .test_support()
            .child(self.title.clone())
    }

    /// Matches the label, or the model's name as rho writes it.
    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.title.to_lowercase().contains(&query)
            || self
                .value
                .as_ref()
                .is_some_and(|value| selection_name(value).to_lowercase().contains(&query))
    }
}

/// What a picker lists, besides the models.
pub(super) struct Listing<'a> {
    /// Its rows' element IDs start with it, and end with the model's name,
    /// or `default` for `clear`.
    pub(super) ids: &'a str,
    pub(super) runtimes: &'a [ModelRuntime],
    /// The label of the first row, which clears what is set, if it may be.
    pub(super) clear: Option<&'a str>,
}

/// The rows a picker lists, in the daemon's order: `clear` first, then
/// rho's own models, then Claude Code's. The `current` model comes last
/// when the list lacks it, as one of a provider since signed out of.
pub(super) fn model_items(
    listing: &Listing<'_>,
    models: &ModelList,
    current: Option<&ModelSelection>,
) -> Vec<ModelItem> {
    let item = |title: String, value: Option<ModelSelection>| {
        let name = value
            .as_ref()
            .map_or_else(|| "default".to_owned(), selection_name);
        ModelItem {
            // The labels may be another machine's.
            title: plain(&title).into(),
            value,
            id: format!("{}{name}", listing.ids).into(),
        }
    };
    let mut items: Vec<ModelItem> = listing
        .clear
        .map(|label| item(label.to_owned(), None))
        .into_iter()
        .collect();
    if listing.runtimes.contains(&ModelRuntime::Rho) {
        items.extend(models.models.iter().map(|choice| {
            let value = ModelSelection::Rho {
                provider: choice.model.provider.clone(),
                model: choice.model.model.clone(),
            };
            item(choice.label.clone(), Some(value))
        }));
    }
    if listing.runtimes.contains(&ModelRuntime::ClaudeCli) {
        items.extend(models.claude_cli.iter().map(|model| {
            let value = ModelSelection::ClaudeCli {
                model: model.model.clone(),
            };
            item(model.label.clone(), Some(value))
        }));
    }
    if let Some(current) = current {
        if !items.iter().any(|it| it.value.as_ref() == Some(current)) {
            items.push(item(selection_name(current), Some(current.clone())));
        }
    }
    // Different providers can list the same display name. Keep both the
    // menu and the saved choice unambiguous without lengthening unique names.
    let mut seen = HashSet::new();
    let duplicates: HashSet<_> = items
        .iter()
        .filter(|item| !seen.insert(item.title.clone()))
        .map(|item| item.title.clone())
        .collect();
    for item in &mut items {
        if let Some(value) = &item.value {
            if duplicates.contains(&item.title) {
                item.title = plain(&format!("{} · {}", item.title, selection_name(value))).into();
            }
        }
    }
    items
}

/// What one picker of [`ModelPickers`] shows.
pub(super) struct Wanted<K> {
    pub(super) key: K,
    pub(super) items: Vec<ModelItem>,
    pub(super) current: Option<ModelSelection>,
    /// Leaves its picker as it is: a change it asked for is on its way,
    /// and it shows the value asked for, which `current` isn't yet.
    pub(super) held: bool,
}

/// A page's pickers, one per key.
pub(super) struct ModelPickers<K>(Vec<ModelPicker<K>>);

impl<K> Default for ModelPickers<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq> ModelPickers<K> {
    /// Makes the pickers those `wanted`: syncs each one kept, makes each
    /// new one, whose choices go to `pick` of its key, and drops the rest.
    pub(super) fn sync<P>(
        &mut self,
        wanted: Vec<Wanted<K>>,
        pick: impl Fn(&K) -> P,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) where
        P: Fn(Option<ModelSelection>, &mut App) + 'static,
    {
        self.0
            .retain(|picker| wanted.iter().any(|wanted| wanted.key == picker.key));
        for Wanted {
            key,
            items,
            current,
            held,
        } in wanted
        {
            if let Some(picker) = self.0.iter_mut().find(|picker| picker.key == key) {
                if !held {
                    picker.sync(items, current.as_ref(), window, cx);
                }
                continue;
            }
            let pick = pick(&key);
            let picker = ModelPicker::new(key, items, current.as_ref(), pick, window, cx);
            self.0.push(picker);
        }
    }

    /// The picker of `key`, once [`Self::sync`] made it.
    pub(super) fn get(&self, key: &K) -> Option<ModelSelect> {
        self.0
            .iter()
            .find(|picker| picker.key == *key)
            .map(|picker| picker.state.clone())
    }
}

/// The picker of one model value, found by its `key`.
struct ModelPicker<K> {
    key: K,
    /// What it lists, to tell when the daemon's list changed.
    items: Vec<ModelItem>,
    state: ModelSelect,
    _subscription: Subscription,
}

impl<K> ModelPicker<K> {
    /// A picker of `items`, showing `current`; `None` shows the clearing
    /// row if it lists one, else nothing. `pick` takes each choice the
    /// user confirms.
    fn new(
        key: K,
        items: Vec<ModelItem>,
        current: Option<&ModelSelection>,
        pick: impl Fn(Option<ModelSelection>, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        let selected = items
            .iter()
            .position(|item| item.value.as_ref() == current)
            .map(|row| IndexPath::default().row(row));
        let listed = SearchableVec::new(items.clone());
        let state = cx.new(|cx| SelectState::new(listed, selected, window, cx).searchable(true));
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |_, _, event: &SelectEvent<SearchableVec<ModelItem>>, _, cx| {
                if let SelectEvent::Confirm(Some(model)) = event {
                    pick(model.clone(), cx);
                }
            },
        );
        Self {
            key,
            items,
            state,
            _subscription: subscription,
        }
    }

    /// Lists `items` if they changed, and shows `current`, as
    /// [`Self::new`] does.
    fn sync(
        &mut self,
        items: Vec<ModelItem>,
        current: Option<&ModelSelection>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let relisted = self.items != items;
        let current = current.cloned();
        let shown = items.iter().any(|item| item.value == current);
        let wanted = shown.then_some(&current);
        if relisted {
            self.items.clone_from(&items);
            self.state.update(cx, |state, cx| {
                state.set_items(SearchableVec::new(items), window, cx);
            });
        }
        // Selecting the value again also clears a search the new list
        // made stale. A value not listed, as an unset setting, keeps it,
        // since of Kit's setters only `set_selected_value` clears the query.
        if relisted || self.state.read(cx).selected_value() != wanted {
            self.state.update(cx, |state, cx| match wanted {
                Some(value) => state.set_selected_value(value, window, cx),
                None => state.set_selected_index(None, window, cx),
            });
        }
    }
}
