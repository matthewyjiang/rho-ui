pub mod dye;
pub mod mesh;

pub use dye::{DYE_RAMP_RANGE, DYE_RAMP_SIZE, dye_ramp};
pub use mesh::{
    FluffyDetail, FluffyMesh, IndexRange, MeshOptions, ROOT_PASSES, STEP, build_mesh,
    fluffy_detail, roots_in,
};
