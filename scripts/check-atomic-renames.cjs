#!/usr/bin/env node
/* حارس **الكتابة الذرّية الموحّدة** (م٢/ب7-ب9) — node scripts/check-atomic-renames.cjs [--root <dir>] [--quiet] [--selfcheck]
 *
 *   رموز الخروج:  0 = كل موضع `fs::rename` مطابق للقائمة المعلَنة · 1 = مخالفة (rename يدوي جديد/عدد متغيّر)
 *                 2 = خطأ بنية/عمى (لا مصادر · صفر موضع · وسيط مجهول)
 *                 (‏2 عمداً: «صفر موضع» و«مجلد مفقود» ليسا نجاحاً — على درس
 *                  `scripts/matrix-check.cjs:380-390` و`check-separation-entry.cjs`.)
 *
 * **لماذا وُجد** (السياق المقيس — م٢/ب7-ب9): النمط `fs::write(tmp)` ثم `rename` كان
 * منثوراً يدوياً في مواضع كثيرة، فجُمع في المساعد الوحيد `atomic.rs` (`write_atomic`:
 * مؤقت فريد + `sync_all` + rename). وحارس «لا rename خارج المساعد» يمنع أن يعود
 * النمط اليدوي **صامتاً** — فيُلزَم كل rename جديد أن يُعلَن هنا بتعليله في الالتزام
 * نفسه، فلا يمرّ تغيير بلا مراجعة. **ولا نمط كتابة-ثم-ترقية حصراً**: الحارس يعدّ
 * كل `fs::rename` — فالنقلات المشروعة (ترقية جذع/إعادة تسمية ملف موجود فعلاً)
 * في **القائمة المعلَنة أدناه بأسبابها** (نمط `SETTINGS_FIELDS_WITHOUT_CONTROL`
 * — درس ب7: حارس أعمى عليها يكسر حرس أ3 الذي يتتبّع الأسماء عبرها).
 *
 * **كيف يقرّر** — على **النصّ بعد نزع التعليقات والسلاسل** لا على النصّ الخام:
 *   ① كل ملف `.rs` تحت `src-tauri/src` (بلا `target/`) يُقرأ ويُنزَع منه التعليق
 *      ونصّ السلسلة (نفس نازِع `check-separation-entry.cjs`) — فذكر الاسم في
 *      رسالة أو تعليق ليس مدخلاً.
 *   ② «الموضع» = كل ذكر حيّ لـ`fs::rename` في ما بقي (أوسع عمداً: `std::fs::rename`
 *      و`fs::rename` بعد `use` — كلها تُمسك).
 *   ③ تُقابَل المواضع لكل ملف بالقائمة المسموحة (ملف + عدد متوقَّع + تعليل).
 *
 * **العدد متوقَّع لا حدّ أقصى**: زيادة ⇒ rename جديد لم يُعلَن ⇒ فشل؛ نقص ⇒ القائمة
 * تقادمت (نُقل موضع أو هاجر إلى `write_atomic`) ⇒ فشل أيضاً، وعلاجه تحديث القائمة
 * في الالتزام نفسه.
 *
 * الاستعمال: node scripts/check-atomic-renames.cjs [--root <dir>] [--quiet] [--selfcheck] [--help]
 */
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

/* ── رموز الخروج ─────────────────────────────────────────────────────────── */
const EXIT = { PASS: 0, VIOLATION: 1, MISUSE: 2 };

/** الاسم الوحيد المقيس: النمط اليدوي المحظور خارج المساعد الموحّد. */
const NEEDLE = 'fs::rename';

/* ── القائمة المسموحة — صريحة: ملف + عدد المواضع المتوقَّع + التعليل ────────
 * م٢/ب7-ب9 — الجرد المقيس على الشجرة (2026-11-21) بعد هجرة المواضع الثلاثة
 * (`bridge.rs` · `update_check.rs` · `watch_service.rs`) إلى `write_atomic`:
 * كل موضع هنا نقلٌ **معلَن** له سببه، وأي موضع جديد خارجها يُسقط الحارس.
 */
const ALLOWLIST = [
  {
    file: 'atomic.rs',
    sites: 1,
    why: 'المساعد الموحّد نفسه (`write_atomic`) — الموضع الوحيد المشروع للنمط.',
  },
  {
    file: 'cuda_runtime.rs',
    sites: 1,
    why: 'ترقية داخل `write_verified`: تنزيل+بصمة ثم ترقية الملف المُتحقَّق منه — بروتوكول خاص بأخطاء بصمة صريحة يحذف المؤقت، والحرس يتتبّعه (أ3).',
  },
  {
    file: 'logging.rs',
    sites: 1,
    why: 'م٢/ب٨ — تدوير ملف الانهيار عند تجاوز سقفه (٥ ميغابايت): القديم يصير `.1` — نقل ملف موجود فعلاً (ترقية أرشيف لا كتابة-ثم-ترقية)، ويُنادى عند الإقلاع وقبل كل كتابة انهيار.',
  },
  {
    file: 'pipeline.rs',
    sites: 4,
    why: 'نقل ملفات موجودة فعلاً — لا كتابة-ثم-ترقية: ترقية الجذع المُحسَّن، إعادة تسمية الجذعين إلى اسم الأصل، وإعادة تسمية المُرمَّز — كلُّها يتتبّعها حرس أ3 عبر الrenames فلا تُمسّ عمياء.',
  },
  {
    file: 'repair.rs',
    sites: 4,
    why: 'ترقية مثبِّت الأدوات: تنزيل مُتحقَّق بصمته ثم ترقية (`tmp -> dest`)، وتبديل حزمة `yt-dlp` المجلّدية (`backup -> swap -> rollback`: `install_dir -> prev_dir` ثم `staging_dir -> install_dir` مع التراجع عند الفشل) — بروتوكولات تنزيل/تبديل كبيرة بأخطاء صريحة.',
  },
  {
    file: 'scratch.rs',
    sites: 1,
    why: 'اختبار أ3 (fixture يعيد تسمية ملف داخل مجلد الإخراج ليقيس تتبّع الأسماء) — كود اختباري مقصود.',
  },
  {
    file: 'unit_sink.rs',
    sites: 1,
    why: 'إتمام الوحدة التدريجية: المُرمَّز الجزئي `unit-XXXX.enc.mp3` يُرقّى إلى اسم الوحدة النهائي، والفشل يزيل الجزئي — بروتوكول ناتجٍ كبير مكتمل بمعالجة خطأ صريحة.',
  },
  {
    file: 'yt_dlp.rs',
    sites: 4,
    why: 'أربعة بروتوكولات معلَنة: (١) ترقية التنزيل المُتحقَّق بصمته إلى الوجهة، (٢) رفع المجلد الجذري الوحيد داخل دليل التهيئة بعد فك `yt-dlp_win.zip`، (٣) الترقية الذرّية للإصدار المُفكَّك (`staging_dir -> tools/yt-dlp/v-<tag>`)، (٤) التسمية النهائية للخانة الجاهزة (`promote_slot`: `slot -> dest`) — كلُّها بمعالجات خطأ صريحة وحرس أ3 يتبعها.',
  },
];

/* ── الوسائط ─────────────────────────────────────────────────────────────── */
const argv = process.argv.slice(2);
let root = null, quiet = false, selfcheck = false;
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === '--root') root = argv[++i];
  else if (argv[i] === '--quiet') quiet = true;
  else if (argv[i] === '--selfcheck') selfcheck = true;
  else if (argv[i] === '--help' || argv[i] === '-h') { usage(); process.exit(0); }
  else { console.error(`✗ وسيط غير معروف: ${argv[i]}`); usage(); process.exit(2); }
}
if (!root) root = path.join(__dirname, '..', 'src-tauri', 'src');

function usage() {
  console.log('الاستعمال: node scripts/check-atomic-renames.cjs [--root <dir>] [--quiet] [--selfcheck]');
}

function log(s) { if (!quiet) console.log(s); }

/* ── نازِع التعليقات حصراً ──────────────────────────────────────────────────
 * **السلاسل لا تُنزَع عمداً**: نازِع سلاسل نصّي (اقتباسات/حرفيات/عمران) ينفلت
 * توازنه على نصّ حقيقي (قِيس هنا على yt_dlp.rs: سلسلة أغلقت اقتباساً مبكراً
 * فابتلعت موضعاً حقيقياً) — والإبرة `fs::rename` لا تظهر داخل سلسلة في هذه
 * الشجرة أصلاً (قِيس: الـ12 موضعاً كلها كود حقيقي). فالتعليق وحده يُنزَع:
 * سطري وكتلي بالأعماق — فذكر الاسم في تعليق ليس موضعاً، والأرقام الصحيحة
 * تبقى أثبت من أرقام مزيفة.
 */
function stripRustComments(text) {
  const n = text.length;
  const blank = (ch) => (ch === '\n' ? '\n' : ' ');
  let out = '';
  let i = 0;
  while (i < n) {
    const c = text[i];
    const d = text[i + 1];

    if (c === '/' && d === '/') {
      while (i < n && text[i] !== '\n') { out += ' '; i++; }
      continue;
    }

    if (c === '/' && d === '*') {
      let depth = 0;
      while (i < n) {
        if (text[i] === '/' && text[i + 1] === '*') { depth++; out += '  '; i += 2; continue; }
        if (text[i] === '*' && text[i + 1] === '/') {
          depth--; out += '  '; i += 2;
          if (depth === 0) break;
          continue;
        }
        out += blank(text[i]); i++;
      }
      continue;
    }

    out += c;
    i++;
  }
  return out;
}

/* ── العدّ ───────────────────────────────────────────────────────────────── */
function countRenames(srcDir) {
  const files = [];
  const walk = (dir) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) { walk(p); continue; }
      if (e.isFile() && e.name.endsWith('.rs')) files.push(p);
    }
  };
  walk(srcDir);
  const counts = new Map();
  let total = 0;
  for (const f of files) {
    const stripped = stripRustComments(fs.readFileSync(f, 'utf8'));
    const hits = stripped.split(NEEDLE).length - 1;
    if (hits > 0) {
      counts.set(path.basename(f), (counts.get(path.basename(f)) || 0) + hits);
      total += hits;
    }
  }
  return { counts, total, fileCount: files.length };
}

function runGuard(srcDir, out = console) {
  if (!fs.existsSync(srcDir) || !fs.statSync(srcDir).isDirectory()) {
    out.error(`✗ مجلد المصادر غير موجود: ${srcDir}`);
    return EXIT.MISUSE;
  }
  const { counts, total, fileCount } = countRenames(srcDir);
  if (fileCount === 0) {
    out.error('✗ صفر ملف رست في المجلد — هذا خطأ بنية لا نجاح فارغ');
    return EXIT.MISUSE;
  }
  if (total === 0) {
    out.error('✗ صفر موضع fs::rename — المساعد نفسه غائب؟ هذا خطأ بنية لا نجاح فارغ');
    return EXIT.MISUSE;
  }

  const seen = new Set(counts.keys());
  const expected = new Set(ALLOWLIST.map((a) => a.file));
  let violated = false;

  for (const a of ALLOWLIST) {
    const got = counts.get(a.file) || 0;
    if (got !== a.sites) {
      violated = true;
      out.error(`✗ ${a.file}: المتوقع ${a.sites} المقيس ${got} — ${got > a.sites ? 'موضع جديد لم يُعلَن' : 'القائمة تقادمت (نُقل الموضع؟ حدّثها في الالتزام نفسه)'}`);
      out.error(`   تعليله المعلَن: ${a.why}`);
    }
  }
  for (const f of seen) {
    if (!expected.has(f)) {
      violated = true;
      out.error(`✗ ${f}: ${counts.get(f)} موضع fs::rename خارج القائمة المعلَنة — النمط اليدوي عاد صامتاً`);
      out.error('   كل rename جديد يُعلَن في القائمة بتعليله داخل الالتزام نفسه، أو يهاجر إلى atomic::write_atomic.');
    }
  }

  if (violated) {
    out.error(`✗ الحارس البنيوي للكتابة الذرّية سقط — المواضع المتوقَّعة: ${ALLOWLIST.map((a) => `${a.file}=${a.sites}`).join(' · ')}`);
    return EXIT.VIOLATION;
  }
  log(`✓ الكتابة الذرّية الموحّدة: ${total} موضع rename كلها معلَنة ومعليلة (${ALLOWLIST.map((a) => `${a.file}=${a.sites}`).join(' · ')}) — هجرات ب7 الثلاثة باقية صفراً`);
  return EXIT.PASS;
}

/* ── الفحص الذاتي — ①مُفسَد مرّ ②ضابط فشل ③صفر مدخل ─────────────────────── */
function selfCheck() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hl-atomic-guard-'));
  try {
    // ② ضابط فشل: الشجرة الحقيقية يجب أن تمر وقد رأت مدخلاً غير صفري.
    const real = runGuard(root, { error: console.error, log: console.log });
    if (real !== EXIT.PASS) { console.error('✗ ② ضابط فشل: الشجرة الحقيقية لم تمرّ'); return 1; }

    // بيئة مصنوعة: نسخة من الشجرة الحقيقية.
    const env = path.join(tmp, 'src');
    fs.mkdirSync(env, { recursive: true });
    for (const a of ALLOWLIST) {
      const src = path.join(root, a.file);
      if (fs.existsSync(src)) fs.copyFileSync(src, path.join(env, a.file));
    }

    // ① مُفسَد مرّ: rename يدوي في ملف خارج القائمة ⇒ يجب أن يُسقط.
    const mutant = path.join(env, 'some_new_file.rs');
    fs.writeFileSync(mutant, 'fn go() { let _ = std::fs::rename(&a, &b); }\n');
    const out1 = [];
    const r1 = runGuard(env, { error: (m) => out1.push(m), log: () => {} });
    if (r1 === EXIT.PASS) { console.error('✗ ① مُفسَد مرّ: rename يدوي جديد مرّ بلا سقوط'); return 1; }
    if (!out1.join('\n').includes('some_new_file.rs')) {
      console.error('✗ ① المُفسَّد سقط لكنه لم يُسمِّ الملف المخالف'); return 1;
    }

    // نقصٌ في القائمة: أزل موضعاً من الملف المسموح ⇒ عدد نقص ⇒ فشل مسمّى.
    const atomicPath = path.join(env, 'atomic.rs');
    const body = fs.readFileSync(atomicPath, 'utf8');
    const noNeedle = body.replace('fs::rename', 'fs::renam e');
    fs.writeFileSync(atomicPath, noNeedle);
    const out2 = [];
    const r2 = runGuard(env, { error: (m) => out2.push(m), log: () => {} });
    if (r2 === EXIT.PASS) { console.error('✗ نقص الموضع مرّ — القائمة تقادمت بلا سقوط'); return 1; }
    if (!out2.join('\n').includes('atomic.rs')) {
      console.error('✗ سقط على النقص لكنه لم يُسمِّ الملف'); return 1;
    }

    // ③ صفر مدخل: مجلد فارغ ⇒ فشل مسمّى (لا نجاح فارغ ولا انهيار).
    const emptyDir = path.join(tmp, 'empty');
    fs.mkdirSync(emptyDir);
    const out3 = [];
    const r3 = runGuard(emptyDir, { error: (m) => out3.push(m), log: () => {} });
    if (r3 !== EXIT.MISUSE) { console.error('✗ ③ صفر مدخل لم يُسقط برسالة مسمّاة'); return 1; }
    if (!out3.join('\n').includes('صفر ملف')) { console.error('✗ ③ الرسالة غير مسمّاة'); return 1; }

    console.log('✓ الفحص الذاتي للحارس: مُفسَد مرّ يسقط · الشجرة السليمة تمر وقد رأت مدخلات · صفر مدخل يُسقط مسمّى');
    return EXIT.PASS;
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

const code = selfcheck ? selfCheck() : runGuard(root, console);
process.exit(code);
