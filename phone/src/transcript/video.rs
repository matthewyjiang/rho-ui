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
    design::{BODY, ink, quiet},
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
            || open.detached.get()
        {
            active.set(None);
        }
    });
    provide_context(Player { open, active });
}

pub(super) fn reply(markdown: String, view: fn(String) -> TextViewElement) -> AnyElement {
    // NSH reparses from the start for plugins. Leave ordinary streams incremental.
    if markdown.contains("```video") && use_context::<Player>().is_some() {
        return dynamic(move || {
            provide_context(MarkdownPlugins::new().with(Fence));
            super::answer(view(markdown.clone()))
        });
    }
    super::answer(view(markdown)).into_element()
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
        let label = format!("Play {}", path.rsplit('/').next()?);
        let raw = node.text.clone();
        let player = use_context::<Player>()?;
        Some(dynamic(move || offer(player, raw.clone(), label.clone())))
    }
}

fn action(label: String, press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .min_h(px(44.))
        .accessibility_label(label.clone())
        .on_press(press)
        .child(text(label).truncate().text_size(BODY).text_color(ink))
}

fn offer(player: Player, raw: String, label: String) -> impl IntoElement {
    let id = Owner::current();
    let active = player.active;
    when(
        move || active.get() == Some(id),
        move || {
            let state = signal_with(None, SignalEquals::Never);
            let file = raw.clone();
            let raw = raw.clone();
            spawn(async move {
                state.set(Some(fetch(player.open, file).await));
            });
            dynamic(move || {
                state.with(|result| {
                    let close = move || active.set(None);
                    match result {
                        None => action("Cancel".into(), close).into_element(),
                        Some(Err(reason)) => {
                            provide_context(MarkdownPlugins::new());
                            view()
                                .child(super::answer(super::markdown_view(raw.clone())))
                                .child(text(*reason).text_color(quiet))
                                .child(action("Close".into(), close))
                                .into_element()
                        }
                        Some(Ok(file)) => view()
                            .child(
                                video(file.path().to_string_lossy().into_owned())
                                    .controls(true)
                                    .w_full()
                                    .aspect_ratio(16. / 9.)
                                    .on_error(move |_: &str| {
                                        state.set(Some(Err("Couldn’t play video.")))
                                    }),
                            )
                            .child(action("Close video".into(), close))
                            .into_element(),
                    }
                })
            })
        },
    )
    .otherwise(move || action(label.clone(), move || active.set(Some(id))))
}

async fn fetch(open: Open, raw: String) -> Result<NamedTempFile, &'static str> {
    let (machine, session) = open.target.get_untracked();
    let client = open.client.get_untracked();
    let limit = u64::try_from(rho_ui_mp4::INPUT_LIMIT).expect("48 MiB fits u64");
    let bytes = match client.video(&machine, &session, &raw, limit).await? {
        HostFile::Gone => return Err("Video not found."),
        HostFile::TooLarge => return Err("Video exceeds 48 MiB."),
        HostFile::Bytes(bytes) => bytes,
    };
    let unavailable = "Can’t store video.";
    let root = directory().ok_or(unavailable)?;
    // The writer can outlive the task awaiting it. Let a replacement wait
    // for the old write to stop, and observe cancellation between writes.
    static WRITER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = WRITER.acquire().await.expect("never closed");
    let (send, receive) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let result = if rho_ui_mp4::accepts(&bytes) {
            store(&root, &bytes, || send.is_closed()).map_err(|_| unavailable)
        } else {
            Err("Unsupported video. Use H.264 MP4 up to 30 seconds.")
        };
        let _ = send.send(result);
    });
    receive.await.map_err(|_| unavailable)?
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
    use rho_mobile_core::FakeMachine;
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
        fs::write(root.join("clip.mp4"), CLIP).unwrap();
        fs::write(root.join("other.mp4"), b"#EXTM3U\n").unwrap();
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close video")?;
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
        app.wait_for("label:Copy code")?;
        assert!(!playing.exists());
        app.wait_for("label:Play clip.mp4")?;
        app.press("label:Close")?;
        app.wait_for("label:Play other.mp4")?;
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close video")?;
        app.press("label:Close video")?;
        app.wait_for("label:Play clip.mp4")?;
        assert_eq!(clips.read_dir().unwrap().count(), 0);
        app.press("label:Play clip.mp4")?;
        app.wait_for("label:Close video")?;
        app.press("label:Back")?;
        app.wait_for("label:Clips")?;
        assert_eq!(clips.read_dir().unwrap().count(), 0);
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
