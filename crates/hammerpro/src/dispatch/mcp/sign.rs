//! Draws a clean sign: a plain board with bands, a symbol and lines of text. Every length is in units of the map.

use egui::epaint::text::{FontId, Fonts, TextOptions};
use hp_vtf::RgbaImage;

pub(super) type Rgb = [u8; 3];

pub(super) const SYMBOLS: [&str; 9] =
    ["none", "arrow_left", "arrow_right", "arrow_up", "arrow_down", "warning", "no_entry", "cross", "bolt"];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub text: String,
    /// Height of a capital letter.
    pub size: f64,
    pub color: Rgb,
    pub bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    /// 0 left, 1 right, 2 top, 3 bottom.
    pub side: usize,
    pub size: f64,
    pub color: Rgb,
    pub striped: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sign {
    pub size: [f64; 2],
    pub background: Rgb,
    pub border: Option<(f64, Rgb)>,
    pub band: Option<Band>,
    pub symbol: &'static str,
    pub symbol_color: Rgb,
    pub lines: Vec<Line>,
    /// -1 left, 0 middle, 1 right.
    pub align: i32,
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
}

impl Canvas {
    fn blend(&mut self, x: usize, y: usize, color: Rgb, cover: f32) {
        if let Some(p) = self.px.get_mut(y * self.w + x).filter(|_| x < self.w && cover > 0.0) {
            for (v, c) in p.iter_mut().zip(color) {
                *v += (f32::from(c) - *v) * cover.min(1.0);
            }
        }
    }

    /// Fills the points of a box of pixels for which `inside` holds, with soft edges.
    fn shape(&mut self, min: [f64; 2], max: [f64; 2], color: Rgb, inside: &dyn Fn(f64, f64) -> bool) {
        const N: usize = 4;
        let from = min.map(|v| v.floor().max(0.0) as usize);
        let to = [max[0].ceil().clamp(0.0, self.w as f64) as usize, max[1].ceil().clamp(0.0, self.h as f64) as usize];
        for y in from[1]..to[1] {
            for x in from[0]..to[0] {
                let at = |v: usize, k: usize| v as f64 + (k as f64 + 0.5) / N as f64;
                let hits = (0..N * N).filter(|k| inside(at(x, k % N), at(y, k / N))).count();
                self.blend(x, y, color, hits as f32 / (N * N) as f32);
            }
        }
    }

    fn rect(&mut self, min: [f64; 2], max: [f64; 2], color: Rgb) {
        self.shape(min, max, color, &|x, y| x >= min[0] && x < max[0] && y >= min[1] && y < max[1]);
    }
}

fn polygon(points: &[[f64; 2]], x: f64, y: f64) -> bool {
    let mut inside = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// Whether a point is on the symbol; x and y go from -1 to 1, y down.
fn on_symbol(symbol: &str, x: f64, y: f64) -> bool {
    let arrow = |x: f64, y: f64| {
        ((-0.9..=0.1).contains(&x) && y.abs() < 0.26) || (x > 0.1 && x < 0.95 && y.abs() < (0.95 - x) * 0.9)
    };
    let r = x.hypot(y);
    match symbol {
        "arrow_right" => arrow(x, y),
        "arrow_left" => arrow(-x, y),
        "arrow_up" => arrow(-y, x),
        "arrow_down" => arrow(y, x),
        "warning" => {
            let body = polygon(&[[0.0, -0.9], [1.0, 0.85], [-1.0, 0.85]], x, y);
            let mark = (x.abs() < 0.11 - (y - 0.1) * 0.05 && (-0.35..0.35).contains(&y)) || x.hypot(y - 0.58) < 0.12;
            body && !mark
        }
        "no_entry" => r < 0.95 && !(x.abs() < 0.62 && y.abs() < 0.17),
        "cross" => (x.abs() < 0.3 && y.abs() < 0.9) || (y.abs() < 0.3 && x.abs() < 0.9),
        "bolt" => {
            polygon(&[[0.25, -0.95], [-0.55, 0.12], [-0.05, 0.12], [-0.25, 0.95], [0.55, -0.2], [0.05, -0.2]], x, y)
        }
        _ => false,
    }
}

/// The coverage of one line, without room around it.
struct Ink {
    w: usize,
    h: usize,
    cover: Vec<f32>,
    /// From the top of the ink to the foot of the letters.
    foot: f64,
}

fn ink(fonts: &mut Fonts, text: &str, em: f32, bold: bool) -> Option<Ink> {
    let galley = fonts.with_pixels_per_point(1.0).layout_no_wrap(
        text.to_owned(),
        FontId::proportional(em),
        egui::Color32::WHITE,
    );
    let atlas = fonts.image();
    let mut glyphs = Vec::new();
    for row in &galley.rows {
        for g in row.glyphs.iter().filter(|g| !g.uv_rect.is_nothing()) {
            let at = row.pos + g.pos.to_vec2() + g.uv_rect.offset;
            let uv = [g.uv_rect.min, g.uv_rect.max].map(|c| c.map(i64::from));
            glyphs.push(([at.x.round() as i64, at.y.round() as i64], uv, f64::from(row.pos.y + g.pos.y)));
        }
    }
    let grow = if bold { (em * 0.035).clamp(0.5, 24.0) } else { 0.0 };
    let pad = grow.ceil() as i64;
    let lo = [0, 1].map(|k| glyphs.iter().map(|g| g.0[k]).min().map(|v| v - pad));
    let size = |uv: &[[i64; 2]; 2], k: usize| uv[1][k] - uv[0][k];
    let hi = [0, 1].map(|k| glyphs.iter().map(|g| g.0[k] + size(&g.1, k)).max().map(|v| v + pad));
    let ([Some(x0), Some(y0)], [Some(x1), Some(y1)]) = (lo, hi) else { return None };
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut cover = vec![0.0f32; w * h];
    for (at, uv, _) in &glyphs {
        for y in 0..size(uv, 1) {
            for x in 0..size(uv, 0) {
                let from = (uv[0][1] + y) as usize * atlas.size[0] + (uv[0][0] + x) as usize;
                let to = ((at[1] - y0 + y) * w as i64 + at[0] - x0 + x) as usize;
                if let (Some(c), Some(p)) = (cover.get_mut(to), atlas.pixels.get(from)) {
                    *c = c.max(f32::from(p.a()) / 255.0);
                }
            }
        }
    }
    if grow > 0.0 {
        cover = thicker(&cover, w, h, grow);
    }
    let foot = glyphs.first().map_or(0.0, |g| g.2) - y0 as f64;
    Some(Ink { w, h, cover, foot })
}

/// Every stroke gains `r` pixels on each side.
fn thicker(src: &[f32], w: usize, h: usize, r: f32) -> Vec<f32> {
    let n = r.ceil() as i64;
    let mut disc = Vec::new();
    for dy in -n..=n {
        for dx in -n..=n {
            let k = (r + 0.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
            if k > 0.0 {
                disc.push((dx, dy, k));
            }
        }
    }
    let mut out = src.to_vec();
    for (i, c) in src.iter().enumerate().filter(|(_, c)| **c > 0.0) {
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for (dx, dy, k) in &disc {
            let (u, v) = (x + dx, y + dy);
            if u >= 0 && v >= 0 && u < w as i64 && v < h as i64 {
                let o = &mut out[(v * w as i64 + u) as usize];
                *o = o.max(c * k);
            }
        }
    }
    out
}

/// The picture, `px` pixels per unit, and how much the text had to shrink to fit (1: not at all).
pub(super) fn draw(s: &Sign, px: f64) -> (RgbaImage, f64) {
    let [w, h] = s.size.map(|v| (v * px).round().max(1.0));
    let bg = s.background.map(f32::from);
    let mut c = Canvas { w: w as usize, h: h as usize, px: vec![bg; w as usize * h as usize] };
    // What is left for the symbol and the text: left, top, right, bottom.
    let mut free = [0.0, 0.0, w, h];
    if let Some(b) = s.band {
        let size = b.size * px;
        let (min, max) = match b.side {
            0 => ([0.0, 0.0], [size, h]),
            1 => ([w - size, 0.0], [w, h]),
            2 => ([0.0, 0.0], [w, size]),
            _ => ([0.0, h - size], [w, h]),
        };
        c.rect(min, max, b.color);
        if b.striped {
            let step = (size * 1.6).max(4.0);
            c.shape(min, max, [26, 27, 30], &|x, y| {
                let t: f64 = (x + y) / step;
                x >= min[0] && x < max[0] && y >= min[1] && y < max[1] && t.rem_euclid(1.0) < 0.5
            });
        }
        match b.side {
            0 => free[0] = size,
            1 => free[2] = w - size,
            2 => free[1] = size,
            _ => free[3] = h - size,
        }
    }
    if let Some((size, color)) = s.border {
        let t = (size * px).max(1.0);
        for (min, max) in [([0.0, 0.0], [w, t]), ([0.0, h - t], [w, h]), ([0.0, 0.0], [t, h]), ([w - t, 0.0], [w, h])] {
            c.rect(min, max, color);
        }
        free = [free[0].max(t), free[1].max(t), free[2].min(w - t), free[3].min(h - t)];
    }
    let pad = (free[3] - free[1]).min(free[2] - free[0]) * 0.12;
    free = [free[0] + pad, free[1] + pad, free[2] - pad, free[3] - pad];
    if s.symbol != "none" && free[2] > free[0] && free[3] > free[1] {
        let (fw, fh) = (free[2] - free[0], free[3] - free[1]);
        let text = s.lines.iter().any(|l| !l.text.trim().is_empty());
        // Beside the text on a wide board, above it on a tall one.
        let wide = fw >= fh * 1.2;
        let side = if !text {
            fw.min(fh)
        } else if wide {
            fh.min(fw * 0.34)
        } else {
            fw.min(fh * 0.45)
        };
        let (cx, cy) = match (text, wide) {
            (false, _) => ((free[0] + free[2]) / 2.0, (free[1] + free[3]) / 2.0),
            (true, true) if s.symbol == "arrow_right" => (free[2] - side / 2.0, (free[1] + free[3]) / 2.0),
            (true, true) => (free[0] + side / 2.0, (free[1] + free[3]) / 2.0),
            (true, false) => ((free[0] + free[2]) / 2.0, free[1] + side / 2.0),
        };
        let r = side / 2.0;
        let symbol = s.symbol;
        c.shape([cx - r, cy - r], [cx + r, cy + r], s.symbol_color, &|x, y| {
            on_symbol(symbol, (x - cx) / r, (y - cy) / r)
        });
        if text {
            match (wide, symbol) {
                (true, "arrow_right") => free[2] -= side + pad,
                (true, _) => free[0] += side + pad,
                (false, _) => free[1] += side + pad,
            }
        }
    }
    let shrink = text(&mut c, s, px, free);
    let pixels =
        c.px.iter().flat_map(|p| [p[0], p[1], p[2], 255.0].map(|v| v.round().clamp(0.0, 255.0) as u8)).collect();
    (RgbaImage { width: w as u32, height: h as u32, pixels }, shrink)
}

fn text(c: &mut Canvas, s: &Sign, px: f64, free: [f64; 4]) -> f64 {
    let lines: Vec<&Line> = s.lines.iter().filter(|l| !l.text.trim().is_empty()).collect();
    let (fw, fh) = ((free[2] - free[0]).max(1.0), (free[3] - free[1]).max(1.0));
    if lines.is_empty() {
        return 1.0;
    }
    let options =
        TextOptions { max_texture_side: 8192, font_hinting: false, subpixel_binning: false, ..TextOptions::default() };
    let fonts = || Fonts::new(options, hp_app::fonts::definitions());
    // The height of a capital and the width of each line, for letters of 100 pixels.
    let mut probe = fonts();
    let cap = ink(&mut probe, "H", 100.0, false).map_or(72.0, |i| i.h as f64) / 100.0;
    let width = |probe: &mut Fonts, l: &Line| ink(probe, &l.text, 100.0, l.bold).map_or(0.0, |i| i.w as f64) / 100.0;
    const GAP: f64 = 0.75;
    let tall = |k: f64| {
        let sizes = lines.iter().map(|l| l.size * px * k);
        sizes.clone().sum::<f64>() + sizes.skip(1).map(|v| v * GAP).sum::<f64>()
    };
    let widest = lines.iter().map(|l| width(&mut probe, l) * l.size * px / cap).fold(0.0, f64::max);
    let shrink = 1.0f64.min(fw / widest.max(1.0)).min(fh / tall(1.0).max(1.0));
    let mut y = free[1] + (fh - tall(shrink)) / 2.0;
    let mut real = fonts();
    for (i, l) in lines.iter().enumerate() {
        let size = l.size * px * shrink;
        y += if i > 0 { size * GAP } else { 0.0 } + size;
        let Some(ink) = ink(&mut real, &l.text, (size / cap).clamp(4.0, 1200.0) as f32, l.bold) else { continue };
        let x = match s.align {
            0 => free[0] + (fw - ink.w as f64) / 2.0,
            1 => free[2] - ink.w as f64,
            _ => free[0],
        };
        let (x0, y0) = (x.round() as i64, (y - ink.foot).round() as i64);
        for (k, cover) in ink.cover.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            let (px, py) = (x0 + (k % ink.w) as i64, y0 + (k / ink.w) as i64);
            if px >= 0 && py >= 0 && (py as usize) < c.h && (px as usize) < c.w {
                c.blend(px as usize, py as usize, l.color, *cover);
            }
        }
        debug_assert!(ink.h > 0);
    }
    shrink
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(text: &str, size: f64) -> Sign {
        Sign {
            size: [128.0, 32.0],
            background: [20, 60, 120],
            border: None,
            band: None,
            symbol: "none",
            symbol_color: [255; 3],
            lines: vec![Line { text: text.to_owned(), size, color: [255, 255, 255], bold: false }],
            align: 0,
        }
    }

    /// The box of the pixels that are nearer to white than to the background.
    fn white(img: &RgbaImage) -> Option<[usize; 4]> {
        let w = img.width as usize;
        let at: Vec<(usize, usize)> =
            img.pixels.chunks(4).enumerate().filter(|(_, p)| p[0] > 150).map(|(i, _)| (i % w, i / w)).collect();
        let (x, y) = (at.iter().map(|p| p.0), at.iter().map(|p| p.1));
        Some([x.clone().min()?, y.clone().min()?, x.max()?, y.max()?])
    }

    #[test]
    fn letters_have_the_asked_height_and_stay_in_the_middle() {
        let (img, shrink) = draw(&sign("HALL", 12.0), 8.0);
        assert_eq!((img.width, img.height, shrink), (1024, 256, 1.0));
        let [x0, y0, x1, y1] = white(&img).unwrap();
        assert!((y1 - y0 + 1).abs_diff(96) <= 4, "{y0} {y1}");
        assert!((x0 + x1).abs_diff(1024) <= 8 && (y0 + y1).abs_diff(256) <= 12, "{x0} {x1} {y0} {y1}");
        let mut bold = sign("HALL", 12.0);
        bold.lines[0].bold = true;
        let count = |i: &RgbaImage| i.pixels.chunks(4).filter(|p| p[0] > 150).count();
        assert!(count(&draw(&bold, 8.0).0) > count(&img) * 11 / 10);
    }

    #[test]
    fn long_text_shrinks_and_never_leaves_the_board() {
        let mut s = sign("A very long name that cannot fit", 20.0);
        s.border = Some((1.0, [0, 0, 0]));
        s.symbol = "arrow_right";
        s.symbol_color = [255, 0, 0];
        let (img, shrink) = draw(&s, 8.0);
        assert!(shrink < 0.5, "{shrink}");
        let red: Vec<usize> =
            img.pixels.chunks(4).enumerate().filter(|(_, p)| p[0] > 200 && p[1] < 80).map(|(i, _)| i % 1024).collect();
        let text = img.pixels.chunks(4).enumerate().filter(|(_, p)| p[1] > 200).map(|(i, _)| i % 1024).max().unwrap();
        assert!(red.len() > 1000 && *red.iter().min().unwrap() > text, "the arrow is on the right of the text");
    }

    #[test]
    fn every_symbol_shows_and_accents_are_drawn() {
        for symbol in SYMBOLS.iter().skip(1) {
            let mut s = sign("", 8.0);
            s.symbol = symbol;
            assert!(white(&draw(&s, 4.0).0).is_some(), "{symbol}");
        }
        let (plain, accent) = (draw(&sign("E", 16.0), 8.0).0, draw(&sign("\u{c9}", 16.0), 8.0).0);
        let top = |i: &RgbaImage| white(i).unwrap()[1];
        assert!(top(&accent) < top(&plain), "the accent stands above the letter");
        let mut s = sign("X", 8.0);
        s.band = Some(Band { side: 0, size: 12.0, color: [232, 176, 18], striped: true });
        let img = draw(&s, 4.0).0;
        let colors: std::collections::HashSet<[u8; 2]> =
            img.pixels.chunks(4).step_by(7).map(|p| [p[0], p[2]]).collect();
        assert!(colors.contains(&[232, 18]) && colors.contains(&[26, 30]));
    }
}
