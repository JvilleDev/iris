//! Inferencia local de YOLOX-Nano (COCO, clase persona).
use super::{Detection, Rect};
use std::sync::{Arc, OnceLock};
use tract_onnx::prelude::*;

const SIDE: usize = 416;
static MODEL: OnceLock<Result<Arc<TypedRunnableModel>, String>> = OnceLock::new();

fn model() -> Result<&'static Arc<TypedRunnableModel>, String> {
    MODEL.get_or_init(|| {
        tract_onnx::onnx().model_for_read(&mut &include_bytes!("../assets/models/yolox_nano.onnx")[..])
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("no se pudo cargar el detector: {e:#}"))
    }).as_ref().map_err(Clone::clone)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn analyze(jpeg: &[u8], _previous: &[Detection]) -> Vec<Detection> {
    try_analyze(jpeg).unwrap_or_else(|e| { eprintln!("Detector de personas: {e}"); vec![] })
}

pub fn try_analyze(jpeg: &[u8]) -> Result<Vec<Detection>, String> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?.into_rgb8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 { return Ok(vec![]); }
    let scale = (SIDE as f32 / width as f32).min(SIDE as f32 / height as f32);
    let (w, h) = ((width as f32 * scale) as u32, (height as f32 * scale) as u32);
    let resized = image::imageops::resize(&img, w.max(1), h.max(1), image::imageops::FilterType::Triangle);
    let mut input = tract_ndarray::Array4::<f32>::from_elem((1, 3, SIDE, SIDE), 114.0);
    for (x, y, pixel) in resized.enumerate_pixels() {
        // YOLOX usa BGR sin normalizar, con padding a la derecha y abajo.
        for c in 0..3 { input[[0, c, y as usize, x as usize]] = pixel[2-c] as f32; }
    }
    let outputs = model()?.run(tvec!(input.into_tensor().into())).map_err(|e| format!("inferencia: {e:#}"))?;
    let output = outputs[0].to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
    if output.shape() != [1, 3549, 85] { return Err(format!("salida inesperada: {:?}", output.shape())); }
    let mut out = vec![];
    let mut i = 0;
    for stride in [8, 16, 32] {
        let grid = SIDE / stride;
        for gy in 0..grid { for gx in 0..grid {
            let confidence = output[[0, i, 4]] * output[[0, i, 5]];
            if confidence >= 0.3 {
                let cx = (output[[0, i, 0]] + gx as f32) * stride as f32;
                let cy = (output[[0, i, 1]] + gy as f32) * stride as f32;
                let bw = output[[0, i, 2]].exp() * stride as f32;
                let bh = output[[0, i, 3]].exp() * stride as f32;
                let x1 = ((cx - bw / 2.0) / (scale * width as f32)).clamp(0.0, 1.0);
                let y1 = ((cy - bh / 2.0) / (scale * height as f32)).clamp(0.0, 1.0);
                let x2 = ((cx + bw / 2.0) / (scale * width as f32)).clamp(0.0, 1.0);
                let y2 = ((cy + bh / 2.0) / (scale * height as f32)).clamp(0.0, 1.0);
                if x2 > x1 && y2 > y1 && confidence.is_finite() { out.push(Detection { rect: Rect { x: x1, y: y1, w: x2-x1, h: y2-y1 }, confidence }); }
            }
            i += 1;
        }}
    }
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<Detection> = vec![];
    for candidate in out {
        if !kept.iter().any(|d| iou(&d.rect, &candidate.rect) > 0.45) { kept.push(candidate); }
    }
    Ok(kept)
}
fn iou(a: &Rect, b: &Rect) -> f32 {
    let intersection = a.intersection_area(b);
    let union = a.w*a.h + b.w*b.h - intersection;
    if union > 0.0 { intersection / union } else { 0.0 }
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn model_detects_people_when_fixture_is_provided() {
        let Some(path) = std::env::var_os("IRIS_PERSON_TEST_IMAGE") else { return };
        let jpeg = std::fs::read(path).unwrap();
        let detections = try_analyze(&jpeg).unwrap();
        assert!(detections.len() >= 2, "se esperaban personas: {detections:?}");
    }
    #[test] fn model_executes_on_blank_frame() {
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&image::RgbImage::new(320, 240)).unwrap();
        assert!(try_analyze(&jpeg).unwrap().is_empty());
    }
}
