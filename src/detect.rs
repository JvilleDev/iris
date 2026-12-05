//! Detección de personas con el framework Vision de macOS (cuerpo completo + rostros),
//! sobre los JPEG del stream HD. Coordenadas normalizadas 0..1 con origen arriba-izquierda.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    /// Último JPEG entregado que aún no se ha analizado.
    next: Mutex<Option<Arc<Vec<u8>>>>,
    detections: Mutex<Vec<Detection>>,
    stop: AtomicBool,
}

pub struct PersonDetector {
    shared: Arc<Shared>,
    last: Option<Arc<Vec<u8>>>,
}

impl PersonDetector {
    pub fn spawn(ctx: eframe::egui::Context) -> Self {
        let shared = Arc::new(Shared::default());
        if !backend::AVAILABLE {
            return Self { shared, last: None };
        }
        let s = shared.clone();
        std::thread::Builder::new()
            .name("vision".into())
            .spawn(move || {
                let mut previous: Vec<Detection> = vec![];
                while !s.stop.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(200));
                    let Some(jpeg) = s.next.lock().unwrap().take() else { continue };
                    let fresh = analyze(&jpeg);
                    let merged = merge_with_previous(fresh, &previous);
                    previous = merged.clone();
                    *s.detections.lock().unwrap() = merged;
                    ctx.request_repaint();
                }
            })
            .expect("spawn vision thread");
        Self { shared, last: None }
    }

    /// Deja un frame para analizar; el que estuviera esperando se descarta y repetirlo no hace nada.
    pub fn submit(&mut self, jpeg: &Arc<Vec<u8>>) {
        if !self.last.as_ref().is_some_and(|l| Arc::ptr_eq(l, jpeg)) {
            self.last = Some(jpeg.clone());
            *self.shared.next.lock().unwrap() = Some(jpeg.clone());
        }
    }

    pub fn detections(&self) -> Vec<Detection> {
        self.shared.detections.lock().unwrap().clone()
    }
}

impl Drop for PersonDetector {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }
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
