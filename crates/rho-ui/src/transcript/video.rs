//! A reply may offer a file, never the contents of a movie. Only Play reserves
//! the one presentation slot and reads the named file on this session's host.

mod bar;
#[cfg(target_family = "wasm")]
#[path = "video/page.rs"]
mod player;
#[cfg(not(target_family = "wasm"))]
mod player;
mod window;

use futures::{
    channel::oneshot,
    future::{select, Either},
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    text::{
        markdown_ast as mdast, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextViewState,
    },
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, AnyElement, App, AppContext as _, Bounds, Context, Entity, EntityId, FocusHandle,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};
use rho_ui_core::Host;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use super::{find::CLEAR, scroll::Scroll, video_block};
use crate::{
    design::space,
    folders::NoHost,
    lightbox, link_menu,
    machines::Place,
    path_links::PathLinks,
    pictures::{PictureRead, Pictures},
    workspaces::Workspaces,
};
use bar::Track;
use player::Player;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding {
    epoch: Option<u64>,
    visit: u64,
}

/// Which video block a viewer is for. Linking a path higher up (or using
/// Find) changes byte offsets but not lines, and a new transcript or a
/// replaced text part has another text entity.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Block {
    text: EntityId,
    visit: u64,
    line: usize,
    path: SharedString,
}

/// The viewers drawn. A row measured apart from the list draws its blocks a
/// second time, which must be as tall as the first.
struct Viewers(HashMap<Block, WeakEntity<Viewer>>);

/// Keeps a block's viewer for as long as the block is drawn.
struct Held(Entity<Viewer>);

#[derive(Clone)]
pub(super) struct Source {
    place: Place,
    workspaces: Entity<Workspaces>,
    links: Entity<PathLinks>,
    binding: Entity<Binding>,
    viewers: Entity<Viewers>,
    scroll: Entity<Scroll>,
    /// Whether the clip that opens, one at a time, is to come into view.
    /// Atomic only as Kit's plugins must be [`Sync`].
    coming: Arc<AtomicBool>,
}

impl Source {
    pub(super) fn new(
        place: &Place,
        workspaces: &Entity<Workspaces>,
        links: &Entity<PathLinks>,
        scroll: Scroll,
        cx: &mut App,
    ) -> Self {
        Self {
            scroll: cx.new(|_| scroll),
            coming: Arc::default(),
            place: place.clone(),
            workspaces: workspaces.clone(),
            links: links.clone(),
            binding: cx.new(|cx| Binding {
                epoch: workspaces.read(cx).epoch(&place.machine),
                visit: 0,
            }),
            viewers: cx.new(|_| Viewers(HashMap::new())),
        }
    }

    pub(super) fn plugin(
        &self,
        entry: usize,
        text: &Entity<TextViewState>,
        pictures: &Entity<Pictures>,
    ) -> Plugin {
        Plugin {
            source: self.clone(),
            entry,
            text: text.entity_id(),
            pictures: pictures.clone(),
        }
    }

    /// The viewer of `block`, in message `entry`: the one drawn, if it is.
    fn viewer(
        &self,
        block: Block,
        entry: usize,
        pictures: &Entity<Pictures>,
        cx: &mut App,
    ) -> Entity<Viewer> {
        self.viewers.update(cx, |Viewers(viewers), cx| {
            if let Some(viewer) = viewers.get(&block).and_then(WeakEntity::upgrade) {
                return viewer;
            }
            viewers.retain(|_, viewer| viewer.upgrade().is_some());
            let place = Room::Message {
                entry,
                pictures: pictures.clone(),
            };
            let viewer = cx.new(|cx| Viewer::new(self, block.path.clone(), place, cx));
            viewers.insert(block, viewer.downgrade());
            viewer
        })
    }

    /// The user goes elsewhere: no clip comes into view by itself.
    pub(super) fn stay(&self) {
        self.coming.store(false, Ordering::Relaxed);
    }

    fn bind(&self, epoch: Option<u64>, cx: &mut App) {
        self.binding.update(cx, |bound, cx| {
            if bound.epoch != epoch {
                bound.epoch = epoch;
                bound.visit += 1;
                cx.notify();
            }
        });
    }
}

impl super::Transcript {
    /// Keyed elements live until redraw. Invalidate their tickets now, so a
    /// finished decode can't start audio after the user has left the pane.
    pub(crate) fn leave_videos(&self, cx: &mut App) {
        self.videos.binding.update(cx, |bound, cx| {
            bound.visit += 1;
            cx.notify();
        });
    }

    /// Revoke a clip as soon as the link stalls, even before Workspaces
    /// installs the next host. Only a fresh click may use a new connection.
    pub(crate) fn stop_videos(&self, cx: &mut App) {
        self.videos.bind(None, cx);
    }

    /// `added` entries of older history went before the first.
    pub(super) fn prepend_videos(&self, added: usize, cx: &mut App) {
        self.videos.viewers.update(cx, |Viewers(viewers), cx| {
            for viewer in viewers.values() {
                // One no longer drawn has no row to measure.
                let _ = viewer.update(cx, |viewer, _| {
                    if let Room::Message { entry, .. } = &mut viewer.room {
                        *entry += added;
                    }
                });
            }
        });
    }

    pub(crate) fn video_link(&self, link: &crate::session_view::Link, cx: &mut App) {
        let source = &self.videos;
        let epoch = match link {
            crate::session_view::Link::Following => {
                source.workspaces.read(cx).epoch(&source.place.machine)
            }
            _ => None,
        };
        source.bind(epoch, cx);
    }
}

pub(super) struct Plugin {
    source: Source,
    entry: usize,
    text: EntityId,
    pictures: Entity<Pictures>,
}

impl MarkdownPlugin for Plugin {
    fn name(&self) -> &'static str {
        "video"
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (path, raw, line) = video_block::parse(node, cx)?;
        Some(
            MarkdownNode::new(self.name(), (line, SharedString::from(path.to_owned())))
                .text(path.to_owned())
                .markdown(raw.to_owned())
                .accessibility_label(path.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some((line, path)) = node.data::<(usize, SharedString)>() else {
            return div().into_any_element();
        };
        let block = Block {
            text: self.text,
            visit: self.source.binding.read(cx).visit,
            line: *line,
            path: path.clone(),
        };
        let key = SharedString::from(format!("video-{}-{}-{line}-{path}", self.text, block.visit));
        let held = w.use_keyed_state(key, cx, |_, cx| {
            let viewer = self.source.viewer(block, self.entry, &self.pictures, cx);
            // Laid out but out of view, the viewer isn't in the tree that
            // redraws the transcript, which is what lets go of it.
            cx.observe(&viewer, |_, _, cx| cx.notify()).detach();
            Held(viewer)
        });
        let Held(viewer) = held.read(cx);
        viewer.clone().into_any_element()
    }
}

enum State {
    Ready,
    Opening(oneshot::Sender<()>),
    Showing(Player, Track),
    Failed(Failure),
}

/// What the bar asks of a player. A place in the clip is in milliseconds.
#[derive(Clone, Copy)]
enum Command {
    Pause,
    Resume,
    Replay,
    Seek(f32),
}

/// The file a viewer plays: `path` from `folder`, as the block names it, on
/// the session's machine.
struct File {
    host: Result<Host, NoHost>,
    folder: PathBuf,
    path: SharedString,
}

enum Failure {
    Missing,
    /// The file is there and can be read, but this computer lacks something
    /// to play it, or it can't be played here at all: another app may.
    Unavailable(SharedString),
    Refused(SharedString),
    Other(SharedString),
}

impl Failure {
    fn description(&self) -> (&'static str, SharedString) {
        match self {
            Self::Missing => ("video-missing", "File not found.".into()),
            Self::Unavailable(why) => ("video-unavailable", why.clone()),
            Self::Refused(why) | Self::Other(why) => ("video-failure", why.clone()),
        }
    }

    fn leaves_the_file(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Refused(_))
    }
}

/// Where a viewer draws its video.
enum Room {
    /// In message `entry`, whose row `pictures` has measured again.
    Message {
        entry: usize,
        pictures: Entity<Pictures>,
    },
    /// In a dialog over the window ([`window`]).
    Window,
}

/// The viewer whose clip opened last, in any session: there is one player.
struct Last(WeakEntity<Viewer>);

impl Global for Last {}

struct Viewer {
    source: Source,
    room: Room,
    path: SharedString,
    state: State,
    binding: Binding,
    generation: u64,
    /// The button that plays it, whichever it is now: Play, Pause, Resume or
    /// Replay. In between, what stands in its place keeps the keyboard there.
    toggle: FocusHandle,
    close: FocusHandle,
    _binding: gpui_kit::Subscription,
}

impl Viewer {
    fn new(source: &Source, path: SharedString, room: Room, cx: &mut Context<'_, Self>) -> Self {
        let subscription = cx.observe(&source.binding, |view: &mut Self, _, cx| {
            if matches!(view.state, State::Opening(_) | State::Showing(..)) {
                view.valid(view.generation, cx);
            }
        });
        cx.on_release(|view: &mut Self, cx| view.retire(cx))
            .detach();
        Self {
            source: source.clone(),
            room,
            path,
            binding: *source.binding.read(cx),
            state: State::Ready,
            _binding: subscription,
            generation: 0,
            toggle: cx.focus_handle(),
            close: cx.focus_handle(),
        }
    }

    fn resize(&self, cx: &mut Context<'_, Self>) {
        if let Room::Message { entry, pictures } = &self.room {
            pictures.update(cx, |_, cx| cx.emit(PictureRead { entry: *entry }));
        }
        cx.notify();
    }

    fn retire(&mut self, cx: &mut App) {
        self.generation += 1;
        match std::mem::replace(&mut self.state, State::Ready) {
            State::Showing(player, _) => player.close(cx),
            State::Opening(cancel) => {
                let _ = cancel.send(());
            }
            State::Ready | State::Failed(_) => {}
        }
    }

    /// It is drawn at `bounds`. Brings it into view as it opens, and later
    /// pauses it once it is out of view: a row that a selection ends in is
    /// drawn there too ([`crate::session_view::held_rows`]).
    fn drawn(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut Context<'_, Self>) {
        let State::Showing(player, _) = &self.state else {
            return;
        };
        if self.source.coming.swap(false, Ordering::Relaxed) {
            let scroll = self.source.scroll.read(cx).clone();
            w.defer(cx, move |w, cx| {
                if scroll.follows(cx) {
                    return;
                }
                // Of one taller than the view, the end with the bar.
                let room = scroll.view().size.height - CLEAR.to_pixels(w.rem_size()) * 2.;
                let top = bounds.top().max(bounds.bottom() - room);
                let shown = Bounds::from_corners(point(bounds.left(), top), bounds.bottom_right());
                scroll.show(shown, w, cx);
            });
            return;
        }
        if !bounds.intersects(&w.content_mask().bounds) && player.pause() {
            // A notification from here is dropped, as it is being drawn.
            cx.on_next_frame(w, |_, _, cx| cx.notify());
        }
    }

    fn fail(&mut self, why: Failure, cx: &mut Context<'_, Self>) {
        self.retire(cx);
        self.state = State::Failed(why);
        self.resize(cx);
    }

    fn connected(&self, cx: &App) -> bool {
        self.binding.epoch.is_some()
            && self.binding == *self.source.binding.read(cx)
            && self.binding.epoch
                == self
                    .source
                    .workspaces
                    .read(cx)
                    .epoch(&self.source.place.machine)
    }

    fn valid(&mut self, generation: u64, cx: &mut Context<'_, Self>) -> bool {
        if generation != self.generation {
            return false;
        }
        if self.connected(cx) {
            return true;
        }
        self.fail(
            Failure::Other("The session’s connection changed.".into()),
            cx,
        );
        false
    }

    /// The most pixels of the screen a picture has, either way.
    fn side(&self, w: &Window, cx: &App) -> usize {
        let side = match self.room {
            Room::Message { .. } => bar::SIDE.to_pixels(w.rem_size()),
            Room::Window => {
                let stage = lightbox::stage_size(w, cx);
                stage.width.max(stage.height)
            }
        };
        bar::pixels(side, w)
    }

    /// Stops its clip for another.
    fn stop(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.state, State::Opening(_) | State::Showing(..)) {
            self.retire(cx);
            self.resize(cx);
        }
    }

    /// Plays it, and stops the clip that played.
    fn open(&mut self, w: &Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.state, State::Ready) || !self.valid(self.generation, cx) {
            return;
        }
        let last = cx
            .try_global::<Last>()
            .and_then(|Last(last)| last.upgrade());
        if let Some(last) = last.filter(|last| *last != cx.entity()) {
            last.update(cx, Self::stop);
        }
        let this = cx.weak_entity();
        cx.set_global(Last(this));
        let claim = match player::claim() {
            Ok(claim) => claim,
            Err(why) => {
                self.fail(why, cx);
                return;
            }
        };
        let place = &self.source.place;
        let file = File {
            host: self.source.workspaces.read(cx).host(&place.machine),
            folder: place.path.clone(),
            path: self.path.clone(),
        };
        let (cancel, stop) = oneshot::channel();
        self.state = State::Opening(cancel);
        if matches!(self.room, Room::Message { .. }) {
            self.source.coming.store(true, Ordering::Relaxed);
        }
        self.resize(cx);
        let generation = self.generation;
        let side = self.side(w, cx);
        cx.spawn_in(w, async move |this, cx| {
            let load = player::load(claim, file, side, cx.background_executor());
            let Either::Right((loaded, _)) = select(stop, Box::pin(load)).await else {
                return;
            };
            let _ = this.update_in(cx, |view, w, cx| {
                if !view.valid(generation, cx) {
                    return;
                }
                match loaded.and_then(|loaded| Player::new(loaded, w, cx)) {
                    Ok(player) => {
                        let track = Track::new(player.length(), w, cx);
                        view.state = State::Showing(player, track);
                        view.resize(cx);
                    }
                    Err(why) => view.fail(why, cx),
                }
            });
        })
        .detach();
    }

    fn control(&mut self, generation: u64, command: Command, cx: &mut Context<'_, Self>) {
        if !self.valid(generation, cx) {
            return;
        }
        let State::Showing(player, track) = &mut self.state else {
            return;
        };
        if let Command::Seek(at) = command {
            track.sought(at);
        }
        player.control(command);
        cx.notify();
    }

    /// The button that opens the clip, `name` with its machine.
    fn play(&self, name: SharedString, cx: &Context<'_, Self>) -> impl IntoElement {
        let file = self.path.rsplit('/').next().unwrap_or_default();
        h_flex().w_full().child(
            button("video-play", "Play", Lucide::Play)
                .track_focus(&self.toggle)
                .disabled(!self.connected(cx))
                .max_w_full()
                .label(format!("Play {file}"))
                .accessibility_label(format!("Play {name}"))
                .tooltip(name)
                .on_click(cx.listener(|this, _, w, cx| this.open(w, cx))),
        )
    }
}

fn button(id: &'static str, label: &'static str, icon: Lucide) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .accessibility_label(label)
}

impl Viewer {
    /// Stops it, as its Close button does. A click leaves the keyboard where
    /// it was.
    fn close_button(&self, cx: &Context<'_, Self>) -> Button {
        button("video-close", "Close", Lucide::Close)
            .track_focus(&self.close)
            .on_click(cx.listener(|this, _, w, cx| {
                // It goes now, and Play comes.
                if this.close.is_focused(w) {
                    this.toggle.focus(w, cx);
                }
                this.retire(cx);
                this.resize(cx);
            }))
    }

    /// Why it doesn't play, and what else can.
    fn failure(&self, name: SharedString, close: Option<Button>, cx: &App) -> AnyElement {
        let State::Failed(reason) = &self.state else {
            return div().into_any_element();
        };
        let (id, why) = reason.description();
        let elsewhere = reason.leaves_the_file().then(|| {
            let links = self.source.links.clone();
            let (label, icon, act) = link_menu::open_video(links.read(cx), &self.path, cx);
            Button::new("video-open")
                .outline()
                .small()
                .icon(Icon::new(icon))
                .label(label)
                .on_click(move |_, w, cx| link_menu::act(act.clone(), &links, w, cx))
        });
        h_flex()
            .id("video-error")
            .aria_label(why.clone())
            .test_support()
            .w_full()
            .gap(space::SIBLING)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(name)
                    .child(
                        div()
                            .id(id)
                            .test_support()
                            .text_color(cx.theme().muted_foreground)
                            .child(why),
                    )
                    .children(elsewhere.map(|open| h_flex().pt(space::PART).child(open))),
            )
            .children(close)
            .into_any_element()
    }

    /// The video in its message.
    fn in_message(&mut self, w: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let machine = self.source.place.machine.as_str();
        let name = SharedString::from(format!("{} · {machine}", self.path));
        let close = self.close_button(cx);
        let stack = v_flex().w_full().gap(space::PART).my_1();
        let side = self.side(w, cx);
        let body = match &mut self.state {
            State::Ready => return stack.child(self.play(name, cx)).into_any_element(),
            State::Failed(_) => self.failure(name, Some(close), cx),
            State::Opening(_) => h_flex()
                .gap(space::SIBLING)
                .child(Spinner::new().small())
                .child(close)
                .into_any_element(),
            State::Showing(player, track) => match player.show(self.generation, side, w, cx) {
                Ok(now) => {
                    let bar = bar::draw(
                        &now,
                        track,
                        Some(close),
                        &self.toggle,
                        self.generation,
                        w,
                        cx,
                    );
                    v_flex()
                        .w_full()
                        .gap(space::PART)
                        .child(
                            div()
                                .id("video-frame")
                                .test_support()
                                .w_full()
                                .aspect_ratio(now.ratio)
                                .max_h(bar::SIDE)
                                .child(now.picture),
                        )
                        .child(bar)
                        .on_prepaint(cx.processor(Self::drawn))
                        .into_any_element()
                }
                Err(why) => {
                    self.fail(why, cx);
                    div().into_any_element()
                }
            },
        };
        stack
            .items_center()
            .child(
                v_flex()
                    .when(self.holds_toggle(w), |body| body.track_focus(&self.toggle))
                    .w(bar::SIDE)
                    .max_w_full()
                    .child(body),
            )
            .into_any_element()
    }

    /// Whether what it draws stands for its toggle, which has the keyboard.
    fn holds_toggle(&self, w: &Window) -> bool {
        matches!(self.state, State::Opening(_) | State::Failed(_)) && self.toggle.is_focused(w)
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if matches!(self.state, State::Opening(_) | State::Showing(..)) && !self.connected(cx) {
            self.fail(
                Failure::Other("The session’s connection changed.".into()),
                cx,
            );
        }
        match self.room {
            Room::Message { .. } => self.in_message(w, cx),
            Room::Window => self.in_window(w, cx),
        }
    }
}
