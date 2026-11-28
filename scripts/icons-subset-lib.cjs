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
    // ③ الأسماء الديناميكية المُسنَدة عبر `textContent` (بلاغ المالك
    // 2026-11-24 — «expand_more» خام): إسنادٌ حرفي مباشر
    // (`el.textContent = 'name'`) أو شرطٌ ثلاثي يختار بين اسمين
    // (`cond ? 'x' : 'y'`). **النمط مثبَّت على موضع الإسناد نفسه** — أول
    // مسودة كانت تمسك كل اقتباس في سطر textContent فأمسكت 61 اسماً وهمياً
    // (مفاتيح i18n وأرقاماً — قياس فعلي) فسقط التحقّق؛ المسندُ فقط هو ما
    // يختار اسم أيقونة. وكل اسم مُمسوك يُتحقق لاحقاً أنّه يحلّ إلى حرف
    // في الخط (فحص الحارس) فالوهمي يسقط صريحاً لا صامتاً.
    for (const line of text.split('\n')) {
      if (!line.includes('textContent')) continue;
      const ternary = line.match(/textContent\s*=\s*[^;]*?'([a-z0-9_]+)'\s*:\s*'([a-z0-9_]+)'/);
      if (ternary) {
        if (ICON_RE.test(ternary[1])) names.add(ternary[1]);
        if (ICON_RE.test(ternary[2])) names.add(ternary[2]);
        continue;
      }
      const direct = line.match(/textContent\s*=\s*'([a-z0-9_]+)'/);
      if (direct && ICON_RE.test(direct[1])) names.add(direct[1]);
    }
  }
  return [...names].sort();
}

module.exports = { extractUsedIcons, SOURCE_ROOTS, ICON_RE };
