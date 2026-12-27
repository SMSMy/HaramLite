use super::*;

// ── pairing (OTP) ───────────────────────────────────────────────────────────
/// Six digits: a four-digit code is guessable inside the attempt budget.
pub(super) const PAIR_DIGITS: usize = 6;
/// A pairing code that lives forever is a password nobody rotates.
pub(super) const PAIR_TTL: Duration = Duration::from_secs(600);
/// Five wrong numeric guesses burn the code — the owner regenerates it in the
/// app with one click, so guessing costs the attacker everything and us nothing.
pub(super) const PAIR_MAX_FAILS: u32 = 5;

pub(super) struct PairState {
    pub(super) code: String,
    pub(super) issued: Instant,
    pub(super) fails: u32,
}

pub(super) static PAIR: OnceLock<Mutex<Option<PairState>>> = OnceLock::new();

pub(super) fn pair_slot() -> &'static Mutex<Option<PairState>> {
    PAIR.get_or_init(|| Mutex::new(None))
}

/// رمز من **عشوائية نظام** — لا من `RandomState`.
///
/// و-٧: كان التوليد يبني بذرة من `std::collections::hash_map::RandomState`
/// ممزوجة بـSplitMix64، وتعليقُه يصرّح «Entropy with no new dependency».
/// توثيق Rust نفسه يقول إن `RandomState` مُبذَّر لمقاومة تصادم التجزئة،
/// **لا ليكون سرّاً**. الرمز محميّ فعلاً بحدّ ٥ محاولات/10 دقائق، لكن
/// الأساس يجب أن يكون صحيحاً لا «كافياً عملياً».
///
/// `getrandom` كان موجوداً أصلاً في شجرة الاعتماديات (0.3.4 عبر سلسلة
/// tauri/uuid)، فأصبح اعتمادية مباشرة: لا عائلة جديدة في `Cargo.lock`.
/// الشكل لم يتغيّر: `digits` أرقام عشرية كما كان (`PAIR_DIGITS` = ٦)،
/// والحدّ الأقصى للمحاولات كما هو.
pub(super) fn random_code(digits: usize) -> String {
    let mut out = String::with_capacity(digits);
    // بايتات نظام لا تنضب نظرياً؛ ومع ذلك لا سقوط إلى مصدر أضعف لو فشلت:
    // يتوقّف التوليد بما جمعه، والمتصل يرى الرمز كما هو (والحدّ الأمني
    // الحقيقي هو المحاولات لا الطول).
    let mut buf = [0u8; 64];
    while out.len() < digits {
        if getrandom::fill(&mut buf).is_err() {
            break;
        }
        for b in buf {
            if out.len() == digits {
                break;
            }
            // رفض ما فوق 249: 250 = 25×10، فكل رقم يأخذ 25 قيمة بالضبط ⇒
            // توزيع متساوٍ تماماً بلا انحياز modulo (كان `% 10` يمنح الأرقام
            // 0..5 احتمالاً 26/256 و6..9 احتمالاً 25/256).
            if b >= 250 {
                continue;
            }
            out.push(char::from(b'0' + (b % 10)));
        }
    }
    out
}

/// The code shown in the app's settings panel. Generated on first sight or when
/// the previous one expired.
pub fn pairing_code(force: bool) -> Value {
    // Lock order (٤.ب.٩): pair_slot BEFORE status, held across it. Both sites
    // that take this pair use this order; reversed in either one, two threads
    // can hold one lock each and wait for the other forever.
    let mut slot = pair_slot().lock().unwrap_or_else(|p| p.into_inner());
    let stale = slot
        .as_ref()
        .map(|s| s.issued.elapsed() > PAIR_TTL)
        .unwrap_or(true);
    if force || stale {
        *slot = Some(PairState {
            code: random_code(PAIR_DIGITS),
            issued: Instant::now(),
            fails: 0,
        });
    }
    let s = slot.as_ref().expect("just filled");
    let paired = status()
        .lock()
        .map(|g| g.paired_id.is_some())
        .unwrap_or(false);
    json!({
        "code": s.code,
        "expires_in_secs": PAIR_TTL.saturating_sub(s.issued.elapsed()).as_secs(),
        "fails_left": PAIR_MAX_FAILS.saturating_sub(s.fails),
        "paired": paired,
    })
}

/// Test-only: the pair slot is process-global, so a test that inspects it has
/// to be able to reset it.
#[cfg(test)]
pub(super) fn forget_pairing_code() {
    *pair_slot().lock().unwrap_or_else(|p| p.into_inner()) = None;
}

pub(super) enum PairTry {
    /// The code matched (and has now been consumed).
    Ok,
    /// A numeric guess that did not match.
    Wrong { fails_left: u32 },
    /// Not a pairing attempt at all.
    NotAnAttempt,
}

pub(super) fn check_pairing_code(text: &str) -> PairTry {
    let mut slot = pair_slot().lock().unwrap_or_else(|p| p.into_inner());
    let expired = slot
        .as_ref()
        .map(|s| s.issued.elapsed() > PAIR_TTL)
        .unwrap_or(true);
    if expired {
        *slot = None;
        return PairTry::NotAnAttempt;
    }
    let is_numeric = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    if !is_numeric {
        return PairTry::NotAnAttempt;
    }
    if slot.as_ref().map(|s| s.code == text).unwrap_or(false) {
        *slot = None; // one-shot: a used code is worthless, even if leaked
        return PairTry::Ok;
    }
    let s = slot.as_mut().expect("checked above");
    s.fails += 1;
    if s.fails >= PAIR_MAX_FAILS {
        *slot = None;
        return PairTry::Wrong { fails_left: 0 };
    }
    PairTry::Wrong {
        fails_left: PAIR_MAX_FAILS - s.fails,
    }
}

/// Persist the newly paired owner: shared state, settings.json, and the UI.
pub(super) fn complete_pairing(from_id: i64) -> Result<Settings, String> {
    use tauri::Manager;
    let app = APP.get().ok_or("التطبيق غير مهيأ")?;
    let state = app
        .try_state::<crate::AppState>()
        .ok_or("حالة التطبيق غير متاحة")?;
    let s = {
        let mut cur = state.settings.lock().unwrap_or_else(|p| p.into_inner());
        cur.telegram_user_id = from_id.to_string();
        cur.clone()
    };
    let app_data = crate::paths::data_dir();
    crate::settings::save(&app_data, &s).map_err(|e| e.to_string())?;
    if let Ok(mut st) = status().lock() {
        st.paired_id = Some(from_id);
    }
    tracing::info!(target: "telegram", "تم الاقتران بالمعرّف {from_id}");
    Ok(s)
}

pub(super) fn pairing_hint(from_id: i64) -> String {
    format!(
        "🔒 هذا البوت غير مقترن بعد.\n\
         معرّفك: {from_id}\n\n\
         لربطه: افتح البرنامج ← الإعدادات ← تيليجرام، وأرسل رمز الاقتران الظاهر هناك \
         إلى هذا البوت (أو الصق معرّفك في خانة «معرّف المستخدم المسموح»)."
    )
}

// ── ج2 (0.3.0): بوابة حفظ عنوان خادم تيليجرام المحلي — نقية للاختبار ─────────
//
// **القرار المالكي**: العنوان المحلي على loopback هو الوعد الإعلاني
// (سياسة الخصوصية تعد بخادم Bot API محلي بلا سقف 2GB للسحابة) ⇒ **تحذير +
// تأكيد صريح عند الحفظ ولا رفض**؛ وعنوان **خارجي** بلا تأكيد صريح ⇒ لا حفظ
// ولا `bot{token}` يُرسل إليه. **وقيد الأمان العام**: مخطط العنوان http/https
// حصراً — وسواهما (file: · javascript: · ws:) رفضٌ دائماً لا تأكيدَ يعبره.

/// تطبيع عنوان الخادم كما يفعله `from_settings` — **مصدر واحد** للبوابة
/// والـconfig (لا يُحكَم على نصٍّ ويُحفَظ آخر).
pub fn normalize_local_url(raw: &str) -> String {
    let local = raw.trim();
    if local.is_empty() {
        return String::new();
    }
    if local.contains("://") {
        local.trim_end_matches('/').to_string()
    } else {
        format!("http://{}", local.trim_end_matches('/'))
    }
}

/// مضيف العنوان المطبَّع (`scheme://host[:port]/…`) — نقية عبر `url::Url::parse`.
/// ترفض الشرطات المعكوسة ومحارف التحكم وبيانات الاعتماد (`@`) وأي مخطط غير http/https (`F-P1-07`).
pub(super) fn local_url_host(url: &str) -> Option<String> {
    if url.contains('\\') || url.chars().any(|c| c.is_control()) {
        return None;
    }
    let after_scheme = url.split_once("://")?.1;
    let raw_authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if raw_authority.contains('@') {
        return None;
    }
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    match parsed.host()? {
        url::Host::Domain(d) => {
            let clean = d.trim_end_matches('.').to_ascii_lowercase();
            if clean.is_empty() {
                None
            } else {
                Some(clean)
            }
        }
        url::Host::Ipv4(ip) => Some(ip.to_string()),
        url::Host::Ipv6(ip) => Some(ip.to_string()),
    }
}

/// هل المضيف loopback (الجهاز نفسه)? — `localhost` حرفياً أو `IpAddr::is_loopback()` فقط (`F-P1-07`).
/// يرفض نطاقات الخداع مثل `127.evil.com` و`localhost:80@evil.com`.
pub(super) fn is_loopback_host(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// قرار البوابة: السماح (بتحذيرٍ اختياري يُسجَّل) أو الرفض (بسببه).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalUrlGate {
    Allow { warning: Option<String> },
    Refuse(String),
}

/// **بوابة حفظ `telegram_local_url`** — تُنادى عند **تغيّر** العنوان فقط
/// (وإلا لاحتاج كل حفظٍ عَرَضيٍّ تأكيداً من جديد).
pub fn telegram_local_url_gate(raw: &str, confirmed: bool) -> LocalUrlGate {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return LocalUrlGate::Allow { warning: None };
    }
    // **المخطط يُفحص على الخام قبل التطبيع** — وإلا فـ`ftp://…` (لا يبدأ بـ
    // http) تُطبَّع `http://ftp://…` فيضيع مخططه فيُسمح به.
    let url = if trimmed.contains("://") {
        trimmed.trim_end_matches('/').to_string()
    } else {
        // عنوان بلا مخطط هو ما يكتبه الناس فعلاً ⇒ http كما يفعل from_settings.
        format!("http://{}", trimmed.trim_end_matches('/'))
    };
    // المخطط http/https حصراً (قيد الأمان العام) — لا تأكيدَ يعبر غيرهما.
    let scheme_ok = url
        .split_once("://")
        .map(|(s, _)| s == "http" || s == "https")
        .unwrap_or(false);
    if !scheme_ok {
        return LocalUrlGate::Refuse("مخطط العنوان غير مدعوم — http/https فقط".into());
    }
    let Some(host) = local_url_host(&url) else {
        return LocalUrlGate::Refuse("عنوان بلا مضيف".into());
    };
    if is_loopback_host(&host) {
        // الوعد الإعلاني: خادم محلي على جهاز المستخدم — تحذير وتأكيد، لا رفض.
        LocalUrlGate::Allow {
            warning: Some(format!(
                "خادم Bot API محلي ({url}) — التوكن يُرسل إليه ضمن جهازك"
            )),
        }
    } else if confirmed {
        LocalUrlGate::Allow {
            warning: Some(format!(
                "خادم Bot API خارجي مؤكَّد ({url}) — التوكن يُرسل إليه صراحةً بإرادة المستخدم"
            )),
        }
    } else {
        LocalUrlGate::Refuse(
            "عنوان خادم تيليجرام خارج جهازك يتطلب تأكيداً صريحاً عند الحفظ — لم يُحفَظ ولا يُرسل إليه التوكن".into(),
        )
    }
}

// ── م٤: قائمة السماح — `chat_id` + `user_id` معاً ──────────────────────────

/// مدخل سماح محفوظ. **الزوج لا العضو وحده**: من سُمح له في مجموعةٍ ليس
/// مسموحاً في غيرها — فالصلاحية للمكان وللعضو معاً، كما في التصميم §٣.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AllowPair {
    pub(super) chat_id: i64,
    pub(super) user_id: i64,
}

/// ملف قائمة السماح كما يُكتب على القرص.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct AccessFile {
    #[serde(default)]
    pub(super) v: u32,
    #[serde(default)]
    pub(super) entries: Vec<AllowPair>,
}

/// **قائمة السماح** (تصميم م٤ §٣): البوت يشغّل معالجةً على **جهاز المالك**، فلا
/// يكفي أن يكون المُرسِل في المجموعة — يلزم أن يكون مسموحاً فيها بعينه.
///
/// **والمالك مسموح دائماً** بلا مدخل: هو صاحب الجهاز، وطلبُه الإذن من نفسه عبث.
/// و`path: None` يعني «بلا حفظ» — وهو حال كل اختبار (فلا يلمس قرصاً).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AccessStore {
    pub(super) entries: HashSet<(i64, i64)>,
    pub(super) path: Option<PathBuf>,
}

impl AccessStore {
    /// تحميل من ملف — وملفٌ تالف أو غائب يعني **قائمة فارغة** لا خطأً: أساسٌ
    /// ضيّق يُصلَح بضغطة، وأساسٌ واسع لا يُستَرَدّ.
    pub(super) fn from_path(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<AccessFile>(&raw).ok())
            .map(|f| {
                f.entries
                    .into_iter()
                    .map(|e| (e.chat_id, e.user_id))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            entries,
            path: Some(path),
        }
    }

    /// الحكم الواحد: المالك دائماً، وإلا فمدخلٌ صريح لهذا الزوج.
    pub(super) fn allows(&self, chat_id: i64, user_id: i64, owner: Option<i64>) -> bool {
        if Some(user_id) == owner {
            return true;
        }
        self.entries.contains(&(chat_id, user_id))
    }

    /// يُضيف مدخلاً ويعيد `true` إن كان جديداً (فلا يُقال «أُضيف» لموجود).
    pub(super) fn allow(&mut self, chat_id: i64, user_id: i64) -> bool {
        self.entries.insert((chat_id, user_id))
    }

    /// كتابة **ذرّية** (`atomic.rs`) — القائمة تُقرأ عند كل رسالة، فملفٌ مقطوع
    /// يعني فقدان كل السماحات.
    pub(super) fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let mut entries: Vec<AllowPair> = self
            .entries
            .iter()
            .map(|(chat_id, user_id)| AllowPair {
                chat_id: *chat_id,
                user_id: *user_id,
            })
            .collect();
        entries.sort_by_key(|e| (e.chat_id, e.user_id));
        let body =
            serde_json::to_string(&AccessFile { v: 1, entries }).map_err(|e| e.to_string())?;
        crate::atomic::write_atomic_str(path, &body, "json").map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// ملف قائمة السماح في مجلد بيانات التطبيق.
pub(super) fn access_path(app_data: &Path) -> PathBuf {
    app_data.join("telegram-access.json")
}

/// **يُخاطَب البوت؟** منشن `@username` (بالكيانات إن وُجدت، وبالنصّ كذلك لأن
/// إزاحات الكيانات UTF-16 وسهلة الخطأ)، أو `text_mention` بمعرّف البوت، أو
/// **ردٌّ على رسالةٍ من البوت**.
///
/// وبلا هويةٍ معروفة (تعذّر `getMe`) تعيد `false` — لا يُدَّعى منشنٌ لم يُقرأ.
pub(super) fn mentions_bot(msg: &Value, bot: &BotIdentity) -> bool {
    if !bot.known() {
        return false;
    }
    if bot.id != 0
        && msg
            .pointer("/reply_to_message/from/id")
            .and_then(Value::as_i64)
            == Some(bot.id)
    {
        return true;
    }
    for key in ["entities", "caption_entities"] {
        for e in msg
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            match e.get("type").and_then(Value::as_str) {
                // `text_mention` يحمل معرّف البوت نفسه — فلا يُبنى على الاسم.
                Some("text_mention")
                    if e.pointer("/user/id").and_then(Value::as_i64) == Some(bot.id) =>
                {
                    return true;
                }
                Some("mention") => {
                    if let Some(t) = e.get("text").and_then(Value::as_str) {
                        if bot.username_matches(t) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let text = msg
        .get("text")
        .or_else(|| msg.get("caption"))
        .and_then(Value::as_str)
        .unwrap_or("");
    text.split_whitespace().any(|w| bot.username_matches(w))
}

impl BotIdentity {
    /// هل هذه الكلمة منشَنٌ لهذا البوت؟ يقبل `@Name` و`@Name,` وما شابه من
    /// الترقيم الملتصق (وهو شائع في نهاية جملة)، ويقارن بلا حساسية لحالة الأحرف
    /// (تلغرام لا يفرّق فيها في أسماء المستخدمين).
    pub(super) fn username_matches(&self, word: &str) -> bool {
        if self.username.is_empty() {
            return false;
        }
        let core = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '@');
        let Some(handle) = core.strip_prefix('@') else {
            return false;
        };
        !handle.is_empty() && handle.eq_ignore_ascii_case(&self.username)
    }
}

/// **أمرٌ موجَّه إلى هذا البوت**: `/kill` أو `/kill@MyBot`؛ و`/kill@OtherBot`
/// ليس لنا فلا يُقرأ (فلا يُجاب عنه بوتٌ ليس المقصود).
///
/// **ولماذا يُحتسب «مخاطَبةً»**: في مجموعةٍ بالمنشن، كتابةُ عضوٍ `/status`
/// مخاطبةٌ صريحة للبوت لا رسالةً عابرة — وتلغرام نفسه يرسل الأمر ككيان
/// `bot_command`، والعملاء تُلحق `@اسمه` تلقائياً.
pub(super) fn command_for_bot(text: &str, bot: &BotIdentity) -> bool {
    let Some(rest) = text.trim().strip_prefix('/') else {
        return false;
    };
    let head = rest.split_whitespace().next().unwrap_or("");
    let mut it = head.split('@');
    let name = it.next().unwrap_or("");
    if name.is_empty() {
        return false;
    }
    match it.next() {
        // بلا تسمية: الأمر للبوت الوحيد في المحادثة (وهو حالنا).
        None => true,
        Some(handle) => bot.username_matches(&format!("@{handle}")),
    }
}

// ── ج2 (0.3.0): تقييد `file_path` بمجلد العمل — في الحالتين بلا استثناء ──────
//
// **العلة**: المسار الذي يعيده الخادم كان يُستعمل كما وصل: السحابة تبني به
// رابط الطلب (فـ`..` أو مسار مطلق أو `file:` كان يخرج من فضاء الملفات
// الافتراضي)، والمحلي ينسخ به **أي مسار على القرص** (`std::fs::copy` بلا
// قيد) فخادمٌ مخترق أو مخطئ يسلّم ملفاً من أي مكان فيُرسَل إلى المحادثة.
// **العلاج**: المسار إمّا نسبّيّ نقيّ يُحلّ **داخل مجلد العمل**، أو مطلقٌ
// يقع تحته فعلاً — وسواهما رفضٌ دائم لا تأكيدَ يعبره.

/// المسار المقيَّد: نسبّيّ السحابة (يُبنى به رابط الطلب)، أو محليٌّ محلول
/// **داخل مجلد العمل** (يُنسَخ منه مباشرة).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfinedPath {
    CloudRelative(String),
    LocalInsideWork(PathBuf),
}

/// مكوّنات المسار ممنوع منها الصعود أو الغرابة — نقية للاختبار.
pub(super) fn path_components_escape(p: &Path) -> bool {
    p.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    })
}

pub(super) fn is_protected_stats_entry_name(name: &std::ffi::OsStr) -> bool {
    let s = name.to_string_lossy();
    s.eq_ignore_ascii_case(crate::tg_stats::STATS_DIR) || s.eq_ignore_ascii_case("stats.lock")
}

pub(super) fn path_targets_protected_stats(rel: &Path) -> bool {
    rel.components().next().is_some_and(|c| match c {
        std::path::Component::Normal(name) => is_protected_stats_entry_name(name),
        _ => false,
    })
}

pub(super) fn strip_prefix_ci(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut p_comps = path.components();
    for r_comp in root.components() {
        let p_comp = p_comps.next()?;
        let same = match (r_comp, p_comp) {
            (std::path::Component::Prefix(a), std::path::Component::Prefix(b)) => a
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
            (std::path::Component::RootDir, std::path::Component::RootDir) => true,
            (std::path::Component::Normal(a), std::path::Component::Normal(b)) => {
                if cfg!(windows) {
                    a.to_string_lossy()
                        .eq_ignore_ascii_case(&b.to_string_lossy())
                } else {
                    a == b
                }
            }
            _ => false,
        };
        if !same {
            return None;
        }
    }
    let tail: PathBuf = p_comps.collect();
    if tail.as_os_str().is_empty() {
        None
    } else {
        Some(tail)
    }
}

/// التحقق الحقيقي على القرص قبل نسخ ملف Bot API محلي: يحلّ الروابط الرمزية
/// ونقاط الوصل (`canonicalize`) ويتثبت من بقاء الهدف داخل `root` ومن كونه ملفاً
/// عادياً ليس داخل `stats` أو `stats.lock` (`F-P0-03`).
pub(super) fn verify_confined_local_file(src: &Path, root: &Path) -> Result<PathBuf, String> {
    let canon_root =
        std::fs::canonicalize(root).map_err(|_| "مجلد عمل تيليجرام المحلي غير متاح".to_string())?;
    let canon_src =
        std::fs::canonicalize(src).map_err(|_| "مسار الملف المحلي غير موجود".to_string())?;
    let tail = strip_prefix_ci(&canon_src, &canon_root).ok_or_else(|| {
        "مسار الملف المحلي يخرج عن مجلد العمل بعد حلّ الروابط — رفض دائم".to_string()
    })?;
    if path_targets_protected_stats(&tail) {
        return Err("مسار الملف يستهدف سجلّ الإحصاءات المحمي — رفض دائم".into());
    }
    if !canon_src.is_file() {
        return Err("مسار الملف المحلي غير موجود".into());
    }
    Ok(canon_src)
}

/// **تقييد `file_path` بمجلد العمل** — نقية للاختبار (`F-P0-03`).
/// `local=false` ⇒ مسار نسبّيّ السحابة: بلا مخطط وبلا جذر وبلا صعود وبلا `?`/`#`/`%`.
/// `local=true` ⇒ إمّا نسبّيّ يُحلّ تحت `work` بالبناء، أو مطلقٌ يقع تحته
/// (مقارنة المكوّنات بلا حسّ حالة الأحرف على ويندوز) وبعيداً عن `stats`/`stats.lock` — وسواهما رفض.
pub fn confine_file_path(remote: &str, local: bool, work: &Path) -> Result<ConfinedPath, String> {
    let raw = remote.trim();
    if raw.is_empty() {
        return Err("مسار الملف فارغ".into());
    }
    if raw.contains('\0') {
        return Err("مسار الملف يحمل محرف NUL — رفض دائم".into());
    }
    let p = Path::new(raw);
    if path_components_escape(p) {
        return Err("مسار الملف يحمل صعوداً بمجلد العمل — رفض دائم".into());
    }
    if !local {
        // السحابة: فضاء الملفات الافتراضي نسبّيّ حصراً — والجذر المطلق على
        // ويندوز قد لا يُعدّ "مطلقاً" لِـ`is_absolute` (بلا محرك) فالشرط صريح.
        // والشرطة المعكوسة هنا ليست فاصلاً أصلياً (روابط الطلب بمائلة أمامية).
        if raw.contains("://") {
            return Err("مسار الملف يحمل مخططاً — رفض دائم".into());
        }
        if raw.contains('\\') {
            return Err("مسار الملف يحمل فاصل ويندوز — رفض".into());
        }
        if raw.contains('?') || raw.contains('#') || raw.contains('%') {
            return Err("مسار الملف يحمل محارف تهريب رابط — رفض دائم".into());
        }
        if p.is_absolute() || raw.starts_with('/') {
            return Err("مسار الملف مطلق في مسار السحابة — رفض دائم".into());
        }
        return Ok(ConfinedPath::CloudRelative(raw.to_string()));
    }
    // المحلي: رفض أي مسار يبدأ بجذر بلا محرك (`\Windows\win.ini` أو `/etc/passwd`
    // على ويندوز حيث تعيد `Path::is_absolute` قيمة false!) وكذلك رفض محرك بلا جذر
    // (`C:relative`) والمخططات والوصول إلى `stats`/`stats.lock`.
    if raw.contains("://") {
        return Err("مسار الملف يحمل مخططاً — رفض دائم".into());
    }
    let has_prefix = p
        .components()
        .any(|c| matches!(c, std::path::Component::Prefix(_)));
    let has_root = p
        .components()
        .any(|c| matches!(c, std::path::Component::RootDir));
    if has_prefix && !p.is_absolute() {
        return Err("مسار الملف بمحرك بلا جذر — رفض دائم".into());
    }
    if !has_prefix && (has_root || raw.starts_with('/') || raw.starts_with('\\')) {
        return Err("مسار الملف جذري بلا محرك خارج مجلد العمل — رفض دائم".into());
    }
    if p.is_absolute() {
        let Some(tail) = strip_prefix_ci(p, work) else {
            return Err("مسار الملف خارج مجلد العمل — رفض دائم".into());
        };
        if path_targets_protected_stats(&tail) {
            return Err("مسار الملف يستهدف سجلّ الإحصاءات المحمي — رفض دائم".into());
        }
        return Ok(ConfinedPath::LocalInsideWork(p.to_path_buf()));
    }
    if path_targets_protected_stats(p) {
        return Err("مسار الملف يستهدف سجلّ الإحصاءات المحمي — رفض دائم".into());
    }
    let resolved = work.join(p);
    Ok(ConfinedPath::LocalInsideWork(resolved))
}
