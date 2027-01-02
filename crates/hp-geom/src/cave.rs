//! Natural rock on the inside of a box: every point of the six walls moves inwards to an organic shape. Openings stay
//! flush, so that a cave meets the doors and the tunnels that lead into it.

use glam::{DVec2, DVec3};

use crate::{Aabb, GeomError};

/// Depth of the brushes that carry the rock, inside the air.
const SHEET: f64 = 1.0;
/// The smallest side of a cave.
pub const MIN_SIDE: f64 = 64.0;
const MAX_TILES: usize = 2048;

/// A hill on the floor, flat on top: what a pylon or a building stands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mound {
    pub at: DVec2,
    pub top: f64,
    pub radius: f64,
    /// Units down for one unit away from the top.
    pub slope: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cave {
    pub air: Aabb,
    /// How far the rock comes out of the walls, about.
    pub depth: f64,
    /// 0 is smooth, 1 is very jagged.
    pub roughness: f64,
    /// Number of spikes hanging from the ceiling (default: by its area).
    pub stalactites: Option<u32>,
    pub mounds: Vec<Mound>,
    /// Boxes of air that lead in: the rock leaves them open and starts flush around them.
    pub open: Vec<Aabb>,
    /// Boxes the rock never enters.
    pub clear: Vec<Aabb>,
    /// Width of a displacement (default: from the depth).
    pub tile: Option<f64>,
    pub seed: u64,
}

struct Spike {
    at: DVec2,
    length: f64,
    radius: f64,
}

/// A brush that carries a displacement on one side.
#[derive(Clone, Debug, PartialEq)]
pub struct CaveTile {
    pub bounds: Aabb,
    /// Direction of the displaced side.
    pub normal: DVec3,
    /// Sides one sees from an opening.
    pub rims: Vec<DVec3>,
}

pub struct CaveRock {
    cave: Cave,
    inner: Aabb,
    spikes: Vec<Spike>,
    pub tile: f64,
    pub tiles: Vec<CaveTile>,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(x: i64, y: i64, z: i64, seed: u64) -> u64 {
    let mut h = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for v in [x, y, z] {
        h = (h ^ v as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 29;
    }
    h.wrapping_mul(0x94d0_49bb_1331_11eb) ^ (h >> 31)
}

fn unit(h: u64) -> f64 {
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Gradient noise, about -1 to 1.
fn noise(p: DVec3, seed: u64) -> f64 {
    let cell = p.floor();
    let f = p - cell;
    let w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let corner = |i: usize| {
        let o = DVec3::new((i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2) as f64);
        let c = cell + o;
        let h = hash(c.x as i64, c.y as i64, c.z as i64, seed);
        let g = DVec3::new(unit(h) - 0.5, unit(h.rotate_left(21)) - 0.5, unit(h.rotate_left(42)) - 0.5);
        let side = |w: f64, o: f64| if o > 0.5 { w } else { 1.0 - w };
        g.normalize_or(DVec3::X).dot(f - o) * side(w.x, o.x) * side(w.y, o.y) * side(w.z, o.z)
    };
    (0..8).map(corner).sum::<f64>() * 1.6
}

fn fbm(p: DVec3, seed: u64) -> f64 {
    (0..4).map(|o| noise(p * f64::from(1 << o), seed + o) * 0.5f64.powi(o as i32)).sum::<f64>() * 0.6
}

/// Sharp crests, 0 to 1.
fn ridge(p: DVec3, seed: u64) -> f64 {
    (1.0 - 2.0 * fbm(p, seed).abs()).clamp(0.0, 1.0)
}

/// Cuts from `lo` to `hi` at each of `at`, then in steps of about `tile`.
fn cuts(lo: f64, hi: f64, at: impl Iterator<Item = f64>, tile: f64) -> Vec<f64> {
    let mut ends: Vec<f64> = at.filter(|v| *v > lo + 1e-6 && *v < hi - 1e-6).chain([hi]).collect();
    ends.sort_by(f64::total_cmp);
    ends.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut out = vec![lo];
    for end in ends {
        let from = out[out.len() - 1];
        let n = ((end - from) / tile).ceil().max(1.0) as u32;
        out.extend((1..n).map(|i| (from + (end - from) * f64::from(i) / f64::from(n)).round_ties_even()));
        out.push(end);
    }
    out.dedup_by(|a, b| *a - *b < 1e-6);
    out
}

impl Cave {
    pub fn build(self) -> Result<CaveRock, GeomError> {
        let bad = |e: String| Err(GeomError::InvalidInput(e));
        let size = self.air.size();
        let small = size.min_element();
        if !size.is_finite() || small < MIN_SIDE {
            return bad(format!("a cave needs at least {MIN_SIDE} units on every axis"));
        }
        if !(self.depth >= 4.0 && self.depth <= small * 0.4) {
            return bad(format!("the rock of this cave can come out by 4 to {} units", (small * 0.4).floor()));
        }
        let inner = Aabb::new(self.air.min + SHEET, self.air.max - SHEET);
        if let Some(t) = self.tile.filter(|t| !(32.0..=1024.0).contains(t)) {
            return bad(format!("a displacement of {t} units: use 32 to 1024"));
        }
        let mut tile = self.tile.unwrap_or_else(|| ((self.depth * 1.25 / 32.0).round() * 32.0).clamp(64.0, 512.0));
        let mut tiles = self.tiles(&inner, tile);
        while tiles.len() > MAX_TILES {
            if self.tile.is_some() || tile >= 1024.0 {
                return bad(format!("{} displacements, at most {MAX_TILES}: use a larger tile", tiles.len()));
            }
            tile += 64.0;
            tiles = self.tiles(&inner, tile);
        }
        let mut rock = CaveRock { spikes: Vec::new(), cave: self, inner, tile, tiles };
        rock.hang();
        Ok(rock)
    }

    fn tiles(&self, inner: &Aabb, tile: f64) -> Vec<CaveTile> {
        // The same cuts on the six walls: the displacements share their corners.
        let at: [Vec<f64>; 3] = std::array::from_fn(|a| {
            cuts(inner.min[a], inner.max[a], self.open.iter().flat_map(|o| [o.min[a], o.max[a]]), tile)
        });
        let mut out = Vec::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for up in [false, true] {
                let wall = if up { self.air.max[axis] } else { self.air.min[axis] };
                let holes: Vec<&Aabb> =
                    self.open.iter().filter(|o| o.min[axis] <= wall + 1e-3 && o.max[axis] >= wall - 1e-3).collect();
                let open = |i: isize, j: isize| {
                    let mid = |c: &[f64], k: isize| {
                        let k = usize::try_from(k).ok()?;
                        Some((c.get(k)? + c.get(k + 1)?) / 2.0)
                    };
                    let (Some(p), Some(q)) = (mid(&at[u], i), mid(&at[v], j)) else { return false };
                    holes.iter().any(|o| p > o.min[u] && p < o.max[u] && q > o.min[v] && q < o.max[v])
                };
                for i in 0..at[u].len() - 1 {
                    for j in 0..at[v].len() - 1 {
                        let (x, y) = (i as isize, j as isize);
                        if open(x, y) {
                            continue;
                        }
                        let (mut lo, mut hi) = (self.air.min, self.air.max);
                        (lo[u], hi[u], lo[v], hi[v]) = (at[u][i], at[u][i + 1], at[v][j], at[v][j + 1]);
                        if up {
                            lo[axis] = inner.max[axis];
                        } else {
                            hi[axis] = inner.min[axis];
                        }
                        let dir =
                            |a: usize, s: f64| DVec3::from_array(std::array::from_fn(|k| if k == a { s } else { 0.0 }));
                        let rims = [(u, -1.0, x - 1, y), (u, 1.0, x + 1, y), (v, -1.0, x, y - 1), (v, 1.0, x, y + 1)]
                            .into_iter()
                            .filter(|(_, _, i, j)| open(*i, *j))
                            .map(|(a, s, _, _)| dir(a, s))
                            .collect();
                        let normal = dir(axis, if up { -1.0 } else { 1.0 });
                        out.push(CaveTile { bounds: Aabb::new(lo, hi), normal, rims });
                    }
                }
            }
        }
        out
    }
}

/// From a point to a box, 0 inside.
fn distance(b: &Aabb, p: DVec3) -> f64 {
    p.distance(p.clamp(b.min, b.max))
}

/// Where the segment from `p` to `q` enters a box, as a share of it.
fn enters(b: &Aabb, p: DVec3, q: DVec3) -> Option<f64> {
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for a in 0..3 {
        let d = q[a] - p[a];
        if d.abs() < 1e-9 {
            if p[a] <= b.min[a] || p[a] >= b.max[a] {
                return None;
            }
            continue;
        }
        let (s, t) = ((b.min[a] - p[a]) / d, (b.max[a] - p[a]) / d);
        from = from.max(s.min(t));
        to = to.min(s.max(t));
    }
    (from < to).then_some(from)
}

impl CaveRock {
    /// Places the spikes, away from what must stay clear.
    fn hang(&mut self) {
        let (c, size) = (&self.cave, self.inner.size());
        let d = c.depth;
        let count = c.stalactites.unwrap_or((size.x * size.y / (4.0 * d * d)).min(400.0) as u32).min(400);
        // A spike thinner than the mesh would not show.
        let thin = self.tile / 8.0 * 1.5;
        let mut tries = 0;
        while self.spikes.len() < count as usize && tries < count * 20 {
            tries += 1;
            let h = |k: i64| unit(hash(i64::from(tries), k, 7, c.seed));
            let radius = (d * (0.25 + 0.25 * h(0))).max(thin);
            let at = self.inner.min.truncate() + DVec2::new(h(1), h(2)) * size.truncate();
            let length = (d * (0.5 + 1.2 * h(3))).min(size.z * 0.45);
            let top =
                Aabb::new((at - radius).extend(self.inner.max.z - length - d), (at + radius).extend(self.inner.max.z));
            if !c.clear.iter().chain(&c.open).any(|b| b.expand(d * 0.25).intersects(&top)) {
                self.spikes.push(Spike { at, length, radius });
            }
        }
    }

    pub fn stalactites(&self) -> usize {
        self.spikes.len()
    }

    /// Where a point of the walls goes, and the share of the second layer of a blend there, 0 to 255.
    pub fn surface(&self, p: DVec3) -> (DVec3, f64) {
        let (c, b) = (&self.cave, &self.inner);
        let (d, s) = (c.depth, c.seed);
        let half = b.size() / 2.0;
        let middle = b.center();
        let (floor, ceiling) = (p.z - b.min.z < 1e-6, b.max.z - p.z < 1e-6);
        let low = 1.0 - smooth((p.z - b.min.z) / (2.0 * d));
        let alpha = (110.0 + 260.0 * fbm(p / (1.4 * d), s + 90) + 60.0 * low).clamp(0.0, 255.0);
        let gap = c.open.iter().map(|o| distance(o, p)).fold(f64::INFINITY, f64::min);
        if gap <= SHEET * 2.0 {
            return (p, alpha);
        }
        // The corners of the box are rounded.
        let round = (half.min_element() * 0.7).min(d * 3.0);
        let core = (p - middle).clamp(round - half, half - round);
        let out = (p - middle - core).normalize_or(DVec3::Z);
        let rounded = middle + core + out * round;
        let mut q = p + (rounded - p) * smooth(gap / (2.3 * d));
        // Large shapes, crests, layers of rock and small bumps.
        let w = p + DVec3::new(fbm(p / (2.5 * d), s + 11), fbm(p / (2.5 * d), s + 12), fbm(p / (2.5 * d), s + 13))
            * d
            * 0.5;
        let crest = ridge(w / (2.2 * d), s + 21).powi(2);
        let layers = ((w.z / (0.8 * d)).rem_euclid(1.0) - 0.5).abs() * 2.0;
        let sharp = 0.6 * crest + 0.25 * ridge(w / (0.9 * d), s + 31) + 0.12 * noise(w / (0.4 * d), s + 41);
        let wall = if floor || ceiling { 0.0 } else { 0.15 * layers };
        let rough = c.roughness.clamp(0.0, 1.0) * 2.0;
        let bulge = 0.65 * (0.5 + fbm(w / (4.0 * d), s + 51));
        let h = (bulge + rough * (sharp + wall)).max(0.0) * 0.75 * (1.0 - 0.6 * low);
        let depth = (h * d).min(half.min_element() * 0.8);
        q -= out * depth * smooth((gap - SHEET) / (1.5 * d));
        if ceiling {
            for k in &self.spikes {
                let near = (1.0 - q.truncate().distance(k.at) / k.radius).clamp(0.0, 1.0);
                q.z -= k.length * near.powf(1.3);
            }
        }
        if floor {
            for m in &c.mounds {
                let away = q.truncate().distance(m.at) - m.radius;
                let rubble = noise(p / (0.35 * d), s + 61) * d * 0.2 * smooth(away / (0.5 * d));
                q.z = q.z.max(m.top - away.max(0.0) * m.slope + rubble);
            }
        }
        for clear in &c.clear {
            let keep = clear.expand(self.tile / 16.0);
            if let Some(t) = enters(&keep, p, q) {
                q = p + (q - p) * t;
            }
        }
        (q.clamp(b.min, b.max), alpha)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn cave() -> Cave {
        Cave {
            air: Aabb::new(DVec3::ZERO, DVec3::new(2048.0, 1536.0, 1024.0)),
            depth: 160.0,
            roughness: 0.5,
            stalactites: None,
            mounds: vec![Mound { at: DVec2::new(700.0, 700.0), top: 300.0, radius: 96.0, slope: 1.5 }],
            open: vec![Aabb::new(DVec3::new(2048.0, 600.0, 128.0), DVec3::new(2064.0, 800.0, 320.0))],
            clear: vec![Aabb::new(DVec3::new(0.0, 600.0, 500.0), DVec3::new(2048.0, 800.0, 800.0))],
            tile: None,
            seed: 5,
        }
    }

    /// The moved corners of every quarter of a displacement of power 3, by wall point.
    fn points(r: &CaveRock) -> Vec<(DVec3, DVec3)> {
        let mut out = Vec::new();
        for t in &r.tiles {
            let axis = (0..3).find(|a| t.normal[*a] != 0.0).unwrap();
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for i in 0..=8 {
                for j in 0..=8 {
                    let mut p = if t.normal[axis] > 0.0 { t.bounds.max } else { t.bounds.min };
                    p[u] = t.bounds.min[u] + t.bounds.size()[u] * f64::from(i) / 8.0;
                    p[v] = t.bounds.min[v] + t.bounds.size()[v] * f64::from(j) / 8.0;
                    out.push((p, r.surface(p).0));
                }
            }
        }
        out
    }

    #[test]
    fn the_rock_closes_the_box_but_for_its_opening() {
        let r = cave().build().unwrap();
        let area: f64 =
            r.tiles.iter().map(|t| t.bounds.size().to_array().iter().filter(|s| **s > 1.5).product::<f64>()).sum();
        let [x, y, z] = (r.cave.air.size() - 2.0).to_array();
        assert!((area - (2.0 * (x * y + y * z + z * x) - 200.0 * 192.0)).abs() < 1.0, "{area}");
        // Four tiles or more look at the opening, and only on its side.
        let rims: Vec<_> = r.tiles.iter().filter(|t| !t.rims.is_empty()).collect();
        assert!(rims.len() >= 4 && rims.iter().all(|t| t.normal == DVec3::NEG_X), "{rims:?}");
        // Two walls share every cut along their edge.
        let on_edge = |t: &CaveTile| t.bounds.min.z <= 1.0 && t.bounds.max.x >= 2047.0;
        let cuts = |n: DVec3| {
            let mut v: Vec<i64> =
                r.tiles.iter().filter(|t| t.normal == n && on_edge(t)).map(|t| t.bounds.min.y as i64).collect();
            v.sort_unstable();
            v
        };
        assert!(cuts(DVec3::Z).len() > 3);
        assert_eq!(cuts(DVec3::Z), cuts(DVec3::NEG_X));
    }

    #[test]
    fn rock_comes_out_stays_in_and_keeps_what_must_be_clear() {
        let r = cave().build().unwrap();
        let (open, clear) = (r.cave.open[0], r.cave.clear[0]);
        let (mut moved, mut total) = (0.0f64, 0.0);
        let all = points(&r);
        for (p, q) in &all {
            assert!(q.is_finite() && q.cmpge(r.inner.min).all() && q.cmple(r.inner.max).all(), "{p} {q}");
            if distance(&open, *p) < 1.5 {
                assert_eq!(p, q, "flush around the opening");
            }
            let inside = q.cmpgt(clear.min + 1.0).all() && q.cmplt(clear.max - 1.0).all();
            assert!(!inside, "{p} went to {q}");
            moved = moved.max(p.distance(*q));
            total += p.distance(*q);
        }
        let mean = total / all.len() as f64;
        assert!(mean > 40.0 && mean < 260.0 && moved > 200.0, "{mean} {moved}");
        assert!(r.stalactites() > 10, "{}", r.stalactites());
        // The mound is flat on top.
        for dx in [-40.0, 0.0, 40.0] {
            let p = DVec3::new(700.0 + dx, 700.0, 1.0);
            let q = r.surface(p).0;
            assert!(q.z >= 299.0 && (q.z - 300.0).abs() < 60.0, "{q}");
        }
    }

    #[test]
    fn a_seed_gives_the_same_cave_and_mistakes_are_refused() {
        let (a, b) = (cave().build().unwrap(), cave().build().unwrap());
        let other = Cave { seed: 6, ..cave() }.build().unwrap();
        assert_eq!(points(&a), points(&b));
        assert_ne!(points(&a), points(&other));
        let err = |c: Cave| c.build().err().unwrap().to_string();
        assert!(err(Cave { depth: 900.0, ..cave() }).contains("4 to 409"));
        assert!(err(Cave { tile: Some(8.0), ..cave() }).contains("32 to 1024"));
        assert!(err(Cave { tile: Some(32.0), ..cave() }).contains("larger tile"));
    }
}
