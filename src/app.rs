use crate::anim;
use crate::detect::PersonDetector;
use crate::discovery::{self, Discovered};
use crate::icons::Icon;
use crate::log::{EventLog, Level};
use crate::model::*;
use crate::snapshots::Snapshots;
use crate::store::Store;
use crate::stream::{Mode, Source, Status, StreamWorker};
use crate::theme::{self, c, r};
use crate::viewer::Viewer;
use crate::widgets::{self, idn, State};
use eframe::egui::{self, Align2, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Live,
    Devices,
    Recordings,
}

pub struct Fullscreen {
    pub channel: ActiveChannel,
    pub viewer: Viewer,
    pub pin_ui: bool,
}

#[derive(Default, Clone)]
pub struct HostForm {
    pub existing: bool,
    pub from_discovery: bool,
    pub host: Option<Host>,
    pub port_text: String,
    pub touched: [bool; 3],
    pub show_password: bool,
    pub submitted: bool,
    /// Información obtenida antes de guardar y si hay una consulta en curso.
    pub info: Option<crate::deviceinfo::DeviceInfo>,
    pub probing: bool,
    /// Número de serie escrito, para conectar por P2P y el fallback P2P híbrido.
    pub serial: String,
    /// MAC escrita, para buscar el equipo en la red local (modo híbrido).
    pub mac: String,
    /// Por qué falló la última prueba de conexión.
    pub probe_error: Option<String>,
}

pub struct DiscoveryUi {
    pub rx: mpsc::Receiver<discovery::Msg>,
    pub devices: Vec<Discovered>,
    pub searching: bool,
    /// Credenciales para consultar los equipos encontrados sin guardarlos.
    pub user: String,
    pub pass: String,
    /// IPs con una consulta con credenciales en curso.
    pub pending: HashSet<String>,
}

pub enum Bg {
    /// Tramos grabados de la búsqueda número `.0`.
    Recordings(u64, Result<Vec<crate::recordings::Segment>, String>),
    /// `None`: no hubo conexión.
    Channels(Uuid, Option<(Brand, Vec<Channel>)>),
    Info(Uuid, crate::deviceinfo::DeviceInfo),
    /// Resultado de «Obtener información» en el formulario (antes de guardar).
    Probe(Uuid, crate::deviceinfo::DeviceInfo),
    /// Resultado de consultar con credenciales un equipo del descubrimiento (por IP).
    DiscInfo(String, crate::deviceinfo::DeviceInfo),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Error,
    Success,
    Info,
}

#[derive(Clone)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub shown: Instant,
    pub repeats: u32,
    /// «Ver eventos»
    pub action_events: bool,
    /// Tecla pulsada, si el aviso explica un atajo.
    pub key: Option<String>,
}

impl Toast {
    /// Segundos que dura en pantalla.
    fn life(&self) -> f32 {
        match self.kind {
            _ if self.key.is_some() => 2.5,
            ToastKind::Error => 8.0,
            _ => 4.0,
        }
    }
}

/// Nombre de la tecla de comandos en este sistema.
pub const CMD: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

pub struct EventsUi {
    pub open: bool,
    pub levels: [bool; 3],
    pub filter: String,
}

/// Tiempo fuera de la vista (otra página, pantalla completa) tras el cual se cierra un flujo de la rejilla.
const GRID_TTL: Duration = Duration::from_secs(120);
/// Flujos de la rejilla abiertos a la vez como mucho, contando los ocultos que aún no vencen:
/// cada uno es un ffmpeg. Cabe una página 4×4 más la pantalla completa.
const MAX_STREAMS: usize = 18;
const TOP_BAR_H: f32 = 44.0;

/// De los flujos ocultos, los vistos más recientemente que caben junto a los `used` necesarios.
fn recent_that_fit<T>(mut hidden: Vec<(Instant, T)>, used: usize) -> impl Iterator<Item = T> {
    hidden.sort_by_key(|h| std::cmp::Reverse(h.0));
    hidden.into_iter().take(MAX_STREAMS.saturating_sub(used)).map(|h| h.1)
}

/// Logo «Mosaico» sin el cuerpo del icono; mismas coordenadas que
/// `assets/logo/propuesta-a-mosaico.svg` (la rejilla ocupa 232..792).
fn paint_logo(p: &egui::Painter, rect: egui::Rect) {
    let at = |x: f32, y: f32| rect.min + egui::vec2(x - 232.0, y - 232.0) * (rect.width() / 560.0);
    for (x, y) in [(232.0, 232.0), (232.0, 528.0), (528.0, 528.0)] {
        p.rect_filled(egui::Rect::from_min_max(at(x, y), at(x + 264.0, y + 264.0)), 1.5, c::LOGO_CELL);
    }
    let signal = [(528.0, 232.0), (682.0, 232.0), (792.0, 342.0), (792.0, 496.0), (528.0, 496.0)];
    p.add(egui::Shape::convex_polygon(signal.map(|(x, y)| at(x, y)).to_vec(), c::ACCENT, egui::Stroke::NONE));
    p.circle_filled(at(296.0, 728.0), 1.5, c::LIVE);
}

pub struct App {
    pub ctx: egui::Context,
    pub log: EventLog,
    pub store: Store,
    pub tab: Tab,
    pub players: HashMap<(Uuid, Mode), Arc<StreamWorker>>,
    pub textures: HashMap<(Uuid, Mode), (u64, egui::TextureHandle)>,
    pub snapshots: Snapshots,
    usage: crate::usage::Monitor,
    pub fullscreen: Option<Fullscreen>,
    /// Detección de personas en las celdas de la rejilla; se crea con el primer frame.
    pub grid_detector: Option<PersonDetector>,
    pub grid_detections: bool,
    pub playback: crate::playback::Playback,
    /// Última vez que cada canal de la rejilla estuvo a la vista (para `GRID_TTL`).
    seen: HashMap<Uuid, Instant>,
    pub events: EventsUi,
    pub toasts: Vec<Toast>,
    pub form: Option<HostForm>,
    pub confirm_delete: Option<Uuid>,
    /// Canal que se está renombrando: (host, canal, texto escrito).
    pub renaming: Option<(Uuid, Uuid, String)>,
    /// Hosts marcados para compartir, mientras su diálogo está abierto.
    pub exporting: Option<HashSet<Uuid>>,
    pub importing: Option<crate::share::Import>,
    /// Vista a la que se está poniendo nombre: (la que se renombra, o ninguna si es nueva; texto).
    pub naming_view: Option<(Option<Uuid>, String)>,
    /// Host cuya ventana de información está abierta.
    pub info_view: Option<Uuid>,
    pub discovery: Option<DiscoveryUi>,
    pub bg_tx: mpsc::Sender<Bg>,
    bg_rx: mpsc::Receiver<Bg>,
    update_rx: mpsc::Receiver<crate::update::Update>,
    /// Versión nueva ya instalada, o pendiente de instalar a mano.
    update: Option<crate::update::Update>,
    pub scanning_hosts: HashSet<Uuid>,
    pub info_hosts: HashSet<Uuid>,
    pub search: String,
    pub focus_search: bool,
    pub collapsed: HashSet<Uuid>,
    pub selected_slot: Option<usize>,
    pub kiosk: bool,
    pub last_pointer_move: Instant,
    pub retry: Vec<Uuid>,
    pub show_shortcuts: bool,
    start_hook: Option<String>,
    shot: Option<(String, bool)>,
    started: Instant,
    last_event_time: SystemTime,
    pub events_seen: SystemTime,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let log = EventLog::default();
        let store = Store::load(log.clone());
        let (bg_tx, bg_rx) = mpsc::channel();
        theme::install(&cc.egui_ctx);
        crate::open::attach(&cc.egui_ctx);
        log.info(format!("Iris {} iniciado", crate::update::VERSION));
        let wake = cc.egui_ctx.clone();
        let update_rx = crate::update::start(move || wake.request_repaint());
        Self {
            update_rx,
            update: None,
            ctx: cc.egui_ctx.clone(),
            log,
            store,
            tab: Tab::Live,
            players: HashMap::new(),
            textures: HashMap::new(),
            snapshots: Snapshots::new(crate::store::data_dir().join("snapshots")),
            usage: crate::usage::Monitor::spawn(cc.egui_ctx.clone()),
            fullscreen: None,
            grid_detector: None,
            grid_detections: true,
            playback: Default::default(),
            seen: HashMap::new(),
            events: EventsUi { open: false, levels: [true; 3], filter: String::new() },
            toasts: vec![],
            form: None,
            confirm_delete: None,
            renaming: None,
            exporting: None,
            importing: None,
            naming_view: None,
            info_view: None,
            discovery: None,
            bg_tx,
            bg_rx,
            scanning_hosts: HashSet::new(),
            info_hosts: HashSet::new(),
            search: String::new(),
            focus_search: false,
            collapsed: HashSet::new(),
            selected_slot: None,
            kiosk: false,
            last_pointer_move: Instant::now(),
            retry: vec![],
            show_shortcuts: false,
            start_hook: std::env::var("IRIS_START").ok(),
            shot: std::env::var("IRIS_SHOT").ok().map(|p| (p, false)),
            started: Instant::now(),
            last_event_time: SystemTime::now(),
            events_seen: SystemTime::now(),
        }
    }

    /// Canales colocados en la rejilla, en orden de slot.
    pub fn grid_channels(&self) -> Vec<ActiveChannel> {
        let all = self.store.all_channels();
        self.store.layout.slots.iter().flatten().filter_map(|id| all.iter().find(|c| c.id == *id).cloned()).collect()
    }

    /// Flujo con el que se ve un canal en la rejilla: mientras cambia de calidad, el que ya
    /// tiene imagen.
    pub fn grid_key(&self, id: Uuid) -> (Uuid, Mode) {
        let shown = GRID_MODES.into_iter().find(|m| self.textures.contains_key(&(id, *m)));
        (id, shown.or_else(|| grid_player(&self.players, id)).unwrap_or(Mode::Tile))
    }

    /// La calidad que se está abriendo mientras la celda sigue enseñando la otra.
    pub fn incoming_quality(&self, id: Uuid) -> Option<Mode> {
        let shown = self.grid_key(id).1;
        GRID_MODES.into_iter().find(|m| *m != shown && self.players.get(&(id, *m)).is_some_and(|p| p.seq() == 0 && p.status() == Status::Connecting))
    }

    /// Estado de un canal para los indicadores (solo hay flujo si está en la rejilla o en pantalla completa).
    pub fn channel_state(&self, id: Uuid) -> State {
        match self.players.get(&self.grid_key(id)).map(|w| w.status()) {
            None | Some(Status::Ended) => State::Idle,
            Some(Status::Connecting) => State::Connecting,
            Some(Status::Playing) => State::Live,
            Some(Status::Failed(_)) => State::Error,
        }
    }

    pub fn channel_error(&self, id: Uuid) -> Option<String> {
        match self.players.get(&self.grid_key(id)).map(|w| w.status()) {
            Some(Status::Failed(m)) => Some(m),
            _ => None,
        }
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>, action_events: bool) {
        let text = text.into();
        if let Some(t) = self.toasts.iter_mut().find(|t| t.text == text && t.shown.elapsed() < Duration::from_secs(10)) {
            t.repeats += 1;
            t.shown = Instant::now();
            return;
        }
        self.toasts.insert(0, Toast { kind, text, shown: Instant::now(), repeats: 1, action_events, key: None });
        self.toasts.truncate(3);
    }

    /// Dice qué hizo la tecla: quien la pulsó sin querer se entera. Hay un solo aviso de atajo,
    /// que se actualiza en su sitio.
    pub fn shortcut(&mut self, key: impl Into<String>, text: impl Into<String>) {
        let now = Instant::now();
        let replaced = self.toasts.iter().any(|t| t.key.is_some());
        self.toasts.retain(|t| t.key.is_none());
        // Si ya había uno a la vista, no vuelve a entrar.
        let shown = if replaced { now.checked_sub(Duration::from_secs_f32(anim::BASE)).unwrap_or(now) } else { now };
        self.toasts.insert(0, Toast { kind: ToastKind::Info, text: text.into(), shown, repeats: 1, action_events: false, key: Some(key.into()) });
        self.toasts.truncate(3);
    }

    /// Crea/elimina flujos. Lo que deja de verse (pantalla completa, otra página, Dispositivos)
    /// sigue conectado en pausa durante `GRID_TTL` para volver al instante.
    /// Fuente de flujo en vivo: método híbrido (local por MAC→IP, fallback P2P).
/// `mode` Tile→sub-stream, resto→main. Si no se encuentra el host, `Url` con lo guardado.
fn live_source(&self, c: &ActiveChannel, mode: Mode) -> Source {
    let q = if mode == Mode::Tile { Quality::Sub } else { Quality::Main };
    match self.store.hosts.iter().find(|h| h.id == c.host_id) {
        Some(h) => Source::Hybrid(crate::model::hybrid_target(h, c.channel_number, q, &c.path)),
        None => Source::Url(if mode == Mode::Tile { c.sub_url.clone() } else { c.main_url.clone() }),
    }
}

fn reconcile_streams(&mut self) {
        for id in std::mem::take(&mut self.retry) {
            for mode in GRID_MODES {
                self.players.remove(&(id, mode));
                self.textures.remove(&(id, mode));
            }
        }
        let fs = self.fullscreen.as_ref().map(|f| f.channel.id);
        // Celdas a la vista: las de la página actual, salvo con una cámara en pantalla completa.
        let visible: HashSet<Uuid> = if fs.is_none() && self.tab == Tab::Live { self.store.layout.page_slots().iter().flatten().copied().collect() } else { HashSet::new() };
        let now = Instant::now();
        self.seen.extend(visible.iter().map(|id| (*id, now)));
        // El HD tarda ~4 s en dar su primer frame: mientras tanto el flujo de la rejilla de
        // ese canal sigue decodificando como vista previa.
        let hd_ready = fs.is_some_and(|id| self.players.get(&(id, Mode::Hd)).is_some_and(|p| p.seq() > 0));
        let mut wanted: Vec<(Uuid, Mode, String, Source)> = vec![];
        if let Some(fs) = &self.fullscreen {
            let c = &fs.channel;
            wanted.push((c.id, Mode::Hd, c.display_name(), self.live_source(c, Mode::Hd)));
        }
        let channels = self.grid_channels();
        let page = self.store.layout.page_slots();
        let hd_cells = channels.iter().filter(|c| c.quality == Quality::Main && page.contains(&Some(c.id))).count();
        // Los que ya no se ven: entran al final, solo los que quepan.
        let mut hidden = vec![];
        let layout = self.store.layout.kind;
        // La celda grande de 1+5 es la primera de cada página.
        let big = page.first().copied().flatten();
        for c in channels {
            let mut mode = cell_mode(layout, big == Some(c.id), c.quality, hd_cells, crate::p2p::is_p2p(&c.sub_url));
            let mut kept_since = None;
            // Al cambiar de calidad a la vista, el flujo anterior sigue hasta que el nuevo dé imagen.
            let other = if mode == Mode::Tile { Mode::Hd } else { Mode::Tile };
            if visible.contains(&c.id) && self.textures.contains_key(&(c.id, other)) && self.players.get(&(c.id, mode)).is_none_or(|p| p.seq() == 0) {
                wanted.push((c.id, other, c.display_name(), self.live_source(&c, other)));
            }
            if !visible.contains(&c.id) {
                // Fuera de la vista (otra página, pantalla completa o Dispositivos) solo se
                // conservan flujos ya abiertos, tal como están, hasta que vence el TTL.
                let Some(open) = grid_player(&self.players, c.id) else { continue };
                mode = open;
                let left = self.seen.get(&c.id).map_or(Duration::ZERO, |t| GRID_TTL.saturating_sub(t.elapsed()));
                let preview = fs == Some(c.id) && !hd_ready;
                // Los flujos P2P en pausa siguen consumiendo ancho de banda del relay y pueden
                // ralentizar todas las cámaras visibles. Solo se conserva la vista previa.
                if !preview && crate::p2p::is_p2p(&c.sub_url) {
                    continue;
                }
                if left.is_zero() && !preview {
                    continue;
                }
                if !left.is_zero() {
                    self.ctx.request_repaint_after(left);
                }
                kept_since = self.seen.get(&c.id).copied().filter(|_| !preview);
            }
            let stream = (c.id, mode, c.display_name(), self.live_source(&c, mode));
            match kept_since {
                Some(seen) => hidden.push((seen, stream)),
                None => wanted.push(stream),
            }
        }
        let used = wanted.len();
        wanted.extend(recent_that_fit(hidden, used));
        // Mientras llega el HD se muestra el SD: si el canal no tenía ya su flujo (abierto desde
        // Dispositivos, o fuera de la página), se abre a la par.
        if let Some(fs) = &self.fullscreen {
            let c = &fs.channel;
            if !hd_ready && !wanted.iter().any(|w| w.0 == c.id && w.1 != Mode::Hd) {
                wanted.push((c.id, Mode::Tile, c.display_name(), self.live_source(c, Mode::Tile)));
            }
        }
        for w in &wanted {
            self.snapshots.load(&self.ctx, w.0);
        }
        let keys: HashSet<_> = wanted.iter().map(|w| (w.0, w.1)).collect();
        self.players.retain(|k, _| keys.contains(k));
        self.textures.retain(|k, _| keys.contains(k));
        for (id, mode, label, url) in wanted {
            self.players
                .entry((id, mode))
                .or_insert_with(|| Arc::new(StreamWorker::spawn(label, url, mode, self.log.clone(), self.ctx.clone())));
        }
        for (&(id, mode), p) in &self.players {
            p.set_paused(!visible.contains(&id) && (fs != Some(id) || (mode != Mode::Hd && hd_ready)));
        }
        for (key, p) in &self.players {
            if grid_player(&self.players, key.0) == Some(key.1) && p.status() == Status::Playing && self.snapshots.due(key.0) {
                if let Some(f) = p.frame() {
                    self.snapshots.save(&self.ctx, key.0, f);
                }
            }
            let seq = p.seq();
            if self.textures.get(key).map(|t| t.0) == Some(seq) || seq == 0 {
                continue;
            }
            if let Some(f) = p.frame() {
                let img = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
                match self.textures.get_mut(key) {
                    Some((s, tex)) => {
                        tex.set(img, egui::TextureOptions::LINEAR);
                        *s = seq;
                    }
                    None => {
                        let tex = self.ctx.load_texture(format!("{}-{:?}", key.0, key.1), img, egui::TextureOptions::LINEAR);
                        self.textures.insert(*key, (seq, tex));
                    }
                }
            }
        }
    }

    /// Quita de la rejilla las celdas de entradas sin cámara (el canal sigue en su host).
    fn close_empty_channels(&mut self) {
        // La que está a pantalla completa se deja: allí se lee el motivo.
        let fs = self.fullscreen.as_ref().map(|f| f.channel.id);
        // Si la otra calidad del mismo canal sí da video, cámara hay.
        let has_video = |id: Uuid| GRID_MODES.iter().any(|m| self.players.get(&(id, *m)).is_some_and(|p| p.seq() > 0));
        let empty: Vec<Uuid> = self.players.iter().filter(|((id, mode), p)| GRID_MODES.contains(mode) && p.no_camera() && !has_video(*id) && fs != Some(*id) && self.store.layout.slots.contains(&Some(*id))).map(|((id, _), _)| *id).collect();
        if empty.is_empty() {
            return;
        }
        for &id in &empty {
            self.store.remove_from_grid(id);
        }
        self.selected_slot = None;
        let n = empty.len();
        let what = if n == 1 { "1 canal sin cámara: se quitó".to_string() } else { format!("{n} canales sin cámara: se quitaron") };
        self.toast(ToastKind::Info, format!("{what} de la rejilla"), false);
        self.ctx.request_repaint();
    }

    /// Pasa al detector el último frame de cada celda a la vista, sea SD o HD.
    fn feed_grid_detector(&mut self) {
        let on = self.grid_detections && self.tab == Tab::Live && self.fullscreen.is_none();
        let visible: Vec<Uuid> = if on { self.store.layout.page_slots().iter().flatten().copied().collect() } else { vec![] };
        for &id in &visible {
            let Some(player) = self.players.get(&self.grid_key(id)).filter(|p| p.status() == Status::Playing) else { continue };
            if let Some(jpeg) = player.frame().and_then(|f| f.jpeg.clone()) {
                self.grid_detector.get_or_insert_with(|| PersonDetector::spawn(self.ctx.clone())).submit(id, &jpeg, self.store.layout.fit.analysis_aspect());
            }
        }
        if let Some(d) = &mut self.grid_detector {
            d.retain(&visible);
        }
    }

    pub fn open_fullscreen(&mut self, c: ActiveChannel) {
        self.last_pointer_move = Instant::now();
        self.fullscreen = Some(Fullscreen { channel: c, viewer: Viewer::default(), pin_ui: false });
    }

    fn poll_background(&mut self) {
        while let Ok(update) = self.update_rx.try_recv() {
            use crate::update::Update;
            match &update {
                Update::Downloading(v, _) => {
                    if !matches!(self.update, Some(Update::Downloading(..))) {
                        self.log.info(format!("Descargando Iris {v}…"));
                    }
                }
                Update::Ready(v) => {
                    self.log.info(format!("Versión {v} instalada; entra al reiniciar"));
                    self.toast(ToastKind::Success, format!("Iris {v} instalada · reinicia para usarla"), false);
                }
                Update::Manual(v, e) => {
                    self.log.info(format!("Hay una versión nueva ({v}) y no se pudo instalar sola: {e}"));
                    self.toast(ToastKind::Info, format!("Hay una versión nueva: Iris {v}"), true);
                }
            }
            self.update = Some(update);
        }
        while let Ok(m) = self.bg_rx.try_recv() {
            match m {
                Bg::Recordings(query, result) => self.recordings_found(query, result),
                Bg::Channels(host_id, channels) => {
                    self.scanning_hosts.remove(&host_id);
                    // Sin conexión no se toca nada; el motivo ya salió como error en los eventos.
                    let Some((brand, channels)) = channels else { continue };
                    let n = channels.len();
                    let mut name = String::new();
                    if let Some(h) = self.store.hosts.iter_mut().find(|h| h.id == host_id) {
                        h.brand = brand;
                        name = h.name.clone();
                    }
                    self.store.set_channels(host_id, channels);
                    self.toast(ToastKind::Success, format!("{name} añadido · {n} {}", if n == 1 { "canal" } else { "canales" }), false);
                }
                Bg::Info(host_id, info) => {
                    self.info_hosts.remove(&host_id);
                    self.store.set_info(host_id, info);
                }
                Bg::DiscInfo(ip, info) => {
                    if let Some(d) = self.discovery.as_mut() {
                        d.pending.remove(&ip);
                        if let Some(dev) = d.devices.iter_mut().find(|x| x.ip == ip) {
                            let mut merged = info;
                            if let Some(old) = dev.info.take() {
                                merged.fill_from(old, "Red");
                            }
                            if let Some(k) = merged.kind {
                                dev.category = if k == crate::deviceinfo::DeviceKind::Nvr { discovery::Category::Nvr } else { discovery::Category::Camera };
                            }
                            dev.info = Some(merged);
                        }
                    }
                }
                Bg::Probe(host_id, mut info) => {
                    if let Some(f) = self.form.as_mut().filter(|f| f.host.as_ref().map(|h| h.id) == Some(host_id)) {
                        f.probing = false;
                        // Una prueba P2P fallida solo trae el motivo.
                        f.probe_error = info.is_empty().then(|| info.notes.first().cloned()).flatten();
                        // No perder lo ya sabido (p. ej. el serial de P2P) si esta consulta no
                        // lo redetecta: pasa si el equipo ya no está en esta red.
                        if let Some(old) = f.info.take() {
                            info.fill_from(old, "Anterior");
                        }
                        // Autorrelleno: nombre vacío → nombre o modelo detectado.
                        if let Some(h) = f.host.as_mut() {
                            if h.name.trim().is_empty() || h.name.starts_with("Cámara IP en ") || h.name.starts_with("NVR / Grabador en ") {
                                let suggested = if !info.name.is_empty() { info.name.clone() } else { info.model.clone() };
                                if !suggested.is_empty() {
                                    h.name = suggested;
                                }
                            }
                        }
                        f.info = Some(info).filter(|i| !i.is_empty());
                    }
                }
            }
        }
        if let Some(d) = &mut self.discovery {
            while let Ok(m) = d.rx.try_recv() {
                match m {
                    discovery::Msg::Found(dev) => {
                        if !d.devices.iter().any(|x| x.ip == dev.ip) {
                            d.devices.push(dev);
                            discovery::sort_by_ip(&mut d.devices);
                        }
                    }
                    discovery::Msg::Info(ip, info) => {
                        if let Some(dev) = d.devices.iter_mut().find(|x| x.ip == ip) {
                            if let Some(k) = info.kind {
                                dev.category = if k == crate::deviceinfo::DeviceKind::Nvr { discovery::Category::Nvr } else { discovery::Category::Camera };
                            }
                            dev.info = Some(info);
                        }
                    }
                    discovery::Msg::Done => d.searching = false,
                }
            }
        }
        let events = self.log.snapshot();
        let new_errors: Vec<String> = events.iter().filter(|e| e.time > self.last_event_time && e.level == Level::Error).map(|e| e.message.clone()).collect();
        for m in new_errors {
            self.toast(ToastKind::Error, m, true);
        }
        if let Some(e) = events.last() {
            self.last_event_time = e.time.max(self.last_event_time);
        }
    }

    /// Guarda el host y detecta sus canales en segundo plano.
    pub fn save_host_and_discover(&mut self, host: Host) {
        let id = host.id;
        self.store.upsert_host(host.clone());
        self.scanning_hosts.insert(id);
        self.info_hosts.insert(id);
        let (tx, log, ctx) = (self.bg_tx.clone(), self.log.clone(), self.ctx.clone());
        let (tx2, ctx2, host2, log2) = (tx.clone(), ctx.clone(), host.clone(), log.clone());
        std::thread::spawn(move || {
            let chans = discovery::discover_channels(&host, &log);
            let _ = tx.send(Bg::Channels(id, chans));
            ctx.request_repaint();
        });
        // La información del dispositivo (ONVIF, API del fabricante, ARP) va en paralelo.
        std::thread::spawn(move || {
            let info = crate::deviceinfo::fetch(&host2, &log2);
            let _ = tx2.send(Bg::Info(id, info));
            ctx2.request_repaint();
        });
    }

    pub fn start_discovery(&mut self) {
        // Se conservan las credenciales escritas al volver a escanear.
        let (user, pass) = self.discovery.as_ref().map(|d| (d.user.clone(), d.pass.clone())).unwrap_or_default();
        self.discovery = Some(DiscoveryUi { rx: discovery::start(self.ctx.clone()), devices: vec![], searching: true, user, pass, pending: HashSet::new() });
    }

    /// Consulta con las credenciales escritas cada equipo encontrado, sin guardar ningún host.
    pub fn probe_discovered(&mut self) {
        let Some(d) = self.discovery.as_mut() else { return };
        let (user, pass) = (d.user.clone(), d.pass.clone());
        for dev in &d.devices {
            if !d.pending.insert(dev.ip.clone()) {
                continue;
            }
            let mut host = Host::new(dev.name.clone(), dev.brand, dev.ip.clone(), dev.port.clone());
            host.username = user.clone();
            host.password = pass.clone();
            let (tx, ctx, ip) = (self.bg_tx.clone(), self.ctx.clone(), dev.ip.clone());
            std::thread::spawn(move || {
                let info = crate::deviceinfo::fetch(&host, &crate::log::EventLog::default());
                let _ = tx.send(Bg::DiscInfo(ip, info));
                ctx.request_repaint();
            });
        }
    }

    pub fn open_host_form(&mut self, host: Option<Host>, from_discovery: bool) {
        let existing = host.as_ref().map(|h| self.store.hosts.iter().any(|x| x.id == h.id)).unwrap_or(false);
        let host = host.unwrap_or_else(|| Host::new("", Brand::Dahua, "", Brand::Dahua.default_port()));
        let port_text = if host.port == host.brand.default_port() { String::new() } else { host.port.clone() };
        let info = host.info.clone();
        let probe_now = from_discovery;
        let probe_host = host.clone();
        let serial = host.known_serial().unwrap_or_default().to_string();
        let mac = host.known_mac().unwrap_or_default().to_string();
        self.form = Some(HostForm { existing, from_discovery, host: Some(host), port_text, info, serial, mac, ..Default::default() });
        // Desde el descubrimiento ya se conoce la IP: se consulta sin esperar a que el usuario pulse nada.
        if probe_now {
            self.probe_host(probe_host);
        }
    }

    /// Consulta la información del dispositivo con los datos del formulario, sin guardar nada.
    pub fn probe_host(&mut self, host: Host) {
        if let Some(f) = self.form.as_mut() {
            f.probing = true;
            f.probe_error = None;
        }
        let (tx, ctx, log) = (self.bg_tx.clone(), self.ctx.clone(), self.log.clone());
        std::thread::spawn(move || {
            let info = crate::deviceinfo::fetch(&host, &log);
            let _ = tx.send(Bg::Probe(host.id, info));
            ctx.request_repaint();
        });
    }

    pub fn unseen_errors(&self) -> usize {
        self.log.snapshot().iter().filter(|e| e.level == Level::Error && e.time > self.events_seen).count()
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        let consume = |ctx: &egui::Context, m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if consume(ctx, cmd, Key::Num1) {
            self.tab = Tab::Live;
            self.shortcut(format!("{CMD}+1"), "Pestaña En vivo");
        }
        if consume(ctx, cmd, Key::Num2) {
            self.tab = Tab::Devices;
            self.fullscreen = None;
            self.shortcut(format!("{CMD}+2"), "Pestaña Dispositivos");
        }
        if consume(ctx, cmd, Key::Num3) {
            self.tab = Tab::Recordings;
            self.fullscreen = None;
            self.shortcut(format!("{CMD}+3"), "Pestaña Grabaciones");
        }
        if consume(ctx, cmd, Key::L) {
            self.events.open = true;
            self.events_seen = SystemTime::now();
            self.shortcut(format!("{CMD}+L"), "Eventos y logs");
        }
        if consume(ctx, cmd, Key::N) {
            self.open_host_form(None, false);
            self.shortcut(format!("{CMD}+N"), "Añadir host");
        }
        // Antes que Cmd+F: `consume_key` ignora un Shift de más y se la quedaría.
        if consume(ctx, Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
            self.start_discovery();
            self.shortcut(format!("{CMD}+Mayús+F"), "Buscar equipos en la red");
        }
        if consume(ctx, cmd, Key::F) {
            self.tab = Tab::Live;
            self.focus_search = true;
            self.shortcut(format!("{CMD}+F"), "Buscar canal");
        }
        // Teclas simples: solo si ningún campo de texto tiene el foco y no hay modal.
        if ctx.egui_wants_keyboard_input() || self.form.is_some() || self.confirm_delete.is_some() || self.renaming.is_some() || self.naming_view.is_some() || self.info_view.is_some() || self.exporting.is_some() || self.importing.is_some() {
            return;
        }
        if consume(ctx, Modifiers::NONE, Key::Questionmark) || consume(ctx, Modifiers::SHIFT, Key::Slash) {
            self.show_shortcuts = !self.show_shortcuts;
            self.shortcut("?", if self.show_shortcuts { "Lista de atajos" } else { "Lista de atajos cerrada" });
        }
        // El modo de imagen vale donde haya video: rejilla, pantalla completa y grabaciones.
        if (self.fullscreen.is_some() || self.tab != Tab::Devices) && consume(ctx, Modifiers::NONE, Key::A) {
            let fit = self.store.layout.fit.next();
            self.store.set_fit(fit);
            self.shortcut("A", format!("Imagen: {}", fit.label()));
        }
        if self.tab == Tab::Live && self.fullscreen.is_none() {
            for (k, key, name, kind, n) in [(Key::Num1, "1", "2×2", LayoutKind::Square, 2), (Key::Num2, "2", "3×3", LayoutKind::Square, 3), (Key::Num3, "3", "4×4", LayoutKind::Square, 4), (Key::Num4, "4", "1+5", LayoutKind::OnePlusFive, 3)] {
                if consume(ctx, Modifiers::NONE, k) {
                    self.apply_layout(kind, n);
                    self.shortcut(key, format!("Rejilla {name}"));
                }
            }
            if consume(ctx, Modifiers::NONE, Key::PageDown) || consume(ctx, cmd, Key::ArrowRight) {
                self.step_page(true);
                self.page_notice("Página siguiente");
            }
            if consume(ctx, Modifiers::NONE, Key::PageUp) || consume(ctx, cmd, Key::ArrowLeft) {
                self.step_page(false);
                self.page_notice("Página anterior");
            }
            if consume(ctx, Modifiers::NONE, Key::K) {
                self.kiosk = !self.kiosk;
                self.shortcut("K", if self.kiosk { "Modo kiosco · Esc para salir" } else { "Saliste del modo kiosco" });
            }
            if self.kiosk && consume(ctx, Modifiers::NONE, Key::Escape) {
                self.kiosk = false;
                self.shortcut("Esc", "Saliste del modo kiosco");
            }
        }
    }

    fn page_notice(&mut self, key: &str) {
        let (page, n) = (self.store.layout.page, self.store.layout.pages());
        let text = if n > 1 { format!("Página {} de {n}", page + 1) } else { "Solo hay una página".into() };
        self.shortcut(key, text);
    }

    pub fn apply_layout(&mut self, kind: LayoutKind, size: usize) {
        self.store.set_layout(kind, size);
        self.selected_slot = None;
    }

    pub fn go_page(&mut self, page: usize) {
        self.store.set_page(page);
        self.selected_slot = None;
    }

    /// Página anterior o siguiente, dando la vuelta.
    pub fn step_page(&mut self, forward: bool) {
        let (page, n) = (self.store.layout.page, self.store.layout.pages());
        if n > 1 {
            self.go_page((page + if forward { 1 } else { n - 1 }) % n);
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Gancho de pruebas: IRIS_START=devices|info|fullscreen|form|events abre esa vista al iniciar.
        if let Some(mode) = self.start_hook.take() {
            match mode.as_str() {
                "devices" => self.tab = Tab::Devices,
                "info" => {
                    self.tab = Tab::Devices;
                    self.info_view = self.store.hosts.first().map(|h| h.id);
                }
                "recordings" => self.tab = Tab::Recordings,
                "fullscreen" => {
                    if let Some(c) = self.grid_channels().into_iter().next() {
                        self.open_fullscreen(c);
                    }
                }
                "form" => self.open_host_form(None, false),
                "form-p2p" => {
                    let mut host = Host::new("", Brand::Dahua, "", Brand::Dahua.default_port());
                    host.p2p = true;
                    self.open_host_form(Some(host), false);
                }
                "events" => self.events.open = true,
                "discovery-demo" => {
                    // Datos de ejemplo (sin escanear la red) para revisar el diseño de la ventana.
                    use crate::deviceinfo::{DeviceInfo, DeviceKind};
                    let (_tx, rx) = mpsc::channel();
                    let mk = |ip: &str, name: &str, brand: Brand, cat: discovery::Category, info: Option<DeviceInfo>| Discovered { ip: ip.into(), name: name.into(), brand, port: "554".into(), category: cat, extra: String::new(), info };
                    let devices = vec![
                        mk("192.168.1.40", "Dahua (NVR / Grabador) en 192.168.1.40", Brand::Dahua, discovery::Category::Nvr, Some(DeviceInfo { manufacturer: "Dahua".into(), model: "DH-NVR4108HS-8P-4KS2".into(), firmware: "V4.001".into(), serial: "6G0123ABC".into(), mac: "3c:e3:6b:56:d0:90".into(), kind: Some(DeviceKind::Nvr), ports: vec![80, 554, 37777], ..Default::default() })),
                        mk("192.168.1.77", "Cámara IP en 192.168.1.77", Brand::Onvif, discovery::Category::Camera, Some(DeviceInfo { manufacturer: "Hikvision".into(), ports: vec![80, 554, 8000], web_title: "Web Service".into(), mac: "1c:4d:89:b1:f8:5d".into(), ..Default::default() })),
                        mk("192.168.18.25", "Cámara IP en 192.168.18.25", Brand::Generic, discovery::Category::Camera, Some(DeviceInfo { manufacturer: "Dahua".into(), ports: vec![80, 554, 37777], mac: "1c:4d:89:b1:f8:5d".into(), notes: vec!["ONVIF rechazó el usuario o la contraseña".into()], ..Default::default() })),
                        mk("192.168.18.30", "Cámara IP en 192.168.18.30", Brand::Generic, discovery::Category::Camera, None),
                    ];
                    self.discovery = Some(DiscoveryUi { rx, devices, searching: false, user: "admin".into(), pass: "x".into(), pending: HashSet::new() });
                }
                "kiosk" => self.kiosk = true,
                _ => {}
            }
        }
        self.poll_background();
        for path in crate::open::take() {
            self.open_config(&path);
        }
        if let Some(id) = self.fullscreen.as_ref().map(|f| f.channel.id) {
            // Mientras llega el HD se analiza el SD que se está viendo.
            let hd = self.players.get(&(id, Mode::Hd)).and_then(|p| p.frame());
            let frame = hd.or_else(|| self.players.get(&self.grid_key(id)).and_then(|p| p.frame()));
            if let (Some(frame), Some(fs)) = (frame, &mut self.fullscreen) {
                fs.viewer.feed(&frame, self.store.layout.fit, ctx);
            }
        }
        self.reconcile_streams();
        self.close_empty_channels();
        self.feed_grid_detector();
        self.playback_tick();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.handle_shortcuts(ctx);
        // Soltar un `.iris` sobre la ventana también lo abre.
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        crate::open::push(dropped);
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_down()) {
            self.last_pointer_move = Instant::now();
        }
        let width = ctx.content_rect().width();
        let kiosk = self.kiosk && self.tab == Tab::Live && self.fullscreen.is_none();
        if self.fullscreen.is_none() {
            self.top_bar(ui, width, !kiosk);
        }
        // Cambiar de pestaña, abrir una cámara o volver a la rejilla funde la vista nueva.
        let view = idn(("view", self.tab as u8, self.fullscreen.as_ref().map(|f| f.channel.id)));
        ui.multiply_opacity(anim::appear(ctx, view, anim::SLOW));
        match self.tab {
            Tab::Live => self.live_ui(ui, width, kiosk),
            Tab::Devices => self.devices_ui(ui),
            Tab::Recordings => self.recordings_ui(ui),
        }
        self.windows_ui(ctx);
        self.usage_ui(ctx);
        self.toast_ui(ctx);
        self.test_screenshot(ctx);
    }
}

impl App {
    /// Gancho de pruebas: `IRIS_SHOT=/ruta.jpg` guarda una captura de la propia ventana
    /// a los 7 s (o `IRIS_SHOT_AFTER`) y cierra la app (no toca el resto del escritorio).
    fn test_screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, requested)) = &mut self.shot else { return };
        let after = std::env::var("IRIS_SHOT_AFTER").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
        if !*requested && self.started.elapsed() > Duration::from_secs(after) {
            *requested = true;
            let path = path.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let rgb: Vec<u8> = img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                if let Some(buf) = image::RgbImage::from_raw(img.size[0] as u32, img.size[1] as u32, rgb) {
                    let _ = buf.save(&path);
                }
                std::process::exit(0);
            })));
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui, width: f32, visible: bool) {
        let mac = cfg!(target_os = "macos");
        let mut expanded = visible;
        egui::Panel::top("top").exact_size(TOP_BAR_H).drag_to_open(false).frame(egui::Frame::new().fill(c::PANEL)).show_collapsible(ui, &mut expanded, |ui| {
            let bar = ui.max_rect();
            ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, c::B_SUBTLE));
            // La barra hace de barra de título (macOS usa la integrada): arrastrar mueve, doble clic amplía.
            let drag = ui.interact(bar, idn("topbar-drag"), Sense::click_and_drag());
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                let maximized = ui.input(|i| i.viewport().maximized).unwrap_or(false);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(if mac { 84.0 } else { 16.0 });
                // Marca: monograma con esquina recortada.
                let (mr, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_logo(ui.painter(), mr);
                ui.add_space(8.0);
                if width >= 1024.0 {
                    ui.label(RichText::new("Iris").font(theme::font_strong()).color(c::TEXT));
                }
                ui.add_space(16.0);
                let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
                ui.painter().rect_filled(sep, 0.0, c::B_SUBTLE);
                ui.add_space(8.0);
                let compact = width < 1024.0;
                if self.tab_button(ui, "En vivo", Icon::Camera, self.tab == Tab::Live, compact).clicked() {
                    self.tab = Tab::Live;
                }
                if self.tab_button(ui, "Dispositivos", Icon::Drive, self.tab == Tab::Devices, compact).clicked() {
                    self.tab = Tab::Devices;
                }
                if self.tab_button(ui, "Grabaciones", Icon::History, self.tab == Tab::Recordings, compact).clicked() {
                    self.tab = Tab::Recordings;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    let unseen = self.unseen_errors();
                    let (rc, resp) = ui.allocate_exact_size(Vec2::new(if unseen > 0 { 64.0 } else { 56.0 }, 28.0), Sense::click());
                    let hov = resp.hovered();
                    if hov {
                        ui.painter().rect_filled(rc, r::MD, c::RAISED);
                    }
                    crate::icons::paint(ui.painter(), Icon::List, Pos2::new(rc.min.x + 16.0, rc.center().y), 16.0, if hov { c::TEXT } else { c::TEXT2 });
                    let n = self.log.len().min(99);
                    let (bg, label) = if unseen > 0 { (c::ERROR_SOLID, unseen.to_string()) } else { (c::ACTIVE, n.to_string()) };
                    let bw = widgets::text_width(ui, &label, &theme::font_mono_small()) + 10.0;
                    let br = Rect::from_min_size(Pos2::new(rc.min.x + 30.0, rc.center().y - 8.0), Vec2::new(bw.max(18.0), 16.0));
                    ui.painter().rect_filled(br, egui::CornerRadius::same(8), bg);
                    ui.painter().text(br.center(), Align2::CENTER_CENTER, label, theme::font_mono_small(), c::WHITE);
                    if resp.on_hover_text("Eventos y logs  (Cmd+L)").clicked() {
                        self.events.open = true;
                        self.events_seen = SystemTime::now();
                    }
                    ui.add_space(8.0);
                    // Indicador de flujos activos.
                    let total = self.players.len();
                    let playing = self.players.values().filter(|p| p.status() == Status::Playing).count();
                    let failing = self.players.values().any(|p| matches!(p.status(), Status::Failed(_)));
                    let col = if total == 0 { c::TEXT3 } else if failing { c::ERROR } else if playing < total { c::CONNECTING } else { c::LIVE };
                    if width >= 1024.0 {
                        ui.label(RichText::new("flujos").font(theme::font_small()).color(c::TEXT2));
                        ui.add_space(6.0);
                    }
                    ui.label(RichText::new(format!("{playing}/{total}")).font(theme::font_mono()).color(c::TEXT));
                    ui.add_space(6.0);
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    crate::icons::paint(ui.painter(), Icon::Broadcast, ir.center(), 16.0, col);
                    ui.add_space(16.0);
                    self.update_button(ui);
                });
            });
        });
    }

    fn update_button(&mut self, ui: &mut egui::Ui) {
        use crate::update::Update;
        match &self.update {
            Some(Update::Downloading(v, percent)) => {
                let text = match percent {
                    Some(100) => format!("Instalando {v}…"),
                    Some(p) => format!("Descargando {v} · {p} %"),
                    None => format!("Descargando {v}…"),
                };
                // La barra va de derecha a izquierda: el texto se añade antes que la rueda.
                let label = ui.label(RichText::new(text).font(theme::font_small()).color(c::TEXT2));
                ui.add_space(6.0);
                let (spinner, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                widgets::paint_spinner(ui, spinner.center(), 14.0, c::ACCENT);
                label.on_hover_text("Actualización de Iris en curso; puedes seguir usando la app");
            }
            Some(Update::Ready(v)) => {
                if widgets::button(ui, widgets::Kind::Primary, None, "Reiniciar para actualizar", 28.0).on_hover_text(format!("Iris {v} ya está instalada")).clicked() {
                    match crate::update::relaunch() {
                        Ok(()) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(e) => self.toast(ToastKind::Error, format!("No se pudo reiniciar: {e}"), false),
                    }
                }
            }
            Some(Update::Manual(v, e)) => {
                if widgets::secondary(ui, None, &format!("Descargar {v}")).on_hover_text(e).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!("{}/latest", crate::update::RELEASES)));
                }
            }
            None => {}
        }
    }

    fn tab_button(&self, ui: &mut egui::Ui, label: &str, icon: Icon, active: bool, compact: bool) -> egui::Response {
        let font = theme::font_strong();
        let tw = if compact { 0.0 } else { widgets::text_width(ui, label, &font) + 6.0 };
        let w = 24.0 + 16.0 + tw;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::click());
        let t = ui.ctx().animate_bool_with_time(idn(("tab", label)), active, 0.16);
        let h = anim::toggle(ui.ctx(), resp.id.with("hover"), resp.hovered(), anim::INSTANT);
        let fg = anim::mix(c::TEXT2, c::TEXT, t.max(h));
        if h > 0.0 {
            ui.painter().rect_filled(rect.shrink2(Vec2::new(2.0, 8.0)), r::MD, c::RAISED.gamma_multiply(h));
        }
        crate::icons::paint(ui.painter(), icon, Pos2::new(rect.min.x + 12.0 + 8.0, rect.center().y), 16.0, fg);
        if !compact {
            ui.painter().text(Pos2::new(rect.min.x + 12.0 + 22.0, rect.center().y), Align2::LEFT_CENTER, label, font, fg);
        }
        if t > 0.0 {
            let cw = (w - 24.0) * t;
            let y = rect.bottom() - 1.0;
            ui.painter().rect_filled(Rect::from_center_size(Pos2::new(rect.center().x, y), Vec2::new(cw, 2.0)), 0.0, c::ACCENT);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if compact {
            return resp.on_hover_text(label);
        }
        resp
    }

    /// Consumo del programa, siempre en la esquina inferior derecha. No recibe clics: lo que
    /// quede debajo sigue funcionando.
    fn usage_ui(&self, ctx: &egui::Context) {
        let Some(usage) = self.usage.latest() else { return };
        egui::Area::new(idn("usage"))
            .anchor(Align2::RIGHT_BOTTOM, [-4.0, -3.0])
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new().fill(c::PLATE_S).corner_radius(r::SM).inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(usage.label()).font(theme::font_mono_small()).color(c::TEXT2)).extend());
                });
            });
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.shown.elapsed().as_secs_f32() < t.life());
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let mut open_events = false;
        let mut dismiss: Option<usize> = None;
        for (i, t) in self.toasts.iter().enumerate() {
            let (color, icon) = match t.kind {
                ToastKind::Error => (c::ERROR, Icon::Warning),
                ToastKind::Success => (c::LIVE, Icon::Check),
                ToastKind::Info => (c::ACCENT, Icon::Info),
            };
            let age = t.shown.elapsed().as_secs_f32();
            // Entra deslizándose y sale desvaneciéndose.
            let left = t.life() - age;
            let alpha = (age / anim::BASE).min(left / anim::BASE).clamp(0.0, 1.0);
            if alpha < 1.0 || left < anim::BASE * 2.0 {
                ctx.request_repaint();
            }
            // Id por texto: al entrar otro aviso, los anteriores bajan en vez de saltar.
            let id = if t.key.is_some() { idn("toast-key") } else { idn(("toast", &t.text)) };
            let y = ctx.animate_value_with_time(id.with("y"), 56.0 + i as f32 * 58.0, anim::BASE);
            egui::Area::new(id)
                .anchor(Align2::CENTER_TOP, [0.0, y + (1.0 - alpha) * -8.0])
                .fade_in(false)
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    ui.set_opacity(alpha);
                    let resp = egui::Frame::new()
                        .fill(c::OVERLAY)
                        .stroke(Stroke::new(1.0, c::B_DEFAULT))
                        .corner_radius(r::LG)
                        .shadow(ctx.global_style().visuals.popup_shadow)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_max_width(480.0);
                            ui.horizontal(|ui| {
                                if let Some(key) = &t.key {
                                    widgets::keycap(ui, key);
                                } else {
                                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                    crate::icons::paint(ui.painter(), icon, ir.center(), 16.0, color);
                                }
                                let text = if t.repeats > 1 { format!("{} ×{}", t.text, t.repeats) } else { t.text.clone() };
                                ui.label(RichText::new(text).font(theme::font_body()).color(c::TEXT));
                                if t.action_events && widgets::button(ui, widgets::Kind::Ghost, None, "Ver eventos", 22.0).clicked() {
                                    open_events = true;
                                }
                                if widgets::icon_button(ui, Icon::Close, "Cerrar").clicked() {
                                    dismiss = Some(i);
                                }
                            });
                        });
                    // Borde izquierdo semántico.
                    let rc = resp.response.rect;
                    ui.painter().rect_filled(
                        Rect::from_min_max(rc.min, Pos2::new(rc.min.x + 3.0, rc.max.y)),
                        egui::CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 },
                        color,
                    );
                });
        }
        if let Some(i) = dismiss {
            // Cerrar a mano salta al inicio del desvanecimiento.
            let t = &mut self.toasts[i];
            let skip = Duration::from_secs_f32(t.life() - anim::BASE);
            t.shown = Instant::now().checked_sub(skip).unwrap_or(t.shown);
        }
        if open_events {
            self.events.open = true;
            self.events_seen = SystemTime::now();
        }
    }

    fn windows_ui(&mut self, ctx: &egui::Context) {
        self.events_window(ctx);
        self.form_modal(ctx);
        self.delete_modal(ctx);
        self.rename_modal(ctx);
        self.view_name_modal(ctx);
        self.export_modal(ctx);
        self.import_modal(ctx);
        self.info_modal(ctx);
        self.discovery_window(ctx);
        self.shortcuts_window(ctx);
    }

    fn window_frame(ctx: &egui::Context) -> egui::Frame {
        egui::Frame::new()
            .fill(c::OVERLAY)
            .stroke(Stroke::new(1.0, c::B_DEFAULT))
            .corner_radius(r::XL)
            .shadow(ctx.global_style().visuals.window_shadow)
            .inner_margin(egui::Margin::same(16))
    }

    /// Ventana flotante: se abre centrada y no sube hasta la barra superior, porque en esa
    /// franja macOS toma el arrastre como mover todo el programa.
    pub fn floating<'a>(ctx: &egui::Context, window: egui::Window<'a>) -> egui::Window<'a> {
        let mut area = ctx.content_rect();
        area.min.y += TOP_BAR_H;
        window.constrain_to(area).pivot(Align2::CENTER_CENTER).default_pos(area.center())
    }

    fn events_window(&mut self, ctx: &egui::Context) {
        // Se llama siempre: egui necesita seguir dibujando la ventana para desvanecerla al cerrar.
        let was_open = self.events.open;
        let mut visible = was_open;
        let mut open = true;
        Self::floating(ctx, egui::Window::new("Eventos"))
            .open(&mut visible)
            .title_bar(false)
            .collapsible(false)
            .frame(Self::window_frame(ctx))
            .default_size([720.0, 440.0])
            .min_size([480.0, 280.0])
            .show(ctx, |ui| {
                let all = self.log.snapshot();
                let counts = [
                    all.iter().filter(|e| e.level == Level::Error).count(),
                    all.iter().filter(|e| e.level == Level::Warning).count(),
                    all.iter().filter(|e| e.level == Level::Info).count(),
                ];
                ui.horizontal(|ui| {
                    // Sin selección: arrastrar el título mueve la ventana.
                    ui.add(egui::Label::new(RichText::new("Eventos").font(theme::font_title()).color(c::TEXT)).selectable(false));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Close, "Cerrar  (Esc)").clicked() {
                            open = false;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let all_on = self.events.levels.iter().all(|l| *l);
                    if widgets::filter_chip(ui, "Todos", all.len(), all_on).clicked() {
                        self.events.levels = [true; 3];
                    }
                    for (i, name) in ["Errores", "Avisos", "Info"].iter().enumerate() {
                        let on = self.events.levels[i] && !all_on;
                        if widgets::filter_chip(ui, name, counts[i], on).clicked() {
                            if all_on {
                                self.events.levels = [false; 3];
                            }
                            self.events.levels[i] = !on;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, Icon::Trash, "Limpiar").clicked() {
                            self.log.clear();
                        }
                        if widgets::icon_button(ui, Icon::Copy, "Copiar visibles").clicked() {
                            let text: Vec<String> = all.iter().map(|e| e.message.clone()).collect();
                            ui.ctx().copy_text(text.join("\n"));
                        }
                        ui.add_sized([160.0, 28.0], |ui: &mut egui::Ui| widgets::text_input(ui, &mut self.events.filter, "Filtrar…", Some(Icon::Search), false, 28.0, false, false));
                    });
                });
                ui.add_space(4.0);
                let sep = ui.cursor();
                ui.painter().hline(sep.x_range(), sep.min.y, Stroke::new(1.0, c::B_SUBTLE));
                let q = self.events.filter.to_lowercase();
                let rows: Vec<_> = all
                    .iter()
                    .rev()
                    .filter(|e| {
                        let li = match e.level {
                            Level::Error => 0,
                            Level::Warning => 1,
                            Level::Info => 2,
                        };
                        self.events.levels[li] && (q.is_empty() || e.message.to_lowercase().contains(&q))
                    })
                    .collect();
                if rows.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Sin eventos").font(theme::font_strong()).color(c::TEXT));
                        widgets::muted(ui, "Aquí aparecerán conexiones, errores y escaneos.");
                    });
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for e in rows {
                        let (tag, col, icon) = match e.level {
                            Level::Error => ("ERROR", c::ERROR, Icon::Close),
                            Level::Warning => ("AVISO", c::WARNING, Icon::Warning),
                            Level::Info => ("INFO", c::TEXT2, Icon::Info),
                        };
                        let (rc, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
                        if e.level == Level::Error {
                            ui.painter().rect_filled(rc, 0.0, c::tint(c::ERROR, 10));
                        }
                        let ago = e.time.elapsed().map(|d| d.as_secs()).unwrap_or(0);
                        ui.painter().text(Pos2::new(rc.min.x + 8.0, rc.center().y), Align2::LEFT_CENTER, clock(e.time), theme::font_mono(), c::TEXT2);
                        crate::icons::paint(ui.painter(), icon, Pos2::new(rc.min.x + 88.0, rc.center().y), 12.0, col);
                        ui.painter().text(Pos2::new(rc.min.x + 100.0, rc.center().y), Align2::LEFT_CENTER, tag, theme::font_mono_small(), col);
                        ui.painter().text(Pos2::new(rc.min.x + 152.0, rc.center().y), Align2::LEFT_CENTER, &e.message, theme::font_body(), c::TEXT);
                        resp.on_hover_text(format!("hace {ago} s"));
                    }
                });
            });
        if !was_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            open = false;
        }
        self.events.open = open;
        if open {
            self.events_seen = SystemTime::now();
        }
    }

    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        Self::floating(ctx, egui::Window::new("Atajos de teclado")).open(&mut self.show_shortcuts).frame(Self::window_frame(ctx)).resizable(false).default_width(480.0).show(ctx, |ui| {
            let m = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
            let rows: [(&[&str], &str); 17] = [
                (&[m, "1 / 2 / 3"], "Ir a En vivo / Dispositivos / Grabaciones"),
                (&["Espacio"], "Grabaciones: reproducir / pausar"),
                (&["← / →"], "Grabaciones: saltar 30 s"),
                (&["I", "O"], "Grabaciones: inicio / fin del clip a exportar"),
                (&[m, "F"], "Buscar canal"),
                (&[m, "N"], "Añadir host"),
                (&[m, "L"], "Abrir eventos"),
                (&[m, "Mayús", "F"], "Escanear red"),
                (&["1", "2", "3", "4"], "Rejilla 2×2, 3×3, 4×4, 1+5"),
                (&["A"], "Imagen: ajustar / llenar / estirar"),
                (&[m, "← / →"], "Página anterior / siguiente"),
                (&["K"], "Rejilla a pantalla completa"),
                (&["D"], "Mostrar u ocultar la detección de personas"),
                (&["Enter"], "Abrir la celda seleccionada en pantalla completa"),
                (&["Supr"], "Quitar la celda seleccionada"),
                (&["Esc"], "Salir de pantalla completa"),
                (&["?"], "Esta ayuda"),
            ];
            egui::Grid::new("sc").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (keys, what) in rows {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for k in keys {
                            widgets::keycap(ui, k);
                        }
                    });
                    ui.label(RichText::new(what).font(theme::font_body()).color(c::TEXT));
                    ui.end_row();
                }
            });
        });
    }
}

/// Hasta cuántas celdas HD a la vista se piden a resolución completa y se reutilizan al ampliar.
const SHARED_HD_MAX: usize = 4;
/// Modos que puede tener el flujo de una celda; con varios abiertos, el primero es el suyo.
const GRID_MODES: [Mode; 2] = [Mode::Tile, Mode::Hd];

/// Con qué flujo se pinta una celda, según su calidad y cuántas HD hay en la página. Con
/// muchas, van en SD (decodificar tantos main-stream no da) y el HD se abre al ampliar.
fn grid_mode(quality: Quality, hd_cells: usize) -> Mode {
    match quality {
        Quality::Main if hd_cells <= SHARED_HD_MAX => Mode::Hd,
        _ => Mode::Tile,
    }
}

/// En 1+5 la celda grande usa HD salvo en P2P con calidad SD: el relay comparte ancho de banda
/// con todas las cámaras. El usuario puede solicitar HD explícitamente o ampliar la cámara.
fn cell_mode(layout: LayoutKind, big: bool, quality: Quality, hd_cells: usize, p2p: bool) -> Mode {
    match layout {
        LayoutKind::OnePlusFive if big && p2p && quality == Quality::Sub => Mode::Tile,
        LayoutKind::OnePlusFive if big => Mode::Hd,
        LayoutKind::OnePlusFive => Mode::Tile,
        LayoutKind::Square => grid_mode(quality, hd_cells),
    }
}

fn grid_player<T>(players: &HashMap<(Uuid, Mode), T>, id: Uuid) -> Option<Mode> {
    GRID_MODES.into_iter().find(|m| players.contains_key(&(id, *m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_streams_never_exceed_the_limit() {
        let now = Instant::now();
        let hidden: Vec<(Instant, u64)> = (0..40).map(|i| (now - Duration::from_secs(i), i)).collect();
        let kept: Vec<u64> = recent_that_fit(hidden.clone(), 16).collect();
        assert_eq!(kept, [0, 1], "junto a una rejilla 4×4 caben los dos más recientes");
        assert_eq!(recent_that_fit(hidden, 30).count(), 0);
    }

    #[test]
    fn in_one_plus_five_only_the_big_cell_is_hd() {
        assert_eq!(cell_mode(LayoutKind::OnePlusFive, true, Quality::Sub, 0, false), Mode::Hd);
        assert_eq!(cell_mode(LayoutKind::OnePlusFive, false, Quality::Main, 1, false), Mode::Tile);
        assert_eq!(cell_mode(LayoutKind::Square, true, Quality::Sub, 0, false), Mode::Tile);
        assert_eq!(cell_mode(LayoutKind::OnePlusFive, true, Quality::Sub, 0, true), Mode::Tile);
        assert_eq!(cell_mode(LayoutKind::OnePlusFive, true, Quality::Main, 1, true), Mode::Hd);
    }

    #[test]
    fn few_hd_cells_share_the_fullscreen_stream() {
        assert_eq!(grid_mode(Quality::Sub, 0), Mode::Tile);
        assert_eq!(grid_mode(Quality::Main, 4), Mode::Hd);
        assert_eq!(grid_mode(Quality::Main, 5), Mode::Tile);
        let id = Uuid::new_v4();
        let mut players = HashMap::from([((id, Mode::Hd), ())]);
        assert_eq!(grid_player(&players, id), Some(Mode::Hd));
        // Con la miniatura y el HD de pantalla completa a la vez, la celda es la miniatura.
        players.insert((id, Mode::Tile), ());
        assert_eq!(grid_player(&players, id), Some(Mode::Tile));
    }
}

/// Hora local HH:MM:SS.
pub fn clock(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).format("%H:%M:%S").to_string()
}
