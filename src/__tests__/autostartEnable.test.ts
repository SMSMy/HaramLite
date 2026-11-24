/* ── مالك 2026-11-24/١١ — التشغيل مع ويندوز: تفعيل تلقائي نظيف ──────────
 *
 * **الطلب الحرفي**: «يجب ان يكون مفعلا تلقائيا ولاكن نظيفه مع خيارات التثبيت».
 *  • التثبيت يكتب مفتاح Run بنفسه (src-tauri/hooks.nsh POSTINSTALL — بنفس
 *    الاسم وسطر الأمر الذي تكتبه autostart.rs حرفياً) ويُنظِّفه عند الإزالة.
 *  • بقية الإقلاعات: `enableAutostartOnce` يُفعِّل **صامتةً** ما دام صاحبه
 *    لم يقرر — وقرارُ الإطفاء يُحترم (العلم يمنع العودة فوقه).
 *  • نافذة السؤال وأسلاكها حُذفت (لا سطح ميت).
 *
 * **المُفسِّد**: قلبُ الشرط (المُسأل يُعاد تفعيله والمُهمَل يُترك) — يُسقط.
 */
import { describe, expect, it } from 'vitest';
import { autostartEnableNeeded } from '../integration';

describe('مالك 2026-11-24/١١ — التفعيل الصامت مرة واحدة', () => {
  it('لم يُسأل والخيار مطفأ ⇒ يُفعَّل صامتةً', () => {
    expect(autostartEnableNeeded(false, false)).toBe(true);
  });
  it('قرار المستخدم (سُئل أو اختار) ⇒ لا عودة فوقه', () => {
    expect(autostartEnableNeeded(true, false)).toBe(false); // أطفأه سابقاً
    expect(autostartEnableNeeded(true, true)).toBe(false);
  });
  it('مفعّل أصلاً (كتبه المثبّت) ⇒ لا كتابة ثانية', () => {
    expect(autostartEnableNeeded(false, true)).toBe(false);
  });
  it('المُفسِد: الشرط مقلوب ⇒ يُسقط', () => {
    const mutant = (asked: boolean, on: boolean) => asked || on;
    expect(autostartEnableNeeded(false, false)).not.toBe(mutant(false, false));
    expect(autostartEnableNeeded(true, false)).not.toBe(mutant(true, false));
  });
});
