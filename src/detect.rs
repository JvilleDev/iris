//! Detección de personas con el framework Vision de macOS (cuerpo completo + rostros),
//! sobre los JPEG de los flujos (SD o HD). Coordenadas normalizadas 0..1 con origen arriba-izquierda.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Cada cámara se analiza como mucho a este ritmo; más no se nota y calienta el equipo.
const EVERY: Duration = Duration::from_millis(250);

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

/// JPEG pendiente de analizar y la proporción real a la que se ve.
type Pending = (Arc<Vec<u8>>, Option<f32>);

#[derive(Default)]
struct Queue {
    /// Por cámara, solo el último frame entregado.
    next: HashMap<Uuid, Pending>,
    /// Cámaras con frame pendiente, de la que más lleva esperando a la que menos.
    order: VecDeque<Uuid>,
    /// En análisis ahora mismo: otra vuelta de la misma cámara espera.
    busy: HashSet<Uuid>,
    started: HashMap<Uuid, Instant>,
}

impl Queue {
    fn push(&mut self, id: Uuid, pending: Pending) {
        if self.next.insert(id, pending).is_none() {
            self.order.push_back(id);
        }
    }

    /// La siguiente cámara que toca; queda ocupada hasta `busy.remove`.
    fn pop(&mut self, now: Instant) -> Option<(Uuid, Pending)> {
        let i = self.order.iter().position(|id| !self.busy.contains(id) && self.started.get(id).is_none_or(|t| now.duration_since(*t) >= EVERY))?;
        let id = self.order.remove(i)?;
        self.busy.insert(id);
        self.started.insert(id, now);
        self.next.remove(&id).map(|p| (id, p))
    }

    fn retain(&mut self, ids: &[Uuid]) {
        self.next.retain(|id, _| ids.contains(id));
        self.order.retain(|id| ids.contains(id));
        self.started.retain(|id, _| ids.contains(id));
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    detections: Mutex<HashMap<Uuid, Vec<Detection>>>,
    stop: AtomicBool,
}

/// Unos pocos hilos compartidos por todas las cámaras: varias se analizan a la vez y con la
/// rejilla llena se turnan, sin que Vision se quede con todos los núcleos.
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
        let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4));
        for _ in 0..workers {
            let (s, ctx) = (shared.clone(), ctx.clone());
            std::thread::Builder::new().name("vision".into()).spawn(move || work(&s, &ctx)).expect("spawn vision thread");
        }
        Self { shared, last: HashMap::new() }
    }

    /// Deja un frame de la cámara `id` para analizar; el que estuviera esperando se descarta y
    /// repetirlo no hace nada. `aspect`: proporción con la que se ve, si la imagen se estira.
    pub fn submit(&mut self, id: Uuid, jpeg: &Arc<Vec<u8>>, aspect: Option<f32>) {
        if !self.last.get(&id).is_some_and(|l| Arc::ptr_eq(l, jpeg)) {
            self.last.insert(id, jpeg.clone());
            self.shared.queue.lock().unwrap().push(id, (jpeg.clone(), aspect));
            self.shared.wake.notify_one();
        }
    }

    /// Olvida las cámaras que ya no están a la vista.
    pub fn retain(&mut self, ids: &[Uuid]) {
        self.last.retain(|id, _| ids.contains(id));
        self.shared.queue.lock().unwrap().retain(ids);
        self.shared.detections.lock().unwrap().retain(|id, _| ids.contains(id));
    }

    pub fn detections(&self, id: Uuid) -> Vec<Detection> {
        self.shared.detections.lock().unwrap().get(&id).cloned().unwrap_or_default()
    }
}

impl Drop for PersonDetector {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake.notify_all();
    }
}

fn work(s: &Shared, ctx: &eframe::egui::Context) {
    while !s.stop.load(Ordering::Acquire) {
        let mut queue = s.queue.lock().unwrap();
        let Some((id, (jpeg, aspect))) = queue.pop(Instant::now()) else {
            // Con tope: una cámara puede estar esperando solo a que pase `EVERY`.
            drop(s.wake.wait_timeout(queue, Duration::from_millis(50)).unwrap());
            continue;
        };
        drop(queue);
        let wide = aspect.and_then(|a| widened(&jpeg, a));
        let fresh = analyze(wide.as_deref().unwrap_or(&jpeg));
        let mut all = s.detections.lock().unwrap();
        let merged = merge_with_previous(fresh, all.get(&id).map_or(&[], Vec::as_slice));
        all.insert(id, merged);
        drop(all);
        s.queue.lock().unwrap().busy.remove(&id);
        ctx.request_repaint();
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
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{VNDetectFaceRectanglesRequest, VNDetectHumanRectanglesRequest, VNImageRequestHandler, VNRequest};

    pub const AVAILABLE: bool = true;

    /// Zonas que se buscan: la imagen entera y cuatro cuartos solapados, donde las personas
    /// lejanas ocupan lo bastante para que Vision las vea. `(x, y, lado)`, origen arriba-izquierda.
    /// Los valores son exactos en binario: si una región se pasa de 1 por redondeo, Vision rechaza todo.
    const REGIONS: [(f32, f32, f32); 5] = [(0.0, 0.0, 1.0), (0.0, 0.0, 0.625), (0.375, 0.0, 0.625), (0.0, 0.375, 0.625), (0.375, 0.375, 0.625)];

    pub fn analyze(jpeg: &[u8]) -> Vec<Detection> {
        try_analyze(jpeg).unwrap_or_default()
    }

    /// `None` si Vision rechaza la petición.
    pub fn try_analyze(jpeg: &[u8]) -> Option<Vec<Detection>> {
        autoreleasepool(|_| analyze_inner(jpeg))
    }

fn analyze_inner(jpeg: &[u8]) -> Option<Vec<Detection>> {
    let data = NSData::with_bytes(jpeg);
    let options = NSDictionary::new();
    let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &options);

    // Vision busca solo torsos si no se le pide el cuerpo entero; se piden las dos cosas.
    let humans: Vec<(usize, bool, Retained<VNDetectHumanRectanglesRequest>)> = REGIONS
        .iter()
        .enumerate()
        .flat_map(|(i, &region)| [false, true].map(|upper| (i, upper, region)))
        .map(|(i, upper, region)| {
            let request = unsafe { VNDetectHumanRectanglesRequest::new() };
            unsafe { request.setUpperBodyOnly(upper) };
            unsafe { request.setRegionOfInterest(roi(region)) };
            (i, upper, request)
        })
        .collect();
    let faces = unsafe { VNDetectFaceRectanglesRequest::new() };
    let mut requests: Vec<&VNRequest> = humans.iter().map(|(_, _, r)| -> &VNRequest { r }).collect();
    requests.push(&faces);
    let arr = NSArray::from_slice(&requests);
    handler.performRequests_error(&arr).ok()?;

    let mut out = vec![];
    // Primero la imagen entera y el cuerpo completo: sus cajas ganan a las parciales.
    for (region, _, request) in &humans {
        let Some(results) = (unsafe { request.results() }) else { continue };
        // En un cuarto ampliado hay más falsos positivos: se exige más.
        let min = if *region == 0 { 0.15 } else { 0.65 };
        for obs in results.iter() {
            let conf = unsafe { obs.confidence() };
            if conf > min {
                push_unique(&mut out, to_rect(unsafe { obs.boundingBox() }, REGIONS[*region]), conf);
            }
        }
    }
    if let Some(results) = unsafe { faces.results() } {
        for obs in results.iter() {
            let conf = unsafe { obs.confidence() };
            if conf > 0.4 {
                push_unique(&mut out, to_rect(unsafe { obs.boundingBox() }, REGIONS[0]), conf);
            }
        }
    }
    Some(out)
}

/// La región tal como la pide Vision: origen abajo-izquierda.
fn roi((x, y, side): (f32, f32, f32)) -> CGRect {
    let (x, y, side) = (x as f64, y as f64, side as f64);
    CGRect { origin: CGPoint { x, y: (1.0 - y - side).max(0.0) }, size: CGSize { width: side, height: side } }
}

/// Caja de Vision (relativa a su región, origen abajo-izquierda) a la imagen entera, arriba-izquierda.
fn to_rect(bb: objc2_foundation::NSRect, (x, y, side): (f32, f32, f32)) -> Rect {
    Rect { x: x + bb.origin.x as f32 * side, y: y + (1.0 - bb.origin.y - bb.size.height) as f32 * side, w: bb.size.width as f32 * side, h: bb.size.height as f32 * side }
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
        // Vacío porque no hay nadie, no porque Vision haya rechazado la petición.
        #[cfg(target_os = "macos")]
        assert!(backend::try_analyze(&jpeg).is_some());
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
    fn cameras_take_turns_and_never_run_twice_at_once() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let frame = || (Arc::new(vec![]), None);
        let mut q = Queue::default();
        q.push(a, frame());
        q.push(b, frame());
        let now = Instant::now();
        // Dos hilos libres cogen dos cámaras distintas.
        assert_eq!(q.pop(now).unwrap().0, a);
        assert_eq!(q.pop(now).unwrap().0, b);
        // Mientras `a` se analiza (o hace menos de `EVERY`), su frame nuevo espera.
        q.push(a, frame());
        assert!(q.pop(now + EVERY).is_none());
        q.busy.remove(&a);
        assert!(q.pop(now).is_none());
        assert_eq!(q.pop(now + EVERY).unwrap().0, a);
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
