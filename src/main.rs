// Windows en release: sin ventana de consola detrás de la app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod anim;
mod app;
mod children;
mod detect;
mod deviceinfo;
mod devices;
mod discovery;
mod export;
mod ffmpeg;
mod icons;
mod live;
mod log;
mod model;
mod onvif;
mod open;
mod p2p;
mod playback;
mod recordings;
mod rtsp;
mod share;
mod snapshots;
mod store;
mod stream;
mod theme;
mod update;
mod usage;
mod viewer;
mod views;
mod widgets;

use eframe::egui;

/// `iris --info [ip]`: consulta y muestra la información de los hosts guardados (sin abrir la GUI).
fn print_info(filter: Option<&str>) {
    let store = store::Store::load(log::EventLog::default());
    for h in store.hosts.iter().filter(|h| filter.map(|f| h.host == f).unwrap_or(true)) {
        let info = deviceinfo::fetch(h, &log::EventLog::default());
        println!("{} ({}, {})\n{}", h.name, h.address(), h.brand.label(), serde_json::to_string_pretty(&info).unwrap_or_default());
    }
}

/// `iris --recordings <canal> [AAAA-MM-DD]`: lista los tramos grabados en los NVR guardados.
fn print_recordings(channel: u32, date: Option<&str>) {
    let store = store::Store::load(log::EventLog::default());
    let date = date.and_then(|d| d.parse().ok()).unwrap_or_else(|| chrono::Local::now().date_naive());
    for h in store.hosts.iter().filter(|h| recordings::supported(h)) {
        match recordings::search(h, channel, date, &log::EventLog::default()) {
            Ok(list) => {
                println!("{} · canal {channel} · {date} · {} tramos", h.name, list.len());
                for s in list {
                    println!("  {} – {}{}", recordings::clock(s.start), recordings::clock(s.end), if s.event { "  (evento)" } else { "" });
                }
            }
            Err(e) => println!("{}: {e}", h.name),
        }
    }
}

/// `iris --update`: busca e instala la última versión sin abrir la GUI.
fn run_update() {
    let result = update::newer().and_then(|v| match v {
        Some(v) => update::install(&v, |p| {
            if let Some(p) = p {
                eprint!("\rDescargando {v}… {p} %{}", if p == 100 { "\n" } else { "" });
            }
        })
        .map(|()| format!("Actualizado: {} → {v}", update::VERSION)),
        None => Ok(format!("Ya está al día ({})", update::VERSION)),
    });
    match result {
        Ok(m) => println!("{m}"),
        Err(e) => {
            eprintln!("No se pudo actualizar: {e}");
            std::process::exit(1);
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--update").unwrap_or(false) {
        run_update();
        return Ok(());
    }
    if args.get(1).map(|a| a == "--info").unwrap_or(false) {
        print_info(args.get(2).map(|s| s.as_str()));
        return Ok(());
    }
    if args.get(1).map(|a| a == "--recordings").unwrap_or(false) {
        print_recordings(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1), args.get(3).map(|s| s.as_str()));
        return Ok(());
    }
    // Archivos `.iris` con los que se abre la app.
    let files: Vec<std::path::PathBuf> = args.iter().skip(1).map(std::path::PathBuf::from).filter(|p| open::is_config(p)).collect();
    if !cfg!(target_os = "macos") {
        let dir = store::data_dir();
        if open::hand_over(&dir, &files) {
            return Ok(());
        }
        open::listen(&dir);
    }
    open::push(files);
    children::install();
    ffmpeg::start();
    let mut viewport = egui::ViewportBuilder::default().with_title("Iris").with_inner_size([1440.0, 900.0]).with_min_inner_size([960.0, 600.0]);
    // Icono de la ventana y del Dock (también con `cargo run`, sin .app).
    viewport = viewport.with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo/icon-512.png")).expect("icono PNG válido"));
    if cfg!(target_os = "macos") {
        // Barra de título integrada: la barra superior de la app ocupa esa franja (deja sitio a los semáforos).
        viewport = viewport.with_fullsize_content_view(true).with_title_shown(false).with_titlebar_shown(false);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    run(options)
}

fn creator() -> eframe::AppCreator<'static> {
    Box::new(|cc| Ok(Box::new(app::App::new(cc))))
}

/// Con el bucle de eventos a mano para engancharse a la app de Cocoa antes de que arranque.
#[cfg(target_os = "macos")]
fn run(options: eframe::NativeOptions) -> eframe::Result {
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    open::install_finder_handler();
    let mut app = eframe::create_native("Iris", options, creator(), &event_loop);
    event_loop.run_app(&mut app)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn run(options: eframe::NativeOptions) -> eframe::Result {
    eframe::run_native("Iris", options, creator())
}
