//! Translates one of upstream's shaders to Rust: `translate in.wgsl out.rs`.
//! naga-rust has no texture filtering, so each filtered read becomes a call of
//! a method that the renderer writes by hand (`volume`, `volume_size`, `eye`, `eye_size`, `paint`).
use naga_rust_back::{CAPABILITIES, Config, write_string};
const READS: &str = "
fn volume(uvw: vec3<f32>) -> vec4<f32> { return vec4<f32>(u.view_col0.x); }
fn volume_size() -> vec3<u32> { return vec3<u32>(u32(u.view_col0.x)); }
fn eye(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(u.view_col0.x); }
fn eye_size() -> vec2<u32> { return vec2<u32>(u32(u.view_col0.x)); }
fn paint(uv: vec2<f32>, lod: f32) -> vec4<f32> { return vec4<f32>(u.view_col0.x); }
";
fn main() {
    let mut a = std::env::args().skip(1);
    let (from, to) = (a.next().unwrap(), a.next().unwrap());
    let mut wgsl: String = std::fs::read_to_string(from)
        .unwrap()
        .lines()
        .filter(|l| {
            !(l.starts_with("@group") && l.contains("texture") || l.contains("var linear_sampler"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    for (gpu, cpu) in [
        (
            "textureSampleLevel(volume_field, linear_sampler, uvw, 0.0)",
            "volume(uvw)",
        ),
        ("textureDimensions(volume_field, 0)", "volume_size()"),
        ("textureDimensions(eye_field, 0)", "eye_size()"),
        ("textureSampleLevel(eye_field, linear_sampler, ", "eye("),
        ("textureSampleLevel(paint_tex, linear_sampler, ", "paint("),
    ] {
        wgsl = wgsl.replace(gpu, cpu);
    }
    // Only the eye field is read with a level of its own left over.
    wgsl = wgsl
        .lines()
        .map(|l| {
            if l.contains("eye(sa") || l.contains("eye(so") {
                l.replace(", 0.0).r", ").r")
            } else {
                l.into()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + READS;
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), CAPABILITIES)
        .validate(&module)
        .unwrap();
    let rust = write_string(
        &module,
        &info,
        Config::default()
            .runtime_path("::naga_rust_rt")
            .public_items(true)
            .explicit_types(false)
            .resource_struct("Shader"),
    )
    .unwrap();
    std::fs::write(to, tidy(&rust)).unwrap();
}
/// Leaves out the stubs, the vertex stage and the public wrappers, and calls
/// our `edges` for `smoothstep`, whose arguments naga-rust 0.5.1 mixes up.
fn tidy(rust: &str) -> String {
    const OUT: [&str; 7] = [
        "v_map_sdf",
        "v_volume",
        "v_volume_size",
        "v_eye",
        "v_eye_size",
        "v_paint",
        "v_vs_main",
    ];
    let (mut out, mut held, mut skip) = (String::new(), String::new(), false);
    for l in rust.lines() {
        if skip {
            skip = l != "    }";
            continue;
        }
        if l.starts_with("    #[") && l.contains("allow(unused") {
            held = format!("{l}\n");
            continue;
        }
        if let Some(f) = l.strip_prefix("    pub fn ").or(l.strip_prefix("    fn ")) {
            let name = f.split('(').next().unwrap();
            if name != "new" && !name.starts_with("v_") || OUT.contains(&name) {
                skip = true;
                held.clear();
                continue;
            }
        }
        if l.contains("fn v_softbox(") {
            held += "    #[inline(always)]\n"
        }
        out += &std::mem::take(&mut held);
        out += &l
            .replace(".smoothstep(", ".edges(")
            .replace(".select(", ".pick(")
            .replace(".fract()", ".part()")
            .replace(
                "pub u: Uniforms,",
                "pub u: Uniforms,\n    pub maps: super::Maps,",
            );
        out += "\n";
    }
    out.replace("::naga_rust_rt::", "rt::")
}
