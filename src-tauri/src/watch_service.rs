//! Sprint D2 — watch folder service.
//!
//! Runs entirely in Rust: filesystem events (notify) + a periodic rescan
//! safety net (notify misses events under OneDrive/antivirus/network
//! drives) + the disk guard (max file size + free-space check BEFORE
//! separation — "أداة رأيية بلا حارس تملأ القرص بأدب") + sequential
//! background processing with progress/done/skip events for the UI.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

// (استيراد notify::Watcher لم يعد لازماً بعد ب2: نداءات `watch` كلها الآن
// على كائنات دور `dyn Watcher`.)

use crate::pipeline::{Mode, OutFormat, OutKind};
use crate::settings::Settings;
use crate::slots;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static HANDLE: OnceLock<Mutex<Option<WatchHandle>>> = OnceLock::new();

pub fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

struct WatchHandle {
    stop: Arc<AtomicBool>,
    /// Abort only the file being processed right now (the watcher thread
    /// itself keeps running). Reset after every file by the watch loop.
    cancel_file: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    fingerprint: String,
    /// **ب2 — تعليم الحالة**: هل نجا تثبيت مراقب نظام الملفات؟ فشلٌ فيه لا
    /// يقتل الخدمة (المسح الدوري يغطي) لكن الطريق السريع (الأحداث الفورية)
    /// ساقط، و`apply_settings` يقرأ العلم ليعيد الإنشاء ويستعيده.
    watcher_ok: Arc<AtomicBool>,
}

impl WatchHandle {
    fn watcher_ok(&self) -> bool {
        self.watcher_ok.load(Ordering::SeqCst)
    }
}

/// **ب2 — قرار إعادة إنشاء الخدمة، نقية للاختبار**: الإعدادات لم تتغير
/// والمراقب حيّ ⇒ لا شيء؛ **الإعدادات كما هي والمراقب فاشل ⇒ إعادة إنشاء**
/// (المجلد ربما توافر متأخراً — درج شبكة لم يُركَّب عند الإقلاع ففشل
/// التسجيل، ثم ظهر) فتُستعاد المراقبة الفورية بدل خدمةٍ تعيش بالمسح وحده.
fn should_restart_service(fp_matches: bool, watcher_ok: bool) -> bool {
    !(fp_matches && watcher_ok)
}

/// **ب4 — إيقاف مقبض قائم بلا انتظار**: العلم مضبوط فوراً، والخيط القديم
/// يخرج عند أول بوّابة إيقاف في حلقة المراقبة (وبمهمّته الجارية عبر علم
/// التقدّم)، والانضمام يجري في **خيط منظّف جانبي** يعيد `JoinHandle` له
/// (للاختبار) — كان `join()` المباشر يمسك المستدعي مدة مهمّة DSP كاملة.
/// يجمع المورد بلا امساك، ويعيد خيط المنظّف (إن وُجد).
fn stop_handle_without_blocking(h: &mut WatchHandle) -> Option<std::thread::JoinHandle<()>> {
    h.stop.store(true, Ordering::SeqCst);
    h.join.take().and_then(|j| {
        std::thread::Builder::new()
            .name("watch-join".into())
            .spawn(move || {
                let _ = j.join();
            })
            .ok()
    })
}

/// The one way to reach the watch handle.
///
/// Audit 2026-09-15 (٤.ب.٩): poison-tolerant. The three call sites below used
/// `.lock().unwrap()`, so one thread panicking while holding this lock turned
/// every later caller — cancel, settings apply, watcher start — into a
/// permanent panic loop. A poisoned lock still holds valid data.
fn handle_lock() -> std::sync::MutexGuard<'static, Option<WatchHandle>> {
    HANDLE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// Cancel the currently processing watched file, if any (functional gap:
/// the watch path used to have no cancel affordance at all).
pub fn cancel_current() {
    if let Some(h) = handle_lock().as_ref() {
        h.cancel_file.store(true, Ordering::SeqCst);
        tracing::warn!(target: "watch", "أُرسل إلغاء ملف المراقبة الجاري");
    }
    // `F-P1-13d`: إلغاء مهام `"watch"` النشطة في `slots` لإنهاء الانتظار أو قتل الأداة فوراً.
    for j in slots::active_jobs() {
        if j.label == "watch" {
            slots::cancel_job(j.id);
        }
    }
}

/// Persistent done-set: inputs already processed in EARLIER sessions must not
/// be reprocessed on every boot (functional gap: hours wasted + outputs
/// overwritten). Keyed by the same `key_of` (path|size|mtime); namespaced by
/// the settings fingerprint so a mode/quality change re-runs everything once.
fn done_path() -> PathBuf {
    crate::paths::data_dir().join("watch_done.json")
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct DoneSet {
    fp: String,
    keys: HashSet<String>,
}

fn load_done_keys_at(path: &Path, fp: &str) -> HashSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<DoneSet>(&s).ok())
        .filter(|d| d.fp == fp)
        .map(|d| d.keys)
        .unwrap_or_default()
}

fn save_done_keys_at(path: &Path, fp: &str, keys: &HashSet<String>) {
    let d = DoneSet {
        fp: fp.into(),
        keys: keys.clone(),
    };
    if let Ok(bytes) = serde_json::to_vec(&d) {
        // ب7: عبر المساعد الموحّد (tmp فريد + sync_all + rename) — كانت
        // tmp+rename يدويّة بنفس البروتوكول، والمراقب لا يرى غير الوسائط
        // أصلاً فلا يفرّق اسم المؤقت.
        let _ = crate::atomic::write_atomic(path, &bytes, "json");
    }
}

const MEDIA_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "ts", "mp3", "wav", "flac", "m4a", "aac", "ogg",
    "opus", "wma",
];

fn is_media(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| MEDIA_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Never touch our own outputs, directories, or obvious temp files (`F-P1-15`).
fn candidate_ok(p: &Path) -> bool {
    if !p.is_file() {
        return false;
    }
    if !is_media(p) {
        return false;
    }
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with('.') || name.starts_with('~') {
        return false;
    }
    if matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("partial") | Some("download") | Some("crdownload") | Some("tmp")
    ) {
        return false;
    }
    !(name.contains("_haramlite")
        || name.contains("_preview")
        || name.contains("(vocals)")
        || name.contains("(instrumental)")
        || name.contains("(clean)"))
}

fn key_of(p: &Path) -> Option<String> {
    let md = std::fs::metadata(p).ok()?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(format!("{}|{}|{}", p.display(), md.len(), mtime))
}

fn emit(event: &str, payload: serde_json::Value) {
    use tauri::Emitter;
    if let Some(app) = APP.get() {
        let _ = app.emit(event, payload);
    }
}

fn sys_notify(title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    if let Some(app) = APP.get() {
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

#[cfg(target_os = "windows")]
fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut total_free) };
    if ok != 0 {
        Some(free)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn free_bytes(_dir: &Path) -> Option<u64> {
    None
}

/// **ميزانية استقرار الحجم** — وهي الميزانية نفسها التي كان يمثّلها
/// `for _ in 0..20` بنوم 1500ms (٣٠ ث)، لكن **مكتوبةً على الساعة**: دورةٌ
/// تأخّرت على آلة محمَّلة **لا تُنقص** عدد المحاولات، والدورات تُستأنف حتى
/// تنقضي الميزانية — فالسقف زمنه معلَن لا عددُ لفّات.
const STABLE_BUDGET: Duration = Duration::from_secs(30);
/// دورة الاستطلاع بين قراءتين (نفس ما كان: 1500ms).
const STABLE_POLL: Duration = Duration::from_millis(1500);

/// Wait until the file size stops changing (copy/download in progress).
fn wait_stable(p: &Path, stop: &AtomicBool, cancel_file: &AtomicBool) -> Result<u64, String> {
    let mut last = 0u64;
    let deadline = std::time::Instant::now() + STABLE_BUDGET;
    while std::time::Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return Err("توقف المراقبة".into());
        }
        if cancel_file.load(Ordering::SeqCst) {
            return Err("أُلغي ملف المراقبة".into());
        }
        let len = std::fs::metadata(p)
            .map(|m| m.len())
            .map_err(|e| format!("تعذر قراءة الملف: {e}"))?;
        if last > 0 && len == last {
            return Ok(len);
        }
        last = len;
        std::thread::sleep(STABLE_POLL);
    }
    Err("لم يستقر حجم الملف — قد يكون ما يزال قيد التنزيل".into())
}

#[derive(Clone)]
struct WatchOpts {
    mode: Mode,
    kind: OutKind,
    keep_inst: bool,
    cuda: bool,
    notify: bool,
    max_mb: u64,
    rescan_secs: u64,
}

fn skip(p: &Path, reason: &str) {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    tracing::warn!(target: "watch", "skip {name}: {reason}");
    emit(
        "watch-skip",
        serde_json::json!({ "path": name, "reason": reason }),
    );
}

/// **ب3 (0.3.0) — مصير ملف مُراقَب بعد المحاولة**: هو ما يقود ما يُحفَظ في
/// المجموعة الدائمة (`watch_done.json`). كانت النهايات كلها (نجاحاً كانت أم
/// فشلاً أم رفضَ حارس) تدخل الملف الدائم — ف**فشلٌ نهائي لم يُعَد مُحاولةُه
/// على إقلاعٍ تالٍ أبداً** رغم أن سببه (قرص ممتلئ، أداة غائبة، ملف تالف
/// عابراً) قد يزول.
#[derive(Debug, PartialEq, Eq)]
enum WatchOutcome {
    /// نجح الفصل — **الوحيد** الذي يدخل الملف الدائم (لا إعادة على إقلاع).
    Success,
    /// فشل نهائي — في ذاكرة الجلسة حصراً: تُخطى هذه الجلسة **وتُعاد محاولته
    /// في إقلاع قادم**، والسجل يحمل التحذير.
    FailedTerminal,
    /// رفضه الحارس (حجم/مساحة) — في ذاكرة الجلسة حصراً كذلك: الحكم يُعاد على
    /// كل إقلاع فتظهر حالة الملف من جديد (المساحة قد تتحرر، ورفعُ الحدّ
    /// يغيّر البصمة فتبطل المجموعة أصلاً) — **النجاح وحده** يدخل الدائم.
    GuardRejected,
    /// مؤقّت (قيد النسخ/أُلغي/توقف) — يُنسي مفتاحه المسبق ليُعاد لاحقاً.
    Transient,
}

impl WatchOutcome {
    /// يُحفَظ في المجموعة الدائمة؟ — **النجاح وحده** (ب3).
    fn persist_done(&self) -> bool {
        matches!(self, WatchOutcome::Success)
    }
    /// يُمسَك في ذاكرة الجلسة (لا إعادة محاولة قبل الإقلاع)؟
    fn session_skip(&self) -> bool {
        !matches!(self, WatchOutcome::Transient)
    }
    /// ملاحظة السجل عند التخطي الجلسي — نصّ التحذير المعلن (ب3).
    fn session_note(&self) -> Option<&'static str> {
        match self {
            WatchOutcome::FailedTerminal => Some(FAILED_TERMINAL_NOTE),
            WatchOutcome::GuardRejected => Some(GUARD_SESSION_NOTE),
            _ => None,
        }
    }
}

/// ب3: تحذير الفشل النهائي — نصّه ثابت ليُقاس.
const FAILED_TERMINAL_NOTE: &str = "فشل نهائي — تُخطى هذه الجلسة وستُعاد محاولته في إقلاع قادم";
const GUARD_SESSION_NOTE: &str = "رفضه الحارس — تُخطى هذه الجلسة ويُعاد الحكم عليه في إقلاع قادم";

/// Process one watched file and report its outcome (ب3): the caller decides
/// what is remembered from the outcome alone.
fn process_watched(
    p: PathBuf,
    opts: &WatchOpts,
    stop: &AtomicBool,
    cancel_file: &AtomicBool,
) -> WatchOutcome {
    // A `watch-start` event feeds the unified external-jobs feed in the GUI
    // (functional gap: external jobs used to be invisible).
    emit(
        "watch-start",
        serde_json::json!({ "path": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }),
    );
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    tracing::info!(target: "watch", "processing: {name}");

    // ── stability FIRST: the file may still be copying in. The guards below
    // MUST run after this — measuring metadata while a big file is being
    // copied reads a tiny size (even 0), so the file sailed through the size
    // and free-space guards unguarded (TOCTOU). Use the settled length that
    // wait_stable returns instead of re-reading metadata.
    let len = match wait_stable(&p, stop, cancel_file) {
        Ok(len) => len,
        Err(e) => {
            skip(&p, &e);
            return WatchOutcome::Transient;
        }
    };

    // ── disk guard 1: maximum file size (measured AFTER the copy settled) ──
    if len > opts.max_mb * 1024 * 1024 {
        skip(
            &p,
            &format!(
                "الحجم ({:.0}MB) أكبر من الحد الأقصى ({:.0}MB)",
                len as f64 / 1048576.0,
                opts.max_mb as f64
            ),
        );
        return WatchOutcome::GuardRejected;
    }

    // ── disk guard 2: free space on the output volume ──
    let out_dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    if let Some(free) = free_bytes(&out_dir) {
        let need = (len * 3).max(1024 * 1024 * 1024);
        if free < need {
            skip(
                &p,
                &format!(
                    "مساحة القرص غير كافية (المطلوب ~{:.1}GB، المتاح {:.1}GB)",
                    need as f64 / 1073741824.0,
                    free as f64 / 1073741824.0
                ),
            );
            return WatchOutcome::GuardRejected;
        }
    }

    // م١: كل ملف يراقبه المجلد يأخذ فتحة جهاز — فملفٌّ يُرمى في المجلد أثناء
    // فصل يدوي من الواجهة ينتظر ولا يفتح جلسة ORT ثانية على البطاقة.
    let out = slots::run_separation(
        "watch",
        &p,
        &out_dir,
        slots::SeparateOptions {
            mode: opts.mode,
            kind: opts.kind,
            keep_instrumental: opts.keep_inst,
            keep_vocals: true,
            use_cuda: opts.cuda,
        },
        slots::SeparateHooks {
            progress: &|pct| {
                emit(
                    "watch-progress",
                    serde_json::json!({ "path": name, "pct": pct.clamp(0.0, 1.0) }),
                );
                !stop.load(Ordering::SeqCst) && !cancel_file.load(Ordering::SeqCst)
            },
            stage: &|_, _| {},
            sink: None,
            priority: None,
        },
    );

    match out {
        Ok(o) => {
            emit(
                "watch-done",
                serde_json::json!({
                    "path": name,
                    "ok": true,
                    "seconds": o.seconds,
                    "vocals": o.vocals.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    "video": o.video.as_ref().map(|p| p.to_string_lossy().into_owned()),
                }),
            );
            tracing::info!(target: "watch", "done: {name} in {:.1}s", o.seconds);
            if opts.notify {
                sys_notify("اكتملت المعالجة (مجلد المراقبة)", &name);
            }
            WatchOutcome::Success
        }
        Err(e) => {
            let outcome = watch_error_outcome(
                &e,
                stop.load(Ordering::SeqCst),
                cancel_file.load(Ordering::SeqCst),
            );
            let cancelled = outcome == WatchOutcome::Transient;
            emit(
                "watch-done",
                serde_json::json!({
                    "path": name,
                    "ok": false,
                    "cancelled": cancelled,
                    "error": e.to_string()
                }),
            );
            if cancelled {
                tracing::info!(target: "watch", "cancelled: {name}");
            } else {
                tracing::warn!(target: "watch", "failed: {name}: {e}");
                if opts.notify {
                    sys_notify("فشلت المعالجة (مجلد المراقبة)", &name);
                }
            }
            outcome
        }
    }
}

/// `F-P1-13d`: يميّز الإلغاء عن الفشل النهائي في مجلد المراقبة حتى يعيد
/// `WatchOutcome::Transient` ولا يسمّم `seen`.
fn is_watch_cancelled(err: &str, stopped: bool, cancelled_file: bool) -> bool {
    stopped
        || cancelled_file
        || err == crate::pipeline::CANCELLED_BY_USER
        || err == crate::proc::CANCELLED
}

fn watch_error_outcome(err: &str, stopped: bool, cancelled_file: bool) -> WatchOutcome {
    if is_watch_cancelled(err, stopped, cancelled_file) {
        WatchOutcome::Transient
    } else {
        WatchOutcome::FailedTerminal
    }
}

fn sweep(dir: &Path, tx: &mpsc::Sender<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if !candidate_ok(&p) {
            continue;
        }
        // dedup happens in the receive loop via `seen` — a sweep must not
        // pre-mark keys, or the loop would skip every swept file.
        let _ = tx.send(p);
    }
}

fn run_watch(
    stop: Arc<AtomicBool>,
    cancel_file: Arc<AtomicBool>,
    watcher_ok: Arc<AtomicBool>,
    dir: PathBuf,
    opts: WatchOpts,
    fp: String,
) {
    let (tx, rx) = mpsc::channel::<PathBuf>();
    // initial sweep — pick up anything already sitting in the folder
    sweep(&dir, &tx);

    // filesystem events (fast path)
    let tx2 = tx.clone();
    let install = move || {
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                let interesting = ev.kind.is_create()
                    || matches!(
                        ev.kind,
                        notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                    );
                if interesting {
                    for path in ev.paths {
                        let _ = tx2.send(path);
                    }
                }
            }
        })
        .map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>)
        .map_err(|e| e.to_string())
    };
    let _ = watch_receive_loop(
        &stop,
        &cancel_file,
        &watcher_ok,
        &dir,
        &opts,
        &fp,
        rx,
        &tx,
        install(),
        &|p, o, s, c| process_watched(p.to_path_buf(), o, s, c),
    );
}

/// حلقة استقبال مجلد المراقبة — بعقدَي حقن (ب2): نتيجة تثبيت المراقب
/// (`Ok`/`Err`) ودالّة المعالجة، فتُقاس الحلقة كاملة بلا خط أنابيب.
///
/// **ب2 (0.3.0) — النمط نفسه في ب1**: فشلُ إنشاء المراقب أو تسجيله كان
/// `return` مبكّراً يقتل الحلقة ⇒ المسح الدوري (شبكة الأحداث المفقودة من
/// OneDrive/مضاد الفيروسات) لا يعمل أبداً ⇒ ملفٌّ يُرمى في المجلد بعد ذلك
/// يبقى بلا معالجة صامتاً. الآن: تحذير مُسمّى **ودخول الحلقة** في الحالتين.
///
/// (`too_many_arguments` معلن هنا عمداً: الوسائط العشرة هي عقد الحقن نفسه —
/// حالة الإيقاف والمجلد والخيارات والبصمة والقناتان ونتيجة التثبيت ودالّة
/// المعالجة — وهي ما يجعل الحلقة قابلة للقياس بلا خط أنابيب.)
#[allow(clippy::too_many_arguments)]
fn watch_receive_loop(
    stop: &AtomicBool,
    cancel_file: &AtomicBool,
    watcher_ok: &AtomicBool,
    dir: &Path,
    opts: &WatchOpts,
    fp: &str,
    rx: mpsc::Receiver<PathBuf>,
    tx: &mpsc::Sender<PathBuf>,
    install: Result<Box<dyn notify::Watcher + Send>, String>,
    process: &dyn Fn(&Path, &WatchOpts, &AtomicBool, &AtomicBool) -> WatchOutcome,
) -> bool {
    let mut seen: HashSet<String> = HashSet::new();
    let mut active: HashSet<PathBuf> = HashSet::new();
    // Persistent done-set (functional gap): inputs finished in earlier
    // sessions are skipped — the boot sweep below must not reprocess them.
    let mut done = load_done_keys_at(&done_path(), fp);

    // المراقب الحيّ يُمسَك هنا حتى نهاية الحلقة (عمرُه عمرُها)، والنجاح
    // يُعلَّم **فوراً قبل دخول الحلقة** ليقرأه `apply_settings` (`F-P1-15`).
    let (_live_watcher, installed_ok): (Option<Box<dyn notify::Watcher + Send>>, bool) =
        match install {
            Ok(mut watcher) => {
                let ok = watcher
                    .watch(dir, notify::RecursiveMode::NonRecursive)
                    .is_ok();
                if !ok {
                    tracing::warn!(
                        target: "watch",
                        "فشل تسجيل مراقبة المجلد {} — الالتقاط بالمسح الدوري",
                        dir.display()
                    );
                }
                (Some(watcher), ok)
            }
            Err(e) => {
                tracing::warn!(
                    target: "watch",
                    "فشل إنشاء مراقب المجلد ({e}) — الالتقاط بالمسح الدوري"
                );
                (None, false)
            }
        };
    watcher_ok.store(installed_ok, Ordering::SeqCst);

    let mut last_rescan = std::time::Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(path) => {
                if !candidate_ok(&path) {
                    // السماح بفحص المسح الدوري حتى مع تدفّق أحداث متواصل (`F-P1-15`).
                } else if !active.contains(&path) {
                    if let Some(key) = key_of(&path) {
                        if !done.contains(&key) && seen.insert(key.clone()) {
                            active.insert(path.clone());
                            let outcome = process(&path, opts, stop, cancel_file);
                            cancel_file.store(false, Ordering::SeqCst);
                            active.remove(&path);
                            // re-key AFTER processing: wait_stable may have settled the
                            // file at a different size — remember the final key so the
                            // next rescan does not process the same file twice.
                            let final_key = key_of(&path).unwrap_or_else(|| key.clone());
                            // **ب3**: المجموعة الدائمة للنجاح وحده. الفشل النهائي ورفضُ
                            // الحارس في ذاكرة الجلسة حصراً (تحذيرٌ مُسمّى) فتُعاد محاولة
                            // الملف على إقلاعٍ تالٍ؛ والمؤقّت يُنسي مفتاحه المسبق كما كان.
                            if outcome.session_skip() {
                                seen.insert(final_key.clone());
                            } else {
                                // Transient (still copying / cancelled): forget the
                                // pre-key so a later rescan retries instead of skipping
                                // forever (functional gap: seen-poisoning).
                                seen.remove(&key);
                            }
                            if outcome.persist_done() {
                                done.insert(final_key);
                                save_done_keys_at(&done_path(), fp, &done);
                            }
                            if let Some(note) = outcome.session_note() {
                                tracing::warn!(target: "watch", "{}", note);
                            }
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // `F-P1-15`: فحص المسح الدوري خارج فرع `Timeout` وحده حتى لا تحجب
        // الأحداث المتواصلة شبكة المسح الدوري أبداً.
        if last_rescan.elapsed().as_secs() >= opts.rescan_secs {
            last_rescan = std::time::Instant::now();
            sweep(dir, tx);
        }
    }
    tracing::info!(target: "watch", "watch stopped: {}", dir.display());
    installed_ok
}

fn fingerprint(s: &Settings) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        s.watch_enabled,
        s.watch_path.as_deref().unwrap_or(""),
        s.watch_mode,
        s.watch_out_kind,
        s.keep_instrumental,
        s.cuda,
        s.notify,
        s.watch_max_size_mb,
        s.watch_rescan_secs,
    )
}

/// Start / stop / restart the watch thread to match the given settings.
pub fn apply_settings(s: &Settings) {
    let should_run = s.watch_enabled
        && s.watch_path
            .as_deref()
            .map(|p| Path::new(p).is_dir())
            .unwrap_or(false);
    let fp = fingerprint(s);

    // Take the old handle under the lock, then stop it OUTSIDE the lock —
    // **بلا join حاجب** (ب4): كان `join()` ينتظر نهاية مهمّة DSP كاملة
    // (عشرات الدقائق) فيُمسِك كل مستدعي (واجهة الإعدادات عبر `set_settings`
    // وحدها). العلم مضبوط فوراً والخيط القديم يخرج عند أول بوّابة إيقاف،
    // والانضمام في خيط منظّف جانبي يجمع المورد بلا امساك.
    let old = {
        // ٤.ب.٩: poison-tolerant (see handle_lock).
        let mut guard = handle_lock();
        if let Some(h) = guard.as_ref() {
            // **ب2 — تعليم الحالة**: ثباتُ البصمة ليس «لا تغيّر» إلا بمراقب
            // حيّ — خدمةٌ عاشت بالمسح وحدها (مراقب فاشل عند الإقلاع، درجُ
            // شبكةٍ لم يُركَّب بعد) تُعاد لمحاولة استعادة الطريق السريع.
            if !should_restart_service(h.fingerprint == fp, h.watcher_ok()) {
                return; // nothing changed
            }
        }
        guard.take()
    };

    // stop whatever was running — بلا امساك (ب4).
    if let Some(mut h) = old {
        stop_handle_without_blocking(&mut h);
    }

    if !should_run {
        tracing::info!(target: "watch", "watch disabled");
        return;
    }

    let opts = WatchOpts {
        mode: if s.watch_mode == "clip" {
            Mode::Clip
        } else {
            Mode::Song
        },
        kind: match s.watch_out_kind.as_str() {
            "audio" => OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            // "auto"|"video": pipeline smart-falls back to mp3 for audio-only inputs
            _ => OutKind::Video { max_height: None },
        },
        keep_inst: s.keep_instrumental,
        cuda: s.cuda,
        notify: s.notify,
        max_mb: s.watch_max_size_mb,
        rescan_secs: s.watch_rescan_secs,
    };
    let dir = PathBuf::from(s.watch_path.clone().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let cancel_file = Arc::new(AtomicBool::new(false));
    let watcher_ok = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let cancel2 = cancel_file.clone();
    let ok2 = watcher_ok.clone();
    let fp2 = fp.clone();
    let join = std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || run_watch(stop2, cancel2, ok2, dir, opts, fp2))
        .ok();
    // ٤.ب.٩: poison-tolerant (see handle_lock).
    let mut guard = handle_lock();
    *guard = Some(WatchHandle {
        stop,
        cancel_file,
        join,
        fingerprint: fp,
        watcher_ok,
    });
    tracing::info!(
        target: "watch",
        "watch started: {}",
        s.watch_path.as_deref().unwrap_or("")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Functional gap: the done-set must survive a restart and must reset
    /// when the settings fingerprint changes (new mode/quality = rerun).
    #[test]
    fn done_set_roundtrips_and_namespaces_by_fingerprint() {
        let dir = std::env::temp_dir().join(format!("hl_watch_done_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("watch_done.json");

        let mut keys = HashSet::new();
        keys.insert("a|1|2".to_string());
        save_done_keys_at(&path, "fp1", &keys);

        assert!(load_done_keys_at(&path, "fp1").contains("a|1|2"));
        assert!(
            load_done_keys_at(&path, "fp2").is_empty(),
            "fingerprint change must invalidate the set"
        );
        assert!(load_done_keys_at(&dir.join("missing.json"), "fp1").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **ب2 (0.3.0) — شرط القبول حرفياً**: فشلُ المراقب محقون (`Err`) ⇒ ملفٌّ
    /// جديد في المجلد يُلتقط بالمسح الدوري ويُسلَّم للمعالجة (الدالّة نفسها
    /// محقونة هنا: سطر تسجيل لا خط أنابيب — الاختبار يقيس وصول الملف إلى
    /// المعالجة لا المعالجة نفسها، وربط خط الأنابيب في ثنائي الاختبار ممنوع
    /// بمانيفست comctl32 — انظر اختبار السمّ أدناه).
    #[test]
    fn b2_an_injected_watcher_failure_still_hands_new_files_to_processing() {
        let dir = std::env::temp_dir().join(format!("hl_b2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("new_drop.mp3");
        std::fs::write(&file, b"x").unwrap();

        let opts = WatchOpts {
            mode: Mode::Song,
            kind: OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            keep_inst: false,
            cuda: false,
            notify: false,
            max_mb: 2048,
            rescan_secs: 0, // المسح كل دورة مهلة (2s) — قياس سريع
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancel_file = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let got = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
        let got2 = got.clone();
        let processed = move |p: &Path, _o: &WatchOpts, _s: &AtomicBool, _c: &AtomicBool| {
            got2.lock().unwrap().push(p.to_path_buf());
            WatchOutcome::Success
        };
        let stop2 = stop.clone();
        let cancel2 = cancel_file.clone();
        let d2 = dir.clone();
        let o2 = opts.clone();
        let watcher_ok = Arc::new(AtomicBool::new(false));
        let ok2 = watcher_ok.clone();
        let h = std::thread::spawn(move || {
            watch_receive_loop(
                &stop2,
                &cancel2,
                &ok2,
                &d2,
                &o2,
                "b2fp",
                rx,
                &tx,
                Err("injected: no watcher".into()),
                &processed,
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while got.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::SeqCst);
        let ok = h.join().unwrap_or(false);
        assert!(
            !got.lock().unwrap().is_empty(),
            "فشلُ المراقب أبقى الملف الجديد بلا معالجة — المسح الدوري لم يُسلّمه"
        );
        assert_eq!(got.lock().unwrap()[0], file, "الملف نفسه وصل للمعالجة");
        // والعلم يخرج من الحلقة: مراقب فاشل ⇒ watcher_ok=false يقرأه apply_settings.
        assert!(!ok, "الحلقة تعلّم فشل التثبيت");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **ب2 — تعليم الحالة (نقية)**: ثبات البصمة لا يمنع إعادة الإنشاء إلا
    /// بمراقب حيّ؛ خدمة عاشت بالمسح وحدها تُعاد.
    #[test]
    fn b2_a_same_fingerprint_dead_watcher_is_recreated() {
        assert!(
            !should_restart_service(true, true),
            "لا تغيّر حقيقي ⇒ لا إعادة"
        );
        assert!(
            should_restart_service(true, false),
            "البصمة كما هي والمراقب ميت ⇒ إعادة إنشاء (استعادة الطريق السريع)"
        );
        assert!(should_restart_service(false, true), "تغيّر الإعدادات ⇒ إعادة");
        assert!(should_restart_service(false, false), "تغيّر وفشل ⇒ إعادة");
    }

    /// **ب3 (0.3.0) — شرط القبول حرفياً**: فشلٌ ثم إقلاع ⇒ **يُعاد**؛ والنجاح
    /// ثم إقلاع ⇒ لا يُعاد؛ والفشل النهائي لا يدخل `watch_done.json` أبداً.
    /// «الإقلاع» هنا جلسةٌ جديدة للحلقة (seen فارغ والمجموعة تُحمَّل من
    /// القرص) — وهو بالضبط ما يفعله الإقلاع الحقيقي.
    #[test]
    fn b3_a_final_failure_is_session_memory_only_and_retries_on_boot() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = std::env::temp_dir().join(format!("hl_b3_fail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::env::set_var("HARAMLITE_DATA_DIR", &base);
        let dir = base.join("watched");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("broken.mp3");
        std::fs::write(&file, b"x").unwrap();

        let opts = WatchOpts {
            mode: Mode::Song,
            kind: OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            keep_inst: false,
            cuda: false,
            notify: false,
            max_mb: 2048,
            rescan_secs: 0,
        };
        // الجلسة الأولى: فشلٌ نهائي محقون. الملف يُعرض بمسحَين — يُعالج
        // مرة واحدة (تخطٍّ جلسي).
        let calls = Arc::new(Mutex::new(0usize));
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let c1 = calls.clone();
        let o2 = opts.clone();
        let dir2 = dir.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop_in, cancel_in) = (stop.clone(), cancel.clone());
        let h = std::thread::spawn(move || {
            let ok = AtomicBool::new(false);
            watch_receive_loop(
                &stop_in,
                &cancel_in,
                &ok,
                &dir2,
                &o2,
                "b3fp",
                rx,
                &tx,
                Err("injected".into()),
                &move |_p, _o, _s, _c| {
                    *c1.lock().unwrap() += 1;
                    WatchOutcome::FailedTerminal
                },
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while *calls.lock().unwrap() < 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(2500)); // مسحٌ ثانٍ: التخطي الجلسي
        stop.store(true, Ordering::SeqCst);
        h.join().unwrap_or(false);
        assert_eq!(
            *calls.lock().unwrap(),
            1,
            "فشلٌ نهائي ⇒ تخطٍّ جلسي (لا إعادة فورية)"
        );
        assert!(
            load_done_keys_at(&done_path(), "b3fp").is_empty(),
            "الفشل النهائي لا يدخل watch_done.json"
        );

        // «الإقلاع»: جلسة جديدة (seen فارغ والمجموعة من القرص — فارغة) ⇒ يُعاد.
        let calls2 = Arc::new(Mutex::new(0usize));
        let (tx2, rx2) = mpsc::channel::<PathBuf>();
        let c2 = calls2.clone();
        let o3 = opts.clone();
        let dir3 = dir.clone();
        let stop2 = Arc::new(AtomicBool::new(false));
        let cancel2 = Arc::new(AtomicBool::new(false));
        let (stop_in, cancel_in) = (stop2.clone(), cancel2.clone());
        let h2 = std::thread::spawn(move || {
            let ok = AtomicBool::new(false);
            watch_receive_loop(
                &stop_in,
                &cancel_in,
                &ok,
                &dir3,
                &o3,
                "b3fp",
                rx2,
                &tx2,
                Err("injected".into()),
                &move |_p, _o, _s, _c| {
                    *c2.lock().unwrap() += 1;
                    WatchOutcome::FailedTerminal
                },
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while *calls2.lock().unwrap() < 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        stop2.store(true, Ordering::SeqCst);
        h2.join().unwrap_or(false);
        assert_eq!(*calls2.lock().unwrap(), 1, "فشلٌ ثم إقلاع ⇒ يُعاد");
        std::env::remove_var("HARAMLITE_DATA_DIR");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// **ب3 — الوجه الآخر**: النجاح يدخل الملف الدائم فلا يُعاد على «إقلاع».
    #[test]
    fn b3_a_success_is_persisted_and_never_retried_on_boot() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = std::env::temp_dir().join(format!("hl_b3_ok_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::env::set_var("HARAMLITE_DATA_DIR", &base);
        let dir = base.join("watched");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("good.mp3");
        std::fs::write(&file, b"x").unwrap();

        let opts = WatchOpts {
            mode: Mode::Song,
            kind: OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            keep_inst: false,
            cuda: false,
            notify: false,
            max_mb: 2048,
            rescan_secs: 0,
        };
        let calls = Arc::new(Mutex::new(0usize));
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let c1 = calls.clone();
        let o2 = opts.clone();
        let dir2 = dir.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop_in, cancel_in) = (stop.clone(), cancel.clone());
        let h = std::thread::spawn(move || {
            let ok = AtomicBool::new(false);
            watch_receive_loop(
                &stop_in,
                &cancel_in,
                &ok,
                &dir2,
                &o2,
                "b3ok",
                rx,
                &tx,
                Err("injected".into()),
                &move |_p, _o, _s, _c| {
                    *c1.lock().unwrap() += 1;
                    WatchOutcome::Success
                },
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while *calls.lock().unwrap() < 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::SeqCst);
        h.join().unwrap_or(false);
        assert_eq!(*calls.lock().unwrap(), 1);
        let done = load_done_keys_at(&done_path(), "b3ok");
        assert_eq!(done.len(), 1, "النجاح وحده يدخل watch_done.json");

        // «الإقلاع»: جلسة جديدة ⇒ مُتخطى من المجموعة الدائمة.
        let calls2 = Arc::new(Mutex::new(0usize));
        let (tx2, rx2) = mpsc::channel::<PathBuf>();
        let c2 = calls2.clone();
        let o3 = opts.clone();
        let dir3 = dir.clone();
        let stop2 = Arc::new(AtomicBool::new(false));
        let cancel2 = Arc::new(AtomicBool::new(false));
        let (stop_in, cancel_in) = (stop2.clone(), cancel2.clone());
        let h2 = std::thread::spawn(move || {
            let ok = AtomicBool::new(false);
            watch_receive_loop(
                &stop_in,
                &cancel_in,
                &ok,
                &dir3,
                &o3,
                "b3ok",
                rx2,
                &tx2,
                Err("injected".into()),
                &move |_p, _o, _s, _c| {
                    *c2.lock().unwrap() += 1;
                    WatchOutcome::Success
                },
            )
        });
        std::thread::sleep(Duration::from_millis(2600)); // مسحان كاملان بلا معالجة
        stop2.store(true, Ordering::SeqCst);
        h2.join().unwrap_or(false);
        assert_eq!(*calls2.lock().unwrap(), 0, "نجاحٌ ثم إقلاع ⇒ لا يُعاد");
        std::env::remove_var("HARAMLITE_DATA_DIR");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// **ب3 — جدول المصير النقّي**: النجاح وحده دائم؛ والتحذير المعلن يخرج
    /// من المصير نفسه (فيصل السجل مقيس لا نصّ مكرر).
    #[test]
    fn b3_the_outcome_alone_decides_persistence_and_the_log_note() {
        assert!(WatchOutcome::Success.persist_done());
        assert!(!WatchOutcome::FailedTerminal.persist_done());
        assert!(!WatchOutcome::GuardRejected.persist_done());
        assert!(!WatchOutcome::Transient.persist_done());
        assert!(WatchOutcome::Success.session_skip());
        assert!(WatchOutcome::FailedTerminal.session_skip());
        assert!(WatchOutcome::GuardRejected.session_skip());
        assert!(
            !WatchOutcome::Transient.session_skip(),
            "المؤقّت يُعاد في الجلسة"
        );
        assert_eq!(
            WatchOutcome::FailedTerminal.session_note(),
            Some(FAILED_TERMINAL_NOTE)
        );
        assert!(
            FAILED_TERMINAL_NOTE.contains("ستُعاد محاولته في إقلاع قادم"),
            "التحذير يحمل وعد الإقلاع نصّاً"
        );
        assert!(WatchOutcome::GuardRejected.session_note().is_some());
        assert!(WatchOutcome::Success.session_note().is_none());
        assert!(WatchOutcome::Transient.session_note().is_none());
    }

    /// **ب4 (0.3.0) — آلية عدم الامساك مقيسة** (والقياس الحيّ <100ms للإقفال
    /// §٧-5): خيطٌ مشغول (150ms) ومقبضٌ يحمله ⇒ `stop_handle_without_blocking`
    /// يرجع **قبل** انتهاء الخيط (زمناً وبالحالة)، والعلم مضبوط فوراً،
    /// والمنظّف يجمعه بعد ذلك.
    #[test]
    fn b4_stopping_a_busy_handle_returns_without_joining() {
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let (stop2, fin2) = (stop.clone(), finished.clone());
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150)); // مهمّة مشغولة
            fin2.store(true, Ordering::SeqCst);
        });
        let mut h = WatchHandle {
            stop,
            cancel_file: Arc::new(AtomicBool::new(false)),
            join: Some(worker),
            fingerprint: "b4".into(),
            watcher_ok: Arc::new(AtomicBool::new(true)),
        };
        let t0 = std::time::Instant::now();
        let janitor = stop_handle_without_blocking(&mut h);
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(100),
            "أمساك المستدعي {:?} — join حاجب عاد",
            elapsed
        );
        assert!(
            !finished.load(Ordering::SeqCst),
            "الخيط كان ما يزال مشغولاً لحظة الرجوع ⇒ لا انتظار"
        );
        assert!(stop2.load(Ordering::SeqCst), "العلم مضبوط فوراً");
        janitor
            .expect("المنظّف يوجد (كان في المقبض JoinHandle)")
            .join()
            .unwrap();
        assert!(finished.load(Ordering::SeqCst), "المنظّف جمع الخيط القديم");
    }

    /// Negative test for ٤.ب.٩: a poisoned watch lock must not panic. With the
    /// old `.lock().unwrap()`, one panicking thread turned every later caller
    /// (cancel / settings apply / watcher start) into a permanent panic loop.
    ///
    /// All three sites take the lock through `handle_lock`, so poisoning it
    /// once proves the acquisition they share. The test does NOT call
    /// `apply_settings`: reaching it links `run_watch` → the pipeline into the
    /// lib test binary, which then needs the comctl32 v6 manifest a test
    /// executable does not carry (verified: the binary stops loading with
    /// STATUS_ENTRYPOINT_NOT_FOUND on `comctl32!TaskDialogIndirect`).
    #[test]
    fn a_poisoned_watch_lock_never_panics_its_callers() {
        let handle = HANDLE.get_or_init(|| Mutex::new(None));

        // Poison it the way a panicking worker would.
        let _ = std::panic::catch_unwind(|| {
            let _hold = handle.lock().unwrap();
            panic!("poison the watch handle");
        });
        assert!(handle.lock().is_err(), "fixture: the lock must be poisoned");

        // The acquisition every site uses must still hand out the data…
        assert!(
            handle_lock().is_none(),
            "a poisoned lock still holds valid data"
        );
        // …and the cancel path must still work through it.
        let cancel_file = Arc::new(AtomicBool::new(false));
        let _ = handle_lock().replace(WatchHandle {
            stop: Arc::new(AtomicBool::new(false)),
            cancel_file: cancel_file.clone(),
            join: None,
            fingerprint: "poison-test".into(),
            watcher_ok: Arc::new(AtomicBool::new(true)),
        });
        cancel_current();
        assert!(
            cancel_file.load(Ordering::SeqCst),
            "cancel must still reach the live handle on a poisoned lock"
        );

        *handle_lock() = None;
        handle.clear_poison(); // leave the process as we found it
    }

    /// `F-P1-15`: `watcher_ok` يُضبط فوراً قبل دخول حلقة الاستقبال (فلا يُعاد
    /// تشغيل الخدمة عند تغيير اللغة مثلاً)، و`candidate_ok` يرفض المجلدات
    /// والملفات غير القائمة، والمسح الدوري يعمل حتى مع تدفّق أحداث متواصل.
    #[test]
    fn f_p1_15_watcher_ok_live_and_language_change_does_not_restart() {
        let dir = std::env::temp_dir().join(format!("hl_fp1_15_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake_dir_named_mp4 = dir.join("folder.mp4");
        std::fs::create_dir_all(&fake_dir_named_mp4).unwrap();
        assert!(
            !candidate_ok(&fake_dir_named_mp4),
            "مجلد يحمل امتداد وسائط يجب أن يُرفض بـis_file()"
        );
        assert!(
            !candidate_ok(&dir.join("missing.mp3")),
            "مسار غير موجود يجب أن يُرفض بـis_file()"
        );

        let real_file = dir.join("clip.mp3");
        std::fs::write(&real_file, b"audio").unwrap();
        assert!(candidate_ok(&real_file));

        // تشغيل حلقة حقيقية بمراقب notify فعلي والتأكد من أن `watcher_ok` يصير
        // `true` **أثناء** عمل الحلقة (قبل خروجها)، وأن تغيير اللغة لا يغيّر البصمة.
        let opts = WatchOpts {
            mode: Mode::Song,
            kind: OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            keep_inst: false,
            cuda: false,
            notify: false,
            max_mb: 2048,
            rescan_secs: 0,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancel_file = Arc::new(AtomicBool::new(false));
        let watcher_ok = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let processed = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
        let p_rec = processed.clone();
        let (s2, c2, ok2, d2, o2, tx_in) = (
            stop.clone(),
            cancel_file.clone(),
            watcher_ok.clone(),
            dir.clone(),
            opts.clone(),
            tx.clone(),
        );
        let h = std::thread::spawn(move || {
            let w = notify::recommended_watcher(|_| {})
                .map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>)
                .map_err(|e| e.to_string());
            watch_receive_loop(
                &s2,
                &c2,
                &ok2,
                &d2,
                &o2,
                "fp1_15",
                rx,
                &tx_in,
                w,
                &move |p, _o, _s, _c| {
                    p_rec.lock().unwrap().push(p.to_path_buf());
                    WatchOutcome::Success
                },
            )
        });

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !watcher_ok.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            watcher_ok.load(Ordering::SeqCst),
            "watcher_ok يجب أن يصبح true فوراً أثناء عمل الحلقة لا بعد خروجها"
        );

        // إرسال حدث غير صالح باستمرار (قبل مهلة 2s) للتأكد من أن المسح الدوري
        // يلتقط `real_file` دون انتظار `RecvTimeoutError::Timeout`.
        let _ = tx.send(fake_dir_named_mp4.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while processed.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            processed.lock().unwrap().as_slice(),
            &[real_file],
            "المسح الدوري يجب أن يعمل خارج Timeout حتى مع تدفّق أحداث غير مرشّحة"
        );

        // تغيير اللغة في الإعدادات لا يغيّر البصمة، ومع `watcher_ok == true` لا يُعاد التشغيل.
        let s_ar = Settings {
            watch_enabled: true,
            watch_path: Some(dir.to_string_lossy().into_owned()),
            lang: "ar".into(),
            ..Settings::default()
        };
        let mut s_en = s_ar.clone();
        s_en.lang = "en".into();
        assert_eq!(fingerprint(&s_ar), fingerprint(&s_en));
        assert!(
            !should_restart_service(
                fingerprint(&s_ar) == fingerprint(&s_en),
                watcher_ok.load(Ordering::SeqCst)
            ),
            "تغيير اللغة مع مراقب حيّ يجب ألّا يعيد تشغيل watch_service"
        );

        stop.store(true, Ordering::SeqCst);
        let _ = h.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `F-P1-13d`: إلغاء معالجة ملف مراقَب يعيد `WatchOutcome::Transient` فلا
    /// يسمّم `seen` ويُعاد معالجته في الدورة التالية.
    #[test]
    fn f_p1_13d_cancelled_watch_returns_transient_and_does_not_poison_seen() {
        assert_eq!(
            watch_error_outcome(crate::pipeline::CANCELLED_BY_USER, false, false),
            WatchOutcome::Transient
        );
        assert_eq!(
            watch_error_outcome(crate::proc::CANCELLED, false, false),
            WatchOutcome::Transient
        );
        assert_eq!(
            watch_error_outcome("any error", false, true),
            WatchOutcome::Transient
        );
        assert_eq!(
            watch_error_outcome("any error", true, false),
            WatchOutcome::Transient
        );
        assert_eq!(
            watch_error_outcome("real codec failure", false, false),
            WatchOutcome::FailedTerminal
        );

        // قياس حلقة كاملة: المحاولة الأولى تُلغى (Transient) ⇒ المحاولة الثانية تُعالج وتنجح.
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = std::env::temp_dir().join(format!("hl_fp1_13d_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::env::set_var("HARAMLITE_DATA_DIR", &base);
        let dir = base.join("watched");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("retry_after_cancel.mp3");
        std::fs::write(&file, b"x").unwrap();

        let opts = WatchOpts {
            mode: Mode::Song,
            kind: OutKind::Audio {
                fmt: OutFormat::Mp3,
            },
            keep_inst: false,
            cuda: false,
            notify: false,
            max_mb: 2048,
            rescan_secs: 0,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancel_file = Arc::new(AtomicBool::new(false));
        let ok = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let (s2, c2, ok2, a2, d2, o2) = (
            stop.clone(),
            cancel_file.clone(),
            ok.clone(),
            attempts.clone(),
            dir.clone(),
            opts.clone(),
        );
        let _ = tx.send(file.clone());
        let h = std::thread::spawn(move || {
            watch_receive_loop(
                &s2,
                &c2,
                &ok2,
                &d2,
                &o2,
                "fp1_13d",
                rx,
                &tx,
                Err("injected".into()),
                &move |_p, _o, _s, _c| {
                    let n = a2.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        watch_error_outcome(crate::pipeline::CANCELLED_BY_USER, false, true)
                    } else {
                        WatchOutcome::Success
                    }
                },
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while attempts.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::SeqCst);
        let _ = h.join();
        assert!(
            attempts.load(Ordering::SeqCst) >= 2,
            "الملف الملغى يجب ألّا يتسمّم في seen ويجب إعادة التقاطه في المسح التالي"
        );
        std::env::remove_var("HARAMLITE_DATA_DIR");
        let _ = std::fs::remove_dir_all(&base);
    }
}
