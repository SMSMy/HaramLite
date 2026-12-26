use super::*;

// ── م٤: مُنظِّم معدّل الإرسال في المجموعة ───────────────────────────────────

/// نافذة زمنية من الطلبات لكل محادثة، بسقفين **معلَنين** من توثيق تلغرام:
/// [`GROUP_MSG_PER_MINUTE`] في الدقيقة و[`GROUP_MIN_GAP`] بين رسالتين.
///
/// **والساعة معامل لا `Instant::now()` داخلياً**: فيُقاس السلوك عند حدود
/// النافذة بلا انتظار دقيقةٍ في اختبار (وهو نفس نمط `purge_expired`).
///
/// **ولا يُطبَّق على المحادثات الخاصة**: السقف سقف **مجموعة**، والمحادثة
/// الخاصة مع المالك رسالة/ثانية لا تبلغها أصلاً، ففرضُه هناك يقصّ بلا سبب.
#[derive(Debug, Default)]
pub(super) struct SendPacer {
    pub(super) hits: HashMap<i64, VecDeque<Instant>>,
}

impl SendPacer {
    /// يُقلّم المدخلات الفارغة/القديمة حتى لا تنمو الخريطة بلا سقف (`F-P2-20`).
    pub(super) fn prune_at(&mut self, now: Instant) {
        self.hits.retain(|_, q| {
            while let Some(front) = q.front() {
                if now.saturating_duration_since(*front) >= Duration::from_secs(60) {
                    q.pop_front();
                } else {
                    break;
                }
            }
            !q.is_empty()
        });
    }

    /// هل يُسمح بإرسالٍ الآن؟ **يسجّل الطلب إن سُمح** (أو يرفض بلا تسجيل).
    pub(super) fn admit_at(&mut self, chat_id: i64, now: Instant) -> bool {
        if !is_group_chat(chat_id) {
            return true;
        }
        let q = self.hits.entry(chat_id).or_default();
        while let Some(front) = q.front() {
            if now.saturating_duration_since(*front) >= Duration::from_secs(60) {
                q.pop_front();
            } else {
                break;
            }
        }
        let gap_ok = q
            .back()
            .map(|last| now.saturating_duration_since(*last) >= GROUP_MIN_GAP)
            .unwrap_or(true);
        if q.len() >= GROUP_MSG_PER_MINUTE || !gap_ok {
            return false;
        }
        q.push_back(now);
        true
    }

    /// يحاول الحصول على حصة إرسالٍ الآن؛ وعند الحجب يعيد مدة الانتظار الأقصر
    /// للفوز مستقبلاً بدلاً من حجب بقية المجموعات (`F-P2-20`).
    pub(super) fn next_ready_delay_at(&mut self, chat_id: i64, now: Instant) -> Option<Duration> {
        if !is_group_chat(chat_id) {
            return None;
        }
        self.prune_at(now);
        if let Some(q) = self.hits.get_mut(&chat_id) {
            while let Some(front) = q.front() {
                if now.saturating_duration_since(*front) >= Duration::from_secs(60) {
                    q.pop_front();
                } else {
                    break;
                }
            }
            if q.len() >= GROUP_MSG_PER_MINUTE {
                let wait = q
                    .front()
                    .map(|first| {
                        Duration::from_secs(60)
                            .saturating_sub(now.saturating_duration_since(*first))
                    })
                    .unwrap_or(Duration::from_millis(50));
                return Some(wait.max(Duration::from_millis(10)));
            }
            if let Some(last) = q.back() {
                let elapsed = now.saturating_duration_since(*last);
                if elapsed < GROUP_MIN_GAP {
                    return Some((GROUP_MIN_GAP - elapsed).max(Duration::from_millis(10)));
                }
            }
        }
        let q = self.hits.entry(chat_id).or_default();
        q.push_back(now);
        None
    }

    /// متى كان آخر طلبٍ مسموح لهذه المحادثة — تُقرأ في الاختبار **لتُثبَت
    /// الوصلة** (أن `send_message` في مجموعة يمرّ من هنا فعلاً)، لا السياسة وحدها.
    #[cfg(test)]
    pub(super) fn last_hit(&self, chat_id: i64) -> Option<Instant> {
        self.hits.get(&chat_id).and_then(|q| q.back().copied())
    }
}

pub(super) fn send_pacer() -> &'static Mutex<SendPacer> {
    static P: OnceLock<Mutex<SendPacer>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(SendPacer::default()))
}

#[cfg(test)]
pub(super) fn reset_send_pacer() {
    let mut p = send_pacer().lock().unwrap_or_else(|e| e.into_inner());
    p.hits.clear();
}

/// **خيط الكاتب وحده ينام على المعدّل.** كان `pace_group_send` يُنادى من خيط
/// الاستطلاع، فأي انتظار فيه **يوقف قراءة التحديثات** ومعها `/kill`. والعلاج
/// ليس تقصير الانتظار ولا إسقاط الرسالة، بل **ألّا يكون الإرسال متزامناً في
/// خيط الاستطلاع أصلاً**: الطلب يُدرَج في [`SendQueue`] ويستهلكه خيطٌ كاتب
/// واحد، فالانتظار يقع على خيطه وحده.
///
/// **ولذلك لا حدّ زمني لهذا الانتظار**: الخيط مخصَّص له، ولا يحجب غيره؛ وحدٌّ
/// زمني كان يعني إسقاط رسالة عضو — وهو ما يمنعه التصميم §٢-٣. (الثابت القديم
/// `GROUP_PACE_MAX_WAIT` أُزيل لأنه لم يبقَ له مستهلك.)
pub(super) fn pace_group_send(chat_id: i64) {
    loop {
        {
            let mut p = send_pacer().lock().unwrap_or_else(|e| e.into_inner());
            if p.admit_at(chat_id, Instant::now()) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// حصّة **تعديل** في مجموعة بلا انتظار: `false` تعني «أُسقِط هذا التعديل
/// التجميلي».
///
/// **وهذا هو موضع الإسقاط الوحيد اليوم**، وهو **قبل الطابور لا داخله**: كتابة
/// الحالة تحمل قفل رسالتها عبر نداء الشبكة (`status_push`)، فترتيبُ ما يصل
/// السلك هو ترتيب الرتب — وإدراجُها في طابور كان يَكسر ذلك الضمان (وهو سلوك
/// مُختبَر). فلا تتكدّس التعديلات ولا تزاحم رسالةَ عضو.
pub(super) fn pace_group_edit(chat_id: i64) -> bool {
    send_pacer()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .admit_at(chat_id, Instant::now())
}

// ── م٤: طابور الإرسال وخيط الكاتب ──────────────────────────────────────────

/// سعة الطابور لكل محادثة قبل أن يُصرَخ.
///
/// **وما يقع عند بلوغها**: لا شيء يُسقَط. الرسالة الضرورية سؤالُ عضوٍ أو
/// جوابُه، وإسقاطُها صمتٌ عليه — والتأخّر في الإرسال أهون من الصمت (التصميم
/// §٢-٣). فالسقف هنا **عتبة إنذار** لا عتبة إسقاط: يُكتب سطرٌ واحد لكل انفجار
/// بعمق الطابور وعدد المُسقَط (صفر) — فلا يمرّ تضخّمٌ بصمت.
pub const SEND_QUEUE_CAP: usize = 24;
pub(super) const SEND_QUEUE_MAX_PER_CHAT: usize = 64;
pub(super) const SEND_QUEUE_MAX_TOTAL: usize = 256;

/// أقصى انتظارٍ **لمعرّف رسالة** على خيط مهمّة ([`send_message_wait_id`]).
/// ولا يناديه خيط الاستطلاع أبداً — فالحجب هنا لا يمسّ قراءة التحديثات.
pub const SEND_ID_WAIT: Duration = Duration::from_secs(90);

/// خانة معرّف رسالة يكتبها خيط الكاتب بعد نجاح الإرسال — فيبقى المُرسِل غير
/// حاجب ويظلّ قادراً على تحرير رسالته لاحقاً (‏`Pending::ask_msg_id`).
pub(super) type IdSlot = Arc<AtomicI64>;

/// ما يُنفّذه الكاتب.
pub(super) enum SendItem {
    /// رسالة نصّية في مجموعة، و`pin` تعني «ثبّتها بعد إرسالها» (رسالة التعريف).
    Message {
        chat_id: i64,
        text: String,
        keyboard: Option<Value>,
        reply_to: Option<i64>,
        pin: bool,
        id_slot: Option<IdSlot>,
    },
    /// تنبيه عضوٍ في مجموعة: **السلسلة كلها على خيط الكاتب** (فانية ← خاص ←
    /// المحادثة) — لأن معرفة نجاح كل خطوة تحتاج نتيجتها، وهي هنا لا على خيط
    /// الاستطلاع.
    Notify {
        chat_id: i64,
        user_id: i64,
        text: String,
    },
}

pub(super) struct SendJob {
    pub(super) cfg: TgConfig,
    pub(super) item: SendItem,
}

#[derive(Default)]
pub(super) struct SendQueueState {
    /// طابور مستقلّ لكل `chat_id` وترتيب دوْر (`F-P2-20`): حجب مجموعةٍ على
    /// المعدّل لا يحجب مجموعاتٍ أخرى.
    pub(super) per_chat: HashMap<i64, VecDeque<SendJob>>,
    pub(super) order: VecDeque<i64>,
    /// طلبٌ يخضع للمعدّل الآن — فالسِجلّ ليس فارغاً وإن خلا الطابور.
    pub(super) busy: bool,
    /// عمق أُعلن لكل محادثة — فلا يتكرّر السطر مع كل رسالة في الانفجار نفسه.
    pub(super) warned: HashMap<i64, usize>,
    /// المجموع الكليّ للطلبات المعلَّقة.
    pub(super) total: usize,
}

/// **طابور الإرسال**: محدود بسقف صلب، وخيطٌ كاتب واحد يناوِب بين المحادثات.
pub(super) struct SendQueue {
    pub(super) state: Mutex<SendQueueState>,
    pub(super) ready: Condvar,
}

impl SendQueue {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(SendQueueState::default()),
            ready: Condvar::new(),
        }
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, SendQueueState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn remove_from_order(order: &mut VecDeque<i64>, chat_id: i64) {
        order.retain(|c| *c != chat_id);
    }

    /// يُدرج طلباً في طابور محادثته مع فرض السقف الصلب الصريح؛ ويُصرخ إن تجاوز العمق العتبة.
    pub(super) fn push(&self, job: SendJob) {
        let chat_id = match &job.item {
            SendItem::Message { chat_id, .. } | SendItem::Notify { chat_id, .. } => *chat_id,
        };
        {
            let mut s = self.lock();
            // فرض السقف الصلب لكل محادثة: اسحب الأقدم إن بلغ السقف.
            if s.per_chat.get(&chat_id).map(|q| q.len()).unwrap_or(0) >= SEND_QUEUE_MAX_PER_CHAT {
                if let Some(q) = s.per_chat.get_mut(&chat_id) {
                    if q.pop_front().is_some() {
                        s.total = s.total.saturating_sub(1);
                        tracing::warn!(
                            target: "telegram",
                            "طابور إرسال المحادثة {} تجاوز السقف الصلب ({}) — أُسقِط الأقدم",
                            chat_id,
                            SEND_QUEUE_MAX_PER_CHAT
                        );
                    }
                }
            }
            // فرض السقف الكليّ: اسحب الأقدم من أطول طابورٍ غير فارغ.
            while s.total >= SEND_QUEUE_MAX_TOTAL {
                let Some(victim_chat) = s
                    .order
                    .iter()
                    .copied()
                    .max_by_key(|c| s.per_chat.get(c).map(|q| q.len()).unwrap_or(0))
                else {
                    break;
                };
                if let Some(q) = s.per_chat.get_mut(&victim_chat) {
                    let evicted = q.pop_front().is_some();
                    let now_empty = q.is_empty();
                    if evicted {
                        s.total = s.total.saturating_sub(1);
                        tracing::warn!(
                            target: "telegram",
                            "طابور الإرسال الكليّ تجاوز السقف الصلب ({}) — أُسقِط الأقدم من {}",
                            SEND_QUEUE_MAX_TOTAL,
                            victim_chat
                        );
                    }
                    if now_empty {
                        s.per_chat.remove(&victim_chat);
                        Self::remove_from_order(&mut s.order, victim_chat);
                    }
                } else {
                    break;
                }
            }
            let fresh = !s.per_chat.contains_key(&chat_id);
            s.per_chat.entry(chat_id).or_default().push_back(job);
            if fresh {
                s.order.push_back(chat_id);
            }
            s.total += 1;
            let depth = s.total;
            let seen = s.warned.get(&chat_id).copied().unwrap_or(0);
            if depth > SEND_QUEUE_CAP && depth > seen {
                s.warned.insert(chat_id, depth);
                tracing::warn!(
                    target: "telegram",
                    "طابور إرسال المحادثة {chat_id} بلغ {depth} (العتبة {SEND_QUEUE_CAP}) — \
                     المُسقَط 0: الرسائل الضرورية لا تُسقَط، والتأخّر على خيط الكاتب وحده"
                );
            } else if depth <= SEND_QUEUE_CAP {
                s.warned.remove(&chat_id);
            }
        }
        self.ready.notify_one();
    }

    /// يُخرج الطلب التالي **وفق جدولة دوْر عادلة لكل `chat_id`**: يتخطّى
    /// المحادثات المحجوبة على `SendPacer` ويؤخّرها للدوْر التالي بدلاً من
    /// حجب بقية المجموعات (`F-P2-20`).
    pub(super) fn pop(&self) -> Option<SendJob> {
        let mut s = self.lock();
        loop {
            let mut min_wait: Option<Duration> = None;
            let scan = s.order.len();
            for _ in 0..scan {
                let Some(chat_id) = s.order.pop_front() else {
                    break;
                };
                let has_items = s
                    .per_chat
                    .get(&chat_id)
                    .map(|q| !q.is_empty())
                    .unwrap_or(false);
                if !has_items {
                    s.per_chat.remove(&chat_id);
                    continue;
                }
                let ready_now = {
                    let mut p = send_pacer().lock().unwrap_or_else(|e| e.into_inner());
                    p.next_ready_delay_at(chat_id, Instant::now())
                };
                match ready_now {
                    None => {
                        let mut popped: Option<SendJob> = None;
                        let mut now_empty = false;
                        if let Some(q) = s.per_chat.get_mut(&chat_id) {
                            if let Some(job) = q.pop_front() {
                                popped = Some(job);
                                now_empty = q.is_empty();
                            } else {
                                now_empty = true;
                            }
                        }
                        if let Some(job) = popped {
                            s.total = s.total.saturating_sub(1);
                            if now_empty {
                                s.per_chat.remove(&chat_id);
                            } else {
                                s.order.push_back(chat_id);
                            }
                            s.busy = true;
                            return Some(job);
                        }
                        s.per_chat.remove(&chat_id);
                    }
                    Some(wait) => {
                        min_wait = Some(match min_wait {
                            Some(prev) => prev.min(wait),
                            None => wait,
                        });
                        s.order.push_back(chat_id);
                    }
                }
            }
            if s.order.is_empty() {
                s = self.ready.wait(s).unwrap_or_else(|p| p.into_inner());
                continue;
            }
            let wait_for = min_wait
                .unwrap_or(Duration::from_millis(120))
                .min(Duration::from_millis(120));
            let (next_s, _) = self
                .ready
                .wait_timeout(s, wait_for)
                .unwrap_or_else(|p| p.into_inner());
            s = next_s;
        }
    }

    /// يُعلن أن الطلب الحالي انتهى تنفيذه.
    pub(super) fn done(&self) {
        self.lock().busy = false;
    }

    /// معلَّق الآن (منتظرٌ + قيد التنفيذ) — للقياس في الاختبارات.
    #[cfg(test)]
    pub(super) fn depth(&self) -> usize {
        let s = self.lock();
        s.total + usize::from(s.busy)
    }
}

/// الطابور **واحد للعملية**، وخيطه الكاتب يُنشأ عند أول استعمال.
///
/// **ولماذا عامّ لا ممرَّر**: الإرسال يقع من مواضع كثيرة (خيط الاستطلاع، خيوط
/// المهامّ، خيط التصغير، خيط الكاتب نفسه)، وتمرير الطابور إلى كلٍّ منها كان
/// يُضخّم التوقيعات بلا مقابل — تماماً كسِجلّ `telegram-jobs` وبوّابات الرسائل.
pub(super) fn send_queue() -> &'static Arc<SendQueue> {
    static Q: OnceLock<Arc<SendQueue>> = OnceLock::new();
    Q.get_or_init(|| Arc::new(SendQueue::new()))
}

/// ينشئ خيط الكاتب مرة واحدة (‏`OnceLock` على المقبض) — **ويعيش ما دامت
/// العملية**: لا يُوقَف عند إطفاء البوت، فلا تضيع رسالةٌ أُدرجت قبله.
pub(super) fn ensure_send_writer() {
    static W: OnceLock<()> = OnceLock::new();
    W.get_or_init(|| {
        let queue = send_queue().clone();
        let _ = std::thread::Builder::new()
            .name("telegram-send".into())
            .spawn(move || {
                while let Some(job) = queue.pop() {
                    run_send_job(&job);
                    queue.done();
                }
            });
    });
}

/// ينفّذ طلب إرسالٍ واحداً **على خيط الكاتب**: المعدّل هنا وحده، ثم النداء.
pub(super) fn run_send_job(job: &SendJob) {
    match &job.item {
        SendItem::Message {
            chat_id,
            text,
            keyboard,
            reply_to,
            pin,
            id_slot,
        } => {
            // `F-P2-20`: حصة المجموعة حُسِمت بالفعل في `SendQueue::pop` وفق جدولة
            // دوْر لكل `chat_id`، فلا ننتظر هنا ثانيةً ونمنع حجب بقية المحادثات.
            match send_message_now(&job.cfg, *chat_id, text, keyboard.clone(), *reply_to) {
                Ok(id) => {
                    if let Some(slot) = id_slot {
                        slot.store(id, Ordering::SeqCst);
                    }
                    if *pin {
                        let body = json!({
                            "chat_id": chat_id,
                            "message_id": id,
                            "disable_notification": true,
                        });
                        match call(&job.cfg, "pinChatMessage", &body, Duration::from_secs(20)) {
                            Ok(_) => tracing::info!(
                                target: "telegram",
                                "ثُبّتت رسالة التعريف في {chat_id} (مرة واحدة)"
                            ),
                            Err(e) => tracing::warn!(
                                target: "telegram",
                                "تعذّر تثبيت رسالة التعريف في {chat_id}: {e}"
                            ),
                        }
                    }
                }
                Err(e) => tracing::warn!(
                    target: "telegram",
                    "تعذّر الإرسال إلى {chat_id} من طابور الإرسال: {e}"
                ),
            }
        }
        SendItem::Notify {
            chat_id,
            user_id,
            text,
        } => {
            let path = run_notify_chain(&job.cfg, *chat_id, *user_id, text);
            tracing::info!(target: "telegram", "تنبيه العضو {user_id} في {chat_id} سلك {path:?}");
        }
    }
}

/// سلسلة التنبيه **على خيط الكاتب**: فانية ← خاص ← المحادثة. والمعدّل يُطبَّق
/// على كل خطوةٍ داخل المجموعة (والخاص ليس عليه حصّة أصلاً).
pub(super) fn run_notify_chain(
    cfg: &TgConfig,
    chat_id: i64,
    user_id: i64,
    text: &str,
) -> NotifyPath {
    for shape in [EPHEMERAL_PARAMS_V10_3, EPHEMERAL_PARAMS_V10_2] {
        pace_group_send(chat_id);
        if send_ephemeral(cfg, chat_id, user_id, text, shape).is_ok() {
            return NotifyPath::Ephemeral;
        }
    }
    // الخاص ليس محادثة مجموعة ⇒ لا حصّة عليه.
    if send_message_now(cfg, user_id, text, None, None).is_ok() {
        return NotifyPath::Private;
    }
    pace_group_send(chat_id);
    let _ = send_message_now(cfg, chat_id, text, None, None);
    NotifyPath::InChat
}

/// انتظار الطابور حتى يفرغ — **للاختبار وحده**: الإنتاج لا ينتظر إرسالاً أبداً.
#[cfg(test)]
pub(super) fn wait_sends(timeout: Duration) -> bool {
    let started = Instant::now();
    loop {
        if send_queue().depth() == 0 {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ── م٤: طابور FIFO لكل مستخدم فوق السقف العام ──────────────────────────────

/// **طابور المهامّ** (تصميم م٤ §٣): ترتيبٌ عادل بين المستخدمين تحت سقفٍ عام.
///
/// * **FIFO لكل `user_id`**: ملفّا المستخدم نفسه لا يتقدّم أحدهما على الآخر.
/// * **دورٌ بين المستخدمين (round-robin)**: مستخدمٌ بأربعة ملفات **لا يحتكر**
///   السقف — يأخذ ملفاً ثم يفسح الدور لغيره. هذا نصّ ت٤ لا تفسيرٌ له.
/// * **والسقف العام** ([`QueueState::limit`]) يحمي البطاقة: افتراضيّ ١ وأقصى ٢،
///   وهو الرقم المقيس لسقف ذاكرة الكرت في `slots`.
/// * **ولا يُحتجز موردٌ في الطابور**: مهمّةٌ تنتظر دورها لا تحمل فتحة جهاز ولا
///   فتحة مشغّل؛ الفتحتان تُؤخذان عند التنفيذ وتُحرَّران قبل أي انتظار بشري.
pub(super) struct JobQueue {
    pub(super) state: Mutex<QueueState>,
    pub(super) ready: Condvar,
    pub(super) dynamic_limit: bool,
}

#[derive(Default)]
pub(super) struct QueueState {
    /// طابور كل مستخدم بترتيب الوصول.
    pub(super) per_user: HashMap<i64, VecDeque<Job>>,
    /// المستخدمون بأدوارهم — كلٌّ **مرة واحدة** ما دام له ما ينتظر.
    pub(super) order: VecDeque<i64>,
    /// مهامّ قيد التنفيذ الآن.
    pub(super) running: usize,
    /// السقف العام (من `slots::current_limit`).
    pub(super) limit: u32,
    pub(super) stop: bool,
}

impl JobQueue {
    #[cfg(test)]
    pub(super) fn new(limit: u32) -> Self {
        Self {
            state: Mutex::new(QueueState {
                limit: limit.clamp(1, slots::MAX_LIMIT),
                ..Default::default()
            }),
            ready: Condvar::new(),
            dynamic_limit: false,
        }
    }

    pub(super) fn new_dynamic() -> Self {
        Self {
            state: Mutex::new(QueueState {
                limit: slots::current_limit().clamp(1, slots::MAX_LIMIT),
                ..Default::default()
            }),
            ready: Condvar::new(),
            dynamic_limit: true,
        }
    }

    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// يُدرج مهمّةً في طابور صاحبها **ويُعلم** عاملاً منتظراً.
    pub(super) fn push(&self, job: Job) {
        let user = job.user_id;
        {
            let mut s = self.lock();
            let fresh = !s.per_user.contains_key(&user);
            s.per_user.entry(user).or_default().push_back(job);
            // **مرة واحدة في الترتيب**: طابورٌ ثانٍ لصاحبٍ حاضر لا يعني دوراً
            // ثانياً — وإلا صار مستخدمٌ بأربعة ملفات أربعةَ أدوار.
            if fresh {
                s.order.push_back(user);
            }
        }
        self.ready.notify_one();
    }

    /// يُخرج المهمّة التالية، أو `None` عند الإيقاف. **يحجب** حتى يتوفّر عملٌ
    /// وفتحة — وهذا هو مكان السقف العام الوحيد.
    pub(super) fn pop(&self) -> Option<Job> {
        let mut s = self.lock();
        loop {
            if s.stop {
                return None;
            }
            if self.dynamic_limit {
                s.limit = slots::current_limit().clamp(1, slots::MAX_LIMIT);
            }
            if s.running < s.limit as usize {
                if let Some(job) = Self::take_next(&mut s) {
                    s.running += 1;
                    return Some(job);
                }
            }
            s = self.ready.wait(s).unwrap_or_else(|p| p.into_inner());
        }
    }

    /// يأخذ مهمّةً واحدة بالدور: مستخدمٌ من مقدّمة الترتيب، فإن بقي له عمل
    /// أُعيد إلى **آخره** — فلا يحتكر السقف.
    pub(super) fn take_next(s: &mut QueueState) -> Option<Job> {
        while let Some(user) = s.order.pop_front() {
            let Some(q) = s.per_user.get_mut(&user) else {
                continue;
            };
            let Some(job) = q.pop_front() else {
                s.per_user.remove(&user);
                continue;
            };
            if q.is_empty() {
                s.per_user.remove(&user);
            } else {
                s.order.push_back(user);
            }
            return Some(job);
        }
        None
    }

    /// **يُحرّر فتحةً** ويوقظ المنتظرين. نداءٌ على مهمّةٍ انتهت (وفيها نقص)
    /// لا يُنقص إلى ما تحت الصفر — العدّاد لا يلتفّ.
    pub(super) fn finish_one(&self) {
        {
            let mut s = self.lock();
            s.running = s.running.saturating_sub(1);
        }
        self.ready.notify_all();
    }

    /// يوقف الطابور ويفتح كل المنتظرين (إيقاف العامل من الإعدادات).
    pub(super) fn shutdown(&self) {
        {
            let mut s = self.lock();
            s.stop = true;
        }
        self.ready.notify_all();
    }

    /// عدد المهامّ المنتظرة (بلا الجارية) — للقياس في الاختبارات.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.lock().per_user.values().map(VecDeque::len).sum()
    }

    /// المهامّ الجارية الآن — **المقياس المباشر للسقف** في اختبار التوازي.
    ///
    /// **ولماذا هو المقياس الصحيح (مقيس)**: كان `t3` يقيس **السِجلّ العام**
    /// (`slots::active_jobs`)، وهو يعدّ **كل مسجَّل** — ومنهم من مات **قبل** أن
    /// يبلغ المحرّك. **والمقيس**: في `t3_…` ماتت المهامّ الثلاث كلها بـ
    /// «✗ مسار الملف المحلي غير موجود» (خادم وهميّ لا يسلّم ملفاً حقيقياً) ⇒
    /// **ذروة إشغال الفتحة 0** وذروة السِجلّ 2 — فالسِجلّ كان يقيس **الإدخال**،
    /// وهذا العدّاد يقيسه من **مصدر الطابور نفسه** (‏`running` هو ما يعدّه السقف
    /// في `pop`)، فقراءتُه تكشف سقفاً لا يُفحص.
    #[cfg(test)]
    pub(super) fn running(&self) -> usize {
        self.lock().running
    }
}

/// فتحة مشغّل: تُحرَّر **صراحةً** فور انتهاء حاجة المهمّة إلى موارد الجهاز،
/// وتلقائياً عند الخروج من `run_job` (نجاحاً أو خطأً أو ذعراً).
///
/// **النداء مرتان لا يُنقص مرتين** (‏`released`)، فالفتحة لا «تُوهَب» لمهمّة
/// أخرى مرتين.
pub(super) struct JobSlot {
    pub(super) queue: Arc<JobQueue>,
    pub(super) released: bool,
}

impl JobSlot {
    pub(super) fn new(queue: Arc<JobQueue>) -> Self {
        Self {
            queue,
            released: false,
        }
    }

    /// **يُحرّر المورد قبل أي انتظار بشري** (شرط م٤ §٣): يُنادى بعد نداء المحرّك
    /// مباشرةً، فسؤال التجاوز وضغطات الأعضاء لا تُبقي أحداً خارج السقف.
    pub(super) fn release(&mut self) {
        if !self.released {
            self.released = true;
            self.queue.finish_one();
        }
    }
}

impl Drop for JobSlot {
    fn drop(&mut self) {
        self.release();
    }
}

/// مهامّ تلغرام: خيط استقبالٍ واحد يُدخل الطابور، وعاملٌ لكل فتحة يسمح بها
/// السقف الأقصى. **والسقف الفعلي يُفحص داخل الطابور** ([`JobQueue::pop`])،
/// فالعامل الثاني ينتظر حين يكون السقف ١ ولا يُلغي وجوده السقف.
pub(super) fn spawn_job_thread(
    shared_cfg: Arc<std::sync::RwLock<TgConfig>>,
    stop: Arc<AtomicBool>,
    rx: Receiver<Job>,
    oversize: Arc<Mutex<OversizeStore>>,
    queue: Arc<JobQueue>,
) {
    // Self-healing: wipe only the dedicated scratch subdir so `stats/` and
    // `stats.lock` under `<data_dir>/telegram/` are never touched (`F-P0-02`).
    clear_scratch(&scratch_dir(&crate::paths::data_dir()));
    spawn_job_intake(stop.clone(), rx, queue.clone());
    spawn_job_workers(shared_cfg, stop, oversize, queue);
}

/// خيط الاستقبال: القناة ← الطابور. (مفصولٌ عن العاملين ليستطيع فحصٌ أن
/// **يملأ الطابور قبل أن يبدأ أي عامل** فيقيس ترتيب الدور بلا سباق.)
pub(super) fn spawn_job_intake(stop: Arc<AtomicBool>, rx: Receiver<Job>, queue: Arc<JobQueue>) {
    let _ = std::thread::Builder::new()
        .name("telegram-intake".into())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                queue.push(job);
            }
            // القناة أُغلقت (إعادة تشغيل العامل) ⇒ لا منتظرَ إلى الأبد.
            queue.shutdown();
        });
}

/// العاملون: واحد لكل فتحة يسمح بها السقف الأقصى، والسقف الفعلي يُفحص داخل
/// الطابور ([`JobQueue::pop`]) فالعامل الثاني ينتظر حين يكون السقف ١.
pub(super) fn spawn_job_workers(
    shared_cfg: Arc<std::sync::RwLock<TgConfig>>,
    stop: Arc<AtomicBool>,
    oversize: Arc<Mutex<OversizeStore>>,
    queue: Arc<JobQueue>,
) {
    for i in 0..slots::MAX_LIMIT {
        let shared_cfg = shared_cfg.clone();
        let stop = stop.clone();
        let oversize = oversize.clone();
        let queue = queue.clone();
        let _ = std::thread::Builder::new()
            .name(format!("telegram-jobs-{i}"))
            .spawn(move || {
                while let Some(job) = queue.pop() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let cfg = read_shared_cfg(&shared_cfg);
                    // الخارج من الطابور يُحسب **داخل** `run_job` بعد
                    // `InFlightGuard` (لا هنا): بهذا لا توجد لحظة تكون فيها
                    // المهمّة في لا عدّاد.
                    let mut slot = JobSlot::new(queue.clone());
                    run_job(&cfg, job, &stop, &oversize, Some(&mut slot));
                    if let Ok(mut st) = status().lock() {
                        st.processed += 1;
                        st.last_activity = now_stamp();
                    }
                }
            });
    }
}

pub(super) fn now_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

/// نفس ساعة `slots::JobInfo::started_ms` (ميلي ثانية منذ حقبة يونكس) — فتُقاس
/// مدة المهمّة بمصدر واحد لا بمصدرين يفترقان.
pub(super) fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

// ── بوابة الكتابة على رسالة الحالة: «آخر ما يُكتب هو الأحدث» (م٣/إصلاح) ─────

/// رتبة الحالة المكتوبة على رسالة واحدة. **الكتابة لا تتراجع**: ما رتبته أدنى
/// من آخر ما كُتب **يُسقَط**، و[`StatusRank::Cancelled`] تُجمّد الرسالة نهائياً
/// فلا يطمسها تعديلٌ متأخّر.
///
/// **والعطل المقيس**: «⏳ في قائمة الانتظار — دورك: 1» و«▶ بدأت المعالجة»
/// يُحرَّران من **خيطين** (خيط تحديثات البوت بعد `tx.send`، وخيط
/// `telegram-jobs`)، فوصل التعديلان في المللي ثانية نفسها وبقيت على الشاشة
/// «دورك: 1» لمهمّة **بدأت فعلاً**. والترتيب هنا هو الحارس.
///
/// **وعطل ثانٍ بالآلية نفسها**: بعد «🛑 أُلغيت» كان يصل تعديلٌ متأخّر بنصّ
/// «✗ فشلت المعالجة: أُلغيت المعالجة» فيمحو أثر الإلغاء — و`Cancelled`
/// (وهي أعلى رتبة) تمنعه.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum StatusRank {
    /// «⏳ في قائمة الانتظار» — تُحرَّر لحظة الاختيار، وقد تصل بعد البدء.
    Queued = 0,
    /// «▶ بدأت المعالجة» — دخول التنفيذ فعلاً.
    Running = 1,
    /// تقدّم/مرحلة أثناء العمل (لا تسبق البدء ولا تتبع النهاية).
    Progress = 2,
    /// «🛑 طُلب الإلغاء…» — طلبٌ سُجّل ولم تفرغ المهمّة بعد.
    CancelRequested = 3,
    /// نهاية عادية (‏✅ أو ✗).
    Finished = 4,
    /// «🛑 أُلغيت» — **نهائية**: لا يُكتب على الرسالة بعدها شيء.
    Cancelled = 5,
}

/// سطرٌ في سِجلّ الكتابات: **زمن وصول التعديل وترتيبه** — وهما المقياس المطلوب
/// في عطل السباق — وهل قُبل أم أُسقط.
///
/// **وزمنان لا زمن**: `at_ms` لحظة وصول الكتابة (قبل قفل الرسالة)، و`decided_ms`
/// لحظة القرار داخل القسم الحرج. فالأول يكشف **ترتيب الوصول الحقيقي** بين
/// الخيطين، والثاني مرتّبٌ بحكم القفل (وهو ما يقع على السلك).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StatusWrite {
    pub(super) rank: StatusRank,
    pub(super) at_ms: u128,
    pub(super) decided_ms: u128,
    pub(super) applied: bool,
    pub(super) text: String,
}

/// عدد الكتابات المحفوظة لكل رسالة (الأقدم يُسقَط) — السِجلّ للتشخيص والقياس،
/// فلا ينمو بلا حدّ على رسالة مهمّةٍ طويلة.
pub(super) const STATUS_LOG_CAP: usize = 32;
/// عدد البوابات المحفوظة. والحدّ يحمي من نموّ أبدي في عمليةٍ تعمل أسابيع.
///
/// **وما يعنيه الإسقاط**: بوابةٌ خرجت من الحدّ تعود فارغة، فكتابةٌ متأخّرة
/// جداً (بعد ٢٥٦ رسالة أخرى) قد تُقبل نصّاً قديماً. والحدّ **معلَن** لا مخفيّ،
/// والواقع أن معرّف الرسالة في تلغرام لا يُعاد (رسالة الحالة لكل مهمّة جديدة).
pub(super) const STATUS_GATE_CAP: usize = 256;
/// بوابة ساكنة هذه المدة تُعدّ جديدة عند أول كتابة عليها: حارسٌ لا يبني على
/// «المعرّفات لا تُعاد» وحدها (سلامةٌ احتياطية لا مسار مستعمَل اليوم).
pub(super) const STATUS_GATE_IDLE_MS: u128 = 6 * 60 * 60 * 1000;

/// بوابة **رسالة واحدة**: آخر رتبة كُتبت، وهل جُمّدت بالإلغاء، وسِجلّ ما وقع.
#[derive(Default)]
pub(super) struct MessageGate {
    pub(super) last_rank: Option<StatusRank>,
    /// جُمّدت بـ[`StatusRank::Cancelled`]: لا كتابة بعدها، أبداً.
    pub(super) frozen: bool,
    pub(super) writes: u32,
    pub(super) dropped: u32,
    pub(super) log: Vec<StatusWrite>,
}

impl MessageGate {
    /// يقبل الكتابة أو يُسقطها، **ويسجّل الزمن والترتيب** في الحالين.
    pub(super) fn admit(
        &mut self,
        rank: StatusRank,
        at_ms: u128,
        decided_ms: u128,
        text: &str,
    ) -> bool {
        // بوابة ساكنة ساعاتٍ تُعدّ جديدة (سلامةٌ احتياطية، انظر الثابت).
        if let Some(StatusWrite { at_ms: last, .. }) = self.log.last() {
            if at_ms.saturating_sub(*last) > STATUS_GATE_IDLE_MS {
                self.last_rank = None;
                self.frozen = false;
            }
        }
        let applied = !self.frozen && self.last_rank.map(|l| rank >= l).unwrap_or(true);
        if applied {
            self.last_rank = Some(rank);
            self.frozen = rank == StatusRank::Cancelled;
            self.writes += 1;
        } else {
            self.dropped += 1;
        }
        self.log.push(StatusWrite {
            rank,
            at_ms,
            decided_ms,
            applied,
            text: text.to_string(),
        });
        if self.log.len() > STATUS_LOG_CAP {
            self.log.remove(0);
        }
        applied
    }
}

/// بوابات الرسائل: `(chat_id, message_id) → MessageGate`.
///
/// **قفلٌ لكل رسالة** (لا قفلٌ واحد للكل): يُحتجز عبر **الكتابة نفسها**، فيقع
/// «القرار + الإرسال» في قسمٍ حرج واحد ⇒ ترتيب ما يصل تلغرام هو ترتيب الرتب،
/// **وهو ما لا يكفيه القرار وحده**: قِيس في اختبار السباق أن قرارين صحيحين
/// (انتظارٌ ثم بدء) وصلا مقلوبين على السلك لأن النداءين شبكيّان متوازيان.
#[derive(Default)]
pub(super) struct StatusGates {
    pub(super) order: VecDeque<(i64, i64)>,
    pub(super) by_key: HashMap<(i64, i64), Arc<Mutex<MessageGate>>>,
}

pub(super) fn status_gates() -> &'static Mutex<StatusGates> {
    static G: OnceLock<Mutex<StatusGates>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(StatusGates::default()))
}

/// **البوابة الوحيدة لكل كتابة على رسالة حالة** — من أي خيط. تُرتِّب الكتابة
/// وتسجّل زمنها، فإن قُبلت أُرسل التعديل، وإلا فلا شيء (والنصّ الأحدث يبقى).
///
/// **والقفل يُحتجز عبر نداء الشبكة**: بدونه كان القرار مرتّباً والوصول مقلوباً
/// (قاسه اختبار السباق: الرتبة `Running` قُبلت بعد `Queued` ووصلت **قبلها**).
/// والقفل **لكل رسالة**، فلا تُبطئ رسالةٌ رسالةً أخرى.
///
/// **والفشل الشبكي لا يُرجِع الرتبة**: التعديلات في هذا الملف كلها بأفضل جهد
/// (`let _ =`)، فلو فشل تعديلٌ حسبت البوابة أنه وقع — النصّ على الشاشة قد يبقى
/// أقدم من الرتبة المحفوظة. والبديل (إرجاع الرتبة عند الفشل) يفتح باب السباق
/// من جديد، فالحدّ **معلَن** لا مخفيّ.
///
/// `message_id == 0` تعني «لا رسالة» (فشل الإنشاء) ⇒ لا كتابة ولا سِجلّ.
pub(super) fn status_push(
    cfg: &TgConfig,
    chat_id: i64,
    message_id: i64,
    rank: StatusRank,
    text: &str,
    keyboard: Value,
) -> bool {
    if message_id == 0 {
        return false;
    }
    let key = (chat_id, message_id);
    // **زمن الوصول** يُلتقط قبل أي قفل: هو ترتيب وصول الخيطين الحقيقي.
    let at_ms = epoch_ms();
    let gate = {
        let mut g = status_gates().lock().unwrap_or_else(|p| p.into_inner());
        // ترتيب «الأحدث كتابةً في الخلف»: المفتاح المكتوب الآن يُنقل إلى الخلف.
        g.order.retain(|k| *k != key);
        g.order.push_back(key);
        while g.order.len() > STATUS_GATE_CAP {
            // يُسقَط الأقدم **غير المجمّد**: المجمّد هو ما يمنع عودة نصٍّ قديم
            // (عطل الإلغاء)، وإسقاطه يعيد العطل. وإن كانت كلها مجمّدة يسقط
            // الأقدم — فالحدّ يمنع نموّاً أبدياً ولا يُخفي ذلك.
            //
            // **و`try_lock` لا `lock`**: المسح يقع وقفلُ السِجلّ مُحتجز، فانتظار
            // قفل رسالةٍ يكتب عليها خيطٌ الآن (حتى مهلة الشبكة) كان سيُجمّد كل
            // الرسائل. والبوابة المشغولة **تُحتفظ** بها (فهي الفاعلة الآن).
            let victim = g
                .order
                .iter()
                .position(|k| match g.by_key.get(k) {
                    None => true,
                    Some(m) => {
                        let frozen = match m.try_lock() {
                            Ok(mg) => mg.frozen,
                            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().frozen,
                            Err(std::sync::TryLockError::WouldBlock) => true,
                        };
                        !frozen
                    }
                })
                .unwrap_or(0);
            if let Some(old) = g.order.remove(victim) {
                g.by_key.remove(&old);
            }
        }
        g.by_key
            .entry(key)
            .or_insert_with(|| Arc::new(Mutex::new(MessageGate::default())))
            .clone()
    };
    // **القفل يُحتجز عبر الإرسال**: القرار والكتابة في قسمٍ حرج واحد، فلا
    // يسبق تعديلٌ أقدمُ رتبةً تعديلاً أحدث منها على السلك.
    let mut gate = gate.lock().unwrap_or_else(|p| p.into_inner());
    let decided_ms = epoch_ms();
    // م٤: **سقف المجموعة** — التعديلات التجميلية (الانتظار والتقدّم) تُسقَط إن
    // تجاوزت حصّة المحادثة (٢٠/دقيقة · رسالة/ثانية)، فالتقدّم زينةٌ لا خبر.
    // أما **البداية والنهاية** فلا تُسقَطان: «▶ بدأت» هو علامة دخول التنفيذ
    // (يقيسها ت٤ وتراها الشاشة)، و«النهاية» آخر ما يراه المستخدم. وإسقاطُ
    // البداية يجعل مهمّةً جاريةً تبدو لم تبدأ — وهو عطلٌ مقيس على العدّاء
    // (‏t4 رسب بـ«لم تبدأ المهامّ الخمس: [1000, 1002]» لأن ▶ جيرانَ سُقِطت
    // بفرقٍ دون `GROUP_MIN_GAP`).
    let decorative = matches!(rank, StatusRank::Queued | StatusRank::Progress);
    if decorative && !pace_group_edit(chat_id) {
        gate.dropped += 1;
        gate.log.push(StatusWrite {
            rank,
            at_ms,
            decided_ms,
            applied: false,
            text: format!("(أُسقِط لسقف المجموعة) {text}"),
        });
        if gate.log.len() > STATUS_LOG_CAP {
            gate.log.remove(0);
        }
        return false;
    }
    if !gate.admit(rank, at_ms, decided_ms, text) {
        return false;
    }
    let _ = edit_message_kb(cfg, chat_id, message_id, text, Some(keyboard));
    true
}

/// رتبة الكتابة المناسبة لجواب الإلغاء: «🛑 أُلغيت» **نهائية** تُجمّد الرسالة،
/// وما دونها (طلبٌ معلَّق أو «لا مهمّة جارية») لا يُجمّد — فقد يأتي بعدها نهايةٌ
/// حقيقية تُكتب.
pub(super) fn cancel_reply_rank(reply: &str) -> StatusRank {
    if reply == CANCELLED_TEXT {
        StatusRank::Cancelled
    } else {
        StatusRank::CancelRequested
    }
}

/// سِجلّ كتابات رسالةٍ ما — **للقياس وحده**: زمن وصول كل تعديل وترتيبه، وهل
/// قُبل. (`#[cfg(test)]` لأن المنتج لا يقرأ السِجلّ، بل يبني عليه القرار فقط.)
#[cfg(test)]
pub(super) fn status_write_log(chat_id: i64, message_id: i64) -> Option<Vec<StatusWrite>> {
    let g = status_gates().lock().unwrap_or_else(|p| p.into_inner());
    let gate = g.by_key.get(&(chat_id, message_id))?.clone();
    drop(g);
    let log = gate.lock().unwrap_or_else(|p| p.into_inner()).log.clone();
    Some(log)
}

/// عدد المقبول والمُسقَط على رسالة — للقياس في الاختبارات.
#[cfg(test)]
pub(super) fn status_write_counts(chat_id: i64, message_id: i64) -> Option<(u32, u32)> {
    let g = status_gates().lock().unwrap_or_else(|p| p.into_inner());
    let gate = g.by_key.get(&(chat_id, message_id))?.clone();
    drop(g);
    let mg = gate.lock().unwrap_or_else(|p| p.into_inner());
    Some((mg.writes, mg.dropped))
}

/// تصفير البوابات — **بين الاختبارات**: السِجلّ واحد للعملية كلها، وبوابةٌ
/// مجمّدة من فحصٍ سابق كانت ستُسقط كتابات فحصٍ لاحق على الرسالة نفسها (‏1001).
#[cfg(test)]
pub(super) fn reset_status_gates() {
    let mut g = status_gates().lock().unwrap_or_else(|p| p.into_inner());
    g.order.clear();
    g.by_key.clear();
}

/// هل اللوحة فارغة صراحةً؟ (هي علامة «انتهت» في هذا الملف.)
pub(super) fn keyboard_is_empty(keyboard: &Value) -> bool {
    keyboard
        .pointer("/inline_keyboard")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(false)
}
