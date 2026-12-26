//! Minimal hex color and OKLCH handling, matching Open Bot Avatar's color.ts.

pub type Rgb = [f64; 3];

pub const DARK_INK: Rgb = [20.0, 22.0, 34.0];
pub const LIGHT_INK: Rgb = [250.0, 250.0, 255.0];

#[inline]
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Append a number rounded to hundredths without trailing zeros or `-0` directly into `out`.
#[inline]
pub(crate) fn push_fmt_num(out: &mut String, n: f64) {
    use std::fmt::Write;
    let scaled = js_round(n * 100.0) as i64;
    if scaled == 0 {
        out.push('0');
        return;
    }
    if scaled < 0 {
        out.push('-');
    }
    let abs = scaled.unsigned_abs();
    let whole = abs / 100;
    let frac = abs % 100;
    let _ = write!(out, "{whole}");
    if frac != 0 {
        out.push('.');
        if frac % 10 == 0 {
            out.push((b'0' + (frac / 10) as u8) as char);
        } else {
            out.push((b'0' + (frac / 10) as u8) as char);
            out.push((b'0' + (frac % 10) as u8) as char);
        }
    }
}

/// Format a number rounded to hundredths without trailing zeros or `-0`, matching JS `f(n)`.
pub(crate) fn fmt_num(n: f64) -> String {
    let mut s = String::with_capacity(8);
    push_fmt_num(&mut s, n);
    s
}

/// Append a number rounded to 4 decimal places without trailing zeros or `-0` directly into `out`.
#[inline]
pub(crate) fn push_fmt_r4(out: &mut String, n: f64) {
    use std::fmt::Write;
    let scaled = js_round(n * 10000.0) as i64;
    if scaled == 0 {
        out.push('0');
        return;
    }
    if scaled < 0 {
        out.push('-');
    }
    let abs = scaled.unsigned_abs();
    let whole = abs / 10000;
    let mut frac = abs % 10000;
    let _ = write!(out, "{whole}");
    if frac != 0 {
        out.push('.');
        let d0 = (frac / 1000) as u8;
        frac %= 1000;
        let d1 = (frac / 100) as u8;
        frac %= 100;
        let d2 = (frac / 10) as u8;
        let d3 = (frac % 10) as u8;
        out.push((b'0' + d0) as char);
        if d1 != 0 || d2 != 0 || d3 != 0 {
            out.push((b'0' + d1) as char);
            if d2 != 0 || d3 != 0 {
                out.push((b'0' + d2) as char);
                if d3 != 0 {
                    out.push((b'0' + d3) as char);
                }
            }
        }
    }
}

/// Format a number rounded to 4 decimal places without trailing zeros or `-0`.
pub(crate) fn fmt_r4(n: f64) -> String {
    let mut s = String::with_capacity(10);
    push_fmt_r4(&mut s, n);
    s
}

/// Base-36 lowercase string for a u32, matching JS `(n >>> 0).toString(36)`.
pub(crate) fn to_base36(mut n: u32) -> String {
    if n == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut buf = Vec::with_capacity(8);
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    buf.reverse();
    String::from_utf8(buf).unwrap()
}

/// Parse `#rgb` or `#rrggbb` hex strings into `[r, g, b]` in `0..=255`.
pub fn parse_hex(input: &str) -> Option<Rgb> {
    let s = input.trim();
    let hex = s.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let b = hex.as_bytes();
            let d = |c: u8| -> u8 {
                let v = match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    b'A'..=b'F' => c - b'A' + 10,
                    _ => unreachable!(),
                };
                v * 17
            };
            Some([d(b[0]) as f64, d(b[1]) as f64, d(b[2]) as f64])
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f64;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f64;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f64;
            Some([r, g, b])
        }
        _ => None,
    }
}

pub fn to_hex(rgb: Rgb) -> String {
    let c = |v: f64| -> u8 { js_round(v.clamp(0.0, 255.0)) as u8 };
    format!("#{:02x}{:02x}{:02x}", c(rgb[0]), c(rgb[1]), c(rgb[2]))
}

pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Darken while keeping the hue rich: blend toward a deeper, slightly saturated version of the color.
pub fn shade(c: Rgb, t: f64) -> Rgb {
    let max = c[0].max(c[1]).max(c[2]);
    let deep = [
        c[0] * 0.35 - (max - c[0]) * 0.1,
        c[1] * 0.35 - (max - c[1]) * 0.1,
        c[2] * 0.35 - (max - c[2]) * 0.1,
    ];
    mix(c, deep, t)
}

pub fn tint(c: Rgb, t: f64) -> Rgb {
    mix(c, [255.0, 255.0, 255.0], t)
}

/// WCAG relative luminance.
pub fn luminance(rgb: Rgb) -> f64 {
    let ch = |v: f64| -> f64 {
        let s = v / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
}

pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let la = luminance(a);
    let lb = luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Pick the eye ink with the best contrast against the body color.
pub fn auto_eye_color(body: Rgb) -> Rgb {
    if contrast(body, DARK_INK) >= contrast(body, LIGHT_INK) {
        DARK_INK
    } else {
        LIGHT_INK
    }
}

#[inline]
fn to_linear(v: f64) -> f64 {
    let s = v / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn from_linear(v: f64) -> f64 {
    255.0
        * if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

/// A color as OKLCH: lightness 0..1, chroma, hue in degrees.
pub fn to_oklch(c: Rgb) -> [f64; 3] {
    let r = to_linear(c[0]);
    let g = to_linear(c[1]);
    let b = to_linear(c[2]);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let big_l = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let big_b = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    let h = big_b.atan2(a) * 180.0 / std::f64::consts::PI;
    [big_l, a.hypot(big_b), if h < 0.0 { h + 360.0 } else { h }]
}

fn oklch_linear(big_l: f64, big_c: f64, h: f64) -> [f64; 3] {
    let rad = h * std::f64::consts::PI / 180.0;
    let a = big_c * rad.cos();
    let b = big_c * rad.sin();
    let l = (big_l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (big_l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (big_l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

/// An OKLCH color in sRGB, its chroma lowered as far as it takes to fit (lightness and hue kept).
pub fn oklch(big_l: f64, big_c: f64, h: f64) -> Rgb {
    let fits = |c: f64| -> bool {
        let lin = oklch_linear(big_l, c, h);
        lin.iter().all(|&v| (-1e-4..=1.0 + 1e-4).contains(&v))
    };
    let mut lo = 0.0;
    let mut hi = big_c;
    if !fits(hi) {
        for _ in 0..20 {
            let mid = (lo + hi) / 2.0;
            if fits(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi = lo;
    }
    let lin = oklch_linear(big_l, hi, h);
    [
        from_linear(lin[0]),
        from_linear(lin[1]),
        from_linear(lin[2]),
    ]
}
