//! Marks: what a body gives way to (`thinking` three dots, `blocked` exclamation mark, or custom).
//! Matches Open Bot Avatar's marks.ts.

use crate::color::fmt_num;
use crate::types::Box2D;
use std::sync::{Arc, OnceLock};

const TAU: f64 = std::f64::consts::TAU;

#[derive(Debug, Clone, PartialEq)]
pub struct MarkPart {
    pub shape: String,
    pub d: String,
    pub box_: Box2D,
    pub x: f64,
    pub y: f64,
    pub turn: f64,
    pub scale: f64,
    pub round: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct MarkContext {
    pub unit: f64,
    pub time: f64,
    pub still: bool,
}

pub trait AvatarMark: Send + Sync {
    fn id(&self) -> &str;
    fn parts(&self, ctx: MarkContext) -> Vec<MarkPart>;
}

#[derive(Clone)]
pub struct PoseMark {
    pub mark: Arc<dyn AvatarMark>,
    pub weight: f64,
}

impl std::fmt::Debug for PoseMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PoseMark")
            .field("id", &self.mark.id())
            .field("weight", &self.weight)
            .finish()
    }
}

pub fn circle_path(r: f64) -> String {
    let rs = fmt_num(r);
    let nrs = fmt_num(-r);
    format!("M{rs} 0A{rs} {rs} 0 1 1 {nrs} 0A{rs} {rs} 0 1 1 {rs} 0Z")
}

pub fn capsule_path(w: f64, h: f64) -> String {
    let r = w / 2.0;
    let y = h / 2.0 - r;
    let rs = fmt_num(r);
    let nrs = fmt_num(-r);
    let ys = fmt_num(y);
    let nys = fmt_num(-y);
    format!("M{nrs} {nys}A{rs} {rs} 0 0 1 {rs} {nys}L{rs} {ys}A{rs} {rs} 0 0 1 {nrs} {ys}Z")
}

struct BangMark;

impl AvatarMark for BangMark {
    fn id(&self) -> &str {
        "bang"
    }

    fn parts(&self, ctx: MarkContext) -> Vec<MarkPart> {
        let u = ctx.unit;
        let t = ctx.time;
        let still = ctx.still;
        let bar_w = 0.21 * u;
        let bar_h = 0.5 * u;
        let dot = 0.115 * u;
        let gap = 0.1 * u;
        let total = bar_h + gap + 2.0 * dot;
        let p = if still {
            1.0
        } else {
            ((t % 2.6) + 2.6) % 2.6 / 2.6
        };
        let alarm = if p < 0.3 { p / 0.3 } else { 1.0 };
        let jump = if still {
            0.0
        } else {
            (std::f64::consts::PI * alarm).sin()
        };
        let turn = if still {
            0.0
        } else {
            0.2 * (TAU * 3.0 * alarm).sin() * (1.0 - alarm)
        };
        let lift = -0.09 * u * jump;
        let bar_y = -total / 2.0 + bar_h / 2.0;
        let dot_y = total / 2.0 - dot;
        vec![
            MarkPart {
                shape: "bar".into(),
                d: capsule_path(bar_w, bar_h),
                box_: Box2D {
                    x: -bar_w / 2.0,
                    y: -bar_h / 2.0,
                    w: bar_w,
                    h: bar_h,
                },
                x: 0.0,
                y: bar_y + lift,
                turn,
                scale: 1.0,
                round: true,
            },
            MarkPart {
                shape: "dot".into(),
                d: circle_path(dot),
                box_: Box2D {
                    x: -dot,
                    y: -dot,
                    w: 2.0 * dot,
                    h: 2.0 * dot,
                },
                x: 0.0,
                y: dot_y + lift * 0.45,
                turn,
                scale: 1.0,
                round: true,
            },
        ]
    }
}

struct DotsMark;

impl AvatarMark for DotsMark {
    fn id(&self) -> &str {
        "dots"
    }

    fn parts(&self, ctx: MarkContext) -> Vec<MarkPart> {
        let u = ctx.unit;
        let t = ctx.time;
        let still = ctx.still;
        let r = 0.1 * u;
        let step = 0.31 * u;
        let d = circle_path(r);
        let box_ = Box2D {
            x: -r,
            y: -r,
            w: 2.0 * r,
            h: 2.0 * r,
        };
        (0..3)
            .map(|i| {
                let p = if still {
                    0.0
                } else {
                    (((t - i as f64 * 0.17) % 1.25) + 1.25) % 1.25 / 1.25
                };
                let hop = if p < 0.4 {
                    (std::f64::consts::PI * (p / 0.4)).sin()
                } else {
                    0.0
                };
                MarkPart {
                    shape: "dot3".into(),
                    d: d.clone(),
                    box_,
                    x: (i as f64 - 1.0) * step,
                    y: -0.16 * u * hop,
                    turn: 0.0,
                    scale: 1.0 + 0.12 * hop,
                    round: true,
                }
            })
            .collect()
    }
}

pub fn bang_mark() -> Arc<dyn AvatarMark> {
    static CELL: OnceLock<Arc<dyn AvatarMark>> = OnceLock::new();
    CELL.get_or_init(|| Arc::new(BangMark)).clone()
}

pub fn dots_mark() -> Arc<dyn AvatarMark> {
    static CELL: OnceLock<Arc<dyn AvatarMark>> = OnceLock::new();
    CELL.get_or_init(|| Arc::new(DotsMark)).clone()
}

pub fn blend_marks(
    a: &[PoseMark],
    b: &[PoseMark],
    mix_fn: impl Fn(f64, f64) -> f64,
) -> Vec<PoseMark> {
    let weight = |list: &[PoseMark], id: &str| -> f64 {
        list.iter()
            .find(|m| m.mark.id() == id)
            .map_or(0.0, |m| m.weight)
    };
    let mut marks: Vec<Arc<dyn AvatarMark>> = b.iter().map(|m| m.mark.clone()).collect();
    for m in a {
        if !b.iter().any(|n| n.mark.id() == m.mark.id()) {
            marks.push(m.mark.clone());
        }
    }
    let mut out: Vec<PoseMark> = marks
        .into_iter()
        .filter_map(|mark| {
            let id = mark.id();
            let w = mix_fn(weight(a, id), weight(b, id));
            if w > 0.0 {
                Some(PoseMark { mark, weight: w })
            } else {
                None
            }
        })
        .collect();
    out.sort_by(|m, n| m.mark.id().cmp(n.mark.id()));
    out
}

pub fn sanitize_pose_marks(given: Vec<PoseMark>) -> Vec<PoseMark> {
    let mut out: Vec<PoseMark> = Vec::new();
    for entry in given {
        if !(entry.weight > 0.0)
            || !entry.weight.is_finite()
            || out.iter().any(|m| m.mark.id() == entry.mark.id())
        {
            continue;
        }
        out.push(PoseMark {
            mark: entry.mark,
            weight: entry.weight.min(1.0),
        });
    }
    out.sort_by(|m, n| m.mark.id().cmp(n.mark.id()));
    out
}

pub fn sanitize_mark_parts(given: Vec<MarkPart>) -> Vec<MarkPart> {
    let num = |v: f64, or: f64| if v.is_finite() { v } else { or };
    given
        .into_iter()
        .filter(|p| {
            !p.d.is_empty()
                && p.box_.x.is_finite()
                && p.box_.y.is_finite()
                && p.box_.w.is_finite()
                && p.box_.h.is_finite()
                && p.box_.w > 0.0
                && p.box_.h > 0.0
        })
        .map(|p| MarkPart {
            x: num(p.x, 0.0),
            y: num(p.y, 0.0),
            turn: num(p.turn, 0.0),
            scale: num(p.scale, 1.0),
            ..p
        })
        .collect()
}
