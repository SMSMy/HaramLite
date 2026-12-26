#!/usr/bin/env node
/* حارس أوامر الوثائق (م٠ · خطة 0.3.0 + تشديد F-P3-07)
 *
 * **العلّة المقيسة**: أوامر كُتبت من الذاكرة لا من package.json وصلت إلى وثائق
 * معتمدة (`pnpm test` بدل `pnpm test:web`، و`pnpm i18n` الذي لا وجود له).
 * **والتشديد (F-P3-07)**: كان `pnpm run <x>` يُقبل كأمر مدمج بلا فحص `<x>`!
 * الآن يُستخرج اسم السكربت التالي لـ`pnpm run <script>` (في الكتل المسوّرة
 * والـspan السطري) ويُشترط وجوده في `package.json` scripts. كما يُستثنى ما سبقته
 * راية مثل `--dir worker run ...` وهو أمر مساحة عمل مستقلة بـ`worker/package.json`.
 *
 * الاستعمال:
 *   node scripts/check-doc-commands.cjs [--selfcheck] [ملفات...]
 */
'use strict';

const { execSync, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const BUILTINS = new Set([
  'install', 'i', 'add', 'update', 'up', 'remove', 'rm', 'uninstall', 'unlink',
  'link', 'import', 'dlx', 'exec', 'run', 'create', 'init', 'env', 'setup',
  'store', 'prune', 'why', 'list', 'ls', 'la', 'll', 'outdated', 'rebuild',
  'audit', 'licenses', 'bin', 'patch', 'patch-commit', 'patch-remove',
  'approve-builds', 'config', 'root', 'help', 'completion', 'self-update',
  'recursive', 'publish', 'pack', 'info', 'view', 'test-interactive',
]);

const TOKEN = /^[a-z0-9][a-z0-9:@._/-]*$/i;

function collectFiles(cwd = process.cwd()) {
  const tracked = execSync('git ls-files -- "*.md"', { cwd, encoding: 'utf8' })
    .split(/\r?\n/)
    .filter(Boolean);
  const local = execSync('git ls-files --others --ignored --exclude-standard -- "docs/PLAN-*.md"', {
    cwd,
    encoding: 'utf8',
  })
    .split(/\r?\n/)
    .filter(Boolean);
  return [...new Set([...tracked, ...local])];
}

function extractLineCommands(file, line, lineNo, where) {
  const out = [];
  for (const m of line.matchAll(/\bpnpm\s+([A-Za-z0-9][A-Za-z0-9:@._/-]*)/g)) {
    const before = line.slice(0, m.index);
    const token = m[1];
    out.push({ file, line: lineNo, token, where, kind: 'cmd' });
    if (token === 'run') {
      // `--dir` starts with '-', so `pnpm --dir worker run <script>` never matches above.
      const rest = line.slice(m.index + m[0].length);
      const scriptMatch = rest.match(/^\s+([A-Za-z0-9][A-Za-z0-9:@._/-]*)/);
      if (scriptMatch && TOKEN.test(scriptMatch[1])) {
        out.push({ file, line: lineNo, token: scriptMatch[1], where: where + ':run', kind: 'run' });
      }
    }
  }
  return out;
}

function extractCommands(file, text) {
  const out = [];
  const lines = text.split(/\r?\n/);
  let inFence = false;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^\s*(```|~~~)/.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (inFence) {
      out.push(...extractLineCommands(file, line, i + 1, 'fence'));
      continue;
    }
    for (const span of line.matchAll(/`([^`\n]+)`/g)) {
      const inner = span[1].trim();
      const m = inner.match(/^pnpm\s+(.+)$/);
      if (m) {
        out.push(...extractLineCommands(file, 'pnpm ' + m[1], i + 1, 'span'));
      }
    }
  }
  return out;
}

function runSelfcheck() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hl-doc-cmd-'));
  try {
    const pkgPath = path.join(tmp, 'package.json');
    fs.writeFileSync(pkgPath, JSON.stringify({ name: 't', private: true, scripts: { 'test:web': 'vitest run' } }), 'utf8');
    const cases = [];
    const checkCase = (label, md, wantPass) => {
      const f = path.join(tmp, 'doc.md');
      fs.writeFileSync(f, md, 'utf8');
      const r = spawnSync(process.execPath, [__filename, '--root', tmp, f], { encoding: 'utf8' });
      const ok = wantPass ? r.status === 0 : r.status === 1;
      cases.push({ label, ok, detail: `exit=${r.status} out=${((r.stdout || '') + (r.stderr || '')).trim().slice(0, 140)}` });
    };
    checkCase('ضابط: pnpm run test:web موجود في scripts', 'شغّل `pnpm run test:web`\n', true);
    checkCase('مُفسَد: pnpm run سكربت-وهمي غير موجود في scripts', 'شغّل `pnpm run nonexistent_script`\n', false);
    checkCase('مُفسَد: كتلة مسوّرة فيها pnpm run ghost', '```bash\npnpm run ghost\n```\n', false);
    checkCase('ضابط: pnpm --dir worker run typecheck لا يُفحص كسكربت جذر', 'شغّل `pnpm test:web` و`pnpm --dir worker run typecheck`\n', true);
    const bad = cases.filter((c) => !c.ok);
    for (const c of cases) console.log(`  ${c.ok ? '✓' : '✗'} ${c.label}${c.ok ? '' : ' — ' + c.detail}`);
    if (bad.length) {
      console.error(`✗ فشل الفحص الذاتي (${bad.length}/${cases.length})`);
      return 1;
    }
    console.log(`✓ فحص doc-commands الذاتي: ${cases.length}/${cases.length} حالة`);
    return 0;
  } finally {
    try { fs.rmSync(tmp, { recursive: true, force: true }); } catch (e) {}
  }
}

let rootArg = process.cwd();
const files = [];
let selfcheckMode = false;
const argv = process.argv.slice(2);
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === '--selfcheck') selfcheckMode = true;
  else if (argv[i] === '--root') {
    if (!argv[i + 1]) { console.error('--root needs path'); process.exit(2); }
    rootArg = path.resolve(argv[++i]);
  } else {
    files.push(argv[i]);
  }
}

if (selfcheckMode) process.exit(runSelfcheck());

const pkgPath = path.join(rootArg, 'package.json');
const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
const scripts = new Set(Object.keys(pkg.scripts || {}));

const allFiles = files.length > 0 ? files : collectFiles(rootArg);
if (allFiles.length === 0) {
  console.error('صفر ملفات .md لفحصها');
  process.exit(2);
}

let commands = [];
for (const file of allFiles) {
  const abs = path.resolve(rootArg, file);
  if (!fs.existsSync(abs)) continue;
  commands = commands.concat(extractCommands(file, fs.readFileSync(abs, 'utf8')));
}
if (commands.length === 0) {
  console.error('صفر أمر pnpm مستخرج');
  process.exit(2);
}

const unknown = [];
for (const c of commands) {
  if (!TOKEN.test(c.token)) continue;
  if (c.kind === 'run') {
    if (!scripts.has(c.token)) unknown.push(c);
    continue;
  }
  if (BUILTINS.has(c.token)) continue;
  if (scripts.has(c.token)) continue;
  unknown.push(c);
}

if (unknown.length > 0) {
  console.error(`check-doc-commands: ${unknown.length} أمر pnpm غير معرّف:`);
  const seen = new Set();
  for (const c of unknown) {
    const key = `${c.file}:${c.line}:${c.kind}:${c.token}`;
    if (seen.has(key)) continue;
    seen.add(key);
    console.error(`  - ${c.file}:${c.line} (${c.where}) → pnpm ${c.kind === 'run' ? 'run ' : ''}${c.token}`);
  }
  process.exit(1);
}

const unique = new Set(commands.map((c) => c.token));
console.log(
  'check-doc-commands: ' + commands.length + ' رمز pnpm في ' + allFiles.length +
    ' ملف md (' + unique.size + ' فريداً) — كلها سكربتات أو أوامر مدمجة صالحة'
);
