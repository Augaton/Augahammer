//! A floor plan turned into brushes. Rooms and openings are boxes of air; what lies within a wall thickness of the
//! air becomes solid. The space is cut along every box, so the brushes never overlap and never leave a gap.

use glam::{DVec2, DVec3};
use hp_vmf::{Side, TexAxis};

use crate::{Aabb, GeomError, Plane, face_axes, hull_solid};

const NODRAW: &str = "tools/toolsnodraw";
const SKY: &str = "tools/toolsskybox";
const MAX_CELLS: usize = 6_000_000;
/// Thickness of a pane.
const GLASS: f64 = 2.0;
const ARCH_SEGMENTS: usize = 8;
/// Shifts repeat with the texture: every size used by the engine divides this.
const SHIFT_PERIOD: f64 = 4096.0;

/// A board along a wall: `size` across it, `depth` out of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub material: String,
    pub size: f64,
    pub depth: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub air: Aabb,
    pub floor: String,
    pub walls: String,
    pub ceiling: String,
    /// Length cut off each vertical corner (0: square corners).
    pub chamfer: f64,
    pub baseboard: Option<Board>,
    pub crown: Option<Board>,
}

/// The open air around the other rooms: they stand in it as buildings.
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    /// Index of the room that is this air: its floor is the ground, its walls are the far walls.
    pub room: usize,
    /// What the walls of the buildings show outside.
    pub facade: String,
    pub roof: String,
    pub pit: Option<Pit>,
}

/// Around a flat yard, the ground is lower: the bed of a terrain, which closes the map and shows nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pit {
    pub yard: [DVec2; 2],
    pub depth: f64,
}

impl Pit {
    /// The boxes dug in the ground of the open air.
    fn boxes(&self, air: &Aabb) -> Vec<Aabb> {
        let ([lo, hi], z) = (self.yard, air.min.z);
        let (a, b) = (air.min, air.max);
        [[a.x, a.y, lo.x, b.y], [hi.x, a.y, b.x, b.y], [lo.x, a.y, hi.x, lo.y], [lo.x, hi.y, hi.x, b.y]]
            .into_iter()
            .filter(|[x0, y0, x1, y1]| x1 - x0 > 1e-6 && y1 - y0 > 1e-6)
            .map(|[x0, y0, x1, y1]| Aabb::new(DVec3::new(x0, y0, z - self.depth), DVec3::new(x1, y1, z)))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// The room on the low side of `axis`, then the one on the high side.
    pub rooms: [usize; 2],
    pub axis: usize,
    /// From the wall of one room to the wall of the other.
    pub air: Aabb,
    pub arch: bool,
    pub reveal: String,
    pub frame: Option<Board>,
    /// The material of the pane that closes it.
    pub glass: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub rooms: Vec<Room>,
    pub openings: Vec<Opening>,
    pub outside: Option<Outside>,
    pub wall: f64,
    pub tex_scale: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutBrushes {
    /// Sealing walls, floors and ceilings.
    pub structure: Vec<Vec<Side>>,
    /// Door and window frames, and the masonry above arches.
    pub frames: Vec<Vec<Side>>,
    /// Baseboards and crown mouldings.
    pub trims: Vec<Vec<Side>>,
    /// The panes of the windows.
    pub glass: Vec<Vec<Side>>,
}

const DIRS: [DVec3; 6] = [DVec3::NEG_X, DVec3::X, DVec3::NEG_Y, DVec3::Y, DVec3::NEG_Z, DVec3::Z];

struct Grid {
    at: [Vec<f64>; 3],
    n: [usize; 3],
    /// 0: nothing, 1: solid, 2 and more: inside the air box of this index minus 2.
    cells: Vec<u16>,
    used: Vec<bool>,
}

impl Grid {
    /// `around` is the box of the open air: it gives way to the walls of the boxes before `rooms`, and to the walls of
    /// the openings that do not lead to it. `pits` are dug in its ground, the faces beside them show nothing.
    fn new(
        boxes: &[Aabb],
        pits: &[Aabb],
        wall: f64,
        around: Option<usize>,
        leads_out: &dyn Fn(usize) -> bool,
    ) -> Result<Self, GeomError> {
        let at: [Vec<f64>; 3] = std::array::from_fn(|a| {
            let mut v: Vec<f64> =
                boxes.iter().chain(pits).flat_map(|b| [b.min[a] - wall, b.min[a], b.max[a], b.max[a] + wall]).collect();
            v.sort_by(f64::total_cmp);
            v.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
            v
        });
        let n: [usize; 3] = std::array::from_fn(|a| at[a].len().saturating_sub(1));
        let total = n[0].saturating_mul(n[1]).saturating_mul(n[2]);
        if total > MAX_CELLS {
            return Err(GeomError::InvalidInput(
                "the plan has too many different coordinates: line the rooms up on a coarser grid".to_owned(),
            ));
        }
        let mut g = Self { at, n, cells: vec![0; total], used: vec![false; total] };
        let all: Vec<&Aabb> = boxes.iter().chain(pits).collect();
        let air = |g: &mut Self, i: usize| {
            g.fill(all[i], |c| {
                if *c == 0 {
                    *c = i as u16 + 2;
                }
            });
        };
        let walls = |g: &mut Self, i: usize| {
            let b = all[i];
            g.fill(&Aabb::new(b.min - DVec3::splat(wall), b.max + DVec3::splat(wall)), |c| {
                if *c == 0 {
                    *c = 1;
                }
            });
        };
        let inside = || (0..boxes.len()).filter(|i| Some(*i) != around);
        inside().for_each(|i| air(&mut g, i));
        // An opening to the open air goes through the wall of its room: it has no walls of its own.
        inside().filter(|i| !leads_out(*i)).for_each(|i| walls(&mut g, i));
        if let Some(i) = around {
            let open = || std::iter::once(i).chain(boxes.len()..all.len());
            open().for_each(|i| air(&mut g, i));
            open().for_each(|i| walls(&mut g, i));
        }
        Ok(g)
    }

    fn fill(&mut self, b: &Aabb, f: impl Fn(&mut u16)) {
        let range = |a: usize| {
            let find = |v: f64| self.at[a].partition_point(|x| *x < v - 1e-6);
            find(b.min[a])..find(b.max[a])
        };
        let (rx, ry, rz) = (range(0), range(1), range(2));
        for z in rz {
            for y in ry.clone() {
                for x in rx.clone() {
                    let i = self.index([x, y, z]);
                    f(&mut self.cells[i]);
                }
            }
        }
    }

    fn index(&self, c: [usize; 3]) -> usize {
        (c[2] * self.n[1] + c[1]) * self.n[0] + c[0]
    }

    /// The air box behind the face `dir` of a cell.
    fn behind(&self, c: [usize; 3], dir: usize) -> Option<usize> {
        let a = dir / 2;
        let mut c = c;
        c[a] = if dir.is_multiple_of(2) { c[a].checked_sub(1)? } else { c[a] + 1 };
        if c[a] >= self.n[a] {
            return None;
        }
        (self.cells[self.index(c)] as usize).checked_sub(2)
    }

    fn free(&self, c: [usize; 3]) -> bool {
        let i = self.index(c);
        self.cells[i] == 1 && !self.used[i]
    }

    fn bounds(&self, lo: [usize; 3], hi: [usize; 3]) -> Aabb {
        Aabb::new(
            DVec3::from_array(std::array::from_fn(|a| self.at[a][lo[a]])),
            DVec3::from_array(std::array::from_fn(|a| self.at[a][hi[a] + 1])),
        )
    }
}

/// What a face shows, 0 when nothing sees it.
type Looks = [u16; 6];

fn merge_look(into: &mut u16, look: u16) -> bool {
    if look == 0 || *into == look {
        return true;
    }
    if *into == 0 {
        *into = look;
        return true;
    }
    false
}

/// The largest box of free cells from `start` whose faces each show one surface.
fn grow(g: &Grid, start: [usize; 3], look: &impl Fn([usize; 3], usize) -> u16) -> ([usize; 3], Looks) {
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [1, 0, 2], [0, 2, 1], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let mut best = (start, [0; 6], -1.0);
    for order in ORDERS {
        let mut hi = start;
        let mut looks: Looks = std::array::from_fn(|d| look(start, d));
        for a in order {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            'slab: while hi[a] + 1 < g.n[a] {
                let mut next = looks;
                next[a * 2 + 1] = 0;
                for i in start[b]..=hi[b] {
                    for j in start[c]..=hi[c] {
                        let mut cell = [0; 3];
                        (cell[a], cell[b], cell[c]) = (hi[a] + 1, i, j);
                        if !g.free(cell) {
                            break 'slab;
                        }
                        // The far face moves with the slab, so only the sides must agree.
                        for (d, n) in next.iter_mut().enumerate() {
                            let on_edge = match d {
                                d if d / 2 == a => d % 2 == 1,
                                d if d / 2 == b => i == if d % 2 == 0 { start[b] } else { hi[b] },
                                d => j == if d % 2 == 0 { start[c] } else { hi[c] },
                            };
                            if on_edge && !merge_look(n, look(cell, d)) {
                                break 'slab;
                            }
                        }
                    }
                }
                looks = next;
                hi[a] += 1;
            }
        }
        let size = g.bounds(start, hi).size();
        let volume = size.x * size.y * size.z;
        if volume > best.2 + 1e-6 {
            best = (hi, looks, volume);
        }
    }
    (best.0, best.1)
}

struct Paint<'a> {
    material: &'a str,
    /// The texture starts here, its lower edge on this height.
    anchor: DVec3,
}

fn solid(
    points: &[DVec3],
    scale: f64,
    paint: impl Fn(DVec3) -> Option<(String, DVec3)>,
) -> Result<Vec<Side>, GeomError> {
    let mut id = 0;
    let mut sides = hull_solid(points, NODRAW, scale, 16, &mut || {
        id += 1;
        id
    })?;
    for s in &mut sides {
        let Some(n) = Plane::from_side(s).map(|p| p.normal) else { continue };
        let Some((material, anchor)) = paint(n) else { continue };
        let (u, v) = face_axes(n);
        let axis = |d: DVec3| TexAxis { axis: d, shift: (-anchor.dot(d) / scale).rem_euclid(SHIFT_PERIOD), scale };
        s.material = material;
        s.uaxis = axis(u);
        s.vaxis = axis(v);
    }
    // A hidden face shows through the sky beside it in the previews of the editor.
    if sides.iter().any(|s| s.material.eq_ignore_ascii_case(SKY)) {
        for s in sides.iter_mut().filter(|s| s.material == NODRAW) {
            s.material = SKY.to_owned();
        }
    }
    Ok(sides)
}

fn corners(b: &Aabb) -> Vec<DVec3> {
    b.corners().to_vec()
}

impl Layout {
    fn boxes(&self) -> Vec<Aabb> {
        self.rooms.iter().map(|r| r.air).chain(self.openings.iter().map(|o| o.air)).collect()
    }

    fn is_outside(&self, room: usize) -> bool {
        self.outside.as_ref().is_some_and(|o| o.room == room)
    }

    /// The surface a face of a brush shows to the air box behind it.
    fn shown(&self, g: &Grid, cell: [usize; 3], dir: usize) -> u16 {
        let pits = self.rooms.len() + self.openings.len();
        let Some(air) = g.behind(cell, dir).filter(|air| *air < pits) else { return 0 };
        if self.is_outside(air) {
            let b = g.bounds(cell, cell);
            let around = self.rooms[air].air;
            // A brush within the open air is a building, the others close it.
            if around.contains_point((b.min + b.max) / 2.0) {
                let buildings = 1 + 3 * self.rooms.len() as u16 + self.openings.len() as u16;
                return buildings + u16::from(dir == 5);
            }
        }
        self.look(air, dir)
    }

    /// The room whose floor continues in an opening.
    fn floor_of(&self, o: &Opening) -> Option<usize> {
        let level = |r: &usize| (self.rooms[*r].air.min.z - o.air.min.z).abs() < 1e-6;
        // The floor of a house goes on in its door, not the ground.
        o.rooms.into_iter().filter(level).min_by_key(|r| self.is_outside(*r))
    }

    /// The surface an air box shows in a direction: three for each room, one for each opening.
    fn look(&self, air: usize, dir: usize) -> u16 {
        let room = |r: usize, d: usize| {
            1 + 3 * r as u16
                + match d {
                    5 => 0,
                    4 => 2,
                    _ => 1,
                }
        };
        match air.checked_sub(self.rooms.len()) {
            None => room(air, dir),
            Some(o) => match self.floor_of(&self.openings[o]).filter(|_| dir == 5) {
                Some(r) => room(r, 5),
                None => 1 + 3 * self.rooms.len() as u16 + o as u16,
            },
        }
    }

    fn paint(&self, look: u16) -> Option<Paint<'_>> {
        let i = usize::from(look.checked_sub(1)?);
        if let Some(o) = i.checked_sub(3 * self.rooms.len()) {
            if let Some(o) = self.openings.get(o) {
                return Some(Paint { material: &o.reveal, anchor: o.air.min });
            }
            let out = self.outside.as_ref()?;
            let material = if o == self.openings.len() { &out.facade } else { &out.roof };
            return Some(Paint { material, anchor: self.rooms.get(out.room)?.air.min });
        }
        let r = &self.rooms[i / 3];
        let material = match i % 3 {
            0 => &r.floor,
            1 => &r.walls,
            _ => &r.ceiling,
        };
        // The tiles of a terrain follow the grid of the world: the same texture goes on from the yard without a seam.
        let goes_on = i % 3 == 0 && self.outside.as_ref().is_some_and(|o| o.room == i / 3 && o.pit.is_some());
        Some(Paint { material, anchor: if goes_on { DVec3::ZERO } else { r.air.min } })
    }

    pub fn build(&self) -> Result<LayoutBrushes, GeomError> {
        let boxes = self.boxes();
        if self.rooms.is_empty() {
            return Err(GeomError::InvalidInput("the plan has no room".to_owned()));
        }
        if boxes.len() > 4096 || boxes.iter().any(|b| b.size().min_element() < 1.0 || !b.size().is_finite()) {
            return Err(GeomError::InvalidInput("a room or an opening is empty".to_owned()));
        }
        let mut pits = Vec::new();
        if let Some(o) = &self.outside {
            let Some(r) = self.rooms.get(o.room) else {
                return Err(GeomError::InvalidInput("the open air is not one of the rooms".to_owned()));
            };
            if let Some(p) = &o.pit {
                let ([lo, hi], air) = (p.yard, r.air);
                let inside = lo.cmpge(air.min.truncate()).all() && hi.cmple(air.max.truncate()).all();
                if !inside || !lo.cmplt(hi).all() || !(p.depth >= 1.0 && p.depth.is_finite()) {
                    return Err(GeomError::InvalidInput("the yard is not inside the open air".to_owned()));
                }
                pits = p.boxes(&air);
            }
        }
        let mut out = LayoutBrushes::default();
        let leads_out = |i: usize| {
            i.checked_sub(self.rooms.len()).is_some_and(|o| self.openings[o].rooms.iter().any(|r| self.is_outside(*r)))
        };
        let mut g = Grid::new(&boxes, &pits, self.wall, self.outside.as_ref().map(|o| o.room), &leads_out)?;
        for z in 0..g.n[2] {
            for y in 0..g.n[1] {
                for x in 0..g.n[0] {
                    let start = [x, y, z];
                    if !g.free(start) {
                        continue;
                    }
                    let (hi, looks) = grow(&g, start, &|c, d| self.shown(&g, c, d));
                    for cz in z..=hi[2] {
                        for cy in y..=hi[1] {
                            for cx in x..=hi[0] {
                                let i = g.index([cx, cy, cz]);
                                g.used[i] = true;
                            }
                        }
                    }
                    out.structure.push(solid(&corners(&g.bounds(start, hi)), self.tex_scale, |n| {
                        let d = DIRS.iter().position(|d| d.dot(n) > 0.999)?;
                        self.paint(looks[d]).map(|p| (p.material.to_owned(), p.anchor))
                    })?);
                }
            }
        }
        for (i, r) in self.rooms.iter().enumerate() {
            self.chamfers(i, r, &boxes, &mut out)?;
            for (board, crown) in [(&r.baseboard, false), (&r.crown, true)] {
                if let Some(b) = board {
                    self.trim(i, r, b, crown, &boxes, &mut out)?;
                }
            }
        }
        for o in &self.openings {
            if o.arch {
                self.arch(o, &mut out)?;
            }
            if let Some(f) = &o.frame {
                self.frame(o, f, &mut out)?;
            }
            if let Some(g) = &o.glass {
                self.pane(o, g, &mut out)?;
            }
        }
        Ok(out)
    }

    /// The corners a room really cuts: not those where another room opens the wall.
    fn cut_corners(&self, room: usize, r: &Room, boxes: &[Aabb]) -> [f64; 4] {
        let (lo, hi) = (r.air.min, r.air.max);
        [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)].map(|(x, y)| {
            let c = r.chamfer;
            let near = Aabb::new(DVec3::new(x - c, y - c, lo.z), DVec3::new(x + c, y + c, hi.z));
            let open = boxes.iter().enumerate().any(|(i, b)| {
                i != room
                    && !self.is_outside(i)
                    && (0..3).all(|a| b.min[a] < near.max[a] - 1e-6 && b.max[a] > near.min[a] + 1e-6)
                    && (b.min.x - 1e-6 <= x && x <= b.max.x + 1e-6 || b.min.y - 1e-6 <= y && y <= b.max.y + 1e-6)
            });
            if open { 0.0 } else { c }
        })
    }

    fn chamfers(&self, room: usize, r: &Room, boxes: &[Aabb], out: &mut LayoutBrushes) -> Result<(), GeomError> {
        let (lo, hi) = (r.air.min, r.air.max);
        let cut = self.cut_corners(room, r, boxes);
        let at = [(lo.x, lo.y, 1.0, 1.0), (hi.x, lo.y, -1.0, 1.0), (hi.x, hi.y, -1.0, -1.0), (lo.x, hi.y, 1.0, -1.0)];
        for (c, (x, y, sx, sy)) in cut.into_iter().zip(at) {
            if c <= 0.0 {
                continue;
            }
            let p = [DVec2::new(x, y), DVec2::new(x + sx * c, y), DVec2::new(x, y + sy * c)];
            let inward = DVec3::new(sx, sy, 0.0).normalize();
            out.structure.push(solid(&prism(&p, lo.z, hi.z), self.tex_scale, |n| {
                (n.dot(inward) > 0.99).then(|| (r.walls.clone(), r.air.min))
            })?);
        }
        Ok(())
    }

    fn trim(
        &self,
        room: usize,
        r: &Room,
        b: &Board,
        crown: bool,
        boxes: &[Aabb],
        out: &mut LayoutBrushes,
    ) -> Result<(), GeomError> {
        let (lo, hi) = (r.air.min, r.air.max);
        let (z0, z1) = if crown { (hi.z - b.size, hi.z) } else { (lo.z, lo.z + b.size) };
        let cut = self.cut_corners(room, r, boxes);
        let mut ring = Vec::new();
        for (i, c) in cut.into_iter().enumerate() {
            let (x, y) = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)][i];
            let (sx, sy) = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][i];
            let (px, py) = (DVec2::new(x + sx * c, y), DVec2::new(x, y + sy * c));
            match (c > 0.0, i % 2) {
                (false, _) => ring.push(DVec2::new(x, y)),
                (true, 0) => ring.extend([py, px]),
                (true, _) => ring.extend([px, py]),
            }
        }
        let n = ring.len();
        let inward = |i: usize| (ring[(i + 1) % n] - ring[i]).normalize().perp();
        let inset = |i: usize| {
            let (a, c) = (inward((i + n - 1) % n), inward(i));
            ring[i] + (a + c) * (b.depth / (1.0 + a.dot(c)))
        };
        for i in 0..n {
            let (p, q, normal) = (ring[i], ring[(i + 1) % n], inward(i));
            let along = (q - p).normalize();
            let length = (q - p).length();
            // Doors, and rooms that open this wall, interrupt the board.
            let mut holes: Vec<(f64, f64)> = Vec::new();
            for (k, air) in boxes.iter().enumerate() {
                let frame = k.checked_sub(self.rooms.len()).and_then(|o| self.openings[o].frame.as_ref());
                let side = frame.map_or(0.0, |f| f.size);
                let (bottom, top) = (air.min.z, air.max.z + side);
                let outside = p - normal * 0.5;
                let axis = usize::from(normal.y.abs() > 0.5);
                let faces = normal.x.abs().max(normal.y.abs()) > 0.999
                    && air.min[axis] < outside[axis]
                    && air.max[axis] > outside[axis];
                if k == room || self.is_outside(k) || !faces || bottom >= z1 - 1e-6 || top <= z0 + 1e-6 {
                    continue;
                }
                let j = 1 - axis;
                let (s, t) = ((air.min[j] - p[j]) * along[j], (air.max[j] - p[j]) * along[j]);
                holes.push((s.min(t) - side, s.max(t) + side));
            }
            holes.sort_by(|a, c| a.0.total_cmp(&c.0));
            holes.push((length, length));
            let mut from = 0.0;
            for (h0, h1) in holes {
                let to = h0.min(length);
                if to - from >= 1.0 {
                    let inner = |s: f64, corner: usize| {
                        if s <= 0.0 || s >= length { inset(corner) } else { p + along * s + normal * b.depth }
                    };
                    let quad = [p + along * from, p + along * to, inner(to, (i + 1) % n), inner(from, i)];
                    let hidden = if crown { DVec3::Z } else { DVec3::NEG_Z };
                    let back = -normal.extend(0.0);
                    out.trims.push(solid(&prism(&quad, z0, z1), self.tex_scale, |f| {
                        let seen = f.dot(back) < 0.999 && f.dot(hidden) < 0.999;
                        seen.then(|| (b.material.clone(), lo.with_z(z0)))
                    })?);
                }
                from = f64::max(from, h1);
            }
        }
        Ok(())
    }

    /// The curve of an arch from side to side: (across, height).
    fn curve(o: &Opening, grow: f64) -> Vec<DVec2> {
        let j = 1 - o.axis;
        let (lo, hi, top) = (o.air.min[j], o.air.max[j], o.air.max.z);
        let half = (hi - lo) / 2.0;
        let rise = half.min((top - o.air.min.z) / 2.0);
        let (spring, mid) = (top - rise, (lo + hi) / 2.0);
        (0..=ARCH_SEGMENTS)
            .map(|i| {
                let t = std::f64::consts::PI * (1.0 - i as f64 / ARCH_SEGMENTS as f64);
                let p = DVec2::new(mid + (half + grow) * t.cos(), spring + (rise + grow) * t.sin());
                if grow > 0.0 { p } else { p.round() }
            })
            .collect()
    }

    fn arch(&self, o: &Opening, out: &mut LayoutBrushes) -> Result<(), GeomError> {
        let top = o.air.max.z;
        for w in Self::curve(o, 0.0).windows(2) {
            if (w[1].x - w[0].x).abs() < 0.5 || top - w[0].y.min(w[1].y) < 0.5 {
                continue;
            }
            let across = [w[0], w[1], DVec2::new(w[1].x, top), DVec2::new(w[0].x, top)];
            let points = wall_prism(o.axis, &across, o.air.min[o.axis], o.air.max[o.axis]);
            out.frames.push(solid(&points, self.tex_scale, |n| {
                if n[o.axis].abs() > 0.999 {
                    let r = &self.rooms[o.rooms[usize::from(n[o.axis] > 0.0)]];
                    return Some((r.walls.clone(), r.air.min));
                }
                (n.z < -1e-3).then(|| (o.reveal.clone(), o.air.min))
            })?);
        }
        Ok(())
    }

    /// A thin pane in the middle of the wall. Only its two large faces are drawn.
    fn pane(&self, o: &Opening, glass: &str, out: &mut LayoutBrushes) -> Result<(), GeomError> {
        let (j, k) = (1 - o.axis, o.axis);
        let (lo, hi, bottom, top) = (o.air.min[j], o.air.max[j], o.air.min.z, o.air.max.z);
        let mut across = vec![DVec2::new(lo, bottom), DVec2::new(hi, bottom)];
        if o.arch {
            across.extend(Self::curve(o, 0.0));
        } else {
            across.extend([DVec2::new(hi, top), DVec2::new(lo, top)]);
        }
        let (mid, half) = (o.air.center()[k], (o.air.size()[k] / 2.0).min(GLASS / 2.0));
        out.glass.push(solid(&wall_prism(k, &across, mid - half, mid + half), self.tex_scale, |n| {
            (n[k].abs() > 0.999).then(|| (glass.to_owned(), o.air.min))
        })?);
        Ok(())
    }

    fn frame(&self, o: &Opening, f: &Board, out: &mut LayoutBrushes) -> Result<(), GeomError> {
        let j = 1 - o.axis;
        let (lo, hi, bottom, top) = (o.air.min[j], o.air.max[j], o.air.min.z, o.air.max.z);
        for (k, room) in o.rooms.into_iter().enumerate() {
            let air = self.rooms[room].air;
            let plane = if k == 0 { o.air.min[o.axis] } else { o.air.max[o.axis] };
            let out_dir = if k == 0 { -1.0 } else { 1.0 };
            let (a, c) = ((lo - f.size).max(air.min[j]), (hi + f.size).min(air.max[j]));
            let above = (top + f.size).min(air.max.z);
            let sill = bottom - air.min.z > 0.5;
            let mut boards: Vec<(Vec<DVec2>, f64)> = Vec::new();
            let rect = |x0: f64, x1: f64, z0: f64, z1: f64| {
                vec![DVec2::new(x0, z0), DVec2::new(x1, z0), DVec2::new(x1, z1), DVec2::new(x0, z1)]
            };
            let inner = Self::curve(o, 0.0);
            let spring = if o.arch { inner[0].y } else { above };
            boards.push((rect(a, lo, bottom, spring), f.depth));
            boards.push((rect(hi, c, bottom, spring), f.depth));
            if o.arch {
                let outer = Self::curve(o, f.size);
                for i in 0..ARCH_SEGMENTS {
                    let clamp = |p: DVec2| DVec2::new(p.x.clamp(a, c), p.y.min(air.max.z));
                    boards.push((vec![inner[i], inner[i + 1], clamp(outer[i + 1]), clamp(outer[i])], f.depth));
                }
            } else {
                boards.push((rect(lo, hi, top, above), f.depth));
            }
            if sill {
                let low = (bottom - f.size).max(air.min.z);
                boards.push((rect(a, c, low, bottom), f.depth + 2.0));
            }
            for (across, depth) in boards {
                let b = across.iter().fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |b, p| (b.0.min(*p), b.1.max(*p)));
                if (b.1 - b.0).min_element() < 0.5 {
                    continue;
                }
                let (p0, p1) = (plane.min(plane + out_dir * depth), plane.max(plane + out_dir * depth));
                out.frames.push(solid(&wall_prism(o.axis, &across, p0, p1), self.tex_scale, |n| {
                    (n[o.axis] * out_dir > -0.999).then(|| (f.material.clone(), o.air.min))
                })?);
            }
        }
        Ok(())
    }
}

fn prism(outline: &[DVec2], z0: f64, z1: f64) -> Vec<DVec3> {
    outline.iter().flat_map(|p| [p.extend(z0), p.extend(z1)]).collect()
}

/// An outline drawn on a wall (across, height) and pushed along the axis the wall faces.
fn wall_prism(axis: usize, outline: &[DVec2], from: f64, to: f64) -> Vec<DVec3> {
    let point = |p: &DVec2, d: f64| if axis == 0 { DVec3::new(d, p.x, p.y) } else { DVec3::new(p.x, d, p.y) };
    outline.iter().flat_map(|p| [point(p, from), point(p, to)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(min: [f64; 3], max: [f64; 3], name: &str) -> Room {
        Room {
            air: Aabb::new(min.into(), max.into()),
            floor: format!("{name}/floor"),
            walls: format!("{name}/walls"),
            ceiling: format!("{name}/ceiling"),
            chamfer: 0.0,
            baseboard: None,
            crown: None,
        }
    }

    fn door(min: [f64; 3], max: [f64; 3]) -> Opening {
        Opening {
            rooms: [0, 1],
            axis: 0,
            air: Aabb::new(min.into(), max.into()),
            arch: false,
            reveal: "door/reveal".to_owned(),
            frame: None,
            glass: None,
        }
    }

    fn two_rooms() -> Layout {
        Layout {
            rooms: vec![room([0., 0., 0.], [256., 256., 128.], "a"), room([272., 64., 0.], [528., 320., 160.], "b")],
            openings: vec![door([256., 100., 0.], [272., 148., 108.])],
            outside: None,
            wall: 16.0,
            tex_scale: 0.25,
        }
    }

    fn planes(solids: &[Vec<Side>]) -> Vec<Vec<Plane>> {
        solids.iter().map(|s| s.iter().map(|x| Plane::from_side(x).unwrap()).collect()).collect()
    }

    fn holding(planes: &[Vec<Plane>], p: DVec3) -> usize {
        planes.iter().filter(|s| s.iter().all(|q| q.normal.dot(p) < q.dist)).count()
    }

    fn check_sealed(l: &Layout) {
        let b = l.build().unwrap();
        let solids = planes(&b.structure);
        let boxes = l.boxes();
        let bounds = boxes.iter().fold(Aabb::EMPTY, |b, x| Aabb::from_points([b.min.min(x.min), b.max.max(x.max)]));
        let mut seed = 7u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        for _ in 0..20_000 {
            let w = l.wall;
            let p = bounds.min - w - 4.0 + (bounds.size() + 2.0 * w + 8.0) * DVec3::new(random(), random(), random());
            let air = boxes.iter().any(|b| b.contains_point(p));
            let shell =
                boxes.iter().any(|b| Aabb::new(b.min - DVec3::splat(w), b.max + DVec3::splat(w)).contains_point(p));
            assert_eq!(holding(&solids, p), usize::from(shell && !air), "{p} air {air} shell {shell}");
        }
    }

    #[test]
    fn rooms_and_doors_are_sealed_without_overlap() {
        let l = two_rooms();
        check_sealed(&l);
        let n = l.build().unwrap().structure.len();
        assert!(n <= 16, "{n} brushes for two rooms");
        // Rooms of an L, a floor above with a hatch, and walls nearer than two thicknesses.
        let mut l = two_rooms();
        l.rooms.push(room([256., 320., 0.], [300., 500., 100.], "c"));
        l.rooms.push(room([0., 200., 0.], [100., 400., 200.], "d"));
        l.rooms.push(room([272., 64., 176.], [528., 200., 304.], "e"));
        l.openings.push(Opening { rooms: [1, 4], axis: 2, ..door([300., 80., 160.], [364., 144., 176.]) });
        check_sealed(&l);
    }

    /// The material of the face at a point, seen from the side `n` points to.
    fn material_at(b: &LayoutBrushes, p: DVec3, n: DVec3) -> String {
        let on = b.structure.iter().flatten().find(|s| {
            let q = Plane::from_side(s).unwrap();
            let solid = b.structure.iter().find(|x| x.iter().any(|y| std::ptr::eq(y, *s))).unwrap();
            q.normal.dot(n) > 0.999
                && (q.normal.dot(p) - q.dist).abs() < 1e-6
                && holding(&planes(std::slice::from_ref(solid)), p - n * 0.5) == 1
        });
        on.map(|s| s.material.clone()).unwrap_or_default()
    }

    #[test]
    fn a_house_stands_in_the_open_air() {
        let mut l = two_rooms();
        l.rooms.iter_mut().for_each(|r| r.air = Aabb::new(r.air.min + DVec3::Z * 4.0, r.air.max + DVec3::Z * 4.0));
        l.openings[0].air = Aabb::new(DVec3::new(256., 100., 4.), DVec3::new(272., 148., 112.));
        l.rooms.push(Room {
            walls: SKY.to_owned(),
            ceiling: SKY.to_owned(),
            ..room([-800., -700., 0.], [1200., 1100., 640.], "out")
        });
        let [facade, roof] = ["house/facade", "house/roof"].map(str::to_owned);
        l.outside = Some(Outside { room: 2, facade, roof, pit: None });
        // The front door, in the wall of the first room.
        l.openings.push(Opening { rooms: [2, 0], axis: 1, ..door([100., -16., 4.], [148., 0., 112.]) });
        l.rooms[0].baseboard = Some(Board { material: "trim/base".to_owned(), size: 8.0, depth: 1.0 });
        let b = l.build().unwrap();
        let solids = planes(&b.structure);
        let at = |x: f64, y: f64, z: f64| holding(&solids, DVec3::new(x, y, z));
        // Air in the rooms, in the doors and around the house; one brush in its walls, its roof and the far walls.
        for (x, y, z) in [
            (50., 50., 60.),
            (264., 120., 50.),
            (124., -8., 50.),
            (124., -40., 50.),
            (600., 600., 300.),
            (100., 100., 300.),
        ] {
            assert_eq!(at(x, y, z), 0, "{x} {y} {z}");
        }
        for (x, y, z) in [
            (50., -8., 60.),
            (100., 100., 140.),
            (400., 200., 172.),
            (-808., 0., 300.),
            (0., 0., 648.),
            (600., 600., -8.),
        ] {
            assert_eq!(at(x, y, z), 1, "{x} {y} {z}");
        }
        let seen = |p: [f64; 3], n: DVec3| material_at(&b, p.into(), n);
        assert_eq!(seen([50., -16., 60.], DVec3::NEG_Y), "house/facade");
        assert_eq!(seen([50., 0., 60.], DVec3::Y), "a/walls");
        assert_eq!(seen([100., 100., 148.], DVec3::Z), "house/roof");
        assert_eq!(seen([600., 600., 0.], DVec3::Z), "out/floor");
        assert_eq!(seen([124., -8., 4.], DVec3::Z), "a/floor", "the threshold belongs to the house");
        assert_eq!(seen([-800., 0., 300.], DVec3::X), SKY);
        // Nothing but sky on the brushes of the sky: a nodraw face would show through it.
        for s in b.structure.iter().filter(|s| s.iter().any(|x| x.material == SKY)) {
            assert!(s.iter().all(|x| x.material != NODRAW), "{s:?}");
        }
        // A yard, open toward -y, and the bed of a terrain around it.
        let yard = [DVec2::new(-200., -700.), DVec2::new(700., 500.)];
        l.outside.as_mut().unwrap().pit = Some(Pit { yard, depth: 16.0 });
        let p = l.build().unwrap();
        let solids = planes(&p.structure);
        for (x, y) in [(-500., 0.), (1000., -600.), (0., 800.), (-199., 800.), (-799., 1099.)] {
            let column = [8., -8., -24., -40.].map(|z| holding(&solids, DVec3::new(x, y, z)));
            assert_eq!(column, [0, 0, 1, 0], "{x} {y}");
            assert_eq!(material_at(&p, DVec3::new(x, y, -16.), DVec3::Z), NODRAW);
        }
        for (x, y) in [(600., 400.), (0., -690.), (-199., 0.), (690., 490.)] {
            assert_eq!(holding(&solids, DVec3::new(x, y, -8.)), 1, "{x} {y}");
            assert_eq!(material_at(&p, DVec3::new(x, y, 0.), DVec3::Z), "out/floor");
        }
        for s in p.structure.iter().flatten().filter(|s| s.material == "out/floor") {
            assert_eq!([s.uaxis.shift, s.vaxis.shift], [0.0; 2], "the texture of the terrain goes on");
        }
        assert_eq!(holding(&solids, DVec3::new(-201., 0., -17.)), 1, "the bed goes under the edge of the yard");
        assert_eq!(holding(&solids, DVec3::new(-199., 0., -17.)), 1);
        assert_eq!(holding(&solids, DVec3::new(-808., 0., -8.)), 1, "the far wall goes down to the bed");
        assert!(p.structure.len() < b.structure.len() + 12, "{} then {}", b.structure.len(), p.structure.len());
        l.outside.as_mut().unwrap().pit = Some(Pit { yard: [yard[0], DVec2::splat(5000.)], depth: 16.0 });
        assert!(l.build().is_err());
        // The board follows the walls of the room and stops at both doors.
        let trims = planes(&b.trims);
        assert_eq!(holding(&trims, DVec3::new(50., 0.5, 8.)), 1);
        assert_eq!(holding(&trims, DVec3::new(124., 0.5, 8.)), 0);
    }

    #[test]
    fn faces_get_the_material_of_the_room_they_show() {
        let b = two_rooms().build().unwrap();
        let seen = |p: DVec3, n: DVec3| material_at(&b, p, n);
        assert_eq!(seen(DVec3::new(50., 50., 0.), DVec3::Z), "a/floor");
        assert_eq!(seen(DVec3::new(50., 50., 128.), DVec3::NEG_Z), "a/ceiling");
        assert_eq!(seen(DVec3::new(256., 200., 64.), DVec3::NEG_X), "a/walls");
        assert_eq!(seen(DVec3::new(272., 200., 64.), DVec3::X), "b/walls");
        assert_eq!(seen(DVec3::new(264., 120., 0.), DVec3::Z), "a/floor", "the threshold");
        assert_eq!(seen(DVec3::new(264., 120., 108.), DVec3::NEG_Z), "door/reveal");
        assert_eq!(seen(DVec3::new(100., 100., -16.), DVec3::NEG_Z), NODRAW);
    }

    #[test]
    fn wall_textures_start_on_the_floor() {
        let mut l = two_rooms();
        for r in &mut l.rooms {
            r.air = Aabb::new(r.air.min + DVec3::new(24., 40., 72.), r.air.max + DVec3::new(24., 40., 72.));
        }
        l.openings.clear();
        for s in l.build().unwrap().structure.iter().flatten().filter(|s| s.material == "a/walls") {
            let v = DVec3::new(0., 0., 72.).dot(s.vaxis.axis) / s.vaxis.scale + s.vaxis.shift;
            assert!(v.rem_euclid(SHIFT_PERIOD).abs() < 1e-6, "{v}");
        }
    }

    #[test]
    fn frames_trims_and_cut_corners_stay_out_of_the_way() {
        let board = |material: &str, size: f64, depth: f64| Some(Board { material: material.to_owned(), size, depth });
        let mut l = two_rooms();
        l.openings[0].frame = board("door/frame", 6., 2.);
        l.openings.push(Opening { arch: true, ..door([256., 176., 40.], [272., 240., 100.]) });
        for r in &mut l.rooms {
            r.baseboard = board("trim/base", 8., 1.);
            r.crown = board("trim/crown", 6., 3.);
            r.chamfer = 24.0;
        }
        l.rooms[0].chamfer = 12.0;
        let b = l.build().unwrap();
        for s in b.structure.iter().chain(&b.frames).chain(&b.trims) {
            crate::validate_solid(s).unwrap();
        }
        let (walls, frames, trims) = (planes(&b.structure), planes(&b.frames), planes(&b.trims));
        // The corner is solid, the board follows it.
        assert_eq!(holding(&walls, DVec3::new(2., 2., 64.)), 1);
        assert_eq!(holding(&trims, DVec3::new(6.6, 6.6, 4.)), 1);
        assert_eq!(holding(&trims, DVec3::new(100., 0.5, 4.)), 1);
        // Nothing stands in the door, its frame is beside it and above it on both sides.
        for x in [255.5, 264., 272.5] {
            for y in [101., 124., 147.] {
                let p = DVec3::new(x, y, 4.);
                assert_eq!(holding(&trims, p) + holding(&frames, p) + holding(&walls, p), 0, "{p}");
            }
        }
        for p in [DVec3::new(255., 97., 50.), DVec3::new(273., 151., 50.), DVec3::new(255., 124., 111.)] {
            assert_eq!(holding(&frames, p), 1, "{p}");
        }
        // The arch fills the corners of its opening only.
        assert_eq!(holding(&frames, DVec3::new(264., 177., 98.)), 1);
        assert_eq!(holding(&frames, DVec3::new(264., 208., 90.)), 0);
        // Every point holds one brush at most, whatever its kind.
        let all: Vec<Vec<Plane>> = [walls, frames, trims].concat();
        for x in 0..80 {
            for y in 0..60 {
                for z in 0..20 {
                    let p =
                        DVec3::new(-10.3 + 6.9 * f64::from(x), -9.7 + 5.7 * f64::from(y), -3.1 + 8.3 * f64::from(z));
                    assert!(holding(&all, p) <= 1, "{p}");
                }
            }
        }
    }

    #[test]
    fn a_pane_closes_its_window() {
        let glass = || Some("glass/pane".to_owned());
        let mut l = two_rooms();
        l.openings = vec![
            Opening { glass: glass(), ..door([256., 40., 40.], [272., 104., 88.]) },
            Opening { glass: glass(), arch: true, ..door([256., 176., 40.], [272., 240., 100.]) },
        ];
        let b = l.build().unwrap();
        assert_eq!(b.glass.len(), 2);
        for (s, o) in b.glass.iter().zip(&l.openings) {
            crate::validate_solid(s).unwrap();
            assert_eq!(s.iter().filter(|x| x.material == "glass/pane").count(), 2);
            let pane = planes(std::slice::from_ref(s));
            let (lo, hi) = (o.air.min, o.air.max);
            for (x, inside) in [(262.9, 0), (263.1, 1), (264.9, 1), (265.1, 0)] {
                assert_eq!(holding(&pane, DVec3::new(x, (lo.y + hi.y) / 2.0, hi.z - 1.0)), inside);
                assert_eq!(holding(&pane, DVec3::new(x, lo.y + 0.5, lo.z + 0.5)), inside);
            }
            assert_eq!(holding(&pane, DVec3::new(264., lo.y + 1.0, hi.z - 1.0)), usize::from(!o.arch));
        }
    }

    #[test]
    fn bad_plans_are_refused() {
        assert!(Layout { rooms: vec![], ..two_rooms() }.build().is_err());
        let mut l = two_rooms();
        l.rooms[0].air.max.x = 0.0;
        assert!(l.build().is_err());
    }
}
