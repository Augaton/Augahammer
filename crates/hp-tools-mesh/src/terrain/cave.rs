use hp_app::state::AppState;
use hp_editor::{Document, EditError, Id, ObjRef, Owner};
use hp_geom::Aabb;
use hp_geom::cave::{Cave, MIN_SIDE};

pub const UNDO_CAVE: &str = "Generate cave";
/// Thickness of the walls around the rock.
const WALL: f64 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub struct CaveOptions {
    pub material: String,
    /// How far the rock comes out of the walls, 0: by the size of the cave.
    pub depth: f64,
    pub roughness: f64,
    pub stalactites: bool,
    pub lightmap_scale: i32,
    pub seed: u64,
}

impl Default for CaveOptions {
    fn default() -> Self {
        Self {
            material: "nature/rockwall010b".to_owned(),
            depth: 0.0,
            roughness: 0.5,
            stalactites: true,
            lightmap_scale: 32,
            seed: 1,
        }
    }
}

/// What the selected brushes stand for.
#[derive(Clone, Debug, PartialEq)]
pub struct CaveVolume {
    pub room: (Id, Aabb),
    /// The other brushes: each opens the walls it goes through.
    pub passages: Vec<(Id, Aabb)>,
}

/// The largest selected brush becomes the cave, the others its passages. Displacements do not count: the rock of a
/// cave just made stays selected. None: no world brush is selected, or the largest is too thin for a cave.
pub fn volume_of(doc: &Document) -> Option<CaveVolume> {
    let mut solids: Vec<(Id, Aabb)> = doc
        .selected_objects()
        .into_iter()
        .filter_map(|o| if let ObjRef::Solid(id) = o { Some(id) } else { None })
        .filter_map(|id| {
            doc.scene()
                .solid(id)
                .filter(|n| n.owner == Owner::World && n.disp.iter().all(Option::is_none))
                .map(|n| (id, n.geom.aabb))
        })
        .collect();
    let volume = |b: &Aabb| b.size().element_product();
    let largest = (0..solids.len()).max_by(|a, b| volume(&solids[*a].1).total_cmp(&volume(&solids[*b].1)))?;
    let room = solids.swap_remove(largest);
    (room.1.size().min_element() >= MIN_SIDE).then_some(CaveVolume { room, passages: solids })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaveReport {
    pub displacements: usize,
    pub seed: u64,
}

/// Turns the selected brushes into a cave: closed walls around the largest one, covered with rock inside, open where
/// the others go through. One undo step.
pub fn generate_cave(state: &mut AppState, opts: &CaveOptions) -> Result<CaveReport, String> {
    let v = volume_of(&state.doc).ok_or("no brush of the world, of at least 64 units on every side, is selected")?;
    let (id, air) = v.room;
    let walls = air.expand(WALL);
    if let Some((id, _)) = v.passages.iter().find(|(_, b)| !b.intersects(&walls)) {
        return Err(format!("the passage {id} does not reach the cave"));
    }
    let small = air.size().min_element();
    let rock = Cave {
        air,
        depth: if opts.depth > 0.0 { opts.depth } else { (small / 8.0).round().max(4.0) },
        roughness: opts.roughness.clamp(0.0, 1.0),
        stalactites: (!opts.stalactites).then_some(0),
        mounds: Vec::new(),
        open: v.passages.iter().map(|(_, b)| *b).collect(),
        clear: Vec::new(),
        tile: None,
        seed: opts.seed,
    }
    .build()
    .map_err(|e| e.to_string())?;
    let passages: Vec<Id> = v.passages.iter().map(|(id, _)| *id).collect();
    let solids = |ids: &[Id]| ids.iter().copied().map(ObjRef::Solid).collect::<Vec<_>>();
    let made = state.doc.transaction(UNDO_CAVE, |doc| -> Result<usize, EditError> {
        doc.hollow(&[id], -WALL)?;
        if !passages.is_empty() {
            doc.carve(&passages)?;
            doc.delete(&solids(&passages))?;
        }
        let ids = doc.create_cave(&rock, opts.material.trim(), opts.lightmap_scale, UNDO_CAVE)?;
        doc.group(&solids(&ids))?;
        Ok(ids.len())
    });
    Ok(CaveReport { displacements: made.map_err(|e| crate::common::edit_error_text(&e))?, seed: opts.seed })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use glam::DVec3;
    use hp_app::testing::test_state;
    use hp_editor::SelectOp;
    use hp_geom::PrimitiveParams;

    use super::*;

    fn block(state: &mut AppState, min: [f64; 3], max: [f64; 3]) -> Id {
        let params = PrimitiveParams {
            bounds: Aabb::new(DVec3::from(min), DVec3::from(max)),
            material: "brick/brickwall001a".to_owned(),
            ..Default::default()
        };
        state.doc.create_primitive(&params, Owner::World).unwrap()[0]
    }

    #[test]
    fn selected_brushes_become_a_closed_cave_with_its_passage() {
        let mut s = test_state();
        assert!(generate_cave(&mut s, &CaveOptions::default()).is_err(), "nothing selected");
        block(&mut s, [0.0; 3], [512.0, 512.0, 16.0]);
        assert_eq!(volume_of(&s.doc), None, "a floor is too thin for a cave");
        s.doc.undo();
        let passage = block(&mut s, [-64.0, 300.0, 0.0], [32.0, 428.0, 128.0]);
        let room = block(&mut s, [0.0; 3], [1024.0, 768.0, 512.0]);
        let steps = s.doc.history_len().0;
        s.doc.select(&[ObjRef::Solid(passage), ObjRef::Solid(room)], SelectOp::Replace);
        let v = volume_of(&s.doc).unwrap();
        assert_eq!((v.room.0, v.passages[0].0), (room, passage));
        let before = s.doc.scene().solids().len();
        let r = generate_cave(&mut s, &CaveOptions::default()).unwrap();
        assert!(r.displacements > 30 && r.displacements == s.doc.disp_faces().len());
        assert_eq!(s.doc.selected_objects().len(), r.displacements, "the rock is selected");
        assert_eq!(volume_of(&s.doc), None, "the rock itself does not become another cave");
        // A player fits through the wall, and nowhere else: the six walls are there.
        let blocked = |a: [f64; 3], b: [f64; 3]| {
            let b = Aabb::new(DVec3::from(a), DVec3::from(b));
            s.doc.scene().solids().iter().any(|(_, n)| n.geom.aabb.expand(-0.01).intersects(&b))
        };
        assert!(!blocked([-15.0, 301.0, 1.0], [-1.0, 427.0, 127.0]), "the passage is open");
        for (a, b) in [
            ([-15.0, 10.0, 10.0], [-1.0, 20.0, 20.0]),
            ([1025.0, 10.0, 10.0], [1039.0, 20.0, 20.0]),
            ([10.0, -15.0, 10.0], [20.0, -1.0, 20.0]),
            ([10.0, 769.0, 10.0], [20.0, 783.0, 20.0]),
            ([10.0, 10.0, -15.0], [20.0, 20.0, -1.0]),
            ([10.0, 10.0, 513.0], [20.0, 20.0, 527.0]),
        ] {
            assert!(blocked(a, b), "{a:?}");
        }
        assert_eq!(s.doc.history_len().0, steps + 1, "one step, the selection aside");
        assert!(s.doc.undo());
        assert_eq!(s.doc.scene().solids().len(), before);
    }

    #[test]
    fn a_passage_far_from_the_cave_is_told() {
        let mut s = test_state();
        let far = block(&mut s, [4000.0, 0.0, 0.0], [4064.0, 64.0, 64.0]);
        let room = block(&mut s, [0.0; 3], [512.0; 3]);
        s.doc.select(&[ObjRef::Solid(far), ObjRef::Solid(room)], SelectOp::Replace);
        assert!(generate_cave(&mut s, &CaveOptions::default()).unwrap_err().contains("passage"));
        assert!(s.doc.disp_faces().is_empty());
    }
}
