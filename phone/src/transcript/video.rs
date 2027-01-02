//! A reply can offer a file on its session's machine. Only Play reads it.

use std::{fs, io::Write, path::Path};

use nsh_base::{
    TextViewElement, button,
    text_view::{Block, CustomNode, MarkdownPlugin, MarkdownPlugins, ParseContext, mdast},
};
use nsh_core::prelude::*;
use rho_mobile_core::{HostFile, video_path};
use tempfile::NamedTempFile;

use crate::{
    design::{SIBLING, SMALL, ink, quiet},
    session::Open,
};

#[derive(Clone, Copy)]
struct Player {
    open: Open,
    active: Signal<Option<Owner>>,
}

pub(super) fn install(open: Open) {
    let active = signal(None);
    let current = use_context::<crate::ActiveConversation>();
    let terminal = use_context::<crate::TerminalPage>();
    effect(move || {
        if current.is_some_and(|page| page.0.get() != Some(open))
            || terminal.is_some_and(|page| page.0.get())
            || open.surfaces.page.with(Option::is_some)
            || open.detached()
        {
            active.set(None);
        }
    });
    provide_context(Player { open, active });
}

/// A reply that may still grow: its text view stays, with the blocks that
/// didn't change.
pub(super) fn reply(
    markdown: Memo<String>,
    view: fn(Memo<String>) -> TextViewElement,
) -> AnyElement {
    // NSH reparses from the start for plugins. Leave ordinary streams incremental.
    let plays = use_context::<Player>().is_some();
    let clip = computed(move || plays && markdown.with(|text| text.contains("```video")));
    dynamic(move || {
        if clip.get() {
            provide_context(MarkdownPlugins::new().with(Fence));
        }
        super::answer(view(markdown))
    })
}

struct Fence;

impl MarkdownPlugin for Fence {
    fn name(&self) -> &'static str {
        "video"
    }

    fn block(&self, node: &mdast::Node, cx: &mut ParseContext<'_>) -> Option<Block> {
        let mdast::Node::Code(code) = node else {
            return None;
        };
        if code.lang.as_deref() != Some("video") || code.position.as_ref()?.start.column != 1 {
            return None;
        }
        let raw = cx.node_source(node)?;
        video_path(raw)?;
        Some(Block::Custom(CustomNode::new(self.name()).with_text(raw)))
    }

    fn render(&self, node: &CustomNode) -> Option<AnyElement> {
        let path = video_path(&node.text)?;
        let name = path.rsplit('/').next()?.to_owned();
        let raw = node.text.clone();
        let player = use_context::<Player>()?;
        let Viewport(height) = use_context::<Viewport>()?;
        if let Some(Bubble(wide)) = use_context::<Bubble>() {
            wide.set(true);
        }
        Some(dynamic(move || {
            offer(player, height, raw.clone(), name.clone())
        }))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Viewport(pub Signal<Points>);
#[derive(Clone, Copy)]
pub(crate) struct Bubble(pub Signal<bool>);

enum Action {
    Play,
    Cancel,
    Close,
}

fn row(name: &str, action: Action, press: impl Fn() + 'static) -> impl IntoElement {
    let (verb, icon) = match action {
        Action::Play => ("Play", asset!("rows/circle-play.svg")),
        Action::Cancel => ("Cancel", asset!("rows/hourglass.svg")),
        Action::Close => ("Close", asset!("icons/circle-x.svg")),
    };
    let bubble = use_context::<Bubble>().is_some();
    let (stem, extension) = name.split_at(name.rfind('.').expect("validated MP4"));
    button()
        .w_full()
        .min_h(px(48.))
        .justify_center()
        .px(px(10.))
        .py(px(6.))
        .when(!matches!(action, Action::Close), |v| v.rounded(px(12.)))
        .bg(move || {
            if bubble {
                nsh_base::theme().background
            } else {
                super::code_fill()
            }
        })
        .accessibility_label(format!("{verb} {name}"))
        .on_press(press)
        .child(
            view()
                .flex_row()
                .items_center()
                .w_full()
                .child(
                    image(icon)
                        .size(px(20.))
                        .mr(SIBLING)
                        .flex_shrink_0()
                        .tint_color(ink),
                )
                .child(
                    text(stem.to_owned())
                        .min_w(px(0.))
                        .flex_shrink_1()
                        .truncate()
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(ink),
                )
                .child(
                    text(extension.to_owned())
                        .flex_shrink_0()
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(ink),
                ),
        )
}

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    Retry(&'static str),
    Refused(&'static str),
}

/// The clip at `path` from the session's folder, on a page of its own, where
/// it plays at once.
pub(crate) fn alone(open: Open, path: &str, height: Signal<Points>) -> impl IntoElement {
    install(open);
    let player = use_context::<Player>().expect("just installed");
    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
    let raw = format!("```video\n{path}\n```");
    dynamic(move || {
        player.active.set(Some(Owner::current()));
        offer(player, height, raw.clone(), name.clone())
    })
}

fn offer(player: Player, height: Signal<Points>, raw: String, name: String) -> impl IntoElement {
    let id = Owner::current();
    let active = player.active;
    let failure = signal(None);
    let fail = move |error| {
        failure.set(Some(error));
        active.set(None);
    };
    let source = raw.clone();
    let clip = name.clone();
    when(
        move || active.get() == Some(id),
        move || {
            let state = signal_with(None, SignalEquals::Never);
            let file = source.clone();
            let name = clip.clone();
            spawn(async move {
                match fetch(player.open, file).await {
                    Err(error) => fail(error),
                    Ok(file) => state.set(Some(file)),
                }
            });
            dynamic(move || {
                state.with(|result| {
                    let close = move || active.set(None);
                    match result {
                        None => row(&name, Action::Cancel, close).into_element(),
                        Some(clip) => view()
                            .rounded(px(12.))
                            .overflow_hidden()
                            .child(row(&name, Action::Close, close))
                            .child(
                                video(clip.file.path().to_string_lossy().into_owned())
                                    .controls(true)
                                    .w_full()
                                    .min_w(relative(1.))
                                    .aspect_ratio(clip.aspect)
                                    .max_h(move || height.get())
                                    .on_error(move |_: &str| {
                                        fail(Failure::Refused("Couldn’t play video."))
                                    }),
                            )
                            .into_element(),
                    }
                })
            })
        },
    )
    .otherwise(move || {
        let play = move || {
            failure.set(None);
            active.set(Some(id));
        };
        match failure.get() {
            Some(Failure::Refused(reason)) => {
                provide_context(MarkdownPlugins::new());
                view()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .child(
                                button()
                                    .accessibility_label(format!("Play {name}"))
                                    .size(px(44.))
                                    .items_center()
                                    .justify_center()
                                    .on_press(play)
                                    .child(
                                        image(asset!("rows/circle-play.svg"))
                                            .size(px(20.))
                                            .tint_color(ink),
                                    ),
                            )
                            .child(view().flex_1().min_w(px(0.)).child(super::answer(
                                super::markdown_view(super::still(raw.clone())),
                            ))),
                    )
                    .child(text(reason).text_color(quiet))
            }
            Some(Failure::Retry(reason)) => view()
                .child(row(&name, Action::Play, play))
                .child(text(reason).text_color(quiet)),
            None => view().child(row(&name, Action::Play, play)),
        }
    })
}

struct Clip {
    file: NamedTempFile,
    aspect: f32,
}

async fn fetch(open: Open, raw: String) -> Result<Clip, Failure> {
    let (machine, session) = open.target.get_untracked();
    let client = open.client.get_untracked();
    let limit = u64::try_from(rho_ui_mp4::INPUT_LIMIT).expect("48 MiB fits u64");
    let bytes = match client
        .video(&machine, &session, &raw, limit)
        .await
        .map_err(Failure::Retry)?
    {
        HostFile::Gone => return Err(Failure::Retry("Video not found.")),
        HostFile::TooLarge => return Err(Failure::Refused("Video exceeds 48 MiB.")),
        HostFile::Bytes(bytes) => bytes,
    };
    let unavailable = || Failure::Retry("Can’t store video.");
    let root = directory().ok_or_else(unavailable)?;
    // The writer can outlive the task awaiting it. Let a replacement wait
    // for the old write to stop, and observe cancellation between writes.
    static WRITER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = WRITER.acquire().await.expect("never closed");
    let (send, receive) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let result = if let Some(video) = rho_ui_mp4::admit(&bytes) {
            store(&root, &bytes, || send.is_closed())
                .map(|file| Clip {
                    file,
                    aspect: video.aspect.unwrap_or(16. / 9.),
                })
                .map_err(|_| unavailable())
        } else {
            Err(Failure::Refused(
                "Unsupported video. Use H.264 MP4 up to 30 seconds.",
            ))
        };
        let _ = send.send(result);
    });
    receive.await.map_err(|_| unavailable())?
}

fn store(
    root: &Path,
    bytes: &[u8],
    cancelled: impl Fn() -> bool,
) -> std::io::Result<NamedTempFile> {
    if cancelled() {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    fs::create_dir_all(root)?;
    let mut file = tempfile::Builder::new()
        .prefix("clip-")
        .suffix(".mp4")
        .tempfile_in(root)?;
    file.as_file().try_lock()?;
    for chunk in bytes.chunks(1024 * 1024) {
        if cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        file.write_all(chunk)?;
    }
    Ok(file)
}

fn directory() -> Option<std::path::PathBuf> {
    Some(nsh_core::cache_dir()?.join("reply-videos"))
}

pub(crate) fn sweep() {
    if let Some(root) = directory() {
        spawn(async move {
            let _ = tokio::task::spawn_blocking(move || clear(&root)).await;
        });
    }
}

fn clear(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("clip-")
            && entry.path().extension().is_some_and(|ext| ext == "mp4")
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && let Ok(file) = fs::File::open(entry.path())
            && file.try_lock().is_ok()
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rho_mobile_core::{Answers, FakeMachine};
    const CLIP: &[u8] = include_bytes!("../../../crates/rho-ui-media/tests/bars.mp4");

    #[test]
    fn only_top_level_literal_complete_fences_replace_code() {
        use nsh_base::text_view::Parser;
        let plain = Parser::new();
        let replies = Parser::new().plugin(Fence);
        let valid = "```video\na.mp4\n```";
        assert!(matches!(
            replies.markdown(valid).blocks.as_slice(),
            [Block::Custom(_)]
        ));
        for source in [
            "```video\na.mp4",
            "```video\na.mp4\nnotes\n```",
            "```video\n../a.mp4\n```",
            "```video demo\na.mp4\n```",
            " ```video\na.mp4\n```",
            "> ```video\n> a.mp4\n> ```",
            "````text\n```video\na.mp4\n```\n````",
            "```rust\nlet x = 42;\n```",
        ] {
            assert_eq!(
                replies.markdown(source).blocks,
                plain.markdown(source).blocks,
                "{source}"
            );
        }
    }

    #[test]
    fn only_a_tap_reads_the_current_session_file() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_pictures_session("atlas", "Clips");
        desk.deliver_message(
            "atlas",
            rho_mobile_core::Origin::Other,
            "```video\nincoming.mp4\n```",
            "```video\nclip.mp4\n```\n\n```video\nother.mp4\n```",
        );
        let root = std::path::PathBuf::from(desk.cwd("atlas").unwrap());
        let cache = tempfile::tempdir().unwrap();
        let mut config = crate::tests::phone_config(&desk, None);
        config.cache.location = nsh_engine::CacheLocation::Dir(cache.path().into());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("label:Clips")?;
        app.press("label:Clips")?;
        app.wait_for("label:Play clip.mp4")?;
        app.wait_for("text:incoming.mp4")?;
        assert!(!app.screen().matches("label:Play incoming.mp4")?);
        app.press("label:Play clip.mp4")?;
        app.wait_for("text:Video not found.")?;
        app.wait_for("label:Play clip.mp4")?;
        fs::write(root.join("clip.mp4"), CLIP).unwrap();
        fs::write(root.join("other.mp4"), b"#EXTM3U\n").unwrap();
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close clip.mp4")?;
        let clips = cache
            .path()
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("reply-videos");
        let playing = clips.read_dir().unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::read(&playing).unwrap(), CLIP);
        app.press("label:Play other.mp4")?;
        app.wait_for("text:Unsupported video. Use H.264 MP4 up to 30 seconds.")?;
        app.wait_for("text:other.mp4")?;
        app.wait_for("label:Copy code")?;
        assert!(!playing.exists());
        app.wait_for("label:Play clip.mp4")?;
        fs::write(root.join("other.mp4"), CLIP).unwrap();
        app.press("label:Play other.mp4")?;
        app.wait_for("label:Close other.mp4")?;
        assert!(!app.screen().matches("text:other.mp4")?);
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close clip.mp4")?;
        app.press("label:Close clip.mp4")?;
        app.wait_for("label:Play clip.mp4")?;
        assert_eq!(clips.read_dir().unwrap().count(), 0);
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close clip.mp4")?;
        app.press("label:Back")?;
        app.wait_for("label:Clips")?;
        assert_eq!(clips.read_dir().unwrap().count(), 0);
        Ok(())
    }

    /// A read cancelled by hand must not stop the clip played after it.
    #[test]
    fn a_cancelled_read_leaves_the_next_clip_playing() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_pictures_session("atlas", "Clips");
        desk.deliver_message(
            "atlas",
            rho_mobile_core::Origin::Other,
            "Clips?",
            "```video\nmissing.mp4\n```\n\n```video\nclip.mp4\n```",
        );
        let root = std::path::PathBuf::from(desk.cwd("atlas").unwrap());
        fs::write(root.join("clip.mp4"), CLIP).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let mut config = crate::tests::phone_config(&desk, None);
        config.cache.location = nsh_engine::CacheLocation::Dir(cache.path().into());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("label:Clips")?;
        app.press("label:Clips")?;
        app.wait_for("label:Play missing.mp4")?;
        desk.hold(Answers::FileReads);
        app.press("label:Play missing.mp4")?;
        crate::tests::wait_for_request(&mut app, &desk, Answers::FileReads);
        app.press("label:Cancel missing.mp4")?;
        app.wait_for("label:Play missing.mp4")?;
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Cancel clip.mp4")?;
        desk.release(Answers::FileReads);
        app.wait_for("label:Close clip.mp4")?;
        assert!(!app.screen().matches("text:Video not found.")?);
        Ok(())
    }

    #[test]
    fn cleanup_spares_open_clips_and_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        assert!(
            store(root.path(), CLIP, || root
                .path()
                .read_dir()
                .unwrap()
                .next()
                .is_some())
            .is_err()
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
        let file = store(root.path(), CLIP, || false).unwrap();
        let live = file.path().to_owned();
        let leftover = root.path().join("clip-old.mp4");
        let other = root.path().join("other.mp4");
        fs::write(&leftover, CLIP).unwrap();
        fs::write(&other, CLIP).unwrap();
        clear(root.path());
        assert!(live.exists() && other.exists() && !leftover.exists());
        drop(file);
        assert!(!live.exists());
    }
}
