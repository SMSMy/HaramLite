//! Sprint E2 — Native Messaging bridge between the browser extension and
//! the desktop app.
//!
//! Architecture (no open ports, no CORS, no cloud):
//!   browser → spawns HaramLite.exe --native-host → stdin/stdout JSON
//!   host instance writes `<app_data>/requests/req_*.json` and exits
//!   (spawning the GUI app if it is not already running)
//!   running app → bridge_loop watches the requests dir (notify + periodic
//!   sweep) → downloads the URL with yt-dlp → runs the full local pipeline
//!   → system notification.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

// (استيراد notify::Watcher لم يعد لازماً بعد ب1: نداءات `watch` كلها الآن على
// كائنات دور `dyn Watcher` ولا تحتاج استيراد الصفة، والاختبار يبني مراقبه
// على النمط نفسه.)

use crate::pipeline::{Mode, OutKind};
use crate::settings::Settings;
use crate::slots;

/// Monotonic cancel generation for bridge jobs (`F-P1-13c`): closes the tiny
/// window between popping a `Job` from `job_rx` and `slots::register_early`,
/// without any resettable global boolean that could swallow an early cancel.
static CANCEL_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub const HOST_NAME: &str = "com.harammute.haramlite";
/// Id of an UNPACKED build: derived from the `key` embedded in the repo's
/// manifest.json (verified by re-deriving it with Chrome's algorithm).
pub const CHROME_EXT_ID: &str = "jchaeejligdfbkgkbgneimclkagoopig";
/// The STORE build's id. The store invents it when the item is created, so it is
/// filled in here once the listing exists (it was read from the developer
/// dashboard after the first — unlisted — upload, 2026-09-11). The rule stays:
/// only ids we have actually verified may drive this app.
pub const CHROME_STORE_EXT_ID: Option<&str> = Some("kaijaffkolenjhfcbaepmjndheahhikg");
pub const FIREFOX_EXT_ID: &str = "haramlite_bridge@harammute.app";

/// Chromium native-messaging host manifest (pure — unit-tested).
/// Contains ONLY `allowed_origins` (no `allowed_extensions`, which Firefox uses
/// and Chrome rejects/ignores; keeping them separate avoids Firefox rejecting
/// unknown manifest keys).
fn chrome_host_manifest(exe: &Path) -> serde_json::Value {
    let mut origins = vec![format!("chrome-extension://{CHROME_EXT_ID}/")];
    if let Some(store) = CHROME_STORE_EXT_ID {
        origins.push(format!("chrome-extension://{store}/"));
    }
    serde_json::json!({
        "name": HOST_NAME,
        "description": "HaramLite desktop bridge (Native Messaging)",
        "path": exe.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins,
    })
}

/// Firefox native-messaging host manifest (pure — unit-tested).
/// Contains ONLY `allowed_extensions` (no `allowed_origins`, which Firefox MV3
/// native messaging strictly rejects during schema validation).
fn firefox_host_manifest(exe: &Path) -> serde_json::Value {
    serde_json::json!({
        "name": HOST_NAME,
        "description": "HaramLite desktop bridge (Native Messaging)",
        "path": exe.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_EXT_ID],
    })
}

/// Resolve the calling extension's origin/id from native-host argv (skipping exe).
/// Chrome passes `[chrome-extension://<id>/]`; Windows Firefox passes
/// `[<path_to_manifest.json>, <extension_id>]`.
pub fn native_caller_origin(args: &[String]) -> Option<&str> {
    let first = args.first().map(|s| s.as_str())?;
    if first.to_ascii_lowercase().ends_with(".json") {
        if let Some(second) = args.get(1).map(|s| s.as_str()).filter(|s| !s.is_empty()) {
            return Some(second);
        }
    }
    Some(first)
}

/// Base data dir, overridable for tests (`HARAMLITE_DATA_DIR`) so unit tests
/// never touch the user's real `requests/` or `bridge_state.json`.
fn data_dir() -> PathBuf {
    crate::paths::data_dir()
}

fn requests_dir() -> PathBuf {
    data_dir().join("com.harammute.haramlite").join("requests")
}

fn state_path() -> PathBuf {
    data_dir()
        .join("com.harammute.haramlite")
        .join("bridge_state.json")
}

/// Where the native host records that a browser extension actually called it.
/// Chrome and Firefox append the caller's origin as argv[1], so this is the only
/// first-hand evidence on the machine that an extension is installed — the app
/// cannot enumerate browser extensions, but it can see who knocked.
fn host_seen_path() -> PathBuf {
    data_dir()
        .join("com.harammute.haramlite")
        .join("host_seen.json")
}

/// Best-effort: a failure here must never affect messaging. Called once per host
/// process, i.e. once per browser session that has the extension loaded.
pub fn record_host_seen(origin: Option<&str>) {
    let path = host_seen_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let body = serde_json::json!({ "ts": ts, "origin": origin.unwrap_or("") });
    let _ = std::fs::write(&path, body.to_string());
}

/// (seconds since epoch, origin) of the last browser call, if one ever happened.
pub fn host_seen() -> Option<(u64, String)> {
    let raw = std::fs::read_to_string(host_seen_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let ts = v.get("ts").and_then(|t| t.as_u64())?;
    let origin = v
        .get("origin")
        .and_then(|o| o.as_str())
        .unwrap_or("")
        .to_string();
    Some((ts, origin))
}

/// Pure: is that timestamp recent enough to mean the extension is still there?
/// An extension that was uninstalled leaves its last call behind, so callers
/// treat a fresh record as "present" and anything older as "unknown" — never as
/// proof of absence.
pub fn seen_within(ts: u64, now: u64, max_age_secs: u64) -> bool {
    now.saturating_sub(ts) <= max_age_secs
}

/// Live state consumed by the browser mini-panel (via the `status` message):
/// { running: {name, stage, pct, url, watch, mode} | null,
///   last: {name, ok, seconds?, error?} }
///
/// **ج-٣-تحوّل (0.3.0)**: حِمل `running` يوسَّع بثلاثة حقول من **متغيّر الطلب**
/// نفسه (لا من اسم ملف مشتقّ من العنوان): `url` — عنوان الطلب كما وصل من
/// الصفحة، فتطابقه `sameVideo` في `content.js` هو ما يفتح باب المشاهدة أثناء
/// أول معالجة (`running.name` يتغيّر إلى اسم الملف بعد التنزيل فلا يصلح
/// للمطابقة)؛ `watch` — وجهة المشاهدة المؤقّتة؛ `mode` — وضع المعالجة الفعّال.
/// و`watch && mode=="song"` هو **شرط إنتاج الوحدات نفسه** (`units_enabled`
/// في `handle_request`) — فباب ج-٣-تحوّل لا يفتح جلسة وضع-وحدات لمهمّة لا
/// تُنتج وحدات أصلاً (`clip`/`save`) فتصير انتظاراً ميّتاً.
fn running_payload(
    name: &str,
    stage: &str,
    pct: f32,
    url: &str,
    watch: bool,
    mode: Mode,
) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "stage": stage,
        "pct": pct,
        "url": url,
        "watch": watch,
        "mode": mode,
    })
}

pub fn write_state(v: &serde_json::Value) {
    if let Ok(bytes) = serde_json::to_vec(v) {
        let path = state_path();
        // و-٦: عبر المساعد الموحّد (tmp + sync_all + rename). لا يزال
        // best-effort: فشل كتابة الحالة لا يُسقط الجسر.
        if let Err(e) = crate::atomic::write_atomic(&path, &bytes, "tmp") {
            tracing::debug!(target: "bridge", "تعذر كتابة حالة الجسر: {e}");
        }
    }
}

/// Progress closures fire VERY often — writing the state file on every tick
/// thrashes the disk and measurably slows the pipeline. Throttle to one
/// write per 250ms; final states bypass the throttle.
static LAST_STATE_WRITE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

pub fn write_state_throttled(v: &serde_json::Value) {
    let now = std::time::Instant::now();
    {
        let mut last = LAST_STATE_WRITE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(t) = *last {
            if now.duration_since(t).as_millis() < 250 {
                return;
            }
        }
        *last = Some(now);
    }
    write_state(v);
}

pub fn read_state() -> serde_json::Value {
    // Audit: the writer replaces the file atomically (tmp + rename); on
    // Windows a read hitting the rename instant can fail with Access Denied.
    // Retry briefly before falling back to an empty state (prevents the
    // in-page progress bar from flickering).
    //
    // **ولا نوم بعد المحاولة الأخيرة** (وهو ما كان يقع: 10ms تُهدر ثم يُعاد
    // البديل الفارغ في مسار يُنادى مع كل استطلاع)، **وسقفٌ على الساعة** فوق
    // العدد: العدد يضمن ثلاث محاولات ولو تأخّرت الجدولة (وهو ما لا يضمنه سقفٌ
    // زمني ضيّق وحده)، والمهلة تمنع تراكم الانتظار على خيط الواجهة.
    const READ_ATTEMPTS: u32 = 3;
    const READ_RETRY_SLEEP: std::time::Duration = std::time::Duration::from_millis(10);
    const READ_RETRY_BUDGET: std::time::Duration = std::time::Duration::from_millis(50);
    let deadline = std::time::Instant::now() + READ_RETRY_BUDGET;
    for attempt in 0..READ_ATTEMPTS {
        if let Ok(s) = std::fs::read_to_string(state_path()) {
            if let Ok(v) = serde_json::from_str(&s) {
                return v;
            }
        }
        if attempt + 1 == READ_ATTEMPTS || std::time::Instant::now() >= deadline {
            break; // لا نوم بعد المحاولة الأخيرة ولا بعد انقضاء الميزانية
        }
        std::thread::sleep(READ_RETRY_SLEEP);
    }
    serde_json::json!({ "running": null, "last": null })
}

// ─────────────────────────────────────────────────────────────────────
// Native Messaging host entry (spawned BY the browser, headless)
// ─────────────────────────────────────────────────────────────────────

pub fn native_host_entry() -> i32 {
    // كروم وفايرفوكس يضيفان أصل الإضافة المستدعية في وسائط التشغيل — تسجيله هو الدليل
    // الوحيد المتاح على الجهاز بأن إضافةً مثبَّتة فعلاً، وهو ما يسمح للتطبيق
    // بأن يوجّه المستخدم إلى صفحة الإضافة إن لم يتصل به متصفح قط.
    let args: Vec<String> = std::env::args().skip(1).collect();
    record_host_seen(native_caller_origin(&args));
    // Audit E-1: persistent stdio loop — the browser keeps ONE host process
    // per `connectNative` port and reuses it for every message, instead of
    // spawning and killing a process for each 1.5s poll (sendNativeMessage).
    let mut stdin = std::io::stdin();
    let mut len_buf = [0u8; 4];
    loop {
        if stdin.read_exact(&mut len_buf).is_err() {
            break; // EOF: the browser closed the port → clean exit
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 || len > 1_000_000 {
            reply_err(None, E_BAD_INPUT, "bad message length");
            // A refused frame must still be CONSUMED whole. The browser keeps
            // ONE host process per `connectNative` port, so skipping the
            // payload would make the loop read its first bytes as the next
            // length header and every later message on this port would be
            // misread for the rest of the session. `copy` stops at EOF, so a
            // short read means the port is gone: stop, don't spin.
            if std::io::copy(&mut stdin.by_ref().take(len as u64), &mut std::io::sink())
                .unwrap_or(0)
                != len as u64
            {
                break;
            }
            continue;
        }
        let mut buf = vec![0u8; len];
        if stdin.read_exact(&mut buf).is_err() {
            break;
        }
        match serde_json::from_slice::<serde_json::Value>(&buf) {
            Ok(msg) => handle_host_message(&msg),
            Err(_) => reply_err(None, E_BAD_INPUT, "invalid json"),
        }
    }
    0
}

fn bridge_enabled_setting() -> bool {
    crate::settings::load(&data_dir()).bridge_enabled
}

fn handle_host_message(msg: &serde_json::Value) {
    // هـ1 (1.1.10): معرّف الطلب يُصدّ في الردّ إن حملته الرسالة (بكل الأنواع) —
    // به تُطابِق الإضافة الردّ بطلبه فيتجاهل المتأخر ولا يحلّ التالي.
    let rid = msg.get("id").and_then(|v| v.as_u64());
    let enabled = bridge_enabled_setting();
    match msg.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "ping" => reply_ok(
            rid,
            serde_json::json!({
                "ok": true,
                "app": "HaramLite",
                "version": env!("CARGO_PKG_VERSION"),
                "protocol_version": 2,
                "bridge_enabled": enabled,
            }),
        ),
        "status" => reply_ok(
            rid,
            if enabled {
                serde_json::json!({
                    "ok": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "protocol_version": 2,
                    "bridge_enabled": true,
                    "state": read_state(),
                    // Expert D2د: provider truth for the page CPU-only policy (the
                    // host process cannot see ACTIVE_PROVIDER — it reads the file).
                    "provider": crate::separator::read_provider(),
                })
            } else {
                serde_json::json!({
                    "ok": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "protocol_version": 2,
                    "bridge_enabled": false,
                    "state": { "running": null, "last": null },
                    "provider": null,
                })
            },
        ),
        "open_folder"
        | "open_file"
        | "cancel"
        | "link"
        | "result_file"
        | "page_units"
        | "page_unit"
        | "page_clip_chunks"
        | "page_clip_chunk"
        | "prioritize_page_audio"
        | "log"
            if !enabled =>
        {
            reply_err(
                rid,
                E_BRIDGE_DISABLED,
                "التكامل مع المتصفح موقوف في إعدادات HaramLite",
            );
        }
        "open_folder" => match crate::validate_open_folder_target("") {
            Ok(dir) => {
                #[cfg(target_os = "windows")]
                {
                    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                }
                reply_ok(rid, serde_json::json!({ "ok": true }));
            }
            Err(e) => reply_err(rid, E_BAD_INPUT, &e),
        },
        "open_file" => {
            // Open the FINISHED output (video preferred, else vocals) from the
            // app's own state — the browser never passes arbitrary paths.
            // F-P1-03: enforce canonicalize + is_file + media extension allowlist via shared validator.
            let st = read_state();
            let path = st
                .get("last")
                .and_then(|l| l.get("video").or_else(|| l.get("vocals")))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            match path {
                Some(p) if !p.is_empty() => match crate::validate_open_file_target(&p) {
                    Ok(safe) => {
                        let _ = crate::launch_default_open(&safe);
                        reply_ok(rid, serde_json::json!({ "ok": true }));
                    }
                    Err(e) => reply_err(rid, E_BAD_INPUT, &e),
                },
                _ => reply_err(rid, E_BAD_INPUT, "لا يوجد مخرج مكتمل بعد"),
            }
        }
        "cancel" => {
            // relay the cancel request to the running app as a request file
            // (و-٦/ب7: عبر المساعد الموحّد — المراقب لا يقرأ نصف ملف أبداً)
            let dir = requests_dir();
            if std::fs::create_dir_all(&dir).is_ok() {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let path = dir.join(format!("cancel_{nanos:x}.json"));
                let body = serde_json::to_vec(&serde_json::json!({ "type": "cancel" }))
                    .unwrap_or_default();
                let _ = crate::atomic::write_atomic(&path, &body, "tmp");
            }
            reply_ok(rid, serde_json::json!({ "ok": true }));
        }
        "link" => {
            // هـ5 (1.1.10): عقد الرابط `type`/`url`/`mode` (+ `watch` عبر
            // job_watch_of). الإضافة ≤1.1.9 كانت ترسل `ts` كذلك — **يُتجاهَل** لا
            // يُقرأ (قِيس: لم يقرأه المضيف في 0.2.9 ولا 0.3.0)، فالطلب بلا `ts`
            // يُقبل (اختبار التوافق في أسفل الملف) ومعرّف هـ1 يُصدّ بالرد إن حمله.
            let raw = msg.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if raw.trim().is_empty() {
                reply_err(rid, E_BAD_INPUT, "empty url");
                return;
            }
            let Some(url) = link_url_of(raw) else {
                reply_err(rid, E_BAD_INPUT, "unsupported url scheme");
                return;
            };
            match write_request(
                url,
                job_watch_of(msg),
                // Only a real per-request choice travels; "watch" is carried by
                // the watch flag above and anything else is ignored.
                msg.get("mode")
                    .and_then(|v| v.as_str())
                    .filter(|m| *m == "song" || *m == "clip"),
            ) {
                Ok(path) => {
                    spawn_main_app();
                    reply_ok(rid, serde_json::json!({ "ok": true, "queued": path }));
                }
                Err(e) => reply_err(rid, E_ENGINE, &e),
            }
        }
        "result_file" => {
            // In-page watching: slices of the RECORDED last page-audio only
            // (same rule as open_file — the browser never passes paths).
            let offset = msg.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let len = msg
                .get("len")
                .and_then(|v| v.as_u64())
                .unwrap_or(PAGE_SLICE_MAX as u64) as usize;
            match serve_page_audio_slice(offset, len) {
                Ok(v) => reply_ok(rid, serde_json::json!({ "ok": true, "file": v })),
                Err(e) => reply_err(rid, E_ENGINE, &e),
            }
        }
        "page_units" => {
            // الخطوة ٤أ/٣: وحدات الخطوة الجاهزة — **الحقيقة على القرص** مع التحقق من المالك:
            // لا تعود وحدات فيديو سابق أو ملغى أو مهمّة حفظ تُعرَض على فيديو آخر.
            let st = read_state();
            reply_ok(rid, page_units_reply(&st, &page_audio_dir()));
        }
        "page_unit" => {
            // شريحة بايتات من وحدة واحدة بمرساتها المطلقة من الشبكة —
            // `k` واحد-أساس: `unit-0001` يبدأ عند العيّنة صفر.
            let k = msg.get("k").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            if k == 0 {
                reply_err(rid, E_BAD_INPUT, "unit k is one-based");
                return;
            }
            let offset = msg.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let len = msg
                .get("len")
                .and_then(|v| v.as_u64())
                .unwrap_or(PAGE_SLICE_MAX as u64) as usize;
            reply_ok(
                rid,
                serde_json::json!({
                    "ok": true,
                    "unit": serve_unit_slice(&page_audio_dir(), k, offset, len),
                }),
            );
        }
        "page_clip_chunks" => {
            let st = read_state();
            reply_ok(rid, page_clip_chunks_reply(&st, &page_audio_dir()));
        }
        "page_clip_chunk" => {
            let Some(k) = msg.get("k").and_then(|v| v.as_u64()).map(|v| v as usize) else {
                reply_err(rid, E_BAD_INPUT, "missing chunk k");
                return;
            };
            // F-P1-36: ownership check in Rust so a finished track from another
            // video/tab can never be served to an unowned or save/failed session.
            let st = read_state();
            let dir = page_audio_dir();
            let req_url = msg
                .get("url")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|u| !u.is_empty());
            if clip_chunk_request_is_foreign(&st, &dir, req_url) {
                reply_ok(
                    rid,
                    serde_json::json!({ "ok": true, "foreign": true, "chunk": null }),
                );
                return;
            }
            let offset = msg.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let len = msg
                .get("len")
                .and_then(|v| v.as_u64())
                .unwrap_or(PAGE_SLICE_MAX as u64) as usize;
            reply_ok(
                rid,
                serde_json::json!({
                    "ok": true,
                    "chunk": serve_clip_chunk_slice(&dir, k, offset, len),
                }),
            );
        }
        "prioritize_page_audio" => {
            // الدفعة ب (المرحلة ٣): الصفحة تطلب أولوية معالجة من موضعها —
            // رقم المقطع واحد الأساس من `segqueue::SEGMENT_SECS`. يُحفظ في
            // الحالة ليتخدمه مُنتِج المقاطع (المرحلة ٤، غير مشحونة)، والترتيب
            // الناتج يُعاد للصفحة لتظهر تأكيداً صادقاً.
            let seg = msg.get("segment").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            match set_page_priority(seg) {
                Ok(order) => reply_ok(rid, serde_json::json!({ "ok": true, "order": order })),
                Err(e) => reply_err(rid, E_BAD_INPUT, &e),
            }
        }
        "log" => {
            // §٢-١ (ج-٣-تحوّل): مذكرة سجل من الصفحة ⇒ السجل المرئي للتطبيق.
            // الأحداث تشخيصية قصيرة (انتقالات آلة المشاهدة وخدمة الوحدات)،
            // والفشل يُردّ برمزه كأي رسالة — والصفحة تبتلعه (fire-and-forget).
            match log_note_of(msg) {
                Some((level, message)) => match write_log_note(&level, &message) {
                    Ok(_) => reply_ok(rid, serde_json::json!({ "ok": true })),
                    Err(e) => reply_err(rid, E_ENGINE, &e),
                },
                None => reply_err(rid, E_BAD_INPUT, "empty log message"),
            }
        }
        other => reply_err(
            rid,
            E_UNKNOWN_MESSAGE,
            &format!("unknown message type: {other}"),
        ),
    }
}

/// هـ1 (1.1.10): الردّ يحمل معرّف طلبِه — الإضافة تطابق الردود به فيتجاهل
/// ردّاً قديماً/متأخراً ولا يحلّ الطلب التالي. بلا معرّف (رسالة إضافة قديمة
/// ≤1.1.9 لا تحمله) يبقى الرد كما كان — توافق خلفي بالحرف.
fn with_request_id(rid: Option<u64>, mut v: serde_json::Value) -> serde_json::Value {
    if let Some(id) = rid {
        v["id"] = serde_json::json!(id);
    }
    v
}

#[cfg(test)]
thread_local! {
    static TEST_REPLIES: std::cell::RefCell<Option<Vec<serde_json::Value>>> =
        const { std::cell::RefCell::new(None) };
}

fn reply_ok(rid: Option<u64>, v: serde_json::Value) {
    let payload = with_request_id(rid, v);
    #[cfg(test)]
    if TEST_REPLIES.with(|cell| {
        if let Some(buf) = cell.borrow_mut().as_mut() {
            buf.push(payload.clone());
            true
        } else {
            false
        }
    }) {
        return;
    }
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    let mut out = std::io::stdout();
    let _ = out.write_all(&(bytes.len() as u32).to_le_bytes());
    let _ = out.write_all(&bytes);
    let _ = out.flush();
}

// ─────────────────────────────────────────────────────────────────────
// م٦-ج — رموز الخطأ المستقرّة في عقد الإضافة
// ─────────────────────────────────────────────────────────────────────
//
// **العطل المقيس** (جاسوس م٦-أ، jsdom بواجهة `en-US`): الإضافة تُعرَّب، أمّا رسائل
// الخطأ التي يصوغها **التطبيق** فتصل عربية كما هي فتُعرض في واجهة إنجليزية
// (`⚠ هذا الرابط طُلب من قبل…` و`✗ أُلغيت المعالجة…` بـ`direction="ltr"`)، وزيادة
// مفاتيح في الإضافة لا تُصلحها لأن النصّ يأتي من هنا.
//
// **القرار**: كل حمولة خطأ في عقد الإضافة تحمل نصّها `error` **كما هو حرفياً**
// (توافق خلفي: القارئ القديم يقرأ `error` ويتجاهل ما لا يعرفه) **ورمزها المستقرّ**
// `code`. والإضافة تترجم بالرمز، وترجع إلى `error` الخام إن لم تعرفه (نسخة تطبيق
// أحدث من الإضافة).
//
// **والقاعدة**: كل ثابت هنا **يُصدره هذا الملف فعلاً**، وله مقابل في جدول
// ترجمة الإضافة (`code.<رمز>` في `browser-extension/content.js` و`popup.js`).
// ويحرس التقابل في الاتجاهين `scripts/check-bridge-codes.cjs`: رمزٌ هنا بلا مدخل
// هناك يُسقطه، ومدخل هناك بلا رمز هنا يُسقطه، **وموضع خطأ لا يمرّر رمزاً معلوماً
// يُسقطه** — فلا يمرّ خطأ جديد بلا تصنيف.
//
// **وما لا يُصنَّف**: لا موضع اليوم لا ينطبق عليه رمز. والحكم في الموضع الغامض:
// `E_BAD_INPUT` إن كان الطلب نفسه غير قابل للتنفيذ في الحالة الراهنة، و`E_ENGINE`
// إن كان الفشل من المحرّك/نظام الملفات (ونصّه الخام هو التفصيل الذي يُعرض).
/// رابط مكرَّر في الجلسة نفسها (تخطّي، لا عطل).
pub const E_DUPLICATE_LINK: &str = "duplicate_link";
/// إلغاء صريح من المستخدم أثناء معالجة ملف.
pub const E_CANCELLED_BY_USER: &str = "cancelled_by_user";
/// إلغاء صريح من المستخدم أثناء تنزيل رابط.
pub const E_DOWNLOAD_CANCELLED: &str = "download_cancelled";
/// عطل داخلي في العامل (نجا من `catch_unwind`) — إعادة المحاولة مفيدة.
pub const E_INTERNAL: &str = "internal_error";
/// فشل من المحرّك/الشبكة/نظام الملفات، ونصّه الخام (`e.to_string()`) هو التفصيل.
///
/// **ومعه رمز فرعي**: انظر كتلة `SUB_ENGINE_*` أدناه — الرمز الواحد لا يقول
/// **أيّ** عطل، فيضطر العميل إلى عرض النصّ الخام (عربي داخل جملة إنجليزية).
pub const E_ENGINE: &str = "engine_error";

// ── **رموز أعطال المحرّك الفرعية** (ط-١٢ · البند ٤) ─────────────────────────
//
// **العطل المقيس**: جملة `code.engine_error` تحمل `error` = **تفصيل المحرّك الخام**
// (عربي غالباً) ⇒ عربيةٌ داخل جملة إنجليزية في الإضافة وفي واجهة التطبيق، ولا
// سبيل للعميل أن يترجمها لأن الرمز الواحد `engine_error` لا يقول أيّ عطل.
//
// **والعلاج**: رمز فرعي **مصدره الواحد هذه الكتلة**، يُصدَّر في حمولة الفشل **مع**
// `code`، و**السبب لا يُفقد**: النصّ الخام يبقى في `error` كما كان ويُضاف `detail`
// صريحاً — فالعميل الذي يعرف الرمز يعرض جملة مترجمة، ومن لا يعرفه يعرض النصّ كما
// كان. **ولا رمز `code` قائم يتغيّر** (الإضافة وواجهة التطبيق تعتمدانها، وبوّابة
// `pnpm bridge:codes` تحرسها) — والرموز الفرعية **حقل جديد** لا يمسّها.
/// طلب المستخدم إلغاء المعالجة (وصل نصّه مسارَ المحرّك لا مسار الإلغاء).
pub const SUB_ENGINE_CANCELLED: &str = "engine_cancelled";
/// نموذج الفصل غير موجود في مجلد `models` (أشهر عطل أول تشغيل).
pub const SUB_ENGINE_MODEL_MISSING: &str = "engine_model_missing";
/// أداة مفقودة (`ffmpeg`/`ffprobe`/`yt-dlp`) — تُحلّ من `bin`.
pub const SUB_ENGINE_TOOL_MISSING: &str = "engine_tool_missing";
/// الملف قيد المعالجة في مهمّة أخرى (تخطٍّ صريح لا عطل).
pub const SUB_ENGINE_BUSY: &str = "engine_busy";
/// مدخل غير صالح (ملف غير مقروء أو ليس ستيريو بعد التوحيد).
pub const SUB_ENGINE_BAD_INPUT: &str = "engine_bad_input";
/// خطأ ملفات (قراءة/كتابة على مسار الفصل).
pub const SUB_ENGINE_IO: &str = "engine_io";
/// فشل نداء الاستدلال نفسه (جلسة ONNX أو تشغيل النموذج).
pub const SUB_ENGINE_INFERENCE: &str = "engine_inference";
/// انتظار فتحة الفصل لم يكتمل (مهلة أو رفض تراكبي).
pub const SUB_ENGINE_SLOT_WAIT: &str = "engine_slot_wait";
/// عطل محرّك لم يُصنَّف (يبقى النصّ الخام هو التفصيل).
pub const SUB_ENGINE_OTHER: &str = "engine_other";

// **مراسي التصنيف** — نصوصٌ من **مصدرها** حيث أمكن (ثوابت `pipeline`/`separator`/
// `proc`)، والثلاثة الباقية **من `Display` النوع المُنتج** لأن المُنتج
// (`media.rs`) ليس ملفّي — **وكلٌّ منها مُثبَّت باختبار** يقابلها بـ`Display` النوع
// نفسه (`the_classifier_anchors_are_pinned_to_their_producers`)، فلو تغيّر نصّ
// المُنتج **سقط الحارس** بدل أن يصير التصنيف صامتاً خاطئاً.
const ANCHOR_TOOL_MISSING: &str = "أداة مفقودة";
const ANCHOR_BAD_INPUT: &str = "مدخل غير صالح";
const ANCHOR_IO: &str = "خطأ ملفات";
const ANCHOR_INFERENCE: &str = "خطأ استدلال النموذج";
/// **مُصدَّر للداخل**: اختبار `slots` يُثبّته على **نصّي المهلة والرفض التراكبي**
/// المُنتَجين هناك. وهو **أوسع المراسي عمداً** («الفصل») لأنه يُفحَص **أخيراً**:
/// المراسي الأخصّ (`مدخل غير صالح` · `خطأ ملفات` · `خطأ استدلال`) تسبقه، فلا
/// يسرق تصنيفها.
pub(crate) const ANCHOR_SLOT_WAIT: &str = "الفصل";

/// **تصنيف عطل المحرّك إلى رمز فرعي**.
///
/// **والشرط على نصّ الرسالة — وهذا حدٌّ مُعلَن لا اختيار**: `slots::run_separation`
/// يُرجع `String` (نوع الخطأ يُمحى عند حدّه، لأن الخطأ من مصدرين: الفتحة والمحرّك)،
/// فالنصّ هو الحامل الوحيد عند الجسر. **وما يجعله مقبولاً**: المراسي **من مصدرها**
/// (ثوابت) أو **مُثبَّتة باختبار على `Display` منتجها** — وتصنيفٌ خاطئ لا يُسكِت
/// السبب: النصّ الخام يبقى في `error` و`detail` دائماً.
fn engine_subcode(msg: &str) -> &'static str {
    if msg.contains(crate::pipeline::CANCELLED_BY_USER) || msg == crate::proc::CANCELLED {
        return SUB_ENGINE_CANCELLED;
    }
    if msg.contains(crate::separator::MODEL_FILENAME) {
        return SUB_ENGINE_MODEL_MISSING;
    }
    if msg.contains(ANCHOR_TOOL_MISSING) {
        return SUB_ENGINE_TOOL_MISSING;
    }
    if msg == crate::pipeline::LOCK_BUSY {
        return SUB_ENGINE_BUSY;
    }
    if msg.contains(ANCHOR_BAD_INPUT) {
        return SUB_ENGINE_BAD_INPUT;
    }
    if msg.contains(ANCHOR_IO) {
        return SUB_ENGINE_IO;
    }
    if msg.contains(ANCHOR_INFERENCE) {
        return SUB_ENGINE_INFERENCE;
    }
    if msg.contains(ANCHOR_SLOT_WAIT) {
        return SUB_ENGINE_SLOT_WAIT;
    }
    SUB_ENGINE_OTHER
}
/// رسالة بروتوكول بنوع غير معروف (لا تُعرض للمستخدم في المسار العادي).
pub const E_UNKNOWN_MESSAGE: &str = "unknown_message";
/// طلب غير قابل للتنفيذ: إطار مشوّه · JSON غير مقروء · رابط فارغ · لا مخرج مكتمل.
pub const E_BAD_INPUT: &str = "bad_input";
/// التكامل مع المتصفح موقوف صراحةً في إعدادات التطبيق (التطبيق مثبّت لكن المستخدم أوقف الجسر).
pub const E_BRIDGE_DISABLED: &str = "bridge_disabled";

/// حمولة `last` الفاشلة في الحالة (يقرأها `status`): النصّ `error` **كما هو** + `code`.
/// وترتيب الوسائط (`code` أولاً) هو نفسه في `reply_err` عمداً: يحرسه
/// `scripts/check-bridge-codes.cjs` فيتأكّد أن **كل موضع خطأ يمرّر رمزاً معلَناً**.
///
/// **وزيادة ط-١٢**: لعطل المحرّك وحده يُضاف **رمز فرعي** (`subcode`) و**تفصيل
/// صريح** (`detail`) — فالرمز الفرعي هو ما يترجمه العميل، و`error`/`detail`
/// يبقيان النصّ الخام (فلا يُفقد سبب)، و`code` القائم **لم يتغيّر**.
fn err_last(code: &str, name: &str, msg: &str) -> serde_json::Value {
    let mut v = serde_json::json!({ "name": name, "ok": false, "error": msg, "code": code });
    if code == E_ENGINE {
        v["subcode"] = serde_json::json!(engine_subcode(msg));
        v["detail"] = serde_json::json!(msg);
    }
    v
}

/// ردّ رسالة بروتوكول فاشلة: الحمولة نفسها على قناة Native Messaging
/// (‏`ok:false` + `error` كما هو + `code`) — ولا تغيير في `error` القائم.
fn reply_err(rid: Option<u64>, code: &str, msg: &str) {
    let mut v = serde_json::json!({ "ok": false, "error": msg, "code": code });
    if code == E_ENGINE {
        v["subcode"] = serde_json::json!(engine_subcode(msg));
        v["detail"] = serde_json::json!(msg);
    }
    reply_ok(rid, v);
}

/// فحص مخطط رابط الطلب (`http://` أو `https://` غير حساس لحالة الحرف مع وجود لاحقة)؛
/// يرفض `javascript:` و`file:` و`data:` دفاعاً بالعمق في المضيف وقارئ الطلبات (إ3 / م3).
pub fn link_url_of(raw: &str) -> Option<&str> {
    let s = raw.trim();
    let b = s.as_bytes();
    if (b.len() > 8 && b[..8].eq_ignore_ascii_case(b"https://"))
        || (b.len() > 7 && b[..7].eq_ignore_ascii_case(b"http://"))
    {
        Some(s)
    } else {
        None
    }
}

fn write_request(url: &str, watch: bool, mode: Option<&str>) -> Result<String, String> {
    let dir = requests_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("req_{nanos:x}.json"));
    // هـ5 (1.1.10): بلا `"ts"` — الحقل الميت: لا قارئ له في 0.2.9 ولا 0.3.0
    // (الترتيب من اسم الملف `req_{nanos}`، والاستهلاك من محتواه)، وطَلَبٌ بلا
    // ts يُقبل أصلاً (اختبار التوافق). القارئون قدامى يقرؤون ما يعرفونه ويترك
    // الباقي — حذفُه لا يخالف أحداً.
    let mut body = serde_json::json!({
        "type": "link",
        "url": url,
    });
    // البعدان معاً — الوجهة (`watch`) والاختيار (`song`/`clip`) حقلان مستقلان
    // (عطب المالك 2026-09-24: `if watch { mode="watch" }` كان يُسقط الاختيار
    // الصريح من ملف الطلب، فيقع `handle_request` على `s.watch_mode`
    // وافتراضيّه `"song"` بينما المعروض `clip`).
    // و`mode:"watch"` تُكتب فقط بلا اختيار صريح — لتبقى ملفاتنا مقروءة عند قراء
    // قدامى لا يعرفون حقل `watch` (وجهة مؤقّتة + احتياطي الإعدادات كما اليوم).
    if watch {
        body["watch"] = serde_json::json!(true);
    }
    if let Some(m) = mode {
        // اختيار صريح من الإضافة (`song`/`clip`) يسافر بحقله كما هو.
        body["mode"] = serde_json::json!(m);
    } else if watch {
        body["mode"] = serde_json::json!("watch");
    }
    let body = serde_json::to_vec(&body).unwrap_or_default();
    // Atomic write (tmp + rename): notify fires on file CREATE — a direct
    // write could be picked up half-written, fail to parse, and linger
    // forever (dispatch bails before remove_file). Same pattern as write_state.
    // و-٦: tmp + `sync_all` + rename عبر المساعد الموحّد.
    crate::atomic::write_atomic(&path, &body, "tmp").map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// أقصى محارف رسالة سجل تقبلها القناة (§٢-١): سطور تشخيص لا ملفات.
pub const LOG_NOTE_MAX_CHARS: usize = 400;

/// **ج-٣-تحوّل (0.3.0) — §٢-١: قناة السجل المرئي.** مذكرة سجل من الصفحة ⇒
/// ملف طلب من نوع `log` ⇒ `dispatch_file` في التطبيق يمرّرها إلى
/// `logging::push_line` فتصل السجل المرئي للمالك (وبملف اليوم كله) —
/// **لا صمت تشخيصياً بعد اليوم**: كل حدث مشاهدة (بداية · خدمة وحدة · نهاية
/// بسبب runDone أو انحدار أو fetch.stalled · توقف) يمرّ من هنا.
///
/// النقي القابل للاختبار: المستوى محصور بالمعروف (غيره ⇒ info)، والرسالة
/// مقصوصة بـ[`LOG_NOTE_MAX_CHARS`]، والفارغة ⇒ لا شيء (`None` — لا ملف).
pub fn log_note_of(msg: &serde_json::Value) -> Option<(String, String)> {
    let level = match msg.get("level").and_then(|v| v.as_str()).unwrap_or("info") {
        "warn" => "warn",
        "error" => "error",
        "debug" => "debug",
        _ => "info",
    };
    let message: String = msg
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(LOG_NOTE_MAX_CHARS)
        .collect();
    if message.trim().is_empty() {
        return None;
    }
    Some((level.to_string(), message))
}

/// اليد الحاملة لمذكرة السجل داخل مضيف الجسر: ملف طلب ذرّي كما `write_request`.
fn write_log_note(level: &str, message: &str) -> Result<String, String> {
    let dir = requests_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("req_{nanos:x}.json"));
    let body = serde_json::to_vec(&serde_json::json!({
        "type": "log",
        "level": level,
        "message": message,
    }))
    .unwrap_or_default();
    // ذرّية كما write_request: notify يُطلق على الإنشاء — كتابة مباشرة كان
    // يلتقطها الاستطلاع نصف مكتوبة وتبقى للأبد (dispatch يترك ملفاً غير مقروء).
    crate::atomic::write_atomic(&path, &body, "tmp").map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

/// Max binary bytes per page-audio slice: hex doubles the size and the host
/// protocol caps messages at 1MB — 256KB binary ≈ 524KB JSON, safe margin.
pub const PAGE_SLICE_MAX: usize = 262144;

/// Encode raw bytes as lowercase hex using a constant lookup table.
fn encode_hex_lut(slice: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = Vec::with_capacity(slice.len() * 2);
    for &b in slice {
        hex.push(HEX[(b >> 4) as usize]);
        hex.push(HEX[(b & 0x0f) as usize]);
    }
    String::from_utf8(hex).unwrap_or_default()
}

/// Pure slice (unit-tested): clamped offset, lowercase hex via LUT, done flag.
#[cfg(test)]
pub fn slice_bytes(bytes: &[u8], offset: usize, len: usize) -> (usize, String, bool) {
    let total = bytes.len();
    let off = offset.min(total);
    let end = (off + len.min(PAGE_SLICE_MAX)).min(total);
    (off, encode_hex_lut(&bytes[off..end]), end >= total)
}

/// قراءة شريحة واحدة بالموضع فقط (`File::seek` + `Read`) بدل قراءة كامل الملف من القرص.
fn read_file_slice(
    path: &std::path::Path,
    offset: usize,
    len: usize,
) -> std::io::Result<(usize, usize, String, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let total = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    let off = offset.min(total);
    let want = len.min(PAGE_SLICE_MAX).min(total - off);
    if want > 0 {
        file.seek(SeekFrom::Start(off as u64))?;
    }
    let mut buf = vec![0u8; want];
    let mut read_n = 0usize;
    while read_n < want {
        let n = file.read(&mut buf[read_n..])?;
        if n == 0 {
            break;
        }
        read_n += n;
    }
    buf.truncate(read_n);
    let at_end = off + read_n >= total;
    Ok((total, off, encode_hex_lut(&buf), at_end))
}

/// Serve ONLY the recorded last page-audio (same rule as open_file — the
/// browser never passes arbitrary paths, so an extension bug can never
/// turn this into a file-read primitive).
///
/// **الدفعة ب — الخدمة أثناء الكتابة**: الملف الذي يقدَّم للصفحة قد يكون
/// **نامياً** (مُنتِج المقاطع يكتب فيه شيئاً فشيئاً — المرحلة ٤). الحجم
/// المُعلَن هو **المكتوب فعلاً** الآن، وعلم `done` يأتي من حالة الجسر
/// (`last.page_audio_done` — غائبة في الحالات القديمة ⇒ صادقة، توافق خلفي)
/// **و**وصول العدّاد إلى النهاية. فقبل اكتمال الإنتاج تُخدَم البايتات الجاهزة
/// بـ`done:false` بدل رفضٍ كامل، والفشل يبقى **قبل أول بايت فقط** (لا مسار
/// في الحالة أصلاً) بنصّه المعروف الذي يقيسه حارس الإضافة الحيّ.
fn serve_page_audio_slice(offset: usize, len: usize) -> Result<serde_json::Value, String> {
    let st = read_state();
    let last = st.get("last");
    let path = last
        .and_then(|l| l.get("page_audio"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "لا يوجد صوت صفحة مكتمل بعد".to_string())?
        .to_string();
    // غائبة ⇒ صادقة (توافق خلفي مع حالات قبل المعالجة التدريجية).
    let produced = last
        .and_then(|l| l.get("page_audio_done"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    serve_slice_from(std::path::Path::new(&path), produced, offset, len)
}

/// يقرأ اسم ملف وحدة إلى رقمها: `unit-0042.mp3` ⇔ ‏42. **النهائيّ وحده**:
/// `unit-0042.mp3.part` و`unit-0042.tmp.wav` لا يُعَدَّان وحدةً — إعادة
/// التسمية الذرّية هي إعلان الاكتمال.
fn parse_unit_file_name(name: &str) -> Option<usize> {
    name.strip_prefix("unit-")?
        .strip_suffix(".mp3")?
        .parse::<usize>()
        .ok()
}

/// قائمة الوحدات الجاهزة من مجلد صوت الصفحة، مرتّبة بمراسيها. **الحقيقة
/// على القرص**: ما ظهر هنا قابلٌ للخدمة فوراً، ولا آثار للنصف مكتمل.
fn list_page_units(dir: &std::path::Path) -> Vec<crate::unit_sink::UnitInfo> {
    let mut units = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return units;
    };
    for e in entries.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(k) = parse_unit_file_name(name) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        units.push(crate::unit_sink::UnitInfo {
            k,
            total: meta.len() as usize,
            done: true,
        });
    }
    units.sort_by_key(|u| u.k);
    units
}

/// خدمة شريحة بايتات من ملف وحدة أو مقطع clip بالوصول العشوائي (`File::seek`) لمنع قراءة كامل الملف.
fn serve_chunk_file_slice(
    path: &std::path::Path,
    k: usize,
    offset: usize,
    len: usize,
) -> serde_json::Value {
    match read_file_slice(path, offset, len) {
        Ok((total, off, data, at_end)) => serde_json::json!({
            "k": k,
            "total": total,
            "offset": off,
            "data": data,
            "done": at_end,
        }),
        Err(_) => serde_json::json!({
            "k": k,
            "total": 0,
            "offset": offset,
            "data": "",
            "done": false,
        }),
    }
}

fn serve_unit_slice(
    dir: &std::path::Path,
    k: usize,
    offset: usize,
    len: usize,
) -> serde_json::Value {
    serve_chunk_file_slice(
        &dir.join(crate::unit_sink::unit_file_name(k)),
        k,
        offset,
        len,
    )
}

fn serve_clip_chunk_slice(
    dir: &std::path::Path,
    k: usize,
    offset: usize,
    len: usize,
) -> serde_json::Value {
    serve_chunk_file_slice(
        &dir.join(crate::unit_sink::clip_chunk_file_name(k)),
        k,
        offset,
        len,
    )
}

fn parse_clip_chunk_file_name(name: &str) -> Option<usize> {
    name.strip_prefix("clip-chunk-")?
        .strip_suffix(".mp3")?
        .parse::<usize>()
        .ok()
}

/// تفريغ وحدات ومقاطع clip والأولوية لمهمّة سابقة عند بدء مهمّة جديدة.
const PAGE_UNITS_OWNER_FILE: &str = "page-units-url.txt";

fn write_page_units_owner(dir: &std::path::Path, url: &str) {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(dir);
    let _ =
        crate::atomic::write_atomic(&dir.join(PAGE_UNITS_OWNER_FILE), trimmed.as_bytes(), "tmp");
}

fn read_page_units_owner(dir: &std::path::Path) -> Option<String> {
    let s = std::fs::read_to_string(dir.join(PAGE_UNITS_OWNER_FILE)).ok()?;
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn clear_page_units(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Some(name) = e.file_name().into_string().ok() else {
            continue;
        };
        if name.starts_with("unit-")
            || name.starts_with("clip-chunk-")
            || name == crate::unit_sink::CLIP_CHUNKS_MANIFEST
            || name == PRIORITY_OVERRIDE_FILE
            || name == PAGE_UNITS_OWNER_FILE
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// يفرّغ `page-audio` (الوحدات والمقاطع والوسائط السابقة وملف المالك) قبل بدء مهمّة
/// أو عند إلغاء/فشل مهمّة مشاهدة، ويسجّل مالك الوحدات عند بدء مهمّة `watch`.
fn reset_page_audio_for_job(dir: &std::path::Path, url: &str, watch: bool) {
    clear_page_units(dir);
    sweep_page_audio_dir(dir, None);
    if watch {
        write_page_units_owner(dir, url);
    }
}

/// هل الحالة الحالية تمنع تقديم وحدات/مقاطع مخزّنة (مهمّة حفظ جارية أو آخر مهمّة ألغيت/فشلت)؟
fn watch_media_disallowed(st: &serde_json::Value) -> bool {
    if let Some(run) = st.get("running").filter(|r| !r.is_null()) {
        return run.get("watch").and_then(|v| v.as_bool()) == Some(false);
    }
    st.get("last")
        .and_then(|l| l.get("ok"))
        .and_then(|v| v.as_bool())
        == Some(false)
}

fn non_empty_url(v: Option<&serde_json::Value>) -> Option<String> {
    v.and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn extract_video_id(url: &str) -> Option<&str> {
    let u = url.trim();
    if let Some(rest) = u.split_once("v=").map(|(_, r)| r) {
        let id = rest.split(['&', '#']).next().unwrap_or("");
        if !id.is_empty() {
            return Some(id);
        }
    }
    if let Some((_, rest)) = u.split_once("youtu.be/") {
        let id = rest.split(['?', '&', '#', '/']).next().unwrap_or("");
        if !id.is_empty() {
            return Some(id);
        }
    }
    for marker in ["/shorts/", "/embed/", "/live/"] {
        if let Some((_, rest)) = u.split_once(marker) {
            let id = rest.split(['?', '&', '#', '/']).next().unwrap_or("");
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

fn same_video_url(a: &str, b: &str) -> bool {
    let (ta, tb) = (a.trim(), b.trim());
    if ta == tb {
        return true;
    }
    match (extract_video_id(ta), extract_video_id(tb)) {
        (Some(va), Some(vb)) => va == vb,
        _ => false,
    }
}

fn clip_chunk_request_is_foreign(
    st: &serde_json::Value,
    dir: &std::path::Path,
    req_url: Option<&str>,
) -> bool {
    if watch_media_disallowed(st) {
        return true;
    }
    let Some(owner) = page_owner_url(st, dir) else {
        return true;
    };
    match req_url {
        Some(req) => !same_video_url(req, &owner),
        None => false,
    }
}

/// مالك وحدات/مقاطع `page-audio` على القرص: يفضّل ملف المالك الصريح، ثم `running.url`
/// لمهمّة مشاهدة جارية أو `last.url` لمهمّة صوت صفحة مكتملة بنجاح.
fn page_owner_url(st: &serde_json::Value, dir: &std::path::Path) -> Option<String> {
    if watch_media_disallowed(st) {
        return None;
    }
    if let Some(run) = st.get("running").filter(|r| !r.is_null()) {
        return read_page_units_owner(dir).or_else(|| non_empty_url(run.get("url")));
    }
    if let Some(owner) = read_page_units_owner(dir) {
        return Some(owner);
    }
    let last = st.get("last").filter(|l| !l.is_null())?;
    let ok = last.get("ok").and_then(|v| v.as_bool()) == Some(true);
    let page_done = last.get("page_audio_done").and_then(|v| v.as_bool()) == Some(true)
        || non_empty_url(last.get("page_audio")).is_some();
    if ok && page_done {
        non_empty_url(last.get("url"))
    } else {
        None
    }
}

fn page_units_reply(st: &serde_json::Value, dir: &std::path::Path) -> serde_json::Value {
    if watch_media_disallowed(st) {
        let running = st.get("running").map(|r| !r.is_null()).unwrap_or(false);
        return serde_json::json!({
            "ok": true,
            "units": [],
            "runDone": !running,
            "url": serde_json::Value::Null,
        });
    }
    serde_json::json!({
        "ok": true,
        "units": list_page_units(dir),
        "runDone": state_run_done(st),
        "url": page_owner_url(st, dir),
    })
}

fn page_clip_chunks_reply(st: &serde_json::Value, dir: &std::path::Path) -> serde_json::Value {
    if watch_media_disallowed(st) {
        let running = st.get("running").map(|r| !r.is_null()).unwrap_or(false);
        return serde_json::json!({
            "ok": true,
            "chunks": [],
            "kept": [],
            "degraded": serde_json::Value::Null,
            "runDone": !running,
            "url": serde_json::Value::Null,
        });
    }
    let snap = crate::unit_sink::read_clip_chunks_manifest(dir).unwrap_or_default();
    let run_done = state_run_done(st);
    let all_done = if snap.chunks.is_empty() && !run_done {
        false
    } else if !snap.chunks.is_empty() {
        run_done && snap.done
    } else {
        run_done
    };
    serde_json::json!({
        "ok": true,
        "chunks": snap.chunks,
        "kept": snap.kept,
        "degraded": snap.degraded,
        "runDone": all_done,
        "url": page_owner_url(st, dir),
    })
}

/// هل اكتملت مهمّة صوت الصفحة في هذه الحالة؟ (`last.page_audio_done`).
/// غيابُها ⇒ غير مكتملة: `last` يُنضبط صفراً عند بدء المهمّة فلا حالة
/// قديمة تُقرأ اكتمالاً كاذباً، والحالات الأقدم من الحقل (توافق خلفي)
/// لم تكن تدريجية أصلاً.
///
/// **ج-٣-تحوّل (0.3.0) — والوعي بالمهمّة الجارية**: بعد ج-٥ تحافَظ كل كتابة
/// حالة أثناء المهمة على `last` المكتمل السابق، فكان `page_audio_done` صادقاً
/// **أثناء** مهمّة جارية ⇒ `page_units` يعيد `runDone=true` ومضخّة الوحدات
/// تخرج على بابها — وباب ج-٣-تحوّل (الذي يفتح جلسة الوحدات أثناء أول معالجة)
/// كان سيفتح جلسة تموت فوراً. فالحقيقة المقيسة: **مهمّة جارية ⇒ الوحدات ما
/// تزال تُنتَج ⇒ `runDone=false`** مهما كان `last` المحفوظ؛ والاكتمال يُقرأ
/// فقط حين لا مهمّة جارية (`running == null`) وحمل `last` يقول اكتمالاً.
/// (ومسار إعادة المعالجة لا يتأثر: الصفحة تفتح الجلسة ببوابة `LAST` فيأخذ
/// الملف الكامل قبل أن يستطلع الوحدات أصلاً — دلالة المسار مُثبتة حيّاً.)
fn state_run_done(st: &serde_json::Value) -> bool {
    let running = st.get("running").map(|r| !r.is_null()).unwrap_or(false);
    if running {
        return false;
    }
    st.get("last")
        .and_then(|l| l.get("page_audio_done"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

const PRIORITY_OVERRIDE_FILE: &str = "priority.txt";

fn read_priority_override(dir: &std::path::Path) -> Option<usize> {
    let s = std::fs::read_to_string(dir.join(PRIORITY_OVERRIDE_FILE)).ok()?;
    s.trim().parse::<usize>().ok().filter(|&n| n >= 1)
}

fn write_priority_override(dir: &std::path::Path, seg: usize) {
    let _ = std::fs::create_dir_all(dir);
    let _ = crate::atomic::write_atomic(
        &dir.join(PRIORITY_OVERRIDE_FILE),
        seg.to_string().as_bytes(),
        "tmp",
    );
}

fn clear_priority_override(dir: &std::path::Path) {
    let _ = std::fs::remove_file(dir.join(PRIORITY_OVERRIDE_FILE));
}

/// طلبُ الأولوية الحيّ من الحالة قبل كل مقطع (٤-ب): بقي للاختبارات وحدها بعد
/// نقل الكتابة الحصرية للأولوية إلى `priority.txt` (`F-P1-17`).
#[cfg(test)]
fn state_priority_request(st: &serde_json::Value) -> usize {
    st.get("running")
        .and_then(|r| r.get("page_priority"))
        .and_then(|v| v.as_u64())
        .or_else(|| {
            st.get("last")
                .and_then(|l| l.get("page_priority"))
                .and_then(|v| v.as_u64())
        })
        .unwrap_or(0) as usize
}

/// النقي القابل للاختبار داخل [`serve_page_audio_slice`]: قراءة الملف **كما
/// هو الآن** وتقطيعه بعلم الإنتاج. الملف الفارغ (موجود بلا بايتات) يُخدَم
/// بمقطع فارغ وعلم الإنتاج — لا خطأ: «قبل أول بايت» هو غياب المسار وحده.
fn serve_slice_from(
    path: &std::path::Path,
    produced: bool,
    offset: usize,
    len: usize,
) -> Result<serde_json::Value, String> {
    let (total, off, hex, at_end) =
        read_file_slice(path, offset, len).map_err(|e| format!("تعذر قراءة صوت الصفحة: {e}"))?;
    Ok(serde_json::json!({
        "total": total,
        "offset": off,
        "data": hex,
        "done": produced && at_end,
        "produced": produced,
    }))
}

/// الدفعة ب (المرحلة ٣): طلب أولوية من الصفحة — النقي القابل للاختبار.
fn apply_priority(
    st: &serde_json::Value,
    seg: usize,
) -> Result<(serde_json::Value, Vec<usize>), String> {
    let is_running = st.get("running").map(|r| !r.is_null()).unwrap_or(false);
    let has_audio = st
        .get("last")
        .and_then(|l| l.get("page_audio"))
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !has_audio && !is_running {
        return Err("لا يوجد صوت صفحة بعد لأولويته".to_string());
    }
    let n = st
        .get("running")
        .and_then(|r| r.get("page_segments"))
        .or_else(|| st.get("last").and_then(|l| l.get("page_segments")))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let mut q = crate::segqueue::SegmentQueue::new(n);
    q.prioritize_from(seg);
    let order = q.order().to_vec();
    let mut out = st.clone();
    if let Some(last) = out.get_mut("last").and_then(|v| v.as_object_mut()) {
        last.insert("page_priority".into(), serde_json::json!(seg));
    } else if let Some(run) = out.get_mut("running").and_then(|v| v.as_object_mut()) {
        run.insert("page_priority".into(), serde_json::json!(seg));
    }
    Ok((out, order))
}

/// اليد الحاملة للأولوية داخل `--native-host` (`F-P1-17`): تقرأ `bridge_state.json`
/// للتحقق فقط **ولا تكتبه أبداً** (التطبيق الرئيسي هو الكاتب الوحيد لـ`bridge_state.json`)،
/// وتكتب `priority.txt` ذرّياً عند `seg >= 1` وتمسحه عند `seg == 0`.
fn set_page_priority(seg: usize) -> Result<Vec<usize>, String> {
    let st = read_state();
    let (_next, order) = apply_priority(&st, seg)?;
    if seg >= 1 {
        write_priority_override(&page_audio_dir(), seg);
    } else {
        clear_priority_override(&page_audio_dir());
    }
    Ok(order)
}

/// Directory for compact in-page audio (NOT the user's folder — no clutter).
pub fn page_audio_dir() -> PathBuf {
    crate::paths::data_dir().join("page-audio")
}

/// Keep only `keep` inside the page-audio dir (best-effort): temp listens
/// vanish as soon as the next one completes (field #3).
fn sweep_page_audio_dir(dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        // Audit 2026-09-15 (٤.ب.٤): the sweep may only ever touch entries that
        // sit directly inside the page-audio dir. Unreachable by construction
        // (read_dir hands us nothing else) — kept so that it stays true.
        if !sweep_deletable(&p, dir, keep) {
            if p.parent() != Some(dir) {
                tracing::warn!(target: "bridge", "تخطي حذف خارج مجلد صوت الصفحة: {}", p.display());
            }
            continue;
        }
        let _ = std::fs::remove_file(&p);
    }
}

/// Pure predicate (unit-tested): an entry may be swept only when it sits
/// DIRECTLY inside `dir`, is not the file we are keeping, and is not a
/// step-unit final file (٤أ/٣: the player serves units during and after
/// the run; the next job's start clears them via `clear_page_units`).
fn sweep_deletable(entry: &Path, dir: &Path, keep: Option<&Path>) -> bool {
    let name = entry
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    entry.parent() == Some(dir)
        && Some(entry) != keep
        && parse_unit_file_name(name).is_none()
        && parse_clip_chunk_file_name(name).is_none()
        && name != crate::unit_sink::CLIP_CHUNKS_MANIFEST
        && name != PRIORITY_OVERRIDE_FILE
        && name != PAGE_UNITS_OWNER_FILE
}

/// دمج سريع لمقاطع `clip-chunk-XXXX.mp3` الجاهزة بلا إعادة ترميز عند اكتمال المهمّة.
fn try_concat_clip_chunks(o: &crate::pipeline::PipelineOutput, dir: &Path) -> Option<PageAudio> {
    let snap = crate::unit_sink::read_clip_chunks_manifest(dir)?;
    if snap.degraded.is_some()
        || snap.chunks.is_empty()
        || !snap.chunks.iter().all(|c| c.contiguous)
    {
        return None;
    }
    let parts: Vec<PathBuf> = snap
        .chunks
        .iter()
        .map(|c| dir.join(crate::unit_sink::clip_chunk_file_name(c.k)))
        .collect();
    if parts.iter().any(|p| !p.is_file()) {
        return None;
    }
    let stem = o
        .vocals
        .as_ref()
        .or(o.video.as_ref())
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".into());
    let stitched = dir.join(format!("{stem}_cut.mp3"));
    crate::media::concat_audio_files(&parts, &stitched, dir).ok()?;
    let full_secs = snap.chunks.last().map(|c| c.full_end).unwrap_or(0.0);
    let served_secs = crate::media::probe(&stitched)
        .map(|i| i.duration_secs)
        .unwrap_or_else(|_| crate::playermap::kept_sum(&snap.kept));
    let tol = crate::playermap::MAP_TOLERANCE_SECS.max(snap.chunks.len() as f64 * 0.06);
    let verified =
        crate::playermap::verified_map_with_tolerance(&snap.kept, served_secs, full_secs, tol);
    if verified.is_empty() && !crate::playermap::is_identity(&snap.kept, full_secs) {
        let _ = std::fs::remove_file(&stitched);
        return None;
    }
    Some(PageAudio {
        path: stitched,
        kept: verified,
    })
}

/// صوت الصفحة المُسلَّم للمشغّل + **خريطة الملف المُسلَّم نفسه**.
///
/// `kept` تصف **هذا الملف** لا غيره: فارغة ⇒ الملف كامل الطول (والمشغّل يعامل
/// الفراغ كهوية، `content.js:489`)، وغير فارغة ⇒ الملف مقصوص بهذه المقاطع
/// فعلاً. وهذا هو الثابت الذي يمنع «خريطة لا تصف ملفها» (م٦-ب).
struct PageAudio {
    path: PathBuf,
    kept: Vec<(f64, f64)>,
}

/// Page-audio for in-page watching: the vocals mp3 reused for audio jobs;
/// a compact mp3 extracted beside it for video jobs (the Clean MP4 is far
/// too heavy for 1MB native messages). None ⇒ watching unavailable — the
/// file pipeline itself is unaffected (graceful, warned).
///
/// **م٦-ب (مسار clip)**: ملف المستخدم يبقى كامل الطول في هذا المسار (وعد
/// `src/i18n.ts:22`: «لن يقطع الصمت»)، فتُقصّ **نسخة** منه هنا
/// ([`cut_page_audio`]) ويُسلَّم المقصوص؛ ومسار الأغنية كما كان (ملفّه مقصوص
/// أصلاً، وخريطته هي خريطة الملف نفسه).
fn ensure_page_audio(
    o: &crate::pipeline::PipelineOutput,
    dir: &Path,
    mode: Mode,
) -> Option<PageAudio> {
    if o.vocals.is_none() && o.video.is_none() {
        return None;
    }
    if matches!(mode, Mode::Clip) {
        if let Some(served) = try_concat_clip_chunks(o, dir) {
            sweep_page_audio_dir(dir, Some(&served.path));
            return Some(served);
        }
    }
    // (١) الملف كامل الطول الذي يُشتقّ منه صوت الصفحة — كما كان بالضبط.
    let (source, produced_in_dir) = if o.video.is_none() {
        (o.vocals.clone()?, false)
    } else {
        let video = o.video.as_ref()?;
        // Audit 2026-09-15 (٤.ب.٤): extract FIRST, sweep after. The old order
        // emptied the folder and only then produced the file, so a failed
        // extraction destroyed the page-audio it was about to need.
        match crate::media::extract_audio(video, "mp3", dir) {
            Ok(p) => (p, true),
            Err(e) => {
                tracing::warn!(target: "bridge", "تعذر استخراج صوت الصفحة ({e}) — المشاهدة داخل الصفحة غير متاحة");
                return None;
            }
        }
    };
    // (٢) مسار clip: ما يُسلَّم للمشغّل نسخة **مقصوصة**، وملف المستخدم لا يُمَس.
    if matches!(mode, Mode::Clip) && !o.page_kept.is_empty() {
        match cut_page_audio(&source, &o.page_kept, dir) {
            Some(served) => {
                sweep_page_audio_dir(dir, Some(&served.path));
                return Some(served);
            }
            // الفشل **آمن**: يُسلَّم الملف كامل الطول بلا خريطة ⇒ المشغّل يعامله
            // كهوية ويعمل كما عمل قبل م٦-ب (يفقد التخطّي ولا يفقد المزامنة).
            None => tracing::warn!(
                target: "bridge",
                "تعذّر قصّ صوت الصفحة — يُسلَّم كامل الطول بلا خريطة"
            ),
        }
    }
    let final_source = if source
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
    {
        let stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "page".into());
        let mp3_path = dir.join(format!("{stem}_page.mp3"));
        match crate::media::compress_audio(&source, &mp3_path, crate::unit_sink::PAGE_AUDIO_KBPS) {
            Ok(p) => {
                if source.parent() == Some(dir) {
                    let _ = std::fs::remove_file(&source);
                }
                sweep_page_audio_dir(dir, Some(&p));
                return Some(PageAudio {
                    path: p,
                    kept: o.kept_ranges.clone(),
                });
            }
            Err(e) => {
                tracing::warn!(
                    target: "bridge",
                    "تعذر ضغط صوت الصفحة إلى mp3 ({e}) — متابعة بالملف الأصلي"
                );
                source
            }
        }
    } else {
        source
    };
    if produced_in_dir {
        sweep_page_audio_dir(dir, Some(&final_source));
    }
    Some(PageAudio {
        path: final_source,
        kept: o.kept_ranges.clone(),
    })
}

/// قصّ **نسخة** من صوت الصفحة بمقاطع [`crate::pipeline::PipelineOutput::page_kept`]
/// وتسليم مسار mp3 جديد + خريطته **بعد التحقّق أنها تصف المقصوص**.
///
/// **ملف المصدر لا يُمَس إطلاقاً** (وقد يكون ملف المستخدم في مهمّة حفظ): الفكّ
/// إلى `wav` والقصّ والترميز إلى `mp3` كلها على مسارات جديدة داخل مجلد صوت
/// الصفحة، والوسائط تُنظَّف في كل مسار خروج.
///
/// `None` عند أي فشل (أداة غائبة · ملف غير مقروء · خريطة لا تصف المقصوص) —
/// والمستدعي يتراجع للملف كامل الطول.
fn cut_page_audio(source: &Path, kept: &[(f64, f64)], dir: &Path) -> Option<PageAudio> {
    let full_wav = match crate::media::extract_audio(source, "wav", dir) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(target: "bridge", "تعذّر فكّ صوت الصفحة للقصّ ({e})");
            return None;
        }
    };
    let result = cut_page_audio_inner(&full_wav, kept, dir);
    let _ = std::fs::remove_file(&full_wav);
    match result {
        Ok(served) => Some(served),
        Err(e) => {
            tracing::warn!(target: "bridge", "تعذّر قصّ صوت الصفحة ({e})");
            None
        }
    }
}

/// داخل [`cut_page_audio`]: يقرأ العيّنات (أو يتدفّق للملفات الطويلة > ~4 د)، يقصّ،
/// يكتب، يرمّز، ثم **يتحقّق** أن الخريطة تصف الملف المُسلَّم فعلاً ([`crate::playermap::verified_map`]).
fn cut_page_audio_inner(
    full_wav: &Path,
    kept: &[(f64, f64)],
    dir: &Path,
) -> Result<PageAudio, String> {
    let info = crate::separator::wav_stream_info(full_wav).map_err(|e| e.to_string())?;
    let sr = info.sample_rate;
    let total_frames = info.total_frames;
    if sr == 0 || total_frames == 0 {
        return Err("صوت الصفحة فارغ".into());
    }
    let full_secs = total_frames as f64 / sr as f64;
    let cfg = crate::silence::SilenceConfig::default();
    let ranges = crate::silence::ranges_from_secs(kept, sr);
    let stem = full_wav
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".into());
    let cut_wav = dir.join(format!("{stem}_cut.wav"));

    let served_secs = if total_frames <= crate::segments::STREAM_THRESHOLD_SAMPLES {
        let (mut l, mut r, _) =
            crate::separator::read_wav_stereo(full_wav).map_err(|e| e.to_string())?;
        crate::silence::cut_silence_with_ranges(&mut l, &mut r, sr, &cfg, &ranges);
        let secs = l.len() as f64 / sr as f64;
        crate::separator::write_wav_stereo_f32_pub(&cut_wav, &l, &r, sr)
            .map_err(|e| e.to_string())?;
        secs
    } else {
        let active_ranges: Vec<(usize, usize)> = if ranges.is_empty() {
            vec![(0, total_frames)]
        } else {
            ranges
                .iter()
                .filter_map(|&(a, b)| {
                    let s0 = a.min(total_frames);
                    let e0 = b.min(total_frames);
                    (e0 > s0).then_some((s0, e0))
                })
                .collect()
        };
        let apply_cuts = !ranges.is_empty();
        let fade = (cfg.fade_ms as usize * sr as usize / 1000).max(2);
        let block_frames = (sr as usize * 60).max(4096);
        let total_kept_frames: usize = active_ranges.iter().map(|(a, b)| b - a).sum();
        let mut writer = crate::separator::WavStreamWriter::create_stereo_f32(
            &cut_wav,
            sr,
            Some(total_kept_frames),
        )
        .map_err(|e| e.to_string())?;
        for (idx, &(a, b)) in active_ranges.iter().enumerate() {
            let range_len = b - a;
            let head = fade.min(range_len);
            let apply_in = apply_cuts && idx > 0;
            let apply_out = apply_cuts && idx + 1 < active_ranges.len();
            let mut off = 0usize;
            while off < range_len {
                let count = block_frames.min(range_len - off);
                let (mut l, mut r, _) = crate::separator::read_wav_range(full_wav, a + off, count)
                    .map_err(|e| e.to_string())?;
                crate::silence::apply_cut_fade(
                    &mut l, &mut r, off, range_len, apply_in, apply_out, head,
                );
                writer.write_chunk(&l, &r).map_err(|e| e.to_string())?;
                off += count;
            }
        }
        writer.finalize().map_err(|e| e.to_string())?;
        total_kept_frames as f64 / sr as f64
    };

    let encoded = crate::media::extract_audio(&cut_wav, "mp3", dir).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&cut_wav);
    let mp3 = encoded?;

    let verified = crate::playermap::verified_map(kept, served_secs, full_secs);
    if verified.is_empty() {
        let _ = std::fs::remove_file(&mp3);
        return Err("الخريطة لا تصف الملف المقصوص".into());
    }
    Ok(PageAudio {
        path: mp3,
        kept: verified,
    })
}

/// مدخلات حِمل `last` في كائن واحد: النداء بثمانية وسائط يخترق خطّ أساس clippy
/// (`too_many_arguments` ≤ 14 موضعاً **مُراجَعاً**، وهذا ليس منها).
struct LastJob<'a> {
    name: &'a str,
    seconds: f32,
    vocals: Option<&'a Path>,
    video: Option<&'a Path>,
    page_audio: Option<&'a Path>,
    /// خريطة **الملف المُسلَّم للصفحة** (فارغة ⇔ الملف كامل الطول).
    served_kept: &'a [(f64, f64)],
    mode: Mode,
    url: &'a str,
    /// إن انحدر إصدار الوحدات (٤أ/٣): سببٌ معلَن — والملف الكامل هو
    /// المُسلَّم. غيابه يعني أن الوحدات سلَّمت أو لم تُصدر أصلًا.
    page_units_degraded: Option<&'a str>,
    page_segments: usize,
}

/// حِمل `last` لمهمّة ناجحة — **دالّة نقيّة** (تُختبر وحدها، بلا I/O).
///
/// **عقد الإضافة (م٦-ب · `ARCHIVE/0.2.9PLAN.md` §٩-ب)**:
/// * `kept` — خريطة **الملف الذي يقدّمه التطبيق للصفحة** (`page_audio`).
///   ومعناها محفوظ: خريطة **قصّ وقع في ذلك الملف فعلاً** — ولا تُرسل أبداً
///   خريطة كتم على ملف كامل الطول (وهو الثابت المؤسِّس في
///   `scripts/check-extension-sync.cjs` §٢: «الخريطة مسطّحة داخل الفجوة»).
/// * `page_kept` — **حقل جديد**: خريطة صوت الصفحة في مسار `clip` (فارغ في مسار
///   الأغنية، لأن صوت الصفحة هناك هو الملف المُسلَّم نفسه وخريطته `kept`).
/// * `mode` — **حقل جديد**: `"song"` أو `"clip"`، لأن
///   `checkStatusForCurrentVideo` (`content.js:1243-1267`) يقرأ `last.kept`
///   **بلا تمييز**؛ وبلا `mode` يخلط المشغّل خريطة أغنية بخريطة clip.
///
/// **التقادم (تراكمي)**: «تطبيق جديد + إضافة قديمة» ⇒ الإضافة تقرأ `kept`
/// فتعمل كما عملت؛ و«إضافة جديدة + تطبيق قديم» ⇒ `mode`/`page_kept` غائبان
/// فترجع الإضافة إلى `kept`. **وتغيير معنى حقل قائم مستقبلاً يقتضي
/// `state_version`** في هذه الحالة — لا مجرّد حقل جديد.
fn last_ok_payload(job: &LastJob<'_>) -> serde_json::Value {
    let LastJob {
        name,
        seconds,
        vocals,
        video,
        page_audio,
        served_kept,
        mode,
        url,
        page_units_degraded,
        page_segments,
    } = *job;
    serde_json::json!({
        "name": name,
        "ok": true,
        "seconds": seconds,
        "vocals": vocals.map(|p| p.to_string_lossy().into_owned()),
        "video": video.map(|p| p.to_string_lossy().into_owned()),
        "page_audio": page_audio.map(|p| p.to_string_lossy().into_owned()),
        // الدفعة ب: علم اكتمال الإنتاج لصوت الصفحة — المسار التدريجي (المرحلة
        // ٤، غير مشحونة) يكتب `false` مبكراً ويقلبه هنا؛ حتى ذلك الحين كل
        // ملف يُسجَّل مكتمل فتظل خدمة الشرائح كما كانت (توافق خلفي).
        "page_audio_done": true,
        "page_segments": page_segments,
        "kept": served_kept,
        // خريطة مسار clip وحدها: في مسار الأغنية يصف `kept` صوت الصفحة أصلاً.
        "page_kept": if matches!(mode, Mode::Clip) { served_kept.to_vec() } else { Vec::new() },
        "mode": mode,
        // The requesting page URL: the extension matches completions by video
        // identity (output names derive from titles, not ids — name-matching
        // would misfire). Old states lack it: None.
        "url": url,
        // حقل جديد (٤أ/٣): سبب انحدار إصدار الوحدات إن حصل. توافق خلفي:
        // القارئ القديم يتجاهل ما لا يعرفه، والغياب = لا انحدار.
        "page_units_degraded": page_units_degraded,
    })
}

/// Pure predicate (unit-tested): remove the auto-downloaded source only when
/// it lives in our managed download folder AND at least one real output
/// exists AND no output IS the source.
/// P2: shared literally with the GUI download path (lib.rs) — one rule.
pub(crate) fn should_remove_bridge_source(
    source: &Path,
    out_dir: &Path,
    outputs: &[PathBuf],
) -> bool {
    if source.parent() != Some(out_dir) {
        return false;
    }
    let mut live = false;
    for o in outputs {
        if o == source {
            return false;
        }
        if o.is_file() {
            live = true;
        }
    }
    live
}

/// GUI-initiated cancel of a browser job (functional gap: the desktop UI
/// could never cancel one). Writes the same atomic cancel file the native
/// host writes for `type: cancel`, so the running worker drains and stops.
pub fn cancel_via_gui() -> Result<(), String> {
    let dir = requests_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("cancel_{nanos:x}.json"));
    let body = serde_json::to_vec(&serde_json::json!({ "type": "cancel" })).unwrap_or_default();
    // و-٦: نفس بروتوكول الكتابة في كل مكان (tmp + sync_all + rename).
    crate::atomic::write_atomic(&path, &body, "tmp").map_err(|e| e.to_string())?;
    Ok(())
}

/// If no main GUI instance is running, start one (hidden) so the request is
/// picked up; if it IS running, its bridge_loop sees the request file anyway.
/// Stdio is nulled so the child never inherits (and holds open) the native
/// messaging stdout pipe to the browser.
fn spawn_main_app() {
    if app_already_running() {
        return; // no duplicate windows — the running instance handles it
    }
    if let Ok(exe) = std::env::current_exe() {
        use std::process::Stdio;
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new(exe)
                .arg("--hidden-start")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x00000008) // DETACHED_PROCESS
                .spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::process::Command::new(exe)
                .arg("--hidden-start")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
}

/// Probe (without keeping) the single-instance lock: true when a GUI
/// instance is already alive.
fn app_already_running() -> bool {
    use std::net::TcpStream;
    TcpStream::connect("127.0.0.1:48765").is_ok()
}

// ─────────────────────────────────────────────────────────────────────
// Request pickup inside the RUNNING app
// ─────────────────────────────────────────────────────────────────────

/// Grace window for the cold-start race: request files newer than this are
/// treated as "may have woken us up" and survive the startup cleanup.
const COLD_START_GRACE_SECS: u64 = 120;

/// Remove stale request files, keeping anything fresh enough to have
/// triggered this very boot (cold start via the native host).
fn clear_stale_requests(dir: &Path, now: std::time::SystemTime, grace_secs: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        // A file from the future (clock skew) or unreadable mtime is kept:
        // deleting what we cannot date caused real request loss in tests.
        let fresh = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .map(|t| {
                now.duration_since(t)
                    .map(|age| age.as_secs() < grace_secs)
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        if !fresh {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Shared dispatch context: the watcher thread files requests here, the
/// worker thread drains them. Extracted from the `bridge_loop` closure so it
/// is unit-testable (audit 2026-09-03).
struct DispatchCtx {
    job_tx: mpsc::Sender<Job>,
    job_rx: Arc<Mutex<mpsc::Receiver<Job>>>,
    pending: Arc<AtomicUsize>,
}

/// A queued browser request: full-save (default) or temp watch-listen
/// (field #3 — audio only, temp dir, swept; never saved to the user folder).
/// `mode` carries an explicit choice from the browser popup, so the user can
/// pick أغنية/مقطوعة per request instead of inheriting the watch-folder
/// setting. Absent (old clients) keeps the previous behaviour exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    url: String,
    watch: bool,
    mode: Option<Mode>,
}

/// Pure watch parse (unit-tested). **الوجهة المؤقّتة تُؤخذ من طريقين لا من
/// الوضع وحده**:
/// * `mode: "watch"` — العميل القديم (عقد قائم، يُحفظ كما هو)،
/// * `watch: true` — **علم صريح لزرّ المشاهدة** (قرار المالك 2026-09-23: «يُعاد
///   المسار المؤقّت لزرّ المشاهدة، ويبقى الحفظ للأوضاع الصريحة») — لأن جعل
///   `mode` وحدها تحمل الأمر جعل **ناتجاً يتراكم لكل مشاهدة** في
///   `~/Videos/HaramLite` بلا كنس.
///
/// **والعلم لا يُخلط بـ`mode`**: `mode` يبقى لاختيار `song|clip` (‏[`job_mode_of`])،
/// وهذا العلم للوجهة وحدها — فطلب `{mode:"song", watch:true}` مشاهدةٌ بوضع أغنية.
/// والغياب/الفُساد/`false` ⇒ حفظٌ كامل (فالاتجاهان متوافقان).
fn job_watch_of(msg: &serde_json::Value) -> bool {
    msg.get("mode").and_then(|v| v.as_str()) == Some("watch")
        || msg.get("watch").and_then(|v| v.as_bool()) == Some(true)
}

/// **وجهة ناتج الطلب** — دالّة صريحة لتُقاس **الوجهة** لا العلم وحده (كانت
/// `if watch { … } else { … }` مدفونةً داخل `handle_request` فلا سبيل لقياسها):
/// المشاهدة ⇒ مجلد الصوت المؤقّت المُدار (`page-audio`، يُكنس عند كل اكتمال فلا
/// يتراكم شيء في مجلد المستخدم)، وغيرها ⇒ مجلد الحفظ.
fn job_out_dir(watch: bool) -> PathBuf {
    if watch {
        page_audio_dir()
    } else {
        dirs::video_dir().unwrap_or_default().join("HaramLite")
    }
}

/// Pure per-request mode (unit-tested): the popup sends `song` or `clip`;
/// anything else — absent, `watch`, garbage, a number — means "no opinion" and
/// the host falls back to the watch-folder setting as before.
fn job_mode_of(msg: &serde_json::Value) -> Option<Mode> {
    match msg.get("mode").and_then(|v| v.as_str()) {
        Some("song") => Some(Mode::Song),
        Some("clip") => Some(Mode::Clip),
        _ => None,
    }
}

/// File one request off disk and route it. The file is removed as soon as its
/// bytes are in hand, on EVERY path — a poison (duplicate/empty/garbage) file
/// must never survive to be re-dispatched by the 5s sweep forever.
fn dispatch_file(path: &Path, ctx: &DispatchCtx) {
    if path.extension().and_then(|e| e.to_str()) != Some("json") {
        return;
    }
    // Unreadable (transient lock/half-rename): keep for the next sweep.
    let Ok(data) = std::fs::read_to_string(path) else {
        return;
    };
    // Bytes in hand: never re-dispatch, whatever follows.
    let _ = std::fs::remove_file(path);
    if data.trim().is_empty() {
        return;
    }
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(&data) else {
        return;
    };
    let t = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match t {
        "cancel" => {
            // `F-P1-13c`: رفع جيل الإلغاء وإلغاء كل مهام `"bridge"` المسجّلة في
            // `slots` (بما يضبط `CancelToken` ويقتل شجرة `yt-dlp`/`ffmpeg` فوراً).
            CANCEL_EPOCH.fetch_add(1, Ordering::SeqCst);
            for j in slots::active_jobs() {
                if j.label == "bridge" {
                    slots::cancel_job(j.id);
                }
            }
            // Drain the queue: "cancel" must stop EVERYTHING queued, not
            // just the current item — otherwise the worker grabs the next
            // URL at once and starts another 20-minute job.
            // **ب5 (0.3.0)**: الروابط المُفرَّغة تُجمع و**تُنسى** — كانت تبقى
            // في مجموعة الجلسة (`SEEN`) فإعادةُ إرسالها بعد الإلغاء تردّ
            // `duplicate_link` كذباً: طلبٌ ألغاه المستخدم لم يُعالَج قط.
            // (والمهمّة الجارية تنسى رابطها في مسار فشلها القائم — الإلغاء
            // يهبط `Err(cancelled)` في `handle_request` فالنداء القائم يكفي.)
            let drained: Vec<String> = {
                let guard = ctx.job_rx.lock().unwrap_or_else(|p| p.into_inner());
                let mut urls = Vec::new();
                while let Ok(job) = guard.try_recv() {
                    urls.push(job.url);
                }
                urls
            };
            for url in &drained {
                forget_seen(url);
            }
            ctx.pending.store(0, Ordering::SeqCst);
            tracing::warn!(
                target: "bridge",
                "أُرسل أمر الإلغاء — توقف العمل الجاري وفُرّغ الطابور ({}) ونُسيت روابطه",
                drained.len()
            );
            write_state(&serde_json::json!({
                "running": null,
                "queue": 0,
                "last": err_last(E_CANCELLED_BY_USER, "—", "أُلغيت المعالجة من قبل المستخدم")
            }));
        }
        "link" => {
            let Some(url) = msg
                .get("url")
                .and_then(|v| v.as_str())
                .and_then(link_url_of)
                .map(str::to_string)
            else {
                tracing::warn!(target: "bridge", "تخطي طلب برابط غير صالح المخطط أو فارغ");
                return;
            };
            if seen_before(&url) {
                // `F-P1-16`: عند وجود مهمة نشطة (`running.is_some()`), لا نمسح
                // `running` ولا نكتب `E_DUPLICATE_LINK` في `last` حتى لا ينقلب
                // `watch_media_disallowed` على مشاهدة جارية.
                let running_active = read_state()
                    .get("running")
                    .map(|r| !r.is_null())
                    .unwrap_or(false);
                tracing::warn!(
                    target: "bridge",
                    "طلب مكرر لنفس الرابط — تخطي (مهمة جارية: {running_active}): {url}"
                );
                if !running_active {
                    write_state(&serde_json::json!({
                        "running": null,
                        "last": err_last(E_DUPLICATE_LINK, &url, "هذا الرابط طُلب من قبل في هذه الجلسة — تخطي المكرر")
                    }));
                }
                return;
            }
            ctx.pending.fetch_add(1, Ordering::SeqCst);
            let _ = ctx.job_tx.send(Job {
                url,
                watch: job_watch_of(&msg),
                mode: job_mode_of(&msg),
            });
        }
        "log" => {
            // §٢-١ (ج-٣-تحوّل): مذكرة سجل من الصفحة تصل السجل المرئي (target
            // "frontend" — طبقة الذاكرة تدفعها للواجهة كبقية الأسطر). المستوى
            // والقصّ محسومان في `log_note_of` النقية؛ والغريب/الفارغ لا ملفاً
            // له أصلاً (المضيف يردّ bad_input قبل الكتابة).
            if let Some((level, message)) = log_note_of(&msg) {
                crate::logging::push_line(&level, &message);
            }
        }
        _ => {}
    }
}

pub fn init(app: tauri::AppHandle, settings: Arc<Mutex<Settings>>) {
    let dir = requests_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        tracing::warn!(target: "bridge", "تعذر إنشاء مجلد الطلبات");
        return;
    }
    // Browser requests are ephemeral: drop anything left over from a previous
    // session (stale clicks must not resume processing after a restart).
    // Audit 2026-09-03: a cold start TRIGGERED by a fresh request (the native
    // host writes req_*.json THEN spawns us hidden) must not delete the very
    // file that woke us — keep anything fresher than the grace window.
    clear_stale_requests(&dir, std::time::SystemTime::now(), COLD_START_GRACE_SECS);
    // and reset the live state so the panel never shows a dead job.
    // **ج-٥**: `last` (خريطة إكمال سابقة) لا يُفرَغ — المهمة الميتة هي
    // `running` وحدها؛ والخريطة تصف ملفًا اكتمل، والصفحة تطابقه بعنوانه
    // فلا بابًا يُفتح لغير فيديوه، وتُستبدل بأول إكمال قادم.
    let prev_last = read_state()
        .get("last")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    write_state(&serde_json::json!({ "running": null, "queue": 0, "last": prev_last }));
    std::thread::Builder::new()
        .name("bridge".into())
        .spawn(move || bridge_loop(app, settings, dir))
        .ok();
}

fn bridge_loop(app: tauri::AppHandle, settings: Arc<Mutex<Settings>>, dir: PathBuf) {
    // ── worker thread: processes link requests SEQUENTIALLY ──
    // (the watcher loop below must never block on a 20-minute job, or
    // cancel requests would queue up behind it and never fire)
    let (job_tx, job_rx) = mpsc::channel::<Job>(); // queued requests
                                                   // Shared receiver so the watcher thread can DRAIN the queue on cancel.
                                                   // A plain owned Receiver sits blocked inside the worker's recv() and
                                                   // cannot be drained from anywhere else.
    let job_rx = Arc::new(Mutex::new(job_rx));
    let pending = Arc::new(AtomicUsize::new(0));
    let ctx = DispatchCtx {
        job_tx,
        job_rx: job_rx.clone(),
        pending: pending.clone(),
    };
    {
        let worker_app = app.clone();
        let worker_settings = settings.clone();
        let worker_pending = pending.clone();
        let worker_rx = job_rx.clone();
        std::thread::Builder::new()
            .name("bridge-worker".into())
            .spawn(move || loop {
                // Hold the lock only around a short recv_timeout so the
                // cancel branch can grab the same mutex to drain the queue.
                let (job, cancel_epoch) = {
                    let guard = worker_rx.lock().unwrap_or_else(|p| p.into_inner());
                    match guard.recv_timeout(Duration::from_millis(200)) {
                        Ok(job) => (Some(job), CANCEL_EPOCH.load(Ordering::SeqCst)),
                        Err(mpsc::RecvTimeoutError::Timeout) => (None, 0),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                };
                if let Some(job) = job {
                    // Audit 2026-09-03: a panic inside one job (e.g. a NaN
                    // sample tripping DSP) must not kill this thread forever
                    // and wedge every later request — survive it loudly.
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        handle_request(
                            &worker_app,
                            &worker_settings,
                            &job.url,
                            job.watch,
                            job.mode,
                            &worker_pending,
                            cancel_epoch,
                        );
                    }));
                    if r.is_err() {
                        tracing::error!(target: "bridge", "نجا العامل من عطل في مهمة — راجع سجل الانهيار؛ الطابور مستمر");
                        forget_seen(&job.url);
                        worker_pending
                            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                                Some(v.saturating_sub(1))
                            })
                            .ok();
                        write_state(&serde_json::json!({
                            "running": null,
                            "queue": 0,
                            "last": err_last(E_INTERNAL, &job.url, "عطل داخلي — أعد المحاولة")
                        }));
                    }
                }
            })
            .ok();
    }

    // ── watcher loop: dispatch requests, handle cancel IMMEDIATELY ──
    let (file_tx, file_rx) = mpsc::channel::<PathBuf>();
    let ftx = file_tx.clone();
    let install = move || {
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                if ev.kind.is_create() {
                    for p in ev.paths {
                        let _ = ftx.send(p);
                    }
                }
            }
        })
        .map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>)
        .map_err(|e| e.to_string())
    };
    bridge_watcher_loop(&dir, &ctx, file_rx, install(), Duration::from_secs(5));
}

/// حلقة التقاط طلبات الجسر — والمراقب **خيط اختباري** (ب1): التثبيت يُمرَّر
/// نتيجته (`Ok` مراقب حيّ أو `Err` سبب) فتُحقن كلتا العقبتين في القياس.
///
/// **ب1 (0.3.0) — والعلة المقيسة**: كان فشلُ إنشاء المراقب أو تسجيله على
/// مجلد الطلبات يعود من الدالة مبكراً (`return` في الموضعين) — فحلقة
/// الالتقاط نفسها لا تنشأ والمسح الدوري الخمسي (شبكة الأحداث المفقودة من
/// نمط OneDrive/مضاد الفيروسات) لا يعمل أبداً ⇒ **كل طلب من المتصفح يُفقد
/// صامتاً حتى إقلاع تالٍ**. الآن: فشلٌ في المراقب ⇒ تحذير مُسمّى **ودخول
/// الحلقة** — كل فجوة مهلة هي مسحٌ للمجلد يلتقط ما فات الحدث.
fn bridge_watcher_loop(
    dir: &Path,
    ctx: &DispatchCtx,
    file_rx: mpsc::Receiver<PathBuf>,
    install: Result<Box<dyn notify::Watcher + Send>, String>,
    sweep_every: Duration,
) {
    // المراقب الحيّ يُمسَك هنا حتى نهاية الحلقة — عمرُه عمرُ الحلقة، وإسقاطه
    // في فرع الخطأ كان يُنهي قناة الإشعار صامتاً (حاملُ المرسل الداخلي).
    let _live_watcher: Option<Box<dyn notify::Watcher + Send>> = match install {
        Ok(mut watcher) => {
            if let Err(e) = watcher.watch(dir, notify::RecursiveMode::NonRecursive) {
                tracing::warn!(
                    target: "bridge",
                    "فشل تسجيل مراقبة مجلد الطلبات ({e}) — الالتقاط بالمسح الدوري كل {:?}",
                    sweep_every
                );
            }
            Some(watcher)
        }
        Err(e) => {
            tracing::warn!(
                target: "bridge",
                "فشل إنشاء مراقب الطلبات ({e}) — الالتقاط بالمسح الدوري كل {:?}",
                sweep_every
            );
            None
        }
    };

    loop {
        match file_rx.recv_timeout(sweep_every) {
            Ok(p) => dispatch_file(&p, ctx),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // safety net for missed events (OneDrive/AV-style drops) —
                // وب1: هو أيضًا شبكة المراقب الفاشل كله.
                if let Ok(entries) = std::fs::read_dir(dir) {
                    for e in entries.flatten() {
                        dispatch_file(&e.path(), ctx);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// ONE shared dedup set for the whole process (module-level so both
/// `seen_before` and `forget_seen` see the same data).
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Session-scoped duplicate guard: repeated clicks on the same video must
/// not re-download and re-process it (the user's 5 clicks → 5×20 minutes).
fn seen_before(url: &str) -> bool {
    let mut guard = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    !set.insert(url.to_string())
}

/// Audit: a FAILED request must be retryable in the same session — remove
/// its URL from the dedup set (download errors, cancels, processing errors).
fn forget_seen(url: &str) {
    let mut guard = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(set) = guard.as_mut() {
        set.remove(url);
    }
}

fn handle_request(
    app: &tauri::AppHandle,
    settings: &Arc<Mutex<Settings>>,
    url: &str,
    watch: bool,
    mode_choice: Option<Mode>,
    pending: &Arc<AtomicUsize>,
    cancel_epoch: u64,
) {
    use tauri::Emitter;

    tracing::info!(target: "bridge", "طلب من المتصفح: {url}");
    // `F-P1-13c`: تسجيل المهمّة مبكّراً في `slots` برمز إلغاء مستقل (بلا تصفير
    // علم عام قد يبتلع إلغاءً سبق بدء المهمّة).
    let early_job = slots::register_early("bridge", Some(url));
    if CANCEL_EPOCH.load(Ordering::SeqCst) != cancel_epoch {
        slots::cancel_job(early_job.id());
    }
    let job_token = early_job.token();
    let dl_cancel = early_job.cancel_flag();

    let (s, notify_enabled) = {
        let s = settings.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let n = s.notify;
        (s, n)
    };

    if !s.bridge_enabled {
        tracing::info!(
            target: "bridge",
            "رُفض طلب المتصفح لأن التكامل موقوف في الإعدادات: {url}"
        );
        forget_seen(url);
        write_state(&serde_json::json!({
            "running": null,
            "queue": 0,
            "last": err_last(
                E_BRIDGE_DISABLED,
                url,
                "التكامل مع المتصفح موقوف في إعدادات HaramLite",
            )
        }));
        pending
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some(v.saturating_sub(1))
            })
            .ok();
        return;
    }

    // Field #3: temp watch-listens process audio-only inside the managed
    // page-audio dir — nothing is ever saved to the user folder, and each
    // completion sweeps the previous temp (deleted when no longer wanted).
    // الوجهة في دالّة صريحة (`job_out_dir`) لتُقاس بالاختبار لا بالقراءة.
    let out_dir = job_out_dir(watch);
    let url_label = url.to_string();
    let name_label = url_label.clone();
    // الوضع الفعّال يُحسم **مرة واحدة** من اختيار الصفحة أو الإعداد (كان محسوباً
    // داخل فرع النجاح أدناه) — وهو ما يُكتب في `running.mode` فيقرأه باب
    // ج-٣-تحوّل فلا يفتح جلسة وحدات لمهمّة `clip` (بلا وحدات عمداً — م٦-ب).
    let eff_mode = mode_choice.unwrap_or(if s.watch_mode == "clip" {
        Mode::Clip
    } else {
        Mode::Song
    });
    let queued = pending.load(Ordering::SeqCst).saturating_sub(1);
    // **ج-٥ (مُقاس حيًّا 2026-11-05)**: كانت كل كتابة حالة أثناء المهمة تُفرغ
    // `last` — فبابُ المشاهدة (الذي يطابق `last.url` بصفحة المتصفح) يُغلق على
    // إعادة معالجة فيديو مكتملٍ سابقًا رغم أن خريطة الإكمال السابق لا تزال
    // **صالحة** (الشبكة والنموذج نفساهما)، وظهر للمالك «يقسم ولا يشغل»:
    // توست «ابنِ الخريطة أولاً» بينما الوحدات تُنتج بنشاط (373 وحدة قياسًا).
    // الحفاظ على آخر خريطة مكتملة أثناء المهمة هو الترتكيز: الإكمال يستبدلها
    // بنتيجة المهمة، والفشل يكتب err_last، ومطابقة `sameVideo` في الصفحة
    // تبقى الحارس — خريطة فيديو آخر لا تفتح بابًا لغير صفحته.
    let prev_last = read_state()
        .get("last")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    write_state(&serde_json::json!({
        "running": running_payload(&name_label, "download", 0.0, &url_label, watch, eff_mode),
        "queue": queued,
        "last": prev_last.clone()
    }));
    // Functional gap: external jobs were invisible to the desktop UI —
    // announce the start so the unified jobs feed can track it.
    let _ = app.emit(
        "bridge-start",
        serde_json::json!({ "name": name_label, "queue": queued }),
    );

    let early_job_id = early_job.id();
    let dl_progress = |p: f32| {
        let _ = app.emit(
            "dl-progress",
            serde_json::json!({ "pct": p.clamp(0.0, 1.0), "source": "bridge", "jobId": early_job_id }),
        );
        write_state_throttled(&serde_json::json!({
            "running": running_payload(&name_label, "download", p.clamp(0.0, 1.0), &url_label, watch, eff_mode),
            "queue": queued,
            "last": prev_last.clone()
        }));
        !job_token.is_cancelled()
    };
    if watch {
        tracing::info!(target: "bridge", "watch-temp request: audio-only into {}", out_dir.display());
    }
    // بداية أي مهمّة جديدة (مشاهدة أم حفظ): أفرغ بقايا page-audio والأولوية فوراً قبل التنزيل
    // حتى لا يرث الفيديو الجديد وحداتٍ أو وسائط أو أولوية من فيديو سابق أثناء التنزيل أو الحفظ.
    reset_page_audio_for_job(&page_audio_dir(), &url_label, watch);
    clear_priority_override(&page_audio_dir());
    let downloaded = if watch {
        crate::yt_dlp::download_audio(
            url,
            &out_dir,
            &dl_progress,
            &dl_cancel,
            crate::yt_dlp::Source::Local,
        )
    } else {
        crate::yt_dlp::download_media(
            url,
            &out_dir,
            &dl_progress,
            &dl_cancel,
            crate::yt_dlp::Source::Local,
        )
    };
    match downloaded {
        Ok(file) => {
            // The popup's explicit choice wins; without one the request keeps the old
            // behaviour (watch-folder setting) so older clients are unaffected.
            // (ج-٣-تحوّل: الحسم نفسه أعلى الدالة — `eff_mode` — فالمصدر واحد.)
            let mode = eff_mode;
            let file_label = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            write_state(&serde_json::json!({
                "running": running_payload(&file_label, "normalize", 0.0, &url_label, watch, eff_mode),
                "queue": queued,
                "last": prev_last.clone()
            }));
            if watch {
                // بداية مهمّة مشاهدة جديدة: وحدات المهمّة السابقة لا تصف
                // صوتها (ثابت «الوحدات/الخريطة تصف الملف المُسلَّم») ⇒ تُفرَغ مع تثبيت المالك.
                clear_page_units(&page_audio_dir());
                write_page_units_owner(&page_audio_dir(), &url_label);
            }
            let pa_dir = page_audio_dir();
            let units_enabled = watch;
            let unit_encoder = crate::unit_sink::ProductionUnitEncoder {
                dir: pa_dir.clone(),
                sr: 44_100, // معدّل العمل الذي عُرِّفت عليه شبكة demix كلّها
            };
            let units = crate::unit_sink::UnitSink::new(crate::segments::DEMIX_STEP, unit_encoder);
            let units_reader = units.reader();

            let clip_encoder = crate::unit_sink::ProductionClipChunkEncoder {
                dir: pa_dir.clone(),
            };
            let clip_chunks = crate::unit_sink::AsyncClipChunkSink::new(
                clip_encoder,
                Some(pa_dir.join(crate::unit_sink::CLIP_CHUNKS_MANIFEST)),
            );
            let clip_reader = clip_chunks.reader();

            let priority_dir = pa_dir.clone();
            let priority_reader = move || read_priority_override(&priority_dir).unwrap_or(0);
            let active_sink: Option<&dyn crate::separator::SegmentSink> = if units_enabled {
                match mode {
                    Mode::Song => Some(&units),
                    Mode::Clip => Some(&clip_chunks),
                }
            } else {
                None
            };
            // `F-P1-13c`: نقل نفس التسجيل المبكر إلى الفصل (لا مهمتان ولا رمز ثانٍ).
            early_job.set_path(&file.to_string_lossy());
            let res = slots::run_separation_registered(
                early_job,
                &file,
                &out_dir,
                slots::SeparateOptions {
                    mode,
                    kind: if watch {
                        OutKind::Audio {
                            fmt: if matches!(mode, Mode::Clip) {
                                crate::pipeline::OutFormat::Wav
                            } else {
                                crate::pipeline::OutFormat::Mp3
                            },
                        }
                    } else {
                        OutKind::Video { max_height: None }
                    },
                    keep_instrumental: if watch { false } else { s.keep_instrumental },
                    keep_vocals: true,
                    use_cuda: s.cuda,
                },
                slots::SeparateHooks {
                    progress: &|p| {
                        let _ = app.emit(
                            "sep-progress",
                            serde_json::json!({ "pct": p.clamp(0.0, 1.0), "source": "bridge", "jobId": early_job_id }),
                        );
                        !job_token.is_cancelled()
                    },
                    stage: &|stage, p| {
                        write_state_throttled(&serde_json::json!({
                            "running": running_payload(&file_label, stage, p.clamp(0.0, 1.0), &url_label, watch, eff_mode),
                            "queue": queued,
                            "last": prev_last.clone()
                        }));
                    },
                    sink: active_sink,
                    priority: if units_enabled {
                        Some(&priority_reader as &dyn Fn() -> usize)
                    } else {
                        None
                    },
                },
            );
            if units_enabled {
                match mode {
                    Mode::Song => units.finish(),
                    Mode::Clip => clip_chunks.mark_done(),
                }
            }
            let units_degraded = if matches!(mode, Mode::Clip) {
                clip_reader.lock().expect("قفل لقطة clip").degraded.clone()
            } else {
                units_reader
                    .lock()
                    .expect("قفل لقطة الوحدات")
                    .degraded
                    .clone()
            };
            if let Some(reason) = &units_degraded {
                // الانحدار مُعلَن لا مُقنَّع: توقّفت الوحدات وسُلِّم الملف الكامل.
                tracing::warn!(
                    target: "bridge",
                    "أُنحدر إصدار وحدات الخطوة وسُلِّم الملف الكامل: {reason}"
                );
            }
            match res {
                Ok(o) => {
                    // name the FINISHED OUTPUT (not the downloaded input) so the
                    // completion card/toast never points the user at the wrong file
                    let out_name = o
                        .video
                        .as_ref()
                        .or(o.vocals.as_ref())
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file_label.clone());
                    tracing::info!(target: "bridge", "اكتمل طلب المتصفح: {} في {:.1}s", out_name, o.seconds);
                    // Functional gap: a finished URL stayed in SEEN forever,
                    // so an intentional re-send in the same session was
                    // silently skipped. Dedup now only guards the
                    // running/queued window.
                    forget_seen(url);
                    // In-page watching surface: compact page-audio + the map of
                    // THAT file (the page maps its clock through it so the
                    // filtered audio stays in sync with the page video). مسار
                    // clip يُسلِّم نسخة مقصوصة من صوت الصفحة — وملف المستخدم
                    // يبقى كامل الطول.
                    let page = ensure_page_audio(&o, &page_audio_dir(), mode);
                    if watch {
                        // Temp listens must not accumulate: keep only this job's file.
                        sweep_page_audio_dir(
                            &page_audio_dir(),
                            page.as_ref().map(|p| p.path.as_path()),
                        );
                    }
                    let served_kept: &[(f64, f64)] =
                        page.as_ref().map(|p| p.kept.as_slice()).unwrap_or(&[]);
                    let page_segments = if o.seconds.is_finite() && o.seconds > 0.0 {
                        let chunk_secs = (crate::segments::STREAM_CHUNK_STEPS
                            * crate::segments::DEMIX_STEP)
                            as f32
                            / 44_100.0f32;
                        ((o.seconds / chunk_secs).ceil() as usize).max(1)
                    } else {
                        0
                    };
                    write_state(&serde_json::json!({
                        "running": null,
                        "queue": 0,
                        "last": last_ok_payload(&LastJob {
                            name: &out_name,
                            seconds: o.seconds,
                            vocals: o.vocals.as_deref(),
                            video: o.video.as_deref(),
                            page_audio: page.as_ref().map(|p| p.path.as_path()),
                            served_kept,
                            mode,
                            url,
                            page_units_degraded: units_degraded.as_deref(),
                            page_segments,
                        })
                    }));
                    let _ = app.emit(
                        "bridge-done",
                        serde_json::json!({ "name": out_name, "ok": true, "seconds": o.seconds }),
                    );
                    if notify_enabled {
                        use tauri_plugin_notification::NotificationExt;
                        let _ = app
                            .notification()
                            .builder()
                            .title("اكتمل طلب المتصفح")
                            .body(&out_name)
                            .show();
                    }
                    // The downloaded source was app-fetched cache, not user
                    // data — drop it now that real outputs exist (it used to
                    // pile up next to every processed video forever).
                    let mut outs: Vec<PathBuf> = Vec::new();
                    for p in [&o.vocals, &o.instrumental, &o.video].into_iter().flatten() {
                        outs.push(p.clone());
                    }
                    if should_remove_bridge_source(&file, &out_dir, &outs) {
                        match std::fs::remove_file(&file) {
                            Ok(()) => {
                                tracing::info!(target: "bridge", "حُذف المصدر المؤقت بعد نجاح المعالجة: {}", file.display())
                            }
                            // Watch-temp jobs run the sweep a few lines above, which
                            // already deleted this file (page-audio holds one file
                            // only) — a second delete is not an error, and warning
                            // about it was pure log noise on every watch job
                            // (field report, 2026-09-11).
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                tracing::debug!(target: "bridge", "المصدر المؤقت مُنظَّف مسبقاً: {}", file.display())
                            }
                            Err(e) => {
                                tracing::warn!(target: "bridge", "تعذر حذف المصدر المؤقت {}: {e}", file.display())
                            }
                        }
                    }
                }
                Err(e) => {
                    let cancelled = job_token.is_cancelled()
                        || e == crate::pipeline::CANCELLED_BY_USER
                        || e == crate::proc::CANCELLED;
                    tracing::warn!(target: "bridge", "فشل طلب المتصفح: {}: {e}", file_label);
                    if watch {
                        reset_page_audio_for_job(&page_audio_dir(), &url_label, false);
                    }
                    clear_priority_override(&page_audio_dir());
                    // Audit: a failed job must be retryable in this session
                    forget_seen(url);
                    let last_payload = if cancelled {
                        err_last(
                            E_CANCELLED_BY_USER,
                            &file_label,
                            "أُلغيت المعالجة من قبل المستخدم",
                        )
                    } else {
                        err_last(E_ENGINE, &file_label, &e.to_string())
                    };
                    write_state(&serde_json::json!({
                        "running": null,
                        "queue": 0,
                        "last": last_payload.clone()
                    }));
                    // `F-P1-13c`: حدث واجهة التطبيق يحمل نفس رمز الإلغاء الصحيح لا `E_ENGINE`.
                    let _ = app.emit("bridge-done", last_payload);
                }
            }
        }
        Err(e) => {
            let err_text = e.to_string();
            let cancelled = job_token.is_cancelled()
                || err_text == crate::proc::CANCELLED
                || err_text.contains("أُلغي التنزيل");
            tracing::warn!(target: "bridge", "فشل تنزيل رابط المتصفح: {e}");
            if watch {
                reset_page_audio_for_job(&page_audio_dir(), &url_label, false);
            }
            clear_priority_override(&page_audio_dir());
            // Audit: a failed download must be retryable in this session
            forget_seen(url);
            let last_payload = if cancelled {
                err_last(
                    E_DOWNLOAD_CANCELLED,
                    &name_label,
                    "أُلغي التنزيل من قبل المستخدم",
                )
            } else {
                err_last(E_ENGINE, &name_label, &err_text)
            };
            write_state(&serde_json::json!({
                "running": null,
                "queue": 0,
                "last": last_payload.clone()
            }));
            // `F-P1-13c`: حدث واجهة التطبيق يحمل نفس رمز الإلغاء الصحيح لا `E_ENGINE`.
            let _ = app.emit("bridge-done", last_payload);
        }
    }
    // Saturating: a cancel zeroes `pending` while the running job is still
    // finishing, so its final decrement must not underflow the counter.
    pending
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
            Some(v.saturating_sub(1))
        })
        .ok();
}

// ─────────────────────────────────────────────────────────────────────
// Registration (Settings → "التكامل مع المتصفح")
// ─────────────────────────────────────────────────────────────────────

/// و-٥ — نوع انحراف تسجيل مضيف الرسائل الأصلية.
///
/// الحماية الفعلية للمضيف تعتمد سلامة `HKCU` وملف المانيفست: من يكتب في
/// `HKCU` (بلا UAC — مسار المستخدم) يستطيع أن يسجّل مضيفاً بديلاً باسمنا.
/// الإصلاح الكامل يحتاج تثبيتاً بمسار محمي أو توقيعاً — **مرفوض** (فلسفة
/// «بلا UAC»)، فالمُنجَز هو **الكشف والاعتراض**: كل إقلاع يقارن المسجَّل
/// بالمطلوب، ويعيد التسجيل عند الانحراف، **ويقول ذلك في السجل**.
///
/// **الحدّ المتبقّي بصراحة:** من يستطيع الكتابة في `HKCU` يستطيع إعادة
/// العبث بعد إصلاحنا — نحن نُضيّق النافذة ونكشفها، لا نغلقها.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostDrift {
    /// المسجَّل يطابق ما نتوقّعه — لا شيء يُفعل.
    Ok,
    /// لا قيمة أصلاً (أول تفعيل، أو منظّف مسح المفتاح).
    Missing,
    /// قيمة موجودة لكنها تشير إلى مسار آخر — العبث المقصود.
    Different,
}

impl HostDrift {
    /// هل يحتاج هذا الانحراف إعادة تسجيل؟
    pub fn needs_repair(self) -> bool {
        !matches!(self, HostDrift::Ok)
    }

    /// وصف عربي للسجل — يسمّي الحالة، فلا تحذير غامض.
    pub fn describe(self) -> &'static str {
        match self {
            HostDrift::Ok => "مطابق",
            HostDrift::Missing => "مفقود (لا قيمة مسجَّلة)",
            HostDrift::Different => "مختلف (يشير إلى مسار آخر)",
        }
    }
}

/// مقارنة نقية: «المسجَّل» بـ«المتوقّع» ⇒ نوع الانحراف.
/// `None` تعني «لا قيمة» لا «قيمة فارغة»: الفرق بين `Missing` و`Different`
/// هو نفسه الفرق بين «لم يُسجَّل بعد» و«سُجِّل شيء آخر» — وهذا ما يقرؤه
/// المستخدم في السجل.
pub fn host_drift(registered: Option<&str>, expected: &str) -> HostDrift {
    match registered {
        None => HostDrift::Missing,
        Some(v) if v == expected => HostDrift::Ok,
        Some(_) => HostDrift::Different,
    }
}

/// نفس المقارنة لكن مع خطأ قراءة صريح (`Unreadable` بدل الخلط مع `Missing`).
///
/// الاستعمال الفعلي: `create_subkey` ثم `get_value` — فالخطأ هنا يعني
/// «لا قيمة» في المفتاح (أُنشئ للتوّ، أو نوع البيانات ليس نصّاً)، وهو أول
/// تفعيل لا عبث. أما `Different` فهي الحالة الوحيدة التي تعني مضيفاً آخر
/// مسجَّلاً باسمنا.
pub fn host_drift_from(read: Result<String, ()>, expected: &str) -> HostDrift {
    match read {
        Ok(v) => host_drift(Some(v.as_str()), expected),
        Err(()) => HostDrift::Missing,
    }
}

pub fn heal_manifests_in(base: &Path, exe: &Path) -> (PathBuf, PathBuf) {
    let chrome_path = manifest_path_for(base);
    let firefox_path = firefox_manifest_path_for(base);
    if let Some(dir) = chrome_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let want_chrome = chrome_host_manifest(exe);
    if manifest_is_stale(&chrome_path, &want_chrome) {
        match std::fs::write(
            &chrome_path,
            serde_json::to_vec_pretty(&want_chrome).unwrap_or_default(),
        ) {
            Ok(()) => tracing::info!(
                target: "bridge",
                "حُدّث ملف مضيف التكامل لـChrome/Edge"
            ),
            Err(e) => tracing::warn!(target: "bridge", "تعذر تحديث مانيفست Chrome: {e}"),
        }
    }
    let want_firefox = firefox_host_manifest(exe);
    if manifest_is_stale(&firefox_path, &want_firefox) {
        match std::fs::write(
            &firefox_path,
            serde_json::to_vec_pretty(&want_firefox).unwrap_or_default(),
        ) {
            Ok(()) => tracing::info!(
                target: "bridge",
                "حُدّث ملف مضيف التكامل لـFirefox"
            ),
            Err(e) => tracing::warn!(target: "bridge", "تعذر تحديث مانيفست Firefox: {e}"),
        }
    }
    (chrome_path, firefox_path)
}

/// Self-healing: called at every app startup — keeps both Chrome and Firefox
/// manifests and HKCU registry keys intact while HaramLite is installed (removed
/// only on real uninstall), so updates self-heal and the browser extension can
/// always distinguish "installed with integration off" from "not installed".
pub fn ensure_registered() {
    let base = crate::paths::data_dir();
    let chrome_manifest = manifest_path_for(&base);
    let firefox_manifest = firefox_manifest_path_for(&base);
    if let Ok(exe) = std::env::current_exe() {
        let _ = heal_manifests_in(&base, &exe);
    }
    let chrome_str = chrome_manifest.to_string_lossy().into_owned();
    let firefox_str = firefox_manifest.to_string_lossy().into_owned();
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let pairs: Vec<(&str, &str)> = chromium_registry_targets()
            .into_iter()
            .map(|t| (t, chrome_str.as_str()))
            .chain(std::iter::once((
                MOZILLA_REGISTRY_TARGET,
                firefox_str.as_str(),
            )))
            .collect();
        for (t, expected_str) in pairs {
            if let Ok((parent, _)) = hkcu.create_subkey(t) {
                let _ = parent.delete_value(HOST_NAME);
            }
            if let Ok((key, _)) = hkcu.create_subkey(format!("{t}\\{HOST_NAME}")) {
                let current: Result<String, _> = key.get_value("");
                let drift = host_drift_from(current.map_err(|_| ()), expected_str);
                if drift.needs_repair() {
                    if key.set_value("", &expected_str).is_ok() {
                        if drift == HostDrift::Missing {
                            tracing::info!(target: "bridge", "أُعيد تسجيل مضيف التكامل في {t}");
                        } else {
                            tracing::warn!(
                                target: "bridge",
                                "تحذير أمني: تسجيل مضيف التكامل في {t} منحرف ({}) — أُعيد ضبطه إلى مسارنا. \
                                 من يكتب في HKCU يستطيع إعادة العبث؛ فإن تكرّر فالسبب برنامج آخر على هذا الجهاز.",
                                drift.describe()
                            );
                        }
                    } else {
                        tracing::warn!(
                            target: "bridge",
                            "تحذير أمني: تسجيل مضيف التكامل في {t} منحرف ({}) وتعذر إصلاحه",
                            drift.describe()
                        );
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (&chrome_str, &firefox_str);
    }
}

const MOZILLA_REGISTRY_TARGET: &str = r"Software\Mozilla\NativeMessagingHosts";

fn chromium_registry_targets() -> [&'static str; 3] {
    [
        r"Software\Google\Chrome\NativeMessagingHosts",
        r"Software\Chromium\NativeMessagingHosts",
        r"Software\Microsoft\Edge\NativeMessagingHosts",
    ]
}

/// All native-messaging registry locations we manage (Chrome group + Firefox).
#[cfg(test)]
pub fn registry_targets() -> [&'static str; 4] {
    [
        r"Software\Google\Chrome\NativeMessagingHosts",
        r"Software\Chromium\NativeMessagingHosts",
        r"Software\Microsoft\Edge\NativeMessagingHosts",
        MOZILLA_REGISTRY_TARGET,
    ]
}

/// Chromium manifest location under any app-data base (pure — unit-tested).
pub fn manifest_path_for(base: &Path) -> PathBuf {
    base.join("native-host").join(format!("{HOST_NAME}.json"))
}

/// Firefox manifest location under any app-data base (pure — unit-tested).
pub fn firefox_manifest_path_for(base: &Path) -> PathBuf {
    base.join("native-host")
        .join(format!("{HOST_NAME}.firefox.json"))
}

/// Pure comparison: does a registry default value point at our manifest?
/// (`None` = missing/unreadable key — never counts as registered.)
///
/// و-٥: تعبير رقيق فوق `host_drift` — مصدر حقيقة واحد للمقارنة، فلا
/// يختلف حكم «التسجيل سليم» بين القراءة (هنا) والإصلاح (`ensure_registered`).
pub fn is_subkey_match(actual: Option<&str>, expected_manifest: &str) -> bool {
    host_drift(actual, expected_manifest) == HostDrift::Ok
}

/// Is the host manifest on disk different from what we would write now?
/// (Unreadable or malformed counts as stale — rewriting can only help.)
fn manifest_is_stale(path: &Path, want: &serde_json::Value) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .map(|cur| cur != *want)
        .unwrap_or(true)
}

/// Live integration status: both Chrome and Firefox manifests must exist AND
/// both browser families must point at their respective manifest.
pub fn is_registered(app: &tauri::AppHandle) -> bool {
    let _ = app;
    let base = crate::paths::data_dir();
    let chrome_manifest = manifest_path_for(&base);
    let firefox_manifest = firefox_manifest_path_for(&base);
    if !chrome_manifest.is_file() || !firefox_manifest.is_file() {
        return false;
    }
    let expected_chrome = chrome_manifest.to_string_lossy().into_owned();
    let expected_firefox = firefox_manifest.to_string_lossy().into_owned();
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let chromium_ok = chromium_registry_targets().into_iter().any(|t| {
            let sub = format!("{t}\\{HOST_NAME}");
            hkcu.open_subkey(&sub)
                .and_then(|k| k.get_value::<String, _>(""))
                .map(|actual| is_subkey_match(Some(&actual), &expected_chrome))
                .unwrap_or(false)
        });
        let firefox_ok = hkcu
            .open_subkey(format!("{MOZILLA_REGISTRY_TARGET}\\{HOST_NAME}"))
            .and_then(|k| k.get_value::<String, _>(""))
            .map(|actual| is_subkey_match(Some(&actual), &expected_firefox))
            .unwrap_or(false);
        chromium_ok && firefox_ok
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (&expected_chrome, &expected_firefox);
        true
    }
}

#[cfg(target_os = "windows")]
fn write_and_verify_registry(
    hkcu: &winreg::RegKey,
    target: &str,
    manifest_str: &str,
) -> Result<(), String> {
    let (parent, _) = hkcu.create_subkey(target).map_err(|e| e.to_string())?;
    let _ = parent.delete_value(HOST_NAME);
    let (key, _) = hkcu
        .create_subkey(format!("{target}\\{HOST_NAME}"))
        .map_err(|e| e.to_string())?;
    key.set_value("", &manifest_str)
        .map_err(|e| e.to_string())?;
    let read_back: String = key
        .get_value("")
        .map_err(|e| format!("كُتب المفتاح لكن تعذر التحقق منه: {e} — أعد المحاولة"))?;
    if read_back != manifest_str {
        return Err(format!(
            "تحقق التسجيل فشل: القيمة المكتوبة لا تطابق ({target})"
        ));
    }
    Ok(())
}

fn register_browser(browser: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = crate::paths::data_dir();
    let dir = base.join("native-host");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let mode = browser.to_ascii_lowercase();
    let wants_all = mode == "all";
    let wants_firefox = wants_all || mode == "firefox";
    let wants_chrome = wants_all || mode != "firefox";

    let chrome_path = manifest_path_for(&base);
    let firefox_path = firefox_manifest_path_for(&base);

    if wants_chrome {
        let m = chrome_host_manifest(&exe);
        std::fs::write(
            &chrome_path,
            serde_json::to_vec_pretty(&m).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
    }
    if wants_firefox {
        let m = firefox_host_manifest(&exe);
        std::fs::write(
            &firefox_path,
            serde_json::to_vec_pretty(&m).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
    }

    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if wants_chrome {
            let manifest_str = chrome_path.to_string_lossy().into_owned();
            for t in chromium_registry_targets() {
                write_and_verify_registry(&hkcu, t, &manifest_str)?;
            }
        }
        if wants_firefox {
            let manifest_str = firefox_path.to_string_lossy().into_owned();
            write_and_verify_registry(&hkcu, MOZILLA_REGISTRY_TARGET, &manifest_str)?;
        }
    }

    let browser_name = if wants_all {
        "Chrome/Edge وFirefox"
    } else if wants_firefox {
        "Firefox"
    } else {
        "Chrome/Edge"
    };
    Ok(format!(
        "سُجّل التكامل مع {browser_name} وتحقّق منه ✓\n⚠ أغلق المتصفح بالكامل ثم أعد فتحه لتفعيل الاتصال، ثم حمّل الإضافة من مجلد browser-extension"
    ))
}

/// Silent registration helper for CLI / NSIS post-install hooks (no AppHandle required).
pub fn register_current_exe() -> Result<(), String> {
    register_browser("all").map(|_| ())
}

pub fn register(app: &tauri::AppHandle, browser: &str) -> Result<String, String> {
    let _ = app;
    register_browser(browser)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serialize tests: they mutate the shared `HARAMLITE_DATA_DIR` env,
    /// the global `SEEN` set and the global cancel flag. The lock is shared
    /// crate-wide (paths::test_lock) because the *pipeline* lock file lives
    /// under the same resolved data dir — see paths.rs.
    fn test_serial() -> &'static std::sync::Mutex<()> {
        crate::paths::test_lock()
    }

    /// A stale host manifest must be detected so an upgrade rewrites it — e.g.
    /// a file written by an older build that allowed different origins.
    #[test]
    fn stale_host_manifest_is_detected() {
        let dir = std::env::temp_dir().join(format!("hl_manifest_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("host.json");
        let want = chrome_host_manifest(Path::new("C:\\x\\HaramLite.exe"));

        // Missing / malformed ⇒ rewrite.
        assert!(manifest_is_stale(&p, &want));
        std::fs::write(&p, b"{ not json").unwrap();
        assert!(manifest_is_stale(&p, &want));

        // Manifests written by other revisions differ ⇒ rewrite. (This is the
        // upgrade path: the file on disk must follow the current trust list.)
        let mut other = want.clone();
        other["allowed_origins"] = serde_json::json!([
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/",
            "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/"
        ]);
        std::fs::write(&p, serde_json::to_vec_pretty(&other).unwrap()).unwrap();
        assert!(manifest_is_stale(&p, &want), "different origins ⇒ stale");

        let mut moved = want.clone();
        moved["path"] = serde_json::json!("C:\\elsewhere\\HaramLite.exe");
        std::fs::write(&p, serde_json::to_vec_pretty(&moved).unwrap()).unwrap();
        assert!(manifest_is_stale(&p, &want), "moved executable ⇒ stale");

        // Up to date ⇒ left alone (no pointless rewrite on every boot).
        std::fs::write(&p, serde_json::to_vec_pretty(&want).unwrap()).unwrap();
        assert!(!manifest_is_stale(&p, &want));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The host manifest must admit exactly the ids we trust: the unpacked
    /// build's (derived from the repo key) and — only once it has actually been
    /// published and verified — the store item's. Trusting an unverified id
    /// would let an extension we do not control drive this app.
    #[test]
    fn host_manifest_allows_only_trusted_ids() {
        let exe = Path::new("C:\\x\\HaramLite.exe");
        let m = chrome_host_manifest(exe);
        let origins: Vec<String> = m["allowed_origins"]
            .as_array()
            .expect("allowed_origins")
            .iter()
            .map(|v| v.as_str().unwrap_or_default().to_string())
            .collect();
        assert!(
            origins.contains(&format!("chrome-extension://{CHROME_EXT_ID}/")),
            "unpacked id missing: {origins:?}"
        );
        if let Some(store) = CHROME_STORE_EXT_ID {
            assert!(
                origins.contains(&format!("chrome-extension://{store}/")),
                "store id declared but not allowed: {origins:?}"
            );
        } else {
            assert_eq!(origins.len(), 1, "unexpected extra origins: {origins:?}");
        }
        assert!(
            !origins
                .iter()
                .any(|o| o.contains("bbkbpldbnkoncockinoapcmbiijejgpn")),
            "a foreign extension id must never be allowed"
        );
        assert_eq!(m["name"], HOST_NAME);
        assert_eq!(m["type"], "stdio");
        assert!(
            m.get("allowed_extensions").is_none(),
            "Chrome manifest must not contain allowed_extensions"
        );
        assert!(m["path"]
            .as_str()
            .unwrap_or_default()
            .ends_with("HaramLite.exe"));

        let ff = firefox_host_manifest(exe);
        assert_eq!(ff["name"], HOST_NAME);
        assert_eq!(ff["type"], "stdio");
        assert_eq!(
            ff["allowed_extensions"],
            serde_json::json!([FIREFOX_EXT_ID])
        );
        assert!(
            ff.get("allowed_origins").is_none(),
            "Firefox manifest must not contain allowed_origins"
        );
    }

    #[test]
    fn native_caller_origin_extracts_firefox_extension_id() {
        let chrome = vec!["chrome-extension://jchaeejligdfbkgkbgneimclkagoopig/".to_string()];
        assert_eq!(
            native_caller_origin(&chrome),
            Some("chrome-extension://jchaeejligdfbkgkbgneimclkagoopig/")
        );

        let firefox = vec![
            r"C:\Users\u\AppData\Local\com.harammute.haramlite\native-host\com.harammute.haramlite.firefox.json"
                .to_string(),
            FIREFOX_EXT_ID.to_string(),
        ];
        assert_eq!(native_caller_origin(&firefox), Some(FIREFOX_EXT_ID));
        assert_eq!(native_caller_origin(&[]), None);
    }

    #[test]
    fn upgrade_from_mixed_manifest_heals_into_separate_chrome_and_firefox_files() {
        let base = std::env::temp_dir().join(format!("hl_heal_upgrade_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let nh = base.join("native-host");
        std::fs::create_dir_all(&nh).unwrap();
        let legacy_chrome = manifest_path_for(&base);
        std::fs::write(
            &legacy_chrome,
            serde_json::json!({
                "name": HOST_NAME,
                "path": r"C:\x\HaramLite.exe",
                "type": "stdio",
                "allowed_origins": [format!("chrome-extension://{CHROME_EXT_ID}/")],
                "allowed_extensions": [FIREFOX_EXT_ID],
            })
            .to_string(),
        )
        .unwrap();

        let (c_path, f_path) = heal_manifests_in(&base, Path::new(r"C:\x\HaramLite.exe"));
        let c_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&c_path).unwrap()).unwrap();
        let f_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&f_path).unwrap()).unwrap();
        assert!(c_val.get("allowed_origins").is_some());
        assert!(c_val.get("allowed_extensions").is_none());
        assert!(f_val.get("allowed_extensions").is_some());
        assert!(f_val.get("allowed_origins").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    fn nanos() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    /// و-٥ — المقارنة النقية «المسجَّل ↔ المتوقّع» ونوع الانحراف.
    /// ثلاثة أنواع، ولكل نوع اختبار سلبي خاص به: الطريق الخاطئ الوحيد هو أن
    /// يُصنَّف انحرافٌ بأنه `Ok` (فيمرّ مضيف بديل بلا إصلاح ولا تحذير).
    #[test]
    fn registry_drift_is_classified_and_every_deviation_needs_repair() {
        let want = r"C:\Users\u\AppData\Local\com.harammute.haramlite\native-host\com.harammute.haramlite.json";

        // 1) مطابق ⇒ لا إصلاح ولا تحذير.
        assert_eq!(host_drift(Some(want), want), HostDrift::Ok);
        assert_eq!(host_drift_from(Ok(want.to_string()), want), HostDrift::Ok);
        assert!(!HostDrift::Ok.needs_repair(), "المطابق لا يُصلَح");

        // 2) مفقود (منظّف مسح المفتاح، أو أول تفعيل) ⇒ إصلاح.
        assert_eq!(host_drift(None, want), HostDrift::Missing);
        assert_eq!(host_drift_from(Err(()), want), HostDrift::Missing);
        assert!(HostDrift::Missing.needs_repair(), "المفقود يُصلَح");

        // 3) مختلف (مضيف بديل مسجَّل باسمنا) ⇒ إصلاح + تحذير. وهنا الاختبار
        //    السلبي الأهم: أي مسار غير المتوقّع يجب ألا يُصنَّف مطابقاً.
        for tampered in [
            r"C:\Users\u\Downloads\evil-haramlite-host.json",
            r"C:\Users\u\AppData\Local\com.harammute.haramlite\native-host\com.harammute.haramlite.json ",
            r"C:\Users\u\AppData\Local\COM.HARAMMUTE.HARAMLITE\native-host\com.harammute.haramlite.json",
            "",
            "about:blank",
        ] {
            assert_eq!(
                host_drift(Some(tampered), want),
                HostDrift::Different,
                "مسار منحرف صُنِّف مطابقاً: {tampered}"
            );
            assert!(HostDrift::Different.needs_repair(), "المنحرف يجب أن يُصلَح");
        }

        // كل حالة لها وصف عربي يسمّيها (لا تحذير غامض).
        for d in [HostDrift::Ok, HostDrift::Missing, HostDrift::Different] {
            assert!(!d.describe().is_empty(), "وصف فارغ لـ{d:?}");
        }
        assert_ne!(
            HostDrift::Missing.describe(),
            HostDrift::Different.describe()
        );
    }

    /// و-٥: الأهداف الأربعة هي نفسها التي تُكتب وتُقرأ — لو انحرف أحدها في
    /// إحدى القائمتين لبقي مضيف مسجَّل بلا فحص (وهو بالضبط ما نمنعه).
    #[test]
    fn every_registry_target_is_covered_by_one_list() {
        let targets = registry_targets();
        assert_eq!(targets.len(), 4);
        for t in targets {
            assert!(t.starts_with(r"Software\"), "هدف خارج HKCU\\Software: {t}");
            assert!(
                t.ends_with("NativeMessagingHosts"),
                "هدف ليس مجلد مضيفين أصليين: {t}"
            );
        }
        assert!(targets.iter().any(|t| t.contains("Chrome")));
        assert!(targets.iter().any(|t| t.contains("Chromium")));
        assert!(targets.iter().any(|t| t.contains("Edge")));
        assert!(targets.iter().any(|t| t.contains("Mozilla")));
    }

    fn isolated_base(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("hl_bridge_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("com.harammute.haramlite").join("requests")).unwrap();
        std::env::set_var("HARAMLITE_DATA_DIR", &base);
        base
    }

    fn teardown(base: &Path) {
        std::env::remove_var("HARAMLITE_DATA_DIR");
        let _ = std::fs::remove_dir_all(base);
    }

    fn ctx_with() -> (DispatchCtx, Arc<AtomicUsize>) {
        let (tx, rx) = mpsc::channel::<Job>();
        let pending = Arc::new(AtomicUsize::new(0));
        let ctx = DispatchCtx {
            job_tx: tx,
            job_rx: Arc::new(Mutex::new(rx)),
            pending: pending.clone(),
        };
        (ctx, pending)
    }

    fn write_req(name: &str, body: &str) -> PathBuf {
        let p = requests_dir().join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    /// **ب5 (0.3.0) — شرط القبول حرفياً**: إلغاءٌ ثم إعادة الرابط ⇒ لا
    /// `duplicate_link`. رابطٌ في الطابور أُفرِغ بالإلغاء لم يُعالَج قط —
    /// كان يبقى في مجموعة الجلسة فتردّ إعادةُ إرساله «مكرر» كذباً.
    /// (بعزل بيانات كامل: فرع الإلغاء يكتب ملف الحالة.)
    #[test]
    fn b5_a_cancelled_queued_link_is_not_a_duplicate_on_resend() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("b5");
        let (ctx, pending) = ctx_with();
        let url = format!("https://example.invalid/b5_{}", nanos());

        // (١) الرابط يُصفّ في الطابور (مجموعة الجلسة تحفظه).
        let p1 = write_req("req_1.json", &format!(r#"{{"type":"link","url":"{url}"}}"#));
        dispatch_file(&p1, &ctx);
        assert_eq!(pending.load(Ordering::SeqCst), 1, "الرابط صفّ");

        // (٢) الإلغاء يفرّغ الطابور.
        let p2 = write_req("req_2.json", r#"{"type":"cancel"}"#);
        dispatch_file(&p2, &ctx);
        assert_eq!(pending.load(Ordering::SeqCst), 0, "الطابور فُرِّغ");

        // (٣) إعادة الرابط نفسه ⇒ يصّف من جديد — لا duplicate_link.
        let p3 = write_req("req_3.json", &format!(r#"{{"type":"link","url":"{url}"}}"#));
        dispatch_file(&p3, &ctx);
        assert!(
            !p3.exists(),
            "ملف الإعادة يُستهلك كأي طلب (والسلوك القديم كان يتركه دورة المسح تُسكِته)"
        );
        assert_eq!(
            pending.load(Ordering::SeqCst),
            1,
            "إعادةُ الرابط بعد الإلغاء تصّفه — لا تخطيّ مكرر كاذب"
        );
        let got = ctx
            .job_rx
            .lock()
            .unwrap_or_else(|q| q.into_inner())
            .try_recv()
            .expect("المهمّة المُعادَة في الطابور (لا duplicate_link)");
        assert_eq!(got.url, url);
        teardown(&base);
    }

    /// **هـ5 (1.1.10) — اختبار التوافق المسمّى**: طلب بلا `ts` يُقبل — والحقل
    /// الموروث من إضافة 1.1.9 (التي ترسله) يُقبل كذلك ويُتجاهَل. قياساً: المضيف
    /// في 0.2.9 و0.3.0 لم يقرأ `ts` قط، وحذفُه من `write_request` لا يخالف قارئاً.
    #[test]
    fn the_link_request_without_or_with_legacy_ts_is_accepted() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("h5_ts");
        let (ctx, pending) = ctx_with();

        // (١) العقد الجديد: بلا `ts` إطلاقاً.
        let p1 = write_req(
            "req_1.json",
            r#"{"type":"link","url":"https://example.invalid/h5_no_ts"}"#,
        );
        dispatch_file(&p1, &ctx);
        assert_eq!(pending.load(Ordering::SeqCst), 1, "الطلب بلا ts يُقبل");

        // (٢) الحقل الموروث: إضافة 1.1.9 ترسل `ts` — يُقبل ويُتجاهَل لا يُرفض.
        let p2 = write_req(
            "req_2.json",
            r#"{"type":"link","url":"https://example.invalid/h5_legacy_ts","ts":1795470349}"#,
        );
        dispatch_file(&p2, &ctx);
        assert_eq!(
            pending.load(Ordering::SeqCst),
            2,
            "الطلب بـts الموروث يُقبل كذلك"
        );

        // وكلٌّ منهما صار فعلاً في الطابور بعنوانه.
        let q = ctx.job_rx.lock().unwrap_or_else(|q| q.into_inner());
        assert_eq!(
            q.try_recv().expect("الأول صَفّ").url,
            "https://example.invalid/h5_no_ts"
        );
        assert_eq!(
            q.try_recv().expect("الثاني صَفّ").url,
            "https://example.invalid/h5_legacy_ts"
        );
        drop(q);
        teardown(&base);
    }

    /// **إ3 / م3**: حصر روابط المضيف بـ`http://` و`https://` في `link_url_of` ورفض غيرها في `dispatch_file`.
    #[test]
    fn non_http_schemes_are_rejected_at_host_and_dispatcher() {
        assert_eq!(
            link_url_of("https://youtu.be/abc"),
            Some("https://youtu.be/abc")
        );
        assert_eq!(
            link_url_of("  HTTP://example.com/v "),
            Some("HTTP://example.com/v")
        );
        assert_eq!(
            link_url_of("HTTPS://example.com/v"),
            Some("HTTPS://example.com/v")
        );
        assert_eq!(link_url_of("javascript:alert(1)"), None);
        assert_eq!(link_url_of("file:///C:/Windows/win.ini"), None);
        assert_eq!(link_url_of("data:text/html,hi"), None);
        assert_eq!(link_url_of("https://"), None);
        assert_eq!(link_url_of("   "), None);
        assert_eq!(link_url_of("مرحبا_بك_في_عربي"), None);

        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("i3_scheme");
        let (ctx, pending) = ctx_with();
        let bad1 = write_req(
            "bad_js.json",
            r#"{"type":"link","url":"javascript:alert(1)"}"#,
        );
        let bad2 = write_req("bad_file.json", r#"{"type":"link","url":"file:///C:/x"}"#);
        let good = write_req(
            "good.json",
            r#"{"type":"link","url":"https://example.invalid/ok"}"#,
        );
        dispatch_file(&bad1, &ctx);
        dispatch_file(&bad2, &ctx);
        assert_eq!(
            pending.load(Ordering::SeqCst),
            0,
            "المخططات غير الويبية لا تدخل الطابور"
        );
        dispatch_file(&good, &ctx);
        assert_eq!(pending.load(Ordering::SeqCst), 1, "الرابط السليم وحده يصفّ");
        teardown(&base);
    }

    /// **هـ1 (1.1.10)**: الردّ يُصدّ معرّف الطلب — وبلا معرّف يبقى الرد كما كان
    /// (توافق إضافة ≤1.1.9). الدالّة نقية فالقياس مباشر بلا قناة.
    #[test]
    fn the_host_reply_echoes_the_request_id_when_present() {
        let payload = serde_json::json!({ "ok": true });
        let echoed = with_request_id(Some(7), payload.clone());
        assert_eq!(echoed["id"], serde_json::json!(7), "المعرّف يُصدّ");
        assert_eq!(echoed["ok"], serde_json::json!(true), "الحمولة نفسها لا تُمسّ");
        let plain = with_request_id(None, payload);
        assert!(
            plain.get("id").is_none(),
            "بلا معرّف لا يُضاف حقل — توافق الإضافة القديمة"
        );
    }

    /// **ب1 (0.3.0) — شرط القبول حرفياً**: فشلُ إنشاء المراقب (seam: `Err`)
    /// لا يقتل الالتقاط — الحلقة تدخل والمسح الدوري يلتقط الطلب المكتوب.
    /// (قبل الإصلاح: `return` مبكّر كان يمنع الحلقة من الوجود أصلاً.)
    #[test]
    fn b1_a_failed_watcher_install_still_sweeps_requests() {
        let dir = std::env::temp_dir().join(format!("hl_b1_install_{}", nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("https://example.invalid/b1a_{}", nanos());
        let p = dir.join("req_b1a.json");
        std::fs::write(&p, format!(r#"{{"type":"link","url":"{url}"}}"#)).unwrap();

        let (file_tx, file_rx) = mpsc::channel::<PathBuf>();
        let (ctx, pending) = ctx_with();
        let job_rx = ctx.job_rx.clone();
        let d2 = dir.clone();
        std::thread::spawn(move || {
            bridge_watcher_loop(
                &d2,
                &ctx,
                file_rx,
                Err("injected: no watcher".into()),
                Duration::from_millis(30),
            );
        });
        // الطلب يُلتقط بالمسح (فجوة 30ms ⇒ أول مسح فوري عمليًا).
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while pending.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            pending.load(Ordering::SeqCst) >= 1,
            "فشلُ إنشاء المراقب أزال حلقة الالتقاط: الطلب لم يُلتقط بالمسح"
        );
        assert!(!p.exists(), "ملف الطلب يُستهلك كما هو");
        let got = job_rx
            .lock()
            .unwrap_or_else(|q| q.into_inner())
            .try_recv()
            .expect("المهمّة في الطابور");
        assert_eq!(got.url, url);
        drop(file_tx); // ⇒ Disconnect ⇒ الحلقة تخرج والمجلد يُنظَّف
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **ب1 — العقدة الثانية**: مراقبٌ يُنشأ لكن تسجيله على المجلد يفشل
    /// (seam: `Ok(مراقب)` مع حقن فشل تسجيل عبر مسار غائب لا يمكن مراقبته)
    /// ⇒ المسح الدوري يغطي كذلك.
    #[test]
    fn b1_a_failed_watch_registration_still_sweeps_requests() {
        let dir = std::env::temp_dir().join(format!("hl_b1_watch_{}", nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = format!("https://example.invalid/b1b_{}", nanos());
        let p = dir.join("req_b1b.json");
        std::fs::write(&p, format!(r#"{{"type":"link","url":"{url}"}}"#)).unwrap();

        let (file_tx, file_rx) = mpsc::channel::<PathBuf>();
        let (ctx, pending) = ctx_with();
        let d2 = dir.clone();
        std::thread::spawn(move || {
            // مراقب حقيقي يُنشأ بنجاح، ثم `watch` يُنادى على مجلدٍ غائب ⇒
            // فشل التسجيل نفسه الذي كانت `return` الثانية تقتل الحلقة عنده.
            let gone = d2.join("nowhere");
            let w = notify::recommended_watcher(|_| {})
                .map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>);
            let watch_res = match w {
                Ok(mut w) => {
                    if w.watch(&gone, notify::RecursiveMode::NonRecursive).is_err() {
                        Err("injected: watch() failed".to_string())
                    } else {
                        Err("injected: watch() unexpectedly succeeded".to_string())
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            bridge_watcher_loop(&d2, &ctx, file_rx, watch_res, Duration::from_millis(30));
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while pending.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            pending.load(Ordering::SeqCst) >= 1,
            "فشلُ تسجيل المراقبة أزال حلقة الالتقاط: الطلب لم يُلتقط بالمسح"
        );
        assert!(!p.exists(), "ملف الطلب يُستهلك كما هو");
        drop(file_tx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_link_removed_and_queued_once() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("dup");
        let (ctx, pending) = ctx_with();
        let url = format!("https://example.invalid/dup_{}", nanos());

        // first delivery → queued, file gone
        let p1 = write_req("req_1.json", &format!(r#"{{"type":"link","url":"{url}"}}"#));
        dispatch_file(&p1, &ctx);
        assert!(!p1.exists(), "first request file must be removed");
        assert_eq!(pending.load(Ordering::SeqCst), 1);
        let got = ctx
            .job_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_recv()
            .expect("job must be queued");
        assert_eq!(
            got,
            Job {
                url: url.clone(),
                watch: false,
                mode: None
            }
        );
        // re-queue it so the SECOND delivery is genuinely a duplicate
        ctx.pending.fetch_add(1, Ordering::SeqCst);
        let _ = ctx.job_tx.send(Job {
            url: url.clone(),
            watch: false,
            mode: None,
        });

        // second delivery of the same URL → skipped AND removed (no 5s loop)
        let p2 = write_req("req_2.json", &format!(r#"{{"type":"link","url":"{url}"}}"#));
        dispatch_file(&p2, &ctx);
        assert!(
            !p2.exists(),
            "duplicate request file must be removed, not re-logged forever"
        );
        // drain the re-queued job for a clean slate
        let guard = ctx.job_rx.lock().unwrap_or_else(|p| p.into_inner());
        while guard.try_recv().is_ok() {}
        drop(guard);
        teardown(&base);
    }

    /// العميل **القديم**: `mode:"watch"` وحدها كانت تأخذ المسار المؤقّت —
    /// مسطرةٌ قائمة تُحفظ كما هي (والعلم الصريح أُضيف **فوقها** لا بدلاً منها).
    #[test]
    fn watch_mode_parses_explicit_only() {
        use serde_json::json;
        assert!(job_watch_of(&json!({ "type": "link", "mode": "watch" })));
        assert!(!job_watch_of(&json!({ "type": "link" })));
        assert!(!job_watch_of(&json!({ "type": "link", "mode": "full" })));
        assert!(!job_watch_of(&json!({ "type": "link", "mode": "" })));
        assert!(!job_watch_of(&json!({ "type": "link", "mode": 7 })));
        assert!(!job_watch_of(&json!({})));
    }

    /// **قرار المالك (2026-09-23)**: «يُعاد المسار المؤقّت لزرّ المشاهدة، ويبقى
    /// الحفظ للأوضاع الصريحة» — لأن المسار السابق (‏`mode` وحدها) جعل **ناتجاً
    /// يتراكم لكل مشاهدة** في `~/Videos/HaramLite` بلا كنس.
    ///
    /// ويقيس **الوجهة** لا العلم وحده: العلم الصريح ⇒ مجلد الصوت المؤقّت (يُكنس
    /// عند كل اكتمال)، والوضع الصريح ⇒ مجلد الحفظ. والعلم **لا يُخلط بـ`mode`**.
    ///
    /// **رموز أعطال المحرّك الفرعية (ط-١٢)** — ثلاثة حرّاس في واحد:
    ///
    /// ١. **الوصول بالرمز لا بالنصّ الخام**: كل عطل معروف يبلغ رمزه الفرعي،
    ///    فالعميل يعرض جملة مترجمة بدل عربيةٍ داخل جملة إنجليزية.
    /// ٢. **المراسي مُثبَّتة على مُنتجيها**: تُقابَل بـ`Display` النوع الذي ينتج
    ///    النصّ فعلاً (`media::MediaError` · `separator::SepError`) وبثوابت
    ///    `pipeline`/`proc` — فلو تغيّر نصّ مُنتج **سقط الحارس** بدل أن يصير
    ///    التصنيف صامتاً خاطئاً.
    /// ٣. **الحمولة تحمل الرمز والتفصيل معاً**: `code` القائم لم يتغيّر،
    ///    و`subcode` جديد، و`detail` = النصّ الخام (فلا يُفقد سبب).
    ///
    /// **مُفسَده**: جعل `engine_subcode` تُرجع النصّ الخام (أو `SUB_ENGINE_OTHER`
    /// دائماً) ⇒ يسقط الادّعاءان الأول والثالث.
    #[test]
    fn engine_subcodes_are_reached_by_code_and_the_raw_reason_is_kept() {
        use crate::media::MediaError;
        use crate::separator::SepError;

        // (٢) **تثبيت المراسي على مُنتجيها** — لا نسخة نصّية هنا.
        assert!(
            MediaError::ToolMissing("ffmpeg".into())
                .to_string()
                .contains(ANCHOR_TOOL_MISSING),
            "مرسى «الأداة المفقودة» لم يبق في نصّ `MediaError::ToolMissing`"
        );
        assert!(
            SepError::InvalidInput("x".into())
                .to_string()
                .contains(ANCHOR_BAD_INPUT),
            "مرسى «المدخل غير الصالح» لم يبق في نصّ `SepError::InvalidInput`"
        );
        assert!(
            SepError::Io("x".into()).to_string().contains(ANCHOR_IO),
            "مرسى «خطأ الملفات» لم يبق في نصّ `SepError::Io`"
        );
        assert!(
            SepError::Inference("x".into())
                .to_string()
                .contains(ANCHOR_INFERENCE),
            "مرسى «خطأ الاستدلال» لم يبق في نصّ `SepError::Inference`"
        );
        assert!(
            SepError::ModelMissing
                .to_string()
                .contains(crate::separator::MODEL_FILENAME),
            "مرسى النموذج المفقود لم يبق في نصّ `SepError::ModelMissing`"
        );

        // (١) **الوصول بالرمز** — من النصّ الذي ينتجه النوع نفسه.
        let cases: [(String, &str); 8] = [
            (SepError::ModelMissing.to_string(), SUB_ENGINE_MODEL_MISSING),
            (
                MediaError::ToolMissing("ffmpeg".into()).to_string(),
                SUB_ENGINE_TOOL_MISSING,
            ),
            (crate::pipeline::LOCK_BUSY.to_string(), SUB_ENGINE_BUSY),
            (
                SepError::InvalidInput("x".into()).to_string(),
                SUB_ENGINE_BAD_INPUT,
            ),
            (SepError::Io("x".into()).to_string(), SUB_ENGINE_IO),
            (
                SepError::Inference("x".into()).to_string(),
                SUB_ENGINE_INFERENCE,
            ),
            (
                crate::pipeline::CANCELLED_BY_USER.to_string(),
                SUB_ENGINE_CANCELLED,
            ),
            (crate::proc::CANCELLED.to_string(), SUB_ENGINE_CANCELLED),
        ];
        for (msg, want) in &cases {
            assert_eq!(
                engine_subcode(msg),
                *want,
                "عطل «{msg}» لم يُصنَّف إلى رمزه الفرعي"
            );
            // **والرمز ليس نصّاً خاماً**: كل الرموز الفرعية معرَّفة في هذه الكتلة.
            assert!(
                ALL_ENGINE_SUBCODES.contains(want),
                "الرمز {want} ليس من كتلة `SUB_ENGINE_*` المعلَنة"
            );
        }
        // وحدّ مصرَّح به: ما لا يُعرف يقع في `other` (ولا يُخترع تصنيف).
        assert_eq!(engine_subcode("عطلٌ لم يُصنَّف"), SUB_ENGINE_OTHER);

        // (٣) **الحمولة**: الرمز القائم كما هو + الفرعي + التفصيل الخام.
        let payload = err_last(E_ENGINE, "u55.mp4", &cases[0].0);
        assert_eq!(payload["code"], serde_json::json!(E_ENGINE));
        assert_eq!(
            payload["subcode"],
            serde_json::json!(SUB_ENGINE_MODEL_MISSING)
        );
        assert_eq!(payload["detail"], serde_json::json!(cases[0].0));
        assert_eq!(
            payload["error"],
            serde_json::json!(cases[0].0),
            "النصّ الخام باقٍ في `error` كما كان (لا فقدان سبب)"
        );
        // **والرمز الفرعي لا يُدسّ في `code`**: رموز `code` القائمة لم تُمسّ.
        assert_ne!(
            payload["code"], payload["subcode"],
            "الرمز الفرعي حقل مستقلّ، و`code` يبقى `engine_error`"
        );
        // وردّ البروتوكول يحمل الزيادة نفسها.
        let reply = {
            let mut v = serde_json::json!({ "ok": false, "error": cases[1].0, "code": E_ENGINE });
            v["subcode"] = serde_json::json!(engine_subcode(&cases[1].0));
            v
        };
        assert_eq!(reply["subcode"], serde_json::json!(SUB_ENGINE_TOOL_MISSING));
    }

    /// **مُفسَد هجوم «النصّ الخام رمزاً»**: لو أُعيد النصّ الخام في حقل الرمز
    /// الفرعي (أو صار التصنيف `other` دائماً) سقط الحارس أعلاه — وهذا الاختبار
    /// يقيس **الحالة المضادّة** صراحةً: الرمز الفرعي يجب أن يكون **من الكتلة**.
    #[test]
    fn a_raw_message_is_never_a_valid_subcode() {
        for raw in [
            crate::separator::SepError::ModelMissing.to_string(),
            crate::pipeline::LOCK_BUSY.to_string(),
            "أي نصّ خام".to_string(),
        ] {
            assert!(
                !ALL_ENGINE_SUBCODES.contains(&raw.as_str()),
                "نصٌّ خام دخل مجموعة الرموز المعلَنة: {raw}"
            );
            // **والأهمّ**: المصنّف نفسه لا يُرجع نصّاً خاماً رمزاً — فلو أُعيد
            // النصّ في الحقل (مُفسَد «النصّ الخام رمزاً») سقط هذا السطر.
            let got = engine_subcode(&raw);
            assert!(
                ALL_ENGINE_SUBCODES.contains(&got),
                "المصنّف أرجع ما ليس من الكتلة المعلَنة على مدخل خام: {got:?}"
            );
        }
        assert!(
            ALL_ENGINE_SUBCODES.iter().all(|c| c.starts_with("engine_")),
            "كل رمز فرعي يبدأ بـ`engine_` (شكل واحد للعائلة)"
        );
    }

    /// **مجموعة الرموز الفرعية المعلَنة** — تُقرأ من الكتلة نفسها.
    const ALL_ENGINE_SUBCODES: [&str; 9] = [
        SUB_ENGINE_CANCELLED,
        SUB_ENGINE_MODEL_MISSING,
        SUB_ENGINE_TOOL_MISSING,
        SUB_ENGINE_BUSY,
        SUB_ENGINE_BAD_INPUT,
        SUB_ENGINE_IO,
        SUB_ENGINE_INFERENCE,
        SUB_ENGINE_SLOT_WAIT,
        SUB_ENGINE_OTHER,
    ];

    /// **مُفسَده**: إزالة فرع `watch:true` من `job_watch_of` ⇒ يسقط الادّعاءان
    /// الأول والثاني (والثالث في اختبار الوضع القديم).
    #[test]
    fn the_watch_flag_takes_the_temp_dir_and_explicit_modes_keep_saving() {
        use serde_json::json;
        // `page_audio_dir` تحلّ مجلد بيانات التطبيق ⇒ نفس قفل `paths.rs` الذي
        // تستعمله الاختبارات التي تبدّل `HARAMLITE_DATA_DIR` (فلا يُقاس مسار
        // على بيئة يبدّلها غيرنا في اللحظة نفسها).
        let _serial = crate::paths::serial_guard();
        let temp = page_audio_dir();
        let save = dirs::video_dir().unwrap_or_default().join("HaramLite");
        assert_ne!(temp, save, "المساران مختلفان — وإلا فالقياس بلا معنى");

        // (١) **العلم الصريح ⇒ مشاهدة ⇒ الوجهة المؤقّتة** (لا تراكم في مجلد المستخدم).
        let by_flag = json!({ "type": "link", "watch": true });
        assert!(job_watch_of(&by_flag), "`watch:true` يُقرأ مشاهدة");
        assert_eq!(
            job_out_dir(job_watch_of(&by_flag)),
            temp,
            "زرّ المشاهدة يجب أن يكتب في مجلد الصوت المؤقّت"
        );

        // (٢) **والوضع الصريح ليس مشاهدة ⇒ وجهة الحفظ**.
        let by_clip = json!({ "type": "link", "mode": "clip" });
        assert!(!job_watch_of(&by_clip), "`mode:\"clip\"` ليس مشاهدة");
        assert_eq!(
            job_out_dir(job_watch_of(&by_clip)),
            save,
            "الوضع الصريح يبقى على مسار الحفظ"
        );

        // (٣) **والعلم لا يُخلط بالوضع**: الاثنان معاً ⇒ مشاهدةٌ (وجهة مؤقّتة)
        //     **و**`mode` يبقى لاختيار أغنية/مقطوعة كما هو.
        let both = json!({ "type": "link", "mode": "song", "watch": true });
        assert!(job_watch_of(&both), "العلم يحكم الوجهة ولو مع وضع صريح");
        assert_eq!(
            job_mode_of(&both),
            Some(Mode::Song),
            "و`mode` لم يُلمس: العلم للوجهة والوضع للاختيار"
        );
        assert_eq!(job_out_dir(job_watch_of(&both)), temp);

        // (٤) **ولا يُصدَّق غير المنطقي**: `as_bool` لا تُحوّل نصّاً ولا عدداً
        //     (وإلا صار `watch:"false"` مشاهدةً — وهو عكس المقصود).
        for bad in [
            json!({ "type": "link", "watch": "true" }),
            json!({ "type": "link", "watch": false }),
            json!({ "type": "link", "watch": 1 }),
            json!({ "type": "link", "watch": null }),
        ] {
            assert!(!job_watch_of(&bad), "علمٌ غير منطقي لا يُقرأ مشاهدة: {bad}");
        }

        // (٥) **والقديم يبقى**: `mode:"watch"` ⇒ الوجهة المؤقّتة (عقد الإضافة).
        let legacy = json!({ "type": "link", "mode": "watch" });
        assert!(job_watch_of(&legacy));
        assert_eq!(job_out_dir(job_watch_of(&legacy)), temp);
    }

    /// A stale "last call" record must never be read as "the extension is here":
    /// the app only offers guidance when no browser has called recently.
    #[test]
    fn host_seen_recency_boundaries() {
        let now = 1_700_000_000u64;
        assert!(seen_within(now, now, 60));
        assert!(seen_within(now - 59, now, 60));
        assert!(seen_within(now - 60, now, 60));
        assert!(!seen_within(now - 61, now, 60));
        assert!(!seen_within(0, now, 60));
        // ساعة متأخرة أو طابع مستقبلي لا يُنتجان انهياراً في الطرح
        assert!(seen_within(now + 10, now, 60));
    }

    /// The popup's per-request mode: only an explicit song/clip is honoured, and
    /// a request carrying none (every older client) stays "no opinion".
    #[test]
    fn per_request_mode_parses_song_and_clip_only() {
        use serde_json::json;
        assert_eq!(
            job_mode_of(&json!({ "type": "link", "mode": "song" })),
            Some(Mode::Song)
        );
        assert_eq!(
            job_mode_of(&json!({ "type": "link", "mode": "clip" })),
            Some(Mode::Clip)
        );
        assert_eq!(
            job_mode_of(&json!({ "type": "link", "mode": "watch" })),
            None
        );
        assert_eq!(job_mode_of(&json!({ "type": "link" })), None);
        assert_eq!(job_mode_of(&json!({ "type": "link", "mode": "" })), None);
        assert_eq!(job_mode_of(&json!({ "type": "link", "mode": 2 })), None);
        assert_eq!(
            job_mode_of(&json!({ "type": "link", "mode": "Song" })),
            None
        );
        assert_eq!(job_mode_of(&json!({})), None);
    }

    /// Field #3: a watch-mode request file queues a temp job (flag survives
    /// dispatch); a modeless file queues full-save.
    #[test]
    fn watch_request_dispatches_temp_job() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("watchmode");
        let (ctx, _pending) = ctx_with();
        let url = format!("https://example.invalid/watch_{}", nanos());
        let p1 = write_req(
            "req_watch.json",
            &format!(r#"{{"type":"link","url":"{url}","mode":"watch"}}"#),
        );
        dispatch_file(&p1, &ctx);
        let got = ctx
            .job_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_recv()
            .expect("watch job must be queued");
        assert_eq!(
            got,
            Job {
                url: url.clone(),
                watch: true,
                mode: None
            }
        );
        let p2 = write_req(
            "req_full.json",
            &format!(r#"{{"type":"link","url":"{url}x"}}"#),
        );
        dispatch_file(&p2, &ctx);
        let got2 = ctx
            .job_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_recv()
            .expect("full job must be queued");
        assert!(!got2.watch);
        teardown(&base);
    }

    /// عطب المالك 2026-09-24 («المعروض `clip` والمُنفَّذ `song`»): زرّ المشاهدة
    /// يرسل `{watch:true, mode:"clip"}`، وكان `write_request` يكتب `mode:"watch"`
    /// وحده فيُسقط الاختيار، فيقع `handle_request` على `s.watch_mode`
    /// (وافتراضيّه `"song"`). فالحارس يقيس **الملف ثم المُنفَّذ**: الملف يحمل
    /// البعدين معاً، والمهمّة المُرسَلة مشاهدةٌ بوضع مقطوعة، والمحلول وضعٌ صريح
    /// لا احتياطي الإعدادات — حتى و`watch_mode` إعدادُه `"song"`.
    ///
    /// **مُفسَده**: إعادة `if watch { mode="watch" } else if mode` ⇒ يسقط على
    /// أول ادّعاء (الملف بلا `watch:true` ويحمل `mode:"watch"` بدل `"clip"`).
    #[test]
    fn watch_with_explicit_clip_keeps_both_dimensions() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("watchclip");
        let (ctx, _pending) = ctx_with();
        let url = format!("https://example.invalid/watchclip_{}", nanos());

        // (١) الكتابة تحمل البعدين: الوجهة علماً والاختيار وضعاً.
        let written = write_request(&url, true, Some("clip")).expect("request must be filed");
        let raw = std::fs::read_to_string(&written).expect("request file must be readable");
        let filed: serde_json::Value =
            serde_json::from_str(&raw).expect("request file must be JSON");
        assert_eq!(
            filed.get("watch"),
            Some(&serde_json::json!(true)),
            "علم المشاهدة يجب أن يُكتب"
        );
        assert_eq!(
            filed.get("mode"),
            Some(&serde_json::json!("clip")),
            "الاختيار الصريح يجب أن ينجو من الكتابة"
        );

        // (٢) والإرسال يقرأ البعدين: مشاهدةٌ بوضع مقطوعة في الوجهة المؤقّتة.
        dispatch_file(Path::new(&written), &ctx);
        let got = ctx
            .job_rx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_recv()
            .expect("watch+clip job must be queued");
        assert_eq!(
            got,
            Job {
                url: url.clone(),
                watch: true,
                mode: Some(Mode::Clip),
            }
        );
        assert_eq!(
            job_out_dir(got.watch),
            page_audio_dir(),
            "وجهة المشاهدة المجلد المؤقّت لا مجلد المستخدم"
        );

        // (٣) والمُنفَّذ `Clip` لا احتياطي الإعدادات — حتى وإعداد المراقبة `"song"`.
        let s = Settings {
            watch_mode: "song".into(),
            ..Default::default()
        };
        let resolved = got.mode.unwrap_or(if s.watch_mode == "clip" {
            Mode::Clip
        } else {
            Mode::Song
        });
        assert_eq!(resolved, Mode::Clip, "وضعٌ صريح يغلب `watch_mode` مهما كان");
        teardown(&base);
    }

    #[test]
    fn empty_and_garbage_files_removed() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("poison");
        let (ctx, pending) = ctx_with();

        let p1 = write_req("req_empty.json", r#"{"type":"link","url":""}"#);
        dispatch_file(&p1, &ctx);
        assert!(!p1.exists(), "empty-url file must be removed");

        let p2 = write_req("req_garbage.json", "not json {{{");
        dispatch_file(&p2, &ctx);
        assert!(!p2.exists(), "unparseable file must be removed");

        let p3 = write_req("req_blank.json", "   \n");
        dispatch_file(&p3, &ctx);
        assert!(!p3.exists(), "blank file must be removed");

        assert_eq!(pending.load(Ordering::SeqCst), 0);
        teardown(&base);
    }

    #[test]
    fn cancel_removes_file_drains_queue_zeroes_pending() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("cancel");
        let (ctx, pending) = ctx_with();

        for i in 0..2 {
            let url = format!("https://example.invalid/c_{}_{}", nanos(), i);
            let p = write_req(
                &format!("req_q{i}.json"),
                &format!(r#"{{"type":"link","url":"{url}"}}"#),
            );
            dispatch_file(&p, &ctx);
        }
        assert_eq!(pending.load(Ordering::SeqCst), 2);

        let pc = write_req("cancel_x.json", r#"{"type":"cancel"}"#);
        dispatch_file(&pc, &ctx);
        assert!(!pc.exists(), "cancel file must be removed");
        assert_eq!(pending.load(Ordering::SeqCst), 0);
        assert!(
            ctx.job_rx
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .try_recv()
                .is_err(),
            "queue must be drained"
        );
        teardown(&base);
    }

    #[test]
    fn bridge_source_removal_rules() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("rm-src");
        let out_dir = requests_dir().join("HaramLite");
        std::fs::create_dir_all(&out_dir).unwrap();
        let src = out_dir.join("song.mp4");
        std::fs::write(&src, b"raw").unwrap();
        let vid = out_dir.join("song_(Clean)_haramlite.mp4");
        std::fs::write(&vid, b"clean").unwrap();

        assert!(should_remove_bridge_source(
            &src,
            &out_dir,
            std::slice::from_ref(&vid)
        ));
        // same file / no outputs / missing output → keep
        assert!(!should_remove_bridge_source(
            &src,
            &out_dir,
            std::slice::from_ref(&src)
        ));
        assert!(!should_remove_bridge_source(&src, &out_dir, &[]));
        assert!(!should_remove_bridge_source(
            &src,
            &out_dir,
            &[out_dir.join("gone.mp4")]
        ));
        // outside our managed folder → never touch (user files)
        let elsewhere = base.join("other.mp4");
        std::fs::write(&elsewhere, b"x").unwrap();
        assert!(!should_remove_bridge_source(&elsewhere, &out_dir, &[vid]));
        teardown(&base);
    }

    #[test]
    fn cold_start_grace_keeps_fresh_drops_with_zero_grace() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("grace");
        let dir = requests_dir();

        let fresh = dir.join("req_fresh.json");
        std::fs::write(
            &fresh,
            r#"{"type":"link","url":"https://example.invalid/fresh"}"#,
        )
        .unwrap();
        // `now` AFTER the write: the file must date at-or-before it.
        let now = std::time::SystemTime::now();
        clear_stale_requests(&dir, now, 3600);
        assert!(fresh.exists(), "fresh request must survive startup cleanup");

        clear_stale_requests(&dir, now, 0);
        assert!(
            !fresh.exists(),
            "with zero grace the file is stale and must go"
        );
        teardown(&base);
    }

    #[test]
    fn status_helpers_are_pure_and_honest() {
        // Manifest location composes under any base (production passes the
        // Tauri app-data dir — same dir `register` writes).
        let p = manifest_path_for(Path::new(r"C:\base"));
        assert_eq!(
            p.file_name().and_then(|n| n.to_str()),
            Some("com.harammute.haramlite.json")
        );
        assert!(p.to_string_lossy().contains("native-host"));
        // Four managed locations, stable order for logs.
        assert_eq!(registry_targets().len(), 4);
        // Only an exact match counts — missing/foreign never does.
        assert!(is_subkey_match(
            Some(r"C:\a\com.harammute.haramlite.json"),
            r"C:\a\com.harammute.haramlite.json"
        ));
        assert!(!is_subkey_match(None, r"C:\a\com.harammute.haramlite.json"));
        assert!(!is_subkey_match(
            Some(r"C:\other\host.json"),
            r"C:\a\com.harammute.haramlite.json"
        ));
        assert!(!is_subkey_match(
            Some(""),
            r"C:\a\com.harammute.haramlite.json"
        ));
    }

    /// Decision 3: page-audio slices are offset-clamped, hex-encoded and
    /// flagged done exactly at the end; oversized requests clamp to the cap.
    #[test]
    fn page_slices_clamp_encode_and_flag_done() {
        let bytes: Vec<u8> = (0..1024u32).map(|i| (i % 251) as u8).collect();
        let (off, hex, done) = slice_bytes(&bytes, 100, 64);
        assert_eq!(off, 100);
        assert!(!done);
        assert_eq!(hex.len(), 128);
        // hex round-trips byte-exact.
        let back: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(back, bytes[100..164]);
        // Past-end offset clamps to total and reports done with empty data.
        let (off2, hex2, done2) = slice_bytes(&bytes, 99999, 64);
        assert_eq!((off2, done2), (1024, true));
        assert!(hex2.is_empty());
        // Oversized length clamps to PAGE_SLICE_MAX, staying far under 1MB.
        let big = vec![0xABu8; PAGE_SLICE_MAX + 1000];
        let (_, hex3, done3) = slice_bytes(&big, 0, big.len());
        assert_eq!(hex3.len(), PAGE_SLICE_MAX * 2);
        assert!(!done3, "clamped end stops before total");
        assert!(hex3.len() < 1_000_000);
    }

    /// الدفعة ب (المرحلة ١ — شرط القبول): ملف مكتوب جزئياً ⇒ الشريحة تُخدَم
    /// بـ`done:false`، والـ`total` هو **المكتوب فعلاً** (ينمو بين النداءات).
    #[test]
    fn a_partially_written_page_audio_is_served_with_done_false() {
        let lock = test_serial();
        let _g = lock.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("hl_serve_grow_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.mp3");
        // أول نداء: نصف الملف مكتوب.
        let first = vec![0x11u8; 1000];
        std::fs::write(&path, &first).unwrap();
        let v = serve_slice_from(&path, false, 0, PAGE_SLICE_MAX).unwrap();
        assert_eq!(v["total"], 1000, "total = what is written now");
        assert_eq!(v["done"], false, "growing file is not done");
        assert_eq!(v["offset"], 0);
        // والنمو بين النداءين يُرى: النداء الثاني يقرأ الحجم الجديد.
        let second = vec![0x22u8; 2500];
        std::fs::write(&path, &second).unwrap();
        let v2 = serve_slice_from(&path, false, 1000, PAGE_SLICE_MAX).unwrap();
        assert_eq!(v2["total"], 2500, "total grew with the file");
        assert_eq!(v2["offset"], 1000);
        assert_eq!(v2["done"], false);
        // وبعد علم الإنتاج على الملف المكتمل ⇒ done صادقاً عند النهاية.
        let v3 = serve_slice_from(&path, true, 2000, PAGE_SLICE_MAX).unwrap();
        assert_eq!(v3["total"], 2500);
        assert_eq!(v3["done"], true);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// ملف مكتمل أكبر من شريحة واحدة: علم `produced` يميّز الاكتمال من أول شريحة
    /// حتى لو لم تبلغ `at_end` بعد ⇒ العميل يختار مسار Blob الكامل (`full`) بدل
    /// اعتباره ملفاً نامياً وفتح `MediaSource`.
    #[test]
    fn a_produced_multislice_page_audio_reports_produced_true_before_eof() {
        let lock = test_serial();
        let _g = lock.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("hl_serve_produced_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.mp3");
        let bytes = vec![0x33u8; 2500];
        std::fs::write(&path, &bytes).unwrap();

        let first = serve_slice_from(&path, true, 0, 1000).unwrap();
        assert_eq!(first["total"], 2500);
        assert_eq!(first["offset"], 0);
        assert_eq!(first["done"], false);
        assert_eq!(first["produced"], true);

        let last = serve_slice_from(&path, true, 2000, 1000).unwrap();
        assert_eq!(last["total"], 2500);
        assert_eq!(last["offset"], 2000);
        assert_eq!(last["done"], true);
        assert_eq!(last["produced"], true);

        let growing = serve_slice_from(&path, false, 0, 1000).unwrap();
        assert_eq!(growing["done"], false);
        assert_eq!(growing["produced"], false);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// ملف موجود بلا بايتات (الكاتب فتحه ولم يكتب) ⇒ مقطع فارغ بعلم الإنتاج،
    /// لا `engine_error`: الفشل «قبل أول بايت» هو غياب المسار وحده — والنصّ
    /// المعروف نفسه يقيسه حارس الإضافة الحيّ (RUST_NO_PAGE_AUDIO_MSG).
    #[test]
    fn an_empty_existing_page_audio_serves_an_empty_slice_with_the_flag() {
        let lock = test_serial();
        let _g = lock.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("hl_serve_empty_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.mp3");
        std::fs::write(&path, b"").unwrap();
        let v = serve_slice_from(&path, false, 0, PAGE_SLICE_MAX).unwrap();
        assert_eq!(v["total"], 0);
        assert_eq!(v["data"], "");
        assert_eq!(v["done"], false);
        // وغياب المسار كله يبقى الخطأ الوحيد بنصّه المثبَّت.
        let missing = serve_slice_from(&dir.join("nope.mp3"), true, 0, PAGE_SLICE_MAX);
        assert!(missing.is_err());
        assert!(missing.unwrap_err().contains("تعذر قراءة صوت الصفحة"));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    /// ٤أ/٣: قائمة الوحدات من **الحقيقة على القرص** — الملف النهائي وحده
    /// وحدةٌ مخدومة، والمقتطعات (`.part`/`tmp.wav`) والغريبة تُهمل،
    /// والترتيب بمراسي الشبكة لا بترتيب الكتابة.
    #[test]
    fn page_units_lists_only_final_units_sorted_by_anchor() {
        let lock = test_serial();
        let _g = lock.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("hl_units_list_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("unit-0003.mp3"), b"ccc").unwrap();
        std::fs::write(dir.join("unit-0001.mp3"), b"a").unwrap();
        std::fs::write(dir.join("unit-0002.mp3.part"), b"half").unwrap();
        std::fs::write(dir.join("unit-0004.tmp.wav"), b"wav").unwrap();
        std::fs::write(dir.join("unit-junk.mp3"), b"junk").unwrap();
        let units = list_page_units(&dir);
        assert_eq!(
            units,
            vec![
                crate::unit_sink::UnitInfo {
                    k: 1,
                    total: 1,
                    done: true
                },
                crate::unit_sink::UnitInfo {
                    k: 3,
                    total: 3,
                    done: true
                },
            ],
            "النهائيّ وحده يُعَد وحدة، والترتيب بالمرسي: {units:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ٤أ/٣: عقد شريحة الوحدة — `total` = حجم **تلك الوحدة** و`done` =
    /// اكتمال **تلك الوحدة**؛ والوحدة الغائبة استطلاعٌ هادئ (`done:false`
    /// بلا `data` ولا خطأ) لا رمزُ عطل يُترجم.
    #[test]
    fn a_unit_slice_serves_the_unit_contract_and_a_missing_unit_polls() {
        let lock = test_serial();
        let _g = lock.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("hl_units_slice_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("unit-0002.mp3"), b"0123456789").unwrap();
        let v = serve_unit_slice(&dir, 2, 8, PAGE_SLICE_MAX);
        assert_eq!(v["k"], 2);
        assert_eq!(v["total"], 10, "total = حجم الوحدة لا الكل");
        assert_eq!(v["offset"], 8);
        assert_eq!(v["data"], "3839", "hex البايتتين الباقيتين (8,9)");
        assert_eq!(v["done"], true, "وصول النهاية ⇒ اكتمال الوحدة");
        // شريحة تجاوزت الطول تُقصّ وتُعلن النهاية (عقد slice_bytes نفسه).
        let v2 = serve_unit_slice(&dir, 2, 9, 100);
        assert_eq!(v2["data"], "39");
        assert_eq!(v2["done"], true);
        // الوحدة الغائبة: لا خطأ — استطلاع.
        let v3 = serve_unit_slice(&dir, 7, 0, 10);
        assert_eq!(v3["k"], 7);
        assert_eq!(v3["total"], 0);
        assert_eq!(v3["data"], "");
        assert_eq!(v3["done"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// الكسح لا يمسّ وحدات الخطوة النهائية (يخدمها المشغّل)، ويمسّ غيرها
    /// كما كان — والوحدات يفرّغها بدءُ المهمّة التالية حصراً.
    #[test]
    fn the_sweep_keeps_final_unit_files_and_clears_everything_else() {
        let dir = std::env::temp_dir().join(format!("hl_units_sweep_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let unit = dir.join("unit-0001.mp3");
        let part = dir.join("unit-0002.mp3.part");
        let other = dir.join("page.mp3");
        std::fs::write(&unit, b"u").unwrap();
        std::fs::write(&part, b"p").unwrap();
        std::fs::write(&other, b"o").unwrap();
        assert!(
            !sweep_deletable(&unit, &dir, None),
            "الوحدة النهائية محفوظة"
        );
        assert!(sweep_deletable(&part, &dir, None), "النصف مكتمل يُكسح");
        assert!(sweep_deletable(&other, &dir, None), "غير الوحدات كما كان");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// إشارة «لا وحدات قادمة» تأتي من علم اكتمال المهمّة في الحالة —
    /// غيابُ `last` (أثناء التشغيل) أو غيابُ الحقل (حالات أقدم) ⇒ غير مكتملة.
    /// **ج-٣-تحوّل**: والمهمّة الجارية نفسها تكفي — بعد ج-٥ يُحافَظ على `last`
    /// المكتمل السابق أثناء المهمة، فكان الاكتمال القديم يُقرأ اكتمالاً
    /// للمهمّة الجارية فيقتل مضخّة الوحدات على بابها.
    #[test]
    fn run_done_reads_the_completion_flag_from_state() {
        assert!(
            !state_run_done(&serde_json::json!({ "running": {} })),
            "أثناء التشغيل: last مُصفَّر"
        );
        assert!(
            !state_run_done(&serde_json::json!({ "last": {} })),
            "حالة أقدم بلا الحقل"
        );
        assert!(!state_run_done(
            &serde_json::json!({ "last": { "page_audio_done": false } })
        ));
        assert!(state_run_done(
            &serde_json::json!({ "last": { "page_audio_done": true } })
        ));
        // ج-٣-تحوّل: مهمّة جارية (ولو بحقل `running` محفوظ كموضوع فارغ {} كما
        // تكتبه المواضع القديمة) ⇒ الوحدات ما تزال تُنتَج ⇒ غير مكتملة —
        // حتى مع `last` مكتمل محفوظ من الإكمال السابق (ج-٥).
        assert!(
            !state_run_done(&serde_json::json!({
                "running": { "name": "u", "stage": "separate", "pct": 0.5 },
                "last": { "page_audio_done": true, "ok": true }
            })),
            "مهمّة جارية مع last مكتمل محفوظ ⇒ الوحدات ما تزال تُنتَج"
        );
        assert!(
            !state_run_done(&serde_json::json!({
                "running": {},
                "last": { "page_audio_done": true }
            })),
            "حتى running كائن فارغ (لا null) يعني مهمّة قائمة"
        );
        assert!(state_run_done(&serde_json::json!({
            "running": null,
            "last": { "page_audio_done": true }
        }),));
    }

    /// **ج-٣-تحوّل**: حِمل `running` يحمل هوية الطلب (`url`) ووجهته (`watch`)
    /// ووضعه (`mode`) — هي ما تقرأه الصفحة لتفتح باب المشاهدة أثناء أول
    /// معالجة (`running.name` يتغيّر لاسم الملف بعد التنزيل فلا يصلح للمطابقة).
    #[test]
    fn running_payload_carries_the_request_identity() {
        let v = running_payload(
            "f.mp3",
            "separate",
            0.25,
            "https://youtu.be/xyz",
            true,
            Mode::Song,
        );
        assert_eq!(v["name"], "f.mp3");
        assert_eq!(v["stage"], "separate");
        assert_eq!(v["pct"], 0.25);
        assert_eq!(v["url"], "https://youtu.be/xyz", "عنوان الطلب كما وصل");
        assert_eq!(v["watch"], true);
        assert_eq!(v["mode"], "song", "الوضع الفعّال مسلسل snake_case");
        let clip = running_payload(
            "f.mp3",
            "normalize",
            0.0,
            "https://youtu.be/xyz",
            true,
            Mode::Clip,
        );
        assert_eq!(clip["mode"], "clip");
        assert_eq!(clip["watch"], true);
    }

    /// **§٢-١**: مذكرة سجل الصفحة ⇒ مستوى معروف ورسالة مقصوصة — والفارغة
    /// لا ملفاً لها (المضيف يردّ bad_input).
    #[test]
    fn log_note_clamps_level_and_length() {
        let ok = log_note_of(
            &serde_json::json!({ "type": "log", "level": "warn", "message": "سطر تشخيص" }),
        )
        .expect("مذكرة سليمة");
        assert_eq!(ok, ("warn".into(), "سطر تشخيص".into()));
        let def = log_note_of(&serde_json::json!({ "type": "log", "message": "x" }))
            .expect("غياب المستوى ⇒ info");
        assert_eq!(def.0, "info");
        let weird =
            log_note_of(&serde_json::json!({ "type": "log", "level": "alert", "message": "y" }))
                .expect("مستوى غريب ⇒ info لا رفض");
        assert_eq!(weird.0, "info");
        let long: String = "أ".repeat(LOG_NOTE_MAX_CHARS + 500);
        let cut = log_note_of(&serde_json::json!({ "type": "log", "message": long }))
            .expect("الرسالة الطويلة تُقص لا تُرفض");
        assert_eq!(cut.1.chars().count(), LOG_NOTE_MAX_CHARS);
        assert!(log_note_of(&serde_json::json!({ "type": "log", "message": "   " })).is_none());
        assert!(log_note_of(&serde_json::json!({ "type": "log" })).is_none());
    }

    /// **§٢-١**: ملف طلب من نوع `log` يُستهلك دائماً (لا يدور في المسح خمسة
    /// ثوانٍ) — والمذكرة الفارغة تُستهلك كذلك بلا أثر.
    #[test]
    fn a_log_request_file_is_consumed_not_looped() {
        let _guard = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("logreq");
        let (ctx, _pending) = ctx_with();
        let p1 = write_req(
            "req_log1.json",
            r#"{"type":"log","level":"info","message":"[watch] unit 3 served"}"#,
        );
        dispatch_file(&p1, &ctx);
        assert!(!p1.exists(), "مذكرة السجل تُستهلك كأي طلب");
        let p2 = write_req("req_log2.json", r#"{"type":"log","message":""}"#);
        dispatch_file(&p2, &ctx);
        assert!(!p2.exists(), "المذكرة الفارغة تُستهلك كذلك (لا دوران)");
        teardown(&base);
    }

    /// طلبُ الأولوية يُقرأ من الحالة كما وصل (واحد-أساس) — والغياب وحالات
    /// ما قبل الحقل ⇒ صفر = الترتيب الطبيعيّ.
    #[test]
    fn priority_request_reads_the_latest_request_from_state() {
        assert_eq!(
            state_priority_request(&serde_json::json!({ "running": {} })),
            0,
            "أثناء التشغيل قبل أي طلب: طبيعيّ"
        );
        assert_eq!(
            state_priority_request(&serde_json::json!({
                "last": { "page_audio_done": false, "page_priority": 41 }
            })),
            41,
            "آخرُ طلبٍ مخزَّن يفوز"
        );
        assert_eq!(
            state_priority_request(&serde_json::json!({ "last": {} })),
            0
        );
    }

    /// الدفعة ب (المرحلة ٣ — شرط القبول حرفياً): طابور `[1..6]` وأولوية على 4
    /// ⇒ `4,5,6,1,2,3` — تُخزَّن في الحالة ويُعاد الترتيب للصفحة. ورفض الضغط
    /// (بلا طلب) يبقى الترتيب الطبيعي (اختبار `segqueue` نفسه).
    #[test]
    fn a_priority_request_is_stored_and_the_order_is_returned() {
        let st = serde_json::json!({
            "last": {
                "page_audio": "C:\\tmp\\page.mp3",
                "page_segments": 6,
            }
        });
        let (next, order) = apply_priority(&st, 4).unwrap();
        assert_eq!(order, vec![4, 5, 6, 1, 2, 3]);
        assert_eq!(next["last"]["page_priority"], 4, "stored for the producer");
        // وآخر طلب يفوز (دوران على التسلسل الأصلي دائماً).
        let (_, order2) = apply_priority(&st, 2).unwrap();
        assert_eq!(order2, vec![2, 3, 4, 5, 6, 1]);
        // طلب خارج النطاق يُتجاهل ⇒ الترتيب الطبيعي هو المُعلَن للصفحة.
        let (next3, order3) = apply_priority(&st, 99).unwrap();
        assert_eq!(order3, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(next3["last"]["page_priority"], 99, "kept as received");
    }

    /// أولوية بلا صوت صفحة أصلاً ⇒ رفض مسمّى (bad_input)، وبلا عدد مقاطع
    /// معلَن ⇒ الطلب يُحفظ والترتيب فارغ (للمنتج القادم لا اليوم).
    #[test]
    fn priority_without_page_audio_is_refused_and_without_count_stores_only() {
        let none = serde_json::json!({ "running": null });
        let err = apply_priority(&none, 4).unwrap_err();
        assert!(err.contains("لا يوجد صوت صفحة"));
        let no_count = serde_json::json!({ "last": { "page_audio": "C:\\tmp\\p.mp3" } });
        let (next, order) = apply_priority(&no_count, 3).unwrap();
        assert!(order.is_empty(), "no producer count yet ⇒ no order claimed");
        assert_eq!(next["last"]["page_priority"], 3);
    }

    /// Decision 3: with no outputs at all there is simply no page-audio
    /// (watching unavailable) — never an error, never a invented path.
    #[test]
    fn page_audio_absent_without_outputs() {
        let o = crate::pipeline::PipelineOutput {
            vocals: None,
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: Vec::new(),
            seconds: 0.0,
        };
        assert!(ensure_page_audio(&o, &page_audio_dir(), Mode::Song).is_none());
        assert!(ensure_page_audio(&o, &page_audio_dir(), Mode::Clip).is_none());
    }

    /// **ب٢ — عقد `last`**: `mode` حاضر ويُميَّز، و`kept` يصف الملف المُسلَّم.
    ///
    /// **مُفسَده**: حذف سطر `"mode": mode,` من [`last_ok_payload`] ⇒ يسقط
    /// (يصير `last["mode"]` غائباً فيخلط المشغّل خريطة أغنية بخريطة clip).
    #[test]
    fn last_payload_carries_a_distinguishing_mode_and_the_served_map() {
        let song_map = vec![(0.0f64, 10.0), (20.0, 30.0)];
        let clip_map = vec![(0.0f64, 12.0), (18.0, 30.0)];
        let p = PathBuf::from("C:\\pa\\a.mp3");
        let mk = |m: &[(f64, f64)], mode: Mode| {
            last_ok_payload(&LastJob {
                name: "a.mp4",
                seconds: 12.5,
                vocals: Some(&p),
                video: None,
                page_audio: Some(&p),
                served_kept: m,
                mode,
                url: "https://youtu.be/x",
                page_units_degraded: None,
                page_segments: 1,
            })
        };
        let song = mk(&song_map, Mode::Song);
        let clip = mk(&clip_map, Mode::Clip);

        // (١) mode موجود ويُميَّز المسارين.
        assert_eq!(song["mode"], serde_json::json!("song"));
        assert_eq!(clip["mode"], serde_json::json!("clip"));
        assert_ne!(song["mode"], clip["mode"], "mode يجب أن يميّز المسارين");
        // (٢) kept يصف الملف المُسلَّم في الحالتين (لا فراغ في clip بعد القصّ).
        assert_eq!(song["kept"], serde_json::json!(song_map));
        assert_eq!(clip["kept"], serde_json::json!(clip_map));
        // (٣) page_kept حقل جديد: خريطة clip وحدها، وفارغ في مسار الأغنية.
        assert_eq!(song["page_kept"], serde_json::json!([]));
        assert_eq!(clip["page_kept"], serde_json::json!(clip_map));
        // (٤) خريطة فارغة ⇔ ملف كامل الطول (الثابت في review-0.2.9-cline §٤-٥).
        let uncut = mk(&[], Mode::Clip);
        assert_eq!(uncut["kept"], serde_json::json!([]));
        assert_eq!(uncut["page_kept"], serde_json::json!([]));
        // وحقول الحالة القديمة باقية كما كانت (تقادم تراكمي).
        assert_eq!(song["url"], serde_json::json!("https://youtu.be/x"));
        assert_eq!(song["ok"], serde_json::json!(true));
    }

    struct ReplyCaptureGuard;
    impl Drop for ReplyCaptureGuard {
        fn drop(&mut self) {
            TEST_REPLIES.with(|cell| {
                *cell.borrow_mut() = None;
            });
        }
    }

    fn capture_host_reply(msg: serde_json::Value) -> serde_json::Value {
        TEST_REPLIES.with(|cell| {
            *cell.borrow_mut() = Some(Vec::new());
        });
        let _guard = ReplyCaptureGuard;
        handle_host_message(&msg);
        TEST_REPLIES.with(|cell| {
            cell.borrow_mut()
                .as_mut()
                .and_then(|v| v.pop())
                .expect("handle_host_message must emit a reply")
        })
    }

    #[test]
    fn host_reports_bridge_disabled_and_refuses_operational_messages() {
        let _serial = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("bridge_disabled_gate");
        let disabled = Settings {
            bridge_enabled: false,
            ..Settings::default()
        };
        crate::settings::save(&data_dir(), &disabled).unwrap();
        write_state(&serde_json::json!({
            "running": { "url": "https://www.youtube.com/watch?v=old", "pct": 0.5 },
            "last": { "ok": true, "url": "https://www.youtube.com/watch?v=old" },
        }));

        let ping = capture_host_reply(serde_json::json!({ "id": 1, "type": "ping" }));
        assert_eq!(ping["ok"], serde_json::json!(true));
        assert_eq!(ping["id"], serde_json::json!(1));
        assert_eq!(ping["bridge_enabled"], serde_json::json!(false));

        let status = capture_host_reply(serde_json::json!({ "id": 2, "type": "status" }));
        assert_eq!(status["ok"], serde_json::json!(true));
        assert_eq!(status["bridge_enabled"], serde_json::json!(false));
        assert!(status["provider"].is_null());
        assert!(status["state"]["running"].is_null());
        assert!(status["state"]["last"].is_null());

        for (rid, msg) in [
            (
                3,
                serde_json::json!({ "id": 3, "type": "link", "url": "https://www.youtube.com/watch?v=abc" }),
            ),
            (4, serde_json::json!({ "id": 4, "type": "open_folder" })),
            (5, serde_json::json!({ "id": 5, "type": "cancel" })),
            (6, serde_json::json!({ "id": 6, "type": "result_file" })),
            (7, serde_json::json!({ "id": 7, "type": "page_units" })),
            (
                8,
                serde_json::json!({ "id": 8, "type": "log", "level": "info", "message": "hi" }),
            ),
        ] {
            let reply = capture_host_reply(msg);
            assert_eq!(reply["id"], serde_json::json!(rid));
            assert_eq!(reply["ok"], serde_json::json!(false));
            assert_eq!(reply["code"], serde_json::json!(E_BRIDGE_DISABLED));
        }

        let entries: Vec<_> = std::fs::read_dir(requests_dir())
            .map(|it| it.flatten().collect())
            .unwrap_or_default();
        assert!(
            entries.is_empty(),
            "disabled bridge must never enqueue requests or write logs"
        );
        teardown(&base);
    }

    #[test]
    fn host_allows_messages_when_bridge_enabled_default_or_true() {
        let _serial = test_serial().lock().unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("bridge_enabled_default");

        let ping = capture_host_reply(serde_json::json!({ "id": 10, "type": "ping" }));
        assert_eq!(ping["ok"], serde_json::json!(true));
        assert_eq!(ping["bridge_enabled"], serde_json::json!(true));

        let status = capture_host_reply(serde_json::json!({ "id": 11, "type": "status" }));
        assert_eq!(status["ok"], serde_json::json!(true));
        assert_eq!(status["bridge_enabled"], serde_json::json!(true));

        let link_empty =
            capture_host_reply(serde_json::json!({ "id": 12, "type": "link", "url": "" }));
        assert_eq!(link_empty["ok"], serde_json::json!(false));
        assert_eq!(link_empty["code"], serde_json::json!(E_BAD_INPUT));

        teardown(&base);
    }

    /// **ب٣ + ب٤ (طرفٌ لطرف — يحتاج ffmpeg)**: على **دالّة الإنتاج نفسها**
    /// ([`cut_page_audio`]): الخريطة المُسلَّمة تصف الملف المُسلَّم فعلاً، وملف
    /// المستخدم يبقى **كامل الطول بايتاً بايتاً**.
    ///
    /// مُهمَل في التشغيل العادي (يحتاج `bin/ffmpeg`) كبقيّة اختبارات الـe2e؛
    /// يُشغَّل بـ`cargo test -- --ignored`.
    #[test]
    fn e2e_clip_page_audio_is_cut_and_the_map_describes_the_cut_file() {
        if crate::media::resolve_tool("ffmpeg").is_err()
            || crate::media::resolve_tool("ffprobe").is_err()
        {
            if std::env::var_os("CI").is_some() {
                panic!(
                    "bin/ffmpeg.exe أو bin/ffprobe.exe مفقود في CI — يجب جلبه قبل تشغيل اختبارات Rust (node scripts/fetch-resources.cjs --only=model,ffmpeg,ffprobe)"
                );
            }
            eprintln!(
                "تخطٍّ محلي: bin/ffmpeg.exe أو bin/ffprobe.exe غير موجود — شغّل `pnpm fetch:resources` لتشغيل هذا الاختبار"
            );
            return;
        }
        let _serial = crate::paths::serial_guard();
        let dir = std::env::temp_dir().join(format!("hl_page_cut_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sr = 44100u32;

        // 2s نغمة / 2s صمت / 2s نغمة ⇒ فجوة وسطى واحدة.
        let mut l: Vec<f32> = Vec::with_capacity(sr as usize * 6);
        for loud in [true, false, true] {
            for i in 0..sr as usize * 2 {
                let t = i as f32 / sr as f32;
                l.push(if loud {
                    (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5
                } else {
                    0.0
                });
            }
        }
        let r = l.clone();
        // ملف «المستخدم»: هو **المصدر** الذي يجب ألا يُمَس.
        let user_file = dir.join("user_song.wav");
        crate::separator::write_wav_stereo_f32_pub(&user_file, &l, &r, sr).unwrap();
        let user_bytes = std::fs::read(&user_file).unwrap();

        let map =
            crate::silence::kept_ranges_sec(&l, &r, sr, &crate::silence::SilenceConfig::default());
        assert_eq!(map.len(), 2, "فجوة واحدة ⇒ مقطعان محفوظان: {map:?}");

        let served = cut_page_audio(&user_file, &map, &dir).expect("القصّ مع ffmpeg المتاح");
        // **ب٤**: ملف المستخدم لم يُمَس (بايتاً بايتاً) — وعد `i18n.ts:22`.
        assert_eq!(
            std::fs::read(&user_file).unwrap(),
            user_bytes,
            "ملف المستخدم كامل الطول ولا يُمَس"
        );
        assert_ne!(served.path, user_file, "المُسلَّم ملف آخر لا ملف المستخدم");

        // **ب٣**: مدّة الملف المُسلَّم (مقيسة من الملف نفسه بـffprobe) ≈ مجموع
        // الخريطة المُسلَّمة.
        let served_secs = crate::media::probe(&served.path)
            .map(|i| i.duration_secs)
            .unwrap_or(0.0);
        let kept_sum: f64 = served.kept.iter().map(|(a, b)| b - a).sum();
        assert!(served_secs > 0.0, "يجب قياس مدّة الملف المُسلَّم");
        assert!(
            (kept_sum - served_secs).abs() <= crate::playermap::MAP_TOLERANCE_SECS,
            "الخريطة لا تصف ملفها: keptSum={kept_sum:.3}s · المُسلَّم={served_secs:.3}s"
        );
        println!(
            "M6B-PAGE-CUT full={:.3}s kept_sum={kept_sum:.3}s served={served_secs:.3}s diff={:.4}s map={:?}",
            l.len() as f64 / sr as f64,
            kept_sum - served_secs,
            served.kept
        );
        // والفجوة حُذفت فعلاً: المُسلَّم أقصر من الأصل بنحو ثانيتين.
        assert!(
            (served_secs - 4.0).abs() < 0.5,
            "المُسلَّم يجب أن يكون ≈4s بعد حذف الفجوة: {served_secs:.3}s"
        );
        // والوسائط نُظّفت: لا wav باقٍ في المجلد.
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".wav") && n != "user_song.wav")
            .collect();
        assert!(leftovers.is_empty(), "وسائط لم تُنظَّف: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Negative test for ٤.ب.٤ (a): the sweep must be unable to delete anything
    /// outside the page-audio dir — an entry that merely lives somewhere else,
    /// or one level deeper, is not ours to remove.
    #[test]
    fn page_audio_sweep_never_reaches_outside_its_dir() {
        let dir = PathBuf::from("C:\\data").join("page-audio");
        let inside = dir.join("a.mp3");
        let other = dir.join("other.mp3");
        assert!(
            sweep_deletable(&inside, &dir, None),
            "a direct child of the dir is sweepable"
        );
        assert!(
            sweep_deletable(&inside, &dir, Some(&other)),
            "…even when another file is kept"
        );
        assert!(
            !sweep_deletable(&inside, &dir, Some(&inside)),
            "the file we keep must survive the sweep"
        );
        let outside = PathBuf::from("C:\\elsewhere").join("a.mp3");
        assert!(
            !sweep_deletable(&outside, &dir, None),
            "outside the dir: never"
        );
        assert!(
            !sweep_deletable(&dir.join("sub").join("a.mp3"), &dir, None),
            "a nested entry is not a direct child"
        );
        let sibling = PathBuf::from("C:\\data")
            .join("page-audio-old")
            .join("a.mp3");
        assert!(
            !sweep_deletable(&sibling, &dir, None),
            "a sibling sharing the prefix"
        );
    }

    /// Negative test for ٤.ب.٤ (b): extraction happens BEFORE the sweep, so a
    /// failed extraction can no longer delete the page-audio it was about to
    /// need (the old order wiped the folder first and left nothing behind).
    #[test]
    fn a_failed_page_audio_extraction_keeps_the_previous_file() {
        let dir = std::env::temp_dir().join(format!("hl_bridge_pa_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let previous = dir.join("previous.mp3");
        std::fs::write(&previous, b"old page audio").unwrap();

        // A video that cannot be decoded: ffmpeg (or the missing tool) fails.
        let o = crate::pipeline::PipelineOutput {
            vocals: None,
            instrumental: None,
            video: Some(dir.join("missing_input.mp4")),
            kept_ranges: Vec::new(),
            page_kept: Vec::new(),
            seconds: 0.0,
        };
        assert!(
            ensure_page_audio(&o, &dir, Mode::Song).is_none(),
            "extraction must fail here"
        );
        assert!(
            previous.is_file(),
            "the previous page-audio must survive a failed extraction"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── Native Messaging framing: the port is long-lived ─────────────────
    //
    // `native_host_entry` reads the REAL process stdin, so the only faithful
    // way to exercise its framing loop is to re-exec this test binary and give
    // it a pipe to read. The child half is inert unless the env marker is set,
    // so an ordinary `cargo test` run just sees it pass.

    #[test]
    fn native_host_child_runs_the_real_loop() {
        if std::env::var("HARAMLITE_NATIVE_HOST_CHILD").is_err() {
            return; // not the child: inert under a normal test run
        }
        assert_eq!(native_host_entry(), 0, "the host loop must exit cleanly");
    }

    /// One Native Messaging frame: 4-byte LE length + payload.
    fn nm_frame(body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(body);
        v
    }

    fn tail(s: &str) -> String {
        let total = s.chars().count();
        s.chars().skip(total.saturating_sub(400)).collect()
    }

    /// A live host process. Stdin stays OPEN for the whole test, exactly as the
    /// browser holds it, so the loop never sees an EOF-shortened stream.
    struct LiveHost {
        child: std::process::Child,
        stdin: Option<std::process::ChildStdin>,
        out: Arc<Mutex<String>>,
        reader: Option<std::thread::JoinHandle<()>>,
    }

    impl LiveHost {
        fn spawn(base: &Path) -> Self {
            use std::process::{Command, Stdio};
            let exe = std::env::current_exe().expect("current_exe");
            let mut child = Command::new(exe)
                .args([
                    "--exact",
                    "bridge::tests::native_host_child_runs_the_real_loop",
                    "--nocapture",
                ])
                .env("HARAMLITE_NATIVE_HOST_CHILD", "1")
                .env("HARAMLITE_DATA_DIR", base)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn the host loop in a child process");
            let stdin = child.stdin.take();
            let out = Arc::new(Mutex::new(String::new()));
            let sink = out.clone();
            let reader = child.stdout.take().map(|mut stdout| {
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 65536];
                    // Append as bytes arrive: the host answers while it runs,
                    // so a read-to-EOF buffer would hide every reply.
                    while let Ok(n) = stdout.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        sink.lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push_str(&String::from_utf8_lossy(&chunk[..n]));
                    }
                })
            });
            Self {
                child,
                stdin,
                out,
                reader,
            }
        }

        fn feed(&mut self, bytes: &[u8]) {
            let w = self.stdin.as_mut().expect("child stdin");
            w.write_all(bytes).expect("feed the host");
            w.flush().expect("flush");
        }

        fn seen(&self, needle: &str) -> bool {
            self.out
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(needle)
        }

        fn count(&self, needle: &str) -> usize {
            self.out
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .matches(needle)
                .count()
        }

        /// Wait for `needle` to appear, giving up after `ms`.
        fn wait_for(&self, needle: &str, ms: u64) -> bool {
            let deadline = std::time::Instant::now() + Duration::from_millis(ms);
            while std::time::Instant::now() < deadline {
                if self.seen(needle) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            self.seen(needle)
        }

        /// Kill the host and collect everything it wrote.
        fn finish(mut self) -> String {
            drop(self.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(h) = self.reader.take() {
                let _ = h.join();
            }
            self.out.lock().unwrap_or_else(|p| p.into_inner()).clone()
        }
    }

    /// A frame the host REFUSES must still be consumed whole. Otherwise its
    /// payload's first bytes are read as the next length, and every later
    /// message on this port is misread — the browser keeps ONE host process per
    /// `connectNative` port (browser-extension/background.js:30), so the port
    /// stays desynced for the session.
    #[test]
    fn refused_overlong_frame_must_not_desync_the_port() {
        let base = std::env::temp_dir().join(format!("hl_nm_desync_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);

        // An unknown message type: the host's reply echoes it, so seeing this
        // nonce proves the frame was parsed AND dispatched. No other byte in
        // the stream can produce it.
        let nonce = "NONCE_7f3a1c9d";
        let probe = nm_frame(format!(r#"{{"type":"{nonce}"}}"#).as_bytes());

        // Control — the input is sound: a lone probe is well-formed and IS
        // answered, so a failure below is the refused frame, not bad input.
        let mut host = LiveHost::spawn(&base);
        host.feed(&probe);
        let control_ok = host.wait_for(nonce, 5000);
        let control_out = host.finish();
        println!("control: lone well-formed probe answered = {control_ok}");
        assert!(
            control_ok,
            "control: a lone well-formed probe must be answered; child said: {}",
            tail(&control_out)
        );

        // Subject — ONE frame whose declared length is over the 1 MB cap
        // (bridge.rs:191), written in full: declared == actual, byte for byte
        // as a browser writes it. Then the very same probe.
        let declared = 1_000_001usize;
        let mut stream = (declared as u32).to_le_bytes().to_vec();
        stream.extend(std::iter::repeat_n(0xFFu8, declared));
        stream.extend_from_slice(&probe);

        let mut host = LiveHost::spawn(&base);
        host.feed(&stream);
        // The host is alive and did refuse that frame — so its silence about
        // the probe is the desync, not a dead or unstarted process.
        let refused = host.wait_for("bad message length", 5000);
        let answered = host.wait_for(nonce, 3000);
        let bad = host.count("bad message length");
        let out = host.finish();
        let _ = std::fs::remove_dir_all(&base);
        println!(
            "subject: over-cap frame refused = {refused}; probe answered = {answered}; \
             'bad message length' replies from that ONE frame = {bad}"
        );

        assert!(
            refused,
            "the host must refuse an over-cap frame; child said: {}",
            tail(&out)
        );
        assert!(
            answered,
            "port desynced: after ONE refused over-cap frame the next well-formed \
             message was never answered. One bad frame produced {bad} \
             'bad message length' replies — the loop read the payload as length \
             headers instead of draining it. Child tail: {}",
            tail(&out)
        );
    }

    /// `F-P1-16`: نقر رابط مكرر أثناء تشغيل watch لا يمسح `running` ولا يكتب
    /// `E_DUPLICATE_LINK` في `last` (فلا ينقلب `watch_media_disallowed`).
    #[test]
    fn f_p1_16_duplicate_link_while_running_preserves_running_and_last() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("fp1_16");
        let (ctx, pending) = ctx_with();
        let url = format!("https://www.youtube.com/watch?v=dup{}", nanos());

        let p1 = write_req(
            "req_first.json",
            &format!(r#"{{"type":"link","url":"{url}"}}"#),
        );
        dispatch_file(&p1, &ctx);
        assert_eq!(pending.load(Ordering::SeqCst), 1);

        // محاكاة مهمة مشاهدة جارية في `bridge_state.json`.
        let active_state = serde_json::json!({
            "running": {
                "name": "live.mp4",
                "stage": "separate",
                "pct": 0.4,
                "url": url,
                "watch": true,
                "mode": "song",
            },
            "queue": 0,
            "last": { "ok": true, "url": "https://www.youtube.com/watch?v=prev" }
        });
        write_state(&active_state);

        // طلب مكرر أثناء التشغيل.
        let p2 = write_req(
            "req_dup.json",
            &format!(r#"{{"type":"link","url":"{url}"}}"#),
        );
        dispatch_file(&p2, &ctx);

        let after = read_state();
        assert_eq!(
            after, active_state,
            "الرابط المكرر أثناء تشغيل مهمة يجب ألّا يمسح running أو يكتب E_DUPLICATE_LINK في last"
        );
        assert_eq!(
            pending.load(Ordering::SeqCst),
            1,
            "الرابط المكرر لا يُضاف للطابور"
        );

        forget_seen(&url);
        teardown(&base);
    }

    /// `F-P1-17`: `set_page_priority` لا يكتب `bridge_state.json` إطلاقاً، يكتب
    /// `priority.txt` ذرّياً عند `seg >= 1`، ويمسحه عند `seg == 0`.
    #[test]
    fn f_p1_17_set_page_priority_never_writes_bridge_state_and_clears_on_zero() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("fp1_17");
        let state_before = serde_json::json!({
            "running": {
                "name": "live.mp4",
                "stage": "separate",
                "pct": 0.25,
                "url": "https://www.youtube.com/watch?v=prio",
                "watch": true,
                "mode": "song"
            },
            "last": {
                "ok": true,
                "page_audio": "x.mp3",
                "page_segments": 5
            }
        });
        write_state(&state_before);
        let raw_before = std::fs::read(state_path()).unwrap();

        let order = set_page_priority(3).expect("أولوية المقطع 3");
        assert_eq!(order[0], 3);
        assert_eq!(read_priority_override(&page_audio_dir()), Some(3));
        assert_eq!(
            std::fs::read(state_path()).unwrap(),
            raw_before,
            "set_page_priority يجب ألّا يكتب bridge_state.json"
        );

        let order_reset = set_page_priority(0).expect("إعادة الترتيب الطبيعي");
        assert_eq!(order_reset, vec![1, 2, 3, 4, 5]);
        assert_eq!(
            read_priority_override(&page_audio_dir()),
            None,
            "seg == 0 يجب أن يمسح priority.txt"
        );
        assert!(
            !page_audio_dir().join(PRIORITY_OVERRIDE_FILE).exists(),
            "ملف priority.txt يجب أن يُحذف عند 0"
        );
        assert_eq!(
            std::fs::read(state_path()).unwrap(),
            raw_before,
            "bridge_state.json يبقى دون لمس بعد المسح أيضاً"
        );

        teardown(&base);
    }

    /// `F-P1-13c`: رسالة `"cancel"` تلغي مهمّة `"bridge"` المسجّلة في `slots` فوراً.
    #[test]
    fn f_p1_13c_cancel_request_cancels_registered_bridge_job() {
        let _serial = crate::paths::test_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = isolated_base("fp1_13c");
        let (ctx, _pending) = ctx_with();

        let early = slots::register_early("bridge", Some("https://example.invalid/live"));
        let token = early.token();
        assert!(!token.is_cancelled());

        let p = write_req("req_cancel.json", r#"{"type":"cancel"}"#);
        dispatch_file(&p, &ctx);

        assert!(
            token.is_cancelled(),
            "أمر cancel في الجسر يجب أن يلغي مهمة bridge المسجّلة في slots"
        );
        drop(early);
        teardown(&base);
    }
}

/// ── **مسبار الجاسوس المستقلّ (م٦-ب)** — اختبارات فقط، ولا سطر إنتاجي واحد ──
///
/// كُتب من نصّ المتطلَّب (`ARCHIVE/0.2.9PLAN.md` §٩-ب · `m6b-brief.md` §٣/§٥) ثم
/// صُفِّي على الالتزام المجمَّد `f1c5215`. وموضعه **داخل `bridge.rs`** لأن
/// `ensure_page_audio` و`cut_page_audio` و`last_ok_payload` **خاصّة بهذا الملف**
/// ولا تصل إليها وحدةٌ شقيقة مثل `m6b_clip_guard` — فالقياس على دالّة الإنتاج
/// نفسها لا على حارسٍ موازٍ لها.
#[cfg(test)]
mod m6b_spy_probe {
    use super::*;

    fn tools_available() -> bool {
        crate::media::resolve_tool("ffmpeg").is_ok()
            && crate::media::resolve_tool("ffprobe").is_ok()
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hl_m6b_spy_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("مجلد مؤقّت");
        p
    }

    /// ٦ ثوانٍ: نغمة ٢ / صمت ٢ / نغمة ٢ — فجوة وسطى واحدة (نفس شكل اختبار العامل).
    fn tone_silence_tone(sr: u32) -> (Vec<f32>, Vec<f32>) {
        let mut l: Vec<f32> = Vec::new();
        for loud in [true, false, true] {
            for i in 0..sr as usize * 2 {
                let t = i as f32 / sr as f32;
                l.push(if loud {
                    (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5
                } else {
                    0.0
                });
            }
        }
        (l.clone(), l)
    }

    /// **ب٢ + السؤال ٢**: عقد السلك يميّز المسارين، و`page_kept` **ليس مستقلاً عن
    /// `kept` على السلك**: في `clip` هما القيمة نفسها (`served_kept`) دائماً،
    /// والاختلاف يقع **بين المسارين** لا بين الحقلين.
    #[test]
    fn the_wire_contract_distinguishes_modes_and_page_kept_mirrors_kept_in_clip() {
        let song_map = vec![(0.0f64, 10.0), (20.0, 30.0)];
        let clip_map = vec![(0.0f64, 12.0), (18.0, 30.0)];
        let p = PathBuf::from("C:\\pa\\a.mp3");
        let mk = |m: &[(f64, f64)], mode: Mode| {
            last_ok_payload(&LastJob {
                name: "a.mp4",
                seconds: 12.5,
                vocals: Some(&p),
                video: None,
                page_audio: Some(&p),
                served_kept: m,
                mode,
                url: "https://youtu.be/x",
                page_units_degraded: None,
                page_segments: 1,
            })
        };
        let song = mk(&song_map, Mode::Song);
        let clip = mk(&clip_map, Mode::Clip);
        let uncut = mk(&[], Mode::Clip);

        assert_eq!(song["mode"], serde_json::json!("song"));
        assert_eq!(clip["mode"], serde_json::json!("clip"));
        assert_eq!(song["kept"], serde_json::json!(song_map));
        assert_eq!(clip["kept"], serde_json::json!(clip_map));
        assert_eq!(
            song["page_kept"],
            serde_json::json!([]),
            "أغنية: الحقل الجديد فارغ"
        );
        assert_eq!(
            clip["page_kept"], clip["kept"],
            "clip: الحقلان متطابقان دائماً"
        );
        assert_eq!(uncut["kept"], serde_json::json!([]));
        assert_eq!(uncut["page_kept"], serde_json::json!([]));
        println!(
            "M6B-SPY claim=b2 result=PASS mode_song={} mode_clip={} clip_kept_eq_page_kept={} song_page_kept_empty={}",
            song["mode"], clip["mode"], clip["page_kept"] == clip["kept"], song["page_kept"] == serde_json::json!([])
        );
    }

    /// **ب٣-وصل + ب٤ (طرفٌ لطرف على دالّة الإنتاج)**: `ensure_page_audio` في وضع
    /// `clip` يُسلِّم **نسخة مقصوصة**، وخريطتها المُسلَّمة هي **خريطة المصدر نفسها**،
    /// وطول المُسلَّم (مقيساً من الملف بـffprobe) = مجموع الخريطة، وملف المستخدم
    /// **لم يُمَس بايتاً واحداً**. وشكل المصدر هنا شكل الإنتاج: `o.vocals` في مجلد
    /// المستخدم، ومجلد صوت الصفحة **آخر**.
    #[test]
    fn clip_page_audio_is_a_cut_copy_whose_map_describes_the_served_file() {
        if !tools_available() {
            println!("M6B-SPY claim=b3+b4 status=UNMEASURED reason=ffmpeg-or-ffprobe-missing");
            return;
        }
        let _serial = crate::paths::serial_guard();
        let sr = 44100u32;
        let base = tmp_dir("page_cut");
        let user_dir = base.join("user_out");
        let pa_dir = base.join("page-audio");
        std::fs::create_dir_all(&user_dir).unwrap();
        std::fs::create_dir_all(&pa_dir).unwrap();

        let (l, r) = tone_silence_tone(sr);
        let src_wav = base.join("src.wav");
        crate::separator::write_wav_stereo_f32_pub(&src_wav, &l, &r, sr).unwrap();
        let user_file = crate::media::extract_audio(&src_wav, "mp3", &user_dir).expect("mp3");
        let before = std::fs::read(&user_file).unwrap();

        let map =
            crate::silence::kept_ranges_sec(&l, &r, sr, &crate::silence::SilenceConfig::default());
        assert_eq!(map.len(), 2, "فجوة وسطى واحدة ⇒ مقطعان محفوظان: {map:?}");
        let sum: f64 = map.iter().map(|(a, b)| b - a).sum();

        let o = crate::pipeline::PipelineOutput {
            vocals: Some(user_file.clone()),
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: map.clone(),
            seconds: 1.0,
        };
        let served = ensure_page_audio(&o, &pa_dir, Mode::Clip).expect("صوت الصفحة مُسلَّم");

        assert!(user_file.is_file(), "ملف المستخدم اختفى");
        assert_eq!(
            std::fs::read(&user_file).unwrap(),
            before,
            "ملف المستخدم تغيّر — وعد i18n.ts:22 منقوض"
        );
        assert_ne!(
            served.path, user_file,
            "المُسلَّم هو ملف المستخدم نفسه (بلا قصّ)"
        );
        assert_eq!(served.kept, map, "الخريطة المُسلَّمة ليست خريطة المصدر");
        let served_secs = crate::media::probe(&served.path)
            .map(|i| i.duration_secs)
            .unwrap_or(0.0);
        assert!(served_secs > 0.0, "لم تُقَس مدّة المُسلَّم");
        assert!(
            (served_secs - sum).abs() <= crate::playermap::MAP_TOLERANCE_SECS,
            "الخريطة لا تصف ملفها: keptSum={sum:.3}s · المُسلَّم={served_secs:.3}s"
        );
        assert!(
            (served_secs - 4.0).abs() < 0.5,
            "المُسلَّم يجب أن يكون ≈4s: {served_secs:.3}s"
        );

        let o_full = crate::pipeline::PipelineOutput {
            vocals: Some(user_file.clone()),
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: Vec::new(),
            seconds: 1.0,
        };
        let uncut = ensure_page_audio(&o_full, &pa_dir, Mode::Clip).expect("المصدر يُسلَّم");
        assert_eq!(uncut.path, user_file, "بلا خريطة: المصدر نفسه");
        assert!(uncut.kept.is_empty(), "بلا قصّ: لا خريطة");
        println!(
            "M6B-SPY claim=b3+b4 result=PASS full=6.000 kept_sum={sum:.3} served={served_secs:.3} map_ranges={} source_untouched=true",
            served.kept.len()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// **قيد مقيس في بوّابة النشر**: الفحص الثالث في
    /// [`crate::playermap::verified_map`] يقارن مجموع الخريطة بـ`served_secs`،
    /// و`served_secs` ناتج القصّ **بالخريطة نفسها** ⇒ المجموع = الطول بالبناء.
    /// فيكشف خريطة **خارجة المدى** ولا يكشف خريطة منزاحة داخل المدى.
    #[test]
    fn the_length_check_is_self_fulfilling_for_an_in_range_shifted_map() {
        if !tools_available() {
            println!("M6B-SPY claim=b3-limit status=UNMEASURED reason=ffmpeg-missing");
            return;
        }
        let _serial = crate::paths::serial_guard();
        let sr = 44100u32;
        let dir = tmp_dir("page_shift");
        let (l, r) = tone_silence_tone(sr);
        let user_file = dir.join("user_page.wav");
        crate::separator::write_wav_stereo_f32_pub(&user_file, &l, &r, sr).unwrap();

        let shifted = vec![(0.5f64, 2.5), (3.5, 5.5)];
        let sum: f64 = shifted.iter().map(|(a, b)| b - a).sum();
        let served = cut_page_audio(&user_file, &shifted, &dir).expect("القصّ بخريطة منزاحة");
        let served_secs = crate::media::probe(&served.path)
            .map(|i| i.duration_secs)
            .unwrap_or(0.0);
        assert!(
            (served_secs - sum).abs() <= crate::playermap::MAP_TOLERANCE_SECS,
            "المجموع = الطول بالبناء: keptSum={sum:.3}s · المُسلَّم={served_secs:.3}s"
        );
        assert_eq!(
            served.kept, shifted,
            "الخريطة المنزاحة نُشرت — وهو القيد المقيس (لا يميّز الانزياح داخل المدى)"
        );
        let oversized = vec![(0.0f64, 60.0)];
        assert!(
            cut_page_audio(&user_file, &oversized, &dir).is_none(),
            "خريطة تتجاوز الملف يجب أن تُرفض"
        );
        println!(
            "M6B-SPY claim=b3-limit result=PASS shifted_published=true shifted_sum={sum:.3} served={served_secs:.3} oversized_rejected=true"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **شرط مُضمَر مقيس**: `cut_page_audio` تقول «ملف المصدر لا يُمَس إطلاقاً»،
    /// لكن مسار القصّ يكتسح مجلد صوت الصفحة ([`sweep_page_audio_dir`]) ⇒ مصدرٌ
    /// **داخل ذلك المجلد** يُحذف. والضرر في الإنتاج صفر (مصدر فرع الصوت في مجلد
    /// المستخدم، ومصدر فرع الفيديو استخراجٌ مؤقّت بنيتُه الحذف) — فالدعوى صحيحة
    /// **بشرط** لا بإطلاق، والشرط مُعلَن هنا.
    #[test]
    fn the_page_dir_sweep_deletes_a_source_that_lives_inside_it() {
        if !tools_available() {
            println!("M6B-SPY claim=precondition status=UNMEASURED reason=ffmpeg-missing");
            return;
        }
        let _serial = crate::paths::serial_guard();
        let sr = 44100u32;
        let dir = tmp_dir("page_inside");
        let (l, r) = tone_silence_tone(sr);
        let source_inside = dir.join("user_page.wav");
        crate::separator::write_wav_stereo_f32_pub(&source_inside, &l, &r, sr).unwrap();
        let map =
            crate::silence::kept_ranges_sec(&l, &r, sr, &crate::silence::SilenceConfig::default());
        let o = crate::pipeline::PipelineOutput {
            vocals: Some(source_inside.clone()),
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: map,
            seconds: 1.0,
        };
        let served = ensure_page_audio(&o, &dir, Mode::Clip).expect("مُسلَّم");
        assert_ne!(served.path, source_inside);
        assert!(
            !source_inside.is_file(),
            "توقّعنا أن يكتسح المجلد المصدرَ الداخلي — تغيّر السلوك فحدِّث التقرير"
        );
        println!(
            "M6B-SPY claim=precondition result=PASS source_inside_page_dir_deleted=true note=production-sources-live-outside"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sweep_deletable_preserves_clip_chunks_and_manifest_until_clear() {
        let dir = tmp_dir("clip_sweep");
        let chunk0 = dir.join(crate::unit_sink::clip_chunk_file_name(0));
        let manifest = dir.join(crate::unit_sink::CLIP_CHUNKS_MANIFEST);
        let prio = dir.join(PRIORITY_OVERRIDE_FILE);
        let owner = dir.join(PAGE_UNITS_OWNER_FILE);
        let tmp_wav = dir.join("clip-chunk-0000.tmp.wav");
        let stale = dir.join("old_page.mp3");
        std::fs::write(&chunk0, b"c").unwrap();
        std::fs::write(&manifest, b"{}").unwrap();
        std::fs::write(&prio, b"2").unwrap();
        std::fs::write(&owner, b"https://youtu.be/abc").unwrap();
        std::fs::write(&tmp_wav, b"w").unwrap();
        std::fs::write(&stale, b"s").unwrap();

        assert!(!sweep_deletable(&chunk0, &dir, None));
        assert!(!sweep_deletable(&manifest, &dir, None));
        assert!(!sweep_deletable(&prio, &dir, None));
        assert!(!sweep_deletable(&owner, &dir, None));
        assert!(sweep_deletable(&tmp_wav, &dir, None));
        assert!(sweep_deletable(&stale, &dir, None));

        clear_page_units(&dir);
        assert!(!chunk0.exists());
        assert!(!manifest.exists());
        assert!(!prio.exists());
        assert!(!owner.exists());
        assert!(
            stale.exists(),
            "non-unit stale file swept by sweep_page_audio_dir only"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_file_slice_reads_arbitrary_offsets_without_full_load() {
        let dir = tmp_dir("seek_slice");
        let p = dir.join("sample.bin");
        let payload: Vec<u8> = (0u8..=255).collect();
        std::fs::write(&p, &payload).unwrap();

        let (total, off, hex, at_end) = read_file_slice(&p, 100, 16).unwrap();
        assert_eq!(total, 256);
        assert_eq!(off, 100);
        assert!(!at_end);
        assert_eq!(hex, encode_hex_lut(&payload[100..116]));

        let (total2, off2, hex2, at_end2) = read_file_slice(&p, 240, 64).unwrap();
        assert_eq!(total2, 256);
        assert_eq!(off2, 240);
        assert!(at_end2);
        assert_eq!(hex2, encode_hex_lut(&payload[240..256]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_priority_accepts_active_running_job_without_prior_last() {
        let running = serde_json::json!({
            "running": { "name": "live.mp4", "stage": "separate", "pct": 0.2 },
            "last": null,
        });
        let (next, order) = apply_priority(&running, 3).unwrap();
        assert!(order.is_empty());
        assert_eq!(next["running"]["page_priority"], 3);
        assert_eq!(state_priority_request(&next), 3);
    }

    #[test]
    fn try_concat_clip_chunks_stitches_valid_mp3_chunks_and_verifies_map() {
        if !tools_available() {
            eprintln!("skipping concat test: bin/ffmpeg missing");
            return;
        }
        let _serial = crate::paths::serial_guard();
        let dir = tmp_dir("clip_concat");
        let sr = 44100u32;
        // Build 2 chunks with internal silences so verified_map keeps non-empty ranges.
        let make_chunk = || {
            let mut l: Vec<f32> = (0..(sr as usize * 12 / 10))
                .map(|i| 0.5 * (i as f32 * 0.05).sin())
                .collect();
            l.extend(std::iter::repeat_n(0.0f32, sr as usize * 15 / 10));
            l.extend((0..(sr as usize * 13 / 10)).map(|i| 0.5 * (i as f32 * 0.05).sin()));
            [l.clone(), l]
        };
        let c0 = make_chunk();
        let c1 = make_chunk();
        let p0 = crate::segments::SegmentPlan {
            index: 0,
            emit_start: 0,
            emit_end: c0[0].len(),
            first_window: 0,
            last_window: 0,
        };
        let p1 = crate::segments::SegmentPlan {
            index: 1,
            emit_start: c0[0].len(),
            emit_end: c0[0].len() + c1[0].len(),
            first_window: 0,
            last_window: 0,
        };
        let mut enc = crate::unit_sink::ProductionClipChunkEncoder { dir: dir.clone() };
        let sink = crate::unit_sink::ClipChunkSink::new(
            &mut enc,
            Some(dir.join(crate::unit_sink::CLIP_CHUNKS_MANIFEST)),
        );
        use crate::separator::SegmentSink;
        sink.chunk_vocals_ready(&p0, &c0, sr).unwrap();
        sink.chunk_vocals_ready(&p1, &c1, sr).unwrap();
        sink.mark_done();

        let o = crate::pipeline::PipelineOutput {
            vocals: Some(dir.join("sample_out.wav")),
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: Vec::new(),
            seconds: 1.0,
        };
        let stitched = try_concat_clip_chunks(&o, &dir).expect("stitched PageAudio must succeed");
        assert!(stitched.path.is_file());
        assert!(!stitched.kept.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_page_audio_without_outputs_ignores_stale_clip_chunks() {
        if !tools_available() {
            eprintln!("skipping stale clip chunks test: bin/ffmpeg missing");
            return;
        }
        let _serial = crate::paths::serial_guard();
        let dir = tmp_dir("no_outputs_with_stale_chunks");
        let sr = 44100u32;
        let (l, r) = tone_silence_tone(sr);
        let plan = crate::segments::SegmentPlan {
            index: 0,
            emit_start: 0,
            emit_end: l.len(),
            first_window: 0,
            last_window: 0,
        };
        let mut enc = crate::unit_sink::ProductionClipChunkEncoder { dir: dir.clone() };
        let sink = crate::unit_sink::ClipChunkSink::new(
            &mut enc,
            Some(dir.join(crate::unit_sink::CLIP_CHUNKS_MANIFEST)),
        );
        use crate::separator::SegmentSink;
        sink.chunk_vocals_ready(&plan, &[l, r], sr).unwrap();
        sink.mark_done();

        let o = crate::pipeline::PipelineOutput {
            vocals: None,
            instrumental: None,
            video: None,
            kept_ranges: Vec::new(),
            page_kept: Vec::new(),
            seconds: 0.0,
        };
        assert!(ensure_page_audio(&o, &dir, Mode::Song).is_none());
        assert!(ensure_page_audio(&o, &dir, Mode::Clip).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_page_audio_for_job_clears_units_chunks_owner_and_aborted_media() {
        let dir = tmp_dir("reset_page_audio");
        let unit = dir.join("unit-0001.mp3");
        let chunk = dir.join(crate::unit_sink::clip_chunk_file_name(0));
        let manifest = dir.join(crate::unit_sink::CLIP_CHUNKS_MANIFEST);
        let owner = dir.join(PAGE_UNITS_OWNER_FILE);
        let aborted_media = dir.join("prev_video.webm");
        std::fs::write(&unit, b"u").unwrap();
        std::fs::write(&chunk, b"c").unwrap();
        std::fs::write(&manifest, b"{}").unwrap();
        std::fs::write(&owner, b"https://www.youtube.com/watch?v=old").unwrap();
        std::fs::write(&aborted_media, b"m").unwrap();

        reset_page_audio_for_job(&dir, "https://www.youtube.com/watch?v=new", true);
        assert!(!unit.exists());
        assert!(!chunk.exists());
        assert!(!manifest.exists());
        assert!(!aborted_media.exists());
        assert_eq!(
            read_page_units_owner(&dir).as_deref(),
            Some("https://www.youtube.com/watch?v=new")
        );

        reset_page_audio_for_job(&dir, "https://www.youtube.com/watch?v=savejob", false);
        assert!(read_page_units_owner(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clip_chunk_request_ownership_blocks_foreign_save_and_failed_runs() {
        let dir = tmp_dir("clip_chunk_ownership");
        // Active watch job owns vidA.
        let watch_state = serde_json::json!({
            "running": {
                "name": "a.mp3",
                "stage": "separate",
                "pct": 0.5,
                "url": "https://www.youtube.com/watch?v=vidA",
                "watch": true,
                "mode": "clip"
            },
            "last": null
        });
        assert!(
            !clip_chunk_request_is_foreign(&watch_state, &dir, Some("https://youtu.be/vidA")),
            "same video id must be allowed"
        );
        assert!(
            clip_chunk_request_is_foreign(
                &watch_state,
                &dir,
                Some("https://www.youtube.com/watch?v=vidB")
            ),
            "different video id must be foreign"
        );

        // Save job (watch: false) must block clip chunk serving.
        let save_state = serde_json::json!({
            "running": {
                "name": "a.mp4",
                "stage": "separate",
                "pct": 0.5,
                "url": "https://www.youtube.com/watch?v=vidA",
                "watch": false,
                "mode": "song"
            },
            "last": null
        });
        assert!(
            clip_chunk_request_is_foreign(
                &save_state,
                &dir,
                Some("https://www.youtube.com/watch?v=vidA")
            ),
            "save job must disallow clip chunks"
        );

        // Failed last job must block clip chunk serving.
        let failed_state = serde_json::json!({
            "running": null,
            "last": { "ok": false, "url": "https://www.youtube.com/watch?v=vidA" }
        });
        assert!(
            clip_chunk_request_is_foreign(
                &failed_state,
                &dir,
                Some("https://www.youtube.com/watch?v=vidA")
            ),
            "failed last job must disallow clip chunks"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_units_and_chunks_enforce_url_ownership_and_block_save_or_failed_runs() {
        let dir = tmp_dir("url_ownership");
        std::fs::write(dir.join("unit-0001.mp3"), b"u").unwrap();
        write_page_units_owner(&dir, "https://www.youtube.com/watch?v=vidA");

        // Active watch job for vidA serves units with vidA ownership.
        let active_watch = serde_json::json!({
            "running": {
                "url": "https://www.youtube.com/watch?v=vidA",
                "watch": true,
                "mode": "song",
            },
            "last": null,
        });
        let r_ok = page_units_reply(&active_watch, &dir);
        assert_eq!(r_ok["url"], "https://www.youtube.com/watch?v=vidA");
        assert_eq!(r_ok["units"].as_array().unwrap().len(), 1);
        assert_eq!(r_ok["runDone"], false);

        // Save job running on vidB (watch:false) blocks serving vidA units or chunks.
        let save_running = serde_json::json!({
            "running": {
                "url": "https://www.youtube.com/watch?v=vidB",
                "watch": false,
                "mode": "clip",
            },
            "last": null,
        });
        let r_save = page_units_reply(&save_running, &dir);
        assert!(r_save["units"].as_array().unwrap().is_empty());
        assert!(r_save["url"].is_null());
        let c_save = page_clip_chunks_reply(&save_running, &dir);
        assert!(c_save["chunks"].as_array().unwrap().is_empty());
        assert!(c_save["url"].is_null());

        // Cancelled or failed last job with no running job never exposes stale units.
        let cancelled = serde_json::json!({
            "running": null,
            "last": { "ok": false, "code": "cancelled_by_user" },
        });
        let r_cancel = page_units_reply(&cancelled, &dir);
        assert!(r_cancel["units"].as_array().unwrap().is_empty());
        assert_eq!(r_cancel["runDone"], true);
        assert!(r_cancel["url"].is_null());

        // Orphan units on disk without owner file or matching state produce url=null (fail-closed).
        let _ = std::fs::remove_file(dir.join(PAGE_UNITS_OWNER_FILE));
        let empty_state = serde_json::json!({ "running": null, "last": null });
        let r_orphan = page_units_reply(&empty_state, &dir);
        assert!(r_orphan["url"].is_null());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
