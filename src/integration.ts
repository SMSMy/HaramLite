/* ── التكامل الخارجي: الوظائف الخارجية، تيليجرام، المتصفح، التشغيل مع ويندوز ─
 * نُقل من src/main.ts كما هو حرفياً، وهو وحدة واحدة لأن هذه الأسطح تشترك في
 * نفس الواجهة ونفس الأحداث:
 *   - تغذية الوظائف الخارجية: ExtKind/extJobs/extSig وrenderExtJobs()
 *     وwireExtJobs() (أحداث bridge-* وwatch-* و**telegram-jobs** — م٣)
 *   - تيليجرام: wireTelegram() (بما فيها حذف النسختين القديمتين من
 *     localStorage وإدارة رمز الاقتران)
 *   - المتصفح: wireBridge() وBridgeExt/renderBridgeExt()/refreshBridgeExt()
 *   - التشغيل مع ويندوز: refreshAutostart/applyAutostart/wireAutostart/
 *     enableAutostartOnce (طلب المالك 2026-11-24/١١ — تفعيل صامت مرة واحدة
 *     لا نافذة سؤال؛ النافذة وأسلاكها حُذفت)
 * لم يتغيّر أي معرّف DOM (#ext-*، #tg-*، #bridge-*، #setting-autostart،
 * #autostart-overlay/-yes/-no) ولا أي أمر (`get_settings`، `set_settings`،
 * `autostart_status`، `set_autostart`، `bridge_status`، `tg_*`، `push_log`)
 * ولا مفتاح localStorage (hl.tg*، hl.bridge، hl.watch_*)، ولا حُذف أي سطر من
 * كود حذف الأسرار القديمة. الوحيد المضاف: `export` على ما تناديه main.ts.
 */

import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import { currentLang, errText, t } from './i18n';
import {
  hasStoredTelegramToken,
  isTelegramApiHashDirty,
  isTelegramTokenDirty,
  pushSettings,
  setAutostartAsked,
  setBridgeAutoAsked,
  setHasTelegramSecrets,
  setTelegramApiHash,
  setTelegramManaged,
  setTelegramToken,
} from './settings';
import { parseProgressPayload, playDing, safeOpenExternalUrl, safePushLog, showToast, trapFocus } from './util';
import * as session from './session';
import {
  TELEGRAM_MAX_ROWS,
  applyTelegramSnapshot,
  expireTelegramRows,
  nextTelegramExpiry,
  telegramSignature,
  visibleTelegramRows,
} from './telegramJobs';
import type { TelegramRow } from './telegramJobs';
import type { RustSettings } from './settings';

/* ── unified external-jobs feed (functional gap: invisible externals) ───
 * م٣: `telegram` أُضيف إلى الوسوم — شكوى المالك أن القائمة كانت «لإضافة
 * المتصفح فقط» ومهامّ البوت (وقائمة انتظارها) غائبة عنها كلياً. */
type ExtKind = 'bridge' | 'watch' | 'telegram';
interface ExtRow { kind: ExtKind; name: string; detail: string; pct: number | null }
const extJobs = new Map<string, ExtRow>();
let extSig = '';

/* ── مهامّ تلغرام: لقطة `telegram-jobs` ⇒ صفوف ⇒ إزالة بعد مهلة ──────────
 * المنطق كله في `src/telegramJobs.ts` (نقيّ ومُختبَر)، وهنا الحالة والمؤقّت
 * والرسم فقط. والحدث **لقطة كاملة** عند كل تغيّر حالة فعلي. */
let tgRows: TelegramRow[] = [];
let tgExpiry: number | undefined;

/** يطبّق لقطة على صفوف تلغرام ثم يعيد الرسم.
 *  حمولة غير مقروءة ⇒ الحالة السابقة كما هي: لا يُفرَّغ القسم ولا تُدَّعى
 *  «لا مهامّ» (والفرق بين «لا أعرف» و«لا شيء» هو نفس الفرق الذي يحرسه
 *  `fetchActiveJobs` في `src/jobs.ts`). */
function applyTelegramJobs(payload: unknown): void {
  const next = applyTelegramSnapshot(tgRows, payload, Date.now());
  if (next === tgRows) return; // لا تغيير ⇒ لا رسم
  tgRows = next;
  armTelegramExpiry();
  renderExtJobs();
}

/** مؤقّت واحد لأقرب انتهاء صلاحية: الصفّ المنتهي يُعرض بنتيجته ثم **يُزال** —
 *  فلا صفوف عالقة على الشاشة، ولا مؤقّت لكل صفّ (يتراكم مع كل لقطة). */
function armTelegramExpiry(): void {
  if (tgExpiry !== undefined) { window.clearTimeout(tgExpiry); tgExpiry = undefined; }
  const at = nextTelegramExpiry(tgRows);
  if (at === null) return;
  tgExpiry = window.setTimeout(() => {
    tgExpiry = undefined;
    tgRows = expireTelegramRows(tgRows, Date.now());
    renderExtJobs();
    armTelegramExpiry();
  }, Math.max(0, at - Date.now()));
}

export function renderExtJobs(): void {
  const list = document.getElementById('ext-list');
  if (!list) return;
  const telegram = visibleTelegramRows(tgRows, TELEGRAM_MAX_ROWS);
  const sig = [...extJobs.values()]
    .map((j) => `${j.kind}|${j.name}|${j.detail}|${j.pct === null ? '-' : Math.round(j.pct * 100)}`)
    .join('~') + `#${telegram.hidden}|${telegramSignature(telegram.shown)}`;
  if (sig === extSig) return; // progress ticks at high frequency — skip no-ops
  extSig = sig;
  list.replaceChildren();
  if (!extJobs.size && !telegram.shown.length) {
    const s = document.createElement('span');
    s.id = 'ext-empty';
    s.className = 'font-label-sm text-label-sm text-on-surface-variant opacity-80';
    s.textContent = t('ext_empty');
    list.appendChild(s);
    return;
  }
  for (const job of extJobs.values()) {
    const row = document.createElement('div');
    row.className = 'bg-coal-surface/40 border border-border-muted rounded p-stack-sm flex flex-col gap-unit';
    row.dataset.extKind = job.kind;
    const top = document.createElement('div');
    top.className = 'flex justify-between items-center gap-unit';
    const name = document.createElement('span');
    name.className = 'font-label-sm text-label-sm text-cream-text truncate flex-1';
    name.dir = 'ltr';
    name.textContent = `${job.kind === 'bridge' ? '🌐' : '📁'} ${job.name}`;
    const cancel = document.createElement('button');
    cancel.className = 'text-error hover:text-red-400 p-1 flex-shrink-0 font-label-sm text-label-sm';
    cancel.title = t('ext_cancel');
    cancel.textContent = '⏹';
    cancel.addEventListener('click', () => {
      invoke(job.kind === 'bridge' ? 'cancel_bridge_job' : 'cancel_watch_file')
        .catch((e) => console.error('ext cancel failed', e));
    });
    top.append(name, cancel);
    row.appendChild(top);
    if (job.pct !== null) {
      const wrap = document.createElement('div');
      wrap.className = 'h-1.5 bg-border-muted rounded-full overflow-hidden';
      const bar = document.createElement('div');
      bar.className = 'h-full bg-clay-accent rounded-full';
      bar.style.inlineSize = `${Math.round(job.pct * 100)}%`;
      wrap.appendChild(bar);
      row.appendChild(wrap);
    }
    const detail = document.createElement('span');
    detail.className = 'font-label-sm text-label-sm text-on-surface-variant';
    detail.textContent = job.detail;
    row.appendChild(detail);
    list.appendChild(row);
  }
  /* صفوف تلغرام (م٣): الاسم = مُرسِل الملف · الملف بلا مسار · والتفصيل من
   * الحالة. ولا زرّ إلغاء هنا: العقد لا يحمل أمر إلغاء لمهمّة بعينها (إلغاء
   * مهامّ المحادثة أمرٌ في البوت نفسه — `/kill`)، فزرٌّ بلا أمر أصدقُ غياباً. */
  for (const row of telegram.shown) {
    const el = document.createElement('div');
    el.className = 'bg-coal-surface/40 border border-border-muted rounded p-stack-sm flex flex-col gap-unit';
    el.dataset.extKind = 'telegram';
    el.dataset.extKey = row.key;
    const top = document.createElement('div');
    top.className = 'flex justify-between items-center gap-unit';
    const name = document.createElement('span');
    name.className = 'ext-name font-label-sm text-label-sm text-cream-text truncate flex-1';
    name.dir = 'ltr';
    name.textContent = `✈️ ${row.name}`;
    top.appendChild(name);
    el.appendChild(top);
    if (row.file) {
      const file = document.createElement('span');
      file.className = 'ext-tg-file font-label-sm text-label-sm text-on-surface-variant opacity-80 truncate';
      file.dir = 'ltr';
      file.textContent = row.file; // بِتّاً بلا مسار: العقد يمنع المسار الكامل
      el.appendChild(file);
    }
    if (row.pct !== null) {
      const wrap = document.createElement('div');
      wrap.className = 'h-1.5 bg-border-muted rounded-full overflow-hidden';
      const bar = document.createElement('div');
      bar.className = 'h-full bg-clay-accent rounded-full';
      bar.style.inlineSize = `${row.pct}%`;
      wrap.appendChild(bar);
      el.appendChild(wrap);
    }
    const detail = document.createElement('span');
    detail.className = 'ext-detail font-label-sm text-label-sm text-on-surface-variant';
    detail.textContent = t(row.detailKey, row.vars);
    el.appendChild(detail);
    list.appendChild(el);
  }
  if (telegram.hidden > 0) {
    const more = document.createElement('span');
    more.id = 'ext-more';
    more.className = 'font-label-sm text-label-sm text-on-surface-variant opacity-80';
    more.textContent = t('ext_more', { n: telegram.hidden });
    list.appendChild(more);
  }
}
export function wireExtJobs(): void {
  void listen<{ name: string; queue?: number }>('bridge-start', (ev) => {
    extJobs.set(`bridge:${ev.payload.name}`, {
      kind: 'bridge', name: ev.payload.name,
      detail: `${t('ext_bridge_detail')}${ev.payload.queue ? t('ext_bridge_queued', { n: ev.payload.queue }) : ''}`,
      pct: null,
    });
    renderExtJobs();
  }).catch(() => {});
  void listen<{ name: string }>('bridge-done', () => {
    for (const key of [...extJobs.keys()]) {
      if (key.startsWith('bridge:')) extJobs.delete(key);
    }
    renderExtJobs();
  }).catch(() => {});
  // Global progress bars also move during bridge jobs — mirror them unless a
  // GUI job owns the bar right now (avoids cross-talk on overlap).
  void listen<unknown>('dl-progress', (ev) => {
    const p = parseProgressPayload(ev?.payload);
    if (!p || p.pct === null) return;
    if (!(p.source === 'bridge' || (p.source === null && !session.getSingleRunning() && !session.getBatchRunning()))) return;
    for (const job of extJobs.values()) {
      if (job.kind === 'bridge' && (job.pct === null || job.pct <= 0.2)) job.pct = p.pct * 0.2;
    }
    renderExtJobs();
  }).catch(() => {});
  void listen<unknown>('sep-progress', (ev) => {
    const p = parseProgressPayload(ev?.payload);
    if (!p || p.pct === null) return;
    if (!(p.source === 'bridge' || (p.source === null && !session.getSingleRunning() && !session.getBatchRunning()))) return;
    for (const job of extJobs.values()) {
      if (job.kind === 'bridge') job.pct = 0.2 + p.pct * 0.8;
    }
    renderExtJobs();
  }).catch(() => {});
  void listen<{ path: string }>('watch-start', (ev) => {
    extJobs.set(`watch:${ev.payload.path}`, {
      kind: 'watch', name: ev.payload.path, detail: t('ext_watch_detail'), pct: 0,
    });
    renderExtJobs();
  }).catch(() => {});
  void listen<{ path: string; pct: number }>('watch-progress', (ev) => {
    const job = extJobs.get(`watch:${ev.payload.path}`);
    if (job) {
      job.pct = ev.payload.pct;
      job.detail = t('ext_watch_detail');
      renderExtJobs();
    }
  }).catch(() => {});
  void listen<{ path: string }>('watch-done', (ev) => {
    extJobs.delete(`watch:${ev.payload.path}`);
    renderExtJobs();
  }).catch(() => {});
  // م٣: مهامّ بوت تلغرام — لقطة كاملة عند كل تغيّر حالة (`TelegramJob[]`).
  // ولا يُشترط نجاح التسجيل لعرض ما سبق: فشل `listen` (بناء محمول بلا IPC)
  // يُسجَّل ولا يُسقط شيئاً، والقسم يبقى كما هو بلا ادّعاء «لا مهامّ».
  void listen<unknown>('telegram-jobs', (ev) => { applyTelegramJobs(ev?.payload); })
    .catch((e) => console.error('telegram-jobs listener failed', e));
  renderExtJobs();
}

/* ── browser integration (Sprint E3: persistent checkbox) ───────────── */
/* ── Telegram bot (Sprint T1) ───────────────────────────────────────── */
/** م٥: هوية البوت كما تُرسلها النواة (`telegram.rs` · `identity_payload`).
 *
 *  والأسماء **دقيقة لا مترادفة** (وهو ما فصلته النواة بعد عطلين مقيسين):
 *  • `applied` = **ما فعلناه** (راية القرص) — لا «الاسم مطابق الآن»؛
 *  • `name` = الاسم **الحيّ** كما قاله الخادم (أو الهدف إن طبّقنا، وإلا السابق)؛
 *  • `target_name` = ما تُطبِّقه الضغطة («HaramLite») — مفصولاً عن الحيّ؛
 *  • `matches` = هل الحيّ = الهدف؟ و**`null` = لم تُقابَل بعد** (لا «لا» — والفرق
 *    مهمّ: `null` لا يعني اختلافاً)؛
 *  • `verified_secs_ago` = عمر المقابلة (`null` = لا مقابلة)؛
 *  • `photo_applied` = هل صورتنا مرفوعة — **يفترق عن `applied` عند فشلٍ جزئي**. */
interface TgIdentity {
  applied: boolean;
  photo_applied?: boolean;
  name: string;
  target_name?: string;
  previous_name?: string;
  /** `null` صريحة: لم تُقابَل بعد. (والحقل قد يغيب في ردود أقدم ⇒ `undefined`.) */
  matches?: boolean | null;
  verified_secs_ago?: number | null;
  error?: string;
}
interface TgStatus {
  running: boolean;
  last_error: string;
  last_activity: string;
  processed: number;
  queue: number;
  paired_id: number | null;
  pairing_code_active: boolean;
  /** م٥: هوية البوت — **الواقع** لا نيّة الواجهة. */
  identity?: TgIdentity;
}
/** م٥: عائد `telegram_set_bot_identity` عند النجاح (والفشل `Err` بنصّ عربي).
 *  وصار بنفس حمولة `identity` (النواة تُعيد `identity_payload` في الفرعين). */
type TgIdentityResult = TgIdentity & { changed: boolean; photo_bytes?: number };
/** م٥: عائد `telegram_set_commands` عند النجاح. */
interface TgCommandsResult {
  commands: number;
  scope_chat: number | null;
}
/** م٥: عائد `telegram_stats` — و`known:false` تعني **لا سجلّ بعد**، لا أصفاراً. */
interface TgStats {
  id: number;
  name: string;
  files: number;
  known: boolean;
  bytes: number;
  text: string;
}
interface TgPairCode {
  code: string;
  expires_in_secs: number;
  fails_left: number;
  paired: boolean;
}

/** **حكم الهوية** — دالّة **نقيّة** (حمولة ⟶ حالة عرض) فتُقاس بلا DOM ولا IPC.
 *
 *  الغرض أن يكون للواجهة **حكم واحد** بدل شروط متناثرة، ولأن الفروق هنا دقيقة
 *  ويخطئ فيها العرض بسهولة:
 *   • `applied` رايتنا (ما فعلناه)، و`matches` مقابلة الاسم الحيّ بالهدف؛
 *     فرايةٌ مرفوعة **واسمٌ على الخادم غيره** (أُعيدت التسمية من @BotFather)
 *     ليست «مطبَّقاً» — ولا يجوز أن تُعرض كذلك.
 *   • `applied:false` مع `photo_applied:true` = **تطبيقٌ نصفيّ**: صورتنا مرفوعة
 *     والاسم لم يُضبط. لا نجاح ولا فشل مطلق — ولا يُقال «غير مطبَّق» بلا ذكرها.
 *   • و`matches:null` **ليست `false`**: «لم تُقابَل بعد» ≠ «مختلف».
 *  والترتيب مقصود: المقابلة أوّلاً (لأنها تقول **ما على الخادم الآن**)، ثم
 *  النصف، ثم الحالتان الصريحتان. */
export interface IdentityVerdict {
  state: 'error' | 'mismatch' | 'partial' | 'on' | 'off';
  /** الاسم الحيّ كما قاله الخادم (وقد يكون فارغاً). */
  live: string;
  /** الهدف الذي نريده. */
  target: string;
  /** `false` ⇒ **لا تدّعِ معرفة** (لا يُقرأ `applied` كحكم). */
  known: boolean;
}
export function identityVerdict(id: TgIdentity | null | undefined): IdentityVerdict {
  const target = String(id?.target_name ?? 'HaramLite');
  const live = String(id?.name ?? '');
  if (!id) return { state: 'off', live: '', target, known: false };
  if (id.error) return { state: 'error', live, target, known: false };
  // المقابلة أوّلاً: `false` صريحة تعني «الاسم على الخادم ليس ما نريده»،
  // و`null`/`undefined` تعني «لم تُقابَل» فلا تُبنى عليها أحكام.
  if (id.matches === false) return { state: 'mismatch', live, target, known: true };
  if (!id.applied && id.photo_applied) return { state: 'partial', live, target, known: true };
  return { state: id.applied ? 'on' : 'off', live, target, known: true };
}

/** حجم مقروء — بالوحدات المُعرَّبة ومُترجَمة للقارئ الإنجليزي (`F-P2-29`/`F-P3-03`). */
function humanSize(bytes: number): string {
  const units = [t('size_b'), t('size_kb'), t('size_mb'), t('size_gb'), t('size_tb')];
  if (!Number.isFinite(bytes) || bytes <= 0) return `0 ${units[0]}`;
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i += 1; }
  return i === 0 ? `${Math.round(v)} ${units[i]}` : `${v.toFixed(1)} ${units[i]}`;
}

/** `F-P2-02`: يطبّق حالة السرّ المخزَّن في الخلف دون دسّ نصّ التوكن الخام في DOM. */
function applyRedactedTelegramSecrets(s: RustSettings): void {
  const token = document.getElementById('tg-token') as HTMLInputElement | null;
  const apiHash = document.getElementById('tg-api-hash') as HTMLInputElement | null;
  const hasTok = typeof s.has_telegram_token === 'boolean'
    ? s.has_telegram_token
    : Boolean(s.telegram_token);
  const hasHash = typeof s.has_telegram_api_hash === 'boolean'
    ? s.has_telegram_api_hash
    : Boolean(s.telegram_api_hash);
  setHasTelegramSecrets(hasTok, hasHash);
  if (!isTelegramTokenDirty()) {
    if (token) {
      token.value = '';
      token.placeholder = hasTok ? t('tg_secret_saved_placeholder') : '123456:ABC-DEF…';
    }
    setTelegramToken(null, false);
  }
  if (!isTelegramApiHashDirty()) {
    if (apiHash) {
      apiHash.value = '';
      apiHash.placeholder = hasHash ? t('tg_secret_saved_placeholder') : 'api_hash';
    }
    setTelegramApiHash(null, false);
  }
}

export function wireTelegram(): void {
  const overlay = document.getElementById('tg-overlay');
  const openBtn = document.getElementById('btn-telegram');
  const badge = document.getElementById('tg-badge');
  // The panel is its own window: the settings dropdown is too narrow, and the
  // token field used to sit inside the block its own toggle kept hidden — a
  // dead end the owner hit on the first try (2026-09-11).
  if (!overlay || !openBtn) return;
  const enable = document.getElementById('setting-telegram') as HTMLInputElement | null;
  const token = document.getElementById('tg-token') as HTMLInputElement | null;
  const owner = document.getElementById('tg-owner') as HTMLInputElement | null;
  const audioOnly = document.getElementById('tg-audio-only') as HTMLInputElement | null;
  const localUrl = document.getElementById('tg-local-url') as HTMLInputElement | null;
  const localUrlSave = document.getElementById('tg-local-save') as HTMLButtonElement | null;
  const apiId = document.getElementById('tg-api-id') as HTMLInputElement | null;
  const apiHash = document.getElementById('tg-api-hash') as HTMLInputElement | null;
  const codeEl = document.getElementById('tg-pair-code');
  const statusEl = document.getElementById('tg-status');
  const btnNew = document.getElementById('tg-pair-new');
  const btnCopy = document.getElementById('tg-pair-copy');
  const btnManagedPair = document.getElementById('tg-managed-pair') as HTMLButtonElement | null;
  const btnManagedRotate = document.getElementById('tg-managed-rotate') as HTMLButtonElement | null;
  const qrBox = document.getElementById('tg-managed-qr-box');
  const qrSvgWrap = document.getElementById('tg-managed-qr-svg');
  const qrStatus = document.getElementById('tg-managed-qr-status');
  const qrOpen = document.getElementById('tg-managed-qr-open');
  const qrCancel = document.getElementById('tg-managed-qr-cancel');

  // Seed the non-secret fields from the cache; the settings echo keeps them
  // reconciled after.
  if (owner) owner.value = localStorage.getItem('hl.tg_owner') || '';
  if (localUrl) localUrl.value = localStorage.getItem('hl.tg_local') || '';
  if (apiId) apiId.value = localStorage.getItem('hl.tg_api_id') || '';
  if (audioOnly) audioOnly.checked = localStorage.getItem('hl.tg_audio') === '1';
  if (enable) enable.checked = localStorage.getItem('hl.tg') === '1';

  // The two secrets come from the backend ONCE, into memory and the field —
  // and any copy an older build left in localStorage is deleted here.
  try {
    localStorage.removeItem('hl.tg_token');
    localStorage.removeItem('hl.tg_api_hash');
  } catch { /* storage blocked */ }
  void (async () => {
    try {
      const s = await invoke<RustSettings>('get_settings');
      applyRedactedTelegramSecrets(s);
      const isManaged = Boolean(s.telegram_managed);
      const botId = typeof s.telegram_managed_bot_id === 'string' ? s.telegram_managed_bot_id : '';
      setTelegramManaged(isManaged, botId);
      btnManagedRotate?.classList.toggle('hidden', !isManaged);
    } catch { /* dev/portable builds — backend unavailable */ }
  })();

  const bindText = (key: string, el: HTMLInputElement | null): void => {
    el?.addEventListener('input', () => {
      localStorage.setItem(key, el.value.trim());
      pushSettings();
    });
  };
  // Secrets: memory only, and the value is what the backend stores.
  token?.addEventListener('input', () => {
    setTelegramToken(token.value.trim(), true);
    setTelegramManaged(false, '');
    btnManagedRotate?.classList.add('hidden');
    pushSettings();
  });
  apiHash?.addEventListener('input', () => {
    setTelegramApiHash(apiHash.value.trim(), true);
    pushSettings();
  });
  bindText('hl.tg_owner', owner);
  // F-P2-27: الحفظ عند change (بعد إكمال العنوان) أو زر الحفظ لا مع كل حرف (input).
  const saveLocalUrl = (): void => {
    if (!localUrl) return;
    localStorage.setItem('hl.tg_local', localUrl.value.trim());
    pushSettings();
  };
  localUrl?.addEventListener('change', saveLocalUrl);
  localUrlSave?.addEventListener('click', saveLocalUrl);
  bindText('hl.tg_api_id', apiId);
  // ج2: بعد رفض حوار تأكيد العنوان الخارجي يعيد settings.ts التخزين إلى آخر
  // قيمة مؤكَّدة (قد تكون فارغة) — والحقل هنا يعكس المحفوظ فعلاً فلا يعرض
  // عنواناً رُفض حفظه (المعروض = المُرسَل = المُنفَّذ).
  window.addEventListener('hl:tg-local-restored', () => {
    if (localUrl) localUrl.value = localStorage.getItem('hl.tg_local') || '';
  });

  audioOnly?.addEventListener('change', () => {
    localStorage.setItem('hl.tg_audio', audioOnly.checked ? '1' : '0');
    pushSettings();
  });

  let onIdentityStatus: ((st: TgStatus) => void) | null = null;
  wireBotIdentity();

  /** م٥: هوية البوت — **المربّع يعكس الواقع بعد الربط والنيّة قبله**.
   *
   *  و`applied` مصدره `telegram_status().identity.applied` (واقعٌ من القرص في
   *  الخلف: `refresh_identity_status` تقرأ ملف الحالة)، والنتيجة الصريحة من
   *  `telegram_set_bot_identity`. قبل ربط أي بوت أو إدخال توكن يعكس المربع
   *  تفضيل المستخدم المحفوظ (`hl.tg_identity !== '0'`) مع بيان أنه سيُطبّق عند الربط،
   *  وبعد الربط يعرض الواقع المقاس وحده (`applied`/`mismatch`/`partial`). */
  function wireBotIdentity(): void {
    const box = document.getElementById('tg-bot-identity') as HTMLInputElement | null;
    const note = document.getElementById('tg-identity-note');
    const cmdBtn = document.getElementById('tg-set-commands');
    const cmdNote = document.getElementById('tg-commands-note');
    const statsBtn = document.getElementById('tg-stats');
    const statsBody = document.getElementById('tg-stats-body');
    if (!box) return;

    let botLinked = false;
    const isBotLinked = (st: TgStatus): boolean =>
      Boolean(st.running || st.paired_id || token?.value.trim() || hasStoredTelegramToken());

    const setNote = (text: string, isError = false): void => {
      if (!note) return;
      note.textContent = text;
      note.className = isError
        ? 'font-label-sm text-label-sm text-error leading-relaxed'
        : 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed';
    };
    /** يعرض حمولة الهوية بحكم `identityVerdict` — **موضع واحد** لكل الحالات.
     *  والمربّع يتبع `applied` (ما فعلناه) في كل الحالات إلا «المختلف»
     *  و«المجهول»: فيهما يتبع **الحيّ** لأن الراية وحدها قد تكذب. */
    const renderIdentity = (id: TgIdentity | null | undefined, linked = botLinked): void => {
      const v = identityVerdict(id);
      switch (v.state) {
        case 'error':
          box.checked = !!id?.applied;
          setNote(t('tg_identity_failed', { err: errText(id).slice(0, 120) }), true);
          return;
        case 'mismatch':
          // الاسم على الخادم ليس هدفنا: **لا ندّعي التطبيق** حتى لو رُفعت رايتنا.
          box.checked = false;
          setNote(t('tg_identity_mismatch', { live: v.live, target: v.target }), true);
          return;
        case 'partial':
          // صورتنا مرفوعة والاسم لم يُضبط ⇒ **لا نجاح ولا فشل مطلق**.
          box.checked = false;
          setNote(t('tg_identity_partial'), true);
          return;
        default:
          if (id?.applied) {
            box.checked = true;
            setNote(t('tg_identity_on', { name: v.live }));
          } else if (!linked) {
            const want = localStorage.getItem('hl.tg_identity') !== '0';
            box.checked = want;
            setNote(want ? t('tg_identity_pending') : t('tg_identity_off'));
          } else {
            box.checked = false;
            setNote(t('tg_identity_off'));
          }
      }
    };

    onIdentityStatus = (st) => {
      botLinked = isBotLinked(st);
      renderIdentity(st.identity, botLinked);
    };

    // الواقع عند التركيب — من قراءة الخلف وحدها، أو النيّة المحفوظة قبل ربط أي بوت.
    void (async () => {
      try {
        const st = await invoke<TgStatus>('telegram_status');
        botLinked = isBotLinked(st);
        renderIdentity(st.identity, botLinked);
      } catch {
        // لا قراءة ⇒ لا ادّعاء: المربّع مُعطَّل حتى تُعرف الحقيقة.
        box.checked = false;
        box.disabled = true;
        setNote(t('tg_identity_unknown'), true);
      }
    })();

    box.addEventListener('change', () => {
      const want = box.checked; // ما أراده المستخدم الآن
      const before = !want;     // ما كان عليه قبل الضغطة (للعودة عند الفشل)
      const linkedNow = botLinked || Boolean(token?.value.trim() || hasStoredTelegramToken());
      if (!linkedNow) {
        localStorage.setItem('hl.tg_identity', want ? '1' : '0');
        pushSettings();
        setNote(want ? t('tg_identity_pending') : t('tg_identity_off'));
        return;
      }
      box.disabled = true;
      setNote(t('tg_identity_working'));
      void (async () => {
        try {
          const r = await invoke<TgIdentityResult>('telegram_set_bot_identity', { enabled: want });
          localStorage.setItem('hl.tg_identity', r.applied ? '1' : '0');
          pushSettings();
          // **والحكم للواقع**: الحمولة من الخلف، و`identityVerdict` تحكمها.
          renderIdentity(r, true);
        } catch (e) {
          // تفاؤل كاذب ممنوع: يُعاد المربّع إلى حالته السابقة ويُعلن السبب.
          box.checked = before;
          setNote(t('tg_identity_failed', { err: errText(e).slice(0, 120) }), true);
        } finally {
          box.disabled = false;
        }
      })();
    });

    cmdBtn?.addEventListener('click', () => {
      if (cmdNote) { cmdNote.textContent = t('tg_identity_working'); cmdNote.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed'; }
      void (async () => {
        try {
          const r = await invoke<TgCommandsResult>('telegram_set_commands');
          if (cmdNote) {
            cmdNote.textContent = t('tg_commands_ok', { n: Number(r.commands ?? 0) });
            cmdNote.className = 'font-label-sm text-label-sm text-tertiary leading-relaxed';
          }
        } catch (e) {
          if (cmdNote) {
            cmdNote.textContent = t('tg_commands_failed', { err: errText(e).slice(0, 120) });
            cmdNote.className = 'font-label-sm text-label-sm text-error leading-relaxed';
          }
        }
      })();
    });

    statsBtn?.addEventListener('click', () => {
      if (statsBody) { statsBody.textContent = t('tg_stats_working'); statsBody.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed whitespace-pre-line'; }
      void (async () => {
        try {
          const s = await invoke<TgStats>('telegram_stats');
          if (!statsBody) return;
          // `known:false` ⇒ **لا أصفار مُختلقة**: نصّ صادق بأن لا سجلّ بعد.
          // (و«0 ملف · 0 بايت» كانت ستُقرأ قياساً — وهي صنف «سطح يدّعي حالة».)
          statsBody.textContent = s.known
            ? t('tg_stats_body', {
                name: String(s.name || '').trim() || t('tg_stats_no_name'),
                id: String(s.id),
                files: String(s.files),
                size: humanSize(Number(s.bytes) || 0),
              })
            : t('tg_stats_unknown');
          statsBody.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed whitespace-pre-line';
        } catch {
          if (statsBody) {
            statsBody.textContent = t('tg_stats_failed');
            statsBody.className = 'font-label-sm text-label-sm text-error leading-relaxed whitespace-pre-line';
          }
        }
      })();
    });
  }

  let lastCode = '';
  async function refresh(withCode: boolean): Promise<void> {
    try {
      const st = await invoke<TgStatus>('telegram_status');
      onIdentityStatus?.(st);
      if (statusEl) {
        const bits: string[] = [st.running ? t('tg_on') : t('tg_off')];
        bits.push(st.paired_id ? `${t('tg_paired')}: ${st.paired_id}` : t('tg_pairing'));
        if (st.queue) bits.push(`⏳ ${st.queue}`);
        if (st.last_error) bits.push(`⚠ ${String(st.last_error).slice(0, 70)}`);
        statusEl.textContent = bits.join(' · ');
        statusEl.className = st.last_error
          ? 'font-label-sm text-label-sm text-error'
          : 'font-label-sm text-label-sm text-on-surface-variant';
      }
      if (badge) {
        badge.textContent = st.running ? t('tg_on') : t('tg_off');
        badge.className = st.running
          ? 'ms-auto font-label-sm text-label-sm text-tertiary'
          : 'ms-auto font-label-sm text-label-sm text-on-surface-variant';
      }
      if (!codeEl || !withCode) return;
      // Paired: the pairing instructions and the code row are noise — the
      // owner's own request (2026-09-11). The status line already says who.
      const pairRow = document.getElementById('tg-pair-row');
      const pairHint = document.getElementById('tg-pair-hint');
      pairRow?.classList.toggle('hidden', !!st.paired_id);
      pairHint?.classList.toggle('hidden', !!st.paired_id);
      if (st.paired_id) {
        codeEl.textContent = '✓';
        lastCode = '';
        return;
      }
      const pc = await invoke<TgPairCode>('telegram_pairing_code', { force: false });
      lastCode = pc.code;
      codeEl.textContent = pc.code;
    } catch { /* dev/portable builds — backend unavailable */ }
  }

  // Never a dead end: the token field is visible in this same panel, so say
  // what is missing and put the cursor in it rather than refusing the toggle
  // (the old inline layout hid the field behind the very switch it gated).
  enable?.addEventListener('change', () => {
    localStorage.setItem('hl.tg', enable.checked ? '1' : '0');
    if (enable.checked && !(token?.value || '').trim() && !hasStoredTelegramToken()) {
      if (statusEl) {
        statusEl.textContent = `⚠ ${t('tg_need_token')}`;
        statusEl.className = 'font-label-sm text-label-sm text-tertiary leading-relaxed';
      }
      token?.focus();
    }
    pushSettings();
    void refresh(true);
  });

  const isOpen = (): boolean => !overlay.classList.contains('hidden');
  let release: (() => void) | null = null;
  let pairRunToken = 0;
  let pairActive = false;
  let pairTimer: number | undefined;
  let activeQrUrl = '';
  const stopManagedPairing = (hideBox = true, cancelBackend = false): void => {
    pairRunToken += 1;
    pairActive = false;
    if (pairTimer !== undefined) {
      window.clearTimeout(pairTimer);
      pairTimer = undefined;
    }
    if (cancelBackend) {
      void invoke('telegram_managed_pair_cancel').catch(() => {});
    }
    qrStatus?.classList.remove('animate-pulse');
    if (hideBox) {
      qrBox?.classList.add('hidden');
      qrSvgWrap?.replaceChildren();
      activeQrUrl = '';
    }
    if (btnManagedPair) btnManagedPair.disabled = false;
  };
  const closePanel = (): void => {
    stopManagedPairing(true, true);
    overlay.classList.add('hidden');
    release?.();
    release = null;
  };
  openBtn.addEventListener('click', () => {
    // **لم يبقَ ما يُزاح**: كان السطر يُخفي «شريط الإعدادات المنسدل» ليفسح
    // للوحة تلغرام (`settings-menu`)، والآن الإعدادات **شاشةٌ في نافذة مستقلة**
    // ولوحة تلغرام جزءٌ منها (`data-tab="telegram"`) — فإخفاؤها هنا كان سيُخفي
    // الشاشة كلها على من فتح لوحة تلغرام من داخلها.
    overlay.classList.remove('hidden');
    if (release === null) release = trapFocus(overlay);
    void refresh(true);
  });
  document.getElementById('tg-close')?.addEventListener('click', closePanel);
  document.getElementById('tg-ok')?.addEventListener('click', closePanel);
  overlay.addEventListener('click', (e) => {
    if (e.target === overlay) closePanel();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && isOpen()) closePanel();
  });

  btnNew?.addEventListener('click', () => {
    void (async () => {
      try {
        const pc = await invoke<TgPairCode>('telegram_pairing_code', { force: true });
        lastCode = pc.code;
        if (codeEl) codeEl.textContent = pc.code;
      } catch { /* dev */ }
    })();
  });

  btnCopy?.addEventListener('click', () => {
    if (!lastCode) return;
    void navigator.clipboard?.writeText(lastCode).then(
      () => showToast(`✓ ${t('tg_code_copied')}`),
      () => { /* clipboard blocked — the code is on screen anyway */ },
    );
  });

  qrOpen?.addEventListener('click', () => {
    if (activeQrUrl) {
      void safeOpenExternalUrl(activeQrUrl, ['https://t.me/', 'https://telegram.me/']);
    }
  });
  qrCancel?.addEventListener('click', () => stopManagedPairing(true, true));

  btnManagedPair?.addEventListener('click', () => {
    stopManagedPairing(false);
    pairActive = true;
    const myRun = pairRunToken;
    if (btnManagedPair) btnManagedPair.disabled = true;
    qrBox?.classList.remove('hidden');
    if (qrStatus) {
      qrStatus.textContent = t('tg_managed_starting');
      qrStatus.classList.add('animate-pulse');
    }

    void (async () => {
      try {
        const started = await invoke<{
          qr_url: string;
          qr_svg: string;
          expires_in: number;
        }>('telegram_managed_pair_start');
        if (myRun !== pairRunToken) {
          if (!pairActive) {
            void invoke('telegram_managed_pair_cancel').catch(() => {});
          }
          return;
        }
        activeQrUrl = started.qr_url;
        if (qrSvgWrap) {
          const parsed = new DOMParser().parseFromString(started.qr_svg, 'image/svg+xml');
          const rootEl = parsed.documentElement;
          if (rootEl && rootEl.tagName.toLowerCase() === 'svg') {
            qrSvgWrap.replaceChildren(document.importNode(rootEl, true));
          }
        }
        if (qrStatus) {
          qrStatus.textContent = t('tg_managed_scan_hint');
          qrStatus.classList.remove('animate-pulse');
        }

        const deadlineMs = Date.now() + (Math.max(30, Number(started.expires_in) || 300) + 15) * 1000;
        let consecutiveErrors = 0;
        let pollState: 'awaiting_start' | 'pending' = 'awaiting_start';
        const schedulePoll = (overrideDelayMs?: number): void => {
          if (myRun !== pairRunToken) return;
          if (Date.now() > deadlineMs) {
            if (qrStatus) qrStatus.textContent = t('tg_managed_expired');
            stopManagedPairing(false, true);
            return;
          }
          const delayMs = typeof overrideDelayMs === 'number' && Number.isFinite(overrideDelayMs)
            ? overrideDelayMs
            : (pollState === 'pending' ? 1500 : 2000);
          pairTimer = window.setTimeout(() => {
            void (async () => {
              if (myRun !== pairRunToken) return;
              if (Date.now() > deadlineMs) {
                if (qrStatus) qrStatus.textContent = t('tg_managed_expired');
                stopManagedPairing(false, true);
                return;
              }
              try {
                const res = await invoke<{
                  status: string;
                  bot_user_id?: number;
                  owner_user_id?: number;
                  retry_after?: number;
                }>('telegram_managed_pair_poll');
                if (myRun !== pairRunToken) return;
                consecutiveErrors = 0;
                if (res.status === 'retry_later') {
                  const secs = Number(res.retry_after || 5);
                  schedulePoll(Math.max(2000, Math.min(30000, (Number.isFinite(secs) ? secs : 5) * 1000)));
                  return;
                }
                if (res.status === 'pending') {
                  pollState = 'pending';
                  if (qrStatus) {
                    qrStatus.textContent = t('tg_managed_waiting_bot');
                    qrStatus.classList.add('animate-pulse');
                  }
                  schedulePoll();
                  return;
                }
                if (res.status === 'awaiting_start') {
                  schedulePoll();
                  return;
                }
                if (res.status === 'expired') {
                  if (qrStatus) qrStatus.textContent = t('tg_managed_expired');
                  stopManagedPairing(false, true);
                  return;
                }
                if (res.status === 'delivered') {
                  const s = await invoke<RustSettings>('get_settings');
                  applyRedactedTelegramSecrets(s);
                  const ownerId = typeof s.telegram_user_id === 'string'
                    ? s.telegram_user_id
                    : String(res.owner_user_id ?? '');
                  if (owner) owner.value = ownerId;
                  localStorage.setItem('hl.tg_owner', ownerId);
                  localStorage.setItem('hl.tg', '1');
                  if (enable) enable.checked = true;
                  const botId = typeof s.telegram_managed_bot_id === 'string'
                    ? s.telegram_managed_bot_id
                    : String(res.bot_user_id ?? '');
                  setTelegramManaged(true, botId);
                  btnManagedRotate?.classList.remove('hidden');
                  stopManagedPairing(true);
                  showToast(t('tg_managed_done'));
                  void refresh(true);
                  return;
                }
                if (qrStatus) qrStatus.textContent = t('tg_managed_failed', { err: String(res.status || 'unknown') });
                stopManagedPairing(false, true);
              } catch (e) {
                if (myRun !== pairRunToken) return;
                consecutiveErrors += 1;
                if (consecutiveErrors <= 4 && Date.now() < deadlineMs) {
                  schedulePoll();
                  return;
                }
                if (qrStatus) qrStatus.textContent = t('tg_managed_failed', { err: errText(e).slice(0, 120) });
                stopManagedPairing(false, true);
              }
            })();
          }, delayMs);
        };
        schedulePoll();
      } catch (e) {
        if (myRun !== pairRunToken) return;
        if (qrStatus) qrStatus.textContent = t('tg_managed_failed', { err: errText(e).slice(0, 120) });
        stopManagedPairing(false, true);
      }
    })();
  });

  btnManagedRotate?.addEventListener('click', () => {
    if (btnManagedRotate) btnManagedRotate.disabled = true;
    showToast(t('tg_managed_rotating'));
    void (async () => {
      try {
        await invoke('telegram_managed_rotate');
        const s = await invoke<RustSettings>('get_settings');
        applyRedactedTelegramSecrets(s);
        showToast(t('tg_managed_rotated'));
        void refresh(true);
      } catch (e) {
        showToast(t('tg_managed_rotate_failed', { err: errText(e).slice(0, 120) }));
      } finally {
        if (btnManagedRotate) btnManagedRotate.disabled = false;
      }
    })();
  });

  // The worker emits on exit/restart; the poll is the safety net for a pairing
  // completed in Telegram (Rust writes settings.json behind our back). It only
  // runs while the panel is actually open.
  void listen('telegram-status', () => { void refresh(true); }).catch(() => {});
  window.setInterval(() => {
    if (document.hidden || !isOpen()) return;
    void refresh(true);
  }, 5000);
  void refresh(false);
}

export function wireBridge(): void {
  let bridgeCardTimer: number | undefined; // F-5: one pending hide at a time
  const cb = document.getElementById('setting-bridge') as HTMLInputElement | null;
  if (cb) cb.checked = localStorage.getItem('hl.bridge') !== '0';

  async function applyBridge(on: boolean): Promise<void> {
    try {
      if (on) {
        // Same backend enable path as before — both browser groups.
        const r1 = await invoke<string>('register_native_host', { browser: 'chrome' });
        const r2 = await invoke<string>('register_native_host', { browser: 'firefox' });
        showToast(`${r1}\n${r2}`);
        safePushLog('info', `${r1} / ${r2}`);
      } else {
        const r = await invoke<string>('unregister_native_host');
        showToast(r);
        safePushLog('info', r);
      }
      localStorage.setItem('hl.bridge', on ? '1' : '0');
      setBridgeAutoAsked(true);
      if (cb) cb.checked = on;
      pushSettings();
      // ١-ج: الحالة لا تتحدّث عند تبديل المفتاح بلا هذا النداء —
      // `renderBridgeExt` كان يُترك على قراءة قديمة حتى الإقلاع التالي.
      await refreshBridgeExt();
    } catch (e) {
      // Revert the checkbox to backend truth — never display a lie.
      try {
        const st = await invoke<{ enabled: boolean }>('bridge_status');
        if (cb) cb.checked = st.enabled;
      } catch { /* dev builds — leave as-is */ }
      showToast(`✗ ${errText(e).slice(0, 120)}`);
      safePushLog('error', `bridge toggle failed: ${e}`);
      // حتى عند الفشل: اعرض الحالة الحقيقية بعد محاولة التراجع.
      await refreshBridgeExt();
    }
  }

  cb?.addEventListener('change', () => void applyBridge(!!cb.checked));

  // د1 (0.3.0): زرّ «صفحة إضافة المتصفح» (#bridge-ext-link) يعيش في تبويب
  // التكامل، والتفويض الوحيد لـ[data-open-url] كان على #about-body ⇒ نقرة
  // صامتة في اللحظة التي يظهر فيها الزرّ (لا إضافة متصلة بعد). التفويض نفسه
  // على حاوية التكامل: أي [data-open-url] داخل هذا التبويب يفتح بالمفتاح
  // الخارجي — data-open-url فقط، لا href خام (href يقود WebView نفسه بعيداً).
  document
    .querySelector<HTMLElement>('.settings-tab-panel[data-tab="bridge"]')
    ?.addEventListener('click', (e) => {
      const el = (e.target as HTMLElement).closest?.('[data-open-url]') as HTMLElement | null;
      const url = el?.getAttribute('data-open-url');
      if (url) void safeOpenExternalUrl(url, ['https://haramlite.com/']);
    });

  document.getElementById('btn-bridge-banner-install')?.addEventListener('click', () => {
    void safeOpenExternalUrl('https://haramlite.com/bridge.html', ['https://haramlite.com/']);
  });
  document.getElementById('btn-bridge-banner-dismiss')?.addEventListener('click', () => {
    localStorage.setItem('hl.bridge_hint_dismissed', '1');
    document.getElementById('bridge-install-banner')?.classList.add('hidden');
    pushSettings();
  });

  // Init: backend ground truth wins over any stale cache — status known at
  // a glance and reconciled into settings so it survives restarts truthfully.
  void (async () => {
    try {
      const st = await invoke<{ enabled: boolean }>('bridge_status');
      if (cb) cb.checked = st.enabled;
      if ((localStorage.getItem('hl.bridge') !== '0') !== st.enabled) {
        localStorage.setItem('hl.bridge', st.enabled ? '1' : '0');
        pushSettings();
        safePushLog('info', `bridge checkbox reconciled to ${st.enabled}`);
      }
    } catch { /* dev/portable builds — leave unchecked */ }
  })();
  // بلاغ المالك 2026-11-24 («الجسر موقوف» رغم عمل الإضافة): `index.html` يشحن
  // نصاً ساكناً في `#bridge-ext-status`، والصفّ كان لا يُقرأ من الخلف إلّا عند
  // تبديل المفتاح أو صدى إعدادات يغيّر `bridge_enabled` — ففتحُ الإعدادات بلا
  // واحد منهما يعرض النصّ الساكن كأنه حقيقة. المصدر الوحيد للحقيقة هو
  // `bridge_status` (المانيفست + السجلّ)، فيُقرأ هنا عند التهيئة أيضاً.
  void refreshBridgeExt();
  void listen<{ name: string; ok: boolean; seconds?: number; error?: string; code?: string }>('bridge-done', (ev) => {
    const p = ev.payload;
    showToast(p.ok
      ? `✓ ${p.name} (${p.seconds?.toFixed(1)}s)`
      : `✗ ${p.name}: ${errText(p).slice(0, 80)}`);
    // completion sound for browser-initiated jobs (notification setting)
    if (localStorage.getItem('hl.notify') === '1') playDing();
    // completion card with a quick "open results folder" action
    const card = document.getElementById('bridge-card');
    const cardText = document.getElementById('bridge-card-text');
    if (card && cardText) {
      cardText.textContent = p.ok
        ? `${p.name} — ${t('bridge_done_in', { secs: p.seconds?.toFixed(1) ?? '0' })}`
        : `${p.name} — ${errText(p).slice(0, 120)}`;
      cardText.className = p.ok
        ? 'text-sm text-cream-text'
        : 'text-sm text-error';
      const openBtn = document.getElementById('bridge-card-open');
      if (openBtn) openBtn.style.display = p.ok ? '' : 'none';
      card.classList.remove('hidden');
      // F-5: two jobs finishing back to back must not let the FIRST
      // job's 8s timer hide the SECOND job's card early.
      if (bridgeCardTimer) window.clearTimeout(bridgeCardTimer);
      bridgeCardTimer = window.setTimeout(() => card.classList.add('hidden'), 8000);
    }
  }).catch(() => {});
  const bridgeCard = document.getElementById('bridge-card');
  document.getElementById('bridge-card-close')?.addEventListener('click', () => bridgeCard?.classList.add('hidden'));
  document.getElementById('bridge-card-open')?.addEventListener('click', () => {
    invoke('open_folder', { path: '' }).catch(console.error);
  });
}

/* ── هل إضافة المتصفح موجودة؟ ─────────────────────────────────────────────
   تطبيق مكتبي لا يستطيع تعداد إضافات المتصفح، لكن مضيف Native Messaging
   يسجّل أصل كل إضافة تتصل به (كروم وفايرفوكس يمرّران الأصل كوسيط أول).
   **١-ب (2026-10-05) — الحالة تعرض الحقيقة**:
   - `enabled=false` ⇒ **«الجسر موقوف»** ويُخفى `#bridge-ext-link` (المفتاح
     معطَّل ولا يجوز ادّعاء اتصال).
   - `extension_now` (**دقائق** لا شهر) ⇒ «✓ الإضافة متصلة الآن».
   - `extension_seen` (وجود في السجلّ) ⇒ «آخر اتصال قبل …» **بلا** ادّعاء
     «الآن» — والقاعدة الموثّقة باقية: لا يُستنتج الغياب من سجلّ قديم.
   - غياب ⇒ «لم يتصل بعد» + الرابط.
   لا يبقى `#bridge-ext-status` **فارغاً أبداً** (١-د: الفقرة الفارغة لا
   تنتج صفاً فيبدو القسم متقلّصاً). */
type BridgeExt = {
  enabled: boolean;
  extension_now: boolean;
  extension_seen: boolean;
  extension_minutes_ago: number | null;
  extension_days_ago: number | null;
};

function agoLabel(minutes: number | null, days: number | null, lang: string): string {
  const m = minutes ?? 0;
  const d = days ?? 0;
  if (m < 60) return lang === 'ar' ? `قبل ${m} دقيقة` : `${m} minute(s) ago`;
  if (d < 1) {
    const hrs = Math.floor(m / 60);
    return lang === 'ar' ? `قبل ${hrs} ساعة` : `${hrs} hour(s) ago`;
  }
  return lang === 'ar' ? `قبل ${d} يوم` : `${d} day(s) ago`;
}

/** تُصدَّر للاختبار (١-ب): العرض وحده — التسجيل (`host_seen`) بلا مساس. */
export function renderBridgeExt(info: BridgeExt | null): void {
  const status = document.getElementById('bridge-ext-status');
  const link = document.getElementById('bridge-ext-link');
  const lang = currentLang();
  // المفتاح معطَّل أو الحالة مجهولة ⇒ «الجسر موقوف» — لا ادّعاء اتصال.
  const bridgeOff = !info || !info.enabled;
  if (status) {
    if (bridgeOff) {
      status.textContent = lang === 'ar' ? 'الجسر موقوف' : 'Bridge is off';
      status.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed px-unit';
    } else if (info.extension_now) {
      status.textContent = lang === 'ar' ? '✓ الإضافة متصلة الآن' : '✓ Extension connected now';
      status.className = 'font-label-sm text-label-sm text-tertiary leading-relaxed px-unit';
    } else if (info.extension_seen) {
      const when = agoLabel(info.extension_minutes_ago, info.extension_days_ago, lang);
      status.textContent = lang === 'ar'
        ? `آخر اتصال مع الإضافة ${when}`
        : `Last extension contact ${when}`;
      status.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed px-unit';
    } else {
      status.textContent = lang === 'ar'
        ? 'لم يتصل أي متصفح بعد. إن لم تكن الإضافة مثبَّتة فثبّتها من هنا:'
        : 'No browser has called yet. If the extension is not installed, get it here:';
      status.className = 'font-label-sm text-label-sm text-on-surface-variant leading-relaxed px-unit';
    }
  }
  if (link) {
    // الرابط: مسار التثبيت/إعادة الربط. **يُخفى عند enabled=false** (١-ب)
    // وعند الاتصال الفوري (لا حاجة للتثبيت). وعند «آخر اتصال قديم» يظهر —
    // فالقاعدة «لا يُستنتج الغياب من سجلّ قديم» تمنع إخفائه كأن الإضافة
    // اختفت؛ والمستخدم يحتاج مسار إعادة الربط.
    const showLink = !bridgeOff && !info!.extension_now;
    link.classList.toggle('hidden', !showLink);
    link.classList.toggle('flex', showLink);
  }
  const banner = document.getElementById('bridge-install-banner');
  if (banner) {
    const showBanner = !!info && info.enabled && !info.extension_seen && !info.extension_now
      && localStorage.getItem('hl.bridge_hint_dismissed') !== '1';
    banner.classList.toggle('hidden', !showBanner);
  }
}

export async function refreshBridgeExt(): Promise<void> {
  try {
    const r = await invoke<BridgeExt>('bridge_status');
    renderBridgeExt(r);
  } catch {
    renderBridgeExt(null);
  }
}

/* ── التشغيل مع بدء تشغيل ويندوز ───────────────────────────────────────────
   المصدر الوحيد للحقيقة هو الريجستري (لا حقل مقابل في الإعدادات)، فنقرأ
   الحالة منه بعد كل تغيير بدل أن نفترض أن الكتابة نجحت. والغرض من الخيار
   بقاء الخلفية — البوت وتكامل المتصفح — لا فتح نافذة عند الإقلاع.
   **طلب المالك 2026-11-24/١١**: الخيار **مفعَّل تلقائياً** بلا نافذة سؤال —
   التثبيت يكتب مفتاح Run بنفسه (NSIS_HOOK_POSTINSTALL) وبقية الإقلاعات
   تُفعَّل هنا صامتةً (enableAutostartOnce)، وقرارُ المستخدم اللاحق يُحترم
   (العلم يمنع العودة فوقه). النافذة السؤالية حُذفت بأسلاكها. */
export async function refreshAutostart(): Promise<void> {
  const cb = document.getElementById('setting-autostart') as HTMLInputElement | null;
  if (!cb) return;
  try {
    const r = await invoke<{ enabled: boolean }>('autostart_status');
    cb.checked = !!r.enabled;
  } catch {
    cb.checked = false;
  }
}

async function applyAutostart(on: boolean): Promise<void> {
  const cb = document.getElementById('setting-autostart') as HTMLInputElement | null;
  try {
    const r = await invoke<{ enabled: boolean }>('set_autostart', { on });
    if (cb) cb.checked = !!r.enabled; // نعكس الريجستري لا ما طلبناه
    // 1.10: an explicit user decision fulfills "ask once" — keep the mirror
    // in sync so a later unrelated push cannot resurrect the question.
    setAutostartAsked(true);
  } catch (e) {
    showToast(`${t('autostart_failed')} ${errText(e)}`);
    await refreshAutostart();
  }
}

/** نقية (مُختبرة): هل يلزم التفعيل الصامت؟ لم يُسأل صاحبُه والخيار مطفأ. */
export function autostartEnableNeeded(asked: boolean, alreadyOn: boolean): boolean {
  return !asked && !alreadyOn;
}

export function wireAutostart(): void {
  const cb = document.getElementById('setting-autostart') as HTMLInputElement | null;
  cb?.addEventListener('change', () => { void applyAutostart(!!cb.checked); });
}
