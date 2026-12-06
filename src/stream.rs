//! Reproducción RTSP: un hilo por flujo que lanza `ffmpeg` (decodifica H.264/H.265,
//! con VideoToolbox en HD) y recibe MJPEG por pipe; los JPEG se decodifican en Rust.

use crate::children::Tracked;
use crate::log::EventLog;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Mode {
    /// Miniatura de rejilla: sub-stream reducido (también lo analiza el detector).
    Tile,
    /// Main-stream a resolución nativa (máx. 2560 px) + JPEG para detección: pantalla completa,
    /// y las celdas HD cuando son pocas, que así se amplían sin abrir otra conexión.
    Hd,
    /// Grabación del NVR: como `Hd`, a 1920 px como máximo; al acabar no reconecta. Lleva la
    /// velocidad: a 1 la fuente es RTSP; por encima, la descarga `.dav` por HTTP.
    Playback(u32),
}

/// Desde esta velocidad solo se decodifican los fotogramas clave: decodificarlos todos no llega.
const KEYFRAMES_FROM: u32 = 16;

/// Frames por segundo que entrega ffmpeg en `Playback`; de ellos sale la posición.
const PLAYBACK_FPS: u32 = 15;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Playing,
    /// Fin de la grabación (solo `Playback`).
    Ended,
    Failed(String),
}

pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    /// JPEG original, lo consume el detector.
    pub jpeg: Option<Arc<Vec<u8>>>,
}

/// Lo que envía la cámara, antes de que ffmpeg lo reduzca a MJPEG.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub fps: f32,
    pub kbps: f32,
}

/// Acumula tamaños de paquete y da una medida por cada ventana de `WINDOW`.
#[derive(Default)]
struct Meter {
    since: Option<Instant>,
    packets: u32,
    bytes: u64,
}

impl Meter {
    const WINDOW: Duration = Duration::from_secs(2);

    fn add(&mut self, size: u64, now: Instant) -> Option<Stats> {
        // El primer paquete solo arranca el reloj: se cuentan intervalos.
        let Some(since) = self.since else {
            self.since = Some(now);
            return None;
        };
        self.packets += 1;
        self.bytes += size;
        let dt = now.duration_since(since);
        if dt < Self::WINDOW {
            return None;
        }
        let secs = dt.as_secs_f32();
        let out = Stats { fps: self.packets as f32 / secs, kbps: self.bytes as f32 * 8.0 / 1000.0 / secs };
        *self = Self { since: Some(now), ..Self::default() };
        Some(out)
    }
}

/// Tamaño del paquete en una línea `framecrc` (`0, dts, pts, duración, tamaño, crc`).
fn packet_size(line: &str) -> Option<u64> {
    line.strip_prefix("0,")?.split(',').nth(3)?.trim().parse().ok()
}

#[derive(Default)]
struct Shared {
    stats: Mutex<Option<Stats>>,
    frame: Mutex<Option<Arc<Frame>>>,
    seq: AtomicU64,
    /// Frames recibidos de ffmpeg, se decodifiquen o no.
    received: AtomicU64,
    status: Mutex<Option<Status>>,
    stop: AtomicBool,
    paused: AtomicBool,
    /// Se dejó de intentar: por este canal no hay cámara.
    no_camera: AtomicBool,
    child: Mutex<Option<Tracked>>,
}

/// Marca el ritmo de una descarga: ffmpeg no puede leer más deprisa de lo que se le vacía el pipe.
struct Pacer {
    base: Instant,
}

impl Pacer {
    /// Retraso a partir del cual no se intenta recuperar a la carrera lo perdido.
    const SLACK: Duration = Duration::from_millis(500);

    /// Cuánto esperar tras recibir el frame número `frames`.
    fn wait(&mut self, frames: u64, now: Instant) -> Duration {
        let due = self.base + Duration::from_secs_f64(frames as f64 / PLAYBACK_FPS as f64);
        let late = now.saturating_duration_since(due);
        if late > Self::SLACK {
            self.base += late;
        }
        due.saturating_duration_since(now)
    }
}

/// Frames por segundo que entrega ffmpeg en vivo.
const TILE_FPS: u32 = 20;
const HD_FPS: u32 = 20;

/// Colchón del video en vivo: la red entrega a rachas y, sin él, la imagen va a tirones.
const BUFFER: Duration = Duration::from_millis(300);

/// Reparte las rachas: asigna a cada frame su momento de mostrarse, a ritmo constante.
struct Jitter {
    period: Duration,
    next: Option<Instant>,
}

impl Jitter {
    fn due(&mut self, arrived: Instant) -> Instant {
        let due = match self.next {
            // Si el colchón se vació, o se llenó al doble (parón y ráfaga, relojes que
            // derivan), se vuelve a empezar desde la llegada.
            Some(d) if d >= arrived && d <= arrived + 2 * BUFFER => d,
            _ => arrived + BUFFER,
        };
        self.next = Some(due + self.period);
        due
    }
}

/// Lee los JPEG según llegan y los entrega a `show` con el ritmo de `Jitter`. Vuelve cuando
/// ffmpeg cierra la salida. Si decodificar se atrasa, se saltan los ya vencidos.
fn play_buffered(mut stdout: impl Read + Send + 'static, fps: u32, mut show: impl FnMut(Vec<u8>)) {
    // Nunca retener una ráfaga ilimitada: el video viejo se descarta.
    let (tx, rx) = mpsc::sync_channel::<(Instant, Vec<u8>)>(8);
    std::thread::spawn(move || {
        let mut jitter = Jitter { period: Duration::from_secs(1) / fps, next: None };
        let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
            while let Some(j) = next_jpeg(&mut buf) {
                match tx.try_send((jitter.due(Instant::now()), j)) {
                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => {},
                    Err(mpsc::TrySendError::Disconnected(_)) => return,
                }
            }
            if buf.len() > 16_000_000 {
                buf.clear();
            }
        }
    });
    let mut pending = None;
    while let Some((due, mut jpeg)) = pending.take().or_else(|| rx.recv().ok()) {
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        while let Ok(next) = rx.try_recv() {
            if next.0 > Instant::now() {
                pending = Some(next);
                break;
            }
            jpeg = next.1;
        }
        show(jpeg);
    }
}

pub struct StreamWorker {
    shared: Arc<Shared>,
    /// Segundos de grabación por segundo real.
    speed: u32,
    spawned: Instant,
}

/// De dónde sale el flujo. `Url` = URL ya resuelta (rtsp/onvif/dahuap2p);
/// `Hybrid` = local-primero por MAC→IP con fallback P2P (método de conexión por defecto).
#[derive(Clone, Debug)]
pub enum Source {
    Url(String),
    Hybrid(crate::model::HybridTarget),
}

impl StreamWorker {
    pub fn spawn(label: String, source: Source, mode: Mode, log: EventLog, ctx: eframe::egui::Context) -> Self {
        let shared = Arc::new(Shared::default());
        *shared.status.lock().unwrap() = Some(Status::Connecting);
        let s = shared.clone();
        std::thread::Builder::new()
            .name(format!("stream-{label}"))
            .spawn(move || run(s, label, source, mode, log, ctx))
            .expect("spawn stream thread");
        let speed = if let Mode::Playback(speed) = mode { speed } else { 1 };
        Self { shared, speed, spawned: Instant::now() }
    }

    /// Atajo para una URL suelta (grabaciones, P2P ya resuelto…).
    pub fn spawn_url(label: String, url: String, mode: Mode, log: EventLog, ctx: eframe::egui::Context) -> Self {
        Self::spawn(label, Source::Url(url), mode, log, ctx)
    }

    /// Segundos esperando el primer frame desde que se abrió el flujo.
    pub fn waiting_secs(&self) -> u64 {
        self.spawned.elapsed().as_secs()
    }

    /// En pausa el flujo sigue conectado pero no se decodifica ni se repinta (rejilla oculta).
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone().unwrap_or(Status::Connecting)
    }

    /// `None` hasta completar la primera ventana de medida.
    pub fn stats(&self) -> Option<Stats> {
        *self.shared.stats.lock().unwrap()
    }

    /// Segundos de grabación reproducidos (solo `Playback`).
    pub fn played(&self) -> f32 {
        self.shared.received.load(Ordering::Acquire) as f32 / PLAYBACK_FPS as f32 * self.speed as f32
    }

    /// El equipo contestó dos veces sin video y nunca dio ninguno: el flujo ya no reintenta.
    pub fn no_camera(&self) -> bool {
        self.shared.no_camera.load(Ordering::Acquire)
    }

    pub fn seq(&self) -> u64 {
        self.shared.seq.load(Ordering::Acquire)
    }

    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.shared.frame.lock().unwrap().clone()
    }
}

impl Drop for StreamWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        drop(self.shared.child.lock().unwrap().take());
    }
}

const FFMPEG_INSTALL: &str = if cfg!(windows) { "winget install ffmpeg" } else { "brew install ffmpeg" };

/// Busca o instala FFmpeg antes de iniciar el proceso.
fn ffmpeg_path() -> String {
    crate::ffmpeg::path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| if cfg!(windows) { "ffmpeg.exe".into() } else { "ffmpeg".into() })
}

/// Decodificación por hardware, en todos los modos. Si el equipo no puede con un códec o se
/// agotan sus sesiones, ffmpeg sigue por software sin más.
fn hwaccel() -> &'static str {
    if cfg!(target_os = "macos") { "videotoolbox" } else { "auto" }
}

pub fn ffmpeg_command() -> Command {
    #[allow(unused_mut)] // `mut` solo se usa en Windows
    let mut c = Command::new(ffmpeg_path());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: sin ventana de consola
    }
    c
}

fn ffmpeg_args(url: &str, mode: Mode) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"].map(String::from).into();
    // Un hilo para filtrar y otro para el JPEG: con los que ffmpeg pone por defecto (uno por
    // núcleo) cada flujo ocupa el doble o más de memoria sin gastar menos CPU.
    a.extend(["-filter_threads", "1", "-hwaccel", hwaccel()].map(String::from));
    match mode {
        Mode::Playback(speed) if speed > 1 => {
            if speed >= KEYFRAMES_FROM {
                a.extend(["-skip_frame", "nokey"].map(String::from));
            }
            a.extend(["-rw_timeout", "8000000", "-f", "dhav", "-i", url].map(String::from));
        }
        // Sin audio (no se usa) y sin esperar fotogramas para estimar los fps de la fuente:
        // a pocos fps eso retrasaba segundos el primero.
        _ => a.extend(["-rtsp_transport", "tcp", "-allowed_media_types", "video", "-timeout", "8000000", "-fpsprobesize", "0", "-analyzeduration", "1000000", "-fflags", "nobuffer", "-flags", "low_delay", "-i", url].map(String::from)),
    }
    a.extend(["-an", "-sn", "-map", "0:v:0"].map(String::from));
    let (vf, q) = match mode {
        Mode::Tile => (format!("fps={TILE_FPS},scale=640:-2"), "6"),
        Mode::Hd => (format!("fps={HD_FPS},scale=w='min(2560,iw)':h=-2"), "3"),
        Mode::Playback(speed) => {
            let faster = if speed > 1 { format!("setpts=(PTS-STARTPTS)/{speed},") } else { String::new() };
            (format!("{faster}fps={PLAYBACK_FPS},scale=w='min(1920,iw)':h=-2"), "4")
        }
    };
    a.extend(["-vf", &vf, "-q:v", q, "-threads", "1", "-f", "mjpeg", "pipe:1"].map(String::from));
    // Segunda salida sin recodificar: una línea por paquete original en stderr, para medir fps y kb/s.
    a.extend(["-map", "0:v:0", "-c:v", "copy", "-flush_packets", "1", "-f", "framecrc", "pipe:2"].map(String::from));
    a
}

fn set_status(s: &Shared, st: Status, ctx: &eframe::egui::Context) {
    let mut cur = s.status.lock().unwrap();
    if cur.as_ref() != Some(&st) {
        *cur = Some(st);
        ctx.request_repaint();
    }
}

fn sleep_unless_stopped(s: &Shared, d: Duration) {
    let step = Duration::from_millis(100);
    let mut left = d;
    while left > Duration::ZERO && !s.stop.load(Ordering::Acquire) {
        std::thread::sleep(step.min(left));
        left = left.saturating_sub(step);
    }
}

const NO_VIDEO: &str = "El canal no envía video (¿sin cámara conectada?)";

pub fn friendly_error(raw: &str) -> String {
    let m = raw.to_lowercase();
    if m.contains("401") || m.contains("unauthorized") {
        "Credenciales incorrectas (401)".into()
    } else if m.contains("no route to host") {
        "No se alcanza la cámara (problema de red)".into()
    } else if m.contains("connection refused") {
        "La cámara rechaza la conexión".into()
    } else if m.contains("timed out") || m.contains("timeout") {
        "La cámara tarda demasiado en responder".into()
    } else if m.contains("invalid data found when processing input") {
        // El equipo contesta, pero por ese canal no llega nada decodificable.
        NO_VIDEO.into()
    } else if m.contains("no such file") || m.contains("not found") && m.contains("ffmpeg") {
        format!("ffmpeg no está instalado ({FFMPEG_INSTALL})")
    } else if raw.trim().is_empty() {
        "Sin respuesta RTSP / IP inalcanzable".into()
    } else {
        redact(raw.trim().lines().last().unwrap_or(""))
    }
}

/// Quita usuario y contraseña de las URL que ffmpeg cita en sus errores.
fn redact(s: &str) -> String {
    let mut parts = s.split("://");
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        let authority = p.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(p.len());
        out.push_str("://");
        out.push_str(p[..authority].rfind('@').map_or(p, |at| &p[at + 1..]));
    }
    out
}

/// Resuelve un target híbrido. Local-primero: si la MAC aparece en la red local (MAC→IP),
/// se usa `rtsp://…@IP…`; si no está o `prefer_p2p`, se cae a `dahuap2p://…` (`p2p::resolve`).
/// El caso "hay en LAN por MAC pero el RTSP local no responde" lo maneja el llamador reintentando con `prefer_p2p`.
fn resolve_hybrid(h: &crate::model::HybridTarget, prefer_p2p: bool, log: &EventLog) -> Result<(String, bool), String> {
    if !prefer_p2p && !h.mac.is_empty() {
        if let Some(ip) = crate::discovery::find_ip_by_mac(&h.mac) {
            let local = h.local.replace(crate::model::HYBRID_IP, &ip);
            let resolved = if local.starts_with("onvif://") { crate::onvif::resolve_rtsp(&local).map_err(|e| format!("ONVIF local: {e}"))? } else { local };
            return Ok((resolved, false));
        }
    }
    if let Some(p2p) = &h.p2p {
        crate::p2p::resolve(p2p, log).map(|u| (u, true))
    } else {
        Err(format!("híbrido: {} no está en la red local y no hay P2P", if h.mac.is_empty() { "el equipo".into() } else { h.mac.clone() }))
    }
}

/// Espera antes de volver a lanzar ffmpeg: una cámara caída no se reintenta cada 2 s para siempre.
fn retry_delay(failures: u32) -> Duration {
    Duration::from_secs((2u64 << failures.saturating_sub(1).min(4)).min(30))
}

/// Margen inicial en el que un fallo de red se reintenta sin avisar.
const STARTUP_GRACE: Duration = Duration::from_secs(15);

/// Nada más arrancar, macOS puede responder «No route to host» mientras autoriza el acceso a
/// la red local a un binario nuevo (o la red aún despierta); el siguiente intento ya conecta.
/// Solo aplica a un flujo que todavía no ha conectado, y nunca a credenciales u otros errores.
fn retry_silently(raw: &str, connected: bool, since_start: Duration) -> bool {
    let m = raw.to_lowercase();
    !connected
        && since_start < STARTUP_GRACE
        && ["no route to host", "network is unreachable", "network is down", "host is down", "connection refused", "timed out"]
            .iter()
            .any(|e| m.contains(e))
}

fn run(s: Arc<Shared>, label: String, source: Source, mode: Mode, log: EventLog, ctx: eframe::egui::Context) {
    let mut last_err = String::new();
    let (started, mut connected) = (Instant::now(), false);
    // Intentos seguidos sin un solo frame.
    let mut failures = 0u32;
    // Híbrido: tras fallar el intento local, saltar directo a P2P en el siguiente; luego volver a probar local.
    let mut prefer_p2p = false;
    while !s.stop.load(Ordering::Acquire) {
        let hybrid = matches!(&source, Source::Hybrid(_));
        let (resolved, used_p2p) = match &source {
            Source::Url(url) if url.starts_with("onvif://") => {
                match crate::onvif::resolve_rtsp(url) {
                    Ok(u) => (u, false),
                    Err(e) => {
                        report(&s, &log, &label, &mut last_err, format!("ONVIF: {e}"), &ctx);
                        sleep_unless_stopped(&s, Duration::from_secs(5));
                        continue;
                    }
                }
            }
            Source::Url(url) if crate::p2p::is_p2p(url) => {
                match crate::p2p::resolve(url, &log) {
                    Ok(u) => (u, true),
                    // Otro canal del mismo NVR ya está abriendo el túnel: no es un fallo,
                    // solo toca esperarlo. Sin aviso y reintentando pronto, para no dar
                    // la sensación de que la carga está rota o colgada.
                    Err(e) if e == crate::p2p::OPENING => {
                        sleep_unless_stopped(&s, Duration::from_millis(500));
                        continue;
                    }
                    Err(e) => {
                        report(&s, &log, &label, &mut last_err, format!("P2P: {e}"), &ctx);
                        sleep_unless_stopped(&s, Duration::from_secs(5));
                        continue;
                    }
                }
            }
            Source::Url(url) => (url.clone(), false),
            Source::Hybrid(h) => match resolve_hybrid(h, prefer_p2p, &log) {
                Ok((u, p2p)) => (u, p2p),
                Err(e) if e == crate::p2p::OPENING => {
                    sleep_unless_stopped(&s, Duration::from_millis(500));
                    continue;
                }
                Err(e) => {
                    // No está en LAN por MAC y no hay P2P, o el P2P no respondió: reintentar.
                    report(&s, &log, &label, &mut last_err, e, &ctx);
                    sleep_unless_stopped(&s, Duration::from_secs(5));
                    continue;
                }
            },
        };

        let child = ffmpeg_command()
            .args(ffmpeg_args(&resolved, mode))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                report(&s, &log, &label, &mut last_err, format!("no se pudo lanzar ffmpeg: {} ({FFMPEG_INSTALL})", crate::ffmpeg::path().err().unwrap_or_else(|| e.to_string())), &ctx);
                sleep_unless_stopped(&s, Duration::from_secs(5));
                continue;
            }
        };
        let mut stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        *s.stats.lock().unwrap() = None;
        let pid = child.id();
        *s.child.lock().unwrap() = Some(Tracked::new(child));
        let watchdog_done = Arc::new(AtomicBool::new(false));
        let watchdog_restarted = Arc::new(AtomicBool::new(false));
        if !matches!(mode, Mode::Playback(_)) {
            watch_video(s.clone(), pid, watchdog_done.clone(), watchdog_restarted.clone(), log.clone(), label.clone());
        }
        if s.stop.load(Ordering::Acquire) {
            drop(s.child.lock().unwrap().take());
            return;
        }

        let err_buf = Arc::new(Mutex::new(String::new()));
        let eb = err_buf.clone();
        let es = s.clone();
        std::thread::spawn(move || {
            // stderr mezcla las líneas de medida (`framecrc`) con los errores de ffmpeg.
            let mut meter = Meter::default();
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some(size) = packet_size(&line) {
                    if let Some(st) = meter.add(size, Instant::now()) {
                        *es.stats.lock().unwrap() = Some(st);
                    }
                } else if !line.starts_with('#') {
                    let mut text = eb.lock().unwrap();
                    if text.len() < 8000 {
                        text.push_str(&line);
                        text.push('\n');
                    }
                }
            }
        });

        let mut got_frame = false;
        let mut show = |jpeg: Vec<u8>, got_frame: &mut bool| {
            // El primer frame se decodifica aun en pausa para que el estado sea el real.
            if *got_frame && s.paused.load(Ordering::Acquire) {
                return;
            }
            let Some(frame) = decode(jpeg) else { return };
            *s.frame.lock().unwrap() = Some(Arc::new(frame));
            s.seq.fetch_add(1, Ordering::Release);
            if !*got_frame {
                *got_frame = true;
                last_err.clear();
                if !connected {
                    let size = s.frame.lock().unwrap().as_ref().map_or((0, 0), |f| (f.width, f.height));
                    log.info(format!("{label}: conectado en {:.1} s ({}×{})", started.elapsed().as_secs_f32(), size.0, size.1));
                }
                set_status(&s, Status::Playing, &ctx);
            }
            ctx.request_repaint();
        };
        match mode {
            Mode::Tile => play_buffered(stdout, TILE_FPS, |j| show(j, &mut got_frame)),
            Mode::Hd => play_buffered(stdout, HD_FPS, |j| show(j, &mut got_frame)),
            Mode::Playback(speed) => {
                let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
                let mut chunk = vec![0u8; 256 * 1024];
                let mut pacer: Option<Pacer> = None;
                loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                    // Solo se decodifica el último JPEG completo: si vamos atrasados se descartan los viejos.
                    let mut latest = None;
                    while let Some(j) = next_jpeg(&mut buf) {
                        s.received.fetch_add(1, Ordering::Release);
                        latest = Some(j);
                    }
                    if buf.len() > 16_000_000 {
                        buf.clear();
                    }
                    if let Some(jpeg) = latest {
                        show(jpeg, &mut got_frame);
                    }
                    if speed > 1 && got_frame {
                        let frames = s.received.load(Ordering::Acquire);
                        let pacer = pacer.get_or_insert_with(|| Pacer { base: Instant::now() - Duration::from_secs_f64(frames as f64 / PLAYBACK_FPS as f64) });
                        sleep_unless_stopped(&s, pacer.wait(frames, Instant::now()));
                    }
                }
            }
        }

        watchdog_done.store(true, Ordering::Release);
        drop(s.child.lock().unwrap().take());
        if s.stop.load(Ordering::Acquire) {
            return;
        }
        std::thread::sleep(Duration::from_millis(150)); // deja terminar el hilo de stderr
        connected |= got_frame;
        // Reconectar una grabación la reiniciaría desde el principio.
        if matches!(mode, Mode::Playback(_)) && got_frame {
            set_status(&s, Status::Ended, &ctx);
            return;
        }
        if watchdog_restarted.load(Ordering::Acquire) {
            set_status(&s, Status::Connecting, &ctx);
            sleep_unless_stopped(&s, Duration::from_secs(1));
            continue;
        }
        // Un flujo P2P que ya daba video y se corta suele ser el túnel, que cayó: se vuelve a
        // pedir sin aviso. Si tampoco entonces hay video, ese intento sí se reporta.
        if got_frame && used_p2p {
            failures = 0;
            set_status(&s, Status::Connecting, &ctx);
            sleep_unless_stopped(&s, Duration::from_millis(500));
            continue;
        }
        let raw = err_buf.lock().unwrap().clone();
        if retry_silently(&raw, connected, started.elapsed()) {
            // El estado sigue en «Conectando»: ni aviso ni evento.
            sleep_unless_stopped(&s, Duration::from_secs(1));
            continue;
        }
        let reason = friendly_error(&raw);
        let no_video = reason == NO_VIDEO;
        report(&s, &log, &label, &mut last_err, reason, &ctx);
        failures = if got_frame { 0 } else { failures + 1 };
        // Híbrido: intento local sin ningún frame → probar P2P; si P2P no dio video, volver a probar local.
        if hybrid { prefer_p2p = !got_frame && !used_p2p; }
        // Una entrada sin cámara no va a dar video por insistir. A la segunda, para descartar
        // un tropiezo; una que ya funcionó se sigue reintentando.
        if no_video && !connected && failures >= 2 {
            s.no_camera.store(true, Ordering::Release);
            ctx.request_repaint();
            return;
        }
        sleep_unless_stopped(&s, retry_delay(failures));
    }
}

const VIDEO_STALL: Duration = Duration::from_secs(20);
const VIDEO_MEMORY_LIMIT: u64 = 768 * 1024 * 1024;

struct VideoHealth {
    last_seq: u64,
    last_frame: Instant,
    over_limit: u8,
}
impl VideoHealth {
    fn check(&mut self, seq: u64, paused: bool, memory: Option<u64>, now: Instant) -> Option<&'static str> {
        if seq != self.last_seq || paused { self.last_seq = seq; self.last_frame = now; }
        self.over_limit = if memory.is_some_and(|bytes| bytes > VIDEO_MEMORY_LIMIT) { self.over_limit.saturating_add(1) } else { 0 };
        if self.over_limit >= 3 { Some("FFmpeg usó demasiada memoria") }
        else if now.duration_since(self.last_frame) >= VIDEO_STALL { Some("el video dejó de recibir imágenes") }
        else { None }
    }
}

/// Libera un FFmpeg que dejó de producir imágenes o acumula demasiada memoria.
/// La reproducción y el detector siguen independientes; solo se reinicia ese flujo.
fn watch_video(s: Arc<Shared>, pid: u32, done: Arc<AtomicBool>, restarted: Arc<AtomicBool>, log: EventLog, label: String) {
    let _ = std::thread::Builder::new().name("video-watchdog".into()).spawn(move || {
        let mut health = VideoHealth { last_seq: s.seq.load(Ordering::Acquire), last_frame: Instant::now(), over_limit: 0 };
        while !done.load(Ordering::Acquire) && !s.stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_secs(2));
            if done.load(Ordering::Acquire) || s.stop.load(Ordering::Acquire) { break; }
            let reason = health.check(s.seq.load(Ordering::Acquire), s.paused.load(Ordering::Acquire), crate::usage::process_memory(pid), Instant::now());
            if let Some(reason) = reason {
                let mut child = s.child.lock().unwrap();
                if let Some(child) = child.as_mut().filter(|c| c.id() == pid) {
                    log.warn(format!("{label}: {reason}; se reconecta el flujo"));
                    restarted.store(true, Ordering::Release);
                    let _ = child.kill();
                }
                break;
            }
        }
    });
}

fn report(s: &Shared, log: &EventLog, label: &str, last: &mut String, msg: String, ctx: &eframe::egui::Context) {
    if *last != msg {
        // Una entrada vacía no merece un aviso por cada una: quien cierra la celda lo resume.
        if msg == NO_VIDEO {
            log.warn(format!("{label}: {msg}"));
        } else {
            log.error(format!("{label}: {msg}"));
        }
        *last = msg.clone();
    }
    set_status(s, Status::Failed(msg), ctx);
}

fn decode(jpeg: Vec<u8>) -> Option<Frame> {
    let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).ok()?.into_rgb8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    Some(Frame { width: w, height: h, rgb: img.into_raw(), jpeg: Some(Arc::new(jpeg)) })
}

/// Extrae el primer JPEG completo (FFD8…FFD9) del buffer. ffmpeg escapa los 0xFF de los
/// datos, así que FFD9 solo aparece como marcador de fin de imagen.
pub fn next_jpeg(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    let soi = buf.windows(2).position(|w| w == [0xFF, 0xD8])?;
    let eoi = buf[soi + 2..].windows(2).position(|w| w == [0xFF, 0xD9])? + soi + 2;
    let jpeg = buf[soi..eoi + 2].to_vec();
    buf.drain(..eoi + 2);
    Some(jpeg)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stalled_and_memory_hungry_streams_are_restarted() {
        let now = Instant::now();
        let mut h = VideoHealth { last_seq: 1, last_frame: now, over_limit: 0 };
        assert!(h.check(1, false, None, now + VIDEO_STALL - Duration::from_secs(1)).is_none());
        assert_eq!(h.check(1, false, None, now + VIDEO_STALL), Some("el video dejó de recibir imágenes"));
        assert!(h.check(2, false, None, now + VIDEO_STALL).is_none());
        assert!(h.check(2, true, None, now + VIDEO_STALL * 2).is_none());
        for _ in 0..2 { assert!(h.check(3, false, Some(VIDEO_MEMORY_LIMIT + 1), now + VIDEO_STALL * 2).is_none()); }
        assert!(h.check(3, false, Some(VIDEO_MEMORY_LIMIT), now + VIDEO_STALL * 2).is_none());
        for _ in 0..2 { assert!(h.check(3, false, Some(VIDEO_MEMORY_LIMIT + 1), now + VIDEO_STALL * 2).is_none()); }
        assert_eq!(h.check(3, false, Some(VIDEO_MEMORY_LIMIT + 1), now + VIDEO_STALL * 2), Some("FFmpeg usó demasiada memoria"));
    }

    use super::*;

    /// Extremo a extremo con un servidor RTSP real: se usa el binario go2rtc de la app
    /// Swift anterior (`Resources/go2rtc`) solo como *fixture* de prueba, sirviendo un
    /// testsrc H.264 generado por ffmpeg. Se omite si falta go2rtc o ffmpeg.
    #[test]
    #[cfg(target_os = "macos")]
    fn plays_local_rtsp_server() {
        let go2rtc = concat!(env!("CARGO_MANIFEST_DIR"), "/Resources/go2rtc");
        if !std::path::Path::new(go2rtc).exists() || !std::path::Path::new(&ffmpeg_path()).exists() {
            eprintln!("go2rtc/ffmpeg no disponibles: prueba omitida");
            return;
        }
        let url = "rtsp://127.0.0.1:18554/test";
        let cfg = r#"{"api":{"listen":"127.0.0.1:18984"},"rtsp":{"listen":"127.0.0.1:18554"},"streams":{"test":"exec:/opt/homebrew/bin/ffmpeg -hide_banner -loglevel error -re -f lavfi -i testsrc=size=1280x720:rate=15 -c:v libx264 -pix_fmt yuv420p -g 15 -preset ultrafast -tune zerolatency -rtsp_transport tcp -f rtsp {output}"}}"#;
        let mut server = Command::new(go2rtc)
            .args(["-c", cfg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("go2rtc");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(crate::rtsp::probe(url), "rtsp::probe debe ver 200 en DESCRIBE");
        let w = StreamWorker::spawn_url("test".into(), url.into(), Mode::Tile, EventLog::default(), eframe::egui::Context::default());
        let start = std::time::Instant::now();
        while w.status() != Status::Playing && start.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let status = w.status();
        let wait = || std::thread::sleep(Duration::from_millis(500));
        w.set_paused(true);
        wait();
        let held = w.seq();
        wait();
        assert_eq!(w.seq(), held, "en pausa no se decodifica");
        w.set_paused(false);
        wait();
        assert!(w.seq() > held, "al reanudar sigue sin reconectar");
        let frame = w.frame();
        while w.stats().is_none() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let stats = w.stats();
        drop(w);
        let _ = server.kill();
        let _ = server.wait();
        assert_eq!(status, Status::Playing);
        let f = frame.expect("frame");
        assert_eq!((f.width, f.height), (640, 360));
        assert_eq!(f.rgb.len(), 640 * 360 * 3);
        // Mide la fuente (15 fps), no la miniatura (10 fps).
        let st = stats.expect("stats");
        assert!((12.0..18.0).contains(&st.fps), "{st:?}");
        assert!(st.kbps > 0.0, "{st:?}");
    }

    #[test]
    fn every_mode_asks_for_hardware_decoding_before_the_input() {
        for mode in [Mode::Tile, Mode::Hd, Mode::Playback(1), Mode::Playback(16)] {
            let args = ffmpeg_args("rtsp://camara/1", mode);
            let hw = args.iter().position(|a| a == "-hwaccel").expect("sin aceleración");
            assert!(hw < args.iter().position(|a| a == "-i").unwrap());
        }
    }

    #[test]
    fn retries_back_off_up_to_half_a_minute() {
        assert_eq!([0, 1, 2, 3, 4, 5, 99].map(|n| retry_delay(n).as_secs()), [2, 2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn startup_network_errors_are_retried_quietly() {
        let early = Duration::from_millis(20);
        let net = "[in#0 @ 0x1] Error opening input: No route to host";
        assert!(retry_silently(net, false, early));
        assert!(!retry_silently(net, true, early), "si ya conectó, avisa");
        assert!(!retry_silently(net, false, STARTUP_GRACE), "si persiste, avisa");
        assert!(!retry_silently("method DESCRIBE failed: 401 Unauthorized", false, early));
    }

    #[test]
    fn paces_downloads_without_bursting_after_a_stall() {
        let t0 = Instant::now();
        let mut p = Pacer { base: t0 };
        let ms = Duration::from_millis;
        assert_eq!(p.wait(15, t0 + ms(400)), ms(600));
        assert_eq!(p.wait(30, t0 + ms(2100)), ms(0));
        // Tras un parón largo se sigue desde ahí.
        assert_eq!(p.wait(45, t0 + ms(8000)), ms(0));
        assert_eq!(p.wait(60, t0 + ms(8000)), ms(1000));
    }

    #[test]
    fn errors_never_show_credentials() {
        assert_eq!(friendly_error("Error opening input file http://u:p%40ss@10.0.0.2:80/cgi?a=1."), "Error opening input file http://10.0.0.2:80/cgi?a=1.");
        assert_eq!(redact("rtsp://10.0.0.2/x y@z"), "rtsp://10.0.0.2/x y@z");
    }

    #[test]
    fn measures_source_packets() {
        assert_eq!(packet_size("0,      -1024,       4096,     1024,      719, 0x6e5e5aaa, F=0x0"), Some(719));
        assert_eq!(packet_size("#tb 0: 1/15360"), None);
        assert_eq!(packet_size("[rtsp @ 0x1] 401 Unauthorized"), None);
        let (mut m, t0) = (Meter::default(), Instant::now());
        let out: Vec<Stats> = (0..=20).filter_map(|i| m.add(5000, t0 + Duration::from_millis(i * 100))).collect();
        assert_eq!(out, [Stats { fps: 10.0, kbps: 400.0 }]);
    }

    #[test]
    fn buffer_evens_out_bursts() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut j = Jitter { period: ms(100), next: None };
        // Una racha de tres sale espaciada, 300 ms por detrás.
        assert_eq!([j.due(t0), j.due(t0), j.due(t0)], [t0 + ms(300), t0 + ms(400), t0 + ms(500)]);
        // Llega tarde pero dentro del colchón: se mantiene el ritmo.
        assert_eq!(j.due(t0 + ms(550)), t0 + ms(600));
        // Parón más largo que el colchón: se rellena de nuevo.
        assert_eq!(j.due(t0 + ms(2000)), t0 + ms(2300));
        // Una ráfaga no acumula retraso sin límite.
        let worst = (0..50).map(|_| j.due(t0 + ms(2000))).max().unwrap();
        assert!(worst <= t0 + ms(2600));
    }

    #[test]
    fn splits_concatenated_jpegs() {
        let mut b = vec![0, 1, 0xFF, 0xD8, 5, 6, 0xFF, 0xD9, 0xFF, 0xD8, 7, 0xFF, 0xD9, 0xFF, 0xD8, 9];
        assert_eq!(next_jpeg(&mut b).unwrap(), vec![0xFF, 0xD8, 5, 6, 0xFF, 0xD9]);
        assert_eq!(next_jpeg(&mut b).unwrap(), vec![0xFF, 0xD8, 7, 0xFF, 0xD9]);
        assert!(next_jpeg(&mut b).is_none()); // el tercero está incompleto
        assert_eq!(b, vec![0xFF, 0xD8, 9]);
    }
}
