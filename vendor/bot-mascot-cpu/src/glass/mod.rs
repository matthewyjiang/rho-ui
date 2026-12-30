pub mod sdf;

pub use sdf::{
    BakedVolume3D, GRID_HI, GRID_LO, SdfOptions, bake_volume_3d, bake_volume_3d_with, f32_to_f16,
};

/// Which ray-marched look a `GlassRenderer` draws. Both share the SDF bake, bind layout,
/// uniforms and eye-socket tiles; only the shader and the SDF tuning differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassStyle {
    Glass { tint: bool },
    Metal,
}

impl GlassStyle {
    /// Metal: crisp machined bevels, tight weld fillets and a subtle convex crown.
    pub fn sdf_options(self) -> SdfOptions {
        match self {
            GlassStyle::Glass { .. } => SdfOptions::default(),
            GlassStyle::Metal => SdfOptions {
                join_k: 0.78,
                bevel_smooth: 0.20,
                crown_slope: 0.075,
                dome_height: 0.22,
                smooth_passes: 2,
                smooth_weight: 0.11,
            },
        }
    }
}
