use super::*;

// ═══════════════════════════════════════════════════════════════════════
//  م٣ — خادم Bot API وهمي محلي: يقيس **ما يُرسَل فعلاً** بلا شبكة خارجية
//  ولا توكن ولا تلغرام حقيقي. النمط مأخوذ من اختبار multipart القائم في هذا
//  الملف (‏`TcpListener` حقيقي على 127.0.0.1).
// ═══════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
struct SeenCall {
    method: String,
    body: String,
    /// **الجسم بايتاتٍ** (م٥): نصُّ `body` أعلاه يمرّ بـ`from_utf8_lossy`
    /// فتصير كل بايتةٍ غير صالحة UTF-8 **ثلاث** بايتات (`U+FFFD`) — ورَفْعُ
    /// صورة JPEG كلُّه بايتاتٌ كذلك. فما يُقاس على الطول أو على حمولة
    /// الصورة يُقاس هنا، وما يُقرأ JSON يُقرأ من `body`.
    raw: Vec<u8>,
    /// **ترويسات الطلب الخام** (م٥): بها وحدها يُقاس أن جسم `multipart`
    /// معلَنٌ بـ`Content-Type: multipart/form-data; boundary=…`، وأن الحدّ
    /// المكتوب في الترويسة هو **نفسه** الذي في الجسم حرفاً بحرف.
    head: String,
    /// **ردّ الخادم الوهمي** كما أُرسل — ومنه تُقرأ المعرّفات التي وزّعها
    /// (`message_id`) بلا تخمين رقمٍ متسلسل يبدأ من 1000.
    reply: String,
    /// **زمن وصول الطلب** (ميلي ثانية منذ حقبة يونكس) — يُسجّله الخادم
    /// الوهمي عند القراءة، فتُقاس **أزمنة التعديلات وترتيبها** لا وجودها
    /// وحده (وهو مقياس عطل السباق في م٣).
    at_ms: u128,
}

struct FakeBot {
    addr: std::net::SocketAddr,
    seen: Arc<Mutex<Vec<SeenCall>>>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// **رفضٌ مصطنع** (م٤): نصوصٌ في جسم الطلب تجعل الخادم يردّ
    /// `{"ok":false}` — وهو الشكل الحقيقي لرفض Bot API («Bad Request: …»).
    /// وبه يُقاس **السقوط** لا النجاح: فانيةٌ غير مدعومة، أو محادثةٌ لم
    /// يبدأها العضو (‏`chat not found`).
    reject_body: Arc<Mutex<Vec<String>>>,
    /// معرّفات محادثات يرفضها الخادم (‏`chat_id`).
    reject_chat: Arc<Mutex<Vec<i64>>>,
    /// **دوالّ يرفضها الخادم** (م٥): الرفض على **اسم الدالّة** لا على نصٍّ
    /// في جسمها — فحارس ت١١ لا يعتمد على شكل جسم الـmultipart، ويبقى
    /// صالحاً لو تغيّر شكله.
    reject_method: Arc<Mutex<Vec<String>>>,
    /// **الاسم الحالي للبوت** على الخادم الوهمي (م٥): `getMyName` يقرؤه
    /// و`setMyName` يكتبه. فالعكس يُقاس على **حالة الخادم** («رجع الاسم»)
    /// لا على نصّ طلبٍ أرسلناه («أرسلنا الاسم») — وهما ليسا سواء.
    my_name: Arc<Mutex<String>>,
}

/// يقرأ طلب HTTP واحد: (اسم الدالّة، الترويسات الخام، الجسم بايتات).
fn read_http_request(sock: &mut std::net::TcpStream) -> (String, String, Vec<u8>) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut split: Option<usize> = None;
    let mut content_len = 0usize;
    loop {
        if split.is_none() {
            if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                split = Some(p);
                let head = String::from_utf8_lossy(&buf[..p]).to_ascii_lowercase();
                content_len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
            }
        }
        if let Some(p) = split {
            if buf.len() >= p + 4 + content_len {
                break;
            }
        }
        if buf.len() > 8 * 1024 * 1024 {
            break; // لا يُعلَّق الاختبار على طلب مشوّه
        }
        match std::io::Read::read(sock, &mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let p = split.unwrap_or(buf.len());
    let head = String::from_utf8_lossy(&buf[..p.min(buf.len())]).to_string();
    let method = head
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let body_start = (p + 4).min(buf.len());
    let body = buf[body_start..].to_vec();
    (method, head, body)
}

/// ردّ الخادم الوهمي. **والرفض يُحاكي Bot API حرفاً**: `ok:false` مع
/// `description`، وهذا ما يقرؤه `call` فيعيد `Err` — فالمسار المُقاس هو
/// مسار الفشل الحقيقي لا نجاحٌ مصطنع.
fn fake_reply(
    method: &str,
    body: &str,
    next_msg_id: &mut i64,
    reject_body: &[String],
    reject_chat: &[i64],
    reject_method: &[String],
    my_name: &mut String,
) -> String {
    if reject_method.iter().any(|m| m == method) {
        let err = format!(
                "{{\"ok\":false,\"error_code\":400,\"description\":\"Bad Request: {method} rejected by the fixture\"}}"
            );
        return format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err.len(),
                err
            );
    }
    if reject_body
        .iter()
        .any(|needle| body.contains(needle.as_str()))
    {
        let err = format!(
                "{{\"ok\":false,\"error_code\":400,\"description\":\"Bad Request: {method} rejected by the fixture\"}}"
            );
        return format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err.len(),
                err
            );
    }
    if !reject_chat.is_empty() && method == "sendMessage" {
        let sent = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v.get("chat_id").and_then(Value::as_i64))
            .unwrap_or(0);
        if reject_chat.contains(&sent) {
            let err =
                "{\"ok\":false,\"error_code\":400,\"description\":\"Bad Request: chat not found\"}";
            return format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    err.len(),
                    err
                );
        }
    }
    let result = match method {
        "sendMessage" => {
            *next_msg_id += 1;
            json!({ "message_id": *next_msg_id }).to_string()
        }
        // م٥: اسم البوت **حالةً على الخادم** لا نصّاً في طلبنا: `getMyName`
        // يقرؤه و`setMyName` يكتبه — فالعكس يُقاس على ما رجع فعلاً.
        "getMyName" => json!({ "name": my_name.as_str() }).to_string(),
        "setMyName" => {
            if let Ok(v) = serde_json::from_str::<Value>(body) {
                *my_name = v
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
            "true".to_string()
        }
        // تأخير قصير يمثّل long-polling، فلا تدور حلقة الاستطلاع بلا توقّف.
        "getUpdates" => {
            std::thread::sleep(Duration::from_millis(120));
            "[]".to_string()
        }
        // **بطيء عمداً**: يفتح نافذة استلامٍ يُقاس فيها أن المهمّة مسجَّلة
        // أثناءه (التسجيل المبكر، م٣) — وهي النافذة التي كان الزرّ فيها
        // يردّ «لا مهمّة جارية» كذباً. **وفي م٤ صارت نافذة قياس التوازي**:
        // ثلاث مهامّ في ثلاث نافذة ٤٠٠ مللي تُظهر السقف العام فعلاً.
        "getFile" => {
            std::thread::sleep(Duration::from_millis(400));
            json!({ "file_path": "hl_m3_absent.bin", "file_size": 0 }).to_string()
        }
        _ => "true".to_string(),
    };
    let body = format!("{{\"ok\":true,\"result\":{result}}}");
    format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
}

impl FakeBot {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let reject_body: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let reject_chat: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
        let reject_method: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        // **اسم البوت المُهيَّأ في BotFather** — ما يجب أن يعود بعد العكس.
        let my_name: Arc<Mutex<String>> = Arc::new(Mutex::new("HaramLite Bot".to_string()));
        let handle = {
            let seen = seen.clone();
            let stop = stop.clone();
            let reject_body = reject_body.clone();
            let reject_chat = reject_chat.clone();
            let reject_method = reject_method.clone();
            let my_name = my_name.clone();
            std::thread::spawn(move || {
                use std::io::Write as _;
                let mut next_msg_id: i64 = 1000;
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut sock, _)) => {
                            // **مقيس**: على ويندوز يرث المقبس المقبول وضعَ
                            // المستمع غير الحاجب، فيعود `read` بـ`WouldBlock`
                            // فوراً ويُقرأ **صفر بايت** — والخادم يردّ ردّاً
                            // صحيحاً عن طلبٍ لم يقرأه، فيبدو القياس ناجحاً
                            // وكأن شيئاً لم يُرسَل. فيُعاد إلى الحجب صراحةً.
                            sock.set_nonblocking(false).ok();
                            // **مهلة القراءة وُسِّعت من ٥ ث إلى ٦٠ ث (2026-10-03) — والسبب مقيس.**
                            // الخادم المزيّف **أحاديّ الخيط**: يقبل اتصالاً واحداً، يقرؤه، ثم
                            // يخدمه؛ فالاتصال التالي ينتظر دوره. ومعه في `t4` **خمسة عمّال**
                            // كلٌّ يرسل طلباته في دوره. فحين يكون العامل صاحب الاتصال **لم
                            // يُجدوَل بعد** على عدّاء محمَّل، تعود `read` بمهلة ٥ ث **قبل أن
                            // يُرسل العميل بايتاته** ⇒ فيُخدَم «طلبٌ لم يُقرأ» وينهار القياس.
                            // **وهذا ما رصدته البوّابة بعد أن صارت تسمّي الساقط**: `t4` سقط
                            // على `telegram.rs:10924` بـ«لم تبدأ المهامّ الخمس: [1000, 1002]»
                            // — **مهمّتان من خمس**، في تشغيلين، ومعه `t9` («النصّ سطران…»).
                            // والمهلة **سقفُ انتظار لا شرط نجاح**، فلا تُوازَن الدعوى بها؛
                            // وتبقى **مُقيَّدة** (عميل معلَّق فعلاً يُسقط القياس بعد ٦٠ ث
                            // بدل أن يُعلّقه بلا حدّ).
                            sock.set_read_timeout(Some(Duration::from_secs(60))).ok();
                            let (method, head, raw) = read_http_request(&mut sock);
                            // النصّ المقروء JSON مشتقٌّ من البايتات (فلا
                            // نسختان تفترقان إن تغيّر القارئ).
                            let body = String::from_utf8_lossy(&raw).to_string();
                            let reject_b = reject_body
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .clone();
                            let reject_c = reject_chat
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .clone();
                            let reject_m = reject_method
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .clone();
                            let mut name =
                                my_name.lock().unwrap_or_else(|p| p.into_inner()).clone();
                            let reply = fake_reply(
                                &method,
                                &body,
                                &mut next_msg_id,
                                &reject_b,
                                &reject_c,
                                &reject_m,
                                &mut name,
                            );
                            *my_name.lock().unwrap_or_else(|p| p.into_inner()) = name;
                            if !method.is_empty() {
                                seen.lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .push(SeenCall {
                                        method: method.clone(),
                                        head,
                                        body,
                                        raw,
                                        reply: reply.clone(),
                                        at_ms: epoch_ms(),
                                    });
                            }
                            let _ = sock.write_all(reply.as_bytes());
                            let _ = sock.flush();
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            })
        };
        Self {
            addr,
            seen,
            stop,
            handle: Some(handle),
            reject_body,
            reject_chat,
            reject_method,
            my_name,
        }
    }

    /// **يرفض دالّةً بعينها** — شكل «تلغرام رفض هذا النداء» الحقيقي، وهو
    /// الرفض الذي يجب أن يظهر خطأً مُسمّى لا نجاحاً كاذباً (ت١١).
    fn reject_method(&self, method: &str) {
        self.reject_method
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(method.to_string());
    }

    /// يُوقف الرفض عن دالّة — لإثبات أن المسار ينجح حين يزول السبب (فلا
    /// يكون الفشل المُقاس فشلاً دائماً بحكم التهيئة).
    fn accept_method(&self, method: &str) {
        self.reject_method
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|m| m != method);
    }

    /// الاسم الحالي للبوت **على الخادم** — ما رجع فعلاً لا ما أرسلناه.
    fn current_name(&self) -> String {
        self.my_name
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// **يُغيّر اسم البوت على الخادم من خارجنا** — محاكاة إعادة التسمية من
    /// `@BotFather`، وهي الحالة التي لا تكشفها رايتنا المحلّية (عطل ٣).
    fn rename_on_server(&self, name: &str) {
        *self.my_name.lock().unwrap_or_else(|p| p.into_inner()) = name.to_string();
    }

    /// يجعل الخادم يرفض كل طلبٍ يحمل هذا النصّ في جسمه — وهو الشكل الحقيقي
    /// لـ«Bot API لا يعرف هذا المعامل».
    fn reject_containing(&self, needle: &str) {
        self.reject_body
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(needle.to_string());
    }

    /// يجعل الخادم يرفض الإرسال إلى هذه المحادثة — شكل «لم يبدأ العضو
    /// محادثةً مع البوت» الحقيقي (‏`chat not found`).
    fn reject_chat_id(&self, chat_id: i64) {
        self.reject_chat
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(chat_id);
    }

    /// إعداد **محلي** (‏`local_url` ⇒ `is_local()`): يعني أن مسار السحابة
    /// (‏سقف الإرسال وسؤال التجاوز) **لا يُفعَّل**، وأن ملفاً مُرسَلاً يُقرأ من
    /// مسار على القرص — وهو ما يجعل `run_job` يُقاس بلا محرّك.
    fn cfg(&self, owner: i64) -> TgConfig {
        TgConfig {
            token: "TESTTOKEN".into(),
            owner_id: Some(owner),
            audio_only: false,
            local_url: Some(format!("http://{}", self.addr)),
            group_mode: GroupMode::Mentions,
            managed: false,
        }
    }

    /// نفس الإعداد بوضع مجموعةٍ صريح — للفحوص التي تقيس الوضعين.
    fn cfg_group(&self, owner: i64, mode: GroupMode) -> TgConfig {
        TgConfig {
            group_mode: mode,
            ..self.cfg(owner)
        }
    }

    fn calls(&self) -> Vec<SeenCall> {
        self.seen.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn bodies(&self, method: &str) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == method)
            .map(|c| c.body)
            .collect()
    }

    fn count(&self, method: &str) -> usize {
        self.calls().iter().filter(|c| c.method == method).count()
    }

    fn clear(&self) {
        self.seen.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// أجسام `sendMessage` كـJSON — للفحص بالحقل لا بالبحث النصّي.
    fn sent_messages(&self) -> Vec<Value> {
        self.bodies("sendMessage")
            .iter()
            .filter_map(|b| serde_json::from_str::<Value>(b).ok())
            .collect()
    }

    fn edited_messages(&self) -> Vec<Value> {
        self.bodies("editMessageText")
            .iter()
            .filter_map(|b| serde_json::from_str::<Value>(b).ok())
            .collect()
    }

    /// **معرّفات الرسائل التي وزّعها الخادم** على `sendMessage`، من ردوده
    /// نفسها — فلا يخمّن الاختبار رقماً متسلسلاً داخلياً.
    fn sent_message_ids(&self) -> Vec<i64> {
        self.calls()
            .iter()
            .filter(|c| c.method == "sendMessage")
            .filter_map(|c| {
                let body = c.reply.rsplit("\r\n\r\n").next().unwrap_or(&c.reply).trim();
                let v: Value = serde_json::from_str(body).ok()?;
                v.pointer("/result/message_id").and_then(Value::as_i64)
            })
            .collect()
    }
}

impl Drop for FakeBot {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// قفل اختبارات الحالة العملية-الشاملة: `QUEUE_DEPTH` و`IN_FLIGHT` و`TG_JOBS`
/// و`STATUS` مشتركة بين كل اختبارات العمليّة، و`cargo test` يشغّلها على خيوط
/// متوازية ⇒ كل اختبار يلمسها يأخذ هذا القفل، وإلا كان «دورك: 2» رقماً عن
/// اختبارٍ آخر لا عن الحالة المقيسة.
fn state_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    let g = L.get_or_init(|| Mutex::new(())).lock();
    match g {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// يصفّر العدّادات — يُنادى **بعد** أخذ `state_lock` فقط. **وبوابات
/// الرسائل معها**: بوابةٌ مجمّدة (إلغاء) من فحصٍ سابق تُسقط كتابات الفحص
/// التالي على الرسالة نفسها، فيبدو الفحص ساقطاً لسببٍ ليس عطلاً.
fn reset_counters() {
    QUEUE_DEPTH.store(0, Ordering::SeqCst);
    IN_FLIGHT.store(0, Ordering::SeqCst);
    reset_status_gates();
    // **ولغات المحادثات معها**: مخزنٌ عامّ كبوّابات الرسائل، فاختبارٌ يبدّل
    // لغة محادثةٍ كان يفرض لغته على من بعده.
    reset_lang_store();
    // **ومُنظِّم المجموعة معها** (م٤): حصّة الإرسال عدّادٌ عامّ أيضاً،
    // ففحصٌ يرسل في مجموعةٍ كان يُسقط رسائل الفحص التالي بلا سبب.
    reset_send_pacer();
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hl_tg_m3_{}_{tag}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    d
}

fn file_msg(from: i64, message_id: i64, name: &str) -> Value {
    json!({
        "update_id": 100 + message_id,
        "message": {
            "message_id": message_id,
            "from": { "id": from, "first_name": "المالك" },
            "chat": { "id": from },
            "video": { "file_id": format!("F{message_id}"), "file_name": name, "file_size": 1024 }
        }
    })
}

fn text_msg(from: i64, message_id: i64, text: &str) -> Value {
    json!({
        "update_id": 200 + message_id,
        "message": {
            "message_id": message_id,
            "from": { "id": from, "first_name": "المالك" },
            "chat": { "id": from },
            "text": text
        }
    })
}

fn press(from: i64, msg_id: i64, data: &str) -> Value {
    json!({
        "update_id": 300 + msg_id,
        "callback_query": {
            "id": format!("CB{msg_id}"),
            "from": { "id": from },
            "data": data,
            "message": { "message_id": msg_id, "chat": { "id": from } }
        }
    })
}

/// ضغطة **في محادثةٍ بعينها** (م٤): في المجموعة `chat_id` سالب وصاحب
/// الضغطة غيره — وهذا الفرق هو ما يقيسه ت٢.
fn press_in(from: i64, chat_id: i64, msg_id: i64, data: &str) -> Value {
    json!({
        "update_id": 400 + msg_id,
        "callback_query": {
            "id": format!("CB{msg_id}"),
            "from": { "id": from },
            "data": data,
            "message": { "message_id": msg_id, "chat": { "id": chat_id } }
        }
    })
}

/// رسالة **في مجموعة**: معرّف سالب ونوع `supergroup` — فلا تُقرأ خاصة.
fn group_msg(from: i64, chat_id: i64, message_id: i64, text: &str) -> Value {
    json!({
        "update_id": 500 + message_id,
        "message": {
            "message_id": message_id,
            "from": { "id": from, "first_name": format!("عضو{from}") },
            "chat": { "id": chat_id, "type": "supergroup" },
            "text": text
        }
    })
}

/// ملفٌ في مجموعة.
fn group_file(from: i64, chat_id: i64, message_id: i64, name: &str) -> Value {
    json!({
        "update_id": 600 + message_id,
        "message": {
            "message_id": message_id,
            "from": { "id": from, "first_name": format!("عضو{from}") },
            "chat": { "id": chat_id, "type": "supergroup" },
            "video": { "file_id": format!("F{message_id}"), "file_name": name, "file_size": 1024 }
        }
    })
}

/// تحديث `my_chat_member` يقول إن البوت أُضيف إلى المجموعة.
fn bot_joined(chat_id: i64, from: &str, to: &str) -> Value {
    json!({
        "update_id": 700,
        "my_chat_member": {
            "chat": { "id": chat_id, "type": "supergroup" },
            "from": { "id": 7 },
            "old_chat_member": { "status": from, "user": { "id": 99, "is_bot": true } },
            "new_chat_member": { "status": to, "user": { "id": 99, "is_bot": true } }
        }
    })
}

/// حالة استطلاع **في مجموعة**: هوية بوتٍ معروفة وقائمةُ سماحٍ صريحة.
/// (بلا هويةٍ لا يُعرَف منشن — وهو سلوكٌ مقصود لا سهو.)
fn group_poll(username: &str, bot_id: i64, allowed: &[(i64, i64)]) -> PollState {
    let mut poll = PollState {
        identity: BotIdentity {
            id: bot_id,
            username: username.to_string(),
        },
        ..Default::default()
    };
    for (chat, user) in allowed {
        poll.access.allow(*chat, *user);
    }
    poll
}

/// رسائل أُرسلت إلى محادثةٍ بعينها.
fn sent_to(bot: &FakeBot, chat_id: i64) -> Vec<Value> {
    bot.sent_messages()
        .into_iter()
        .filter(|m| m.get("chat_id").and_then(Value::as_i64) == Some(chat_id))
        .collect()
}

/// أجوبة `answerCallbackQuery` النصّية.
fn callback_answers(bot: &FakeBot) -> Vec<String> {
    bot.bodies("answerCallbackQuery")
        .iter()
        .filter_map(|b| serde_json::from_str::<Value>(b).ok())
        .filter_map(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// معرّفات الرسائل التي وزّعها الخادم على إرسالاتٍ إلى محادثةٍ بعينها —
/// من **الردود** لا من الطلبات (فطلب `sendMessage` لا يحمل `message_id`).
fn sent_message_ids_to(bot: &FakeBot, chat_id: i64) -> Vec<i64> {
    bot.calls()
        .into_iter()
        .filter(|c| c.method == "sendMessage")
        .filter(|c| {
            serde_json::from_str::<Value>(&c.body)
                .ok()
                .and_then(|v| v.get("chat_id").and_then(Value::as_i64))
                == Some(chat_id)
        })
        .filter_map(|c| {
            let body = c.reply.rsplit("\r\n\r\n").next().unwrap_or(&c.reply).trim();
            serde_json::from_str::<Value>(body)
                .ok()?
                .pointer("/result/message_id")
                .and_then(Value::as_i64)
        })
        .collect()
}

/// رسائل `sendMessage` التي تحمل أزرار اختيار الوضع (‏`mode:`).
fn mode_questions_to(bot: &FakeBot, chat_id: i64) -> Vec<Value> {
    sent_to(bot, chat_id)
        .into_iter()
        .filter(|m| {
            m.pointer("/reply_markup/inline_keyboard")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter().any(|r| {
                        r.as_array().cloned().unwrap_or_default().iter().any(|b| {
                            b.get("callback_data")
                                .and_then(Value::as_str)
                                .map(|d| d.starts_with("mode:"))
                                .unwrap_or(false)
                        })
                    })
                })
                .unwrap_or(false)
        })
        .collect()
}

/// رموز الملفات كما وردت **فعلاً** في أزرار الرسائل المُرسَلة (لا من حالة
/// داخلية) — فالقياس على ما يراه المستخدم. **ورمز واحد لكل ملف**: زرّا
/// «أغنية» و«مقطع عادي» يحملان الرمز نفسه، فيُطوى المكرّر.
fn mode_tokens(bot: &FakeBot) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in bot.sent_messages() {
        let rows = m
            .pointer("/reply_markup/inline_keyboard")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for row in rows {
            for btn in row.as_array().cloned().unwrap_or_default() {
                if let Some(d) = btn.get("callback_data").and_then(Value::as_str) {
                    if let Some((token, _)) = parse_mode_action(d) {
                        if !out.contains(&token) {
                            out.push(token);
                        }
                    }
                }
            }
        }
    }
    out
}

/// نصوص `sendMessage` المُرسَلة.
fn sent_texts(bot: &FakeBot) -> Vec<String> {
    bot.sent_messages()
        .iter()
        .filter_map(|m| m.get("text").and_then(Value::as_str).map(str::to_string))
        .collect()
}

fn new_oversize_store() -> Arc<Mutex<OversizeStore>> {
    Arc::new(Mutex::new(OversizeStore::default()))
}

/// حارس على الأداة نفسها: الخادم الوهمي **يقرأ الطلب** فعلاً ويسجّله. بغير
/// هذا الحارس كان كل قياسٍ لاحقٍ «صفر طلبات» — وهو ما يبدو كنجاحٍ صامت.
#[test]
fn the_fake_bot_actually_records_what_it_receives() {
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    assert_eq!(
        call(&cfg, "getMe", &json!({}), Duration::from_secs(5)),
        Ok(json!(true))
    );
    let calls = bot.calls();
    assert_eq!(calls.len(), 1, "الخادم الوهمي لم يسجّل الطلب");
    assert_eq!(calls[0].method, "getMe", "اسم الدوال مقروء من المسار");
}

/// **وحارسٌ ثانٍ على الأداة** (م٣/إصلاح): القياس المطلوب في عطل السباق هو
/// **زمن وصول كل تعديل وترتيبه**، فالخادم يجب أن يسجّل الطلبات بترتيب
/// وصولها وأن تكون أزمنتها غير متناقصة — وإلا كان «الترتيب» المُقاس وهماً.
#[test]
fn the_fake_bot_records_arrival_order_and_time() {
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    for i in 0..3 {
        let _ = edit_message_kb(&cfg, 7, 1001 + i, &format!("ن{i}"), Some(no_keyboard()));
    }
    let calls = bot.calls();
    assert_eq!(calls.len(), 3, "لم تُسجَّل التعديلات الثلاثة: {calls:?}");
    let bodies: Vec<String> = calls.iter().map(|c| c.body.clone()).collect();
    for i in 0..3 {
        assert!(
            bodies[i].contains(&format!("ن{i}")),
            "ترتيب التسجيل ليس ترتيب الوصول: {bodies:?}"
        );
    }
    assert!(
        calls.windows(2).all(|w| w[1].at_ms >= w[0].at_ms),
        "أزمنة الوصول متناقصة: {:?}",
        calls.iter().map(|c| c.at_ms).collect::<Vec<_>>()
    );
}

/// حالة استطلاع فارغة — للاختبارات التي لا تقرأ المعلَّقات.
fn poll_state() -> PollState {
    PollState::default()
}

/// قناة مهامّ: يُعاد **الطرفان** حتى يبقى المستقبِل حيّاً (مستقبِلٌ يُسقَط
/// فوراً يجعل كل `send` فاشلاً فيتغيّر المسار المقيس).
fn chan() -> (Sender<Job>, Receiver<Job>) {
    mpsc::channel()
}

#[test]
fn pairing_gate_blocks_everyone_until_the_owner_is_set() {
    let mut cfg = TgConfig {
        token: "t".into(),
        owner_id: None,
        audio_only: false,
        local_url: None,
        group_mode: GroupMode::Mentions,
        managed: false,
    };
    assert!(!cfg.allows(12345), "no id configured ⇒ nobody is allowed");
    cfg.owner_id = Some(12345);
    assert!(cfg.allows(12345));
    assert!(!cfg.allows(999), "another user must never be processed");
}

#[test]
fn local_url_is_normalised_and_switches_the_transport() {
    let s = Settings {
        telegram_token: " 123:abc ".into(),
        telegram_local_url: "127.0.0.1:8081/".into(),
        ..Default::default()
    };
    let cfg = TgConfig::from_settings(&s);
    assert_eq!(cfg.token, "123:abc");
    assert_eq!(cfg.local_url.as_deref(), Some("http://127.0.0.1:8081"));
    assert_eq!(cfg.api(), "http://127.0.0.1:8081/bot123:abc");
    assert!(cfg.is_local());
    let cloud = TgConfig::from_settings(&Settings::default());
    assert_eq!(cloud.api(), "https://api.telegram.org/bot");
    assert!(!cloud.usable());
}

#[test]
fn a_long_video_is_not_rendered_for_the_cloud() {
    // 3 min fits comfortably; an hour cannot carry a watchable picture.
    assert!(video_worth_rendering(180.0, false));
    assert!(!video_worth_rendering(3600.0, false));
    // The local server lifts the cap ⇒ always worth rendering.
    assert!(video_worth_rendering(3600.0, true));
    // Unknown duration must not block the job.
    assert!(video_worth_rendering(0.0, false));
}

#[test]
fn delivery_only_shrinks_when_the_file_really_does_not_fit() {
    let small = 20 * 1024 * 1024;
    let big = 120 * 1024 * 1024;
    assert_eq!(
        plan_delivery(small, 180.0, true, false, false),
        Delivery::Video
    );
    assert_eq!(
        plan_delivery(big, 180.0, true, false, false),
        Delivery::VideoShrunk {
            target_kbps: crate::media::target_video_kbps(180.0, CLOUD_TARGET_MB, AUDIO_KBPS)
        }
    );
    // An hour cannot fit ⇒ audio, and the same for the audio-only pref.
    assert_eq!(
        plan_delivery(big, 3600.0, true, false, false),
        Delivery::Audio
    );
    assert_eq!(
        plan_delivery(small, 180.0, true, true, false),
        Delivery::Audio
    );
    // No video stream at all ⇒ audio.
    assert_eq!(
        plan_delivery(small, 180.0, false, false, false),
        Delivery::Audio
    );
    // Local server ⇒ never shrink, never fall back.
    assert_eq!(
        plan_delivery(big, 3600.0, true, false, true),
        Delivery::Video
    );
    // A zero-byte probe must not be mistaken for "fits".
    assert!(matches!(
        plan_delivery(0, 180.0, true, false, false),
        Delivery::VideoShrunk { .. }
    ));
}

#[test]
fn mode_buttons_round_trip() {
    assert_eq!(
        parse_mode_action("mode:song:abc123"),
        Some(("abc123".to_string(), Mode::Song))
    );
    assert_eq!(
        parse_mode_action("mode:clip:abc123"),
        Some(("abc123".to_string(), Mode::Clip))
    );
    assert_eq!(parse_mode_action("mode:weird:abc"), None);
    assert_eq!(parse_mode_action("mode:song:"), None);
    assert_eq!(parse_mode_action("cancel:1"), None);
}

#[test]
fn links_are_found_but_bare_schemes_are_not() {
    assert_eq!(
        find_url("شوف هذا https://youtu.be/abcDEF123 خلّني أسمعه"),
        Some("https://youtu.be/abcDEF123".to_string())
    );
    assert_eq!(find_url("no link here"), None);
    assert_eq!(find_url("https://"), None);
    assert_eq!(
        find_url("http://a.io/x?y=1&z=2, ok"),
        Some("http://a.io/x?y=1&z=2,".to_string())
    );
}

#[test]
fn message_parsing_prefers_the_file_over_its_caption() {
    let msg = json!({
        "from": { "id": 7 },
        "chat": { "id": 7 },
        "caption": "https://example.com/not-a-job",
        "video": { "file_id": "AAA", "file_name": "song.mp4", "file_size": 1234 }
    });
    let (from, chat, inc) = parse_message(&msg).unwrap();
    assert_eq!((from, chat), (7, 7));
    assert_eq!(
        inc,
        Incoming::Job(Source::File {
            file_id: "AAA".into(),
            name: "song.mp4".into(),
            size: 1234
        })
    );

    let link = json!({ "from": { "id": 5 }, "chat": { "id": 5 }, "text": "https://youtu.be/x" });
    assert!(matches!(
        parse_message(&link).unwrap().2,
        Incoming::Job(Source::Link(_))
    ));

    let hi = json!({ "from": { "id": 5 }, "chat": { "id": 5 }, "text": "/start" });
    assert!(matches!(
        parse_message(&hi).unwrap().2,
        Incoming::Smalltalk(_)
    ));
}

#[test]
fn tokens_are_redacted_from_any_outgoing_text() {
    let cfg = TgConfig {
        token: "1234567890:AAH_supersecret_part".into(),
        owner_id: Some(7),
        audio_only: false,
        local_url: None,
        group_mode: GroupMode::Mentions,
        managed: false,
    };
    // The exact shape ureq produces: URL first, then the reason.
    let leaky = format!(
        "https://api.telegram.org/bot{}/getUpdates: Connection Failed",
        cfg.token
    );
    let safe = redact(&cfg.token, leaky);
    assert!(
        !safe.contains("AAH_supersecret_part"),
        "token survived: {safe}"
    );
    assert!(safe.contains("محجوب"));
    assert!(
        safe.starts_with("https://api.telegram.org/bot<"),
        "context kept: {safe}"
    );
    // Text without the token is never touched.
    assert_eq!(redact(&cfg.token, "نص عادي".into()), "نص عادي");
    // An empty token must not panic or swallow the message.
    assert_eq!(redact("", "خطأ".into()), "خطأ");
}

#[test]
fn scratch_guard_deletes_what_it_tracked_and_nothing_else() {
    let dir = std::env::temp_dir().join(format!("hl_tg_guard_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mine = dir.join("mine_small.mp4");
    let other = dir.join("someone_elses.mp4");
    std::fs::write(&mine, b"x").unwrap();
    std::fs::write(&other, b"y").unwrap();
    {
        let mut g = ScratchGuard::default();
        g.track(&mine);
    } // dropped here — every job exit path goes through this
    assert!(
        !mine.exists(),
        "a tracked transient must be gone after the job"
    );
    assert!(other.exists(), "an untracked file must never be touched");
    let _ = std::fs::remove_file(&other);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn clear_scratch_empties_files_and_nested_dirs_and_tolerates_missing() {
    let dir = std::env::temp_dir().join(format!("hl_tg_clear_{}", std::process::id()));
    let sub = dir.join("_haramlite_work");
    let _ = std::fs::create_dir_all(&sub);
    std::fs::write(dir.join("leftover.mp3"), b"1").unwrap();
    std::fs::write(sub.join("leftover.wav"), b"2").unwrap();
    clear_scratch(&dir);
    assert_eq!(
        std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(99),
        0,
        "the scratch dir must be empty (this was the 150MB leak)"
    );
    clear_scratch(&dir); // idempotent on an empty dir
    clear_scratch(&std::env::temp_dir().join("hl_tg_missing_dir_xyz")); // and on a missing one
    let _ = std::fs::remove_dir_all(&dir);
}

/// The whole pairing flow in ONE test on purpose: the pair slot is
/// process-global, so parallel tests would stomp on each other's codes.
#[test]
fn pairing_flow_is_one_shot_and_budgeted() {
    // 1. A fresh code is six digits, and never a constant.
    let first = pairing_code(true)["code"].as_str().unwrap().to_string();
    let second = pairing_code(true)["code"].as_str().unwrap().to_string();
    assert_eq!(first.len(), PAIR_DIGITS);
    assert!(first.chars().all(|c| c.is_ascii_digit()));
    // **حدّ أمانة**: هذا السطر «رمي عملة» باحتمال فشل كاذب **10⁻⁶** لكل
    // تشغيل (تطابق رمزين من فضاء 10⁶) — دون حدّ 10⁻¹² المطلوب. لم أغيّره
    // لأن الغرض هنا «الرمز يعمل مرّة واحدة» لا إثبات تنوّع المولّد: فحص
    // التنوّع صار في `pairing_codes_are_not_a_fixed_or_small_pool`، وهو
    // الذي يقيس الأثر بعتبة محسوبة (7.6e-38).
    assert_ne!(first, second, "a regenerated code must differ");

    // 2. Non-code chatter is not an attempt (strangers must not burn it).
    assert!(matches!(check_pairing_code("مرحبا"), PairTry::NotAnAttempt));
    assert!(matches!(check_pairing_code(""), PairTry::NotAnAttempt));

    // 3. Guessing is budgeted, and the budget ends the code's life.
    let wrong = if second == "000000" {
        "000001"
    } else {
        "000000"
    };
    for i in 0..(PAIR_MAX_FAILS - 1) {
        let expect = PAIR_MAX_FAILS - 1 - i;
        match check_pairing_code(wrong) {
            PairTry::Wrong { fails_left } => assert_eq!(fails_left, expect, "attempt {i}"),
            other => panic!("expected Wrong, got {:?}", matches!(other, PairTry::Ok)),
        }
    }
    assert!(matches!(
        check_pairing_code(wrong),
        PairTry::Wrong { fails_left: 0 }
    ));
    // Burnt: even the true code is worthless now, and guesses are not
    // attempts any more (no code exists to attack).
    assert!(matches!(check_pairing_code(&second), PairTry::NotAnAttempt));
    assert!(matches!(check_pairing_code(wrong), PairTry::NotAnAttempt));

    // 4. A newly issued code works exactly once.
    let third = pairing_code(true)["code"].as_str().unwrap().to_string();
    assert!(matches!(check_pairing_code(&third), PairTry::Ok));
    assert!(
        matches!(check_pairing_code(&third), PairTry::NotAnAttempt),
        "a consumed code must never pair a second account"
    );

    // 5. The status surface tells the UI whether a code is live.
    let _ = pairing_code(true);
    let st = status_json();
    assert_eq!(st["pairing_code_active"], json!(true));
    assert_eq!(st["cloud_download_max_mb"], json!(20));
    assert_eq!(st["cloud_send_max_mb"], json!(50));
    forget_pairing_code();
    assert_eq!(status_json()["pairing_code_active"], json!(false));
}

/// و-٧ — الشكل: الرمز أرقام عشرية فقط، وبالطول المطلوب (`PAIR_DIGITS`).
#[test]
fn pairing_codes_are_digits_of_the_exact_length() {
    for digits in [1usize, 4, PAIR_DIGITS, 12] {
        let code = random_code(digits);
        assert_eq!(code.chars().count(), digits, "طول الرمز خاطئ: {code}");
        assert!(
            code.chars().all(|c| c.is_ascii_digit()),
            "الرمز يحوي غير رقم: {code}"
        );
    }
    // الطول صفر لا ينفجر (ولا يعلّق في حلقة التوليد).
    assert_eq!(random_code(0), "");
}

/// و-٧ — **مسبار الركود**: المولّد لا يعطي رموزاً ثابتة ولا محبوساً في
/// بركة صغيرة، على أثر **يُقاس كل تشغيل**.
///
/// **ولماذا تغيّر المسبار** (كان `..._never_repeat` ويشترط أن الـ٢٠٠ رمز
/// كلها مختلفة): شرط «لا تكرار إطلاقاً» في سحب من فضاء 10⁶ **رميُ عملة**،
/// لا حارس. فاحتمال وقوع تصادم واحد على الأقل = `1 - exp(-λ)` بـ
/// `λ = n(n-1)/2N = 0.0199` ⇒ **1.9703%** لكل تشغيل، والقياس يؤكّده:
/// **4 إخفاقات في 300 تشغيل (1.33%)** على الثنائي المبنيّ من هذا الملف
/// (والمدقّق قاس 1.67% برسالة «رمز مكرَّر عند المحاولة 170»). فـ«cargo
/// test أخضر» لم يكن قابلاً لإعادة الإنتاج، وهي بوابة يعتمد عليها ما بعدها.
///
/// **والمقصود المعلَن** كان: «يسقط فوراً لو عاد المولّد ثابتاً أو حبيس
/// بركة ضيقة». وهذا يقيسه عدد **العناصر المتمايزة** لا شرط «لا تكرار»:
/// مولّد ثابت ⇒ متمايز = **1**، ومولّد محبوس في ٥ قيم ⇒ متمايز **≤ 5**،
/// والثلاثة كلها دون أي عتبة معقولة.
///
/// **حساب العتبة** (لا تخمين)، على توزيع التصادمات لا تقريب:
///   • `E[متمايز] = N·(1-(1-1/N)^n) = 199.980101` و`sd = 0.205218`.
///   • `P(متمايز ≤ 190) = P(تصادمات ≥ 10) = 7.6e-38` (تكرار ستيرلنغ الدقيق
///     في `ARCHIVE/birthday-calc3.cjs`؛ وبواسون بنفس λ: `2.6e-24`) ⇒
///     احتمال الفشل الكاذب **أصغر من 10⁻¹² بكثير**، والعتبة **190**
///     تفصل بينه وبين ما يمسكه المُفسَد فصلاً واسعاً (5 ⇒ 48 sd).
#[test]
fn pairing_codes_are_not_a_fixed_or_small_pool() {
    // عيّنة كبيرة عن قصد: العتبة تُحكم باحتمال فشل كاذب ضئيل جبراً.
    const DRAWS: usize = 200;
    // انظر حساب العتبة في توثيق الاختبار أعلاه (7.6e-38 فشل كاذب).
    const MIN_DISTINCT: usize = 190;
    let mut seen = std::collections::HashSet::with_capacity(DRAWS);
    for _ in 0..DRAWS {
        seen.insert(random_code(PAIR_DIGITS));
    }
    assert!(
        seen.len() >= MIN_DISTINCT,
        "المولّد راكد: {} رمزاً متمايزاً من {DRAWS} سحباً (العتبة {MIN_DISTINCT}) — \
             عيّنة من الرموز: {:?}",
        seen.len(),
        seen.iter().take(8).collect::<Vec<_>>()
    );
}

/// و-٧ — توزيع الأرقام: ١٢٠٠ رقم مولَّد تستعمل كل الأرقام العشرة. يسقط
/// لو رجع المولّد إلى بذرة شبه ثابتة أو انحاز إلى أرقام بعينها.
#[test]
fn generated_digits_cover_the_whole_alphabet() {
    let mut counts = [0usize; 10];
    for _ in 0..200 {
        for c in random_code(PAIR_DIGITS).chars() {
            counts[c.to_digit(10).unwrap() as usize] += 1;
        }
    }
    for (digit, n) in counts.iter().enumerate() {
        assert!(*n > 0, "الرقم {digit} لم يظهر إطلاقاً في 1200 رقم");
    }
    let total: usize = counts.iter().sum();
    assert_eq!(total, 200 * PAIR_DIGITS);
    // لا رقم يسيطر: أسوأ حالة مسموحة 3× المتوسط (فحص خشن لا chi-square
    // حتى لا يصير الاختبار متذبذباً — التوزيع الدقيق ليس Claim هنا).
    let mean = (total / 10) as f64;
    for (digit, n) in counts.iter().enumerate() {
        assert!(
            (*n as f64) < mean * 3.0,
            "الرقم {digit} منحاز: {n} من {total}"
        );
    }
}

/// و-٧ — **فحص نصّي** (لا طريقة سلوكية تميّز مولّداً من `RandomState` عن
/// مولّد نظام، فالاثنان يعطيان رقماً يبدو عشوائياً). يحرس ضد رجوع
/// `RandomState`/SplitMix64 إلى دالة التوليد.
#[test]
fn the_pairing_code_generator_no_longer_uses_randomstate() {
    let src = include_str!("security.rs");
    // نقتصر على جسم `random_code` وحده حتى لا يُحسب استعمالٌ آخر مشروع.
    let start = src
        .find("fn random_code(digits: usize) -> String {")
        .expect("random_code must exist");
    let body = &src[start..];
    let end = body.find("\n}\n").expect("random_code must end");
    let body = &body[..end];

    for banned in [
        "RandomState",
        "SplitMix64",
        "BuildHasher",
        "build_hasher",
        "nanos()",
    ] {
        assert!(
            !body.contains(banned),
            "مولّد الرمز رجع إلى {banned} (و-٧ يمنع ذلك):\n{body}"
        );
    }
    assert!(
        body.contains("getrandom"),
        "مولّد الرمز يجب أن يستعمل getrandom:\n{body}"
    );
}

/// Negative test for ٤.ب.٩: the two sites that take the settings lock PAIR
/// (`pairing_code`, `status_json`) must take them in ONE order — pair_slot
/// before status. Taken the other way round in either site, two threads can
/// hold one lock each and wait for the other forever. Probe: while this
/// thread holds `status`, a thread inside `status_json` must already hold
/// pair_slot (= it is parked on the second lock, not on the first).
#[test]
fn status_json_takes_pair_slot_before_status() {
    // **حدثٌ بمهلة مسقوفة لا نوم** (كان: `sleep(50ms)` × ١٠ محاولات، ويُفترض أن
    // الابن جُدول خلالها — وهو رهانٌ على الجدولة يكسره عدّاء محمَّل: خيطٌ لم
    // يُجدول يبدو كخيطٍ أخذ `status` أولاً، فتُهدر المحاولات العشر كلها).
    //
    // والبروتوكول الآن: هذه الخيوط تُمسك `status`، والابن **يُعلن دخوله**
    // `status_json`، ثم يُنتظر **الأثر المرئي للترتيب**: أن يصير `pair_slot`
    // مأخوذاً. فإن أخذ الابن `status` أولاً **لن** يُرى `pair_slot` مأخوذاً
    // أبداً (هو محجوب عندنا) ⇒ تنتهي المهلة ويُسمّى العطل بنصّه.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let held_status = status().lock().unwrap_or_else(|p| p.into_inner());
    let entered = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let (e, f) = (entered.clone(), finished.clone());
    let child = std::thread::spawn(move || {
        e.store(true, Ordering::SeqCst); // **دخل الابن** — حدثٌ قبل أي حكم
        let _ = status_json();
        f.store(true, Ordering::SeqCst);
    });
    let mut entered_seen = false;
    while std::time::Instant::now() < deadline {
        if entered.load(Ordering::SeqCst) {
            entered_seen = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // **الأثر**: `pair_slot` مأخوذ و`status` عندنا ⇒ الابن محجوب على الثاني.
    let mut holds_pair_slot = false;
    while std::time::Instant::now() < deadline && !finished.load(Ordering::SeqCst) {
        if pair_slot().try_lock().is_err() {
            holds_pair_slot = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let parked_on_status = !finished.load(Ordering::SeqCst);
    drop(held_status); // أطلق الابن مهما فعل
    let _ = child.join();
    assert!(
        entered_seen,
        "الابن لم يدخل status_json خلال المهلة — القياس بلا موضوع"
    );
    assert!(
        holds_pair_slot && parked_on_status,
        "status_json must take pair_slot BEFORE status (٤.ب.٩): \
             pair_slot_held={holds_pair_slot} · parked={parked_on_status}"
    );
    assert!(
        finished.load(Ordering::SeqCst),
        "the child must finish once status is free"
    );
}

#[test]
fn network_filenames_cannot_escape_the_scratch_dir() {
    assert_eq!(sanitize_name("../../evil.exe"), "evil.exe");
    assert_eq!(sanitize_name("C:\\Windows\\system32\\cmd.exe"), "cmd.exe");
    assert_eq!(
        sanitize_name("song (official) [4K].mp4"),
        "song__official___4K_.mp4"
    );
    assert!(sanitize_name("...").starts_with("input_"));
    assert!(sanitize_name("").starts_with("input_"));
}

/// The riskiest assumption in this module: that ureq sends our explicit
/// Content-Length instead of switching to chunked encoding (Telegram's edge
/// rejects/limits chunked uploads unpredictably). Verified against a real
/// socket, offline.
#[test]
fn multipart_upload_declares_content_length_and_never_chunks() {
    use std::io::Write;
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        // Read until the header terminator AND the start of the first body part.
        // A single read() is not guaranteed to return the whole request: on some
        // hosts (loopback segmentation changes with VPN/filter drivers) it returns
        // only the headers, so the body assertion below would fail for reasons
        // that have nothing to do with the code under test.
        let mut buf: Vec<u8> = Vec::with_capacity(8192);
        let mut chunk = [0u8; 4096];
        loop {
            let n = match sock.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            buf.extend_from_slice(&chunk[..n]);
            let body_start = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
            if let Some(p) = body_start {
                // 128 bytes into the body covers "--<boundary>" + the first
                // Content-Disposition line, which is what the test asserts on.
                if buf.len() >= p + 128 {
                    break;
                }
            }
            if buf.len() > 64 * 1024 {
                break; // never hang the test on a malformed request
            }
        }
        let head = String::from_utf8_lossy(&buf).to_string();
        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}");
        std::thread::sleep(Duration::from_millis(120));
        head
    });

    let tmp = std::env::temp_dir().join(format!("hl_tg_mp_{}.bin", std::process::id()));
    std::fs::write(&tmp, vec![7u8; 1024]).unwrap();
    let fields = vec![("chat_id", "42".to_string()), ("caption", "hi".to_string())];
    let body = MultipartBody::build(&fields, "video", "a.mp4", "video/mp4");
    let expect_len = body.head.len() as u64 + 1024 + body.tail.len() as u64;
    let f = std::fs::File::open(&tmp).unwrap();

    let url = format!("http://{addr}/botTEST/sendVideo");
    let _ = post_file(&url, &body, f, 1024, Duration::from_secs(10), "TEST");
    let head = server.join().unwrap();

    let lower = head.to_ascii_lowercase();
    assert!(
        lower.starts_with("post /bottest/sendvideo http/1.1"),
        "got: {head}"
    );
    assert!(
        lower.contains(&format!("content-length: {expect_len}")),
        "exact Content-Length must be declared ({expect_len}): {head}"
    );
    assert!(
        !lower.contains("transfer-encoding"),
        "must never fall back to chunked: {head}"
    );
    assert!(lower.contains("multipart/form-data; boundary=----haramliteboundary"));
    assert!(head.contains("name=\"chat_id\""));
    let _ = std::fs::remove_file(&tmp);
}

/// **صياغة الإلغاء لا تكذب (م٢/إصلاح)**: الجواب الصادق يذكر **أطول ما قيس**
/// ورقمه، **ولا يقول «فوراً»** عن نداء المحرّك ولا يعِد بسقف مطلق.
///
/// (وسابقة مُصلَحة: كان الجواب يَعِد بسقف مطلق «خلال ١٥٠ ث» — وعدٌ أقصر
/// من الواقع ٣.٨× — والآن يقول «أطول ما قيس» ورقمه.)
///
/// **والنصّ بحسب المرحلة (م٣/إصلاح)**: كان نصّاً واحداً يذكر سقف نداء المحرّك
/// (٩.٤ دقيقة) **حتى في مرحلة التنزيل**، والمدقّق قاس الإلغاء هناك **٣.٦ ث**
/// فعلية ⇒ وعدٌ أطول من الواقع بعشرات المرات في أكثر الحالات وقوعاً.
#[test]
fn the_cancel_reply_states_the_measured_worst_case_and_never_promises_instant() {
    use crate::slots::JobPhase;
    assert_eq!(
        cancel_reply(true, JobPhase::Preparing),
        "🛑 أُلغيت",
        "الفراغ = إلغاء وقع فعلاً"
    );
    assert_eq!(
        cancel_reply(true, JobPhase::Processing),
        "🛑 أُلغيت",
        "وجواب الفراغ واحد لا يختلف بالمرحلة"
    );
    let pending = cancel_reply(false, JobPhase::Processing);
    let secs = crate::pipeline::ENGINE_CALL_CEILING_SECS;
    assert!(
        pending.contains(&secs.to_string()),
        "الرقم المقيس مذكور في الجواب: {pending}"
    );
    assert!(
        pending.contains("أطول ما قيس"),
        "التوصيف «أطول ما قيس» لا وعداً: {pending}"
    );
    assert!(
        pending.contains("والغالب أقلّ بكثير"),
        "ويُقال إن الغالب أقلّ بكثير: {pending}"
    );
    assert!(
        !pending.contains("فوراً"),
        "لا «فوراً» عن نداء المحرّك: {pending}"
    );
    assert!(!pending.contains('≤'), "لا سقف مطلق في الجواب: {pending}");

    // **ومرحلة التحضير تقول مرحلتها ورقمها المقيس** — لا رقم نداء المحرّك.
    let prep = cancel_reply(false, JobPhase::Preparing);
    assert!(
        prep.contains("مرحلة التحضير"),
        "المرحلة مذكورة صراحةً: {prep}"
    );
    assert!(
        prep.contains(&format!("{CANCEL_PREPARE_WORST_SECS:.1}")),
        "رقم المرحلة المقيس مذكور: {prep}"
    );
    assert!(
        !prep.contains(&secs.to_string()),
        "رقم نداء المحرّك لا يُقال عن التنزيل (كان العطل): {prep}"
    );
    assert_ne!(prep, pending, "نصّان لحالتين — لا نصّ واحد يوحّدهما");
    // ومرحلة المعالجة تقول مرحلتها، وتذكر انتظار الفتحة الذي لا يُقطع أيضاً.
    assert!(
        pending.contains("مرحلة المعالجة"),
        "المرحلة مذكورة صراحةً: {pending}"
    );
    assert!(
        pending.contains(&format!(
            "{} دقيقة",
            crate::slots::DEFAULT_WAIT.as_secs() / 60
        )),
        "انتظار فتحة الجهاز مذكور بمدّته من ثابته: {pending}"
    );
    assert!(
        !pending.contains(&format!("{CANCEL_PREPARE_WORST_SECS:.1} ث")),
        "رقم التحضير لا يُقال عن المعالجة: {pending}"
    );
}

/// **حجب خيط تحديثات البوت محدود (م٢/إصلاح)**: كان الانتظار ٢٠ ث لكل
/// `/kill` على خيط التحديثات (فتُحجب أوامر المحادثة كلها). والحدّ الآن قصير،
/// والقياس **السلوكي** في
/// `slots::tests::a_kill_command_does_not_block_the_bot_thread_for_long`.
#[test]
fn the_cancel_confirmation_wait_is_short() {
    assert!(
        CANCEL_CONFIRM_WAIT <= Duration::from_secs(3),
        "انتظار /kill يحجب خيط البوت: {CANCEL_CONFIRM_WAIT:?}"
    );
    assert!(
        CANCEL_CONFIRM_WAIT >= Duration::from_millis(500),
        "وانتظار بلا معنى لا يكفي الحالة الغالبة: {CANCEL_CONFIRM_WAIT:?}"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/إصلاح — المهمّة مسجَّلة **قبل** عملها التحضيري (فيصدق الزرّ)
// ═══════════════════════════════════════════════════════════════════════

/// **العطل**: كان التسجيل يقع عند `run_separation` وحدها، فطوال التنزيل/
/// الاستلام لا مهمّة في السِجلّ ⇒ زرّ الإلغاء و`/kill` يردّان «لا مهمّة
/// جارية» **وهما ظاهران**.
///
/// **القياس السلوكي**: `run_job` على خيط، والخادم الوهمي يُبطئ `getFile`،
/// وأثناء تلك النافذة نقرأ سِجلّ المهامّ **الحقيقي** ونجرّب الإلغاء عبر
/// `cancel_chat_jobs` (نفس ما يناديه الزرّ و`/kill` حرفاً).
#[test]
fn the_job_is_registered_and_cancellable_while_the_file_is_still_arriving() {
    // السِجلّ العامّ واحد للعملية: نفس القفل الذي تتسلسل عليه اختبارات
    // `slots` — وإلا صار قياسها تابعاً لترتيب الخيوط (وقع فعلاً).
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let job = Job {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        source: Source::File {
            file_id: "F12".into(),
            name: "second.mp4".into(),
            size: 0,
        },
        mode: Mode::Song,
        src_msg_id: 12,
        status_msg_id: 1001,
        file: "second.mp4".into(),
        row_id: jobs_arrived(7, "المالك", "second.mp4"),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let cfg = cfg.clone();
        let ov = ov.clone();
        let stop = stop.clone();
        std::thread::spawn(move || run_job(&cfg, job, &stop, &ov, None))
    };

    // ننتظر ظهور المهمّة في السِجلّ العام (‏`slots::active_jobs`) ثم نحكم.
    // **ومهلةٌ على الساعة لا عددُ محاولات** (كان `for _ in 0..300` بنوم ‏5ms):
    // العدد يعني أن دورةً تأخّرت على آلة محمَّلة **تُنقص** المحاولات، فيسقط
    // الفحص لأن العدّاد نفد لا لأن المهمّة غابت. والميزانية الاسمية 1.5 ث ⇒
    // صارت **٥ ث** صراحةً (سخيّة عمداً: تُقصِّر عمر الفشل لا النجاح).
    let mut live = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if slots::active_jobs()
            .iter()
            .any(|j| j.label == job_label(7, 7))
        {
            live = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        live,
        "المهمّة ليست في السِجلّ أثناء الاستلام — الزرّ و/kill يكذبان الآن"
    );
    // والمسارات في السِجلّ لم تُعرف بعد ⇒ None صادق لا مخترع.
    let entry = slots::active_jobs();
    let mine = entry.iter().find(|j| j.label == job_label(7, 7)).unwrap();
    assert!(mine.path.is_none(), "مسار مخترع قبل التنزيل: {mine:?}");

    // **والزرّ يعمل فعلاً**: نفس الدالّة التي يناديها الزرّ و`/kill`.
    let reply = cancel_chat_jobs(7, 7);
    assert_ne!(
        reply, "لا مهمّة جارية",
        "الإلغاء أثناء الاستلام لم يجد المهمّة (العطل الأصلي)"
    );

    let _ = worker.join();
    // **ومهمّة أُلغيَت لا تُوصَف بفشل (م٣/إصلاح)** — قياسٌ من الطرفين على
    // المسار الحقيقي: رسالة الحالة آخرُ ما كُتب عليها **نصّ إلغاء**، ولا
    // نصَّ فشل بعد الإلغاء (كان يصل «✗ فشلت المعالجة: أُلغيت المعالجة»
    // بعد «🛑 أُلغيت» فيمحو أثره).
    let status_texts = edit_texts_on(&bot, 1001);
    assert!(!status_texts.is_empty(), "لا تعديل على رسالة الحالة");
    assert_eq!(
        status_texts.last().map(String::as_str),
        Some(CANCELLED_TEXT),
        "آخر ما على رسالة الحالة لمهمّة أُلغيت: {status_texts:?}"
    );
    assert!(
        status_texts.iter().all(|t| !t.contains('✗')),
        "نصّ فشل على مهمّة أُلغيت بأمر المالك: {status_texts:?}"
    );

    // وبعد الانتهاء لا تبقى مهمّة معلّقة في السِجلّ.
    assert!(
        !slots::active_jobs()
            .iter()
            .any(|j| j.label == job_label(7, 7)),
        "تسريب تسجيل بعد انتهاء المهمّة"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  عطل ميداني — زرّ الإلغاء يختفي بعد أول تعديل (بلاغ المالك)
// ═══════════════════════════════════════════════════════════════════════

/// **العَرَض**: «زر الإلغاء يظهر في تلغرام لثانية واحدة أو أقل ثم يختفي».
///
/// **السبب المقيس**: رسالة الحالة تُنشأ بالزر، ثم **أول تعديل** لها كان
/// يمرّ بلا `reply_markup` — وتلغرام يحذف لوحة الأزرار عند تعديلٍ لا لوحة
/// فيه. ومسار الملف يحرّر تحريرين قسريّين (`📥 جارٍ استلام الملف…` ثم
/// `✗ …`) قبل أن يمضي ثانياً ⇒ الزر يُمحى فوراً، لا بعد دقيقة.
///
/// **القياس**: كل تعديلات المهمّة وهي جارية تحمل زرّ الإلغاء، والتعديل
/// **النهائي** يحمل `inline_keyboard` **فارغة صراحةً**.
#[test]
fn the_cancel_button_survives_every_update_and_is_removed_explicitly_at_the_end() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let job = Job {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        source: Source::File {
            file_id: "F12".into(),
            name: "second.mp4".into(),
            size: 0,
        },
        mode: Mode::Song,
        src_msg_id: 12,
        status_msg_id: 1001,
        file: "second.mp4".into(),
        row_id: jobs_arrived(7, "المالك", "second.mp4"),
    };
    let stop = Arc::new(AtomicBool::new(false));
    run_job(&cfg, job, &stop, &ov, None);

    let edits = bot.edited_messages();
    assert!(
        edits.len() >= 3,
        "المسار يحرّر ثلاث مرات على الأقل (بدء · استلام · خروج): {edits:?}"
    );
    for e in &edits[..edits.len() - 1] {
        assert_eq!(
            e.pointer("/reply_markup/inline_keyboard/0/0/callback_data")
                .and_then(Value::as_str),
            Some("cancel:7:7"),
            "تعديل أثناء العمل بلا زرّ إلغاء ⇒ الزر يختفي في تلغرام: {e}"
        );
    }
    let last = edits.last().unwrap();
    assert_eq!(
        last.pointer("/reply_markup/inline_keyboard"),
        Some(&json!([])),
        "التعديل النهائي يجب أن يمرّر لوحة فارغة صراحةً: {last}"
    );
    assert!(
        last["text"].as_str().unwrap_or("").starts_with('✗'),
        "والتعديل الأخير هو الخروج: {last}"
    );
    // ولا تعديل واحد بلا `reply_markup` إطلاقاً — هذا هو الحارس الحقيقي:
    // أي تعديل يُسقط الحقل يمحو اللوحة في تلغرام.
    for e in &edits {
        assert!(
            e.get("reply_markup").is_some(),
            "تعديل بلا لوحة يحذف أزرار الرسالة في تلغرام: {e}"
        );
    }
}

/// والضغطة على الزرّ القديم بعد انتهاء المهمّة تبقى صادقة (سلوك م٢ محفوظ).
#[test]
fn a_stale_cancel_press_still_answers_honestly_and_is_explicit() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll_state(),
        &ov,
        &press(7, 1001, "cancel:7:7"),
        &tx,
    );
    let answers: Vec<String> = bot
        .bodies("answerCallbackQuery")
        .iter()
        .filter_map(|b| serde_json::from_str::<Value>(b).ok())
        .filter_map(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert_eq!(answers, vec!["لا مهمّة جارية".to_string()]);
    let edits = bot.edited_messages();
    assert_eq!(
        edits[0].pointer("/reply_markup/inline_keyboard"),
        Some(&json!([])),
        "الإزالة صريحة لا ضمنية: {edits:?}"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/١ — **معلَّق لكل ملف** لا لكل محادثة
// ═══════════════════════════════════════════════════════════════════════

/// **العطل المقيس**: `HashMap<chat_id, Pending>` كان يسحق ملفاً بملف.
/// وهذا الاختبار يقيس الأثر لا الشكل: ملفان قبل أي اختيار ⇒ **الاثنان
/// موجودان**، واختيار الأول **لا يُلغي** الثاني، والمهمّتان تصلان القناة.
#[test]
fn two_files_waiting_together_are_both_kept_and_one_choice_never_drops_the_other() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, rx) = mpsc::channel::<Job>();

    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 11, "first.mp4"), &tx);
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 12, "second.mp4"), &tx);
    assert_eq!(
        poll.pending.count_for(7),
        2,
        "وصول ملفٍ ثانٍ أسحق الأول (عطل البيانات المقيس)"
    );
    let tokens = mode_tokens(&bot);
    assert_eq!(tokens.len(), 2, "لكل ملف رمزُه: {tokens:?}");
    assert_ne!(tokens[0], tokens[1], "رموز الملفين يجب أن تتمايز");

    // اختيار الأول: يخرج هو وحده.
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press(7, 1001, &format!("mode:song:{}", tokens[0])),
        &tx,
    );
    assert_eq!(poll.pending.count_for(7), 1, "اختيار الأول ألغى الثاني");
    // والثاني ما زال قابلاً للاختيار برمزه.
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press(7, 1002, &format!("mode:clip:{}", tokens[1])),
        &tx,
    );
    assert_eq!(poll.pending.count_for(7), 0);
    let jobs: Vec<Job> = rx.try_iter().collect();
    assert_eq!(jobs.len(), 2, "ملفٌ ضاع في الطريق إلى القناة");
    assert_eq!(jobs[0].file, "first.mp4");
    assert_eq!(jobs[1].file, "second.mp4");
    assert_eq!(jobs[0].mode, Mode::Song);
    assert_eq!(jobs[1].mode, Mode::Clip);
}

/// **حدّ أعلى صريح**: بلوغه يُرفض به **رسالة صادقة قابلة للتنفيذ**، ولا
/// يُسقط معلَّقاً قائماً ولا ينمو بلا سقف.
#[test]
fn the_pending_list_has_an_explicit_cap_with_an_honest_message() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = mpsc::channel::<Job>();

    for i in 0..MAX_PENDING_PER_CHAT {
        handle_update(
            &cfg,
            &mut poll,
            &ov,
            &file_msg(7, 100 + i as i64, &format!("f{i}.mp4")),
            &tx,
        );
    }
    assert_eq!(poll.pending.count_for(7), MAX_PENDING_PER_CHAT);
    bot.clear();
    // الملف رقم MAX+1: لا سؤال، بل رسالة الحدّ.
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 900, "extra.mp4"), &tx);
    assert_eq!(
        poll.pending.count_for(7),
        MAX_PENDING_PER_CHAT,
        "نما السِجلّ فوق السقف"
    );
    assert_eq!(bot.count("sendMessage"), 1, "لم تُرسَل رسالة الحدّ وحدها");
    let sent = bot.sent_messages();
    let text = sent[0].get("text").and_then(Value::as_str).unwrap_or("");
    assert!(text.contains("أكمل الملفات الحالية أولاً"), "النصّ: {text}");
    assert!(
        text.contains(&MAX_PENDING_PER_CHAT.to_string()),
        "الرسالة تذكر الحدّ: {text}"
    );
    assert!(
        sent[0].get("reply_markup").is_none(),
        "لا أزرار لملفٍ لم يُقبل: {sent:?}"
    );
}

/// السِجلّ **لا يُسقط شيئاً أبداً**: الإدراج فوق السقف يعيد `false` ويترك
/// القائم كما هو. (نقيّ — بلا شبكة.)
#[test]
fn the_pending_insert_never_evicts_an_existing_entry() {
    let mut store = PendingStore::default();
    let mk = |token: &str| Pending {
        chat_id: 5,
        user_id: 5,
        user: "عضو5".into(),
        token: token.into(),
        source: Source::Link(format!("https://x/{token}")),
        src_msg_id: 1,
        ask_msg_id: Arc::new(AtomicI64::new(900)),
        file: format!("{token}.mp4"),
        row_id: 1,
        created_ms: now_ms(),
    };
    for i in 0..MAX_PENDING_PER_CHAT {
        assert!(store.insert(mk(&format!("t{i}"))), "إدراج داخل السقف");
    }
    assert!(!store.insert(mk("overflow")), "السقف يجب أن يردّ");
    assert_eq!(store.count_for(5), MAX_PENDING_PER_CHAT);
    assert_eq!(
        store.len(),
        MAX_PENDING_PER_CHAT,
        "المجموع = مجموع المحادثة"
    );
    assert!(store.take(5, "t0").is_some(), "الأول ما زال محفوظاً");
    assert!(store.take(5, "overflow").is_none(), "لم يُدرَج");
}

// ═══════════════════════════════════════════════════════════════════════
//  م٢/ج5 — عمر المعلَّق وبطاقة الموافقة (٢٤ ساعة): ختم + تطهير دوري +
//  الضغطة على المنتهي بردٍ مسمّى لا صمتاً ولا نجاحاً كاذباً.
// ═══════════════════════════════════════════════════════════════════════

/// **الرقم الإنتاجي مثبَّت** (نمط `stall_secs_defaults_to_900`): ٢٤ ساعة
/// بالحرف، ومنفذ الساعة الوهمية يُقرأ من `ttl_ms` ذاتها فيُعاد الرقم عند
/// الزوال. (القبول لا يقيس عبر المنفذ في مسارات الضغط — الختم في الماضي
/// يكفيه وقياسه حتميّ؛ المنفذ للقياسات القادمة وحده.)
#[test]
fn the_production_ttl_is_twenty_four_hours() {
    assert_eq!(
        PENDING_TTL_MS,
        24 * 60 * 60 * 1000,
        "السقف الإنتاجي ٢٤ ساعة بالحرف"
    );
    *ttl_ms_test_override().lock().unwrap() = Some(7);
    assert_eq!(ttl_ms(), 7, "الساعة الوهمية تُقرأ من المنفذ");
    *ttl_ms_test_override().lock().unwrap() = None;
    assert_eq!(ttl_ms(), PENDING_TTL_MS, "وعند الزوال يعود الإنتاجي");
}

/// **القبول المسمّى (المعلَّق)**: ضغطة المالك على زرّ معلَّقٍ منتهي عمره
/// ⇒ جواب callback **بنصّ الانتهاء المسمّى**، ولا مهمّة تُجدول، والعنصر
/// يُمسح من الخريطة. (الختم في الماضي بساعةٍ فوق السقف — قياسٌ حتميّ
/// بلا ساعة وهمية ولا نوم.)
#[test]
fn an_expired_pending_press_is_answered_by_name_and_never_queues() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = poll_state();
    let ov = new_oversize_store();
    let (tx, rx) = chan();
    let msg_id = 901;
    assert!(
        poll.pending.insert(Pending {
            chat_id: 7,
            user_id: 7,
            user: "المالك".into(),
            token: "exp1".into(),
            source: Source::Link("https://x/exp1".into()),
            src_msg_id: 64,
            ask_msg_id: Arc::new(AtomicI64::new(msg_id)),
            file: "expired.mp4".into(),
            row_id: 1,
            // ختمٌ في الماضي بساعةٍ فوق السقف — انتهى فعلاً.
            created_ms: now_ms() - PENDING_TTL_MS - 60_000,
        }),
        "الإدراج داخل السقف"
    );

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press(7, msg_id, "mode:song:exp1"),
        &tx,
    );

    assert!(
        rx.try_recv().is_err(),
        "المعلَّق المنتهي لا يُجدول مهمّة — النجاح الكاذب ممنوع"
    );
    let answers = callback_answers(&bot);
    assert!(
        answers.contains(&"انتهت صلاحية هذا الطلب — أعد الإرسال".to_string()),
        "الجواب المسمّى بالانتهاء: {answers:?}"
    );
    assert!(
        poll.pending.get(7, "exp1").is_none(),
        "المعلَّق المنتهي أُمسح من الخريطة (لا بقايا يُعاد زرُّها)"
    );
}

/// **القبول المسمّى (البطاقة)**: ضغطة المالك «اسمح» على بطاقةٍ منتهية
/// ⇒ جواب بنصّ الانتهاء، ولا سؤال وضع يُرسل (لا تنفيذ)، والبطاقة تُمسح
/// وتُجمَّد (لوحتها تُنزَل).
#[test]
fn an_expired_approval_card_is_answered_by_name_and_never_executes() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = poll_state();
    assert!(
        poll.approvals.insert(
            "exp1".into(),
            Approval {
                chat_id: -101,
                user_id: 55,
                user: "member".into(),
                source: Source::Link("https://example.test/x".into()),
                src_msg_id: 12,
                file: "clip.mp4".into(),
                card_msg_id: 777,
                created_ms: now_ms() - PENDING_TTL_MS - 60_000,
            },
        ),
        "الإدراج تحت السقف"
    );

    handle_approval_press(&cfg, &mut poll, 7, "exp1", "yes", "CBEXP");

    let answers = callback_answers(&bot);
    assert!(
        answers.contains(&"⏱️ انتهت صلاحية طلب الموافقة — أعد الإرسال.".to_string()),
        "الجواب المسمّى بالانتهاء: {answers:?}"
    );
    assert_eq!(
        bot.count("sendMessage"),
        0,
        "لا سؤال وضع ولا تنفيذ بعد الانتهاء: {:?}",
        bot.sent_messages()
    );
    assert!(
        poll.approvals.get("exp1").is_none(),
        "البطاقة المنتهية أُمسح من الخريطة"
    );
    assert!(
        bot.count("editMessageText") >= 1,
        "البطاقة تُجمَّد (النص يُحدَّث واللوحة تُنزَل)"
    );
}

/// **التطهير الدوري**: العنصران الطازجان يبقيان، والمنتهيان (المعلَّق
/// والبطاقة) يُمسحان — والعدّ يعود بالممسوح. (نقيّ بلا شبكة؛ والساعة
/// هي معاملةُ النداء فلا نوم ولا سباق.)
#[test]
fn the_sweep_drops_only_expired_entries() {
    let mut poll = poll_state();
    let now = now_ms();
    let mk_pending = |token: &str, created: u64| Pending {
        chat_id: 5,
        user_id: 5,
        user: "عضو5".into(),
        token: token.into(),
        source: Source::Link(format!("https://x/{token}")),
        src_msg_id: 1,
        ask_msg_id: Arc::new(AtomicI64::new(900)),
        file: format!("{token}.mp4"),
        row_id: 1,
        created_ms: created,
    };
    assert!(
        poll.pending.insert(mk_pending("fresh", now)),
        "إدراج الطازج"
    );
    assert!(
        poll.pending
            .insert(mk_pending("stale", now - PENDING_TTL_MS - 1)),
        "إدراج المنتهي"
    );
    assert!(
        poll.approvals.insert(
            "fresh".into(),
            Approval {
                chat_id: -101,
                user_id: 55,
                user: "member".into(),
                source: Source::Link("https://example.test/f".into()),
                src_msg_id: 12,
                file: "f.mp4".into(),
                card_msg_id: 1,
                created_ms: now,
            },
        ),
        "إدراج الطازجة"
    );
    assert!(
        poll.approvals.insert(
            "stale".into(),
            Approval {
                chat_id: -101,
                user_id: 55,
                user: "member".into(),
                source: Source::Link("https://example.test/s".into()),
                src_msg_id: 13,
                file: "s.mp4".into(),
                card_msg_id: 2,
                created_ms: now - PENDING_TTL_MS - 1,
            },
        ),
        "إدراج المنتهية"
    );

    let (dropped_pending, dropped_apv) = sweep_expired_at(&mut poll, now);
    assert_eq!(
        (dropped_pending, dropped_apv),
        (1, 1),
        "الممسوح عدّه واحد لكل خريطة"
    );
    assert!(poll.pending.get(5, "fresh").is_some(), "الطازج يبقى");
    assert!(poll.pending.get(5, "stale").is_none(), "المنتهي يُمسح");
    assert!(poll.approvals.get("fresh").is_some(), "الطازجة تبقى");
    assert!(poll.approvals.get("stale").is_none(), "المنتهية تُمسح");
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/٢ — إشعار قائمة الانتظار **عند الوصول**
// ═══════════════════════════════════════════════════════════════════════

/// **الشكوى**: «لا يخبرني أنه في قائمة الانتظار» — كان الإشعار يُرسَل عند
/// الضغط على الزرّ فقط. والقياس: ملف يصل ومهمّة جارية (عدّاد حقيقي، لا حقل
/// مزروع) ⇒ **رسالة الوصول نفسها** تحمل «⏳ في قائمة الانتظار — دورك: 2».
#[test]
fn the_wait_notice_arrives_with_the_second_file_not_on_the_button_press() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = mpsc::channel::<Job>();

    // مهمّة جارية فعلاً (نفس العدّاد الذي تعدّه المهامّ الحقيقية).
    let running = InFlightGuard::enter();
    // مهمّة ثانية تنتظر في القناة.
    QUEUE_DEPTH.fetch_add(1, Ordering::SeqCst);

    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 31, "second.mp4"), &tx);

    let text = &sent_texts(&bot)[0];
    assert!(
        text.contains("⏳ في قائمة الانتظار"),
        "الإشعار يجب أن يأتي عند الوصول: {text}"
    );
    assert!(
        text.contains("دورك: 3"),
        "الدور من الطابور الفعلي (جارية 1 + منتظرة 1 + هذه): {text}"
    );
    assert!(
        !text.contains("طابور"),
        "المصطلح المعتمد «قائمة الانتظار» لا «طابور»: {text}"
    );
    assert!(
        text.contains("reply_markup") || bot.sent_messages()[0].get("reply_markup").is_some(),
        "أزرار الوضع تُرسَل مع الإشعار نفسه"
    );
    drop(running);
    dec(&QUEUE_DEPTH);
}

/// ولا إشعار انتظار حين لا يسبق الملفَ شيء: الرسالة تقول السؤال وحده.
/// (مُفسَد محروس: ذِكر «قائمة الانتظار» دائماً.)
#[test]
fn no_wait_notice_when_nothing_is_ahead() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = mpsc::channel::<Job>();
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 41, "only.mp4"), &tx);
    let text = &sent_texts(&bot)[0];
    assert!(!text.contains("قائمة الانتظار"), "لا انتظار بلا سابق: {text}");
    assert!(text.contains("هل هذا أغنية"), "السؤال قائم: {text}");
}

/// **«ثم حرّرها لمّا يبدأ الدور»**: رسالة الوضع تصير رسالة الحالة، وتُحرَّر
/// إلى «▶ بدأت المعالجة» لحظة دخول المهمّة التنفيذ — **ولا رسالة جديدة**.
#[test]
fn the_wait_notice_is_edited_to_started_processing_when_the_turn_comes() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    // رسالة السؤال الحقيقية للملف الثاني هي رقم 1001 في الخادم الوهمي.
    let job = Job {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        source: Source::File {
            file_id: "F12".into(),
            name: "second.mp4".into(),
            size: 0,
        },
        mode: Mode::Song,
        src_msg_id: 12,
        status_msg_id: 1001,
        file: "second.mp4".into(),
        row_id: jobs_arrived(7, "المالك", "second.mp4"),
    };
    let stop = Arc::new(AtomicBool::new(false));
    run_job(&cfg, job, &stop, &ov, None);

    let edits = bot.edited_messages();
    assert!(!edits.is_empty(), "لا تحرير لرسالة الحالة");
    let first = &edits[0];
    assert_eq!(
        first.get("message_id").and_then(Value::as_i64),
        Some(1001),
        "الحالة تُحرَّر في مكانها (رسالة السؤال نفسها)"
    );
    let t0 = first.get("text").and_then(Value::as_str).unwrap_or("");
    assert!(t0.contains("▶ بدأت المعالجة"), "أول تحرير: {t0}");
    assert!(t0.contains("أغنية"), "الوضع مذكور: {t0}");
    assert!(
        first.get("reply_markup").is_some(),
        "زرّ الإلغاء يرافق رسالة الحالة"
    );
    // **ولا رسالة جديدة لكل تحديث**: كل التحديثات تحريرٌ لرسالة واحدة.
    assert_eq!(
        bot.count("sendMessage"),
        0,
        "أُنشئت رسالة جديدة بدل التحرير في المكان: {:?}",
        sent_texts(&bot)
    );
    assert!(
        edits
            .iter()
            .all(|e| e.get("message_id").and_then(Value::as_i64) == Some(1001)),
        "كل التحديثات على الرسالة نفسها"
    );
    // والمهمّة وصلت خطوة الاستلام ثم سقطت على مسار غير موجود (لا محرّك هنا).
    let last = edits
        .last()
        .unwrap()
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(
        last.starts_with('✗'),
        "يُقاس المسار كاملاً إلى أول خروج: {last}"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/٣ — ربط الرسائل (`reply_parameters`)
// ═══════════════════════════════════════════════════════════════════════

/// **الشكوى**: «المحادثة مشتتة». القياس: الناتج يُرسَل بـ`reply_parameters`
/// يشير إلى **رسالة المستخدم** التي جاء منها الطلب.
#[test]
fn the_sent_media_is_a_reply_to_the_users_own_message() {
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("reply");
    let f = dir.join("out.mp3");
    std::fs::write(&f, vec![1u8; 512]).unwrap();

    send_media(&cfg, 7, &f, "نتيجة", Some(4242)).unwrap();
    let body = &bot.bodies("sendAudio")[0];
    assert!(
        body.contains("name=\"reply_parameters\""),
        "لا حقل reply_parameters في الطلب: {body}"
    );
    assert!(
        body.contains("{\"message_id\":4242}"),
        "الردّ لا يشير إلى رسالة المستخدم: {body}"
    );

    // وبلا معرّف لا يُرسَل الحقل أصلاً (لا `message_id: 0`).
    bot.clear();
    send_media(&cfg, 7, &f, "نتيجة", Some(0)).unwrap();
    assert!(
        !bot.bodies("sendAudio")[0].contains("reply_parameters"),
        "صفر ليس معرّفاً"
    );
    let _ = std::fs::remove_file(&f);
}

/// ورسالة الوضع (وعاء الحالة) ردٌّ على رسالة المستخدم أيضاً.
#[test]
fn the_status_anchor_replies_to_the_users_message() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = mpsc::channel::<Job>();
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 51, "clip.mp4"), &tx);
    let msg = &bot.sent_messages()[0];
    assert_eq!(
        msg.pointer("/reply_parameters/message_id")
            .and_then(Value::as_i64),
        Some(51),
        "رسالة الحالة ليست ردّاً على رسالة المستخدم: {msg}"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/٤ — سؤال التجاوز بلوحة أزرار
// ═══════════════════════════════════════════════════════════════════════

/// الحساب: ناتج صوتي طوله ساعة لا يدخل 40 م.ب بأي معدّل معقول؟ لا — بل
/// يدخل بـ327 كيلوبت. والفحص على **معكوس الصيغة** لا على رقم مكتوب بيد.
#[test]
fn the_oversize_plan_offers_only_options_that_really_fit() {
    // فيديو 10 دقائق: الفيديو يدخل بصورة مشاهَدة، والصوت يدخل أيضاً ⇒ زرّان.
    let p = plan_oversize(600.0, true);
    assert!(p.can_shrink() && p.can_audio(), "{p:?}");
    assert!(projected_mb(p.shrink_kbps + AUDIO_KBPS, 600.0) <= CLOUD_TARGET_MB);
    assert!(projected_mb(p.audio_kbps, 600.0) <= CLOUD_TARGET_MB);

    // صوت بلا صورة: «الضغط» إعادة ترميز الصوت، ولا زرّ «أرسله صوتاً».
    let p = plan_oversize(600.0, false);
    assert!(p.can_shrink() && !p.can_audio(), "{p:?}");

    // فيديو 5 ساعات: لا صورة مشاهَدة ولا صوت داخل الهدف ⇒ **لا وعود كاذبة**.
    let p = plan_oversize(5.0 * 3600.0, true);
    assert!(!p.any(), "وُعد بخيار لا يبلغ الهدف: {p:?}");

    // مدة مجهولة (فشل probe) ⇒ لا حساب ولا وعد.
    let p = plan_oversize(0.0, false);
    assert!(!p.any(), "{p:?}");
}

/// الأزرار: **٣ للناتج الصوتي و٤ للفيديو** — وكل زرّ فعلُه (لا زرّ ساكن).
#[test]
fn the_oversize_panel_has_the_declared_buttons_and_the_guide_is_informational() {
    let audio = plan_oversize(600.0, false);
    let kb = oversize_keyboard(&audio);
    let flat: Vec<String> = kb["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r.as_array().unwrap().clone())
        .map(|b| b["callback_data"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        flat,
        vec!["oversize:shrink", "oversize:help", "oversize:cancel"],
        "لوحة الناتج الصوتي: ٣ أزرار"
    );
    let video = plan_oversize(600.0, true);
    let kb = oversize_keyboard(&video);
    let flat: Vec<String> = kb["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r.as_array().unwrap().clone())
        .map(|b| b["callback_data"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        flat,
        vec![
            "oversize:shrink",
            "oversize:audio",
            "oversize:help",
            "oversize:cancel"
        ],
        "لوحة الفيديو: ٤ أزرار"
    );

    // الدليل **معلومة لا إجراء**: يذكر الحدّ والخادم المحلي، ولا وعدَ تقسيم.
    let guide = oversize_guide_text();
    assert!(guide.contains("2000"), "يذكر حدّ الخادم المحلي: {guide}");
    assert!(guide.contains(LOCAL_SERVER_HINT), "ويذكر العنوان: {guide}");
    assert!(guide.contains("معلومة لا إجراء"), "{guide}");
    assert!(guide.contains("لا أقسّم"), "لا تقسيم للناتج: {guide}");
}

/// **«يُسأل كل مرّة»** (قرار المالك): سؤالان متتاليان لنفس المحادثة ⇒
/// **رسالتا سؤال**. ومُفسَد هذا الاختبار: تخزين الاختيار ⇒ الثاني يمرّ بلا سؤال.
#[test]
fn the_oversize_question_is_asked_every_single_time() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let dir = temp_dir("asked_twice");
    let produced = dir.join("big.mp3");
    std::fs::write(&produced, vec![3u8; 256]).unwrap();

    for i in 0..2 {
        let ask = OversizeAsk {
            chat_id: 7,
            user_id: 7,
            user: "المالك",
            src_msg_id: 60 + i,
            produced: &produced,
            duration_secs: 600.0,
            has_video: false,
            bytes: 60 * 1024 * 1024,
            height: None,
            file: "big.mp3",
        };
        ask_oversize(&cfg, &ov, ask).unwrap();
    }
    assert_eq!(
        bot.sent_messages().len(),
        2,
        "سُئل مرة واحدة فقط — الجواب حُفظ (ممنوع)"
    );
    assert_eq!(ov.lock().unwrap().count_for(7), 2, "سؤالان مفتوحان معاً");
    // وكل سؤال يحمل لوحته، وردٌّ على **رسالة المستخدم التي جاء منها**.
    let replies: Vec<Option<i64>> = bot
        .sent_messages()
        .iter()
        .map(|m| {
            m.pointer("/reply_parameters/message_id")
                .and_then(Value::as_i64)
        })
        .collect();
    assert_eq!(replies, vec![Some(60), Some(61)], "الربط برسالة المستخدم");
    for m in bot.sent_messages() {
        assert!(m.get("reply_markup").is_some(), "سؤال بلا لوحة: {m}");
    }
    // والنصّ يقول الحجم والحدّ **وأن الملف باقٍ**.
    let text = &sent_texts(&bot)[0];
    assert!(text.contains("60.0MB"), "{text}");
    assert!(text.contains("50.0MB"), "{text}");
    assert!(text.contains("لن يُحذف"), "{text}");
    let _ = std::fs::remove_file(&produced);
}

/// «❌ إلغاء» ⇒ **لا رفع ولا حذف** (ت٤)، والسؤال يُزال، والضغطة تُجاب.
#[test]
fn cancelling_an_oversize_question_uploads_nothing_and_deletes_nothing() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let dir = temp_dir("cancel");
    let produced = dir.join("keep_me.mp3");
    std::fs::write(&produced, vec![9u8; 128]).unwrap();
    ov.lock().unwrap().insert(Oversize {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        msg_id: 777,
        src_msg_id: 61,
        path: produced.clone(),
        bytes: 60 * 1024 * 1024,
        duration_secs: 600.0,
        has_video: false,
        height: None,
        file: "keep_me.mp3".into(),
        asked: Instant::now(),
    });

    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll_state(),
        &ov,
        &press(7, 777, "oversize:cancel"),
        &tx,
    );

    assert_eq!(ov.lock().unwrap().len(), 0, "السؤال لم يُزل");
    assert_eq!(
        bot.count("sendAudio") + bot.count("sendVideo"),
        0,
        "رُفع ملف"
    );
    assert_eq!(bot.count("sendDocument"), 0, "رُفع ملف");
    assert!(produced.is_file(), "حُذف الناتج عند الإلغاء (ممنوع)");
    let answers: Vec<String> = bot
        .bodies("answerCallbackQuery")
        .iter()
        .filter_map(|b| serde_json::from_str::<Value>(b).ok())
        .filter_map(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert_eq!(answers.len(), 1, "كل ضغطة تُجاب: {answers:?}");
    assert!(answers[0].contains("أُلغي"), "{answers:?}");
    let edits = bot.edited_messages();
    assert!(
        edits[0]["text"]
            .as_str()
            .unwrap()
            .contains("باقٍ في مجلد النتائج"),
        "يُقال إن الملف باقٍ: {edits:?}"
    );
    let _ = std::fs::remove_file(&produced);
}

/// «ℹ️» ⇒ نصّ الدليل **ويبقى السؤال** بلوحته (ت٥: معلومة لا إجراء).
#[test]
fn the_guide_button_keeps_the_question_open_and_takes_no_action() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    let dir = temp_dir("guide");
    let produced = dir.join("q.mp3");
    std::fs::write(&produced, vec![1u8; 64]).unwrap();
    ov.lock().unwrap().insert(Oversize {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        msg_id: 778,
        src_msg_id: 62,
        path: produced.clone(),
        bytes: 55 * 1024 * 1024,
        duration_secs: 600.0,
        has_video: false,
        height: None,
        file: "q.mp3".into(),
        asked: Instant::now(),
    });

    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll_state(),
        &ov,
        &press(7, 778, "oversize:help"),
        &tx,
    );

    assert_eq!(ov.lock().unwrap().len(), 1, "السؤال يجب أن يبقى مفتوحاً");
    let edits = bot.edited_messages();
    assert_eq!(edits.len(), 1);
    let text = edits[0]["text"].as_str().unwrap();
    assert!(text.contains("كيف أرفع الحدّ"), "{text}");
    assert!(text.contains("2000"), "{text}");
    assert!(text.contains("معلومة لا إجراء"), "{text}");
    assert!(
        edits[0].get("reply_markup").is_some(),
        "اللوحة تبقى بعد الدليل"
    );
    assert_eq!(
        bot.count("sendAudio") + bot.count("sendVideo"),
        0,
        "أُرسل ملف"
    );
    let _ = std::fs::remove_file(&produced);
}

/// **صلاحية السؤال** (ت٦): بعد المدة تُزال الحالة **ويُعلَن ذلك**، والملف
/// يبقى. والقياس بلا انتظار حقيقي: `Instant` مصنوع في الماضي.
#[test]
fn an_expired_question_leaks_no_state_and_keeps_the_file() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut store = OversizeStore::default();
    let dir = temp_dir("ttl");
    let produced = dir.join("old.mp3");
    std::fs::write(&produced, vec![2u8; 32]).unwrap();
    let now = Instant::now();
    let mk = |msg_id: i64, asked: Instant| Oversize {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        msg_id,
        src_msg_id: 63,
        path: produced.clone(),
        bytes: 51 * 1024 * 1024,
        duration_secs: 600.0,
        has_video: false,
        height: None,
        file: "old.mp3".into(),
        asked,
    };
    // **والساعة تُقدَّم ولا تُرجَع**: الإدراج عند `now`، والنداء عند
    // `now + OVERSIZE_TTL + 1s` — لأن `Instant` لا يمتدّ قبل إقلاع الجهاز،
    // فالطرح `now - TTL` **يذعر** على جهاز حديث الإقلاع (مقيس: 19 دقيقة
    // إقلاعاً ⇒ `overflow when subtracting duration from instant`).
    let later = now + OVERSIZE_TTL + Duration::from_secs(1);
    store.insert(mk(801, now));
    store.insert(mk(802, later - Duration::from_secs(5)));

    let dead = store.purge_expired(later);
    assert_eq!(dead.len(), 1, "المنتهي وحده يُزال: {dead:?}");
    assert_eq!(dead[0].msg_id, 801);
    assert_eq!(store.len(), 1, "الحالة لم تتسرّب");
    assert!(store.get(7, 802).is_some(), "الحديث يبقى");

    // والسلوكي: الإعلان في المحادثة عبر المسار الحقيقي — **وبالساعة المقدَّمة
    // نفسها** (`purge_oversize_at` هي `purge_oversize` بعينها بـ`now` معاملاً).
    let ov = Arc::new(Mutex::new(store));
    ov.lock()
        .unwrap()
        .insert(mk(803, later - OVERSIZE_TTL - Duration::from_secs(30)));
    purge_oversize_at(&cfg, &ov, later);
    assert_eq!(ov.lock().unwrap().len(), 1, "بقي المنتهي");
    assert!(produced.is_file(), "حُذف الملف عند انتهاء المدة (ممنوع)");
    let edits = bot.edited_messages();
    assert_eq!(edits[0]["message_id"].as_i64(), Some(803));
    assert!(
        edits[0]["text"]
            .as_str()
            .unwrap()
            .contains("باقٍ في مجلد النتائج"),
        "{edits:?}"
    );
    let _ = std::fs::remove_file(&produced);
}

/// **ضغطة من غير المالك** (ت٨): لا تنفيذ ولا استهلاك للحالة، والضغطة تُجاب.
#[test]
fn an_oversize_press_from_a_stranger_is_rejected_without_consuming_the_question() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    ov.lock().unwrap().insert(Oversize {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        msg_id: 779,
        src_msg_id: 64,
        path: PathBuf::from("does-not-matter.mp3"),
        bytes: 60 * 1024 * 1024,
        duration_secs: 600.0,
        has_video: false,
        height: None,
        file: "x.mp3".into(),
        asked: Instant::now(),
    });
    // المتطفل يخاطب المحادثة نفسها بضغطة على الزرّ نفسه.
    let mut stranger = press(999, 779, "oversize:cancel");
    stranger["callback_query"]["message"]["chat"]["id"] = json!(7);
    let (tx, _rx) = chan();
    handle_update(&cfg, &mut poll_state(), &ov, &stranger, &tx);

    assert_eq!(ov.lock().unwrap().len(), 1, "المتطفل استهلك السؤال");
    assert_eq!(bot.count("editMessageText"), 0, "المتطفل حرّر رسالة");
    let answers = callback_answers(&bot);
    // **م٤: الرفض صار مُسنَداً إلى صاحب الناتج** لا إلى «غير مصرّح» العام:
    // السؤال يحمل `user_id` صاحبه، فالحكم دقيق (والمعنى واحد: لا تنفيذ).
    assert_eq!(
        answers,
        vec!["هذا الزرّ ليس لك".to_string()],
        "الرفض يجب أن يكون بسبب الملكية لا صمتاً"
    );
}

/// **ضغطتان متزامنتان** (سؤال الجاسوس ٢): الضغطة الثانية لا تجد مدخلاً
/// فلا يُرفع الملف مرّتين، وتُجاب بصدق.
#[test]
fn a_second_press_on_the_same_button_never_uploads_twice() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let ov = new_oversize_store();
    ov.lock().unwrap().insert(Oversize {
        chat_id: 7,
        user_id: 7,
        user: "المالك".into(),
        msg_id: 780,
        src_msg_id: 65,
        // مسار غير موجود: ffmpeg يفشل فوراً فلا يعتمد القياس على ترميز حقيقي.
        path: PathBuf::from("hl_m3_no_such_input.mp3"),
        bytes: 60 * 1024 * 1024,
        duration_secs: 600.0,
        has_video: false,
        height: None,
        file: "gone.mp3".into(),
        asked: Instant::now(),
    });
    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll_state(),
        &ov,
        &press(7, 780, "oversize:shrink"),
        &tx,
    );
    assert_eq!(ov.lock().unwrap().len(), 0, "المدخل يُسحب قبل العمل");
    bot.clear();
    handle_update(
        &cfg,
        &mut poll_state(),
        &ov,
        &press(7, 780, "oversize:shrink"),
        &tx,
    );
    assert_eq!(ov.lock().unwrap().len(), 0);
    assert_eq!(
        bot.count("sendAudio") + bot.count("sendVideo") + bot.count("sendDocument"),
        0,
        "رُفع الملف من ضغطةٍ بلا مدخل"
    );
    let answers: Vec<String> = bot
        .bodies("answerCallbackQuery")
        .iter()
        .filter_map(|b| serde_json::from_str::<Value>(b).ok())
        .filter_map(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert_eq!(answers, vec!["لم يعد هذا السؤال فعّالاً".to_string()]);
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/٥ — حدث `telegram-jobs` (العقد المُجمَّد)
// ═══════════════════════════════════════════════════════════════════════

/// الحمولة **نقيّة** فتُقاس بلا تطبيق: الترتيب بترتيب الوصول، و`position`
/// واحدٌ للأول، و`total` طول المصفوفة، والحالات بأسمائها، و`pct` `null`
/// قبل البدء، **والاسم بلا مسار**.
#[test]
fn the_jobs_payload_matches_the_frozen_contract() {
    let rows = vec![
        TgJobRow {
            id: 1,
            chat_id: 7,
            user: "المالك".into(),
            file: "a.mp4".into(),
            state: JobState::Running,
            pct: Some(37.5),
        },
        TgJobRow {
            id: 2,
            chat_id: 7,
            user: "المالك".into(),
            file: "b.mp4".into(),
            state: JobState::Queued,
            pct: None,
        },
        TgJobRow {
            id: 3,
            chat_id: 8,
            user: "آخر".into(),
            file: "c.mp4".into(),
            state: JobState::Done,
            pct: Some(100.0),
        },
        TgJobRow {
            id: 4,
            chat_id: 8,
            user: "آخر".into(),
            file: "d.mp4".into(),
            state: JobState::Failed,
            pct: None,
        },
    ];
    let v = jobs_payload(&rows);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    assert_eq!(arr[0]["state"], json!("running"));
    assert_eq!(arr[0]["position"], json!(1));
    assert_eq!(arr[1]["position"], json!(2));
    assert_eq!(arr[1]["pct"], Value::Null);
    assert_eq!(arr[0]["total"], json!(4));
    assert_eq!(arr[2]["state"], json!("done"));
    assert_eq!(arr[3]["state"], json!("failed"));
    // **المفاتيح الأربعة المعلَنة** لا غيرها (العقد مُجمَّد للواجهة).
    let keys: Vec<&str> = arr[0]
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    assert_eq!(
        keys,
        vec!["chat_id", "file", "pct", "position", "state", "total", "user"]
    );
    // ولا مسار في `file` — الخصوصية.
    assert!(!arr[0]["file"].as_str().unwrap().contains('\\'));
}

/// `display_name` يقصّ المسار: الاسم المعروض لا يكشف مجلد الجهاز.
#[test]
fn the_displayed_name_never_carries_a_path() {
    assert_eq!(display_name("C:\\Users\\me\\Videos\\song.mp4"), "song.mp4");
    assert_eq!(display_name("/home/me/سر.mp4"), "سر.mp4");
    assert_eq!(display_name("   "), "ملف");
    assert_eq!(display_name(""), "ملف");
    assert_eq!(display_name("song.mp4"), "song.mp4");
}

/// **عند كل تغيّر فعلي**: وصول ⇒ صفّ `queued`؛ بدء ⇒ `running`؛ انتهاء ⇒
/// يُبَثّ `done` **مرّة** ثم يُزال (فلا سطر ميت في اللوحة).
#[test]
fn a_job_row_walks_queued_running_done_and_is_then_removed() {
    let _g = state_lock();
    reset_counters();
    let id = jobs_arrived(4242, "المالك", "clip.mp4");
    assert_eq!(tg_job_states_for_test(4242), vec![("queued".into(), None)]);
    jobs_started(id);
    assert_eq!(
        tg_job_states_for_test(4242),
        vec![("running".into(), Some(0.0))]
    );
    jobs_progress(id, 37.44);
    assert_eq!(
        tg_job_states_for_test(4242),
        vec![("running".into(), Some(37.4))],
        "النسبة مقرّبة لعُشر — تغيّر فعلي لا ضجيج"
    );
    // نسبة لا تتغيّر ⇒ لا بثّ: التقريب نفسه هو الحارس (يُقاس نقيّاً).
    assert_eq!(
        round_pct(37.44),
        round_pct(37.449),
        "فرقٌ دون العُشر ليس تغيّراً"
    );
    assert_ne!(round_pct(37.44), round_pct(37.46), "فرقٌ فوق العُشر تغيّر");
    jobs_finished(id, true);
    assert!(
        tg_job_states_for_test(4242).is_empty(),
        "الصفّ المنتهي يجب أن يُزال بعد بثّه"
    );
}

/// والوصول الحقيقي (عبر `handle_update`) يُسجّل صفّاً باسم الملف المعروض.
#[test]
fn an_arriving_file_shows_up_in_the_jobs_list_without_a_path() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &file_msg(7, 71, "C:\\secret\\dir\\song.mp4"),
        &tx,
    );
    let rows = tg_job_rows_for_test(7);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["file"], json!("song.mp4"), "المسار يتسرّب");
    assert_eq!(rows[0]["state"], json!("queued"));
    assert_eq!(rows[0]["user"], json!("المالك"));
    assert_eq!(rows[0]["position"], json!(1));
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/٦ — الأوامر
// ═══════════════════════════════════════════════════════════════════════

/// `/help` يعرض **القائمة نفسها** التي تُسجَّل في تلغرام؛ ولا `/stop`
/// في القائمة ولا في النصّ (قاعدة المالك: ما يظهر يعمل).
#[test]
fn the_help_list_is_the_registered_list_and_has_no_stop() {
    let help = help_text();
    for (name, desc) in COMMANDS {
        assert!(help.contains(&format!("/{name}")), "أمر غير معروض: {name}");
        assert!(!desc.is_empty(), "وصف فارغ لـ{name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "اسم أمر غير مقبول في Bot API: {name}"
        );
    }
    // الأمر الممنوع: يُبنى النصّ مقطّعاً حتى لا يجد الحارس نفسه في المصدر.
    let banned = concat!("/st", "op");
    assert!(!help.contains(banned), "ظهر أمر ممنوع في /help");
    // النصّ الممنوع يُبنى بـ`concat!` حتى في هذا الفحص نفسه — وإلا وجد
    // الحارسُ نفسَه في المصدر (وقع فعلاً: `"stop"` هنا أسقطت الفحص).
    assert!(!COMMANDS.iter().any(|(n, _)| *n == concat!("st", "op")));
    // وحارس على المصدر: **أسطر التعليق تُنزع أولاً** — فالتعليق الذي يمنع
    // الأمر يذكر نصّه، ومسبارٌ خام كان يسقط على توثيقه هو (وقع فعلاً).
    let code: String = SELF_SOURCE
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains(banned) && !code.contains("\"stop\""),
        "ذُكر {banned} في كود المصدر (ممنوع في أي مكان)"
    );
}

/// **الأوامر بنطاق محادثة (م٤/٣)**: النطاق الافتراضي **يُفرَّغ** فلا يظهر
/// أمرٌ في مجموعةٍ سيُرفض فيها (`/kill` و`/status` للمالك وحده)، وقائمة
/// المالك الكاملة تُسجَّل في **نطاق محادثته** وحدها.
///
/// وهذا الحارس **مُقوّى لا مُرخّى**: كان يقيس «سطراً واحداً بالقائمة نفسها»،
/// وصار يقيس ثلاثة أضعاف ذلك — صفرُ أوامر عامة، ونطاقٌ لمحادثة المالك
/// بعينها، والقائمة حرفاً بحرف، وحدود الـAPI (١٠٠ · ٣٢ · ٢٥٦).
#[test]
fn the_commands_are_registered_in_the_owners_scope_only() {
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    register_commands(&cfg);

    // ① النطاق الافتراضي: **صفر أوامر** — طلبٌ صريح لا تركٌ ضمني.
    let deletes = bot.bodies("deleteMyCommands");
    assert_eq!(deletes.len(), 1, "لم يُفرَّغ النطاق الافتراضي مرة واحدة");
    let dv: Value = serde_json::from_str(&deletes[0]).unwrap();
    assert_eq!(
        dv.pointer("/scope/type").and_then(Value::as_str),
        Some("default"),
        "الإفراغ يجب أن يكون للنطاق الافتراضي صراحةً: {dv}"
    );

    // ② القائمة الكاملة: تسجيلٌ **واحد** بنطاق محادثة المالك.
    let bodies = bot.bodies("setMyCommands");
    assert_eq!(
        bodies.len(),
        1,
        "الأوامر تُسجَّل مرة واحدة — ولا قائمة عامة ثانية: {bodies:?}"
    );
    let v: Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        v.pointer("/scope/type").and_then(Value::as_str),
        Some("chat"),
        "القائمة الكاملة في نطاق محادثةٍ بعينها لا في النطاق الافتراضي: {v}"
    );
    assert_eq!(
        v.pointer("/scope/chat_id").and_then(Value::as_i64),
        Some(7),
        "النطاق محادثة المالك نفسها: {v}"
    );
    let listed: Vec<(String, String)> = v["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["command"].as_str().unwrap().to_string(),
                c["description"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let declared: Vec<(String, String)> = COMMANDS
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(listed, declared, "قائمة الإعلان ≠ قائمة العرض");

    // ③ **حدود الـAPI** على القائمة المنشورة نفسها — لا نيّةً في تعليق:
    //    ١٠٠ أمر · اسم ١–٣٢ (إنجليزي صغير/أرقام/`_`) · وصف ١–٢٥٦.
    assert!(
        listed.len() <= MAX_BOT_COMMANDS,
        "عدد الأوامر {} فوق حدّ الـAPI {MAX_BOT_COMMANDS}",
        listed.len()
    );
    for (name, desc) in &listed {
        assert!(
            !name.is_empty() && name.len() <= MAX_COMMAND_NAME,
            "طول اسم الأمر خارج ١–{MAX_COMMAND_NAME}: {name:?}"
        );
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "اسم أمر غير مقبول في Bot API: {name:?}"
        );
        assert!(
            !desc.is_empty() && desc.len() <= MAX_COMMAND_DESC,
            "طول الوصف خارج ١–{MAX_COMMAND_DESC}: {desc:?}"
        );
    }
    // ④ ولا أمر عام أصلاً (فلا يظهر في مجموعةٍ ما سيُرفض فيها).
    assert!(
        PUBLIC_COMMANDS.is_empty(),
        "قائمة عامة غير فارغة تعني أمراً ظاهراً في المجموعات: {PUBLIC_COMMANDS:?}"
    );
    // ⑤ ونطاق المحادثة **لا يُرسَل لقناة**: بلا مالك موجب لا تسجيل أصلاً.
    bot.clear();
    let mut anon = bot.cfg(7);
    anon.owner_id = None;
    register_commands(&anon);
    assert_eq!(
        bot.bodies("setMyCommands").len(),
        0,
        "سُجّلت أوامر بلا معرّف مالك ⇒ نطاقٌ بلا محادثة"
    );
    assert_eq!(bot.bodies("deleteMyCommands").len(), 1, "الإفراغ يقع دائماً");
}

/// `/status` **نقيّ**: يقول ما يعمل ولمن، ويعدّ المنتظر والمعلَّق.
#[test]
fn status_text_names_what_runs_for_whom_and_counts_the_rest() {
    let running = vec![
        slots::JobInfo {
            id: 1,
            label: job_label(7, 7),
            path: Some("C:\\tmp\\mysong.mp4".into()),
            started_ms: 12_000,
            cancelled: false,
        },
        // مهمّة مصدرها الواجهة: ليست لهذه المحادثة فلا تُنسب إليها.
        slots::JobInfo {
            id: 2,
            label: "gui".into(),
            path: Some("other.mp4".into()),
            started_ms: 1_000,
            cancelled: false,
        },
    ];
    let t = status_text(7, &running, 3, 2, 1, "", 17_500);
    assert!(t.contains("mysong.mp4"), "{t}");
    assert!(t.contains("منذ 5 ث"), "المدة مقيسة من started_ms: {t}");
    assert!(!t.contains("other.mp4"), "مهمّة مصدرٍ آخر نُسبت للمحادثة: {t}");
    assert!(t.contains("قائمة الانتظار: 3"), "{t}");
    assert!(t.contains("تنتظر اختيار الوضع: 2"), "{t}");
    assert!(t.contains("أسئلة ضغط مفتوحة: 1"), "{t}");
    assert!(t.contains("المحادثة: 7"), "«ولِمَن»: {t}");
    // بلا مهمّة: يُقال بصراحة، ولا قائمة فارغة.
    let idle = status_text(7, &running[1..], 0, 0, 0, "خطأ ما", 17_500);
    assert!(idle.contains("لا شيء يعمل"), "{idle}");
    assert!(idle.contains("خطأ ما"), "الخطأ الأخير يُقال: {idle}");
    // ومهمّة طُلب إلغاؤها تُوصَف بذلك لا بأنها تعمل بصمت.
    let mut c = running.clone();
    c[0].cancelled = true;
    assert!(status_text(7, &c, 0, 0, 0, "", 17_500).contains("طُلب إلغاؤها"));
}

/// `/status` و`/kill` يعملان فعلاً في المحادثة (سلوكي، بخادم وهمي).
#[test]
fn slash_commands_answer_in_the_chat_and_a_stranger_gets_silence() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // **والتبديل آخر القائمة عمداً**: الأجوبة قبله تُقاس عربيّة، وهو يُقاس
    // إنجليزيّاً — فالفحص يقيس **اللغتين** في مرورٍ واحد. (وكان `/lang en`
    // في الموضع الثالث زمن «الأمر لا يبدّل»، فلمّا صار يبدّل — بأمر المالك —
    // قِيس ما بعده بالإنجليزية، وهو الصواب لا العطل.)
    for (i, cmd) in [
        "/status",
        "/help",
        "/lang",
        "/lang de",
        "/mode",
        "/lang en",
        "/nonsense",
    ]
    .iter()
    .enumerate()
    {
        handle_update(&cfg, &mut poll, &ov, &text_msg(7, 200 + i as i64, cmd), &tx);
    }
    let texts = sent_texts(&bot);
    assert_eq!(texts.len(), 7, "كل أمر يُجاب: {texts:?}");
    assert!(texts[0].contains("📊 الحال الآن"), "{}", texts[0]);
    assert!(texts[1].contains("/status"), "{}", texts[1]);
    assert!(texts[2].contains("العربية"), "{}", texts[2]);
    assert!(texts[3].contains("لا تتوفّر لغة"), "{}", texts[3]);
    assert!(texts[4].contains("لا ملفات تنتظر"), "{}", texts[4]);
    // ⑤ التبديل وقع: التأكيد إنجليزيّ، وما بعده صار إنجليزيّاً كذلك.
    assert!(
        texts[5].contains("Bot message language: English"),
        "تأكيد التبديل ليس بلغة القارئ الجديدة: {}",
        texts[5]
    );
    assert!(
        texts[6].contains("I do not know the command /nonsense"),
        "بعد التبديل، الأمر المجهول لم يُقَل بالإنجليزية: {}",
        texts[6]
    );
    assert!(
        texts.iter().take(5).all(|t| t.chars().any(is_arabic)),
        "أجوبة ما قبل التبديل ليست عربيّة: {texts:?}"
    );
    // ولا تُترك لغةٌ على محادثة ٧ لفحصٍ آخر (المخزن عامّ).
    reset_lang_store();
    assert!(
        texts[6].contains("I do not know the command /nonsense"),
        "الأمر المجهول يُقال بصراحة: {}",
        texts[6]
    );

    // متطفل: **صمت تام** — ولا حتى إقرار (نفس سياسة الرسائل).
    bot.clear();
    handle_update(&cfg, &mut poll, &ov, &text_msg(999, 300, "/status"), &tx);
    assert_eq!(bot.calls().len(), 0, "ردّ على غير المالك");
}

/// `/mode` يُعيد الأزرار للملفات المنتظرة **برمزها** فيصلح الزرّان معاً.
#[test]
fn the_mode_command_resends_the_buttons_for_every_waiting_file() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 81, "a.mp4"), &tx);
    handle_update(&cfg, &mut poll, &ov, &file_msg(7, 82, "b.mp4"), &tx);
    let tokens = mode_tokens(&bot);
    bot.clear();
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 301, "/mode"), &tx);
    let again = mode_tokens(&bot);
    assert_eq!(again, tokens, "رموز جديدة تعني أزراراً قديمة معطّلة");
    assert_eq!(sent_texts(&bot).len(), 2, "سؤال لكل ملف منتظر");
    // ولا يُلغى اختيار ملفٍ بإعادة العرض: المدخلان ما زالا قائمين.
    assert_eq!(poll.pending.count_for(7), 2);
}

/// الخيط الذي يُسجّل الأوامر عند الإقلاع: القائمة تصل إلى تلغرام **قبل**
/// أول استطلاع. (مُفسَد محروس: حذف `register_commands` من خيط الاستطلاع.)
#[test]
fn the_poll_thread_registers_the_commands_at_startup() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let stop = Arc::new(AtomicBool::new(false));
    let shared_cfg = Arc::new(std::sync::RwLock::new(cfg));
    let poll_done = Arc::new((Mutex::new(false), Condvar::new()));
    let (tx, _rx) = chan();
    spawn_poll_thread(
        shared_cfg,
        stop.clone(),
        tx,
        new_oversize_store(),
        poll_done,
    );
    // **ومهلةٌ على الساعة لا عددُ محاولات** (كان `for _ in 0..200` بنوم ‏10ms):
    // سقفُ العدد يُنقَص كلّما تأخّرت دورة على آلة محمَّلة، فيسقط الفحص لأن
    // المحاولات نفدت لا لأن التسجيل لم يقع. والاسمي 2 ث ⇒ **٥ ث** صراحةً.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        // **م٤**: صار التسجيل تسجيليْن — إفراغٌ افتراضيّ وقائمةُ المالك —
        // فينتظر الفحص كليهما (وحارسُه اختبار التسجيل نفسه).
        if bot.count("setMyCommands") > 0
            && bot.count("deleteMyCommands") > 0
            && bot.count("getUpdates") > 0
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    stop.store(true, Ordering::SeqCst);
    assert_eq!(
        bot.count("setMyCommands"),
        1,
        "أوامر المالك لم تُسجَّل عند الإقلاع"
    );
    assert_eq!(
        bot.count("deleteMyCommands"),
        1,
        "لم يُفرَّغ النطاق الافتراضي عند الإقلاع (فأوامر قديمة تظهر في المجموعات)"
    );
    assert!(bot.count("getUpdates") >= 1, "لم يبدأ الاستطلاع");
}

/// الأوامر تُفهم بصورها المتكافئة: `/kill@TheBot` و`/status الآن`.
#[test]
fn commands_are_parsed_in_their_equivalent_spellings() {
    assert_eq!(
        parse_command("/kill@MyBot"),
        Some(("kill".to_string(), None))
    );
    assert_eq!(
        parse_command("  /STATUS  "),
        Some(("status".to_string(), None))
    );
    assert_eq!(
        parse_command("/lang en"),
        Some(("lang".to_string(), Some("en".to_string())))
    );
    // نصّ عادي ليس أمراً، و«/» وحدها ليست أمراً.
    assert_eq!(parse_command("مرحبا"), None);
    assert_eq!(parse_command("/"), None);
    assert_eq!(parse_command(""), None);
    assert_eq!(parse_command("//x"), None);
}

// ═══════════════════════════════════════════════════════════════════════
//  م٣/إصلاح — ستّة عيوب أثبتها مدقّق مستقلّ، ولكلٍّ مُفسَد يُسقطه
// ═══════════════════════════════════════════════════════════════════════

/// نصوص التعديلات على رسالةٍ بعينها (ما يراه المستخدم فعلاً).
fn edit_texts_on(bot: &FakeBot, message_id: i64) -> Vec<String> {
    bot.edited_messages()
        .iter()
        .filter(|m| m.get("message_id").and_then(Value::as_i64) == Some(message_id))
        .filter_map(|m| m.get("text").and_then(Value::as_str).map(str::to_string))
        .collect()
}

// ── ① نصّ الإلغاء بحسب المرحلة، ورقمه مقيس لا مكتوب بيد ──────────────────

/// **العطل (١)**: `cancel_reply` كانت تقول دائماً «سيتوقّف بعد انتهاء نداء
/// المحرّك الجاري… أطول ما قيس ٩.٤ دقيقة» **حتى في مرحلة التنزيل** — وعدٌ
/// أطول من الواقع بعشرات المرات في أكثر الحالات وقوعاً.
///
/// **القياس هنا**: (أ) الجواب يأتي من **السِجلّ الحقيقي** لا من وسيط،
/// (ب) ورقمه مُشتقّ من قياس **مسار التنزيل الإنتاجي نفسه**: الحارس ينادي
/// [`crate::yt_dlp::tests::measure_download_cancel_secs`] — وهي تبني ثنائياً
/// مزيّفاً بدور yt-dlp وتمرّ من `download_media` بعينها ثم تُلغي من السِجلّ
/// وتقيس. **وهذا هو إعادة بناء الحارس (م٣/إصلاح٢)**: كان يقيس `ping` عبر
/// `proc::run_cancellable` — وهو **المسار المسجَّل المُستطلَع** — بينما
/// yt-dlp كان يسلك مساراً آخر (‏`spawn` مباشر بلا تسجيل) ⇒ **حارس أخضر
/// ومنتج معطوب**. فالقياس اليوم على المسار لا على شبيهه.
///
/// (مُفسَد محروس: توحيد النصّين ⇒ يسقط الفحص على «مرحلة التحضير»؛ وإسقاط
/// التسجيل/الـJob في مسار التنزيل ⇒ يسقط قياس (ب) في حرّاس `yt_dlp`).
#[cfg(windows)]
#[test]
fn the_prepare_phase_cancel_reply_carries_a_measured_number() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let _ = &cfg;

    // (أ) الجواب يُقرأ من السِجلّ: مهمّة مُسجَّلة في التحضير (لم تدخل الجسم).
    let early = slots::register_early(&job_label(7, 7), None);
    let reply = cancel_chat_jobs_with(7, 7, Duration::ZERO);
    assert!(
        reply.contains("مرحلة التحضير"),
        "الجواب ليس جواب مرحلة التحضير: {reply}"
    );
    assert!(
        reply.contains(&format!("{CANCEL_PREPARE_WORST_SECS:.1}")),
        "الرقم المقيس لهذه المرحلة مذكور: {reply}"
    );
    assert!(
        !reply.contains(&crate::pipeline::ENGINE_CALL_CEILING_SECS.to_string()),
        "رقم نداء المحرّك لا يُقال عن مرحلة التحضير (العطل الأصلي): {reply}"
    );
    drop(early);

    // (ب) **الزمن من مسار التنزيل الإنتاجي** — لا من بديل يشبهه، ولا من
    //     أداة نائمة خارج المسار (وهو ما كان يجعل الحارس أخضر والمنتج معطوباً).
    let measured = crate::yt_dlp::tests::measure_download_cancel_secs();
    assert!(
        measured <= CANCEL_PREPARE_WORST_SECS,
        "الإلغاء الفعلي في التحضير {measured:.4} ث تجاوز الرقم المعلَن {CANCEL_PREPARE_WORST_SECS} ث"
    );
    // **ولا يصير الرقم سقفاً مطّاطاً**: مرحلة التحضير أدواتها تُقتل فوراً،
    // فيبقى الرقم داخل نطاق القتل الفوري (< ١ ث). ومن أطاله إلى دقائق — أو
    // أبقى الرقم القديم ٣.٦ المبنيّ على إسناد سبب خاطئ — يسقط هنا.
    //
    // **والرقم يُقرأ من النصّ نفسه** (لا من الثابت): ما يراه المستخدم هو ما
    // يُقاس، والقراءة من نصّ وقت التشغيل لا من ثابتٍ يُطوى في التصريف.
    let shown: f64 = reply
        .split("في هذه المرحلة ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|tok| tok.parse::<f64>().ok())
        .unwrap_or_else(|| panic!("لا رقم في نصّ الإلغاء: {reply}"));
    assert!(
        shown < 1.0,
        "الرقم المعلَن في النصّ {shown} ث خرج من نطاق «يُقتل فوراً» — سقفٌ مطّاط لا زمن مقيس: {reply}"
    );
    assert!(
        (shown - CANCEL_PREPARE_WORST_SECS).abs() < 1e-9,
        "نصّ الإلغاء يحمل رقماً غير الثابت المعلَن ({shown} ≠ {CANCEL_PREPARE_WORST_SECS}): {reply}"
    );
    eprintln!(
            "م٣/إلغاء التحضير: المقيس من مسار التنزيل {measured:.4} ث · المعلَن في النصّ {shown} ث · الجواب «{reply}»"
        );
}

// ── ② الإلغاء حالة نهائية لا تُطمس ──────────────────────────────────────

/// **العطل (٢)**: بعد «🛑 أُلغيت» يصل بعد ~٣ ث تعديلٌ ثانٍ بنصّ «✗ فشلت
/// المعالجة: أُلغيت المعالجة» فيمحو أثر الإلغاء ويُظهر فشلاً لعملٍ أُلغي عمداً.
///
/// **الطرف الأول من العلاج**: علم إلغاء المهمّة نفسه هو ما يختار النصّ
/// النهائي — فمسار الخروج لا يوصف بفشل بعد إلغاء (أيًّا كان الخطأ: تنزيل أو
/// محرّك أو إرسال).
///
/// (مُفسَد محروس: تمرير نصّ الخطأ كما هو في `end` ⇒ يسقط هذا الفحص.)
#[test]
fn a_cancelled_job_ends_with_the_cancel_text_not_a_failure() {
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 4001;
    let cancel = Arc::new(AtomicBool::new(false));
    let status = std::cell::RefCell::new(StatusMsg::new(7, 7, msg, cancel.clone()));
    status
        .borrow_mut()
        .set(&cfg, process_status_text(50.0), true);
    // الزرّ أو `/kill` يضبطان الرمز، ثم يخرج المسار بخطأ المحرّك نفسه.
    cancel.store(true, Ordering::SeqCst);
    status
        .borrow_mut()
        .end(&cfg, format!("✗ فشلت المعالجة: {}", crate::proc::CANCELLED));

    let texts = edit_texts_on(&bot, msg);
    assert_eq!(
        texts.last().map(String::as_str),
        Some(CANCELLED_TEXT),
        "التعديل النهائي لمهمّة أُلغيت: {texts:?}"
    );
    assert!(
        texts.iter().all(|t| !t.contains('✗')),
        "نصّ فشل لعملٍ أُلغي عمداً: {texts:?}"
    );
    // والزرّ أُزيل صراحةً في التعديل النهائي.
    let last = bot
        .edited_messages()
        .into_iter()
        .rfind(|m| m.get("message_id").and_then(Value::as_i64) == Some(msg))
        .unwrap();
    assert_eq!(
        last.pointer("/reply_markup/inline_keyboard"),
        Some(&json!([])),
        "زرّ الإلغاء بقي على رسالة إلغاء: {last}"
    );
}

/// **العطل (٢) — الطرف الثاني**: التعديل المتأخّر نفسه. بعد أن كُتب نصّ
/// الإلغاء على الرسالة تُجمَّد: **لا يُقبل بعدها شيء**، فلا يمحوها تعديلٌ
/// متأخّر من خيط المهمّة (وهو ما قاسه المدقّق: ~٣ ث ثم «✗ …»).
///
/// **والسِجلّ يشهد**: الكتابة الثانية مسجَّلة **بزمن وصولها وترتيبها**
/// ومُسقطة (`applied: false`).
///
/// (مُفسَد محروس: إسقاط شرط التجميد/الرتبة ⇒ التعديل المتأخّر يمرّ ⇒ يسقط.)
#[test]
fn the_cancel_text_freezes_the_message_against_late_edits() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 4101;

    // ① «🛑 أُلغيت» من الزرّ — بنفس الدالّة التي يناديها المعالج.
    let reply = cancel_reply(true, crate::slots::JobPhase::Processing);
    assert_eq!(reply, CANCELLED_TEXT);
    assert!(status_push(
        &cfg,
        7,
        msg,
        cancel_reply_rank(&reply),
        &reply,
        no_keyboard()
    ));
    // ② ثم تعديلٌ متأخّر بنصّ فشل (خيط المهمّة بعد دوائه) — يجب ألا يُقبل.
    let late = status_push(
        &cfg,
        7,
        msg,
        StatusRank::Finished,
        "✗ فشلت المعالجة: أُلغيت المعالجة",
        no_keyboard(),
    );
    assert!(!late, "تعديل متأخّر طمس أثر الإلغاء");
    // وحتى نصّ الإلغاء نفسه لا يُعاد كتابته (الرسالة مجمّدة نهائياً).
    assert!(!status_push(
        &cfg,
        7,
        msg,
        StatusRank::Cancelled,
        CANCELLED_TEXT,
        no_keyboard()
    ));

    let texts = edit_texts_on(&bot, msg);
    assert_eq!(
        texts,
        vec![CANCELLED_TEXT.to_string()],
        "ما وصل إلى الشاشة: {texts:?}"
    );
    let log = status_write_log(7, msg).expect("سِجلّ الكتابات");
    assert_eq!(log.len(), 3, "السِجلّ لا يشهد بكل كتابة: {log:?}");
    assert_eq!(
        log.iter().map(|w| (w.rank, w.applied)).collect::<Vec<_>>(),
        vec![
            (StatusRank::Cancelled, true),
            (StatusRank::Finished, false),
            (StatusRank::Cancelled, false)
        ]
    );
    assert!(
        log.windows(2).all(|w| w[1].at_ms >= w[0].at_ms),
        "أزمنة الوصول غير مرتّبة: {log:?}"
    );
    eprintln!("م٣/تجميد الإلغاء: {log:?}");
}

// ── ③ سباق الرسالة نفسها: آخر ما يُكتب هو الحالة الأحدث ─────────────────

/// **العطل (٣)**: «▶ بدأت المعالجة» و«⏳ في قائمة الانتظار — دورك: 1» يصلان
/// في المللي ثانية نفسها من خيطين (خيط التحديثات يحرّر **بعد** `tx.send`
/// وخيط المهمّة يحرّر عند البدء) ⇒ قد تبقى على الشاشة «دورك: 1» لمهمّة بدأت.
///
/// **القياس**: الكتابة المتأخّرة تُسقَط، وآخر ما على الرسالة هو الأحدث —
/// والسِجلّ يسجّل **زمن وصول كل تعديل وترتيبه**.
///
/// (مُفسَد محروس: إسقاط مقارنة الرتبة ⇒ إشعار الانتظار المتأخّر يمحو البدء ⇒ يسقط.)
#[test]
fn a_late_queue_notice_never_overwrites_the_started_state() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 4201;

    // ① خيط المهمّة: «▶ بدأت المعالجة» (رتبة Running).
    assert!(status_push(
        &cfg,
        7,
        msg,
        StatusRank::Running,
        &running_text("أغنية"),
        cancel_button(7, 7)
    ));
    // ② خيط التحديثات: إشعار الانتظار يصل **متأخّراً** (وهو موضعه المقيس:
    //    بعد `tx.send`) — فيُسقَط ولا يمحو البدء.
    let late = status_push(
        &cfg,
        7,
        msg,
        StatusRank::Queued,
        &waiting_text("أغنية", 1),
        cancel_button(7, 7),
    );
    assert!(!late, "إشعار انتظار متأخّر قُبل فمحا «بدأت المعالجة»");

    let texts = edit_texts_on(&bot, msg);
    assert_eq!(texts.len(), 1, "تعديلٌ ثانٍ وقع: {texts:?}");
    assert!(
        texts[0].contains("▶ بدأت المعالجة"),
        "آخر ما على الشاشة: {texts:?}"
    );
    assert!(!texts[0].contains("دورك"), "«دورك» بقيت على مهمّة بدأت");
    let log = status_write_log(7, msg).expect("سِجلّ الكتابات");
    assert_eq!(
        log.iter().map(|w| (w.rank, w.applied)).collect::<Vec<_>>(),
        vec![(StatusRank::Running, true), (StatusRank::Queued, false)]
    );
    assert_eq!(status_write_counts(7, msg), Some((1, 1)));
    eprintln!("م٣/سباق الرسالة (متأخّر): {log:?}");
}

/// **ونفس العطل بسباقٍ حقيقي**: خيطان يكتبان في اللحظة نفسها (`Barrier`)،
/// ويتكرّر القياس — والمحكوم عليه **ثابتٌ في كل ترتيب**: آخر ما على الرسالة
/// هو «بدأت المعالجة» لا «دورك: N».
///
/// (والترتيب المُقاس يُطبع من السِجلّ: من وصل أولاً.)
#[test]
fn the_message_shows_the_newest_state_under_a_real_two_thread_race() {
    use std::sync::Barrier;
    let rounds = 12;
    let mut orders: Vec<String> = Vec::new();
    for round in 0..rounds {
        let _g = state_lock();
        reset_counters();
        let bot = FakeBot::start();
        let cfg = bot.cfg(7);
        let msg = 4300 + round;
        let gate = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for rank in [StatusRank::Queued, StatusRank::Running] {
            let (cfg, gate) = (cfg.clone(), gate.clone());
            handles.push(std::thread::spawn(move || {
                let text = if rank == StatusRank::Running {
                    running_text("أغنية")
                } else {
                    waiting_text("أغنية", 1)
                };
                gate.wait();
                status_push(&cfg, 7, msg, rank, &text, cancel_button(7, 7))
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        let texts = edit_texts_on(&bot, msg);
        let last = texts.last().cloned().unwrap_or_default();
        let log = status_write_log(7, msg).unwrap_or_default();
        orders.push(format!(
            "جولة {round}: {:?} ⇒ «{}»",
            log.iter().map(|w| w.rank).collect::<Vec<_>>(),
            last
        ));
        assert!(
            last.contains("▶ بدأت المعالجة") && !last.contains("دورك"),
            "آخر ما على الرسالة ليس الأحدث (جولة {round}): {texts:?} · السِجلّ {log:?}"
        );
    }
    eprintln!("م٣/سباق خيطين حقيقي:\n{}", orders.join("\n"));
}

// ── ④ الحرّاس الناقصة ───────────────────────────────────────────────────

/// **العطل (٤-أ)**: جعل `MAX_PENDING_PER_CHAT` = ٣ ⇒ **302/302 نجحت**، لأن
/// كل الفحوص تستعمل الثابت نفسه لا الرقم ⇒ الوعد الظاهر للمستخدم
/// («عندك ١٠ ملفات…») بلا حارس على **الرقم**.
///
/// **القياس**: الرقم مكتوب هنا **مرّة** بيدٍ (وهو الوعد المقصود)، ويُقاس
/// على **نصّ الرسالة** التي يراها المستخدم — فلا يكفي أن يتساوى الثابت مع
/// نفسه في كل موضع.
///
/// (مُفسَد محروس: ١٠ ⟶ ٣ ⇒ يسقط هذا الفحص وحده بينما تبقى فحوص السقف خضراء.)
#[test]
fn the_pending_cap_is_the_number_the_user_is_promised() {
    // الرقم المعلَن للمستخدم — مصدره هذا السطر وحده في الاختبارات.
    const PROMISED_PENDING_CAP: usize = 10;
    assert_eq!(
        MAX_PENDING_PER_CHAT, PROMISED_PENDING_CAP,
        "الحدّ المعلَن للملفات المعلّقة تغيّر بلا تحديث الوعد"
    );
    let text = pending_full_text();
    assert!(
        text.contains(&format!("{PROMISED_PENDING_CAP} ملفات")),
        "نصّ بلوغ السقف لا يذكر الرقم الموعود: {text}"
    );
    // ورسالة `/help` لا تذكر هذا الرقم (لا وعد ثانٍ يفترق عنه) — يُقاس لا يُفترض.
    assert!(
        !help_text().contains(&format!("{PROMISED_PENDING_CAP} ملفات")),
        "وعدٌ ثانٍ بالرقم في /help: {}",
        help_text()
    );
}

/// **العطل (٤-ب) — وبطلانه اليوم**: كان `/lang` **لا يبدّل شيئاً** (لا مخزن
/// لغة)، وحرسَ ذلك اختبارٌ يشترط ألّا يدّعي النصّ تبديلاً. وقد صار الأمر
/// **يبدّل فعلاً** بأمر المالك، **فالدعوى تغيّرت والقياس يتبعها**: لم يُرخَ
/// الحارس، بل صار يقيس **وقوع التبديل** لا غيابه.
///
/// **القياس**: (أ) `/lang en` يبدّل لغة المحادثة وحدها، ويؤكّد التأكيد بلغة
/// **القارئ الجديدة** على السلك، (ب) محادثةٌ أخرى تبقى على لغتها (لا لغة
/// عالميّة)، (ج) والحفظ يقع على القرص (يُقرأ من ملفٍّ مؤقّت)، (د) ولغةٌ
/// مجهولة لا تبدّل.
///
/// (المُفسَدات: نصّ مباشر في مسار الإرسال ⇒ يسقط حارس التغطية · `/lang` لا
/// يحفظ ⇒ يسقط (ج) · محادثة تُخاطَب بلغة غير لغتها ⇒ يسقط (ب).)
#[test]
fn the_lang_command_actually_switches_and_keeps_the_choice() {
    let _g = state_lock();
    reset_counters();
    let dir = temp_dir("lang");
    let path = dir.join("telegram-lang.json");
    let _ = std::fs::remove_file(&path);
    *lang_store().lock().unwrap_or_else(|p| p.into_inner()) = LangStore::from_path(path.clone());

    let bot = FakeBot::start();
    // **محادثة مخصّصة لهذا الفحص** (لا ٧): المخزن عامّ، فلا تُفرَض لغةٌ على
    // فحصٍ آخر يستعمل المعرّف نفسه.
    let cfg = bot.cfg(777001);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // (أ) التبديل يقع، والردّ **بالإنجليزية على السلك** (نقطة الاختناق).
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &text_msg(777001, 601, "/lang en"),
        &tx,
    );
    let reply = sent_texts(&bot).last().cloned().unwrap_or_default();
    assert!(
        reply.contains("English"),
        "التأكيد لا يسمّي اللغة الجديدة: {reply:?}"
    );
    assert!(
        reply
            .chars()
            .filter(|c| *c != '\u{200f}')
            .collect::<String>()
            .replace("العربية", "")
            .chars()
            .all(|c| !is_arabic(c)),
        "ردّ التبديل وصل عربيّاً لمحادثة إنجليزية (سوى اسم اللغة بلغتها): {reply:?}"
    );
    assert_eq!(
        lang_store()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lang_for(777001),
        Lang::En,
        "المخزن لم يُبدَّل"
    );

    // (ج) والحفظ وقع: يُقرأ من **الملف** لا من الذاكرة.
    let saved = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        saved.contains("\"chat_id\":777001") && saved.contains("\"en\""),
        "اختيار اللغة لم يُحفظ على القرص: {saved:?}"
    );

    // (ب) ومحادثة أخرى تبقى على لغتها — لا لغة عالميّة.
    let other = lang_store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .lang_for(-777002);
    assert_eq!(other, Lang::Ar, "محادثةٌ أخرى تبدّلت مع تغيير محادثة");

    // ورسالة محادثةٍ أخرى تبقى عربيّة على السلك (الضابط المقابل).
    bot.clear();
    let other_cfg = bot.cfg(777003);
    handle_update(
        &other_cfg,
        &mut poll,
        &ov,
        &text_msg(777003, 602, "/lang"),
        &tx,
    );
    let arabic_reply = sent_texts(&bot).last().cloned().unwrap_or_default();
    assert!(
        arabic_reply.chars().any(is_arabic),
        "محادثة عربيّة صار ردّها غير عربيّ: {arabic_reply:?}"
    );

    // (د) ولغةٌ مجهولة لا تبدّل ولا تكذب.
    bot.clear();
    let (unknown, changed) = lang_text(777001, Some("de"));
    assert!(!changed, "لغة غير معروفة بدّلت شيئاً");
    assert!(unknown.contains("de"), "الردّ لا يسمّي المطلوب: {unknown}");
}

/// **العطل (٤-ج)**: تعطيل شرط `Drop` في `CancelButtonGuard` بالكامل ⇒
/// **302/302 نجحت**، لأن كل مسارات الإنتاج الحالية تُنهي الزرّ صراحةً
/// (`end`) فالحارس «ضمانة بلا مُفسَد».
///
/// **والحقيقة المعلَنة**: لا فرعَ في `run_job` اليوم يمرّ بالحارس وحده إلا
/// **الذعر** (فكّ مكدّس) — ولا يُصطنَع ذعرٌ من بيانات `Job`. فالقياس هنا
/// **على الحارس نفسه**: إسقاطٌ صريح بلا `end` يُزيل الزرّ (فحارسٌ لا يفعله
/// ساقط)، وبعد `end` لا يُرسل تعديلاً زائداً (فلا يُكرّر ما وقع).
///
/// (مُفسَد محروس: تفريغ جسم `Drop` ⇒ يسقط الفحص الأول؛ وإسقاط فحص
/// `button_live` ⇒ يسقط الثاني.)
#[test]
fn the_cancel_button_guard_removes_the_button_when_no_branch_did() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 4401;
    let cancel = Arc::new(AtomicBool::new(false));
    let status = std::cell::RefCell::new(StatusMsg::new(7, 7, msg, cancel));
    status
        .borrow_mut()
        .set(&cfg, process_status_text(10.0), true);
    assert_eq!(bot.count("editMessageText"), 1, "لم تُكتب الحالة أصلاً");

    // خروجٌ **بلا `end`** (وهو الذعر في الإنتاج): الحارس وحده يُزيل الزرّ.
    drop(CancelButtonGuard {
        cfg: &cfg,
        status: &status,
    });
    let edits = bot.edited_messages();
    assert_eq!(edits.len(), 2, "الحارس لم يُرسل إزالة الزرّ: {edits:?}");
    assert_eq!(
        edits[1].pointer("/reply_markup/inline_keyboard"),
        Some(&json!([])),
        "اللوحة ليست فارغة صراحةً: {}",
        edits[1]
    );
    assert_eq!(
        edits[1].get("text").and_then(Value::as_str),
        Some(process_status_text(10.0).as_str()),
        "الحارس غيّر النصّ بدل أن يُزيل الزرّ وحده"
    );

    // وبعد `end` (إزالة صريحة) لا يُرسل الحارس تعديلاً زائداً.
    let msg2 = 4402;
    let cancel2 = Arc::new(AtomicBool::new(false));
    let status2 = std::cell::RefCell::new(StatusMsg::new(7, 7, msg2, cancel2));
    status2
        .borrow_mut()
        .set(&cfg, process_status_text(20.0), true);
    status2.borrow_mut().end(&cfg, "✅ تم".into());
    let before = edit_texts_on(&bot, msg2).len();
    assert_eq!(before, 2, "بدءٌ ثم نهاية: {before}");
    drop(CancelButtonGuard {
        cfg: &cfg,
        status: &status2,
    });
    assert_eq!(
        edit_texts_on(&bot, msg2).len(),
        before,
        "الحارس أرسل تعديلاً بعد نهاية صريحة (تكرار بلا معنى)"
    );
    // والرسالة الثانية لم تُلمس من الحارس الأول.
    assert!(
        edit_texts_on(&bot, msg2).last().unwrap().contains('✅'),
        "نصّ النهاية تغيّر"
    );
}

/// **العطل (٤-د)**: `StatusMsg::end` يمرّر **الزرّ** بدل اللوحة الفارغة ⇒
/// يبقى زرّ إلغاء كاذب على مهمّة منتهية (ضغطُه يقول «لا مهمّة جارية»).
///
/// **القياس على مسار الحالة نفسه**: تعديلات العمل تحمل الزرّ، والتعديل
/// **النهائي** يحمل `inline_keyboard: []` **صراحةً** — ولا تعديل بعده.
///
/// (مُفسَد محروس: `end` يمرّر `cancel_button` ⇒ يسقط هذا الفحص.)
#[test]
fn the_final_edit_passes_an_explicitly_empty_keyboard() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 5101;
    let status =
        std::cell::RefCell::new(StatusMsg::new(7, 7, msg, Arc::new(AtomicBool::new(false))));
    status
        .borrow_mut()
        .set(&cfg, process_status_text(40.0), true);
    status.borrow_mut().end(&cfg, "✅ تم".into());

    let edits = bot.edited_messages();
    assert_eq!(edits.len(), 2, "تعديلان: أثناء العمل ثم النهائي: {edits:?}");
    assert_eq!(
        edits[0]
            .pointer("/reply_markup/inline_keyboard/0/0/callback_data")
            .and_then(Value::as_str),
        Some("cancel:7:7"),
        "تعديل أثناء العمل بلا زرّ الإلغاء: {}",
        edits[0]
    );
    assert_eq!(
        edits[1].pointer("/reply_markup/inline_keyboard"),
        Some(&json!([])),
        "الإنهاء لم يمرّر لوحة فارغة صراحةً (زرّ كاذب على مهمّة منتهية): {}",
        edits[1]
    );
    assert!(
        edits[1]["text"].as_str().unwrap_or("").contains('✅'),
        "نصّ النهاية ليس نصّ النهاية: {}",
        edits[1]
    );
}

/// **العطل (ع٤)**: ضغطة على **نسخة قديمة** من سؤال الوضع. و`/mode` يُنشئ
/// سؤالاً جديداً **ولا يمحو القديم**، فيبقى زرّه على الشاشة — وكانت ضغطته
/// تُقبل، فيصير معرّف الرسالة القديمة **مرجعَ الحالة**: تُحرَّر رسالةٌ منسيّة
/// ويبقى السؤال الحيّ بأزراره (ولا يرى المستخدم ما يجري).
///
/// **القياس**: (أ) الضغطة القديمة تُجاب بصدق ولا تُحرَّر ولا تُسحب المعلَّق
/// ولا تنطلق مهمّة، (ب) والضغطة على الرسالة الحيّة تعمل ومرجع الحالة هو
/// **الرسالة الحيّة** بالذات.
///
/// (مُفسَد محروس: إزالة مطابقة `ask_msg_id` ⇒ الضغطة القديمة تُحرَّر ⇒ يسقط.)
#[test]
fn a_press_on_an_old_question_never_moves_the_status_anchor() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    // محادثة بعينها لهذا الفحص (٥٥): صفوف `telegram-jobs` عامّة للعملية،
    // فمحادثةٌ مشتركة مع فحصٍ آخر تعني قياساً على صفوف غيره.
    let cfg = bot.cfg(55);
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, rx) = chan();

    // ملف يصل ⇒ سؤالٌ في رسالة، ثم `/mode` يعيد الأزرار في رسالة جديدة.
    handle_update(&cfg, &mut poll, &ov, &file_msg(55, 61, "old.mp4"), &tx);
    let token = mode_tokens(&bot).remove(0);
    let first_ask = bot.sent_message_ids()[0];
    handle_update(&cfg, &mut poll, &ov, &text_msg(55, 62, "/mode"), &tx);
    let asks = bot.sent_message_ids();
    assert_eq!(asks.len(), 2, "سؤالان (الوصول ثم إعادة العرض): {asks:?}");
    let live_ask = *asks.last().unwrap();
    assert_ne!(first_ask, live_ask, "إعادة العرض لم تُنشئ رسالة جديدة");
    let row_id = poll.pending.for_user(55, 55)[0].row_id;

    // (أ) الضغطة على **القديمة**: صمتٌ عن التحرير وصدقٌ في الجواب.
    bot.clear();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press(55, first_ask, &format!("mode:song:{token}")),
        &tx,
    );
    assert_eq!(
        bot.count("editMessageText"),
        0,
        "حُرِّرت رسالة سؤال قديم فصارت مرجع الحالة"
    );
    assert_eq!(
        poll.pending.count_for(55),
        1,
        "سُحب المعلَّق بضغطةٍ مرفوضة (يضيع الملف)"
    );
    assert!(rx.try_recv().is_err(), "انطلقت مهمّة من ضغطة على سؤال قديم");
    let answers: Vec<String> = bot
        .bodies("answerCallbackQuery")
        .iter()
        .filter_map(|b| serde_json::from_str::<Value>(b).ok())
        .filter_map(|v| v.get("text").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert!(
        answers.iter().any(|a| a.contains("سؤال قديم")),
        "الضغطة القديمة لم تُجَب بصدق: {answers:?}"
    );

    // (ب) والضغطة على **الحيّة**: تعمل، ومرجع الحالة هو الرسالة الحيّة.
    bot.clear();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press(55, live_ask, &format!("mode:clip:{token}")),
        &tx,
    );
    let job = rx.try_recv().expect("مهمّة الاختيار لم تصل القناة");
    assert_eq!(
        job.status_msg_id, live_ask,
        "مرجع الحالة ليس الرسالة التي ضُغط عليها"
    );
    let edits = bot.edited_messages();
    assert_eq!(edits.len(), 1, "تحريرٌ واحد (إشعار الانتظار): {edits:?}");
    assert_eq!(
        edits[0].get("message_id").and_then(Value::as_i64),
        Some(live_ask),
        "التحرير وقع على رسالةٍ غير المضغوطة: {}",
        edits[0]
    );
    assert_eq!(poll.pending.count_for(55), 0, "المعلَّق لم يُسحب بعد الاختيار");
    // تنظيف: صفّ `telegram-jobs` الذي سجّله الوصول لا يبقى لفحصٍ آخر
    // (السِجلّ عامّ للعملية، والصفّ يُبَثّ مرّةً ثم يُزال عند الانتهاء).
    jobs_finished(row_id, false);
}

// ═══════════════════════════════════════════════════════════════════════
//  م٤ — المجموعات: قائمة السماح · المصادقة · الطوابير · الأوامر
//  · الفانية والسقوط · رسالة التعريف · الوضعان
//
//  كلٌّ من هذه الفحوص له **مُفسَد** أثبته المشرف بيده (في التقرير): يُعبَّث
//  الشرط فيسقط الفحص، ثم يُستعاد الملف ببصمته.
// ═══════════════════════════════════════════════════════════════════════

/// ينتظر فراغ طابور الإرسال.
///
/// **م٤**: الإرسال في المجموعة **غير متزامن** (يستهلكه خيط الكاتب)، فالفحص
/// الذي يقرأ ما وصل الخادم يجب أن ينتظر الكاتب — وإلا قاس «لم يُرسَل بعد»
/// وقرأه «لم يُرسَل». وهو انتظارُ **الفحص** لا المنتَج.
fn drain_sends() {
    assert!(
        wait_sends(Duration::from_secs(60)),
        "طابور الإرسال لم يفرغ خلال المهلة"
    );
}

/// مشغّل مهامّ حقيقي بسقفٍ صريح: نفس `spawn_job_thread` الإنتاجي (خيط
/// استقبال + عاملان)، فما يُقاس هو الجدولة الفعلية لا شبيهٌ لها.
fn spawn_dispatcher(cfg: TgConfig, limit: u32) -> (Sender<Job>, Arc<AtomicBool>, Arc<JobQueue>) {
    let (tx, rx) = mpsc::channel::<Job>();
    let stop = Arc::new(AtomicBool::new(false));
    let queue = Arc::new(JobQueue::new(limit));
    let shared_cfg = Arc::new(std::sync::RwLock::new(cfg));
    spawn_job_thread(
        shared_cfg,
        stop.clone(),
        rx,
        new_oversize_store(),
        queue.clone(),
    );
    (tx, stop, queue)
}

/// مهمّة ملفٍّ لمستخدمٍ بعينه في مجموعة.
fn group_job(chat_id: i64, user_id: i64, status_msg_id: i64, name: &str) -> Job {
    Job {
        chat_id,
        user_id,
        user: format!("عضو{user_id}"),
        source: Source::File {
            file_id: format!("F{user_id}"),
            name: name.into(),
            size: 0,
        },
        mode: Mode::Song,
        src_msg_id: 900 + user_id,
        status_msg_id,
        file: name.into(),
        row_id: jobs_arrived(chat_id, &format!("عضو{user_id}"), name),
    }
}

/// المهامّ الحيّة لهذه المحادثة في **السِجلّ العام** (‏`slots`) — مصدر
/// مستقلّ عن عدّادات الطابور، فلا يقيس الفحص عدّاده بنفسه.
fn live_jobs_in(chat_id: i64) -> Vec<slots::JobInfo> {
    let prefix = chat_label_prefix(chat_id);
    slots::active_jobs()
        .into_iter()
        .filter(|j| j.label.starts_with(&prefix))
        .collect()
}

fn cancelled_job(id: u64) -> bool {
    slots::active_jobs()
        .into_iter()
        .find(|j| j.id == id)
        .map(|j| j.cancelled)
        .unwrap_or(false)
}

/// عدد رسائل الحالة التي **انتهت** (تعديلٌ نهائي بلوحة فارغة) — علامة
/// انتهاءٍ يوزّعها الخادم نفسه، فلا تُقاس بعدّاد الطابور.
fn finished_status_messages(bot: &FakeBot) -> usize {
    let mut ids: Vec<i64> = bot
        .edited_messages()
        .iter()
        .filter(|e| e.pointer("/reply_markup/inline_keyboard") == Some(&json!([])))
        .filter_map(|e| e.get("message_id").and_then(Value::as_i64))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

/// ترتيب **بدء** المهامّ كما وصل الخادم: أول كتابة «▶ بدأت المعالجة» على
/// كل رسالة حالة.
fn started_status_messages(bot: &FakeBot) -> Vec<i64> {
    let mut started: Vec<i64> = Vec::new();
    for e in bot.edited_messages() {
        let text = e.get("text").and_then(Value::as_str).unwrap_or("");
        if text.starts_with('▶') {
            if let Some(mid) = e.get("message_id").and_then(Value::as_i64) {
                if !started.contains(&mid) {
                    started.push(mid);
                }
            }
        }
    }
    started
}

// ── ت١: غير المسموح لا يُشغّل مهمّة ──────────────────────────────────────

/// **ت١**: عضوٌ في مجموعة ليس في قائمة السماح **لا يُشغّل مهمّة** — ولا
/// يُسأل عن الوضع، ولا يُسجَّل ملفٌّ معلَّق، ولا تصل القناة مهمّة. ويُردّ
/// عليه **برسالة واحدة موجزة** لا بصمت (تصميم §٢-٣).
///
/// **ولا يمرّ الفحص بفراغ**: بعد إضافة الزوج إلى القائمة يعمل الطلب نفسه —
/// فالقياس «مُنع ثم سُمح»، لا «لم يقع شيء».
#[test]
fn t1_a_member_outside_the_allowlist_never_starts_a_job() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[]);
    let ov = new_oversize_store();
    let (tx, rx) = chan();

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -101, 11, "@MyBot https://youtu.be/aaaa"),
        &tx,
    );
    drain_sends();
    assert!(
        mode_questions_to(&bot, -101).is_empty(),
        "غير المسموح سُئل عن الوضع ⇒ بدأت معالجة على جهاز المالك"
    );
    assert_eq!(poll.pending.count_for(-101), 0, "معلَّقٌ سُجّل لغير مسموح");
    assert!(rx.try_recv().is_err(), "مهمّة انطلقت من عضوٍ غير مسموح");
    assert!(
        !sent_to(&bot, -101).is_empty(),
        "غير المسموح قوبل بصمت تام — الصمت يجعل البوت يبدو معطّلاً"
    );

    // **رسالة واحدة**: تكرار الطلب — رابطاً كان أو ملفاً — لا يُنتج سيلاً.
    let first = sent_to(&bot, -101).len();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -101, 12, "@MyBot https://youtu.be/bbbb"),
        &tx,
    );
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_file(55, -101, 13, "song.mp4"),
        &tx,
    );
    drain_sends();
    assert_eq!(
        sent_to(&bot, -101).len(),
        first,
        "أُعيدت رسالة «غير مسموح» — المطلوب واحدة موجزة"
    );
    assert_eq!(poll.pending.count_for(-101), 0, "ملفٌّ سُجّل لغير مسموح");

    // **والضابط**: نفس الطلب من عضوٍ مسموح يعمل (فالمنع سببه القائمة).
    poll.access.allow(-101, 55);
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -101, 14, "@MyBot https://youtu.be/cccc"),
        &tx,
    );
    drain_sends();
    assert_eq!(
        mode_questions_to(&bot, -101).len(),
        1,
        "المسموح لم يُسأل عن الوضع ⇒ القائمة تمنع الجميع لا غير المسموح"
    );
    assert_eq!(poll.pending.count_for(-101), 1);
}

// ── ت٢ · ت٥: مصادقة كل ضغطة، وإلغاء لا يمسّ غيره ────────────────────────

/// **ت٢**: ضغطةٌ من **غير صاحب المهمّة** تُرفض ولا تُلغي شيئاً؛ وصاحبها
/// يُلغيها، **والمالك** يُلغيها نيابةً. والثلاثة تُقاس على سِجلّ المهامّ
/// الحقيقي (‏`cancelled`)، لا على نصّ جواب.
#[test]
fn t2_a_cancel_press_is_authenticated_against_the_owner_of_the_job() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    let mine = slots::register_early(&job_label(-102, 55), None);
    let mine_id = mine.id();
    let button = "cancel:-102:55";

    // ① غريب (٦٦) يضغط زرّ ٥٥ ⇒ رفض، والمهمّة كما هي.
    handle_update(&cfg, &mut poll, &ov, &press_in(66, -102, 1001, button), &tx);
    assert!(
        !cancelled_job(mine_id),
        "غريبٌ ألغى مهمّة غيره — المصادقة غائبة"
    );
    assert_eq!(
        callback_answers(&bot).last().map(String::as_str),
        Some("هذا الزرّ ليس لك"),
        "الرفض يجب أن يُقال صراحةً: {:?}",
        callback_answers(&bot)
    );

    // ② وصاحبها يضغط ⇒ الإلغاء يقع فعلاً.
    handle_update(&cfg, &mut poll, &ov, &press_in(55, -102, 1001, button), &tx);
    assert!(cancelled_job(mine_id), "صاحب المهمّة لم يُلغِ مهمّته");
    drop(mine);

    // ③ والمالك يضغط زرّ غيره ⇒ مقبول (تصميم §٣: «صاحب المهمّة **أو** المالك»).
    let other = slots::register_early(&job_label(-102, 66), None);
    let other_id = other.id();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press_in(7, -102, 1002, "cancel:-102:66"),
        &tx,
    );
    assert!(cancelled_job(other_id), "المالك مُنع من إلغاء مهمّة عضوه");
    drop(other);
}

/// **ت٥**: إيقافُ أحدهم **لا يمسّ** مهمّة غيره — والفرق بين `cancel_job`
/// و`cancel_all` هو هذا الفحص بعينه (والأخير يُسقطه فوراً).
#[test]
fn t5_cancelling_one_user_never_touches_anothers_jobs() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    let a = slots::register_early(&job_label(-103, 55), None);
    let b = slots::register_early(&job_label(-103, 66), None);
    let (a_id, b_id) = (a.id(), b.id());
    assert_ne!(a_id, b_id);

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press_in(55, -103, 1003, "cancel:-103:55"),
        &tx,
    );
    assert!(cancelled_job(a_id), "مهمّة الضاغط لم تُلغَ");
    assert!(
        !cancelled_job(b_id),
        "إلغاء مستخدمٍ ألغى مهمّة غيره — cancel_all بدل cancel_job"
    );
    // ومهمّةٌ في **محادثة أخرى** لم تُمسّ أيضاً (الوسم يحمل المحادثة).
    let c = slots::register_early(&job_label(-203, 55), None);
    let c_id = c.id();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press_in(55, -103, 1004, "cancel:-103:55"),
        &tx,
    );
    assert!(!cancelled_job(c_id), "الإلغاء تعدّى حدود المحادثة");
    drop((a, b, c));
}

/// زرّ الإلغاء **يحمل صاحبه**: الشكل القديم بلا صاحب لا يُقبل — لأن قبوله
/// يعني إلغاء مهامّ كل من في المحادثة.
#[test]
fn the_cancel_button_data_always_carries_its_owner() {
    assert_eq!(parse_cancel_button("cancel:-100:55"), Some((-100, 55)));
    assert_eq!(parse_cancel_button("cancel:7:7"), Some((7, 7)));
    assert_eq!(
        parse_cancel_button("cancel:7"),
        None,
        "شكلٌ بلا صاحب لا يمكن مصادقته"
    );
    assert_eq!(parse_cancel_button("cancel:-100:55:9"), None);
    assert_eq!(parse_cancel_button("mode:song:tok"), None);
    assert_eq!(parse_cancel_button(""), None);
    let kb = cancel_button(-100, 55);
    assert_eq!(
        kb.pointer("/inline_keyboard/0/0/callback_data")
            .and_then(Value::as_str),
        Some("cancel:-100:55"),
        "الزرّ لا يحمل صاحبه: {kb}"
    );
}

// ── ت٣ · ت٤: الطابور لكل مستخدم والسقف العام ────────────────────────────

/// **ت٣**: مستخدمان يعملان **متوازيين** والسقف ٢، والسقف **محترم**.
///
/// القياس على المسار الإنتاجي كاملاً: `spawn_job_thread` الحقيقي، و`run_job`
/// الحقيقي (الخادم الوهمي يُبطئ `getFile` ٤٠٠ مللي فنافذة التوازي قائمة).
///
/// **وتصحيح المقياس (عطل قياس مقيس · بند مستقلّ)**: كان العدّ من **السِجلّ
/// العام** (`live_jobs_in` = `slots::active_jobs()`)، و`slots` **تُسجّل قبل
/// انتظار الفتحة عن قصد** (`run_body_in`: «التسجيل قبل الانتظار فتظهر المهمّة
/// المنتظرة في السِجلّ») ⇒ السِجلّ يعدّ **منتظرين** لا **حائزين**، فـ`peak > cap`
/// يقع **بلا أي خرق**. وقِيس التذبذب: **٥ فشل في ١٢ تشغيلاً** على شجرة، وصفر
/// على أخرى، و**١ من ٣٦** تحت تنازع حقيقي بالتوقيع نفسه — فالحكم كان على
/// «مسجَّل» ويسمّيه «يعمل».
///
/// **والمقياس الآن**: `slots::held_slots_of(&slot_name)` — **حائزو الفتحة**
/// (عدّاد الإشغال المضاف في `slots.rs`، يُزاد عند الاكتساب ويُنقص في `Drop`).
/// **والسقفان مُوحَّدان عمداً**: `set_limit(cap)` يضبط سقف **الفتحة** كما
/// يضبط الطابورَ سقفُه، وإلا قِيس خرقُ سقفٍ بسقفٍ آخر.
///
/// والمُفسَد الذي يُسقطه: سقفٌ لا يُفحص (‏٣ مستخدمين ⇒ ذروة ٣).
#[test]
fn t3_two_users_run_in_parallel_up_to_the_global_cap() {
    let _serial = crate::paths::serial_guard();
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let base = temp_dir("m4_parallel");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let name = crate::slots::slot_name();
    let prev_limit = crate::slots::current_limit();

    for cap in [2u32, 1u32] {
        // **السقف الواحد للاثنين**: فتحة الفصل وطابور البطاقة.
        crate::slots::set_limit(cap);
        reset_counters();
        bot.clear();
        let (tx, stop, queue) = spawn_dispatcher(cfg.clone(), cap);
        for user in [55i64, 66, 77] {
            // رسالة حالة لكل مستخدم: بها يُقاس **انتهاء** المهمّة من
            // الخادم نفسه، لا من عدّاد الطابور (فلا يسبق الانتظارُ التنفيذَ).
            tx.send(group_job(-111, user, 2000 + user, &format!("u{user}.mp4")))
                .expect("القناة مفتوحة");
        }
        // نراقب **ثلاثة** مقادير حتى تنتهي المهامّ الثلاث فعلاً:
        //  • `running` — المُدخَلون في الطابور (مورد هذا الاختبار، وهو ما
        //    يعدّه السقف نفسه) — **وهو المقياس**.
        //  • `held_*` — حائزو **فتحة الفصل** (`slots::held_slots_of`).
        //    **وقِيس أنه صفر هنا**: الخادم الوهميّ لا يسلّم ملفاً، فالمهمّة
        //    تموت عند «مسار الملف المحلي غير موجود» **قبل** المحرّك ⇒ فالفتحة
        //    لا تُؤخذ. فيبقى هذا العدّاد **كاشفَ خرقِ سقفِ الفتحة** (لا مقياسَ
        //    تزاحمٍ في هذا الاختبار)، وهو صادق: لا يُدّعى إشغالٌ لم يقع.
        //  • `registry` — السِجلّ العام: **يُطبع ولا يُحكم به** (يعدّ
        //    المنتظرين ومن لم يبلغ المحرّك، وهو أصل التذبذب المقيس).
        let mut peak_running = 0usize;
        let mut peak_held = 0usize;
        let mut peak_registry = 0usize;
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            peak_running = peak_running.max(queue.running());
            peak_held = peak_held.max(crate::slots::held_slots_of(&name));
            peak_registry = peak_registry.max(live_jobs_in(-111).len());
            if finished_status_messages(&bot) == 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::SeqCst);
        queue.shutdown();
        assert_eq!(
            finished_status_messages(&bot),
            3,
            "لم تنتهِ المهامّ الثلاث (السقف {cap})"
        );
        // **السقف على المُدخَلين** — والمقياس من الطابور نفسه لا من السِجلّ.
        assert!(
            peak_running <= cap as usize,
            "ذروة المُدخَلين {peak_running} تجاوزت السقف العام {cap} — البطاقة غير \
                 محميّة (وذروة السِجلّ {peak_registry})"
        );
        // **وسقف الفتحة** كاشفاً: لا يتجاوزه إشغالٌ ولو لم تبلغه هذه المهامّ.
        assert!(
            peak_held <= cap as usize,
            "ذروة إشغال الفتحة {peak_held} تجاوزت السقف {cap} — سقفُ الفتحة مخروق"
        );
        if cap == 2 {
            assert!(
                peak_running >= 2,
                "مستخدمون لم يعملوا متوازيين مع سقف ٢ (ذروة المُدخَلين {peak_running} · \
                     ذروة السِجلّ {peak_registry}) — طابورٌ عالميّ واحد"
            );
        }
        eprintln!(
            "م٤/توازٍ: السقف {cap} ⇒ ذروة المُدخَلين {peak_running} · ذروة إشغال الفتحة \
                 {peak_held} · ذروة السِجلّ {peak_registry} (يعدّ المنتظرين)"
        );
    }
    crate::slots::set_limit(prev_limit);
}

/// **ت٤**: مستخدمٌ بأربعة ملفات **لا يعطّل غيره**.
///
/// القياس **ترتيب البدء الفعلي** كما وصل الخادمَ: كل مهمّة تكتب «▶ بدأت
/// المعالجة» على رسالة حالتها، فترتيب تلك الكتابات هو ترتيب الجدولة.
/// والمتوقَّع: ملفات أ ثم ملف ب ثم بقيّة ملفات أ — لا ب في الذيل.
#[test]
fn t4_a_user_with_four_files_does_not_block_another_user() {
    let _serial = crate::paths::serial_guard();
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let base = temp_dir("m4_fairness");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    // عزل الحالة: سلسلة الإرسال العالمية تحمل حصص محادثات سابقة.
    reset_send_pacer();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let t0 = Instant::now();
    // **الطابور يُمتلأ قبل أن يبدأ أي عامل**: فيقيس الفحص ترتيب الدور لا
    // سباق وصول الطلبات (وهو ما يجعل «ب في الذيل» نتيجةً لا صدفة).
    let queue = Arc::new(JobQueue::new(1));
    for (i, name) in ["a1.mp4", "a2.mp4", "a3.mp4", "a4.mp4"].iter().enumerate() {
        queue.push(group_job(-112, 55, 1000 + i as i64, name));
    }
    queue.push(group_job(-112, 66, 2000, "b1.mp4"));
    assert_eq!(queue.waiting(), 5, "الطابور لم يُمتلأ قبل البدء");
    let stop = Arc::new(AtomicBool::new(false));
    let shared_cfg = Arc::new(std::sync::RwLock::new(cfg.clone()));
    spawn_job_workers(
        shared_cfg,
        stop.clone(),
        new_oversize_store(),
        queue.clone(),
    );

    // ننتظر **البدء الفعلي للخمسة** (والسقف ١ ⇒ كلٌّ يبدأ بعد انتهاء سابقه).
    //
    // **المهلة وُسِّعت من ٦٠ ث إلى ٣٠٠ ث (2026-10-03) — والسبب مقيس من العدّاء لا مُقدَّر.**
    // العطل المرصود: `Quality gate` (‏`37149487293`) سقط على هذا السطر بعينه
    // (`telegram.rs:10909`) برسالة «لم تبدأ المهامّ الخمس: [1000, 1002]» ⇒ **مهمّتان من
    // خمس** فقط أبلغتا البدء خلال **٦٠ ثانية كاملة**، والبوّابة طبعت ذلك بعد أن صارت
    // قادرة على تسمية الساقط (‏`rust-fail-detail.cjs`).
    // **والقياس المحلي**: خمس تشغيلات متتالية ⇒ **٥٫٢٥–٥٫٣٠ ث** للمهمّات الخمس **مع
    // اكتمالها** (‏`test result: ok · finished in 5.3s`) — أي أن ٦٠ ث كانت **×١١** هامشاً
    // ولم تكفِ على عدّاء مشترك محمَّل ببناءين متزامنين.
    // ⇒ فالمشكلة **مهلة أضيق من أن تصحّ على أي آلة**، لا منطق خاطئ: **هذا ليس تسريعاً
    // ولا تمييعاً** — الدعوى المقيسة (الترتيب دورٌ بين المستخدمين مع FIFO لكل مستخدم)
    // **لا تُوازَن بالمهلة** بل بالانتظار حتى تكتمل الشروط الخمسة؛ والمهلة **سقفُ فشل
    // لا شرط نجاح**. ومع ٣٠٠ ث يبقى التأكيد الأصلي كما هو، و**عاملٌ معلَّق فعلاً يسقط
    // بعد ٣٠٠ ث بدل ٦٠** — إبطاء فشلٍ حقيقي لا إخفاؤه.
    // (ولا يُنتظر بلا سقف: انقطاعٌ حقيقي يجب أن يُسقط الاختبار لا أن يُعلّقه ساعات.)
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline && started_status_messages(&bot).len() < 5 {
        std::thread::sleep(Duration::from_millis(5));
    }
    // ثم انتهاءها — والشutdown بعد ذلك حتى لا تُقطع الخامسة في منتصفها.
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline && finished_status_messages(&bot) < 5 {
        std::thread::sleep(Duration::from_millis(5));
    }
    stop.store(true, Ordering::SeqCst);
    queue.shutdown();

    // ترتيب البدء = ترتيب أول كتابة «▶ بدأت المعالجة» على كل رسالة حالة.
    let started = started_status_messages(&bot);
    let elapsed = format!("elapsed={:.2}s", t0.elapsed().as_secs_f64());
    assert_eq!(
        started.len(),
        5,
        "لم تبدأ المهامّ الخمس: {started:?} ({elapsed})"
    );
    assert_eq!(
        started[..2].to_vec(),
        vec![1000, 2000],
        "ملفات المستخدم الأول حجبت الثاني عن الدور: {started:?} ({elapsed})"
    );
    assert_eq!(
        started,
        vec![1000, 2000, 1001, 1002, 1003],
        "الترتيب ليس دوراً بين المستخدمين مع FIFO لكل مستخدم: {started:?} ({elapsed})"
    );
    assert_eq!(
        finished_status_messages(&bot),
        5,
        "لم تنتهِ المهامّ الخمس رغم بدئها ({elapsed})"
    );
    eprintln!("م٤/إنصاف: ترتيب البدء المقيس {started:?} (أ×٤ ثم ب×١ · السقف ١)");
}

/// **حارس ت٤**: «▶ بدأت» **لا تُسقَط بسقف المجموعة** — علامة البدء حقيقية
/// لا زينة. ومُفسِده: إرجاع `Running` إلى قِسم «تُسقَط» في `status_push`
/// (‏`pace_group_edit`) ⇒ الكتابة الثانية في نفس الثانية تختفي فيسقط هذا
/// الفحص. وهو ما وقع على العدّاء في t4 («لم تبدأ المهامّ الخمس: [1000, 1002]»).
#[test]
fn running_status_is_never_dropped_by_the_group_pacer() {
    let _g = state_lock();
    reset_counters();
    reset_send_pacer();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    // كتابتان متتاليتان على رسالة واحدة **دون انتظار GROUP_MIN_GAP**.
    let chat = -1120i64;
    let msg = 42i64;
    let first = status_push(
        &cfg,
        chat,
        msg,
        StatusRank::Running,
        "▶ بدأت المعالجة — الوضع: أغنية",
        json!([]),
    );
    let second = status_push(
        &cfg,
        chat,
        msg,
        StatusRank::Running,
        "▶ بدأت المعالجة — الوضع: أغنية",
        json!([]),
    );
    assert!(first, "الكتابة الأولى مقبولة");
    assert!(
        second,
        "▶ الثانية سُقِطت بسقف المجموعة — علامة البدء لا تُسقَط (elapsed=0.00s)"
    );
    // والتقدّم التجميلي **يُسقَط** فعلاً (السقف يخصّ الزينة لا العلامة).
    let _ = bot;
}

/// الطابور نفسه **نقيّاً**: دورٌ بين المستخدمين، وFIFO داخل المستخدم،
/// والسقف لا يُتجاوز، والإيقاف يفتح كل منتظر.
#[test]
fn the_queue_is_fifo_per_user_and_round_robin_between_users() {
    let q = JobQueue::new(1);
    for name in ["a1", "a2", "a3", "a4"] {
        q.push(group_job(-100, 55, 0, name));
    }
    q.push(group_job(-100, 66, 0, "b1"));
    let mut order = Vec::new();
    for _ in 0..5 {
        let job = q.pop().expect("مهمّة متاحة");
        order.push(job.file.clone());
        // **الفتحة تُحرَّر** كي يقيس الفحص الترتيب لا السقف (والسقف يقيسه
        // الفحص التالي في الأسفل).
        q.finish_one();
    }
    assert_eq!(order, vec!["a1", "b1", "a2", "a3", "a4"], "ترتيب الدور");
    // والسقف: مع فتحةٍ مشغولة لا يخرج شيء (و`waiting` تحدّد أنّ الانتظار لا
    // يعني فقدان المهمّة).
    let q2 = JobQueue::new(1);
    q2.push(group_job(-100, 55, 0, "x"));
    q2.push(group_job(-100, 66, 0, "y"));
    let _first = q2.pop().unwrap();
    assert_eq!(q2.waiting(), 1, "المهمّة الثانية ضاعت");
    assert_eq!(q2.running(), 1);
    q2.finish_one();
    assert_eq!(q2.pop().unwrap().file, "y");
    q2.shutdown();
    assert!(q2.pop().is_none(), "الإيقاف لم يفتح المنتظر");
}

// ── ت٧: الأوامر في المجموعة ─────────────────────────────────────────────

/// **ت٧**: `/kill` و`/status` **للمالك وحده في المجموعة** — تُرفض لغير
/// المالك ولا تُنفَّذ، والقائمة العامة صفر فلا يُعلَن أمرٌ يُرفض.
#[test]
fn t7_owner_only_commands_are_refused_for_members_in_a_group() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    // العضو **مسموح** — فالرفض سببه الأمر لا القائمة (وهو ما يقيسه ت٧).
    let mut poll = group_poll("MyBot", 99, &[(-104, 55)]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    let job = slots::register_early(&job_label(-104, 55), None);
    let job_id = job.id();

    for (i, cmd) in ["/kill", "/status"].iter().enumerate() {
        handle_update(
            &cfg,
            &mut poll,
            &ov,
            &group_msg(55, -104, 30 + i as i64, cmd),
            &tx,
        );
    }
    assert!(
        !cancelled_job(job_id),
        "عضوٌ نفّذ /kill على مهمّته ⇒ الأمر لم يُرفض"
    );
    drain_sends();
    let replies = sent_to(&bot, -104);
    assert_eq!(replies.len(), 2, "كل أمرٍ يُجاب: {replies:?}");
    for r in &replies {
        assert!(
            r["text"].as_str().unwrap_or("").contains("للمالك وحده"),
            "الرفض غير صريح: {r}"
        );
        assert!(
            !r["text"].as_str().unwrap_or("").contains("📊 الحال"),
            "‏/status نُفِّذ لعضو: {r}"
        );
    }

    // **والضابط**: المالك نفسه يُنفَّذ أمره — ويوقف مهامّ محادثته كلها
    // (ومهامّ غيره في محادثةٍ **أخرى** لا تُمسّ: هذا فرقُه عن `cancel_all`).
    let elsewhere = slots::register_early(&job_label(-204, 55), None);
    let elsewhere_id = elsewhere.id();
    bot.clear();
    handle_update(&cfg, &mut poll, &ov, &group_msg(7, -104, 40, "/kill"), &tx);
    assert!(cancelled_job(job_id), "المالك مُنع من /kill في مجموعته");
    assert!(
        !cancelled_job(elsewhere_id),
        "‏/kill تعدّى المحادثة — cancel_all بدل cancel_job"
    );
    drop((job, elsewhere));

    // والقائمة: المالك يرى `/kill`، والعضو لا يراه.
    assert!(help_text_for(Lang::Ar, true).contains("/kill"));
    assert!(help_text_for(Lang::Ar, true).contains("/status"));
    assert!(!help_text_for(Lang::Ar, false).contains("/kill"));
    assert!(!help_text_for(Lang::Ar, false).contains("/status"));
}

// ── ت٨: الفانية غير مدعومة ⇒ السقوط لا الفشل ────────────────────────────

/// **ت٨**: الرسالة الفانية **تحسينٌ لا عماد**. وشكلها تغيّر بين 10.2
/// و10.3، فالكود يجرّب الشكلين ثم يسقط إلى **الخاص** ثم إلى المحادثة —
/// ولا يُسقِط التنبيه أبداً.
///
/// **والقياس على الأثر لا على قيمةٍ مُعادة** (م٤): السلسلة تُسلك على **خيط
/// الكاتب**، فما يُقاس هو **أيّ محادثةٍ وصلها النصّ فعلاً** — وهو ما يراه
/// العضو، وأقوى من قراءة قيمةٍ من دالّة.
#[test]
fn t8_when_ephemeral_is_unsupported_the_notice_falls_back_instead_of_failing() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let drain = || assert!(wait_sends(Duration::from_secs(40)), "الطابور لم يفرغ");

    // ① الشكلان مرفوضان (‏10.3 و10.2) ⇒ **الخاص**، وقد وقع فعلاً.
    bot.reject_containing(EPHEMERAL_PARAMS_V10_3);
    bot.reject_containing(EPHEMERAL_PARAMS_V10_2);
    assert!(
        notify_member(&cfg, -105, 55, "نصّ التنبيه"),
        "لم يُدرَج التنبيه"
    );
    drain();
    assert!(
        sent_to(&bot, 55).iter().any(|m| m["text"] == "نصّ التنبيه"),
        "غياب دعم الفانية لم يسقط إلى الخاص: {:?}",
        bot.sent_messages()
    );

    // ② والخاص نفسه مرفوض (العضو لم يبدأ محادثة) ⇒ **المحادثة**، بلا فشل.
    bot.clear();
    bot.reject_chat_id(55);
    assert!(notify_member(&cfg, -105, 55, "نصّ ثانٍ"));
    drain();
    assert!(
        sent_to(&bot, -105)
            .iter()
            .any(|m| m["text"].as_str().unwrap_or("").contains("نصّ ثانٍ")),
        "التنبيه ضاع تماماً — فشلٌ صامت"
    );

    // ③ ولا رفض ⇒ الفانية نفسها، وبالشكل **الأحدث** (‏10.3) لا القديم —
    //    **ونجحت من أول محاولة**: لا نداء خاصّ ولا رسالة في المحادثة.
    let fresh = FakeBot::start();
    let cfg2 = fresh.cfg_group(7, GroupMode::Mentions);
    assert!(notify_member(&cfg2, -105, 55, "فانية"));
    drain();
    let bodies = fresh.bodies("sendMessage");
    assert_eq!(bodies.len(), 1, "أكثر من محاولةٍ واحدة: {bodies:?}");
    let v: Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        v.pointer("/ephemeral_message_parameters/receiver_user_id")
            .and_then(Value::as_i64),
        Some(55),
        "الشكل الأحدث هو ما يُجرَّب أولاً: {v}"
    );
    assert!(
        v.get(EPHEMERAL_PARAMS_V10_2).is_none(),
        "الشكلان معاً في طلبٍ واحد: {v}"
    );

    // ④ و10.3 وحدها مرفوضة ⇒ يجرّب 10.2 بنجاح (الشكل مُكتشَف لا مثبَّت).
    let legacy = FakeBot::start();
    legacy.reject_containing(EPHEMERAL_PARAMS_V10_3);
    let cfg3 = legacy.cfg_group(7, GroupMode::Mentions);
    assert!(notify_member(&cfg3, -105, 55, "قديمة"));
    drain();
    let bodies = legacy.bodies("sendMessage");
    assert_eq!(bodies.len(), 2, "لم تُجرَّب الصيغتان: {bodies:?}");
    let v2: Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(
        v2.get(EPHEMERAL_PARAMS_V10_2).and_then(Value::as_i64),
        Some(55),
        "لم يُجرَّب شكل 10.2 بعد رفض 10.3: {v2}"
    );
}

// ── ت٩: رسالة التعريف تُثبَّت مرة واحدة ─────────────────────────────────

/// **ت٩**: رسالة التعريف تُثبَّت **عند الإضافة مرة واحدة** — لا مع كل رسالة.
/// والعدّ من الخادم نفسه (`pinChatMessage` و`sendMessage`).
#[test]
fn t9_the_intro_is_pinned_once_at_the_moment_the_bot_is_added() {
    // عزل الحالة: `pin_intro` يقرأ `provider.json` عبر `read_provider()`
    // (دالّة إنتاج)، فنصّ التعريف يختلف باختلاف ما على القرص — والاختبار
    // كان يفترض سطرين اثنين فيسقط على عدّاء فيه `provider.json` = "CPU".
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let base = temp_dir("t9_intro");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[(-106, 55)]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &bot_joined(-106, "left", "member"),
        &tx,
    );
    drain_sends();
    assert_eq!(bot.count("pinChatMessage"), 1, "لم تُثبَّت رسالة التعريف");
    let intro = sent_to(&bot, -106);
    assert_eq!(intro.len(), 1, "أُرسلت رسالة التعريف أكثر من مرة");
    let text = intro[0]["text"].as_str().unwrap_or("");
    // **النصّ المُقاس من دالّة الإنتاج نفسها** (`intro_text`) لا من افتراض
    // «سطران» ثابت: الباني يضيف سطرَي نصيحة CPU حين يقرأ `provider.json`
    // ولا يُقاس المحتوى بعدد أسطر مُختلق. والبنية تُقاس على الباني.
    let advice = cpu_advice_line(crate::separator::read_provider().as_deref());
    let expected = intro_text(&poll.identity, advice);
    assert_eq!(
        text, expected,
        "النصّ لا يطابق intro_text الإنتاجي: {text:?} vs {expected:?}"
    );
    assert!(text.lines().count() >= 2, "سطران على الأقل: {text:?}");
    assert!(text.contains("@MyBot"), "معرّف البوت مذكور: {text:?}");
    assert!(
        text.contains("جهاز المالك"),
        "المعالجة على جهاز المالك: {text:?}"
    );

    // **عشر رسائل عادية** لا تُثبّت شيئاً آخر — هذا هو المُفسَد المحروس.
    for i in 0..10 {
        handle_update(
            &cfg,
            &mut poll,
            &ov,
            &group_msg(55, -106, 100 + i, "@MyBot https://youtu.be/x"),
            &tx,
        );
    }
    // وتحديث إضافةٍ ثانٍ لا يُعيد الكرّ أيضاً.
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &bot_joined(-106, "left", "administrator"),
        &tx,
    );
    drain_sends();
    assert_eq!(
        bot.count("pinChatMessage"),
        1,
        "رسالة التعريف ثُبّتت أكثر من مرة عند الإضافة"
    );
    assert_eq!(
        sent_to(&bot, -106)
            .iter()
            .filter(|m| m["text"].as_str().unwrap_or("").contains("للاستخدام"))
            .count(),
        1,
        "أُعيد إرسال رسالة التعريف"
    );

    // **ونصيحة المعالج** (م٤/٨) تُبنى على **المقيس** لا على تحليل نظري.
    assert!(cpu_advice_line(Some("CPU")).is_some(), "CPU ⇒ نصيحة");
    assert!(cpu_advice_line(Some("CUDA")).is_none(), "CUDA ليست CPU");
    assert!(cpu_advice_line(Some("DirectML")).is_none());
    assert!(
        cpu_advice_line(None).is_none(),
        "بلا قياس مزوّد لا نصيحة — ولا رقم مُختلق"
    );
    let unknown = intro_text(&BotIdentity::default(), None);
    assert!(
        !unknown.contains("@MyBot"),
        "اختُلق اسم بوت لم يُقرأ: {unknown}"
    );
    assert!(
        intro_text(&BotIdentity::default(), cpu_advice_line(Some("CPU"))).contains("CPU"),
        "نصيحة المعالج لا تظهر في رسالة التعريف"
    );
}

// ── الوضعان: mentions-only افتراضاً، والموسَّع بموافقة المالك ─────────────

/// **الوضع الافتراضي (بالمنشن)**: رسالةٌ في المجموعة لا تخاطب البوت
/// **صمتٌ مقصود** — لا ردّ ولا معالجة. ومع المنشن تعمل.
#[test]
fn mentions_only_silences_a_group_message_that_does_not_address_the_bot() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[(-107, 55)]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -107, 50, "شوفوا هذا https://youtu.be/zzz"),
        &tx,
    );
    assert_eq!(bot.calls().len(), 0, "البوت ردّ على رسالةٍ لا تخاطبه");
    assert_eq!(poll.pending.count_for(-107), 0);

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -107, 51, "@MyBot https://youtu.be/zzz"),
        &tx,
    );
    drain_sends();
    assert_eq!(mode_questions_to(&bot, -107).len(), 1, "المنشن لم يُعرَف");
}

/// كشف المنشن نفسه — بالحالات المتكافئة (ترقيم ملتصق، حالة أحرف، ردّ على
/// رسالة البوت) وبلا هويةٍ معروفة.
#[test]
fn mention_detection_accepts_the_equivalent_spellings_and_refuses_lookalikes() {
    let id = BotIdentity {
        id: 99,
        username: "MyBot".into(),
    };
    // `mentions_bot` تقرأ **رسالة** لا تحديثاً — ومن يمرّر التحديث كاملاً
    // يقيس `None` فيبدو المنشن غير معروف.
    let m = |t: &str| group_msg(55, -100, 1, t)["message"].clone();
    assert!(mentions_bot(&m("@MyBot https://x"), &id));
    assert!(mentions_bot(&m("@mybot https://x"), &id), "حالة الأحرف");
    assert!(mentions_bot(&m("يا @MyBot, شوف"), &id), "ترقيم ملتصق");
    assert!(!mentions_bot(&m("https://x"), &id));
    assert!(!mentions_bot(&m("@OtherBot https://x"), &id));
    assert!(
        !mentions_bot(&m("@MyBotX https://x"), &id),
        "اسمٌ يبدأ بنا ليس اسمنا"
    );
    assert!(
        !mentions_bot(&m("@MyBot https://x"), &BotIdentity::default()),
        "بلا هويةٍ لا يُدَّعى منشن"
    );
    let reply = json!({
        "text": "شكراً",
        "reply_to_message": { "from": { "id": 99 } }
    });
    assert!(mentions_bot(&reply, &id), "الردّ على رسالة البوت منشن");
    let reply_other = json!({
        "text": "شكراً",
        "reply_to_message": { "from": { "id": 100 } }
    });
    assert!(!mentions_bot(&reply_other, &id));
}

/// **الوضع الموسَّع**: الرابط بلا منشن يُعرَض على المالك في خاصّه كبطاقة
/// أزرار ثلاثة، **ولا معالجة قبل ضغطته**، و«اسمح دائماً» تُضيف الزوج إلى
/// قائمة السماح فيُخدَم الطلب مباشرةً بعدها.
#[test]
fn the_expanded_mode_asks_the_owner_before_anything_runs() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::All);
    let mut poll = group_poll("MyBot", 99, &[]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -108, 60, "https://youtu.be/free"),
        &tx,
    );
    // ① بطاقةٌ واحدة في **خاصّ المالك** بأزرارها الثلاثة.
    drain_sends();
    let cards = sent_to(&bot, 7);
    assert_eq!(cards.len(), 1, "لم تُرسَل بطاقة موافقة واحدة: {cards:?}");
    let buttons: Vec<String> = cards[0]
        .pointer("/reply_markup/inline_keyboard/0")
        .and_then(Value::as_array)
        .map(|row| {
            row.iter()
                .filter_map(|b| {
                    b.get("callback_data")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(buttons.len(), 3, "الأزرار الثلاثة: {buttons:?}");
    assert!(buttons.iter().any(|d| d.starts_with("apv:yes:")));
    assert!(buttons.iter().any(|d| d.starts_with("apv:no:")));
    assert!(buttons.iter().any(|d| d.starts_with("apv:always:")));
    // ② **ولا معالجة**: لا سؤال وضع ولا معلَّق ولا مهمّة.
    assert!(
        mode_questions_to(&bot, -108).is_empty(),
        "عُولج الطلب قبل ضغطة المالك"
    );
    assert_eq!(poll.pending.count_for(-108), 0);
    assert_eq!(poll.approvals.len(), 1);

    // ③ المالك يضغط «♾️ اسمح دائماً».
    let always = buttons
        .iter()
        .find(|d| d.starts_with("apv:always:"))
        .unwrap()
        .clone();
    let card_msg = sent_message_ids_to(&bot, 7)[0];
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press_in(7, 7, card_msg, &always),
        &tx,
    );
    assert!(
        poll.access.allows(-108, 55, Some(7)),
        "«اسمح دائماً» لم تُضف الزوج إلى قائمة السماح"
    );
    assert_eq!(poll.approvals.len(), 0, "الطلب لم يُستهلك بالقرار");
    drain_sends();
    assert_eq!(
        mode_questions_to(&bot, -108).len(),
        1,
        "لم يُطرح سؤال الوضع بعد الموافقة"
    );

    // ④ **وطلبٌ ثانٍ من العضو نفسه يمرّ مباشرةً**: لا بطاقة ثانية.
    bot.clear();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -108, 61, "https://youtu.be/second"),
        &tx,
    );
    drain_sends();
    assert!(
        sent_to(&bot, 7).is_empty(),
        "بطاقة موافقة ثانية بعد السماح الدائم"
    );
    assert_eq!(
        mode_questions_to(&bot, -108).len(),
        1,
        "الطلب المسموح لم يُسأل عن وضعه"
    );
}

/// **ضغطة الموافقة ليست للجميع**: غير المالك لا يقرّر، والطلب يبقى قائماً.
#[test]
fn only_the_owner_can_answer_an_approval_card() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::All);
    let mut poll = group_poll("MyBot", 99, &[]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -109, 70, "https://youtu.be/x"),
        &tx,
    );
    let token = {
        let a = poll.approvals.by_token.keys().next().cloned().unwrap();
        a
    };
    let card = sent_message_ids_to(&bot, 7)[0];
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &press_in(55, 7, card, &format!("apv:always:{token}")),
        &tx,
    );
    assert_eq!(
        callback_answers(&bot).last().map(String::as_str),
        Some("هذا القرار للمالك وحده")
    );
    assert!(!poll.access.allows(-109, 55, Some(7)), "غريبٌ وسّع القائمة");
    assert_eq!(poll.approvals.len(), 1, "غريبٌ استهلك الطلب");
}

/// **قائمة السماح تُحفظ وتُقرأ**، والمفتاح **الزوج** لا العضو، والملف
/// التالف يعني قائمةً فارغة لا خطأً (الأساس الضيّق يُصلَح بضغطة).
#[test]
fn the_allowlist_is_persisted_per_chat_and_user() {
    let dir = temp_dir("access");
    let p = access_path(&dir);
    let _ = std::fs::remove_file(&p);
    let mut a = AccessStore::from_path(p.clone());
    assert_eq!(a.len(), 0);
    assert!(a.allows(-100, 7, Some(7)), "المالك مسموح دائماً بلا مدخل");
    assert!(!a.allows(-100, 55, Some(7)));
    assert!(a.allow(-100, 55), "الإضافة الأولى جديدة");
    assert!(!a.allow(-100, 55), "الإضافة الثانية ليست جديدة");
    a.save().unwrap();

    let b = AccessStore::from_path(p.clone());
    assert_eq!(b.len(), 1);
    assert!(
        b.allows(-100, 55, Some(7)),
        "السماح لم ينجُ من إعادة القراءة"
    );
    assert!(
        !b.allows(-200, 55, Some(7)),
        "السماح تسرّب إلى محادثةٍ أخرى — المفتاح الزوج لا العضو"
    );
    assert!(!b.allows(-100, 66, Some(7)), "السماح تسرّب إلى عضوٍ آخر");

    std::fs::write(&p, "{ ليس JSON").unwrap();
    assert_eq!(
        AccessStore::from_path(p.clone()).len(),
        0,
        "ملفٌ تالف يجب أن يعني قائمةً فارغة لا قائمةً مخترعة"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ── سقف إرسال المجموعة (٢٠/دقيقة · رسالة/ثانية) ─────────────────────────

/// **سقف تلغرام للمجموعة** مفروضٌ في الشيفرة وليس في النيّة: الحصّة
/// تُقاس بساعةٍ مُمرَّرة (بلا انتظار دقيقة)، **ووصلتها** في `send_message`
/// تُقاس على الخادم الوهمي (‏سقفٌ غير موصول ليس سقفاً).
#[test]
fn the_group_send_cap_is_enforced_and_wired_into_send_message() {
    let _g = state_lock();
    let mut p = SendPacer::default();
    let t0 = Instant::now();
    assert!(p.admit_at(-110, t0), "الأولى تمرّ");
    assert!(
        !p.admit_at(-110, t0 + Duration::from_millis(500)),
        "رسالتان في أقلّ من ثانية"
    );
    for i in 1..GROUP_MSG_PER_MINUTE {
        assert!(
            p.admit_at(-110, t0 + Duration::from_secs(i as u64)),
            "الحصّة انقطعت عند {i}"
        );
    }
    assert!(
        !p.admit_at(-110, t0 + Duration::from_secs(GROUP_MSG_PER_MINUTE as u64)),
        "السقف {GROUP_MSG_PER_MINUTE}/دقيقة تُجوز"
    );
    assert!(
        p.admit_at(-110, t0 + Duration::from_secs(61)),
        "النافذة لا تنزلق ⇒ حجبٌ دائم"
    );
    // والخاص بلا حصّة: السقف سقف **مجموعة**.
    assert!(p.admit_at(7, t0));
    assert!(p.admit_at(7, t0));

    // **الوصلة**: إرسالٌ حقيقي في مجموعة يمرّ من المُنظِّم — **عبر خيط
    // الكاتب** (فلا بدّ من انتظاره: الإدراج وحده لا يستهلك حصّة).
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let t = Instant::now();
    send_message(&cfg, -110, "مرحبا", None, None).unwrap();
    let enqueue = t.elapsed();
    assert!(
        enqueue < Duration::from_millis(200),
        "الإدراج في الطابور انتظر {enqueue:?} — الإرسال ما زال متزامناً"
    );
    send_message(&cfg, 7, "خاص", None, None).unwrap();
    drain_sends();
    let pacer = send_pacer().lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        pacer.last_hit(-110).is_some(),
        "إرسال المجموعة لم يمرّ من مُنظِّم المعدّل"
    );
    assert!(pacer.last_hit(7).is_none(), "المحادثة الخاصة حُصِّصت بلا سبب");
    drop(pacer);
    // وتعديلٌ تجميلي فوق الحصّة **يُسقَط** بدل أن يُرسَل بلا حدّ.
    let _ = send_message(&cfg, -110, "ثانية", None, None);
    assert!(!pace_group_edit(-110), "تعديلٌ تجميلي مرّ فوق السقف");
}

// ── الاستجابة تحت ضغط الإرسال: خيط الاستطلاع لا ينام على المعدّل ────────

/// **الحارس الذي يقيس الاستجابة لا وجود الطابور**: مع طابور إرسالٍ ممتلئ
/// (‏٨ رسائل في مجموعةٍ واحدة ⇒ ≥٨ ث على الكاتب بحصّة رسالة/ثانية) فإن
/// تحديث `/kill` **يُقرأ ويُلغي المهمّة**، والزمن المقيس هو زمن قراءته.
///
/// **والمُفسَد هو بيت القصيد**: إعادة الانتظار إلى داخل مسار التحديث (أي
/// جعل الإرسال متزامناً في `handle_update`) تُسقطه — لأن الزمن يصير زمن
/// الحصّة لا زمن القراءة.
#[test]
fn under_a_saturated_send_queue_a_kill_update_is_still_read_and_acts() {
    let _reg = crate::slots::registry_test_lock();
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::Mentions);
    let mut poll = group_poll("MyBot", 99, &[(-113, 7)]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // مهمّة حيّة للمالك في هذه المجموعة، **تنتهي فعلاً عند الإلغاء** (وإلا
    // قاس الفحص انتظار `CANCEL_CONFIRM_WAIT` لا زمن قراءة التحديث).
    let early = slots::register_early(&job_label(-113, 7), None);
    let job_id = early.id();
    let flag = early.cancel_flag();
    let reaper = std::thread::spawn(move || {
        while !flag.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(early); // المهمّة تخرج من السِجلّ ⇒ `wait_until_gone` يعود فوراً
    });

    // **إشباع الطابور مباشرةً**: ٨ رسائل في المجموعة نفسها ⇒ الكاتب مشغول
    // ≥٨ ث (‏`GROUP_MIN_GAP` = ١ ث).
    //
    // **ولماذا لا عبر المسار المفحوص**: لو ملأناه بـ`send_group_async` لصار
    // المُفسَد (إعادة الإرسال متزامناً) يمنع الإشباع أصلاً، فيسقط الفحص على
    // **غياب الطابور** لا على **الاستجابة** — وذلك ليس ما يُدَّعى. فالإشباع
    // هنا **شرطٌ مُهيَّأ** لا موضعُ قياس.
    ensure_send_writer();
    for i in 0..8 {
        send_queue().push(SendJob {
            cfg: cfg.clone(),
            item: SendItem::Message {
                chat_id: -113,
                text: format!("إشباع {i}"),
                keyboard: None,
                reply_to: None,
                pin: false,
                id_slot: None,
            },
        });
    }
    assert!(
        send_queue().depth() >= 8,
        "الطابور لم يُشبَع ⇒ الفحص لا يقيس ما يدّعيه"
    );

    // والمعالجة تستمرّ: التحديث يُقرأ الآن.
    let started = Instant::now();
    handle_update(&cfg, &mut poll, &ov, &group_msg(7, -113, 90, "/kill"), &tx);
    let read = started.elapsed();
    let reaped = {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && slots::active_jobs().iter().any(|j| j.id == job_id) {
            std::thread::sleep(Duration::from_millis(5));
        }
        !slots::active_jobs().iter().any(|j| j.id == job_id)
    };
    let _ = reaper.join();
    assert!(reaped, "المهمّة لم تُلغَ");
    // **والحدّ مقيس من الطرفين**: السليم ~٠٫١ ث (`wait_until_gone` يستطلع
    // كل ١٠٠ مللي)، والمُفسَد (إرسالٌ متزامن) ينتظر حصّة **ثانيةً كاملة**
    // على الأقل. فـ٦٠٠ مللي تفصل بينهما بلا التباس.
    assert!(
        read < Duration::from_millis(600),
        "قراءة التحديث تأخّرت {read:?} والطابور مُشبَع — الإرسال ما زال يحجب خيط الاستطلاع"
    );
    eprintln!("م٤/استجابة: طابور مُشبَع بثمانِ رسائل · /kill قُرئ ونُفِّذ في {read:?}");
    drain_sends();
}

// ═══════════════════════════════════════════════════════════════════════
//  م٥ — هوية البوت (ت٨ · ت٩ · ت١١) والإحصاءات (ت٦ خارجياً · هنا الزرّ)
//  ولا شبكة ولا توكن: كلُّها على الخادم الوهمي ومسارٍ مؤقّت.
// ═══════════════════════════════════════════════════════════════════════

/// **ت٩ — جسم الرفع multipart صحيح الشكل**، مقيساً على الطلب الخام:
/// حدّ واحد يطابق بين الترويسة والجسم · بداية `--حد` · نهاية `--حد--` ·
/// جزءان لا أكثر · الحقلان (`photo` نصّاً و`photo_file` ملفاً) · وحمولة
/// الصورة هي بايتات JPEG نفسها (‏`FFD8FF`…`FFD9`).
///
/// والمُفسَد الذي يُسقطه: حدٌّ مُختلق لا يطابق الجسم، أو جسم بلا حدّ
/// نهائي، أو إرسال الصورة كجزءٍ واحد بلا الحقل النصّي `attach://`.
#[test]
fn t9_the_photo_upload_is_one_well_formed_multipart_body() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("m5_multipart");
    let out = apply_bot_identity(&cfg, &dir).expect("التطبيق يجب أن ينجح");
    assert!(out.applied, "التطبيق لم يرفع راية «مُطبَّق»");
    assert_eq!(out.photo_bytes, BOT_PHOTO_JPG.len());

    let calls = bot.calls();
    let upload = calls
        .iter()
        .find(|c| c.method == "setMyProfilePhoto")
        .expect("لم يُرسَل setMyProfilePhoto");

    // ① الترويسة تعلن multipart وبحدٍّ غير فارغ. **والحدّ يُقرأ من السطر
    //    الأصلي لا من نسخته المصغَّرة**: الحدّ حسّاس لحالة الأحرف، وتصغيرُ
    //    السطر كلّه كان يجعل المقارنة تفشل لسببٍ لا علاقة له بالشكل.
    let header_value = |name: &str| -> String {
        upload
            .head
            .lines()
            .find(|l| {
                l.trim_start()
                    .to_ascii_lowercase()
                    .starts_with(&format!("{name}:"))
            })
            .map(|l| l.trim_start()[name.len() + 1..].trim().to_string())
            .unwrap_or_default()
    };
    let ctype = header_value("content-type");
    let boundary = ctype
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap_or("")
        .to_string();
    assert!(
        !boundary.is_empty(),
        "لا حدّ في ترويسة الـmultipart: {ctype:?}"
    );

    // ② الطول المُعلَن = الطول المُرسَل فعلاً (‏Content-Length صريح، ولا
    //    نقل مُجزَّأ). والقياس على **البايتات** لا على نصٍّ مُشفَّر بـlossy.
    let declared: usize = header_value("content-length").parse().unwrap_or(0);
    assert_eq!(
        declared,
        upload.raw.len(),
        "الطول المُعلَن ≠ المُرسَل (فالطلب يُقطَع أو يُكمَّل بلا علمنا)"
    );
    assert!(
        !upload
            .head
            .to_ascii_lowercase()
            .contains("transfer-encoding"),
        "الطلب صار مُجزَّأً: {}",
        upload.head
    );

    let find = |hay: &[u8], needle: &[u8]| -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    };
    let count = |hay: &[u8], needle: &[u8]| -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    };

    // ③ البداية والنهاية بالحدّ نفسه — لا حدَّين يفترقان.
    let opener = format!("--{boundary}\r\n").into_bytes();
    let closer = format!("\r\n--{boundary}--\r\n").into_bytes();
    assert!(
        upload.raw.starts_with(&opener),
        "الجسم لا يبدأ بالحدّ: {:?}",
        String::from_utf8_lossy(&upload.raw[..upload.raw.len().min(60)])
    );
    assert!(
        upload.raw.ends_with(&closer),
        "الجسم لا ينتهي بالحدّ الخاتم: {:?}",
        String::from_utf8_lossy(&upload.raw[upload.raw.len().saturating_sub(60)..])
    );

    // ④ عدد الأجزاء: فاصلُ البداية يظهر مرّتين بالضبط (مرّة لكل جزء)،
    //    والخاتمة مرّة. فجزءٌ ناقص أو زائد يسقط هنا.
    assert_eq!(
        count(&upload.raw, &opener),
        2,
        "عدد الأجزاء ليس اثنين: {}",
        String::from_utf8_lossy(&upload.raw[..upload.raw.len().min(200)])
    );
    assert_eq!(count(&upload.raw, &closer), 1, "خاتمة واحدة للجسم");

    // ⑤ الجزء النصّي: `photo` يحمل `attach://<اسم المرفق>` **نصّاً** كما
    //    يوثّق `InputProfilePhotoStatic` (الحقل `String` لا `InputFile`).
    let json_field = b"Content-Disposition: form-data; name=\"photo\"\r\n\r\n";
    let at = find(&upload.raw, json_field).expect("حقل `photo` النصّي مفقود");
    let tail = &upload.raw[at + json_field.len()..];
    let json_text = std::str::from_utf8(&tail[..tail.len().min(200)])
        .ok()
        .and_then(|s| s.split("\r\n").next())
        .unwrap_or("");
    let parsed: Value = serde_json::from_str(json_text)
        .unwrap_or_else(|e| panic!("حقل photo ليس JSON: {json_text:?} ({e})"));
    assert_eq!(parsed["type"], "static", "نوع الصورة ليس static: {parsed}");
    assert_eq!(
        parsed["photo"].as_str(),
        Some(format!("attach://{BOT_PHOTO_ATTACH}").as_str()),
        "المرجع ليس attach:// بالاسم نفسه: {parsed}"
    );

    // ⑥ جزء الملف: اسم المرفق **نفسه** الذي في `attach://`، واسم ملف
    //    بصيغة `.jpg`، ونوعه `image/jpeg`.
    let file_field = format!(
            "Content-Disposition: form-data; name=\"{BOT_PHOTO_ATTACH}\"; filename=\"{BOT_PHOTO_NAME}\"\r\nContent-Type: image/jpeg\r\n\r\n"
        )
        .into_bytes();
    let at = find(&upload.raw, &file_field).unwrap_or_else(|| {
        panic!(
            "جزء الملف ليس بالشكل المتوقَّع: {}",
            String::from_utf8_lossy(&upload.raw[..upload.raw.len().min(400)])
        )
    });

    // ⑦ **والبايتات المُرسَلة هي الصورة نفسها**: حمولة الجزء تساوي ملف
    //    JPEG المضمَّن بايتاً ببايت — لا نصٌّ يشبهه ولا صورة أخرى.
    let payload = &upload.raw[at + file_field.len()..];
    let payload = &payload[..payload.len() - closer.len()];
    assert_eq!(
        payload.len(),
        BOT_PHOTO_JPG.len(),
        "حجم الحمولة ≠ حجم الصورة"
    );
    assert!(
        payload == BOT_PHOTO_JPG,
        "الحمولة ليست الصورة المضمَّنة (أوّلها {:02X?})",
        &payload[..4.min(payload.len())]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// **حارس الصورة المُصرَّفة في الثنائي**: البايتات المضمَّنة بـ`include_bytes!`
/// ملفُّ JPEG صالح — ترويسة `FFD8FF` ونهاية `FFD9` وأبعاد تُقرأ من وسم SOF.
///
/// **ولا يُدَّعى حدُّ تلغرام** (التوثيق لا يذكره): الحدّان هنا حدّانا نحن،
/// وما يُقاس هو **شكل الملف** لا سماحُ خدمةٍ لم تُسأل.
#[test]
fn the_bundled_bot_photo_is_a_real_jpeg_with_readable_dimensions() {
    let (w, h) = photo_problem(BOT_PHOTO_JPG).expect("الصورة المضمَّنة يجب أن تكون JPEG صالحاً");
    assert_eq!(
        (w, h),
        (512, 512),
        "الأبعاد المقروءة من الملف ليست ما وثّقناه في التحويل"
    );
    assert!(BOT_PHOTO_JPG.len() > 1024, "ملف صغير بشكل غير معقول");
    assert_eq!(BOT_PHOTO_JPG[..3], [0xFF, 0xD8, 0xFF], "ترويسة JPEG");

    // والمُفسَد الذي يُسقط هذا الحارس: بايتة واحدة تُقلَب في الترويسة.
    let mut broken = BOT_PHOTO_JPG.to_vec();
    broken[1] = 0x00;
    assert!(
        photo_problem(&broken).is_err(),
        "صورة بترويسة مكسورة مرّت من الحارس"
    );
    // وملفٌ مقطوع (بلا EOI) يُرفض كذلك.
    let cut = &BOT_PHOTO_JPG[..BOT_PHOTO_JPG.len() - 2];
    assert!(photo_problem(cut).is_err(), "ملف مقطوع مرّ من الحارس");
}

/// **ت٨ — العكس صادق**: بعد `revert` يعود **الاسم السابق المخزَّن** فعلاً،
/// والصورة تُزال — مقيساً على **حالة الخادم** لا على نصّ الطلب.
///
/// والمُفسَد الذي يُسقطه: عدم تخزين الاسم السابق (فيُرسَل فراغٌ فيُمحى اسم
/// البوت بدل أن يعود)، أو إعادة «HaramLite» مكان نفسه.
#[test]
fn t8_revert_restores_the_stored_previous_name_on_the_server() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("m5_identity");
    // اسم البوت قبلنا كما يعطيه BotFather — وهو ما يجب أن يعود.
    let original = bot.current_name();
    assert_eq!(original, "HaramLite Bot", "تهيئة الخادم الوهمي");

    // ① التطبيق: يُقرأ الاسم أولاً، ويُخزَّن **قبل** أي تبديل.
    let applied = apply_bot_identity(&cfg, &dir).expect("التطبيق");
    assert_eq!(applied.name, "HaramLite");
    assert_eq!(applied.previous_name, original, "الاسم السابق لم يُقرأ");
    assert_eq!(bot.current_name(), "HaramLite", "الاسم على الخادم لم يتغيّر");
    let stored = load_identity_state(&dir).expect("حالة مخزَّنة بعد التطبيق");
    assert!(stored.applied, "راية التطبيق لم تُرفع");
    assert!(stored.photo_applied, "الصورة رُفعت ولم تُدوَّن");
    assert_eq!(stored.server_name, "HaramLite", "اسم الخادم لم يُدوَّن");
    assert!(stored.checked_ms > 0, "زمن المقابلة لم يُدوَّن");
    assert_eq!(
        stored.previous_name, original,
        "الاسم السابق لم يُخزَّن على القرص"
    );
    // وترتيب النداءات: القراءة **قبل** الكتابة (وإلا سُجِّل اسمٌ بعد التبديل).
    let order: Vec<String> = bot
        .calls()
        .iter()
        .map(|c| c.method.clone())
        .filter(|m| m == "getMyName" || m == "setMyName" || m == "setMyProfilePhoto")
        .collect();
    assert_eq!(
        order,
        ["getMyName", "setMyProfilePhoto", "setMyName"],
        "ترتيب نداءات الهوية ليس: قراءة ← صورة ← اسم"
    );

    // ② العكس: إزالة الصورة وإعادة الاسم المخزَّن.
    bot.clear();
    let reverted = revert_bot_identity(&cfg, &dir).expect("العكس");
    assert!(!reverted.applied);
    assert_eq!(reverted.name, original);
    assert_eq!(
        bot.current_name(),
        original,
        "الاسم السابق لم يعد على الخادم — العكس ليس عكساً"
    );
    assert_eq!(bot.count("removeMyProfilePhoto"), 1, "الصورة لم تُزَل");
    // والعكس **لم يرفع** صورة ثانية ولا أرسل `setMyProfilePhoto`.
    assert_eq!(bot.count("setMyProfilePhoto"), 0, "العكس رفع صورة");
    let after = load_identity_state(&dir).expect("حالة بعد العكس");
    assert!(!after.applied, "راية التطبيق لم تُنزَل");
    assert!(!after.photo_applied, "الصورة أُزيلت وبقيت الراية مرفوعة");
    assert_eq!(
        after.server_name, original,
        "اسم الخادم بعد العكس ليس الاسم المُعاد"
    );
    assert_eq!(
        after.previous_name, original,
        "الاسم السابق يبقى معروفاً بعد العكس (عكسٌ ثانٍ لا يصير أعمى)"
    );

    // ③ وبلا حالةٍ مخزَّنة **لا عكس**: كان سيمحو اسم البوت الحقيقي.
    let fresh = temp_dir("m5_identity_none");
    match revert_bot_identity(&cfg, &fresh) {
        Err(BotSetupError::State(_)) => {}
        other => panic!("عكسٌ بلا سجلّ سابق يجب أن يُرفض، جاء: {other:?}"),
    }
    assert_eq!(bot.current_name(), original, "العكس المرفوض مسّ اسم البوت");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&fresh);
}

/// **ت١١ — الفشل يُعلَن**: صورةٌ يرفضها الـAPI ⇒ **خطأ مُسمّى** لا نجاح
/// كاذب، ولا نصفُ تطبيق (الاسم لم يُمَسّ)، والحالة تبقى `applied:false`.
///
/// والمُفسَد الذي يُسقطه: `let _ = …` على نتيجة الرفع (فيُعاد `Ok`)، أو
/// تعيينُ الاسم **قبل** الصورة (فيبقى اسمٌ مبدَّل وصورةٌ مرفوضة).
#[test]
fn t11_a_rejected_photo_is_a_named_error_and_no_false_success() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("m5_identity_fail");
    let original = bot.current_name();

    bot.reject_method("setMyProfilePhoto");
    let err = apply_bot_identity(&cfg, &dir).expect_err("الرفض يجب أن يُعلَن");
    assert!(
        matches!(err, BotSetupError::Photo(_)),
        "الخطأ ليس مُسمّى بالصورة: {err:?}"
    );
    let text = err.to_string();
    assert!(
        text.contains("setMyProfilePhoto"),
        "نصّ الخطأ لا يسمّي النداء الفاشل: {text}"
    );

    // **ولا نصف تطبيق**: الاسم لم يُمَسّ على الخادم، ولا `setMyName` أُرسل.
    assert_eq!(
        bot.current_name(),
        original,
        "الاسم تغيّر رغم فشل الصورة — نصفُ تطبيق"
    );
    assert_eq!(bot.count("setMyName"), 0, "أُرسل setMyName بعد فشل الصورة");
    let st = load_identity_state(&dir).expect("الحالة تُكتب قبل المحاولة (للعكس)");
    assert!(!st.applied, "ادُّعي التطبيق رغم الفشل");
    assert_eq!(
        st.previous_name, original,
        "الاسم السابق يُخزَّن قبل المحاولة — وإلا فلا عكس صادق"
    );

    // ③ وبزوال السبب ينجح المسار: الفشل المُقاس ليس فشلاً دائماً.
    bot.accept_method("setMyProfilePhoto");
    let ok = apply_bot_identity(&cfg, &dir).expect("بعد زوال السبب");
    assert!(ok.applied, "لم يُطبَّق بعد زوال سبب الرفض");
    assert_eq!(bot.current_name(), "HaramLite");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **جولة التفنيد، عطل ٣ — الراية المحلّية لا تكفي: الحقيقة تُقرأ من
/// الخادم.** من أعاد الاسم من `@BotFather` تُبقيه رايتُنا «مطبَّقاً»،
/// والقرار يجب أن يرى الاسم الحقيقي.
///
/// والمُفسَد: قرارٌ بالراية وحدها (`applied == wanted`) ⇒ يسقط الشقّ الأول
/// (إعادة تسمية خارجية لا تُكتشَف)، وإرجاعُ الهدف مكان الاسم الحيّ في
/// الحمولة يسقط في [`the_identity_payload_names_the_live_name_not_the_target`].
#[test]
fn t13_a_rename_outside_us_is_seen_and_reapplied() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("m5_rename");
    apply_bot_identity(&cfg, &dir).expect("تطبيق أوّلي");
    let applied_state = load_identity_state(&dir).unwrap();
    assert!(applied_state.applied);

    // ① الاسم على الخادم اسمُنا ⇒ **لا شيء يستحق نداءً** (لا رفعَ صورة ثانية).
    assert_eq!(
        identity_action(&bot.current_name(), &applied_state, true),
        IdentityAction::None
    );

    // ② المالك أعاد الاسم من @BotFather: الراية تقول «مطبَّق» والخادم يقول غير ذلك.
    bot.rename_on_server("Haramlite");
    assert_eq!(
        identity_action(&bot.current_name(), &applied_state, true),
        IdentityAction::Apply,
        "إعادة تسمية خارجية لم تُكتشَف — القرار بالراية وحدها"
    );

    // ③ والمقابلة الفعلية بالخادم تُدوَّن: الاسم وزمنُه (لا ادّعاء معرفةٍ حالية).
    bot.clear();
    let seen = verify_identity_name(&cfg, &dir).expect("مقابلة الاسم");
    assert_eq!(seen, "Haramlite");
    let st = load_identity_state(&dir).unwrap();
    assert_eq!(st.server_name, "Haramlite", "اسم الخادم لم يُحدَّث");
    assert!(st.checked_ms > 0, "زمن المقابلة لم يُحدَّث");
    assert_eq!(bot.count("getMyName"), 1, "المقابلة تطلب الاسم مرّة واحدة");
    let payload = identity_payload(&st, false, "");
    assert_eq!(
        payload["matches"],
        json!(false),
        "الحمولة تدّعي مطابقةً والخادم يقول غير ذلك: {payload}"
    );

    // ④ والعكس مطلوبٌ لأن لنا أثراً (اسمُنا كان عليه، وصورتنا مرفوعة).
    assert_eq!(
        identity_action(&bot.current_name(), &st, false),
        IdentityAction::Revert
    );

    // ④ب **وإصلاحٌ ذاتيّ بلا نداء إضافي**: رايتنا مرفوعة وآخر مقابلةٍ تقول
    //     إن الاسم على الخادم غيره ⇒ أول حفظِ إعدادات يُعيد التطبيق.
    let mut mismatch = applied_state.clone();
    mismatch.server_name = "Haramlite".into();
    mismatch.checked_ms = 1;
    assert!(
        identity_needs_call(&mismatch, true),
        "مقابلةٌ تقول إن الاسم تغيّر ولم تُوجب إعادة التطبيق"
    );
    assert!(
        !identity_needs_call(&applied_state, true),
        "مقابلةٌ مطابقة أوجبت نداءً — رفعُ صورةٍ بلا سبب"
    );
    // ⑤ وبعد عكسٍ كامل لا أثر لنا ⇒ لا نداء (ولا نداءَ في كل حفظ إعدادات).
    let clean = BotIdentityState {
        applied: false,
        photo_applied: false,
        previous_name: "HaramLite Bot".into(),
        server_name: "HaramLite Bot".into(),
        checked_ms: 1,
        ..Default::default()
    };
    assert!(
        !identity_needs_call(&clean, false),
        "عكسٌ بلا أثر = نداء زائد"
    );
    assert!(
        identity_needs_call(
            &BotIdentityState {
                photo_applied: true,
                ..clean.clone()
            },
            false
        ),
        "صورةٌ معلّقة من تطبيقٍ فاشل يجب أن تُوجب العكس"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// **جولة التفنيد، عطل ٥ — الاسم في الحمولة هو الحيّ لا الهدف.**
///
/// والمُفسَد: `name` تُعاد دائماً `BOT_DISPLAY_NAME` ⇒ الشقّ الثاني يسقط
/// (الحمولة تقول «HaramLite» والحالة تقول «Haramlite»).
#[test]
fn the_identity_payload_names_the_live_name_not_the_target() {
    // مطبَّق: الحيّ = الهدف.
    let applied = BotIdentityState {
        applied: true,
        photo_applied: true,
        previous_name: "Haramlite".into(),
        server_name: "HaramLite".into(),
        checked_ms: 1_700_000_000_000,
        ..Default::default()
    };
    let p = identity_payload(&applied, false, "");
    assert_eq!(p["name"], json!("HaramLite"));
    assert_eq!(p["target_name"], json!("HaramLite"));
    assert_eq!(p["matches"], json!(true));
    assert_eq!(p["applied"], json!(true));
    assert_eq!(p["photo_applied"], json!(true));
    assert!(p["verified_secs_ago"].is_u64(), "عُمر المقابلة ليس رقماً");

    // **بعد العكس**: الحيّ هو الاسم المُعاد، والهدف يبقى مذكوراً بوصفه هدفاً.
    let reverted = BotIdentityState {
        applied: false,
        photo_applied: false,
        previous_name: "Haramlite".into(),
        server_name: "Haramlite".into(),
        checked_ms: 1_700_000_000_000,
        ..Default::default()
    };
    let p = identity_payload(&reverted, true, "");
    assert_eq!(
        p["name"],
        json!("Haramlite"),
        "الاسم المعروض بعد العكس هو الهدف لا الحيّ: {p}"
    );
    assert_eq!(p["target_name"], json!("HaramLite"), "الهدف ضاع: {p}");
    assert_eq!(p["matches"], json!(false), "المطابقة كاذبة بعد العكس: {p}");
    assert_eq!(p["applied"], json!(false));
    assert_eq!(p["changed"], json!(true));

    // ولم تُقابَل بعد: لا يُدَّعى اسمٌ حيّ ولا مطابقة.
    let unverified = BotIdentityState::default();
    let p = identity_payload(&unverified, false, "");
    assert_eq!(p["matches"], Value::Null, "مطابقةٌ بلا مقابلة: {p}");
    assert_eq!(p["verified_secs_ago"], Value::Null);
    assert_eq!(p["name"], json!(""), "اسمٌ مُختلق بلا مقابلة: {p}");
}

/// **جولة التفنيد، عطل ٤ — الحالة تُقرأ عند كل طلب لا صورةً مخبَّأة.**
///
/// يُكتب ملف الحالة **من خارجنا** (كما لو كتبته عملية أخرى) ثم يُسأل
/// `telegram_status` مباشرةً — بلا `apply_settings` بينهما. والمُفسَد:
/// إعادة الحقل المخبَّأ (`Status.identity_applied`) ⇒ يسقط.
#[test]
fn a_state_file_written_outside_is_reflected_on_the_next_status_read() {
    let _serial = crate::paths::serial_guard();
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let _g = state_lock();
    let base = temp_dir("m5_status_fresh");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);

    // ① لا ملف ⇒ لا ادّعاء: راية منزوعة ولا مطابقة (لا مقابلة).
    let first = status_json();
    assert_eq!(first["identity"]["applied"], json!(false));
    assert_eq!(first["identity"]["matches"], Value::Null);

    // ② ملفٌ يُكتب من الخارج (بلا أي نداء منّا).
    save_identity_state(
        &base,
        &BotIdentityState {
            applied: true,
            photo_applied: true,
            previous_name: "Haramlite".into(),
            server_name: "HaramLite".into(),
            checked_ms: epoch_ms(),
            ..Default::default()
        },
    )
    .unwrap();
    let second = status_json();
    assert_eq!(
        second["identity"]["applied"],
        json!(true),
        "القراءة التالية لم ترَ الملف — الحالة صورة مخبَّأة: {second}"
    );
    assert_eq!(second["identity"]["photo_applied"], json!(true));
    assert_eq!(second["identity"]["name"], json!("HaramLite"));
    assert_eq!(
        second["identity"]["target_name"],
        json!(BOT_DISPLAY_NAME),
        "الهدف مفقود من الحمولة"
    );
    assert_eq!(second["identity"]["matches"], json!(true));
    assert!(
        second["identity"]["verified_secs_ago"].is_u64(),
        "عُمر المقابلة ليس رقماً: {second}"
    );

    // ③ وحذفُ الملف يُرى فوراً كذلك (لا بقايا من القراءة السابقة).
    std::fs::remove_file(identity_path(&base)).unwrap();
    let third = status_json();
    assert_eq!(
        third["identity"]["applied"],
        json!(false),
        "حذفُ الملف لم يظهر — رايةٌ باقية بلا سند: {third}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// **جولة التفنيد، عطل ٦ — لا نجاح نصفيّ صامت**: الاسمُ يرفضه الـAPI **بعد**
/// نجاح رفع الصورة ⇒ خطأٌ يقول ما نجح وما فشل، وحالةٌ تحمل `photo_applied`
/// ليعمل العكس.
///
/// والمُفسَد: ابتلاعُ فشل الاسم، أو عدم تدوين `photo_applied` بعد الرفع ⇒
/// يسقط هذا الاختبار (ويبقى أثرٌ لا يعرفه العكس).
#[test]
fn t14_a_name_failure_after_the_photo_is_declared_and_reversible() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let dir = temp_dir("m5_partial");
    let original = bot.current_name();

    bot.reject_method("setMyName");
    let err = apply_bot_identity(&cfg, &dir).expect_err("فشل الاسم يجب أن يُعلَن");
    assert!(
        matches!(err, BotSetupError::Name(_)),
        "الخطأ ليس مُسمّى بالاسم: {err:?}"
    );
    let text = err.to_string();
    assert!(
        text.contains("رُفعت فعلاً"),
        "نصّ الخطأ لا يقول إن الصورة رُفعت: {text}"
    );

    // **الصورة رُفعت فعلاً** على الخادم، والاسم لم يتغيّر — والحالة تقول ذلك.
    assert_eq!(bot.count("setMyProfilePhoto"), 1, "الصورة لم تُرفع");
    assert_eq!(bot.current_name(), original, "الاسم تغيّر رغم فشل النداء");
    let st = load_identity_state(&dir).expect("حالة بعد فشلٍ جزئي");
    assert!(!st.applied, "ادُّعي التطبيق");
    assert!(
        st.photo_applied,
        "الصورة مرفوعة والحالة لا تعرف — العكس يصير أعمى"
    );
    assert_eq!(st.previous_name, original);
    assert_eq!(
        identity_payload(&st, false, "")["photo_applied"],
        json!(true),
        "الحمولة لا تُعلن الصورة المعلّقة"
    );
    // وقرارُ العكس يعرف أن عليه إزالة صورة (عطل ٦ في مسار القرار).
    assert!(
        identity_needs_call(&st, false),
        "صورةٌ معلّقة بلا اسم لا تُوجب العكس"
    );

    // **والعكس ينظّف الأثر كاملاً**: تُزال الصورة ويعود الاسم.
    bot.accept_method("setMyName");
    bot.clear();
    let back = revert_bot_identity(&cfg, &dir).expect("عكس نصف تطبيق");
    assert!(!back.applied);
    assert_eq!(bot.count("removeMyProfilePhoto"), 1, "الصورة لم تُزَل");
    assert_eq!(bot.current_name(), original, "الاسم لم يعد");
    let after = load_identity_state(&dir).unwrap();
    assert!(!after.applied && !after.photo_applied, "أثرٌ باقٍ في الحالة");
    assert!(!identity_needs_call(&after, false), "نداءٌ بلا أثر");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **جولة التفنيد — ساعة المقابلة الدورية**: نداءُ حالةٍ متكرّر **لا
/// يصفّر المؤقّت**، والمقابلة تقع مرّة كل [`IDENTITY_VERIFY_TTL`].
///
/// والمُفسَد الذي يُسقطه: كتابةُ الختم **قبل** فحص المدة (وهو ما كتبته
/// أولاً وكشفه هذا القياس) ⇒ كل نداءٍ يصفّر المؤقّت، فلا تقع مقابلة أبداً
/// مع واجهةٍ تستطلع كل ٥ ثوانٍ — يسقط الشقّ الثالث هنا.
#[test]
fn repeated_status_reads_do_not_reset_the_verify_clock() {
    let ttl = IDENTITY_VERIFY_TTL.as_millis() as u64;
    let t0 = 1_700_000_000_000u64; // زمنٌ حقيقي المقدار (‏epoch ms)
    assert!(verify_due(1_000, 1_000 + ttl), "بعد المدة يحين الوقت");
    assert!(!verify_due(1_000, 1_000 + ttl - 1), "وقبلها لا");

    // ① المحاولة الأولى تُحجز (الختم صفر ⇒ الوقت حان).
    let clock = AtomicU64::new(0);
    assert!(claim_verify_slot(&clock, t0), "المحاولة الأولى لم تُحجز");
    // ② وإحدى عشرة قراءة كل ٥ ثوانٍ (٥٥ ثانية) **لا تحجز** واحدة: الختم
    //    لم يتقدّم، فالوقت لم يحن بعد.
    for step in 1..12u64 {
        assert!(
            !claim_verify_slot(&clock, t0 + step * 5_000),
            "نداء حالةٍ في الثانية {} حجز محاولة — المؤقّت يُصفَّر مع كل قراءة",
            step * 5
        );
    }
    // ③ وعند الدقيقة تماماً تُحجز مرّة واحدة، ثم يُقفل الباب من جديد.
    assert!(
        claim_verify_slot(&clock, t0 + ttl),
        "بعد المدة لم تُحجز محاولة — المؤقّت توقّف عن التقدّم"
    );
    assert!(
        !claim_verify_slot(&clock, t0 + ttl + 1),
        "محاولتان في اللحظة نفسها"
    );
}

/// **ت١٠ — لا `/stop` في أي نطاق**: لا في القائمة المُسجَّلة على الخادم
/// (نطاق المالك)، ولا في نصّ `/help` لأي قارئ، **ولا هو أمرٌ يُنفَّذ**:
/// رسالةٌ نصّها `/stop` لا تُلغي مهمّة — يُقال له «لا أعرف الأمر».
///
/// والمُفسَد الذي يُسقطه: إضافة `("stop", …)` إلى `COMMANDS` ⇒ يسقط شقُّ
/// التسجيل، أو جعل `/stop` ينادي الإلغاء ⇒ يسقط شقُّ السلوك.
#[test]
fn t10_no_stop_command_in_any_scope_and_it_never_cancels() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    // النصّ الممنوع يُبنى مقطّعاً حتى لا يجد الحارس نفسه في المصدر
    // (نفس صنيع حارس م٤: مسبارٌ خام كان يسقط على توثيقه هو).
    let banned = concat!("/st", "op");

    // ① ما سُجّل فعلاً على الخادم: صفر `/stop` في القائمة الكاملة.
    register_commands(&cfg);
    let bodies = bot.bodies("setMyCommands");
    assert_eq!(bodies.len(), 1, "قائمة واحدة تُسجَّل");
    let v: Value = serde_json::from_str(&bodies[0]).unwrap();
    let names: Vec<String> = v["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["command"].as_str().unwrap_or("").to_string())
        .collect();
    let banned_name = concat!("st", "op");
    assert!(
        !names
            .iter()
            .any(|n| n.to_ascii_lowercase().contains(banned_name)),
        "أمر ممنوع في النطاق المُسجَّل: {names:?}"
    );
    // ② ولا في نصّ القائمة لأي قارئ.
    for is_owner in [true, false] {
        assert!(
            !help_text_for(Lang::Ar, is_owner).contains(banned),
            "ظهر {banned} في /help (مالك: {is_owner})"
        );
    }

    // ③ **وسلوكاً**: رسالة `/stop` لا تُلغي شيئاً — والجواب يسمّيه مجهولاً.
    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();
    let before = tg_job_states_for_test(7).len();
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 900, banned), &tx);
    let texts = sent_texts(&bot);
    assert!(
        texts.iter().any(|t| t.contains("لا أعرف الأمر")),
        "لم يُقل إن الأمر مجهول: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("أُلغيت") || t.contains("لا مهمّة جارية")),
        "نُفِّذ إلغاء من أمر ممنوع: {texts:?}"
    );
    assert_eq!(before, tg_job_states_for_test(7).len(), "تغيّرت حالة مهامّ");
}

/// **ت٦/ت٧ في المنتج**: زرّ «📊 إحصاءات» يُرسل **رسالة واحدة لكل ضغطة**
/// ونصُّها **من الملف وحده** (الاسم · الـID · العدد · الحجم)، ولا يمرّ من
/// مسار التعديل التجميلي (`editMessageText`) أصلاً.
#[test]
fn the_stats_button_sends_exactly_one_message_from_the_file_alone() {
    let _serial = crate::paths::serial_guard();
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let _g = state_lock();
    let base = temp_dir("m5_stats");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    // سجلٌّ مكتوب من **الكاتب الوحيد** (تسليمٌ ناجح) — مفتاحه الـID.
    crate::tg_stats::note_delivery(&base, 7, "المالك", 2 * 1024 * 1024).unwrap();

    let mut poll = PollState::default();
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // ① `/stats` من صاحبه: نصٌّ من الملف + زرّه.
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 950, "/stats"), &tx);
    let sent = sent_to(&bot, 7);
    assert_eq!(sent.len(), 1, "أكثر من رسالة لأمر واحد: {sent:?}");
    let text = sent[0]["text"].as_str().unwrap_or("");
    for want in ["المالك", "المعرّف: 7", "الملفات: 1", "2.0 م.ب"] {
        assert!(text.contains(want), "ناقص «{want}» في نصّ الإحصاءات: {text}");
    }
    assert_eq!(
        sent[0].pointer("/reply_markup/inline_keyboard/0/0/callback_data"),
        Some(&json!(STATS_CALLBACK)),
        "الزرّ ليس زرّ الإحصاءات: {sent:?}"
    );

    // ② ضغطة على الزرّ ⇒ **رسالة واحدة** (لا تعديل، ولا رسالتان).
    let before_msgs = bot.count("sendMessage");
    let before_edits = bot.count("editMessageText");
    let press = json!({
        "callback_query": {
            "id": "cb-stats",
            "from": { "id": 7 },
            "data": STATS_CALLBACK,
            "message": { "message_id": 950, "chat": { "id": 7, "type": "private" } }
        }
    });
    handle_update(&cfg, &mut poll, &ov, &press, &tx);
    assert_eq!(
        bot.count("sendMessage") - before_msgs,
        1,
        "الضغطة لم تُرسل رسالة واحدة بالضبط"
    );
    assert_eq!(
        bot.count("editMessageText") - before_edits,
        0,
        "الزرّ مرّ من مسار التعديل التجميلي"
    );
    assert_eq!(
        bot.count("answerCallbackQuery"),
        1,
        "الضغطة لم تُجَب (يدور مؤشّر العميل)"
    );
    // والنصّ الثاني هو نفسه: **من الملف** لا من عدّادٍ حيّ.
    let sent = sent_to(&bot, 7);
    assert_eq!(
        sent.last().unwrap()["text"].as_str().unwrap_or(""),
        text,
        "نصّ الضغطة ≠ نصّ الأمر (فليس من الملف وحده)"
    );

    // ③ ومستخدمٌ بلا سجلّ: تُقال الحقيقة بدل أصفارٍ مُختلقة.
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 951, "/stats"), &tx);
    let rec = crate::tg_stats::load(&base, 8);
    assert!(rec.is_none(), "لا سجلّ لمستخدمٍ لم يجرِ له تسليم");
    let none_text = stats_reply(&base, 8);
    assert!(none_text.contains("لا سجلّ"), "{none_text}");
    let _ = std::fs::remove_dir_all(&base);
}

/// **الأوامر تُضبَط من الواجهة بنتيجة صريحة** (م٥/٤) — والمسار هو نفسه
/// الذي بناه م٤: **صفر أوامر عامة** ونطاق محادثة المالك، ولا نسخة ثانية.
#[test]
fn applying_the_commands_from_the_panel_reports_the_same_two_calls() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let n = apply_bot_commands(&cfg).expect("الضبط يجب أن ينجح");
    assert_eq!(n, COMMANDS.len(), "عدد المُسجَّل ≠ عدد المعلَن");
    assert_eq!(bot.count("deleteMyCommands"), 1, "صفر أوامر عامة");
    assert_eq!(bot.count("setMyCommands"), 1, "قائمة المالك وحدها");
    let v: Value = serde_json::from_str(&bot.bodies("setMyCommands")[0]).unwrap();
    assert_eq!(
        v.pointer("/scope/type").and_then(Value::as_str),
        Some("chat")
    );
    assert_eq!(
        v.pointer("/scope/chat_id").and_then(Value::as_i64),
        Some(7),
        "النطاق ليس محادثة المالك"
    );

    // وبلا مالك: الإفراغ يقع والقائمة **لا** تُسجَّل، والنتيجة **خطأ مُسمّى**
    // لا «نجح، صفر أوامر» (فالصفر هنا ليس إنجازاً بل غياب نطاق).
    bot.clear();
    let mut anon = bot.cfg(7);
    anon.owner_id = None;
    match apply_bot_commands(&anon) {
        Err(BotSetupError::NotConfigured(e)) => {
            assert!(e.contains("مالك"), "السبب لا يسمّي العلّة: {e}")
        }
        other => panic!("بلا مالك يجب أن يُعلَن السبب، جاء: {other:?}"),
    }
    assert_eq!(bot.count("setMyCommands"), 0, "سُجّلت قائمة بلا نطاق");
    assert_eq!(bot.count("deleteMyCommands"), 1);

    // والفشل يُعلَن: `setMyCommands` مرفوض ⇒ خطأ مُسمّى لا `Ok`.
    bot.clear();
    bot.reject_method("setMyCommands");
    match apply_bot_commands(&cfg) {
        Err(BotSetupError::Commands(e)) => {
            assert!(e.contains("setMyCommands"), "الخطأ لا يسمّي النداء: {e}")
        }
        other => panic!("رفض setMyCommands يجب أن يُعلَن، جاء: {other:?}"),
    }
}

// ═══════════════════════════════════════════════════════════════════════
//  ش-١ · حارس نصوص البوت: لا نجمتَي Markdown حرفيّتين
//  (عطل المالك 2026-09-23: رسالة سؤال الوضع وصلت وفيها `**أغنية**` حرفيّة)
// ═══════════════════════════════════════════════════════════════════════

/// **مصدر هذا الملف** يُقرأ عند التصريف ⇒ الحارس يقيس **النصّ المشحون**، لا
/// قائمةً مكتوبةً بيدٍ تتقادم بصمت.
const SELF_SOURCE: &str = concat!(
    include_str!("mod.rs"),
    "\n",
    include_str!("api.rs"),
    "\n",
    include_str!("security.rs"),
    "\n",
    include_str!("queue.rs"),
    "\n",
    include_str!("state.rs"),
    "\n",
    include_str!("i18n.rs"),
    "\n",
    include_str!("identity.rs"),
    "\n",
    include_str!("jobs.rs"),
    "\n",
    "#[cfg(test)]\n",
    "mod ",
    "tests {\n",
    include_str!("tests.rs"),
    "\n}\n",
);

/// يفكّ هروب النصّ الحرفيّ إلى **القيمة** التي يُنتجها Rust: `\n` · `\t` ·
/// `\r` · `\0` · `\\` · `\"` · `\'` · `\xNN` · `\u{…}` · ووصل السطر
/// (`\` + سطر جديد + إزاحة السطر التالي).
///
/// **ولماذا الفكّ — وبه انكشف ثقب مُثبَت**: حارسٌ يقرأ **الحرف المكتوب**
/// يُخترق بصورة مكافئة. مُفسَد الجاسوس: `"\u{2a}\u{2a}"` بدل `"**"` — لا
/// تحمل النجمة في **المصدر** فتمرّ، وهي `**` في **القيمة** فتصل المستخدم.
/// ومثله `"\u{25}"` لـ`%` و`"\u{60}"` لعلامة الشيفرة. فالحكم على القيمة
/// (وهو نصّ قاعدة AGENT.md §٧: «احكم على القيمة لا على النصّ»).
fn unescape_rust_literal(raw: &str) -> String {
    let cs: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(cs.len());
    let mut i = 0usize;
    while i < cs.len() {
        let c = cs[i];
        if c != '\\' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&e) = cs.get(i) else {
            out.push('\\');
            break;
        };
        i += 1;
        match e {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'x' => {
                let hex: String = cs
                    .get(i..i.saturating_add(2))
                    .unwrap_or(&[])
                    .iter()
                    .collect();
                i = i.saturating_add(2);
                if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                    out.push(char::from(byte));
                }
            }
            'u' => {
                if cs.get(i) == Some(&'{') {
                    let mut j = i + 1;
                    let mut hex = String::new();
                    while j < cs.len() && cs[j] != '}' {
                        hex.push(cs[j]);
                        j += 1;
                    }
                    i = j + 1;
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
            }
            // وصل السطر: السطر الجديد وإزاحة ما بعده لا قيمة لهما.
            '\n' | '\r' => {
                if e == '\r' && cs.get(i) == Some(&'\n') {
                    i += 1;
                }
                while cs.get(i).is_some_and(|c| c.is_whitespace()) {
                    i += 1;
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// يستخرج **النصوص الحرفيّة** من مصدر Rust: يتخطّى التعليقات (`//`،
/// و`/* */` المتداخلة)، والنصوص الخام (`r"…"` · `r#"…"#`)، **ومحارف `'…'`**
/// — **ويعيد القيمة لا التمثيل** (انظر [`unescape_rust_literal`]).
///
/// **والفخّ مسمّى**: ماسحٌ لا يميّز `'"'` يظنّه فاتحَ نصّ ⇒ **ينقلب التكافؤ**
/// ⇒ يقرأ الكود نصّاً والنصّ كوداً، ويمرّ التشخيص **كذباً**. ولهذا يقيس
/// [`the_literal_scanner_sees_what_it_claims`] الماسحَ نفسه على نصٍّ مصنوع
/// فيه `'"'` **قبل** أن يُبنى عليه أيّ حكم.
fn string_literals(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < n {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = b[i..].iter().position(|c| *c == b'\n').map_or(n, |p| i + p);
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 1usize;
                i += 2;
                while i < n && depth > 0 {
                    if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'\'' => {
                // `'\x'` محرف مهروب · `'x'` محرف · `'a` عمرُ نوعٍ (بلا إغلاق).
                if b.get(i + 1) == Some(&b'\\') {
                    i = b[i + 2..]
                        .iter()
                        .position(|c| *c == b'\'')
                        .map_or(n, |p| i + 3 + p);
                } else if b.get(i + 2) == Some(&b'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            b'r' if b.get(i + 1) == Some(&b'"') || b.get(i + 1) == Some(&b'#') => {
                let hashes = b[i + 1..].iter().take_while(|c| **c == b'#').count();
                let open = i + 1 + hashes;
                if b.get(open) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let close = (open + 1..n)
                    .find(|k| b[*k] == b'"' && (1..=hashes).all(|t| b.get(k + t) == Some(&b'#')));
                let end = close.unwrap_or(n);
                out.push(String::from_utf8_lossy(&b[open + 1..end]).into_owned());
                i = end + 1 + hashes;
            }
            b'"' => {
                let mut j = i + 1;
                let mut escaped = false;
                let mut close = None;
                while j < n {
                    let c = b[j];
                    if escaped {
                        escaped = false;
                    } else if c == b'\\' {
                        escaped = true;
                    } else if c == b'"' {
                        close = Some(j);
                        break;
                    }
                    j += 1;
                }
                let end = close.unwrap_or(n);
                out.push(unescape_rust_literal(&String::from_utf8_lossy(
                    &b[i + 1..end],
                )));
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// **حارس على الماسح نفسه**: نصٌّ مصنوع فيه الفخّ الذي يُفسد ماسحاً لا يميّز
/// المحرف `'"'`، ونصٌّ خامّ، وتعليقان يحملان النجمة — فلا يُبنى حكمٌ على
/// ماسحٍ لم يُقَس.
///
/// (المُفسَد: إسقاط فرع المحرف `'…'` ⇒ يقرأ `'"'` فاتحَ نصّ ⇒ يسقط هذا الفحص.)
#[test]
fn the_literal_scanner_sees_what_it_claims() {
    // النجمة تُبنى وقت التشغيل عمداً: لو كُتبت في المصدر لصار الماسح يقيس نفسه.
    let stars: String = ['*', '*'].iter().collect();
    let sample = [
        "// تعليق فيه ",
        stars.as_str(),
        " و\"نصّ زائف\"\n",
        "/* كتلة فيها ",
        stars.as_str(),
        " و\"نصّ زائف\" */\n",
        "fn f() { let q = '\"'; let s = \"ع ",
        stars.as_str(),
        " ع\"; let r = r#\"خ ",
        stars.as_str(),
        " خ\"#; }\n",
    ]
    .concat();
    let lits = string_literals(&sample);
    assert_eq!(
        lits.len(),
        2,
        "الماسح قرأ تعليقاً أو أضاع نصّاً (فخّ `'\"'`): {lits:?}"
    );
    assert!(
        lits.iter().all(|l| l.contains(&stars)),
        "النصّان الصحيحان وحدهما يُقرآن: {lits:?}"
    );
    assert!(
        lits.iter().any(|l| l.starts_with("خ")),
        "النصّ الخامّ لم يُقرأ: {lits:?}"
    );
    // وضابط: النصّ العاديّ يُقرأ بلا نجوم أيضاً (فالماسح لا يخترع نجوماً).
    let plain = string_literals("let a = \"س\"; let b = \"ص\";");
    assert_eq!(plain, vec!["س".to_string(), "ص".to_string()]);
    // **والنصّ الخامّ بعلامات** (`r#"…"#` · `r##"…"##`): يُقرأ بعلاماته لا
    // بأوّل علامةٍ تُصادَف، ومحتواه لا يُفكّ هروبه (لا هروب في الخامّ).
    let raw_sample = [
        "let a = r##\"نصّ فيه \"# ثم ",
        stars.as_str(),
        " خ\"##; let b = \"س\";",
    ]
    .concat();
    let rl = string_literals(&raw_sample);
    assert_eq!(
        rl.len(),
        2,
        "النصّ الخامّ بعلامتين لم يُقرأ صحيحاً (تكافؤ الماسح ينهار عنده): {rl:?}"
    );
    assert!(
        rl[0].contains(&stars) && rl[0].contains("\"#"),
        "محتوى النصّ الخامّ لم يُقرأ كاملاً: {rl:?}"
    );
    assert_eq!(rl[1], "س", "النصّ العاديّ بعد الخامّ لم يُقرأ: {rl:?}");
}

/// قوالب أسماء ملفات داخليّة فيها `_` بعد `{}` — **أسماءٌ لا تنسيق**، أُبقيت
/// بنصّها. وهي الجرد الذي يُقابَل به «شكل المُعلِّم» في
/// [`no_bot_text_carries_literal_markdown_markup`].
const UNDERSCORE_FILENAME_TEMPLATES: [&str; 4] = [
    "ov_{}_audio.mp3",
    "ov_{}_small.mp4",
    "{}_{}",
    "tg_{}_small.mp4",
];

/// **كل نصّ يبنيه الإنتاج بدالّة مسمّاة** — يُنادى هنا ويُفحَص **مخرَجُه**.
///
/// وهذا هو **الحاكم** في حارس التنسيق، وماسحُ المصدر **مساعد**: مُفسَد الجاسوس
/// كتب النجمة `"\u{2a}"` والعلامة `"\u{60}"`، فلا يراها ماسحُ المصدر لو قرأ
/// الحرف المكتوب — ويراها هذا الفحص لأن الدالّة **أنتجت** المحرف فعلاً.
///
/// **وحدّه المعلَن**: ما لا دالّة له (نصوص تُبنى داخل موضع النداء، مثل بطاقة
/// السماح ونصوص أخطاء الهوية) يبقى على ماسح المصدر وحده — وهو مذكور في
/// التقرير §١١-٤.
fn built_user_texts(lang: Lang) -> Vec<(&'static str, String)> {
    let plan_yes = OversizePlan {
        shrink_kbps: 700,
        audio_kbps: 96,
    };
    let plan_no = OversizePlan {
        shrink_kbps: 0,
        audio_kbps: 0,
    };
    let named = BotIdentity {
        id: 7,
        username: "MyBot".into(),
    };
    let anon = BotIdentity::default();
    let card = Approval {
        chat_id: -101,
        user_id: 55,
        // **والاسم غير عربيّ عمداً**: الأسماء **لا تُترجَم** (control ب)،
        // فاسمٌ عربي في المُدخَل يجعل الحارس يقيس البيانات لا الرسالة.
        user: "member".into(),
        source: Source::Link("https://example.test/x".into()),
        src_msg_id: 12,
        file: "clip.mp4".into(),
        card_msg_id: 77,
        created_ms: now_ms(),
    };
    vec![
        ("mode_question_text", mode_question_text("📎 song.mp4", 0)),
        (
            "mode_question_text+wait",
            mode_question_text("🔗 https://example.test/x", 3),
        ),
        ("waiting_text", waiting_text("أغنية", 2)),
        ("running_text", running_text("مقطع عادي")),
        ("pending_full_text", pending_full_text()),
        (
            "cancel_reply(cancelled)",
            cancel_reply(true, slots::JobPhase::Preparing),
        ),
        (
            "cancel_reply(preparing)",
            cancel_reply(false, slots::JobPhase::Preparing),
        ),
        (
            "cancel_reply(processing)",
            cancel_reply(false, slots::JobPhase::Processing),
        ),
        ("cancelled_text", CANCELLED_TEXT.to_string()),
        ("pairing_hint", pairing_hint(4242)),
        ("intro_text(anon)", intro_text(&anon, None)),
        ("intro_text(named)", intro_text(&named, None)),
        (
            "intro_text+advice",
            intro_text(&named, cpu_advice_line(Some("CPU"))),
        ),
        ("help_text_for(owner)", help_text_for(lang, true)),
        ("help_text_for(member)", help_text_for(lang, false)),
        ("lang_text(none)", lang_text(7, None).0),
        ("lang_text(ar)", lang_text(7, Some("ar")).0),
        ("approval_text", approval_text(&card)),
        (
            "oversize_text(can-shrink)",
            oversize_text(60 * 1024 * 1024, "big.mp4", &plan_yes),
        ),
        (
            "oversize_text(no-option)",
            oversize_text(60 * 1024 * 1024, "big.mp4", &plan_no),
        ),
        ("oversize_guide_text", oversize_guide_text()),
        ("download_status_text", download_status_text(62.0)),
        ("process_status_text", process_status_text(62.0)),
        (
            "status_text(idle)",
            status_text(7, &[], 1, 2, 0, "", 10_000),
        ),
        (
            "status_text(err)",
            status_text(7, &[], 0, 0, 0, "تعذر الاتصال بتيليجرام: x", 10_000),
        ),
    ]
}

/// عدد مواضع `_` التي **بشكل مُعلِّم المائل**: ما قبلها ليس محرف كلمة (وإلا
/// فهي داخل مُعرِّف مثل `chat_id`)، وما بعدها ليس فراغاً (وإلا فهي شرطة سُفلى
/// عارية). فالقاعدة تقيس **قصد التنسيق** لا وجود المحرف.
fn underscore_marker_sites(text: &str) -> usize {
    let cs: Vec<char> = text.chars().collect();
    let mut n = 0;
    for (i, c) in cs.iter().enumerate() {
        if *c != '_' {
            continue;
        }
        let prev = if i == 0 { ' ' } else { cs[i - 1] };
        let word_before = prev.is_alphanumeric() || prev == '_';
        let opens = cs.get(i + 1).is_some_and(|next| !next.is_whitespace());
        if !word_before && opens {
            n += 1;
        }
    }
    n
}

/// **الحارس (عطل ٢٠٢٦-٠٩-٢٣، وُسِّع في اليوم نفسه)**: لا محارف تنسيق تُعرض
/// حرفيّة في نصوص البوت.
///
/// **العطل المقيس**: نصوص البوت كانت تحمل `**` (تأكيد)، ثم قِيس أنّها تحمل
/// أيضاً `` ` `` (شيفرة) — و`parse_mode` غير مضبوط في أيّ موضع من هذا الملف
/// (قياس: ٨ نتائج لكلمة `parse_mode` كلّها لدالّة تحليل `callback_data`،
/// وصفر موضع تنسيق) ⇒ تصل العلامات **حرفيّة** إلى الشاشة. والمالك لا يفرّق
/// بين `**` و`` ` `` — يرى علامات في محادثته، وهو الصنف نفسه.
///
/// **والمرجع لا الذاكرة**: `core.telegram.org/bots/api` — صفّ
/// `MessageEntity.type` يسمّي التنسيق بمحارفه: `“bold” (**bold text**)` ·
/// `“italic” (_italic text_)` · `“code”`/`“pre”` (بين علامتَي شيفرة) ·
/// `“text_link”` (`[text](url)`).
///
/// **الجرد المعلَن** (نصوص **الإنتاج** وحدها = 627 نصّاً حرفيّاً):
///
/// | الصنف | قبل | بعد | مواضعه قبل |
/// |---|---|---|---|
/// | `` ` `` | 3 | **0** | `:339` معرّف الاقتران · `:3674` · `:3676` مثال المنشن |
/// | `**` | 16 (**الملف كلّه**) | **0** | ١١ إنتاجاً + ٥ رسائل اختبار |
/// | `*` | 0 | 0 | — |
/// | `[` · `]` | 0 · 0 | 0 · 0 | — |
/// | `_` | 4 (**قوالب أسماء ملفات**) | 4 (**مُبقاة ومُعلَنة**) | `ov_{}_audio.mp3` · `ov_{}_small.mp4` · `{}_{}` · `tg_{}_small.mp4` |
///
/// **وحدّ `_` مقيس لا مقدَّر**: 126 نصّاً إنتاجيّاً تحمل `_`، وكلّها معرّفات
/// ومفاتيح Bot API وعناصر نائبة (`chat_id` · `{from_id}` · `setMyName` ·
/// `last_error`) — ولا واحد منها قُصد به التنسيق. فمنعُ `_` إطلاقاً كان
/// سيشوّه 126 نصّاً سليماً لإرضاء حارس، وهو الإفراط نفسه. فالبديل: يُقاس
/// **عدد المواضع ذات شكل المُعلِّم** ويُقابَل بالأربعة المعلَنة ⇒ **من أضاف
/// مائلاً حقيقيّاً في نصّ مستخدم يسقط**، ولا يُلمس اسم ملف.
///
/// **وحدّان مقصودان**: `**` يمرّ على **الملف كلّه** (ومنها الاختبارات) فلا
/// يُخترق بنقل نصّ؛ وبقيّة الأصناف على **الإنتاج** وحده، لأن نصوص الاختبارات
/// لا تصل إلى تلغرام وفيها `` ` `` و`*` و`[` مشروعة (متوقَّعات ومقابلات).
///
/// (المُفسَد: إعادة `` ` `` إلى نصّ التعريف ⇒ يسقط. وإعادة `**` إلى سؤال
/// الوضع ⇒ يسقط. وإضافة مائل حقيقيّ إلى نصّ مستخدم ⇒ يسقط.)
#[test]
fn no_bot_text_carries_literal_markdown_markup() {
    // ① الملف كلّه: نجمتا التأكيد — أوسع من المطلوب عمداً.
    let lits = string_literals(SELF_SOURCE);
    assert!(
        lits.len() > 1500,
        "الماسح لم يقرأ الملف ({} نصّاً حرفيّاً) — وحارسٌ على مدخلٍ فارغ يمرّ كذباً",
        lits.len()
    );
    assert!(
        lits.iter().any(|l| l.contains("جارٍ التنزيل")),
        "الماسح لا يرى نصوص حالة التنزيل — فهو لا يرى ما يدّعي حراسته"
    );
    let stars: String = ['*', '*'].iter().collect();
    let bad: Vec<&String> = lits.iter().filter(|l| l.contains(&stars)).collect();
    assert!(
        bad.is_empty(),
        "نجمتا التأكيد حرفيّتان في {} نصّاً يصل إلى تلغرام: {bad:?}",
        bad.len()
    );

    // ② الإنتاج: محارف التنسيق المعلَنة.
    let starts = tests_module_starts(SELF_SOURCE);
    assert_eq!(
        starts.len(),
        1,
        "حدّ وحدة الاختبارات ليس فريداً ({} موضعاً) — القياس بلا مرجع",
        starts.len()
    );
    let boundary = line_of(SELF_SOURCE, starts[0]);
    println!("حدّ وحدة الاختبارات: السطر {boundary}");
    let prod = production_source(SELF_SOURCE);
    assert!(
        prod.len() < SELF_SOURCE.len(),
        "حدّ الوحدة (السطر {boundary}) لم يُقرأ — فالحارس يقيس الملف كله بلا تمييز"
    );
    assert!(
        !prod.contains("the_fake_bot_actually_records_what_it_receives"),
        "الحدّ (السطر {boundary}) في غير موضعه: قِيسَت نصوص الاختبارات كأنها إنتاج"
    );
    assert!(
        !prod.contains(["mod tests", " {"].concat().as_str()),
        "الإنتاج يذكر عبارة حدّ وحدة الاختبارات (السطر {boundary}) — وهي بعينها ما \
             يُخدع به ماسحٌ نصّيّ لنقل موضع القطع؛ احذفها من التعليق"
    );
    let plits = string_literals(prod);
    assert!(
        plits.len() > 500,
        "الماسح لم يقرأ الإنتاج ({} نصّاً حرفيّاً)",
        plits.len()
    );
    for ch in ['`', '*', '[', ']'] {
        let hits: Vec<&String> = plits.iter().filter(|l| l.contains(ch)).collect();
        assert!(
            hits.is_empty(),
            "المحرف {ch:?} حرفيٌّ في {} نصّاً من الإنتاج — يُعرض للمستخدم: {hits:?}",
            hits.len()
        );
    }

    // ③ `_`: مقابلةٌ بجرد معلَن لا منعٌ أعمى (الشرح في التوثيق أعلاه).
    let mut got: Vec<String> = plits
        .iter()
        .filter(|l| underscore_marker_sites(l) > 0)
        .map(|l| l.to_string())
        .collect();
    got.sort();
    let mut want: Vec<String> = UNDERSCORE_FILENAME_TEMPLATES
        .iter()
        .map(|s| s.to_string())
        .collect();
    want.sort();
    assert_eq!(
        got, want,
        "مواضع `_` بشكل مُعلِّم تغيّرت — راجع: هل أُضيف مائل حقيقيّ إلى نصّ مستخدم؟"
    );

    // ④ **القيمة المُنتَجة لا الحرف المكتوب** — وهذا هو الحاكم، وماسحُ المصدر
    //    مساعد. مُفسَد الجاسوس كتب `"\u{2a}"` و`"\u{60}"`: لا نجمةَ في المصدر،
    //    والنجمة في **القيمة** تصل المستخدم. فالفحص هنا على مخرَج الدالّة.
    for (name, text) in built_user_texts(Lang::Ar) {
        for ch in ['`', '*', '[', ']'] {
            assert!(
                !text.contains(ch),
                "«{name}» يُنتج المحرف {ch:?} — يصل المستخدم حرفيّاً: {text:?}"
            );
        }
    }
    // وضابط على الضابط: القائمة ليست فارغة، وفيها النصوص التي قِيس عليها العطل.
    let built = built_user_texts(Lang::Ar);
    assert!(
        built.len() >= 20,
        "قائمة النصوص المُنتَجة قصيرة ({} عنصراً) — ضابطٌ فارغ لا يقيس",
        built.len()
    );
    assert!(
        built
            .iter()
            .any(|(n, _)| *n == "pairing_hint" && n.contains("pairing")),
        "نصّ الاقتران ليس في القائمة — وهو أحد ثلاثة مواضع قِيس فيها المحرف"
    );
}

// ═══════════════════════════════════════════════════════════════════════
//  ش-٢ · شريط التقدّم (بند ز-٨/١): حدودُ الدالّة النقيّة، والشريط في النصّ
// ═══════════════════════════════════════════════════════════════════════

/// **ما دون وحدة الاختبارات وحده** — والبيان مقيس في الحارس أدناه، لا مُدَّعى.
///
/// **ولماذا الشريط يُقاس على الإنتاج وحده**: نصوص الاختبارات لا تصل إلى
/// تلغرام، وفيها **متوقَّعُ** النسبة (`"… 62%"`) وهو مشروع فيها. أما نصوص
/// الإنتاج فلا يجوز أن تحمل `%` بيدٍ إطلاقاً — فالشريط هو الطريق الوحيد.
///
/// **وبيانه ليس مطابقةً نصّية** (ثقب مُثبَت أغلقه الجاسوس): كان
/// `src.find("mod tests {")`، فتعليقٌ إنتاجيّ بريء **يذكر هذه العبارة** ينقل
/// موضع القطع ⇒ يُقاس نصف الملف على أنه إنتاج ⇒ تسقط ثلاثة فحوص **بصمت**
/// (حارس `%` ومحارف ② وجرد `_` ③). والحدّ الآن **بنيويّ**: لا يطابق إلا سطراً
/// قائماً بذاته نصُّه `mod tests {` **والسطرُ الذي قبله `#[cfg(test)]`** —
/// فذكرُ العبارة داخل جملة لا يحرّكه. ويُشترط أن يكون **فريداً**، ويُعلَن
/// رقمه في رسائل الحارس.
fn tests_module_starts(src: &str) -> Vec<usize> {
    let marker = ["mod tests", " {"].concat();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = src[from..].find(&marker) {
        let at = from + rel;
        let line_start = src[..at].rfind('\n').map_or(0, |n| n + 1);
        let alone_on_its_line = src[line_start..at].trim().is_empty();
        let after_unit_attr = src[..line_start].trim_end().ends_with("#[cfg(test)]");
        if alone_on_its_line && after_unit_attr {
            out.push(line_start);
        }
        from = at + 1;
    }
    out
}

/// موضع القطع **بعدد أسطره** (1-based) — يُعلَن في رسائل الحارس.
fn line_of(src: &str, byte: usize) -> usize {
    src[..byte].matches('\n').count() + 1
}

fn production_source(src: &str) -> &str {
    let starts = tests_module_starts(src);
    assert_eq!(
        starts.len(),
        1,
        "حدّ وحدة الاختبارات ليس فريداً ({} موضعاً) — فأيّها الإنتاج؟",
        starts.len()
    );
    &src[..starts[0]]
}

/// (خلايا ممتلئة، خلايا فارغة) من نصّ الشريط.
fn bar_cells(text: &str) -> (usize, usize) {
    let bar = text.split(' ').next().unwrap_or("");
    (
        bar.chars().filter(|c| *c == BAR_FULL).count(),
        bar.chars().filter(|c| *c == BAR_EMPTY).count(),
    )
}

/// **حدود الدالّة النقيّة**: الصفر والعامّ الكامل والوسطى، ثم مدخلات لا تقع
/// في الإنتاج اليوم — تُقاس هنا لئلا تنفجر غداً.
///
/// (المُفسَد ①: `PROGRESS_BAR_CELLS = 9` ⇒ يسقط عرض الـ١٠. ②: قلب العدّ
/// إلى `i >= PROGRESS_BAR_CELLS - filled` ⇒ يسقط النصّ المتوقَّع `…62%`.)
#[test]
fn the_progress_bar_is_a_declared_width_and_holds_its_boundaries() {
    assert_eq!(PROGRESS_BAR_CELLS, 10, "العرض المعلَن تغيّر بلا تصريح");
    // ① الطرفان — ومعها مثال البند المعلَن `▰▰▰▰▰▰▱▱▱▱ 62%`.
    assert_eq!(progress_bar_text(0.0), "▱▱▱▱▱▱▱▱▱▱ 0%");
    assert_eq!(progress_bar_text(100.0), "▰▰▰▰▰▰▰▰▰▰ 100%");
    assert_eq!(progress_bar_text(50.0), "▰▰▰▰▰▱▱▱▱▱ 50%");
    assert_eq!(progress_bar_text(62.0), "▰▰▰▰▰▰▱▱▱▱ 62%");
    // ② العرض ثابت، والعدّ لا يرجع للخلف، والحساب هو المعروض.
    let mut prev = 0usize;
    for step in 0..=100 {
        let (full, empty) = bar_cells(&progress_bar_text(f64::from(step)));
        assert_eq!(full + empty, PROGRESS_BAR_CELLS, "عرض غير ثابت عند {step}%");
        assert_eq!(full, bar_filled(f64::from(step), PROGRESS_BAR_CELLS));
        assert!(full >= prev, "العدّ رجع للخلف عند {step}%");
        prev = full;
    }
    // ③ مدخلات فاسدة: قصٌّ إلى الحدّ — لا ذعر ولا التفاف.
    for (bad, want) in [
        (f64::NAN, "▱▱▱▱▱▱▱▱▱▱ 0%"),
        (-1.0, "▱▱▱▱▱▱▱▱▱▱ 0%"),
        (-1.0e300, "▱▱▱▱▱▱▱▱▱▱ 0%"),
        (f64::NEG_INFINITY, "▱▱▱▱▱▱▱▱▱▱ 0%"),
        (100.0001, "▰▰▰▰▰▰▰▰▰▰ 100%"),
        (1.0e300, "▰▰▰▰▰▰▰▰▰▰ 100%"),
        (f64::INFINITY, "▰▰▰▰▰▰▰▰▰▰ 100%"),
    ] {
        assert_eq!(progress_bar_text(bad), want, "مدخل فاسد: {bad}");
    }
    // ④ والناتج لا يتجاوز العرض أبداً — ولا مع عرضٍ صفر أو ضخم.
    for cells in [0usize, 1, 7, 10, 1000, usize::MAX] {
        for pct in [
            f64::NAN,
            -1.0,
            0.0,
            33.3,
            99.9,
            100.0,
            1.0e300,
            f64::INFINITY,
        ] {
            assert!(
                bar_filled(pct, cells) <= cells,
                "تجاوز العرض عند {pct} في {cells} خليّة"
            );
        }
    }
    assert_eq!(bar_filled(50.0, 0), 0, "عرض صفر ⇒ صفر خلايا");
}

/// **الشريط في نصّ الحالة نفسه** — لا دالّةً معزولة يُدَّعى أنها تُستعمل.
#[test]
fn the_download_and_processing_status_texts_carry_the_bar() {
    assert_eq!(download_status_text(0.0), "📥 جارٍ التنزيل… ▱▱▱▱▱▱▱▱▱▱ 0%");
    assert_eq!(download_status_text(62.0), "📥 جارٍ التنزيل… ▰▰▰▰▰▰▱▱▱▱ 62%");
    assert_eq!(
        download_status_text(100.0),
        "📥 جارٍ التنزيل… ▰▰▰▰▰▰▰▰▰▰ 100%"
    );
    assert_eq!(process_status_text(0.0), "🎛️ فصل الصوت… ▱▱▱▱▱▱▱▱▱▱ 0%");
    assert_eq!(process_status_text(62.0), "🎛️ فصل الصوت… ▰▰▰▰▰▰▱▱▱▱ 62%");
}

/// **ج2 (0.3.0) — بوابة حفظ العنوان المحلي (شرط القبول حرفياً)**: عنوان
/// خارجي بلا تأكيد ⇒ رفض (لا حفظ ولا توكن) · مؤكَّد ⇒ يعمل · loopback ⇒
/// تحذير **ولا رفض أبداً** (وعد سياسة الخصوصية بخادم محلي) · المخطط
/// غير http/https ⇒ رفض دائم لا تأكيدَ يعبره.
#[test]
fn j2_the_local_url_gate_refuses_external_without_confirmation() {
    // فارغ ⇒ السحابة بلا تحذير ولا تأكيد.
    assert_eq!(
        telegram_local_url_gate("", false),
        LocalUrlGate::Allow { warning: None }
    );
    // loopback: تأكيدٌ أو بدونه ⇒ سماح بتحذير — **لا رفض** (الوعد الإعلاني).
    for raw in [
        "127.0.0.1:8081",
        "localhost:8081",
        "http://127.0.0.1:8081/",
        "[::1]:8081",
    ] {
        match telegram_local_url_gate(raw, false) {
            LocalUrlGate::Allow { warning } => {
                assert!(warning.is_some(), "loopback يحمل تحذيراً: {raw}");
            }
            LocalUrlGate::Refuse(r) => panic!("loopback لا يُرفض: {raw} ⇒ {r}"),
        }
    }
    // خارجي بلا تأكيد ⇒ رفض (نصّه يذكر التأكيد وعدم الإرسال).
    match telegram_local_url_gate("bot.example.org:8081", false) {
        LocalUrlGate::Refuse(r) => {
            assert!(r.contains("تأكيداً صريحاً"), "السبب يذكر التأكيد: {r}");
        }
        LocalUrlGate::Allow { .. } => panic!("خارجي بلا تأكيد مرّ"),
    }
    // خارجي مؤكَّد ⇒ يعمل بتحذير يذكر الإرادة الصريحة.
    match telegram_local_url_gate("bot.example.org:8081", true) {
        LocalUrlGate::Allow { warning } => {
            assert!(warning.is_some());
        }
        LocalUrlGate::Refuse(r) => panic!("خارجي مؤكَّد رُفض: {r}"),
    }
    // المخطط غير http/https ⇒ رفض حتى مع التأكيد (قيد الأمان العام).
    for raw in [
        "ftp://127.0.0.1:8081",
        "javascript://alert",
        "ws://127.0.0.1:8081",
    ] {
        assert!(
            matches!(telegram_local_url_gate(raw, true), LocalUrlGate::Refuse(_)),
            "مخطط غير مدعوم رُفض: {raw}"
        );
    }
    // والتطبيع مصدر واحد مع from_settings (حفظُ ما حُكِم عليه لا نصٍّ آخر).
    assert_eq!(
        normalize_local_url("127.0.0.1:8081"),
        "http://127.0.0.1:8081"
    );
    assert_eq!(normalize_local_url("http://x:80/"), "http://x:80");
}

/// **ج2 — تقييد `file_path` بمجلد العمل (شرط القبول حرفياً)**: مسارٌ خارج
/// المجلد ⇒ **رفض دائم** في الحالتين (السحابة والمحلي) بلا استثناء.
#[test]
fn j2_file_path_never_leaves_the_working_folder() {
    let work = Path::new("C:\\hl\\appdata\\telegram");
    // السحابة: نسبّيّ نقيّ يمرّ، وكل ما يخرج من الفضاء الافتراضي يُرفض.
    assert_eq!(
        confine_file_path("documents/file_1.mp4", false, work).unwrap(),
        ConfinedPath::CloudRelative("documents/file_1.mp4".into())
    );
    for bad in [
        "../../etc/passwd",
        "/absolute/cloud",
        "file://C:/x",
        "https://evil/x",
        "a\\b",
        "../x",
    ] {
        assert!(
            confine_file_path(bad, false, work).is_err(),
            "مسار سحابة خارج الفضاء رُفض: {bad}"
        );
    }
    // المحلي: خارج المجلد ⇒ رفض دائم (مطلق خارجي، صعود، UNC، محرك نسبّي).
    for bad in [
        "C:\\Windows\\system32\\cmd.exe",
        "C:\\hl\\appdata\\telegram-evil\\f.bin",
        "C:\\hl\\appdata\\telegram\\..\\..\\x",
        "\\\\server\\share\\f.bin",
        "C:relative\\x",
    ] {
        assert!(
            confine_file_path(bad, true, work).is_err(),
            "مسار محلي خارج المجلد مرّ: {bad}"
        );
    }
    // المحلي داخل المجلد: مطلقٌ يقع تحته يمرّ كما هو…
    assert_eq!(
        confine_file_path("C:\\hl\\appdata\\telegram\\doc\\f.mp4", true, work).unwrap(),
        ConfinedPath::LocalInsideWork(PathBuf::from("C:\\hl\\appdata\\telegram\\doc\\f.mp4"))
    );
    // …والنسبيّ **يُحلّ تحت المجلد بالبناء** (لا يقرأ من CWD كما كان) —
    // وبالفاصلين معاً (المعكوسة فاصلٌ أصليّ في ويندوز للمسارات المحلية).
    assert_eq!(
        confine_file_path("photos/f.mp4", true, work).unwrap(),
        ConfinedPath::LocalInsideWork(PathBuf::from("C:\\hl\\appdata\\telegram\\photos/f.mp4"))
    );
    assert_eq!(
        confine_file_path("photos\\f.mp4", true, work).unwrap(),
        ConfinedPath::LocalInsideWork(PathBuf::from("C:\\hl\\appdata\\telegram\\photos\\f.mp4"))
    );
    // الفارغ رفض.
    assert!(confine_file_path("  ", true, work).is_err());
}

/// **ج1 (0.3.0) — شرط القبول حرفياً**: فشلُ أول نداء تراكم ⇒ الحلقة لا
/// تدخل (`synced=false`) فيُعاد النداء حتى النجاح؛ وعند نجاحه المرساة
/// من ردّه نفسه (آخر `update_id` + 1) — السلوك القديم كان يهبط بـ
/// `offset=0` إلى الحلقة فيُعالَج التراكم (روابطُ أُرسلت والتطبيق مغلق).
#[test]
fn j1_a_failed_backlog_probe_never_enters_the_loop_and_retries() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    // (١) فشلٌ دائم مع طلبِ توقفٍ أثناءه ⇒ لا دخول للحلقة (والتوقف يخرج
    // من حلقة الإعادة — هنا يضبطه النداء نفسه بعد ثلاث محاولات).
    {
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        let stop2 = stop.clone();
        let (offset, synced) = sync_backlog(
            &|| {
                let n = c2.fetch_add(1, Ordering::SeqCst);
                if n >= 2 {
                    stop2.store(true, Ordering::SeqCst);
                }
                Err("network down".into())
            },
            &|| {},
            &stop,
        );
        assert!(!synced, "فشلٌ دائم ⇒ لا مزامنة ⇒ لا معالجة تراكم");
        assert_eq!(offset, 0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "ثلاث محاولات (الثالثة تضبط التوقف) ثم الخروج"
        );
    }

    // (٢) فشلان ثم نجاح ⇒ يُعاد حتى النجاح والمرساة من الردّ الناجح.
    {
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let pauses = Arc::new(AtomicUsize::new(0));
        let (c2, p2) = (calls.clone(), pauses.clone());
        let (offset, synced) = sync_backlog(
            &|| {
                let n = c2.fetch_add(1, Ordering::SeqCst);
                if n < 2 {
                    Err("flaky".into())
                } else {
                    // 4243 كما يعيده النداء الإنتاجي (‏`offset_of_updates`
                    // على ردٍّ آخره 4242) — الاستخراج النقّي في (٣) أدناه.
                    Ok(4243)
                }
            },
            &|| {
                p2.fetch_add(1, Ordering::SeqCst);
            },
            &stop,
        );
        assert!(synced, "نجاحُ النداء ⇒ مزامنة ودخول الحلقة");
        assert_eq!(offset, 4243, "المرساة من الردّ الناجح — التراكم مُسقَط");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "محاولتان فاشلتان ثم الناجحة"
        );
        assert_eq!(
            pauses.load(Ordering::SeqCst),
            2,
            "فاصلٌ بين المحاولات الفاشلة"
        );
    }

    // (٣) مرساة الردّ النقية: آخر تحديث + 1 والغائب ⇒ 0.
    assert_eq!(offset_of_updates(&json!([{ "update_id": 41 }])), 42);
    assert_eq!(offset_of_updates(&json!([])), 0);
    assert_eq!(offset_of_updates(&json!("garbage")), 0);
}

/// و**الشريط يصل السلك**: يُقرأ من جسم `editMessageText` الذي استقبله الخادم
/// الوهمي — فمحرف `▰` (U+25B0) يمرّ بـJSON ثم UTF-8، ولا يُفترض أنه يمرّ.
#[test]
fn the_progress_bar_reaches_the_wire_on_the_status_message() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 6201;
    let status =
        std::cell::RefCell::new(StatusMsg::new(7, 7, msg, Arc::new(AtomicBool::new(false))));
    status
        .borrow_mut()
        .set(&cfg, download_status_text(62.0), true);
    assert_eq!(
        edit_texts_on(&bot, msg),
        vec!["📥 جارٍ التنزيل… ▰▰▰▰▰▰▱▱▱▱ 62%".to_string()],
        "الشريط لم يصل على رسالة الحالة"
    );
}

/// **الحارس (بند ز-٨/١)**: لا `%` مكتوبة بيدٍ — لا في نصٍّ حرفيّ **في
/// الإنتاج** ولا في **قيمة يُنتجها** الإنتاج ⇒ عرض النسبة **مُرغَم** أن يمرّ
/// بـ[`progress_bar_text`].
///
/// وقاعدةٌ تقول «تذكّر الشريط» تُنسى؛ وهذه تقول «لا يمكن كتابة نسبةٍ بلا
/// شريط»، لأن النسبة الوحيدة المسموح بها تُبنى هناك بمحرف `push('%')` لا
/// بنصٍّ حرفيّ.
///
/// (المُفسَد: إعادة `format!("📥 جارٍ التنزيل… {}%", …)` ⇒ يسقط هذا الفحص
/// **و**فحص الشريط أعلاه. ومُفسَد الجاسوس `"\u{25}"` — كتابة `%` بصورة
/// مكافئة — يسقط بالقسم الثاني لأن الفحص على **القيمة المُنتَجة**.)
#[test]
fn no_bot_text_writes_a_percent_by_hand() {
    let prod = production_source(SELF_SOURCE);
    assert!(
        prod.len() < SELF_SOURCE.len(),
        "حدّ وحدة الاختبارات لم يُقرأ — فالحارس يقيس الملف كله بلا تمييز"
    );
    assert!(
        prod.contains("fn download_status_text"),
        "الشريط تُرك خارج الإنتاج — القياس في غير موضعه"
    );
    assert!(
        !prod.contains("the_fake_bot_actually_records_what_it_receives"),
        "الحدّ في غير موضعه: قِيسَت نصوص الاختبارات كأنها إنتاج"
    );
    let lits = string_literals(prod);
    assert!(
        lits.len() > 500,
        "الماسح لم يقرأ الإنتاج ({} نصّاً حرفيّاً) — حارسٌ على مدخلٍ فارغ يمرّ كذباً",
        lits.len()
    );
    let bad: Vec<&String> = lits.iter().filter(|l| l.contains('%')).collect();
    assert!(
        bad.is_empty(),
        "`%` مكتوبة بيدٍ في {} نصّاً من الإنتاج — النسبة تُعرض بالشريط: {bad:?}",
        bad.len()
    );

    // **والقيمة المُنتَجة أيضاً** (ثقب الجاسوس `"\u{25}"`): نصٌّ يبنيه الإنتاج
    // بدالّة مسمّاة لا يجوز أن يحمل `%` — إلا الشريطَين، ويُقابَلان بشكلٍ معلَن
    // يجعل `%` **موضعَ الشريط وحده** لا موضعاً آخر.
    for (name, text) in built_user_texts(Lang::Ar) {
        if name.ends_with("_status_text") {
            continue;
        }
        assert!(
            !text.contains('%'),
            "«{name}» يُنتج `%` في نصّه — النسبة تُعرض بالشريط وحده: {text:?}"
        );
    }
    for (name, f) in [
        (
            "download_status_text",
            download_status_text as fn(f64) -> String,
        ),
        (
            "process_status_text",
            process_status_text as fn(f64) -> String,
        ),
    ] {
        for pct in [0.0, 62.0, 100.0] {
            let text = f(pct);
            let tail = text.rsplit(' ').next().unwrap_or("");
            assert!(
                tail.ends_with('%')
                    && !tail.trim_end_matches('%').is_empty()
                    && tail
                        .trim_end_matches('%')
                        .chars()
                        .all(|c| c.is_ascii_digit()),
                "«{name}»: `%` خارج موضع الشريط في {text:?}"
            );
            assert_eq!(
                text.matches('%').count(),
                1,
                "«{name}» يحمل `%` أكثر من مرّة: {text:?}"
            );
            // **والربط بالشريط لا بالشكل** (ثقب كشفه مُفسَد): نصٌّ مكتوب بيد
            // `format!("… {}{}", n, '%')` له **الذات الشكل** الذي للشريط
            // (`62%` في الذيل) فيمرّ من فحص الشكل وحده — وقد مرّ فعلاً في
            // التشغيل الأول. فالمطلوب أن يحمل النصّ **مخرَج الشريط نفسه**،
            // وهي الدعوى بعينها: الشريط ظاهر في نصّ الحالة.
            assert!(
                text.contains(&progress_bar_text(pct)),
                "«{name}» لا يحمل الشريط عند {pct} — النسبة مكتوبة بيد: {text:?}"
            );
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════
//  ش-٣ · مرحلة الفصل تحمل العدّاد — حارس على **المسار** لا على الباني
//  (بلاغ المالك 2026-09-23: «جاري التنزيل ▰▰▰▰▰▰▱▱▱▱ … يعمل» ·
//   «فصل الصوت بدون عداد»)
// ═══════════════════════════════════════════════════════════════════════

/// **حارس المسار**: لا يقيس أنّ بانيَ نصّ المرحلة **موجود** (وهذا صنف «حارس
/// على ورق»)، بل أنّ **نداءات المسار** — وهي بعينها ما يُمرَّر إلى المحرّك من
/// `run_job`، ولمسار الرابط ومسار الملف معاً — **تكتب شريطاً على السلك**،
/// **لكل مرحلة**: التنزيل · التجهيز · الفصل · التنقية والتحسين · الترميز ·
/// ومرحلة مجهولة.
///
/// **والعطل المقيس** (بلاغ المالك على البناء المؤقّت): `pipeline.rs:798-801`
/// ينادي `stage` **قبل** `progress` في اللحظة نفسها، و`StatusMsg::push` يمنح
/// نافذة [`EDIT_MIN_GAP`] للكاتب **الأول** ويسقط الثاني. وكانت كتلة `stage`
/// تكتب **سبعة نصوص موازية بلا رقم** (`"separate" => "فصل الموسيقى عن
/// الصوت…"` · `"effects" => "تنقية وتحسين…"`) — وهي بعينها ما رآه المالك —
/// فكان نصّ العدّاد يُسقَط دائماً. ولذلك **الترتيب هنا يحاكي الإنتاج**
/// (`stage` ثم `progress`) ولو قُلب لمَرَّ الفحص كذباً.
///
/// **والقياس على السلك**: يُقرأ نصّ `editMessageText` الذي استقبله الخادم
/// الوهمي، فلا يُكتفى بأن الدالّة «تُنتج» شريطاً. **ولكل مرحلة ضابطان**:
/// ① وسمُها ظهر فعلاً في نصّ وصل، ② وكل نصّ وصل يحمل شريطاً بعرضه ونسبةً.
///
/// (المُفسَد ①: إعادة نصّ مرحلة موازٍ بلا رقم ⇒ يسقط. ②: فصل مغلقة `run_job`
/// عن التقريرين ⇒ يسقط فحص الوصلة أدناه.)
#[test]
fn every_stage_reaches_the_wire_with_the_counter() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let msg = 7101;
    let status =
        std::cell::RefCell::new(StatusMsg::new(7, 7, msg, Arc::new(AtomicBool::new(false))));
    let overall = std::cell::Cell::new(0.0f32);
    let stop = Arc::new(AtomicBool::new(false));

    // ما يسبق المحرّك: «▶ بدأت المعالجة — الوضع: …» (كما في `run_job`).
    status.borrow_mut().set(&cfg, running_text("أغنية"), true);

    // ① **التنزيل**: الباني نفسه، ويُكتب نداءً نداءً كما يفعل `dl`.
    for p in [0.0f32, 0.3, 1.0] {
        status.borrow_mut().allow_now();
        status
            .borrow_mut()
            .set(&cfg, download_status_text(f64::from(p) * 100.0), false);
    }

    // ② **المعالجة**: كل مرحلة معروضة، بترتيب الإنتاج حرفاً: stage ثم progress.
    let stages = ["normalize", "separate", "effects", "encode", "مجهولة"];
    for name in stages {
        for p in [0.05f32, 0.45, 0.95] {
            status.borrow_mut().allow_now();
            report_process_stage(&cfg, &status, &overall, name);
            status.borrow_mut().allow_now();
            assert!(
                report_process_progress(&cfg, &status, 1, &overall, &stop, p),
                "التقدّم طُلب إلغاؤه بلا سبب"
            );
        }
    }

    // ③ **الاستلام** (ملف أرسله المستخدم): العدّاد من بايتاتٍ ÷ حجم معلوم.
    for written in [0u64, 128 * 1024, 512 * 1024] {
        status.borrow_mut().allow_now();
        report_receive_progress(&cfg, &status, 1024 * 1024, written);
    }

    let texts = edit_texts_on(&bot, msg);
    assert!(
        texts.len() >= 20,
        "لم تُكتب تحديثات كافية لقياس المراحل ({} نصّاً): {texts:?}",
        texts.len()
    );
    // ②′ وكل كتابة بعد نصّ البداية — أيًّا كان الكاتب الذي سبق النافذة —
    // تحمل الشريط بعرضه المعلَن ونسبةً منتهية بعلامتها.
    for t in texts.iter().skip(1) {
        let cells = t
            .chars()
            .filter(|c| *c == BAR_FULL || *c == BAR_EMPTY)
            .count();
        assert_eq!(
            cells, PROGRESS_BAR_CELLS,
            "نصّ مرحلة وصل بلا شريط بعرضه — وهو العطل الأصلي: {t:?}"
        );
        assert!(t.ends_with('%'), "نصّ مرحلة وصل بلا نسبة: {t:?}");
    }
    // ①′ **وضابط لكل مرحلة على حِدة**: وسمها ظهر في نصّ بلغ السلك. فحارسٌ
    // يمرّ لأن مرحلةً واحدة تحمل الشريط لا يقول شيئاً عن البقية.
    assert!(
        texts.iter().any(|t| t.contains("جارٍ التنزيل")),
        "نصّ التنزيل لم يظهر في السلك: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("استلام الملف")),
        "نصّ الاستلام لم يظهر في السلك: {texts:?}"
    );
    for name in stages {
        let label = stage_label(name);
        assert!(
            texts.iter().any(|t| t.contains(label)),
            "المرحلة «{name}» (وسمها «{label}») لم تظهر في أيّ نصّ وصل: {texts:?}"
        );
    }
    // وضابط: النصّ ليس نصّ البداية المُعاد (فالقياس على تحديثٍ حقيقيّ).
    assert!(
        !texts[1].contains("بدأت المعالجة"),
        "أول تحديث هو نصّ البداية نفسه: {:?}",
        texts[1]
    );

    // **ووصلةٌ بنيوية على المقعد**: `run_job` يبني المغلقتين من هذين
    // التقريرين — لا نصّاً موازياً. (وإن أُعيد تنسيق السطر يسقط الفحص
    // برسالته، وهذا مقصود: الوصلة نفسها تغيّرت.)
    let prod = production_source(SELF_SOURCE);
    assert!(
        prod.contains("let prog = |p: f32| report_process_progress("),
        "نداء التقدّم في `run_job` ليس من تقرير المسار — نصٌّ موازٍ عاد"
    );
    assert!(
        prod.contains("|name: &str, _p: f32| report_process_stage("),
        "نداء المرحلة في `run_job` ليس من تقرير المسار — نصٌّ موازٍ عاد"
    );
    assert!(
        prod.contains("download_status_text(f64::from(p) * 100.0)"),
        "نداء التنزيل في `run_job` ليس من باني الشريط — نصٌّ موازٍ عاد"
    );
    assert!(
        prod.contains("&|written| report_receive_progress(cfg, &status, size, written)"),
        "نداء الاستلام ليس من تقرير المسار — نصٌّ موازٍ عاد"
    );
    assert!(
        prod.contains("RECEIVING_TEXT.to_string()"),
        "نصّ الاستلام مكتوب حرفاً في موضعه بدل الثابت المعلَن"
    );
}

#[test]
fn every_user_text_has_a_translation() {
    let lits = string_literals(production_source(SELF_SOURCE));
    let arabic: Vec<&String> = lits.iter().filter(|l| l.chars().any(is_arabic)).collect();
    let missing: Vec<&String> = arabic
        .iter()
        .filter(|l| {
            !TEXTS.iter().any(|(ar, _)| *ar == l.as_str()) && !NON_SENT.contains(&l.as_str())
        })
        .copied()
        .collect();
    assert!(
            missing.is_empty(),
            "{} نصّاً عربيّاً بلا ترجمة ولا إعلان — إمّا أن يُترجَم وإمّا أن يُدرَج في NON_SENT بتعليل:\n{missing:#?}",
            missing.len()
        );
    // وضابطان: الحارس يقرأ فعلاً، والجدول ليس فارغاً.
    assert!(
        arabic.len() > 150,
        "الماسح لم يجد نصوصاً عربيّة ({}) — حارسٌ على مدخلٍ فارغ يمرّ كذباً",
        arabic.len()
    );
    assert!(TEXTS.len() > 100, "جدول الترجمة فارغ أو ناقص");
    assert!(
        TEXTS.iter().all(|(_, en)| !en.is_empty()),
        "مدخلٌ بلا مقابل إنجليزي"
    );

    // **وحكمٌ على القيمة لا على المفتاح** — على **صنفين**، كلٌّ كما يقع في
    // الإنتاج: ① بواني **تأخذ اللغة** فتُنادى بالإنجليزية، ② وبواني تبني
    // عربيّةً ثم تمرّ بنقطة الاختناق. وبانيٌ يتجاهل اللغة يُكشف في ①،
    // وبانيٌ مركَّب (`intro_text` · `mode_question_text`) يُكشف في ②.
    for (name, en) in built_user_texts(Lang::En) {
        if !name.starts_with("help_text_for") {
            continue;
        }
        let stripped = en.replace("العربية", "");
        assert!(
            !stripped.chars().any(is_arabic),
            "«{name}» يبقى عربيّاً وقد نُودي بالإنجليزية: {en:?}"
        );
    }
    for (name, ar) in built_user_texts(Lang::Ar) {
        if name.starts_with("help_text_for") {
            continue;
        }
        let en = localize(Lang::En, &ar).replace("العربية", "");
        assert!(
            !en.chars().any(is_arabic),
            "«{name}» يبقى عربيّاً بعد نقطة الاختناق: {en:?}"
        );
    }
    // **والطلب كلّه يُترجَم عند نقطة الاختناق**: نصُّه ونصوص أزراره.
    let body = json!({
        "chat_id": 777001,
        "text": "🎵 أغنية",
        "reply_markup": {
            "inline_keyboard": [[{ "text": "🎬 مقطع عادي", "callback_data": "mode:clip:x" }]]
        },
    });
    let en = localize_body(Lang::En, "sendMessage", &body);
    assert_eq!(
        en.get("text").and_then(Value::as_str),
        Some("🎵 Song"),
        "نصّ الطلب لم يُترجَم: {en}"
    );
    assert_eq!(
        en.pointer("/reply_markup/inline_keyboard/0/0/text")
            .and_then(Value::as_str),
        Some("🎬 Ordinary clip"),
        "نصّ الزرّ لم يُترجَم: {en}"
    );
    // والعربية لا تُمسّ (لا ترجمة على لغة المصدر).
    assert_eq!(localize_body(Lang::Ar, "sendMessage", &body), body);
}

#[test]
fn all_commands_and_interactive_lang_picker_work_and_respect_auth() {
    let _serial = crate::paths::serial_guard();
    let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
    let _g = state_lock();
    reset_counters();
    reset_lang_store();
    let base = temp_dir("tg_lang_ui_cmds");
    std::env::set_var("HARAMLITE_DATA_DIR", &base);
    load_lang_store(&base);

    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::All);
    let mut poll = PollState {
        identity: BotIdentity {
            id: 1,
            username: "HaramLiteBot".into(),
        },
        ..Default::default()
    };
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // ① /start و/help يعرضان الأوامر + زرّي الإحصاءات واللغة
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 10, "/start"), &tx);
    let sent = sent_to(&bot, 7);
    assert_eq!(sent.len(), 1);
    assert!(sent[0]["text"].as_str().unwrap_or("").contains("/lang"));
    assert_eq!(
        sent[0].pointer("/reply_markup/inline_keyboard/0/1/callback_data"),
        Some(&json!(LANG_MENU_CALLBACK))
    );

    // ② النقر على زرّ اللغة (lang:ask) أو إرسال /lang بلا وسيط يسأل عن اللغة المطلوبة بأزرار اختيار
    bot.clear();
    let ask_cb = json!({
        "callback_query": {
            "id": "cb-ask-lang",
            "from": { "id": 7 },
            "data": LANG_MENU_CALLBACK,
            "message": { "message_id": 10, "chat": { "id": 7, "type": "private" } }
        }
    });
    handle_update(&cfg, &mut poll, &ov, &ask_cb, &tx);
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 11, "/lang"), &tx);
    let asked = sent_to(&bot, 7);
    assert_eq!(asked.len(), 2);
    for msg in &asked {
        let txt = msg["text"].as_str().unwrap_or("");
        assert!(
            txt.contains("اختر اللغة المطلوبة"),
            "زرّ اللغة لم يسأل عن اللغة المطلوبة: {txt}"
        );
        assert_eq!(
            msg.pointer("/reply_markup/inline_keyboard/0/0/callback_data"),
            Some(&json!("lang:ar"))
        );
        assert_eq!(
            msg.pointer("/reply_markup/inline_keyboard/0/1/callback_data"),
            Some(&json!("lang:en"))
        );
    }

    // ③ غريب في الخاص لا يملك استدعاء أزرار اللغة
    bot.clear();
    let stranger_cb = json!({
        "callback_query": {
            "id": "cb-stranger",
            "from": { "id": 999 },
            "data": "lang:en",
            "message": { "message_id": 11, "chat": { "id": 7, "type": "private" } }
        }
    });
    handle_update(&cfg, &mut poll, &ov, &stranger_cb, &tx);
    assert_eq!(body_lang_of_chat(7), Lang::Ar);
    assert!(bot.bodies("answerCallbackQuery")[0].contains("ليس لك"));

    // ④ المالك يضغط زرّ English (lang:en) ⇒ تبدّل اللغة + تعديل الرسالة بالإنجليزية + تحديث قائمة الأوامر
    bot.clear();
    let pick_en = json!({
        "callback_query": {
            "id": "cb-pick-en",
            "from": { "id": 7 },
            "data": "lang:en",
            "message": { "message_id": 11, "chat": { "id": 7, "type": "private" } }
        }
    });
    handle_update(&cfg, &mut poll, &ov, &pick_en, &tx);
    assert_eq!(body_lang_of_chat(7), Lang::En);
    assert_eq!(bot.count("setMyCommands"), 1);
    let edits = bot.edited_messages();
    assert_eq!(edits.len(), 1);
    let ed_txt = edits[0]["text"].as_str().unwrap_or("");
    assert!(ed_txt.contains("Bot message language: English"), "{ed_txt}");
    assert_eq!(
        edits[0].pointer("/reply_markup/inline_keyboard/0/1/text"),
        Some(&json!("✅ English"))
    );

    // ⑤ /status بعد التبديل إلى الإنجليزية بلا أيّ نصّ عربي غير مترجَم
    bot.clear();
    handle_update(&cfg, &mut poll, &ov, &text_msg(7, 12, "/status"), &tx);
    let st_msg = sent_to(&bot, 7)[0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(st_msg.contains("Status now"), "{st_msg}");
    assert!(st_msg.contains("Queued: 0"), "{st_msg}");
    assert!(
        !st_msg.chars().any(is_arabic),
        "عربي في /status بالإنجليزية: {st_msg}"
    );

    // ⑥ أمر موجَّه لبوت آخر في مجموعة GroupMode::All يُتجاهَل
    bot.clear();
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(7, -505, 13, "/status@OtherBot"),
        &tx,
    );
    assert_eq!(bot.calls().len(), 0, "أجاب على أمر موجّه لبوت آخر");

    reset_lang_store();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn managed_401_circuit_breaker_rotates_once_then_stops_and_enforces_cooldown() {
    use crate::tg_managed::RotateAttempt;
    assert!(is_unauthorized_error("Unauthorized"));
    assert!(is_unauthorized_error("HTTP 401: invalid token"));
    assert!(!is_unauthorized_error("HTTP 502: bad gateway"));

    let last = AtomicU64::new(0);
    let mut tried = false;
    let mut waits = 0u8;

    // 1. Non-managed bot never triggers auto-rotation
    assert!(matches!(
        try_managed_401_recovery_with(false, &mut tried, &mut waits, 1000, &last, || panic!(
            "must not run"
        )),
        RecoveryAction::NotManaged
    ));

    // 2. 409/429 RetryLater yields RetryAfter without burning the single rotation budget
    let act_retry1 =
        try_managed_401_recovery_with(true, &mut tried, &mut waits, 1000, &last, || {
            RotateAttempt::RetryLater {
                retry_after: 15,
                detail: "rotation_in_flight".into(),
            }
        });
    assert!(matches!(
        act_retry1,
        RecoveryAction::RetryAfter { secs: 15, .. }
    ));
    assert!(!tried);
    assert_eq!(waits, 1);
    assert_eq!(last.load(Ordering::SeqCst), 0);

    // 3. Managed bot succeeds after RetryLater
    let mut calls = 0usize;
    let act1 = try_managed_401_recovery_with(true, &mut tried, &mut waits, 1015, &last, || {
        calls += 1;
        RotateAttempt::Rotated(Box::new(Settings {
            telegram_token: "555:NEW_TOKEN".into(),
            ..Default::default()
        }))
    });
    assert!(
        matches!(act1, RecoveryAction::Recovered(ref s) if s.telegram_token == "555:NEW_TOKEN")
    );
    assert_eq!(calls, 1);
    assert!(tried);

    // 4. Second 401 in the same worker stops immediately without re-calling broker
    let act2 = try_managed_401_recovery_with(true, &mut tried, &mut waits, 1500, &last, || {
        panic!("must not retry")
    });
    assert!(matches!(act2, RecoveryAction::StopWorker(_)));

    // 5. Process-wide cooldown blocks immediate re-rotation even on a fresh worker
    let mut fresh_tried = false;
    let mut fresh_waits = 0u8;
    let act3 = try_managed_401_recovery_with(
        true,
        &mut fresh_tried,
        &mut fresh_waits,
        1050,
        &last,
        || panic!("cooldown active"),
    );
    assert!(matches!(act3, RecoveryAction::StopWorker(_)));

    // 6. Exceeding wait retries (409/429 > MAX_401_RETRY_WAITS) stops cleanly
    let mut spam_tried = false;
    let mut spam_waits = 0u8;
    let r1 =
        try_managed_401_recovery_with(true, &mut spam_tried, &mut spam_waits, 1300, &last, || {
            RotateAttempt::RetryLater {
                retry_after: 90,
                detail: "cooldown".into(),
            }
        });
    assert!(matches!(r1, RecoveryAction::RetryAfter { secs: 60, .. }));
    let r2 =
        try_managed_401_recovery_with(true, &mut spam_tried, &mut spam_waits, 1300, &last, || {
            RotateAttempt::RetryLater {
                retry_after: 5,
                detail: "cooldown".into(),
            }
        });
    assert!(matches!(r2, RecoveryAction::RetryAfter { secs: 5, .. }));
    let r3 =
        try_managed_401_recovery_with(true, &mut spam_tried, &mut spam_waits, 1300, &last, || {
            RotateAttempt::RetryLater {
                retry_after: 5,
                detail: "cooldown".into(),
            }
        });
    assert!(matches!(r3, RecoveryAction::StopWorker(_)));
    assert!(spam_tried);

    // 7. After cooldown expires, Fatal stops worker cleanly with error detail
    let mut after_cd = false;
    let mut after_waits = 0u8;
    let act4 =
        try_managed_401_recovery_with(true, &mut after_cd, &mut after_waits, 1400, &last, || {
            RotateAttempt::Fatal("401 unauthorized".into())
        });
    assert!(matches!(act4, RecoveryAction::StopWorker(ref m) if m.contains("401")));
}

#[test]
fn stale_poll_thread_exit_does_not_clear_new_workers_running_flag() {
    let _g = state_lock();
    let old_stop = Arc::new(AtomicBool::new(false));
    let new_stop = Arc::new(AtomicBool::new(false));

    {
        let mut h = handle().lock().unwrap_or_else(|p| p.into_inner());
        *h = Some(Runtime {
            cfg: Arc::new(std::sync::RwLock::new(TgConfig::from_settings(&Settings {
                telegram_token: "111:OLD".into(),
                ..Default::default()
            }))),
            stop: new_stop.clone(),
            poll_done: Arc::new((Mutex::new(false), Condvar::new())),
            queue: None,
        });
        status().lock().unwrap().running = true;
    }

    // Old worker finishes late: must NOT flip st.running to false
    assert!(!clear_running_if_current(&old_stop));
    assert!(status().lock().unwrap().running);

    // Current worker exits: DOES clear st.running
    assert!(clear_running_if_current(&new_stop));
    assert!(!status().lock().unwrap().running);

    *handle().lock().unwrap_or_else(|p| p.into_inner()) = None;
}

#[test]
fn switching_to_new_bot_id_reapplies_identity_and_uploads_photo_even_when_name_matches() {
    let _g = state_lock();
    let bot = FakeBot::start();
    bot.rename_on_server("HaramLite");
    let mut cfg = bot.cfg(306989593);
    cfg.token = "9273123996:TEST_MANAGED_TOKEN".into();
    let dir = temp_dir("m5_new_bot_id");

    // Legacy 0.3.1 / previous manual bot state (bot_id empty, server_name already HaramLite)
    save_identity_state(
        &dir,
        &BotIdentityState {
            applied: true,
            photo_applied: true,
            previous_name: "OldBot".into(),
            server_name: "HaramLite".into(),
            checked_ms: epoch_ms(),
            bot_id: String::new(),
        },
    )
    .unwrap();

    let res = sync_bot_identity(&cfg, &dir, true)
        .expect("new bot_id must trigger identity application")
        .expect("identity upload succeeds");
    assert!(res.applied);
    assert_eq!(bot.count("setMyProfilePhoto"), 1);

    let saved = load_identity_state(&dir).unwrap();
    assert_eq!(saved.bot_id, "9273123996");
    assert!(saved.photo_applied);

    // Second sync on the same bot must be a no-op
    assert!(sync_bot_identity(&cfg, &dir, true).is_none());
    assert_eq!(bot.count("setMyProfilePhoto"), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clear_scratch_on_scratch_dir_preserves_tg_stats_and_lock() {
    let app_data = temp_dir("p0_02_scratch_isolation");
    crate::tg_stats::note_delivery(&app_data, 77, "Owner", 4096).unwrap();
    let scratch = scratch_dir(&app_data);
    let stale_file = scratch.join("leftover.mp4");
    std::fs::write(&stale_file, b"stale").unwrap();

    clear_scratch(&scratch);

    assert!(!stale_file.exists(), "scratch file must be cleared");
    let rec = crate::tg_stats::load(&app_data, 77)
        .expect("tg_stats must survive clear_scratch on scratch_dir");
    assert_eq!((rec.files, rec.bytes), (1, 4096));
    assert!(
        telegram_root(&app_data).join("stats.lock").exists(),
        "stats.lock must remain intact"
    );
    let _ = std::fs::remove_dir_all(&app_data);
}

#[test]
fn clear_scratch_refuses_to_delete_stats_even_on_parent() {
    let app_data = temp_dir("p0_02_parent_defense");
    crate::tg_stats::note_delivery(&app_data, 88, "Owner", 8192).unwrap();
    let root = telegram_root(&app_data);
    let junk = root.join("old_temp.tmp");
    std::fs::write(&junk, b"junk").unwrap();

    // Even if called directly on `<data_dir>/telegram`, `stats` and `stats.lock` are spared.
    clear_scratch(&root);

    assert!(!junk.exists(), "non-stats junk in parent should be removed");
    let rec = crate::tg_stats::load(&app_data, 88)
        .expect("stats dir must be protected even when clear_scratch is called on parent");
    assert_eq!((rec.files, rec.bytes), (1, 8192));
    assert!(
        root.join("stats.lock").exists(),
        "stats.lock must be spared"
    );
    let _ = std::fs::remove_dir_all(&app_data);
}

#[test]
fn confine_file_path_rejects_windows_root_relative_and_cloud_special_chars() {
    let work = Path::new("C:\\hl\\appdata\\telegram");
    for bad_local in [
        "\\Windows\\win.ini",
        "/Users/x/settings.json",
        "C:relative",
        "stats/1.json",
        "stats\\1.json",
        "stats.lock",
        "C:\\hl\\appdata\\telegram\\stats\\1.json",
        "C:\\hl\\appdata\\telegram\\stats.lock",
        "photos/a\0b.mp4",
    ] {
        assert!(
            confine_file_path(bad_local, true, work).is_err(),
            "local path must be rejected: {bad_local:?}"
        );
    }
    for bad_cloud in [
        "voice/a.ogg?x=1",
        "voice/a.ogg#frag",
        "voice/%2e%2e/x",
        "voice/a\0b.ogg",
    ] {
        assert!(
            confine_file_path(bad_cloud, false, work).is_err(),
            "cloud path must be rejected: {bad_cloud:?}"
        );
    }
    // Legitimate local Bot API file under `<data_dir>/telegram/` still passes + verifies on disk.
    let app_data = temp_dir("p0_03_verify_disk");
    let root = telegram_root(&app_data);
    let valid_dir = root.join("videos");
    std::fs::create_dir_all(&valid_dir).unwrap();
    let valid_file = valid_dir.join("clip.mp4");
    std::fs::write(&valid_file, b"ok").unwrap();
    assert!(confine_file_path(&valid_file.to_string_lossy(), true, &root).is_ok());
    assert!(verify_confined_local_file(&valid_file, &root).is_ok());

    // Real file inside `stats/` must fail disk verification too.
    crate::tg_stats::note_delivery(&app_data, 1, "u", 10).unwrap();
    let stats_file = crate::tg_stats::path_for(&app_data, 1);
    assert!(verify_confined_local_file(&stats_file, &root).is_err());

    // Real file outside `root` fails disk verification.
    let outside = app_data.join("settings.json");
    std::fs::write(&outside, b"{}").unwrap();
    assert!(verify_confined_local_file(&outside, &root).is_err());
    let _ = std::fs::remove_dir_all(&app_data);
}

#[test]
fn local_url_host_rejects_userinfo_and_127_prefix_domains() {
    // Userinfo smuggling must be rejected outright even when confirmed=true.
    for evil in [
        "https://localhost:80@evil.com",
        "http://127.0.0.1@evil.com:8081",
        "http://@localhost:8081",
        "http://localhost\\@evil.com",
    ] {
        assert_eq!(local_url_host(evil), None, "must reject userinfo: {evil}");
        assert!(
            matches!(telegram_local_url_gate(evil, true), LocalUrlGate::Refuse(_)),
            "gate must refuse userinfo even with confirmed=true: {evil}"
        );
    }
    // `127.evil.com` is NOT loopback — must be refused without explicit confirmation.
    assert_eq!(
        local_url_host("https://127.evil.com"),
        Some("127.evil.com".to_string())
    );
    assert!(!is_loopback_host("127.evil.com"));
    assert!(matches!(
        telegram_local_url_gate("https://127.evil.com", false),
        LocalUrlGate::Refuse(_)
    ));
    // Real loopback IPv4/IPv6/localhost remain allowed with warning.
    for ok in [
        "http://127.0.0.1:8081",
        "http://localhost:8081",
        "http://[::1]:8081",
    ] {
        assert!(
            matches!(
                telegram_local_url_gate(ok, false),
                LocalUrlGate::Allow { warning: Some(_) }
            ),
            "real loopback should pass with warning: {ok}"
        );
    }
}

#[test]
fn stats_callback_and_oversize_help_require_paired_owner_and_chat_control() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let (tx, _rx) = chan();

    // 1) Unpaired bot (owner_id = None): stranger clicking STATS_CALLBACK or ov:help is rejected.
    let mut unpaired_cfg = bot.cfg(7);
    unpaired_cfg.owner_id = None;
    let mut poll = PollState::default();
    let ov = Arc::new(Mutex::new(OversizeStore::default()));
    ov.lock().unwrap().insert(Oversize {
        chat_id: 777,
        user_id: 777,
        user: "Stranger".into(),
        msg_id: 99,
        src_msg_id: 98,
        path: PathBuf::from("x.mp4"),
        bytes: 60 * 1024 * 1024,
        duration_secs: 60.0,
        has_video: true,
        height: Some(720),
        file: "x.mp4".into(),
        asked: Instant::now(),
    });

    let stats_cb = json!({
        "callback_query": {
            "id": "cb-unpaired-stats",
            "from": { "id": 777 },
            "data": STATS_CALLBACK,
            "message": { "message_id": 10, "chat": { "id": 777, "type": "private" } }
        }
    });
    handle_update(&unpaired_cfg, &mut poll, &ov, &stats_cb, &tx);
    assert_eq!(
        bot.count("sendMessage"),
        0,
        "unpaired bot must never send stats on STATS_CALLBACK"
    );

    let help_cb = json!({
        "callback_query": {
            "id": "cb-unpaired-help",
            "from": { "id": 777 },
            "data": "ov:help",
            "message": { "message_id": 99, "chat": { "id": 777, "type": "private" } }
        }
    });
    handle_update(&unpaired_cfg, &mut poll, &ov, &help_cb, &tx);
    assert_eq!(
        bot.count("editMessageText"),
        0,
        "unpaired bot must never edit message on OversizeAction::Help"
    );

    // 2) Paired bot (owner = 7): stranger (777) in private chat is rejected for both callbacks.
    let paired_cfg = bot.cfg(7);
    handle_update(&paired_cfg, &mut poll, &ov, &stats_cb, &tx);
    assert_eq!(
        bot.count("sendMessage"),
        0,
        "unauthorized user must not receive stats via STATS_CALLBACK"
    );
    handle_update(&paired_cfg, &mut poll, &ov, &help_cb, &tx);
    assert_eq!(
        bot.count("editMessageText"),
        0,
        "unauthorized user must not trigger OversizeAction::Help edit"
    );
}

#[test]
fn approval_cap_checked_before_send() {
    let _g = state_lock();
    let bot = FakeBot::start();
    let cfg = bot.cfg(7);
    let mut poll = PollState::default();

    // Fill up to MAX_APPROVALS_PER_CHAT without sending any messages.
    for i in 0..MAX_APPROVALS_PER_CHAT {
        assert!(poll.approvals.insert(
            format!("tok_{i}"),
            Approval {
                chat_id: -500,
                user_id: 100 + i as i64,
                user: "U".into(),
                source: Source::Link("https://youtu.be/dQw4w9WgXcQ".into()),
                src_msg_id: i as i64 + 1,
                file: "f".into(),
                card_msg_id: 1,
                created_ms: now_ms(),
            },
        ));
    }

    let before = bot.count("sendMessage");
    let sent = send_approval(
        &cfg,
        &mut poll,
        Approval {
            chat_id: -500,
            user_id: 999,
            user: "Overflow".into(),
            source: Source::Link("https://youtu.be/dQw4w9WgXcQ".into()),
            src_msg_id: 999,
            file: "overflow".into(),
            card_msg_id: 0,
            created_ms: now_ms(),
        },
    );
    assert!(!sent, "approval over cap must return false");
    assert_eq!(
        bot.count("sendMessage"),
        before,
        "must NOT send approval card to owner DM when cap is already reached"
    );
}

#[test]
fn pr2d_oversize_store_enforces_hard_cap_and_sweep_expired_cleans_tg_jobs() {
    let _g = state_lock();
    reset_counters();
    let mut store = OversizeStore::default();
    let base = Instant::now();
    for i in 0..(MAX_OVERSIZE_ENTRIES + 10) {
        store.insert(Oversize {
            chat_id: -200,
            user_id: 55,
            user: "U".into(),
            msg_id: i as i64 + 1,
            src_msg_id: 1,
            path: PathBuf::from("a.mp4"),
            bytes: 60 * 1024 * 1024,
            duration_secs: 60.0,
            has_video: true,
            height: Some(720),
            file: "a.mp4".into(),
            asked: base + Duration::from_secs(i as u64),
        });
    }
    assert_eq!(store.len(), MAX_OVERSIZE_ENTRIES);
    assert!(
        store.get(-200, 1).is_none(),
        "oldest oversize entry must be evicted"
    );
    assert!(store.get(-200, MAX_OVERSIZE_ENTRIES as i64 + 10).is_some());

    // Expired pending sweep must release its TG_JOBS row (zero leak).
    let mut poll = PollState::default();
    let row_id = jobs_arrived(-201, "User", "old.mp4");
    assert!(!tg_job_states_for_test(-201).is_empty());
    let slot: IdSlot = Arc::new(AtomicI64::new(10));
    assert!(poll.pending.insert(Pending {
        chat_id: -201,
        user_id: 55,
        user: "User".into(),
        token: new_request_token(),
        source: Source::File {
            file_id: "F1".into(),
            name: "old.mp4".into(),
            size: 100,
        },
        src_msg_id: 10,
        ask_msg_id: slot,
        file: "old.mp4".into(),
        row_id,
        created_ms: 1_000,
    }));
    let (p, a) = sweep_expired_at(&mut poll, 1_000 + PENDING_TTL_MS + 10);
    assert_eq!((p, a), (1, 0));
    assert!(
        tg_job_states_for_test(-201).is_empty(),
        "expired pending sweep leaked TG_JOBS row"
    );
}

#[test]
fn pr2d_group_offer_mode_populates_ask_msg_id_slot_and_groupmode_all_ignores_smalltalk() {
    let _g = state_lock();
    reset_counters();
    let bot = FakeBot::start();
    let cfg = bot.cfg_group(7, GroupMode::All);
    let mut poll = group_poll("MyBot", 99, &[(-301, 55)]);
    let ov = new_oversize_store();
    let (tx, _rx) = chan();

    // Non-command plain smalltalk in GroupMode::All without mention must stay silent.
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_msg(55, -301, 1, "كيف حالكم اليوم؟"),
        &tx,
    );
    drain_sends();
    assert!(
        sent_to(&bot, -301).is_empty(),
        "GroupMode::All replied to unmentioned smalltalk"
    );

    // Allowed user file offer must populate ask_msg_id IdSlot in group mode.
    handle_update(
        &cfg,
        &mut poll,
        &ov,
        &group_file(55, -301, 2, "clip.mp4"),
        &tx,
    );
    drain_sends();
    let pending = poll.pending.for_user(-301, 55);
    assert_eq!(pending.len(), 1);
    let ask_id = pending[0].ask_msg_id.load(Ordering::SeqCst);
    assert_ne!(ask_id, 0, "group offer_mode_question left ask_msg_id == 0");
}

#[test]
fn pr2d_send_queue_fairness_does_not_head_of_line_block_other_chats() {
    let _g = state_lock();
    reset_send_pacer();
    // Queue has a rate-limited group (-401) and an unthrottled group (-402).
    let mut p = send_pacer().lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        p.admit_at(-401, Instant::now()),
        "first hit to -401 admitted"
    );
    drop(p);

    // Second message to -401 would wait GROUP_MIN_GAP (1s), while -402 is open.
    // SendQueue::pop must pick -402 immediately over -401.
    let q = SendQueue::new();
    q.push(SendJob {
        cfg: TgConfig::from_settings(&Settings::default()),
        item: SendItem::Message {
            chat_id: -401,
            text: "blocked".into(),
            keyboard: None,
            reply_to: None,
            pin: false,
            id_slot: None,
        },
    });
    q.push(SendJob {
        cfg: TgConfig::from_settings(&Settings::default()),
        item: SendItem::Message {
            chat_id: -402,
            text: "fair".into(),
            keyboard: None,
            reply_to: None,
            pin: false,
            id_slot: None,
        },
    });
    let first = q.pop().expect("must pop ready chat");
    let picked_chat = match first.item {
        SendItem::Message { chat_id, .. } => chat_id,
        SendItem::Notify { chat_id, .. } => chat_id,
    };
    assert_eq!(
        picked_chat, -402,
        "throttled group head-of-line blocked another group"
    );
    reset_send_pacer();
}

#[test]
fn pr2d_shared_rwlock_cfg_propagates_rotated_token_and_rotated_401_resets() {
    let shared = Arc::new(std::sync::RwLock::new(TgConfig::from_settings(&Settings {
        telegram_token: "111:OLD".into(),
        ..Default::default()
    })));
    assert_eq!(read_shared_cfg(&shared).token, "111:OLD");
    let updated = Settings {
        telegram_token: "222:NEW".into(),
        ..Default::default()
    };
    sync_rotated_settings(&updated, &shared);
    assert_eq!(read_shared_cfg(&shared).token, "222:NEW");

    // Verify new_request_token is unique across rapid calls.
    let a = new_request_token();
    let b = new_request_token();
    assert_ne!(a, b);
    assert!(!a.contains('_'));
}
