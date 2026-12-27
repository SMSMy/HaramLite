/* حارس مزامنة الإضافة — node scripts/check-extension-sync.cjs
 *
 * البنية المحروسة (بعد دمج إصدار المراجعة في content.js):
 *   • كتابة موضع الصوت **موضعان فقط**: setAudioTime (بوابة واحدة) و reanchorAudio
 *     (القفزة اليدوية، بكتم لحظي عبر seeked). أي كتابة ثالثة = فشل الحارس.
 *   • setAudioTime **ترفض أي سحب للخلف على صوت يعمل** ما لم تكن قفزة مستخدم.
 *   • kickAudio مبوَّبة: لا تُرسي صوتاً يعمل، وتتجاهل play داخل نافذة selfSeek.
 *   • النبضة الدورية **تلحق للأمام فقط** (قفزة للأمام لا تُسمع، وسحب للخلف كلمة مكررة).
 *   • طبقة قياس: gapStats + سطر load + عيّنة 40ms (tracePulse) عند التفعيل فقط.
 *
 * يقرأ **نصّ الملف المشحون** ويستخرج دواله النقية ويختبرها، ولكل ثابت مُفسَد يجب أن يُسقطه.
 */
const fs = require('fs');
const path = require('path');

const FILE = path.resolve(__dirname, '..', 'browser-extension', 'content.js');
const src = fs.readFileSync(FILE, 'utf8');

let checks = 0;
const failures = [];
function ok(label, cond, detail) {
  checks++;
  if (!cond) failures.push(detail ? `${label} — ${detail}` : label);
  console.log(`  ${cond ? '✓' : '✗'} ${label}`);
}

/** كتلة بموازنة الأقواس من نصّ الملف المشحون. */
function extractBlock(text, opener) {
  const i = text.indexOf(opener);
  if (i < 0) return null;
  const start = text.indexOf('{', i);
  if (start < 0) return null;
  let depth = 0;
  for (let j = start; j < text.length; j++) {
    if (text[j] === '{') depth++;
    else if (text[j] === '}') { depth--; if (depth === 0) return { body: text.slice(start + 1, j), full: text.slice(i, j + 1) }; }
  }
  return null;
}
const has = (block, needle) => !!block && block.body.includes(needle);
/** يُفرّغ التعليقات **بمسافات** (والأسطر كما هي) ويُبقي النصوص الحرفية — فتُقاس «حياة»
 *  العبارة لا مجرّد وجود نصّها، وتبقى الإزاحات وأرقام الأسطر صالحة للاستخراج والرسائل.
 *  (كانت معرَّفة في §٣٤؛ رُفعت إلى الرأس لأن §٤ صار يعتمدها كذلك.) */
function stripComments(text) {
  let out = '';
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    const d = text[i + 1];
    if (c === '/' && d === '/') { while (i < text.length && text[i] !== '\n') { out += ' '; i++; } continue; }
    if (c === '/' && d === '*') {
      out += '  ';
      i += 2;
      while (i < text.length && !(text[i] === '*' && text[i + 1] === '/')) { out += text[i] === '\n' ? '\n' : ' '; i++; }
      if (i < text.length) { out += '  '; i += 2; }
      continue;
    }
    if (c === "'" || c === '"' || c === '`') {
      const q = c;
      out += c;
      i++;
      while (i < text.length && text[i] !== q) {
        if (text[i] === '\\') { out += text[i]; i++; if (i < text.length) { out += text[i]; i++; } continue; }
        out += text[i]; i++;
      }
      if (i < text.length) { out += text[i]; i++; }
      continue;
    }
    out += c;
    i++;
  }
  return out;
}

console.log('=== ١) الدوال النقية تُستخرج من الملف المشحون ===');
const names = ['mapFullToCut', 'isGap', 'skipVideoGaps', 'nextGapStart', 'gapStats', 'keptStretchAround'];
const got = {};
for (const n of names) { got[n] = extractBlock(src, `function ${n}(`); ok(`وُجدت ${n}`, !!got[n]); }
if (failures.length) { console.error('✗ تعذّر الاستخراج'); process.exit(1); }
const sb = new Function(`${names.map((n) => got[n].full).join('\n')} return { ${names.join(', ')} };`)();
const { mapFullToCut, isGap, skipVideoGaps, nextGapStart, gapStats, keptStretchAround } = sb;

console.log('\n=== ٢) الثابت الذي يبرّر «لا سحب للخلف»: الخريطة مسطّحة داخل الفجوة ===');
const leading = [[12, 30]];
const mid = [[0, 10], [20, 30]];
ok('mapFullToCut(0) == mapFullToCut(12)', mapFullToCut(0, leading) === mapFullToCut(12, leading));
ok('mapFullToCut(0.2) == 0', mapFullToCut(0.2, leading) === 0);
ok('يتقدّم داخل مقطع محفوظ', mapFullToCut(20, leading) === 8);
ok('isGap(0) صحيح و isGap(13) كاذب', isGap(0, leading) === true && isGap(13, leading) === false);

console.log('\n=== ٣) القفز وحدوده وإحصاء الفجوات ===');
ok('فجوة أمامية: skipVideoGaps(0.2) ⟶ 12', skipVideoGaps(0.2, leading) === 12);
ok('فجوة وسطى: skipVideoGaps(15) ⟶ 20', skipVideoGaps(15, mid) === 20);
ok('داخل محفوظ: لا قفز', skipVideoGaps(5, mid) === 5);
ok('nextGapStart(0) ⟶ 12', nextGapStart(0, leading) === 12);
ok('nextGapStart(5, mid) ⟶ 10', nextGapStart(5, mid) === 10);
ok('مقاطع متلاصقة: null', nextGapStart(5, [[0, 10], [10, 20]]) === null);
ok('بعد الأخير: null', nextGapStart(35, mid) === null);
ok('بلا خريطة: null', nextGapStart(5, []) === null && nextGapStart(5, null) === null);
const g0 = gapStats(null, 0.5);
ok('gapStats بلا خريطة: أصفار', g0.keptSum === 0 && g0.gaps === 0 && g0.smallestGap === 0);
const g1 = gapStats([[0, 10], [10, 20]], 0.5);
ok('مقاطع متلاصقة: لا فجوات', g1.gaps === 0 && Math.abs(g1.keptSum - 20) < 1e-9);
const g2 = gapStats([[0, 10], [10.3, 20], [20.2, 30]], 0.5);
ok('فجوتان (300ms و200ms) تُحسبان', g2.gaps === 2 && Math.abs(g2.smallestGap - 0.2) < 1e-9);
ok('أكبر فجوة تُرصَد', Math.abs(g2.largestGap - 0.3) < 1e-9);
// الخطوة ١ (مدرّج القياس): حقولها الجديدة كانت **غير محروسة إطلاقاً** — أثبتَ المشرف
// الثقب بمُفسَد فعلي: حذف حمولة `hist`/`keptBefore` كاملة من سطر load أبقى الحارس
// أخضر (131/0). هذه فحوص **سلوكية** على الحقول نفسها لا على وجود نصّها.
const g3 = gapStats([[0, 10], [10.5, 20], [22, 30], [33, 40], [48, 60], [69, 80]], 0.5);
ok('hist: خمسة نطاقات نصف مفتوحة [0.5,1) [1,2) [2,4) [4,8) ≥8',
  JSON.stringify(g3.hist) === JSON.stringify([1, 0, 2, 0, 2]));
ok('before: أدنى ووسيط المقطع المحفوظ السابق (7 و 9.5)',
  Math.abs(g3.before.min - 7) < 1e-9 && Math.abs(g3.before.median - 9.5) < 1e-9);
const g4 = gapStats([[12, 30], [33, 40]], 0.5);
ok('فجوة أمامية: تُحصى في hist ولا تُدخل صفراً مُصطنعاً في before',
  g4.hist[4] === 1 && g4.hist[2] === 1 && Math.abs(g4.before.min - 18) < 1e-9 && Math.abs(g4.before.median - 18) < 1e-9);
const g5 = gapStats([[0, 10], [10.5, 20], [22, 30]], 0.5);
ok('وسيط العدّ الزوجي = متوسط العنصرين الأوسطين (9.75)',
  Math.abs(g5.before.median - 9.75) < 1e-9);

console.log('\n=== ٤) بوابة واحدة: كتابتان فقط لموضع الصوت ===');
// الثقب المُقاس: العدّ النصّي الخام `audio\.currentTime\s*=` رأى كتابتين فقط، فمرّت
// **كتابة ثالثة حيّة** بصيغ لا يراها: `audio['currentTime'] = 0` (وصول محسوب) ·
// `const _a = audio; _a.currentTime = 0` (اسم بديل) · `audio.currentTime -= 0.5`
// (إسناد مركّب) · وكتابة **مُعلَّقة** عُدَّت حيّة. العلاج تعميم «فحص بنية الإسناد»
// (مبدأ `lsScan`: يُبنى من بنية اللغة لا من صيغة واحدة) وهجرته إلى `stripComments`:
//   (١) الماسح يقرأ **كل** إسناد إلى خاصية حسّاسة للعنصرين (`currentTime` · `playbackRate` ·
//       `muted` · `volume`) — بالوصول المحسوب وبكل معاملات الإسناد المركّب (`+= -= *=`) —
//       على النصّ الحيّ المجرَّد من التعليقات. فكتابة ثالثة أو مُعلَّقة أو مركّبة لا تنجو.
//   (٢) قائمة بيضاء **بالسياق والنصّ**: التسعة عشر موضعاً المشحونة حصراً (كتابتا الصوت ·
//       كتابة الصورة · ومعدّلات/كتم/صوت العنصرين)، كلٌّ منسوب إلى جسم دالته بالنصّ
//       المثبَّت — فأي إسناد جديد على عنصر وسائط (ولو `video.playbackRate = 2`)
//       يُسقط الفحص حتى يُضاف وعياً.
//   (٣) وحظر أسماء بديلة للعنصرين: إسناد `const x = audio` أو `= video` — فأي كتابة
//       تمرّ من الاسم البديل تسقط.
const CT_ALLOWED = [
  { obj: 'audio', prop: 'currentTime', op: '=', rhs: 'want', ctx: 'const setAudioTime = (site, want, allowBack) =>' },
  { obj: 'audio', prop: 'currentTime', op: '=', rhs: 'want', ctx: 'const reanchorAudio = (fullT) =>' },
  { obj: 'audio', prop: 'muted', op: '=', rhs: 'true', ctx: 'const reanchorAudio = (fullT) =>' },
  { obj: 'audio', prop: 'muted', op: '=', rhs: 'false', ctx: 'const reanchorAudio = (fullT) =>' },
  { obj: 'video', prop: 'currentTime', op: '=', rhs: 'target', ctx: 'const gapTick = (boundary, landing) =>' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: 'rate', ctx: 'const paceEnter = (boundary, landing, rate) =>' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: 'w.prevRate || 1', ctx: 'const paceExit = (why) =>' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: '1', ctx: "on(video, 'ratechange', () =>" },
  { obj: 'audio', prop: 'playbackRate', op: '=', rhs: '1', ctx: "on(video, 'ratechange', () =>" },
  { obj: 'audio', prop: 'playbackRate', op: '=', rhs: '1', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  // ج-٣-تحوّل (0.3.0): حالة «بلا فلترة» تفكّ الكتم، والتبديل يعيده — كتابتا
  // الآلة (enterUnfiltered ومحور التبديل في machineTick) داخل جسم startWatch.
  { obj: 'video', prop: 'muted', op: '=', rhs: 'false', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  // طلب المالك 2026-11-24: العودة للصوت المعالج (returnToFiltered) تعيد
  // الكتم — موضع سابع للكتم داخل جسم startWatch.
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  // إ2 (عطل ٥-ب): مغادرة «اسمع الأصلي» (أصل الزرّ) عند بلوغ فجوة غير مغطاة يعيد الكتم داخل machineTick.
  { obj: 'video', prop: 'muted', op: '=', rhs: 'true', ctx: 'async function startWatch()' },
  { obj: 'audio', prop: 'volume', op: '=', rhs: 'video.volume', ctx: 'async function startWatch()' },
  { obj: 'audio', prop: 'volume', op: '=', rhs: 'video.volume', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'muted', op: '=', rhs: 'w.prevMuted', ctx: 'function stopWatch(' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: 'w.prevRate', ctx: 'function stopWatch(' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: '1', ctx: 'async function startWatch()' },
  { obj: 'video', prop: 'playbackRate', op: '=', rhs: '1', ctx: 'async function startWatch()' },
  // خيار أ (ClipChunkDeck): الكتابات الأربع المحروسة على عنصري Deck حصراً باسم `deckEl`.
  { obj: 'deckEl', prop: 'currentTime', op: '=', rhs: 't', ctx: 'function createClipChunkDeck(' },
  { obj: 'deckEl', prop: 'playbackRate', op: '=', rhs: 'r', ctx: 'function createClipChunkDeck(' },
  { obj: 'deckEl', prop: 'muted', op: '=', rhs: 'm', ctx: 'function createClipChunkDeck(' },
  { obj: 'deckEl', prop: 'volume', op: '=', rhs: 'v', ctx: 'function createClipChunkDeck(' },
];
const ELEMENT_NAMES = ['audio', 'video'];
const SENSITIVE_PROPS = ['currentTime', 'playbackRate', 'muted', 'volume'];
/** يقرأ كل إسناد إلى خاصية حسّاسة على عنصر وسائط. النصوص الحرفية تبقى **مقتبسة** في
 *  النصّ الممسوح (فيميّز `['currentTime']` النمطُ بالمجموعة ٣)، ويُقرأ اسم المفتاح من
 *  النصّ الأصلي عبر `literalKeys` — لأن تجريد الأقتباس وحده يجعل `[ currentTime ]` لا
 *  يطابق النمط (وهو ما قِيس: كتابة محسوبة مرّت فارتفع العدّ ١٩ ⟶ ١٨ بلا رصد). */
const CT_WRITE_RE = /(?:([A-Za-z_$][\w$]*)\s*(?:\.\s*([A-Za-z_$][\w$]*)|\[\s*(['"`])([A-Za-z_$][\w$]*)\3\s*\]))\s*((?:\+|-|\*|\/|%|\*\*|\|\||&&|\?\?|&|\||\^|<<|>>|>>>)?=)(?!=)\s*([^;\n]*)/g;
/** امتداد النصّ الحرفي الذي يبدأ عند فهرس محرف الاقتباس. */
const literalKeys = (text) => {
  const map = new Map();
  const re = /(['"`])([A-Za-z_$][\w$]*)\1/g;
  let m;
  while ((m = re.exec(text)) !== null) map.set(m.index, { name: m[2], end: m.index + m[0].length - 1 });
  return map;
};
const ctWriteScan = (text) => {
  const txt = stripComments(text);
  const keys = literalKeys(txt);
  const out = [];
  let m;
  while ((m = CT_WRITE_RE.exec(txt)) !== null) {
    const prop = m[2] || m[4];
    if (!SENSITIVE_PROPS.includes(prop)) continue;
    let name = prop;
    if (!m[2]) {                       // وصول محسوب بمفتاح حرفي: نميّز المقتبس من المكتوب بلا أقتباس
      const q = txt.indexOf(m[3] === '`' ? '`' : m[3], m.index);
      const k = keys.get(q);
      if (k && k.end <= m.index + m[0].length) name = k.name;
    }
    out.push({ obj: m[1], prop: name, op: m[5], rhs: m[6].trim(), at: m.index, line: txt.slice(0, m.index).split('\n').length, text: m[0].trim() });
  }
  return out;
};
/** نسبة كل إسناد إلى جسم دالة من الملف بالحدود (استخراج من النصّ المجرَّد = نفس الإزاحات). */
const ctCtxOf = (text) => {
  const txt = stripComments(text);
  const spans = [];
  for (const a of CT_ALLOWED) {
    if (spans.some((s) => s.ctx === a.ctx)) continue;
    const b = extractBlock(txt, a.ctx);
    if (b) spans.push({ ctx: a.ctx, start: txt.indexOf(b.full), end: txt.indexOf(b.full) + b.full.length });
  }
  return (at) => { const s = spans.find((x) => at > x.start && at < x.end); return s ? s.ctx : null; };
};
const ctSiteAllowed = (text) => {
  const ctxOf = ctCtxOf(text);
  const writes = ctWriteScan(text);
  const keyOf = (wr) => [wr.obj, wr.prop, wr.op, wr.rhs, ctxOf(wr.at)].join('|');
  const allowedKey = (a) => [a.obj, a.prop, a.op, a.rhs, a.ctx].join('|');
  // مقابلة **واحداً بواحد** كمجموعة: تُقيَّد السياق (الدالة) بالعدّ لا بالانتماء وحده، فحذف
  // استعادة `w.prevRate` من paceExit لا يُغطّيه وجود مثلها في stopWatch — القائمة البيضاء
  // والكتابات كلتاهما تُجمعان بمفتاح (العنصر · الخاصية · المعامل · الطرف الأيمن · الدالة).
  const tally = (xs, keyFn) => {
    const m = new Map();
    for (const x of xs) { const k = keyFn(x); m.set(k, (m.get(k) || 0) + 1); }
    return m;
  };
  const got = tally(writes, keyOf);
  const want = tally(CT_ALLOWED, allowedKey);
  const bad = [];
  for (const [k, n] of want) {
    const g = got.get(k) || 0;
    if (g < n) bad.push(`ناقص ×${n - g}: ${k.replace(/\|/g, ' ')}`);
  }
  for (const [k, n] of got) {
    const w = want.get(k) || 0;
    if (n > w) bad.push(`زائد ×${n - w}: ${k.replace(/\|/g, ' ')}`);
  }
  return { writes, bad };
};
/** أسماء بديلة للعنصرين: إسناد العنصر **نفسه** إلى معرّف آخر (`const _a = audio` · `x = video`)
 *  — لا قراءة خاصية منه (`const cur = audio.currentTime`) ولا إسناد كائن آخر إليه. */
const elementAliasesOf = (text) => {
  const txt = stripComments(text);
  const names = ELEMENT_NAMES.join('|');
  return txt.match(new RegExp(`(?:const|let|var)\\s+([A-Za-z_$][\\w$]*)\\s*=\\s*(?:${names})\\b(?!\\s*[.\\[])`, 'g')) || [];
};
const ct = ctSiteAllowed(src);
const ctAliases = elementAliasesOf(src);
const audioWrites = ct.writes.filter((x) => x.obj === 'audio' && x.prop === 'currentTime' && x.op === '=');
const videoWrites = ct.writes.filter((x) => x.obj === 'video' && x.prop === 'currentTime' && x.op === '=');
const ctList = (xs) => xs.map((x) => `${x.obj}.${x.prop}${x.op} @${x.line}`).join(' · ') || 'لا شيء';
ok(`البنية: كل إسناد إلى \`audio.currentTime\` بصيغة الإسناد المثبَّتة \`=\` (وجد ${ctList(audioWrites)} · ومركّب=${ct.writes.filter((x) => x.obj === 'audio' && x.op !== '=').length})`,
  audioWrites.length === 2 && ct.writes.filter((x) => x.obj === 'audio' && x.prop === 'currentTime' && x.op !== '=').length === 0,
  ctList(audioWrites));
ok(`والكتابة الواحدة على الصورة مثبَّتة \`video.currentTime = target\` (وجد ${ctList(videoWrites)})`,
  videoWrites.length === 1 && videoWrites[0].text === 'video.currentTime = target', ctList(videoWrites));
const writes = src.match(/audio\.currentTime\s*=/g) || [];
ok(`عدد كتابات موضع الصوت = 2 (وجد ${writes.length})`, writes.length === 2);
ok(`فكل إسناد حسّاس على العنصرين — بأي صيغة إسناد — ضمن المواضع المعلنة بنصّها كمجموعة (وجد ${ct.writes.length} إسناداً، خلل ${ct.bad.length})`,
  ct.writes.length === CT_ALLOWED.length && ct.bad.length === 0, ct.bad.join(' · ') || 'لا شيء');
ok('والماسح نفسه يميّز الصيغ: يقبل المعلنة ويرفض المحسوبة بقيمة أخرى والمركّبة والاسم البديل والمُعلَّقة (معايرة)',
  (() => {
    const good = ctSiteAllowed(src).bad.length === 0;
    // وصول محسوب بمفتاح حرفي **بقيمة أخرى** (مُفسَد B3 نفسه): يُرصد ويُرفض
    const computedBad = ctSiteAllowed(src.replace('audio.currentTime = want', "audio['currentTime'] = 0")).bad.length > 0;
    // ووصول محسوب بالقيمة نفسها: صيغة مكافئة ⇒ لا يُرفض (كي لا يكون الفحص شكلياً)
    const computedSame = ctSiteAllowed(src.replace('audio.currentTime = want', "audio['currentTime'] = want")).bad.length === 0;
    const compound = ctSiteAllowed(src.replace('audio.currentTime = want', 'audio.currentTime -= 0.5')).bad.length > 0;
    const aliasedTxt = src.replace('const setAudioTime = (site, want, allowBack) => {\n      const cur = audio.currentTime;',
      'const setAudioTime = (site, want, allowBack) => {\n      const _a = audio;\n      const cur = _a.currentTime;');
    const aliased = aliasedTxt !== src && elementAliasesOf(aliasedTxt).length === 1;
    const commented = ctSiteAllowed(src.replace('audio.currentTime = want', '// audio.currentTime = want')).bad.length > 0;
    return good && computedBad && computedSame && compound && aliased && commented;
  })());
ok(`ولا اسم بديل للعنصرين يُسنَد إليه (وجد ${ctAliases.length})`, ctAliases.length === 0, ctAliases.join(' · '));
const gate = extractBlock(src, 'const setAudioTime = (site, want, allowBack) =>');
const reanchor = extractBlock(src, 'const reanchorAudio = (fullT) =>');
ok('setAudioTime موجودة', !!gate);
ok('reanchorAudio موجودة', !!reanchor);
// التثبيت النصّي لكتابة كل بوابة (بالنصّ **الحيّ**): صيغة الإسناد نفسها لا الرقم وحده.
ok('كتابة `audio.currentTime = want` حيّة داخل setAudioTime (لا مُعلَّقة)',
  !!gate && stripComments(gate.body).includes('audio.currentTime = want'));
ok('كتابة `audio.currentTime = want` حيّة داخل reanchorAudio (لا مُعلَّقة)',
  !!reanchor && stripComments(reanchor.body).includes('audio.currentTime = want'));
ok('كتابة موضع الصوت في setAudioTime مرة واحدة بالضبط',
  !!gate && (ctWriteScan(gate.body).filter((x) => x.prop === 'currentTime').length === 1));
ok('كتابة موضع الصوت في reanchorAudio مرة واحدة بالضبط',
  !!reanchor && (ctWriteScan(reanchor.body).filter((x) => x.prop === 'currentTime').length === 1));
ok('kickAudio لا تكتب مباشرة', !has(extractBlock(src, 'const kickAudio = () =>'), 'audio.currentTime ='));
ok('gapTick لا تكتب الصوت', !has(extractBlock(src, 'const gapTick = (boundary, landing) =>'), 'audio.currentTime ='));

console.log('\n=== ٥) الحارس البنيوي: لا سحب للخلف على صوت يعمل ===');
ok('شرط الرفض موجود (allowBack + paused + delta)', /if \(!allowBack && !audio\.paused && delta > 0\.05\)/.test(gate.body));
ok('الرفض يسبق الكتابة (ترتيب بالفهرس)', gate.body.indexOf('!allowBack && !audio.paused') < gate.body.indexOf('audio.currentTime = want'));
ok('الرفض يُسجَّل في الأثر', /trace\(site \+ '-skip', 'no-rewind'\)/.test(gate.body));
ok('الفرق المُوقَّع يُسجَّل عند البوابة', /trace\(site, `d=\$\{delta\.toFixed\(3\)\}`\)/.test(gate.body));
ok('تسامح 0.05s قبل الكتابة', /!\(Math\.abs\(delta\) > 0\.05\)/.test(gate.body));

console.log('\n=== ٥-أ) سلوكياً: نُنفّذ setAudioTime نفسها (البوابة الواحدة) — لا نفحص نصّها ===');
// السبب الجذري للثقب الأعمى: `setAudioTime` — **موضوع الحارس كلّه** — لم تُنفَّذ ولا مرّة.
// النقيّ يُبنى بـnew Function (الدوال الخمس في §١)، ودوال الحالة تُفحص نصّاً فقط. فالقلب
// `cur - want` ⟶ `want - cur` و`allowBack = true;` يمرّان والحارس أخضر، والأثر سلوكي:
// الضابط يمنع كتابة **للقفز للخلف** على صوت يعمل (10.000 تبقى 10.000) والمُفسَد ينفّذها
// (5.000) ⇒ عطل «تكرار الكلمة» بعينه. فهنا يُبنى جسمها **حرفياً** من الملف المشحون ويُنادى
// على ستّة مشاهد، ويُقاس أثرها: هل كُتب الموضع؟ وهل سُجّل الرفض؟ (النمط نفسه في §١٠-أ.)
const buildGate = new Function('guard', [
  'const audio = guard.audio;',
  'const trace = guard.trace;',
  'const setAudioTime = (site, want, allowBack) => {',
  gate ? gate.body : 'throw new Error("لا جسم")',
  '};',
  'return setAudioTime;',
].join('\n'));
const gateScenes = (built, cur, want, back, paused) => {
  const scene = { writes: [], skips: [], rows: [] };
  const audio = { currentTime: cur, paused: !!paused, duration: 30 };
  try {
    const trace = (s, e) => { if (String(s).endsWith('-skip')) scene.skips.push(String(s)); else scene.rows.push(`${s} ${e || ''}`); };
    built({ audio, trace })('kick', want, back);
  } catch (e) { scene.err = String(e && e.message); }
  scene.final = audio.currentTime;
  scene.wrote = audio.currentTime !== cur;
  return scene;
};
let gateErr = null;
const sc = {};
try {
  // ١) سحب للخلف على صوت يعمل بلا إذن ⇒ لا كتابة (وهذه هي البوابة التي يعلنها سطر الحارس الأخير)
  sc.back = gateScenes(buildGate, 10, 5, false, false);
  // ٢) سحب للخلف بإذن (قفزة مستخدم/إطلاق احتجاز) ⇒ الكتابة تنفّذ
  sc.allowed = gateScenes(buildGate, 10, 5, true, false);
  // ٣) إلحاق أمامي على صوت يعمل ⇒ يُنفَّذ (القفزة للأمام لا تُسمع)
  sc.fwd = gateScenes(buildGate, 5, 10, false, false);
  // ٤) فرق 0.02s ⇒ داخل التسامح فلا كتابة (وإلا رجّعنا الصوت بلا حاجة)
  sc.tol = gateScenes(buildGate, 10, 9.98, false, false);
  // ٥) صوت متوقف: السماح بالرجوع مشروط بـ`!audio.paused` ⇒ الكتابة تنفّذ بلا إذن
  sc.paused = gateScenes(buildGate, 10, 5, false, true);
  // ٦) الحدّ الفعلي: 0.9s سحباً للخلف على صوت يعمل ⇒ رفض قاطع بلا كتابة (الموضع يبقى 10)
  sc.edgeOver = gateScenes(buildGate, 10, 9.1, false, false);
} catch (e) { gateErr = e; }
ok('سلوكياً — الحدّ: سحب 0.900s على صوت يعمل يُرفض فلا كتابة ولا تغيّر في الموضع',
  !!sc.edgeOver && sc.edgeOver.wrote === false && sc.edgeOver.final === 10 && sc.edgeOver.skips.length === 1,
  `الموضع=${sc.edgeOver && sc.edgeOver.final} · رفض=${sc.edgeOver && sc.edgeOver.skips.length}`);
ok('تُبنى setAudioTime من نصّ الملف وتُنادى فعلاً بلا خطأ', gateErr === null && !sc.back.err,
  gateErr ? String(gateErr.message) : (sc.back.err || ''));
ok('سلوكياً — سحب للخلف على صوت يعمل: **لا** كتابة للموضع (10.000 تبقى 10.000)',
  !!sc.back && sc.back.wrote === false && sc.back.final === 10, `الموضع=${sc.back && sc.back.final}`);
ok('وسُجّل الرفض بوسم no-rewind (دليل التنفيذ لا الصمت)',
  !!sc.back && sc.back.skips.length === 1 && /^site-skip$|^kick-skip$/.test(sc.back.skips[0]), (sc.back && sc.back.skips.join(',')) || 'لا شيء');
ok('سلوكياً — السحب للخلف **بإذن** (allowBack=true) يُنفَّذ: 10.000 ⟶ 5.000',
  !!sc.allowed && sc.allowed.wrote === true && sc.allowed.final === 5 && sc.allowed.skips.length === 0,
  `الموضع=${sc.allowed && sc.allowed.final} · رفض=${sc.allowed && sc.allowed.skips.length}`);
ok('سلوكياً — الإلحاق الأمامي يُنفَّذ (5.000 ⟶ 10.000) بلا إذن',
  !!sc.fwd && sc.fwd.wrote === true && sc.fwd.final === 10, `الموضع=${sc.fwd && sc.fwd.final}`);
ok('سلوكياً — فرق داخل التسامح (0.020s) لا يُكتب',
  !!sc.tol && sc.tol.wrote === false, `الموضع=${sc.tol && sc.tol.final}`);
ok('سلوكياً — صوت متوقف: الكتابة للخلف تنفّذ بلا إذن (شرط !audio.paused فعّال)',
  !!sc.paused && sc.paused.wrote === true && sc.paused.final === 5, `الموضع=${sc.paused && sc.paused.final}`);
// والتثبيت النصّي للصيغة التي يقوم عليها السلوك: أي قلب أو إعادة كتابة للفرق يسقط هنا
// **قبل** أن يصل السلوك (وسطر الحارس الأخير يعلن هذه البوابة بعينها).
const DELTA_BINDING = 'const delta = cur - want;';
const CURLINE_BINDING = 'const cur = audio.currentTime;';
ok(`الصيغة مثبَّتة نصّاً: \`${CURLINE_BINDING}\``,
  !!gate && stripComments(gate.body).includes(CURLINE_BINDING));
ok(`الصيغة مثبَّتة نصّاً: \`${DELTA_BINDING}\` — إشارة الفرق هي الفرق بين بوابة وثقب (لا تُقلب ولا تُشتقّ)`,
  !!gate && stripComments(gate.body).includes(DELTA_BINDING));
ok('وشرط الرفض هو نصّه المثبَّت نفسه (لا تعبير مُشتقّ مكانه)',
  !!gate && stripComments(gate.body).includes('if (!allowBack && !audio.paused && delta > 0.05) {'));
ok('وعلامة السماح لا تُكتب داخل الجسم (سطر `allowBack = true;` يُبطل الشرط كلّه)',
  !!gate && !/\ballowBack\s*=/.test(stripComments(gate.body)));
ok('ولا إسناد إلى `delta` بعد تعريفه (الفرق يُقاس مرّة واحدة من `cur` و`want`)',
  !!gate && !/^\s*delta\s*=/m.test(stripComments(gate.body).split(DELTA_BINDING).join('')));
// ← تسقط هنا: B1 (قلب الفرق) و B2 (allowBack = true)، بل يفشل بناء المشهد نفسه عليهما.

console.log('\n=== ٦) مواضع النداء وأعلام السماح بالرجوع ===');
ok('kick: allowBack=false', /setAudioTime\('kick', audioPos\(\), false\)/.test(src));
ok('seeking: allowBack=true (قفزة مستخدم)', /setAudioTime\('seeking', want, true\)/.test(src));
ok('held-release: allowBack=true', /setAudioTime\('held-release', audioPos\(\), true\)/.test(src));
ok('drift: allowBack=false', /setAudioTime\('drift', expect, false\)/.test(src));
ok('نداء kick داخل kickAudio', has(extractBlock(src, 'const kickAudio = () =>'), "setAudioTime('kick'"));

console.log('\n=== ٧) kickAudio مبوَّبة ===');
const kick = extractBlock(src, 'const kickAudio = () =>');
ok('تتجاهل play داخل نافذة selfSeek', /Date\.now\(\) - \(w\.selfSeek \|\| 0\) < SELF_SEEK_MS/.test(kick.body));
ok('تُرسي فقط صوتاً متوقفاً', /else if \(audio\.paused\)/.test(kick.body));
ok('تسجّل تخطّي الإرساء على صوت يعمل', /trace\('kick-skip', 'playing'\)/.test(kick.body));

console.log('\n=== ٨) نبضة الانحراف غير متماثلة: تلحق للأمام فقط ===');
const drift = extractBlock(src, 'w.drift = setInterval(');
ok('تتجاهل صوتاً متوقفاً', /if \(audio\.paused\) return;/.test(drift.body));
ok('تتجاهل ما بعد قفزتنا (نافذة selfSeek)', /Date\.now\(\) - \(w\.selfSeek \|\| 0\) < SELF_SEEK_MS\) return;/.test(drift.body));
ok('تتجاهل أثناء وجود الصورة في فجوة (التخطي إجباريّ: بلا شرط خيار)', /if \(isGap\(video\.currentTime \|\| 0, kept\)\) return;/.test(drift.body) && !/skipping/.test(drift.body));
ok('شرط الإلحاق أمامي فقط (lead < -0.35)', /const lead = audio\.currentTime - expect;/.test(drift.body) && /lead < -0\.35/.test(drift.body));
ok('لا يوجد شرط متماثل يكتب للخلف', !/Math\.abs\(audio\.currentTime - expect\)/.test(drift.body));

console.log('\n=== ٩) نافذة selfSeek موحّدة 1200ms ===');
ok('SELF_SEEK_MS = 1200 معرّفة', /const SELF_SEEK_MS = 1200;/.test(src));
ok('تُستعمل في معالج seeking', /if \(Date\.now\(\) - \(w\.selfSeek \|\| 0\) < SELF_SEEK_MS\) return;/.test(extractBlock(src, "on(video, 'seeking', () =>").body));
ok('وتُستعمل في kickAudio وفي النبضة', (src.match(/SELF_SEEK_MS/g) || []).length >= 4);

console.log('\n=== ١٠) طبقة القياس: load · gapStats · عيّنة 40ms ===');
ok('العتبة 0.5s (الحدّ من Rust: 800 − 2×150)', /gapStats\(kept, 0\.5\)/.test(src));
ok('سطر load يطبع smallestGap', /smallestGap=\$\{st\.smallestGap\.toFixed\(3\)\}/.test(src));
ok('سطر load يطبع diff مقابل مدة الصوت', /diff=\$\{\(st\.keptSum - ad\)\.toFixed\(3\)\}/.test(src));
ok('سطر load يطبع مدرّج الفجوات hist', /hist=\[\$\{st\.hist\.join\(','\)\}\]/.test(src));
ok('سطر load يطبع keptBefore (أدنى ووسيط)', /keptBefore=\{min:\$\{st\.before\.min\.toFixed\(3\)\},med:\$\{st\.before\.median\.toFixed\(3\)\}\}/.test(src));
ok('العيّنة 40ms مبوَّبة بـ slog', /if \(slog\) w\.tracePulse = setInterval\(/.test(src));
ok('العيّنة تُحرَّر **داخل** stopWatch', has(extractBlock(src, 'function stopWatch('), 'clearInterval(w.tracePulse)'));
ok('أثر الإيقاف داخل معالج pause (قبل إيقاف الصوت)', (() => {
  const p = extractBlock(src, "on(video, 'pause', () =>");
  return has(p, "trace('pause')") && p.body.indexOf("trace('pause')") < p.body.indexOf('audio.pause()');
})());
ok('المُسجّل معطّل افتراضياً', /localStorage\.getItem\('hl\.synclog'\) === '1'/.test(src));
ok('حلقة الأثر محدودة السعة', /window\.__hlSync\.length > 4000\) window\.__hlSync\.shift\(\)/.test(src));

console.log('\n=== ١٠-أ) عود trace: لا نداء ذاتي إلّا ببوابة علم تُضبط قبل النداء ===');
// العطل المُقاس (دخل في 89c78e1): نصّ سطر القياس load كان موضوعاً في جسم trace
// **بلا بوابة**، فكان trace ينادي نفسه أبداً حتى RangeError: Maximum call stack
// size exceeded، ولا يصل صفّ واحد إلى window.__hlSync. الحارس يجعل العود
// مستحيلاً بالبناء لا مجرّد «غير موجود الآن»، على ثلاث طبقات:
//   (١) بنيوية: كل نداء trace داخل جسم trace مقترن بصيغة البوابة الواحدة،
//       والعلم يُضبط **قبل** النداء (وإلا فالبوابة بعده ⇒ عود في أي مسار متداخل).
//   (٢) مجال: loadLogged معرَّف في كائن الحالة w داخل startWatch ⇒ يُصفَّر مع كل
//       جلسة مشاهدة جديدة، فلا يمنع الإصلاحُ سطرَ load في الجلسة التالية.
//   (٣) سلوكية: نُنفّذ نصّ trace المستخرج فعلياً في Node بـ slog=true، ونعدّ
//       تنفيذات جسم القياس والصفوف. طبقة تسقط مُفسَداً بنيوياً معقّداً لا يراه
//       التعبير النمطي وحده (مثل بوابة تُقرأ بعد النداء أو علم لا يُقفل أبداً).
const trBlock = extractBlock(src, 'const trace = (site, extra) =>');
ok('استُخرج جسم trace', !!trBlock);
const trBody = trBlock ? trBlock.body : '';
// النداء الذاتي الوحيد المسموح هو سطر القياس load، ويجب أن يكون **داخل** مدى بوابة
// العلم (لا قبله ولا بعد إغلاقها): البوابة تغلّف جسم السطر كاملاً، وهو أعمق من أن
// يكفي فيه الجوار المباشر. المدى يُحسب بموازنة الأقواس من `{` البوابة.
function braceEnd(text, openIdx) {
  let depth = 0;
  for (let j = openIdx; j < text.length; j++) {
    if (text[j] === '{') depth++;
    else if (text[j] === '}') { depth--; if (depth === 0) return j; }
  }
  return -1;
}
const GATE_RE = /if \(slog && !w\.loadLogged && isFinite\(audio\.duration\) && audio\.duration > 0\) \{/g;
const gateHits = [];
let gm;
while ((gm = GATE_RE.exec(trBody)) !== null) {
  gateHits.push({ start: gm.index, end: braceEnd(trBody, gm.index + gm[0].length - 1) });
}
const selfCallCount = (trBody.match(/trace\(/g) || []).length;
// نداء داخل مدى البوابة: بدايته بعد `{` البوابة وقبل `}` الخاص بها.
const enclosed = (at) => gateHits.some((h) => at > h.start && h.end > at);
const allEnclosed = (() => {
  let at = -1;
  while ((at = trBody.indexOf('trace(', at + 1)) >= 0) if (!enclosed(at)) return false;
  return true;
})();
ok('كل نداء ذاتي داخل trace يقع **داخل** بوابة العلم', allEnclosed,
  `نداءات ذاتية=${selfCallCount} بوابات=${gateHits.length} محاطة=${gateHits.filter((h) => h.end > 0).length}`);
ok('البوابة تشترط !w.loadLogged (لا تُقرأ بعد النداء)', /if \(slog && !w\.loadLogged/.test(trBody));
// شرط الصلاحية: `!w.loadLogged` وحده يُقفل العلم على أول نداء — وقد يسبق جهوزية
// المدة فيُصدَر audioDur=0 وdiff=keptSum (رقم مضلِّل) ولا يُعاد السطر أبداً في
// الجلسة. فالفحص يطلب مقارنة موجبة صريحة على audio.duration، ويرفض القلب (< 0).
const gateCond = (trBody.match(/if \(slog[^{]*\) \{/) || [''])[0];
ok('البوابة تشترط صلاحية مدة الصوت audio.duration > 0', /audio\.duration\s*>\s*0/.test(gateCond) || /audio\.duration\s*>=\s*1/.test(gateCond),
  `الشرط=${gateCond.trim()}`);
ok('ولا تقبل قلب الشرط (audio.duration < 0 ونحوه)', !/audio\.duration\s*(<|<=)/.test(gateCond));
ok('صيغة بوابة واحدة بلا تكرار أو تبديل ترتيب', gateHits.length === 1 && gateHits[0].end > 0);
ok('العلم يُضبط **قبل** النداء الذاتي', (() => {
  const set = trBody.indexOf('w.loadLogged = true;');
  const call = trBody.indexOf("trace('load'");
  return set >= 0 && call > set;
})());
ok('loadLogged معرَّف في كائن الحالة', /loadLogged:\s*false,/.test(src));
ok('وتعريفه داخل startWatch (يُصفَّر كل جلسة، لا حالة عامة)', /async function startWatch\(\)[\s\S]*loadLogged: false,/.test(src));

// دليل تشغيلي: نُنفّذ نصّ trace نفسه مع بدائل بسيطة، والمعطّل مفعَّل (slog=true).
// ملاحظة: extractBlock.body هو ما **بين** القوسين، فالتوقيع `(site, extra) => {`
// يعاد بناؤه هنا صراحةً — وبدونه لا تُعرَّف site فيسقط الدليل بخطأ لا علاقة له بالعطل.
const buildTrace = new Function('guard', [
  'const kept = guard.kept;',
  'const audio = guard.audio;',
  'const video = guard.video;',
  'const w = guard.w;',
  'const slog = guard.slog;',
  'const window = guard.window;',
  'const console = guard.console;',
  'const gapStats = guard.gapStats;',
  'const isGap = guard.isGap;',
  'const audioPos = () => { const t = (video.currentTime || 0) - 20; return Math.min(Math.max(t, 0), Math.max(audio.duration - 0.05, 0)); };',
  'const trace = (site, extra) => {',
  trBody.replace('const st = gapStats(kept, 0.5);', 'const st = guard.statsCount();'),
  '};',
  'return { trace, w };',
].join('\n'));
let rtErr = null, rtBodies = 0, rtRows = 0, rtLoads = 0, rtFirst = '';
const ring = [];
const stats = { keptSum: 30, gaps: 1, smallestGap: 0.4, smallGaps: 1, smallSeconds: 0.4, largestGap: 0.4, hist: [1, 0, 0, 0, 0], before: { min: 3, median: 3 } };
const mkGuard = (dur) => ({
  kept: [[0, 10]],
  audio: { currentTime: 3, duration: dur },
  video: { currentTime: 23, duration: 30 },
  w: { held: false, selfSeek: 0, loadLogged: false },
  slog: true,
  window: { __hlSync: ring },
  console: { log() {} },
  gapStats: () => stats,
  isGap: () => false,
  statsCount: () => { rtBodies++; return stats; },
});
try {
  const made = buildTrace(mkGuard(30));
  made.trace('startup', 'boot');                       // أول نداء في الجلسة
  for (let i = 0; i < 25; i++) made.trace('tick');      // نبضات دورية بعده
  rtRows = ring.length;
  rtLoads = ring.filter((r) => r.site === 'load').length;
  rtFirst = ring.length ? ring[0].site : '';
} catch (e) { rtErr = e; }
ok('لا RangeError: أثر trace المفعَّل لا ينادي نفسه أبداً', rtErr === null, rtErr ? String(rtErr.message) : '');
ok('جسم القياس يُنفَّذ **مرّة واحدة** في الجلسة', rtBodies === 1, `تنفيذات=${rtBodies}`);
ok('صفّ load واحد بالضبط في window.__hlSync', rtLoads === 1, `load=${rtLoads}`);
ok('بلا صفوف مكرّرة من العود (27 نداءً ⇒ 27 صفّاً)', rtRows === 27, `صفوف=${rtRows}`);
ok('وسطر load هو أول صفّ يُصدَر', rtFirst === 'load', `أول صفّ=${rtFirst}`);

// حالة عدم الجهوزية: المدة صفر في أول نداء ثم تصير 30 في نداء لاحق. البوابة يجب أن
// **تنتظر** ولا تُقفل العلم على قياس صفري (audioDur=0 وdiff=keptSum رقم مضلِّل).
const ring2 = [];
let rtBodies2 = 0;
let waitErr = null, waitLoads = 0, waitDur = null, waitBodies = 0, waitRows = 0, waitFirstAt = -1;
try {
  const g2 = mkGuard(0);
  g2.window = { __hlSync: ring2 };
  g2.statsCount = () => { rtBodies2++; return stats; };
  const made2 = buildTrace(g2);
  for (let i = 0; i < 5; i++) made2.trace('tick-zero');   // مدة = 0 ⇒ لا سطر قياس
  waitRows = ring2.length;
  made2.trace('still-zero');                              // ما زالت صفراً
  waitRows = ring2.length;
  g2.audio.duration = 30;                                 // صارت المدة صالحة
  made2.trace('now-ready');
  made2.trace('after');
  waitRows = ring2.length;
  const waitLoadsRows = ring2.filter((r) => r.site === 'load');
  waitLoads = waitLoadsRows.length;
  waitDur = waitLoadsRows.length ? /audioDur=([\d.]+)/.exec(waitLoadsRows[0].drift || '') : null;
  waitDur = waitDur ? waitDur[1] : null;
  waitBodies = rtBodies2;
  waitFirstAt = ring2.findIndex((r) => r.site === 'load');
} catch (e) { waitErr = e; }
ok('مدة صفرية: لا يُصدَر سطر load ولا يُقفل العلم', waitErr === null && waitRows > 0 && ring2.filter((r) => r.site === 'load').length <= 1,
  waitErr ? String(waitErr.message) : `صفوف=${waitRows} load=${ring2.filter((r) => r.site === 'load').length}`);
ok('مدة صفرية: جسم القياس لا يُنفَّذ ولو مرّة قبل الجهوزية', (() => {
  // نعيد المشهد ونفحص قبل إتاحة المدة
  const ring3 = [];
  const g3 = mkGuard(0);
  g3.window = { __hlSync: ring3 };
  let bodies3 = 0;
  g3.statsCount = () => { bodies3++; return stats; };
  const made3 = buildTrace(g3);
  for (let i = 0; i < 5; i++) made3.trace('zero');
  return bodies3 === 0 && ring3.filter((r) => r.site === 'load').length === 0;
})());
ok('ثم مدة صالحة: صفّ load واحد فقط (لم يُهدر)', waitLoads === 1, `load=${waitLoads}`);
ok('والصفّ يحمل audioDur غير صفري (30.000)', waitDur === '30.000', `audioDur=${waitDur}`);
ok('ووقعت عند أول نداء بعد الجهوزية', waitFirstAt > 0, `index=${waitFirstAt}`);
ok('ولا تكرار للقياس بعد الجهوزية (تنفيذ واحد)', waitBodies === 1, `تنفيذات=${waitBodies}`);

console.log('\n=== ١٠-ب) الخطوة ١ (مدرّج القياس): مُفسَدات يجب أن تُسقط فحوص حقولها ===');
// الثقب المُثبَت (قبل هذا القسم): حمولة `hist`/`keptBefore` تُحذف كاملة من سطر load
// ويبقى الحارس أخضر. فحص السقوط هنا **سلوكي**: يُعاد استخراج gapStats من نصّ المُفسَد
// ويُشغَّل على ثلاث خرائط معروفة، مع فحص نصّي لحمولة سطر load.
const stepOneFell = (text) => {
  const bad = [];
  if (!/hist=\[\$\{st\.hist\.join\(','\)\}\]/.test(text)) bad.push('سطر load بلا hist');
  if (!/keptBefore=\{min:/.test(text)) bad.push('سطر load بلا keptBefore');
  const b = extractBlock(text, 'function gapStats(');
  if (!b) return bad.concat('تعذّر استخراج gapStats');
  let f;
  try { f = new Function(`${b.full} return gapStats;`)(); } catch { return bad.concat('تعذّر بناء gapStats'); }
  const g = f([[0, 10], [10.5, 20], [22, 30], [33, 40], [48, 60], [69, 80]], 0.5);
  if (JSON.stringify(g.hist) !== JSON.stringify([1, 0, 2, 0, 2])) bad.push('hist');
  if (!(Math.abs(g.before.min - 7) < 1e-9 && Math.abs(g.before.median - 9.5) < 1e-9)) bad.push('before');
  const ge = f([[0, 10], [10.5, 20], [22, 30]], 0.5);
  if (!(Math.abs(ge.before.median - 9.75) < 1e-9)) bad.push('وسيط زوجي');
  const gl = f([[12, 30], [33, 40]], 0.5);
  if (!(Math.abs(gl.before.min - 18) < 1e-9 && Math.abs(gl.before.median - 18) < 1e-9)) bad.push('فجوة أمامية');
  return bad;
};
const stepOneMuts = [
  ['ح: حذف حمولة hist/keptBefore من سطر load', src.replace(/ hist=\[\$\{st\.hist\.join\(','\)\}\] keptBefore=\{min:\$\{st\.before\.min\.toFixed\(3\)\},med:\$\{st\.before\.median\.toFixed\(3\)\}\}/, '')],
  ['خ: الوسيط الزوجي يأخذ العنصر الأعلى وحده', src.replace(/\(befores\[mid - 1\] \+ befores\[mid\]\) \/ 2/, 'befores[mid]')],
  ['ذ: توسيع النطاق الثاني ليبتلع 2–3 ثوان', src.replace(/else if \(g < 2\) out\.hist\[1\]\+\+;/, 'else if (g < 3) out.hist[1]++;')],
  ['ر: الفجوة الأمامية تُدخل صفراً مُصطنعاً في before', src.replace(/if \(prevLen > 0\) befores\.push\(prevLen\);/, 'befores.push(prevLen);')],
];
for (const [label, mutant] of stepOneMuts) {
  const fell = mutant !== src ? stepOneFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ١١) الاختبارات السلبية: كل مُفسَد يجب أن يُسقط حارسه ===');
const muts = [
  ['أ: حذف الحارس البنيوي (سحب للخلف مسموح)', src.replace(/if \(!allowBack && !audio\.paused && delta > 0\.05\) \{/, 'if (false) {'),
    (s) => !/if \(!allowBack && !audio\.paused && delta > 0\.05\)/.test(s)],
  ['ب: جعل النبضة متماثلة (سحب للخلف)', src.replace(/lead < -0\.35/, 'Math.abs(lead) > 0.35'),
    (s) => /Math\.abs\(lead\) > 0\.35/.test(s)],
  ['ج: إزالة بوابة kickAudio', src.replace(/trace\('kick-skip', 'selfSeek'\);/, ''),
    (s) => !/trace\('kick-skip', 'selfSeek'\)/.test(s)],
  ['د: إخراج أثر الإيقاف من معالجه', src.replace(
    "      trace('pause');\n      paceExit('pause');\n      audio.pause();\n",
    "      paceExit('pause');\n      audio.pause();\n    });\n    trace('pause');\n    on(video, 'pause', () => {\n"),
    (s) => !has(extractBlock(s, "on(video, 'pause', () =>"), "trace('pause')")],
  ['هـ: إزالة تحرير العيّنة من stopWatch', src.replace(/\n    if \(w\.tracePulse\) clearInterval\(w\.tracePulse\);/, ''),
    (s) => !/clearInterval\(w\.tracePulse\)/.test(s)],
  ['م: عود غير مقيَّد — إزالة بوابة العلم كلها عن النداء الذاتي', src.replace(/if \(slog && !w\.loadLogged && isFinite\(audio\.duration\) && audio\.duration > 0\) \{\n\s*w\.loadLogged = true;\n/, 'if (slog) {\n'),
    // الحارس يسقط: انعدام بوابة ⇒ لا مدى يُحاط به النداء الذاتي (قياس ١٠-أ نفسه).
    (s, body) => {
      const hits = [...body.matchAll(/if \(slog && !w\.loadLogged[^{]*\) \{/g)];
      const at = body.indexOf("trace('load'");
      return at >= 0 && !hits.some((h) => at > h.index && braceEnd(body, h.index + h[0].length - 1) > at);
    }],
  ['ص: إزالة شرط صلاحية المدة — العلم يُقفل على قياس صفري مضلِّل', src.replace(/ && isFinite\(audio\.duration\) && audio\.duration > 0/, ''),
    (s, body) => {
      // الحارس يسقط: الشرط بلا مقارنة موجبة على مدة الصوت ⇒ يقبل audioDur=0.
      const cond = (body.match(/if \(slog[^{]*\) \{/) || [''])[0];
      return !/audio\.duration\s*>\s*0/.test(cond) && !/audio\.duration\s*>=\s*1/.test(cond);
    }],
  ['ق: قلب شرط الصلاحية (audio.duration < 0 يقبل الصفر)', src.replace(/audio\.duration > 0\) \{/, 'audio.duration < 0) {'),
    (s, body) => /audio\.duration\s*(<|<=)/.test((body.match(/if \(slog[^{]*\) \{/) || [''])[0])],
  ['ن: تعطيل الإصلاح — العلم يُضبط false أبداً فلا تُقفل البوابة', src.replace(/w\.loadLogged = true;/, 'w.loadLogged = false;'),
    (s) => (s.match(/w\.loadLogged = true;/g) || []).length !== 1],
  ['س: ترتيب مقلوب — إسناد العلم هبط تحت النداء (أو غاب)', src.replace(/\n\s*w\.loadLogged = true;/, ''),
    // الحارس يسقط: الإسناد إمّا غائب (indexOf = −1) أو يقع بعد النداء ⇒ البوابة
    // لا تُقفل قبل النداء في أي مسار متداخل، وهو عين العود المُقاس.
    (s, body) => { const set = body.indexOf('w.loadLogged = true;'); return set < 0 || set > body.indexOf("trace('load'"); }],
  ['ع: حذف حقل loadLogged من كائن الحالة', src.replace(/\n\s*loadLogged: false, \/\/[^\n]*/, ''),
    (s) => /loadLogged:\s*false,/.test(s) === false],
  ['و: إضافة كتابة ثالثة لموضع الصوت', src.replace(/(const gapTick = \(boundary, landing\) => \{\n)/, '$1      audio.currentTime = 0;\n'),
    (s) => (s.match(/audio\.currentTime\s*=/g) || []).length !== 2],
];
for (const [label, mutant, trips] of muts) {
  ok(`مُفسَد ${label}`, mutant !== src);
  const mt = mutant !== src ? extractBlock(mutant, 'const trace = (site, extra) =>') : null;
  const mb = mt ? mt.body : '';
  ok('  والحارس يسقط عليه', mutant !== src && trips(mutant, mb) === true);
}

console.log('\n=== ١٢) تجمّد المشغّل: احتجاز الصوت ثم إرساؤه (بلاغ «الفيديو يقف قليلاً بعد التخطي») ===');
ok('حقل stalled في الحالة', /stalled: false,/.test(src));
ok('حقل pendingLead في الحالة', /pendingLead: null,/.test(src));
ok('معالج waiting يُحتجز', /on\(video, 'waiting', stallHold\)/.test(src));
ok('معالج stalled يُحتجز', /on\(video, 'stalled', stallHold\)/.test(src));
ok('معالج playing يُرسي ويستأنف', /on\(video, 'playing', stallRelease\)/.test(src));
const stallFn = extractBlock(src, 'const stallHold = () =>');
ok('الاحتجاز يوقف الصوت ويسجّل', has(stallFn, 'audio.pause()') && has(stallFn, "trace('stall', 'hold')"));
const releaseFn = extractBlock(src, 'const stallRelease = () =>');
ok('الإرساء يُسمح فيه بالسحب للخلف (الموضع الوحيد بلا قفزة مستخدم)', /setAudioTime\('stall-release', audioPos\(\), true\)/.test(releaseFn ? releaseFn.body : ''));
ok('الإرساء يستأنف التشغيل', has(releaseFn, 'audio.play()'));

console.log('\n=== ١٣) التقدّم المستمر: تصحيح خلفي **مؤكَّد** فقط ===');
const drift2 = extractBlock(src, 'w.drift = setInterval(');
ok('النبضة تتجاهل زمن التجمّد', /if \(w\.stalled\) return;/.test(drift2.body));
ok('التجمّد يُفحص **قبل** حساب الموضع المتوقّع', drift2.body.indexOf('if (w.stalled) return;') < drift2.body.indexOf('const expect = audioPos()'));
ok('إلحاق أمامي بلا سماح بالرجوع', /setAudioTime\('drift', expect, false\)/.test(drift2.body));
ok('السحب للخلف مشروط بتكرار التقدّم', /w\.pendingLead && Math\.abs\(lead - w\.pendingLead\) < 0\.35/.test(drift2.body));
ok('والمؤكَّد يُسمح له بالرجوع ويُوسَم', /setAudioTime\('drift-confirmed', expect, true\)/.test(drift2.body) && /confirmed-backward/.test(drift2.body));
ok('التقدّم غير المؤكَّد يُسجَّل ولا يُنفَّذ', /pending-lead/.test(drift2.body) && /w\.pendingLead = lead;/.test(drift2.body));

console.log('\n=== ١٤) اختبارات سلبية للوقفة والتقدّم ===');
const m1 = src.replace(/    on\(video, 'waiting', stallHold\);\n/, '');
ok('مُفسَد ط: بلا احتجاز عند التجمّد', m1 !== src);
ok('  والحارس يسقط عليه', /on\(video, 'waiting', stallHold\)/.test(m1) === false);
const m2 = src.replace(/      if \(w\.stalled\) return;   \/\/ الصورة متجمّدة[^\n]*\n/, '');
ok('مُفسَد ي: النبضة تعمل أثناء التجمّد', m2 !== src);
ok('  والحارس يسقط عليه', /if \(w\.stalled\) return;/.test(extractBlock(m2, 'w.drift = setInterval(').body) === false);
const m3 = src.replace(/w\.pendingLead && Math\.abs\(lead - w\.pendingLead\) < 0\.35/, 'true');
ok('مُفسَد ك: تصحيح خلفي بلا تأكيد', m3 !== src);
ok('  والحارس يسقط عليه', /w\.pendingLead && Math\.abs\(lead - w\.pendingLead\) < 0\.35/.test(m3) === false);

console.log('\n=== ١٥) السلوك إجباريّ: صفر إشارة إلى خيار المستخدم المحذوف ===');
// قرار المالك «اجباري لكل مستخدم لا خيار لتعديلها»: لا صندوق `hl-ext-skipgaps`،
// ولا مفتاح تخزين `hl.skipgaps`، ولا ثابت `SKIP_GAPS` ولا بوابة `skipChecked`
// في الملف المشحون — وعودة أيٍّ منها تُسقط هذا الفحص.
const NO_OPTION = /hl-ext-skipgaps|hl\.skipgaps|SKIP_GAPS|skipChecked/;
ok('صفر إشارة إلى خيار تخطي الفجوات (صندوق · مفتاح · ثابت · بوابة)', !NO_OPTION.test(src));
const m4 = src.replace(/(const T = \{)/, "$1\n  const LEGACY_SKIP_KEY = 'hl.skipgaps';\n");
ok('مُفسَد ل: إعادة إشارة إلى خيار المستخدم', m4 !== src);
ok('  والحارس يسقط عليه', m4 !== src && NO_OPTION.test(m4) === true);

console.log('\n=== ١٦) planGap: دالة قرار نقية لكل فجوة (الخطوة ٣ — وموصولة في ٤) ===');
// الاستخراج بآلية extractBlock القائمة نفسها، بلا تغيير فيها: توقيع planGap يجعل أول
// قوس في نصّها قوسَ متنها (والتفكيك داخل الجسم) فتُستخرج استدعاءً واحداً كما تُستخرج
// بقية الدوال النقية. (وسائط مفكَّكة تجعل أول قوس قوسَ الوسائط، فيعود الاستخراج نصّاً
// غير صالح ويُسقط الحارس كله بـSyntaxError — قيس ذلك فعلاً.)
function buildPlanGap(text) {
  const block = extractBlock(text, 'function planGap(');
  if (!block) return null;
  try { return new Function(`return ${block.full};`)(); } catch { return null; }
}
// القواعد الأربع بنصّها المشحون — لفحص ترتيبها (١٦) وللمُفسَدات (١٧).
const RULE1 = "if (gap < cfg.cutBelow) return { mode: 'cut', reason: 'tiny' };";
const RULE2 = "if (keptBefore >= cfg.isolated && keptAfter >= cfg.isolated) return { mode: 'cut', reason: 'isolated' };";
const RULE3 = "if (gap > cfg.maxSpeedGap) return { mode: 'cut', reason: 'long' };";
const RULE4 = "if (gap / rate > cfg.maxDwell) return { mode: 'cut', reason: 'dwell' };\n";
const planSig = extractBlock(src, 'function planGap(');
const sigHead = planSig ? planSig.full.slice(0, 60).replace(/\s+/g, ' ') : 'لا شيء';
ok(`التوقيع المستخرج **جسم الدالة** لا قوس الوسائط — أوله: ${sigHead}`,
  !!planSig && /^function planGap\(input, cfg\) \{/.test(planSig.full) && planSig.full.length > 60);
ok('التفكيك داخل الجسم (عقد النداء كما في §٣: كائن الفجوة { gap, keptBefore, keptAfter } ثم cfg)',
  !!planSig && planSig.body.includes('const { gap, keptBefore, keptAfter } = input;'));
ok('القواعد الأربع بترتيبها في المتن (١ < ٢ < ٣ < ٤)', (() => {
  const at = [RULE1, RULE2, RULE3, RULE4].map((r) => planSig.body.indexOf(r));
  return at.every((v) => v >= 0) && at.every((v, i) => i === 0 || at[i - 1] < v);
})());
const planGap = buildPlanGap(src);
ok('planGap تُبنى دالةً من نصّ الملف المشحون', typeof planGap === 'function');
if (typeof planGap !== 'function') { console.error('✗ تعذّر بناء planGap من الملف المشحون'); process.exit(1); }
// وعد الخطوة ٣ انتهى بوصله في الخطوة ٤: الدالة **تُنادى** والثابت **يُقرأ** — وفحوص
// الوصل الحقيقية (من أين يُنادى، ومَن يقرأ العتبات، وهل بقيت الدالة نقية) في القسم ١٨.
ok('الوصل وقع: planGap لها نداء (تعريف + نداء = 2) وPACE_CFG يُقرأ (تعريف + قراءة = 2)',
  (src.match(/planGap\(/g) || []).length === 2 && (src.match(/PACE_CFG/g) || []).length === 2);

// العتبات: تُستخرج من الملف المشحون، وتُطابَق بالقيم الابتدائية المعتمدة حرفياً.
// (‏extractBlock تُرجع المتن في `body` و`full` يحمل بادئة `const PACE_CFG = ` ⇒ يُقرأ المتن.)
const cfgOf = (text) => {
  const block = extractBlock(text, 'const PACE_CFG =');
  if (!block) return null;
  try { return new Function(`return ({${block.body}});`)(); } catch { return null; }
};
const shippedCfg = cfgOf(src);
const CFG = { cutBelow: 0.6, isolated: 20, maxSpeedGap: 6, targetDwell: 1.0, rate: 3.0, maxDwell: 1.5 };
ok('PACE_CFG يُستخرج كائناً من الملف المشحون', !!shippedCfg && typeof shippedCfg === 'object');
if (!shippedCfg) { console.error('✗ تعذّر استخراج PACE_CFG'); process.exit(1); }
ok('cutBelow: 0.6 حرفياً', /cutBelow: 0\.6,/.test(src));
ok('isolated: 20 حرفياً', /isolated: 20,/.test(src));
ok('maxSpeedGap: 6 حرفياً', /maxSpeedGap: 6,/.test(src));
ok('targetDwell: 1.0 حرفياً', /targetDwell: 1\.0,/.test(src));
ok('rate: 3.0 حرفياً (قرار المالك ٣×)', /rate: 3\.0,/.test(src));
ok('maxDwell: 1.5 حرفياً', /maxDwell: 1\.5,/.test(src));
ok('المستخرج = المعتمد (تطابق تام، ولا مفتاح زائد)', Object.keys(shippedCfg).length === Object.keys(CFG).length
  && Object.keys(CFG).every((k) => shippedCfg[k] === CFG[k]));

// حالات القرار: المدخل ⇒ المخرج (بالعتبات المستخرجة من الملف المشحون نفسه).
const fmt = (r) => (!r ? 'undefined' : r.mode === 'speed' ? `speed ${r.rate}` : `${r.mode}/${r.reason}`);
const eq = (got, want) => !!got && got.mode === want.mode
  && (want.mode === 'speed' ? got.rate === want.rate && got.reason === undefined : got.reason === want.reason);
const CASES = [
  ['١) صغيرة 0.4s محفوظ 5/5 ⇒ cut/tiny', 0.4, 5, 5, { mode: 'cut', reason: 'tiny' }],
  ['٢) القاعدة ١ تسبق ٢: صغيرة ومعزولة 0.4s محفوظ 60/60 ⇒ cut/tiny', 0.4, 60, 60, { mode: 'cut', reason: 'tiny' }],
  ['٣) معزولة 2s محفوظ 20/20 ⇒ cut/isolated', 2, 20, 20, { mode: 'cut', reason: 'isolated' }],
  ['٤) طويلة 7s محفوظ 3/3 ⇒ cut/long', 7, 3, 3, { mode: 'cut', reason: 'long' }],
  ['٥) طويلة ومعزولة 7s محفوظ 25/25 ⇒ cut/isolated (‏٢ تسبق ٣ نصّاً — والوسم cut في الحالتين)', 7, 25, 25, { mode: 'cut', reason: 'isolated' }],
  ['٦) متوسطة متقاربة 2.4s محفوظ 2/2 ⇒ speed 2.4 (‏2.4 ÷ targetDwell 1.0)', 2.4, 2, 2, { mode: 'speed', rate: 2.4 }],
  ['٧) على الحدّ تماماً: gap === cutBelow (0.6s) ⇒ لا tiny بل speed 1.2', 0.6, 0, 0, { mode: 'speed', rate: 1.2 }],
  ['٨) على الحدّ تماماً: keptBefore === isolated و keptAfter أقل (20/19) ⇒ لا isolated بل speed 2', 2, 20, 19, { mode: 'speed', rate: 2 }],
  ['٩) أرضية التسريع: 1s ⇒ rate 1.2 لا 1.0', 1, 0, 0, { mode: 'speed', rate: 1.2 }],
  ['١٠) سقف التسريع: 3s ⇒ rate 3.0 لا أكثر', 3, 0, 0, { mode: 'speed', rate: 3 }],
  ['١١) قاعدة ٤ dwell: 5s محفوظ 1/1 ⇒ cut/dwell (‏5÷3 = 1.667 > 1.5)', 5, 1, 1, { mode: 'cut', reason: 'dwell' }],
];
for (const [label, gap, keptBefore, keptAfter, want] of CASES) {
  const got = planGap({ gap, keptBefore, keptAfter }, shippedCfg);
  ok(label, eq(got, want), `أعاد ${fmt(got)} والمتوقَّع ${fmt(want)}`);
}

// شبكة قيم: الثابتان المطلوبان + الصيغة المعلنة + شكل القرار (وشبكة غير فارغة).
const GRID_GAPS = [];
for (let g = 0.6; g <= 6.0001; g += 0.1) GRID_GAPS.push(+g.toFixed(2));
const GRID_KEPT = [[0, 0], [1, 1], [19, 19], [20, 19], [20, 20], [60, 60]];
const GRID = [];
for (const g of GRID_GAPS) for (const [b, a] of GRID_KEPT) GRID.push([g, planGap({ gap: g, keptBefore: b, keptAfter: a }, shippedCfg)]);
const speeds = GRID.filter(([, r]) => r && r.mode === 'speed');
const nG = GRID.length;
ok(`الشبكة ${nG} حالة غير فارغة: speed ${speeds.length} و cut ${nG - speeds.length}`, speeds.length > 0 && speeds.length < nG);
ok(`الشبكة ${nG} حالة: rate <= cfg.rate (3.0) دائماً`, speeds.every(([, r]) => r.rate <= shippedCfg.rate));
ok(`الشبكة ${nG} حالة: rate >= 1.2 دائماً`, speeds.every(([, r]) => r.rate >= 1.2));
ok(`الشبكة ${nG} حالة: rate = +min(rate, max(1.2, gap/targetDwell)).toFixed(2) دائماً`,
  speeds.every(([g, r]) => r.rate === +Math.min(shippedCfg.rate, Math.max(1.2, g / shippedCfg.targetDwell)).toFixed(2)));
ok(`الشبكة ${nG} حالة: شكل القرار — مفتاحان فقط، و cut بأحد الأسباب الأربعة، و speed بلا reason`,
  GRID.every(([, r]) => !!r && Object.keys(r).length === 2
    && (r.mode === 'cut' ? ['tiny', 'isolated', 'long', 'dwell'].includes(r.reason)
      : r.mode === 'speed' && typeof r.rate === 'number' && r.reason === undefined)));

console.log('\n=== ١٧) اختبارات سلبية لقرار الفجوة: كل مُفسَد يجب أن يُسقط الحارس ===');
// «سقوط الحارس» = أن يفشل فحص واحد على الأقل من فحوص القسم ١٦ على نصّ المُفسَد نفسه:
// فحوص العتبات (النصّية والمستخرجة) وفحوص القرار — لا مطابقة نصّية وحدها.
const fellChecks = (text) => {
  const out = [];
  if (!/cutBelow: 0\.6,/.test(text)) out.push('فحص cutBelow النصّي');
  if (!/rate: 3\.0,/.test(text)) out.push('فحص rate النصّي');
  const cfg = cfgOf(text);
  if (!cfg || !Object.keys(CFG).every((k) => cfg[k] === CFG[k])) out.push('مطابقة العتبات المستخرجة بالمعتمدة');
  const f = buildPlanGap(text);
  if (!f || !cfg) return out.concat('تعذّر بناء planGap من نصّ المُفسَد');
  return out.concat(CASES.filter(([, gap, keptBefore, keptAfter, want]) => !eq(f({ gap, keptBefore, keptAfter }, cfg), want)).map(([label]) => label));
};
const planMuts = [
  ['ل: تبديل ترتيب القاعدة ١ والقاعدة ٣', src.replace(
    /if \(gap < cfg\.cutBelow\) return \{ mode: 'cut', reason: 'tiny' \};([\s\S]*?)if \(gap > cfg\.maxSpeedGap\) return \{ mode: 'cut', reason: 'long' \};/,
    (_m, between) => RULE3 + between + RULE1), (s) => fellChecks(s).length > 0],
  ['م: حذف قاعدة maxSpeedGap وحدها', src.replace(RULE3 + '\n', ''), (s) => fellChecks(s).length > 0],
  ['ع: حذف قاعدة maxSpeedGap وشبكة maxDwell معاً ⇒ فجوة 7s تُسرَّع 3× بدل أن تُقطع',
    src.replace(RULE3 + '\n', '').replace(RULE4, ''), (s) => fellChecks(s).length > 0],
  ['ن: حذف شبكة maxDwell وحدها ⇒ فجوة 5s تُسرَّع 3× بدل أن تُقطع', src.replace(RULE4, ''), (s) => fellChecks(s).length > 0],
  ['س: إبطال عتبة الصغر (cutBelow = 0.0)', src.replace('cutBelow: 0.6,', 'cutBelow: 0.0,'), (s) => fellChecks(s).length > 0],
];
for (const [label, mutant, trips] of planMuts) {
  const fell = fellChecks(mutant);
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && trips(mutant) === true);
}

console.log('\n=== ١٨) وصل وضع التسريع (الخطوة ٤): القرار يُحسب من الخريطة ويُنفَّذ ===');
// بديل صريح لفحص «وعد الخطوة ٣» (الذي كان يشترط ألّا تُنادى planGap ولا يُقرأ PACE_CFG):
// الوصل الحقيقي = نداء واحد للدالة من مسار التخطيط، وقراءة العتبات هناك، والقرار يُخزَّن
// في w.pace وينفّذه فرع التسريع. ونقاء الدالة نفسها يُختبر في الرمل المعزول (القسم ١٦).
const bodyOf = (b) => (b ? b.body : '');
const driftBlock = extractBlock(src, 'w.drift = setInterval(');
const armBlock = extractBlock(src, 'const armGapJump = () =>');
const gapBlock = extractBlock(src, 'const gapTick = (boundary, landing) =>');
const wBlock = extractBlock(src, 'const w = {');
const planBlock = extractBlock(src, 'const pacePlan = (gapStart, gapEnd) =>');
const enterBlock = extractBlock(src, 'const paceEnter = (boundary, landing, rate) =>');
const exitBlock = extractBlock(src, 'const paceExit = (why) =>');
const rejectBlock = extractBlock(src, 'const paceReject = () =>');
const stopBlock = extractBlock(src, 'function stopWatch(');
const ksaBlock = extractBlock(src, 'function keptStretchAround(');
const rateBlock = extractBlock(src, "on(video, 'ratechange', () =>");
const planB = bodyOf(planBlock);
const enterB = bodyOf(enterBlock);
const exitB = bodyOf(exitBlock);
const rejectB = bodyOf(rejectBlock);
const armB = bodyOf(armBlock);
const gapB = bodyOf(gapBlock);
const driftB = bodyOf(driftBlock);
const stopB = bodyOf(stopBlock);
const rateB = bodyOf(rateBlock);
const ksaB = bodyOf(ksaBlock);
ok('كتل التسريع كلها تُستخرج من الملف المشحون',
  [driftBlock, armBlock, gapBlock, wBlock, planBlock, enterBlock, exitBlock, rejectBlock, stopBlock, ksaBlock, rateBlock].every(Boolean));
ok('planGap تُنادى — مرة واحدة — من pacePlan (مسار التخطيط)',
  (src.match(/planGap\(/g) || []).length === 2
  && /planGap\(\{ gap: gapEnd - gapStart, keptBefore: st\.before, keptAfter: st\.after \}, PACE_CFG\)/.test(planB));
ok('وPACE_CFG يُقرأ في نداء pacePlan نفسه (تعريف + قراءة = 2)', (src.match(/PACE_CFG/g) || []).length === 2 && planB.includes('PACE_CFG'));
ok('طول المقطع المحيط يُقاس بالدالة النقية keptStretchAround', /const st = keptStretchAround\(kept, gapStart, gapEnd\);/.test(planB));
ok('والقرار يُخزَّن في w.pace: كائن للسرعة وnull للقطع',
  /w\.pace = plan\.mode === 'speed' \? \{ boundary: gapStart, landing: gapEnd, rate: plan\.rate \} : null;/.test(planB));
ok('الماسح armGapJump يطلب القرار عند التسليح', /pacePlan\(boundary, landing\);/.test(armB));
ok('وgapTick يطلب القرار للفجوة الحالية إن دخلناها بلا تسليح', /pace = pacePlan\(now, land\);/.test(gapB));
ok('صفّ pace-plan يطبع mode · rate · gap · keptBefore · reason معاً',
  /trace\('pace-plan',/.test(planB) && /mode=\$\{plan\.mode\}/.test(planB) && /rate=\$\{plan\.rate \|\| 0\}/.test(planB)
  && /gap=\$\{\(gapEnd - gapStart\)\.toFixed\(3\)\}/.test(planB) && /keptBefore=\$\{st\.before\.toFixed\(3\)\}/.test(planB)
  && /reason=\$\{plan\.reason \|\| '-'/.test(planB));
ok('والصفّ يُصدَر عند تغيّر القرار فقط (لا ~٦ صفوف متطابقة لكل فجوة)',
  /\n      if \(key !== pacePlanKey\) \{/.test(planB) && /const key = `\$\{plan\.mode\}/.test(planB));
ok('صفوف pace-enter وpace-exit وpace-reject موضوعة في مواضعها',
  /trace\('pace-enter'/.test(enterB) && /trace\('pace-exit'/.test(exitB) && /trace\('pace-reject'/.test(rejectB));

console.log('\n=== ١٩) keptStretchAround: نقية مكتفية بذاتها ومُختبرة في رمل معزول ===');
const sMid = keptStretchAround([[0, 10], [20, 30]], 10, 20);
ok('فجوة وسطى [10,20): before = 10 و after = 10', sMid.before === 10 && sMid.after === 10);
const sAdj = keptStretchAround([[0, 5], [8, 20], [25, 40]], 20, 25);
ok('الملاصق لا الأبعد: before = 12 (لا 5) و after = 15', sAdj.before === 12 && sAdj.after === 15);
const sNone = keptStretchAround([[12, 30]], 12, 30);
ok('فجوة أمامية بلا مقطع سابق: before = 0', sNone.before === 0 && sNone.after === 0);
ok('بلا خريطة: صفران', keptStretchAround(null, 10, 20).before === 0 && keptStretchAround([], 10, 20).after === 0);
const sTouch = keptStretchAround([[0, 10], [10, 20]], 10, 10);
ok('مقاطع متلاصقة (فجوة صفرية): 10 و10', sTouch.before === 10 && sTouch.after === 10);
const sInside = keptStretchAround([[0, 10], [10, 10.2], [12, 30]], 10, 12);
ok('مقطع محفوظ داخل مدى الفجوة لا يُحسب محيطاً: before = 10 و after = 18', sInside.before === 10 && sInside.after === 18);
// النقاء: تُبنى من نصّها وحدها وتُنادى في رمل بلا أي مرجع خارجي — لو أشارت إلى حالة أو
// عنصر لرمت ReferenceError هنا (وهي آلية buildPlanGap نفسها).
const buildPure = (text, opener) => {
  const b = extractBlock(text, opener);
  if (!b) return null;
  try { return new Function(`return ${b.full};`)(); } catch { return null; }
};
const loneKsa = (text) => {
  const f = buildPure(text, 'function keptStretchAround(');
  if (typeof f !== 'function') return null;
  try { return f([[0, 10], [20, 30]], 10, 20); } catch { return null; }
};
const lone = loneKsa(src);
ok('تُبنى وتُنادى معزولة: نتيجة صحيحة بلا أي مرجع خارجي', !!lone && lone.before === 10 && lone.after === 10);
ok('ولا اسم خارجي في متنها (عنصر أو حالة أو أثر)', !/\b(video|audio|WATCH|document|window|localStorage|trace|PACE_CFG)\b/.test(ksaB) && !/w\./.test(ksaB));

console.log('\n=== ٢٠) حقول حالة التسريع — وحظر الكتابة في w.prevRate ===');
ok('الحقول الثلاثة في كائن w نفسه (سطر واحد متجاور)', has(wBlock, 'pace: null, paceTimer: 0, selfRate: null,'));
ok('وw.prevRate لا يُسنَد إليه في أي موضع من الملف', !/w\.prevRate\s*=/.test(src));
ok('وprevRate يبقى مُلتقَطاً عند بدء المراقبة كما كان', /prevRate: video\.playbackRate \|\| 1,/.test(src));

console.log('\n=== ٢١) مؤقّت الخروج في w.paceTimer — لا في w.gapTimer الذي يمسحه الماسح ===');
ok('الكتابة في w.paceTimer داخل paceEnter (بزمن (left / rate) * 1000)', /w\.paceTimer = setTimeout\(\(\) => paceExit\('timer'\), \(left \/ rate\) \* 1000\);/.test(enterB));
ok('ولا مؤقّت خروج في w.gapTimer في أي موضع', !/w\.gapTimer = setTimeout\(\(\) => paceExit/.test(src));
ok('والماسح ما زال يمسح w.gapTimer (مؤقّت الحدّ قائم)', /if \(w\.gapTimer\) \{ clearTimeout\(w\.gapTimer\); w\.gapTimer = 0; \}/.test(armB));

console.log('\n=== ٢٢) المواضع الثلاثة تعود مبكراً عند وجود w.pace (احتواء داخل الكتلة) ===');
ok('نبضة الانحراف: خروج مبكر داخل كتلتها', /if \(w\.pace\) return;/.test(driftB));
ok('وقبل فرع إطلاق الاحتجاز (وإلا أطلق الصوت على صورة مسرَّعة)',
  driftB.indexOf('if (w.pace) return;') >= 0 && driftB.indexOf('if (w.pace) return;') < driftB.indexOf('if (w.held && !video.paused)'));
ok('gapTick: خروج مبكر عند تسريع فعّال داخل كتلتها', /if \(w\.pace && w\.paceTimer\) return;/.test(gapB));
ok('armGapJump: خروج مبكر عند تسريع فعّال داخل كتلتها', /if \(w\.pace && w\.paceTimer\) \{/.test(armB));
ok('وفي armGapJump قبل مسح مؤقّت الحدّ (وإلا لم يُدخَل التسريع أبداً)',
  armB.indexOf('if (w.pace && w.paceTimer) {') >= 0 && armB.indexOf('if (w.pace && w.paceTimer) {') < armB.indexOf('clearTimeout(w.gapTimer)'));
ok('وتحرير التجمّد لا يُطلق الصوت أثناء التسريع',
  /if \(w\.pace && w\.paceTimer\) return;/.test(bodyOf(extractBlock(src, 'const stallRelease = () =>'))));
ok('وkickAudio لا تُرسي ولا تستأنف أثناء التسريع الفعّال (وهي تنتهي بـplay غير مشروط)',
  /if \(w\.pace && w\.paceTimer\) \{ trace\('kick-skip', 'pace'\); return; \}/.test(kick.body)
  && kick.body.indexOf('if (w.pace && w.paceTimer)') < kick.body.indexOf('audio.play()'));

console.log('\n=== ٢٣) فرع التسريع لا يقفز — وgapTick تبقى بلا كتابة للصوت (فحص قائم) ===');
const paceBranch = 'if (pace) { paceEnter(pace.boundary, pace.landing, pace.rate); return; }';
const hasPaceBranch = (text) => bodyOf(extractBlock(text, 'const gapTick = (boundary, landing) =>')).includes(paceBranch);
ok('فرع التسريع يدخل ثم يعود قبل أي كتابة لموضع الصورة',
  hasPaceBranch(src) && gapB.indexOf(paceBranch) < gapB.indexOf('video.currentTime = target'));
ok('وgapTick ما زالت خالية من كتابة موضع الصوت', !has(gapBlock, 'audio.currentTime ='));
ok('وكتابة موضع الصورة في gapTick واحدة (القفزة وحدها)', (gapB.match(/video\.currentTime\s*=/g) || []).length === 1);

console.log('\n=== ٢٤) ratechange واعٍ بمعدّلنا · سقوط إلى القطع · stopWatch تُصفّر وتُعيد ===');
ok('يميّز معدّلنا بتسامح 0.05 ويتجاهل الحدث', /if \(w\.selfRate && Math\.abs\(video\.playbackRate - w\.selfRate\) < 0\.05\) \{ trace\('rate', 'ours'\); return; \}/.test(rateB));
ok('ويسقط إلى القطع لهذه الفجوة (وسم rejected→cut · paceReject · gapTick بالحدّ والهبوط)',
  /trace\('rate', 'rejected→cut'\);/.test(rateB) && /paceReject\(\);/.test(rateB) && /gapTick\(b, l\);/.test(rateB));
ok('ويعيد التثبيت كالقائم (1× للصورة + pinPlayerRate + 1× للصوت)',
  /video\.playbackRate = 1/.test(rateB) && /pinPlayerRate\(\)/.test(rateB) && /audio\.playbackRate = 1;/.test(rateB));
ok('paceReject تُصفّر المؤقّت والقرار والمعدّل الموسوم',
  /w\.paceTimer = 0;/.test(rejectB) && /w\.pace = null;/.test(rejectB) && /w\.selfRate = null;/.test(rejectB));
ok('stopWatch تُصفّر مؤقّت الخروج وتمسح القرار — وإعادة المعدّل قائمة فيها',
  /if \(w\.paceTimer\) clearTimeout\(w\.paceTimer\);/.test(stopB) && /w\.paceTimer = 0;/.test(stopB)
  && /w\.pace = null;/.test(stopB) && /w\.video\.playbackRate = w\.prevRate/.test(stopB) && /pinPlayerRateRestore\(w\.prevRate\)/.test(stopB));
// الحالتان معاً: وقفة (`video.paused`) وتجمّد مشغّل (`w.stalled` — و`video.paused` كاذب
// فيه، فاستئناف الصوت على صورة واقفة يتراكم تقدّماً ثم يُسحَب للخلف في stallRelease).
const exitNoResume = /if \(video\.paused \|\| w\.stalled\) \{\n        trace\('pace-exit', `\$\{why \|\| 'end'\} \$\{video\.paused \? 'paused' : 'stalled'\}`\);\n        return;\n      \}/;
ok('paceExit لا تستأنف الصوت إن كانت الصورة متوقّفة **أو متجمّدة** (الحالتان معاً)',
  exitNoResume.test(exitB) && exitB.indexOf('if (video.paused') < exitB.indexOf('audio.play()'));
// نظافة المعدّلات: أسندات video.playbackRate كلها إمّا 1× أو استعادة w.prevRate أو معدّل
// القرار (في paceEnter وحده)، وأسندات الصوت كلها 1 — والقياس بالمجموع لا بالعدد وحده.
// والاستخراج سطريّ (`[^;\n]+`) كي لا يبتلع تعليقاً يذكر إسناداً بلا فاصلة منقوطة.
const rateWrites = (text, kind) => {
  const re = new RegExp(`${kind}\\.playbackRate\\s*=\\s*([^;\\n]+);`, 'g');
  const out = [];
  let m;
  while ((m = re.exec(text)) !== null) out.push(m[1].trim());
  return out;
};
const WANT_V = ['1', '1', '1', 'w.prevRate', 'w.prevRate || 1', 'rate'];
const vRateOk = (text) => { const w = rateWrites(text, 'video'); return w.length === WANT_V.length && [...w].sort().join('|') === [...WANT_V].sort().join('|'); };
const aRateOk = (text) => { const w = rateWrites(text, 'audio'); return w.length === 2 && w.every((v) => v === '1'); };
const vWrites = rateWrites(src, 'video');
const aWrites = rateWrites(src, 'audio');
ok(`إسنادات video.playbackRate = ${vWrites.length}: 1× (تثبيت) · w.prevRate (استعادة) · معدّل القرار — وجميعها (${vWrites.join(' · ')})`, vRateOk(src));
ok(`إسنادات audio.playbackRate = ${aWrites.length} وكلها 1 حصراً (${aWrites.join(' · ')})`, aRateOk(src));
// ج-٣-تحوّل (0.3.0): موضع سحب سادس — محور تبديل الآلة (`sw-switch`): الإرساء
// على الموضع المعيَّن بـallowBack=true (الموضع هو المرجع عند التحوّل من صوت
// أصلي إلى مفلتر، وقد يحتاج تصحيحاً للخلف بجزء من الثانية).
// طلب المالك 2026-11-24: موضع سابع (`sw-return`) — العودة من «أصلي لوهلة»
// بالضغط الثاني: الإرساء نفسه (الموضع المرجع) سواء كانت العودة فورية على
// موضع مغطى أو عند جاهزية الفجوة.
const WANT_BACK = ['seeking', 'held-release', 'stall-release', 'drift-confirmed', 'pace-release', 'sw-resume', 'sw-return', 'sw-switch'];
const backSitesOf = (text) => {
  const re = /setAudioTime\('([a-z-]+)',[^;]*?(true|false)\)/g;
  const out = [];
  let m;
  while ((m = re.exec(text)) !== null) if (m[2] === 'true') out.push(m[1]);
  return out.sort();
};
const backOk = (text) => backSitesOf(text).join('|') === [...WANT_BACK].sort().join('|');
ok(`مواضع السحب للخلف = المواضع المسموحة في §٥ حصراً (${backSitesOf(src).join(' · ')})`, backOk(src));
ok('ومواضع setAudioTime = 10 كلها بأعلامها المعروفة (٧ القائمة + sw-switch لج-٣-تحوّل + sw-return لطلب المالك 2026-11-24 + sw-resume لخيار أ)', (src.match(/setAudioTime\(/g) || []).length === 10);
ok('وpace-release بـallowBack=true حصراً', /setAudioTime\('pace-release', audioPos\(\), true\)/.test(exitB));

// ── القيم المشتقّة المشحونة: قِيست في الملف لا في التعليق ولا في صيغة أُخرى ────────────
// العمى (ب٩): `const expect = audioPos() + 1;` يمرّ — لا فحص يثبّت **القيم المشتقّة**
// التي يقوم عليها القرار (موضع الصوت المتوقّع، وفرق التقدّم) ولا أعلام النداء. فكلٌّ منها
// يُثبَّت هنا بنصّه، والقيمة الوسيطة تُشتقّ من الحقل المعلن لا من نصّ مكرّر (وإلا صار
// تجميداً إملائياً لا تثبيتاً لدلالة).
const driftS2 = bodyOf(extractBlock(src, 'w.drift = setInterval('));
const DRIFT_EXPECT = 'const expect = audioPos();';
const DRIFT_LEAD = 'const lead = audio.currentTime - expect;';
ok(`القيمة المشتقّة مثبَّتة: \`${DRIFT_EXPECT}\` — موضع الصوت المتوقّع هو الخريطة المطبَّقة نفسها، لا الخريطة زائد إزاحة`,
  driftS2.includes(DRIFT_EXPECT));
ok(`القيمة المشتقّة مثبَّتة: \`${DRIFT_LEAD}\` — فرق التقدّم هو (موضع الصوت − المتوقّع) بإشارته`,
  driftS2.includes(DRIFT_LEAD));
// عتبة القرار ثابتة على القيمة المقيسة نفسها (0.35s) في الموضعين: تتكرّر بالمعنى لا بالرقم.
const driftLeadChecks = (driftS2.match(/lead\s*[<>]\s*-?0\.35/g) || []);
ok(`وعتبة قرار التقدّم 0.35s في الفرعين (وجد ${driftLeadChecks.length}: ${driftLeadChecks.join(' · ')})`,
  driftLeadChecks.length === 2 && /lead\s*>\s*0\.35/.test(driftS2) && /lead\s*<\s*-0\.35/.test(driftS2));
// ووسائط النداءين مثبَّتة: النداء المؤكَّد يأخذ `expect` (لا تعبيراً)، والملحق الأمامي كذلك.
const driftCallArgs = (driftS2.match(/setAudioTime\('drift(?:-confirmed)?',\s*([^,)]+),/g) || []).map((s) => s.replace(/\s+/g, ' '));
ok(`وسيطا نداءي التصحيح مثبَّتان (وجد ${driftCallArgs.length}): ${driftCallArgs.join(' · ')}`,
  driftCallArgs.length === 2 && driftCallArgs.every((a) => /,\s*expect,/.test(a)));
// والأسماء المشتقّة لا تُعاد كتابتها بعد تعريفها (تقدير ثابت من مصدره، لا تراكم).
ok('و`expect` و`lead` لا يُعاد إسنادهما بعد تعريفهما (تعريف واحد لكلٍّ في النبضة)',
  (driftS2.match(/const expect\s*=/g) || []).length === 1 && (driftS2.match(/const lead\s*=/g) || []).length === 1
  && !/(?<!const )\blead\s*=[^=]/.test(driftS2.replace(DRIFT_LEAD, '')));
// أعلام النداء في الملف كلّه: القيمة الحرفية `true`/`false` للوسيط الثالث — لا تعبير.
const backFlagForms = (src.match(/setAudioTime\('[a-z-]+',[^;]*?(true|false)\)/g) || []).map((s) => s.replace(/\s+/g, ' '));
ok(`أعلام السماح كلها قيم حرفية true/false (وجد ${backFlagForms.length} نداءً، ولا تعبير محسوب)`,
  backFlagForms.length === 10 && backFlagForms.every((a) => /,\s*(true|false)\)$/.test(a)), backFlagForms.join(' · '));

console.log('\n=== ٢٥) اختبارات سلبية للتسريع: كل مُفسَد يجب أن يُسقط حارسه ===');
const paceMuts = [
  ['ص: keptStretchAround تشير إلى حالة خارجية', src.replace(
    'function keptStretchAround(kept, gapStart, gapEnd) {\n  const out = { before: 0, after: 0 };',
    'function keptStretchAround(kept, gapStart, gapEnd) {\n  const out = { before: w.prevRate, after: 0 };'),
    (s) => loneKsa(s) === null],
  ['ق: تفكيك الوسائط في keptStretchAround (يُسقط الاستخراج)', src.replace(
    'function keptStretchAround(kept, gapStart, gapEnd) {', 'function keptStretchAround({ kept, gapStart, gapEnd }) {'),
    (s) => loneKsa(s) === null],
  ['ر: حذف حقول حالة التسريع من w', src.replace('      pace: null, paceTimer: 0, selfRate: null,\n', ''),
    (s) => !has(extractBlock(s, 'const w = {'), 'pace: null, paceTimer: 0, selfRate: null,')],
  ['ش: كتابة معدّل التسريع في w.prevRate', src.replace('      w.selfRate = rate;\n', '      w.selfRate = rate;\n      w.prevRate = rate;\n'),
    (s) => /w\.prevRate\s*=/.test(s)],
  ['ت: مؤقّت الخروج في w.gapTimer (يمحوه الماسح خلال ربع ثانية)', src.replace(
    "      w.paceTimer = setTimeout(() => paceExit('timer'), (left / rate) * 1000);",
    "      w.gapTimer = setTimeout(() => paceExit('timer'), (left / rate) * 1000);"),
    (s) => !/w\.paceTimer = setTimeout/.test(s)],
  ['ث: إزالة خروج نبضة الانحراف المبكر عند التسريع', src.replace(
    '      if (w.pace) return;\n      if (w.held && !video.paused) {', '      if (w.held && !video.paused) {'),
    (s) => !/if \(w\.pace\) return;/.test(bodyOf(extractBlock(s, 'w.drift = setInterval(')))],
  ['خ: إزالة خروج gapTick المبكر عند التسريع', src.replace(
    '      if (w.pace && w.paceTimer) return;      // تسريع فعّال: لا قفز (الماسح ينادي كل 250ms)\n', ''),
    (s) => !/if \(w\.pace && w\.paceTimer\) return;/.test(bodyOf(extractBlock(s, 'const gapTick = (boundary, landing) =>')))],
  ['ذ: إزالة خروج armGapJump المبكر (فيُعاد القفز كل نبضة)',
    src.replace('      if (w.pace && w.paceTimer) {\n        const at = video.currentTime || 0;\n        if (!isGap(at, kept) || at >= w.pace.landing) paceExit(\'net\');\n        return;\n      }\n', ''),
    (s) => !/if \(w\.pace && w\.paceTimer\) \{/.test(bodyOf(extractBlock(s, 'const armGapJump = () =>')))],
  ['ض: إزالة نداء pacePlan من الماسح (فيصير القرار غير موصول)', src.replace('      pacePlan(boundary, landing);\n', ''),
    (s) => !/pacePlan\(boundary, landing\);/.test(bodyOf(extractBlock(s, 'const armGapJump = () =>')))],
  ['ظ: التسريع يدخل ثم يسقط إلى القفزة (بلا return)', src.replace(
    'if (pace) { paceEnter(pace.boundary, pace.landing, pace.rate); return; }',
    'if (pace) { paceEnter(pace.boundary, pace.landing, pace.rate); }'),
    (s) => hasPaceBranch(s) === false],
  ['غ: إسناد معدّل ≠ 1 للصوت', src.replace('      audio.playbackRate = 1;\n', '      audio.playbackRate = 1;\n      audio.playbackRate = 2;\n'),
    (s) => aRateOk(s) === false],
  ['ف: معدّل تسريع مكتوب صراحةً خارج القرار (1.7×)', src.replace(
    '      try { video.playbackRate = rate; } catch { /* gone */ }', '      try { video.playbackRate = 1.7; } catch { /* gone */ }'),
    (s) => vRateOk(s) === false],
  ['ح: إسقاط pace-release إلى allowBack=false (سحب للخلف ممنوع عند الخروج)',
    src.replace("setAudioTime('pace-release', audioPos(), true)", "setAudioTime('pace-release', audioPos(), false)"),
    (s) => backOk(s) === false],
  ['ط: إزالة تصفير مؤقّت الخروج من stopWatch', src.replace('    if (w.paceTimer) clearTimeout(w.paceTimer);\n', ''),
    (s) => !/if \(w\.paceTimer\) clearTimeout\(w\.paceTimer\);/.test(bodyOf(extractBlock(s, 'function stopWatch(')))],
  ['ي: استئناف الصوت في paceExit بلا شرط (play ثم pause فوراً)', src.replace(
    "      if (video.paused || w.stalled) {\n        trace('pace-exit', `${why || 'end'} ${video.paused ? 'paused' : 'stalled'}`);\n        return;\n      }\n", ''),
    (s) => exitNoResume.test(bodyOf(extractBlock(s, 'const paceExit = (why) =>'))) === false],
  ['ن٢: إسقاط شرط التجمّد وحده (استئناف على صورة مجمّدة ⇒ كلمة مكررة لاحقاً)',
    src.replace('if (video.paused || w.stalled) {', 'if (video.paused) {'),
    (s) => exitNoResume.test(bodyOf(extractBlock(s, 'const paceExit = (why) =>'))) === false],
  ['ع٢: إزالة حراسة kickAudio أثناء التسريع (استئناف الصوت على صورة مسرَّعة)',
    src.replace("      if (w.pace && w.paceTimer) { trace('kick-skip', 'pace'); return; }\n", ''),
    (s) => !/if \(w\.pace && w\.paceTimer\) \{ trace\('kick-skip', 'pace'\); return; \}/.test(bodyOf(extractBlock(s, 'const kickAudio = () =>')))],
  ['ك: إسقاط تمايز selfRate في ratechange (فيُفرض 1× داخل الفجوة)',
    src.replace("if (w.selfRate && Math.abs(video.playbackRate - w.selfRate) < 0.05) { trace('rate', 'ours'); return; }\n      ", ''),
    (s) => !/if \(w\.selfRate && Math\.abs\(video\.playbackRate - w\.selfRate\) < 0\.05\)/.test(bodyOf(extractBlock(s, "on(video, 'ratechange', () =>")))],
  ['ل٢: إلغاء إصدار pace-plan عند تغيّر القرار فقط (ضجيج الأثر)', src.replace('      if (key !== pacePlanKey) {', '      if (true) {'),
    (s) => !/\n      if \(key !== pacePlanKey\) \{/.test(bodyOf(extractBlock(s, 'const pacePlan = (gapStart, gapEnd) =>')))],
];
for (const [label, mutant, trips] of paceMuts) {
  ok(`مُفسَد ${label}`, mutant !== src);
  ok('  والحارس يسقط عليه', mutant !== src && trips(mutant) === true);
}

console.log('\n=== ٢٦) حظر بناء المعرّفات ديناميكياً: وصول محسوب · eval · تركيب أسماء (ثقب Z1) ===');
// الثقب المُقاس في هذه النسخة: `void globalThis[["plan","Gap"].join("")]; void globalThis[["PACE","CFG"].join("_")];`
// داخل gapTick يشير إلى planGap وPACE_CFG بلا أن يظهر أيٌّ منهما نصّاً واحداً — فتمرّ كل
// فحوص العدّ النصّي القائمة (`planGap(` = 2 و`PACE_CFG` = 2) ويبقى الحارس أخضر.
// العلاج ليس عدّاً آخر بل حظر **طريقة البناء** نفسها في الملف المشحون كلّه: لا وصول محسوب
// إلى الكائن العام، ولا eval ولا مُنشئ دوال، ولا مصفوفة حرفية تُبنى بها تسمية، ولا تجزئة
// نصّ حرفي (`"hl." + "skipgaps"` — وهي طريقة قراءة الخيار المحذوف نفسها)، ولا معرّف حسّاس مقتبس.
// (الحارس نفسه غير مشمول بالحظر: يبني دواله النقية من نصّ الملف بـnew Function كما كان.)
const SENSITIVE_NAMES = ['planGap', 'PACE_CFG'];
const GLOBAL_ALIASES = ['globalThis', 'window', 'self', 'global'];
/** يُفرّغ التعليقات والنصوص الحرفية **بمسافات** فيحفظ الطول والإزاحات (فلا يُزيح نصّاً).
 *  حدّه المعروف: لا يميّز النصّ النمطي (regex) — وفي المحروس ثلاثة نصوص نمطية (أسطر ٥٢–٥٦)
 *  بلا محرف اقتباس وبلا `//`، فالتجريد سليم ويُقاس صراحةً بمطابقة الطول أدناه. */
function stripLiterals(text) {
  let out = '';
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    const d = text[i + 1];
    if (c === '/' && d === '/') { while (i < text.length && text[i] !== '\n') { out += ' '; i++; } continue; }
    if (c === '/' && d === '*') {
      out += '  ';
      i += 2;
      while (i < text.length && !(text[i] === '*' && text[i + 1] === '/')) { out += text[i] === '\n' ? '\n' : ' '; i++; }
      if (i < text.length) { out += '  '; i += 2; }
      continue;
    }
    if (c === "'" || c === '"' || c === '`') {
      const q = c;
      out += ' ';
      i++;
      while (i < text.length && text[i] !== q) {
        if (text[i] === '\\') { out += ' '; i++; if (i < text.length) { out += text[i] === '\n' ? '\n' : ' '; i++; } continue; }
        out += text[i] === '\n' ? '\n' : ' '; i++;
      }
      if (i < text.length) { out += ' '; i++; }
      continue;
    }
    out += c;
    i++;
  }
  return out;
}
/** كواشف البناء الديناميكي — تُستعمل للفحص على الملف المشحون ولإسقاط المُفسَدات معاً. */
const dynScan = (text) => {
  const txt = stripLiterals(text);
  const out = { len: txt.length, bracket: [], ctor: 0, joinBuild: 0, frag: [], quoted: [] };
  for (const alias of GLOBAL_ALIASES) {
    const re = new RegExp('\\b' + alias + '\\s*\\[', 'g');
    let m;
    while ((m = re.exec(txt)) !== null) out.bracket.push(alias + '[');
  }
  out.ctor = (txt.match(/\beval\s*\(|\bnew\s+Function\s*\(|\bFunction\s*\(/g) || []).length;
  out.joinBuild = (txt.match(/\]\s*\.join\s*\(/g) || []).length;
  out.frag = text.match(/['"][^'"\n]{0,60}['"]\s*\+\s*['"][^'"\n]{0,60}['"]/g) || [];
  for (const n of SENSITIVE_NAMES) if (new RegExp('[\'"`]' + n + '[\'"`]').test(text)) out.quoted.push(n);
  return out;
};
const dyn = dynScan(src);
ok(`مانع التعليقات والنصوص يحفظ الإزاحة (${dyn.len} = ${src.length})`, dyn.len === src.length);
ok(`لا وصول محسوب إلى الكائن العام: globalThis[ · window[ · self[ · global[ (وجد ${dyn.bracket.length})`,
  dyn.bracket.length === 0, dyn.bracket.join(' · '));
ok(`لا eval ولا مُنشئ دوال في الملف المشحون: eval( · new Function( · Function( (وجد ${dyn.ctor})`, dyn.ctor === 0);
ok(`لا تركيب اسم بمصفوفة حرفية: ].join( (وجد ${dyn.joinBuild})`, dyn.joinBuild === 0);
ok(`لا تجزئة نصّ حرفي: نصّ + نصّ (وجد ${dyn.frag.length})`, dyn.frag.length === 0, dyn.frag.join(' · '));
ok(`المعرّفات الحسّاسة لا تظهر مقتبسة (${SENSITIVE_NAMES.join(' · ')}) — وجد ${dyn.quoted.length}`,
  dyn.quoted.length === 0, dyn.quoted.join(' · '));
const dynFell = (text) => {
  const d = dynScan(text);
  const bad = [];
  if (d.bracket.length) bad.push('وصول محسوب: ' + d.bracket.join(','));
  if (d.ctor) bad.push('eval/مُنشئ دوال');
  if (d.joinBuild) bad.push('تركيب اسم بـ].join(');
  if (d.frag.length) bad.push('تجزئة نصّ حرفي');
  if (d.quoted.length) bad.push('معرّف حسّاس مقتبس: ' + d.quoted.join(','));
  return bad;
};
const dynMuts = [
  ['ز١: إشارة محسوبة إلى planGap/PACE_CFG (مُفسَد Z1 نفسه)',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      void globalThis[["plan","Gap"].join("")]; void globalThis[["PACE","CFG"].join("_")];\n')],
  ['ز٢: وصول محسوب بمفتاح حرفي كامل window["planGap"]',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      void window["planGap"];\n')],
  ['ز٣: مُنشئ دوال eval',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      eval("void 0");\n')],
  ['ز٤: تركيب اسم بـ[].join بلا كائن عام',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      const k = ["pace","Plan"].join("");\n')],
  ['ز٥: تجزئة نصّ لبناء مفتاح تخزين',
    src.replace('const PACE_CFG = {', 'const _legacy = localStorage.getItem("hl." + "skipgaps");\nconst PACE_CFG = {')],
];
for (const [label, mutant] of dynMuts) {
  const fell = mutant !== src ? dynFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٢٧) قائمة بيضاء لمفاتيح التخزين: hl.synclog وحده (ثقب X1) ===');
// الثقب المُقاس: `localStorage.getItem("hl." + "skipgaps")` يقرأ خيار المستخدم المحذوف بلا أن
// يظهر `hl.skipgaps` نصّاً، فلا يراه فحص §١٥ (ولا أي فحص قائم). العلاج: كل نداء تخزين في الملف
// المشحون مفتاحه الأول **نصّ حرفي** في المجموعة المسموحة — وهي `hl.synclog` وحدها (خطوة ٦
// أزالت مفتاح الخيار كلياً). والمقيس في الملف الآن: **نداء واحد فقط** (سطر ٦٤١) بمفتاح
// `hl.synclog`، فيُثبَّت العدد أيضاً، ويُمنع تمرير localStorage إلى اسم آخر أو الوصول المحسوب.
const LS_KEY_ALLOWED = ["'hl.synclog'", '"hl.synclog"'];
const LS_METHODS = ['getItem', 'setItem', 'removeItem'];
/** الوسيط الأول لنداء يبدأ عند `(` بفهرسه — يوازن الأقواس ويتخطّى النصوص الحرفية. */
function firstArgAt(text, open) {
  let depth = 0;
  for (let j = open; j < text.length; j++) {
    const c = text[j];
    if (c === "'" || c === '"' || c === '`') {
      const q = c;
      j++;
      while (j < text.length && text[j] !== q) { if (text[j] === '\\') j++; j++; }
      continue;
    }
    if (c === '(' || c === '[' || c === '{') depth++;
    else if (c === ')' || c === ']' || c === '}') { depth--; if (depth === 0) return text.slice(open + 1, j).trim(); }
    else if (c === ',' && depth === 1) return text.slice(open + 1, j).trim();
  }
  return null;
}
const lsScan = (text) => {
  const calls = [];
  const re = /localStorage\s*\.\s*(getItem|setItem|removeItem)\s*\(/g;
  let m;
  while ((m = re.exec(text)) !== null) {
    calls.push({ method: m[1], arg: firstArgAt(text, m.index + m[0].length - 1), line: text.slice(0, m.index).split('\n').length });
  }
  const txt = stripLiterals(text);
  return {
    calls,
    // ظهور localStorage لا يتبعه أحد الأساليب الثلاثة = تمرير أو إسناد إلى اسم آخر.
    alias: (txt.match(/localStorage(?!\s*\.\s*(?:getItem|setItem|removeItem)\s*\()/g) || []).length,
    bracket: (txt.match(/localStorage\s*\[/g) || []).length,
  };
};
const ls = lsScan(src);
ok(`كل نداءات التخزين (${ls.calls.length}) مفتاحها الأول نصّ حرفي في المجموعة المسموحة {hl.synclog}`,
  ls.calls.length > 0 && ls.calls.every((c) => LS_METHODS.includes(c.method) && LS_KEY_ALLOWED.includes(c.arg)),
  ls.calls.map((c) => `سطر ${c.line}: ${c.method}(${c.arg})`).join(' · '));
ok(`وعدد نداءات التخزين = 1 بالضبط كما في الملف الآن (وجد ${ls.calls.length})`, ls.calls.length === 1);
ok(`وlocalStorage لا يُمرَّر ولا يُسنَد إلى اسم آخر (كل ظهور نداءً مباشراً) — وجد ${ls.alias}`, ls.alias === 0);
ok(`ولا وصول محسوب إلى localStorage (localStorage[…] بمفتاح حرفي أو متغيّر) — وجد ${ls.bracket}`, ls.bracket === 0);
const lsFell = (text) => {
  const l = lsScan(text);
  const bad = [];
  if (!l.calls.length) bad.push('لا نداء تخزين');
  if (l.calls.some((c) => !LS_METHODS.includes(c.method) || !LS_KEY_ALLOWED.includes(c.arg))) bad.push('مفتاح/أسلوب خارج القائمة البيضاء');
  if (l.calls.length !== 1) bad.push(`عدد النداءات=${l.calls.length}`);
  if (l.alias) bad.push('إسناد/تمرير localStorage');
  if (l.bracket) bad.push('وصول محسوب localStorage[');
  return bad;
};
const lsMuts = [
  ['ح١: قراءة الخيار بصيغة مجزّأة (مُفسَد X1 نفسه)',
    src.replace('const PACE_CFG = {', 'const _legacy = localStorage.getItem("hl." + "skipgaps");\nconst PACE_CFG = {')],
  ['ح٢: مفتاح تخزين آخر غير مجزّأ (hl.pacerate)',
    src.replace("localStorage.getItem('hl.synclog')", "localStorage.getItem('hl.pacerate')")],
  ['ح٣: إسناد localStorage إلى اسم آخر ثم النداء منه',
    src.replace("const slog = (() => { try { return localStorage.getItem('hl.synclog') === '1'; } catch { return false; } })();",
      "const _ls = localStorage;\n  const slog = (() => { try { return _ls.getItem('hl.synclog') === '1'; } catch { return false; } })();")],
  ['ح٤: وصول محسوب بمفتاح متغيّر localStorage[_k]',
    src.replace("localStorage.getItem('hl.synclog')", 'localStorage[_k]')],
];
for (const [label, mutant] of lsMuts) {
  const fell = mutant !== src ? lsFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٢٨) مسار المزامنة مُثبَّت: قائمة بيضاء للخروج المبكر والدوال (ثقبا Y1 · Y4) ===');
// الثقبان المقاسان: (Y1) `const BAN_GAP_SKIP = false; if (BAN_GAP_SKIP) return;` يعيد باب
// الخيار المحذوف بكود ميت يمرّ؛ و(Y4) `function optedIntoSkip() { return true; }` تُنادى في
// شرط فيصير جزء من السلوك مبنياً على دالة ثابتة. العلاج ثلاث طبقات:
//   (١) قائمة بيضاء **نصّية** لصيغ الخروج المبكر في الكتل الثلاث (gapTick · armGapJump ·
//       نبضة الانحراف) — مُستخرجة من الملف الآن ومُسجَّلة أدناه حرفياً بترتيبها، فأي شرط
//       جديد ولو كان كاذباً دائماً يُسقط الفحص حتى يُضاف وعياً.
//   (٢) النبضة **قبل فرع held-release** تحديداً (الموضع الذي يقرّر إطلاق الصوت أو احتجازه)
//       مُثبَّتة بقائمتها، ومعه فحص أن الفرع نفسه قائم وإلا فالقائمة بلا مرساة.
//   (٣) كل دالة جسمها `return true;`/`return false;` وحدها لا تُنادى داخل مسار المزامنة،
//       ولا وجود لها في الملف المشحون أصلاً — كشف مستقلّ عن صيغة النداء (تعريف مسمّى أو
//       سهم مختصر) وعن موضعه (شرط خروج أو غيره)، فلا تنجو دالة ثابتة من إعادة الخيار.
// ويُضاف رابع احتياطي: قائمة بيضاء للنداءات الحرّة داخل الكتل الثلاث — أي نداء جديد يظهر
// فيها (setInterval مثلاً) يُسقط الفحص، فلا يُضاف سلوك دوري في مسار المزامنة بلا وعي.
const WANT_RETURNS = {
  gapTick: [
    'if (!WATCH || video.paused) return;',
    'if (w.swState === ) return;',
    'if (w.pace && w.paceTimer) return;',
    'return;',
    'if (pace) { paceEnter(pace.boundary, pace.landing, pace.rate); return; }',
    'if (!(Math.abs(target - now) > 0.15)) return;',
  ],
  armGapJump: [
    'if (w.swState === ) return;',
    'return;',
    'if (!WATCH || video.paused) return;',
    'if (isGap(now, kept)) { gapTick(); return; }',
    'if (boundary === null) return;',
    'if (!(dt >= 0) || dt > 1500) return;',
  ],
  drift: [
    'if (!WATCH) return;',
    'if (w.swState === ) return;',
    'if (w.pace) return;',
    'if (audio.paused) return;',
    'if (Date.now() - (w.selfSeek || 0) < SELF_SEEK_MS) return;',
    'if (isGap(video.currentTime || 0, kept)) return;',
    'if (w.stalled) return;',
  ],
  driftBeforeHeld: [
    'if (!WATCH) return;',
    'if (w.swState === ) return;',
    'if (w.pace) return;',
  ],
  // ج-٣-تحوّل (0.3.0): كتلة آلة المواضع غير المفلترة — نبضة 250ms تنفّذ القرار
  // النقي (switchDecide) وتسجّل كل انتقال في السجل المرئي. خروجها المبكر واحد،
  // وباقي بوّابتها سلسلة if/else-if بلا return — تثبت نصّاً كأي كتلة مزامنة.
  machineTick: [
    'if (!WATCH || !w.firstRun || !inc) return;',
  ],
};
const RETURN_BLOCK_LABEL = { gapTick: 'gapTick', armGapJump: 'armGapJump', drift: 'نبضة الانحراف', driftBeforeHeld: 'النبضة قبل فرع held-release', machineTick: 'آلة ج-٣-تحوّل' };
// ج-٣-تحوّل: نداءات كتلة الآلة تُدرج وعياً — القرار النقي (switchDecide) والجاهزية
// (bufferedCovers) وطبقة الانتقال (overlayForPosition/removeOverlay) وقناة السجل
// (hlLog/fill/t) والتشغيل المحصون (playMedia) مع الباقي القائم.
const WANT_SYNC_CALLEES = ['audioPos', 'bufferedCovers', 'clearTimeout', 'fill', 'gapTick', 'hlLog', 'isGap', 'nextGapStart', 'overlayEval', 'overlayForPosition', 'paceEnter', 'paceExit', 'pacePlan', 'playMedia', 'rawAudioPos', 'reanchorAudio', 'removeOverlay', 'setAudioTime', 'setTimeout', 'setWatchBtn', 'skipVideoGaps', 'switchDecide', 't', 'toast', 'trace']; // overlayEval: ج-٢ (0.3.0) — نبضة إزالة الطبقة داخل الانحراف · كتلة الآلة: ج-٣-تحوّل (0.3.0) — والتوست إعلامُ انتقال التبديل · إ2: setWatchBtn لإعادة الزرّ عند الفجوة أو التبديل التلقائي · إ4: rawAudioPos لمطابقة bufferedCovers على المسارين بلا تقليص مدّة يربك returnDecide
const RESERVED_WORDS = new Set(['if', 'for', 'while', 'switch', 'catch', 'return', 'typeof', 'function', 'new', 'do', 'else', 'in', 'of', 'await', 'yield', 'void', 'delete', 'instanceof', 'case', 'super', 'this']);
const SYNC_PATH_OPENERS = [
  'const gapTick = (boundary, landing) =>', 'const armGapJump = () =>', 'w.drift = setInterval(',
  'const paceEnter = (boundary, landing, rate) =>', 'const paceExit = (why) =>', 'const pacePlan = (gapStart, gapEnd) =>',
  'const paceReject = () =>', 'const stallRelease = () =>', 'const stallHold = () =>', 'const kickAudio = () =>',
  'const setAudioTime = (site, want, allowBack) =>',
];
const SYNC_BLOCK_OPENER = { gapTick: 'const gapTick = (boundary, landing) =>', armGapJump: 'const armGapJump = () =>', drift: 'w.drift = setInterval(', paceExit: 'const paceExit = (why) =>', paceEnter: 'const paceEnter = (boundary, landing, rate) =>', machineTick: 'const machineTick = () =>' };
/** كتل مسار المزامنة من نصّ (يُجرَّد داخلها؛ الإزاحات محفوظة فيبقى extractBlock صالحاً). */
const syncBlocks = (text) => {
  const txt = stripLiterals(text);
  const g = extractBlock(txt, SYNC_BLOCK_OPENER.gapTick);
  const a = extractBlock(txt, SYNC_BLOCK_OPENER.armGapJump);
  const d = extractBlock(txt, SYNC_BLOCK_OPENER.drift);
  const driftBody = d ? d.body : null;
  const mch = extractBlock(txt, SYNC_BLOCK_OPENER.machineTick);
  return {
    gapTick: g ? g.body : null,
    armGapJump: a ? a.body : null,
    drift: driftBody,
    driftBeforeHeld: driftBody ? driftBody.slice(0, driftBody.indexOf('if (w.held && !video.paused) {')) : null,
    machineTick: mch ? mch.body : null,
  };
};
/** صيغ الخروج المبكر نصّاً: كل سطر يحمل `return` بصيغته المطبَّعة (مسافات مطبَّعة). */
const returnForms = (bodyText) => bodyText == null ? null : bodyText.split('\n')
  .map((l) => l.trim().replace(/\s+/g, ' '))
  .filter((l) => /(^|[^.\w$])return\b/.test(l));
const sameList = (a, b) => !!a && a.length === b.length && a.every((v, i) => v === b[i]);
const listDiff = (got, want) => {
  if (!got) return ['تعذّر الاستخراج'];
  return [...got.filter((v) => !want.includes(v)).map((v) => 'زائد: ' + v),
    ...want.filter((v) => !got.includes(v)).map((v) => 'ناقص: ' + v)];
};
const blocks = syncBlocks(src);
ok('فرع held-release قائم في النبضة (مرساة قائمة النبضة البيضاء)',
  !!blocks.drift && blocks.drift.includes('if (w.held && !video.paused) {'));
for (const key of Object.keys(WANT_RETURNS)) {
  const got = returnForms(blocks[key]);
  ok(`خروج ${RETURN_BLOCK_LABEL[key]} المبكر = الصيغ المعروفة حصراً (${WANT_RETURNS[key].length})`,
    sameList(got, WANT_RETURNS[key]), listDiff(got, WANT_RETURNS[key]).join(' · '));
}
// وشروط كل كتلة **كلها** مُثبَّتة نصّاً كذلك (لا الخروج المبكر وحده): بوّابة كاذبة بلا `return`
// تعدّل حالة داخل الكتلة (مثل `if ([1].every(() => false)) { w.pace = null; }`) أو بوّابة
// ثابتة عبر نداء عضو (`w.opt = () => true` ثم `if (w.opt())`) تُفلت من قائمة الخروج ومن
// قائمة النداءات الحرّة معاً — قِيست الإفلاتان فعلاً قبل إضافة هذه القائمة. والاستخراج من
// النصّ **الخام** بحجب مواضع التعليقات فقط، فتبقى النصوص الحرفية داخل الشرط ('number')؛
// ولهذا يُفحص أيضاً ألّا تعليقَ داخل شرط محروس (وإلا دخل نصّه في القائمة بلا وعي).
const WANT_CONDITIONS = {
  gapTick: [
    '!WATCH || video.paused',
    "w.swState === 'unfiltered'",
    'w.pace && w.paceTimer',
    "typeof boundary === 'number' && typeof landing === 'number' && now >= boundary - 0.12",
    'now < boundary',
    'w.gapTimer',
    'now < landing',
    'isGap(now, kept)',
    'land > now',
    'pace',
    'target === null',
    '!(Math.abs(target - now) > 0.15)',
    'w.held',
  ],
  armGapJump: [
    "w.swState === 'unfiltered'",
    'w.pace && w.paceTimer',
    '!isGap(at, kept) || at >= w.pace.landing',
    'w.gapTimer',
    '!WATCH || video.paused',
    'isGap(now, kept)',
    'boundary === null',
    '!(dt >= 0) || dt > 1500',
  ],
  drift: [
    '!WATCH',
    "w.swState === 'unfiltered'",
    'inc && !w.firstRun', // ج-٢ (0.3.0) + ج-٣-تحوّل: نبضة الطبقة لجلسات الخريطة وحدها — أول المعالجة لطبقتها الآلة
    "w.swState !== 'unfiltered' && video.muted === false", // ج-٣-تحوّل (§٢-2): تثبيت الكتم معلَّق في حالة بلا فلترة
    'w.pace',
    'w.held && !video.paused',
    "audio.paused && !video.paused && !w.held && !w.stalled && !w.pace && w.swState === 'filtered' && inc && typeof inc.recoverPlayback === 'function'",
    'audio.paused',
    'Date.now() - (w.selfSeek || 0) < SELF_SEEK_MS',
    'isGap(video.currentTime || 0, kept)',
    'w.stalled',
    'lead > 0.35',
    'confirmed',
    'lead < -0.35',
  ],
  // ج-٣-تحوّل (0.3.0): شروط كتلة الآلة كلها نصّاً — بوّابة القرار النقي ثم
  // سلسلة if/else-if على الفعل، وبوّابتا التشغيل المحصون، وبوّابة إكراه الافتراضي.
  machineTick: [
    '!WATCH || !w.firstRun || !inc',
    "d.action === 'pause'",
    '!video.paused',
    'wasUnfiltered',
    '!diskReady',
    'diskReady && inc.seekServe',
    "d.action === 'resume'",
    '!w.swUserPause && video.paused',
    "d.action === 'switch'",
    '!video.paused',
    "d.action === 'none' && w.swState === 'paused'",
    'diskReady',
    'diskReady && inc.seekServe',
    '!video.paused',
  ],
};
const parenEndAt = (text, open) => {
  let depth = 0;
  for (let j = open; j < text.length; j++) {
    if (text[j] === '(') depth++;
    else if (text[j] === ')') { depth--; if (depth === 0) return j; }
  }
  return -1;
};
/** شروط `if (…)`/`else if (…)` نصّاً: من الخام، والمواضع تُقاس على النصّ المجرَّد (نفس الإزاحات). */
const conditionForms = (rawBody, maskBody) => {
  if (rawBody == null || maskBody == null) return null;
  const out = [];
  const re = /(?:^|[^\w$.])if\s*\(/g;
  let m;
  while ((m = re.exec(rawBody)) !== null) {
    const iAt = m.index + m[0].indexOf('if');
    if (maskBody.slice(iAt, iAt + 2) !== 'if') continue;   // `if` داخل تعليق أو نصّ حرفي
    const open = m.index + m[0].length - 1;
    const end = parenEndAt(maskBody, open);
    if (end < 0) continue;
    out.push(rawBody.slice(open + 1, end).trim().replace(/\s+/g, ' '));
  }
  return out;
};
const conditionsOf = (text, key) => {
  const raw = extractBlock(text, SYNC_BLOCK_OPENER[key]);
  const mask = extractBlock(stripLiterals(text), SYNC_BLOCK_OPENER[key]);
  return raw && mask ? conditionForms(raw.body, mask.body) : null;
};
for (const key of Object.keys(WANT_CONDITIONS)) {
  const got = conditionsOf(src, key);
  ok(`شروط ${RETURN_BLOCK_LABEL[key]} = المعروفة حصراً (${WANT_CONDITIONS[key].length})`,
    sameList(got, WANT_CONDITIONS[key]), listDiff(got, WANT_CONDITIONS[key]).join(' · '));
}
ok('ولا تعليق داخل أي شرط محروس (فالقائمة تُقرأ من النصّ الخام)',
  Object.keys(WANT_CONDITIONS).every((key) => (conditionsOf(src, key) || []).every((c) => !c.includes('//') && !c.includes('/*'))));
/** دوال جسمها ثابت: `function f() { return true; }` أو `const f = () => false;` */
const constReturners = (text) => {
  const txt = stripLiterals(text);
  const found = [];
  const add = (name, body) => {
    const b = body.replace(/\s+/g, ' ').trim();
    if (/^return (true|false);$/.test(b) || /^(true|false);?$/.test(b)) found.push(name);
  };
  let m;
  const reFn = /function\s+([A-Za-z_$][\w$]*)\s*\([^)]*\)\s*\{/g;
  while ((m = reFn.exec(txt)) !== null) {
    const end = braceEnd(txt, reFn.lastIndex - 1);
    if (end > 0) add(m[1], txt.slice(reFn.lastIndex, end));
  }
  const reArrow = /(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>/g;
  while ((m = reArrow.exec(txt)) !== null) {
    const at = reArrow.lastIndex;
    if (txt[at] === '{') { const end = braceEnd(txt, at); if (end > 0) add(m[1], txt.slice(at + 1, end)); }
    else { const semi = txt.indexOf(';', at); if (semi > 0) add(m[1], txt.slice(at, semi)); }
  }
  return found;
};
const syncPathText = (text) => {
  const txt = stripLiterals(text);
  return SYNC_PATH_OPENERS.map((o) => { const b = extractBlock(txt, o); return b ? b.body : ''; }).join('\n');
};
const calledIn = (name, text) => new RegExp('(?<![\\w$.])' + name + '\\s*\\(').test(text);
const crAll = constReturners(src);
const crInSync = crAll.filter((n) => calledIn(n, syncPathText(src)));
ok(`لا دالة ثابتة الإرجاع (return true/false وحدها) تُنادى داخل مسار المزامنة (في المسار ${crInSync.length})`,
  crInSync.length === 0, crInSync.join(' · '));
ok(`ولا دالة ثابتة الإرجاع في الملف المشحون أصلاً (المقيس الآن: ${crAll.length})`, crAll.length === 0, crAll.join(' · '));
const syncCallees = (text) => {
  const b = syncBlocks(text);
  const body = [b.gapTick, b.armGapJump, b.drift, b.machineTick].join('\n');
  const out = new Set();
  const re = /(?<![\w$.])([A-Za-z_$][\w$]*)\s*\(/g;
  let m;
  while ((m = re.exec(body)) !== null) if (!RESERVED_WORDS.has(m[1])) out.add(m[1]);
  return [...out].sort();
};
const gotCallees = syncCallees(src);
ok(`نداءات الكتل الثلاث محصورة في المعروفة (${WANT_SYNC_CALLEES.length} — وجد ${gotCallees.length})`,
  gotCallees.join('|') === [...WANT_SYNC_CALLEES].sort().join('|'),
  `زائد: ${gotCallees.filter((n) => !WANT_SYNC_CALLEES.includes(n)).join(',') || 'لا شيء'} · ناقص: ${WANT_SYNC_CALLEES.filter((n) => !gotCallees.includes(n)).join(',') || 'لا شيء'}`);
const syncFell = (text) => {
  const bad = [];
  const b = syncBlocks(text);
  for (const key of Object.keys(WANT_RETURNS)) if (!sameList(returnForms(b[key]), WANT_RETURNS[key])) bad.push('خروج ' + key + ' المبكر');
  for (const key of Object.keys(WANT_CONDITIONS)) if (!sameList(conditionsOf(text, key), WANT_CONDITIONS[key])) bad.push('شروط ' + key);
  const cr = constReturners(text);
  if (cr.length) bad.push('دالة ثابتة الإرجاع: ' + cr.join(','));
  const extra = syncCallees(text).filter((n) => !WANT_SYNC_CALLEES.includes(n));
  if (extra.length) bad.push('نداء جديد: ' + extra.join(','));
  return bad;
};
const syncMuts = [
  ['ط١: كود ميت يعيد الخيار (مُفسَد Y1 نفسه)',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      const BAN_GAP_SKIP = false; if (BAN_GAP_SKIP) return;\n')],
  ['ط٢: دالة ثابتة تُعيد true تُنادى في المسار (مُفسَد Y4 نفسه)',
    src.replace('const gapTick = (boundary, landing) => {\n', 'function optedIntoSkip() { return true; }\n    const gapTick = (boundary, landing) => {\n      if (optedIntoSkip()) { /* x */ }\n')],
  ['ط٣: الصيغة السهمية المختصرة const optedIntoSkip = () => true',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const optedIntoSkip = () => true;\n    const gapTick = (boundary, landing) => {\n      if (optedIntoSkip()) { w.pendingLead = null; }\n')],
  ['ط٤: شرط خروج جديد كاذب دائماً في النبضة قبل فرع held-release',
    src.replace('if (w.held && !video.paused) {', 'const HOLD_OFF = 1 > 2;\n      if (HOLD_OFF) return;\n      if (w.held && !video.paused) {')],
  ['ط٥: خروج مبكر جديد داخل armGapJump',
    src.replace('if (isGap(now, kept)) { gapTick(); return; }', 'if (w.muteSync) return;\n      if (isGap(now, kept)) { gapTick(); return; }')],
  ['ط٦: نداء دوري جديد داخل gapTick (setInterval)',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      setInterval(() => {}, 5000);\n')],
  ['ط٧: بوّابة كاذبة بلا خروج تعدّل حالة (شرط جديد [1].every(() => false))',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      if ([1].every(() => false)) { w.pace = null; }\n')],
  ['ط٨: بوّابة ثابتة عبر نداء عضو (w.opt = () => true ثم if (w.opt()))',
    src.replace('const gapTick = (boundary, landing) => {\n', 'w.opt = () => true;\n    const gapTick = (boundary, landing) => {\n      if (w.opt()) { w.pendingLead = null; }\n')],
];
for (const [label, mutant] of syncMuts) {
  const fell = mutant !== src ? syncFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٢٩) planGap: معدّلات كسرية حقيقية لا أرقام «جميلة» (ثقب P1) ===');
// الثقب المُقاس: `+rate.toFixed(2)` ⟶ `+rate.toFixed(1)` يمرّ، لأن كل حالات §١٦ وشبكته فيها
// معدّلات «جميلة» (أعشار صحيحة: 1.2 · 2.4 · 3.0) فالتقريب إلى منزلة واحدة لا يُظهر فرقاً.
// العلاج حالات بمعدّل كسري حقيقي: 2.35 ⟶ 2.35 بالضبط (وtoFixed(1) يعطي 2.4) و1.24 ⟶ 1.24،
// مع شبكة قيم بثلاث منازل تُطابَق بالصيغة المعلنة نفسها لا بقيمة مكتوبة بيدي، مع حدّ maxDwell
// تماماً (4.5 ÷ 3 = 1.5 ⇒ تسريع لا قطع، فالشرط `>` لا `>=`).
const FRAC_CASES = [
  ['معدّل كسري: gap 2.35s محفوظ 1/1 ⇒ speed 2.35 بالضبط (toFixed(1) يعطي 2.4)', 2.35, 1, 1],
  ['معدّل كسري أصغر: gap 1.24s محفوظ 1/1 ⇒ speed 1.24 بالضبط (toFixed(1) يعطي 1.2)', 1.24, 1, 1],
];
for (const [label, gap, keptBefore, keptAfter] of FRAC_CASES) {
  const got = planGap({ gap, keptBefore, keptAfter }, shippedCfg);
  ok(label, !!got && got.mode === 'speed' && got.rate === gap, `أعاد ${fmt(got)} والمتوقَّع speed ${gap}`);
}
const FRAC_GAPS = [1.001, 1.234, 1.999, 2.347, 2.913, 3.456, 4.001, 4.499, 4.5];
const fracRateOf = (f, cfg, g) => { const r = f({ gap: g, keptBefore: 0, keptAfter: 0 }, cfg); return r && r.mode === 'speed' ? r.rate : null; };
const fracWrong = (f, cfg) => FRAC_GAPS.filter((g) => fracRateOf(f, cfg, g) !== +Math.min(cfg.rate, Math.max(1.2, g / cfg.targetDwell)).toFixed(2));
ok(`شبكة كسرية (${FRAC_GAPS.length} قيمة بثلاث منازل): rate = +min(rate, max(1.2, gap/targetDwell)).toFixed(2) بالضبط`,
  fracWrong(planGap, shippedCfg).length === 0, `خالفت: ${fracWrong(planGap, shippedCfg).join(' · ')}`);
ok('وحدّ maxDwell تماماً (4.5s ÷ 3 = 1.5) تسريع لا قطع — الشرط > لا >=',
  fracRateOf(planGap, shippedCfg, 4.5) === 3, `أعاد rate=${fracRateOf(planGap, shippedCfg, 4.5)}`);
const planFracFell = (text) => {
  const f = buildPlanGap(text);
  const cfg = cfgOf(text);
  if (!f || !cfg) return ['تعذّر بناء planGap'];
  const bad = [];
  for (const [label, gap, before, after] of FRAC_CASES) {
    const r = f({ gap, keptBefore: before, keptAfter: after }, cfg);
    if (!r || r.mode !== 'speed' || r.rate !== gap) bad.push(label.slice(0, 22));
  }
  const wrong = fracWrong(f, cfg);
  if (wrong.length) bad.push('الشبكة الكسرية: ' + wrong.join(','));
  if (fracRateOf(f, cfg, 4.5) !== 3) bad.push('حدّ maxDwell تماماً');
  return bad;
};
const planFracMuts = [
  ['ي١: toFixed(2) ⟶ toFixed(1) (مُفسَد P1 نفسه)',
    src.replace("return { mode: 'speed', rate: +rate.toFixed(2) };", "return { mode: 'speed', rate: +rate.toFixed(1) };")],
  ['ي٢: toFixed(2) ⟶ toFixed(3)', src.replace('+rate.toFixed(2)', '+rate.toFixed(3)')],
  ['ي٣: تقريب إلى عدد صحيح Math.round(rate)', src.replace('+rate.toFixed(2)', 'Math.round(rate)')],
  ['ي٤: حدّ maxDwell بـ>= بدل > (فجوة 4.5s تُقطع)', src.replace('if (gap / rate > cfg.maxDwell)', 'if (gap / rate >= cfg.maxDwell)')],
];
for (const [label, mutant] of planFracMuts) {
  const fell = mutant !== src ? planFracFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٠) gapStats: عتبة المدرّج وحدود smallGaps/smallestGap (ثقوب G3 · G5 · G7) ===');
// ثلاثة ثقوب مقاسة: (G3) `if (g >= 0.5)` ⟶ `g >= 0` يُدخل الفجوات الصغيرة في hist؛
// (G5) `if (!out.smallestGap || g < out.smallestGap) out.smallestGap = g;` ⟶ `out.smallestGap = g;`
// فيصير smallestGap آخر فجوة لا أصغرها (يمرّ لأن آخر فجوة في خريطة §٣ هي الأصغر)؛
// (G7) `g <= jumpThreshold` ⟶ `<` يُخرج فجوة 0.5 بالضبط من smallGaps.
// الحالات تفصل الثلاثة: آخر فجوة هي الأكبر (G5)، وفجوة دون 0.5 مع أخرى فوق العتبة (G3)،
// وفجوتان كلتاهما ≤ 0.5، وفجوة 0.5 تماماً على الحدّين (G7 + حدّ hist). ومقيس: في (أ)
// فجوة 0.7 فوق العتبة 0.5 فلا تُحتسب في smallGaps — فالعدد 1 لا 2، و(ب) تُثبت الاثنتين.
const GS_CASES = [
  ['أ) 0.35 ثم 0.7: hist [1,0,0,0,0] (الصغيرة لا تُحتسب) · smallGaps = 1 · smallSeconds ≈ 0.35 · smallestGap 0.35 · gaps = 2',
    [[0, 10], [10.35, 20], [20.7, 30]],
    (s) => JSON.stringify(s.hist) === JSON.stringify([1, 0, 0, 0, 0]) && s.smallGaps === 1 && s.gaps === 2
      && Math.abs(s.smallSeconds - 0.35) < 1e-9 && Math.abs(s.smallestGap - 0.35) < 1e-9],
  ['ب) 0.35 ثم 0.45 (كلتاهما ≤ 0.5): smallGaps = 2 · smallSeconds ≈ 0.8 · hist أصفار',
    [[0, 10], [10.35, 20], [20.45, 30]],
    (s) => s.smallGaps === 2 && Math.abs(s.smallSeconds - 0.8) < 1e-9 && JSON.stringify(s.hist) === JSON.stringify([0, 0, 0, 0, 0])],
  ['ج) آخر فجوة هي الأكبر (0.2 ثم 1.0): smallestGap = 0.2 لا 1.0 · largestGap = 1.0 · hist [0,1,0,0,0]',
    [[0, 10], [10.2, 20], [21, 30]],
    (s) => Math.abs(s.smallestGap - 0.2) < 1e-9 && Math.abs(s.largestGap - 1) < 1e-9 && JSON.stringify(s.hist) === JSON.stringify([0, 1, 0, 0, 0])],
  ['د) فجوة 0.5 تماماً: في smallGaps (1) وsmallSeconds ≈ 0.5 وفي النطاق الأول من hist',
    [[0, 10], [10.5, 20]],
    (s) => s.smallGaps === 1 && Math.abs(s.smallSeconds - 0.5) < 1e-9 && Math.abs(s.smallestGap - 0.5) < 1e-9
      && JSON.stringify(s.hist) === JSON.stringify([1, 0, 0, 0, 0])],
];
for (const [label, map, test] of GS_CASES) {
  const s = gapStats(map, 0.5);
  ok(label, test(s), `hist=${JSON.stringify(s.hist)} smallGaps=${s.smallGaps} smallSeconds=${s.smallSeconds} smallestGap=${s.smallestGap} largestGap=${s.largestGap}`);
}
const gsFell = (text) => {
  const b = extractBlock(text, 'function gapStats(');
  if (!b) return ['تعذّر استخراج gapStats'];
  let f;
  try { f = new Function(`${b.full} return gapStats;`)(); } catch { return ['تعذّر بناء gapStats']; }
  return GS_CASES.filter(([, map, test]) => { try { return !test(f(map, 0.5)); } catch { return true; } }).map(([label]) => label.slice(0, 2));
};
const gsMuts = [
  ['ك١: احتساب الفجوات دون 0.5 في المدرّج (g >= 0 — مُفسَد G3 نفسه)', src.replace('if (g >= 0.5) {', 'if (g >= 0) {')],
  ['ك٢: smallestGap يصير آخر فجوة لا أصغرها (مُفسَد G5 نفسه)',
    src.replace('if (!out.smallestGap || g < out.smallestGap) out.smallestGap = g;', 'out.smallestGap = g;')],
  ['ك٣: فجوة 0.5 تماماً تخرج من smallGaps (g < jumpThreshold — مُفسَد G7 نفسه)',
    src.replace('if (g <= jumpThreshold) { out.smallGaps++; out.smallSeconds += g; }', 'if (g < jumpThreshold) { out.smallGaps++; out.smallSeconds += g; }')],
  ['ك٤: فجوة 0.5 تماماً تخرج من المدرّج (g > 0.5)', src.replace('if (g >= 0.5) {', 'if (g > 0.5) {')],
  ['ك٥: العتبة تصير نصف المعلنة (jumpThreshold * 0.5)',
    src.replace('if (g <= jumpThreshold) { out.smallGaps++; out.smallSeconds += g; }', 'if (g <= jumpThreshold * 0.5) { out.smallGaps++; out.smallSeconds += g; }')],
];
for (const [label, mutant] of gsMuts) {
  const fell = mutant !== src ? gsFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣١) عدّ ثابت للمجدولات والمستمعين: لا مؤقّت ولا مستمع جديد (ثقب N1) ===');
// الثقب المُقاس: `setInterval(() => {}, 5000);` داخل gapTick يمرّ — سلوك دوري جديد دائم لا
// يراه أي فحص قائم. العلاج عدّ ثابت لكل مواضع الجدولة والتسجيل في الملف المشحون (بأسلوب
// «عدد كتابات موضع الصوت = 2» نفسه). والمستمعون يُعدّون على النصّ مجرَّد
// التعليقات والنصوص، فلا يُضلّل تعليقٌ يذكر on(.
//
// **العمى الثاني (مُقاس)**: العدّ كان على `setInterval( · setTimeout( · on( ·
// addEventListener(` وحدها، فمرّت **حلقتا جدولة/استماع بصيغن لا يعدّهما شيء**:
//   (ب٧) `requestAnimationFrame(() => { gapTick(); });` في startWatch — جدولة دورية
//        بلا مؤقّت، فتُشغّل مسار المزامنة خارج كل العدّ.
//   (ب٨) `video.ontimeupdate = () => { gapTick(); };` — إسناد **خاصية** معالج لا نداء
//        `addEventListener`، فلا يزيد عدّ المستمعين ويُضاف مستمع كامل بلا وعي.
// فالعدّ يُعمَّم إلى: كل دوال الجدولة المعروفة + خصائص المعالج `on<event>` (بأي عنصر)
// + خصائص المؤقّتات (`x = setInterval(…)`). وكل مجموعة تُثبَّت **بعددها الحالي**، فأي
// إضافة — ولو بصيغة جديدة — تُسقط الفحص حتى تُضاف وعياً.
const SCHED_NAMES = ['setInterval', 'setTimeout', 'requestAnimationFrame', 'setImmediate', 'queueMicrotask'];
/* **والأعداد تُرفع وعياً لا تلقائياً.** جولة x1-ext (بند ٣ و٤) أضافت — بعد قياس:
 *   · `addEventListener` 11 ⇒ 16: خمسة مستمعين، كلٌّ بداعٍ مسمّى:
 *     (١) زرّ الوضع في الشريط (`makeModeBtn`) — البند ٣ نفسه.
 *     (٢)(٣) مدخلَا الوضع في القائمة الصغيرة («أغنية»/«مقطع») — اختيار المستخدم.
 *     (٤) `document.addEventListener('click', modeCloser)` — إغلاق القائمة بنقرة
 *         خارجها (نفس نمط `menuCloser` القائم، فلا نمط جديد).
 *     (٥) `window.addEventListener('yt-page-data-updated', observeRoots)` — رصد
 *         شريط YouTube Music: قِيس حيّاً أن `yt-navigate-finish` **لا يُطلق هناك**
 *         إطلاقاً (صفر حدث في تحميل كامل وصفر في تنقّل داخلي بنقرة `.next-button`)
 *         فبلا هذا المستمع لا يُرصد تغيّر الشريط. وهو **لا يُسجّل مستمعاً جديداً في
 *         كل تغيّر**: `observeRoots` تتخطّى الجذور المرصودة سلفاً (`observedRoots`).
 *   · `setTimeout` 8 ⇒ 9: مؤقّت واحد في `toggleModeMenu` لإرجاع المستمع بعد إدراج
 *     القائمة — حرفياً نفس نمط `toggleWatchMenu` القائم (‏`setTimeout(…, 0)`).
 * وكل زيادة جديدة بعد اليوم تُسقط هذه الفحوص حتى تُضاف وعياً هنا. */
// العدّادات على قياس الشجرة الحالية (الدفعة ب): setTimeout +1 (دالة التوقيف
// sleepMs في الجلب التدريجي) · on( +1 (خطّاف طبقة الأولوية على seeking —
// **مسجَّل بعد** معالج المزامنة لأن مستخرج الكتل يأخذ أول معالج seeking
// بالحرفيّة نفسها) · addEventListener +2 (مُعين الانتظار onceEvent + زرّ الطبقة).
// الجلب التدريجي) · on( +1 (خطّاف طبقة الأولوية على seeking — **مسجَّل بعد**
// معالج المزامنة لأن  يأخذ أول معالج seeking بالحرفيّة نفسها)
// · addEventListener +2 ( + زرّ الطبقة).
const COUNT_WANT = {
  // on 11→12: ج-٣ (0.3.0) — معالج القفز الثاني على `seeking` في وضع الوحدات
  // (وعي القفز: موضع لا يغطيه المخزن ⇒ seekServe فورية من القرص).
  // setInterval 5→6 وtimerProps 6→7: ج-٣-تحوّل (0.3.0) — نبضة آلة المواضع
  // غير المفلترة كل 250ms (w.swTimer = setInterval(machineTick, 250)) — كل
  // انتقال فيها مُسجَّل في السجل المرئي والقرار نقّي مُفسَّد.
  // addEventListener 18→19: زرّ «أكمل دون فلترة» على طبقة الانتظار (§٢-2).
  // خيار أ (ClipChunkDeck): 4 مستمعات للمحطتين + مؤقت أولوية تلقائية (setTimeout) + microtask لواجهة loadedmetadata.
  setInterval: 6, setTimeout: 11, on: 12, addEventListener: 24,
  requestAnimationFrame: 0, setImmediate: 0, queueMicrotask: 1,
  propHandlers: 0, timerProps: 7,
};
const countScan = (text) => {
  const txt = stripLiterals(text);
  const noCom = stripComments(text);
  return {
    setInterval: (text.match(/setInterval\s*\(/g) || []).length,
    setTimeout: (text.match(/setTimeout\s*\(/g) || []).length,
    on: (txt.match(/(?<![\w$.])on\s*\(/g) || []).length,
    addEventListener: (txt.match(/addEventListener\s*\(/g) || []).length,
    requestAnimationFrame: (text.match(/requestAnimationFrame\s*\(/g) || []).length,
    setImmediate: (text.match(/setImmediate\s*\(/g) || []).length,
    queueMicrotask: (text.match(/queueMicrotask\s*\(/g) || []).length,
    // إسناد معالج عبر خاصية: `video.ontimeupdate = …` · `el.onclick = …` (نصّ حيّ)
    propHandlers: (noCom.match(/\.\s*on[a-z]+\s*=/g) || []).length,
    // إسناد مؤقّت إلى **خاصية** كائن: `w.gap = setInterval(…)` · `w.paceTimer = setTimeout(…)`.
    // المقصود الخاصية لا المعرّف المحلّي (`const to = setTimeout(…)` يعدّه `setTimeout(` وحده)،
    // فالنمط يشترط نقطة قبل الاسم — وبلا هذا الشرط قِيس 10 بدل 3 (المعاريف المحلّية تُحسب).
    timerProps: (noCom.match(/\.\s*[A-Za-z_$][\w$]*\s*=\s*(?:setInterval|setTimeout|requestAnimationFrame|queueMicrotask)\s*\(/g) || []).length,
  };
};
const cnt = countScan(src);
// ومرساة على القائمة نفسها: كل دالّة جدولة معروفة **يجب** أن يكون لها عدّاد في الماسح،
// وإلا أُضيف اسم هنا ونُسي هناك فصار العمى يعود من الباب نفسه.
ok(`كل دوال الجدولة المعروفة (${SCHED_NAMES.length}) لها عدّاد في الماسح`,
  SCHED_NAMES.every((n) => Object.hasOwn(COUNT_WANT, n) && typeof cnt[n] === 'number'),
  SCHED_NAMES.filter((n) => !Object.hasOwn(COUNT_WANT, n)).join(' · ') || 'لا شيء');
const COUNT_LABEL = {
  setInterval: 'setInterval(', setTimeout: 'setTimeout(', on: 'تسجيلات المستمعين on(',
  addEventListener: 'addEventListener(', requestAnimationFrame: 'requestAnimationFrame(',
  setImmediate: 'setImmediate(', queueMicrotask: 'queueMicrotask(',
  propHandlers: 'خصائص المعالج on<event>', timerProps: 'إسناد مؤقّت إلى خاصية كائن',
};
for (const k of Object.keys(COUNT_WANT)) {
  ok(`عدد ${COUNT_LABEL[k]} = ${COUNT_WANT[k]} بالضبط (وجد ${cnt[k]})`, cnt[k] === COUNT_WANT[k]);
}
const cntFell = (text) => { const c = countScan(text); return Object.keys(COUNT_WANT).filter((k) => c[k] !== COUNT_WANT[k]).map((k) => `${k}=${c[k]}`); };
const cntMuts = [
  ['ن١: setInterval جديد بلا داعٍ (مُفسَد N1 نفسه)',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      setInterval(() => {}, 5000);\n')],
  ['ن٢: setTimeout جديد في مسار المراقبة',
    src.replace('w.gap = setInterval(armGapJump, 250);\n', 'w.gap = setInterval(armGapJump, 250);\n      setTimeout(() => {}, 0);\n')],
  ['ن٣: مستمع جديد على عنصر الفيديو عبر on',
    src.replace("on(video, 'ended', () => { stopWatch(); });", "on(video, 'ended', () => { stopWatch(); });\n    on(video, 'timeupdate', () => {});")],
  ['ن٤: مستمع addEventListener إضافي',
    src.replace("on(video, 'ended', () => { stopWatch(); });", "on(video, 'ended', () => { stopWatch(); });\n    video.addEventListener('suspend', () => {});")],
  // العمى الثاني بعينه: الصيغتان اللتان مرّتا
  ['ن٥ (ب٧): حلقة requestAnimationFrame جديدة في startWatch (بلا مؤقّت ⇒ لا يُعدّها شيء)',
    src.replace('    WATCH = w;\n', '    WATCH = w;\n    requestAnimationFrame(() => { gapTick(); });\n')],
  ['ن٦ (ب٨): مستمع بصيغة إسناد خاصية `video.ontimeupdate =` (لا يزيد عدّ المستمعين)',
    src.replace('    WATCH = w;\n', '    WATCH = w;\n    video.ontimeupdate = () => { gapTick(); };\n')],
  ['ن٧: جدولة بصيغة معالج خاصية على عنصر آخر `audio.onplay =`',
    src.replace('    WATCH = w;\n', '    WATCH = w;\n    audio.onplay = () => {};\n')],
  ['ن٨: مؤقّت مُسنَد إلى خاصية جديدة (لا يزيد `setTimeout(` وحده إن أُعيد استخدام مؤقّت قائم)',
    src.replace('    WATCH = w;\n', '    WATCH = w;\n    w.keepAlive = setInterval(() => {}, 1000);\n')],
];
for (const [label, mutant] of cntMuts) {
  const fell = mutant !== src ? cntFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٢) عبارات لازمة في مسار المزامنة: وجود · ترتيب · احتواء · وسائط (بلا تجميد بقية العبارات) ===');
// الحدّ الذي بلغه §٢٨ كان عند الشروط والخروج المبكر والنداءات الحرّة، فبقيت تغييرات **العبارة
// نفسها** مُفلتة — وأثبتَها القياس بمُفسَدات فعلية: حذف وسم قفزتنا `w.selfSeek = Date.now();`
// و`reanchorAudio(target)` ⟶ `reanchorAudio(target + 0.1)` وحذف `w.held = false;` كلها كانت
// تمرّ. وهذا القسم يثبّت **العبارات اللازمة وحدها**: وجودها وترتيبها واحتواءها ووسائطها —
// وما عداها من عبارات الكتل الثلاث يبقى حرّاً (لا قائمة تجميد لكل عبارة). وكل فحص يذكر
// العبارة بنصّها وسبب لزومها، كي يُعرف المطلوب عند التعديل الشرعي.
const SELF_SEEK_STMT = 'w.selfSeek = Date.now();';
const JUMP_WRITE = 'video.currentTime = target';
const REANCHOR_CALL = 'reanchorAudio';
const HELD_RELEASE_STMT = 'w.held = false;';
const PENDING_STMT = 'w.pendingLead = lead;';
const PACEPLAN_CALL = 'pacePlan';
const stmtBody = (text, key) => {
  const b = extractBlock(stripLiterals(text), SYNC_BLOCK_OPENER[key]);
  return b ? b.body : null;
};
const atIn = (body, needle) => (body == null ? -1 : body.indexOf(needle));
/** وسائط كل نداء لاسم داخل كتلة، مطبَّعة — فيُثبَّت الوسيط نفسه لا وجود النداء وحده. */
const argsOf = (body, name) => {
  const out = [];
  if (body == null) return out;
  const re = new RegExp('(?:^|[^\\w$.])' + name + '\\s*\\(', 'g');
  let m;
  while ((m = re.exec(body)) !== null) {
    const end = parenEndAt(body, m.index + m[0].length - 1);
    if (end > 0) out.push(body.slice(m.index + m[0].length, end).trim().replace(/\s+/g, ' '));
  }
  return out;
};
const branchOf = (body, opener) => {
  const i = atIn(body, opener);
  if (i < 0) return null;
  const end = braceEnd(body, body.indexOf('{', i));
  return end > 0 ? body.slice(i, end + 1) : null;
};
/** عبارات لازمة بترتيبها داخل نصّ (كل واحدة بعد سابقتها) — للاحتواء لا للمطابقة الكاملة. */
const orderIn = (hay, needles) => {
  let at = -1;
  return needles.every((n) => {
    const i = hay.indexOf(n, at + 1);
    if (i < 0) return false;
    at = i;
    return true;
  });
};
/** تطبيع العبارة: المسافات والفراغات داخل الأقواس وقبل الفاصلة — فإعادة التنسيق وحدها
 *  (`reanchorAudio( target );`) لا تُسقط فحصاً. يُطبَّق على الطرفين معاً فلا يُضعف المطابقة. */
const normStmt = (s) => s.replace(/\s+/g, ' ').replace(/\(\s+/g, '(').replace(/\s+\)/g, ')').replace(/\s+([;,])/g, '$1').trim();
const gapS = stmtBody(src, 'gapTick');
const driftS = stmtBody(src, 'drift');
const armS = stmtBody(src, 'armGapJump');
const heldS = branchOf(gapS, 'if (w.held) {');
const heldNorm = heldS == null ? null : normStmt(heldS);
ok('عبارة لازمة في gapTick: وسم قفزتنا `w.selfSeek = Date.now();` موجودة (حذفها يُعيد «تكرار الكلمة»: قفزتنا تُحسب قفزة مستخدم)',
  atIn(gapS, SELF_SEEK_STMT) >= 0, `الموضع=${atIn(gapS, SELF_SEEK_STMT)}`);
ok('وترتيبها **قبل** كتابة موضع الصورة `video.currentTime = target` (فحص ترتيب بالفهرس داخل الكتلة)',
  atIn(gapS, SELF_SEEK_STMT) >= 0 && atIn(gapS, JUMP_WRITE) > atIn(gapS, SELF_SEEK_STMT),
  `selfSeek@${atIn(gapS, SELF_SEEK_STMT)} · jump@${atIn(gapS, JUMP_WRITE)}`);
ok('عبارة لازمة في gapTick: `reanchorAudio(target);` بوسيط `target` **بالضبط** (لا تعبير آخر ولا نداء ثانٍ)',
  JSON.stringify(argsOf(gapS, REANCHOR_CALL)) === JSON.stringify(['target']),
  `وجد: ${argsOf(gapS, REANCHOR_CALL).join(' | ') || 'لا شيء'}`);
ok('عبارة لازمة **داخل** فرع `w.held` في gapTick: `w.held = false;` (حذفها يُبقي الصوت محتجَزاً بعد القفزة)',
  !!heldNorm && heldNorm.includes(normStmt(HELD_RELEASE_STMT)), heldS ? 'الفرع موجود لكن العبارة ليست داخله' : 'الفرع `if (w.held) {` غير موجود');
// ومسار الفرع نفسه بترتيبه: الإرساء ثم تصفير الاحتجاز ثم إعادة الاحتجاز عند فشل التشغيل
// (`{ w.held = true; }`). وجود `w.held = false;` وحده لا يكفي: قِيس أن قلب إعادة الاحتجاز
// إلى `false` — أو حذفها كاملة — يمرّ من فحص الوجود، فالتسلسل هو الذي يمسكهما.
const HELD_BRANCH_STMTS = ['reanchorAudio(target);', HELD_RELEASE_STMT, 'audio.play().catch(() => { w.held = true; });'].map(normStmt);
ok('وتسلسل عبارات فرع `w.held` المعروف: إرساء ← تصفير الاحتجاز ← إعادة الاحتجاز `{ w.held = true; }`',
  !!heldNorm && orderIn(heldNorm, HELD_BRANCH_STMTS),
  heldS ? `وُجد ${HELD_BRANCH_STMTS.filter((n) => heldNorm.includes(n)).length} من ${HELD_BRANCH_STMTS.length}` : 'الفرع غير موجود');
ok('عبارة لازمة في نبضة الانحراف: `w.pendingLead = lead;` (حذفها يُلغي تأكيد التقدّم فيصير السحب للخلف بلا شرط)',
  atIn(driftS, PENDING_STMT) >= 0);
ok('عبارة لازمة في armGapJump: نداء `pacePlan` **واحد** بوسيطي `boundary, landing` بالضبط (القرار يُحسب عند التسليح)',
  JSON.stringify(argsOf(armS, PACEPLAN_CALL)) === JSON.stringify(['boundary, landing']),
  `وجد: ${argsOf(armS, PACEPLAN_CALL).join(' | ') || 'لا شيء'}`);
const stmtFell = (text) => {
  const g = stmtBody(text, 'gapTick');
  const d = stmtBody(text, 'drift');
  const a = stmtBody(text, 'armGapJump');
  const held = branchOf(g, 'if (w.held) {');
  const heldN = held == null ? null : normStmt(held);
  const bad = [];
  if (atIn(g, SELF_SEEK_STMT) < 0) bad.push('وسم قفزتنا مفقود');
  else if (!(atIn(g, JUMP_WRITE) > atIn(g, SELF_SEEK_STMT))) bad.push('ترتيب الوسم بعد الإسناد');
  if (JSON.stringify(argsOf(g, REANCHOR_CALL)) !== JSON.stringify(['target'])) bad.push('وسائط إعادة الإرساء');
  if (!heldN || !heldN.includes(normStmt(HELD_RELEASE_STMT))) bad.push('تصفير الاحتجاز داخل فرعه');
  if (!heldN || !orderIn(heldN, HELD_BRANCH_STMTS)) bad.push('تسلسل عبارات فرع w.held');
  if (atIn(d, PENDING_STMT) < 0) bad.push('تأكيد التقدّم (pendingLead = lead)');
  if (JSON.stringify(argsOf(a, PACEPLAN_CALL)) !== JSON.stringify(['boundary, landing'])) bad.push('نداء pacePlan في الماسح');
  return bad;
};
// مُفسَدات القسم: بحثها **متسامح مع التنسيق** (`\s*`) كي لا يسقط الحارس على إعادة تنسيق
// مشروعة للعبارة (قِيس ذلك: إضافة مسافة داخل `reanchorAudio( target );` كانت تُسقط حارس
// المُفسَدات نفسه لا الفحص). والفحوص نفسها متسامحة أيضاً (وسائط مطبَّعة).
const stmtMuts = [
  ['ص١ (R1): حذف وسم قفزتنا من gapTick', src.replace(/w\.selfSeek\s*=\s*Date\.now\(\);/, '')],
  ['ص٢ (R2): `reanchorAudio(target)` ⟶ `reanchorAudio(target + 0.1)`',
    src.replace(/reanchorAudio\(\s*target\s*\)/, 'reanchorAudio(target + 0.1)')],
  ['ص٣ (R4): حذف تصفير الاحتجاز من فرع w.held في gapTick',
    src.replace(/reanchorAudio\(\s*target\s*\);\s*\n\s*w\.held = false;/, 'reanchorAudio(target);')],
  ['ص٤ (R5): نقل وسم قفزتنا إلى **بعد** الإسناد (يجب أن يسقط فحص الترتيب وحده)',
    src.replace(/w\.selfSeek\s*=\s*Date\.now\(\);/, '').replace(
      /try \{ video\.currentTime = target; \} catch \{ \/\* gone \*\/ \}/,
      'try { video.currentTime = target; } catch { /* gone */ }\n      w.selfSeek = Date.now();')],
  ['ص٥: نداء `pacePlan` ثانٍ بوسيطين آخرين في الماسح',
    src.replace(/pacePlan\(\s*boundary,\s*landing\s*\);/, 'pacePlan(boundary, landing);\n      pacePlan(now, land);')],
  ['ص٦: حذف تأكيد التقدّم `w.pendingLead = lead;` من النبضة', src.replace(/w\.pendingLead\s*=\s*lead;/, '')],
  ['ص٧: قلب إعادة الاحتجاز في فرع w.held: `{ w.held = true; }` ⟶ `{ w.held = false; }`',
    src.replace(/(w\.held = false;\s*\n\s*audio\.play\(\)\.catch\(\(\) => \{ w\.held = )true(; \}\);)/, '$1false$2')],
  ['ص٨: حذف إعادة الاحتجاز كاملة من فرع w.held (يبقى الإرساء والتصفير)',
    src.replace(/(reanchorAudio\(\s*target\s*\);\s*\n\s*w\.held = false;\s*\n)\s*audio\.play\(\)\.catch\(\(\) => \{ w\.held = true; \}\);/, '$1')],
];
for (const [label, mutant] of stmtMuts) {
  const fell = mutant !== src ? stmtFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٣) عقد المسار بأمر المشرف: تصفير paceExit · عدّ resets النبضة · صفوف الأثر ===');
// (١) paceExit: `w.pace = null;` و`w.selfRate = null;` — احتواء داخل الكتلة **وقبل** إعادة
//     المعدّل `video.playbackRate = w.prevRate || 1`. وحذف الأولى عطل حقيقي: تبقى w.pace غير
//     null بعد الخروج ⇒ `if (w.pace) return;` في نبضة الانحراف يعود مبكراً إلى الأبد ⇒
//     المُصحّح الدوري يُعطَّل نهائياً بعد أول تسريع (وهو عطل المالك الأصلي). وتصحيحٌ لتصريحي
//     السابق: العبارتان في **paceExit** لا في paceEnter (خطأ تسمية في تقريري، والقياس نفسه صحيح).
// (٢) `w.pendingLead = null;` **ثلاث مرات بالضبط** داخل النبضة، والعدّ الكلي في الملف لا يزيد:
//     قيمة عالقة تُؤكّد سحباً خلفياً بلا أساس = كلمة مكررة.
// (٣) عقد الأثر — قناة القياس الوحيدة للمالك: **وجود** صفوف الأثر المسمّاة (وجود فقط، بلا
//     تثبيت نصّ الصفّ كاملاً، بأمر المشرف): طبقة أثر ميتة صامتة عُولجت في هذا المستودع ولا تُعاد.
// (٤) بأمر المشرف: `w.selfRate = null;` في stopWatch **لا يُفحص** — الإيقاف يهدم كائن الحالة
//     (WATCH = null) ويُبنى كائن جديد في كل جلسة مشاهدة، فالعبارة غير ضارّة بالبناء وتثبيتها ضجيج.
const PENDING_RESET = 'w.pendingLead = null;';
const RATE_RESTORE = 'video.playbackRate = w.prevRate || 1';
const peS = stmtBody(src, 'paceExit');
const peNorm = peS == null ? null : normStmt(peS);
const atNorm = (t, n) => (t == null ? -1 : t.indexOf(n));
ok('عبارة لازمة في paceExit: `w.pace = null;` قبل إعادة المعدّل (حذفها يُبقي w.pace غير null ⇒ النبضة تُعطّل المُصحّح الدوري بعد أول تسريع)',
  atNorm(peNorm, 'w.pace = null;') >= 0 && atNorm(peNorm, RATE_RESTORE) > atNorm(peNorm, 'w.pace = null;'),
  `الموضع=${atNorm(peNorm, 'w.pace = null;')} · إعادة المعدّل=${atNorm(peNorm, RATE_RESTORE)}`);
ok('عبارة لازمة في paceExit: `w.selfRate = null;` قبل إعادة المعدّل (وإلا بقي المعدّل الموسوم عالقاً على معدّل التسريع)',
  atNorm(peNorm, 'w.selfRate = null;') >= 0 && atNorm(peNorm, RATE_RESTORE) > atNorm(peNorm, 'w.selfRate = null;'),
  `الموضع=${atNorm(peNorm, 'w.selfRate = null;')} · إعادة المعدّل=${atNorm(peNorm, RATE_RESTORE)}`);
const pulseResets = (driftS || '').split(PENDING_RESET).length - 1;
const fileResets = src.split(PENDING_RESET).length - 1;
ok(`عبارة لازمة في نبضة الانحراف: \`w.pendingLead = null;\` ثلاث مرات بالضبط (وجد ${pulseResets}) — قيمة عالقة تُؤكّد سحباً خلفياً بلا أساس`,
  pulseResets === 3, `العدد=${pulseResets}`);
ok(`والعدّ الكلي في الملف المشحون لا يزيد على 3 (وجد ${fileResets})`, fileResets === 3, `العدد=${fileResets}`);
const TRACE_ROWS = ["trace('gapTick'", "trace('pace-plan'", "trace('pace-enter'", "trace('pace-exit'", "trace('pace-reject'", "trace('stall'", "trace('rate'"];
for (const row of TRACE_ROWS) {
  ok(`عقد الأثر: صفّ \`${row}…\` قائم في الملف المشحون (وجود فقط)`, src.includes(row));
}
const traceFell = (text) => TRACE_ROWS.filter((row) => !text.includes(row)).map((row) => row.replace('trace(', ''));
const contractFell = (text) => {
  const pe = stmtBody(text, 'paceExit');
  const peN = pe == null ? null : normStmt(pe);
  const bad = [];
  if (!(atNorm(peN, 'w.pace = null;') >= 0 && atNorm(peN, RATE_RESTORE) > atNorm(peN, 'w.pace = null;'))) bad.push('تصفير w.pace في paceExit');
  if (!(atNorm(peN, 'w.selfRate = null;') >= 0 && atNorm(peN, RATE_RESTORE) > atNorm(peN, 'w.selfRate = null;'))) bad.push('تصفير w.selfRate في paceExit');
  const pulse = (stmtBody(text, 'drift') || '').split(PENDING_RESET).length - 1;
  if (pulse !== 3) bad.push(`resets النبضة=${pulse}`);
  const whole = text.split(PENDING_RESET).length - 1;
  if (whole !== 3) bad.push(`العدّ الكلي=${whole}`);
  return bad.concat(traceFell(text).map((r) => 'صفّ الأثر ' + r));
};
const contractMuts = [
  ['ق١: حذف `w.pace = null;` من paceExit (تبقى w.pace غير null ⇒ النبضة تُعطّل المُصحّح)',
    src.replace(/w\.pace = null;\s*\n\s*w\.selfRate = null;/, 'w.selfRate = null;')],
  ['ق٢: حذف `w.selfRate = null;` من paceExit',
    src.replace(/(w\.pace = null;\s*\n\s*)w\.selfRate = null;\s*\n/, '$1')],
  ['ق٣: حذف واحد من resets النبضة (`w.pendingLead = null;` الأول)',
    src.replace(PENDING_RESET, '')],
  ['ق٤: حذف resets النبضة كلها', src.split(PENDING_RESET).join('')],
  ['ق٥: إضافة reset رابع **خارج** النبضة (في gapTick) ⇒ العدّ الكلي يزيد',
    src.replace('const gapTick = (boundary, landing) => {\n', 'const gapTick = (boundary, landing) => {\n      w.pendingLead = null;\n')],
].concat(TRACE_ROWS.map((row) => [`حذف صفّ الأثر \`${row}…\``, src.split(row).join("trace('__محذوف__'")]));
for (const [label, mutant] of contractMuts) {
  const fell = mutant !== src ? contractFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٤) قاعدة الفرع الميت والتعليق + أعطال المُكذِّب (H3 · A5 · H8 · H9 · H10 · H15ب) ===');
// أصل العلّة في خمسة من الستّة (بتعبير المُكذِّب): الحارس كان يفحص **وجود النصّ** لا **حياة
// العبارة**، فيمرّ كود حسّاس **مُعلَّقاً** أو موضوعاً في فرع شرطه كاذب دائماً. فالقاعدة أولاً:
//   (أ) لا شرط ثابت كاذب في الملف المشحون: `if (false)` · `if (0)` · `if (null)` ·
//       `if (undefined)` · `if (!true)` · `if (!1)` · `if ('')`.
//   (ب) لا خاصية `w.<اسم>` خارج قائمة خصائص الحالة المعروفة — فـ`if (w.never)` بوّابة ميتة.
//   (ج) لا وصول محسوب إلى `w` (`w[مفتاح غير حرفي]`) — عائلة H15: كتابة `w.prevRate` بمفتاح
//       محسوب تُبقي استعادة ٢٫٥٥× صامتة. (الصيغة **المجزّأة حرفياً** مُغلقة سلفاً في §٢٦،
//       وقِيس ذلك؛ وهذا الفحص يغطّي المفتاح المتغيّر الذي لا تجزئة فيه — وقِيس أنه كان مفتوحاً.)
//   (د) العبارات الحسّاسة تُبحث في نصّ **مجرَّد من التعليقات** والنصوص الحرفية محفوظة فيه،
//       فتعليق عبارة حيّة يُسقط الفحص: هذا فرق «الوجود» عن «الحياة». (و`stripComments`
//       معرَّفة في رأس الملف لأن §٤ يستعملها أيضاً.)
const noComment = stripComments(src);
const CAL_COMMENT = 'قفزة صنعناها نحن';
const CAL_LITERAL = "'hl.synclog'";
ok(`مانع التعليقات وحده يحفظ الإزاحة (${noComment.length} = ${src.length})`, noComment.length === src.length);
ok('ومعايرته: يُخفي نصّ التعليق ويُبقي النصّ الحرفي (فالفحوص التالية تقرأ الحياة لا الوجود)',
  src.includes(CAL_COMMENT) && noComment.includes(CAL_LITERAL) && !noComment.includes(CAL_COMMENT));
const CONST_FALSE_RE = /\bif\s*\(\s*(?:false|0|null|undefined|''|""|!\s*(?:true|1))\s*\)/g;
const constFalseHits = (text) => (stripComments(text).match(CONST_FALSE_RE) || []);
ok(`لا شرط ثابت كاذب في الملف المشحون: if (false) · if (0) · if (null) · if (undefined) · if (!true) · if ('') (وجد ${constFalseHits(src).length})`,
  constFalseHits(src).length === 0, constFalseHits(src).join(' · '));
const W_STATE_PROPS = ['abortInc', 'audio', 'drift', 'firstRun', 'gap', 'gapTimer', 'handlers', 'held', 'loadLogged', 'onJobDone', 'overlayRemove', 'pace', 'paceTimer', 'pendingLead', 'prevMuted', 'prevRate', 'selfRate', 'selfSeek', 'stalled', 'swOrigin', 'swState', 'swTimer', 'swUserPause', 'toggleHear', 'tracePulse', 'url', 'video']; // ج-٣-تحوّل: firstRun/swState/swTimer/swUserPause — حالة آلة المواضع غير المفلترة · إ2: swOrigin لتمييز أصل الزرّ عن الطبقة · إ10: abortInc لإيقاف المضخّة التدريجية عند التوقف · طلب المالك 2026-11-24: toggleHear — الزرّ تبديل سماع لا إيقاف · إ4: onJobDone لإعلام جلسة البث باكتال المهمّة ومنع وميض الانتظار عند البحث
const wPropsOf = (text) => {
  const out = new Set();
  const re = /\bw\.([A-Za-z_$][\w$]*)/g;
  let m;
  const txt = stripLiterals(text);
  while ((m = re.exec(txt)) !== null) out.add(m[1]);
  return [...out].sort();
};
const wPropsExtra = (text) => wPropsOf(text).filter((k) => !W_STATE_PROPS.includes(k));
ok(`كل خصائص حالة w معروفة في القائمة البيضاء (${W_STATE_PROPS.length}) — خارجها ${wPropsExtra(src).length} (فلا بوّابة ميتة مثل if (w.never))`,
  wPropsExtra(src).length === 0, wPropsExtra(src).join(' · '));
const keyEndAt = (text, open) => {
  let depth = 0;
  for (let j = open; j < text.length; j++) {
    const c = text[j];
    if (c === "'" || c === '"' || c === '`') { const q = c; j++; while (j < text.length && text[j] !== q) { if (text[j] === '\\') j++; j++; } continue; }
    if (c === '[') depth++;
    else if (c === ']') { depth--; if (depth === 0) return j; }
  }
  return -1;
};
const computedWKeys = (text) => {
  const noCom = stripComments(text);
  const out = [];
  const re = /\bw\s*\[/g;
  let m;
  while ((m = re.exec(noCom)) !== null) {
    const end = keyEndAt(noCom, m.index + m[0].length - 1);
    if (end < 0) { out.push('قوس غير مغلق'); continue; }
    const key = noCom.slice(m.index + m[0].length, end).trim();
    if (!/^(['"][A-Za-z_$][\w$]*['"]|\d+)$/.test(key)) out.push(key);
  }
  return out;
};
ok(`ولا وصول محسوب إلى w: w[…] بمفتاح غير حرفي (وجد ${computedWKeys(src).length}) — عائلة H15: استعادة معدّل صامتة`,
  computedWKeys(src).length === 0, computedWKeys(src).join(' · '));
// H3: `kept` مُعطى من مسار المعالجة (`LAST.kept`) ولا يُظلَّل — تظليله بمصفوفة فارغة كان
// يُعطّل التسريع **صامتاً** (كل فجوة تُقرأ «لا مقاطع محفوظة» ⇒ cut دائماً).
// **ج-٣-تحوّل (0.3.0)**: الصيغة صارت بشرط — جلسة أول معالجة (بلا LAST) خريطتها
// **هوية بالتصميم** (§٣-2)، وجلسة ذات خريطة تأخذ `LAST.kept` كما كان حرفياً.
const KEPT_BINDING = "const kept = (LAST && Array.isArray(LAST.kept)) ? LAST.kept : [];";
const keptBindings = (text) => (stripLiterals(text).match(/(?:const|let|var)\s+kept\b/g) || []);
const keptParamsInStartWatch = (text) => {
  const b = extractBlock(stripLiterals(text), 'async function startWatch()');
  if (!b) return ['تعذّر استخراج startWatch'];
  return b.body.match(/\([^)]*\bkept\b[^)]*\)\s*(?:=>|\{)/g) || [];
};
const gapBody = stmtBody(src, 'gapTick');
ok(`عبارة لازمة: \`${KEPT_BINDING}\` — الخريطة مُعطاة من مسار المعالجة لا مصفوفة فارغة`,
  !!gapBody && atIn(gapBody, 'kept') >= 0 && (stripLiterals(src)).includes(KEPT_BINDING));
ok(`و\`kept\` لا يُظلَّل: تعريف واحد فقط في الملف (وجد ${keptBindings(src).length}) ولا وسيط باسمه داخل startWatch (وجد ${keptParamsInStartWatch(src).length})`,
  keptBindings(src).length === 1 && keptParamsInStartWatch(src).length === 0,
  keptBindings(src).join(' · '));
// A5: احتضار الصوت في paceEnter قبل كتابة المعدّل — إسقاطه يُبقي صوتاً يعمل مع صورة مسرَّعة
// (وهو العطل الذي وُجد التسريع لمنعه).
const enterS = stmtBody(src, 'paceEnter');
const enterN = enterS == null ? null : normStmt(enterS);
const RATE_WRITE = 'video.playbackRate = rate';
ok('عبارة لازمة في paceEnter: `w.held = true;` قبل كتابة المعدّل (احتضار الصوت)',
  atNorm(enterN, 'w.held = true;') >= 0 && atNorm(enterN, RATE_WRITE) > atNorm(enterN, 'w.held = true;'),
  `الموضع=${atNorm(enterN, 'w.held = true;')} · المعدّل=${atNorm(enterN, RATE_WRITE)}`);
ok('عبارة لازمة في paceEnter: `audio.pause()` (وإلا سُمع الصوت على صورة مسرَّعة)',
  atNorm(enterN, 'audio.pause()') >= 0 && atNorm(enterN, RATE_WRITE) > atNorm(enterN, 'audio.pause()'),
  `الموضع=${atNorm(enterN, 'audio.pause()')} · المعدّل=${atNorm(enterN, RATE_WRITE)}`);
// H8/H10: في paceExit — تصفير الاحتجاز **قبل** استئناف الصوت (وإلا بقي w.held=true وصوتٌ
// يعمل، فتلتقطه نبضة الانحراف في فرع held-release ⇒ سحب للخلف على صوت يعمل ⇒ كلمة مكررة)،
// والاستئناف نفسه **حيّ** لا مُعلَّقاً.
const exitRaw = extractBlock(src, SYNC_BLOCK_OPENER.paceExit);
const exitNoCom = exitRaw ? stripComments(exitRaw.body) : null;
const exitN = exitNoCom == null ? null : normStmt(exitNoCom);
ok('عبارة لازمة في paceExit: `w.held = false;` قبل استئناف `audio.play()` (وإلا بقي الاحتجاز على صوت يعمل ⇒ سحب للخلف ⇒ كلمة مكررة)',
  atNorm(exitN, 'w.held = false;') >= 0 && atNorm(exitN, 'audio.play()') > atNorm(exitN, 'w.held = false;'),
  `التصفير=${atNorm(exitN, 'w.held = false;')} · الاستئناف=${atNorm(exitN, 'audio.play()')}`);
ok('ونداء الاستئناف `audio.play()` **حيّ** في paceExit (بعد تجريد التعليقات، لا نصّاً مُعلَّقاً)',
  !!exitNoCom && exitNoCom.includes('audio.play()'));
// H9: قفزة المستخدم تُخرج من التسريع — النداء حيّ في معالج seeking (تعليقه يُبقي كتماً مسرَّعاً).
const seekingRaw = extractBlock(src, "on(video, 'seeking', () =>");
const seekingNoCom = seekingRaw ? stripComments(seekingRaw.body) : null;
ok('ونداء `paceExit(\'seeking\');` **حيّ** في معالج seeking (لا مُعلَّقاً ولا في فرع ميت)',
  !!seekingNoCom && seekingNoCom.includes("paceExit('seeking')"));
// و«الحياة» لا تكفي: القاعدة العامة أعلاه تمسك الشرط **الحرفي** الكاذب والبوّابة على خاصية
// مجهولة، لكن فرعاً ميتاً بعلم **محلّي** (`const NEVER = false; if (NEVER) …`) لا يمسكه حرفيّ.
// فالفحصان التاليان يطلبان أن يكون النداءان الحسّاسان **عبارة مباشرة** (سطرها لا يبدأ بـ`if (`).
const directLine = (bodyText, needle) => {
  if (bodyText == null) return null;
  const hits = bodyText.split('\n').map((l) => l.trim()).filter((l) => l.includes(needle));
  return hits.length ? hits[0].replace(/\s+/g, ' ') : null;
};
const resumeLine = directLine(exitNoCom, 'audio.play()');
ok('ونداء الاستئناف `audio.play()` عبارة **مباشرة** في paceExit (لا داخل `if (` ولو كان علمه محلّياً)',
  !!resumeLine && resumeLine.startsWith('audio.play()'), `السطر: ${resumeLine || 'لا شيء'}`);
const seekExitLine = directLine(seekingNoCom, "paceExit('seeking')");
ok('ونداء `paceExit(\'seeking\');` عبارة **مباشرة** في معالج seeking (لا داخل فرع ميت)',
  !!seekExitLine && seekExitLine.startsWith("paceExit('seeking')"), `السطر: ${seekExitLine || 'لا شيء'}`);
// واحتضار الصوت عند القفز داخل فجوة في معالج seeking (نفس عائلة A5): حذفه يُبقي صوتاً يعمل
// على موضع آخر ⇒ سبق/تكرار.
const seekingGapBranch = (() => {
  if (seekingNoCom == null) return null;
  const i = seekingNoCom.indexOf('if (isGap(now, kept)) {');
  if (i < 0) return null;
  const end = braceEnd(seekingNoCom, seekingNoCom.indexOf('{', i));
  return end > 0 ? seekingNoCom.slice(i, end + 1) : null;
})();
ok('عبارة لازمة في معالج seeking عند القفز داخل فجوة: `w.held = true;` مع `audio.pause()` (احتضار الصوت)',
  !!seekingGapBranch && seekingGapBranch.includes('w.held = true;') && seekingGapBranch.includes('audio.pause()'));
const deadFell = (text) => {
  const bad = [];
  const cf = constFalseHits(text);
  if (cf.length) bad.push('شرط ثابت كاذب: ' + cf.join(','));
  const we = wPropsExtra(text);
  if (we.length) bad.push('خصائص w خارج القائمة: ' + we.join(','));
  const cw = computedWKeys(text);
  if (cw.length) bad.push('وصول محسوب إلى w: ' + cw.join(','));
  if (keptBindings(text).length !== 1) bad.push(`تعريفات kept=${keptBindings(text).length}`);
  if (!stripLiterals(text).includes(KEPT_BINDING)) bad.push('kept ليس LAST.kept');
  const eS = stmtBody(text, 'paceEnter');
  const eN = eS == null ? null : normStmt(eS);
  if (!(atNorm(eN, 'w.held = true;') >= 0 && atNorm(eN, RATE_WRITE) > atNorm(eN, 'w.held = true;'))) bad.push('احتضار paceEnter: w.held = true');
  if (!(atNorm(eN, 'audio.pause()') >= 0 && atNorm(eN, RATE_WRITE) > atNorm(eN, 'audio.pause()'))) bad.push('احتضار paceEnter: audio.pause()');
  const xRaw = extractBlock(text, SYNC_BLOCK_OPENER.paceExit);
  const xNo = xRaw ? stripComments(xRaw.body) : null;
  const xN = xNo == null ? null : normStmt(xNo);
  if (!(atNorm(xN, 'w.held = false;') >= 0 && atNorm(xN, 'audio.play()') > atNorm(xN, 'w.held = false;'))) bad.push('تصفير الاحتجاز في paceExit');
  if (!xNo || !xNo.includes('audio.play()')) bad.push('استئناف paceExit ميت أو مفقود');
  const sRaw = extractBlock(text, "on(video, 'seeking', () =>");
  const sNo = sRaw ? stripComments(sRaw.body) : null;
  if (!sNo || !sNo.includes("paceExit('seeking')")) bad.push('paceExit(seeking) ميت أو مفقود');
  const rl = directLine(xNo, 'audio.play()');
  if (!rl || !rl.startsWith('audio.play()')) bad.push('استئناف paceExit ليس عبارة مباشرة');
  const sl = directLine(sNo, "paceExit('seeking')");
  if (!sl || !sl.startsWith("paceExit('seeking')")) bad.push('paceExit(seeking) ليس عبارة مباشرة');
  const sgb = (() => {
    if (sNo == null) return null;
    const i = sNo.indexOf('if (isGap(now, kept)) {');
    if (i < 0) return null;
    const end = braceEnd(sNo, sNo.indexOf('{', i));
    return end > 0 ? sNo.slice(i, end + 1) : null;
  })();
  if (!sgb || !sgb.includes('w.held = true;') || !sgb.includes('audio.pause()')) bad.push('احتضار seeking داخل فجوة');
  return bad;
};
const deadMuts = [
  ['ح٣ (H3): تظليل kept بمصفوفة فارغة قبل SELF_SEEK_MS',
    src.replace('const SELF_SEEK_MS = 1200;', 'const kept = [];\n    const SELF_SEEK_MS = 1200;')],
  ['ح٥ (A5أ): إسقاط `w.held = true;` من paceEnter',
    src.replace('w.pace = { boundary, landing, rate };\n      w.held = true;', 'w.pace = { boundary, landing, rate };')],
  ['ح٦ (A5ب): إسقاط `audio.pause()` من paceEnter',
    src.replace('w.held = true;\n      try { audio.pause(); } catch { /* gone */ }', 'w.held = true;')],
  ['ح٨ (H8): حذف `w.held = false;` من paceExit (أول ظهور في الملف)',
    src.replace('w.held = false;', '')],
  ['ح٩ (H9): تعليق `paceExit(\'seeking\');`',
    src.replace("paceExit('seeking');", "// paceExit('seeking');")],
  ['ح١٠ (H10): تعليق `audio.play()` الحيّ في paceExit',
    src.replace("      audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');", "      // audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');")],
  ['ح١٠ب: إبقاء نصّ `audio.play()` في فرع شرطه ثابت كاذب (`if (false)`)',
    src.replace("      audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');", "      if (false) audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');")],
  ['ح٩ب: إبقاء `paceExit(\'seeking\');` في بوّابة ميتة (`if (w.never)`)',
    src.replace("      paceExit('seeking');", '      if (w.never) paceExit(\'seeking\');')],
  ['ح١٥ب (H15ب): كتابة `w.prevRate` بمفتاح متغيّر `const KEY = …; w[KEY] = rate;`',
    src.replace('w.selfRate = rate;', "w.selfRate = rate;\n      const KEY = 'prevRate'; w[KEY] = rate;")],
  ['ح١٥ (H15): كتابة `w.prevRate` بمفتاح مجزّأ حرفياً `w[\'prev\' + \'Rate\']` (مُغلق سلفاً في §٢٦)',
    src.replace('w.selfRate = rate;', "w.selfRate = rate;\n      w['prev' + 'Rate'] = rate;")],
  ['ح١٠ج: فرع ميت بعلم **محلّي** حول استئناف paceExit (`const NEVER = false; if (NEVER) audio.play()`)',
    src.replace("      audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');", "      const NEVER = false;\n      if (NEVER) audio.play().catch(() => { w.held = true; });\n      trace('pace-exit', why || 'end');")],
  ['ح٩ج: فرع ميت بعلم **محلّي** حول `paceExit(\'seeking\');`',
    src.replace("      paceExit('seeking');", "      const NEVER = false;\n      if (NEVER) paceExit('seeking');")],
  ['ح٧: حذف `audio.pause()` من فرع isGap في معالج seeking (احتضار الصوت عند القفز داخل فجوة)',
    src.replace("      if (isGap(now, kept)) {\n        w.held = true;\n        try { audio.pause(); } catch { /* gone */ }\n", "      if (isGap(now, kept)) {\n        w.held = true;\n")],
];
for (const [label, mutant] of deadMuts) {
  const fell = mutant !== src ? deadFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٥) الفحص الدلالي لـ`at` + تعميم «العبارة المباشرة» خارج الكتل الثلاث (الدفعة الأخيرة) ===');
// (١) `at` في شبكة الأمان (armGapJump) يجب أن يُقرأ من `video.currentTime` لا من ثابت: وإلا بقي
//     التسريع فعّالاً بعد الهبوط ويُكتب موضع صوت خاطئ. وقد كان سقوط المُفسَد H6 **عرضياً** (عبر
//     تأكيد تطبيق مُفسَد §٢٨ «ذ») لا دلالياً؛ فهذا فحص دلالي مستقلّ بنصّه.
const armNorm = normStmt(stmtBody(src, 'armGapJump') || '');
const atBind = /const at = ([^;]+);/.exec(armNorm);
const atSource = atBind ? atBind[1].trim() : null;
ok('`at` في شبكة الأمان (armGapJump) يُقرأ من `video.currentTime` (لا من ثابت)',
  !!atSource && /video\.currentTime/.test(atSource), `وجد: const at = ${atSource === null ? 'غير موجود' : atSource};`);
// (٢) تعميم «العبارة المباشرة»: عبارة حسّاسة خارج الكتل الثلاث لا يجوز أن تكون داخل `if` —
//     ولو كان شرطه علماً محلّياً (`const NEVER = false; if (NEVER) { … }`) لأن القاعدة الحرفية
//     في §٣٤ لا تراه، وفحص الاحتواء يمرّ (النصّ موجود). والقياس: فرع ميت محلّي حول
//     `w.held = true; audio.pause();` في paceEnter يُبقي صوتاً يعمل على صورة مسرَّعة.
/** نوع الكتلة التي يفتحها القوس عند `braceIdx`: هل هي `if`/`else`؟ (بمطابقة القوس الخلفي) */
const blockOpenerIsIf = (text, braceIdx) => {
  let j = braceIdx - 1;
  while (j >= 0 && /\s/.test(text[j])) j--;
  if (j < 0) return false;
  if (text[j] === ')') {
    let depth = 0;
    let k = j;
    for (; k >= 0; k--) {
      if (text[k] === ')') depth++;
      else if (text[k] === '(') { depth--; if (depth === 0) break; }
    }
    let w = k - 1;
    while (w >= 0 && /\s/.test(text[w])) w--;
    let s = w;
    while (s >= 0 && /[\w$]/.test(text[s])) s--;
    const word = text.slice(s + 1, w + 1);
    if (word === 'if') return true;
    if (word === 'for' || word === 'while' || word === 'switch' || word === 'catch' || word === 'function') return false;
    let e = s;
    while (e >= 0 && /\s/.test(text[e])) e--;
    let p = e;
    while (p >= 0 && /[\w$]/.test(text[p])) p--;
    return text.slice(p + 1, e + 1) === 'else';      // else if (…)
  }
  let s = j;
  while (s >= 0 && /[\w$]/.test(text[s])) s--;
  return text.slice(s + 1, j + 1) === 'else';        // else { … }
};
/** هل العبارة عند `at` داخل كتلة `if`/`else`؟ المسح على **قناع مجرَّد من النصوص والتعليقات**
 *  (نفس الإزاحات)، فلا يُشوّش المطابقةَ نصٌّ حرفي ولا قوس داخل تعليق — قِيس أن مسح النصّ
 *  الخام كان ينحرف عند قالب نصّي فتُقرأ العبارة «خارج if» وهي داخله. */
const insideIfBlock = (mask, at) => {
  const stack = [];
  for (let i = 0; i < at; i++) {
    if (mask[i] === '{') stack.push(blockOpenerIsIf(mask, i));
    else if (mask[i] === '}') stack.pop();
  }
  return stack.some(Boolean);
};
/** عبارة مباشرة في حاويتها: لا داخل `if` (بأقواس أو بلا أقواس) ولا في فرع ميت.
 *  `com` = متن الحاوية بتجريد التعليقات (للنصّ الحرفي والبحث)، `mask` = بتجريد النصوص أيضاً. */
const isDirectStmt = (com, mask, needle) => {
  if (com == null || mask == null) return false;
  const at = com.indexOf(needle);
  if (at < 0) return false;
  const linePrefix = com.slice(com.lastIndexOf('\n', at) + 1, at).trim();
  if (/^(?:if|else)\b/.test(linePrefix)) return false;
  return !insideIfBlock(mask, at);
};
/** مدى متن كتلة في النصّ بإزاحات مطلقة (extractBlock لا يُرجع موضعاً، فيُحسب هنا). */
const spanOf = (text, opener) => {
  const i = text.indexOf(opener);
  if (i < 0) return null;
  const open = text.indexOf('{', i);
  if (open < 0) return null;
  const end = braceEnd(text, open);
  return end > 0 ? { start: open + 1, end } : null;
};
/** مدى **متن** فرع `isGap` في معالج seeking (بلا رأس `if` نفسه، فالحاوية هي الفرع). */
const spanOfSeekingGap = (text) => {
  const sk = text.indexOf("on(video, 'seeking', () =>");
  if (sk < 0) return null;
  const s0 = text.indexOf('{', sk) + 1;
  const i = text.indexOf('if (isGap(now, kept)) {', s0);
  if (i < 0) return null;
  const open = text.indexOf('{', i);
  const end = braceEnd(text, open);
  return end > 0 ? { start: open + 1, end } : null;
};
const replaceInSpan = (text, span, needle, replacement) => {
  if (!span) return text;
  const seg = text.slice(span.start, span.end);
  const at = seg.indexOf(needle);
  if (at < 0) return text;
  const abs = span.start + at;
  return text.slice(0, abs) + replacement + text.slice(abs + needle.length);
};
const SPANS = { paceEnter: spanOf(src, SYNC_BLOCK_OPENER.paceEnter), paceExit: spanOf(src, SYNC_BLOCK_OPENER.paceExit), seekingGap: spanOfSeekingGap(src) };
const containersOf = (text) => {
  const sp = { paceEnter: spanOf(text, SYNC_BLOCK_OPENER.paceEnter), paceExit: spanOf(text, SYNC_BLOCK_OPENER.paceExit), seekingGap: spanOfSeekingGap(text) };
  const cut = (s) => (s ? { com: stripComments(text.slice(s.start, s.end)), mask: stripLiterals(text.slice(s.start, s.end)) } : null);
  return { paceEnter: cut(sp.paceEnter), paceExit: cut(sp.paceExit), seekingGap: cut(sp.seekingGap), spans: sp };
};
const SENSITIVE_DIRECT = [
  ['paceEnter', 'w.held = true;', 'احتضار الصوت عند التسريع'],
  ['paceEnter', 'audio.pause()', 'إسكات الصوت عند التسريع'],
  ['paceExit', 'w.held = false;', 'تصفير الاحتجاز قبل الاستئناف'],
  ['paceExit', 'audio.play()', 'استئناف الصوت عند الخروج'],
  ['seekingGap', 'audio.pause()', 'احتضار الصوت عند القفز داخل فجوة'],
];
const CONTAINER_LABEL = { paceEnter: 'paceEnter', paceExit: 'paceExit', seekingGap: 'فرع isGap في معالج seeking' };
const directOf = (text) => {
  const c = containersOf(text);
  return SENSITIVE_DIRECT.filter(([key, needle]) => !isDirectStmt(c[key] ? c[key].com : null, c[key] ? c[key].mask : null, needle))
    .map(([key, needle]) => `${key}:${needle}`);
};
const directBad = directOf(src);
ok(`العبارات الحسّاسة الخمس خارج الكتل الثلاث عبارات **مباشرة** في حاوياتها (لا داخل أي if) — خارجها ${directBad.length}`,
  directBad.length === 0, directBad.join(' · '));
for (const [key, needle, why] of SENSITIVE_DIRECT) {
  const c = containersOf(src);
  const com = c[key] ? c[key].com : null;
  const mask = c[key] ? c[key].mask : null;
  const at = (com || '').indexOf(needle);
  ok(`عبارة مباشرة: \`${needle}\` في ${CONTAINER_LABEL[key]} (${why}) — موضعها ${at >= 0 ? 'موجود' : 'مفقود'} وداخل if: ${at >= 0 ? insideIfBlock(mask, at) : '—'}`,
    at >= 0 && isDirectStmt(com, mask, needle));
}
const deadWrap = (indent, stmt) => `const NEVER_${indent} = false;\n      if (NEVER_${indent}) {\n        ${stmt}\n      }`;
const directMuts = [
  ['د١: فرع ميت محلّي حول `w.held = true;` في paceEnter',
    replaceInSpan(src, SPANS.paceEnter, 'w.held = true;', deadWrap('A5', 'w.held = true;'))],
  ['د٢: فرع ميت محلّي حول `audio.pause()` في paceEnter',
    replaceInSpan(src, SPANS.paceEnter, 'try { audio.pause(); } catch { /* gone */ }', deadWrap('A5B', 'try { audio.pause(); } catch { /* gone */ }'))],
  ['د٣: فرع ميت محلّي حول `w.held = false;` في paceExit',
    replaceInSpan(src, SPANS.paceExit, 'w.held = false;', deadWrap('H8', 'w.held = false;'))],
  ['د٤: فرع ميت محلّي حول `audio.play()` في paceExit (سطر النداء يبقى كما هو)',
    replaceInSpan(src, SPANS.paceExit, 'audio.play().catch(() => { w.held = true; });', deadWrap('H10', 'audio.play().catch(() => { w.held = true; });'))],
  ['د٥: فرع ميت محلّي حول `audio.pause()` في فرع isGap في معالج seeking',
    replaceInSpan(src, SPANS.seekingGap, 'try { audio.pause(); } catch { /* gone */ }', deadWrap('SK', 'try { audio.pause(); } catch { /* gone */ }'))],
  ['د٦ (H6): استبدال مصدر `at` في شبكة الأمان بثابت (`const at = -1;`)',
    src.replace('const at = video.currentTime || 0;', 'const at = -1;')],
];
const directFell = (text) => {
  const bad = [];
  const n = normStmt(stmtBody(text, 'armGapJump') || '');
  const b = /const at = ([^;]+);/.exec(n);
  if (!b || !/video\.currentTime/.test(b[1])) bad.push('مصدر at ثابت أو مفقود');
  return bad.concat(directOf(text));
};
for (const [label, mutant] of directMuts) {
  const fell = mutant !== src ? directFell(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

console.log('\n=== ٣٣) صفر مصرف HTML خام: يوتيوب يفرض Trusted Types (عطل ميداني مقيس) ===');
/* **العطل المقيس** (قياس حيّ، كروم 153.0.8010.53 على `www.youtube.com` و
 * `music.youtube.com` الحقيقيين): إسناد `menu.innerHTML` يرمي
 *   `TypeError: Failed to set the 'innerHTML' property on 'Element': This document
 *    requires 'TrustedHTML' assignment.`
 * ⇒ فقائمة النقر الأيمن (‏`toggleWatchMenu` — `menu.innerHTML` التاريخي) **لم تكن
 * تُفتح على يوتيوب إطلاقاً**، وكذلك قائمة الوضع الجديدة. **ولم يرَ العطل أيّ حارس
 * `jsdom`** لأن jsdom لا يفرض Trusted Types — فالثقب كان في القياس لا في الكود وحده.
 * والقاعدة الآن: **صفر مصرف HTML خام** في `content.js` (‏`innerHTML` · `outerHTML` ·
 * `insertAdjacentHTML` · `document.write`)، والبناء بعقد DOM + `textContent`
 * (‏`mkNode`) فلا مسار حقن ولا اعتماد على سياسة الصفحة.
 * ونصّ العدّ مجرَّد التعليقات، فشرحُ القاعدة في تعليق لا يُسقطها. */
/* **القاعدة بيضاء لا سوداء** (تصحيح بعد حكم جاسوس مستقلّ على `2b1d8c2`): العدّ الأول
 * كان يشترط النصّ الحرفيّ (`.innerHTML`) فمرّ **ثقبان يعيدان العطل ميدانياً**:
 *   · `menu['innerHTML'] = '…'` — وصول محسوب بمفتاح حرفيّ ⇒ قِيس حيّاً: القائمة
 *     **لا تُفتح** + `TypeError … TrustedHTML … at toggleWatchMenu`.
 *   · `menu.setHTMLUnsafe('…')` (كروم ١٢٤+) ⇒ قِيس حيّاً: `TypeError … requires
 *     'TrustedHTML'`.
 * فالعدّ الآن **بالأنماط**: كل صيغة تُسند HTML خاماً — حرفيّةً أو محسوبةً أو بمعالج
 * `set*HTML*` — مع خمسة مصارف كلاسيكية. والفحص السلوكي الموازي في
 * `check-extension-i18n-jsdom.cjs` (محاكاة Trusted Types + فتح القائمتين) يمسك
 * الصيغ نفسها في DOM، والمُفسَدان مقيَّسان في الموضعين.
 *
 * **وحكم ثانٍ للجاسوس على `f2d99df` ضبط القاعدة**: كانت **تُفرط** فتُحمرّ أربع حالات
 * سليمة (قراءة `menu.innerHTML` · قراءة محسوبة `T['myHTML']` · `_m['xHTMLish']` ·
 * ونصّ رسالة `'do not use .innerHTML'` — فالتعليقات تُجرَّد **والسلاسل لا**)، ومرّ
 * منها ثقب ثالث: `document['write'](…)` (المفتاح المحسوب كان يشترط انتهاءه بـ`HTML`).
 * فالضبط بثلاث قواعد: ① **الإسناد شرط** في `.innerHTML`/`.outerHTML`/الوصول المحسوب
 * (فالقراءة ليست مصرفاً) · ② **السلاسل تُجرَّد** (`stripLiterals`) قبل مطابقة أنماط
 * الأعضاء والنداءات · ③ الوصول المحسوب يُطابق على نصّ بسلاسله **مع شرط الإسناد**.
 * وللقاعدة **ضوابط ومصارف** مُعلَنة أدناه: صفر مدخل في القاعدة نفسها فشل. */
const HTML_SINKS = [
  { label: 'إسناد `.innerHTML`', re: /\.\s*innerHTML\s*(?:[+\-*/%|&^]|<<|>>|\?\?|\|\||&&)?=(?!=)/ },
  { label: 'إسناد `.outerHTML`', re: /\.\s*outerHTML\s*(?:[+\-*/%|&^]|<<|>>|\?\?|\|\||&&)?=(?!=)/ },
  { label: 'وصول محسوب **مُسنَد** إلى خاصيّة HTML', re: /\[\s*(['"`])[A-Za-z_$]*HTML[A-Za-z_$]*\1\s*\]\s*(?:[+\-*/%|&^]|<<|>>|\?\?|\|\||&&)?=(?!=)/ },
  { label: 'نداء `insertAdjacentHTML(`', re: /\.\s*insertAdjacentHTML\s*\(/ },
  { label: 'نداء `createContextualFragment(`', re: /\.\s*createContextualFragment\s*\(/ },
  { label: 'نداء `set*HTML*()`', re: /\.\s*set[A-Za-z_$]*HTML[A-Za-z_$]*\s*\(/ },
  { label: 'نداء `document.write`/`writeln` (حرفيّاً أو محسوباً)',
    re: /document\s*(?:\.\s*write(?:ln)?|\[\s*(['"`])write(?:ln)?\1\s*\])\s*\(/ },
];
/* الضوابط: كود سليم **يجب أن يمرّ** — كلٌّ إعادة تمثيل لحالةٍ أحمرّت زوراً عند الجاسوس. */
const HTML_CLEAN = [
  ['قراءة `menu.innerHTML` (لا إسناد)', 'const html = menu.innerHTML;'],
  ['قراءة محسوبة `T[\'myHTML\']`', "const v = T['myHTML'];"],
  ['قراءة محسوبة `_m[\'xHTMLish\']`', "const v = _m['xHTMLish'];"],
  ['نصّ رسالة يذكر `.innerHTML`', "toast('do not use .innerHTML');"],
  ['مقارنة على `outerHTML` بلا إسناد', 'if (a.outerHTML === b.outerHTML) return;'],
];
/* والمصارف الحقيقية **يجب أن تُطابق** — وإلا فالقاعدة تقيس الفراغ. */
const HTML_MUST_HIT = [
  ['إسناد `.innerHTML`', "menu.innerHTML = '<b>x</b>';", 'إسناد `.innerHTML`'],
  ['وصول محسوب مُسنَد', "menu['innerHTML'] = '<b>x</b>';", 'وصول محسوب **مُسنَد** إلى خاصيّة HTML'],
  ['معالج `set*HTML*()`', "menu.setHTMLUnsafe('<b>x</b>');", 'نداء `set*HTML*()`'],
  ['`document[\'write\']` المحسوب', "document['write']('<b>x</b>');", 'نداء `document.write`/`writeln` (حرفيّاً أو محسوباً)'],
  ['`insertAdjacentHTML`', "el.insertAdjacentHTML('beforeend', msg);", 'نداء `insertAdjacentHTML(`'],
];
const sinkScan = (text) => {
  const noCom = stripComments(text);
  const noLit = stripLiterals(noCom);
  const hit = new Set();
  for (const s of HTML_SINKS) {
    // ② أنماط الأعضاء/النداءات على نصّ **بلا سلاسل**؛ ③ والمحسوب على نصّ **بسلاسله**
    // (فالمفتاح بين اقتباسين) **مع شرط الإسناد** الذي يحميه من القراءة.
    if (s.re.test(noLit) || s.re.test(noCom)) hit.add(s.label);
  }
  return HTML_SINKS.filter((s) => hit.has(s.label)).map((s) => s.label);
};
const sinksNow = sinkScan(src);
ok(`صفر مصرف HTML خام في content.js (${HTML_SINKS.length} نمطاً مضبوطاً بالإسناد وبلا سلاسل)`,
  sinksNow.length === 0, 'وُجد: ' + (sinksNow.join(' · ') || '—'));
for (const [label, code] of HTML_CLEAN) {
  const seen = sinkScan(code);
  ok(`ضابط سليم يجب ألّا يُطابق: ${label}`, seen.length === 0, 'طابق: ' + seen.join(' · '));
}
for (const [label, code, want] of HTML_MUST_HIT) {
  const seen = sinkScan(code);
  ok(`ومصرف حقيقي يُطابق: ${label}`, seen.includes(want), 'طابق: ' + (seen.join(' · ') || 'لا شيء'));
}
const OPEN_HTML = "    const reprocess = mkNode('button', null, t('menu.reprocess'));";
const sinkMuts = [
  ['هـ١: قائمة النقر الأيمن عادت تُبنى بـ`innerHTML` (العطل الميداني نفسه)',
    src.replace(OPEN_HTML, "    menu.innerHTML = t('menu.reprocess');\n" + OPEN_HTML)],
  ['هـ٢: إدراج HTML عبر `insertAdjacentHTML` في التوست',
    src.replace('    el.textContent = msg;', "    el.insertAdjacentHTML('beforeend', msg);")],
  ['هـ٣: **إسناد** إلى `outerHTML` (والإسناد وحده مصرف؛ القراءة سليمة)',
    src.replace('  function mkNode(tag, css, text) {', "  function mkNode(tag, css, text) {\n    if (!css) document.body.outerHTML = '';")],
  // الثقوب الثلاثة المقيسة على 2b1d8c2 وf2d99df:
  ['هـ٤ (ثقب الجاسوس): `menu[\'innerHTML\'] = …` — وصول محسوب بمفتاح حرفيّ',
    src.replace(OPEN_HTML, "    menu['innerHTML'] = t('menu.reprocess');\n" + OPEN_HTML)],
  ['هـ٥ (ثقب الجاسوس): `menu.setHTMLUnsafe(…)` — معالج كروم ١٢٤+',
    src.replace(OPEN_HTML, "    menu.setHTMLUnsafe(t('menu.reprocess'));\n" + OPEN_HTML)],
  ['هـ٦ (ثقب الجاسوس): `document[\'write\'](…)` — مفتاح محسوب لا ينتهي بـHTML',
    src.replace(OPEN_HTML, "    document['write'](t('menu.reprocess'));\n" + OPEN_HTML)],
];
for (const [label, mutant] of sinkMuts) {
  const fell = mutant !== src ? sinkScan(mutant) : [];
  ok(`مُفسَد ${label}`, mutant !== src);
  ok(`  والحارس يسقط عليه (سقط: ${fell.join(' · ') || 'لا شيء'})`, mutant !== src && fell.length > 0);
}

// ─── ج-١ (0.3.0): ما يُحقن في سياق الصفحة يجب أن يكون web_accessible ───
// `chrome.runtime.getURL('X')` داخل content.js يجلب الأصل في **سياق الصفحة**،
// والمتصفح يرفض الجلب ما لم يعلن المانيفست `web_accessible_resources` له —
// العطل الميداني ج-١ (2026-10-07): أيقونة الطبقة الدوّارة بلا صورة، لأن
// المانيفست بلا المفتاح. الحارس يستخرج كل أصول getURL من content.js
// ويشترط تغطيتها جميعاً، ويُفسَد بحذف المفتاح من المانيفست.
const MANIFEST_FILE = path.resolve(__dirname, '..', 'browser-extension', 'manifest.json');
const extManifest = JSON.parse(fs.readFileSync(MANIFEST_FILE, 'utf8'));
const warEntries = Array.isArray(extManifest.web_accessible_resources)
  ? extManifest.web_accessible_resources
  : [];
const warResources = new Set(
  warEntries.flatMap((r) => (typeof r === 'string' ? [r] : r && Array.isArray(r.resources) ? r.resources : [])),
);
const pageInjected = [...src.matchAll(/chrome\.runtime\.getURL\(\s*['"]([^'"]+)['"]\s*\)/g)].map((m) => m[1]);
ok('ج-١: content.js لا يحقن أصولاً عبر chrome.runtime.getURL (أيقونة SVG مضمّنة — F-P2-03)', pageInjected.length === 0, pageInjected.join(' · '));
ok('ج-١: المانيفست بلا web_accessible_resources (لا أصول إضافية مكشوفة للصفحة — F-P2-03)', warResources.size === 0, [...warResources].join(' · '));
{
  // مُفسَد الذات: إضافة getURL في content.js يجب أن تسقط الفحص.
  const mutatedSrc = src.replace('function observeRoots() {', "function observeRoots() { void chrome.runtime.getURL('icon128.png');");
  const mutInjected = [...mutatedSrc.matchAll(/chrome\.runtime\.getURL\(\s*['"]([^'"]+)['"]\s*\)/g)].map((m) => m[1]);
  ok(`مُفسَد ج-١: إضافة getURL في content.js ⇒ الحارس يسقط (سقط: ${mutInjected.length})`, mutatedSrc !== src && mutInjected.length > 0);
}

/* ── بلاغ المالك 2026-11-24 (عطل «المؤشر جارٍ الجلب لا يتوقف») ─────────────
 * المضخّة تُبلّغ التقدّم (onProg) طوال عملها، والجلسة تبدأ وتضبط الزرّ
 * «⏸ إيقاف» (WATCH_VIEW='watching') بينما المضخّة ما تزال تلحق الوحدات —
 * بلا بوابة الحالة كان النداء التالي يعيد كتابة الزرّ «جارٍ الجلب… X%»
 * فوق حالته فيبدو عالقاً حتى انتهاء المعالجة. البوابة نقية تُقاس هنا. */
{
  const b = extractBlock(src, 'function fetchProgressVisible');
  if (!b) {
    ok('عطل ١: دالة fetchProgressVisible موجودة', false, 'الدالة غائبة عن المشحون');
  } else {
    try {
      const f = new Function(`${b.full} return fetchProgressVisible;`)();
      ok('عطل ١: fetching ⇒ التقدّم يُعرض', f('fetching') === true);
      for (const v of ['watching', 'ready', 'disabled']) {
        ok(`عطل ١: ${v} ⇒ التقدّم لا يُكتب فوق حالته`, f(v) === false);
      }
      // مُفسَد: النسخة العتيقة «التقدّم دائماً» يجب أن تُسقط.
      const always = new Function(b.full.replace("view === 'fetching'", 'true') + ' return fetchProgressVisible;')();
      ok('مُفسَد عطل ١: «التقدّم دائماً» يُسقط الحارس', always('watching') === true && f('watching') === false);
    } catch (e) {
      ok('عطل ١: بناء الدالة النقية', false, String(e));
    }
  }
  // الأسلاك: onProg يمرّ بالبوابة قبل كتابة النصّ (نصّياً — الدالة مغلقة داخل
  // startWatch فلا تُبنى وحدها، وهو أسلوب الحارس مع دوال الحالة).
  const onProgBlock = extractBlock(src, 'const onProg = (p) =>');
  ok('عطل ١: onProg يمرّ ببوابة fetchProgressVisible(WATCH_VIEW) قبل الكتابة',
    !!onProgBlock && onProgBlock.body.includes('fetchProgressVisible(WATCH_VIEW)') &&
    onProgBlock.body.indexOf('fetchProgressVisible(WATCH_VIEW)') < onProgBlock.body.indexOf('textContent'));
  ok('عطل ١: onProg يعود مبكراً على البوابة', !!onProgBlock && /return;/.test(onProgBlock.body));
}

/* ── بلاغ المالك 2026-11-24 (عطل «appendBuffer: SourceBuffer is full» >5 د) ─
 * الإلحاق الأمامي غير المحدود يملأ المخزن الواحد بينما الصوت لم يبدأ (لا
 * موضع تشغيل يُفرَّغ خلفه) ⇒ الخطأ الحرفي الذي رآه المالك. العلاج: إلحاق
 * محدود الأمام (انتظار على الاستهلاك) + هدف اقتطاع نقية لا يهدم ما لم
 * يُسمع بعد من البداية. الدالتان نقيّتان تُبنىان وتُقاسان هنا. */
{
  const need = extractBlock(src, 'function aheadRoomNeeded');
  const trim = extractBlock(src, 'function quotaTrimTarget');
  ok('عطل ٢: الدالتان النقيّتان موجودتان', !!need && !!trim);
  if (need && trim) {
    try {
      const fNeed = new Function(`${need.full} return aheadRoomNeeded;`)();
      ok('عطل ٢: 100 أمام موضع 0 وسقف 90 ⇒ انتظار', fNeed(100, 0, 90) === true);
      ok('عطل ٢: 80 أمام 0 وسقف 90 ⇒ إلحاق', fNeed(80, 0, 90) === false);
      ok('عطل ٢: 240 أمام 150 (فارق 50) ⇒ إلحاق', fNeed(240, 150, 90) === false);
      ok('عطل ٢: 250 أمام 150 (فارق 100) ⇒ انتظار', fNeed(250, 150, 90) === true);
      ok('عطل ٢: قيم غائبة (null/undefined) ⇒ لا انتظار', fNeed(null, null, 90) === false);
      // مُفسَد: سقف مُهمل («انتظر دائماً») يجب أن يُسقط.
      const mutant = new Function(need.full.replace('> maxAhead', '> 0') + ' return aheadRoomNeeded;')();
      ok('مُفسَد عطل ٢: سقف مهمل (فارق 0) ⇒ الحارس يسقط', mutant(240, 150, 90) === true && fNeed(240, 150, 90) === false);

      const fTrim = new Function(`${trim.full} return quotaTrimTarget;`)();
      ok('عطل ٢: تشغيل 200 ونهاية 300 وهامش 30 ⇒ اقتطاع حتى 170', fTrim(200, 300, 30) === 170);
      ok('عطل ٢: تشغيل 20 (≤ الهامش) ⇒ صفر — لا هدم لما لم يُسمع', fTrim(20, 300, 30) === 0);
      ok('عطل ٢: لا موضع تشغيل (0) ⇒ صفر', fTrim(0, 300, 30) === 0);
      ok('عطل ٢: الاقتطاع يتجاوز النهاية ⇒ صفر', fTrim(400, 300, 30) === 0);
      ok('عطل ٢: هامش غائب ⇒ صفر (لا اقتطاع بلا معلَم)', fTrim(200, 300, null) === 0);
    } catch (e) {
      ok('عطل ٢: بناء الدالتين', false, String(e));
    }
  }
  // الأسلاك: المضختان تنتظران بوابة الاستهلاك قبل الإلحاق (نافذة نصّية قبل
  // نداء الإلحاق — التعليمة ليست كتلة بأقواس فيُعذَر استخراجها)، وحارس
  // الامتلاء يقرأ هدف الاقتطاع من الدالة النقية بالهامش الممرَّر.
  const growIdx = src.indexOf('await appendWithQuotaGuard(sb, hexToBytes(f.data), frontSecs)');
  ok('عطل ٢: مضخّة الملف النامي تنتظر aheadRoom قبل الإلحاق',
    growIdx >= 0 && src.slice(Math.max(0, growIdx - 300), growIdx).includes('waitForAheadRoom(sb, frontSecs,'));
  const unitIdx = src.indexOf('await appendUnit(k, bytes)');
  ok('عطل ٢: مضخّة الوحدات تنتظر aheadRoom قبل الإلحاق',
    unitIdx >= 0 && src.slice(Math.max(0, unitIdx - 300), unitIdx).includes('waitForAheadRoom(sb, frontSecs,'));
  const quotaBlock = extractBlock(src, 'async function appendWithQuotaGuard');
  ok('عطل ٢: حارس الامتلاء يقرأ هدف الاقتطاع من quotaTrimTarget', !!quotaBlock && quotaBlock.body.includes('quotaTrimTarget(frontSecs(), end, OVERLAY_KEEP_BEHIND_SECS)'));
}

/* ── طلب المالك 2026-11-24: حقن تلقائي + الزرّ تبديل سماع لا إيقاف ────────
 * (١) اكتمال المعالجة ⇒ startWatch تلقائياً بعلم طيران واحد (لا جلسة
 * مزدوجة من نبضتَي poll). (٢) الزرّ أثناء الجلسة = تبديل معالج⇄أصلي لوهلة
 * لا إيقافاً كاملاً. (٣) enterUnfiltered يوقف الصوت المعالج صراحةً (مسار
 * الزرّ يأتي والفلتر يعمل — بلا الوقف صوتان معاً). الدوال مغلقة داخل
 * الجلسة فالفحوص نصّية بأسلوب الحارس مع دوال الحالة. */
{
  // نقرة زر المشاهدة تحديداً: مرساة النداء الفريدة (المعالج والوضع لنمطَي
  // click آخران قبله — فالنافذة النصّية حول toggleHear هي حصراً معالج المشاهدة).
  const toggleIdx = src.indexOf('WATCH.toggleHear');
  const handlerWin = toggleIdx >= 0 ? src.slice(Math.max(0, toggleIdx - 500), toggleIdx + 120) : '';
  ok('طلب ٥: نقرة الزرّ أثناء الجلسة تُنادي toggleHear لا stopWatch',
    toggleIdx >= 0 && handlerWin.includes("btn.addEventListener('click'") && !handlerWin.includes('stopWatch()'));
  ok('طلب ٥: علم طيران الحقن التلقائي معلن', src.includes('let autoWatchInFlight = false;'));
  const pollBlock = extractBlock(src, 'function poll()');
  ok('طلب ٥: اكتمال poll ⇒ الحقن التلقائي بعلم الطيران بلا جلسة قائمة',
    !!pollBlock && pollBlock.body.includes('autoWatchInFlight') && pollBlock.body.includes('startWatch()'));
  const enterBlock = extractBlock(src, 'const enterUnfiltered = (origin) => {');
  ok('طلب ٥: enterUnfiltered يوقف الصوت المعالج (لا صوتين معاً)',
    !!enterBlock && enterBlock.body.includes('audio.pause()'));
  const returnBlock = extractBlock(src, 'const returnToFiltered = () => {');
  const rdBlock = extractBlock(src, 'function returnDecide');
  const rdFn = rdBlock ? new Function(`${rdBlock.full} return returnDecide;`)() : null;
  ok('طلب ٥ / إ10-ف3: returnToFiltered يفرّق المغطى من غير المغطى عبر returnDecide النقية',
    !!returnBlock && returnBlock.body.includes('returnDecide(') &&
    returnBlock.body.includes('overlayForPosition(now)') &&
    !!rdFn && rdFn(true, true).next === 'filtered' && rdFn(true, false).next === 'paused' && rdFn(false, false).next === 'filtered');
  const toggleBlock = extractBlock(src, 'const toggleHear = () => {');
  ok('طلب ٥: toggleHear يبدّل بالحالة (unfiltered ⇒ عودة، سواه ⇒ أصلي)',
    !!toggleBlock && toggleBlock.body.includes("w.swState === 'unfiltered'"));
  // مُفسَد: نمط النقر العتيق (إيقاف الجلسة كاملةً) يجب أن يكون غائباً —
  // عودته يعني عودَ عطل «الزرّ يوقف» الذي طلبه المالك تغييره.
  ok('مُفسَد طلب ٥: نمط النقر العتيق (if (WATCH) stopWatch()) غائب',
    !src.includes('if (WATCH) stopWatch();'));
}

/* ── طلب المالك 2026-11-24 (>15 د): سقف الصمت لا يقتل تنزيلاً طويلاً ──────
 * الفيديو الطويل قد يتجاوز خمس دقائق **تنزيلاً** قبل أول وحدة/شريحة — فمضيّ
 * تقدّم المهمّة نفسها (running.pct يرتفع على مهمّة الصفحة) يعيد عدّاد
 * الصمت في المضختين، والتجمد (لا وحدة ولا تقدّم) يبقى هو العطل وحده.
 * القرار نقية تُبنى وتُقاس هنا. */
{
  const b = extractBlock(src, 'function runProgressAdvances');
  ok('طلب ٤: الدالة النقية موجودة', !!b);
  if (b) {
    try {
      const f = new Function(`${b.full} return runProgressAdvances;`)();
      ok('طلب ٤: pct يرتفع على مهمّة الصفحة ⇒ يعيد العدّاد', f(0.5, 0.3, true) === true);
      ok('طلب ٤: pct بالقيمة نفسها ⇒ لا إعادة (لا تقدّم)', f(0.5, 0.5, true) === false);
      ok('طلب ٤: pct يتراجع ⇒ لا إعادة', f(0.3, 0.5, true) === false);
      ok('طلب ٤: مهمّة صفحة أخرى ⇒ لا إعادة', f(0.9, 0.3, false) === false);
      ok('طلب ٤: بلا رقم ⇒ لا إعادة', f(undefined, 0.3, true) === false);
      // مُفسَد: إسقاط شرط الارتفاع (كل رقم يكفي) يجب أن يُسقط.
      const mutant = new Function(b.full.replace('pct > lastPct', 'pct >= lastPct') + ' return runProgressAdvances;')();
      ok('مُفسَد طلب ٤: «≥» بدل «>» (التجمد لا يُرصد) ⇒ الحارس يسقط', mutant(0.5, 0.5, true) === true && f(0.5, 0.5, true) === false);
    } catch (e) {
      ok('طلب ٤: بناء الدالة', false, String(e));
    }
  }
  const unitsLoop = extractBlock(src, 'for (let k = startUnit; ; k++)');
  ok('طلب ٤: مضخّة الوحدات تفحص تقدّم المهمّة وتعيد العدّاد',
    !!unitsLoop && unitsLoop.body.includes('runProgressAdvances') && /quiet = 0;\s+lastRunPct = run\.pct;/.test(unitsLoop.body));
  const growWhile = extractBlock(src, 'let lastRunPct = 0;');
  ok('طلب ٤: مضخّة الملف النامي تفحص تقدّم المهمّة أيضاً',
    !!growWhile && growWhile.body.includes('runProgressAdvances'));
}

/* ── بند ٣ (0.3.1): ClipChunkDeck — فكّ قفل Standby + paused الحقيقي + تأخر nextK ─ */
{
  const deck = extractBlock(src, 'function createClipChunkDeck(');
  ok('بند ٣: createClipChunkDeck تحتوي unlockStandby وفكّ قفل slotB بـ data:audio/wav',
    !!deck && deck.body.includes('unlockStandby') && deck.body.includes('data:audio/wav;base64,'));
  ok('بند ٣: audioDeck.play() يستدعي unlockStandby() داخل إيماءة المستخدم',
    !!deck && /play\(\)\s*\{[\s\S]*?unlockStandby\(\);/.test(deck.body));
  ok('بند ٣: get paused() يعكس activeSlot.paused عند !switching',
    !!deck && /get paused\(\)\s*\{\s*return passthrough \? activeSlot\.paused : \(deckPaused \|\| \(!switching && activeSlot\.paused\)\);/.test(deck.body));
  ok('بند ٣: انتهاء المقطع عند غياب nextK يُنادي seekCb فوراً قبل الجلب',
    !!deck && deck.body.includes('if (seekCb && !aborted) seekCb();') && deck.body.includes('recoverPlayback'));
  ok('بند ٣: activateEntry لا يُسكت رفض التشغيل بـ .catch(() => {})',
    !!deck && !/activeSlot\.play\(\)\.catch\(\(\) => \{\}\)/.test(deck.body));
  ok('بند ٣: cachedChunksList يعوّض هامش الدرزة bridgeMargin عند توفر المقطع التالي',
    !!deck && deck.body.includes('bridgeMargin') && deck.body.includes('cache.has(e.k + 1)'));
  ok('بند ٣: activateEntry يرتد إلى oldSlot المفتوح إن رفض standbySlot التشغيل',
    !!deck && deck.body.includes('const failedSlot = activeSlot;') && deck.body.includes('activeSlot = oldSlot;'));
  ok('بند ٣: unlockStandby يفتح standbySlot حتى لو سبق التحميل المسبق عليه',
    !!deck && !deck.body.includes('if (standbyUnlocked || passthrough || slotChunk.has(standbySlot)) return;'));
}

console.log('');
if (failures.length) {
  console.error(`✗ فشل ${failures.length} من ${checks} فحصاً:`);
  failures.forEach((f) => console.error(`   - ${f}`));
  process.exit(1);
}
console.log(`✓ ${checks} فحصاً ناجحاً / 0 فاشل — بوابة واحدة: لا سحب للخلف على صوت يعمل إلا بتأكيد، وإلحاق أمامي فقط.`);
