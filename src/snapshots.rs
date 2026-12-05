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

pub struct Snapshots {
    dir: PathBuf,
    /// `None`: ya se miró en disco y no había.
    textures: HashMap<Uuid, Option<egui::TextureHandle>>,
    saved: HashMap<Uuid, Instant>,
}

impl Snapshots {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { dir, textures: HashMap::new(), saved: HashMap::new() }
    }

    pub fn get(&self, id: Uuid) -> Option<&egui::TextureHandle> {
        self.textures.get(&id)?.as_ref()
    }

    /// Lee la imagen guardada la primera vez que se pide el canal.
    pub fn load(&mut self, ctx: &egui::Context, id: Uuid) {
        let dir = &self.dir;
        self.textures.entry(id).or_insert_with(|| {
            let img = read(&file(dir, id))?;
            Some(ctx.load_texture(format!("snapshot-{id}"), img, egui::TextureOptions::LINEAR))
        });
    }

    pub fn due(&self, id: Uuid) -> bool {
        self.saved.get(&id).is_none_or(|t| t.elapsed() >= EVERY)
    }

    /// Renueva la imagen en memoria y la escribe en disco fuera del hilo de la interfaz.
    pub fn save(&mut self, ctx: &egui::Context, id: Uuid, frame: Arc<Frame>) {
        self.saved.insert(id, Instant::now());
        let img = egui::ColorImage::from_rgb([frame.width, frame.height], &frame.rgb);
        self.textures.insert(id, Some(ctx.load_texture(format!("snapshot-{id}"), img, egui::TextureOptions::LINEAR)));
        let path = file(&self.dir, id);
        std::thread::spawn(move || write(&path, &frame));
    }
}

fn file(dir: &Path, id: Uuid) -> PathBuf {
    dir.join(format!("{id}.jpg"))
}

fn read(path: &Path) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?.into_rgb8();
    Some(egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw()))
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
        assert_eq!(read(&path).expect("imagen").size, [16, 8]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
