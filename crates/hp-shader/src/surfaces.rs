//! Clean surfaces made without any image: concrete, panels, floors, metal.

use serde_json::{Value, json};

use crate::graph::Graph;

#[derive(Clone, Copy, Debug)]
pub struct SurfaceInfo {
    pub id: &'static str,
    pub description: &'static str,
    /// Color of the material, 0 to 255.
    pub color: [u8; 3],
    /// Columns and rows of the plates, 0 when it has none.
    pub plates: [u32; 2],
    pub surface_prop: &'static str,
    /// Strength of the reflections, 0 for none.
    pub reflection: f32,
}

const fn info(
    id: &'static str,
    description: &'static str,
    color: [u8; 3],
    plates: [u32; 2],
    surface_prop: &'static str,
    reflection: f32,
) -> SurfaceInfo {
    SurfaceInfo { id, description, color, plates, surface_prop, reflection }
}

pub const SURFACES: &[SurfaceInfo] = &[
    info("cast_concrete", "Cast concrete plates with their tie holes.", [158, 160, 160], [2, 2], "concrete", 0.0),
    info("smooth_concrete", "Plain concrete without joints.", [150, 152, 152], [0, 0], "concrete", 0.0),
    info("wall_panels", "Smooth wall panels with thin joints.", [206, 209, 209], [4, 2], "plaster", 0.03),
    info("resin_floor", "A smooth, slightly shiny floor in large tiles.", [132, 137, 142], [4, 4], "tile", 0.1),
    info("ceiling_tiles", "Light ceiling tiles.", [196, 199, 200], [8, 8], "plaster", 0.0),
    info("tread_plate", "Metal tread plate.", [88, 92, 98], [0, 0], "metalgrate", 0.06),
    info("painted_metal", "Evenly painted metal.", [168, 172, 176], [0, 0], "metal", 0.05),
    info("hazard_stripes", "Slanted warning stripes, the color on near black.", [232, 176, 18], [0, 0], "metal", 0.0),
];

pub fn surface_info(id: &str) -> Option<&'static SurfaceInfo> {
    SURFACES.iter().find(|s| s.id == id)
}

/// What to change in a surface.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceSpec {
    pub color: [u8; 3],
    pub plates: [u32; 2],
    /// Second rows shifted by half a plate, like bricks.
    pub staggered: bool,
    pub seed: u32,
}

impl SurfaceInfo {
    pub fn spec(&self) -> SurfaceSpec {
        SurfaceSpec { color: self.color, plates: self.plates, staggered: false, seed: 1 }
    }
}

/// How one kind of surface looks.
struct Look {
    /// Darkest and brightest tone of the matter, as a share of the color.
    tone: [f32; 2],
    grain: i32,
    joint: f32,
    hole: f32,
    /// Tone of the joints, as a share of the color.
    gap: f32,
    normal: f32,
}

fn look(id: &str) -> Look {
    let plain = Look { tone: [0.95, 1.05], grain: 6, joint: 0.0, hole: 0.0, gap: 0.6, normal: 4.0 };
    match id {
        "cast_concrete" => Look { tone: [0.84, 1.14], grain: 4, joint: 0.0042, hole: 0.008, gap: 0.55, ..plain },
        "smooth_concrete" => Look { tone: [0.86, 1.13], grain: 4, ..plain },
        "wall_panels" => Look { tone: [0.985, 1.015], joint: 0.003, gap: 0.66, ..plain },
        "resin_floor" => Look { tone: [0.95, 1.05], joint: 0.0028, gap: 0.7, normal: 2.5, ..plain },
        "ceiling_tiles" => Look { tone: [0.98, 1.02], joint: 0.003, gap: 0.72, ..plain },
        _ => plain,
    }
}

/// The graph of a surface: a base color and, when there is some relief, a normal map.
pub fn surface(id: &str, spec: &SurfaceSpec) -> Option<Graph> {
    surface_info(id)?;
    build(id, spec).ok()
}

fn build(id: &str, spec: &SurfaceSpec) -> Result<Graph, String> {
    let mut g = Graph::new();
    (g.settings.width, g.settings.height) = (1024, 1024);
    let add = |g: &mut Graph, kind: &str, x: f32, y: f32, params: &[(&str, Value)]| {
        g.add_with(kind, [x * 230.0, y * 170.0], params)
    };
    let look = look(id);
    let set = |g: &mut Graph, node: u32, pin: &str, tone: f32| {
        g.set_input_default(node, pin, &[tone, tone, tone, 1.0]).map_err(|e| e.to_string())
    };
    // The matter: soft clouds between its darkest and its brightest tone, all in gray.
    let noise =
        [("scale", json!(look.grain)), ("octaves", json!(7)), ("gain", json!(0.62)), ("seed", json!(spec.seed))];
    let clouds = add(&mut g, "noise", 0.0, 0.0, &noise)?;
    let spread = add(&mut g, "smoothstep", 1.0, 0.0, &[])?;
    g.connect(clouds, "value", spread, "color")?;
    let mut tone = add(&mut g, "lerp", 2.0, 0.0, &[])?;
    set(&mut g, tone, "a", look.tone[0])?;
    set(&mut g, tone, "b", look.tone[1])?;
    g.connect(spread, "result", tone, "t")?;
    let mut height = None;
    if id == "tread_plate" {
        let bars = add(&mut g, "tread", 1.0, 1.0, &[("count", json!(32))])?;
        let mix = add(&mut g, "lerp", 3.0, 0.0, &[])?;
        set(&mut g, mix, "b", 1.22)?;
        g.connect(tone, "result", mix, "a")?;
        g.connect(bars, "value", mix, "t")?;
        tone = mix;
        height = Some((bars, "value"));
    } else if spec.plates.iter().all(|n| *n > 0) {
        let params = [
            ("columns", json!(spec.plates[0])),
            ("rows", json!(spec.plates[1])),
            ("joint", json!(look.joint)),
            ("hole", json!(look.hole)),
            ("shift", json!(if spec.staggered { 0.5 } else { 0.0 })),
            ("seed", json!(spec.seed)),
        ];
        let plates = add(&mut g, "panels", 1.0, 1.0, &params)?;
        let mix = add(&mut g, "lerp", 3.0, 0.0, &[])?;
        set(&mut g, mix, "a", look.gap)?;
        g.connect(tone, "result", mix, "b")?;
        g.connect(plates, "height", mix, "t")?;
        tone = mix;
        height = Some((plates, "height"));
    }
    // One node holds the color of the whole surface.
    let [r, gr, b] = spec.color.map(|c| f32::from(c) / 255.0);
    let color = add(&mut g, "color", 3.0, -1.0, &[("color", json!([r, gr, b, 1.0]))])?;
    let mut base = add(&mut g, "multiply", 4.0, 0.0, &[])?;
    g.connect(tone, "result", base, "a")?;
    g.connect(color, "color", base, "b")?;
    if id == "hazard_stripes" {
        let bands = add(&mut g, "stripes", 4.0, 1.0, &[("count_x", json!(4)), ("count_y", json!(4))])?;
        let mix = add(&mut g, "lerp", 5.0, 0.0, &[])?;
        set(&mut g, mix, "a", 0.105)?;
        g.connect(base, "result", mix, "b")?;
        g.connect(bands, "value", mix, "t")?;
        base = mix;
    }
    let out = add(&mut g, "output", 6.0, 0.0, &[])?;
    g.connect(base, "result", out, "color")?;
    if let Some((node, pin)) = height {
        let n = add(&mut g, "height_to_normal", 4.0, 1.0, &[("strength", json!(look.normal))])?;
        g.connect(node, pin, n, "value")?;
        let out = add(&mut g, "output", 6.0, 1.0, &[("target", json!("normalmap"))])?;
        g.connect(n, "color", out, "color")?;
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use hp_vtf::RgbaImage;

    use super::*;
    use crate::{EvalOptions, ImageCache, ImageLoader, Severity, evaluate};

    struct NoImage;

    impl ImageLoader for NoImage {
        fn load(&self, source: &str, _: u32) -> Result<RgbaImage, String> {
            Err(source.to_owned())
        }
    }

    fn mean(img: &RgbaImage) -> [f64; 3] {
        let n = (img.pixels.len() / 4) as f64;
        [0, 1, 2].map(|k| img.pixels.chunks(4).map(|p| f64::from(p[k])).sum::<f64>() / n)
    }

    #[test]
    fn every_surface_needs_no_image_keeps_its_color_and_tiles() {
        for s in SURFACES {
            let g = surface(s.id, &s.spec()).unwrap();
            let bad: Vec<_> = g.validate().into_iter().filter(|d| d.severity != Severity::Info).collect();
            assert!(bad.is_empty(), "{}: {bad:?}", s.id);
            let opts = EvalOptions { width: 128, height: 128, outputs: true, ..EvalOptions::default() };
            let e = evaluate(&g, &NoImage, &ImageCache::new(), &opts);
            assert!(e.diagnostics.is_empty(), "{}: {:?}", s.id, e.diagnostics);
            let relief = s.plates[0] > 0 || s.id == "tread_plate";
            assert_eq!(e.outputs.len(), if relief { 2 } else { 1 }, "{}", s.id);
            let img = &e.outputs[0].image;
            let m = mean(img);
            if s.id != "hazard_stripes" {
                for k in 0..3 {
                    assert!((m[k] - f64::from(s.color[k])).abs() < 18.0, "{}: {m:?} for {:?}", s.id, s.color);
                }
            }
            // The left and the right columns follow each other like any two columns.
            let col = |x: usize| (0..128).map(move |y| f64::from(img.pixels[(y * 128 + x) * 4]));
            let gap = |a: usize, b: usize| col(a).zip(col(b)).map(|(p, q)| (p - q).abs()).sum::<f64>() / 128.0;
            let usual = (0..127).map(|x| gap(x, x + 1)).fold(0.0, f64::max);
            assert!(gap(127, 0) <= usual + 2.0, "{}: {} against {usual}", s.id, gap(127, 0));
        }
        assert!(surface("nope", &SURFACES[0].spec()).is_none());
    }
}
