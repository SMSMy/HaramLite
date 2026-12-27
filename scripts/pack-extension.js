#!/usr/bin/env node
/**
 * Package the browser extension for a store upload.
 *
 * Why this exists (field error, 2026-09-11): the Chrome Web Store rejected the
 * zip with "The `key` field is not allowed in the manifest file". The store
 * assigns an item's id itself, so the `key` we keep in the repo manifest (it
 * pins the id of an UNPACKED build, which is what local development and the
 * desktop bridge use) must not be shipped in the upload.
 *
 * So: the repo keeps the key, the upload drops it. Same for the Firefox-only
 * `browser_specific_settings`, which Chrome does not need.
 *
 * Usage:
 *   node scripts/pack-extension.js [--target chrome|firefox] [--out <path>] [--unpacked <dir>]
 *
 * No dependencies: the zip is written by hand (deflate + CRC32 from node's zlib),
 * so packaging works on any machine with node and produces a deterministic file.
 */

import fs from 'fs';
import path from 'path';
import zlib from 'zlib';
import { fileURLToPath } from 'url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const EXT_DIR = path.join(ROOT, 'browser-extension');
/** Runtime files only — README.md and anything else stays out of the upload. */
const FILES = [
  'manifest.json',
  'background.js',
  'content.js',
  'popup.html',
  'popup.js',
  'popup.css',
  'thmanyah-sans-regular.woff2', 'thmanyah-sans-medium.woff2', 'thmanyah-sans-bold.woff2', 'icon16.png',
  'icon48.png',
  'icon128.png',
];
const CONTENT_SRC_PARTS = [
  'bridge-client.js',
  'yt-ui.js',
  'sync-engine.js',
  'units-pump.js',
  'clip-deck.js',
  'watch-controller.js',
];

function assembleContentScript(extDir = EXT_DIR) {
  const srcDir = path.join(extDir, 'src');
  return Buffer.concat(CONTENT_SRC_PARTS.map((part) => fs.readFileSync(path.join(srcDir, part))));
}

function parseArgs(argv) {
  const out = { target: 'chrome', out: null, unpacked: null, assemble: false, checkAssemble: false };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--target') out.target = String(argv[++i] || 'chrome').toLowerCase();
    else if (argv[i] === '--out') out.out = argv[++i];
    else if (argv[i] === '--unpacked') out.unpacked = argv[++i];
    else if (argv[i] === '--assemble') out.assemble = true;
    else if (argv[i] === '--check-assemble') out.checkAssemble = true;
  }
  if (!['chrome', 'firefox'].includes(out.target)) {
    console.error(`unknown --target ${out.target} (expected chrome|firefox)`);
    process.exit(2);
  }
  return out;
}

/** CRC32 (zip's checksum — node exposes deflate but not this). */
const CRC_TABLE = (() => {
  const t = new Int32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();

function crc32(buf) {
  let c = -1;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ -1) >>> 0;
}

/** Minimal, deterministic zip writer (DOS date fixed to 1980-01-01). */
function zip(entries) {
  const parts = [];
  const central = [];
  let offset = 0;
  for (const { name, data } of entries) {
    const nameBuf = Buffer.from(name, 'utf8');
    const crc = crc32(data);
    const deflated = zlib.deflateRawSync(data, { level: 9 });
    const useDeflate = deflated.length < data.length;
    const payload = useDeflate ? deflated : data;
    const method = useDeflate ? 8 : 0;

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(method, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0x21, 12); // 1980-01-01
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(payload.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    parts.push(local, nameBuf, payload);

    const cd = Buffer.alloc(46);
    cd.writeUInt32LE(0x02014b50, 0);
    cd.writeUInt16LE(20, 4);
    cd.writeUInt16LE(20, 6);
    cd.writeUInt16LE(0, 8);
    cd.writeUInt16LE(method, 10);
    cd.writeUInt16LE(0, 12);
    cd.writeUInt16LE(0x21, 14);
    cd.writeUInt32LE(crc, 16);
    cd.writeUInt32LE(payload.length, 20);
    cd.writeUInt32LE(data.length, 24);
    cd.writeUInt16LE(nameBuf.length, 28);
    cd.writeUInt32LE(0, 38);
    cd.writeUInt32LE(offset, 42);
    central.push(cd, nameBuf);

    offset += local.length + nameBuf.length + payload.length;
  }
  const centralBuf = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...parts, centralBuf, eocd]);
}

/**
 * Transform the repo manifest into a target-compliant store/runtime manifest.
 * Pure helper (unit-tested in `packExtension.test.ts` with a real mutant).
 */
function manifestForTarget(raw, target) {
  const manifest = JSON.parse(JSON.stringify(raw));
  // Store-compliant manifest: no `key` (the store owns the id) and no
  // Firefox-only block on a Chrome upload.
  delete manifest.key;
  if (target === 'chrome') delete manifest.browser_specific_settings;

  // Firefox MV3 (gecko) rejects `background.service_worker` and requires
  // `background.scripts` event pages (`E_EXTENSION_LOAD_REFUSED` observed
  // live on Firefox 158.0), while its MV3 `web_accessible_resources` requires
  // objects `{ resources, matches }` (flattening to `"icon128.png"` caused
  // `Error processing web_accessible_resources.0: Expected object` live on 158.0).
  if (target === 'firefox') {
    if (manifest.background && manifest.background.service_worker) {
      manifest.background = { scripts: [manifest.background.service_worker] };
    }
  }
  return manifest;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const contentTarget = path.join(EXT_DIR, 'content.js');
  if (args.assemble) {
    const assembled = assembleContentScript(EXT_DIR);
    fs.writeFileSync(contentTarget, assembled);
    console.log(`assembled content.js (${assembled.length} bytes from ${CONTENT_SRC_PARTS.length} parts) → ${contentTarget}`);
    return;
  }
  if (args.checkAssemble) {
    const assembled = assembleContentScript(EXT_DIR);
    const current = fs.readFileSync(contentTarget);
    if (!assembled.equals(current)) {
      console.error(`pack: browser-extension/content.js drifted from src/ parts (${current.length} vs assembled ${assembled.length} bytes) — run pnpm ext:assemble`);
      process.exit(1);
    }
    console.log(`✓ browser-extension/content.js matches ${CONTENT_SRC_PARTS.length} modular src parts byte-for-byte (${assembled.length} bytes)`);
    return;
  }
  const manifestPath = path.join(EXT_DIR, 'manifest.json');
  const rawManifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  const srcDir = path.join(EXT_DIR, 'src');
  if (fs.existsSync(srcDir)) {
    const assembled = assembleContentScript(EXT_DIR);
    const current = fs.readFileSync(contentTarget);
    if (!assembled.equals(current)) {
      console.error('pack: browser-extension/content.js is out of sync with src/ — run pnpm ext:assemble');
      process.exit(1);
    }
  }

  // The popup shows its own version string (#49: it once showed v1.1.0 while
  // the manifest said 1.1.1). Refuse to pack a build that displays a
  // different number than the one the store will publish.
  const popupHtml = fs.readFileSync(path.join(EXT_DIR, 'popup.html'), 'utf8');
  const vm = popupHtml.match(/class="version-tag">v?([^<\s]+)</);
  if (!vm) {
    console.error('pack: no .version-tag found in popup.html');
    process.exit(1);
  }
  if (vm[1] !== rawManifest.version) {
    console.error(`pack: version mismatch — manifest ${rawManifest.version} vs popup ${vm[1]}`);
    process.exit(1);
  }

  const manifest = manifestForTarget(rawManifest, args.target);
  if (args.target === 'firefox') {
    const gecko = manifest.browser_specific_settings?.gecko;
    if (!gecko || typeof gecko.strict_min_version !== 'string' || !gecko.strict_min_version) {
      console.error('pack: Firefox requires browser_specific_settings.gecko.strict_min_version');
      process.exit(1);
    }
    const req = gecko.data_collection_permissions?.required;
    const valid = Array.isArray(req) && req.length > 0 && req.every((v) => typeof v === 'string' && v.length > 0)
      && (!req.includes('none') || req.length === 1);
    if (!valid) {
      console.error('pack: Firefox requires valid browser_specific_settings.gecko.data_collection_permissions.required');
      process.exit(1);
    }
  }

  const entries = [
    { name: 'manifest.json', data: Buffer.from(JSON.stringify(manifest, null, 2) + '\n', 'utf8') },
  ];
  for (const f of FILES) {
    if (f === 'manifest.json') continue;
    entries.push({ name: f, data: fs.readFileSync(path.join(EXT_DIR, f)) });
  }

  /* **`_locales/**` تُشحن كاملة** (تصحيح 2026-09-22): القائمة أعلاه **مسطَّحة** فلا تستطيع
   *  التعبير عن شجرة لغات، وكان المانيفست يستعمل `__MSG_appName__` ⇒ لولا هذا المشي المتكرّر
   *  لَشُحنت حزمة متجر **اسمها `__MSG_appName__`** (وهو عطل صامت لا يراه أحد حتى يقرأه المشتري). */
  const localesDir = path.join(EXT_DIR, '_locales');
  const localeFiles = [];
  if (fs.existsSync(localesDir)) {
    const walk = (dir, prefix) => {
      for (const e of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
        const abs = path.join(dir, e.name);
        const rel = prefix ? `${prefix}/${e.name}` : e.name;
        if (e.isDirectory()) walk(abs, rel);
        else localeFiles.push({ name: `_locales/${rel}`, abs });
      }
    };
    walk(localesDir, '');
  }
  for (const f of localeFiles) entries.push({ name: f.name, data: fs.readFileSync(f.abs) });

  /* F-P2-34: verify all `_locales/<lang>/messages.json` (including `ar`) exist and
   * all manifest assets exist in the packed entries. */
  for (const loc of ['en', 'ar']) {
    const p = path.join(localesDir, loc, 'messages.json');
    if (!fs.existsSync(p)) {
      console.error(`pack: missing required locale _locales/${loc}/messages.json`);
      process.exit(1);
    }
  }
  const entryNames = new Set(entries.map((e) => e.name));
  const requiredAssets = new Set();
  if (manifest.background?.service_worker) requiredAssets.add(manifest.background.service_worker);
  for (const s of manifest.background?.scripts || []) requiredAssets.add(s);
  for (const cs of manifest.content_scripts || []) for (const js of cs.js || []) requiredAssets.add(js);
  if (manifest.action?.default_popup) requiredAssets.add(manifest.action.default_popup);
  for (const ic of Object.values(manifest.icons || {})) requiredAssets.add(ic);
  const missingAssets = [...requiredAssets].filter((a) => !entryNames.has(a));
  if (missingAssets.length) {
    console.error('pack: missing manifest assets: ' + missingAssets.join(', '));
    process.exit(1);
  }

  /* وكل `__MSG_key__` في المانيفست يجب أن يكون **معرَّفاً** في لغة الافتراض — وإلا فالمتصفّح
   *  يعرض الرمز كما هو. والفشل هنا **بصوت عالٍ** لا تحذيراً. */
  const defaultLocale = manifest.default_locale;
  const msgs = {};
  if (defaultLocale) {
    const p = path.join(localesDir, defaultLocale, 'messages.json');
    if (!fs.existsSync(p)) {
      console.error(`pack: default_locale=${defaultLocale} بلا _locales/${defaultLocale}/messages.json`);
      process.exit(1);
    }
    const raw = JSON.parse(fs.readFileSync(p, 'utf8'));
    for (const [k, v] of Object.entries(raw)) msgs[k] = v && v.message;
  }
  const msgRefs = [...JSON.stringify(manifest).matchAll(/__MSG_([A-Za-z0-9_@]+)__/g)].map((m) => m[1]);
  const undefinedRefs = [...new Set(msgRefs)].filter((k) => !msgs[k]);
  if (undefinedRefs.length) {
    console.error('pack: __MSG_ في المانيفست بلا تعريف في لغة الافتراض: ' + undefinedRefs.join(', '));
    process.exit(1);
  }
  /** ما يراه المراجع فعلاً: الرمز مُستبدَلاً برسالة لغة الافتراض. */
  const resolvedName = String(manifest.name).replace(/__MSG_([A-Za-z0-9_@]+)__/g, (_, k) => msgs[k] ?? `__MSG_${k}__`);

  if (args.unpacked) {
    const dir = path.resolve(ROOT, args.unpacked);
    const rel = path.relative(ROOT, dir);
    // F-P2-34: harden --unpacked against deleting ROOT, EXT_DIR, or paths outside ROOT.
    const relExt = path.relative(ROOT, EXT_DIR);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      console.error(`pack: refusing unsafe --unpacked path outside repo: ${dir}`);
      process.exit(2);
    }
    if (dir === ROOT || dir === EXT_DIR || rel === '' || rel === relExt || relExt.startsWith(rel + path.sep)) {
      console.error(`pack: refusing to wipe protected path: ${dir}`);
      process.exit(2);
    }
    fs.rmSync(dir, { recursive: true, force: true });
    for (const { name, data } of entries) {
      const dst = path.join(dir, name);
      fs.mkdirSync(path.dirname(dst), { recursive: true });
      fs.writeFileSync(dst, data);
    }
    console.log(`unpacked ${entries.length} files (${args.target}) → ${dir}`);
    return;
  }

  const out =
    args.out ||
    path.join(ROOT, 'src-tauri', 'target', 'store', `HaramLite-Bridge-${manifest.version}-${args.target}.zip`);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, zip(entries));

  // Report what a reviewer will actually see.
  const drop = ['key', 'browser_specific_settings'].filter((k) => args.target === 'chrome' || k === 'key');
  console.log(`packed ${entries.length} files → ${out}`);
  console.log(`  version:      ${manifest.version}`);
  console.log(`  name:         ${resolvedName}${msgRefs.length ? ` (من _locales/${defaultLocale})` : ''}`);
  if (localeFiles.length) console.log(`  locales:      ${localeFiles.map((f) => f.name).join(', ')}`);
  console.log(`  permissions:  ${(manifest.permissions || []).join(', ')}`);
  console.log(`  host scope:   ${(manifest.content_scripts || []).flatMap((c) => c.matches || []).join(', ')}`);
  console.log(`  stripped:     ${drop.join(', ') || '(nothing)'}`);
  console.log(`  size:         ${(fs.statSync(out).size / 1024).toFixed(1)} KB`);
}

main();
