/* ── مالك 2026-11-24/٩-١٠ — قوائم التشغيل: القرار وحلقة التحميل (نقية) ────
 *
 * **الطلب الحرفي**: وضع رابط قائمة تشغيل يظهر نافذة بعدد الفيديوهات وهل
 * يريد تحميلها جميعاً + تحميل الكل + حقن مباشر في طابور المعالجة + حذف
 * الملف المؤقت بعد المعالجة (والفيديو الموجود مسبقاً لا يُمس — قاعدة
 * الخلف القائمة مُختبرة في lib.rs: tracked_download_taken_exactly_once).
 *
 * **المُفسِدان**: قلبُ عتبة القرار (القائمة الواحدة تفتح حواراً) وعتبة
 * الفشل المتتالي (2 بدل 3) — كلاهما يُسقط اختباره.
 */
import { describe, expect, it } from 'vitest';
import { PLAYLIST_MAX_CONSEC_FAILS, playlistDecision, playlistLoopStop } from '../queue';

describe('مالك 2026-11-24/٩ — قرار نافذة قائمة التشغيل', () => {
  it('عدّ ≤ 1 ⇒ مسار اليوم حرفياً (لا حوار)', () => {
    expect(playlistDecision(0)).toBe('single');
    expect(playlistDecision(1)).toBe('single');
  });
  it('عدّ > 1 ⇒ نافذة التأكيد', () => {
    expect(playlistDecision(2)).toBe('ask');
    expect(playlistDecision(50)).toBe('ask');
  });
  it('المُفسِد: عتبة مقلوبة (≤1 يفتح حواراً) ⇒ يُسقط', () => {
    // النسخة المُفسَّدة تقلب الشرط: القائمة الواحدة تُسأل والقائمتان تمران.
    const mutant = (c: number) => (c > 1 ? 'single' : 'ask');
    expect(playlistDecision(1)).not.toBe(mutant(1));
    expect(playlistDecision(2)).not.toBe(mutant(2));
  });
});

describe('مالك 2026-11-24/٩-١٠ — متى تتوقف حلقة التحميل', () => {
  it('إلغاءٌ صريح ⇒ توقف فوراً (علم الخلف لا نصّ)', () => {
    expect(playlistLoopStop(0, true)).toBe(true);
  });
  it(`الفشل المتتالي يصل ${PLAYLIST_MAX_CONSEC_FAILS} ⇒ توقف — وأقل منه ⇒ استمرار (معنى الدفعة)`, () => {
    expect(playlistLoopStop(PLAYLIST_MAX_CONSEC_FAILS, false)).toBe(true);
    expect(playlistLoopStop(PLAYLIST_MAX_CONSEC_FAILS + 5, false)).toBe(true);
    expect(playlistLoopStop(PLAYLIST_MAX_CONSEC_FAILS - 1, false)).toBe(false);
    expect(playlistLoopStop(0, false)).toBe(false);
  });
  it('المُفسِد: عتبة 2 بدل 3 ⇒ يُسقط', () => {
    // النسخة المُفسَّدة تتوقف عند فشلين متتاليين بدل ثلاثة.
    const mutant = (f: number, c: boolean) => c || f >= 2;
    expect(playlistLoopStop(2, false)).not.toBe(mutant(2, false));
  });
});
