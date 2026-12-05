//! Movimiento (DESIGN.md §8.1). egui solo repinta mientras una transición está en curso,
//! así que en reposo no cuesta nada.

use eframe::egui::{self, emath::easing, Color32, Id, Rect, Vec2};

pub const INSTANT: f32 = 0.08;
pub const FAST: f32 = 0.12;
pub const BASE: f32 = 0.16;
pub const SLOW: f32 = 0.2;

/// Transición binaria 0↔1 (hover, selección) con salida suave.
pub fn toggle(ctx: &egui::Context, id: Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time_and_easing(id, on, secs, easing::cubic_out)
}

/// Entrada 0→1 de algo que acaba de aparecer; vuelve a empezar si dejó de dibujarse.
pub fn appear(ctx: &egui::Context, id: Id, secs: f32) -> f32 {
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let start = ctx
        .data(|d| d.get_temp::<(f64, u64)>(id))
        .filter(|(_, last)| frame.saturating_sub(*last) <= 1)
        .map_or(now, |(start, _)| start);
    ctx.data_mut(|d| d.insert_temp(id, (start, frame)));
    let t = ((now - start) as f32 / secs).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    easing::cubic_out(t)
}

/// Mezcla de colores según `t`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// Rectángulo que se desliza hacia su destino (`secs` = 0 lo coloca al instante, p. ej. al arrastrar).
pub fn rect(ctx: &egui::Context, id: Id, to: Rect, secs: f32) -> Rect {
    let v = |k: &str, x: f32| ctx.animate_value_with_time(id.with(k), x, secs);
    let min = egui::pos2(v("x", to.min.x), v("y", to.min.y));
    Rect::from_min_size(min, Vec2::new(v("w", to.width()), v("h", to.height())))
}

/// Como `rect`, pero lo que no se dibujó en el fotograma anterior sale desde `from` y no desde
/// donde se quedó la última vez que se vio.
pub fn rect_from(ctx: &egui::Context, id: Id, from: Rect, to: Rect, secs: f32) -> Rect {
    let frame = ctx.cumulative_frame_nr();
    let seen = ctx.data(|d| d.get_temp::<u64>(id)).is_some_and(|last| frame.saturating_sub(last) <= 1);
    ctx.data_mut(|d| d.insert_temp(id, frame));
    if !seen {
        rect(ctx, id, from, 0.0);
    }
    rect(ctx, id, to, secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_that_reappears_starts_from_where_it_is_told() {
        let ctx = egui::Context::default();
        let at = |x: f32| Rect::from_min_size(egui::pos2(x, 0.0), Vec2::splat(10.0));
        let frame = |time: f64, draw: Option<(f32, f32)>| {
            let mut x = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| x = draw.map(|(from, to)| rect_from(ui.ctx(), Id::new("r"), at(from), at(to), 0.2).min.x));
            out.textures_delta.clear();
            x
        };
        assert!(frame(1.0, Some((0.0, 100.0))).unwrap() < 50.0);
        assert_eq!(frame(2.0, Some((0.0, 100.0))), Some(100.0));
        frame(3.0, None);
        frame(3.1, None);
        // No vuelve desde 100: sale desde el nuevo origen.
        assert!(frame(4.0, Some((500.0, 600.0))).unwrap() >= 500.0);
    }

    #[test]
    fn appear_runs_once_and_restarts_after_hiding() {
        let ctx = egui::Context::default();
        let frame = |time: f64, draw: bool| {
            let mut t = None;
            let input = egui::RawInput { time: Some(time), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| t = draw.then(|| appear(ui.ctx(), Id::new("a"), 0.2)));
            out.textures_delta.clear();
            t
        };
        assert_eq!(frame(1.0, true), Some(0.0));
        assert_eq!(frame(1.5, true), Some(1.0));
        frame(1.6, false);
        frame(1.7, false);
        assert_eq!(frame(1.8, true), Some(0.0));
    }
}
