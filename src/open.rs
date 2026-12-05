//! Archivos que el sistema pide abrir: por argumento (Windows, consola), por el Finder (macOS,
//! que los entrega como evento a la app, ya esté abierta o no) o desde una segunda instancia.

use eframe::egui;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static INBOX: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WAKE: OnceLock<egui::Context> = OnceLock::new();

/// Archivo en la carpeta de datos con el puerto de la instancia que escucha.
const PORT_FILE: &str = "instance.port";
const GREETING: &str = "iris";
const MAX_REQUEST: u64 = 8 * 1024;

/// Encola los `.iris` y trae la ventana al frente. Si no hay ninguno no toca nada: se llama en
/// cada fotograma con lo soltado sobre la ventana, casi siempre vacío. Devuelve si encoló algo.
pub fn push(paths: impl IntoIterator<Item = PathBuf>) -> bool {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| is_config(p)).collect();
    if paths.is_empty() {
        return false;
    }
    INBOX.lock().unwrap().extend(paths);
    if let Some(ctx) = WAKE.get() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
    true
}

pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut INBOX.lock().unwrap())
}

pub fn attach(ctx: &egui::Context) {
    let _ = WAKE.set(ctx.clone());
}

pub fn is_config(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::share::EXTENSION))
}

/// Si otra instancia ya está abierta, le pasa los archivos y devuelve `true`. En macOS no hace
/// falta: el sistema se los entrega a la que hay.
pub fn hand_over(dir: &Path, paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let send = || -> Option<()> {
        let port: u16 = std::fs::read_to_string(dir.join(PORT_FILE)).ok()?.trim().parse().ok()?;
        let stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_millis(500)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
        // El puerto puede haber pasado a otro programa: solo vale si saluda como Iris.
        let mut greeting = String::new();
        BufReader::new(&stream).read_line(&mut greeting).ok()?;
        if greeting.trim() != GREETING {
            return None;
        }
        for path in paths {
            writeln!(&stream, "{}", std::path::absolute(path).ok()?.display()).ok()?;
        }
        Some(())
    };
    send().is_some()
}

/// Queda a la espera de los archivos de futuras instancias. Solo en el propio equipo, y lo único
/// que se acepta es una ruta `.iris`, que además pide confirmación.
pub fn listen(dir: &Path) {
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return };
    let Ok(address) = listener.local_addr() else { return };
    if std::fs::write(dir.join(PORT_FILE), address.port().to_string()).is_err() {
        return;
    }
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            if writeln!(&stream, "{GREETING}").is_err() {
                continue;
            }
            let paths: Vec<PathBuf> = BufReader::new((&stream).take(MAX_REQUEST)).lines().map_while(Result::ok).map(PathBuf::from).collect();
            push(paths);
        }
    });
}

/// Engancha en la app de Cocoa la entrega de archivos del Finder. Se llama con el bucle de eventos
/// ya creado y sin arrancar, para no perder el archivo con el que se abrió la app.
#[cfg(target_os = "macos")]
pub fn install_finder_handler() {
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSArray, NSURL};

    extern "C-unwind" fn open_urls(_this: &AnyObject, _cmd: Sel, _app: &AnyObject, urls: &NSArray<NSURL>) {
        push(urls.iter().filter_map(|url| url.path()).map(|p| PathBuf::from(p.to_string())));
    }

    // SAFETY: en el hilo principal. winit ya puso su delegado y no implementa este método; se le
    // añade con la firma que declara `NSApplicationDelegate` y se vuelve a asignar para que AppKit
    // vea la novedad.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        let Some(delegate_ref) = delegate.as_ref() else { return };
        let class = delegate_ref.class() as *const _ as *mut _;
        let imp: Imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>), Imp>(open_urls);
        objc2::ffi::class_addMethod(class, sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![app, setDelegate: none];
        let _: () = msg_send![app, setDelegate: delegate];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_open_does_not_ask_for_focus() {
        assert!(!push(Vec::new()));
        assert!(!push([PathBuf::from("notas.txt")]));
    }

    #[test]
    fn a_second_instance_hands_its_files_to_the_first() {
        let dir = std::env::temp_dir().join(format!("iris-open-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("casa.iris");
        assert!(!hand_over(&dir, std::slice::from_ref(&file)), "nadie escucha");
        listen(&dir);
        assert!(!hand_over(&dir, &[]), "sin archivos se abre otra ventana");
        assert!(hand_over(&dir, &[file.clone(), dir.join("otro.txt")]));
        let mut got = vec![];
        for _ in 0..200 {
            got.extend(take());
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(got, [file]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
