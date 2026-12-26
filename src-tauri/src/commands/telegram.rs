use crate::AppState;

/// Sprint T1: live Telegram worker state for the settings panel (running,
/// last error, queue, paired id, whether a pairing code is live).
#[tauri::command]
pub(crate) fn telegram_status() -> serde_json::Value {
    crate::telegram::status_json()
}

/// Sprint T1: the one-time pairing code shown in the panel. `force` mints a new
/// one (the previous code is invalidated); otherwise the live code is returned,
/// or a fresh one is minted when none is live.
#[tauri::command]
pub(crate) fn telegram_pairing_code(force: bool) -> serde_json::Value {
    crate::telegram::pairing_code(force)
}

/// م٥: «📊 إحصاءات» للمالك — الاسم · الـID · عدد الملفات · الحجم، **من الملف
/// وحده** (‏`<data_dir>/telegram/stats/<id>.json`) ولا يُحصي شيئاً آخر.
#[tauri::command]
pub(crate) fn telegram_stats(state: tauri::State<'_, AppState>) -> serde_json::Value {
    let owner = state
        .settings
        .lock()
        .map(|s| s.telegram_user_id.trim().parse::<i64>().ok())
        .unwrap_or(None);
    let id = owner.unwrap_or(0);
    let data = crate::paths::data_dir();
    let rec = crate::tg_stats::load(&data, id);
    serde_json::json!({
        "id": id,
        "name": rec.as_ref().map(|r| r.name.clone()).unwrap_or_default(),
        "files": rec.as_ref().map(|r| r.files).unwrap_or(0),
        "bytes": rec.as_ref().map(|r| r.bytes).unwrap_or(0),
        "known": rec.is_some(),
        "text": crate::tg_stats::text_for(id, rec.as_ref()),
    })
}

/// م٥: «استخدم اسم HaramLite وصورته للبوت» — نداء صريح بنتيجة صريحة: نجح
/// (‏وأي اسم سابق خُزِّن) أو **فشل مُسمّى بالسبب**، ولا ادّعاء قبل نجاح النداء.
#[tauri::command]
pub(crate) async fn telegram_set_bot_identity(enabled: bool) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::telegram::set_identity_now(enabled).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// م٥: «اضبط الأوامر» — `setMyCommands` بنطاق محادثة المالك و`deleteMyCommands`
/// للنطاق الافتراضي (صفر أوامر عامة)، بنتيجة صريحة.
#[tauri::command]
pub(crate) async fn telegram_set_commands() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        crate::telegram::set_commands_now().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn telegram_managed_pair_start() -> Result<serde_json::Value, String> {
    let gen = crate::tg_managed::begin_pair_generation();
    tauri::async_runtime::spawn_blocking(move || {
        let started = crate::tg_managed::start_managed_pairing(&crate::tg_managed::broker_url())?;
        let qr_svg = crate::tg_managed::render_qr_svg(&started.qr_url)?;
        if !crate::tg_managed::set_active_pair_session_if_current(
            gen,
            started.nonce,
            started.secret,
        ) {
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
pub(crate) fn telegram_managed_pair_cancel() {
    crate::tg_managed::clear_active_pair_session();
}

#[tauri::command]
pub(crate) async fn telegram_managed_pair_poll(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mem = state.settings.clone();
    let (res, changed_settings) = tauri::async_runtime::spawn_blocking(
        move || -> Result<(serde_json::Value, Option<crate::settings::Settings>), String> {
            let Some((nonce, secret)) = crate::tg_managed::get_active_pair_session() else {
                return Ok((serde_json::json!({ "status": "expired" }), None));
            };
            let broker = crate::tg_managed::broker_url();
            match crate::tg_managed::poll_managed_pairing(&broker, &nonce, &secret)? {
                crate::tg_managed::PollOutcome::AwaitingStart => {
                    Ok((serde_json::json!({ "status": "awaiting_start" }), None))
                }
                crate::tg_managed::PollOutcome::Pending => {
                    Ok((serde_json::json!({ "status": "pending" }), None))
                }
                crate::tg_managed::PollOutcome::Expired => {
                    crate::tg_managed::clear_active_pair_session();
                    Ok((serde_json::json!({ "status": "expired" }), None))
                }
                crate::tg_managed::PollOutcome::RetryLater { retry_after } => Ok((
                    serde_json::json!({ "status": "retry_later", "retry_after": retry_after }),
                    None,
                )),
                crate::tg_managed::PollOutcome::Delivered(payload) => {
                    let _guard = crate::settings::write_lock()
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    let app_data = crate::paths::data_dir();
                    let mut next = crate::settings::load(&app_data);
                    crate::tg_managed::apply_paired_payload(&mut next, &payload);
                    super::settings::persist_then_publish(&mem, &next, |s| {
                        crate::settings::save(&app_data, s).map_err(|e| e.to_string())
                    })?;
                    if let Err(e) =
                        crate::tg_managed::ack_managed_pairing(&broker, &nonce, &secret)
                    {
                        tracing::warn!(target: "telegram", "تم حفظ الاقتران وتعذّر إرسال ack للوسيط: {e}");
                    }
                    crate::tg_managed::clear_active_pair_session();
                    crate::telegram::apply_settings(&next);
                    let out = serde_json::json!({
                        "status": "delivered",
                        "bot_user_id": payload.bot_user_id,
                        "owner_user_id": payload.owner_user_id,
                    });
                    Ok((out, Some(next)))
                }
            }
        },
    )
    .await
    .map_err(|e| e.to_string())??;

    if let Some(updated) = changed_settings {
        use tauri::Emitter;
        let v = super::settings::redact_settings_value(
            serde_json::to_value(&updated).map_err(|e| e.to_string())?,
        );
        let _ = app.emit("settings-changed", v);
        let _ = app.emit("telegram-status", crate::telegram::status_json());
    }
    Ok(res)
}

#[tauri::command]
pub(crate) async fn telegram_managed_rotate(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mem = state.settings.clone();
    let updated = tauri::async_runtime::spawn_blocking(move || {
        let app_data = crate::paths::data_dir();
        let broker = crate::tg_managed::broker_url();
        match crate::tg_managed::try_rotate_managed_bot_and_ack_with_publish(
            &app_data,
            &broker,
            |saved| {
                let mut g = mem.lock().unwrap_or_else(|p| p.into_inner());
                *g = saved.clone();
            },
        ) {
            crate::tg_managed::RotateAttempt::Rotated(next) => {
                crate::telegram::apply_settings(&next);
                Ok::<crate::settings::Settings, String>(*next)
            }
            crate::tg_managed::RotateAttempt::RetryLater { detail, .. }
            | crate::tg_managed::RotateAttempt::Fatal(detail) => Err(detail),
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    use tauri::Emitter;
    let v = super::settings::redact_settings_value(
        serde_json::to_value(&updated).map_err(|e| e.to_string())?,
    );
    let _ = app.emit("settings-changed", v);
    let _ = app.emit("telegram-status", crate::telegram::status_json());
    Ok(serde_json::json!({ "ok": true }))
}
