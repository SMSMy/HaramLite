#!/usr/bin/env node
/* م٢/و٢ — المستخرج المشترك لأسماء الأيقونات المستعملة (يُقاس لا يُفترَض):
 *   ① `data-icon="name"` — الصيغة القائمة في كل مصادر الواجهة.
 *   ② **الأسماء النصّية اليتيمة**: عناصر `.material-symbols-outlined` نصُّها
 *      الاسم مباشرة (ligature) بلا خاصية data-icon — قِيس: `content_copy`
 *      في `index.html` لا يظهر إلا نصّاً. الحذف هنا كان سيُخرِب أيقونة.
 *
 * مجالات الفحص: `src/**\/*.{ts,html,css}` + `index.html` (نمط الحوالة:
 * «من src/ وindex.html»). الاسم: `[a-z0-9_]+` (أسماء Material Symbols).
 */
'use strict';

const fs = require('node:fs');
const path = require('node:path');

const SOURCE_ROOTS = ['src', 'index.html'];
const ICON_RE = /^[a-z0-9_]+$/;

function collectSourceFiles(repoRoot) {
  const files = [];
  const push = (rel) => {
    const p = path.join(repoRoot, rel);
    if (fs.existsSync(p)) files.push(p);
  };
  for (const root of SOURCE_ROOTS) {
    const abs = path.join(repoRoot, root);
    if (fs.existsSync(abs) && fs.statSync(abs).isDirectory()) {
      const walk = (dir) => {
        for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
          const p = path.join(dir, e.name);
          if (e.isDirectory()) walk(p);
          else if (/\.(ts|html|css)$/.test(e.name)) files.push(p);
        }
      };
      walk(abs);
    } else {
      push(root);
    }
  }
  return files;
}

/** يعيد أسماء الأيقونات المستعملة مرتبةً (مستخرج واحد لبناءٍ وحارس — لا انجراف). */
function extractUsedIcons(repoRoot) {
  const names = new Set();
  for (const f of collectSourceFiles(repoRoot)) {
    const text = fs.readFileSync(f, 'utf8');
    for (const m of text.matchAll(/data-icon="([a-z0-9_]+)"/g)) {
      if (ICON_RE.test(m[1])) names.add(m[1]);
    }
    // الاسم النصّي اليتيم: نهاية الوسم ثم كلمة واحدة ثم `<` أو نهاية قالب TS.
    for (const m of text.matchAll(/material-symbols-outlined[^>`]*?>([a-z0-9_]+)[<`]/g)) {
      if (ICON_RE.test(m[1])) names.add(m[1]);
    }
  }
  return [...names].sort();
}

module.exports = { extractUsedIcons, SOURCE_ROOTS, ICON_RE };
