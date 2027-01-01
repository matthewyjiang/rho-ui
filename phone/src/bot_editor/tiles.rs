//! What the tabs `Shape`, `Color` and `Material` hold.

use nsh_base::{RadioElement, SliderValue, button, radio, radio_group, slider, theme};
use nsh_core::prelude::*;
use rho_ui_mascot::{Material, Rgb, Shape};

use super::{
    Editing,
    look::Part,
    pictures::{Pictures, Rank},
    room,
};
use crate::{
    controls::{MARGIN, section_heading},
    design::{Icon, chat_fill, icon, ink, quiet},
};

const TILE_GAP: Points = px(6.);
const CIRCLE: Points = px(44.);
const ROW_GAP: Points = px(20.);
/// How far the ring of a picked circle reaches past it.
pub(super) const RING: Points = px(4.);
/// From a ring to the word `Eyes`, and from that to the next ring: the latter
/// as from `Depth` to its knob.
pub(super) const OVER_EYES: Points = px(24.);
pub(super) const UNDER_EYES: Points = px(8.);
const KNOB: Points = px(28.);

/// An id as a word.
fn title(id: &str) -> String {
    let mut title = id.to_owned();
    title[..1].make_ascii_uppercase();
    title
}

pub(super) fn paint([r, g, b]: Rgb) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}

fn solid(color: Rgb) -> AdaptiveColor {
    AdaptiveColor::new(paint(color), paint(color))
}

fn page() -> Hsla {
    color(theme().background)
}

/// A bot to pick, outlined while it is.
fn tile(
    edit: Editing,
    label: String,
    picked: impl Fn() -> bool + Copy + 'static,
    pick: impl Fn() + 'static,
) -> RadioElement {
    radio()
        .accessibility_label(label)
        .checked(picked)
        .disabled(move || edit.saving.get())
        .on_change(move |_: &bool| pick())
        .flex_1()
        .items_center()
        .rounded(px(14.))
        .border_2()
        .border_color(move || {
            if picked() {
                ink()
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .active(|s| s.opacity(0.65))
}

fn rank(picked: bool) -> Rank {
    if picked { Rank::Picked } else { Rank::Tile }
}

pub(super) fn shapes(edit: Editing, pictures: Pictures) -> impl IntoElement {
    let sizes = move || edit.plan.get().tiles.shape;
    radio_group()
        .accessibility_label("Shape")
        .px(MARGIN)
        .gap(TILE_GAP)
        .children(Shape::ALL.chunks(4).map(move |row| {
            view()
                .flex_row()
                .gap(TILE_GAP)
                .children(row.iter().map(move |&shape| {
                    let picked = move || edit.picked().0 == Some(shape);
                    tile(edit, title(shape.id()), picked, move || {
                        edit.change(|draft| draft.with_shape(shape))
                    })
                    .test_id(&format!("shape-{}", shape.id()))
                    .h(move || sizes().0)
                    .justify_center()
                    .child(pictures.view(
                        move || sizes().1,
                        move || rank(picked()),
                        move || edit.tiles.get().with_shape(shape).look(),
                    ))
                }))
        }))
}

pub(super) fn materials(edit: Editing, pictures: Pictures) -> impl IntoElement {
    let sizes = move || edit.plan.get().tiles.material;
    let tiles = radio_group()
        .accessibility_label("Material")
        .gap(TILE_GAP)
        .children(Material::ALL.chunks(3).map(move |row| {
            view()
                .flex_row()
                .gap(TILE_GAP)
                .children(row.iter().map(move |&material| {
                    let picked = move || edit.picked().1 == Some(material);
                    let label = title(material.id());
                    tile(edit, label.clone(), picked, move || {
                        edit.change(|draft| draft.with_material(material))
                    })
                    .test_id(&format!("material-{}", material.id()))
                    .min_h(move || sizes().0)
                    // The tile's outline is part of it.
                    .pt(move || edit.plan.get().tiles.over_bot - px(2.))
                    .pb(px(5.))
                    .gap(px(3.))
                    .child(pictures.view(
                        move || sizes().1,
                        move || rank(picked()),
                        move || edit.tiles.get().with_material(material).look(),
                    ))
                    .child(
                        text(label)
                            .accessibility_elements_hidden(true)
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(ink),
                    )
                }))
        }));
    view().px(MARGIN).child(tiles).child(depth(edit))
}

/// `Soft` is drawn without a depth: the slider goes, its room and value stay.
fn depth(edit: Editing) -> impl IntoElement {
    let none = move || edit.draft.get().look().material == Material::Soft;
    let value = move || f64::from(edit.draft.get().look().depth);
    let step = |value: &SliderValue| value.end().round() as u8;
    let line = |fill: fn() -> AdaptiveColor| {
        view()
            .absolute()
            .top(px(20.))
            .h(px(4.))
            .rounded(px(2.))
            .pointer_events(PointerEvents::None)
            .bg(fill)
    };
    view()
        .pt(move || edit.plan.get().tiles.over_depth)
        .style_when(none, |s| s.opacity(0.))
        .accessibility_elements_hidden(none)
        .child(section_heading("Depth"))
        .child(
            view()
                .h(px(44.))
                // The knob ends at the margins, and the line under it too.
                .child(line(|| theme().input).left(px(0.)).right(px(0.)))
                .child(line(ink).left(px(0.)).w(KNOB))
                .child(
                    slider()
                        .test_id("depth")
                        .accessibility_label("Depth")
                        .disabled(move || none() || edit.saving.get())
                        .min(3.)
                        .max(8.)
                        .step(1.)
                        .value(move || SliderValue::Single(value()))
                        .track_style(|s| s.h(px(44.)).px(KNOB * 0.5).justify_center())
                        .indicator_style(|s| s.h(px(4.)))
                        .range_style(|s| s.bg(ink))
                        .thumb_style(|s| s.size(KNOB).rounded(KNOB * 0.5).bg(ink))
                        .on_change(move |next: &SliderValue| edit.drag_depth(step(next)))
                        .on_change_end(move |_: &SliderValue| edit.settle()),
                ),
        )
}

/// Five circles, with their rings from margin to margin.
fn circle_gap() -> Points {
    ((room::width() - RING * 2. - CIRCLE * 5.) / 4.).max(px(0.))
}

/// Each target reaches the middle between two circles.
fn slop() -> EdgeInsets {
    let side = circle_gap() * 0.5;
    EdgeInsets {
        top: ROW_GAP * 0.5,
        bottom: ROW_GAP * 0.5,
        left: side,
        right: side,
    }
}

fn circles() -> View {
    view().flex_row().px(RING).gap(circle_gap)
}

fn ring(picked: impl Fn() -> bool + 'static) -> impl IntoElement {
    view()
        .absolute()
        // Past the line inside the circle too.
        .inset(-RING - px(1.))
        .rounded(px(26.))
        .border_2()
        .border_color(ink)
        .pointer_events(PointerEvents::None)
        .opacity(move || if picked() { 1_f32 } else { 0. })
}

/// The line that sets a circle of almost the page's color apart.
fn edge(fill: impl Fn() -> Hsla) -> AdaptiveColor {
    if page().contrast_ratio(fill()) < 1.5 {
        ink().opacity(0.3)
    } else {
        AdaptiveColor::TRANSPARENT
    }
}

fn swatch(edit: Editing, part: Part, (name, value): (&'static str, Rgb)) -> impl IntoElement {
    let now = move || edit.draft.get().color(part) == value;
    // Automatic eyes are marked, but he can still pick the same ones.
    let picked = move || now() && (part == Part::Body || edit.draft.get().picked_eyes());
    radio()
        .test_id(&format!("{part:?}-{name}"))
        .accessibility_label(name)
        .checked(picked)
        .disabled(move || edit.saving.get())
        .hit_slop(slop)
        .on_change(move |_: &bool| edit.change(|draft| draft.with_color(part, value)))
        .size(CIRCLE)
        .rounded(CIRCLE * 0.5)
        .border_1()
        .border_color(move || edge(move || paint(value)))
        .bg(solid(value))
        .active(|s| s.opacity(0.65))
        .child(ring(now))
}

/// Which of the two stands out more from `fill`.
fn on(fill: Rgb) -> AdaptiveColor {
    const DARK: Rgb = [0x1c, 0x1d, 0x21];
    const LIGHT: Rgb = [0xff, 0xff, 0xff];
    let contrast = |color| paint(fill).contrast_ratio(paint(color));
    solid(if contrast(DARK) > contrast(LIGHT) {
        DARK
    } else {
        LIGHT
    })
}

fn other(edit: Editing, part: Part) -> impl IntoElement {
    let used = move || edit.draft.get().other(part);
    let fill = move || edit.draft.get().color(part);
    button()
        .test_id(&format!("{part:?}-other"))
        .accessibility_label(match part {
            Part::Body => "Other body color",
            Part::Eyes => "Other eyes color",
        })
        .selected(used)
        .disabled(move || edit.saving.get())
        .hit_slop(slop)
        .on_press(move || {
            edit.part.set(part);
            edit.coloring.set(true);
        })
        .size(CIRCLE)
        .rounded(CIRCLE * 0.5)
        .items_center()
        .justify_center()
        .border_1()
        .border_color(move || {
            if used() {
                edge(move || paint(fill()))
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .bg(move || if used() { solid(fill()) } else { chat_fill() })
        .active(|s| s.opacity(0.65))
        .child(ring(used))
        .child(icon(Icon::Pipette, 20., move || {
            if used() { on(fill()) } else { ink() }
        }))
}

pub(super) fn colors(edit: Editing) -> impl IntoElement {
    let ready = |part: Part, row: &'static [(&'static str, Rgb)]| {
        circles().children(row.iter().map(move |&color| swatch(edit, part, color)))
    };
    let (first, second) = Part::Body.ready().split_at(5);
    view()
        .px(MARGIN)
        .pt(move || edit.plan.get().tiles.over_ring + RING)
        .child(
            radio_group()
                .accessibility_label("Color")
                .gap(ROW_GAP)
                .child(ready(Part::Body, first))
                .child(ready(Part::Body, second).child(other(edit, Part::Body))),
        )
        .child(
            section_heading("Eyes")
                .text_color(quiet)
                .pt(RING + OVER_EYES)
                .pb(UNDER_EYES + RING),
        )
        .child(
            radio_group()
                .accessibility_label("Eyes")
                .child(ready(Part::Eyes, Part::Eyes.ready()).child(other(edit, Part::Eyes))),
        )
}

/// The six faces an older Rho knows, each in its own colors.
pub(super) fn faces(edit: Editing, pictures: Pictures) -> impl IntoElement {
    use rho_mobile_core::BotFace;
    const FACES: [(BotFace, &str); 6] = [
        (BotFace::Chat, "Chat"),
        (BotFace::Cat, "Cat"),
        (BotFace::Bunny, "Bunny"),
        (BotFace::Cloud, "Cloud"),
        (BotFace::Shield, "Shield"),
        (BotFace::Sprout, "Sprout"),
    ];
    radio_group()
        .accessibility_label("Face")
        .px(MARGIN)
        .gap(TILE_GAP)
        .children(FACES.chunks(4).map(move |row| {
            view()
                .flex_row()
                .gap(TILE_GAP)
                .children(row.iter().map(move |&(face, name)| {
                    let picked = move || edit.face.get() == face;
                    tile(edit, name.into(), picked, move || edit.pick_face(face))
                        .test_id(&format!("face-{name}"))
                        .h(px(72.))
                        .justify_center()
                        .child(pictures.view(
                            || px(56.),
                            move || rank(picked()),
                            move || crate::portrait::original(face),
                        ))
                }))
                // Tiles of the last row are as wide as the others.
                .children((row.len()..4).map(|_| {
                    view()
                        .flex_1()
                        .border_2()
                        .border_color(AdaptiveColor::TRANSPARENT)
                }))
        }))
}
