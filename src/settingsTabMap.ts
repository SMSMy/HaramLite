/* ── خريطة تبويبات شاشة الإعدادات — **معلَنة، لا مُشتقّة** ────────────────────
 *
 * **لماذا ملفٌّ في المنتج لا في الاختبار**: هذه خريطة **عقد** (أي عنصر يعيش في
 * أي تبويب). وهي مقروءة من جهتين مستقلّتين:
 *   • `src/__tests__/settingsTabs.test.ts` — يقارنها بـ`closest('.settings-tab-panel')`
 *     في DOM المشحون (jsdom)، ويقيس مسار الإظهار لكل معرّف.
 *   • `scripts/check-layout.cjs` — يقرأها من هذا الملف نصّاً (نفس نمط قراءة
 *     `src/i18n.ts`) ويقيس **الهندسة الحقيقية** في متصفّح: `getBoundingClientRect()`
 *     لكل معرّف بعد تفعيل تبويبه.
 * فلو كانت الخريطة في ملف اختبار واحد لكان الحارس الثاني أعمى عن العقد.
 *
 * **والعلّة التي وُلدت منها**: شاشة الإعدادات كانت سبع حاويات **متداخلة** لا
 * متجاورة (حاوية `performance` لم تُغلق، فصار كل تبويب ابناً للذي قبله) ⇒
 * `showTab` يُخفي حاوية `performance` عند أي تبويب آخر، فيُخفي **الشجرة كلها**
 * ⇒ ستّة تبويبات فارغة. وحارس التكافؤ القديم قال «٦١ من ٦١» لأنه كان يقيس
 * **الوجود في DOM** لا **العرض في التبويب الصحيح** — فمرّ العطب.
 *
 * **وقاعدة الصيانة**: أي عنصر تحكّم جديد في شاشة الإعدادات يُضاف هنا وفي تبويبه؛
 * وحارس «التغطية» في الاختبار يسقط إن وُجد معرّف داخل `#settings-menu` غير
 * مصنَّف (لا في هذه الخريطة ولا في `SETTINGS_MENU_CHROME`).
 */

import type { SettingsTab } from './settingsScreen';

/** المعرّف ⇒ التبويب الذي **يجب** أن يكون فيه (يقابله `dataset.tab`). */
export const SETTINGS_TAB_MAP: Readonly<Record<string, SettingsTab>> = Object.freeze({
  // الأداء والمعالجة: القرار الذي يُحدّد **ما سيُجرَّب** (CUDA · المزوّد الفعّال ·
  // سقف الفصول) + إشعار انتهاء المعالجة.
  'setting-cuda': 'performance',
  'cuda-hint': 'performance',
  'cuda-hint-text': 'performance',
  'cuda-provider': 'performance',
  'max-jobs': 'performance',
  'setting-notify': 'performance',

  // (وكان هنا `keep-inst` و`fmt-select` في تبويب «الفصل والصيغة» — أُعيدا إلى
  // اللوحة المتقدّمة خلف ٦ نقرات بقرار المالك، وصار التبويب بلا معرّف فحُذف.
  // وهما الآن في `SETTINGS_HIDDEN_SURFACES` لا في خريطة التبويبات.)

  // المراقبة التلقائية بخياراتها — ومنها حدّ الحجم وفاصل المسح
  // (`watch_size_label` · `watch_rescan_label` يقرأهما `watch.ts`).
  'setting-watch': 'watch',
  'watch-options': 'watch',
  'btn-watch-folder': 'watch',
  'watch-path': 'watch',
  'watch-mode': 'watch',
  'watch-status': 'watch',
  'btn-watch-cancel': 'watch',
  'watch-max-size': 'watch',
  'watch-rescan': 'watch',
  // سطح `watch_out_kind`: أُضيف في جولة settings2 الرابعة بعد أن أثبت القياس أن
  // للحقل أثراً حقيقياً (`watch_service.rs:519` ⇒ `audio` ينتج MP3) وكان بلا سطح.
  'watch-out-kind': 'watch',

  // التكامل مع المتصفح
  'setting-bridge': 'bridge',
  'bridge-ext-status': 'bridge',
  'bridge-ext-link': 'bridge',

  // بوت تيليجرام: المجموعة · الهوية · الأوامر · الإحصاءات
  'btn-telegram': 'telegram',
  'tg-badge': 'telegram',
  'tg-group-mode': 'telegram',
  'tg-bot-identity': 'telegram',
  'tg-identity-note': 'telegram',
  'tg-set-commands': 'telegram',
  'tg-commands-note': 'telegram',
  'tg-stats': 'telegram',
  'tg-stats-body': 'telegram',

  // التحديث والصيانة: التحديث · yt-dlp · الإصلاح · التبليغ
  'setting-autostart': 'update',
  'btn-update-check': 'update',
  'update-status': 'update',
  'btn-update-download': 'update',
  'update-progress-wrap': 'update',
  'update-progress': 'update',
  'setting-ytdlp-auto': 'update',
  'btn-upd-ytdlp': 'update',
  'ytdlp-auto-status': 'update',
  'ytdlp-local-version': 'update',
  'btn-repair-open': 'update',
  'btn-report': 'update',

  // عن البرنامج
  // «حول البرنامج»: العنوان والمتن يُعرضان مباشرة في التبويب (#about-body).
  'about-body': 'about',
});

/**
 * معرّفات **داخل** `#settings-menu` وليست في تبويب: إطار الشاشة نفسه.
 * `settings-tabs` شريط التبويبات، و`settings-close` زرّ الرجوع، و`settings-menu`
 * الحاوية. وهذه هي القائمة البيضاء الوحيدة المسموح بها داخل الشاشة خارج التبويبات.
 */
export const SETTINGS_MENU_CHROME: readonly string[] = Object.freeze([
  'settings-menu',
  'settings-close',
  'settings-tabs',
  'settings-panel-performance',
  'settings-panel-watch',
  'settings-panel-bridge',
  'settings-panel-telegram',
  'settings-panel-update',
  'settings-panel-about',
]);

/**
 * **أسطح مخفيّة مقصودة** — عناصر تحكّم **ليست في أي تبويب** وليست مسارات ميتة:
 * قرار المالك (جولة settings2) أن `#keep-inst` (الاحتفاظ بالموسيقى) و
 * `#fmt-select` (صيغة الصوت) يبقيان **خلف ٦ نقرات على شارة الإصدار** في لوحة
 * «الإعدادات المتقدمة» — وهي سياسة البرنامج منذ البداية بنصّ قراره.
 *
 * **ولماذا هذا التصريح لا استثناء في حارس الميتات**: المعرّفان **موجودان فعلاً**
 * في `index.html`، فـ`getElementById` عليهما **يُحلّ** ولا حاجة إلى أي قائمة
 * استثناء في حارس «لا مسار ميت» (وقد بقي ذلك الحارس **بصفر استثناء**). وهذا
 * التصريح يضيف ما هو أقوى من الاستثناء: **أين يجب أن يكونا** (داخل اللوحة، لا
 * داخل الشاشة)، **وأن يُفتحا بالنقر الستّ فعلاً** — فلا يتحوّل التصريح إلى غطاء.
 */
export const SETTINGS_HIDDEN_SURFACES: readonly {
  id: string;
  container: string;
  why: string;
}[] = Object.freeze([
  {
    id: 'keep-inst',
    container: 'advanced-panel-container',
    why: 'خيار «الاحتفاظ بالموسيقى» — مخفيّ خلف ٦ نقرات بقرار المالك. يقرأه main.ts وqueue.ts بالمعرّف نفسه، فلا نسخة ثانية.',
  },
  {
    id: 'fmt-select',
    container: 'advanced-panel-container',
    why: 'خيار «صيغة الصوت» (MP3/WAV/FLAC) — مخفيّ خلف ٦ نقرات بقرار المالك. يقرأه queue.ts بالمعرّف نفسه.',
  },
]);

/**
 * مفاتيح ترجمة **تُعنوِن حاوية إعدادات** — بها يُميَّز «صندوق إعدادات» من غيره،
 * فيسأل الحارس: هل في هذه الحاوية **عنصر واحد على الأقل من الخريطة**؟
 *
 * **ولماذا قائمة معلَنة**: الترميز لا يعطي إشارة بنيوية تفصل «لوحة إعدادات» من
 * أي `<div>` آخر (`#about-overlay` مثلاً عنوانُه `about_title` وليس لوحة إعدادات).
 * فالقائمة تقول أي العناوين تعدّ لوحةً — و**حارس عدم البطلان** يشترط وجود ٦ منها
 * فعلاً، فلا تُسكَت بحذف العنوان.
 *
 * **و`dlg_advanced` في القائمة عن قصد**: هو عنوان اللوحة المحذوفة. فإن أُعيدت
 * كتلة `#advanced-panel` وحدها (بلا عناصر) عاد عنوانُها، فصارت حاويةً مُعنونة
 * **بلا أي معرّف من الخريطة** ⇒ يسقط الحارس. (ولو حُذف المفتاح معها لسقط
 * `i18nParity` لاحقاً لأن `index.html` يطلبه.)
 */
export const SETTINGS_GROUP_HEADING_KEYS: readonly string[] = Object.freeze([
  'set_group_perf',
  'set_group_watch',
  'set_group_integration',
  'set_group_system',
  'set_group_tools',
  'dlg_advanced',
]);

/**
 * **ولا قائمة استثناء للمسارات الميتة** — عن قصد، وكانت هنا واحدة.
 *
 * كان في `src/main.ts` ثلاثة معرّفات يناديها ولا وجود لها في `index.html`
 * (`preview-toggle` · `preview-duration` · `preview-hint` — بقايا «المعاينة
 * السريعة»، ومسجَّلة في `docs/AUDIT.md:647`). فنُقلت في الجولة الثانية معلَنةً
 * في `PRE_EXISTING_DEAD_MAIN_TS_IDS` بدل حذفها، وصار الحارس يميّز «ميت معلَن»
 * من «ميت جديد».
 * **وفي الجولة الثالثة حُذف المسار نفسه** (قرار المالك) **وحُذفت القائمة معه**:
 * قائمة استثناء تبقى بعد زوال سببها تصير **غطاءً لعطب قادم**. فالحارس اليوم
 * يشترط أن يكون **كل** `getElementById` في `src/main.ts` موجوداً في `index.html`
 * — و`src/main.ts` خالٍ من أي مسار ميت (مقيس: ٩ معرّفات، كلها تُحلّ).
 *
 * **وحدّ مُعلَن**: الحارس على `src/main.ts` وحده كما طُلب. ومسحُ `src/*.ts` كله
 * (‏`ARCHIVE/settings2-allsrc-ids.cjs`) يكشف **مسارين ميتين قائمين قبلي في
 * `src/queue.ts`** (`q-wrap` · `quality-select` — موجودان في `2181817` أيضاً ولا
 * وجود لهما في `index.html`)، **ولم يُمَسّا**: خارج نطاق جولة «المعاينة السريعة».
 */

/**
 * **العقد: كل حقل في `Settings` (الرست) له سطح تحكّم في الواجهة.**
 *
 * **لماذا وُجد هذا الحارس**: كان في `Settings` حقلان (`preview` · `preview_seconds`)
 * لواجهة «المعاينة السريعة» **لا وجود لها** — فكان تحرير `settings.json` يدوياً
 * يُغيّر ما ينفّذه `pipeline.rs` (قصّ الصوت إلى N ثانية + وسم `_preview`) بلا أي
 * سطح يضبطه المستخدم: **لغم لا ميزة**. وحُذف الحقلان ومستهلكوهما (جولة settings2
 * الرابعة). وهذا الحارس يمنع تكرار الصنف: حقل جديد في الرست بلا سطح ⇒ **يسقط**.
 *
 * **وكيف يُقاس**: يُقرأ `pub <field>:` من `src-tauri/src/settings.rs` نصّاً، فيجب
 * أن يكون كل حقل إمّا في `SETTINGS_FIELD_CONTROL` (ومعرّفه **موجود فعلاً** في
 * `index.html`)، وإمّا في `SETTINGS_FIELDS_WITHOUT_CONTROL` **بسبب مكتوب**.
 */
export const SETTINGS_FIELD_CONTROL: Readonly<Record<string, string>> = Object.freeze({
  // الشريط العلوي: اللغة (زرّ التبديل) وسجلّ الأحداث (زرّ الطيّ)
  lang: 'lang-toggle',
  log_open: 'log-toggle',
  // الأداء والمعالجة
  cuda: 'setting-cuda',
  notify: 'setting-notify',
  max_concurrent_jobs: 'max-jobs',
  // الفصل والصيغة
  keep_instrumental: 'keep-inst',
  // المراقبة
  watch_enabled: 'setting-watch',
  watch_path: 'watch-path',
  watch_mode: 'watch-mode',
  watch_max_size_mb: 'watch-max-size',
  watch_rescan_secs: 'watch-rescan',
  watch_out_kind: 'watch-out-kind',
  // التكامل
  bridge_enabled: 'setting-bridge',
  // التحديث والصيانة
  ytdlp_auto_update: 'setting-ytdlp-auto',
  // تيليجرام (اللوحة المنبثقة يفتحها `#btn-telegram` من تبويبها)
  telegram_enabled: 'setting-telegram',
  telegram_token: 'tg-token',
  telegram_user_id: 'tg-owner',
  telegram_audio_only: 'tg-audio-only',
  telegram_api_id: 'tg-api-id',
  telegram_api_hash: 'tg-api-hash',
  telegram_local_url: 'tg-local-url',
  telegram_group_mode: 'tg-group-mode',
  telegram_bot_identity: 'tg-bot-identity',
  telegram_managed: 'tg-managed-pair',
});

/**
 * حقول `Settings` **بلا سطح** — ولكلٍّ سبب مكتوب. وهي **ليست** إذناً عامّاً:
 * أي حقل جديد لا يجد مدخلاً هنا ⇒ يسقط الحارس. ومقصورة على حالتين:
 */
export const SETTINGS_FIELDS_WITHOUT_CONTROL: readonly { field: string; why: string }[] =
  Object.freeze([
    {
      field: 'autostart_asked',
      why:
        'ليست تفضيلاً بل **حالة داخلية مرّة واحدة**: يكتبها التطبيق نفسه ' +
        '(`enableAutostartOnce` في integration.ts — طلب المالك 2026-11-24/١١: ' +
        'تفعيل صامت بدل نافذة السؤال المحذوفة) كي لا يُعاد التفعيل فوق قرار ' +
        'المستخدم بإطفائه. ولا معنى لسطح يضبطها.',
    },
    {
      field: 'bridge_auto_asked',
      why:
        'حالة داخلية مرّة واحدة لتمييز التفعيل التلقائي الأول لتكامل المتصفح عن ' +
        'تعطيل المستخدم اليدوي اللاحق (على غرار autostart_asked) — لا سطح يضبطها.',
    },
    {
      field: 'bridge_hint_dismissed',
      why:
        'حالة إخفاء دائم لشريط تنبيه تثبيت إضافة المتصفح في الواجهة الرئيسية ' +
        '(`#bridge-install-banner`) — يضبطها زر الإغلاق في الشريط لا الإعدادات.',
    },
    {
      field: 'telegram_managed_bot_id',
      why:
        'معرّف داخلي للبوت المُدار عبر وسيط tg.haramlite.com لطلبات التدوير، ' +
        'يُضبط تلقائياً بعد الاقتران ويُصفَّر تلقائياً عند إدخال توكن BotFather يدوياً.',
    },
    {
      field: 'telegram_rotate_token',
      why:
        'سرّ تدوير البوت المُدار: يُختم بـ Windows DPAPI داخل Rust ولا يغادر إلى ' +
        'الواجهة أو localStorage مطلقاً — فلا سطح تحرير يدوي له.',
    },
  ]);

/**
 * معرّفات **خارج** الشاشة عن قصد — ولكلٍّ سببه. والحارس يشترط:
 *   • ألّا يكون أيٌّ منها داخل `<main>` (وهي مخفيّة في وضع الإعدادات)،
 *   • وألّا يتقاطع مع `SETTINGS_TAB_MAP` (فلا عنصر يفلت من التصنيف بصمت).
 */
export const SETTINGS_OUTSIDE_TABS: readonly { id: string; why: string }[] = Object.freeze([
  { id: 'lang-toggle', why: 'زرّ لغة الواجهة في الشريط العلوي: ليس قيمة إعداد (لا حقل له في `Settings`)، ويجب أن يبقى ظاهراً في الوضعين — نقله إلى تبويب «عن البرنامج» يحجبه ما لم تُفتح الشاشة (انظر styles.css: الرأس يبقى في وضع الإعدادات).' },

  // (وكانت هنا خمسة معرّفات لمودال «حول البرنامج»: `about-overlay` ·
  // `about-title` · `about-close` · `about-body` · `about-ok`. وقد حُذف المودال
  // بقرار المالك فانتقل `about-body` **إلى تبويب «حول البرنامج»** في الخريطة،
  // وزال الأربعة الآخرون مع المودال — فلا يُصرَّح بمعرّف غير موجود.)

  // (وكانت هنا أربعة معرّفات لنافذة سؤال «التشغيل مع ويندوز»: autostart-overlay
  // · autostart-ask-title · autostart-no · autostart-yes. حُذفت النافذة
  // بأسلاكها بطلب المالك 2026-11-24/١١ (تفعيل تلقائي نظيف: التثبيت يكتب
  // مفتاح Run وبقية الإقلاعات تُفعَّل صامتةً) — فلا يُصرَّح بمعرّف غير موجود.)

  { id: 'pl-overlay', why: 'نافذة تأكيد قائمة التشغيل (طلب المالك 2026-11-24/٩-١٠): العدد وخيارات التحميل — تفتحها زا وقائع تنزيل الرابط لا تبويب.' },
  { id: 'pl-ask-body', why: 'نصّ العدد الديناميكي — في نافذة قائمة التشغيل.' },
  { id: 'pl-cancel', why: 'زرّ الإلغاء — في نافذة قائمة التشغيل.' },
  { id: 'pl-first', why: 'زرّ «الأول فقط» — في نافذة قائمة التشغيل.' },
  { id: 'pl-all', why: 'زرّ «تحميل الكل» — في نافذة قائمة التشغيل.' },

  { id: 'tg-overlay', why: 'لوحة بوت تيليجرام: نافذة منبثقة مستقلة (قرار موثَّق في index.html: التوكن لا يُدفن خلف مفتاحه). يفتحها `#btn-telegram` من تبويب تيليجرام.' },
  { id: 'tg-panel-title', why: 'عنوان لوحة تيليجرام المنبثقة.' },
  { id: 'tg-close', why: 'زرّ إغلاق لوحة تيليجرام المنبثقة.' },
  { id: 'tg-ok', why: 'زرّ تأكيد لوحة تيليجرام المنبثقة.' },
  { id: 'setting-telegram', why: 'مفتاح تفعيل البوت: داخل اللوحة المنبثقة معه حقول التوكن والمالك التي يحكمها.' },
  { id: 'tg-token', why: 'حقل توكن البوت — في اللوحة المنبثقة لا في شاشة الإعدادات.' },
  { id: 'tg-owner', why: 'حقل معرّف المستخدم المسموح — في اللوحة المنبثقة.' },
  { id: 'tg-audio-only', why: 'خيار «الصوت فقط» — في اللوحة المنبثقة.' },
  { id: 'tg-pair-row', why: 'صفّ رمز الاقتران — في اللوحة المنبثقة.' },
  { id: 'tg-pair-code', why: 'رمز الاقتران نفسه — في اللوحة المنبثقة.' },
  { id: 'tg-pair-new', why: 'زرّ توليد رمز اقتران جديد — في اللوحة المنبثقة.' },
  { id: 'tg-pair-copy', why: 'زرّ نسخ رمز الاقتران — في اللوحة المنبثقة.' },
  { id: 'tg-pair-hint', why: 'شرح رمز الاقتران — في اللوحة المنبثقة.' },
  { id: 'tg-status', why: 'سطر حالة البوت — في اللوحة المنبثقة.' },
  { id: 'tg-managed-pair', why: 'زر الإنشاء والربط التلقائي بنقرة عبر QR للبوت المُدار — في اللوحة المنبثقة.' },
  { id: 'tg-managed-rotate', why: 'زر تدوير توكن البوت المُدار — في اللوحة المنبثقة.' },
  { id: 'tg-managed-qr-box', why: 'حاوية عرض رمز QR وحالة الاقتران التلقائي — في اللوحة المنبثقة.' },
  { id: 'tg-managed-qr-svg', why: 'صورة SVG المولَّدة محلياً لرمز QR — في اللوحة المنبثقة.' },
  { id: 'tg-managed-qr-status', why: 'حالة جلسة الاقتران بالباركود — في اللوحة المنبثقة.' },
  { id: 'tg-managed-qr-open', why: 'زر فتح رابط البوت المُدير خارجياً — في اللوحة المنبثقة.' },
  { id: 'tg-managed-qr-cancel', why: 'زر إلغاء جلسة الاقتران بالباركود — في اللوحة المنبثقة.' },
  { id: 'tg-local-url', why: 'حقل خادم Bot API المحلي — في قسم «متقدمة» داخل اللوحة المنبثقة.' },
  { id: 'tg-local-save', why: 'زر حفظ خادم Bot API المحلي — في قسم «متقدمة» داخل اللوحة المنبثقة.' },
  { id: 'tg-api-id', why: 'حقل api_id — في قسم «متقدمة» داخل اللوحة المنبثقة.' },
  { id: 'tg-api-hash', why: 'حقل api_hash — في قسم «متقدمة» داخل اللوحة المنبثقة.' },

  { id: 'repair-overlay', why: 'معالج الإصلاح: نافذة منبثقة يفتحها `#btn-repair-open` من تبويب التحديث.' },
  { id: 'repair-title', why: 'عنوان نافذة الإصلاح المنبثقة.' },
  { id: 'repair-list', why: 'قائمة المكوّنات الناقصة — في نافذة الإصلاح.' },
  { id: 'repair-all', why: 'زرّ «إصلاح الكل» — في نافذة الإصلاح.' },
  { id: 'repair-cancel', why: 'زرّ «لاحقاً» — في نافذة الإصلاح.' },
  { id: 'repair-close', why: 'زرّ إغلاق نافذة الإصلاح.' },
  { id: 'repair-progress', why: 'شريط تقدّم الإصلاح — في نافذة الإصلاح.' },
  { id: 'repair-progress-wrap', why: 'وعاء شريط تقدّم الإصلاح.' },
  { id: 'repair-result', why: 'نتيجة الإصلاح — في نافذة الإصلاح.' },
]);
