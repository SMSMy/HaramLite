import { beforeEach, describe, expect, it, vi } from 'vitest';
import indexHtml from '../../index.html?raw';

type EventHandler = (ev: { payload?: unknown }) => void;

const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(async () => null),
  openUrl: vi.fn<(url: string) => Promise<void>>(async () => undefined),
  check: vi.fn<() => Promise<{ downloadAndInstall: (cb: (ev: any) => void) => Promise<void> } | null>>(async () => null),
  listeners: new Map<string, EventHandler>(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (event: string, cb: EventHandler) => {
    h.listeners.set(event, cb);
    return () => {
      h.listeners.delete(event);
    };
  }),
}));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: h.openUrl }));
vi.mock('@tauri-apps/plugin-updater', () => ({ check: h.check }));

import { applyUpdateAvailable, installAvailableUpdate, wireUpdateCheck } from '../aboutUpdate';

function mountApp(): void {
  const doc = new DOMParser().parseFromString(indexHtml as string, 'text/html');
  document.body.innerHTML = doc.body.innerHTML;
  document.body.className = '';
}

describe('البند 4 و5 · المُحدِّث المباشر وإشعار التحديث', () => {
  beforeEach(() => {
    h.invoke.mockReset();
    h.openUrl.mockReset();
    h.check.mockReset();
    h.listeners.clear();
    mountApp();
  });

  it('وجود مهام نشطة يمنع التحديث المباشر ويعرض رسالة واضحة دون استدعاء check()', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      if (cmd === 'active_jobs') return [{ id: 1, label: 'test' }];
      return null;
    });

    await installAvailableUpdate('https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1');

    expect(h.check).not.toHaveBeenCalled();
    expect(h.openUrl).not.toHaveBeenCalled();
    const status = document.getElementById('update-status');
    expect(status?.classList.contains('hidden')).toBe(false);
    expect(status?.textContent).toContain('مهام معالجة نشطة');
  });

  it('النسخة المحمولة تفتح صفحة التنزيل بالمتصفح مباشرة دون استدعاء check()', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return true;
      return null;
    });

    const url = 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1';
    await installAvailableUpdate(url);

    expect(h.check).not.toHaveBeenCalled();
    expect(h.openUrl).toHaveBeenCalledWith(url);
  });

  it('النسخة المثبّتة بلا مهام نشطة تُنزّل مع تحديث التقدّم ثم تنادي relaunch_app', async () => {
    const order: string[] = [];
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      if (cmd === 'active_jobs') return [];
      if (cmd === 'prepare_for_update') order.push('prepare_for_update');
      if (cmd === 'relaunch_app') order.push('relaunch_app');
      return null;
    });
    const downloadAndInstall = vi.fn(async (cb: (ev: any) => void) => {
      order.push('downloadAndInstall');
      cb({ event: 'Started', data: { contentLength: 200 } });
      cb({ event: 'Progress', data: { chunkLength: 100 } });
      expect((document.getElementById('update-progress') as HTMLProgressElement).value).toBe(50);
      cb({ event: 'Progress', data: { chunkLength: 100 } });
      cb({ event: 'Finished', data: {} });
    });
    h.check.mockResolvedValue({ downloadAndInstall });

    await installAvailableUpdate('https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1');

    expect(h.check).toHaveBeenCalledOnce();
    expect(downloadAndInstall).toHaveBeenCalledOnce();
    expect(order).toEqual(['prepare_for_update', 'downloadAndInstall', 'relaunch_app']);
    expect((document.getElementById('update-progress') as HTMLProgressElement).value).toBe(100);
    expect(h.invoke).toHaveBeenCalledWith('relaunch_app');
    expect(h.openUrl).not.toHaveBeenCalled();
  });

  it('فشل أمر is_portable يعتمد الوضع الآمن (محمولة) ويفتح صفحة التنزيل دون نداء check()', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') throw new Error('ipc unavailable');
      return null;
    });

    const url = 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1';
    await installAvailableUpdate(url);

    expect(h.check).not.toHaveBeenCalled();
    expect(h.openUrl).toHaveBeenCalledWith(url);
  });

  it('بانر التحديث في النسخة المحمولة يعرض نص التنزيل ويفتح المتصفح مباشرة بلا انتقال للإعدادات', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return true;
      return null;
    });
    wireUpdateCheck();

    const url = 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1';
    await applyUpdateAvailable(
      {
        current: '0.3.0',
        latest: '0.3.1',
        update_available: true,
        download_url: url,
        error: null,
        from_cache: false,
      },
      false,
    );

    const bannerBtn = document.getElementById('btn-update-banner-install')!;
    expect(bannerBtn.textContent).toContain('فتح صفحة التنزيل');
    bannerBtn.click();
    await new Promise((r) => setTimeout(r, 0));

    expect(document.body.classList.contains('settings-mode')).toBe(false);
    expect(h.check).not.toHaveBeenCalled();
    expect(h.openUrl).toHaveBeenCalledWith(url);
  });

  it('عند غياب أصل التحديث أو فشل check() يسقط إلى فتح صفحة التنزيل', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      if (cmd === 'active_jobs') return [];
      return null;
    });
    h.check.mockResolvedValue(null);

    const url = 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1';
    await installAvailableUpdate(url);

    expect(h.openUrl).toHaveBeenCalledWith(url);
    expect(document.getElementById('update-progress-wrap')?.classList.contains('hidden')).toBe(true);
  });

  it('الحدثان update-available و open-updates-tab يكشفان البانر ويفتحان تبويب التحديثات', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      return null;
    });
    wireUpdateCheck();

    const availCb = h.listeners.get('update-available');
    expect(availCb).toBeDefined();
    availCb?.({
      payload: {
        current: '0.3.0',
        latest: '0.3.1',
        update_available: true,
        download_url: 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1',
        error: null,
        from_cache: false,
      },
    });
    await new Promise((r) => setTimeout(r, 0));

    expect(document.getElementById('update-banner')?.classList.contains('hidden')).toBe(false);
    expect(document.getElementById('update-banner-text')?.textContent).toContain('0.3.1');
    expect(document.getElementById('btn-update-download')?.classList.contains('hidden')).toBe(false);

    const openTabCb = h.listeners.get('open-updates-tab');
    expect(openTabCb).toBeDefined();
    openTabCb?.({});
    expect(document.body.classList.contains('settings-mode')).toBe(true);
    const updatePanel = document.querySelector<HTMLElement>('.settings-tab-panel[data-tab="update"]');
    expect(updatePanel?.hasAttribute('hidden')).toBe(false);

    // التأكد من عمل applyUpdateAvailable مباشرةً
    await applyUpdateAvailable(
      {
        current: '0.3.1',
        latest: '0.3.1',
        update_available: false,
        download_url: 'https://github.com/SMSMy/HaramLite/releases/latest',
        error: null,
        from_cache: false,
      },
      false,
    );
    expect(document.getElementById('update-banner')?.classList.contains('hidden')).toBe(true);
  });

  it('الضغط على زر التحديث في الشاشة الرئيسية يبدأ التنزيل مباشرة بلا انتقال إلى الإعدادات ويعرض التقدّم في البانر', async () => {
    const order: string[] = [];
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      if (cmd === 'active_jobs') return [];
      if (cmd === 'prepare_for_update') order.push('prepare_for_update');
      if (cmd === 'relaunch_app') order.push('relaunch_app');
      return null;
    });
    const bannerWrap = () => document.getElementById('update-banner-progress-wrap')!;
    const bannerProg = () => document.getElementById('update-banner-progress') as HTMLProgressElement;
    const bannerText = () => document.getElementById('update-banner-text')!;
    const dismissBtn = () => document.getElementById('btn-update-banner-dismiss') as HTMLButtonElement;

    const downloadAndInstall = vi.fn(async (cb: (ev: any) => void) => {
      order.push('downloadAndInstall');
      expect(dismissBtn().disabled).toBe(true);
      expect(bannerWrap().classList.contains('hidden')).toBe(false);
      cb({ event: 'Started', data: { contentLength: 200 } });
      cb({ event: 'Progress', data: { chunkLength: 100 } });
      expect(bannerProg().value).toBe(50);
      expect(bannerText().textContent).toContain('50%');
      cb({ event: 'Progress', data: { chunkLength: 100 } });
      cb({ event: 'Finished', data: {} });
      expect(bannerProg().value).toBe(100);
    });
    h.check.mockResolvedValue({ downloadAndInstall });

    wireUpdateCheck();
    await applyUpdateAvailable(
      {
        current: '0.3.1',
        latest: '0.3.2',
        update_available: true,
        download_url: 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.2',
        error: null,
        from_cache: false,
      },
      false,
    );

    const bannerBtn = document.getElementById('btn-update-banner-install')!;
    bannerBtn.click();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));

    expect(document.body.classList.contains('settings-mode')).toBe(false);
    expect(order).toEqual(['prepare_for_update', 'downloadAndInstall', 'relaunch_app']);
    expect(dismissBtn().disabled).toBe(false);
    expect(h.openUrl).not.toHaveBeenCalled();
  });

  it('وجود مهام نشطة عند الضغط من الشاشة الرئيسية يبقي المستخدم في الرئيسية ويعرض الخطأ في البانر نفسه', async () => {
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'is_portable') return false;
      if (cmd === 'active_jobs') return [{ id: 1, label: 'running' }];
      return null;
    });

    wireUpdateCheck();
    await applyUpdateAvailable(
      {
        current: '0.3.1',
        latest: '0.3.2',
        update_available: true,
        download_url: 'https://github.com/SMSMy/HaramLite/releases/tag/v0.3.2',
        error: null,
        from_cache: false,
      },
      false,
    );

    document.getElementById('btn-update-banner-install')!.click();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));

    expect(document.body.classList.contains('settings-mode')).toBe(false);
    expect(h.check).not.toHaveBeenCalled();
    const bannerText = document.getElementById('update-banner-text')!;
    expect(bannerText.textContent).toContain('مهام معالجة نشطة');
    expect(bannerText.classList.contains('text-error')).toBe(true);
  });
});
