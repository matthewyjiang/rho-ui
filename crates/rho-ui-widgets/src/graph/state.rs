//! A graph's retained state: its model.

use std::{collections::HashMap, hash::Hash, rc::Rc};

use gpui_kit::{Context, ElementId, SharedString};

use super::{GraphModel, Selection};

/// A graph's retained state, which its owner keeps as an entity and draws
/// with [`Graph`](super::Graph).
#[derive(Debug)]
pub struct GraphState<Id> {
    pub(super) model: GraphModel<Id>,
    /// Every node's and satellite's label, by id.
    pub(super) labels: Rc<HashMap<Id, SharedString>>,
}

/// An item of a graph that a person can select.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Item<Id> {
    Node(Id),
    Satellite(Id),
    /// An edge's chip.
    Edge(Id, Id),
}

impl<Id: Clone> Item<Id> {
    /// What selecting the item selects.
    pub(super) fn selection(&self) -> Selection<Id> {
        match self {
            Self::Node(id) | Self::Satellite(id) => Selection::Node(id.clone()),
            Self::Edge(a, b) => Selection::Edge(a.clone(), b.clone()),
        }
    }
}

impl<Id: Clone + Into<ElementId>> Item<Id> {
    pub(super) fn element_id(&self) -> ElementId {
        self.selection().element_id()
    }
}

impl<Id: Clone + Eq + Hash + 'static> GraphState<Id> {
    /// A graph showing `model`.
    pub fn new(model: GraphModel<Id>, cx: &mut Context<'_, Self>) -> Self {
        let mut state = Self {
            model: GraphModel::default(),
            labels: Rc::default(),
        };
        state.set_model(model, cx);
        state
    }

    /// What the graph shows.
    pub fn model(&self) -> &GraphModel<Id> {
        &self.model
    }

    /// Shows `model` instead.
    pub fn set_model(&mut self, model: GraphModel<Id>, cx: &mut Context<'_, Self>) {
        self.labels = Rc::new(
            model
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.label.clone()))
                .chain(
                    model
                        .satellites
                        .iter()
                        .map(|each| (each.id.clone(), each.label.clone())),
                )
                .collect(),
        );
        self.model = model;
        cx.notify();
    }
}
