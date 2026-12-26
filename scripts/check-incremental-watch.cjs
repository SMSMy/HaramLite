#!/usr/bin/env node
/* حارس الدفعة ب — الجلب التدريجي وطبقة الأولوية (node scripts/check-incremental-watch.cjs)
 *
 * **ما يقيسه** (على `content.js` **المشحون نفسه** داخل jsdom بواجهة `chrome`
 * مصنوعة وMediaSource مصنوع — كروم ١٥٣ لا يحترم تحميل الإضافة فلا متصفحاً حقيقياً يُدَّعى):
 *   ① **النموّ**: حلقة الجلب لا تكسر عند `total` المتنامي — شريحته الأولى
 *      (`done:false`, total=2) يتبعها ثانٍ (total=4, `done:true`) ⇒ الناتج
 *      **4 بايتات** كاملة، والسلوك القديم كان يكسر عند `offset >= total`
 *      فيرمي `partialFile` (العلّة نفسها).
 *   ② **الاستسلام المسمّى**: صمتُ كاتبٍ لا ينتهي ⇒ رفض بمفتاح `fetch.stalled`
 *      بعد السقف المعلن (`FETCH_LIMITS.polls` — يُقَصَّر في القياس لا في المنتج).
 *   ③ **إلحاق MSE بالترتيب**: أول `done:false` ⇒ مسار `mse`، والشرائح تُلحق
 *      **بترتيبها** `[1,2]` ثم `[3,4]` و`endOfStream` عند الاكتمال.
 *   ④ **حارس الامتلاء**: `QuotaExceededError` على الإلحاق ⇒ حذف
 *      `[0, التشغيل − 30ث]` **ثم** إعادة الإلحاق (الموضع 45 ⇒ الحذف حتى 15).
 *   ⑤ **التراجع الآمن**: بلا MediaSource ⇒ مسار `full` (انتظار الكامل) رغم
 *      `done:false` — لا استثناء يفلت.
 *   ⑥ **طبقة الأولوية**: `showPriorityOverlay` تبني الطبقة بأيقونة ونصّ وزرّ،
 *      والنقر يرسل `prioritize_page_audio` برقم المقطع ويخفيها.
 *   ⑨ **قرار الطبقة (ج-٢ 0.3.0)**: `overlayDecide` نقية — الأمام يُظهر،
 *      والثبات على المقطع نفسه لا يعيد البناء، **واللحاق يُزيل** (كانت
 *      الإزالة معلّقة على حدث بحث لاحق لا يأتي — العطل الميداني 2026-10-07)،
 *      وتغيّر المقطع يعيد البناء برقمه الجديد.
 *   ⑪ **آلة ج-٣-تحوّل (0.3.0)**: `switchDecide` نقية — جدول الدول الثلاث
 *      كاملاً: مفلتر+غير جاهز ⇒ **إيقاف افتراضي** (§٢-3 المالك: إيقاف لا
 *      استمرار صامت)، متوقف+جاهز ⇒ **استئناف تلقائي**، بلا-فلترة+جاهز ⇒
 *      **تبديل فوري إلى الفلترة** (§٢-2)، وكل حالة قارّة تبقى على حالها.
 *   ⑫ **الجاهزية**: `bufferedCovers` نقية — المخزن يغطي الموضع بهامش تشغيل
 *      آمن (50ms قبل حدّ النطاق — التسليم عند الحدّ نفسه كان يتهيأ)، والفجوة
 *      بين النطاقات والمخزن الفارغ ليستا تغطية — **لا تسليم قبل ما يُسمَع
 *      بلا فرقعة** (تصميم §٣-3).
 *   ⑬ **باب الجلسة**: `gateOpen` نقية — مهمّة وحدات لهذه الصفحة وحدها تفتح
 *      (`watch && mode=="song"` = شرط إنتاج الوحدات نفسه في `bridge.rs`،
 *      و`running.url` يطابق الصفحة بـsameVideo) — فلا جلسة ميتة لمهمّة
 *      `clip` (بلا وحدات عمداً — م٦-ب) ولا لمهمّة حفظ ولا لفيديو آخر.
 *   ⑭ **سلوك الآلة على جلسة حقيقية (jsdom)**: الباب يفتح بلا خريطة (`running`
 *      يطابق الصفحة) ⇒ جلسة وضع-وحدات تنتظر أول وحدة؛ الموضع غير المغطى ⇒
 *      **إيقاف + طبقة بزرّين** («اجعل الأولوية» القائم و«أكمل دون فلترة»
 *      الجديد)؛ الزرّ ⇒ **فك الكتم**؛ جاهزية الموضع ⇒ **تبديل فوري** (كتم
 *      + صوت مفلتر على الموضع نفسه). وكل انتقال يُرسل سطر **سجل مرئي**
 *      (`log` عبر الجسر — §٢-1: لا صمت تشخيصياً بعد اليوم).
 *
 * **والبوابات الرستية لهذه الوحدة**: `running.url/watch/mode` في حالة الجسر
 * (تطابق الصفحة وشرط الوحدات) — و`state_run_done` واعية بالمهمّة الجارية
 * (بعد ج-٥ كان اكتمالُ `last` المحفوظ يُقرأ اكتمالاً للمهمّة الجارية فيقتل
 * مضخّة الوحدات على بابها) — و`dispatch_file` يستقبل مذكرات السجل.
 *
 * **ما لا يقيسه (بصراحة)**: لا متصفحاً حقيقياً ولا يوتيوباً حقيقياً؛ ولا تشغيل
 * المزامنة الكاملة (`startWatch`) على ملف نامٍ — مسار `mse` **ساكن** حتى يُشحن
 * مُنتِج المقاطع (المرحلة ٤)، وتفاعله الحيّ مع آلة المزامنة من نصيب تجربة
 * المالك. وخطّاف `seeking` داخل `startWatch` يقاس بالبنية (عدّاد `on(` في
 * `check-extension-sync`) لا بسلوك هنا.
 *
 * **ومُفسِداته** (selfcheck أدناه — عائلة «الدفعة ب» وما بعدها): الكسر المبكر
 * المعاد · الإلحاق المعكوس · برميز أولوية محرَّف · مرساة مشتقّة · سباق الإقلاع
 * · اللحاق لا يُخفي · القفز للخلف لا تُخدَم · **ج-٣-تحوّل: الإيقاف الافتراضي
 * مُزال (م8) · الاستئناف مُزال (م9) · التبديل مُزال (م10)**.
 */
const fs = require('fs');
const path = require('path');
const { JSDOM } = require('jsdom');

const REPO = path.resolve(__dirname, '..');
const CONTENT = fs.readFileSync(path.join(REPO, 'browser-extension', 'content.js'), 'utf8');
const PAGE = '<!doctype html><html><body><div id="movie_player"><video></video>' +
  '<div class="ytp-right-controls"></div></div></body></html>';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');

let pass = 0;
let fail = 0;
const failures = [];
function report(name, ok, why) {
  if (ok) { pass += 1; console.log('  ✓ ' + name); } else { fail += 1; failures.push(name); console.log('  ✗ ' + name + (why ? ' — ' + why : '')); }
}

/** نسخ MediaSource المصنوعة — تُنشأ داخل نطاق content.js فلا يبلغها القياس
 *  إلّا بالتتبّع من الفئة نفسها (مُنشئها يسجّل `this`). */
const MS_LOG = [];

class FakeSB {
  constructor() {
    this.updating = false;
    this.appended = [];
    this.anchors = [];   // ٤أ/٣: مرساة كل إلحاق (ts + حدود النافذة لحظتها)
    this.removed = [];
    this.throwOnce = false;
    this.buffered = { length: 1, end: () => 10 };
    this.timestampOffset = 0;
    this._ws = 0;
    this._we = Infinity;
    this._l = {};
  }
  get appendWindowStart() { return this._ws; }
  set appendWindowStart(v) {
    if (!(v >= 0 && v < this._we)) throw new TypeError(`Failed to set the 'appendWindowStart' property on 'SourceBuffer': The value provided (${v}) is outside the range [0, ${this._we}).`);
    this._ws = v;
  }
  get appendWindowEnd() { return this._we; }
  set appendWindowEnd(v) {
    if (!(v > this._ws)) throw new TypeError(`Failed to set the 'appendWindowEnd' property on 'SourceBuffer': The value provided (${v}) is not greater than appendWindowStart (${this._ws}).`);
    this._we = v;
  }
  addEventListener(ev, fn) { (this._l[ev] = this._l[ev] || []).push(fn); }
  _fire(ev) { (this._l[ev] || []).slice().forEach((f) => f({})); }
  appendBuffer(bytes) {
    if (this.throwOnce) { this.throwOnce = false; const e = new Error('quota'); e.name = 'QuotaExceededError'; throw e; }
    this.appended.push(Array.from(bytes));
    this.anchors.push({ ts: this.timestampOffset, ws: this.appendWindowStart, we: this.appendWindowEnd });
    this.updating = true;
    queueMicrotask(() => { this.updating = false; this._fire('updateend'); });
  }
  remove(a, b) {
    this.removed.push([a, b]);
    this.updating = true;
    queueMicrotask(() => { this.updating = false; this._fire('updateend'); });
  }
}

class FakeMS {
  constructor() {
    this.readyState = 'closed';
    this.duration = 0;
    this.ended = false;
    this.sourceBuffer = null;
    this._l = {};
    MS_LOG.push(this);
  }
  addEventListener(ev, fn) { (this._l[ev] = this._l[ev] || []).push(fn); }
  _fire(ev) { (this._l[ev] || []).slice().forEach((f) => f({})); }
  static isTypeSupported(mime) { return mime === 'audio/mpeg'; }
  addSourceBuffer() {
    this.sourceBuffer = new FakeSB();
    this.readyState = 'open';
    return this.sourceBuffer;
  }
  endOfStream() { this.ended = true; }
}

/** يبني نافذة يوتيوب مصنوعة، ويحقن `chrome` بـresponder يقيس، ثم يُنفّذ
 *  content.js المشحون ويعيد النافذة وسطح القياس والمُلتقِطات. */
async function makeWindow({ responder, withMSE, src }) {
  MS_LOG.length = 0;
  const dom = new JSDOM(PAGE, { url: 'https://www.youtube.com/watch?v=abc', runScripts: 'outside-only' });
  const w = dom.window;
  const sent = [];
  w.chrome = {
    runtime: {
      lastError: null,
      getURL: (p) => 'chrome-extension://fake/' + p,
      onMessage: { addListener: () => {} },
      sendMessage: (msg, cb) => {
        sent.push(msg);
        if (msg && msg.type === 'native' && responder) {
          Promise.resolve().then(() => responder(msg.message)).then((hostPayload) => {
            cb({ ok: true, resp: hostPayload });
          });
          return;
        }
        cb({ ok: true, resp: { ok: true } });
      },
    },
    storage: {
      local: {
        get: (keys, cb) => { if (typeof cb === 'function') cb({}); },
        set: (obj, cb) => { if (typeof cb === 'function') cb(); },
      },
      onChanged: { addListener: () => {} },
    },
  };
  if (withMSE) w.MediaSource = FakeMS;
  // jsdom لا ينفّذ play إطلاقاً ويُعيد undefined — والمسارات المشحونة تعتمد
  // الوعد (kickAudio → `audio.play().then`) فيرمي TypeError ويُسقط القياس.
  // كروم يعيد وعداً دوماً ⇒ الوعد المُحلَّل هنا أقرب الواقع. (paused يبقى
  // ثابتاً — القياس لا يعتمده، والدلالة على الكتم والحالة.)
  w.HTMLMediaElement.prototype.play = function () { return Promise.resolve(); };
  // jsdom لا ينفّذ createObjectURL — يُستبدل بمُلتقِط يسجّل حجم Blob.
  const blobs = [];
  w.URL.createObjectURL = (blob) => { blobs.push(blob); return 'blob:fake-' + blobs.length; };
  w.eval(src || CONTENT);
  await sleep(0);
  return { w, sent, blobs };
}


/* ── المُفسِدات (بوابة سالبة — النجاح فيها هو أن يسقط الحارس) ──────────────
 * ثلاثة مُفسِدات على content.js **في الذاكرة**، كلٌّ يجب أن يُسقط فحصاً
 * بعينه، وضابطٌ واحد لكلٍّ على النسخ النظيفة مرّ في الأعلى:
 *   م1: الكسر المبكر المعاد (‏`offset >= total ⇒ break`) ⇒ ① يرمي partialFile.
 *   م2: الإلحاق المعكوس ⇒ ③ يرى الترتيب مقلوباً.
 *   م3: رمز الأولوية محرَّف إلى 1 ⇒ ⑥ يقرأ غير ما أرسلته الصفحة.
 *  والتحقق أن المُفسِد غيّر شيئاً فعلاً إلزامي (مُفسِد باطل = نجاح كاذب). */
const MUST_CHANGE = (s2, from, to) => {
  if (!s2.includes(from)) throw new Error('مُفسِد باطل: النصّ الأساس غاب — `' + from.slice(0, 40) + `...`);
  const out = s2.split(from).join(to);
  if (out === s2) throw new Error('مُفسِد باطل: الاستبدال لم يغيّر شيئاً');
  return out;
};
const MUTANTS_B = [
  ['م1: الكسر المبكر المعاد على ملف نامٍ',
    (s2) => MUST_CHANGE(s2,
      '    while (!done) {\n      const f = await sliceAt(offset);',
      '    while (!done) {\n      if (total > 0 && offset >= total) break; // مُفسَد\n      const f = await sliceAt(offset);'),
    async (w2, sent2, blobs2) => { let url2 = null; try { url2 = await hl(w2).fetchPageAudio(null); } catch { return true; }
      void url2;
      // العلّة ليست رمياً بالضرورة: القطع **الصامت** — الطولان متساويان على النصف الأول
      // فلا فحص يُمسكه؛ الدليل الحاسم هو حجم الناتج أقل من الكامل.
      return blobs2.length === 0 || blobs2[0].size !== 4; }],
  ['م2: الإلحاق المعكوس في المضخّة',
    (s2) => MUST_CHANGE(s2, 'await appendWithQuotaGuard(sb, hexToBytes(f.data), frontSecs);',
      'await appendWithQuotaGuard(sb, hexToBytes(f.data).reverse(), frontSecs);'),
    async (w2) => { const grow = (offset) => (offset === 0
        ? { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: false } }
        : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } });
      const opened = await hl(w2).openPageAudio(null, () => 0, () => 30);
      MS_LOG[0]._fire('sourceopen');
      await opened.pump;
      return JSON.stringify(MS_LOG[0].sourceBuffer.appended) !== '[[1,2],[3,4]]'; }],
  ['م3: رمز الأولوية يصل محرَّفاً إلى 1',
    (s2) => MUST_CHANGE(s2, "type: 'prioritize_page_audio', segment }",
      "type: 'prioritize_page_audio', segment: 1 }"),
    async (w2, sent2) => { const video = w2.document.querySelector('video');
      hl(w2).showPriorityOverlay(video, 3);
      const btn = w2.document.querySelector('#haramlite-priority-overlay button');
      btn.click(); await sleep(20);
      const prio = sent2.find((m) => m.type === 'native' && m.message && m.message.type === 'prioritize_page_audio');
      return !!prio && prio.message.segment !== 3; }],
  ['م4: مرساة الوحدة مشتقّة من نهاية المخزن لا من الشبكة',
    (s2) => MUST_CHANGE(s2,
      '        sb.timestampOffset = anchor;',
      '        sb.timestampOffset = (() => { try { return sb.buffered.end(sb.buffered.length - 1); } catch (e) { return anchor; } })(); // مُفسَد: الاشتقاق من السابق'),
    async (w2) => { const video = w2.document.querySelector('video'); video.currentTime = 0;
      const p = await hl(w2).pumpUnits(video, null, () => 0, () => 30);
      MS_LOG[0]._fire('sourceopen');
      await p.pump;
      const A = MS_LOG[0].sourceBuffer.anchors;
      const U = hl(w2).UNIT_SECS;
      return A.length !== 2 || A[0].ts !== 0 || A[1].ts !== U; }],
  ['م5: إعادة فحص الحال عند المشاهدة مُزالة (بقي سباق الإقلاع)',
    (s2) => MUST_CHANGE(s2,
      '      await checkStatusForCurrentVideo();',
      '      // مُفسَد: لا إعادة فحص — الرفض الصامت بقي'),
    async (w2) => {
      // الزرّ يُحقَن على مهل.
      for (let i = 0; i < 25; i++) { if (w2.document.querySelector('#haramlite-yt-watch')) break; await sleep(200); }
      try { w2.document.querySelector('#haramlite-yt-watch').click(); } catch { return true; }
      await sleep(600);
      const toast = w2.document.getElementById('haramlite-toast');
      const txt = toast ? toast.textContent : '';
      return txt.includes('Build the map first') || txt.includes('ابنِ الخريطة');
    }],
  ['م6: إزالة الطبقة عند اللحاق مُزالة (ج-٢ — الطبقة باقية بعد الإدراك)',
    (s2) => MUST_CHANGE(s2,
      "    return { action: current != null ? 'remove' : 'idle', segment: null };",
      "    return { action: current != null ? 'keep' : 'idle', segment: null }; // مُفسَد: اللحاق لا يُخفي"),
    async (w2) => {
      const D = hl(w2).overlayDecide;
      const S = hl(w2).SEGMENT_SECS;
      const r = D(S * 2, S * 5, 6); // اللحاق كان يُزيل — المُفسَد يُبقي
      return !!r && r.action !== 'remove';
    }],
  ['م7: خدمة القفز للخلف مُعطَّلة (ج-٣ — الصمت يعود)',
    (s2) => MUST_CHANGE(s2,
      '          if (!units.some((u) => u.k === k && u.done)) continue;',
      '          if (units.some((u) => u.k === k && u.done)) continue; // مُفسَد: معكوس — لا تُخدم جاهزة'),
    async (w2) => {
      const video = w2.document.querySelector('video');
      video.currentTime = hl(w2).UNIT_SECS * 1.5;
      const p = await hl(w2).pumpUnits(video, null, () => 0, () => 30);
      MS_LOG[0]._fire('sourceopen');
      await sleep(20);
      await p.seekServe(0.2 * hl(w2).UNIT_SECS);
      const A = MS_LOG[0].sourceBuffer.anchors;
      const U = hl(w2).UNIT_SECS;
      return !(A.some((a) => a.ts === 0)); // المُفسَد: مرسى الوحدة 1 غائب
    }],
  // ── ج-٣-تحوّل (0.3.0): مُفسِّد دول الآلة الثلاث — كلٌّ يُسقط ضابط ⑪ ──────
  ['م8: الإيقاف الافتراضي مُزال (§٢-3 — استمرار صامت على موضع غير مفلتر)',
    (s2) => MUST_CHANGE(s2,
      "    return covered\n      ? { next: 'filtered', action: 'none' }\n      : { next: 'paused', action: 'pause' };",
      "    return covered\n      ? { next: 'filtered', action: 'none' }\n      : { next: 'filtered', action: 'none' }; // مُفسَد: لا إيقاف افتراضي"),
    async (w2) => {
      const D = hl(w2).switchDecide;
      const r = D('filtered', false);
      return !!r && r.action !== 'pause';
    }],
  ['م9: الاستئناف التلقائي مُزال (المتوقف لا يستأنف عند الجاهزية)',
    (s2) => MUST_CHANGE(s2,
      "    if (state === 'paused') {\n      return covered\n        ? { next: 'filtered', action: 'resume' }\n        : { next: 'paused', action: 'none' };\n    }",
      "    if (state === 'paused') {\n      return { next: 'paused', action: 'none' }; // مُفسَد: لا استئناف\n    }"),
    async (w2) => {
      const D = hl(w2).switchDecide;
      const r = D('paused', true);
      return !!r && r.action !== 'resume';
    }],
  ['م10: التبديل التلقائي مُزال (بلا فلترة إلى الأبد — §٢-2 يسقط)',
    (s2) => MUST_CHANGE(s2,
      "    if (state === 'unfiltered') {\n      return covered\n        ? { next: 'filtered', action: 'switch' }\n        : { next: 'unfiltered', action: 'none' };\n    }",
      "    if (state === 'unfiltered') {\n      return { next: 'unfiltered', action: 'none' }; // مُفسَد: لا تبديل\n    }"),
    async (w2) => {
      const D = hl(w2).switchDecide;
      const r = D('unfiltered', true);
      return !!r && r.action !== 'switch';
    }],
  ['م11: تجاهل أصل الزرّ في switchDecide ⇒ «اسمع الأصلي» يرتد للفلترة فوراً (عطل ٥-ب)',
    (s2) => MUST_CHANGE(s2,
      "    if (state === 'unfiltered' && origin === 'button') {\n      return covered\n        ? { next: 'unfiltered', action: 'none' }\n        : { next: 'paused', action: 'pause' };\n    }",
      "    if (state === 'unfiltered' && origin === 'button') {\n      return covered ? { next: 'filtered', action: 'switch' } : { next: 'paused', action: 'pause' }; // مُفسَد: يرتد للفلترة\n    }"),
    async (w2) => {
      const D = hl(w2).switchDecide;
      const r = D('unfiltered', true, 'button');
      return !!r && (r.next !== 'unfiltered' || r.action !== 'none');
    }],
  ['م12: تضييق appendWindowStart قبل توسيع appendWindowEnd ⇒ انهيار MSE عند الوحدة الثانية',
    (s2) => MUST_CHANGE(s2,
      "        sb.appendWindowStart = 0;\n        sb.appendWindowEnd = Infinity;\n        sb.appendWindowStart = anchor;",
      "        sb.appendWindowStart = anchor; // مُفسَد: يُضبط قبل توسيع appendWindowEnd"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'page_units') return { ok: true, units: [{ k: 1, done: true }, { k: 2, done: true }], runDone: true };
          if (m.type === 'page_unit') return { ok: true, unit: { k: m.k, total: 2, offset: 0, data: hex([0xA0 + m.k]), done: true } };
          return { ok: true };
        },
        withMSE: true,
        src: mutatedSrc,
      });
      try {
        hl(wm).FETCH_LIMITS.ms = 1;
        const vid = wm.document.querySelector('video');
        if (vid) vid.currentTime = 0;
        const pu = await hl(wm).pumpUnits(vid, null, () => 0, () => 40);
        pu.ms._fire('sourceopen');
        try { await pu.pump; return false; } catch (e) { return /appendWindowStart/.test(String(e)); }
      } finally {
        wm.close();
      }
    }],
  ['م13: returnToFiltered تفحص audio.buffered بعد الاكتمال (`song`) فتعلّق الطبقة بلا machineTick (فرضية 3)',
    (s2) => MUST_CHANGE(s2,
      'const d = returnDecide(!!(w.firstRun && inc), covered);',
      "const d = covered ? { next: 'filtered', action: 'switch' } : { next: 'paused', action: 'pause' }; // مُفسَد: فرضية 3"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'status') return { ok: true, state: { running: null, last: { ok: true, url: 'https://www.youtube.com/watch?v=abc', seconds: 60, kept: [[0, 10]] } } };
          if (m.type === 'result_file') return { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: true } };
          return { ok: true };
        },
        withMSE: false,
        src: mutatedSrc,
      });
      try {
        const audios = [];
        const RealA = wm.Audio;
        wm.Audio = class extends RealA { constructor(...a) { super(...a); Object.defineProperty(this, 'duration', { configurable: true, value: 10 }); Object.defineProperty(this, 'buffered', { configurable: true, value: { length: 1, start: () => 0, end: () => 10 } }); audios.push(this); } };
        let btn = null;
        for (let i = 0; i < 25 && !btn; i++) { await sleep(150); btn = wm.document.querySelector('#haramlite-yt-watch'); }
        if (!btn) return false;
        btn.click();
        await sleep(50);
        if (audios[0]) audios[0].dispatchEvent(new wm.Event('loadedmetadata'));
        await sleep(80);
        const vid = wm.document.querySelector('video');
        if (vid) vid.currentTime = 35;
        btn.click();
        btn.click();
        const lw = hl(wm).liveWatch ? hl(wm).liveWatch() : null;
        return !!(lw && (lw.sw === 'paused' || lw.overlay));
      } finally { wm.close(); }
    }],
  ['م14: checkStatusForCurrentVideo تقارن run.name بدل run.url بعد إعادة التسمية (فرضية 5)',
    (s2) => MUST_CHANGE(s2,
      'if (run && runMatchesVideo(run, location.href) && !BUSY)',
      "if (run && typeof run.name === 'string' && sameVideo(location.href, run.name) && !BUSY) /* مُفسَد: فرضية 5 */"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'status') return { ok: true, state: { last: null, running: { name: 'Renamed Title', url: 'https://www.youtube.com/watch?v=abc', pct: 0.4, stage: 'separate' } } };
          return { ok: true };
        },
        src: mutatedSrc,
      });
      try {
        let proc = null;
        for (let i = 0; i < 25 && !proc; i++) { await sleep(150); proc = wm.document.getElementById('haramlite-yt-proc'); }
        await sleep(50);
        return !proc || !/40%/.test(proc.textContent);
      } finally { wm.close(); }
    }],
  ['م15: stopWatch لا يوقف pumpUnits الجارية عند الإنهاء (فرضية 4أ)',
    (s2) => MUST_CHANGE(s2,
      '    if (w.abortInc) { try { w.abortInc(); } catch { /* gone */ } w.abortInc = null; }\n',
      '    // مُفسَد: فرضية 4أ — المضخّة تواصل الاستطلاع بعد stopWatch\n'),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      let unitPolls = 0;
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'status') return { ok: true, state: { last: null, running: { name: 'T', url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'song', pct: 0.2 } } };
          if (m.type === 'page_units') { unitPolls++; return { ok: true, units: [], runDone: false }; }
          return { ok: true };
        },
        withMSE: true,
        src: mutatedSrc,
      });
      try {
        hl(wm).FETCH_LIMITS.ms = 5;
        hl(wm).FETCH_LIMITS.polls = 200;
        const audios = [];
        const RealA = wm.Audio;
        wm.Audio = class extends RealA { constructor(...a) { super(...a); audios.push(this); } };
        let btn = null;
        for (let i = 0; i < 25 && !btn; i++) { await sleep(150); btn = wm.document.querySelector('#haramlite-yt-watch'); }
        if (!btn) return false;
        btn.click();
        await sleep(50);
        if (MS_LOG[0]) MS_LOG[0]._fire('sourceopen');
        await sleep(30);
        if (audios[0]) audios[0].dispatchEvent(new wm.Event('loadedmetadata'));
        await sleep(50);
        btn.dispatchEvent(new wm.MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
        await sleep(30);
        // أوقف الجلسة عبر yt-navigate-finish ثم راقب استمرار استطلاع page_units
        wm.history.pushState({}, '', '/watch?v=other999');
        wm.dispatchEvent(new wm.Event('yt-navigate-finish'));
        const atStop = unitPolls;
        await sleep(60);
        return unitPolls > atStop + 1;
      } finally { wm.close(); }
    }],
  ['م16: awaitMeta تشغّل مؤقت 15s فوراً قبل وصول أول وحدة (فرضية 4ب)',
    (s2) => MUST_CHANGE(s2,
      "      if (waitReady && typeof waitReady.then === 'function') {",
      "      if (false && waitReady) {"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({ responder: async () => ({ ok: true }), src: mutatedSrc });
      try {
        const fakeAudio = { addEventListener() {} };
        const neverReady = new Promise(() => {});
        try { await hl(wm).awaitMeta(fakeAudio, neverReady, 25); return false; } catch (e) { return /decode|فك|Audio/i.test(String(e)); }
      } finally { wm.close(); }
    }],
  ['م17: foreignPageMedia يقبل وحدات فيديو آخر ⇒ الصوت المفلتر يُجلب من فيديو سابق',
    (s2) => MUST_CHANGE(s2,
      "  function foreignPageMedia(reply, pageUrl) {\n    return !!reply && ('url' in reply) && (!reply.url || !sameVideo(pageUrl, reply.url));\n  }",
      "  function foreignPageMedia() { return false; }"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'page_units') return { ok: true, url: 'https://www.youtube.com/watch?v=OTHER_VID', units: [{ k: 1, done: true }], runDone: false };
          return { ok: true };
        },
        src: mutatedSrc,
      });
      try {
        return await hl(wm).unitsRouteReady() === true;
      } finally { wm.close(); }
    }],
  ['م18: allowFallbackRoutes يسمح بالرجوع إلى وحدات القرص أثناء save أو بعد إلغاء',
    (s2) => MUST_CHANGE(s2,
      '    if (run && (!runMatchesVideo(run, pageUrl) || run.watch === false)) return false;\n',
      '    // مُفسَد: يُبقي fallback متاحاً أثناء مهمة حفظ\n'),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({ responder: async () => ({ ok: true }), src: mutatedSrc });
      try {
        return hl(wm).allowFallbackRoutes({ running: { url: 'https://www.youtube.com/watch?v=abc', watch: false, mode: 'clip' }, last: null }, 'https://www.youtube.com/watch?v=abc') === true;
      } finally { wm.close(); }
    }],
  ['م19: إزالة التشغيل التلقائي عند انتهاء chunk الأول في poll ⇒ ينتظر الفيديو كاملاً',
    (s2) => MUST_CHANGE(s2,
      "      && run.stage !== 'download'\n",
      "      && false\n"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({ responder: async () => ({ ok: true }), src: mutatedSrc });
      try {
        return hl(wm).canProbeFirstChunkAutoWatch({ url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'clip', stage: 'separate' }, 'https://www.youtube.com/watch?v=abc', false, false, false) === false;
      } finally { wm.close(); }
    }],
  ['م20: إزالة إرجاع NaN في clipChunkMapTime ⇒ استئناف كاذب عند التقديم لمقطع غير جاهز',
    (s2) => MUST_CHANGE(s2,
      "  function clipChunkMapTime(entries, tFull) {\n    if (!entries || typeof tFull !== 'number' || !isFinite(tFull)) return NaN;\n    for (const c of entries) {\n      if (!c) continue;\n      if (tFull >= c.fullStart && tFull < c.fullEnd) {\n        return c.fullStart + mapFullToCut(tFull, c.chunkKept);\n      }\n    }\n    for (let i = entries.length - 1; i >= 0; i--) {\n      const c = entries[i];\n      if (!c) continue;\n      if (tFull >= c.fullStart - 0.05 && tFull <= c.fullEnd + 0.05) {\n        return c.fullStart + mapFullToCut(tFull, c.chunkKept);\n      }\n    }\n    return NaN;\n  }",
      "  function clipChunkMapTime(entries, tFull) {\n    if (!entries || typeof tFull !== 'number' || !isFinite(tFull)) return NaN;\n    for (const c of entries) {\n      if (!c) continue;\n      if (tFull >= c.fullStart && tFull < c.fullEnd) {\n        return c.fullStart + mapFullToCut(tFull, c.chunkKept);\n      }\n    }\n    for (let i = entries.length - 1; i >= 0; i--) {\n      const c = entries[i];\n      if (!c) continue;\n      if (tFull >= c.fullStart - 0.05 && tFull <= c.fullEnd + 0.05) {\n        return c.fullStart + mapFullToCut(tFull, c.chunkKept);\n      }\n    }\n    return mapFullToCut(tFull, []);\n  }"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({ responder: async () => ({ ok: true }), src: mutatedSrc });
      try {
        return !Number.isNaN(hl(wm).clipChunkMapTime([{ fullStart: 0, fullEnd: 180, chunkKept: [[0, 100]] }], 250));
      } finally { wm.close(); }
    }],
  ['م21: تعطيل توحيد inFlight في ClipChunkDeck ⇒ جلب مكرر للمقطع نفسه عند التقديم أثناء التحميل المسبق',
    (s2) => MUST_CHANGE(s2,
      "      if (inFlight.has(k)) return inFlight.get(k);\n",
      "      if (false && inFlight.has(k)) return inFlight.get(k);\n"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      let chunk1Fetches = 0;
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'page_clip_chunks') {
            return {
              ok: true,
              runDone: true,
              kept: [[0, 360]],
              chunks: [
                { k: 0, total: 2, fullStart: 0, fullEnd: 180, cutStart: 0, cutEnd: 180, cutDur: 180, contiguous: true, chunkKept: [[0, 180]] },
                { k: 1, total: 2, fullStart: 180, fullEnd: 360, cutStart: 180, cutEnd: 360, cutDur: 180, contiguous: true, chunkKept: [[180, 360]] },
              ],
            };
          }
          if (m.type === 'page_clip_chunk') {
            if (m.k === 1) { chunk1Fetches++; await sleep(80); }
            else await sleep(10);
            return { ok: true, chunk: { k: m.k, total: 2, offset: 0, data: hex([0xC0 + m.k, 0x01]), done: true } };
          }
          return { ok: true };
        },
        src: mutatedSrc,
      });
      try {
        hl(wm).FETCH_LIMITS.ms = 10;
        const vid = wm.document.querySelector('video');
        vid.currentTime = 0;
        const pc = await hl(wm).pumpClipChunks(vid, null, () => 0, () => 360, []);
        await pc.ready;
        await sleep(15);
        await pc.seekServe(200);
        pc.abort();
        await pc.pump.catch(() => {});
        return chunk1Fetches > 1;
      } finally { wm.close(); }
    }],
  ['م22: تعطيل إخلاء LRU في ClipChunkDeck ⇒ نمو غير محدود للمقاطع المخزنة',
    (s2) => MUST_CHANGE(s2,
      "      const drop = evictChunkCacheKeys(lruOrder, keep, CLIP_CACHE_MAX);\n",
      "      const drop = [];\n"),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({
        responder: async (m) => {
          if (m.type === 'page_clip_chunks') {
            const chunks = [0, 1, 2, 3, 4, 5].map((k) => ({
              k, total: 6, fullStart: k * 180, fullEnd: (k + 1) * 180,
              cutStart: k * 180, cutEnd: k * 180 + 120, cutDur: 120,
              contiguous: true, chunkKept: [[k * 180, k * 180 + 120]],
            }));
            return { ok: true, runDone: true, kept: [[0, 960]], chunks };
          }
          if (m.type === 'page_clip_chunk') {
            return { ok: true, chunk: { k: m.k, total: 6, offset: 0, data: hex([0xC0 + m.k, 0x01]), done: true } };
          }
          return { ok: true };
        },
        src: mutatedSrc,
      });
      try {
        hl(wm).FETCH_LIMITS.ms = 10;
        const vid = wm.document.querySelector('video');
        vid.currentTime = 0;
        const pc = await hl(wm).pumpClipChunks(vid, null, () => 0, () => 1080, []);
        await pc.ready;
        for (const tSec of [10, 380, 560, 740, 920]) await pc.seekServe(tSec);
        const len = pc.audioDeck.buffered.length;
        pc.abort();
        return len > 4;
      } finally { wm.close(); }
    }],
  ['م23: مسار mse يتجاهل mapFullToCut ويرجع tFull الخام ⇒ الصوت يسبق الفيديو بفارق الصمت المقصوص',
    (s2) => MUST_CHANGE(s2, 'if (inc && inc.seekServe) return tFull;', 'if (inc) return tFull;'),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const { w: wm } = await makeWindow({ responder: async () => ({ ok: true }), src: mutatedSrc });
      try {
        const v = hl(wm).resolveAudioPos(14.8, [[0, 0.15], [1.35, 199.95]], { mode: 'mse' });
        return Math.abs(v - 13.6) > 0.5;
      } finally { wm.close(); }
    }],
  ['م24: تجاهل produced في openPageAudio ⇒ الملفات المكتملة > 256KB تسلك مسار MSE بدل full',
    (s2) => MUST_CHANGE(s2, 'if (first.done || first.produced === true)', 'if (first.done)'),
    async (_w2, _sent2, _blobs2, mutatedSrc) => {
      const grow = (offset) => (offset === 0
        ? { ok: true, file: { total: 4, offset: 0, data: hex([1, 2]), done: false, produced: true } }
        : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true, produced: true } });
      const { w: wm } = await makeWindow({ responder: async (m) => grow(m.offset), withMSE: true, src: mutatedSrc });
      try {
        const opened = await hl(wm).openPageAudio(null, () => 0, () => 30);
        if (opened && opened.mode === 'mse' && typeof opened.abort === 'function') opened.abort();
        return opened.mode !== 'full';
      } finally { wm.close(); }
    }],
];

async function selfcheck() {
  let caught = 0;
  for (const [label, mutate, expectFall] of MUTANTS_B) {
    const mutated = mutate(CONTENT);
    let statusCalls = 0;
    const { w: w2, sent: sent2, blobs: blobs2 } = await makeWindow({ responder: async (m) => {
      if (m.type === 'status') {
        statusCalls += 1;
        // أول نداء حالة يفشل — محاكاة سباق إقلاع المضيف (مقيسة حيّاً).
        if (statusCalls === 1) return { ok: false, error: 'cold-start' };
        return { ok: true, state: { last: { ok: true, url: 'https://www.youtube.com/watch?v=abc', seconds: 10, kept: [] } } };
      }
      if (m.type === 'page_units') {
        // **مهمّة مكتملة** (runDone صادق من أول استطلاع): سيناريو م5 — مهمّة
        // الفيديو اكتملت والنجدة الوحيدة **إعادة فحص الحال عند النقر**. (ولا
        // وحدات «جاهزة وغير مكتملة» هنا: مع باب ج-٣-تحوّل كانت تفتح جلسة
        // وضع-وحدات وتُخفي ثقب م5 — جلسة صحيحة تسلك طريقاً آخر.)
        return { ok: true, units: [
          { k: 1, total: 2, done: true },
          { k: 2, total: 2, done: true },
        ], runDone: true };
      }
      if (m.type === 'page_unit') {
        return { ok: true, unit: { k: m.k, total: 2, offset: m.offset, data: m.offset > 0 ? '' : hex([0xA0 + m.k, 0x0B + m.k]), done: m.offset > 0 } };
      }
      return m.offset === 0
        ? { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: false } }
        : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } };
    }, withMSE: true, src: mutated });
    const fell = await expectFall(w2, sent2, blobs2, mutated);
    w2.close();
    if (fell) { caught += 1; console.log('  ✅ سقط   ' + label); }
    else { console.log('  ❌ مرّ    ' + label + '  ← ثقب في الحارس'); }
  }
  console.log('الحصيلة السلبية: أسقط ' + caught + ' من ' + MUTANTS_B.length);
  if (caught !== MUTANTS_B.length) { console.error('✗ ثقب: مُفسَد يمرّ من الحارس'); process.exit(1); }
}

const hl = (w) => w.__hlIncremental;

async function main() {

  /* ① النموّ: لا كسر عند total المتنامي — الناتج كامل البايتات. */
  {
    const grow = (offset) => (offset === 0
      ? { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: false } }
      : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } });
    const { w, blobs } = await makeWindow({ responder: async (m) => grow(m.offset) });
    let threw = null;
    let url = null;
    try { url = await hl(w).fetchPageAudio(null); } catch (e) { threw = e; }
    report('① نموّ total بين النداءين ⇒ الناتج كامل (4 بايتات) بلا partialFile',
      !threw && url !== null && blobs.length === 1 && blobs[0].size === 4,
      threw ? ('رمى: ' + threw.message) : ('blobs=' + blobs.length + ' size=' + (blobs[0] && blobs[0].size)));
    w.close();
  }

  /* ② الاستسلام المسمّى: كاتب صامت ⇒ fetch.stalled بعد السقف (مقصوص للقياس). */
  {
    const { w } = await makeWindow({
      responder: async () => ({ ok: true, file: { total: 2, offset: 2, data: '', done: false } }),
    });
    hl(w).FETCH_LIMITS.polls = 2;
    hl(w).FETCH_LIMITS.ms = 1;
    let msg = null;
    try { await hl(w).fetchPageAudio(null); } catch (e) { msg = e.message; }
    report('② كاتب صامت بعد السقف ⇒ رفض بمفتاح fetch.stalled (بلا تعليق)',
      typeof msg === 'string' && (msg.includes('توقّف إنتاج صوت الصفحة') || msg.includes('stopped growing')),
      'وُجد: ' + JSON.stringify(msg));
    w.close();
  }

  /* ③ إلحاق MSE بالترتيب + endOfStream عند الاكتمال. */
  {
    const grow = (offset) => (offset === 0
      ? { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: false } }
      : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } });
    const { w } = await makeWindow({ responder: async (m) => grow(m.offset), withMSE: true });
    const opened = await hl(w).openPageAudio(null, () => 0, () => 30);
    report('③ أول done:false + MediaSource ⇒ مسار mse', !!opened && opened.mode === 'mse',
      'وُجد ' + (opened && opened.mode));
    if (opened && opened.mode === 'mse') {
      const ms = MS_LOG[0];
      ms._fire('sourceopen'); // المستدعي الحقيقي يضبط audio.src فيطلقه المتصفح
      await opened.pump;
      const sb = ms.sourceBuffer;
      report('③ والشرائح تُلحق بترتيبها [1,2] ثم [3,4] وتُنهى القناة',
        !!sb && JSON.stringify(sb.appended) === '[[1,2],[3,4]]' && ms.ended === true,
        sb ? ('append=' + JSON.stringify(sb.appended) + ' ended=' + ms.ended) : 'لا SourceBuffer');
    }
    w.close();
  }

  /* ④ حارس الامتلاء: QuotaExceeded ⇒ حذف [0, تشغيل − 30] ثم إعادة الإلحاق. */
  {
    // الشريحة الثانية متأخّرة قليلاً ليُضبط الرمي بعد اكتمال الإلحاق الأول:
    // الرمي على الإلحاق الثاني (حلقة المضخّة) لا الأول.
    const grow = (offset) => (offset === 0
      ? Promise.resolve({ ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: false } })
      : sleep(30).then(() => ({ ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } })));
    const { w } = await makeWindow({ responder: async (m) => grow(m.offset), withMSE: true });
    const opened = await hl(w).openPageAudio(null, () => 35, () => 30);
    if (opened && opened.mode === 'mse') {
      const ms = MS_LOG[0];
      ms._fire('sourceopen');
      await sleep(10); // الإلحاق الأول اكتمل والمضخّة تنتظر الشريحة الثانية
      ms.sourceBuffer.throwOnce = true; // إلحاق الشريحة الثانية يرمي الامتلاء
      await opened.pump;
      const sb = ms.sourceBuffer;
      // نهاية المخزن المصنوع = 10 والحذف حتى (التشغيل 35 − الهامش 30) = 5
      report('④ امتلاء المخزن ⇒ حذف [0,5] (التشغيل 35 − الهامش 30، أقل من النهاية) ثم الإلحاق كاملاً',
        JSON.stringify(sb.removed) === '[[0,5]]' && JSON.stringify(sb.appended) === '[[1,2],[3,4]]',
        'removed=' + JSON.stringify(sb.removed) + ' append=' + JSON.stringify(sb.appended));
    } else {
      report('④ امتلاء المخزن ⇒ حذف ثم إعادة إلحاق', false, 'المسار ليس mse');
    }
    w.close();
  }

  /* ⑤ التراجع الآمن: بلا MediaSource ⇒ مسار full رغم done:false. */
  {
    const grow = (offset) => (offset === 0
      ? { ok: true, file: { total: 2, offset: 0, data: hex([5, 6]), done: false } }
      : { ok: true, file: { total: 4, offset: 2, data: hex([7, 8]), done: true } });
    const { w, blobs } = await makeWindow({ responder: async (m) => grow(m.offset), withMSE: false });
    let opened = null;
    let threw = null;
    try { opened = await hl(w).openPageAudio(null, () => 0, () => 0); } catch (e) { threw = e; }
    report('⑤ بلا MediaSource ⇒ مسار full والناتج كامل (4 بايتات) بلا استثناء',
      !threw && !!opened && opened.mode === 'full' && blobs.length === 1 && blobs[0].size === 4,
      threw ? ('رمى: ' + threw.message) : JSON.stringify(opened && opened.mode));
    w.close();
  }

  /* ⑥ طبقة الأولوية: البناء + الرسالة برقم المقطع + الإخفاء بعد النقر. */
  {
    const { w, sent } = await makeWindow({ responder: async () => ({ ok: true, order: [3, 4, 5, 6, 1, 2] }) });
    const video = w.document.querySelector('video');
    hl(w).showPriorityOverlay(video, 3);
    const ov = w.document.getElementById('haramlite-priority-overlay');
    const btn = ov ? ov.querySelector('button') : null;
    report('⑥ الطبقة تُبنى بأيقونة ونصّ وزرّ',
      !!ov && !!ov.querySelector('svg, img') && !!btn && (ov.textContent.includes('المعالجة لم تصل إلى هنا بعد') || ov.textContent.includes('Processing has not reached this point yet')),
      ov ? 'بنية ناقصة' : 'الطبقة غائبة');
    if (btn) btn.click();
    await sleep(20);
    const prio = sent.find((m) => m.type === 'native' && m.message && m.message.type === 'prioritize_page_audio');
    report('⑥ والنقر يرسل prioritize_page_audio برقم المقطع ويخفي الطبقة',
      !!prio && prio.message.segment === 3 && !w.document.getElementById('haramlite-priority-overlay'),
      prio ? JSON.stringify(prio.message) : 'لا رسالة');
    w.close();
  }

  /* ⑨ قرار الطبقة (ج-٢ 0.3.0): دالة نقية — إظهار أمام الحدّ، ثبات على المقطع،
     **إزالة عند اللحاق** (النبضة الدورية في `w.drift` تستدعيها بلا حدث بحث)،
     وتحديث الرقم عند تجاوز مقطع جديد. */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true, state: { last: null } }) });
    const D = hl(w).overlayDecide;
    const S = hl(w).SEGMENT_SECS;
    const r1 = D(S * 5 + 3, S * 5, null);
    report('⑨ الأمام (فوق الهامش) يُظهر المقطع التالي',
      !!r1 && r1.action === 'show' && r1.segment === 6, JSON.stringify(r1));
    const r2 = D(S * 5 + 3, S * 5, 6);
    report('⑨ الثبات على المقطع نفسه لا يعيد البناء',
      !!r2 && r2.action === 'keep', JSON.stringify(r2));
    const r3 = D(S * 2, S * 5, 6);
    report('⑨ اللحاق يُزيل الطبقة بلا حدث بحث (ج-٢)',
      !!r3 && r3.action === 'remove', JSON.stringify(r3));
    const r4 = D(S * 2, S * 5, null);
    report('⑨ لا طبقة ولا تجاوز ⇒ idle',
      !!r4 && r4.action === 'idle', JSON.stringify(r4));
    const r5 = D(S * 8 + 3, S * 5, 6);
    report('⑨ تجاوز مقطع جديد يعيد البناء برقمه',
      !!r5 && r5.action === 'show' && r5.segment === 9, JSON.stringify(r5));
    w.close();
  }

  /* ⑩ خدمة القفز (ج-٣ 0.3.0): seekServe تملأ فجوة القفز للخلف من القرص فوراً
     على المرسي المطلق، بإلحاق مُسلسَل لا يزاحم الأمامي، وتتجاهل غير الجاهزة. */
  {
    let served = 0;
    const responder = async (m) => {
      if (m.type === 'page_units') {
        return { ok: true, units: [
          { k: 1, total: 2, done: true },
          { k: 2, total: 2, done: true },
        ], runDone: served > 0 };
      }
      if (m.type === 'page_unit') {
        if (m.k === 1 && m.offset === 0) served += 1;
        return { ok: true, unit: { k: m.k, total: 2, offset: m.offset, data: m.offset > 0 ? '' : hex([0xA0 + m.k, 0x0B + m.k]), done: m.offset > 0 } };
      }
      return { ok: true };
    };
    const { w } = await makeWindow({ responder, withMSE: true });
    const video = w.document.querySelector('video');
    video.currentTime = hl(w).UNIT_SECS * 1.5;   // البدء من الوحدة 2 — الوحدة 1 فجوة القفز
    const p = await hl(w).pumpUnits(video, null, () => 0, () => 30);
    const ms = MS_LOG[0];
    ms._fire('sourceopen');
    await sleep(20);                              // المضخّة تلتقط sourceopen وتُنشئ sb
    await p.seekServe(0.2 * hl(w).UNIT_SECS);     // قفزة للخلف: وحدة الموضع من القرص
    const sb = ms.sourceBuffer;
    const U = hl(w).UNIT_SECS;
    const A = sb.anchors;
    report('⑩ القفز للخلف تُخدَم وحدتها من القرص على مرساها المطلق (ج-٣)',
      A.some((a) => a.ts === 0) && A.some((a) => a.ts === U)
      && JSON.stringify(sb.appended).includes(JSON.stringify([0xA1, 0x0C])),
      'anchors=' + JSON.stringify(A) + ' appended=' + JSON.stringify(sb.appended));
    w.close();
  }

  /* ⑦ وضع الوحدات (٤أ/٣): المراسي **مطلقة من الشبكة** (`ts` = (k−1)·UNIT_SECS
     لا مشتقّة من نهاية سابقة)، ونوافذ الحدود تُضبط قبل كل إلحاق (قتطاع حشو
     الإطار ~20.8ms مُقيس)، والقناة تُنهى عند `runDone` لا عند صمتٍ ظالم. */
  {
    let unitsQueries = 0;
    const responder = async (m) => {
      if (m.type === 'page_units') {
        unitsQueries += 1;
        return { ok: true, units: [
          { k: 1, total: 2, done: true },
          { k: 2, total: 2, done: true },
        ], runDone: unitsQueries > 2 };
      }
      if (m.type === 'page_unit') {
        return { ok: true, unit: { k: m.k, total: 2, offset: m.offset, data: m.offset > 0 ? '' : hex([0xA0 + m.k, 0x0B + m.k]), done: m.offset > 0 } };
      }
      return { ok: true };
    };
    const { w } = await makeWindow({ responder, withMSE: true });
    const video = w.document.querySelector('video');
    video.currentTime = 0;
    const p = await hl(w).pumpUnits(video, null, () => 0, () => 30);
    const ms = MS_LOG[0];
    ms._fire('sourceopen');
    await p.pump;
    const sb = ms.sourceBuffer;
    const U = hl(w).UNIT_SECS;
    const A = sb.anchors;
    report('⑦ الوحدات تُلحق بمراسٍ مطلقة [0, U] ونوافذ الحدود تُضبط والقناة تُنهى عند runDone',
      A.length === 2 && A[0].ts === 0 && A[1].ts === U
      && A[0].ws === 0 && A[0].we === U && A[1].ws === U && A[1].we === 2 * U
      && JSON.stringify(sb.appended) === JSON.stringify([[0xA1, 0x0C], [0xA2, 0x0D]])
      && ms.ended === true,
      'anchors=' + JSON.stringify(A) + ' appended=' + JSON.stringify(sb.appended) + ' ended=' + ms.ended);
    w.close();
  }

  /* ⑧ سباق إقلاع المضيف (مُقاس حيّاً 2026-10-07): فحصُ الحال عند تحميل الصفحة
     يسقط قبل جهوزية قناة الـnative ⇒ مهمّة مكتملة موجودة والمشاهدة تموت
     بـneedMap. الضابط: النقر يعيد فحص الحال فتُفتح المشاهدة رغم السقوط الأول. */
  {
    let statusCalls = 0;
    const responder = async (m) => {
      if (m.type === 'status') {
        statusCalls += 1;
        if (statusCalls === 1) return { ok: false, error: 'cold-start' }; // سباق الإقلاع
        return { ok: true, state: { last: { ok: true, url: 'https://www.youtube.com/watch?v=abc', seconds: 10, kept: [] } } };
      }
      if (m.type === 'result_file') {
        return { ok: true, file: { total: 2, offset: m.offset || 0, data: hex([1, 2]), done: true } };
      }
      if (m.type === 'page_units') return { ok: true, units: [], runDone: true };
      return { ok: true };
    };
    const { w, blobs } = await makeWindow({ responder, withMSE: false });
    await sleep(600); // فحصُ التحميل الساقط تم هنا
    let clickErr = null;
    // الزرّ يُحقَن على مهل — انتظر حتى 5 ثوانٍ.
    let btnSeen = false;
    for (let i = 0; i < 25; i++) {
      if (w.document.querySelector('#haramlite-yt-watch')) { btnSeen = true; break; }
      await sleep(200);
    }
    if (!btnSeen) { report('⑧ سباق إقلاع المضيف ⇒ النقر يعيد فحص الحال فتُفتح المشاهدة', false, 'الزرّ لم يُحقَن'); w.close(); return; }
    try { w.document.querySelector('#haramlite-yt-watch').click(); } catch (e) { clickErr = e; }
    let samples = [];
    for (let i = 0; i < 6; i++) {
      await sleep(500);
      samples.push({
        btn: ((w.document.querySelector('#haramlite-yt-watch') || { textContent: '' }).textContent || '').slice(0, 24),
        toast: ((w.document.getElementById('haramlite-toast') || { textContent: '' }).textContent || '').slice(0, 50),
        blobs: blobs.length,
        audio: w.document.querySelectorAll('audio').length,
      });
    }
    const lastS = samples[samples.length - 1];
    const toast = w.document.getElementById('haramlite-toast');
    const toastTxt = toast ? toast.textContent : '';
    report('⑧ سباق إقلاع المضيف ⇒ النقر يعيد فحص الحال فتُفتح المشاهدة (بلا needMap)',
      clickErr === null && blobs.length === 1 && !toastTxt.includes('Build the map first') && !toastTxt.includes('ابنِ الخريطة'),
      JSON.stringify({ samples, err: clickErr && clickErr.message }));
    w.close();
  }

  /* ⑪ آلة ج-٣-تحوّل: القرار النقي — جدول الدول الثلاث كاملاً (لكل فرع مُفسِّد:
     م8 الإيقاف · م9 الاستئناف · م10 التبديل). */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true, state: { last: null } }) });
    const D = hl(w).switchDecide;
    const r1 = D('filtered', false);
    report('⑪ مفلتر + موضع غير جاهز ⇒ إيقاف افتراضي (§٢-3)',
      !!r1 && r1.next === 'paused' && r1.action === 'pause', JSON.stringify(r1));
    const r2 = D('filtered', true);
    report('⑪ مفلتر + جاهز ⇒ لا انتقال',
      !!r2 && r2.next === 'filtered' && r2.action === 'none', JSON.stringify(r2));
    const r3 = D('paused', false);
    report('⑪ متوقف + غير جاهز ⇒ يبقى متوقفاً',
      !!r3 && r3.next === 'paused' && r3.action === 'none', JSON.stringify(r3));
    const r4 = D('paused', true);
    report('⑪ متوقف + جاهز ⇒ استئناف تلقائي (§٣-3)',
      !!r4 && r4.next === 'filtered' && r4.action === 'resume', JSON.stringify(r4));
    const r5 = D('unfiltered', false);
    report('⑪ بلا فلترة + غير جاهز ⇒ يبقى أصلياً',
      !!r5 && r5.next === 'unfiltered' && r5.action === 'none', JSON.stringify(r5));
    const r6 = D('unfiltered', true);
    report('⑪ بلا فلترة + جاهز ⇒ تبديل فوري إلى الفلترة (§٢-2)',
      !!r6 && r6.next === 'filtered' && r6.action === 'switch', JSON.stringify(r6));
    w.close();
  }

  /* ⑫ الجاهزية (نقية): المخزن يغطي الموضع بهامش تشغيل آمن — لا تسليم عند
     الحدّ نفسه (تهيّؤ فوري) ولا داخل فجوة بين نطاقات. */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true, state: { last: null } }) });
    const C = hl(w).bufferedCovers;
    const R = (ranges) => ({ length: ranges.length, start: (i) => ranges[i][0], end: (i) => ranges[i][1] });
    report('⑫ نطاق يغطي الموضع ⇒ صحيح', C(R([[0, 10]]), 5) === true);
    report('⑫ حدّ النطاق نفسه ليس تغطية (هامش 50ms)',
      C(R([[0, 10]]), 10) === false && C(R([[0, 10]]), 9.9) === true);
    report('⑫ بداية النطاق تُغطى بالتسامح', C(R([[5, 10]]), 4.98) === true);
    report('⑫ فجوة بين النطاقات ⇒ غير مغطى', C(R([[0, 2], [8, 10]]), 5) === false);
    report('⑫ مخزن فارغ ⇒ غير مغطى', C({ length: 0, start: () => 0, end: () => 0 }, 0) === false);
    w.close();
  }

  /* ⑬ باب الجلسة (نقية): مهمّة وحدات لهذه الصفحة وحدها تفتح. */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true }) });
    const G = hl(w).gateOpen;
    const run = (over) => Object.assign(
      { url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'song', stage: 'separate', pct: 0.4 },
      over
    );
    report('⑬ مهمّة مشاهدة-أغنية لنفس الفيديو ⇒ الباب مفتوح',
      G(run({}), 'https://www.youtube.com/watch?v=abc&list=x') === true,
      JSON.stringify(G(run({}), 'https://www.youtube.com/watch?v=abc&list=x')));
    report('⑬ مهمّة مشاهدة-clip لنفس الفيديو ⇒ الباب مفتوح أيضاً',
      G(run({ mode: 'clip' }), 'https://www.youtube.com/watch?v=abc') === true);
    report('⑬ مهمّة وضع مجهول ⇒ مغلق',
      G(run({ mode: 'other' }), 'https://www.youtube.com/watch?v=abc') === false);
    report('⑬ مهمّة حفظ (watch:false) ⇒ مغلق',
      G(run({ watch: false }), 'https://www.youtube.com/watch?v=abc') === false);
    report('⑬ فيديو آخر ⇒ مغلق (sameVideo حارس)',
      G(run({ url: 'https://www.youtube.com/watch?v=other' }), 'https://www.youtube.com/watch?v=abc') === false);
    report('⑬ لا مهمّة جارية ⇒ مغلق',
      G(null, 'https://www.youtube.com/watch?v=abc') === false);
    w.close();
  }

  /* ⑭ سلوك الآلة على جلسة حقيقية (jsdom): الباب يفتح بلا خريطة ⇒ الجلسة تنتظر
     أول وحدة؛ الموضع غير المغطى ⇒ إيقاف + طبقة بزرّين؛ الزرّ ⇒ فك الكتم؛
     جاهزية الموضع ⇒ تبديل فوري (كتم + إقلاع المفلتر). وكل انتقال يُرسل سطر
     سجل مرئي (`log` عبر الجسر — §٢-1). */
  {
    const responder = async (m) => {
      if (m.type === 'status') {
        return { ok: true, state: { last: null, running: {
          name: 'https://www.youtube.com/watch?v=abc',
          url: 'https://www.youtube.com/watch?v=abc',
          stage: 'separate', pct: 0.4, watch: true, mode: 'song',
        } } };
      }
      if (m.type === 'page_units') return { ok: true, units: [], runDone: false };
      return { ok: true };
    };
    const { w, sent } = await makeWindow({ responder, withMSE: true });
    hl(w).FETCH_LIMITS.ms = 1;
    hl(w).FETCH_LIMITS.polls = 500;
    // `new Audio()` لا يُلحق بالمستند ⇒ يُعترض الباني ليلتقط العنصر (جلسة ⑭
    // تحتاج إطلاق loadedmetadata يدوياً وحقن buffered مصنوعاً عند الجاهزية).
    // **ولا يُعتمد على paused في القياس**: jsdom لا ينفّذ play/pause إطلاقاً
    // (paused ثابت) — فالدلالة على الكتم والحالة (sw) وكليهما حقيقيان.
    const RealAudio = w.Audio;
    const audios = [];
    w.Audio = class extends RealAudio { constructor(...a) { super(...a); audios.push(this); } };
    // الحقن على مهلها — أول دورة حقن بعد ثانية (نمط ⑧ نفسه).
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(200); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (!btn) {
      report('⑭ الباب يفتح جلسة وضع-وحدات بلا خريطة، والآلة تدير المواضع غير المفلترة', false, 'الزرّ لم يُحقَن');
      w.close();
    } else {
      btn.click();
      await sleep(60);
      if (MS_LOG[0]) MS_LOG[0]._fire('sourceopen');   // مدة MSE تُضبط ⇒ loadedmetadata يدوياً
      await sleep(30);
      if (audios[0]) audios[0].dispatchEvent(new w.Event('loadedmetadata'));
      await sleep(500);  // الجلسة تُفتح والنبضة الأولى للآلة تجري
      const lw = (() => { try { return hl(w).liveWatch ? hl(w).liveWatch() : null; } catch { return null; } })();
      const ov = w.document.getElementById('haramlite-priority-overlay');
      const ovBtns = ov ? ov.querySelectorAll('button').length : 0;
      const logMsgs = () => sent.filter((m) => m.type === 'native' && m.message && m.message.type === 'log').length;
      report('⑭ الباب يفتح جلسة وضع-وحدات بلا خريطة (لا needMap) والموضع غير المغطى يبني الطبقة بزرّين',
        !!lw && lw.route === 'units' && !!ov && ovBtns === 2 && lw.sw === 'paused',
        JSON.stringify({ lw: lw && { route: lw.route, sw: lw.sw }, ovBtns }));
      report('⑭ وكل انتقال يصل سطر سجل مرئي (بداية + إيقاف على الأقل)',
        logMsgs() >= 2, 'log=' + logMsgs());
      const btn2 = ov ? [...ov.querySelectorAll('button')].find((b) => b.textContent === 'أكمل دون فلترة' || b.textContent === 'Continue unfiltered') : null;
      if (btn2) btn2.click();
      await sleep(400);
      const lw2 = (() => { try { return hl(w).liveWatch(); } catch { return null; } })();
      report('⑭ «أكمل دون فلترة» يفكّ الكتم (§٢-2) — الصوت الأصلي مقصود',
        !!lw2 && lw2.muted === false && lw2.sw === 'unfiltered',
        JSON.stringify(lw2 && { muted: lw2.muted, sw: lw2.sw }));
      // جاهزية الموضع: المخزن المصنوع يغطي الموضع 0 ⇒ النبضة التالية تُبدّل.
      if (audios[0]) {
        Object.defineProperty(audios[0], 'buffered', {
          configurable: true,
          value: { length: 1, start: () => 0, end: () => 10 },
        });
      }
      await sleep(400);
      const lw3 = (() => { try { return hl(w).liveWatch(); } catch { return null; } })();
      report('⑭ جاهزية الموضع ⇒ تبديل فوري: كتم + العودة إلى الفلترة (بلا فرقعة — المخزن يغطي)',
        !!lw3 && lw3.muted === true && lw3.sw === 'filtered',
        JSON.stringify(lw3 && { muted: lw3.muted, sw: lw3.sw }));
      report('⑭ وسطر التبديل في السجل المرئي (زمن التبديل مقيس)',
        logMsgs() >= 4, 'log=' + logMsgs());
      w.close();
    }
  }

  /* ⑮ جدول switchDecide لأصل الزرّ (إ2 / عطل ٥-ب): يبقى غير مفلتر ما دام مغطى، ويتوقف عند الفجوة. */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true, state: { last: null } }) });
    const D = hl(w).switchDecide;
    const bCov = D('unfiltered', true, 'button');
    report('⑮ أصل الزرّ + موضع مغطى ⇒ يبقى unfiltered بلا ارتداد (§عطل ٥-ب)',
      !!bCov && bCov.next === 'unfiltered' && bCov.action === 'none', JSON.stringify(bCov));
    const bGap = D('unfiltered', false, 'button');
    report('⑮ أصل الزرّ + فجوة غير مغطاة ⇒ يوقف ويعيد الكتم',
      !!bGap && bGap.next === 'paused' && bGap.action === 'pause', JSON.stringify(bGap));
    const oCov = D('unfiltered', true, 'overlay');
    report('⑮ أصل الطبقة + موضع مغطى ⇒ يبدّل للفلترة كالأصل',
      !!oCov && oCov.next === 'filtered' && oCov.action === 'switch', JSON.stringify(oCov));
    w.close();
  }

  /* ⑯ جلسة jsdom حيّة: نقر «اسمع الأصلي لوهلة» على موضع مغطى يصمد بعد >500ms، والنقر الثاني يعيد للفلترة، والفجوة تُوقِف وتعيد الكتم والزرّ. */
  {
    const responder = async (m) => {
      if (m.type === 'status') {
        return { ok: true, state: { last: null, running: {
          name: 'https://www.youtube.com/watch?v=abc',
          url: 'https://www.youtube.com/watch?v=abc',
          stage: 'separate', pct: 0.4, watch: true, mode: 'song',
        } } };
      }
      if (m.type === 'page_units') return { ok: true, units: [], runDone: false };
      return { ok: true };
    };
    const { w } = await makeWindow({ responder, withMSE: true });
    hl(w).FETCH_LIMITS.ms = 1;
    hl(w).FETCH_LIMITS.polls = 500;
    const RealAudio = w.Audio;
    const audios = [];
    w.Audio = class extends RealAudio { constructor(...a) { super(...a); audios.push(this); } };
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(200); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (!btn) {
      report('⑯ الزرّ يُحقَن لقياس الصمود والارتداد', false, 'الزرّ لم يُحقَن');
      w.close();
    } else {
      btn.click();
      await sleep(60);
      if (MS_LOG[0]) MS_LOG[0]._fire('sourceopen');
      await sleep(30);
      if (audios[0]) {
        Object.defineProperty(audios[0], 'buffered', { configurable: true, value: { length: 1, start: () => 0, end: () => 10 } });
        audios[0].dispatchEvent(new w.Event('loadedmetadata'));
      }
      await sleep(350);
      const watchTxtBefore = btn.textContent;
      btn.click(); // دخول بأصل الزرّ على موضع مغطى [0..10]
      await sleep(600); // > دورتَي machineTick (250ms × 2)
      const lwStay = (() => { try { return hl(w).liveWatch(); } catch { return null; } })();
      const btnTextUnf = btn.textContent;
      report('⑯ بعد النقر على موضع مغطى + 600ms: يبقى unfiltered (button) ومفكوك الكتم وتبدّل نص الزرّ',
        !!lwStay && lwStay.sw === 'unfiltered' && lwStay.swOrigin === 'button' && lwStay.muted === false && btnTextUnf !== watchTxtBefore,
        JSON.stringify({ lwStay, watchTxtBefore, btnTextUnf }));
      btn.click(); // نقرة ثانية تعود للفلترة فوراً
      await sleep(150);
      const lwBack = (() => { try { return hl(w).liveWatch(); } catch { return null; } })();
      report('⑯ النقرة الثانية تعود فوراً إلى filtered (overlay) ومكتوم الصوت ونص المراقبة',
        !!lwBack && lwBack.sw === 'filtered' && lwBack.swOrigin === 'overlay' && lwBack.muted === true && btn.textContent === watchTxtBefore,
        JSON.stringify({ lwBack, btnText: btn.textContent }));
      btn.click(); // دخول ثالث ثم الانتقال إلى فجوة غير مغطاة
      await sleep(100);
      const vid = w.document.querySelector('video');
      if (vid) vid.currentTime = 25;
      await sleep(400);
      const lwGap = (() => { try { return hl(w).liveWatch(); } catch { return null; } })();
      report('⑯ دخول فجوة غير مغطاة أثناء أصلي-الزرّ ⇒ يتوقف ويعيد الكتم وتظهر الطبقة ويرجع الزرّ',
        !!lwGap && lwGap.sw === 'paused' && lwGap.swOrigin === 'overlay' && lwGap.muted === true && lwGap.overlay === true && btn.textContent === watchTxtBefore,
        JSON.stringify({ lwGap, btnText: btn.textContent }));
      w.close();
    }
  }

  /* ⑰ قيد W3C MSE على appendWindow: تشغيل وحدتَي k0 ثم k0+1 (1-أساس) ثم طلب عكسي seekServe(0) ⇒ k=1 بلا أي TypeError. */
  {
    let allowEnd = false;
    let vidRef = null;
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'page_units') {
          const kStart = hl(w).unitAt((vidRef && vidRef.currentTime) || 60);
          return {
            ok: true,
            units: [{ k: 1, done: true }, { k: kStart, done: true }, { k: kStart + 1, done: true }],
            runDone: allowEnd,
          };
        }
        if (m.type === 'page_unit') {
          return { ok: true, unit: { k: m.k, total: 2, offset: 0, data: hex([0xB0 + m.k, 0x01]), done: true } };
        }
        return { ok: true };
      },
      withMSE: true,
    });
    hl(w).FETCH_LIMITS.ms = 1;
    hl(w).FETCH_LIMITS.polls = 100;
    vidRef = w.document.querySelector('video');
    if (vidRef) vidRef.currentTime = 60;
    let err = null;
    const pu = await hl(w).pumpUnits(vidRef, null, () => 0, () => 90);
    pu.ms._fire('sourceopen');
    try {
      for (let i = 0; i < 40 && (!pu.ms.sourceBuffer || pu.ms.sourceBuffer.anchors.length < 2); i++) await sleep(10);
      await pu.seekServe(0);
      allowEnd = true;
      await pu.pump;
    } catch (e) { err = e; }
    const sb = pu.ms.sourceBuffer;
    const a = sb ? sb.anchors : [];
    const hasForwardAndReverse = a.length >= 3 && a[1].ws > a[0].ws && a[2].ws === 0;
    report('⑰ التتابع الأمامي والقفز العكسي يحفظان 0 <= appendWindowStart < appendWindowEnd بلا أخطاء',
      !err && hasForwardAndReverse && a.every((x) => x.ws >= 0 && x.ws < x.we),
      err ? err.message : JSON.stringify(a));
    w.close();
  }

  /* ⑱ فرضية 3: returnDecide + العودة من الأصلي بعد الاكتمال في وضع song (بلا machineTick) ⇒ تعود filtered بلا طبقة دائمة. */
  {
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'status') return { ok: true, state: { running: null, last: { ok: true, url: 'https://www.youtube.com/watch?v=abc', seconds: 60, kept: [[0, 10]] } } };
        if (m.type === 'result_file') return { ok: true, file: { total: 2, offset: 0, data: hex([1, 2]), done: true } };
        return { ok: true };
      },
      withMSE: false,
    });
    const RD = hl(w).returnDecide;
    const dPost = RD(false, false);
    const dFirst = RD(true, false);
    report('⑱ returnDecide نقية: بعد الاكتمال تعود filtered حتى مع !covered، وأول معالجة تتوقف',
      dPost.next === 'filtered' && dPost.action === 'switch' && dFirst.next === 'paused' && dFirst.action === 'pause',
      JSON.stringify({ dPost, dFirst }));
    const audios = [];
    const RealA = w.Audio;
    w.Audio = class extends RealA { constructor(...a) { super(...a); Object.defineProperty(this, 'duration', { configurable: true, value: 10 }); Object.defineProperty(this, 'buffered', { configurable: true, value: { length: 1, start: () => 0, end: () => 10 } }); audios.push(this); } };
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(150); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (!btn) {
      report('⑱ جلسة song مكتملة: العودة من الأصلي عند t>cutDur لا تعلق بالطبقة', false, 'الزرّ لم يُحقن');
    } else {
      btn.click();
      await sleep(50);
      if (audios[0]) audios[0].dispatchEvent(new w.Event('loadedmetadata'));
      await sleep(80);
      const vid = w.document.querySelector('video');
      if (vid) vid.currentTime = 35;
      btn.click();
      btn.click();
      const lw = hl(w).liveWatch ? hl(w).liveWatch() : null;
      report('⑱ جلسة song مكتملة: العودة من الأصلي عند t>cutDur تعود filtered بلا طبقة (فرضية 3)',
        !!lw && lw.sw === 'filtered' && lw.overlay === false, JSON.stringify(lw));
    }
    w.close();
  }

  /* ⑲ فرضية 5: runMatchesVideo + checkStatusForCurrentVideo تتابع المهمّة الجارية عبر run.url بعد إعادة تسمية run.name. */
  {
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'status') return { ok: true, state: { last: null, running: { name: 'My Video Title', url: 'https://www.youtube.com/watch?v=abc', pct: 0.4, stage: 'separate' } } };
        return { ok: true };
      },
    });
    const RM = hl(w).runMatchesVideo;
    report('⑲ runMatchesVideo نقية: تطابق run.url رغم تغيّر run.name، مع سقوط خلفي للقديم',
      RM({ name: 'Title', url: 'https://www.youtube.com/watch?v=abc' }, 'https://www.youtube.com/watch?v=abc&t=12') === true
      && RM({ name: 'Title', url: 'https://www.youtube.com/watch?v=other' }, 'https://www.youtube.com/watch?v=abc') === false
      && RM({ name: 'https://www.youtube.com/watch?v=abc' }, 'https://www.youtube.com/watch?v=abc') === true);
    let proc = null;
    for (let i = 0; i < 25 && !proc; i++) { await sleep(150); proc = w.document.getElementById('haramlite-yt-proc'); }
    await sleep(50);
    report('⑲ checkStatusForCurrentVideo تستأنف التقدّم بعد إعادة التسمية (فرضية 5)',
      !!proc && /40%/.test(proc.textContent), proc ? proc.textContent : 'لا زر');
    w.close();
  }

  /* ⑳ فرضية 4أ+4ب: abort() يوقف استطلاع pumpUnits/pumpMediaSource، وawaitMeta تؤجّل المهلة حتى وصول الوحدة الأولى. */
  {
    let polls = 0, slices = 0, allowUnit1 = false;
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'page_units') {
          polls++;
          return allowUnit1
            ? { ok: true, units: [{ k: 1, done: true }], runDone: false }
            : { ok: true, units: [], runDone: false };
        }
        if (m.type === 'page_unit') {
          return { ok: true, unit: { k: 1, total: 2, offset: 0, data: hex([0xAA, 0xBB]), done: true } };
        }
        if (m.type === 'result_file') {
          slices++;
          return { ok: true, file: { total: 10, offset: m.offset || 0, data: '', done: false } };
        }
        return { ok: true };
      },
      withMSE: true,
    });
    hl(w).FETCH_LIMITS.ms = 5;
    hl(w).FETCH_LIMITS.polls = 500;
    const vid = w.document.querySelector('video');
    vid.currentTime = 0;
    const pu = await hl(w).pumpUnits(vid, null, () => 0, () => 30);
    MS_LOG[0]._fire('sourceopen');
    await sleep(30);
    const fakeAudio = { addEventListener() {} };
    let metaOutcome = 'pending';
    const metaP = hl(w).awaitMeta(fakeAudio, pu.ready, 35).then(() => { metaOutcome = 'resolved'; }, (e) => { metaOutcome = e.message; });
    await sleep(75); // ضعف مهلة 35ms قبل وصول الوحدة 1 ⇒ يجب أن تبقى معلَّقة
    const pendingBeforeUnit1 = metaOutcome === 'pending';
    allowUnit1 = true;
    for (let i = 0; i < 40 && metaOutcome === 'pending'; i++) await sleep(15);
    const rejectedAfterUnit1 = metaOutcome !== 'pending';
    void metaP;
    pu.abort();
    const pollsAtAbort = polls;
    let pumpErr = null;
    try { await pu.pump; } catch (e) { pumpErr = e; }
    await sleep(40);
    const pm = await hl(w).pumpMediaSource({ offset: 0, total: 10, data: hex([1, 2]), done: false }, null, () => 0, () => 20);
    MS_LOG[1]._fire('sourceopen');
    await sleep(30);
    pm.abort();
    const slicesAtAbort = slices;
    try { await pm.pump; } catch (e) { pumpErr = pumpErr || e; }
    await sleep(40);
    report('⑳ awaitMeta لا تسقط قبل وصول الوحدة الأولى وتُسقط بعد المهلة عند تجمّد فك الترميز (فرضية 4ب)',
      pendingBeforeUnit1 && rejectedAfterUnit1, JSON.stringify({ pendingBeforeUnit1, rejectedAfterUnit1, metaOutcome }));
    report('⑳ abort() يوقف pumpUnits وpumpMediaSource فوراً وبلا رمي fetch.stalled (فرضية 4أ)',
      !pumpErr && polls === pollsAtAbort && slices <= slicesAtAbort + 1,
      JSON.stringify({ pumpErr: pumpErr && pumpErr.message, polls, pollsAtAbort, slices, slicesAtAbort }));
    w.close();
  }

  /* ㉑ مضخّة clip بمشغّل ClipChunkDeck (خيار أ): مقاطع غير متّصلة + NaN للمفقود + منع تكرار inFlight + LRU 4 + أولوية + تبديل سلس. */
  {
    let includeAll = false;
    let done = false;
    const chunkFetchCount = new Map();
    const made = await makeWindow({
      responder: async (m) => {
        if (m.type === 'page_clip_chunks') {
          const two = [
            { k: 0, total: 6, fullStart: 0, fullEnd: 180, cutStart: 0, cutEnd: 100, cutDur: 100, contiguous: true, chunkKept: [[0, 100]] },
            { k: 2, total: 6, fullStart: 360, fullEnd: 540, cutStart: 360, cutEnd: 420, cutDur: 60, contiguous: false, chunkKept: [[360, 420]] },
          ];
          const six = [0, 1, 2, 3, 4, 5].map((k) => ({
            k, total: 6, fullStart: k * 180, fullEnd: (k + 1) * 180,
            cutStart: k * 180, cutEnd: k * 180 + (k === 0 ? 100 : 120), cutDur: k === 0 ? 100 : 120,
            contiguous: true, chunkKept: [[k * 180, k * 180 + (k === 0 ? 100 : 120)]],
          }));
          return { ok: true, runDone: done, kept: [[0, 100]], chunks: includeAll ? six : two };
        }
        if (m.type === 'page_clip_chunk') {
          chunkFetchCount.set(m.k, (chunkFetchCount.get(m.k) || 0) + 1);
          await sleep(25);
          return { ok: true, chunk: { k: m.k, total: 6, offset: 0, data: hex([0xC0 + m.k, 0x01]), done: true } };
        }
        return { ok: true };
      },
    });
    const { w, sent } = made;
    const audios = made.audios || [];
    const revoked = [];
    if (w.URL && typeof w.URL.revokeObjectURL === 'function') {
      const origRevoke = w.URL.revokeObjectURL.bind(w.URL);
      w.URL.revokeObjectURL = (u) => { revoked.push(u); return origRevoke(u); };
    } else {
      if (!w.URL) w.URL = {};
      w.URL.revokeObjectURL = (u) => { revoked.push(u); };
    }
    hl(w).FETCH_LIMITS.ms = 120;
    hl(w).FETCH_LIMITS.polls = 200;
    const vid = w.document.querySelector('video');
    vid.currentTime = 0;
    const keptArr = [];
    const pc = await hl(w).pumpClipChunks(vid, null, () => 0, () => 1080, keptArr);
    await pc.ready;

    // 1) k=0 جاهز، k=1 مفقود => mapTime(250) يجب أن يعيد NaN لا استئنافاً كاذباً، وkept يغطي الفجوة [180, 360].
    const mapped0 = pc.mapTime(50);
    const mappedMissing = pc.mapTime(250);
    const coveredMissing = hl(w).bufferedCovers(pc.audioDeck.buffered, mappedMissing);
    const hasBridgeKept = keptArr.some(([a, b]) => Math.abs(a - 180) < 0.01 && Math.abs(b - 360) < 0.01);

    // 2) التقديم المتزامن إلى k=2 لا يرسل طلب page_clip_chunk أكثر من مرة (inFlight dedup).
    await Promise.all([pc.seekServe(380), pc.seekServe(380)]);
    const dedupFetch2 = chunkFetchCount.get(2) || 0;
    const mappedOop = pc.mapTime(380);
    const readyAt400 = pc.diskReadyAt(400);

    // 3) التقديم بعيداً إلى 3600 (مقطع غير جاهز وrunDone=false) يرسل أولوية تلقائية للمقطع.
    await pc.seekServe(3600);
    await sleep(480);
    const expectedSeg = hl(w).chunkPrioritySegment(3600);
    const autoPrioSent = sent.some((m) => m && m.message && m.message.type === 'prioritize_page_audio' && m.message.segment === expectedSeg);

    // 4) تفعيل المقاطع 0..5: فحص التبديل السلس k=0 -> k=1 ثم حد LRU <= 4 مع revokeObjectURL.
    includeAll = true;
    await pc.seekServe(10);
    for (let i = 0; i < 15 && audios.filter((a) => !!a.src).length < 2; i++) await sleep(20);
    let handoffOk = true;
    const slot0 = audios.find((a) => !!a.src);
    if (slot0) {
      slot0.dispatchEvent(new w.Event('ended'));
      await sleep(30);
      handoffOk = pc.audioDeck.currentTime >= 180 && pc.audioDeck.currentTime < 360;
    }
    for (const tSec of [550, 730, 910]) await pc.seekServe(tSec);
    const lruLen = pc.audioDeck.buffered.length;
    done = true;
    pc.abort();
    await pc.pump.catch(() => {});

    report('㉑ ClipChunkDeck: يغطي المفقود بـNaN، يوحّد inFlight، يحد LRU بـ4 مع revokeObjectURL، ويرسل أولوية تلقائية',
      Math.abs(mapped0 - 50) < 1e-6 &&
      Number.isNaN(mappedMissing) &&
      coveredMissing === false &&
      hasBridgeKept &&
      dedupFetch2 === 1 &&
      Math.abs(mappedOop - 380) < 1e-6 &&
      readyAt400 === true &&
      autoPrioSent &&
      handoffOk &&
      lruLen <= 4 &&
      revoked.length >= 1,
      JSON.stringify({ mapped0, mappedMissing, coveredMissing, hasBridgeKept, dedupFetch2, mappedOop, readyAt400, expectedSeg, autoPrioSent, handoffOk, lruLen, revokedCount: revoked.length }));
    w.close();
  }

  /* ㉒ البحث بعد اكتمال المعالجة (أو فوق مقاطع جاهزة على القرص) لا يُومض «المعالجة لم تصل هنا بعد». */
  {
    let runFinished = false;
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'status') {
          return {
            ok: true,
            state: {
              last: null,
              running: { name: 'T', url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'song', pct: 0.4 },
            },
          };
        }
        if (m.type === 'page_units') {
          return runFinished
            ? { ok: true, units: [{ k: 1, total: 2, done: true }, { k: 136, total: 2, done: true }], runDone: true }
            : { ok: true, units: [], runDone: false };
        }
        if (m.type === 'page_unit') {
          return { ok: true, unit: { k: m.k, total: 2, offset: 0, data: hex([0xA1, 0xB2]), done: true } };
        }
        return { ok: true };
      },
      withMSE: true,
    });
    hl(w).FETCH_LIMITS.ms = 5;
    hl(w).FETCH_LIMITS.polls = 500;
    const RealAudio = w.Audio;
    const audios = [];
    w.Audio = class extends RealAudio { constructor(...a) { super(...a); audios.push(this); } };
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(150); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (!btn) {
      report('㉒ غاب الزرّ في اختبار عدم الوميض', false, 'no btn');
      w.close();
    } else {
      btn.click();
      await sleep(50);
      if (MS_LOG[0]) MS_LOG[0]._fire('sourceopen');
      await sleep(30);
      if (audios[0]) audios[0].dispatchEvent(new w.Event('loadedmetadata'));
      await sleep(400);
      const ovBefore = !!w.document.getElementById('haramlite-priority-overlay');
      // الآن يكتمل الإنتاج وتكون الوحدة على القرص (لم تُلحَق في buffered بعد): القفز إلى 10:00 (600ث) لا يُومض الطبقة.
      runFinished = true;
      if (audios[0]) {
        Object.defineProperty(audios[0], 'buffered', { configurable: true, value: { length: 0, start: () => 0, end: () => 0 } });
      }
      await sleep(60);
      const vid = w.document.querySelector('video');
      if (vid) vid.currentTime = 600;
      if (vid) vid.dispatchEvent(new w.Event('seeking'));
      await sleep(400);
      const ovAfter = !!w.document.getElementById('haramlite-priority-overlay');
      report('㉒ الموضع غير المُنتج يُظهر الطبقة، أمّا الموضع الجاهز على القرص فلا يُومض الطبقة أثناءseek',
        ovBefore === true && ovAfter === false,
        JSON.stringify({ ovBefore, ovAfter }));
      w.close();
    }
  }

  /* ㉓ حارس ملكيّة الفيديو: unitsRouteReady/clipRouteReady وstartWatch ترفض وحدات/مقاطع
     فيديو آخر أو url:null أو حالات save/cancelled. */
  {
    let hostUnitsResp = { ok: true, url: 'https://www.youtube.com/watch?v=PREV_VID', units: [{ k: 1, done: true }], runDone: false };
    let hostChunksResp = { ok: true, url: null, chunks: [{ k: 0, total: 1, fullStart: 0, fullEnd: 10, cutStart: 0, cutEnd: 10, cutDur: 10, contiguous: true, chunkKept: [[0, 10]] }], kept: [], runDone: false };
    let hostStatus = { ok: true, state: { running: { url: 'https://www.youtube.com/watch?v=abc', watch: false, mode: 'clip' }, last: null } };
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'page_units') return hostUnitsResp;
        if (m.type === 'page_clip_chunks') return hostChunksResp;
        if (m.type === 'status') return hostStatus;
        return { ok: true };
      },
    });
    const prevRejected = await hl(w).unitsRouteReady();
    const nullRejected = await hl(w).clipRouteReady();
    hostUnitsResp = { ok: true, url: 'https://www.youtube.com/watch?v=abc&list=PL1', units: [{ k: 1, done: true }], runDone: false };
    hostChunksResp = { ok: true, url: 'https://youtu.be/abc', chunks: hostChunksResp.chunks, kept: [], runDone: false };
    const sameUnitsOk = await hl(w).unitsRouteReady();
    const sameChunksOk = await hl(w).clipRouteReady();
    const saveBlocked = hl(w).allowFallbackRoutes(hostStatus.state, 'https://www.youtube.com/watch?v=abc');
    const cancelledBlocked = hl(w).allowFallbackRoutes({ running: null, last: { ok: false, code: 'cancelled_by_user' } }, 'https://www.youtube.com/watch?v=abc');
    const sameWatchAllowed = hl(w).allowFallbackRoutes({ running: { url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'song' }, last: null }, 'https://www.youtube.com/watch?v=abc');

    // حتى لو سرّب المضيف وحدات بلا حقل url أثناء مهمة حفظ (watch:false)، الزرّ يرفض بدء المشاهدة.
    hostUnitsResp = { ok: true, units: [{ k: 1, done: true }], runDone: false };
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(100); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (btn) btn.click();
    await sleep(80);
    const lwSave = (() => { try { return hl(w).liveWatch ? hl(w).liveWatch() : null; } catch { return null; } })();
    report('㉓ وحدات/مقاطع فيديو سابق أو ملغى أو save تُرفض، وتُقبل لنفس الفيديو',
      prevRejected === false && nullRejected === false && sameUnitsOk === true && sameChunksOk === true &&
      saveBlocked === false && cancelledBlocked === false && sameWatchAllowed === true && !lwSave,
      JSON.stringify({ prevRejected, nullRejected, sameUnitsOk, sameChunksOk, saveBlocked, cancelledBlocked, sameWatchAllowed, lwSave }));
    w.close();
  }

  /* ㉔ تبدّل مالك الوحدات/المقاطع أثناء البث يوقف المضخّة فوراً بلا إلحاق بايتات الفيديو الآخر. */
  {
    let polls = 0;
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'page_units') {
          polls++;
          return {
            ok: true,
            url: polls > 1 ? 'https://www.youtube.com/watch?v=NEW_OTHER' : 'https://www.youtube.com/watch?v=abc',
            units: [{ k: 1, done: true }],
            runDone: false,
          };
        }
        return { ok: true };
      },
      withMSE: true,
    });
    hl(w).FETCH_LIMITS.ms = 5;
    const vid = w.document.querySelector('video');
    if (vid) vid.currentTime = 0;
    const pu = await hl(w).pumpUnits(vid, null, () => 0, () => 30);
    // حرّك الاستطلاع الثاني إلى المالك الآخر قبل قراءة أو إلحاق الوحدة من الجديد:
    polls = 2;
    MS_LOG[0]._fire('sourceopen');
    await pu.pump;
    const appendedCount = MS_LOG[0].sourceBuffer ? MS_LOG[0].sourceBuffer.appended.length : 0;
    report('㉔ تبدّل url أثناء pumpUnits ينهي القناة بلا إلحاق أي بايت أجنبي',
      appendedCount === 0 && MS_LOG[0].ended === true,
      JSON.stringify({ appendedCount, ended: MS_LOG[0].ended }));
    w.close();
  }

  /* ㉕ انتهاء chunk 0 (clip-chunk-0000) أثناء التشغيل يبدأ المشاهدة تلقائياً بلا انتظار st.last.ok. */
  {
    let jobStage = null;
    let chunk0Ready = false;
    let clipPollsDuringRun = 0;
    const { w } = await makeWindow({
      responder: async (m) => {
        if (m.type === 'link') {
          jobStage = 'download';
          return { ok: true };
        }
        if (m.type === 'status') {
          return {
            ok: true,
            state: jobStage
              ? {
                  last: null,
                  running: { name: 'T', url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'clip', stage: jobStage, pct: 0.15 },
                }
              : { last: null, running: null },
          };
        }
        if (m.type === 'page_clip_chunks') {
          clipPollsDuringRun++;
          return chunk0Ready
            ? {
                ok: true,
                url: 'https://www.youtube.com/watch?v=abc',
                runDone: false,
                kept: [[0, 120]],
                chunks: [{ k: 0, total: 10, fullStart: 0, fullEnd: 180, cutStart: 0, cutEnd: 120, cutDur: 120, contiguous: true, chunkKept: [[0, 120]] }],
              }
            : { ok: true, url: 'https://www.youtube.com/watch?v=abc', runDone: false, kept: [], chunks: [] };
        }
        if (m.type === 'page_clip_chunk') {
          return { ok: true, chunk: { k: 0, total: 1, offset: 0, data: hex([0xAA, 0xBB]), done: true } };
        }
        return { ok: true };
      },
      withMSE: true,
    });
    hl(w).FETCH_LIMITS.ms = 5;
    hl(w).FETCH_LIMITS.polls = 100;
    const RealAudio = w.Audio;
    const audios = [];
    w.Audio = class extends RealAudio {
      constructor(...a) {
        super(...a);
        Object.defineProperty(this, 'duration', { configurable: true, value: 120 });
        audios.push(this);
      }
    };
    const vid = w.document.querySelector('video');
    if (vid) Object.defineProperty(vid, 'duration', { configurable: true, value: 7200 });
    const pureDownloadBlocked = hl(w).canProbeFirstChunkAutoWatch(
      { url: 'https://www.youtube.com/watch?v=abc', watch: true, mode: 'clip', stage: 'download' },
      'https://www.youtube.com/watch?v=abc', false, false, false
    ) === false;
    let procBtn = null;
    for (let i = 0; i < 25 && !procBtn; i++) { await sleep(100); procBtn = w.document.querySelector('#haramlite-yt-proc'); }
    if (!procBtn) {
      report('㉕ البدء التلقائي بعد chunk 0', false, 'procBtn missing');
      w.close();
    } else {
      procBtn.click();
      // خلال التنزيل (stage=download): لا يُفحص page_clip_chunks ولا تبدأ المشاهدة.
      for (let i = 0; i < 20 && jobStage !== 'download'; i++) await sleep(20);
      await sleep(1650);
      const pollsDuringDownload = clipPollsDuringRun;
      const watchDuringDownload = (() => { try { return hl(w).liveWatch ? hl(w).liveWatch() : null; } catch { return null; } })();
      // الآن يدخل stage=separate وقبل جهوز chunk 0 يفحص مرّة ويبقى منتظراً:
      jobStage = 'separate';
      for (let i = 0; i < 30 && clipPollsDuringRun === 0; i++) await sleep(100);
      const beforeReadyWatch = (() => { try { return hl(w).liveWatch ? hl(w).liveWatch() : null; } catch { return null; } })();
      // الآن يجهز chunk 0 على القرص وتدقّ النبضة التالية:
      chunk0Ready = true;
      for (let i = 0; i < 35 && !audios.some((a) => a && !!a.src); i++) await sleep(100);
      for (const a of audios) {
        if (a && a.src) a.dispatchEvent(new w.Event('loadedmetadata'));
      }
      for (let i = 0; i < 20 && !(hl(w).liveWatch && hl(w).liveWatch()); i++) await sleep(30);
      const afterReadyWatch = (() => { try { return hl(w).liveWatch ? hl(w).liveWatch() : null; } catch { return null; } })();
      report('㉕ انتهاء chunk 0 يبدأ المشاهدة المفلترة تلقائياً قبل اكتمال الفيديو',
        pureDownloadBlocked && pollsDuringDownload === 0 && !watchDuringDownload && clipPollsDuringRun >= 2 && !beforeReadyWatch && !!afterReadyWatch,
        JSON.stringify({ pureDownloadBlocked, pollsDuringDownload, watchDuringDownload: !!watchDuringDownload, clipPollsDuringRun, beforeReadyWatch: !!beforeReadyWatch, afterReadyWatch: !!afterReadyWatch }));
      w.close();
    }
  }

  /* ㉖ إصلاح تزامن الصوت والفيديو: resolveAudioPos يطبّق mapFullToCut على مسار mse،
     وجلسة startWatch على mse تعيد إرساء صوت إلى 13.6 لا 14.8 عند t=14.8،
     وopenPageAudio على ملف مكتمل > شريحة واحدة (produced:true, done:false) تسلك مسار full. */
  {
    const { w } = await makeWindow({ responder: async () => ({ ok: true }), src: CONTENT });
    const R = hl(w).resolveAudioPos;
    const k = [[0, 0.15], [1.35, 199.95]];
    const vMse = R(14.8, k, { mode: 'mse' });
    const vFull = R(14.8, k, null);
    const vUnits = R(14.8, k, { seekServe: () => {} });
    const vDeck = R(14.8, k, { mapTime: () => 7.25, seekServe: () => {} });
    report('㉖ resolveAudioPos: mse/full يطرحان الصمت المقصوص (13.6)، units يبقى 14.8، deck يفوض mapTime (7.25)',
      Math.abs(vMse - 13.6) < 1e-6 && Math.abs(vFull - 13.6) < 1e-6 && Math.abs(vUnits - 14.8) < 1e-6 && Math.abs(vDeck - 7.25) < 1e-6,
      JSON.stringify({ vMse, vFull, vUnits, vDeck }));
    w.close();
  }
  {
    const grow = (offset) => (offset === 0
      ? { ok: true, file: { total: 4, offset: 0, data: hex([1, 2]), done: false, produced: true } }
      : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true, produced: true } });
    const { w, blobs } = await makeWindow({ responder: async (m) => grow(m.offset), withMSE: true });
    const opened = await hl(w).openPageAudio(null, () => 0, () => 30);
    report('㉖ openPageAudio مع produced:true على ملف > شريحة واحدة يسلك مسار full ويجمع 4 بايتات كاملة',
      !!opened && opened.mode === 'full' && blobs.length === 1 && blobs[0].size === 4,
      JSON.stringify({ mode: opened && opened.mode, blobs: blobs.length, size: blobs[0] && blobs[0].size }));
    w.close();
  }
  {
    const keptFix = [[0, 0.15], [1.35, 199.95]];
    const grow = (offset) => (offset === 0
      ? { ok: true, file: { total: 4, offset: 0, data: hex([1, 2]), done: false } }
      : { ok: true, file: { total: 4, offset: 2, data: hex([3, 4]), done: true } });
    const responder = async (m) => {
      if (m.type === 'status') return { ok: true, state: { running: null, last: { ok: true, url: 'https://www.youtube.com/watch?v=abc', seconds: 60, kept: keptFix } } };
      if (m.type === 'result_file') return grow(m.offset);
      return { ok: true };
    };
    const { w } = await makeWindow({ responder, withMSE: true });
    const audios = [];
    const RealA = w.Audio;
    w.Audio = class extends RealA {
      constructor(...a) {
        super(...a);
        Object.defineProperty(this, 'duration', { configurable: true, value: 200 });
        Object.defineProperty(this, 'buffered', { configurable: true, value: { length: 1, start: () => 0, end: () => 200 } });
        audios.push(this);
      }
    };
    let btn = null;
    for (let i = 0; i < 25 && !btn; i++) { await sleep(150); btn = w.document.querySelector('#haramlite-yt-watch'); }
    if (!btn) {
      report('㉖ جلسة mse حيّة: إعادة الإرساء تستخدم mapFullToCut (13.6 لا 14.8)', false, 'الزرّ لم يُحقن');
    } else {
      btn.click();
      await sleep(60);
      if (MS_LOG[0]) MS_LOG[0]._fire('sourceopen');
      await sleep(30);
      if (audios[0]) {
        Object.defineProperty(audios[0], 'currentTime', { configurable: true, writable: true, value: 5 });
        audios[0].dispatchEvent(new w.Event('loadedmetadata'));
      }
      await sleep(80);
      const vid = w.document.querySelector('video');
      if (vid) vid.currentTime = 14.8;
      btn.click(); // unfiltered
      await sleep(40);
      btn.click(); // returnToFiltered => setAudioTime('sw-return', audioPos(), true)
      await sleep(40);
      const ct = audios[0] ? audios[0].currentTime : -1;
      report('㉖ جلسة mse حيّة: العودة للفلترة عند t=14.8 ترسي الصوت على 13.6 (13.6 = mapFullToCut)',
        audios[0] && Math.abs(ct - 13.6) < 0.05,
        JSON.stringify({ ct, expected: 13.6 }));
    }
    w.close();
  }

  console.log('');
  console.log(`الحصيلة: ${pass} ناجحاً · ${fail} فاشلاً`);
  if (fail > 0) {
    console.error('✗ ساقط: ' + failures.join(' · '));
    process.exit(1);
  }
  console.log('✓ الجلب التدريجي وطبقة الأولوية مقيسة على الملف المشحون (jsdom).');
}

const argvSelf = process.argv.includes('--selfcheck');
const run = argvSelf ? selfcheck().catch((e) => { console.error('انهار الحارس: ' + (e && e.stack || e)); process.exit(2); }) : main().catch((e) => { console.error('انهار الحارس: ' + (e && e.stack || e)); process.exit(2); });
void run;
