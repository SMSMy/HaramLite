/* ── مزامنة الإعدادات الموحّدة (Sprint D1) ────────────────────────────────
 * نُقل من src/main.ts كما هو حرفياً: `type RustSettings`، وحالة الأسرار
 * (tgToken/tgApiHash — في الذاكرة فقط، ولا نسخة في localStorage)، ومرآة
 * `autostart_asked`، ومؤقّت المزامنة، وcollectSettings() وpushSettings()
 * وseedSettings().
 * لا تغيير في أي مفتاح أو صيغة localStorage: 'hl.cuda'، 'hl.notify'،
 * 'hl.keep_inst'، 'hl.bridge'، 'hl.tg'،
 * 'hl.tg_owner'، 'hl.tg_audio'، 'hl.tg_local'، 'hl.tg_api_id'، 'hl.watch'،
 * 'hl.watch_path'، 'hl.watch_mode'، 'hl.watch_max_mb'، 'hl.watch_rescan' —
 * ولا في مهلة pushSettings (300ms)، ولا في الأمرين (`get_settings`،
 * `set_settings`)، ولا في أسماء حقول RustSettings العشرين.
 * (وكان في القائمة مفتاحا 'hl.preview' و'hl.preview_seconds' — سُحبا في جولة
 * settings2 الرابعة مع حذف «المعاينة السريعة» من `Settings` في الرست ومن هنا.)
 * الوحيد المضاف: `export` ومُعيِّنات/مُوصِّلات صريحة لحالة كانت متغيّرات في
 * main.ts — لا منطق جديد ولا تغيير سلوك.
 */
import { invoke } from '@tauri-apps/api/core';
import { currentLang, errText, t } from './i18n';
import { logOpenState } from './log';
import { showToast } from './util';

/* ── unified settings sync (Sprint D1) ──────────────────────────────── */
export type RustSettings = Record<string, unknown>;
/** Telegram secrets live in memory only — never in localStorage (a second
 *  plaintext copy at rest, which also defeated sealing them in settings.json).
 *  `null` = "unknown" and tells the backend to keep what it already has. */
let tgToken: string | null = null;
let tgApiHash: string | null = null;
let tgTokenDirty = false;
let tgApiHashDirty = false;
let tgManaged = false;
let tgManagedBotId = '';
let hasTgToken = false;
let hasTgApiHash = false;

export function setHasTelegramSecrets(hasToken: boolean, hasApiHash: boolean): void {
  hasTgToken = hasToken;
  hasTgApiHash = hasApiHash;
}

export function hasStoredTelegramToken(): boolean {
  return hasTgToken;
}

export function hasStoredTelegramApiHash(): boolean {
  return hasTgApiHash;
}

/** أسرار تيليجرام: بقيت في الذاكرة هنا، ويكتبها main.ts عبر هذه المُعيِّنات. */
export function setTelegramCredentials(token: string | null, apiHash: string | null): void {
  tgToken = token;
  tgApiHash = apiHash;
  tgTokenDirty = false;
  tgApiHashDirty = false;
}

export function setTelegramToken(token: string | null, dirty = false): void {
  tgToken = token;
  tgTokenDirty = dirty;
  if (dirty) hasTgToken = Boolean((token ?? '').trim());
}

export function setTelegramApiHash(apiHash: string | null, dirty = false): void {
  tgApiHash = apiHash;
  tgApiHashDirty = dirty;
  if (dirty) hasTgApiHash = Boolean((apiHash ?? '').trim());
}

export function isTelegramTokenDirty(): boolean {
  return tgTokenDirty;
}

export function isTelegramApiHashDirty(): boolean {
  return tgApiHashDirty;
}

export function setTelegramManaged(managed: boolean, botId: string): void {
  tgManaged = managed;
  tgManagedBotId = botId;
}
/** Mirror of the backend's `autostart_asked` (1.10): it lives in Rust only
 *  (no localStorage copy, like the autostart truth itself), so every
 *  unrelated pushSettings() keeps resending the known value instead of
 *  letting #[serde(default)] silently reset it to false. */
let autostartAsked = false;
let bridgeAutoAsked = false;

/** سقف الفصول المتزامنة: **مطبَّع في الواجهة أيضاً** لا في الخلف وحده.
 *
 *  العطل: القيمة كانت تُمرَّر كما هي من `localStorage` (`Number(...) || 1`)،
 *  فقيمة دخيلة مثل `'9'` تصل إلى الخلف فيقصّها `slots::clamp_limit` إلى 2 —
 *  **بينما القائمة تعرض 1** (لأنها تقرأ `'2'` بالتساوي فقط) ⇒ تعرض الواجهة
 *  غير ما يعمل به التطبيق. فالتطبيع هنا يجعل المعروض = المُرسَل = المُنفَّذ.
 *
 *  والمقبول **1 أو 2** وحدهما (نفس مدى `slots::MAX_LIMIT`)، وما خرج عنهما
 *  يُردّ إلى **1** — وهو الافتراضيّ الآمن نفسه الذي تختاره القائمة لقيمة غير
 *  صالحة، فلا المفاجأة ولا الرفع الصامت إلى 2. */
export function clampConcurrentJobs(n: number): 1 | 2 {
  return n === 2 ? 2 : 1;
}

/** مرآة autostart_asked: كان main.ts يكتب المتغيّر مباشرة. */
export function setAutostartAsked(next: boolean): void {
  autostartAsked = next;
}

export function setBridgeAutoAsked(next: boolean): void {
  bridgeAutoAsked = next;
}

/* ── م٤: وضوح رسائل المجموعة (mentions-only) ─────────────────────────────
 * قرار المالك: الخيار للمستخدم في الإعدادات لا قرار مبرمج. ومفتاح التخزين
 * `hl.tg_group_mode` بقيمتين **وحدهما** — `mentions` (افتراضيّ) و`all` — على
 * نمط `hl.tg_audio` المجاور حرفياً. وهذه الدالة هي **مصدر الحقيقة الوحيد**
 * للتطبيع: `collectSettings()` و`wireSettings()` و`seedSettings()` كلها تمرّ
 * منها، فلا يمكن أن تعرض القائمة قيمة وتُرسل أخرى (وهو العطل الذي وقع في
 * سقف الفصول المتزامنة قبل `clampConcurrentJobs`).
 *
 * والقيمة غير المعروفة (تخزين قديم أو تعديل يدوي أو `'every'`) تُردّ إلى
 * `mentions`: **لا قيمة ثالثة** — لا في القائمة ولا في التخزين. وإرجاع
 * `mentions` هو الطرف الآمن: لا يوسّع ما يراه البوت. */
export function groupModeFrom(raw: string | null): 'mentions' | 'all' {
  return raw === 'all' ? 'all' : 'mentions';
}

/** **نوع إخراج ملفّات مجلد المراقبة** — `watch_out_kind` في الرست.
 *
 *  كان **بلا سطح**: `collectSettings` كان يرسل `'auto'` **ثابتة**، و
 *  `watch_service.rs:519-525` يقرأه فيقرّر `OutKind` لكل ملف يراقبه (`audio`
 *  ⇒ MP3، و`auto`/`video` ⇒ فيديو مع سقوط ذكيّ إلى mp3 للصوتيّ)، وهو أيضاً في
 *  `fingerprint` (‏`watch_service.rs:468`) فتغييره **يُعيد تشغيل خيط المراقبة**.
 *  ⇒ فله **أثر حقيقي**، وقياس الجولة أثبته، فأُضيف له سطح في تبويب «المراقبة».
 *
 *  والتطبيع هنا **مصدر وحيد** (كنمط `groupModeFrom` و`clampConcurrentJobs`):
 *  القائمة والخزن والمرسَل تمرّ منه، فقيمة غريبة في `settings.json` أو في
 *  التخزين لا تُنتج قيمة ثالثة. والمجهول يُردّ إلى `auto` — وهو **الافتراضيّ
 *  الذي كان يعمل به التطبيق فعلاً**، فلا يتغيّر سلوك مستخدم قديم. */
export function watchOutKindFrom(raw: string | null): 'auto' | 'video' | 'audio' {
  return raw === 'video' || raw === 'audio' ? raw : 'auto';
}

let settingsSyncTimer: number | undefined;
/** Hook filled by wireWatchSettings so external settings changes can repaint. */
let refreshWatchUi: (() => void) | null = null;

/** يسجّل wireWatchSettings خطّافه هنا (كما كان يكتب المتغيّر نفسه). */
export function setRefreshWatchUi(fn: () => void): void {
  refreshWatchUi = fn;
}

/** ينادي الخطّاف إن كان مسجّلاً — نفس `refreshWatchUi?.()` السابق بالحرف. */
export function notifyWatchUiChanged(): void {
  refreshWatchUi?.();
}
export function collectSettings(): RustSettings {
  return {
    lang: currentLang(),
    cuda: localStorage.getItem('hl.cuda') === '1',
    notify: localStorage.getItem('hl.notify') === '1',
    // (`preview` و`preview_seconds` حُذفا مع «المعاينة السريعة» — جولة settings2
    // الرابعة: حُذف الحقلان من `Settings` في الرست أيضاً، فلا يُرسل ما لا يقبله.)
    keep_instrumental: localStorage.getItem('hl.keep_inst') === '1',
    bridge_enabled: localStorage.getItem('hl.bridge') !== '0',
    bridge_auto_asked: bridgeAutoAsked,
    bridge_hint_dismissed: localStorage.getItem('hl.bridge_hint_dismissed') === '1',
    // Sprint T1: Telegram bot (token + pairing live in Rust settings too).
    telegram_enabled: localStorage.getItem('hl.tg') === '1',
    // Secrets are NOT kept in localStorage (a second plaintext copy at rest,
    // which also defeated sealing them in settings.json). `null` ⇒ the backend
    // keeps its stored value; send only when the user explicitly edited the field
    // so an unrelated pushSettings() never overwrites an auto-rotated managed token.
    telegram_token: tgTokenDirty ? tgToken : null,
    telegram_user_id: localStorage.getItem('hl.tg_owner') || '',
    telegram_audio_only: localStorage.getItem('hl.tg_audio') === '1',
    // م٥: هوية البوت (اسم HaramLite وصورته) — بنمط `ytdlp_auto_update` أعلاه:
    // مفعّل افتراضياً للمستخدمين الجدد، مع حفظ الإطفاء الصريح (`'0'`).
    telegram_bot_identity: localStorage.getItem('hl.tg_identity') !== '0',
    // م٤: مفتاح التخزين `hl.tg_group_mode` — مطبَّع عبر `groupModeFrom`،
    // فقيمة غير معروفة تُرسل `mentions` لا تمرّ كما هي إلى الخلف.
    telegram_group_mode: groupModeFrom(localStorage.getItem('hl.tg_group_mode')),
    telegram_local_url: localStorage.getItem('hl.tg_local') || '',
    telegram_api_id: localStorage.getItem('hl.tg_api_id') || '',
    telegram_api_hash: tgApiHashDirty ? tgApiHash : null,
    telegram_managed: tgManaged,
    telegram_managed_bot_id: tgManagedBotId,
    telegram_rotate_token: null,
    log_open: logOpenState(),
    // Defaults to ON: a missing key must not silently stop the 24h yt-dlp
    // update, which is what keeps downloads working when a site changes.
    ytdlp_auto_update: localStorage.getItem('hl.ytdlp_auto') !== '0',
    // 1.10: the only field with no localStorage copy — the module mirror above
    // keeps unrelated pushes from resetting it to false via #[serde(default)].
    autostart_asked: autostartAsked,
    watch_enabled: localStorage.getItem('hl.watch') === '1',
    watch_path: localStorage.getItem('hl.watch_path') || null,
    watch_mode: localStorage.getItem('hl.watch_mode') || 'song',
    // كان `'auto'` ثابتة (حقل بلا سطح) — صار من سطحه في تبويب «المراقبة»،
    // والقيمة تمرّ بـ`watchOutKindFrom` فلا يدخل التخزين قيمة ثالثة.
    watch_out_kind: watchOutKindFrom(localStorage.getItem('hl.watch_kind')),
    watch_max_size_mb: Number(localStorage.getItem('hl.watch_max_mb')) || 2048,
    watch_rescan_secs: Number(localStorage.getItem('hl.watch_rescan')) || 60,
    // م١: سقف الفصول المتزامنة (1..=2). الافتراضي 1 = الطرف الآمن (فصلان
    // بلغا ذروة 7947 من 8192 م.ب: هامش 245 م.ب)، و2 اختيار صريح. والقصّ هنا
    // **مطبَّع** لا متروك للخلف: قيمة دخيلة (`'9'`) تُردّ إلى 1 فلا تصل قيمة
    // تخالف ما تعرضه القائمة (`clampConcurrentJobs` فوق).
    max_concurrent_jobs: clampConcurrentJobs(Number(localStorage.getItem('hl.max_jobs'))),
  };
}
/* ── ج2 (0.3.0) — تأكيد عنوان خادم تيليجرام عند الحفظ (مرآة الواجهة) ────────
 * المرآة الواجهية لبوابة الرست: `telegram_local_url_gate` (telegram.rs) تُحكَم
 * عند **تغيّر** العنوان فقط، و`set_settings` يقرأ `telegram_local_url_confirmed`
 * من الحمولة الخام قبل استهلاكها. فقبل الدفع من هنا:
 *   • عنوان غير فارغ يخالف آخر قيمة مؤكَّدة (`tgLocalConfirmed`) ⇒
 *     `window.confirm` برسالة لغة القارئ — loopback تحذيراً، وخارجيّ تحذيراً
 *     أقوى (تصنيف مطابق لبوابة الرست: المخطط على الخام، والمضيف بلا منفذ،
 *     وIPv6 من الأقواس).
 *   • التأكيد ⇒ الحمولة تحمل `telegram_local_url_confirmed: true` وتُسجَّل
 *     القيمة في المرآة.
 *   • الرفض (وأي حوارٍ مكتوم/فاشل — كل قيمة غير صادقة) ⇒ التخزين يعود إلى آخر
 *     قيمة مؤكَّدة (قد تكون فارغة) والدفع يُعاد بها بلا حوارٍ ثانية (المرتَّدة
 *     لا تخالف المرآة)، والحقل يعكسها عبر حدث `hl:tg-local-restored` في
 *     `integration.ts` — فلا حفظاً ولا توكن يُرسل إلى العنوان المرفوض.
 * المقارنة على **الخام المُقصوص** بعينها ما تقارن به بوابة الرست
 * (`new_local != old_local` بعد trim) — فلا يفوت تغييرٌ تطلبه البوابة ولا
 * حوارٌ زائد على قيمة لم تتغيّر. والمرآة تُبذر من حقيقة الخلف في
 * `seedSettings` (نمط `autostartAsked`): ما في settings.json ما كان ليُحفَظ
 * إلا عبر البوابة — فارغاً أو مؤكَّداً. */
let tgLocalConfirmed = '';

/** العنوان المطبَّع كما تبنيه بوابة الرست قبل فحص المخطط والمضيف — للعرض
 *  والتصنيف (المخزَّن نفسه يبقى الخام المُقصوص كما تحفظه بوابة الرست). */
function tgLocalNormalized(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  return trimmed.includes('://')
    ? trimmed.replace(/\/+$/, '')
    : 'http://' + trimmed.replace(/\/+$/, '');
}

/** هل العنوان loopback؟ — مطابقة لـ`local_url_host` + `is_loopback_host` في
 *  telegram.rs: المخطط على الخام (وإلا فـ`ftp://…` تُطبَّع `http://ftp://…`
 *  فيضيع مخططها)، والمنفذ يُقصّ، وIPv6 من الأقواس (وإلا فـ`[::1]:8081` ليست
 *  loopback)، والمضيف بلا حسّ حالة الأحرف. */
function tgLocalIsLoopback(url: string): boolean {
  const at = url.indexOf('://');
  if (at < 0) return false;
  const scheme = url.slice(0, at);
  if (scheme !== 'http' && scheme !== 'https') return false;
  const hostport = (url.slice(at + 3).split(/[/?#]/)[0] ?? '').replace(/\.+$/, '');
  const host = hostport.startsWith('[')
    ? (hostport.slice(1).split(']')[0] ?? '')
    : (hostport.split(':')[0] ?? '');
  const lower = host.toLowerCase();
  return host !== '' && (lower === 'localhost' || lower.startsWith('127.') || lower === '::1');
}

export function pushSettings(): void {
  if (settingsSyncTimer) window.clearTimeout(settingsSyncTimer);
  settingsSyncTimer = window.setTimeout(() => {
    void pushSettingsNow();
  }, 300);
}

/** `F-P1-32`: إفراغ مؤقّت التزامن فوراً ودياً قبل تغيير اللغة وإعادة التحميل. */
export function flushPendingSettings(): Promise<void> {
  if (settingsSyncTimer) {
    window.clearTimeout(settingsSyncTimer);
    settingsSyncTimer = undefined;
  }
  return pushSettingsNow();
}

function pushSettingsNow(): Promise<void> {
  const value = collectSettings();
  const raw = String(value.telegram_local_url ?? '').trim();
  const prevConfirmed = tgLocalConfirmed;
  const needsConfirm = Boolean(raw && raw !== tgLocalConfirmed);
  const localChanged = needsConfirm || (raw === '' && prevConfirmed !== '');
  if (raw && raw !== tgLocalConfirmed) {
    const url = tgLocalNormalized(raw);
    const key = tgLocalIsLoopback(url)
      ? 'tg_local_confirm_loopback'
      : 'tg_local_confirm_external';
    let ok = false;
    try {
      ok = window.confirm(t(key, { url })) === true;
    } catch {
      ok = false; // حوار فاشل ⇒ حفظ محجوب
    }
    if (!ok) {
      localStorage.setItem('hl.tg_local', tgLocalConfirmed);
      window.dispatchEvent(new CustomEvent('hl:tg-local-restored'));
      pushSettings();
      return Promise.resolve();
    }
    value.telegram_local_url_confirmed = true;
  } else if (raw === '' && tgLocalConfirmed !== '') {
    value.telegram_local_url_confirmed = true;
  }
  const sentToken = value.telegram_token;
  const sentApiHash = value.telegram_api_hash;
  return invoke('set_settings', { value })
    .then(() => {
      if (sentToken !== null && tgToken === sentToken) tgTokenDirty = false;
      if (sentApiHash !== null && tgApiHash === sentApiHash) tgApiHashDirty = false;
      if (needsConfirm) tgLocalConfirmed = raw;
      else if (raw === '') tgLocalConfirmed = '';
    })
    .catch((e) => {
      if (localChanged) {
        localStorage.setItem('hl.tg_local', prevConfirmed);
        window.dispatchEvent(new CustomEvent('hl:tg-local-restored'));
      }
      showToast(errText(e));
      console.error('set_settings failed', e);
    });
}

/** One-time seed: Rust settings → localStorage (fresh installs / migration). */
export async function seedSettings(): Promise<void> {
  try {
    const s = await invoke<RustSettings>('get_settings');
    if (!s || typeof s !== 'object') return;
    // 1.10: seed the autostart_asked mirror from backend truth (Rust-only field).
    if (typeof s.autostart_asked === 'boolean') autostartAsked = s.autostart_asked;
    if (typeof s.bridge_auto_asked === 'boolean') bridgeAutoAsked = s.bridge_auto_asked;
    if (typeof s.telegram_managed === 'boolean') tgManaged = s.telegram_managed;
    if (typeof s.telegram_managed_bot_id === 'string') tgManagedBotId = s.telegram_managed_bot_id;
    if (typeof s.has_telegram_token === 'boolean') hasTgToken = s.has_telegram_token;
    else if (typeof s.telegram_token === 'string') hasTgToken = s.telegram_token.trim().length > 0;
    if (typeof s.has_telegram_api_hash === 'boolean') hasTgApiHash = s.has_telegram_api_hash;
    else if (typeof s.telegram_api_hash === 'string') hasTgApiHash = s.telegram_api_hash.trim().length > 0;
    // ج2: بذرة مرآة آخر قيمة مؤكَّدة من حقيقة الخلف — نمط `autostartAsked`:
    // ما في settings.json ما كان ليُحفَظ إلا عبر البوابة، فهي «آخر قيمة
    // مؤكَّدة» وكل حفظٍ عَرَضيٍّ بعدها يمرّ بلا حوارٍ زائد (البوابة الرستية
    // نفسها لا تُحكَم إلا عند التغيّر).
    if (typeof s.telegram_local_url === 'string') {
      tgLocalConfirmed = s.telegram_local_url.trim();
    }
    const bools: [keyof RustSettings, string][] = [
      ['cuda', 'hl.cuda'], ['notify', 'hl.notify'],
      ['keep_instrumental', 'hl.keep_inst'], ['watch_enabled', 'hl.watch'],
      ['bridge_enabled', 'hl.bridge'], ['bridge_hint_dismissed', 'hl.bridge_hint_dismissed'],
      ['telegram_enabled', 'hl.tg'], ['telegram_audio_only', 'hl.tg_audio'],
      ['telegram_bot_identity', 'hl.tg_identity'],
    ];
    for (const [k, ls] of bools) {
      if (localStorage.getItem(ls) === null && s[k] !== undefined) {
        localStorage.setItem(ls, s[k] ? '1' : '0');
      }
    }
    if (typeof s.bridge_enabled === 'boolean') {
      localStorage.setItem('hl.bridge', s.bridge_enabled ? '1' : '0');
    }
    const strs: [keyof RustSettings, string][] = [
      ['watch_mode', 'hl.watch_mode'], ['lang', 'hl.lang'],
      ['telegram_user_id', 'hl.tg_owner'],
      ['telegram_local_url', 'hl.tg_local'], ['telegram_api_id', 'hl.tg_api_id'],
    ];
    for (const [k, ls] of strs) {
      if (localStorage.getItem(ls) === null && typeof s[k] === 'string') {
        localStorage.setItem(ls, s[k] as string);
      }
    }
    // نوع إخراج المراقبة: بذرة **مطبَّعة** لا منسوخة (كنمط وضع المجموعة أدناه)،
    // فقيمة غريبة في settings.json لا تُدخل قيمة ثالثة إلى التخزين.
    if (localStorage.getItem('hl.watch_kind') === null && typeof s.watch_out_kind === 'string') {
      localStorage.setItem('hl.watch_kind', watchOutKindFrom(s.watch_out_kind));
    }
    // م٤: بذرة وضوح رسائل المجموعة — **مطبَّعة** لا منسوخة: قيمة الخلف
    // (`telegram_group_mode`) تمرّ بـ`groupModeFrom` أيضاً، فقيمة غريبة في
    // settings.json لا تُدخل قيمة ثالثة إلى localStorage.
    if (localStorage.getItem('hl.tg_group_mode') === null && typeof s.telegram_group_mode === 'string') {
      localStorage.setItem('hl.tg_group_mode', groupModeFrom(s.telegram_group_mode));
    }
    const nums: [keyof RustSettings, string][] = [
      ['watch_max_size_mb', 'hl.watch_max_mb'],
      ['watch_rescan_secs', 'hl.watch_rescan'],
      ['max_concurrent_jobs', 'hl.max_jobs'],
    ];
    for (const [k, ls] of nums) {
      if (localStorage.getItem(ls) === null && typeof s[k] === 'number') {
        localStorage.setItem(ls, String(s[k]));
      }
    }
    if (localStorage.getItem('hl.watch_path') === null && typeof s.watch_path === 'string') {
      localStorage.setItem('hl.watch_path', s.watch_path as string);
    }
  } catch {
    /* browser dev / backend unavailable */
  }
}
