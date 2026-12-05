//! Detección de personas con el framework Vision de macOS (cuerpo completo + rostros),
//! sobre los JPEG de los flujos (SD o HD). Coordenadas normalizadas 0..1 con origen arriba-izquierda.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn intersection_area(&self, o: &Rect) -> f32 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
    /// Intersección relativa al área menor (detecta cajas anidadas).
    pub fn overlap(&self, o: &Rect) -> f32 {
        let min_area = (self.w * self.h).min(o.w * o.h);
        if min_area > 0.0 { self.intersection_area(o) / min_area } else { 0.0 }
    }
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Detection {
    pub rect: Rect,
    pub confidence: f32,
}

#[derive(Default)]
struct Shared {
    /// Por cámara, el último JPEG entregado que aún no se ha analizado y su proporción real.
    next: Mutex<HashMap<Uuid, (Arc<Vec<u8>>, Option<f32>)>>,
    detections: Mutex<HashMap<Uuid, Vec<Detection>>>,
    stop: AtomicBool,
}

/// Un solo hilo para todas las cámaras que se le den: con la rejilla llena cada una se
/// refresca más despacio, pero Vision nunca ocupa más que ese hilo.
pub struct PersonDetector {
    shared: Arc<Shared>,
    last: HashMap<Uuid, Arc<Vec<u8>>>,
}

impl PersonDetector {
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let shared = Arc::new(Shared::default());
        if !backend::AVAILABLE {
            return Self { shared, last: HashMap::new() };
        }
        let s = shared.clone();
        std::thread::Builder::new()
            .name("vision".into())
            .spawn(move || {
                while !s.stop.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(200));
                    // Una ronda: un frame de cada cámara que haya traído uno nuevo.
                    let round = std::mem::take(&mut *s.next.lock().unwrap());
                    for (id, (jpeg, aspect)) in round {
                        if s.stop.load(Ordering::Acquire) {
                            return;
                        }
                        let wide = aspect.and_then(|a| widened(&jpeg, a));
                        let fresh = analyze(wide.as_deref().unwrap_or(&jpeg));
                        let mut all = s.detections.lock().unwrap();
                        let merged = merge_with_previous(fresh, all.get(&id).map_or(&[], Vec::as_slice));
                        all.insert(id, merged);
                        drop(all);
                        ctx.request_repaint();
                    }
                }
            })
            .expect("spawn vision thread");
        Self { shared, last: HashMap::new() }
    }

    /// Deja un frame de la cámara `id` para analizar; el que estuviera esperando se descarta y
    /// repetirlo no hace nada. `aspect`: proporción con la que se ve, si la imagen se estira.
    pub fn submit(&mut self, id: Uuid, jpeg: &Arc<Vec<u8>>, aspect: Option<f32>) {
        if !self.last.get(&id).is_some_and(|l| Arc::ptr_eq(l, jpeg)) {
            self.last.insert(id, jpeg.clone());
            self.shared.next.lock().unwrap().insert(id, (jpeg.clone(), aspect));
        }
    }

    /// Olvida las cámaras que ya no están a la vista.
    pub fn retain(&mut self, ids: &[Uuid]) {
        self.last.retain(|id, _| ids.contains(id));
        self.shared.next.lock().unwrap().retain(|id, _| ids.contains(id));
        self.shared.detections.lock().unwrap().retain(|id, _| ids.contains(id));
    }

    pub fn detections(&self, id: Uuid) -> Vec<Detection> {
        self.shared.detections.lock().unwrap().get(&id).cloned().unwrap_or_default()
    }
}

impl Drop for PersonDetector {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }
}

/// Hay DVR que comprimen la imagen en horizontal (p. ej. 960×1080 para un 16:9) y con las
/// personas así de estrechas Vision no las reconoce: se devuelven a `aspect` antes de analizar.
/// `None` si el JPEG ya está cerca de esa proporción. Las cajas, normalizadas, no cambian.
fn widened(jpeg: &[u8], aspect: f32) -> Option<Vec<u8>> {
    let size = image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg).into_dimensions().ok()?;
    if size.0 as f32 / size.1 as f32 >= aspect * 0.9 {
        return None;
    }
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?.into_rgb8();
    let w = (size.1 as f32 * aspect).min(1920.0);
    let img = image::imageops::resize(&img, w as u32, (w / aspect) as u32, image::imageops::FilterType::Triangle);
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut out).encode_image(&img).ok()?;
    Some(out)
}

/// Añade `rect` si su centro no cae dentro de una caja ya aceptada (evita duplicados anidados).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn push_unique(out: &mut Vec<Detection>, rect: Rect, confidence: f32) {
    let (cx, cy) = rect.center();
    let nested = out.iter().any(|d| cx >= d.rect.x && cx <= d.rect.x + d.rect.w && cy >= d.rect.y && cy <= d.rect.y + d.rect.h);
    if !nested {
        out.push(Detection { rect, confidence });
    }
}

/// Conserva cajas del ciclo anterior no re-detectadas (confianza ×0.85, mínimo 0.3) para que no parpadeen.
pub fn merge_with_previous(mut fresh: Vec<Detection>, previous: &[Detection]) -> Vec<Detection> {
    for p in previous {
        if !fresh.iter().any(|d| d.rect.overlap(&p.rect) > 0.3) {
            let faded = p.confidence * 0.85;
            if faded > 0.3 {
                fresh.push(Detection { rect: p.rect, confidence: faded });
            }
        }
    }
    fresh.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
    fresh
}

/// Detección con Vision (solo macOS).
#[cfg(target_os = "macos")]
mod backend {
    use super::{push_unique, Detection, Rect};
    use objc2::rc::autoreleasepool;
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{VNDetectFaceRectanglesRequest, VNDetectHumanRectanglesRequest, VNImageRequestHandler, VNRequest};

    pub const AVAILABLE: bool = true;

    pub fn analyze(jpeg: &[u8]) -> Vec<Detection> {
        autoreleasepool(|_| analyze_inner(jpeg))
    }

fn analyze_inner(jpeg: &[u8]) -> Vec<Detection> {
    let data = NSData::with_bytes(jpeg);
    let options = NSDictionary::new();
    let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &options);

    let humans = unsafe { VNDetectHumanRectanglesRequest::new() };
    let faces = unsafe { VNDetectFaceRectanglesRequest::new() };
    let requests: [&VNRequest; 2] = [&humans, &faces];
    let arr = NSArray::from_slice(&requests);
    if handler.performRequests_error(&arr).is_err() {
        return vec![];
    }

    let mut out = vec![];
    if let Some(results) = unsafe { humans.results() } {
        for obs in results.iter() {
            let conf = unsafe { obs.confidence() };
            if conf > 0.15 {
                push_unique(&mut out, to_rect(unsafe { obs.boundingBox() }), conf);
            }
        }
    }
    if let Some(results) = unsafe { faces.results() } {
        for obs in results.iter() {
            let conf = unsafe { obs.confidence() };
            if conf > 0.4 {
                push_unique(&mut out, to_rect(unsafe { obs.boundingBox() }), conf);
            }
        }
    }
    out
}

/// Vision usa origen abajo-izquierda; se pasa a arriba-izquierda.
fn to_rect(bb: objc2_foundation::NSRect) -> Rect {
    Rect { x: bb.origin.x as f32, y: (1.0 - bb.origin.y - bb.size.height) as f32, w: bb.size.width as f32, h: bb.size.height as f32 }
}
}

/// Windows/Linux: sin detector nativo todavía; la vista HD funciona sin cajas.
#[cfg(not(target_os = "macos"))]
mod backend {
    use super::Detection;
    pub const AVAILABLE: bool = false;
    pub fn analyze(_jpeg: &[u8]) -> Vec<Detection> {
        vec![]
    }
}

use backend::analyze;

#[cfg(test)]
mod tests {
    use super::*;

    /// Vision se invoca de verdad: una imagen sin personas no debe producir cajas ni fallar.
    #[test]
    fn vision_runs_on_blank_jpeg() {
        let img = image::RgbImage::from_pixel(320, 240, image::Rgb([30, 60, 90]));
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&img).unwrap();
        assert!(analyze(&jpeg).is_empty());
    }

    #[test]
    fn squeezed_frames_are_widened_before_analysing() {
        let jpeg = |w, h| {
            let mut out = vec![];
            image::codecs::jpeg::JpegEncoder::new(&mut out).encode_image(&image::RgbImage::new(w, h)).unwrap();
            out
        };
        let wide = widened(&jpeg(960, 1080), 16.0 / 9.0).unwrap();
        let img = image::load_from_memory(&wide).unwrap();
        assert_eq!((img.width(), img.height()), (1920, 1080));
        assert!(widened(&jpeg(1280, 720), 16.0 / 9.0).is_none());
    }

    #[test]
    fn persistence_fades_and_drops() {
        let r = Rect { x: 0.1, y: 0.1, w: 0.2, h: 0.4 };
        let prev = vec![Detection { rect: r, confidence: 0.9 }];
        let m = merge_with_previous(vec![], &prev);
        assert!((m[0].confidence - 0.765).abs() < 1e-4);
        // Una detección nueva solapada reemplaza a la antigua.
        let m = merge_with_previous(vec![Detection { rect: r, confidence: 0.5 }], &prev);
        assert_eq!(m.len(), 1);
        // Confianza baja desaparece.
        assert!(merge_with_previous(vec![], &[Detection { rect: r, confidence: 0.33 }]).is_empty());
    }
}
