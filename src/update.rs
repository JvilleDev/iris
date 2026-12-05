//! Actualización automática desde los releases de GitHub: al abrir (y cada 15 min) mira si hay una
//! versión nueva, la descarga, comprueba su SHA-256, reemplaza la app y borra lo descargado. La
//! versión nueva entra al reiniciar. Usa `curl`, que traen macOS y Windows 10+, para no meter TLS
//! en el binario.
//!
//! Solo se actualizan solos los paquetes publicados (compilados con `IRIS_VERSION`): ni
//! `cargo run` ni `./watch.sh` se pisan.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub const RELEASES: &str = "https://github.com/JvilleDev/iris/releases";
pub const VERSION: &str = match option_env!("IRIS_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
/// Cada cuánto se consulta si hay versión nueva.
const EVERY: Duration = Duration::from_secs(15 * 60);
/// Cada cuánto se reintenta una que no se pudo instalar: son ~15 MB por descarga.
const RETRY: Duration = Duration::from_secs(6 * 3600);

pub enum Update {
    /// Descargando la versión, con el tanto por ciento si se sabe el tamaño; al 100 se instala.
    Downloading(String, Option<u8>),
    /// Ya instalada; falta reiniciar.
    Ready(String),
    /// Hay versión nueva pero no se pudo instalar sola: (versión, motivo).
    Manual(String, String),
}

/// Lo que se reemplaza: el `.exe` en Windows, el `.app` en macOS.
struct Target {
    app: PathBuf,
    new: PathBuf,
    old: PathBuf,
}

fn target() -> Result<Target, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(windows) {
        Ok(Target { new: exe.with_extension("new"), old: exe.with_extension("old"), app: exe })
    } else if cfg!(target_os = "macos") {
        // …/Iris.app/Contents/MacOS/Iris
        let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app"));
        let app = app.ok_or("la app no se está ejecutando desde un .app")?.to_path_buf();
        Ok(Target { new: app.with_file_name(".Iris-update.app"), old: app.with_file_name(".Iris-old.app"), app })
    } else {
        Err("sin actualización automática en este sistema".into())
    }
}

/// Borra los restos de la actualización anterior y vigila si hay otra. `wake` repinta la ventana.
pub fn start(wake: impl Fn() + Send + 'static) -> Receiver<Update> {
    let (tx, rx) = mpsc::channel();
    if option_env!("IRIS_VERSION").is_none() || std::env::var_os("IRIS_NO_UPDATE").is_some() {
        return rx;
    }
    let spawned = std::thread::Builder::new().name("update".into()).spawn(move || {
        cleanup();
        // La última versión que no se pudo instalar y cuándo se intentó.
        let mut failed: Option<(String, Instant)> = None;
        loop {
            // Sin red o sin release nuevo no se molesta a nadie: se vuelve a mirar luego.
            if let Some(version) = newer().ok().flatten().filter(|v| worth_trying(failed.as_ref(), v)) {
                // Los reintentos de una versión que ya falló van callados.
                let retry = failed.as_ref().is_some_and(|f| f.0 == version);
                let result = install(&version, |percent| {
                    if !retry && tx.send(Update::Downloading(version.clone(), percent)).is_ok() {
                        wake();
                    }
                });
                let done = result.is_ok();
                if !done {
                    failed = Some((version.clone(), Instant::now()));
                }
                if done || !retry {
                    let update = match result {
                        Ok(()) => Update::Ready(version),
                        Err(e) => Update::Manual(version, e),
                    };
                    if tx.send(update).is_err() {
                        return;
                    }
                    wake();
                }
                if done {
                    return;
                }
            }
            std::thread::sleep(EVERY);
        }
    });
    drop(spawned);
    rx
}

/// Una versión que no se pudo instalar no se vuelve a descargar en cada consulta.
fn worth_trying(failed: Option<&(String, Instant)>, version: &str) -> bool {
    failed.is_none_or(|(v, at)| v != version || at.elapsed() >= RETRY)
}

/// Abre la versión recién instalada; quien llama debe cerrar esta.
pub fn relaunch() -> Result<(), String> {
    let t = target()?;
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg("-n").arg(&t.app);
        c
    } else {
        Command::new(&t.app)
    };
    command.spawn().map(drop).map_err(|e| e.to_string())
}

/// Versión publicada más reciente, si es posterior a esta.
pub fn newer() -> Result<Option<String>, String> {
    // La redirección de `releases/latest` trae el tag; no gasta cupo de la API de GitHub.
    let headers = run(curl().arg("--head").arg(format!("{RELEASES}/latest")))?;
    let tag = latest_tag(&headers).ok_or("no hay releases publicados")?;
    Ok(is_newer(&tag, VERSION).then(|| tag.trim_start_matches('v').to_string()))
}

/// Descarga la versión, la instala en el sitio de esta y borra lo descargado. `progress` recibe el
/// avance de la descarga cada vez que cambia.
pub fn install(version: &str, progress: impl FnMut(Option<u8>)) -> Result<(), String> {
    let t = target()?;
    let asset = if cfg!(windows) { "Iris-windows-x64-portable.exe" } else { "Iris-macos-universal.dmg" };
    let download = if cfg!(windows) { t.new.clone() } else { std::env::temp_dir().join(format!("iris-update-{}.dmg", std::process::id())) };
    let base = format!("{RELEASES}/download/v{version}");
    let result = (|| {
        let url = format!("{base}/{asset}");
        // Sin tamaño no hay porcentaje, pero la descarga sigue igual.
        let total = run(curl().arg("--head").arg(&url)).ok().and_then(|headers| content_length(&headers));
        run_watching(curl().arg("-o").arg(&download).arg(&url), &download, total, progress)?;
        let sums = run(curl().arg(format!("{base}/SHA256SUMS.txt")))?;
        let bytes = std::fs::read(&download).map_err(|e| e.to_string())?;
        if !checksum_matches(&sums, asset, &bytes) {
            return Err("la descarga no coincide con su SHA-256".to_string());
        }
        if cfg!(target_os = "macos") {
            unpack_dmg(&download, &t.new)?;
        }
        swap(&t.app, &t.new, &t.old).map_err(|e| format!("no se pudo reemplazar {}: {e}", t.app.display()))
    })();
    let _ = std::fs::remove_file(&download);
    if result.is_err() {
        remove(&t.new);
    } else {
        // En Windows el .exe en marcha no se deja borrar: lo hace `cleanup` en el próximo arranque.
        remove(&t.old);
        if cfg!(windows) {
            update_uninstall_entry(&t.app, version);
        }
    }
    result
}

fn cleanup() {
    let Ok(t) = target() else { return };
    remove(&t.new);
    // La versión anterior puede tardar un momento en cerrarse.
    for _ in 0..20 {
        remove(&t.old);
        if !t.old.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn remove(path: &Path) {
    let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
}

/// Pone `new` en el lugar de `app`, que pasa a `old`; si falla, `app` se queda como estaba.
fn swap(app: &Path, new: &Path, old: &Path) -> std::io::Result<()> {
    remove(old);
    std::fs::rename(app, old)?;
    std::fs::rename(new, app).inspect_err(|_| {
        let _ = std::fs::rename(old, app);
    })
}

fn unpack_dmg(dmg: &Path, to: &Path) -> Result<(), String> {
    let mount = dmg.with_extension("mnt");
    run(Command::new("hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(&mount).arg(dmg))?;
    remove(to);
    let copied = run(Command::new("ditto").arg(mount.join("Iris.app")).arg(to))
        .and_then(|_| run(Command::new("codesign").arg("--verify").arg(to)));
    let _ = run(Command::new("hdiutil").args(["detach", "-force"]).arg(&mount));
    copied.map(drop)
}

/// Si es la copia que puso el instalador, «Aplicaciones» de Windows muestra la versión nueva.
fn update_uninstall_entry(exe: &Path, version: &str) {
    if exe.with_file_name("uninstall.exe").exists() {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Iris";
        let _ = run(hidden(Command::new("reg")).args(["add", key, "/v", "DisplayVersion", "/d", version, "/f"]));
        // Quien instaló una versión anterior a los archivos .iris no tiene la asociación.
        let open = format!("\"{}\" \"%1\"", exe.display());
        for (key, value) in [(r"HKCU\Software\Classes\.iris", "Iris.Config"), (r"HKCU\Software\Classes\Iris.Config\shell\open\command", open.as_str())] {
            let _ = run(hidden(Command::new("reg")).args(["add", key, "/ve", "/d", value, "/f"]));
        }
    }
}

fn curl() -> Command {
    let mut c = hidden(Command::new("curl"));
    c.args(["--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--connect-timeout", "20", "--max-time", "600"]);
    c
}

fn hidden(#[allow(unused_mut)] mut c: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Como [`run`] para una descarga a `file`: mientras dura, informa de cuánto lleva.
fn run_watching(command: &mut Command, file: &Path, total: Option<u64>, mut progress: impl FnMut(Option<u8>)) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let failed = |e: std::io::Error| format!("{name}: {e}");
    // Un resto de un intento anterior contaría como avance.
    let _ = std::fs::remove_file(file);
    let mut last = None;
    // Con `--silent` curl solo escribe el motivo si falla: las tuberías no se llenan.
    let mut child = command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(failed)?;
    loop {
        let done = child.try_wait().map_err(failed)?.is_some();
        let now = percent(std::fs::metadata(file).map_or(0, |m| m.len()), total);
        if last != Some(now) {
            last = Some(now);
            progress(now);
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let out = child.wait_with_output().map_err(failed)?;
    if !out.status.success() {
        return Err(format!("{name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn percent(have: u64, total: Option<u64>) -> Option<u8> {
    total.filter(|t| *t > 0).map(|t| (have.saturating_mul(100) / t).min(100) as u8)
}

/// Tamaño de la última respuesta: las redirecciones anteriores traen `content-length: 0`.
fn content_length(headers: &str) -> Option<u64> {
    headers
        .lines()
        .filter_map(|l| l.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")))
        .last()
        .and_then(|(_, value)| value.trim().parse().ok())
        .filter(|n| *n > 0)
}

fn run(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Tag de la primera redirección a `…/releases/tag/<tag>`.
fn latest_tag(headers: &str) -> Option<String> {
    headers.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        if !name.eq_ignore_ascii_case("location") {
            return None;
        }
        Some(value.trim().split_once("/releases/tag/")?.1.to_string())
    })
}

/// `x.y.z` (con o sin `v`); las preversiones no cuentan.
fn parse_version(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

fn checksum_matches(sums: &str, asset: &str, bytes: &[u8]) -> bool {
    let actual = hex::encode(Sha256::digest(bytes));
    sums.lines().any(|l| {
        let mut f = l.split_whitespace();
        matches!((f.next(), f.next()), (Some(sum), Some(name)) if name.trim_start_matches('*') == asset && sum.eq_ignore_ascii_case(&actual))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_latest_tag_from_the_redirect() {
        let h = "HTTP/2 302 \r\ncontent-type: text/html\r\nLocation: https://github.com/JvilleDev/iris/releases/tag/v0.2.0\r\n\r\n";
        assert_eq!(latest_tag(h), Some("v0.2.0".into()));
        assert_eq!(latest_tag("HTTP/2 302\r\nlocation: https://github.com/JvilleDev/iris/releases\r\n"), None);
    }

    #[test]
    fn only_later_versions_count() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.2.0"));
        assert!(!is_newer("v0.3.0-beta", "0.1.0"));
    }

    #[test]
    fn a_failed_version_waits_but_a_newer_one_does_not() {
        let failed = ("0.3.0".to_string(), Instant::now());
        assert!(worth_trying(None, "0.3.0"));
        assert!(!worth_trying(Some(&failed), "0.3.0"));
        assert!(worth_trying(Some(&failed), "0.3.1"));
    }

    #[test]
    fn the_size_is_that_of_the_final_response() {
        let h = "HTTP/2 302 \r\ncontent-length: 0\r\n\r\nHTTP/2 200 \r\nContent-Length: 2000\r\n\r\n";
        assert_eq!(content_length(h), Some(2000));
        assert_eq!(content_length("HTTP/2 302 \r\ncontent-length: 0\r\n"), None);
        assert_eq!(percent(500, Some(2000)), Some(25));
        assert_eq!(percent(3000, Some(2000)), Some(100));
        assert_eq!(percent(500, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_download_reports_its_progress_and_why_it_failed() {
        let file = std::env::temp_dir().join(format!("iris-progress-{}", uuid::Uuid::new_v4()));
        let mut seen = vec![];
        let mut sh = Command::new("sh");
        sh.args(["-c", "printf aaaaa > \"$0\"; sleep 0.6; printf aaaaa >> \"$0\""]).arg(&file);
        run_watching(&mut sh, &file, Some(10), |p| seen.push(p)).unwrap();
        assert!(seen.contains(&Some(50)), "{seen:?}");
        assert_eq!(seen.last(), Some(&Some(100)));
        let error = run_watching(Command::new("sh").args(["-c", "echo roto >&2; exit 1"]), &file, None, |_| {}).unwrap_err();
        assert!(error.contains("roto"), "{error}");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn checks_the_download_against_its_own_line() {
        let sums = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a.exe\n";
        assert!(checksum_matches(sums, "a.exe", b"abc"));
        assert!(!checksum_matches(sums, "a.exe", b"abd"));
        assert!(!checksum_matches(sums, "b.exe", b"abc"));
    }

    #[test]
    fn swap_replaces_and_rolls_back() {
        let dir = std::env::temp_dir().join(format!("iris-swap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (app, new, old) = (dir.join("app"), dir.join("new"), dir.join("old"));
        std::fs::write(&app, "v1").unwrap();
        assert!(swap(&app, &new, &old).is_err(), "sin descarga");
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "v1");
        std::fs::write(&new, "v2").unwrap();
        swap(&app, &new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&app).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "v1");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
