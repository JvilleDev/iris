//! Última imagen de cada canal, guardada en disco: se muestra mientras el flujo conecta,
//! también recién abierta la app, en vez de una celda en negro.

use crate::stream::Frame;
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Cada cuánto se renueva la imagen de un canal que está reproduciendo.
const EVERY: Duration = Duration::from_secs(60);

/// Tamaño de la miniatura de la lista de canales. Se reduce aquí porque pintar la imagen entera
/// tan pequeña deja dientes de sierra.
const THUMB: (u32, u32) = (128, 72);

pub struct Snapshots {
    dir: PathBuf,
    /// Imagen entera, solo de los canales con flujo. `None`: ya se miró en disco y no había.
    textures: HashMap<Uuid, Option<egui::TextureHandle>>,
    /// Miniaturas de la lista, que es lo único que necesitan los demás canales (30 veces menos).
    thumbs: HashMap<Uuid, Option<egui::TextureHandle>>,
    /// La que se está mirando en grande desde la lista: una sola a la vez.
    peek: Option<(Uuid, egui::TextureHandle)>,
    saved: HashMap<Uuid, Instant>,
}

impl Snapshots {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { dir, textures: HashMap::new(), thumbs: HashMap::new(), peek: None, saved: HashMap::new() }
    }

    pub fn get(&self, id: Uuid) -> Option<&egui::TextureHandle> {
        self.textures.get(&id)?.as_ref()
    }

    /// La misma imagen en pequeño y a 16:9.
    pub fn thumb(&self, id: Uuid) -> Option<&egui::TextureHandle> {
        self.thumbs.get(&id)?.as_ref()
    }

    /// Lee la imagen guardada la primera vez que se pide el canal.
    pub fn load(&mut self, ctx: &egui::Context, id: Uuid) {
        let dir = &self.dir;
        self.textures.entry(id).or_insert_with(|| {
            let img = read(&file(dir, id))?;
            Some(full_texture(ctx, id, img.width(), img.height(), img.as_raw()))
        });
    }

    /// Como `load`, pero solo la miniatura: la imagen entera se lee y se descarta.
    pub fn load_thumb(&mut self, ctx: &egui::Context, id: Uuid) {
        let dir = &self.dir;
        self.thumbs.entry(id).or_insert_with(|| {
            let img = read(&file(dir, id))?;
            thumb_texture(ctx, id, img.width(), img.height(), img.as_raw())
        });
    }

    /// La imagen entera para mirarla un momento; no se acumula.
    pub fn peek(&mut self, ctx: &egui::Context, id: Uuid) -> Option<egui::TextureHandle> {
        if let Some(t) = self.get(id) {
            return Some(t.clone());
        }
        if self.peek.as_ref().is_none_or(|p| p.0 != id) {
            let img = read(&file(&self.dir, id))?;
            self.peek = Some((id, full_texture(ctx, id, img.width(), img.height(), img.as_raw())));
        }
        self.peek.as_ref().map(|p| p.1.clone())
    }

    pub fn due(&self, id: Uuid) -> bool {
        self.saved.get(&id).is_none_or(|t| t.elapsed() >= EVERY)
    }

    /// Renueva la imagen en memoria y la escribe en disco fuera del hilo de la interfaz.
    pub fn save(&mut self, ctx: &egui::Context, id: Uuid, frame: Arc<Frame>) {
        self.saved.insert(id, Instant::now());
        let (w, h) = (frame.width as u32, frame.height as u32);
        self.textures.insert(id, Some(full_texture(ctx, id, w, h, &frame.rgb)));
        self.thumbs.insert(id, thumb_texture(ctx, id, w, h, &frame.rgb));
        let path = file(&self.dir, id);
        std::thread::spawn(move || write(&path, &frame));
    }
}

fn file(dir: &Path, id: Uuid) -> PathBuf {
    dir.join(format!("{id}.jpg"))
}

fn read(path: &Path) -> Option<image::RgbImage> {
    Some(image::open(path).ok()?.into_rgb8())
}

fn full_texture(ctx: &egui::Context, id: Uuid, w: u32, h: u32, rgb: &[u8]) -> egui::TextureHandle {
    texture(ctx, format!("snapshot-{id}"), w, h, rgb)
}

fn thumb_texture(ctx: &egui::Context, id: Uuid, w: u32, h: u32, rgb: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::ImageBuffer::<image::Rgb<u8>, &[u8]>::from_raw(w, h, rgb)?;
    let small = image::imageops::thumbnail(&img, THUMB.0, THUMB.1);
    Some(texture(ctx, format!("thumb-{id}"), THUMB.0, THUMB.1, small.as_raw()))
}

fn texture(ctx: &egui::Context, name: String, w: u32, h: u32, rgb: &[u8]) -> egui::TextureHandle {
    ctx.load_texture(name, egui::ColorImage::from_rgb([w as usize, h as usize], rgb), egui::TextureOptions::LINEAR)
}

/// Por un temporal: cerrar la app a medias no deja una imagen cortada.
fn write(path: &Path, frame: &Frame) {
    let tmp = path.with_extension("tmp");
    let color = image::ExtendedColorType::Rgb8;
    if image::save_buffer_with_format(&tmp, &frame.rgb, frame.width as u32, frame.height as u32, color, image::ImageFormat::Jpeg).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_frame_is_read_back() {
        let dir = std::env::temp_dir().join(format!("iris-snap-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = file(&dir, Uuid::new_v4());
        assert!(read(&path).is_none());
        write(&path, &Frame { width: 16, height: 8, rgb: vec![200; 16 * 8 * 3], jpeg: None });
        let img = read(&path).expect("imagen");
        assert_eq!(img.dimensions(), (16, 8));
        let mut snapshots = Snapshots::new(dir.clone());
        let (ctx, id) = (egui::Context::default(), Uuid::new_v4());
        write(&file(&dir, id), &Frame { width: 16, height: 8, rgb: vec![200; 16 * 8 * 3], jpeg: None });
        snapshots.load_thumb(&ctx, id);
        assert_eq!(snapshots.thumb(id).expect("miniatura").size(), [128, 72]);
        assert!(snapshots.get(id).is_none(), "la lista no carga la imagen entera");
        assert_eq!(snapshots.peek(&ctx, id).expect("en grande").size(), [16, 8]);
        snapshots.load(&ctx, id);
        assert_eq!(snapshots.get(id).expect("imagen").size(), [16, 8]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
