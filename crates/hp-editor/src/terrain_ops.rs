use glam::{DVec2, DVec3};
use hp_geom::cave::CaveRock;
use hp_geom::{Aabb, Primitive, PrimitiveParams, build_disp, make_primitive, update_disp_tags};
use hp_vmf::multiblend::MultiBlend;
use hp_vmf::{DispInfo, Side, Solid};

use crate::document::Document;
use crate::scene::Owner;
use crate::selection::FaceRef;
use crate::{EditError, EditResult, Id};

pub const MAX_TERRAIN_TILES: usize = 4096;
const NODRAW: &str = "TOOLS/TOOLSNODRAW";

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainLayout {
    pub min: DVec2,
    pub size: DVec2,
    pub tiles: (u32, u32),
    pub power: u32,
    pub plane_z: f64,
    pub thickness: f64,
    pub material: String,
    pub lightmap_scale: i32,
    /// A rectangle without tiles, from its lowest to its highest corner. Tiles end on its edges.
    pub hole: Option<[DVec2; 2]>,
}

impl TerrainLayout {
    /// The rectangle of every tile, from its lowest to its highest corner, without those of the hole.
    pub fn rects(&self) -> Vec<[DVec2; 2]> {
        let (min, size, hole) = (self.min, self.size, self.hole);
        let xs = edges_around(min.x, size.x, self.tiles.0, hole.map(|h| h.map(|p| p.x)));
        let ys = edges_around(min.y, size.y, self.tiles.1, hole.map(|h| h.map(|p| p.y)));
        let filled = |[lo, hi]: &[DVec2; 2]| {
            let middle = (*lo + *hi) / 2.0;
            !hole.is_some_and(|[from, to]| middle.cmpgt(from).all() && middle.cmplt(to).all())
        };
        let row = |yw: &[f64]| {
            let (y0, y1) = (yw[0], yw[1]);
            xs.windows(2).map(move |xw| [DVec2::new(xw[0], y0), DVec2::new(xw[1], y1)])
        };
        ys.windows(2).flat_map(row).filter(filled).collect()
    }
}

pub struct TerrainSurface<'a> {
    pub height: &'a dyn Fn(f64, f64) -> f64,
    pub weights: Option<&'a dyn Fn(f64, f64) -> [f64; 4]>,
}

fn edges(min: f64, size: f64, count: u32) -> Vec<f64> {
    (0..=count)
        .map(|i| match i {
            0 => min,
            i if i == count => min + size,
            i => (min + size * f64::from(i) / f64::from(count)).round_ties_even(),
        })
        .collect()
}

/// The edges of the tiles on one axis, those of a hole included.
fn edges_around(min: f64, size: f64, count: u32, hole: Option<[f64; 2]>) -> Vec<f64> {
    let Some(hole) = hole else { return edges(min, size, count) };
    let step = size / f64::from(count);
    let mut out = vec![min];
    for end in [hole[0], hole[1], min + size] {
        let from = out[out.len() - 1];
        if end - from > 1e-6 {
            let n = ((end - from) / step).round().max(1.0) as u32;
            out.extend(edges(from, end - from, n).into_iter().skip(1));
        }
    }
    out
}

/// A block with a material on the side that faces `normal` and on `rims`, nodraw on the rest. Gives that side too.
fn tile_brush(
    bounds: Aabb,
    normal: DVec3,
    rims: &[DVec3],
    material: &str,
    lightmap_scale: i32,
    next: &mut u32,
) -> EditResult<(Vec<Side>, usize)> {
    let params = PrimitiveParams {
        kind: Primitive::Block,
        bounds,
        material: material.to_owned(),
        lightmap_scale,
        ..PrimitiveParams::default()
    };
    let mut made = make_primitive(&params, &mut || {
        let id = *next;
        *next = next.saturating_add(1);
        id
    })?;
    let mut sides = made.pop().ok_or(EditError::Nothing("no solid created"))?;
    let faces = |s: &Side, n: &DVec3| s.normal().dot(*n) > 0.99;
    let top = sides
        .iter()
        .position(|s| faces(s, &normal))
        .ok_or_else(|| EditError::Invalid("the tile has no top face".to_owned()))?;
    for (i, s) in sides.iter_mut().enumerate() {
        if i != top && !rims.iter().any(|r| faces(s, r)) {
            s.material = NODRAW.to_owned();
        }
    }
    Ok((sides, top))
}

impl Document {
    /// Covers the inside of a box with rock, one displacement per tile.
    pub fn create_cave(
        &mut self,
        rock: &CaveRock,
        material: &str,
        lightmap_scale: i32,
        label: &str,
    ) -> EditResult<Vec<Id>> {
        const POWER: u32 = 3;
        let mut next = self.next_side_id;
        let (mut pieces, mut tops) = (Vec::new(), Vec::new());
        for t in &rock.tiles {
            let (sides, top) = tile_brush(t.bounds, t.normal, &t.rims, material, lightmap_scale, &mut next)?;
            pieces.push(sides);
            tops.push(top);
        }
        self.tx(label, |doc| {
            let ids = doc.create_solids(pieces, Owner::World)?;
            let faces: Vec<FaceRef> = ids.iter().zip(&tops).map(|(id, top)| FaceRef::new(*id, *top)).collect();
            doc.create_displacements(&faces, POWER)?;
            doc.reshape(&faces, label, &|disp, poly| move_points(disp, poly, &|p| rock.surface(p)))?;
            Ok(ids)
        })
    }

    pub fn create_terrain(
        &mut self,
        layout: &TerrainLayout,
        surface: &TerrainSurface<'_>,
        label: &str,
    ) -> EditResult<Vec<Id>> {
        let (tx, ty) = layout.tiles;
        let count = (tx as usize).saturating_mul(ty as usize);
        if tx == 0 || ty == 0 || count > MAX_TERRAIN_TILES {
            return Err(EditError::Invalid(format!("the terrain needs 1 to {MAX_TERRAIN_TILES} tiles")));
        }
        if !(2..=4).contains(&layout.power) {
            return Err(hp_geom::GeomError::BadPower(layout.power).into());
        }
        let finite = layout.min.is_finite() && layout.size.is_finite() && layout.plane_z.is_finite();
        if !finite || layout.size.min_element() <= 0.0 || !(layout.thickness.is_finite() && layout.thickness > 0.0) {
            return Err(EditError::Invalid("terrain size and thickness must be positive numbers".to_owned()));
        }
        if layout.min.abs().max_element() > 16384.0 || layout.size.max_element() > 32768.0 {
            return Err(EditError::Invalid("the terrain is outside the map limits".to_owned()));
        }
        let max = layout.min + layout.size;
        if layout.hole.is_some_and(|[lo, hi]| lo.cmplt(layout.min).any() || hi.cmpgt(max).any() || lo.cmpge(hi).any()) {
            return Err(EditError::Invalid("the hole is not inside the terrain".to_owned()));
        }
        let mut next = self.next_side_id;
        let mut pieces: Vec<Vec<Side>> = Vec::with_capacity(count);
        let mut tops: Vec<usize> = Vec::with_capacity(count);
        for [lo, hi] in layout.rects() {
            let bounds = Aabb::new(lo.extend(layout.plane_z - layout.thickness), hi.extend(layout.plane_z));
            let (sides, top) = tile_brush(bounds, DVec3::Z, &[], &layout.material, layout.lightmap_scale, &mut next)?;
            tops.push(top);
            pieces.push(sides);
        }
        if pieces.is_empty() {
            return Err(EditError::Invalid("the hole leaves no room for the terrain".to_owned()));
        }
        self.tx(label, |doc| {
            let ids = doc.create_solids(pieces, Owner::World)?;
            let faces: Vec<FaceRef> = ids.iter().zip(&tops).map(|(id, top)| FaceRef::new(*id, *top)).collect();
            doc.create_displacements(&faces, layout.power)?;
            doc.set_terrain_surface(&faces, surface, label)?;
            Ok(ids)
        })
    }

    pub fn set_terrain_surface(
        &mut self,
        faces: &[FaceRef],
        surface: &TerrainSurface<'_>,
        label: &str,
    ) -> EditResult<usize> {
        self.reshape(faces, label, &|disp, poly| apply_surface(disp, poly, surface))
    }

    /// Changes the displacements of some faces; `change` tells whether it could.
    fn reshape(
        &mut self,
        faces: &[FaceRef],
        label: &str,
        change: &dyn Fn(&mut DispInfo, &[DVec3]) -> bool,
    ) -> EditResult<usize> {
        let mut updates: Vec<(Id, Solid)> = Vec::new();
        let mut count = 0;
        let mut seen = std::collections::HashSet::new();
        for f in faces {
            if !seen.insert(*f) {
                continue;
            }
            let Some(n) = self.scene.solids.get(&f.solid) else { continue };
            let Some(poly) = n.geom.face_for_side(f.side) else { continue };
            let Some(old) = n.solid.sides.get(f.side).and_then(|s| s.disp.as_deref()) else { continue };
            let mut disp = old.clone();
            if !change(&mut disp, &poly.vertices) {
                continue;
            }
            let idx = match updates.iter().position(|(id, _)| *id == f.solid) {
                Some(i) => i,
                None => {
                    updates.push((f.solid, n.solid.clone()));
                    updates.len() - 1
                }
            };
            if let Some(s) = updates.get_mut(idx).and_then(|(_, s)| s.sides.get_mut(f.side)) {
                s.disp = Some(Box::new(disp));
                count += 1;
            }
        }
        if count == 0 {
            return Ok(0);
        }
        self.tx(label, |doc| {
            doc.update_solids(updates);
            Ok(count)
        })
    }
}

fn apply_surface(disp: &mut DispInfo, poly: &[DVec3], surface: &TerrainSurface<'_>) -> bool {
    let Some(mesh) = build_disp(poly, disp) else { return false };
    let n = disp.row_len();
    let count = n * n;
    if mesh.base_positions.len() != count
        || disp.normals.len() != count
        || disp.distances.len() != count
        || disp.offsets.len() != count
    {
        return false;
    }
    let normal = mesh.face_normal;
    let mut blend = surface.weights.map(|_| MultiBlend::new(count));
    for (k, base) in mesh.base_positions.iter().enumerate() {
        let h = (surface.height)(base.x, base.y);
        if let (Some(nrm), Some(dist), Some(off)) =
            (disp.normals.get_mut(k), disp.distances.get_mut(k), disp.offsets.get_mut(k))
        {
            *nrm = normal;
            *dist = if h.is_finite() { h } else { 0.0 };
            *off = DVec3::ZERO;
        }
        if let (Some(w), Some(b)) = (surface.weights, blend.as_mut()) {
            let weights = w(base.x, base.y);
            if let Some(slot) = b.weights.get_mut(k) {
                *slot = weights;
            }
            if let Some(a) = disp.alphas.get_mut(k) {
                *a = (255.0 * (1.0 - weights[0])).clamp(0.0, 255.0);
            }
        }
    }
    if let Some(mut b) = blend {
        b.normalize();
        b.write_to(disp);
    }
    update_disp_tags(disp, poly);
    true
}

/// Moves every point of a displacement: `to` gives its place and its alpha.
fn move_points(disp: &mut DispInfo, poly: &[DVec3], to: &dyn Fn(DVec3) -> (DVec3, f64)) -> bool {
    let Some(mesh) = build_disp(poly, disp) else { return false };
    let count = mesh.base_positions.len();
    let lists = [disp.normals.len(), disp.distances.len(), disp.offsets.len(), disp.alphas.len()];
    if lists.iter().any(|n| *n != count) {
        return false;
    }
    for (k, base) in mesh.base_positions.iter().enumerate() {
        let (p, alpha) = to(*base);
        let way = p - *base;
        disp.normals[k] = way.normalize_or(mesh.face_normal);
        disp.distances[k] = way.length();
        disp.offsets[k] = DVec3::ZERO;
        disp.alphas[k] = alpha;
    }
    update_disp_tags(disp, poly);
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::float_cmp)]

    use super::*;

    fn layout(tiles: (u32, u32), power: u32) -> TerrainLayout {
        TerrainLayout {
            min: DVec2::new(-512.0, -256.0),
            size: DVec2::new(1024.0, 512.0),
            tiles,
            power,
            plane_z: 0.0,
            thickness: 16.0,
            material: "DEV/DEV_BLENDMEASURE".to_owned(),
            lightmap_scale: 16,
            hole: None,
        }
    }

    fn ramp(x: f64, _y: f64) -> f64 {
        (x + 512.0) / 4.0
    }

    fn positions(doc: &Document, ids: &[Id]) -> Vec<DVec3> {
        let mut all = Vec::new();
        for id in ids {
            let node = doc.scene().solid(*id).unwrap();
            for (i, _) in node.solid.sides.iter().enumerate() {
                if let Some(m) = node.disp_mesh(i) {
                    all.extend(m.positions.iter().copied());
                }
            }
        }
        all
    }

    #[test]
    fn terrain_tiles_follow_the_height_function_and_share_seams() {
        let mut doc = Document::new_empty();
        let surface = TerrainSurface { height: &ramp, weights: None };
        let ids = doc.create_terrain(&layout((4, 2), 3), &surface, "Generate terrain").unwrap();
        assert_eq!(ids.len(), 8);
        assert_eq!(doc.disp_faces().len(), 8);
        let all = positions(&doc, &ids);
        assert_eq!(all.len(), 8 * 81);
        for p in &all {
            assert!((p.z - ramp(p.x, p.y)).abs() < 1e-6, "{p:?}");
        }
        let mut by_xy: std::collections::HashMap<(i64, i64), f64> = std::collections::HashMap::new();
        for p in &all {
            let key = ((p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64);
            let z = *by_xy.entry(key).or_insert(p.z);
            assert!((z - p.z).abs() < 1e-6, "seam mismatch at {key:?}");
        }
        assert_eq!(by_xy.len(), (4 * 8 + 1) * (2 * 8 + 1));
        let xs: Vec<f64> = all.iter().map(|p| p.x).collect();
        assert_eq!(xs.iter().copied().fold(f64::MAX, f64::min), -512.0);
        assert_eq!(xs.iter().copied().fold(f64::MIN, f64::max), 512.0);
    }

    #[test]
    fn a_hole_has_no_tiles_and_no_crack_around_it() {
        let mut doc = Document::new_empty();
        let hole = [DVec2::new(-100.0, -60.0), DVec2::new(220.0, 256.0)];
        let surface = TerrainSurface { height: &ramp, weights: None };
        let l = TerrainLayout { hole: Some(hole), ..layout((4, 2), 2) };
        let ids = doc.create_terrain(&l, &surface, "Generate terrain").unwrap();
        let all = positions(&doc, &ids);
        assert!(!all.iter().any(|p| p.x > -99.0 && p.x < 219.0 && p.y > -59.0 && p.y < 255.0));
        let at = |x: f64, y: f64| all.iter().filter(|p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6).count();
        assert!(at(-100.0, -60.0) == 3 && at(220.0, -60.0) == 3, "three tiles meet at a corner of the hole");
        assert_eq!(at(-100.0, 256.0), 1, "the hole reaches this edge");
        let area: f64 = ids.iter().map(|id| doc.scene().solid(*id).unwrap().bounds.size()).map(|s| s.x * s.y).sum();
        assert!((area - (1024.0 * 512.0 - 320.0 * 316.0)).abs() < 1e-3, "{area}");
        let out = TerrainLayout { hole: Some([DVec2::splat(-900.0), DVec2::ZERO]), ..layout((4, 2), 2) };
        assert!(doc.create_terrain(&out, &surface, "x").is_err());
        let all_of_it = TerrainLayout { hole: Some([l.min, l.min + l.size]), ..l };
        assert!(doc.create_terrain(&all_of_it, &surface, "x").is_err());
    }

    #[test]
    fn terrain_is_one_undo_step_and_selects_the_tiles() {
        let mut doc = Document::new_empty();
        let surface = TerrainSurface { height: &ramp, weights: None };
        let ids = doc.create_terrain(&layout((2, 2), 2), &surface, "Generate terrain").unwrap();
        assert_eq!(doc.selected_solid_ids().len(), ids.len());
        assert!(doc.undo());
        assert!(doc.scene().solids.is_empty());
        assert!(doc.redo());
        assert_eq!(doc.disp_faces().len(), 4);
    }

    #[test]
    fn weights_write_four_way_blend_rows_and_alpha() {
        let mut doc = Document::new_empty();
        let weights = |x: f64, _y: f64| if x < 0.0 { [1.0, 0.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0, 0.0] };
        let surface = TerrainSurface { height: &ramp, weights: Some(&weights) };
        let ids = doc.create_terrain(&layout((2, 1), 2), &surface, "Import heightmap").unwrap();
        let mut saw_rock = false;
        for id in &ids {
            let node = doc.scene().solid(*id).unwrap();
            for side in &node.solid.sides {
                let Some(d) = side.disp.as_deref() else { continue };
                let mb = MultiBlend::of(d).unwrap();
                saw_rock |= mb.weights.iter().any(|w| w[1] > 0.99);
                assert!(d.alphas.iter().any(|a| *a == 0.0 || *a == 255.0));
            }
        }
        assert!(saw_rock);
    }

    #[test]
    fn replacing_heights_keeps_the_solids_and_rejects_bad_layouts() {
        let mut doc = Document::new_empty();
        let flat = |_x: f64, _y: f64| 0.0;
        let surface = TerrainSurface { height: &flat, weights: None };
        let ids = doc.create_terrain(&layout((2, 1), 2), &surface, "Generate terrain").unwrap();
        let faces = doc.disp_faces();
        let up = |_x: f64, _y: f64| 40.0;
        let n = doc
            .set_terrain_surface(&faces, &TerrainSurface { height: &up, weights: None }, "Generate terrain")
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(doc.scene().solids.len(), ids.len());
        assert!(positions(&doc, &ids).iter().all(|p| (p.z - 40.0).abs() < 1e-6));
        assert!(doc.create_terrain(&layout((0, 1), 2), &surface, "x").is_err());
        assert!(doc.create_terrain(&layout((1, 1), 5), &surface, "x").is_err());
        assert!(doc.create_terrain(&layout((100, 100), 2), &surface, "x").is_err());
    }

    #[test]
    fn a_cave_is_sewn_and_opens_where_asked() {
        let mut doc = Document::new_empty();
        let cave = hp_geom::cave::Cave {
            air: Aabb::new(DVec3::ZERO, DVec3::new(1024.0, 768.0, 512.0)),
            depth: 96.0,
            roughness: 0.5,
            stalactites: None,
            mounds: Vec::new(),
            open: vec![Aabb::new(DVec3::new(-16.0, 300.0, 0.0), DVec3::new(0.0, 396.0, 128.0))],
            clear: Vec::new(),
            tile: None,
            seed: 2,
        };
        let rock = cave.build().unwrap();
        let ids = doc.create_cave(&rock, "nature/rock", 32, "Cave").unwrap();
        assert_eq!(ids.len(), rock.tiles.len());
        // Every border point of a displacement is a point of another one, but around the opening.
        let mut seen: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::new();
        let mut border = Vec::new();
        for f in doc.disp_faces() {
            let m = doc.scene().solid(f.solid).unwrap().disp_mesh(f.side).unwrap();
            let n = m.row_len;
            for (k, p) in m.positions.iter().enumerate() {
                let (i, j) = (k % n, k / n);
                if i == 0 || j == 0 || i == n - 1 || j == n - 1 {
                    let key = (*p * 8.0).round().to_array().map(|v| v as i64);
                    *seen.entry(key).or_default() += 1;
                    border.push((*p, key));
                }
            }
        }
        for (p, key) in border {
            let beside = p.x < 2.0 && (299.0..=397.0).contains(&p.y) && p.z < 129.0;
            assert!(seen[&key] > 1 || beside, "a seam opens at {p}");
        }
        let rims = |id: &Id| {
            let node = doc.scene().solid(*id).unwrap();
            node.solid.sides.iter().filter(|s| s.material == "nature/rock").count() > 1
        };
        assert!(ids.iter().filter(|id| rims(id)).count() >= 3);
        assert!(doc.undo() && doc.disp_faces().is_empty());
    }
}
