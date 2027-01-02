//! A picture, or a drawing such as a diagram ([`drawing`]), at full size in
//! a dialog over the window, its caption under it. It opens fitted to the
//! dialog, never larger than its full size: a picture's own pixels, or the
//! size a drawing is made at.
//! The buttons, the mouse wheel, a pinch, a double click, and the keys
//! `+`, `-`, `0` (fit) and `1` (full size) zoom it, around the pointer
//! where there is one; a trackpad's scroll and a drag move it. A button
//! and the copy key copy it.

pub(crate) mod drawing;

use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    input::Copy,
    v_flex, ActiveTheme as _, Icon, Sizable as _, ThemeStyled as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, img, point, px, size, AnyElement, App, AppContext as _, Bounds, Context,
    ElementId, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement as _, PinchEvent, Pixels,
    Point, Render, RenderOnce, ScrollDelta, ScrollEvent, SharedString, Size, Styled as _,
    StyledImage as _, Task, Window,
};

use self::drawing::{Drawing, Sharp};
use crate::attachments::ImagePreview;
use crate::copy_image::{self, CopyImage};
use crate::decoded::{self, Shape};
use crate::design::{space, TOOL};
use crate::download;
use crate::held_menu::HeldMenuExt as _;
use crate::keys::{in_page, main_modifier};
use crate::transcript::COPIED_FOR;

/// How much of the window the picture's stage takes: 1080 x 576 px in the
/// default 1200 x 800 window, leaving room for the bar above and the
/// caption below.
const STAGE_SHARE: Size<f32> = Size {
    width: 0.9,
    height: 0.72,
};

/// What the dialog holds besides the stage, in rems, so a short window
/// shrinks the stage rather than the dialog cutting it off: the padding
/// above and below (2), the bar of small buttons (2), the gaps around the
/// stage (1), and a caption of at most two lines of small text (2.5).
const CHROME_REMS: f32 = 7.5;

/// The most a picture zooms in: 16 times its full size, close enough to
/// tell an image's pixels apart.
const MAX_SCALE: f32 = 16.;

/// How much one press of a zoom button or key zooms.
const STEP: f32 = 1.5;

/// How much one notch of a mouse wheel zooms.
const WHEEL_STEP: f32 = 1.2;

/// The dialog's padding, and the room its close button takes at the top
/// right, in rems.
pub(crate) const PAD_REMS: f32 = 1.;
pub(crate) const CLOSE_ROOM_REMS: f32 = 3.;

/// What the lightbox shows.
#[derive(Clone)]
pub(crate) enum Picture {
    Image(ImagePreview),
    Drawing(Drawing),
}

impl From<&ImagePreview> for Picture {
    fn from(image: &ImagePreview) -> Self {
        Self::Image(image.clone())
    }
}

impl From<Drawing> for Picture {
    fn from(drawing: Drawing) -> Self {
        Self::Drawing(drawing)
    }
}

impl Picture {
    /// What it is, such as "PNG image, 1920 × 1080".
    fn label(&self) -> SharedString {
        match self {
            Self::Image(image) => image.label(),
            Self::Drawing(drawing) => drawing.label.clone(),
        }
    }
}

/// Opens `picture` in the lightbox, with `caption` under it. Escape, the
/// close button, or a click outside closes it.
pub(crate) fn open(picture: Picture, caption: SharedString, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| Lightbox::new(picture, caption, window, cx));
    let focus = view.read(cx).focus.clone();
    hold(view, focus, window, cx);
}

/// Opens the dialog the lightbox is in with `view`, which has a stage of
/// [`stage_size`] in a padding of [`PAD_REMS`], and gives `focus` the
/// keyboard.
pub(crate) fn hold<V: Render>(
    view: Entity<V>,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let first = Cell::new(true);
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        // The view takes the keys, once: the dialog's own Escape still
        // reaches the dialog, which holds the view.
        if first.replace(false) {
            focus.focus(window, cx);
        }
        let stage = stage_size(window, cx);
        let pad = window.rem_size() * PAD_REMS;
        let view = view.clone();
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .centered()
            .w(stage.width + pad * 2.)
            .p_0();
        crate::confirm::holding(dialog, move || view.clone())
    });
}

/// The stage's size in `window`: its share of it, no larger than leaves
/// the rest of the dialog room within the margins Kit keeps around one.
pub(crate) fn stage_size(window: &Window, cx: &App) -> Size<Pixels> {
    let viewport = window.viewport_size();
    let margin = cx.theme().spacing_tokens().lg;
    let around =
        size(PAD_REMS * 2., CHROME_REMS).map(|rems| window.rem_size() * rems + margin * 2.);
    size(
        (viewport.width * STAGE_SHARE.width).min(viewport.width - around.width),
        (viewport.height * STAGE_SHARE.height)
            .min(viewport.height - around.height)
            .max(Pixels::ZERO),
    )
}

/// How large the picture shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    /// As large as fits the stage, up to its own size, centered.
    Fit,
    /// This many screen pixels to one of the picture's.
    Scale(f32),
}

/// How far a copy of the picture is.
enum Copying {
    No,
    Underway,
    /// Its button shows so until the task ends.
    Done(#[expect(dead_code, reason = "held to run")] Task<()>),
}

/// The lightbox's view: the picture, how it is zoomed and moved, and the
/// bar and caption around it.
pub(crate) struct Lightbox {
    picture: Picture,
    /// The picture of a drawing at the size it shows.
    sharp: Sharp,
    tiles: Vec<decoded::Tile>,
    _loading: Option<Task<()>>,
    caption: SharedString,
    /// `None` in a browser that can't copy it.
    copy: Option<CopyImage>,
    copying: Copying,
    zoom: Zoom,
    /// The picture's center from the stage's, while zoomed.
    offset: Point<Pixels>,
    /// While a drag moves the picture: where the pointer was.
    drag: Option<Point<Pixels>>,
    /// Where the stage was last laid out, in the window.
    stage: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
}

impl Lightbox {
    fn new(
        picture: Picture,
        caption: SharedString,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            this.sharp.release(cx);
            for tile in this.tiles.drain(..) {
                cx.drop_image(tile.image, None);
            }
        })
        .detach();
        let mut caption = caption;
        let mut loading = None;
        if let Picture::Image(image) = &picture {
            let (w, h) = image.pixels();
            if decoded::reduced(w, h) {
                caption = if caption.is_empty() {
                    "Shown at lower resolution".into()
                } else {
                    format!("Shown at lower resolution · {caption}").into()
                };
            } else if decoded::large(w, h) {
                let tiles = decoded::tiles(image.image(), cx);
                loading = Some(cx.spawn(async move |this, cx| {
                    if let Some(tiles) = tiles.await {
                        let _ = this.update(cx, |this, cx| {
                            this.tiles = tiles;
                            cx.notify();
                        });
                    }
                }));
            }
        }
        Self {
            copy: CopyImage::new(&picture, window, cx),
            copying: Copying::No,
            picture,
            sharp: Sharp::default(),
            tiles: Vec::new(),
            _loading: loading,
            caption,
            zoom: Zoom::Fit,
            offset: Point::default(),
            drag: None,
            stage: Rc::new(Cell::new(Bounds::default())),
            focus: cx.focus_handle(),
        }
    }

    /// The picture's full size: an image's in its own pixels, a drawing's
    /// in the window's.
    fn natural(&self) -> Size<f32> {
        let (width, height) = match &self.picture {
            Picture::Image(image) => image.pixels(),
            Picture::Drawing(drawing) => return drawing.size.map(f32::from),
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "f32 holds every whole number of pixels up to 2^24 exactly"
        )]
        size(width as f32, height as f32)
    }

    /// The scale [`Zoom::Fit`] shows the picture at on a stage of `stage`.
    fn fit_scale(&self, stage: Size<Pixels>) -> f32 {
        let natural = self.natural();
        (f32::from(stage.width) / natural.width)
            .min(f32::from(stage.height) / natural.height)
            .min(1.)
    }

    fn scale(&self, stage: Size<Pixels>) -> f32 {
        match self.zoom {
            Zoom::Fit => self.fit_scale(stage),
            Zoom::Scale(scale) => scale,
        }
    }

    /// Zooms to `scale`, keeping the point under `around`, in the window,
    /// where it is; the stage's center without one. At or under the fit,
    /// the picture fits again.
    fn zoom_to(&mut self, scale: f32, around: Option<Point<Pixels>>, cx: &mut Context<'_, Self>) {
        let stage = self.stage.get();
        // Not laid out yet: there is nothing to zoom.
        if stage.size.width <= Pixels::ZERO || stage.size.height <= Pixels::ZERO {
            return;
        }
        let fit = self.fit_scale(stage.size);
        let before = self.scale(stage.size);
        let scale = scale.min(MAX_SCALE);
        if scale <= fit {
            self.zoom = Zoom::Fit;
            self.offset = Point::default();
        } else {
            let around = around.unwrap_or_else(|| stage.center());
            let center = stage.center() + self.offset;
            let moved = center + (around - center) * (1. - scale / before);
            self.zoom = Zoom::Scale(scale);
            self.offset = self.clamped(moved - stage.center(), scale, stage.size);
        }
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, around: Option<Point<Pixels>>, cx: &mut Context<'_, Self>) {
        let scale = self.scale(self.stage.get().size) * factor;
        self.zoom_to(scale, around, cx);
    }

    /// `offset` kept so the picture covers the stage on any side it is
    /// larger than the stage, and is centered on any side it is smaller.
    #[expect(
        clippy::disallowed_methods,
        reason = "a picture is panned and scaled in its own pixels"
    )]
    fn clamped(&self, offset: Point<Pixels>, scale: f32, stage: Size<Pixels>) -> Point<Pixels> {
        let natural = self.natural();
        let slack = |side: f32, stage: Pixels| px(((side * scale - f32::from(stage)) / 2.).max(0.));
        let (x, y) = (
            slack(natural.width, stage.width),
            slack(natural.height, stage.height),
        );
        point(offset.x.clamp(-x, x), offset.y.clamp(-y, y))
    }

    /// Moves the picture by `delta`, while zoomed.
    fn pan(&mut self, delta: Point<Pixels>, cx: &mut Context<'_, Self>) {
        let Zoom::Scale(scale) = self.zoom else {
            return;
        };
        self.offset = self.clamped(self.offset + delta, scale, self.stage.get().size);
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.stop_propagation();
        match event.delta {
            // A mouse wheel zooms, as in an image viewer, also one that
            // Windows has turn a page at a time.
            ScrollDelta::Lines(steps) | ScrollDelta::Pages(steps) => {
                self.zoom_by(WHEEL_STEP.powf(steps.y), Some(event.position), cx);
            }
            // A trackpad moves the picture, or zooms with a pinch or the
            // platform's zoom modifier held, as in a browser.
            ScrollDelta::Pixels(_) if rho_ui_widgets::zooms(event.modifiers, cx) => {
                let lines = event.delta.pixel_delta(window.line_height()).y / window.line_height();
                self.zoom_by(WHEEL_STEP.powf(lines), Some(event.position), cx);
            }
            ScrollDelta::Pixels(delta) => self.pan(delta, cx),
        }
    }

    fn on_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.zoom_by(1. + event.delta, Some(event.position), cx);
    }

    /// A press starts a drag; a double click switches between the fit and
    /// full size, at the pointer.
    fn on_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        if event.click_count == 2 {
            let full = match self.zoom {
                Zoom::Fit => 1.,
                Zoom::Scale(_) => 0.,
            };
            self.zoom_to(full, Some(event.position), cx);
            return;
        }
        self.drag = Some(event.position);
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(from) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        self.drag = Some(event.position);
        self.pan(event.position - from, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<'_, Self>) {
        let keystroke = &event.keystroke;
        if main_modifier(keystroke.modifiers, cx) || keystroke.modifiers.alt {
            return;
        }
        match keystroke.key.as_str() {
            "+" | "=" => self.zoom_by(STEP, None, cx),
            "-" => self.zoom_by(1. / STEP, None, cx),
            "0" => self.zoom_to(0., None, cx),
            "1" => self.zoom_to(1., None, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(copy) = &self.copy else {
            return;
        };
        if matches!(self.copying, Copying::Underway) {
            return;
        }
        let this = cx.weak_entity();
        copy.copy(window, cx, move |copied, _, cx| {
            // It may have closed meanwhile.
            let _ = this.update(cx, |this, cx| {
                this.copying = if copied.is_ok() {
                    Copying::Done(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(COPIED_FOR).await;
                        let _ = this.update(cx, |this, cx| {
                            this.copying = Copying::No;
                            cx.notify();
                        });
                    }))
                } else {
                    Copying::No
                };
                cx.notify();
            });
        });
        self.copying = Copying::Underway;
    }

    /// The picture on the stage, at its zoom.
    #[expect(
        clippy::disallowed_methods,
        reason = "a picture is panned and scaled in its own pixels"
    )]
    fn picture(
        &mut self,
        stage: Size<Pixels>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let natural = self.natural();
        let scale = self.scale(stage);
        let shown = size(px(natural.width * scale), px(natural.height * scale));
        let origin = point(
            (stage.width - shown.width) / 2. + self.offset.x,
            (stage.height - shown.height) / 2. + self.offset.y,
        );
        let picture = match self.picture.clone() {
            Picture::Image(_) if !self.tiles.is_empty() => div()
                .size_full()
                .children(self.tiles.iter().map(|tile| {
                    let bounds = tile.bounds;
                    img(std::sync::Arc::clone(&tile.image))
                        .absolute()
                        .left(shown.width * bounds.origin.x)
                        .top(shown.height * bounds.origin.y)
                        .w(shown.width * bounds.size.width)
                        .h(shown.height * bounds.size.height)
                        .object_fit(ObjectFit::Fill)
                }))
                .into_any_element(),
            Picture::Image(image) => {
                decoded::playing(&image.image(), Shape::default(), decoded::broken)
                    .into_any_element()
            }
            Picture::Drawing(drawing) => img(self.drawn(&drawing, shown, window, cx))
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element(),
        };
        div()
            .id("lightbox-picture")
            .test_support()
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(shown.width)
            .h(shown.height)
            .child(picture)
    }

    /// The bar above the stage: the picture's size and format, how far it
    /// is zoomed, and the zoom buttons.
    fn bar(&self, stage: Size<Pixels>, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let percent = (self.scale(stage) * 100.).round();
        let button = |id: &'static str, icon: Lucide, label: &'static str| {
            Button::new(id)
                .ghost()
                .with_size(TOOL)
                .icon(Icon::new(icon))
                .accessibility_label(label)
                .tooltip(label)
        };
        h_flex()
            .w_full()
            .gap(space::SIBLING)
            .pr(gpui_kit::rems(CLOSE_ROOM_REMS))
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.picture.label()),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::PART)
                    .child(
                        button("lightbox-zoom-out", Lucide::ZoomOut, "Zoom out").on_click(
                            cx.listener(|this, _, _, cx| this.zoom_by(1. / STEP, None, cx)),
                        ),
                    )
                    .child(
                        div()
                            .id("lightbox-zoom")
                            .test_support()
                            .flex_shrink_0()
                            .w(gpui_kit::rems(3.5))
                            .text_center()
                            .child(format!("{percent}%")),
                    )
                    .child(
                        button("lightbox-zoom-in", Lucide::ZoomIn, "Zoom in")
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_by(STEP, None, cx))),
                    )
                    .child(
                        button("lightbox-fit", Lucide::Scan, "Fit to the window")
                            .on_click(cx.listener(|this, _, _, cx| this.zoom_to(0., None, cx))),
                    ),
            )
            .child(
                Button::new("lightbox-full-size")
                    .ghost()
                    .with_size(TOOL)
                    .flex_shrink_0()
                    .label("1:1")
                    .accessibility_label("Full size")
                    .tooltip("Full size")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_to(1., None, cx))),
            )
            .children(self.copy_button(cx))
            .children(self.download_button(cx))
    }

    /// Copies the picture, as the copy key does.
    fn copy_button(&self, cx: &Context<'_, Self>) -> Option<Button> {
        self.copy.as_ref()?;
        let icon = if matches!(self.copying, Copying::Done(_)) {
            Lucide::Check
        } else {
            Lucide::Copy
        };
        Some(
            Button::new("lightbox-copy")
                .ghost()
                .with_size(TOOL)
                .icon(Icon::new(icon))
                .accessibility_label("Copy")
                .tooltip("Copy")
                .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
        )
    }

    /// Downloads the picture, from a page. A drawing is no file.
    fn download_button(&self, cx: &Context<'_, Self>) -> Option<Button> {
        let Picture::Image(image) = &self.picture else {
            return None;
        };
        let image = image.clone();
        in_page(cx).then(|| {
            Button::new("lightbox-download")
                .ghost()
                .with_size(TOOL)
                .icon(Icon::new(Lucide::Download))
                .accessibility_label("Download")
                .tooltip("Download")
                .on_click(move |_, window, cx| download::picture(&image, window, cx))
        })
    }
}

impl Render for Lightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let stage = stage_size(window, cx);
        let zoomed = matches!(self.zoom, Zoom::Scale(_));
        let laid_out = Rc::clone(&self.stage);
        let theme = cx.theme();
        let backdrop = match &self.picture {
            Picture::Image(_) => theme.muted,
            // What it is drawn to stand on: its boxes are muted.
            Picture::Drawing(_) => theme.background,
        };
        let muted = theme.muted_foreground;
        v_flex()
            .id("lightbox")
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &Copy, window, cx| this.copy(window, cx)))
            .p(gpui_kit::rems(PAD_REMS))
            .gap_2()
            .child(self.bar(stage, cx))
            .child(
                div()
                    .id("lightbox-stage")
                    .test_support()
                    .relative()
                    .w(stage.width)
                    .h(stage.height)
                    .overflow_hidden()
                    .rounded(cx.theme().radius)
                    .bg(backdrop)
                    .when(zoomed, |this| {
                        if self.drag.is_some() {
                            this.cursor_grabbing()
                        } else {
                            this.cursor_grab()
                        }
                    })
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_pinch(cx.listener(Self::on_pinch))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
                    .on_mouse_move(cx.listener(Self::on_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drag = None;
                            cx.notify();
                        }),
                    )
                    // Its bounds, for zooming around the pointer.
                    .child(
                        canvas(move |bounds, _, _| laid_out.set(bounds), |_, (), _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(self.picture(stage, window, cx)),
            )
            .when(!self.caption.is_empty(), |this| {
                this.child(
                    div()
                        .id("lightbox-caption")
                        .test_support()
                        .w(stage.width)
                        .text_sm()
                        .text_center()
                        .text_color(muted)
                        .line_clamp(2)
                        .child(self.caption.clone()),
                )
            })
    }
}

/// `child`, a picture's thumbnail, with `id`, opening `picture` in the
/// lightbox with `caption` when clicked, or on Enter or Space at its Tab
/// stop. Its menu copies it. Screen readers name it as what it is, such as
/// "PNG image, 1920 × 1080", or as [`Thumbnail::labelled`] says.
pub(crate) fn opens(
    id: impl Into<ElementId>,
    picture: impl Into<Picture>,
    caption: SharedString,
    child: impl IntoElement,
) -> Thumbnail {
    let picture = picture.into();
    Thumbnail {
        id: id.into(),
        label: picture.label(),
        picture,
        caption,
        child: child.into_any_element(),
    }
}

/// What [`opens`] draws.
#[derive(IntoElement)]
pub(crate) struct Thumbnail {
    id: ElementId,
    label: SharedString,
    picture: Picture,
    caption: SharedString,
    child: AnyElement,
}

impl Thumbnail {
    /// Has screen readers name it `label`.
    pub(crate) fn labelled(self, label: SharedString) -> Self {
        Self { label, ..self }
    }
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            label,
            picture,
            caption,
            child,
        } = self;
        let focus = window.use_keyed_state((id.clone(), "focus"), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        });
        let focus = focus.read(cx).clone();
        let copied = picture.clone();
        gpui_kit::base::Button::new(id)
            .accessibility_label(label)
            .track_focus(&focus)
            // Kit's centers its content and sets its lines tight; a
            // thumbnail lays out as it would without the button.
            .block()
            .line_height(window.line_height())
            .rounded(cx.theme().radius)
            .when(focus.is_focused(window), |this| {
                this.focus_ring_style(window, cx)
            })
            .cursor_pointer()
            // A press on a picture in a message starts no text selection,
            // which would take the keyboard back from the lightbox, and
            // leaves the keyboard where it was, to return to.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            // Its menu leaves it too, so a copy can be pasted at once.
            .on_mouse_down(MouseButton::Right, |_, window, _| window.prevent_default())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                open(picture.clone(), caption.clone(), window, cx);
            })
            .child(child)
            .held_menu(
                &copy_image::menu(cx),
                move |menu, window, cx| match CopyImage::new(&copied, window, cx) {
                    Some(copy) => menu.item(copy.item()),
                    None => menu,
                },
            )
    }
}
