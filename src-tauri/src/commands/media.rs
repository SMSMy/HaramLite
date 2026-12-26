use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::AppState;

/// Canonicalize for set identity; fall back to the raw path (deleted or
/// not-yet-existing files must still match).
pub(crate) fn download_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

pub(crate) fn remember_downloaded(set: &Mutex<HashSet<PathBuf>>, path: &Path) {
    if let Ok(mut s) = set.lock() {
        s.insert(download_key(path));
    }
}

/// Take-once: true only for a tracked auto-download (removes it so a later
/// manual re-process of the same path is treated as a user file).
pub(crate) fn take_tracked_download(set: &Mutex<HashSet<PathBuf>>, path: &Path) -> bool {
    set.lock()
        .map(|mut s| s.remove(&download_key(path)))
        .unwrap_or(false)
}

/// M5: download media from a URL via yt-dlp with live progress events.
///
/// P1 ROOT CAUSE (proven from tauri 2.11.5 source, owner-verified): SYNC
/// commands run INLINE on the main loop thread (on_message →
/// run_invoke_handler, no automatic transfer in 2.11.5) — the old comment
/// claiming an automatic spawn_blocking pool was WRONG and is corrected
/// here. A minutes-long body wedges paint+input (black + Not Responding)
/// while renderer timers keep ticking (hence the silent detector). Heavy
/// commands therefore go async + INTERNAL spawn_blocking; emits and cancel
/// flags keep working from the worker (AppHandle/Arc are shareable). The
/// frontend promise contract is unchanged.
#[tauri::command]
pub(crate) async fn download_media_cmd(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    out_dir: String,
) -> Result<String, String> {
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        // `F-P1-13a`: تسجيل مبكر في `slots` لتوحيد الإلغاء وقتل شجرة `yt-dlp`
        // عبر `cancel_job` / `cancel_all_jobs` بدل العلم المعزول.
        let job = crate::slots::register_early("gui", Some(&url));
        let cancel = job.cancel_flag();

        let final_out_dir = if out_dir.trim().is_empty() {
            dirs::video_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("HaramLite")
        } else {
            PathBuf::from(out_dir)
        };

        // `F-P2-26`: حمولة تقدّم موسومة بالرمز والمصدر (`{ pct, source, jobId }`).
        let job_id = job.id();
        let path = crate::yt_dlp::download_media(
            &url,
            &final_out_dir,
            &|p| {
                // P1: ≤4Hz channel — source rate is whatever yt-dlp does on this
                // pipe (measured 1.4 lines/s slow, unknowable fast); the UI paints
                // per frame at most, so anything above 4Hz was pure IPC load.
                if crate::throttle::emit_4hz().allow("dl-progress") {
                    let _ = app.emit("dl-progress", progress_payload(p, "gui", Some(job_id)));
                }
                !cancel.load(Ordering::SeqCst)
            },
            &cancel,
            crate::yt_dlp::Source::Local,
        )
        .map_err(|e| e.to_string())?;
        tracing::info!(
            target: "ytdlp",
            "program-path download finished ({})",
            crate::throttle::emit_4hz().report("dl-progress")
        );
        // P2: remember auto-fetched sources so a later successful separation can
        // drop them (bridge rule, literally). User files never enter this set.
        remember_downloaded(&downloaded, &path);
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("download worker failed: {e}"))?
}

/// مالك 2026-11-24/٩ — سردُ قائمة تشغيل لنافذة التأكيد: عدّ المدخلات
/// (وبلا تنزيل أي بايت وسائط). استطلاعٌ سريع (socket-timeout 20) قابل
/// للقتل مثل بقية الاستطلاعات، وسياسة الرابط تتبع المصدر كالتنزيل.
#[tauri::command]
pub(crate) async fn playlist_count_cmd(url: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // `F-P1-13a`: تسجيل مبكر لتوحيد إلغاء استطلاع قائمة التشغيل.
        let job = crate::slots::register_early("gui", Some(&url));
        let cancel = job.cancel_flag();
        let entries = crate::yt_dlp::playlist_listing(&url, &cancel, crate::yt_dlp::Source::Local)
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "count": entries.len(),
            "first_title": entries.first().map(|e| e.title.clone()).unwrap_or_default(),
        }))
    })
    .await
    .map_err(|e| format!("playlist listing worker failed: {e}"))?
}

/// مالك 2026-11-24/٩ — تنزيل **مدخلٍ واحد** من قائمة التشغيل: خطّ
/// `download_media_cmd` بالحرف (تقدّم 4Hz · خانة آمنة · إعادة عابرة ·
/// مصدر مؤقت مُتتبَّع يُحذف بعد نجاح معالجته) مع `--playlist-items index`.
/// والعائد **علم إلغاء صريح لا نصّ**: الحلقة الأمامية تتوقف على
/// `cancelled` بلا قراءة رسائل ولا مطابقة نصوص (درس m1/د5).
#[tauri::command]
pub(crate) async fn download_playlist_item_cmd(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    index: u32,
    out_dir: String,
) -> Result<serde_json::Value, String> {
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        // `F-P1-13a`: كل مدخل يُسجَّل برمز إلغاء مستقل في `slots` فلا يتداخل
        // مع علم عام قديم ولا يُلغي مهاماً أخرى.
        let job = crate::slots::register_early("gui", Some(&url));
        let cancel = job.cancel_flag();

        let final_out_dir = if out_dir.trim().is_empty() {
            dirs::video_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("HaramLite")
        } else {
            PathBuf::from(out_dir)
        };
        let job_id = job.id();
        let result = crate::yt_dlp::download_playlist_item(
            &url,
            index,
            &final_out_dir,
            &|p| {
                if crate::throttle::emit_4hz().allow("dl-progress") {
                    let _ = app.emit("dl-progress", progress_payload(p, "gui", Some(job_id)));
                }
                !cancel.load(Ordering::SeqCst)
            },
            &cancel,
            crate::yt_dlp::Source::Local,
        );
        // الإلغاء يُقرأ من الرمز نفسه (ضُبط أثناء هذا المدخل) — لا نصّاً.
        let cancelled = cancel.load(Ordering::SeqCst);
        match result {
            Ok(path) => {
                remember_downloaded(&downloaded, &path);
                Ok(serde_json::json!({
                    "file": path.to_string_lossy(),
                    "cancelled": cancelled,
                }))
            }
            Err(e) => {
                if cancelled {
                    Ok(serde_json::json!({ "file": null, "cancelled": true }))
                } else {
                    Err(e.to_string())
                }
            }
        }
    })
    .await
    .map_err(|e| format!("playlist item worker failed: {e}"))?
}

/// M5: manual/forced yt-dlp update check. Async + internal spawn_blocking
/// (P1: network + subprocess wait must never sit on the main loop thread).
#[tauri::command]
pub(crate) async fn update_ytdlp(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let outcome = crate::yt_dlp::ensure_updated(true, &|p| {
            let _ = app.emit("dl-progress", progress_payload(p, "ytdlp", None));
        });
        // ط-٤/البند ٣: `code` هو ما تُترجمه الواجهة (مفاتيح `u.*`)، و`detail` هو
        // النصّ الخام كما كان — و`message` يبقى الحقل القديم بعينه فلا ينكسر
        // قارئ أقدم (ولا يُحذف حقل من حمولة قائمة بلا داع).
        Ok(serde_json::json!({
            "updated": outcome.updated,
            "code": outcome.code,
            "detail": outcome.detail,
            "message": outcome.detail,
        }))
    })
    .await
    .map_err(|e| format!("update worker failed: {e}"))?
}

/// ق-١: إصدار yt-dlp المحلي، من `local_version()` نفسها التي يحكم بها
/// `ensure_updated` على «محدّث بالفعل» — فلا يظهر في الإعدادات رقم يخالف ما
/// يقرّره المحدِّث. `None` تعني: لا نسخة محلية (تُشرح في الواجهة) أو تعذّر
/// تشغيل `--version`؛ والواجهة لا تدّعي إصداراً في الحالتين.
#[tauri::command]
pub(crate) async fn ytdlp_local_version() -> Option<String> {
    tauri::async_runtime::spawn_blocking(crate::yt_dlp::local_version)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
pub(crate) async fn probe_media(path: String) -> Result<crate::media::MediaInfo, String> {
    // P1: ffprobe subprocess wait leaves the main loop thread.
    tauri::async_runtime::spawn_blocking(move || {
        crate::media::probe(Path::new(&path)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("probe worker failed: {e}"))?
}

/// B1/B2 support: frontend-side existence validation without ffprobe.
#[tauri::command]
pub(crate) fn path_exists(path: String) -> bool {
    Path::new(&path).exists()
}

#[tauri::command]
pub(crate) fn path_is_dir(path: String) -> bool {
    Path::new(&path).is_dir()
}

/// M2: full separation pipeline — normalize any input → MDX-Net stems.
/// **د5 (0.3.0) — غلاف خطأ `separate_file` المرمَّز**: الإلغاء يصل **برمزٍ
/// صريح** (`cancelled_by_user`) فيصنّفه `isCancellation` في الواجهة
/// **بالرمز أولاً** والنصّ احتياطاً — فلا يُخمَن الإلغاء من نصٍّ يحمل
/// «إلغاء» بغيره (فشلٌ مسارُه في مجلدٍ اسمه «إلغاء» كان يُصنَّف إلغاءً
/// كذباً بالقاعدة النصّية الواسعة). والفشل يصل **نصّاً كما كان بالحرف**:
/// `serde(untagged)` يسطّح الصنف الأول إلى سلسلة، فلا يتغيّر شكله عند
/// `errText` ولا عند أي فحص قائم (توافق خلفي كامل).
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum SeparateCmdError {
    /// فشل عادي: النصّ الخام كما هو.
    Plain(String),
    /// إلغاء المستخدم: الرمز + جملة الإلغاء الواحدة.
    Cancelled {
        /// رمز ثابت تعرفه الواجهة (`code.cancelled_by_user` في `i18n.ts`).
        code: &'static str,
        /// متن الجملة كما يبنيه الرست.
        error: String,
    },
}

/// **د5: تصنيف خطأ الفصل إلى الغلاف المرمَّز** — نقية للاختبار.
///
/// الإلغاء بعينه هو ما متنُه **جملة الإلغاء الواحدة بعينها** (`CANCELLED_BY_USER`
/// — كل مسارات `cancel_err` في pipeline تُخرجها، و`sep_err`/`media_err`/`dsp_err`
/// تمرّرها كما هي عبر `run_separation`) — وسواه فشلٌ نصّي كما كان، ولو حمل
/// «إلغاء» في متنه (مسار مجلدٍ باسمها مثلاً).
pub(crate) fn separate_cmd_error(e: String) -> SeparateCmdError {
    if e == crate::pipeline::CANCELLED_BY_USER {
        SeparateCmdError::Cancelled {
            code: "cancelled_by_user",
            error: e,
        }
    } else {
        SeparateCmdError::Plain(e)
    }
}

/// `F-P2-26`: حمولة تقدّم موسومة بالمصدر (`gui` | `bridge` | `ytdlp`) ومعرّف المهمّة.
pub(crate) fn progress_payload(pct: f32, source: &str, job_id: Option<u64>) -> serde_json::Value {
    serde_json::json!({
        "pct": pct.clamp(0.0, 1.0),
        "source": source,
        "jobId": job_id,
    })
}

/// Thin wrapper over pipeline::process_file (shared with CLI).
///
/// P1 ROOT CAUSE (same as download_media_cmd): this body runs 3–20 minutes
/// (ONNX + FFmpeg) and as a SYNC command sat INLINE on the main loop thread
/// — every click during a run queued behind it (black + Not Responding) while
/// renderer timers kept ticking. Now async + INTERNAL spawn_blocking; the
/// cancel flag is reset up front on the fast path, and emits keep flowing
/// from the worker. Frontend promise contract unchanged.
///
/// د5: الخطأ يعبر الآن الغلاف المرمَّز [`SeparateCmdError`] — الإلغاء برمزٍ،
/// والفشل نصّاً كما كان بالحرف.
/// Frozen Tauri IPC contract with `src/queue.ts` (9 optional command args).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn separate_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
    out_dir: String,
    mode: Option<String>,
    kind: Option<String>,
    quality: Option<u32>,
    format: Option<String>,
    keep_instrumental: Option<bool>,
    use_cuda: Option<bool>,
) -> Result<serde_json::Value, SeparateCmdError> {
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        let mode = mode.as_deref().and_then(crate::pipeline::Mode::parse).unwrap_or(crate::pipeline::Mode::Song);
        let keep_inst = keep_instrumental.unwrap_or(false);
        let cuda_enabled = use_cuda.unwrap_or(false);

        let kind = match kind.as_deref() {
            Some("video") => crate::pipeline::OutKind::Video { max_height: quality },
            _ => {
                let fmt = format
                    .as_deref()
                    .and_then(crate::pipeline::OutFormat::parse)
                    .unwrap_or(crate::pipeline::OutFormat::Mp3); // simple default: MP3
                crate::pipeline::OutKind::Audio { fmt }
            }
        };

        // م١: الفصل يمرّ بالمدخل الواحد `slots::run_separation_registered` فيأخذ فتحة جهاز
        // (والوسم "gui" يظهر في سِجلّ المهامّ)، وإلا بقي هذا المدخل خارج المحدِّد.
        let early_job = crate::slots::register_early("gui", Some(&path));
        let job_id = early_job.id();
        let out = crate::slots::run_separation_registered(
            early_job,
            Path::new(&path),
            Path::new(&out_dir),
            crate::slots::SeparateOptions {
                mode,
                kind,
                keep_instrumental: keep_inst,
                keep_vocals: true,
                use_cuda: cuda_enabled,
            },
            crate::slots::SeparateHooks {
                progress: &|p| {
                    if crate::throttle::emit_4hz().allow("sep-progress") {
                        let _ = app.emit("sep-progress", progress_payload(p, "gui", Some(job_id)));
                    }
                    true
                },
                stage: &|stage, p| {
                    // Sprint C2: visible pipeline stages for the UI
                    if crate::throttle::emit_4hz().allow("sep-stage") {
                        let _ = app.emit(
                            "sep-stage",
                            serde_json::json!({ "stage": stage, "pct": p.clamp(0.0, 1.0) }),
                        );
                    }
                },
                sink: None,
                priority: None,
            },
        )
        .map_err(separate_cmd_error)?;
        tracing::info!(target: "pipe", "program-path separate finished ({}; {})",
            crate::throttle::emit_4hz().report("sep-progress"), crate::throttle::emit_4hz().report("sep-stage"));

        // P2: drop auto-fetched sources after SUCCESS only — the bridge rule,
        // literally: same folder + real outputs exist + no output IS the source.
        // User files are never tracked, so they can never match.
        let mut outs: Vec<PathBuf> = Vec::new();
        for p in [&out.vocals, &out.instrumental, &out.video]
            .into_iter()
            .flatten()
        {
            outs.push(p.clone());
        }
        let src = Path::new(&path);
        if take_tracked_download(&downloaded, src)
            && crate::bridge::should_remove_bridge_source(src, Path::new(&out_dir), &outs)
        {
            match std::fs::remove_file(src) {
                Ok(()) => tracing::info!(target: "app", "حُذف المصدر المنزّل بعد نجاح المعالجة: {}", src.display()),
                Err(e) => tracing::warn!(target: "app", "تعذر حذف المصدر المنزّل {}: {e}", src.display()),
            }
        }

        Ok(serde_json::json!({
            "vocals": out.vocals.as_ref().map(|p| p.to_string_lossy()),
            "instrumental": out.instrumental.as_ref().map(|p| p.to_string_lossy()),
            "video": out.video.as_ref().map(|p| p.to_string_lossy()),
            "seconds": out.seconds,
        }))
    })
    .await
    .map_err(|e| SeparateCmdError::Plain(format!("separate worker failed: {e}")))?
}

/// Where the app writes its results (downloads + processed outputs).
pub(crate) fn results_dir() -> PathBuf {
    dirs::video_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("HaramLite")
}

/// Reveal a folder in the OS file manager. Shared by the `open_folder` command
/// and the tray menu (Sprint T2) so both behave identically.
pub(crate) fn open_in_explorer(target: &Path) -> Result<(), String> {
    launch_default_open(target)
}

/// Strip Windows verbatim prefix `\\?\` before passing to `explorer.exe`,
/// rejecting UNC verbatim paths (`\\?\UNC\...`) (`F-P1-03`).
pub(crate) fn strip_verbatim_prefix(p: &Path) -> Result<PathBuf, String> {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("UNC\\") {
            return Err("مسارات UNC غير مسموحة".into());
        }
        return Ok(PathBuf::from(rest));
    }
    Ok(p.to_path_buf())
}

fn reject_unsafe_open_input(raw: &str) -> Result<(), String> {
    if raw.contains('\0') {
        return Err("مسار غير صالح".into());
    }
    let trimmed = raw.trim();
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return Err("مسارات UNC غير مسموحة".into());
    }
    if trimmed.starts_with('/') || trimmed.starts_with('-') {
        return Err("مسار غير مسموح".into());
    }
    Ok(())
}

/// Validate a folder path for `open_folder` (`F-P1-03`):
/// - empty ⇒ `results_dir()` (only this path may be created via `create_dir_all`)
/// - non-empty ⇒ reject UNC/options/NUL, require existing directory, canonicalize + strip `\\?\`.
pub(crate) fn validate_open_folder_target(raw: &str) -> Result<PathBuf, String> {
    if raw.trim().is_empty() {
        let dir = results_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        return strip_verbatim_prefix(&std::fs::canonicalize(&dir).unwrap_or(dir));
    }
    reject_unsafe_open_input(raw)?;
    let target = PathBuf::from(raw.trim());
    if !target.is_dir() {
        return Err("المجلد غير موجود".into());
    }
    let canon = std::fs::canonicalize(&target).map_err(|e| e.to_string())?;
    if !canon.is_dir() {
        return Err("المسار ليس مجلداً".into());
    }
    strip_verbatim_prefix(&canon)
}

const ALLOWED_OPEN_FILE_EXTS: &[&str] = &[
    "mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "mp4", "mkv", "webm", "mov",
];

/// Validate a file path for `open_file` (`F-P1-03`):
/// - reject empty/NUL/UNC/options
/// - require existing regular file
/// - canonicalize + enforce strict media extension allowlist
/// - strip `\\?\` prefix before handing to `explorer.exe`.
pub(crate) fn validate_open_file_target(raw: &str) -> Result<PathBuf, String> {
    if raw.trim().is_empty() {
        return Err("الملف غير موجود".into());
    }
    reject_unsafe_open_input(raw)?;
    let target = PathBuf::from(raw.trim());
    if !target.exists() {
        return Err("الملف غير موجود".into());
    }
    let canon = std::fs::canonicalize(&target).map_err(|e| e.to_string())?;
    if !canon.is_file() {
        return Err("المسار ليس ملفاً".into());
    }
    let ext = canon
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !ALLOWED_OPEN_FILE_EXTS.contains(&ext.as_str()) {
        return Err("امتداد الملف غير مسموح للفتح".into());
    }
    strip_verbatim_prefix(&canon)
}

#[tauri::command]
pub(crate) fn open_folder(path: String) -> Result<(), String> {
    let target = validate_open_folder_target(&path)?;
    open_in_explorer(&target)
}

/// الخطة التي يُسلَّم بها ملف إلى مُشغّل النظام الافتراضي — **دالة نقية**:
/// لا عملية تُنشأ هنا، فيمكن لاختبار الانحدار أن يؤكّد على بناء الأمر بلا أي
/// إطلاق (واختبار يُطلق `start` يفتح نوافذ، فلا يُكتب).
///
/// **العيب الذي تعالجه** (المراجعة الأمنية لـ0.2.7): كان السطر
/// `Command::new("cmd").args(["/c","start","",&path])`. وRust لا يقتبس الوسيط
/// إلا إذا حمل مسافة أو علامة تنصيص، و`cmd` يعيد تحليل السطر: فمسار **بلا
/// مسافة** فيه `&` أو `|` أو `^` يصير **أمراً ثانياً**. والوصول قائم: المسار
/// مشتقّ من اسم الملف الذي منحه yt-dlp للتنزيل، وهو من **عنوان الفيديو**،
/// و`sanitize_title` (`yt_dlp.rs:875-883`) لا يستبدل `&` — فعنوان مثل
/// `a&calc.mp3` يجعل `cmd` يشغّل `calc.mp3`.
///
/// الآن لا وسيط تفسيري إطلاقاً: `explorer` / `open` / `xdg-open` يتلقّون
/// المسار **وسيطاً واحداً** في `CreateProcess` مباشر، و«افتح هذا العنصر
/// ببرنامجه الافتراضي» هو ما تفعله هذه البرامج بوسيط عادي — السلوك نفسه بلا
/// لغة أوامر في الوسط.
pub(crate) fn default_open_plan(target: &Path) -> (&'static str, Vec<std::ffi::OsString>) {
    #[cfg(target_os = "windows")]
    let plan = {
        // `explorer` يقرأ `/e` و`/n` و`/separate` و`/root,<p>` و`/select,<p>`
        // **خياراً** لا عنصراً. المستدعي يمرّر مساراً مطلقاً (حرف قرص أولاً)
        // فلا يمكن أن يتحقّق ذلك؛ والحارس يبقى لأن الدالة متاحة داخل الصنف.
        let arg = if is_explorer_option(target) {
            let mut safe = std::ffi::OsString::from(".\\");
            safe.push(target.as_os_str());
            safe
        } else {
            target.as_os_str().to_os_string()
        };
        ("explorer", vec![arg])
    };
    #[cfg(target_os = "macos")]
    let plan = ("open", vec![target.as_os_str().to_os_string()]);
    #[cfg(target_os = "linux")]
    let plan = ("xdg-open", vec![target.as_os_str().to_os_string()]);
    plan
}

/// هل يقرأ `explorer` هذه الوسيطة كخيار من خياراته؟ القائمة منقولة عن
/// `open-5.4.1/src/windows.rs:59` (حِزمة المُشغّل المستعملة في المنظومة).
#[cfg(target_os = "windows")]
pub(crate) fn is_explorer_option(p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    matches!(s.as_str(), "/e" | "/n" | "/separate")
        || s.starts_with("/root,")
        || s.starts_with("/select,")
}

/// ينفّذ الخطة: عملية **واحدة**، بلا صدفة، وبـ`CREATE_NO_WINDOW` فلا تومض
/// نافذة حتى لو صار المُشغّل برنامجاً بطرفية.
pub(crate) fn launch_default_open(target: &Path) -> Result<(), String> {
    let (program, args) = default_open_plan(target);
    let mut cmd = std::process::Command::new(program);
    cmd.args(&args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub(crate) fn open_file(path: String) -> Result<(), String> {
    let target = validate_open_file_target(&path)?;
    launch_default_open(&target)
}

/// مفتاح حالة CUDA والمزوّد كما تراه الواجهة — دالة **نقية** كي يُختبر العقد بلا
/// تطبيق Tauri (والاختبار الحيّ عبر IPC في `p2_tests`).
///
/// ن-٣: `provider` هو المزوّد الفعّال في **آخر جلسة فصل**، مقروءاً من
/// `provider.json` (`separator::read_provider`) لا من `ACTIVE_PROVIDER` — ذاك
/// `OnceLock` فأول جلسة في العملية تفوز، والملف يُكتب في **كل** جلسة، فالملف
/// أصدق لسؤال «ما الذي عملت عليه آخر جلسة». و`provider_known = false` تعني
/// «لم تُجرَّ جلسة فصل بعد» (أو ملف تالف) ⇒ **لا «CPU»**: الحقل `null` صريح،
/// ولا صفر ولا ادّعاء.
pub(crate) fn cuda_status_payload(
    nvidia: bool,
    cuda: bool,
    provider: Option<String>,
) -> serde_json::Value {
    let known = provider.is_some();
    serde_json::json!({
        "nvidia": nvidia,
        "cuda": cuda,
        "provider": provider,
        "provider_known": known,
    })
}

/// Smart CUDA toggle support: NVIDIA GPU present? runtime DLLs ready?
/// `cuda: true` means the sixteen runtime files sit in the app's bin folder
/// (self-downloaded) — the UI offers the one-click install when false.
/// (ن-٣: ومعه `provider` و`provider_known` — آخر جلسة فصل، أو «لم يُقَس بعد».)
#[tauri::command]
pub(crate) fn cuda_status() -> serde_json::Value {
    cuda_status_payload(
        crate::cuda_runtime::nvidia_gpu_present(),
        crate::cuda_runtime::is_available(),
        crate::separator::read_provider(),
    )
}

/// CUDA_RUNTIME_PLAN: download + verify + install the CUDA runtime on first
/// enable. Progress and completion arrive as `cuda-install` / `cuda-install-done`
/// events; any failure leaves DirectML untouched (condition 3). The worker's
/// body is panic-guarded and ALWAYS emits a done event, so the UI can never
/// hang on the progress bar (audit).
static CUDA_INSTALLING: AtomicBool = AtomicBool::new(false);

struct CudaInstallGuard;
impl Drop for CudaInstallGuard {
    fn drop(&mut self) {
        CUDA_INSTALLING.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn spawn_cuda_install_once(
    app: tauri::AppHandle,
    thread_name: &'static str,
) -> Result<(), String> {
    if CUDA_INSTALLING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        tracing::info!(target: "app", "تثبيت CUDA قيد التنفيذ بالفعل — تجاهل طلب مكرر");
        return Ok(());
    }
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            let _guard = CudaInstallGuard;
            use tauri::Emitter;
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::cuda_runtime::install(&|name, p| {
                    let _ = handle.emit(
                        "cuda-install",
                        serde_json::json!({ "file": name, "pct": p.clamp(0.0, 1.0) }),
                    );
                })
            }));
            let res = match res {
                Ok(r) => r,
                Err(_) => Err("عطل داخلي غير متوقع أثناء التنزيل".to_string()),
            };
            let _ = handle.emit(
                "cuda-install-done",
                serde_json::json!({ "ok": res.is_ok(), "error": res.err().unwrap_or_default() }),
            );
        });
    if let Err(e) = spawned {
        CUDA_INSTALLING.store(false, Ordering::SeqCst);
        return Err(e.to_string());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn install_cuda_runtime(app: tauri::AppHandle) -> Result<(), String> {
    spawn_cuda_install_once(app, "cuda-install")
}

/// Functional gap: cancel a running BROWSER job from the desktop UI.
#[tauri::command]
pub(crate) fn cancel_bridge_job() -> Result<(), String> {
    crate::bridge::cancel_via_gui()
}

/// **م٢ — عقد IPC مُجمَّد** (الواجهة تُبنى عليه): المهامّ النشطة الآن.
///
/// `JobInfo` أربعة حقول بأسمائها: `id` · `label` · `path` · `started_ms`،
/// و`path` هو ما تُطابق به الواجهة عنصر الطابور بالمهمّة. ولا يُغيَّر بلا
/// تصريح (نظيره في `slots.rs`).
#[tauri::command]
pub(crate) fn active_jobs() -> Vec<crate::slots::JobInfo> {
    crate::slots::active_jobs()
}

/// **م٢**: إلغاء مهمّة واحدة بمعرّفها. `true` = الإلغاء **وقع** (الرمز مضبوط
/// وشجرة عملياتها قُتلت)، `false` = لا مهمّة بهذا المعرّف (انتهت قبله).
#[tauri::command]
pub(crate) fn cancel_job(id: u64) -> bool {
    crate::slots::cancel_job(id)
}

/// **م٢**: إلغاء كل المهامّ النشطة — يعيد عدد ما أُلغى فعلاً.
#[tauri::command]
pub(crate) fn cancel_all_jobs() -> usize {
    crate::slots::cancel_all()
}

/// Functional gap: cancel the file the WATCH folder is processing right now
/// (the watcher thread itself keeps running).
#[tauri::command]
pub(crate) fn cancel_watch_file() {
    crate::watch_service::cancel_current();
}
