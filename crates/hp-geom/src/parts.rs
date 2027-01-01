//! Objects made of small convex brushes: bars, railings, lattices and plain furniture.
//!
//! A piece of furniture stands on its origin, the middle of its back at floor level, and its front looks at +X, like the
//! models of the engine: placed on a wall, it turns with the yaw of that wall.

use glam::{DMat3, DVec3};
use hp_vmf::{Side, TexAxis};

use crate::{GeomError, hull_solid};

pub const MAX_PARTS: usize = 8192;
/// Nothing thinner is made: the compiler would drop it.
const THIN: f64 = 0.25;

/// A material for the faces that look in one direction.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub towards: DVec3,
    pub material: String,
    /// The whole picture once on the face, instead of a repeated texture.
    pub fit: bool,
}

/// A convex brush.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub points: Vec<DVec3>,
    pub material: String,
    pub skins: Vec<Skin>,
}

impl Part {
    pub fn new(points: Vec<DVec3>, material: &str) -> Self {
        Self { points, material: material.to_owned(), skins: Vec::new() }
    }

    pub fn block(a: DVec3, b: DVec3, material: &str) -> Self {
        let (lo, hi) = (a.min(b), a.max(b));
        let pick = |i: usize, k: usize| if i >> k & 1 == 1 { hi[k] } else { lo[k] };
        Self::new((0..8).map(|i| DVec3::new(pick(i, 0), pick(i, 1), pick(i, 2))).collect(), material)
    }

    pub fn skin(mut self, towards: DVec3, material: &str, fit: bool) -> Self {
        self.skins.push(Skin { towards, material: material.to_owned(), fit });
        self
    }

    /// Turns around the vertical axis, in degrees, then moves.
    pub fn placed(&self, at: DVec3, yaw: f64) -> Self {
        let turn = DMat3::from_rotation_z(yaw.to_radians());
        Self {
            points: self.points.iter().map(|p| turn * *p + at).collect(),
            material: self.material.clone(),
            skins: self.skins.iter().map(|s| Skin { towards: turn * s.towards, ..s.clone() }).collect(),
        }
    }

    /// The sides of the brush, and those that show one whole picture. Textures read upright from outside; on top,
    /// from the front, whose yaw is `yaw`.
    pub fn sides(
        &self,
        yaw: f64,
        scale: f64,
        lightmap: i32,
        next: &mut dyn FnMut() -> u32,
    ) -> Result<(Vec<Side>, Vec<usize>), GeomError> {
        let mut sides = hull_solid(&self.points, &self.material, scale, lightmap, next)?;
        let side_way = DMat3::from_rotation_z(yaw.to_radians()) * DVec3::Y;
        let mut fitted = Vec::new();
        for (i, s) in sides.iter_mut().enumerate() {
            let n = s.normal();
            let right = if n.z.abs() > 0.999 { side_way } else { DVec3::Z.cross(n).normalize_or(side_way) };
            let down = -n.cross(right);
            s.uaxis = TexAxis { axis: right, shift: 0.0, scale };
            s.vaxis = TexAxis { axis: down, shift: 0.0, scale };
            if let Some(k) = self.skins.iter().find(|k| k.towards.dot(n) > 0.99) {
                s.material = k.material.clone();
                if k.fit {
                    fitted.push(i);
                }
            }
        }
        Ok((sides, fitted))
    }
}

fn bad(e: impl Into<String>) -> GeomError {
    GeomError::InvalidInput(e.into())
}

/// The two directions across a bar: sideways, and up as much as possible.
fn across(way: DVec3, roll: f64) -> (DVec3, DVec3) {
    let side = way.cross(DVec3::Z).try_normalize().filter(|_| way.z.abs() < 0.999).unwrap_or(DVec3::Y);
    let up = side.cross(way);
    let (s, c) = roll.to_radians().sin_cos();
    (side * c + up * s, up * c - side * s)
}

fn way(a: DVec3, b: DVec3) -> Result<DVec3, GeomError> {
    (b - a).try_normalize().filter(|_| a.distance(b) >= THIN).ok_or_else(|| bad("two ends are at the same place"))
}

/// A straight bar of `width` by `height` between two points, on its axis.
pub fn beam(a: DVec3, b: DVec3, width: f64, height: f64, roll: f64, material: &str) -> Result<Part, GeomError> {
    let (s, u) = across(way(a, b)?, roll);
    let (s, u) = (s * width.max(THIN) / 2.0, u * height.max(THIN) / 2.0);
    let points = [a, b].into_iter().flat_map(|p| [p - s - u, p + s - u, p + s + u, p - s + u]).collect();
    Ok(Part::new(points, material))
}

/// A round bar, or a cone when the two radii differ.
pub fn cylinder(a: DVec3, b: DVec3, radii: [f64; 2], sides: u32, material: &str) -> Result<Part, GeomError> {
    let (s, u) = across(way(a, b)?, 0.0);
    let turn = std::f64::consts::TAU / f64::from(sides.clamp(3, 64));
    let ring = |p: DVec3, r: f64| {
        (0..if r < THIN { 1 } else { sides.clamp(3, 64) }).map(move |i| {
            let (y, x) = (turn * (f64::from(i) + 0.5)).sin_cos();
            p + (s * x + u * y) * if r < THIN { 0.0 } else { r }
        })
    };
    if radii[0].max(radii[1]) < THIN {
        return Err(bad("a cylinder needs a radius"));
    }
    Ok(Part::new(ring(a, radii[0]).chain(ring(b, radii[1])).collect(), material))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Railing {
    pub height: f64,
    /// Longest distance between two posts.
    pub spacing: f64,
    /// Thickness of the posts and of the rails.
    pub bar: f64,
    /// Number of rails, the hand rail included.
    pub rails: u32,
    /// Height of the board along the floor, 0 for none.
    pub toe: f64,
    pub material: String,
    pub toe_material: String,
}

/// Posts and rails along points of the floor. Posts stay upright on a slope.
pub fn railing(path: &[DVec3], r: &Railing) -> Result<Vec<Part>, GeomError> {
    let mut path = path.to_vec();
    path.dedup_by(|a, b| a.distance(*b) < THIN);
    if path.len() < 2 {
        return Err(bad("a railing needs two different points"));
    }
    if r.height < r.bar * 2.0 || r.spacing < r.bar * 2.0 || r.bar < THIN {
        return Err(bad("the height and the spacing of a railing must be larger than its bars"));
    }
    let closed = path[0].distance(path[path.len() - 1]) < THIN;
    let mut posts = vec![path[0]];
    let mut out = Vec::new();
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dir = way(a, b)?;
        let n = (a.distance(b) / r.spacing).ceil().max(1.0) as u32;
        posts.extend((1..=n).map(|i| a.lerp(b, f64::from(i) / f64::from(n))));
        // The rails reach the far face of the corner posts.
        let more = dir * (r.bar / 2.0);
        for i in 0..r.rails.clamp(1, 16) {
            let z = DVec3::Z * (r.height * (1.0 - f64::from(i) / f64::from(r.rails.max(1))) - r.bar / 2.0);
            out.push(beam(a + z - more, b + z + more, r.bar, r.bar, 0.0, &r.material)?);
        }
        if r.toe >= THIN {
            let z = DVec3::Z * (r.toe / 2.0);
            out.push(beam(a + z - more, b + z + more, (r.bar / 2.0).max(THIN), r.toe, 0.0, &r.toe_material)?);
        }
    }
    if closed {
        posts.pop();
    }
    let half = DVec3::new(r.bar / 2.0, r.bar / 2.0, 0.0);
    out.extend(
        posts.iter().map(|p| Part::block(*p - half, *p + half + DVec3::Z * (r.height - r.bar / 2.0), &r.material)),
    );
    Ok(out)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lattice {
    /// Width at each end, from outside to outside.
    pub widths: [f64; 2],
    pub bar: f64,
    /// Thickness of the braces.
    pub brace: f64,
    pub bays: u32,
    /// Two braces per panel instead of one.
    pub crossed: bool,
    pub material: String,
}

/// A mast or a girder: four legs joined by braces.
pub fn lattice(a: DVec3, b: DVec3, l: &Lattice) -> Result<Vec<Part>, GeomError> {
    if l.widths[0].min(l.widths[1]) < l.bar * 2.0 || l.brace < THIN || l.bar < THIN {
        return Err(bad("a lattice must be wider than two of its bars"));
    }
    let (s, u) = across(way(a, b)?, 0.0);
    let corner = |t: f64, k: usize| {
        let w = (l.widths[0] + (l.widths[1] - l.widths[0]) * t - l.bar) / 2.0;
        let (x, y) = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)][k % 4];
        a.lerp(b, t) + (s * x + u * y) * w
    };
    let mut out = Vec::new();
    for k in 0..4 {
        out.push(beam(corner(0.0, k), corner(1.0, k), l.bar, l.bar, 0.0, &l.material)?);
    }
    let n = l.bays.clamp(1, 64);
    let at = |i: u32| f64::from(i) / f64::from(n);
    for i in 0..=n {
        for k in 0..4 {
            let (p, q) = (corner(at(i), k), corner(at(i), k + 1));
            out.push(beam(p, q, l.brace, l.brace, 0.0, &l.material)?);
            if i < n {
                let (lean, back) = if (i as usize + k).is_multiple_of(2) { (k, k + 1) } else { (k + 1, k) };
                out.push(beam(corner(at(i), lean), corner(at(i + 1), back), l.brace, l.brace, 0.0, &l.material)?);
                if l.crossed {
                    out.push(beam(corner(at(i), back), corner(at(i + 1), lean), l.brace, l.brace, 0.0, &l.material)?);
                }
            }
        }
    }
    Ok(out)
}

/// The materials of a piece of furniture.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub main: String,
    pub accent: String,
    pub dark: String,
    pub glass: String,
    /// Picture of a door, of a drawer or of a screen, shown whole.
    pub front: Option<String>,
}

fn room_for(size: DVec3, least: [f64; 3], what: &str) -> Result<(), GeomError> {
    if size.is_finite() && (0..3).all(|k| size[k] >= least[k]) {
        return Ok(());
    }
    let [d, w, h] = least;
    Err(bad(format!("a {what} is at least {d} deep, {w} wide and {h} high")))
}

/// A box from the back, `y` from the middle, in units.
fn slab(x: [f64; 2], y: [f64; 2], z: [f64; 2], material: &str) -> Part {
    Part::block(DVec3::new(x[0], y[0], z[0]), DVec3::new(x[1], y[1], z[1]), material)
}

/// `size` is the depth, the width and the height. Screens stand on it.
pub fn desk(size: DVec3, screens: u32, look: &Look) -> Result<Vec<Part>, GeomError> {
    room_for(size, [16.0, 24.0, 20.0], "desk")?;
    let (d, w, h) = (size.x, size.y / 2.0, size.z);
    let mut out = vec![
        slab([0.0, d], [-w, w], [h - 2.0, h], &look.main),
        slab([d - 1.0, d + 0.25], [-w, w], [h - 3.0, h - 1.0], &look.accent),
        slab([1.0, d - 2.0], [-w, 2.0 - w], [0.0, h - 2.0], &look.dark),
        slab([1.0, d - 2.0], [w - 2.0, w], [0.0, h - 2.0], &look.dark),
        slab([2.0, 3.0], [2.0 - w, w - 2.0], [6.0, h - 2.0], &look.main),
    ];
    let screens = screens.min((size.y / 24.0) as u32);
    let step = size.y / f64::from(screens.max(1));
    for i in 0..screens {
        let y = -w + step * (f64::from(i) + 0.5);
        let half = (step / 2.0 - 2.0).min(13.0);
        out.push(slab([3.0, 8.0], [y - 4.0, y + 4.0], [h, h + 0.5], &look.dark));
        out.push(slab([4.0, 5.0], [y - 1.0, y + 1.0], [h + 0.5, h + 6.0], &look.dark));
        let panel = slab([5.0, 6.0], [y - half, y + half], [h + 4.0, h + 4.0 + half * 1.2], &look.dark);
        out.push(match &look.front {
            Some(f) => panel.skin(DVec3::X, f, true),
            None => panel,
        });
        out.push(slab([d - 9.0, d - 4.0], [y - 7.0, y + 7.0], [h, h + 0.75], &look.dark));
    }
    Ok(out)
}

/// Lockers, server racks, cupboards: a row of doors on a foot.
pub fn cabinet(size: DVec3, doors: u32, look: &Look) -> Result<Vec<Part>, GeomError> {
    room_for(size, [6.0, 6.0, 12.0], "cabinet")?;
    let (d, w, h) = (size.x, size.y / 2.0, size.z);
    let doors = doors.clamp(1, 64).min((size.y / 4.0) as u32);
    let mut out = vec![
        slab([0.0, d - 2.0], [-w, w], [0.0, 3.0], &look.dark),
        slab([0.0, d - 0.75], [-w, w], [3.0, h], &look.main),
    ];
    let step = size.y / f64::from(doors);
    for i in 0..doors {
        let y = -w + step * f64::from(i);
        let door = slab([d - 0.75, d], [y + 0.25, y + step - 0.25], [3.5, h - 0.5], &look.main);
        out.push(match &look.front {
            Some(f) => door.skin(DVec3::X, f, true),
            None => door,
        });
        if look.front.is_none() {
            let (z, edge) = (h * 0.5, y + step - 2.0);
            out.push(slab([d, d + 0.5], [edge - 0.75, edge], [z, z + 5.0], &look.dark));
        }
    }
    Ok(out)
}

/// A table, or a bench when it is low: a top on two frames.
pub fn table(size: DVec3, look: &Look) -> Result<Vec<Part>, GeomError> {
    room_for(size, [8.0, 16.0, 8.0], "table")?;
    let (d, w, h) = (size.x, size.y / 2.0, size.z);
    let mut out = vec![slab([0.0, d], [-w, w], [h - 2.0, h], &look.main)];
    for s in [-1.0, 1.0] {
        let y = s * (w - 4.0);
        let leg = [y - 1.0, y + 1.0];
        out.push(slab([1.0, 3.0], leg, [0.0, h - 2.0], &look.dark));
        out.push(slab([d - 3.0, d - 1.0], leg, [0.0, h - 2.0], &look.dark));
        out.push(slab([3.0, d - 3.0], leg, [h - 4.0, h - 2.0], &look.dark));
    }
    Ok(out)
}

/// Boards between two uprights.
pub fn shelf(size: DVec3, boards: u32, look: &Look) -> Result<Vec<Part>, GeomError> {
    room_for(size, [6.0, 16.0, 16.0], "shelf")?;
    let (d, w, h) = (size.x, size.y / 2.0, size.z);
    let mut out =
        vec![slab([0.0, d], [-w, 1.5 - w], [0.0, h], &look.dark), slab([0.0, d], [w - 1.5, w], [0.0, h], &look.dark)];
    let n = boards.clamp(2, 24).min((h / 4.0) as u32);
    for i in 0..n {
        let z = 3.0 + (h - 4.5) * f64::from(i) / f64::from(n - 1);
        out.push(slab([0.0, d], [1.5 - w, w - 1.5], [z, z + 1.0], &look.main));
    }
    Ok(out)
}

/// A glass case on a base, for what one shows or keeps away.
pub fn glass_case(size: DVec3, look: &Look) -> Result<Vec<Part>, GeomError> {
    room_for(size, [16.0, 16.0, 32.0], "glass case")?;
    let (d, w, h) = (size.x, size.y / 2.0, size.z);
    let foot = (h * 0.42).round();
    let mut out = vec![
        slab([0.0, d], [-w, w], [0.0, foot - 2.0], &look.dark),
        slab([-0.5, d + 0.5], [-w - 0.5, w + 0.5], [foot - 2.0, foot], &look.main),
        slab([0.0, d], [-w, w], [h - 2.0, h], &look.dark),
        slab([0.5, 1.0], [2.0 - w, w - 2.0], [foot, h - 2.0], &look.glass),
        slab([d - 1.0, d - 0.5], [2.0 - w, w - 2.0], [foot, h - 2.0], &look.glass),
        slab([2.0, d - 2.0], [0.5 - w, 1.0 - w], [foot, h - 2.0], &look.glass),
        slab([2.0, d - 2.0], [w - 1.0, w - 0.5], [foot, h - 2.0], &look.glass),
    ];
    for (x, y) in [(0.0, -w), (d - 2.0, -w), (0.0, w - 2.0), (d - 2.0, w - 2.0)] {
        out.push(slab([x, x + 2.0], [y, y + 2.0], [foot, h - 2.0], &look.dark));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::float_cmp)]

    use super::*;
    use crate::{Aabb, build_solid};

    fn look() -> Look {
        let m = |s: &str| s.to_owned();
        Look { main: m("main"), accent: m("accent"), dark: m("dark"), glass: m("glass"), front: Some(m("front")) }
    }

    fn built(parts: &[Part]) -> Aabb {
        let mut id = 0;
        let mut all = Vec::new();
        for p in parts {
            let (sides, _) = p
                .sides(0.0, 0.25, 16, &mut || {
                    id += 1;
                    id
                })
                .unwrap();
            let g = build_solid(&sides);
            assert!(g.volume() > 0.0 && g.vertices().count() >= 4, "{p:?}");
            all.extend(g.vertices());
        }
        Aabb::from_points(all)
    }

    fn near(a: DVec3, b: DVec3) -> bool {
        a.distance(b) < 0.01
    }

    #[test]
    fn bars_go_from_one_point_to_the_other() {
        let b = built(&[beam(DVec3::ZERO, DVec3::new(0.0, 0.0, 100.0), 4.0, 8.0, 0.0, "m").unwrap()]);
        assert!(near(b.size(), DVec3::new(8.0, 4.0, 100.0)) || near(b.size(), DVec3::new(4.0, 8.0, 100.0)), "{b:?}");
        let b = built(&[beam(DVec3::ZERO, DVec3::new(100.0, 0.0, 0.0), 4.0, 8.0, 0.0, "m").unwrap()]);
        assert!(near(b.size(), DVec3::new(100.0, 4.0, 8.0)), "height is up: {b:?}");
        built(&[beam(DVec3::ZERO, DVec3::new(30.0, 50.0, 70.0), 4.0, 8.0, 30.0, "m").unwrap()]);
        let b = built(&[cylinder(DVec3::ZERO, DVec3::new(0.0, 0.0, 50.0), [10.0, 0.0], 8, "m").unwrap()]);
        assert!((b.size().z - 50.0).abs() < 0.01 && b.size().x > 18.0);
        assert!(beam(DVec3::ONE, DVec3::ONE, 4.0, 4.0, 0.0, "m").is_err());
    }

    #[test]
    fn a_railing_keeps_its_height_and_its_spacing_even_on_a_slope() {
        let r = Railing {
            height: 40.0,
            spacing: 64.0,
            bar: 2.0,
            rails: 2,
            toe: 4.0,
            material: "steel".to_owned(),
            toe_material: "toe".to_owned(),
        };
        let v = DVec3::new;
        let flat = railing(&[v(0.0, 0.0, 8.0), v(128.0, 0.0, 8.0), v(128.0, 100.0, 8.0)], &r).unwrap();
        // Two spans of 2 posts and the first post, two rails and a board per span.
        assert_eq!(flat.len(), 5 + 2 * 3);
        let b = built(&flat);
        assert!((b.max.z - 48.0).abs() < 0.01 && (b.min.z - 8.0).abs() < 0.01, "{b:?}");
        built(&railing(&[v(0.0, 0.0, 0.0), v(100.0, 0.0, 80.0)], &r).unwrap());
        let ring = [v(0.0, 0.0, 0.0), v(60.0, 0.0, 0.0), v(60.0, 60.0, 0.0), v(0.0, 60.0, 0.0), v(0.0, 0.0, 0.0)];
        assert_eq!(railing(&ring, &r).unwrap().len(), 4 + 4 * 3, "no post twice");
        assert!(railing(&ring[..1], &r).is_err());
    }

    #[test]
    fn a_lattice_fits_its_widths() {
        let l = Lattice {
            widths: [96.0, 48.0],
            bar: 6.0,
            brace: 3.0,
            bays: 5,
            crossed: true,
            material: "steel".to_owned(),
        };
        let parts = lattice(DVec3::ZERO, DVec3::new(0.0, 0.0, 400.0), &l).unwrap();
        assert_eq!(parts.len(), 4 + 6 * 4 + 5 * 4 * 2);
        let b = built(&parts);
        assert!((b.size().x - 96.0).abs() < 4.0 && (b.size().y - 96.0).abs() < 4.0, "{b:?}");
        assert!(lattice(DVec3::ZERO, DVec3::Z, &Lattice { widths: [8.0, 8.0], ..l }).is_err());
    }

    #[test]
    fn furniture_stands_on_the_floor_against_its_wall() {
        let (l, size) = (look(), DVec3::new(30.0, 72.0, 32.0));
        let all = [
            desk(size, 2, &l).unwrap(),
            cabinet(DVec3::new(20.0, 64.0, 80.0), 4, &l).unwrap(),
            table(size, &l).unwrap(),
            shelf(DVec3::new(16.0, 64.0, 80.0), 5, &l).unwrap(),
            glass_case(DVec3::new(48.0, 48.0, 72.0), &l).unwrap(),
        ];
        for parts in &all {
            let b = built(parts);
            assert!(b.min.z.abs() < 0.01 && b.min.x > -0.6 && (b.min.y + b.max.y).abs() < 0.01, "{b:?}");
        }
        let fronts =
            |parts: &[Part]| parts.iter().flat_map(|p| &p.skins).filter(|s| s.fit && s.towards == DVec3::X).count();
        assert_eq!((fronts(&all[0]), fronts(&all[1])), (2, 4), "one picture per screen and per door");
        assert!(desk(DVec3::splat(4.0), 0, &l).is_err());
    }

    #[test]
    fn pictures_read_upright_from_outside_whatever_the_yaw() {
        let part = Part::block(DVec3::ZERO, DVec3::new(1.0, 40.0, 20.0), "side").skin(DVec3::X, "picture", true);
        for yaw in [0.0, 90.0, 180.0, 215.0] {
            let turned = part.placed(DVec3::new(5.0, 6.0, 7.0), yaw);
            let (sides, fitted) = turned.sides(yaw, 0.25, 16, &mut || 1).unwrap();
            assert_eq!(fitted.len(), 1, "{yaw}");
            let s = &sides[fitted[0]];
            let towards = DMat3::from_rotation_z(f64::to_radians(yaw)) * DVec3::X;
            assert_eq!(s.material, "picture");
            assert!(s.normal().dot(towards) > 0.999);
            // Someone who looks at it has +u on their right and +v down.
            let right = (-towards).cross(DVec3::Z);
            assert!(s.uaxis.axis.dot(right) > 0.999 && s.vaxis.axis.dot(DVec3::Z) < -0.999, "{yaw}: {s:?}");
        }
    }
}
