//! Componentes del sistema de diseño (DESIGN.md §7). Todos devuelven `Response`.

use crate::anim;
use crate::icons::{self, Icon};
use crate::theme::{self, c, r};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Destructive,
}

/// Id estable a partir de cualquier valor hashable.
pub fn idn(h: impl std::hash::Hash + std::fmt::Debug) -> Id {
    Id::NULL.with(h)
}

pub fn text_width(ui: &Ui, text: &str, font: &FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x
}

/// Anillo de foco (solo con navegación por teclado).
pub fn focus_ring(ui: &Ui, resp: &Response, radius: CornerRadius) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(2.0), radius, Stroke::new(2.0, c::ACCENT), StrokeKind::Outside);
    }
}

/// Botón con variante, icono opcional y alto (28 por defecto, 32 en modales, 22 pequeño).
pub fn button(ui: &mut Ui, kind: Kind, icon: Option<Icon>, label: &str, height: f32) -> Response {
    let font = if height <= 22.0 { theme::font_small() } else { theme::font_strong() };
    let pad = match kind {
        Kind::Primary | Kind::Destructive => 14.0,
        Kind::Secondary => 12.0,
        Kind::Ghost => 10.0,
    } * if height <= 22.0 { 0.7 } else { 1.0 };
    let icon_w = if icon.is_some() { 16.0 + if label.is_empty() { 0.0 } else { 6.0 } } else { 0.0 };
    let tw = if label.is_empty() { 0.0 } else { text_width(ui, label, &font) };
    let min_w = if matches!(kind, Kind::Primary | Kind::Destructive) && height > 22.0 { 88.0 } else { 0.0 };
    let w = (pad * 2.0 + icon_w + tw).max(min_w).max(if label.is_empty() { height } else { 0.0 });
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::click());
    let enabled = ui.is_enabled();
    let down = resp.is_pointer_button_down_on();
    let hov = resp.hovered() && enabled;
    let h = anim::toggle(ui.ctx(), resp.id.with("hover"), hov, anim::INSTANT);
    let d = anim::toggle(ui.ctx(), resp.id.with("down"), down, anim::INSTANT);
    // Reposo → hover → pulsado.
    let blend = |rest, over, press| anim::mix(anim::mix(rest, over, h), press, d);
    let (fill, stroke, fg) = match kind {
        Kind::Primary => (blend(c::ACCENT, c::ACCENT_H, c::ACCENT_P), Stroke::NONE, c::ON_ACCENT),
        Kind::Secondary => (
            blend(c::RAISED, c::OVERLAY, c::ACTIVE),
            Stroke::new(1.0, anim::mix(c::B_DEFAULT, c::B_STRONG, h.max(d))),
            c::TEXT,
        ),
        Kind::Ghost => (blend(Color32::TRANSPARENT, c::RAISED, c::ACTIVE), Stroke::NONE, anim::mix(c::TEXT2, c::TEXT, h)),
        Kind::Destructive => (
            blend(c::ERROR_SOLID, c::ERROR_SOLID_H, c::ERROR_SOLID_P),
            Stroke::NONE,
            c::WHITE,
        ),
    };
    let p = ui.painter();
    // Al pulsar, el botón se hunde 1 px.
    p.rect(rect.shrink(d), r::MD, fill, stroke, StrokeKind::Inside);
    let mut x = rect.center().x - (icon_w + tw) / 2.0;
    if let Some(ic) = icon {
        icons::paint(p, ic, Pos2::new(x + 8.0, rect.center().y), 16.0, fg);
        x += icon_w;
    }
    if !label.is_empty() {
        p.text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, label, font, fg);
    }
    focus_ring(ui, &resp, r::MD);
    if hov {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

const MENU_GAP: f32 = 2.0;

/// Raya entre grupos de opciones de un menú, sin abrir un hueco.
pub fn menu_separator(ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = MENU_GAP;
    ui.add(egui::Separator::default().spacing(5.0));
}

/// Opción de un menú contextual: ocupa todo el ancho del menú, con el texto alineado a la
/// izquierda y el hueco del icono reservado aunque no lo tenga.
pub fn menu_item(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    // Las filas de un menú van juntas; el espaciado general las separa demasiado.
    ui.spacing_mut().item_spacing.y = MENU_GAP;
    let font = theme::font_strong();
    let width = 10.0 + 22.0 + text_width(ui, label, &font) + 16.0;
    // `at_least`, no `exact`: el menú justifica sus filas y así llegan hasta el borde.
    let (rect, resp) = ui.allocate_at_least(Vec2::new(width, 28.0), Sense::click());
    let hov = resp.hovered() && ui.is_enabled();
    let h = anim::toggle(ui.ctx(), resp.id.with("hover"), hov, anim::INSTANT);
    let down = resp.is_pointer_button_down_on();
    let fill = if down { c::ACTIVE } else { c::RAISED.gamma_multiply(h) };
    let fg = anim::mix(c::TEXT2, c::TEXT, h);
    let p = ui.painter();
    p.rect_filled(rect, r::MD, fill);
    if let Some(icon) = icon {
        icons::paint(p, icon, Pos2::new(rect.min.x + 18.0, rect.center().y), 16.0, fg);
    }
    p.text(Pos2::new(rect.min.x + 32.0, rect.center().y), Align2::LEFT_CENTER, label, font, fg);
    focus_ring(ui, &resp, r::MD);
    if hov {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn primary(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    button(ui, Kind::Primary, icon, label, 28.0)
}
pub fn secondary(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    button(ui, Kind::Secondary, icon, label, 28.0)
}
pub fn ghost(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    button(ui, Kind::Ghost, icon, label, 28.0)
}
pub fn small(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    button(ui, Kind::Secondary, icon, label, 22.0)
}
/// Botón de solo icono (28×28 por defecto).
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    button(ui, Kind::Ghost, Some(icon), "", 28.0).on_hover_text(tip)
}

/// Texto de sección: MAYÚSCULAS pequeñas con tracking.
pub fn overline(ui: &mut Ui, text: &str) {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &text.to_uppercase(),
        0.0,
        egui::TextFormat { font_id: theme::font_overline(), color: c::TEXT2, extra_letter_spacing: 0.6, ..Default::default() },
    );
    ui.label(job);
}

/// Texto secundario pequeño.
pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text.into()).font(theme::font_small()).color(c::TEXT2));
}

/// Selector segmentado; devuelve `true` si cambió la selección. `mini` = alto 18 (SD/HD).
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: Id, value: &mut T, options: &[(T, &str, Option<Color32>)], mini: bool) -> bool {
    segmented_keys(ui, id, value, options, &[], mini)
}

/// Como `segmented`, con la tecla de cada opción junto a su texto (`keys`, en el mismo orden).
pub fn segmented_keys<T: PartialEq + Copy>(ui: &mut Ui, id: Id, value: &mut T, options: &[(T, &str, Option<Color32>)], keys: &[&str], mini: bool) -> bool {
    let h = if mini { 18.0 } else { 24.0 };
    let font = theme::font_mono_small();
    let pad = if mini { 7.0 } else { 10.0 };
    // Hueco de la tecla: separación y su recuadro.
    const KEY: f32 = 20.0;
    let widths: Vec<f32> = options.iter().enumerate().map(|(i, o)| text_width(ui, o.1, &font) + pad * 2.0 + if i < keys.len() { KEY } else { 0.0 }).collect();
    let total: f32 = widths.iter().sum::<f32>() + 2.0 * (options.len() as f32 - 1.0) + 4.0;
    let (outer, _) = ui.allocate_exact_size(Vec2::new(total, h + 4.0), Sense::hover());
    ui.painter().rect(outer, r::MD, c::PANEL, Stroke::new(1.0, c::B_SUBTLE), StrokeKind::Inside);
    let mut x = outer.min.x + 2.0;
    let mut changed = false;
    let sel_idx = options.iter().position(|o| o.0 == *value).unwrap_or(0);
    // El fondo activo se desliza hacia el segmento seleccionado.
    let mut targets = vec![];
    let mut xx = x;
    for w in &widths {
        targets.push(xx);
        xx += w + 2.0;
    }
    let anim_x = ui.ctx().animate_value_with_time(id.with("slide"), targets[sel_idx], 0.14);
    let seg_w = ui.ctx().animate_value_with_time(id.with("slidew"), widths[sel_idx], 0.14);
    let active = Rect::from_min_size(Pos2::new(anim_x, outer.min.y + 2.0), Vec2::new(seg_w, h));
    ui.painter().rect(active, r::SM, c::ACTIVE, Stroke::new(1.0, c::B_DEFAULT), StrokeKind::Inside);
    for (i, (val, label, color)) in options.iter().enumerate() {
        let rect = Rect::from_min_size(Pos2::new(x, outer.min.y + 2.0), Vec2::new(widths[i], h));
        let resp = ui.interact(rect, id.with(i), Sense::click());
        let selected = *val == *value;
        let h = anim::toggle(ui.ctx(), id.with(("hover", i)), resp.hovered() && !selected, anim::INSTANT);
        let s = anim::toggle(ui.ctx(), id.with(("sel", i)), selected, anim::BASE);
        let fg = anim::mix(anim::mix(c::TEXT2, c::TEXT, h), color.unwrap_or(c::TEXT), s);
        if h > 0.0 && !selected {
            ui.painter().rect_filled(rect, r::SM, c::RAISED.gamma_multiply(h));
        }
        if resp.hovered() && !selected {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        match keys.get(i) {
            Some(key) => {
                ui.painter().text(Pos2::new(rect.min.x + pad, rect.center().y), Align2::LEFT_CENTER, label, font.clone(), fg);
                let cap = Rect::from_center_size(Pos2::new(rect.max.x - pad - 5.0, rect.center().y), Vec2::splat(15.0));
                ui.painter().rect_stroke(cap, r::SM, Stroke::new(1.0, c::B_STRONG), StrokeKind::Inside);
                ui.painter().text(cap.center(), Align2::CENTER_CENTER, key, font.clone(), c::TEXT2);
            }
            None => {
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font.clone(), fg);
            }
        }
        focus_ring(ui, &resp, r::SM);
        if resp.clicked() && !selected {
            *value = *val;
            changed = true;
        }
        x += widths[i] + 2.0;
    }
    changed
}

/// Elección entre pocas opciones en un formulario: todo el ancho, partes iguales, icono y texto,
/// con el alto de un campo. Devuelve `true` si cambió.
pub fn choice<T: PartialEq + Copy>(ui: &mut Ui, id: Id, value: &mut T, options: &[(T, &str, Icon)]) -> bool {
    let (outer, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    ui.painter().rect(outer, r::MD, c::PANEL, Stroke::new(1.0, c::B_DEFAULT), StrokeKind::Inside);
    let inner = outer.shrink(3.0);
    let w = inner.width() / options.len() as f32;
    let segment = |i: f32| Rect::from_min_size(Pos2::new(inner.min.x + w * i, inner.min.y), Vec2::new(w, inner.height()));
    let selected_index = options.iter().position(|o| o.0 == *value).unwrap_or(0);
    // El fondo activo se desliza hacia la opción elegida.
    let slide = ui.ctx().animate_value_with_time(id.with("slide"), selected_index as f32, 0.16);
    ui.painter().rect(segment(slide), r::SM, c::ACTIVE, Stroke::new(1.0, c::B_STRONG), StrokeKind::Inside);
    let font = theme::font_strong();
    let mut changed = false;
    for (i, (val, label, icon)) in options.iter().enumerate() {
        let rect = segment(i as f32);
        let resp = ui.interact(rect, id.with(i), Sense::click());
        let selected = *val == *value;
        let hover = anim::toggle(ui.ctx(), id.with(("hover", i)), resp.hovered() && !selected, anim::INSTANT);
        let on = anim::toggle(ui.ctx(), id.with(("on", i)), selected, anim::BASE);
        if hover > 0.0 {
            ui.painter().rect_filled(rect, r::SM, c::RAISED.gamma_multiply(hover));
        }
        let fg = anim::mix(c::TEXT2, c::TEXT, on.max(hover));
        let x = rect.center().x - (16.0 + 8.0 + text_width(ui, label, &font)) / 2.0;
        icons::paint(ui.painter(), *icon, Pos2::new(x + 8.0, rect.center().y), 16.0, anim::mix(fg, c::ACCENT, on));
        ui.painter().text(Pos2::new(x + 24.0, rect.center().y), Align2::LEFT_CENTER, label, font.clone(), fg);
        focus_ring(ui, &resp, r::SM);
        if resp.hovered() && !selected {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() && !selected {
            *value = *val;
            changed = true;
        }
    }
    changed
}

/// Chip informativo: fondo = tinte del semántico, texto sólido.
pub fn chip(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = theme::font_mono_small();
    let w = text_width(ui, text, &font) + 12.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
    ui.painter().rect_filled(rect, r::SM, c::tint(color, 14));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, color);
    resp
}

/// Chip filtrable (pastilla). Devuelve la respuesta; el llamador alterna el estado.
pub fn filter_chip(ui: &mut Ui, text: &str, count: usize, on: bool) -> Response {
    let font = theme::font_small();
    let count_s = count.to_string();
    let w = text_width(ui, text, &font) + text_width(ui, &count_s, &theme::font_mono_small()) + 6.0 + 20.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    let t = anim::toggle(ui.ctx(), resp.id.with("on"), on, anim::FAST);
    let h = anim::toggle(ui.ctx(), resp.id.with("hover"), resp.hovered(), anim::INSTANT);
    let fill = anim::mix(c::RAISED.gamma_multiply(h), c::tint(c::ACCENT, 14), t);
    let stroke = anim::mix(anim::mix(c::B_DEFAULT, c::B_STRONG, h), c::ACCENT, t);
    let fg = anim::mix(c::TEXT2, c::TEXT, t.max(h));
    ui.painter().rect(rect, CornerRadius::same(12), fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    ui.painter().text(Pos2::new(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER, text, font.clone(), fg);
    let tw = text_width(ui, text, &font);
    ui.painter().text(Pos2::new(rect.min.x + 10.0 + tw + 6.0, rect.center().y), Align2::LEFT_CENTER, &count_s, theme::font_mono_small(), fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Live,
    Connecting,
    Error,
    Idle,
}

impl State {
    pub fn color(self) -> Color32 {
        match self {
            State::Live => c::LIVE,
            State::Connecting => c::CONNECTING,
            State::Error => c::ERROR,
            State::Idle => c::TEXT3,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            State::Live => "En vivo",
            State::Connecting => "Conectando…",
            State::Error => "Error",
            State::Idle => "Inactivo",
        }
    }
}

/// Indicador de estado de 8 px: forma + color (nunca solo color).
pub fn paint_state(ui: &Ui, center: Pos2, state: State, halo: bool) {
    let p = ui.painter();
    let col = state.color();
    if halo {
        p.circle_filled(center, 5.5, Color32::from_black_alpha(128));
    }
    match state {
        State::Live => {
            p.circle_filled(center, 4.0, col);
        }
        State::Connecting => {
            let t = ui.input(|i| i.time) as f32;
            let a = 0.4 + 0.6 * (0.5 + 0.5 * (t * std::f32::consts::TAU).sin());
            p.circle_filled(center, 4.0, c::tint(col, (a * 100.0) as u8));
            p.circle_stroke(center, 3.5, Stroke::new(1.5, col));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        State::Error => {
            p.add(egui::Shape::convex_polygon(
                vec![center + Vec2::new(0.0, -4.5), center + Vec2::new(4.5, 4.0), center + Vec2::new(-4.5, 4.0)],
                col,
                Stroke::NONE,
            ));
        }
        State::Idle => {
            p.circle_stroke(center, 3.5, Stroke::new(1.5, col));
        }
    }
}

/// Punto de estado como widget en línea.
pub fn state_dot(ui: &mut Ui, state: State) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    paint_state(ui, rect.center(), state, false);
    resp
}

/// Spinner de arco (270°) con color y grosor controlados.
pub fn spinner(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_spinner(ui, rect.center(), size, color);
}

pub fn paint_spinner(ui: &Ui, center: Pos2, size: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let start = t / 0.9 * std::f32::consts::TAU;
    let n = 24;
    let rad = size / 2.0 - 1.0;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = start + 1.5 * std::f32::consts::PI * i as f32 / n as f32;
            center + Vec2::new(rad * a.cos(), rad * a.sin())
        })
        .collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(if size < 16.0 { 1.5 } else { 2.0 }, color)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
}

/// Barra de progreso indeterminada (2 px).
pub fn indeterminate_bar(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, c::B_SUBTLE);
    let t = (ui.input(|i| i.time) as f32 / 1.4).fract();
    let e = t * t * (3.0 - 2.0 * t);
    let seg = rect.width() * 0.3;
    let x = rect.min.x - seg + e * (rect.width() + seg);
    let r_ = Rect::from_min_max(Pos2::new(x.max(rect.min.x), rect.min.y), Pos2::new((x + seg).min(rect.max.x), rect.max.y));
    if r_.width() > 0.0 {
        ui.painter().rect_filled(r_, 0.0, c::ACCENT);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
}

/// Tarjeta: fondo raised, borde sutil, radio 10, sin sombra. Hover sube el borde.
pub fn card<R>(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap());
    let h = anim::toggle(ui.ctx(), ui.next_auto_id().with("card"), hovered, anim::FAST);
    let stroke = if selected { c::ACCENT } else { anim::mix(c::B_SUBTLE, c::B_DEFAULT, h) };
    egui::Frame::new().fill(c::RAISED).stroke(Stroke::new(1.0, stroke)).corner_radius(r::LG).inner_margin(16).show(ui, add)
}

/// Input de texto de una línea con estilo del sistema (alto 28/32, icono opcional).
pub fn text_input(ui: &mut Ui, text: &mut String, hint: &str, icon: Option<Icon>, mono_font: bool, height: f32, error: bool, password: bool) -> Response {
    let id = ui.next_auto_id();
    let focused = ui.memory(|m| m.has_focus(id.with("te")));
    let hovered = ui.rect_contains_pointer(Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height)));
    let f = anim::toggle(ui.ctx(), id.with("focus"), focused, anim::FAST);
    let h = anim::toggle(ui.ctx(), id.with("hover"), hovered, anim::INSTANT);
    let idle = if error { c::ERROR } else { anim::mix(c::B_DEFAULT, c::B_STRONG, h) };
    let fill = anim::mix(c::RAISED, c::BASE, f);
    // El anillo de foco engorda de 1 a 2 px.
    let stroke = Stroke::new(1.0 + f, anim::mix(idle, if error { c::ERROR } else { c::ACCENT }, f));
    let frame = egui::Frame::new().fill(fill).stroke(stroke).corner_radius(r::MD).inner_margin(egui::Margin::symmetric(9, 0));
    let mut resp = None;
    frame.show(ui, |ui| {
        let w = ui.available_width();
        ui.set_width(w);
        ui.allocate_ui_with_layout(Vec2::new(w, height - 2.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(ic) = icon {
                let (rc, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                icons::paint(ui.painter(), ic, rc.center(), 16.0, c::TEXT2);
            }
            let font = if mono_font { theme::font_mono() } else { theme::font_body() };
            let te = egui::TextEdit::singleline(text)
                .id(id.with("te"))
                .hint_text(egui::RichText::new(hint).color(c::TEXT3))
                .font(font)
                .align(egui::Align2::LEFT_CENTER)
                .frame(egui::Frame::NONE)
                .password(password)
                .desired_width(f32::INFINITY);
            resp = Some(ui.add(te));
        });
    });
    resp.unwrap()
}

/// Etiqueta de un campo de formulario.
pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::font_small()).color(c::TEXT2));
    ui.add_space(-4.0);
}

/// Mensaje de error de validación.
pub fn field_error(ui: &mut Ui, text: &str) {
    let a = anim::appear(ui.ctx(), ui.next_auto_id().with("error"), anim::BASE);
    ui.label(egui::RichText::new(text).font(theme::font_small()).color(c::ERROR.gamma_multiply(a)));
}

/// Tecla (keycap) para hojas de atajos.
pub fn keycap(ui: &mut Ui, text: &str) {
    let font = theme::font_mono_small();
    let w = text_width(ui, text, &font) + 10.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
    ui.painter().rect(rect, r::SM, c::ACTIVE, Stroke::new(1.0, c::B_STRONG), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, c::TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_items_fill_the_menu_whatever_their_text() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut widths = vec![];
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(320.0);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                widths = vec![menu_item(ui, None, "Abrir").rect.width(), menu_item(ui, Some(Icon::Pen), "Actualizar con la rejilla actual").rect.width()];
            });
        });
        // Aquí no hay quien pinte: las texturas de las fuentes se descartan a propósito.
        out.textures_delta.clear();
        assert_eq!(widths[0], widths[1], "{widths:?}");
    }
}
