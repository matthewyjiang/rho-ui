use crate::design::{GROUP, SWAP_MS, chrome, ink, selection};
use nsh_core::prelude::*;
use rho_mobile_core::{
    Replies, Terminal,
    alacritty::{
        Term,
        grid::Dimensions,
        index::{Column, Line, Point as Cell, Side},
        selection::{Selection, SelectionType},
        term::{TermMode, cell::Flags},
        vte::ansi::{Color as Ink, NamedColor},
    },
};
use std::{sync::Arc, time::Duration};

const SIDE: f32 = GROUP.0;
const VERTICAL: f32 = 15.;

type Screen = Term<Replies>;
fn metrics() -> (f32, f32, f32) {
    let font = (13. * font_scale()).clamp(12., 18.);
    (font, (font * 0.6).round(), (font * 1.4).round())
}
pub(super) fn size(width: f32, height: f32) -> (u16, u16) {
    let (_, w, h) = metrics();
    (
        (((width - 2. * SIDE) / w) as u16).max(2),
        (((height - 2. * VERTICAL) / h) as u16).max(1),
    )
}
fn viewport(x: f32, y: f32) -> (usize, usize) {
    let (_, w, h) = metrics();
    (((x - SIDE) / w) as usize, ((y - VERTICAL) / h) as usize)
}
fn at(s: &Screen, x: f32, y: f32) -> Cell {
    let (column, row) = viewport(x, y);
    Cell::new(
        Line(row.min(s.screen_lines() - 1) as i32 - s.grid().display_offset() as i32),
        Column(column.min(s.columns() - 1)),
    )
}

pub(super) fn screen(
    shell: Arc<Terminal>,
    focused: Signal<bool>,
    preedit: Signal<String>,
    attached: Signal<bool>,
) -> impl IntoElement {
    let mut changes = shell.changes();
    attached.set(shell.attached());
    let shell = stored(shell);
    let frame = signal(0u64);
    let redraw = move || frame.update(|v| *v += 1);
    spawn(async move {
        while changes.changed().await.is_ok() {
            let _ = next_frame().await;
            attached.set(shell.get().attached());
            redraw();
        }
    });
    let resize = stored(None::<Spawned<()>>);
    let dimensions = signal((0., 0.));
    effect(move || {
        let (width, height) = dimensions.get();
        if width <= 0. || height <= 0. {
            return;
        }
        let (columns, rows) = size(width, height);
        if let Some(old) = resize.replace(Some(set_timeout(
            Duration::from_millis(SWAP_MS as u64),
            move || shell.get().resize(columns, rows),
        ))) {
            old.cancel();
        }
    });
    let selected = move || {
        frame.get();
        shell.get().screen(|s| s.selection.is_some())
    };
    let drag = stored(None::<Cell>);
    let last = stored(0.);
    view()
        .flex_1()
        .overflow_hidden()
        .test_id("terminal-grid")
        .on_layout(move |e: &Bounds<Points>| dimensions.set((e.size.width.0, e.size.height.0)))
        .on_press(move || {
            if shell.get().screen(|s| s.selection.take().is_some()) {
                redraw()
            } else if shell.get().attached() {
                focused.set(true);
            }
        })
        .on_long_press(move |e: &PressEvent| {
            shell.get().screen(|s| {
                let point = at(s, e.position.x.0, e.position.y.0);
                s.selection = Some(Selection::new(SelectionType::Semantic, point, Side::Left));
            });
            redraw();
        })
        .claim_touches(TouchClaim::on_move())
        .on_responder_grant(move |e: &ResponderEvent| {
            last.replace(e.location.y.0);
            drag.replace(shell.get().screen(|s| {
                let range = s.selection.as_ref()?.to_range(s)?;
                let point = at(s, e.location.x.0, e.location.y.0);
                let distance = |p: Cell| {
                    (p.line.0 - point.line.0).abs_diff(0) * 2
                        + p.column.0.abs_diff(point.column.0) as u32
                };
                Some(if distance(range.start) < distance(range.end) {
                    range.end
                } else {
                    range.start
                })
            }));
        })
        .on_responder_move(move |e: &ResponderEvent| {
            let x = e.location.x.0;
            let y = e.location.y.0;
            if let Some(anchor) = drag.get() {
                shell.get().screen(|s| {
                    let point = at(s, x, y);
                    let mut selection = Selection::new(SelectionType::Simple, anchor, Side::Left);
                    selection.update(point, Side::Right);
                    selection.include_all();
                    s.selection = Some(selection);
                });
            } else {
                let h = metrics().2;
                let lines = ((y - last.get()) / h) as i32;
                if lines == 0 {
                    return;
                }
                last.replace(last.get() + lines as f32 * h);
                let (column, row) = viewport(x, y);
                shell.get().scroll(lines, column, row);
            }
            redraw();
        })
        .child(
            canvas(move || {
                frame.get();
                shell.get().screen(|s| draw(s, &preedit.get()))
            })
            .flex_1(),
        )
        .child(when(selected, move || {
            nsh_base::button()
                .absolute()
                .top(px(6.))
                .right(px(8.))
                .bg(chrome)
                .rounded_lg()
                .px_4()
                .py_2()
                .on_press(move || {
                    if let Some(text) = shell.get().screen(|s| s.selection_to_string()) {
                        drop(set_clipboard_text(text));
                    }
                    shell.get().screen(|s| s.selection = None);
                    redraw();
                })
                .child(text("Copy").text_color(ink))
        }))
}

fn indexed(n: u32) -> u32 {
    // libghostty-vt's Name.default (src/terminal/color.zig), as on desktop.
    const ANSI: [u32; 16] = [
        0x1d1f21, 0xcc6666, 0xb5bd68, 0xf0c674, 0x81a2be, 0xb294bb, 0x8abeb7, 0xc5c8c6, 0x666666,
        0xd54e53, 0xb9ca4a, 0xe7c547, 0x7aa6da, 0xc397d8, 0x70c0b1, 0xeaeaea,
    ];
    match n {
        0..16 => ANSI[n as usize],
        16..232 => {
            let component = |i: u32| {
                if i.is_multiple_of(6) {
                    0
                } else {
                    55 + 40 * (i % 6)
                }
            };
            let i = n - 16;
            component(i / 36) << 16 | component(i / 6) << 8 | component(i)
        }
        _ => 0x010101 * (8 + (n - 232) * 10),
    }
}
fn draw(s: &Screen, preedit: &str) -> Painter {
    let (font, w, h) = metrics();
    let fg = color(ink());
    let bg = color(nsh_base::theme().background);
    let highlight = color(selection());
    let color = |c| match c {
        Ink::Spec(c) => rgb(u32::from_be_bytes([0, c.r, c.g, c.b])).into(),
        Ink::Named(NamedColor::Background) => bg,
        Ink::Named(n) if (n as u32) < 16 => rgb(indexed(n as u32)).into(),
        Ink::Indexed(i) => rgb(indexed(i.into())).into(),
        _ => fg,
    };
    let normal = format!("{font}px monospace");
    let bold = format!("bold {normal}");
    let mut painter = Painter::new().translate(SIDE, VERTICAL).font(&normal);
    let offset = s.grid().display_offset() as i32;
    let selection = s.selection.as_ref().and_then(|sel| sel.to_range(s));
    let mut run = String::new();
    let mut run_style = (fg, false);
    for row in 0..s.screen_lines() {
        let y = row as f32 * h;
        let line = Line(row as i32 - offset);
        let mut start = 0.;
        for col in 0..s.columns() {
            let point = Cell::new(line, Column(col));
            let cell = &s.grid()[point];
            let x = col as f32 * w;
            let mut front = color(cell.fg);
            let mut back = color(cell.bg);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut front, &mut back);
            }
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let span = if cell.flags.contains(Flags::WIDE_CHAR) {
                w * 2.
            } else {
                w
            };
            if cell.flags.contains(Flags::DIM) {
                front = front.opacity(0.6);
            }
            let style = (front, cell.flags.contains(Flags::BOLD));
            if back != bg {
                painter = painter.fill_style(back).fill_rect(x, y, span, h);
            }
            if selection.is_some_and(|r| r.contains(point)) {
                painter = painter.fill_style(highlight).fill_rect(x, y, span, h);
            }
            let single = cell.c.is_ascii()
                && cell.zerowidth().is_none()
                && !cell
                    .flags
                    .intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER);
            if !run.is_empty() && (!single || style != run_style) {
                painter =
                    painter
                        .fill_style(run_style.0)
                        .fill_text(run.trim_end(), start, y + font);
                run.clear();
            }
            if run.is_empty() && style.1 != run_style.1 {
                painter = painter.font(if style.1 { &bold } else { &normal });
                run_style.1 = style.1;
            }
            if single {
                if run.is_empty() {
                    start = x;
                    run_style = style;
                }
                if !run.is_empty() || cell.c != ' ' {
                    run.push(cell.c);
                }
            } else if !cell
                .flags
                .intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER)
            {
                run.push(cell.c);
                if let Some(z) = cell.zerowidth() {
                    run.extend(z);
                }
                painter = painter.fill_style(front).fill_text(&run, x, y + font);
                run.clear();
            }
            if cell.flags.contains(Flags::UNDERLINE) {
                painter = painter.fill_style(front).fill_rect(x, y + font + 1., w, 1.);
            }
        }
        if !run.is_empty() {
            painter = painter
                .fill_style(run_style.0)
                .fill_text(run.trim_end(), start, y + font);
            run.clear();
        }
    }
    let visible = |p: Cell| (0..s.screen_lines() as i32).contains(&(p.line.0 + offset));
    if let Some(range) = selection {
        for (p, end) in [(range.start, false), (range.end, true)] {
            if !visible(p) {
                continue;
            }
            let x = (p.column.0 + usize::from(end)) as f32 * w;
            let y = (p.line.0 + offset) as f32 * h;
            painter = painter
                .fill_style(fg)
                .fill_rect(x, y, 2., h)
                .begin_path()
                .arc(
                    x,
                    if end { y + h } else { y },
                    5.,
                    0.,
                    std::f32::consts::TAU,
                )
                .fill();
        }
    } else if s.mode().contains(TermMode::SHOW_CURSOR) && visible(s.grid().cursor.point) {
        let point = s.grid().cursor.point;
        let x = point.column.0 as f32 * w;
        let y = (point.line.0 + offset) as f32 * h;
        painter = painter
            .fill_style(fg)
            .fill_rect(x, y, 2., h)
            .font(&normal)
            .fill_text(preedit, x, y + font);
    }
    painter
}
