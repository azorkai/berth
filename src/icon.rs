//! The berth mark: a 2x2 grid of containers with one empty slot, the berth waiting for a ship.
//! Drawn from simple shapes, so the same code paints the sidebar logo, the window icon and the
//! files in `assets/`.

use egui::{Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, pos2, vec2};

const BG: [f32; 3] = [23.0, 27.0, 32.0];
const TEAL: [f32; 3] = [52.0, 190.0, 170.0];

/// Unit-square layout of the four slots: (x, y) of the top-left corner.
const SIDE: f32 = 0.26;
const SLOTS: [(f32, f32); 4] = [(0.20, 0.20), (0.54, 0.20), (0.20, 0.54), (0.54, 0.54)];
const RADIUS: f32 = 0.06;
const RING: f32 = 0.04;

/// The mark for the sidebar: three filled blocks and one outlined slot, in `fg`. The four
/// slots (the middle 60% of the unit tile) are stretched over `rect`.
pub fn paint_mark(painter: &Painter, rect: Rect, fg: Color32, _bg: Color32) {
    let s = rect.width().min(rect.height());
    let o = rect.center() - vec2(s, s) * 0.5;
    let k = s / 0.6;
    let r = CornerRadius::same((RADIUS * k).round().clamp(1.0, 255.0) as u8);
    for (i, (x, y)) in SLOTS.iter().enumerate() {
        let min = pos2(o.x + (x - 0.2) * k, o.y + (y - 0.2) * k);
        let b = Rect::from_min_size(min, vec2(SIDE * k, SIDE * k));
        if i == 3 {
            painter.rect_stroke(
                b,
                r,
                Stroke::new((RING * k).max(1.2), fg),
                StrokeKind::Inside,
            );
        } else {
            painter.rect_filled(b, r, fg);
        }
    }
}

fn rrect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let qx = (px - cx).abs() - (w * 0.5 - r);
    let qy = (py - cy).abs() - (h * 0.5 - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Sample the mark at a point of the unit square. `None` outside the rounded tile.
fn sample(px: f32, py: f32) -> Option<[f32; 3]> {
    if rrect(px, py, 0.0, 0.0, 1.0, 1.0, 0.22) > 0.0 {
        return None;
    }
    for (i, (x, y)) in SLOTS.iter().enumerate() {
        let d = rrect(px, py, *x, *y, SIDE, SIDE, RADIUS);
        let hit = if i == 3 {
            d <= 0.0 && d > -RING
        } else {
            d <= 0.0
        };
        if hit {
            return Some(TEAL);
        }
    }
    Some(BG)
}

/// RGBA pixels of the icon at `size` x `size`, 4x4 supersampled.
pub fn rgba(size: u32) -> Vec<u8> {
    const N: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..N {
                for sx in 0..N {
                    let px = (x as f32 + (sx as f32 + 0.5) / N as f32) / size as f32;
                    let py = (y as f32 + (sy as f32 + 0.5) / N as f32) / size as f32;
                    if let Some(c) = sample(px, py) {
                        r += c[0];
                        g += c[1];
                        b += c[2];
                        a += 1.0;
                    }
                }
            }
            if a > 0.0 {
                out.extend_from_slice(&[
                    (r / a) as u8,
                    (g / a) as u8,
                    (b / a) as u8,
                    (a / (N * N) as f32 * 255.0) as u8,
                ]);
            } else {
                out.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    out
}

pub fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: rgba(128),
        width: 128,
        height: 128,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_transparent_corners_and_opaque_center_blocks() {
        let n = 64usize;
        let px = rgba(n as u32);
        assert_eq!(px.len(), n * n * 4);
        assert_eq!(px[3], 0, "corner is transparent");
        // Centre of the first block (0.33, 0.33) is teal and opaque.
        let i = ((0.33 * n as f32) as usize * n + (0.33 * n as f32) as usize) * 4;
        assert_eq!(px[i + 3], 255);
        assert!(px[i + 1] > 150, "teal-ish green channel: {}", px[i + 1]);
    }

    #[test]
    fn last_slot_is_only_a_ring() {
        // Inside the ring of the fourth slot the tile background shows through.
        assert_eq!(sample(0.67, 0.67), Some(BG));
        // On the ring itself it is teal.
        assert_eq!(sample(0.54 + 0.01, 0.67), Some(TEAL));
    }
}
