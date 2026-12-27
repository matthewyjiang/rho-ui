//! Search in a long `List`. The app adds it: the agent writes the same list
//! as ever, and what the reader types stays in the panel.

use std::{cell::Cell, collections::HashMap, ptr, rc::Rc};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
    live_region::LiveRegion,
    v_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Rems, Styled as _, Subscription, Window,
};
use rho_ui_core::surface::{Axis, Child, Node, Placeholder, Stack, SurfaceTree, Target};

use super::{collapsible::indent, emit, render::Canvas, Part, SurfaceEvent, SurfacePanel};
use crate::design::{self, space};

/// The fewest rows of a list that can be searched.
const LONG: usize = 20;

/// How many rows show until the reader asks for all.
const FIRST: usize = 10;

/// What Kit's small button has beside its label.
const SMALL_PADDING: Rems = Rems(0.5);

/// Whether `child` counts as a row: not a rule between rows, nor what stands
/// where the surface was cut off.
fn is_row(child: &Child) -> bool {
    !matches!(
        child.node,
        Node::Divider(_) | Node::Placeholder(Placeholder::Truncated)
    )
}

fn rows(list: &Stack) -> usize {
    list.children.iter().filter(|child| is_row(child)).count()
}

/// Whether a search may hide rows of `list`. Not where one holds an input:
/// hidden, one that fails its check would block the form for no reason in
/// sight.
fn may_hide(list: &Stack) -> bool {
    list.axis == Axis::Vertical
        && !(list.children.iter())
            .flat_map(|child| child.node.descendants())
            .any(|node| {
                matches!(
                    node,
                    Node::Field(_) | Node::Choices(_) | Node::CheckBox(_) | Node::Slider(_)
                )
            })
}

/// All that `row` says, open or shut, in lower case, its Markdown as
/// written.
fn text_of(row: &Node) -> String {
    let mut text = String::new();
    for node in row.descendants() {
        match node {
            Node::Text(shown) => text.push_str(&shown.text),
            Node::Collapsible(section) => text.push_str(&section.title),
            Node::Button(button) => text.push_str(&button.label.text),
            Node::Modal(modal) => text.push_str(&modal.trigger.text),
            Node::Media(media) => text.push_str(&media.description),
            Node::Tabs(tabs) => {
                for tab in &tabs.tabs {
                    text.push_str(&tab.title);
                    text.push('\n');
                }
            }
            _ => continue,
        }
        text.push('\n');
    }
    text.to_lowercase()
}

pub(super) struct Search {
    typed: Entity<InputState>,
    /// The button that shows the rest.
    rest: FocusHandle,
    /// The words typed, in lower case, once the transcript holds still.
    words: Vec<String>,
    /// The reader asked for all, so the list stays whole while there is no
    /// search: getting shorter could pull the field away.
    all: bool,
    /// The reader asked for all that these words find.
    all_found: bool,
    /// How tall the rows were last drawn.
    height: Rc<Cell<Pixels>>,
    _typed: Subscription,
}

/// What to draw of a long list.
pub(super) struct Found<'a> {
    target: &'a Target,
    search: &'a Search,
    list: &'a Stack,
    pub(super) children: Vec<&'a Child>,
    /// The first row left out until the reader asks for all.
    next: Option<&'a Child>,
    rows: usize,
    matches: usize,
}

impl Found<'_> {
    fn hidden(&self) -> impl Iterator<Item = &Child> {
        (self.list.children.iter())
            .filter(|child| !self.children.iter().any(|shown| ptr::eq(*shown, *child)))
    }
}

impl Search {
    /// Whether the words typed are all in `row`.
    fn matches(&self, row: &Node) -> bool {
        let says = text_of(row);
        self.words.iter().all(|word| says.contains(word))
    }

    /// What to draw of `list`, which is called `target`.
    fn find<'a>(&'a self, target: &'a Target, list: &'a Stack) -> Found<'a> {
        let all = if self.words.is_empty() {
            self.all
        } else {
            self.all_found
        };
        let most = if all { usize::MAX } else { FIRST };
        let mut found = Found {
            target,
            search: self,
            list,
            children: list.children.iter().collect(),
            next: None,
            rows: rows(list),
            matches: rows(list),
        };
        if !self.words.is_empty() {
            found.children.retain(|child| match &child.node {
                Node::Divider(_) => false,
                // What was cut off can't be searched. The end still says so.
                Node::Placeholder(Placeholder::Truncated) => true,
                row => self.matches(row),
            });
            found.matches = (found.children.iter())
                .filter(|child| is_row(child))
                .count();
        }
        let next = (found.children.iter().enumerate())
            .filter(|(_, child)| is_row(child))
            .nth(most)
            .map(|(at, child)| (at, *child));
        if let Some((at, child)) = next {
            found.next = Some(child);
            found.children.truncate(at);
            // A rule is between two rows.
            while found.children.pop_if(|last| !is_row(last)).is_some() {}
        }
        found
    }
}

impl SurfacePanel {
    /// Takes the long lists of `tree`. What the reader typed stays.
    pub(super) fn sync_searches(
        &mut self,
        tree: Option<&SurfaceTree>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let mut before = std::mem::take(&mut self.searches);
        let mut searches = HashMap::new();
        for node in tree.into_iter().flat_map(|tree| tree.root.descendants()) {
            let Node::Stack(list) = node else { continue };
            let Some(target) = list.list.as_ref().filter(|_| may_hide(list)) else {
                continue;
            };
            // One list can be in several places, such as in two tabs.
            if searches.contains_key(target) {
                continue;
            }
            let search = before.remove(target);
            // The field doesn't go while the reader types in it.
            let is_searching = (search.as_ref()).is_some_and(|search| !search.words.is_empty());
            if rows(list) < LONG && !is_searching {
                continue;
            }
            let search = search.unwrap_or_else(|| new_search(target, window, cx));
            searches.insert(target.clone(), search);
        }
        self.searches = searches;
    }

    /// What the keyboard can be at first in `row`. Not looked for from a
    /// dialog's or a tab's content on, as that may not be drawn.
    fn first_control(&self, row: &Child) -> Option<FocusHandle> {
        let mut drawn = (row.node.descendants())
            .take_while(|node| !matches!(node, Node::Modal(_) | Node::Tabs(_)));
        drawn.find_map(|node| match node {
            // One without content has a title that can't be pressed.
            Node::Collapsible(section) if section.content.is_some() => {
                Some(self.sections.get(&section.target)?.focus.clone())
            }
            Node::Button(button) => Some(
                self.controls
                    .get(&button.target)?
                    .presses
                    .first()?
                    .focus
                    .clone(),
            ),
            _ => None,
        })
    }

    /// What to draw of `list`, if it is a long one.
    pub(super) fn find_rows<'a>(&'a self, list: &'a Stack) -> Option<Found<'a>> {
        let target = list.list.as_ref()?;
        Some(self.searches.get(target)?.find(target, list))
    }

    fn found(&self, target: &Target) -> Option<Found<'_>> {
        let list = (self.tree.as_ref()?.root.descendants()).find_map(|node| match node {
            Node::Stack(list) if list.list.as_ref() == Some(target) => Some(list),
            _ => None,
        });
        self.find_rows(list?)
    }

    /// The reader typed in the search of the list `target`.
    pub(crate) fn search(&mut self, target: &Target, cx: &mut Context<'_, Self>) {
        let Some(search) = self.searches.get_mut(target) else {
            return;
        };
        let typed = search.typed.read(cx).value().to_lowercase();
        let words: Vec<_> = typed.split_whitespace().map(str::to_owned).collect();
        search.all_found &= search.words == words;
        search.words = words;
        // A button drawn again where it was came under the pointer by itself.
        if let Some(found) = self.found(target) {
            for node in found.hidden().flat_map(|row| row.node.descendants()) {
                if let Node::Button(button) = node {
                    for press in &self.controls[&button.target].presses {
                        press.forget();
                    }
                }
            }
        }
        cx.notify();
    }

    /// The reader asked for all of the list `target`. The button goes, and a
    /// keyboard that was on it goes on to the first row that comes.
    pub(crate) fn show_all(
        &mut self,
        target: &Target,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let next = (self.found(target)).and_then(|found| self.first_control(found.next?));
        if let Some(search) = self.searches.get_mut(target) {
            // A click leaves the keyboard where it is, such as in the composer.
            if search.rest.is_focused(window) {
                match next {
                    Some(next) => window.focus(&next, cx),
                    None => window.blur(cx),
                }
            }
            search.all = true;
            search.all_found = true;
            cx.notify();
        }
    }

    /// Brings out child `at` of the list `target`: clears a search that
    /// doesn't find it, and shows all rows if it is still left out.
    pub(super) fn show_row(
        &mut self,
        target: &Target,
        at: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(found) = self.found(target) else {
            return;
        };
        if !found.search.matches(&found.list.children[at].node) {
            let typed = found.search.typed.clone();
            typed.update(cx, |typed, cx| typed.set_value("", window, cx));
            self.search(target, cx);
        }
        let is_left_out = self.found(target).is_some_and(|found| {
            let row = &found.list.children[at];
            found.hidden().any(|hidden| ptr::eq(hidden, row))
        });
        if is_left_out {
            self.show_all(target, window, cx);
        }
    }

    /// `rows`, what is drawn of the list, under its search.
    pub(super) fn render_search(
        &self,
        found: &Found<'_>,
        rows: AnyElement,
        canvas: &Canvas<'_>,
        cx: &App,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let search = found.search;
        let is_searching = !search.words.is_empty();
        let count = div().text_xs().text_color(muted).whitespace_nowrap();
        // Only what a search finds is announced, not each list that appears.
        let count = if is_searching {
            let says = format!("{} of {}", found.matches, found.rows);
            count.child(LiveRegion::new(self.id(Part::Found(found.target)), says))
        } else {
            count.child(format!("{} items", found.rows))
        };
        let field = Input::new(&search.typed)
            .id(self.id(Part::Search(found.target)))
            .aria_label(format!("Search {} items", found.rows))
            .with_size(design::FIELD)
            .prefix(Icon::new(IconName::Search).text_color(muted))
            .cleanable(true)
            .suffix(count);
        let in_dialog = canvas.in_dialog;
        // While there is a search, the rows keep the room they had, so that
        // the transcript's end can't pull the field away. A window's height
        // of it is enough for that.
        let room = (search.height.get()).min(canvas.window.viewport_size().height);
        let height = Rc::clone(&search.height);
        v_flex()
            .w_full()
            .gap(space::SIBLING)
            .child(
                div()
                    // Kit's input clears itself first. A second Escape leaves
                    // it, and doesn't stop the turn. A dialog closes on that.
                    .when(!in_dialog, |field| {
                        field.on_action(|_: &Escape, window, cx| window.blur(cx))
                    })
                    .child(field),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(space::PART)
                    .when(is_searching, |area| area.min_h(room))
                    .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                    .child(rows)
                    .when(found.matches == 0, |area| {
                        area.child(div().text_sm().text_color(muted).child("No matches"))
                    })
                    .children((found.next.is_some()).then(|| self.render_rest(found, canvas, cx))),
            )
            .into_any_element()
    }

    /// The button that shows the rest, its words under those of the rows.
    fn render_rest(&self, found: &Found<'_>, canvas: &Canvas<'_>, cx: &App) -> impl IntoElement {
        let indent = match found.children.first().map(|row| &row.node) {
            Some(Node::Collapsible(section)) => indent(section.icon.as_deref()),
            _ => Rems::ZERO,
        };
        let rest = &found.search.rest;
        let (panel, target) = (canvas.panel.clone(), found.target.clone());
        let in_dialog = canvas.in_dialog;
        Button::new(self.id(Part::ShowAll(found.target)))
            .custom(design::quiet(cx))
            .with_size(design::TOOL)
            .when(rest.is_focused(canvas.window), |button| {
                button.text_color(cx.theme().foreground)
            })
            .track_focus(rest)
            .label(format!("Show all {}", found.matches))
            .self_start()
            .ml(indent - SMALL_PADDING)
            .on_click(move |_, window, cx| {
                if in_dialog {
                    let _ = panel.update(cx, |panel, cx| panel.show_all(&target, window, cx));
                } else {
                    emit(&panel, SurfaceEvent::ShowAll(target.clone()), cx);
                }
            })
    }
}

fn new_search(target: &Target, window: &mut Window, cx: &mut Context<'_, SurfacePanel>) -> Search {
    let list = target.clone();
    let typed = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Search")
            .clean_on_escape()
    });
    let subscription = cx.subscribe_in(
        &typed,
        window,
        move |panel, _, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            // In a dialog the transcript under it stays as it is.
            if window.has_active_dialog(cx) {
                panel.search(&list, cx);
            } else {
                cx.emit(SurfaceEvent::Search(list.clone()));
            }
        },
    );
    Search {
        typed,
        rest: cx.focus_handle(),
        words: Vec::new(),
        all: false,
        all_found: false,
        height: Rc::default(),
        _typed: subscription,
    }
}
