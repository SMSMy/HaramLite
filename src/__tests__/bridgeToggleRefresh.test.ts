/* ── ١-ج · تبديل مفتاح الجسر يُحدّث الحالة فوراً ──────────────────────────
 *
 * **العلّة المقيسة**: `applyBridge` (integration.ts) كانت لا تنادي
 * `refreshBridgeExt` بعد التبديل ⇒ الحالة تبقى على قراءة قديمة حتى
 * الإقلاع التالي (أو فتح تبويب يستدعي refresh).
 *
 * **الإصلاح**: `await refreshBridgeExt()` بعد نجاح التبديل **و** بعد
 * مسار الفشل (الحالة الحقيقية بعد محاولة التراجع).
 *
 * **المُفسِد**: إزالة نداء `refreshBridgeExt` من `applyBridge` ⇒ يُسقط
 * الاختبار (الحالة لا تتحدّث عند التبديل).
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';
import indexHtml from '../../index.html?raw';

const h = vi.hoisted(() => ({
  // بلا نوع مُستنتَج: `vi.fn(async () => null)` يستنتج `Promise<null>` فيرفض
  // `mockImplementation` التي تعيد حمولات أخرى — خطأ `tsc` لم تُسقطه vitest.
  invoke: vi.fn(),
  listen: vi.fn(async () => () => {}),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn(async () => undefined) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: h.listen }));

import { wireBridge } from '../integration';
import { seedSettings } from '../settings';
import { wireSettings } from '../settingsPanel';

function mountApp(): void {
  document.body.innerHTML = (new DOMParser().parseFromString(indexHtml as string, 'text/html')).body.innerHTML;
}

const status = (): HTMLElement => document.getElementById('bridge-ext-status') as HTMLElement;
const cb = (): HTMLInputElement => document.getElementById('setting-bridge') as HTMLInputElement;

describe('١-ج · applyBridge تستدعي refreshBridgeExt بعد التبديل', () => {
  beforeEach(() => {
    h.invoke.mockClear();
    localStorage.clear();
    mountApp();
  });

  it('تبديل المفتاح من 0 إلى 1 ⇒ الحالة تتحدّث (نداء bridge_status بعد التبديل)', async () => {
    // الحالة قبل التبديل: موقوف.
    const before = {
      enabled: false,
      extension_now: false,
      extension_seen: false,
      extension_minutes_ago: null,
      extension_days_ago: null,
    };
    const after = {
      enabled: true,
      extension_now: true,
      extension_seen: true,
      extension_minutes_ago: 0,
      extension_days_ago: 0,
    };
    let phase: 'before' | 'after' = 'before';
    let statusCalls = 0;
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'bridge_status') {
        statusCalls += 1;
        return phase === 'before' ? before : after;
      }
      return 'ok';
    });

    wireBridge();
    await new Promise((r) => setTimeout(r, 0)); // init async
    expect(status().textContent, 'الحالة الابتدائية').toContain('الجسر موقوف');

    // التبديل: المفتاح على، والحالة ستُقرأ بعدها.
    phase = 'after';
    const callsBeforeToggle = statusCalls;
    cb().checked = true;
    cb().dispatchEvent(new Event('change', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));

    expect(
      statusCalls,
      'لا نداء bridge_status بعد التبديل — refreshBridgeExt غير مُستدعاة',
    ).toBeGreaterThan(callsBeforeToggle);
    expect(status().textContent, 'الحالة لم تتحدّث بعد التبديل').toContain('متصلة الآن');
  });

  it('المُفسِد: بلا refresh بعد التبديل تبقى الحالة «موقوف» رغم enabled=true', async () => {
    // هذا يثبت أن التحديث يأتي من refresh بعد applyBridge لا من مكان آخر.
    const off = {
      enabled: false,
      extension_now: false,
      extension_seen: false,
      extension_minutes_ago: null,
      extension_days_ago: null,
    };
    const on = {
      enabled: true,
      extension_now: true,
      extension_seen: true,
      extension_minutes_ago: 0,
      extension_days_ago: 0,
    };
    let phase: 'off' | 'on' = 'off';
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'bridge_status') return phase === 'off' ? off : on;
      return 'ok';
    });
    wireBridge();
    await new Promise((r) => setTimeout(r, 0));
    expect(status().textContent).toContain('الجسر موقوف');

    phase = 'on';
    cb().checked = true;
    cb().dispatchEvent(new Event('change', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));

    // لو نُزع refreshBridgeExt من applyBridge سيبقى النصّ «الجسر موقوف» —
    // وهذا هو المُفسِد: الاختبار الأول يطلبه «متصلة الآن» فيسقط.
    expect(status().textContent, 'المُفسِد: الحالة قديمة بعد التبديل').not.toContain('الجسر موقوف');
    expect(status().textContent).toContain('متصلة الآن');
  });
});

/* ── بلاغ المالك 2026-11-24 · «الجسر موقوف» رغم عمل الإضافة ────────────────
 * `index.html` يشحن نصاً ساكناً في `#bridge-ext-status`، والصفّ كان لا يُقرأ
 * من الخلف إلّا عند تبديل المفتاح أو صدى إعدادات يغيّر `bridge_enabled` —
 * ففتحُ الإعدادات بلا واحد منهما يعرض النصّ الساكن كأنه حقيقة.
 * الإصلاح بموضعين: تهيئة `wireBridge` + فتح شاشة الإعدادات — وكلاهما مقيس هنا.
 */
describe('بلاغ المالك 2026-11-24 · الحالة تُقرأ من الخلف عند التهيئة وعند فتح الإعدادات', () => {
  const connected = {
    enabled: true,
    extension_now: true,
    extension_seen: true,
    extension_minutes_ago: 0,
    extension_days_ago: 0,
  };
  const cudaStatus = {
    nvidia: true,
    cuda: false,
    provider: 'DirectML',
    provider_known: true,
  };

  beforeEach(() => {
    h.invoke.mockClear();
    localStorage.clear();
    mountApp();
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'bridge_status') return connected;
      if (cmd === 'cuda_status') return cudaStatus;
      if (cmd === 'get_settings' || cmd === 'set_settings' || cmd === 'autostart_status' || cmd === 'telegram_status') {
        return { enabled: true, autostart_asked: true, telegram_enabled: false };
      }
      return 'ok';
    });
  });

  it('تهيئة wireBridge ⇒ الصفّ يُرسم من bridge_status فوراً لا يبقى ساكناً', async () => {
    wireBridge();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    // المُفسِد: بلا refreshBridgeExt في التهيئة يبقى النصّ الساكن «الجسر موقوف»
    // رغم أن bridge_status يقول متصلة — وهذا هو العطل الميداني بالضبط.
    expect(status().textContent, 'التهيئة تقرأ الخلف — لا نصّ ساكن').toContain('متصلة الآن');
  });

  it('فتح شاشة الإعدادات ⇒ الصفّ يُقرأ من جديد (نداء bridge_status إضافي)', async () => {
    wireBridge();
    wireSettings();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const callsAfterInit = h.invoke.mock.calls.filter(([c]) => c === 'bridge_status').length;
    expect(callsAfterInit, 'التهيئة قرأت الخلف').toBeGreaterThan(0);

    document.getElementById('btn-settings')?.dispatchEvent(new Event('click', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const callsAfterOpen = h.invoke.mock.calls.filter(([c]) => c === 'bridge_status').length;
    // المُفسِد: بلا refreshBridgeExt في معالج الفتح لا يزيد عدد النداءات —
    // والصفّ يظل على قراءة الإقلاع وإن تغيّرت الحقيقة بعده.
    expect(callsAfterOpen, 'فتح الشاشة يقرأ الخلف من جديد').toBeGreaterThan(callsAfterInit);
  });
});

describe('تفعيل التكامل مع المتصفح افتراضياً ومزامنته من الخلف', () => {
  beforeEach(() => {
    h.invoke.mockClear();
    localStorage.clear();
    mountApp();
  });

  it('seedSettings تصحح hl.bridge=0 العالق من حقيقة الخلف bridge_enabled=true وwireBridge يبدأ مفعّلاً', async () => {
    localStorage.setItem('hl.bridge', '0');
    h.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_settings') {
        return { bridge_enabled: true, bridge_auto_asked: true };
      }
      if (cmd === 'bridge_status') {
        return {
          enabled: true,
          extension_now: false,
          extension_seen: false,
          extension_minutes_ago: null,
          extension_days_ago: null,
        };
      }
      return 'ok';
    });

    await seedSettings();
    expect(localStorage.getItem('hl.bridge')).toBe('1');

    wireBridge();
    expect(cb().checked).toBe(true);
    await new Promise((r) => setTimeout(r, 0));
    expect(cb().checked).toBe(true);
  });
});
