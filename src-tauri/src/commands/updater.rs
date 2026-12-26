use crate::logging::LogLine;

#[tauri::command]
pub(crate) fn ping() -> serde_json::Value {
    serde_json::json!({
        "app": "HaramLite",
        "version": env!("CARGO_PKG_VERSION"),
        "rust": rustc_version(),
    })
}

pub(crate) fn rustc_version() -> String {
    // Compile-time stamp of the toolchain that built us.
    option_env!("RUSTC_VERSION")
        .unwrap_or(env!("CARGO_PKG_RUST_VERSION"))
        .to_string()
}

#[tauri::command]
pub(crate) fn get_recent_logs(limit: usize) -> Vec<LogLine> {
    crate::logging::recent_logs(limit)
}

#[tauri::command]
pub(crate) fn push_log(level: String, message: String) {
    crate::logging::push_line(&level, &message);
}

#[tauri::command]
pub(crate) fn is_portable() -> bool {
    crate::paths::is_portable()
}

/// هـ.١/هـ.٤: فحص الإصدار من `releases/latest` على GitHub (بلا توقيع وبلا
/// `latest.json`). إصدار التطبيق الحالي يُقرأ من الحزمة نفسها —
/// `package_info().version`، أي `tauri.conf.json` — لا من سلسلة مكتوبة بيد،
/// فإصدار مُزوَّر في الإعداد يكفي لاختبار «إصدار أقدم يكتشف الأحدث» (هـ.٣).
/// `force=true` (زرّ الإعدادات) ينادي GitHub دائماً، و`force=false` (الإقلاع)
/// يقرأ كاش ٢٤ ساعة أولاً فلا نداء لكل إقلاع. Async + spawn_blocking كبقية
/// أوامر الشبكة (P1: نداء الشبكة لا يجلس على خيط الحلقة الرئيسية).
#[tauri::command]
pub(crate) async fn check_update(
    app: tauri::AppHandle,
    force: bool,
) -> Result<crate::update_check::UpdateStatus, String> {
    let current = app.package_info().version.to_string();
    let status =
        tauri::async_runtime::spawn_blocking(move || crate::update_check::check(&current, force))
            .await
            .map_err(|e| format!("update worker failed: {e}"))?;
    if status.update_available {
        crate::tray::set_update_available(&app, status.latest.as_deref());
    } else if status.error.is_none() {
        crate::tray::set_update_available(&app, None);
    }
    Ok(status)
}

#[tauri::command]
pub(crate) fn prepare_for_update() {
    crate::clear_crash_marker();
}

#[tauri::command]
pub(crate) fn relaunch_app(app: tauri::AppHandle) {
    crate::clear_crash_marker();
    app.restart();
}

/// Sprint B2: system notification for completion events. On Windows this
/// needs an AUMID + Start Menu shortcut (NSIS creates them; portable runs
/// may fail silently) — the frontend falls back to an in-app toast + sound.
#[tauri::command]
pub(crate) fn notify_done(
    app: tauri::AppHandle,
    title: String,
    body: String,
) -> Result<(), String> {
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
pub(crate) fn health_check_cmd() -> Vec<crate::repair::HealthRow> {
    crate::repair::health_rows()
}

/// Sprint C1: download + SHA-256 verify + atomically install one missing
/// component from the `assets-v1` GitHub release. Async + internal
/// spawn_blocking (P1: big download must never sit on the main loop thread).
#[tauri::command]
pub(crate) async fn repair_component(app: tauri::AppHandle, key: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Emitter;
        let path = crate::repair::repair(&key, &|p| {
            let _ = app.emit("repair-progress", p.clamp(0.0, 1.0));
        })?;
        Ok(path.display().to_string())
    })
    .await
    .map_err(|e| format!("repair worker failed: {e}"))?
}
