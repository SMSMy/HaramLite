use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use tracing_subscriber::layer::Context;
use tracing_subscriber::{fmt as tracing_fmt, prelude::*, EnvFilter, Layer};

/// In-memory ring buffer of formatted log lines, shared with the UI.
pub type SharedBuffer = Arc<Mutex<VecDeque<LogLine>>>;

#[derive(Clone, serde::Serialize)]
pub struct LogLine {
    pub ts: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

const CAPACITY: usize = 1000;

fn buffer() -> &'static SharedBuffer {
    static BUF: OnceLock<SharedBuffer> = OnceLock::new();
    BUF.get_or_init(|| Arc::new(Mutex::new(VecDeque::with_capacity(CAPACITY))))
}

/// Tauri app handle hooked by `attach_emitter` — each new log line is pushed
/// to the UI as a `log-line` event (audit F-1: replaces the frontend polling
/// `get_recent_logs` every 700ms). Empty in CLI mode.
static EMITTER: OnceLock<tauri::AppHandle> = OnceLock::new();

pub fn attach_emitter(app: tauri::AppHandle) {
    let _ = EMITTER.set(app);
}

struct MemoryLayer;

impl<S> Layer<S> for MemoryLayer
where
    S: tracing::Subscriber,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);

        let line = LogLine {
            ts: chrono_now(),
            level: event.metadata().level().to_string(),
            target: event.metadata().target().to_string(),
            message: visitor.0.unwrap_or_default(),
        };

        if let Ok(mut buf) = buffer().lock() {
            if buf.len() >= CAPACITY {
                buf.pop_front();
            }
            buf.push_back(line.clone());
        }
        // UI freeze fix: ORT's arena allocator logs DOZENS of lines per
        // second during inference, and every line used to rebuild the whole
        // log DOM. The file layer keeps everything for forensics — the live
        // push skips only this chatty target.
        if event.metadata().target() == "ort::logging" {
            return;
        }
        if let Some(app) = EMITTER.get() {
            use tauri::Emitter;
            let _ = app.emit("log-line", &line);
        }
    }
}

#[derive(Default)]
struct MessageVisitor(Option<String>);

impl tracing::field::Visit for MessageVisitor {
    fn record_debug(&mut self, _field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let msg = format!("{value:?}");
        match &mut self.0 {
            Some(existing) => *existing = format!("{existing} {msg}"),
            None => self.0 = Some(msg),
        }
    }

    fn record_str(&mut self, _field: &tracing::field::Field, value: &str) {
        match &mut self.0 {
            Some(existing) => *existing = format!("{existing} {value}"),
            None => self.0 = Some(value.to_string()),
        }
    }
}

fn chrono_now() -> String {
    // Local wall-clock without pulling chrono: seconds since epoch formatted
    // by the frontend is awkward; keep a compact ISO-ish stamp here.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("[{secs}]")
}

/// Current session's log directory — used by the panic hook for a
/// SYNCHRONOUS crash-file fallback (see install_panic_hook).
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Install logging + panic capture. Returns the log directory.
pub fn init(log_dir: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&log_dir);
    // م٢/ب٨: الصيانة عند الإقلاع — سجلّات ١٤ يوماً + سقف ملف الانهيار.
    prune_logs_in(&log_dir, std::time::SystemTime::now());
    let _ = LOG_DIR.set(log_dir.clone());
    let file_appender = tracing_appender::rolling::daily(&log_dir, "haramlite.log");

    let (file_writer, _guard) = tracing_appender::non_blocking(file_appender);
    // Leak the guard so the writer lives for the whole process. Note: even a
    // stored static guard would never get a Drop at process exit (statics are
    // not dropped), so crash forensics rely on the panic hook's synchronous
    // fallback file instead (audit finding).
    std::mem::forget(_guard);

    let file_layer = tracing_fmt::layer()
        .with_writer(file_writer)
        .with_ansi(false)
        .with_target(true);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(MemoryLayer)
        .init();

    install_panic_hook();
    log_dir
}

/// CLI-mode logging: stderr console layer + same rotating file.
/// Idempotent — safe against double invocation (Once-guarded).
pub fn init_cli() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static INITED: AtomicBool = AtomicBool::new(false);
    if INITED.swap(true, Ordering::SeqCst) {
        return;
    }

    let dir = dirs_data().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    // م٢/ب٨: الصيانة نفسها في مسار الـCLI.
    prune_logs_in(&dir, std::time::SystemTime::now());
    let _ = LOG_DIR.set(dir.clone());
    let file_appender = tracing_appender::rolling::daily(&dir, "haramlite.log");
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);
    std::mem::forget(guard);

    let file_layer = tracing_fmt::layer()
        .with_writer(file_writer)
        .with_ansi(false)
        .with_target(true);
    let console_layer = tracing_fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .with_level(false);

    // Custom targets ("sep","pipe","dsp","media") bypass crate-name filters,
    // so use a plain global level for the headless run.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .with(MemoryLayer)
        .init();

    install_panic_hook();
}

/// %LOCALAPPDATA%/<identifier> equivalent without a Tauri handle.
fn dirs_data() -> PathBuf {
    crate::paths::data_dir()
}

// ── م٢/ب٨: صيانة السجلات ────────────────────────────────────────────────────

/// عمر الاحتفاظ بسجلّات الأيام: ١٤ يوماً — ما أقدم يُحذف عند الإقلاع.
const LOG_RETENTION_DAYS: u64 = 14;

/// سقف ملف الانهيار: ٥ ميغابايت — تجاوزه يدوِّره (القديم إلى `.1`).
const CRASH_LOG_CAP_BYTES: u64 = 5 * 1024 * 1024;

/// م٢/ب٨ — صيانة السجلّات عند الإقلاع: سجلّات الأيام الأقدم من ١٤ يوماً
/// تُحذف، وملف الانهيار فوق سقفه يُدوَّر. **الآن معاملةً** (وقتُ المرجع
/// يُمرَّر) فالقياس على مجلدٍ مؤقت حتميّ بلا نوم ولا حالة عامة.
///
/// **الحذف بالاسم لا بالمضمون**: المُتدرِّج اليوميّ يسمّي ملفاته
/// `haramlite.log.YYYY-MM-DD` — فالبادئة هي عقد الاسم، وملف اليوم نفسه
/// يبقى (زمن تعديله طازج). وملفّا الانهيار وأرشيفه **لا يُحذفان بالعمر
/// إطلاقاً** — هما الأدلة الجنائية، وسقفهما بالتدوير وحده.
pub(crate) fn prune_logs_in(dir: &std::path::Path, now: std::time::SystemTime) {
    let Some(cutoff) = now.checked_sub(std::time::Duration::from_secs(
        LOG_RETENTION_DAYS * 24 * 60 * 60,
    )) else {
        rotate_crash_if_over_cap(dir);
        return;
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut dropped: Vec<String> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if name.starts_with("haramlite.log.") {
            let old = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|m| m <= cutoff)
                .unwrap_or(false);
            if old && std::fs::remove_file(&p).is_ok() {
                dropped.push(name);
            }
        }
    }
    if !dropped.is_empty() {
        // سجلّ صيانة — لا يصل المستخدم؛ حارس النصوص غير معنيّ بهذا الملف.
        tracing::info!(
            target: "logs",
            "ب8: حُذفت {} سجلّاً أقدم من {} يوماً: {}",
            dropped.len(),
            LOG_RETENTION_DAYS,
            dropped.join(" · ")
        );
    }
    rotate_crash_if_over_cap(dir);
}

/// م٢/ب٨ — تدوير ملف الانهيار عند تجاوز السقف: القديم يصير `.1`
/// (بديلاً عن أي قديم سابق — فلا تراكم أرشيفٍ بلا سقف بدوره) والجديد يبدأ
/// عند أول كتابة انهيار قادمة. يُنادى عند الإقلاع **وقبل كل كتابة انهيار**
/// فلا جلسة واحدة تبتلع القرص مهما تكررت الأعطال.
pub(crate) fn rotate_crash_if_over_cap(dir: &std::path::Path) {
    rotate_crash_if_over_cap_inner(dir, true);
}

fn rotate_crash_if_over_cap_inner(dir: &std::path::Path, log: bool) {
    let crash = dir.join("haramlite-crash.log");
    let Ok(md) = std::fs::metadata(&crash) else {
        return;
    };
    if md.len() < CRASH_LOG_CAP_BYTES {
        return;
    }
    let rolled = dir.join("haramlite-crash.log.1");
    // الدوران الواحد مقصود: الأقدم القديم يفقد مكانه للدوران الأحدث —
    // أرشيفٌ بسقف ثابت لا نموّ بلا حدّ.
    let _ = std::fs::remove_file(&rolled);
    // (ب8: نقل ملف موجود فعلاً — ترقية أرشيف لا كتابة-ثم-ترقية؛ معلَن
    // في قائمة حارس renames.)
    match std::fs::rename(&crash, &rolled) {
        Ok(_) if log => tracing::warn!(
            target: "logs",
            "ب8: دُوِّر ملف الانهيار إلى haramlite-crash.log.1 (تجاوز السقف {} بايت)",
            CRASH_LOG_CAP_BYTES
        ),
        Ok(_) => {}
        Err(e) if log => tracing::warn!(target: "logs", "ب8: تعذر تدوير ملف الانهيار: {e}"),
        Err(_) => {}
    }
}

/// مالك 2026-11-24/١٤ — نقية (مُختبرة): هل هذا panic تفكيكٍ حميد من tao؟
/// التوقيع النصّي حصري لموضعها في tao (`runner.rs: cannot move state from
/// Destroyed`) — يحدث أثناء إتلاف النوافذ عند الإغلاق/القتل بعد أن بدأ
/// التفكيك، والتطبيق كان سينتهي في الحالتين. قِيس مرتين في جلستك
/// (haramlite-crash.log 00:15 و03:15) بلا أثر عمل ضائع. السطر يبقى في
/// السجل تحذيراً مسمّى، لكنه **لا يُكتب في ملف الانهيار** فلا يدّعي عطلاً
/// لأمرٍ حميد، والمنادي (catch_unwind في `run`) يُخرج نظيفاً عليه.
pub(crate) fn is_benign_teardown_panic(payload: &str) -> bool {
    payload == "cannot move state from Destroyed"
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".into());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Box<dyn Any> panic".into());

        // مالك 2026-11-24/١٤: panic التفكيك الحميد (tao) يُسجَّل تحذيراً
        // مسمّى ولا يصل ملف الانهيار — فلا يدّعي عطلاً لأمرٍ حميد، والمنادي
        // في `run` يخرج نظيفاً عليه. بقية الpanics بمسار اليوم بالحرف.
        if is_benign_teardown_panic(&payload) {
            tracing::warn!(
                target = "panic",
                "panic تفكيك حميد من tao أثناء إتلاف النوافذ ({location}) — إخراج نظيف، لا ملف انهيار"
            );
            default_hook(info);
            return;
        }

        // SYNCHRONOUS forensic fallback ONLY (audit / F-P2-24): never invoke
        // `tracing` inside the panic hook (it may hold a poisoned or deadlocked
        // lock during a crash and cause double-panic/abort). Write straight to
        // the crash file so the trace always survives process death.
        if let Some(dir) = LOG_DIR.get() {
            rotate_crash_if_over_cap_inner(dir, false);
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let crash = dir.join("haramlite-crash.log");
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&crash)
            {
                use std::io::Write;
                let _ = writeln!(f, "[{secs}] PANIC at {location}: {payload}");
                let _ = writeln!(f, "{}", std::backtrace::Backtrace::force_capture());
                let _ = f.flush();
            }
        }

        default_hook(info);
    }));
}

pub fn recent_logs(limit: usize) -> Vec<LogLine> {
    match buffer().lock() {
        Ok(buf) => buf.iter().rev().take(limit).rev().cloned().collect(),
        Err(_) => Vec::new(),
    }
}

const MAX_LOG_MESSAGE_BYTES: usize = 4096;

fn truncate_log_message(message: &str) -> &str {
    if message.len() <= MAX_LOG_MESSAGE_BYTES {
        return message;
    }
    let mut end = MAX_LOG_MESSAGE_BYTES;
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    &message[..end]
}

pub fn push_line(level: &str, message: &str) {
    let capped = truncate_log_message(message);
    match level.to_ascii_lowercase().as_str() {
        "error" => tracing::error!(target: "frontend", "{capped}"),
        "warn" => tracing::warn!(target: "frontend", "{capped}"),
        "debug" => tracing::debug!(target: "frontend", "{capped}"),
        _ => tracing::info!(target: "frontend", "{capped}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// مالك 2026-11-24/١٤ — مصنِّف التفكيك الحميد: توقيع tao النصّي حصري
    /// (الرسالة نفسها لا تُصدرها بقية الpanics)، فالحميد يستثنى من ملف
    /// الانهيار وأي نصّ آخر يبقى بمسار اليوم بالحرف.
    #[test]
    fn only_the_tao_teardown_signature_is_benign() {
        assert!(is_benign_teardown_panic("cannot move state from Destroyed"));
        assert!(!is_benign_teardown_panic("Box<dyn Any> panic"));
        assert!(!is_benign_teardown_panic(""));
        assert!(!is_benign_teardown_panic(
            "cannot move state from Destroyed-ish"
        ));
    }

    /// Crash forensics: the panic hook must write a SYNCHRONOUS line to
    /// haramlite-crash.log that survives process death (the non_blocking
    /// buffer would be lost on abort — the exact reason silent crashes
    /// left no trace before).
    #[test]
    fn panic_hook_writes_sync_crash_file() {
        let dir = std::env::temp_dir().join(format!("hl_panic_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = init(dir.clone());
        let _ = std::panic::catch_unwind(|| panic!("hook test marker"));
        let crash = dir.join("haramlite-crash.log");
        let content = std::fs::read_to_string(&crash).unwrap_or_default();
        assert!(
            content.contains("hook test marker"),
            "crash file must contain the panic line, got: {content}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// م٢/ب٨ **القبول**: سجلّات الأيام الأقدم من ١٤ يوماً تُحذف عند الإقلاع
    /// والطازج يبقى — والملفات الأخرى (انهيار وأرشيفه وأي ملف غريب) لا
    /// تُحذف بالعمر إطلاقاً (الأدلة الجنائية لا تمسّ بالتقادم).
    #[test]
    fn logs_older_than_fourteen_days_are_pruned_and_fresh_ones_stay() {
        let dir = std::env::temp_dir().join(format!("hl_b8_prune_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old_time =
            std::time::SystemTime::now() - std::time::Duration::from_secs(20 * 24 * 60 * 60);
        let mk_old = |name: &str| {
            let p = dir.join(name);
            std::fs::write(&p, b"x").unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
            f.set_times(std::fs::FileTimes::new().set_modified(old_time))
                .unwrap();
        };
        mk_old("haramlite.log.2026-01-01"); // يوميّ قديم ⇒ يُحذف
        mk_old("unrelated.txt"); // ملف غريب قديم ⇒ يبقى (الحذف بالاسم حصراً)
                                 // طازج + ملفات الانهيار بأزمنة قديمة لكنها محروسة بالاسم.
        std::fs::write(dir.join("haramlite.log.today"), b"x").unwrap();
        mk_old("haramlite-crash.log");
        mk_old("haramlite-crash.log.1");

        prune_logs_in(&dir, std::time::SystemTime::now());

        assert!(
            !dir.join("haramlite.log.2026-01-01").exists(),
            "القديم يُحذف"
        );
        assert!(dir.join("haramlite.log.today").exists(), "الطازج يبقى");
        assert!(
            dir.join("haramlite-crash.log").exists(),
            "الانهيار لا يُحذف بالعمر"
        );
        assert!(dir.join("haramlite-crash.log.1").exists(), "وأرشيفه كذلك");
        assert!(dir.join("unrelated.txt").exists(), "الغريب لا يُمسّ");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// م٢/ب٨ **القبول**: ملف الانهيار فوق السقف (٥ ميغابايت) يُدوَّر —
    /// المحتوى القديم يصير `.1` والجديد يبدأ فارغاً — ودون السقف لا تدوير.
    #[test]
    fn prune_logs_in_handles_epoch_timestamp_without_panicking() {
        let dir = std::env::temp_dir().join(format!("hl_logs_epoch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("haramlite.log.2026-01-01"), b"x").unwrap();
        prune_logs_in(&dir, std::time::SystemTime::UNIX_EPOCH);
        assert!(dir.join("haramlite.log.2026-01-01").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_message_cap_truncates_safely_on_utf8_boundary() {
        let big = "ع".repeat(2000); // 4000 bytes
        assert_eq!(truncate_log_message(&big).len(), big.len());
        let extra = "a".repeat(5000);
        assert_eq!(truncate_log_message(&extra).len(), MAX_LOG_MESSAGE_BYTES);
        let arabic_over = "ع".repeat(2000); // 4000 bytes
        let with_tail = format!("{arabic_over}aaaa");
        let cut = truncate_log_message(&with_tail);
        assert!(cut.len() <= MAX_LOG_MESSAGE_BYTES);
        assert!(cut.is_char_boundary(cut.len()));
    }

    #[test]
    fn a_crash_log_at_the_cap_rotates_and_the_new_one_starts_empty() {
        let dir = std::env::temp_dir().join(format!("hl_b8_rotate_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // دون السقف: لا تدوير.
        std::fs::write(dir.join("haramlite-crash.log"), vec![7u8; 1024]).unwrap();
        rotate_crash_if_over_cap(&dir);
        assert!(
            dir.join("haramlite-crash.log").exists() && !dir.join("haramlite-crash.log.1").exists(),
            "دون السقف لا تدوير"
        );
        // فوق السقف (٥MB + 1 بايت): القديم إلى `.1` والجديد غائب حتى أول كتابة.
        std::fs::write(
            dir.join("haramlite-crash.log"),
            vec![9u8; 5 * 1024 * 1024 + 1],
        )
        .unwrap();
        rotate_crash_if_over_cap(&dir);
        assert!(
            !dir.join("haramlite-crash.log").exists(),
            "القديم انتقل من مكانه"
        );
        let rolled = std::fs::metadata(dir.join("haramlite-crash.log.1")).unwrap();
        assert_eq!(
            rolled.len(),
            5 * 1024 * 1024 + 1,
            "أرشيف `.1` يحمل محتوى القديم كاملاً"
        );
        // والدوران الثاني يستبدل الأرشيف (لا تراكم بلا سقف).
        std::fs::write(
            dir.join("haramlite-crash.log"),
            vec![1u8; 5 * 1024 * 1024 + 7],
        )
        .unwrap();
        rotate_crash_if_over_cap(&dir);
        assert_eq!(
            std::fs::metadata(dir.join("haramlite-crash.log.1"))
                .unwrap()
                .len(),
            5 * 1024 * 1024 + 7,
            "الأرشيف يحمل الدوران الأحدث لا القديم"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
