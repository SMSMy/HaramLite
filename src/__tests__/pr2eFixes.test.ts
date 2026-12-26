import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import indexHtml from '../../index.html?raw';

const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(async () => null),
  openUrl: vi.fn(async (_url: string) => {}),
  listeners: new Map<string, (ev: { payload: unknown }) => void>(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (event: string, cb: (ev: { payload: unknown }) => void) => {
    h.listeners.set(event, cb);
    return () => { h.listeners.delete(event); };
  }),
}));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: h.openUrl }));

import { applyLang, i18n, setLangPersistHook, wireLang } from '../i18n';
import { parseProgressPayload, safeOpenExternalUrl, safePushLog } from '../util';
import { appendBatchItem, ingestFiles, wireSeparate, wireUrlDownload } from '../queue';
import { runProbe } from '../media';
import * as session from '../session';
import { closeSettingsScreen, openSettingsScreen, wireSettingsScreen } from '../settingsScreen';
import { wireExtJobs, wireTelegram } from '../integration';
import { flushPendingSettings, seedSettings } from '../settings';

function mountApp(): void {
  document.body.innerHTML = new DOMParser().parseFromString(indexHtml as string, 'text/html').body.innerHTML;
}

describe('PR-2E desktop UI hardening', () => {
  beforeEach(() => {
    localStorage.clear();
    h.invoke.mockReset();
    h.openUrl.mockReset();
    h.listeners.clear();
    session.endRun('batch');
    session.endRun('single');
    session.setBatchQueue([]);
    session.setCurrentMediaPath('C:\\Music\\stale.mp3');
    session.setLastProbeOk(false);
  });

  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('safeOpenExternalUrl enforces https: and allowed prefixes (F-P1-09)', async () => {
    await safeOpenExternalUrl('http://github.com/SMSMy/HaramLite');
    await safeOpenExternalUrl('javascript:alert(1)');
    await safeOpenExternalUrl('https://evil.example/phish');
    await safeOpenExternalUrl('https://user:pass@github.com/SMSMy/HaramLite');
    await safeOpenExternalUrl('https://github.com/SMSMy/HaramLite\\foo');
    await safeOpenExternalUrl('https://haramlite.com.evil.example/x');
    await safeOpenExternalUrl('https://github.com/SMSMy/HaramLiteEvil/x');
    await safeOpenExternalUrl('https://t.me.evil.example/bot');
    expect(h.openUrl).not.toHaveBeenCalled();

    await safeOpenExternalUrl('https://github.com/SMSMy/HaramLite/issues/new');
    await safeOpenExternalUrl('https://haramlite.com');
    await safeOpenExternalUrl('https://haramlite.com/guide');
    await safeOpenExternalUrl('https://t.me/mybot?start=1');
    expect(h.openUrl).toHaveBeenCalledTimes(4);
    expect(h.openUrl.mock.calls[0][0]).toContain('github.com/SMSMy/HaramLite/issues/new');
  });

  it('tg-local-save saves on click, restores on failure, and toasts via errText (F-P2-27)', async () => {
    mountApp();
    wireTelegram();
    const input = document.getElementById('tg-local-url') as HTMLInputElement;
    const saveBtn = document.getElementById('tg-local-save') as HTMLButtonElement;
    expect(saveBtn).not.toBeNull();
    await seedSettings();
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    let rejectSave = false;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'set_settings') {
        if (rejectSave) throw { code: 'internal_error', error: 'boom' };
        return null;
      }
      return null;
    });
    input.value = 'http://127.0.0.1:8081';
    saveBtn.click();
    await flushPendingSettings();
    expect(localStorage.getItem('hl.tg_local')).toBe('http://127.0.0.1:8081');

    rejectSave = true;
    input.value = 'http://127.0.0.1:9090';
    saveBtn.click();
    await flushPendingSettings();
    expect(localStorage.getItem('hl.tg_local')).toBe('http://127.0.0.1:8081');
    expect(document.getElementById('toast')?.textContent).toBe(i18n.ar['code.internal_error']);
  });

  it('parseProgressPayload parses tagged objects and legacy numbers (F-P2-26)', () => {
    expect(parseProgressPayload(0.42)).toEqual({ pct: 0.42, source: null, jobId: null });
    expect(parseProgressPayload({ pct: 0.7, source: 'bridge', jobId: 12 })).toEqual({
      pct: 0.7, source: 'bridge', jobId: 12,
    });
    expect(parseProgressPayload({ pct: 'bad' })).toBeNull();
    expect(parseProgressPayload(null)).toBeNull();
  });

  it('isolates bridge-tagged progress events from GUI progress bars (F-P2-26)', async () => {
    mountApp();
    wireSeparate();
    const row = document.createElement('div');
    row.className = 'batch-item running-item';
    row.innerHTML = '<div class="batch-prog-bg"></div><div class="batch-prog-bar"></div><div class="batch-pct">0%</div>';
    document.getElementById('batch-list')!.appendChild(row);

    const sepCb = h.listeners.get('sep-progress')!;
    expect(sepCb).toBeDefined();
    sepCb({ payload: { pct: 0.65, source: 'bridge', jobId: 9 } });
    await vi.waitFor(() => {
      expect(row.querySelector('.batch-pct')?.textContent).toBe('0%');
    });
    sepCb({ payload: { pct: 0.65, source: 'gui', jobId: 2 } });
    await vi.waitFor(() => {
      expect(row.querySelector('.batch-pct')?.textContent).toBe('65%');
    });
  });

  it('wireExtJobs mirrors bridge-tagged progress even while a GUI run flag is set (F-P2-26)', () => {
    mountApp();
    wireExtJobs();
    h.listeners.get('bridge-start')!({ payload: { name: 'clip.mp4' } });
    session.setSingleRunning(true);
    const bar = () => document.querySelector<HTMLElement>('[data-ext-kind="bridge"] .bg-clay-accent');
    h.listeners.get('dl-progress')!({ payload: { pct: 0.5, source: 'bridge', jobId: 1 } });
    expect(bar()?.style.inlineSize).toBe('10%');
    h.listeners.get('sep-progress')!({ payload: { pct: 0.5, source: 'bridge', jobId: 1 } });
    expect(bar()?.style.inlineSize).toBe('60%');
    // A gui-tagged event must not move bridge progress while a GUI run owns the bar
    h.listeners.get('sep-progress')!({ payload: { pct: 1, source: 'gui', jobId: 2 } });
    expect(bar()?.style.inlineSize).toBe('60%');
    h.listeners.get('bridge-done')!({ payload: { name: 'clip.mp4' } });
  });

  it('ingestFiles blocks while busy and appendBatchItem appends incrementally without wiping prior rows (F-P1-30)', async () => {
    mountApp();
    session.setSingleRunning(true);
    await ingestFiles(['C:\\Music\\a.mp3']);
    expect(session.getBatchQueue()).toEqual([]);
    expect(document.getElementById('toast')?.textContent).toBe(i18n.ar.sep_busy);
    session.endRun('single');

    appendBatchItem('C:\\Music\\one.mp3');
    const firstRow = document.querySelector('#batch-list div[data-file="C:\\\\Music\\\\one.mp3"]');
    expect(firstRow).not.toBeNull();
    appendBatchItem('C:\\Music\\two.mp3');
    expect(session.getBatchQueue()).toEqual(['C:\\Music\\one.mp3', 'C:\\Music\\two.mp3']);
    expect(document.querySelector('#batch-list div[data-file="C:\\\\Music\\\\one.mp3"]')).toBe(firstRow);
    expect(document.querySelectorAll('#batch-list div[data-file]').length).toBe(2);
  });

  it('askPlaylist aborts listeners on close and keeps download button disabled while open (F-P1-31)', async () => {
    mountApp();
    wireUrlDownload();
    const input = document.getElementById('url-input') as HTMLInputElement;
    const btn = document.getElementById('btn-download') as HTMLButtonElement;
    input.value = 'https://www.youtube.com/playlist?list=PL123';

    let countCalls = 0;
    h.invoke.mockImplementation(async (cmd) => {
      if (cmd === 'playlist_count_cmd') { countCalls += 1; return { count: 3 }; }
      return null;
    });

    const addSpy = vi.spyOn(document, 'addEventListener');
    btn.click();
    await vi.waitFor(() => {
      expect(document.getElementById('pl-overlay')?.classList.contains('hidden')).toBe(false);
    });
    expect(btn.disabled).toBe(true);
    const signals = addSpy.mock.calls
      .filter((c) => c[0] === 'keydown')
      .map((c) => (c[2] as AddEventListenerOptions | undefined)?.signal)
      .filter(Boolean);
    expect(signals.length).toBeGreaterThan(0);
    const sig = signals[signals.length - 1]!;
    expect(sig.aborted).toBe(false);

    document.getElementById('pl-cancel')!.click();
    await vi.waitFor(() => {
      expect(document.getElementById('pl-overlay')?.classList.contains('hidden')).toBe(true);
    });
    expect(sig.aborted).toBe(true);
    expect(countCalls).toBe(1);
  });

  it('applyLang re-reads hl.lang and keeps settings tab icons intact (F-P1-32, F-P1-33)', () => {
    mountApp();
    localStorage.setItem('hl.lang', 'en');
    applyLang();
    expect(document.documentElement.lang).toBe('en');
    expect(document.documentElement.dir).toBe('ltr');

    for (const btn of Array.from(document.querySelectorAll('#settings-tabs > button[data-tab-btn]'))) {
      expect(btn.hasAttribute('data-i18n')).toBe(false);
      const span = btn.querySelector<HTMLElement>('.material-symbols-outlined');
      expect(span).not.toBeNull();
      expect(span!.textContent!.trim().length).toBeGreaterThan(0);
      expect(btn.querySelector('[data-i18n]')?.textContent?.trim().length).toBeGreaterThan(0);
    }

    const called = vi.fn(async () => {});
    setLangPersistHook(called);
    wireLang();
    document.querySelector<HTMLButtonElement>('#lang-toggle button[data-lang="ar"]')!.click();
    expect(localStorage.getItem('hl.lang')).toBe('ar');
    expect(called).toHaveBeenCalledTimes(1);
    setLangPersistHook(null as unknown as () => Promise<void>);
  });

  it('safePushLog swallows rejected invoke (F-P1-34)', async () => {
    h.invoke.mockRejectedValueOnce(new Error('ipc down'));
    expect(() => safePushLog('error', 'test')).not.toThrow();
    await Promise.resolve();
  });

  it('settingsScreen toggles aria-expanded, closes on Escape, and supports ArrowDown/ArrowUp (F-P2-30)', () => {
    mountApp();
    const doc = document;
    wireSettingsScreen(doc);
    openSettingsScreen(doc);
    expect(document.getElementById('btn-settings')?.getAttribute('aria-expanded')).toBe('true');

    const tabs = Array.from(document.querySelectorAll<HTMLButtonElement>('#settings-tabs [data-tab-btn]'));
    tabs[0].focus();
    tabs[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
    expect(tabs[1].getAttribute('aria-selected')).toBe('true');

    // Escape does NOT close settings while another modal overlay is open
    document.getElementById('tg-overlay')?.classList.remove('hidden');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('settings-menu')?.classList.contains('hidden')).toBe(false);

    // Closing modal lets Escape close settings
    document.getElementById('tg-overlay')?.classList.add('hidden');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(document.getElementById('settings-menu')?.classList.contains('hidden')).toBe(true);
    expect(document.getElementById('btn-settings')?.getAttribute('aria-expanded')).toBe('false');
    closeSettingsScreen(doc);
  });

  it('runProbe rejects stale completions and renders flags safely via DOM (F-P2-29)', async () => {
    mountApp();
    let resolveSlow!: (v: unknown) => void;
    let probeCalls = 0;
    h.invoke.mockImplementation((cmd) => {
      if (cmd === 'path_exists') return Promise.resolve(true);
      if (cmd === 'path_is_dir') return Promise.resolve(false);
      if (cmd === 'probe_media') {
        probeCalls += 1;
        if (probeCalls === 1) return new Promise((res) => { resolveSlow = res; });
        return Promise.resolve({
          has_audio: true,
          has_video: true,
          height: 1080,
          audio_disguised_as_video: true,
          video_is_cover_art: true,
        });
      }
      return Promise.resolve(null);
    });

    const p1 = runProbe('C:\\Music\\stale.mp3');
    await vi.waitFor(() => {
      expect(resolveSlow).toBeDefined();
    });
    const p2 = runProbe('C:\\Music\\fresh.mp3');
    const res2 = await p2;
    expect(res2).not.toBeNull();
    resolveSlow({ has_audio: true, has_video: false, height: null });
    const res1 = await p1;
    expect(res1).toBeNull();
    const verdict = document.getElementById('media-verdict')!;
    const flagSpan = verdict.querySelector('span.block');
    expect(flagSpan?.textContent).toContain(i18n.ar.probe_flag_disguised);
    expect(flagSpan?.textContent).toContain(i18n.ar.probe_flag_cover);
  });
});
