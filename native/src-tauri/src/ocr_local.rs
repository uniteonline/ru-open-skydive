//! Bundled Offline East-Slavic (Russian + English + Digits) PP-OCRv5 ONNX Engine.
//! Zero cloud tokens, zero on-demand downloads, ~12 MB models bundled directly in NSIS.
//! Automatically augments sparse/non-UIA windows (1C, Canvas, Qt, Electron, RDP, PDF, games)
//! with pixel-exact clickable text bounding boxes in virtual-screen coordinates.

use image::{imageops::FilterType, RgbImage};
use ort::{
    environment::Environment,
    session::{builder::GraphOptimizationLevel, Session},
    value::Tensor,
};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const DET_FILENAME: &str = "ppocrv5_mobile_det.onnx";
const REC_FILENAME: &str = "eslav_ppocrv5_mobile_rec.onnx";
const DICT_FILENAME: &str = "eslav_dict.txt";
#[cfg(windows)]
const ORT_DLL_FILENAME: &str = "onnxruntime.dll";

const DET_MAX_SIDE: u32 = 768;
const DET_THRESH: f32 = 0.30;
const DET_BOX_THRESH: f32 = 0.55;
const DET_UNCLIP_RATIO: f32 = 1.50;
const DET_MAX_BOXES: usize = 128;

const REC_IMG_H: u32 = 48;
const REC_MAX_W: u32 = 2048;
const REC_BATCH_SIZE: usize = 16;
const REC_MIN_CONF: f32 = 0.48;

#[derive(Debug, Clone, Serialize)]
pub struct OcrStatus {
    pub ready: bool,
    pub model_name: String,
    pub ocr_dir: String,
    pub message_ru: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OcrBox {
    pub text: String,
    pub confidence: f32,
    /// Center X in real Windows virtual-screen coordinates
    pub x: i32,
    /// Center Y in real Windows virtual-screen coordinates
    pub y: i32,
    /// Bounding box width in screen pixels
    pub w: i32,
    /// Bounding box height in screen pixels
    pub h: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct OcrResult {
    pub boxes: Vec<OcrBox>,
    pub det_ms: u64,
    pub rec_ms: u64,
    pub total_ms: u64,
}

struct OcrEngine {
    _env: Environment,
    det: Session,
    rec: Session,
    dict: Vec<String>,
}

static ENGINE: OnceLock<Mutex<Option<OcrEngine>>> = OnceLock::new();

pub fn resolve_ocr_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("resources").join("ocr"));
            candidates.push(dir.join("ocr"));
            if let Some(p1) = dir.parent() {
                candidates.push(p1.join("resources").join("ocr"));
                if let Some(p2) = p1.parent() {
                    candidates.push(p2.join("resources").join("ocr"));
                }
            }
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources").join("ocr"));
    candidates.push(crate::config::app_data_dir().join("ocr"));

    for dir in candidates {
        let dll_ok = {
            #[cfg(windows)]
            {
                dir.join(ORT_DLL_FILENAME).is_file()
            }
            #[cfg(not(windows))]
            {
                true
            }
        };
        if dll_ok
            && dir.join(DET_FILENAME).is_file()
            && dir.join(REC_FILENAME).is_file()
            && dir.join(DICT_FILENAME).is_file()
        {
            return Some(dir);
        }
    }
    None
}

pub fn ocr_status() -> OcrStatus {
    match resolve_ocr_dir() {
        Some(dir) => OcrStatus {
            ready: true,
            model_name: "eslav_PP-OCRv5 (RU+EN)".into(),
            ocr_dir: dir.to_string_lossy().to_string(),
            message_ru: "Встроенный офлайн OCR eslav_PP-OCRv5 готов (0 токенов)".into(),
        },
        None => OcrStatus {
            ready: false,
            model_name: String::new(),
            ocr_dir: String::new(),
            message_ru: "Файлы офлайн OCR не найдены (используется UIA + Vision)".into(),
        },
    }
}

fn load_dict(path: &Path) -> Result<Vec<String>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("dict read failed: {e}"))?;
    let mut dict: Vec<String> = Vec::with_capacity(520);
    // Index 0 is CTC blank
    dict.push(String::new());
    for line in raw.lines() {
        dict.push(line.to_string());
    }
    // Trailing space class (PaddleOCR use_space_char=true)
    dict.push(" ".to_string());
    Ok(dict)
}

fn build_session(env: &Environment, model_path: &Path, threads: usize) -> Result<Session, String> {
    Session::builder(env)
        .map_err(|e| format!("ort builder: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| format!("ort opt: {e}"))?
        .with_intra_threads(threads)
        .map_err(|e| format!("ort threads: {e}"))?
        .commit_from_file(model_path)
        .map_err(|e| format!("ort load {}: {e}", model_path.display()))
}

fn with_engine<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce(&mut OcrEngine) -> Result<T, String>,
{
    let lock = ENGINE.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().map_err(|_| "OCR mutex poisoned".to_string())?;
    if guard.is_none() {
        let dir = resolve_ocr_dir().ok_or_else(|| "OCR models not found".to_string())?;
        #[cfg(windows)]
        let env = {
            let dll_path = dir.join(ORT_DLL_FILENAME);
            ort::init_from(&dll_path)
                .map_err(|e| format!("ort init_from {}: {e}", dll_path.display()))?
                .build()
                .map_err(|e| format!("ort env build: {e}"))?
        };
        #[cfg(not(windows))]
        let env = ort::init()
            .build()
            .map_err(|e| format!("ort env build: {e}"))?;
        let dict = load_dict(&dir.join(DICT_FILENAME))?;
        let det = build_session(&env, &dir.join(DET_FILENAME), 4)?;
        let rec = build_session(&env, &dir.join(REC_FILENAME), 4)?;
        *guard = Some(OcrEngine { _env: env, det, rec, dict });
    }
    f(guard.as_mut().unwrap())
}

/// Pre-warm ONNX Runtime sessions in background so first sparse-window OCR is instant.
pub fn prewarm_ocr() {
    let _ = with_engine(|_| Ok(()));
}

#[derive(Debug, Clone, Copy)]
struct RawBox {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

fn detect_text_boxes(det: &mut Session, img: &RgbImage) -> Result<Vec<RawBox>, String> {
    let (orig_w, orig_h) = img.dimensions();
    if orig_w < 8 || orig_h < 8 {
        return Ok(Vec::new());
    }

    let longest = orig_w.max(orig_h);
    let scale = if longest > DET_MAX_SIDE {
        DET_MAX_SIDE as f32 / longest as f32
    } else {
        1.0
    };
    let resize_w = (((orig_w as f32 * scale) / 32.0).round().max(1.0) as u32) * 32;
    let resize_h = (((orig_h as f32 * scale) / 32.0).round().max(1.0) as u32) * 32;

    let resized = if resize_w == orig_w && resize_h == orig_h {
        img.clone()
    } else {
        image::imageops::resize(img, resize_w, resize_h, FilterType::Triangle)
    };

    let hw = (resize_w * resize_h) as usize;
    let mut input_data = vec![0.0f32; 3 * hw];
    // PaddleOCR det_inference.yml: DecodeImage BGR + NormalizeImage mean=[0.485, 0.456, 0.406], std=[0.229, 0.224, 0.225]
    let inv_std = [1.0 / 0.229f32, 1.0 / 0.224f32, 1.0 / 0.225f32];
    let mean = [0.485f32, 0.456f32, 0.406f32];
    let raw_pixels = resized.as_raw();
    for i in 0..hw {
        let r = raw_pixels[i * 3] as f32 / 255.0;
        let g = raw_pixels[i * 3 + 1] as f32 / 255.0;
        let b = raw_pixels[i * 3 + 2] as f32 / 255.0;
        input_data[i] = (b - mean[0]) * inv_std[0];
        input_data[hw + i] = (g - mean[1]) * inv_std[1];
        input_data[2 * hw + i] = (r - mean[2]) * inv_std[2];
    }

    let input_tensor = Tensor::from_array(([1usize, 3, resize_h as usize, resize_w as usize], input_data))
        .map_err(|e| format!("det tensor: {e}"))?;
    let outputs = det
        .run(ort::inputs![input_tensor])
        .map_err(|e| format!("det run: {e}"))?;
    let (out_shape, prob_map) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| format!("det extract: {e}"))?;

    let (map_h, map_w) = if out_shape.len() == 4 {
        (out_shape[2] as usize, out_shape[3] as usize)
    } else {
        (resize_h as usize, resize_w as usize)
    };
    if prob_map.len() < map_h * map_w {
        return Ok(Vec::new());
    }

    // Connected-component extraction on thresholded probability map
    let mut visited = vec![false; map_h * map_w];
    let mut queue: VecDeque<(usize, usize)> = VecDeque::with_capacity(256);
    let mut boxes: Vec<RawBox> = Vec::new();

    let sx = orig_w as f32 / map_w as f32;
    let sy = orig_h as f32 / map_h as f32;

    for y in 0..map_h {
        let row_off = y * map_w;
        for x in 0..map_w {
            let idx = row_off + x;
            if visited[idx] || prob_map[idx] <= DET_THRESH {
                continue;
            }
            visited[idx] = true;
            queue.push_back((x, y));

            let mut min_x = x;
            let mut max_x = x;
            let mut min_y = y;
            let mut max_y = y;
            let mut sum_p = 0.0f32;
            let mut cnt = 0u32;

            while let Some((cx, cy)) = queue.pop_front() {
                let p = prob_map[cy * map_w + cx];
                sum_p += p;
                cnt += 1;
                if cx < min_x { min_x = cx; }
                if cx > max_x { max_x = cx; }
                if cy < min_y { min_y = cy; }
                if cy > max_y { max_y = cy; }

                if cx > 0 {
                    let ni = cy * map_w + (cx - 1);
                    if !visited[ni] && prob_map[ni] > DET_THRESH {
                        visited[ni] = true;
                        queue.push_back((cx - 1, cy));
                    }
                }
                if cx + 1 < map_w {
                    let ni = cy * map_w + (cx + 1);
                    if !visited[ni] && prob_map[ni] > DET_THRESH {
                        visited[ni] = true;
                        queue.push_back((cx + 1, cy));
                    }
                }
                if cy > 0 {
                    let ni = (cy - 1) * map_w + cx;
                    if !visited[ni] && prob_map[ni] > DET_THRESH {
                        visited[ni] = true;
                        queue.push_back((cx, cy - 1));
                    }
                }
                if cy + 1 < map_h {
                    let ni = (cy + 1) * map_w + cx;
                    if !visited[ni] && prob_map[ni] > DET_THRESH {
                        visited[ni] = true;
                        queue.push_back((cx, cy + 1));
                    }
                }
            }

            if cnt < 10 {
                continue;
            }
            let bw = (max_x - min_x + 1) as f32;
            let bh = (max_y - min_y + 1) as f32;
            if bw < 4.0 || bh < 3.0 {
                continue;
            }
            let mean_score = sum_p / cnt as f32;
            if mean_score < DET_BOX_THRESH {
                continue;
            }

            // DBNet Vatti unclip offset for axis-aligned text-line box
            let area = bw * bh;
            let perim = 2.0 * (bw + bh);
            let dist = (area * DET_UNCLIP_RATIO / perim).clamp(1.5, bh * 0.9);
            let pad_x = dist * 1.05;
            let pad_y = dist * 0.72;

            let ux0 = ((min_x as f32 - pad_x).max(0.0) * sx).floor() as u32;
            let uy0 = ((min_y as f32 - pad_y).max(0.0) * sy).floor() as u32;
            let ux1 = (((max_x as f32 + 1.0 + pad_x).min(map_w as f32)) * sx)
                .ceil()
                .min(orig_w as f32) as u32;
            let uy1 = (((max_y as f32 + 1.0 + pad_y).min(map_h as f32)) * sy)
                .ceil()
                .min(orig_h as f32) as u32;

            if ux1 > ux0 + 4 && uy1 > uy0 + 4 {
                boxes.push(RawBox {
                    x0: ux0,
                    y0: uy0,
                    x1: ux1,
                    y1: uy1,
                });
            }
        }
    }

    // Sort top-to-bottom (row buckets of 14px), then left-to-right
    boxes.sort_by(|a, b| {
        let ra = a.y0 / 14;
        let rb = b.y0 / 14;
        ra.cmp(&rb).then(a.x0.cmp(&b.x0))
    });
    if boxes.len() > DET_MAX_BOXES {
        // First-principles head+tail retention: keep top 25% (headers/toolbars) + bottom 75% (newest chat/totals)!
        let head = DET_MAX_BOXES / 4;
        let tail = DET_MAX_BOXES - head;
        let split = boxes.len() - tail;
        boxes.drain(head..split);
    }
    Ok(boxes)
}

fn recognize_boxes(
    rec: &mut Session,
    dict: &[String],
    img: &RgbImage,
    boxes: &[RawBox],
    origin_x: i32,
    origin_y: i32,
) -> Result<Vec<OcrBox>, String> {
    if boxes.is_empty() {
        return Ok(Vec::new());
    }

    // Pre-resize crops to height=48, keeping original index so we can sort by width for minimal padding!
    struct CropItem {
        orig_idx: usize,
        w: u32,
        crop: RgbImage,
    }

    let mut crops: Vec<CropItem> = Vec::with_capacity(boxes.len());
    for (idx, b) in boxes.iter().enumerate() {
        let cw = b.x1.saturating_sub(b.x0);
        let ch = b.y1.saturating_sub(b.y0);
        if cw < 4 || ch < 4 {
            continue;
        }
        let sub = image::imageops::crop_imm(img, b.x0, b.y0, cw, ch).to_image();
        let target_w = ((cw as f32 / ch as f32) * REC_IMG_H as f32)
            .round()
            .clamp(16.0, REC_MAX_W as f32) as u32;
        let resized = image::imageops::resize(&sub, target_w, REC_IMG_H, FilterType::Triangle);
        crops.push(CropItem {
            orig_idx: idx,
            w: target_w,
            crop: resized,
        });
    }

    crops.sort_by_key(|c| c.w);

    let mut decoded: Vec<(usize, String, f32)> = Vec::with_capacity(crops.len());
    let h = REC_IMG_H as usize;

    for chunk in crops.chunks(REC_BATCH_SIZE) {
        let batch_n = chunk.len();
        let max_w = chunk.iter().map(|c| c.w).max().unwrap_or(32) as usize;
        // Pad width up to multiple of 4 for cleaner SIMD alignment
        let batch_w = ((max_w + 3) / 4) * 4;
        let plane = h * batch_w;
        let mut data = vec![0.0f32; batch_n * 3 * plane];

        for (bi, item) in chunk.iter().enumerate() {
            let iw = item.w as usize;
            let raw = item.crop.as_raw();
            let base = bi * 3 * plane;
            for y in 0..h {
                for x in 0..iw {
                    let p = (y * iw + x) * 3;
                    let r = raw[p] as f32 / 127.5 - 1.0;
                    let g = raw[p + 1] as f32 / 127.5 - 1.0;
                    let b = raw[p + 2] as f32 / 127.5 - 1.0;
                    let dst = y * batch_w + x;
                    // BGR order matching rec_inference.yml
                    data[base + dst] = b;
                    data[base + plane + dst] = g;
                    data[base + 2 * plane + dst] = r;
                }
            }
        }

        let input_tensor = Tensor::from_array(([batch_n, 3, h, batch_w], data))
            .map_err(|e| format!("rec tensor: {e}"))?;
        let outputs = rec
            .run(ort::inputs![input_tensor])
            .map_err(|e| format!("rec run: {e}"))?;
        let (shape, probs) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("rec extract: {e}"))?;
        if shape.len() != 3 {
            continue;
        }
        let steps = shape[1] as usize;
        let classes = shape[2] as usize;

        for (bi, item) in chunk.iter().enumerate() {
            let mut text = String::new();
            let mut conf_sum = 0.0f32;
            let mut conf_cnt = 0u32;
            let mut prev_idx: usize = 0;

            for t in 0..steps {
                let row_off = (bi * steps + t) * classes;
                let mut best_i = 0usize;
                let mut best_v = f32::NEG_INFINITY;
                for c in 0..classes {
                    let v = probs[row_off + c];
                    if v > best_v {
                        best_v = v;
                        best_i = c;
                    }
                }
                if best_i != 0 && best_i != prev_idx {
                    if let Some(ch) = dict.get(best_i) {
                        text.push_str(ch);
                        conf_sum += best_v;
                        conf_cnt += 1;
                    }
                }
                prev_idx = best_i;
            }

            let trimmed = text.trim().to_string();
            let avg_conf = if conf_cnt > 0 {
                conf_sum / conf_cnt as f32
            } else {
                0.0
            };
            if !trimmed.is_empty() && avg_conf >= REC_MIN_CONF {
                decoded.push((item.orig_idx, trimmed, avg_conf));
            }
        }
    }

    // Restore original reading order (top-to-bottom, left-to-right)
    decoded.sort_by_key(|(idx, _, _)| *idx);

    let mut out: Vec<OcrBox> = Vec::with_capacity(decoded.len());
    for (idx, text, conf) in decoded {
        let b = boxes[idx];
        let bw = (b.x1 - b.x0) as i32;
        let bh = (b.y1 - b.y0) as i32;
        out.push(OcrBox {
            text,
            confidence: conf,
            x: origin_x + b.x0 as i32 + bw / 2,
            y: origin_y + b.y0 as i32 + bh / 2,
            w: bw,
            h: bh,
        });
    }
    Ok(out)
}

/// Run offline PP-OCRv5 East Slavic OCR on an RGB window image and map coordinates to screen space.
pub fn recognize_rgb_image(img: &RgbImage, origin_x: i32, origin_y: i32) -> Result<OcrResult, String> {
    let t0 = Instant::now();
    with_engine(|eng| {
        let td = Instant::now();
        let raw_boxes = detect_text_boxes(&mut eng.det, img)?;
        let det_ms = td.elapsed().as_millis() as u64;

        let tr = Instant::now();
        let boxes = recognize_boxes(&mut eng.rec, &eng.dict, img, &raw_boxes, origin_x, origin_y)?;
        let rec_ms = tr.elapsed().as_millis() as u64;

        Ok(OcrResult {
            boxes,
            det_ms,
            rec_ms,
            total_ms: t0.elapsed().as_millis() as u64,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_loads_517_eslav_chars_plus_blank_and_space() {
        let Some(dir) = resolve_ocr_dir() else {
            return;
        };
        let dict = load_dict(&dir.join(DICT_FILENAME)).expect("load eslav dict");
        assert_eq!(dict.len(), 519); // blank + 517 + space
        assert!(dict.iter().any(|c| c == "Ж"));
        assert!(dict.iter().any(|c| c == "я"));
        assert!(dict.iter().any(|c| c == "ё"));
        assert!(dict.iter().any(|c| c == "9"));
    }

    #[test]
    fn ocr_real_russian_screenshots_if_present() {
        if resolve_ocr_dir().is_none() {
            return;
        }
        let dir = PathBuf::from(
            r"C:\Users\Administrator\.gemini\antigravity-cli\brain\4abba0da-97b3-4940-9e5f-7fbe7dd2e192",
        );
        let samples = [
            ("WORD_KP", "skydive-v8-01-word-docx-preview.png", "420 000"),
            ("SAAS_DASH", "skydive-v7-02-saas-fixed-totals.png", "687 450"),
            ("CBR_FX", "skydive-v6-02-cbr-fx-purchase.png", "1 425 927"),
        ];
        for (label, fname, needle) in samples {
            let p = dir.join(fname);
            if !p.is_file() {
                continue;
            }
            let img = image::open(&p).expect("open sample").to_rgb8();
            let res = recognize_rgb_image(&img, 100, 50).expect("run offline OCR");
            println!(
                "OFFLINE ESLAV PP-OCRV5 [{label}]: {} boxes | det={}ms rec={}ms total={}ms",
                res.boxes.len(),
                res.det_ms,
                res.rec_ms,
                res.total_ms
            );
            for b in res.boxes.iter().take(12) {
                println!("  [{}, {} {}x{}] ({:.2}) {}", b.x, b.y, b.w, b.h, b.confidence, b.text);
            }
            let joined: String = res
                .boxes
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                joined.contains(needle),
                "[{label}] Expected '{needle}' in OCR output, got: {joined}"
            );
        }
    }
}
