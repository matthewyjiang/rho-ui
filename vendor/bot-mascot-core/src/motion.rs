//! Deterministic pose model: all 6 states, moods, custom states, blinking, wander, darting,
//! working sweep, done celebration, and pose blending. Matches Open Bot Avatar's motion.ts.

use crate::color::js_round;
use crate::marks::{PoseMark, bang_mark, blend_marks, dots_mark, sanitize_pose_marks};
use crate::types::{
    AvatarMood, AvatarMotion, AvatarMotionBlend, AvatarState, BlendFrom, GazeTarget, StateInput,
    ViewRotation,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeLook {
    pub arc: f64,
    pub slit: f64,
}

#[derive(Debug, Clone)]
pub struct Pose {
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub lift: f64,
    pub sx: f64,
    pub sy: f64,
    pub gaze_x: f64,
    pub gaze_y: f64,
    pub blink: f64,
    pub squint_l: f64,
    pub squint_r: f64,
    pub eyes: EyeLook,
    pub ribbons: f64,
    pub cage: f64,
    pub sweep: f64,
    pub marks: Vec<PoseMark>,
}

#[derive(Debug, Clone, Default)]
pub struct PartialPose {
    pub yaw: Option<f64>,
    pub pitch: Option<f64>,
    pub roll: Option<f64>,
    pub lift: Option<f64>,
    pub sx: Option<f64>,
    pub sy: Option<f64>,
    pub gaze_x: Option<f64>,
    pub gaze_y: Option<f64>,
    pub blink: Option<f64>,
    pub squint_l: Option<f64>,
    pub squint_r: Option<f64>,
    pub eyes_arc: Option<f64>,
    pub eyes_slit: Option<f64>,
    pub ribbons: Option<f64>,
    pub cage: Option<f64>,
    pub sweep: Option<f64>,
    pub marks: Option<Vec<PoseMark>>,
}

impl From<Pose> for PartialPose {
    fn from(p: Pose) -> Self {
        Self {
            yaw: Some(p.yaw),
            pitch: Some(p.pitch),
            roll: Some(p.roll),
            lift: Some(p.lift),
            sx: Some(p.sx),
            sy: Some(p.sy),
            gaze_x: Some(p.gaze_x),
            gaze_y: Some(p.gaze_y),
            blink: Some(p.blink),
            squint_l: Some(p.squint_l),
            squint_r: Some(p.squint_r),
            eyes_arc: Some(p.eyes.arc),
            eyes_slit: Some(p.eyes.slit),
            ribbons: Some(p.ribbons),
            cage: Some(p.cage),
            sweep: Some(p.sweep),
            marks: Some(p.marks),
        }
    }
}

pub const BASE_YAW: f64 = -0.3;
pub const BASE_PITCH: f64 = 0.2;
pub const LOOK_YAW: f64 = 0.32;
pub const LOOK_PITCH: f64 = 0.18;
pub const LOOK_EYES: f64 = 0.7;

pub const DONE_TURN_S: f64 = 3.87;
pub const DONE_CYCLE_S: f64 = 6.2;
const DONE_SWEEPS: f64 = 9.0;
const DONE_DRAW_IN_S: f64 = 0.5;

const WORK_FIRST_S: f64 = 1.2;
const WORK_FIRST_JITTER_S: f64 = 1.2;
const WORK_GAP_S: f64 = 7.5;
const WORK_JITTER_S: f64 = 1.5;
const WORK_TURN_S: f64 = 1.5;
const WORK_EASE: f64 = 6.2;

const TAU: f64 = std::f64::consts::TAU;
const CELEBRATION_END_S: f64 = 3.79;
const CELEBRATION_SPEED: f64 = (DONE_SWEEPS * TAU + 0.5) / 2.4625;

/// FNV-1a 32-bit hash over UTF-16 code units, matching JS `hashString`.
pub fn hash_string(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for unit in s.encode_utf16() {
        h ^= unit as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// Stateless hash noise in [0, 1), matching JS `noise`.
pub fn noise(seed: u32, n: i32) -> f64 {
    let mut h = seed ^ (n as u32).wrapping_mul(0x9e37_79b1);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    (h as f64) / 4294967296.0
}

#[inline]
fn smooth(u: f64) -> f64 {
    let x = u.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline]
fn mix(a: f64, b: f64, k: f64) -> f64 {
    a + (b - a) * k
}

pub fn blink_at(seed: u32, t: f64) -> f64 {
    const SLOT: f64 = 4.2;
    const DUR: f64 = 0.19;
    let slot = (t / SLOT).floor() as i32;
    let mut closure = 0.0f64;
    for s in [slot - 1, slot] {
        let start = s as f64 * SLOT + 0.5 + noise(seed, s * 2) * 2.9;
        let double = noise(seed, s * 2 + 1) > 0.8;
        let starts: &[f64] = if double {
            &[start, start + 0.34]
        } else {
            &[start]
        };
        for &b in starts {
            let u = (t - b) / DUR;
            if u > 0.0 && u < 1.0 {
                closure = closure.max((std::f64::consts::PI * u).sin());
            }
        }
    }
    closure
}

pub fn wander_at(seed: u32, t: f64) -> [f64; 2] {
    const SLOT: f64 = 1.9;
    let s = (t / SLOT).floor() as i32;
    let target = |k: i32| -> [f64; 2] {
        if noise(seed, 1000 + k * 3) < 0.4 {
            return [0.0, 0.0];
        }
        [
            (noise(seed, 1001 + k * 3) * 2.0 - 1.0) * 0.6,
            (noise(seed, 1002 + k * 3) * 2.0 - 1.0) * 0.35,
        ]
    };
    let a = target(s - 1);
    let b = target(s);
    let e = smooth((t - s as f64 * SLOT) / 0.16);
    [a[0] + (b[0] - a[0]) * e, a[1] + (b[1] - a[1]) * e]
}

fn dart_at(seed: u32, t: f64) -> [f64; 2] {
    const SLOT: f64 = 0.62;
    let s = (t / SLOT).floor() as i32;
    let target = |k: i32| -> [f64; 2] {
        [
            (noise(seed, 2001 + k * 3) * 2.0 - 1.0) * 0.8,
            0.1 + noise(seed, 2002 + k * 3) * 0.5,
        ]
    };
    let a = target(s - 1);
    let b = target(s);
    let e = smooth((t - s as f64 * SLOT) / 0.12);
    [mix(a[0], b[0], e), mix(a[1], b[1], e)]
}

fn work_turn(seed: u32, age: f64) -> Option<f64> {
    let first = WORK_FIRST_S + WORK_FIRST_JITTER_S * noise(seed, 41);
    if age < first {
        return None;
    }
    let n = ((age - first) / WORK_GAP_S).floor() as i32;
    for k in [n, n - 1] {
        if k < 0 {
            continue;
        }
        let jitter = if k != 0 {
            WORK_JITTER_S * noise(seed, 60 + k)
        } else {
            0.0
        };
        let start = first + k as f64 * WORK_GAP_S + jitter;
        if age >= start && age < start + WORK_TURN_S {
            return Some(age - start);
        }
    }
    None
}

#[inline]
fn near(angle: f64) -> f64 {
    angle - TAU * js_round(angle / TAU)
}

fn celebration(t: f64) -> f64 {
    let v = CELEBRATION_SPEED;
    if t <= 0.0 {
        return 0.0;
    }
    if t < 0.24 {
        return -0.25 * (1.0 - (std::f64::consts::PI * t / 0.24).cos());
    }
    if t < 0.54 {
        return -0.5 + (v * (t - 0.24).powi(2)) / 0.6;
    }
    if t < 2.54 {
        return -0.5 + v * (t - 0.39);
    }
    if t < CELEBRATION_END_S {
        return -0.5 + v * 2.15 + (1.25 * v * (1.0 - (1.0 - (t - 2.54) / 1.25).powi(4))) / 4.0;
    }
    DONE_SWEEPS * TAU
}

pub struct StateContext<'a> {
    pub seed: u32,
    pub time: f64,
    pub t: f64,
    pub state_age: Option<f64>,
    pub mood: AvatarMood,
    pub reduced_motion: bool,
    pub live: f64,
    pub sway: f64,
    pub base: &'a Pose,
}

impl<'a> StateContext<'a> {
    pub fn wave(&self, period: f64, phase: f64) -> f64 {
        if self.reduced_motion {
            0.0
        } else {
            (TAU * self.t / period + phase).sin()
        }
    }

    pub fn rest(&self, pace: f64) -> Pose {
        let mut pose = self.base.clone();
        pose.yaw += 0.07 * self.sway * self.wave(6.1 * pace, 0.0);
        pose.pitch += 0.04 * self.sway * self.wave(4.7 * pace, 1.0);
        pose.roll = 1.6 * self.wave(5.3 * pace, 2.0);
        pose.lift = if self.reduced_motion {
            0.0
        } else {
            -0.45 * (1.0 - (TAU * self.t / (3.4 * pace)).cos())
        };
        let breath = self.wave(3.4 * pace, -std::f64::consts::FRAC_PI_2);
        pose.sy = 1.0 + 0.012 * breath;
        pose.sx = 1.0 - 0.008 * breath;
        if !self.reduced_motion {
            pose.blink = blink_at(self.seed, self.t);
            let [gx, gy] = wander_at(self.seed, self.t);
            pose.gaze_x = gx;
            pose.gaze_y = gy;
        }
        pose
    }
}

pub trait AvatarStateDefinition: Send + Sync {
    fn id(&self) -> &str;
    fn pose(&self, ctx: &StateContext<'_>) -> PartialPose;
    fn start_age(&self) -> f64 {
        0.0
    }
}

pub fn builtin_start_age(state: AvatarState) -> f64 {
    match state {
        AvatarState::Done => DONE_TURN_S,
        _ => 0.0,
    }
}

pub fn state_start_age(state: &StateInput) -> f64 {
    match state {
        StateInput::BuiltIn(s) => builtin_start_age(*s),
        StateInput::Custom(c) => {
            let a = c.start_age();
            if a.is_finite() { a.max(0.0) } else { 0.0 }
        }
    }
}

fn builtin_pose(state: AvatarState, ctx: &StateContext<'_>) -> PartialPose {
    match state {
        AvatarState::Idle => {
            if ctx.mood != AvatarMood::Happy {
                return ctx.rest(1.0).into();
            }
            let mut pose = ctx.base.clone();
            let period = 0.92;
            let p = if ctx.reduced_motion {
                0.5
            } else {
                ((ctx.t % period) + period) % period / period
            };
            let air = 4.0 * p * (1.0 - p);
            let land = if ctx.reduced_motion {
                0.0
            } else {
                (1.0 - p.min(1.0 - p) / 0.12).clamp(0.0, 1.0)
            };
            pose.lift = if ctx.reduced_motion { 0.0 } else { -3.2 * air };
            pose.sy = 1.0 - 0.09 * land + 0.03 * air * ctx.live;
            pose.sx = 1.0 + 0.07 * land - 0.015 * air * ctx.live;
            pose.roll = 4.5 * ctx.wave(period * 2.0, 0.0);
            pose.yaw += 0.1 * ctx.wave(period * 2.0, 0.6);
            pose.into()
        }
        AvatarState::Thinking => {
            let mut pose = ctx.base.clone();
            pose.yaw += 0.12 + 0.05 * ctx.sway * ctx.wave(7.3, 0.0);
            pose.pitch += 0.08;
            pose.roll = -5.0 + 1.4 * ctx.wave(4.1, 0.0);
            pose.lift = -0.5 * (1.0 - (TAU * ctx.t / 5.2).cos()) * ctx.live;
            pose.gaze_x = 0.55 + 0.3 * ctx.wave(5.6, 0.0);
            pose.gaze_y = -0.8;
            pose.squint_l = 0.22;
            pose.squint_r = 0.32 + 0.1 * ctx.wave(3.1, 0.0);
            if !ctx.reduced_motion {
                pose.blink = blink_at(ctx.seed, ctx.t * 0.7);
            }
            pose.marks = vec![PoseMark {
                mark: dots_mark(),
                weight: 1.0,
            }];
            pose.into()
        }
        AvatarState::Working => {
            let mut pose = ctx.base.clone();
            let beat = ctx.wave(0.7, 0.0);
            pose.yaw += 0.08 * ctx.sway * ctx.wave(2.3, 0.4);
            pose.pitch -= 0.05;
            pose.roll = 3.0 + 0.6 * beat;
            pose.lift = -0.3 * (0.5 + 0.5 * beat) * ctx.live;
            pose.sy = 0.99 - 0.008 * beat;
            pose.sx = 1.005 + 0.005 * beat;
            pose.squint_l = 0.25;
            pose.squint_r = 0.25;
            if ctx.reduced_motion {
                pose.gaze_x = 0.15;
                pose.gaze_y = 0.3;
            } else {
                let [gx, gy] = dart_at(ctx.seed, ctx.t);
                pose.gaze_x = gx;
                pose.gaze_y = gy;
                pose.blink = blink_at(ctx.seed, ctx.t * 1.3);
            }
            let age = ctx
                .state_age
                .filter(|v| v.is_finite())
                .map(|v| v.max(0.0))
                .unwrap_or_else(|| ctx.time.max(0.0));
            let into = if ctx.reduced_motion {
                None
            } else {
                work_turn(ctx.seed, age)
            };
            if let Some(into) = into {
                let e = WORK_EASE * into;
                let turn = TAU * (1.0 - (1.0 + e) * (-e).exp());
                let swell = (turn / 2.0).sin();
                pose.ribbons =
                    (into / 0.16).clamp(0.0, 1.0) * ((WORK_TURN_S - into) / 0.5).clamp(0.0, 1.0);
                pose.sweep = turn;
                pose.yaw += 0.22 * swell;
                pose.roll += 3.0 * swell;
                pose.lift -= 1.2 * swell;
                pose.gaze_x = (pose.gaze_x * (1.0 - swell) - 0.85 * turn.sin()).clamp(-1.0, 1.0);
                pose.gaze_y = pose.gaze_y * (1.0 - swell) - 0.3 * swell;
            }
            pose.into()
        }
        AvatarState::Waiting => {
            let mut pose = ctx.base.clone();
            let p = if ctx.reduced_motion {
                0.0
            } else {
                ((ctx.t % 6.5) + 6.5) % 6.5 / 6.5
            };
            let sigh = (TAU * (p / 0.33).clamp(0.0, 1.0)).sin();
            pose.yaw += 0.04 * ctx.sway * ctx.wave(7.4, 0.0);
            pose.pitch += 0.02 + 0.03 * sigh;
            pose.roll = 7.0 + 1.2 * ctx.wave(6.4, 2.0);
            pose.lift = -0.3 * (1.0 - (TAU * ctx.t / 6.5).cos()) * ctx.live;
            pose.sy = 1.0 + 0.025 * sigh;
            pose.sx = 1.0 - 0.012 * sigh;
            pose.gaze_x = 0.5 + 0.15 * ctx.wave(8.2, 0.0);
            pose.gaze_y = 0.1;
            pose.eyes = EyeLook {
                arc: ctx.base.eyes.arc,
                slit: 1.0 - ctx.base.eyes.arc,
            };
            if !ctx.reduced_motion {
                pose.blink = blink_at(ctx.seed, ctx.t * 0.6);
            }
            pose.into()
        }
        AvatarState::Blocked => PartialPose {
            sy: Some(1.02),
            sx: Some(0.99),
            marks: Some(vec![PoseMark {
                mark: bang_mark(),
                weight: 1.0,
            }]),
            ..Default::default()
        },
        AvatarState::Done => {
            let mut pose = ctx.rest(1.25);
            let age = if !ctx.reduced_motion {
                ctx.state_age
                    .filter(|v| v.is_finite())
                    .map(|v| v.max(0.0))
                    .unwrap_or(DONE_TURN_S)
            } else {
                DONE_TURN_S
            };
            let length = DONE_CYCLE_S * (1.0 + 0.15 * noise(ctx.seed, 31));
            let cycle = (age / length).floor();
            let since = age - cycle * length;
            if since < DONE_TURN_S {
                let swell = (std::f64::consts::PI * since / DONE_TURN_S).sin();
                let way = if (cycle as i64) % 2 != 0 { -1.0 } else { 1.0 };
                let sweep = celebration(since) * way;
                pose.yaw += near(sweep / 3.0);
                pose.lift -= 2.2 * swell;
                pose.sy += 0.04 * swell;
                pose.ribbons = (since / 0.1).clamp(0.0, 1.0)
                    * ((DONE_TURN_S - since) / DONE_DRAW_IN_S).clamp(0.0, 1.0);
                pose.cage = 1.0;
                pose.sweep = way * celebration(since).max(0.0);
            }
            pose.into()
        }
    }
}

pub fn resolve_look(
    state: Option<AvatarState>,
    mood: Option<AvatarMood>,
    motion: Option<AvatarMotion>,
) -> (AvatarState, AvatarMood) {
    let st = state.unwrap_or(match motion {
        Some(AvatarMotion::Thinking) => AvatarState::Thinking,
        _ => AvatarState::Idle,
    });
    let md = mood.unwrap_or(match motion {
        Some(AvatarMotion::Happy) => AvatarMood::Happy,
        _ => AvatarMood::Neutral,
    });
    (st, md)
}

pub fn look_of(
    state: Option<&StateInput>,
    mood: Option<AvatarMood>,
    motion: Option<AvatarMotion>,
) -> (StateInput, AvatarMood) {
    let named_mood = mood.unwrap_or(match motion {
        Some(AvatarMotion::Happy) => AvatarMood::Happy,
        _ => AvatarMood::Neutral,
    });
    let resolved_state = match state {
        Some(s) => s.clone(),
        None => StateInput::BuiltIn(match motion {
            Some(AvatarMotion::Thinking) => AvatarState::Thinking,
            _ => AvatarState::Idle,
        }),
    };
    (resolved_state, named_mood)
}

#[derive(Debug, Clone)]
pub struct PoseInput {
    pub seed: u32,
    pub time: f64,
    pub state: Option<StateInput>,
    pub mood: Option<AvatarMood>,
    pub motion: Option<AvatarMotion>,
    pub state_age: Option<f64>,
    pub gaze: Option<GazeTarget>,
    pub reduced_motion: bool,
    pub view: Option<ViewRotation>,
    pub blend: Option<AvatarMotionBlend>,
}

pub fn blend_poses(a: &Pose, b: &Pose, t: f64) -> Pose {
    let k = t.clamp(0.0, 1.0);
    let m = |x: f64, y: f64| mix(x, y, k);
    let sweep = if a.ribbons > 0.0 && b.ribbons > 0.0 {
        m(a.sweep, b.sweep)
    } else if a.ribbons > 0.0 {
        a.sweep
    } else {
        b.sweep
    };
    let cage = if a.ribbons > 0.0 && b.ribbons > 0.0 {
        m(a.cage, b.cage)
    } else if a.ribbons > 0.0 {
        a.cage
    } else {
        b.cage
    };
    Pose {
        yaw: m(a.yaw, b.yaw),
        pitch: m(a.pitch, b.pitch),
        roll: m(a.roll, b.roll),
        lift: m(a.lift, b.lift),
        sx: m(a.sx, b.sx),
        sy: m(a.sy, b.sy),
        gaze_x: m(a.gaze_x, b.gaze_x),
        gaze_y: m(a.gaze_y, b.gaze_y),
        blink: m(a.blink, b.blink),
        squint_l: m(a.squint_l, b.squint_l),
        squint_r: m(a.squint_r, b.squint_r),
        eyes: EyeLook {
            arc: m(a.eyes.arc, b.eyes.arc),
            slit: m(a.eyes.slit, b.eyes.slit),
        },
        ribbons: m(a.ribbons, b.ribbons),
        cage,
        sweep,
        marks: blend_marks(&a.marks, &b.marks, m),
    }
}

fn laid(base: &Pose, given: PartialPose) -> Pose {
    let n = |v: Option<f64>, or: f64| v.filter(|x| x.is_finite()).unwrap_or(or);
    Pose {
        yaw: n(given.yaw, base.yaw),
        pitch: n(given.pitch, base.pitch),
        roll: n(given.roll, base.roll),
        lift: n(given.lift, base.lift),
        sx: n(given.sx, base.sx),
        sy: n(given.sy, base.sy),
        gaze_x: n(given.gaze_x, base.gaze_x),
        gaze_y: n(given.gaze_y, base.gaze_y),
        blink: n(given.blink, base.blink),
        squint_l: n(given.squint_l, base.squint_l),
        squint_r: n(given.squint_r, base.squint_r),
        eyes: EyeLook {
            arc: n(given.eyes_arc, base.eyes.arc),
            slit: n(given.eyes_slit, base.eyes.slit),
        },
        ribbons: n(given.ribbons, base.ribbons),
        cage: n(given.cage, base.cage),
        sweep: n(given.sweep, base.sweep),
        marks: match given.marks {
            Some(ms) => sanitize_pose_marks(ms),
            None => base.marks.clone(),
        },
    }
}

fn state_pose(input: &PoseInput) -> Pose {
    let (state, mood) = look_of(input.state.as_ref(), input.mood, input.motion);
    let t = if input.reduced_motion {
        0.0
    } else {
        input.time + noise(input.seed, 7) * 10.0
    };
    let given = input.gaze.and_then(|g| {
        if g.x.is_finite() && g.y.is_finite() {
            Some([g.x.clamp(-1.0, 1.0), g.y.clamp(-1.0, 1.0)])
        } else {
            None
        }
    });
    let weight = if given.is_some() {
        input
            .gaze
            .and_then(|g| g.weight)
            .filter(|w| w.is_finite())
            .map(|w| w.clamp(0.0, 1.0))
            .unwrap_or(1.0)
    } else {
        0.0
    };

    let base = Pose {
        yaw: BASE_YAW,
        pitch: BASE_PITCH,
        roll: 0.0,
        lift: 0.0,
        sx: 1.0,
        sy: 1.0,
        gaze_x: 0.0,
        gaze_y: 0.0,
        blink: 0.0,
        squint_l: 0.0,
        squint_r: 0.0,
        eyes: EyeLook {
            arc: if mood == AvatarMood::Happy { 1.0 } else { 0.0 },
            slit: 0.0,
        },
        ribbons: 0.0,
        cage: 0.0,
        sweep: 0.0,
        marks: Vec::new(),
    };
    let ctx = StateContext {
        seed: input.seed,
        time: input.time,
        t,
        state_age: input.state_age,
        mood,
        reduced_motion: input.reduced_motion,
        live: if input.reduced_motion { 0.0 } else { 1.0 },
        sway: 1.0 - 0.7 * weight,
        base: &base,
    };
    let partial = match &state {
        StateInput::BuiltIn(s) => builtin_pose(*s, &ctx),
        StateInput::Custom(c) => c.pose(&ctx),
    };
    let mut pose = laid(&base, partial);

    if let Some([gx, gy]) = given
        && weight > 0.0
    {
        let share = if input.reduced_motion { 1.0 } else { LOOK_EYES };
        let follow = weight * (1.0 - pose.eyes.arc);
        pose.gaze_x = mix(pose.gaze_x, gx * share, follow);
        pose.gaze_y = mix(pose.gaze_y, gy * share, follow);
        if !input.reduced_motion {
            pose.yaw += weight * (gx * LOOK_YAW - BASE_YAW);
            pose.pitch += weight * (-gy * LOOK_PITCH - BASE_PITCH / 2.0);
        }
    }
    if let Some(v) = input.view
        && v.yaw.is_finite()
        && v.pitch.is_finite()
    {
        pose.yaw += v.yaw;
        pose.pitch += v.pitch;
    }
    pose
}

pub fn compute_pose(input: &PoseInput) -> Pose {
    let pose = state_pose(input);
    let Some(ref blend) = input.blend else {
        return pose;
    };
    if !(blend.t < 1.0) {
        return pose;
    }
    let (from_state, from_mood, from_motion, from_age, from_blend) = match &blend.from {
        BlendFrom::Legacy(m) => (None, None, Some(*m), None, None),
        BlendFrom::State(s) => (
            s.state.clone(),
            s.mood,
            s.motion,
            s.age,
            s.blend.as_deref().cloned(),
        ),
    };
    let (cur_st, _) = look_of(input.state.as_ref(), input.mood, input.motion);
    let (prev_st, _) = look_of(from_state.as_ref(), from_mood, from_motion);
    let state_age = if prev_st.id() == cur_st.id() {
        input.state_age
    } else {
        from_age
    };
    let before = compute_pose(&PoseInput {
        seed: input.seed,
        time: input.time,
        state: from_state,
        mood: from_mood,
        motion: from_motion,
        state_age,
        gaze: input.gaze,
        reduced_motion: input.reduced_motion,
        view: input.view,
        blend: from_blend,
    });
    let t = if blend.t.is_finite() { blend.t } else { 1.0 };
    blend_poses(&before, &pose, t)
}
