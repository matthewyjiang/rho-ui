//! A reply may offer a file, never the contents of a movie. Only Play reserves
//! the one presentation slot and reads the named file on this session's host.

mod player;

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
use gpui_kit::{
    div, rems, App, AppContext as _, Bounds, Context, Entity, EntityId, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window,
};
use rho_ui_core::HostFile;
use rho_ui_media::{reserve, Component, Error, Payload, Refusal, INPUT_LIMIT};
use std::collections::HashMap;

use super::video_block;
use crate::{
    design::space,
    folders::{self, NoHost, ReadError},
    link_menu,
    machines::Place,
    path_links::PathLinks,
    pictures::{PictureRead, Pictures},
    workspaces::Workspaces,
};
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
}

impl Source {
    pub(super) fn new(
        place: &Place,
        workspaces: &Entity<Workspaces>,
        links: &Entity<PathLinks>,
        cx: &mut App,
    ) -> Self {
        Self {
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
            let viewer = cx.new(|cx| Viewer::new(self, &block, entry, pictures, cx));
            viewers.insert(block, viewer.downgrade());
            viewer
        })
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
                let _ = viewer.update(cx, |viewer, _| viewer.entry += added);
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
    Showing(Player),
    Failed(Failure),
}

enum Failure {
    Missing,
    /// The file is there and can be read, but this computer lacks something
    /// to play it, or it can't be played here at all: another app may.
    Unavailable(Component),
    Refused(SharedString),
    Other(SharedString),
}

impl Failure {
    fn description(&self) -> (&'static str, SharedString) {
        match self {
            Self::Missing => ("video-missing", "File not found.".into()),
            Self::Unavailable(component) => ("video-unavailable", lacking(*component).into()),
            Self::Refused(why) | Self::Other(why) => ("video-failure", why.clone()),
        }
    }

    fn leaves_the_file(&self) -> bool {
        matches!(self, Self::Unavailable(_) | Self::Refused(_))
    }
}

struct Viewer {
    source: Source,
    pictures: Entity<Pictures>,
    entry: usize,
    path: SharedString,
    state: State,
    binding: Binding,
    generation: u64,
    _binding: gpui_kit::Subscription,
}

impl Viewer {
    fn new(
        source: &Source,
        block: &Block,
        entry: usize,
        pictures: &Entity<Pictures>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let subscription = cx.observe(&source.binding, |view: &mut Self, _, cx| {
            if matches!(view.state, State::Opening(_) | State::Showing(_)) {
                view.valid(view.generation, cx);
            }
        });
        cx.on_release(|view: &mut Self, cx| view.retire(cx))
            .detach();
        Self {
            source: source.clone(),
            entry,
            pictures: pictures.clone(),
            path: block.path.clone(),
            binding: *source.binding.read(cx),
            state: State::Ready,
            _binding: subscription,
            generation: 0,
        }
    }

    fn resize(&self, cx: &mut Context<'_, Self>) {
        self.pictures
            .update(cx, |_, cx| cx.emit(PictureRead { entry: self.entry }));
        cx.notify();
    }

    fn retire(&mut self, cx: &mut App) {
        self.generation += 1;
        match std::mem::replace(&mut self.state, State::Ready) {
            State::Showing(player) => player.close(cx),
            State::Opening(cancel) => {
                let _ = cancel.send(());
            }
            State::Ready | State::Failed(_) => {}
        }
    }

    /// Pauses it once `bounds`, where it is drawn, are out of view: a row that
    /// a selection ends in is drawn there too
    /// ([`crate::session_view::held_rows`]).
    fn pause_unseen(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut Context<'_, Self>) {
        let State::Showing(player) = &self.state else {
            return;
        };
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

    fn open(&mut self, w: &Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.state, State::Ready) || !self.valid(self.generation, cx) {
            return;
        }
        let permit = match reserve() {
            Ok(p) => p,
            Err(e) => {
                self.fail(message(e), cx);
                return;
            }
        };
        let host = self
            .source
            .workspaces
            .read(cx)
            .host(&self.source.place.machine);
        let folder = self.source.place.path.clone();
        let path = self.path.clone();
        let (cancel, stop) = oneshot::channel();
        self.state = State::Opening(cancel);
        self.resize(cx);
        let generation = self.generation;
        cx.spawn_in(w, async move |this, cx| {
            let read = folders::read_file(host, &folder, &path, INPUT_LIMIT);
            let Either::Right((file, stop)) = select(stop, Box::pin(read)).await else {
                return;
            };
            let current = this.update(cx, |view, cx| view.valid(generation, cx));
            if !matches!(current, Ok(true)) {
                return;
            }
            let result = async {
                let bytes = match file {
                    Ok(HostFile::Bytes(bytes)) => bytes,
                    Ok(HostFile::Gone) => return Err(Failure::Missing),
                    Ok(HostFile::TooLarge) => {
                        let text = over(Payload::Input, INPUT_LIMIT + 1, INPUT_LIMIT);
                        return Err(Failure::Refused(text.into()));
                    }
                    Err(why @ ReadError::NoHost(NoHost::Older { .. })) => {
                        return Err(Failure::Other(why.to_string().into()))
                    }
                    Err(_) => {
                        return Err(Failure::Other(
                            "Couldn’t read this file on the session’s machine.".into(),
                        ))
                    }
                };
                let mut job = permit.decode(bytes).map_err(message)?;
                let clip = match select(stop, &mut job).await {
                    Either::Right((result, _)) => result.map_err(message)?,
                    Either::Left((_, job)) => {
                        job.cancel();
                        let _ = job.await;
                        return Err(message(Error::Cancelled));
                    }
                };
                let first = player::frame(&clip, 0, cx.background_executor()).await;
                Ok((clip, first))
            }
            .await;
            let _ = this.update_in(cx, |view, w, cx| {
                if !view.valid(generation, cx) {
                    return;
                }
                match result.and_then(|(clip, first)| {
                    Player::new(clip, first, w, cx).map_err(Failure::Other)
                }) {
                    Ok(player) => {
                        view.state = State::Showing(player);
                        view.resize(cx);
                    }
                    Err(why) => view.fail(why, cx),
                }
            });
        })
        .detach();
    }
}

/// What to install, where that helps. The next Play finds it.
fn lacking(component: Component) -> &'static str {
    match component {
        Component::Ffmpeg => {
            "Videos need FFmpeg’s libraries, version 4 to 9, on this computer. Install FFmpeg, then play again."
        }
        Component::H264 if cfg!(target_os = "linux") => {
            "This computer’s FFmpeg can’t decode H.264. Install OpenH264 or an FFmpeg with H.264, then play again."
        }
        Component::Aac if cfg!(target_os = "linux") => {
            "This computer’s FFmpeg can’t decode AAC. Install an FFmpeg with AAC, then play again."
        }
        Component::Adapter | Component::H264 | Component::Aac | Component::MediaFoundation => {
            "Video playback is unavailable on this system."
        }
    }
}

fn message(error: Error) -> Failure {
    let decode_failure = |reason: &str| {
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr(),
            "rho-ui: couldn’t decode video: {error:?}"
        );
        format!("Couldn’t decode this video ({reason}).").into()
    };
    Failure::Refused(match error {
        Error::Unavailable(component) => return Failure::Unavailable(component),
        Error::Busy | Error::Cancelled => return Failure::Other(error.to_string().into()),
        Error::Unsupported(why) => refusal(why),
        Error::Budget {
            payload,
            requested,
            limit,
        } => over(payload, requested, limit).into(),
        Error::Invalid => "Invalid or incomplete MP4.".into(),
        Error::Output { stage, .. } => decode_failure(stage),
        Error::Decode(code) => decode_failure(&format!("error {code}")),
        Error::Worker => decode_failure(&error.to_string()),
        Error::Allocation => error.to_string().into(),
    })
}

/// Only the reason: the button beside it says what to do.
fn refusal(why: Refusal) -> SharedString {
    match why {
        Refusal::Container => "Only MP4 video can be played here.",
        Refusal::Fragmented => "Fragmented MP4 video can’t be played here.",
        Refusal::Codec(Some(name)) => {
            return format!("{name} video can’t be played here.").into();
        }
        Refusal::Codec(None) => "This video’s codec can’t be played here.",
        Refusal::Size(width, height) => {
            return format!("This video is {width}×{height}. The limit is 1920×1080.").into();
        }
        Refusal::Color => "Only video with 8-bit 4:2:0 color can be played here.",
        Refusal::Interlaced => "Interlaced video can’t be played here.",
        Refusal::Changes => "Video that changes its format midway can’t be played here.",
        Refusal::NoStart => "This video has no keyframe to start from.",
        Refusal::Cuts => "This video’s edits can’t be played here.",
        Refusal::NoPicture => "This file has no picture.",
        Refusal::Tracks => "Video with extra or disabled tracks can’t be played here.",
        Refusal::Sound => "Only video with mono 48 kHz AAC-LC sound can be played here.",
        Refusal::SoundTiming => "This video’s sound timing can’t be played here.",
        Refusal::Layout => "This MP4’s layout can’t be played here.",
    }
    .into()
}

fn over(payload: Payload, requested: usize, limit: usize) -> String {
    const MIB: usize = 1 << 20;
    // Both in blocks of so many samples.
    let lasts = |samples: usize| {
        let seconds = (requested * samples).div_ceil(48_000);
        let limit = limit * samples / 48_000;
        format!("This video lasts {seconds} seconds. The limit is {limit}.")
    };
    match payload {
        Payload::Input => format!("Video exceeds the {} MiB file limit.", limit / MIB),
        Payload::Pictures => {
            format!("This video has {requested} pictures. The limit is {limit}.")
        }
        Payload::SoundPackets => lasts(1024),
        Payload::Length => lasts(1),
        Payload::Decoded => format!(
            "This video needs {} MiB of memory. The limit is {}.",
            requested.div_ceil(MIB),
            limit / MIB
        ),
    }
}

fn button(id: &'static str, label: &'static str, icon: Lucide) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .accessibility_label(label)
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if matches!(self.state, State::Opening(_) | State::Showing(_)) && !self.connected(cx) {
            self.fail(
                Failure::Other("The session’s connection changed.".into()),
                cx,
            );
        }
        let machine = self.source.place.machine.as_str();
        let name = SharedString::from(format!("{} · {machine}", self.path));
        let close = button("video-close", "Close", Lucide::Close).on_click(cx.listener(
            |this, _, _, cx| {
                this.retire(cx);
                this.resize(cx);
            },
        ));
        let stack = v_flex().w_full().gap(space::PART).my_1();
        let body = match &mut self.state {
            State::Ready => {
                return stack
                    .child(
                        h_flex().w_full().child(
                            button("video-play", "Play", Lucide::Play)
                                .disabled(!self.connected(cx))
                                .max_w_full()
                                .label(format!(
                                    "Play {}",
                                    self.path.rsplit('/').next().unwrap_or_default()
                                ))
                                .accessibility_label(format!("Play {name}"))
                                .tooltip(name)
                                .on_click(cx.listener(|this, _, w, cx| this.open(w, cx))),
                        ),
                    )
                    .into_any_element()
            }
            State::Opening(_) => h_flex()
                .gap(space::SIBLING)
                .child(Spinner::new().small())
                .child(close)
                .into_any_element(),
            State::Failed(reason) => {
                let (id, why) = reason.description();
                let elsewhere = reason.leaves_the_file().then(|| {
                    let links = self.source.links.clone();
                    let (label, act) = link_menu::open_video(links.read(cx), &self.path);
                    Button::new("video-open")
                        .outline()
                        .small()
                        .icon(Icon::new(Lucide::ExternalLink))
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
                    .child(close)
                    .into_any_element()
            }
            State::Showing(player) => match player.draw(close, self.generation, w, cx) {
                Ok(body) => div()
                    .w_full()
                    .child(body)
                    .on_prepaint(cx.processor(Self::pause_unseen))
                    .into_any_element(),
                Err(why) => {
                    self.fail(why, cx);
                    div().into_any_element()
                }
            },
        };
        stack
            .items_center()
            .child(v_flex().w_full().max_w(rems(24.)).child(body))
            .into_any_element()
    }
}
