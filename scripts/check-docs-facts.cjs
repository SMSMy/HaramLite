#!/usr/bin/env node
/* حارس اتساق حقائق الوثائق (F-P1-52 · F-P2-07 · F-P2-48 · F-P3-07)
 * يقيس الوثائق مقابل مصادر الحقيقة في الكود:
 *   1) المحدّث النشط (`plugins.updater.active: true` في tauri.conf.json) ⇒ لا تبقى
 *      عبارات «التحديث الذاتي معطّل/متوقف/disabled/active: false» في الوثائق الحيّة،
 *      مع وجود إشارة لـminisign / tauri_plugin_updater / latest.json.
 *   2) تكافؤ صلاحيات الإضافة: كل صلاحية في `browser-extension/manifest.json` مذكورة
 *      في PRIVACY.md و docs/{PRIVACY,bridge-privacy,TRANSPARENCY}.html و README*.md.
 *   3) صفر استخدام لـ`document.write` في أي صفحة HTML تحت docs/.
 *   4) اتساق إصدار lang.js الاحتياطي مع package.json، وإصدار الإضافة في README*.md
 *      والـTHREAT-MODEL.md مع browser-extension/manifest.json.
 *   5) SECURITY.md يغطي worker/ وharamtube/ وtelegram_rotate_token وجدول الإصدارات المدعومة.
 *   6) تطابق بصمات `COMPONENTS` بين repair.rs و scripts/fetch_redist.js.
 *
 * الاستعمال: node scripts/check-docs-facts.cjs [--root <dir>] [--selfcheck]
 */
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { parseRepairComponents } = require('./lib/rust-const.cjs');

const DEFAULT_ROOT = path.resolve(__dirname, '..');

const STALE_UPDATER_PATTERNS = [
  /in-app self-update is currently disabled/i,
  /التحديث الذاتي داخل التطبيق متوقف حالياً/,
  /فحص التحديثات \(معطّل حالياً/,
  /check for updates \(disabled in this build\)/i,
  /التحديث الذاتي للتطبيق: معطّل/,
  /The app's self-updater: switched off/i,
  /active:\s*false/,
  /createUpdaterArtifacts:\s*false/,
];

function walkHtml(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory() && e.name !== 'assets') walkHtml(p, out);
    else if (e.name.endsWith('.html')) out.push(p);
  }
  return out;
}

function checkRoot(root) {
  const errors = [];
  const confPath = path.join(root, 'src-tauri', 'tauri.conf.json');
  const manPath = path.join(root, 'browser-extension', 'manifest.json');
  const pkgPath = path.join(root, 'package.json');
  const repairPath = path.join(root, 'src-tauri', 'src', 'repair.rs');
  const redistPath = path.join(root, 'scripts', 'fetch_redist.js');

  for (const [label, p] of [['tauri.conf.json', confPath], ['manifest.json', manPath], ['package.json', pkgPath]]) {
    if (!fs.existsSync(p)) {
      return { code: 2, errors: [`بنية غير صالحة: ${label} مفقود عند ${p}`], checks: 0 };
    }
  }

  const conf = JSON.parse(fs.readFileSync(confPath, 'utf8'));
  const extMan = JSON.parse(fs.readFileSync(manPath, 'utf8'));
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  const updaterActive = Boolean(conf.plugins && conf.plugins.updater && conf.plugins.updater.active === true);
  let checks = 0;

  // 1) Updater truth
  if (updaterActive) {
    const liveDocs = [
      'README.md',
      'README.ar.md',
      'docs/PRIVACY.html',
      'docs/TRANSPARENCY.html',
      'qa/TEST-MATRIX.md',
      'src-tauri/src/update_check.rs',
    ];
    for (const rel of liveDocs) {
      const abs = path.join(root, rel);
      if (!fs.existsSync(abs)) continue;
      const text = fs.readFileSync(abs, 'utf8');
      checks++;
      for (const re of STALE_UPDATER_PATTERNS) {
        if (re.test(text)) {
          errors.push(`${rel}: يحمل ادعاء تحديث ذاتي معطّل (${re}) بينما updater.active=true`);
        }
      }
    }
    for (const rel of ['README.md', 'README.ar.md', 'docs/PRIVACY.html', 'docs/TRANSPARENCY.html', 'SECURITY.md']) {
      const abs = path.join(root, rel);
      if (!fs.existsSync(abs)) continue;
      const text = fs.readFileSync(abs, 'utf8');
      checks++;
      if (!/minisign|tauri_plugin_updater|latest\.json/i.test(text)) {
        errors.push(`${rel}: لا يذكر آلية التحديث النشط (minisign / tauri_plugin_updater / latest.json)`);
      }
    }
  }

  // 2) Extension permissions parity
  const perms = Array.isArray(extMan.permissions) ? extMan.permissions : [];
  if (perms.length > 0) {
    const permDocs = ['PRIVACY.md', 'docs/PRIVACY.html', 'docs/bridge-privacy.html', 'docs/TRANSPARENCY.html', 'README.md', 'README.ar.md'];
    for (const rel of permDocs) {
      const abs = path.join(root, rel);
      if (!fs.existsSync(abs)) { errors.push(`ملف مفقود: ${rel}`); continue; }
      const text = fs.readFileSync(abs, 'utf8');
      checks++;
      for (const perm of perms) {
        if (!text.includes(perm)) {
          errors.push(`${rel}: صلاحية «${perm}» المعرّفة في manifest.json غير مذكورة`);
        }
      }
    }
  }

  // 3) Zero document.write in docs/**/*.html
  const docsDir = path.join(root, 'docs');
  const htmls = walkHtml(docsDir);
  for (const f of htmls) {
    const t = fs.readFileSync(f, 'utf8');
    checks++;
    if (t.includes('document.write(')) {
      errors.push(`${path.relative(root, f).replace(/\\/g, '/')}: يحتوي document.write(`);
    }
  }

  // 4) Version freshness
  const langPath = path.join(root, 'docs', 'assets', 'lang.js');
  if (fs.existsSync(langPath)) {
    const lang = fs.readFileSync(langPath, 'utf8');
    const m = lang.match(/return\s+'(\d+\.\d+\.\d+)';/);
    checks++;
    if (!m || m[1] !== pkg.version) {
      errors.push(`docs/assets/lang.js: احتياطي الإصدار «${m ? m[1] : '?'}» لا يطابق package.json «${pkg.version}»`);
    }
  }
  for (const rel of ['README.md', 'README.ar.md']) {
    const abs = path.join(root, rel);
    if (!fs.existsSync(abs)) continue;
    const text = fs.readFileSync(abs, 'utf8');
    checks++;
    if (!text.includes(`version: ${extMan.version}`) && !text.includes(`إصدار الإضافة: ${extMan.version}`)) {
      errors.push(`${rel}: لا يذكر إصدار الإضافة الحالي ${extMan.version}`);
    }
  }
  const tmPath = path.join(root, 'docs', 'THREAT-MODEL.md');
  if (fs.existsSync(tmPath)) {
    const tm = fs.readFileSync(tmPath, 'utf8');
    checks++;
    if (!tm.includes(pkg.version) || !tm.includes(extMan.version)) {
      errors.push(`docs/THREAT-MODEL.md: ترويسة الإصدار لا تطابق ${pkg.version} / ${extMan.version}`);
    }
  }

  // 5) SECURITY.md coverage
  const secPath = path.join(root, 'SECURITY.md');
  if (fs.existsSync(secPath)) {
    const sec = fs.readFileSync(secPath, 'utf8');
    for (const needle of ['Supported versions', 'worker/', 'haramtube/', 'telegram_rotate_token']) {
      checks++;
      if (!sec.includes(needle)) {
        errors.push(`SECURITY.md: ينقصه «${needle}»`);
      }
    }
  } else {
    errors.push('SECURITY.md مفقود');
  }

  // 6) repair.rs COMPONENTS vs fetch_redist.js
  if (fs.existsSync(repairPath) && fs.existsSync(redistPath)) {
    const parsed = parseRepairComponents(fs.readFileSync(repairPath, 'utf8'));
    const redist = fs.readFileSync(redistPath, 'utf8');
    checks++;
    if (!parsed.found || parsed.components.length === 0) {
      errors.push('تعذّر قراءة COMPONENTS من src-tauri/src/repair.rs');
    } else {
      for (const c of parsed.components) {
        if (!redist.includes(c.sha256)) {
          errors.push(`scripts/fetch_redist.js: يفتقد بصمة ${c.key} (${c.sha256.slice(0, 12)}…) من repair.rs`);
        }
      }
    }
  }

  if (checks === 0) {
    return { code: 2, errors: ['صفر فحص — «صفر مدخل ليس نجاحاً»'], checks: 0 };
  }
  return { code: errors.length ? 1 : 0, errors, checks };
}

function runSelfcheck() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hl-docs-facts-'));
  try {
    const base = path.join(tmp, 'base');
    const mk = (rel, content) => {
      const p = path.join(base, rel);
      fs.mkdirSync(path.dirname(p), { recursive: true });
      fs.writeFileSync(p, content, 'utf8');
    };
    const validHash = 'a'.repeat(64);
    mk('src-tauri/tauri.conf.json', JSON.stringify({ version: '0.3.3', plugins: { updater: { active: true } } }));
    mk('browser-extension/manifest.json', JSON.stringify({ version: '1.1.13', permissions: ['contextMenus', 'nativeMessaging', 'activeTab', 'storage'] }));
    mk('package.json', JSON.stringify({ version: '0.3.3' }));
    mk('docs/assets/lang.js', "return '0.3.3';\n");
    mk('docs/PRIVACY.html', '<p>minisign storage contextMenus nativeMessaging activeTab</p>\n');
    mk('docs/TRANSPARENCY.html', '<p>minisign storage contextMenus nativeMessaging activeTab</p>\n');
    mk('docs/bridge-privacy.html', '<p>storage contextMenus nativeMessaging activeTab</p>\n');
    mk('docs/THREAT-MODEL.md', '# 0.3.3 / 1.1.13\n');
    mk('README.md', 'version: 1.1.13 · minisign · contextMenus nativeMessaging activeTab storage\n');
    mk('README.ar.md', 'إصدار الإضافة: 1.1.13 · minisign · contextMenus nativeMessaging activeTab storage\n');
    mk('PRIVACY.md', 'storage contextMenus nativeMessaging activeTab\n');
    mk('SECURITY.md', '# Supported versions\nworker/ haramtube/ telegram_rotate_token minisign\n');
    mk('qa/TEST-MATRIX.md', 'minisign\n');
    mk('src-tauri/src/update_check.rs', '// minisign\n');
    mk('src-tauri/src/repair.rs', `pub const COMPONENTS: &[Component] = &[\n Component { key: "ffmpeg", asset: "ffmpeg-lgpl.exe", local: "ffmpeg.exe", sha256: "${validHash}", subdir: "bin" },\n];\n`);
    mk('scripts/fetch_redist.js', `const x = "${validHash}";\n`);

    const runCase = (label, mutate, expectCode) => {
      const dir = path.join(tmp, 'c-' + Math.random().toString(36).slice(2));
      fs.cpSync(base, dir, { recursive: true });
      if (mutate) mutate(dir);
      const r = spawnSync(process.execPath, [__filename, '--root', dir], { encoding: 'utf8' });
      return { label, ok: r.status === expectCode, detail: `exit=${r.status} (want ${expectCode}) ${((r.stdout || '') + (r.stderr || '')).trim().slice(0, 100)}` };
    };

    const cases = [
      runCase('ضابط: قاعدة سليمة تماماً ⇒ 0', null, 0),
      runCase('مُفسَد: PRIVACY.html يدّعي active: false', (d) => fs.appendFileSync(path.join(d, 'docs/PRIVACY.html'), 'active: false\n'), 1),
      runCase('مُفسَد: bridge-privacy.html ينقصه storage', (d) => fs.writeFileSync(path.join(d, 'docs/bridge-privacy.html'), 'contextMenus nativeMessaging activeTab\n'), 1),
      runCase('مُفسَد: document.write في صفحة HTML', (d) => fs.writeFileSync(path.join(d, 'docs/404.html'), '<script>document.write("x")</script>\n'), 1),
      runCase('مُفسَد: lang.js إصدار قديم', (d) => fs.writeFileSync(path.join(d, 'docs/assets/lang.js'), "return '0.2.5';\n"), 1),
      runCase('مُفسَد: SECURITY.md ينقصه telegram_rotate_token', (d) => fs.writeFileSync(path.join(d, 'SECURITY.md'), 'Supported versions worker/ haramtube/\n'), 1),
      runCase('مُفسَد: fetch_redist.js بصمة مخالفة', (d) => fs.writeFileSync(path.join(d, 'scripts/fetch_redist.js'), `const x = "${'b'.repeat(64)}";\n`), 1),
      runCase('صفر مدخل: tauri.conf.json مفقود ⇒ 2', (d) => fs.rmSync(path.join(d, 'src-tauri/tauri.conf.json')), 2),
    ];
    const bad = cases.filter((c) => !c.ok);
    for (const c of cases) console.log(`  ${c.ok ? '✓' : '✗'} ${c.label}${c.ok ? '' : ' — ' + c.detail}`);
    if (bad.length) {
      console.error(`✗ فشل فحص docs-facts الذاتي (${bad.length}/${cases.length})`);
      return 1;
    }
    console.log(`✓ فحص docs-facts الذاتي: ${cases.length}/${cases.length} حالة`);
    return 0;
  } finally {
    try { fs.rmSync(tmp, { recursive: true, force: true }); } catch (e) {}
  }
}

if (require.main === module) {
  const argv = process.argv.slice(2);
  let root = DEFAULT_ROOT;
  let selfcheck = false;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--selfcheck') selfcheck = true;
    else if (argv[i] === '--root') {
      if (!argv[i + 1]) { console.error('--root needs dir'); process.exit(2); }
      root = path.resolve(argv[++i]);
    } else {
      console.error('وسيط غير معروف: ' + argv[i]);
      process.exit(2);
    }
  }
  if (selfcheck) process.exit(runSelfcheck());
  const { code, errors, checks } = checkRoot(root);
  if (code !== 0) {
    console.error(`✗ حارس حقائق الوثائق (${errors.length} خطأ):`);
    for (const e of errors) console.error('  - ' + e);
    process.exit(code);
  }
  console.log(`✓ حقائق الوثائق متسقة (${checks} فحصاً): المحدّث النشط · الصلاحيات · صفر document.write · الإصدارات · SECURITY · البصمات`);
}
