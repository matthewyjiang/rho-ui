//! How a bot looks, and what changes it: its shape, colors, material
//! and depth, with a preview as large as it gets and as the sidebar has it.

use std::hash::{BuildHasher as _, Hasher as _};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{Radio, RadioGroup, TestSupportExt as _};
use gpui_kit::component::{
    button::Button,
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    form::{field, v_form},
    h_flex,
    slider::{Slider, SliderState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Axis, Context, Div, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};

use crate::{
    bot_face::{Portrait, Previews},
    design::space,
};
use rho_ui_mascot::{Look, Material, Rgb, Shape};

const BODIES: [(&str, u32); 9] = [
    ("Red", 0xf2_38_4b),
    ("Orange", 0xf8_a0_1c),
    ("Green", 0x1f_bf_68),
    ("Teal", 0x14_b3_a5),
    ("Blue", 0x1f_7c_f2),
    ("Purple", 0x8b_5c_f6),
    ("Pink", 0xec_48_99),
    ("White", 0xf4_f4_f4),
    ("Black", 0x25_26_2b),
];
const EYES: [(&str, u32); 2] = [("White", 0xff_ff_ff), ("Black", 0x1c_1d_21)];

fn color(hex: u32) -> Hsla {
    gpui_kit::rgb(hex).into()
}

fn title(name: &str) -> SharedString {
    let mut name = name.to_owned();
    name[..1].make_ascii_uppercase();
    name.into()
}

fn rgb(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b]
}
fn paint([r, g, b]: Rgb) -> Hsla {
    color(u32::from_be_bytes([0, r, g, b]))
}

fn opaque(value: Hsla) -> Rgb {
    let [r, g, b, _] = u32::from(Rgba::from(value)).to_be_bytes();
    [r, g, b]
}

fn automatic(body: Rgb, material: Material) -> Rgb {
    let [r, g, b] = body.map(f32::from);
    let brightness = 0.299 * r + 0.587 * g + 0.114 * b;
    // Reflections wash out white eyes, except on nearly black bodies.
    let shiny = matches!(material, Material::Metal | Material::Glass);
    let dark = brightness > 255. * if shiny { 0.2 } else { 0.62 };
    rgb(EYES[usize::from(dark)].1)
}

#[derive(Clone, Copy)]
enum Part {
    Body,
    Eyes,
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) narrow: bool,
    pub(super) busy: bool,
    pub(super) width: f32,
}

pub(super) struct Editor {
    look: Look,
    picked_eyes: bool,
    depth: Entity<SliderState>,
    any_body: Entity<ColorPickerState>,
    any_eyes: Entity<ColorPickerState>,
    _changes: [Subscription; 3],
}

impl Editor {
    pub(super) fn new(
        bot: Option<&rho_ui_core::Bot>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let look = bot.map_or_else(
            || Look {
                shape: Shape::Cat,
                material: Material::Flat,
                body: rgb(BODIES[1].1),
                eyes: automatic(rgb(BODIES[1].1), Material::Flat),
                depth: 6,
            },
            |bot| Portrait::from(bot).look(),
        );
        let mut picker =
            |value| cx.new(|cx| ColorPickerState::new(window, cx).default_value(paint(value)));
        let any_body = picker(look.body);
        let any_eyes = picker(look.eyes);
        let depth = cx.new(|_| {
            SliderState::new()
                .min(3.)
                .max(8.)
                .step(1.)
                .default_value(f32::from(look.depth))
        });
        let follow = |part,
                      state: &Entity<ColorPickerState>,
                      window: &mut Window,
                      cx: &mut Context<'_, Self>| {
            cx.subscribe_in(
                state,
                window,
                move |this, _, event: &ColorPickerEvent, window, cx| {
                    if let ColorPickerEvent::Change(Some(value)) = event {
                        this.pick(part, opaque(*value), window, cx);
                    }
                },
            )
        };
        let changes = [
            follow(Part::Body, &any_body, window, cx),
            follow(Part::Eyes, &any_eyes, window, cx),
            cx.observe(&depth, |this, depth, cx| {
                let value = depth.read(cx).value().end();
                if let Some(step) = (3..=8).find(|&step| (f32::from(step) - value).abs() < 0.5) {
                    this.look.depth = step;
                    cx.notify();
                }
            }),
        ];
        Self {
            look,
            picked_eyes: bot.is_some_and(|bot| bot.look.is_some()),
            depth,
            any_body,
            any_eyes,
            _changes: changes,
        }
    }

    pub(super) fn value(&self) -> Look {
        self.look
    }

    fn pick(&mut self, part: Part, value: Rgb, window: &mut Window, cx: &mut Context<'_, Self>) {
        match part {
            Part::Body => self.look.body = value,
            Part::Eyes => {
                self.picked_eyes = true;
                self.look.eyes = value;
            }
        }
        self.sync(window, cx);
    }

    fn with_material(&self, material: Material) -> Look {
        let eyes = if self.picked_eyes {
            self.look.eyes
        } else {
            automatic(self.look.body, material)
        };
        Look {
            material,
            eyes,
            ..self.look
        }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.look = self.with_material(self.look.material);
        for (picker, value) in [
            (&self.any_body, self.look.body),
            (&self.any_eyes, self.look.eyes),
        ] {
            if picker.read(cx).value() != Some(paint(value)) {
                picker.update(cx, |picker, cx| picker.set_value(paint(value), window, cx));
            }
        }
        cx.notify();
    }

    fn surprise(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let any = |of: usize| {
            let random = std::hash::RandomState::new().build_hasher().finish();
            usize::try_from(random % u64::try_from(of).expect("palette size")).unwrap_or_default()
        };
        self.look.shape = Shape::ALL[any(Shape::ALL.len())];
        self.look.material = Material::ALL[any(Material::ALL.len())];
        self.look.body = rgb(BODIES[any(BODIES.len())].1);
        self.picked_eyes = false;
        self.sync(window, cx);
    }

    /// The bot as large as it gets, over its row in the sidebar.
    pub(super) fn preview(
        &self,
        name: SharedString,
        layout: Layout,
        pictures: &mut Previews<'_>,
        cx: &mut App,
    ) -> Div {
        let row_face = pictures.row(self.look, rems(3.), cx);
        let large = pictures.large(self.look, rems(10.), cx);
        let theme = cx.theme();
        let row = h_flex()
            .px_2()
            .py(space::SIBLING)
            .gap(space::SIBLING)
            .child(row_face)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_medium()
                    .text_color(theme.sidebar_foreground)
                    .child(name),
            );
        v_flex()
            .flex_shrink_0()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_center()
                    .map(|it| if layout.narrow { it.py_2() } else { it.py_6() })
                    .child(large),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.tokens.sidebar)
                    .rounded_b(theme.radius_lg)
                    .px_2()
                    .child(row),
            )
    }

    pub(super) fn surprise_button(layout: Layout, cx: &Context<'_, Self>) -> Button {
        Button::new("look-surprise")
            .outline()
            .icon(Lucide::Dices)
            .label("Surprise me")
            .disabled(layout.busy)
            .on_click(cx.listener(|this, _, window, cx| this.surprise(window, cx)))
    }

    /// One of a grid of pictures.
    fn tile<T: Copy + PartialEq>(
        id: String,
        name: SharedString,
        at: (usize, usize),
        choice: (T, T),
        cx: &Context<'_, Self>,
        pick: impl Fn(&mut Self) + 'static,
    ) -> Radio {
        let theme = cx.theme();
        let this = cx.entity();
        let picked = choice.0 == choice.1;
        Radio::new(SharedString::from(id))
            .checked(picked)
            .set_position(at.0 + 1, at.1)
            .accessibility_label(name)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .border_2()
            .border_color(if picked {
                theme.ring
            } else {
                theme.transparent
            })
            .when(picked, |it| it.bg(theme.ring.opacity(0.1)))
            .when(!picked, |it| it.hover(|it| it.bg(theme.accent)))
            .focus_visible(|it| it.bg(theme.accent))
            .on_change(move |_, _, window, cx| {
                this.update(cx, |this, cx| {
                    pick(this);
                    this.sync(window, cx);
                });
            })
    }

    fn shapes(
        &self,
        columns: u16,
        layout: Layout,
        pictures: &mut Previews<'_>,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let images = pictures.shapes(
            Shape::ALL.iter().map(|&shape| Look { shape, ..self.look }),
            rems(if columns == 8 { 3. } else { 2.5 }),
            cx,
        );
        let tiles = Shape::ALL
            .iter()
            .enumerate()
            .zip(images)
            .map(|((ix, &shape), image)| {
                Self::tile(
                    format!("look-shape-{}", shape.id()),
                    title(shape.id()),
                    (ix, Shape::ALL.len()),
                    (shape, self.look.shape),
                    cx,
                    move |this| this.look.shape = shape,
                )
                .disabled(layout.busy)
                .py(space::PART)
                .child(image)
            });
        RadioGroup::new("look-shapes")
            .axis(Axis::Horizontal)
            .aria_label("Shape")
            .grid()
            .grid_cols(columns)
            .gap(space::PART)
            .children(tiles)
    }

    fn materials(
        &self,
        columns: u16,
        layout: Layout,
        pictures: &mut Previews<'_>,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let images = pictures.materials(
            Material::ALL
                .iter()
                .map(|&material| self.with_material(material)),
            rems(4.5),
            cx,
        );
        let tiles = Material::ALL
            .iter()
            .enumerate()
            .zip(images)
            .map(|((ix, &material), image)| {
                let label = title(material.id());
                Self::tile(
                    format!("look-material-{}", material.id()),
                    label.clone(),
                    (ix, Material::ALL.len()),
                    (material, self.look.material),
                    cx,
                    move |this| this.look.material = material,
                )
                .disabled(layout.busy)
                .pt(space::PART)
                .pb(space::SIBLING)
                .gap(space::PART)
                .child(image)
                .child(div().text_sm().child(label))
            });
        RadioGroup::new("look-materials")
            .axis(Axis::Horizontal)
            .aria_label("Material")
            .grid()
            .grid_cols(columns)
            .gap(space::PART)
            .children(tiles)
    }

    /// The ready colors of `part`, and any other.
    fn colors(&self, part: Part, layout: Layout, cx: &Context<'_, Self>) -> impl IntoElement {
        let (of, ready, now, any): (_, &[_], _, _) = match part {
            Part::Body => ("body", &BODIES, self.look.body, &self.any_body),
            Part::Eyes => ("eyes", &EYES, self.look.eyes, &self.any_eyes),
        };
        let theme = cx.theme();
        let ring = |id: SharedString, picked: bool| {
            Radio::new(id)
                .size(rems(if layout.narrow { 2.75 } else { 1.75 }))
                .flex_shrink_0()
                .rounded_full()
                .border_2()
                .border_color(if picked {
                    theme.ring
                } else {
                    theme.transparent
                })
                .p(rems(0.125))
        };
        let dot = |shows: Hsla| {
            div()
                .size_full()
                .rounded_full()
                .bg(shows)
                .border_1()
                .border_color(theme.foreground.opacity(0.3))
        };
        let swatches = ready.iter().enumerate().map(|(ix, &(name, hex))| {
            let this = cx.entity();
            let picked = now == rgb(hex);
            ring(format!("look-{of}-{}", name.to_lowercase()).into(), picked)
                // Clicking the suggested eyes explicitly keeps that color.
                .checked(picked && (matches!(part, Part::Body) || self.picked_eyes))
                .disabled(layout.busy)
                .accessibility_label(name)
                .set_position(ix + 1, ready.len())
                .focus_visible(|it| it.border_color(theme.foreground))
                .child(dot(color(hex)))
                .on_change(move |_, _, window, cx| {
                    this.update(cx, |this, cx| this.pick(part, rgb(hex), window, cx));
                })
        });
        let other = !ready.iter().any(|&(_, hex)| now == rgb(hex));
        let picker = any.clone();
        let target = rems(if layout.narrow { 2.75 } else { 1.75 });
        let trigger = if other {
            Icon::empty().size(target).rounded_full().bg(paint(now))
        } else {
            Icon::new(Lucide::Pipette).small()
        };
        let custom = div()
            .id(SharedString::from(format!("look-{of}-any")))
            .test_support()
            .size(target)
            .flex_shrink_0()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.secondary)
            .text_color(theme.foreground)
            .when(!layout.busy, |it| {
                it.on_click(move |_, _, cx| picker.update(cx, |state, cx| state.set_open(true, cx)))
                    .child(
                        ColorPicker::new(any)
                            .icon(trigger)
                            .accessibility_label(format!("Other {of} color"))
                            .featured_colors(BODIES.map(|(_, hex)| color(hex)).to_vec()),
                    )
            });
        RadioGroup::new(SharedString::from(format!("look-{of}")))
            .axis(Axis::Horizontal)
            .aria_label(of)
            .flex()
            .flex_wrap()
            .gap(space::PART)
            .children(swatches)
            .child(custom)
    }

    /// All that changes it.
    pub(super) fn controls(
        &self,
        layout: Layout,
        pictures: &mut Previews<'_>,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let Layout {
            narrow,
            width,
            busy,
        } = layout;
        // Soft is drawn from the outline alone.
        let has_depth = self.look.material != Material::Soft;
        let part =
            |label: &'static str, of| field().label(label).child(self.colors(of, layout, cx));
        let body = part("Color", Part::Body);
        let eyes = part("Eyes", Part::Eyes);
        let depth = field().label("Depth").child(
            div().id("look-depth").test_support().w_full().px_2().child(
                Slider::new(&self.depth)
                    .disabled(!has_depth || busy)
                    .accessibility_label("Depth"),
            ),
        );
        v_form()
            .child(field().label("Shape").child(self.shapes(
                if !narrow {
                    8
                } else if width >= 19.5 {
                    6
                } else if width >= 16.25 {
                    5
                } else {
                    4
                },
                layout,
                pictures,
                cx,
            )))
            .map(|form| {
                if narrow {
                    form.child(body).child(eyes)
                } else {
                    form.child(
                        field().child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .child(div().w(rems(19.75)).child(v_form().child(body)))
                                .child(div().w(rems(5.75)).child(v_form().child(eyes))),
                        ),
                    )
                }
            })
            .child(field().label("Material").child(self.materials(
                if !narrow {
                    6
                } else if width >= 15. {
                    3
                } else {
                    2
                },
                layout,
                pictures,
                cx,
            )))
            // Its room stays, so that the dialog keeps its height.
            .child(depth.when(!has_depth, gpui_kit::Styled::invisible))
            .into_any_element()
    }
}
