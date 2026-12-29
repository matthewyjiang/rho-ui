//! Which controls answer each marked section and how long an answer lasts.

use super::{Collapsible, Input, Node, SurfaceTree, Target};
use crate::{Session, TurnId};

/// The control that `node` is, and how many presses it has.
pub fn control(node: &Node) -> Option<(&Target, usize)> {
    match node {
        Node::Button(button) => Some((&button.target, 1)),
        Node::CheckBox(checkbox) => Some((&checkbox.input.target, 1)),
        Node::Choices(choices) => Some((&choices.input.target, choices.options.len())),
        Node::Field(field) => Some((&field.input.target, 0)),
        Node::Slider(slider) => Some((&slider.input.target, 0)),
        Node::Text(_)
        | Node::Icon(_)
        | Node::Media(_)
        | Node::Divider(_)
        | Node::Stack(_)
        | Node::Card(_)
        | Node::Tabs(_)
        | Node::Modal(_)
        | Node::Collapsible(_)
        | Node::Placeholder(_) => None,
    }
}

/// The input that `node` is, unless nothing is chosen or entered in it.
fn filled(node: &Node) -> Option<&Input> {
    match node {
        Node::CheckBox(checkbox) => checkbox.checked.then_some(&checkbox.input),
        Node::Choices(choices) => (choices.options.iter())
            .any(|option| option.selected)
            .then_some(&choices.input),
        Node::Field(field) => (!field.value.is_empty()).then_some(&field.input),
        Node::Slider(slider) => slider.is_set.then_some(&slider.input),
        _ => None,
    }
}

/// A marked section, with the controls that can answer it: those in no
/// marked section inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    /// Stable identity, including the item of a repeated section.
    pub section: Target,
    /// Controls that can answer this part.
    pub controls: Vec<Target>,
}

impl SurfaceTree {
    /// All waiting sections, including those in hidden tabs and collapsed groups.
    pub fn marked(&self) -> Vec<Marked> {
        let mut found = Vec::new();
        mark(&self.root, None, &mut found);
        found
    }
}

/// Adds the marked sections of `node` to `found`; `within` is the one it is
/// in. One shown in two places is one.
fn mark(node: &Node, mut within: Option<usize>, found: &mut Vec<Marked>) {
    if let Node::Collapsible(section) = node {
        if section.waits {
            let known = found
                .iter()
                .position(|marked| marked.section == section.target);
            within = Some(known.unwrap_or_else(|| {
                found.push(Marked {
                    section: section.target.clone(),
                    controls: Vec::new(),
                });
                found.len() - 1
            }));
        }
    }
    if let Some((marked, (target, _))) = within.zip(control(node)) {
        found[marked].controls.push(target.clone());
    }
    for child in node.children() {
        mark(child, within, found);
    }
}

/// The parts of a section that can carry an answer.
fn parts(section: &Collapsible) -> impl Iterator<Item = &Node> {
    let content = section.content.as_deref();
    leaves(beside_title(section).chain(content))
}

/// The nodes beside a section's title.
fn beside_title(section: &Collapsible) -> impl Iterator<Item = &Node> {
    section.actions.iter().map(|action| &action.node)
}

/// What `nodes` hold that holds nothing itself, but for what is in a
/// section: a nested one has its own question and its own answer.
fn leaves<'a>(nodes: impl Iterator<Item = &'a Node>) -> impl Iterator<Item = &'a Node> {
    let mut stack: Vec<_> = nodes.collect();
    std::iter::from_fn(move || loop {
        let node = stack.pop()?;
        if matches!(node, Node::Collapsible(_)) {
            continue;
        }
        let children = node.children();
        if children.is_empty() {
            return Some(node);
        }
        stack.extend(children);
    })
}

/// Whether an answer still applies across an update.
pub fn same_section(a: &Collapsible, b: &Collapsible) -> bool {
    a.is_same_row(b) && a.title == b.title && a.icon == b.icon && parts(a).eq(parts(b))
}

/// A section owns its actions and the buttons in its body, but not the
/// answers to nested sections. Elsewhere only siblings are alternatives.
pub fn alternatives<'a>(
    root: &'a Node,
    target: &'a Target,
) -> (Option<&'a Collapsible>, Vec<&'a Target>) {
    for node in root.descendants() {
        let (section, group) = match node {
            Node::Collapsible(section) => (Some(section), parts(section).collect()),
            _ => (None, node.children()),
        };
        let buttons: Vec<_> = (group.into_iter())
            .filter_map(|part| match part {
                Node::Button(button) => Some(&button.target),
                _ => None,
            })
            .collect();
        if buttons.contains(&target) {
            return (section, buttons);
        }
    }
    (None, vec![target])
}

/// The controls beside each section's title that the event of the button
/// `target` carries, by section. One left empty isn't answered.
pub fn carried<'a>(
    tree: &'a SurfaceTree,
    target: &Target,
) -> impl Iterator<Item = (&'a Target, impl Iterator<Item = &'a Input>)> {
    let button = tree.root.descendants().find_map(|node| match node {
        Node::Button(button) if button.target == *target => Some(button),
        _ => None,
    });
    button.into_iter().flat_map(move |button| {
        tree.root
            .descendants()
            .filter_map(|node| match node {
                Node::Collapsible(section) => Some(section),
                _ => None,
            })
            .map(move |section| {
                let inputs = leaves(beside_title(section))
                    .filter_map(filled)
                    .filter(|input| button.carries(input));
                (&section.target, inputs)
            })
    })
}

/// The turn consuming a submitted answer. A section still marked after it ends waits again.
#[derive(Clone, Debug)]
pub struct AnswerTurn(Turn);

#[derive(Clone, Debug)]
enum Turn {
    WaitingAfter(Option<TurnId>),
    Running,
    Ended,
}

impl AnswerTurn {
    /// The session at the time of the press.
    pub fn new(session: &Session) -> Self {
        let turn = if session.state().is_busy() {
            Turn::Running
        } else {
            Turn::WaitingAfter(session.ended_turn().cloned())
        };
        Self(turn)
    }

    /// An entire turn can arrive in one batch. Idle alone isn't enough:
    /// the session may not have started the answer's turn yet.
    pub fn ended(&mut self, session: &Session) -> bool {
        if !matches!(self.0, Turn::Ended) {
            if session.state().is_busy() {
                self.0 = Turn::Running;
            } else if !matches!(&self.0, Turn::WaitingAfter(last) if last.as_ref() == session.ended_turn())
            {
                self.0 = Turn::Ended;
            }
        }
        matches!(self.0, Turn::Ended)
    }
}
