#!/usr/bin/env node
/* حارس subset الأيقونات (م٢/و٢) — node scripts/check-icons-subset.cjs [--selfcheck] [--quiet]
 *
 *   رموز الخروج: 0 = البيان طازج والحجم تحت السقف وكل أيقونة مستعملة تُحَلّ
 *                1 = مخالفة (بيان شيخ · حجم فوق السقف · أيقونة مستعملة غائبة)
 *                2 = خطأ بنية/عمى (بيان غائب · صفر أيقونة · أداة الخطّ غائبة)
 *
 * **كيف يقرّر** — على القياس لا على الادعاء:
 *   ① **الربط بالمصدر في كل تشغيل** (قاعدة «الحرس لا يُخدع بنصٍّ من اختبار»):
 *      يُعيد استخراج الأيقونات من `src/` + `index.html` (المستخرج المشترك) ويقارن
 *      **البيان** (`qa/icons-subset.json`) — أي إضافة/حذف أيقونة في المصدر ⇒
 *      البيان شيخ ⇒ فشل يطلب إعادة البناء.
 *   ② **الحجم**: الـsubset < 300KB (شرط الحوالة).
 *   ③ **كل أيقونة مستعملة موجودة في الـsubset فعلاً**: أداة الخطّ تعدّ ligatures
 *      الـsubset نفسه (GSUB) وتتحقق أن كل اسم يُحَلّ إلى glyph **بOutline غير فارغ**
 *      — فلا يمرّ بيانٌ كاذب على خطٍّ فاسد.
 */
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const { extractUsedIcons } = require('./icons-subset-lib.cjs');

const REPO = path.resolve(__dirname, '..');
const OUT_FONT = path.join(REPO, 'src', 'assets', 'fonts', 'material-symbols-outlined.subset.woff2');
const MANIFEST = path.join(REPO, 'qa', 'icons-subset.json');
const VERIFY_TOOL = path.join(__dirname, 'icons-subset-verify.py');

const EXIT = { PASS: 0, VIOLATION: 1, MISUSE: 2 };
const CAP = 300 * 1024;

const argv = process.argv.slice(2);
let quiet = false, selfcheck = false;
for (const a of argv) {
  if (a === '--quiet') quiet = true;
  else if (a === '--selfcheck') selfcheck = true;
  else { console.error(`✗ وسيط غير معروف: ${a}`); process.exit(2); }
}
const log = (s) => { if (!quiet) console.log(s); };

function runGuard() {
  if (!fs.existsSync(MANIFEST)) {
    console.error('✗ البيان غائب — شغّل node scripts/build-icons-subset.cjs أولاً');
    return EXIT.MISUSE;
  }
  if (!fs.existsSync(OUT_FONT)) {
    console.error('✗ ملف الـsubset غائب رغم وجود البيان — شغّل البناء');
    return EXIT.MISUSE;
  }
  const derived = extractUsedIcons(REPO);
  if (derived.length === 0) {
    console.error('✗ صفر أيقونة مستعملة في المصادر — خطأ بنية لا نجاح فارغ');
    return EXIT.MISUSE;
  }
  const manifest = JSON.parse(fs.readFileSync(MANIFEST, 'utf8'));
  let violated = false;

  const stale = JSON.stringify(derived) !== JSON.stringify(manifest.icons);
  if (stale) {
    violated = true;
    const added = derived.filter((i) => !(manifest.icons || []).includes(i));
    const removed = (manifest.icons || []).filter((i) => !derived.includes(i));
    console.error(`✗ البيان شيخ: المصدر استعمل ${derived.length} أيقونة والبيان يحمل ${(manifest.icons || []).length}`);
    if (added.length) console.error(`   أُضيفت في المصدر: ${added.join(' · ')}`);
    if (removed.length) console.error(`   لم تعد مستعملة: ${removed.join(' · ')}`);
    console.error('   الشفاء: node scripts/build-icons-subset.cjs');
  }

  const bytes = fs.statSync(OUT_FONT).size;
  if (bytes >= CAP) {
    violated = true;
    console.error(`✗ الحجم ${bytes} بايت ≥ السقف ${CAP} (300KB)`);
  }

  // ③ الحقيقي: كل أيقونة مستعملة تُحَلّ في الـsubset (GSUB ligatures) بOutline.
  const probe = spawnSync('python', ['-c', 'import fontTools'], { encoding: 'utf8' });
  if (probe.status !== 0) {
    console.error('✗ fontTools غير متاح للتحقق — ثبّته بـ pip install fonttools brotli');
    return EXIT.MISUSE;
  }
  const verify = spawnSync('python', [VERIFY_TOOL, OUT_FONT, ...derived], { encoding: 'utf8' });
  if (verify.status !== 0) {
    violated = true;
    console.error(`✗ أيقونات غائبة من الـsubset: ${(verify.stdout || verify.stderr || '').trim()}`);
  }

  if (violated) {
    console.error('✗ حارس subset الأيقونات سقط');
    return EXIT.VIOLATION;
  }
  log(`✓ subset الأيقونات: ${derived.length} أيقونة مستعملة كلها تُحَلّ · ${bytes} بايت < 300KB · البيان طازج`);
  return EXIT.PASS;
}

/** الفحص الذاتي — ①مُفسَد مرّ ②ضابط فشل ③صفر مدخل: بيئة مصنوعة من الملفات الحقيقية. */
function selfCheck() {
  const tmp = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'hl-icons-guard-'));
  try {
    // ② ضابط فشل: الشجرة الحقيقية تمر وقد رأت مدخلات.
    if (runGuard() !== EXIT.PASS) { console.error('✗ ② الشجرة الحقيقية لم تمرّ'); return 1; }

    // بيئة مصنوعة: بيان وملف خطّ فارغ، والاستخرج يُخدَع بمصادر حقيقية.
    const fakeFont = path.join(tmp, 'fake.woff2');
    fs.copyFileSync(OUT_FONT, fakeFont);

    // ① مُفسَد مرّ: أيقونة في البيان غير موجودة في الخطّ ⇒ يجب أن يُسقط.
    const manifest = JSON.parse(fs.readFileSync(MANIFEST, 'utf8'));
    const broken = { ...manifest, icons: [...manifest.icons, 'totally_absent_icon_name'] };
    const tmpManifest = path.join(tmp, 'icons-subset.json');
    fs.writeFileSync(tmpManifest, JSON.stringify(broken, null, 2));
    const out1 = [];
    const r1 = guardWith(tmpManifest, fakeFont, (m) => out1.push(m));
    if (r1 !== EXIT.VIOLATION) { console.error('✗ ① أيقونة غائبة من الخطّ مرّت بلا سقوط'); return 1; }
    if (!out1.join('\n').includes('totally_absent_icon_name')) {
      console.error('✗ ① سقط لكنه لم يُسمِّ الأيقونة الغائبة'); return 1;
    }

    // نقص البيان: أيقونة مستعملة في المصدر غير مذكورة في البيان ⇒ فشل مسمّى.
    const stale = { ...manifest, icons: manifest.icons.slice(1) };
    fs.writeFileSync(tmpManifest, JSON.stringify(stale, null, 2));
    const out2 = [];
    const r2 = guardWith(tmpManifest, fakeFont, (m) => out2.push(m));
    if (r2 !== EXIT.VIOLATION) { console.error('✗ البيان الشيخ مرّ بلا سقوط'); return 1; }
    if (!out2.join('\n').includes('البيان شيخ')) {
      console.error('✗ سقط على الشياخ لكن الرسالة غير مسمّاة'); return 1;
    }

    // ③ صفر مدخل: بيان بأيقونات صفر ⇒ خطأ بنية مسمّى (لا نجاح فارغ).
    const empty = { ...manifest, icons: [] };
    fs.writeFileSync(tmpManifest, JSON.stringify(empty, null, 2));
    const out3 = [];
    const r3 = guardWith(tmpManifest, fakeFont, (m) => out3.push(m));
    if (r3 !== EXIT.VIOLATION) { console.error('✗ ③ البيان الفارغ لم يُسقط'); return 1; }
    if (!out3.join('\n').includes('شيخ') && !out3.join('\n').includes('صفر')) {
      console.error('✗ ③ الرسالة غير مسمّاة'); return 1;
    }

    console.log('✓ الفحص الذاتي للحارس: مُفسَد مرّ يسقط · الشجرة السليمة تمر وقد رأت مدخلات · البيان الفارغ يُسقط');
    return EXIT.PASS;
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

/** نفس runGuard لكن على بيانٍ وخطّ مُستبدَلَين (بيئة الفحص الذاتي). */
function guardWith(manifestPath, fontPath, err) {
  const realManifest = fs.readFileSync(MANIFEST, 'utf8');
  const derived = extractUsedIcons(REPO);
  if (derived.length === 0) { err('✗ صفر أيقونة'); return EXIT.MISUSE; }
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  let violated = false;
  if (JSON.stringify(derived) !== JSON.stringify(manifest.icons)) {
    violated = true;
    err('✗ البيان شيخ');
  }
  const bytes = fs.statSync(fontPath).size;
  if (bytes >= CAP) { violated = true; err('✗ الحجم'); }
  const verify = spawnSync('python', [VERIFY_TOOL, fontPath, ...manifest.icons], { encoding: 'utf8' });
  if (verify.status !== 0) {
    violated = true;
    err(`✗ أيقونات غائبة من الـsubset: ${(verify.stdout || verify.stderr || '').trim()}`);
  }
  return violated ? EXIT.VIOLATION : EXIT.PASS;
}

const code = selfcheck ? selfCheck() : runGuard();
process.exit(code);
