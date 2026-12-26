//! State and mood transition easing helpers. Matches Open Bot Avatar's mood.ts.

use crate::types::{AvatarMotionBlend, BlendFrom, MoodState};

pub const MOOD_MS: f64 = 420.0;

fn smooth(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

pub fn mood_progress(elapsed_ms: f64) -> f64 {
    smooth(elapsed_ms / MOOD_MS)
}

pub fn settle_mood(state: MoodState, share: f64, depth: usize) -> MoodState {
    let Some(b) = state.blend else {
        return state;
    };
    let settled = MoodState {
        state: state.state,
        mood: state.mood,
        motion: state.motion,
        age: state.age,
        blend: None,
    };
    let rest = share * (1.0 - b.t);
    if rest < 0.02 || depth >= 3 {
        return settled;
    }
    let from = match b.from {
        BlendFrom::Legacy(m) => BlendFrom::Legacy(m),
        BlendFrom::State(s) => BlendFrom::State(settle_mood(s, rest, depth + 1)),
    };
    MoodState {
        blend: Some(Box::new(AvatarMotionBlend { from, t: b.t })),
        ..settled
    }
}
