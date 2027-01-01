//! What the filters of the model browser need to know of each model, read from the files in the background.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use egui::{RichText, Ui};
use hp_app::{AssetsApi, t, tf};
use hp_fs::{AssetEntry, GameFs};

const BATCH: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Facts {
    pub physics: bool,
    pub static_prop: bool,
    /// The largest dimension in units, when the header could be read.
    pub size: Option<f32>,
}

fn read_facts(fs: &GameFs, path: &str) -> Facts {
    let header = fs.read_with(path, |bytes| hp_mdl::read_header(bytes).ok()).flatten();
    Facts {
        physics: fs.exists(&hp_mdl::phy_path(path)),
        static_prop: header.as_ref().is_some_and(hp_mdl::MdlHeaderInfo::is_static_prop),
        size: header.map(|h| {
            let (min, max) = h.bounds();
            min.iter().zip(max).map(|(a, b)| b - a).fold(0.0, f32::max)
        }),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SizeFilter {
    #[default]
    Any,
    Under32,
    Under128,
    Under512,
    Over512,
}

impl SizeFilter {
    const ALL: [Self; 5] = [Self::Any, Self::Under32, Self::Under128, Self::Under512, Self::Over512];

    fn range(self) -> std::ops::Range<f32> {
        match self {
            Self::Any => 0.0..f32::INFINITY,
            Self::Under32 => 0.0..32.0,
            Self::Under128 => 32.0..128.0,
            Self::Under512 => 128.0..512.0,
            Self::Over512 => 512.0..f32::INFINITY,
        }
    }

    fn label(self) -> String {
        let std::ops::Range { start, end } = self.range();
        match self {
            Self::Any => t!("entities.size_any").to_owned(),
            Self::Under32 => tf!("entities.size_under", end),
            Self::Under128 | Self::Under512 => tf!("entities.size_between", start, end),
            Self::Over512 => tf!("entities.size_over", start),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelFilter {
    pub favorites: bool,
    pub physics: bool,
    pub static_prop: bool,
    pub size: SizeFilter,
}

impl ModelFilter {
    pub fn needs_facts(self) -> bool {
        self.physics || self.static_prop || self.size != SizeFilter::Any
    }

    pub fn passes(self, facts: &Facts) -> bool {
        (!self.physics || facts.physics)
            && (!self.static_prop || facts.static_prop)
            && (self.size == SizeFilter::Any || facts.size.is_some_and(|s| self.size.range().contains(&s)))
    }

    /// The row of filters. True when one of them changed.
    pub fn ui(&mut self, ui: &mut Ui) -> bool {
        let before = *self;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (on, label, tip) in [
                (&mut self.favorites, t!("entities.filter_favorites"), t!("entities.filter_favorites_tip")),
                (&mut self.physics, t!("entities.filter_physics"), t!("entities.filter_physics_tip")),
                (&mut self.static_prop, t!("entities.filter_static"), t!("entities.filter_static_tip")),
            ] {
                let chip = egui::Button::selectable(*on, RichText::new(label).small());
                if ui.add(chip).on_hover_text(tip).clicked() {
                    *on = !*on;
                }
            }
            egui::ComboBox::from_id_salt("hp_ui_entities.model_size")
                .selected_text(RichText::new(self.size.label()).small())
                .show_ui(ui, |ui| {
                    for size in SizeFilter::ALL {
                        ui.selectable_value(&mut self.size, size, size.label());
                    }
                })
                .response
                .on_hover_text(t!("entities.size_tip"));
        });
        *self != before
    }
}

/// The facts of every model of the list, in the order of the list.
#[derive(Default)]
pub(crate) struct ModelFacts {
    key: Option<(usize, usize, u64)>,
    total: usize,
    facts: Vec<Facts>,
    incoming: Option<Receiver<Vec<Facts>>>,
}

impl ModelFacts {
    /// Starts the reading when the list is new and takes what has arrived. True when there is more to show.
    pub fn sync(&mut self, ctx: &egui::Context, assets: &dyn AssetsApi, models: &Arc<Vec<AssetEntry>>) -> bool {
        let key = (Arc::as_ptr(models) as usize, models.len(), assets.generation());
        if self.key != Some(key) {
            let Some(fs) = assets.fs() else { return false };
            *self = Self { key: Some(key), total: models.len(), ..Self::default() };
            let (tx, rx) = channel();
            let (fs, models, repaint) = (fs.clone(), Arc::clone(models), ctx.clone());
            let spawned = std::thread::Builder::new().name("hp-model-facts".to_owned()).spawn(move || {
                hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
                for chunk in models.chunks(BATCH) {
                    if tx.send(chunk.iter().map(|m| read_facts(&fs, &m.name)).collect()).is_err() {
                        break;
                    }
                    repaint.request_repaint();
                }
            });
            match spawned {
                Ok(_) => self.incoming = Some(rx),
                Err(e) => log::warn!("model filter thread failed to start: {e}"),
            }
        }
        let before = self.facts.len();
        while let Some(rx) = &self.incoming {
            match rx.try_recv() {
                Ok(batch) => self.facts.extend(batch),
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    break;
                }
                Err(TryRecvError::Disconnected) => self.incoming = None,
            }
        }
        self.facts.len() != before
    }

    pub fn get(&self, model: u32) -> Option<&Facts> {
        self.facts.get(model as usize)
    }

    /// How far the reading is, from 0 to 1, while it goes on.
    pub fn progress(&self) -> Option<f32> {
        self.incoming.is_some().then(|| self.facts.len() as f32 / self.total.max(1) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_has_exactly_one_range() {
        for size in [0.0, 31.9, 32.0, 127.0, 128.0, 511.0, 512.0, 9000.0] {
            let n = SizeFilter::ALL[1..].iter().filter(|f| f.range().contains(&size)).count();
            assert_eq!(n, 1, "{size}");
        }
    }

    #[test]
    fn filters_add_up() {
        let crate_prop = Facts { physics: true, static_prop: false, size: Some(40.0) };
        let wall = Facts { physics: false, static_prop: true, size: Some(600.0) };
        let unreadable = Facts::default();
        let all = ModelFilter::default();
        assert!(!all.needs_facts());
        assert!([crate_prop, wall, unreadable].iter().all(|f| all.passes(f)));
        let physics = ModelFilter { physics: true, ..all };
        assert!(physics.needs_facts() && physics.passes(&crate_prop) && !physics.passes(&wall));
        let medium = ModelFilter { size: SizeFilter::Under128, ..physics };
        assert!(medium.passes(&crate_prop) && !medium.passes(&Facts { size: Some(128.0), ..crate_prop }));
        let large = ModelFilter { size: SizeFilter::Over512, ..all };
        assert!(large.passes(&wall) && !large.passes(&unreadable));
        assert!(!ModelFilter { favorites: true, ..all }.needs_facts());
    }
}
