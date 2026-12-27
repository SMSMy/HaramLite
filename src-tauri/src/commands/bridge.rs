use crate::AppState;

/// Sprint E2: register HaramLite as a Native Messaging host for the given
/// browser (writes the host manifest + HKCU registry keys) and persist
/// `bridge_enabled = true`.
#[tauri::command]
pub(crate) async fn register_native_host(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    browser: String,
) -> Result<String, String> {
    let settings_arc = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let msg = crate::bridge::register(&app, &browser)?;
        let _guard = crate::settings::write_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut next = settings_arc
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        next.bridge_enabled = true;
        next.bridge_auto_asked = true;
        let app_data = crate::paths::data_dir();
        super::settings::persist_then_publish(&settings_arc, &next, |s| {
            crate::settings::save(&app_data, s).map_err(|e| e.to_string())
        })?;
        if let Ok(v) = serde_json::to_value(&next) {
            use tauri::Emitter;
            let _ = app.emit(
                "settings-changed",
                super::settings::redact_settings_value(v),
            );
        }
        Ok(msg)
    })
    .await
    .map_err(|e| e.to_string())?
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
pub(crate) fn bridge_status(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> serde_json::Value {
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
    ) = match crate::bridge::host_seen() {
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
        "enabled": setting_enabled && crate::bridge::is_registered(&app),
        "extension_now": extension_now,
        "extension_seen": extension_seen,
        "extension_minutes_ago": extension_minutes_ago,
        "extension_days_ago": extension_days_ago,
        "extension_origin": extension_origin,
    })
}

/// «الآن» = 5 دقائق — **دقائق لا شهر** (١-ب). لو صار 30 يوماً سقط اختبار
/// `host_recency_now_is_minutes_not_a_month`.
pub(crate) const HOST_NOW_SECS: u64 = 5 * 60;
/// وجود في السجلّ (30 يوم) — **ليس** «متصل الآن»؛ يُستعمل لعرض
/// «آخر اتصال قبل …» فقط. ولا يُستنتج الغياب بعده.
pub(crate) const HOST_PRESENCE_SECS: u64 = 30 * 24 * 3600;

/// «الآن» = **دقائق** (١-ب) — لا شهر. اتصال خلال [`HOST_NOW_SECS`] ⇒
/// `(now=true, seen=true)`؛ وخلال [`HOST_PRESENCE_SECS`] فقط ⇒
/// `(now=false, seen=true)` («آخر اتصال قبل …» بلا ادّعاء «الآن»)؛ وما
/// بعده ⇒ `(false, false)` — **ولا يُستنتج الغياب** (قاعدة `host_seen`).
///
/// **نقي** (`seen_within` نفسه) كي يُقاس بلا AppHandle — ومُفسِد «أعِد
/// الحدّ إلى 30 يوماً» يُسقط اختبارها.
pub(crate) fn classify_host_recency(ts: u64, now: u64) -> (bool, bool) {
    (
        crate::bridge::seen_within(ts, now, HOST_NOW_SECS),
        crate::bridge::seen_within(ts, now, HOST_PRESENCE_SECS),
    )
}

/// Sprint E3: checkbox-off path — keep Native Messaging host manifests/keys
/// registered so the extension can still tell "installed, integration off"
/// from "not installed", while persisting `bridge_enabled = false`.
#[tauri::command]
pub(crate) async fn unregister_native_host(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let settings_arc = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::bridge::ensure_registered();
        let _guard = crate::settings::write_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut next = settings_arc
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        next.bridge_enabled = false;
        next.bridge_auto_asked = true;
        let app_data = crate::paths::data_dir();
        super::settings::persist_then_publish(&settings_arc, &next, |s| {
            crate::settings::save(&app_data, s).map_err(|e| e.to_string())
        })?;
        if let Ok(v) = serde_json::to_value(&next) {
            use tauri::Emitter;
            let _ = app.emit(
                "settings-changed",
                super::settings::redact_settings_value(v),
            );
        }
        Ok("أُوقف التكامل مع المتصفح ✓".into())
    })
    .await
    .map_err(|e| e.to_string())?
}
