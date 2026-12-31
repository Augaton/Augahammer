use egui::{RichText, Ui};
use hp_app::i18n::TrTable;
use hp_app::settings::SelectModeSetting;
use hp_app::{Action, AppState, t};

use crate::common::{action_enabled, close_on_escape, with_action_tooltip};
use crate::toolbar::SELECT_MODES;

const ROW: f32 = 22.0;
const THUMB: f32 = 76.0;

fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(ui.visuals().weak_text_color()));
}

fn wide_button(ui: &mut Ui, button: egui::Button<'_>) -> egui::Response {
    ui.vertical_centered_justified(|ui| ui.add(button.min_size(egui::vec2(0.0, ROW)))).inner
}

pub fn object_bar(ui: &mut Ui, state: &mut AppState) {
    ui.spacing_mut().item_spacing.y = 2.0;
    select_modes(ui, state);
    ui.add_space(4.0);
    current_texture(ui, state);
}

fn select_modes(ui: &mut Ui, state: &mut AppState) {
    caption(ui, t!("select_mode.label"));
    let current = state.settings.edit.select_mode;
    for (mode, action) in SELECT_MODES {
        let on = current == mode;
        let tip = match mode {
            SelectModeSetting::Groups => t!("shell.toolbar.mode_groups_tip"),
            SelectModeSetting::Objects => t!("shell.toolbar.mode_objects_tip"),
            SelectModeSetting::Solids => t!("shell.toolbar.mode_solids_tip"),
        };
        let r = wide_button(ui, egui::Button::new(action.label()).selected(on));
        if r.on_hover_text(tip).clicked() && !on {
            state.settings.edit.select_mode = mode;
            state.settings_dirty = true;
        }
    }
}

fn current_texture(ui: &mut Ui, state: &mut AppState) {
    caption(ui, t!("shell.object_bar.texture"));
    let name = state.current_material.clone();
    let mut picked = None;
    egui::ComboBox::from_id_salt("hp_object_bar_texture")
        .width(ui.available_width())
        .truncate()
        .selected_text(&name)
        .show_ui(ui, |ui| {
            for material in &state.settings.browser.recent_materials {
                if ui.selectable_label(material.eq_ignore_ascii_case(&name), material).clicked() {
                    picked = Some(material.clone());
                }
            }
            close_on_escape(ui);
        })
        .response
        .on_hover_text(&name);
    if let Some(material) = picked {
        state.use_material(&material);
    }
    ui.horizontal(|ui| {
        let (rect, r) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), egui::Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        ui.painter().rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        if let Some(thumb) = hp_app::widgets::current_texture_thumb(&ui.ctx().clone(), state) {
            thumb.paint(ui.painter(), rect.shrink(1.0), true);
        }
        let border = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().rect_stroke(rect, 0.0, border, egui::StrokeKind::Inside);
        if with_action_tooltip(r, state, Action::BrowseTextures).clicked() {
            state.request(Action::BrowseTextures);
        }
        ui.vertical(|ui| {
            for (action, key) in [
                (Action::BrowseTextures, "shell.object_bar.browse"),
                (Action::ReplaceTextures, "shell.object_bar.replace"),
            ] {
                let r = wide_button(ui, egui::Button::new(t!(key)));
                if with_action_tooltip(r, state, action).clicked() {
                    state.request(action);
                }
            }
            if let Some(info) = state.assets.material_info(&name) {
                caption(ui, &format!("{}x{}", info.width, info.height));
            }
        });
    });
}

pub fn move_selected(ui: &mut Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        caption(ui, t!("shell.toolbar.move_selected"));
        ui.add_space(2.0);
        for (action, key) in [
            (Action::MoveToWorld, "shell.toolbar.to_world"),
            (Action::TieToEntity, "shell.toolbar.to_entity"),
            (Action::ConvertToDetail, "shell.toolbar.to_detail"),
        ] {
            let enabled = action_enabled(state, action);
            let r = ui.add_enabled(enabled, egui::Button::new(t!(key)).min_size(egui::vec2(0.0, ROW)));
            if with_action_tooltip(r, state, action).clicked() {
                state.request(action);
            }
        }
    });
}

pub(crate) const TR: TrTable = &[
    ("shell.object_bar.texture", "Current texture:", "Texture actuelle :"),
    ("shell.object_bar.browse", "Browse...", "Parcourir..."),
    ("shell.object_bar.replace", "Replace...", "Remplacer..."),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(ui: &mut Ui, state: &mut AppState) {
        object_bar(ui, state);
        move_selected(ui, state);
    }

    fn state() -> AppState {
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        state.use_material("brick/a_rather_long_folder_name/brickfloor001a_with_a_long_name");
        state
    }

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 600.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| bar(ui, state));
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.expect("an accessibility tree");
        let button = |n: &egui::accesskit::Node| {
            let b = n.bounds().filter(|_| n.role() == egui::Role::Button)?;
            let min = egui::pos2(b.x0 as f32, b.y0 as f32);
            Some((n.label()?.to_owned(), egui::Rect::from_min_max(min, egui::pos2(b.x1 as f32, b.y1 as f32))))
        };
        tree.nodes.iter().filter_map(|(_, n)| button(n)).collect()
    }

    fn click(ctx: &egui::Context, state: &mut AppState, label: &str) {
        let buttons = frame(ctx, state, vec![]);
        let pos = buttons.iter().find(|b| b.0 == label).unwrap_or_else(|| panic!("{label} in {buttons:?}")).1.center();
        frame(ctx, state, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let modifiers = egui::Modifiers::NONE;
            frame(ctx, state, vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
    }

    #[test]
    fn buttons_change_the_mode_and_open_the_texture_windows() {
        let _lang = hp_app::testing::lang_lock();
        let mut state = state();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let buttons = frame(&ctx, &mut state, vec![]);
        let top = |label: &str| buttons.iter().find(|b| b.0 == label).unwrap_or_else(|| panic!("{label}")).1.top();
        let order = ["Groups", "Objects", "Solids", "Browse...", "Replace...", "To world"].map(top);
        assert!(order.windows(2).all(|w| w[0] < w[1]), "stacked like the object bar of Hammer: {order:?}");
        click(&ctx, &mut state, "Solids");
        assert_eq!(state.settings.edit.select_mode, SelectModeSetting::Solids);
        assert!(state.settings_dirty);
        click(&ctx, &mut state, "Browse...");
        click(&ctx, &mut state, "Replace...");
        assert_eq!(state.requested_actions, vec![Action::BrowseTextures, Action::ReplaceTextures]);
    }

    #[test]
    fn a_narrow_dock_can_shrink() {
        let _lang = hp_app::testing::lang_lock();
        let mut state = state();
        for lang in hp_app::i18n::Lang::ALL {
            hp_app::i18n::set_lang(lang);
            let ctx = egui::Context::default();
            let mut widths = Vec::new();
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let r = egui::Panel::right("hp_test_dock")
                        .resizable(true)
                        .default_size(220.0)
                        .min_size(220.0)
                        .show(ui, |ui| bar(ui, &mut state));
                    widths.push(r.response.rect.width());
                });
                out.textures_delta.clear();
            }
            let last = *widths.last().expect("frames");
            hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
            assert!(last <= 220.5, "{lang:?}: the dock grew to {widths:?}");
        }
    }
}
