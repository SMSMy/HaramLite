use super::*;

// ── م٤: مسار تنبيه عضوٍ في مجموعة (فانيّ ← خاص ← المحادثة) ────────────────

/// أيّ طريقٍ سلك التنبيه فعلاً — **يُعاد ليُقاس**، فلا يُدَّعى مسارٌ لم يقع.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyPath {
    /// رسالة فانية في المجموعة (‏Bot API 10.2/10.3) — تحسينٌ لا عماد.
    Ephemeral,
    /// رسالة في **خاص العضو** (تعمل فقط إن كان قد بدأ محادثةً مع البوت).
    Private,
    /// رسالة في المحادثة نفسها — الطريق الأخير الذي لا يفشل.
    InChat,
}

/// يُبلّغ عضواً في مجموعة برسالةٍ موجزة. **ولا يُنفَّذ هنا**: الطلب يُدرَج في
/// طابور الإرسال، والسلسلة (فانية ← خاص ← المحادثة) تُسلك على **خيط الكاتب**.
///
/// **ولماذا لا هنا**: معرفة نجاح كل خطوة تحتاج نتيجتها، وانتظارُها على خيط
/// الاستطلاع يوقف قراءة التحديثات ومعها `/kill` — وهو العطل الذي أُزيل.
/// ويعيد `true` إن أُدرج الطلب.
///
/// **ولا يُبنى على الفانية**: التسليم غير مضمون (لا يصل غير المتّصلين)، والشكل
/// نفسُه تغيّر بين 10.2 و10.3 ⇒ فشلُها **ليس فشلاً**، بل خطوة تُتجاوز.
pub(super) fn notify_member(cfg: &TgConfig, chat_id: i64, user_id: i64, text: &str) -> bool {
    if !is_group_chat(chat_id) {
        // الخاص ليس عليه حصّة، فالنداء المباشر هو الأقصر — ويقع غالباً على خيط
        // المهامّ، ولا يمسّ خيط الاستطلاع في حالته الغالبة (بطاقة المالك).
        return send_message_now(cfg, user_id, text, None, None).is_ok();
    }
    send_group_async(
        cfg,
        SendItem::Notify {
            chat_id,
            user_id,
            text: text.to_string(),
        },
    )
}

/// محاولة إرسالٍ فانيّة بشكلٍ بعينه. **الشكل معامل** لا ثابت: 10.3 استبدلت
/// `receiver_user_id` بـ`ephemeral_message_parameters`، فالاثنان يُجرَّبان.
///
/// **ولا حصّة هنا**: معدّل الإرسال يُطبَّق في [`run_send_job`] — على خيط الكاتب
/// وحده. ومن نادى هذه من خيط غيره نادى [`pace_group_send`] قبله.
pub(super) fn send_ephemeral(
    cfg: &TgConfig,
    chat_id: i64,
    user_id: i64,
    text: &str,
    shape: &str,
) -> Result<i64, String> {
    let mut body = json!({ "chat_id": chat_id, "text": text, "disable_web_page_preview": true });
    body[shape] = if shape == EPHEMERAL_PARAMS_V10_3 {
        // 10.3: كائنٌ يحمل المستقبِل.
        json!({ "receiver_user_id": user_id })
    } else {
        // 10.2: الحقل مسطّح على الرسالة.
        json!(user_id)
    };
    let v = call(cfg, "sendMessage", &body, Duration::from_secs(20))?;
    Ok(v.get("message_id").and_then(Value::as_i64).unwrap_or(0))
}

// ── HTTP: cloud and local speak the same language ───────────────────────────

pub(super) fn call(
    cfg: &TgConfig,
    method: &str,
    body: &Value,
    timeout: Duration,
) -> Result<Value, String> {
    let url = format!("{}/{}", cfg.api(), method);
    let body = &localize_body(body_lang(body), method, body);
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send_json(body.clone());
    match resp {
        Ok(mut r) => {
            let code = r.status().as_u16();
            if (200..=299).contains(&code) {
                let v: Value = r
                    .body_mut()
                    .read_json()
                    .map_err(|e| redact(&cfg.token, e.to_string()))?;
                if v.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                    Ok(v.get("result").cloned().unwrap_or(Value::Null))
                } else {
                    Err(redact(&cfg.token, describe(&v)))
                }
            } else {
                // Telegram answers 4xx with a JSON body that explains itself — keep it.
                match r.body_mut().read_json::<Value>() {
                    Ok(v) => {
                        let d = redact(&cfg.token, describe(&v));
                        if code == 401 && !d.contains("Unauthorized") {
                            Err(format!("HTTP 401: {d}"))
                        } else {
                            Err(d)
                        }
                    }
                    Err(_) => Err(format!("HTTP {code}")),
                }
            }
        }
        Err(e) => Err(redact(&cfg.token, e.to_string())),
    }
}

pub(super) fn describe(v: &Value) -> String {
    v.get("description")
        .and_then(Value::as_str)
        .unwrap_or("خطأ غير معروف من تيليجرام")
        .to_string()
}

/// Nothing we display, send or store may carry the bot token. ureq's transport
/// errors begin with the URL (`error.rs`: `write!(f, "{}: ", url)`) and every
/// Telegram URL is `/bot<token>/…`, so a network hiccup would otherwise print
/// the secret — and one of those strings (`✗ فشل الإرسال: …`) is posted INTO the
/// Telegram chat itself, where it would sit in the history forever.
/// Found by reading ureq's source, 2026-09-11. Every error path goes through here.
pub(super) fn redact(token: &str, msg: String) -> String {
    if token.is_empty() {
        return msg;
    }
    msg.replace(token, "<التوكن محجوب>")
}

pub(super) fn get_updates(cfg: &TgConfig, offset: i64) -> Result<Vec<Value>, String> {
    let body = json!({
        "offset": offset,
        "timeout": LONG_POLL_SECS,
        // `my_chat_member` (م٤): لحظة **إضافة البوت إلى مجموعة** — وعندها وحدها
        // تُثبَّت رسالة التعريف (ت٩)، فلا تُثبَّت مع كل رسالة.
        "allowed_updates": ["message", "callback_query", "my_chat_member"],
    });
    let v = call(
        cfg,
        "getUpdates",
        &body,
        Duration::from_secs(LONG_POLL_SECS + 15),
    )?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

/// `reply_to` يجعل الرسالة **ردّاً على رسالة المستخدم الأصلية** (م٣): بلا هذا
/// الربط يقع الناتج في مكان آخر من المحادثة، وهو أصل شكوى «المحادثة مشتّتة».
/// والحمولة `reply_parameters: {message_id}` هي الصيغة الحالية في Bot API
/// (`reply_to_message_id` القديمة ما زالت تُقبل لكنها مهجورة).
///
/// **وهذا هو النداء الخام**: بلا حصّة وبلا طابور. يناديه الخاصُّ مباشرةً
/// (فلا حصّة عليه)، وخيطُ الكاتب بعد أن يكون قد أدّى الحصّة.
pub(super) fn send_message_now(
    cfg: &TgConfig,
    chat_id: i64,
    text: &str,
    keyboard: Option<Value>,
    reply_to: Option<i64>,
) -> Result<i64, String> {
    let mut body = json!({ "chat_id": chat_id, "text": text, "disable_web_page_preview": true });
    if let Some(k) = keyboard {
        body["reply_markup"] = k;
    }
    if let Some(id) = reply_to.filter(|id| *id != 0) {
        body["reply_parameters"] = json!({ "message_id": id });
    }
    let v = call(cfg, "sendMessage", &body, Duration::from_secs(20))?;
    Ok(v.get("message_id").and_then(Value::as_i64).unwrap_or(0))
}

/// **إدراج طلبٍ في طابور الإرسال** — يعيد `true` إن أُدرج.
///
/// وهو الموضع الذي يمرّ منه كل إرسالٍ في **مجموعة**: لا حصّة هنا ولا انتظار،
/// والكاتب وحده ينام على المعدّل. ويعيد إنشاء خيط الكاتب إن لم يكن قائماً.
pub(super) fn send_group_async(cfg: &TgConfig, item: SendItem) -> bool {
    ensure_send_writer();
    send_queue().push(SendJob {
        cfg: cfg.clone(),
        item,
    });
    true
}

/// الواجهة التي يناديها الكود كلّه — مع تمرير خانة اختيارية (`F-P2-18`).
///
/// * **محادثة خاصة** ⇒ نداءٌ مباشر (لا حصّة على الخاص أصلاً) ويُعاد معرّفه مع
///   كتابته في `id_slot` فوراً إن وُجدت.
/// * **مجموعة** ⇒ يُدرَج في الطابور مع `id_slot` فيكتبه خيط الكاتب بعد الإرسال.
pub(super) fn send_message_with_slot(
    cfg: &TgConfig,
    chat_id: i64,
    text: &str,
    keyboard: Option<Value>,
    reply_to: Option<i64>,
    id_slot: Option<IdSlot>,
) -> Result<i64, String> {
    if !is_group_chat(chat_id) {
        let id = send_message_now(cfg, chat_id, text, keyboard, reply_to)?;
        if let Some(slot) = id_slot {
            if id != 0 {
                slot.store(id, Ordering::SeqCst);
            }
        }
        return Ok(id);
    }
    send_group_async(
        cfg,
        SendItem::Message {
            chat_id,
            text: text.to_string(),
            keyboard,
            reply_to,
            pin: false,
            id_slot,
        },
    );
    Ok(0)
}

pub(super) fn send_message(
    cfg: &TgConfig,
    chat_id: i64,
    text: &str,
    keyboard: Option<Value>,
    reply_to: Option<i64>,
) -> Result<i64, String> {
    send_message_with_slot(cfg, chat_id, text, keyboard, reply_to, None)
}

/// إرسالٌ في مجموعة **يُنتظَر معرّفُه** — `SEND_ID_WAIT` حدّاً أقصى.
///
/// **ولا يناديه خيط الاستطلاع**: انتظارُه هناك هو الحجب الذي أُزيل، فمن ناداه
/// من خيط مهمّةٍ (سؤال التجاوز) لم يمسّ قراءة التحديثات.
pub(super) fn send_message_wait_id(
    cfg: &TgConfig,
    chat_id: i64,
    text: &str,
    keyboard: Option<Value>,
    reply_to: Option<i64>,
) -> Result<i64, String> {
    if !is_group_chat(chat_id) {
        return send_message_now(cfg, chat_id, text, keyboard, reply_to);
    }
    let slot: IdSlot = Arc::new(AtomicI64::new(0));
    send_group_async(
        cfg,
        SendItem::Message {
            chat_id,
            text: text.to_string(),
            keyboard,
            reply_to,
            pin: false,
            id_slot: Some(slot.clone()),
        },
    );
    let started = Instant::now();
    loop {
        let id = slot.load(Ordering::SeqCst);
        if id != 0 {
            return Ok(id);
        }
        if started.elapsed() >= SEND_ID_WAIT {
            return Err("انتهت مهلة انتظار معرّف الرسالة من طابور الإرسال".to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn edit_message(
    cfg: &TgConfig,
    chat_id: i64,
    message_id: i64,
    text: &str,
) -> Result<(), String> {
    edit_message_kb(cfg, chat_id, message_id, text, None)
}

/// تحرير **مع لوحة أزرار**: يلزم حين تصير رسالة السؤال (وفيها أزرار الوضع)
/// رسالةَ حالةٍ تحمل زرّ الإلغاء — وإلا بقيت أزرار الوضع على رسالةٍ تقول
/// «بدأت المعالجة».
pub(super) fn edit_message_kb(
    cfg: &TgConfig,
    chat_id: i64,
    message_id: i64,
    text: &str,
    keyboard: Option<Value>,
) -> Result<(), String> {
    let mut body = json!({ "chat_id": chat_id, "message_id": message_id, "text": text });
    if let Some(k) = keyboard {
        body["reply_markup"] = k;
    }
    call(cfg, "editMessageText", &body, Duration::from_secs(20)).map(|_| ())
}

pub(super) fn answer_callback(cfg: &TgConfig, id: &str, text: &str) {
    let body = json!({ "callback_query_id": id, "text": text });
    let _ = call(cfg, "answerCallbackQuery", &body, Duration::from_secs(10));
}

pub(super) fn get_file(cfg: &TgConfig, file_id: &str) -> Result<(ConfinedPath, u64), String> {
    let root = telegram_root(&crate::paths::data_dir());
    let v = call(
        cfg,
        "getFile",
        &json!({ "file_id": file_id }),
        Duration::from_secs(30),
    )?;
    let path = v
        .get("file_path")
        .and_then(Value::as_str)
        .ok_or("لا مسار للملف في رد تيليجرام")?
        .to_string();
    let size = v.get("file_size").and_then(Value::as_u64).unwrap_or(0);
    let confined = confine_file_path(&path, cfg.is_local(), &root).map_err(|e| format!("✗ {e}"))?;
    Ok((confined, size))
}

/// Cloud transport: files come over HTTPS and the bot is capped at 20 MB.
///
/// `cancel` (م٣): يُفحص بين الكتل، فزرّ الإلغاء يعمل **أثناء الاستلام** لا بعده
/// فقط — وكان قبل التسجيل المبكر لا يعمل إطلاقاً في هذه المرحلة.
pub(super) fn download_cloud_file(
    cfg: &TgConfig,
    remote_path: &str,
    dest: &Path,
    cap: u64,
    cancel: &std::sync::Arc<AtomicBool>,
    progress: &dyn Fn(u64),
) -> Result<u64, String> {
    // **ج2 — دفاعٌ ثانٍ بعمق**: المسار نسبّيّ فضاء الملفات الافتراضي حصراً —
    // `get_file` يقيد أصلاً وهنا الحرس نفسه على مدخل البناء مباشرة.
    let root = telegram_root(&crate::paths::data_dir());
    match confine_file_path(remote_path, false, &root)? {
        ConfinedPath::CloudRelative(_) => {}
        _ => return Err("مسار الملف غير نسبّيّ — رفض دائم".into()),
    }
    let url = format!(
        "{}/file/bot{}/{}",
        cfg.local_url
            .clone()
            .unwrap_or_else(|| "https://api.telegram.org".into()),
        cfg.token,
        remote_path
    );
    let resp = ureq::get(&url)
        .config()
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .call()
        .map_err(|e| redact(&cfg.token, e.to_string()))?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut out = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    // Read one byte past the cap so an over-limit file is detected, not stored.
    let mut limited = resp.into_body().into_reader().take(cap + 1);
    let mut buf = vec![0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(out);
            let _ = std::fs::remove_file(dest);
            return Err("أُلغي استلام الملف".to_string());
        }
        let n = match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(dest);
                return Err(format!("انقطع استلام الملف: {e}"));
            }
        };
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        written += n as u64;
        // **العدّاد من البايتات المستلمة** لا من تقدير — والمستدعي يعرف الحجم
        // الكلّي ويحسب النسبة ([`report_receive_progress`]).
        progress(written);
    }
    if written > cap {
        drop(out);
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "الملف أكبر من حد تيليجرام السحابي ({}) — أرسله كرابط، أو فعّل الخادم المحلي من الإعدادات",
            human_mb(cap)
        ));
    }
    Ok(written)
}

// ── multipart upload (hand-rolled: no extra dependency) ─────────────────────

/// Boundary + body framing for one file field. Split into head/tail so the file
/// itself is streamed from disk — a 2 GB local-server upload must never be
/// loaded into memory.
pub(super) struct MultipartBody {
    pub(super) head: Vec<u8>,
    pub(super) tail: Vec<u8>,
    pub(super) boundary: String,
}

impl MultipartBody {
    pub(super) fn build(
        fields: &[(&str, String)],
        file_field: &str,
        filename: &str,
        content_type: &str,
    ) -> Self {
        let boundary = format!("----HaramLiteBoundary{}", nanos());
        let mut head = Vec::new();
        for (k, v) in fields {
            head.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            head.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n").as_bytes(),
            );
            head.extend_from_slice(v.as_bytes());
            head.extend_from_slice(b"\r\n");
        }
        head.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        head.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{file_field}\"; filename=\"{filename}\"\r\n"
            )
            .as_bytes(),
        );
        head.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        let tail = format!("\r\n--{boundary}--\r\n").into_bytes();
        Self {
            head,
            tail,
            boundary,
        }
    }
}

/// POST one multipart body. Content-Length is declared explicitly (and asserted
/// by a unit test) so the request is never chunked — Telegram's edge is happier
/// with a known length, and progress/retry semantics stay predictable.
///
/// `content` is generic over the reader: a file on disk for media (streamed —
/// a 2 GB local-server upload must never be loaded into memory) or an in-memory
/// slice for the bot's own profile photo (‎19KB‎ compiled into the binary).
pub(super) fn post_multipart<R: Read>(
    url: &str,
    body: &MultipartBody,
    content: R,
    content_len: u64,
    timeout: Duration,
    token: &str,
) -> Result<Value, String> {
    let total = body.head.len() as u64 + content_len + body.tail.len() as u64;
    let mut reader = Cursor::new(body.head.clone())
        .chain(content)
        .chain(Cursor::new(body.tail.clone()));
    let resp = ureq::post(url)
        .config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .header(
            "Content-Type",
            &format!("multipart/form-data; boundary={}", body.boundary),
        )
        .header("Content-Length", &total.to_string())
        .send(ureq::SendBody::from_reader(&mut reader));
    match resp {
        Ok(mut r) => {
            let code = r.status().as_u16();
            if (200..=299).contains(&code) {
                let v: Value = r
                    .body_mut()
                    .read_json()
                    .map_err(|e| redact(token, e.to_string()))?;
                if v.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                    Ok(v.get("result").cloned().unwrap_or(Value::Null))
                } else {
                    Err(redact(token, describe(&v)))
                }
            } else {
                match r.body_mut().read_json::<Value>() {
                    Ok(v) => Err(redact(token, describe(&v))),
                    Err(_) => Err(format!("HTTP {code}")),
                }
            }
        }
        Err(e) => Err(redact(token, e.to_string())),
    }
}

/// POST one file from disk — الغلاف الذي تستعمله مسارات الوسائط.
pub(super) fn post_file(
    url: &str,
    body: &MultipartBody,
    file: std::fs::File,
    file_len: u64,
    timeout: Duration,
    token: &str,
) -> Result<Value, String> {
    post_multipart(url, body, file, file_len, timeout, token)
}

pub(super) fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// ترويسة `nanos()` — استُبدلت لرموز الطلبات بعدّاد ذرّي + `getrandom` (`F-P2-18`).
pub(super) static REQUEST_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn new_request_token() -> String {
    let seq = REQUEST_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut rand = [0u8; 8];
    if getrandom::fill(&mut rand).is_err() {
        for (i, b) in rand.iter_mut().enumerate() {
            *b = ((seq >> (i * 8)) & 0xff) as u8 ^ (i as u8).wrapping_mul(37);
        }
    }
    let r = u64::from_le_bytes(rand);
    format!("{seq:x}{r:016x}")
}

/// م٢/ج5 — **سقف عمر المعلَّق وبطاقة الموافقة**: ٢٤ ساعة. يومٌ كامل كافٍ لأي
/// قرار وضع أو موافقة، وما تجاوزه عنصرٌ لم يُقرَّر مصيره فيُطهَّر دورياً وزرُّه
/// يُردّ بردٍ مسمّى (لا صمتاً ولا نجاحاً كاذباً).
pub(super) const PENDING_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// **وفي الاختبارات وحدها** يمكن خفض العمر ([`ttl_ms_test_override`]) — نمط
/// `stall_test_override` في yt_dlp: `#[cfg(test)]` لا يصل إلى بناء الإصدار،
/// والرقم الإنتاجي مثبَّت باختبار (`the_production_ttl_is_twenty_four_hours`).
pub(super) fn ttl_ms() -> u64 {
    #[cfg(test)]
    if let Ok(g) = ttl_ms_test_override().lock() {
        if let Some(v) = *g {
            return v;
        }
    }
    PENDING_TTL_MS
}

/// منفذ الساعة الوهمية لج5: خفض عمر المعلَّق للاختبارات وحدها (نفس نمط
/// `stall_test_override` — لا يغيّر سلوكاً إنتاجيّاً أبداً).
#[cfg(test)]
pub(crate) fn ttl_ms_test_override() -> &'static Mutex<Option<u64>> {
    static OVERRIDE: Mutex<Option<u64>> = Mutex::new(None);
    &OVERRIDE
}

/// الآن بالمللي ثانية — ختم عمر المعلَّق والبطاقة (ج5).
pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// م٢/ج5 — **حكم الانتهاء النقي**: كم مضى منذ الختم مقابل العمر المضبوط.
/// نقيةٌ لتُقاس الساعة الوهمية بلا شبكة ولا خيوط.
pub(super) fn entry_expired(created_ms: u64, now: u64) -> bool {
    now.saturating_sub(created_ms) >= ttl_ms()
}

/// م٢/ج5 — **التطهير الدوري**: ما تجاوز عمره يُمسح من الخريطتين، وما مُسح
/// يُسجَّل (لا صمتاً). لا يُحرَّر شيء من تلغرام هنا — زرُّ العنصر الممسوح
/// يُردّ عليه بردّه المسمّى عند الضغط (الموضعان المسمّيان أدناه). الآن
/// **معاملةً** فتُقاس الساعة الوهمية بلا خيوط، والحلقة تمرّر `now_ms()`.
pub(super) fn sweep_expired_at(poll: &mut PollState, now: u64) -> (usize, usize) {
    let ttl = ttl_ms();
    let stale_pending: Vec<(i64, String)> = poll
        .pending
        .by_token
        .iter()
        .filter(|(_, p)| now.saturating_sub(p.created_ms) >= ttl)
        .map(|(k, _)| k.clone())
        .collect();
    for k in &stale_pending {
        if let Some(expired) = poll.pending.by_token.remove(k) {
            jobs_finished(expired.row_id, false);
        }
    }
    let stale_apv: Vec<String> = poll
        .approvals
        .by_token
        .iter()
        .filter(|(_, a)| now.saturating_sub(a.created_ms) >= ttl)
        .map(|(k, _)| k.clone())
        .collect();
    for k in &stale_apv {
        poll.approvals.by_token.remove(k);
    }
    if !stale_pending.is_empty() || !stale_apv.is_empty() {
        tracing::info!(
            target: "telegram",
            "تطهير ج5: أُسقط {} معلَّقاً و{} بطاقة موافقة تجاوزت عمرها ({} مللي ث)",
            stale_pending.len(),
            stale_apv.len(),
            ttl
        );
    }
    (stale_pending.len(), stale_apv.len())
}

pub(super) fn content_type_for(path: &Path) -> (&'static str, &'static str) {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4") => ("video", "video/mp4"),
        Some("mp3") => ("audio", "audio/mpeg"),
        Some("m4a") => ("audio", "audio/mp4"),
        Some("wav") => ("audio", "audio/wav"),
        Some("opus") => ("audio", "audio/ogg"),
        _ => ("document", "application/octet-stream"),
    }
}

/// Send one media file, choosing the Bot API method by extension.
///
/// `reply_to` (م٣): الناتج **ردٌّ على رسالة المستخدم** التي جاء منها الطلب،
/// فيقع تحت الوسائط المعالجة في المحادثة لا في ذيلها.
pub(super) fn send_media(
    cfg: &TgConfig,
    chat_id: i64,
    path: &Path,
    caption: &str,
    reply_to: Option<i64>,
) -> Result<(), String> {
    let (field, ctype) = content_type_for(path);
    let method = match field {
        "video" => "sendVideo",
        "audio" => "sendAudio",
        _ => "sendDocument",
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "haramlite.bin".into());
    let mut fields: Vec<(&str, String)> = vec![
        ("chat_id", chat_id.to_string()),
        ("caption", caption.to_string()),
        ("supports_streaming", "true".to_string()),
    ];
    // Bot API يقبل الكائنات المتشعّبة في multipart كـJSON مُسلسَل في حقل نصّي.
    if let Some(id) = reply_to.filter(|id| *id != 0) {
        fields.push(("reply_parameters", json!({ "message_id": id }).to_string()));
    }
    let body = MultipartBody::build(&fields, field, &name, ctype);
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let url = format!("{}/{}", cfg.api(), method);
    // Local uploads are instant; cloud uploads of tens of MB are not.
    let timeout = if cfg.is_local() {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(600)
    };
    post_file(&url, &body, file, len, timeout, &cfg.token).map(|_| ())
}
