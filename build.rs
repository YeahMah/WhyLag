//! Draws the icon and hands it to the linker as a resource file, so the
//! project needs no image files and no extra tools.

use std::{env, fs, path::Path};

const SIZES: [u32; 6] = [16, 20, 24, 32, 48, 64];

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

/// An amber magnifying glass, as a bitmap with transparency.
fn draw(size: u32, dot: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [40, size, size * 2] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    for y in (0..size).rev() {
        for x in 0..size {
            let (mut glass, mut red) = (0, 0);
            for s in 0..64u32 {
                let at = |p: u32, k: u32| (p as f32 + (k as f32 + 0.5) / 8.0) / size as f32;
                let (x, y) = (at(x, s % 8), at(y, s / 8));
                match (x - 0.79).hypot(y - 0.21) {
                    ..0.21 if dot => red += 1,
                    ..0.28 if dot => {} // a gap, so the dot stands out
                    _ => glass += inside(x, y) as u32,
                }
            }
            let color = if red > glass {
                [0x44, 0x44, 0xEF]
            } else {
                [0x1E, 0x9A, 0xF5]
            };
            out.extend(color); // blue, green, red
            out.push(((glass + red) * 255 / 64) as u8);
        }
    }
    let mask_row = size.div_ceil(32) * 4;
    out.resize(out.len() + (mask_row * size) as usize, 0);
    out
}

fn inside(x: f32, y: f32) -> bool {
    let (dx, dy) = (x - 0.41, y - 0.41);
    let ring = (0.23..=0.36).contains(&dx.hypot(dy));
    // Distance to the handle, a thick line with round ends.
    let t = ((x - 0.68 + y - 0.68) / 2.0).clamp(0.0, 0.2);
    ring || (x - 0.68 - t).hypot(y - 0.68 - t) <= 0.08
}
