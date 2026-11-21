#!/usr/bin/env node
/* م٢/و٢ — بناء subset خطّ Material Symbols من الأيقونات **المستعملة فعلاً**:
 *
 *   node scripts/build-icons-subset.cjs
 *
 * ① يستخرج الأيقونات من `src/` + `index.html` (المستخرج المشترك — data-icon
 *    والأسماء النصّية اليتيمة معاً — قِيس: 38 اسماً من بين ~3700 في الخطّ).
 * ② يقيس توفر fontTools ثم ينادي `scripts/icons-subset-font.py` (تقليم GSUB
 *    ثم subset — بلا التقليم كان الإغلاق يجلب كل الأيقونات: 975KB قيساً).
 * ③ يكتب `src/assets/fonts/material-symbols-outlined.subset.woff2` وبيان
 *    `qa/icons-subset.json` (الأسماء + الحجم + البصمة) — والحارس يقارن
 *    استخراجه الطازج بالبيان فيفرق «النصّ الشائخ» عن الواقع.
 * ④ **الخطّ الأصلي يبقى في المستودع** (مصدر التجديد)، والـCSS يشير إلى
 *    الsubset فقط — فلا يُحمَّل الأصلي في البناء.
 */
'use strict';

const fs = require('node:fs');
const crypto = require('node:crypto');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const { extractUsedIcons } = require('./icons-subset-lib.cjs');

const REPO = path.resolve(__dirname, '..');
const SRC_FONT = path.join(REPO, 'src', 'assets', 'fonts', 'material-symbols-outlined.woff2');
const OUT_FONT = path.join(REPO, 'src', 'assets', 'fonts', 'material-symbols-outlined.subset.woff2');
const MANIFEST = path.join(REPO, 'qa', 'icons-subset.json');
const FONT_TOOL = path.join(__dirname, 'icons-subset-font.py');

function fail(msg) {
  console.error(`✗ ${msg}`);
  process.exit(1);
}

const icons = extractUsedIcons(REPO);
if (icons.length === 0) fail('صفر أيقونة مستعملة — المستخرج ينظر إلى الشجرة الخطأ؟');

// قياس توفر fontTools قبل العمل (رسالة الإصلاح مسمّاة لا صمتاً).
const probe = spawnSync('python', ['-m', 'fontTools.subset', '--help'], { encoding: 'utf8' });
if (probe.status !== 0) {
  fail(`fontTools غير متاح (python -m fontTools.subset فشل): ثبّته بـ pip install fonttools brotli — ${probe.stderr || ''}`);
}

const run = spawnSync('python', [FONT_TOOL, SRC_FONT, OUT_FONT, ...icons], { encoding: 'utf8' });
if (run.status !== 0) {
  fail(`أداة الخطّ فشلت: ${run.stdout || ''}${run.stderr || ''}`);
}
console.log(run.stdout.trim());

if (!fs.existsSync(OUT_FONT)) fail('الـsubset لم يُكتب رغم نجاح الأداة');
const bytes = fs.statSync(OUT_FONT).size;
const sha = crypto.createHash('sha256').update(fs.readFileSync(OUT_FONT)).digest('hex');
const manifest = { icons, output_bytes: bytes, output_sha256: sha };
fs.mkdirSync(path.dirname(MANIFEST), { recursive: true });
fs.writeFileSync(MANIFEST, `${JSON.stringify(manifest, null, 2)}\n`);

console.log(`✓ الsubset: ${bytes} بايت لِـ${icons.length} أيقونة (البيان: qa/icons-subset.json)`);
if (bytes >= 300 * 1024) fail(`الحجم ${bytes} ≥ 300KB — راجع التقليم`);
