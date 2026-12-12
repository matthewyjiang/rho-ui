//! On Windows, puts rho-ui's icon in `rho-ui.exe` as icon resource 1, the
//! default for windows and shortcuts, with Starlight as resource 2.
//! The smallest sizes use their own drawings, so a one-pixel
//! outline in the full icon never vanishes when scaled down.
use std::{env, fs, path::PathBuf};

/// The sizes Windows picks among, for 100% to 200% displays and the large
/// icon views; it scales the nearest for any other.
const SIZES: [u16; 7] = [16, 20, 24, 32, 40, 48, 256];

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("Cargo sets OUT_DIR"));
    provider_icons(&out);
    for suffix in ["", "-dark"] {
        for stem in ["icon", "icon-small", "icon-toolbar"] {
            println!("cargo:rerun-if-changed=../../assets/{stem}{suffix}.svg");
        }
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    fs::write(out.join("rho-ui.ico"), ico("")).expect("write rho-ui.ico");
    fs::write(out.join("rho-ui-dark.ico"), ico("-dark")).expect("write rho-ui-dark.ico");
    let rc = out.join("rho-ui.rc");
    fs::write(&rc, "1 ICON \"rho-ui.ico\"\n2 ICON \"rho-ui-dark.ico\"\n").expect("write rho-ui.rc");
    // "Required" fails the build when there's no resource compiler, rather
    // than leaving the icon out.
    embed_resource::compile(&rc, embed_resource::ParamsIncludeDirs([&out]))
        .manifest_required()
        .expect("compile rho-ui.rc");
}

/// Windows reads PNGs inside an ICO file since Vista.
fn ico(suffix: &str) -> Vec<u8> {
    let read = |stem: &str| {
        let svg = fs::read(format!("../../assets/{stem}{suffix}.svg")).expect("read Rho icon");
        resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default())
            .expect("parse Rho icon")
    };
    let small = read("icon-small");
    let toolbar = read("icon-toolbar");
    let full = read("icon");
    let pngs: Vec<(u16, Vec<u8>)> = SIZES
        .iter()
        .map(|&size| {
            let tree = match size {
                16 | 20 => &small,
                24 => &toolbar,
                _ => &full,
            };
            let side = u32::from(size);
            let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).expect("a nonzero size");
            let scale = f32::from(size) / tree.size().width();
            resvg::render(
                tree,
                resvg::tiny_skia::Transform::from_scale(scale, scale),
                &mut pixmap.as_mut(),
            );
            (size, pixmap.encode_png().expect("encode a PNG"))
        })
        .collect();

    // The header, then a 16-byte entry for each image, then the images.
    let count = u16::try_from(pngs.len()).expect("a few sizes");
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6 + 16 * u32::from(count);
    for (size, png) in &pngs {
        // 0 means 256: the field is a byte.
        let side = u8::try_from(*size).unwrap_or(0);
        let len = u32::try_from(png.len()).expect("a small PNG");
        ico.extend_from_slice(&[side, side, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&len.to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += len;
    }
    for (_, png) in pngs {
        ico.extend_from_slice(&png);
    }
    ico
}

/// Index the bundled outline logos by hostname on every target.
fn provider_icons(out: &std::path::Path) {
    println!("cargo:rerun-if-changed=../../assets/providers");
    let mut names: Vec<_> = fs::read_dir("../../assets/providers")
        .expect("read provider icons")
        .map(|entry| {
            entry
                .expect("read icon entry")
                .file_name()
                .into_string()
                .expect("UTF-8 hostname")
        })
        .collect();
    names.sort_unstable();
    let mut table = String::from("&[\n");
    for host in names.iter().filter_map(|name| name.strip_suffix(".svg")) {
        use std::fmt::Write as _;
        let file = format!("/../../assets/providers/{host}.svg");
        writeln!(
            table,
            r#"({host:?}, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), {file:?}))),"#
        )
        .expect("write to a String");
    }
    table.push(']');
    fs::write(out.join("providers.rs"), table).expect("write provider icons");
}
