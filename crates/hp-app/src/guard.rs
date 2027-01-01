//! Buttons that an AI app may not press alone. The apps of the MCP server can click and type in the window: what
//! leaves the computer, starts a program, closes the window or loses work waits for the answer of the user.

use egui::{Context, Id, ViewportId};

/// Passes after an input of an app that still count as its doing: a click may act on the pass after it.
const ECHO: u64 = 4;
/// Passes that an allowed button has to be drawn again, and so pressed.
const ALLOWED: u64 = 30;

#[derive(Clone, Default)]
struct Guard {
    app_input: Option<u64>,
    asked: Option<String>,
    allowed: Option<(String, u64)>,
}

fn with<R>(ctx: &Context, f: impl FnOnce(&mut Guard, u64) -> R) -> R {
    let now = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
    ctx.data_mut(|d| f(d.get_temp_mut_or_default(Id::unique("hp_guard")), now))
}

/// Tells that an app, and not the user, gives the input of this pass.
pub fn app_input(ctx: &Context) {
    with(ctx, |g, now| g.app_input = Some(now));
}

/// Whether what happens now comes from the input of an app.
pub fn by_app(ctx: &Context) -> bool {
    with(ctx, |g, now| g.app_input.is_some_and(|at| now.saturating_sub(at) <= ECHO))
}

/// Asks the user whether an app may do this. One question at a time: the others are refused.
pub fn ask(ctx: &Context, what: &str) {
    with(ctx, |g, _| _ = g.asked.get_or_insert_with(|| what.to_owned()));
    ctx.send_viewport_cmd_to(
        ViewportId::ROOT,
        egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational),
    );
    ctx.request_repaint();
}

/// What the user is being asked.
pub fn asked(ctx: &Context) -> Option<String> {
    with(ctx, |g, _| g.asked.clone())
}

/// The answer of the user. Allowed, the button acts as soon as it is drawn again.
pub fn answer(ctx: &Context, yes: bool) {
    with(ctx, |g, now| g.allowed = g.asked.take().filter(|_| yes).map(|what| (what, now + ALLOWED)));
    ctx.request_repaint();
}

/// Lets a sensitive button act when the user pressed it, or allowed the app that did. Call it on every pass that draws
/// the button; `what` is its text, and names it in the question.
pub fn pass(ctx: &Context, pressed: bool, what: &str) -> bool {
    let allowed = with(ctx, |g, now| {
        let yes = g.allowed.as_ref().is_some_and(|(w, until)| w == what && now <= *until);
        if yes {
            g.allowed = None;
        }
        yes
    });
    if allowed {
        return true;
    }
    if !pressed || asked(ctx).is_some() {
        return false;
    }
    if !by_app(ctx) {
        return true;
    }
    ask(ctx, what);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One pass that draws a button; `app` tells who gives its input.
    fn pass_with(ctx: &Context, events: Vec<egui::Event>, app: bool, pressed: &mut usize) -> egui::Rect {
        if app {
            app_input(ctx);
        }
        let mut rect = egui::Rect::NOTHING;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let r = ui.button("Publish");
            rect = r.rect;
            if pass(ui.ctx(), r.clicked(), "Publish") {
                *pressed += 1;
            }
        });
        out.textures_delta.clear();
        rect
    }

    fn click(ctx: &Context, app: bool, pressed: &mut usize) {
        let pos = pass_with(ctx, Vec::new(), false, pressed).center();
        let button = |down| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: egui::Modifiers::NONE,
        };
        pass_with(ctx, vec![egui::Event::PointerMoved(pos)], app, pressed);
        pass_with(ctx, vec![button(true)], app, pressed);
        pass_with(ctx, vec![button(false)], app, pressed);
        pass_with(ctx, Vec::new(), false, pressed);
    }

    #[test]
    fn a_person_presses_and_an_app_asks() {
        let (ctx, mut pressed) = (Context::default(), 0);
        click(&ctx, false, &mut pressed);
        assert_eq!((pressed, asked(&ctx)), (1, None));
        click(&ctx, true, &mut pressed);
        assert_eq!((pressed, asked(&ctx).as_deref()), (1, Some("Publish")));
        // Refused, nothing happens.
        answer(&ctx, false);
        pass_with(&ctx, Vec::new(), false, &mut pressed);
        assert_eq!((pressed, asked(&ctx)), (1, None));
        // Allowed, the button acts once.
        click(&ctx, true, &mut pressed);
        answer(&ctx, true);
        for _ in 0..3 {
            pass_with(&ctx, Vec::new(), false, &mut pressed);
        }
        assert_eq!((pressed, asked(&ctx)), (2, None));
    }

    #[test]
    fn a_late_or_other_button_is_not_allowed() {
        let (ctx, mut pressed) = (Context::default(), 0);
        click(&ctx, true, &mut pressed);
        // While the question is open nothing sensitive acts, whoever presses it.
        click(&ctx, false, &mut pressed);
        assert_eq!(pressed, 0);
        answer(&ctx, true);
        assert!(!pass(&ctx, false, "Install"), "another button");
        for _ in 0..=ALLOWED {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        assert!(!pass(&ctx, false, "Publish"), "too late");
    }
}
