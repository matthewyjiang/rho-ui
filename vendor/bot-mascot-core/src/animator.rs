//! Per-avatar stateful animator: eases gaze follow and state/mood transitions between frames.
//! Matches Open Bot Avatar's animator.ts.

use crate::follow::{FollowState, REST, follow_gaze, follow_step};
use crate::mood::{mood_progress, settle_mood};
use crate::motion::{look_of, state_start_age};
use crate::types::{
    AvatarMood, AvatarMotion, AvatarMotionBlend, BlendFrom, GazeTarget, MoodState, StateInput,
};

#[derive(Debug, Clone)]
pub struct AnimatorInput {
    pub now: f64,
    pub state: Option<StateInput>,
    pub mood: Option<AvatarMood>,
    pub motion: Option<AvatarMotion>,
    pub target: Option<[f64; 2]>,
    pub hold: bool,
    pub reduced_motion: bool,
}

#[derive(Debug, Clone)]
pub struct AnimatorStep {
    pub gaze: Option<GazeTarget>,
    pub motion_blend: Option<AvatarMotionBlend>,
    pub state_age: f64,
    pub moving: bool,
}

struct ShownState {
    state: StateInput,
    mood: AvatarMood,
    blend: Option<AvatarMotionBlend>,
    since: f64,
    began: f64,
}

#[derive(Default)]
pub struct Animator {
    follow: Option<FollowState>,
    last: Option<f64>,
    shown: Option<ShownState>,
}

impl Animator {
    pub fn new() -> Self {
        Self {
            follow: Some(REST),
            last: None,
            shown: None,
        }
    }

    pub fn reset(&mut self) {
        self.follow = Some(REST);
        self.last = None;
        self.shown = None;
    }

    pub fn step(&mut self, input: &AnimatorInput) -> AnimatorStep {
        let dt = match self.last {
            None => 0.0,
            Some(prev) => (input.now - prev) / 1000.0,
        };
        self.last = Some(input.now);
        let mut follow = self.follow.unwrap_or(REST);
        let mut moving = false;
        if !input.hold {
            let (next, m) = follow_step(follow, input.target, dt, input.reduced_motion);
            follow = next;
            moving = m;
        }
        self.follow = Some(follow);

        let (state, mood) = look_of(input.state.as_ref(), input.mood, input.motion);
        let same = self
            .shown
            .as_ref()
            .is_some_and(|sh| state.id() == sh.state.id());
        if let Some(sh) = self.shown.as_mut()
            && same
        {
            sh.state = state.clone();
        }
        if let Some(sh) = self.shown.take() {
            if !same || mood != sh.mood {
                let before = MoodState {
                    state: Some(sh.state),
                    mood: Some(sh.mood),
                    motion: None,
                    age: Some((input.now - sh.began) / 1000.0),
                    blend: sh.blend.map(|b| {
                        Box::new(AvatarMotionBlend {
                            from: b.from,
                            t: mood_progress(input.now - sh.since),
                        })
                    }),
                };
                self.shown = Some(ShownState {
                    state: state.clone(),
                    mood,
                    blend: if input.reduced_motion {
                        None
                    } else {
                        Some(AvatarMotionBlend {
                            from: BlendFrom::State(settle_mood(before, 1.0, 0)),
                            t: 0.0,
                        })
                    },
                    since: input.now,
                    began: if same { sh.began } else { input.now },
                });
            } else {
                self.shown = Some(sh);
            }
        }
        if self.shown.is_none() {
            let start_age = state_start_age(&state);
            self.shown = Some(ShownState {
                state,
                mood,
                blend: None,
                since: input.now,
                began: input.now - start_age * 1000.0,
            });
        }
        let sh = self.shown.as_mut().unwrap();
        let t = if input.reduced_motion {
            1.0
        } else {
            mood_progress(input.now - sh.since)
        };
        let motion_blend = if let Some(ref b) = sh.blend
            && t < 1.0
        {
            Some(AvatarMotionBlend {
                from: b.from.clone(),
                t,
            })
        } else {
            sh.blend = None;
            None
        };
        let has_blend = motion_blend.is_some();
        AnimatorStep {
            gaze: follow_gaze(follow),
            motion_blend,
            state_age: (input.now - sh.began) / 1000.0,
            moving: moving || has_blend,
        }
    }
}
