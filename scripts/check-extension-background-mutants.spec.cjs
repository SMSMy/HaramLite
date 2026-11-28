/* مُفسَّدات حارس سلوك `background.js` — تُزرع في حاكم المُفسَّدات بـ`--spec`:
 *   node scripts/check-extension-mutants.cjs --spec scripts/check-extension-background-mutants.spec.cjs
 *
 * العقد: **كل مُفسَّد أدناه يجب أن يُسقط الحارس** (`scripts/check-extension-background.cjs`)
 * — مُفسَّد يمرّ = ثقبٌ مؤكَّد في الحارس. والمُفسَّد تغييرٌ سلوكي حقيقي يُطبَّق
 * **في الذاكرة** على `browser-extension/background.js` لا على القرص.
 *
 * العائلات: هـ1 (المطابقة بالمعرّف · علم dead · حصر الانقطاع) · هـ2 (السقف) ·
 * هـ3 (فحص المرسل) · هـ4 (فحص المخطط) · هـ5 (الحقل الميت ts — مُفسَّده إعادته).
 */
const path = require('path');

module.exports = {
  content: path.join(__dirname, '..', 'browser-extension', 'background.js'),
  guard: path.join(__dirname, 'check-extension-background.cjs'),
  mutants: [
    // هـ1: الثقب الأصلي — المطابقة بالمعرّف تُستبدل بـ«الأقدم انتظاراً» فيرجع
    // «ردّ قديم يحلّ التالي» (القبول المسمّى للبند).
    ['هـ1: ردّ قديم يحلّ التالي (المطابقة بالمعرّف ⟶ الأقدم انتظاراً)',
      (s) => s.replace('pending.get(resp.id) // الردّ يُطابَق بمعرّف طلبِه وحده',
                       'oldestPendingOf(p) // مُفسَّد: بالترتيب لا بالمعرّف')],
    // هـ1: بلا معرّف في الرسالة المرسلة يعود كل شيء إلى طابور الترتيب الأعمى.
    ['هـ1: حذف معرّف الطلب من الرسالة المرسلة',
      (s) => s.replace('const wire = Object.assign({}, message, { id });', 'const wire = message;')],
    // هـ1: بلا علم dead يصل ردّ المنفذ الميت المتأخر ويُخادع القياس.
    ['هـ1: حذف علم dead من مسار المهلة',
      (s) => s.replace('          p.dead = true;\n', '')],
    // هـ1: انقطاعٌ متأخر لمنفذ ميت لا يرفض طلبات المنفذ الجديد — حصرُ المنفذ
    // في حلقة الانقطاع هو ما يمنع ذلك؛ حذفه يعيد التسريب عبر المنافذ.
    ['هـ1: انقطاع المنفذ يرفض طلبات الجميع (بلا حصر بمنفذه)',
      (s) => s.replace('        if (entry.port !== p) continue; // طلبات المنفذ الجديد ليست لهذا الموت\n', '')],
    // هـ2: بلا سقف تنمو الخريطة بلا حدّ — المطرود يجب أن يعيد الإرسال.
    ['هـ2: رفع سقف lastSend إلى ما لا نهاية',
      (s) => s.replace('const LAST_SEND_CAP = 50;', 'const LAST_SEND_CAP = Infinity;')],
    // هـ3: كل مرسلٍ مقبول — الرفض الصريح للمرسل الغريب يسقط.
    ['هـ3: فحص المرسل مقطوع (كل مرسل مقبول)',
      (s) => s.replace('function senderAllowed(sender) {',
                       'function senderAllowed(sender) {\n  return true; // مُفسَّد')],
    // م2 / إ5: عكس الترتيب (فحص sender.tab قبل أصل الإضافة) يرفض صفحة الإضافة المفتوحة تبويباً.
    ['هـ3ب: فحص sender.tab قبل أصل الإضافة ⇒ يرفض التبويب الإضافي (عطل م2)',
      (s) => s.replace(
        "  if (url.indexOf('chrome-extension://' + chrome.runtime.id + '/') === 0\n    || url.indexOf('moz-extension://') === 0) {\n    return true;\n  }\n  if (sender.tab) {\n    return /^https?:\\/\\/([a-z0-9-]+\\.)*youtube\\.com\\//i.test(url);\n  }\n  return false;",
        "  if (sender.tab) {\n    return /^https?:\\/\\/([a-z0-9-]+\\.)*youtube\\.com\\//i.test(url);\n  }\n  return url.indexOf('chrome-extension://' + chrome.runtime.id + '/') === 0 || url.indexOf('moz-extension://') === 0;"
      )],
    // إ10 (فرضية 8أ): التغاضي عن غياب sender.id يسمح بانتحال moz-extension:// بلا معرّف.
    ['هـ3ج: السماح بغياب sender.id يمرّر moz-extension:// بلا هوية (فرضية 8)',
      (s) => s.replace(
        '  if (sender.id !== chrome.runtime.id) return false;',
        '  if (sender.id && sender.id !== chrome.runtime.id) return false;'
      )],
    // إ10 (فرضية 1): إرسال ping وإسقاط resp يحرم المنبثق من استئناف الحالة.
    ['إ10-ف1: معالج status يعود إلى ping بلا resp (فرضية 1)',
      (s) => s.replace(
        '    sendNative({ type: \'status\' })\n      .then((r) => sendResponse({ ok: true, resp: r }))',
        '    sendNative({ type: \'ping\' })\n      .then(() => sendResponse({ ok: true }))'
      )],
    // هـ4: أي مخططٍ يمرّ — javascript:/file: تُرسل ثانيةً.
    ['هـ4: فحص المخطط مقطوع (أي رابط يمرّ)',
      (s) => s.replace("return (typeof raw === 'string' && /^https?:\\/\\/\\S/i.test(raw)) ? raw : null;",
                       "return typeof raw === 'string' ? raw : null;")],
    // م3 / إ3: فحص المخطط في send معطَّل رغم بقائه في urlFor.
    ['هـ4ب: معالج send يُمرّر غير http(s) رغم فحص urlFor (عطل م3)',
      (s) => s.replace("    const url = httpUrl(msg.url);\n    if (!url) {\n      sendResponse({ ok: false, error: 'unsupported url scheme' });\n      return undefined;\n    }\n",
                       "    const url = msg.url; // مُفسَّد م3\n")],
    // هـ5: الحقل الميت يعود إلى حمولة الرابط.
    ['هـ5: إعادة ts الميت إلى حمولة الرابط',
      (s) => s.replace("const link = { type: 'link', url }; // هـ5: بلا ts — الحقل الميت (لا يقرؤه المضيف قط)",
                       "const link = { type: 'link', url, ts: Date.now() };")],
  ],
};
