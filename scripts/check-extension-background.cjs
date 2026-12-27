/* حارس سلوك `background.js` — بنود الإضافة 1.1.10 (هـ1..هـ5) بقياسٍ حيٍّ في بيئة مصنوعة.
 *   node scripts/check-extension-background.cjs
 *
 * **لماذا سلوكٌ لا نصّ**: بنود هـ1..هـ5 سلوكٌ (ردّ قديم لا يحلّ التالي · سقف خريطة ·
 * فحص مرسل · فحص مخطط) — عدٌّ نصّي يعدّ وجود السطر لا **حياةَ** السطر، والدرس
 * المسجَّل في حاكم المُفسَّدات: حارس أخضر لا يعني أنه يرى. فالمقيس هنا: الملف
 * المشحون نفسه يُنفَّذ في Sandbox (vm) بواجهة `chrome` مصنوعة ومنفذ Native
 * زائف وساعة يدوية — ثم تُقاس **الوعود والرسائل الفعلية** عبر الأسطح الحية
 * وحدها: مستمع `onMessage` (مسار المنبثق/المحتوى) ومستمع قائمة السياق.
 *
 * **ما يقيسه** (كل فحص على الملف المشحون لا نسخة مكتوبة بيد):
 *   هـ1  ردّ يصل بمعرّف طلب آخر لا يحلّ غيره (التوصيل خارج الترتيب) · ردّان بلا
 *        معرّف (مضيف قديم 0.2.9) يحلّان بالترتيب على المنفذ نفسه · المهلة تُسقط
 *        طلبها وتعلم المنفذ `dead` فيُتجاهل ردّه المتأخر ويُبنى منفذ جديد
 *        للطلب التالي · انقطاع المنفذ يرفض طلباته هو فقط.
 *   هـ2  خريطة `lastSend` تسقفها آخر 50: المفتاح المطرود يُرسل من جديد والمفتاح
 *        الحاضر يُكبَت.
 *   هـ3  رسالة `native` من مرسل غريب ⇒ رفضٌ صريح (`ok:false`) بلا وصول للمضيف،
 *        ومن سكربت المحتوى على يوتيوب أو صفحة الإضافة ⇒ تمرّ.
 *   هـ4  `javascript:` و`file:` في مسار قائمة السياق ⇒ لا إرسال، و`https:` يمرّ.
 *   هـ5  حمولة الرابط لا تحمل `ts` (الحقل الميت الذي لم يقرأه المضيف قط — قِيس
 *        في `bridge.rs`: معالج `link` يقرأ `url`/`watch`/`mode` وحدها) وتحمل
 *        معرّف هـ1.
 *
 * **وحدُّه المعلَن**: بيئة `vm` لا متصفح — لا CSP ولا منفذ Native حقيقي ولا
 * تسجيل مضيف. والقياس الحيّ النهائي بيد المالك (§٦ من الخطة).
 * **ومُفسَّداته ذاتيّة**: `--mutants scripts/check-extension-background-mutants.spec.cjs`
 * — الفحوص غير متزامنة فحاكم المُفسَّدات العام (تشغيلٌ متزامن) كان سيصنّف قبل
 * انتهائها (قِيس: 8 مُفسَّدات مرّت كلها زوراً) — فالوضع السلبي مضموَن هنا:
 * كل مُفسَّد يُطبَّق في الذاكرة ويجب أن يُسقط هذا الحارس نفسه. */
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const REPO = path.resolve(__dirname, '..');
const BG = path.join(REPO, 'browser-extension', 'background.js');
const OUR_ID = 'haramlite_bridge@harammute.app';

/* ── الساعة اليدوية: مهلة sendNative (10 ثوانٍ) تُقاس بلا انتظار حقيقي ────── */
function makeClock() {
  const timers = new Map();
  let now = 0;
  let nextId = 1;
  return {
    setTimeout(fn, ms) { const id = nextId++; timers.set(id, { fn, at: now + (ms || 0) }); return id; },
    clearTimeout(id) { timers.delete(id); },
    /** يُقدّم الزمن ويُشغّل المستحقّين بترتيب مواعيدهم. */
    advance(ms) {
      const target = now + ms;
      for (;;) {
        let best = null;
        for (const [id, t] of timers) {
          if (t.at <= target && (!best || t.at < best.at)) best = { id, t };
        }
        if (!best) break;
        timers.delete(best.id);
        now = Math.max(now, best.t.at);
        best.t.fn();
      }
      now = target;
    },
  };
}

/* ── منفذ Native زائف: يلتقط المرسَلات ويُوصّل الردود يدوياً ───────────────── */
function makePort(registry) {
  const port = {
    sent: [],            // كل رسالة خرجت فعلاً عبر postMessage
    disconnected: false,
    dead: undefined,     // علم هـ1 — يضبطه background.js نفسه بعد المهلة
    _onMessage: null,
    _onDisconnect: null,
    onMessage: { addListener: (fn) => { port._onMessage = fn; } },
    onDisconnect: { addListener: (fn) => { port._onDisconnect = fn; } },
    postMessage(msg) { port.sent.push(msg); },
    disconnect() { port.disconnected = true; },
    /** المضيف الزائف يُجيب: `resp` خاماً — والمعرّف يُبنى في الاختبار من `port.sent`. */
    _deliver(resp) { if (port._onMessage) port._onMessage(resp); },
    _disconnect() { if (port._onDisconnect) port._onDisconnect(); },
  };
  registry.push(port);
  return port;
}

/** يُنفّذ `background.js` المشحون في Sandbox ويُعيد الأسطح الحية الملتقَطة. */
function loadBackground(src, clock) {
  const ports = [];
  const clicks = [];       // مستمعو contextMenus.onClicked
  const messages = [];     // مستمعو runtime.onMessage
  let connectCount = 0;
  const chrome = {
    runtime: {
      id: OUR_ID,
      lastError: undefined,
      onInstalled: { addListener: () => {} },
      onMessage: { addListener: (fn) => messages.push(fn) },
      connectNative() { connectCount++; return makePort(ports); },
    },
    contextMenus: {
      create() {}, removeAll(cb) { if (cb) cb(); },
      onClicked: { addListener: (fn) => clicks.push(fn) },
    },
    storage: {
      local: { get(_keys, cb) { cb({}); } },
      onChanged: { addListener: () => {} },
    },
  };
  const sandbox = {
    chrome,
    navigator: { languages: ['en'] },
    console: { log() {}, error() {} },
    URL,
    setTimeout: clock.setTimeout,
    clearTimeout: clock.clearTimeout,
  };
  vm.createContext(sandbox);
  vm.runInContext(src, sandbox, { filename: 'background.js' });
  const nativeListener = messages.find((fn) => fn.length === 3);
  if (!nativeListener) throw new Error('مستمع onMessage (بثلاثة وسائط) غير ملتقَط');
  return { ports, clicks, messages, connectCount: () => connectCount, nativeListener };
}

const tick = () => new Promise((r) => setImmediate(r));

/** يرسل رسالة عبر مسار «native» الحيّ بمرسلٍ صفحة الإضافة — فيصل sendNative
 * الحقيقي، ويُعيد وعدَ الردّ الذي يمرّ عبر sendResponse. */
function relay(ctx, message) {
  return new Promise((resolve, reject) => {
    ctx.nativeListener(
      { type: 'native', message },
      { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' },
      (r) => (r && r.ok) ? resolve(r.resp) : reject(new Error((r && r.error) || 'rejected'))
    );
  });
}

/** نقرة قائمة سياق على `hl-send-link` ثم تذويب المهام الدقيقة. */
async function menuLink(ctx, url) {
  ctx.clicks[0]({ menuItemId: 'hl-send-link', linkUrl: url });
  await tick();
}

/** حاجز مهلة صلب: فحصٌ يعلّق على وعدٍ لم يُسوَّ يسقط مسمّى بدل أن يستنزف
 * حلقة الأحداث ويُسقط العملية بصفر (عيب أداة قِيس وأُصلح من أول تشغيل). */
function withHardStop(promise, ms) {
  let timer = null;
  const stop = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error('الفحص علِق على وعدٍ لم يُسوَّ (' + ms + 'ms)')), ms);
  });
  return Promise.race([promise, stop]).finally(() => clearTimeout(timer));
}

/* ── الفحوص — كل فحص بيئةٌ نظيفة كاملة (ساعة ومنافذ ومستمعون) ─────────────── */
const CHECKS = [
  ['هـ1: ردّ الطلب الآخر لا يحلّ الطلب الأول (مطابقة بالمعرّف)', async (ctxF) => {
    const c = ctxF();
    const a = relay(c, { type: 'link', url: 'https://a.example/' });
    await tick();                                        // المهام الدقيقة: postMessage + التسجيل
    const b = relay(c, { type: 'link', url: 'https://b.example/' });
    await tick();
    // الردود تصل **معكوسة**: B أولاً ثم A — والمعرّف هو من يطابق لا الترتيب.
    c.ports[0]._deliver({ ok: true, id: c.ports[0].sent[1].id, tag: 'B' });
    await tick();
    c.ports[0]._deliver({ ok: true, id: c.ports[0].sent[0].id, tag: 'A' });
    await tick();
    const ra = await a;
    const rb = await b;
    if (ra.tag !== 'A') throw new Error('الطلب الأول حُلّ بردّ غيره: ' + JSON.stringify(ra));
    if (rb.tag !== 'B') throw new Error('الطلب الثاني حُلّ بردّ غيره: ' + JSON.stringify(rb));
  }],

  ['هـ1: ردّان بلا معرّف (مضيف قديم 0.2.9) يحلّان بالترتيب على المنفذ نفسه', async (ctxF) => {
    const c = ctxF();
    const a = relay(c, { type: 'link', url: 'https://a.example/' });
    await tick();
    const b = relay(c, { type: 'link', url: 'https://b.example/' });
    await tick();
    c.ports[0]._deliver({ ok: true, tag: 'first' });   // بلا id — توافق 0.2.9
    await tick();
    c.ports[0]._deliver({ ok: true, tag: 'second' });
    await tick();
    const ra = await a;
    const rb = await b;
    if (ra.tag !== 'first' || rb.tag !== 'second') throw new Error('ترتيب ردود المضيف القديم انكسر');
  }],

  ['هـ1: المهلة تعلم المنفذ dead ويُتجاهل ردّها المتأخر ويُبنى منفذ جديد', async (ctxF) => {
    const c = ctxF();
    const t = relay(c, { type: 'link', url: 'https://t.example/' });
    // المراقب يُلحَق **عند الإنشاء** ويعدّ التسويات — إلحاقه بعد المهلة كان
    // يعدّ التسويةَ الأولى نفسها ثانيةً (عيب قياس أُمسك في أول تشغيل).
    let settles = 0;
    t.then(() => { settles++; }, () => { settles++; });
    await tick();
    // معالج الرفض يُلحَق **قبل** تقديم الساعة — وإلا صار رفضاً غير معالج
    // فيُسقط العملية (عيب أداة قِيس أُمسك في أول تشغيل).
    const settled = t.then(() => 'resolved', (e) => e && e.message);
    c.clock.advance(10000);
    await tick();
    const rejection = await settled;
    if (rejection !== 'host reply timeout') throw new Error('المهلة لم تُسقط الطلب: ' + rejection);
    if (settles !== 1) throw new Error('تسويات غير متوقعة قبل الرد المتأخر: ' + settles);
    if (c.ports[0].dead !== true) throw new Error('علم dead لم يُضبَط على المنفذ بعد المهلة');
    if (!c.ports[0].disconnected) throw new Error('المنفذ الميت لم يُقطع بعد المهلة');
    // الردّ المتأخر على المنفذ الميت: يُتجاهل — لا حلّ جديد ولا رفضٌ جديد.
    c.ports[0]._deliver({ ok: true, id: c.ports[0].sent[0].id, tag: 'late' });
    await tick();
    if (settles !== 1) throw new Error('ردّ المنفذ الميت المتأخر حَلّ شيئاً');
    // الطلب التالي يُبنى منفذاً جديداً (لا يُعاد استعمال الميت).
    const d = relay(c, { type: 'link', url: 'https://d.example/' });
    await tick();
    if (c.connectCount() !== 2) throw new Error('الطلب التالي لم يفتح منفذاً جديداً (العدّ: ' + c.connectCount() + ')');
    c.ports[1]._deliver({ ok: true, id: c.ports[1].sent[0].id, tag: 'D' });
    await tick();
    const rd = await d;
    if (rd.tag !== 'D') throw new Error('المنفذ الجديد لم يُطابَق بمعرّفه');
  }],

  ['هـ1: انقطاع منفذ قديم يرفض طلبه هو ولا يمسّ طلبات المنفذ الجديد', async (ctxF) => {
    const c = ctxF();
    const old = relay(c, { type: 'link', url: 'https://old.example/' });
    await tick();
    // معالج الرفض يُلحَق قبل قطع المنفذ — رفضٌ غير معالج يُسقط العملية.
    const oldSettled = old.then(() => 'resolved', (e) => e && e.message);
    c.ports[0]._disconnect();          // المنفذ القديم يموت — طلبه يُرفض
    await tick();
    const rejection = await oldSettled;
    if (!rejection) throw new Error('انقطاع المنفذ لم يرفض طلبه');
    // منفذ جديد يُبنى وطلبه حيّ — وانقطاعٌ متأخر للقديم لا يُسكته.
    const fresh = relay(c, { type: 'link', url: 'https://fresh.example/' });
    fresh.catch(() => {});   // معالجه عند الانتظار أدناه — الرفض المبكر لا يُسقط العملية
    await tick();
    c.ports[0]._disconnect();          // انقطاع متأخر لمنفذ ميت أصلاً
    await tick();
    c.ports[1]._deliver({ ok: true, id: c.ports[1].sent[0].id, tag: 'fresh' });
    await tick();
    const rf = await fresh;
    if (rf.tag !== 'fresh') throw new Error('انقطاع منفذ قديم مسّ طلبات الجديد');
  }],

  ['هـ2: خريطة lastSend تسقفها آخر 50 (المطرود يعيد الإرسال والحاضر يُكبَت)', async (ctxF) => {
    const c = ctxF();
    for (let i = 0; i < 60; i++) await menuLink(c, 'https://x.example/' + i);
    const sent = c.ports[0].sent.length;
    if (sent !== 60) throw new Error('الإرسالات الستون لم تمرّ كلها: ' + sent);
    // إعادة الأول (الأقدم — طُرد بالسقف): يجب أن **يُرسل** من جديد.
    await menuLink(c, 'https://x.example/0');
    const afterOldest = c.ports[0].sent.length;
    if (afterOldest !== sent + 1) throw new Error('الأقدم المطرود كُبِت — السقف لا يطرد');
    // إعادة الأخير (حاضر في السقف وبينه أقل من 1500ms): يجب أن **يُكبَت**.
    await menuLink(c, 'https://x.example/59');
    if (c.ports[0].sent.length !== afterOldest) throw new Error('المفتاح الحاضر لم يُكبَت — التبريد انكسر');
  }],

  ['هـ3: مرسل غريب ⇒ رفض صريح بلا إرسال، ويوتيوب والمنبثق تمرّان', async (ctxF) => {
    const c = ctxF();
    const out = [];
    const respond = (r) => out.push(r);
    // (١) مرسل غريب: تبويب خارج يوتيوب.
    c.nativeListener({ type: 'native', message: { type: 'ping' } },
      { id: OUR_ID, tab: { id: 7 }, url: 'https://evil.example/page' }, respond);
    await tick();
    if (!out.length || out[0].ok !== false) throw new Error('المرسل الغريب لم يُرفض رفضاً صريحاً');
    if (c.ports.length && c.ports[0].sent.length) throw new Error('رفضُ المرسل الغريب وصل المضيف');
    // (٢) سكربت المحتوى على يوتيوب: يمرّ.
    c.nativeListener({ type: 'native', message: { type: 'ping' } },
      { id: OUR_ID, tab: { id: 1 }, url: 'https://www.youtube.com/watch?v=x' }, respond);
    await tick();
    if (!(c.ports[0] && c.ports[0].sent.length === 1)) throw new Error('سكربت المحتوى على يوتيوب صُدَّ خطأً');
    c.ports[0]._deliver({ ok: true, id: c.ports[0].sent[0].id });
    await tick();
    // (٣) صفحة الإضافة نفسها (المنبثق، وكذلك مفتوحةً تبويباً بوجود tab — م2/إ5): تمرّ.
    out.length = 0;
    c.nativeListener({ type: 'native', message: { type: 'status' } },
      { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' }, respond);
    await tick();
    if (!(c.ports[0].sent.length === 2)) throw new Error('صفحة الإضافة صُدَّت خطأً');
    c.nativeListener({ type: 'native', message: { type: 'ping' } },
      { id: OUR_ID, tab: { id: 9 }, url: 'chrome-extension://' + OUR_ID + '/popup.html' }, respond);
    await tick();
    if (!(c.ports[0].sent.length === 3)) throw new Error('صفحة الإضافة المفتوحة في تبويب صُدَّت (عطل م2)');
    c.nativeListener({ type: 'native', message: { type: 'ping' } },
      { id: OUR_ID, tab: { id: 10 }, url: 'moz-extension://ff-uuid-1/popup.html' }, respond);
    await tick();
    if (!(c.ports[0].sent.length === 4)) throw new Error('صفحة الإضافة في تبويب Firefox صُدَّت (عطل م2)');
    // (٤) إ10 (فرضية 8أ): غياب sender.id مع moz-extension:// يُرفض صراحةً ولا يمرّر.
    const beforeSpoof = out.length;
    c.nativeListener({ type: 'native', message: { type: 'ping' } },
      { tab: { id: 11 }, url: 'moz-extension://evil-uuid/popup.html' }, respond);
    await tick();
    if (c.ports[0].sent.length !== 4 || !out[beforeSpoof] || out[beforeSpoof].ok !== false) {
      throw new Error('مرسل moz-extension بلا sender.id مرّ من senderAllowed');
    }
  }],

  ['هـ4: javascript: وfile: لا يُرسلان وhttps: يمرّ', async (ctxF) => {
    const c = ctxF();
    c.clicks[0]({ menuItemId: 'hl-send-link', linkUrl: 'javascript:alert(1)' });
    await tick();
    c.clicks[0]({ menuItemId: 'hl-send-link', linkUrl: 'file:///C:/x.txt' });
    await tick();
    if (c.ports.length && c.ports[0].sent.length) {
      throw new Error('مخطط غير ويب اُرسل: ' + JSON.stringify(c.ports[0].sent));
    }
    c.clicks[0]({ menuItemId: 'hl-send-link', linkUrl: 'https://ok.example/page' });
    await tick();
    if (!(c.ports[0].sent.length === 1 && c.ports[0].sent[0].url === 'https://ok.example/page')) {
      throw new Error('رابط https صالح صُدَّ');
    }
    // ومسار الفيديو: srcUrl غير ويب لا يسقط إلى pageUrl — لا إرسال أصلاً.
    c.clicks[0]({ menuItemId: 'hl-send-video', srcUrl: 'javascript:x', pageUrl: 'https://p.example/' });
    await tick();
    if (c.ports[0].sent.length !== 1) throw new Error('srcUrl غير ويب سقط إلى pageUrl واُرسل');
  }],

  ['م3/إ3: معالج send والمرحل لـlink يرفضان غير http(s) ولا يمرّران للمضيف', async (ctxF) => {
    const c = ctxF();
    const replies = [];
    const respond = (r) => replies.push(r);
    for (const bad of ['javascript:alert(1)', 'file:///C:/x.txt', 'data:text/html,x', 'https://', '', null, ['https://x']]) {
      c.nativeListener({ type: 'send', url: bad }, {}, respond);
      await tick();
    }
    c.nativeListener(
      { type: 'native', message: { type: 'link', url: 'javascript:alert(2)' } },
      { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' },
      respond
    );
    await tick();
    if (c.ports.length && c.ports[0].sent.length) {
      throw new Error('رابط غير ويب وصل المضيف عبر send/native: ' + JSON.stringify(c.ports[0].sent));
    }
    if (replies.length !== 8 || replies.some((r) => !r || r.ok !== false)) {
      throw new Error('رفض send/native لم يُعِد {ok:false} لجميع الحالات: ' + JSON.stringify(replies));
    }
    c.nativeListener({ type: 'send', url: 'https://ok.example/send', mode: 'song' },
      { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' }, respond);
    await tick();
    if (!(c.ports[0] && c.ports[0].sent.length === 1 && c.ports[0].sent[0].url === 'https://ok.example/send')) {
      throw new Error('رابط https صالح عبر send صُدَّ');
    }
    // F-P2-03: hardened sender + frameId + backslash/@ + content script privilege separation
    const out2 = [];
    const resp2 = (r) => out2.push(r);
    c.nativeListener({ type: 'send', url: 'https://ok.example/send' }, { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html', frameId: 3 }, resp2);
    c.nativeListener({ type: 'native', message: { type: 'ping' } }, { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html', frameId: 2 }, resp2);
    c.nativeListener({ type: 'send', url: 'https://ok.example\\@evil.example/' }, { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' }, resp2);
    c.nativeListener({ type: 'native', message: { type: 'open_folder' } }, { id: OUR_ID, tab: { id: 1 }, url: 'https://www.youtube.com/watch?v=x' }, resp2);
    await tick();
    if (out2.length !== 4 || out2.some((r) => !r || r.ok !== false)) {
      throw new Error('F-P2-03 guards failed: ' + JSON.stringify(out2));
    }
    if (c.ports[0].sent.length !== 1) throw new Error('F-P2-03 rejected request reached host');
  }],

  ['هـ5: حمولة الرابط بلا ts ومعها معرّف الطلب', async (ctxF) => {
    const c = ctxF();
    await menuLink(c, 'https://w.example/');
    const wire = c.ports[0].sent[0];
    if (!wire) throw new Error('لا حمولة أُرسلت');
    if ('ts' in wire) throw new Error('حمولة الرابط ما زالت تحمل الحقل الميت ts');
    if (typeof wire.id !== 'number') throw new Error('حمولة الرابط بلا معرّف طلب');
    if (wire.url !== 'https://w.example/' || wire.type !== 'link') throw new Error('عقد الرابط تغيّر');
  }],

  ['إ10/فرضية 1: رسالة status تمرّر طلب الحالة وتعيد resp للمنبثق', async (ctxF) => {
    const c = ctxF();
    const out = [];
    c.nativeListener({ type: 'status' }, { id: OUR_ID, url: 'chrome-extension://' + OUR_ID + '/popup.html' }, (r) => out.push(r));
    await tick();
    const wire = c.ports[0] && c.ports[0].sent[0];
    if (!wire || wire.type !== 'status') {
      throw new Error('معالج status لم يُرسل {type:"status"}: ' + JSON.stringify(wire));
    }
    const payload = { ok: true, id: wire.id, provider: 'DirectML', state: { running: null, last: { ok: true } } };
    c.ports[0]._deliver(payload);
    await tick();
    const reply = out[0];
    if (!reply || !reply.ok || !reply.resp || reply.resp.provider !== 'DirectML' || !reply.resp.state) {
      throw new Error('معالج status لم يُعد {ok:true, resp}: ' + JSON.stringify(reply));
    }
  }],
];

/* ── التشغيل ─────────────────────────────────────────────────────────────────── */
/* صمامة: رفضٌ غير معالج يعني خللاً في بيئة القياس نفسها — يُعلَّن صوتاً ولا يُكتم
 * (بلا ✗ كي لا يُلتبس بحكم فحص — والخروج 2 يجعل البوّابة حمراء). */
if (typeof process.on === 'function') {
  process.on('unhandledRejection', (e) => {
    console.error('⚠ رفض وعدٍ غير معالج في بيئة القياس — خلل حارس لا كود: ' + ((e && e.message) || e));
    process.exit(2);
  });
}

/** يُشغّل كل الفحوص على نصٍّ معطى (المشحون أو مُفسَّده) — ويُعيد عداد الساقط. */
async function runAllChecks(srcText) {
  let failed = 0;
  for (const [label, body] of CHECKS) {
    try {
      // كل فحص بيئة جديدة خاصة به (ساعة + منافذ + مستمعون) — لا تسريب حالة.
      const clock = makeClock();
      const ctx = loadBackground(srcText, clock);
      ctx.clock = clock;
      await withHardStop(body(() => ctx), 3000);
      console.log('  ✓ ' + label);
    } catch (e) {
      failed++;
      console.log('  ✗ ' + label + ' ← ' + ((e && e.message) || e));
    }
  }
  return failed;
}

const CLEAN = fs.readFileSync(BG, 'utf8');
const mutantsArgIdx = process.argv.indexOf('--mutants');
if (mutantsArgIdx >= 0) {
  /* **الوضع السلبي**: مُفسَّدٌ واحد في كل مرة يُطبَّق في الذاكرة على المشحون،
   * ويجب أن **يسقط** الحارس. مُفسَّد يمرّ = ثقبٌ مؤكَّد، ومُفسَّد لا يُطبَّق
   * (مرساته غابت عن النصّ) = فشل مسمّى لا نجاح فارغ. المواصفة:
   * scripts/check-extension-background-mutants.spec.cjs */
  const specPath = process.argv[mutantsArgIdx + 1];
  if (!specPath) { console.error('✗ العلم --mutants يحتاج مسار مواصفة'); process.exit(2); }
  const spec = require(path.resolve(specPath));
  if (!Array.isArray(spec.mutants) || spec.mutants.length === 0) {
    console.error('✗ المواصفة بلا مُفسَّدات — لا شيء يُقاس فلا يجوز إعلان النجاح');
    process.exit(2);
  }
  (async () => {
    console.log('حارس سلوك background.js — الوضع السلبي (مُفسَّد يمرّ = ثقب)');
    const cleanFailed = await runAllChecks(CLEAN);
    if (cleanFailed) {
      console.error('✗ الحارس أحمر على الملف المشحون نفسه — لا معنى لقياس المُفسَّدات قبله');
      process.exit(2);
    }
    let survived = 0, applied = 0;
    for (const [label, fn] of spec.mutants) {
      let mutated = null;
      try { mutated = fn(CLEAN); } catch (e) { mutated = null; }
      if (typeof mutated !== 'string' || mutated === CLEAN) {
        survived++;
        console.log('  ⚠ مُتخطّى  ' + label + '  (المرساة غير موجودة في هذه النسخة — مواصفة متقادمة)');
        continue;
      }
      applied++;
      console.log('  — مُفسَّد: ' + label);
      const failed = await runAllChecks(mutated);
      if (failed > 0) console.log('    ✅ سقط الحارس عليه (' + failed + ' فحصاً)');
      else { survived++; console.log('    ❌ مرّ  ← ثقب في الحارس'); }
    }
    console.log(applied > 0 && survived === 0
      ? '✓ لا ثقب: كل مُفسَّد (' + applied + ' مُطبَّقاً) أسقط الحارس'
      : '✗ ثقوب/تخطّي: ' + survived + ' من ' + spec.mutants.length + ' (المطبَّق: ' + applied + ')');
    process.exit(survived === 0 && applied > 0 ? 0 : 1);
  })().catch((e) => { console.error('✗ انهار الحارس: ' + ((e && e.stack) || e)); process.exit(2); });
} else {
  (async () => {
    console.log('حارس سلوك background.js · البنود: هـ1..هـ5 · الملف المشحون: ' + path.relative(REPO, BG));
    const failed = await runAllChecks(CLEAN);
    console.log(failed === 0
      ? '✓ ' + CHECKS.length + ' فحوص سلوكية على background.js — لا ثقب'
      : '✗ ' + failed + ' فحوصاً ساقطة من ' + CHECKS.length);
    process.exit(failed ? 1 : 0);
  })().catch((e) => { console.error('✗ انهار الحارس: ' + ((e && e.stack) || e)); process.exit(2); });
}
