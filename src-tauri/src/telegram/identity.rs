use super::*;

/// اسم المرفق في جسم `multipart`، **ويُذكر في `attach://` نفسه**: حقل `photo`
/// في `InputProfilePhotoStatic` **نصٌّ** لا ملف، فالصورة تُرفع باسمٍ ويُشار
/// إليها بـ`attach://<الاسم>`. وشرطان بحرفٍ واحد يفترقان ⇒ يرفض تلغرام الطلب.
pub(super) const BOT_PHOTO_ATTACH: &str = "photo_file";

/// صورة البوت: **JPG** لأن `InputProfilePhotoStatic` «a static profile photo
/// in the .JPG format» — والأصل في الخطة PNG فلا يُقبل.
///
/// **أمر التحويل** (‏`bin/ffmpeg.exe` · مقيس 2026-09-21):
/// ```text
/// ffmpeg -i IMG/haramless-app-icon.png -filter_complex
///   "[0:v]format=rgba,scale=512:512:flags=lanczos[fg];color=white:s=512x512[bg];[bg][fg]overlay=format=auto:shortest=1,format=yuvj420p"
///   -frames:v 1 -q:v 3 IMG/haramless-app-icon.jpg
/// ```
/// **البصمات (SHA-256)**: الأصل `IMG/haramless-app-icon.png` =
/// `07968EB2…C62145` (‏239,141 بايت · ‎1024×1024‎ · ‎rgba) · والناتج
/// `IMG/haramless-app-icon.jpg` = `6461F475…6ADC7C` (‏18,950 بايت · ‎512×512‎
/// · ‎yuvj420p). والأصل فيه شفافية حقيقية (‏`alphaextract`+`signalstats`:
/// ‏YMIN=0 · YAVG=246.245) وJPEG لا يحمل قناة ألفا، فرُكِّب على **أبيض
/// صريح** — وإلا صارت الزوايا الشفافة سوداء وتُرى في العرض الدائري.
///
/// **ولا يُدَّعى حدّ حجم/أبعاد للصورة الشخصية**: التوثيق لا يذكره (`m5-facts`
/// ١.٨)، والقياس الحقّ هو استجابة الـAPI عند أول رفع حقيقي. وما هنا **اختيارنا
/// المعلَن**: ‎512×512‎ لأن الصورة تُعرض صغيرة، و‎19KB‎ أقلّ من قاعدة الرفع
/// العامّة للصور (‎10MB‎) — وهي قاعدة **عامّة غير منصوصة** على هذه الدالّة.
pub(super) const BOT_PHOTO_JPG: &[u8] = include_bytes!("../../../IMG/haramless-app-icon.jpg");

/// اسم ملف الصورة في الرفع (‎.jpg‎ لأن الصيغة المطلوبة هي `.JPG`).
pub(super) const BOT_PHOTO_NAME: &str = "haramless-app-icon.jpg";

// ── م٥: الإحصاءات (من الملف وحده) ───────────────────────────────────────────

/// زرّ **«📊 إحصاءات»**. وضغطةٌ عليه ⇒ **رسالة واحدة** لا تعديلٌ لرسالة قائمة:
/// مسار التعديل التجميلي (`status_push`) يخصّ تقدّم مهمّة، والزرّ ليس تقدّماً —
/// ورسالةٌ واحدة لكل ضغطة تحترم سقف المجموعة (٢٠/دقيقة) بلا استهلاكه بأزرار.
/// ومعرّف الزرّ **ثابت**: لا يحمل معرّفاً لأن ما يُعرَض سجلُّ الضاغط نفسه.
pub(super) const STATS_CALLBACK: &str = "stats";

pub(super) fn stats_keyboard() -> Value {
    json!({ "inline_keyboard": [[{ "text": "📊 إحصاءات", "callback_data": STATS_CALLBACK }]] })
}

pub(super) fn help_keyboard() -> Value {
    json!({
        "inline_keyboard": [[
            { "text": "📊 إحصاءات", "callback_data": STATS_CALLBACK },
            { "text": "🌐 اللغة", "callback_data": LANG_MENU_CALLBACK }
        ]]
    })
}

/// نصّ الإحصاءات لصاحبها — **من ملفه وحده**: لا عدّ مهامّ ولا طابور ولا
/// معلَّقات (تلك في `/status`)، وهذا سجلٌّ تراكمي يُقرأ من القرص.
pub(super) fn stats_reply(data: &Path, id: i64) -> String {
    crate::tg_stats::text_for(id, crate::tg_stats::load(data, id).as_ref())
}

/// يُرسل الإحصاءات **رسالةً واحدة** مربوطةً بالزرّ نفسه، وردّاً على رسالة
/// الطالب (`reply_to`) فلا تظهر في ذيل المحادثة بلا سياق.
pub(super) fn send_stats(cfg: &TgConfig, chat_id: i64, user_id: i64, reply_to: i64) -> bool {
    let text = stats_reply(&crate::paths::data_dir(), user_id);
    send_message(cfg, chat_id, &text, Some(stats_keyboard()), Some(reply_to)).is_ok()
}

/// يدوّن تسليماً ناجحاً في سجلّ صاحبه (م٥) — **بأفضل جهد مع إعلان الفشل**:
/// تعذّرُ الكتابة لا يُسقط مهمّةً نجحت، ولا يُسكَت عنه (يُسجَّل تحذير)، ولا
/// يُخترع رقم.
pub(super) fn note_stats_delivery(user_id: i64, user: &str, bytes: u64) {
    if let Err(e) = crate::tg_stats::note_delivery(&crate::paths::data_dir(), user_id, user, bytes)
    {
        tracing::warn!(target: "telegram", "تعذّر تدوين إحصاءات {user_id}: {e}");
    }
}

/// يسجّل قوائم الأوامر في تلغرام — **بنطاقٍ لكل محادثة** (م٤/٣): «ما يظهر يعمل».
///
/// ١) **النطاق الافتراضي: صفر أوامر** — تُحذف صراحةً بـ`deleteMyCommands`، فلا
///    تبقى قائمة بناءٍ سابق تظهر في المجموعات حيث `/kill` و`/status` مرفوضان.
/// ٢) **نطاق محادثة المالك** (`BotCommandScopeChat`): القائمة الكاملة، وفيها
///    وحدها `/kill` و`/status`. والنطاق «محادثة بعينها» **ولا يقبل القنوات**،
///    فالمعرّف موجب (محادثة المالك الخاصة) وإلا لم يُرسَل أصلاً.
///
/// **وبأفضل جهد**: فشلُ التسجيل لا يُسقط البوت (يُسجَّل تحذير). ومسار الإقلاع
/// هذا هو نفسه الذي تستعمله «اضبط الأوامر» في الواجهة ([`apply_bot_commands`]):
/// **فعلٌ واحد بنتيجتين مُعلَنتين** — تحذيرٌ في السجل هنا، وخطأٌ مُسمّى هناك.
pub(super) fn register_commands(cfg: &TgConfig) -> bool {
    match apply_bot_commands(cfg) {
        Ok(n) => {
            tracing::info!(
                target: "telegram",
                "سُجّلت أوامر المالك في محادثته وحدها: {n} أمراً"
            );
            true
        }
        Err(e) => {
            tracing::warn!(target: "telegram", "تعذّر ضبط الأوامر: {e}");
            false
        }
    }
}

/// **م٥/٤ — «اضبط الأوامر»**: نفس ما بناه م٤ حرفاً بحرف (لا نسخة ثانية منه):
/// `deleteMyCommands` للنطاق الافتراضي ⇒ **صفر أوامر عامة**، و`setMyCommands`
/// بنطاق محادثة المالك ⇒ **ما يظهر يعمل**.
///
/// والفرق عن [`register_commands`] فرقُ **إعلانٍ لا فعل**: هذه تُعيد عددَ ما
/// سُجّل أو **خطأً مُسمّى بالسبب**، فيُعرَض في الواجهة «نجح/فشل» بصدق بدل
/// نجاحٍ مُفترَض. ولذلك تُنفَّذ المحاولتان **معاً** ثم يُبلَّغ أول فشل: تعليقُ
/// الثانية على نجاح الأولى كان يجعل فشلَ الإفراغ يمنع تسجيل قائمة المالك وهي
/// نافعةٌ في نفسها.
pub fn apply_bot_commands(cfg: &TgConfig) -> Result<usize, BotSetupError> {
    let cleared = call(
        cfg,
        "deleteMyCommands",
        &json!({ "scope": { "type": "default" } }),
        Duration::from_secs(20),
    )
    .map_err(|e| BotSetupError::Commands(format!("deleteMyCommands: {e}")));

    // **وحدود الـAPI تُفحص قبل الإرسال**: قائمةٌ مخالفة يرفضها تلغرام **كاملةً**
    // فيصير الفشل صامتاً ويظنّ المستخدم أن الأوامر سُجّلت. فالفحص هنا صريح،
    // والأرقام هي أرقام التوثيق المعلَنة في رأس الملف لا أرقاماً مخترعة.
    let too_long = COMMANDS.len() > MAX_BOT_COMMANDS;
    let bad = COMMANDS.iter().find(|(n, d)| {
        n.is_empty()
            || n.len() > MAX_COMMAND_NAME
            || d.is_empty()
            || d.len() > MAX_COMMAND_DESC
            || !n
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    });
    if too_long || bad.is_some() {
        return Err(BotSetupError::Limits(format!(
            "قائمة الأوامر مخالفة لحدود Bot API ({} أمراً · المخالف {bad:?}) — لم تُسجَّل",
            COMMANDS.len()
        )));
    }

    // النطاق «محادثة بعينها»: بلا معرّف مالك **موجب** لا نطاق — والإفراغ وحده
    // هو الصواب، ولا يُدَّعى تسجيلٌ لم يقع. **ويُعلَن ذلك خطأً لا نجاحاً**:
    // «نجح، صفر أوامر» في الواجهة يوهم بأن شيئاً سُجّل، والصحيح أنّ لا نطاق
    // محادثة أصلاً — فيُقال السبب (وهو نفس ما كان يُسجَّل تحذيراً في مسار الإقلاع).
    let Some(owner) = cfg.owner_id.filter(|id| *id > 0) else {
        cleared?;
        return Err(BotSetupError::NotConfigured(
            "لا معرّف مالك — لا نطاق محادثة تُسجَّل فيه الأوامر (اقترن أولاً)".to_string(),
        ));
    };
    let cmds: Vec<Value> = COMMANDS
        .iter()
        .map(|(c, d)| json!({ "command": c, "description": d }))
        .collect();
    let body = json!({
        "commands": cmds,
        "scope": { "type": "chat", "chat_id": owner },
    });
    let listed = call(cfg, "setMyCommands", &body, Duration::from_secs(20))
        .map_err(|e| BotSetupError::Commands(format!("setMyCommands: {e}")));

    // الاثنتان جُرِّبتا؛ والفشل يُعلَن (الأولوية للإفراغ: هو الذي يمنع ظهور
    // أمرٍ عامّ سيُرفض في المجموعة).
    cleared?;
    listed?;
    Ok(COMMANDS.len())
}

// ── م٥: هوية البوت — الاسم والصورة، وقابلة للعكس ────────────────────────────

/// خطأ **مُسمّى** لإعداد البوت: كلُّ فرعٍ يقول **أيُّ نداءٍ** فشل وبأي نصّ —
/// فلا `bool` غامض يُخفي فشلاً، ولا `let _ =` يجعل الرفض نجاحاً.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotSetupError {
    /// `getMyName` — بلا قراءة الاسم الحالي لا يُخزَّن سابقٌ، وبلا سابقٍ يكون
    /// العكس كذباً؛ فالفشل هنا **يوقف** التطبيق ولا يُكمَل على أمل.
    Read(String),
    /// `setMyName`.
    Name(String),
    /// `setMyProfilePhoto` / `removeMyProfilePhoto` (ومنه رفض الصيغة).
    Photo(String),
    /// `setMyCommands` / `deleteMyCommands`.
    Commands(String),
    /// قيمة مخالفة لحدود الـAPI: **لم تُرسَل أصلاً** (وتلغرام كان سيرفضها).
    Limits(String),
    /// حالة العكس على القرص — بلا تخزينِ الاسم السابق لا عكس صادق.
    State(String),
    /// لا بوت مُهيَّأ (لا توكن): لا نداء أصلاً ولا ادّعاء نجاح.
    NotConfigured(String),
}

impl std::fmt::Display for BotSetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(e) => write!(f, "تعذّرت قراءة اسم البوت (getMyName): {e}"),
            Self::Name(e) => write!(f, "تعذّر تعيين اسم البوت (setMyName): {e}"),
            Self::Photo(e) => write!(f, "تعذّر ضبط صورة البوت: {e}"),
            Self::Commands(e) => write!(f, "تعذّر ضبط الأوامر: {e}"),
            Self::Limits(e) => write!(f, "قيمة مخالفة لحدود Bot API: {e}"),
            Self::State(e) => write!(f, "حالة الهوية: {e}"),
            Self::NotConfigured(e) => write!(f, "لا بوت مُهيَّأ: {e}"),
        }
    }
}

impl std::error::Error for BotSetupError {}

/// حالة الهوية على القرص: **الاسم السابق يُخزَّن صراحةً** لأن `setMyName("")`
/// يزيل الاسم المخصّص لتلك اللغة ولا يُرجع الافتراضي — فبلا تخزينٍ صريح يصير
/// «العكس» محواً للاسم لا إعادةً له.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct BotIdentityState {
    /// هل الهوية مطبَّقة الآن؟ (يُرفع **بعد** نجاح نداءَي التطبيق لا قبله.)
    pub(super) applied: bool,
    /// الاسم الذي كان على البوت قبلنا. وفراغُه معناه «لم يكن له اسم مخصّص»،
    /// وإعادتُه فراغاً هي الصدق نفسه لا نقصٌ في العكس.
    pub(super) previous_name: String,
    /// **هل صورةُ HaramLite مرفوعة الآن؟** (جولة التفنيد، عطل ٦.)
    ///
    /// `applied` لا يكفي: فشلُ `setMyName` **بعد** نجاح الرفع يترك صورةً بلا
    /// اسم، ولو كان الحقل الوحيد `applied=false` لصار العكسُ لا يعرف أن عليه
    /// إزالة صورة. فالحقلان يفترقان، والعكس يعمل إن كان أحدهما صحيحاً.
    ///
    /// **وحدّ الـAPI**: لا تُقرأ صورة البوت الحالية (لا دالّة لها) ⇒ «العكس»
    /// **يُزيل** الصورة ولا يُعيد ما كان عليها قبلنا.
    #[serde(default)]
    pub(super) photo_applied: bool,
    /// آخر اسمٍ **قاله الخادم** (`getMyName`) أو تأكّد بنداء `setMyName` ناجح.
    /// وهو أساس «مطابق الآن» — لا رايتنا المحلّية وحدها (عطل ٣).
    #[serde(default)]
    pub(super) server_name: String,
    /// متى قُوبل الاسم مع الخادم (ميلي ثانية منذ الحقبة) — به يُقاس عُمر
    /// التحقّق، ويُعرَض «قبل كم ثانية» بدل ادّعاء معرفةٍ حالية.
    #[serde(default)]
    pub(super) checked_ms: u128,
    /// معرّف البوت (الجزء الرقمي من التوكن) الذي طُبّقت عليه هذه الهوية.
    /// تغيّر البوت (مثل إنشاء بوت مُدار جديد) يُعيد تطبيق الاسم والصورة تلقائياً.
    #[serde(default)]
    pub(super) bot_id: String,
}

pub(super) fn bot_id_of_token(token: &str) -> String {
    token
        .trim()
        .split_once(':')
        .map(|(id, _)| id.trim().to_string())
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_default()
}

/// كم يبقى التحقّق من الخادم صالحاً قبل إعادة قراءته في الخلف — **اختيارنا**
/// المعلَن: نداء `getMyName` واحد في الدقيقة كحدّ أقصى، ولا حجب لأي مسار.
pub(super) const IDENTITY_VERIFY_TTL: Duration = Duration::from_secs(60);

/// ملف حالة الهوية — بجانب `telegram-access.json` في جذر مجلد البيانات (نفس
/// نمط جيرانه من ملفات حالة تيليجرام).
pub(super) fn identity_path(data: &Path) -> PathBuf {
    data.join("telegram-identity.json")
}

/// `None` يعني **لا ملف**: لم نمسّ هوية هذا البوت قطّ، فلا عكسَ بلا سابق.
pub(super) fn load_identity_state(data: &Path) -> Option<BotIdentityState> {
    let raw = std::fs::read_to_string(identity_path(data)).ok()?;
    serde_json::from_str::<BotIdentityState>(&raw).ok()
}

pub(super) fn save_identity_state(data: &Path, st: &BotIdentityState) -> Result<(), BotSetupError> {
    let path = identity_path(data);
    let body = serde_json::to_string(st).map_err(|e| BotSetupError::State(e.to_string()))?;
    crate::atomic::write_atomic_str(&path, &body, "json")
        .map_err(|e| BotSetupError::State(format!("{}: {e}", path.display())))
}

/// قفل التطبيق/العكس: نداءان متوازيان كانا يرفعان الصورة مرّتين ويتباريان على
/// الاسم السابق. والقفل يجعل «مُطبَّقٌ بالفعل» حكماً يُقرأ **بعد** انتهاء الآخر.
pub(super) fn identity_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// نتيجة تطبيق/عكس الهوية — أرقامٌ تقول ما جرى فعلاً.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotIdentityOutcome {
    /// هل الهوية مطبَّقة الآن؟
    pub applied: bool,
    /// الاسم الذي صار على البوت الآن.
    pub name: String,
    /// الاسم الذي كان قبله (وهو ما يُعاد عند العكس).
    pub previous_name: String,
    /// بايتات الصورة المرفوعة (صفر في العكس).
    pub photo_bytes: usize,
}

/// أبعاد JPEG **من الملف نفسه**: أول وسم `SOF`. قراءةُ مقاطع مباشرة بلا
/// اعتمادية، والغرض أن يكون الحارس على الصورة حكماً على بايتاتها لا على امتداد
/// اسمِها.
pub(super) fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize; // بعد SOI (FF D8)
    while i + 3 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1; // حشو: FF متكرّرة قبل الوسم
            continue;
        }
        if marker == 0xD8 || (0xD0..=0xD9).contains(&marker) {
            i += 2; // وسوم بلا طول
            continue;
        }
        let len = ((b[i + 2] as usize) << 8) | b[i + 3] as usize;
        if len < 2 {
            return None;
        }
        // SOF0..SOF3 · SOF5..SOF7 · SOF9..SOF11 · SOF13..SOF15 (بلا DHT/DAC…)
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
            && i + 9 < b.len()
        {
            let h = ((b[i + 5] as u32) << 8) | b[i + 6] as u32;
            let w = ((b[i + 7] as u32) << 8) | b[i + 8] as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// **حارس الصورة قبل الرفع**: ملف JPEG صالح (ترويسة `FFD8FF` ونهاية `FFD9`)
/// وأبعادٌ معقولة. وهذا حكمٌ على **البايتات التي ستُرسَل** لا على نيّةٍ في
/// تعليق — فصورةٌ مرفوضة تُعلَن قبل أن تُرسَل، وإن رفضها الـAPI فالخطأ مُسمّى.
///
/// **ولا يُدَّعى حدُّ تلغرام**: الحدّان هنا (‎16..4096‎) حدّانا لمنع ملفٍ عبثي،
/// لا نقلُ حدٍّ من توثيقٍ لا يذكره.
pub(super) fn photo_problem(jpg: &[u8]) -> Result<(u32, u32), String> {
    if jpg.len() < 4 || jpg[..3] != [0xFF, 0xD8, 0xFF] {
        return Err(format!(
            "ليس JPEG صالحاً: ترويسة FFD8FF مفقودة ({} بايت)",
            jpg.len()
        ));
    }
    if jpg[jpg.len() - 2..] != [0xFF, 0xD9] {
        return Err("ملف JPEG بلا نهاية FFD9 (ملف مقطوع)".to_string());
    }
    let (w, h) = jpeg_size(jpg).ok_or_else(|| "تعذّرت قراءة أبعاد JPEG (لا وسم SOF)".to_string())?;
    if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) {
        return Err(format!("أبعاد الصورة خارج المعقول: {w}×{h}"));
    }
    Ok((w, h))
}

/// الاسم الحالي للبوت (`getMyName`).
pub(super) fn bot_current_name(cfg: &TgConfig) -> Result<String, BotSetupError> {
    let v = call(cfg, "getMyName", &json!({}), Duration::from_secs(20))
        .map_err(|e| BotSetupError::Read(format!("getMyName: {e}")))?;
    Ok(v.get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

/// `setMyName` — والفراغ مقبول **بمعناه الموثَّق**: إزالة الاسم المخصّص.
pub(super) fn set_bot_name(cfg: &TgConfig, name: &str) -> Result<(), BotSetupError> {
    let len = name.chars().count();
    if len > MAX_BOT_NAME {
        return Err(BotSetupError::Limits(format!(
            "اسم البوت {len} حرفاً وحدّ setMyName {MAX_BOT_NAME}"
        )));
    }
    call(
        cfg,
        "setMyName",
        &json!({ "name": name }),
        Duration::from_secs(20),
    )
    .map_err(|e| BotSetupError::Name(format!("setMyName: {e}")))?;
    Ok(())
}

/// يرفع صورة البوت: **`multipart/form-data` إلزاماً** («can only be uploaded as
/// a new file» — لا `file_id` ولا رابط)، وحقل `photo` **نصٌّ** فيه
/// `{"type":"static","photo":"attach://<اسم المرفق>"}`، والصورة في جزءٍ باسم ذلك
/// المرفق نفسه.
pub(super) fn upload_bot_photo(cfg: &TgConfig) -> Result<usize, BotSetupError> {
    let (w, h) = photo_problem(BOT_PHOTO_JPG).map_err(BotSetupError::Photo)?;
    let fields = [(
        "photo",
        format!(r#"{{"type":"static","photo":"attach://{BOT_PHOTO_ATTACH}"}}"#),
    )];
    let body = MultipartBody::build(&fields, BOT_PHOTO_ATTACH, BOT_PHOTO_NAME, "image/jpeg");
    let url = format!("{}/setMyProfilePhoto", cfg.api());
    let len = BOT_PHOTO_JPG.len() as u64;
    post_multipart(
        &url,
        &body,
        Cursor::new(BOT_PHOTO_JPG),
        len,
        Duration::from_secs(120),
        &cfg.token,
    )
    .map_err(|e| BotSetupError::Photo(format!("setMyProfilePhoto: {e}")))?;
    tracing::info!(target: "telegram", "صورة البوت رُفعت ({w}×{h} · {len} بايت)");
    Ok(BOT_PHOTO_JPG.len())
}

/// `removeMyProfilePhoto` (متاح منذ Bot API 9.4) — عكسُ رفع الصورة.
pub(super) fn remove_bot_photo(cfg: &TgConfig) -> Result<(), BotSetupError> {
    call(
        cfg,
        "removeMyProfilePhoto",
        &json!({}),
        Duration::from_secs(60),
    )
    .map_err(|e| BotSetupError::Photo(format!("removeMyProfilePhoto: {e}")))?;
    Ok(())
}

/// **يُطبِّق هوية HaramLite**: الاسم والصورة — وأي فشلٍ خطأٌ مُسمّى.
///
/// والترتيب مقصود:
/// ① يُقرأ الاسم الحالي (وفشلُه يوقف كل شيء: بلا سابقٍ لا عكس صادق)،
/// ② ويُخزَّن السابق على القرص **قبل** أي تبديل،
/// ③ ثم **الصورة** — وهي الخطوة التي تُرفض (صيغة) فلا يبقى نصفُ تطبيق،
/// ④ ثم الاسم،
/// ⑤ وتُرفع راية «مُطبَّق» **بعد** نجاح النداءين لا قبلهما.
pub fn apply_bot_identity(
    cfg: &TgConfig,
    data: &Path,
) -> Result<BotIdentityOutcome, BotSetupError> {
    let _g = identity_lock();
    let cur_bot_id = bot_id_of_token(&cfg.token);
    let current = bot_current_name(cfg)?;
    let stored = load_identity_state(data);
    // إعادةُ تطبيقٍ على هوية مطبَّقة لنفس البوت: لا يُستبدل السابق بالتسمية نفسها.
    let previous = match &stored {
        Some(st)
            if current.trim() == BOT_DISPLAY_NAME
                && (cur_bot_id.is_empty() || st.bot_id == cur_bot_id) =>
        {
            st.previous_name.clone()
        }
        _ => current,
    };
    if previous.chars().count() > MAX_BOT_NAME {
        return Err(BotSetupError::Limits(format!(
            "الاسم السابق {} حرفاً فوق حدّ setMyName {MAX_BOT_NAME}",
            previous.chars().count()
        )));
    }
    save_identity_state(
        data,
        &BotIdentityState {
            applied: false,
            previous_name: previous.clone(),
            photo_applied: false,
            server_name: previous.clone(),
            checked_ms: epoch_ms(),
            bot_id: cur_bot_id.clone(),
        },
    )?;
    let photo_bytes = upload_bot_photo(cfg)?;
    // **الصورة صارت مرفوعة فعلاً** — يُدوَّن فوراً (عطل ٦): فشلُ الاسم بعدها كان
    // يترك صورةً بلا اسم بلا أثرٍ في الحالة، فيصير العكس أعمى عنها.
    save_identity_state(
        data,
        &BotIdentityState {
            applied: false,
            previous_name: previous.clone(),
            photo_applied: true,
            server_name: previous.clone(),
            checked_ms: epoch_ms(),
            bot_id: cur_bot_id.clone(),
        },
    )?;
    if let Err(e) = set_bot_name(cfg, BOT_DISPLAY_NAME) {
        // **لا نجاح نصفيّ صامت**: النصّ يقول ما نجح وما فشل، والحالة تحمل
        // `photo_applied:true` فيعمل العكس (يُزيل الصورة ويُعيد الاسم).
        return Err(match e {
            BotSetupError::Name(m) => BotSetupError::Name(format!(
                "{m} — ⚠ الصورة رُفعت فعلاً والاسم لم يُضبط؛ \
                 ألغِ المربّع لإزالة الصورة وإعادة الاسم «{previous}»"
            )),
            other => other,
        });
    }
    save_identity_state(
        data,
        &BotIdentityState {
            applied: true,
            previous_name: previous.clone(),
            photo_applied: true,
            server_name: BOT_DISPLAY_NAME.to_string(),
            checked_ms: epoch_ms(),
            bot_id: cur_bot_id,
        },
    )?;
    Ok(BotIdentityOutcome {
        applied: true,
        name: BOT_DISPLAY_NAME.to_string(),
        previous_name: previous,
        photo_bytes,
    })
}

/// **يعكس الهوية**: يُزيل الصورة ويُعيد **الاسم المخزَّن** نصّاً — ولو كان
/// فارغاً، لأن الفراغ هو ما كان (إزالة الاسم المخصّص لا إرجاع الافتراضي).
///
/// وبلا حالةٍ مخزَّنة **لا يُعكَس شيء**: `revert` بلا سابقٍ كان سيمحو اسم البوت
/// الحقيقي — والامتناع هنا أصدق من فعلٍ لا يُعرَف مرجعه.
///
/// **وحدّ الـAPI يُعلَن**: لا دالّة تقرأ صورة البوت الحالية ⇒ العكس **يُزيل**
/// الصورة ولا يُعيد ما كانت عليه قبلنا؛ وما يُعاد نصّاً هو **الاسم** وحده.
pub fn revert_bot_identity(
    cfg: &TgConfig,
    data: &Path,
) -> Result<BotIdentityOutcome, BotSetupError> {
    let _g = identity_lock();
    let Some(st) = load_identity_state(data) else {
        return Err(BotSetupError::State(
            "لا هوية مطبَّقة مخزَّنة — لا اسم سابق يُعاد".to_string(),
        ));
    };
    let cur_bot_id = bot_id_of_token(&cfg.token);
    let previous = st.previous_name.clone();
    remove_bot_photo(cfg)?;
    // الصورة أُزيلت فعلاً (عطل ٦ بالاتجاه المعاكس): يُدوَّن قبل محاولة الاسم.
    save_identity_state(
        data,
        &BotIdentityState {
            applied: false,
            previous_name: previous.clone(),
            photo_applied: false,
            server_name: BOT_DISPLAY_NAME.to_string(),
            checked_ms: epoch_ms(),
            bot_id: cur_bot_id.clone(),
        },
    )?;
    if let Err(e) = set_bot_name(cfg, &previous) {
        return Err(match e {
            BotSetupError::Name(m) => BotSetupError::Name(format!(
                "{m} — ⚠ الصورة أُزيلت فعلاً والاسم لم يُعَد إلى «{previous}»"
            )),
            other => other,
        });
    }
    save_identity_state(
        data,
        &BotIdentityState {
            applied: false,
            previous_name: previous.clone(),
            photo_applied: false,
            server_name: previous.clone(),
            checked_ms: epoch_ms(),
            bot_id: cur_bot_id,
        },
    )?;
    Ok(BotIdentityOutcome {
        applied: false,
        name: previous.clone(),
        previous_name: previous,
        photo_bytes: 0,
    })
}

/// **يُقابل حالتنا بالخادم** (`getMyName`) ويُدوِّن ما قاله — عطل ٣: الراية
/// المحلّية تقول «طبّقنا»، ولا تقول «مطابق الآن»؛ ومن أعاد الاسم من BotFather
/// لا يُكتشَف برايةٍ وحدها.
///
/// ويُعيد الاسم كما رآه الخادم، أو خطأ `Read` إن تعذّر النداء (ولا يُخمَّن).
pub fn verify_identity_name(cfg: &TgConfig, data: &Path) -> Result<String, BotSetupError> {
    let _g = identity_lock();
    let name = bot_current_name(cfg)?;
    let mut st = load_identity_state(data).unwrap_or_default();
    let cur_bot_id = bot_id_of_token(&cfg.token);
    if !cur_bot_id.is_empty() && st.bot_id != cur_bot_id {
        st.applied = false;
        st.photo_applied = false;
        st.bot_id = cur_bot_id;
    }
    st.server_name = name.clone();
    st.checked_ms = epoch_ms();
    save_identity_state(data, &st)?;
    Ok(name)
}

/// **هل يحين وقت مقابلةٍ جديدة؟** — نقيّة على الزمن (تُقاس بلا شبكة).
pub(super) fn verify_due(last_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_ms) >= IDENTITY_VERIFY_TTL.as_millis() as u64
}

/// **يحجز محاولة مقابلة**: يكتب وقت المحاولة، ويعيد `true` إن حجزها.
///
/// **والترتيب هنا موضع عطل حقيقي كشفه القياس لا النظر**: نسخةٌ كتبت الختم ثم
/// فحصت المدة كانت **تُصفِّر المؤقّت مع كل نداء** — وواجهةٌ تستطلع الحالة كل
/// ٥ ثوانٍ تُبقي الفرق ٥ ثوانٍ أبداً، فلا تقع مقابلةٌ أبداً. فالفحص **قبل**
/// الكتابة، ولا يُكتب الختم إلا حين تُحجز المحاولة فعلاً.
pub(super) fn claim_verify_slot(last: &AtomicU64, now_ms: u64) -> bool {
    if !verify_due(last.load(Ordering::SeqCst), now_ms) {
        return false;
    }
    last.store(now_ms, Ordering::SeqCst);
    true
}

/// **هل حالة القرص كافية؟** تُقرأ الحالة، فإن كان آخر تحقّق أقدم من
/// [`IDENTITY_VERIFY_TTL`] أُطلق **خيطٌ واحد** يُقابلها بالخادم ولا يُحجَب أي
/// مسار. ولا يُنتظر الخيط: القارئ يرى الحالة الحالية، والمقابلة تصل بعدها
/// بالنتيجة (وفيها `server_name` و`checked_ms`).
pub(super) fn spawn_identity_verify_if_stale(cfg: &TgConfig, data: &Path) {
    static LAST_ATTEMPT: AtomicU64 = AtomicU64::new(0);
    if !claim_verify_slot(&LAST_ATTEMPT, epoch_ms() as u64) {
        return;
    }
    let cfg = cfg.clone();
    let data = data.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("tg-identity-verify".into())
        .spawn(move || {
            if let Err(e) = verify_identity_name(&cfg, &data) {
                tracing::debug!(target: "telegram", "تعذّرت مقابلة اسم البوت بالخادم: {e}");
            }
        });
}

/// يُزامن الهوية مع المطلوب **مرة واحدة عند اللزوم**: لا نداء إن كان الواقع
/// مطابقاً للمطلوب، فلا رفعُ صورةٍ في كل حفظِ إعدادات ولا في كل إقلاع.
/// `None` = لا شيء يستحق نداءً.
///
/// **وهذا المسار (الإقلاع/دفع الإعدادات) لا يسأل الخادم**: نداء `getMyName` في
/// كل حفظِ إعدادات كلفةٌ بلا مقابل — والمقابلة بالخادم تقع في مسار الضغطة
/// ([`set_identity_now`]) وفي التحقّق الدوري.
pub fn sync_bot_identity(
    cfg: &TgConfig,
    data: &Path,
    wanted: bool,
) -> Option<Result<BotIdentityOutcome, BotSetupError>> {
    let st = load_identity_state(data).unwrap_or_default();
    if !identity_needs_call_for(&st, wanted, &bot_id_of_token(&cfg.token)) {
        return None;
    }
    Some(if wanted {
        apply_bot_identity(cfg, data)
    } else {
        revert_bot_identity(cfg, data)
    })
}

/// **هل يلزم نداء لبوت بعينه؟** حكمٌ بلا شبكة: معرّف البوت، وراية القرص و`photo_applied`،
/// **وما قاله الخادم في آخر مقابلة**.
pub(super) fn identity_needs_call_for(
    st: &BotIdentityState,
    wanted: bool,
    current_bot_id: &str,
) -> bool {
    let different_bot = !current_bot_id.is_empty() && st.bot_id != current_bot_id;
    if wanted {
        different_bot
            || !st.applied
            || !st.photo_applied
            || (st.checked_ms > 0 && st.server_name.trim() != BOT_DISPLAY_NAME)
    } else {
        !different_bot && (st.applied || st.photo_applied)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn identity_needs_call(st: &BotIdentityState, wanted: bool) -> bool {
    identity_needs_call_for(st, wanted, &st.bot_id)
}

/// **قرار الضغطة، مقابَلاً بالخادم** (عطل ٣): يُقرأ الاسم الحقيقي من `getMyName`
/// أولاً، ثم يُقرَّر:
///
/// * مطلوب التطبيق والاسم على الخادم **هو** اسمنا ⇒ لا شيء (لا رفعَ صورة ثانياً)؛
/// * مطلوب التطبيق والاسم غيره (أعاده المالك من BotFather مثلاً) ⇒ **يُعاد
///   التطبيق** ولو كانت رايتنا تقول «مطبَّق»؛
/// * مطلوب العكس ولنا أثر (اسمٌ أو صورة) ⇒ عكس.
pub fn set_identity_now(enabled: bool) -> Result<Value, BotSetupError> {
    let cfg =
        configured_cfg().ok_or_else(|| BotSetupError::NotConfigured("لا توكن للبوت".into()))?;
    let data = crate::paths::data_dir();
    match decide_identity_action(&cfg, &data, enabled) {
        IdentityAction::None => {
            let st = load_identity_state(&data).unwrap_or_default();
            if let Ok(mut s) = status().lock() {
                s.identity_error.clear();
            }
            Ok(identity_payload(&st, false, ""))
        }
        IdentityAction::Apply => finish_identity(apply_bot_identity(&cfg, &data), &data),
        IdentityAction::Revert => finish_identity(revert_bot_identity(&cfg, &data), &data),
    }
}

/// ما يجب فعله عند ضغطة المربّع — حكمٌ **مقيس بالخادم** لا بالراية وحدها.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum IdentityAction {
    None,
    Apply,
    Revert,
}

/// **القرار** — دالّة نقيّة تُغذّى بما قاله الخادم (فتُقاس بلا شبكة):
/// `server_name` هو ما ردّ به `getMyName`، و`state` ما عندنا على القرص.
pub(super) fn identity_action(
    server_name: &str,
    state: &BotIdentityState,
    wanted: bool,
) -> IdentityAction {
    let ours_now = server_name.trim() == BOT_DISPLAY_NAME;
    if wanted {
        // مطبَّقٌ فعلاً: رايتنا مرفوعة، والصورة مرفوعة، **والخادم يقول اسمنا**.
        if state.applied && state.photo_applied && ours_now {
            IdentityAction::None
        } else {
            IdentityAction::Apply
        }
    } else if state.applied || state.photo_applied || ours_now {
        // `ours_now` وحدها سببٌ للعكس: اسمُنا على الخادم أثرٌ لنا ولو ضاعت
        // رايتنا (ملف حالة حُذف) — وإلا بقي الاسم غريباً عن صاحبه.
        IdentityAction::Revert
    } else {
        IdentityAction::None
    }
}

/// يقرأ الخادم ثم يحكم — و**الفشل في القراءة يُعلَن** ولا يُخمَّن: بلا معرفة
/// اسم الخادم لا يُقال «لا شيء يستحق نداءً».
pub(super) fn decide_identity_action(cfg: &TgConfig, data: &Path, wanted: bool) -> IdentityAction {
    let state = load_identity_state(data).unwrap_or_default();
    let cur_bot_id = bot_id_of_token(&cfg.token);
    let different_bot = !cur_bot_id.is_empty() && state.bot_id != cur_bot_id;
    match bot_current_name(cfg) {
        Ok(name) => {
            let mut st = state.clone();
            if different_bot {
                st.applied = false;
                st.photo_applied = false;
                st.bot_id = cur_bot_id;
            }
            st.server_name = name.clone();
            st.checked_ms = epoch_ms();
            let _ = save_identity_state(data, &st);
            let effective = if different_bot { &st } else { &state };
            identity_action(&name, effective, wanted)
        }
        Err(e) => {
            if let Ok(mut s) = status().lock() {
                s.identity_error = e.to_string();
            }
            tracing::warn!(target: "telegram", "تعذّرت قراءة اسم البوت قبل القرار: {e}");
            // بلا قراءةٍ لا ادّعاء: يُحكَم بالراية المحلّية وحدها (أضيق مسار)
            // — وهذا أصدق من ردّ نجاحٍ بلا فعل.
            if wanted {
                if !different_bot && state.applied && state.photo_applied {
                    IdentityAction::None
                } else {
                    IdentityAction::Apply
                }
            } else if !different_bot && (state.applied || state.photo_applied) {
                IdentityAction::Revert
            } else {
                IdentityAction::None
            }
        }
    }
}

/// يُنهي مسار الضغطة: نجاحٌ ⇒ **حمولةُ واقع** كاملة (ومعها بايتات الصورة
/// المرفوعة و`changed:true`)، وفشلٌ ⇒ نصّه محفوظاً ليعرضه `telegram_status`.
pub(super) fn finish_identity(
    outcome: Result<BotIdentityOutcome, BotSetupError>,
    data: &Path,
) -> Result<Value, BotSetupError> {
    match outcome {
        Ok(o) => {
            let st = load_identity_state(data).unwrap_or_default();
            if let Ok(mut s) = status().lock() {
                s.identity_error.clear();
            }
            let mut v = identity_payload(&st, true, "");
            v["photo_bytes"] = json!(o.photo_bytes);
            Ok(v)
        }
        Err(e) => {
            if let Ok(mut s) = status().lock() {
                s.identity_error = e.to_string();
            }
            Err(e)
        }
    }
}
