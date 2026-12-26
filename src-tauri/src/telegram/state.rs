use super::*;

// ── runtime: one worker thread + one job thread ─────────────────────────────

pub(super) struct Job {
    pub(super) chat_id: i64,
    /// **صاحب الطلب** (م٤): مفتاح الطابور (‏FIFO لكل مستخدم) ووسم المهمّة في
    /// السِجلّ (`telegram:<chat>:<user>`) ومصادقة الضغطات — ثلاثةٌ بمصدر واحد.
    pub(super) user_id: i64,
    /// **الاسم المعروض لصاحب الطلب** (م٥): يسافر مع المهمّة إلى نهايتها، فيُكتب
    /// في سجلّ الإحصاءات **بلا قراءةٍ ثانية من الشبكة** — والاسم يتغيّر، والسجلّ
    /// مفتاحه الـID فلا يتفرّق.
    pub(super) user: String,
    pub(super) source: Source,
    pub(super) mode: Mode,
    /// رسالة المستخدم الأصلية — كل ردٍّ لهذه المهمّة يقع تحتها (م٣).
    pub(super) src_msg_id: i64,
    /// رسالة السؤال التي ضُغط زرُّها: تصير **رسالة الحالة** فتُحرَّر في مكانها
    /// (لا رسالة لكل تحديث). صفر = لا معرّف ⇒ تُنشأ رسالة ردّاً على المستخدم.
    pub(super) status_msg_id: i64,
    /// الاسم المعروض للناتج (بلا مسار).
    pub(super) file: String,
    /// صفّ `telegram-jobs` — يسافر مع المهمّة إلى نهايتها.
    pub(super) row_id: u64,
}

/// اسم المرسل كما يعرضه تلغرام: `first_name` ثم `username` ثم المعرّف الرقمي.
pub(super) fn display_user(from: &Value) -> String {
    let field = |k: &str| {
        from.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    field("first_name")
        .or_else(|| field("username"))
        .map(|v| v.chars().take(48).collect())
        .unwrap_or_else(|| {
            from.get("id")
                .and_then(Value::as_i64)
                .map(|id| id.to_string())
                .unwrap_or_else(|| "غير معروف".to_string())
        })
}

/// اسم الملف **المعروض**: بلا مسار (خصوصية) وبلا طول مفرط. يقبل اسماً قادماً من
/// الشبكة فلا يفترض شيئاً عن شكله — ويقع على الجزء الأخير من أي فاصل مسار.
pub(super) fn display_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    if base.is_empty() {
        return "ملف".to_string();
    }
    base.chars().take(64).collect()
}

// ── المعلَّق: **مدخل لكل ملف** لا لكل محادثة (م٣/١) ─────────────────────────

/// ملفٌ وصل وينتظر اختيار وضعه.
///
/// **ولماذا لكل ملف**: كان السِجلّ `HashMap<chat_id, Pending>` — مدخل واحد لكل
/// محادثة — فوصولُ ملفٍ ثانٍ قبل اختيار وضع الأول **يسحق الأول ويضيع بلا
/// رسالة** (عطل بيانات، أخطر ما في هذه الجولة). والمفتاح الآن **(المحادثة،
/// الرمز)**، والرمز يسري في أزرار الملف وحده.
pub(super) struct Pending {
    pub(super) chat_id: i64,
    /// **صاحب الملف** (م٤): أزرارُه لا تُقبل من غيره — ولا يرى غيرُه ملفاته.
    pub(super) user_id: i64,
    /// اسمه المعروض (م٥): ينتقل إلى `Job` فيصل سجلَّ الإحصاءات.
    pub(super) user: String,
    /// رمز هذا الملف: زرُّه لا يصلح لملفٍ آخر.
    pub(super) token: String,
    pub(super) source: Source,
    /// رسالة المستخدم التي جاء منها الملف.
    pub(super) src_msg_id: i64,
    /// **رسالة السؤال التي تحمل أزرار هذا الملف الآن** (م٣/إصلاح).
    ///
    /// كانت الأزرار تُرسَل ولا يُحفظ موضعها، فضغطة على سؤال **قديم** (نسخة
    /// سابقة من السؤال — يُنشئها `/mode` ولا يمحو القديمة) تُقبل ويصير
    /// معرّفها **مرجعَ الحالة** للمهمّة الجارية: تُحرَّر رسالةٌ قديمة ويبقى
    /// السؤال الحقيقي بأزراره. والحقل يربط الضغطة بسؤالها: ما لا يطابق يُردّ
    /// بصدق ولا يُحرَّر شيء. و`/mode` **ينقل** الربط إلى الرسالة الجديدة.
    ///
    /// **ولماذا خانةٌ مشتركة لا رقم** (م٤): في المجموعة يُسلَّم الإرسال إلى خيط
    /// الكاتب فلا معرّف عند الإدراج، والكاتب يكتبه في هذه الخانة. والضغطة لا
    /// تقع قبل وجود الرسالة أصلاً، فالنافذة بلا أثر.
    pub(super) ask_msg_id: IdSlot,
    /// الاسم المعروض (بلا مسار).
    pub(super) file: String,
    /// صفّ `telegram-jobs` (يُسجَّل عند الوصول).
    pub(super) row_id: u64,
    /// م٢/ج5: ختم الوصول بالمللي ثانية — عمره يُقاس منه فتُطهَّر بعد سقفها
    /// وزرُّها يُردّ بردٍ مسمّى (لا معالجةً كاذبة بعد يوم).
    pub(super) created_ms: u64,
}

/// سِجلّ المعلَّقات، مفتاحه `(chat_id, token)`.
#[derive(Default)]
pub(super) struct PendingStore {
    pub(super) by_token: HashMap<(i64, String), Pending>,
}

impl PendingStore {
    pub(super) fn count_for(&self, chat_id: i64) -> usize {
        self.by_token.keys().filter(|(c, _)| *c == chat_id).count()
    }

    /// هل تقبل هذه المحادثة ملفاً آخر؟ **حدّ أعلى صريح** لا نموّ بلا سقف.
    pub(super) fn can_accept(&self, chat_id: i64) -> bool {
        self.count_for(chat_id) < MAX_PENDING_PER_CHAT
    }

    /// يُدرج **بلا إسقاط شيء**: لا يُزيل مدخلاً قائماً أبداً. يعيد `false` عند
    /// بلوغ السقف (والمستدعي يفحص `can_accept` قبله فيقول للمستخدم صراحةً).
    pub(super) fn insert(&mut self, p: Pending) -> bool {
        if !self.can_accept(p.chat_id) {
            return false;
        }
        self.by_token.insert((p.chat_id, p.token.clone()), p);
        true
    }

    /// يأخذ معلَّقاً **بعينه** بالرمز — فلا يُلغي اختيارُ ملفٍ ملفاً آخر.
    pub(super) fn take(&mut self, chat_id: i64, token: &str) -> Option<Pending> {
        self.by_token.remove(&(chat_id, token.to_string()))
    }

    /// معلَّقٌ بعينه بلا سحبه (للقراءة قبل الحكم — فلا يُفقد معلَّقٌ برفض ضغطة).
    pub(super) fn get(&self, chat_id: i64, token: &str) -> Option<&Pending> {
        self.by_token.get(&(chat_id, token.to_string()))
    }

    /// **ينقل ربط المعلَّق إلى رسالة السؤال الجديدة** (`/mode` يعيد الأزرار في
    /// رسالة جديدة ولا يمحو القديمة) — فالرسالة الحيّة هي الأحدث وحدها.
    pub(super) fn set_ask_msg(&mut self, chat_id: i64, token: &str, ask_msg_id: IdSlot) {
        if let Some(p) = self.by_token.get_mut(&(chat_id, token.to_string())) {
            p.ask_msg_id = ask_msg_id;
        }
    }

    /// معلَّقات **مستخدمٍ بعينه** في محادثةٍ بترتيب الوصول (م٤).
    ///
    /// **ولماذا ليس لكل المحادثة**: في مجموعة، `/mode` بلا هذا الفصل يعرض
    /// لصاحب الطلب أزرارَ ملفات **غيره** — تسريبٌ بين الأعضاء وضغطةٌ تُشغّل
    /// ملفاً ليس له.
    pub(super) fn for_user(&self, chat_id: i64, user_id: i64) -> Vec<&Pending> {
        let mut v: Vec<&Pending> = self
            .by_token
            .values()
            .filter(|p| p.chat_id == chat_id && p.user_id == user_id)
            .collect();
        v.sort_by_key(|p| p.row_id);
        v
    }

    /// عدد المعلَّقات كلها — للاختبار (لا يقرؤه مسار المنتج).
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_token.len()
    }
}

// ── سؤال التجاوز (م٣/٤): ناتجٌ فوق السقف ينتظر قرار صاحبه ───────────────────

/// ناتج تجاوز سقف الإرسال. **يُسأل كل مرّة** ولا يُحفظ جواب (قرار المالك)،
/// و`asked` وحدها تحدّد الصلاحية — فلا ذاكرة لاختيار سابق في أي حقل.
#[derive(Debug, Clone)]
pub(super) struct Oversize {
    pub(super) chat_id: i64,
    /// **صاحب الناتج** (م٤): ضغطةٌ من غيره تُرفض ولا تستهلك السؤال — فالناتج
    /// يُرسَل إلى صاحبه، ومن ضغط زرَّ غيره كان سيُرسل ناتجَ غيره إليه.
    pub(super) user_id: i64,
    /// اسمه المعروض (م٥): يُكتب في سجلّ الإحصاءات لحظة تسليم المضغوط.
    pub(super) user: String,
    /// رسالة السؤال — **مفتاح المدخل**، وتُحرَّر بالنتيجة.
    pub(super) msg_id: i64,
    /// رسالة المستخدم الأصلية (الردّ يقع تحتها).
    pub(super) src_msg_id: i64,
    /// الناتج في **مجلد النتائج** — لا وسيطاً في مجلد مؤقّت يُمحى (وإلا صار
    /// السؤال يشير إلى ملفٍ محذوف). ولا يُحذف أبداً.
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) duration_secs: f64,
    pub(super) has_video: bool,
    /// ارتفاع الصورة — يُقصّ إليه عند الضغط فلا نُكبّر صورةً صغيرة.
    pub(super) height: Option<u32>,
    pub(super) file: String,
    pub(super) asked: Instant,
}

/// أسئلة التجاوز المفتوحة، مفتاحها `(chat_id, msg_id)` — فسؤالان في محادثة
/// واحدة لا يسحق أحدهما الآخر (سؤال الجاسوس ٦).
#[derive(Default)]
pub(super) struct OversizeStore {
    pub(super) by_msg: HashMap<(i64, i64), Oversize>,
}

impl OversizeStore {
    /// يُدخل سؤالاً معيّناً ويُبطل إن غزا الحدّ الأقصى `MAX_OVERSIZE_ENTRIES` (`F-P1-23`).
    pub(super) fn insert(&mut self, o: Oversize) {
        let key = (o.chat_id, o.msg_id);
        if !self.by_msg.contains_key(&key) && self.by_msg.len() >= MAX_OVERSIZE_ENTRIES {
            if let Some(oldest) = self
                .by_msg
                .iter()
                .min_by_key(|(_, entry)| entry.asked)
                .map(|(k, _)| *k)
            {
                self.by_msg.remove(&oldest);
            }
        }
        self.by_msg.insert(key, o);
    }

    pub(super) fn get(&self, chat_id: i64, msg_id: i64) -> Option<&Oversize> {
        self.by_msg.get(&(chat_id, msg_id))
    }

    pub(super) fn take(&mut self, chat_id: i64, msg_id: i64) -> Option<Oversize> {
        self.by_msg.remove(&(chat_id, msg_id))
    }

    pub(super) fn count_for(&self, chat_id: i64) -> usize {
        self.by_msg.keys().filter(|(c, _)| *c == chat_id).count()
    }

    /// عدد الأسئلة كلها — للاختبار (لا يقرؤه مسار المنتج).
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_msg.len()
    }

    /// يُزيل ما انتهت مدّته **ويعيده** ليعلم صاحبه — لا إسقاط صامت. و`now`
    /// معاملٌ لا `Instant::now()` داخلياً، فيُقاس انتهاء المدة بلا انتظار حقيقي.
    pub(super) fn purge_expired(&mut self, now: Instant) -> Vec<Oversize> {
        let (dead, live): (Vec<_>, Vec<_>) = self
            .by_msg
            .drain()
            .partition(|(_, o)| now.saturating_duration_since(o.asked) >= OVERSIZE_TTL);
        self.by_msg = live.into_iter().collect();
        dead.into_iter().map(|(_, o)| o).collect()
    }
}

// ── عدّاد الطابور الفعلي (لا تقدير) ─────────────────────────────────────────

/// مهامّ قُبلت ولم يدخل تنفيذها بعد (عمق قناة المهامّ).
pub(super) static QUEUE_DEPTH: AtomicUsize = AtomicUsize::new(0);
/// مهامّ دخلت `run_job` ولم تنتهِ — تشمل نافذة «التجهيز» التي لا تكون فيها
/// المهمّة في القناة ولا في سِجلّ الفتحات، فبغيرها يَعُدّ الطابور نفسه ناقصاً.
pub(super) static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// تنقيص **مشبع**: لا يلتفّ العدّاد إلى `usize::MAX` لو نقص أكثر مما زِيد
/// (يقع عند إعادة تشغيل العامل ومهمّة قديمة ما زالت تنقص).
pub(super) fn dec(counter: &AtomicUsize) {
    let _ = counter.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
        Some(v.saturating_sub(1))
    });
}

/// عدد مهامّ تلغرام التي تسبق مهمّةً جديدة **الآن**: الجارية + المنتظرة.
/// رقمٌ من عدّادين حقيقيّين، لا تخمين.
pub(super) fn jobs_ahead() -> u32 {
    let inflight = IN_FLIGHT.load(Ordering::SeqCst) as u32;
    let queued = QUEUE_DEPTH.load(Ordering::SeqCst) as u32;
    inflight.saturating_add(queued)
}

/// مهمّة دخلت التنفيذ — تُحسب «جارية» من أول سطر إلى آخر مخرج (`Drop`).
pub(super) struct InFlightGuard;

impl InFlightGuard {
    pub(super) fn enter() -> Self {
        IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        dec(&IN_FLIGHT);
    }
}

// ── `telegram-jobs`: ما تعرضه الواجهة (عقد مُجمَّد) ──────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JobState {
    Queued,
    Running,
    Done,
    Failed,
}

impl JobState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Done => "done",
            JobState::Failed => "failed",
        }
    }
}

/// صفّ مهمّة — **بلا مسار ملف** (الخصوصية: الاسم المعروض وحده).
#[derive(Debug, Clone)]
pub(super) struct TgJobRow {
    pub(super) id: u64,
    pub(super) chat_id: i64,
    pub(super) user: String,
    pub(super) file: String,
    pub(super) state: JobState,
    pub(super) pct: Option<f64>,
}

pub(super) static TG_JOBS: OnceLock<Mutex<Vec<TgJobRow>>> = OnceLock::new();
pub(super) static TG_JOB_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn tg_jobs() -> &'static Mutex<Vec<TgJobRow>> {
    TG_JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

/// حمولة `telegram-jobs` من صفوفٍ بعينها — **نقيّة**، فتُقاس بلا تطبيق ولا شبكة.
///
/// **العقد**: مصفوفة مرتّبة بترتيب الوصول؛ ولكل صفّ `chat_id` و`user` و`file`
/// (اسم معروض بلا مسار) و`state` (`queued|running|done|failed`) و`position`
/// (‏1 = أول المصفوفة، وهو **التالي أو الجاري**) و`total` (طول المصفوفة) و`pct`
/// (‏`null` قبل البدء). والصفّ المنتهي **يُبَثّ مرّة واحدة** بحالته النهائية ثم
/// يُزال — فترى الواجهة `done`/`failed` مرةً ولا يبقى سطرٌ ميت.
pub(super) fn jobs_payload(rows: &[TgJobRow]) -> Value {
    let total = rows.len() as u32;
    Value::Array(
        rows.iter()
            .enumerate()
            .map(|(i, r)| {
                json!({
                    "chat_id": r.chat_id,
                    "user": r.user,
                    "file": r.file,
                    "state": r.state.as_str(),
                    "position": (i as u32) + 1,
                    "total": total,
                    "pct": r.pct,
                })
            })
            .collect(),
    )
}

/// يُبَثّ عند **كل تغيّر فعلي** (وصول · بدء · تقدّم · انتهاء) — لا استطلاعاً
/// دورياً. وبلا تطبيق (اختبارات) لا يفعل شيئاً ولا يفشل.
pub(super) fn emit_jobs() {
    let Some(app) = APP.get() else { return };
    use tauri::Emitter;
    let payload = {
        let rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
        jobs_payload(&rows)
    };
    let _ = app.emit("telegram-jobs", payload);
}

/// يُسجّل صفّاً عند وصول الملف ويعيد معرّفه (يسافر مع المهمّة حتى نهايتها).
pub(super) fn jobs_arrived(chat_id: i64, user: &str, file: &str) -> u64 {
    let id = TG_JOB_SEQ.fetch_add(1, Ordering::SeqCst);
    {
        let mut rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
        rows.push(TgJobRow {
            id,
            chat_id,
            user: user.to_string(),
            file: file.to_string(),
            state: JobState::Queued,
            pct: None,
        });
    }
    emit_jobs();
    id
}

pub(super) fn jobs_started(id: u64) {
    {
        let mut rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
            r.state = JobState::Running;
            r.pct = Some(0.0);
        }
    }
    emit_jobs();
}

/// تقريب النسبة إلى عُشر في المئة — **تغيّرٌ فعلي لا ضجيج فواصل عشرية**، وإلا
/// بُثّ الحدث آلاف المرّات على مهمّة واحدة.
pub(super) fn round_pct(pct: f64) -> f64 {
    (pct.clamp(0.0, 100.0) * 10.0).round() / 10.0
}

/// تقدّم بنسبة مئوية. **ولا يُبَثّ ضجيج الفواصل**: عتبة ٠٫١٪ تغيّرٌ فعلي.
pub(super) fn jobs_progress(id: u64, pct: f64) {
    let rounded = round_pct(pct);
    let changed = {
        let mut rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
        match rows.iter_mut().find(|r| r.id == id) {
            Some(r) if r.pct != Some(rounded) => {
                r.pct = Some(rounded);
                true
            }
            _ => false,
        }
    };
    if changed {
        emit_jobs();
    }
}

/// يُبَثّ الصفّ بحالته النهائية **ثم يُزال**.
pub(super) fn jobs_finished(id: u64, ok: bool) {
    {
        let mut rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
            r.state = if ok { JobState::Done } else { JobState::Failed };
            if ok {
                r.pct = Some(100.0);
            }
        }
    }
    emit_jobs();
    tg_jobs()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .retain(|r| r.id != id);
}

/// يُنهي صفّ المهمّة على **كل** مخرج (`Drop` يعمل عند النجاح والخطأ والذعر).
/// والافتراض `failed` حتى يُقال `ok()` صراحةً — فلا تُعلَن نجاةٌ لم تُثبَت.
pub(super) struct JobRowGuard {
    pub(super) id: u64,
    pub(super) ok: bool,
}

impl JobRowGuard {
    pub(super) fn ok(&mut self) {
        self.ok = true;
    }
}

impl Drop for JobRowGuard {
    fn drop(&mut self) {
        jobs_finished(self.id, self.ok);
    }
}

/// حالة خيط التحديثات وحدها: ما ينتظر اختيار الوضع، ومن أُخبر بالاقتران.
/// (وسِجلّ أسئلة التجاوز **مشترك** مع خيط المهامّ: السؤال يُطرح هناك ويُجاب هنا.)
/// سقف خريطتي `OversizeStore` و`PollState` (`F-P1-23`, `F-P2-20`).
pub const MAX_OVERSIZE_ENTRIES: usize = 128;
pub(super) const POLL_SET_CAP: usize = 2048;

#[derive(Default)]
pub(super) struct PollState {
    pub(super) pending: PendingStore,
    pub(super) hinted: HashSet<i64>,
    /// هوية البوت من `getMe` (م٤): بها وحدها يُعرَف المنشن والردّ على رسالته.
    pub(super) identity: BotIdentity,
    /// **قائمة السماح** (م٤): `(chat_id, user_id)` — الافتراضيّ فارغة، والحفظ
    /// في مجلد بيانات التطبيق (يُبنى في [`spawn_poll_thread`]).
    pub(super) access: AccessStore,
    /// طلبات الموافقة المفتوحة (الوضع الموسَّع): تُعرَض في خاصّ المالك ولا
    /// تُعالَج قبل ضغطته.
    pub(super) approvals: ApprovalStore,
    /// محادثات ثُبّتت فيها رسالة التعريف — **مرة واحدة لكل محادثة** (ت٩).
    pub(super) pinned: HashSet<i64>,
    /// من أُخبر مرّةً أنه غير مسموح: «رسالة **واحدة** موجزة» حرفاً لا سيلاً.
    pub(super) notified: HashSet<(i64, i64)>,
    /// هل نجح تسجيل أوامر المالك في محادثته الخاصة؟ (يُعاد عند أول رسالة من المالك إن فشل قبل /start.)
    pub(super) commands_registered: bool,
}

/// يطهّر `hinted`/`pinned`/`notified` إن بلغ السقف (`F-P2-20`) حتى لا تنمو
/// الخرائط بلا حد في المجموعات النشطة.
pub(super) fn bounded_insert<T: std::hash::Hash + Eq>(set: &mut HashSet<T>, item: T) -> bool {
    if set.len() >= POLL_SET_CAP {
        set.clear();
    }
    set.insert(item)
}

// ── م٤: طلبات الموافقة (الوضع الموسَّع) ────────────────────────────────────

/// طلبُ عضوٍ في مجموعة ينتظر قرار المالك. **يُحفظ كاملاً** (المصدر والرسالة
/// والاسم) لأن الموافقة تُنفِّذ الطلب بعدها — فبلا المصدر تصير الموافقة وعداً
/// بلا فعل.
#[derive(Debug, Clone)]
pub(super) struct Approval {
    pub(super) chat_id: i64,
    pub(super) user_id: i64,
    pub(super) user: String,
    pub(super) source: Source,
    pub(super) src_msg_id: i64,
    pub(super) file: String,
    /// رسالة البطاقة في خاصّ المالك — تُحرَّر بالقرار فلا يبقى زرٌّ منتهٍ.
    pub(super) card_msg_id: i64,
    /// م٢/ج5: ختم إنشاء البطاقة — تجاوز العمر يُطهِّرها ويردّ على ضغطتها
    /// بردٍ مسمّى (لا قراراً كاذباً بعد يوم).
    pub(super) created_ms: u64,
}

/// حدّ أعلى **صريح** لطلبات الموافقة في المحادثة الواحدة — فلا يملأ عضوٌ
/// خاصَّ المالك ببطاقاتٍ لا تنتهي (نفس مبدأ `MAX_PENDING_PER_CHAT`).
pub const MAX_APPROVALS_PER_CHAT: usize = 10;

#[derive(Default)]
pub(super) struct ApprovalStore {
    pub(super) by_token: HashMap<String, Approval>,
}

impl ApprovalStore {
    pub(super) fn count_for(&self, chat_id: i64) -> usize {
        self.by_token
            .values()
            .filter(|a| a.chat_id == chat_id)
            .count()
    }

    /// يُدرج بلا إسقاط شيء، ويعيد `false` عند بلوغ السقف (فيُقال للمستخدم).
    pub(super) fn insert(&mut self, token: String, a: Approval) -> bool {
        if self.count_for(a.chat_id) >= MAX_APPROVALS_PER_CHAT {
            return false;
        }
        self.by_token.insert(token, a);
        true
    }

    pub(super) fn get(&self, token: &str) -> Option<&Approval> {
        self.by_token.get(token)
    }

    pub(super) fn take(&mut self, token: &str) -> Option<Approval> {
        self.by_token.remove(token)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_token.len()
    }
}

/// نصّ تجميد البطاقة المنتهية (ج5) — يُلحق بنصّ الطلب فوقه، واللوحة تُنزَل.
pub(super) const EXPIRED_CARD_FREEZE: &str = "⏱️ انتهت صلاحية هذا الطلب (٢٤ ساعة) — أعد الإرسال.";

/// أزرار بطاقة الموافقة: `apv:<yes|always|no>:<token>`.
pub(super) fn approval_keyboard(token: &str) -> Value {
    json!({
        "inline_keyboard": [[
            { "text": "✅ اسمح", "callback_data": format!("apv:yes:{token}") },
            { "text": "❌ ارفض", "callback_data": format!("apv:no:{token}") },
            { "text": "♾️ اسمح دائماً", "callback_data": format!("apv:always:{token}") },
        ]]
    })
}

/// قراءة زرّ الموافقة: `(القرار، الرمز)`.
pub(super) fn parse_approval_button(data: &str) -> Option<(&'static str, String)> {
    let rest = data.strip_prefix("apv:")?;
    let (verdict, token) = rest.split_once(':')?;
    let verdict = match verdict {
        "yes" => "yes",
        "no" => "no",
        "always" => "always",
        _ => return None,
    };
    if token.is_empty() {
        return None;
    }
    Some((verdict, token.to_string()))
}

/// نصّ بطاقة الموافقة في خاصّ المالك.
pub(super) fn approval_text(a: &Approval) -> String {
    format!(
        "🔗 طلب من {} ({})\n📎 {}\n\nلا معالجة قبل ضغطتك.",
        a.user, a.user_id, a.file
    )
}

/// يُرسل بطاقة الموافقة إلى **خاصّ المالك** ويسجّلها. ويعيد `false` إن تعذّر
/// إبلاغ المالك — فيُقال ذلك في المجموعة بدل صمتٍ يبدو عطلاً.
pub(super) fn send_approval(cfg: &TgConfig, poll: &mut PollState, mut a: Approval) -> bool {
    let Some(owner) = cfg.owner_id else {
        return false;
    };
    if poll.approvals.count_for(a.chat_id) >= MAX_APPROVALS_PER_CHAT {
        return false;
    }
    let text = approval_text(&a);
    let mut token = new_request_token();
    if poll.approvals.get(&token).is_some() {
        token.push('x');
    }
    let Ok(msg_id) = send_message(cfg, owner, &text, Some(approval_keyboard(&token)), None) else {
        return false;
    };
    a.card_msg_id = msg_id;
    tracing::info!(target: "telegram", "طلب موافقة من {} في {} (رسالة {msg_id})", a.user_id, a.chat_id);
    poll.approvals.insert(token, a)
}

/// صفوف مهامّ محادثةٍ بعينها — للاختبار فقط (لا يقرؤها مسار المنتج).
#[cfg(test)]
pub(super) fn tg_job_states_for_test(chat_id: i64) -> Vec<(String, Option<f64>)> {
    tg_jobs()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|r| r.chat_id == chat_id)
        .map(|r| (r.state.as_str().to_string(), r.pct))
        .collect()
}

/// صفوف محادثةٍ بعينها كحمولة كاملة — للاختبار فقط.
#[cfg(test)]
pub(super) fn tg_job_rows_for_test(chat_id: i64) -> Vec<Value> {
    let rows = tg_jobs().lock().unwrap_or_else(|p| p.into_inner());
    let mine: Vec<TgJobRow> = rows
        .iter()
        .filter(|r| r.chat_id == chat_id)
        .cloned()
        .collect();
    jobs_payload(&mine).as_array().cloned().unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Status {
    pub(super) running: bool,
    pub(super) last_error: String,
    pub(super) last_activity: String,
    pub(super) processed: u64,
    pub(super) queue: usize,
    pub(super) paired_id: Option<i64>,
    /// م٥: **آخر خطأ** في ضبط الهوية/الأوامر — يُعرَض بنصّه بدل فشلٍ صامت
    /// (ت١١). أمّا «مُطبَّق أم لا» فيُقرأ من القرص عند كل طلب، فليس صورةً
    /// مخبَّأة تقدم (عطل ٤).
    pub(super) identity_error: String,
}

pub(super) struct Runtime {
    pub(super) cfg: Arc<std::sync::RwLock<TgConfig>>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) poll_done: Arc<(Mutex<bool>, Condvar)>,
    pub(super) queue: Option<Arc<JobQueue>>,
}

pub(super) fn read_shared_cfg(shared: &Arc<std::sync::RwLock<TgConfig>>) -> TgConfig {
    shared.read().unwrap_or_else(|p| p.into_inner()).clone()
}

pub(super) struct PollDoneGuard {
    pub(super) done: Arc<(Mutex<bool>, Condvar)>,
}

impl Drop for PollDoneGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.done;
        if let Ok(mut finished) = lock.lock() {
            *finished = true;
            cvar.notify_all();
        }
    }
}

pub fn notify_limit_changed() {
    let guard = handle().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(rt) = guard.as_ref() {
        if let Some(q) = &rt.queue {
            q.ready.notify_all();
        }
    }
}

pub(super) static HANDLE: OnceLock<Mutex<Option<Runtime>>> = OnceLock::new();
pub(super) static STATUS: OnceLock<Mutex<Status>> = OnceLock::new();
pub(super) static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

pub(super) fn handle() -> &'static Mutex<Option<Runtime>> {
    HANDLE.get_or_init(|| Mutex::new(None))
}
pub(super) fn status() -> &'static Mutex<Status> {
    STATUS.get_or_init(|| Mutex::new(Status::default()))
}

pub fn init(app: tauri::AppHandle) {
    let _ = APP.set(app);
}

pub(super) fn set_error(e: impl Into<String>) {
    if let Ok(mut s) = status().lock() {
        s.last_error = e.into();
    }
}

pub(super) fn set_activity(a: impl Into<String>) {
    if let Ok(mut s) = status().lock() {
        s.last_activity = a.into();
    }
}

/// Live status for the settings panel — ground truth is the worker itself.
pub fn status_json() -> Value {
    // Lock order (٤.ب.٩): pair_slot BEFORE status — the same order
    // `pairing_code` uses. This site used to take them the other way round.
    let slot = pair_slot().lock().unwrap_or_else(|p| p.into_inner());
    let code_active = slot
        .as_ref()
        .map(|c| c.issued.elapsed() <= PAIR_TTL)
        .unwrap_or(false);
    // **صورةٌ ثم إسقاط القفل**: `identity_now()` يأخذ قفل `Status` بنفسه، فلو
    // بقي مأخوذاً هنا لصار **جموداً على النفس** (‏`Mutex` غير تراكبي) — وقد
    // وقع فعلاً عند أول تشغيل لهذا الفحص (علق الاختبار حتى المهلة).
    let (running, last_error, last_activity, processed, queue, paired_id) = {
        let s = status().lock().unwrap_or_else(|p| p.into_inner());
        (
            s.running,
            s.last_error.clone(),
            s.last_activity.clone(),
            s.processed,
            s.queue,
            s.paired_id,
        )
    };
    json!({
        "running": running,
        "last_error": last_error,
        "last_activity": last_activity,
        "processed": processed,
        "queue": queue,
        "paired_id": paired_id,
        "pairing_code_active": code_active,
        "local_server_hint": LOCAL_SERVER_HINT,
        "cloud_send_max_mb": CLOUD_SEND_MAX_BYTES / (1024 * 1024),
        "cloud_download_max_mb": CLOUD_DOWNLOAD_MAX_BYTES / (1024 * 1024),
        // م٥: هوية البوت — **تُقرأ من القرص عند كل طلب** (عطل ٤: كانت صورةً
        // مخبَّأة في `Status` فلا تتحرّك حتى نداء `apply_settings`)، ومعها
        // مقابلةٌ بالخادم تُطلَق في الخلف إن قدمت (عطل ٣).
        "identity": identity_now(),
    })
}

/// حالة الهوية كما تُعرَض الآن: قراءةٌ طازجة من القرص + إطلاق مقابلةٍ بالخادم
/// **إن قدمت** (بلا حجب: الخيط يُطلَق ويُنسى، والنتيجة تظهر في الطلب التالي).
pub(super) fn identity_now() -> Value {
    let data = crate::paths::data_dir();
    let st = load_identity_state(&data).unwrap_or_default();
    let error = status()
        .lock()
        .map(|s| s.identity_error.clone())
        .unwrap_or_default();
    if let Some(cfg) = live_cfg() {
        spawn_identity_verify_if_stale(&cfg, &data);
    }
    identity_payload(&st, false, &error)
}

/// حمولة هوية البوت كما تُعرَض في الواجهة — **بأسماء دقيقة** (عطلان ٣ و٥):
///
/// * `applied` = **ما فعلناه** (راية القرص). ليست «الاسم مطابق الآن»؛
/// * `name` = الاسم كما **قاله الخادم** آخر مرّة، وإلا فالهدف إن كنّا طبّقنا
///   (فنحن نعلم ما ضبطناه) وإلا فالاسم السابق. ولا يُخلط الهدفُ بالحيّ؛
/// * `target_name` = ما تُطبِّقه الضغطة («HaramLite») — مفصولاً عن `name`؛
/// * `matches` = هل الاسم الحيّ هو هدفنا؟ (`null` = لم تُقابَل بعد)؛
/// * `verified_secs_ago` = عُمر المقابلة بالثواني (`null` = لا مقابلة)؛
/// * `photo_applied` = هل صورتنا مرفوعة (يفترق عن `applied` عند فشلٍ جزئي).
pub(super) fn identity_payload(st: &BotIdentityState, changed: bool, error: &str) -> Value {
    let verified = st.checked_ms > 0;
    let name = if !st.server_name.is_empty() {
        st.server_name.clone()
    } else if st.applied {
        BOT_DISPLAY_NAME.to_string()
    } else {
        st.previous_name.clone()
    };
    let matches = if verified {
        Some(st.server_name.trim() == BOT_DISPLAY_NAME)
    } else {
        None
    };
    let age = if verified {
        Some((epoch_ms().saturating_sub(st.checked_ms) / 1000) as u64)
    } else {
        None
    };
    json!({
        "applied": st.applied,
        "photo_applied": st.photo_applied,
        "name": name,
        "target_name": BOT_DISPLAY_NAME,
        "previous_name": st.previous_name,
        "matches": matches,
        "verified_secs_ago": age,
        "changed": changed,
        "error": error,
    })
}

/// م٥: «اضبط الأوامر» من الواجهة — نداءٌ صريح بنتيجة صريحة.
pub fn set_commands_now() -> Result<Value, BotSetupError> {
    let cfg =
        configured_cfg().ok_or_else(|| BotSetupError::NotConfigured("لا توكن للبوت".into()))?;
    let n = apply_bot_commands(&cfg)?;
    if let Ok(mut st) = status().lock() {
        st.identity_error.clear();
    }
    Ok(json!({ "commands": n, "scope_chat": cfg.owner_id }))
}

/// الإعداد الحيّ للبوت (توكن + مالك) من العامل القائم — ومصدره الإعدادات إن
/// كان العامل متوقفاً: ندوّن بوضوح أن `live_cfg` للنواه العاملة، و`configured_cfg`
/// للأوامر الصريحة من الواجهة (تستطيع ضبط التوكن/الأوامر قبل إقلاع العامل).
pub(super) fn live_cfg() -> Option<TgConfig> {
    let cfg = handle()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|rt| read_shared_cfg(&rt.cfg))?;
    cfg.usable().then_some(cfg)
}

pub(super) fn configured_cfg() -> Option<TgConfig> {
    if let Some(cfg) = live_cfg() {
        return Some(cfg);
    }
    let s = crate::settings::load(&crate::paths::data_dir());
    let cfg = TgConfig::from_settings(&s);
    cfg.usable().then_some(cfg)
}

/// Start/stop/restart the worker to match the settings. Called from
/// `set_settings` next to the watch-folder service.
pub fn apply_settings(s: &Settings) {
    let want = TgConfig::from_settings(s);
    let enabled = s.telegram_enabled && want.usable();
    // م٥: هوية البوت تتبع الإعداد **بالمزامنة لا بالتخمين** (‏`m5-brief` §٢-الواجهة ١):
    // والتطبيق/العكس يقع **مرة واحدة عند اختلاف المطلوب عن الواقع** — في خيطٍ
    // مستقل لأن النداء شبكي ولا يجوز أن يحجب مسار حفظ الإعدادات.
    // (**ولا قراءةَ حالةٍ هنا**: الواجهة تقرأها من `telegram_status` عند كل
    // طلب مباشرةً من القرص، فلا صورة مخبَّأة تحتاج تحديثاً.)
    if enabled {
        let cfg = want.clone();
        let wanted = s.telegram_bot_identity;
        let data = crate::paths::data_dir();
        // `photo_applied` جزءٌ من «هل هناك أثر لنا؟»: تطبيقٌ فشل نصفه يترك
        // صورةً بلا اسم، وإلغاءُ المربّع يجب أن يُزيلها (عطل ٦).
        let st = load_identity_state(&data).unwrap_or_default();
        if identity_needs_call_for(&st, wanted, &bot_id_of_token(&want.token)) {
            let _ = std::thread::Builder::new()
                .name("tg-identity".into())
                .spawn(move || match sync_bot_identity(&cfg, &data, wanted) {
                    Some(Ok(o)) => {
                        if let Ok(mut st) = status().lock() {
                            st.identity_error.clear();
                        }
                        tracing::info!(
                            target: "telegram",
                            "هوية البوت: {} (الاسم {})",
                            if o.applied { "طُبِّقت" } else { "عُكست" },
                            o.name
                        );
                    }
                    Some(Err(e)) => {
                        // **الفشل يُعلَن** ولا يُسكَت عنه: يُحفظ نصّه، والحالة
                        // تُقرأ من القرص عند العرض (لا ادّعاء نجاح).
                        if let Ok(mut st) = status().lock() {
                            st.identity_error = e.to_string();
                        }
                        tracing::warn!(target: "telegram", "تعذّر ضبط هوية البوت: {e}");
                    }
                    None => {}
                });
        }
    }
    let mut guard = handle().lock().unwrap_or_else(|p| p.into_inner());
    let mut old_poll_done: Option<Arc<(Mutex<bool>, Condvar)>> = None;
    if let Some(rt) = guard.as_ref() {
        let same = read_shared_cfg(&rt.cfg) == want;
        if same && enabled {
            return; // nothing moved — never bounce a healthy worker
        }
        rt.stop.store(true, Ordering::SeqCst);
        old_poll_done = Some(rt.poll_done.clone());
    }
    *guard = None;
    drop(guard);
    if let Some(done) = old_poll_done {
        let (lock, cvar) = &*done;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut finished = lock.lock().unwrap_or_else(|p| p.into_inner());
        while !*finished {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let (g, _) = cvar
                .wait_timeout(finished, rem)
                .unwrap_or_else(|p| p.into_inner());
            finished = g;
        }
    }
    if !enabled {
        if let Ok(mut st) = status().lock() {
            st.running = false;
        }
        tracing::info!(target: "telegram", "بوت تيليجرام متوقف");
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let shared_cfg = Arc::new(std::sync::RwLock::new(want.clone()));
    let poll_done = Arc::new((Mutex::new(false), Condvar::new()));
    // عدّاد القناة يبدأ من صفر مع قناة جديدة: ما كان في القناة القديمة لن يُنفَّذ
    // أبداً، فإبقاء عدّه يجعل «دورك» رقماً عن مهامّ لا وجود لها. أما `IN_FLIGHT`
    // **فلا يُصفَّر**: مهمّة قديمة ما زالت تعمل تبقى محسوبة حتى تنتهي فعلاً.
    QUEUE_DEPTH.store(0, Ordering::SeqCst);
    let queue = Arc::new(JobQueue::new_dynamic());
    {
        let mut guard = handle().lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(Runtime {
            cfg: shared_cfg.clone(),
            stop: stop.clone(),
            poll_done: poll_done.clone(),
            queue: Some(queue.clone()),
        });
    }
    {
        let mut st = status().lock().unwrap_or_else(|p| p.into_inner());
        st.running = true;
        st.last_error.clear();
        st.paired_id = want.owner_id;
        st.queue = 0;
    }
    tracing::info!(
        target: "telegram",
        "بوت تيليجرام يعمل{} ({})",
        if want.is_local() { " عبر خادم محلي" } else { "" },
        if want.owner_id.is_some() { "مقترن" } else { "وضع الاقتران" }
    );
    let oversize = Arc::new(Mutex::new(OversizeStore::default()));
    let (tx, rx) = mpsc::channel::<Job>();
    // **وخيط الكاتب** يقوم مع العامل: الإرسال في المجموعة لا يقع على خيط
    // الاستطلاع ولا على خيوط المهامّ.
    ensure_send_writer();
    spawn_job_thread(
        shared_cfg.clone(),
        stop.clone(),
        rx,
        oversize.clone(),
        queue,
    );
    spawn_poll_thread(shared_cfg, stop, tx, oversize, poll_done);
}

/// هوية البوت من `getMe`. الفشل ليس كارثة: تُعاد هوية فارغة و`known()` تكذب
/// على أحد — والمنشن لا يُدَّعى بلا اسم.
pub(super) fn fetch_identity(cfg: &TgConfig) -> BotIdentity {
    match call(cfg, "getMe", &json!({}), Duration::from_secs(20)) {
        Ok(v) => BotIdentity {
            id: v.get("id").and_then(Value::as_i64).unwrap_or(0),
            username: v
                .get("username")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_start_matches('@')
                .to_string(),
        },
        Err(e) => {
            tracing::warn!(target: "telegram", "getMe فشل: {e}");
            BotIdentity::default()
        }
    }
}

/// مرساة التراكم من ردّ `getUpdates(offset:-1)`: آخر `update_id` + 1 —
/// نقية للاختبار (ج1)، وغيابُ الحقل/المصفوفة ⇒ 0.
pub(super) fn offset_of_updates(v: &Value) -> i64 {
    v.as_array()
        .and_then(|a| a.last())
        .and_then(|u| u.get("update_id"))
        .and_then(Value::as_i64)
        .map(|id| id + 1)
        .unwrap_or(0)
}

/// **ج1 (0.3.0) — مزامنة التراكم قبل الحلقة، بعقد حقن**.
///
/// نداءُ `offset:-1` (إسقاطُ الروابط المتراكمة والتطبيق مغلق — معالجتُها
/// بلا طلبٍ تُحرِق الآلة عند الإقلاع) كان **محاولةً واحدة**: فشلُه (شبكةٌ
/// متعثرة عند الإقلاع) يعني `offset=0` ودخولَ الحلقة فيُعالَج التراكم
/// كاملاً — العطل الذي وُجد هذا النداء ليمنعه. الآن: نداءُ المزامنة يُعاد
/// (بفاصل مُمرَّر) حتى ينجح أو يوقف المستخدم الخدمة، و**الحلقة لا تدخل
/// قبل نجاحها** — فشل أول نداء ⇒ لا يُعالَج التراكم أبداً.
///
/// يعيد `(offset, synced)`: المرساة وعلم النجاح — والفشل يمرّر سببه
/// للخطأ المعروض عبر [`set_error`] كما كان.
pub(super) fn sync_backlog(
    probe: &dyn Fn() -> Result<i64, String>,
    between: &dyn Fn(),
    stop: &AtomicBool,
) -> (i64, bool) {
    let mut attempts = 0u32;
    while !stop.load(Ordering::SeqCst) {
        match probe() {
            Ok(offset) => return (offset, true),
            Err(e) => {
                attempts += 1;
                set_error(format!(
                    "تعذر مزامنة تراكم تيليجرام (محاولة {attempts}): {e} — لن يُعالَج التراكم قبل نجاحها"
                ));
                tracing::warn!(
                    target: "telegram",
                    "فشلت مزامنة التراكم (محاولة {attempts}): {e} — إعادة قبل دخول الحلقة"
                );
                between();
            }
        }
    }
    (0, false)
}
