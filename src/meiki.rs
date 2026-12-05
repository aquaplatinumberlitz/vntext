//! Local offline Japanese OCR using MeikiOCR's detection and recognition ONNX
//! models. Model files live under `~/.local/share/vntext/ocr` and are fetched
//! automatically on first use.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ort::environment::Environment;
use ort::logging::LogLevel;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionOutputs};
use ort::value::Tensor;

/// The three ONNX files MeikiOCR uses: text-box detection, horizontal line
/// recognition and vertical column recognition (~44 MB together).
const MODELS: [(&str, &str); 3] = [
    (
        "meiki.text.detect.v0.1.960x544.onnx",
        "https://huggingface.co/rtr46/meiki.text.detect.v0/resolve/main/meiki.text.detect.v0.1.960x544.onnx",
    ),
    (
        "meiki.text.rec.v0.960x32.onnx",
        "https://huggingface.co/rtr46/meiki.txt.recognition.v0/resolve/main/meiki.text.rec.v0.960x32.onnx",
    ),
    (
        "meiki.text.rec.v0.vertical.32x480.onnx",
        "https://huggingface.co/rtr46/meiki.txt.recognition.v0/resolve/main/meiki.text.rec.v0.vertical.32x480.onnx",
    ),
];

/// Every valid ONNX file in `MODELS` is over 10 MB; anything tiny is a failed download.
const MIN_MODEL_BYTES: u64 = 1_000_000;
/// Largest file accepted from a model download.
const MAX_MODEL_BYTES: u64 = 96 * 1024 * 1024;
/// Detection input frame size.
const DET_W: usize = 960;
const DET_H: usize = 544;
/// Horizontal recognition frame size.
const REC_W: usize = 960;
const REC_H: usize = 32;
/// Vertical recognition frame size and split geometry.
const VREC_W: usize = 32;
const VREC_H: usize = 480;
const VREC_SPLIT_H: f64 = 420.0;
const VREC_OVERLAP: f64 = 64.0;
/// Maximum recognition crops run in one ONNX batch.
const MAX_BATCH: usize = 8;
/// Confidence cutoffs matching upstream MeikiOCR defaults.
const DET_THRESHOLD: f32 = 0.5;
const REC_THRESHOLD: f32 = 0.1;
/// 1D character overlap threshold during non-maximum suppression.
const NMS_OVERLAP: f64 = 0.3;

/// Two-kanji compounds that MeikiOCR's character detector occasionally swaps.
const SWAPPED_PAIRS: [([char; 2], [char; 2]); 8] = [
    (['儡', '傀'], ['傀', '儡']),
    (['談', '冗'], ['冗', '談']),
    (['汰', '淘'], ['淘', '汰']),
    (['沱', '滂'], ['滂', '沱']),
    (['攣', '痙'], ['痙', '攣']),
    (['酊', '酩'], ['酩', '酊']),
    (['麭', '麺'], ['麺', '麭']),
    (['哭', '慟'], ['慟', '哭']),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Paths {
    pub det: PathBuf,
    pub rec: PathBuf,
    pub vrec: PathBuf,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ReadOut {
    pub speaker: Option<String>,
    pub lines: Vec<String>,
}

impl ReadOut {
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Directory where MeikiOCR's ONNX models are stored.
pub fn dir() -> PathBuf {
    std::env::var_os("VNTEXT_OCR_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::ocr::config_dir("XDG_DATA_HOME", ".local/share").join("ocr"))
}

fn paths_in(base: &Path) -> Paths {
    Paths {
        det: base.join(MODELS[0].0),
        rec: base.join(MODELS[1].0),
        vrec: base.join(MODELS[2].0),
    }
}

fn valid_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() >= MIN_MODEL_BYTES)
}

/// Whether all three ONNX models are already present on disk.
pub fn ready() -> bool {
    let p = paths_in(&dir());
    valid_file(&p.det) && valid_file(&p.rec) && valid_file(&p.vrec)
}

/// Ensures all three ONNX models exist under `dir()`, downloading any missing
/// ones atomically while reporting progress through `status`.
pub fn ensure(mut status: impl FnMut(&str)) -> Result<Paths, String> {
    static DOWNLOAD: Mutex<()> = Mutex::new(());
    let _guard = DOWNLOAD.lock().unwrap_or_else(|e| e.into_inner());
    let base = dir();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    for (i, (name, url)) in MODELS.iter().enumerate() {
        let dest = base.join(name);
        if valid_file(&dest) {
            continue;
        }
        status(&format!("Đang tải model OCR offline ({}/{} · tổng ~44 MB)…", i + 1, MODELS.len()));
        eprintln!("downloading {name}...");
        let response = agent.get(*url).call().map_err(|e| format!("cannot download {name}: {e}"))?;
        let mut bytes = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_MODEL_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read {name}: {e}"))?;
        if (bytes.len() as u64) < MIN_MODEL_BYTES || (bytes.len() as u64) > MAX_MODEL_BYTES {
            return Err(format!("unexpected size for {name} ({} bytes)", bytes.len()));
        }
        crate::ocr::write_atomic(&dest, &bytes, false).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    }
    Ok(paths_in(&base))
}

struct Sessions {
    det: Session,
    rec: Session,
    vrec: Session,
}

fn environment() -> Result<&'static Environment, String> {
    static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let env = ort::init().build().map_err(|e| format!("ONNX Runtime init failed: {e}"))?;
        env.set_log_level(LogLevel::Error);
        Ok(env)
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn open_session(env: &Environment, path: &Path) -> Result<Session, String> {
    Session::builder(env)
        .map_err(|e| e.to_string())?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(|e| e.to_string())?
        .with_config_entry("session.intra_op.allow_spinning", "0")
        .map_err(|e| e.to_string())?
        .with_config_entry("session.inter_op.allow_spinning", "0")
        .map_err(|e| e.to_string())?
        .commit_from_file(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads Japanese lines out of a BGR24 crop (`width * height * 3`), keeping
/// the compiled ONNX sessions warm across calls and region re-picks.
pub fn read_bgr(bgr: &[u8], width: usize, height: usize, mut status: impl FnMut(&str)) -> Result<ReadOut, String> {
    if width == 0 || height == 0 || bgr.len() != width * height * 3 {
        return Ok(ReadOut::default());
    }
    let paths = ensure(&mut status)?;
    static LOADED: Mutex<Option<(Paths, Sessions)>> = Mutex::new(None);
    let mut guard = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|(p, _)| p != &paths) {
        status("Đang khởi tạo model OCR offline…");
        let env = environment()?;
        let sessions = Sessions {
            det: open_session(env, &paths.det)?,
            rec: open_session(env, &paths.rec)?,
            vrec: open_session(env, &paths.vrec)?,
        };
        *guard = Some((paths, sessions));
    }
    let (_, sessions) = guard.as_mut().unwrap();
    let boxes = detect(&mut sessions.det, bgr, width, height)?;
    if boxes.is_empty() {
        return Ok(ReadOut::default());
    }
    let raw_lines = recognize(&mut sessions.rec, &mut sessions.vrec, bgr, width, height, &boxes)?;
    Ok(clean_lines(raw_lines))
}

#[derive(Clone, Copy, Debug)]
struct Detection {
    bbox: [u32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LineBox {
    pub text: String,
    pub bbox: [u32; 4],
    pub vertical: bool,
}

impl LineBox {
    fn w(&self) -> u32 {
        self.bbox[2].saturating_sub(self.bbox[0])
    }

    fn h(&self) -> u32 {
        self.bbox[3].saturating_sub(self.bbox[1])
    }
}

/// OpenCV-compatible half-pixel bilinear resize of a BGR crop into a zero-padded
/// planar `[3, th, tw]` tensor slice normalized to `[0, 1]`.
fn resize_bgr(bgr: &[u8], img_w: usize, bbox: [u32; 4], (tw, th): (usize, usize), (ew, eh): (usize, usize), out: &mut [f32]) {
    let [x1, y1, x2, y2] = bbox.map(|v| v as usize);
    let (w, h) = (x2 - x1, y2 - y1);
    if w == 0 || h == 0 || ew == 0 || eh == 0 {
        return;
    }
    let plane = tw * th;
    for y in 0..eh {
        let fy = ((y as f64 + 0.5) * h as f64 / eh as f64 - 0.5).max(0.0);
        let ya = (fy.floor() as usize).min(h - 1);
        let yb = (ya + 1).min(h - 1);
        let dy = fy - ya as f64;
        for x in 0..ew {
            let fx = ((x as f64 + 0.5) * w as f64 / ew as f64 - 0.5).max(0.0);
            let xa = (fx.floor() as usize).min(w - 1);
            let xb = (xa + 1).min(w - 1);
            let dx = fx - xa as f64;
            let p00 = ((y1 + ya) * img_w + (x1 + xa)) * 3;
            let p10 = ((y1 + ya) * img_w + (x1 + xb)) * 3;
            let p01 = ((y1 + yb) * img_w + (x1 + xa)) * 3;
            let p11 = ((y1 + yb) * img_w + (x1 + xb)) * 3;
            for c in 0..3 {
                let top = bgr[p00 + c] as f64 * (1.0 - dx) + bgr[p10 + c] as f64 * dx;
                let bot = bgr[p01 + c] as f64 * (1.0 - dx) + bgr[p11 + c] as f64 * dx;
                out[c * plane + y * tw + x] = (top * (1.0 - dy) + bot * dy).round() as f32 / 255.0;
            }
        }
    }
}

struct RawOut {
    labels: Vec<i64>,
    boxes: Vec<f32>,
    scores: Vec<f32>,
    batch: usize,
    count: usize,
}

fn decode_outputs(outputs: &SessionOutputs<'_>, batch: usize) -> Result<RawOut, String> {
    if outputs.len() < 3 {
        return Err("unexpected ONNX output count".to_string());
    }
    let (ls, labels) = match outputs[0].try_extract_tensor::<i32>() {
        Ok((shape, data)) => (shape.clone(), data.iter().map(|&v| i64::from(v)).collect()),
        Err(_) => {
            let (shape, data) = outputs[0].try_extract_tensor::<i64>().map_err(|e| e.to_string())?;
            (shape.clone(), data.to_vec())
        }
    };
    let (bs, boxes) = outputs[1].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
    let (ss, scores) = outputs[2].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
    if ls.len() != 2 || ls[0] != batch as i64 || ls[1] <= 0 || **ss != *ls || bs.len() != 3 || bs[0] != ls[0] || bs[1] != ls[1] || bs[2] != 4 {
        return Err(format!("unexpected ONNX output shapes: {ls:?}, {bs:?}, {ss:?}"));
    }
    Ok(RawOut { labels, boxes: boxes.to_vec(), scores: scores.to_vec(), batch, count: ls[1] as usize })
}

fn detect(session: &mut Session, bgr: &[u8], width: usize, height: usize) -> Result<Vec<Detection>, String> {
    let scale = (DET_W as f64 / width as f64).min(DET_H as f64 / height as f64);
    let ew = ((width as f64 * scale) as usize).clamp(1, DET_W);
    let eh = ((height as f64 * scale) as usize).clamp(1, DET_H);
    let mut input = vec![0.0f32; 3 * DET_H * DET_W];
    resize_bgr(bgr, width, [0, 0, width as u32, height as u32], (DET_W, DET_H), (ew, eh), &mut input);
    if session.inputs().len() < 2 {
        return Err("detection model expects two inputs".to_string());
    }
    let in0 = session.inputs()[0].name().to_string();
    let in1 = session.inputs()[1].name().to_string();
    let target = vec![(DET_W as f64 / scale) as i64, (DET_H as f64 / scale) as i64];
    let outputs = session
        .run(ort::inputs![
            in0.as_str() => Tensor::from_array(([1usize, 3, DET_H, DET_W], input)).map_err(|e| e.to_string())?,
            in1.as_str() => Tensor::from_array(([1usize, 2], target)).map_err(|e| e.to_string())?,
        ])
        .map_err(|e| e.to_string())?;
    let raw = decode_outputs(&outputs, 1)?;
    let bounds = [width as f32, height as f32, width as f32, height as f32];
    let mut found = Vec::new();
    for i in 0..raw.count {
        let score = raw.scores[i];
        if !score.is_finite() || score <= DET_THRESHOLD {
            continue;
        }
        let b = &raw.boxes[i * 4..i * 4 + 4];
        if b.iter().any(|v| !v.is_finite()) {
            continue;
        }
        let bbox = std::array::from_fn(|j| b[j].clamp(0.0, bounds[j]) as u32);
        if bbox[2] > bbox[0] && bbox[3] > bbox[1] {
            found.push(Detection { bbox });
        }
    }
    found.sort_by_key(|d| d.bbox[1]);
    Ok(found)
}

#[derive(Clone, Copy)]
struct Segment {
    line: usize,
    bbox: [u32; 4],
    effective: (usize, usize),
}

fn segments(boxes: &[Detection], vertical: bool) -> Vec<Segment> {
    let mut out = Vec::new();
    for (line, d) in boxes.iter().enumerate() {
        let [x1, y1, x2, y2] = d.bbox;
        let (w, h) = (x2 - x1, y2 - y1);
        if w == 0 || h == 0 || (h > w) != vertical {
            continue;
        }
        if !vertical {
            let mut nw = (w as f64 * REC_H as f64 / h as f64).round_ties_even().max(1.0) as usize;
            let mut nh = REC_H;
            if nw > REC_W {
                nh = (REC_H as f64 * REC_W as f64 / nw as f64).round_ties_even().max(1.0) as usize;
                nw = REC_W;
            }
            out.push(Segment { line, bbox: d.bbox, effective: (nw, nh) });
        } else {
            let scale = VREC_W as f64 / w as f64;
            let split = h as f64 * scale > VREC_H as f64;
            let length = if split { VREC_SPLIT_H / scale } else { h as f64 };
            let mut starts = Vec::new();
            if split {
                let mut y = y1 as f64;
                let stride = (VREC_SPLIT_H - VREC_OVERLAP) / scale;
                while y + length < y2 as f64 {
                    starts.push(y);
                    y += stride;
                }
                let last = y2 as f64 - length;
                if starts.last().is_none_or(|prev| last > prev + 1.0) {
                    starts.push(last);
                }
            } else {
                starts.push(y1 as f64);
            }
            let cap = if split { VREC_SPLIT_H as usize } else { VREC_H };
            for start in starts {
                let sy = start.round_ties_even() as u32;
                let ey = ((start + length).round_ties_even() as u32).min(y2);
                if ey <= sy {
                    continue;
                }
                let nh = (((ey - sy) as f64 * scale).round_ties_even() as usize).clamp(1, cap);
                out.push(Segment { line, bbox: [x1, sy, x2, ey], effective: (VREC_W, nh) });
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    ch: char,
    bbox: [u32; 4],
    conf: f32,
}

fn suppress(mut candidates: Vec<Candidate>, vertical: bool) -> String {
    let axis = usize::from(vertical);
    candidates.sort_by(|a, b| b.conf.total_cmp(&a.conf));
    let mut accepted: Vec<Candidate> = Vec::new();
    for c in candidates {
        let (start, end) = (c.bbox[axis] as f64, c.bbox[axis + 2] as f64);
        let overlaps = accepted.iter().any(|a| {
            let (a1, a2) = (a.bbox[axis] as f64, a.bbox[axis + 2] as f64);
            let inter = (end.min(a2) - start.max(a1)).max(0.0);
            inter / ((end - start).min(a2 - a1) + 1e-6) > NMS_OVERLAP
        });
        if !overlaps {
            accepted.push(c);
        }
    }
    accepted.sort_by_key(|c| c.bbox[axis]);
    let mut chars: Vec<char> = accepted.into_iter().map(|c| c.ch).collect();
    for (wrong, right) in SWAPPED_PAIRS {
        if let Some(i) = chars.windows(2).position(|w| w == wrong) {
            chars[i] = right[0];
            chars[i + 1] = right[1];
        }
    }
    chars.into_iter().filter(|c| !c.is_control()).collect()
}

fn recognize(
    horizontal: &mut Session,
    vertical_session: &mut Session,
    bgr: &[u8],
    width: usize,
    _height: usize,
    boxes: &[Detection],
) -> Result<Vec<LineBox>, String> {
    let mut candidates = vec![Vec::new(); boxes.len()];
    for (vertical, session) in [(false, horizontal), (true, vertical_session)] {
        let size = if vertical { (VREC_W, VREC_H) } else { (REC_W, REC_H) };
        let item_len = 3 * size.1 * size.0;
        for chunk in segments(boxes, vertical).chunks(MAX_BATCH) {
            let mut batch = vec![0.0f32; chunk.len() * item_len];
            for (i, seg) in chunk.iter().enumerate() {
                resize_bgr(bgr, width, seg.bbox, size, seg.effective, &mut batch[i * item_len..(i + 1) * item_len]);
            }
            let target = vec![size.0 as i64, size.1 as i64];
            let outputs = session
                .run(ort::inputs![
                    "images" => Tensor::from_array(([chunk.len(), 3, size.1, size.0], batch)).map_err(|e| e.to_string())?,
                    "orig_target_sizes" => Tensor::from_array(([1usize, 2], target)).map_err(|e| e.to_string())?,
                ])
                .map_err(|e| e.to_string())?;
            let raw = decode_outputs(&outputs, chunk.len())?;
            for (i, seg) in chunk.iter().enumerate().take(raw.batch) {
                for j in 0..raw.count {
                    let k = i * raw.count + j;
                    let score = raw.scores[k];
                    if !score.is_finite() || score < REC_THRESHOLD {
                        continue;
                    }
                    let Some(ch) = u32::try_from(raw.labels[k]).ok().and_then(char::from_u32) else {
                        continue;
                    };
                    let mut b: [f32; 4] = raw.boxes[k * 4..k * 4 + 4].try_into().unwrap();
                    if b.iter().any(|v| !v.is_finite()) {
                        continue;
                    }
                    let axis = usize::from(vertical);
                    let limit = if vertical { seg.effective.1 } else { seg.effective.0 } as f32;
                    if b[axis] >= limit {
                        continue;
                    }
                    b[axis] = b[axis].min(limit);
                    b[axis + 2] = b[axis + 2].min(limit);
                    let (ew, eh) = (seg.effective.0 as f32, seg.effective.1 as f32);
                    let [x1, y1, x2, y2] = seg.bbox;
                    let mapped: [u32; 4] = std::array::from_fn(|n| {
                        let (origin, extent, denom) = if n % 2 == 0 { (x1, x2 - x1, ew) } else { (y1, y2 - y1, eh) };
                        (origin as f32 + (b[n] / denom * extent as f32).trunc()).clamp(origin as f32, (origin + extent) as f32) as u32
                    });
                    if mapped[2] <= mapped[0] || mapped[3] <= mapped[1] {
                        continue;
                    }
                    candidates[seg.line].push(Candidate { ch, bbox: mapped, conf: score });
                }
            }
        }
    }
    Ok(boxes
        .iter()
        .zip(candidates)
        .filter_map(|(d, cs)| {
            let vertical = d.bbox[3] - d.bbox[1] > d.bbox[2] - d.bbox[0];
            let text = suppress(cs, vertical);
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| LineBox { text: trimmed.to_string(), bbox: d.bbox, vertical })
        })
        .collect())
}

fn overlap_1d(a1: u32, a2: u32, b1: u32, b2: u32) -> u32 {
    a2.min(b2).saturating_sub(a1.max(b1))
}

/// Drops furigana (ruby text), tiny UI buttons clipped into the crop, orders
/// lines in Japanese reading order (top-to-bottom horizontal or right-to-left
/// vertical), and separates a speaker nameplate when present.
pub(crate) fn clean_lines(lines: Vec<LineBox>) -> ReadOut {
    let lines: Vec<LineBox> = lines.into_iter().filter(|l| !l.text.trim().is_empty()).collect();
    if lines.is_empty() {
        return ReadOut::default();
    }
    let thickness = |l: &LineBox| if l.vertical { l.w() } else { l.h() };
    let mut thicks: Vec<u32> = lines.iter().filter(|l| l.text.chars().count() >= 2).map(thickness).collect();
    if thicks.is_empty() {
        thicks = lines.iter().map(thickness).collect();
    }
    thicks.sort_unstable_by(|a, b| b.cmp(a));
    let ref_thick = if thicks.len() >= 3 && (thicks[0] as f64) > 1.6 * thicks[1] as f64 { thicks[1] } else { thicks[0] };

    let kept: Vec<LineBox> = lines
        .iter()
        .filter(|b| {
            if ref_thick < 20 {
                return true;
            }
            let bt = thickness(b) as f64;
            // UI buttons (`SAVE`, `AUTO`, `オプション`) at the margin of a crop
            if ref_thick >= 28 && bt < 0.45 * ref_thick as f64 {
                return false;
            }
            // Horizontal ruby sits just above a taller horizontal line
            if !b.vertical && bt < 0.55 * ref_thick as f64 {
                let ruby = lines.iter().any(|m| {
                    !m.vertical
                        && (m.h() as f64) >= 0.70 * ref_thick as f64
                        && (b.h() as f64) < 0.65 * m.h() as f64
                        && overlap_1d(b.bbox[0], b.bbox[2], m.bbox[0], m.bbox[2]) as f64 >= 0.30 * b.w() as f64
                        && {
                            let gap = m.bbox[1] as i32 - b.bbox[3] as i32;
                            gap >= -(m.h() as i32 * 35 / 100) && gap <= m.h() as i32 * 60 / 100
                        }
                });
                if ruby {
                    return false;
                }
            }
            // Vertical ruby sits just to the right of a wider vertical column
            if b.vertical && bt < 0.55 * ref_thick as f64 {
                let ruby = lines.iter().any(|m| {
                    m.vertical
                        && (m.w() as f64) >= 0.70 * ref_thick as f64
                        && (b.w() as f64) < 0.65 * m.w() as f64
                        && overlap_1d(b.bbox[1], b.bbox[3], m.bbox[1], m.bbox[3]) as f64 >= 0.30 * b.h() as f64
                        && {
                            let gap = b.bbox[0] as i32 - m.bbox[2] as i32;
                            gap >= -(m.w() as i32 * 35 / 100) && gap <= m.w() as i32 * 60 / 100
                        }
                });
                if ruby {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    if kept.is_empty() {
        return ReadOut::default();
    }

    let v_chars: usize = kept.iter().filter(|l| l.vertical).map(|l| l.text.chars().count()).sum();
    let h_chars: usize = kept.iter().filter(|l| !l.vertical).map(|l| l.text.chars().count()).sum();
    if v_chars > h_chars {
        return order_vertical(kept);
    }
    order_horizontal(kept)
}

fn join_fragments(a: &str, b: &str) -> String {
    let space = a.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()) && b.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    if space { format!("{a} {b}") } else { format!("{a}{b}") }
}

fn order_vertical(mut boxes: Vec<LineBox>) -> ReadOut {
    let min_vy = boxes.iter().filter(|b| b.vertical).map(|b| b.bbox[1]).min().unwrap_or(0);
    let mut speaker = None;
    // A horizontal nameplate strictly above vertical columns
    if let Some(idx) = boxes.iter().position(|b| !b.vertical && b.bbox[3] <= min_vy + 4) {
        if let Some(name) = speaker_text(&boxes[idx].text, true) {
            speaker = Some(name);
            boxes.remove(idx);
        }
    }
    let mut cols: Vec<LineBox> = boxes.into_iter().filter(|b| b.vertical).collect();
    cols.sort_by(|a, b| b.bbox[2].cmp(&a.bbox[2]).then_with(|| a.bbox[1].cmp(&b.bbox[1])));
    let mut merged: Vec<LineBox> = Vec::new();
    for col in cols {
        if let Some(prev) = merged.last_mut().filter(|p| {
            overlap_1d(p.bbox[0], p.bbox[2], col.bbox[0], col.bbox[2]) as f64 > 0.5 * p.w().min(col.w()) as f64
        }) {
            if col.bbox[1] < prev.bbox[1] {
                prev.text = join_fragments(&col.text, &prev.text);
            } else {
                prev.text = join_fragments(&prev.text, &col.text);
            }
            prev.bbox = [prev.bbox[0].min(col.bbox[0]), prev.bbox[1].min(col.bbox[1]), prev.bbox[2].max(col.bbox[2]), prev.bbox[3].max(col.bbox[3])];
        } else {
            merged.push(col);
        }
    }
    ReadOut { speaker, lines: merged.into_iter().map(|c| c.text).collect() }
}

fn order_horizontal(mut boxes: Vec<LineBox>) -> ReadOut {
    boxes.sort_by(|a, b| a.bbox[1].cmp(&b.bbox[1]).then_with(|| a.bbox[0].cmp(&b.bbox[0])));
    let mut rows: Vec<Vec<LineBox>> = Vec::new();
    for b in boxes {
        if let Some(row) = rows.last_mut().filter(|r| {
            let (ry1, ry2) = (r[0].bbox[1], r[0].bbox[3]);
            overlap_1d(ry1, ry2, b.bbox[1], b.bbox[3]) as f64 > 0.5 * (ry2 - ry1).min(b.h()) as f64
        }) {
            row.push(b);
        } else {
            rows.push(vec![b]);
        }
    }
    let mut merged: Vec<LineBox> = rows
        .into_iter()
        .map(|mut row| {
            row.sort_by_key(|b| b.bbox[0]);
            let mut acc = row.remove(0);
            for next in row {
                acc.text = join_fragments(&acc.text, &next.text);
                acc.bbox = [acc.bbox[0].min(next.bbox[0]), acc.bbox[1].min(next.bbox[1]), acc.bbox[2].max(next.bbox[2]), acc.bbox[3].max(next.bbox[3])];
            }
            acc
        })
        .collect();

    let mut speaker = None;
    if merged.len() >= 2 {
        let first = &merged[0];
        let second = &merged[1];
        let body_h = merged[1..].iter().map(LineBox::h).max().unwrap_or(0);
        let body_w = merged[1..].iter().map(LineBox::w).max().unwrap_or(0);
        let quoted_next = second.text.trim_start().starts_with(['「', '『', '（']);
        let smaller_tag = body_h >= 24 && (first.h() as f64) <= 0.82 * body_h as f64 && (first.w() as f64) <= 0.45 * body_w as f64;
        let above = first.bbox[3] <= second.bbox[1] + second.h() / 5;
        if above {
            if let Some(name) = bracketed_speaker(&first.text) {
                speaker = Some(name);
                merged.remove(0);
            } else if quoted_next || smaller_tag {
                if let Some(name) = speaker_text(&first.text, false) {
                    speaker = Some(name);
                    merged.remove(0);
                }
            }
        }
    }
    ReadOut { speaker, lines: merged.into_iter().map(|r| r.text).collect() }
}

fn bracketed_speaker(text: &str) -> Option<String> {
    let t = text.trim();
    for (open, close) in [('【', '】'), ('〔', '〕')] {
        if let Some(inner) = t.strip_prefix(open).and_then(|s| s.strip_suffix(close)) {
            let inner = inner.trim();
            let count = inner.chars().count();
            if (1..=20).contains(&count) && !inner.contains([open, close]) {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn speaker_text(text: &str, allow_brackets: bool) -> Option<String> {
    if allow_brackets {
        if let Some(b) = bracketed_speaker(text) {
            return Some(b);
        }
    }
    let t = text.trim();
    let count = t.chars().count();
    if !(1..=16).contains(&count) {
        return None;
    }
    let sentence_punct = ['。', '、', '，', '.', ',', '！', '!', '？', '?', '…', '「', '」', '『', '』', '（', '）', '(', ')'];
    (!t.contains(sentence_punct)).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_at(text: &str, bbox: [u32; 4]) -> LineBox {
        LineBox { text: text.to_string(), bbox, vertical: bbox[3] - bbox[1] > bbox[2] - bbox[0] }
    }

    #[test]
    fn filters_ui_buttons_and_extracts_nameplate() {
        // Coordinates and text from MeikiOCR's benchmark visual-novel frame
        let raw = vec![
            box_at("ナルホド", [237, 738, 398, 773]),
            box_at("こ、こんなにドキドキするの、", [388, 802, 1234, 861]),
            box_at("小学校の学級裁判のとき以来です。", [383, 883, 1358, 947]),
            box_at("法廷記録", [1749, 995, 1853, 1021]),
            box_at("オプション", [1547, 997, 1677, 1020]),
        ];
        let out = clean_lines(raw);
        assert_eq!(out.speaker.as_deref(), Some("ナルホド"));
        assert_eq!(out.lines, ["こ、こんなにドキドキするの、", "小学校の学級裁判のとき以来です。"]);
    }

    #[test]
    fn drops_horizontal_furigana_without_losing_narration() {
        let raw = vec![
            box_at("がっきゅうさいばん", [430, 780, 610, 798]),
            box_at("学級裁判が始まった。", [380, 802, 920, 854]),
            box_at("誰も口を開かない。", [380, 872, 860, 924]),
        ];
        let out = clean_lines(raw);
        assert_eq!(out.speaker, None);
        assert_eq!(out.lines, ["学級裁判が始まった。", "誰も口を開かない。"]);
    }

    #[test]
    fn keeps_short_narration_when_same_height_and_unquoted() {
        let raw = vec![
            box_at("朝になった", [200, 700, 460, 750]),
            box_at("窓の外は雨が降っている。", [200, 768, 880, 818]),
        ];
        let out = clean_lines(raw);
        assert_eq!(out.speaker, None);
        assert_eq!(out.lines, ["朝になった", "窓の外は雨が降っている。"]);
    }

    #[test]
    fn extracts_speaker_before_quoted_dialogue_or_brackets() {
        let quoted = vec![
            box_at("美咲", [200, 700, 310, 748]),
            box_at("「おはよう、今日も早いね」", [200, 768, 860, 818]),
        ];
        let out = clean_lines(quoted);
        assert_eq!(out.speaker.as_deref(), Some("美咲"));
        assert_eq!(out.lines, ["「おはよう、今日も早いね」"]);

        let bracketed = vec![
            box_at("【主人公】", [200, 700, 420, 748]),
            box_at("まだ眠い目をこすった。", [200, 768, 820, 818]),
        ];
        let out = clean_lines(bracketed);
        assert_eq!(out.speaker.as_deref(), Some("主人公"));
        assert_eq!(out.lines, ["まだ眠い目をこすった。"]);
    }

    #[test]
    fn orders_vertical_columns_right_to_left_and_drops_vertical_ruby() {
        let raw = vec![
            // Left column (second in reading order)
            box_at("静かな夜だった。", [520, 120, 568, 620]),
            // Right column (first in reading order) + ruby on its right edge
            box_at("とお", [692, 180, 710, 260]),
            box_at("遠くで鐘が鳴る、", [640, 120, 688, 610]),
        ];
        let out = clean_lines(raw);
        assert_eq!(out.speaker, None);
        assert_eq!(out.lines, ["遠くで鐘が鳴る、", "静かな夜だった。"]);
    }

    #[test]
    fn nms_and_swapped_compounds() {
        let raw = vec![
            Candidate { ch: '談', bbox: [0, 0, 20, 28], conf: 0.92 },
            Candidate { ch: 'あ', bbox: [2, 0, 19, 28], conf: 0.40 },
            Candidate { ch: '冗', bbox: [21, 0, 40, 28], conf: 0.88 },
        ];
        assert_eq!(suppress(raw, false), "冗談");
    }

    #[test]
    fn bgr_bilinear_resize_preserves_channels_and_zero_padding() {
        let bgr = [10u8, 128, 255];
        let mut out = vec![0.0f32; 3 * 2 * 2];
        resize_bgr(&bgr, 1, [0, 0, 1, 1], (2, 2), (1, 1), &mut out);
        assert!((out[0] - 10.0 / 255.0).abs() < 1e-6);
        assert!((out[4] - 128.0 / 255.0).abs() < 1e-6);
        assert!((out[8] - 1.0).abs() < 1e-6);
        assert_eq!(out[3], 0.0);
    }

    #[test]
    #[ignore]
    fn live_models_load_and_handle_blank_crop() {
        let out = read_bgr(&vec![0u8; 320 * 120 * 3], 320, 120, |_| {}).unwrap();
        assert!(out.lines.is_empty());
    }
}
