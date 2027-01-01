//! A surface a session's `ui` tool showed, drawn in the transcript under
//! the call that showed it, with GPUI Kit's controls.
//!
//! [`Surfaces`] keeps the session's [`SurfaceStore`] and a
//! [`SurfacePanel`] for each surface in it. A panel draws a
//! [`SurfaceTree`] and owns what Kit's controls keep between frames: the
//! text being typed, a slider's thumb, the tab showing. What the user does
//! leaves as a [`SurfaceEvent`]; the session view gives it to the store,
//! and the panel takes the surface as it then stands
//! ([`SurfacePanel::show`]), so checks and bindings follow each edit.

mod answers;
mod changes;
mod choice_button;
mod collapsible;
mod controls;
mod fields;
mod host;
mod icons;
mod inputs;
mod list_search;
mod media;
mod modal;
mod pointer;
mod render;
mod title;
mod waits;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window,
};
use rho_ui_core::surface::{Action, MediaKind, Node, Pointer, SurfaceStore, SurfaceTree, Target};
use serde_json::Value;

pub(crate) use answers::Receipts;
use controls::{FieldWidget, SliderWidget};
pub(crate) use host::{Left, Surfaces, Unkept};
use media::Embedded;
pub(crate) use waits::PartId;

use crate::pictures::{PictureRead, Pictures};

/// What the user did on a surface.
#[derive(Clone, Debug)]
pub(crate) enum SurfaceEvent {
    /// The reader opened or shut an inline section.
    Toggle(Target),
    /// The reader typed in a list's search.
    Search(Target),
    /// The reader asked for all rows of a long list.
    ShowAll(Target),
    /// Entered `value` in a control bound to `binding`.
    Write { binding: Pointer, value: Value },
    /// Pressed the button `target`, which runs `action`.
    Act {
        target: Target,
        action: Action,
        carries: Carries,
    },
    /// Clicked a link in a text.
    Link(String),
}

/// Whether an action sends what the user entered.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Carries {
    Input,
    Nothing,
}

/// An element of a surface panel, for its ID.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Part<'a> {
    /// The panel itself.
    Panel,
    /// What draws the component instance.
    Control(&'a Target),
    /// The option at an index of a choice picker.
    Option(&'a Target, usize),
    /// The value beside a slider.
    SliderValue(&'a Target),
    /// Why what an input shows is kept out of the data model.
    Problem(&'a Target),
    /// A failing check message under an input, by index.
    Failure(&'a Target, usize),
    /// The search over a long list.
    Search(&'a Target),
    /// How many of a list's rows a search found.
    Found(&'a Target),
    /// The button that shows the rest of a long list.
    ShowAll(&'a Target),
    /// The content of a modal, in its dialog.
    Modal(&'a Target),
    /// The line that says part of the form uses unsupported A2UI.
    Refused,
    /// The line that says the surface is out of date.
    Stale,
}

/// The ID of `part` of the panel of `surface`. Each name is quoted, so no
/// component or surface ID, whatever it holds, makes two parts' IDs alike.
pub(crate) fn element_id(surface: &str, part: Part<'_>) -> SharedString {
    let instance = |target: &Target| match target.item() {
        Some(item) => format!("{:?} at {item:?}", target.component()),
        None => format!("{:?}", target.component()),
    };
    let part = match part {
        Part::Panel => String::new(),
        Part::Control(target) => format!(" control {}", instance(target)),
        Part::Option(target, ix) => format!(" option {ix} of {}", instance(target)),
        Part::SliderValue(target) => format!(" value of {}", instance(target)),
        Part::Problem(target) => format!(" problem of {}", instance(target)),
        Part::Failure(target, ix) => format!(" failure {ix} of {}", instance(target)),
        Part::Search(target) => format!(" search of {}", instance(target)),
        Part::Found(target) => format!(" found in {}", instance(target)),
        Part::ShowAll(target) => format!(" rest of {}", instance(target)),
        Part::Modal(target) => format!(" modal {}", instance(target)),
        Part::Refused => " refused".to_owned(),
        Part::Stale => " stale".to_owned(),
    };
    SharedString::from(format!("surface {surface:?}{part}"))
}

/// A handler's way back to the panel from one of its controls.
type Handle = WeakEntity<SurfacePanel>;

fn emit(panel: &Handle, event: SurfaceEvent, cx: &mut App) {
    let _ = panel.update(cx, |_, cx| cx.emit(event));
}

/// One surface, as drawn.
pub(crate) struct SurfacePanel {
    changes: changes::Shown,
    focus: FocusHandle,
    surface: String,
    tree: Option<SurfaceTree>,
    /// What the daemon said when it refused an action on the surface,
    /// which then takes no more.
    stale: Option<String>,
    /// Why the app could not show some of the surface's messages.
    refused: Vec<String>,
    call: Option<String>,
    controls: HashMap<Target, Rc<answers::Control>>,
    pointer: Rc<pointer::PointerIntent>,
    dialogs: HashMap<Target, (gpui_kit::component::dialog::DialogId, SharedString)>,
    /// The controls of its text and date fields.
    fields: HashMap<Target, FieldWidget>,
    /// The groups of choices, to notice when focus leaves the whole group.
    choices: HashMap<Target, inputs::ChoiceVisit>,
    /// The controls of its sliders.
    sliders: HashMap<Target, SliderWidget>,
    /// The tab each `Tabs` shows; the first until the user picks another.
    tabs: HashMap<Target, usize>,
    sections: HashMap<Target, collapsible::Section>,
    /// The searches over its long lists.
    searches: HashMap<Target, list_search::Search>,
    /// Its parts that wait for the user.
    waits: waits::Waits,
    /// Until the surface first shows.
    sections_left: collapsible::SectionsLeft,
    /// The pictures its images show from `data:` URLs.
    embedded: Embedded,
    /// The pictures its images show from files, all of entry 0. Each is
    /// read once it is drawn, so one in a closed section isn't.
    files: Entity<Pictures>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<SurfaceEvent> for SurfacePanel {}

impl SurfacePanel {
    fn new(
        surface: String,
        pointer: Rc<pointer::PointerIntent>,
        sections_left: collapsible::SectionsLeft,
        files: Entity<Pictures>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            changes: changes::Shown::default(),
            focus: cx.focus_handle(),
            surface,
            tree: None,
            stale: None,
            refused: Vec::new(),
            call: None,
            controls: HashMap::new(),
            dialogs: HashMap::new(),
            pointer,
            fields: HashMap::new(),
            choices: HashMap::new(),
            sliders: HashMap::new(),
            tabs: HashMap::new(),
            sections: HashMap::new(),
            searches: HashMap::new(),
            waits: waits::Waits::default(),
            sections_left,
            embedded: Embedded::default(),
            _subscriptions: [
                cx.subscribe(&files, |_, _, _: &PictureRead, cx| cx.notify()),
                cx.on_release(|this, cx| {
                    this.embedded.release(cx);
                    this.files.update(cx, |files, cx| files.clear(cx));
                }),
            ],
            files,
        }
    }

    /// The surface's ID.
    pub(crate) fn surface(&self) -> &str {
        &self.surface
    }

    /// Takes the surface as `store` has it, and returns what it was.
    /// Controls keep what the user is doing in them unless the data model
    /// changed under them.
    pub(crate) fn show(
        &mut self,
        store: &SurfaceStore,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<SurfaceTree> {
        let tree = store.tree(&self.surface);
        self.stale = store.stale(&self.surface).map(str::to_owned);
        self.refused = store.refused(&self.surface).to_vec();
        let (mut fields, mut sliders) = (HashSet::new(), HashSet::new());
        let mut choices = HashSet::new();
        let mut images = HashSet::new();
        let call = store.drawn_under(&self.surface);
        self.sync_sections(tree.as_ref(), call, window, cx);
        self.sync_searches(tree.as_ref(), window, cx);
        for node in tree.iter().flat_map(|tree| tree.root.descendants()) {
            match node {
                Node::Field(field) => {
                    self.sync_field(field, window, cx);
                    fields.insert(field.input.target.clone());
                }
                Node::Choices(group) => {
                    let target = &group.input.target;
                    self.choices
                        .entry(target.clone())
                        .or_insert_with(|| inputs::ChoiceVisit::new(target.clone(), window, cx));
                    choices.insert(target.clone());
                }
                Node::Slider(slider) => {
                    self.sync_slider(slider, window, cx);
                    sliders.insert(slider.input.target.clone());
                }
                Node::Media(media) if media.kind == MediaKind::Image => {
                    images.insert(media.url.as_str());
                }
                Node::Text(_)
                | Node::Icon(_)
                | Node::Media(_)
                | Node::Divider(_)
                | Node::Stack(_)
                | Node::Card(_)
                | Node::Tabs(_)
                | Node::Modal(_)
                | Node::Collapsible(_)
                | Node::Button(_)
                | Node::CheckBox(_)
                | Node::Placeholder(_) => {}
            }
        }
        self.choices.retain(|target, _| choices.contains(target));
        self.fields.retain(|target, _| fields.contains(target));
        self.sliders.retain(|target, _| sliders.contains(target));
        self.embedded.keep(&images, cx);
        let new_call = self.call.as_deref() != call;
        self.files.update(cx, |files, cx| {
            if new_call {
                // The files may have changed since the call before.
                files.clear(cx);
            } else {
                files.keep(&images, cx);
            }
        });
        let previous = std::mem::replace(&mut self.tree, tree);
        self.waits.read(self.tree.as_ref());
        self.sync_dialogs(call, window, cx);
        self.sync_controls(call, window, cx);
        cx.notify();
        previous
    }

    fn id(&self, part: Part<'_>) -> SharedString {
        element_id(&self.surface, part)
    }
}

/// Keep forms readable on wide transcripts, with or without a card.
const SURFACE_WIDTH: Rems = Rems(36.);

impl Render for SurfacePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.changes.frame(window, cx);
        let canvas = render::Canvas {
            window,
            panel: &cx.entity().downgrade(),
            in_dialog: false,
            jump: None,
            markdown: crate::figures::extensions(),
        };
        self.waits.redraws();
        let root = self
            .tree
            .as_ref()
            .map(|tree| self.render_node(&tree.root, &canvas, cx));
        v_flex()
            .id(self.id(Part::Panel))
            .track_focus(&self.focus)
            .test_support()
            .aria_label(self.surface.clone())
            .w_full()
            .max_w(SURFACE_WIDTH)
            .mx_auto()
            .text_sm()
            .gap_3()
            .on_prepaint(self.waits.notes_top())
            .on_prepaint(self.changes.locate())
            .children(root)
            .when(self.framed().is_none(), |panel| {
                panel.children(self.status(cx))
            })
            .map(|panel| self.changes.present(panel, self.framed().is_some(), cx))
    }
}

impl SurfacePanel {
    fn framed(&self) -> Option<&Target> {
        match &self.tree.as_ref()?.root {
            Node::Card(card) => Some(&card.target),
            _ => None,
        }
    }

    fn status(&self, cx: &App) -> Option<impl IntoElement> {
        if self.stale.is_none() && self.refused.is_empty() {
            return None;
        }
        let line = |part, icon: IconName, text: String| {
            h_flex()
                .id(self.id(part))
                .test_support()
                .aria_label(text.clone())
                .items_start()
                .gap_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(icon).small().mt_1().flex_shrink_0())
                .child(div().min_w_0().child(text))
        };
        Some(
            v_flex()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .gap_2()
                .children(
                    self.stale.as_ref().map(|said| {
                        line(Part::Stale, IconName::Lock, format!("Form closed: {said}"))
                    }),
                )
                .children((!self.refused.is_empty()).then(|| {
                    line(
                        Part::Refused,
                        IconName::Info,
                        format!("Some items couldn’t be shown: {}", self.refused.join(" ")),
                    )
                })),
        )
    }
}
