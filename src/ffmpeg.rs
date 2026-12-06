//! Obtiene FFmpeg por usuario cuando no hay uno disponible.
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Mutex, OnceLock}, time::{Duration, Instant}};

const BASE: &str = "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";
static STATE: OnceLock<Mutex<(Option<PathBuf>, Option<(Instant, String)>)>> = OnceLock::new();

#[allow(unused_mut)]
fn hidden(mut command: Command) -> Command {
    #[cfg(windows)] { use std::os::windows::process::CommandExt; command.creation_flags(0x0800_0000); }
    command
}
fn works(path: &Path) -> bool {
    hidden(Command::new(path)).arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
fn asset(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    match (os, arch) {
        ("windows", "x86_64") => Some(("ffmpeg-win32-x64", "04e1307997530f9cf2fe35cba2ca7e8875ca91da02f89d6c7243df819c94ad00")),
        ("macos", "aarch64") => Some(("ffmpeg-darwin-arm64", "a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584")),
        ("macos", "x86_64") => Some(("ffmpeg-darwin-x64", "ebdddc936f61e14049a2d4b549a412b8a40deeff6540e58a9f2a2da9e6b18894")),
        _ => None,
    }
}
fn arch() -> &'static str {
    #[cfg(target_os = "macos")]
    if cfg!(target_arch = "x86_64") && Command::new("sysctl").args(["-in", "sysctl.proc_translated"]).output().is_ok_and(|o| o.stdout.starts_with(b"1")) { return "aarch64"; }
    std::env::consts::ARCH
}
fn find() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut candidates = vec![];
    if let Ok(exe) = std::env::current_exe() { candidates.push(exe.with_file_name(name)); }
    candidates.push(crate::store::data_dir().join("bin").join(name));
    let known: &[&str] = if cfg!(target_os = "macos") { &["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] } else if cfg!(windows) { &["C:\\ffmpeg\\bin\\ffmpeg.exe", "C:\\Program Files\\ffmpeg\\bin\\ffmpeg.exe"] } else { &["/usr/bin/ffmpeg", "/usr/local/bin/ffmpeg"] };
    candidates.extend(known.iter().map(PathBuf::from));
    if let Some(paths) = std::env::var_os("PATH") { candidates.extend(std::env::split_paths(&paths).map(|p| p.join(name))); }
    candidates.into_iter().find(|p| p.is_file() && works(p))
}
fn install() -> Result<PathBuf, String> {
    install_in(&crate::store::data_dir().join("bin"))
}
fn install_in(dir: &Path) -> Result<PathBuf, String> {
    let (name, checksum) = asset(std::env::consts::OS, arch()).ok_or("no hay un FFmpeg automático para esta arquitectura")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let target = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let temp = dir.join(format!("ffmpeg-{}.download", std::process::id()));
    let result = (|| {
        let output = hidden(Command::new("curl")).args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "20", "--max-time", "600", "-o"]).arg(&temp).arg(format!("{BASE}/{name}")).output().map_err(|e| format!("no se pudo iniciar curl: {e}"))?;
        if !output.status.success() { return Err(format!("descarga de FFmpeg: {}", String::from_utf8_lossy(&output.stderr).trim())); }
        let file = std::fs::File::open(&temp).map_err(|e| e.to_string())?;
        let mut reader = std::io::BufReader::new(file);
        let mut hasher = Sha256::new();
        std::io::copy(&mut reader, &mut hasher).map_err(|e| e.to_string())?;
        if format!("{:x}", hasher.finalize()) != checksum { return Err("la comprobación SHA-256 de FFmpeg falló".into()); }
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?; }
        // En Windows la extensión .exe es necesaria para ejecutar el archivo.
        let executable = temp.with_extension(if cfg!(windows) { "exe" } else { "ready" });
        std::fs::rename(&temp, &executable).map_err(|e| e.to_string())?;
        if !works(&executable) { let _ = std::fs::remove_file(&executable); return Err("el FFmpeg descargado no se puede ejecutar".into()); }
        if target.exists() { std::fs::remove_file(&target).map_err(|e| e.to_string())?; }
        std::fs::rename(&executable, &target).map_err(|e| e.to_string())?;
        Ok(target)
    })();
    let _ = std::fs::remove_file(temp);
    result
}
pub fn path() -> Result<PathBuf, String> {
    let mut state = STATE.get_or_init(|| Mutex::new((None, None))).lock().unwrap();
    if let Some(path) = &state.0 { if path.exists() { return Ok(path.clone()); } }
    if let Some(path) = find() { state.0 = Some(path.clone()); return Ok(path); }
    if let Some((at, error)) = &state.1 { if at.elapsed() < Duration::from_secs(60) { return Err(error.clone()); } }
    let path = match install() { Ok(path) => path, Err(error) => { state.1 = Some((Instant::now(), error.clone())); return Err(error); } };
    state.0 = Some(path.clone());
    Ok(path)
}
pub fn start() { let _ = std::thread::Builder::new().name("ffmpeg-install".into()).spawn(|| { let _ = path(); }); }

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn install_downloads_and_runs_when_requested() {
        if std::env::var_os("IRIS_TEST_FFMPEG_DOWNLOAD").is_none() { return; }
        let dir = std::env::temp_dir().join(format!("iris-ffmpeg-test-{}", std::process::id()));
        let result = install_in(&dir);
        if let Ok(path) = &result { assert!(works(path)); }
        let _ = std::fs::remove_dir_all(dir);
        result.unwrap();
    }
    #[test] fn selects_supported_binaries() {
        assert_eq!(asset("windows", "x86_64").unwrap().0, "ffmpeg-win32-x64");
        assert_eq!(asset("macos", "aarch64").unwrap().0, "ffmpeg-darwin-arm64");
        assert_eq!(asset("macos", "x86_64").unwrap().0, "ffmpeg-darwin-x64");
        assert!(asset("windows", "aarch64").is_none());
    }
}
