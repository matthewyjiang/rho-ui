//! Cursor following pure state machine. Matches Open Bot Avatar's follow.ts.

use crate::types::GazeTarget;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FollowState {
    pub x: f64,
    pub y: f64,
    pub attention: f64,
}

pub const REST: FollowState = FollowState {
    x: 0.0,
    y: 0.0,
    attention: 0.0,
};

const TAU: f64 = 0.12;
const ATTEND_TAU: f64 = 0.3;
const REACH: f64 = 1.0;
const MIN_SIZE: f64 = 160.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

pub fn pointer_gaze(pointer: [f64; 2], box_: Rect, origin: Option<[f64; 2]>) -> [f64; 2] {
    let [ox, oy] = origin.unwrap_or([0.5, 0.5]);
    let reach = box_.width.max(box_.height).max(MIN_SIZE) * REACH;
    let dx = (pointer[0] - (box_.left + box_.width * ox)) / reach;
    let dy = (pointer[1] - (box_.top + box_.height * oy)) / reach;
    let m = dx.hypot(dy);
    if !m.is_finite() || m < 1e-9 {
        return [0.0, 0.0];
    }
    let k = m.tanh() / m;
    [dx * k, dy * k]
}

pub fn follow_step(
    state: FollowState,
    target: Option<[f64; 2]>,
    dt: f64,
    reduced: bool,
) -> (FollowState, bool) {
    let goal = match target {
        Some([x, y]) => FollowState {
            x,
            y,
            attention: 1.0,
        },
        None => REST,
    };
    let step = dt.clamp(0.0, 0.1);
    let ease = |tau: f64| {
        if reduced {
            1.0
        } else {
            1.0 - (-step / tau).exp()
        }
    };
    let k = ease(if target.is_some() { TAU } else { ATTEND_TAU });
    let next = FollowState {
        x: state.x + (goal.x - state.x) * k,
        y: state.y + (goal.y - state.y) * k,
        attention: state.attention + (goal.attention - state.attention) * ease(ATTEND_TAU),
    };
    let moving = (goal.x - next.x).abs() > 0.002
        || (goal.y - next.y).abs() > 0.002
        || (goal.attention - next.attention).abs() > 0.002;
    (if moving { next } else { goal }, moving)
}

pub fn follow_gaze(state: FollowState) -> Option<GazeTarget> {
    let a = state.attention.clamp(0.0, 1.0);
    if a > 0.0 {
        Some(GazeTarget {
            x: state.x,
            y: state.y,
            weight: Some(a * a * (3.0 - 2.0 * a)),
        })
    } else {
        None
    }
}
