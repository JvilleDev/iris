//! Pestaña «Grabaciones»: grabador, canal, día y línea de tiempo para reproducir lo que guardó el NVR.

use crate::anim;
use crate::app::{App, Bg, Tab, ToastKind};
use crate::export::{self, Export};
use crate::icons::{self, Icon};
use crate::live::truncated;
use crate::model::*;
use crate::recordings::{self, clock, Segment, DAY};
use crate::stream::{Mode, Status, StreamWorker};
use crate::theme::{self, c, r};
use crate::viewer::{self, Viewer};
use crate::widgets::{self, idn};
use chrono::{Datelike, Days, Local, NaiveDate};
use eframe::egui::{self, Align2, Color32, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::HashSet;
use uuid::Uuid;

/// Salto de los botones y las flechas.
const STEP: u32 = 30;
/// Al abrir un canal sin hora pedida, se empieza este rato antes del final de lo grabado.
const TAIL: u32 = 300;
/// Velocidades de reproducción.
const SPEEDS: [u32; 5] = [1, 2, 4, 8, 16];
/// Acelerando se descarga como mucho este tramo cada vez: el grabador rechaza rangos largos.
const FAST_CHUNK: u32 = 3_600;
/// Pasos de los botones de zoom de la línea de tiempo, en segundos visibles.
const SPANS: [u32; 10] = [DAY, 43_200, 21_600, 7_200, 3_600, 1_800, 600, 300, 120, 60];
const MIN_SPAN: f32 = 60.0;

/// Nuevo borde izquierdo y ancho (en segundos) al ampliar `factor` veces dejando fijo el punto que
/// está en la fracción `anchor` del ancho.
fn zoom_view(view: f32, span: f32, factor: f32, anchor: f32) -> (f32, f32) {
    let new = (span / factor).clamp(MIN_SPAN, DAY as f32);
    ((view + anchor * (span - new)).clamp(0.0, DAY as f32 - new), new)
}

fn next_span(span: f32, closer: bool) -> f32 {
    let found = if closer { SPANS.iter().find(|s| (**s as f32) < span - 0.5) } else { SPANS.iter().rev().find(|s| **s as f32 > span + 0.5) };
    found.map_or(if closer { MIN_SPAN } else { DAY as f32 }, |s| *s as f32)
}

/// Separación entre marcas de hora para que las etiquetas no se pisen.
fn tick_step(span: f32, width: f32) -> u32 {
    const STEPS: [u32; 15] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1_800, 3_600, 7_200, 14_400];
    STEPS.into_iter().find(|s| *s as f32 / span * width >= 72.0).unwrap_or(21_600)
}

/// Ancho visible de la línea de tiempo: `24 h`, `1 h 30 min`, `2 min`…
fn span_label(span: f32) -> String {
    let s = span.round() as u32;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    match (h, m, s) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

enum Search {
    Idle,
    Loading,
    Done(Vec<Segment>),
    Failed(String),
}

pub struct Playback {
    channel: Option<Uuid>,
    date: NaiveDate,
    search: Search,
    /// Búsqueda vigente; las respuestas anteriores se descartan.
    query: u64,
    /// Instante a reproducir cuando llegue la búsqueda.
    wanted: Option<u32>,
    worker: Option<StreamWorker>,
    texture: Option<(u64, egui::TextureHandle)>,
    /// Zoom y detección de personas, como en pantalla completa.
    viewer: Viewer,
    /// Grabadores desplegados en la lista.
    open: HashSet<Uuid>,
    /// Segundo del día en que empezó el flujo; sin flujo, la posición guardada.
    from: u32,
    until: u32,
    playing: bool,
    speed: u32,
    /// Segundos visibles en la línea de tiempo y segundo de su borde izquierdo.
    span: f32,
    view: f32,
    last_pos: u32,
    /// Tramo marcado para exportar (segundos del día); `None`: sin recortar.
    clip: Option<(u32, u32)>,
    /// Exportación en marcha o terminada sin cerrar; sigue aunque se cambie de cámara o de pestaña.
    export: Option<Export>,
    /// Ya se avisó de cómo acabó.
    announced: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Self { channel: None, date: Local::now().date_naive(), search: Search::Idle, query: 0, wanted: None, worker: None, texture: None, viewer: Viewer::default(), open: HashSet::new(), from: 0, until: DAY, playing: true, speed: 1, span: DAY as f32, view: 0.0, last_pos: 0, clip: None, export: None, announced: false }
    }
}

impl Playback {
    fn position(&self) -> u32 {
        // En pausa la posición no avanza aunque haya un flujo trayendo el fotograma.
        let played = self.worker.as_ref().filter(|_| self.playing).map_or(0.0, |w| w.played());
        (self.from + played as u32).min(self.until.max(self.from)).min(DAY)
    }

    /// Cierra el flujo conservando la posición y la última imagen.
    fn halt(&mut self) {
        self.from = self.position();
        self.worker = None;
    }

    fn center(&mut self, t: u32) {
        self.view = (t as f32 - self.span / 2.0).clamp(0.0, DAY as f32 - self.span);
    }

    /// Un paso de zoom de la línea de tiempo, alrededor del cabezal si está a la vista.
    fn zoom_timeline(&mut self, closer: bool) {
        let head = (self.position() as f32 - self.view) / self.span;
        let anchor = if (0.0..=1.0).contains(&head) { head } else { 0.5 };
        let new = next_span(self.span, closer);
        (self.view, self.span) = zoom_view(self.view, self.span, self.span / new, anchor);
    }

    fn segments(&self) -> &[Segment] {
        match &self.search {
            Search::Done(s) => s,
            _ => &[],
        }
    }
}

fn date_label(d: NaiveDate) -> String {
    const DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
    const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    format!("{} {} {} {}", DAYS[d.weekday().num_days_from_monday() as usize], d.day(), MONTHS[d.month0() as usize], d.year())
}

impl App {
    pub fn can_play_recordings(&self, host_id: Uuid) -> bool {
        self.store.hosts.iter().any(|h| h.id == host_id && recordings::supported(h))
    }

    /// Va a «Grabaciones» con ese canal.
    pub fn open_recordings(&mut self, channel: Uuid) {
        self.tab = Tab::Recordings;
        self.fullscreen = None;
        if let Some(a) = self.store.all_channels().into_iter().find(|a| a.id == channel) {
            self.playback.open.insert(a.host_id);
        }
        self.select_recording(channel);
    }

    fn select_recording(&mut self, channel: Uuid) {
        let p = &mut self.playback;
        if p.channel == Some(channel) {
            return;
        }
        // Al cambiar de cámara se mantiene la hora, para comparar.
        let keep = p.channel.is_some().then(|| p.position());
        p.channel = Some(channel);
        p.clip = None;
        p.texture = None;
        p.viewer.reset_zoom();
        p.playing = true;
        self.search_recordings(keep);
    }

    fn set_recording_date(&mut self, date: NaiveDate) {
        if date > Local::now().date_naive() || date == self.playback.date {
            return;
        }
        let keep = self.playback.position();
        self.playback.date = date;
        self.playback.clip = None;
        self.playback.texture = None;
        self.search_recordings(Some(keep));
    }

    fn search_recordings(&mut self, wanted: Option<u32>) {
        let p = &mut self.playback;
        p.worker = None;
        p.wanted = wanted;
        p.query += 1;
        let (query, date) = (p.query, p.date);
        let found = self.store.all_channels().into_iter().find(|a| Some(a.id) == p.channel);
        let Some(ch) = found else {
            p.search = Search::Idle;
            return;
        };
        let Some(host) = self.store.hosts.iter().find(|h| h.id == ch.host_id).cloned() else { return };
        p.search = Search::Loading;
        let (tx, ctx, log) = (self.bg_tx.clone(), self.ctx.clone(), self.log.clone());
        std::thread::spawn(move || {
            let result = recordings::search(&host, ch.channel_number, date, &log);
            let _ = tx.send(Bg::Recordings(query, result));
            ctx.request_repaint();
        });
    }

    pub fn recordings_found(&mut self, query: u64, result: Result<Vec<Segment>, String>) {
        let p = &mut self.playback;
        if query != p.query {
            return;
        }
        match result {
            Err(e) => {
                self.log.error(format!("Grabaciones: {e}"));
                p.search = Search::Failed(e);
            }
            Ok(list) => {
                let blocks = recordings::blocks(&list);
                p.search = Search::Done(list);
                let Some(&(start, end)) = blocks.last() else { return };
                let latest = end.saturating_sub(TAIL).max(start);
                let t = p.wanted.take().filter(|t| recordings::resolve(&blocks, *t).is_some()).unwrap_or(latest);
                p.from = recordings::resolve(&blocks, t).map_or(t, |r| r.0);
                p.center(p.from);
                p.last_pos = p.from;
                self.go_to(t);
            }
        }
    }

    /// Reproduce desde el segundo `t` (o desde el siguiente tramo grabado).
    fn seek(&mut self, t: u32) {
        let blocks = recordings::blocks(self.playback.segments());
        let Some((from, until)) = recordings::resolve(&blocks, t) else {
            if !blocks.is_empty() {
                self.toast(ToastKind::Info, format!("No hay grabación después de las {}", clock(t.min(DAY - 1))), false);
            }
            self.playback.halt();
            self.playback.playing = false;
            return;
        };
        let Some(ch) = self.store.all_channels().into_iter().find(|a| Some(a.id) == self.playback.channel) else { return };
        let Some(host) = self.store.hosts.iter().find(|h| h.id == ch.host_id) else { return };
        // El fotograma de un salto en pausa se pide por RTSP, que empieza justo en ese instante.
        let speed = if self.playback.playing { self.playback.speed } else { 1 };
        let (until, url) = if speed > 1 {
            let until = until.min(from + FAST_CHUNK);
            (until, recordings::download_url(host, ch.channel_number, self.playback.date, from, until))
        } else {
            (until, recordings::playback_url(host, ch.channel_number, self.playback.date, from, until))
        };
        let worker = StreamWorker::spawn_url(format!("Grabación · {}", ch.display_name()), url, Mode::Playback(speed), self.log.clone(), self.ctx.clone());
        let p = &mut self.playback;
        p.from = from;
        p.until = until;
        p.playing = true;
        p.worker = Some(worker);
        // El flujo nuevo numera sus frames desde cero.
        if let Some(t) = &mut p.texture {
            t.0 = 0;
        }
    }

    /// Una vez por frame: arranca o suelta el flujo según la vista, encadena tramos y sube la imagen.
    pub fn playback_tick(&mut self) {
        self.announce_export();
        let visible = self.tab == Tab::Recordings && self.fullscreen.is_none();
        if !visible {
            if self.playback.worker.is_some() {
                self.playback.halt();
            }
            return;
        }
        let p = &mut self.playback;
        let Some(w) = &p.worker else {
            // De vuelta en la pestaña se retoma donde quedó.
            if p.playing && !p.segments().is_empty() {
                let t = p.from;
                self.seek(t);
            }
            return;
        };
        if let Some(f) = w.frame().filter(|_| p.texture.as_ref().map(|t| t.0) != Some(w.seq())) {
            p.viewer.feed(&f, self.store.layout.fit, &self.ctx);
            let img = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
            match &mut p.texture {
                Some((seq, tex)) => {
                    tex.set(img, egui::TextureOptions::LINEAR);
                    *seq = w.seq();
                }
                None => p.texture = Some((w.seq(), self.ctx.load_texture("playback", img, egui::TextureOptions::LINEAR))),
            }
        }
        if !p.playing {
            // Vista previa de un salto en pausa: con el primer fotograma basta.
            if p.texture.as_ref().is_some_and(|t| t.0 > 0) {
                p.worker = None;
            }
            return;
        }
        let Some(w) = &p.worker else { return };
        let (pos, ended) = (p.position(), w.status() == Status::Ended);
        // La vista sigue al cabezal cuando este se sale (no si el usuario la desplazó).
        let inside = |t: u32| (t as f32) >= p.view && (t as f32) <= p.view + p.span;
        if inside(p.last_pos) && !inside(pos) {
            p.view = (pos as f32 - p.span * 0.1).clamp(0.0, DAY as f32 - p.span);
        }
        p.last_pos = pos;
        // Acelerando, la descarga puede acabar unos segundos antes del final pedido.
        let done = pos + 1 >= p.until || ended && p.speed > 1 && p.until - pos <= 5 * p.speed;
        if done {
            // Siguiente trozo del mismo bloque o, si este se acabó, el siguiente bloque.
            let next = p.until;
            self.seek(next);
        } else if ended {
            // Corte antes de tiempo: se retoma desde donde iba.
            self.seek(pos);
        }
    }

    fn toggle_play(&mut self) {
        if self.playback.playing {
            self.playback.halt(); // antes de marcar la pausa: guarda por dónde iba
            self.playback.playing = false;
        } else {
            let t = self.playback.from;
            self.playback.worker = None;
            self.playback.playing = true;
            self.seek(t);
        }
    }

    fn set_speed(&mut self, speed: u32) {
        let restart = self.playback.playing && self.playback.worker.is_some();
        if restart {
            self.playback.halt(); // antes de cambiarla: guarda por dónde iba
        }
        self.playback.speed = speed;
        if restart {
            let t = self.playback.from;
            self.seek(t);
        }
    }

    fn jump(&mut self, forward: bool) {
        let pos = self.playback.position();
        let t = if forward { pos + STEP } else { pos.saturating_sub(STEP) };
        self.go_to(t);
    }

    /// Salta a `t` sin cambiar entre reproducción y pausa.
    fn go_to(&mut self, t: u32) {
        let playing = self.playback.playing;
        self.playback.viewer.forget_detections();
        self.seek(t);
        // En pausa el flujo se abre solo para traer el fotograma (ver `playback_tick`).
        self.playback.playing &= playing;
    }

    /// Pone el inicio o el fin del clip en la posición actual.
    /// `false` si no hay grabación donde marcar (y ya se ha avisado).
    fn mark_clip(&mut self, start: bool) -> bool {
        let blocks = recordings::blocks(self.playback.segments());
        let t = self.playback.position();
        match recordings::mark(&blocks, self.playback.clip, t, start) {
            Some(clip) => {
                self.playback.clip = Some(clip);
                true
            }
            None => {
                self.toast(ToastKind::Info, format!("No hay grabación a las {}", clock(t.min(DAY - 1))), false);
                false
            }
        }
    }

    /// Abre el recorte con un minuto desde la posición actual, o lo cierra.
    fn toggle_clip(&mut self) {
        if self.playback.clip.take().is_none() {
            self.mark_clip(true);
        }
    }

    fn start_export(&mut self) {
        let p = &self.playback;
        let Some((from, to)) = p.clip else { return };
        let Some(ch) = self.store.all_channels().into_iter().find(|a| Some(a.id) == p.channel) else { return };
        let Some(host) = self.store.hosts.iter().find(|h| h.id == ch.host_id) else { return };
        let source = export::dav_source(recordings::download_url(host, ch.channel_number, p.date, from, to));
        let target = export::clip_path(&export::clips_dir(), &ch.display_name(), p.date, from, to);
        let ctx = self.ctx.clone();
        self.playback.export = Some(Export::spawn(source, target, to - from, self.log.clone(), move || ctx.request_repaint()));
        self.playback.announced = false;
    }

    fn announce_export(&mut self) {
        if self.playback.announced {
            return;
        }
        let wanted = self.playback.clip.map(|(a, b)| b - a);
        match self.playback.export.as_ref().map(Export::state) {
            Some(export::State::Done(path, got)) => {
                self.log.info(format!("Clip guardado ({got} s): {}", path.display()));
                // El grabador puede cortar la descarga: se dice en vez de darlo por completo.
                let short = wanted.is_some_and(|w| got + 5 < w);
                let text = if short { format!("Clip guardado, pero incompleto: {}", span_label(got as f32)) } else { "Clip guardado".into() };
                self.toast(if short { ToastKind::Info } else { ToastKind::Success }, text, false);
            }
            Some(export::State::Failed(e)) => {
                self.log.error(format!("Exportar clip: {e}"));
                self.toast(ToastKind::Error, format!("No se pudo exportar: {e}"), true);
            }
            _ => return,
        }
        self.playback.announced = true;
    }

    /// Fila de recorte: marcas, guardar y el avance o resultado de la exportación.
    fn clip_row(&mut self, ui: &mut egui::Ui) {
        let state = self.playback.export.as_ref().map(Export::state);
        if state.is_none() && self.playback.clip.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            let text = |ui: &mut egui::Ui, t: String, color: Color32| {
                ui.add(egui::Label::new(RichText::new(t).font(theme::font_mono()).color(color)).truncate());
            };
            match state {
                Some(export::State::Running(done)) => {
                    widgets::spinner(ui, 16.0, c::CONNECTING);
                    text(ui, format!("Exportando clip  {:.0} %", done * 100.0), c::TEXT);
                    if widgets::ghost(ui, None, "Cancelar").clicked() {
                        self.playback.export = None;
                    }
                }
                Some(export::State::Done(path, _)) => {
                    if widgets::secondary(ui, Some(Icon::Drive), "Mostrar en carpeta").clicked() {
                        export::reveal(&path);
                    }
                    if widgets::icon_button(ui, Icon::Close, "Cerrar").clicked() {
                        self.playback.export = None;
                    }
                    text(ui, path.file_name().unwrap_or_default().to_string_lossy().into_owned(), c::TEXT2);
                }
                Some(export::State::Failed(e)) => {
                    if widgets::icon_button(ui, Icon::Close, "Cerrar").clicked() {
                        self.playback.export = None;
                    }
                    text(ui, e, c::ERROR);
                }
                None => {
                    let Some((from, to)) = self.playback.clip else { return };
                    if widgets::secondary(ui, None, &format!("Inicio  {}", clock(from))).on_hover_text("Poner el inicio en la posición actual  (I)").clicked() {
                        self.mark_clip(true);
                    }
                    if widgets::secondary(ui, None, &format!("Fin  {}", clock(to))).on_hover_text("Poner el fin en la posición actual  (O)").clicked() {
                        self.mark_clip(false);
                    }
                    text(ui, span_label((to - from) as f32), c::TEXT2);
                    if widgets::primary(ui, Some(Icon::Check), "Guardar MP4").clicked() {
                        self.start_export();
                    }
                    if widgets::icon_button(ui, Icon::Close, "Descartar el recorte").clicked() {
                        self.playback.clip = None;
                    }
                }
            }
        });
    }

    pub fn recordings_ui(&mut self, ui: &mut egui::Ui) {
        let hosts: Vec<Host> = self.store.hosts.iter().filter(|h| recordings::supported(h)).cloned().collect();
        if hosts.is_empty() {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(c::BASE)).show(ui, |ui| {
                ui.add_space(96.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Sin grabaciones disponibles").font(theme::font_display()).color(c::TEXT));
                    widgets::muted(ui, "La reproducción funciona con grabadores Dahua. Añade uno en Dispositivos.");
                });
            });
            return;
        }
        self.recording_keys(ui.ctx());
        let channels = self.store.all_channels();
        egui::Panel::left("rec-hosts").exact_size(240.0).frame(egui::Frame::new().fill(c::PANEL).inner_margin(egui::Margin::same(12))).show(ui, |ui| {
            self.recording_hosts(ui, &hosts, &channels);
        });
        egui::Panel::bottom("rec-controls").frame(egui::Frame::new().fill(c::PANEL).inner_margin(egui::Margin::symmetric(16, 10))).show(ui, |ui| {
            self.recording_controls(ui);
            self.clip_row(ui);
            self.timeline(ui);
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(c::BASE).inner_margin(egui::Margin::same(8))).show(ui, |ui| {
            let name = channels.iter().find(|a| Some(a.id) == self.playback.channel).map(|a| a.channel_name.clone()).unwrap_or_default();
            self.recording_video(ui, &name);
        });
    }

    /// Grabadores que permiten reproducir; cada uno despliega sus canales.
    fn recording_hosts(&mut self, ui: &mut egui::Ui, hosts: &[Host], channels: &[ActiveChannel]) {
        let mut pick = None;
        widgets::overline(ui, "Grabadores");
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for host in hosts {
                let own: Vec<&ActiveChannel> = channels.iter().filter(|a| a.host_id == host.id).collect();
                let open = self.playback.open.contains(&host.id);
                let (hr, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
                let h = anim::toggle(ui.ctx(), resp.id.with("hover"), resp.hovered(), anim::INSTANT);
                if h > 0.0 {
                    ui.painter().rect_filled(hr, r::MD, c::RAISED.gamma_multiply(h));
                }
                let t = anim::toggle(ui.ctx(), idn(("rec-caret", host.id)), open, anim::FAST);
                let caret = Pos2::new(hr.min.x + 14.0, hr.min.y + 14.0);
                icons::paint(ui.painter(), Icon::CaretRight, caret, 12.0, c::TEXT2.gamma_multiply(1.0 - t));
                icons::paint(ui.painter(), Icon::CaretDown, caret, 12.0, c::TEXT2.gamma_multiply(t));
                icons::paint(ui.painter(), Icon::Drive, Pos2::new(hr.min.x + 34.0, hr.min.y + 14.0), 16.0, c::TEXT2);
                let name = truncated(ui.painter(), &host.name, theme::font_strong(), c::TEXT, hr.width() - 56.0);
                ui.painter().galley(Pos2::new(hr.min.x + 48.0, hr.min.y + 14.0 - name.size().y / 2.0), name, c::TEXT);
                let addr = if host.via_serial().is_some() { host.address() } else { host.host.clone() };
                let sub = format!("{addr} · {} {}", own.len(), if own.len() == 1 { "canal" } else { "canales" });
                ui.painter().text(Pos2::new(hr.min.x + 48.0, hr.min.y + 29.0), Align2::LEFT_CENTER, sub, theme::font_mono_small(), c::TEXT2);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.on_hover_text(&host.name).clicked() && !self.playback.open.remove(&host.id) {
                    self.playback.open.insert(host.id);
                }
                // El grupo se pliega y despliega con altura animada.
                let mut body = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), idn(("rec-group", host.id)), open);
                body.set_open(open);
                body.show_body_unindented(ui, |ui| {
                    for ch in own {
                        let (rc, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                        let on = self.playback.channel == Some(ch.id);
                        if on || resp.hovered() {
                            ui.painter().rect_filled(rc, r::MD, if on { c::tint(c::ACCENT, 14) } else { c::RAISED });
                        }
                        icons::paint(ui.painter(), Icon::Camera, Pos2::new(rc.min.x + 34.0, rc.center().y), 14.0, if on { c::ACCENT } else { c::TEXT2 });
                        let name = truncated(ui.painter(), &ch.channel_name, theme::font_body(), c::TEXT, rc.width() - 100.0);
                        ui.painter().galley(Pos2::new(rc.min.x + 48.0, rc.center().y - name.size().y / 2.0), name, c::TEXT);
                        ui.painter().text(Pos2::new(rc.max.x - 8.0, rc.center().y), Align2::RIGHT_CENTER, format!("CH {:02}", ch.channel_number), theme::font_mono_small(), c::TEXT2);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            pick = Some(ch.id);
                        }
                    }
                });
            }
        });
        if let Some(id) = pick {
            self.select_recording(id);
        }
    }

    fn recording_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.form.is_some() || self.confirm_delete.is_some() {
            return;
        }
        // Con zoom, las flechas desplazan en vez de saltar.
        if let Some((used, text)) = self.playback.viewer.keys(ctx) {
            self.shortcut(used, text);
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Space) {
            self.toggle_play();
            self.shortcut("Espacio", if self.playback.playing { "Reproduciendo" } else { "En pausa" });
        }
        if key(Key::ArrowLeft) {
            self.jump(false);
            self.shortcut("←", format!("Atrás {STEP} s"));
        }
        if key(Key::ArrowRight) {
            self.jump(true);
            self.shortcut("→", format!("Adelante {STEP} s"));
        }
        if key(Key::ArrowUp) {
            self.playback.zoom_timeline(true);
            self.shortcut("↑", "Línea de tiempo ampliada");
        }
        if key(Key::ArrowDown) {
            self.playback.zoom_timeline(false);
            self.shortcut("↓", "Línea de tiempo reducida");
        }
        if !self.playback.segments().is_empty() {
            if key(Key::I) && self.mark_clip(true) {
                self.shortcut("I", "Inicio del recorte marcado");
            }
            if key(Key::O) && self.mark_clip(false) {
                self.shortcut("O", "Fin del recorte marcado");
            }
        }
    }

    fn recording_video(&mut self, ui: &mut egui::Ui, name: &str) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, r::MD, Color32::BLACK);
        let tex = self.playback.texture.as_ref().map(|t| t.1.clone());
        if let Some(tex) = &tex {
            let sz = tex.size_vec2();
            let scene = viewer::Scene { id: idn(("rec-img", self.playback.channel)), tex, aspect: crate::model::display_aspect(sz.x, sz.y), fit: self.store.layout.fit, radius: 6, minimap: Some(64.0) };
            self.playback.viewer.show(ui, rect, &resp, scene);
        }
        let p = &self.playback;
        let center = rect.center();
        let message = |text: &str, color: Color32| {
            let g = truncated(&painter, text, theme::font_body(), color, rect.width() - 48.0);
            let at = center - g.size() / 2.0;
            painter.rect_filled(Rect::from_min_size(at, g.size()).expand(10.0), r::MD, c::PLATE_S);
            painter.galley(at, g, color);
        };
        let mut retry = false;
        match &p.search {
            Search::Idle => message("Elige un grabador y un canal", c::TEXT2),
            Search::Loading => widgets::paint_spinner(ui, center, 28.0, c::CONNECTING),
            Search::Failed(e) => {
                message(e, c::ERROR);
                let b = Rect::from_center_size(center + Vec2::new(0.0, 44.0), Vec2::new(96.0, 28.0));
                retry = ui.put(b, |ui: &mut egui::Ui| widgets::secondary(ui, Some(Icon::Refresh), "Reintentar")).clicked();
            }
            Search::Done(s) if s.is_empty() => message("No hay grabaciones este día", c::TEXT2),
            Search::Done(_) => match p.worker.as_ref().map(|w| w.status()) {
                Some(Status::Connecting) => widgets::paint_spinner(ui, center, 28.0, c::CONNECTING),
                Some(Status::Failed(m)) => message(&m, c::ERROR),
                _ => {}
            },
        }
        // Nombre, fecha y hora sobre el video.
        if p.channel.is_some() {
            let mut text = format!("{name}  ·  {}  ·  {}", date_label(p.date), clock(p.position().min(DAY - 1)));
            if p.speed > 1 {
                text += &format!("  ·  {}×", p.speed);
            }
            let g = truncated(&painter, &text, theme::font_video(), Color32::WHITE, rect.width() - 40.0);
            let plate = Rect::from_min_size(rect.min + Vec2::splat(10.0), g.size() + Vec2::new(16.0, 8.0));
            painter.rect_filled(plate, r::SM, c::PLATE);
            painter.galley(plate.min + Vec2::new(8.0, 4.0), g, Color32::WHITE);
        }
        let paused = !p.playing;
        if resp.clicked() && !p.segments().is_empty() {
            self.toggle_play();
        }
        if tex.is_some() {
            // Barra del visor, como en pantalla completa; en pausa se queda a la vista.
            let id = idn("rec-bar");
            let alpha = viewer::bar_alpha(ui.ctx(), id, self.last_pointer_move.elapsed(), paused);
            viewer::floating_bar(ui.ctx(), id, rect.center_bottom() - Vec2::new(0.0, 12.0), egui::Order::Middle, alpha, |ui| self.playback.viewer.controls(ui));
        }
        if retry {
            let t = self.playback.wanted;
            self.search_recordings(t);
        }
    }

    fn recording_controls(&mut self, ui: &mut egui::Ui) {
        let today = Local::now().date_naive();
        let date = self.playback.date;
        let has = !self.playback.segments().is_empty();
        let mut new_date = None;
        // En ventanas estrechas el zoom de la línea de tiempo pasa a una segunda fila.
        let wide = ui.available_width() >= 1_000.0;
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            if widgets::icon_button(ui, Icon::CaretLeft, "Día anterior").clicked() {
                new_date = date.checked_sub_days(Days::new(1));
            }
            let (rc, _) = ui.allocate_exact_size(Vec2::new(124.0, 28.0), Sense::hover());
            ui.painter().text(rc.center(), Align2::CENTER_CENTER, date_label(date), theme::font_strong(), c::TEXT);
            ui.add_enabled_ui(date < today, |ui| {
                if widgets::icon_button(ui, Icon::CaretRight, "Día siguiente").clicked() {
                    new_date = date.checked_add_days(Days::new(1));
                }
                if widgets::small(ui, None, "Hoy").clicked() {
                    new_date = Some(today);
                }
            });
            if widgets::icon_button(ui, Icon::Refresh, "Volver a buscar grabaciones").clicked() {
                let t = self.playback.position();
                self.search_recordings(Some(t));
            }
            ui.add_space(24.0);
            ui.add_enabled_ui(has, |ui| {
                if widgets::ghost(ui, None, "−30 s").on_hover_text("Atrás 30 s  (←)").clicked() {
                    self.jump(false);
                }
                let (icon, label) = if self.playback.playing { (Icon::Pause, "Pausa") } else { (Icon::Play, "Reproducir") };
                if widgets::primary(ui, Some(icon), label).on_hover_text("Espacio").clicked() {
                    self.toggle_play();
                }
                if widgets::ghost(ui, None, "+30 s").on_hover_text("Adelante 30 s  (→)").clicked() {
                    self.jump(true);
                }
            });
            ui.add_space(12.0);
            let mut speed = self.playback.speed;
            let labels = SPEEDS.map(|s| format!("{s}×"));
            let options: [(u32, &str, Option<Color32>); 5] = std::array::from_fn(|i| (SPEEDS[i], labels[i].as_str(), None));
            if widgets::segmented(ui, idn("rec-speed"), &mut speed, &options, false) {
                self.set_speed(speed);
            }
            if wide {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.timeline_zoom(ui);
                    self.clip_button(ui);
                });
            }
        });
        if !wide {
            ui.horizontal(|ui| {
                self.timeline_zoom(ui);
                self.clip_button(ui);
            });
        }
        if let Some(d) = new_date {
            self.set_recording_date(d);
        }
    }

    fn clip_button(&mut self, ui: &mut egui::Ui) {
        let free = !self.playback.segments().is_empty() && self.playback.export.is_none();
        ui.add_enabled_ui(free, |ui| {
            if widgets::ghost(ui, None, "Recortar").on_hover_text("Marcar un tramo y guardarlo en MP4  (I / O)").clicked() {
                self.toggle_clip();
            }
        });
    }

    /// `−  1 h  +`: cuánto abarca la línea de tiempo.
    fn timeline_zoom(&mut self, ui: &mut egui::Ui) {
        ui.allocate_ui_with_layout(Vec2::new(164.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if widgets::icon_button(ui, Icon::Minus, "Ver más tiempo  (↓)").clicked() {
                self.playback.zoom_timeline(false);
            }
            let label = RichText::new(span_label(self.playback.span)).font(theme::font_mono()).color(c::TEXT);
            let resp = ui.add_sized([88.0, 28.0], egui::Label::new(label).selectable(false).sense(Sense::click()));
            if resp.on_hover_text("Ver el día entero\nEn la línea de tiempo: rueda o pellizco para ampliar").clicked() {
                self.playback.span = DAY as f32;
                self.playback.view = 0.0;
            }
            if widgets::icon_button(ui, Icon::Plus, "Ampliar la línea de tiempo  (↑)").clicked() {
                self.playback.zoom_timeline(true);
            }
        });
    }

    /// Línea de tiempo: tramos grabados y cabezal; clic o arrastre salta, la rueda o el pellizco
    /// amplían alrededor del cursor y el desplazamiento horizontal la recorre.
    fn timeline(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::click_and_drag());
        let track = Rect::from_min_max(rect.min + Vec2::new(0.0, 6.0), Pos2::new(rect.max.x, rect.max.y - 16.0));
        let hover = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
        let p = &mut self.playback;
        if resp.hovered() {
            let (pinch, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            let vertical = scroll.y.abs() > scroll.x.abs();
            let factor = if pinch != 1.0 { pinch } else if vertical { (scroll.y * 0.006).exp() } else { 1.0 };
            if let Some(q) = hover.filter(|_| factor != 1.0) {
                let anchor = ((q.x - track.min.x) / track.width()).clamp(0.0, 1.0);
                (p.view, p.span) = zoom_view(p.view, p.span, factor, anchor);
            } else if !vertical {
                p.view = (p.view - scroll.x / track.width() * p.span).clamp(0.0, DAY as f32 - p.span);
            }
        }
        let (view, span) = (p.view, p.span);
        let x = |t: f32| track.min.x + (t - view) / span * track.width();
        let time_at = |px: f32| (view + (px - track.min.x) / track.width() * span).clamp(0.0, (DAY - 1) as f32) as u32;
        let painter = ui.painter_at(rect);
        painter.rect_filled(track, r::SM, c::BASE);
        let clip = ui.painter_at(track);
        for s in p.segments() {
            let sr = Rect::from_min_max(Pos2::new(x(s.start as f32), track.min.y), Pos2::new(x(s.end as f32), track.max.y));
            clip.rect_filled(sr, 0.0, c::tint(if s.event { c::WARNING } else { c::ACCENT }, 45));
        }
        let step = tick_step(span, track.width());
        let mut t = (view as u32 / step) * step;
        while t as f32 <= view + span {
            let tx = x(t as f32);
            if tx >= track.min.x {
                painter.line_segment([Pos2::new(tx, track.max.y - 5.0), Pos2::new(tx, track.max.y)], Stroke::new(1.0, c::B_STRONG));
                let align = if t == 0 { Align2::LEFT_TOP } else if t >= DAY { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
                // Una marca pegada a un borde va sin etiqueta para no salir cortada (salvo 00:00 y 24:00).
                let room = if step < 60 { 30.0 } else { 20.0 };
                if t == 0 || t >= DAY || (track.min.x + room..=track.max.x - room).contains(&tx) {
                    let label = if step < 60 { clock(t) } else { format!("{:02}:{:02}", t / 3600, t / 60 % 60) };
                    painter.text(Pos2::new(tx, track.max.y + 3.0), align, label, theme::font_mono_small(), c::TEXT2);
                }
            }
            t += step;
        }
        painter.rect_stroke(track, r::SM, Stroke::new(1.0, c::B_DEFAULT), StrokeKind::Inside);
        // El tramo marcado para exportar.
        if let Some((from, to)) = p.clip {
            let sel = Rect::from_min_max(Pos2::new(x(from as f32), track.min.y), Pos2::new(x(to as f32).max(x(from as f32) + 2.0), track.max.y));
            clip.rect(sel, 0.0, c::tint(c::WHITE, 18), Stroke::new(2.0, c::WHITE), StrokeKind::Inside);
        }
        let pos = p.position();
        let dragging = resp.dragged().then(|| resp.interact_pointer_pos()).flatten().map(|q| time_at(q.x));
        let head = dragging.unwrap_or(pos);
        if !p.segments().is_empty() {
            let hx = x(head as f32);
            if (track.min.x..=track.max.x).contains(&hx) {
                painter.line_segment([Pos2::new(hx, rect.min.y), Pos2::new(hx, track.max.y)], Stroke::new(2.0, c::WHITE));
                painter.circle_filled(Pos2::new(hx, rect.min.y + 4.0), 4.0, c::WHITE);
            }
        }
        if let Some(q) = hover {
            let label = clock(time_at(q.x));
            let w = widgets::text_width(ui, &label, &theme::font_mono_small()) + 12.0;
            let cx = q.x.clamp(track.min.x + w / 2.0, track.max.x - w / 2.0);
            painter.line_segment([Pos2::new(q.x, track.min.y), Pos2::new(q.x, track.max.y)], Stroke::new(1.0, c::TEXT2));
            let plate = Rect::from_center_size(Pos2::new(cx, track.center().y), Vec2::new(w, 18.0));
            painter.rect_filled(plate, r::SM, c::PLATE_S);
            painter.text(plate.center(), Align2::CENTER_CENTER, label, theme::font_mono_small(), c::WHITE);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() || resp.drag_stopped() {
            if let Some(q) = resp.interact_pointer_pos() {
                self.go_to(time_at(q.x));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_zoom_keeps_the_anchor() {
        let day = DAY as f32;
        let (view, span) = zoom_view(0.0, day, 4.0, 0.5);
        assert_eq!((view, span), (32_400.0, 21_600.0));
        // El instante bajo el cursor no se mueve.
        let (v2, s2) = zoom_view(view, span, 2.0, 0.25);
        assert_eq!(v2 + 0.25 * s2, view + 0.25 * span);
        assert_eq!(zoom_view(v2, s2, 1e6, 0.5).1, MIN_SPAN);
        assert_eq!(zoom_view(v2, s2, 1e-6, 0.5), (0.0, day));
        assert_eq!((next_span(day, true), next_span(5_000.0, true), next_span(5_000.0, false)), (43_200.0, 3_600.0, 7_200.0));
        assert_eq!((next_span(MIN_SPAN, true), next_span(day, false)), (MIN_SPAN, day));
        assert_eq!((tick_step(day, 1_150.0), tick_step(60.0, 1_150.0)), (7_200, 5));
        assert_eq!((span_label(day), span_label(5_400.0), span_label(90.0)), ("24 h".into(), "1 h 30 min".into(), "1 min 30 s".into()));
    }
}
