//! The icon's three faces, drawn here so no image file ships. The shape carries the meaning, so
//! each reads without colour.

use std::io;

use tray_icon::Icon;

use super::Face;

const SIDE: u32 = 32;

pub(super) fn draw(face: Face) -> io::Result<Icon> {
    let [r, g, b] = match face {
        Face::Ring => [128, 128, 128],
        Face::Tick => [46, 160, 67],
        Face::Cross => [207, 34, 46],
    };
    let pixels = mask(face)
        .into_iter()
        .flat_map(|inside| [r, g, b, if inside { 255 } else { 0 }])
        .collect();
    Icon::from_rgba(pixels, SIDE, SIDE).map_err(io::Error::other)
}

/// Which pixels of `face` are painted, row by row: its shape, without its colour.
pub fn mask(face: Face) -> Vec<bool> {
    (0..SIDE * SIDE)
        .map(|i| {
            let at = ((i % SIDE) as f32, (i / SIDE) as f32);
            match face {
                Face::Ring => {
                    let middle = (SIDE as f32 - 1.0) / 2.0;
                    (7.0..=13.0).contains(&(at.0 - middle).hypot(at.1 - middle))
                }
                Face::Tick => {
                    near(at, (6.0, 17.0), (13.0, 24.0)) || near(at, (13.0, 24.0), (26.0, 8.0))
                }
                Face::Cross => {
                    near(at, (7.0, 7.0), (24.0, 24.0)) || near(at, (24.0, 7.0), (7.0, 24.0))
                }
            }
        })
        .collect()
}

/// Whether `at` is on a stroke from `a` to `b`.
fn near(at: (f32, f32), a: (f32, f32), b: (f32, f32)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (at.0 - a.0 - along * dx).hypot(at.1 - a.1 - along * dy) <= 3.0
}
