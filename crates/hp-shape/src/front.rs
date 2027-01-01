//! The side of a model people look at. The engine says that it is +X, and many models do not follow.

use glam::{DVec2, DVec3};

use crate::{ModelShape, TriMesh};

/// The front of a model and what tells it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    /// Where the front looks when the model has the angles 0 0 0, in degrees.
    pub yaw: f64,
    pub why: &'static str,
}

const SEATS: [&str; 8] = ["chair", "seat", "couch", "sofa", "bench", "toilet", "armchair", "stool"];
const SCREENS: [&str; 5] = ["screen", "display", "monitor_glass", "lcd", "crt"];

fn area_normal(m: &TriMesh, i: usize) -> DVec3 {
    let [a, b, c] = m.tris[i].map(|v| m.verts[v as usize]);
    let n = (b - a).cross(c - a) / 2.0;
    if n.dot(m.normals[i]) < 0.0 { -n } else { n }
}

/// A direction on the floor as a yaw: the sides of the model when it is close to one.
fn yaw_of(d: DVec2) -> f64 {
    let yaw = d.y.atan2(d.x).to_degrees();
    let side = (yaw / 90.0).round() * 90.0;
    let yaw = if (yaw - side).abs() < 20.0 { side } else { (yaw / 5.0).round() * 5.0 };
    if yaw <= -180.0 { 180.0 } else { yaw + 0.0 }
}

/// Where the faces with a picture look, when they all look the same way.
fn screen(shape: &ModelShape) -> Option<f64> {
    let m = &shape.render;
    let lit = |tag: u32| {
        let name = shape.materials.get(tag as usize).map(|n| n.rsplit('/').next().unwrap_or(n).to_ascii_lowercase());
        name.is_some_and(|n| SCREENS.iter().any(|s| n.contains(s)))
    };
    let (mut sum, mut area) = (DVec3::ZERO, 0.0);
    for i in (0..m.tris.len()).filter(|i| lit(m.tags[*i])) {
        let n = area_normal(m, i);
        sum += n;
        area += n.length();
    }
    let flat = sum.truncate();
    (area > 1.0 && flat.length() > area * 0.6).then(|| yaw_of(flat))
}

/// Whoever sits turns the back to the backrest: the top of a seat is behind its middle.
fn seat(shape: &ModelShape) -> Option<f64> {
    let m = &shape.render;
    let b = m.bounds();
    let size = b.size();
    let high = b.min.z + size.z * 0.7;
    let mut top = (DVec2::ZERO, 0.0);
    for i in 0..m.tris.len() {
        let c = m.tris[i].iter().map(|v| m.verts[*v as usize]).sum::<DVec3>() / 3.0;
        let w = area_normal(m, i).length();
        if c.z > high {
            top = (top.0 + c.truncate() * w, top.1 + w);
        }
    }
    // A plank or a stool has no backrest.
    if top.1 <= 0.0 || size.z < size.x.min(size.y) * 0.5 {
        return None;
    }
    let back = top.0 / top.1 - b.center().truncate();
    (back.length() > size.x.min(size.y) * 0.15).then(|| yaw_of(-back))
}

/// A cabinet, a television or a machine: the makers of models put their work on the side that is seen, and leave the
/// back plain.
fn detailed(shape: &ModelShape) -> Option<f64> {
    let m = &shape.render;
    let mut sides = [0.0_f64; 4];
    let dirs = [DVec3::X, DVec3::Y, DVec3::NEG_X, DVec3::NEG_Y];
    for i in 0..m.tris.len() {
        let n = area_normal(m, i);
        if let Some(k) = dirs.iter().position(|d| n.dot(*d) > n.length() * 0.8) {
            sides[k] += 1.0;
        }
    }
    let best = (0..4).max_by(|a, b| sides[*a].total_cmp(&sides[*b]))?;
    let others = (0..4).filter(|k| *k != best).map(|k| sides[k]).fold(0.0, f64::max);
    let back = sides[(best + 2) % 4];
    (sides[best] >= 12.0 && sides[best] > others * 1.6 && sides[best] > back * 2.5)
        .then(|| yaw_of(dirs[best].truncate()))
}

/// The front of a model, when its mesh tells it for sure.
pub fn front(shape: &ModelShape) -> Option<Front> {
    if let Some(yaw) = screen(shape) {
        return Some(Front { yaw, why: "its screen" });
    }
    let name = shape.path.rsplit('/').next().unwrap_or(&shape.path).to_ascii_lowercase();
    if SEATS.iter().any(|s| name.contains(s)) {
        return seat(shape).map(|yaw| Front { yaw, why: "its backrest" });
    }
    detailed(shape).map(|yaw| Front { yaw, why: "the side with the details" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(path: &str, list: &[([f64; 3], [f64; 3])]) -> ModelShape {
        let mut render = TriMesh::new();
        for (tag, (lo, hi)) in list.iter().enumerate() {
            render.append(&TriMesh::convex_box(DVec3::from_array(*lo), DVec3::from_array(*hi), tag as u32));
        }
        ModelShape { path: path.to_owned(), render, ..ModelShape::default() }
    }

    #[test]
    fn a_seat_looks_away_from_its_backrest() {
        for (back, yaw) in [
            (([-10.0, -10.0, 20.0], [-8.0, 10.0, 44.0]), 0.0),
            (([8.0, -10.0, 20.0], [10.0, 10.0, 44.0]), 180.0),
            (([-10.0, 8.0, 20.0], [10.0, 10.0, 44.0]), -90.0),
            (([-10.0, -10.0, 20.0], [10.0, -8.0, 44.0]), 90.0),
        ] {
            let seat = ([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]);
            let chair = boxes("models/props/chair01.mdl", &[seat, back]);
            assert_eq!(front(&chair).map(|f| f.yaw), Some(yaw));
            // The same mesh with a name that says nothing.
            assert_eq!(front(&boxes("models/props/thing01.mdl", &[seat, back])), None);
        }
        assert_eq!(front(&boxes("models/barstool01.mdl", &[([-8.0, -8.0, 0.0], [8.0, 8.0, 30.0])])), None);
        assert_eq!(front(&boxes("models/bench01.mdl", &[([-8.0, -40.0, 0.0], [8.0, 40.0, 6.0])])), None);
    }

    #[test]
    fn a_screen_and_the_details_show_the_front() {
        let case = ([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]);
        let mut tv = boxes("models/tv01.mdl", &[case]);
        let pane = [DVec3::new(-8.0, -11.0, 2.0), DVec3::new(8.0, -11.0, 2.0), DVec3::new(8.0, -11.0, 18.0)];
        tv.render.add_polygon_facing(&pane, DVec3::NEG_Y, 1);
        tv.materials = vec!["models/tv/case".to_owned(), "models/tv/tv_screen".to_owned()];
        assert_eq!(front(&tv), Some(Front { yaw: -90.0, why: "its screen" }));
        // Handles on one side of a cabinet.
        let mut cabinet = boxes("models/cabinet01.mdl", &[case]);
        for i in 0..12 {
            let z = 1.0 + f64::from(i);
            let handle = [DVec3::new(-10.5, -2.0, z), DVec3::new(-10.5, 2.0, z), DVec3::new(-10.5, 2.0, z + 0.5)];
            cabinet.render.add_polygon_facing(&handle, DVec3::NEG_X, 0);
        }
        assert_eq!(front(&cabinet), Some(Front { yaw: 180.0, why: "the side with the details" }));
        assert_eq!(front(&boxes("models/crate01.mdl", &[case])), None);
    }
}
