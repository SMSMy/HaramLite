/* ── ج2 (0.3.0) — واجهة تأكيد عنوان خادم تيليجرام عند الحفظ ─────────────────
 * يقيس نصف الواجهة من العقد المشترك (نصف Rust يملكه اختبارا
 * `j2_the_local_url_gate_refuses_external_without_confirmation` و
 * `j2_file_path_never_leaves_the_working_folder` في telegram.rs):
 *
 *   ١) عنوان خارجي **يتغيّر** ⇒ `window.confirm` قبل الدفع؛ الرفض (وأي حوار
 *      مكتوم/فاشل — كل قيمة غير صادقة) ⇒ **لا `set_settings`**، التخزين يعود
 *      إلى آخر قيمة مؤكَّدة (قد تكون فارغة)، حدث `hl:tg-local-restored` يُبثّ
 *      للحقل في integration.ts، والدفع يُعاد بالقيمة المرتدة **بلا حوارٍ
 *      ثانية** (المرتَّدة لا تخالف المرآة).
 *   ٢) التأكيد ⇒ `set_settings` بحمولة تحمل `telegram_local_url_confirmed:
 *      true` والقيمة كما كُتبت.
 *   ٣) الرسالة بلغة القارئ: loopback نصّ التحذير المحلي، والخارجي نصّ التحذير
 *      الأقوى — كلاهما بالعنوان **المطبَّع** (ناتج تطبيع بوابة الرست نفسه).
 *      والتصنيف مطابق للبوابة: المخطط على الخام، والمنفذ يُقصّ، وIPv6 من
 *      الأقواس، والمضيف بلا حسّ حالة الأحرف.
 *   ٤) عنوان لم يتغيّر (المرآة المبذورة من الخلف) ⇒ بلا حوارٍ ولا علم — كل
 *      حفظٍ عَرَضيٍّ يمرّ، بعينها ما تفعله بوابة الرست (`new_local !=
 *      old_local` على الخام المُقصوص).
 *   ٥) `seedSettings` يبذر المرآة من حقيقة الخلف (نمط `autostartAsked`): ما
 *      في settings.json ما كان ليُحفَظ إلا عبر البوابة — فارغاً أو مؤكَّداً.
 *
 * **ما لا يقيسه** (بصراحة): لا يشغّل بوت تلغرام ولا Rust — البوابة الرستية
 * نفسها مقيسة في اختبارَيها هناك؛ وهذا الملف يقيس أن **لا عنوان خارجي متغيّر
 * يصل الخلف بلا علم التأكيد**، وأن المرتَّدة هي ما يُدفع والحقل يعكسها.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(async () => ({})),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));

/** آخر قيمة مؤكَّدة — كأنها حُفِظت في جلسة سابقة عبر البوابة. */
const CONFIRMED = 'http://127.0.0.1:8081';

let confirmSpy: ReturnType<typeof vi.spyOn>;

/** بذرة المرآة من حقيقة الخلف (نمط seedSettings). */
async function seedFrom(backend: Record<string, unknown>): Promise<void> {
  h.invoke.mockImplementation(async (cmd: string) =>
    cmd === 'get_settings' ? backend : {});
  const { seedSettings } = await import('../settings');
  await seedSettings();
}

/** كل نداءات set_settings بحمولاتها. */
const setCalls = (): { value: Record<string, unknown> }[] =>
  h.invoke.mock.calls
    .filter((c) => c[0] === 'set_settings')
    .map((c) => c[1] as { value: Record<string, unknown> });

beforeEach(() => {
  vi.useFakeTimers();
  h.invoke.mockClear();
  confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(false);
  window.localStorage.clear();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  vi.resetModules();
  window.localStorage.clear();
});

/* ── ١) لا حفظ بلا تأكيد — اتجاه الأمان ───────────────────────────────────── */
describe('ج2 · العنوان الخارجي المتغيّر لا يُحفَظ بلا تأكيد', () => {
  it('رفض الحوار ⇒ لا set_settings، التخزين يعود للمؤكَّد، الحدث يُبثّ، والدفع المُعاد بالمرتَّدة بلا حوارٍ ثانية', async () => {
    await seedFrom({ telegram_local_url: CONFIRMED });
    const { pushSettings } = await import('../settings');
    const { i18n } = await import('../i18n');
    const restored = vi.fn();
    window.addEventListener('hl:tg-local-restored', restored);

    localStorage.setItem('hl.tg_local', 'bot.example.org:8081');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);

    expect(setCalls(), 'الحفظ محجوب').toHaveLength(0);
    expect(localStorage.getItem('hl.tg_local'), 'المرتَّدة هي المؤكَّدة').toBe(CONFIRMED);
    expect(restored, 'حدث الاستعادة للحقل').toHaveBeenCalledTimes(1);
    expect(confirmSpy, 'حوارٌ واحد لا ثانية').toHaveBeenCalledTimes(1);
    expect(confirmSpy.mock.calls[0][0], 'التحذير الأقوى بالعنوان المطبَّع').toBe(
      i18n.ar.tg_local_confirm_external.replace('{url}', 'http://bot.example.org:8081'));

    // الدفع المُعاد بالقيمة المرتدة — المرتَّدة لا تخالف المرآة فلا حوارٍ ثانية.
    await vi.advanceTimersByTimeAsync(400);
    const calls = setCalls();
    expect(calls, 'دفعٌ واحد بالقيمة المرتدة').toHaveLength(1);
    expect(calls[0].value.telegram_local_url).toBe(CONFIRMED);
    expect(calls[0].value.telegram_local_url_confirmed,
      'لا علم على قيمة مؤكَّدة سلفاً').toBeUndefined();

    window.removeEventListener('hl:tg-local-restored', restored);
  });

  it('حوار مكتوم (confirm يعيد undefined) ⇒ حفظ محجوب واستعادة', async () => {
    await seedFrom({ telegram_local_url: CONFIRMED });
    const { pushSettings } = await import('../settings');
    confirmSpy.mockReturnValue(undefined);
    localStorage.setItem('hl.tg_local', 'bot.example.org:8081');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(setCalls(), 'الحفظ محجوب').toHaveLength(0);
    expect(localStorage.getItem('hl.tg_local')).toBe(CONFIRMED);
  });

  it('لا مؤكَّد سلفاً + رفض ⇒ التخزين يُفرَّغ والدفع المُعاد يُرسل فارغاً (سحابة)', async () => {
    const { pushSettings } = await import('../settings');
    confirmSpy.mockReturnValue(false);
    localStorage.setItem('hl.tg_local', 'bot.example.org:8081');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    await vi.advanceTimersByTimeAsync(400);
    const calls = setCalls();
    expect(calls, 'دفعٌ واحد بالفراغ').toHaveLength(1);
    expect(calls[0].value.telegram_local_url).toBe('');
    expect(localStorage.getItem('hl.tg_local')).toBe('');
  });

  it('تأكيد قيمة ثم تغييرٍ ثانٍ مرفوض ⇒ العودة إلى المؤكَّدة الأخيرة لا الأولى', async () => {
    const { pushSettings } = await import('../settings');
    confirmSpy.mockReturnValue(true);
    localStorage.setItem('hl.tg_local', 'bot1.example.org');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(setCalls()).toHaveLength(1);

    confirmSpy.mockReturnValue(false);
    localStorage.setItem('hl.tg_local', 'bot2.example.org');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(localStorage.getItem('hl.tg_local'), 'العودة إلى المؤكَّدة الأخيرة')
      .toBe('bot1.example.org');
    const last = setCalls().at(-1)!;
    expect(last.value.telegram_local_url).toBe('bot1.example.org');
  });
});

/* ── ٢) التأكيد يمرّ بالعلم ────────────────────────────────────────────────── */
describe('ج2 · التأكيد ⇒ set_settings بالعلم والقيمة كما كُتبت', () => {
  it('خارجي متغيّر + تأكيد ⇒ telegram_local_url_confirmed=true', async () => {
    const { pushSettings } = await import('../settings');
    confirmSpy.mockReturnValue(true);
    localStorage.setItem('hl.tg_local', 'bot.example.org:8081');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    const calls = setCalls();
    expect(calls).toHaveLength(1);
    expect(calls[0].value.telegram_local_url).toBe('bot.example.org:8081');
    expect(calls[0].value.telegram_local_url_confirmed).toBe(true);
    expect(confirmSpy).toHaveBeenCalledTimes(1);
  });

  it('عنوان لم يتغيّر (المرآة المبذورة) ⇒ بلا حوارٍ ولا علم — كل حفظٍ عَرَضيٍّ يمرّ', async () => {
    await seedFrom({ telegram_local_url: CONFIRMED });
    const { pushSettings } = await import('../settings');
    localStorage.setItem('hl.tg_local', CONFIRMED);
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    const calls = setCalls();
    expect(calls).toHaveLength(1);
    expect(calls[0].value.telegram_local_url_confirmed,
      'لا علم — البوابة لا تُحكَم عند عدم التغيّر').toBeUndefined();
    expect(confirmSpy, 'بلا حوار').not.toHaveBeenCalled();
  });
});

/* ── ٣) التصنيف: loopback تحذيراً والخارجي تحذيراً أقوى ───────────────────── */
describe('ج2 · التصنيف مطابق لبوابة الرست', () => {
  it('loopback (127.0.0.1:8081 بلا مخطط) ⇒ نصّ التحذير المحلي بالعنوان المطبَّع والعلم مع التأكيد', async () => {
    const { pushSettings } = await import('../settings');
    const { i18n } = await import('../i18n');
    confirmSpy.mockReturnValue(true);
    localStorage.setItem('hl.tg_local', '127.0.0.1:8081');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy).toHaveBeenCalledTimes(1);
    expect(confirmSpy.mock.calls[0][0], 'المنفذ بقي في العرض والنصّ هو المحلي').toBe(
      i18n.ar.tg_local_confirm_loopback.replace('{url}', 'http://127.0.0.1:8081'));
    expect(setCalls()[0].value.telegram_local_url_confirmed).toBe(true);
  });

  it('localhost و[::1]:9090 من الأقواس ⇒ loopback، وftp:// خارجي (والرست سيرفضه لا هي)', async () => {
    const { pushSettings } = await import('../settings');
    const { i18n } = await import('../i18n');
    confirmSpy.mockReturnValue(true);

    localStorage.setItem('hl.tg_local', 'localhost');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy.mock.calls.at(-1)![0]).toBe(
      i18n.ar.tg_local_confirm_loopback.replace('{url}', 'http://localhost'));

    localStorage.setItem('hl.tg_local', '[::1]:9090');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy.mock.calls.at(-1)![0], 'IPv6 من الأقواس ⇒ loopback').toBe(
      i18n.ar.tg_local_confirm_loopback.replace('{url}', 'http://[::1]:9090'));

    confirmSpy.mockClear();
    confirmSpy.mockReturnValue(false);
    h.invoke.mockClear(); // نعدّ نداءات جزء ftp وحده — دفعا loopback السابقان مؤكَّدان
    localStorage.setItem('hl.tg_local', 'ftp://bot.example.org');
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy.mock.calls.at(-1)![0],
      'مخطط غير http/https ⇒ تحذير الأقوى (والرست هو السلطة التي ترفضه)').toBe(
      i18n.ar.tg_local_confirm_external.replace('{url}', 'ftp://bot.example.org'));
    expect(setCalls(), 'رفض ⇒ محجوب').toHaveLength(0);
  });
});

/* ── ٤) بذرة المرآة من حقيقة الخلف ────────────────────────────────────────── */
describe('ج2 · seedSettings يبذر المرآة (نمط autostartAsked)', () => {
  it('telegram_local_url من الخلف ⇒ لا حوار على القيمة نفسها ولا علم في الحمولة', async () => {
    await seedFrom({ telegram_local_url: CONFIRMED });
    const { pushSettings } = await import('../settings');
    localStorage.setItem('hl.tg_local', CONFIRMED);
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy, 'القيمة المبذورة لا تُسأل من جديد').not.toHaveBeenCalled();
    const calls = setCalls();
    expect(calls).toHaveLength(1);
    expect(calls[0].value.telegram_local_url_confirmed).toBeUndefined();
  });

  it('قيمة الخلف بفراغات طرفية تُبذر مقصوصة', async () => {
    await seedFrom({ telegram_local_url: `  ${CONFIRMED}  ` });
    const { pushSettings } = await import('../settings');
    localStorage.setItem('hl.tg_local', CONFIRMED);
    pushSettings();
    await vi.advanceTimersByTimeAsync(400);
    expect(confirmSpy).not.toHaveBeenCalled();
  });
});
