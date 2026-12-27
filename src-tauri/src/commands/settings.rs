use std::path::Path;
use std::sync::Mutex;

use crate::AppState;

/// مالك 2026-11-24/١٣ — نقية (مُختبرة): هل **مدخل الإزالة ميت**؟
/// `UninstallString` يشير إلى ملفٍ غير موجود ⇒ المثبّت القادم يجري مُزيله
/// المفقود فيفشل بـ"Unable to uninstall!" (قياس على جهاز المالك: مدخل
/// 0.2.8 بمجلدٍ مفقود عملاً بكل تثبيت قادم). القراءة: القسم الأول بين
/// علامتَي اقتباس هو الملف (المثبّتون يقتبسون ثم تلحق وسائط مثل `_?=`)،
/// وبلا اقتباس حتى أول مسافة. الصمت في الحالات الغامضة (بلا سطر/مسار
/// فارغ) — لا حكم بلا معرفة.
pub(crate) fn uninstall_entry_dead(
    uninstall_string: &str,
    exe_exists: &dyn Fn(&Path) -> bool,
) -> bool {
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
pub(crate) fn clean_dead_uninstall_entry() -> usize {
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

pub(crate) fn redact_settings_value(mut v: serde_json::Value) -> serde_json::Value {
    let has_token = v
        .get("telegram_token")
        .and_then(|s| s.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_api_hash = v
        .get("telegram_api_hash")
        .and_then(|s| s.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    v["telegram_token"] = serde_json::json!("");
    v["telegram_api_hash"] = serde_json::json!("");
    v["telegram_rotate_token"] = serde_json::Value::Null;
    v["has_telegram_token"] = serde_json::json!(has_token);
    v["has_telegram_api_hash"] = serde_json::json!(has_api_hash);
    v
}

pub(crate) fn clear_managed_if_manual_token_changed(
    current: &crate::settings::Settings,
    new: &mut crate::settings::Settings,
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
pub(crate) fn get_settings(state: tauri::State<'_, AppState>) -> Result<serde_json::Value, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    let v = serde_json::to_value(&*s).map_err(|e| e.to_string())?;
    Ok(redact_settings_value(v))
}

/// Audit 2026-09-15 (٤.ب.١): the file is the source of truth, so publish to
/// memory only **after** the write succeeded. Publishing first left a failed
/// write with the running app ahead of the disk (new values in memory, old
/// file on disk) and the error only reached `console.error` in the UI.
pub(crate) fn persist_then_publish(
    mem: &Mutex<crate::settings::Settings>,
    new: &crate::settings::Settings,
    save: impl FnOnce(&crate::settings::Settings) -> Result<(), String>,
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
pub(crate) async fn set_settings(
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
    let local_url_confirmed = value
        .get("telegram_local_url_confirmed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mem = state.settings.clone();
    let app_data = crate::paths::data_dir();
    // F-P1-18: hold settings::write_lock() across the entire read -> modify ->
    // save -> publish cycle inside spawn_blocking so concurrent writers
    // (set_settings, telegram_managed_rotate, pair_poll, auto-rotate) never
    // clobber each other.
    let new = tauri::async_runtime::spawn_blocking(
        move || -> Result<crate::settings::Settings, String> {
            let _guard = crate::settings::write_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let current = mem.lock().unwrap_or_else(|p| p.into_inner()).clone();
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
            let mut new: crate::settings::Settings =
                serde_json::from_value(value).map_err(|e| e.to_string())?;
            new.normalize();
            clear_managed_if_manual_token_changed(&current, &mut new, explicit_token_change);
            {
                let old_local = current.telegram_local_url.trim().to_string();
                let new_local = new.telegram_local_url.trim().to_string();
                if !new_local.is_empty() {
                    let changed = new_local != old_local;
                    let effective_confirmed = local_url_confirmed || !changed;
                    match crate::telegram::telegram_local_url_gate(
                        &new.telegram_local_url,
                        effective_confirmed,
                    ) {
                        crate::telegram::LocalUrlGate::Allow { warning } => {
                            if changed {
                                if let Some(w) = warning {
                                    tracing::warn!(target: "telegram", "{w}");
                                    crate::logging::push_line("warn", &w);
                                }
                            }
                        }
                        crate::telegram::LocalUrlGate::Refuse(reason) => {
                            return Err(reason);
                        }
                    }
                }
            }
            persist_then_publish(&mem, &new, |s| {
                crate::settings::save(&app_data, s).map_err(|e| e.to_string())
            })?;
            crate::watch_service::apply_settings(&new);
            crate::telegram::apply_settings(&new);
            Ok(new)
        },
    )
    .await
    .map_err(|e| e.to_string())??;
    // م١: سقف الفتحات إعداد حيّ — يُطبَّق على المهامّ **الجديدة** بلا إعادة
    // تشغيل، ولا يُقاطع المهامّ الجارية (وهو المضمون المقيس في `slots.rs`).
    crate::slots::set_limit(new.max_concurrent_jobs);
    crate::telegram::notify_limit_changed();
    // Tray labels follow the app language (no-op when nothing moved).
    crate::tray::refresh_lang(&app, &new.lang);
    use tauri::Emitter;
    let v = redact_settings_value(serde_json::to_value(&new).map_err(|e| e.to_string())?);
    let _ = app.emit("settings-changed", v.clone());
    Ok(v)
}

/// هل يشغّل ويندوز البرنامج مع الإقلاع؟ (يُقرأ من الريجستري مباشرة)
#[tauri::command]
pub(crate) fn autostart_status() -> serde_json::Value {
    serde_json::json!({ "enabled": crate::autostart::is_enabled() })
}

/// تفعيل/إلغاء التشغيل مع النظام. عند التفعيل يُكتب سطر الأمر مع
/// `--hidden-start` فيقلع البرنامج في الخلفية (بوت تيليجرام وتكامل
/// المتصفح) بلا فتح نافذة.
#[tauri::command]
pub(crate) fn set_autostart(on: bool) -> Result<serde_json::Value, String> {
    crate::autostart::set_enabled(on)?;
    Ok(serde_json::json!({ "enabled": crate::autostart::is_enabled() }))
}
