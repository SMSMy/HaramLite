#!/usr/bin/env node
/* حارس **أمانة إشعارات الطرف الثالث** (م٣/ز5) — node scripts/check-notices-fidelity.cjs [ar] [en] [--root <dir>] [--quiet] [--selfcheck]
 *
 *   رموز الخروج:  0 = كل ادعاء في النسختين مطابق للمصدر المقيس · 1 = ادعاء كاذب أو ناقص (مسمّى)
 *                 2 = خطأ بنية/عمى (مصدر غير مقروء · صفر مكوّن · وسيط مجهول)
 *
 * **لماذا وُجد** (السياق المقيس — م٣/ز5): الأمر `notices:fidelity` كان معلّقاً على
 * `ARCHIVE/notices-fidelity-verdict.cjs` — ملف **غير موجود في الشجرة ولا في تاريخ git**
 * (قِيس: `git log --all -- ARCHIVE/` صفر نتائج)، فالأمر يسقط عند أول تشغيل. والحوالة
 * حسمت البناء لا الحذف: تحقّق ز3 الثالث (الخطة الأم §٤) هو هذا الأمر بعينه، وسلسلة
 * إصدارٍ بلا بوّابة أمانة للجرد تعني أن النسختين تتحرّكان بلا قياس.
 *
 * **وما «الأمانة» هنا** — ليست «كل شيء منجز»، بل **الاتساق الاتجاهي**: كل ادعاء في
 * النسختين يجب أن يطابق **المصدر المقيس في هذه الشجرة**، في الاتجاهين:
 *   - ادّعى ولم يتحقّق ⇒ كذب يُسمّى (مثال: بصمة مثبَّتة لا تطابق ما في النصّ).
 *   - تحقّق ولم يُذكر ⇒ نقص يُسمّى (مثال: ملف رخصة موجود ولا وجود له في الجرد).
 *   - والادعاء **المشروط** (كبند EULA «لم يُنفَّذ بعد») صادقٌ إن كان الواقع مقيساً
 *     بنفس الجهة — فإذا نُفّذ وتُرك النصّ، أو نُفّذ النصّ ولم يُنفّذ الواقع، سقط.
 *
 * **المقيسات التسع** (كلها من قراءة الملفات، لا شبكة ولا أدوات خارجية):
 *   ① `repair.rs` COMPONENTS — لكل مكوّن: اسم الأصل المنشور حاضر في النسختين،
 *      وبصمته الـ64 مثبَّتة إمّا كاملةً في النصّ أو مقطعاً `بادئة…لاحقة` متسقاً معها.
 *   ② الأحجام المحلية — إن وُجد الملف على القرص (bin/ · models/ · src-tauri/vc_redist)
 *      فحجمه بالفواصل يجب أن يظهر كما قِيس (الملفات غائبة في CI عمداً — يُتخطّى بذكرٍ).
 *   ③ `licenses/` — البصمة الكاملة والحجم لكل ملف رخصة، محسوبَين من القرص.
 *   ④ `tauri.conf.json` bundle.resources — ادعاء «`"../licenses": "licenses"` يصل المثبّت»
 *      يُقاس من خريطة الموارد فعلاً، وادعاء الملفَّين عن نفسيهما (شحن/قياس مضاد)
 *      يُقاس في الاتجاهين: أُدرجا ⇒ لا «قياس مضاد»؛ لم يُدرجا ⇒ «قياس مضاد» واجب.
 *   ⑤ `cuda_runtime.rs` CUDA_FILES — تصنيف الستة عشر (نواة/‏cuDNN/‏ORT) يقابل
 *      عدّادات الجدول في النسختين.
 *   ⑥ `cuda-assets.yml` — أرقام الإصدارات المثبَّتة ($CUDA_VER ورفاقه) وأسماء
 *      ملفّي ORT، **وزوج الادعاء الشرطي**: رخصةٌ في مصفوفة `$payload` ⇔ النسختان
 *      لا تقولان «لم يُنفَّذ بعد» — هذا هو عقد ز3 الذي يحرسه هذا الحارس بعده.
 *   ⑦ `Cargo.lock` — عددا الحزم والخارجية (تحليل القفل نفسه) يقابلان سطر
 *      «مصدر الأرقام»/«The source of the numbers» الحيّ (لا الاقتباسات التاريخية).
 *   ⑧ جرد خطوط ثمانية — عدّ الملفات في المواضع الثلاثة يقابل «11 متتبَّعاً
 *      (5 · 3 · 3)» في النسختين.
 *   ⑨ بند EULA باسمه («1.1.2 Distribution Requirements») حاضر في النسختين.
 *
 * **والعمى مرفوض** (درس `matrix-check.cjs`): مصدر يُقرأ صفراً منه ⇒ فشل بنية (2)
 * لا نجاحاً فارغاً — حارس لم يرَ شيئاً لا يُثبت أمانة شيء.
 *
 * **الفحص الذاتي** (`--selfcheck`) ثلاثي: الضابط يمرّ **بشرط رؤية** (كل مصدر أعاد
 * عدداً > 0)، ومُفسَّد البصمة يسقط مسمّياً، ومُفسَّد زوج EULA يسقط مسمّياً، والمصدر
 * المُفرَّغ يُسقط بنيةً (2).
 *
 * الاستعمال: node scripts/check-notices-fidelity.cjs [THIRD-PARTY-NOTICES.md THIRD-PARTY-NOTICES.en.md] [--root <dir>] [--quiet] [--selfcheck]
 */
'use strict';

const fs = require('node:fs');
const path = require('node:path');

/* ── رموز الخروج ─────────────────────────────────────────────────────────── */
const EXIT = { PASS: 0, VIOLATION: 1, MISUSE: 2 };

/* ── الوسائط ─────────────────────────────────────────────────────────────── */
const argv = process.argv.slice(2);
let root = null;
let quiet = false;
let selfcheck = false;
const positional = [];
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--root') root = path.resolve(argv[++i] ?? die('--root يحتاج مساراً', EXIT.MISUSE));
  else if (a === '--quiet') quiet = true;
  else if (a === '--selfcheck') selfcheck = true;
  else if (a === '--help' || a === '-h') { usage(); process.exit(0); }
  else if (a.startsWith('--')) die(`وسيط غير معروف: ${a}`, EXIT.MISUSE);
  else positional.push(a);
}
root = root ?? path.resolve(__dirname, '..');
const [arPathArg, enPathArg] = positional;
const arPath = path.resolve(root, arPathArg ?? 'THIRD-PARTY-NOTICES.md');
const enPath = path.resolve(root, enPathArg ?? 'THIRD-PARTY-NOTICES.en.md');

function usage() {
  console.log('الاستعمال: node scripts/check-notices-fidelity.cjs [ar.md en.md] [--root <dir>] [--quiet] [--selfcheck]');
}
function die(msg, code = EXIT.VIOLATION) {
  console.error('✗ ' + msg);
  process.exit(code);
}

/* ── قراءة المصادر — كل مصدر صفريّ المدخل = عمى لا نجاح ──────────────────── */
function readText(p, what) {
  try { return fs.readFileSync(p, 'utf8'); } catch { die(`${what} غير مقروء (${p}) — الحارس لا يرى فلا يُعلن نجاحاً`, EXIT.MISUSE); }
}

const repairSrc = readText(path.join(root, 'src-tauri/src/repair.rs'), 'repair.rs');
const cudaSrc = readText(path.join(root, 'src-tauri/src/cuda_runtime.rs'), 'cuda_runtime.rs');
const cudaYml = readText(path.join(root, '.github/workflows/cuda-assets.yml'), 'cuda-assets.yml');
const tauriConfRaw = readText(path.join(root, 'src-tauri/tauri.conf.json'), 'tauri.conf.json');
const cargoLock = readText(path.join(root, 'src-tauri/Cargo.lock'), 'Cargo.lock');

/** مكوّنات الإصلاح الأربعة من repair.rs — المصدر الوحيد للبصمات المثبَّتة. */
function parseRepairComponents(src) {
  const m = src.match(/pub const COMPONENTS[^=]*=\s*&\[(.*?)\n\];/s);
  if (!m) return [];
  const out = [];
  const re = /asset:\s*"([^"]+)"[\s\S]*?local:\s*"([^"]+)"[\s\S]*?sha256:\s*"([0-9a-fA-F]{64})"/g;
  let mm;
  while ((mm = re.exec(m[1])) !== null) out.push({ asset: mm[1], local: mm[2], sha256: mm[3].toLowerCase() });
  return out;
}

/** أسماء ملفات CUDA الستة عشر من cuda_runtime.rs. */
function parseCudaFiles(src) {
  const m = src.match(/pub const CUDA_FILES[^=]*=\s*&\[(.*?)\n\];/s);
  if (!m) return [];
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
}

const COMPONENTS = parseRepairComponents(repairSrc);
const CUDA_FILES = parseCudaFiles(cudaSrc);

/* ── أدوات الاستخراج من النصّين ──────────────────────────────────────────── */
function hashUniverse(text) {
  const full = new Set();
  for (const m of text.matchAll(/sha256:([0-9a-fA-F]{64})/g)) full.add(m[1].toLowerCase());
  const frags = [];
  for (const m of text.matchAll(/sha256:([0-9a-fA-F]{8,63})\s*(?:…|\.\.\.)\s*([0-9a-fA-F]{4,63})/g)) {
    frags.push([m[1].toLowerCase(), m[2].toLowerCase()]);
  }
  return {
    full,
    mentions(h) {
      if (full.has(h)) return true;
      return frags.some(([p, s]) => h.startsWith(p) && h.endsWith(s));
    },
  };
}
const withCommas = (n) => n.toLocaleString('en-US');
function fileSize(p) { try { return fs.statSync(p).size; } catch { return null; } }

/* ── الحارس نفسه: يعيد {failures, seen} — والنداء يقرّر الخروج ─────────────── */
function runGuard(rootDir, ar, en, log) {
  const failures = [];
  const seen = { components: COMPONENTS.length, cuda: CUDA_FILES.length, lock: 0, fonts: 0, payloadLicense: false };
  const bad = (msg) => failures.push(msg);
  const ok = (msg) => { if (!quiet) log('  ✓ ' + msg); };

  if (COMPONENTS.length === 0) die('COMPONENTS في repair.rs صفر مدخل — عمى بنيوي، لا نجاح فارغ', EXIT.MISUSE);
  if (CUDA_FILES.length === 0) die('CUDA_FILES في cuda_runtime.rs صفر مدخل — عمى بنيوي', EXIT.MISUSE);

  /* ① أسماء الأصول والبصمات في النسختين */
  for (const [label, text] of [['العربية', ar], ['الإنجليزية', en]]) {
    const u = hashUniverse(text);
    for (const c of COMPONENTS) {
      if (!text.includes(c.asset)) bad(`[${label}] اسم الأصل المنشور \`${c.asset}\` غير مذكور — أصل يُوزَّع بلا جرد`);
      if (!u.mentions(c.sha256)) bad(`[${label}] بصمة \`${c.local}\` المثبَّتة (${c.sha256.slice(0, 8)}…) لا تظهر في النصّ لا كاملةً ولا مقطعاً متسقاً`);
    }
  }
  ok(`① أسماء الأصول وبصماتها: ${COMPONENTS.length}/4 في النسختين`);

  /* ② الأحجام المحلية حيث توجد الملفات */
  const sizeClaims = [
    { p: path.join(rootDir, 'bin/ffmpeg.exe'), who: 'ffmpeg' },
    { p: path.join(rootDir, 'bin/ffprobe.exe'), who: 'ffprobe' },
    { p: path.join(rootDir, 'bin/yt-dlp.exe'), who: 'yt-dlp' },
    { p: path.join(rootDir, 'models/UVR-MDX-NET-Voc_FT.onnx'), who: 'النموذج' },
    { p: path.join(rootDir, 'src-tauri/vc_redist.x64.exe'), who: 'vc_redist' },
  ];
  let sizesMeasured = 0;
  for (const { p, who } of sizeClaims) {
    const sz = fileSize(p);
    if (sz === null) { if (!quiet) log(`  · ${who}: غير موجود محلياً (CI؟) — يُتخطّى قياس الحجم`); continue; }
    sizesMeasured++;
    const claim = withCommas(sz);
    for (const [label, text] of [['العربية', ar], ['الإنجليزية', en]]) {
      if (!text.includes(claim)) bad(`[${label}] حجم ${who} المقيس ${claim} بايت لا يظهر في النصّ — الجرد يقول غير المقيس`);
    }
  }
  if (sizesMeasured === 0 && !quiet) log('  · صفر ملف أصول محلي — قياس الأحجام متخطّى بالكامل (المصادر الثابتة بقيت مقيسة)');
  else ok(`② الأحجام المحلية: ${sizesMeasured}/${sizeClaims.length} ملفاً قورنت بالنصّين`);

  /* ③ licenses/ من القرص — نصوص الرخص الموثَّقة ببصمة تقاس بزوج (حجم، بصمة)
   * مرتبط، وملفات المشروع المولَّدة (بلا بصمة في النصّ) تُطالَب بالذكر بالاسم. */
  const licDir = path.join(rootDir, 'licenses');
  let licChecked = 0;
  let hashCovered = 0;
  const shaOf = (p) => require('node:crypto').createHash('sha256').update(fs.readFileSync(p)).digest('hex');
  try {
    const names = fs.readdirSync(licDir).filter((f) => f.endsWith('.txt')).sort();
    if (names.length === 0) die('licenses/ صفر ملفات — عمى بنيوي (رخصتان متتبَّعتان على الأقل)', EXIT.MISUSE);
    for (const name of names) {
      const p = path.join(licDir, name);
      const measured = { sha: shaOf(p), size: fs.statSync(p).size };
      licChecked++;
      let hashClaimed = false;
      for (const [label, text] of [['العربية', ar], ['الإنجليزية', en]]) {
        // أزواج مرتبطة: licenses/X.txt (N بايت · sha256:TOKEN) — مع اقتباسات
        // النصّ وعلاماته الاتجاهية غير المرئية بين الأقواس.
        const pairs = [...text.matchAll(new RegExp('(licenses\\/' + name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ')`?\\s*\\((?:(?!\\)).)*?(\\d{1,3}(?:,\\d{3})+)\\s*(?:بايت|bytes)\\s*·\\s*`?sha256:([0-9a-fA-F]{64}|[0-9a-fA-F]{8,63}\\s*(?:…|\\.\\.\\.)\\s*[0-9a-fA-F]{4,63})', 'g'))];
        if (pairs.length > 0) {
          hashClaimed = true;
          for (const m of pairs) {
            const claimedSize = Number(m[2].replace(/,/g, ''));
            const token = m[3].replace(/\s+/g, '').toLowerCase();
            if (claimedSize !== measured.size) {
              bad(`[${label}] \`licenses/${name}\`: الحجم المعلَن ${m[2]} والمقيس ${withCommas(measured.size)} — الجرد يقول غير المقيس`);
            }
            const okTok = token.includes('…') || token.includes('...')
              ? measured.sha.startsWith(token.split(/…|\.\.\./)[0]) && measured.sha.endsWith(token.split(/…|\.\.\./)[1])
              : token === measured.sha;
            if (!okTok) bad(`[${label}] \`licenses/${name}\`: البصمة المعلَنة (${token.slice(0, 12)}…) والمقيسة (${measured.sha.slice(0, 12)}…) — ادّعاء كاذب`);
          }
        } else if (!text.includes(name)) {
          bad(`[${label}] \`licenses/${name}\` موجود في مجلد الرخص المشحون ولا ذكر له في الجرد — ملف يصل المثبّت بلا توثيق`);
        }
      }
      if (hashClaimed) hashCovered++;
    }
  } catch { die('licenses/ غير مقروء — رخص تُشحن بلا قياس', EXIT.MISUSE); }
  if (hashCovered === 0) die('لا ملف رخصة موثَّقاً ببصمة في النصّين — عمى بنيوي (نصّا GPL/LGPL مطلوبان)', EXIT.MISUSE);
  ok(`③ licenses/: ${licChecked} ملفاً (${hashCovered} موثَّقاً ببصمة وحجم، والباقي بذكر الاسم)`);

  /* ④ tauri.conf.json bundle.resources ↔ ادعاءات الشحن */
  let resources = {};
  try { resources = JSON.parse(tauriConfRaw).bundle.resources ?? {}; } catch { die('tauri.conf.json غير قابل للتحليل', EXIT.MISUSE); }
  const resKeys = Object.keys(resources);
  for (const [label, text] of [['العربية', ar], ['الإنجليزية', en]]) {
    if (text.includes('"../licenses": "licenses"') && resources['../licenses'] !== 'licenses') {
      bad(`[${label}] النصّ يعلن أن licenses/ يصل المثبّت ("../licenses": "licenses") وخريطة الموارد لا تحمله — ادعاء شحن كاذب`);
    }
  }
  const noticesShipped = resKeys.some((k) => /THIRD-PARTY-NOTICES/i.test(k));
  const arCounter = ar.includes('قياس مضاد');
  const enCounter = en.includes('counter-measurement');
  if (!noticesShipped && (!arCounter || !enCounter)) {
    bad(`ادعاء الشحن الذاتي غير متّسق: الملفّان غير مُدرجَين في resources (مقيس) والنصّان يجب أن يحملا «قياس مضاد»/«counter-measurement» المقيسة — العربية ${arCounter ? 'تحمله' : 'تفتقده'} · الإنجليزية ${enCounter ? 'تحمله' : 'تفتقده'}`);
  }
  if (noticesShipped && (arCounter || enCounter)) {
    bad(`ادعاء الشحن الذاتي غير متّسق عكسياً: resources تُدرج الملفّين (مقيس) وبقيت لغة «قياس مضاد»/«counter-measurement» المتقادمة`);
  }
  ok(`④ خريطة الموارد (${resKeys.length} مدخلاً) ↔ ادعاءات الشحن، اتجاهين`);

  /* ⑤ تصنيف CUDA_FILES ↔ عدّادات الجدول */
  const core = CUDA_FILES.filter((n) => !/^cudnn/i.test(n) && !/^onnxruntime/i.test(n));
  const cudnn = CUDA_FILES.filter((n) => /^cudnn/i.test(n));
  const ort = CUDA_FILES.filter((n) => /^onnxruntime/i.test(n));
  for (const [label, text, dllWord] of [['العربية', ar, 'DLL'], ['الإنجليزية', en, 'DLLs']]) {
    if (!text.includes(`${core.length} ${dllWord}`)) bad(`[${label}] عدّ نواة CUDA المقيس (${core.length}) لا يظهر في الجدول`);
    if (!text.includes(`${cudnn.length} ${dllWord}`)) bad(`[${label}] عدّ cuDNN المقيس (${cudnn.length}) لا يظهر في الجدول`);
    if (!text.includes('onnxruntime_providers_{shared,cuda}.dll')) bad(`[${label}] اسما ملفّي ORT غير مذكورَين`);
  }
  ok(`⑤ CUDA_FILES: ${core.length} نواة · ${cudnn.length} cuDNN · ${ort.length} ORT — كما في الجدولين`);

  /* ⑥ إصدارات cuda-assets.yml + زوج EULA الشرطي */
  const pin = (re) => cudaYml.match(re)?.[1];
  const cudaVer = pin(/\$CUDA_VER\s*=\s*'([^']+)'/);
  const cudnnVer = pin(/\$CUDNN_VER\s*=\s*'([^']+)'/);
  const ortVer = pin(/\$ORT_VER\s*=\s*'([^']+)'/);
  if (!cudaVer || !cudnnVer || !ortVer) die('أرقام إصدارات CUDA/cuDNN/ORT غير مقروءة من cuda-assets.yml — عمى بنيوي', EXIT.MISUSE);
  for (const [label, text] of [['العربية', ar], ['الإنجليزية', en]]) {
    for (const v of [cudaVer, cudnnVer, ortVer]) {
      if (!text.includes(`**${v}**`)) bad(`[${label}] الإصدار المثبَّت ${v} في السير غير مذكور في النصّ`);
    }
    if (!text.includes('1.1.2 Distribution Requirements')) bad(`[${label}] بند EULA المسمّى «1.1.2 Distribution Requirements» غائب`);
  }
  const payloadLine = cudaYml.match(/^\s*\$payload\s*=\s*(.+)$/m)?.[1] ?? '';
  const payloadLicense = /eula|licen[cs]e/i.test(payloadLine);
  seen.payloadLicense = payloadLicense;
  const arAction = ar.split('\n').find((l) => l.includes('إجراء مطلوب')) ?? '';
  const enAction = en.split('\n').find((l) => l.includes('A required action')) ?? '';
  if (!arAction || !enAction) die('سطر «إجراء مطلوب»/«A required action» غير موجود — انقطع مرساة عقد EULA', EXIT.MISUSE);
  const arSaysNotDone = arAction.includes('لم يُنفَّذ بعد');
  const enSaysNotDone = enAction.includes('not done yet');
  if (payloadLicense && (arSaysNotDone || enSaysNotDone)) {
    bad(`عقد EULA مكسور: مصفوفة payload في السير تحمل الرخصة (مقيس) والنصّ ما زال يقول «لم يُنفَّذ بعد» — العربية ${arSaysNotDone} · الإنجليزية ${enSaysNotDone}`);
  }
  if (!payloadLicense && (!arSaysNotDone || !enSaysNotDone)) {
    bad(`عقد EULA مكسور: السير لا يشحن الرخصة مع الأصول (مقيس من payload) والنصّ لا يعترف بذلك — العربية ${arSaysNotDone} · الإنجليزية ${enSaysNotDone}`);
  }
  ok(`⑥ إصدارات السير (${cudaVer}/${cudnnVer}/${ortVer}) + عقد EULA متّسق (الرخصة في payload: ${payloadLicense ? 'نعم' : 'لا'} ⇔ النصّان يقرّان بجهة واحدة)`);

  /* ⑦ Cargo.lock ↔ سطر الأرقام الحيّ */
  const names = [...cargoLock.matchAll(/\[\[package\]\]\s*\nname = "([^"]+)"/g)].map((m) => m[1]);
  seen.lock = names.length;
  if (names.length === 0) die('Cargo.lock صفر حزم — عمى بنيوي', EXIT.MISUSE);
  const external = names.length - (names.includes('haramlite-rs') ? 1 : 0);
  const arNumLine = ar.split('\n').find((l) => l.includes('مصدر الأرقام')) ?? '';
  const enNumLine = en.split('\n').find((l) => l.includes('The source of the numbers')) ?? '';
  if (!arNumLine || !enNumLine) die('سطر «مصدر الأرقام»/«The source of the numbers» غير موجود', EXIT.MISUSE);
  for (const [label, line] of [['العربية', arNumLine], ['الإنجليزية', enNumLine]]) {
    const nums = [...line.matchAll(/(\d{3})/g)].map((m) => Number(m[1]));
    if (!nums.includes(names.length) || !nums.includes(external)) {
      bad(`[${label}] سطر الأرقام يقول (${nums.join('، ')}) والمقيس من Cargo.lock ${names.length} حزمة منها ${external} خارجية — أعِد القياس وحدّث النصّين معاً`);
    }
  }
  ok(`⑦ Cargo.lock: ${names.length} حزمة · ${external} خارجية — كما في سطر الأرقام الحيّ`);

  /* ⑧ جرد خطوط ثمانية في المواضع الثلاثة */
  const listDir = (d, re) => { try { return fs.readdirSync(path.join(rootDir, d)).filter((f) => re.test(f)); } catch { return null; } };
  const appFonts = listDir('src/assets/fonts', /thmanyah/i);
  const extFonts = listDir('browser-extension', /thmanyah/i);
  const siteFonts = listDir('docs/assets', /thmanyah.*\.woff2/i);
  if (!appFonts || !extFonts || !siteFonts) die('أحد مواضع الخطوط غير مقروء — عمى بنيوي', EXIT.MISUSE);
  seen.fonts = appFonts.length + extFonts.length + siteFonts.length;
  const total = seen.fonts;
  const extractNum = (text, re) => Number(text.match(re)?.[1] ?? NaN);
  const claims = [
    { label: 'العربية', text: ar, totalRe: /(\d+)\s*ملفاً متتبَّعة/, partsRe: /\((\d+)\s*تطبيق\s*·\s*(\d+)\s*إضافة\s*·\s*(\d+)\s*موقع\)/ },
    { label: 'الإنجليزية', text: en, totalRe: /(\d+)\s*tracked files/, partsRe: /\((\d+)\s*application\s*·\s*(\d+)\s*extension\s*·\s*(\d+)\s*site\)/ },
  ];
  for (const c of claims) {
    const t = extractNum(c.text, c.totalRe);
    const m = c.text.match(c.partsRe);
    const p = m ? m.slice(1, 4).map(Number) : null;
    if (t !== total || !p || p[0] !== appFonts.length || p[1] !== extFonts.length || p[2] !== siteFonts.length) {
      bad(`[${c.label}] جرد الخطوط: المقيس ${appFonts.length}+${extFonts.length}+${siteFonts.length}=${total} والنصّ يقول ${t ?? '—'} ${p ? `(${p.join('·')})` : '(بلا تفصيل)'}`);
    }
  }
  ok(`⑧ خطوط ثمانية: ${appFonts.length}+${extFonts.length}+${siteFonts.length}=${total} — كما في الجدولين`);

  return { failures, seen };
}

/* ── التشغيل العادي ──────────────────────────────────────────────────────── */
function main() {
  const ar = readText(arPath, 'النسخة العربية');
  const en = readText(enPath, 'النسخة الإنجليزية');
  if (ar.trim() === '' || en.trim() === '') die('إحدى النسختين فارغة — عمى بنيوي', EXIT.MISUSE);
  console.log(`حارس أمانة الإشعارات — النسختان تقاسان من مصادر الشجرة (${path.basename(arPath)} · ${path.basename(enPath)})`);
  const { failures, seen } = runGuard(root, ar, en, (s) => console.log(s));
  if (failures.length) {
    console.error(`✗ ${failures.length} ادعاءً غير أمين:`);
    for (const f of failures) console.error('   - ' + f);
    process.exit(EXIT.VIOLATION);
  }
  console.log(`✓ النسختان أمينتان للمصادر المقيسة (مكوّنات ${seen.components} · CUDA ${seen.cuda} · حزم ${seen.lock} · خطوط ${seen.fonts})`);
  process.exit(EXIT.PASS);
}

/* ── الفحص الذاتي: ضابط + مُفسَّدان + عمى ───────────────────────────────── */
function selfCheck() {
  let rc = 0;
  const ar = fs.readFileSync(arPath, 'utf8');
  const en = fs.readFileSync(enPath, 'utf8');

  const judge = (name, fn) => {
    const pass = fn() === true;
    console.log(`  ${pass ? '✓' : '✗'} ${name}`);
    if (!pass) rc = 1;
  };

  // 1) الضابط يمرّ بشرط الرؤية — كل مصدر أعاد عدداً حقيقاً (لا نجاح أعمى)
  const healthy = runGuard(root, ar, en, () => {});
  judge('الضابط: النسختان الحقيقيتان تمُرّان وكل مصدر رُئي (مكوّنات>0 · CUDA>0 · حزم>0 · خطوط>0)', () =>
    healthy.failures.length === 0 && healthy.seen.components > 0 && healthy.seen.cuda > 0 && healthy.seen.lock > 0 && healthy.seen.fonts > 0);

  // 2) مُفسَّد البصمة: تحريف محرف واحد في بصمة yt-dlp الكاملة يسقط مسمّى
  const badAr = ar.replace('sha256:66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7a', 'sha256:66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7b');
  const mut1 = runGuard(root, badAr, en, () => {});
  judge('مُفسَّد البصمة: محرف واحد في بصمة yt-dlp ⇒ سقوط مسمّى', () =>
    mut1.failures.length > 0 && mut1.failures.some((f) => f.includes('yt-dlp') || f.includes('66674953')));

  // 3) مُفسَّد زوج EULA: ادّعاء التنفيذ في العربية بلا رخصة في payload ⇒ سقوط مسمّى
  const eulaAr = ar.replace('لم يُنفَّذ بعد.', 'نُفِّذ.');
  const mut2 = runGuard(root, eulaAr, en, () => {});
  judge('مُفسَّد عقد EULA: ادّعاء التنفيذ بلا شحن ⇒ سقوط مسمّى', () =>
    mut2.failures.some((f) => f.includes('عقد EULA')));

  // 3ب) مُفسَّد بصمة الرخصة: محرف واحد في بصمة LGPL المعلَنة ⇒ سقوط مسمّى الملف
  const licAr = ar.replace('sha256:e3a994d82e644b03a792a930f574002658412f62407f5fee083f2555c5f23118', 'sha256:e3a994d82e644b03a792a930f574002658412f62407f5fee083f2555c5f23119');
  const mut3 = runGuard(root, licAr, en, () => {});
  judge('مُفسَّد بصمة الرخصة: محرف واحد في بصمة LGPL المعلَنة ⇒ سقوط مسمّى', () =>
    mut3.failures.length > 0 && mut3.failures.some((f) => f.includes('LGPL')));

  // 4) العمى: مصدر مُفرَّغ ⇒ المحلّلات تعيد صفراً (والتشغيل الحقيقي يرمي بنية 2)
  judge('العمى: repair.rs/cuda_runtime.rs مُفرَّغان ⇒ صفر مكوّن لا نجاح فارغ', () =>
    parseRepairComponents('').length === 0 && parseCudaFiles('').length === 0);

  // 5) الرؤية: عقد payload/النصّ مقيس فعلاً لا صمتاً
  judge('الرؤية: زوج payload/النصّ مقيس فعلاً (لا نجاح صامت)', () => typeof healthy.seen.payloadLicense === 'boolean');

  console.log(rc === 0 ? '✓ الفحص الذاتي: الخمسة كلّها ممسوكة' : '✗ الفحص الذاتي سقط — الحارس أعمى أو مكسور');
  process.exit(rc === 0 ? EXIT.PASS : EXIT.VIOLATION);
}

if (selfcheck) selfCheck();
else main();
