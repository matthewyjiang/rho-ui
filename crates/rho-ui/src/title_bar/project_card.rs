//! The card of the title bar's projects: each one's branch, where the
//! session works on it, and its repository's web page.
//!
//! The pointer resting on the projects shows it. A key
//! ([`crate::ShowProject`]) and a finger's tap open the same card as a Kit
//! `Popover`, which takes the keyboard, closes with Escape and gives the
//! keyboard back.
//!
//! For the pointer it hangs in Kit's `Popup`, whose owner says when it is
//! open, with the delays of Kit's `HoverCard`. That one opens on a pointer
//! that crosses the projects slowly, and closes on one that takes its time
//! to the card: over the gap below the bar, or past the end of the names on
//! its way to a button at the card's right.

use std::{rc::Rc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{Popup, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    popover::Popover,
    v_flex, ActiveTheme as _, Icon, IconName, Selectable, Sizable as _, StyledExt as _,
    ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, rems, Anchor, AnyElement, App, AppContext as _, Bounds, Context, DispatchPhase,
    Entity, FocusHandle, Hitbox, HitboxBehavior, InteractiveElement as _, IntoElement,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Rems,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
};

use super::{Go, ProjectClick, BADGE_REMS};
use crate::{
    badge::{Badge, Mark},
    design::{space, CHROME, TOOL},
    desktop::{self, Handed},
    machines::MachineTag,
    repo::{self, Head},
    workspaces::Workspace,
};

/// How long the pointer rests on the projects before their card shows, and
/// how long it may be off both before the card goes: Kit's `HoverCard`'s
/// own, as the sidebar's card has them.
const OPENS_AFTER: Duration = Duration::from_millis(600);
const CLOSES_AFTER: Duration = Duration::from_millis(300);

/// How far a resting pointer may stray, and one on its way to the card may
/// be off its course: 4 px, more than a hand's tremble and less than a line
/// of text.
const STRAY: Rems = space::PART;

/// Between the bar and the card, as Kit's popups hang.
const GAP: Rems = space::PART;

/// The card's width, as the sidebar's session card's.
const WIDTH: Rems = Rems(20.);

/// The card's padding (Kit's `p_3`, both sides) and the margin Kit keeps a
/// popup from the window's edges (8 px, both sides): a narrower window
/// than the card and these narrows the card.
const AROUND: Rems = Rems(1.5 + 1.);

/// The tallest the card's projects get before they scroll: six of three
/// lines each.
const PROJECTS_MOST: Rems = Rems(28.);

/// How one bar's card is open, kept across frames.
pub(crate) struct ProjectCard {
    shown: Shown,
    /// Opens or closes the card for the pointer, once its delay is over.
    due: Option<Task<()>>,
    /// Where the pointer rests on the projects: it has to go further than
    /// [`STRAY`] from there to count as moved. Also where it was as the
    /// card was put away, so it doesn't come back for a pointer that stays.
    rest: Option<Point<Pixels>>,
    /// Where the pointer last was on the projects, unless it has been on
    /// the card since: where its way to the card starts.
    left: Option<Point<Pixels>>,
    /// The projects' part of the bar, and the card with the gap above it,
    /// as last drawn.
    projects: Option<Hitbox>,
    card: Option<Hitbox>,
    /// Whether it was held open as the last press began: a press outside
    /// closes it, so a tap on the projects doesn't open it again.
    was_held: bool,
    /// The first button's, which takes the keyboard as the card opens.
    first: FocusHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Closed,
    /// While the pointer is on the projects or the card, or on its way
    /// from one to the other.
    Hovered,
    /// Until it is closed.
    Held(By),
}

/// What opened a card that is held open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Key,
    /// A finger, whose tap is no click on the projects, so the card offers
    /// what a click does.
    Touch,
}

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    Projects,
    Card,
    Neither,
}

impl ProjectCard {
    /// Closed, also for a pointer that rests where the bar opens, as after
    /// a click on the projects of the bar before it.
    pub(crate) fn new(window: &Window, cx: &mut Context<'_, Self>) -> Self {
        Self {
            shown: Shown::Closed,
            due: None,
            rest: Some(window.mouse_position()),
            left: None,
            projects: None,
            card: None,
            was_held: false,
            first: cx.focus_handle(),
        }
    }

    /// Opens the card for the keyboard, or closes it.
    pub(crate) fn toggle(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        if self.is_held() {
            self.put_away(window, cx);
        } else {
            self.show(Shown::Held(By::Key), cx);
        }
    }

    /// Closes the card until the pointer moves on the projects again.
    pub(crate) fn put_away(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.rest = Some(window.mouse_position());
        self.show(Shown::Closed, cx);
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<'_, Self>) {
        self.due = None;
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }

    fn is_held(&self) -> bool {
        matches!(self.shown, Shown::Held(_))
    }

    /// What of them the pointer is on, under no dialog or menu.
    fn over(&self, window: &Window) -> Over {
        let on = |part: &Option<Hitbox>| part.as_ref().is_some_and(|part| part.is_hovered(window));
        if self.shown == Shown::Hovered && on(&self.card) {
            Over::Card
        } else if on(&self.projects) {
            Over::Projects
        } else {
            Over::Neither
        }
    }

    /// The pointer moved.
    fn moved(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<'_, Self>) {
        let at = event.position;
        match (self.shown, self.over(window)) {
            (Shown::Held(_), _) => {}
            // A drag that passes over is no look at the projects.
            (Shown::Closed, Over::Projects) if event.pressed_button.is_none() => {
                let stray = STRAY.to_pixels(window.rem_size());
                let rests = |rest: Point<Pixels>| {
                    let moved = at - rest;
                    moved.x.abs() <= stray && moved.y.abs() <= stray
                };
                if !self.rest.is_some_and(rests) {
                    self.rest = Some(at);
                    self.after(OPENS_AFTER, Self::rested, window, cx);
                }
            }
            (Shown::Closed, _) => {
                self.rest = None;
                self.due = None;
            }
            (Shown::Hovered, Over::Projects) => {
                self.left = Some(at);
                self.due = None;
            }
            (Shown::Hovered, Over::Card) => {
                self.left = None;
                self.due = None;
            }
            (Shown::Hovered, Over::Neither) => {
                if self.due.is_none() || self.nears(at, window) {
                    self.after(CLOSES_AFTER, Self::strayed, window, cx);
                }
            }
        }
    }

    /// The pointer left the window.
    fn exited(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        match self.shown {
            Shown::Closed => {
                self.rest = None;
                self.due = None;
            }
            Shown::Hovered if self.due.is_none() => {
                self.after(CLOSES_AFTER, Self::strayed, window, cx);
            }
            Shown::Hovered | Shown::Held(_) => {}
        }
    }

    /// Whether a pointer that left the projects is still on its way to the
    /// card at `at`: between the lines from where it left them to the
    /// card's two upper corners.
    fn nears(&self, at: Point<Pixels>, window: &Window) -> bool {
        let (Some(left), Some(card)) = (self.left, &self.card) else {
            return false;
        };
        heads_for(left, card.bounds, at, STRAY.to_pixels(window.rem_size()))
    }

    /// Runs `then` once `delay` is over, in place of what was due.
    fn after(
        &mut self,
        delay: Duration,
        then: fn(&mut Self, &Window, &mut Context<'_, Self>),
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.due = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| then(this, window, cx));
        }));
    }

    /// The pointer rested on the projects: shows the card, unless something
    /// covers them by now.
    fn rested(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.due = None;
        if self.over(window) == Over::Projects {
            self.left = self.rest;
            self.show(Shown::Hovered, cx);
        }
    }

    /// The pointer has been off the projects and the card.
    fn strayed(&mut self, _: &Window, cx: &mut Context<'_, Self>) {
        self.rest = None;
        self.show(Shown::Closed, cx);
    }

    /// A button or finger went down, anywhere: a press on the projects is
    /// what the pointer came for, and one elsewhere has left them. A card
    /// held open closes itself.
    fn pressed(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.was_held = self.is_held();
        if !self.was_held && self.over(window) != Over::Card {
            self.put_away(window, cx);
        }
    }

    /// A tap on the projects opens the card, or leaves it closed as its
    /// press closed it.
    fn tapped(&mut self, cx: &mut Context<'_, Self>) {
        if !self.was_held {
            self.show(Shown::Held(By::Touch), cx);
        }
    }
}

/// Whether `at` lies between the lines from `from`, on the bar, to the two
/// upper corners of `card` below it, or within `stray` of them.
fn heads_for(from: Point<Pixels>, card: Bounds<Pixels>, at: Point<Pixels>, stray: Pixels) -> bool {
    let way = card.top() - from.y;
    if way <= Pixels::ZERO || at.y >= card.top() {
        return false;
    }
    let gone = ((at.y - from.y + stray) / way).clamp(0., 1.);
    let leftmost = from.x + (card.left() - from.x) * gone - stray;
    let rightmost = from.x + (card.right() - from.x) * gone + stray;
    (leftmost..=rightmost).contains(&at.x)
}

/// What the card says of one project: only what is known.
#[derive(Clone)]
pub(super) struct Facts {
    mark: Mark,
    /// With its owner, as the bar beside it leaves that out.
    name: SharedString,
    short_name: SharedString,
    head: Option<Head>,
    place: Where,
    /// Its repository's web page.
    page: Option<SharedString>,
}

/// Where a session works on a project.
#[derive(Clone)]
enum Where {
    /// In this folder, its home shown as `~`.
    Folder(SharedString),
    /// In a git worktree, whose folder's name rho makes up.
    Worktree,
    /// In one rho adds as the session starts.
    NewWorktree,
}

impl Facts {
    pub(super) fn of(workspace: &Workspace) -> Self {
        Self {
            mark: workspace.mark(),
            name: workspace.name.clone(),
            short_name: workspace.short_name.clone(),
            head: workspace.head().cloned(),
            place: if workspace.in_worktree() {
                Where::Worktree
            } else {
                Where::Folder(workspace.path.clone())
            },
            page: workspace
                .origin()
                .and_then(repo::web_url)
                .map(SharedString::from),
        }
    }

    /// These, for a session that will start in a worktree of its own: on a
    /// branch that isn't made yet.
    pub(super) fn in_new_worktree(&mut self) {
        self.head = None;
        self.place = Where::NewWorktree;
    }

    /// Its lines under its name, as the icon, the words, and what
    /// assistive technology reads.
    fn lines(&self) -> Vec<Line> {
        let head = self.head.as_ref().map(|head| match head {
            Head::Branch(name) => Line::new("branch", Lucide::GitBranch, name, "Branch"),
            Head::Detached(hash) => {
                Line::new("commit", Lucide::GitCommitHorizontal, hash, "Commit")
            }
        });
        let place = match &self.place {
            Where::Folder(path) => Line::new("place", Lucide::Folder, path, "Folder"),
            Where::Worktree => Line::new("place", Lucide::FolderGit2, "Worktree", ""),
            Where::NewWorktree => Line::new("place", Lucide::FolderGit2, "New worktree", ""),
        };
        head.into_iter().chain([place]).collect()
    }
}

struct Line {
    id: &'static str,
    icon: Lucide,
    text: SharedString,
    spoken: SharedString,
}

impl Line {
    /// `kind` says what `text` is where the icon alone does, to assistive
    /// technology.
    fn new(id: &'static str, icon: Lucide, text: &str, kind: &str) -> Self {
        Self {
            id,
            icon,
            text: text.to_owned().into(),
            spoken: format!("{kind} {text}").trim().to_owned().into(),
        }
    }

    fn render(self, of: &str, cx: &App) -> AnyElement {
        h_flex()
            .id(SharedString::from(format!("{of}-{}", self.id)))
            .test_support()
            .aria_label(self.spoken)
            .items_start()
            .gap(space::SIBLING)
            .child(
                // As tall as a line of the text, so a wrapped one keeps its
                // icon on its first.
                h_flex()
                    .flex_shrink_0()
                    .w(rems(BADGE_REMS))
                    .h(rems(LINE_REMS))
                    .justify_center()
                    .child(
                        Icon::new(self.icon)
                            .small()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(rems(LINE_REMS))
                    .child(self.text),
            )
            .into_any_element()
    }
}

/// A line of a project's name: as tall as the button beside it
/// ([`TOOL`]), so a project without one keeps the same rhythm.
const NAME_REMS: f32 = 1.5;

/// [`NAME_REMS`] beside a finger's button ([`CHROME`]).
const NAME_TOUCH_REMS: f32 = 2.;

/// A line of the card's text, in rems.
const LINE_REMS: f32 = 1.25;

/// The projects at the head of the bar with their card.
pub(super) struct WithCard {
    pub(super) card: Entity<ProjectCard>,
    pub(super) facts: Vec<Facts>,
    /// The machine the session runs on, when it is worth naming.
    pub(super) machine: Option<MachineTag>,
}

/// What the card shows, shared by its two hosts.
#[derive(Clone, IntoElement)]
struct Body {
    card: Entity<ProjectCard>,
    facts: Vec<Facts>,
    machine: Option<MachineTag>,
    /// What a click on the projects does.
    click: Option<(ProjectClick, Go)>,
}

impl WithCard {
    /// `projects`, as the bar draws them, showing the card; `click` is what
    /// a click on them does.
    pub(super) fn wrap(
        self,
        projects: AnyElement,
        click: Option<(ProjectClick, Go)>,
        cx: &App,
    ) -> AnyElement {
        let Self {
            card,
            facts,
            machine,
        } = self;
        let shown = card.read(cx).shown;
        let body = Body {
            card: card.clone(),
            facts,
            machine,
            click,
        };
        h_flex()
            .id("title-project-card")
            .test_support()
            .relative()
            // As tall as the bar, so the card hangs from its edge and the
            // pointer finds it from anywhere in its height.
            .h_full()
            .min_w_0()
            .on_click({
                let card = card.clone();
                move |_, window, cx| {
                    if window.last_input_was_touch() {
                        card.update(cx, ProjectCard::tapped);
                    }
                }
            })
            .child(follow_pointer(card.clone()))
            .child(projects)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .child(hovered(&card, &body, shown, cx))
                    .child(held(card, body, shown, cx)),
            )
            .into_any_element()
    }
}

/// Tells `card` where its projects are, laid over them, and what the
/// pointer does.
fn follow_pointer(card: Entity<ProjectCard>) -> impl IntoElement {
    let drawn = card.clone();
    canvas(
        move |bounds, window, cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            drawn.update(cx, |card, _| card.projects = Some(hitbox));
        },
        move |_, (), window, _| {
            let (moved, exited, pressed) = (card.clone(), card.clone(), card);
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                // A finger that scrolls hovers over nothing.
                if phase == DispatchPhase::Bubble && !window.last_input_was_touch() {
                    moved.update(cx, |card, cx| card.moved(event, window, cx));
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    exited.update(cx, |card, cx| card.exited(window, cx));
                }
            });
            // Before the held card takes the press as one outside it.
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    pressed.update(cx, |card, cx| card.pressed(window, cx));
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The card for the pointer.
fn hovered(card: &Entity<ProjectCard>, body: &Body, shown: Shown, cx: &App) -> impl IntoElement {
    let content = (shown == Shown::Hovered).then(|| {
        let card = card.clone();
        // The gap is the card's too, so a pointer can stop in it.
        div()
            .relative()
            .pt(GAP)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        card.update(cx, |card, _| card.card = Some(hitbox));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                v_flex()
                    .id("content")
                    .tab_group()
                    .popover_style(cx)
                    .p_3()
                    .child(body.clone()),
            )
    });
    let popup = Popup::new("project-card-hovered", HangPoint).anchor(Anchor::TopLeft);
    match content {
        Some(content) => popup.content(content),
        None => popup,
    }
}

/// The card held open, hung where the pointer's is.
fn held(card: Entity<ProjectCard>, body: Body, shown: Shown, cx: &App) -> impl IntoElement {
    let first = body.has_button().then(|| card.read(cx).first.clone());
    Popover::new("project-card-held")
        .anchor(Anchor::TopLeft)
        .open(matches!(shown, Shown::Held(_)))
        .on_open_change(move |&open, window, cx| {
            if !open {
                card.update(cx, |card, cx| card.put_away(window, cx));
            }
        })
        .when_some(first, |popover, first| popover.track_focus(&first))
        .trigger(HangPoint)
        .content(move |_, _, _| body.clone())
}

/// The point the card hangs from. Kit's Popover takes only a selectable
/// trigger, and this one is never clicked.
#[derive(IntoElement)]
struct HangPoint;

impl Selectable for HangPoint {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }
}

impl RenderOnce for HangPoint {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
    }
}

impl RenderOnce for Body {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let card = self.card.read(cx);
        let touch = card.shown == Shown::Held(By::Touch);
        // Until a project's button takes it.
        let mut first = Some(card.first.clone());
        let (size, name_height) = if touch {
            (CHROME, NAME_TOUCH_REMS)
        } else {
            (TOOL, NAME_REMS)
        };
        let several = self.facts.len() > 1;
        let projects: Vec<AnyElement> = self
            .facts
            .iter()
            .enumerate()
            .map(|(ix, facts)| {
                let id = format!("project-card-{ix}");
                let open = facts.page.clone().map(|page| {
                    self.open_button(format!("{id}-open"), facts, page)
                        .with_size(size)
                        .when_some(first.take(), |button, first| button.track_focus(&first))
                });
                let lines = facts.lines().into_iter().map(|line| line.render(&id, cx));
                v_flex()
                    .id(SharedString::from(id.clone()))
                    .test_support()
                    .gap(space::PART)
                    .child(name_line(facts, name_height, open))
                    .children(lines)
                    // One project's machine is a line of its own facts.
                    .when(!several, |project| project.children(self.machine_line(cx)))
                    .into_any_element()
            })
            .collect();
        let start = self.click.as_ref().filter(|_| touch);
        let start = start.map(|(click, go)| self.start_button(*click, go).with_size(size));
        let room = Rems(window.viewport_size().width / window.rem_size() - AROUND.0);
        v_flex()
            .id("project-card")
            .test_support()
            .w(Rems(WIDTH.0.min(room.0)))
            .gap(space::GROUP)
            .text_sm()
            .child(
                v_flex()
                    .id("project-card-projects")
                    .max_h(PROJECTS_MOST)
                    .overflow_y_scroll()
                    // Room for a button's focus ring, which scrolling clips.
                    .m(-space::PART)
                    .p(space::PART)
                    .gap(space::GROUP)
                    .children(projects),
            )
            .when(several, |card| card.children(self.machine_line(cx)))
            .when_some(start, |card, start| card.child(h_flex().child(start)))
    }
}

impl Body {
    fn has_button(&self) -> bool {
        self.facts.iter().any(|facts| facts.page.is_some())
    }

    fn machine_line(&self, cx: &App) -> Option<AnyElement> {
        let machine = self.machine.as_ref()?;
        let line = Line::new("machine", machine.icon.lucide(), &machine.label, "On");
        Some(line.render("project-card", cx))
    }

    /// The button that opens `page`, the web page of the repository of
    /// `facts`, and puts the card away.
    fn open_button(&self, id: String, facts: &Facts, page: SharedString) -> Button {
        let card = self.card.clone();
        Button::new(SharedString::from(id))
            .ghost()
            .flex_shrink_0()
            .icon(IconName::ExternalLink)
            .accessibility_label(format!("Open {}’s repository", facts.short_name))
            .tooltip("Open repository")
            .on_click(move |_, window, cx| {
                desktop::hand(Handed::Page(page.to_string()), cx);
                card.update(cx, |card, cx| card.put_away(window, cx));
            })
    }

    /// What a click on the projects does, for a finger.
    fn start_button(&self, click: ProjectClick, go: &Go) -> Button {
        let (icon, label) = match (click, self.facts.as_slice()) {
            (ProjectClick::NewSession, [first, _, ..]) => {
                (Lucide::Plus, format!("New session in {}", first.short_name))
            }
            (ProjectClick::NewSession, _) => (Lucide::Plus, "New session".to_owned()),
            (ProjectClick::Change, _) => (Lucide::Folder, "Change project".to_owned()),
        };
        let (go, card) = (Rc::clone(go), self.card.clone());
        Button::new("project-card-start")
            .outline()
            .icon(icon)
            .label(label)
            .on_click(move |_, window, cx| {
                card.update(cx, |card, cx| card.put_away(window, cx));
                go(window, cx);
            })
    }
}

/// The project's badge and name, `height` rems tall on one line, and the
/// button that opens its page.
fn name_line(facts: &Facts, height: f32, open: Option<Button>) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap(space::SIBLING)
        .child(
            h_flex()
                .flex_shrink_0()
                .h(rems(height))
                .child(Badge::new(facts.mark.clone(), rems(BADGE_REMS))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(rems((height - LINE_REMS) / 2.))
                .line_height(rems(LINE_REMS))
                .font_medium()
                .child(facts.name.clone()),
        )
        .children(open)
}

/// A new bar's card, closed.
pub(crate) fn project_card(window: &Window, cx: &mut App) -> Entity<ProjectCard> {
    cx.new(|cx| ProjectCard::new(window, cx))
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size, Bounds, Pixels, Point};

    use super::heads_for;

    #[expect(
        clippy::disallowed_methods,
        reason = "the pointer and what is drawn are in pixels"
    )]
    fn px(n: f32) -> Pixels {
        gpui_kit::px(n)
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    /// The way from the names to the card opens up towards its corners: a
    /// pointer that goes on along the bar, or away from the card, is off it.
    #[test]
    fn the_way_to_the_card_is_between_its_corners() {
        let card = Bounds::new(at(20., 43.), size(px(344.), px(150.)));
        let from = at(90., 22.);
        let cases = [
            ("down to the card", at(90., 40.), true),
            ("to the button at its right", at(205., 32.), true),
            ("a first step to the right", at(96., 22.), true),
            ("on along the bar", at(200., 22.), false),
            ("up", at(110., 10.), false),
            ("beside the card", at(380., 60.), false),
        ];
        for (way, position, expected) in cases {
            assert_eq!(heads_for(from, card, position, px(4.)), expected, "{way}");
        }
    }
}
