use super::*;

// ── i18n: لغات رسائل البوت ──────────────────────────────────────────────────

/// **لغة رسائل البوت** — نظير `settings.lang` في التطبيق (`"ar"` · `"en"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Lang {
    #[default]
    #[serde(rename = "ar")]
    Ar,
    #[serde(rename = "en")]
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Ar, Lang::En];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Ar => "ar",
            Lang::En => "en",
        }
    }

    /// **اسم اللغة بلغة القارئ نفسه** — يُعرَض في قائمة `/lang` فلا يحتاج ترجمة.
    pub(super) fn endonym(self) -> &'static str {
        match self {
            Lang::Ar => "العربية",
            Lang::En => "English",
        }
    }

    /// يقبل الرمز (`ar` · `en`) واسم اللغة (`العربية` · `english`).
    pub(super) fn from_code(code: &str) -> Option<Lang> {
        match code.trim().to_ascii_lowercase().as_str() {
            "ar" | "arab" | "arabic" | "العربية" => Some(Lang::Ar),
            "en" | "eng" | "english" | "الإنجليزية" => Some(Lang::En),
            _ => None,
        }
    }
}

/// **مدخل لغة محفوظ**: لغة محادثةٍ بعينها (نظير `AllowPair` في قائمة السماح).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct LangEntry {
    pub(super) chat_id: i64,
    pub(super) lang: Lang,
}

/// ملف اللغات كما يُكتب على القرص.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct LangFile {
    #[serde(default)]
    pub(super) v: u32,
    #[serde(default)]
    pub(super) entries: Vec<LangEntry>,
}

/// **لغات المحادثات** — ملفٌّ واحد بجانب `telegram-access.json`، ويُقرأ عند كل
/// طلب (في نقطة الاختناق). و`path: None` يعني «بلا حفظ» — وهو حال كل اختبار.
///
/// **والافتراضيّ يُحسم مرة واحدة** عند التحميل (`fallback`، من `settings.lang`)
/// لا عند كل رسالة: قراءته في كل طلب كانت تربط لغة البوت بحالةٍ عامّة تتغيّر
/// تحت الاختبارات (وقع فعلاً: فحصٌ يضبط `lang:"en"` في الإعدادات قلب نصوص فحوصٍ
/// أخرى إلى الإنجليزية في العمليّة نفسها).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct LangStore {
    pub(super) entries: HashMap<i64, Lang>,
    pub(super) path: Option<PathBuf>,
    /// لغة من لم يختر: لغة إعداد التطبيق لحظة التحميل، والعربية إن غابت.
    pub(super) fallback: Lang,
}

impl LangStore {
    /// ملفٌّ تالف أو غائب ⇒ **لا مدخلات** لا خطأ: الافتراضيّ (لغة التطبيق) يحكم.
    pub(super) fn from_path(path: PathBuf) -> Self {
        Self::from_path_with(path, default_lang())
    }

    /// **والافتراضيّ معاملاً**: يُقاس به «الافتراضيّ = لغة الإعداد» بلا لمس حالة
    /// التطبيق العامّة (وهي مُلوَّثة بين الاختبارات).
    pub(super) fn from_path_with(path: PathBuf, fallback: Lang) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<LangFile>(&raw).ok())
            .map(|f| f.entries.into_iter().map(|e| (e.chat_id, e.lang)).collect())
            .unwrap_or_default();
        Self {
            entries,
            path: Some(path),
            fallback,
        }
    }

    /// **لغة محادثة**: ما اختارها صاحبها، وإلا **لغة إعداد التطبيق**، وإلا العربية.
    pub(super) fn lang_for(&self, chat_id: i64) -> Lang {
        self.entries.get(&chat_id).copied().unwrap_or(self.fallback)
    }

    /// يعيد `true` إن تغيّرت اللغة فعلاً (فلا يُقال «بُدِّلت» لمن اختار لغته).
    pub(super) fn set(&mut self, chat_id: i64, lang: Lang) -> bool {
        if self.entries.get(&chat_id) == Some(&lang) {
            return false;
        }
        self.entries.insert(chat_id, lang);
        true
    }

    /// كتابة **ذرّية** (`atomic.rs`): الملف يُقرأ عند كل إرسال، فملفٌّ مقطوع يعني
    /// فقدان اختيار المستخدم.
    pub(super) fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let mut entries: Vec<LangEntry> = self
            .entries
            .iter()
            .map(|(chat_id, lang)| LangEntry {
                chat_id: *chat_id,
                lang: *lang,
            })
            .collect();
        entries.sort_by_key(|e| e.chat_id);
        let body = serde_json::to_string(&LangFile { v: 1, entries }).map_err(|e| e.to_string())?;
        crate::atomic::write_atomic_str(path, &body, "telegram-lang").map_err(|e| e.to_string())
    }
}

pub(super) fn lang_path(app_data: &Path) -> PathBuf {
    app_data.join("telegram-lang.json")
}

pub(super) fn lang_store() -> &'static Mutex<LangStore> {
    static L: OnceLock<Mutex<LangStore>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(LangStore::default()))
}

/// يصفّر المخزن — **بين الاختبارات**: المخزن **واحد للعملية**، فاختبارٌ يبدّل لغة
/// محادثةٍ يتركها لمن بعده فيُقاس نصٌّ بلغةٍ ليست لغته (وقع فعلاً: سبعة اختبارات
/// سقطت لأن اختبار `/lang` بدّل المحادثة ٧ إلى الإنجليزية).
#[cfg(test)]
pub(super) fn reset_lang_store() {
    *lang_store().lock().unwrap_or_else(|p| p.into_inner()) = LangStore::default();
}

/// يضبط المخزن من القرص عند الإقلاع (يُنادى من مسار الإقلاع، مثل قائمة السماح).
pub(super) fn load_lang_store(app_data: &Path) -> LangStore {
    let store = LangStore::from_path(lang_path(app_data));
    *lang_store().lock().unwrap_or_else(|p| p.into_inner()) = store.clone();
    store
}

/// **لغة إعداد التطبيق** — الافتراضيّ لمن لم يختر، والعربية إن غابت الإعدادات.
pub(super) fn default_lang() -> Lang {
    APP.get()
        .and_then(|a| {
            use tauri::Manager;
            a.try_state::<crate::AppState>().map(|st| {
                st.settings
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .lang
                    .clone()
            })
        })
        .and_then(|code| Lang::from_code(&code))
        .unwrap_or(Lang::Ar)
}

/// لغة الطلب من `chat_id` نفسه (أو نطاق `setMyCommands`) — فلا تُمرَّر لغةٌ
/// يدويّاً إلى ٧١ موضع نداء، ولا يبقى موضعٌ بنسخةٍ خاصّة.
/// لغة محادثةٍ بعينها — للنصوص **المركَّبة** التي تُبنى قبل الطلب (قائمة الأوامر
/// تُبنى من وصف كل أمر، فلا تصل إلى نقطة الاختناق كنصٍّ واحد يطابق الجدول).
pub(super) fn body_lang_of_chat(chat_id: i64) -> Lang {
    lang_store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .lang_for(chat_id)
}

pub(super) fn body_lang(body: &Value) -> Lang {
    let chat = body
        .get("chat_id")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .or_else(|| body.pointer("/scope/chat_id").and_then(Value::as_i64));
    match chat {
        Some(id) => body_lang_of_chat(id),
        None => default_lang(),
    }
}

/// **جدول الترجمة**: العربي هو المفتاح (نمط `gettext`) والإنجليزي هو المقابل.
///
/// **ولماذا مفتاحٌ نصّيّ بدل رمزٍ لكل نصّ**: نصوص البوت **١٥٣ نصّاً** موزّعة على
/// ٧١ موضع نداء، وتمرير رمزٍ إلى كلٍّ منها كان يمسّ كل سطر إرسال في الملف؛ ونقطة
/// الاختناق ([`localize_body`]) تضمن أن **لا نصّ يصل بلغة غير لغته** — وهي الضمانة
/// نفسها التي كان الرمز يقدّمها، بلا مساس بمواضع النداء. والثمن المُعلَن: المفتاح
/// نصٌّ عربي في موضعه، ويحرسه [`every_user_text_has_a_translation`].
///
/// والأماكن النائبة (`{}` · `{name}`) تُقابَل **بالموضع**: ما يُلتقط من العربي
/// يُسكَب في الإنجليزي بالترتيب نفسه.
///
/// **والمفاتيح مولَّدة من القيم المفكوكة** لا مكتوبة بيد: أخرجها ماسح النصوص
/// نفسه (`{:?}`) فأُدرجت كما هي — فلا يفترق المفتاح عن النصّ الواقع بحرف.
pub(super) const TEXTS: &[(&str, &str)] = &[
    (
        "\nأرسل رابط فيديو، أو ارفع ملف صوت/فيديو (حتى {} سحابيا\u{64b})، وسأزيل الموسيقى وأعيده إليك.",
        "\nSend a video link, or upload an audio/video file (up to {} on the cloud), and I will remove the music and send it back.",
    ),
    (
        "\n⏳ في قائمة الانتظار — دورك: {}\n(قبلك {} مهم\u{651}ة تعمل أو تنتظر)\n",
        "\n⏳ Queued — your turn: {}\n({} job(s) running or waiting ahead of you)\n",
    ),
    ("\n⚠\u{fe0f} آخر خطأ: {last_error}", "\n⚠\u{fe0f} Last error: {last_error}"),
    ("   • {file} — منذ {secs} ث{}\n", "   • {file} — {secs}s ago{}\n"),
    (" (ط\u{64f}لب إلغاؤها)", " (cancellation requested)"),
    (" عبر خادم محلي", " via a local server"),
    (" — أ\u{64f}ضيف إلى قائمة السماح", " — added to the allow-list"),
    (
        " — أ\u{64f}ضيف في الذاكرة وتعذ\u{651}ر حفظه",
        " — added in memory, but saving it failed",
    ),
    (" — كان مسموحا\u{64b} أصلا\u{64b}", " — was already allowed"),
    (
        "(لا أوامر عامة — الأوامر تظهر في محادثة المالك وحدها)\n",
        "(no public commands — they appear in the owner's chat only)\n",
    ),
    ("<التوكن محجوب>", "<token redacted>"),
    ("{head}\n\nاختر ما تريد:", "{head}\n\nChoose what you want:"),
    (
        "{head}\n\n✗ ولا يمكن إدخاله بالضغط: أطول من أن يحمله أدنى معد\u{651}ل صوتي ({} كيلوبت، والهدف {} م.ب).\nارفع الحد\u{651} بخادم Bot API محلي (زر\u{651} «كيف أرفع الحد\u{651}؟»)، أو أرسل مقطعا\u{64b} أقصر، أو خ\u{64f}ذ الملف من مجلد النتائج على الجهاز.",
        "{head}\n\n✗ And it cannot be squeezed in: longer than the lowest audio bitrate can carry ({} kbps, target {} MB).\nRaise the limit with a local Bot API server (the \"How do I raise the limit?\" button), send a shorter clip, or take the file from the results folder on this machine.",
    ),
    (
        "{hint}\n{wait}\nهل هذا أغنية أم مقطع عادي؟\n(الأغنية: فصل كامل + قص\u{651} الصمت — المقطع: إزالة الموسيقى فقط)",
        "{hint}\n{wait}\nIs this a song or an ordinary clip?\n(Song: full separation + silence trimming — Clip: music removal only)",
    ),
    (
        "{m} — ⚠ الصورة أ\u{64f}زيلت فعلا\u{64b} والاسم لم ي\u{64f}ع\u{64e}د إلى «{previous}»",
        "{m} — ⚠ the photo really was removed and the name was not restored to \"{previous}\"",
    ),
    (
        "{m} — ⚠ الصورة ر\u{64f}فعت فعلا\u{64b} والاسم لم ي\u{64f}ضبط؛ ألغ\u{650} المرب\u{651}ع لإزالة الصورة وإعادة الاسم «{previous}»",
        "{m} — ⚠ the photo really was uploaded and the name was not set; clear the checkbox to remove the photo and restore the name \"{previous}\"",
    ),
    ("أبعاد الصورة خارج المعقول: {w}×{h}", "Unreasonable image dimensions: {w}×{h}"),
    ("أستخرج الصوت وأضغطه…", "Extracting the audio and compressing it…"),
    ("أضغط ثم أرسل…", "Compressing, then sending…"),
    ("أغنية", "Song"),
    ("أ\u{64f}لغي استلام الملف", "File receive cancelled"),
    ("أ\u{64f}لغي الإرسال", "Upload cancelled"),
    ("إحصاءات {from_id}@{chat_id}", "stats for {from_id}@{chat_id}"),
    ("إحصاءاتك: عدد الملفات والحجم", "your stats: file count and size"),
    (
        "إعادة أزرار اختيار الوضع للملفات المنتظرة",
        "resend the mode buttons for waiting files",
    ),
    ("إلغاء مهم\u{651}ة هذه المحادثة", "cancel this chat's job"),
    ("اخترت: {label}", "You chose: {label}"),
    (
        "اذكرني مع الرابط — مثال: @{} https://…",
        "Mention me with the link — for example: @{} https://…",
    ),
    (
        "اذكرني مع الرابط: مثال @<البوت> https://…",
        "Mention me with the link: for example @<bot> https://…",
    ),
    (
        "اسم البوت {len} حرفا\u{64b} وحد\u{651} setMyName {MAX_BOT_NAME}",
        "the bot name is {len} characters and the setMyName limit is {MAX_BOT_NAME}",
    ),
    ("اقتران ناجح: {from_id}", "paired: {from_id}"),
    (
        "الاسم السابق {} حرفا\u{64b} فوق حد\u{651} setMyName {MAX_BOT_NAME}",
        "the previous name is {} characters, over the setMyName limit {MAX_BOT_NAME}",
    ),
    ("التطبيق غير مهيأ", "the app is not initialised"),
    (
        "الملف أكبر من حد تيليجرام السحابي ({}) — أرسله كرابط، أو فع\u{651}ل الخادم المحلي من الإعدادات",
        "The file is larger than Telegram's cloud limit ({}) — send it as a link, or enable the local server in Settings",
    ),
    ("انتهت صلاحية سؤال تجاوز للـ{}", "an oversize question expired for {}"),
    ("انتهت صلاحية هذا الطلب — أعد الإرسال", "This request expired — send it again"),
    // ج5: بطاقة الموافقة المنتهية عمراً — الجواب المسمّى للضغطة وتجميد البطاقة.
    ("⏱️ انتهت صلاحية طلب الموافقة — أعد الإرسال.", "⏱️ The approval request expired — send it again."),
    ("⏱️ انتهت صلاحية هذا الطلب (٢٤ ساعة) — أعد الإرسال.", "⏱️ This request expired (24 hours) — send it again."),
    (
        "انتهت مهلة انتظار معر\u{651}ف الرسالة من طابور الإرسال",
        "timed out waiting for a message id from the send queue",
    ),
    ("انقطع استلام الملف: {e}", "File receive was interrupted: {e}"),
    ("بلا ملف", "no file"),
    ("بوت تيليجرام متوقف", "Telegram bot stopped"),
    ("بوت تيليجرام يعمل{} ({})", "Telegram bot running{} ({})"),
    ("تجهيز الملف", "Preparing the file"),
    ("تنقية وتحسين", "Cleaning and enhancing"),
    ("ترميز الناتج", "Encoding the result"),
    ("تعذر الاتصال بتيليجرام: {e}", "Could not reach Telegram: {e}"),
    (
        "تعذر مزامنة تراكم تيليجرام (محاولة {attempts}): {e} — لن ي\u{64f}عال\u{64e}ج التراكم قبل نجاحها",
        "Could not sync the Telegram backlog (attempt {attempts}): {e} — the backlog will not be processed before it succeeds",
    ),
    ("تم", "Done"),
    ("تم الاقتران بالمعر\u{651}ف {from_id}", "paired with id {from_id}"),
    ("جار\u{64d} التنفيذ بالفعل", "Already running"),
    ("حالة التطبيق غير متاحة", "the app state is unavailable"),
    ("خطأ غير معروف من تيليجرام", "unknown error from Telegram"),
    ("ر\u{64f}فض الطلب", "The request was refused"),
    ("س\u{64f}مح لطلب {}@{}", "allowed request {}@{}"),
    ("طلب موافقة من {} في {} (رسالة {msg_id})", "approval request from {} in {} (message {msg_id})"),
    ("ط\u{64f}ب\u{650}\u{651}قت", "applied"),
    ("ع\u{64f}كست", "reverted"),
    ("غير معروف", "unknown"),
    ("غير مقترن: رسالة من {from_id}", "not paired: message from {from_id}"),
    ("فصل الصوت", "Separating the audio"),
    ("قائمة الأوامر", "command list"),
    ("قرار غير معروف", "unknown decision"),
    ("لا أعرف الأمر /{other}.\n\n{}", "I do not know the command /{other}.\n\n{}"),
    ("لا توكن للبوت", "no bot token"),
    ("لا مسار للملف في رد تيليجرام", "no file path in Telegram's reply"),
    (
        "لا ملفات تنتظر اختيار الوضع الآن.\nأرسل ملفا\u{64b} أو رابطا\u{64b} وسأسألك.",
        "No files are waiting for a mode now.\nSend a file or a link and I will ask you.",
    ),
    ("لا مهم\u{651}ة جارية", "No job is running"),
    (
        "لغة رسائل البوت (العربية أو الإنجليزية)",
        "the bot's message language (Arabic or English)",
    ),
    ("لم أجد رابطا\u{64b} في رسالتك.\n{}", "I found no link in your message.\n{}"),
    ("لم يعد هذا السؤال فع\u{651}الا\u{64b}", "This question is no longer active"),
    ("لم يعد هذا الطلب فع\u{651}الا\u{64b}", "This request is no longer active"),
    ("لم ي\u{64f}ختر بعد", "not chosen yet"),
    ("ما يعمل الآن ول\u{650}م\u{64e}ن", "what is running now, and for whom"),
    ("محاولة اقتران فاشلة من {from_id}", "failed pairing attempt from {from_id}"),
    ("معالجة", "Processing"),
    ("معلومة", "info"),
    ("مقترن", "paired"),
    ("مقطع عادي", "Ordinary clip"),
    ("ملف", "file"),
    ("هذا الزر\u{651} ليس لك", "This button is not yours"),
    (
        "هذا الزر\u{651} ليس لهذه المحادثة",
        "This button does not belong to this chat",
    ),
    ("هذا القرار للمالك وحده", "This decision is the owner's alone"),
    (
        "هذا سؤال قديم — استعمل أزرار آخر رسالة سؤال",
        "This is an old question — use the buttons on the latest question message",
    ),
    ("هوية البوت: {} (الاسم {})", "bot identity: {} (name {})"),
    ("وضع الاقتران", "pairing mode"),
    (
        "ℹ\u{fe0f} المقطع طويل ({}) — لا يمكن أن يحمل الفيديو داخل حد تيليجرام، سأرسل الصوت بجودة كاملة.",
        "ℹ\u{fe0f} The clip is long ({}) — the video cannot fit inside Telegram's limit, so I will send the audio at full quality.",
    ),
    ("ℹ\u{fe0f} كيف أرفع الحد\u{651}؟", "ℹ\u{fe0f} How do I raise the limit?"),
    (
        "ℹ\u{fe0f} كيف أرفع الحد\u{651}؟\n\n• حد\u{651} تلغرام السحابي للبوت: {} إرسالا\u{64b} و{} استقبالا\u{64b} — وهو حد\u{651} الخدمة، لا إعداد في هذا البرنامج.\n• الحل\u{651} الرسمي: تشغيل خادم Bot API محلي (\u{200f}telegram-bot-api) على الجهاز، فيصير الحد\u{651} 2000 م.ب.\n• وبعد تشغيله: الإعدادات ← تيليجرام ← «عنوان الخادم المحلي» (مثال: {LOCAL_SERVER_HINT}).\n\nوهذا الزر\u{651} معلومة لا إجراء: لا يرسل شيئا\u{64b} ولا يغي\u{651}ر إعدادا\u{64b}.\nولا أقس\u{651}م الناتج إلى أجزاء — قرار المالك.",
        "ℹ\u{fe0f} How do I raise the limit?\n\n• Telegram's cloud limit for a bot: {} sent and {} received — that is the service limit, not a setting in this program.\n• The official fix: run a local Bot API server (\u{200f}telegram-bot-api) on this machine, and the limit becomes 2000 MB.\n• Once it runs: Settings → Telegram → \"Local server address\" (example: {LOCAL_SERVER_HINT}).\n\nThis button is information, not an action: it sends nothing and changes no setting.\nAnd I never split the result into parts — the owner's decision.",
    ),
    (
        "⌛ انتهت صلاحية سؤال الضغط ({} دقيقة).\nالناتج باق\u{64d} في مجلد النتائج ولم ي\u{64f}حذف: أعد إرسال الملف إن أردت المحاولة.",
        "⌛ The compression question expired ({} minutes).\nThe result is still in the results folder and was not deleted: send the file again if you want to retry.",
    ),
    (
        "⏳ الناتج {} فوق حد\u{651} الإرسال — سألتك في الرسالة أدناه.",
        "⏳ The result {} is over the send limit — I asked you in the message below.",
    ),
    (
        "⏳ عندك {MAX_PENDING_PER_CHAT} ملفات تنتظر اختيار الوضع — أكمل الملفات الحالية أولا\u{64b} ثم أعد إرسال هذا الملف.",
        "⏳ You have {MAX_PENDING_PER_CHAT} files waiting for a mode — finish the current ones first, then send this file again.",
    ),
    (
        "⏳ في قائمة الانتظار — دورك: {position}\nالوضع: {label}",
        "⏳ Queued — your turn: {position}\nMode: {label}",
    ),
    (
        "⏳ في قائمة الانتظار: {queued}\n📎 ملفات تنتظر اختيار الوضع: {pendings}\n⏳ أسئلة ضغط مفتوحة: {oversize}\n👤 المحادثة: {chat_id}",
        "⏳ Queued: {queued}\n📎 files waiting for a mode: {pendings}\n⏳ open compression questions: {oversize}\n👤 chat: {chat_id}",
    ),
    ("▶ بدأت المعالجة — الوضع: {label}", "▶ Processing started — mode: {label}"),
    (
        "▶ لا شيء يعمل لهذه المحادثة الآن.\n",
        "▶ Nothing is running for this chat right now.\n",
    ),
    ("▶ يعمل الآن ({}):\n", "▶ Running now ({}):\n"),
    ("♾\u{fe0f} اسمح دائما\u{64b}", "♾\u{fe0f} Always allow"),
    (
        "♾\u{fe0f} س\u{64f}مح دائما\u{64b} لـ{} ({}){}.",
        "♾\u{fe0f} Always allowed for {} ({}){}.",
    ),
    ("⚠ تعذر جدولة المهمة", "⚠ the job could not be scheduled"),
    ("⚠ تعذر حفظ الاقتران: {e}", "⚠ could not save the pairing: {e}"),
    (
        "⚠\u{fe0f} آخر فصل\u{64d} على هذا الجهاز جرى على المعالج (CPU) لا على كرت — ومجموعة\u{64c} فيها أكثر من عضو غير عملية على المعالج.",
        "⚠\u{fe0f} The last separation on this machine ran on the CPU, not a GPU — and a group with more than one member is not practical on the CPU.",
    ),
    (
        "⚠\u{fe0f} الناتج {} — {file}\nيتجاوز حد\u{651} الإرسال في تلغرام ({}).\nالملف محفوظ في مجلد النتائج ولن ي\u{64f}حذف.",
        "⚠\u{fe0f} The result {} — {file}\nis over Telegram's send limit ({}).\nThe file is kept in the results folder and will not be deleted.",
    ),
    ("✅ اسمح", "✅ Allow"),
    (
        "✅ تم اقتران حسابك بنجاح.\nأرسل رابط فيديو، أو ارفع ملف صوت/فيديو، وسأزيل الموسيقى وأعيده إليك.",
        "✅ Your account is paired.\nSend a video link, or upload an audio/video file, and I will remove the music and send it back.",
    ),
    ("✅ تم — {} في {:.0} ثانية", "✅ Done — {} in {:.0} seconds"),
    ("✅ تم — أ\u{64f}رسل بعد الضغط ({}).", "✅ Done — sent after compression ({})."),
    ("✅ س\u{64f}مح لطلب {} ({}).", "✅ Allowed request {} ({})."),
    (
        "✗ بقي المضغوط {} — فوق حد\u{651} الإرسال ({}).\nالناتج الأصلي باق\u{64d} في مجلد النتائج.",
        "✗ The compressed file is still {} — over the send limit ({}).\nThe original result is still in the results folder.",
    ),
    ("✗ تعذر استخراج الصوت", "✗ could not extract the audio"),
    ("✗ تعذر استلام الملف: {e}", "✗ could not receive the file: {e}"),
    (
        "✗ تعذر تصغير الناتج ليدخل في حد تيليجرام",
        "✗ could not shrink the result to fit Telegram's limit",
    ),
    ("✗ تعذر ضغط الناتج: {e}", "✗ could not compress the result: {e}"),
    ("✗ تعذر نسخ الملف: {e}", "✗ could not copy the file: {e}"),
    (
        "✗ تعذ\u{651}ر الضغط إلى داخل الحد\u{651} — الناتج الأصلي باق\u{64d} في مجلد النتائج.",
        "✗ could not compress it under the limit — the original result is still in the results folder.",
    ),
    (
        "✗ تعذ\u{651}ر الضغط: {e}\nالناتج الأصلي باق\u{64d} في مجلد النتائج.",
        "✗ compression failed: {e}\nThe original result is still in the results folder.",
    ),
    (
        "✗ تعذ\u{651}ر بدء الضغط: {e}\nالناتج باق\u{64d} في مجلد النتائج.",
        "✗ could not start the compression: {e}\nThe result is still in the results folder.",
    ),
    ("✗ تعذ\u{651}ر طرح سؤال الضغط: {e}", "✗ could not ask the compression question: {e}"),
    (
        "✗ حجم الملف {} يتجاوز حد تيليجرام للتنزيل ({}).\nأرسل المقطع كرابط (بلا حد)، أو فع\u{651}ل الخادم المحلي من الإعدادات.",
        "✗ The file size {} is over Telegram's download limit ({}).\nSend the clip as a link (no limit), or enable the local server in Settings.",
    ),
    ("✗ فشل الإرسال: {e}", "✗ send failed: {e}"),
    (
        "✗ فشل الإرسال: {e}\nالناتج الأصلي باق\u{64d} في مجلد النتائج.",
        "✗ send failed: {e}\nThe original result is still in the results folder.",
    ),
    ("✗ فشل التنزيل: {e}", "✗ download failed: {e}"),
    ("✗ فشلت المعالجة: {e}", "✗ processing failed: {e}"),
    ("✗ لم ينتج ملف", "✗ no file was produced"),
    ("✗ مسار الملف المحلي غير موجود", "✗ the local file path does not exist"),
    // ج2: أخطاء تقييد file_path — تصل حوار تيليجرام عبر «تعذر استلام الملف».
    (
        "مسار الملف فارغ",
        "the file path is empty",
    ),
    (
        "مسار الملف يحمل صعوداً بمجلد العمل — رفض دائم",
        "the file path climbs out of the working folder — refused",
    ),
    (
        "مسار الملف يحمل مخططاً — رفض دائم",
        "the file path carries a scheme — refused",
    ),
    (
        "مسار الملف يحمل فاصل ويندوز — رفض",
        "the file path carries a Windows separator — refused",
    ),
    (
        "مسار الملف مطلق في مسار السحابة — رفض دائم",
        "the file path is absolute on the cloud transport — refused",
    ),
    (
        "مسار الملف بمحرك بلا جذر — رفض دائم",
        "the file path has a drive without a root — refused",
    ),
    (
        "مسار الملف خارج مجلد العمل — رفض دائم",
        "the file path is outside the working folder — refused",
    ),
    (
        "مسار الملف غير نسبّيّ — رفض دائم",
        "the file path is not relative — refused",
    ),
    (
        "مجلد عمل تيليجرام المحلي غير متاح",
        "the local Telegram working folder is unavailable",
    ),
    (
        "مسار الملف المحلي غير موجود",
        "the local file path does not exist",
    ),
    (
        "مسار الملف المحلي يخرج عن مجلد العمل بعد حل\u{651} الروابط — رفض دائم",
        "the local file path escapes the working folder after resolving links — refused",
    ),
    (
        "مسار الملف يستهدف سجل\u{651} الإحصاءات المحمي — رفض دائم",
        "the file path targets the protected stats store — refused",
    ),
    (
        "مسار الملف يحمل محرف NUL — رفض دائم",
        "the file path contains a NUL byte — refused",
    ),
    (
        "مسار الملف يحمل محارف تهريب رابط — رفض دائم",
        "the file path contains URL-escape characters — refused",
    ),
    (
        "مسار الملف جذري بلا محرك خارج مجلد العمل — رفض دائم",
        "the file path is root-relative without a drive outside the working folder — refused",
    ),
    (
        "❌ أ\u{64f}لغي الإرسال — الناتج باق\u{64d} في مجلد النتائج ولم ي\u{64f}حذف.",
        "❌ The upload was cancelled — the result is still in the results folder and was not deleted.",
    ),
    ("❌ إلغاء", "❌ Cancel"),
    ("❌ ارفض", "❌ Refuse"),
    ("❌ ر\u{64f}فض طلب {} ({}).", "❌ Refused request {} ({})."),
    (
        "❌ كود غير صحيح — أ\u{64f}بطل الرمز. اطلب رمزا\u{64b} جديدا\u{64b} من إعدادات البرنامج.",
        "❌ Wrong code — the code was invalidated. Request a new one from the program's settings.",
    ),
    (
        "❌ كود غير صحيح. المحاولات المتبقية: {fails_left}",
        "❌ Wrong code. Attempts left: {fails_left}",
    ),
    (
        "🌐 العربية هي اللغة العاملة أصلا\u{64b} — لا تغيير.\nالمتاح: {list}",
        "🌐 Arabic is already the active language — nothing changed.\nAvailable: {list}",
    ),
    (
        "🌐 لا تتوف\u{651}ر لغة «{code}» بعد — الرسائل بالعربية وحدها.\nالمتاح: {list}",
        "🌐 The language \"{code}\" is not available yet — messages stay in Arabic.\nAvailable: {list}",
    ),
    (
        "🌐 لغة رسائل البوت: العربية\nالمتاح: {list}",
        "🌐 Bot message language: Arabic\nAvailable: {list}",
    ),
    ("🎧 HaramLite — أ\u{64f}زيلت الموسيقى ({} — مضغوط بطلبك)", "🎧 HaramLite — music removed ({} — compressed at your request)"),
    (
        "🎧 HaramLite — أ\u{64f}زيلت الموسيقى ({})\nالوضع: {}",
        "🎧 HaramLite — music removed ({})\nMode: {}",
    ),
    ("🎧 أرسله صوتا\u{64b}", "🎧 Send it as audio"),
    ("🎬 مقطع عادي", "🎬 Ordinary clip"),
    ("🎵 أغنية", "🎵 Song"),
    ("📊 إحصاءات", "📊 Stats"),
    ("📊 الحال الآن\n", "📊 Status now\n"),
    (
        "📌 للاستخدام: {example}\nوالمعالجة تجري على جهاز المالك.",
        "📌 To use it: {example}\nProcessing runs on the owner's machine.",
    ),
    ("📤 جار\u{64d} إرسال المضغوط…", "📤 Sending the compressed file…"),
    ("📤 جار\u{64d} الإرسال…", "📤 Uploading…"),
    ("📥 جار\u{64d} استلام الملف…", "📥 Receiving the file…"),
    ("📥 جار\u{64d} استلام الملف… {}", "📥 Receiving the file… {}"),
    // **نصّ المرحلة مركَّب** (`🎛️ {وسم}… {شريط}`): القالب واحد، ووسمُ المرحلة
    // يُترجَم بالوسيط نفسه (كل وسم في الجدول). وهذا ما كشفه **الحكم على القيمة**:
    // المفتاح لا يراه لأنه لا يُكتب حرفاً في المصدر.
    ("🎛️ {}… {}", "🎛️ {}… {}"),
    ("📥 جار\u{64d} التنزيل… {}", "📥 Downloading… {}"),
    (
        "🔒 طلبك يحتاج إذن المالك، وتعذ\u{651}ر إبلاغه الآن.",
        "🔒 Your request needs the owner's permission, and he could not be notified right now.",
    ),
    (
        "🔒 لست في قائمة السماح لهذا البوت — اطلب من المالك السماح.",
        "🔒 You are not on this bot's allow-list — ask the owner to allow you.",
    ),
    ("🔒 لم ي\u{64f}سمح بطلبك.", "🔒 Your request was not allowed."),
    (
        "🔒 هذا الأمر للمالك وحده في المجموعة.",
        "🔒 This command is the owner's alone in a group.",
    ),
    (
        "🔒 هذا البوت غير مقترن بعد.\nمعر\u{651}فك: {from_id}\n\nلربطه: افتح البرنامج ← الإعدادات ← تيليجرام، وأرسل رمز الاقتران الظاهر هناك إلى هذا البوت (أو الصق معر\u{651}فك في خانة «معر\u{651}ف المستخدم المسموح»).",
        "🔒 This bot is not paired yet.\nYour id: {from_id}\n\nTo pair it: open the program → Settings → Telegram, and send the pairing code shown there to this bot (or paste your id into the \"Allowed user id\" field).",
    ),
    (
        "🔗 طلب من {} ({})\n📎 {}\n\nلا معالجة قبل ضغطتك.",
        "🔗 Request from {} ({})\n📎 {}\n\nNothing runs before you press.",
    ),
    ("🗜\u{fe0f} اضغط وأرسل (حتى ~{} م.ب)", "🗜\u{fe0f} Compress and send (up to ~{} MB)"),
    (
        "🗜\u{fe0f} الناتج {} — أضغطه ليدخل في حد تيليجرام…",
        "🗜\u{fe0f} The result is {} — compressing it to fit Telegram's limit…",
    ),
    (
        "🗜\u{fe0f} جار\u{64d} الضغط… (لن ت\u{64f}حجب بقية المحادثة)",
        "🗜\u{fe0f} Compressing… (the rest of the chat is not blocked)",
    ),
    (
        "⏳ يجري ضغط ملفين الآن — يُرجى إعادة المحاولة بعد قليل.",
        "⏳ Two files are being compressed right now — please retry shortly.",
    ),
    ("🛑 أ\u{64f}لغيت", "🛑 Cancelled"),
    ("🛑 إلغاء", "🛑 Cancel"),
    (
        "🛑 ط\u{64f}لب الإلغاء — المهم\u{651}ة في مرحلة التحضير (تنزيل/استلام): أدواتها (yt-dlp/ffmpeg) ت\u{64f}قتل فورا\u{64b}. أطول ما قيس في هذه المرحلة {:.1} ث.",
        "🛑 Cancellation requested — the job is in the preparation phase (download/receive): its tools (yt-dlp/ffmpeg) are killed at once. The longest measured in this phase is {:.1}s.",
    ),
    (
        "🛑 ط\u{64f}لب الإلغاء — المهم\u{651}ة في مرحلة المعالجة: إم\u{651}ا تنتظر فتحة جهاز (حتى {slot_mins} دقيقة)، وإم\u{651}ا داخل نداء محر\u{651}ك لا ي\u{64f}قطع داخل العملية (لا نقطة إلغاء فيه). أطول ما قيس {mins:.1} دقيقة ({secs} ث)، والغالب أقل\u{651} بكثير.",
        "🛑 Cancellation requested — the job is in the processing phase: either it is waiting for a device slot (up to {slot_mins} minutes), or it is inside an engine call that cannot be interrupted in-process (it has no cancellation point). The longest measured is {mins:.1} minutes ({secs}s), and the usual case is far less.",
    ),
    ("⏳ في قائمة الانتظار: {queued}", "⏳ Queued: {queued}"),
    (
        "📎 ملفات تنتظر اختيار الوضع: {pendings}",
        "📎 files waiting for a mode: {pendings}",
    ),
    ("⏳ أسئلة ضغط مفتوحة: {oversize}", "⏳ open compression questions: {oversize}"),
    ("👤 المحادثة: {chat_id}", "👤 chat: {chat_id}"),
    ("🌐 اللغة", "🌐 Language"),
    (
        "🌐 لغة رسائل البوت: {}\nاختر اللغة المطلوبة:\nالمتاح: {list}",
        "🌐 Bot message language: {}\nChoose the requested language:\nAvailable: {list}",
    ),
    (
        "🌐 لغة رسائل البوت: {}\nالمتاح: {list}",
        "🌐 Bot message language: {}\nAvailable: {list}",
    ),
    (
        "🌐 لا تتوف\u{651}ر لغة «{}» بعد — المتاح: {list}",
        "🌐 The language \"{}\" is not available yet — available: {list}",
    ),
    (
        "🌐 {} هي اللغة العاملة أصلا\u{64b} — لا تغيير.\nالمتاح: {list}",
        "🌐 {} is already the active language — nothing changed.\nAvailable: {list}",
    ),
    ("🤖 أوامر البوت:\n", "🤖 Bot commands:\n"),
];

/// **نصوص لا تمرّ بنقطة الاختناق** — مُعلَنة بالعدد، فلا يُظنّ الجدول ناقصاً:
/// ① سجلّات التطوير (`tracing`)، ② أخطاء إعداد البوت التي تُعرَض في **واجهة
/// البرنامج** ولها ترجمتها هناك، ③ أسماء اللغات بلغتها (`endonym`).
#[cfg(test)]
pub(super) const NON_SENT: &[&str] = &[    // ① أسماء اللغات بلغتها (`Lang::endonym`) — تُعرَض كما هي في قائمة `/lang`.
    "العربية",
    "الإنجليزية",
    // ② سجلّات التطوير (`tracing`) — لا تصل إلى تلغرام.
    "طابور إرسال المحادثة {chat_id} بلغ {depth} (العتبة {SEND_QUEUE_CAP}) — الم\u{64f}سق\u{64e}ط 0: الرسائل الضرورية لا ت\u{64f}سق\u{64e}ط، والتأخ\u{651}ر على خيط الكاتب وحده",
    "طابور إرسال المحادثة {} تجاوز السقف الصلب ({}) — أُسقِط الأقدم",
    "طابور الإرسال الكليّ تجاوز السقف الصلب ({}) — أُسقِط الأقدم من {}",
    "ث\u{64f}ب\u{651}تت رسالة التعريف في {chat_id} (مرة واحدة)",
    "تعذ\u{651}ر تثبيت رسالة التعريف في {chat_id}: {e}",
    "تعذ\u{651}ر الإرسال إلى {chat_id} من طابور الإرسال: {e}",
    "تنبيه العضو {user_id} في {chat_id} سلك {path:?}",
    "نص\u{651} بلا ترجمة ({lang:?}): {text}",
    "getMe فشل: {e}",
    "قائمة السماح: {} مدخلا\u{64b}",
    // ج5: سجلّ التطهير الدوري (سجلّ تطوير — لا يصل تلغرام).
    "تطهير ج5: أ\u{64f}سقط {} معل\u{64e}\u{651}قا\u{64b} و{} بطاقة موافقة تجاوزت عمرها ({} مللي ث)",
    "تعذ\u{651}ر تدوين إحصاءات {user_id}: {e}",
    "س\u{64f}ج\u{651}لت أوامر المالك في محادثته وحدها: {n} أمرا\u{64b}",
    "قائمة الأوامر مخالفة لحدود Bot API ({} أمرا\u{64b} · المخالف {bad:?}) — لم ت\u{64f}سج\u{64e}\u{651}ل",
    "لا معر\u{651}ف مالك — لا نطاق محادثة ت\u{64f}سج\u{64e}\u{651}ل فيه الأوامر (اقترن أولا\u{64b})",
    "طلب من غير مسموح: {from_id}@{chat_id}",
    "ر\u{64f}فض متطفل: {from_id}",
    "رسالة من غير المالك ({from_id}) — تجاه\u{64f}ل تام",
    "ر\u{64f}فض أمر مالك من {from_id}@{chat_id}",
    "رسالة التعريف مثب\u{64e}\u{651}تة أصلا\u{64b} في {chat_id}",
    "لا نصيحة معالج: لم ي\u{64f}ق\u{64e}س مزو\u{651}د أي فصل بعد",
    "ر\u{64f}فض طلب {}@{}",
    "تعذ\u{651}ر حفظ قائمة السماح: {e}",
    "(أ\u{64f}سق\u{650}ط لسقف المجموعة) {text}",
    "ح\u{64f}ذف مؤقت: {}",
    "تعذر حذف المؤقت {}: {e}",
    "ن\u{64f}ظ\u{651}ف مجلد تيليجرام المؤقت: {n} ملفا\u{64b} ({:.1}MB)",
    "لغات المحادثات المحفوظة: {}",
    "تعذ\u{651}ر حفظ لغة المحادثة: {e}",
    // ج1: سجلّ تطوير لحلقة إعادة مزامنة التراكم — لا يصل إلى تلغرام.
    "فشلت مزامنة التراكم (محاولة {attempts}): {e} — إعادة قبل دخول الحلقة",
    // ج2: بوابة حفظ العنوان المحلي — الرفض يُعرض في واجهة البرنامج (حفظ
    // الإعدادات) والتحذير سجلّ تطوير — لا نصٌّ منها يصل إلى تلغرام.
    "مخطط العنوان غير مدعوم — http/https فقط",
    "عنوان بلا مضيف",
    "خادم Bot API محلي ({url}) — التوكن يُرسل إليه ضمن جهازك",
    "خادم Bot API خارجي مؤكَّد ({url}) — التوكن يُرسل إليه صراحةً بإرادة المستخدم",
    "عنوان خادم تيليجرام خارج جهازك يتطلب تأكيداً صريحاً عند الحفظ — لم يُحفَظ ولا يُرسل إليه التوكن",
    // ③ أخطاء إعداد البوت: تُعرَض في **واجهة البرنامج** لا في تلغرام، ولها
    //    ترجمتها في واجهته (`src/`) — فلا تُترجَم مرّتين.
    //    V-1 (م٣): نتيجة «التحديث مشغول» للزرّ اليدوي — تُترجَم في الواجهة
    //    بالمفتاح `u.busy`، والنصّ الخام يبقى للسجلّ وCLI.
    "تحديث yt-dlp قيد التنفيذ بالفعل — انتظر انتهاءه",
    "تعذ\u{651}ر ضبط هوية البوت: {e}",
    "تعذ\u{651}ر قراءة هوية البوت (getMe) — المنشن لن ي\u{64f}عر\u{64e}ف",
    "تعذ\u{651}ر ضبط الأوامر: {e}",
    "تعذ\u{651}رت قراءة اسم البوت (getMyName): {e}",
    "تعذ\u{651}ر تعيين اسم البوت (setMyName): {e}",
    "تعذ\u{651}ر ضبط صورة البوت: {e}",
    "قيمة مخالفة لحدود Bot API: {e}",
    "حالة الهوية: {e}",
    "لا بوت م\u{64f}هي\u{64e}\u{651}أ: {e}",
    "ليس JPEG صالحا\u{64b}: ترويسة FFD8FF مفقودة ({} بايت)",
    "ملف JPEG بلا نهاية FFD9 (ملف مقطوع)",
    "تعذ\u{651}رت قراءة أبعاد JPEG (لا وسم SOF)",
    "صورة البوت ر\u{64f}فعت ({w}×{h} · {len} بايت)",
    "لا هوية مطب\u{64e}\u{651}قة مخز\u{64e}\u{651}نة — لا اسم سابق ي\u{64f}عاد",
    "تعذ\u{651}رت مقابلة اسم البوت بالخادم: {e}",
    "تعذ\u{651}رت قراءة اسم البوت قبل القرار: {e}",
    // البند 10 (0.3.2): أخطاء إيقاف عامل البوت المُدار عند 401 — تُعرَض في واجهة البرنامج لا في تلغرام.
    "توقّف البوت: رفض تيليجرام التوكن (401) بعد استنفاد محاولة التدوير التلقائي — أعد الربط عبر QR أو أدخل توكناً يدوياً.",
    "توقّف البوت: فشل التدوير التلقائي بعد خطأ 401 ({e}) — أعد الربط عبر QR أو أدخل توكناً يدوياً.",
    "تأجّل تدوير توكن البوت بعد خطأ 401 — إعادة المحاولة خلال {} ثانية ({detail})",
    // PR-1B: سجلّ تطوير عند تجاهل عنوان محلي معطوب أثناء تحميل الإعدادات — لا يصل إلى تلغرام.
    "تجاهل telegram_local_url غير صالح أثناء تحميل الإعدادات",
];

/// هل المحرف من النطاق العربي؟ (يُستعمل في التنبيه على نصٍّ بلا ترجمة، وفي حارسَي
/// التغطية والقيمة.)
pub(super) fn is_arabic(c: char) -> bool {
    ('\u{0600}'..='\u{06FF}').contains(&c)
}

/// يقطّع قالباً إلى مقاطعَه حول الأماكن النائبة.
pub(super) fn template_segments(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}').map(|k| i + k) else {
            break;
        };
        out.push(&rest[..i]);
        rest = &rest[j + 1..];
    }
    out.push(rest);
    out
}

/// **يترجم قيمةً لا حرفاً**: مطابقةٌ تامّة أولاً، وإلا مطابقةُ قالبٍ بالأماكن
/// النائبة ⇒ تُلتقط الوسائط من النصّ الواقع وتُسكَب في القالب المقابل.
///
/// واللغة معاملٌ لأن الجدول قد يحمل لغاتٍ أكثر لاحقاً (`ar`/`en` اليوم) — والفحص
/// على **القيمة** المترجَمة، لا على وجود المفتاح.
/// **يترجم قيمةً لا حرفاً** — القالب يطابق الأماكن النائبة بالموضع.
pub(super) fn translate_at(lang: Lang, text: &str, depth: usize) -> Option<String> {
    if lang == Lang::Ar {
        // العربية هي لغة المصدر: النصّ هو نفسه، والترجمة لا معنى لها.
        return Some(text.to_string());
    }
    for (ar, en) in TEXTS {
        // **والمفتاح يُجرَّب بأشكاله**: بادئُ السطر الجديد أو خاتمته يزولان حين
        // تُقتطَع الفقرة من سياقها في التركيب (`"\nأرسل رابط…"` تُلحَق بعد فقرة،
        // و`"🤖 أوامر البوت:\n"` يصير سطراً بلا خاتمة) — والتشذيب يُطبَّق على
        // **المقابل الإنجليزي مثله**، فلا يتضاعف سطرٌ جديد عند إعادة الجمع.
        let trims: [fn(&str) -> &str; 4] = [
            |s| s,
            |s| s.trim_start_matches('\n'),
            |s| s.trim_end_matches('\n'),
            |s| s.trim_matches('\n'),
        ];
        for trim in trims {
            let key = trim(ar);
            let en_v = trim(en);
            if text == key {
                return Some(en_v.to_string());
            }
            if !key.contains('{') {
                continue;
            }
            let ars = template_segments(key);
            if ars.len() < 2 || !text.starts_with(ars[0]) {
                continue;
            }
            let mut rest = &text[ars[0].len()..];
            let mut args: Vec<&str> = Vec::new();
            let mut ok = true;
            for seg in &ars[1..] {
                if seg.is_empty() {
                    args.push(rest);
                    rest = "";
                    continue;
                }
                match rest.find(seg) {
                    Some(i) => {
                        args.push(&rest[..i]);
                        rest = &rest[i + seg.len()..];
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok || !rest.is_empty() || args.len() + 1 != ars.len() {
                continue;
            }
            let ens = template_segments(en_v);
            if ens.len() != ars.len() {
                continue;
            }
            let mut out = String::with_capacity(en_v.len() + text.len() / 4);
            for (i, seg) in ens.iter().enumerate() {
                out.push_str(seg);
                if let Some(a) = args.get(i) {
                    // **والوسيط يُترجَم هو أيضاً**: النصّ المركَّب قد يحمل نصّاً
                    // آخر في مكانه (`mode_question_text` تُركّب إشعار الانتظار
                    // داخل السؤال، ونصّ الخطأ يدخل في `✗ …: {e}`). وبلا هذا بقيت
                    // الجملة الخارجية إنجليزية وداخلها عربيّ — وهو الثقب الذي
                    // كشفه **الحكم على القيمة** لا على المفتاح.
                    out.push_str(&localize_at(lang, a, depth + 1));
                }
            }
            return Some(out);
        }
    }
    // (③) **تركيبٌ بالجمع لا بقالبٍ واحد**: `intro_text` تبني بتسلسل `push_str`
    // (سطرٌ ثم يُلحَق به شرحٌ)، فلا يطابق الناتجُ أيَّ مدخل. فتُترجَم **الفقرات**
    // ثم **السطور**، ويُعاد التركيب بالفاصل نفسه. وهو ما كشفه الحكم على القيمة
    // مرّتين: مرة في الوسيط المركَّب ومرّة في النصّ المجموع.
    if depth < 3 {
        for sep in ["\n\n", "\n"] {
            if !text.contains(sep) {
                continue;
            }
            let parts: Vec<&str> = text.split(sep).collect();
            let mut changed = false;
            let mut out: Vec<String> = Vec::with_capacity(parts.len());
            for p in parts {
                let t = localize_at(lang, p, depth + 1);
                if t != p {
                    changed = true;
                }
                out.push(t);
            }
            if changed {
                return Some(out.join(sep));
            }
        }
    }
    None
}

/// يترجم نصّاً واحداً؛ وبلا مدخلٍ يُترك كما هو (ويُنبَّه في السجلّ — فالثقب يُرى
/// ولا يمرّ صامتاً).
pub(super) fn localize(lang: Lang, text: &str) -> String {
    localize_at(lang, text, 0)
}

/// **وبعمقٍ محدود**: التركيب المتداخل حقيقيّ (نصّ في نصّ)، والعمق يمنع دوراناً
/// لو صار مدخلٌ يطابق مخرَجَه.
pub(super) fn localize_at(lang: Lang, text: &str, depth: usize) -> String {
    if lang == Lang::Ar || text.is_empty() || depth > 3 {
        return text.to_string();
    }
    match translate_at(lang, text, depth) {
        Some(t) => t,
        None => {
            // **وأسطرٌ جديدة بادئة تُشذَّب ثم تُعاد**: الفقرة تُقتطَع من سياقها في
            // التركيب (`help_text_for` تبني فقرةً تبدأ بـ`\n` ثم تُلحَق بغيرها)،
            // فالشكل المُشذَّب هو ما يطابق الجدول. والإعادة تحفظ الشكل الأصلي.
            let lead = text.len() - text.trim_start_matches('\n').len();
            if lead > 0 {
                if let Some(t) = translate_at(lang, &text[lead..], depth) {
                    return format!("{}{t}", &text[..lead]);
                }
            }
            if text.chars().any(is_arabic) {
                tracing::warn!(target: "telegram", "نصّ بلا ترجمة ({lang:?}): {text}");
            }
            text.to_string()
        }
    }
}

/// **نقطة الاختناق**: يُترجَم الطلب كلّه قبل أن يخرج — نصُّه، وتعليقه، ونصوص
/// أزراره، وأوصاف أوامره. فما يُرسَل هو ما يُترجَم، ولا يبقى نصٌّ خارج الطريق.
pub(super) fn localize_body(lang: Lang, method: &str, body: &Value) -> Value {
    if lang == Lang::Ar {
        return body.clone();
    }
    let mut out = body.clone();
    for field in ["text", "caption"] {
        if let Some(s) = out.get(field).and_then(Value::as_str) {
            let t = localize(lang, s);
            if let Some(slot) = out.get_mut(field) {
                *slot = Value::String(t);
            }
        }
    }
    if let Some(rows) = out
        .pointer_mut("/reply_markup/inline_keyboard")
        .and_then(Value::as_array_mut)
    {
        for row in rows.iter_mut() {
            if let Some(buttons) = row.as_array_mut() {
                for b in buttons.iter_mut() {
                    if let Some(t) = b.get("text").and_then(Value::as_str) {
                        let n = localize(lang, t);
                        b["text"] = Value::String(n);
                    }
                }
            }
        }
    }
    if method == "setMyCommands" {
        if let Some(cmds) = out.get_mut("commands").and_then(Value::as_array_mut) {
            for c in cmds.iter_mut() {
                if let Some(d) = c.get("description").and_then(Value::as_str) {
                    let n = localize(lang, d);
                    c["description"] = Value::String(n);
                }
            }
        }
    }
    out
}

// ── النصوص والأوامر (م٣/٦) ──────────────────────────────────────────────────

pub(super) fn mode_label(mode: Mode) -> &'static str {
    if mode == Mode::Song {
        "أغنية"
    } else {
        "مقطع عادي"
    }
}

/// نصّ سؤال الوضع. **وإشعار الانتظار يُقال هنا — عند الوصول**، لا عند الضغط على
/// الزرّ (شكوى المالك: كان لا يخبره أنه في قائمة الانتظار حتى يضغط).
///
/// والمصطلح: **«قائمة الانتظار»** و**«دورك: N»** — كلمة «طابور» مرفوضة.
pub(super) fn mode_question_text(hint: &str, ahead: u32) -> String {
    let wait = if ahead > 0 {
        format!(
            "\n⏳ في قائمة الانتظار — دورك: {}\n(قبلك {} مهمّة تعمل أو تنتظر)\n",
            ahead.saturating_add(1),
            ahead
        )
    } else {
        String::new()
    };
    format!(
        "{hint}\n{wait}\nهل هذا أغنية أم مقطع عادي؟\n\
         (الأغنية: فصل كامل + قصّ الصمت — المقطع: إزالة الموسيقى فقط)"
    )
}

/// نصّ الانتظار بعد اختيار الوضع. **ولا يُقال «بدأت» قبل أن تبدأ فعلاً** —
/// [`running_text`] وحدها تقولها لحظة دخول المهمّة التنفيذ.
pub(super) fn waiting_text(label: &str, position: u32) -> String {
    format!("⏳ في قائمة الانتظار — دورك: {position}\nالوضع: {label}")
}

/// لحظة **دخول المهمّة التنفيذ** فعلاً.
pub(super) fn running_text(label: &str) -> String {
    format!("▶ بدأت المعالجة — الوضع: {label}")
}

/// نصّ بلوغ سقف المعلَّقات — صادق وقابل للتنفيذ، لا إسقاط صامت.
pub(super) fn pending_full_text() -> String {
    format!(
        "⏳ عندك {MAX_PENDING_PER_CHAT} ملفات تنتظر اختيار الوضع — \
         أكمل الملفات الحالية أولاً ثم أعد إرسال هذا الملف."
    )
}

/// أوامر البوت — **مصدر واحد**: ما يُسجَّل في تلغرام (`setMyCommands`) هو نفسه
/// ما يعرضه `/help`، فلا يفترق إعلانٌ عن فعل (قاعدة المالك: ما يظهر يعمل).
///
/// **ولا `/stop` في أي مكان**: أمر واحد وظيفته الإلغاء (`/kill`) — فلا اسمان
/// لحالة واحدة، ولا أمرٌ يُعلَن ولا يفعل شيئاً.
pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("status", "ما يعمل الآن ولِمَن"),
    ("stats", "إحصاءاتك: عدد الملفات والحجم"),
    ("mode", "إعادة أزرار اختيار الوضع للملفات المنتظرة"),
    ("lang", "لغة رسائل البوت (العربية أو الإنجليزية)"),
    ("kill", "إلغاء مهمّة هذه المحادثة"),
    ("help", "قائمة الأوامر"),
];

/// **الأوامر العامة: صفر** (م٤/٣، بعد قياس توثيق تلغرام).
///
/// القائمة الافتراضية (`BotCommandScopeDefault`) تظهر في **كل** محادثة، ومنها
/// المجموعات. وفي المجموعة `/kill` و`/status` **للمالك وحده** ⇒ إعلانُهما هناك
/// إعلانُ أمرٍ سيُرفض، وهو نقض «ما يظهر يعمل». و`ChatMember`/`ChatAdministrators`
/// يسبقان `Chat` في المجموعات، فلا يُتّكل على نطاق محادثةٍ لتضييق مجموعة.
/// فالنتيجة: **لا أمر عام**، وقائمة المالك في نطاق محادثته وحدها.
pub(super) const PUBLIC_COMMANDS: &[(&str, &str)] = &[];

/// قائمة موجزة **صادقة**: كل سطر فيها أمرٌ يعمل فعلاً — **لمن يقرؤها**.
/// وغير المالك يرى [`PUBLIC_COMMANDS`] وحدها، فلا يُعرض عليه أمرٌ سيُرفض.
pub(super) fn help_text_for(lang: Lang, is_owner: bool) -> String {
    let list: &[(&str, &str)] = if is_owner { COMMANDS } else { PUBLIC_COMMANDS };
    let mut s = String::from("🤖 أوامر البوت:\n");
    if list.is_empty() {
        s.push_str("(لا أوامر عامة — الأوامر تظهر في محادثة المالك وحدها)\n");
    }
    for (name, desc) in list {
        // **الوصف يُترجَم في موضعه**: السطر مركَّبٌ (`/name — desc`)، فلا يطابق
        // الجدولَ كلُّه — والوسيط هو ما يُترجَم. (اسم الأمر نفسه لا يُترجَم.)
        s.push_str(&format!("/{name} — {}\n", localize(lang, desc)));
    }
    s.push_str(&format!(
        "\nأرسل رابط فيديو، أو ارفع ملف صوت/فيديو (حتى {} سحابياً)، \
         وسأزيل الموسيقى وأعيده إليك.",
        human_mb(CLOUD_DOWNLOAD_MAX_BYTES)
    ));
    localize(lang, &s)
}

/// قائمة المالك — الاسم الذي تناديه حرّاس `/help` القائمة (`help_text()`).
/// والمنتَج ينادي [`help_text_for`] لأن القائمة تختلف بحسب القارئ (م٤/٣).
#[cfg(test)]
pub(super) fn help_text() -> String {
    help_text_for(Lang::Ar, true)
}

/// يفصل الأمر ووسيطه: `/kill@MyBot الآن` ⇒ `("kill", Some("الآن"))`.
/// ويعيد `None` إن لم تكن الرسالة أمراً — فلا يُقرأ نصٌّ عادي أمراً.
pub(super) fn parse_command(text: &str) -> Option<(String, Option<String>)> {
    let rest = text.trim().strip_prefix('/')?;
    let mut it = rest.splitn(2, char::is_whitespace);
    let head = it.next().unwrap_or("");
    // `/kill@TheBot` موجَّه لبوت بعينه — يُقبل ممن يخاطب هذا البوت.
    let name = head.split('@').next().unwrap_or("").to_ascii_lowercase();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let arg = it
        .next()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    Some((name, arg))
}

/// نصّ `/status` — **نقيّ** (يأخذ `now_ms`) ليُقاس بلا شبكة ولا مهمّة حقيقية.
pub fn status_text(
    chat_id: i64,
    running: &[slots::JobInfo],
    queued: usize,
    pendings: usize,
    oversize: usize,
    last_error: &str,
    now_ms: u128,
) -> String {
    let mut s = String::from("📊 الحال الآن\n");
    // **كل مهامّ المحادثة** — لمستخدميها جميعاً: `/status` للمالك وحده في
    // المجموعة (م٤/٤)، فهو الذي يسأل «ما يعمل الآن **ولِمَن**».
    let prefix = chat_label_prefix(chat_id);
    let mine: Vec<&slots::JobInfo> = running
        .iter()
        .filter(|j| j.label.starts_with(&prefix))
        .collect();
    if mine.is_empty() {
        s.push_str("▶ لا شيء يعمل لهذه المحادثة الآن.\n");
    } else {
        s.push_str(&format!("▶ يعمل الآن ({}):\n", mine.len()));
        for j in mine {
            let secs = now_ms.saturating_sub(j.started_ms) / 1000;
            let file = j
                .path
                .as_deref()
                .map(display_name)
                .unwrap_or_else(|| "بلا ملف".to_string());
            s.push_str(&format!(
                "   • {file} — منذ {secs} ث{}\n",
                if j.cancelled {
                    " (طُلب إلغاؤها)"
                } else {
                    ""
                }
            ));
        }
    }
    s.push_str(&format!(
        "⏳ في قائمة الانتظار: {queued}\n\
         📎 ملفات تنتظر اختيار الوضع: {pendings}\n\
         ⏳ أسئلة ضغط مفتوحة: {oversize}\n\
         👤 المحادثة: {chat_id}"
    ));
    if !last_error.is_empty() {
        s.push_str(&format!("\n⚠️ آخر خطأ: {last_error}"));
    }
    s
}

/// نصّ `/lang` — **صادق**: العربية وحدها عاملة، ولا يُوهم بمفتاح لغةٍ لا وجود
/// لها (تسجيل `/lang` بوصفه مبدِّلاً وهو لا يبدّل شيئاً كذبٌ صريح).
/// **`/lang` يعمل فعلاً**: بلا وسيط يعرض اللغة الحالية والمتاح؛ وبوسيط **يبدّل
/// ويحفظ**، ويؤكّد التبديل بلغة القارئ الجديدة.
///
/// **ويُعيد `(النصّ، هل تبدّلت؟)`** — فيُبنى التأكيد على ما وقع لا على ما نُوي.
pub(super) fn lang_text(chat_id: i64, arg: Option<&str>) -> (String, bool) {
    let list = Lang::ALL
        .iter()
        .map(|l| format!("{} ({})", l.endonym(), l.code()))
        .collect::<Vec<_>>()
        .join(" · ");
    let current = lang_store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .lang_for(chat_id);
    let Some(arg) = arg else {
        return (
            format!(
                "🌐 لغة رسائل البوت: {}\nاختر اللغة المطلوبة:\nالمتاح: {list}",
                current.endonym()
            ),
            false,
        );
    };
    let Some(want) = Lang::from_code(arg) else {
        return (
            format!("🌐 لا تتوفّر لغة «{}» بعد — المتاح: {list}", arg.trim()),
            false,
        );
    };
    let changed = {
        let mut store = lang_store().lock().unwrap_or_else(|p| p.into_inner());
        let changed = store.set(chat_id, want);
        if changed {
            if let Err(e) = store.save() {
                tracing::warn!(target: "telegram", "تعذّر حفظ لغة المحادثة: {e}");
            }
        }
        changed
    };
    let text = if changed {
        format!("🌐 لغة رسائل البوت: {}\nالمتاح: {list}", want.endonym())
    } else {
        format!(
            "🌐 {} هي اللغة العاملة أصلاً — لا تغيير.\nالمتاح: {list}",
            want.endonym()
        )
    };
    (text, changed)
}

pub(super) const LANG_CALLBACK_PREFIX: &str = "lang:";
pub(super) const LANG_MENU_CALLBACK: &str = "lang:ask";

pub(super) fn parse_lang_action(data: &str) -> Option<Lang> {
    let code = data.strip_prefix(LANG_CALLBACK_PREFIX)?;
    match code {
        "ar" => Some(Lang::Ar),
        "en" => Some(Lang::En),
        _ => None,
    }
}

pub(super) fn lang_keyboard(current: Lang) -> Value {
    let buttons: Vec<Value> = Lang::ALL
        .iter()
        .map(|&l| {
            let label = if l == current {
                format!("✅ {}", l.endonym())
            } else {
                l.endonym().to_string()
            };
            json!({
                "text": label,
                "callback_data": format!("{LANG_CALLBACK_PREFIX}{}", l.code())
            })
        })
        .collect();
    json!({ "inline_keyboard": [buttons] })
}

pub(super) fn can_use_chat_control(
    cfg: &TgConfig,
    poll: &PollState,
    chat_id: i64,
    from_id: i64,
    msg: Option<&Value>,
) -> bool {
    if cfg.owner_id.is_none() {
        return false;
    }
    match chat_kind_of(chat_id, msg.unwrap_or(&Value::Null)) {
        ChatKind::Private => cfg.allows(from_id),
        ChatKind::Group => poll.access.allows(chat_id, from_id, cfg.owner_id),
    }
}

// ── م٤: رسالة التعريف المثبَّتة ونصيحة المعالج ──────────────────────────────

/// **نصيحة المعالج** (م٤/٨) — تُبنى على **ما جرى فعلاً** لا على تحليلٍ نظري.
///
/// * المصدر [`crate::separator::read_provider`] — المزوّد **المقيس** لآخر جلسة
///   فصل حقيقية على هذا الجهاز (‏`provider.json`).
/// * و`None` (لم يجرِ فصلٌ بعد) ⇒ **لا نصيحة**: لا يُدَّعى مسارٌ لم يُقَس.
/// * **ولا يُقاس CPU الصافي**: لا عَلَم في هذا البناء يعطّل CUDA وDirectML
///   معاً، فالحكم على التجربة وحدها — ولا رقم مُختلق (`m4-design.md` §٤).
pub(super) fn cpu_advice_line(provider: Option<&str>) -> Option<&'static str> {
    match provider {
        Some("CPU") => Some(
            "⚠️ آخر فصلٍ على هذا الجهاز جرى على المعالج (CPU) لا على كرت — \
             ومجموعةٌ فيها أكثر من عضو غير عملية على المعالج.",
        ),
        _ => None,
    }
}

/// نصّ رسالة التعريف المثبَّتة (سطران كما في التصميم §٢-١)، ومعرّف البوت يُذكر
/// **إن عُرف** فقط — ولا يُختلق اسمٌ لم يُقرأ.
pub(super) fn intro_text(bot: &BotIdentity, advice: Option<&str>) -> String {
    let example = if bot.username.is_empty() {
        "اذكرني مع الرابط: مثال @<البوت> https://…".to_string()
    } else {
        format!("اذكرني مع الرابط — مثال: @{} https://…", bot.username)
    };
    let mut s = format!("📌 للاستخدام: {example}\nوالمعالجة تجري على جهاز المالك.");
    if let Some(a) = advice {
        s.push_str(&format!("\n\n{a}"));
    }
    s
}

// ── شريط التقدّم النصّي (بند ز-٨/١) ─────────────────────────────────────────

/// **عرض الشريط بالخلايا** — رقم واحد معلَن. تغييره يغيّر الشكل وحده ولا يمسّ
/// حساب النسبة؛ وحارسٌ يمنع أن يتباعد عمّا هو معلَن.
pub const PROGRESS_BAR_CELLS: usize = 10;
/// الخليّة الممتلئة والفارغة — الزوج الذي يطلبه البند (`▰▰▰▰▱▱ 62%`).
pub(super) const BAR_FULL: char = '▰';
pub(super) const BAR_EMPTY: char = '▱';

/// يُقصّ النسبة إلى `0.0..=100.0`: `NaN` صفر، واللانهاية إلى حدّها. **وموضعها
/// هنا وحده**، فالشريط والرقم يُحسبان من القيمة نفسها ولا يفترقان أبداً.
pub(super) fn bar_pct(pct: f64) -> f64 {
    if pct.is_nan() {
        0.0
    } else {
        pct.clamp(0.0, 100.0)
    }
}

/// **دالّة الحساب النقيّة**: عدد الخلايا الممتلئة لنسبة وعرض.
///
/// وحدودها مقصودة ومقيسة: نسبة سالبة ⇒ صفر، وفوق ١٠٠ ⇒ العرض كاملاً، و`NaN`
/// ⇒ صفر، و`cells = 0` ⇒ صفر (لا قسمة على صفر)، و`cells` ضخم ⇒ لا انفجار (تحويل
/// `f64` إلى `usize` **يشبع** ولا يلتفّ منذ Rust 1.45). والناتج دائماً `0..=cells`.
pub(super) fn bar_filled(pct: f64, cells: usize) -> usize {
    let filled = (bar_pct(pct) / 100.0 * cells as f64).round() as usize;
    filled.min(cells)
}

/// `▰▰▰▰▰▰▱▱▱▱ 62%` — العرض ثابت [`PROGRESS_BAR_CELLS`]، **والرقم من النسبة نفسها
/// التي حُسب منها الشريط**، فلا يفترق الشكل عن الرقم.
///
/// **ولا `%` في قالبٍ نصّيّ هنا**: تُكتب محرفاً (`push('%')`) لأن حارساً بنيوياً
/// يمنع `%` في أي نصٍّ حرفيّ في هذا الملف. والسبب مقيس: كان `"… {}%"` مكتوباً
/// بيدٍ في ثلاثة مواضع، وهو بعينه عطل «الشريط لا يظهر». فالقاعدة الآن **لا يمكن
/// كتابة نسبةٍ بلا شريط**، بدل قاعدةٍ تقول «تذكّر الشريط».
pub(super) fn progress_bar_text(pct: f64) -> String {
    let pct = bar_pct(pct);
    let filled = bar_filled(pct, PROGRESS_BAR_CELLS);
    let mut s = String::with_capacity(PROGRESS_BAR_CELLS * 3 + 8);
    for i in 0..PROGRESS_BAR_CELLS {
        s.push(if i < filled { BAR_FULL } else { BAR_EMPTY });
    }
    s.push(' ');
    s.push_str(&(pct.round() as i64).to_string());
    s.push('%');
    s
}

/// نصّ حالة **التنزيل** — موضع واحد لبنائه، فلا يفترق موضعان بنصّين.
///
/// والعتبة القائمة لم تُمسّ: التحديث **في مكانه** (`edit`) عبر [`StatusMsg`]،
/// بفجوة [`EDIT_MIN_GAP`] (٣ ث) وبسقف المجموعة ([`GROUP_MSG_PER_MINUTE`]) —
/// فلا رسالة جديدة لكل نسبة.
pub(super) fn download_status_text(pct: f64) -> String {
    format!("📥 جارٍ التنزيل… {}", progress_bar_text(pct))
}

/// **اسم المرحلة كما يراه المستخدم** — مصدر واحد، فلا اسمان لمرحلة واحدة.
pub(super) fn stage_label(name: &str) -> &'static str {
    match name {
        "normalize" => "تجهيز الملف",
        "separate" => "فصل الصوت",
        "effects" => "تنقية وتحسين",
        "encode" => "ترميز الناتج",
        _ => "معالجة",
    }
}

/// **باني واحد لكل مرحلة**: الاسم + العدّاد + الشريط.
///
/// **ولماذا هذا الباني وُجد** (بلاغ المالك 2026-09-23: «فصل الصوت بدون عداد»):
/// كان نصّ المرحلة يُبنى في موضع النداء **بلا رقم**، و`pipeline.rs:798-801` ينادي
/// `stage` **قبل** `progress` في اللحظة نفسها، و[`StatusMsg::push`] يمنح نافذة
/// [`EDIT_MIN_GAP`] للكاتب **الأول** ويسقط الثاني ⇒ نصّ العدّاد لا يصل أبداً.
/// فصار للمرحلة بانيها نفسه، ولا تُعرَض مرحلة بلا رقم.
pub(super) fn process_stage_status_text(name: &str, pct: f64) -> String {
    format!("🎛️ {}… {}", stage_label(name), progress_bar_text(pct))
}

/// ونصّ حالة **المعالجة** كذلك — النسبة الواحدة تُعرض بالشكل الواحد.
pub(super) fn process_status_text(pct: f64) -> String {
    process_stage_status_text("separate", pct)
}

/// نصّ حالة **الاستلام** (ملف أرسله المستخدم) — من الشريط نفسه أيضاً.
pub(super) fn receive_status_text(pct: f64) -> String {
    format!("📥 جارٍ استلام الملف… {}", progress_bar_text(pct))
}

/// **النصّ الوحيد المسموح بلا عدّاد في مرحلة غير منتهية** — لحظةَ مخاطبة
/// `getFile` **قبل** أن يُعرَف الحجم، فلا رقم موجود ليُعرض.
///
/// و`file_size` قد يغيب من ردّ `getFile` (اختيّ في الـAPI) فتبقى الحالة هذه
/// بلا عدّاد **مُعلَنةً**، ولا يُختلق لها رقم من السقف (٢٠ م.ب): نسبةٌ من سقفٍ لا
/// من حجم تعني أن ملفاً صغيراً يبدأ عند ٥٪ ثم يقفز — رقمٌ كاذب.
pub(super) const RECEIVING_TEXT: &str = "📥 جارٍ استلام الملف…";
