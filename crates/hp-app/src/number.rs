use egui::emath::Numeric;
use egui::{DragValue, Response, Slider, Ui};

use crate::t;

/// A number field. Every number field of the interface goes through here, so that they all accept
/// a decimal comma and a calculation, and so that the typed text stays as typed until it is
/// validated (Enter, Tab or a click elsewhere): a value written at each key would come back
/// rounded or clamped and replace the text.
pub fn number<N: Numeric>(value: &mut N) -> DragValue<'_> {
    typed(DragValue::new(value))
}

pub fn typed(field: DragValue<'_>) -> DragValue<'_> {
    field.update_while_editing(false).custom_parser(parse_number)
}

/// A slider whose value is typed like in [`number`].
pub fn slider<N: Numeric>(value: &mut N, range: std::ops::RangeInclusive<N>) -> Slider<'_> {
    Slider::new(value, range).update_while_editing(false).custom_parser(parse_number)
}

/// A field for a value that several objects share. When their values differ (`mixed`), it shows so instead of one of
/// the values, and typing a value gives it to all of them, even the one the field was holding. Returns whether the
/// value was edited.
pub fn multi_number<N: Numeric>(
    ui: &mut Ui,
    width: f32,
    mixed: bool,
    value: &mut N,
    setup: impl for<'a> FnOnce(DragValue<'a>) -> DragValue<'a>,
) -> (Response, bool) {
    let mut written = false;
    let mut field = setup(typed(DragValue::from_get_set(|new| {
        if let Some(new) = new {
            *value = N::from_f64(new);
            written = true;
        }
        value.to_f64()
    })));
    if mixed {
        let text = mixed_text(ui, width);
        field = field.custom_formatter(move |_, _| text.clone());
    }
    let r = ui.add_sized([width, ui.spacing().interact_size.y], field);
    let edited = r.changed() || (mixed && written);
    (if mixed { r.on_hover_text(t!("common.multiple_values")) } else { r }, edited)
}

fn mixed_text(ui: &Ui, width: f32) -> String {
    let full = t!("common.multiple_values");
    let text_w = egui::WidgetText::from(full)
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
        .size()
        .x;
    if text_w + 2.0 * ui.spacing().button_padding.x <= width { full.to_owned() } else { "...".to_owned() }
}

/// Reads a number (`0.5`, `0,5`, `1 024`) or a calculation (`128/3`, `64*2+8`, `-(16+8)/2`).
pub fn parse_number(text: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '\u{2212}' => '-',
            ',' => '.',
            c => c,
        })
        .collect();
    let value = text.parse().ok().or_else(|| {
        let mut rest = text.as_str();
        sum(&mut rest, 0).filter(|_| rest.is_empty())
    })?;
    value.is_finite().then_some(value)
}

const MAX_DEPTH: usize = 32;

fn sum(rest: &mut &str, depth: usize) -> Option<f64> {
    let mut value = product(rest, depth)?;
    loop {
        if eat(rest, '+') {
            value += product(rest, depth)?;
        } else if eat(rest, '-') {
            value -= product(rest, depth)?;
        } else {
            return Some(value);
        }
    }
}

fn product(rest: &mut &str, depth: usize) -> Option<f64> {
    let mut value = factor(rest, depth)?;
    loop {
        if eat(rest, '*') {
            value *= factor(rest, depth)?;
        } else if eat(rest, '/') {
            value /= factor(rest, depth)?;
        } else {
            return Some(value);
        }
    }
}

fn factor(rest: &mut &str, depth: usize) -> Option<f64> {
    if depth >= MAX_DEPTH {
        return None;
    }
    if eat(rest, '-') {
        return factor(rest, depth + 1).map(|v| -v);
    }
    if eat(rest, '(') {
        let value = sum(rest, depth + 1)?;
        return eat(rest, ')').then_some(value);
    }
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    let (digits, after) = rest.split_at(end);
    *rest = after;
    digits.parse().ok()
}

fn eat(rest: &mut &str, c: char) -> bool {
    let after = rest.strip_prefix(c);
    *rest = after.unwrap_or(rest);
    after.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_with_a_point_or_a_comma() {
        for (text, value) in [("0.5", 0.5), ("0,5", 0.5), (" 1 024 ", 1024.0), ("\u{2212}3", -3.0), (".25", 0.25)] {
            assert_eq!(parse_number(text), Some(value), "{text}");
        }
        for text in ["", "abc", "1.2.3", "1,000,000", "inf", "nan", "-"] {
            assert_eq!(parse_number(text), None, "{text}");
        }
    }

    #[test]
    fn calculations_follow_the_usual_order() {
        for (text, value) in [
            ("128/4", 32.0),
            ("64*2+8", 136.0),
            ("8+64*2", 136.0),
            ("10-4-3", 3.0),
            ("-(16+8)/2", -12.0),
            ("2*-3", -6.0),
            ("0,5 * 3", 1.5),
        ] {
            assert_eq!(parse_number(text), Some(value), "{text}");
        }
        for text in ["1/0", "0/0", "(1+2", "1+2)", "2*", "*2", "4 x 2"] {
            assert_eq!(parse_number(text), None, "{text}");
        }
        assert_eq!(parse_number(&"(".repeat(100_000)), None);
        assert_eq!(parse_number(&"-".repeat(100_000)), None);
    }

    #[test]
    fn a_rounded_value_does_not_replace_the_typed_text() {
        let ctx = egui::Context::default();
        let mut stored = 16.0_f64;
        let mut center = egui::Pos2::ZERO;
        let mut frame = |stored: &mut f64, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                let mut shown = *stored;
                let r = ui.add(number(&mut shown).range(1.0..=64.0));
                center = r.rect.center();
                if r.changed() {
                    *stored = shown.round();
                }
            });
            out.textures_delta.clear();
            center
        };
        let pos = frame(&mut stored, vec![]);
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let click = egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
            frame(&mut stored, vec![egui::Event::PointerMoved(pos), click]);
        }
        for c in "0,5+24".chars() {
            frame(&mut stored, vec![egui::Event::Text(c.to_string())]);
            assert_eq!(stored, 16.0, "nothing is applied while typing");
        }
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut stored, vec![enter]);
        assert_eq!(stored, 25.0);
    }
}
