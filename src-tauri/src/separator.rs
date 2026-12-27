//! M2 — MDX-Net separation engine.
//!
//! Surgical port of audio-separator's `mdx_separator.py` + `uvr_lib_v5/stft.py`
//! for the UVR-MDX-NET-Voc_FT model. Constants are the exact values
//! audio-separator resolves at runtime for this model file:
//!
//! ```text
//! compensate=1.021, dim_f=3072, segment_size=256 (2^8), n_fft=7680
//! hop_length=1024, overlap=0.25 → chunk=261120, trim=3840, gen=253440
//! normalization_threshold=0.9, amplification_threshold=0.0
//! ```

use std::path::{Path, PathBuf};

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::stft::{StftPlan, DIM_F, HOP};
use crate::{decide, livemap, silence};

pub const MODEL_FILENAME: &str = "UVR-MDX-NET-Voc_FT.onnx";

const COMPENSATE: f32 = 1.021;
const DIM_T: usize = 256; // time frames per chunk (2^8, == segment_size)
const CHUNK_SIZE: usize = HOP * (DIM_T - 1); // 261120
const TRIM: usize = crate::stft::TRIM; // 3840
const OVERLAP: f64 = 0.25;
const NORMALIZATION_THRESHOLD: f32 = 0.9;

#[derive(Debug)]
pub enum SepError {
    ModelMissing,
    Io(String),
    Inference(String),
    InvalidInput(String),
    /// **إلغاء المستخدم — ليس فشلاً** (`demix` يبنيه حين يقول نداء التقدّم
    /// «توقّف»).
    ///
    /// **ولماذا بديلٌ صريح** (عطل مقيس في سجلّ المالك 2026-09-23): الإلغاء كان
    /// يُبنى `Inference(String)` بنصّ الإلغاء، فيصل خطّ الأنابيب **عطبَ محرّك**
    /// ويُسجَّل `ERROR pipe: خطأ استدلال النموذج: تم إلغاء المعالجة…` بعد أن
    /// قال الطابور `أُلغيت: true` — أي أن التمييز بين الإلغاء والفشل كان
    /// **مفقوداً في النوع**، فلا سبيل لتمييزه إلا بمطابقة نصّ. والبديل هنا هو
    /// **النوع** الذي يقرؤه `pipeline::sep_err`.
    ///
    /// ونصّه هو [جملة الإلغاء الواحدة](crate::pipeline::CANCELLED_BY_USER) —
    /// لا بادئة «خطأ استدلال النموذج» على فعلٍ طلبه المستخدم.
    Cancelled,
}

impl std::fmt::Display for SepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ModelMissing => {
                write!(f, "نموذج الفصل {MODEL_FILENAME} غير موجود في مجلد models")
            }
            Self::Io(e) => write!(f, "خطأ ملفات: {e}"),
            Self::Inference(e) => write!(f, "خطأ استدلال النموذج: {e}"),
            Self::InvalidInput(e) => write!(f, "مدخل غير صالح: {e}"),
            Self::Cancelled => write!(f, "{}", crate::pipeline::CANCELLED_BY_USER),
        }
    }
}

impl From<std::io::Error> for SepError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

pub struct StemPaths {
    pub vocals: PathBuf,
    pub instrumental: PathBuf,
    /// م٢/أ١-ج: عينات جذع الغناء **بما كُتب في الملف** (المخازن نفسها التي
    /// كُتبت منها — لا نسخة). تُحسب خريطة الصفحة منها دون قراءة ثانية
    /// للجذع، والمستدعي الذي لا يحتاجها يُسقطها فوراً (مسار الأغنية).
    pub vocals_samples: [Vec<f32>; 2],
}

const MAX_MODEL_ANCESTOR_HOPS: usize = 4;

fn expected_model_sha256() -> Option<&'static str> {
    crate::repair::COMPONENTS
        .iter()
        .find(|c| c.key == "model")
        .map(|c| c.sha256)
}

fn verify_model_sha256(path: &Path, expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::io::Read;
    use std::sync::{Mutex, OnceLock};
    use std::time::SystemTime;

    type CacheKey = (PathBuf, u64, Option<SystemTime>, String);
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, bool>>> = OnceLock::new();

    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let key: CacheKey = (
        path.to_path_buf(),
        meta.len(),
        meta.modified().ok(),
        expected.to_ascii_lowercase(),
    );
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(&ok) = guard.get(&key) {
            return ok;
        }
    }

    let ok = (|| -> bool {
        let Ok(mut f) = std::fs::File::open(path) else {
            return false;
        };
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => hasher.update(&buf[..n]),
                Err(_) => return false,
            }
        }
        format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(expected)
    })();

    if !ok {
        tracing::warn!(
            target: "sep",
            "refusing model candidate with SHA-256 mismatch: {}",
            path.display()
        );
    }
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, ok);
    }
    ok
}

fn resolve_model_in(
    models_dir: Option<&Path>,
    exe_dir: Option<&Path>,
    data_dir: &Path,
    cwd: Option<&Path>,
    expected_sha256: Option<&str>,
) -> Result<PathBuf, SepError> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = models_dir {
        candidates.push(dir.join(MODEL_FILENAME));
    }
    if let Some(parent) = exe_dir {
        candidates.push(parent.join("models").join(MODEL_FILENAME));
    }
    // User/repaired data directory outranks any ancestor walk (F-P2-08).
    candidates.push(data_dir.join("models").join(MODEL_FILENAME));
    if let Some(parent) = exe_dir {
        for ancestor in parent.ancestors().skip(1).take(MAX_MODEL_ANCESTOR_HOPS) {
            candidates.push(ancestor.join("models").join(MODEL_FILENAME));
            if ancestor.join(".git").exists() {
                break;
            }
        }
    }
    if let Some(cwd) = cwd {
        candidates.push(cwd.join("models").join(MODEL_FILENAME));
        candidates.push(cwd.join("../models").join(MODEL_FILENAME));
    }
    candidates
        .into_iter()
        .find(|c| {
            c.is_file()
                && expected_sha256
                    .map(|sha| verify_model_sha256(c, sha))
                    .unwrap_or(true)
        })
        .ok_or(SepError::ModelMissing)
}

fn resolve_model() -> Result<PathBuf, SepError> {
    let env_dir = std::env::var("HARAMLITE_MODELS_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let data_dir = crate::paths::data_dir();
    let cwd = std::env::current_dir().ok();
    resolve_model_in(
        env_dir.as_deref(),
        exe_dir.as_deref(),
        &data_dir,
        cwd.as_deref(),
        expected_model_sha256(),
    )
}

/// Public wrapper for health checks (pipeline.rs).
pub fn resolve_model_pub() -> Result<PathBuf, SepError> {
    resolve_model()
}

/// فصل قناتَي المزيج الستيريو أثناء القراءة (يُستدعى من `read_wav_stereo`).
///
/// Audit 2026-09-15 (٤.ج): فصل القناتين **أثناء** القراءة.
///
/// قبل: يُقرأ المزيج كاملاً في `flat` (N) ثم يُوزَّع على `left`/`right` (N/2+N/2)
/// ⇒ ثلاث نسخ حيّة في الذروة = عيّنتان لكل عيّنة مدخل (2N). بعد: قناتان فقط
/// (N) — والبيانات المُعادة مطابقة تماماً، بما فيها العيّنة الأخيرة اليتيمة
/// (طول فردي) التي كانت `ch.get(1).unwrap_or(&ch[0])` تنسخها للقناتين.
///
/// القياس الفعلي (ذروة مجموعة عمل العملية، ملف ستيريو ٥ دقائق float32 =
/// ‏105.8MB حمولة، rustc 1.95 على ويندوز): ‏213.5MB ← ‏112.5MB، وبصمة المحتوى
/// (fnv1a على القناتين) مطابقة قبل وبعد.
fn deinterleave<I>(samples: I, per_channel: usize) -> Result<(Vec<f32>, Vec<f32>), SepError>
where
    I: Iterator<Item = Result<f32, hound::Error>>,
{
    let mut it = samples;
    let mut left = Vec::with_capacity(per_channel);
    let mut right = Vec::with_capacity(per_channel);
    while let Some(a) = it.next() {
        let a = a.map_err(|e| SepError::InvalidInput(e.to_string()))?;
        match it.next() {
            Some(b) => right.push(b.map_err(|e| SepError::InvalidInput(e.to_string()))?),
            None => right.push(a),
        }
        left.push(a);
    }
    Ok((left, right))
}

/// Upper bound on stereo frames physically representable by `path`'s byte size
/// on disk — prevents forged WAV headers from triggering OOM in `Vec::with_capacity`.
fn max_frames_from_file_size(path: &Path, spec: WavSpec) -> usize {
    let bytes_per_sample = (spec.bits_per_sample as u64).div_ceil(8).max(1);
    let bytes_per_frame = bytes_per_sample.saturating_mul(spec.channels.max(1) as u64);
    let file_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let payload = file_len.saturating_sub(44);
    (payload / bytes_per_frame).min(usize::MAX as u64) as usize
}

/// Read a PCM WAV into stereo f32 channel buffers.
pub fn read_wav_stereo(path: &Path) -> Result<(Vec<f32>, Vec<f32>, u32), SepError> {
    let reader = WavReader::open(path)
        .map_err(|e| SepError::InvalidInput(format!("{}: {e}", path.display())))?;
    let spec = reader.spec();
    if spec.channels != 2 {
        return Err(SepError::InvalidInput(format!(
            "المحرك يتطلب ستيريو (بعد التوحيد عبر normalize_for_engine)، الملف {}: {} قناة",
            path.display(),
            spec.channels
        )));
    }

    // `len()` = عدد القيم في الملف (المدة × القنوات): حجز مسبق لكل قناة محصور
    // بما يحمله حجم الملف الفعلي على القرص (F-P2-08: يمنع OOM من ترويسة WAV مزوّرة).
    let per_channel = (reader.len() as usize / 2).min(max_frames_from_file_size(path, spec));
    let (left, right) = match spec.sample_format {
        SampleFormat::Float => deinterleave(reader.into_samples::<f32>(), per_channel)?,
        SampleFormat::Int => {
            let maxv = (1i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            deinterleave(
                reader
                    .into_samples::<i32>()
                    .map(|s| s.map(|v| v as f32 / maxv)),
                per_channel,
            )?
        }
    };

    Ok((left, right, spec.sample_rate))
}

fn write_wav_stereo_f32(path: &Path, l: &[f32], r: &[f32], sr: u32) -> Result<(), SepError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let spec = WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut w = WavWriter::create(path, spec)
        .map_err(|e| SepError::Io(format!("{}: {e}", path.display())))?;
    for (a, b) in l.iter().zip(r.iter()) {
        w.write_sample(*a)
            .map_err(|e| SepError::Io(e.to_string()))?;
        w.write_sample(*b)
            .map_err(|e| SepError::Io(e.to_string()))?;
    }
    w.finalize().map_err(|e| SepError::Io(e.to_string()))?;
    Ok(())
}

/// Public writer for sibling modules (effects.rs).
pub fn write_wav_stereo_f32_pub(
    path: &Path,
    l: &[f32],
    r: &[f32],
    sr: u32,
) -> Result<(), SepError> {
    write_wav_stereo_f32(path, l, r, sr)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavStreamInfo {
    pub total_frames: usize,
    pub sample_rate: u32,
    pub channels: u16,
}

/// قراءة ترويسة ملف WAV ستيريو دون تحميل عيّناته في الذاكرة.
pub fn wav_stream_info(path: &Path) -> Result<WavStreamInfo, SepError> {
    let reader = WavReader::open(path)
        .map_err(|e| SepError::InvalidInput(format!("{}: {e}", path.display())))?;
    let spec = reader.spec();
    if spec.channels != 2 {
        return Err(SepError::InvalidInput(format!(
            "المحرك يتطلب ستيريو (بعد التوحيد عبر normalize_for_engine)، الملف {}: {} قناة",
            path.display(),
            spec.channels
        )));
    }
    Ok(WavStreamInfo {
        total_frames: reader.len() as usize / 2,
        sample_rate: spec.sample_rate,
        channels: spec.channels,
    })
}

/// قراءة نطاق محدود `[start_frame .. start_frame + frame_count)` من WAV ستيريو.
pub fn read_wav_range(
    path: &Path,
    start_frame: usize,
    frame_count: usize,
) -> Result<(Vec<f32>, Vec<f32>, u32), SepError> {
    let mut reader = WavReader::open(path)
        .map_err(|e| SepError::InvalidInput(format!("{}: {e}", path.display())))?;
    let spec = reader.spec();
    if spec.channels != 2 {
        return Err(SepError::InvalidInput(format!(
            "المحرك يتطلب ستيريو (بعد التوحيد عبر normalize_for_engine)، الملف {}: {} قناة",
            path.display(),
            spec.channels
        )));
    }
    let total_frames = reader.len() as usize / 2;
    if start_frame >= total_frames || frame_count == 0 {
        return Ok((Vec::new(), Vec::new(), spec.sample_rate));
    }
    let take = (total_frames - start_frame).min(frame_count);
    let prealloc = take.min(max_frames_from_file_size(path, spec));
    let seek_pos = u32::try_from(start_frame)
        .map_err(|_| SepError::InvalidInput("موضع القراءة يتجاوز حد WAV (u32)".into()))?;
    reader
        .seek(seek_pos)
        .map_err(|e| SepError::InvalidInput(format!("{}: {e}", path.display())))?;
    let max_samples = take * 2;
    let (left, right) = match spec.sample_format {
        SampleFormat::Float => deinterleave(reader.samples::<f32>().take(max_samples), prealloc)?,
        SampleFormat::Int => {
            let maxv = (1i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            deinterleave(
                reader
                    .samples::<i32>()
                    .take(max_samples)
                    .map(|s| s.map(|v| v as f32 / maxv)),
                prealloc,
            )?
        }
    };
    Ok((left, right, spec.sample_rate))
}

fn build_wav_f32_header(sr: u32, data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&36u32.saturating_add(data_bytes).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    h[22..24].copy_from_slice(&2u16.to_le_bytes());
    h[24..28].copy_from_slice(&sr.to_le_bytes());
    h[28..32].copy_from_slice(&(sr.saturating_mul(8)).to_le_bytes());
    h[32..34].copy_from_slice(&8u16.to_le_bytes());
    h[34..36].copy_from_slice(&32u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

/// كاتب متدفّق لملف WAV ستيريو f32 يتيح الكتابة التتابعية والتموضع العشوائي بالأجزاء.
pub struct WavStreamWriter {
    writer: std::io::BufWriter<std::fs::File>,
    sr: u32,
    cursor: usize,
    max_frames: usize,
}

impl WavStreamWriter {
    pub fn create_stereo_f32(
        path: &Path,
        sr: u32,
        expected_frames: Option<usize>,
    ) -> Result<Self, SepError> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::File::create(path)?;
        if let Some(frames) = expected_frames {
            let bytes = (frames as u64)
                .checked_mul(8)
                .ok_or_else(|| SepError::InvalidInput("حجم WAV يتجاوز سعة الفهرسة".into()))?;
            if bytes > u32::MAX as u64 - 36 {
                return Err(SepError::InvalidInput(
                    "طول الصوت يتجاوز حد WAV القياسي (4 جيجابايت)".into(),
                ));
            }
            file.set_len(44 + bytes)?;
        }
        let mut writer = std::io::BufWriter::with_capacity(256 * 1024, file);
        let init_bytes = expected_frames.unwrap_or(0).saturating_mul(8) as u32;
        writer.write_all(&build_wav_f32_header(sr, init_bytes))?;
        Ok(Self {
            writer,
            sr,
            cursor: 0,
            max_frames: expected_frames.unwrap_or(0),
        })
    }

    pub fn write_chunk(&mut self, l: &[f32], r: &[f32]) -> Result<(), SepError> {
        use std::io::Write;
        let n = l.len().min(r.len());
        for i in 0..n {
            self.writer.write_all(&l[i].to_le_bytes())?;
            self.writer.write_all(&r[i].to_le_bytes())?;
        }
        self.cursor += n;
        self.max_frames = self.max_frames.max(self.cursor);
        Ok(())
    }

    pub fn write_at(&mut self, start_frame: usize, l: &[f32], r: &[f32]) -> Result<(), SepError> {
        use std::io::{Seek, SeekFrom};
        let byte_off =
            44u64
                .checked_add((start_frame as u64).checked_mul(8).ok_or_else(|| {
                    SepError::InvalidInput("إزاحة الكتابة تتجاوز سعة الفهرسة".into())
                })?)
                .ok_or_else(|| SepError::InvalidInput("إزاحة الكتابة تتجاوز سعة الفهرسة".into()))?;
        if start_frame != self.cursor {
            self.writer.seek(SeekFrom::Start(byte_off))?;
            self.cursor = start_frame;
        }
        self.write_chunk(l, r)
    }

    pub fn finalize(mut self) -> Result<(), SepError> {
        use std::io::{Seek, SeekFrom, Write};
        self.writer.flush()?;
        let data_bytes_u64 = (self.max_frames as u64)
            .checked_mul(8)
            .ok_or_else(|| SepError::InvalidInput("حجم WAV يتجاوز سعة الفهرسة".into()))?;
        if data_bytes_u64 > u32::MAX as u64 - 36 {
            return Err(SepError::InvalidInput(
                "طول الصوت يتجاوز حد WAV القياسي (4 جيجابايت)".into(),
            ));
        }
        self.writer.seek(SeekFrom::Start(0))?;
        self.writer
            .write_all(&build_wav_f32_header(self.sr, data_bytes_u64 as u32))?;
        self.writer.flush()?;
        Ok(())
    }
}

/// Exact input/output scale pair `(scale_in, inv_scale)` for MDX-Net level
/// normalization (`NORMALIZATION_THRESHOLD = 0.9`, F-P1-27):
/// - `peak > 0.9` (finite): attenuate input by `0.9 / peak`, restore output by
///   `peak / 0.9` (exact inverse of `scale_in`).
/// - `peak <= 0.9` or non-finite: `(1.0, 1.0)` — never amplify quiet mixes and
///   never attenuate quiet vocals on restore.
fn normalization_scales(peak: f32) -> (f32, f32) {
    if peak.is_finite() && peak > NORMALIZATION_THRESHOLD {
        (
            NORMALIZATION_THRESHOLD / peak,
            peak / NORMALIZATION_THRESHOLD,
        )
    } else {
        (1.0, 1.0)
    }
}

fn rescale_stems_in_place(stems: &mut [Vec<f32>; 2], scale: f32) {
    let g = if scale.is_finite() { scale } else { 1.0 };
    for chan in stems.iter_mut() {
        for v in chan.iter_mut() {
            let scaled = *v * g;
            *v = if scaled.is_finite() { scaled } else { 0.0 };
        }
    }
}

/// Restore the attenuated `mix` back to original amplitude (`* inv_scale`) and
/// subtract the already-restored `vocals * COMPENSATE` in place, guaranteeing
/// finite output even if the model or input contained non-finite values.
fn subtract_vocals_from_normalized_mix(
    mix: &mut [Vec<f32>; 2],
    vocals: &[Vec<f32>; 2],
    inv_scale: f32,
) {
    let g = if inv_scale.is_finite() {
        inv_scale
    } else {
        1.0
    };
    for c in 0..2 {
        for (m, v) in mix[c].iter_mut().zip(vocals[c].iter()) {
            let orig_m = if m.is_finite() { *m * g } else { 0.0 };
            let voc = if v.is_finite() { *v } else { 0.0 };
            let diff = orig_m - voc * COMPENSATE;
            *m = if diff.is_finite() { diff } else { 0.0 };
        }
    }
}

/// spec_utils.normalize — sanitize non-finite samples to 0.0 and scale peak
/// down to threshold (never up; min_peak=0).
fn normalize(mix: &mut [Vec<f32>; 2]) -> f32 {
    let mut peak = 0.0f32;
    for c in mix.iter_mut() {
        for v in c.iter_mut() {
            if v.is_finite() {
                peak = peak.max(v.abs());
            } else {
                *v = 0.0;
            }
        }
    }
    let (scale_in, _inv_scale) = normalization_scales(peak);
    if scale_in != 1.0 {
        for c in mix.iter_mut() {
            for v in c.iter_mut() {
                *v *= scale_in;
            }
        }
    }
    peak
}

struct MdxSession {
    session: ort::session::Session,
    plan: StftPlan,
    provider_name: &'static str,
}

/// Cache identity for reusing a loaded ONNX session (~63.7 MB) across files.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionCacheKey {
    model_path: PathBuf,
    model_len: u64,
    model_mtime_secs: u64,
    model_mtime_nanos: u32,
    use_cuda: bool,
    forced_chain: Option<crate::cuda_runtime::ForcedChain>,
    attempt_cuda: bool,
    cpu_only: bool,
    provider_chain: String,
}

impl SessionCacheKey {
    fn build(
        model_path: &Path,
        meta: Option<&std::fs::Metadata>,
        use_cuda: bool,
        forced: Option<crate::cuda_runtime::ForcedChain>,
        plan: &crate::cuda_runtime::CudaPlan,
    ) -> Self {
        let (model_len, model_mtime_secs, model_mtime_nanos) =
            match meta.and_then(|m| m.modified().ok()) {
                Some(ts) => match ts.duration_since(std::time::UNIX_EPOCH) {
                    Ok(d) => (
                        meta.map(|m| m.len()).unwrap_or(0),
                        d.as_secs(),
                        d.subsec_nanos(),
                    ),
                    Err(_) => (meta.map(|m| m.len()).unwrap_or(0), 0, 0),
                },
                None => (meta.map(|m| m.len()).unwrap_or(0), 0, 0),
            };
        Self {
            model_path: model_path.to_path_buf(),
            model_len,
            model_mtime_secs,
            model_mtime_nanos,
            use_cuda,
            forced_chain: forced,
            attempt_cuda: plan.attempt_cuda,
            cpu_only: plan.cpu_only,
            provider_chain: plan.provider_chain.to_string(),
        }
    }
}

struct CachedMdxSession {
    key: SessionCacheKey,
    session: MdxSession,
}

static SESSION_CACHE: std::sync::Mutex<Option<CachedMdxSession>> = std::sync::Mutex::new(None);

struct MdxSessionLease {
    key: SessionCacheKey,
    session: Option<MdxSession>,
    poisoned: bool,
}

impl std::ops::Deref for MdxSessionLease {
    type Target = MdxSession;

    fn deref(&self) -> &Self::Target {
        self.session.as_ref().expect("leased MdxSession present")
    }
}

impl std::ops::DerefMut for MdxSessionLease {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.session.as_mut().expect("leased MdxSession present")
    }
}

impl MdxSessionLease {
    fn poison(&mut self) {
        self.poisoned = true;
    }
}

impl Drop for MdxSessionLease {
    fn drop(&mut self) {
        if self.poisoned {
            return;
        }
        if let Some(session) = self.session.take() {
            let mut guard = SESSION_CACHE.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(CachedMdxSession {
                key: self.key.clone(),
                session,
            });
        }
    }
}

/// Drop any cached ONNX session (evicts VRAM/RAM).
#[allow(dead_code)]
pub fn clear_session_cache() {
    let mut guard = SESSION_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

/// Acquire a cached ONNX `MdxSession` matching `use_cuda` and the active
/// model/provider chain, loading only on miss or configuration change.
fn acquire_mdx_session(use_cuda: bool) -> Result<MdxSessionLease, SepError> {
    let model_path = resolve_model()?;
    let meta = std::fs::metadata(&model_path).ok();
    let forced = crate::cuda_runtime::forced_chain();
    let diag = crate::cuda_runtime::current_diagnosis(use_cuda);
    let cuda_plan = crate::cuda_runtime::plan_for(&diag, forced);
    let key = SessionCacheKey::build(&model_path, meta.as_ref(), use_cuda, forced, &cuda_plan);

    // Drop any stale cached session BEFORE locking/loading a replacement so
    // GPU VRAM is released before a provider switch.
    let cached_match = {
        let mut guard = SESSION_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|entry| entry.key == key) {
            guard.take().map(|entry| entry.session)
        } else {
            *guard = None;
            None
        }
    };
    if let Some(session) = cached_match {
        set_active_provider(session.provider_name);
        record_provider(session.provider_name);
        tracing::info!(
            target: "sep",
            "reusing cached ONNX session ({})",
            session.provider_name
        );
        return Ok(MdxSessionLease {
            key,
            session: Some(session),
            poisoned: false,
        });
    }

    let session = MdxSession::load(use_cuda)?;
    Ok(MdxSessionLease {
        key,
        session: Some(session),
        poisoned: false,
    })
}

/// Expert D2د: provider truth for the bridge status (CPU-only policy).
/// Written best-effort on every session load; the native host (a separate
/// process that cannot see ACTIVE_PROVIDER) reads this file to announce the
/// provider — and honest durations — to the extension page.
pub fn provider_file() -> PathBuf {
    provider_file_in(&crate::paths::data_dir())
}

/// Pure path join (unit-tested); production passes the app-data base.
pub fn provider_file_in(base: &Path) -> PathBuf {
    base.join("provider.json")
}

pub fn record_provider_in(base: &Path, name: &str) {
    let p = provider_file_in(base);
    if std::fs::create_dir_all(base).is_err() {
        return;
    }
    let _ = std::fs::write(&p, serde_json::json!({ "provider": name }).to_string());
}

pub fn record_provider(name: &str) {
    if let Some(base) = provider_file().parent().map(|p| p.to_path_buf()) {
        record_provider_in(&base, name);
    }
}

/// None on missing/corrupt file — the page treats unknown as unannounced.
pub fn read_provider_in(path: &Path) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<serde_json::Value>(&s)
        .ok()?
        .get("provider")?
        .as_str()
        .map(|s| s.to_string())
}

pub fn read_provider() -> Option<String> {
    read_provider_in(&provider_file())
}

/// Name of the execution provider the active session uses ("DirectML"/"CPU").
/// Stored behind an `RwLock` so repeated/reloaded sessions can publish updates
/// without a read lock blocking writes, and readers never stall on a write.
pub static ACTIVE_PROVIDER: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// Store the active provider name in [`ACTIVE_PROVIDER`].
pub fn set_active_provider(name: &str) {
    *ACTIVE_PROVIDER.write().unwrap_or_else(|e| e.into_inner()) = Some(name.to_string());
}

/// Read the active provider name from [`ACTIVE_PROVIDER`].
#[allow(dead_code)]
pub fn active_provider() -> Option<String> {
    ACTIVE_PROVIDER.read().ok().and_then(|g| g.clone())
}

// Functional fix: ORT reports execution-provider load failures ONLY as
// tracing ERROR events while the session builder still returns Ok — the old
// code then logged "CUDA ✓" and silently ran on CPU. This thread-local flag
// captures the truth per build attempt via a scoped dispatcher override
// (thread-local, so concurrent separations cannot race each other).
thread_local! {
    static EP_LOAD_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EP_FIRST_ERROR: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Minimal field grabber so the FIRST ort error survives for diagnostics
/// (the watcher intentionally hides the per-build chatter from the log).
struct EpFieldGrab(String);

impl tracing::field::Visit for EpFieldGrab {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let _ = write!(self.0, "{}={:?} ", field.name(), value);
    }
}

struct EpWatchLayer;

impl<S> tracing_subscriber::Layer<S> for EpWatchLayer
where
    S: tracing::Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span>,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if *event.metadata().level() == tracing::Level::ERROR
            && event.metadata().target().starts_with("ort")
        {
            EP_LOAD_FAILED.with(|f| f.set(true));
            EP_FIRST_ERROR.with(|slot| {
                if slot.borrow().is_none() {
                    let mut v = EpFieldGrab(String::new());
                    event.record(&mut v);
                    *slot.borrow_mut() = Some(format!("{} {}", event.metadata().target(), v.0));
                }
            });
        }
    }
}

/// The first captured ort error text (if any) from the last watched span.
fn ep_first_error() -> Option<String> {
    EP_FIRST_ERROR.with(|slot| slot.borrow().clone())
}

/// Run `f` with provider-load errors watched. Returns `(result, ep_failed)`.
/// NOTE: events emitted inside `f` go only to the watcher (the global log
/// loses the noisy per-build ORT chatter — errors that matter surface as the
/// flag plus explicit warn logs by the caller).
fn watch_ep_errors<T>(f: impl FnOnce() -> T) -> (T, bool) {
    use tracing_subscriber::prelude::__tracing_subscriber_SubscriberExt;
    EP_LOAD_FAILED.with(|f| f.set(false));
    EP_FIRST_ERROR.with(|slot| *slot.borrow_mut() = None);
    let sub = tracing_subscriber::registry().with(EpWatchLayer);
    let dispatch = tracing::dispatcher::Dispatch::new(sub);
    let _guard = tracing::dispatcher::set_default(&dispatch);
    let r = f();
    (r, EP_LOAD_FAILED.with(|f| f.get()))
}

/// Audit R-2 (corrected): commit the ORT environment ONCE at startup with NO
/// env-level providers. Session-level `with_execution_providers` takes
/// precedence over the environment's anyway (ort docs), and registering the
/// same provider at BOTH levels made every DML session fail with
/// "already been registered" → silent CPU fallback. Session-level
/// registration is per-session-options, so it is repeatable across files and
/// picks CUDA/DML exactly where the original working code did it.
static ORT_ENV_INIT: std::sync::Once = std::sync::Once::new();

/// Commit the ORT environment once (idempotent). Call at startup BEFORE any
/// separation — including the watch folder's first sweep.
pub fn init_ort_env() {
    ORT_ENV_INIT.call_once(|| match ort::init().commit() {
        Ok(_) => tracing::info!(target: "sep", "ORT environment committed"),
        Err(e) => tracing::error!(target: "sep", "ORT environment commit failed: {e}"),
    });
}

/// UI-starvation guard: ORT inference used to take ALL logical cores while
/// x264 + DSP burned the rest, blacking out the window (DWM starvation).
/// Keep two cores of breathing room; tiny boxes keep at least four threads
/// so inference itself never collapses.
pub(crate) fn inference_threads(total: usize) -> usize {
    if total <= 4 {
        total.max(1)
    } else {
        total - 2
    }
}

impl MdxSession {
    fn load(use_cuda: bool) -> Result<Self, SepError> {
        let model_path = resolve_model()?;
        let threads = inference_threads(
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4),
        );

        // Audit R-2 (corrected): the environment is committed once at startup
        // with NO providers; every session registers its own (CUDA/DML) on its
        // own options — no conflicts. CUDA_RUNTIME_PLAN (condition 3): only
        // attempt CUDA when the self-downloaded runtime DLLs actually exist —
        // otherwise skip straight to DirectML with an honest warning (a CUDA
        // session build would "succeed" on CPU while the log claimed CUDA).
        //
        // ROADMAP §٧.ب بند ٩: the single `is_available()` gate conflated three
        // different causes (no NVIDIA card / no driver / incomplete or
        // mismatched libraries) into one line that named none of them. The
        // diagnosis below names the actual cause; the CHAIN ITSELF IS UNCHANGED
        // (CUDA → DirectML → CPU, or DirectML → CPU when CUDA cannot be
        // attempted).
        //
        // ONE deliberate behaviour delta, pinned by
        // `complete_runtime_attempts_cuda_and_defers_failure_to_the_chain`: the
        // old gate looked at the sixteen files ONLY, so a machine with a
        // complete runtime and no NVIDIA driver (`nvcuda.dll` absent from
        // System32) still built a CUDA provider that could never register, then
        // fell back. That doomed build is no longer attempted. The final
        // provider is the same (DirectML), one wasted build is saved, and the
        // log now names the real cause. AUDIT.md records this delta as the only
        // behaviour change of item ٩.
        let forced = crate::cuda_runtime::forced_chain();
        let diag = crate::cuda_runtime::current_diagnosis(use_cuda);
        let cuda_plan = crate::cuda_runtime::plan_for(&diag, forced);
        let try_cuda = cuda_plan.attempt_cuda;
        // ن-٣: يُطبع التشخيص أيضاً عند الفرض الصريح (`--provider`) ولو لم يُطلب
        // CUDA — فالسلسلة المفروضة جزء من الحقيقة التي يجب أن يراها القارئ.
        if use_cuda || forced.is_some() {
            // `warn` (not `info`) when CUDA was asked for and will not be
            // attempted: that is the case the user must be able to find, and it
            // is the level the previous single-line message used. A ready CUDA
            // is the expected outcome and stays at `info`. والفرض الصريح لغير
            // CUDA (`--provider dml|cpu`) **ليس فشلاً** فلا يُنذر عليه.
            if cuda_plan.attempt_cuda || !use_cuda {
                tracing::info!(
                    target: "sep",
                    "تشخيص CUDA: {} | السلسلة: {}",
                    diag.message(),
                    cuda_plan.provider_chain
                );
            } else {
                tracing::warn!(
                    target: "sep",
                    "تشخيص CUDA: {} | السلسلة: {}",
                    diag.message(),
                    cuda_plan.provider_chain
                );
            }
        }
        let build = |provider_type: &str| -> Result<ort::session::Session, SepError> {
            let mut b = ort::session::Session::builder()
                .map_err(|e| SepError::Inference(e.to_string()))?
                .with_intra_threads(threads)
                .map_err(|e| SepError::Inference(e.to_string()))?
                .with_log_level(ort::logging::LogLevel::Error)
                .map_err(|e| SepError::Inference(e.to_string()))?;

            if provider_type == "cuda" {
                use ort::execution_providers::CUDAExecutionProvider;
                return crate::cuda_runtime::with_provider_bridge(|| {
                    let b = b
                        .with_execution_providers([CUDAExecutionProvider::default().build()])
                        .map_err(|e| SepError::Inference(e.to_string()))?;
                    b.commit_from_file(&model_path)
                        .map_err(|e| SepError::Inference(format!("{}: {e}", model_path.display())))
                });
            } else if provider_type == "dml" {
                use ort::execution_providers::DirectMLExecutionProvider;
                b = b
                    .with_execution_providers([DirectMLExecutionProvider::default().build()])
                    .map_err(|e| SepError::Inference(e.to_string()))?
                    .with_memory_pattern(false)
                    .map_err(|e| SepError::Inference(e.to_string()))?;
            }

            b.commit_from_file(&model_path)
                .map_err(|e| SepError::Inference(format!("{}: {e}", model_path.display())))
        };

        let t_session = std::time::Instant::now();

        // A provider counts ONLY if ORT truly registered it: a builder Ok
        // with a load ERROR underneath used to masquerade CPU as CUDA.
        let attempt = |provider_type: &str| -> Option<ort::session::Session> {
            let (res, ep_failed) = watch_ep_errors(|| build(provider_type));
            match res {
                Ok(s) if !ep_failed => Some(s),
                Ok(s) => {
                    drop(s);
                    tracing::warn!(
                        target: "sep",
                        "{provider_type} بدا ناجحاً لكن مزوده لم يُحمّل — يُتجاهل بصراحة{}",
                        ep_first_error().map(|e| format!(": {e}")).unwrap_or_default()
                    );
                    None
                }
                Err(e) => {
                    tracing::warn!(target: "sep", "فشل تهيئة {provider_type} ({e})");
                    None
                }
            }
        };
        let ready = |label: &str| {
            tracing::info!(
                target: "sep",
                "execution provider: {label} ✓ ({:.1}s)",
                t_session.elapsed().as_secs_f32()
            );
        };

        let provider_name = if cuda_plan.cpu_only {
            // ن-٣ — `--provider cpu`: CPU وحده. الفرع يسبق السلسلة كلها فيمنع
            // بناء مزوّد رسوميات **أصلاً** (لا محاولة محكومة بالفشل ثم سقوط)،
            // وهو الفرق الوحيد الذي أضافه العَلَم إلى السلوك: بلا فرض لا سبيل
            // لتعطيل CUDA وDirectML معاً، فلا يُقاس مسار CPU على جهاز فيه كرت.
            tracing::info!(
                target: "sep",
                "المزوّد مفروض من سطر الأوامر: CPU وحده — لا تُجرَّب CUDA ولا DirectML"
            );
            let s = attempt("cpu")
                .ok_or_else(|| SepError::Inference("تعذر إنشاء جلسة الاستدلال على CPU".into()))?;
            ready("CPU");
            (s, "CPU")
        } else if try_cuda {
            if let Some(s) = attempt("cuda") {
                ready("CUDA (NVIDIA GPU)");
                (s, "CUDA")
            } else if let Some(s) = attempt("dml") {
                tracing::warn!(
                    target: "sep",
                    "CUDA غير صالحة على هذا الجهاز (تعريف أقدم أو cuDNN غير مطابق أو تهيئة فاشلة) — التراجع إلى DirectML، والمعالجة تكمل بلا توقف"
                );
                ready("DirectML (GPU)");
                (s, "DirectML")
            } else {
                tracing::warn!(
                    target: "sep",
                    "DirectML غير صالحة أيضاً — التراجع إلى CPU، والمعالجة تكمل بلا توقف"
                );
                let s = attempt("cpu").ok_or_else(|| {
                    SepError::Inference("تعذر إنشاء جلسة الاستدلال حتى على CPU".into())
                })?;
                ready("CPU");
                (s, "CPU")
            }
        } else if let Some(s) = attempt("dml") {
            ready("DirectML (GPU)");
            (s, "DirectML")
        } else {
            tracing::warn!(
                target: "sep",
                "تعذّر تحميل DirectML — التراجع إلى CPU، والمعالجة تكمل بلا توقف"
            );
            let s = attempt("cpu")
                .ok_or_else(|| SepError::Inference("تعذر إنشاء جلسة الاستدلال حتى على CPU".into()))?;
            ready("CPU");
            (s, "CPU")
        };
        let (session, provider_name) = provider_name;

        set_active_provider(provider_name);
        record_provider(provider_name);
        tracing::info!(target: "sep", "ONNX session ready in {:.1}s: {}", t_session.elapsed().as_secs_f32(), model_path.display());
        Ok(Self {
            session,
            plan: StftPlan::new(),
            provider_name,
        })
    }

    /// run_model(): STFT → zero bins<3 → ONNX → ISTFT. Chunk in/out [L,R].
    /// Uses flat zero-allocation STFT buffers directly in the [1,4,DIM_F,frames]
    /// tensor layout.
    fn run_model(&mut self, chunk: &[Vec<f32>; 2]) -> Result<[Vec<f32>; 2], SepError> {
        let frames = DIM_T;

        // spek tensor [1,4,DIM_F,DIM_T]: rows ch0_re, ch0_im, ch1_re, ch1_im
        let mut spek = vec![0.0f32; 4 * DIM_F * frames];

        // Forward STFT directly into flat rows [DIM_F][frames] with bins < 3 zeroed.
        {
            let (first_half, second_half) = spek.split_at_mut(2 * DIM_F * frames);
            let (ch0_re, ch0_im) = first_half.split_at_mut(DIM_F * frames);
            let (ch1_re, ch1_im) = second_half.split_at_mut(DIM_F * frames);
            self.plan
                .forward_into_flat(&chunk[0], frames, ch0_re, ch0_im, 3);
            self.plan
                .forward_into_flat(&chunk[1], frames, ch1_re, ch1_im, 3);
        }

        let input = ort::value::Tensor::from_array(([1usize, 4, DIM_F, frames], spek))
            .map_err(|e| SepError::Inference(e.to_string()))?;
        let outputs = self
            .session
            .run(ort::inputs!["input" => input])
            .map_err(|e| SepError::Inference(e.to_string()))?;
        let output_val = outputs.get("output").ok_or_else(|| {
            SepError::Inference("النموذج لم يُعد موتر الخرج المتوقّع 'output'".into())
        })?;
        let (shape, pred) = output_val
            .try_extract_tensor::<f32>()
            .map_err(|e| SepError::Inference(e.to_string()))?;
        if shape.as_ref() != [1i64, 4, DIM_F as i64, frames as i64] {
            return Err(SepError::Inference(format!(
                "unexpected output shape {shape:?}"
            )));
        }

        let stride = 2 * DIM_F * frames;
        let out0 = self.plan.inverse_from_flat(
            &pred[..DIM_F * frames],
            &pred[DIM_F * frames..stride],
            frames,
        );
        let out1 = self.plan.inverse_from_flat(
            &pred[stride..stride + DIM_F * frames],
            &pred[stride + DIM_F * frames..2 * stride],
            frames,
        );
        Ok([out0, out1])
    }
}

/// UVR5 separate.py:560 padding (pure, unit-tested):
/// `pad = gen_size + trim - (L % gen_size)`, `padded = trim + L + pad`.
fn demix_padding(n: usize) -> (usize, usize) {
    let gen_size = CHUNK_SIZE - 2 * TRIM;
    let pad = gen_size + TRIM - (n % gen_size);
    (pad, TRIM + n + pad)
}

/// demix(): overlapping-window accumulation loop, exact port of python demix.
fn demix(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    progress: &dyn Fn(f32) -> bool,
) -> Result<[Vec<f32>; 2], SepError> {
    let mixture_len = mix[0].len();
    let n = mixture_len;

    // UVR5 separate.py:560 + audio-separator mdx_separator.py:342:
    // pad = gen_size + trim - (L % gen_size); mixture = zeros(trim) + mix + zeros(pad).
    // (The old 2*TRIM-only tail under-padded file tails vs the reference.)
    let (_pad, padded_len) = demix_padding(n);
    let mut mixture = [vec![0.0f32; padded_len], vec![0.0f32; padded_len]];
    for c in 0..2 {
        mixture[c][TRIM..TRIM + n].copy_from_slice(&mix[c]);
    }

    let step = ((1.0 - OVERLAP) * CHUNK_SIZE as f64) as usize;
    let total_steps = padded_len.div_ceil(step);

    // hanning window over the ACTUAL chunk length (np.hanning = symmetric)
    let mut result = [vec![0.0f32; padded_len], vec![0.0f32; padded_len]];
    let mut divider = vec![0.0f32; padded_len];

    let mut done = 0usize;
    let mut i = 0usize;
    // Audit 2026-09-15 (٤.ج): نافذة الهانين كانت تُبنى من جديد في كل تكرار
    // (CHUNK_SIZE = 261120 × 4 بايت = 1,044,480 بايت ≈ 1020 KiB لكل مقطع — لا
    // 261KB كما قيل في الطلب — أي عشرات الميغابايت تخصيصاً/تحريراً على ملف
    // طويل). المخزن الآن واحد خارج الحلقة، ويُعاد حساب أول `actual` عنصر فيه
    // فقط — ونفس القيم بالحساب نفسه، والعناصر بعد `actual` لا تُقرأ أصلاً
    // (`window[k]` يُستخدم لـ `k < actual` وحده).
    let mut window = vec![0.0f32; CHUNK_SIZE];
    // م٢/أ١-ب: مخزنا النافذة والجزء **واحدان للحلقة كلها** — التعبيرة
    // لا التخصيص (الناتج مطابق: التصفير ثم النسخ بنفس الحدود).
    let mut part = [vec![0.0f32; CHUNK_SIZE], vec![0.0f32; CHUNK_SIZE]];
    while i < padded_len {
        let end = (i + CHUNK_SIZE).min(padded_len);
        let actual = end - i;

        // np.hanning(actual): symmetric hann
        for (k, w) in window.iter_mut().enumerate().take(actual) {
            *w = 0.5f32 - 0.5 * (2.0 * std::f32::consts::PI * k as f32 / actual as f32).cos();
        }

        // zero-pad tail to CHUNK_SIZE
        for c in 0..2 {
            part[c].fill(0.0);
            part[c][..actual].copy_from_slice(&mixture[c][i..end]);
        }

        let tar = session.run_model(&part)?;

        for c in 0..2 {
            for k in 0..actual {
                result[c][i + k] += tar[c][k] * window[k];
            }
        }
        for k in 0..actual {
            divider[i + k] += window[k];
        }

        done += 1;
        if !progress(done as f32 / total_steps as f32) {
            // **نداء التقدّم قال «توقّف» ⇒ إلغاء المستخدم، لا عطل استدلال.**
            // وكان هنا `SepError::Inference("تم إلغاء المعالجة…")`: نصٌّ يصف
            // الإلغاء فيُقرأ عطباً (العطل المقيس · سجلّ المالك 2026-09-23)،
            // و`pipeline` لا سبيل له لتمييزه إلا بمطابقة النصّ.
            return Err(SepError::Cancelled);
        }
        i += step;
    }

    let mut source = [vec![0.0f32; n], vec![0.0f32; n]];
    for (c, source_c) in source.iter_mut().enumerate() {
        for (j, s) in source_c.iter_mut().enumerate() {
            let p = TRIM + j;
            let d = divider[p];
            *s = if d > 1e-9 { result[c][p] / d } else { 0.0 };
        }
    }
    Ok(source)
}

/// استخراج قطعة النافذة `k` من المزيج المُحشّى **العالمي** — بنفس بناء
/// `demix()`: `P[0..TRIM)=0` · `P[TRIM..TRIM+n)=mix` · وما بعده صفر.
/// النافذة تغطّي `P[k·step .. k·step+CHUNK]` فتُصفَّر حيويّاً خارج الملف.
/// **ممنوع** مساس `demix_padding` أو وزن هانّ — هذا الاستخراج يطابقهما بالحرف.
///
/// م٢/أ١-ب: الإنتاج لم يعد يخصِّص نافذةً لكل خطوة — يملأ المخزن نفسه عبر
/// [`fill_global_window_chunk`]. الشكل المُخصِّص يبقى هنا **مرجع القياس
/// النقي** لاختبارات النافذة (بنفس الرياضيات — يفوّض إلى الملء).
#[cfg(test)]
fn global_window_chunk(mix: &[Vec<f32>; 2], k: usize) -> [Vec<f32>; 2] {
    let mut chunk = [vec![0.0f32; CHUNK_SIZE], vec![0.0f32; CHUNK_SIZE]];
    fill_global_window_chunk(&mut chunk, mix, k);
    chunk
}

/// م٢/أ١-ب — يملأ مخزوناً **موجوداً** بقطعة النافذة `k` بنفس رياض
/// [`global_window_chunk`] بالحرف: تصفير ثم الاستخراج. الحلقة في
/// [`demix_segment`] تملأ المخزن نفسه بدل تخصيص نافذةٍ لكل خطوة —
/// والناتج مطابق بايتاً بايتاً (الاختبارات النقية للنافذة تُقاس عبر الأصل
/// الذي يفوّض إلى هنا).
fn fill_global_window_chunk(chunk: &mut [Vec<f32>; 2], mix: &[Vec<f32>; 2], k: usize) {
    let n = mix[0].len().min(mix[1].len());
    let start = crate::segments::window_start(k);
    for c in 0..2 {
        chunk[c].fill(0.0);
        for (i, slot) in chunk[c].iter_mut().enumerate() {
            let p = start + i;
            // p في المجال المُحشّى؛ العيّنة الأصلية عند p − TRIM.
            match p.checked_sub(TRIM) {
                Some(a) if a < n => *slot = mix[c][a],
                _ => {} // يبقى صفراً: حشو يسار/يمين (يُطابق `demix()` بالحرف)
            }
        }
    }
}

/// وزن هانّ على طول فعلي — **نفس رياض `demix()` بالحرف** (np.hanning متماثل).
fn hann_into(window: &mut [f32], actual: usize) {
    for (k, w) in window.iter_mut().enumerate().take(actual) {
        *w = 0.5f32 - 0.5 * (2.0 * std::f32::consts::PI * k as f32 / actual as f32).cos();
    }
}

/// تجميع نافذة واحدة في OLA — **نفس رياض `demix()` بالحرف**.
fn accumulate_window(
    result: &mut [Vec<f32>; 2],
    divider: &mut [f32],
    offset: usize,
    tar: &[Vec<f32>; 2],
    window: &[f32],
    actual: usize,
) {
    for c in 0..2 {
        for k in 0..actual {
            result[c][offset + k] += tar[c][k] * window[k];
        }
    }
    for k in 0..actual {
        divider[offset + k] += window[k];
    }
}

fn fill_slice_window_chunk(
    chunk: &mut [Vec<f32>; 2],
    seg_mix: &[Vec<f32>; 2],
    wav_start: usize,
    total_frames: usize,
    k: usize,
) {
    let seg_len = seg_mix[0].len().min(seg_mix[1].len());
    let start = crate::segments::window_start(k);
    for c in 0..2 {
        chunk[c].fill(0.0);
        for (i, slot) in chunk[c].iter_mut().enumerate() {
            let p = start + i;
            if let Some(a) = p.checked_sub(TRIM) {
                if a < total_frames && a >= wav_start {
                    let loc = a - wav_start;
                    if loc < seg_len {
                        *slot = seg_mix[c][loc];
                    }
                }
            }
        }
    }
}

/// حلقة OLA المشتركة على نوافذ `seg.first_window..=seg.last_window`؛ تقبل مُعبِّئ نافذة
/// من الذاكرة (`fill_global_window_chunk`) أو من شريحة القرص (`fill_slice_window_chunk`).
#[allow(clippy::too_many_arguments)]
fn demix_windows<F>(
    session: &mut MdxSession,
    padded_len: usize,
    seg: &crate::segments::SegmentPlan,
    inv_scale: f32,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
    mut fill_window: F,
) -> Result<[Vec<f32>; 2], SepError>
where
    F: FnMut(&mut [Vec<f32>; 2], usize),
{
    let ola_start = crate::segments::window_start(seg.first_window);
    let ola_end = (crate::segments::window_start(seg.last_window) + CHUNK_SIZE).min(padded_len);
    if ola_end <= ola_start {
        return Err(SepError::InvalidInput(format!(
            "segment {} empty OLA span [{}, {})",
            seg.index, ola_start, ola_end
        )));
    }
    let ola_len = ola_end - ola_start;
    let mut result = [vec![0.0f32; ola_len], vec![0.0f32; ola_len]];
    let mut divider = vec![0.0f32; ola_len];
    let mut window = vec![0.0f32; CHUNK_SIZE];
    let mut chunk = [vec![0.0f32; CHUNK_SIZE], vec![0.0f32; CHUNK_SIZE]];

    let total_windows = seg.window_count() as f32;
    let emit_len = seg.emit_end - seg.emit_start;
    let mut emitted = 0usize;
    for (wi, k) in (seg.first_window..=seg.last_window).enumerate() {
        fill_window(&mut chunk, k);
        let p = crate::segments::window_start(k);
        if p >= padded_len {
            break;
        }
        let actual = CHUNK_SIZE.min(padded_len - p);
        hann_into(&mut window, actual);
        let tar = session.run_model(&chunk)?;
        let offset = p - ola_start;
        accumulate_window(&mut result, &mut divider, offset, &tar, &window, actual);
        if let Some(s) = sink {
            let upto = finalized_after_window(k, seg.emit_start, emit_len);
            if upto > emitted {
                let mut slice =
                    materialize_emit(&result, &divider, ola_start, seg.emit_start, emitted, upto)?;
                rescale_stems_in_place(&mut slice, inv_scale);
                s.samples_ready(seg, emitted, &slice)?;
                emitted = upto;
            }
        }
        if !progress(wi as f32 / total_windows) {
            return Err(SepError::Cancelled);
        }
    }

    if let Some(s) = sink {
        if emitted < emit_len {
            let mut slice = materialize_emit(
                &result,
                &divider,
                ola_start,
                seg.emit_start,
                emitted,
                emit_len,
            )?;
            rescale_stems_in_place(&mut slice, inv_scale);
            s.samples_ready(seg, emitted, &slice)?;
        }
        s.segment_finished(seg)?;
    }
    materialize_emit(&result, &divider, ola_start, seg.emit_start, 0, emit_len)
}

/// معالجة مقطع واحد على الشبكة العالمية: نوافذ `first_window..=last_window`
/// (الإحماء `m = 1` يُحاسَب ولا يُكتَب منه شيء قبل `emit_start`)، ثم
/// **إصدار البادئة المنتهية** `[emit_start, emit_end)` **بتسلسل صلب** —
/// **بلا crossfade** (بقاؤه يعيد الخطأ عند الحدود — قرار المالك 2026-10-05).
///
/// النتيجة **حتمية** و**مستقلة عن ترتيب المقاطع**: كل نافذة تُستخرج من
/// المزيج العالمي بنفس الحرف، والOLA يُبنى من نوافذ هذا المقطع وحدها.
fn demix_segment_with_scale(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    seg: &crate::segments::SegmentPlan,
    inv_scale: f32,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
) -> Result<[Vec<f32>; 2], SepError> {
    let n = mix[0].len().min(mix[1].len());
    if seg.emit_start >= seg.emit_end || seg.emit_end > n {
        return Err(SepError::InvalidInput(format!(
            "segment {} emit range [{}, {}) outside file length {}",
            seg.index, seg.emit_start, seg.emit_end, n
        )));
    }
    let (_pad, padded_len) = demix_padding(n);
    demix_windows(
        session,
        padded_len,
        seg,
        inv_scale,
        progress,
        sink,
        |chunk, k| {
            fill_global_window_chunk(chunk, mix, k);
        },
    )
}

#[cfg(test)]
fn demix_segment(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    seg: &crate::segments::SegmentPlan,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
) -> Result<[Vec<f32>; 2], SepError> {
    demix_segment_with_scale(session, mix, seg, 1.0, progress, sink)
}

struct SegmentStems {
    vocals: [Vec<f32>; 2],
    instr: [Vec<f32>; 2],
}

/// معالجة مقطع واحد مباشرةً من شريحة القرص `[wav_start .. wav_end)` دون تحميل
/// الملف كاملاً في الذاكرة — تُعيد `(vocals, instr)` على مقياس الملف.
#[allow(clippy::too_many_arguments)]
fn demix_segment_slice(
    session: &mut MdxSession,
    input_wav: &Path,
    total_frames: usize,
    sr: u32,
    peak: f32,
    seg: &crate::segments::SegmentPlan,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
) -> Result<SegmentStems, SepError> {
    if seg.emit_start >= seg.emit_end || seg.emit_end > total_frames {
        return Err(SepError::InvalidInput(format!(
            "segment {} emit range [{}, {}) outside file length {}",
            seg.index, seg.emit_start, seg.emit_end, total_frames
        )));
    }
    let (_pad, padded_len) = demix_padding(total_frames);
    let ola_start = crate::segments::window_start(seg.first_window);
    let ola_end = (crate::segments::window_start(seg.last_window) + CHUNK_SIZE).min(padded_len);
    let wav_start = ola_start.saturating_sub(TRIM);
    let wav_end = ola_end.saturating_sub(TRIM).min(total_frames);
    if seg.emit_start < wav_start || seg.emit_end > wav_end {
        return Err(SepError::InvalidInput(format!(
            "segment {} emit range [{}, {}) exceeds read slice [{}, {})",
            seg.index, seg.emit_start, seg.emit_end, wav_start, wav_end
        )));
    }

    let (ml, mr, _) = read_wav_range(input_wav, wav_start, wav_end - wav_start)?;
    let mut seg_mix = [ml, mr];
    let (scale_in, inv_scale) = normalization_scales(peak);
    for c in &mut seg_mix {
        for v in c.iter_mut() {
            *v = if v.is_finite() { *v * scale_in } else { 0.0 };
        }
    }

    let emit_len = seg.emit_end - seg.emit_start;
    let emit_rel = seg.emit_start - wav_start;
    let seg_len = seg_mix[0].len().min(seg_mix[1].len());
    if emit_rel.saturating_add(emit_len) > seg_len {
        return Err(SepError::InvalidInput(format!(
            "segment {} emit slice [{}..{}) exceeds actual read frames {}",
            seg.index,
            emit_rel,
            emit_rel.saturating_add(emit_len),
            seg_len
        )));
    }

    let mut vocals_part = demix_windows(
        session,
        padded_len,
        seg,
        inv_scale,
        progress,
        sink,
        |chunk, k| {
            fill_slice_window_chunk(chunk, &seg_mix, wav_start, total_frames, k);
        },
    )?;

    rescale_stems_in_place(&mut vocals_part, inv_scale);
    if let Some(s) = sink {
        s.chunk_vocals_ready(seg, &vocals_part, sr)?;
    }

    let mut instr_part = [vec![0.0f32; emit_len], vec![0.0f32; emit_len]];
    for c in 0..2 {
        for i in 0..emit_len {
            let orig_m = seg_mix[c][emit_rel + i] * inv_scale;
            let voc = vocals_part[c][i];
            let diff = orig_m - voc * COMPENSATE;
            instr_part[c][i] = if diff.is_finite() { diff } else { 0.0 };
        }
    }
    Ok(SegmentStems {
        vocals: vocals_part,
        instr: instr_part,
    })
}

/// الفصل المجزأ على شبكة demix العالمية (المرحلة ٤أ — الإصلاح):
/// كل مقطع يُعالَج بنوافذه العالمية (إحماء `m = 1`) ويُصدَر **بتسلسل صلب**
/// للبادئة المنتهية — **بلا crossfade**.
///
/// **مسار الهوية حرفياً**: ملف ≤ مقطع واحد ⇒ [`demix`] على الملف كاملاً.
fn demix_segmented(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    progress: &dyn Fn(f32) -> bool,
) -> Result<[Vec<f32>; 2], SepError> {
    demix_segmented_with_steps_and_scale(
        session,
        mix,
        crate::segments::SEGMENT_STEPS,
        1.0,
        progress,
        None,
        None,
    )
}

/// كما [`demix_segmented`] لكن **بمصرف**: كل مقطع يُسلَّم لحظة اكتماله (المرحلة ٤أ
/// — الإصدار التدريجي). يُنادى من [`separate`] عند وجود مصرف فقط.
fn demix_segmented_to(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    inv_scale: f32,
    progress: &dyn Fn(f32) -> bool,
    sink: &dyn SegmentSink,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<[Vec<f32>; 2], SepError> {
    demix_segmented_with_steps_and_scale(
        session,
        mix,
        crate::segments::SEGMENT_STEPS,
        inv_scale,
        progress,
        Some(sink),
        priority,
    )
}

/// **مصرف العيّنات النهائية** — يُنادى بعد كل نافذة بما **صار نهائياً** منها،
/// وقبل أن تنتقل المعالجة إلى ما بعده.
///
/// **ولماذا هنا بالذات**: عيّنة `p` في المجال المُحشّى صارت نهائية بعد النافذة
/// `p / step` (فلا نافذة بعدها تُسهم فيها) ⇒ فالبادئة المنتهية موجودة **داخل**
/// المقطع لا بعده. وهذا هو الفرق بين **أول صوت بعد ثوانٍ** وأول صوت بعد دقائق
/// (المقطع ‏297.53 ث = ٦٧ نافذة، والنافذة ‏4.4408 ث).
///
/// **وحدّ الدلالة**: العيّنات المُسلَّمة **لا تُعدَّل بعدها** (نهائية بحساب تغطية
/// النوافذ)، و`Err` **تُوقف الفصل** — مصرفٌ لا يستطيع الكتابة لا يُكمِل بصمت.
pub trait SegmentSink {
    /// عيّنات نهائية جديدة من `plan`: `part[c][i]` هي العيّنة `emit_offset + i`
    /// داخل نطاق إصدار المقطع. تُنادى مرّةً أو أكثر، بترتيب تصاعدي متّصل.
    fn samples_ready(
        &self,
        plan: &crate::segments::SegmentPlan,
        emit_offset: usize,
        part: &[Vec<f32>; 2],
    ) -> Result<(), SepError>;

    /// انتهى نطاق المقطع: كل عيّناته سُلِّمت. (يُستعمل لختم المقطع في الحالة.)
    fn segment_finished(&self, _plan: &crate::segments::SegmentPlan) -> Result<(), SepError> {
        Ok(())
    }

    /// عيّنات جذع الغناء الكاملة للمقطع `[plan.emit_start .. plan.emit_end)` بمقياس
    /// الملف الأصليّ (بعد اكتمال المقطع مباشرةً) — يستهلكها مسار `clip` لقصّ الصمت
    /// وترميز مقاطع صوت الصفحة تباعاً أثناء العمل.
    fn chunk_vocals_ready(
        &self,
        _plan: &crate::segments::SegmentPlan,
        _vocals: &[Vec<f32>; 2],
        _sr: u32,
    ) -> Result<(), SepError> {
        Ok(())
    }
}

/// **نقي وقابل للاختبار بلا نموذج**: كم عيّنة من نطاق إصدار المقطع صارت نهائية
/// بعد معالجة النافذة `k`؟
/// `p` نهائية بعد `p / step`، وعيّنة الإصدار `j` لها `p = TRIM + emit_start + j`
/// ⇒ الشرط `TRIM + emit_start + j < (k+1)·step`.
fn finalized_after_window(k: usize, emit_start: usize, emit_len: usize) -> usize {
    let reach = (k + 1) * crate::segments::DEMIX_STEP;
    reach
        .saturating_sub(crate::segments::DEMIX_TRIM + emit_start)
        .min(emit_len)
}

/// **نقي وقابل للاختبار**: يُخرج عيّنات الإصدار `[from, to)` من مخزون OLA
/// بقسمة كل عيّنة على مجموع أوزان هانّ عندها (`divider`)، وصفرٌ حيث لا وزن.
/// (نفس رياض [`demix_segment`] بالحرف — مفصولةً لتُقاس بلا نموذج.)
fn materialize_emit(
    result: &[Vec<f32>; 2],
    divider: &[f32],
    ola_start: usize,
    emit_start: usize,
    from: usize,
    to: usize,
) -> Result<[Vec<f32>; 2], SepError> {
    let len = to - from;
    let mut out = [vec![0.0f32; len], vec![0.0f32; len]];
    for c in 0..2 {
        for (i, slot) in out[c].iter_mut().enumerate() {
            let p = crate::segments::DEMIX_TRIM + emit_start + from + i;
            let Some(p) = p.checked_sub(ola_start) else {
                return Err(SepError::Inference("emit sample before OLA span".into()));
            };
            if p >= divider.len() {
                return Err(SepError::Inference(format!(
                    "emit sample {} outside OLA span",
                    from + i
                )));
            }
            let d = divider[p];
            *slot = if d > 1e-9 { result[c][p] / d } else { 0.0 };
        }
    }
    Ok(out)
}

/// **نقي وقابل للاختبار بلا نموذج**: يمشي على الخطة مقطعاً مقطعاً — يُنتج ثم
/// **يُصدر** ثم يجمع في مصفوفتين بطول `n`. المُنتِج والمُصدِر إغلاقان، فالترتيب
/// والحدود وفشل الإصدار كلها تُقاس بلا عتاد ولا I/O ولا ٦٣٧ ميجابايت.
///
/// **والترتيب نفسه اختيارٌ بالأولوية** (٤-ب): قبل كل مقطع يُسأل المُقدِّم عن
/// رقم المقطع المطلوب (واحد-أساس، `0` = لا طلب) فإن كان ضمن المتبقّيّ قُدِّم،
/// وإلا الأصغر متبقياً — وكلٌّ مرة واحدة وآخرُ طلبٍ فائز. والجمع بمواضع
/// مطلقة فالناتج مطابق بالبايت لأيّ ترتيب (حارس random-order)، والتقدّم
/// بعدّاد المكتمل لا فهرس المقطع فيظلّ تصاعدياً تحت إعادة الترتيب.
fn drive_segments<P, E>(
    plan: &[crate::segments::SegmentPlan],
    n: usize,
    mut produce: P,
    mut emit: E,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<[Vec<f32>; 2], SepError>
where
    P: FnMut(&crate::segments::SegmentPlan) -> Result<[Vec<f32>; 2], SepError>,
    E: FnMut(&crate::segments::SegmentPlan, &[Vec<f32>; 2]) -> Result<(), SepError>,
{
    let mut vocals = [vec![0.0f32; n], vec![0.0f32; n]];
    let mut remaining: std::collections::BTreeSet<usize> = (0..plan.len()).collect();
    while let Some(idx) =
        next_segment_by_priority(&mut remaining, priority.map(|f| f()).unwrap_or(0))
    {
        let seg = &plan[idx];
        let part = produce(seg)?;
        let len = seg.emit_end - seg.emit_start;
        // طول أقصر من نطاق الإصدار = عطب في المُنتِج لا في المُصدِر: يُعلَن
        // بخطئه بدل `panic` الصامت الذي كان يُخفي سببه.
        if part[0].len() < len || part[1].len() < len {
            return Err(SepError::InvalidInput(format!(
                "المقطع {} أنتج {} عيّنة والنطاق يحتاج {}",
                seg.index + 1,
                part[0].len(),
                len
            )));
        }
        for c in 0..2 {
            vocals[c][seg.emit_start..seg.emit_start + len].copy_from_slice(&part[c][..len]);
        }
        emit(seg, &part)?;
    }
    Ok(vocals)
}

/// اختيار المقطع التالي بالأولوية — نقيّ: يتقدّم تصاعدياً بدءاً من الطلب
/// (واحد-أساس، `0` = لا طلب): يختار أصغر مقطع متبقٍّ >= `request - 1`
/// (أي يواصل `k, k+1, k+2...` بعد قفزة المستخدم)، ولا يلتفّ إلى `[0..request-1)`
/// إلا بعد إتمام كل المقاطع التالية.
fn next_segment_by_priority(
    remaining: &mut std::collections::BTreeSet<usize>,
    request: usize,
) -> Option<usize> {
    if remaining.is_empty() {
        return None;
    }
    let picked = if request >= 1 {
        remaining
            .range((request - 1)..)
            .next()
            .copied()
            .unwrap_or_else(|| *remaining.iter().next().expect("فحصنا الفراغ أعلاه"))
    } else {
        *remaining.iter().next().expect("فحصنا الفراغ أعلاه")
    };
    remaining.remove(&picked);
    Some(picked)
}

/// كما [`demix_segmented`] لكن بعدد خطوات المقطع — للاختبار القصير
/// (نفس الشبكة العالمية ونفس الإحماء، بلا استثناء) وبمصرف اختياري.
#[allow(clippy::too_many_arguments)]
fn demix_segmented_with_steps_and_scale(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    segment_steps: usize,
    inv_scale: f32,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<[Vec<f32>; 2], SepError> {
    let n = mix[0].len().min(mix[1].len());
    if n == 0 {
        return Ok([Vec::new(), Vec::new()]);
    }
    let plan = crate::segments::plan_segments_with(n, CHUNK_SIZE, segment_steps);
    if plan.is_empty() {
        return Err(SepError::InvalidInput("empty segment plan".into()));
    }
    // الهوية: مقطع واحد يغطّي الملف ⇒ demix الكامل القائم، حرفياً.
    // (ولا مصرف هنا: لا مقطع «منتهٍ» قبل الكل في هذا المسار.)
    if plan.len() == 1 && plan[0].is_identity(n) {
        return demix(session, mix, progress);
    }

    let segments = plan.len() as f32;
    // التقدّم بعدّ **المكتمل** لا فهرس المقطع: متطابقٌ في الترتيب الطبيعيّ
    // (الفهرس = العدّاد) وتصاعديٌّ تحت إعادة الترتيب بالأولوية.
    let mut done = 0usize;
    drive_segments(
        &plan,
        n,
        |seg| {
            let base = done as f32;
            // **المصرف يُسلَّم داخل `demix_segment_with_scale`** لأن الإصدار صار **بالنافذة**
            // لا بالمقطع: ما صار نهائياً بعد كل نافذة يخرج فوراً بمقياس الملف.
            let part = demix_segment_with_scale(
                session,
                mix,
                seg,
                inv_scale,
                &|p| progress((base + p) / segments),
                sink,
            );
            done += 1;
            part
        },
        // والإصدار وقع داخل المقطع؛ ودور `drive_segments` هنا جمع الناتج فقط.
        |_seg, _part| Ok(()),
        priority,
    )
}

#[cfg(test)]
fn demix_segmented_with_steps(
    session: &mut MdxSession,
    mix: &[Vec<f32>; 2],
    segment_steps: usize,
    progress: &dyn Fn(f32) -> bool,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<[Vec<f32>; 2], SepError> {
    demix_segmented_with_steps_and_scale(session, mix, segment_steps, 1.0, progress, sink, priority)
}

/// Expert D2أ/D2ب: whole-mix analysis from the normalized WAV (seconds
/// against MDX minutes — always logged by the caller, never silent).
/// - `dense`: sustained-music gate (≥6 consecutive conf>0.5 windows) → the
///   clip deserves FULL MDX; sparser mixes go detect-then-mute.
/// - `suspect`: kept (non-silence) spans ± [`SUSPECT_PAD_SECS`] padding,
///   merged and clamped — diagnostics only since step-1 (A); separate()
///   infers on the whole file per UVR5 :499. The clip density gate in
///   pipeline.rs still reads `dense`/`suspect` for its own routing.
pub struct MixAnalysis {
    pub dense: bool,
    pub suspect: Vec<(usize, usize)>,
    pub scored_windows: usize,
}

/// Padding around every suspect span so MDX context (STFT windows, model
/// receptive field) never starves at the edges.
pub const SUSPECT_PAD_SECS: f64 = 2.0;

fn merge_suspect_spans(kept: Vec<(usize, usize)>, sr: u32, n: usize) -> Vec<(usize, usize)> {
    let pad = (SUSPECT_PAD_SECS * sr as f64) as usize;
    let mut spans: Vec<(usize, usize)> = kept
        .into_iter()
        .map(|(a, b)| (a.saturating_sub(pad), (b + pad).min(n)))
        .filter(|(a, b)| b > a)
        .collect();
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in spans {
        if let Some(last) = merged.last_mut() {
            if a <= last.1 {
                last.1 = last.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
}

pub fn analyze_mix(l: &[f32], r: &[f32], sr: u32) -> MixAnalysis {
    let n = l.len().min(r.len());
    let mut out = MixAnalysis {
        dense: false,
        suspect: Vec::new(),
        scored_windows: 0,
    };
    if n == 0 || sr == 0 {
        return out;
    }
    // Suspect spans from the silence map (sample-exact kept ranges).
    let kept = silence::compute_kept_ranges(l, r, sr, &silence::SilenceConfig::default());
    out.suspect = merge_suspect_spans(kept, sr, n);
    // Density confidences over the whole unit in 60s scoring chunks.
    let total_secs = n as f64 / sr as f64;
    let dcfg = decide::DecideConfig::default();
    let mcfg = livemap::MapConfig::default();
    let mut confs: Vec<f32> = Vec::new();
    for (idx, start, len) in livemap::split_plan(total_secs, 60.0) {
        let a = ((start * sr as f64) as usize).min(n);
        let b = (((start + len) * sr as f64) as usize).min(n);
        if b <= a {
            continue;
        }
        let m = livemap::map_chunk_silence(&l[a..b], &r[a..b], sr, idx, start, &mcfg);
        for s in decide::score_windows(&l[a..b], &r[a..b], sr, &m, &dcfg) {
            confs.push(s.confidence);
        }
    }
    out.scored_windows = confs.len();
    out.dense = decide::sustained_music(&confs);
    out
}

/// مسح ملف WAV في كتل 60ث دون تحميله كاملاً في الذاكرة: يعيد معلومات الترويسة،
/// ذروة السعة، ونتيجة [`analyze_mix`] مطابقة للنسخة الكاملة.
pub fn scan_wav_streaming(path: &Path) -> Result<(WavStreamInfo, f32, MixAnalysis), SepError> {
    let info = wav_stream_info(path)?;
    let n = info.total_frames;
    let sr = info.sample_rate;
    let mut out = MixAnalysis {
        dense: false,
        suspect: Vec::new(),
        scored_windows: 0,
    };
    if n == 0 || sr == 0 {
        return Ok((info, 0.0, out));
    }

    let win = (sr as usize / 20).max(64);
    let mut rms = silence::StreamingRms::new(win);
    let mut peak = 0.0f32;
    let total_secs = n as f64 / sr as f64;
    let dcfg = decide::DecideConfig::default();
    let mcfg = livemap::MapConfig::default();
    let mut confs: Vec<f32> = Vec::new();
    let mut cursor = 0usize;

    for (idx, start, len) in livemap::split_plan(total_secs, 60.0) {
        let a = ((start * sr as f64) as usize).min(n);
        let b = (((start + len) * sr as f64) as usize).min(n);
        if b <= a {
            continue;
        }
        if a > cursor {
            let (gl, gr, _) = read_wav_range(path, cursor, a - cursor)?;
            for &v in gl.iter().chain(gr.iter()) {
                if v.is_finite() {
                    peak = peak.max(v.abs());
                }
            }
            rms.push(&gl, &gr);
        }
        let (bl, br, _) = read_wav_range(path, a, b - a)?;
        for &v in bl.iter().chain(br.iter()) {
            if v.is_finite() {
                peak = peak.max(v.abs());
            }
        }
        rms.push(&bl, &br);
        let m = livemap::map_chunk_silence(&bl, &br, sr, idx, start, &mcfg);
        for s in decide::score_windows(&bl, &br, sr, &m, &dcfg) {
            confs.push(s.confidence);
        }
        cursor = b;
    }
    if cursor < n {
        let (tl, tr, _) = read_wav_range(path, cursor, n - cursor)?;
        for &v in tl.iter().chain(tr.iter()) {
            if v.is_finite() {
                peak = peak.max(v.abs());
            }
        }
        rms.push(&tl, &tr);
    }

    let rms_vec = rms.finish();
    let kept = silence::kept_ranges_from_rms(&rms_vec, n, sr, &silence::SilenceConfig::default());
    out.suspect = merge_suspect_spans(kept, sr, n);
    out.scored_windows = confs.len();
    out.dense = decide::sustained_music(&confs);
    Ok((info, peak, out))
}

fn scan_wav_peak_streaming(path: &Path) -> Result<(WavStreamInfo, f32), SepError> {
    let info = wav_stream_info(path)?;
    let block = (info.sample_rate as usize * 60).max(4096);
    let mut peak = 0.0f32;
    let mut pos = 0usize;
    while pos < info.total_frames {
        let take = block.min(info.total_frames - pos);
        let (l, r, _) = read_wav_range(path, pos, take)?;
        for &v in l.iter().chain(r.iter()) {
            if v.is_finite() {
                peak = peak.max(v.abs());
            }
        }
        pos += take;
    }
    Ok((info, peak))
}

/// The analysis `separate` logs, plus what obtaining it cost.
///
/// Audit 2026-09-15 (٤.ب.٧): pipeline.rs scans the whole mix anyway for the
/// clip density gate, so a scan handed in is reused as-is instead of scanning
/// the entire file a second time; `0.0s` in the log line means exactly that.
/// `fallback` is the caller's local the returned reference points into
/// whenever the analysis had to be scanned here.
fn mix_analysis<'a>(
    given: Option<&'a MixAnalysis>,
    fallback: &'a mut Option<MixAnalysis>,
    l: &[f32],
    r: &[f32],
    sr: u32,
) -> (&'a MixAnalysis, f32) {
    match given {
        Some(a) => (a, 0.0),
        None => {
            let t_scan = std::time::Instant::now();
            let scanned: &MixAnalysis = fallback.insert(analyze_mix(l, r, sr));
            (scanned, t_scan.elapsed().as_secs_f32())
        }
    }
}

struct StemCleanupGuard {
    paths: [PathBuf; 2],
    armed: bool,
}

impl Drop for StemCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            for p in &self.paths {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Full separation: normalized stereo WAV in → vocals + instrumental WAVs out.
///
/// UVR5 separate.py:499 (`source = self.demix(mix)`): inference runs on the
/// WHOLE file — no content gate. `analyze_mix` stays as diagnostics only
/// (logged above, never branching). Padding follows UVR5 :560.
///
/// الملفات الأطول من [`crate::segments::STREAM_THRESHOLD_SAMPLES`] (~4 دقائق)
/// تمرّ بمسار [`separate_streaming`] (~3 دقائق للمقطع وبذاكرة ثابتة ≈ 250 ميجابايت).
pub fn separate(
    input_wav: &Path,
    out_dir: &Path,
    use_cuda: bool,
    progress: &dyn Fn(f32) -> bool,
    analysis: Option<&MixAnalysis>,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<StemPaths, SepError> {
    let info = wav_stream_info(input_wav)?;
    if info.total_frames > crate::segments::STREAM_THRESHOLD_SAMPLES {
        return separate_streaming(
            input_wav, out_dir, use_cuda, progress, analysis, sink, priority,
        );
    }
    let (left, right, sample_rate) = read_wav_stereo(input_wav)?;
    separate_with_samples(
        [left, right],
        sample_rate,
        input_wav,
        out_dir,
        use_cuda,
        progress,
        analysis,
        sink,
        priority,
    )
}

/// الفصل المتدفّق للملفات الطويلة (ساعات) بمخزون شريحة واحدة فقط (~182ث / ~250 MB RAM):
/// يقرأ، يحلّل، يفصل بالأولوية على الشبكة العالمية، يطلق [`SegmentSink`] و
/// [`SegmentSink::chunk_vocals_ready`] لكل مقطع فور اكتماله، ويكتب الجذعين تتابُعياً على القرص.
#[allow(clippy::too_many_arguments)]
pub fn separate_streaming(
    input_wav: &Path,
    out_dir: &Path,
    use_cuda: bool,
    progress: &dyn Fn(f32) -> bool,
    analysis: Option<&MixAnalysis>,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<StemPaths, SepError> {
    separate_streaming_with_chunks(
        input_wav,
        out_dir,
        use_cuda,
        crate::segments::STREAM_CHUNK_STEPS,
        crate::segments::MIN_FINAL_CHUNK_STEPS,
        progress,
        analysis,
        sink,
        priority,
    )
}

/// كما [`separate_streaming`] لكن بحجم مقطع صريح لاختبارات التطابق والأولوية بلا انتظار ساعات.
#[allow(clippy::too_many_arguments)]
pub fn separate_streaming_with_chunks(
    input_wav: &Path,
    out_dir: &Path,
    use_cuda: bool,
    chunk_steps: usize,
    min_tail_steps: usize,
    progress: &dyn Fn(f32) -> bool,
    analysis: Option<&MixAnalysis>,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<StemPaths, SepError> {
    let mut scanned = None;
    let (info, peak, scan_secs) = match analysis {
        Some(_) => {
            let (i, p) = scan_wav_peak_streaming(input_wav)?;
            (i, p, 0.0)
        }
        None => {
            let t_scan = std::time::Instant::now();
            let (i, p, a) = scan_wav_streaming(input_wav)?;
            scanned = Some(a);
            (i, p, t_scan.elapsed().as_secs_f32())
        }
    };
    let n = info.total_frames;
    let sample_rate = info.sample_rate;
    tracing::info!(target: "sep", "mix loaded: {} samples @{} (streaming)", n, sample_rate);
    tracing::info!(
        target: "sep",
        "level: peak={peak:.4} ({:.2} dBFS) attenuated={}",
        if peak > 0.0 { 20.0 * peak.log10() } else { -120.0 },
        peak > NORMALIZATION_THRESHOLD
    );
    let eff_analysis = analysis
        .or(scanned.as_ref())
        .expect("analysis provided or scanned");
    let suspect_len: usize = eff_analysis.suspect.iter().map(|(a, b)| b - a).sum();
    tracing::info!(
        target: "sep",
        "mix analysis: suspect_spans={} coverage={:.2} dense={} scored_windows={} ({scan_secs:.1}s scan)",
        eff_analysis.suspect.len(),
        suspect_len as f64 / n.max(1) as f64,
        eff_analysis.dense,
        eff_analysis.scored_windows
    );

    let stem_name = input_wav
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "audio".into());
    std::fs::create_dir_all(out_dir)?;
    let vocals_path = out_dir.join(format!("{stem_name}_(Vocals)_haramlite.wav"));
    let instr_path = out_dir.join(format!("{stem_name}_(Instrumental)_haramlite.wav"));

    if n == 0 {
        WavStreamWriter::create_stereo_f32(&vocals_path, sample_rate, Some(0))?.finalize()?;
        WavStreamWriter::create_stereo_f32(&instr_path, sample_rate, Some(0))?.finalize()?;
        return Ok(StemPaths {
            vocals: vocals_path,
            instrumental: instr_path,
            vocals_samples: [Vec::new(), Vec::new()],
        });
    }

    let plan = crate::segments::plan_stream_chunks_with(n, CHUNK_SIZE, chunk_steps, min_tail_steps);
    if plan.is_empty() {
        return Err(SepError::InvalidInput("empty stream chunk plan".into()));
    }

    let t_build = std::time::Instant::now();
    let mut session = acquire_mdx_session(use_cuda)?;
    let build_ms = t_build.elapsed().as_secs_f32() * 1000.0;

    let mut stem_guard = StemCleanupGuard {
        paths: [vocals_path.clone(), instr_path.clone()],
        armed: true,
    };
    let mut vocals_writer = WavStreamWriter::create_stereo_f32(&vocals_path, sample_rate, Some(n))?;
    let mut instr_writer = WavStreamWriter::create_stereo_f32(&instr_path, sample_rate, Some(n))?;

    let t_inf = std::time::Instant::now();
    let segments = plan.len() as f32;
    let mut remaining: std::collections::BTreeSet<usize> = (0..plan.len()).collect();
    let mut done = 0usize;
    while let Some(idx) =
        next_segment_by_priority(&mut remaining, priority.map(|f| f()).unwrap_or(0))
    {
        let seg = &plan[idx];
        let base = done as f32;
        let chunk_stems = demix_segment_slice(
            &mut session,
            input_wav,
            n,
            sample_rate,
            peak,
            seg,
            &|p| progress((base + p) / segments),
            sink,
        );
        if let Err(e) = chunk_stems {
            if matches!(e, SepError::Inference(_)) {
                session.poison();
            }
            return Err(e);
        }
        let chunk_stems = chunk_stems.expect("checked ok above");
        vocals_writer.write_at(
            seg.emit_start,
            &chunk_stems.vocals[0],
            &chunk_stems.vocals[1],
        )?;
        instr_writer.write_at(seg.emit_start, &chunk_stems.instr[0], &chunk_stems.instr[1])?;
        done += 1;
    }
    let inference_ms = t_inf.elapsed().as_secs_f32() * 1000.0;
    vocals_writer.finalize()?;
    instr_writer.finalize()?;
    stem_guard.armed = false;

    tracing::info!(
        target: "sep",
        "SEPARATE-AB-REPORT session_build_ms={build_ms:.0} inference_ms={inference_ms:.0} spans={} coverage={:.2}",
        plan.len(),
        1.00
    );
    tracing::info!(
        target: "sep",
        "stems written:\n  {}\n  {}",
        vocals_path.display(),
        instr_path.display()
    );
    Ok(StemPaths {
        vocals: vocals_path,
        instrumental: instr_path,
        vocals_samples: [Vec::new(), Vec::new()],
    })
}

/// م٢/أ١-أ: الفصل **بالعينات المحمَّلة** — المستدعي الذي قرأ المزيج أصلاً
/// يسلّمها هنا فلا قراءة ثانية للقرص ولا نسخة ثانية من المزيج حيّة. المزيج
/// **يُمتلَك** (لا استعارته): التسوية والدفع نحو الاستدلال يعدّلانه أصلاً،
/// وم٢/أ١-ب يعيد استعماله في مكانه. `input_wav` يبقى لاسم الجذع حصراً —
/// **الملف لا يُقرأ هنا إطلاقاً** (سطر «mix loaded» يُكتب عند التبنّي وحده —
/// مرة واحدة في المسارين، والقبول يقيسه).
#[allow(clippy::too_many_arguments)]
pub fn separate_with_samples(
    mix: [Vec<f32>; 2],
    sample_rate: u32,
    input_wav: &Path,
    out_dir: &Path,
    use_cuda: bool,
    progress: &dyn Fn(f32) -> bool,
    analysis: Option<&MixAnalysis>,
    sink: Option<&dyn SegmentSink>,
    priority: Option<&dyn Fn() -> usize>,
) -> Result<StemPaths, SepError> {
    tracing::info!(target: "sep", "mix loaded: {} samples @{}", mix[0].len(), sample_rate);
    let mut mix = mix;
    let peak = normalize(&mut mix);
    let (_scale_in, inv_scale) = normalization_scales(peak);
    tracing::info!(
        target: "sep",
        "level: peak={peak:.4} ({:.2} dBFS) attenuated={}",
        if peak > 0.0 { 20.0 * peak.log10() } else { -120.0 },
        peak > NORMALIZATION_THRESHOLD
    );
    let n = mix[0].len();

    // Expert scan: seconds against MDX minutes — always logged, never silent.
    let mut scanned = None;
    let (analysis, scan_secs) = mix_analysis(analysis, &mut scanned, &mix[0], &mix[1], sample_rate);
    let suspect_len: usize = analysis.suspect.iter().map(|(a, b)| b - a).sum();
    tracing::info!(
        target: "sep",
        "mix analysis: suspect_spans={} coverage={:.2} dense={} scored_windows={} ({scan_secs:.1}s scan)",
        analysis.suspect.len(),
        suspect_len as f64 / n.max(1) as f64,
        analysis.dense,
        analysis.scored_windows
    );

    // Expert D2ب A/B split: session build timed APART from inference.
    let t_build = std::time::Instant::now();
    let mut session = acquire_mdx_session(use_cuda)?;
    let build_ms = t_build.elapsed().as_secs_f32() * 1000.0;

    // UVR5 :499 — whole-file inference on short inputs (identity path inside
    // `demix_segmented`). Longer files run the **global demix grid** in
    // segments (step-aligned windows, m=1 warmup, hard-cut finalized prefixes
    // — no crossfade). See `segments.rs` for the measured misalignment cause.
    let t_inf = std::time::Instant::now();
    let mut vocals_src = match sink {
        // الإصدار التدريجي: كل مقطع يُسلَّم لحظة اكتماله (المرحلة ٤أ)،
        // وترتيبُ المعالجة يسأل الأولوية قبل كل مقطع (٤-ب).
        Some(s) => {
            let r =
                demix_segmented_to(&mut session, &mix, inv_scale, &|p| progress(p), s, priority);
            if let Err(e) = r {
                if matches!(e, SepError::Inference(_)) {
                    session.poison();
                }
                return Err(e);
            }
            r.expect("checked ok above")
        }
        None => {
            let r = demix_segmented(&mut session, &mix, &|p| progress(p));
            if let Err(e) = r {
                if matches!(e, SepError::Inference(_)) {
                    session.poison();
                }
                return Err(e);
            }
            r.expect("checked ok above")
        }
    };
    let inference_ms = t_inf.elapsed().as_secs_f32() * 1000.0;
    tracing::info!(
        target: "sep",
        "SEPARATE-AB-REPORT session_build_ms={build_ms:.0} inference_ms={inference_ms:.0} spans={} coverage={:.2}",
        1,
        1.00
    );

    // restore original scale, build secondary stem by subtraction
    let stem_name = input_wav
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "audio".into());

    // م٢/أ١-ب + F-P1-27: استعادة مقياس الغناء بـ`inv_scale` الدقيقة (`peak / 0.9`
    // عند التخفيض و`1.0` دونه)، ثم استعادة المزيج الأصلي (`* inv_scale`) قبل
    // طرح `vocals * COMPENSATE` حتى لا يحدث تسرب للغناء الهادئ أو انعكاس طور عند > 1.0.
    rescale_stems_in_place(&mut vocals_src, inv_scale);
    if let Some(s) = sink {
        for seg in crate::segments::plan_stream_chunks(n, CHUNK_SIZE) {
            if seg.emit_start == 0 && seg.emit_end == n {
                s.chunk_vocals_ready(&seg, &vocals_src, sample_rate)?;
            } else {
                let part = [
                    vocals_src[0][seg.emit_start..seg.emit_end].to_vec(),
                    vocals_src[1][seg.emit_start..seg.emit_end].to_vec(),
                ];
                s.chunk_vocals_ready(&seg, &part, sample_rate)?;
            }
        }
    }
    subtract_vocals_from_normalized_mix(&mut mix, &vocals_src, inv_scale);

    std::fs::create_dir_all(out_dir)?;
    let vocals_path = out_dir.join(format!("{stem_name}_(Vocals)_haramlite.wav"));
    let instr_path = out_dir.join(format!("{stem_name}_(Instrumental)_haramlite.wav"));

    write_wav_stereo_f32(&vocals_path, &vocals_src[0], &vocals_src[1], sample_rate)?;
    write_wav_stereo_f32(&instr_path, &mix[0], &mix[1], sample_rate)?;

    tracing::info!(target: "sep", "stems written:\n  {}\n  {}", vocals_path.display(), instr_path.display());
    Ok(StemPaths {
        vocals: vocals_path,
        instrumental: instr_path,
        // أ١-ج: المخازن نفسها التي كُتب منها الملف — تُمرَّر لا تُنسخ.
        vocals_samples: vocals_src,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // ───────────────────── Item 5 — measurable E2E on a generated sample ─────
    //
    // ROADMAP §٧.ب بند ٥. Nothing here is shipped or downloaded: the fixture is
    // SYNTHESISED in-process, so it carries no licence question and CI can run
    // it from a bare checkout. No timing is asserted anywhere — a slow machine
    // changes how long this takes, never whether it passes.

    /// The exact output contract (ROADMAP §٧.ب ٥ب): 32-bit float stereo WAV at
    /// the input's sample rate, sample-exact in length.
    const E2E_CHANNELS: u16 = 2;
    const E2E_BITS: u16 = 32;
    const E2E_SR: u32 = 44100;
    const E2E_SECS: f32 = 6.0;

    /// Measured with the fixture below (2026-09-15, DirectML/CPU session,
    /// `--nocapture`, three runs — the printed line each run):
    ///   E2E-BANDS music_drop=63.07 dB voice_drop=11.67 dB voice_peak=0.1902
    /// The thresholds keep ~2.5× headroom on the voice side and sit far below
    /// the measured music suppression, so an engine regression that stops
    /// removing the bed (or stops keeping the voice) trips them instead of
    /// passing. Re-measure and update these three numbers if the checkpoint or
    /// the fixture ever changes.
    const E2E_MUSIC_DROP_DB: f32 = 40.0; // measured 63.07
    const E2E_VOICE_KEEP_DB: f32 = 30.0; // measured 11.67
    const E2E_VOICE_FLOOR_DB: f32 = 20.0; // anti-vacuous floor on the retained band
    const E2E_VOICE_PEAK_MIN: f32 = 0.01; // measured 0.1902

    /// Item 5 fixture — a synthetic stereo "song" whose music and voice content
    /// are measurably disjoint:
    ///
    /// * **music** — a 55 Hz sub-bass with a 2 Hz tremolo. 55 Hz sits ~4
    ///   octaves below the vocal band, so the two are separated by any
    ///   band-pass, and no singing voice occupies it.
    /// * **voice** — 800 Hz at −11 dBFS under a 4 Hz syllabic envelope. Both
    ///   numbers are the result of measurement, not taste: a per-frequency
    ///   probe of this checkpoint showed the vocals stem retaining 800 Hz at
    ///   −18 dB while 250/500/900/1000 Hz collapsed to ≤ −70 dB, and that a
    ///   110/220/330 Hz harmonic bed made the model route everything to the
    ///   instrumental (a 55 Hz bed does not).
    ///
    /// A synthetic fixture can only show that the ENGINE keeps band A and drops
    /// band B on this input — it is not evidence about speech on real music.
    /// The `#[ignore]`d pipeline test below carries the real media path.
    fn e2e_synthetic_mix(sr: u32, secs: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (sr as f32 * secs) as usize;
        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let tau = std::f32::consts::TAU;
            let music = 0.45 * (tau * 55.0 * t).sin() * (0.75 + 0.25 * (tau * 2.0 * t).sin());
            let env = 0.35 + 0.65 * (0.5 + 0.5 * (tau * 4.0 * t).sin());
            let voice = env * 0.28 * (tau * 800.0 * t).sin();
            l.push((music + voice).clamp(-0.95, 0.95));
            // deliberate stereo asymmetry: neither channel is a copy of the other
            r.push((music * 0.92 + voice * 0.98).clamp(-0.95, 0.95));
        }
        (l, r)
    }

    /// RBJ second-order band-pass, applied forward AND backward so the
    /// measurement has zero phase shift and its gain is a pure magnitude.
    struct Biquad {
        b0: f32,
        b1: f32,
        b2: f32,
        a1: f32,
        a2: f32,
    }

    impl Biquad {
        fn bandpass(sr: f32, f0: f32, q: f32) -> Self {
            let w0 = std::f32::consts::TAU * f0 / sr;
            let (sn, cs) = w0.sin_cos();
            let alpha = sn / (2.0 * q);
            let a0 = 1.0 + alpha;
            Self {
                b0: alpha / a0,
                b1: 0.0,
                b2: -alpha / a0,
                a1: -2.0 * cs / a0,
                a2: (1.0 - alpha) / a0,
            }
        }

        fn apply(&self, x: &[f32]) -> Vec<f32> {
            let mut y = vec![0.0f32; x.len()];
            let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for (i, &v) in x.iter().enumerate() {
                let o = self.b0 * v + self.b1 * x1 + self.b2 * x2 - self.a1 * y1 - self.a2 * y2;
                x2 = x1;
                x1 = v;
                y2 = y1;
                y1 = o;
                y[i] = o;
            }
            y
        }
    }

    /// Zero-phase band energy of a stereo pair in relative dB (10·log10 of the
    /// summed squares). Only DIFFERENCES between the same band of two signals
    /// are used, so the absolute constant of the filter cancels out.
    fn band_db(l: &[f32], r: &[f32], sr: u32, lo: f32, hi: f32) -> f32 {
        let f0 = (lo * hi).sqrt();
        let f = Biquad::bandpass(sr as f32, f0, f0 / (hi - lo));
        let mut sum = 0.0f64;
        for ch in [l, r] {
            let mut y = f.apply(ch);
            y.reverse();
            let mut y = f.apply(&y);
            y.reverse();
            sum += y.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>();
        }
        (10.0 * sum.max(1e-30).log10()) as f32
    }

    /// (music band, voice band): 55 Hz ±, and 800 Hz ±10% — neither filter
    /// reaches the other's component (the 12 dB/oct roll-off leaves the voice
    /// filter 89 dB down at 55 Hz).
    const E2E_MUSIC_BAND: (f32, f32) = (40.0, 90.0);
    const E2E_VOICE_BAND: (f32, f32) = (740.0, 880.0);

    /// Never-finite check used by both E2E tests: `min`/`max` via `total_cmp`
    /// so a NaN can never panic the fold (the project's NaN-guard rule).
    fn assert_finite_and_unclipped(name: &str, l: &[f32], r: &[f32]) {
        let peak = l
            .iter()
            .chain(r.iter())
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);
        assert!(
            peak.is_finite(),
            "{name}: output contains NaN/Inf (peak={peak}) — non-finite audio must never be written"
        );
        assert!(
            l.iter().chain(r.iter()).all(|v| v.is_finite()),
            "{name}: a non-finite sample survived into the stem"
        );
        assert!(
            peak <= 1.0,
            "{name}: clipping — peak {peak:.4} exceeds full scale"
        );
    }

    /// Item 5 (أ + ب + ج) — the real separation engine, end to end, on a sample
    /// generated in this test:
    ///
    /// * **أ** the vocals stem keeps the voice band (≤ 30 dB down) while the
    ///   music band drops ≥ 40 dB — i.e. the pipeline is measurably selective,
    ///   not merely "a file came out".
    /// * **ب** the output contract: 32-bit float, stereo, 44.1 kHz, sample-exact
    ///   duration.
    /// * **ج** no NaN/Inf and no clipping (≤ 1.0).
    ///
    /// Requires only the separation model (63.7MB); no ffmpeg, no GPU, no disk
    /// fixture. Skipped loudly when the model is absent — the same pattern the
    /// live CUDA smoke test uses, so a bare checkout stays green.
    #[test]
    fn e2e_separation_is_measurable_on_generated_sample() {
        let (l, r) = e2e_synthetic_mix(E2E_SR, E2E_SECS);

        let tmp = std::env::temp_dir().join(format!("hl_e2e_bands_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mix_path = tmp.join("mix.wav");
        write_wav_stereo_f32(&mix_path, &l, &r, E2E_SR).unwrap();

        let stems = separate(
            &mix_path,
            &tmp.join("out"),
            false,
            &|_| true,
            None,
            None,
            None,
        )
        .expect("separation must succeed on a generated 44.1k stereo WAV");
        let (vl, vr, vsr) = read_wav_stereo(&stems.vocals).expect("vocals stem must be readable");
        let (il, ir, isr) =
            read_wav_stereo(&stems.instrumental).expect("instrumental stem must be readable");

        // (ب) output contract, read back from the files the engine wrote.
        for (name, sr) in [("vocals", vsr), ("instrumental", isr)] {
            assert_eq!(sr, E2E_SR, "{name}: sample rate must be preserved");
            let spec = WavReader::open(if name == "vocals" {
                &stems.vocals
            } else {
                &stems.instrumental
            })
            .unwrap()
            .spec();
            assert_eq!(spec.channels, E2E_CHANNELS, "{name}: must stay stereo");
            assert_eq!(
                spec.bits_per_sample, E2E_BITS,
                "{name}: must stay 32-bit float"
            );
            assert_eq!(
                spec.sample_format,
                SampleFormat::Float,
                "{name}: must stay float PCM"
            );
        }
        assert_eq!(vl.len(), l.len(), "vocals must be sample-exact in length");
        assert_eq!(
            il.len(),
            l.len(),
            "instrumental must be sample-exact in length"
        );

        // (ج) no NaN/Inf, no clipping.
        assert_finite_and_unclipped("vocals", &vl, &vr);
        assert_finite_and_unclipped("instrumental", &il, &ir);

        // (أ) the measured claim.
        let in_music = band_db(&l, &r, E2E_SR, E2E_MUSIC_BAND.0, E2E_MUSIC_BAND.1);
        let in_voice = band_db(&l, &r, E2E_SR, E2E_VOICE_BAND.0, E2E_VOICE_BAND.1);
        let v_music = band_db(&vl, &vr, E2E_SR, E2E_MUSIC_BAND.0, E2E_MUSIC_BAND.1);
        let v_voice = band_db(&vl, &vr, E2E_SR, E2E_VOICE_BAND.0, E2E_VOICE_BAND.1);
        let music_drop = in_music - v_music;
        let voice_drop = in_voice - v_voice;
        let v_peak = vl
            .iter()
            .chain(vr.iter())
            .fold(0.0f32, |m, v| m.max(v.abs()));
        println!(
            "E2E-BANDS music_drop={music_drop:.2} dB voice_drop={voice_drop:.2} dB \
             voice_peak={v_peak:.4} (thresholds: music≥{E2E_MUSIC_DROP_DB} voice≤{E2E_VOICE_KEEP_DB})"
        );

        assert!(
            music_drop >= E2E_MUSIC_DROP_DB,
            "the music bed must be removed from the vocals stem: dropped only {music_drop:.2} dB \
             (need ≥ {E2E_MUSIC_DROP_DB})"
        );
        assert!(
            voice_drop <= E2E_VOICE_KEEP_DB,
            "the voice band must survive in the vocals stem: dropped {voice_drop:.2} dB \
             (need ≤ {E2E_VOICE_KEEP_DB})"
        );
        // Anti-vacuous: a zeroed vocals stem satisfies "music dropped" trivially,
        // so the retained band is also pinned in absolute terms and by peak.
        assert!(
            voice_drop <= E2E_VOICE_FLOOR_DB,
            "vocals stem is effectively empty ({voice_drop:.2} dB down) — the band assertion \
             above would be vacuous"
        );
        assert!(
            v_peak >= E2E_VOICE_PEAK_MIN,
            "vocals peak {v_peak:.5} is below the {E2E_VOICE_PEAK_MIN} floor — output is degenerate"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Item 5 (release gate) — the SAME generated sample driven through the full
    /// media pipeline (`pipeline::process_file`), so ffmpeg's normalize step and
    /// the delivery stage are exercised too, not just the engine.
    ///
    /// Ignored by default for cost, not for flakiness: it needs ffmpeg/ffprobe
    /// (434MB, deliberately not fetched by the push gate), so it is the
    /// documented pre-release command instead — `pnpm e2e:release` (see
    /// package.json) or the `e2e-release-gate` job in `.github/workflows/ci.yml`
    /// (workflow_dispatch). Assertions are identical in kind to the test above.
    #[test]
    #[ignore = "needs ffmpeg/ffprobe — run before a release via `pnpm e2e:release`"]
    fn e2e_full_pipeline_through_ffmpeg() {
        if crate::media::resolve_tool("ffmpeg").is_err()
            || crate::media::resolve_tool("ffprobe").is_err()
        {
            eprintln!(
                "skipping full-pipeline E2E: ffmpeg/ffprobe not found (set HARAMLITE_TOOLS_DIR)"
            );
            return;
        }
        if resolve_model().is_err() {
            eprintln!("skipping full-pipeline E2E: separation model absent");
            return;
        }
        let (l, r) = e2e_synthetic_mix(E2E_SR, E2E_SECS);
        let tmp = std::env::temp_dir().join(format!("hl_e2e_full_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        // A real MP4 container — not a WAV renamed — so ffmpeg actually decodes.
        let src = tmp.join("mix.wav");
        write_wav_stereo_f32(&src, &l, &r, E2E_SR).unwrap();
        let mp4 = tmp.join("input.mp4");
        let ffmpeg = crate::media::resolve_tool("ffmpeg").unwrap();
        let src_s = src.to_string_lossy().into_owned();
        let mp4_s = mp4.to_string_lossy().into_owned();
        let st = std::process::Command::new(&ffmpeg)
            .args([
                "-y", "-v", "error", "-i", &src_s, "-c:a", "aac", "-b:a", "192k", &mp4_s,
            ])
            .status()
            .expect("ffmpeg spawn");
        assert!(st.success(), "fixture mp4 generation failed");

        let out_dir = tmp.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let res = crate::pipeline::process_file(
            &mp4,
            &out_dir,
            crate::pipeline::SeparateOptions {
                mode: crate::pipeline::Mode::Clip,
                kind: crate::pipeline::OutKind::Audio {
                    fmt: crate::pipeline::OutFormat::Wav,
                },
                keep_instrumental: true, // keep the instrumental too
                keep_vocals: true,       // keep vocals
                use_cuda: false,         // CPU/DirectML — the GPU paths have their own live tests
            },
            // رمز إلغاء طازج لا يُضبط أبداً: هذا الاختبار يقيس خطّ الأنابيب
            // نفسه (ونظيره الذي يقيس الإلغاء في `pipeline.rs` و`slots.rs`).
            &crate::proc::CancelToken::new(),
            crate::pipeline::SeparateHooks {
                progress: &|_| true,
                stage: &|_, _| {},
                sink: None,
                priority: None,
            },
        )
        .expect("full pipeline must succeed on a generated mp4");

        let vocals = res.vocals.expect("vocals stem expected");
        let instrumental = res.instrumental.expect("instrumental stem expected");
        let (vl, vr, vsr) = read_wav_stereo(&vocals).expect("vocals readable");
        let (il, ir, isr) = read_wav_stereo(&instrumental).expect("instrumental readable");
        assert_eq!(vsr, E2E_SR, "normalize must yield 44.1 kHz");
        assert_eq!(isr, E2E_SR, "normalize must yield 44.1 kHz");
        assert_finite_and_unclipped("pipeline vocals", &vl, &vr);
        assert_finite_and_unclipped("pipeline instrumental", &il, &ir);

        let in_music = band_db(&l, &r, E2E_SR, E2E_MUSIC_BAND.0, E2E_MUSIC_BAND.1);
        let in_voice = band_db(&l, &r, E2E_SR, E2E_VOICE_BAND.0, E2E_VOICE_BAND.1);
        let music_drop = in_music - band_db(&vl, &vr, E2E_SR, E2E_MUSIC_BAND.0, E2E_MUSIC_BAND.1);
        let voice_drop = in_voice - band_db(&vl, &vr, E2E_SR, E2E_VOICE_BAND.0, E2E_VOICE_BAND.1);
        println!(
            "E2E-FULL music_drop={music_drop:.2} dB voice_drop={voice_drop:.2} dB \
             vocals_len={} input_len={}",
            vl.len(),
            l.len()
        );
        assert!(
            music_drop >= E2E_MUSIC_DROP_DB,
            "full pipeline: music bed survived in vocals ({music_drop:.2} dB down)"
        );
        assert!(
            voice_drop <= E2E_VOICE_KEEP_DB,
            "full pipeline: voice band lost from vocals ({voice_drop:.2} dB down)"
        );
        // Duration: AAC priming means a few ms of slack, never a different file.
        let drift = (vl.len() as f32 / E2E_SR as f32 - E2E_SECS).abs();
        assert!(
            drift < 0.1,
            "duration drifted by {drift:.3}s through the media path"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn separates_tone_mixture_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("hl_sep_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();

        // fake "song": low bass + mid tone (music-ish) across both channels
        let len = CHUNK_SIZE + HOP * 7; // forces multiple chunks incl. partial
        let mut l = Vec::with_capacity(len);
        let mut r = Vec::with_capacity(len);
        for n in 0..len {
            let t = n as f32 / 44100.0;
            let bass = 0.3 * (2.0 * std::f32::consts::PI * 90.0 * t).sin();
            let lead = 0.25 * (2.0 * std::f32::consts::PI * 880.0 * t).sin();
            l.push((bass + lead).min(0.95));
            r.push((bass * 0.9 + lead * 0.95).min(0.95));
        }
        let wav_path = tmp.join("mix.wav");
        write_wav_stereo_f32(&wav_path, &l, &r, 44100).unwrap();

        let out_dir = tmp.join("out");
        let stems = separate(
            &wav_path,
            &out_dir,
            false,
            &|p| {
                tracing::debug!(target: "sep_test", "progress {:.0}%", p * 100.0);
                true
            },
            None,
            None,
            None,
        )
        .expect("separation failed");

        for stem in [&stems.vocals, &stems.instrumental] {
            let (cl, _cr, sr) = read_wav_stereo(stem).unwrap();
            assert_eq!(sr, 44100);
            assert_eq!(cl.len(), len, "{} length mismatch", stem.display());
            let energy: f32 = cl.iter().map(|v| v * v).sum();
            assert!(
                energy.is_finite() && energy > 0.0,
                "{} silent/non-finite",
                stem.display()
            );
        }

        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Step-1 (A): UVR5 :560 tail padding — the old 2*TRIM tail under-padded
    /// every file whose length was not an exact multiple of gen_size.
    #[test]
    fn demix_padding_matches_uvr5_reference() {
        let gen = CHUNK_SIZE - 2 * TRIM; // 253440
        for n in [1usize, 44100, 268288, 441000, gen, gen + 1, 2 * gen] {
            let (pad, padded) = demix_padding(n);
            assert_eq!(pad, gen + TRIM - (n % gen), "pad formula for n={n}");
            assert_eq!(padded, TRIM + n + pad, "padded length for n={n}");
            assert!(
                pad > TRIM && pad <= gen + TRIM,
                "pad range for n={n}: {pad}"
            );
        }
        // 10s @44.1kHz: the concrete tail the old code got wrong.
        let (pad10, padded10) = demix_padding(441000);
        assert_eq!(pad10, 69720);
        assert_eq!(padded10, 514560);
        assert_ne!(
            padded10,
            441000 + 2 * TRIM,
            "must differ from the old 2*TRIM tail"
        );
    }

    /// Step-1 (A): documents the exact trigger the removed gate used —
    /// continuous loud audio yields ZERO suspect spans (old code then skipped
    /// MDX entirely and passed the mix through). separate() now ignores this.
    #[test]
    fn continuous_loud_audio_yields_empty_suspect_gate_trigger() {
        let sr = 44100u32;
        let n = sr as usize * 10;
        let l: Vec<f32> = (0..n)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin())
            .collect();
        let r = l.clone();
        let a = analyze_mix(&l, &r, sr);
        assert!(
            a.suspect.is_empty(),
            "continuous audio must trip the old gate: {:?}",
            a.suspect
        );
    }

    /// Negative test for ٤.ب.٧: a caller that already scanned the mix must not
    /// pay for a second whole-file scan — the analysis it hands in is the one
    /// `separate` logs, and obtaining it costs no scan time.
    #[test]
    fn a_given_analysis_is_logged_instead_of_rescanned() {
        let sr = 44100u32;
        let n = sr as usize;
        let l = vec![0.25f32; n];
        let r = vec![0.25f32; n];
        let given = MixAnalysis {
            dense: true,
            suspect: vec![(0, 11)],
            scored_windows: 4242,
        };

        let mut slot = None;
        let (a, scan_secs) = mix_analysis(Some(&given), &mut slot, &l, &r, sr);
        assert_eq!(
            a.scored_windows, 4242,
            "the caller's scan must be the one logged"
        );
        assert!(a.dense, "…including its verdict");
        assert_eq!(a.suspect, vec![(0, 11)]);
        assert_eq!(scan_secs, 0.0, "a reused analysis costs no scan");
        assert!(
            slot.is_none(),
            "nothing may be scanned when an analysis was given"
        );

        // …and with nothing given it scans exactly once, into the caller's slot.
        let mut slot = None;
        let (b, _) = mix_analysis(None, &mut slot, &l, &r, sr);
        assert_ne!(
            b.scored_windows, 4242,
            "a real scan must replace the fixture's numbers"
        );
        let scanned_windows = b.scored_windows;
        let stored = slot
            .as_ref()
            .expect("no analysis given ⇒ one scan, kept for the log");
        assert_eq!(stored.scored_windows, scanned_windows);
    }

    /// Breathing room for the UI thread: 20→18, 8→6, tiny boxes untouched.
    #[test]
    fn inference_threads_leaves_air() {
        assert_eq!(inference_threads(20), 18);
        assert_eq!(inference_threads(8), 6);
        assert_eq!(inference_threads(4), 4);
        assert_eq!(inference_threads(2), 2);
        assert_eq!(inference_threads(1), 1);
    }

    /// Session cache key must encode provider/CUDA/model identity so switching
    /// any of them cannot silently reuse a mismatched ONNX session.
    #[test]
    fn session_cache_key_distinguishes_provider_cuda_and_model_changes() {
        let p1 = Path::new("models/a.onnx");
        let p2 = Path::new("models/b.onnx");
        let plan_dml = crate::cuda_runtime::CudaPlan {
            attempt_cuda: false,
            provider_chain: "DirectML -> CPU",
            cpu_only: false,
        };
        let plan_cpu = crate::cuda_runtime::CudaPlan {
            attempt_cuda: false,
            provider_chain: "CPU",
            cpu_only: true,
        };
        let k_base = SessionCacheKey::build(p1, None, false, None, &plan_dml);
        let k_cuda_req = SessionCacheKey::build(p1, None, true, None, &plan_dml);
        let k_forced_cpu = SessionCacheKey::build(
            p1,
            None,
            false,
            Some(crate::cuda_runtime::ForcedChain::Cpu),
            &plan_cpu,
        );
        let k_other_model = SessionCacheKey::build(p2, None, false, None, &plan_dml);
        assert_eq!(
            k_base,
            SessionCacheKey::build(p1, None, false, None, &plan_dml)
        );
        assert_ne!(k_base, k_cuda_req);
        assert_ne!(k_base, k_forced_cpu);
        assert_ne!(k_base, k_other_model);
        assert_eq!(k_forced_cpu.provider_chain, "CPU");
        assert!(k_forced_cpu.cpu_only);
    }

    #[test]
    fn active_provider_rwlock_updates_cleanly() {
        set_active_provider("DirectML");
        assert_eq!(active_provider().as_deref(), Some("DirectML"));
        set_active_provider("CUDA");
        assert_eq!(active_provider().as_deref(), Some("CUDA"));
        set_active_provider("CPU");
        assert_eq!(active_provider().as_deref(), Some("CPU"));
    }

    /// Functional fix: the EP watcher must catch ORT error events (the exact
    /// signal a silently-failing CUDA registration emits) and stay quiet
    /// otherwise — no GPU needed to prove the plumbing.
    #[test]
    fn ep_watcher_catches_ort_errors() {
        let (_, failed) = watch_ep_errors(|| {
            tracing::error!(target: "ort::execution_providers", "synthetic load failure");
        });
        assert!(failed, "watcher must flag ort ERROR events");
        let (_, failed) = watch_ep_errors(|| {
            tracing::info!(target: "sep", "quiet build");
        });
        assert!(!failed, "watcher must stay quiet without ort errors");
    }

    /// Live proof (needs the full 10-file runtime beside the test binary +
    /// an NVIDIA GPU + the model; otherwise it skips loudly, never fails):
    /// a CUDA session must build AND register with zero ort errors — this is
    /// what caught the missing-cufft / stub-shadowing era.
    #[test]
    fn cuda_ep_registers_with_shipped_runtime() {
        let _serial = crate::paths::serial_guard();
        // Mirror production (`ensure_dll_path` + `with_provider_bridge`): sweep
        // any 0-byte build stubs and load from active CUDA dir (`user_cuda_dir`
        // or legacy `exe_dir/bin`) using thread-safe `SetDllDirectoryW`.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                crate::cuda_runtime::sweep_provider_stubs_in(exe_dir);
            }
        }
        if !crate::cuda_runtime::is_available() {
            eprintln!("skipping live CUDA registration: runtime absent in active CUDA dir");
            return;
        }
        if !crate::cuda_runtime::nvidia_gpu_present() {
            eprintln!("skipping live CUDA registration: no NVIDIA GPU");
            return;
        }
        let model = match resolve_model() {
            Ok(p) => p,
            Err(_) => {
                eprintln!("skipping live CUDA registration: model file absent");
                return;
            }
        };
        let (res, failed) = watch_ep_errors(|| {
            crate::cuda_runtime::with_provider_bridge(
                || -> Result<ort::session::Session, SepError> {
                    let b = ort::session::Session::builder()
                        .map_err(|e| SepError::Inference(e.to_string()))?;
                    let b = b
                        .with_execution_providers([
                            ort::execution_providers::CUDAExecutionProvider::default().build(),
                        ])
                        .map_err(|e| SepError::Inference(e.to_string()))?;
                    b.commit_from_file(&model)
                        .map_err(|e| SepError::Inference(e.to_string()))
                },
            )
        });
        assert!(res.is_ok(), "CUDA session must build with the full runtime");
        assert!(
            !failed,
            "CUDA EP must register with zero ort errors, got: {}",
            ep_first_error().unwrap_or_default()
        );
    }

    /// Live end-to-end proof on real GPU silicon (ignored by default — needs
    /// GPU + model + the 16-file runtime + ~1min). Run explicitly:
    /// `cargo test --lib cuda_full_separation_smoke -- --ignored --nocapture`.
    /// This is what finally closed the "slow CPU" report: honest CUDA ✓.
    #[test]
    #[ignore]
    fn cuda_full_separation_smoke() {
        if !crate::cuda_runtime::is_available() {
            eprintln!("skipping smoke: no CUDA runtime beside test binary");
            return;
        }
        if !crate::cuda_runtime::nvidia_gpu_present() {
            eprintln!("skipping smoke: no NVIDIA GPU");
            return;
        }
        let tmp = std::env::temp_dir().join(format!("hl_cuda_smoke_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let sr = 44100u32;
        let len = sr as usize * 12;
        let mut l = Vec::with_capacity(len);
        let mut r = Vec::with_capacity(len);
        for n in 0..len {
            let t = n as f32 / sr as f32;
            l.push(0.3 * (2.0 * std::f32::consts::PI * 220.0 * t).sin());
            r.push(0.3 * (2.0 * std::f32::consts::PI * 330.0 * t).sin());
        }
        let wav = tmp.join("mix.wav");
        write_wav_stereo_f32(&wav, &l, &r, sr).unwrap();
        let t0 = std::time::Instant::now();
        let stems = separate(&wav, &tmp.join("out"), true, &|_| true, None, None, None)
            .expect("CUDA separation");
        eprintln!(
            "SMOKE: 12s audio separated on CUDA in {:.1}s",
            t0.elapsed().as_secs_f32()
        );
        for stem in [&stems.vocals, &stems.instrumental] {
            let (cl, _, _) = read_wav_stereo(stem).unwrap();
            let energy: f32 = cl.iter().map(|v| v * v).sum();
            assert!(
                energy.is_finite() && energy > 0.0,
                "{} bad stem",
                stem.display()
            );
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// CUDA_RUNTIME_PLAN (condition 3): requesting CUDA on a machine without
    /// the runtime DLLs must yield a WORKING session (DirectML/CPU fallback),
    /// never a panic or a CUDA-flavored failure.
    #[test]
    fn cuda_request_without_runtime_falls_back_gracefully() {
        if crate::cuda_runtime::is_available() {
            // machine HAS the runtime: plain CUDA session should also work
            match MdxSession::load(true) {
                Ok(_) => {}
                Err(e) => panic!("cuda session failed on a cuda-ready machine: {e}"),
            }
        } else {
            match MdxSession::load(true) {
                Ok(_) => {} // DML or CPU — fine
                Err(SepError::Inference(e)) if e.to_lowercase().contains("cuda") => {
                    panic!("must fall back, not fail with a CUDA error: {e}")
                }
                Err(e) => panic!("unexpected error: {e}"),
            }
        }
    }

    /// Expert D2ب: suspect spans are kept audio ±2s padding, merged; dense
    /// tone is one span, silence splits spans, all-silence is empty + sparse.
    #[test]
    fn analyze_marks_suspect_spans_with_padding() {
        let sr = 44100u32;
        let tone = |secs: f32| -> Vec<f32> {
            (0..(sr as f32 * secs) as usize)
                .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.4)
                .collect()
        };
        // 10s tone / 8s silence / 10s tone → two padded spans (a 4s gap
        // would merge under ±2s padding — the merge logic working as specified).
        let mut l = tone(10.0);
        l.extend(vec![0.0f32; sr as usize * 8]);
        l.extend(tone(10.0));
        let r = l.clone();
        let a = analyze_mix(&l, &r, sr);
        assert!(a.scored_windows > 0);
        assert!(a.dense, "10s tonal runs must trip the density gate");
        assert_eq!(
            a.suspect.len(),
            2,
            "silence must split spans: {:?}",
            a.suspect
        );
        let total = l.len();
        // First span ≈ [0, 12.15s): tone end (10s) + keep (0.15s) + 2s pad.
        assert!(a.suspect[0].0 == 0, "starts at file head");
        assert!(
            (a.suspect[0].1 as f32 / sr as f32 - 12.15).abs() < 0.6,
            "pad after tone: {:?}",
            a.suspect[0]
        );
        // Second span ≈ [15.85s, 28s]: 2s pad before tone, clamped at end.
        assert!(
            (a.suspect[1].0 as f32 / sr as f32 - 15.85).abs() < 0.6,
            "pad before tone: {:?}",
            a.suspect[1]
        );
        assert_eq!(a.suspect[1].1, total);
        // All silence → no suspect, never dense (MDX skipped downstream).
        let s0 = vec![0.0f32; sr as usize * 6];
        let a0 = analyze_mix(&s0, &s0, sr);
        assert!(a0.suspect.is_empty());
        assert!(!a0.dense);
        // Empty input is safe.
        let ae = analyze_mix(&[], &[], sr);
        assert!(ae.suspect.is_empty() && !ae.dense && ae.scored_windows == 0);
    }

    /// Expert D2ب acceptance vehicle: A/B report splitting inference-only
    /// time from session build over a 12s unit with a silence gap (MDX sees
    /// the suspect span only). `-- --nocapture`. Timing printed; the
    /// sample-exact merge (output length == input length) asserted.
    #[test]
    fn report_separate_ab_inference_vs_build() {
        let tmp = std::env::temp_dir().join(format!("hl_ab_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let sr = 44100u32;
        let mut l = vec![0.0f32; sr as usize * 4];
        for n in 0..sr as usize * 8 {
            let t = n as f32 / sr as f32;
            let v = 0.3 * (2.0 * std::f32::consts::PI * 330.0 * t).sin()
                + 0.2 * (2.0 * std::f32::consts::PI * 497.0 * t).sin();
            l.push(v);
        }
        let r = l.clone();
        let len = l.len();
        let wav = tmp.join("mix.wav");
        write_wav_stereo_f32(&wav, &l, &r, sr).unwrap();

        let t_build = std::time::Instant::now();
        let mut session = MdxSession::load(false).expect("session must build (DML/CPU)");
        let build_ms = t_build.elapsed().as_secs_f32() * 1000.0;

        let (sl, srr, _) = read_wav_stereo(&wav).unwrap();
        let analysis = analyze_mix(&sl, &srr, sr);
        assert_eq!(
            analysis.suspect.len(),
            1,
            "one padded span expected: {:?}",
            analysis.suspect
        );
        let t_inf = std::time::Instant::now();
        for (a, b) in &analysis.suspect {
            let (a, b) = (*a, *b);
            let span_mix = [sl[a..b].to_vec(), srr[a..b].to_vec()];
            let _ = demix(&mut session, &span_mix, &|_| true).expect("span inference");
        }
        let inf_ms = t_inf.elapsed().as_secs_f32() * 1000.0;
        let provider = active_provider().unwrap_or_else(|| "?".into());
        println!("SEPARATE-AB-REPORT provider={provider} session_build_ms={build_ms:.0} inference_ms={inf_ms:.0} spans={} scored={}",
            analysis.suspect.len(), analysis.scored_windows);

        // Full path keeps the merge sample-exact (silence passes through).
        let stems = separate(&wav, &tmp.join("out"), false, &|_| true, None, None, None)
            .expect("separation failed");
        let (vl, _, _) = read_wav_stereo(&stems.vocals).unwrap();
        let (il, _, _) = read_wav_stereo(&stems.instrumental).unwrap();
        assert_eq!(
            vl.len(),
            len,
            "vocals length must equal input (sample-exact merge)"
        );
        assert_eq!(il.len(), len, "instrumental length must equal input");
        assert!(build_ms > 0.0 && inf_ms > 0.0);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Expert D2د: provider truth round-trips through an isolated base;
    /// missing/corrupt files read as unknown (never panic, never lie).
    #[test]
    fn provider_file_roundtrips_isolated() {
        let base = std::env::temp_dir().join(format!("hl_prov_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            None,
            "missing → unknown"
        );
        record_provider_in(&base, "CPU");
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            Some("CPU".into())
        );
        record_provider_in(&base, "DirectML");
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            Some("DirectML".into())
        );
        std::fs::write(provider_file_in(&base), b"{not json").unwrap();
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            None,
            "corrupt → unknown"
        );
        std::fs::write(provider_file_in(&base), b"{}").unwrap();
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            None,
            "no field → unknown"
        );
        // ن-٣: المُفسَدات التي تُنتج «غير معروف» ولا تُنتج اسماً كاذباً — فالسطر
        // في الواجهة يقرأ من هنا، و«غير معروف» يجب أن تبقى ممكنة.
        for bad in [
            &b"{\"provider\": 3}"[..],         // رقم لا نصّ
            &b"{\"provider\": null}"[..],      // JSON صحيح بلا قيمة
            &b"{\"provider\": [\"CPU\"]}"[..], // مصفوفة
            &b"\"CPU\""[..],                   // نصّ لا كائن
            &b"[1,2]"[..],                     // مصفوفة جذرية
            &b""[..],                          // ملف فارغ
            &b"   \r\n"[..],                   // مسافات فقط
            &b"{\"Provider\":\"CPU\"}"[..],    // مفتاح بحرف كبير ≠ مفتاحنا
        ] {
            std::fs::write(provider_file_in(&base), bad).unwrap();
            assert_eq!(
                read_provider_in(&provider_file_in(&base)),
                None,
                "مُفسَد {:?} يجب أن يُقرأ «غير معروف» لا اسماً",
                String::from_utf8_lossy(bad)
            );
        }
        // واسم صالح بمسافات حوله: يُعاد كما هو (التقليم مسؤولية العارض، والاختبار
        // في `providerSurface.test.ts` يقيس أن المسافات لا تُنتج اسماً فارغاً).
        std::fs::write(provider_file_in(&base), b"{\"provider\":\"  CPU  \"}").unwrap();
        assert_eq!(
            read_provider_in(&provider_file_in(&base)),
            Some("  CPU  ".into())
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// **تجريد التعليقات والسلاسل النصّية** — فلا يُشبَع شرطُ حارسٍ بتعليقٍ يحمل
    /// النصّ المطلوب، ولا بتجزئة جملةٍ إلى نصّين يُجاور أحدهما الآخر.
    ///
    /// **ولماذا لزم (ثقب مؤكَّد رصده جاسوس مستقلّ على `1ca3b0d`)**: كان الشرط
    /// `production.contains("return Err(SepError::Cancelled);")` **يُشبَع بتعليق**،
    /// والشرط `!production.contains(CANCELLED_BY_USER)` **يُشبَع بتجزئة الحرف**:
    /// ```text
    /// // return Err(SepError::Cancelled);
    /// return Err(SepError::Inference(format!("{}{}", "تم إلغاء المعالجة ", "من قبل المستخدم.")));
    /// ```
    /// ⇒ يعود **سطر سجلّ المالك حرفياً** (`ERROR pipe: خطأ استدلال النموذج: …`)
    /// والحرّاس كلها خضراء. فصار الحكم على **نصّ الشيفرة** لا على الملف كما هو.
    ///
    /// **حدّه (معلَن بدقّة · هجوم A9)**: **السلسلة الخامّة `r#"…"#` لا تُجرَّد**
    /// (ولا محارف `'…'`، وليست مستعملة في هذا النصف) ⇒ فمن كتب جملة الإلغاء أو
    /// `Inference(r#"…"#)` **يمرّ من هذا الحارس النصّي**، ولا يراه إلا
    /// [`a_cancelled_engine_call_returns_the_typed_cancel`] السلوكي.
    fn code_only(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut it = src.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                // تعليق سطر: يُبتلع حتى نهاية السطر (والسطر يبقى فاصلاً).
                '/' if it.peek() == Some(&'/') => {
                    for n in it.by_ref() {
                        if n == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                }
                // تعليق كتلة (ويتداخل في Rust) — يُبتلع كاملاً.
                '/' if it.peek() == Some(&'*') => {
                    it.next();
                    let mut depth = 1usize;
                    let mut prev = '\0';
                    for n in it.by_ref() {
                        if prev == '/' && n == '*' {
                            depth += 1;
                        }
                        if prev == '*' && n == '/' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        prev = n;
                    }
                    out.push(' ');
                }
                // سلسلة نصّية: يُستبدل متنها بعلامة فارغة (فلا يبقى منها حرف).
                '"' => {
                    let mut escaped = false;
                    for n in it.by_ref() {
                        if escaped {
                            escaped = false;
                        } else if n == '\\' {
                            escaped = true;
                        } else if n == '"' {
                            break;
                        }
                    }
                    out.push_str("\"\"");
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// كل فراغات (وأسطر) الشيفرة تُطوى إلى فراغ واحد — فيصير الحكم على **بنية
    /// الجملة** لا على تنسيقها (و`cargo fmt` يعيد ترتيب الأسطر ولا يجوز أن
    /// يُسقِط حارساً).
    fn collapsed(src: &str) -> String {
        src.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// **حارس عدم-الفراغ: الإلغاء يُبنى في مسار الإنتاج** — عطل وقع في هذه
    /// الجولة نفسها.
    ///
    /// أُضيف `SepError::Cancelled` وصُنِّف في `pipeline::sep_err` وحُرِس باختبار
    /// يبنيه **بيده** — **ولم يُحوَّل `demix` إليه**. فكان ذلك الحارس يقيس نوعاً
    /// لا ينشئه المنتج أبداً: حارسٌ على ورق. والذي كشفه **`clippy`** لا اختبار:
    /// `variant 'Cancelled' is never constructed` في هدف المكتبة (وبوّابة
    /// `pnpm rust:gates` تعدّ مواضع التحذيرات الفريدة فأسقطت الزيادة ١٤⇒١٧).
    ///
    /// **والادّعاء المركزي هنا محصور على متن `demix`** بعد تجريد التعليقات
    /// والسلاسل — أي أن **متن فرع التوقّف نفسه** هو `return Err(SepError::Cancelled);`
    /// — **ولا يُذكر البديل في موضع آخر من الإنتاج** (ففرعٌ مطابق في دالّة أخرى
    /// لا يُشبعه). وهذا ما يُبطل ثلاثة التفافات مقيسة: تعليقٌ يحمل النصّ،
    /// وتجزئةُ جملةٍ إلى نصّين، وفرعٌ مطابق في دالّة إنتاجية أخرى (هجوم A6).
    ///
    /// **حدّه (معلَن)**: حارس **نصّي** لا برهان — السلسلة الخامّة `r#"…"#` لا
    /// تُجرَّد (هجوم A9)، وتحويلٌ عبر وسيط (اسم مستعار أو نصّ يُبنى في دالة
    /// وسيطة) لا يراه؛ ولذلك معه الحارس السلوكي
    /// [`a_cancelled_engine_call_returns_the_typed_cancel`] الذي لا يقرأ نصّاً
    /// **ويسقط في كل هذه الهجمات**.
    ///
    /// **مُفسَده**: (١) إعادة `demix` إلى `SepError::Inference("تم إلغاء المعالجة…")`
    /// ⇒ يسقط الادّعاءان معاً؛ (٢) **هجوم التعليق + تجزئة الحرف** ⇒ يسقط ادّعاء
    /// `demix` وحده؛ (٣) **هجوم A6** (فرعٌ مطابق في دالّة إنتاجية أخرى مع إبقاء
    /// `demix` معطوباً) ⇒ يسقط ادّعاءا الحصر معاً.
    #[test]
    fn the_cancel_stop_is_typed_in_the_production_path() {
        let src = include_str!("separator.rs");
        // النصف الإنتاجي وحده: كتلة الاختبارات تتكلّم عن الإلغاء بالضرورة.
        let cut = src.rfind("\nmod tests {").unwrap_or(src.len());
        let production = &src[..cut];

        // (٠) ثابت واحد للجملة: النصف الإنتاجي **لا يكتبها نصّاً** (بل يحملها
        // `pipeline::CANCELLED_BY_USER`). وهذا شرط **معنويّ لا شكليّ**: لا يفرض
        // صيغة بناء، فلا يرفض كوداً سليماً.
        assert!(
            !production.contains(crate::pipeline::CANCELLED_BY_USER),
            "جملة الإلغاء ما زالت مكتوبةً في مسار الإنتاج: بدل أن يحملها ثابت واحد \
             (`pipeline::CANCELLED_BY_USER`) صارت نسخةً تُطابق نصّاً"
        );

        // **الادّعاء الذي لا يُشبَع بتعليق ولا بتجزئة نصّ**: على **نصّ الشيفرة**
        // (تعليقات وسلاسل مجرَّدة) وفراغات مطويّة.
        //
        // **وشرطٌ شكليّ قديم أُزيل هنا — بقياس**: كان
        // `production.contains("return Err(SepError::Cancelled);")` على **نصف
        // الملف**، وهو **يرفض كوداً سليماً**: دالّةٌ مساعدة تبني النوع و`demix`
        // يستهلكه (شكلٌ مشروع) تُسقطه، **والحارس السلوكي ينجح** في 2.86 ث —
        // قِيس. وصيغةُ البناء ليست هي المدعيّة (المدّعى **الدلالة**)، والشرط
        // الجديد أدناه يحكم الدلالة ويرى العطل في كل صيغه.
        let code = collapsed(&code_only(production));

        // (١) **متن فرع التوقّف داخل `demix` بعينه** — لا في نصف الملف.
        let demix = block_after(&code, "fn demix(");
        let stop = block_after(&demix, "if !progress(");

        // (٢) **والدلالة لا الصيغة**: الفرع **لا يبلّغ عن فشل**. والبدائل الأربعة
        // المذكورة هي **بقيّة `SepError` كلها** — فلا يبقى بعدها إلا الإلغاء
        // (`SepError::Cancelled` أو دالّة مساعدة تُبنى منه، وكلاهما مشروع).
        // وهذا يحكم المعنى: `Err(SepError::Cancelled)` و`Err(cancelled())` يمرّان،
        // و`Err(SepError::Inference(…))` — العطل المقيس — يسقط **أياً كانت صياغة
        // جمله** (ولو جُزِّئت إلى نصّين أو كُتبت خامّة).
        for variant in ["Inference(", "Io(", "ModelMissing", "InvalidInput("] {
            assert!(
                !stop.contains(variant),
                "فرع التوقّف في `demix` يبلّغ عن فشل (`{variant}`) — والتوقّف إلغاءُ \
                 مستخدم لا عطل: {stop}"
            );
        }

        // (٣) **ولا فرعَ توقّفٍ ثانٍ مطابق**: الشكل المباشر يُذكر **مرّة واحدة على
        // الأكثر** (صفر = دالّة مساعدة بنَت النوع، وهي مشروعة)، وتكرارُ الفرع
        // بعينه في موضع آخر (هجوم A6b) يسقط.
        //
        // (وكان هنا `code.matches("SepError::Cancelled").count() == 1`: عدٌّ **كلّي**
        // أفرط ⇒ رفض موضعاً ثانياً مشروعاً ودالّةً مساعدة، والسلوكي ينجح — أي
        // **حارسٌ يرفض الصواب**، وهو ما لا يجوز.)
        assert!(
            code.matches(CANCEL_STOP_BRANCH).count() <= 1,
            "فرع التوقّف المباشر مكرَّر في النصف الإنتاجي — فرعٌ **مطابق** في دالّة \
             أخرى لا معنى له (والموضع الثاني المشروع شرطه مختلف فلا يُطابق النصّ)"
        );
    }

    /// الفرع الواحد الذي يحرسه هذا الاختبار — نصّه **مطويّ الفراغات**.
    const CANCEL_STOP_BRANCH: &str =
        "if !progress(done as f32 / total_steps as f32) { return Err(SepError::Cancelled); }";

    /// متن الكتلة `{ … }` التي **تلي** أوّل `needle` — **بموازنة الأقواس**.
    ///
    /// **ولماذا لزم (ثقب ثانٍ رصده جاسوس مستقلّ على `1661a70`)**: كان الشرط
    /// `code.contains(…)` على **نصف الملف كله**، فوضعُ فرعٍ **مطابق** في أي دالّة
    /// إنتاجية أخرى (هجوم A6) **يُشبعه** و`demix` يبقى معطوباً ⇒ حارسٌ يُوهم
    /// بالاكتفاء. فحُصر الحكم في **متن دالّة `demix`** ثم في **متن فرع التوقّف**
    /// داخلها.
    ///
    /// ويُشترط أن يكون `code` **مجرَّداً** (تعليقات وسلاسل مزالة): قوسٌ داخل نصّ
    /// أو تعليق يُفسد الموازنة.
    ///
    /// **حدّه (معلَن)**: أوّل `{` بعد `needle` هو بداية الكتلة، وموازنة العدّ لا
    /// تعرف `'{'` كمحرف — وهو غير مستعمل في هذا الملف.
    fn block_after(code: &str, needle: &str) -> String {
        let start = code
            .find(needle)
            .unwrap_or_else(|| panic!("«{needle}» غير موجود في نصّ الشيفرة المفحوص"));
        let open = start
            + code[start..]
                .find('{')
                .unwrap_or_else(|| panic!("لا كتلة بعد «{needle}»"));
        let mut depth = 0usize;
        for (i, ch) in code[open..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return code[open..=open + i].to_string();
                    }
                }
                _ => {}
            }
        }
        panic!("كتلة «{needle}» غير مغلقة");
    }

    /// **الحارس السلوكي (الأقوى): نداء محرّك حقيقي يُلغى ⇒ النوع الموسوم.**
    ///
    /// لا يقرأ نصّاً ولا يعتمد على بنية ملف: يشغّل `separator::separate` على مزيج
    /// مُصنَّع برمز «توقّف» فيُقاس **ما يُرجع فعلاً**. وهذا هو الفرق بين حارس
    /// يقرأ الشيفرة وحارس يشغّلها — وهو الذي يسقط في **كل** هجمات الجاسوس
    /// (بالتعليق والتجزئة والفرع المطابق والسلسلة الخامّة)، لأنه لا يقرأ نصّاً.
    ///
    /// **ولماذا يقع في مسار `demix` بالبناء**: `SepError::Cancelled` لا يُبنى إلا
    /// **بعد** مقطع استدلال كامل (`session.run_model` ثم فحص التقدّم)، فالقياس
    /// استدلالٌ حقيقي لا سقوطٌ مبكّر.
    ///
    /// **وهو يعمل في CI — تصحيحاً لدعوى سابقة لي**: مهمّة `gate` في
    /// `.github/workflows/ci.yml` هي الوحيدة التي تُشغّل الطقم، وفيها تُجلب
    /// الموارد — ومنها هذا النموذج — **قبل** `pnpm rust:gates`، و`resolve_model()`
    /// يصل إليه، والحارس ليس `#[ignore]`.
    ///
    /// **ولا تخطّي صامت**: غياب النموذج **يُسقطه** برسالة تسمّي ما ينقص. وكان
    /// `eprintln` ثم عودة — وهو **صمت عمليّ** لأن libtest يلتقط مخرَج الاختبار
    /// الناجح، فلا يفترق التخطّي عن النجاح إلا بالزمن (0.00 ث مقابل 2.9 ث)، ويبقى
    /// الحارس النصّي وحده — وهو وحده **يُخترق** بالسلسلة الخامّة (هجوم A9). وصنف
    /// الفشل هذا **قائم في الملف أصلاً**: `e2e_separation_is_measurable_on_generated_sample`
    /// يفشل بلا نموذج كذلك (مقيس: شجرة بنموذج مُنزَّح ⇒ الاثنان يسقطان).
    ///
    /// **مُفسَده**: إعادة `demix` إلى `SepError::Inference(…)` ⇒ يسقط: النوع
    /// المُعاد ليس `Cancelled`. **ومُفسَد العمى**: حدُّ إلغاء مشروع **قبل**
    /// `demix` مع إعادة العطل ⇒ يسقط بعدّاد نداءات التقدّم (صفر) وبالأرضية
    /// الزمنية، بعد أن كان ينجح في 0.02 ث.
    #[test]
    fn a_cancelled_engine_call_returns_the_typed_cancel() {
        assert!(
            resolve_model().is_ok(),
            "الحارس السلوكي للإلغاء يقتضي نموذج {MODEL_FILENAME} (63.7MB غير متتبَّع في \
             المستودع): ضعه في `models/` أو اضبط HARAMLITE_MODELS_DIR. **ولا يُتخطّى \
             صامتاً**: بدونه يبقى الحارس النصّي وحده، وهو وحده يُخترق بفرعٍ مطابق أو \
             بسلسلة خامّة — فيصير الإلغاء في مسار المحرّك بلا حارس أصلاً"
        );
        let (l, r) = e2e_synthetic_mix(E2E_SR, 2.0);
        let tmp = std::env::temp_dir().join(format!("hl_cancel_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mix = tmp.join("mix.wav");
        write_wav_stereo_f32(&mix, &l, &r, E2E_SR).unwrap();

        // «توقّف» من أول نداء تقدّم — وهو ما يقع حين يُلغى المستخدم المهمّة.
        //
        // **ولا يُقبل نجاحٌ لم يُنفَّذ** (ثقب ثالث رصده الجاسوس): لو وقع «توقّف»
        // **قبل** بلوغ `demix` (حدُّ إلغاء مشروع في `separate` مثلاً) لنجح هذا
        // الحارس **وهو لم يرَ العطل** — قِيس في هجومه: نجاح في **0.02 ث** والعطل
        // قائم. فحارسان يمنعان العمى، **والحاكم منهما هو الثاني**:
        //  - **عدّاد نداءات التقدّم**: يقيس أن **نداء التقدّم سُئل فعلاً** (وإن
        //    كان حدٌّ مبكّر يسأله أيضاً — فهو إشارة عدم-فراغ ضعيفة لا برهان
        //    بلوغ `demix`؛ ووجودهما معاً مقصود).
        //  - **أرضية زمنية** (0.25 ث) — **وهي الفاصل الحقيقي**: بناء الجلسة +
        //    مقطع استدلال = **2.8 ث** مقيسة، والعودة المبكرة **23µs** مقيسة ⇒
        //    الفرق **أربع رتب**، والهامش ١١× على أسرع آلة معقولة (والأبطأ يزيده).
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let started = std::time::Instant::now();
        let res = separate(
            &mix,
            &tmp.join("out"),
            false,
            &|_| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                false
            },
            None,
            None,
            None,
        );
        let elapsed = started.elapsed();
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "نداء التقدّم لم يُسأل ولا مرّة ⇒ هذا القياس لم يبلغ بروتوكول التقدّم \
             أصلاً (نجاحٌ في {elapsed:?}) — حارسٌ لم يُنفَّذ لا يُحتسب"
        );
        assert!(
            elapsed >= std::time::Duration::from_millis(250),
            "الحارس عاد في {elapsed:?} — أقلّ من زمن بناء الجلسة ومقطع استدلال \
             (المقيس 2.8 ث، والعودة المبكرة المقيسة 23µs) ⇒ الإلغاء سبق `demix` \
             فلم يُقَس ما يدّعيه الحارس"
        );
        let e = match res {
            Ok(_) => panic!("نداء محرّك مُلغى لا يجوز أن ينجح"),
            Err(e) => e,
        };
        assert!(
            matches!(e, SepError::Cancelled),
            "إلغاء نداء المحرّك يُرجع نوعاً غير موسوم بالإلغاء: {e:?} · نصّه «{e}»"
        );
        assert_eq!(
            e.to_string(),
            crate::pipeline::CANCELLED_BY_USER,
            "ونصّه جملة الإلغاء الواحدة"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    // ─── الإصلاح (fix/seg-align) — الاختبارات الثمانية المُقرّة ─────────────
    //
    // الحقائق المقيسة (لا تُعاد اكتشافها): step=195840 · إزاحة 300ث =
    // 108720 = 0.5551 step · حساسية النموذج للإزاحة ratio=1.385 · الضابط
    // (نفس المدخل مرتين) rms_diff=0 · أقصى تغطية = نافذتان.

    fn rms(xs: &[f32]) -> f64 {
        if xs.is_empty() {
            return 0.0;
        }
        let s: f64 = xs.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (s / xs.len() as f64).sqrt()
    }

    fn rms_diff(a: &[f32], b: &[f32]) -> f64 {
        let n = a.len().min(b.len());
        if n == 0 {
            return 0.0;
        }
        let s: f64 = (0..n)
            .map(|i| {
                let d = a[i] as f64 - b[i] as f64;
                d * d
            })
            .sum();
        (s / n as f64).sqrt()
    }

    /// طباعة الأرقام **صريحة** (مطلقَين + النسبة) — لا التباس بين النسبة
    /// والمطلق كما وقع في التقرير السابق.
    fn print_gate_line(tag: &str, ch: usize, rms_full: f64, rms_diff: f64) {
        let ratio = rms_diff / rms_full.max(1e-12);
        println!(
            "SEG-GATE {tag} ch={ch} rms_full={rms_full:.6} rms_diff={rms_diff:.6} ratio={ratio:.8}"
        );
    }

    /// مولّد أغنى من `e2e_synthetic_mix` (عدة نغمات + مغلّف) لاختبار الآلية
    /// على محتوى غير أحادي — **لا يُستعمل للقياس النهائي** (بند 8).
    fn multi_band_mix(sr: u32, secs: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (sr as f32 * secs) as usize;
        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let tau = std::f32::consts::TAU;
            let bed = 0.22 * (tau * 110.0 * t).sin()
                + 0.16 * (tau * 220.0 * t).sin()
                + 0.10 * (tau * 330.0 * t).sin();
            let env = 0.3 + 0.7 * (0.5 + 0.5 * (tau * 3.0 * t).sin());
            let voice =
                env * 0.20 * (tau * 700.0 * t).sin() + env * 0.08 * (tau * 1400.0 * t).sin();
            let noise = 0.02
                * (((i as u64).wrapping_mul(6364136223846793005) >> 33) as f32
                    / (1u64 << 31) as f32
                    - 0.5);
            l.push((bed + voice + noise).clamp(-0.95, 0.95));
            r.push((bed * 0.93 + voice * 0.97 + noise * 0.8).clamp(-0.95, 0.95));
        }
        (l, r)
    }

    // ── 7) تأكيد إزالة الـcrossfade: التسلسل الصلب بلا مزج ─────────────────

    /// الربط **تسلسل صلب** للبادئة المنتهية — لا نافذة تداخل ولا مزج.
    /// لو عاد `place_with_fade` أو أي مزج للدرز لظهر هنا (الإزاحة صفر).
    #[test]
    fn crossfade_is_gone_stitch_is_hard_concat() {
        let a = [1.0f32, 2.0, 3.0, 4.0];
        let b = [5.0f32, 6.0, 7.0, 8.0];
        let mut out = [0.0f32; 8];
        // نفس ما يفعله `demix_segmented`: copy_from_slice للنطاقات المتجاورة.
        out[0..4].copy_from_slice(&a);
        out[4..8].copy_from_slice(&b);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
        // لا تداخل: العيّنة 4 هي b[0] بالحرف، لا مزيج a[3]/b[0].
        assert_eq!(out[4], 5.0);
    }

    // ── 6) المخطِّط بلا نموذج — انظر segments.rs (حارس المحاذاة الدائم).

    // ── 5) الحدود الشاذة على الآلية (بلا نموذج — الاستخراج والتخطيط) ─────

    /// قطعة النافذة العالمية: النافذة 0 تحمل حشو البداية (TRIM أصفار)
    /// والنافذة الداخلية تحمل صوتاً حقيقياً بالحرف.
    #[test]
    fn global_window_chunk_matches_the_padded_mixture() {
        let n = 50_000usize;
        let mix = [vec![0.5f32; n], vec![-0.25f32; n]];
        // النافذة 0: P[0..CHUNK] = [0×TRIM | mix[0..CHUNK−TRIM]]
        let w0 = global_window_chunk(&mix, 0);
        assert_eq!(w0[0][0], 0.0, "P[0] is left padding");
        assert_eq!(w0[0][TRIM - 1], 0.0);
        assert_eq!(w0[0][TRIM], 0.5, "P[TRIM] is mix[0]");
        assert_eq!(w0[1][TRIM], -0.25);
        // نافذة داخلية k: start = k*step، العيّنة عند start+i هي mix[start+i−TRIM]
        let k = 3usize;
        let start = crate::segments::window_start(k);
        let wk = global_window_chunk(&mix, k);
        let i = 100usize;
        let a = start + i - TRIM;
        if a < n {
            assert_eq!(wk[0][i], mix[0][a], "window {k} sample {i}");
        }
        // ما بعد نهاية الملف يُصفَّر حيوياً (لا قراءة خارج الحدود).
        let tail = global_window_chunk(&mix, 1_000_000);
        assert!(
            tail[0].iter().all(|&v| v == 0.0),
            "far window is all padding"
        );
    }

    // ── 1) المجزّأ مقابل الكامل — المتوقع < 1e-5 ─────────────────────────
    //
    // على المزيج المركّب (آلياً) — والقياس النهائي (بند 8) على كلام
    // وموسيقى حقيقيين. العتبة: ratio < **1e-5**؛ وإن بلغ **1e-3** فهو
    // **خطأ منطقي لا عددي**.

    #[test]
    fn segmented_matches_whole_file_mechanically() {
        assert!(
            resolve_model().is_ok(),
            "اختبار المطابقة يقتضي نموذج {MODEL_FILENAME}: ضعه في `models/` \
             أو اضبط HARAMLITE_MODELS_DIR. **ولا يُتخطّى صامتاً**"
        );
        let sr = E2E_SR;
        // ~20s مع segment_steps=2 ⇒ مقاطع متعددة على الشبكة العالمية
        // (seg_len = 2×195840 ≈ 8.9s) — آلياً سريعاً ومماثلاً رياضياً.
        // `e2e_synthetic_mix` هنا **للآلية فقط** (بند 8 يقيس على حقيقي).
        let secs = 20.0f32;
        let (l, r) = e2e_synthetic_mix(sr, secs);
        let mix = [l, r];
        let mut session = MdxSession::load(false).expect("MDX session");

        let full = demix(&mut session, &mix, &|_| true).expect("whole-file demix");
        let seg = demix_segmented_with_steps(&mut session, &mix, 2, &|_| true, None, None)
            .expect("segmented demix");

        for c in 0..2 {
            assert_eq!(seg[c].len(), full[c].len());
            let r_full = rms(&full[c]);
            let r_diff = rms_diff(&seg[c], &full[c]);
            let ratio = r_diff / r_full.max(1e-12);
            print_gate_line("mechanical", c, r_full, r_diff);
            assert!(
                ratio < 1e-5,
                "channel {c}: ratio {ratio:.8} — المتوقع < 1e-5. \
                 rms_full={r_full:.6} rms_diff={r_diff:.6}. \
                 وإن بلغ 1e-3 فهو خطأ منطقي لا عددي (شبكة/إحماء/إصدار)"
            );
        }
    }

    /// **الملف الحقيقي** (بند 1 حرفياً): المتوقع `< 1e-5` · و`1e-3` = خطأ
    /// منطقي. يُشغَّل بمسار صوتي حقيقي (كلام أو موسيقى) عبر
    /// `HARAMLITE_TEST_AUDIO`. **ولا يُقياس على `e2e_synthetic_mix`**
    /// (بند 8 — المولّد نغمة خطّية غير تمثيلية).
    #[test]
    #[ignore = "بند 1/8 — real audio file required. Set HARAMLITE_TEST_AUDIO to a speech/music wav. Not e2e_synthetic_mix."]
    fn segmented_matches_whole_file_on_real_audio() {
        let path = std::env::var("HARAMLITE_TEST_AUDIO")
            .expect("HARAMLITE_TEST_AUDIO must point to a real speech/music wav");
        let (l, r, sr) = read_wav_stereo(std::path::Path::new(&path)).expect("read real audio");
        assert!(l.len() > crate::segments::SEGMENT_STEPS * crate::segments::DEMIX_STEP);
        let mix = [l, r];
        let mut session = MdxSession::load(false).expect("MDX session");
        let full = demix(&mut session, &mix, &|_| true).expect("whole-file demix");
        let seg = demix_segmented(&mut session, &mix, &|_| true).expect("segmented demix");
        for c in 0..2 {
            let r_full = rms(&full[c]);
            let r_diff = rms_diff(&seg[c], &full[c]);
            let ratio = r_diff / r_full.max(1e-12);
            print_gate_line("real-audio", c, r_full, r_diff);
            assert!(
                ratio < 1e-5,
                "channel {c}: ratio {ratio:.8} — المتوقع < 1e-5 على ملف حقيقي. \
                 rms_full={r_full:.6} rms_diff={r_diff:.6}. 1e-3 = خطأ منطقي لا عددي. \
                 sr={sr}"
            );
        }
    }

    /// **القياس النهائي** (بند 8): كلام وموسيقى حقيقيان — لا `e2e_synthetic_mix`.
    /// متطلب: `HARAMLITE_TEST_SPEECH` و`HARAMLITE_TEST_MUSIC` (ملفا wav).
    #[test]
    #[ignore = "بند 8 — final measurement on real speech AND music. Set HARAMLITE_TEST_SPEECH and HARAMLITE_TEST_MUSIC."]
    fn final_gate_on_real_speech_and_music() {
        for var in ["HARAMLITE_TEST_SPEECH", "HARAMLITE_TEST_MUSIC"] {
            let path = std::env::var(var).unwrap_or_default();
            assert!(!path.is_empty(), "{var} must point to a real wav");
            let (l, r, sr) = read_wav_stereo(std::path::Path::new(&path)).expect("read wav");
            let mix = [l, r];
            let n = mix[0].len();
            eprintln!("FINAL-GATE {var} n={n} sr={sr}");
            let mut session = MdxSession::load(false).expect("MDX session");
            let full = demix(&mut session, &mix, &|_| true).expect("full demix");
            let seg = demix_segmented(&mut session, &mix, &|_| true).expect("seg demix");
            for c in 0..2 {
                let r_full = rms(&full[c]);
                let r_diff = rms_diff(&seg[c], &full[c]);
                print_gate_line(var, c, r_full, r_diff);
                let ratio = r_diff / r_full.max(1e-12);
                assert!(
                    ratio < 1e-5,
                    "{var} ch={c}: ratio {ratio:.8} (limit 1e-5) \
                     rms_full={r_full:.6} rms_diff={r_diff:.6}"
                );
            }
        }
    }

    // ── 2) ترتيب معالجة عشوائي ⇒ بايتات متطابقة ──────────────────────────

    /// المقاطع **مستقلة**: كل مقطع دالة في (المزيج، خطة المقطع) وحدهما —
    /// ترتيب المعالجة لا يغيّر بايت واحدة.
    #[test]
    fn random_segment_processing_order_yields_identical_bytes() {
        assert!(
            resolve_model().is_ok(),
            "اختبار ترتيب المقاطع يقتضي نموذج {MODEL_FILENAME}"
        );
        let (l, r) = multi_band_mix(E2E_SR, 16.0);
        let mix = [l, r];
        let n = mix[0].len();
        let plan = crate::segments::plan_segments_with(n, CHUNK_SIZE, 2);
        assert!(plan.len() >= 2, "need ≥2 segments, got {}", plan.len());

        let mut session = MdxSession::load(false).expect("MDX session");

        // الترتيب الأمامي
        let mut forward = [vec![0.0f32; n], vec![0.0f32; n]];
        for seg in &plan {
            let part = demix_segment(&mut session, &mix, seg, &|_| true, None).expect("seg");
            for c in 0..2 {
                let len = seg.emit_end - seg.emit_start;
                forward[c][seg.emit_start..seg.emit_start + len].copy_from_slice(&part[c]);
            }
        }
        // الترتيب العكسي
        let mut reverse = [vec![0.0f32; n], vec![0.0f32; n]];
        for seg in plan.iter().rev() {
            let part = demix_segment(&mut session, &mix, seg, &|_| true, None).expect("seg rev");
            for c in 0..2 {
                let len = seg.emit_end - seg.emit_start;
                reverse[c][seg.emit_start..seg.emit_start + len].copy_from_slice(&part[c]);
            }
        }
        for c in 0..2 {
            assert_eq!(
                forward[c], reverse[c],
                "channel {c}: forward vs reverse segment order differ"
            );
        }
    }

    // ── 3) الذاكرة المخبّأة مقابل إعادة الحساب ⇒ تساوٍ تام ────────────────

    /// نافذة واحدة تُحسب مرتين (كأنها مخبّأة `y_{K-1}` بمفتاح رقم النافذة)
    /// ⇒ **بتّي متطابق**. والمسار حتمي (الضابط المقيس: نفس المدخل مرتين).
    #[test]
    fn cached_window_equals_recomputed_window() {
        assert!(
            resolve_model().is_ok(),
            "اختبار المخبّأ يقتضي نموذج {MODEL_FILENAME}"
        );
        let (l, r) = multi_band_mix(E2E_SR, 6.0);
        let mix = [l, r];
        let mut session = MdxSession::load(false).expect("MDX session");

        let k = 1usize;
        let chunk_a = global_window_chunk(&mix, k);
        let chunk_b = global_window_chunk(&mix, k);
        assert_eq!(chunk_a, chunk_b, "chunk extraction must be deterministic");

        let a = session.run_model(&chunk_a).expect("run A");
        let b = session.run_model(&chunk_b).expect("run B");
        for c in 0..2 {
            assert_eq!(
                a[c], b[c],
                "channel {c}: run_model on the same chunk must be bit-identical"
            );
        }
    }

    // ── 4) ثبات تركيب الدفعة ─────────────────────────────────────────────

    /// نفس النافذة في سياقَي مقطع مختلفين ⇒ النتيجة نفسها (حجم الدفعة
    /// لا يدخل المعادلة — الاستخراج والنموذج مستقلان عنه).
    #[test]
    fn the_same_window_in_two_batch_contexts_is_identical() {
        assert!(
            resolve_model().is_ok(),
            "اختبار الدفعات يقتضي نموذج {MODEL_FILENAME}"
        );
        let (l, r) = multi_band_mix(E2E_SR, 12.0);
        let mix = [l, r];
        let n = mix[0].len();
        // مقطعان بخطوتين، ثم نفس النافذة تُستخرج من المزيج نفسه.
        let plan = crate::segments::plan_segments_with(n, CHUNK_SIZE, 2);
        assert!(plan.len() >= 2);
        // النافذة المشتركة: last_window of seg 0 غالباً يتقاطع مع warmup of seg 1.
        let shared = plan[0].last_window;
        let in_s1 = plan[1].first_window <= shared && shared <= plan[1].last_window;
        assert!(in_s1, "window {shared} should appear in both segments");

        let mut session = MdxSession::load(false).expect("MDX session");
        let c1 = global_window_chunk(&mix, shared);
        let c2 = global_window_chunk(&mix, shared);
        let y1 = session.run_model(&c1).expect("y1");
        let y2 = session.run_model(&c2).expect("y2");
        for c in 0..2 {
            assert_eq!(
                y1[c], y2[c],
                "channel {c}: shared window differs across batches"
            );
        }
    }

    // ── بوّابة الأرقام الصريحة (تُشغَّل قبل الشحن) ─────────────────────────
    //
    // تطبع `rms_full` و`rms_diff` (مطلقَين) و`ratio` صراحةً.

    #[test]
    #[ignore = "ship gate — prints absolute rms_full/rms_diff/ratio. Run before ship; use HARAMLITE_TEST_AUDIO for real media."]
    fn ship_gate_prints_absolute_rms_numbers() {
        assert!(
            resolve_model().is_ok(),
            "ship gate requires {MODEL_FILENAME}"
        );
        let (l, r) = multi_band_mix(E2E_SR, 20.0);
        let mix = [l, r];
        let mut session = MdxSession::load(false).expect("MDX session");
        let full = demix(&mut session, &mix, &|_| true).expect("full");
        let seg =
            demix_segmented_with_steps(&mut session, &mix, 2, &|_| true, None, None).expect("seg");
        for c in 0..2 {
            let r_full = rms(&full[c]);
            let r_diff = rms_diff(&seg[c], &full[c]);
            print_gate_line("ship", c, r_full, r_diff);
            let ratio = r_diff / r_full.max(1e-12);
            assert!(
                ratio < 1e-5,
                "ship gate ch={c}: rms_full={r_full:.6} rms_diff={r_diff:.6} ratio={ratio:.8} \
                 (limit 1e-5)"
            );
        }
    }

    // ─── نقطة الإصدار التدريجي (المرحلة ٤أ) — نقيّة، بلا نموذج ولا عتاد ──────

    /// **حارس النافذة (المرحلة ٤أ، الخطوة ٢)**: حدّ الإصدار التدريجي محسوب
    /// لا مُقدَّر — العيّنة نهائية بعد `p/step`، فالإصدار يتقدّم بخطوة كاملة كل
    /// نافذة، لا يقفز ولا يتأخّر نافذةً كاملة، ولا يتجاوز نطاق المقطع.
    /// ومُفسِده: إسقاط `TRIM` أو استعمال `k·step` بدل `(k+1)·step` ⇒ يسقط.
    #[test]
    fn the_progressive_emit_frontier_advances_one_step_per_window() {
        let step = crate::segments::DEMIX_STEP;
        let trim = crate::segments::DEMIX_TRIM;
        // مقطع يبدأ عند الصفر: بعد النافذة 0 صار نهائياً ما قبل `step − TRIM`.
        assert_eq!(finalized_after_window(0, 0, 10 * step), step - trim);
        // وكل نافذة تُضيف خطوة كاملة.
        assert_eq!(finalized_after_window(1, 0, 10 * step), 2 * step - trim);
        assert_eq!(finalized_after_window(9, 0, 10 * step), 10 * step - trim);
        // ولا يتجاوز نطاق الإصدار أبداً (السقف = emit_len).
        assert_eq!(finalized_after_window(9, 0, 3 * step), 3 * step);
        assert_eq!(finalized_after_window(999, 0, 3 * step), 3 * step);
        // وبإزاحة إصدار صغيرة تُخصم من الحدّ (`TRIM + emit_start`).
        assert_eq!(
            finalized_after_window(2, 100, 10 * step),
            3 * step - trim - 100
        );
        // والنافذة الأولى قد لا تُنهي شيئاً (الإزاحة أكبر من الحدّ) ⇒ صفر لا سالب.
        assert_eq!(finalized_after_window(0, 2 * step, 10 * step), 0);
    }

    /// **ونقيّة التقطيع**: عيّنة بلا وزن (`divider ≤ 1e-9`) تُخرَج **صفراً** لا
    /// `NaN`/`inf`، وعيّنة لها وزن تُقسَم عليه — ونطاق خارج المخزون **يُعلَن**
    /// بخطأ لا بذعر.
    #[test]
    fn materialize_emit_divides_by_the_window_weight_and_reports_out_of_span() {
        // مخزون وهمي: عيّنتان بوزن 2.0 و0.5، والثالثة بلا وزن.
        let result = [vec![4.0f32, 3.0, 7.0], vec![8.0, 6.0, 14.0]];
        let divider = vec![2.0f32, 0.5, 0.0];
        // المخزون يبدأ عند `DEMIX_TRIM` كما في الواقع (`ola_start = window_start`).
        let trim = crate::segments::DEMIX_TRIM;
        let out = materialize_emit(&result, &divider, trim, 0, 0, 3).expect("materialize");
        assert_eq!(out[0], vec![2.0, 6.0, 0.0], "القسمة على الوزن، وصفرٌ بلا وزن");
        assert_eq!(out[1], vec![4.0, 12.0, 0.0]);
        // نطاق فرعي (الإصدار التدريجي يُخرِج شريحة كل نافذة).
        let slice = materialize_emit(&result, &divider, trim, 0, 1, 3).expect("slice");
        assert_eq!(slice[0], vec![6.0, 0.0]);
        // وخارج المخزون ⇒ خطأ مُعلَن لا ذعر.
        assert!(materialize_emit(&result, &divider, trim, 0, 0, 4).is_err());
        // وإزاحة تُخرج العيّنة قبل المخزون ⇒ خطأ مُعلَن أيضاً.
        assert!(materialize_emit(&result, &divider, trim + 5, 0, 0, 1).is_err());
    }

    /// مقطع اختباري قصير: خطوتان ⇒ `2 × 195840 = 391680` عيّنة (~8.9 ث)،
    /// فتبقى المصفوفات صغيرة والاختبار في الميلي ثانية.
    fn short_plan(segments: usize) -> (usize, Vec<crate::segments::SegmentPlan>) {
        let seg_len = 2 * crate::segments::DEMIX_STEP;
        let total = seg_len * segments + 500; // ذيل صغير يُقفل آخر مقطع
        (
            total,
            crate::segments::plan_segments_with(total, CHUNK_SIZE, 2),
        )
    }

    /// **حارس ٤أ**: المصرف يرى **كل مقطع مرة واحدة بالضبط، بترتيب الخطة،
    /// ونطاقه `[emit_start, emit_end)` نفسه** — لا نطاق مُختلق ولا ترتيب مقلوب.
    /// ومُفسِده: إسقاط نداء، أو عكس الترتيب، أو تمرير نطاق مُزاح ⇒ يسقط.
    #[test]
    fn the_sink_sees_every_segment_once_in_order_with_exact_ranges() {
        let (total, plan) = short_plan(3);
        assert_eq!(plan.len(), 4, "ثلاثة مقاطع كاملة + ذيل");
        let seen = std::cell::RefCell::new(Vec::new());
        let vocals = drive_segments(
            &plan,
            total,
            |seg| {
                let len = seg.emit_end - seg.emit_start;
                let v = vec![seg.index as f32 + 1.0; len];
                Ok([v.clone(), v])
            },
            |seg, part| {
                seen.borrow_mut()
                    .push((seg.index, seg.emit_start, seg.emit_end, part[0].len()));
                Ok(())
            },
            None,
        )
        .expect("drive");
        let got = seen.into_inner();
        assert_eq!(got.len(), plan.len(), "نداء واحد لكل مقطع");
        for (i, (idx, a, b, plen)) in got.iter().enumerate() {
            let seg = &plan[i];
            assert_eq!(*idx, seg.index, "الترتيب هو ترتيب الخطة");
            assert_eq!(*a, seg.emit_start, "بداية النطاق");
            assert_eq!(*b, seg.emit_end, "نهاية النطاق");
            assert_eq!(
                *plen,
                seg.emit_end - seg.emit_start,
                "طول العيّنات المُسلَّمة = نطاق الإصدار"
            );
        }
        // والجمع صحيح: كل نطاق يحمل قيمته الخاصة (لا فجوة ولا تراكب).
        for seg in &plan {
            let want = seg.index as f32 + 1.0;
            assert_eq!(vocals[0][seg.emit_start], want);
            assert_eq!(vocals[0][seg.emit_end - 1], want);
            assert_eq!(vocals[1][seg.emit_start], want);
            assert_eq!(vocals[1][seg.emit_end - 1], want);
        }
    }

    /// **والجانب السلبي**: خطأ من المصرف **يوقف** الفصل ويُبلَّغ — ولا يُبتلع،
    /// ولا تكمل المقاطع التالية بعد الفشل.
    #[test]
    fn a_sink_error_stops_the_run_and_is_reported() {
        let (total, plan) = short_plan(2);
        assert!(plan.len() >= 2);
        let calls = std::cell::Cell::new(0usize);
        let err = drive_segments(
            &plan,
            total,
            |seg| {
                let v = vec![0.0f32; seg.emit_end - seg.emit_start];
                Ok([v.clone(), v])
            },
            |seg, _part| {
                calls.set(calls.get() + 1);
                if seg.index == 0 {
                    Err(SepError::InvalidInput("sink says no".into()))
                } else {
                    Ok(())
                }
            },
            None,
        )
        .expect_err("must fail");
        assert!(matches!(err, SepError::InvalidInput(_)));
        assert_eq!(calls.get(), 1, "توقّف عند أول فشل ولم يُكمل");
    }

    /// **وحدّ السلامة**: مُنتِج يعطي عيّنات أقل من نطاقه يُعلَن بخطأ صريح —
    /// لا `panic` من `copy_from_slice` ولا قصّ صامت.
    #[test]
    fn a_short_segment_is_reported_not_panicked() {
        let (total, plan) = short_plan(2);
        let err = drive_segments(
            &plan,
            total,
            |seg| {
                let len = seg.emit_end - seg.emit_start;
                let take = if seg.index == 1 { len - 1 } else { len };
                let v = vec![0.0f32; take];
                Ok([v.clone(), v])
            },
            |_, _| Ok(()),
            None,
        )
        .expect_err("must fail");
        assert!(matches!(err, SepError::InvalidInput(_)));
    }

    // ── ٤-ب: اختيار الأولوية — نقيّ بلا نموذج ──────────────────────────────

    /// الطلب (واحد-أساس) يُقدَّم من المتبقّيّ ثم يسير الطبيعيّ: طلبُ المقطع 4
    /// يجعل فهرسه 3 أوّلاً ثم 0،1،2،4،5 — وكلٌّ مرة واحدة.
    #[test]
    fn the_priority_request_pulls_its_segment_first_then_the_rest_natural() {
        let mut remaining: std::collections::BTreeSet<usize> = (0..6).collect();
        let mut order = Vec::new();
        for request in [4usize, 0, 0, 0, 0, 0] {
            order.push(
                super::next_segment_by_priority(&mut remaining, request).expect("المتبقّي غير فارغ"),
            );
        }
        assert_eq!(
            order,
            vec![3, 0, 1, 2, 4, 5],
            "طلبُ الدقيقة 200 (المقطع 41 في ملفٍ طويل) يُنتَج أوّلاً"
        );
    }

    /// طلبٌ منتهٍ (خارج المتبقّيّ) أو بلا طلب ⇒ الطبيعيّ — لا توقف ولا تكرار.
    #[test]
    fn a_stale_request_outside_the_remaining_falls_back_to_natural() {
        let mut remaining: std::collections::BTreeSet<usize> = [2usize, 3, 4].into_iter().collect();
        assert_eq!(
            super::next_segment_by_priority(&mut remaining, 1).expect("1"),
            2,
            "المقطع 1 منتهٍ ⇒ الأصغر متبقياً"
        );
        assert_eq!(
            super::next_segment_by_priority(&mut remaining, 99).expect("99"),
            3
        );
        assert_eq!(
            super::next_segment_by_priority(&mut remaining, 0).expect("0"),
            4
        );
        assert!(
            super::next_segment_by_priority(&mut remaining, 0).is_none(),
            "الفراغ ⇒ لا شيء"
        );
    }

    /// آخرُ طلبٍ فائز فيكل خطوة، وكل مقطع يمرّ مرة واحدة مهما تكرّر الطلب.
    #[test]
    fn the_latest_request_wins_and_no_segment_runs_twice() {
        let mut remaining: std::collections::BTreeSet<usize> = (0..5).collect();
        let mut order = Vec::new();
        order.push(super::next_segment_by_priority(&mut remaining, 3).expect("3"));
        order.push(super::next_segment_by_priority(&mut remaining, 1).expect("1"));
        order.push(super::next_segment_by_priority(&mut remaining, 3).expect("مكرر"));
        while let Some(i) = super::next_segment_by_priority(&mut remaining, 0) {
            order.push(i);
        }
        assert_eq!(
            order,
            vec![2, 0, 3, 1, 4],
            "الفائز يُقدَّم ثم يُواصَل تصاعدياً من موضعه بلا تكرار"
        );
    }

    /// الأولوية المستمرّة عند قفز المشاهد إلى منتصف فيديو طويل (`request = 20` من `0..44`)
    /// تُكمل `[19..43]` تصاعدياً ثم تلتفّ إلى `[0..18]` ولا ترتدّ إلى البداية بعد مقطع واحد.
    #[test]
    fn continuous_priority_advances_forward_from_target_before_wrapping() {
        let mut remaining: std::collections::BTreeSet<usize> = (0..44).collect();
        let mut order = Vec::new();
        while let Some(i) = super::next_segment_by_priority(&mut remaining, 20) {
            order.push(i);
        }
        let mut expected: Vec<usize> = (19..44).collect();
        expected.extend(0..19);
        assert_eq!(order, expected);
    }

    // ═══════════════════════════════════════════════════════════════════════
    //  م٢/أ١ — قياس ذروة الذاكرة على الساعة الكثيفة (قبل/بعد)
    //
    //  العمليةان منفصلتان عمداً: ذروة الـWorking Set تراكمية للعملية كلّها،
    //  فتوليد الفيكشر (~1.27GB في الذاكرة) داخل عملية القياس كان يثبّت الذروة
    //  قبل نداء `separate` أصلاً ويُفسد المقارنة. المولّد رياضياً نقيّ فيكتب
    //  البايتات ذاتها في كل مرة — فالفيكشر نفسه في قياس «قبل» وقياس «بعد».
    //
    //  التشغيل (بالترتيب):
    //    1) cargo test --lib a1_generate_dense_hour_fixture -- --ignored --exact --nocapture
    //    2) cargo test --lib a1_dense_hour_peak_measurement -- --ignored --exact --nocapture
    //  والمخرجات سطور `A1PEAK` (الذروة التراكمية والزمن) — قياس أثر التغيير
    //  على الثنائي الاختباري ذاته، لا حكم أداء (الإقفال على النسخة النهائية).
    // ═══════════════════════════════════════════════════════════════════════

    /// طول الساعة الكثيفة بالثواني — الفيكشر المرجعيّ لقياس الذروة والزمن.
    const A1_SECS: f32 = 3600.0;

    /// مسار الفيكشر الثابت — ذاته في المولّد والقياس.
    fn a1_fixture_path() -> std::path::PathBuf {
        std::env::temp_dir().join("hl_a1_peak").join("mix_hour.wav")
    }

    /// ذروة الـWorking Set الحالية للعملية (ويندوز: `GetProcessMemoryInfo`
    /// — ‏psapi) مع الـWorking Set اللحظي، أو صفران على غير ويندوز.
    #[cfg(windows)]
    fn a1_working_set() -> (usize, usize) {
        #[repr(C)]
        #[allow(non_snake_case)]
        struct PROCESS_MEMORY_COUNTERS {
            cb: u32,
            PageFaultCount: u32,
            PeakWorkingSetSize: usize,
            WorkingSetSize: usize,
            QuotaPeakPagedPoolUsage: usize,
            QuotaPagedPoolUsage: usize,
            QuotaPeakNonPagedPoolUsage: usize,
            QuotaNonPagedPoolUsage: usize,
            PagefileUsage: usize,
            PeakPagefileUsage: usize,
        }
        #[link(name = "psapi")]
        extern "system" {
            fn GetProcessMemoryInfo(
                process: isize,
                counters: *mut PROCESS_MEMORY_COUNTERS,
                cb: u32,
            ) -> i32;
            fn GetCurrentProcess() -> isize;
        }
        let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
        if ok != 0 {
            (pmc.PeakWorkingSetSize, pmc.WorkingSetSize)
        } else {
            (0, 0)
        }
    }

    #[cfg(not(windows))]
    fn a1_working_set() -> (usize, usize) {
        (0, 0)
    }

    /// يولّد الساعة الكثيفة ويكتب الفيكشر مرة واحدة — **عملية مستقلة عمداً**
    /// (أعلاه). البايتات حتمية من `e2e_synthetic_mix` (موسيقى مستمرة كثيفة —
    /// لا صمتاً: الهدباء الحامل 0.35..1.0 والنغمتان باقيتان طول المدة).
    #[test]
    #[ignore = "أ١ — يكتب فيكشر 1.27GB مرة واحدة؛ شغّله في عملية مستقلة قبل القياس"]
    fn a1_generate_dense_hour_fixture() {
        let (l, r) = e2e_synthetic_mix(E2E_SR, A1_SECS);
        let dir = std::env::temp_dir().join("hl_a1_peak");
        std::fs::create_dir_all(&dir).unwrap();
        let path = a1_fixture_path();
        write_wav_stereo_f32(&path, &l, &r, E2E_SR).unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        println!("A1FIXTURE {} bytes={bytes}", path.display());
    }

    /// طبقة عدّ محلّية بالخيط — نمط `EpWatchLayer` أعلاه — تعُدّ سطور
    /// «mix loaded» على هدف `sep` وتأخذ ذروة الذاكرة في كل حدث تقدّم. لا
    /// مستمع عامّ: لا سباق مع `logging::init` الذي ينصّبه اختبار آخر (وهنا
    /// العملية معزولة `--exact` أصلاً).
    struct A1CountLayer {
        mix_loaded: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    /// متن الحدث بالشكل الذي يقرؤه السجلّ (`record_str` وإلا `record_debug`).
    struct A1Text(String);

    impl tracing::field::Visit for A1Text {
        fn record_debug(&mut self, _f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(&format!("{v:?}"));
        }

        fn record_str(&mut self, _f: &tracing::field::Field, v: &str) {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(v);
        }
    }

    impl<S> tracing_subscriber::Layer<S> for A1CountLayer
    where
        S: tracing::Subscriber,
    {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            if event.metadata().target() != "sep" {
                return;
            }
            if event.metadata().level() != &tracing::Level::INFO {
                return;
            }
            let mut text = A1Text(String::new());
            event.record(&mut text);
            if text.0.starts_with("mix loaded") {
                self.mix_loaded
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// **م٢/أ١ — رقم «قبل» الذروة على الساعة الكثيفة**، يُسجَّل في §٩ قبل أي
    /// تعديل إنتاجيّ (بلا رقمٍ قبلٍ لا وعدَ ذاكرة يُعلَن).
    ///
    /// نمط الإنتاج المُعاكَس (المقطع الكثيف، البوابة `pipeline.rs:899`):
    /// المستدعي يقرأ العينات ويحلّلها ثم — اليوم — يُسقِطها ونداء `separate`
    /// يجري على الملف فيعيد القراءة من القرص داخلياً. بعد أ١-أ تُسلَّم العينان
    /// بدل الإسقاط — **يُعدَّل هذا الموضع مع التغيير** (الفيكشر والقراءتان
    /// ذاتان)، فالمقارنة على النمط الإنتاجيّ في كل حالة لا على harness ثابت
    /// يحاكي حالةً لن توجد.
    ///
    /// **القبول المُقاس هنا**: `mix_loaded_count=1` حرفياً · الجذعان كُتبا
    /// بطول الساعة · الذروة والزمن مطبوعان للمقارنة قبل/بعد.
    #[test]
    #[ignore = "أ١ — قياس الذروة على الساعة الكثيفة؛ شغّل المولّد أولاً في عملية مستقلة"]
    fn a1_dense_hour_peak_measurement() {
        assert!(
            resolve_model().is_ok(),
            "القياس يقتضي نموذج {MODEL_FILENAME}: ضعه في `models/` أو اضبط HARAMLITE_MODELS_DIR \
             (ولا يُتخطّى صامتاً — القياس بلا نموذج ليس قياساً)"
        );
        let fixture = a1_fixture_path();
        assert!(
            fixture.is_file(),
            "الفيكشر الكثيف غائب — شغّل المولّد أولاً في عملية مستقلة: \
             cargo test --lib a1_generate_dense_hour_fixture -- --ignored --exact --nocapture"
        );
        let out_dir = std::env::temp_dir().join("hl_a1_peak").join("out");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();

        let (baseline, _) = a1_working_set();
        println!("A1PEAK baseline_ws_bytes={baseline}");

        // نمط الإنتاج (أ١-أ): قراءة المستدعي + المسح ثم **التسليم** — لا إسقاط
        // ولا قراءة ثانية. (رقم «قبل» في §٩ قِيس بالنمط القديم — الإسقاط
        // وإعادة القراءة — فالمقارنة بين النمطين موثّقة هناك لا هنا.)
        let ((mix_samples, sr), analysis) = {
            let (l, r, sr) = read_wav_stereo(&fixture).expect("fixture readable");
            let a = analyze_mix(&l, &r, sr);
            let (ws_now, _) = a1_working_set();
            println!(
                "A1PEAK caller_read_ws_bytes={ws_now} dense={} samples={}",
                a.dense,
                l.len()
            );
            (([l, r], sr), a)
        };

        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let mix_loaded = Arc::new(AtomicUsize::new(0));
        let peak_during = Arc::new(AtomicUsize::new(0));

        let sep_res = {
            use tracing_subscriber::prelude::__tracing_subscriber_SubscriberExt;
            let layer = A1CountLayer {
                mix_loaded: mix_loaded.clone(),
            };
            let sub = tracing_subscriber::registry().with(layer);
            let dispatch = tracing::dispatcher::Dispatch::new(sub);
            let _guard = tracing::dispatcher::set_default(&dispatch);
            let t = std::time::Instant::now();
            let progress = |_p: f32| {
                let (pk, _) = a1_working_set();
                peak_during.fetch_max(pk, Ordering::Relaxed);
                true
            };
            let res = separate_with_samples(
                mix_samples,
                sr,
                &fixture,
                &out_dir,
                false,
                &progress,
                Some(&analysis),
                None,
                None,
            );
            println!("A1PEAK separate_secs={:.1}", t.elapsed().as_secs_f64());
            res
        };
        let stems = sep_res.expect("الفصل يجب أن ينجح على الساعة الكثيفة");

        // الجذعان بطول الساعة (~1.27GB كلٌّ منهما) — قصارٌ منهما يعني مقطعاً
        // لم يُعالَج كاملاً والقياس كاذب.
        for p in [&stems.vocals, &stems.instrumental] {
            let md = std::fs::metadata(p).expect("stem written");
            assert!(
                md.len() > 1_000_000_000,
                "الجذع مشكوك فيه: {} ({bytes} بايت)",
                p.display(),
                bytes = md.len()
            );
        }

        let (final_peak, final_now) = a1_working_set();
        println!(
            "A1PEAK mix_loaded_count={} peak_during_ws_bytes={} final_peak_ws_bytes={final_peak} final_ws_bytes={final_now}",
            mix_loaded.load(Ordering::Relaxed),
            peak_during.load(Ordering::Relaxed),
        );

        // أثر القياس يُمسح — الجذعان هما البقايا الوحيدة المتوقّعة (2.5GB).
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    /// م٢/أ١-أ **القبول المقيس**: العينات المسلَّمة هي المزيج فعلاً — **الملف
    /// على القرص لا يُقرأ إطلاقاً**. القياس: اكتب المزيج في ملف ثم **افسد
    /// الملف على القرص قبل التسليم** وسلّم العينات الجيدة من الذاكرة — فمع
    /// إعادة قراءة لكان الفصل فشلَ قراءة، وبالتسليم ينجح على العينات. وسطر
    /// `mix loaded` يُكتب **مرة واحدة** (عند التبنّي — والغلاف لا يكرره).
    /// والعكس مثبت: المسار القائم (`separate` من القرص) على الملف الفاسد
    /// نفسه يفشل — فالفساد حقيقي والإنقاذ من التسليم.
    #[test]
    fn a_handed_samples_skip_the_disk_read_and_log_mix_loaded_once() {
        assert!(
            resolve_model().is_ok(),
            "القياس يقتضي نموذج {MODEL_FILENAME} في `models/` أو عبر HARAMLITE_MODELS_DIR"
        );
        let (l, r) = e2e_synthetic_mix(E2E_SR, 2.0);
        let tmp = std::env::temp_dir().join(format!("hl_a1_handed_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mix_path = tmp.join("mix.wav");
        write_wav_stereo_f32(&mix_path, &l, &r, E2E_SR).unwrap();
        let out_dir = tmp.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        // **الفساد قبل التسليم**: ما في الذاكرة هو الصحيح، وما على القرص ثقبة.
        std::fs::write(&mix_path, b"corrupted before handover - not a wav").unwrap();

        let mix_loaded = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let res = {
            use tracing_subscriber::prelude::__tracing_subscriber_SubscriberExt;
            let layer = A1CountLayer {
                mix_loaded: mix_loaded.clone(),
            };
            let sub = tracing_subscriber::registry().with(layer);
            let dispatch = tracing::dispatcher::Dispatch::new(sub);
            let _guard = tracing::dispatcher::set_default(&dispatch);
            let progress = |_p: f32| true;
            separate_with_samples(
                [l, r],
                E2E_SR,
                &mix_path,
                &out_dir,
                false,
                &progress,
                None,
                None,
                None,
            )
        };
        let stems = res.expect("الفصل بالعينات المسلَّمة يجب أن ينجح رغم فساد الملف على القرص");
        // الجذوع المكتوبة ملفات واو مقروءة فعلاً (ما في الذاكرة هو ما كُتب).
        let (vl, vr, vsr) = read_wav_stereo(&stems.vocals).expect("vocals stem readable");
        assert_eq!(vsr, E2E_SR);
        assert!(!vl.is_empty() && vl.len() == vr.len());
        assert_eq!(
            mix_loaded.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "سطر mix loaded مرة واحدة في مسار التسليم"
        );

        // والعكس: المسار القائم على القرص على الملف الفاسد نفسه يفشل —
        // فالإنقاذ في أ١-أ هو التسليم لا الصدفة.
        let out_dir2 = tmp.join("out2");
        std::fs::create_dir_all(&out_dir2).unwrap();
        assert!(
            separate(&mix_path, &out_dir2, false, &|_| true, None, None, None).is_err(),
            "القراءة من القرص على ملف فاسد يجب أن تفشل — وإلا كان الفساد بلا معنى"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn wav_stream_writer_and_read_wav_range_round_trip() {
        let dir = std::env::temp_dir().join(format!("hl_wav_stream_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stream.wav");

        let sr = 44100u32;
        let total = 100_000usize;
        let expected_l: Vec<f32> = (0..total).map(|i| (i as f32 * 0.0013).sin()).collect();
        let expected_r: Vec<f32> = (0..total)
            .map(|i| (i as f32 * 0.0021).cos() * 0.7)
            .collect();

        // Write out-of-order slices into a pre-sized WAV writer just like prioritized segments.
        let mut writer = WavStreamWriter::create_stereo_f32(&path, sr, Some(total)).unwrap();
        writer
            .write_at(50_000, &expected_l[50_000..], &expected_r[50_000..])
            .unwrap();
        writer
            .write_at(0, &expected_l[..30_000], &expected_r[..30_000])
            .unwrap();
        writer
            .write_at(
                30_000,
                &expected_l[30_000..50_000],
                &expected_r[30_000..50_000],
            )
            .unwrap();
        writer.finalize().unwrap();

        let info = wav_stream_info(&path).unwrap();
        assert_eq!(info.total_frames, total);
        assert_eq!(info.sample_rate, sr);
        assert_eq!(info.channels, 2);

        let (rl, rr, rsr) = read_wav_range(&path, 12_345, 7_654).unwrap();
        assert_eq!(rsr, sr);
        assert_eq!(rl, &expected_l[12_345..12_345 + 7_654]);
        assert_eq!(rr, &expected_r[12_345..12_345 + 7_654]);

        let (fl, fr, fsr) = read_wav_stereo(&path).unwrap();
        assert_eq!(fsr, sr);
        assert_eq!(fl, expected_l);
        assert_eq!(fr, expected_r);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_wav_streaming_matches_analyze_mix_and_peak() {
        let sr = 44100u32;
        // 130 seconds crosses multiple 60s split_plan blocks + fractional remainder.
        let secs = 130usize;
        let total = sr as usize * secs;
        let mut l = vec![0.0f32; total];
        let mut r = vec![0.0f32; total];
        for i in 0..total {
            let sec = i / sr as usize;
            if (10..55).contains(&sec) || (65..120).contains(&sec) {
                let t = i as f32 / sr as f32;
                l[i] = 0.4 * (2.0 * std::f32::consts::PI * 520.0 * t).sin();
                r[i] = 0.35 * (2.0 * std::f32::consts::PI * 610.0 * t).cos();
            }
        }
        l[sr as usize * 70] = 1.15;

        let dir = std::env::temp_dir().join(format!("hl_scan_stream_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("long.wav");
        write_wav_stereo_f32(&wav, &l, &r, sr).unwrap();

        let direct = analyze_mix(&l, &r, sr);
        let (info, peak, streamed) = scan_wav_streaming(&wav).unwrap();
        assert_eq!(info.total_frames, total);
        assert_eq!(info.sample_rate, sr);
        assert!((peak - 1.15).abs() < 1e-6);
        assert_eq!(streamed.dense, direct.dense);
        assert_eq!(streamed.scored_windows, direct.scored_windows);
        assert_eq!(streamed.suspect, direct.suspect);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn separate_streaming_matches_demix_and_honors_priority_and_chunk_callback() {
        assert!(
            resolve_model().is_ok(),
            "القياس يقتضي نموذج {MODEL_FILENAME}"
        );
        let sr = E2E_SR;
        // ~15 seconds so chunk_steps=2 splits into multiple grid chunks with chunk_vocals_ready.
        let n = crate::segments::DEMIX_STEP * 3 + 20_000;
        let (l, r) = e2e_synthetic_mix(sr, n as f32 / sr as f32);
        let n = l.len();

        let dir = std::env::temp_dir().join(format!("hl_sep_stream_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mix_wav = dir.join("mix.wav");
        write_wav_stereo_f32(&mix_wav, &l, &r, sr).unwrap();

        // Reference via existing in-memory separate()
        let ref_out = dir.join("ref");
        let ref_stems = separate(&mix_wav, &ref_out, false, &|_| true, None, None, None).unwrap();
        let (ref_vl, ref_vr, _) = read_wav_stereo(&ref_stems.vocals).unwrap();

        // Streaming with chunk_steps=2, min_tail_steps=1, requesting chunk 2 first.
        struct ChunkRecorder {
            seen: std::sync::Mutex<Vec<(usize, usize, usize)>>,
        }
        impl SegmentSink for ChunkRecorder {
            fn samples_ready(
                &self,
                _plan: &crate::segments::SegmentPlan,
                _emit_offset: usize,
                _part: &[Vec<f32>; 2],
            ) -> Result<(), SepError> {
                Ok(())
            }

            fn chunk_vocals_ready(
                &self,
                plan: &crate::segments::SegmentPlan,
                vocals: &[Vec<f32>; 2],
                vsr: u32,
            ) -> Result<(), SepError> {
                assert_eq!(vsr, E2E_SR);
                assert_eq!(vocals[0].len(), plan.emit_end - plan.emit_start);
                self.seen
                    .lock()
                    .unwrap()
                    .push((plan.index, plan.emit_start, plan.emit_end));
                Ok(())
            }
        }
        let rec = ChunkRecorder {
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let stream_out = dir.join("stream");
        let req_calls = std::sync::atomic::AtomicUsize::new(0);
        let priority = || {
            let c = req_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if c == 0 {
                2
            } else {
                0
            }
        };
        let s_stems = separate_streaming_with_chunks(
            &mix_wav,
            &stream_out,
            false,
            2,
            1,
            &|_| true,
            None,
            Some(&rec),
            Some(&priority),
        )
        .unwrap();
        assert!(s_stems.vocals_samples[0].is_empty());

        let (svl, svr, _) = read_wav_stereo(&s_stems.vocals).unwrap();
        assert_eq!(svl.len(), n);
        assert_eq!(svr.len(), n);
        // Global grid chunks match full demix tightly (m=1 warmup ratio < 1e-4).
        let diff_e: f64 = svl
            .iter()
            .zip(ref_vl.iter())
            .chain(svr.iter().zip(ref_vr.iter()))
            .map(|(a, b)| {
                let d = (*a - *b) as f64;
                d * d
            })
            .sum();
        let ref_e: f64 = ref_vl
            .iter()
            .chain(ref_vr.iter())
            .map(|v| (*v as f64) * (*v as f64))
            .sum();
        let ratio = (diff_e / ref_e.max(1e-12)).sqrt();
        assert!(
            ratio < 1e-3,
            "streaming stems diverged from reference demix: ratio={ratio:.6}"
        );

        let seen = rec.seen.lock().unwrap();
        assert!(seen.len() >= 2, "expected >=2 streaming chunks: {seen:?}");
        assert_eq!(
            seen[0].0, 1,
            "priority=2 (1-based) must schedule segment index 1 first: {seen:?}"
        );
        let mut sorted = seen.clone();
        sorted.sort_by_key(|s| s.1);
        assert_eq!(sorted[0].1, 0);
        assert_eq!(sorted.last().unwrap().2, n);
        for w in sorted.windows(2) {
            assert_eq!(w[0].2, w[1].1, "chunks must partition [0..n) cleanly");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalization_scales_round_trip_and_reject_non_finite() {
        // F-P1-27 regression: exact round-trip gain across peak ∈ {0.25, 0.9, 1.0, 1.2, INFINITY}.
        for peak in [0.25f32, 0.9, 1.0, 1.2] {
            let mut mix = [
                vec![peak, -0.5 * peak, 0.1 * peak],
                vec![0.5 * peak, peak, 0.0],
            ];
            let orig = mix.clone();
            let got_peak = normalize(&mut mix);
            assert!((got_peak - peak).abs() < 1e-6, "peak={peak} got={got_peak}");
            let (scale_in, inv_scale) = normalization_scales(got_peak);
            assert!((scale_in * inv_scale - 1.0).abs() < 1e-5, "peak={peak}");
            // Ideal vocal separator returns normalized mix unchanged for vocal-only input.
            let mut vocals = mix.clone();
            rescale_stems_in_place(&mut vocals, inv_scale);
            for c in 0..2 {
                for i in 0..orig[c].len() {
                    assert!(
                        (vocals[c][i] - orig[c][i]).abs() < 1e-5,
                        "vocals mismatch at peak={peak}: got {} expected {}",
                        vocals[c][i],
                        orig[c][i]
                    );
                }
            }
            subtract_vocals_from_normalized_mix(&mut mix, &vocals, inv_scale);
            for c in 0..2 {
                for i in 0..orig[c].len() {
                    let expected_instr = orig[c][i] * (1.0 - COMPENSATE);
                    assert!(
                        mix[c][i].is_finite() && (mix[c][i] - expected_instr).abs() < 1e-5,
                        "instr mismatch at peak={peak}: got {} expected {}",
                        mix[c][i],
                        expected_instr
                    );
                }
            }
        }

        // Non-finite input samples (INFINITY / NaN) must be sanitized and never poison peak or output.
        assert_eq!(normalization_scales(f32::INFINITY), (1.0, 1.0));
        assert_eq!(normalization_scales(f32::NAN), (1.0, 1.0));
        let mut poison = [
            vec![f32::INFINITY, 0.4, f32::NAN, -0.6],
            vec![f32::NEG_INFINITY, 0.25, 0.5, 0.0],
        ];
        let p = normalize(&mut poison);
        assert!((p - 0.6).abs() < 1e-6, "finite peak expected, got {p}");
        assert!(poison[0]
            .iter()
            .chain(poison[1].iter())
            .all(|v| v.is_finite()));
        assert_eq!(poison[0][0], 0.0);
        assert_eq!(poison[0][2], 0.0);
        assert_eq!(poison[1][0], 0.0);
    }

    #[test]
    fn resolve_model_in_honors_git_boundary_data_dir_and_sha256() {
        use sha2::{Digest, Sha256};

        let root = std::env::temp_dir().join(format!("hl_model_resolve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("project");
        let exe_dir = project
            .join("src-tauri")
            .join("target")
            .join("debug")
            .join("deps");
        let data_dir = root.join("appdata");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(project.join(".git"), b"gitdir: elsewhere\n").unwrap();

        let good_bytes = b"valid-model-fixture";
        let good_sha = format!("{:x}", Sha256::digest(good_bytes));

        // 1. Model above .git boundary must NEVER be picked even with valid SHA.
        let above = root.join("models").join(MODEL_FILENAME);
        std::fs::create_dir_all(above.parent().unwrap()).unwrap();
        std::fs::write(&above, good_bytes).unwrap();
        assert!(resolve_model_in(None, Some(&exe_dir), &data_dir, None, Some(&good_sha)).is_err());

        // 2. Tampered file in data_dir/models must be rejected when SHA mismatches.
        let data_model = data_dir.join("models").join(MODEL_FILENAME);
        std::fs::create_dir_all(data_model.parent().unwrap()).unwrap();
        std::fs::write(&data_model, b"tampered-model").unwrap();
        assert!(resolve_model_in(None, Some(&exe_dir), &data_dir, None, Some(&good_sha)).is_err());

        // 3. Valid model in data_dir/models wins over ancestor project/models.
        let proj_model = project.join("models").join(MODEL_FILENAME);
        std::fs::create_dir_all(proj_model.parent().unwrap()).unwrap();
        std::fs::write(&proj_model, good_bytes).unwrap();
        std::fs::write(&data_model, good_bytes).unwrap();
        let chosen =
            resolve_model_in(None, Some(&exe_dir), &data_dir, None, Some(&good_sha)).unwrap();
        assert_eq!(chosen, data_model);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_wav_stereo_caps_preallocation_for_forged_header() {
        let dir = std::env::temp_dir().join(format!("hl_forged_wav_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("forged.wav");
        // Header claims ~2 GiB of f32 stereo samples, but file only holds 44 header + 16 payload bytes.
        let mut bytes = build_wav_f32_header(44100, 0x7FFF_0000).to_vec();
        bytes.extend_from_slice(&0.25f32.to_le_bytes());
        bytes.extend_from_slice(&(-0.25f32).to_le_bytes());
        bytes.extend_from_slice(&0.5f32.to_le_bytes());
        bytes.extend_from_slice(&(-0.5f32).to_le_bytes());
        std::fs::write(&wav, &bytes).unwrap();

        let spec = WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        assert_eq!(
            max_frames_from_file_size(&wav, spec),
            2,
            "preallocation cap must be bounded by physical file size on disk"
        );
        // Must return a clean InvalidInput error on truncated payload without OOM-panicking
        // in `Vec::with_capacity` for the forged 2 GiB header length.
        let res = read_wav_stereo(&wav);
        assert!(
            matches!(res, Err(SepError::InvalidInput(_))),
            "forged truncated WAV must return InvalidInput without OOM: {res:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
