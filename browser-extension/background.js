// HaramLite Bridge — MV3 service worker.
// Sends links to the desktop app through Native Messaging only.
// No trackers, no analytics, no network requests besides the host.

const HOST = 'com.harammute.haramlite';
const MENU_LINK = 'hl-send-link';
const MENU_PAGE = 'hl-send-page';
const MENU_VIDEO = 'hl-send-video';
/* مدخلَا الوضع (بند ٣ج) — بلاغ المالك: «لا يوجد زر في المشغل باليوتيوب لاختيار هل
 * هو مقطع عادي أو أغنية»، والنافذة وحدها كانت تعرض الاختيار. وهذا الامتداد **لا
 * يبدّل** المداخل الثلاثة القائمة (عقد قائم: `{type:'link', url, ts}` بلا `mode`
 * ⇒ التطبيق يبقى على سلوكه السابق) بل **يضيف** مدخلين يحملان `mode` صريحاً —
 * وهو الحقل نفسه الذي يقرأه التطبيق من المنبثق (`bridge.rs:826-832`). */
const MENU_SONG = 'hl-send-song';
const MENU_CLIP = 'hl-send-clip';

/* ── i18n: كائن ثابت، لا بناء ديناميكي ──────────────────────────────────────
 * نفس نمط `content.js` (جولة م٦-أ) و`popup.js`: جدول ثابت بمفاتيح `ar`/`en`
 * متكافئة، واختيار اللغة من `navigator.languages` — **لغة واجهة المتصفّح** لا
 * لغة الصفحة. وهذه هي النصوص الوحيدة في هذا الملف: عناوين قائمة النقر الأيمن.
 *
 * ولا اتجاه هنا: القائمة عنصر **من المتصفّح** لا من الصفحة، فيرسمها المتصفّح
 * باتجاه واجهته تبعاً للغة نفسها التي اخترناها — فلا `dir` نُسنده ولا `RTL`
 * ميت نتركه.
 *
 * **وأين تُبنى العناوين؟** في `buildMenus()`، ومن **ثلاثة مسارات** كلّها تمرّ من
 * بوابة واحدة: `onInstalled` · قراءة اللغة عند الإقلاع (`readLang`) ·
 * `chrome.storage.onChanged` عند تبديل اللغة من النافذة. فالحدّ القديم المُعلَن
 * («العناوين تُبنى في `onInstalled` وحده… فمن غيّر لغة متصفّحه بعد التثبيت بقيت
 * قائمته بلغتها القديمة») **لم يعد صحيحاً**: تبديل اللغة من المنبثقة يُعيد بناء
 * القائمة فوراً. (وقد صُحّح هذا التعليق بعد أن كذّب الكودُ نصَّه — وثيقة تكذب عطب.)
 */
const I18N = {
  ar: {
    'menu.link': 'أرسل الرابط إلى HaramLite',
    'menu.page': 'أرسل هذه الصفحة إلى HaramLite',
    'menu.video': 'أرسل الفيديو إلى HaramLite',
    'menu.song': 'HaramLite — أغنية (فصل كامل + قصّ الصمت)',
    'menu.clip': 'HaramLite — مقطع (إزالة الموسيقى وحدها)',
  },
  en: {
    'menu.link': 'Send the link to HaramLite',
    'menu.page': 'Send this page to HaramLite',
    'menu.video': 'Send the video to HaramLite',
    'menu.song': 'HaramLite — Song (full separation + silence trimming)',
    'menu.clip': 'HaramLite — Clip (remove the music only)',
  },
};

/* اختيار اللغة: دالّة **نقية** (قائمة لغات ⇒ لغة مدعومة) ليستخرجها الحارس
 * ويختبرها بمدخلات مصنوعة بلا متصفّح — كما في `content.js` و`popup.js`.
 * والقائمة تُقرأ بترتيب المتصفّح، وأول لغة مدعومة فيها تفوز، وما ليس عربياً
 * ولا إنجليزياً ينتهي إلى الإنجليزية. */
function pickLang(list) {
  const arr = Array.isArray(list) ? list : [list];
  for (const raw of arr) {
    if (typeof raw !== 'string') continue;
    const tag = raw.toLowerCase();
    if (tag === 'ar' || tag.indexOf('ar-') === 0) return 'ar';
    if (tag === 'en' || tag.indexOf('en-') === 0) return 'en';
  }
  return 'en';
}
/** تفضيل مخزَّن صالح (`hl.lang`): `ar`/`en` فقط؛ وغيره ⇒ لغة المتصفّح. */
function storedLang(value) {
  return (value === 'ar' || value === 'en') ? value : null;
}
// في عامل الخدمة `navigator` هو `WorkerNavigator` و`languages` متاحة فيه.
// و`LANG` **يتبدّل**: مبدّل النافذة يكتب `hl.lang` في `chrome.storage.local`
// فيُعاد بناء عناوين القائمة بلغته (وإلا بقيت القائمة بلغة التثبيت القديمة —
// وهو الحدّ المُعلَن قبل هذا البند، وقد رُفع).
let LANG = pickLang(
  (typeof navigator !== 'undefined' && navigator.languages && navigator.languages.length)
    ? navigator.languages
    : [(typeof navigator !== 'undefined' && navigator.language) || 'en']
);
/** نصّ الواجهة بمفتاحه. مفتاح مجهول ⇒ العربية (المرجع) لا فراغ. */
function t(key) {
  const row = I18N[LANG] || I18N.ar;
  return (key in row) ? row[key] : I18N.ar[key];
}

/* **بناء واحد في الوقت — والنداءات الثلاثة تمرّ من هذه البوّابة.**
 *
 * **العطل الميداني المقيس** (البناء التكاملي 1.1.9، متصفّح المالك):
 *   `Unchecked runtime.lastError: Cannot create item with duplicate id hl-send-link`
 *   ومعه `hl-send-page` · `hl-send-video` · `hl-send-song` · `hl-send-clip`.
 * والسبب: `chrome.contextMenus.removeAll` **غير متزامنة**، ومساران يتقاطعان فينشئ
 * **كلٌّ منهما** العناصر الخمسة بعد `removeAll` ⇒ معرّفات مكرّرة. والمسارَان
 * `readLang` (الإقلاع) و`storage.onChanged` (تبديل اللغة) **جديدان في هذه الجولة**
 * ⇒ فالانحدار من عمل اللغتين، لا من سلوك قديم.
 *
 * **والكتم مُنع أيضاً**: كل `create` يمرّر نداءً راجعاً ويقرأ `chrome.runtime.lastError`
 * **داخله** — وإلا بقي الخطأ «غير مُلتقَط» (`Unchecked`). وإن فشل إنشاء فعلاً
 * **يُعلَن** في سجلّ عامل الخدمة (`console.error`) ولا يُسكَت عنه.
 *
 * **ولا يُصفّ نداءٌ مؤجَّل**: نداءٌ يصل أثناء بناء جارٍ **يُسقَط** لا يُخزَّن — لأن
 * العناوين تُحسب **داخل ردّ `removeAll`** باللغة الحالية `LANG`، فالبناء الجاري
 * يحمل أحدث لغة أصلاً. ولذلك نداءان متقاربان (`onInstalled` + تبديل لغة) ⇒
 * **بناء واحد = خمسة عناصر**، لا عشرة بمعرّفات مكرّرة.
 *
 * **وحدّه المُعلَن**: لو لم يستدعِ المتصفّح ردّ `removeAll` أبداً لبقي العلم مغلقاً
 * — وهو مقيَّد بعقد الـAPI نفسه (`removeAll` يستدعي النداء الراجع دائماً)، فلم
 * أُضف مؤقّتاً ثانياً بلا حال مقيسة تبرّره. */
let menusBuilding = false;
function buildMenus() {
  if (menusBuilding) return;   // بناء جارٍ ⇒ يكفي: العناوين تُحسب باللغة الحالية لحظة الإنشاء
  menusBuilding = true;
  /** إنشاء باحترام `lastError` وبإعلانه — لا كتم. */
  const put = (props) => {
    chrome.contextMenus.create(props, () => {
      const err = chrome.runtime.lastError;
      if (err) {
        const why = (err && err.message) || String(err);
        console.error('[HaramLite Bridge] contextMenus.create failed — ' + props.id + ': ' + why);
      }
    });
  };
  chrome.contextMenus.removeAll(() => {
    const err = chrome.runtime.lastError;
    if (err) {
      console.error('[HaramLite Bridge] contextMenus.removeAll failed: ' + ((err && err.message) || err));
    }
    put({ id: MENU_LINK, title: t('menu.link'), contexts: ['link'] });
    put({ id: MENU_PAGE, title: t('menu.page'), contexts: ['page'] });
    put({ id: MENU_VIDEO, title: t('menu.video'), contexts: ['video'] });
    // الوضعان: على الصفحة والفيديو والرابط — فيمكن اختيار «أغنية» أو «مقطع» من
    // أيّ سياق. والمدخلان **جديدان** فلا يُغيَّر عقد المداخل الثلاثة.
    put({ id: MENU_SONG, title: t('menu.song'), contexts: ['page', 'video', 'link'] });
    put({ id: MENU_CLIP, title: t('menu.clip'), contexts: ['page', 'video', 'link'] });
    menusBuilding = false;
  });
}

chrome.runtime.onInstalled.addListener(buildMenus);

/* تفضيل اللغة من النافذة: يُقرأ عند الإقلاع (وإلا بُنيت القائمة بلغة المتصفّح
 * وحدها) ويُتابَع بـ`onChanged` فيُعاد البناء بلغة جديدة فوراً. وغياب
 * `chrome.storage` (بيئة قياس) ⇒ لغة المتصفّح كما كان — لا تعطّل. */
function readLang(cb) {
  try {
    if (typeof chrome === 'undefined' || !chrome.storage || !chrome.storage.local) { cb(null); return; }
    chrome.storage.local.get(['hl.lang'], (got) => {
      if (chrome.runtime && chrome.runtime.lastError) { cb(null); return; }
      cb(storedLang(got && got['hl.lang']));
    });
  } catch (e) { cb(null); }
}
readLang((l) => { if (l && l !== LANG) { LANG = l; buildMenus(); } });
try {
  if (typeof chrome !== 'undefined' && chrome.storage && chrome.storage.onChanged) {
    chrome.storage.onChanged.addListener((changes) => {
      const next = storedLang(changes && changes['hl.lang'] && changes['hl.lang'].newValue);
      if (next && next !== LANG) { LANG = next; buildMenus(); }
    });
  }
} catch (e) { /* بلا `chrome.storage` — لا تتبّع */ }

// Audit E-1: ONE persistent Native Messaging port (connectNative) reused for
// every message, instead of spawning and killing a host process on every
// 1.5-second poll (sendNativeMessage). The MV3 service worker may unload at
// any time — the port dies with it and is lazily reconnected on next use.
//
// هـ1 (1.1.10): مطابقة الردّ **بمعرّف الطلب** لا بالترتيب. العقد القديم كان
// طابور FIFO مشتركاً — وثغبته المقيسة: ردٌّ متأخر على طلبٍ سبقتها المهلة كان
// يحلّ **الطلب التالي** (طابورٌ واحد يشترك فيه منفذان). الآن: كل طلب يحمل `id`
// والردّ يُطابَق به؛ ردٌّ بمعرّفٍ غير منتظر يُتجاهل (لا يحلّ شيئاً أبداً)،
// والمنفذ المقتول بعد المهلة يُعلَّم `dead` فتُتجاهل أحداثه المتأخرة كلها،
// والانقطاع يرفض طلبات منفذه **هو** فقط. **والتوافق مع مضيف قديم (0.2.9)**
// محفوظ: ردٌّ بلا `id` (المضيف القديم لا يُرجعه) يحلّ الأقدم انتظاراً على
// المنفذ نفسه — والمضيف يجيب بالترتيب فهذا صحيح؛ وحصرُه بطلبات المنفذ نفسه
// يمنع المنفذَ الميت أن يحلّ طلبَ الجديد.
let port = null;
const pending = new Map(); // reqId → {id, port, resolve, reject, timer}
let nextReqId = 1;

function getPort() {
  return new Promise((resolve, reject) => {
    if (port) {
      resolve(port);
      return;
    }
    try {
      port = chrome.runtime.connectNative(HOST);
    } catch (e) {
      port = null;
      reject(new Error((e && e.message) || 'host unavailable'));
      return;
    }
    const p = port;
    p.onMessage.addListener((resp) => {
      if (p.dead) return; // علم هـ1: أحداث منفذٍ قُتل بعد المهلة لا تحلّ شيئاً
      const entry =
        (resp && typeof resp.id === 'number')
          ? pending.get(resp.id) // الردّ يُطابَق بمعرّف طلبِه وحده
          : oldestPendingOf(p);  // مضيف قديم بلا معرّف: الأقدم على هذا المنفذ
      if (entry && entry.port === p) {
        clearTimeout(entry.timer);
        pending.delete(entry.id);
        entry.resolve(resp);
      }
      // معرّفٌ غير منتظر (ردّ متأخر أُسقطت مهلته) ⇒ يُتجاهل — لا يصل التالي.
    });
    p.onDisconnect.addListener(() => {
      const err =
        (chrome.runtime.lastError && chrome.runtime.lastError.message) ||
        'host disconnected';
      if (port === p) port = null;
      for (const entry of [...pending.values()]) {
        if (entry.port !== p) continue; // طلبات المنفذ الجديد ليست لهذا الموت
        clearTimeout(entry.timer);
        pending.delete(entry.id);
        entry.reject(new Error(err));
      }
    });
    resolve(p);
  });
}

/** الأقدم انتظاراً على المنفذ `p` وحده — مسار المضيف القديم (ردّ بلا معرّف). */
function oldestPendingOf(p) {
  for (const entry of pending.values()) {
    if (entry.port === p) return entry;
  }
  return null;
}

function sendNative(message) {
  return new Promise((resolve, reject) => {
    getPort()
      .then((p) => {
        const id = nextReqId++;
        const wire = Object.assign({}, message, { id });
        const entry = { id, port: p, resolve, reject, timer: null };
        // Safety net: a hung host must not leave callers waiting forever.
        // هـ1: المهلة تُسقط طلبها **وحده** وتعلم منفذَها dead — ردُّه المتأخر
        // (إن وصل) يُتجاهل بالعلم، والمنفذ يُقتل فيبدأ الطلب التالي نظيفاً.
        entry.timer = setTimeout(() => {
          if (!pending.delete(id)) return; // حُلّ أو رُفض قبلها — لا شيء
          p.dead = true;
          if (port === p) {
            try {
              p.disconnect();
            } catch {
              /* already gone */
            }
            port = null;
          }
          // F-P2-34: reject every other pending request queued on the dead port
          // so concurrent callers do not hang until their own 10s timers.
          for (const other of [...pending.values()]) {
            if (other.port !== p) continue;
            clearTimeout(other.timer);
            pending.delete(other.id);
            other.reject(new Error('host reply timeout'));
          }
          reject(new Error('host reply timeout'));
        }, 10000);
        pending.set(id, entry);
        try {
          p.postMessage(wire);
        } catch (e) {
          clearTimeout(entry.timer);
          pending.delete(id);
          if (port === p) port = null; // force a reconnect on the next call
          reject(new Error((e && e.message) || 'postMessage failed'));
        }
      })
      .catch(reject);
  });
}

// Audit E-5: debounce rapid duplicate context-menu clicks — one accidental
// double-click must not enqueue the same URL twice (the backend dedups, but
// the second process spawn/download attempt is pure waste).
// هـ2 (1.1.10): الخريطة كانت بلا سقف — تبويباتٌ كثيرة تنميها بلا حدّ في جلسة
// عامل الخدمة قد تعيش طويلاً. السقف: آخر 50 مفتاحاً — الأقدم يُطرَد (Map يحفظ
// ترتيب الإدراج فأول مفتاح هو الأقدم).
const lastSend = new Map();
const LAST_SEND_CAP = 50;

chrome.contextMenus.onClicked.addListener((info) => {
  const url = urlFor(info);
  if (!url) return;
  const key = `${info.menuItemId}|${url}`;
  const now = Date.now();
  if (now - (lastSend.get(key) || 0) < 1500) return;
  lastSend.set(key, now);
  if (lastSend.size > LAST_SEND_CAP) {
    lastSend.delete(lastSend.keys().next().value);
  }
  const link = { type: 'link', url }; // هـ5: بلا ts — الحقل الميت (لا يقرؤه المضيف قط)
  // المداخل الثلاثة القائمة **بلا `mode`** كما كانت؛ والوضعان الجديدان يحملانه
  // صريحاً (`song`/`clip`) فيقرأه التطبيق من الحقل نفسه الذي يقرأه من المنبثق.
  if (info.menuItemId === MENU_SONG) link.mode = 'song';
  else if (info.menuItemId === MENU_CLIP) link.mode = 'clip';
  sendNative(link)
    .then((r) => console.log('[HaramLite Bridge] sent:', r))
    .catch((e) => console.error('[HaramLite Bridge] failed:', e.message));
});

/** رابط الطلب بحسب مدخل القائمة: الثلاثة القائمة كما كانت، والوضعان يأخذان
 * صفحة السياق أو رابطه أو مصدر الفيديو — أيّهما وُجد.
 *
 * هـ4 (1.1.10): فحص المخطط قبل الإرجاع — `javascript:` و`file:` وغيرهما من
 * مخططات الويب لا تُرسَل (لا معنى لإرسالها لمحمّل فيديو، ولا يجوز أن يمرّ رابط
 * مصنوع من الصفحة كأمر). غير `http(s)` ⇒ بلا رابط ⇒ لا إرسال — ولا سقوطٌ إلى
 * مرشّح آخر (srcUrl غير ويب في مسار الفيديو لا يعيد pageUrl). */
function httpUrl(raw) {
  if (typeof raw !== 'string') return null;
  // F-P2-03: reject backslashes, whitespace/control chars, and '@' (userinfo)
  // before WHATWG URL parsing, which otherwise normalizes '\' to '/'.
  if (/[\\@\s\u0000-\u001F\u007F]/.test(raw)) return null;
  try {
    const u = new URL(raw);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
    if (!u.hostname || u.username || u.password) return null;
    return u.href;
  } catch {
    return null;
  }
}

function isYoutubeUrl(raw) {
  const url = httpUrl(raw);
  if (!url) return false;
  try {
    const u = new URL(url);
    return u.protocol === 'https:' && /(^|\.)youtube\.com$/i.test(u.hostname);
  } catch {
    return false;
  }
}

function urlFor(info) {
  const raw =
    info.menuItemId === MENU_LINK ? info.linkUrl
    : info.menuItemId === MENU_PAGE ? info.pageUrl
    : info.menuItemId === MENU_VIDEO ? (info.srcUrl || info.pageUrl)
    : (info.pageUrl || info.linkUrl || info.srcUrl);
  return httpUrl(raw);
}

/* هـ3 (1.1.10): فحص المرسل على مُرحِّل `native` — كان `_sender` يمرّ بلا فحص.
 * المسارح المسموحة اثنان حصراً: سكربت المحتوى على يوتيوب (نطاق الحقن المعلن في
 * المانيفست) وصفحة الإضافة نفسها (المنبثق). مرسلٌ غريب ⇒ رفضٌ **صريح** بلا وصول
 * للمضيف — لا كتم صامت. وفحصُ `sender.id` يمنع إضافةً خارجية إن وصلت يوماً
 * (بلا `externally_connectable` لا تصل أصلاً — وهذا تثبيتٌ للعقد لا افتراضه). */
function senderAllowed(sender) {
  if (!sender) return false;
  if (sender.frameId !== undefined && sender.frameId !== 0) return false;
  if (sender.id !== chrome.runtime.id) return false;
  const url = sender.url || '';
  if (url.indexOf('chrome-extension://' + chrome.runtime.id + '/') === 0
    || url.indexOf('moz-extension://') === 0) {
    return true;
  }
  if (sender.tab) {
    return /^https:\/\/([a-z0-9-]+\.)*youtube\.com\//i.test(url);
  }
  return false;
}

/* F-P2-03: separate allowlists for content scripts (YouTube) and extension pages
 * (popup). Content scripts can never call open_folder/open_file, and their link
 * payloads are restricted to YouTube URLs. */
const CONTENT_TYPES = new Set([
  'ping', 'link', 'status', 'cancel', 'log', 'result_file',
  'page_units', 'page_unit', 'page_clip_chunks', 'page_clip_chunk',
  'prioritize_page_audio',
]);
const EXTENSION_TYPES = new Set(['ping', 'status', 'link', 'cancel', 'open_folder']);

function isExtensionPage(sender) {
  const url = (sender && sender.url) || '';
  return url.indexOf('chrome-extension://' + chrome.runtime.id + '/') === 0
    || url.indexOf('moz-extension://') === 0;
}

function nativeAllowed(sender, inner) {
  if (!senderAllowed(sender) || !inner || typeof inner.type !== 'string') return false;
  const fromExt = isExtensionPage(sender);
  const allowed = fromExt ? EXTENSION_TYPES : CONTENT_TYPES;
  if (!allowed.has(inner.type)) return false;
  if (inner.type === 'link') {
    const url = httpUrl(inner.url);
    if (!url) return false;
    if (!fromExt && !isYoutubeUrl(url)) return false;
  }
  return true;
}

// The popup asks whether the desktop bridge is reachable.
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.type === 'status') {
    if (!senderAllowed(_sender)) {
      sendResponse({ ok: false, error: 'foreign sender' });
      return undefined;
    }
    // إ10 (فرضية 1): إرسال طلب الحالة الفعلي وتمرير `{ state, provider }` عبر
    // `resp` ليتمكن المنبثق عند الإقلاع من استئناف مهمّة جارية أو بطاقة اكتمال.
    sendNative({ type: 'status' })
      .then((r) => sendResponse({ ok: true, resp: r }))
      .catch((e) => sendResponse({ ok: false, error: e.message }));
    return true; // keep the channel open for the async reply
  }
  if (msg && msg.type === 'send') {
    if (!senderAllowed(_sender)) {
      sendResponse({ ok: false, error: 'foreign sender' });
      return undefined;
    }
    // م3 / إ3: فحص المخطط قبل الإرسال للمضيف (لا يقتصر على قوائم السياق).
    const url = httpUrl(msg.url);
    if (!url) {
      sendResponse({ ok: false, error: 'unsupported url scheme' });
      return undefined;
    }
    // F-P1-16/F-P1-17: debounce duplicate popup sends of the same URL+mode.
    const modeKey = (msg.mode === 'song' || msg.mode === 'clip') ? msg.mode : '';
    const sendKey = `send|${url}|${modeKey}`;
    const now = Date.now();
    if (now - (lastSend.get(sendKey) || 0) < 1500) {
      sendResponse({ ok: true, reply: { ok: true, duplicate: true } });
      return undefined;
    }
    lastSend.set(sendKey, now);
    if (lastSend.size > LAST_SEND_CAP) {
      lastSend.delete(lastSend.keys().next().value);
    }
    // The popup may state a per-request mode (song/clip). Only those two travel:
    // anything else — absent, garbage — lets the app keep its own setting.
    // هـ5: بلا `ts` — الحقل الميت نفسه (عقد الرابط: type/url/mode + معرّف هـ1).
    const link = { type: 'link', url };
    if (msg.mode === 'song' || msg.mode === 'clip') link.mode = msg.mode;
    sendNative(link)
      .then((r) => sendResponse({ ok: true, reply: r }))
      .catch((e) => sendResponse({ ok: false, error: e.message }));
    return true;
  }
  // Relay for content scripts: sendNativeMessage is NOT exposed to content
  // scripts — they proxy arbitrary host messages through this worker.
  if (msg && msg.type === 'native' && msg.message) {
    const inner = msg.message;
    if (!senderAllowed(_sender)) {
      sendResponse({ ok: false, error: 'foreign sender' });
      return undefined;
    }
    if (inner.type === 'link' && !httpUrl(inner.url)) {
      sendResponse({ ok: false, error: 'unsupported url scheme' });
      return undefined;
    }
    if (!nativeAllowed(_sender, inner)) {
      sendResponse({ ok: false, error: 'unsupported message type' });
      return undefined;
    }
    sendNative(inner)
      .then((r) => sendResponse({ ok: true, resp: r }))
      .catch((e) => sendResponse({ ok: false, error: e.message }));
    return true;
  }
  return undefined;
});
