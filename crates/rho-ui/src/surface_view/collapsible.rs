//! Sections open in the panel. Only the first appearance reads `open`.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::base::ToggleGroup;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    h_flex, v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, App, Context, Div, FocusHandle, InteractiveElement as _,
    IntoElement, Length, ParentElement as _, Pixels, Rems, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::surface::{
    Child, ChoiceStyle, Choices, Collapsible as Details, Node, SurfaceTree, Target,
};

use super::{
    choice_button::{name_or, Mark},
    emit, icons,
    inputs::Checks,
    render::{button_width, Canvas, Fit},
    title::Title,
    Part, SurfaceEvent, SurfacePanel, SURFACE_WIDTH,
};
use crate::design::{self, space};

/// The widest the buttons' block gets beside the questions: half of a
/// full-size surface.
const LIMIT: Rems = Rems(SURFACE_WIDTH.0 / 2.);
/// The least a question gets beside the block, which goes under it where
/// there is less: what the widest block leaves it in a full-size surface,
/// 17.75 rem. A phone has less beside a usual pair of buttons, so there
/// questions keep the whole line.
const TITLE: Rems = Rems(SURFACE_WIDTH.0 - LIMIT.0 - space::PART.0);

/// Where the buttons of a column's sections go: one block, with the same
/// left and right edge on every row, whatever stands between them.
pub(super) struct Block {
    /// What the row that needs the most takes, of those within [`LIMIT`].
    width: Pixels,
    /// How far the block is indented once it is under the titles.
    indent: Rems,
}

impl Block {
    pub(super) fn measure<'a>(
        sections: impl Iterator<Item = &'a Details> + Clone,
        window: &Window,
        cx: &App,
    ) -> Self {
        let limit = LIMIT.to_pixels(window.rem_size());
        let icon = (sections.clone()).find_map(|details| details.icon.as_deref());
        Self {
            width: sections
                .map(|details| needed(&details.actions, window, cx))
                .filter(|&width| width <= limit)
                .max()
                .unwrap_or_default(),
            indent: indent(icon),
        }
    }
}

/// How wide `actions` are side by side, each place as wide as the widest.
fn needed(actions: &[Child], window: &Window, cx: &App) -> Pixels {
    let widest = (actions.iter())
        .map(|action| width(&action.node, window, cx))
        .max()
        .unwrap_or_default();
    let places = actions.iter().map(|action| places(&action.node)).sum();
    // Rounded here only: a picker in the row gets its share of this, and
    // would ask for more than that if its own sum were rounded too.
    design::whole_device_pixels(side_by_side(widest, places, window), window)
}

fn side_by_side(width: Pixels, places: usize, window: &Window) -> Pixels {
    let gaps = space::PART.to_pixels(window.rem_size()) * places.saturating_sub(1);
    width * places + gaps
}

/// `node` as a picker whose options stand among the buttons, each like one of
/// them. A list, or a picker that says something itself, stands alone.
fn chips(node: &Node) -> Option<&Choices> {
    match node {
        Node::Choices(choices) => {
            (matches!(choices.style, ChoiceStyle::OneChip | ChoiceStyle::Chips)
                && choices.input.label.is_empty()
                && !choices.options.is_empty())
            .then_some(choices)
        }
        _ => None,
    }
}

/// How many buttons' places `action` takes.
fn places(action: &Node) -> usize {
    chips(action).map_or(1, |choices| choices.options.len())
}

fn widest_option(choices: &Choices, window: &Window) -> Pixels {
    (choices.options.iter())
        .map(|option| Mark::Dot.width(&option.label, window))
        .max()
        .unwrap_or_default()
}

/// How wide `action`, or the widest option of a picker, is where nothing
/// holds it in.
fn width(action: &Node, window: &Window, cx: &App) -> Pixels {
    match action {
        Node::Button(button) => button_width(&button.label, window),
        Node::Modal(modal) => button_width(&modal.trigger, window),
        // As drawn: a link's address isn't.
        Node::Text(text) => {
            let mono = &cx.theme().mono_font_family;
            Title::parse(&text.text).width(rems(0.875), mono, window)
        }
        Node::CheckBox(checkbox) => Mark::Square.width(&checkbox.input.label, window),
        Node::Choices(choices) if chips(action).is_some() => widest_option(choices, window),
        // It can't be told, so it gets a line of its own.
        _ => SURFACE_WIDTH.to_pixels(window.rem_size()),
    }
}

/// One of a row's actions, which wraps its row where `needed`, the width all
/// of them take side by side, is more than the row is given: then each has a
/// line of its own, and otherwise an equal share of one.
///
/// Flexbox wraps an item at a time, so each has to ask for nothing or for
/// too much. The margin takes back the padding, which leaves the item
/// `STEEP * (needed - row)` wide, or 0 wide where that is less, as an item is
/// never narrower than its padding. What is left of the row is shared.
fn share(needed: Pixels) -> Div {
    const STEEP: f32 = 1000.;
    v_flex()
        .flex_grow(1.)
        .flex_basis(needed * STEEP)
        .min_w_0()
        .ml(relative(-STEEP))
        .pl(relative(STEEP))
}

/// How tall a line of a title is.
const LINE: Rems = Rems(1.25);

/// `icon` in the middle of a title's line.
fn glyph(icon: Icon) -> impl IntoElement {
    h_flex()
        .h(LINE)
        .flex_shrink_0()
        .child(icon.size(rems(1.)).flex_shrink_0())
}

/// How far a section's text is indented: one rem and a small button's gap
/// for the chevron, and as much for an icon.
pub(super) fn indent(icon: Option<&str>) -> Rems {
    let glyph = rems(1.) + space::PART;
    if icon.is_some() {
        glyph + glyph
    } else {
        glyph
    }
}

/// The sections of `tree`.
pub(super) fn sections(tree: Option<&SurfaceTree>) -> impl Iterator<Item = &Details> {
    tree.into_iter()
        .flat_map(|tree| tree.root.descendants())
        .filter_map(|node| match node {
            Node::Collapsible(section) => Some(section),
            _ => None,
        })
}

pub(super) struct Section {
    title: Title,
    pub(super) open: bool,
    pub(super) focus: FocusHandle,
}

/// Whether the reader left each section of a surface open, for the panel
/// that draws it next. Not a list's rows: a row may be another by then.
pub(super) type SectionsLeft = HashMap<Target, bool>;

impl Section {
    fn new(details: &Details, cx: &App) -> Self {
        Self {
            title: Title::parse(&details.title),
            open: details.open,
            focus: cx.focus_handle(),
        }
    }
}

impl SurfacePanel {
    pub(super) fn sections_left(&self) -> SectionsLeft {
        (self.sections.iter())
            .filter(|(target, _)| target.item().is_none())
            .map(|(target, section)| (target.clone(), section.open))
            .collect()
    }

    /// Takes the sections of `tree`, which the panel is about to show under
    /// `call`. What the reader opened stays, but for rows of a list that a
    /// new call changed.
    pub(super) fn sync_sections(
        &mut self,
        tree: Option<&SurfaceTree>,
        call: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let new_call = self.call.as_deref() != call;
        let before: HashMap<_, _> = sections(self.tree.as_ref())
            .map(|details| (&details.target, details))
            .collect();
        let left = std::mem::take(&mut self.sections_left);
        let mut shown = std::mem::take(&mut self.sections);
        for details in sections(tree) {
            let target = &details.target;
            // One section can be in several places, such as in two tabs.
            if self.sections.contains_key(target) {
                continue;
            }
            let is_same =
                !new_call || (before.get(target)).is_some_and(|was| details.is_same_row(was));
            let mut section = Section::new(details, cx);
            if let Some(old) = is_same.then(|| shown.remove(target)).flatten() {
                section.open = old.open;
                section.focus = old.focus;
            } else if let Some(&open) = left.get(target) {
                section.open = open;
            }
            self.sections.insert(target.clone(), section);
        }
        if (shown.values()).any(|gone| gone.focus.is_focused(window)) {
            window.blur(cx);
        }
    }

    pub(crate) fn toggle(&mut self, target: &Target, cx: &mut Context<'_, Self>) {
        if let Some(section) = self.sections.get_mut(target) {
            section.open = !section.open;
            cx.notify();
        }
    }

    pub(super) fn render_section(
        &self,
        details: &Details,
        block: &Block,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let section = &self.sections[&details.target];
        let needed = needed(&details.actions, canvas.window, cx);
        let beside = needed <= block.width;
        let room: Length = if beside {
            TITLE.into()
        } else {
            relative(1.).into()
        };
        // Every row asks for the same room, so all wrap at once where the
        // titles would get too little. On a line of its own the block fills it.
        let line = h_flex()
            .w_full()
            .flex_wrap()
            .gap(space::PART)
            .pl(block.indent)
            .child(
                h_flex()
                    // All that is left beside the block, which grows too.
                    .flex_grow(1e6)
                    .flex_basis(room)
                    .min_w_0()
                    .ml(rems(-block.indent.0))
                    .child(self.render_title(details, canvas, cx)),
            )
            .when(!details.actions.is_empty(), |row| {
                let actions = details.actions.iter().map(|action| {
                    let share = share(needed).text_center();
                    match chips(&action.node) {
                        Some(choices) => self.render_picker(share, choices, details, canvas, cx),
                        None => share.child(self.render_action(&action.node, details, canvas, cx)),
                    }
                });
                let line = h_flex()
                    .gap(space::PART)
                    .flex_wrap()
                    .min_w_0()
                    // Not the widths `share` asks for, where no width is given.
                    .max_w(SURFACE_WIDTH)
                    .children(actions);
                row.child(if beside {
                    line.flex_grow(1.).flex_basis(block.width)
                } else {
                    line.w_full()
                })
            });
        let section = Collapsible::new()
            .w_full()
            .gap(space::PART)
            .open(section.open)
            .child(line)
            .children(details.actions.iter().filter_map(|action| {
                let messages = match &action.node {
                    Node::CheckBox(checkbox) => {
                        self.messages(&checkbox.input, None, Checks::Show, cx)
                    }
                    node => chips(node).and_then(|choices| {
                        let checks = self.choice_checks(choices);
                        self.messages(&choices.input, None, checks, cx)
                    }),
                };
                Some(messages?.pl(indent(details.icon.as_deref())))
            }))
            .when(section.open, |group| {
                group.when_some(details.content.as_deref(), |group, body| {
                    let indent = indent(details.icon.as_deref());
                    group.content(div().pl(indent).child(self.render_node(body, canvas, cx)))
                })
            });
        if let Some((_, scroll)) = canvas.jump.filter(|(target, _)| *target == details.target) {
            let scroll = scroll.clone();
            return div()
                .w_full()
                .on_prepaint(move |bounds, window, cx| {
                    window.defer(cx, move |window, _| {
                        let mut offset = scroll.offset();
                        offset.y += scroll.bounds().top() - bounds.top();
                        scroll.set_offset(offset);
                        window.refresh();
                    });
                })
                .child(section)
                .into_any_element();
        }
        if details.waits && !canvas.in_dialog {
            let notes = self.waits.notes(details.target.clone());
            return div()
                .relative()
                .w_full()
                .child(section)
                .on_prepaint(notes)
                .into_any_element();
        }
        section.into_any_element()
    }

    /// One of the section's actions as wide as its share.
    fn render_action(
        &self,
        action: &Node,
        details: &Details,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let panel = canvas.panel;
        match action {
            Node::Button(button) => self.render_button(button, canvas, Fit::Share, cx),
            Node::Modal(modal) => self.render_modal(modal, panel, Fit::Share, cx),
            Node::CheckBox(checkbox) => {
                let title = &self.sections[&details.target].title.text;
                self.render_checkbox_button(checkbox, title, panel, cx)
            }
            // Its labels stand beside its controls, not in the middle.
            Node::Choices(_) | Node::Field(_) | Node::Slider(_) => div()
                .text_left()
                .child(self.render_node(action, canvas, cx))
                .into_any_element(),
            node => self.render_node(node, canvas, cx),
        }
    }

    /// The picker `choices` in its `share`, with a share for each option.
    ///
    /// A picker beside other actions takes the room of as many of them as it
    /// has options, and of the gaps between those. The padding asks for the
    /// gaps, and the options' margin takes them back.
    fn render_picker(
        &self,
        share_of_row: Div,
        choices: &Choices,
        details: &Details,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> Div {
        let (input, count) = (&choices.input, choices.options.len());
        let needed = side_by_side(widest_option(choices, canvas.window), count, canvas.window);
        let count = f32::from(u16::try_from(count).unwrap_or(u16::MAX));
        let gaps = rems(space::PART.0 * (count - 1.));
        let title = &self.sections[&details.target].title.text;
        let options = self.render_option_buttons(choices, canvas.panel, cx);
        let group = ToggleGroup::new(self.id(Part::Control(&input.target)))
            .aria_label(name_or(input, title))
            .flex()
            .flex_wrap()
            .gap(space::PART)
            .children(options.map(|option| share(needed).child(option)));
        // Not the share itself: its padding reaches far over what stands
        // before it, and a press there would focus the picker.
        let group = div()
            .mr(rems(-gaps.0))
            .track_focus(self.choice_focus(&input.target))
            .child(group);
        share_of_row.flex_grow(count).pr(gaps).child(group)
    }

    /// The button that is the section's title.
    fn render_title(&self, details: &Details, canvas: &Canvas<'_>, cx: &App) -> Button {
        let section = &self.sections[&details.target];
        let target = details.target.clone();
        let panel = canvas.panel.clone();
        let in_dialog = canvas.in_dialog;
        let chevron = if section.open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        Button::new(self.id(Part::Control(&target)))
            .ghost()
            .small()
            .track_focus(&section.focus)
            .accessibility_label(section.title.text.clone())
            .aria_expanded(section.open)
            .disabled(details.content.is_none())
            .h_auto()
            .min_h_6()
            .min_w_0()
            .px_0()
            .flex_shrink(1.)
            .child(
                // The glyphs stay beside the first line of a title that wraps.
                h_flex()
                    .min_w_0()
                    .items_start()
                    .gap(space::PART)
                    .line_height(LINE)
                    .child(glyph(
                        Icon::new(chevron).text_color(cx.theme().muted_foreground),
                    ))
                    .when_some(details.icon.as_deref(), |title, icon| {
                        title.child(glyph(icons::status(Some(icon), cx)))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .child(section.title.styled(&cx.theme().mono_font_family)),
                    ),
            )
            .on_click(move |_, _, cx| {
                if in_dialog {
                    let _ = panel.update(cx, |panel, cx| panel.toggle(&target, cx));
                } else {
                    emit(&panel, SurfaceEvent::Toggle(target.clone()), cx);
                }
            })
    }
}
