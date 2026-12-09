mod atomic;
mod autostart;
mod bridge;
pub use bridge::FIREFOX_EXT_ID;
mod calibrate;
mod cli;
mod cuda_runtime;
mod decide;
mod dynamics;
mod effects;
mod filters;
mod ipc_guard;
mod livemap;
mod logging;
mod loudness;
mod media;
mod paths;
mod pipeline;
mod player;
mod playermap;
mod proc;
mod repair;
mod reverb_delay;
mod scratch;
mod seal;
pub mod segments;
mod segqueue;
mod separator;
mod session;
mod settings;
mod silence;
mod slots;
mod stft;
mod telegram;
mod tg_managed;
mod tg_stats;
mod throttle;
mod tray;
mod unit_sink;
mod update_check;
mod v1proto;
mod watch_service;
mod yt_dlp;
mod zip_extract;

// حارس تفنيد م٦-ب (مسار `clip`) — اختبارات فقط: لا يصل إلى الإنتاج ولا إلى bins.
// **ومسبار الحضور انتقل داخله**: بناء `PipelineOutput` مع `page_kept` يجعل غياب
// الحقل خطأَ بناءٍ صريحاً — وقد قِيس ذلك حرفياً على `main` قبل الدمج:
// `error[E0560]: struct `PipelineOutput` has no field named `page_kept``.
#[cfg(test)]
mod m6b_clip_guard;

// Audit 2026-09-15 (٨): مانيفست comctl32 **v6** لثنائي اختبار المكتبة وحده.
//
// أي اختبار يلمس `watch_service::apply_settings` يسحب `run_watch` → الـpipeline
// → `rfd` (‏`comctl32!TaskDialogIndirect`) إلى هذا الثنائي؛ وبلا مانيفست يطلب
// v6 يُحمَّل v5 الافتراضي فلا يجد الدالة ⇒ الثنائي **لا يُقلع** أصلاً
// (‏`STATUS_ENTRYPOINT_NOT_FOUND / 0xc0000139`) ويسقط `cargo test` كله.
//
// tauri-build يمنح المانيفست لـ bins وحدها (`rustc-link-arg-bins`)، وcargo لا
// يملك تعليمة ربط تخصّ ثنائي اختبار المكتبة وحده (التفصيل والدليل في `build.rs`)
// — فالثنائي يربط هنا مكتبة الموارد التي ولّدها `build.rs` في OUT_DIR، وهي
// تحمل مانيفست v6 نفسه (متحقَّق منه مقابل `test-comctl32.manifest`).
// `#[cfg(test)]` تعني أن الإنتاج وbins لا يتغيّران.
#[cfg(test)]
#[link(name = "resource", kind = "static")]
extern "C" {}

use std::path::{Path, PathBuf};
use tauri::Manager;

use logging::LogLine;
use pipeline::Mode;

/// Release builds use windows_subsystem="windows" (no console). When the user
/// runs the exe from a terminal with CLI args, attach to that parent console
/// and rebind Rust's stdout/stderr so prints become visible.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console() {
    unsafe {
        use windows_sys::Win32::System::Console::{
            AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };

        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            // reopen CONOUT$ as our std handles (safe: no CRT involved)
            if let Ok(f) = std::fs::OpenOptions::new()
                .write(true)
                .read(true)
                .open("CONOUT$")
            {
                use std::os::windows::io::AsRawHandle;
                let h = f.as_raw_handle();
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
                std::mem::forget(f); // keep the handle valid for process lifetime
            }
        }
    }
}

#[cfg(any(not(windows), debug_assertions))]
fn attach_parent_console() {}

/// Sprint B2: Windows toasts need an explicit AppUserModelID. NSIS installs
/// register it via the Start Menu shortcut; portable runs would otherwise
/// fail silently — this call makes notifications work wherever possible.
#[cfg(target_os = "windows")]
fn set_explicit_aumid() {
    unsafe {
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        let id: Vec<u16> = "com.harammute.haramlite"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

#[cfg(not(target_os = "windows"))]
fn set_explicit_aumid() {}

/// و-٤: الرمز الفعلي لهذه الجلسة، مع تطبيع عبر الملف.
///
/// التوليد يقع في `load_or_create_nonce`، والكتابة **قبل** ربط المنفذ: لو
/// رُبط أولاً لتسابق اتصالٌ وصولَ الرمز إلى الملف.
fn session_nonce(base: &Path) -> Vec<u8> {
    let n = ipc_guard::load_or_create_nonce(base);
    ipc_guard::effective_nonce(base, &n)
}

/// المنفذ المحلي الذي يحجز به حارس الإقلاع الواحد.
const SINGLE_INSTANCE_PORT: u16 = 48765;

/// ماذا أجاب من يحجز المنفذ حين سألناه أن يُظهر نافذته؟
///
/// التمييز مقصود: **«لم يجب» ليست «وافقت»**. الخلط بينهما هو العطل المُصلَح
/// هنا: النسخة الجديدة كانت تقرأ الجواب ثم تخرج **بصمت** على كل حال، فيظن
/// المستخدم أن البرنامج لم يقلع (والنسخة القديمة تحتلّ المنفذ).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Answer {
    /// نسخة من هذه العائلة أقرّت الطلب: نافذتها ستظهر، فنخرج صامتين.
    Acknowledged,
    /// لا ملف رمز في مجلد البيانات ⇒ لا نسخة من عائلة 0.2.6 تعمل (بل أقدم).
    NoNonce,
    /// ملف رمز موجود ولم يصل إقرار: النسخة العاملة لا تعرف البروتوكول المصادَق.
    Unanswered,
}

/// قرار الإقلاع من جواب النسخة القائمة — دالة **نقية**، وهي موضع الاختبار
/// السلبي: جدولٌ يقول «متجاهَل ⇒ صمت» هو بالضبط ما يمنعه هذا الجدول.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Boot {
    Silent,
    Warn,
}

fn boot_decision(answer: Answer) -> Boot {
    match answer {
        Answer::Acknowledged => Boot::Silent,
        Answer::NoNonce | Answer::Unanswered => Boot::Warn,
    }
}

/// بايت الجواب على حمولة سلك: إقرارٌ للمصادَق وحده.
///
/// مستخرجٌ من حلقة المستمع كي يقيسه الاختبار على مقبس حقيقي — فيثبت أن
/// الطرفين (المستمع والسائل) يتفقان على البروتوكول فعلاً لا في التعليق.
fn probe_answer(nonce: &[u8], wire: &[u8]) -> u8 {
    if ipc_guard::authentic_request(nonce, wire) {
        ipc_guard::ACCEPT_BYTE
    } else {
        ipc_guard::REJECT_BYTE
    }
}

/// اسأل النسخة التي تحجز المنفذ أن تُظهر نافذتها، وأعِد **ما أجابت**.
///
/// المنفذ مُمرَّر لا ثابتاً: هذا ما يجعل القرار قابلاً للقياس على منفذ عابر في
/// الاختبار، فلا يُنازع نسخة حقيقية تعمل على المنفذ الحقيقي.
fn ask_running_instance(port: u16, data_dir: &Path) -> Answer {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    // بلا رمز على القرص لا شيء نُصادق به — وهذه بالضبط حالة الانتقال من نسخة
    // أقدم: لا ملف رمز لها أصلاً. لا اتصال هنا (والاختبار يقيس ذلك).
    let Some(nonce) = ipc_guard::load_nonce(data_dir) else {
        return Answer::NoNonce;
    };
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return Answer::Unanswered;
    };
    let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    if s.write_all(&ipc_guard::request_bytes(&nonce)).is_err() {
        return Answer::Unanswered;
    }
    let mut ack = [0u8; 1];
    match s.read(&mut ack) {
        // إقرار صريح وحده يُعدّ إظهاراً. بايت الرفض، أو إغلاق بلا جواب، أو
        // انتهاء المهلة (نسخة قديمة تتجاهل ما لا تعرفه) — كلها «لم تُظهر».
        Ok(1) if ack[0] == ipc_guard::ACCEPT_BYTE => Answer::Acknowledged,
        _ => Answer::Unanswered,
    }
}

/// صندوق رسالة أصلي: هذه اللحظة **تسبق بناء تطبيق Tauri كله** (`logging::init`
/// لا يعمل إلا في `setup`)، فلا نافذة ولا سجل بعد — والقناة المضمونة الوحيدة
/// هي `user32!MessageBoxW`. (`rfd` لا يصلح هنا: يسحب `comctl32` ومانيفست v6.)
#[cfg(windows)]
fn show_boot_alert(title: &str, body: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (t, b) = (wide(title), wide(body));
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            b.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(not(windows))]
fn show_boot_alert(title: &str, body: &str) {
    eprintln!("{title}\n{body}");
}

/// النسخة التي تحجز المنفذ لم تُظهر نافذتها: قُل ذلك صراحةً بدل الخروج الصامت.
///
/// الرسالة تسمّي السبب (و-٢: لا فشل صامت)، وتذكر المنفذ ليُشخَّص بها الحالة
/// النادرة التي يحجز فيها المنفذَ برنامجٌ آخر لا HaramLite.
fn alert_unanswered_instance(answer: Answer) {
    let cause = match answer {
        Answer::NoNonce => "النسخة العاملة أقدم من 0.2.6، فهي لا تعرف طلب الإظهار المصادَق.",
        _ => "النسخة العاملة لم تستجب لطلب الإظهار — أو أن ما يحجز المنفذ ليس HaramLite.",
    };
    let body = format!(
        "هناك نسخة من HaramLite تعمل الآن، فلم تُفتح هذه النسخة.\n\n\
         السبب: {cause}\n\n\
         للمتابعة: أغلِق النسخة العاملة إغلاقاً كاملاً — أيقونة الشريط في صندوق \
         النظام ← «خروج كامل» — ثم شغّل هذه النسخة مرة أخرى.\n\n\
         (منفذ الحلقة المحلية: {SINGLE_INSTANCE_PORT})"
    );
    // لا مشترك سجل في هذه اللحظة؛ السطر يبقى ليظهر لو رُكّب واحد قبل الحارس يوماً.
    tracing::error!(target: "app", "نسخة أخرى تحجز المنفذ ولم تُؤكّد الإظهار — أُبلغ المستخدم صراحةً");
    show_boot_alert("HaramLite — نسخة أخرى تعمل", &body);
}

/// Single-instance guard: bind a loopback TCP listener as an OS-level mutex.
/// A second instance asks the RUNNING one to show its window (important when
/// the running instance was started hidden by the browser bridge), then exits.
///
/// و-٤: الطلب لم يبقَ «بايت واحد» — بل بادئة `HLSI` + رمز الجلسة المخزَّن في
/// `paths::data_dir()`. الاتصال بغير الرمز **يُرفض بصمت** (بايت الرفض بلا
/// إظهار نافذة). الحدّ المتبقّي منصوص في `ipc_guard`: من يقرأ الملف بنفس
/// صلاحية المستخدم يعرف الرمز، والأثر الأقصى يبقى «إظهار نافذة».
///
/// وتكملة و-٤ (0.2.6): الرفض صار **مقروءاً للمستخدم**. كان الفرع كله يخرج
/// بصمت، فمن شغّل نسخة جديدة ونسخة أقدم في الشريط لا يرى شيئاً أبداً؛ الآن
/// عدم الإقرار يُقال صراحةً في صندوق نظام ويُخرج برمز 1.
fn take_single_instance() -> Option<std::sync::mpsc::Receiver<()>> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::Duration;
    match TcpListener::bind(("127.0.0.1", SINGLE_INSTANCE_PORT)) {
        Ok(listener) => {
            let (tx, rx) = mpsc::channel::<()>();
            // الرمز قبل أول اتصال ممكن؛ فشل الكتابة لا يمنع الجلسة.
            let nonce = session_nonce(&paths::data_dir());
            std::thread::spawn(move || {
                // Audit 2026-09-15 (٤.ج): كان `incoming().flatten()` يُسقط أخطاء
                // `accept` بصمت — وعند فشل دائم (استنفاد مقابض مثلاً) تدور الحلقة
                // بلا نوم فتلهب نواة كاملة إلى الأبد. الآن يُعدّ الخطأ المتتابع:
                // الخطأ الأول يمر فوراً (عابر لا يستحق تأخيراً)، ومن الثاني نوم
                // 250ms × عدد الأخطاء بسقف 20 خطأ ⇒ 5 ثوانٍ. الحدّ 20 محاولة
                // يجعل أسوأ حالة 12 محاولة في الدقيقة بدل دوران مشغول، ويبقى
                // الاستئناف فورياً (لا تضخيم أسّي) فالاتصال الشرعي التالي يُقبل
                // بلا تأخير ملموس. العدّاد يُصفَّر عند أول اتصال ناجح.
                //
                // و-٤: البروتوكول تغيّر — كان بايتاً واحداً `0x01` يقبله أي
                // ضيف؛ الآن `HLSI` + الرمز، ولا إظهار إلا للمطابق.
                let mut consec_err: u32 = 0;
                loop {
                    let mut stream = match listener.accept() {
                        Ok((s, _)) => {
                            consec_err = 0;
                            s
                        }
                        Err(_) => {
                            consec_err = consec_err.saturating_add(1);
                            if consec_err > 1 {
                                let backoff =
                                    Duration::from_millis(250 * u64::from(consec_err.min(20)));
                                std::thread::sleep(backoff);
                            }
                            continue;
                        }
                    };
                    // نبضة الجسر (اتصال بلا بيانات) تُقرأ بصفر بايتات؛ الطلب
                    // الحقيقي يحمل البادئة والرمز. الردّ بايت واحد يخبر
                    // المرسل هل أُظهرت النافذة — ومن رُفض يخرج بصمت.
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
                    let mut buf = [0u8; ipc_guard::WIRE_MAGIC.len() + ipc_guard::NONCE_BYTES];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let answer = probe_answer(&nonce, &buf[..n]);
                    let _ = stream.write_all(&[answer]);
                    if answer == ipc_guard::ACCEPT_BYTE {
                        let _ = tx.send(());
                    }
                }
            });
            Some(rx)
        }
        Err(_) => {
            // نسخة تعمل بالفعل: اطلب منها أن تُظهر نافذتها. الإقرار وحده يعني
            // أن نافذة ستظهر (فنخرج صامتين)؛ وأي شيء آخر **يُقال** ثم نخرج.
            let answer = ask_running_instance(SINGLE_INSTANCE_PORT, &paths::data_dir());
            match boot_decision(answer) {
                Boot::Silent => std::process::exit(0),
                Boot::Warn => {
                    alert_unanswered_instance(answer);
                    std::process::exit(1);
                }
            }
        }
    }
}

/// Public CLI entrypoint called from main.rs.
pub fn cli_entry(args: &[String]) -> i32 {
    attach_parent_console();
    // CUDA_RUNTIME_PLAN (الشرط 2): مسار DLL قبل أي خيط وأي ORT
    cuda_runtime::ensure_dll_path();
    logging::init_cli();
    cli::entry(args)
}

/// Public Native Messaging host entrypoint (Sprint E) called from main.rs.
pub fn native_host_entry() -> i32 {
    bridge::native_host_entry()
}

/// Silent post-install/post-update host registration called from main.rs (`--register-native-host`).
pub fn register_native_host_cli() -> i32 {
    match bridge::register_current_exe() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("register-native-host failed: {e}");
            1
        }
    }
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
async fn download_media_cmd(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    out_dir: String,
) -> Result<String, String> {
    let cancel = state.cancel_flag.clone();
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        let final_out_dir = if out_dir.trim().is_empty() {
            dirs::video_dir().unwrap_or_else(|| PathBuf::from("."))
                .join("HaramLite")
        } else {
            PathBuf::from(out_dir)
        };

        let path = yt_dlp::download_media(&url, &final_out_dir, &|p| {
            // P1: ≤4Hz channel — source rate is whatever yt-dlp does on this
            // pipe (measured 1.4 lines/s slow, unknowable fast); the UI paints
            // per frame at most, so anything above 4Hz was pure IPC load.
            if throttle::emit_4hz().allow("dl-progress") {
                let _ = app.emit("dl-progress", p.clamp(0.0, 1.0));
            }
            true
        }, &cancel, yt_dlp::Source::Local)
        .map_err(|e| e.to_string())?;
        tracing::info!(target: "ytdlp", "program-path download finished ({})", throttle::emit_4hz().report("dl-progress"));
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
async fn playlist_count_cmd(
    state: tauri::State<'_, AppState>,
    url: String,
) -> Result<serde_json::Value, String> {
    let cancel = state.cancel_flag.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let entries = yt_dlp::playlist_listing(&url, &cancel, yt_dlp::Source::Local)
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
async fn download_playlist_item_cmd(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    index: u32,
    out_dir: String,
) -> Result<serde_json::Value, String> {
    // Reset cancel flag before starting (separate_file's convention) — a
    // stale flag from an earlier cancel must not kill this item instantly.
    state.cancel_flag.store(false, Ordering::SeqCst);
    let cancel = state.cancel_flag.clone();
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        let final_out_dir = if out_dir.trim().is_empty() {
            dirs::video_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("HaramLite")
        } else {
            PathBuf::from(out_dir)
        };
        let result = yt_dlp::download_playlist_item(
            &url,
            index,
            &final_out_dir,
            &|p| {
                if throttle::emit_4hz().allow("dl-progress") {
                    let _ = app.emit("dl-progress", p.clamp(0.0, 1.0));
                }
                true
            },
            &cancel,
            yt_dlp::Source::Local,
        );
        // الإلغاء يُقرأ من العلم نفسه (ضُبط أثناء هذا المدخل) — لا نصّاً.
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
async fn update_ytdlp(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let outcome = yt_dlp::ensure_updated(true, &|p| {
            let _ = app.emit("dl-progress", p.clamp(0.0, 1.0));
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
fn ytdlp_local_version() -> Option<String> {
    yt_dlp::local_version()
}

#[tauri::command]
fn is_portable() -> bool {
    paths::is_portable()
}

/// هـ.١/هـ.٤: فحص الإصدار من `releases/latest` على GitHub (بلا توقيع وبلا
/// `latest.json`). إصدار التطبيق الحالي يُقرأ من الحزمة نفسها —
/// `package_info().version`، أي `tauri.conf.json` — لا من سلسلة مكتوبة بيد،
/// فإصدار مُزوَّر في الإعداد يكفي لاختبار «إصدار أقدم يكتشف الأحدث» (هـ.٣).
/// `force=true` (زرّ الإعدادات) ينادي GitHub دائماً، و`force=false` (الإقلاع)
/// يقرأ كاش ٢٤ ساعة أولاً فلا نداء لكل إقلاع. Async + spawn_blocking كبقية
/// أوامر الشبكة (P1: نداء الشبكة لا يجلس على خيط الحلقة الرئيسية).
#[tauri::command]
async fn check_update(
    app: tauri::AppHandle,
    force: bool,
) -> Result<update_check::UpdateStatus, String> {
    let current = app.package_info().version.to_string();
    let status = tauri::async_runtime::spawn_blocking(move || update_check::check(&current, force))
        .await
        .map_err(|e| format!("update worker failed: {e}"))?;
    if status.update_available {
        tray::set_update_available(&app, status.latest.as_deref());
    } else if status.error.is_none() {
        tray::set_update_available(&app, None);
    }
    Ok(status)
}

#[tauri::command]
fn prepare_for_update() {
    clear_crash_marker();
}

#[tauri::command]
fn relaunch_app(app: tauri::AppHandle) {
    clear_crash_marker();
    app.restart();
}

/// Sprint B2: system notification for completion events. On Windows this
/// needs an AUMID + Start Menu shortcut (NSIS creates them; portable runs
/// may fail silently) — the frontend falls back to an in-app toast + sound.
#[tauri::command]
fn notify_done(app: tauri::AppHandle, title: String, body: String) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(&title)
        .body(&body)
        .show()
        .map_err(|e| e.to_string())
}

/// Sprint C1: full component health (ffmpeg/ffprobe/yt-dlp/model) for the
/// first-run setup / self-repair wizard.
#[tauri::command]
fn health_check_cmd() -> Vec<repair::HealthRow> {
    repair::health_rows()
}

/// Sprint C1: download + SHA-256 verify + atomically install one missing
/// component from the `assets-v1` GitHub release. Async + internal
/// spawn_blocking (P1: big download must never sit on the main loop thread).
#[tauri::command]
async fn repair_component(app: tauri::AppHandle, key: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let path = repair::repair(&key, &|p| {
            let _ = app.emit("repair-progress", p.clamp(0.0, 1.0));
        })?;
        Ok(path.display().to_string())
    })
    .await
    .map_err(|e| format!("repair worker failed: {e}"))?
}

#[tauri::command]
async fn probe_media(path: String) -> Result<media::MediaInfo, String> {
    // P1: ffprobe subprocess wait leaves the main loop thread.
    tauri::async_runtime::spawn_blocking(move || {
        media::probe(Path::new(&path)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("probe worker failed: {e}"))?
}

/// B1/B2 support: frontend-side existence validation without ffprobe.
#[tauri::command]
fn path_exists(path: String) -> bool {
    Path::new(&path).exists()
}

#[tauri::command]
fn path_is_dir(path: String) -> bool {
    Path::new(&path).is_dir()
}

#[tauri::command]
async fn extract_audio(path: String, format: String, out_dir: String) -> Result<String, String> {
    // P1: ffmpeg subprocess wait leaves the main loop thread.
    tauri::async_runtime::spawn_blocking(move || {
        let out = media::extract_audio(Path::new(&path), &format, Path::new(&out_dir))
            .map_err(|e| e.to_string())?;
        tracing::info!(target: "media", "extracted {format}: {}", out.display());
        Ok(out.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("extract worker failed: {e}"))?
}

#[tauri::command]
async fn remux_to_mp4(
    video: String,
    audio_wav: String,
    out_path: String,
) -> Result<String, String> {
    // P1: ffmpeg subprocess wait leaves the main loop thread.
    tauri::async_runtime::spawn_blocking(move || {
        let out = media::remux_video_with_audio(
            Path::new(&video),
            Path::new(&audio_wav),
            Path::new(&out_path),
        )
        .map_err(|e| e.to_string())?;
        tracing::info!(target: "media", "remuxed mp4: {}", out.display());
        Ok(out.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("remux worker failed: {e}"))?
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
enum SeparateCmdError {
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
fn separate_cmd_error(e: String) -> SeparateCmdError {
    if e == crate::pipeline::CANCELLED_BY_USER {
        SeparateCmdError::Cancelled {
            code: "cancelled_by_user",
            error: e,
        }
    } else {
        SeparateCmdError::Plain(e)
    }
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
#[tauri::command]
async fn separate_file(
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
    // Reset cancel flag before starting (fast path — never blocked).
    state.cancel_flag.store(false, Ordering::SeqCst);
    let cancel = state.cancel_flag.clone();
    let downloaded = state.downloaded.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;

        let mode = mode.as_deref().and_then(Mode::parse).unwrap_or(Mode::Song);
        let keep_inst = keep_instrumental.unwrap_or(false);
        let cuda_enabled = use_cuda.unwrap_or(false);

        let kind = match kind.as_deref() {
            Some("video") => pipeline::OutKind::Video { max_height: quality },
            _ => {
                let fmt = format
                    .as_deref()
                    .and_then(pipeline::OutFormat::parse)
                    .unwrap_or(pipeline::OutFormat::Mp3); // simple default: MP3
                pipeline::OutKind::Audio { fmt }
            }
        };

        // م١: الفصل يمرّ بالمدخل الواحد `slots::run_separation` فيأخذ فتحة جهاز
        // (والوسم "gui" يظهر في سِجلّ المهامّ)، وإلا بقي هذا المدخل خارج المحدِّد.
        let out = slots::run_separation("gui", Path::new(&path), Path::new(&out_dir), mode, kind, keep_inst, true, cuda_enabled, &|p| {
            if throttle::emit_4hz().allow("sep-progress") {
                let _ = app.emit("sep-progress", p.clamp(0.0, 1.0));
            }
            !cancel.load(Ordering::SeqCst)
        }, &|stage, p| {
            // Sprint C2: visible pipeline stages for the UI
            if throttle::emit_4hz().allow("sep-stage") {
                let _ = app.emit("sep-stage", serde_json::json!({ "stage": stage, "pct": p.clamp(0.0, 1.0) }));
            }
        }, None, None).map_err(separate_cmd_error)?;
        tracing::info!(target: "pipe", "program-path separate finished ({}; {})",
            throttle::emit_4hz().report("sep-progress"), throttle::emit_4hz().report("sep-stage"));

        // P2: drop auto-fetched sources after SUCCESS only — the bridge rule,
        // literally: same folder + real outputs exist + no output IS the source.
        // User files are never tracked, so they can never match.
        let mut outs: Vec<PathBuf> = Vec::new();
        for p in [&out.vocals, &out.instrumental, &out.video].into_iter().flatten() {
            outs.push(p.clone());
        }
        let src = Path::new(&path);
        if take_tracked_download(&downloaded, src)
            && bridge::should_remove_bridge_source(src, Path::new(&out_dir), &outs)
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

/// د5: عقد الغلاف المرمَّز — الإلغاء برمزٍ والفشل نصّاً كما كان **ولو حمل
/// «إلغاء» في متنه** (مجلدٌ باسمها — قبول د5 حرفياً)، والترميز نفسه كما
/// تعاقدت الواجهة عليه (`untagged`: نصٌّ مسطَّح للفشل، وكائن بالرمز للإلغاء).
#[cfg(test)]
mod separate_cmd_error_tests {
    use super::*;

    #[test]
    fn d5_cancellation_travels_as_a_code_and_failures_stay_plain_strings() {
        // الإلغاء: الجملة الواحدة ⇒ رمز + متنها.
        let e = separate_cmd_error(crate::pipeline::CANCELLED_BY_USER.to_string());
        match e {
            SeparateCmdError::Cancelled { code, error } => {
                assert_eq!(code, "cancelled_by_user", "الرمز هو ما تعرفه الواجهة");
                assert_eq!(
                    error,
                    crate::pipeline::CANCELLED_BY_USER,
                    "المتن الجملة نفسها"
                );
            }
            SeparateCmdError::Plain(_) => panic!("الإلغاء وصل نصّاً بلا رمز"),
        }
        // فشل في مجلد «إلغاء»: نصّه يحمل الكلمة ولا هو إلغاءً ⇒ نصّي كما كان.
        let e = separate_cmd_error("فشل كتابة المخرج في C:\\out\\إلغاء\\x.mp3".into());
        assert!(
            matches!(e, SeparateCmdError::Plain(_)),
            "فشلٌ يحمل «إلغاء» في مساره مرّ إلغاءً"
        );
        // وفشل عادي نصّي كما كان.
        assert!(matches!(
            separate_cmd_error("ffmpeg exited with code 1".into()),
            SeparateCmdError::Plain(_)
        ));
        // والترميز: نصٌّ مسطَّح للفشل، وكائن {code, error} للإلغاء.
        let plain = serde_json::to_value(separate_cmd_error("boom".into())).unwrap();
        assert_eq!(plain, serde_json::json!("boom"));
        let coded = serde_json::to_value(separate_cmd_error(
            crate::pipeline::CANCELLED_BY_USER.to_string(),
        ))
        .unwrap();
        assert_eq!(
            coded,
            serde_json::json!({
                "code": "cancelled_by_user",
                "error": crate::pipeline::CANCELLED_BY_USER
            })
        );
    }
}

/// v1 player surface (songs scope): session queue truth. All instant
/// (pure engine calls, no I/O) except `player_prepare`, which runs the real
/// decode→map→decide path once per file. Audio output wiring is the
/// end-to-end prototype slice — not here.
#[tauri::command]
fn player_open(state: tauri::State<'_, AppState>, total_secs: f64, chunk_secs: f64) -> u64 {
    state
        .player_sessions
        .lock()
        .map(|mut s| s.open(total_secs, chunk_secs))
        .unwrap_or(u64::MAX)
}

#[tauri::command]
fn player_status(
    state: tauri::State<'_, AppState>,
    id: u64,
    pos: f64,
) -> Result<serde_json::Value, String> {
    let sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(serde_json::json!({
        "chunks": e.chunk_count(),
        "chunk": e.chunk_of(pos),
        "states": e.states_snapshot(),
        "can_start": e.can_start(),
        "frozen": e.exhausted(pos),
        "next_needed": e.next_needed(pos),
    }))
}

#[tauri::command]
fn player_advance(state: tauri::State<'_, AppState>, id: u64, pos: f64) -> Result<usize, String> {
    let mut sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get_mut(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(e.consume_through(pos))
}

#[tauri::command]
fn player_seek(
    state: tauri::State<'_, AppState>,
    id: u64,
    pos: f64,
) -> Result<player::SeekAction, String> {
    let sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(e.seek(pos))
}

#[tauri::command]
fn player_close(state: tauri::State<'_, AppState>, id: u64) -> bool {
    state
        .player_sessions
        .lock()
        .map(|mut s| s.close(id))
        .unwrap_or(false)
}

/// Decode `input` into the per-process scratch dir and read the stereo mix.
///
/// Audit 2026-09-15 (٤.ب.٦): the scratch dir is now owned by a drop guard, so
/// BOTH `?` below (normalize, read) can no longer skip the cleanup and leave
/// `%TEMP%\hl_player_<pid>` behind for the next run to inherit.
fn read_normalized_mix(input: &Path) -> Result<(Vec<f32>, Vec<f32>, u32), String> {
    let work = std::env::temp_dir().join(format!("hl_player_{}", std::process::id()));
    let _scratch = crate::scratch::ScratchGuard::new(&work);
    let normalized = media::normalize_for_engine(input, &work).map_err(|e| e.to_string())?;
    separator::read_wav_stereo(&normalized).map_err(|e| e.to_string())
}

/// Precompute the real position map of a file (decode + silence map +
/// decision over every chunk). Async + worker (ffmpeg + full scan); returns
/// absolute mute/duck ranges plus the per-minute cost evidence.
/// Marks every chunk of session `id` Ready on success, so `player_status`
/// stops reporting the stale "waiting for chunks" freeze after the map is
/// built (field defect 3: status must reflect reality).
#[tauri::command]
async fn player_prepare(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: u64,
    path: String,
    chunk_secs: f64,
) -> Result<serde_json::Value, String> {
    // Fail fast on an unknown session — never run ffmpeg for a dead id.
    let store = state.player_sessions.clone();
    {
        let sessions = store.lock().map_err(|e| e.to_string())?;
        if sessions.get(id).is_none() {
            return Err("unknown player session".to_string());
        }
    }
    let handed = path.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || {
        let input = PathBuf::from(&path);
        let (l, r, sr) = read_normalized_mix(&input)?;
        let rep =
            v1proto::build_position_map(&l, &r, sr, chunk_secs, &decide::DecideConfig::default());
        Ok::<_, String>(serde_json::json!({
            "total_secs": rep.total_audio_secs,
            "chunks": rep.chunks,
            "muted_fraction": rep.muted_fraction,
            "ducked_fraction": rep.ducked_fraction,
            "minute_cost_ms": rep.minute_cost_ms,
        }))
    })
    .await
    .map_err(|e| format!("prepare worker failed: {e}"))??;
    // و-١: النطاق الثابت في `tauri.conf.json` فارغ، فالسماح هنا **زمني**
    // ولهذا الملف وحده: الواجهة تستعمل بروتوكول الأصول مرة واحدة
    // (`src/player.ts:308`) على `plPath` — وهو نفس المسار الذي نجح الخلف
    // للتوّ في فكّ ترميزه وقراءته. مسار لم ينجح لا يُسمح له بشيء.
    // و-١ ب: وللمنح نافذة (الأقدم يُسحب بـ`forbid_file`)، فالمرجع الوحيد الذي
    // يمكن أن يفشل هو إعادة منح مسار أُبطل — ولا يُسقط ذلك الخريطة التي حُسبت
    // للتوّ: تُسجَّل الحالة بصوت عالٍ ويُعاد التقرير (أسوأ حاله ألا يشتغل الصوت
    // لهذا الملف، ولا فشل صامت).
    if let Err(e) = ipc_guard::allow_asset_for_frontend(&app, Path::new(&handed)) {
        tracing::error!(target: "app", "نطاق الأصول: {e}");
    }
    // The map covers the whole file — every queued chunk is now inspectable.
    let marked = {
        let mut sessions = store.lock().map_err(|e| e.to_string())?;
        match sessions.get_mut(id) {
            Some(e) => {
                e.mark_all_ready();
                e.chunk_count()
            }
            None => return Err("unknown player session".to_string()),
        }
    };
    let mut out = rep;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("marked_ready".to_string(), serde_json::json!(marked));
    }
    Ok(out)
}

#[tauri::command]
fn ping() -> serde_json::Value {
    serde_json::json!({
        "app": "HaramLite",
        "version": env!("CARGO_PKG_VERSION"),
        "rust": rustc_version(),
    })
}

fn rustc_version() -> String {
    // Compile-time stamp of the toolchain that built us.
    option_env!("RUSTC_VERSION")
        .unwrap_or(env!("CARGO_PKG_RUST_VERSION"))
        .to_string()
}

#[tauri::command]
fn get_recent_logs(limit: usize) -> Vec<LogLine> {
    logging::recent_logs(limit)
}

#[tauri::command]
fn push_log(level: String, message: String) {
    logging::push_line(&level, &message);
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
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let target = if path.trim().is_empty() {
        results_dir()
    } else {
        PathBuf::from(path)
    };

    if !target.exists() {
        let _ = std::fs::create_dir_all(&target);
    }

    open_in_explorer(&target)
}

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct AppState {
    cancel_flag: Arc<AtomicBool>,
    settings: Arc<Mutex<settings::Settings>>,
    /// P2: sources fetched via download_media_cmd this session (canonicalized
    /// when possible). ONLY these may be auto-removed after a successful
    /// separation — user files never enter this set, by construction.
    downloaded: Arc<Mutex<HashSet<PathBuf>>>,
    /// v1 player surfaces: queue truth per opened file (maps live in the
    /// worker; the store keeps engines only).
    player_sessions: Arc<Mutex<player::PlayerStore>>,
}

/// Canonicalize for set identity; fall back to the raw path (deleted or
/// not-yet-existing files must still match).
fn download_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn remember_downloaded(set: &Mutex<HashSet<PathBuf>>, path: &Path) {
    if let Ok(mut s) = set.lock() {
        s.insert(download_key(path));
    }
}

/// Take-once: true only for a tracked auto-download (removes it so a later
/// manual re-process of the same path is treated as a user file).
fn take_tracked_download(set: &Mutex<HashSet<PathBuf>>, path: &Path) -> bool {
    set.lock()
        .map(|mut s| s.remove(&download_key(path)))
        .unwrap_or(false)
}

/// مالك 2026-11-24/١٣ — نقية (مُختبرة): هل **مدخل الإزالة ميت**؟
/// `UninstallString` يشير إلى ملفٍ غير موجود ⇒ المثبّت القادم يجري مُزيله
/// المفقود فيفشل بـ"Unable to uninstall!" (قياس على جهاز المالك: مدخل
/// 0.2.8 بمجلدٍ مفقود عملاً بكل تثبيت قادم). القراءة: القسم الأول بين
/// علامتَي اقتباس هو الملف (المثبّتون يقتبسون ثم تلحق وسائط مثل `_?=`)،
/// وبلا اقتباس حتى أول مسافة. الصمت في الحالات الغامضة (بلا سطر/مسار
/// فارغ) — لا حكم بلا معرفة.
fn uninstall_entry_dead(uninstall_string: &str, exe_exists: &dyn Fn(&Path) -> bool) -> bool {
    let raw = uninstall_string.trim();
    if raw.is_empty() {
        return false;
    }
    let path_str = if let Some(stripped) = raw.strip_prefix('"') {
        stripped.split('"').next().unwrap_or("").trim()
    } else {
        raw.split_whitespace().next().unwrap_or("")
    };
    if path_str.is_empty() {
        return false;
    }
    !exe_exists(Path::new(path_str))
}

/// مالك 2026-11-24/١٣ — الإصلاح الذاتي عند الإقلاع: مدخلُ إزالةٍ **لمنتجنا**
/// (DisplayName = "HaramLite" حصراً — لا نمسّ منتجات الغير) يشير إلى
/// `uninstall.exe` مفقود يُصافى من HKCU كي لا يفشل التثبيت القادم. والعائد
/// عدد ما صُفّي (0 في غير ويندوز).
fn clean_dead_uninstall_entry() -> usize {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let uninstall_root = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
        let key = match hkcu.open_subkey_with_flags(uninstall_root, KEY_READ) {
            Ok(k) => k,
            Err(_) => return 0,
        };
        let mut cleaned = 0;
        for sub in key.enum_keys().flatten() {
            let sk = match key.open_subkey_with_flags(&sub, KEY_READ) {
                Ok(k) => k,
                Err(_) => continue,
            };
            let display: String = sk.get_value("DisplayName").unwrap_or_default();
            if display != "HaramLite" {
                continue;
            }
            let us: String = sk.get_value("UninstallString").unwrap_or_default();
            if uninstall_entry_dead(&us, &|p| p.is_file()) {
                let full = format!("{uninstall_root}\\{sub}");
                match hkcu.delete_subkey(&full) {
                    Ok(()) => {
                        cleaned += 1;
                        tracing::info!(
                            target: "app",
                            "صُفّي مدخل إزالة ميت (مزيله مفقود) لكي لا يفشل التثبيت القادم: {full}"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(target: "app", "تعذر تصفية مدخل الإزالة الميت {full}: {e}")
                    }
                }
            }
        }
        cleaned
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

fn redact_settings_value(mut v: serde_json::Value) -> serde_json::Value {
    v["telegram_rotate_token"] = serde_json::Value::Null;
    v
}

fn clear_managed_if_manual_token_changed(
    current: &settings::Settings,
    new: &mut settings::Settings,
    explicit_token_change: bool,
) {
    if current.telegram_managed && explicit_token_change {
        new.telegram_managed = false;
        new.telegram_managed_bot_id.clear();
        new.telegram_rotate_token.clear();
    }
}

/// Sprint D1: read the unified settings (Rust-backed single source of truth).
#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    let v = serde_json::to_value(&*s).map_err(|e| e.to_string())?;
    Ok(redact_settings_value(v))
}

/// Audit 2026-09-15 (٤.ب.١): the file is the source of truth, so publish to
/// memory only **after** the write succeeded. Publishing first left a failed
/// write with the running app ahead of the disk (new values in memory, old
/// file on disk) and the error only reached `console.error` in the UI.
fn persist_then_publish(
    mem: &Mutex<settings::Settings>,
    new: &settings::Settings,
    save: impl FnOnce(&settings::Settings) -> Result<(), String>,
) -> Result<(), String> {
    save(new)?;
    let mut cur = mem.lock().map_err(|e| e.to_string())?;
    *cur = new.clone();
    Ok(())
}

/// Sprint D1/D2: persist settings, notify the UI, and apply watch-folder
/// changes immediately (start/stop/restart the watcher thread).
///
/// **ب4 (0.3.0) — أمرٌ غير متزامن والعمل الحاجب في `spawn_blocking`**: كان
/// الأمر متزامناً على خيط الواجهة، والحفظ (قرص) وتطبيق الخدمات (كان ينضم
/// لخيط مراقبة في وسط مهمّة DSP) يُمسِكان الواجهة كلها. الآن: التحقق
/// والقصّ متزامنان (رخيص)، والحفظ والتطبيق في `spawn_blocking` بالترتيب
/// نفسه — **والقبول النهائي (<100ms على خيط مشغول) من القياس الحي
/// للإقفال (§٧-5)**، وآلية عدم الامساك نفسها مقيسة في `watch_service::b4_*`.
#[tauri::command]
async fn set_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // The UI no longer keeps the bot secrets in localStorage (a second
    // plaintext copy at rest, and it defeated sealing). So on any unrelated
    // settings push it cannot resend them: `null` (or a missing key) means
    // "unchanged", an empty string means "clear" — explicit, never guessed.
    let mut value = value;
    if !value.is_object() {
        return Err("settings payload must be an object".into());
    }
    let current = state.settings.lock().map_err(|e| e.to_string())?.clone();
    let explicit_token_change = value
        .get("telegram_token")
        .and_then(|v| v.as_str())
        .map(|s| s.trim() != current.telegram_token.trim())
        .unwrap_or(false);
    for (key, existing) in [
        ("telegram_token", current.telegram_token.clone()),
        ("telegram_api_hash", current.telegram_api_hash.clone()),
        (
            "telegram_rotate_token",
            current.telegram_rotate_token.clone(),
        ),
    ] {
        let unchanged = value.get(key).map(|v| v.is_null()).unwrap_or(true);
        if unchanged {
            value[key] = serde_json::Value::String(existing);
        }
    }
    // **ج2 (0.3.0) — بوابة حفظ عنوان خادم تيليجرام المحلي**: تُحكَم عند
    // **التغيّر** فقط (كل حفظٍ عَرَضيٍّ يمرّ بالعنوان القائم كما هو)،
    // وعلم التأكيد يُقرأ من الحمولة الخام قبل استهلاكها — رفضٌ هنا يعني
    // **لا حفظاً ولا `bot{token}`** يُرسل إلى العنوان (البوابة قبل
    // `persist_then_publish` والبقاء على الإعداد القائم).
    let local_url_confirmed = value
        .get("telegram_local_url_confirmed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // م١: القصّ قبل الحفظ والنشر — `from_value` لا يمرّ بـ`settings::load`،
    // فبدون هذا السطر يُحفظ سقف 7 ويُعرض في الواجهة ويُرسل ثانيةً.
    let mut new: settings::Settings = serde_json::from_value(value).map_err(|e| e.to_string())?;
    new.normalize();
    clear_managed_if_manual_token_changed(&current, &mut new, explicit_token_change);
    {
        let old_local = current.telegram_local_url.trim().to_string();
        let new_local = new.telegram_local_url.trim().to_string();
        if !new_local.is_empty() && new_local != old_local {
            match telegram::telegram_local_url_gate(&new.telegram_local_url, local_url_confirmed) {
                telegram::LocalUrlGate::Allow { warning } => {
                    if let Some(w) = warning {
                        tracing::warn!(target: "telegram", "{w}");
                        crate::logging::push_line("warn", &w);
                    }
                }
                telegram::LocalUrlGate::Refuse(reason) => {
                    return Err(reason);
                }
            }
        }
    }
    let mem = state.settings.clone();
    let app_data = paths::data_dir();
    let new_for_apply = new.clone();
    // ب4: القرص وتطبيق الخدمات عمْلٌ حاجب — خارج خيط الواجهة، **بالترتيب
    // نفسه** (النشر في الذاكرة بعد نجاح الكتابة فقط — ٤.ب.١).
    tauri::async_runtime::spawn_blocking(move || {
        persist_then_publish(&mem, &new_for_apply, |s| {
            settings::save(&app_data, s).map_err(|e| e.to_string())
        })?;
        watch_service::apply_settings(&new_for_apply);
        telegram::apply_settings(&new_for_apply);
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    // م١: سقف الفتحات إعداد حيّ — يُطبَّق على المهامّ **الجديدة** بلا إعادة
    // تشغيل، ولا يُقاطع المهامّ الجارية (وهو المضمون المقيس في `slots.rs`).
    slots::set_limit(new.max_concurrent_jobs);
    // Tray labels follow the app language (no-op when nothing moved).
    tray::refresh_lang(&app, &new.lang);
    use tauri::Emitter;
    let v = redact_settings_value(serde_json::to_value(&new).map_err(|e| e.to_string())?);
    let _ = app.emit("settings-changed", v.clone());
    Ok(v)
}

fn set_bridge_enabled_setting(
    app: &tauri::AppHandle,
    state: &AppState,
    enabled: bool,
) -> Result<(), String> {
    use tauri::Emitter;
    let mut next = state.settings.lock().map_err(|e| e.to_string())?.clone();
    next.bridge_enabled = enabled;
    next.bridge_auto_asked = true;
    let app_data = paths::data_dir();
    persist_then_publish(&state.settings, &next, |s| {
        settings::save(&app_data, s).map_err(|e| e.to_string())
    })?;
    if let Ok(v) = serde_json::to_value(&next) {
        let _ = app.emit("settings-changed", redact_settings_value(v));
    }
    Ok(())
}

/// Sprint E2: register HaramLite as a Native Messaging host for the given
/// browser (writes the host manifest + HKCU registry keys) and persist
/// `bridge_enabled = true`.
#[tauri::command]
fn register_native_host(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    browser: String,
) -> Result<String, String> {
    let msg = bridge::register(&app, &browser)?;
    set_bridge_enabled_setting(&app, &state, true)?;
    Ok(msg)
}

/// Sprint E3: live integration status for the persistent checkbox —
/// ground truth is manifest + registry, never the cached setting.
///
/// **١-ب (2026-10-05)**: «الآن» = **دقائق** لا شهر. كان `MONTH_SECS = 30 يوم`
/// يُعدّ أي اتصال خلال شهر «متصل الآن» ⇒ شارة خضراء كاذبة. والقاعدة
/// الموثّقة باقية: **لا يُستنتج الغياب من سجلّ قديم** (إضافة أُزيلت تترك
/// آخر اتصالها خلفها) — فالتصنيف الآن ثلاثي: `extension_now` (دقائق) ·
/// `extension_seen` (وجود في السجلّ) · غياب. والإصلاح **في العرض لا التسجيل**
/// — `host_seen` و`seen_within` لم يُمَسا.
///
/// **التصنيف دالة نقية** ([`classify_host_recency`]) كي يُقاس بلا AppHandle
/// — ومُفسِد «أعِد الشهر» يُسقط اختبارها.
#[tauri::command]
fn bridge_status(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> serde_json::Value {
    let setting_enabled = state
        .settings
        .lock()
        .map(|s| s.bridge_enabled)
        .unwrap_or(true);
    // هل اتصل متصفح بهذا التطبيق من قبل؟ لا يمكن لتطبيق مكتبي أن يعدّ إضافات
    // المتصفح المثبَّتة، لكن المضيف يُسجّل أصل كل إضافة تتصل به — وسجلّ حديث
    // يعني أن الإضافة موجودة، وسجلّ غائب أو قديم يعني «لا نعرف» فيُوجَّه
    // المستخدم إلى صفحة الإضافة بدل أن يُترك يخمّن.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (
        extension_now,
        extension_seen,
        extension_minutes_ago,
        extension_days_ago,
        extension_origin,
    ) = match bridge::host_seen() {
        Some((ts, origin)) => {
            let (is_now, is_seen) = classify_host_recency(ts, now);
            (
                is_now,
                is_seen,
                Some(now.saturating_sub(ts) / 60),
                Some(now.saturating_sub(ts) / 86_400),
                origin,
            )
        }
        None => (false, false, None, None, String::new()),
    };
    serde_json::json!({
        "enabled": setting_enabled && bridge::is_registered(&app),
        "extension_now": extension_now,
        "extension_seen": extension_seen,
        "extension_minutes_ago": extension_minutes_ago,
        "extension_days_ago": extension_days_ago,
        "extension_origin": extension_origin,
    })
}

/// «الآن» = **دقائق** (١-ب) — لا شهر. اتصال خلال [`HOST_NOW_SECS`] ⇒
/// `(now=true, seen=true)`؛ وخلال [`HOST_PRESENCE_SECS`] فقط ⇒
/// `(now=false, seen=true)` («آخر اتصال قبل …» بلا ادّعاء «الآن»)؛ وما
/// بعده ⇒ `(false, false)` — **ولا يُستنتج الغياب** (قاعدة `host_seen`).
///
/// **نقي** (`seen_within` نفسه) كي يُقاس بلا AppHandle — ومُفسِد «أعِد
/// الحدّ إلى 30 يوماً» يُسقط اختبارها.
fn classify_host_recency(ts: u64, now: u64) -> (bool, bool) {
    (
        bridge::seen_within(ts, now, HOST_NOW_SECS),
        bridge::seen_within(ts, now, HOST_PRESENCE_SECS),
    )
}

/// «الآن» = 5 دقائق — **دقائق لا شهر** (١-ب). لو صار 30 يوماً سقط اختبار
/// `host_recency_now_is_minutes_not_a_month`.
const HOST_NOW_SECS: u64 = 5 * 60;
/// وجود في السجلّ (30 يوم) — **ليس** «متصل الآن»؛ يُستعمل لعرض
/// «آخر اتصال قبل …» فقط. ولا يُستنتج الغياب بعده.
const HOST_PRESENCE_SECS: u64 = 30 * 24 * 3600;

/// **١-ب — قياس تصنيف الحداثة** (كانت الاختبارات تمرّر `extension_now`
/// جاهزاً فمُفسِد «أعِد الشهر» لا يُسقط شيئاً). الحدود المطلوبة حرفياً:
/// `now − 10 دقائق` ⇒ `now=false` · `now − دقيقة` ⇒ `now=true` ·
/// `now − يومان` ⇒ `seen=true` و`now=false`.
///
/// **المُفسِد**: لو عاد `HOST_NOW_SECS` إلى `30 * 24 * 3600` (شهر) سقط
/// `host_recency_now_is_minutes_not_a_month` عند حدّ الـ10 دقائق.
#[cfg(test)]
mod host_recency_tests {
    use super::*;

    const NOW: u64 = 1_700_000_000;

    #[test]
    fn host_recency_now_is_minutes_not_a_month() {
        // قبل 10 دقائق: خارج حدّ الدقائق (5) — لا «الآن».
        let (is_now, is_seen) = classify_host_recency(NOW - 10 * 60, NOW);
        assert!(!is_now, "10 دقائق ليست «الآن» — حدّ الدقائق لا الشهر");
        assert!(is_seen, "10 دقائق ما تزال داخل نافذة الوجود");
    }

    #[test]
    fn host_recency_a_minute_ago_is_now() {
        let (is_now, is_seen) = classify_host_recency(NOW - 60, NOW);
        assert!(is_now, "دقيقة واحدة = «الآن»");
        assert!(is_seen);
    }

    #[test]
    fn host_recency_two_days_is_seen_but_not_now() {
        let (is_now, is_seen) = classify_host_recency(NOW - 2 * 24 * 3600, NOW);
        assert!(!is_now, "يومان ليسا «الآن»");
        assert!(
            is_seen,
            "يومان داخل نافذة الوجود (30 يوماً) — لا يُستنتج الغياب"
        );
    }

    /// **المُفسِد المضبوط**: لو صار الحدّ 30 يوماً، الـ10 دقائق تصبح
    /// «الآن» ⇒ هذا الاختبار يُسقط بالحرف.
    #[test]
    fn the_month_mutant_would_be_caught() {
        // نسخة مُصلحة من التصنيف بحدّ شهر — تُثبت أن القياس يلتقطها.
        fn classify_with_month(ts: u64, now: u64) -> (bool, bool) {
            const MONTH: u64 = 30 * 24 * 3600;
            (
                bridge::seen_within(ts, now, MONTH),
                bridge::seen_within(ts, now, HOST_PRESENCE_SECS),
            )
        }
        let (mutant_now, _) = classify_with_month(NOW - 10 * 60, NOW);
        assert!(
            mutant_now,
            "نسخة الشهر تقول «الآن» عند 10 دقائق — وهذا بالضبط ما يلتقطه \
             `host_recency_now_is_minutes_not_a_month`"
        );
        // والإنتاج يقول العكس:
        let (prod_now, _) = classify_host_recency(NOW - 10 * 60, NOW);
        assert!(!prod_now, "الإنتاج يجب ألا يُعدّ 10 دقائق «الآن»");
    }

    /// الحدّ الاسمي مثبَّت: 5 دقائق لا 30 يوماً (وليس assert على const).
    #[test]
    fn now_threshold_is_five_minutes() {
        let computed_now = 5 * 60u64;
        let exported = HOST_NOW_SECS;
        assert_eq!(exported, computed_now, "HOST_NOW_SECS must stay 5 minutes");
        assert_ne!(
            exported,
            30 * 24 * 3600,
            "HOST_NOW_SECS must NOT be a month"
        );
    }
}
/// هل يشغّل ويندوز البرنامج مع الإقلاع؟ (يُقرأ من الريجستري مباشرة)
#[tauri::command]
fn autostart_status() -> serde_json::Value {
    serde_json::json!({ "enabled": autostart::is_enabled() })
}

/// تفعيل/إلغاء التشغيل مع النظام. عند التفعيل يُكتب سطر الأمر مع
/// `--hidden-start` فيقلع البرنامج في الخلفية (بوت تيليجرام وتكامل
/// المتصفح) بلا فتح نافذة.
#[tauri::command]
fn set_autostart(on: bool) -> Result<serde_json::Value, String> {
    autostart::set_enabled(on)?;
    Ok(serde_json::json!({ "enabled": autostart::is_enabled() }))
}

/// Sprint E3: checkbox-off path — keep Native Messaging host manifests/keys
/// registered so the extension can still tell "installed, integration off"
/// from "not installed", while persisting `bridge_enabled = false`.
#[tauri::command]
fn unregister_native_host(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    bridge::ensure_registered();
    set_bridge_enabled_setting(&app, &state, false)?;
    Ok("أُوقف التكامل مع المتصفح ✓".into())
}

/// Sprint T1: live Telegram worker state for the settings panel (running,
/// last error, queue, paired id, whether a pairing code is live).
#[tauri::command]
fn telegram_status() -> serde_json::Value {
    telegram::status_json()
}

/// Sprint T1: the one-time pairing code shown in the panel. `force` mints a new
/// one (the previous code is invalidated); otherwise the live code is returned,
/// or a fresh one is minted when none is live.
#[tauri::command]
fn telegram_pairing_code(force: bool) -> serde_json::Value {
    telegram::pairing_code(force)
}

/// م٥: «📊 إحصاءات» للمالك — الاسم · الـID · عدد الملفات · الحجم، **من الملف
/// وحده** (‏`<data_dir>/telegram/stats/<id>.json`) ولا يُحصي شيئاً آخر.
#[tauri::command]
fn telegram_stats(state: tauri::State<'_, AppState>) -> serde_json::Value {
    let owner = state
        .settings
        .lock()
        .map(|s| s.telegram_user_id.trim().parse::<i64>().ok())
        .unwrap_or(None);
    let id = owner.unwrap_or(0);
    let data = paths::data_dir();
    let rec = tg_stats::load(&data, id);
    serde_json::json!({
        "id": id,
        "name": rec.as_ref().map(|r| r.name.clone()).unwrap_or_default(),
        "files": rec.as_ref().map(|r| r.files).unwrap_or(0),
        "bytes": rec.as_ref().map(|r| r.bytes).unwrap_or(0),
        "known": rec.is_some(),
        "text": tg_stats::text_for(id, rec.as_ref()),
    })
}

/// م٥: «استخدم اسم HaramLite وصورته للبوت» — نداء صريح بنتيجة صريحة: نجح
/// (‏وأي اسم سابق خُزِّن) أو **فشل مُسمّى بالسبب**، ولا ادّعاء قبل نجاح النداء.
#[tauri::command]
fn telegram_set_bot_identity(enabled: bool) -> Result<serde_json::Value, String> {
    telegram::set_identity_now(enabled).map_err(|e| e.to_string())
}

/// م٥: «اضبط الأوامر» — `setMyCommands` بنطاق محادثة المالك و`deleteMyCommands`
/// للنطاق الافتراضي (صفر أوامر عامة)، بنتيجة صريحة.
#[tauri::command]
fn telegram_set_commands() -> Result<serde_json::Value, String> {
    telegram::set_commands_now().map_err(|e| e.to_string())
}

#[tauri::command]
async fn telegram_managed_pair_start() -> Result<serde_json::Value, String> {
    let gen = tg_managed::begin_pair_generation();
    tauri::async_runtime::spawn_blocking(move || {
        let started = tg_managed::start_managed_pairing(&tg_managed::broker_url())?;
        let qr_svg = tg_managed::render_qr_svg(&started.qr_url)?;
        if !tg_managed::set_active_pair_session_if_current(gen, started.nonce, started.secret) {
            return Err("أُلغي الربط التلقائي قبل اكتمال البدء".to_string());
        }
        Ok(serde_json::json!({
            "qr_url": started.qr_url,
            "qr_svg": qr_svg,
            "expires_in": started.expires_in,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn telegram_managed_pair_cancel() {
    tg_managed::clear_active_pair_session();
}

#[tauri::command]
async fn telegram_managed_pair_poll(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mem = state.settings.clone();
    let (res, changed_settings) = tauri::async_runtime::spawn_blocking(move || -> Result<(serde_json::Value, Option<settings::Settings>), String> {
        let Some((nonce, secret)) = tg_managed::get_active_pair_session() else {
            return Ok((serde_json::json!({ "status": "expired" }), None));
        };
        let broker = tg_managed::broker_url();
        match tg_managed::poll_managed_pairing(&broker, &nonce, &secret)? {
            tg_managed::PollOutcome::AwaitingStart => {
                Ok((serde_json::json!({ "status": "awaiting_start" }), None))
            }
            tg_managed::PollOutcome::Pending => {
                Ok((serde_json::json!({ "status": "pending" }), None))
            }
            tg_managed::PollOutcome::Expired => {
                tg_managed::clear_active_pair_session();
                Ok((serde_json::json!({ "status": "expired" }), None))
            }
            tg_managed::PollOutcome::Delivered(payload) => {
                let app_data = paths::data_dir();
                let mut next = settings::load(&app_data);
                tg_managed::apply_paired_payload(&mut next, &payload);
                persist_then_publish(&mem, &next, |s| {
                    settings::save(&app_data, s).map_err(|e| e.to_string())
                })?;
                if let Err(e) = tg_managed::ack_managed_pairing(&broker, &nonce, &secret) {
                    tracing::warn!(target: "telegram", "تم حفظ الاقتران وتعذّر إرسال ack للوسيط: {e}");
                }
                tg_managed::clear_active_pair_session();
                telegram::apply_settings(&next);
                let out = serde_json::json!({
                    "status": "delivered",
                    "bot_user_id": payload.bot_user_id,
                    "owner_user_id": payload.owner_user_id,
                });
                Ok((out, Some(next)))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    if let Some(updated) = changed_settings {
        use tauri::Emitter;
        let v = redact_settings_value(serde_json::to_value(&updated).map_err(|e| e.to_string())?);
        let _ = app.emit("settings-changed", v);
        let _ = app.emit("telegram-status", telegram::status_json());
    }
    Ok(res)
}

#[tauri::command]
async fn telegram_managed_rotate(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mem = state.settings.clone();
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let app_data = paths::data_dir();
        let broker = tg_managed::broker_url();
        let next = tg_managed::rotate_managed_bot_and_ack(&app_data, &broker)?;
        if let Ok(mut g) = mem.lock() {
            *g = next.clone();
        }
        telegram::apply_settings(&next);
        Ok::<settings::Settings, String>(next)
    })
    .await
    .map_err(|e| e.to_string())??;

    use tauri::Emitter;
    let v = redact_settings_value(serde_json::to_value(&updated).map_err(|e| e.to_string())?);
    let _ = app.emit("settings-changed", v);
    let _ = app.emit("telegram-status", telegram::status_json());
    Ok(serde_json::json!({ "ok": true }))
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
fn cuda_status_payload(nvidia: bool, cuda: bool, provider: Option<String>) -> serde_json::Value {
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
fn cuda_status() -> serde_json::Value {
    cuda_status_payload(
        cuda_runtime::nvidia_gpu_present(),
        cuda_runtime::is_available(),
        separator::read_provider(),
    )
}

/// CUDA_RUNTIME_PLAN: download + verify + install the CUDA runtime on first
/// enable. Progress and completion arrive as `cuda-install` / `cuda-install-done`
/// events; any failure leaves DirectML untouched (condition 3). The worker's
/// body is panic-guarded and ALWAYS emits a done event, so the UI can never
/// hang on the progress bar (audit).
#[tauri::command]
async fn install_cuda_runtime(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Emitter;
    let handle = app.clone();
    std::thread::Builder::new()
        .name("cuda-install".into())
        .spawn(move || {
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
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn cancel_process(state: tauri::State<'_, AppState>) {
    state.cancel_flag.store(true, Ordering::SeqCst);
    // م١: يوسم أيضاً رمز الإلغاء **لكل مهمّة** في سِجلّ المهامّ. سلوك المستخدم
    // لم يتغيّر: الإلغاء الفعلي ما زال بالعلم العام أعلاه (لأن `prog` تقرؤه)،
    // وهذه الرموز يقرؤها بند م٢ حين يقتل شجرة العمليات.
    let marked = slots::cancel_all();
    tracing::warn!(target: "app", "تم إرسال أمر الإلغاء... (وُسمت {marked} مهمّة نشطة)");
}

/// Functional gap: cancel a running BROWSER job from the desktop UI.
#[tauri::command]
fn cancel_bridge_job() -> Result<(), String> {
    bridge::cancel_via_gui()
}

/// **م٢ — عقد IPC مُجمَّد** (الواجهة تُبنى عليه): المهامّ النشطة الآن.
///
/// `JobInfo` أربعة حقول بأسمائها: `id` · `label` · `path` · `started_ms`،
/// و`path` هو ما تُطابق به الواجهة عنصر الطابور بالمهمّة. ولا يُغيَّر بلا
/// تصريح (نظيره في `slots.rs`).
#[tauri::command]
fn active_jobs() -> Vec<slots::JobInfo> {
    slots::active_jobs()
}

/// **م٢**: إلغاء مهمّة واحدة بمعرّفها. `true` = الإلغاء **وقع** (الرمز مضبوط
/// وشجرة عملياتها قُتلت)، `false` = لا مهمّة بهذا المعرّف (انتهت قبله).
#[tauri::command]
fn cancel_job(id: u64) -> bool {
    slots::cancel_job(id)
}

/// **م٢**: إلغاء كل المهامّ النشطة — يعيد عدد ما أُلغى فعلاً.
#[tauri::command]
fn cancel_all_jobs() -> usize {
    slots::cancel_all()
}

/// Functional gap: cancel the file the WATCH folder is processing right now
/// (the watcher thread itself keeps running).
#[tauri::command]
fn cancel_watch_file() {
    watch_service::cancel_current();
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
fn is_explorer_option(p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    matches!(s.as_str(), "/e" | "/n" | "/separate")
        || s.starts_with("/root,")
        || s.starts_with("/select,")
}

/// ينفّذ الخطة: عملية **واحدة**، بلا صدفة، وبـ`CREATE_NO_WINDOW` فلا تومض
/// نافذة حتى لو صار المُشغّل برنامجاً بطرفية.
fn launch_default_open(target: &Path) -> Result<(), String> {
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
fn open_file(path: String) -> Result<(), String> {
    let target = PathBuf::from(path);
    if !target.exists() {
        return Err("الملف غير موجود".into());
    }
    // صيغة مطلقة: `explorer` يقرأ ما يبدأ بـ`/` خياراً، والمسار المطلق لا يمكن
    // أن يكون خياراً. وبلا `canonicalize` — بادئة `\\?\` تفصيل Win32 لا ينبغي
    // أن يراه `explorer`.
    let target = std::path::absolute(&target).unwrap_or(target);
    launch_default_open(&target)
}

/// Crash forensics: a marker written at boot and removed on graceful exit.
/// If it survives to the NEXT boot, the previous session was killed without
/// a clean shutdown (the user reported random silent crashes — this turns
/// them into visible evidence).
fn crash_marker_path() -> Option<PathBuf> {
    Some(paths::data_dir().join("session.lock"))
}

fn note_previous_crash() {
    if let Some(marker) = crash_marker_path() {
        if marker.is_file() {
            let prev = std::fs::read_to_string(&marker).unwrap_or_default();
            tracing::warn!(
                target: "app",
                "⚠ الجلسة السابقة انتهت فجأة دون إغلاق رشيق{} — راجع نهاية السجل السابق",
                if prev.trim().is_empty() { String::new() } else { format!(" (بدأت: {})", prev.trim()) }
            );
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::fs::write(&marker, started.to_string());
    }
}

fn clear_crash_marker() {
    if let Some(marker) = crash_marker_path() {
        let _ = std::fs::remove_file(marker);
    }
}

/// Functional gap: kill-mid-run staging files (`*.download` next to
/// binaries/tools) were never cleaned and accumulated forever. Live runs
/// always write-then-rename within one process lifetime, so anything with
/// this suffix found at boot is by definition an orphan.
fn cleanup_crash_leftovers() {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.join("bin"));
            roots.push(parent.join("models"));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        roots.push(
            PathBuf::from(local)
                .join("com.harammute.haramlite")
                .join("tools"),
        );
    }
    // NOTE: per-file work dirs (`_haramlite_work/`) live next to user media
    // in unknown folders, so they cannot be swept globally — instead their
    // scratch FILES now carry the `_haramlite_` infix (media.rs) so the watch
    // folder at least never mistakes them for new inputs.
    let mut stack = roots;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) == Some("download") {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// **ماذا يفعل طلب الإغلاق؟** — دالّة قرار **واحدة** يقرؤها المعالج ويقيسها
/// اختبار (فلا يبقى السلوك مستنبطاً من فرعٍ داخل مُغلَق لا يُقاس).
///
/// **والقرار النهائي للمالك**: **الإخفاء** كما صُمِّم — **ولا إغلاق فعلي إطلاقاً**؛
/// فالنافذة تُخفى إلى الشريط (البوت والمراقبة والجسر يبقون، والعودة من قائمة
/// الأيقونة)، والحالة الداخلية للشاشة تبقى ما دامت العملية حيّة.
///
/// **ونافذة الإعدادات المستقلة أُزيلت** (قرار المالك 2026-09-24 بعد عطب ميداني
/// مقيس: صارت هي نافذة العملية الرئيسية، وبيضاء، وبقيت عالقة بعد إغلاق التطبيق)
/// ⇒ فالإعدادات **شاشة داخل هذه النافذة** (`src/settingsScreen.ts`)، ولا بناء
/// نافذة ثانية ولا لابل ثانٍ ولا قدرة له.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum CloseAction {
    /// يُمنع الإغلاق وتُخفى النافذة — **وهو سلوك كل النوافذ**.
    Hide,
}

/// **السلوك واحد لكل النوافذ** — والدالّة باقية لتكون **نقطة قرار واحدة**
/// مقيسة (ولو كان القرار واحداً اليوم، فالتغيير يقع في موضع واحد).
fn close_action(_label: &str) -> CloseAction {
    CloseAction::Hide
}

pub fn run() {
    // CUDA_RUNTIME_PLAN (الشرط 2): مسار بحث DLL قبل أي خيط وأي تهيئة ORT
    cuda_runtime::ensure_dll_path();
    // مالك 2026-11-24/١٣: مدخل الإزالة الميت (مزيله مفقود) يجعل كل تثبيتٍ
    // قادم يفشل بـ"Unable to uninstall!" — الإقلاع يصافيه قبل أن يحتاجه
    // المثبّت (منتجنا وحده في HKCU).
    clean_dead_uninstall_entry();
    let show_rx = take_single_instance();
    set_explicit_aumid();
    let shared_settings = Arc::new(Mutex::new(settings::Settings::default()));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            cancel_flag: Arc::new(AtomicBool::new(false)),
            settings: shared_settings.clone(),
            downloaded: Arc::new(Mutex::new(HashSet::new())),
            player_sessions: Arc::new(Mutex::new(player::PlayerStore::default())),
        })
        // Sprint T2 (owner's choice): closing the window HIDES it — the bot,
        // the watch folder and the browser bridge keep running, and the always
        // present tray icon is how you come back or quit for real. Before this,
        // the process could outlive its window with no handle at all, which is
        // exactly the complaint that produced tray.rs.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                match close_action(window.label()) {
                    // **الإخفاء لا الإغلاق** في كل النوافذ (قرار المالك النهائي
                    // بعد تصحيح المشرف): لا `destroy` ولا بناء من جديد.
                    CloseAction::Hide => {
                        api.prevent_close();
                        let _ = window.hide();
                        // **وسطر لكل نافذة — فالحدّ الذي لا يُسجَّل لا يُقاس**،
                        // وبلاغ «X لا يعمل» لا يمكن الحكم فيه بلا أثر في السجلّ:
                        // هذا السطر هو دليل وقوع الإخفاء (‏`INFO` بنفس النمط).
                        if window.label() == "main" {
                            tracing::info!(target: "app", "أُخفيت النافذة إلى الشريط — البرنامج يعمل في الخلفية (الإغلاق الكامل من قائمة الأيقونة)");
                        } else {
                            tracing::info!(
                                target: "app",
                                "أُخفيت نافذة «{}» عند طلب الإغلاق (لا تُدمَّر: تعود بحالتها من زرّ الإعدادات)",
                                window.label()
                            );
                        }
                    }
                }
            }
        })
        .setup(move |app| {
            // Second launch while we run (e.g. the user double-clicks the
            // shortcut while a hidden bridge instance is alive): bring the
            // main window forward instead of silently doing nothing.
            if let Some(rx) = show_rx {
                let handle = app.handle().clone();
                std::thread::Builder::new()
                    .name("show-requests".into())
                    .spawn(move || {
                        while rx.recv().is_ok() {
                            if let Some(w) = handle.get_webview_window("main") {
                                let _ = w.unminimize();
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                    })
                    .ok();
            }
            // Sprint T3: ONE place decides where app data lives, and the move
            // off the roaming profile happens here — before anything reads or
            // writes (the log folder included).
            let app_data = paths::data_dir();
            let _ = std::fs::create_dir_all(&app_data);
            let moved = paths::migrate_legacy(&paths::legacy_dir(), &app_data);
            let log_dir = app_data.join("logs");
            let shown = logging::init(log_dir);
            tracing::info!(target: "app", "HaramLite v{} starting — logs in {}", env!("CARGO_PKG_VERSION"), shown.display());
            match &moved {
                paths::Migration::Moved { files } => tracing::info!(
                    target: "app",
                    "نُقل مجلد البيانات من Roaming إلى LocalAppData ({files} ملفاً) — {}",
                    app_data.display()
                ),
                paths::Migration::Failed(e) => tracing::error!(
                    target: "app",
                    "تعذر نقل مجلد البيانات ({e}) — سأقرأ الإعدادات القديمة ولن أكتب فيها"
                ),
                paths::Migration::Nothing => {}
            }
            note_previous_crash();
            cleanup_crash_leftovers();
            // Audit F-1: push log lines to the UI as events instead of the
            // frontend polling get_recent_logs every 700ms.
            logging::attach_emitter(app.handle().clone());

            // Sprint D1/D2: load persisted settings and (re)start the watch
            // folder service so it survives app restarts.
            let mut loaded = settings::load(&app_data);
            if !settings::path(&app_data).exists() {
                // A failed migration must never cost the user their settings.
                loaded = settings::load(&paths::legacy_dir());
            }
            // Upgrade path: a file written before sealing existed holds its
            // secrets in the clear — seal it now, on this boot, rather than
            // waiting for a settings change that may never come.
            if settings::needs_sealing(&app_data) || settings::needs_sealing(&paths::legacy_dir()) {
                match settings::save(&app_data, &loaded) {
                    Ok(()) => tracing::info!(target: "app", "شُفّرت أسرار الإعدادات (توكن تيليجرام) عند الإقلاع"),
                    Err(e) => tracing::warn!(target: "app", "تعذر تشفير أسرار الإعدادات: {e}"),
                }
            }
            // Audit R-2 (corrected): commit the ORT environment ONCE at startup
            // (no providers at env level — sessions select their own), BEFORE
            // the watch folder can start processing.
            separator::init_ort_env();
            // مالك 2026-11-24/١٢ — التنزيل الذاتي الموعود يعمل عند الإقلاع
            // أيضاً: كان مربوطاً بحدث تغيّر صندوق الإعدادات وحده، فإقلاعٌ
            // يحمل cuda:true من جلسة سابقة على مجلد bin خالٍ لم ينزّل شيئاً
            // أبداً (سجل المالك 2026-11-24: «لم تُنزَّل أي من 16 ملفاتها بعد»
            // في كل جلسة فصل) فسقطت كل الجلسات إلى DirectML. الباب نقية
            // (`startup_install_needed`: طلب + كرت + ناقص) والخيط والأحداث
            // (cuda-install / cuda-install-done) هما أمر `install_cuda_runtime`
            // نفسه — فالواجهة تتابع كما هي.
            if cuda_runtime::startup_install_needed(
                loaded.cuda,
                cuda_runtime::nvidia_gpu_present(),
                cuda_runtime::is_available(),
            ) {
                tracing::info!(
                    target: "app",
                    "CUDA مطلوبة والمكتبات ناقصة في bin — التنزيل الذاتي يبدأ عند الإقلاع"
                );
                let install_handle = app.handle().clone();
                let _ = std::thread::Builder::new()
                    .name("cuda-install-startup".into())
                    .spawn(move || {
                        use tauri::Emitter;
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            crate::cuda_runtime::install(&|name, p| {
                                let _ = install_handle.emit(
                                    "cuda-install",
                                    serde_json::json!({ "file": name, "pct": p.clamp(0.0, 1.0) }),
                                );
                            })
                        }));
                        let res = match res {
                            Ok(r) => r,
                            Err(_) => Err("عطل داخلي غير متوقع أثناء التنزيل".to_string()),
                        };
                        let _ = install_handle.emit(
                            "cuda-install-done",
                            serde_json::json!({ "ok": res.is_ok(), "error": res.err().unwrap_or_default() }),
                        );
                    });
            }
            // م١: سقف فتحات الفصل قبل أن تبدأ أي مهمّة (خدمة المراقبة أو غيرها)،
            // وإلا عملت المهامّ الأولى بسقف الذاكرة الافتراضي لا بسقف المستخدم.
            slots::set_limit(loaded.max_concurrent_jobs);
            watch_service::init(app.handle().clone());
            watch_service::apply_settings(&loaded);
            // Sprint T2: the tray icon is the app's only always-visible handle
            // (it can run with no window at all) — created with the language
            // the settings already carry.
            tray::init(app.handle(), &loaded.lang);
            // Sprint T1: Telegram bot worker (off unless enabled + token set)
            telegram::init(app.handle().clone());
            telegram::apply_settings(&loaded);
            let auto_update_ytdlp = loaded.ytdlp_auto_update;
            let mut settings_dirty = false;
            #[cfg(target_os = "windows")]
            if !paths::is_portable() && !loaded.autostart_asked {
                if !autostart::is_enabled() {
                    match autostart::set_enabled(true) {
                        Ok(()) => tracing::info!(target: "app", "فُعّل التشغيل مع بدء تشغيل ويندوز تلقائياً (أول تشغيل للنسخة المثبّتة)"),
                        Err(e) => tracing::warn!(target: "app", "تعذر تفعيل التشغيل التلقائي مع ويندوز: {e}"),
                    }
                }
                loaded.autostart_asked = true;
                settings_dirty = true;
            }
            if !loaded.bridge_auto_asked {
                match bridge::register(app.handle(), "all") {
                    Ok(msg) => {
                        tracing::info!(target: "bridge", "تفعيل تكامل المتصفح تلقائياً: {msg}");
                        loaded.bridge_enabled = true;
                        loaded.bridge_auto_asked = true;
                        settings_dirty = true;
                    }
                    Err(e) => {
                        tracing::warn!(target: "bridge", "تعذر التفعيل التلقائي لتكامل المتصفح: {e}");
                        loaded.bridge_enabled = true;
                        settings_dirty = true;
                    }
                }
            }
            if settings_dirty {
                if let Err(e) = settings::save(&app_data, &loaded) {
                    tracing::warn!(target: "app", "تعذر حفظ الإعدادات بعد التهيئة الأولى: {e}");
                }
            }
            {
                let state = app.state::<AppState>();
                let mut cur = state
                    .settings
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *cur = loaded;
            }

            // Sprint E: browser-extension request pickup + self-healing
            // registration (rewrites the registry key if a cleaner removed it)
            bridge::ensure_registered();
            bridge::init(app.handle().clone(), shared_settings);

            // Launched by the browser bridge while no GUI was open: stay
            // hidden — the in-page mini panel in the browser is the UI.
            if std::env::var("HARAMLITE_HIDDEN").as_deref() == Ok("1") {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            // M5: background yt-dlp update check (24h cadence, never fatal).
            // `auto_update_ytdlp` was copied out of `loaded` above, before the
            // settings value is moved into AppState.
            std::thread::Builder::new()
                .name("ytdlp-update".into())
                .spawn(move || {
                    if !auto_update_ytdlp {
                        tracing::info!(
                            target: "ytdlp",
                            "فحص تحديث yt-dlp معطّل من الإعدادات — لا شبكة ولا نداء"
                        );
                        return;
                    }
                    let outcome = yt_dlp::ensure_updated(false, &|_| {});
                    if outcome.updated {
                        tracing::info!(target: "ytdlp", "{}", outcome.detail);
                    } else {
                        tracing::debug!(target: "ytdlp", "{}", outcome.detail);
                    }
                })
                .ok();

            // Background app update check (initial 15s delay, then every 24h).
            let upd_handle = app.handle().clone();
            let upd_data = app_data.clone();
            let upd_settings = app.state::<AppState>().settings.clone();
            let current_ver = app.package_info().version.to_string();
            std::thread::Builder::new()
                .name("bg-update-check".into())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(15));
                    loop {
                        let st = update_check::check(&current_ver, false);
                        if st.update_available {
                            if let Some(ver) = st.latest.clone() {
                                tray::set_update_available(&upd_handle, Some(&ver));
                                use tauri::Emitter;
                                let _ = upd_handle.emit("update-available", &st);
                                if update_check::should_notify_version(&upd_data, &ver) {
                                    let is_en = upd_settings
                                        .lock()
                                        .map(|s| s.lang == "en")
                                        .unwrap_or(false);
                                    let (title, body) = if is_en {
                                        (
                                            format!("HaramLite v{ver} is available"),
                                            "Click the tray icon or open the Updates tab to install."
                                                .to_string(),
                                        )
                                    } else {
                                        (
                                            format!("يتوفر تحديث جديد HaramLite ({ver})"),
                                            "انقر على أيقونة النظام أو افتح تبويب التحديثات للتثبيت."
                                                .to_string(),
                                        )
                                    };
                                    use tauri_plugin_notification::NotificationExt;
                                    let _ = upd_handle
                                        .notification()
                                        .builder()
                                        .title(&title)
                                        .body(&body)
                                        .show();
                                    update_check::mark_notified_version(&upd_data, &ver);
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_secs(24 * 60 * 60));
                    }
                })
                .ok();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ping,
            get_recent_logs,
            push_log,
            open_folder,
            open_file,
            cancel_process,
            active_jobs,
            cancel_job,
            cancel_all_jobs,
            cancel_bridge_job,
            cancel_watch_file,
            probe_media,
            path_exists,
            path_is_dir,
            extract_audio,
            remux_to_mp4,
            separate_file,
            download_media_cmd,
            playlist_count_cmd,
            download_playlist_item_cmd,
            update_ytdlp,
            ytdlp_local_version,
            is_portable,
            check_update,
            prepare_for_update,
            relaunch_app,
            notify_done,
            health_check_cmd,
            repair_component,
            get_settings,
            set_settings,
            register_native_host,
            unregister_native_host,
            bridge_status,
            autostart_status,
            set_autostart,
            telegram_status,
            telegram_pairing_code,
            telegram_stats,
            telegram_set_bot_identity,
            telegram_set_commands,
            telegram_managed_pair_start,
            telegram_managed_pair_poll,
            telegram_managed_pair_cancel,
            telegram_managed_rotate,
            player_open,
            player_status,
            player_advance,
            player_seek,
            player_close,
            player_prepare,
            cuda_status,
            install_cuda_runtime
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    // مالك 2026-11-24/١٤: panic التفكيك الحميد من tao (cannot move state from
    // Destroyed — رسالة متأخرة على حلقة مُتلفة أثناء إتلاف النوافذ عند
    // الخروج/القتل، قِيس مرتين في crash.log) لا يجعل الخروجَ تعطلاً: يُمسك
    // هنا ويُخرَج نظيفاً وعلامة الانهيار تُصافى (كما يفعل الخروج السليم) —
    // وبقية الpanics تُستأنف كسلوك اليوم، وسجل الانهيار كتبه الخطاف أصلاً
    // (الحميد استُثني فيه بمصنِّف النقية في logging.rs).
    let run_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                // graceful shutdown → next boot must NOT see the marker
                clear_crash_marker();
            }
        });
    }));
    match run_result {
        Ok(()) => {}
        Err(payload) => {
            let text = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                .unwrap_or("");
            if logging::is_benign_teardown_panic(text) {
                tracing::info!(
                    target: "app",
                    "خروج نظيف على panic تفكيك tao — علامة الانهيار تُصافى"
                );
                clear_crash_marker();
                return;
            }
            std::panic::resume_unwind(payload);
        }
    }
}

#[cfg(test)]
mod p2_tests {
    use super::*;

    /// مالك 2026-11-24/١٣ — صيغ مدخل الإزالة: مقتبس بوسائط (المثبّت يلحق
    /// `/_?=`) · بلا اقتباس بوسائط · بلا اقتباس وحده · سطر فارغ صامت ·
    /// مسار فارغ داخل اقتباس صامت · والميت وحده يُحكم.
    #[test]
    fn uninstall_entry_dead_measures_each_shape() {
        // الدلالة الصحيحة للوسيط: true = الملف موجود فعلاً (على هذه الآلة
        // المسارات الاصطناعية C:\Users\u وC:\gone غائبة فالمزيل ميت).
        let exe_exists = |p: &Path| p.is_file();
        // ميت: المثبّت غير موجود (أشهر صيغة — مسار مقتبس ثم وسائط).
        assert!(uninstall_entry_dead(
            r#""C:\Users\u\AppData\Local\HaramLite\uninstall.exe" /NS _?=C:\Users\u\AppData\Local\HaramLite""#,
            &exe_exists
        ));
        // ميت بلا اقتباس وبوسائط، وبلا اقتباس وبلا وسائط.
        assert!(uninstall_entry_dead(
            r"C:\gone\uninstall.exe /NS",
            &exe_exists
        ));
        assert!(uninstall_entry_dead(r"C:\gone\uninstall.exe", &exe_exists));
        // صامت: سطر فارغ أو مسار فارغ داخل اقتباس — لا حكم بلا معرفة.
        assert!(!uninstall_entry_dead("", &exe_exists));
        assert!(!uninstall_entry_dead(r#""""#, &exe_exists));
        // حيّ: الملف موجود فعلاً على القرص ⇒ ليس ميتاً.
        let dir = std::env::temp_dir().join(format!("hl_uninst_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let alive = dir.join("exists.exe");
        std::fs::write(&alive, b"exe").unwrap();
        assert!(!uninstall_entry_dead(
            &format!(r#""{}" /NS"#, alive.display()),
            &exe_exists
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl_p2_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn tracked_download_taken_exactly_once() {
        let set: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
        let dir = tmpdir("once");
        let f = dir.join("video.mp4");
        std::fs::write(&f, b"x").unwrap();
        assert!(
            !take_tracked_download(&set, &f),
            "untracked must never match"
        );
        remember_downloaded(&set, &f);
        assert!(take_tracked_download(&set, &f), "first take hits");
        assert!(
            !take_tracked_download(&set, &f),
            "second take misses (one-shot)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracked_source_uses_bridge_rule_literally() {
        let set: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
        let dir = tmpdir("rule");
        let src = dir.join("dl.mp4");
        let out = dir.join("dl_(Clean)_haramlite.mp4");
        std::fs::write(&src, b"x").unwrap();
        std::fs::write(&out, b"y").unwrap();
        remember_downloaded(&set, &src);
        // success path: tracked + same folder + live output -> delete allowed
        assert!(take_tracked_download(&set, &src));
        assert!(bridge::should_remove_bridge_source(
            &src,
            &dir,
            std::slice::from_ref(&out)
        ));
        // output IS the source -> forbidden even if tracked
        remember_downloaded(&set, &src);
        assert!(take_tracked_download(&set, &src));
        assert!(!bridge::should_remove_bridge_source(
            &src,
            &dir,
            std::slice::from_ref(&src)
        ));
        // user file (never tracked) -> take fails first, nothing proceeds
        let user = dir.join("mine.mp4");
        std::fs::write(&user, b"z").unwrap();
        assert!(!take_tracked_download(&set, &user));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Negative test for ٤.ب.١: a write that fails must leave memory exactly
    /// as it was (before the fix, memory was published first, so a failed
    /// write silently desynced the running app from the file on disk).
    #[test]
    fn a_failed_settings_write_never_reaches_memory() {
        let mem = Mutex::new(settings::Settings::default());
        assert_eq!(
            mem.lock().unwrap().lang,
            "ar",
            "fixture starts on the default"
        );

        let next = settings::Settings {
            lang: "en".into(),
            ..Default::default()
        };

        let failed = persist_then_publish(&mem, &next, |_| Err("disk full".into()));
        assert!(
            failed.is_err(),
            "the write error must surface, not be swallowed"
        );
        assert_eq!(
            mem.lock().unwrap().lang,
            "ar",
            "memory must still hold the old value after a failed write"
        );

        // and the happy path still publishes (the guard must not block writes)
        let ok = persist_then_publish(&mem, &next, |_| Ok(()));
        assert!(ok.is_ok());
        assert_eq!(mem.lock().unwrap().lang, "en");
    }

    /// Negative test for ٤.ب.٦: the player scratch dir must be gone when the
    /// decode returns early. It used to be removed by a single call at the END
    /// of the worker, so the two `?` before it (normalize, read) leaked
    /// `%TEMP%\hl_player_<pid>` on every failure.
    #[test]
    fn the_player_scratch_dir_survives_no_failure() {
        let work = std::env::temp_dir().join(format!("hl_player_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        // Whatever a failed decode had already written inside it.
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("_haramlite_normalized_x.wav"), b"partial").unwrap();

        let missing = work.join("does_not_exist.mp4");
        let failed = read_normalized_mix(&missing);
        assert!(failed.is_err(), "an undecodable input must fail the decode");
        assert!(
            !work.exists(),
            "the scratch dir must be removed on the early return"
        );
    }

    /// Audit 2026-09-15 (٨): حارس اللغم الذي كان يمنع `cargo test` من العمل
    /// أصلاً. استدعاء `watch_service::apply_settings` يجعل `run_watch` →
    /// الـpipeline → `rfd` (‏`comctl32!TaskDialogIndirect`) قابلاً للوصول من
    /// ثنائي الاختبار، فيُصدَّر `comctl32.dll` في جدول الاستيراد. وبلا مانيفست
    /// يطلب comctl32 **v6** في الثنائي نفسه، تُحمَّل النسخة v5 الافتراضية ولا
    /// تجد `TaskDialogIndirect` ⇒ **الثنائي لا يُقلع إطلاقاً**
    /// (‏`STATUS_ENTRYPOINT_NOT_FOUND / 0xc0000139`) ويسقط `cargo test` كله.
    ///
    /// أي أن هذا الاختبار يفشل **بالتحميل** لا بالتنفيذ حين يغيب المانيفست:
    /// المانيفست يأتي من مكتبة الموارد التي يجهّزها `build.rs`، ويربطها هذا
    /// الملف عبر `#[cfg(test)] #[link(name = "resource", …)]` أعلاه — وهو ما
    /// صُوِّر فعلاً: بلا ذلك يخرج الثنائي بـ 0xc0000139 قبل أي اختبار.
    ///
    /// الإعدادات الافتراضية تُبقي المراقبة معطّلة (`watch_enabled=false`)
    /// فيعود الاستدعاء بعد مسار الإيقاف وحده — بلا خيط، وبلا قراءة/كتابة
    /// ملفات، وبلا أي أثر جانبي على بقية الاختبارات.
    #[test]
    fn watch_settings_apply_keeps_the_test_binary_loadable() {
        let s = settings::Settings::default();
        assert!(
            !s.watch_enabled,
            "fixture: الإعداد الافتراضي يجب أن يُبقي المراقبة معطّلة"
        );
        // النداء الذي يحمل العطل: بدونه لا يُسحب rfd إلى ثنائي الاختبار.
        watch_service::apply_settings(&s);
        // والنداء الثاني بنفس البصمة يغطي مسار «لا شيء تغيّر» أيضاً.
        watch_service::apply_settings(&s);
    }
}

/// تكملة و-٤ (0.2.6): «نسخة أقدم تتجاهل الطلب» تُقال، ولا تُسكَت.
///
/// كل قياس هنا على **مقبس حقيقي** بمنفذ عابر، ويمرّ عبر دالتي الإنتاج نفسيهما:
/// `probe_answer` (جانب المستمع) و`ask_running_instance` (جانب السائل).
#[cfg(test)]
mod single_instance_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// سلوك الطرف الذي يحجز المنفذ.
    #[derive(Clone, Copy)]
    enum Peer {
        /// نسخة من هذه العائلة: تُصادق بالبروتوكول نفسه وتُقرّ.
        Current,
        /// نسخة برمز جلسة آخر (أو غريبة): تردّ رفضاً صريحاً.
        ForeignNonce,
        /// نسخة أقدم لا تعرف البروتوكول: تقرأ الطلب ولا تردّ أبداً.
        Mute,
        /// نسخة تُغلق الاتصال بلا جواب.
        HangsUp,
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl_si_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// طرفٌ على منفذ عابر (لا 48765: اختبارٌ لا يُنازع نسخة تعمل عند المطوّر).
    fn spawn_peer(peer: Peer, nonce: &[u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let nonce = nonce.to_vec();
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; ipc_guard::WIRE_MAGIC.len() + ipc_guard::NONCE_BYTES];
            let n = s.read(&mut buf).unwrap_or(0);
            match peer {
                Peer::Current => {
                    let _ = s.write_all(&[probe_answer(&nonce, &buf[..n])]);
                }
                Peer::ForeignNonce => {
                    // رمز آخر يعرفه من يحجز المنفذ ⇒ طلبنا لا يُصادَق.
                    let other = ipc_guard::new_nonce().unwrap();
                    let _ = s.write_all(&[probe_answer(&other, &buf[..n])]);
                }
                Peer::Mute => {
                    // الاتصال يبقى مفتوحاً بلا بايت واحد حتى تنتهي مهلة السائل.
                    std::thread::sleep(std::time::Duration::from_millis(900));
                }
                Peer::HangsUp => drop(s),
            }
        });
        port
    }

    /// الاختبار السلبي المباشر: جدول القرار الذي كان العطل يسكنه.
    ///
    /// لو عاد أحدهم إلى «اقرأ الجواب ثم اخرج صامتاً على كل حال» (سلوك ما قبل
    /// الإصلاح)، سقط هذا عند السطر الثاني.
    #[test]
    fn an_unanswered_probe_is_never_treated_as_a_shown_window() {
        assert_eq!(boot_decision(Answer::Acknowledged), Boot::Silent);
        assert_eq!(
            boot_decision(Answer::Unanswered),
            Boot::Warn,
            "نسخة لم تُقرّ ليست نسخة أظهرت نافذتها — الصمت هنا هو العطل"
        );
        assert_eq!(
            boot_decision(Answer::NoNonce),
            Boot::Warn,
            "نسخة أقدم بلا ملف رمز ليست إظهاراً"
        );
    }

    /// الحالة الوحيدة التي يجوز فيها الخروج صامتاً: إقرار حقيقي على السلك.
    #[test]
    fn a_current_instance_acknowledges_over_the_real_wire() {
        let dir = tmpdir("current");
        let nonce = ipc_guard::new_nonce().unwrap();
        ipc_guard::save_nonce(&dir, &nonce).unwrap();
        let port = spawn_peer(Peer::Current, &nonce);
        assert_eq!(
            ask_running_instance(port, &dir),
            Answer::Acknowledged,
            "النسخة المصادَقة تُقرّ — نافذتها ستظهر"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// حالة الترقية نفسها: نسخة أقدم تقرأ ولا تفهم فلا تردّ.
    #[test]
    fn an_older_instance_that_ignores_the_request_is_not_acknowledged() {
        let dir = tmpdir("mute");
        let nonce = ipc_guard::new_nonce().unwrap();
        ipc_guard::save_nonce(&dir, &nonce).unwrap();
        let port = spawn_peer(Peer::Mute, &nonce);
        let answer = ask_running_instance(port, &dir);
        assert_eq!(answer, Answer::Unanswered, "الصمت ليس إقراراً");
        assert_eq!(
            boot_decision(answer),
            Boot::Warn,
            "وعلى المستخدم أن يقرأ السبب"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// رفض صريح (رمز جلسة آخر) ليس إقراراً كذلك.
    #[test]
    fn a_foreign_nonce_is_not_acknowledged() {
        let dir = tmpdir("foreign");
        let nonce = ipc_guard::new_nonce().unwrap();
        ipc_guard::save_nonce(&dir, &nonce).unwrap();
        let port = spawn_peer(Peer::ForeignNonce, &nonce);
        let answer = ask_running_instance(port, &dir);
        assert_eq!(answer, Answer::Unanswered, "بايت الرفض ليس إقراراً");
        assert_eq!(boot_decision(answer), Boot::Warn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// وإغلاق بلا بايت (صفر بايتات) ليس إقراراً.
    #[test]
    fn a_peer_that_hangs_up_is_not_acknowledged() {
        let dir = tmpdir("hangup");
        let nonce = ipc_guard::new_nonce().unwrap();
        ipc_guard::save_nonce(&dir, &nonce).unwrap();
        let port = spawn_peer(Peer::HangsUp, &nonce);
        let answer = ask_running_instance(port, &dir);
        assert_eq!(answer, Answer::Unanswered, "قراءة صفر بايتات ليست إقراراً");
        assert_eq!(boot_decision(answer), Boot::Warn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// بلا ملف رمز لا اتصال أصلاً — والاختبار **يقيس** عدم الاتصال لا يستنتجه:
    /// مستمع حيّ على المنفذ، وبعد النداء يجب ألا يكون قد استقبل شيئاً.
    #[test]
    fn without_a_nonce_file_nothing_is_even_asked() {
        let dir = tmpdir("nononce");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(ask_running_instance(port, &dir), Answer::NoNonce);
        listener.set_nonblocking(true).unwrap();
        assert!(
            matches!(
                listener.accept(),
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
            ),
            "بلا رمز لا يُفتح اتصال — الطرف الآخر لم يرَ طلباً"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// عقد السلك: الإقرار للمصادَق وحده، والبايَت القديم (`0x01`) لا يُقرّ.
    #[test]
    fn only_the_authentic_wire_request_earns_the_accept_byte() {
        let nonce = ipc_guard::new_nonce().unwrap();
        assert_eq!(
            probe_answer(&nonce, &ipc_guard::request_bytes(&nonce)),
            ipc_guard::ACCEPT_BYTE
        );
        assert_eq!(
            probe_answer(&nonce, &[ipc_guard::ACCEPT_BYTE]),
            ipc_guard::REJECT_BYTE,
            "البايت الواحد القديم لم يبقَ إقراراً"
        );
        assert_eq!(
            probe_answer(&nonce, &[]),
            ipc_guard::REJECT_BYTE,
            "نبضة فارغة"
        );
        let mut wrong = nonce;
        wrong[0] ^= 0xFF;
        assert_eq!(
            probe_answer(&nonce, &ipc_guard::request_bytes(&wrong)),
            ipc_guard::REJECT_BYTE,
            "رمز ببايت مبدَّل"
        );
    }
}

/// v0.2.7 (البند ١) — حارس انحدار على **بناء الأمر** وحده، بلا أي إطلاق.
///
/// لا يُشغَّل `start` ولا أي مُشغّل هنا: الاختبار يقيس الخطة النقية
/// (`default_open_plan`) التي يُنفّذها `launch_default_open`. وهذا مقصود —
/// اختبار يُطلق المُشغّل يفتح نافذة على جهاز المستخدم.
#[cfg(test)]
mod open_file_tests {
    use super::*;

    /// المسارات التي كانت تُنتج **أمراً ثانياً** تحت `cmd /c start`: `&` و`|`
    /// و`^` تفصل الأوامر في `cmd`، و`%` توسّع متغيّرات، والمسافة تجعل Rust
    /// يقتبس الوسيط (فتنجو الطريق القديم) — والقائمة تغطي الحالتين.
    const HOSTILE: [&str; 8] = [
        r"C:\out\a&calc.mp3",
        r"C:\out\a|whoami.mp3",
        r"C:\out\a^&b.mp3",
        r"C:\out\%TEMP%\x.mp3",
        r"C:\out\a b.mp3",
        r"C:\out\a,b.mp3",
        r#"C:\out\a"b.mp3"#,
        r"C:\out\a&b&c.mp3",
    ];

    /// الحارس: لا مفسّر أوامر، والمسار **وسيط واحد** يصل حرفياً.
    ///
    /// يسقط هذا الاختبار إذا عاد `cmd` (أو أي صدفة) إلى مسار الفتح، أو إن
    /// صار المسار يُفكَّك/يُقتبس/يُدمج في وسائط.
    #[test]
    fn the_open_handoff_never_goes_through_a_command_interpreter() {
        for raw in HOSTILE {
            let (program, args) = default_open_plan(Path::new(raw));
            let p = program.to_ascii_lowercase();
            assert!(
                !matches!(
                    p.as_str(),
                    "cmd"
                        | "cmd.exe"
                        | "powershell"
                        | "powershell.exe"
                        | "pwsh"
                        | "pwsh.exe"
                        | "sh"
                        | "bash"
                ),
                "مُشغّل الفتح صار مفسّر أوامر: {program}"
            );
            assert_eq!(
                args.len(),
                1,
                "المسار يجب أن يكون وسيطاً واحداً لا أكثر: {args:?}"
            );
            assert_eq!(
                args[0],
                std::ffi::OsString::from(raw),
                "المسار يجب أن يصل حرفياً بلا اقتباس ولا تفكيك"
            );
            assert!(
                !args.iter().any(|a| a == "/c" || a == "/k" || a == "start"),
                "بقايا صيغة الصدفة في الوسائط: {args:?}"
            );
        }
    }

    /// ويندوز: المُشغّل هو مُشغّل ملفات النظام (كما في `open_in_explorer`)،
    /// والمسار بشكل خيار (`/select,…`) يُحصَّن بـ`.\` فلا يُقرأ خياراً.
    #[cfg(target_os = "windows")]
    #[test]
    fn the_open_handoff_is_the_os_file_manager() {
        let (program, args) = default_open_plan(Path::new(r"C:\out\song.mp3"));
        assert_eq!(program, "explorer", "ويندوز: مُشغّل النظام لا وسيط");
        assert_eq!(
            args,
            vec![std::ffi::OsString::from(r"C:\out\song.mp3")],
            "وسيطة واحدة، المسار كما هو"
        );
        assert!(is_explorer_option(Path::new(r"/select,C:\x.mp3")));
        assert!(!is_explorer_option(Path::new(r"C:\out\song.mp3")));
        let (_, guarded) = default_open_plan(Path::new(r"/select,C:\out\song.mp3"));
        assert_eq!(
            guarded[0],
            std::ffi::OsString::from(r".\/select,C:\out\song.mp3"),
            "مسار بشكل خيار لا يُمرَّر كخيار"
        );
    }

    /// الوجه الآخر: `open_file` يرفض ما لا وجود له **قبل** أي إطلاق، فلا خطة
    /// تُنفَّذ على مسار مفقود.
    #[test]
    fn open_file_refuses_a_missing_path_before_any_launch() {
        let missing = std::env::temp_dir().join("hl_open_never_exists_0_2_7.mp3");
        let _ = std::fs::remove_file(&missing);
        assert_eq!(
            open_file(missing.to_string_lossy().to_string()),
            Err("الملف غير موجود".to_string())
        );
    }

    /// `std::path::absolute` لا يمسّ القرص ولا يضيف بادئة `\\?\` (وهي تفصيل
    /// Win32 لا ينبغي أن يراه `explorer`) — يُقاس على مسار حقيقي.
    #[cfg(target_os = "windows")]
    #[test]
    fn the_handed_path_stays_plain_and_absolute() {
        let f = std::env::temp_dir().join("hl_open_plain_0_2_7.mp3");
        std::fs::write(&f, b"x").unwrap();
        let abs = std::path::absolute(&f).unwrap();
        assert!(abs.is_absolute());
        assert!(
            !abs.to_string_lossy().starts_with(r"\\?\"),
            "بلا بادئة verbatim: {}",
            abs.display()
        );
        let (program, args) = default_open_plan(&abs);
        assert_eq!(program, "explorer");
        assert_eq!(args[0], abs.as_os_str().to_os_string());
        let _ = std::fs::remove_file(&f);
    }

    /// ن-٣ — عقد `cuda_status`: **«غير معروف» ليست «CPU»**.
    ///
    /// **مُفسَد**: لو عاد الغياب صفراً (`""`/`0`) أو بديلاً (`"CPU"`) — وهو ما
    /// تفعله الواجهات عادةً «لتجنّب الفراغ» — لسقط هذا الاختبار. والمقيس أن
    /// الغياب `null` صريح مع راية `provider_known=false`، وأن الحقلين القديمين
    /// (`nvidia` · `cuda`) باقيان بحروفهما فلا ينكسر قارئ قديم.
    #[test]
    fn cuda_status_payload_reports_unknown_without_claiming_cpu() {
        let unknown = cuda_status_payload(false, false, None);
        assert_eq!(unknown["provider"], serde_json::Value::Null);
        assert_eq!(unknown["provider_known"], serde_json::json!(false));
        assert_eq!(unknown["nvidia"], serde_json::json!(false));
        assert_eq!(unknown["cuda"], serde_json::json!(false));
        assert!(
            !unknown.to_string().contains("CPU"),
            "غياب المعرفة لا يُترجَم إلى CPU: {unknown}"
        );

        // معروف: الاسم يُنقل كما كُتب، والراية صادقة عليه.
        for name in ["CUDA", "DirectML", "CPU"] {
            let known = cuda_status_payload(true, true, Some(name.to_string()));
            assert_eq!(known["provider"], serde_json::json!(name));
            assert_eq!(known["provider_known"], serde_json::json!(true));
        }
    }

    /// ن-٣ — القياس الحيّ: الأمر نفسه عبر **طبقة IPC** في تطبيق مصنوع
    /// (`mock_runtime`)، لا نداء دالة مباشر. المقيس: الردّ JSON يحمل المفاتيح
    /// الأربعة، و`provider_known` توافق `provider` بالضبط (لا راية تكذب على
    /// الحقل)، وغياب المعرفة لا يظهر بصيغة «CPU».
    ///
    /// **ما لا يقيسه**: لا واجهة ولا نافذة حقيقية ولا WebView2 — الردّ يمرّ في
    /// مسار أوامر tauri نفسه، ثم ترسمه `providerSurface.test.ts` في jsdom.
    #[test]
    fn cuda_status_command_answers_over_ipc_with_an_honest_provider_field() {
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![cuda_status])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("mock app");
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock webview");
        let res = tauri::test::get_ipc_response(
            &webview,
            tauri::webview::InvokeRequest {
                cmd: "cuda_status".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "http://tauri.localhost".parse().unwrap(),
                body: tauri::ipc::InvokeBody::default(),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .expect("cuda_status must answer over IPC");
        let v = res
            .deserialize::<serde_json::Value>()
            .expect("JSON payload");
        // **يُطبع حرفياً** ليكون دليلاً حيّاً يُقتبس (`--nocapture`): ردّ الأمر نفسه
        // عبر طبقة IPC — أي أن المقيس مخرَج التطبيق لا نداء دالة.
        eprintln!("cuda_status (IPC) = {v}");
        for key in ["nvidia", "cuda", "provider", "provider_known"] {
            assert!(v.get(key).is_some(), "المفتاح {key} في الردّ: {v}");
        }
        let provider = v["provider"].as_str().map(|s| s.to_string());
        assert_eq!(
            v["provider_known"],
            serde_json::json!(provider.is_some()),
            "الراية توافق الحقل على هذه الجهاز: {v}"
        );
        if provider.is_none() {
            assert!(!v.to_string().contains("CPU"), "لا ادّعاء CPU بلا قياس: {v}");
        }
    }

    /// **حارس «نافذة واحدة في العملية» — قياسٌ لا قراءة** (المطلوب ٥-ج في تكليف
    /// إزالة النافذة المستقلة).
    ///
    /// **والعطب الذي وُلد منه (مقيس ميدانياً)**: نافذة الإعدادات المستقلة صارت هي
    /// **نافذة العملية الرئيسية** (`MainWindowTitle = "HaramLite — الإعدادات"`)،
    /// وبيضاء، و**بقيت عالقة بعد إغلاق المالك للتطبيق** حتى أُنهيت عملياته يدوياً
    /// (`HaramLite = 0`). فالمسار الثاني أضاف صنف عطب كاملاً (إقلاع ثانٍ · هوية
    /// نافذة · عمرٌ لا يتبع عمر التطبيق) مقابل مكسب صفر — والإعدادات صارت **شاشة
    /// داخل النافذة** (`src/settingsScreen.ts`).
    ///
    /// **وما يقيسه**: تطبيق مصنوع يُبنى بنافذة واحدة فقط ⇒ **عدد النوافذ == 1**،
    /// ولا وجود للابل `settings`. ومُفسَده: إعادة أي `WebviewWindowBuilder` بلابل
    /// ثانٍ ⇒ يصير العدّ 2 ⇒ يسقط.
    #[test]
    fn the_process_has_exactly_one_window_and_no_settings_label() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("mock app");
        tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock main webview");
        let windows = app.webview_windows();
        assert_eq!(
            windows.len(),
            1,
            "نافذة واحدة فقط في العملية (لا مسار ثانٍ): {windows:?}"
        );
        assert!(
            windows.contains_key("main"),
            "والنافذة هي الرئيسية: {windows:?}"
        );
        assert!(
            app.get_webview_window("settings").is_none(),
            "لا نافذة بلابل `settings` — أُزيل المسار الثاني"
        );
        eprintln!("نوافذ العملية: {} (main وحدها)", windows.len());
    }

    /// **قرار الإغلاق مقيس** (قرار المالك): **الإخفاء — ولا إغلاق فعلي إطلاقاً**.
    ///
    /// **مُفسَده**: إضافة فرع «إغلاق فعلي» ⇒ يسقط هذا الاختبار.
    #[test]
    fn the_close_action_hides_the_window_and_never_closes_for_real() {
        assert_eq!(
            close_action("main"),
            CloseAction::Hide,
            "النافذة تُخفى عند X (لا تُغلق فعلاً ولا تُدمَّر) — فالحالة الداخلية تبقى"
        );
    }

    /// **القدرة على نافذة واحدة** — لا لابل `settings` فيها (المسار الثاني أُزيل)،
    /// والصلاحيات السبع بلا زيادة.
    ///
    /// **قارئٌ للقدرة نفسها** (`capabilities/default.json`) لا نسخة منها.
    ///
    /// **مُفسَده**: إعادة `"settings"` إلى مصفوفة `windows` ⇒ يسقط هذا الاختبار
    /// (وهو مُفسَد المطلوب ٥-د: «أعِد المسار الثاني ⇒ يسقط»).
    #[test]
    fn the_capability_covers_one_window_only_with_no_new_permission() {
        let raw = include_str!("../capabilities/default.json");
        let v: serde_json::Value = serde_json::from_str(raw).expect("قدرة مقروءة");
        let windows: Vec<&str> = v["windows"]
            .as_array()
            .expect("مصفوفة نوافذ")
            .iter()
            .filter_map(|w| w.as_str())
            .collect();
        assert_eq!(
            windows,
            vec!["main"],
            "نافذة واحدة في القدرة — لا مسار ثانٍ: {windows:?}"
        );
        let perms: Vec<&str> = v["permissions"]
            .as_array()
            .expect("مصفوفة صلاحيات")
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        assert_eq!(
            perms,
            vec![
                "core:default",
                "opener:default",
                "opener:allow-open-path",
                "opener:allow-open-url",
                "dialog:default",
                "notification:default",
                "updater:default"
            ],
            "توسيع صلاحيات بلا سبب مقيس: {perms:?}"
        );
        assert!(
            !perms.iter().any(|p| p.contains("webview:allow-create")),
            "لا صلاحية إنشاء نوافذ: {perms:?}"
        );
    }

    #[test]
    fn managed_state_clears_on_manual_token_change_and_rotate_secret_is_redacted() {
        let current = settings::Settings {
            telegram_managed: true,
            telegram_managed_bot_id: "88001".into(),
            telegram_token: "555:MANAGED".into(),
            telegram_rotate_token: "rot_secret_value".into(),
            ..Default::default()
        };

        let ipc_val = redact_settings_value(serde_json::to_value(&current).unwrap());
        assert!(ipc_val["telegram_rotate_token"].is_null());

        // Unrelated setting save preserves managed credentials
        let mut kept = current.clone();
        clear_managed_if_manual_token_changed(&current, &mut kept, false);
        assert!(kept.telegram_managed);
        assert_eq!(kept.telegram_managed_bot_id, "88001");
        assert_eq!(kept.telegram_rotate_token, "rot_secret_value");

        // Manual @BotFather token change clears all managed credentials
        let mut manual = current.clone();
        manual.telegram_token = "999:MANUAL_BOTFATHER".into();
        clear_managed_if_manual_token_changed(&current, &mut manual, true);
        assert!(!manual.telegram_managed);
        assert!(manual.telegram_managed_bot_id.is_empty());
        assert!(manual.telegram_rotate_token.is_empty());

        // Clearing token to empty string also clears all managed credentials
        let mut cleared = current.clone();
        cleared.telegram_token.clear();
        clear_managed_if_manual_token_changed(&current, &mut cleared, true);
        assert!(!cleared.telegram_managed);
        assert!(cleared.telegram_managed_bot_id.is_empty());
        assert!(cleared.telegram_rotate_token.is_empty());
    }
}
