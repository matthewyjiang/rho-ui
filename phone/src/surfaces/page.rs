//! Keep the page and its editors mounted as the core publishes each keystroke.

use super::{Activation, choices, fields, title, tree};
use crate::{
    design::{BODY, GROUP, Icon, SIBLING, icon, ink},
    session::Open,
};
use nsh_base::{button, nav_page, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    Surface, SurfaceEdit, SurfaceField, SurfaceNode as Node, SurfaceTarget as Target,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone)]
pub(super) struct Form {
    open: Open,
    id: String,
    call: String,
    inputs: Rc<RefCell<Vec<(Target, ElementRef)>>>,
    focus: Signal<Option<Target>>,
    expanded: Signal<HashMap<Target, bool>>,
}

impl Form {
    fn card(&self) -> Option<Rc<Surface>> {
        self.open.surfaces.shown.with(|cards| {
            cards
                .get(&self.id)
                .filter(|s| s.call.as_ref() == Some(&self.call))
                .cloned()
        })
    }

    pub(super) fn edit(&self, target: &Target, edit: SurfaceEdit) {
        if self.card().is_none() {
            return;
        }
        let (machine, session) = self.open.target.get_untracked();
        if let Ok(Some(surface)) = self
            .open
            .client
            .get_untracked()
            .edit_surface(&machine, &session, &self.id, target, edit)
        {
            self.open.surfaces.changed(surface);
        }
    }

    pub(super) fn field(&self, target: &Target) -> Option<SurfaceField> {
        let card = self.card()?;
        let mut found = None;
        visit(card.root.as_ref()?, &mut |node| {
            if let Node::Field(field) = node
                && field.input.target == *target
            {
                found = Some(field.clone());
            }
        });
        found
    }

    pub(super) fn input(&self, target: &Target, editable: bool) -> ElementRef {
        let editor = element_ref();
        if editable {
            self.inputs.borrow_mut().push((target.clone(), editor));
        }
        editor
    }

    pub(super) fn focused(&self, target: &Target) {
        self.focus.set(Some(target.clone()));
    }

    pub(super) fn blur(&self, target: &Target) {
        if self
            .focus
            .with_untracked(|focused| focused.as_ref() == Some(target))
        {
            self.focus.set(None);
        }
    }

    fn neighbor(&self, target: &Target, forward: bool) -> Option<ElementRef> {
        let inputs = self.inputs.borrow();
        let i = inputs.iter().position(|(id, _)| id == target)?;
        let next = if forward { i + 1 } else { i.checked_sub(1)? };
        inputs.get(next).map(|(_, editor)| *editor)
    }

    pub(super) fn next(&self, target: &Target) {
        if let Some(editor) = self.neighbor(target, true) {
            editor.focus();
        } else {
            dismiss_keyboard();
        }
    }

    fn draw(&self, node: Node) -> AnyElement {
        match node {
            Node::Field(field) => fields::field(self.clone(), field),
            Node::Choices { input, .. }
            | Node::CheckBox { input, .. }
            | Node::Slider { input, .. }
            | Node::Moment { input, .. } => {
                let form = self.clone();
                let current = computed(move || {
                    let card = form.card()?;
                    let mut found = None;
                    visit(card.root.as_ref()?, &mut |node| match node {
                        Node::Choices { input: here, .. }
                        | Node::CheckBox { input: here, .. }
                        | Node::Slider { input: here, .. }
                        | Node::Moment { input: here, .. }
                            if here.target == input.target =>
                        {
                            found = Some(node.clone())
                        }
                        _ => {}
                    });
                    found
                });
                let form = self.clone();
                dynamic(move || {
                    current
                        .get()
                        .map(|node| choices::control(form.clone(), node))
                })
                .into_element()
            }
            Node::Column { children, .. } => view()
                .gap(px(20.))
                .children(children.into_iter().map(|n| self.draw(n)))
                .into_element(),
            Node::Row { children, .. } => {
                let mut row = view().flex_row().flex_wrap().items_end().gap(SIBLING);
                for child in children {
                    let slot = match child.width {
                        rho_mobile_core::SurfaceWidth::Fills { share, moment } => {
                            let width = if moment { px(224.) } else { px(144.) };
                            view()
                                .w(move || width * font_scale())
                                .max_w_full()
                                .flex_grow(share as f32)
                        }
                        rho_mobile_core::SurfaceWidth::Own => view().max_w_full(),
                    };
                    row = row.child(slot.child(self.draw(child.node)));
                }
                row.into_element()
            }
            Node::Card { child } => self.draw(*child),
            Node::Tabs {
                target,
                titles,
                selected,
                body,
            } => {
                let mut tabs = view().flex_row().flex_wrap().gap(SIBLING);
                for (i, name) in titles.into_iter().enumerate() {
                    let tab = i as u32;
                    let form = self.clone();
                    let key = target.clone();
                    tabs = tabs.child(
                        button()
                            .min_h(px(44.))
                            .px(GROUP)
                            .justify_center()
                            .rounded(GROUP)
                            .bg(move || {
                                if tab == selected {
                                    theme().muted
                                } else {
                                    theme().background
                                }
                            })
                            .on_press(move || form.edit(&key, SurfaceEdit::Tab { tab }))
                            .child(text(name).text_size(BODY).text_color(ink)),
                    );
                }
                view()
                    .gap(GROUP)
                    .child(tabs)
                    .children(body.map(|n| self.draw(*n)))
                    .into_element()
            }
            Node::Collapsible {
                target,
                title,
                open,
                actions,
                content,
                ..
            } => {
                let expanded = self.expanded;
                let visible =
                    expanded.with(|sections| sections.get(&target).copied().unwrap_or(open));
                let trigger = button()
                    .flex_row()
                    .items_center()
                    .min_h(px(44.))
                    .gap(SIBLING)
                    .on_press(move || {
                        expanded.update(|all| {
                            all.insert(target.clone(), !visible);
                        })
                    })
                    .child(icon(
                        if visible { Icon::Open } else { Icon::Folded },
                        18.,
                        ink,
                    ))
                    .child(text(title).text_color(ink).text_size(BODY));
                view()
                    .gap(SIBLING)
                    .child(trigger)
                    .children(actions.into_iter().map(|n| self.draw(n)))
                    .children(content.filter(|_| visible).map(|n| self.draw(*n)))
                    .into_element()
            }
            Node::Modal {
                label,
                accessible_name,
                content,
            } => {
                let showing = signal(false);
                let dialog = Form {
                    inputs: Rc::default(),
                    focus: signal(None),
                    ..self.clone()
                };
                let trigger = button()
                    .min_h(px(44.))
                    .justify_center()
                    .accessibility_label(accessible_name.clone())
                    .on_press(move || showing.set(true))
                    .child(text(label.text).text_color(|| theme().primary));
                view()
                    .child(trigger)
                    .child(crate::panel(
                        showing,
                        accessible_name,
                        scroll()
                            .h(move || window().height * 0.55)
                            .children(content.map(|n| dialog.draw(*n))),
                    ))
                    .into_element()
            }
            Node::Button(action) => {
                let form = self.clone();
                dynamic(move || {
                    let card = form.card()?;
                    let mut current = None;
                    visit(card.root.as_ref()?, &mut |n| {
                        if let Node::Button(b) = n
                            && b.target == action.target
                        {
                            current = Some(b.clone());
                        }
                    });
                    Some(form.result(Node::Button(current?), card.revision))
                })
                .into_element()
            }
            other => self.result(other, self.card().map_or(0, |card| card.revision)),
        }
    }

    fn result(&self, node: Node, revision: u64) -> AnyElement {
        let open = self.open;
        let id = self.id.clone();
        let pending = open.surfaces.sending.with(|all| all.get(&id).cloned());
        tree::draw(
            open,
            node,
            move |action: Activation| {
                let revision = if matches!(action, Activation::Link(_)) {
                    let Some(now) = open
                        .surfaces
                        .shown
                        .with_untracked(|cards| cards.get(&id).map(|card| card.revision))
                    else {
                        return;
                    };
                    now
                } else {
                    revision
                };
                open.surfaces.activate(open, id.clone(), revision, action);
            },
            pending.as_ref(),
        )
    }
}

fn visit(node: &Node, f: &mut impl FnMut(&Node)) {
    f(node);
    match node {
        Node::Column { children, .. } => {
            for n in children {
                visit(n, f);
            }
        }
        Node::Row { children, .. } => {
            for n in children {
                visit(&n.node, f);
            }
        }
        Node::Card { child } => visit(child, f),
        Node::Collapsible {
            actions, content, ..
        } => {
            for n in actions {
                visit(n, f);
            }
            if let Some(n) = content {
                visit(n, f);
            }
        }
        Node::Tabs { body: Some(n), .. }
        | Node::Modal {
            content: Some(n), ..
        } => visit(n, f),
        _ => {}
    }
}

// Field values and validation change on every key. They bind directly to the
// native editor and its action instead of replacing the scroll view.
fn layout(node: &mut Node) {
    match node {
        Node::Field(field) => {
            field.value.clear();
            field.input.failures.clear();
        }
        Node::Choices { input, options, .. } => {
            input.failures.clear();
            options.clear();
        }
        Node::CheckBox { input, checked } => {
            input.failures.clear();
            *checked = false;
        }
        Node::Slider { input, value, .. } => {
            input.failures.clear();
            *value = 0.0;
        }
        Node::Moment { input, value, .. } => {
            input.failures.clear();
            *value = None;
        }
        Node::Button(action) => {
            action.failures.clear();
            action.enabled = false;
            action.sends = false;
        }
        Node::Column { children, .. } => children.iter_mut().for_each(layout),
        Node::Row { children, .. } => children
            .iter_mut()
            .for_each(|child| layout(&mut child.node)),
        Node::Card { child } => layout(child),
        Node::Collapsible {
            actions, content, ..
        } => {
            actions.iter_mut().for_each(layout);
            if let Some(n) = content {
                layout(n);
            }
        }
        Node::Tabs { body: Some(n), .. }
        | Node::Modal {
            content: Some(n), ..
        } => layout(n),
        _ => {}
    }
}

pub(crate) fn screen(open: Open) -> impl IntoElement {
    let page = open.surfaces.page;
    let (id, call) = page.get_untracked().expect("form opened");
    let form = Form {
        open,
        id,
        call,
        inputs: Rc::default(),
        focus: signal(None),
        expanded: signal(HashMap::new()),
    };
    let leaving = form.clone();
    let back = move || {
        dismiss_keyboard();
        let (machine, session) = open.target.get_untracked();
        if let Some(surface) = open.client.get_untracked().leave_surface(
            &machine,
            &session,
            &leaving.id,
            &leaving.call,
        ) {
            open.surfaces.changed(surface);
        }
        page.set(None);
    };
    let heading = untracked(|| form.card())
        .as_deref()
        .and_then(title)
        .unwrap_or_else(|| "Form".to_owned());
    let source = form.clone();
    let skeleton = computed(move || {
        let mut root = source.card()?.root.clone()?;
        layout(&mut root);
        Some(root)
    });
    let body = dynamic(move || {
        let mut root = skeleton.get()?;
        let current = Form {
            inputs: Rc::default(),
            ..form.clone()
        };
        if let Node::Card { child } = root {
            root = *child;
        }
        let footer = if let Node::Column { children, .. } = &mut root {
            if matches!(children.first(), Some(Node::Text {text,caption:false}) if text.lines().count()==1 && !text.contains('['))
            {
                children.remove(0);
            }
            if children.last().is_some_and(actions) {
                children.pop()
            } else {
                None
            }
        } else {
            None
        };
        current.expanded.get();
        let content = untracked(|| current.draw(root));
        let bar = footer.map(|n| current.draw(n));
        let nav = current.clone();
        Some(
            view()
                .flex_1()
                .child(
                    scroll()
                        .flex_1()
                        .keyboard_dismiss_mode(KeyboardDismissMode::Interactive)
                        .child(view().p_4().child(content)),
                )
                .child(dynamic(move || {
                    (!open.error.get().is_empty()).then(|| {
                        text(open.error.get())
                            .text_color(|| theme().destructive)
                            .px_4()
                    })
                }))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(SIBLING)
                        .px_4()
                        .py(SIBLING)
                        .child(dynamic(move || {
                            nav.focus.get().map(|key| nav.navigation(key))
                        }))
                        .children(bar.map(|n| view().flex_1().child(n))),
                ),
        )
    });
    nav_page()
        .header_visible(false)
        .on_dismiss(back.clone())
        .child(
            view()
                .flex_1()
                .bg(|| theme().background)
                .pt_safe_area()
                .pb_keyboard()
                .child(crate::header(heading, back, None))
                .child(body),
        )
}

fn actions(node: &Node) -> bool {
    match node {
        Node::Button(_) => true,
        Node::Row { children, .. } => {
            !children.is_empty() && children.iter().all(|n| matches!(n.node, Node::Button(_)))
        }
        _ => false,
    }
}

impl Form {
    fn navigation(&self, key: Target) -> AnyElement {
        let previous = self.neighbor(&key, false);
        let next = self.neighbor(&key, true);
        view()
            .flex_row()
            .items_center()
            .child(
                button()
                    .size(px(44.))
                    .justify_center()
                    .items_center()
                    .accessibility_label("Previous field")
                    .disabled(previous.is_none())
                    .on_press(move || {
                        if let Some(editor) = previous {
                            editor.focus();
                        }
                    })
                    .child(view().rotate(deg(180.)).child(icon(Icon::Open, 20., ink))),
            )
            .child(
                button()
                    .min_h(px(44.))
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .on_press(move || {
                        if let Some(editor) = next {
                            editor.focus();
                        } else {
                            dismiss_keyboard();
                        }
                    })
                    .child(icon(Icon::Open, 20., ink))
                    .child(
                        text(if next.is_some() { "Next" } else { "Done" })
                            .text_size(BODY)
                            .text_color(ink),
                    ),
            )
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_edit_survives_back_and_sends_only_from_the_form() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("atlas", "Release");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "ui")?;
        app.press("id:send")?;
        app.wait_for("label:Answer Deploy a service")?;
        app.press("label:Answer Deploy a service")?;
        app.wait_for("label:Service")?;
        let editor = app.screen().id("label:Service")?;
        app.type_text("label:Service", "api")?;
        assert_eq!(app.screen().id("label:Service")?, editor);
        assert_eq!(app.screen().input_text("label:Service")?, Some("api"));
        app.press("label:Back")?;
        app.wait_for("label:Answer Deploy a service")?;
        app.press("label:Answer Deploy a service")?;
        app.wait_for("label:Service")?;
        assert_eq!(app.screen().input_text("label:Service")?, Some("api"));
        app.press("label:Deploy")?;
        app.wait_for("text:Deploy a service · Answered")
    }

    #[test]
    fn back_restores_an_obscured_field_on_a_hidden_tab_but_backgrounding_keeps_the_edit()
    -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("atlas", "Release");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "gallery")?;
        app.press("id:send")?;
        // The final reply replaces the transcript row that holds Answer.
        app.wait_for("text:Here is every component.")?;
        let entry = "label:Answer Component gallery";
        app.press(entry)?;
        app.wait_for("label:Obscured")?;
        app.type_text("label:Short text", "draft")?;
        let masked = "label:Obscured";
        let initial = app.screen().input_field_text(masked)?.map(str::len);
        app.type_text(masked, "x")
            .map_err(|_| "masked input failed".to_owned())?;
        let edited = app.screen().input_field_text(masked)?.map(str::len);
        assert_ne!(edited, initial);
        app.set_environment("background", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Background
        })?;
        app.set_environment("foreground", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Active
        })?;
        assert_eq!(app.screen().input_field_text(masked)?.map(str::len), edited);
        app.press("text:Media")?;
        app.wait_for_gone("label:Obscured", std::time::Duration::from_secs(5))?;
        app.press("label:Back")?;
        app.wait_for(entry)?;
        app.press(entry)?;
        app.wait_for("text:Inputs")?;
        app.press("text:Inputs")?;
        app.wait_for("label:Obscured")?;
        assert_eq!(app.screen().input_text("label:Short text")?, Some("draft"));
        assert_eq!(
            app.screen().input_field_text(masked)?.map(str::len),
            initial
        );
        Ok(())
    }
}
