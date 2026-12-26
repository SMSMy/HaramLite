import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import * as dialog from '@tauri-apps/plugin-dialog';
import { applyLang, errText, setLangPersistHook, wireLang } from './i18n';
import { wireModes } from './modes';
import { pushLogLine, refresh, wireLogToggle } from './log';
import type { LogLine } from './types';
import { startLongtaskWatch, startStallDetector } from './diagnostics';
import { collectSettings, flushPendingSettings, seedSettings } from './settings';
import { safePushLog, showToast } from './util';
import { wireWatchSettings } from './watch';
import * as session from './session';
import { outDirOf, setVerdictHtml, verdictHtml } from './media';
import { ingestFiles, restoreBatchState, wireSeparate, wireStopBar, wireUrlDownload } from './queue';
import { wirePlayer } from './player';
import { wireAutostart, wireBridge, wireExtJobs, wireTelegram } from './integration';
import { autoHealthCheck, wireRepair } from './repair';
import { updateCudaBanner, refreshProviderLine } from './cuda';
import { silentUpdateCheck, wireAbout, wireReport, wireUpdateCheck } from './aboutUpdate';
import { wireSettings } from './settingsPanel';
import { wireHiddenAdvancedPanel } from './hiddenPanel';
import { wireSettingsScreen } from './settingsScreen';


/* ── production hardening: silence the WebView default context menu ── */
// Release builds ship no devtools (tauri features=[] — verified, no
// open_devtools anywhere), but WebView2 still pops its default menu
// (Back/Refresh/More tools…) on right-click. Suppress it app-wide EXCEPT
// inside genuinely editable fields, where the native menu carries cut/copy/
// paste. Read-only/disabled fields fall through to suppression.
function wireContextMenu(): void {
  window.addEventListener('contextmenu', (ev) => {
    const t = ev.target as HTMLElement | null;
    const field = t?.closest?.('input, textarea, [contenteditable="true"], [contenteditable=""]') as (HTMLInputElement | HTMLTextAreaElement | HTMLElement) | null;
    if (field) {
      if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) {
        if (!field.readOnly && !field.disabled) return;
      } else {
        return; // contenteditable host itself
      }
    }
    ev.preventDefault();
  });
}

/* ── wiring ─────────────────────────────────────────────────────────── */
let inRejectionHandler = false;


/* `wireModes` نُقلت إلى `src/modes.ts` (بند د2) كي يقيس اختبار دائم سلوك
 * تسمية `#sep-label` — و`src/main.ts` لا يستورد `t` بعد نقلها. */

/* ── «المعاينة السريعة»: ربط DOM محذوف ─────────────────────────────────
 * كان هنا `refreshPreviewHint()` و`wirePreview()` يعملان على `#preview-toggle`
 * و`#preview-duration` و`#preview-hint` — و**المعرّفات الثلاثة غير موجودة**:
 * لا في `index.html` (مقيس: `git grep preview index.html` = صفر) ولا في `dist/`
 * المبنيّ، ولا يُنشئها أي مسار (`createElement`/`innerHTML` في `src/**` = صفر).
 * فهما كانتا **تُرجعان مبكراً دائماً** (`if (!toggle || !sel) return`)، ولم
 * يُنادَ `session.setPreviewEnabled`/`setPreviewSeconds` قطّ ⇒ `queue.ts:854`
 * يرسل `previewSeconds: null` دائماً، و`queue.ts:481` يعرض `sep_done_short`
 * دائماً. فحُذف المسار (قرار المالك، الجولة الثالثة) و**الأثر المقيس للحذف صفر**.
 *
 * **ولم تُمَسّ القيمة ولا مستهلكوها**: `hl.preview` · `hl.preview_seconds` في
 * `settings.ts` (‏`collectSettings` · `seedSettings` · `applySettings`)، وحقلا
 * `Settings.preview`/`preview_seconds` في الرست (`settings.rs:19,73`)، والقراءة
 * الفعلية في `queue.ts:481,854` ← `pipeline.rs:815,858,869`. ودفعُها يبقى ممكناً
 * من `settings.json`، ومتى عاد لها سطحٌ في الواجهة عملت كما هي. */

function wireKinds(): void {
  const cards = document.querySelectorAll<HTMLElement>('.kind-card');
  cards.forEach((card) => {
    card.addEventListener('click', () => {
      if (card.classList.contains('dimmed')) return;
      cards.forEach((c) => c.classList.toggle('selected', c === card));
      
      const v = document.getElementById('media-verdict');
      if (v) {
        setVerdictHtml(v, verdictHtml(card.dataset.kind === 'video' ? 'video' : 'audio'));
      }
      
      safePushLog('info', `kind → ${card.dataset.kind}`);
    });
  });
}

function wireDropzone(): void {
  const dz = document.getElementById('dropzone');
  const pickFiles = async (): Promise<void> => {
    const picked = await dialog.open({
      multiple: true,
      filters: [
        { name: 'Media', extensions: ['mp4', 'mkv', 'mov', 'avi', 'webm', 'mp3', 'wav', 'flac', 'm4a', 'aac', 'ogg', 'opus', 'wma'] },
      ],
    });
    if (!picked) return;
    const files = Array.isArray(picked) ? picked : [picked];
    await ingestFiles(files);
  };
  dz?.addEventListener('click', () => { void pickFiles(); });
  // #dropzone is a div with role="button"/tabindex="0": activate it with Enter
  // or Space exactly like a click. Space is prevented from scrolling, and both
  // keys are ignored when they come from the inner «تصفح الملفات» button, which
  // already turns Enter/Space into a click of its own (no double dialog).
  dz?.addEventListener('keydown', (ev: KeyboardEvent) => {
    if (ev.key !== 'Enter' && ev.key !== ' ') return;
    if ((ev.target as HTMLElement | null)?.closest('button')) return;
    ev.preventDefault();
    void pickFiles();
  });

  const win = getCurrentWebviewWindow();
  void win.onDragDropEvent((ev) => {
    // د3 (0.3.0): الصنف `drag-over` هو المعرَّف في styles.css (نبض pulse-drag
    // وإبراز المنطقة) — كان هنا `dragging` فلا يراه CSS ولا تغذية بصرية.
    if (ev.payload.type === 'over') dz?.classList.add('drag-over');
    else dz?.classList.remove('drag-over');
    if (ev.payload.type === 'drop') {
      const paths = ev.payload.paths;
      if (paths.length) void ingestFiles(paths);
    }
  });
}


/* ── init ───────────────────────────────────────────────────────────── */
function wireOpenFolder(): void {
  const btn = document.getElementById('btn-open-folder');
  btn?.addEventListener('click', async () => {
    try {
      let outDir = session.getCurrentMediaPath() ? outDirOf(session.getCurrentMediaPath()) : '';
      await invoke('open_folder', { path: outDir });
      safePushLog('info', `Opened folder: ${outDir}`);
    } catch (e) {
      safePushLog('error', `Failed to open folder: ${e}`);
    }
  });
}


function wire(): void {
  setLangPersistHook(async () => {
    await flushPendingSettings();
    await invoke('set_settings', { value: collectSettings() }).catch((e) => {
      showToast(errText(e));
    });
  });
  startStallDetector();
  startLongtaskWatch();
  wireContextMenu();
  wireLang();
  // **وضع الشاشة قبل ربط اللوحة**: نافذة `settings` تُظهر شاشة الإعدادات وحدها،
  // والرئيسية تُبقيها مخفيّة **دائماً** (لا مسار ثانٍ للقائمة القديمة).
  wireSettingsScreen();
  wireSettings();

  wireModes();
  wireKinds();
  wireDropzone();
  wireSeparate();
  wireStopBar(); // م٢: الزرّ الثابت لوقف المهمّة المعروضة (خارج تمرير الطابور)
  wireUrlDownload();
  wireLogToggle();
  wireOpenFolder();
  wireAbout();
  wireReport();
  wireRepair();
  wireUpdateCheck();
  wireWatchSettings();
  wireBridge();
  wireAutostart();
  wireTelegram();
  wireExtJobs();
  wirePlayer();
}

async function init(): Promise<void> {
  // د14: معالجا error/unhandledrejection أول init() لا داخل wire() — كانا
  // يُسجَّلان بعد seedSettings/applyLang فاستثناءٌ يقع في تلك النافذة يضيع
  // بلا سجل. (و`init` نفسه يُستدعى مع تقييم الوحدة، فهذا أقرب موضع ممكن.)
  window.addEventListener('error', (ev) => safePushLog('error', `JS error: ${ev.message}`));
  window.addEventListener('unhandledrejection', (ev) => {
    if (inRejectionHandler) return;
    inRejectionHandler = true;
    try {
      safePushLog('error', `JS unhandled rejection: ${String(ev.reason)}`);
    } finally {
      inRejectionHandler = false;
    }
  });

  // Sprint D1: seed localStorage from the Rust settings store (fresh installs)
  await seedSettings();

  applyLang();

  // ١-أ: جلب الإصدار **قبل** `wire()` — و`fillAbout()` يقرأ
  // `session.getAppVersion()` داخل `wireAbout()`، فالتالي يعرض «—».
  // الشارة في الترويسة كانت تبدو صحيحة لأنها تُملأ بعد الجلب مباشرة.
  try {
    const info = await invoke<{ app: string; version: string }>('ping');
    session.setAppVersion(info.version);
    const badge = document.getElementById('version-badge');
    if (badge) badge.title = `HaramLite ${info.version}`;
    if (badge) badge.textContent = `v${info.version}`;
  } catch (e) {
    console.error(e);
  }

  wire();
  wireHiddenAdvancedPanel();
  restoreBatchState();
  
  // Audit 2026-09-03: no forced yt-dlp update here — the backend
  // `ytdlp-update` thread already checks on its 24h cadence, and a second
  // forced updater raced it on the same files at every boot. Manual updates
  // stay on the yt-dlp button (wireUrlDownload).
  void 0;

  // Sprint C1: missing components → repair wizard; Sprint C2: silent update check
  void autoHealthCheck();
  void silentUpdateCheck();

  // Smart CUDA advice: permanent green banner while NVIDIA is supported
  // and the CUDA toggle is off (updates itself on every settings change)
  void updateCudaBanner();

  // ن-٣: «المزوّد الفعّال» في قسم الإعدادات — حقيقة آخر جلسة فصل من
  // `provider.json`، و«غير معروف» حين لم تُجرَّ جلسة بعد.
  void refreshProviderLine();

  // Audit F-1: live log lines arrive as pushed events — no polling.
  void listen<LogLine>('log-line', (ev) => pushLogLine(ev.payload)).catch(() => {});

  await refresh();
}

void init();
