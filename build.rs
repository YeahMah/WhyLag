//! Draws the icon and hands it to the linker as a resource file, so the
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

    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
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
