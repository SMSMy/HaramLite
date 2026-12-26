//! مصرف الوحدات التدريجيّ — الخطوة ٤أ/٣ من المرحلة ٤أ.
//!
//! يستهلك [`SegmentSink`]: يجمع العيّنات النهائية الواصلة نافذةً-بنافذة في
//! وحدات **خطوة** على الشبكة العالمية ([`crate::segments::DEMIX_STEP`]
//! عيّنة = 4.4408 ث)، ويُسلّم كل وحدة مكتملة إلى مُرمِّز مُحقون يكتب
//! `unit-XXXX.mp3` في مجلد `page-audio`.
//!
//! العقد المُلزِم (قرار المالك، HANDOFF §١١):
//! • كل وحدة على **مرساتها المطلقة** — رقمها من موضع أوّل عيّنة فيها في
//!   الشبكة، وممنوع اشتقاق أي موضع من نهاية وحدة سابقة ⇒ التراكم مستحيل
//!   بالبناء مهما كان ترتيب وصول المقاطع (والأولوية قادمة).
//! • فشل ترميز/كتابة وحدة **يُنحدر ويُعلَن**: أوّل فشل يحسم [`UnitSnapshot::degraded`]
//!   ويتوقّف إصدار الوحدات (بلا تراكم ذاكرة)، ويبقى مسارُ الملف الكامل
//!   مكتملاً — **ولا يخرج `Err` من فشل الكتابة إلى مسار الفصل أبداً**.
//!   أما خرقُ هندسة الإصدار (شريحة خارج نطاق المقطع) فخطأُ مُرسِل يُعلَن
//!   عالياً — إنه عطب في المُصدِر لا تعذُرٌ في الترميز.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::segments::SegmentPlan;
use crate::separator::{SegmentSink, SepError};

/// معلومة وحدة مخدومة: `k` واحد-أساس على الشبكة المطلقة، و`total` حجم
/// ملفها المكتوب **في تلك الوحدة**، و`done` اكتمال ترميزها.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnitInfo {
    pub k: usize,
    pub total: usize,
    pub done: bool,
}

/// لقطة حالة الوحدات للقارئ (خدمة الصفحة أثناء الكتابة): القائمة بالترتيب
/// الزمني للاكتمال، والحال إن انحدر مسار الوحدات.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnitSnapshot {
    pub units: Vec<UnitInfo>,
    pub degraded: Option<String>,
}

/// مُرمِّز وحدة مُحقون: يستقبل رقمَ وحدة مكتملة (واحد-أساس) وعيّناتها
/// (ستيريو f32) ويعيد حجم الملف المكتوب. الإنتاج: wav مؤقّت → ffmpeg
/// `libmp3lame` 320k → إعادة تسمية ذرّية؛ والاختبار: مُرمِّز مزيّف.
pub trait UnitEncode: Send {
    fn encode(&mut self, k: usize, samples: &[Vec<f32>; 2]) -> Result<usize, String>;
}

/// اسم ملف الوحدة: `unit-0001.mp3` تغطّي العيّنات `[0, DEMIX_STEP)`.
pub fn unit_file_name(k: usize) -> String {
    format!("unit-{k:04}.mp3")
}

/// وحدة مفتوحة لم تكتمل بعد (فهرس صفري داخلياً).
#[derive(Default)]
struct OpenUnit {
    l: Vec<f32>,
    r: Vec<f32>,
}

/// المُجمِّع النقيّ: يوزّع الشرائح الواصلة على وحدات الشبكة ويُرمّز
/// المكتمل. النقاوة هدفاً: كل المنطق يُقاس بلا ffmpeg ولا عتاد ولا I/O.
#[allow(dead_code)]
pub struct UnitAggregator<'e> {
    unit_size: usize,
    open: BTreeMap<usize, OpenUnit>,
    encoder: &'e mut dyn UnitEncode,
    completed: Vec<UnitInfo>,
    degraded: Option<String>,
}

#[allow(dead_code)]
impl<'e> UnitAggregator<'e> {
    pub fn new(unit_size: usize, encoder: &'e mut dyn UnitEncode) -> Self {
        assert!(unit_size > 0, "حجم وحدة صفريّ لا معنى له");
        Self {
            unit_size,
            open: BTreeMap::new(),
            encoder,
            completed: Vec::new(),
            degraded: None,
        }
    }

    /// استقبال شريحة نهائية من مقطع: تُوزَّع على وحدات الشبكة وتُقتطع عند
    /// حدودها بالضبط. ترتيبُ الوصول حرّ (المقاطع دوالّ نقية)، والمراسي
    /// تُحسب من الموضع العالميّ لا من مجرى الوصول.
    pub fn push(
        &mut self,
        plan: &SegmentPlan,
        emit_offset: usize,
        part: &[Vec<f32>; 2],
    ) -> Result<(), SepError> {
        if self.degraded.is_some() {
            return Ok(()); // منحدر: صمتٌ مطيع بلا تراكم
        }
        let emit_len = plan.emit_end - plan.emit_start;
        if emit_offset + part[0].len() > emit_len {
            return Err(SepError::InvalidInput(format!(
                "شريحة مصرف الوحدات خارج نطاق المقطع {}: {} + {} > {emit_len}",
                plan.index,
                plan.emit_start,
                emit_offset + part[0].len()
            )));
        }
        let mut global = plan.emit_start + emit_offset;
        let mut i = 0usize;
        while i < part[0].len() {
            let unit = global / self.unit_size;
            let inside = global % self.unit_size;
            let take = (part[0].len() - i).min(self.unit_size - inside);
            let filled = {
                let buf = self.open.entry(unit).or_default();
                buf.l.extend_from_slice(&part[0][i..i + take]);
                buf.r.extend_from_slice(&part[1][i..i + take]);
                buf.l.len()
            };
            i += take;
            global += take;
            if filled == self.unit_size {
                let full = self.open.remove(&unit).expect("وحدة فُتحت في هذه الجولة");
                self.finish_unit(unit, full);
                if self.degraded.is_some() {
                    return Ok(()); // أوّل فشل يحسم: توقّف بلا تراكم
                }
            }
        }
        Ok(())
    }

    fn finish_unit(&mut self, unit: usize, buf: OpenUnit) {
        let k = unit + 1;
        match self.encoder.encode(k, &[buf.l, buf.r]) {
            Ok(total) => self.completed.push(UnitInfo {
                k,
                total,
                done: true,
            }),
            Err(reason) => {
                if self.degraded.is_none() {
                    self.degraded = Some(reason);
                }
                self.open.clear(); // توقّف الإصدار: لا وحدات نصف مكتملة معلّقة
            }
        }
    }

    /// إتمام التشغيل: تُفرَّغ البقايا كوحدةٍ أخيرة قصيرة على مرساتها من
    /// الشبكة (آخر مقطع لا يبلغ مضاعف 67·step). ومع الانحدار: لا شيء.
    /// المقطع الداخلي ينتهي على حافة وحدة بالضبط (التبليط المُقيس
    /// 67·[`crate::segments::SEGMENT_STEPS`]) فلا بقايا فيه أصلًا.
    pub fn finish(&mut self) {
        if self.degraded.is_some() {
            return;
        }
        let remaining: Vec<(usize, OpenUnit)> =
            std::mem::take(&mut self.open).into_iter().collect();
        for (unit, buf) in remaining {
            if buf.l.is_empty() {
                continue;
            }
            self.finish_unit(unit, buf);
            if self.degraded.is_some() {
                break;
            }
        }
    }

    pub fn snapshot(&self) -> UnitSnapshot {
        UnitSnapshot {
            units: self.completed.clone(),
            degraded: self.degraded.clone(),
        }
    }
}

/// المصرف الإنتاجيّ المُمرَّر إلى `separate`: يجزّئ العيّنات على الوحدات على خيط
/// الفصل، ويرسل كل وحدة مكتملة إلى خيط خلفيّ عبر `sync_channel(4)` لترميز MP3
/// دون حجز حلقة الفصل/الاستدلال. يُفرغ الخيط الخلفيّ وتُعاد مهَلته عند `finish`.
#[derive(Default)]
struct UnitSinkState {
    open: BTreeMap<usize, OpenUnit>,
    completed: Vec<UnitInfo>,
    degraded: Option<String>,
}

impl UnitSinkState {
    fn snapshot(&self) -> UnitSnapshot {
        UnitSnapshot {
            units: self.completed.clone(),
            degraded: self.degraded.clone(),
        }
    }
}

type UnitJob = (usize, [Vec<f32>; 2]);

pub struct UnitSink {
    unit_size: usize,
    state: Arc<Mutex<UnitSinkState>>,
    tx: Mutex<Option<SyncSender<UnitJob>>>,
    degraded_flag: Arc<AtomicBool>,
    shared: Arc<Mutex<UnitSnapshot>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl UnitSink {
    pub fn new<E: UnitEncode + 'static>(unit_size: usize, mut encoder: E) -> Self {
        assert!(unit_size > 0, "حجم وحدة صفريّ لا معنى له");
        let (tx, rx) = sync_channel::<UnitJob>(4);
        let state = Arc::new(Mutex::new(UnitSinkState::default()));
        let degraded_flag = Arc::new(AtomicBool::new(false));
        let shared: Arc<Mutex<UnitSnapshot>> = Arc::default();

        let worker_state = Arc::clone(&state);
        let worker_degraded = Arc::clone(&degraded_flag);
        let worker_shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("hl-unit-encode".into())
            .spawn(move || {
                while let Ok((k, samples)) = rx.recv() {
                    if worker_degraded.load(Ordering::Acquire) {
                        continue;
                    }
                    let result = encoder.encode(k, &samples);
                    let snap = {
                        let mut st = worker_state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.degraded.is_some() {
                            // First failure already degraded this run; ignore later units.
                        } else {
                            match result {
                                Ok(total) => st.completed.push(UnitInfo {
                                    k,
                                    total,
                                    done: true,
                                }),
                                Err(reason) => {
                                    st.degraded = Some(reason);
                                    st.open.clear();
                                    worker_degraded.store(true, Ordering::Release);
                                }
                            }
                        }
                        st.snapshot()
                    };
                    if let Ok(mut sh) = worker_shared.lock() {
                        *sh = snap;
                    }
                }
            })
            .expect("spawn unit encoder worker");

        Self {
            unit_size,
            state,
            tx: Mutex::new(Some(tx)),
            degraded_flag,
            shared,
            worker: Mutex::new(Some(handle)),
        }
    }

    /// مقبض القارئ — يُحفظ لدى الجسر لخدمة `page_units`/`page_unit` أثناء
    /// الكتابة.
    pub fn reader(&self) -> Arc<Mutex<UnitSnapshot>> {
        Arc::clone(&self.shared)
    }

    /// إتمام التشغيل: تفريغ الوحدة الأخيرة القصيرة إن وُجدت، ثم إغلاق القناة
    /// والانتظار حتى ينهي الخيط الخلفيّ كل وحداتها المعلّقة.
    pub fn finish(&self) {
        let tail = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.degraded.is_some() {
                Vec::new()
            } else {
                let remaining: Vec<(usize, OpenUnit)> =
                    std::mem::take(&mut st.open).into_iter().collect();
                remaining
                    .into_iter()
                    .filter(|(_, buf)| !buf.l.is_empty())
                    .map(|(unit, buf)| (unit + 1, [buf.l, buf.r]))
                    .collect()
            }
        };
        if !self.degraded_flag.load(Ordering::Acquire) {
            if let Some(sender) = self.tx.lock().ok().and_then(|g| g.as_ref().cloned()) {
                for item in tail {
                    if self.degraded_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = sender.send(item);
                }
            }
        }
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
        let snap = self
            .state
            .lock()
            .map(|st| st.snapshot())
            .unwrap_or_default();
        if let Ok(mut s) = self.shared.lock() {
            *s = snap;
        }
    }

    fn refresh(&self) {
        let snap = self
            .state
            .lock()
            .map(|st| st.snapshot())
            .unwrap_or_default();
        if let Ok(mut s) = self.shared.lock() {
            *s = snap;
        }
    }
}

impl Drop for UnitSink {
    fn drop(&mut self) {
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

impl SegmentSink for UnitSink {
    fn samples_ready(
        &self,
        plan: &SegmentPlan,
        emit_offset: usize,
        part: &[Vec<f32>; 2],
    ) -> Result<(), SepError> {
        if self.degraded_flag.load(Ordering::Acquire) {
            return Ok(());
        }
        let batch = {
            let mut st = self.state.lock().expect("قفل مصرف الوحدات");
            if st.degraded.is_some() {
                return Ok(());
            }
            let emit_len = plan.emit_end - plan.emit_start;
            if emit_offset + part[0].len() > emit_len {
                return Err(SepError::InvalidInput(format!(
                    "شريحة مصرف الوحدات خارج نطاق المقطع {}: {} + {} > {emit_len}",
                    plan.index,
                    plan.emit_start,
                    emit_offset + part[0].len()
                )));
            }
            let mut global = plan.emit_start + emit_offset;
            let mut i = 0usize;
            let mut ready = Vec::new();
            while i < part[0].len() {
                let unit = global / self.unit_size;
                let inside = global % self.unit_size;
                let take = (part[0].len() - i).min(self.unit_size - inside);
                let filled = {
                    let buf = st.open.entry(unit).or_default();
                    buf.l.extend_from_slice(&part[0][i..i + take]);
                    buf.r.extend_from_slice(&part[1][i..i + take]);
                    buf.l.len()
                };
                i += take;
                global += take;
                if filled == self.unit_size {
                    let full = st.open.remove(&unit).expect("وحدة فُتحت في هذه الجولة");
                    ready.push((unit + 1, [full.l, full.r]));
                }
            }
            ready
        };
        if !batch.is_empty() && !self.degraded_flag.load(Ordering::Acquire) {
            if let Some(sender) = self.tx.lock().ok().and_then(|g| g.as_ref().cloned()) {
                for item in batch {
                    if self.degraded_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = sender.send(item);
                }
            }
            self.refresh();
        }
        Ok(())
    }
}

/// بت-ريت مقاطع صوت الصفحة المؤقّتة (160 kbps يكفي للغناء المفلتر ويقلّص حجم النقل عبر الجسر للنصف).
pub const PAGE_AUDIO_KBPS: u32 = 160;

/// المُرمِّز المشترك للوحدات ومقاطع clip: يكتب WAV مؤقّتاً → يرمّز MP3 (`PAGE_AUDIO_KBPS`)
/// إلى ملف وسيط `.enc.mp3` → يُعيد تسميته ذرّياً إلى الوجهة (الموضع الوحيد لـ`fs::rename` هنا).
fn encode_mp3_atomically(
    samples: &[Vec<f32>; 2],
    sr: u32,
    wav: &std::path::Path,
    part: &std::path::Path,
    done_path: &std::path::Path,
    label: &str,
) -> Result<usize, String> {
    if let Some(parent) = done_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("إنشاء مجلد {label}: {e}"))?;
    }
    let _wav_guard = crate::scratch::ScratchGuard::new(wav);
    let part_guard = crate::scratch::ScratchGuard::new(part);
    crate::separator::write_wav_stereo_f32_pub(wav, &samples[0], &samples[1], sr)
        .map_err(|e| format!("كتابة wav لـ{label}: {e}"))?;
    let encoded = crate::media::compress_audio(wav, part, PAGE_AUDIO_KBPS);
    let _ = std::fs::remove_file(wav); // المؤقّت يُزال في الحالين
    encoded.map_err(|e| format!("ترميز {label}: {e}"))?;
    std::fs::rename(part, done_path).map_err(|e| format!("إتمام {label}: {e}"))?;
    part_guard.defuse();
    std::fs::metadata(done_path)
        .map(|m| m.len() as usize)
        .map_err(|e| format!("قياس {label}: {e}"))
}

/// المُرمِّز الإنتاجيّ: wav مؤقّت → ffmpeg `libmp3lame` 320k → ملف وسيط
/// `unit-XXXX.enc.mp3` → إعادة تسمية ذرّية إلى الاسم النهائي ⇒ لا تُخدَم
/// وحدة نصف مكتملة أبداً.
pub struct ProductionUnitEncoder {
    pub dir: PathBuf,
    pub sr: u32,
}

impl UnitEncode for ProductionUnitEncoder {
    fn encode(&mut self, k: usize, samples: &[Vec<f32>; 2]) -> Result<usize, String> {
        let name = unit_file_name(k);
        let wav = self.dir.join(format!("unit-{k:04}.tmp.wav"));
        let part = self.dir.join(format!("unit-{k:04}.enc.mp3"));
        let done_path = self.dir.join(&name);
        encode_mp3_atomically(
            samples,
            self.sr,
            &wav,
            &part,
            &done_path,
            &format!("الوحدة {k}"),
        )
    }
}

pub const CLIP_CHUNKS_MANIFEST: &str = "clip-chunks.json";

pub fn clip_chunk_file_name(k: usize) -> String {
    format!("clip-chunk-{k:04}.mp3")
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipChunkInfo {
    pub k: usize,
    pub total: usize,
    pub full_start: f64,
    pub full_end: f64,
    pub cut_start: f64,
    pub cut_end: f64,
    pub cut_dur: f64,
    pub contiguous: bool,
    pub chunk_kept: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipChunksSnapshot {
    pub done: bool,
    pub chunks: Vec<ClipChunkInfo>,
    pub kept: Vec<(f64, f64)>,
    pub degraded: Option<String>,
}

pub trait ClipChunkEncode: Send {
    fn encode_clip_chunk(
        &mut self,
        k: usize,
        samples: &[Vec<f32>; 2],
        sr: u32,
    ) -> Result<usize, String>;
}

pub struct ProductionClipChunkEncoder {
    pub dir: PathBuf,
}

impl ClipChunkEncode for ProductionClipChunkEncoder {
    fn encode_clip_chunk(
        &mut self,
        k: usize,
        samples: &[Vec<f32>; 2],
        sr: u32,
    ) -> Result<usize, String> {
        let name = clip_chunk_file_name(k);
        let wav = self.dir.join(format!("clip-chunk-{k:04}.tmp.wav"));
        let part = self.dir.join(format!("clip-chunk-{k:04}.enc.mp3"));
        let done_path = self.dir.join(&name);
        encode_mp3_atomically(
            samples,
            sr,
            &wav,
            &part,
            &done_path,
            &format!("مقطع clip {k}"),
        )
    }
}

#[derive(Debug, Clone)]
struct StoredClipChunk {
    total: usize,
    full_start: f64,
    full_end: f64,
    cut_dur: f64,
    chunk_kept: Vec<(f64, f64)>,
}

#[allow(dead_code)]
struct ClipChunkCore<'e> {
    ready: BTreeMap<usize, StoredClipChunk>,
    encoder: &'e mut dyn ClipChunkEncode,
    done: bool,
    degraded: Option<String>,
    manifest_path: Option<PathBuf>,
}

#[allow(dead_code)]
impl<'e> ClipChunkCore<'e> {
    fn snapshot(&self) -> ClipChunksSnapshot {
        let mut chunks = Vec::with_capacity(self.ready.len());
        let mut kept = Vec::new();
        let mut cut_cursor = 0.0f64;
        let mut contiguous_broken = false;
        let mut expected_k = 0usize;
        for (&k, c) in &self.ready {
            if k != expected_k {
                contiguous_broken = true;
            }
            let contiguous = !contiguous_broken;
            let cut_start = if contiguous {
                let s = cut_cursor;
                cut_cursor += c.cut_dur;
                kept.extend(c.chunk_kept.iter().copied());
                s
            } else {
                // مقطع بالأولوية وصل قبل ملء الفجوة السابقة: يُموضع عند full_start
                // فلا يتصادم أبداً مع `cut_cursor <= full_start`.
                c.full_start
            };
            chunks.push(ClipChunkInfo {
                k,
                total: c.total,
                full_start: c.full_start,
                full_end: c.full_end,
                cut_start,
                cut_end: cut_start + c.cut_dur,
                cut_dur: c.cut_dur,
                contiguous,
                chunk_kept: c.chunk_kept.clone(),
            });
            expected_k = k + 1;
        }
        ClipChunksSnapshot {
            done: self.done,
            chunks,
            kept,
            degraded: self.degraded.clone(),
        }
    }

    fn persist_manifest(&self, snap: &ClipChunksSnapshot) {
        let Some(path) = &self.manifest_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(snap) {
            let _ = crate::atomic::write_atomic(path, &bytes, "tmp");
        }
    }
}

struct ClipChunkCoreState {
    ready: BTreeMap<usize, StoredClipChunk>,
    done: bool,
    degraded: Option<String>,
    manifest_path: Option<PathBuf>,
}

impl ClipChunkCoreState {
    fn snapshot(&self) -> ClipChunksSnapshot {
        let mut chunks = Vec::with_capacity(self.ready.len());
        let mut kept = Vec::new();
        let mut cut_cursor = 0.0f64;
        let mut contiguous_broken = false;
        let mut expected_k = 0usize;
        for (&k, c) in &self.ready {
            if k != expected_k {
                contiguous_broken = true;
            }
            let contiguous = !contiguous_broken;
            let cut_start = if contiguous {
                let s = cut_cursor;
                cut_cursor += c.cut_dur;
                kept.extend(c.chunk_kept.iter().copied());
                s
            } else {
                c.full_start
            };
            chunks.push(ClipChunkInfo {
                k,
                total: c.total,
                full_start: c.full_start,
                full_end: c.full_end,
                cut_start,
                cut_end: cut_start + c.cut_dur,
                cut_dur: c.cut_dur,
                contiguous,
                chunk_kept: c.chunk_kept.clone(),
            });
            expected_k = k + 1;
        }
        ClipChunksSnapshot {
            done: self.done,
            chunks,
            kept,
            degraded: self.degraded.clone(),
        }
    }

    fn persist_manifest(&self, snap: &ClipChunksSnapshot) {
        let Some(path) = &self.manifest_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(snap) {
            let _ = crate::atomic::write_atomic(path, &bytes, "tmp");
        }
    }
}

struct PreparedClipChunk {
    samples: [Vec<f32>; 2],
    full_start: f64,
    full_end: f64,
    cut_dur: f64,
    chunk_kept: Vec<(f64, f64)>,
}

fn prepare_clip_chunk(
    plan: &SegmentPlan,
    vocals: &[Vec<f32>; 2],
    sr: u32,
) -> Option<PreparedClipChunk> {
    if sr == 0 || vocals[0].is_empty() {
        return None;
    }
    let n = vocals[0].len().min(vocals[1].len());
    let cfg = crate::silence::SilenceConfig::default();
    let raw_ranges =
        crate::silence::compute_kept_ranges(&vocals[0][..n], &vocals[1][..n], sr, &cfg);
    let mut l = vocals[0][..n].to_vec();
    let mut r = vocals[1][..n].to_vec();
    crate::silence::cut_silence_with_ranges(&mut l, &mut r, sr, &cfg, &raw_ranges);

    let full_start = plan.emit_start as f64 / sr as f64;
    let full_end = plan.emit_end as f64 / sr as f64;
    let cut_dur = l.len() as f64 / sr as f64;
    let mut chunk_kept: Vec<(f64, f64)> = if raw_ranges.is_empty() {
        vec![(full_start, full_end)]
    } else {
        raw_ranges
            .iter()
            .map(|&(a, b)| {
                (
                    full_start + a as f64 / sr as f64,
                    (full_start + b as f64 / sr as f64).min(full_end),
                )
            })
            .filter(|(a, b)| b > a)
            .collect()
    };
    if chunk_kept.is_empty() && full_end > full_start {
        chunk_kept.push((full_start, full_end));
    }
    Some(PreparedClipChunk {
        samples: [l, r],
        full_start,
        full_end,
        cut_dur,
        chunk_kept,
    })
}

/// مصرف مقاطع `clip` التدريجيّ المتزامن (للاختبار والاستدعاء الحرجي).
#[allow(dead_code)]
pub struct ClipChunkSink<'e> {
    core: Mutex<ClipChunkCore<'e>>,
    shared: Arc<Mutex<ClipChunksSnapshot>>,
}

#[allow(dead_code)]
impl<'e> ClipChunkSink<'e> {
    pub fn new(encoder: &'e mut dyn ClipChunkEncode, manifest_path: Option<PathBuf>) -> Self {
        Self {
            core: Mutex::new(ClipChunkCore {
                ready: BTreeMap::new(),
                encoder,
                done: false,
                degraded: None,
                manifest_path,
            }),
            shared: Arc::default(),
        }
    }

    pub fn reader(&self) -> Arc<Mutex<ClipChunksSnapshot>> {
        Arc::clone(&self.shared)
    }

    pub fn mark_done(&self) {
        let snap = {
            let mut core = self.core.lock().expect("قفل مصرف clip");
            core.done = true;
            let s = core.snapshot();
            core.persist_manifest(&s);
            s
        };
        if let Ok(mut sh) = self.shared.lock() {
            *sh = snap;
        }
    }

    fn push_chunk(&self, plan: &SegmentPlan, vocals: &[Vec<f32>; 2], sr: u32) {
        let mut core = self.core.lock().expect("قفل مصرف clip");
        if core.degraded.is_some() || sr == 0 || vocals[0].is_empty() {
            return;
        }
        let n = vocals[0].len().min(vocals[1].len());
        let cfg = crate::silence::SilenceConfig::default();
        let raw_ranges =
            crate::silence::compute_kept_ranges(&vocals[0][..n], &vocals[1][..n], sr, &cfg);
        let mut l = vocals[0][..n].to_vec();
        let mut r = vocals[1][..n].to_vec();
        crate::silence::cut_silence_with_ranges(&mut l, &mut r, sr, &cfg, &raw_ranges);

        let full_start = plan.emit_start as f64 / sr as f64;
        let full_end = plan.emit_end as f64 / sr as f64;
        let cut_dur = l.len() as f64 / sr as f64;
        let mut chunk_kept: Vec<(f64, f64)> = if raw_ranges.is_empty() {
            vec![(full_start, full_end)]
        } else {
            raw_ranges
                .iter()
                .map(|&(a, b)| {
                    (
                        full_start + a as f64 / sr as f64,
                        (full_start + b as f64 / sr as f64).min(full_end),
                    )
                })
                .filter(|(a, b)| b > a)
                .collect()
        };
        if chunk_kept.is_empty() && full_end > full_start {
            chunk_kept.push((full_start, full_end));
        }

        match core.encoder.encode_clip_chunk(plan.index, &[l, r], sr) {
            Ok(total) => {
                core.ready.insert(
                    plan.index,
                    StoredClipChunk {
                        total,
                        full_start,
                        full_end,
                        cut_dur,
                        chunk_kept,
                    },
                );
            }
            Err(reason) => {
                core.degraded = Some(reason);
            }
        }
        let snap = core.snapshot();
        core.persist_manifest(&snap);
        if let Ok(mut sh) = self.shared.lock() {
            *sh = snap;
        }
    }
}

impl SegmentSink for ClipChunkSink<'_> {
    fn samples_ready(
        &self,
        _plan: &SegmentPlan,
        _emit_offset: usize,
        _part: &[Vec<f32>; 2],
    ) -> Result<(), SepError> {
        Ok(())
    }

    fn chunk_vocals_ready(
        &self,
        plan: &SegmentPlan,
        vocals: &[Vec<f32>; 2],
        sr: u32,
    ) -> Result<(), SepError> {
        self.push_chunk(plan, vocals, sr);
        Ok(())
    }
}

/// قراءة ملف `clip-chunks.json` من مجلد صوت الصفحة (إن وُجد وسَلِم).
pub fn read_clip_chunks_manifest(dir: &std::path::Path) -> Option<ClipChunksSnapshot> {
    let bytes = std::fs::read(dir.join(CLIP_CHUNKS_MANIFEST)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

struct ClipChunkJob {
    index: usize,
    samples: [Vec<f32>; 2],
    sr: u32,
    full_start: f64,
    full_end: f64,
    cut_dur: f64,
    chunk_kept: Vec<(f64, f64)>,
}

/// مصرف مقاطع `clip` اللاتزامني للإنتاج: يقوم بقصّ الصمت سريعاً على خيط الفصل
/// ويرسل ترميز MP3 إلى خيط خلفيّ عبر `sync_channel(2)`. `mark_done` تُفرغ القناة
/// وتنتظر الخيط وتكتب `clip-chunks.json` ذرّياً.
pub struct AsyncClipChunkSink {
    state: Arc<Mutex<ClipChunkCoreState>>,
    shared: Arc<Mutex<ClipChunksSnapshot>>,
    tx: Mutex<Option<SyncSender<ClipChunkJob>>>,
    degraded_flag: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AsyncClipChunkSink {
    pub fn new<E: ClipChunkEncode + 'static>(
        mut encoder: E,
        manifest_path: Option<PathBuf>,
    ) -> Self {
        let (tx, rx) = sync_channel::<ClipChunkJob>(2);
        let state = Arc::new(Mutex::new(ClipChunkCoreState {
            ready: BTreeMap::new(),
            done: false,
            degraded: None,
            manifest_path,
        }));
        let degraded_flag = Arc::new(AtomicBool::new(false));
        let shared: Arc<Mutex<ClipChunksSnapshot>> = Arc::default();

        let worker_state = Arc::clone(&state);
        let worker_degraded = Arc::clone(&degraded_flag);
        let worker_shared = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("hl-clip-encode".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if worker_degraded.load(Ordering::Acquire) {
                        continue;
                    }
                    let result = encoder.encode_clip_chunk(job.index, &job.samples, job.sr);
                    let snap = {
                        let mut st = worker_state.lock().unwrap_or_else(|e| e.into_inner());
                        if st.degraded.is_none() {
                            match result {
                                Ok(total) => {
                                    st.ready.insert(
                                        job.index,
                                        StoredClipChunk {
                                            total,
                                            full_start: job.full_start,
                                            full_end: job.full_end,
                                            cut_dur: job.cut_dur,
                                            chunk_kept: job.chunk_kept,
                                        },
                                    );
                                }
                                Err(reason) => {
                                    st.degraded = Some(reason);
                                    worker_degraded.store(true, Ordering::Release);
                                }
                            }
                        }
                        let snap = st.snapshot();
                        st.persist_manifest(&snap);
                        snap
                    };
                    if let Ok(mut sh) = worker_shared.lock() {
                        *sh = snap;
                    }
                }
            })
            .expect("spawn clip encoder worker");

        Self {
            state,
            shared,
            tx: Mutex::new(Some(tx)),
            degraded_flag,
            worker: Mutex::new(Some(handle)),
        }
    }

    pub fn reader(&self) -> Arc<Mutex<ClipChunksSnapshot>> {
        Arc::clone(&self.shared)
    }

    pub fn mark_done(&self) {
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
        let snap = {
            let mut st = self.state.lock().expect("قفل مصرف clip");
            st.done = true;
            let s = st.snapshot();
            st.persist_manifest(&s);
            s
        };
        if let Ok(mut sh) = self.shared.lock() {
            *sh = snap;
        }
    }
}

impl Drop for AsyncClipChunkSink {
    fn drop(&mut self) {
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

impl SegmentSink for AsyncClipChunkSink {
    fn samples_ready(
        &self,
        _plan: &SegmentPlan,
        _emit_offset: usize,
        _part: &[Vec<f32>; 2],
    ) -> Result<(), SepError> {
        Ok(())
    }

    fn chunk_vocals_ready(
        &self,
        plan: &SegmentPlan,
        vocals: &[Vec<f32>; 2],
        sr: u32,
    ) -> Result<(), SepError> {
        if self.degraded_flag.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some(PreparedClipChunk {
            samples,
            full_start,
            full_end,
            cut_dur,
            chunk_kept,
        }) = prepare_clip_chunk(plan, vocals, sr)
        else {
            return Ok(());
        };
        if let Some(sender) = self.tx.lock().ok().and_then(|g| g.as_ref().cloned()) {
            let _ = sender.send(ClipChunkJob {
                index: plan.index,
                samples,
                sr,
                full_start,
                full_end,
                cut_dur,
                chunk_kept,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: usize = 1000;

    fn plan(index: usize, emit_start: usize, emit_end: usize) -> SegmentPlan {
        SegmentPlan {
            index,
            emit_start,
            emit_end,
            first_window: 0,
            last_window: 0,
        }
    }

    struct FakeEncoder {
        calls: Vec<(usize, usize)>,
        fail_on: Option<usize>,
    }

    impl FakeEncoder {
        fn new() -> Self {
            Self {
                calls: Vec::new(),
                fail_on: None,
            }
        }
    }

    impl UnitEncode for FakeEncoder {
        fn encode(&mut self, k: usize, samples: &[Vec<f32>; 2]) -> Result<usize, String> {
            if self.fail_on == Some(k) {
                return Err(format!("مُرمِّز يفشل على الوحدة {k}"));
            }
            let samples_n = samples[0].len();
            self.calls.push((k, samples_n));
            Ok(samples_n * 2) // بايتتان تمثيليّتان لكل عيّنة
        }
    }

    fn chunk(len: usize) -> [Vec<f32>; 2] {
        [vec![1.0f32; len], vec![2.0f32; len]]
    }

    /// أسماء الملفات هي المراسي المعروضة للعميل: `unit-0001` تغطّي
    /// `[0, step)` مهما كان ترتيب الوصول.
    #[test]
    fn unit_file_names_are_zero_padded_four_digits() {
        assert_eq!(unit_file_name(1), "unit-0001.mp3");
        assert_eq!(unit_file_name(67), "unit-0067.mp3");
        assert_eq!(unit_file_name(12_345), "unit-12345.mp3");
    }

    /// الوحدة تكتمل **عند حافة الشبكة بالضبط**: مهما كانت تقطيعات الوارد،
    /// الترميز يُنادى مرة واحدة لكل وحدة بطولها الكامل ومرساتها الصحيحة.
    #[test]
    fn units_complete_exactly_at_each_grid_boundary() {
        let mut enc = FakeEncoder::new();
        {
            let mut agg = UnitAggregator::new(UNIT, &mut enc);
            let p = plan(0, 0, 3 * UNIT);
            for (offset, len) in [(0usize, 700usize), (700, 500), (1200, 1500), (2700, 300)] {
                agg.push(&p, offset, &chunk(len)).expect("لا خطأ من التجميع");
            }
            let snap = agg.snapshot();
            assert_eq!(
                snap.units,
                vec![
                    UnitInfo {
                        k: 1,
                        total: 2000,
                        done: true
                    },
                    UnitInfo {
                        k: 2,
                        total: 2000,
                        done: true
                    },
                    UnitInfo {
                        k: 3,
                        total: 2000,
                        done: true
                    },
                ],
                "ثلاث وحدات مكتملة بمراسي الشبكة: {:?}",
                snap.units
            );
            assert!(snap.degraded.is_none());
        }
        assert_eq!(
            enc.calls,
            vec![(1, UNIT), (2, UNIT), (3, UNIT)],
            "ترميز مرة واحدة لكل وحدة بطولها الكامل"
        );
    }

    /// الشريحة العابرة لحدّ وحدة تُقتطع عنده بالضبط — لا عيّنة تنتقل بين
    /// وحدتين ولا تُرمّز وحدةٌ قبل اكتمالها.
    #[test]
    fn a_slice_spanning_a_boundary_is_split_exactly() {
        let mut enc = FakeEncoder::new();
        {
            let mut agg = UnitAggregator::new(UNIT, &mut enc);
            let p = plan(0, 0, 3 * UNIT);
            agg.push(&p, 0, &chunk(1500)).expect("الشريحة الأولى");
            assert_eq!(agg.snapshot().units.len(), 1, "الوحدة 1 اكتملت عند الحدّ");
            agg.push(&p, 1500, &chunk(1500)).expect("الشريحة الثانية");
            assert_eq!(agg.snapshot().units.len(), 3, "القسمة عند الحدود كاملة");
        }
        assert_eq!(
            enc.calls,
            vec![(1, UNIT), (2, UNIT), (3, UNIT)],
            "ترميز مرة واحدة لكل وحدة بطولها الكامل"
        );
    }

    /// مقطع داخلي ينتهي على حافة وحدة فلا يُفرَّغ شيء عنده؛ والبقايا لا
    /// تُرمَّز إلا عند `finish` — وهي الوحدة الأخيرة القصيرة بمرساتها.
    #[test]
    fn the_final_short_unit_flushes_on_finish_with_its_grid_anchor() {
        let mut enc = FakeEncoder::new();
        {
            let mut agg = UnitAggregator::new(UNIT, &mut enc);
            let p = plan(0, 0, 2 * UNIT + 500);
            agg.push(&p, 0, &chunk(2 * UNIT + 500)).expect("الشريحة");
            assert_eq!(agg.snapshot().units.len(), 2, "لا ترميز للبقايا قبل الإتمام");
            agg.finish();
            let snap = agg.snapshot();
            assert_eq!(snap.units.len(), 3);
            assert_eq!(snap.units.last().expect("الوحدة الأخيرة").k, 3);
            assert!(snap.units.last().unwrap().done);
        }
        assert_eq!(enc.calls, vec![(1, UNIT), (2, UNIT), (3, 500)]);
    }

    /// فشلُ كتابة/ترميز وحدة **يُنحدر ويُعلَن ولا يخرج خطأً**: الأول يحسم،
    /// وما بعد الانحدار صمتٌ مطيع بلا استدعاءات ولا تراكم ذاكرة.
    #[test]
    fn a_unit_write_failure_degrades_and_never_propagates() {
        let mut enc = FakeEncoder::new();
        enc.fail_on = Some(2);
        {
            let mut agg = UnitAggregator::new(UNIT, &mut enc);
            let p = plan(0, 0, 4 * UNIT);
            // دفعةٌ واحدة تعبر الوحدة الفاشلة — ولا `Err` يخرج مهما حدث.
            agg.push(&p, 0, &chunk(2500))
                .expect("فشل الكتابة لا يخرج خطأً");
            let snap = agg.snapshot();
            assert_eq!(snap.units.len(), 1, "الوحدة 1 اكتملت قبل الفشل");
            assert!(
                snap.degraded.as_deref() == Some("مُرمِّز يفشل على الوحدة 2"),
                "الانحدار مُعلَن بساببه: {:?}",
                snap.degraded
            );
            // ما بعد الانحدار: الوارد يُستقبل بلا استدعاء مُرمِّز ولا ذاكرة.
            agg.push(&p, 2500, &chunk(1500)).expect("صمتٌ مطيع");
            agg.finish();
            assert_eq!(agg.snapshot().units.len(), 1, "لا وحدات بعد الانحدار");
        }
        assert_eq!(enc.calls, vec![(1, UNIT)], "المُرمِّز لم يُنادَ بعد الفشل");
    }

    /// الأولوية القادمة تعالج المقاطع بترتيبٍ حرّ — والمراسي من الشبكة
    /// المطلقة لا من مجرى الوصول: وحدات المقطع 2 تُرمَّز بمراسيها قبل
    /// وحدات المقطع 1 وتبقى أرقامها الصحيحة.
    #[test]
    fn out_of_order_segments_still_produce_grid_indexed_units() {
        let mut enc = FakeEncoder::new();
        {
            let mut agg = UnitAggregator::new(UNIT, &mut enc);
            agg.push(&plan(1, 3 * UNIT, 6 * UNIT), 0, &chunk(3 * UNIT))
                .expect("المقطع 2 أولاً (أولوية)");
            agg.push(&plan(0, 0, 3 * UNIT), 0, &chunk(3 * UNIT))
                .expect("المقطع 1 ثانياً");
        }
        let ks: Vec<usize> = enc.calls.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            ks,
            vec![4, 5, 6, 1, 2, 3],
            "مراسي الشبكة المطلقة باستقلالٍ تامّ عن ترتيب الوصول"
        );
    }

    /// خرقُ هندسة الإصدار (شريحة خارج نطاق المقطع) خطأُ مُرسِل يُعلَن
    /// عالياً — **ليس** انحدارَ كتابة (فشل الترميز وحده يُنحدر).
    #[test]
    fn an_out_of_range_slice_is_a_sender_error_not_a_degradation() {
        let mut enc = FakeEncoder::new();
        let mut agg = UnitAggregator::new(UNIT, &mut enc);
        let p = plan(0, 0, 2 * UNIT);
        let err = agg.push(&p, 1500, &chunk(600)).unwrap_err();
        assert!(
            matches!(err, SepError::InvalidInput(_)),
            "الخطأ من نوع المُرسِل: {err:?}"
        );
        assert!(
            agg.snapshot().degraded.is_none(),
            "خرق الهندسة ليس فشل كتابة: {:?}",
            agg.snapshot().degraded
        );
    }

    /// المُرمِّز الإنتاجيّ ضد ffmpeg الحقيقيّ بمسطرة المشروع نفسها
    /// (`libmp3lame` 320k): ملفٌ نهائيّ بحجمٍ مُعلَن، ولا أثر للـwav
    /// المؤقّت ولا لملف `.part` — إعادة التسمية الذرّية هي إعلان الاكتمال.
    #[test]
    fn a_unit_encoder_writes_a_real_mp3_and_leaves_no_partial() {
        if crate::media::resolve_tool("ffmpeg").is_err() {
            if std::env::var_os("CI").is_some() {
                panic!(
                    "bin/ffmpeg.exe مفقود في CI — يجب جلبه قبل تشغيل اختبارات Rust (node scripts/fetch-resources.cjs --only=model,ffmpeg,ffprobe)"
                );
            }
            eprintln!(
                "تخطٍّ محلي: bin/ffmpeg.exe غير موجود — شغّل `pnpm fetch:resources` لتشغيل هذا الاختبار"
            );
            return;
        }
        let dir = std::env::temp_dir().join(format!("hl_unit_encode_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let n = crate::segments::DEMIX_STEP; // وحدة خطوة كاملة (4.4408 ث)
        let l: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.011).sin()).collect();
        let r = l.clone();
        let mut enc = ProductionUnitEncoder {
            dir: dir.clone(),
            sr: 44_100,
        };
        let total = enc.encode(1, &[l, r]).expect("الترميز ينجح بمسطرة المشروع");
        let file = dir.join(unit_file_name(1));
        let meta = std::fs::metadata(&file).expect("الملف النهائي موجود");
        assert_eq!(meta.len() as usize, total, "الحجم المُعلَن = المقيس");
        assert!(
            total > 10_000,
            "وحدة 195,840 عيّنة 320k لا تكون أقل من عشرة آلاف بايت: {total}"
        );
        assert!(!dir.join("unit-0001.tmp.wav").exists(), "لا wav مؤقّت باقٍ");
        assert!(
            !dir.join("unit-0001.enc.mp3").exists(),
            "لا وسيط باقٍ بعد الإتمام"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct FakeClipEncoder {
        calls: Vec<(usize, usize)>,
        fail_on: Option<usize>,
    }

    impl ClipChunkEncode for FakeClipEncoder {
        fn encode_clip_chunk(
            &mut self,
            k: usize,
            samples: &[Vec<f32>; 2],
            _sr: u32,
        ) -> Result<usize, String> {
            if self.fail_on == Some(k) {
                return Err(format!("فشل ترميز مقطع {k}"));
            }
            let len = samples[0].len();
            self.calls.push((k, len));
            Ok(len * 2)
        }
    }

    #[test]
    fn clip_chunk_sink_cuts_silence_handles_out_of_order_and_persists_manifest() {
        let dir = std::env::temp_dir().join(format!("hl_clip_sink_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join(CLIP_CHUNKS_MANIFEST);

        let sr = 44_100u32;
        // Chunk 0 (4.0s): 1.2s tone + 1.5s zero + 1.3s tone -> cuts middle silence -> 2 kept sub-spans
        let mut c0_l: Vec<f32> = (0..(sr as usize * 12 / 10))
            .map(|i| 0.5 * (i as f32 * 0.05).sin())
            .collect();
        c0_l.extend(std::iter::repeat_n(0.0f32, sr as usize * 15 / 10));
        c0_l.extend((0..(sr as usize * 13 / 10)).map(|i| 0.5 * (i as f32 * 0.05).sin()));
        let c0 = [c0_l.clone(), c0_l];

        // Chunk 1 (3.0s): continuous tone -> no cuts -> fallback kept [(4.0, 7.0)]
        let c1_l: Vec<f32> = (0..(sr as usize * 3))
            .map(|i| 0.5 * (i as f32 * 0.04).sin())
            .collect();
        let c1 = [c1_l.clone(), c1_l];

        let mut enc = FakeClipEncoder {
            calls: Vec::new(),
            fail_on: None,
        };
        let sink = ClipChunkSink::new(&mut enc, Some(manifest.clone()));
        let p0 = SegmentPlan {
            index: 0,
            emit_start: 0,
            emit_end: c0[0].len(),
            first_window: 0,
            last_window: 0,
        };
        let p1 = SegmentPlan {
            index: 1,
            emit_start: c0[0].len(),
            emit_end: c0[0].len() + c1[0].len(),
            first_window: 0,
            last_window: 0,
        };

        // Priority order: chunk 1 arrives before chunk 0
        sink.chunk_vocals_ready(&p1, &c1, sr).unwrap();
        let snap1 = sink.reader().lock().unwrap().clone();
        assert_eq!(snap1.chunks.len(), 1);
        assert_eq!(snap1.chunks[0].k, 1);
        assert!(!snap1.chunks[0].contiguous);
        assert!((snap1.chunks[0].cut_start - 4.0).abs() < 1e-6);
        assert!(
            snap1.kept.is_empty(),
            "non-contiguous prefix must not pollute contiguous kept"
        );

        // Chunk 0 arrives -> contiguous chain heals 0 -> 1
        sink.chunk_vocals_ready(&p0, &c0, sr).unwrap();
        sink.mark_done();
        let snap2 = read_clip_chunks_manifest(&dir).unwrap();
        assert!(snap2.done);
        assert_eq!(snap2.chunks.len(), 2);
        assert!(snap2.chunks.iter().all(|c| c.contiguous));
        assert_eq!(snap2.chunks[0].chunk_kept.len(), 2);
        assert_eq!(snap2.chunks[1].chunk_kept.len(), 1);
        assert_eq!(snap2.kept.len(), 3);
        assert!((snap2.chunks[1].cut_start - snap2.chunks[0].cut_dur).abs() < 1e-6);
        for w in snap2.kept.windows(2) {
            assert!(
                w[0].1 <= w[1].0,
                "kept ranges must be non-overlapping and monotonic"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn async_unit_sink_encodes_on_background_worker_and_joins_on_finish() {
        use std::sync::atomic::{AtomicBool, Ordering as AOrdering};
        use std::sync::Arc;
        use std::time::Duration;

        struct BlockingEncoder {
            main_thread: std::thread::ThreadId,
            samples_ready_done: Arc<AtomicBool>,
            encode_threads: Vec<std::thread::ThreadId>,
            entered: Arc<AtomicBool>,
            allow_finish: Arc<AtomicBool>,
        }
        impl UnitEncode for BlockingEncoder {
            fn encode(&mut self, k: usize, samples: &[Vec<f32>; 2]) -> Result<usize, String> {
                self.encode_threads.push(std::thread::current().id());
                assert_ne!(
                    std::thread::current().id(),
                    self.main_thread,
                    "encode must run on background worker thread"
                );
                self.entered.store(true, AOrdering::Release);
                // Wait until caller's samples_ready has returned (proving it did
                // not block on MP3 encoding).
                for _ in 0..200 {
                    if self.samples_ready_done.load(AOrdering::Acquire) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if k == 2 {
                    for _ in 0..200 {
                        if self.allow_finish.load(AOrdering::Acquire) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Ok(samples[0].len() * 2)
            }
        }

        let samples_ready_done = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(AtomicBool::new(false));
        let allow_finish = Arc::new(AtomicBool::new(false));
        let enc = BlockingEncoder {
            main_thread: std::thread::current().id(),
            samples_ready_done: Arc::clone(&samples_ready_done),
            encode_threads: Vec::new(),
            entered: Arc::clone(&entered),
            allow_finish: Arc::clone(&allow_finish),
        };
        let sink = UnitSink::new(UNIT, enc);
        let p = plan(0, 0, 3 * UNIT);
        // Push 2 full units: samples_ready must return immediately even while the
        // worker thread is waiting on samples_ready_done.
        sink.samples_ready(&p, 0, &chunk(2 * UNIT)).unwrap();
        // Wait briefly for worker to enter encode(1), confirm it runs concurrently.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !entered.load(AOrdering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            entered.load(AOrdering::Acquire),
            "worker thread must start encoding before samples_ready returns"
        );
        samples_ready_done.store(true, AOrdering::Release);

        // Push a short tail unit (fills on finish).
        sink.samples_ready(&p, 2 * UNIT, &chunk(UNIT / 2)).unwrap();
        allow_finish.store(true, AOrdering::Release);
        sink.finish();

        let snap = sink.reader().lock().unwrap().clone();
        assert!(snap.degraded.is_none(), "degraded: {:?}", snap.degraded);
        assert_eq!(snap.units.len(), 3);
        assert_eq!(snap.units[2].k, 3);
        assert_eq!(snap.units[2].total, UNIT); // (UNIT/2) * 2
    }

    #[test]
    fn async_clip_chunk_sink_encodes_in_background_and_persists_on_mark_done() {
        let dir = std::env::temp_dir().join(format!("hl_aclipsink_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join(CLIP_CHUNKS_MANIFEST);
        let sr = 44_100u32;
        let c0_l: Vec<f32> = (0..(sr as usize * 2))
            .map(|i| 0.5 * (i as f32 * 0.05).sin())
            .collect();
        let c0 = [c0_l.clone(), c0_l];
        let p0 = plan(0, 0, c0[0].len());

        struct SleepClipEnc;
        impl ClipChunkEncode for SleepClipEnc {
            fn encode_clip_chunk(
                &mut self,
                _k: usize,
                samples: &[Vec<f32>; 2],
                _sr: u32,
            ) -> Result<usize, String> {
                std::thread::sleep(std::time::Duration::from_millis(20));
                Ok(samples[0].len() * 2)
            }
        }

        let sink = AsyncClipChunkSink::new(SleepClipEnc, Some(manifest.clone()));
        sink.chunk_vocals_ready(&p0, &c0, sr).unwrap();
        sink.mark_done();
        let snap = read_clip_chunks_manifest(&dir).expect("manifest persisted");
        assert!(snap.done);
        assert_eq!(snap.chunks.len(), 1);
        assert!(snap.degraded.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clip_chunk_sink_degrades_gracefully_on_encoder_failure() {
        let mut enc = FakeClipEncoder {
            calls: Vec::new(),
            fail_on: Some(0),
        };
        let sink = ClipChunkSink::new(&mut enc, None);
        let p0 = SegmentPlan {
            index: 0,
            emit_start: 0,
            emit_end: 44100,
            first_window: 0,
            last_window: 0,
        };
        let v = [vec![0.4f32; 44100], vec![0.4f32; 44100]];
        sink.chunk_vocals_ready(&p0, &v, 44100)
            .expect("encoder failure must degrade, never fail separation");
        let snap = sink.reader().lock().unwrap().clone();
        assert!(snap.degraded.as_deref() == Some("فشل ترميز مقطع 0"));
        assert!(snap.chunks.is_empty());
    }
}
