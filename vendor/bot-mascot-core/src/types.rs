//! Core types for the avatar definition (Open Bot Avatar contract v1, and v2 with details) and
//! renderer options.

use crate::motion::AvatarStateDefinition;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AvatarEyes {
    pub x: f64,
    pub y: f64,
    pub spacing: f64,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvatarBody {
    pub path: String,
}

/// The palette entry, and feature fill, that stands for the body's own color.
pub const BODY_FILL: &str = "body";

/// A colored shape on the body's front surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvatarFeature {
    pub id: String,
    pub path: String,
    /// A palette name, or `body`.
    pub fill: String,
    /// How far it stands out from what it sits on, in viewBox units.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub raise: f64,
}

/// A mouth the engine draws and animates with the mood, like the eyes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AvatarMouth {
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

/// What a v2 definition adds to v1. The body and eyes are a complete avatar without it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AvatarDetails {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub palette: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<AvatarFeature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouth: Option<AvatarMouth>,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvatarDefinition {
    pub version: u8,
    pub id: String,
    pub name: String,
    pub body: AvatarBody,
    pub eyes: AvatarEyes,
    #[serde(flatten)]
    pub details: AvatarDetails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AvatarState {
    #[default]
    Idle,
    Thinking,
    Working,
    Waiting,
    Blocked,
    Done,
}

impl AvatarState {
    pub const ALL: &'static [AvatarState] = &[
        AvatarState::Idle,
        AvatarState::Thinking,
        AvatarState::Working,
        AvatarState::Waiting,
        AvatarState::Blocked,
        AvatarState::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            AvatarState::Idle => "idle",
            AvatarState::Thinking => "thinking",
            AvatarState::Working => "working",
            AvatarState::Waiting => "waiting",
            AvatarState::Blocked => "blocked",
            AvatarState::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "idle" => Some(AvatarState::Idle),
            "thinking" => Some(AvatarState::Thinking),
            "working" => Some(AvatarState::Working),
            "waiting" => Some(AvatarState::Waiting),
            "blocked" => Some(AvatarState::Blocked),
            "done" => Some(AvatarState::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AvatarMood {
    #[default]
    Neutral,
    Happy,
}

impl AvatarMood {
    pub const ALL: &'static [AvatarMood] = &[AvatarMood::Neutral, AvatarMood::Happy];

    pub fn as_str(self) -> &'static str {
        match self {
            AvatarMood::Neutral => "neutral",
            AvatarMood::Happy => "happy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "neutral" => Some(AvatarMood::Neutral),
            "happy" => Some(AvatarMood::Happy),
            _ => None,
        }
    }
}

/// Legacy single motion option (`idle`, `thinking`, `happy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AvatarMotion {
    Idle,
    Thinking,
    Happy,
}

impl AvatarMotion {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "idle" => Some(AvatarMotion::Idle),
            "thinking" => Some(AvatarMotion::Thinking),
            "happy" => Some(AvatarMotion::Happy),
            _ => None,
        }
    }
}

/// Either one of the 6 built-in states or a custom host state definition.
#[derive(Clone)]
pub enum StateInput {
    BuiltIn(AvatarState),
    Custom(Arc<dyn AvatarStateDefinition>),
}

impl std::fmt::Debug for StateInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateInput::BuiltIn(s) => f.debug_tuple("BuiltIn").field(s).finish(),
            StateInput::Custom(c) => f.debug_tuple("Custom").field(&c.id()).finish(),
        }
    }
}

impl From<AvatarState> for StateInput {
    fn from(s: AvatarState) -> Self {
        StateInput::BuiltIn(s)
    }
}

impl StateInput {
    pub fn id(&self) -> &str {
        match self {
            StateInput::BuiltIn(s) => s.as_str(),
            StateInput::Custom(c) => c.id(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MoodState {
    pub state: Option<StateInput>,
    pub mood: Option<AvatarMood>,
    pub motion: Option<AvatarMotion>,
    pub age: Option<f64>,
    pub blend: Option<Box<AvatarMotionBlend>>,
}

#[derive(Debug, Clone)]
pub enum BlendFrom {
    Legacy(AvatarMotion),
    State(MoodState),
}

#[derive(Debug, Clone)]
pub struct AvatarMotionBlend {
    pub from: BlendFrom,
    pub t: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewRotation {
    pub yaw: f64,
    pub pitch: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GazeTarget {
    pub x: f64,
    pub y: f64,
    pub weight: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Box2D {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Whether a v2 definition's features and mouth are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AvatarDetail {
    #[default]
    Full,
    /// Body and eyes only.
    Simple,
}

impl AvatarDetail {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "full" => Some(AvatarDetail::Full),
            "simple" => Some(AvatarDetail::Simple),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    pub color: Option<String>,
    pub eye_color: Option<String>,
    pub size: Option<f64>,
    pub depth: Option<f64>,
    pub view: Option<ViewRotation>,
    pub time: Option<f64>,
    pub gaze: Option<GazeTarget>,
    pub state: Option<StateInput>,
    pub mood: Option<AvatarMood>,
    pub motion: Option<AvatarMotion>,
    pub state_age: Option<f64>,
    pub motion_blend: Option<AvatarMotionBlend>,
    pub reduced_motion: bool,
    pub detail: AvatarDetail,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValidationResult {
    Ok(AvatarDefinition),
    Err(Vec<String>),
}

impl ValidationResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, ValidationResult::Ok(_))
    }

    pub fn ok_value(self) -> Result<AvatarDefinition, Vec<String>> {
        match self {
            ValidationResult::Ok(v) => Ok(v),
            ValidationResult::Err(e) => Err(e),
        }
    }
}
