// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! The window's dark chrome, drawn with anti-aliased edges: the toolbar's
//! icons as stroked paths and the rounded shapes of the tabs and the
//! address pill. Coverage comes from 4x4 samples per pixel in integer
//! arithmetic, so the same window gives the same pixels on every machine
//! (the smoke test compares the guest's frames with host renders).

use sovereign_gfx::color::{Color, argb, rgb24};
use sovereign_gfx::{Canvas, Rect};

/// A path in a 1000 x 1000 frame: points joined by straight strokes.
pub type Path = &'static [(i32, i32)];

/// Back: a shaft with its head on the left.
pub const BACK: &[Path] = &[&[(180, 500), (820, 500)], &[(470, 210), (180, 500), (470, 790)]];
/// Forward: the mirror of [`BACK`].
pub const FORWARD: &[Path] = &[&[(180, 500), (820, 500)], &[(530, 210), (820, 500), (530, 790)]];
/// Reload: three quarters of a circle, clockwise from the right to the
/// top, its head there pointing on.
pub const RELOAD: &[Path] = &[
    &[
        (800, 500),
        (790, 578),
        (760, 650),
        (712, 712),
        (650, 760),
        (578, 790),
        (500, 800),
        (422, 790),
        (350, 760),
        (288, 712),
        (240, 650),
        (210, 578),
        (200, 500),
        (210, 422),
        (240, 350),
        (288, 288),
        (350, 240),
        (422, 210),
        (500, 200),
    ],
    &[(470, 70), (610, 200), (470, 330)],
];
/// Stop (while a page loads): a cross.
pub const STOP: &[Path] = &[&[(230, 230), (770, 770)], &[(770, 230), (230, 770)]];
/// New tab.
pub const PLUS: &[Path] = &[&[(500, 200), (500, 800)], &[(200, 500), (800, 500)]];
/// Close a tab.
pub const CLOSE: &[Path] = &[&[(250, 250), (750, 750)], &[(750, 250), (250, 750)]];

/// `ink` with `alpha` (0..=255) scaled by `num / den`.
fn faded(ink: Color, num: i64, den: i64) -> Color {
    let a = (255 * num / den).clamp(0, 255) as u8;
    let rgb = rgb24(ink);
    argb(a, (rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Squared distance from `p` to the segment `a`-`b`, rounded down.
fn dist2(p: (i64, i64), a: (i64, i64), b: (i64, i64)) -> i64 {
    let (dx, dy) = (i128::from(b.0 - a.0), i128::from(b.1 - a.1));
    let (px, py) = (i128::from(p.0 - a.0), i128::from(p.1 - a.1));
    let len2 = dx * dx + dy * dy;
    if len2 == 0 {
        return (px * px + py * py) as i64;
    }
    // The closest point is `a + d * t / len2`; in exact integers the
    // distance is `(p - a) * len2 - d * t`, over `len2`.
    let t = (px * dx + py * dy).clamp(0, len2);
    let (ex, ey) = (px * len2 - dx * t, py * len2 - dy * t);
    ((ex * ex + ey * ey) / (len2 * len2)) as i64
}

/// Stroke `paths` (in a 1000-unit frame mapped onto the square `r`) with
/// round ends `width` frame units wide, in `ink`.
pub fn stroke(c: &mut Canvas, r: Rect, paths: &[Path], width: i32, ink: Color) {
    let side = i64::from(r.w.min(r.h).max(1));
    let half2 = i64::from(width) * i64::from(width) / 4;
    let segs: Vec<((i64, i64), (i64, i64))> = paths
        .iter()
        .flat_map(|p| {
            let one = (p.len() == 1).then(|| (p[0], p[0]));
            p.windows(2).map(|w| (w[0], w[1])).chain(one)
        })
        .map(|(a, b)| ((i64::from(a.0), i64::from(a.1)), (i64::from(b.0), i64::from(b.1))))
        .collect();
    for py in 0..side {
        for px in 0..side {
            let mut n = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    // The sample's centre in the frame.
                    let fx = ((px * 8 + 2 * sx + 1) * 1000) / (8 * side);
                    let fy = ((py * 8 + 2 * sy + 1) * 1000) / (8 * side);
                    if segs.iter().any(|&(a, b)| dist2((fx, fy), a, b) <= half2) {
                        n += 1;
                    }
                }
            }
            if n > 0 {
                c.blend(Rect::new(r.x + px as i32, r.y + py as i32, 1, 1), faded(ink, n, 16));
            }
        }
    }
}

/// Whether the point (`x`, `y`, in eighths of a pixel) lies inside `r`
/// with its corners rounded to `radius` (only the top two when `top`).
fn inside(r: Rect, radius: i32, top: bool, x: i64, y: i64) -> bool {
    let (x0, y0) = (i64::from(r.x) * 8, i64::from(r.y) * 8);
    let (x1, y1) = (i64::from(r.right()) * 8, i64::from(r.bottom()) * 8);
    if x < x0 || x >= x1 || y < y0 || y >= y1 {
        return false;
    }
    let rad = i64::from(radius) * 8;
    let cx = x.clamp(x0 + rad, x1 - rad);
    let cy = if top { y.max(y0 + rad) } else { y.clamp(y0 + rad, y1 - rad) };
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= rad * rad
}

/// Fill `r` with its corners rounded to `radius` (only the top two when
/// `top`), edges anti-aliased.
pub fn rounded(c: &mut Canvas, r: Rect, radius: i32, top: bool, color: Color) {
    let radius = radius.clamp(0, r.w.min(r.h) / 2);
    for y in r.y..r.bottom() {
        let corner_row = y < r.y + radius || (!top && y >= r.bottom() - radius);
        if !corner_row {
            c.fill(Rect::new(r.x, y, r.w, 1), color);
            continue;
        }
        for x in r.x..r.right() {
            let corner_col = x < r.x + radius || x >= r.right() - radius;
            if !corner_col {
                c.fill(Rect::new(x, y, 1, 1), color);
                continue;
            }
            let mut n = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    if inside(r, radius, top, i64::from(x) * 8 + 2 * sx + 1, i64::from(y) * 8 + 2 * sy + 1) {
                        n += 1;
                    }
                }
            }
            if n == 16 {
                c.fill(Rect::new(x, y, 1, 1), color);
            } else if n > 0 {
                c.blend(Rect::new(x, y, 1, 1), faded(color, n, 16));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovereign_gfx::Image;
    use sovereign_gfx::color::rgb;

    #[test]
    fn strokes_cover_their_paths_and_fade_at_the_edges() {
        let mut img = Image::new(20, 20, rgb(0, 0, 0));
        let mut c = img.canvas();
        stroke(&mut c, Rect::new(0, 0, 20, 20), BACK, 100, rgb(255, 255, 255));
        // On the shaft: full ink; far from every stroke: untouched.
        assert_eq!(img.pixel(12, 10), Some(rgb(255, 255, 255)));
        assert_eq!(img.pixel(17, 3), Some(rgb(0, 0, 0)));
        // The head's diagonals are anti-aliased.
        let partial =
            img.pixels().iter().filter(|&&p| p | 0xff00_0000 != rgb(0, 0, 0) && p | 0xff00_0000 != rgb(255, 255, 255));
        assert!(partial.count() > 4, "anti-aliased");
    }

    #[test]
    fn rounded_shapes_are_smooth_and_square_where_asked() {
        let mut img = Image::new(40, 20, rgb(0, 0, 0));
        let mut c = img.canvas();
        rounded(&mut c, Rect::new(0, 0, 40, 20), 10, false, rgb(200, 200, 200));
        assert_eq!(img.pixel(0, 0), Some(rgb(0, 0, 0)), "a corner");
        assert_eq!(img.pixel(20, 10), Some(rgb(200, 200, 200)));
        let partial = img.pixel(3, 2).expect("pixel");
        assert!(partial != rgb(0, 0, 0) && partial != rgb(200, 200, 200), "{partial:x}");
        let mut img = Image::new(40, 20, rgb(0, 0, 0));
        let mut c = img.canvas();
        rounded(&mut c, Rect::new(0, 0, 40, 20), 8, true, rgb(200, 200, 200));
        assert_eq!(img.pixel(0, 0), Some(rgb(0, 0, 0)), "a top corner");
        assert_eq!(img.pixel(0, 19), Some(rgb(200, 200, 200)), "the bottom stays square");
    }
}
