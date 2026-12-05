//! Exporta un tramo grabado a MP4: ffmpeg baja el `.dav` del NVR y copia el video sin recodificar
//! (el audio, si lo hay, pasa a AAC). Se escribe en un `.part` y solo al terminar bien toma su nombre.

use crate::children::Tracked;
use crate::log::EventLog;
use crate::p2p;
use crate::stream::{ffmpeg_command, friendly_error};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Fracción hecha, de 0 a 1.
    Running(f32),
    /// Archivo guardado y los segundos que duró lo recibido.
    Done(PathBuf, u32),
    Failed(String),
}

struct Shared {
    state: Mutex<State>,
    child: Mutex<Option<Tracked>>,
    cancelled: AtomicBool,
}

/// Una exportación en marcha. Soltarla la cancela y borra lo que estaba a medias.
pub struct Export {
    shared: Arc<Shared>,
    part: PathBuf,
}

impl Export {
    /// `source`: argumentos de entrada de ffmpeg; `seconds`: lo que debería durar el clip.
    pub fn spawn(source: Vec<String>, target: PathBuf, seconds: u32, log: EventLog, repaint: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared { state: Mutex::new(State::Running(0.0)), child: Mutex::new(None), cancelled: AtomicBool::new(false) });
        let part = target.with_extension("part.mp4");
        let (s, p) = (shared.clone(), part.clone());
        std::thread::spawn(move || {
            let result = through_tunnel(&s, source, &log).and_then(|source| run(&s, &source, &p, &target, seconds, &repaint));
            let state = match result {
                Ok(got) => State::Done(target, got),
                Err(e) => {
                    let _ = std::fs::remove_file(&p);
                    State::Failed(e)
                }
            };
            *s.state.lock().unwrap() = state;
            repaint();
        });
        Self { shared, part }
    }

    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap().clone()
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        if matches!(self.state(), State::Running(_)) {
            self.shared.cancelled.store(true, Ordering::Release);
            drop(self.shared.child.lock().unwrap().take());
            let _ = std::fs::remove_file(&self.part);
        }
    }
}

/// Cambia las URL P2P de la entrada por las del túnel local, abriéndolo si hace falta.
fn through_tunnel(s: &Shared, source: Vec<String>, log: &EventLog) -> Result<Vec<String>, String> {
    let cancelled = || s.cancelled.load(Ordering::Acquire);
    source.into_iter().map(|a| if p2p::is_p2p(&a) { p2p::resolve_waiting(&a, log, cancelled).map_err(|e| format!("P2P: {e}")) } else { Ok(a) }).collect()
}

/// Entrada de ffmpeg para la descarga HTTP de un NVR Dahua.
pub fn dav_source(url: String) -> Vec<String> {
    ["-rw_timeout", "15000000", "-f", "dhav", "-i"].map(String::from).into_iter().chain([url]).collect()
}

fn run(s: &Shared, source: &[String], part: &Path, target: &Path, seconds: u32, repaint: &impl Fn()) -> Result<u32, String> {
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("No se pudo crear la carpeta: {e}"))?;
    }
    let mut command = ffmpeg_command();
    command.args(["-hide_banner", "-loglevel", "info", "-nostats", "-nostdin", "-y"]).args(source);
    command.args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-c:v", "copy", "-c:a", "aac", "-movflags", "+faststart", "-progress", "pipe:1"]).arg(part);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("No se pudo lanzar ffmpeg: {e}"))?;
    let (stdout, mut stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    {
        let mut slot = s.child.lock().unwrap();
        let child = Tracked::new(child);
        // Cancelada mientras arrancaba: se suelta aquí mismo, que lo mata.
        if !s.cancelled.load(Ordering::Acquire) {
            *slot = Some(child);
        }
    }
    let errors = std::thread::spawn(move || {
        let mut raw = vec![];
        let _ = stderr.read_to_end(&mut raw);
        String::from_utf8_lossy(&raw).into_owned()
    });
    let mut got = 0.0f64;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(t) = progress_seconds(&line) {
            got = t;
            *s.state.lock().unwrap() = State::Running((t / seconds.max(1) as f64).clamp(0.0, 1.0) as f32);
            repaint();
        }
    }
    let status = s.child.lock().unwrap().take().and_then(|mut c| c.wait().ok());
    let log = errors.join().unwrap_or_default();
    if s.cancelled.load(Ordering::Acquire) {
        return Err("Exportación cancelada".into());
    }
    if !status.is_some_and(|st| st.success()) {
        return Err(friendly_error(&failure(&log)));
    }
    if got < 0.5 || !part.metadata().is_ok_and(|m| m.len() > 0) {
        return Err("El grabador no envió video de ese tramo".into());
    }
    if is_hevc(&log) {
        tag_hevc(part)?;
    }
    std::fs::rename(part, target).map_err(|e| format!("No se pudo guardar el archivo: {e}"))?;
    Ok(got.round() as u32)
}

/// Las líneas finales del registro: con `-loglevel info` lo anterior describe la entrada, y sus
/// cifras podrían confundirse con un código de error.
fn failure(log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty() && l.trim() != "Conversion failed!").collect();
    lines[lines.len().saturating_sub(3)..].join("\n")
}

/// Línea `out_time_us=…` de `-progress`.
fn progress_seconds(line: &str) -> Option<f64> {
    line.strip_prefix("out_time_us=")?.trim().parse::<i64>().ok().map(|us| us.max(0) as f64 / 1e6)
}

/// Si la entrada que describe ffmpeg trae video H.265.
fn is_hevc(log: &str) -> bool {
    log.lines().any(|l| l.contains("Video: hevc"))
}

/// QuickTime y la vista previa de macOS solo abren H.265 etiquetado `hvc1`: se reetiqueta en local.
fn tag_hevc(part: &Path) -> Result<(), String> {
    let tagged = part.with_extension("hvc1.mp4");
    let ok = ffmpeg_command()
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
        .arg(part)
        .args(["-map", "0", "-c", "copy", "-tag:v", "hvc1", "-movflags", "+faststart"])
        .arg(&tagged)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok && std::fs::rename(&tagged, part).is_ok() {
        return Ok(());
    }
    let _ = std::fs::remove_file(&tagged);
    Err("No se pudo preparar el video H.265".into())
}

/// Carpeta de los clips: `Películas/Iris` (o `Videos` en Windows).
pub fn clips_dir() -> PathBuf {
    crate::store::app_dir(&dirs::video_dir().unwrap_or_else(crate::store::data_dir))
}

/// Nombre de archivo del clip, sin pisar uno anterior.
pub fn clip_path(dir: &Path, camera: &str, date: chrono::NaiveDate, from: u32, to: u32) -> PathBuf {
    let camera: String = camera.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '-' }).collect();
    let t = |s: u32| format!("{:02}.{:02}.{:02}", s / 3600, s / 60 % 60, s % 60);
    let base = format!("{} {date} {}-{}", camera.trim(), t(from), t(to));
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{base}.mp4") } else { format!("{base} ({n}).mp4") }))
        .find(|p| !p.exists())
        .expect("siempre queda un nombre libre")
}

/// Muestra el archivo en el Finder o el Explorador.
pub fn reveal(path: &Path) {
    let mut c = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", path.display()));
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("iris-clip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn finish(e: &Export) -> State {
        let started = Instant::now();
        while matches!(e.state(), State::Running(_)) && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(20));
        }
        e.state()
    }

    #[test]
    fn names_never_overwrite_or_escape_the_folder() {
        let dir = temp();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let first = clip_path(&dir, "../Patio: 1", date, 3_725, 3_785);
        assert_eq!(first, dir.join("---Patio- 1 2026-12-04 01.02.05-01.03.05.mp4"));
        std::fs::write(&first, b"x").unwrap();
        assert!(clip_path(&dir, "../Patio: 1", date, 3_725, 3_785).to_string_lossy().ends_with("(2).mp4"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_ffmpeg_progress_and_codec() {
        assert_eq!(progress_seconds("out_time_us=2500000"), Some(2.5));
        assert_eq!(progress_seconds("out_time_us=N/A"), None);
        assert!(is_hevc("  Stream #0:0: Video: hevc (Main), yuv420p"));
        assert!(!is_hevc("  Stream #0:0: Video: h264 (High), yuv420p"));
    }

    #[test]
    fn writes_an_mp4_and_leaves_nothing_behind_on_failure() {
        if ffmpeg_command().arg("-version").stdout(Stdio::null()).status().is_err() {
            eprintln!("ffmpeg no disponible: prueba omitida");
            return;
        }
        let dir = temp();
        // Como la de un grabador: video ya comprimido y audio G.711.
        let input = dir.join("in.mkv");
        let made = ffmpeg_command()
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=3", "-f", "lavfi", "-i", "sine=sample_rate=8000:duration=3", "-c:v", "mpeg4", "-c:a", "pcm_alaw"])
            .arg(&input)
            .status()
            .unwrap();
        assert!(made.success());
        let source = vec!["-i".to_string(), input.to_string_lossy().into_owned()];
        let ok = Export::spawn(source, dir.join("clip.mp4"), 3, EventLog::default(), || {});
        assert_eq!(finish(&ok), State::Done(dir.join("clip.mp4"), 3));
        let bad = Export::spawn(dav_source("http://127.0.0.1:1/x".into()), dir.join("bad.mp4"), 3, EventLog::default(), || {});
        assert!(matches!(finish(&bad), State::Failed(_)));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name()).collect();
        let mut left = left;
        left.sort();
        assert_eq!(left, ["clip.mp4", "in.mkv"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
