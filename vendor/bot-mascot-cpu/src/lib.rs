//! CPU ports of bot-mascot's material passes.
use bot_mascot_render::flat;
mod coat;
pub mod fluffy;
pub mod glass;
mod lens;
mod paint;
pub mod shape;
pub mod socket;
pub use coat::{Coat, Look, Quality};
pub use lens::CpuGlass;
