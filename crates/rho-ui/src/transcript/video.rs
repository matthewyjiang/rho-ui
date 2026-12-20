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
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Entity, EntityId, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use rho_ui_core::HostFile;
use rho_ui_media::{reserve, Error, INPUT_LIMIT};

use crate::{
    design::space,
    folders::{self, NoHost, ReadError},
    machines::Place,
    pictures::{PictureRead, Pictures},
    workspaces::Workspaces,
};
use player::Player;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding {
    epoch: Option<u64>,
    visit: u64,
}

#[derive(Clone)]
pub(super) struct Source {
    place: Place,
    workspaces: Entity<Workspaces>,
    binding: Entity<Binding>,
}

impl Source {
    pub(super) fn new(place: &Place, workspaces: &Entity<Workspaces>, cx: &mut App) -> Self {
        Self {
            place: place.clone(),
            workspaces: workspaces.clone(),
            binding: cx.new(|cx| Binding {
                epoch: workspaces.read(cx).epoch(&place.machine),
                visit: 0,
            }),
        }
    }

    pub(super) fn block(
        &self,
        entry: usize,
        text: &Entity<TextViewState>,
        pictures: &Entity<Pictures>,
    ) -> Block {
        Block {
            source: self.clone(),
            entry,
            text: text.entity_id(),
            pictures: pictures.clone(),
        }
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

pub(super) struct Block {
    source: Source,
    entry: usize,
    text: EntityId,
    pictures: Entity<Pictures>,
}

impl MarkdownPlugin for Block {
    fn name(&self) -> &'static str {
        "video"
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Code(code) = node else {
            return None;
        };
        let start = &code.position.as_ref()?.start;
        if code.lang.as_deref() != Some("video") || start.column != 1 {
            return None;
        }
        let raw = cx.node_source(node)?;
        let path = video_path(raw)?;
        Some(
            MarkdownNode::new(
                self.name(),
                (start.line, SharedString::from(path.to_owned())),
            )
            .text(path.to_owned())
            .markdown(raw.to_owned())
            .accessibility_label(path.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some((line, path)) = node.data::<(usize, SharedString)>() else {
            return div().into_any_element();
        };
        // Linking a path higher up (or using Find) changes byte offsets but not lines.
        // Kit retains this entity only while this exact block is drawn. A new
        // transcript or a replaced text part has a different text entity.
        let binding = *self.source.binding.read(cx);
        let key = SharedString::from(format!(
            "video-{}-{}-{}-{line}-{path}",
            self.text, self.entry, binding.visit
        ));
        w.use_keyed_state(key, cx, |_, cx| {
            let subscription = cx.observe(&self.source.binding, |view: &mut Viewer, _, cx| {
                if matches!(view.state, State::Opening(_) | State::Showing(_)) {
                    view.valid(view.generation, cx);
                }
            });
            cx.on_release(|view: &mut Viewer, cx| view.retire(cx))
                .detach();
            Viewer {
                source: self.source.clone(),
                entry: self.entry,
                pictures: self.pictures.clone(),
                path: path.clone(),
                binding,
                state: State::Ready,
                _binding: subscription,
                generation: 0,
            }
        })
        .into_any_element()
    }
}

/// A literal, portable relative spelling. Don't unescape it or let a Windows
/// device name, stream or drive acquire meaning on the session's machine.
fn video_path(raw: &str) -> Option<&str> {
    let mut lines = raw.lines();
    let (Some("```video"), Some(path), Some("```"), None) =
        (lines.next(), lines.next(), lines.next(), lines.next())
    else {
        return None;
    };
    if !std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return None;
    }
    for part in path.split('/') {
        if part.is_empty()
            || part.trim() != part
            || part.ends_with('.')
            || !part
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
        {
            return None;
        }
        let stem = part.split('.').next()?.trim_end().to_ascii_uppercase();
        if matches!(stem.as_str(), "NUL" | "CON" | "PRN" | "AUX")
            || stem
                .strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT"))
                .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        {
            return None;
        }
    }
    Some(path)
}

enum State {
    Ready,
    Opening(oneshot::Sender<()>),
    Showing(Player),
    Failed(Failure),
}

enum Failure {
    Missing,
    Unavailable,
    Other(SharedString),
}

impl Failure {
    fn description(&self) -> (&'static str, SharedString) {
        match self {
            Self::Missing => ("video-missing", "File not found.".into()),
            Self::Unavailable => (
                "video-unavailable",
                "Video playback is unavailable on this system.".into(),
            ),
            Self::Other(why) => ("video-failure", why.clone()),
        }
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
                        return Err(Failure::Other(
                            format!("Video exceeds the {} MiB file limit.", INPUT_LIMIT >> 20)
                                .into(),
                        ))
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

fn message(error: Error) -> Failure {
    Failure::Other(match error {
        Error::Unavailable(_) => return Failure::Unavailable,
        Error::Unsupported => "This video format isn’t supported.".into(),
        Error::Invalid => "Invalid or incomplete MP4.".into(),
        Error::Worker | Error::Output { .. } | Error::Decode(_) => {
            "Couldn’t decode this video.".into()
        }
        Error::Allocation | Error::Budget { .. } | Error::Busy | Error::Cancelled => {
            error.to_string().into()
        }
    })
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
                h_flex()
                    .id("video-error")
                    .aria_label(why.clone())
                    .test_support()
                    .w_full()
                    .gap(space::SIBLING)
                    .child(
                        v_flex().flex_1().min_w_0().text_sm().child(name).child(
                            div()
                                .id(id)
                                .test_support()
                                .text_color(cx.theme().muted_foreground)
                                .child(why),
                        ),
                    )
                    .child(close)
                    .into_any_element()
            }
            State::Showing(player) => match player.draw(close, self.generation, w, cx) {
                Ok(body) => body,
                Err(why) => {
                    self.fail(Failure::Other(why), cx);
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

#[cfg(test)]
mod tests {
    use super::video_path;

    #[test]
    fn only_literal_relative_mp4_names() {
        let block = |path: &str| format!("```video\n{path}\n```");
        let path = "demos/試作 1.MP4";
        assert_eq!(video_path(&block(path)), Some(path));
        for bad in [
            "/tmp/a.mp4",
            "~/a.mp4",
            "a/./b.mp4",
            "../a.mp4",
            "a//b.mp4",
            "c:a.mp4",
            "a\\b.mp4",
            "x.mp4:s.mp4",
            "a./b.mp4",
            "NUL.mp4",
            "Com¹.txt/a.mp4",
            "file:///a.mp4",
            "https://site/a.mp4",
            "a?x.mp4",
            "a#x.mp4",
            "a%2fb.mp4",
            "a\u{202e}.mp4",
            "a\nb.mp4",
            "a.mov",
        ] {
            assert_eq!(video_path(&block(bad)), None, "{bad}");
        }
    }
}
