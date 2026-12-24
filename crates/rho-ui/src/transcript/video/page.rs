//! Reads a clip for the browser to play ([`crate::web::video`]), and draws
//! each picture it shows.

use super::{
    bar::{Now, Stage},
    Command, Failure, File, State, Viewer,
};
use crate::{
    path_links,
    web::video::{Parts, Refused, Video},
};
use futures::{channel::mpsc, StreamExt as _};
use gpui_kit::component::ElementExt as _;
use gpui_kit::{
    div, img, App, BackgroundExecutor, Bounds, Context, IntoElement as _, ParentElement as _,
    Pixels, RenderImage, SharedString, Size, Styled as _, StyledImage as _, Task, Window,
};
use std::sync::Arc;

/// The largest file played, in bytes, all of which the browser holds.
const LIMIT: u64 = 48 << 20;

type Changes = mpsc::Receiver<()>;

/// Takes the page's one video, within the click on Play.
pub(super) fn claim() -> Result<(Video, Changes), Failure> {
    Video::new().map_err(refused)
}

/// Reads `file`, and has the browser start it. Dropping this stops both.
pub(super) async fn load(
    (mut video, changes): (Video, Changes),
    file: File,
    _: &BackgroundExecutor,
) -> Result<(Video, Changes), Failure> {
    video.open(read(file).await?).await.map_err(refused)?;
    Ok((video, changes))
}

async fn read(file: File) -> Result<Parts, Failure> {
    let unread = |_| Failure::Other("Couldn’t read this file on the session’s machine.".into());
    let host = file
        .host
        .map_err(|why| Failure::Other(why.to_string().into()))?;
    let path = path_links::absolute(&file.folder, &file.path);
    let Some(mut file) = host.read_whole(&path).await.map_err(unread)? else {
        return Err(Failure::Missing);
    };
    let parts = Parts::default();
    let mut read = file.size();
    if read <= LIMIT {
        read = 0;
        while let Some(piece) = file.next().await.map_err(unread)? {
            read += u64::try_from(piece.len()).unwrap_or(u64::MAX);
            // It grew since it opened.
            if read > LIMIT {
                break;
            }
            parts.push(&piece).map_err(refused)?;
        }
    }
    if read > LIMIT {
        return Err(Failure::Other(
            format!("Video exceeds the {} MiB file limit.", LIMIT >> 20).into(),
        ));
    }
    Ok(parts)
}

fn refused(why: Refused) -> Failure {
    let text = |text: &'static str| SharedString::from(text);
    match why {
        Refused::Busy => Failure::Other(text("another clip is still in use")),
        Refused::NoRoom => Failure::Other(text("The browser has no room for this video.")),
        Refused::Format => Failure::Unavailable(text("This browser can’t play this video.")),
    }
}

pub(super) struct Player {
    video: Video,
    image: Option<Arc<RenderImage>>,
    /// The next frame takes a new picture.
    waiting: bool,
    /// Where the picture goes, once that is laid out.
    area: Size<Pixels>,
    _changes: Task<()>,
}

impl Player {
    #[expect(clippy::unnecessary_wraps, reason = "the desktop's may fail")]
    pub(super) fn new(
        (video, mut changes): (Video, Changes),
        w: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<Self, Failure> {
        // In a turn of their own: the browser may tell while GPUI is busy.
        let changes = cx.spawn_in(w, async move |view, cx| {
            while changes.next().await.is_some() {
                let _ = view.update_in(cx, |view, w, cx| {
                    if let State::Showing(player, _) = &mut view.state {
                        player.changed(w, cx);
                    }
                });
            }
        });
        Ok(Self {
            video,
            image: None,
            waiting: false,
            area: Size::default(),
            _changes: changes,
        })
    }

    pub(super) fn close(self, cx: &mut App) {
        if let Some(image) = self.image {
            cx.drop_image(image, None);
        }
    }

    /// Pauses it if it plays; whether it did.
    pub(super) fn pause(&self) -> bool {
        let plays = !self.video.paused();
        if plays {
            self.video.pause();
        }
        plays
    }

    /// How long the clip is, in milliseconds.
    pub(super) fn length(&self) -> f32 {
        self.video.length()
    }

    pub(super) fn control(&mut self, command: Command) {
        match command {
            Command::Pause => self.video.pause(),
            // From its end, the browser starts over by itself.
            Command::Resume | Command::Replay => self.video.play(),
            Command::Seek(at) => self.video.seek(at),
        }
    }

    /// Has the next frame show where the video stands by then. A page behind
    /// another tab draws none, while the sound goes on.
    fn changed(&mut self, w: &mut Window, cx: &mut Context<'_, Viewer>) {
        if std::mem::replace(&mut self.waiting, true) {
            return;
        }
        cx.on_next_frame(w, |view, w, cx| {
            if let State::Showing(player, _) = &mut view.state {
                player.waiting = false;
                player.update_picture(w);
                cx.notify();
            }
        });
    }

    fn update_picture(&mut self, w: &mut Window) {
        // Asked for first, so none after the one drawn goes unnoticed.
        let _ = self.video.next();
        let Some(new) = self.video.picture(self.area, w.scale_factor()) else {
            return;
        };
        if let Some(old) = self.image.replace(new) {
            let _ = w.drop_image(old);
        }
    }

    /// Draws the picture for now, and says where the clip stands.
    pub(super) fn show(
        &mut self,
        _generation: u64,
        _: &Window,
        cx: &mut Context<'_, Viewer>,
    ) -> Result<Now, Failure> {
        if self.video.failed() {
            return Err(Failure::Refused(
                "The browser couldn’t play the rest of this video.".into(),
            ));
        }
        let stage = if self.video.ended() {
            Stage::Ended
        } else if self.video.paused() {
            Stage::Paused
        } else {
            Stage::Playing
        };
        let picture = div()
            .size_full()
            .children(self.image.clone().map(|image| {
                img(image)
                    .size_full()
                    .object_fit(gpui_kit::ObjectFit::Contain)
            }))
            .on_prepaint(
                cx.processor(|view: &mut Viewer, bounds: Bounds<Pixels>, w, cx| {
                    let State::Showing(player, _) = &mut view.state else {
                        return;
                    };
                    if player.area != bounds.size {
                        player.area = bounds.size;
                        player.changed(w, cx);
                    }
                }),
            );
        let (width, height) = self.video.dimensions();
        Ok(Now {
            stage,
            at: self.video.at(),
            length: self.length(),
            picture: picture.into_any_element(),
            ratio: ratio(width, height),
        })
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a picture's sides are far below 2^24"
)]
fn ratio(width: u32, height: u32) -> f32 {
    width as f32 / height as f32
}
