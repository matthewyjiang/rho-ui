//! Keep the page and its editors mounted as the core publishes each keystroke.

use super::{Activation, choices, fields, title, tree};
use crate::{
    controls::{field_height, page_width, row_detail, row_title, segments, segments_fit, sides},
    design::{self, BLOCK, GROUP, Icon, PART, ROW, SIBLING, chat_fill, icon, quiet},
    session::Open,
};
use nsh_base::{ButtonElement, button, nav_page, theme};
use nsh_core::element::text_metrics;
use nsh_core::prelude::*;
use rho_mobile_core::{
    ButtonVariant, Surface, SurfaceButton, SurfaceEdit, SurfaceField, SurfaceInput,
    SurfaceNode as Node, SurfaceTarget as Target,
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
    /// The height that the keyboard and the bottom row leave.
    pub(super) viewport: Signal<Points>,
    /// Presses of a button that what is wrong in the form holds back, and
    /// the first control that has it.
    pub(super) wrong: Signal<Option<(u32, Target)>>,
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
                let place = element_ref();
                self.show_when_wrong(input.target.clone(), place);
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
                view()
                    .element_ref(&place)
                    .child(dynamic(move || {
                        current
                            .get()
                            .map(|node| choices::control(form.clone(), node))
                    }))
                    .into_element()
            }
            Node::Column { children, .. } => view()
                .gap(BLOCK)
                .children(children.into_iter().map(|n| self.draw(n)))
                .into_element(),
            Node::Row { children, .. } => {
                // A message under one field moves no other.
                let fields = children
                    .iter()
                    .all(|child| matches!(child.node, Node::Field(_)));
                let mut row = view()
                    .flex_row()
                    .flex_wrap()
                    .gap_x(ROW)
                    .gap_y(BLOCK)
                    .when(!fields, |row| row.items_end());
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
                let form = self.clone();
                let titles = Rc::new(titles);
                let names = titles.clone();
                let fits = computed(move || {
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    segments_fit(&names, page_width())
                });
                let tabs = dynamic(move || {
                    let form = form.clone();
                    let key = target.clone();
                    let pick = move |tab| form.edit(&key, SurfaceEdit::Tab { tab });
                    let parts = titles
                        .iter()
                        .enumerate()
                        .map(|(i, name)| (i as u32, name.clone().into()));
                    if fits.get() {
                        return segments(parts.collect(), move || selected, || true, pick)
                            .into_element();
                    }
                    let mut row = view().flex_row().flex_wrap().gap(SIBLING);
                    for (tab, name) in parts {
                        let pick = pick.clone();
                        row = row.child(
                            button()
                                .min_h(px(44.))
                                .px(GROUP)
                                .justify_center()
                                .rounded(px(14.))
                                .active(|s| s.opacity(0.65))
                                .bg(move || {
                                    if tab == selected {
                                        chat_fill()
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .on_press(move || pick(tab))
                                .child(row_title(name).font_weight(FontWeight::MEDIUM)),
                        );
                    }
                    row.into_element()
                });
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
                    .active(|s| s.opacity(0.65))
                    .child(icon(
                        if visible { Icon::Open } else { Icon::Folded },
                        16.,
                        quiet,
                    ))
                    .child(
                        row_title(title)
                            .flex_shrink_1()
                            .font_weight(FontWeight::MEDIUM),
                    );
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
                let wrong = self.wrong;
                let dialog = Form {
                    inputs: Rc::default(),
                    focus: signal(None),
                    ..self.clone()
                };
                if let Some(content) = &content {
                    // What a button finds wrong in here is shown in here.
                    let content = content.clone();
                    effect(move || {
                        let inside = wrong.with(|wrong| {
                            wrong
                                .as_ref()
                                .is_some_and(|(_, target)| holds(&content, target))
                        });
                        if inside {
                            showing.set(true);
                        }
                    });
                }
                let trigger = design::outline_button(label.text)
                    .accessibility_label(accessible_name.clone())
                    .px(GROUP)
                    .on_press(move || showing.set(true));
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
                    let (button, revision) = form.button(&action.target)?;
                    Some(form.result(Node::Button(button), revision))
                })
                .into_element()
            }
            other => self.result(other, self.card().map_or(0, |card| card.revision)),
        }
    }

    fn result(&self, node: Node, revision: u64) -> AnyElement {
        tree::draw(
            self.open,
            node,
            self.press(revision),
            self.pending().as_ref(),
        )
    }

    /// The first control with something wrong that must be fixed.
    fn first_wrong(&self) -> Option<Target> {
        let card = self.card()?;
        let mut first = None;
        visit(card.root.as_ref()?, &mut |node| {
            if first.is_none()
                && let Some(input) = input_of(node)
                && input.failures.iter().any(|failure| failure.blocks)
            {
                first = Some(input.target.clone());
            }
        });
        first
    }

    /// Names `target` as the first control with something wrong, and opens the
    /// sections it is in.
    fn show_wrong(&self, target: Target) {
        let mut around = Vec::new();
        if let Some(card) = self.card()
            && let Some(root) = &card.root
        {
            visit(root, &mut |node| {
                if let Node::Collapsible {
                    target: section,
                    content: Some(content),
                    ..
                } = node
                    && holds(content, &target)
                {
                    around.push((section.clone(), true));
                }
            });
        }
        if !around.is_empty() {
            self.expanded.update(|sections| sections.extend(around));
        }
        self.wrong.update(|wrong| {
            let times = wrong.as_ref().map_or(0, |(times, _)| *times);
            *wrong = Some((times + 1, target));
        });
    }

    /// Scrolls to `place`, the control `target`, when a button names it.
    pub(super) fn show_when_wrong(&self, target: Target, place: ElementRef) {
        let wrong = self.wrong;
        effect(move || {
            if wrong.with(|wrong| wrong.as_ref().is_some_and(|(_, it)| *it == target)) {
                let show = move || {
                    place.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest));
                };
                if place.node().is_some() {
                    show();
                } else {
                    // Its section is just opening.
                    request_animation_frame(move |_| show());
                }
            }
        });
    }

    /// The button whose answer is on its way.
    fn pending(&self) -> Option<Target> {
        let sending = self.open.surfaces.sending;
        sending.with(|all| all.get(&self.id).cloned())
    }

    fn press(&self, revision: u64) -> impl Fn(Activation) + Clone + 'static {
        let open = self.open;
        let id = self.id.clone();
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
        }
    }

    fn button(&self, target: &Target) -> Option<(SurfaceButton, u64)> {
        let card = self.card()?;
        let mut current = None;
        visit(card.root.as_ref()?, &mut |n| {
            if let Node::Button(b) = n
                && b.target == *target
            {
                current = Some(b.clone());
            }
        });
        Some((current?, card.revision))
    }

    /// The buttons under the form, side by side while their words fit.
    fn footer(&self, node: Node) -> View {
        let buttons: Vec<SurfaceButton> = match node {
            Node::Row { children, .. } => children
                .into_iter()
                .filter_map(|child| match child.node {
                    Node::Button(button) => Some(button),
                    _ => None,
                })
                .collect(),
            Node::Button(button) => vec![button],
            _ => Vec::new(),
        };
        let widths: Vec<_> = buttons.iter().map(word_width).collect();
        // Beside the arrows only if that leaves each word its line.
        let room = move || {
            let widest = widths.iter().map(|width| width()).fold(px(0.), Points::max);
            let count = widths.len() as f32;
            (widest * count + SIBLING * (count - 1.).max(0.)).min(page_width())
        };
        view()
            .flex_1()
            .min_w(room)
            .flex_row()
            .flex_wrap()
            .gap(SIBLING)
            .children(buttons.into_iter().map(|button| {
                let form = self.clone();
                let width = word_width(&button);
                view()
                    .flex_grow(1.)
                    .basis(px(0.))
                    .min_w(move || width().min(page_width()))
                    .child(dynamic(move || {
                        let (button, revision) = form.button(&button.target)?;
                        Some(form.footer_button(button, revision))
                    }))
            }))
    }

    fn footer_button(&self, action: SurfaceButton, revision: u64) -> impl IntoElement + use<> {
        let pending = self.pending();
        let sending = pending.as_ref() == Some(&action.target);
        // Pressed, it shows what is wrong instead.
        let held = (!action.enabled && pending.is_none())
            .then(|| self.first_wrong())
            .flatten();
        let problems = if held.is_some() {
            Vec::new()
        } else {
            action.failures
        };
        let disabled = held.is_none() && (!action.enabled || pending.is_some());
        let form = self.clone();
        let primary = action.variant == ButtonVariant::Primary;
        let label = if sending {
            "Sending…".to_owned()
        } else {
            action.label.text
        };
        let look: ButtonElement = if primary {
            design::main_button(label, None)
        } else {
            design::outline_button(label)
        };
        let glyph = action.label.icon.map(|name| {
            icon(tree::glyph(Some(&name)), 18., move || {
                if primary {
                    design::on_primary()
                } else {
                    design::ink()
                }
            })
        });
        let press = self.press(revision);
        view()
            .gap(PART)
            .child(
                look.accessibility_label(action.accessible_name)
                    // The icon comes before the word.
                    .flex_row_reverse()
                    .gap(SIBLING)
                    .px(px(16.))
                    .disabled(disabled)
                    .opacity(if disabled && !sending { 0.5 } else { 1.0_f32 })
                    .on_press(move || match held.clone() {
                        Some(target) => form.show_wrong(target),
                        None => press(Activation::Press(action.target.clone())),
                    })
                    .children(glyph),
            )
            .children(problems.into_iter().map(|f| row_detail(f.message)))
    }
}

fn input_of(node: &Node) -> Option<&SurfaceInput> {
    match node {
        Node::Field(field) => Some(&field.input),
        Node::Choices { input, .. }
        | Node::CheckBox { input, .. }
        | Node::Slider { input, .. }
        | Node::Moment { input, .. } => Some(input),
        _ => None,
    }
}

/// Whether the control `target` is in `node`.
fn holds(node: &Node, target: &Target) -> bool {
    let mut found = false;
    visit(node, &mut |node| {
        found |= input_of(node).is_some_and(|input| input.target == *target);
    });
    found
}

pub(super) fn visit(node: &Node, f: &mut impl FnMut(&Node)) {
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

pub(crate) fn leave(open: Open) {
    let page = open.surfaces.page;
    let Some((id, call)) = page.get_untracked() else {
        return;
    };
    dismiss_keyboard();
    let (machine, session) = open.target.get_untracked();
    if let Some(surface) = open
        .client
        .get_untracked()
        .leave_surface(&machine, &session, &id, &call)
    {
        open.surfaces.changed(surface);
    }
    page.set(None);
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
        viewport: signal(px(0.)),
        wrong: signal(None),
    };
    let back = move || leave(open);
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
    let focus = form.focus;
    let buttons = signal(px(0.));
    let free = move || {
        window().height
            - keyboard_height()
            - safe_area().top
            - crate::composer::header_height()
            - GROUP
            - below()
            - if focus.with(Option::is_some) {
                px(44.).max(px(22.) * font_scale())
            } else {
                px(0.)
            }
    };
    let crowded = computed(move || buttons.get() > free() * 0.5);
    // On its side the keyboard leaves no room for a large field.
    let tight = computed(move || focus.with(Option::is_some) && free() < field_height());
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
        let nav = current.clone();
        let viewport = current.viewport;
        // Under the page, or after its last field where they would take most of it.
        let bar = move |under: bool| {
            let (form, footer) = (current.clone(), footer.clone()?);
            Some(dynamic(move || {
                (crowded.get() != under).then(|| {
                    form.footer(footer.clone())
                        // On the desktop a press would end the typing first,
                        // and the button would move from under it.
                        .focusable(false)
                        .on_layout(move |b: &Bounds<Points>| buttons.set(b.size.height))
                })
            }))
        };
        Some(
            view()
                .flex_1()
                .child(
                    scroll()
                        .test_id("form")
                        .flex_1()
                        .keyboard_dismiss_mode(KeyboardDismissMode::Interactive)
                        .keyboard_taps(KeyboardTaps::Handled)
                        .fading_edge_length(move || {
                            // A field shown at either edge stays clear.
                            if focus.with(Option::is_some) {
                                return Default::default();
                            }
                            nsh_core::FadingEdge {
                                start: GROUP,
                                end: px(16.),
                            }
                        })
                        .on_layout(move |b: &Bounds<Points>| viewport.set(b.size.height))
                        .child(
                            sides(view())
                                .py(px(16.))
                                .gap(BLOCK)
                                .child(content)
                                .children(bar(false)),
                        ),
                )
                .child(dynamic(move || {
                    (!open.error.get().is_empty()).then(|| {
                        sides(row_detail(open.error.get())).text_color(|| theme().destructive)
                    })
                }))
                .child(
                    sides(view())
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_x(GROUP)
                        // On the desktop a press would end the typing first,
                        // and with it go Previous and Next.
                        .focusable(false)
                        .pt(move || if tight.get() { px(0.) } else { GROUP })
                        .pb(move || if tight.get() { px(2.) } else { below() })
                        .child(dynamic(move || {
                            nav.focus.get().map(|key| nav.navigation(key))
                        }))
                        .children(bar(true)),
                ),
        )
    });
    nav_page().header_visible(false).on_dismiss(back).child(
        view()
            .flex_1()
            .bg(|| theme().background)
            .pb_keyboard()
            .child(
                view()
                    .style_when(move || tight.get(), |s| s.hidden())
                    .child(crate::header(heading, back, None)),
            )
            .child(body),
    )
}

/// The room under the page's last row.
fn below() -> Points {
    if keyboard_height() > px(0.) {
        px(10.)
    } else {
        safe_area().bottom.max(GROUP)
    }
}

/// The width of a button under the form with its label on one line.
fn word_width(button: &SurfaceButton) -> impl Fn() -> Points + 'static {
    let label = button.label.text.clone();
    let glyph = if button.label.icon.is_some() {
        px(18.) + SIBLING
    } else {
        px(0.)
    };
    move || {
        let font = format!("600 {}px system-ui", design::BODY.0 * font_scale());
        text_metrics(&font, &label).width.ceil() + glyph + px(32.)
    }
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
                    .active(|s| s.opacity(0.65))
                    .child(view().rotate(deg(180.)).child(icon(Icon::Open, 20., quiet))),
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
                    .active(|s| s.opacity(0.65))
                    .child(icon(Icon::Open, 20., quiet))
                    .child(
                        row_title(if next.is_some() { "Next" } else { "Done" })
                            .font_weight(FontWeight::MEDIUM),
                    ),
            )
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::prelude::*;

    /// A form whose one empty field is in a folded section, off the screen.
    #[component]
    fn Folded() -> impl IntoElement {
        use super::{Node, Surface, SurfaceButton, SurfaceField, SurfaceInput, Target};
        use rho_mobile_core::{
            Align, ButtonVariant, Client, SurfaceFailure, SurfaceFieldKind, SurfaceLabel,
            SurfaceState,
        };
        let open = crate::session::Open::new(
            signal_with(std::sync::Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "chat".into(),
        );
        let target = |component: &str| Target {
            component: component.into(),
            item: None,
        };
        let field = |name: &str, failures| {
            Node::Field(SurfaceField {
                input: SurfaceInput {
                    target: target(name),
                    label: name.into(),
                    accessible_name: name.into(),
                    editable: true,
                    failures,
                },
                kind: SurfaceFieldKind::Short,
                value: String::new(),
                placeholder: String::new(),
            })
        };
        let empty = SurfaceFailure {
            message: "Name the owner".into(),
            blocks: true,
        };
        let mut children: Vec<_> = (0..20)
            .map(|i| field(&format!("Note {i}"), vec![]))
            .collect();
        children.push(Node::Collapsible {
            target: target("more"),
            title: "More".into(),
            icon: None,
            open: false,
            actions: vec![],
            content: Some(Box::new(field("Owner", vec![empty]))),
        });
        children.push(Node::Button(SurfaceButton {
            target: target("send"),
            label: SurfaceLabel {
                text: "Deploy".into(),
                icon: None,
            },
            accessible_name: "Deploy".into(),
            variant: ButtonVariant::Primary,
            enabled: false,
            sends: true,
            failures: vec![],
        }));
        open.surfaces.changed(Surface {
            id: "form".into(),
            revision: 1,
            call: Some("call".into()),
            state: SurfaceState::Waiting,
            parts: vec![],
            stale: None,
            refused: vec![],
            root: Some(Node::Column {
                children,
                align: Align::Stretch,
            }),
        });
        open.surfaces.page.set(Some(("form".into(), "call".into())));
        crate::app_window()
            .id("main")
            .content(move || nsh_base::nav_stack().flex_1().child(super::screen(open)))
    }

    /// A button held back by a field in a folded section opens the section
    /// and goes to the field, or nothing would say why it didn't send.
    #[test]
    fn a_held_button_shows_a_missing_answer_in_a_folded_section() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_engine::Root::of::<Folded>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("label:Deploy")?;
        assert!(!app.screen().matches("label:Owner")?);
        app.press("label:Deploy")?;
        app.wait_for("text:Name the owner")?;
        let bounds = |name| app.screen().layout(name).unwrap().unwrap().bounds;
        let (field, form) = (bounds("label:Owner"), bounds("id:form"));
        assert!(
            field.top() >= form.top() && field.bottom() <= form.bottom(),
            "{field:?} in {form:?}"
        );
        Ok(())
    }

    // Large buttons and the keyboard must leave room for the field in use, and
    // the buttons must stay reachable.
    #[test]
    fn a_large_form_on_its_side_can_be_filled_in_and_sent() -> Result<(), String> {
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
        app.type_text("label:Service", "api")?;
        app.set_viewport(size(px(844.), px(390.)))?;
        app.set_environment("landscape keyboard", |e| {
            e.safe_area.bottom = px(21.);
            e.keyboard_height = px(216.);
            e.font_scale = 53. / 17.;
        })?;
        for (field, button) in [
            ("label:Service", "text:Next"),
            ("label:Timeout (s)", "text:Done"),
        ] {
            let bounds = |name| app.screen().layout(name).unwrap().unwrap().bounds;
            let (field, form) = (bounds(field), bounds("id:form"));
            assert!(
                field.top() >= form.top() && field.bottom() <= form.bottom(),
                "{field:?} in {form:?}"
            );
            if button == "text:Next" {
                app.press(button)?;
            }
            app.press(button)?;
        }
        app.scroll("id:form", px(9000.))?;
        app.press("label:Deploy")?;
        app.wait_for("text:you sent deploy")
    }

    #[test]
    fn a_form_names_what_is_missing_and_keeps_an_edit_through_back() -> Result<(), String> {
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
        assert!(!app.screen().matches("text:Name the service to deploy")?);
        app.press("label:Deploy")?;
        app.wait_for("text:Name the service to deploy")?;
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
