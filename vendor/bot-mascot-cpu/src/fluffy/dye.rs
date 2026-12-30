//! Fluffy coat OKLCH dye ramp. Matches Open Bot Avatar's dom/fluffy/dye.ts.

use bot_mascot_core::color::{Rgb, oklch, to_oklch};

pub const DYE_RAMP_SIZE: usize = 96;
pub const DYE_RAMP_RANGE: f64 = 2.4;

fn shoulder(distance: f64, room: f64) -> f64 {
    let knee = room / 2.0;
    if distance <= knee {
        distance
    } else {
        room - knee * ((knee - distance) / knee).exp()
    }
}

fn smoothstep(low: f64, high: f64, value: f64) -> f64 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn js_round_u8(v: f64) -> u8 {
    (v.clamp(0.0, 255.0) + 0.5).floor() as u8
}

/// The 96x1 RGBA dye ramp for a body color.
pub fn dye_ramp(rgb: Rgb) -> Vec<u8> {
    let [lightness, chroma, hue] = to_oklch(rgb);
    let yellow = (1.0 - smoothstep(22.0, 32.0, (hue - 90.0).abs()))
        * smoothstep(0.025, 0.085, chroma)
        * smoothstep(0.54, 0.75, lightness);
    let value = rgb[0].max(rgb[1]).max(rgb[2]);
    let dye = [
        if value != 0.0 { rgb[0] / value } else { 1.0 },
        if value != 0.0 { rgb[1] / value } else { 1.0 },
        if value != 0.0 { rgb[2] / value } else { 1.0 },
    ];
    let weakest = dye[0].min(dye[1]).min(dye[2]);
    let peak = [
        255.0 * (dye[0] + (1.0 - dye[0]) * (0.16 + 0.84 * (dye[0] - weakest))),
        255.0 * (dye[1] + (1.0 - dye[1]) * (0.16 + 0.84 * (dye[1] - weakest))),
        255.0 * (dye[2] + (1.0 - dye[2]) * (0.16 + 0.84 * (dye[2] - weakest))),
    ];
    let [peak_lightness, _, _] = to_oklch(peak);
    let mid = 0.16f64.max(lightness.min(peak_lightness - 0.025));
    let mid_chroma = chroma * (mid / lightness.max(0.001)).min(1.0);
    let headroom = peak_lightness - mid;
    let mut row = vec![0u8; DYE_RAMP_SIZE * 4];
    let yellow_byte = js_round_u8(255.0 * yellow);
    for i in 0..DYE_RAMP_SIZE {
        let exposure = ((i as f64 + 0.5) * DYE_RAMP_RANGE) / DYE_RAMP_SIZE as f64;
        let delta = 0.82 * (exposure.cbrt() - 1.0);
        let l = if delta < 0.0 {
            mid - shoulder(-delta, mid)
        } else {
            mid + shoulder(delta, headroom)
        };
        let [r, g, b] = oklch(l, mid_chroma * (l / mid).min(1.0), hue);
        let o = i * 4;
        row[o] = js_round_u8(r);
        row[o + 1] = js_round_u8(g);
        row[o + 2] = js_round_u8(b);
        row[o + 3] = yellow_byte;
    }
    row
}
