use super::*;

// ── incoming updates (pure parsing) ─────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Link(String),
    File {
        file_id: String,
        name: String,
        size: u64,
    },
}

/// What a message means to us, if anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// A link to download, or a file the user attached.
    Job(Source),
    /// Anything else worth a short answer (`/start`, plain text, …).
    Smalltalk(String),
}

/// Extract the sender id, chat id and meaning from one `message` update.
pub fn parse_message(msg: &Value) -> Option<(i64, i64, Incoming)> {
    let from_id = msg
        .get("from")
        .and_then(|f| f.get("id"))
        .and_then(Value::as_i64)?;
    let chat_id = msg
        .get("chat")
        .and_then(|c| c.get("id"))
        .and_then(Value::as_i64)
        .unwrap_or(from_id);
    // A file wins over its own caption text.
    for key in ["video", "audio", "voice", "document"] {
        if let Some(f) = msg.get(key) {
            if let Some(id) = f.get("file_id").and_then(Value::as_str) {
                let name = f
                    .get("file_name")
                    .and_then(Value::as_str)
                    .or_else(|| msg.get("caption").and_then(Value::as_str))
                    .unwrap_or("media")
                    .to_string();
                let size = f.get("file_size").and_then(Value::as_u64).unwrap_or(0);
                return Some((
                    from_id,
                    chat_id,
                    Incoming::Job(Source::File {
                        file_id: id.to_string(),
                        name,
                        size,
                    }),
                ));
            }
        }
    }
    let text = msg.get("text").and_then(Value::as_str).unwrap_or("");
    if let Some(url) = find_url(text) {
        return Some((from_id, chat_id, Incoming::Job(Source::Link(url))));
    }
    Some((from_id, chat_id, Incoming::Smalltalk(text.to_string())))
}

pub(super) static LAST_AUTO_ROTATE_EPOCH: AtomicU64 = AtomicU64::new(0);
pub(super) const AUTO_ROTATE_COOLDOWN_SECS: u64 = 120;

pub(super) fn is_unauthorized_error(err: &str) -> bool {
    err.contains("HTTP 401") || err.contains("Unauthorized")
}

#[derive(Debug)]
pub(super) enum RecoveryAction {
    NotManaged,
    Recovered(Box<Settings>),
    RetryAfter { secs: u64, detail: String },
    StopWorker(String),
}

pub(super) const MAX_401_RETRY_WAITS: u8 = 2;

pub(super) fn try_managed_401_recovery_with<F>(
    managed: bool,
    already_tried: &mut bool,
    wait_retries: &mut u8,
    now_epoch: u64,
    last_epoch: &AtomicU64,
    rotate_fn: F,
) -> RecoveryAction
where
    F: FnOnce() -> crate::tg_managed::RotateAttempt,
{
    if !managed {
        return RecoveryAction::NotManaged;
    }
    let prev = last_epoch.load(Ordering::SeqCst);
    if *already_tried || (prev > 0 && now_epoch.saturating_sub(prev) < AUTO_ROTATE_COOLDOWN_SECS) {
        return RecoveryAction::StopWorker(
            "توقّف البوت: رفض تيليجرام التوكن (401) بعد استنفاد محاولة التدوير التلقائي — أعد الربط عبر QR أو أدخل توكناً يدوياً.".into(),
        );
    }
    match rotate_fn() {
        crate::tg_managed::RotateAttempt::Rotated(updated) => {
            *already_tried = true;
            last_epoch.store(now_epoch, Ordering::SeqCst);
            RecoveryAction::Recovered(updated)
        }
        crate::tg_managed::RotateAttempt::RetryLater {
            retry_after,
            detail,
        } => {
            if *wait_retries < MAX_401_RETRY_WAITS {
                *wait_retries += 1;
                RecoveryAction::RetryAfter {
                    secs: retry_after.clamp(1, 60),
                    detail,
                }
            } else {
                *already_tried = true;
                let e = detail;
                RecoveryAction::StopWorker(format!(
                    "توقّف البوت: فشل التدوير التلقائي بعد خطأ 401 ({e}) — أعد الربط عبر QR أو أدخل توكناً يدوياً."
                ))
            }
        }
        crate::tg_managed::RotateAttempt::Fatal(e) => {
            *already_tried = true;
            last_epoch.store(now_epoch, Ordering::SeqCst);
            RecoveryAction::StopWorker(format!(
                "توقّف البوت: فشل التدوير التلقائي بعد خطأ 401 ({e}) — أعد الربط عبر QR أو أدخل توكناً يدوياً."
            ))
        }
    }
}

pub(super) fn try_managed_401_recovery(
    managed: bool,
    already_tried: &mut bool,
    wait_retries: &mut u8,
) -> RecoveryAction {
    let now_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    try_managed_401_recovery_with(
        managed,
        already_tried,
        wait_retries,
        now_epoch,
        &LAST_AUTO_ROTATE_EPOCH,
        || {
            crate::tg_managed::try_rotate_managed_bot_and_ack_with_publish(
                &crate::paths::data_dir(),
                &crate::tg_managed::broker_url(),
                |saved| {
                    use tauri::Manager;
                    if let Some(app) = APP.get() {
                        if let Some(state) = app.try_state::<crate::AppState>() {
                            if let Ok(mut mem) = state.settings.lock() {
                                *mem = saved.clone();
                            }
                        }
                    }
                },
            )
        },
    )
}

pub(super) fn sleep_interruptible(secs: u64, stop: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(rem.min(Duration::from_millis(250)));
    }
}

pub(super) fn sync_rotated_settings(
    updated: &Settings,
    shared_cfg: &Arc<std::sync::RwLock<TgConfig>>,
) {
    use tauri::Emitter;
    if let Ok(mut g) = shared_cfg.write() {
        g.token = updated.telegram_token.clone();
    }
    if let Some(app) = APP.get() {
        if let Ok(v) = serde_json::to_value(updated) {
            let _ = app.emit("settings-changed", crate::redact_settings_value(v));
        }
    }
}

pub(super) fn clear_running_if_current(stop: &Arc<AtomicBool>) -> bool {
    // Lock order: handle() BEFORE status() (matches apply_settings).
    let guard = handle().lock().unwrap_or_else(|p| p.into_inner());
    let is_current = match guard.as_ref() {
        Some(rt) => Arc::ptr_eq(&rt.stop, stop),
        None => true,
    };
    if is_current {
        if let Ok(mut st) = status().lock() {
            st.running = false;
        }
    }
    is_current
}

pub(super) fn spawn_poll_thread(
    shared_cfg: Arc<std::sync::RwLock<TgConfig>>,
    stop: Arc<AtomicBool>,
    tx: Sender<Job>,
    oversize: Arc<Mutex<OversizeStore>>,
    poll_done: Arc<(Mutex<bool>, Condvar)>,
) {
    std::thread::Builder::new()
        .name("telegram-poll".into())
        .spawn(move || {
            use tauri::Emitter;
            let _done_guard = PollDoneGuard { done: poll_done };
            let rotated_401 = std::cell::Cell::new(false);
            let wait_retries_401 = std::cell::Cell::new(0u8);
            // أوامر البوت تُسجَّل عند كل تشغيل: قائمة `/help` **هي** قائمة
            // `setMyCommands`، فلا يُعلَن أمرٌ لا يعمل ولا يعمل أمرٌ لم يُعلَن.
            let cur_init = read_shared_cfg(&shared_cfg);
            let mut commands_registered = register_commands(&cur_init);
            // **هوية البوت مرة واحدة** (م٤): المنشن والردّ على رسالته يُقاسان
            // بها، وتعذّرها لا يُسقط البوت — يُسجَّل تحذير وتبقى الهوية فارغة
            // فتُقرأ الرسائل كما كانت (وضعٌ أضيق لا سلوك مخترع).
            let mut identity = fetch_identity(&cur_init);
            if !identity.known() {
                tracing::warn!(target: "telegram", "تعذّر قراءة هوية البوت (getMe) — المنشن لن يُعرَف");
            }
            // قائمة السماح (م٤): تُحمَّل من القرص مرة واحدة لكل عامل.
            let access = AccessStore::from_path(access_path(&crate::paths::data_dir()));
            tracing::info!(
                target: "telegram",
                "قائمة السماح: {} مدخلاً",
                access.entries.len()
            );
            // **ولغات المحادثات معها** (نظير قائمة السماح): يُقرأ الاختيار من
            // القرص عند كل إقلاع، فما يختاره المالك في `/lang` يبقى بعده.
            let langs = load_lang_store(&crate::paths::data_dir());
            tracing::info!(
                target: "telegram",
                "لغات المحادثات المحفوظة: {}",
                langs.entries.len()
            );
            // **ج1**: مزامنة التراكم قبل الحلقة — إسقاطُ الروابط المتراكمة
            // لا يُختصّ بمحاولةٍ واحدة تعثرت فيه الشبكة.
            let probe = || -> Result<i64, String> {
                let res = {
                    let cur = read_shared_cfg(&shared_cfg);
                    call(
                        &cur,
                        "getUpdates",
                        &json!({ "offset": -1 }),
                        Duration::from_secs(20),
                    )
                };
                match res {
                    Ok(v) => Ok(offset_of_updates(&v)),
                    Err(e) if is_unauthorized_error(&e) => loop {
                        let managed = read_shared_cfg(&shared_cfg).managed;
                        let mut tried = rotated_401.get();
                        let mut waits = wait_retries_401.get();
                        let act = try_managed_401_recovery(managed, &mut tried, &mut waits);
                        rotated_401.set(tried);
                        wait_retries_401.set(waits);
                        match act {
                            RecoveryAction::NotManaged => break Err(e),
                            RecoveryAction::Recovered(updated) => {
                                sync_rotated_settings(&updated, &shared_cfg);
                                let cur = read_shared_cfg(&shared_cfg);
                                break call(
                                    &cur,
                                    "getUpdates",
                                    &json!({ "offset": -1 }),
                                    Duration::from_secs(20),
                                )
                                .map(|v| offset_of_updates(&v));
                            }
                            RecoveryAction::RetryAfter { secs, detail } => {
                                tracing::warn!(
                                    target: "telegram",
                                    "تأجّل تدوير توكن البوت بعد خطأ 401 — إعادة المحاولة خلال {} ثانية ({detail})",
                                    secs
                                );
                                sleep_interruptible(secs, &stop);
                                if stop.load(Ordering::SeqCst) {
                                    break Err(e);
                                }
                            }
                            RecoveryAction::StopWorker(msg) => {
                                set_error(msg.clone());
                                let _ = clear_running_if_current(&stop);
                                stop.store(true, Ordering::SeqCst);
                                break Err(msg);
                            }
                        }
                    },
                    Err(e) => Err(e),
                }
            };
            let pause = || sleep_interruptible(5, &stop);
            let (mut offset, synced) = sync_backlog(&probe, &pause, &stop);
            if synced {
                if rotated_401.get() {
                    let cur = read_shared_cfg(&shared_cfg);
                    commands_registered = register_commands(&cur);
                    if !identity.known() {
                        identity = fetch_identity(&cur);
                    }
                }
                let mut poll = PollState {
                    identity,
                    access,
                    commands_registered,
                    ..Default::default()
                };
                while !stop.load(Ordering::SeqCst) {
                    // **م٢/ج5 — التطهير الدوري** في كل دورة (الاستطلاع طويل
                    // أصلاً فالتكلفة صفر عمليّاً): ما تجاوز عمره من معلَّقات
                    // وبطاقات يُمسح بسجلٍّ مسمّى، وأسئلة التجاوز المنتهية تطهر.
                    let cur = read_shared_cfg(&shared_cfg);
                    let _ = sweep_expired_at(&mut poll, now_ms());
                    purge_oversize(&cur, &oversize);
                    let poll_res = get_updates(&cur, offset);
                    match poll_res {
                        Ok(updates) => {
                            if rotated_401.get() {
                                rotated_401.set(false);
                                wait_retries_401.set(0);
                            }
                            if let Ok(mut st) = status().lock() {
                                st.last_error.clear();
                            }
                            for u in updates {
                                if let Some(id) = u.get("update_id").and_then(Value::as_i64) {
                                    offset = offset.max(id + 1);
                                }
                                if stop.load(Ordering::SeqCst) {
                                    break;
                                }
                                let cur_loop = read_shared_cfg(&shared_cfg);
                                handle_update_with_stop(&cur_loop, &mut poll, &oversize, &u, &tx, Some(stop.clone()));
                            }
                        }
                        Err(e) => {
                            if is_unauthorized_error(&e) {
                                let managed = read_shared_cfg(&shared_cfg).managed;
                                let mut tried = rotated_401.get();
                                let mut waits = wait_retries_401.get();
                                let act = try_managed_401_recovery(managed, &mut tried, &mut waits);
                                rotated_401.set(tried);
                                wait_retries_401.set(waits);
                                match act {
                                    RecoveryAction::Recovered(updated) => {
                                        sync_rotated_settings(&updated, &shared_cfg);
                                        if let Ok(mut st) = status().lock() {
                                            st.last_error.clear();
                                        }
                                        let _ = APP.get().map(|a| a.emit("telegram-status", status_json()));
                                        continue;
                                    }
                                    RecoveryAction::RetryAfter { secs, detail } => {
                                        tracing::warn!(
                                            target: "telegram",
                                            "تأجّل تدوير توكن البوت بعد خطأ 401 — إعادة المحاولة خلال {} ثانية ({detail})",
                                            secs
                                        );
                                        sleep_interruptible(secs, &stop);
                                        continue;
                                    }
                                    RecoveryAction::StopWorker(msg) => {
                                        set_error(msg);
                                        let _ = clear_running_if_current(&stop);
                                        break;
                                    }
                                    RecoveryAction::NotManaged => {}
                                }
                            }
                            set_error(e);
                            // Backoff: a bad token must not spin the CPU.
                            sleep_interruptible(5, &stop);
                        }
                    }
                }
            }
            if clear_running_if_current(&stop) {
                let _ = APP.get().map(|a| a.emit("telegram-status", status_json()));
            }
        })
        .ok();
}

// ── سؤال التجاوز: الحساب نقيّ والنصوص ثابتة (م٣/٤) ───────────────────────────

/// الحجم المتوقَّع بالميغابايت لمعدّلٍ ومدة — **معكوس الصيغة نفسها** المستعملة
/// في `media::target_video_kbps`/`target_audio_kbps` (‏`mb × 8192 / ث`)، فلا
/// رقمان لشيء واحد.
pub(super) fn projected_mb(kbps: u32, secs: f64) -> f64 {
    if crate::media::invalid_budget(secs) {
        return f64::INFINITY;
    }
    f64::from(kbps) * secs / 8192.0
}

/// ما يمكن عرضه لصاحب ناتجٍ تجاوز السقف. الصفر يعني «هذا الخيار غير ممكن»،
/// ولا يُعرض زرٌّ لا يفعل شيئاً (قاعدة المالك: ما يظهر يعمل).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OversizePlan {
    /// «🗜️ اضغط وأرسل»: إعادة ترميز **الفيديو** إلى هذا المعدّل، أو الصوت إن
    /// كان الناتج صوتاً. صفر = لا يدخل الهدف.
    pub shrink_kbps: u32,
    /// «🎧 أرسله صوتاً»: استخراج الصوت وضغطه إلى هذا المعدّل (ناتج فيديو فقط).
    pub audio_kbps: u32,
}

impl OversizePlan {
    pub fn can_shrink(&self) -> bool {
        self.shrink_kbps > 0
    }
    pub fn can_audio(&self) -> bool {
        self.audio_kbps > 0
    }
    /// هل يمكن إدخال هذا الناتج بالضغط إطلاقاً؟
    pub fn any(&self) -> bool {
        self.can_shrink() || self.can_audio()
    }
}

/// يخطّط ما يمكن عمله بناتجٍ تجاوز السقف: يحسب المعدّل الذي **يدخل الهدف
/// فعلاً** (لا الذي يُطلب فقط)، فلا يُعرض خيارٌ لا يبلغه.
///
/// ولناتج **فيديو**: «الضغط» إعادة ترميز الصورة، و«أرسله صوتاً» ضغط الصوت —
/// ولا يُعرض زرّ الصوت إذا لم يكن الصوت نفسه داخل الهدف. وإن لم يدخل الفيديو
/// بصورةٍ مشاهَدة (`MIN_WATCHABLE_VIDEO_KBPS`) فالزرّ الأول لا يُعرض أصلاً.
pub fn plan_oversize(duration_secs: f64, has_video: bool) -> OversizePlan {
    let audio_kbps = crate::media::target_audio_kbps(duration_secs, CLOUD_TARGET_MB);
    let audio_fits = audio_kbps > 0 && projected_mb(audio_kbps, duration_secs) <= CLOUD_TARGET_MB;
    if !has_video {
        // ناتج صوتي: «الضغط» هو إعادة ترميز الصوت نفسه، ولا معنى لزرّ «أرسله صوتاً».
        return OversizePlan {
            shrink_kbps: if audio_fits { audio_kbps } else { 0 },
            audio_kbps: 0,
        };
    }
    let video_kbps = crate::media::target_video_kbps(duration_secs, CLOUD_TARGET_MB, AUDIO_KBPS);
    let video_fits = video_kbps >= MIN_WATCHABLE_VIDEO_KBPS
        && projected_mb(video_kbps.saturating_add(AUDIO_KBPS), duration_secs) <= CLOUD_TARGET_MB;
    OversizePlan {
        shrink_kbps: if video_fits { video_kbps } else { 0 },
        audio_kbps: if audio_fits { audio_kbps } else { 0 },
    }
}

/// نصّ سؤال التجاوز. **يقول ما سيقع** ولا يَعِد بخيارٍ لا يبلغ الهدف، ويُصرّح
/// بأن الملف باقٍ في مجلد النتائج (لا حذف — شرط قبول م٣).
pub fn oversize_text(bytes: u64, file: &str, plan: &OversizePlan) -> String {
    let head = format!(
        "⚠️ الناتج {} — {file}\nيتجاوز حدّ الإرسال في تلغرام ({}).\n\
         الملف محفوظ في مجلد النتائج ولن يُحذف.",
        human_mb(bytes),
        human_mb(CLOUD_SEND_MAX_BYTES)
    );
    if plan.any() {
        format!("{head}\n\nاختر ما تريد:")
    } else {
        format!(
            "{head}\n\n✗ ولا يمكن إدخاله بالضغط: أطول من أن يحمله أدنى معدّل صوتي \
             ({} كيلوبت، والهدف {} م.ب).\n\
             ارفع الحدّ بخادم Bot API محلي (زرّ «كيف أرفع الحدّ؟»)، أو أرسل مقطعاً أقصر، \
             أو خُذ الملف من مجلد النتائج على الجهاز.",
            crate::media::MIN_AUDIO_KBPS,
            CLOUD_TARGET_MB.round() as u32
        )
    }
}

/// الدليل — **معلوماتي فقط** (ت٥): لا رابط يُفتح تلقائياً ولا إجراء يتّخذ،
/// والسؤال يبقى قائماً.
pub fn oversize_guide_text() -> String {
    format!(
        "ℹ️ كيف أرفع الحدّ؟\n\n\
         • حدّ تلغرام السحابي للبوت: {} إرسالاً و{} استقبالاً — وهو حدّ الخدمة، \
         لا إعداد في هذا البرنامج.\n\
         • الحلّ الرسمي: تشغيل خادم Bot API محلي (‏telegram-bot-api) على الجهاز، \
         فيصير الحدّ 2000 م.ب.\n\
         • وبعد تشغيله: الإعدادات ← تيليجرام ← «عنوان الخادم المحلي» \
         (مثال: {LOCAL_SERVER_HINT}).\n\n\
         وهذا الزرّ معلومة لا إجراء: لا يرسل شيئاً ولا يغيّر إعداداً.\n\
         ولا أقسّم الناتج إلى أجزاء — قرار المالك.",
        human_mb(CLOUD_SEND_MAX_BYTES),
        human_mb(CLOUD_DOWNLOAD_MAX_BYTES)
    )
}

/// لوحة أزرار السؤال: زرٌّ لكل فعل **ممكن**، ثم الدليل، ثم الإلغاء.
pub(super) fn oversize_keyboard(plan: &OversizePlan) -> Value {
    let mut actions: Vec<Value> = Vec::new();
    if plan.can_shrink() {
        actions.push(json!({
            "text": format!("🗜️ اضغط وأرسل (حتى ~{} م.ب)", CLOUD_TARGET_MB.round() as u32),
            "callback_data": "oversize:shrink",
        }));
    }
    if plan.can_audio() {
        actions.push(json!({ "text": "🎧 أرسله صوتاً", "callback_data": "oversize:audio" }));
    }
    let mut rows: Vec<Value> = Vec::new();
    if !actions.is_empty() {
        rows.push(Value::Array(actions));
    }
    rows.push(json!([{ "text": "ℹ️ كيف أرفع الحدّ؟", "callback_data": "oversize:help" }]));
    rows.push(json!([{ "text": "❌ إلغاء", "callback_data": "oversize:cancel" }]));
    json!({ "inline_keyboard": rows })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OversizeAction {
    Shrink,
    Audio,
    Help,
    Cancel,
}

/// `oversize:<action>` — الأزرار تحمل **الفعل وحده**، ورسالةُ السؤال نفسها هي
/// المفتاح (تأتي في `callback_query.message.message_id`) فلا يمكن أن يُطبَّق
/// فعلٌ على سؤالٍ آخر.
pub(super) fn parse_oversize_action(data: &str) -> Option<OversizeAction> {
    match data.strip_prefix("oversize:")? {
        "shrink" => Some(OversizeAction::Shrink),
        "audio" => Some(OversizeAction::Audio),
        "help" => Some(OversizeAction::Help),
        "cancel" => Some(OversizeAction::Cancel),
        _ => None,
    }
}

/// كل ما يحتاجه طرحُ سؤال التجاوز — يُبنى في `run_job` ويُمرَّر مجموعةً واحدة
/// (بدل أحد عشر معاملاً تخطئ في ترتيبها).
pub(super) struct OversizeAsk<'a> {
    pub(super) chat_id: i64,
    /// **صاحب الناتج** (م٤): ضغطةٌ من غيره تُرفض قبل أن تستهلك السؤال.
    pub(super) user_id: i64,
    /// اسمه المعروض (م٥): يُكتب في سجلّ الإحصاءات عند تسليم المضغوط.
    pub(super) user: &'a str,
    pub(super) src_msg_id: i64,
    /// الناتج في **مجلد النتائج** — لا وسيطاً في مجلد مؤقّت يُمحى.
    pub(super) produced: &'a Path,
    pub(super) duration_secs: f64,
    pub(super) has_video: bool,
    pub(super) bytes: u64,
    pub(super) height: Option<u32>,
    pub(super) file: &'a str,
}

/// يطرح السؤال ويسجّله. **ويُطرح في كل مرّة**: لا حقل يحفظ جواباً سابقاً،
/// ولا فرع يقرأ تفضيلاً — فمُفسِد «تخزين الاختيار» لا يجد ما يخزّنه.
pub(super) fn ask_oversize(
    cfg: &TgConfig,
    store: &Arc<Mutex<OversizeStore>>,
    ask: OversizeAsk<'_>,
) -> Result<(), String> {
    let plan = plan_oversize(ask.duration_secs, ask.has_video);
    let text = oversize_text(ask.bytes, ask.file, &plan);
    // رسالة مستقلة **ردٌّ على رسالة المستخدم**: رسالة الحالة تحمل تقدّم معالجةٍ
    // جرت فعلاً، ولو حُرِّرت إلى سؤالٍ لضاع أثرها.
    //
    // **ويُنتظَر معرّفها** (م٤): هو مفتاح مدخل السؤال في السِجلّ. والانتظار هنا
    // على **خيط مهمّة** لا على خيط الاستطلاع، فقراءة التحديثات (ومعها `/kill`)
    // لا تتأثّر.
    let qid = send_message_wait_id(
        cfg,
        ask.chat_id,
        &text,
        Some(oversize_keyboard(&plan)),
        Some(ask.src_msg_id),
    )?;
    store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(Oversize {
            chat_id: ask.chat_id,
            user_id: ask.user_id,
            user: ask.user.to_string(),
            msg_id: qid,
            src_msg_id: ask.src_msg_id,
            path: ask.produced.to_path_buf(),
            bytes: ask.bytes,
            duration_secs: ask.duration_secs,
            has_video: ask.has_video,
            height: ask.height,
            file: ask.file.to_string(),
            asked: Instant::now(),
        });
    Ok(())
}

/// يُزيل الأسئلة المنتهية **ويُعلن ذلك** — لا إسقاط صامت، **والملف يبقى**.
pub(super) fn purge_oversize(cfg: &TgConfig, store: &Arc<Mutex<OversizeStore>>) {
    purge_oversize_at(cfg, store, Instant::now());
}

/// المسار نفسه بـ`now` **معامل** — فيُقاس انتهاء المدة بلا انتظار حقيقي ولا كسر
/// ساعة.
///
/// **والعطل الذي وُلد منه هذا الفصل (مقيس)**: `Instant` في ويندوز لا يمتدّ قبل
/// **إقلاع الجهاز**، وكان الاختبار يبني «سؤالاً منتهياً» بـ`now - OVERSIZE_TTL`
/// (‏1800 ث) — فذعر على جهاز **زمن إقلاعه 19 دقيقة**:
/// `overflow when subtracting duration from instant` (‏`std/src/time.rs:445`).
/// فالصواب **تقديم الساعة** (`Instant + Duration` لا يذعر أبداً) لا إرجاعها:
/// الاختبار يُدرج السؤال عند `now` ثم يُنادى بـ`now + TTL + 1s` ⇒ **مقيس على أي
/// جهاز**، وبنفس شيفرة الإنتاج.
pub(super) fn purge_oversize_at(cfg: &TgConfig, store: &Arc<Mutex<OversizeStore>>, now: Instant) {
    let dead = store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .purge_expired(now);
    for o in dead {
        let _ = edit_message_kb(
            cfg,
            o.chat_id,
            o.msg_id,
            &format!(
                "⌛ انتهت صلاحية سؤال الضغط ({} دقيقة).\n\
                 الناتج باقٍ في مجلد النتائج ولم يُحذف: أعد إرسال الملف إن أردت المحاولة.",
                OVERSIZE_TTL.as_secs() / 60
            ),
            None,
        );
        tracing::info!(target: "telegram", "انتهت صلاحية سؤال تجاوز للـ{}", o.chat_id);
    }
}

/// ينفّذ ما اختاره صاحب الناتج: يضغط ثم يُرسل في خيط **مستقل**.
///
/// **ولماذا خيط مستقل**: الضغط يستغرق دقائق، وهذا النداء يقع على **خيط تحديثات
/// البوت** — فلو ضغط هنا لتوقّف `/status` و`/kill` وكل المحادثة حتى ينتهي
/// (وهو الدرس نفسه المسجَّل في `CANCEL_CONFIRM_WAIT`).
pub(super) static OVERSIZE_ACTIVE: AtomicUsize = AtomicUsize::new(0);
pub(super) const MAX_OVERSIZE_WORKERS: usize = 2;

pub(super) struct OversizeWorkerGuard;

impl Drop for OversizeWorkerGuard {
    fn drop(&mut self) {
        OVERSIZE_ACTIVE
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some(v.saturating_sub(1))
            })
            .ok();
    }
}

pub(super) fn run_oversize_action_with_stop(
    cfg: &TgConfig,
    chat_id: i64,
    msg_id: i64,
    entry: Oversize,
    want_audio: bool,
    stop: Option<&AtomicBool>,
) {
    let is_cancelled = || stop.map(|s| s.load(Ordering::SeqCst)).unwrap_or(false);
    let _early = slots::register_early(
        &job_label(chat_id, entry.user_id),
        Some(&entry.path.to_string_lossy()),
    );
    let cancel = _early.cancel_flag();
    if is_cancelled() {
        cancel.store(true, Ordering::SeqCst);
    }
    if is_cancelled() || cancel.load(Ordering::SeqCst) {
        let _ = edit_message_kb(cfg, chat_id, msg_id, CANCELLED_TEXT, Some(no_keyboard()));
        return;
    }
    let mut scratch = ScratchGuard::default();
    let dir = scratch_dir(&crate::paths::data_dir());
    let plan = plan_oversize(entry.duration_secs, entry.has_video);
    let kbps = if want_audio {
        plan.audio_kbps
    } else {
        plan.shrink_kbps
    };
    if kbps == 0 {
        let _ = edit_message_kb(
            cfg,
            chat_id,
            msg_id,
            "✗ تعذّر الضغط إلى داخل الحدّ — الناتج الأصلي باقٍ في مجلد النتائج.",
            Some(no_keyboard()),
        );
        return;
    }
    // الناتج الأصلي **لا يُلمس ولا يُحذف**؛ والمضغوط وسيطٌ مؤقّت يُنظَّف بعد الإرسال.
    let made = if want_audio || !entry.has_video {
        let dest = dir.join(format!("ov_{}_audio.mp3", nanos()));
        crate::media::compress_audio(&entry.path, &dest, kbps).map_err(|e| e.to_string())
    } else {
        let dest = dir.join(format!("ov_{}_small.mp4", nanos()));
        crate::media::transcode_to_bitrate(&entry.path, &dest, kbps, AUDIO_KBPS, entry.height)
            .map_err(|e| e.to_string())
    };
    if is_cancelled() || cancel.load(Ordering::SeqCst) {
        let _ = edit_message_kb(cfg, chat_id, msg_id, CANCELLED_TEXT, Some(no_keyboard()));
        return;
    }
    let small = match made {
        Ok(p) => {
            scratch.track(&p);
            p
        }
        Err(e) => {
            let _ = edit_message_kb(
                cfg,
                chat_id,
                msg_id,
                &format!("✗ تعذّر الضغط: {e}\nالناتج الأصلي باقٍ في مجلد النتائج."),
                Some(no_keyboard()),
            );
            return;
        }
    };
    let bytes = std::fs::metadata(&small).map(|m| m.len()).unwrap_or(0);
    if bytes > CLOUD_SEND_MAX_BYTES {
        // الصدق قبل الطمأنة: الضغط لم يُدخل الملف، ولا يُرسَل ما سيُرفض.
        let _ = edit_message_kb(
            cfg,
            chat_id,
            msg_id,
            &format!(
                "✗ بقي المضغوط {} — فوق حدّ الإرسال ({}).\nالناتج الأصلي باقٍ في مجلد النتائج.",
                human_mb(bytes),
                human_mb(CLOUD_SEND_MAX_BYTES)
            ),
            Some(no_keyboard()),
        );
        return;
    }
    let _ = edit_message(cfg, chat_id, msg_id, "📤 جارٍ إرسال المضغوط…");
    if is_cancelled() || cancel.load(Ordering::SeqCst) {
        let _ = edit_message_kb(cfg, chat_id, msg_id, CANCELLED_TEXT, Some(no_keyboard()));
        return;
    }
    let caption = format!(
        "🎧 HaramLite — أُزيلت الموسيقى ({} — مضغوط بطلبك)",
        human_mb(bytes)
    );
    match send_media(cfg, chat_id, &small, &caption, Some(entry.src_msg_id)) {
        Ok(()) => {
            // م٥: المضغوط ملفٌّ **وصل** أيضاً — يُدوَّن مثل كل تسليم ناجح، وإلا
            // نقص العدّ في أكثر الحالات إلحاحاً (ناتجٌ كبير سأل صاحبه).
            note_stats_delivery(entry.user_id, &entry.user, bytes);
            let _ = edit_message_kb(
                cfg,
                chat_id,
                msg_id,
                &format!("✅ تم — أُرسل بعد الضغط ({}).", human_mb(bytes)),
                None,
            );
        }
        Err(e) => {
            let _ = edit_message_kb(
                cfg,
                chat_id,
                msg_id,
                &format!("✗ فشل الإرسال: {e}\nالناتج الأصلي باقٍ في مجلد النتائج."),
                Some(no_keyboard()),
            );
        }
    }
}

/// يعالج ضغطة على سؤال تجاوز. **وكل ضغطة تُجاب** (`answerCallbackQuery`) وإلا
/// بقي مؤشّر العميل يدور.
///
/// **ومصادقة صاحب الناتج (م٤)**: الضغطة تُقبل من صاحب السؤال أو المالك وحدهما.
/// والفحص **قبل أي حالة**: غريبٌ ضغط زرَّ غيره لا يُنقص السؤال ولا يرفع ناتج
/// غيره — يُردّ بصدق ويبقى كل شيء كما كان.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_oversize_action_with_stop(
    cfg: &TgConfig,
    store: &Arc<Mutex<OversizeStore>>,
    action: OversizeAction,
    chat_id: i64,
    msg_id: i64,
    from_id: i64,
    cb_id: &str,
    stop: Option<Arc<AtomicBool>>,
) {
    if cfg.owner_id.is_none() {
        answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
        return;
    }
    // المعلومة محروسة مسبقاً في `handle_update` بـ`can_use_chat_control`؛ أما ما **ينفّذ** فلمالكه أو المالك.
    let acting = !matches!(action, OversizeAction::Help);
    let entry = store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(chat_id, msg_id)
        .cloned();
    let Some(entry) = entry else {
        // ضغطة ثانية على الزرّ نفسه، أو سؤال انتهى وقته: **لا رفع مرّتين**،
        // وتُجاب الضغطة بصدق.
        answer_callback(cfg, cb_id, "لم يعد هذا السؤال فعّالاً");
        return;
    };
    if acting && from_id != entry.user_id && Some(from_id) != cfg.owner_id {
        answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
        return;
    }
    match action {
        OversizeAction::Help => {
            // معلوماتي فقط: السؤال **يبقى** ولوحته تبقى (ت٥).
            answer_callback(cfg, cb_id, "معلومة");
            let plan = plan_oversize(entry.duration_secs, entry.has_video);
            let text = format!(
                "{}\n\n{}",
                oversize_text(entry.bytes, &entry.file, &plan),
                oversize_guide_text()
            );
            let _ = edit_message_kb(cfg, chat_id, msg_id, &text, Some(oversize_keyboard(&plan)));
        }
        OversizeAction::Cancel => {
            let taken = store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take(chat_id, msg_id);
            answer_callback(cfg, cb_id, "أُلغي الإرسال");
            if taken.is_some() {
                // لا رفع ولا حذف: الناتج يبقى في مجلد النتائج (ت٤).
                let _ = edit_message_kb(
                    cfg,
                    chat_id,
                    msg_id,
                    "❌ أُلغي الإرسال — الناتج باقٍ في مجلد النتائج ولم يُحذف.",
                    None,
                );
            }
        }
        OversizeAction::Shrink | OversizeAction::Audio => {
            // **يُسحب المدخل قبل بدء العمل**: ضغطة ثانية لا تجد شيئاً فلا يُرفع
            // الملف مرّتين ولا يتنازع ضغطان على المخرج نفسه.
            let taken = store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take(chat_id, msg_id);
            let Some(entry) = taken else {
                answer_callback(cfg, cb_id, "جارٍ التنفيذ بالفعل");
                return;
            };
            let want_audio = action == OversizeAction::Audio;
            if OVERSIZE_ACTIVE
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                    if v < MAX_OVERSIZE_WORKERS {
                        Some(v + 1)
                    } else {
                        None
                    }
                })
                .is_err()
            {
                answer_callback(
                    cfg,
                    cb_id,
                    "⏳ يجري ضغط ملفين الآن — يُرجى إعادة المحاولة بعد قليل.",
                );
                store
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(entry);
                return;
            }
            let worker_guard = OversizeWorkerGuard;
            answer_callback(
                cfg,
                cb_id,
                if want_audio {
                    "أستخرج الصوت وأضغطه…"
                } else {
                    "أضغط ثم أرسل…"
                },
            );
            let _ = edit_message_kb(
                cfg,
                chat_id,
                msg_id,
                "🗜️ جارٍ الضغط… (لن تُحجب بقية المحادثة)",
                Some(no_keyboard()),
            );
            let thread_cfg = cfg.clone();
            let stop_flag = stop;
            if let Err(e) = std::thread::Builder::new()
                .name("telegram-oversize".into())
                .spawn(move || {
                    let _worker_guard = worker_guard;
                    run_oversize_action_with_stop(
                        &thread_cfg,
                        chat_id,
                        msg_id,
                        entry,
                        want_audio,
                        stop_flag.as_deref(),
                    );
                })
            {
                // فشل إنشاء الخيط لا يُسقط الطلب بصمت: يُقال في المحادثة.
                let _ = edit_message_kb(
                    cfg,
                    chat_id,
                    msg_id,
                    &format!("✗ تعذّر بدء الضغط: {e}\nالناتج باقٍ في مجلد النتائج."),
                    Some(no_keyboard()),
                );
            }
        }
    }
}

#[cfg(test)]
pub(super) fn handle_update(
    cfg: &TgConfig,
    poll: &mut PollState,
    oversize: &Arc<Mutex<OversizeStore>>,
    u: &Value,
    tx: &Sender<Job>,
) {
    handle_update_with_stop(cfg, poll, oversize, u, tx, None);
}

pub(super) fn handle_update_with_stop(
    cfg: &TgConfig,
    poll: &mut PollState,
    oversize: &Arc<Mutex<OversizeStore>>,
    u: &Value,
    tx: &Sender<Job>,
    stop: Option<Arc<AtomicBool>>,
) {
    if let Some(cb) = u.get("callback_query") {
        let from_id = cb
            .get("from")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let data = cb.get("data").and_then(Value::as_str).unwrap_or("");
        let cb_id = cb.get("id").and_then(Value::as_str).unwrap_or("");
        let chat_id = cb
            .get("message")
            .and_then(|m| m.get("chat"))
            .and_then(|c| c.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(from_id);
        let msg_id = cb
            .get("message")
            .and_then(|m| m.get("message_id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        // **ولا مفوَّض عام هنا** (م٤): كل فرعٍ يصادق ضغطته بنفسه، لأن لكل فرعٍ
        // صاحباً مختلفاً — مهمّةٌ لصاحبها، وسؤالُ تجاوزٍ لصاحبه، ومعلَّقٌ لصاحبه،
        // وبطاقةُ موافقةٍ للمالك. وفحصٌ واحد عام كان يمنع المالك من مساعدة أحد
        // أو يسمح لغريبٍ بالضغط على زرّ غيره.
        //
        // ── بطاقة الموافقة (م٤): قرارُ المالك وحده، وهي في خاصّه ──
        if let Some((verdict, token)) = parse_approval_button(data) {
            handle_approval_press(cfg, poll, from_id, &token, verdict, cb_id);
            return;
        }
        // ── زر الإلغاء (م٢/م٤): `cancel:<chat_id>:<user_id>` — **صاحبُ المهمّة
        //    أو المالك**، ولا ثالث. ولا يُلغي أحدٌ مهمّة غيره (ت٢).
        if let Some((target_chat, target_user)) = parse_cancel_button(data) {
            // **ولا إلغاء بمحادثةٍ أخرى**: الزرّ يحمل محادثته، وطلبُ إلغاءٍ في
            // محادثةٍ غير محادثة المهمّة يُرفض بصراحة (لا يُترجَم إلى الافتراض).
            if target_chat != chat_id {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لهذه المحادثة");
                return;
            }
            if from_id != target_user && Some(from_id) != cfg.owner_id {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
                return;
            }
            let reply = cancel_chat_jobs(target_chat, target_user);
            answer_callback(cfg, cb_id, &reply);
            if msg_id != 0 {
                // الزرّ يُزال **صراحةً** بلوحة فارغة: الرسالة كانت تحمله، وتعديلٌ
                // بلا لوحة يحذفه في تلغرام — فالطلب صريح لا ضمني.
                //
                // **والرتبة بحسب النصّ** (م٣/إصلاح): «🛑 أُلغيت» نهائية تُجمّد
                // الرسالة، فلا يطمسها تعديلٌ متأخّر من خيط المهمّة (كان يصل
                // بعدها «✗ فشلت المعالجة: أُلغيت المعالجة»).
                let rank = cancel_reply_rank(&reply);
                let _ = status_push(cfg, chat_id, msg_id, rank, &reply, no_keyboard());
            }
            set_activity(reply);
            return;
        }
        // ── أزرار سؤال التجاوز (م٣) — قبل أزرار الوضع، فشكل البيانات مختلف.
        //    والمصادقة داخلها: صاحب الناتج أو المالك (م٤)، ولـHelp شرط الاقتران وضبط المحادثة (F-P1-08). ──
        if let Some(action) = parse_oversize_action(data) {
            if matches!(action, OversizeAction::Help)
                && (cfg.owner_id.is_none()
                    || !can_use_chat_control(cfg, poll, chat_id, from_id, cb.get("message")))
            {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
                return;
            }
            handle_oversize_action_with_stop(
                cfg, oversize, action, chat_id, msg_id, from_id, cb_id, stop,
            );
            return;
        }
        // ── زرّ الإحصاءات (م٥): محروس بالاقتران وصلاحية المحادثة (F-P1-08). ──
        if data == STATS_CALLBACK {
            if cfg.owner_id.is_none()
                || !can_use_chat_control(cfg, poll, chat_id, from_id, cb.get("message"))
            {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
                return;
            }
            answer_callback(cfg, cb_id, "📊");
            if send_stats(cfg, chat_id, from_id, msg_id) {
                set_activity(format!("إحصاءات {from_id}@{chat_id}"));
            }
            return;
        }
        if data == LANG_MENU_CALLBACK {
            if !can_use_chat_control(cfg, poll, chat_id, from_id, cb.get("message")) {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
                return;
            }
            answer_callback(cfg, cb_id, "🌐");
            let current = body_lang_of_chat(chat_id);
            let (text, _) = lang_text(chat_id, None);
            let _ = send_message(
                cfg,
                chat_id,
                &text,
                Some(lang_keyboard(current)),
                if msg_id != 0 { Some(msg_id) } else { None },
            );
            return;
        }
        if let Some(want) = parse_lang_action(data) {
            if !can_use_chat_control(cfg, poll, chat_id, from_id, cb.get("message")) {
                answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
                return;
            }
            let (text, changed) = lang_text(chat_id, Some(want.code()));
            answer_callback(cfg, cb_id, want.endonym());
            if msg_id != 0 {
                let _ = edit_message_kb(cfg, chat_id, msg_id, &text, Some(lang_keyboard(want)));
            } else {
                let _ = send_message(cfg, chat_id, &text, Some(lang_keyboard(want)), None);
            }
            if changed && Some(chat_id) == cfg.owner_id && !is_group_chat(chat_id) {
                register_commands(cfg);
            }
            return;
        }
        let Some((token, mode)) = parse_mode_action(data) else {
            answer_callback(cfg, cb_id, "");
            return;
        };
        // **البحث بالرمز لا بالمحادثة** (م٣/١): اختيار وضع ملفٍ لا يُلغي غيره.
        //
        // **وقبل السحب: هل الرسالة المضغوطة هي سؤال هذا المعلَّق؟** (م٣/إصلاح)
        // ضغطة على نسخةٍ قديمة من السؤال (يبقى زرّها على الشاشة — `/mode` يُنشئ
        // سؤالاً جديداً ولا يمحو القديم) كانت تُقبل، فيصير معرّف الرسالة القديمة
        // **مرجعَ الحالة**: تُحرَّر رسالةٌ منسيّة ويبقى السؤال الحيّ بأزراره.
        // والحكم **قبل `take`**: يُردّ بصدق ويبقى المعلَّق كما هو.
        let Some(current) = poll.pending.get(chat_id, &token) else {
            answer_callback(cfg, cb_id, "انتهت صلاحية هذا الطلب — أعد الإرسال");
            return;
        };
        // **م٢/ج5**: المعلَّق المنتهي عمراً يُمسح ويُردّ ضغطته بردٍ مسمّى —
        // لا معالجةً كاذبة بعد يوم (الهوية أولاً كي لا يعرف غريبٌ عمر ملفات
        // غيره، والانتهاء يُحكَم بعدها).
        if (current.user_id == from_id || Some(from_id) == cfg.owner_id)
            && entry_expired(current.created_ms, now_ms())
        {
            if let Some(expired) = poll.pending.take(chat_id, &token) {
                jobs_finished(expired.row_id, false);
            }
            answer_callback(cfg, cb_id, "انتهت صلاحية هذا الطلب — أعد الإرسال");
            return;
        }
        // **ومصادقة صاحب الملف** (م٤): ضغطةٌ من غيره تُرفض **قبل** السحب —
        // فلا يُستهلك معلَّق غيره، ولا يُشغَّل ملفٌّ ليس له.
        if current.user_id != from_id && Some(from_id) != cfg.owner_id {
            answer_callback(cfg, cb_id, "هذا الزرّ ليس لك");
            return;
        }
        if current.ask_msg_id.load(Ordering::SeqCst) != 0
            && msg_id != current.ask_msg_id.load(Ordering::SeqCst)
        {
            answer_callback(cfg, cb_id, "هذا سؤال قديم — استعمل أزرار آخر رسالة سؤال");
            return;
        }
        let owner_of_file = current.user_id;
        let Some(p) = poll.pending.take(chat_id, &token) else {
            answer_callback(cfg, cb_id, "انتهت صلاحية هذا الطلب — أعد الإرسال");
            return;
        };
        let label = mode_label(mode);
        answer_callback(cfg, cb_id, &format!("اخترت: {label}"));
        let Pending {
            source,
            src_msg_id,
            file,
            row_id,
            user,
            ..
        } = p;
        // الدور يُقرأ من العدّادات **قبل** إضافة هذه المهمّة، ثم يُقال `ahead+1`.
        let position = jobs_ahead().saturating_add(1);
        QUEUE_DEPTH.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut st) = status().lock() {
            st.queue = QUEUE_DEPTH.load(Ordering::SeqCst);
        }
        let queued_ok = tx
            .send(Job {
                chat_id,
                // **صاحب الملف لا الضاغط**: المالك قد يضغط نيابةً عن عضو،
                // والمهمّة تبقى للعضو (وسمها وطابورها وزرّها).
                user_id: owner_of_file,
                user,
                source,
                mode,
                src_msg_id,
                status_msg_id: msg_id,
                file,
                row_id,
            })
            .is_ok();
        if !queued_ok {
            dec(&QUEUE_DEPTH);
            if let Ok(mut st) = status().lock() {
                st.queue = QUEUE_DEPTH.load(Ordering::SeqCst);
            }
            jobs_finished(row_id, false);
            let _ = send_message(cfg, chat_id, "⚠ تعذر جدولة المهمة", None, Some(src_msg_id));
            return;
        }
        // **ولا يُقال «بدأت» هنا**: المهمّة في القائمة، و`run_job` وحدها تقول
        // «بدأت المعالجة» لحظة دخولها التنفيذ.
        //
        // **والرتبة `Queued`** (م٣/إصلاح): هذا التعديل يقع **بعد** `tx.send`،
        // فقد يصل بعد أن يكون خيط المهمّة كتب «▶ بدأت المعالجة» — والبوابة
        // تُسقطه حينها، فلا تبقى «دورك: 1» على مهمّة بدأت.
        let text = waiting_text(label, position);
        if msg_id != 0 {
            // زرّ الإلغاء **يحلّ محلّ أزرار الوضع** على الرسالة نفسها: زرٌّ واحد
            // صادق بدل زرَّين لا يفعلان شيئاً بعد الاختيار.
            let _ = status_push(
                cfg,
                chat_id,
                msg_id,
                StatusRank::Queued,
                &text,
                cancel_button(chat_id, owner_of_file),
            );
        } else {
            let _ = send_message(
                cfg,
                chat_id,
                &text,
                Some(cancel_button(chat_id, owner_of_file)),
                Some(src_msg_id),
            );
        }
        return;
    }

    // ── م٤: إضافة البوت إلى مجموعة ⇒ تثبيت رسالة التعريف (ت٩) ──────────────
    // يُقرأ **قبل** أي معالجة، والتحديث لا يُقرأ رسالةً عادية (وإلا رُدَّ عليه
    // بـ«لم أجد رابطاً»).
    if let Some(m) = u.get("my_chat_member") {
        handle_my_chat_member(cfg, poll, m);
        return;
    }
    let Some(msg) = u.get("message") else { return };
    if handle_bot_added(cfg, poll, msg) {
        return;
    }
    let Some((from_id, chat_id, incoming)) = parse_message(msg) else {
        return;
    };
    let kind = chat_kind_of(chat_id, msg);
    let owner = cfg.owner_id;
    // «المالك» تعريفٌ واحد في الملف كله: مطابقة معرّف الإعداد (`allows`).
    let is_owner = cfg.allows(from_id);

    // ── security gate: an open bot on a desktop drains the machine ─────────
    // Paired ⇒ only the owner exists as far as this bot is concerned; anyone
    // else gets nothing at all, not even an acknowledgement.
    if owner.is_none() {
        // وضع الاقتران **خاصٌّ بالمحادثة الخاصة**: مجموعةٌ بلا مالك معرَّف لا
        // تُخاطَب أصلاً (ولا رمز اقتران يُقال فيها لمَن لا يملك الجهاز).
        if kind == ChatKind::Group {
            return;
        }
        let src_msg_id = msg.get("message_id").and_then(Value::as_i64).unwrap_or(0);
        let text = msg
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        match check_pairing_code(&text) {
            PairTry::Ok => {
                let reply = match complete_pairing(from_id) {
                    Ok(s) => {
                        // Re-apply settings so the running worker becomes the
                        // paired one immediately (no restart by the user).
                        apply_settings(&s);
                        "✅ تم اقتران حسابك بنجاح.\nأرسل رابط فيديو، أو ارفع ملف صوت/فيديو، وسأزيل الموسيقى وأعيده إليك.".to_string()
                    }
                    Err(e) => format!("⚠ تعذر حفظ الاقتران: {e}"),
                };
                let _ = send_message(cfg, chat_id, &reply, None, Some(src_msg_id));
                set_activity(format!("اقتران ناجح: {from_id}"));
                return;
            }
            PairTry::Wrong { fails_left } => {
                let body = if fails_left == 0 {
                    "❌ كود غير صحيح — أُبطل الرمز. اطلب رمزاً جديداً من إعدادات البرنامج.".to_string()
                } else {
                    format!("❌ كود غير صحيح. المحاولات المتبقية: {fails_left}")
                };
                let _ = send_message(cfg, chat_id, &body, None, Some(src_msg_id));
                set_activity(format!("محاولة اقتران فاشلة من {from_id}"));
                return;
            }
            PairTry::NotAnAttempt => {}
        }
        if bounded_insert(&mut poll.hinted, chat_id) {
            let _ = send_message(cfg, chat_id, &pairing_hint(from_id), None, None);
        }
        set_activity(format!("غير مقترن: رسالة من {from_id}"));
        return;
    }

    // ── م٤: بوابة المجموعة — الوضع ثم قائمة السماح، **قبل أي معالجة** ───────
    if kind == ChatKind::Group {
        // ① الوضع: في «بالمنشن» لا تُقرأ إلا رسالةٌ تخاطب البوت — منشناً، أو
        //    **أمراً موجَّهاً إليه**. والرسالة التي لا تخاطبه ليست طلباً،
        //    فالصمت هنا صوابٌ لا عطل.
        let addressed = cfg.group_mode == GroupMode::All
            || mentions_bot(msg, &poll.identity)
            || msg
                .get("text")
                .and_then(Value::as_str)
                .map(|t| command_for_bot(t, &poll.identity))
                .unwrap_or(false);
        if !addressed {
            return;
        }
        // ② قائمة السماح: `chat_id` + `user_id` **إلزاميان** (ت١). وغير المسموح
        //    لا يُشغّل مهمّة أبداً.
        if !poll.access.allows(chat_id, from_id, owner) {
            // الوضع الموسَّع: الرابط يُعرَض على المالك في خاصّه، **ولا معالجة
            // قبل ضغطته** — فالموافقة تحلّ محلّ المنشن.
            if cfg.group_mode == GroupMode::All {
                if let Incoming::Job(source) = &incoming {
                    let user = display_user(msg.get("from").unwrap_or(&Value::Null));
                    let file = match source {
                        Source::Link(u) => display_name(u),
                        Source::File { name, .. } => display_name(name),
                    };
                    let src_msg_id = msg.get("message_id").and_then(Value::as_i64).unwrap_or(0);
                    let a = Approval {
                        chat_id,
                        user_id: from_id,
                        user,
                        source: source.clone(),
                        src_msg_id,
                        file,
                        card_msg_id: 0,
                        // ج5: ختم الإنشاء — عمر البطاقة يُقاس منه.
                        created_ms: now_ms(),
                    };
                    if !send_approval(cfg, poll, a) {
                        // تعذّر إبلاغ المالك ⇒ يُقال في المجموعة بدل صمتٍ يبدو
                        // عطلاً (ومَن ليس في القائمة يُردّ عليه دائماً).
                        let _ = notify_member(
                            cfg,
                            chat_id,
                            from_id,
                            "🔒 طلبك يحتاج إذن المالك، وتعذّر إبلاغه الآن.",
                        );
                        return;
                    }
                }
            }
            // ③ **رسالة واحدة موجزة** لا صمت (تصميم §٢-٣).
            if notify_not_allowed(cfg, poll, chat_id, from_id) {
                set_activity(format!("طلب من غير مسموح: {from_id}@{chat_id}"));
            }
            return;
        }
    } else if !is_owner {
        // محادثة خاصة مع غير المالك: **صمت تام** (سلوك م٢/م٣ القائم — لا إقرار
        // ولا دعوة، فالبوت ليس خدمة عامة).
        set_activity(format!("رُفض متطفل: {from_id}"));
        tracing::warn!(target: "telegram", "رسالة من غير المالك ({from_id}) — تجاهُل تام");
        return;
    }

    if is_owner && kind == ChatKind::Private && !poll.commands_registered {
        poll.commands_registered = register_commands(cfg);
    }

    // أسئلة تجاوزٍ انتهى وقتها: تُزال **ويُقال ذلك** قبل معالجة أي تحديث جديد.
    purge_oversize(cfg, oversize);

    match incoming {
        Incoming::Job(source) => {
            let src_msg_id = msg.get("message_id").and_then(Value::as_i64).unwrap_or(0);
            let user = display_user(msg.get("from").unwrap_or(&Value::Null));
            let file = match &source {
                Source::Link(u) => display_name(u),
                Source::File { name, .. } => display_name(name),
            };
            // ① الحدّ الأعلى **صراحةً وقبل الإرسال**: لا سؤال يُرسَل ثم يُلغى،
            //    ولا إسقاط صامت — رسالة واحدة تقول ما يلزم عمله.
            if !poll.pending.can_accept(chat_id) {
                let _ = send_message(cfg, chat_id, &pending_full_text(), None, Some(src_msg_id));
                return;
            }
            offer_mode_question(cfg, poll, chat_id, from_id, source, src_msg_id, &user, file);
        }
        Incoming::Smalltalk(t) => {
            // في المجموعات (حتى مع GroupMode::All)، لا نردّ على أوامر موجَّهة لبوت آخر.
            if kind == ChatKind::Group
                && t.trim_start().starts_with('/')
                && !command_for_bot(&t, &poll.identity)
            {
                return;
            }
            // رسالة المستخدم الأصلية: كل ردٍّ في هذا الفرع ردٌّ عليها (م٣).
            let src_msg_id = msg.get("message_id").and_then(Value::as_i64).unwrap_or(0);
            let cmd = parse_command(&t);
            let name = cmd.as_ref().map(|(n, _)| n.as_str()).unwrap_or("");
            let arg = cmd.as_ref().and_then(|(_, a)| a.as_deref());
            match name {
                // ── م٤/٤: `/kill` و`/status` **للمالك وحده في المجموعة** (ت٧).
                //    والرفض **صريح** لا صمت: العضو يعرف أنه ليس له، ولا يُنفَّذ
                //    شيء — فلا يُلغي عضوٌ مهامّ غيره ولا يرى حال غيره. ──
                "kill" | "status" if kind == ChatKind::Group && !is_owner => {
                    let _ = send_message(
                        cfg,
                        chat_id,
                        "🔒 هذا الأمر للمالك وحده في المجموعة.",
                        None,
                        Some(src_msg_id),
                    );
                    set_activity(format!("رُفض أمر مالك من {from_id}@{chat_id}"));
                }
                // ── `/kill` من **المالك** (وليس من غيره — الفحص أعلاه): يوقف
                //    مهامّ هذه المحادثة كلها بـ`cancel_job` لكل معرّف،
                //    **لا `cancel_all`** (شرط ت٥). **ولا `/stop`** في أي مكان. ──
                "kill" => {
                    let reply = cancel_chat_all_jobs(chat_id);
                    let _ = send_message(cfg, chat_id, &reply, None, Some(src_msg_id));
                    set_activity(reply);
                }
                // ── `/status` (م٣): ماذا يعمل الآن **ولِمَن**. ──
                "status" => {
                    let running = slots::active_jobs();
                    let text = status_text(
                        chat_id,
                        &running,
                        QUEUE_DEPTH.load(Ordering::SeqCst),
                        poll.pending.count_for(chat_id),
                        oversize
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .count_for(chat_id),
                        &status()
                            .lock()
                            .map(|s| s.last_error.clone())
                            .unwrap_or_default(),
                        epoch_ms(),
                    );
                    let _ = send_message(cfg, chat_id, &text, None, Some(src_msg_id));
                }
                // ── `/mode`: يُعيد أزرار الوضع **لملفات صاحب الأمر** وحدها ──
                "mode" => {
                    let items: Vec<(String, String, i64)> = poll
                        .pending
                        .for_user(chat_id, from_id)
                        .iter()
                        .map(|p| (p.token.clone(), p.file.clone(), p.src_msg_id))
                        .collect();
                    if items.is_empty() {
                        let _ = send_message(
                            cfg,
                            chat_id,
                            "لا ملفات تنتظر اختيار الوضع الآن.\nأرسل ملفاً أو رابطاً وسأسألك.",
                            None,
                            Some(src_msg_id),
                        );
                    } else {
                        let position = jobs_ahead().saturating_add(1);
                        for (token, file, src) in items {
                            let keyboard = json!({
                                "inline_keyboard": [[
                                    { "text": "🎵 أغنية", "callback_data": format!("mode:song:{token}") },
                                    { "text": "🎬 مقطع عادي", "callback_data": format!("mode:clip:{token}") }
                                ]]
                            });
                            let text =
                                format!("📎 {file}\n\n{}", waiting_text("لم يُختر بعد", position));
                            // **والربط ينتقل إلى الرسالة الجديدة** (م٣/إصلاح): هي
                            // التي تحمل الأزرار الحيّة، والقديمة يُردّ ضغطُها بصدق
                            // («هذا سؤال قديم») بدل أن تُحرَّر وتصير مرجع الحالة.
                            //
                            // **وخانةٌ جديدة لكل إعادة عرض** (م٤): في المجموعة
                            // يكتب الكاتب المعرّف فيها بعد الإرسال.
                            let slot: IdSlot = Arc::new(AtomicI64::new(0));
                            match send_message_with_slot(
                                cfg,
                                chat_id,
                                &text,
                                Some(keyboard),
                                Some(src),
                                Some(slot.clone()),
                            ) {
                                Ok(id) => {
                                    if id != 0 {
                                        slot.store(id, Ordering::SeqCst);
                                    }
                                    poll.pending.set_ask_msg(chat_id, &token, slot);
                                }
                                Err(e) => set_error(e),
                            }
                        }
                    }
                }
                // ── `/lang`: بلا وسيط يسأل عن اللغة المطلوبة بأزرار اختيار؛ وبوسيط يبدّل ──
                "lang" => {
                    let (text, changed) = lang_text(chat_id, arg);
                    let show_kb =
                        arg.is_none() || (!changed && arg.and_then(Lang::from_code).is_none());
                    let kb = show_kb.then(|| lang_keyboard(body_lang_of_chat(chat_id)));
                    let _ = send_message(cfg, chat_id, &text, kb, Some(src_msg_id));
                    if changed && Some(chat_id) == cfg.owner_id && !is_group_chat(chat_id) {
                        register_commands(cfg);
                    }
                }
                // ── `/stats` (م٥): إحصاءات **صاحب الأمر** من ملفه وحده ──
                //    (وملفٌّ لكل مستخدم مفتاحه الـID، فتغيّر الاسم لا يُنشئ
                //    سجلاً ثانياً). ويُرسَل معها زرّها ليعاد بضغطة.
                "stats" => {
                    if send_stats(cfg, chat_id, from_id, src_msg_id) {
                        set_activity(format!("إحصاءات {from_id}@{chat_id}"));
                    }
                }
                // ── `/help` (و`/start` الذي يرسله كل عميل): القائمة نفسها التي
                //    سُجّلت في `setMyCommands` — لا قائمتان تفترقان. **ولكلٍّ
                //    قائمته**: المالك يرى `/kill` و`/status`، وغيره لا يراهما
                //    (فلا يُعرَض عليه أمرٌ سيُرفض). ──
                "help" | "start" => {
                    let _ = send_message(
                        cfg,
                        chat_id,
                        &help_text_for(body_lang_of_chat(chat_id), is_owner),
                        Some(help_keyboard()),
                        Some(src_msg_id),
                    );
                }
                // أمر معروف الشكل لا نعرفه: يُقال بصراحة بدل صمت أو تنكّر.
                other if !other.is_empty() => {
                    let _ = send_message(
                        cfg,
                        chat_id,
                        &format!(
                            "لا أعرف الأمر /{other}.\n\n{}",
                            help_text_for(body_lang_of_chat(chat_id), is_owner)
                        ),
                        None,
                        Some(src_msg_id),
                    );
                }
                _ => {
                    if kind == ChatKind::Group
                        && cfg.group_mode == GroupMode::All
                        && !mentions_bot(msg, &poll.identity)
                    {
                        // `F-P2-20`: في الصمت في المجموعة للدردشة العادية غير الموجَّهة
                        // في `GroupMode::All` بدل الردّ المتكرّر بـ«لم أجد رابطاً».
                        return;
                    }
                    if t.trim().is_empty() || t.trim_start().starts_with('/') {
                        let _ = send_message(
                            cfg,
                            chat_id,
                            &help_text_for(body_lang_of_chat(chat_id), is_owner),
                            None,
                            Some(src_msg_id),
                        );
                    } else {
                        let _ = send_message(
                            cfg,
                            chat_id,
                            &format!(
                                "لم أجد رابطاً في رسالتك.\n{}",
                                help_text_for(body_lang_of_chat(chat_id), is_owner)
                            ),
                            None,
                            Some(src_msg_id),
                        );
                    }
                }
            }
        }
    }
}

/// يسأل عن الوضع ويسجّل المعلَّق — **مسار واحد** يستعمله الوصول المباشر
/// (رسالة من مسموح) وموافقة المالك (الوضع الموسَّع)، فلا يفترق مساران لنفس
/// السؤال.
#[allow(clippy::too_many_arguments)]
pub(super) fn offer_mode_question(
    cfg: &TgConfig,
    poll: &mut PollState,
    chat_id: i64,
    user_id: i64,
    source: Source,
    src_msg_id: i64,
    user: &str,
    file: String,
) {
    let token = new_request_token();
    let hint = match &source {
        Source::Link(u) => format!("🔗 {u}"),
        Source::File { .. } => format!("📎 {file}"),
    };
    // إشعار الانتظار يُحسب **من الطابور الفعلي** ويُرسَل مع السؤال **عند
    // الوصول** (لا عند الضغط على الزرّ).
    let ahead = jobs_ahead();
    let keyboard = json!({
        "inline_keyboard": [[
            { "text": "🎵 أغنية", "callback_data": format!("mode:song:{token}") },
            { "text": "🎬 مقطع عادي", "callback_data": format!("mode:clip:{token}") }
        ]]
    });
    let text = mode_question_text(&hint, ahead);
    // **المعلَّق يُسجَّل قبل الإرسال** (م٤): في المجموعة لا معرّف عند الإدراج —
    // الكاتب يكتبه في الخانة المشتركة، والضغطة لا تقع قبل وجود الرسالة.
    let slot: IdSlot = Arc::new(AtomicI64::new(0));
    let row_id = jobs_arrived(chat_id, user, &file);
    let inserted = poll.pending.insert(Pending {
        chat_id,
        user_id,
        user: user.to_string(),
        token: token.clone(),
        source,
        src_msg_id,
        ask_msg_id: slot.clone(),
        file,
        row_id,
        // ج5: ختم الوصول — عمره يُقاس منه.
        created_ms: now_ms(),
    });
    if !inserted {
        jobs_finished(row_id, false);
        let _ = send_message(cfg, chat_id, &pending_full_text(), None, Some(src_msg_id));
        return;
    }
    match send_message_with_slot(
        cfg,
        chat_id,
        &text,
        Some(keyboard),
        Some(src_msg_id),
        Some(slot.clone()),
    ) {
        Ok(id) => {
            // الخاص: المعرّف وصل الآن ⇒ يُكتب في الخانة فوراً.
            if id != 0 {
                slot.store(id, Ordering::SeqCst);
            }
        }
        Err(e) => {
            // فشلُ الإرسال لا يترك معلَّقاً بلا رسالة: يُسحب الصفّ والمعلَّق.
            poll.pending.take(chat_id, &token);
            jobs_finished(row_id, false);
            set_error(e);
        }
    }
}

// ── م٤: إضافة البوت إلى مجموعة، ورسالة التعريف المثبَّتة (ت٩) ──────────────

/// تحديث `my_chat_member`: **يُرسَل للبوت وحده**، فعضوية البوت صارت `member`
/// أو `administrator` بعد أن كانت خارجه ⇒ أُضيف الآن.
pub(super) fn handle_my_chat_member(cfg: &TgConfig, poll: &mut PollState, m: &Value) {
    let chat_id = m.pointer("/chat/id").and_then(Value::as_i64).unwrap_or(0);
    let now = m
        .pointer("/new_chat_member/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    let before = m
        .pointer("/old_chat_member/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    let joined =
        matches!(now, "member" | "administrator") && matches!(before, "left" | "kicked" | "");
    if joined {
        pin_intro(cfg, poll, chat_id);
    }
}

/// `message.new_chat_members` تحمل البوت ⇒ أُضيف. **تعيد `true`** حينها فقط،
/// فلا يُقرأ تحديث الإضافة رسالةً عادية ويُردّ عليه بـ«لم أجد رابطاً».
pub(super) fn handle_bot_added(cfg: &TgConfig, poll: &mut PollState, msg: &Value) -> bool {
    let members = msg
        .get("new_chat_members")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if members.is_empty() {
        return false;
    }
    // بلا هويةٍ لا يُدَّعى أن المضاف هو البوت: تُقرأ الرسالة رسالةً عادية.
    if poll.identity.id == 0 {
        return false;
    }
    let added = members
        .iter()
        .any(|m| m.get("id").and_then(Value::as_i64) == Some(poll.identity.id));
    if !added {
        return false;
    }
    let chat_id = msg.pointer("/chat/id").and_then(Value::as_i64).unwrap_or(0);
    pin_intro(cfg, poll, chat_id);
    true
}

/// **تُثبَّت مرة واحدة عند الإضافة** (ت٩) — لا مع كل رسالة.
///
/// العلامة (`pinned`) تُفحص وتُضبط **في موضع واحد** قبل الإرسال، فالتحديثات
/// المتكرّرة لا تُنتج تثبيتاً ثانياً. والإرسال **يُدرَج في الطابور** ويثبّته
/// الكاتب بعد نجاحه (فلا ينتظر خيط الاستطلاع حصّةً ولا ردّاً).
///
/// **ونصيحة المعالج** تُضاف إن كان المسار الفعّال CPU (م٤/٨) — والحكم على
/// التجربة لا على تحليلٍ نظري (لا عَلَم يعطّل CUDA وDirectML معاً).
pub(super) fn pin_intro(cfg: &TgConfig, poll: &mut PollState, chat_id: i64) -> bool {
    if !is_group_chat(chat_id) || chat_id == 0 {
        return false;
    }
    if !bounded_insert(&mut poll.pinned, chat_id) {
        tracing::debug!(target: "telegram", "رسالة التعريف مثبَّتة أصلاً في {chat_id}");
        return false;
    }
    let provider = crate::separator::read_provider();
    let advice = cpu_advice_line(provider.as_deref());
    if provider.is_none() {
        tracing::info!(target: "telegram", "لا نصيحة معالج: لم يُقَس مزوّد أي فصل بعد");
    }
    let text = intro_text(&poll.identity, advice);
    send_group_async(
        cfg,
        SendItem::Message {
            chat_id,
            text,
            keyboard: None,
            reply_to: None,
            pin: true,
            id_slot: None,
        },
    )
}

/// **رسالة واحدة موجزة** لغير المسموح (تصميم §٢-٣): الصمت يجعل البوت يبدو
/// معطّلاً، والتكرار سيلٌ. فتُقال **مرة واحدة** لكل (محادثة، عضو) في عمر
/// العامل، وبعدها لا يُعاد — و`false` تعني «قيلت سابقاً».
pub(super) fn notify_not_allowed(
    cfg: &TgConfig,
    poll: &mut PollState,
    chat_id: i64,
    user_id: i64,
) -> bool {
    if !bounded_insert(&mut poll.notified, (chat_id, user_id)) {
        return false;
    }
    notify_member(
        cfg,
        chat_id,
        user_id,
        "🔒 لست في قائمة السماح لهذا البوت — اطلب من المالك السماح.",
    )
}

// ── م٤: قرار المالك على بطاقة الموافقة ──────────────────────────────────────

/// ضغطةٌ على بطاقة الموافقة (وهي في **خاصّ المالك**): القرار له وحده، وفروع
/// القرار ثلاثة: `yes` ينفّذ الطلب مرةً، و`always` يُضيف الزوج إلى قائمة
/// السماح **ويحفظه** (فالسماح الدائم يجب أن ينجو من إعادة التشغيل)، و`no`
/// يُنهي الطلب بصدق.
pub(super) fn handle_approval_press(
    cfg: &TgConfig,
    poll: &mut PollState,
    from_id: i64,
    token: &str,
    verdict: &str,
    cb_id: &str,
) {
    if Some(from_id) != cfg.owner_id {
        answer_callback(cfg, cb_id, "هذا القرار للمالك وحده");
        return;
    }
    let Some(a) = poll.approvals.get(token).cloned() else {
        answer_callback(cfg, cb_id, "لم يعد هذا الطلب فعّالاً");
        return;
    };
    // **م٢/ج5**: البطاقة المنتهية عمراً بردٍ مسمّى وتُجمَّد — لا قراراً
    // كاذباً بعد يوم (لا صمتاً): الزرّ يُنزَل عن البطاقة والطلب يُقال
    // منتهياً صراحةً.
    if entry_expired(a.created_ms, now_ms()) {
        poll.approvals.take(token);
        answer_callback(cfg, cb_id, "⏱️ انتهت صلاحية طلب الموافقة — أعد الإرسال.");
        if a.card_msg_id != 0 {
            let frozen = format!("{}\n\n{}", approval_text(&a), EXPIRED_CARD_FREEZE);
            let _ = edit_message_kb(cfg, from_id, a.card_msg_id, &frozen, Some(no_keyboard()));
        }
        return;
    }
    poll.approvals.take(token);
    let card = |text: String| {
        if a.card_msg_id != 0 {
            let _ = edit_message_kb(cfg, from_id, a.card_msg_id, &text, Some(no_keyboard()));
        }
    };
    match verdict {
        "no" => {
            answer_callback(cfg, cb_id, "رُفض الطلب");
            card(format!("❌ رُفض طلب {} ({}).", a.user, a.user_id));
            let _ = notify_member(cfg, a.chat_id, a.user_id, "🔒 لم يُسمح بطلبك.");
            set_activity(format!("رُفض طلب {}@{}", a.user_id, a.chat_id));
        }
        "yes" | "always" => {
            let permanent = verdict == "always";
            if permanent {
                let added = poll.access.allow(a.chat_id, a.user_id);
                let saved = poll.access.save();
                if let Err(e) = &saved {
                    // القائمة في الذاكرة صارت أوسع، والحفظ فشل: يُقال صراحةً
                    // بدل وعدٍ لا ينجو من إعادة التشغيل.
                    tracing::warn!(target: "telegram", "تعذّر حفظ قائمة السماح: {e}");
                }
                card(format!(
                    "♾️ سُمح دائماً لـ{} ({}){}.",
                    a.user,
                    a.user_id,
                    if added {
                        if saved.is_ok() {
                            " — أُضيف إلى قائمة السماح"
                        } else {
                            " — أُضيف في الذاكرة وتعذّر حفظه"
                        }
                    } else {
                        " — كان مسموحاً أصلاً"
                    }
                ));
            } else {
                card(format!("✅ سُمح لطلب {} ({}).", a.user, a.user_id));
            }
            answer_callback(cfg, cb_id, "تم");
            set_activity(format!("سُمح لطلب {}@{}", a.user_id, a.chat_id));
            // **ويُنفَّذ الطلب الآن**: نفس سؤال الوضع الذي يُطرح للمسموح به
            // مباشرةً — فلا مسار ثانٍ للسؤال نفسه. (والمهمّة تُدخَل الطابور عند
            // ضغط زرّ الوضع، فلا تُنشأ مهمّة بلا وضعٍ مختار.)
            let file = a.file.clone();
            let user_id = a.user_id;
            let src_msg_id = a.src_msg_id;
            let source = a.source.clone();
            let user = a.user.clone();
            let chat_id = a.chat_id;
            offer_mode_question(cfg, poll, chat_id, user_id, source, src_msg_id, &user, file);
        }
        _ => {
            answer_callback(cfg, cb_id, "قرار غير معروف");
        }
    }
}

/// **تقرير استلام الملف**: النسبة من **البايتات المستلمة ÷ الحجم المعلوم**.
///
/// وحجمٌ مجهول (`total == 0`) ⇒ **لا كتابة**: يُترك [`RECEIVING_TEXT`] كما هو
/// بدل نسبةٍ مُختلقة.
pub(super) fn report_receive_progress(
    cfg: &TgConfig,
    status: &std::cell::RefCell<StatusMsg>,
    total: u64,
    written: u64,
) {
    if total == 0 {
        return;
    }
    let pct = written as f64 / total as f64 * 100.0;
    status
        .borrow_mut()
        .set(cfg, receive_status_text(pct), false);
}

/// **تقرير التقدّم الكلّي** — موضع واحد، ومنه يمرّ **مسار الرابط ومسار الملف
/// معاً** (المغلقتان في `run_job` تُبنيان من هنا، فلا مسار بلا تقرير).
///
/// **ودالّة لا مغلقة داخليّة**: المغلقة لا تُنادى من اختبار، وهذه يناديها
/// `run_job` **والحارس** — فالحراسة على **المسار** لا على وجود باني.
pub(super) fn report_process_progress(
    cfg: &TgConfig,
    status: &std::cell::RefCell<StatusMsg>,
    row_id: u64,
    overall: &std::cell::Cell<f32>,
    stop: &AtomicBool,
    p: f32,
) -> bool {
    overall.set(p);
    // تقدّم حقيقي ⇒ بثٌّ حقيقي (`telegram-jobs`)، لا استطلاعاً دورياً.
    jobs_progress(row_id, f64::from(p) * 100.0);
    status
        .borrow_mut()
        .set(cfg, process_status_text(f64::from(p) * 100.0), false);
    !stop.load(Ordering::SeqCst)
}

/// **تقرير المرحلة** — ومعه العدّاد والشريط **من الباني نفسه**.
///
/// **والعطل المقيس الذي أوجبه**: `pipeline.rs:798-801` ينادي `stage` **قبل**
/// `progress` في اللحظة نفسها، و[`StatusMsg::push`] يمنح نافذة [`EDIT_MIN_GAP`]
/// للكاتب **الأول** ويسقط الثاني. وكان نصّ المرحلة بلا رقم ⇒ **نصّ العدّاد لا
/// يصل أبداً** إبّان الفصل، وهو بلاغ المالك «فصل الصوت بدون عداد». فالمرحلة
/// الآن تحمل الرقم والشريط، فأيّ الكاتبين سبق النافذة فما يراه المستخدم رقم.
///
/// **والرقم هو التقدّم الكلّي** ([`report_process_progress`] يكتبه) لا تقدّم
/// المرحلة: لو أخذنا `p` الخاصّ بالمرحلة لهبط الشريط إلى الصفر عند كل انتقال
/// (`stage("separate", 0.0)` بعد `stage("normalize", 1.0)`)، وهو رقم يخصّ مرحلةً
/// لا المهمّة.
pub(super) fn report_process_stage(
    cfg: &TgConfig,
    status: &std::cell::RefCell<StatusMsg>,
    overall: &std::cell::Cell<f32>,
    name: &str,
) {
    status.borrow_mut().set(
        cfg,
        process_stage_status_text(name, f64::from(overall.get()) * 100.0),
        false,
    );
}

/// Throttled status message: Telegram rate-limits edits, and progress is
/// cosmetic — 3s granularity is plenty.
///
/// **واللوحة تُمرَّر مع كل تعديل**: زرّ الإلغاء يبقى ما دامت المهمّة، ويُزال
/// **بلوحة فارغة صراحةً** في التعديل النهائي (`end`) — لأن تعديلاً بلا
/// `reply_markup` يمحو اللوحة في تلغرام، وهو عطل المالك المقيس.
///
/// **وكل كتابة تمرّ بـ[`status_push`]** (م٣/إصلاح): فلا خيطان يكتبان بلا ترتيب.
pub(super) struct StatusMsg {
    pub(super) chat_id: i64,
    /// **صاحب المهمّة** (م٤): زرّ الإلغاء يُبنى بمعرّفه، فلا يقع زرٌّ بلا صاحب
    /// (وضغطةٌ بلا صاحب لا يمكن مصادقتها).
    pub(super) user_id: i64,
    pub(super) message_id: i64,
    pub(super) last: Instant,
    pub(super) text: String,
    /// هل اللوحة المرفقة الآن هي زرّ الإلغاء؟ (يُصفَّر عند الإنهاء.)
    pub(super) button_live: bool,
    /// **علم إلغاء المهمّة نفسه** (الرمز الذي يضبطه الزرّ و`/kill`): مهمّة
    /// أُلغيَت تُوصَف بإلغاء لا بفشل — ولا يُبنى ذلك على نصّ الخطأ.
    pub(super) cancel: Arc<AtomicBool>,
}

impl StatusMsg {
    pub(super) fn new(
        chat_id: i64,
        user_id: i64,
        message_id: i64,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            chat_id,
            user_id,
            message_id,
            last: Instant::now(),
            text: String::new(),
            button_live: message_id != 0,
            cancel,
        }
    }

    /// **للقياس وحده**: يُبطل نافذة [`EDIT_MIN_GAP`] فيُكتب التحديث التالي ولو
    /// جاء في اللحظة نفسها.
    ///
    /// **ولماذا لزمت**: الإنتاج ينتظر ثوانيَ بين تحديثين، والاختبار يقع في أجزاء
    /// من الثانية ⇒ كل تحديثٍ بعده يُسقَط بالنافذة، فلا يُقاس **ما يُكتب** بل
    /// «ما سُقط». وهذه تُبطل النافذة **صراحةً** بدل انتظار ٣ ثوانٍ في اختبار
    /// (ولا تُصنَع نصّاً: المنتَج يكتب بنفسه، والاختبار يقرأ).
    #[cfg(test)]
    pub(super) fn allow_now(&mut self) {
        self.last = Instant::now()
            .checked_sub(EDIT_MIN_GAP)
            .unwrap_or(self.last);
    }

    /// تحديث **أثناء العمل**: يمرّر زرّ الإلغاء فيبقى على الرسالة.
    pub(super) fn set(&mut self, cfg: &TgConfig, text: String, force: bool) {
        self.push(
            cfg,
            text,
            force,
            cancel_button(self.chat_id, self.user_id),
            StatusRank::Progress,
        );
    }

    /// تحديث **نهائي**: يمرّر لوحة فارغة **صراحةً** فيزول الزر — ولا يُترك
    /// زواله لسلوك ضمني هشّ.
    ///
    /// **ومهمّة أُلغيَت لا تُوصَف بفشل** (م٣/إصلاح): كان الخروج بعد الإلغاء
    /// يكتب «✗ فشلت المعالجة: أُلغيت المعالجة» بعد «🛑 أُلغيت» فيمحو أثره
    /// ويُظهر فشلاً لعملٍ أُلغي عمداً. فالنصّ ورتبته يُختاران هنا في موضع واحد.
    pub(super) fn end(&mut self, cfg: &TgConfig, text: String) {
        let (rank, text) = self.terminal(text);
        self.push(cfg, text, true, no_keyboard(), rank);
    }

    /// النصّ والرتبة عند الخروج: إلغاءٌ صريح، أو النصّ كما هو.
    pub(super) fn terminal(&self, text: String) -> (StatusRank, String) {
        if self.cancel.load(Ordering::SeqCst) {
            (StatusRank::Cancelled, CANCELLED_TEXT.to_string())
        } else {
            (StatusRank::Finished, text)
        }
    }

    pub(super) fn push(
        &mut self,
        cfg: &TgConfig,
        text: String,
        force: bool,
        keyboard: Value,
        rank: StatusRank,
    ) {
        if !force && self.last.elapsed() < EDIT_MIN_GAP {
            return;
        }
        self.last = Instant::now();
        let terminal = rank >= StatusRank::Finished;
        let shown = if self.message_id == 0 {
            true
        } else {
            status_push(
                cfg,
                self.chat_id,
                self.message_id,
                rank,
                &text,
                keyboard.clone(),
            )
        };
        if shown {
            self.text = text;
            // اللوحة الفارغة تعني «انتهت» — يُسجَّل ذلك حتى لا تُعاد الإزالة مرّتين.
            self.button_live = !keyboard_is_empty(&keyboard);
        } else if terminal {
            // رتبتُنا النهائية رُفضت لأن رسالةً أحدث سبقتنا (إلغاءٌ كتب نصّه
            // عليها) ⇒ الرسالة **منتهية** وإن لم نكتب نحن، ويجب ألا يبقى زرٌّ
            // عليها. **ولا نكتب نصّنا القديم** — كان سيطمس الإلغاء.
            self.button_live = false;
        }
    }
}

/// **ضمانة بنيوية**: على كل باب خروج من `run_job` — نجاحاً أو خطأً أو ذعراً —
/// يُزال زرّ الإلغاء بلوحة فارغة صراحةً إن لم يكن فرعٌ قد أزاله. فلا يبقى زرّ
/// إلغاء على مهمّة منتهية، ولا يتوقّف ذلك على تذكّر كل فرع.
///
/// **وحدّه المعلَن اليوم**: كل فروع `run_job` الحالية تُنادي `end()` أو تُزيل
/// اللوحة صراحةً، فلا فرعَ يُنفّذ هذا الحارس وحده **إلا الذعر** (فكّ مكدّس) —
/// ولا يُصطنَع ذعرٌ من البيانات (`Job` كلّها بيانات عاديّة، والمقابض تُعالَج
/// من التسمّم بـ`unwrap_or_else(|p| p.into_inner())`). فالاختبارات تقيس الحارس
/// **في موضعه**: إسقاطٌ صريح بلا `end` (يُزيل الزرّ)، وبعد `end` (لا يُرسل
/// تعديلاً زائداً).
pub(super) struct CancelButtonGuard<'a> {
    pub(super) cfg: &'a TgConfig,
    pub(super) status: &'a std::cell::RefCell<StatusMsg>,
}

impl Drop for CancelButtonGuard<'_> {
    fn drop(&mut self) {
        let s = self.status.borrow();
        if s.message_id != 0 && s.button_live && !s.text.is_empty() {
            // **النصّ بحسب الحال**: مهمّة أُلغيَت لا يُعاد كتابة تقدّمها القديم
            // فوق نصّ الإلغاء — يُكتب نصّ الإلغاء نفسه، ورتبته نهائية.
            let (rank, text) = s.terminal(s.text.clone());
            let _ = status_push(
                self.cfg,
                s.chat_id,
                s.message_id,
                rank,
                &text,
                no_keyboard(),
            );
        }
    }
}

/// الجذر الثابت لملفات تيليجرام (`<data_dir>/telegram`): يستضيف `stats/`
/// و`stats.lock` وملفات خادم Bot API المحلي — لا تُمرَّر له `clear_scratch` أبداً (`F-P0-02`).
pub(super) fn telegram_root(app_data: &Path) -> PathBuf {
    let d = app_data.join("telegram");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// مجلد المؤقتات المعزول (`<data_dir>/telegram/scratch`): مخصَّص حصراً لملفات
/// التنزيل والضغط الوسيطة التي تُمسح عند إقلاع العامل (`F-P0-02`).
pub(super) fn scratch_dir(app_data: &Path) -> PathBuf {
    let d = telegram_root(app_data).join("scratch");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Nothing in the Telegram scratch dir is user data: it holds our copy of a
/// file the user sent, plus our compression intermediates (the delivered
/// result itself goes to the results folder). So it can always be emptied —
/// at worker start (leftovers from a crashed run) and at the end of every job
/// on EVERY exit path, via `Drop`.
#[derive(Default)]
pub(super) struct ScratchGuard {
    pub(super) files: Vec<PathBuf>,
}

impl ScratchGuard {
    pub(super) fn track(&mut self, p: &Path) {
        self.files.push(p.to_path_buf());
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        for f in &self.files {
            match std::fs::remove_file(f) {
                Ok(()) => tracing::debug!(target: "telegram", "حُذف مؤقت: {}", f.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(target: "telegram", "تعذر حذف المؤقت {}: {e}", f.display())
                }
            }
        }
    }
}

/// Empty the scratch dir. Only called when no job can be running (worker
/// start), so a plain wipe is safe — and it heals whatever a killed run left
/// behind (field report: 150MB of stale results, 2026-09-11).
pub(super) fn clear_scratch(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut freed: u64 = 0;
    let mut n = 0;
    for e in entries.flatten() {
        // دفاع بالعمق (`F-P0-02`): لا تُمسّ `stats` ولا `stats.lock` حتى لو
        // استُدعيت الدالة يوماً على المجلد الأب `<data_dir>/telegram`.
        if is_protected_stats_entry_name(&e.file_name()) {
            continue;
        }
        let p = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let size = meta.len();
        let removed = if meta.file_type().is_symlink() {
            // لا تتبع الروابط الرمزية أبداً عبر `remove_dir_all`.
            std::fs::remove_file(&p)
                .or_else(|_| std::fs::remove_dir(&p))
                .is_ok()
        } else if meta.is_dir() {
            std::fs::remove_dir_all(&p).is_ok()
        } else {
            std::fs::remove_file(&p).is_ok()
        };
        if removed {
            freed += size;
            n += 1;
        }
    }
    if n > 0 {
        tracing::info!(
            target: "telegram",
            "نُظّف مجلد تيليجرام المؤقت: {n} ملفاً ({:.1}MB)",
            freed as f64 / (1024.0 * 1024.0)
        );
    }
}

pub(super) fn out_dir() -> PathBuf {
    crate::results_dir()
}

pub(super) fn run_job(
    cfg: &TgConfig,
    job: Job,
    stop: &Arc<AtomicBool>,
    oversize: &Arc<Mutex<OversizeStore>>,
    // فتحة المشغّل (م٤): `None` في الاختبارات التي تنادي `run_job` مباشرةً
    // بلا طابور — والمسار الإنتاجي يمرّرها دائماً.
    mut slot: Option<&mut JobSlot>,
) {
    // ① المهمّة «جارية» **قبل** أن تخرج من عدّاد القناة: لا لحظة تكون فيها في
    //    لا عدّاد (وإلا عُدّ «دورك» ناقصاً في تلك النافذة).
    let _in_flight = InFlightGuard::enter();
    dec(&QUEUE_DEPTH);
    if let Ok(mut st) = status().lock() {
        st.queue = QUEUE_DEPTH.load(Ordering::SeqCst);
    }
    let row_id = job.row_id;
    jobs_started(row_id);
    // الافتراض `failed` حتى يُقال `ok()` صراحةً عند نجاةٍ مُثبَتة.
    let mut row = JobRowGuard {
        id: row_id,
        ok: false,
    };
    // **م٣: التسجيل قبل التنزيل لا بعده.** قبله كانت المهمّة خارج السِجلّ حتى
    // `run_separation`، فكان زرّ الإلغاء (و`/kill`) يردّ «لا مهمّة جارية» كذباً
    // وهو ظاهر على الشاشة — قياس: للمهمّة نافذة تحضير كاملة لا يُلغيها أحد.
    // والمسار يُثبَّت لاحقاً (`set_path`) فور أن يصير معلوماً: `None` هنا صادق
    // (لم يُعرف بعد)، ولا يكسر مطابقة الواجهة بالمسار.
    // **م٣: التسجيل قبل التنزيل لا بعده.** قبله كانت المهمّة خارج السِجلّ حتى
    // `run_separation`، فكان زرّ الإلغاء (و`/kill`) يردّ «لا مهمّة جارية» كذباً
    // وهو ظاهر على الشاشة — قياس: للمهمّة نافذة تحضير كاملة لا يُلغيها أحد.
    // والمسار يُثبَّت لاحقاً (`set_path`) فور أن يصير معلوماً: `None` هنا صادق
    // (لم يُعرف بعد)، ولا يكسر مطابقة الواجهة بالمسار.
    let early = slots::register_early(&job_label(job.chat_id, job.user_id), None);

    let app_data = crate::paths::data_dir();
    let root = telegram_root(&app_data);
    let scratch = scratch_dir(&app_data);
    // Delivered results live with the user's other results; the scratch dir
    // holds only our copy of a sent file and compression intermediates.
    let results = out_dir();
    let _ = std::fs::create_dir_all(&results);
    let Job {
        chat_id,
        user_id,
        user: job_user,
        source,
        mode,
        src_msg_id,
        status_msg_id,
        file: job_file,
        row_id: _,
    } = job;

    let label = mode_label(mode);
    // رمز الإلغاء **رمز المهمّة نفسه**: ضغطة الزرّ تضبطه، فيتوقّف التنزيل
    // (‏yt-dlp يستقبل هذا العلم بعينه ويستطلع عليه)، وتُقتل شجرته لأن سياق
    // المهمّة مثبَّت على هذا الخيط منذ `register_early`.
    //
    // **ويُقرأ قبل إنشاء رسالة الحالة** (م٣/إصلاح): نصّ الخروج يُختار به —
    // فمهمّة أُلغيَت تُوصَف بإلغاء لا بفشل.
    let cancel = early.cancel_flag();
    // ② «بدأت المعالجة» تُقال **الآن** لا عند الضغط على الزرّ. ورسالة الحالة هي
    //    **رسالة السؤال نفسها** حين أمكن: رسالة واحدة للملف تُحرَّر في مكانها
    //    (لا رسالة لكل تحديث)، وزرّ الإلغاء يحلّ محلّ أزرار الوضع.
    //
    //    **ورتبتها `Running`** (م٣/إصلاح): هي أعلى من `Queued`، فإشعار الانتظار
    //    المتأخّر (يُحرَّر من خيط التحديثات) لا يمحوها إن وصل بعدها.
    let msg_id = if status_msg_id != 0 {
        let _ = status_push(
            cfg,
            chat_id,
            status_msg_id,
            StatusRank::Running,
            &running_text(label),
            cancel_button(chat_id, user_id),
        );
        status_msg_id
    } else {
        send_message(
            cfg,
            chat_id,
            &running_text(label),
            Some(cancel_button(chat_id, user_id)),
            Some(src_msg_id),
        )
        .unwrap_or(0)
    };
    // RefCell: the progress closure AND the stage closure both report through
    // the same status message, and two `&mut` captures cannot coexist.
    let status = std::cell::RefCell::new(StatusMsg::new(chat_id, user_id, msg_id, cancel.clone()));
    // ضمانة بنيوية: **على كل باب خروج** يُزال زرّ الإلغاء صراحةً لو نسي فرعٌ
    // ذلك، فلا يبقى زرّ على مهمّة منتهية أبداً.
    let _cancel_button_guard = CancelButtonGuard {
        cfg,
        status: &status,
    };

    // 1. Obtain the input. Everything this job creates inside the scratch dir
    //    is disposable and tracked here, so no exit path can leak it.
    let mut scratch_files = ScratchGuard::default();
    let input: PathBuf = match &source {
        Source::Link(url) => {
            status
                .borrow_mut()
                .set(cfg, download_status_text(0.0), true);
            let dir = out_dir();
            let _ = std::fs::create_dir_all(&dir);
            let dl = |p: f32| {
                status
                    .borrow_mut()
                    .set(cfg, download_status_text(f64::from(p) * 100.0), false);
                !stop.load(Ordering::SeqCst)
            };
            match crate::yt_dlp::download_media(
                url,
                &dir,
                &dl,
                &cancel,
                crate::yt_dlp::Source::Telegram,
            ) {
                Ok(p) => p,
                Err(e) => {
                    status.borrow_mut().end(cfg, format!("✗ فشل التنزيل: {e}"));
                    return;
                }
            }
        }
        Source::File {
            file_id,
            name,
            size,
        } => {
            if !cfg.is_local() && *size > 0 && *size > CLOUD_DOWNLOAD_MAX_BYTES {
                // الرسالة تحمل زرّ الإلغاء من إنشائها، فيُزال **صراحةً** هنا —
                // ومن البوابة الواحدة (`end`) لا بتعديلٍ مباشر: كل كتابة على
                // رسالة الحالة تمرّ من موضع واحد، فلا خيطان بلا ترتيب.
                status.borrow_mut().end(
                    cfg,
                    format!(
                        "✗ حجم الملف {} يتجاوز حد تيليجرام للتنزيل ({}).\n\
                         أرسل المقطع كرابط (بلا حد)، أو فعّل الخادم المحلي من الإعدادات.",
                        human_mb(*size),
                        human_mb(CLOUD_DOWNLOAD_MAX_BYTES)
                    ),
                );
                return;
            }
            status
                .borrow_mut()
                .set(cfg, RECEIVING_TEXT.to_string(), true);
            let (confined, size) = match get_file(cfg, file_id) {
                Ok(v) => v,
                Err(e) => {
                    status
                        .borrow_mut()
                        .end(cfg, format!("✗ تعذر استلام الملف: {e}"));
                    return;
                }
            };
            // الحجم صار معلوماً ⇒ **يظهر العدّاد فوراً**، ولا يُنتظر أوّل كتلة.
            if size > 0 {
                status.borrow_mut().set(cfg, receive_status_text(0.0), true);
            }
            let safe = sanitize_name(name);
            let dest = scratch.join(format!("{}_{}", nanos(), safe));
            // **ج2**: المسار المقيَّد هو مصدر القراءة الوحيد — المحليّ محلول
            // داخل مجلد العمل (نسبيّاً تحت `work` أو مطلقٍ يقع تحته)، والسحابيّ
            // نسبّيّ فضاء الملفات الافتراضي. لا قراءة من خارج التقييم إطلاقاً.
            match confined {
                ConfinedPath::LocalInsideWork(src) => {
                    match verify_confined_local_file(&src, &root) {
                        Ok(verified_src) => match std::fs::copy(&verified_src, &dest) {
                            Ok(_) => {
                                scratch_files.track(&dest);
                                dest
                            }
                            Err(e) => {
                                status
                                    .borrow_mut()
                                    .end(cfg, format!("✗ تعذر نسخ الملف: {e}"));
                                return;
                            }
                        },
                        Err(e) => {
                            status.borrow_mut().end(cfg, format!("✗ {e}"));
                            return;
                        }
                    }
                }
                ConfinedPath::CloudRelative(remote) => {
                    match download_cloud_file(
                        cfg,
                        &remote,
                        &dest,
                        CLOUD_DOWNLOAD_MAX_BYTES,
                        &cancel,
                        &|written| report_receive_progress(cfg, &status, size, written),
                    ) {
                        Ok(_) => {
                            scratch_files.track(&dest);
                            dest
                        }
                        Err(e) => {
                            status.borrow_mut().end(cfg, format!("✗ {e}"));
                            return;
                        }
                    }
                }
            }
        }
    };

    // 2. Probe: duration decides whether a cloud upload can carry a picture.
    // المسار صار معلوماً ⇒ يُثبَّت في السِجلّ (تطابق الواجهة بالمسار كما في م٢).
    early.set_path(&input.to_string_lossy());
    let info = crate::media::probe(&input).ok();
    let duration = info.as_ref().map(|i| i.duration_secs).unwrap_or(0.0);
    let source_has_video = info
        .as_ref()
        .map(|i| i.has_video && !i.video_is_cover_art)
        .unwrap_or(false);
    let render_video =
        source_has_video && !cfg.audio_only && video_worth_rendering(duration, cfg.is_local());
    if source_has_video && !render_video && !cfg.audio_only {
        status.borrow_mut().set(
            cfg,
            format!(
                "ℹ️ المقطع طويل ({}) — لا يمكن أن يحمل الفيديو داخل حد تيليجرام، \
                 سأرسل الصوت بجودة كاملة.",
                format_duration(duration)
            ),
            true,
        );
    }

    // 3. Process.
    let s = APP
        .get()
        .and_then(|a| {
            use tauri::Manager;
            a.try_state::<crate::AppState>().map(|st| {
                st.settings
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
            })
        })
        .unwrap_or_default();
    let kind = if render_video {
        OutKind::Video { max_height: None }
    } else {
        OutKind::Audio {
            fmt: OutFormat::Mp3,
        }
    };
    // **آخر تقدّم كلّي معلوم**: يكتبه تقرير التقدّم وتقرأه المرحلة، فلا يهبط
    // الشريط إلى الصفر عند انتقالٍ بين مرحلتين — ولا نُكرّر في تلغرام حساب
    // `pipeline` الداخليّ (`0.05 + p * 0.85`).
    let overall = std::cell::Cell::new(0.0f32);
    let prog = |p: f32| report_process_progress(cfg, &status, row_id, &overall, stop, p);
    let stage = |name: &str, _p: f32| report_process_stage(cfg, &status, &overall, name);
    // م١: مهمّة البوت تأخذ فتحة جهاز مثل كل مدخل آخر.
    // م٢: ووسمها يحمل معرّف المحادثة (`telegram:<chat_id>`) فيجدها `/kill`،
    // ويُسجَّل مسار الإدخال معها فتظهر الواجهةُ المهمّةَ بمصدرها.
    // م٣: والتسجيل **مبكر** (فُتح قبل التنزيل)، فلا تُسجَّل المهمّة مرّتين ولا
    // يُبنى رمز إلغاء ثانٍ — الفتحة وحدها تُؤخذ هنا.
    let processed = slots::run_separation_registered(
        early,
        // Results land in the user's results folder — the same place the
        // browser bridge puts them — NOT in our scratch dir. That was the bug
        // behind the 150MB of "temporary" files the owner found in AppData:
        // the delivered artefact was being written to the scratch folder and
        // never cleaned (2026-09-11).
        &input,
        &results,
        slots::SeparateOptions {
            mode,
            kind,
            keep_instrumental: false,
            keep_vocals: true,
            use_cuda: s.cuda,
        },
        slots::SeparateHooks {
            progress: &prog,
            stage: &stage,
            sink: None,
            priority: None,
        },
    );
    let out = match processed {
        Ok(o) => o,
        Err(e) => {
            status
                .borrow_mut()
                .end(cfg, format!("✗ فشلت المعالجة: {e}"));
            // A Telegram-sent copy is ours (the guard removes it); a link
            // download is kept for inspection, exactly like the bridge does.
            if matches!(source, Source::Link(_)) {
                let _ = std::fs::remove_file(&input);
            }
            return;
        }
    };
    // **الموارد صارت حرة الآن** (نداء المحرّك انتهى وفتحة الجهاز أُعيدت):
    // فتحة المشغّل تُحرَّر هنا — **قبل** أي انتظار بشري أدناه (سؤال التجاوز
    // وضغطات الأعضاء) وقبل الإرسال. فلا يبقى مستخدمٌ خارج السقف لأن غيره
    // ينتظر ضغطة. (والتحرير يقع في `Drop` أيضاً على كل باب خروج آخر.)
    if let Some(s) = slot.as_mut() {
        s.release();
    }

    // 4. Pick the artifact and decide how to deliver it.
    let produced = out
        .video
        .clone()
        .or_else(|| out.vocals.clone())
        .or_else(|| out.instrumental.clone());
    let Some(produced) = produced else {
        status.borrow_mut().end(cfg, "✗ لم ينتج ملف".into());
        return;
    };
    let has_video = produced
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mp4"))
        .unwrap_or(false);
    let bytes = std::fs::metadata(&produced).map(|m| m.len()).unwrap_or(0);
    let plan = plan_delivery(bytes, duration, has_video, cfg.audio_only, cfg.is_local());

    let to_send: PathBuf = match plan {
        Delivery::Video => produced.clone(),
        Delivery::VideoShrunk { target_kbps } => {
            status.borrow_mut().set(
                cfg,
                format!(
                    "🗜️ الناتج {} — أضغطه ليدخل في حد تيليجرام…",
                    human_mb(bytes)
                ),
                true,
            );
            let shrunk = scratch.join(format!("tg_{}_small.mp4", nanos()));
            scratch_files.track(&shrunk);
            let height = info.as_ref().and_then(|i| i.height).map(|h| h.min(720));
            match crate::media::transcode_to_bitrate(
                &produced,
                &shrunk,
                target_kbps,
                AUDIO_KBPS,
                height,
            ) {
                Ok(p) => {
                    let small = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    if small > CLOUD_SEND_MAX_BYTES {
                        // Still over: the honest fallback is the audio track.
                        match audio_fallback(cfg, &produced, &scratch, &mut scratch_files) {
                            Some(a) => a,
                            None => {
                                status
                                    .borrow_mut()
                                    .end(cfg, "✗ تعذر تصغير الناتج ليدخل في حد تيليجرام".into());
                                return;
                            }
                        }
                    } else {
                        p
                    }
                }
                Err(e) => {
                    tracing::warn!(target: "telegram", "transcode failed: {e}");
                    match audio_fallback(cfg, &produced, &scratch, &mut scratch_files) {
                        Some(a) => a,
                        None => {
                            status
                                .borrow_mut()
                                .end(cfg, format!("✗ تعذر ضغط الناتج: {e}"));
                            return;
                        }
                    }
                }
            }
        }
        Delivery::Audio => {
            if has_video {
                match audio_fallback(cfg, &produced, &scratch, &mut scratch_files) {
                    Some(a) => a,
                    None => {
                        status.borrow_mut().end(cfg, "✗ تعذر استخراج الصوت".into());
                        return;
                    }
                }
            } else {
                produced.clone()
            }
        }
    };

    // 5. Send it — أو **اسأل** عند التجاوز (م٣): الرفض الصامت كان يترك الناتج
    //    عالقاً بلا خيار. والسؤال يُطرح هنا **بعد** أن فرغت فتحة الجهاز
    //    (`run_separation` أعادت)، فلا تُحتجز مورد على انتظار ضغطة (شرط م٣).
    let bytes_out = std::fs::metadata(&to_send).map(|m| m.len()).unwrap_or(0);
    if !cfg.is_local() && bytes_out > CLOUD_SEND_MAX_BYTES {
        // **يُسأل عن الناتج الأصلي في مجلد النتائج** — لا عن `to_send` الذي قد
        // يكون وسيطاً في المجلد المؤقّت (`ScratchGuard` يمحوه عند الخروج)، فكان
        // السؤال يشير إلى ملفٍ محذوف.
        let ask = OversizeAsk {
            chat_id,
            user_id,
            user: &job_user,
            src_msg_id,
            produced: &produced,
            duration_secs: duration,
            has_video,
            bytes: bytes_out,
            height: info.as_ref().and_then(|i| i.height).map(|h| h.min(720)),
            file: &job_file,
        };
        match ask_oversize(cfg, oversize, ask) {
            // المعالجة نجحت والملف موجود وينتظر قراراً: هذا ليس فشلاً.
            Ok(()) => {
                row.ok();
                // الحالة تُنهى بزرٍّ مُزال: لا شيء يُلغى بعد الآن.
                status.borrow_mut().end(
                    cfg,
                    format!(
                        "⏳ الناتج {} فوق حدّ الإرسال — سألتك في الرسالة أدناه.",
                        human_mb(bytes_out)
                    ),
                );
            }
            Err(e) => {
                status
                    .borrow_mut()
                    .end(cfg, format!("✗ تعذّر طرح سؤال الضغط: {e}"));
            }
        }
        if matches!(source, Source::Link(_)) {
            let _ = std::fs::remove_file(&input);
        }
        return;
    }
    status.borrow_mut().set(cfg, "📤 جارٍ الإرسال…".into(), true);
    let caption = format!(
        "🎧 HaramLite — أُزيلت الموسيقى ({})\nالوضع: {}",
        human_mb(bytes_out),
        mode_label(mode)
    );
    // م٣: الناتج **ردٌّ على رسالة المستخدم** فيقع تحت الوسائط المعالجة.
    match send_media(cfg, chat_id, &to_send, &caption, Some(src_msg_id)) {
        Ok(()) => {
            row.ok();
            // م٥: الإحصاء يُدوَّن **عند التسليم الناجح وحده** — ملفٌّ واحد
            // بحجمه، بعد أن وصل صاحبه فعلاً. والفشل لا يُدوَّن (فلا رقم يكذب)
            // ولا يُكتب سطر (فلا ملفّ ينمو)، والفشلُ نفسه يُعلَن في الحالة أعلاه.
            note_stats_delivery(user_id, &job_user, bytes_out);
            status.borrow_mut().end(
                cfg,
                format!(
                    "✅ تم — {} في {:.0} ثانية",
                    human_mb(bytes_out),
                    out.seconds
                ),
            );
        }
        Err(e) => {
            status.borrow_mut().end(cfg, format!("✗ فشل الإرسال: {e}"));
        }
    }
    // Housekeeping: a downloaded link source is ours, not the user's, and the
    // processed result already exists — drop it (same P2 rule as the bridge).
    // A Telegram-sent copy is removed by the guard on the way out.
    if matches!(source, Source::Link(_)) {
        let _ = std::fs::remove_file(&input);
    }
}

/// Extract a compact mp3 beside the produced file (cloud fallback path). The
/// output is disposable — the guard deletes it when the job ends.
pub(super) fn audio_fallback(
    cfg: &TgConfig,
    video: &Path,
    scratch: &Path,
    guard: &mut ScratchGuard,
) -> Option<PathBuf> {
    let _ = cfg;
    match crate::media::extract_audio(video, "mp3", scratch) {
        Ok(p) => {
            guard.track(&p);
            Some(p)
        }
        Err(e) => {
            tracing::warn!(target: "telegram", "audio fallback failed: {e}");
            None
        }
    }
}

pub(super) fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// File names arrive from the network: keep the extension, drop everything a
/// path could hide behind.
pub(super) fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.').to_string();
    if trimmed.is_empty() {
        format!("input_{}", nanos())
    } else {
        trimmed.chars().take(96).collect()
    }
}
