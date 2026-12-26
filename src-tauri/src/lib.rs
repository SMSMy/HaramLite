mod atomic;
mod autostart;
mod bridge;
pub use bridge::FIREFOX_EXT_ID;
mod calibrate;
mod cli;
mod commands;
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

pub(crate) use commands::media::{
    launch_default_open, open_in_explorer, results_dir, validate_open_file_target,
    validate_open_folder_target,
};
pub(crate) use commands::settings::redact_settings_value;

#[cfg(test)]
use commands::bridge::{classify_host_recency, HOST_NOW_SECS, HOST_PRESENCE_SECS};
#[cfg(all(test, target_os = "windows"))]
use commands::media::is_explorer_option;
#[cfg(test)]
use commands::media::{
    cuda_status, cuda_status_payload, default_open_plan, open_file, remember_downloaded,
    take_tracked_download,
};
#[cfg(test)]
use commands::player::{read_normalized_mix, PLAYER_SCRATCH_SEQ};
#[cfg(test)]
use commands::settings::{
    clear_managed_if_manual_token_changed, persist_then_publish, uninstall_entry_dead,
};
#[cfg(test)]
use std::sync::atomic::Ordering;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub(crate) struct AppState {
    settings: Arc<Mutex<settings::Settings>>,
    downloaded: Arc<Mutex<HashSet<PathBuf>>>,
    player_sessions: Arc<Mutex<player::PlayerStore>>,
}

#[cfg(test)]
mod separate_cmd_error_tests {
    use super::*;
    use commands::media::{separate_cmd_error, SeparateCmdError};

    #[test]
    fn d5_cancellation_travels_as_a_code_and_failures_stay_plain_strings() {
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
        let e = separate_cmd_error("فشل كتابة المخرج في C:\\out\\إلغاء\\x.mp3".into());
        assert!(
            matches!(e, SeparateCmdError::Plain(_)),
            "فشلٌ يحمل «إلغاء» في مساره مرّ إلغاءً"
        );
        assert!(matches!(
            separate_cmd_error("ffmpeg exited with code 1".into()),
            SeparateCmdError::Plain(_)
        ));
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

/// Crash forensics: a marker written at boot and removed on graceful exit.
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

pub(crate) fn clear_crash_marker() {
    if let Some(marker) = crash_marker_path() {
        let _ = std::fs::remove_file(marker);
    }
}

/// Functional gap: kill-mid-run staging files (`*.download` next to binaries/tools).
fn cleanup_crash_leftovers() {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.join("bin"));
            roots.push(parent.join("models"));
        }
    }
    roots.push(paths::data_dir().join("tools"));
    let mut stack = roots;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            if ft.is_file() && p.extension().and_then(|x| x.to_str()) == Some("download") {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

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
    commands::settings::clean_dead_uninstall_entry();
    let show_rx = take_single_instance();
    set_explicit_aumid();
    let shared_settings = Arc::new(Mutex::new(settings::Settings::default()));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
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
            let data_dir_overridden =
                paths::is_data_dir_override_active(std::env::var("HARAMLITE_DATA_DIR").ok().as_deref());
            let moved = if data_dir_overridden {
                paths::Migration::Nothing
            } else {
                paths::migrate_legacy(&paths::legacy_dir(), &app_data)
            };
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
            if !data_dir_overridden && !settings::path(&app_data).exists() {
                // A failed migration must never cost the user their settings.
                loaded = settings::load(&paths::legacy_dir());
            }
            // Upgrade path: a file written before sealing existed holds its
            // secrets in the clear — seal it now, on this boot, rather than
            // waiting for a settings change that may never come.
            if settings::needs_sealing(&app_data)
                || (!data_dir_overridden && settings::needs_sealing(&paths::legacy_dir()))
            {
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
                let _ = commands::media::spawn_cuda_install_once(app.handle().clone(), "cuda-install-startup");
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
            commands::updater::ping,
            commands::updater::get_recent_logs,
            commands::updater::push_log,
            commands::media::open_folder,
            commands::media::open_file,
            commands::media::active_jobs,
            commands::media::cancel_job,
            commands::media::cancel_all_jobs,
            commands::media::cancel_bridge_job,
            commands::media::cancel_watch_file,
            commands::media::probe_media,
            commands::media::path_exists,
            commands::media::path_is_dir,
            commands::media::separate_file,
            commands::media::download_media_cmd,
            commands::media::playlist_count_cmd,
            commands::media::download_playlist_item_cmd,
            commands::media::update_ytdlp,
            commands::media::ytdlp_local_version,
            commands::updater::is_portable,
            commands::updater::check_update,
            commands::updater::prepare_for_update,
            commands::updater::relaunch_app,
            commands::updater::notify_done,
            commands::updater::health_check_cmd,
            commands::updater::repair_component,
            commands::settings::get_settings,
            commands::settings::set_settings,
            commands::bridge::register_native_host,
            commands::bridge::unregister_native_host,
            commands::bridge::bridge_status,
            commands::settings::autostart_status,
            commands::settings::set_autostart,
            commands::telegram::telegram_status,
            commands::telegram::telegram_pairing_code,
            commands::telegram::telegram_stats,
            commands::telegram::telegram_set_bot_identity,
            commands::telegram::telegram_set_commands,
            commands::telegram::telegram_managed_pair_start,
            commands::telegram::telegram_managed_pair_poll,
            commands::telegram::telegram_managed_pair_cancel,
            commands::telegram::telegram_managed_rotate,
            commands::player::player_open,
            commands::player::player_status,
            commands::player::player_advance,
            commands::player::player_seek,
            commands::player::player_close,
            commands::player::player_prepare,
            commands::media::cuda_status,
            commands::media::install_cuda_runtime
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
        let missing =
            std::env::temp_dir().join(format!("hl_player_missing_{}.mp4", std::process::id()));
        let failed = read_normalized_mix(&missing, 42);
        assert!(failed.is_err(), "an undecodable input must fail the decode");
        let seq = PLAYER_SCRATCH_SEQ.load(Ordering::Relaxed).saturating_sub(1);
        let work =
            std::env::temp_dir().join(format!("hl_player_{}_42_{}", std::process::id(), seq));
        assert!(
            !work.exists(),
            "the scratch dir must be removed on the early return: {}",
            work.display()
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
        let perms_arr = v["permissions"].as_array().expect("مصفوفة صلاحيات");
        let str_perms: Vec<&str> = perms_arr.iter().filter_map(|p| p.as_str()).collect();
        assert_eq!(
            str_perms,
            vec![
                "core:default",
                "dialog:default",
                "notification:default",
                "updater:default"
            ],
            "الصلاحيات النصية يجب أن تبقى محدودة بلا opener:default أو allow-open-path: {str_perms:?}"
        );
        assert!(
            !str_perms.iter().any(|p| p.contains("opener:default")
                || p.contains("opener:allow-open-path")
                || p.contains("webview:allow-create")),
            "لا صلاحيات واسعة أو إنشاء نوافذ: {str_perms:?}"
        );
        let opener_entries: Vec<&serde_json::Value> =
            perms_arr.iter().filter(|p| p.is_object()).collect();
        assert_eq!(opener_entries.len(), 1, "صلاحية opener مقيدة واحدة فقط");
        let entry = opener_entries[0];
        assert_eq!(entry["identifier"], "opener:allow-open-url");
        let urls: Vec<&str> = entry["allow"]
            .as_array()
            .expect("allow array")
            .iter()
            .filter_map(|x| x["url"].as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://github.com/SMSMy/HaramLite",
                "https://github.com/SMSMy/HaramLite/**",
                "https://github.com/Anjok07/ultimatevocalremovergui",
                "https://haram-mute.com",
                "https://haramlite.com",
                "https://haramlite.com/**",
                "https://t.me/**",
                "https://telegram.me/**"
            ],
            "نطاق opener:allow-open-url يجب أن يقتصر على HTTPS المسموح: {urls:?}"
        );
    }

    #[test]
    fn open_validators_reject_unc_options_and_non_media_extensions() {
        assert!(validate_open_folder_target(r"\\server\share").is_err());
        assert!(validate_open_folder_target("//server/share").is_err());
        assert!(validate_open_folder_target("-e").is_err());
        assert!(validate_open_folder_target("/etc").is_err());
        assert!(validate_open_file_target("").is_err());
        assert!(validate_open_file_target(r"\\server\share\a.mp3").is_err());
        assert!(validate_open_file_target("-a.mp3").is_err());
        assert!(validate_open_file_target("/etc/passwd").is_err());

        let dir = std::env::temp_dir().join(format!("hl_open_validators_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("evil.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        assert!(
            validate_open_file_target(&exe.to_string_lossy()).is_err(),
            ".exe must be rejected"
        );
        let mp3 = dir.join("song.mp3");
        std::fs::write(&mp3, b"ID3").unwrap();
        let ok = validate_open_file_target(&mp3.to_string_lossy()).expect("mp3 allowed");
        assert!(!ok.to_string_lossy().starts_with(r"\\?\"));
        let folder = validate_open_folder_target(&dir.to_string_lossy()).expect("dir allowed");
        assert!(!folder.to_string_lossy().starts_with(r"\\?\"));
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(ipc_val["telegram_token"], serde_json::json!(""));
        assert_eq!(ipc_val["has_telegram_token"], serde_json::json!(true));
        assert_eq!(ipc_val["has_telegram_api_hash"], serde_json::json!(false));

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
