/* ── «حول البرنامج» والإبلاغ، وفحص التحديثات ──────────────────────────────
 * نُقل من src/main.ts كما هو حرفياً — قسمان متجاوران يخدمان نافذة واحدة:
 *   - about + report: Credit وfillAbout() وwireAbout() وwireReport()
 *   - update check: UpdateStatus وUPDATE_PAGE_FALLBACK وsetUpdRow()
 *     وsetUpdDownload() وrunUpdateCheck() وsilentUpdateCheck()
 *     وwireUpdateCheck()
 * لم يتغيّر أي معرّف DOM (#about-*، #btn-about، #btn-report، #update-status،
 * #btn-update-check، #btn-update-download) ولا أي أمر (`ping`، `open_url`،
 * `check_update_cmd`/`update_status` كما هي، `push_log`) ولا رابط صفحة
 * التنزيل الاحتياطي، ولا مفاتيح الترجمة (about_*، btn_about، btn_report،
 * upd_*، dlg_close). الوحيد المضاف: `export` على ما تناديه main.ts
 * (wireAbout، wireReport، wireUpdateCheck، silentUpdateCheck).
 */

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { check } from '@tauri-apps/plugin-updater';
import { currentLang, errText, t } from './i18n';
/* **`trapFocus` أُسقط من الاستيراد في حلّ دمج `agent/texts2`** — وهو الخطّ الوحيد
 * الذي مسّته يدي في هذا الملف. وسببه: `texts2` يستورد `trapFocus` لأن نسخته تُبقي
 * مودال «حول» وتحبس فيه التركيز، **و`settings2` حذف المودال وحبسَ التركيز بقرار
 * المالك** (المحتوى في `#about-body` داخل التبويب). فبقي الاستيراد **بلا مستهلك**
 * وأسقط `tsc`: `error TS6133: 'trapFocus' is declared but its value is never read`
 * (وقالها `pnpm exec tsc --noEmit` ⇒ exit 2). **والسلوك لا يتغيّر**: لا حوار يُحبس
 * فيه التركيز أصلاً. (وHEAD كان يستورد `showToast` وحدها ⇒ فالملف يعود إلى ما كان.) */
import { safeOpenExternalUrl, safePushLog, showToast } from './util';
import * as session from './session';
import { openSettingsScreen, showTab } from './settingsScreen';

/* ── about + report (Sprint B3/B4) ──────────────────────────────────── */
type Credit = { name: string; url?: string; ar: string; en: string };
function fillAbout(): void {
  const body = document.getElementById('about-body');
  if (!body) return;
  const credits: Credit[] = [
    { name: 'UVR-MDX-NET-Voc_FT — Ultimate Vocal Remover', url: 'https://github.com/Anjok07/ultimatevocalremovergui', ar: 'نموذج الفصل (63MB، تشغيل محلي كامل) من Ultimate Vocal Remover — Anjok07 و aufr33، بترخيص MIT', en: 'separation model (63MB, fully local) by Ultimate Vocal Remover — Anjok07 & aufr33, MIT-licensed' },
    { name: 'ONNX Runtime', ar: 'محرك الاستدلال (CPU / DirectML / CUDA)', en: 'inference engine (CPU / DirectML / CUDA)' },
    { name: 'FFmpeg / ffprobe', ar: 'الفحص والمعالجة والترميز', en: 'probing, processing and encoding' },
    { name: 'yt-dlp', ar: 'تنزيل الوسائط', en: 'media downloads' },
    { name: 'Thmanyah Typeface', ar: 'الخط العربي', en: 'Arabic typeface' },
    { name: 'Material Symbols', ar: 'الأيقونات', en: 'icons' },
    { name: 'HaramMute', url: 'https://haram-mute.com', ar: 'الملهم الأول', en: 'The first inspiration' },
  ];
  const desc = (c: Credit): string => (currentLang() === 'ar' ? c.ar : c.en);
  // F-P2-30: رابط قابل للتركيز بلوحة المفاتيح (`<button>`) بدل `<span>`.
  const link = (text: string, url: string): string =>
    `<button type="button" class="about-link bg-transparent border-0 p-0 cursor-pointer inline" data-open-url="${url}">${text}</button>`;
  body.innerHTML = `
    <div class="flex items-center gap-unit">
      <span class="font-bold text-clay-accent">HaramLite</span>
      <span id="about-version" class="bg-clay-accent/20 text-clay-accent px-1.5 py-0.5 rounded font-bold">v${session.getAppVersion() || '—'}</span>
    </div>
    <p>${t('about_dev')} ${link('smsmy', 'https://github.com/SMSMy/HaramLite')} — ${t('about_dev_rest')}</p>
    <div class="mt-2">
      <div class="font-bold text-on-surface-variant mb-1">${t('about_credits')}:</div>
      <ul class="flex flex-col gap-unit text-on-surface-variant text-xs leading-relaxed">
        ${credits.map((c) => `<li>• ${c.url ? link(c.name, c.url) : c.name} — ${desc(c)}</li>`).join('')}
      </ul>
    </div>`;
}
/** **«حول البرنامج» يُعرض مباشرة في تبويبه** (قرار المالك، جولة settings2).
 *
 * كان مودالاً (`#about-overlay`) يُفتح بزرّ `#btn-about`، وفيه `fillAbout()`
 * وحبسُ تركيز (trapFocus) وإغلاقٌ بـESC. والمحتوى انتقل إلى `#about-body`
 * **داخل تبويب «حول البرنامج»** في شاشة الإعدادات، فلم يبقَ مودال ولا زرّ فتح
 * ولا حبسُ تركيز (لا حوار يُحبس فيه التركيز).
 *
 * **وأثر التغيير على الفتح مقيس**: الروابط تُفتح بالمُوصِّل المفوَّض على
 * `#about-body` نفسه، وهو باقٍ هنا كما كان — **يتغيّر موضعه لا آلية عمله**. */
export function wireAbout(): void {
  fillAbout();
  // External links in the credits (dev credit, inspiring projects):
  // delegated once on the stable container — innerHTML re-renders freely.
  // data-open-url only (never raw href — href would navigate the WebView
  // itself out of the app and break it).
  document.getElementById('about-body')?.addEventListener('click', (e) => {
    const el = (e.target as HTMLElement).closest?.('[data-open-url]') as HTMLElement | null;
    const url = el?.getAttribute('data-open-url');
    if (url) void safeOpenExternalUrl(url, [
      'https://github.com/SMSMy/HaramLite',
      'https://github.com/Anjok07/ultimatevocalremovergui',
      'https://haram-mute.com',
    ]);
  });
}
export function wireReport(): void {
  document.getElementById('btn-report')?.addEventListener('click', () => {
    void safeOpenExternalUrl('https://github.com/SMSMy/HaramLite/issues/new', [
      'https://github.com/SMSMy/HaramLite/issues',
    ]);
  });
}

/* ── update check (هـ) ───────────────────────────────────────────────
 * 0.2.4 أزالت زرّ «التحقق من التحديثات» لأن نداء `tauri-plugin-updater` كان
 * يفشل دائماً: لا `latest.json` يُنشر ما دام `createUpdaterArtifacts:false`.
 * القناة الجديدة (الخيار ١) تسأل واجهة GitHub العامة عن `releases/latest`
 * عبر أمر Rust واحد (‏`check_update`) وتقارن دلالياً بإصدار الحزمة نفسه.
 * قاعدة هذا الصفّ: **لا زرّ يفشل بصمت** — كل خروج إما نصّ نتيجة أو نصّ خطأ
 * عربي في `#update-status`، ومعها سطر في السجل. */
type UpdateStatus = {
  current: string;
  latest: string | null;
  update_available: boolean;
  download_url: string;
  error: string | null;
  from_cache: boolean;
};

const UPDATE_PAGE_FALLBACK = 'https://github.com/SMSMy/HaramLite/releases/latest';

let updateInstalling = false;
let dismissedBannerVersion: string | null = null;

/** نصّ الصفّ: نجاحاً أو فشلاً. `isError` يلوّنه ويعلن سبب الخطأ للقارئ. */
function setUpdRow(text: string, isError: boolean, mirrorBanner = false): void {
  const el = document.getElementById('update-status');
  if (el) {
    el.textContent = text;
    el.classList.toggle('text-error', isError);
    el.classList.toggle('text-on-surface-variant', !isError);
    el.classList.remove('hidden');
  }
  if (mirrorBanner) {
    const bannerText = document.getElementById('update-banner-text');
    if (bannerText) {
      bannerText.textContent = text;
      bannerText.classList.toggle('text-error', isError);
      bannerText.classList.toggle('text-cream-text', !isError);
    }
  }
}

/** زرّ التحديث المباشر (أو صفحة التنزيل في النسخة المحمولة) يظهر عند وجود أحدث فقط. */
function setUpdDownload(url: string | null, portable = false): void {
  const btn = document.getElementById('btn-update-download');
  if (!btn) return;
  btn.classList.toggle('hidden', !url);
  btn.classList.toggle('flex', !!url);
  if (url) {
    btn.dataset.url = url;
    if (portable) {
      btn.innerHTML = t('upd_download');
    } else {
      btn.textContent = t('upd_install_now');
    }
  } else {
    delete btn.dataset.url;
  }
}

function setUpdateProgress(pct: number | null): void {
  for (const [wrapId, barId] of [
    ['update-progress-wrap', 'update-progress'],
    ['update-banner-progress-wrap', 'update-banner-progress'],
  ] as const) {
    const wrap = document.getElementById(wrapId);
    const bar = document.getElementById(barId) as HTMLProgressElement | null;
    if (wrap) wrap.classList.toggle('hidden', pct === null);
    if (bar && pct !== null) bar.value = Math.max(0, Math.min(100, pct));
  }
}

function setUpdateBanner(version: string | null, url: string | null, portable = false): void {
  const banner = document.getElementById('update-banner');
  const textEl = document.getElementById('update-banner-text');
  const installBtn = document.getElementById('btn-update-banner-install');
  const bannerWrap = document.getElementById('update-banner-progress-wrap');
  if (!banner) return;
  if (!version || dismissedBannerVersion === version) {
    banner.classList.add('hidden');
    if (!updateInstalling && bannerWrap) bannerWrap.classList.add('hidden');
    return;
  }
  if (textEl) {
    textEl.textContent = t('upd_banner_text', { v: version });
    textEl.classList.remove('text-error');
    textEl.classList.add('text-cream-text');
  }
  if (!updateInstalling && bannerWrap) bannerWrap.classList.add('hidden');
  if (installBtn) {
    installBtn.dataset.url = url || UPDATE_PAGE_FALLBACK;
    installBtn.dataset.version = version;
    installBtn.dataset.portable = portable ? '1' : '0';
    if (portable) {
      installBtn.innerHTML = t('upd_download');
    } else {
      installBtn.textContent = t('upd_install_now');
    }
  }
  banner.classList.remove('hidden');
}

async function isPortableCopy(): Promise<boolean> {
  return invoke<boolean>('is_portable').catch(() => true);
}

async function openFallbackUrl(url: string): Promise<void> {
  try {
    await safeOpenExternalUrl(url, ['https://github.com/SMSMy/HaramLite/releases']);
  } catch (e) {
    setUpdRow(`${t('upd_open_failed')} — ${errText(e)}`, true, true);
    showToast(t('upd_open_failed'));
    safePushLog('warn', `open download page failed: ${String(e)}`);
  }
}

export async function applyUpdateAvailable(st: UpdateStatus, showAvailableToast: boolean): Promise<void> {
  if (!st.update_available || !st.latest) {
    setUpdDownload(null);
    setUpdateBanner(null, null);
    return;
  }
  const url = st.download_url || UPDATE_PAGE_FALLBACK;
  const portable = await isPortableCopy();
  setUpdRow(t('upd_found', { v: st.latest }), false);
  setUpdDownload(url, portable);
  setUpdateBanner(st.latest, url, portable);
  safePushLog('info', `update available: v${st.latest} (current v${st.current}${st.from_cache ? ', cached' : ''})`);
  if (showAvailableToast) showToast(`${t('upd_avail')} v${st.latest}`);
}

export async function installAvailableUpdate(fallbackUrl: string): Promise<void> {
  if (updateInstalling) return;
  updateInstalling = true;
  const dlBtn = document.getElementById('btn-update-download') as HTMLButtonElement | null;
  const bannerBtn = document.getElementById('btn-update-banner-install') as HTMLButtonElement | null;
  const dismissBtn = document.getElementById('btn-update-banner-dismiss') as HTMLButtonElement | null;
  try {
    if (await isPortableCopy()) {
      await openFallbackUrl(fallbackUrl);
      return;
    }
    const jobs = await invoke<unknown[]>('active_jobs').catch(() => []);
    if (Array.isArray(jobs) && jobs.length > 0) {
      const msg = t('upd_busy_jobs');
      setUpdRow(msg, true, true);
      showToast(msg);
      return;
    }

    if (dlBtn) dlBtn.disabled = true;
    if (bannerBtn) bannerBtn.disabled = true;
    if (dismissBtn) dismissBtn.disabled = true;
    setUpdateProgress(0);
    setUpdRow(t('upd_downloading', { pct: 0 }), false, true);

    const update = await check();
    if (!update) throw new Error('no updater artifact');

    await invoke('prepare_for_update').catch(() => {});

    let total = 0;
    let downloaded = 0;
    await update.downloadAndInstall((ev) => {
      if (ev.event === 'Started') {
        total = ev.data.contentLength ?? 0;
      } else if (ev.event === 'Progress') {
        downloaded += ev.data.chunkLength;
        const pct = total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : 0;
        setUpdateProgress(pct);
        setUpdRow(t('upd_downloading', { pct }), false, true);
      } else if (ev.event === 'Finished') {
        setUpdateProgress(100);
        setUpdRow(t('upd_installing'), false, true);
      }
    });

    await invoke('relaunch_app');
  } catch (e) {
    safePushLog('warn', `direct update failed: ${errText(e)}`);
    setUpdateProgress(null);
    const msg = t('upd_install_fallback');
    setUpdRow(msg, true, true);
    showToast(msg);
    await openFallbackUrl(fallbackUrl);
  } finally {
    updateInstalling = false;
    if (dlBtn) dlBtn.disabled = false;
    if (bannerBtn) bannerBtn.disabled = false;
    if (dismissBtn) dismissBtn.disabled = false;
  }
}

/**
 * الفحص. `force=true` هو الزرّ: نداء حقيقي دائماً ونتيجته **ظاهرة دائماً**
 * (نصّ في الصفّ، وإشعار، وسطر في السجل) — نجاحاً أو فشلاً، فلا زرّ يفشل بصمت.
 * و`force=false` هو الفحص الصامت عند الإقلاع (كاش ٢٤ ساعة في الرست — هـ.٤):
 * لا يكتب في الواجهة إلا حين يوجد أحدث فعلاً، وإلا فسطر في السجل وحده — فلا
 * يصير «خطأ إطلاق صامت» يزعج المستخدم في كل إقلاع بلا شبكة.
 */
async function runUpdateCheck(force: boolean): Promise<UpdateStatus | null> {
  const btn = document.getElementById('btn-update-check') as HTMLButtonElement | null;
  if (force) {
    if (btn) btn.disabled = true;
    setUpdRow(t('upd_checking'), false);
  }
  try {
    const st = await invoke<UpdateStatus>('check_update', { force });

    if (st.error) {
      // مسار الفشل: بلا شبكة · بلا إصدارات منشورة · استجابة غير متوقعة · JSON مشوّه
      if (force) {
        setUpdRow(`${t('upd_failed')} — ${errText(st)}`, true);
        setUpdDownload(null);
        showToast(`${t('upd_failed')} — ${errText(st)}`);
      }
      safePushLog(force ? 'warn' : 'debug', `update check failed: ${st.error}`);
      return st;
    }

    if (st.update_available && st.latest) {
      await applyUpdateAvailable(st, force);
      return st;
    }

    setUpdateBanner(null, null);
    if (force) {
      setUpdRow(t('upd_uptodate', { v: st.current }), false);
      setUpdDownload(null);
      showToast(t('upd_uptodate', { v: st.current }));
    }
    safePushLog('debug', `update check: v${st.current} is the latest`);
    return st;
  } catch (e) {
    // حتى فشل الأمر نفسه (ثنائي قديم بلا الأمر، أو خطأ داخلي) له نصّ ظاهر.
    const msg = errText(e);
    if (force) {
      setUpdRow(`${t('upd_failed')} — ${msg}`, true);
      setUpdDownload(null);
      showToast(`${t('upd_failed')} — ${msg}`);
    }
    safePushLog(force ? 'warn' : 'debug', `update check command failed: ${msg}`);
    return null;
  } finally {
    if (force && btn) btn.disabled = false;
  }
}

/** الفحص الصامت عند الإقلاع (كان نداء `tauri-plugin-updater` يفشل دائماً). */
export async function silentUpdateCheck(): Promise<void> {
  await runUpdateCheck(false);
}

export function wireUpdateCheck(): void {
  document.getElementById('btn-update-check')?.addEventListener('click', () => void runUpdateCheck(true));
  document.getElementById('btn-update-download')?.addEventListener('click', () => {
    const btn = document.getElementById('btn-update-download');
    const url = btn?.dataset.url || UPDATE_PAGE_FALLBACK;
    void installAvailableUpdate(url);
  });
  document.getElementById('btn-update-banner-install')?.addEventListener('click', () => {
    const btn = document.getElementById('btn-update-banner-install');
    const url = btn?.dataset.url || UPDATE_PAGE_FALLBACK;
    void (async () => {
      if (btn?.dataset.portable === '1') {
        await openFallbackUrl(url);
        return;
      }
      await installAvailableUpdate(url);
    })();
  });
  document.getElementById('btn-update-banner-dismiss')?.addEventListener('click', () => {
    const btn = document.getElementById('btn-update-banner-install');
    const ver = btn?.dataset.version;
    if (ver) dismissedBannerVersion = ver;
    document.getElementById('update-banner')?.classList.add('hidden');
  });
  void listen<UpdateStatus>('update-available', (ev) => {
    if (ev?.payload) void applyUpdateAvailable(ev.payload, false);
  }).catch(() => {});
  void listen('open-updates-tab', () => {
    openSettingsScreen(document);
    showTab(document, 'update');
  }).catch(() => {});
}
