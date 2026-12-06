use crate::anim;
use crate::app::{App, ToastKind};
use crate::icons::{self, Icon};
use crate::model::*;
use crate::stream::{Mode, Status};
use crate::theme::{self, c, r};
use crate::viewer;
use crate::widgets::{self, idn, State};
use eframe::egui::{self, Align2, Color32, DragAndDrop, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2};
use std::time::Duration;
use uuid::Uuid;

/// Mayor rectángulo con la proporción `aspect` (w/h) centrado dentro de `outer`.
pub fn fit_rect(outer: Rect, aspect: f32) -> Rect {
    let (mut w, mut h) = (outer.width(), outer.width() / aspect);
    if h > outer.height() {
        h = outer.height();
        w = h * aspect;
    }
    Rect::from_center_size(outer.center(), Vec2::new(w, h))
}

/// Rectángulo donde se pinta el video en su celda y la parte de la imagen (UV) que se usa.
pub fn place_video(cell: Rect, aspect: f32, fit: FitMode) -> (Rect, Rect) {
    let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    match fit {
        FitMode::Contain => (fit_rect(cell, aspect), full),
        FitMode::Stretch => (cell, full),
        FitMode::Cover => {
            let ratio = cell.aspect_ratio() / aspect;
            let used = Vec2::new(ratio.min(1.0), (1.0 / ratio).min(1.0));
            (cell, Rect::from_center_size(full.center(), used))
        }
    }
}

/// Rectángulos de las celdas (16:9, sin scroll, centrados) para la disposición dada.
pub fn slot_rects(area: Rect, kind: LayoutKind, size: usize, gap: f32) -> Vec<Rect> {
    let n = match kind {
        LayoutKind::Square => size.max(1),
        LayoutKind::OnePlusFive => 3,
    } as f32;
    let cw = ((area.width() - gap * (n - 1.0)) / n).min(((area.height() - gap * (n - 1.0)) / n) * 16.0 / 9.0).max(40.0);
    let ch = cw * 9.0 / 16.0;
    let (tw, th) = (cw * n + gap * (n - 1.0), ch * n + gap * (n - 1.0));
    let o = Pos2::new(area.center().x - tw / 2.0, area.center().y - th / 2.0);
    let cell = |col: f32, row: f32, cs: f32, rs: f32| {
        Rect::from_min_size(Pos2::new(o.x + col * (cw + gap), o.y + row * (ch + gap)), Vec2::new(cw * cs + gap * (cs - 1.0), ch * rs + gap * (rs - 1.0)))
    };
    match kind {
        LayoutKind::Square => (0..size * size).map(|i| cell((i % size) as f32, (i / size) as f32, 1.0, 1.0)).collect(),
        LayoutKind::OnePlusFive => vec![cell(0.0, 0.0, 2.0, 2.0), cell(2.0, 0.0, 1.0, 1.0), cell(2.0, 1.0, 1.0, 1.0), cell(0.0, 2.0, 1.0, 1.0), cell(1.0, 2.0, 1.0, 1.0), cell(2.0, 2.0, 1.0, 1.0)],
    }
}

pub fn truncated(p: &egui::Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat::simple(font, color));
    job.wrap.max_width = max_w.max(8.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    p.layout_job(job)
}

pub fn dashed_rect(p: &egui::Painter, rect: Rect, stroke: Stroke) {
    let pts = vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
    p.extend(Shape::dashed_line(&pts, stroke, 6.0, 4.0));
}

impl App {
    pub fn live_ui(&mut self, ui: &mut egui::Ui, width: f32, kiosk: bool) {
        if self.fullscreen.is_some() {
            self.fullscreen_ui(ui);
            return;
        }
        // La lista de canales no se pliega; solo el modo kiosco la oculta (Esc sale).
        if !kiosk {
            let w = if width >= 1280.0 { 280.0 } else { 240.0 };
            egui::Panel::left("channels")
                .resizable(true)
                .default_size(w)
                .size_range(240.0..=380.0)
                .frame(egui::Frame::new().fill(c::PANEL).inner_margin(egui::Margin::same(12)))
                .show(ui, |ui| {
                    let rc = ui.max_rect();
                    ui.painter().vline(rc.right() + 12.0, rc.y_range(), Stroke::new(1.0, c::B_SUBTLE));
                    self.sidebar_ui(ui);
                });
        }
        let margin = if kiosk { 0 } else if self.store.layout.size >= 4 || self.store.layout.kind == LayoutKind::OnePlusFive { 8 } else { 16 };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(c::BASE).inner_margin(egui::Margin::same(margin))).show(ui, |ui| {
            let no_channels = self.store.all_channels().is_empty();
            if no_channels {
                self.empty_state(ui);
                return;
            }
            if !kiosk {
                self.grid_bar(ui);
                ui.add_space(4.0);
            }
            self.grid_ui(ui, kiosk);
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        let scanning = !self.scanning_hosts.is_empty();
        let has_hosts = !self.store.hosts.is_empty();
        let rc = ui.max_rect();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(rc.center(), Vec2::new(420.0, 220.0))).layout(egui::Layout::top_down(egui::Align::Center)));
        let ui = &mut child;
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
        icons::paint(ui.painter(), Icon::Camera, ir.center(), 48.0, c::TEXT3);
        ui.add_space(8.0);
        let title = if scanning { "Detectando canales…" } else if has_hosts { "Este host no tiene canales" } else { "Aún no hay cámaras conectadas" };
        ui.label(RichText::new(title).font(theme::font_display()).color(c::TEXT));
        if scanning {
            widgets::spinner(ui, 24.0, c::CONNECTING);
        } else {
            ui.label(RichText::new(if has_hosts { "Edita el host o vuelve a detectar sus canales." } else { "Añade un NVR o una cámara IP, o busca en tu red local." }).font(theme::font_body()).color(c::TEXT2));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(if has_hosts { 100.0 } else { 80.0 });
                if has_hosts {
                    if widgets::primary(ui, None, "Ir a Dispositivos").clicked() {
                        self.tab = crate::app::Tab::Devices;
                    }
                } else {
                    if widgets::primary(ui, Some(Icon::Plus), "Añadir host").clicked() {
                        self.open_host_form(None, false);
                    }
                    if widgets::secondary(ui, Some(Icon::Wifi), "Escanear red").clicked() {
                        self.start_discovery();
                    }
                }
            });
        }
    }

    fn grid_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            // Con la ventana estrecha, «Vaciar» y «Pantalla completa» se quedan en icono para no solaparse.
            let tight = ui.available_width() < 1040.0;
            widgets::overline(ui, "Rejilla");
            let mut kind = self.store.layout.kind;
            let mut size = self.store.layout.size;
            let mut choice = match (kind, size) {
                (LayoutKind::OnePlusFive, _) => 5u8,
                (_, n) => n as u8,
            };
            let opts: [(u8, &str, Option<Color32>); 4] = [(2, "2×2", None), (3, "3×3", None), (4, "4×4", None), (5, "1+5", None)];
            if widgets::segmented_keys(ui, idn("grid-seg"), &mut choice, &opts, &["1", "2", "3", "4"], false) {
                if choice == 5 {
                    kind = LayoutKind::OnePlusFive;
                } else {
                    kind = LayoutKind::Square;
                    size = choice as usize;
                }
                self.apply_layout(kind, size);
            }
            let used = self.store.layout.slots.iter().flatten().count();
            let here = self.store.layout.page_slots().iter().flatten().count();
            ui.add_space(8.0);
            self.pager(ui);
            ui.add_space(8.0);
            let wide = ui.available_width() >= 700.0;
            if wide {
                ui.label(RichText::new(format!("{here} / {} ocupadas", self.store.layout.per_page())).font(theme::font_small()).color(c::TEXT2));
                ui.add_space(8.0);
                widgets::overline(ui, "Imagen");
            }
            let mut fit = self.store.layout.fit;
            let fits = [FitMode::Contain, FitMode::Cover, FitMode::Stretch].map(|f| (f, f.label(), None));
            if widgets::segmented(ui, idn("fit-seg"), &mut fit, &fits, false) {
                self.store.set_fit(fit);
            }
            // Una sola tecla recorre las tres opciones.
            widgets::keycap(ui, "A");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // De derecha a izquierda: cada tecla se añade antes que su botón.
                widgets::keycap(ui, "K");
                if widgets::secondary(ui, Some(Icon::Kiosk), if tight { "" } else { "Pantalla completa" }).on_hover_text("Pantalla completa (K)").clicked() {
                    self.kiosk = true;
                    self.toast(ToastKind::Info, "Pantalla completa · Esc para salir", false);
                }
                // El detector está disponible en macOS y Windows.
                if used > 0 && cfg!(any(target_os = "macos", target_os = "windows")) {
                    let (icon, tip) = if self.grid_detections { (Icon::Person, "Detección de personas activada  (D)") } else { (Icon::PersonOff, "Detección de personas desactivada  (D)") };
                    ui.add_space(4.0);
                    widgets::keycap(ui, "D");
                    if widgets::icon_button(ui, icon, tip).clicked() {
                        self.grid_detections = !self.grid_detections;
                    }
                }
                if used > 0 {
                    let resp = widgets::ghost(ui, Some(Icon::Reset), if tight { "" } else { "Vaciar" });
                    let resp = if tight { resp.on_hover_text("Vaciar") } else { resp };
                    egui::Popup::from_toggle_button_response(&resp).show(|ui| {
                        ui.set_min_width(260.0);
                        let many = self.store.layout.pages() > 1;
                        let question = if many { "¿Qué quieres quitar de la rejilla?".to_string() } else { format!("¿Quitar las {used} cámaras de la rejilla?") };
                        ui.label(RichText::new(question).font(theme::font_body()).color(c::TEXT));
                        ui.horizontal(|ui| {
                            if many && here > 0 && widgets::button(ui, widgets::Kind::Destructive, None, "Esta página", 28.0).clicked() {
                                self.store.clear_page();
                                ui.close();
                            }
                            if widgets::button(ui, widgets::Kind::Destructive, None, if many { "Todas" } else { "Vaciar" }, 28.0).clicked() {
                                self.store.clear_grid();
                                self.selected_slot = None;
                                ui.close();
                            }
                            if widgets::ghost(ui, None, "Cancelar").clicked() {
                                ui.close();
                            }
                        });
                    });
                }
            });
        });
    }

    /// Selector de página: anterior, «n / total», siguiente y página nueva.
    fn pager(&mut self, ui: &mut egui::Ui) {
        let (page, pages) = (self.store.layout.page, self.store.layout.pages());
        if pages > 1 {
            if widgets::icon_button(ui, Icon::CaretLeft, "Página anterior  (Cmd+←)").clicked() {
                self.step_page(false);
            }
            ui.label(RichText::new(format!("{} / {pages}", page + 1)).font(theme::font_mono()).color(c::TEXT));
            if widgets::icon_button(ui, Icon::CaretRight, "Página siguiente  (Cmd+→)").clicked() {
                self.step_page(true);
            }
        }
        if widgets::icon_button(ui, Icon::Plus, "Página nueva").clicked() {
            if self.store.layout.slots.iter().all(|s| s.is_none()) {
                self.toast(ToastKind::Info, "Añade cámaras a esta página antes de crear otra", false);
            } else {
                self.store.add_page();
                self.selected_slot = None;
            }
        }
    }

    fn sidebar_ui(&mut self, ui: &mut egui::Ui) {
        self.views_section(ui);
        widgets::overline(ui, "Canales");
        let focus = std::mem::take(&mut self.focus_search);
        let resp = ui.scope(|ui| {
            ui.set_width(ui.available_width());
            widgets::text_input(ui, &mut self.search, "Buscar canal o host", Some(Icon::Search), false, 32.0, false, false)
        });
        if focus {
            resp.inner.request_focus();
        }
        ui.add_space(4.0);

        let q = self.search.trim().to_lowercase();
        let all = self.store.all_channels();
        let hosts = self.store.hosts.clone();
        let in_grid: Vec<Uuid> = self.store.layout.slots.iter().flatten().copied().collect();
        let mut place: Option<Uuid> = None;
        let mut place_host: Option<Uuid> = None;
        let mut open_fs: Option<Uuid> = None;
        let mut edit_host: Option<Uuid> = None;
        let mut rescan: Option<Uuid> = None;
        let mut rename: Option<(Uuid, Uuid, String)> = None;
        let mut shown = 0usize;

        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 28.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // Los hosts sin canales (detectándose, o sin conexión) también salen: si no,
            // uno recién añadido parece que no se guardó.
            for host in &hosts {
                let empty = host.channels.is_empty();
                let matches_host = q.is_empty() || host.name.to_lowercase().contains(&q) || host.address().to_lowercase().contains(&q);
                let chans: Vec<&Channel> = host
                    .channels
                    .iter()
                    .filter(|ch| matches_host || ch.name.to_lowercase().contains(&q) || format!("{}", ch.channel_number) == q || format!("ch {:02}", ch.channel_number).contains(&q))
                    .collect();
                if chans.is_empty() && !(empty && matches_host) {
                    continue;
                }
                shown += usize::from(empty);
                let collapsed = self.collapsed.contains(&host.id) && q.is_empty();
                // Cabecera de grupo.
                let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
                let h = anim::toggle(ui.ctx(), hresp.id.with("hover"), hresp.hovered(), anim::INSTANT);
                if h > 0.0 {
                    ui.painter().rect_filled(hr, r::MD, c::RAISED.gamma_multiply(h));
                }
                let t = anim::toggle(ui.ctx(), idn(("caret", host.id)), !collapsed, anim::FAST);
                let caret = Pos2::new(hr.min.x + 14.0, hr.min.y + 14.0);
                // Solo el icono pliega; se registra después de la cabecera para quedarse con el clic.
                let cresp = ui.interact(Rect::from_min_size(hr.min, Vec2::new(26.0, 28.0)), idn(("caret-btn", host.id)), Sense::click());
                let ch_t = anim::toggle(ui.ctx(), cresp.id.with("hover"), cresp.hovered(), anim::INSTANT);
                if ch_t > 0.0 {
                    ui.painter().rect_filled(Rect::from_center_size(caret, Vec2::splat(20.0)), r::MD, c::B_SUBTLE.gamma_multiply(ch_t));
                }
                let cresp = cresp.on_hover_text(if collapsed { "Desplegar" } else { "Plegar" });
                if !empty {
                    icons::paint(ui.painter(), Icon::CaretRight, caret, 12.0, c::TEXT2.gamma_multiply(1.0 - t));
                    icons::paint(ui.painter(), Icon::CaretDown, caret, 12.0, c::TEXT2.gamma_multiply(t));
                }
                icons::paint(ui.painter(), if host.channels.len() > 1 { Icon::Drive } else { Icon::Camera }, Pos2::new(hr.min.x + 34.0, hr.min.y + 14.0), 16.0, c::TEXT2);
                let scanning = self.scanning_hosts.contains(&host.id);
                let name = truncated(ui.painter(), &host.name, theme::font_strong(), c::TEXT, hr.width() - 56.0);
                ui.painter().galley(Pos2::new(hr.min.x + 48.0, hr.min.y + 14.0 - name.size().y / 2.0), name, c::TEXT);
                let (sub, color) = if scanning {
                    ("Detectando canales…".to_string(), c::CONNECTING)
                } else if empty {
                    ("Sin canales".to_string(), c::WARNING)
                } else {
                    (host.address(), c::TEXT2)
                };
                ui.painter().text(Pos2::new(hr.min.x + 48.0, hr.min.y + 29.0), Align2::LEFT_CENTER, sub, theme::font_mono_small(), color);
                let hresp = hresp.on_hover_text(if empty { format!("{}\nDoble clic: volver a detectar canales", host.address()) } else { "Doble clic: abrir todos los canales".to_string() });
                if hresp.double_clicked() {
                    if !empty {
                        place_host = Some(host.id);
                    } else if !scanning {
                        rescan = Some(host.id);
                    }
                }
                hresp.context_menu(|ui| {
                    if !scanning && widgets::menu_item(ui, Some(Icon::Refresh), "Volver a detectar canales").clicked() {
                        rescan = Some(host.id);
                        ui.close();
                    }
                    if widgets::menu_item(ui, Some(Icon::Pen), "Editar host…").clicked() {
                        edit_host = Some(host.id);
                        ui.close();
                    }
                });
                if cresp.clicked() {
                    if collapsed {
                        self.collapsed.remove(&host.id);
                    } else {
                        self.collapsed.insert(host.id);
                    }
                }
                // El grupo se pliega y despliega con altura animada.
                let mut body = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), idn(("group", host.id)), !collapsed);
                body.set_open(!collapsed);
                body.show_body_unindented(ui, |ui| for ch in chans {
                    shown += 1;
                    let active = all.iter().find(|a| a.id == ch.id);
                    let state = self.channel_state(ch.id);
                    let placed = in_grid.iter().position(|g| *g == ch.id);
                    let (rr, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click_and_drag());
                    // El puntero sobre el lápiz sigue siendo sobre la fila.
                    let over = ui.rect_contains_pointer(rr) && !DragAndDrop::has_any_payload(ui.ctx());
                    if ui.is_rect_visible(rr) {
                        self.snapshots.load_thumb(ui.ctx(), ch.id);
                    }
                    let selected = self.selected_slot.and_then(|s| self.store.layout.page_slots().get(s).copied().flatten()) == Some(ch.id);
                    let h = anim::toggle(ui.ctx(), resp.id.with("hover"), over, anim::INSTANT);
                    let s = anim::toggle(ui.ctx(), idn(("row-sel", ch.id)), selected, anim::BASE);
                    if h > 0.0 && !selected {
                        ui.painter().rect_filled(rr, r::MD, c::RAISED.gamma_multiply(h));
                    }
                    if s > 0.0 {
                        ui.painter().rect_filled(rr, r::MD, c::tint(c::ACCENT, 14).gamma_multiply(s));
                        // La barra de selección crece desde el centro.
                        ui.painter().rect_filled(Rect::from_center_size(Pos2::new(rr.min.x + 1.0, rr.center().y), Vec2::new(2.0, rr.height() * s)), 0.0, c::ACCENT);
                    }
                    if h > 0.0 {
                        icons::paint(ui.painter(), Icon::Grip, Pos2::new(rr.min.x + 6.0 + 4.0 * h, rr.center().y), 14.0, c::TEXT2.gamma_multiply(h));
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                    widgets::paint_state(ui, Pos2::new(rr.min.x + 28.0, rr.center().y), state, false);
                    // Miniatura con la última imagen guardada, si la cámara se ha visto alguna vez.
                    let thumb = Rect::from_min_size(Pos2::new(rr.min.x + 40.0, rr.center().y - 17.0), Vec2::splat(34.0));
                    if let Some(tex) = self.snapshots.thumb(ch.id) {
                        // Cuadrada: se recorta el centro de la imagen en 16:9, sin deformarla.
                        let (_, uv) = place_video(thumb, 16.0 / 9.0, FitMode::Cover);
                        ui.painter().add(egui::epaint::RectShape::filled(thumb, r::SM, Color32::WHITE).with_texture(tex.id(), uv));
                    } else {
                        ui.painter().rect_filled(thumb, r::SM, c::tint(c::RAISED, 80));
                        icons::paint(ui.painter(), Icon::Camera, thumb.center(), 14.0, c::TEXT3);
                    }
                    let text_x = thumb.max.x + 8.0;
                    let pen = Rect::from_center_size(Pos2::new(rr.max.x - 16.0, rr.center().y), Vec2::splat(24.0));
                    let room = if over { pen.min.x - 4.0 } else { rr.max.x - 6.0 } - text_x;
                    let nm = truncated(ui.painter(), &ch.name, theme::font_body(), if placed.is_some() { c::TEXT } else { c::TEXT2 }, room);
                    ui.painter().galley(Pos2::new(text_x, rr.center().y - 7.0 - nm.size().y / 2.0), nm, c::TEXT);
                    let chn = format!("CH {:02}", ch.channel_number);
                    ui.painter().text(Pos2::new(text_x, rr.center().y + 9.0), Align2::LEFT_CENTER, chn, theme::font_mono_small(), c::TEXT2);
                    if over {
                        let pr = ui.interact(pen, idn(("row-pen", ch.id)), Sense::click());
                        let ph = anim::toggle(ui.ctx(), pr.id.with("hover"), pr.hovered(), anim::INSTANT);
                        ui.painter().rect_filled(pen, r::MD, c::B_SUBTLE.gamma_multiply(ph));
                        icons::paint(ui.painter(), Icon::Pen, pen.center(), 14.0, anim::mix(c::TEXT2, c::TEXT, ph));
                        if pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Cambiar nombre").clicked() {
                            rename = Some((host.id, ch.id, ch.name.clone()));
                        }
                    }
                    resp.dnd_set_drag_payload(ch.id);
                    let tip = match (&state, placed) {
                        (State::Error, _) => self.channel_error(ch.id).unwrap_or_else(|| "Error".into()),
                        (_, Some(_)) => {
                            let (i, per) = (self.store.layout.slots.iter().position(|s| *s == Some(ch.id)).unwrap_or(0), self.store.layout.per_page());
                            format!("{} · en la rejilla, página {}, posición {}", state.label(), i / per + 1, i % per + 1)
                        }
                        _ => state.label().to_string(),
                    };
                    // Sobre la miniatura, la imagen en grande; en el resto de la fila, el estado.
                    let preview = if ui.rect_contains_pointer(thumb) { self.snapshots.peek(ui.ctx(), ch.id) } else { None };
                    let resp = match preview {
                        Some(tex) => resp.on_hover_ui_at_pointer(|ui| {
                            let (area, _) = ui.allocate_exact_size(Vec2::new(480.0, 270.0), Sense::hover());
                            ui.painter().add(egui::epaint::RectShape::filled(area, r::SM, Color32::WHITE).with_texture(tex.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
                            ui.label(format!("{} · {tip}", ch.name));
                        }),
                        None => resp.on_hover_text(tip),
                    };
                    if resp.double_clicked() {
                        if placed.is_some() {
                            open_fs = Some(ch.id);
                        } else {
                            place = Some(ch.id);
                        }
                    }
                    resp.context_menu(|ui| {
                        if widgets::menu_item(ui, Some(Icon::Plus), "Añadir a la rejilla").clicked() {
                            place = Some(ch.id);
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Expand), "Abrir en pantalla completa").clicked() {
                            open_fs = Some(ch.id);
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Pen), "Cambiar nombre…").clicked() {
                            rename = Some((host.id, ch.id, ch.name.clone()));
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Copy), "Copiar URL RTSP (sin clave)").clicked() {
                            if let Some(a) = active {
                                let url = a.sub_url.split('@').next_back().map(|s| format!("rtsp://{s}")).unwrap_or_default();
                                ui.ctx().copy_text(url);
                            }
                            ui.close();
                        }
                        if widgets::menu_item(ui, Some(Icon::Pen), "Editar host…").clicked() {
                            edit_host = Some(host.id);
                            ui.close();
                        }
                    });
                });
                body.store(ui.ctx());
            }
            if !q.is_empty() && shown == 0 {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| {
                    widgets::muted(ui, format!("Ningún canal coincide con «{}»", self.search.trim()));
                    if widgets::ghost(ui, None, "Limpiar búsqueda").clicked() {
                        self.search.clear();
                    }
                });
            }
        });
        let total = all.len();
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().min.y, Stroke::new(1.0, c::B_SUBTLE));
        ui.add_space(6.0);
        widgets::muted(ui, format!("{total} canales · {} en rejilla", in_grid.len()));

        if let Some(id) = place {
            if !in_grid.contains(&id) {
                self.store.add_channel(id);
                self.selected_slot = None;
            }
        }
        if let Some(host) = place_host.and_then(|id| hosts.iter().find(|h| h.id == id)) {
            let ids: Vec<Uuid> = host.channels.iter().map(|c| c.id).collect();
            if ids.iter().all(|id| in_grid.contains(id)) {
                self.toast(ToastKind::Info, "Todos los canales ya están en la rejilla", false);
            } else {
                self.store.place_all(&ids);
                self.selected_slot = None;
            }
        }
        if let Some(id) = open_fs {
            if let Some(a) = all.into_iter().find(|a| a.id == id) {
                self.open_fullscreen(a);
            }
        }
        if rename.is_some() {
            self.renaming = rename;
        }
        if let Some(h) = edit_host {
            let host = self.store.hosts.iter().find(|x| x.id == h).cloned();
            self.open_host_form(host, false);
        }
        if let Some(h) = rescan.and_then(|id| hosts.iter().find(|h| h.id == id)) {
            self.save_host_and_discover(h.clone());
        }
    }

    fn grid_ui(&mut self, ui: &mut egui::Ui, kiosk: bool) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let kind = self.store.layout.kind;
        let size = self.store.layout.size;
        let gap = if kiosk { 2.0 } else if size >= 4 || kind == LayoutKind::OnePlusFive { 4.0 } else { 8.0 };
        let rects = slot_rects(area, kind, size, gap);
        let all = self.store.all_channels();
        // `idx` y `selected_slot` son posiciones dentro de la página; `base` las lleva a `slots`.
        let base = self.store.layout.page_offset();
        let slots = self.store.layout.page_slots().to_vec();
        let dragging = DragAndDrop::has_payload_of_type::<Uuid>(ui.ctx());
        let mut place: Option<(Uuid, usize)> = None;
        let mut remove: Option<Uuid> = None;
        let mut open: Option<ActiveChannel> = None;
        let mut select: Option<usize> = None;
        let mut toggle_q: Option<Uuid> = None;
        let mut reconnect: Option<Uuid> = None;
        let moved_recently = self.last_pointer_move.elapsed() < Duration::from_secs(3);

        // Las vacías se pintan primero: las cámaras que se desplazan pasan por encima.
        let mut order: Vec<(usize, &Rect)> = rects.iter().enumerate().collect();
        order.sort_by_key(|(i, _)| slots.get(*i).copied().flatten().is_some());
        for (idx, rect) in order {
            let ch = slots.get(idx).copied().flatten().and_then(|id| all.iter().find(|c| c.id == id));
            let resp = ui.interact(*rect, idn(("cell", idx)), Sense::click_and_drag());
            let drop_hover = resp.dnd_hover_payload::<Uuid>().is_some();
            let hovered = resp.hovered() || resp.has_focus();
            let selected = self.selected_slot == Some(idx);
            let t = anim::toggle(ui.ctx(), idn(("cell-h", idx)), hovered || selected, anim::INSTANT);
            let dragged_here = ch.map(|c| DragAndDrop::payload::<Uuid>(ui.ctx()).map(|p| *p == c.id).unwrap_or(false)).unwrap_or(false);
            let mut btn_rects: Option<(Rect, Rect)> = None;
            // Celdas y cámaras se deslizan a la vez al cambiar de disposición o intercambiarlas.
            // La celda que no existía entra fundiéndose; la cámara recién visible sale de su celda.
            let slot = anim::rect_from(ui.ctx(), idn(("slot-r", idx)), *rect, *rect, anim::BASE);
            let entering = anim::appear(ui.ctx(), idn(("slot-in", idx)), anim::SLOW);
            let shown = ch.map_or(slot, |c| anim::rect_from(ui.ctx(), idn(("cell-r", c.id)), slot, *rect, anim::BASE));
            let opacity = ui.opacity();
            if ch.is_none() {
                ui.multiply_opacity(entering);
            }
            self.paint_cell(ui, shown, ch, drop_hover, t, selected, dragged_here, kiosk && !moved_recently, &mut btn_rects);
            ui.set_opacity(opacity);
            // Destello al soltar una cámara.
            let flash = ui.ctx().animate_value_with_time(idn(("cell-flash", idx)), 0.0, 0.3);
            if flash > 0.0 {
                ui.painter().rect_stroke(shown, r::MD, Stroke::new(2.0, c::ACCENT.gamma_multiply(flash)), StrokeKind::Inside);
            }
            if let Some(ch) = ch {
                // Botones sobre el video (hover).
                let mut over_btn = false;
                if let Some((fs_r, x_r)) = btn_rects {
                    let fr = ui.interact(fs_r, idn(("cell-fs", idx)), Sense::click());
                    let xr = ui.interact(x_r, idn(("cell-x", idx)), Sense::click());
                    over_btn = fr.hovered() || xr.hovered();
                    if fr.on_hover_text("Pantalla completa").clicked() {
                        open = Some(ch.clone());
                    }
                    if xr.on_hover_text("Quitar de la rejilla").clicked() {
                        remove = Some(ch.id);
                    }
                }
                resp.dnd_set_drag_payload(ch.id);
                if resp.hovered() && !over_btn {
                    ui.ctx().set_cursor_icon(if dragging { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                }
                if resp.double_clicked() && !over_btn {
                    open = Some(ch.clone());
                } else if resp.clicked() && !over_btn {
                    select = Some(idx);
                }
                resp.context_menu(|ui| {
                    if widgets::menu_item(ui, Some(Icon::Expand), "Pantalla completa").clicked() {
                        open = Some(ch.clone());
                        ui.close();
                    }
                    let to = if ch.quality == Quality::Main { "SD" } else { "HD" };
                    if widgets::menu_item(ui, Some(Icon::Quality), &format!("Calidad: cambiar a {to}")).clicked() {
                        toggle_q = Some(ch.id);
                        ui.close();
                    }
                    if widgets::menu_item(ui, Some(Icon::Refresh), "Reconectar").clicked() {
                        reconnect = Some(ch.id);
                        ui.close();
                    }
                    if self.can_play_recordings(ch.host_id) && widgets::menu_item(ui, Some(Icon::History), "Ver grabaciones").clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(idn("recordings-req"), ch.id));
                        ui.close();
                    }
                    widgets::menu_separator(ui);
                    if widgets::menu_item(ui, Some(Icon::Close), "Quitar de la rejilla").clicked() {
                        remove = Some(ch.id);
                        ui.close();
                    }
                });
            } else if resp.clicked() {
                select = Some(idx);
            }
            if let Some(p) = resp.dnd_release_payload::<Uuid>() {
                place = Some((*p, idx));
            }
        }

        // Fantasma de arrastre.
        if let (Some(id), Some(pos)) = (DragAndDrop::payload::<Uuid>(ui.ctx()), ui.ctx().pointer_hover_pos()) {
            if let Some(a) = all.iter().find(|a| a.id == *id) {
                let ctx = ui.ctx().clone();
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                egui::Area::new(idn("drag-ghost")).fixed_pos(pos + Vec2::new(12.0, 12.0)).order(egui::Order::Tooltip).interactable(false).show(&ctx, |ui| {
                    egui::Frame::new().fill(c::OVERLAY).stroke(Stroke::new(1.0, c::ACCENT)).corner_radius(r::MD).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            widgets::state_dot(ui, self.channel_state(a.id));
                            ui.label(RichText::new(&a.channel_name).font(theme::font_strong()).color(c::TEXT));
                            ui.label(RichText::new(format!("CH {:02}", a.channel_number)).font(theme::font_mono_small()).color(c::TEXT2));
                        });
                    });
                });
            }
        }

        if let Some(id) = ui.ctx().data_mut(|d| d.remove_temp::<Uuid>(idn("retry-req"))) {
            self.retry.push(id);
        }
        if let Some(id) = ui.ctx().data_mut(|d| d.remove_temp::<Uuid>(idn("recordings-req"))) {
            self.open_recordings(id);
        }
        if let Some(i) = select {
            self.selected_slot = Some(i);
        }
        self.grid_keys(ui.ctx(), rects.len());
        if let Some((id, idx)) = place {
            self.store.place(id, base + idx);
            ui.ctx().animate_value_with_time(idn(("cell-flash", idx)), 1.0, 0.0);
            ui.ctx().request_repaint();
        }
        if let Some(id) = remove {
            self.store.remove_from_grid(id);
        }
        // Sin reconectar: el flujo actual se sigue viendo hasta que el nuevo dé imagen.
        if let Some(id) = toggle_q {
            self.store.toggle_quality(id);
        }
        if let Some(id) = reconnect {
            self.retry.push(id);
        }
        if let Some(c) = open {
            self.open_fullscreen(c);
        }
        // En kiosco no hay barra de rejilla: el selector de página aparece al mover el ratón.
        if kiosk && moved_recently && self.store.layout.pages() > 1 {
            egui::Area::new(idn("kiosk-pager")).anchor(Align2::CENTER_BOTTOM, [0.0, -16.0]).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(c::PLATE_S).corner_radius(r::LG).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                    ui.horizontal(|ui| self.pager(ui));
                });
            });
        }
    }

    /// Teclado de la rejilla: flechas, Enter, Supr, H, R.
    fn grid_keys(&mut self, ctx: &egui::Context, count: usize) {
        if ctx.egui_wants_keyboard_input() || self.form.is_some() || self.confirm_delete.is_some() || count == 0 {
            return;
        }
        let n = match self.store.layout.kind {
            LayoutKind::Square => self.store.layout.size,
            LayoutKind::OnePlusFive => 3,
        };
        let key = |k: egui::Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        if key(egui::Key::D) {
            self.grid_detections = !self.grid_detections;
            self.shortcut("D", if self.grid_detections { "Detección de personas activada" } else { "Detección de personas desactivada" });
        }
        if let Some(cur) = self.selected_slot {
            let mut next = cur;
            if key(egui::Key::ArrowRight) {
                next = (cur + 1).min(count - 1);
            }
            if key(egui::Key::ArrowLeft) {
                next = cur.saturating_sub(1);
            }
            if key(egui::Key::ArrowDown) {
                next = (cur + n).min(count - 1);
            }
            if key(egui::Key::ArrowUp) {
                next = cur.saturating_sub(n);
            }
            self.selected_slot = Some(next);
            let id = self.store.layout.page_slots().get(next).copied().flatten();
            // La cámara de la celda seleccionada: sin ella, estas teclas no hacen nada.
            let find = |app: &App| id.and_then(|id| app.store.all_channels().into_iter().find(|a| a.id == id));
            let enter = key(egui::Key::Enter);
            if enter || key(egui::Key::Space) {
                if let Some(a) = find(self) {
                    self.shortcut(if enter { "Enter" } else { "Espacio" }, format!("Pantalla completa: {}", a.channel_name));
                    self.open_fullscreen(a);
                }
            }
            if key(egui::Key::Delete) || key(egui::Key::Backspace) {
                if let Some(a) = find(self) {
                    self.store.remove_from_grid(a.id);
                    self.shortcut("Supr", format!("Quitaste «{}» de la rejilla", a.channel_name));
                }
            }
            if key(egui::Key::H) {
                if let Some(a) = find(self) {
                    self.store.toggle_quality(a.id);
                    let quality = if find(self).is_some_and(|a| a.quality == Quality::Main) { "HD" } else { "SD" };
                    self.shortcut("H", format!("{}: calidad {quality}", a.channel_name));
                }
            }
            if key(egui::Key::R) {
                if let Some(a) = find(self) {
                    self.retry.push(a.id);
                    self.shortcut("R", format!("Reconectando «{}»", a.channel_name));
                }
            }
        } else if key(egui::Key::ArrowRight) || key(egui::Key::ArrowDown) {
            self.selected_slot = Some(0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_cell(&self, ui: &egui::Ui, rect: Rect, ch: Option<&ActiveChannel>, drop_hover: bool, hover_t: f32, selected: bool, dragged: bool, compact_labels: bool, btns: &mut Option<(Rect, Rect)>) {
        let p = ui.painter_at(rect.expand(1.0));
        let Some(ch) = ch else {
            if drop_hover {
                p.rect(rect, r::MD, c::tint(c::ACCENT, 14), Stroke::new(2.0, c::ACCENT), StrokeKind::Inside);
                p.text(rect.center() + Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, "Soltar aquí", theme::font_strong(), c::ACCENT);
                icons::paint(&p, Icon::Plus, rect.center() - Vec2::new(0.0, 8.0), 20.0, c::ACCENT);
                return;
            }
            // Mismo marco que las celdas con cámara: esquinas redondeadas y borde continuo.
            let border = if selected { Stroke::new(2.0, c::ACCENT) } else { Stroke::new(1.0, anim::mix(c::B_SUBTLE, c::B_STRONG, hover_t)) };
            p.rect(rect, r::MD, c::tint(c::RAISED, 50), border, StrokeKind::Inside);
            if rect.width() >= 160.0 {
                icons::paint(&p, Icon::Plus, rect.center() - Vec2::new(0.0, 10.0), 20.0, c::TEXT3);
                p.text(rect.center() + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, "Arrastra una cámara aquí", theme::font_small(), c::TEXT2);
            } else {
                icons::paint(&p, Icon::Plus, rect.center(), 16.0, c::TEXT3);
            }
            return;
        };
        let key = self.grid_key(ch.id);
        let status = self.players.get(&key).map(|w| w.status()).unwrap_or(Status::Connecting);
        let live = self.textures.get(&key).map(|t| t.1.clone());
        let has_live = live.is_some();
        // Sin imagen en vivo todavía: la última guardada, atenuada.
        let tex = live.or_else(|| self.snapshots.get(ch.id).cloned());
        p.rect_filled(rect, r::MD, Color32::BLACK);
        if let Some(tex) = &tex {
            let sz = tex.size_vec2();
            let (img, uv) = place_video(rect, display_aspect(sz.x, sz.y), self.store.layout.fit);
            // El video entra con un fundido y se atenúa suavemente si pierde la señal.
            let fade = anim::appear(ui.ctx(), idn(("cell-v", ch.id)), anim::SLOW);
            let dim = anim::toggle(ui.ctx(), idn(("cell-dim", ch.id)), matches!(status, Status::Failed(_) | Status::Connecting), anim::SLOW);
            let drag = anim::toggle(ui.ctx(), idn(("cell-drag", ch.id)), dragged, anim::FAST);
            let tint = Color32::WHITE.gamma_multiply(1.0 - 0.5 * dim).gamma_multiply(fade * (1.0 - 0.6 * drag));
            p.add(egui::epaint::RectShape::filled(img, r::MD, tint).with_texture(tex.id(), uv));
            if let Some(d) = self.grid_detector.as_ref().filter(|_| status == Status::Playing) {
                let at = |x: f32, y: f32| Pos2::new(img.min.x + (x - uv.min.x) / uv.width() * img.width(), img.min.y + (y - uv.min.y) / uv.height() * img.height());
                let clip = p.with_clip_rect(rect);
                for hit in d.detections(ch.id) {
                    let b = hit.rect;
                    viewer::paint_detection(&clip, rect, Rect::from_min_max(at(b.x, b.y), at(b.x + b.w, b.y + b.h)), hit.confidence, rect.width() >= 360.0);
                }
            }
        }
        let state = match &status {
            Status::Connecting => State::Connecting,
            Status::Playing => State::Live,
            Status::Failed(_) => State::Error,
            Status::Ended => State::Idle,
        };
        let border = match &status {
            Status::Failed(_) => c::tint(c::ERROR, 60),
            _ => c::B_SUBTLE,
        };
        // Centro: conectando / error.
        let narrow = rect.width() < 220.0;
        match &status {
            Status::Connecting if !has_live => {
                let secs = self.players.get(&key).map_or(0, |w| w.waiting_secs());
                let doing = if key.1 == Mode::Hd { "Cargando HD" } else { "Conectando" };
                let text = if narrow { format!("{secs} s") } else { format!("{doing}… {secs} s") };
                if tex.is_some() {
                    // Placa para que se lea sobre la imagen guardada.
                    let size = Vec2::new(if narrow { 56.0 } else { 150.0 }, 56.0);
                    p.rect_filled(Rect::from_center_size(rect.center() + Vec2::new(0.0, 3.0), size), r::LG, c::PLATE_S);
                }
                widgets::paint_spinner(ui, rect.center() - Vec2::new(0.0, 8.0), 20.0, c::CONNECTING);
                p.text(rect.center() + Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, text, theme::font_small(), c::TEXT2);
            }
            Status::Failed(msg) => {
                if narrow {
                    icons::paint(&p, Icon::Warning, rect.center() - Vec2::new(0.0, 8.0), 20.0, c::ERROR);
                    p.text(rect.center() + Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, "Error", theme::font_small(), c::TEXT);
                } else {
                    let pr = Rect::from_center_size(rect.center(), Vec2::new((rect.width() * 0.8).min(300.0), 100.0));
                    p.rect_filled(pr, r::LG, c::PLATE_S);
                    icons::paint(&p, Icon::Warning, Pos2::new(pr.center().x, pr.min.y + 16.0), 20.0, c::ERROR);
                    p.text(Pos2::new(pr.center().x, pr.min.y + 36.0), Align2::CENTER_CENTER, "Sin conexión", theme::font_strong(), c::TEXT);
                    let g = truncated(&p, msg, theme::font_small(), c::TEXT2, pr.width() - 20.0);
                    p.galley(Pos2::new(pr.center().x - g.size().x / 2.0, pr.min.y + 48.0), g, c::TEXT2);
                    let retry = Rect::from_center_size(Pos2::new(pr.center().x, pr.max.y - 16.0), Vec2::new(88.0, 22.0));
                    let hov = ui.rect_contains_pointer(retry);
                    let h = anim::toggle(ui.ctx(), idn(("retry-h", ch.id)), hov, anim::INSTANT);
                    p.rect(retry, r::MD, anim::mix(c::RAISED, c::OVERLAY, h), Stroke::new(1.0, anim::mix(c::B_DEFAULT, c::B_STRONG, h)), StrokeKind::Inside);
                    icons::paint(&p, Icon::Refresh, Pos2::new(retry.min.x + 14.0, retry.center().y), 12.0, c::TEXT);
                    p.text(Pos2::new(retry.min.x + 26.0, retry.center().y), Align2::LEFT_CENTER, "Reintentar", theme::font_small(), c::TEXT);
                    if hov && ui.input(|i| i.pointer.primary_released()) {
                        ui.ctx().data_mut(|d| d.insert_temp(idn("retry-req"), ch.id));
                    }
                }
            }
            _ => {}
        }
        // Cambiando de calidad: se sigue viendo la anterior, con el aviso en el centro.
        if let Some(mode) = self.incoming_quality(ch.id) {
            let text = if mode == Mode::Hd { "Cargando HD…" } else { "Cargando SD…" };
            let g = p.layout_no_wrap(text.into(), theme::font_small(), c::TEXT);
            let size = Vec2::new(if narrow { 30.0 } else { g.size().x + 42.0 }, 30.0);
            let plate = Rect::from_center_size(rect.center(), size);
            p.rect_filled(plate, r::MD, c::PLATE_S);
            widgets::paint_spinner(ui, Pos2::new(plate.min.x + if narrow { 15.0 } else { 17.0 }, plate.center().y), 14.0, c::CONNECTING);
            if !narrow {
                p.galley(Pos2::new(plate.min.x + 32.0, plate.center().y - g.size().y / 2.0), g, c::TEXT);
            }
        }
        // Etiqueta de canal (abajo-izquierda).
        let label_visible = !compact_labels;
        if label_visible {
            let m = if rect.width() < 300.0 { 6.0 } else { 8.0 };
            let show_name = rect.width() >= 160.0;
            // fps y kb/s de la cámara, solo mientras reproduce y si la celda da para ello.
            let stats = self.players.get(&key).and_then(|w| w.stats()).filter(|_| status == Status::Playing && rect.width() >= 220.0);
            let statg = stats.map(|s| p.layout_no_wrap(format!("{:.0} fps · {:.0} kb/s", s.fps, s.kbps), theme::font_mono_small(), Color32::from_white_alpha(180)));
            let stat_w = statg.as_ref().map_or(0.0, |g| 8.0 + g.size().x);
            // 30 = márgenes interiores de la placa y punto de estado.
            let max_name = (rect.width() - 2.0 * m - 30.0 - stat_w).max(20.0);
            let name = truncated(&p, &ch.channel_name, theme::font_video(), Color32::WHITE, max_name);
            let w = 8.0 + 14.0 + if show_name { name.size().x + stat_w } else { 0.0 } + 8.0;
            let lr = Rect::from_min_size(Pos2::new(rect.min.x + m, rect.max.y - m - 22.0), Vec2::new(if show_name { w } else { 26.0 }, 22.0));
            p.rect_filled(lr, r::SM, c::PLATE);
            widgets::paint_state(ui, Pos2::new(lr.min.x + 13.0, lr.center().y), state, true);
            if show_name {
                p.galley(Pos2::new(lr.min.x + 22.0, lr.center().y - name.size().y / 2.0), name.clone(), Color32::WHITE);
                if let Some(g) = statg {
                    p.galley(Pos2::new(lr.min.x + 22.0 + name.size().x + 8.0, lr.center().y - g.size().y / 2.0), g, Color32::WHITE);
                }
            }
        }
        // Borde y estados de hover/selección.
        p.rect_stroke(rect, r::MD, Stroke::new(1.0, border), StrokeKind::Inside);
        let sel = anim::toggle(ui.ctx(), idn(("cell-sel", ch.id)), selected, anim::FAST);
        if sel > 0.0 {
            p.rect_stroke(rect, r::MD, Stroke::new(2.0, c::ACCENT.gamma_multiply(sel)), StrokeKind::Inside);
        }
        if drop_hover {
            p.rect_filled(rect, r::MD, c::tint(c::ACCENT, 14));
            p.rect_stroke(rect, r::MD, Stroke::new(2.0, c::ACCENT), StrokeKind::Inside);
            icons::paint(&p, Icon::Refresh, rect.center() - Vec2::new(0.0, 8.0), 20.0, c::TEXT);
            p.text(rect.center() + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, "Intercambiar", theme::font_strong(), c::TEXT);
        }
        if hover_t > 0.01 && !drop_hover {
            let a = (hover_t * 178.0) as u8;
            let col = Color32::from_rgba_unmultiplied(232, 236, 241, a);
            let s = Stroke::new(2.0, col);
            let (l, t, rr, b) = (rect.min.x + 3.0, rect.min.y + 3.0, rect.max.x - 3.0, rect.max.y - 3.0);
            for (cx, cy, dx, dy) in [(l, t, 1.0, 1.0), (rr, t, -1.0, 1.0), (l, b, 1.0, -1.0), (rr, b, -1.0, -1.0)] {
                p.line_segment([Pos2::new(cx, cy), Pos2::new(cx + 8.0 * dx, cy)], s);
                p.line_segment([Pos2::new(cx, cy), Pos2::new(cx, cy + 8.0 * dy)], s);
            }
            // Chip de calidad y botones.
            let (txt, col) = match (self.grid_key(ch.id).1, ch.quality) {
                (Mode::Hd, _) => ("HD", c::LIVE),
                // Con muchas celdas HD a la vez, o fuera de la grande en 1+5, la rejilla va en SD.
                (_, Quality::Main) => ("HD al ampliar", c::LIVE),
                (_, Quality::Sub) => ("SD", c::TEXT2),
            };
            let col = col.gamma_multiply(hover_t);
            let g = p.layout_no_wrap(txt.into(), theme::font_mono_small(), col);
            let cr = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::new(g.size().x + 16.0, 22.0));
            p.rect_filled(cr, r::SM, c::PLATE.gamma_multiply(hover_t));
            p.galley(Pos2::new(cr.min.x + 8.0, cr.center().y - g.size().y / 2.0), g, col);
            let bx = Rect::from_min_size(Pos2::new(rect.max.x - 8.0 - 24.0, rect.min.y + 8.0), Vec2::splat(24.0));
            let bf = Rect::from_min_size(Pos2::new(bx.min.x - 28.0, bx.min.y), Vec2::splat(24.0));
            for (br, ic) in [(bf, Icon::Expand), (bx, Icon::Close)] {
                let h = anim::toggle(ui.ctx(), idn(("ov-h", ch.id, br == bx)), ui.rect_contains_pointer(br), anim::INSTANT);
                p.rect_filled(br.expand(h), r::MD, anim::mix(c::PLATE_S, Color32::from_black_alpha(230), h).gamma_multiply(hover_t));
                icons::paint(&p, ic, br.center(), 14.0, Color32::WHITE.gamma_multiply(hover_t));
            }
            *btns = Some((bf, bx));
        }
    }

    pub fn fullscreen_ui(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let all = self.grid_channels();
        let Some(tile) = self.fullscreen.as_ref().map(|f| self.grid_key(f.channel.id)) else { return };
        // El mismo modo de imagen que en la rejilla: hay DVR cuyo video solo se ve bien estirado.
        let mode = self.store.layout.fit;
        let Some(fs) = self.fullscreen.as_mut() else { return };
        let key = (fs.channel.id, Mode::Hd);
        let hd = self.textures.get(&key).map(|t| t.1.clone());
        // Sin frame HD todavía: se amplía como vista previa el SD o, si tampoco ha llegado,
        // la última imagen guardada.
        let sd = || self.textures.get(&tile).map(|t| t.1.clone()).or_else(|| self.snapshots.get(key.0).cloned());
        let preview = hd.is_none() && sd().is_some();
        let tex = hd.or_else(sd);
        let tex_ready = tex.is_some();
        let status = self.players.get(&key).map(|p| p.status()).unwrap_or(Status::Connecting);
        let waiting = self.players.get(&key).map_or(0, |p| p.waiting_secs());
        let mut close = false;
        let mut retry = false;
        let mut switch_to: Option<ActiveChannel> = None;

        // Atajos.
        let mut notice: Option<(&str, String)> = None;
        if !ctx.egui_wants_keyboard_input() {
            let k = |key: egui::Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
            if k(egui::Key::Escape) {
                close = true;
                notice = Some(("Esc", "Volviste al mosaico".into()));
            }
            if k(egui::Key::I) {
                fs.pin_ui = !fs.pin_ui;
                notice = Some(("I", if fs.pin_ui { "Barra de controles fija" } else { "La barra de controles se oculta sola" }.into()));
            }
            notice = fs.viewer.keys(ctx).or(notice);
            if let Some(i) = all.iter().position(|a| a.id == fs.channel.id).filter(|_| fs.viewer.scale <= 1.0) {
                if k(egui::Key::ArrowRight) {
                    let next = &all[(i + 1) % all.len()];
                    notice = Some(("→", format!("Cámara siguiente: {}", next.channel_name)));
                    switch_to = Some(next.clone());
                }
                if k(egui::Key::ArrowLeft) {
                    let previous = &all[(i + all.len() - 1) % all.len()];
                    notice = Some(("←", format!("Cámara anterior: {}", previous.channel_name)));
                    switch_to = Some(previous.clone());
                }
            }
        }

        let pinned = preview || fs.pin_ui || fs.viewer.scale > 1.0 && ctx.input(|i| i.pointer.any_down());
        let ui_alpha = viewer::bar_alpha(ctx, idn("fs-bar"), self.last_pointer_move.elapsed(), pinned);

        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(root, |ui| {
            let container = ui.max_rect();
            let resp = ui.allocate_rect(container, Sense::click_and_drag());
            let painter = ui.painter_at(container);

            let Some(tex) = tex else {
                match &status {
                    Status::Failed(m) => {
                        let pr = Rect::from_center_size(container.center(), Vec2::new(360.0, 130.0));
                        painter.rect_filled(pr, r::LG, c::PLATE_S);
                        icons::paint(&painter, Icon::Warning, Pos2::new(pr.center().x, pr.min.y + 28.0), 28.0, c::ERROR);
                        painter.text(Pos2::new(pr.center().x, pr.min.y + 58.0), Align2::CENTER_CENTER, "Sin conexión", theme::font_title(), c::TEXT);
                        let g = truncated(&painter, m, theme::font_small(), c::TEXT2, 320.0);
                        painter.galley(Pos2::new(pr.center().x - g.size().x / 2.0, pr.min.y + 72.0), g, c::TEXT2);
                    }
                    _ => {
                        widgets::paint_spinner(ui, container.center() - Vec2::new(0.0, 16.0), 24.0, c::CONNECTING);
                        painter.text(container.center() + Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, format!("Abriendo flujo HD… {waiting} s"), theme::font_body(), c::TEXT2);
                    }
                }
                return;
            };
            // shortcut: la vista previa se estira a 16:9 porque el sub-stream Dahua es anamórfico (704×480);
            // con cámaras 4:3 se vería ancha esos segundos. Leer la proporción real si hace falta.
            let sz = if preview { Vec2::new(16.0, 9.0) } else { tex.size_vec2() };
            if resp.double_clicked() {
                close = true; // vuelve al mosaico
            }
            // El minimapa va por encima de la barra para no pisarla en ventanas estrechas.
            let scene = viewer::Scene { id: idn(("fs-img", fs.channel.id)), tex: &tex, aspect: display_aspect(sz.x, sz.y), fit: mode, radius: 0, minimap: (ui_alpha > 0.01).then_some(76.0) };
            fs.viewer.show(ui, container, &resp, scene);
            // Lo que se ve es todavía la vista previa: se dice en una esquina.
            if preview && !matches!(status, Status::Failed(_)) {
                loading_badge(ui, container, "Cargando HD…");
            }
        });

        // Barra de controles: una sola, abajo al centro, para no tapar la fecha ni el nombre
        // que la cámara imprime en las esquinas.
        let idx = all.iter().position(|x| x.id == fs.channel.id);
        let bottom = ctx.content_rect().center_bottom() - Vec2::new(0.0, 16.0);
        viewer::floating_bar(ctx, idn("fs-bar"), bottom, egui::Order::Foreground, ui_alpha, |ui| {
            if widgets::button(ui, widgets::Kind::Secondary, Some(Icon::Grid), "Mosaico", 28.0).on_hover_text("Volver  (Esc o doble clic)").clicked() {
                close = true;
            }
            viewer::bar_separator(ui);

            let step = idx.filter(|_| all.len() > 1);
            if let Some(i) = step {
                if widgets::icon_button(ui, Icon::CaretLeft, "Cámara anterior  (←)").clicked() {
                    switch_to = Some(all[(i + all.len() - 1) % all.len()].clone());
                }
            }
            let state = match &status {
                _ if !preview && tex_ready => State::Live,
                Status::Failed(_) => State::Error,
                _ => State::Connecting,
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 28.0), Sense::hover());
            widgets::paint_state(ui, dot.center(), state, false);
            let name = truncated(ui.painter(), &fs.channel.channel_name, theme::font_strong(), Color32::WHITE, 220.0);
            let (nr, nresp) = ui.allocate_exact_size(Vec2::new(name.size().x, 28.0), Sense::hover());
            ui.painter().galley(Pos2::new(nr.min.x, nr.center().y - name.size().y / 2.0), name, Color32::WHITE);
            nresp.on_hover_text(format!("{} · {} · {}", fs.channel.channel_name, fs.channel.host_name, fs.channel.host_addr));
            ui.label(RichText::new(format!("CH {:02}", fs.channel.channel_number)).font(theme::font_mono_small()).color(c::TEXT2));
            if let Some(i) = step {
                if widgets::icon_button(ui, Icon::CaretRight, "Cámara siguiente  (→)").clicked() {
                    switch_to = Some(all[(i + 1) % all.len()].clone());
                }
            }
            viewer::bar_separator(ui);

            match &status {
                Status::Failed(m) => {
                    bar_chip(ui, "Sin HD".into(), c::ERROR).on_hover_text(m);
                    if widgets::icon_button(ui, Icon::Refresh, "Reintentar").clicked() {
                        retry = true;
                    }
                }
                // Con vista previa el aviso va en la esquina; aquí, qué se está viendo.
                _ if preview => {
                    bar_chip(ui, "SD".into(), c::TEXT2);
                }
                _ if !tex_ready => {
                    bar_chip(ui, format!("Abriendo HD… {waiting} s"), c::CONNECTING);
                }
                _ => {
                    bar_chip(ui, "HD".into(), c::LIVE);
                }
            }
            fs.viewer.controls(ui);
        });
        let id = fs.channel.id;
        if let Some((key, text)) = notice {
            self.shortcut(key, text);
        }
        if retry {
            self.retry.push(id);
        }
        if let Some(next) = switch_to {
            self.fullscreen = None;
            self.open_fullscreen(next);
        }
        if close {
            self.fullscreen = None;
        }
    }
}

/// Placa con spinner en la esquina superior derecha de `area`.
fn loading_badge(ui: &egui::Ui, area: Rect, text: &str) {
    let painter = ui.painter_at(area);
    let g = painter.layout_no_wrap(text.to_owned(), theme::font_body(), c::TEXT);
    let size = Vec2::new(g.size().x + 42.0, 30.0);
    let plate = Rect::from_min_size(Pos2::new(area.max.x - size.x - 12.0, area.min.y + 12.0), size);
    painter.rect_filled(plate, r::MD, c::PLATE_S);
    widgets::paint_spinner(ui, Pos2::new(plate.min.x + 17.0, plate.center().y), 14.0, c::CONNECTING);
    painter.galley(Pos2::new(plate.min.x + 32.0, plate.center().y - g.size().y / 2.0), g, c::TEXT);
}

fn bar_chip(ui: &mut egui::Ui, text: String, color: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text, theme::font_mono_small(), color);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 16.0, 28.0), Sense::hover());
    ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 3.0)), r::SM, c::tint(color, 14));
    ui.painter().galley(Pos2::new(rect.min.x + 8.0, rect.center().y - g.size().y / 2.0), g, color);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_fits_without_scroll() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 400.0));
        for (kind, size, n) in [(LayoutKind::Square, 2, 4), (LayoutKind::Square, 3, 9), (LayoutKind::Square, 4, 16), (LayoutKind::OnePlusFive, 3, 6)] {
            let rects = slot_rects(area, kind, size, 8.0);
            assert_eq!(rects.len(), n);
            assert!(rects.iter().all(|r| area.expand(0.5).contains_rect(*r)), "{kind:?} {size} se sale del área");
            assert!(rects.iter().all(|r| (r.width() / r.height() - 16.0 / 9.0).abs() < 0.02 || kind == LayoutKind::OnePlusFive));
        }
        let big = slot_rects(area, LayoutKind::OnePlusFive, 3, 4.0);
        assert!((big[0].width() - (big[1].width() * 2.0 + 4.0)).abs() < 0.01);
    }

    #[test]
    fn video_placement_modes() {
        let cell = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 100.0));
        let (img, uv) = place_video(cell, 1.0, FitMode::Contain);
        assert_eq!((img.size(), uv.size()), (Vec2::new(100.0, 100.0), Vec2::new(1.0, 1.0)));
        let (img, uv) = place_video(cell, 1.0, FitMode::Cover);
        assert_eq!((img, uv.size()), (cell, Vec2::new(1.0, 0.5)));
        let (_, uv) = place_video(cell, 4.0, FitMode::Cover);
        assert_eq!(uv.size(), Vec2::new(0.5, 1.0));
        assert_eq!(place_video(cell, 1.0, FitMode::Stretch).0, cell);
    }
}
