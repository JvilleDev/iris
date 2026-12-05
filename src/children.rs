//! Limpieza de los ffmpeg que lanza la app. Cada uno muere al soltar su [`Tracked`]; además, si el
//! proceso sale sin soltar nada (Cmd+Q, Ctrl+C, `kill`) se matan los que sigan anotados, y al
//! arrancar se barren los huérfanos de una ejecución que cayó sin poder hacerlo.

use std::ops::{Deref, DerefMut};
use std::process::Child;
use std::sync::atomic::{AtomicI32, Ordering};

/// Vivos a la vez, con margen: rejilla, pantalla completa, grabación y exportación son ~20.
const SLOTS: usize = 128;
/// Atómicos y sin reservas de memoria: se recorren desde un manejador de señales.
static PIDS: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];

/// Un proceso hijo que no sobrevive a quien lo guarda.
pub struct Tracked(Child);

impl Tracked {
    pub fn new(child: Child) -> Self {
        let pid = child.id() as i32;
        let _ = PIDS.iter().any(|s| s.compare_exchange(0, pid, Ordering::AcqRel, Ordering::Relaxed).is_ok());
        Self(child)
    }
}

impl Deref for Tracked {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Tracked {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        let pid = self.0.id() as i32;
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = PIDS.iter().any(|s| s.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Relaxed).is_ok());
    }
}

#[cfg(unix)]
extern "C" fn kill_all() {
    for slot in &PIDS {
        let pid = slot.load(Ordering::Acquire);
        if pid > 0 {
            // SAFETY: `kill` es segura en un manejador de señales; el PID es de un hijo sin recoger.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(unix)]
extern "C" fn on_signal(signal: libc::c_int) {
    kill_all();
    // SAFETY: se restaura la acción por defecto y se repite la señal para salir como siempre.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// Se llama una vez al arrancar: engancha las salidas y barre huérfanos anteriores.
#[cfg(unix)]
pub fn install() {
    // SAFETY: ambos manejadores solo leen atómicos y llaman a funciones seguras en señales.
    unsafe {
        libc::atexit(kill_all);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(signal, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    let Ok(list) = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,command="]).output() else { return };
    for pid in String::from_utf8_lossy(&list.stdout).lines().filter_map(orphan) {
        // SAFETY: señal a un proceso identificado como ffmpeg nuestro y sin padre.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

// shortcut: en Windows solo actúa `Tracked`; si quedan ffmpeg tras cerrar, meterlos en un Job Object.
#[cfg(not(unix))]
pub fn install() {}

/// PID de una línea de `ps` si es un ffmpeg lanzado por esta app (por sus argumentos) cuyo padre
/// ya no existe (lo adoptó el PID 1).
#[cfg(unix)]
fn orphan(line: &str) -> Option<i32> {
    let mut fields = line.split_whitespace();
    let (pid, parent, program) = (fields.next()?.parse().ok()?, fields.next()?, fields.next()?);
    let live = line.ends_with("-f framecrc pipe:2");
    let export = line.contains("-progress pipe:1") && line.ends_with(".part.mp4");
    (parent == "1" && program.ends_with("ffmpeg") && (live || export)).then_some(pid)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_our_orphans_are_swept() {
        let live = "/opt/homebrew/bin/ffmpeg -i rtsp://x -f mjpeg pipe:1 -map 0:v:0 -c:v copy -f framecrc pipe:2";
        assert_eq!(orphan(&format!("  812     1 {live}")), Some(812));
        assert_eq!(orphan(&format!("  812  4000 {live}")), None, "tiene padre: es de una app abierta");
        assert_eq!(orphan("  9 1 ffmpeg -i a -progress pipe:1 /x/Iris/clip.part.mp4"), Some(9));
        assert_eq!(orphan("  9 1 /usr/bin/ffmpeg -i a.mov b.mp4"), None, "de otro programa");
    }

    #[test]
    fn dropping_a_tracked_child_kills_it() {
        let child = Tracked::new(std::process::Command::new("sleep").arg("30").spawn().unwrap());
        let pid = child.id() as i32;
        let listed = || PIDS.iter().any(|s| s.load(Ordering::Acquire) == pid);
        assert!(listed());
        drop(child);
        assert!(!listed());
        // SAFETY: la señal 0 solo comprueba si el proceso existe.
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    }
}
