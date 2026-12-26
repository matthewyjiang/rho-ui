//! Clean-room Rust implementation of the Open Bot Avatar (oba) core engine.

pub mod animator;
pub mod color;
pub mod contour;
pub mod distance;
pub mod effects;
pub mod examples;
pub mod eyes;
pub mod features;
pub mod follow;
pub mod marks;
pub mod mood;
pub mod motion;
pub mod path;
pub mod render;
pub mod seams;
pub mod silhouette;
pub mod types;
pub mod validate;
pub mod volume;

pub use animator::{Animator, AnimatorInput, AnimatorStep};
pub use color::{
    DARK_INK, LIGHT_INK, Rgb, auto_eye_color, contrast, luminance, mix, oklch, parse_hex, shade,
    tint, to_hex, to_oklch,
};
pub use examples::{examples, get_example};
pub use features::{MouthShape, SurfacePaint};
pub use follow::{FollowState, REST, Rect, follow_gaze, follow_step, pointer_gaze};
pub use marks::{AvatarMark, MarkContext, MarkPart, PoseMark, bang_mark, dots_mark};
pub use mood::{MOOD_MS, mood_progress, settle_mood};
pub use motion::{
    AvatarStateDefinition, BASE_PITCH, BASE_YAW, DONE_CYCLE_S, DONE_TURN_S, EyeLook, PartialPose,
    Pose, PoseInput, StateContext, blend_poses, compute_pose, hash_string, noise, resolve_look,
};
pub use render::{
    AvatarExtent, AvatarFrame, DEFAULT_COLOR, DEFAULT_DEPTH, DEFAULT_EYE_COLOR, EyeMark, FramePath,
    FrameShape, FrameSurface, Matrix, PreparedAvatar, RibbonGradient, SceneEye, SceneFrame,
    SurfaceEye, ViewBasis, avatar_extent, avatar_frame, live_frame, prepared_volume,
    render_avatar_scene, render_avatar_svg, scene_frame,
};
pub use silhouette::Silhouette;
pub use types::{
    AvatarBody, AvatarDefinition, AvatarDetail, AvatarDetails, AvatarEyes, AvatarFeature,
    AvatarMood, AvatarMotion, AvatarMotionBlend, AvatarMouth, AvatarState, BlendFrom, Box2D,
    GazeTarget, MoodState, RenderOptions, StateInput, ValidationResult, ViewRotation,
};
pub use validate::{validate_avatar, validate_avatar_value};
pub use volume::{
    EyePlane, FaceRoom, PartKind, SliceAxis, Volume, VolumePart, VolumeSlice, build_volume,
    face_room,
};
