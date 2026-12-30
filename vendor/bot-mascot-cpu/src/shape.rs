//! Shared shape abstraction for 3D materials (body Volume or state mark Capsule).

use bot_mascot_core::Volume;
use bot_mascot_core::path::Bounds;

#[derive(Debug, Clone)]
pub struct Capsule {
    pub bounds: Bounds,
    pub radius: f64,
}

#[derive(Debug, Clone)]
pub enum MaterialShape<'a> {
    Volume(&'a Volume),
    Capsule(Capsule),
}

impl<'a> MaterialShape<'a> {
    pub fn bounds(&self) -> Bounds {
        match self {
            MaterialShape::Volume(v) => v.bounds,
            MaterialShape::Capsule(c) => c.bounds,
        }
    }

    pub fn half_depth(&self) -> f64 {
        match self {
            MaterialShape::Capsule(c) => c.radius,
            MaterialShape::Volume(v) => {
                v.parts.iter().map(|p| p.depth / 2.0).fold(0.5f64, f64::max) + v.max_relief()
            }
        }
    }

    pub fn eye_z(&self) -> &[f64] {
        match self {
            MaterialShape::Volume(v) => &v.eye_z,
            MaterialShape::Capsule(_) => &[],
        }
    }
}
