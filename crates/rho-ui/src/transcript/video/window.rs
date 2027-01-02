//! A video over the window, where a picture opens too ([`crate::lightbox`]):
//! it plays at once, and as large as fits.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, spinner::Spinner, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, size, AnyElement, App, AppContext as _, Context, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
};

use super::{bar, After, Room, State, Viewer, Viewers};
use crate::{
    design::space,
    lightbox::{self, CLOSE_ROOM_REMS, PAD_REMS},
};

/// The height of a small button: of its bar, and of the line over it.
const BAR: gpui_kit::Rems = rems(1.5);

impl super::super::Transcript {
    /// Plays the video at `path`, from the session's folder, over the window,
    /// and stops the one that plays in a message: there is one player.
    pub(crate) fn show_video(&self, path: &str, window: &mut Window, cx: &mut App) {
        use gpui_kit::component::WindowExt as _;
        if window.has_active_dialog(cx) {
            return;
        }
        let Viewers(viewers) = self.videos.viewers.read(cx);
        let drawn: Vec<_> = viewers
            .values()
            .filter_map(gpui_kit::WeakEntity::upgrade)
            .collect();
        let mut after = After::Nothing;
        for viewer in drawn {
            viewer.update(cx, |viewer, cx| {
                if matches!(viewer.state, State::Opening(_) | State::Showing(..)) {
                    viewer.retire(cx);
                    viewer.resize(cx);
                    after = After::Stopped;
                }
            });
        }
        let path = SharedString::from(path.to_owned());
        let viewer = cx.new(|cx| Viewer::new(&self.videos, path, Room::Window, cx));
        viewer.update(cx, |viewer, cx| viewer.open(after, window, cx));
        let keyboard = viewer.read(cx).toggle.clone();
        lightbox::hold(viewer, keyboard, window, cx);
    }
}

impl Viewer {
    pub(super) fn in_window(&mut self, w: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let stage = lightbox::stage_size(w, cx);
        let side = self.side(w, cx);
        let name = self.path.rsplit('/').next().unwrap_or_default();
        let name = SharedString::from(name.to_owned());
        let (shown, bar) = match &mut self.state {
            State::Ready => (None, None),
            State::Opening(_) => (Some(Spinner::new().into_any_element()), None),
            State::Failed(_) => {
                let machine = self.source.place.machine.as_str();
                let file = format!("{} · {machine}", self.path);
                let why = self.failure(file.into(), None, cx);
                let why = div().w(bar::SIDE).max_w_full().p(space::GROUP).child(why);
                (Some(why.into_any_element()), None)
            }
            State::Showing(player, track) => match player.show(self.generation, side, w, cx) {
                Ok(now) => {
                    let bar = bar::draw(&now, track, None, &self.toggle, self.generation, w, cx);
                    let width = stage.width.min(stage.height * now.ratio);
                    let frame = size(width, width / now.ratio);
                    let picture = div()
                        .id("video-frame")
                        .test_support()
                        .w(frame.width)
                        .h(frame.height)
                        .child(now.picture);
                    (
                        Some(picture.into_any_element()),
                        Some(bar.into_any_element()),
                    )
                }
                Err(why) => {
                    self.fail(why, cx);
                    (None, None)
                }
            },
        };
        v_flex()
            .id("video-window")
            .test_support()
            .when(self.holds_toggle(w), |view| view.track_focus(&self.toggle))
            .p(rems(PAD_REMS))
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .h(BAR)
                    .pr(rems(CLOSE_ROOM_REMS))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().min_w_0().truncate().child(name)),
            )
            .child(
                h_flex()
                    .justify_center()
                    .w(stage.width)
                    .h(stage.height)
                    .overflow_hidden()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .children(shown),
            )
            // Its room from the start, so the stage doesn't move.
            .child(h_flex().w_full().h(BAR).children(bar))
            .into_any_element()
    }
}
