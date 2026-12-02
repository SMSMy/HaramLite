#!/usr/bin/env node
/**
 * Generate Tauri updater `latest.json` for locally signed releases.
 *
 * Usage:
 *   node scripts/generate-latest-json.mjs --version <x.y.z> --sig-file <path-to-.sig> \
 *     [--installer-url <url>] [--notes <text>] [--out <path>]
 */
import fs from 'node:fs';
import path from 'node:path';

const argv = process.argv.slice(2);
const arg = (flag) => {
  const idx = argv.indexOf(flag);
  return idx >= 0 ? argv[idx + 1] : null;
};

const version = arg('--version');
const sigFile = arg('--sig-file');
if (!version || !sigFile) {
  console.error('Usage: node scripts/generate-latest-json.mjs --version <x.y.z> --sig-file <path> [--installer-url <url>] [--notes <text>] [--out <path>]');
  process.exit(2);
}

const cleanVer = version.replace(/^v/i, '');
const sig = fs.readFileSync(path.resolve(sigFile), 'utf8').trim();
if (!sig) {
  console.error(`Signature file is empty: ${sigFile}`);
  process.exit(1);
}

const installerUrl =
  arg('--installer-url') ||
  `https://github.com/SMSMy/HaramLite/releases/download/v${cleanVer}/HaramLite_${cleanVer}_x64-setup.exe`;

const payload = {
  version: cleanVer,
  notes: arg('--notes') || `HaramLite v${cleanVer}`,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': {
      signature: sig,
      url: installerUrl,
    },
  },
};

const outPath = path.resolve(arg('--out') || 'dist/release-metadata/latest.json');
fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, JSON.stringify(payload, null, 2) + '\n', 'utf8');
console.log(`✓ wrote ${outPath} (version=${cleanVer})`);
