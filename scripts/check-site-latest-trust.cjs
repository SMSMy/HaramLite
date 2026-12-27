#!/usr/bin/env node
/* حارس «لا ثقة بـlatest» — البند ن-٦ في خطة 0.2.9 §١١ + التوحيد `F-P2-48`.
 *
 * **العطل المقيس** (2026-09-17): نشرة أخرى في المستودع — قناة أصول الإصلاح
 * `assets-v1` — صارت «Latest» نحو **دقيقة**، وكانت الصفحة تقرأ
 * `releases/latest` وتثق بـ`tag_name` **بلا تحقّق من الصيغة**، فعرضت `assets-v1`
 * إصداراً للتطبيق: شارة الهيرو، وأسماء الملفات، ونصوص الأزرار، ورابط البصمات.
 * ثم وُحِّد منطق المزامنة في `docs/assets/release-sync.js` واستُدعي من الرئيسية
 * وأدلة الاستخدام الـ14، مع حصر `browser_download_url` بأصل
 * `https://github.com/SMSMy/HaramLite/releases/download/`.
 *
 * **كيف يقيس**: لا يقرأ تعبيراً نمطياً على المصدر ولا ينسخ المنطق، بل:
 *   ① يقرأ `docs/assets/release-sync.js` **المشحون حرفياً** ويتحقّق من وجود
 *      حارس صيغة الوسم (`TAG_FORMAT_CHECK`) وحارس أصل روابط التنزيل.
 *   ② يتحقّق بنيوياً أن `docs/index.html` و`docs/guides/*.html` الـ14 تستدعي
 *      `release-sync.js` ولا تحمل أي `fetch(.../releases/latest)` مضمّناً.
 *   ③ يحمّل الكود المشحون في jsdom مع الصفحات الحقيقية ويستبدل `fetch` وحدها.
 *
 * **والحالات**: Ⓐ وسم دلالي ⇒ يُعرض ورابط البصمات من الوسم · Ⓑ غير دلالي ⇒ لا
 * تغيير · Ⓒ `assets-v1` مع أصول بإسمه ⇒ لا عرض · Ⓓ نشرة بلا أصول ⇒ لا انهيار ·
 * Ⓔ أصل تنزيل أجنبي/اجتياز ⇒ لا يُسنَد لـ`.js-exe-link`/`.js-msi-link` ·
 * Ⓕ صفحة دليل حقيقية تستدعي release-sync.js بلا تكرار.
 *
 * **الفحص الذاتي (`--selfcheck`)**: Ⓠ حذف حارس صيغة الوسم ⇒ `assets-v1` يُعرض ·
 * Ⓠ′ النسخة المطموسة تعمل على وسم دلالي · Ⓡ حذف حارس الأصل ⇒ رابط أجنبي يتسرّب.
 *
 * الاستعمال: node scripts/check-site-latest-trust.cjs [--selfcheck]
 * رموز الخروج: 0 = سليم · 1 = فشل · 2 = بنية/استعمال.
 */

'use strict';

const fs = require('node:fs');
const path = require('node:path');

const EXIT = { PASS: 0, FAIL: 1, MISUSE: 2 };
const ROOT = path.resolve(__dirname, '..');
const PAGE_REL = path.join('docs', 'index.html');
const SCRIPT_REL = path.join('docs', 'assets', 'release-sync.js');
const GUIDE_REL = path.join('docs', 'guides', 'index.html');
const TAG = 'window.HaramLiteState';
const TAG_FORMAT_CHECK = 'if (!/^v?\\d+\\.\\d+\\.\\d+$/.test(String(tag))) return;';
const ORIGIN_CHECK_EXE = 'if (isTrustedDownloadUrl(exeAsset.browser_download_url)) {';
const ORIGIN_CHECK_MSI = 'if (isTrustedDownloadUrl(msiAsset.browser_download_url)) {';
const ANCHOR = 'https://github.com/SMSMy/HaramLite/releases/download';

class GuardError extends Error {
  constructor(message, code = EXIT.MISUSE) {
    super(message);
    this.code = code;
  }
}

function extractStateScript(html, root = ROOT) {
  const scriptPath = path.join(root, SCRIPT_REL);
  if (!fs.existsSync(scriptPath)) {
    throw new GuardError(`بنية غير صالحة: ${SCRIPT_REL} غير موجود عند ${scriptPath}`);
  }
  const src = fs.readFileSync(scriptPath, 'utf8');
  if (!src.includes(TAG_FORMAT_CHECK)) {
    throw new GuardError(
      `السكربت المشحون ${SCRIPT_REL} لا يحوي التحقّق من صيغة الوسم:\n    ${TAG_FORMAT_CHECK}\n` +
        '    إمّا نُقل التحقّق إلى موضع آخر (فحدِّث هذا الحارس) أو حُذف — وكلاهما لا يمرّ صامتاً.'
    );
  }
  if (!src.includes(ORIGIN_CHECK_EXE) || !src.includes(ORIGIN_CHECK_MSI)) {
    throw new GuardError(
      `${SCRIPT_REL} يفتقد حارس أصل روابط التنزيل (${ORIGIN_CHECK_EXE} / ${ORIGIN_CHECK_MSI})`
    );
  }
  if (!html.includes('src="assets/release-sync.js"')) {
    throw new GuardError(`${PAGE_REL} لا يستدعي assets/release-sync.js`);
  }
  return src;
}

const WATCHED = [
  '.js-release-tag',
  '.js-version-text',
  '.js-sums-link',
  '.js-exe-name',
  '.js-exe-sha',
  '.js-msi-name',
  '.js-exe-link',
  '.js-msi-link',
];

function loadJsdom() {
  try {
    // eslint-disable-next-line global-require
    return require('jsdom');
  } catch (err) {
    throw new GuardError(
      `تعذّر تحميل jsdom (${err.message}) — والحارس لا يمرّ بلا DOM. شغّل pnpm install.`
    );
  }
}

function extractInlineState(html) {
  const blocks = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);
  const hit = blocks.filter((b) => b.includes(TAG));
  return hit.length === 1 ? hit[0] : null;
}

async function openPage(html, scriptText, releaseRecord) {
  const { JSDOM } = loadJsdom();
  const dom = new JSDOM(html, { runScripts: 'outside-only', url: 'https://haramlite.example/' });
  const { window } = dom;
  const fetchCalls = [];
  window.fetch = (url) => {
    fetchCalls.push(String(url));
    return Promise.resolve({
      ok: true,
      status: 200,
      json: () => Promise.resolve(releaseRecord),
    });
  };
  // بلا هذا السطر يُنادى fetchLatestRelease من DOMContentLoaded فوق النداء الصريح.
  window.document.addEventListener = () => {};
  const stateScript = extractInlineState(html);
  if (stateScript) window.eval(stateScript);
  window.eval(scriptText);
  const api = window.HaramLiteReleaseSync || window.HaramLiteState;
  if (!api || typeof api.fetchLatestRelease !== 'function') {
    throw new GuardError('السكربت المشحون لم يُعرّف fetchLatestRelease — لا دالة أقيسها');
  }
  const doc = window.document;
  const requiredSelectors = html.includes('js-release-tag')
    ? WATCHED.filter((s) => !s.startsWith('.js-exe') && !s.startsWith('.js-msi') && s !== '.js-version-text' && s !== '.js-sums-link')
    : WATCHED;
  for (const sel of requiredSelectors) {
    if (doc.querySelectorAll(sel).length === 0) {
      throw new GuardError(`الصفحة لا تحوي عنصراً للمحدِّد «${sel}» — الحارس سيقيس الفراغ، وهذا فشل لا نجاح.`);
    }
  }
  const snapshot = () => ({
    title: doc.title,
    tag: [...doc.querySelectorAll('.js-release-tag')].map((e) => e.textContent),
    version: [...doc.querySelectorAll('.js-version-text')].map((e) => e.textContent),
    sums: [...doc.querySelectorAll('.js-sums-link')].map((e) => e.getAttribute('href')),
    exeName: [...doc.querySelectorAll('.js-exe-name')].map((e) => e.textContent),
    exeSha: [...doc.querySelectorAll('.js-exe-sha')].map((e) => e.textContent),
    msiName: [...doc.querySelectorAll('.js-msi-name')].map((e) => e.textContent),
    exeLink: [...doc.querySelectorAll('.js-exe-link')].map((e) => e.getAttribute('href')),
    msiLink: [...doc.querySelectorAll('.js-msi-link')].map((e) => e.getAttribute('href')),
  });
  const call = async () => {
    await api.fetchLatestRelease();
  };
  return { window, document: doc, call, snapshot, fetchCalls };
}

function record(tag, { withAssets = true, exeUrl = null, msiUrl = null } = {}) {
  const ver = String(tag).replace(/^v/i, '');
  return {
    tag_name: tag,
    assets: withAssets
      ? [
          {
            name: `HaramLite_${ver}_x64-setup.exe`,
            size: 197105521,
            digest: `sha256:${'ab'.repeat(32)}`,
            browser_download_url: exeUrl || `${ANCHOR}/${tag}/HaramLite_${ver}_x64-setup.exe`,
          },
          {
            name: `HaramLite_${ver}_x64_en-US.msi`,
            size: 389496832,
            digest: `sha256:${'cd'.repeat(32)}`,
            browser_download_url: msiUrl || `${ANCHOR}/${tag}/HaramLite_${ver}_x64_en-US.msi`,
          },
        ]
      : [],
  };
}

const NON_SEMVER_TAGS = ['assets-v1', 'latest', 'nightly', 'v1.2', 'v0.2.9.1', 'v0.2.8-rc.1', '../evil', '', null];

async function runChecks() {
  const pagePath = path.join(ROOT, PAGE_REL);
  if (!fs.existsSync(pagePath)) throw new GuardError(`بنية غير صالحة: ${PAGE_REL} غير موجود عند ${pagePath}`);
  const html = fs.readFileSync(pagePath, 'utf8');
  const scriptText = extractStateScript(html, ROOT);

  const cases = [];
  const record2 = (label, ok, detail) => {
    cases.push({ label, ok, detail: detail || '' });
  };

  /* Ⓐ ضابط: وسم دلالي ⇒ يُعرض، ورابط البصمات يُبنى من الوسم لا من latest. */
  for (const tag of ['v0.2.8', '0.2.9']) {
    const page = await openPage(html, scriptText, record(tag));
    const before = page.snapshot();
    await page.call();
    const after = page.snapshot();
    const raw = tag.replace(/^v/i, '');
    const problems = [];
    if (!after.tag.every((t) => t === tag)) problems.push(`الشارة «${after.tag[0]}» بدل «${tag}»`);
    if (!after.version.every((t) => t === raw)) problems.push(`نصّ الإصدار «${after.version[0]}» بدل «${raw}»`);
    const wantSums = `${ANCHOR}/${tag}/SHA256SUMS.txt`;
    if (!after.sums.every((h) => h === wantSums)) {
      problems.push(`رابط البصمات «${after.sums[0]}» بدل «${wantSums}» (يُبنى من الوسم لا من latest)`);
    }
    if (after.sums.some((h) => /\/latest\//.test(String(h)))) problems.push('رابط البصمات صار من مسار latest');
    if (!after.exeName[0].includes(raw)) problems.push(`اسم المثبّت «${after.exeName[0]}» لا يحمل الإصدار`);
    if (!after.exeSha[0] || /^sha256:/i.test(after.exeSha[0])) {
      problems.push(`البصمة «${after.exeSha[0]}» فارغة أو ببادئة sha256:`);
    }
    if (page.fetchCalls.length !== 1) problems.push(`الصفحة نادت fetch ${page.fetchCalls.length} مرة بدل مرة`);
    if (page.fetchCalls[0] && !/\/releases\/latest$/.test(page.fetchCalls[0])) {
      problems.push(`الرابط المقروء «${page.fetchCalls[0]}» ليس releases/latest`);
    }
    if (after.title !== before.title) problems.push(`تغيّر عنوان الصفحة بلا سبب: «${after.title}»`);
    record2(`Ⓐ ضابط: وسم دلالي ${tag} ⇒ يُعرض ورابط البصمات منه`, problems.length === 0, problems.join(' · '));
  }

  /* Ⓑ مُفسَدات ن-٦: كل وسم غير دلالي ⇒ لا يتغيّر شيء. */
  {
    const problems = [];
    const details = [];
    for (const tag of NON_SEMVER_TAGS) {
      const page = await openPage(html, scriptText, record(tag));
      const before = page.snapshot();
      await page.call();
      const after = page.snapshot();
      const changed = Object.keys(before).filter(
        (k) => JSON.stringify(before[k]) !== JSON.stringify(after[k])
      );
      if (changed.length > 0) {
        details.push(`${JSON.stringify(tag)}: تغيّر ${changed.join(' · ')}`);
      }
    }
    if (details.length > 0) problems.push(...details);
    record2(
      `Ⓑ مُفسَدات: ${NON_SEMVER_TAGS.length} وسماً غير دلالي ⇒ لا يتغيّر شيء في الصفحة`,
      problems.length === 0,
      problems.join(' · ')
    );
  }

  /* Ⓒ مُفسَد: assets-v1 مع أصول تخصّه ⇒ يُرفض كلياً. */
  {
    const page = await openPage(html, scriptText, record('assets-v1'));
    const before = page.snapshot();
    await page.call();
    const after = page.snapshot();
    const problems = [];
    if (after.tag.join() !== before.tag.join()) problems.push(`الشارة عرضت «${after.tag[0]}»`);
    if (after.exeName.join() !== before.exeName.join()) problems.push(`اسم المثبّت عرض «${after.exeName[0]}»`);
    if (after.sums.join() !== before.sums.join()) problems.push(`رابط البصمات تغيّر إلى «${after.sums[0]}»`);
    if (JSON.stringify(after).includes('assets-v1')) problems.push('وسم assets-v1 ظهر في الصفحة بعد القراءة');
    record2('Ⓒ مُفسَد: وسم assets-v1 (عطل 0.2.8) وأصول باسمه ⇒ لا يُعرض', problems.length === 0, problems.join(' · '));
  }

  /* Ⓓ ضابط: نشرة دلالية بلا أصول ⇒ لا انهيار ولا اسم ملف كاذب. */
  {
    const page = await openPage(html, scriptText, record('v0.3.0', { withAssets: false }));
    const before = page.snapshot();
    let threw = null;
    try { await page.call(); } catch (err) { threw = err; }
    const after = page.snapshot();
    const problems = [];
    if (threw) problems.push(`انهارت القراءة: ${threw.message}`);
    if (!after.tag.every((t) => t === 'v0.3.0')) problems.push(`الشارة «${after.tag[0]}» بدل v0.3.0`);
    if (after.exeName.join() !== before.exeName.join()) problems.push('اسم المثبّت تغيّر بلا أصل يخصّه');
    record2('Ⓓ ضابط: نشرة دلالية بلا أصول ⇒ لا انهيار ولا اسم ملف كاذب', problems.length === 0, problems.join(' · '));
  }

  /* Ⓔ مُفسَد أصل الروابط: browser_download_url من أصل أجنبي أو فيه ../ ⇒ لا يُسنَد. */
  {
    const badUrls = [
      'https://evil.example/HaramLite_0.4.0_x64-setup.exe',
      'https://github.com/attacker/HaramLite/releases/download/v0.4.0/HaramLite_0.4.0_x64-setup.exe',
      'javascript:alert(1)',
      `${ANCHOR}/v0.4.0/../../evil/HaramLite_0.4.0_x64-setup.exe`,
    ];
    const problems = [];
    for (const bad of badUrls) {
      const page = await openPage(html, scriptText, record('v0.4.0', { exeUrl: bad, msiUrl: bad }));
      const before = page.snapshot();
      await page.call();
      const after = page.snapshot();
      if (after.exeLink.join() !== before.exeLink.join()) {
        problems.push(`تسرّب exeLink: ${bad}`);
      }
      if (after.msiLink.join() !== before.msiLink.join()) {
        problems.push(`تسرّب msiLink: ${bad}`);
      }
    }
    record2('Ⓔ حصر الأصل: browser_download_url من أصل أجنبي أو مع ../ ⇒ لا يُسنَد لروابط التنزيل', problems.length === 0, problems.join(' · '));
  }

  /* Ⓕ تكامل الأدلة الـ14 + تنفيذ حيّ على docs/guides/index.html. */
  {
    const guidesDir = path.join(ROOT, 'docs', 'guides');
    const guideFiles = fs.readdirSync(guidesDir).filter((f) => f.endsWith('.html')).sort();
    const problems = [];
    if (guideFiles.length !== 14) problems.push(`عدد الأدلة ${guideFiles.length} بدل 14`);
    for (const gf of guideFiles) {
      const gt = fs.readFileSync(path.join(guidesDir, gf), 'utf8');
      if (!gt.includes('src="../assets/release-sync.js"')) {
        problems.push(`guides/${gf}: لا يستدعي ../assets/release-sync.js`);
      }
      if (/fetch\s*\([^)]*releases\/latest/.test(gt)) {
        problems.push(`guides/${gf}: ما زال يحمل fetch مضمّناً لـ releases/latest`);
      }
    }
    const guideHtml = fs.readFileSync(path.join(ROOT, GUIDE_REL), 'utf8');
    const pOk = await openPage(guideHtml, scriptText, record('v0.4.0'));
    await pOk.call();
    const aOk = pOk.snapshot();
    if (!aOk.tag.every((t) => t === 'v0.4.0')) problems.push(`دليل: الشارة «${aOk.tag[0]}» بدل v0.4.0`);
    const pBad = await openPage(guideHtml, scriptText, record('assets-v1'));
    const bBad = pBad.snapshot();
    await pBad.call();
    const aBad = pBad.snapshot();
    if (aBad.tag.join() !== bBad.tag.join()) problems.push(`دليل: وسم assets-v1 غيّر الشارة إلى «${aBad.tag[0]}»`);
    record2(`Ⓕ الأدلة الـ${guideFiles.length}: تستدعي release-sync.js وتفلتر الوسوم بلا fetch مضمّن`, problems.length === 0, problems.join(' · '));
  }

  const bad = cases.filter((c) => !c.ok);
  console.log(`حالات القياس — ${cases.length} (الوسوم غير الدلالية: ${NON_SEMVER_TAGS.length}):`);
  for (const c of cases) console.log(`  ${c.ok ? '✓' : '✗'} ${c.label}${c.ok ? '' : `\n      ${c.detail}`}`);
  if (bad.length > 0) {
    console.error(`\n✗ فشل ${bad.length} فحصاً من ${cases.length} — الموقع قد يعرض إصداراً كاذباً أو رابطاً أجنبياً`);
    return EXIT.FAIL;
  }
  return EXIT.PASS;
}

async function selfcheck() {
  const pagePath = path.join(ROOT, PAGE_REL);
  const html = fs.readFileSync(pagePath, 'utf8');
  const scriptText = extractStateScript(html, ROOT);
  const cases = [];

  const occurrences = scriptText.split(TAG_FORMAT_CHECK).length - 1;
  if (occurrences !== 1) {
    throw new GuardError(
      `مُفسَد باطل: نصّ التحقّق من صيغة الوسم يظهر ${occurrences} مرة — لا أستطيع طمسه`
    );
  }
  const mutant = scriptText.split(TAG_FORMAT_CHECK).join('/* حذفه الفحص الذاتي (Ⓠ) */');

  /* Ⓠ بلا التحقّق: assets-v1 يُعرض ⇒ فحوص الرفض ترى الفرق. */
  {
    const page = await openPage(html, mutant, record('assets-v1'));
    const before = page.snapshot();
    await page.call();
    const after = page.snapshot();
    const problems = [];
    if (after.tag.join() === before.tag.join()) {
      problems.push('النسخة المطموسة عرضت القيمة نفسها — فالحارس أعمى');
    }
    if (!after.tag.some((t) => t === 'assets-v1')) {
      problems.push(`النسخة المطموسة لم تعرض «assets-v1» (عرضت «${after.tag[0]}»)`);
    }
    cases.push({
      label: 'Ⓠ نسخة بلا تحقّق صيغة الوسم ⇒ assets-v1 يُعرض عليها (فحص الرفض يرى الفرق)',
      ok: problems.length === 0,
      detail: problems.join(' · '),
    });
  }

  /* Ⓠ′ الضابط: النسخة المطموسة تعمل على وسم دلالي. */
  {
    const page = await openPage(html, mutant, record('v0.4.1'));
    await page.call();
    const after = page.snapshot();
    const problems = [];
    if (!after.tag.every((t) => t === 'v0.4.1')) problems.push(`النسخة المطموسة عرضت «${after.tag[0]}» على وسم دلالي`);
    cases.push({ label: 'Ⓠ′ ضابط: النسخة المطموسة تعمل على وسم دلالي v0.4.1', ok: problems.length === 0, detail: problems.join(' · ') });
  }

  /* Ⓡ حذف حارس الأصل ⇒ رابط أجنبي يتسرّب لـ.js-exe-link. */
  {
    if (!scriptText.includes(ORIGIN_CHECK_EXE) || !scriptText.includes(ORIGIN_CHECK_MSI)) {
      throw new GuardError('مُفسَد باطل: نصّ حارس الأصل لا يظهر — لا أستطيع طمسه');
    }
    const mutantOrigin = scriptText
      .split(ORIGIN_CHECK_EXE).join('if (true) {')
      .split(ORIGIN_CHECK_MSI).join('if (true) {');
    const badUrl = 'https://evil.example/HaramLite_0.4.0_x64-setup.exe';
    const page = await openPage(html, mutantOrigin, record('v0.4.0', { exeUrl: badUrl, msiUrl: badUrl }));
    await page.call();
    const after = page.snapshot();
    const problems = [];
    if (!after.exeLink.includes(badUrl)) {
      problems.push(`النسخة المطموسة لم تسرّب الرابط الأجنبي (${after.exeLink[0]})`);
    }
    cases.push({
      label: 'Ⓡ نسخة بلا حارس أصل ⇒ رابط أجنبي يتسرّب لـ.js-exe-link',
      ok: problems.length === 0,
      detail: problems.join(' · '),
    });
  }

  const bad = cases.filter((c) => !c.ok);
  console.log(`\nالفحص الذاتي — ${cases.length} حالة:`);
  for (const c of cases) console.log(`  ${c.ok ? '✓' : '✗'} ${c.label}${c.ok ? '' : `\n      ${c.detail}`}`);
  if (bad.length > 0) {
    console.error(`\n✗ الفحص الذاتي سقط في ${bad.length} حالة`);
    return EXIT.FAIL;
  }
  console.log('✓ حارسا صيغة الوسم وأصل التنزيل المشحونان يمنعان التلوّث — وطمس أيٍّ منهما يُسقط فحصاً.');
  return EXIT.PASS;
}

const USAGE = `الاستعمال: node scripts/check-site-latest-trust.cjs [--selfcheck] [--help]

  --selfcheck   يفحص الحارس نفسه: طمس حارس صيغة الوسم وحارس أصل التنزيل
  --help        هذه الرسالة`;

async function main() {
  const argv = process.argv.slice(2);
  let selfcheckMode = false;
  for (const a of argv) {
    if (a === '--selfcheck') selfcheckMode = true;
    else if (a === '--help' || a === '-h') { console.log(USAGE); return EXIT.PASS; }
    else throw new GuardError(`وسيط غير معروف: ${a}`);
  }
  if (selfcheckMode) return selfcheck();
  const code = await runChecks();
  if (code === EXIT.PASS) {
    console.log('✓ الموقع لا يثق بـlatest ولا بأصل غريب: الوحدات الموحّدة تحرس الرئيسية والأدلة.');
  }
  return code;
}

if (require.main === module) {
  main()
    .then((code) => { process.exitCode = code; })
    .catch((err) => {
      process.stderr.write(`✗ ${err && err.message ? err.message : String(err)}\n`);
      process.exitCode = err instanceof GuardError ? err.code : EXIT.FAIL;
    });
}

module.exports = { extractStateScript, TAG_FORMAT_CHECK, ORIGIN_CHECK_EXE, NON_SEMVER_TAGS };
