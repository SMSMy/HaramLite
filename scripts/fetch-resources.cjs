#!/usr/bin/env node
// ─────────────────────────────────────────────────────────────────────────────
// fetch-resources.cjs — بند 0.2.7 و-٨: جالب الموارد المحلية للمطوّر.
//
// Why: `bin/` and `models/` are gitignored, so a fresh clone cannot run
// `cargo test` (the tests need `bin/` and `models/`) nor build the app until
// someone copies four large files by hand (docs/CONTRIBUTING.md §الملفات
// المستثناة). This script is that step, automated and *verified*.
//
// Trust model — the fingerprint comes from the SOURCE, never from the network:
//   • the four core assets are read at runtime from `src-tauri/src/repair.rs`
//     → `pub const COMPONENTS` → fields `key`, `asset`, `local`, `sha256`,
//       `subdir` (the same compile-time anchor the in-app repair wizard and
//       release CI trust: و-٣, `download_and_verify`).
//   • the 16 CUDA DLLs are read at runtime from `src-tauri/src/cuda_runtime.rs`
//     → `pub const CUDA_FILES` (names) and `pub const CUDA_FILE_SHA256`
//       (name, sha256) pairs — و-٢ pins them in the binary *because* the
//       remote `cuda-runtime-manifest.json` is self-describing and therefore
//       NOT a trust anchor. The manifest is fetched only for names/URLs and is
//       cross-checked against the pins; a manifest that disagrees is refused.
// Reading the pins from the Rust source (instead of copying them here) means
// this script cannot silently drift from what the shipped binary enforces.
//
// Writes ONLY into `<repo>/bin/` and `<repo>/models/`. No npm dependencies —
// Node standard library only.
//
// Usage:  node scripts/fetch-resources.cjs [options]
//   --verify-only     تحقّق من الملفات الموجودة بلا أي تنزيل (للمطوّر وللبوابة)
//   --cuda            اجلب أيضاً مكتبات CUDA الست عشرة (~2.3GB) — ثقيل، اختياري
//   --list            اطبع ما سيُجلب ثم اخرج (بلا شبكة)
//   --only=<names>    اقتصر على أصول بعينها (key أو اسم محلي أو اسم الأصل)، بفواصل
//   --force           أعد التنزيل حتى لو كان الملف موجوداً (لإصلاح ملف تالف)
//   --help, -h        هذه الرسالة
//
// Exit code: 0 = كل ما طُلب موجود ومطابق · 1 = أي فشل (نزول/تحقّق/استعمال).
// ─────────────────────────────────────────────────────────────────────────────
'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const { sliceConst, readField: field } = require('./lib/rust-const.cjs');
const https = require('node:https');
const path = require('node:path');
const zlib = require('node:zlib');
const { Transform } = require('node:stream');
const { pipeline } = require('node:stream/promises');

// ── Constants (mirrors src-tauri/src/repair.rs & .github/workflows/ci.yml) ───
const REPO = 'SMSMy/HaramLite';
const TAG = 'assets-v1';
const ASSET_BASE = `https://github.com/${REPO}/releases/download/${TAG}`;
// Direct release URL by design: `gh` is NOT assumed to exist (release CI uses
// it, a dev machine may not). GitHub answers this URL with a 302 to the asset
// host, which httpGet() follows — no CLI, no token, no npm package.
let ROOT = path.resolve(__dirname, '..');
function repairRsPath() { return path.join(ROOT, 'src-tauri', 'src', 'repair.rs'); }
function cudaRsPath() { return path.join(ROOT, 'src-tauri', 'src', 'cuda_runtime.rs'); }
function ytdlpManifestPath() { return path.join(ROOT, 'qa', 'yt-dlp-manifest.json'); }
const USER_AGENT = 'HaramLite-fetch-resources/0.2';
const SHA_RE = /^[0-9a-f]{64}$/;
// Mirror of cuda_runtime.rs::asset_name_ok — every name we join onto bin/ must
// be a bare filename, so a hostile manifest can never escape bin/ or models/.
const SAFE_NAME_RE = /^[A-Za-z0-9_.-]+$/;
const ALLOWED_SUBDIRS = new Set(['bin', 'models']);
const REDIRECTS = 5;

// ── CLI ─────────────────────────────────────────────────────────────────────
const USAGE = `الاستعمال: node scripts/fetch-resources.cjs [خيارات]

  --verify-only     تحقّق من الملفات الموجودة بلا تنزيل
  --cuda            اجلب أيضاً مكتبات CUDA الست عشرة (~2.3GB)
  --list            اطبع ما سيُجلب ثم اخرج (بلا شبكة)
  --only=<names>    اقتصر على أصول بعينها (key أو اسم محلي أو اسم الأصل)
  --force           أعد التنزيل حتى لو كان الملف موجوداً
  --root=<dir>      جذر المستودع (افتراضاً جذر السكربت)
  --help, -h        هذه الرسالة`;

function parseArgs(argv) {
  const opts = { verifyOnly: false, cuda: false, list: false, force: false, help: false, only: null, root: ROOT };
  for (let i = 0; i < argv.length; i += 1) {
    const raw = argv[i];
    const eq = raw.indexOf('=');
    const name = eq === -1 ? raw : raw.slice(0, eq);
    let value = eq === -1 ? null : raw.slice(eq + 1);
    if (value === null && (name === '--only' || name === '--root') && argv[i + 1] && !argv[i + 1].startsWith('--')) {
      value = argv[++i];
    }
    switch (name) {
      case '--verify-only': opts.verifyOnly = true; break;
      case '--cuda': opts.cuda = true; break;
      case '--list': opts.list = true; break;
      case '--force': opts.force = true; break;
      case '--help': case '-h': opts.help = true; break;
      case '--root': {
        if (!value) usageError('--root يحتاج مساراً');
        opts.root = path.resolve(value);
        break;
      }
      case '--only': {
        /* **الرايات تتراكم ولا يُستبدل بعضها بعضاً (2026-10-03).**
         * العطل المقيس: كان السطر `opts.only = value.split(...)` **إسناداً** ⇒
         * `--only=model --only=ffmpeg` يُبقي **الأخير وحده** و**يُسقط الأول صامتاً**،
         * والسكربت يخرج بـ`0` ويطبع «١ سليماً» ⇒ **نقص تجهيز صامت**: طلبٌ لم يُنفَّذ
         * ويبدو ناجحاً. ومثله في CI يعني **أداةً لا تُجلب** ثم **اختبارات تسقط بلا سبب ظاهر**.
         * ⇒ فالتجميع الآن **إضافة**. و`only` تبقى `null` إن لم يُمرَّر العلم إطلاقاً،
         * لأن `[]` **صادقة** في `if (!only)` فيُفسد مسار «بلا تقييد».
         * والصيغة المعتمدة في `ci.yml`: **علَم واحد بقيم مفصولة بفواصل** (والرايات المتعدّدة
         * تعمل أيضاً بعد هذا الإصلاح، فلا يُكسر استعمال قائم). */
        if (!value) usageError('--only يحتاج قيمة، مثال: --only=yt-dlp');
        const parts = value.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean);
        if (parts.length === 0) usageError('--only يحتاج قيمة غير فارغة');
        opts.only = [...(opts.only || []), ...parts];
        break;
      }
      default:
        usageError(`خيار غير معروف: ${raw}`);
    }
  }
  return opts;
}

function usageError(msg) {
  console.error(`✖ ${msg}\n\n${USAGE}`);
  process.exit(1);
}

// ── Reading the pinned fingerprints out of the Rust source ──────────────────
function mustSliceConst(source, decl) {
  const block = sliceConst(source, decl);
  if (block === null) {
    if (source.indexOf(decl) === -1) fail(`لم أجد «${decl}» — هل تغيّر اسم الثابت في الكود؟`);
    fail(`لم أجد نهاية المصفوفة بعد «${decl}»`);
  }
  return block;
}

/** The four core assets: repair.rs → COMPONENTS (fields key/asset/local/sha256/subdir). */
function readComponents(repairRs = repairRsPath()) {
  const src = fs.readFileSync(repairRs, 'utf8');
  const block = mustSliceConst(src, 'pub const COMPONENTS');
  const comps = [];
  for (const m of block.matchAll(/Component\s*\{([\s\S]*?)\}/g)) {
    const body = m[1];
    const c = {
      key: field(body, 'key'),
      asset: field(body, 'asset'),
      local: field(body, 'local'),
      sha256: field(body, 'sha256'),
      subdir: field(body, 'subdir'),
    };
    for (const [k, v] of Object.entries(c)) {
      if (!v) fail(`COMPONENTS (${REPAIR_RS}): حقل «${k}» ناقص أو غير مقروء`);
    }
    comps.push(c);
  }
  if (comps.length === 0) fail(`لم أقرأ أي مكوّن من ${REPAIR_RS}`);
  return comps;
}

/** The 16 CUDA names + pinned digests: cuda_runtime.rs → CUDA_FILES / CUDA_FILE_SHA256. */
function readCudaPins(cudaRs = cudaRsPath()) {
  const src = fs.readFileSync(cudaRs, 'utf8').replace(/^\s*\/\/.*$/gm, '');
  const names = [...mustSliceConst(src, 'pub const CUDA_FILES').matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  const pins = new Map();
  for (const m of mustSliceConst(src, 'pub const CUDA_FILE_SHA256').matchAll(
    /\(\s*"([^"]+)"\s*,\s*"([0-9a-f]{64})"\s*,?\s*\)/g,
  )) {
    pins.set(m[1], m[2]);
  }
  return { names, pins };
}

function isSafeRelPath(rel) {
  if (!rel || rel.startsWith('/') || rel.startsWith('\\') || rel.includes(':')) return false;
  const segs = rel.split('/');
  return segs.length > 0 && segs.every((s) => s !== '.' && s !== '..' && SAFE_NAME_RE.test(s));
}

/** Sanity-check the parsed pins before anything touches the disk. */
function validatePins(components, cuda, repairRs = repairRsPath(), cudaRs = cudaRsPath()) {
  for (const c of components) {
    if (!SHA_RE.test(c.sha256)) fail(`بصمة ${c.key} في ${repairRs} ليست SHA-256 سداسية عشرية`);
    if (!ALLOWED_SUBDIRS.has(c.subdir)) fail(`مجلد ${c.key} غير مسموح: ${c.subdir} (المسموح bin|models)`);
    if (!isSafeRelPath(c.local) || !SAFE_NAME_RE.test(c.asset)) fail(`اسم غير آمن في ${c.key}`);
  }
  for (const n of cuda.names) {
    if (!SAFE_NAME_RE.test(n)) fail(`اسم CUDA غير آمن: ${n}`);
  }
  if (cuda.names.length !== cuda.pins.size) {
    fail(`CUDA_FILES (${cuda.names.length}) و CUDA_FILE_SHA256 (${cuda.pins.size}) غير متطابقين — راجع ${cudaRs}`);
  }
  const dupes = new Set();
  for (const c of components) {
    if (dupes.has(c.sha256)) fail(`بصمة مكرّرة في COMPONENTS: ${c.sha256}`);
    dupes.add(c.sha256);
  }
}

// ── Filesystem + hashing ────────────────────────────────────────────────────
function fail(msg) {
  console.error(`✖ ${msg}`);
  process.exit(1);
}

function sha256File(file) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256');
    const stream = fs.createReadStream(file);
    stream.on('error', reject);
    stream.on('data', (chunk) => hash.update(chunk));
    stream.on('end', () => resolve(hash.digest('hex')));
  });
}

function targetPath(subdir, local) {
  const dest = path.join(ROOT, subdir, local);
  const rel = path.relative(ROOT, dest);
  if (rel.startsWith('..') || path.isAbsolute(rel)) fail(`مسار خارج المستودع مرفوض: ${dest}`);
  if (!ALLOWED_SUBDIRS.has(path.dirname(rel).split(path.sep)[0])) fail(`مسار خارج bin/ أو models/ مرفوض: ${dest}`);
  return dest;
}

// ── HTTP (node:https, manual redirects — GitHub release → objects host) ─────
function httpGet(url, redirectsLeft = REDIRECTS) {
  return new Promise((resolve, reject) => {
    if (redirectsLeft < 0) { reject(new Error('تحويلات كثيرة جداً (redirects)')); return; }
    https.get(url, { headers: { 'User-Agent': USER_AGENT } }, (res) => {
      const status = res.statusCode ?? 0;
      if (status >= 300 && status < 400 && res.headers.location) {
        res.resume();
        const next = new URL(res.headers.location, url).toString();
        httpGet(next, redirectsLeft - 1).then(resolve, reject);
        return;
      }
      if (status !== 200) {
        res.resume();
        reject(new Error(`HTTP ${status} من ${url}`));
        return;
      }
      resolve(res);
    }).on('error', (err) => reject(new Error(`شبكة: ${err.message} (${url})`)));
  });
}

function httpGetText(url) {
  return httpGet(url).then((res) => new Promise((resolve, reject) => {
    const chunks = [];
    res.on('data', (c) => chunks.push(c));
    res.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    res.on('error', reject);
  }));
}

/**
 * Stream `url` into `<dest>.download` hashing as it goes, verify SHA-256, then
 * promote atomically. A partial or mismatching file NEVER becomes `dest` and is
 * deleted — the same invariant as repair.rs::download_and_verify (و-٣).
 */
async function downloadVerified(url, dest, expectSha, label) {
  const tmp = `${dest}.download`;
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  let received = 0;
  let seen = 0;
  const cleanTmp = () => { try { fs.unlinkSync(tmp); } catch { /* already gone */ } };
  try {
    const res = await httpGet(url);
    const total = Number(res.headers['content-length'] ?? 0);
    const hash = crypto.createHash('sha256');
    const meter = new Transform({
      transform(chunk, _enc, cb) {
        hash.update(chunk);
        received += chunk.length;
        if (total > 0) {
          const pct = Math.floor((received / total) * 100);
          if (pct >= seen + 25) { seen = pct - (pct % 25); console.log(`    … ${seen}% (${received}/${total} bytes)`); }
        }
        cb(null, chunk);
      },
    });
    await pipeline(res, meter, fs.createWriteStream(tmp));
    const actual = hash.digest('hex');
    if (actual !== expectSha) {
      cleanTmp();
      throw new Error(
        `بصمة ${label} لا تطابق المثبَّت (SHA-256)\n`
        + `    المتوقَّع: ${expectSha}\n`
        + `    المقروء:  ${actual}\n`
        + `    الحجم:    ${received} bytes — حُذف الملف الجزئي، ولم يُعتمد شيء`,
      );
    }
    fs.renameSync(tmp, dest); // atomic promote
    return { sha256: actual, size: received };
  } catch (err) {
    cleanTmp();
    throw err;
  }
}

// ── Core: fetch (or verify) the four repair.rs components ───────────────────
function rel(p) { return path.relative(ROOT, p).split(path.sep).join('/'); }

const MAX_ZIP_ENTRIES = 4096;
const MAX_ENTRY_BYTES = 128 * 1024 * 1024;
const MAX_TOTAL_BYTES = 200 * 1024 * 1024;
const WIN_RESERVED_STEMS = new Set([
  'CON', 'PRN', 'AUX', 'NUL',
  'COM1', 'COM2', 'COM3', 'COM4', 'COM5', 'COM6', 'COM7', 'COM8', 'COM9',
  'LPT1', 'LPT2', 'LPT3', 'LPT4', 'LPT5', 'LPT6', 'LPT7', 'LPT8', 'LPT9',
]);

function hasUnsafeControlOrWinChar(s) {
  for (let i = 0; i < s.length; i += 1) {
    const code = s.charCodeAt(i);
    if (code < 0x20 || '<>"|?*'.includes(s[i])) return true;
  }
  return false;
}

function sanitizeZipEntryPath(name) {
  if (!name || name.startsWith('/') || name.startsWith('\\') || name.includes(':') || hasUnsafeControlOrWinChar(name)) {
    throw new Error(`مسار غير آمن في أرشيف ZIP: ${name}`);
  }
  const isDir = name.endsWith('/') || name.endsWith('\\');
  const segs = [];
  for (const seg of name.split(/[\\/]/)) {
    if (!seg || seg === '.') continue;
    if (seg === '..') throw new Error(`محاولة اجتياز مسار (zip-slip) مرفوضة: ${name}`);
    if (seg.endsWith(' ') || seg.endsWith('.')) throw new Error(`لاحقة مسار ويندوز غير صالحة في أرشيف ZIP: ${name}`);
    const stem = seg.replace(/[ .]+$/, '').split('.')[0].replace(/[ .]+$/, '').toUpperCase();
    if (WIN_RESERVED_STEMS.has(stem)) throw new Error(`اسم ملف محجوز مرفوض في أرشيف ZIP: ${name}`);
    segs.push(seg);
  }
  return { rel: segs.join(path.sep), normKey: segs.join('/').toLowerCase(), isDir };
}

function extractZipSafely(zipPath, destDir) {
  const buf = fs.readFileSync(zipPath);
  if (buf.length < 22) throw new Error('أرشيف ZIP أصغر من اللازم');
  let eocd = -1;
  const minOff = Math.max(0, buf.length - 65557);
  for (let i = buf.length - 22; i >= minOff; i -= 1) {
    if (buf.readUInt32LE(i) === 0x06054b50 && i + 22 + buf.readUInt16LE(i + 20) === buf.length) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error('لم يُعثر على نهاية الدليل المركزي في ZIP');
  const total = buf.readUInt16LE(eocd + 10);
  const cdSize = buf.readUInt32LE(eocd + 12);
  const cdOffset = buf.readUInt32LE(eocd + 16);
  if (total === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) throw new Error('ZIP64 غير مدعوم');
  if (total > MAX_ZIP_ENTRIES) throw new Error(`عدد ملفات ZIP (${total}) يتجاوز السقف (${MAX_ZIP_ENTRIES})`);
  if (cdOffset + cdSize > eocd) throw new Error('حدود الدليل المركزي في ZIP غير صالحة');
  fs.mkdirSync(destDir, { recursive: true });
  const seenFiles = new Set();
  const seenDirs = new Set();
  const fileAncestors = new Set();
  let totalExtracted = 0;
  let pos = cdOffset;
  for (let idx = 0; idx < total; idx += 1) {
    if (pos + 46 > cdOffset + cdSize || buf.readUInt32LE(pos) !== 0x02014b50) throw new Error('توقيع الدليل المركزي تالف في ZIP');
    const versionMadeBy = buf.readUInt16LE(pos + 4);
    const flags = buf.readUInt16LE(pos + 8);
    const method = buf.readUInt16LE(pos + 10);
    const crc32 = buf.readUInt32LE(pos + 16);
    const compSize = buf.readUInt32LE(pos + 20);
    const uncompSize = buf.readUInt32LE(pos + 24);
    const nameLen = buf.readUInt16LE(pos + 28);
    const extraLen = buf.readUInt16LE(pos + 30);
    const commentLen = buf.readUInt16LE(pos + 32);
    const extAttrs = buf.readUInt32LE(pos + 38);
    const lfhOff = buf.readUInt32LE(pos + 42);
    const recEnd = pos + 46 + nameLen + extraLen + commentLen;
    if (recEnd > cdOffset + cdSize) throw new Error('مدخل مبتور في الدليل المركزي لـ ZIP');
    const name = buf.subarray(pos + 46, pos + 46 + nameLen).toString('utf8');
    pos = recEnd;
    if ((flags & 1) !== 0) throw new Error(`ملف مشفّر مرفوض: ${name}`);
    const posixType = (extAttrs >>> 16) & 0o170000;
    if (posixType === 0o120000) throw new Error(`رابط رمزي مرفوض: ${name}`);
    if ((versionMadeBy >> 8) === 3 && posixType !== 0 && posixType !== 0o100000 && posixType !== 0o040000) {
      throw new Error(`نوع ملف POSIX غير عادي مرفوض: ${name}`);
    }
    if (uncompSize > MAX_ENTRY_BYTES) throw new Error(`حجم الملف ${name} يتجاوز السقف المسموح`);
    const { rel, normKey, isDir } = sanitizeZipEntryPath(name);
    if (!rel) continue;
    if (isDir) {
      if (seenFiles.has(normKey)) throw new Error(`مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: ${name}`);
      seenDirs.add(normKey);
      fs.mkdirSync(path.join(destDir, rel), { recursive: true });
      continue;
    }
    if (seenFiles.has(normKey) || seenDirs.has(normKey) || fileAncestors.has(normKey)) {
      throw new Error(`مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: ${name}`);
    }
    const parts = normKey.split('/');
    for (let k = 1; k < parts.length; k += 1) {
      const anc = parts.slice(0, k).join('/');
      if (seenFiles.has(anc)) throw new Error(`مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: ${name}`);
      fileAncestors.add(anc);
    }
    seenFiles.add(normKey);
    if (lfhOff + 30 > cdOffset || buf.readUInt32LE(lfhOff) !== 0x04034b50) throw new Error(`ترويسة ملف غير صالحة: ${name}`);
    if (buf.readUInt16LE(lfhOff + 8) !== method) throw new Error(`تناقض طريقة الضغط للملف ${name}`);
    const lfhNameLen = buf.readUInt16LE(lfhOff + 26);
    const lfhExtraLen = buf.readUInt16LE(lfhOff + 28);
    const dataStart = lfhOff + 30 + lfhNameLen + lfhExtraLen;
    if (dataStart + compSize > cdOffset) throw new Error(`بيانات مضغوطة تتجاوز الدليل للملف ${name}`);
    const slice = buf.subarray(dataStart, dataStart + compSize);
    let data;
    if (method === 0) {
      if (compSize !== uncompSize) throw new Error(`تناقض حجم Stored للملف ${name}`);
      data = slice;
    } else if (method === 8) {
      data = zlib.inflateRawSync(slice, { maxOutputLength: MAX_ENTRY_BYTES });
    } else {
      throw new Error(`طريقة ضغط غير مدعومة (${method}) للملف ${name}`);
    }
    totalExtracted += data.length;
    if (totalExtracted > MAX_TOTAL_BYTES) throw new Error(`إجمالي حجم فكّ أرشيف ZIP يتجاوز السقف (${MAX_TOTAL_BYTES})`);
    if (data.length !== uncompSize) throw new Error(`تفاوت الحجم عند فكّ ${name}`);
    if ((zlib.crc32(data) >>> 0) !== crc32) throw new Error(`عدم تطابق CRC-32 للملف ${name}`);
    const outPath = path.join(destDir, rel);
    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, data, { flag: 'wx' });
  }
  const leafExe = path.join(destDir, 'yt-dlp.exe');
  if (!fs.existsSync(leafExe)) {
    const items = fs.readdirSync(destDir);
    if (items.length === 1) {
      const sub = path.join(destDir, items[0]);
      if (fs.statSync(sub).isDirectory() && fs.existsSync(path.join(sub, 'yt-dlp.exe'))) {
        for (const child of fs.readdirSync(sub)) {
          fs.renameSync(path.join(sub, child), path.join(destDir, child));
        }
        fs.rmdirSync(sub);
      }
    }
  }
  if (!fs.existsSync(leafExe)) throw new Error('yt-dlp.exe مفقود بعد فكّ الأرشيف');
}

function legacyOnefilePath(c) {
  if (!c.asset.endsWith('.zip') || !c.local.includes('/')) return null;
  return path.join(ROOT, c.subdir, path.basename(c.local));
}

function walkDirFiles(dir, base = dir, acc = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const abs = path.join(dir, entry.name);
    if (entry.isDirectory()) walkDirFiles(abs, base, acc);
    else if (entry.isFile()) {
      acc.push({
        rel: path.relative(base, abs).split(path.sep).join('/'),
        abs,
        size: fs.statSync(abs).size,
      });
    }
  }
  return acc.sort((a, b) => a.rel.localeCompare(b.rel));
}

function readYtdlpManifest(expectArchiveSha) {
  const p = ytdlpManifestPath();
  if (!fs.existsSync(p)) return { ok: false, reason: `بيان البصمات مفقود: ${rel(p)}` };
  let parsed;
  try { parsed = JSON.parse(fs.readFileSync(p, 'utf8')); } catch (e) {
    return { ok: false, reason: `بيان البصمات غير مقروء (${rel(p)}): ${e.message}` };
  }
  if (!parsed || typeof parsed !== 'object' || !SHA_RE.test(parsed.archive_sha256 || '')) {
    return { ok: false, reason: `archive_sha256 غير صالح في ${rel(p)}` };
  }
  if (expectArchiveSha && parsed.archive_sha256 !== expectArchiveSha) {
    return { ok: false, reason: `archive_sha256 في ${rel(p)} (${parsed.archive_sha256}) لا تطابق repair.rs (${expectArchiveSha})` };
  }
  if (!Array.isArray(parsed.files) || parsed.files.length === 0) {
    return { ok: false, reason: `قائمة files فارغة في ${rel(p)}` };
  }
  const byPath = new Map();
  for (const f of parsed.files) {
    if (!f || typeof f.path !== 'string' || !isSafeRelPath(f.path) || !SHA_RE.test(f.sha256 || '')) {
      return { ok: false, reason: `مدخل غير صالح في ${rel(p)}: ${JSON.stringify(f)}` };
    }
    byPath.set(f.path, f.sha256);
  }
  if (!byPath.has('yt-dlp.exe') || ![...byPath.keys()].some((k) => k.startsWith('_internal/'))) {
    return { ok: false, reason: `البيان ${rel(p)} لا يحوي yt-dlp.exe وملفات _internal/` };
  }
  return { ok: true, manifest: { archive_sha256: parsed.archive_sha256, files: byPath } };
}

function writeYtdlpManifest(stagingDir, archiveSha) {
  const p = ytdlpManifestPath();
  const files = [];
  for (const item of walkDirFiles(stagingDir)) {
    if (item.rel === '.source.sha256') continue;
    files.push({ path: item.rel, size: item.size, sha256: null, _abs: item.abs });
  }
  return Promise.all(files.map(async (f) => ({
    path: f.path,
    size: f.size,
    sha256: await sha256File(f._abs),
  }))).then((resolved) => {
    const data = {
      archive: 'yt-dlp_win.zip',
      archive_sha256: archiveSha,
      files: resolved,
    };
    fs.mkdirSync(path.dirname(p), { recursive: true });
    const tmp = `${p}.tmp-${process.pid}`;
    fs.writeFileSync(tmp, JSON.stringify(data, null, 2) + '\n', 'utf8');
    fs.renameSync(tmp, p);
    return data;
  });
}

async function verifyYtdlpDir(installDir, archiveSha) {
  const loaded = readYtdlpManifest(archiveSha);
  if (!loaded.ok) return { ok: false, reason: loaded.reason };
  const { files } = loaded.manifest;
  const dirFiles = walkDirFiles(installDir);
  const actualByRel = new Map(dirFiles.map((f) => [f.rel, f]));
  const problems = [];
  let totalBytes = 0;
  for (const [relPath, expectSha] of files) {
    const found = actualByRel.get(relPath);
    if (!found) { problems.push(`مفقود: ${relPath}`); continue; }
    const got = await sha256File(found.abs);
    if (got !== expectSha) {
      problems.push(`مخالف: ${relPath} (${got} ≠ ${expectSha})`);
      continue;
    }
    totalBytes += found.size;
  }
  for (const f of dirFiles) {
    if (f.rel === '.source.sha256') {
      problems.push(`ملف طابع قديم يجب ألا يُشحَن: ${f.rel}`);
    } else if (!files.has(f.rel)) {
      problems.push(`ملف زائد غير مُدرَج في البيان: ${f.rel}`);
    }
  }
  if (problems.length > 0) {
    return { ok: false, reason: problems.slice(0, 4).join(' · ') + (problems.length > 4 ? ` (+${problems.length - 4})` : '') };
  }
  return { ok: true, totalBytes, fileCount: files.size, archiveSha };
}

async function handleComponent(c, opts, results) {
  const dest = targetPath(c.subdir, c.local);
  const relPath = rel(dest);
  const exists = fs.existsSync(dest);
  const isZip = c.asset.endsWith('.zip');
  // --verify-only never writes, so --force cannot override it: with both set we
  // still verify the file that is there instead of claiming it is missing.
  if (exists && (!opts.force || opts.verifyOnly)) {
    if (isZip) {
      const legacy = legacyOnefilePath(c);
      if (legacy && fs.existsSync(legacy)) {
        if (opts.verifyOnly) {
          results.bad.push(relPath);
          console.error(`✖ وُجد الملف القديم ${rel(legacy)} بجانب ${relPath} — احذفه حتى لا يشحن المثبّت النسختين معاً (+23 MB)`);
          return;
        }
        fs.unlinkSync(legacy);
        console.log(`  تم حذف الملف القديم الزائد ${rel(legacy)}`);
      }
      const installDir = path.dirname(dest);
      const check = await verifyYtdlpDir(installDir, c.sha256);
      if (check.ok) {
        console.log(`✔ ${relPath} — موجود ومطابق لبيان SHA-256 الفردي · ${check.fileCount} ملفاً · ${check.totalBytes} bytes`);
        results.ok.push({ label: relPath, size: check.totalBytes, sha256: c.sha256, action: 'موجود ومطابق' });
        return;
      }
      results.bad.push(relPath);
      console.error(
        `✖ ${relPath} — بصمة الملفات الفردية لا تطابق ${rel(ytdlpManifestPath())}\n`
        + `    السبب: ${check.reason}\n`
        + `    archive sha256: ${c.sha256}\n`
        + `    الملف الموجود لم يُلمس. للإصلاح: node scripts/fetch-resources.cjs --force --only=${c.key}`,
      );
      return;
    }
    const actual = await sha256File(dest);
    const size = fs.statSync(dest).size;
    if (actual === c.sha256) {
      console.log(`✔ ${relPath} — موجود ومطابق · ${size} bytes · sha256 ${actual}`);
      results.ok.push({ label: relPath, size, sha256: actual, action: 'موجود ومطابق' });
      return;
    }
    results.bad.push(relPath);
    console.error(
      `✖ ${relPath} — بصمة SHA-256 لا تطابق المثبَّت\n`
      + `    المتوقَّع: ${c.sha256}\n`
      + `    المقروء:  ${actual}\n`
      + `    الحجم:    ${size} bytes\n`
      + `    الملف الموجود لم يُلمس. للإصلاح: node scripts/fetch-resources.cjs --force --only=${c.key}`,
    );
    return;
  }
  if (opts.verifyOnly) {
    results.bad.push(relPath);
    console.error(`✖ ${relPath} — مفقود (المتوقَّع sha256 ${c.sha256})`);
    return;
  }
  const url = `${ASSET_BASE}/${c.asset}`;
  console.log(`↓ ${c.asset} → ${relPath}`);
  try {
    if (isZip) {
      const zipDest = targetPath(c.subdir, c.asset);
      const { sha256, size } = await downloadVerified(url, zipDest, c.sha256, `${c.asset} → ${relPath}`);
      const installDir = path.dirname(dest);
      const stagingDir = `${installDir}.staging-${process.pid}`;
      fs.rmSync(stagingDir, { recursive: true, force: true });
      extractZipSafely(zipDest, stagingDir);
      fs.rmSync(path.join(stagingDir, '.source.sha256'), { force: true });
      const existingManifest = readYtdlpManifest(c.sha256);
      if (existingManifest.ok) {
        const stagedCheck = await verifyYtdlpDir(stagingDir, c.sha256);
        if (!stagedCheck.ok) {
          fs.rmSync(stagingDir, { recursive: true, force: true });
          fs.rmSync(zipDest, { force: true });
          throw new Error(`الأرشيف المستخرج يخالف ${rel(ytdlpManifestPath())}: ${stagedCheck.reason}`);
        }
      } else {
        await writeYtdlpManifest(stagingDir, c.sha256);
      }
      fs.rmSync(installDir, { recursive: true, force: true });
      fs.renameSync(stagingDir, installDir);
      fs.unlinkSync(zipDest);
      const legacy = legacyOnefilePath(c);
      if (legacy && fs.existsSync(legacy)) {
        fs.unlinkSync(legacy);
        console.log(`  تم حذف الملف القديم الزائد ${rel(legacy)}`);
      }
      console.log(`✔ ${relPath} — نُزّل وفُكّ وتحقّق · ${size} bytes · sha256 ${sha256}`);
      results.ok.push({ label: relPath, size, sha256, action: 'نُزّل وتحقّق' });
    } else {
      const { sha256, size } = await downloadVerified(url, dest, c.sha256, `${c.asset} → ${relPath}`);
      console.log(`✔ ${relPath} — نُزّل وتحقّق · ${size} bytes · sha256 ${sha256}`);
      results.ok.push({ label: relPath, size, sha256, action: 'نُزّل وتحقّق' });
    }
  } catch (err) {
    results.bad.push(relPath);
    console.error(`✖ فشل جلب ${relPath}\n    من: ${url}\n    ${err.message}`);
  }
}

// ── Optional: CUDA runtime (16 DLLs, ~2.3GB) ────────────────────────────────
async function fetchCudaManifest(pins) {
  const url = `${ASSET_BASE}/cuda-runtime-manifest.json`;
  console.log(`↓ cuda-runtime-manifest.json (للأسماء والروابط فقط — البصمات من ${rel(cudaRsPath())})`);
  let parsed;
  try {
    parsed = JSON.parse(await httpGetText(url));
  } catch (err) {
    fail(`تعذّر جلب/قراءة منفست CUDA من ${url}\n    ${err.message}\n    (‏--cuda يحتاج المنفست للأسماء؛ والبصمات تبقى من الكود)`);
  }
  const files = Array.isArray(parsed?.files) ? parsed.files : null;
  if (!files) fail('منفست CUDA لا يحوي مصفوفة files');
  const listed = new Set();
  for (const f of files) {
    const name = f?.name;
    if (typeof name !== 'string' || !SAFE_NAME_RE.test(name)) fail(`اسم غير آمن في منفست CUDA: ${JSON.stringify(name)}`);
    const pinned = pins.pins.get(name);
    if (!pinned) fail(`منفست CUDA يذكر ${name} وهو ليس من الستة عشر المثبَّتة في ${rel(cudaRsPath())} — أُلغيت العملية`);
    if (String(f.sha256).toLowerCase() !== pinned) {
      fail(`منفست CUDA يخالف البصمة المثبَّتة في التنفيذي لـ${name}\n`
        + `    في الكود:    ${pinned}\n`
        + `    في المنفست:  ${f.sha256}\n`
        + `    المنفست ليس مرساة ثقة (و-٢) — أُلغيت العملية`);
    }
    listed.add(name);
  }
  for (const n of pins.names) {
    if (!listed.has(n)) fail(`منفست CUDA لا يذكر ${n} — الستة عشر غير مكتملة، أُلغيت العملية`);
  }
  console.log(`✔ المنفست مطابق للبصمات المثبَّتة في الكود (${listed.size} ملفاً)`);
  return [...listed].sort();
}

async function handleCuda(names, pins, opts, results) {
  if (names.length > 1) {
    console.log(`ℹ جلب CUDA: ${names.length} ملفاً (~2.3GB للمجموعة الكاملة) — ثقيل، قد يستغرق دقائق`);
  }
  for (const name of names) {
    const dest = targetPath('bin', name);
    const expect = pins.pins.get(name);
    const relPath = rel(dest);
    const exists = fs.existsSync(dest);
    if (exists && (!opts.force || opts.verifyOnly)) {
      const actual = await sha256File(dest);
      const size = fs.statSync(dest).size;
      if (actual === expect) {
        console.log(`✔ ${relPath} — موجود ومطابق · ${size} bytes · sha256 ${actual}`);
        results.ok.push({ label: relPath, size, sha256: actual, action: 'موجود ومطابق' });
      } else {
        results.bad.push(relPath);
        console.error(`✖ ${relPath} — بصمة SHA-256 لا تطابق المثبَّت\n    المتوقَّع: ${expect}\n    المقروء:  ${actual}\n    الحجم:    ${size} bytes`);
      }
      continue;
    }
    if (opts.verifyOnly) {
      results.bad.push(relPath);
      console.error(`✖ ${relPath} — مفقود (المتوقَّع sha256 ${expect})`);
      continue;
    }
    console.log(`↓ ${name} → ${relPath}`);
    try {
      const { sha256, size } = await downloadVerified(`${ASSET_BASE}/${name}`, dest, expect, `${name} → ${relPath}`);
      console.log(`✔ ${relPath} — نُزّل وتحقّق · ${size} bytes · sha256 ${sha256}`);
      results.ok.push({ label: relPath, size, sha256, action: 'نُزّل وتحقّق' });
    } catch (err) {
      results.bad.push(relPath);
      console.error(`✖ فشل جلب ${relPath}\n    ${err.message}`);
    }
  }
}

// ── main ────────────────────────────────────────────────────────────────────
/** Names accepted by --only: core key/local/asset, plus CUDA filenames under --cuda. */
function validateOnly(only, components, cudaNames) {
  if (!only) return;
  const core = components.flatMap((c) => [c.key, c.local, c.asset]).map((s) => s.toLowerCase());
  const known = new Set([...core, ...cudaNames.map((n) => n.toLowerCase())]);
  for (const want of only) {
    if (!known.has(want)) {
      fail(`--only=${want} لا يطابق أي أصل معروف\n`
        + `    الأصول الأربعة: ${components.map((c) => c.key).join(', ')}\n`
        + `    وأسماء CUDA تمرّ مع --cuda فقط (${cudaNames.length} اسماً)`);
    }
  }
}

function selectComponents(components, only) {
  if (!only) return components;
  return components.filter((c) => only.includes(c.key.toLowerCase())
    || only.includes(c.local.toLowerCase()) || only.includes(c.asset.toLowerCase()));
}

function selectCuda(names, only) {
  if (!only) return names;
  return names.filter((n) => only.includes(n.toLowerCase()));
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) { console.log(USAGE); return; }
  ROOT = opts.root;
  const repairRs = repairRsPath();
  const cudaRs = cudaRsPath();

  // Source of truth must exist before we claim to verify anything.
  for (const f of [repairRs, cudaRs]) {
    if (!fs.existsSync(f)) fail(`لم أجد ${f} — شغّل السكربت من داخل المستودع`);
  }
  const components = readComponents(repairRs);
  const cuda = readCudaPins(cudaRs);
  validatePins(components, cuda, repairRs, cudaRs);
  console.log(`ℹ البصمات: ${components.length} من ${rel(repairRs)} (COMPONENTS: key/asset/local/sha256/subdir)`
    + ` · ${cuda.pins.size} من ${rel(cudaRs)} (CUDA_FILES + CUDA_FILE_SHA256)`);

  const picked = selectComponents(components, opts.only);
  const cudaNames = opts.cuda ? selectCuda(cuda.names, opts.only) : [];
  validateOnly(opts.only, components, opts.cuda ? cuda.names : []);

  if (opts.list) {
    console.log(`\nسيُجلب من ${REPO}@${TAG} (${ASSET_BASE}/<name>):`);
    for (const c of picked) console.log(`  [core] ${c.asset}  →  ${c.subdir}/${c.local}`);
    for (const n of cudaNames) console.log(`  [cuda] ${n}  →  bin/${n}`);
    if (!opts.cuda) console.log('  (CUDA الستة عشر مستثناة — أضف --cuda لجلبها، ~2.3GB)');
    console.log(`\nالإجمالي: ${picked.length + cudaNames.length} أصلاً · الوضع: ${opts.verifyOnly ? 'تحقّق فقط' : 'جلب + تحقّق'}`);
    return;
  }

  const results = { ok: [], bad: [] };
  for (const c of picked) await handleComponent(c, opts, results);
  if (opts.cuda) await handleCuda(cudaNames, cuda, opts, results);
  else if (!opts.only) console.log('ℹ CUDA الستة عشر لم تُطلب (--cuda للجلب الاختياري، ~2.3GB)');

  const total = results.ok.reduce((n, r) => n + r.size, 0);
  console.log(`\n── الخلاصة: ${results.ok.length} سليماً (${total} bytes) · ${results.bad.length} فاشلاً`
    + ` · الوضع: ${opts.verifyOnly ? 'تحقّق فقط' : 'جلب + تحقّق'}`);
  if (results.bad.length > 0) {
    console.error(`✖ فشل: ${results.bad.join(' · ')}`);
    process.exitCode = 1;
  }
}

main().catch((err) => {
  console.error(`✖ ${err && err.message ? err.message : String(err)}`);
  process.exitCode = 1;
});
