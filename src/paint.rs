//! Tiny anti-aliased painter (rounded rectangles sampled 4×4 per pixel) for the tray icon and
//! the shapes of the panel. Pure Rust, so the result is the same on any screen and testable.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// Premultiplied RGBA, 0..1.
    px: Vec<[f32; 4]>,
}

const SAMPLES: usize = 4;

fn inside(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    if px < x || px > x + w || py < y || py > y + h {
        return false;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    // When the radius is half a dimension, rounding can invert the bounds by one ULP.
    let cx = px.clamp(x + r, (x + w - r).max(x + r));
    let cy = py.clamp(y + r, (y + h - r).max(y + r));
    let (dx, dy) = (px - cx, py - cy);
    dx * dx + dy * dy <= r * r
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; w * h] }
    }

    pub fn fill(&mut self, c: Rgb) {
        let v = [c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0, 1.0];
        self.px.iter_mut().for_each(|p| *p = v);
    }

    /// Paints where `test(x, y)` holds, with coverage measured on a 4×4 grid per pixel.
    fn paint(&mut self, bounds: (f32, f32, f32, f32), c: Rgb, alpha: f32, test: impl Fn(f32, f32) -> bool) {
        let (bx, by, bw, bh) = bounds;
        let x0 = (bx.floor().max(0.0)) as usize;
        let y0 = (by.floor().max(0.0)) as usize;
        let x1 = ((bx + bw).ceil() as usize).min(self.w);
        let y1 = ((by + bh).ceil() as usize).min(self.h);
        let color = [c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0];
        for py in y0..y1 {
            for px in x0..x1 {
                let mut hits = 0;
                for sy in 0..SAMPLES {
                    for sx in 0..SAMPLES {
                        let fx = px as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                        let fy = py as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                        if test(fx, fy) {
                            hits += 1;
                        }
                    }
                }
                if hits == 0 {
                    continue;
                }
                let a = alpha * hits as f32 / (SAMPLES * SAMPLES) as f32;
                let p = &mut self.px[py * self.w + px];
                for i in 0..3 {
                    p[i] = color[i] * a + p[i] * (1.0 - a);
                }
                p[3] = a + p[3] * (1.0 - a);
            }
        }
    }

    pub fn round_rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32, c: Rgb, alpha: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.paint((x, y, w, h), c, alpha, |px, py| inside(px, py, x, y, w, h, r));
    }

    /// Outline of a rounded rectangle, `t` thick, drawn inwards.
    pub fn ring(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32, t: f32, c: Rgb, alpha: f32) {
        let (ix, iy, iw, ih, ir) = (x + t, y + t, w - 2.0 * t, h - 2.0 * t, (r - t).max(0.0));
        self.paint((x, y, w, h), c, alpha, |px, py| inside(px, py, x, y, w, h, r) && !inside(px, py, ix, iy, iw, ih, ir));
    }

    /// BGRA with straight alpha (what icons use).
    pub fn bgra_straight(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.w * self.h * 4);
        for p in &self.px {
            let a = p[3];
            let un = |v: f32| if a > 0.0 { (v / a).clamp(0.0, 1.0) } else { 0.0 };
            out.extend_from_slice(&[
                (un(p[2]) * 255.0).round() as u8,
                (un(p[1]) * 255.0).round() as u8,
                (un(p[0]) * 255.0).round() as u8,
                (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
        out
    }

    /// BGRA premultiplied (what a DIB for BitBlt/AlphaBlend uses).
    pub fn bgra_premultiplied(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.w * self.h * 4);
        for p in &self.px {
            let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&[b(p[2]), b(p[1]), b(p[0]), b(p[3])]);
        }
        out
    }

    #[cfg(test)]
    fn alpha_at(&self, x: usize, y: usize) -> f32 {
        self.px[y * self.w + x][3]
    }
}

/// One battery drawn in the tray icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gauge {
    /// None: no reading (disconnected): only a faint outline.
    pub level: Option<u8>,
    pub fill: Rgb,
    pub dim: bool,
}

/// Tray icon: one upright battery per device, side by side, filled to its level.
pub fn tray_icon(size: usize, gauges: &[Gauge], outline: Rgb) -> Canvas {
    let mut c = Canvas::new(size, size);
    let s = size as f32;
    let unknown = [Gauge { level: None, fill: outline, dim: true }];
    let gauges = if gauges.is_empty() { &unknown[..] } else { &gauges[..gauges.len().min(3)] };
    let n = gauges.len() as f32;
    let (w, gap) = match gauges.len() {
        1 => (s * 0.50, 0.0),
        2 => (s * 0.38, s * 0.14),
        _ => (s * 0.27, s * 0.08),
    };
    let total = w * n + gap * (n - 1.0);
    let left = ((s - total) / 2.0).round();
    let top = (s * 0.04).round();
    let height = s - 2.0 * top;
    let t = (s / 16.0).max(1.0);
    let nub_h = (s * 0.08).max(1.5);
    let inset = t + (s / 28.0).max(0.75);
    for (i, g) in gauges.iter().enumerate() {
        let x = (left + i as f32 * (w + gap)).round();
        let alpha = if g.dim { 0.45 } else { 1.0 };
        let nub_w = (w * 0.42).max(2.0);
        c.round_rect((x + (w - nub_w) / 2.0, top, nub_w, nub_h + t), nub_h * 0.4, outline, alpha);
        let body_y = top + nub_h;
        let body_h = height - nub_h;
        c.ring((x, body_y, w, body_h), w * 0.22, t, outline, alpha);
        if let Some(level) = g.level {
            let inner_h = body_h - 2.0 * inset;
            let mut fill_h = inner_h * level.min(100) as f32 / 100.0;
            if level > 0 {
                fill_h = fill_h.max(1.0);
            }
            let r = (w * 0.22 - inset).max(0.5);
            c.round_rect((x + inset, body_y + inset + inner_h - fill_h, w - 2.0 * inset, fill_h), r, g.fill, alpha);
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_coverage() {
        let mut c = Canvas::new(10, 10);
        c.round_rect((2.0, 2.0, 6.0, 6.0), 0.0, Rgb(255, 255, 255), 1.0);
        assert_eq!(c.alpha_at(4, 4), 1.0);
        assert_eq!(c.alpha_at(0, 0), 0.0);
        let mut half = Canvas::new(4, 4);
        half.round_rect((0.0, 0.0, 1.5, 4.0), 0.0, Rgb(0, 0, 0), 1.0);
        assert!((half.alpha_at(1, 1) - 0.5).abs() < 0.01);
    }

    #[test]
    fn ring_is_hollow() {
        let mut c = Canvas::new(20, 20);
        c.ring((0.0, 0.0, 20.0, 20.0), 3.0, 2.0, Rgb(255, 255, 255), 1.0);
        assert_eq!(c.alpha_at(10, 10), 0.0);
        assert_eq!(c.alpha_at(10, 0), 1.0);
    }

    #[test]
    fn straight_alpha_undoes_premultiply() {
        let mut c = Canvas::new(1, 1);
        c.round_rect((0.0, 0.0, 1.0, 1.0), 0.0, Rgb(200, 100, 50), 0.5);
        assert_eq!(c.bgra_straight(), vec![50, 100, 200, 128]);
    }

    /// Writes enlarged previews of the tray icon to target/iconos-*.bmp, to look at the design.
    /// cargo test -- --ignored preview_icons
    #[test]
    #[ignore]
    fn preview_icons() {
        let white = Rgb(255, 255, 255);
        let (red, green) = (Rgb(0xFF, 0x6B, 0x6B), Rgb(0x6C, 0xCB, 0x5F));
        let states: Vec<Vec<Gauge>> = vec![
            vec![Gauge { level: Some(30), fill: white, dim: false }, Gauge { level: Some(69), fill: green, dim: false }],
            vec![Gauge { level: Some(90), fill: white, dim: false }, Gauge { level: Some(12), fill: red, dim: false }],
            vec![Gauge { level: Some(55), fill: white, dim: false }, Gauge { level: None, fill: white, dim: true }],
            vec![],
        ];
        for size in [16usize, 24, 28, 32] {
            let zoom = 8;
            let (w, h) = (states.len() * (size + 4) * zoom, size * zoom);
            let mut rgb = vec![0x20u8; w * h * 3];
            for (i, g) in states.iter().enumerate() {
                let c = tray_icon(size, g, white);
                let px = c.bgra_straight();
                for y in 0..h {
                    for x in 0..size * zoom {
                        let (sx, sy) = (x / zoom, y / zoom);
                        let p = &px[(sy * size + sx) * 4..][..4];
                        let a = p[3] as u32;
                        let o = (y * w + i * (size + 4) * zoom + x) * 3;
                        for k in 0..3 {
                            rgb[o + k] = ((p[k] as u32 * a + 0x20 * (255 - a)) / 255) as u8;
                        }
                    }
                }
            }
            let row = (w * 3 + 3) & !3;
            let mut bmp = Vec::new();
            let size_bytes = 54 + row * h;
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&(size_bytes as u32).to_le_bytes());
            bmp.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
            bmp.extend_from_slice(&(w as i32).to_le_bytes());
            bmp.extend_from_slice(&(-(h as i32)).to_le_bytes());
            bmp.extend_from_slice(&[1, 0, 24, 0, 0, 0, 0, 0]);
            bmp.extend_from_slice(&((row * h) as u32).to_le_bytes());
            bmp.extend_from_slice(&[0; 16]);
            for y in 0..h {
                bmp.extend_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
                bmp.extend(std::iter::repeat_n(0, row - w * 3));
            }
            std::fs::write(format!("target/iconos-{size}.bmp"), bmp).unwrap();
        }
    }

    #[test]
    fn icon_fills_to_the_level() {
        let full = tray_icon(28, &[Gauge { level: Some(100), fill: Rgb(255, 255, 255), dim: false }], Rgb(255, 255, 255));
        let empty = tray_icon(28, &[Gauge { level: Some(0), fill: Rgb(255, 255, 255), dim: false }], Rgb(255, 255, 255));
        // Centre of the battery: filled when full, empty when at 0 %.
        assert!(full.alpha_at(14, 14) > 0.9);
        assert_eq!(empty.alpha_at(14, 14), 0.0);
    }

    #[test]
    fn tiny_fills_remain_drawable_at_fractional_scales() {
        let white = Rgb(255, 255, 255);
        for size in [16, 20, 24, 28, 32, 52, 57] {
            let gauge = Gauge { level: Some(3), fill: white, dim: false };
            let _icon = tray_icon(size, &[gauge], white);
        }
    }
}
