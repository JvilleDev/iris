//! Visor de video reutilizable (pantalla completa y grabaciones): zoom y desplazamiento,
//! minimapa, recuadros de detección de personas y su barra flotante.

use crate::anim;
use crate::detect::{Detection, PersonDetector};
use crate::icons::Icon;
use crate::live::{dashed_rect, place_video};
use crate::model::FitMode;
use crate::stream::Frame;
use crate::theme::{self, c, r};
use crate::widgets::{self, idn};
use eframe::egui::{self, Align2, Color32, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::time::Duration;
use uuid::Uuid;

/// La barra flotante se esconde este rato después del último movimiento del puntero.
const IDLE: Duration = Duration::from_millis(2500);

pub struct Viewer {
    pub scale: f32,
    pub offset: Vec2,
    pub show_detections: bool,
    detector: Option<PersonDetector>,
}

impl Default for Viewer {
    fn default() -> Self {
        Self { scale: 1.0, offset: Vec2::ZERO, show_detections: true, detector: None }
    }
}

/// Lo que se va a pintar en el visor.
pub struct Scene<'a> {
    pub id: egui::Id,
    pub tex: &'a egui::TextureHandle,
    /// Proporción real (ancho/alto) de la imagen.
    pub aspect: f32,
    pub fit: FitMode,
    /// Radio de las esquinas de la imagen sin ampliar.
    pub radius: u8,
    /// Margen inferior del minimapa; `None` lo oculta.
    pub minimap: Option<f32>,
}

impl Viewer {
    /// Entrega un frame al detector, que se crea con el primero que traiga JPEG.
    pub fn feed(&mut self, frame: &Frame, fit: FitMode, ctx: &egui::Context) {
        if let Some(jpeg) = &frame.jpeg {
            self.detector.get_or_insert_with(|| PersonDetector::spawn(ctx.clone())).submit(Uuid::nil(), jpeg, fit.analysis_aspect());
        }
    }

    /// Cambió el contenido (otra cámara, un salto): los recuadros anteriores no valen.
    pub fn forget_detections(&mut self) {
        self.detector = None;
    }

    pub fn reset_zoom(&mut self) {
        self.scale = 1.0;
        self.offset = Vec2::ZERO;
    }

    fn detections(&self) -> Vec<Detection> {
        self.detector.as_ref().filter(|_| self.show_detections).map(|d| d.detections(Uuid::nil())).unwrap_or_default()
    }

    /// `0`, `+`, `−` y `D`; con zoom, las flechas desplazan (y quien llama ya no las ve).
    /// Devuelve la tecla usada y lo que hizo, para avisarlo.
    pub fn keys(&mut self, ctx: &egui::Context) -> Option<(&'static str, String)> {
        let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let zoom = |scale: f32| format!("Zoom {scale:.1}×");
        let mut done = None;
        if k(Key::Num0) {
            self.reset_zoom();
            done = Some(("0", "Zoom restablecido".to_string()));
        }
        if k(Key::Equals) || k(Key::Plus) {
            self.scale = next_zoom(self.scale, true);
            done = Some(("+", zoom(self.scale)));
        }
        if k(Key::Minus) {
            self.scale = next_zoom(self.scale, false);
            done = Some(("−", zoom(self.scale)));
        }
        if k(Key::D) {
            self.show_detections = !self.show_detections;
            done = Some(("D", if self.show_detections { "Recuadros de personas visibles" } else { "Recuadros de personas ocultos" }.to_string()));
        }
        if self.scale > 1.0 {
            // Con Shift el paso es mayor.
            let (step, shift) = if ctx.input(|i| i.modifiers.shift) { (256.0, Modifiers::SHIFT) } else { (64.0, Modifiers::NONE) };
            for (key, dir) in [(Key::ArrowLeft, Vec2::X), (Key::ArrowRight, -Vec2::X), (Key::ArrowUp, Vec2::Y), (Key::ArrowDown, -Vec2::Y)] {
                if ctx.input_mut(|i| i.consume_key(shift, key)) {
                    self.offset += dir * step;
                }
            }
        }
        done
    }

    /// Pinta la imagen en `area` con el zoom actual, los recuadros y, con zoom, el minimapa.
    /// `resp` es la respuesta (clic y arrastre) de esa área.
    pub fn show(&mut self, ui: &mut egui::Ui, area: Rect, resp: &egui::Response, scene: Scene) {
        let ctx = &ui.ctx().clone();
        let painter = ui.painter_at(area);
        let (fit, uv) = place_video(area, scene.aspect, scene.fit);

        // Zoom anclado al cursor (pellizco / Cmd+rueda); Alt+rueda continuo; rueda desplaza con zoom.
        let (zoom_delta, scroll, alt, pointer) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.modifiers.alt, i.pointer.hover_pos()));
        if resp.hovered() {
            let k = if zoom_delta != 1.0 { Some(zoom_delta) } else if alt && scroll.y != 0.0 { Some(1.0 + scroll.y * 0.01) } else { None };
            if let Some(k) = k {
                let new = (self.scale * k).clamp(1.0, 6.0);
                let real = new / self.scale;
                if let Some(cur) = pointer {
                    // El punto bajo el cursor permanece fijo.
                    self.offset = self.offset * real + (cur - area.center()) * (1.0 - real);
                }
                self.scale = new;
            } else if self.scale > 1.0 {
                self.offset += scroll;
            }
        }
        if resp.dragged() && self.scale > 1.0 {
            self.offset += resp.drag_delta();
        }
        self.offset = clamp_offset(self.offset, self.scale, fit.size(), area.size());
        // El zoom se desliza; con el gesto en curso (arrastre, rueda, pellizco) sigue al dedo sin retraso.
        let gesture = zoom_delta != 1.0 || scroll != Vec2::ZERO || ctx.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging());
        let img = Rect::from_center_size(fit.center() + self.offset, fit.size() * self.scale);
        let img = anim::rect(ctx, scene.id, img, if gesture { 0.0 } else { anim::BASE });
        let radius = if self.scale > 1.0 { 0 } else { scene.radius };
        painter.add(egui::epaint::RectShape::filled(img, radius, Color32::WHITE).with_texture(scene.tex.id(), uv));

        // Cajas de detección (magenta, esquineros reforzados), en coordenadas de la imagen completa.
        let at = |x: f32, y: f32| Pos2::new(img.min.x + (x - uv.min.x) / uv.width() * img.width(), img.min.y + (y - uv.min.y) / uv.height() * img.height());
        for d in &self.detections() {
            paint_detection(&painter, area, Rect::from_min_max(at(d.rect.x, d.rect.y), at(d.rect.x + d.rect.w, d.rect.y + d.rect.h)), d.confidence, true);
        }

        let Some(bottom) = scene.minimap.filter(|_| self.scale > 1.0) else { return };
        // Minimapa abajo a la izquierda; clic o arrastre centra la vista.
        let mw = 200.0;
        let mh = mw * fit.height() / fit.width();
        let map = Rect::from_min_size(Pos2::new(area.min.x + 20.0, area.max.y - bottom - mh), Vec2::new(mw, mh));
        let fade = anim::appear(ctx, idn("minimap-in"), anim::BASE);
        painter.rect_filled(map.expand(2.0), r::SM, c::PLATE_S.gamma_multiply(fade));
        painter.image(scene.tex.id(), map, uv, Color32::WHITE.gamma_multiply(fade));
        let (sw, sh) = (fit.width() * self.scale, fit.height() * self.scale);
        let vw = (area.width() / sw).min(1.0);
        let vh = (area.height() / sh).min(1.0);
        let vx = (0.5 - self.offset.x / sw - vw / 2.0).clamp(0.0, 1.0 - vw);
        let vy = (0.5 - self.offset.y / sh - vh / 2.0).clamp(0.0, 1.0 - vh);
        let view = Rect::from_min_size(Pos2::new(map.min.x + vx * mw, map.min.y + vy * mh), Vec2::new(vw * mw, vh * mh));
        painter.rect_filled(view, r::XS, Color32::from_white_alpha(38));
        painter.rect_stroke(view, r::XS, Stroke::new(1.5, c::ACCENT), StrokeKind::Inside);
        painter.rect_stroke(map, r::SM, Stroke::new(1.0, Color32::from_white_alpha(100)), StrokeKind::Outside);
        let mr = ui.interact(map, idn("minimap"), Sense::click_and_drag());
        if let (true, Some(pos)) = (mr.clicked() || mr.dragged(), mr.interact_pointer_pos()) {
            let nx = ((pos.x - map.min.x) / mw).clamp(0.0, 1.0);
            let ny = ((pos.y - map.min.y) / mh).clamp(0.0, 1.0);
            self.offset = Vec2::new((0.5 - nx) * sw, (0.5 - ny) * sh);
        }
    }

    /// Controles del visor para una barra: conmutador de recuadros (con el número de personas) y zoom.
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if self.detector.is_some() && cfg!(any(target_os = "macos", target_os = "windows")) {
            let count = self.detections().len();
            let (icon, text) = match (self.show_detections, count) {
                (false, _) => (Icon::PersonOff, "Detección oculta".to_string()),
                (true, 1) => (Icon::Person, "1 persona".into()),
                (true, n) => (Icon::Person, format!("{n} personas")),
            };
            let resp = widgets::ghost(ui, Some(icon), &text).on_hover_text("Mostrar u ocultar los recuadros  (D)");
            if count > 0 {
                ui.painter().rect_stroke(resp.rect, r::MD, Stroke::new(1.0, c::DETECT), StrokeKind::Inside);
            }
            if resp.clicked() {
                self.show_detections = !self.show_detections;
            }
            bar_separator(ui);
        }
        if widgets::icon_button(ui, Icon::Minus, "Alejar  (−)").clicked() {
            self.scale = next_zoom(self.scale, false);
        }
        let zoom = RichText::new(format!("{:.1}×", self.scale)).font(theme::font_mono()).color(if self.scale > 1.0 { c::ACCENT } else { c::TEXT });
        if ui.add_sized([44.0, 28.0], egui::Label::new(zoom).selectable(false).sense(Sense::click())).on_hover_text("Restablecer zoom  (0)").clicked() {
            self.reset_zoom();
        }
        if widgets::icon_button(ui, Icon::Plus, "Acercar  (+)").clicked() {
            self.scale = next_zoom(self.scale, true);
        }
    }
}

/// Opacidad de la barra flotante `id`: visible mientras se mueve el puntero, está encima de ella o
/// `pinned`; si no, se desvanece.
pub fn bar_alpha(ctx: &egui::Context, id: egui::Id, since_move: Duration, pinned: bool) -> f32 {
    let over = ctx.data(|d| d.get_temp::<Rect>(id)).zip(ctx.input(|i| i.pointer.hover_pos())).is_some_and(|(r, p)| r.contains(p));
    let alpha = ctx.animate_bool_with_time(id.with("alpha"), since_move < IDLE || over || pinned, 0.2);
    if alpha > 0.0 && alpha < 1.0 || since_move < IDLE + Duration::from_millis(100) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    alpha
}

/// Barra flotante sobre el video, centrada con su borde inferior en `bottom`.
pub fn floating_bar(ctx: &egui::Context, id: egui::Id, bottom: Pos2, order: egui::Order, alpha: f32, content: impl FnOnce(&mut egui::Ui)) {
    if alpha <= 0.01 {
        return;
    }
    let bar = egui::Area::new(id.with("area")).pivot(Align2::CENTER_BOTTOM).fixed_pos(bottom).order(order).show(ctx, |ui| {
        ui.set_opacity(alpha);
        let frame = egui::Frame::new().fill(c::PLATE_S).stroke(Stroke::new(1.0, Color32::from_white_alpha(24))).corner_radius(r::LG).inner_margin(egui::Margin::same(8));
        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                content(ui);
            });
        });
    });
    ctx.data_mut(|d| d.insert_temp(id, bar.response.rect));
}

pub fn bar_separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 28.0), Sense::hover());
    ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::new(1.0, 18.0)), 0.0, Color32::from_white_alpha(36));
}

/// `labelled`: con el porcentaje encima; en celdas pequeñas solo cabe el recuadro.
pub fn paint_detection(painter: &egui::Painter, area: Rect, rc: Rect, confidence: f32, labelled: bool) {
    let weak = confidence < 0.5;
    painter.rect_filled(rc, r::SM, c::tint(c::DETECT, 8));
    if weak {
        dashed_rect(painter, rc, Stroke::new(2.0, c::DETECT));
    } else {
        painter.rect_stroke(rc, r::SM, Stroke::new(2.0, c::DETECT), StrokeKind::Inside);
    }
    let s = Stroke::new(3.0, c::DETECT);
    for (cx, cy, dx, dy) in [(rc.min.x, rc.min.y, 1.0, 1.0), (rc.max.x, rc.min.y, -1.0, 1.0), (rc.min.x, rc.max.y, 1.0, -1.0), (rc.max.x, rc.max.y, -1.0, -1.0)] {
        painter.line_segment([Pos2::new(cx, cy), Pos2::new(cx + 10.0 * dx, cy)], s);
        painter.line_segment([Pos2::new(cx, cy), Pos2::new(cx, cy + 10.0 * dy)], s);
    }
    if !labelled {
        return;
    }
    let label = format!("persona {}%", (confidence * 100.0) as u32);
    let g = painter.layout_no_wrap(label, theme::font_mono_small(), if weak { c::DETECT } else { Color32::from_rgb(0x1A, 0x06, 0x16) });
    let lr = Rect::from_min_size(Pos2::new(rc.min.x, (rc.min.y - 20.0).max(area.min.y)), Vec2::new(g.size().x + 12.0, 19.0));
    painter.rect_filled(lr, r::SM, if weak { c::tint(c::DETECT, 22) } else { c::DETECT });
    painter.galley(Pos2::new(lr.min.x + 6.0, lr.center().y - g.size().y / 2.0), g, c::DETECT);
}

/// Limita el desplazamiento para que el video ampliado no deje huecos respecto al contenedor.
pub fn clamp_offset(offset: Vec2, scale: f32, video: Vec2, container: Vec2) -> Vec2 {
    if scale <= 1.0 {
        return Vec2::ZERO;
    }
    let max_x = ((video.x * scale - container.x) / 2.0).max(0.0);
    let max_y = ((video.y * scale - container.y) / 2.0).max(0.0);
    Vec2::new(offset.x.clamp(-max_x, max_x), offset.y.clamp(-max_y, max_y))
}

/// Pasos de zoom: 1, 1.5, 2, 3, 4, 6.
pub fn next_zoom(cur: f32, up: bool) -> f32 {
    const STEPS: [f32; 6] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0];
    if up {
        STEPS.iter().copied().find(|s| *s > cur + 0.01).unwrap_or(6.0)
    } else {
        STEPS.iter().rev().copied().find(|s| *s < cur - 0.01).unwrap_or(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fit_rect;

    #[test]
    fn fit_and_clamp() {
        let outer = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0));
        let r = fit_rect(outer, 16.0 / 9.0);
        assert!((r.height() - 500.0).abs() < 0.01 && (r.width() - 888.89).abs() < 0.1);
        assert_eq!(clamp_offset(Vec2::new(99.0, 99.0), 1.0, r.size(), outer.size()), Vec2::ZERO);
        let c = clamp_offset(Vec2::new(9999.0, -9999.0), 2.0, r.size(), outer.size());
        assert!((c.x - (888.89f32 * 2.0 - 1000.0) / 2.0).abs() < 0.1 && c.y == -250.0);
    }

    #[test]
    fn zoom_steps() {
        assert_eq!(next_zoom(1.0, true), 1.5);
        assert_eq!(next_zoom(2.5, true), 3.0);
        assert_eq!(next_zoom(2.5, false), 2.0);
        assert_eq!(next_zoom(1.0, false), 1.0);
        assert_eq!(next_zoom(6.0, true), 6.0);
    }
}
