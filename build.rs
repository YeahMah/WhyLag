//! Draws the icon, adds the name and version that Windows shows in the
//! properties of the file, and hands both to the linker as resources, so the
//! project needs no image files and no extra tools.

use std::{env, fs, path::Path};

const SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 128];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]); // marks the file as 32-bit resources
    // Icon 1 is the normal one, icon 2 has a dot for "something new".
    for (icon, dot) in [(1u16, false), (2, true)] {
        let mut group = Vec::new();
        for v in [0u16, 1, SIZES.len() as u16] {
            group.extend(v.to_le_bytes());
        }
        for (i, &size) in SIZES.iter().enumerate() {
            let id = (icon - 1) * SIZES.len() as u16 + i as u16 + 1;
            let image = draw(size, dot);
            resource(&mut res, 3, id, &image); // RT_ICON
            group.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
            group.extend((image.len() as u32).to_le_bytes());
            group.extend(id.to_le_bytes());
        }
        resource(&mut res, 14, icon, &group); // RT_GROUP_ICON
    }

    resource(&mut res, 16, 1, &about()); // RT_VERSION

    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

/// The name and version, as Windows wants them.
fn about() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let mut parts = version.split('.').map(|p| p.parse::<u16>().unwrap());
    let [major, minor, patch] = std::array::from_fn(|_| parts.next().unwrap_or(0));
    let (high, low) = ((major as u32) << 16 | minor as u32, (patch as u32) << 16);
    // Signature, layout, file and product version, no flags, Windows, program.
    let fixed = [0xFEEF_04BD, 0x1_0000, high, low, high, low, 0x3F, 0, 0x4_0004, 1, 0, 0, 0u32];
    let fixed: Vec<u8> = fixed.iter().flat_map(|v| v.to_le_bytes()).collect();

    let short = version.strip_suffix(".0").unwrap_or(version);
    let texts = [
        ("ProductName", "WhyLag?"),
        ("FileDescription", "WhyLag?"),
        ("ProductVersion", short),
        ("FileVersion", short),
        ("InternalName", "WhyLag"),
        ("OriginalFilename", "WhyLag.exe"),
    ];
    let texts = texts.map(|(name, text)| {
        let text = utf16(text);
        node(name, true, text.len() / 2, text, &[])
    });
    // English, in Unicode.
    let table = node("040904B0", true, 0, Vec::new(), &texts);
    let strings = node("StringFileInfo", true, 0, Vec::new(), &[table]);
    let language = node("Translation", false, 4, vec![0x09, 0x04, 0xB0, 0x04], &[]);
    let languages = node("VarFileInfo", true, 0, Vec::new(), &[language]);
    node("VS_VERSION_INFO", false, fixed.len(), fixed, &[strings, languages])
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect()
}

/// One part of the version information, with the parts inside it.
fn node(name: &str, text: bool, length: usize, value: Vec<u8>, inside: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend((length as u16).to_le_bytes());
    out.extend((text as u16).to_le_bytes());
    out.extend(utf16(name));
    for part in std::iter::once(&value).chain(inside) {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(part);
    }
    let size = out.len() as u16;
    out[..2].copy_from_slice(&size.to_le_bytes());
    out
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0, 0x0409, 0, 0, 0, 0u16] {
        out.extend(v.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// A square that leaves a trail behind it, like a window that lags, as a bitmap
/// with transparency.
fn draw(size: u32, dot: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [40, size, size * 2] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    for y in (0..size).rev() {
        for x in 0..size {
            // 64 looks at each pixel make the edges smooth.
            let (mut sum, mut hits) = ([0u32; 3], 0);
            for s in 0..64u32 {
                let at = |p: u32, k: u32| (p as f32 + (k as f32 + 0.5) / 8.0) / size as f32;
                if let Some(color) = color(at(x, s % 8), at(y, s / 8), size, dot) {
                    for (sum, c) in sum.iter_mut().zip(color) {
                        *sum += c as u32;
                    }
                    hits += 1;
                }
            }
            out.extend(sum.map(|c| (c / hits.max(1)) as u8));
            out.push((hits * 255 / 64) as u8);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    out.resize(out.len() + (mask_row * size) as usize, 0);
    out
}

/// Blue, green and red at a point of the icon, or None outside of it.
fn color(x: f32, y: f32, size: u32, dot: bool) -> Option<[u8; 3]> {
    if dot {
        match (x - 0.79).hypot(y - 0.21) {
            ..0.21 => return Some([0x44, 0x44, 0xEF]),
            ..0.28 => return None, // a gap, so the dot stands out
            _ => {}
        }
    }
    if !rounded(x, y, [0.0, 0.0, 1.0, 1.0], 0.25) {
        return None;
    }
    let mix = |from: [f32; 3], to: [f32; 3], part: f32| [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * part);
    let mut color = mix([246.0, 140.0, 143.0], [214.0, 85.0, 90.0], (x + y) / 2.0);
    // The squares start and end on whole pixels, so small icons stay sharp.
    let snap = |v: f32| (v / 64.0 * size as f32).round() / size as f32;
    for (start, strength) in [(11.0, 0.24), (20.0, 0.48), (29.0, 1.0)] {
        let (from, to) = (snap(start), snap(start + 24.0));
        if rounded(x, y, [from, from, to, to], 0.125) {
            color = mix(color, [255.0; 3], strength);
        }
    }
    Some(color.map(|c| c.round() as u8))
}

/// Whether a point is in a box with round corners: left, top, right, bottom.
fn rounded(x: f32, y: f32, [left, top, right, bottom]: [f32; 4], radius: f32) -> bool {
    let dx = (left + radius - x).max(x - right + radius).max(0.0);
    let dy = (top + radius - y).max(y - bottom + radius).max(0.0);
    dx.hypot(dy) <= radius
}
