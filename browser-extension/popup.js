// HaramLite Bridge popup — status, per-request mode, send, live progress,
// completion, and the offline diagnostic. Talks to the desktop app only
// through background.js (Native Messaging); it makes no network request.
//
// The four states are the ones the design specifies:
//   ready · processing · completed · disconnected
// Nothing here uses inline handlers: the extension CSP is script-src 'self'.

const $ = (id) => document.getElementById(id);

const el = {
  indicator: $('status-indicator'),
  statusTitle: $('status-title'),
  statusChannel: $('status-channel'),
  offline: $('card-offline'),
  offlineDownload: $('offline-download-link'),
  outdated: $('card-outdated'),
  outdatedBody: $('outdated-body'),
  target: $('card-target'),
  targetTitle: $('target-title'),
  targetUrl: $('target-url'),
  modes: $('card-modes'),
  modeClip: $('mode-clip'),
  modeSong: $('mode-song'),
  action: $('card-action'),
  send: $('btn-send-page'),
  sendResult: $('send-result'),
  progress: $('card-progress'),
  jobName: $('job-name'),
  jobPct: $('job-pct-val'),
  jobBar: $('job-progress-bar'),
  jobPhase: $('job-phase-txt'),
  jobHw: $('job-hw-mode'),
  cancel: $('btn-cancel'),
  completed: $('card-completed'),
  completedText: $('completed-text'),
  completedActions: $('card-completed-actions'),
  watch: $('btn-watch'),
  openFolder: $('btn-open-folder'),
  sendAnother: $('btn-send-another'),
  ytNotice: $('card-yt-notice'),
  langAr: $('lang-ar'),
  langEn: $('lang-en'),
  // بالمُحدِّد الصنفي لا بمعرّف: `scripts/pack-extension.js` يقرأ الوسم بنمط
  // `class="version-tag">v?([^<\s]+)<` ويرفض الحزم إن تغيّر شكله (سمةٌ بعد
  // `class` تُفسده) — فالشكل **عقد** مع الحازم، ولا يُضاف إليه معرّف.
  version: document.querySelector('.version-tag'),
};

/* ── i18n: كائن ثابت، لا بناء ديناميكي ──────────────────────────────────────
 * نفس نمط `content.js` (جولة م٦-أ) حرفياً: جدول ثابت بمفاتيح `ar`/`en`
 * **متكافئة في الاتجاهين**، واختيار اللغة من `navigator.languages` — أي **لغة
 * واجهة المتصفّح** لا لغة الصفحة — والاتجاه (‏`rtl`/`ltr`) مشتقّ من اللغة
 * المُختارة لا من الصفحة المعروضة.
 *
 * **والافتراضيّ بقي لغة المتصفّح كما كان بالضبط** (بند ٤): التفضيل الصريح من
 * المبدّل الظاهر يغلبه، ومخزَّنه `chrome.storage.local['hl.lang']` — لا
 * `localStorage`، لأن `content.js` يعمل في أصل **الصفحة** (`youtube.com`) فلا
 * يقرأ ما تكتبه النافذة في أصل الإضافة. ومانيفست الإضافة صار يطلب `storage`
 * لهذا الغرض وحده (صلاحية بلا تحذير للمستخدم)، و`localStorage` بقي لمفتاح
 * الوضع `MODE_KEY` وحده كما كان (§٢٧ لم يُنقَض: المفتاح القديم قائم، والجديد
 * مُعلَن بالاسم في `TARGETS` بحارسه).
 *
 * ولا آلية تعريب ثانية في هذه النافذة: لا `chrome.i18n` ولا `_locales` هنا —
 * و`_locales` في هذا المستودع **مقصورة على ما يعرضه المتصفّح من المانيفست**
 * (اسم الإضافة ووصفها) لأنه لا يمرّ بكود أصلاً.
 *
 * ونصوص `popup.html` لا تسكن هناك: الصفحة تحمل مفاتيح `data-i18n` وحدها بلا
 * نصّ عربي، وهذا الجدول مصدرها الوحيد — وكل مفتاح مربوط في الصفحة يُفحص وجوده
 * هنا وفي اللغتين معاً.
 */
const I18N = {
  ar: {
    // الترويسة
    'header.sub': 'الجسر المحلي للمتصفح',
    'header.iconAlt': 'أيقونة HaramLite',
    // حالة الاتصال
    'status.connected': 'متصل بتطبيق HaramLite',
    'status.disconnected': 'غير متصل بالجسر المحلي',
    'status.disabled': 'التكامل مع المتصفح موقوف',
    'status.forbidden': 'رفض الجسر إذن الاتصال بهذه الإضافة',
    'status.checking': 'جارٍ الفحص…',
    // أخطاء الجسر
    'err.timeout': 'انتهت المهلة',
    'err.bridgeUnreachable': 'تعذر الوصول إلى الجسر',
    'err.connectFailed': 'فشل الاتصال',
    'err.unknown': 'خطأ غير معروف',
    // بطاقة التشخيص عند عدم الاتصال
    'offline.title': 'تعذّر العثور على تطبيق HaramLite المكتبي',
    'offline.step1': 'نزّل وثبّت تطبيق HaramLite المكتبي إن لم يكن مثبّتاً على جهازك.',
    'offline.step2': 'شغّل التطبيق مرة واحدة وتأكّد من تفعيل',
    'offline.step2code': 'التكامل مع المتصفح',
    'offline.step3': 'أعد تشغيل المتصفح إن كانت هذه المرة الأولى بعد التثبيت، ثم أعد فتح هذه القائمة.',
    'offline.download': 'تنزيل تطبيق HaramLite المكتبي ↗',
    'disabled.title': 'برنامج HaramLite مثبّت لكن التكامل مع المتصفح موقوف',
    'disabled.step1': 'افتح برنامج HaramLite على حاسوبك.',
    'disabled.step2': 'من الإعدادات ← التكامل: فعّل',
    'disabled.step2code': 'التكامل مع المتصفح',
    'disabled.step3': 'أعد فتح هذه القائمة للاتصال الفوري بالجسر.',
    'forbidden.title': 'رُفض اتصال هذه النسخة بالجسر',
    'forbidden.step1': 'تأكّد من استخدام الحزمة الرسمية للإضافة المطابِق معرّفها لقائمة الأذون.',
    'forbidden.step2': 'أعد تشغيل برنامج HaramLite ثم أعد فتح هذه القائمة.',
    // توافق إصدار التطبيق
    'outdated.title': 'نسخة تطبيق HaramLite قديمة',
    'outdated.body': 'يُرجى تحديث تطبيق HaramLite إلى الإصدار 0.3.1 أو أحدث لضمان التوافق الكامل.',
    'outdated.bodyVersion': 'الإصدار المتصل ({v}) أقدم من المطلوب (0.3.1) — حدّث التطبيق لضمان التوافق الكامل.',
    'outdated.link': 'تنزيل أحدث إصدار ↗',
    // التبويب النشط
    'target.label': 'التبويب النشط حالياً:',
    // اختيار الوضع
    'mode.clip.title': 'مقطع عادي',
    'mode.clip.desc': 'إزالة الموسيقى فقط وحفظ صفاء الحوار',
    'mode.song.title': 'وضع أغنية',
    'mode.song.desc': 'فصل كامل + تحسين الصوت + قصّ الصمت',
    // الإرسال
    'send.button': 'أرسل هذه الصفحة إلى HaramLite',
    'send.unsendable': 'هذه الصفحة لا يمكن إرسالها — افتح صفحة فيديو أو صفحة ويب عادية.',
    'send.sending': 'جارٍ الإرسال…',
    'send.failed': 'فشل الإرسال — شغّل HaramLite وفعّل التكامل مع المتصفح.',
    'send.sent': '✓ أُرسلت الصفحة — المعالجة جارية',
    // المعالجة الجارية — مراحل وخطوط
    'stage.download': 'التنزيل',
    'stage.normalize': 'توحيد الصوت',
    'stage.separate': 'فصل الصوت',
    'stage.effects': 'المؤثرات',
    'stage.encode': 'الترميز',
    'stage.other': 'معالجة',
    'progress.queued': ' · في الطابور: {q}',
    'cancel.button': '⏹ إلغاء المعالجة',
    // الاكتمال
    'done.text': 'اكتملت المعالجة بنجاح.',
    'done.okSeconds': 'اكتملت المعالجة بنجاح خلال {s} ثانية!',
    'done.failed': 'فشلت المعالجة: {e}',
    'done.watch': '▶ تشغيل المشاهدة المفلترة',
    'done.results': '📂 النتائج',
    'done.sendAnother': 'إرسال الصفحة الحالية',
    // المشاهدة المفلترة
    'watch.started': '▶ بدأت المشاهدة المفلترة في الصفحة',
    'watch.needPlayer': 'افتح الفيديو في يوتيوب ثم اضغط «شاهد مفلتراً» في المشغّل',
    // تنبيه أزرار يوتيوب
    'yt.title': 'ملاحظة:',
    'yt.body': 'أزرار التحكم المباشر (عالج هذا الفيديو / شاهد بعد إزالة الموسيقى) مدمجة تلقائياً في شريط يوتيوب داخل الصفحة.',
    // التذييل
    'footer.privacy': 'معالجة محلية 100% · بلا سحابة',
    'footer.install': 'دليل التثبيت ⚙',
    // مبدّل اللغة (بند ٤) — كل زرّ يعرض اسم لغته الأمّ ثابتاً («العربية» و«English»)
    // في الواجهتين معاً حتى يميّز كل ناطق لغته بغضّ النظر عن اللغة المعروضة حالياً.
    'lang.ar': 'العربية',
    'lang.en': 'English',
    'lang.title': 'لغة الواجهة',
    // رموز خطأ التطبيق المستقرّة (`code` في عقد الجسر — م٦-ج): النافذة تعرض
    // `last.error`، وهو نصّ يصوغه التطبيق بالعربية ⇒ يُترجم برمزه لا بنصّه.
    // ويحرس التقابل في الاتجاهين `scripts/check-bridge-codes.cjs`.
    'code.duplicate_link': 'هذا الرابط طُلب من قبل في هذه الجلسة — تخطي المكرر',
    'code.cancelled_by_user': 'أُلغيت المعالجة من قبل المستخدم',
    'code.download_cancelled': 'أُلغي التنزيل من قبل المستخدم',
    'code.internal_error': 'عطل داخلي — أعد المحاولة',
    'code.engine_error': 'فشل المحرّك: {e}',
    'code.unknown_message': 'رسالة غير معروفة بين الإضافة والتطبيق',
    'code.bad_input': 'طلب غير صالح',
    'code.bridge_disabled': 'التكامل مع المتصفح موقوف في إعدادات HaramLite — افتح الإعدادات وفعّل «التكامل مع المتصفح»',
    // الرموز الفرعية لعطل المحرّك (`subcode`) — مساحة أسماء ثانية بمخطَّطها
    // الخاص، لأن حارس `check-bridge-codes.cjs` يفرض تقابلاً تامّاً بين `code.*`
    // والرموز المُصدَرة من الرست. وشرحها الكامل في `content.js` (المصدر واحد).
    'sub.engine_cancelled': 'أُلغيت المعالجة من قبل المستخدم',
    'sub.engine_model_missing': 'نموذج الفصل غير موجود في مجلد النماذج',
    'sub.engine_tool_missing': 'أداة مطلوبة مفقودة (ffmpeg أو ffprobe أو yt-dlp)',
    'sub.engine_busy': 'الملف قيد المعالجة في مهمّة أخرى',
    'sub.engine_bad_input': 'مدخل غير صالح — الملف غير مقروء أو ليس ستيريو',
    'sub.engine_io': 'خطأ ملفات أثناء الفصل',
    'sub.engine_inference': 'فشل نداء الاستدلال (جلسة ONNX أو تشغيل النموذج)',
    'sub.engine_slot_wait': 'لم تتيسّر فتحة الفصل (مهلة أو رفض تراكبي)',
    'sub.engine_other': 'عطل محرّك غير مصنَّف',
    'err.engine_untranslated': 'فشل المحرّك — التفصيل في سجلّ التطبيق',
  },
  en: {
    'header.sub': 'The local bridge for your browser',
    'header.iconAlt': 'HaramLite icon',
    'status.connected': 'Connected to the HaramLite app',
    'status.disconnected': 'Not connected to the local bridge',
    'status.disabled': 'Browser integration is turned off',
    'status.forbidden': 'Bridge access forbidden',
    'status.checking': 'Checking…',
    'err.timeout': 'Timed out',
    'err.bridgeUnreachable': 'Could not reach the bridge',
    'err.connectFailed': 'Connection failed',
    'err.unknown': 'Unknown error',
    'offline.title': 'HaramLite desktop app was not found',
    'offline.step1': 'Download and install the HaramLite desktop app if it is not installed yet.',
    'offline.step2': 'Launch the app once and make sure',
    'offline.step2code': 'browser integration',
    'offline.step3': 'Restart your browser if this is your first time after installing, then reopen this popup.',
    'offline.download': 'Download HaramLite desktop app ↗',
    'disabled.title': 'HaramLite is installed, but browser integration is off',
    'disabled.step1': 'Open HaramLite on your computer.',
    'disabled.step2': 'Go to Settings → Integration and enable',
    'disabled.step2code': 'browser integration',
    'disabled.step3': 'Reopen this popup to connect to the bridge right away.',
    'forbidden.title': 'Extension access rejected by native host',
    'forbidden.step1': 'Use the official extension build whose ID is listed in allowed_origins.',
    'forbidden.step2': 'Restart HaramLite, then reopen this popup.',
    'outdated.title': 'HaramLite app is outdated',
    'outdated.body': 'Please update the HaramLite desktop app to v0.3.1 or newer for full compatibility.',
    'outdated.bodyVersion': 'Connected app (v{v}) is older than required (0.3.1) — update the app for full compatibility.',
    'outdated.link': 'Download latest release ↗',
    'target.label': 'Current active tab:',
    'mode.clip.title': 'Clip mode',
    'mode.clip.desc': 'Remove the music only — keeps the dialogue clean',
    'mode.song.title': 'Song mode',
    'mode.song.desc': 'Full separation + audio enhancement + silence trimming',
    'send.button': 'Send this page to HaramLite',
    'send.unsendable': 'This page cannot be sent — open a video page or a regular web page.',
    'send.sending': 'Sending…',
    'send.failed': 'Send failed — run HaramLite and enable the browser integration.',
    'send.sent': '✓ Page sent — processing is running',
    'stage.download': 'Downloading',
    'stage.normalize': 'Normalising audio',
    'stage.separate': 'Separating audio',
    'stage.effects': 'Effects',
    'stage.encode': 'Encoding',
    'stage.other': 'Processing',
    'progress.queued': ' · queued: {q}',
    'cancel.button': '⏹ Cancel processing',
    'done.text': 'Processing finished successfully.',
    'done.okSeconds': 'Processing finished successfully in {s}s!',
    'done.failed': 'Processing failed: {e}',
    'done.watch': '▶ Start filtered watching',
    'done.results': '📂 Results',
    'done.sendAnother': 'Send current page',
    'watch.started': '▶ Filtered watching started in the page',
    'watch.needPlayer': 'Open the video on YouTube, then press “Watch filtered” in the player',
    'yt.title': 'Note:',
    'yt.body': 'The inline controls (process this video / watch without music) are added automatically to YouTube’s player bar.',
    'footer.privacy': '100% local processing · no cloud',
    'footer.install': 'Install guide ⚙',
    'lang.ar': 'العربية',
    'lang.en': 'English',
    'lang.title': 'Interface language',
    'code.duplicate_link': 'This link was already requested in this session — skipping the duplicate',
    'code.cancelled_by_user': 'Processing was cancelled by the user',
    'code.download_cancelled': 'The download was cancelled by the user',
    'code.internal_error': 'Internal error — try again',
    'code.engine_error': 'Engine failed: {e}',
    'code.unknown_message': 'Unknown message between the extension and the app',
    'code.bad_input': 'Invalid request',
    'code.bridge_disabled': 'Browser integration is turned off in HaramLite Settings — open Settings and enable browser integration',
    'sub.engine_cancelled': 'Processing was cancelled by the user',
    'sub.engine_model_missing': 'The separation model is missing from the models folder',
    'sub.engine_tool_missing': 'A required tool is missing (ffmpeg, ffprobe or yt-dlp)',
    'sub.engine_busy': 'The file is already being processed by another job',
    'sub.engine_bad_input': 'Invalid input — the file is unreadable or not stereo',
    'sub.engine_io': 'A file error occurred during separation',
    'sub.engine_inference': 'The inference call failed (ONNX session or model run)',
    'sub.engine_slot_wait': 'The separation slot never became available (timeout or overlap refused)',
    'sub.engine_other': 'An unclassified engine fault',
    'err.engine_untranslated': 'Engine failed — the app reported the reason in Arabic; the full text is in the app log and the page console',
  },
};

/* اختيار اللغة: دالّة **نقية** (قائمة لغات ⇒ لغة مدعومة) ليستخرجها الحارس
 * ويختبرها بمدخلات مصنوعة بلا متصفّح — كما في `content.js`.
 *
 * والقائمة تُقرأ **بترتيب المتصفّح** (`navigator.languages` مرتَّبة بتفضيل
 * المستخدم) فيُختار أول لغة مدعومة فيها. ومقصود: من ضبط [fr, ar] لا نُلبسه
 * الإنجليزية وهو قد أعلن أنه يقرأ العربية؛ ومن ضبط [de, en] يأخذ الإنجليزية.
 * وإن لم تكن في القائمة عربية ولا إنجليزية ⇒ **الإنجليزية**.
 */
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
const LANG_DEFAULT = pickLang(
  (typeof navigator !== 'undefined' && navigator.languages && navigator.languages.length)
    ? navigator.languages
    : [(typeof navigator !== 'undefined' && navigator.language) || 'en']
);
/* اللغة المعروضة: تبدأ بلغة المتصفّح (السلوك القائم) ويغلبها التفضيل المخزَّن إن
 * وُجد — والقراءة **قبل أول رسم**، فلا وميض لغة ثم تبديلها. */
let LANG = LANG_DEFAULT;
let RTL = LANG === 'ar';
/** تفضيل مخزَّن صالح: `ar`/`en` فقط؛ وأي شيء آخر (أو غياب) ⇒ لغة المتصفّح. */
function storedLang(value) {
  return (value === 'ar' || value === 'en') ? value : null;
}
/** نصّ الواجهة بمفتاحه. مفتاح مجهول ⇒ العربية (المرجع) لا فراغ. */
function t(key) {
  const row = I18N[LANG] || I18N.ar;
  return (key in row) ? row[key] : I18N.ar[key];
}
/** {q} · {s} · {e} — استبدال موضعي لنصّ **من الجدول**، بلا تركيب نصّ جديد. */
const fill = (s, vars) => s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? String(vars[k]) : m));

/** الرموز الفرعية التسعة ⇒ نصّها. جدول **ثابت** بمفاتيح **حرفية** في كل قيمة
 *  (`() => t('sub.…')`) لا مفتاح محسوب: `t(subKey)` يخالف §٢٦ ويُسقط حارس
 *  «لا مفتاح بلا مستهلك». ومصدر الرموز كتلة `SUB_ENGINE_*` في
 *  `src-tauri/src/bridge.rs` — ويحرس التقابل في الاتجاهين
 *  `scripts/check-bridge-codes.cjs`. */
const SUB_TEXT = {
  engine_cancelled: () => t('sub.engine_cancelled'),
  engine_model_missing: () => t('sub.engine_model_missing'),
  engine_tool_missing: () => t('sub.engine_tool_missing'),
  engine_busy: () => t('sub.engine_busy'),
  engine_bad_input: () => t('sub.engine_bad_input'),
  engine_io: () => t('sub.engine_io'),
  engine_inference: () => t('sub.engine_inference'),
  engine_slot_wait: () => t('sub.engine_slot_wait'),
  engine_other: () => t('sub.engine_other'),
};
/** محارف عربية — يقيس **هل النصّ عربي** لا **هل القارئ عربي** (الثاني `RTL`). */
const ARABIC = /[\u0600-\u06FF\u0750-\u077F]/;

/* نصّ خطأ التطبيق: **الترجمة برمزه المستقرّ** `code`، وإلا فالنصّ الخام كما هو.
 * نفس الدالّة في `content.js` حرفياً (والجدول نفسه)، لأن العقد واحد: التطبيق
 * يُصدر `{ ok:false, error:<نصّه>, code:<رمز> }`، والقارئ القديم يقرأ `error`
 * ويتجاهل ما لا يعرفه. ورمز **مجهول** (تطبيق أحدث من الإضافة) يقع على `error`
 * الخام: توافق خلفي بلا فراغ. والربط جدول ثابت بمفاتيح نصّ حرفية (§٢٦)، ويحرس
 * التقابل في الاتجاهين `scripts/check-bridge-codes.cjs`.
 *
 * و`subcode` (ط-١٢/البند ٤) طبقة فوق `code`: الرست يُصدر مع `engine_error`
 * رمزاً فرعياً من تسعة و`detail` صريحاً، لأن `code` وحده لا يقول أيّ عطل فيُملأ
 * `{e}` بنصّ المحرّك **العربي** ⇒ عربيةٌ داخل جملة إنجليزية. معروف ⇒ جملة
 * مترجَمة، وغائب/مجهول ⇒ `detail` كما كان، إلا أن يكون عربياً والقارئ غير عربي
 * فحينها جملة إنجليزية **والسبب يُصدَر في سجلّ الصفحة** (لا يُكتم). */
function errText(err, fallback) {
  const raw = String((err && (err.message || err.error)) || fallback || '');
  switch ((err && err.code) || '') {
    case 'duplicate_link': return t('code.duplicate_link');
    case 'cancelled_by_user': return t('code.cancelled_by_user');
    case 'download_cancelled': return t('code.download_cancelled');
    case 'internal_error': return t('code.internal_error');
    case 'engine_error': {
      const say = SUB_TEXT[String((err && err.subcode) || '')];
      if (say) return say();
      const detail = String((err && (err.detail || err.message || err.error)) || fallback || '');
      if (LANG !== 'ar' && ARABIC.test(detail)) {
        try {
          console.warn('[HaramLite] engine_error — raw detail kept:', detail);
        } catch (_) { /* console مقيَّد: لا يُسقط العرض */ }
        return t('err.engine_untranslated');
      }
      return fill(t('code.engine_error'), { e: detail });
    }
    case 'unknown_message': return t('code.unknown_message');
    case 'bad_input': return t('code.bad_input');
    case 'bridge_disabled': return t('code.bridge_disabled');
    default: return raw;
  }
}

/* ── ربط نصوص الصفحة الثابتة، واتجاهها ─────────────────────────────────────
 * الموضعان الوحيدان في هذا الملف اللذان يُنادى فيهما `t` بمفتاح **محسوب**
 * (مفتاحٌ من السمة لا من الشيفرة). والمسوّغ أنهما **مجموعة مغلقة مُتحقَّق منها**:
 * كل `data-i18n`/`data-i18n-attr` في `popup.html` يُفحص وجوده في هذا الجدول في
 * اللغتين، فالمحسوب هنا مقيَّد لا مجهول — والحارس يعدّ الموضعين بعدد وتعليل.
 */
function applyI18n() {
  document.documentElement.lang = LANG;
  document.documentElement.dir = RTL ? 'rtl' : 'ltr';
  document.querySelectorAll('[data-i18n]').forEach((node) => {
    node.textContent = t(node.getAttribute('data-i18n'));
  });
  document.querySelectorAll('[data-i18n-attr]').forEach((node) => {
    const spec = node.getAttribute('data-i18n-attr');
    const at = spec.indexOf(':');
    node.setAttribute(spec.slice(0, at), t(spec.slice(at + 1)));
  });
  // وعلامة الزرّ المختار جزء من الرسم نفسه: لا تُترك لنداء منفصل يُنسى.
  paintLang();
}

/* ── مبدّل اللغة (بند ٤) ────────────────────────────────────────────────────
 * بلاغ المالك: «زر اللغة بالإضافة لم أجده حتى أحوّله إلى اللغة الإنجليزية».
 * فالزرّان **ظاهران دائماً** في الترويسة، والمختار منهما يُعلَن بـ`aria-pressed`
 * (فيُقاس في DOM لا بالنظر)، والاختيار يُحفظ في `chrome.storage.local['hl.lang']`
 * فيتبعه `content.js` (يقرأ المفتاح نفسه ويستمع `chrome.storage.onChanged`).
 */
const LANG_KEY = 'hl.lang';

/** يعلّم الزرّ المختار. يُنادى من `applyI18n` بعد كل رسم. */
function paintLang() {
  if (el.langAr) el.langAr.setAttribute('aria-pressed', String(LANG === 'ar'));
  if (el.langEn) el.langEn.setAttribute('aria-pressed', String(LANG === 'en'));
}

/** يبدّل اللغة: يعيد رسم الصفحة كلها بلغتها، ثم يحفظ التفضيل. */
function setLang(next, persist) {
  const l = (next === 'ar' || next === 'en') ? next : null;
  if (!l) return;
  LANG = l;
  RTL = l === 'ar';
  applyI18n();
  paintLang();
  // إعادة رسم ما هو معروض الآن (الحالة والوضع وبطاقة الاكتمال وإشارة الإرسال) — لا إنشاء جديد.
  setState(STATE);
  paintMode();
  if (OUTDATED_VIEW !== null) renderOutdated(OUTDATED_VIEW.outdated, OUTDATED_VIEW.version);
  if (DONE_VIEW) renderCompleted(DONE_VIEW.last, DONE_VIEW.provider);
  if (HINT_VIEW) {
    if (HINT_VIEW.raw) {
      showRawHint(
        HINT_VIEW.err ? errText(HINT_VIEW.err, t('send.failed')) : HINT_VIEW.text,
        HINT_VIEW.ok,
        HINT_VIEW.err,
      );
    } else {
      showHint(HINT_VIEW.key, HINT_VIEW.ok);
    }
  }
  if (persist) {
    try {
      if (chrome.storage && chrome.storage.local) chrome.storage.local.set({ [LANG_KEY]: LANG });
    } catch (e) { /* بلا تخزين: التبديل يبقى لهذه النافذة */ }
  }
}
if (el.langAr) el.langAr.addEventListener('click', () => setLang('ar', true));
if (el.langEn) el.langEn.addEventListener('click', () => setLang('en', true));

/* مراحل المعالجة: خريطة دوالّ بمفاتيح **حرفية**. ولا تُبنى بالمزج
 * (`'stage.' + s`) لأن §٢٦ يمنع تركيب النصّ، وتركيب المفتاح يُخفي وجوده عن
 * الحارس فيصير «مفتاح غير موجود» لا يُرى. */
const STAGE_LABEL = {
  download: () => t('stage.download'),
  normalize: () => t('stage.normalize'),
  separate: () => t('stage.separate'),
  effects: () => t('stage.effects'),
  encode: () => t('stage.encode'),
};

const MODE_KEY = 'hl.popup.mode';

function show(node, on) { node.classList.toggle('hidden', !on); }

/* الحالة المعروضة وبطاقة الاكتمال **مسجَّلتان**: تبديل اللغة يعيد رسمهما بلغتها
 * الجديدة بلا انتظار دورة استطلاع (بند ٤). */
const MIN_PROTOCOL_VERSION = 2;
let OUTDATED_VIEW = null;

function renderOutdated(outdated, version) {
  OUTDATED_VIEW = { outdated: !!outdated, version: version || '' };
  if (!el.outdated) return;
  if (!outdated) {
    show(el.outdated, false);
    return;
  }
  if (el.outdatedBody) {
    el.outdatedBody.textContent = version
      ? fill(t('outdated.bodyVersion'), { v: String(version) })
      : t('outdated.body');
  }
  show(el.outdated, true);
}

let STATE = 'ready';
let DISCONNECT_ERR = null;
let DISABLED_VER = '';
let DONE_VIEW = null;
let TAB_SENDABLE = false;

/** تصنيف سبب فشل الجسر: رفض الإذن (`forbidden`) أم غياب المضيف (بصفر قراءة `.error`/`.message`). */
function disconnectKind(err) {
  const msg = err ? String(err) : '';
  return /\bforbidden\b/i.test(msg) ? 'forbidden' : 'offline';
}

function setState(state, err) {
  STATE = state;   // مسجَّلة ليُعاد رسمها عند تبديل اللغة (بند ٤)
  if (state !== 'disconnected') DISCONNECT_ERR = null;
  else if (err !== undefined) DISCONNECT_ERR = err;
  if (state !== 'disabled') DISABLED_VER = '';
  else if (err !== undefined) DISABLED_VER = err ? String(err) : '';
  // Reset to the ready layout, then narrow it down for the current state.
  el.offline.classList.remove('warn');
  if (el.offlineDownload) show(el.offlineDownload, false);
  show(el.offline, false);
  show(el.progress, false);
  show(el.completed, false);
  show(el.completedActions, false);
  show(el.target, true);
  show(el.modes, true);
  show(el.action, true);
  show(el.ytNotice, true);
  el.send.disabled = !TAB_SENDABLE;
  el.indicator.className = 'status-dot ok';
  el.statusTitle.textContent = t('status.connected');
  el.statusChannel.textContent = 'Native Messaging';

  if (state === 'processing') {
    show(el.modes, false);
    show(el.action, false);
    show(el.progress, true);
  } else if (state === 'completed') {
    show(el.modes, false);
    show(el.action, false);
    show(el.completed, true);
    show(el.completedActions, true);
  } else if (state === 'disabled') {
    const titleNode = el.offline.querySelector('[data-i18n="offline.title"]');
    const stepsNode = el.offline.querySelector('.offline-steps:not(.forbidden-steps):not(.disabled-steps)');
    const forbNode = el.offline.querySelector('.forbidden-steps');
    let disNode = el.offline.querySelector('.disabled-steps');
    el.indicator.className = 'status-dot warn';
    el.statusTitle.textContent = t('status.disabled');
    el.statusChannel.textContent = DISABLED_VER ? 'HaramLite v' + DISABLED_VER : 'HaramLite';
    el.offline.classList.add('warn');
    if (titleNode) titleNode.textContent = t('disabled.title');
    if (stepsNode) show(stepsNode, false);
    if (forbNode) show(forbNode, false);
    if (!disNode) {
      disNode = document.createElement('ol');
      disNode.className = 'offline-steps disabled-steps hidden';
      disNode.appendChild(document.createElement('li'));
      const li2 = document.createElement('li');
      li2.appendChild(document.createElement('span'));
      li2.appendChild(document.createTextNode(' '));
      li2.appendChild(document.createElement('code'));
      li2.appendChild(document.createTextNode('.'));
      disNode.appendChild(li2);
      disNode.appendChild(document.createElement('li'));
      el.offline.appendChild(disNode);
    }
    disNode.children[0].textContent = t('disabled.step1');
    disNode.children[1].querySelector('span').textContent = t('disabled.step2');
    disNode.children[1].querySelector('code').textContent = t('disabled.step2code');
    disNode.children[2].textContent = t('disabled.step3');
    show(disNode, true);
    show(el.offline, true);
    show(el.modes, false);
    show(el.ytNotice, false);
    el.send.disabled = true;
  } else if (state === 'disconnected') {
    OUTDATED_VIEW = null;
    show(el.outdated, false);
    const kind = disconnectKind(DISCONNECT_ERR);
    const titleNode = el.offline.querySelector('[data-i18n="offline.title"]');
    const stepsNode = el.offline.querySelector('.offline-steps:not(.forbidden-steps):not(.disabled-steps)');
    let forbNode = el.offline.querySelector('.forbidden-steps');
    const disNode = el.offline.querySelector('.disabled-steps');
    if (disNode) show(disNode, false);
    el.indicator.className = 'status-dot bad';
    if (kind === 'forbidden') {
      el.statusTitle.textContent = t('status.forbidden');
      el.statusChannel.textContent = 'forbidden';
      if (titleNode) titleNode.textContent = t('forbidden.title');
      if (stepsNode) show(stepsNode, false);
      if (!forbNode) {
        forbNode = document.createElement('ol');
        forbNode.className = 'offline-steps forbidden-steps hidden';
        forbNode.appendChild(document.createElement('li'));
        forbNode.appendChild(document.createElement('li'));
        el.offline.appendChild(forbNode);
      }
      forbNode.children[0].textContent = t('forbidden.step1');
      forbNode.children[1].textContent = t('forbidden.step2');
      show(forbNode, true);
    } else {
      el.statusTitle.textContent = t('status.disconnected');
      el.statusChannel.textContent = '';
      if (titleNode) titleNode.textContent = t('offline.title');
      if (stepsNode) show(stepsNode, true);
      if (forbNode) show(forbNode, false);
      if (el.offlineDownload) show(el.offlineDownload, true);
    }
    show(el.offline, true);
    show(el.modes, false);
    show(el.ytNotice, false);
    el.send.disabled = true;
  }
}

// ── الجسر ──────────────────────────────────────────────────────────────────
// مهلة قصوى: لو لم يردّ العامل (خدمة خلفية لم تستيقظ، مضيف لم يُسجَّل) فلا
// تبقى النافذة عالقة على «جارٍ الفحص…» أبداً — تُعلن الانقطاع وتُظهر الخطوات.
const REPLY_TIMEOUT_MS = 4000;

function ask(message) {
  return new Promise((resolve, reject) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (!settled) { settled = true; reject(new Error(t('err.timeout'))); }
    }, REPLY_TIMEOUT_MS);
    chrome.runtime.sendMessage(message, (resp) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (chrome.runtime.lastError) reject(new Error(chrome.runtime.lastError.message));
      else resolve(resp);
    });
  });
}

/* خطأ الجسر المرميّ: النصّ كما هو ومعَه رمزه المستقرّ `code` إن حمله الردّ.
 * ونظيرتها في `content.js` حرفياً: بناء الخطأ في موضع واحد يجعل `code` لا يسقط
 * في الطريق، والحارس البنيوي في `scripts/check-bridge-codes.cjs` يعدّ كل قراءة
 * خامّة **خارج** هذه الدالّة و`errText` ويشترط أن تكون مُعلَنة باسمها. */
function bridgeError(resp, fallback) {
  const e = new Error((resp && resp.error) || fallback);
  if (resp && typeof resp.code === 'string') e.code = resp.code;
  // و`subcode`/`detail` يُحملان معه، وإلا ضاعت الطبقة الفرعية عند أول حدّ
  // وعاد النصّ الخام العربي إلى الواجهة (انظر `content.js` للتفصيل).
  if (resp && typeof resp.subcode === 'string') e.subcode = resp.subcode;
  if (resp && typeof resp.detail === 'string') e.detail = resp.detail;
  return e;
}

function status() {
  return ask({ type: 'status' }).then((resp) => {
    if (!resp || !resp.ok) throw bridgeError(resp, t('err.bridgeUnreachable'));
    return resp.resp || {};
  });
}

function native(message) {
  return ask({ type: 'native', message }).then((resp) => {
    if (!resp || !resp.ok) throw bridgeError(resp, t('err.connectFailed'));
    return resp.resp || {};
  });
}

// ── الوضع المختار ──────────────────────────────────────────────────────────
let mode = 'clip';

function paintMode() {
  el.modeClip.classList.toggle('selected', mode === 'clip');
  el.modeSong.classList.toggle('selected', mode === 'song');
  el.modeClip.setAttribute('aria-pressed', String(mode === 'clip'));
  el.modeSong.setAttribute('aria-pressed', String(mode === 'song'));
}

function chooseMode(next) {
  mode = next === 'song' ? 'song' : 'clip';
  paintMode();
  // `localStorage` يبقى للمفتاح القديم (توافق مع من اختار وضعه قبل 1.1.9)،
  // ومعه **مِرآة إلى `chrome.storage.local` بالمفتاح نفسه**: `content.js` لا يقرأ
  // `localStorage` (أصل الصفحة ليس أصل الإضافة)، وبها يتفق زرّ الصفحة والنافذة
  // على تفضيل واحد بدل تفضيلين يتناقضان (بند ٣).
  try { localStorage.setItem(MODE_KEY, mode); } catch (e) { /* ignore */ }
  try {
    if (chrome.storage && chrome.storage.local) chrome.storage.local.set({ [MODE_KEY]: mode });
  } catch (e) { /* ignore */ }
}

el.modeClip.addEventListener('click', () => chooseMode('clip'));
el.modeSong.addEventListener('click', () => chooseMode('song'));
[el.modeClip, el.modeSong].forEach((node) => {
  node.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      chooseMode(node === el.modeSong ? 'song' : 'clip');
    }
  });
});

// ── التبويب النشط ──────────────────────────────────────────────────────────
let activeTab = null;

function loadTarget() {
  return new Promise((resolve) => {
    chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
      activeTab = (tabs && tabs[0]) || null;
      const url = activeTab && activeTab.url ? activeTab.url : '';
      const sendable = /^https?:/i.test(url);
      TAB_SENDABLE = sendable;
      el.targetTitle.textContent = (activeTab && activeTab.title) || '—';
      el.targetUrl.textContent = url || '';
      if (STATE !== 'disconnected' && STATE !== 'disabled') el.send.disabled = !TAB_SENDABLE;
      if (!sendable) {
        el.send.disabled = true;
        showHint('send.unsendable', false);
      }
      resolve();
    });
  });
}

// ── الإرسال والمتابعة ──────────────────────────────────────────────────────
const HINT_TEXT = {
  'send.unsendable': () => t('send.unsendable'),
  'send.sending': () => t('send.sending'),
  'send.failed': () => t('send.failed'),
  'send.disabled': () => t('code.bridge_disabled'),
  'send.sent': () => t('send.sent'),
  'watch.started': () => t('watch.started'),
  'watch.needPlayer': () => t('watch.needPlayer'),
};
let HINT_VIEW = null;

function showHint(key, ok) {
  const say = HINT_TEXT[key];
  if (!say) return;
  HINT_VIEW = { key, ok: !!ok, raw: false };
  el.sendResult.textContent = say();
  el.sendResult.className = 'action-hint ' + (ok ? 'ok' : 'bad');
  show(el.sendResult, true);
}

function showRawHint(text, ok, err) {
  HINT_VIEW = { raw: true, text, ok: !!ok, err };
  el.sendResult.textContent = text;
  el.sendResult.className = 'action-hint ' + (ok ? 'ok' : 'bad');
  show(el.sendResult, true);
}

function vidOfUrl(u) {
  if (!u || typeof u !== 'string') return null;
  let m = u.match(/[?&]v=([^&#]+)/);
  if (m) return m[1];
  m = u.match(/youtu\.be\/([^?&#/]+)/);
  if (m) return m[1];
  m = u.match(/\/(shorts|embed|live)\/([^?&#/]+)/);
  return m ? m[2] : null;
}

function sameVideoUrl(a, b) {
  if (!a || !b) return false;
  if (a === b) return true;
  const va = vidOfUrl(a);
  const vb = vidOfUrl(b);
  return !!va && va === vb;
}

/** إ10 (فرضية 7): نقية — تحكم باكتمال مهمة المنبثق عند غياب `running` إما
 *  بعد رصد تشغيلها أو بتطابق رابطها المرسَل للمهمات السريعة/المكررة. */
function popupJobDone(st, sawRunning, sentUrl) {
  if (!st || !st.last) return false;
  return !!(sawRunning || (sentUrl && sameVideoUrl(sentUrl, st.last.url)));
}

let POLL_SEQ = 0;
let pollTimer = null;
function stopPoll() { if (pollTimer) { clearInterval(pollTimer); pollTimer = null; } POLL_SEQ += 1; }

function renderProgress(st, provider) {
  el.jobName.textContent = st.running.name || '';
  const pct = Math.round((st.running.pct || 0) * 100);
  el.jobBar.style.width = pct + '%';
  el.jobPct.textContent = pct + '%';
  const q = st.queue || 0;
  const stage = STAGE_LABEL[st.running.stage];
  el.jobPhase.textContent = (stage ? stage() : t('stage.other'))
    + (q > 0 ? fill(t('progress.queued'), { q }) : '');
  el.jobHw.textContent = provider ? String(provider) : '';
}

function renderCompleted(last, provider) {
  DONE_VIEW = { last, provider };
  setState('completed');
  el.completedText.textContent = last.ok
    ? fill(t('done.okSeconds'), { s: (last.seconds || 0).toFixed(1) })
    : fill(t('done.failed'), { e: errText(last, t('err.unknown')) });
  el.completed.classList.toggle('bad', !last.ok);
  el.jobHw.textContent = provider ? String(provider) : '';
  // لا معنى لزر المشاهدة إن فشلت المعالجة، ولا لفتح مجلد نتائج فارغ.
  show(el.watch, !!last.ok);
  el.watch.disabled = !last.ok;
}

function pollProgress(sentUrl, initialSawRunning) {
  // هـ6 (1.1.10) + F-P1-37e: always cancel any prior poll timer first.
  stopPoll();
  setState('processing');
  const seq = ++POLL_SEQ;
  let done = false;
  let sawRunning = !!initialSawRunning; // لا نقبل «انتهى» قبل رؤية المهمة أو تطابق رابطها
  let fails = 0;
  pollTimer = setInterval(() => {
    native({ type: 'status' }).then((r) => {
      if (seq !== POLL_SEQ) return;
      fails = 0;
      if (r && r.bridge_enabled === false) {
        stopPoll();
        setState('disabled', r.version || '');
        return;
      }
      const st = (r && r.state) || {};
      const provider = r && r.provider;
      if (st.running) {
        sawRunning = true;
        renderProgress(st, provider);
      } else if (!done && popupJobDone(st, sawRunning, sentUrl)) {
        done = true;
        stopPoll();
        renderCompleted(st.last, provider);
      }
    }).catch((e) => {
      if (seq !== POLL_SEQ) return;
      fails += 1;
      if (fails >= 8) {
        stopPoll();
        setState('disconnected', e);
      }
    });
  }, 1500);
}

el.send.addEventListener('click', () => {
  const url = activeTab && activeTab.url;
  if (!url) return;
  el.send.disabled = true;
  showHint('send.sending', true);
  chrome.runtime.sendMessage({ type: 'send', url, mode }, (resp) => {
    el.send.disabled = !TAB_SENDABLE;
    if (chrome.runtime.lastError || !resp || !resp.ok) {
      showHint('send.failed', false);
      return;
    }
    if (resp.reply && resp.reply.ok === false) {
      if (resp.reply.code === 'bridge_disabled') {
        setState('disabled', '');
        showHint('send.disabled', false);
      } else {
        showRawHint(errText(resp.reply, t('send.failed')), false, resp.reply);
      }
      return;
    }
    showHint('send.sent', true);
    pollProgress(url, false);
  });
});

el.cancel.addEventListener('click', () => {
  el.cancel.disabled = true;
  native({ type: 'cancel' }).catch(() => {});
  stopPoll();
  setState('ready');
  setTimeout(() => { el.cancel.disabled = false; }, 1500);
});

el.openFolder.addEventListener('click', () => {
  native({ type: 'open_folder' }).catch(() => {});
});

el.sendAnother?.addEventListener('click', () => {
  DONE_VIEW = null;
  setState('ready');
});

el.watch.addEventListener('click', () => {
  // المشغّل داخل الصفحة هو من يعرف الفيديو؛ نطلب منه تشغيل المشاهدة المفلترة.
  if (!activeTab || !activeTab.id) return;
  el.watch.disabled = true;
  try {
    chrome.tabs.sendMessage(activeTab.id, { type: 'watch-toggle' }, (resp) => {
      try {
        const ok = !chrome.runtime.lastError && resp && resp.ok;
        showHint(ok ? 'watch.started' : 'watch.needPlayer', !!ok);
        if (ok) window.close();
      } finally {
        el.watch.disabled = false;
      }
    });
  } catch (e) {
    el.watch.disabled = false;
    showHint('watch.needPlayer', false);
  }
});

// ── الإقلاع ────────────────────────────────────────────────────────────────
// **الترتيب مقصود** (بند ٤): تُقرأ التفضيلات المخزَّنة (`hl.lang` · `hl.popup.mode`)
// **قبل أول رسم**، فلا تُرسم الواجهة بلغة ثم تُقلب إلى أخرى (وميض). وإن غاب
// `chrome.storage` (بيئة قياس) أو تعذّرت قراءته فالافتراضيّ لغة المتصفّح كما كان
// بالضبط — لا فراغ ولا تعطّل.
function boot(got) {
  const saved = storedLang(got && got[LANG_KEY]);
  if (saved) { LANG = saved; RTL = saved === 'ar'; }
  applyI18n();
  try {
    if (el.version && chrome.runtime.getManifest) {
      el.version.textContent = 'v' + chrome.runtime.getManifest().version;
    }
  } catch (e) { /* يبقى الوسم الثابت في الصفحة */ }

  try {
    const m = got && got[MODE_KEY];
    if (m === 'song' || m === 'clip') mode = m;
    else {
      // توافق: من اختار وضعه قبل 1.1.9 فتفضيله في `localStorage` وحده.
      const savedMode = localStorage.getItem(MODE_KEY);
      if (savedMode === 'song' || savedMode === 'clip') mode = savedMode;
    }
  } catch (e) { /* ignore */ }
  paintMode();

  loadTarget().then(() => {
    status().then((r) => {
      const outdated = typeof r.protocol_version !== 'number' || r.protocol_version < MIN_PROTOCOL_VERSION;
      renderOutdated(outdated, r.version || '');
      if (r && r.bridge_enabled === false) {
        setState('disabled', r.version || '');
        return;
      }
      const st = (r && r.state) || {};
      if (st.running) {
        renderProgress(st, r.provider);
        pollProgress(st.running.url || '', true);
        return;
      }
      if (st.last && st.last.ok && (!st.last.url || (activeTab && activeTab.url && sameVideoUrl(activeTab.url, st.last.url)))) {
        renderCompleted(st.last, r.provider);
        return;
      }
      setState('ready');
    }).catch((e) => setState('disconnected', e));
  });
}

function readPrefs(keys, cb) {
  try {
    if (typeof chrome === 'undefined' || !chrome.storage || !chrome.storage.local) { cb({}); return; }
    chrome.storage.local.get(keys, (got) => {
      if (chrome.runtime && chrome.runtime.lastError) { cb({}); return; }
      cb(got || {});
    });
  } catch (e) {
    cb({});
  }
}
readPrefs([LANG_KEY, MODE_KEY], boot);
