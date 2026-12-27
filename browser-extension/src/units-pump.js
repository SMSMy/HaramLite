  /* ── الدفعة ب: الجلب التدريجي — ملف نامٍ يُخدَم وهو يُكتب ──────────────────
   * **السبب الجذري المقيس**: لا يُخدَم بايت واحد قبل اكتمال المعالجة كاملة.
   * هنا طرفا العميل:
   *   (١) حلقة الجلب **لا تتوقف عند `total` المتنامي** ولا ترمي `partialFile`
   *       على النموّ — `done` هو الحاسم وحده، والصمت الطويل (كاتب متوقف)
   *       سقفُه **مُعلَن** (`FETCH_LIMITS`) بمفتاح مسمّى (`fetch.stalled`).
   *   (٢) ملف نامٍ (`done:false` من النداء الأول) + MediaSource ⇒ إلحاق كل
   *       شريحة عند وصولها بالترتيب (`audio/mpeg`)، و`QuotaExceededError`
   *       يُعالج بحذف ما شُوّت قبل موضع التشغيل بهامش مُعلَن. وأي فشل ⇒
   *       العودة للسلوك القديم (انتظار الكامل) — **بلا استثناء يفلت**.
   * المسار المكتمل (`done:true` من النداء الأول) هو سلوك اليوم حرفياً:
   * الميزة ساكنة حتى يُشحن مُنتِج المقاطع (المرحلة ٤ — راجع التدقيق). */
  const PAGE_SLICE_LEN = 262144;       // نفس سقف الجسر (PAGE_SLICE_MAX)
  const FETCH_LIMITS = { polls: 150, ms: 2000 }; // 150 × 2s ⇒ خمس دقائق صمت
  const OVERLAY_AHEAD_SECS = 2;        // هامش «لم يصل هنا بعد» قبل الحدّ المخدوم
  const OVERLAY_KEEP_BEHIND_SECS = 30; // هامش حذف الأمام عند امتلاء مخزن MSE
  // بلاغ المالك 2026-11-24 (عطل «appendBuffer: SourceBuffer is full» على >5 د):
  // الإلحاق الأمامي **غير المحدود** يملأ المخزن الواحد بينما الصوت لم يبدأ
  // (لا موضع تشغيل يُفرَّغ خلفه، فلا مكان لكروم أن يحرره) — فالإلحاق محدود
  // الأمام بمعلَم، والانتظار على الاستهلاك لا على الحجم.
  const AHEAD_MAX_SECS = 90;           // سقف الإلحاق أمام موضع التشغيل
  const sleepMs = (ms) => new Promise((r) => setTimeout(r, ms));
  const onceEvent = (el, ev) => new Promise((resolve) => el.addEventListener(ev, resolve, { once: true }));

  async function sliceAt(offset) {
    const r = await native({ type: 'result_file', offset, len: PAGE_SLICE_LEN });
    /* **ردّ فشل مسمّى** (`{ok:false, code, error}`) — يُرمى بخطأ يحمل رمزه ليترجمه
     * `errText`؛ وهذا هو العطل الميداني المقيس (بلاغ المالك 2026-09-23): التطبيق
     * يردّ `engine_error` («لا يوجد صوت صفحة مكتمل بعد») فكان يُعرض «رد فارغ
     * من التطبيق»، وهو نصّ يصف غياب الردّ لا سببه. و`native()` لا يرمي هنا:
     * `ok` التي يفحصها هي `ok` **النقل**، فحمولة المضيف الفاشلة تصل مُحلَّلة. */
    if (r && r.ok === false) throw bridgeError(r);
    const f = r && r.file;
    // و`fetch.emptyReply` لا يبقى إلّا لغياب `file` فعلاً (لا ردّ)، وسِواه «ملف ناقص».
    if (!f) throw new Error(t('fetch.emptyReply'));
    if (typeof f.data !== 'string') throw new Error(t('fetch.partialFile'));
    return f;
  }

  /** حلقة التجميع إلى Blob — تقبل أن `total` ينمو بين النداءات: `done` هو
   * الحاسم وحده، وشبكة الأمان القديمة (`offset >= total` ⇒ كسر) كانت هي
   * العلّة نفسها: تكسر على ملف نامٍ فيرمي الفحص الأخير `partialFile`. */
  async function collectToBlob(first, onProg) {
    const parts = [first.data];
    let offset = first.offset + first.data.length / 2;
    let total = first.total || 0;
    let done = !!first.done;
    let quiet = 0;
    while (!done) {
      const f = await sliceAt(offset);
      total = f.total || 0;
      done = !!f.done;
      if (!f.data.length && !done) {
        // وصل العدّاد إلى المكتوب حالياً والكاتب ما يزال يعمل: انتظار محدود.
        if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
        await sleepMs(FETCH_LIMITS.ms);
        continue;
      }
      quiet = 0;
      parts.push(f.data);
      offset = f.offset + f.data.length / 2;
      if (onProg) onProg(total > 0 ? Math.min(offset / total, 1) : 0);
    }
    const flat = parts.join('');
    if (total > 0 && flat.length / 2 !== total) throw new Error(t('fetch.partialFile'));
    return URL.createObjectURL(new Blob([hexToBytes(flat)], { type: 'audio/mpeg' }));
  }

  /** المسار القديم (سلوك اليوم): تجميع كامل إلى Blob — **محمّل للنموّ** الآن. */
  async function fetchPageAudio(onProg) {
    return collectToBlob(await sliceAt(0), onProg);
  }

  /** نقية (ضابط sync): هل يلزم الانتظار قبل إلحاق المزيد؟ نهاية المخزن
   * تبتعد عن موضع التشغيل أكثر من السقف المعلن ⇒ انتظر استهلاكاً حقيقياً
   * (بلاغ المالك 2026-11-24 — امتلاء المخزن الواحد على >5 د). */
  function aheadRoomNeeded(endSecs, playSecs, maxAhead) {
    return (endSecs || 0) - (playSecs || 0) > maxAhead;
  }
  /** نقية: هدف الاقتطاع عند الامتلاء — خلف التشغيل بهامش **يُمرَّر نقياً**
   * (لا ثابت وحدة: الدالة تُبنى وحدها في الحارس)، **ولا هدم لما لم يُسمع
   * بعد من البداية** (play ≤ الهامش ⇒ صفر: حذف الأمام حين لا موضع تشغيل
   * كان يدمّر الصوت الذي سيبدأ منه المستخدم). */
  function quotaTrimTarget(playSecs, endSecs, keepBehind) {
    // الهامش **صريح أو لا اقتطاع**: هامش غائب لا يُقرأ صفراً (صفر يعني
    // الاقتطاع عند موضع التشغيل نفسه — سقوط خطر) بل يعني «لا قرار».
    if (keepBehind === null || keepBehind === undefined) return 0;
    const cut = (playSecs || 0) - keepBehind;
    return (cut > 0 && cut < (endSecs || 0)) ? cut : 0;
  }
  /** نقي (مُصدَّر): هل نطاق المخزن يغطي الموضع؟ يستخرج نطاقاً مربعاً للتخزين. */
  function bufferedEndSecs(sb, frontSecs) {
    try {
      const b = sb && sb.buffered;
      if (!b || !b.length) return 0;
      const at = typeof frontSecs === 'function' ? frontSecs() : frontSecs;
      if (typeof at === 'number' && isFinite(at)) {
        for (let i = 0; i < b.length; i++) {
          if (at >= b.start(i) - 0.5 && at <= b.end(i) + 0.5) return b.end(i);
        }
        for (let i = 0; i < b.length; i++) {
          if (b.start(i) > at) return b.end(i);
        }
      }
      return b.end(b.length - 1);
    } catch { return 0; }
  }
  /** طلب المالك 2026-11-24 (>15 د) — نقية: هل تقدّمت المهمّة الجارية بما
   * يكفي لإعادة عدّاد الصمت؟ تقدّم حقيقي = رقمٌ يرتفع على مهمّة الصفحة نفسها —
   * فالتنزيل الكامل لفيديو طويل قد يفوق سقف الصمت قبل أول وحدة/شريحة،
   * والتجمد (لا وحدة ولا تقدّم) يبقى هو العطل وحده. */
  function runProgressAdvances(pct, lastPct, sameUrl) {
    return typeof pct === 'number' && !!sameUrl && pct > lastPct;
  }
  /** **بوابة الاستهلاك**: تنتظر حتى يتقدّم التشغيل فيتاح مكان أمامي — تحل
   * محل «الإلحاق بلا حدّ» الذي ملأ المخزن الواحد (بلاغ المالك 2026-11-24). */
  async function waitForAheadRoom(sb, frontSecs, isAborted, ms) {
    while (sb && aheadRoomNeeded(bufferedEndSecs(sb, frontSecs), frontSecs(), AHEAD_MAX_SECS)) {
      if (isAborted && isAborted()) break;
      if (ms && ms.readyState && ms.readyState !== 'open') break;
      await sleepMs(FETCH_LIMITS.ms);
    }
  }

  /** **إلحاق واحد بحارس الامتلاء**: `QuotaExceededError` ⇒ حذف
   * `[0, التشغيل − الهامش]` ثم إعادة إلحاق واحدة — ما عدا ذلك يُرمى. */
  async function appendWithQuotaGuard(sb, bytes, frontSecs, onEvict) {
    if (sb.updating) await onceEvent(sb, 'updateend');
    try {
      sb.appendBuffer(bytes);
    } catch (e) {
      if (!e || e.name !== 'QuotaExceededError') throw e;
      let end = 0;
      try { end = sb.buffered.length ? sb.buffered.end(sb.buffered.length - 1) : 0; } catch { /* gone */ }
      // هدف الاقتطاع نقية (ضابط sync): خلف التشغيل بهامش معلن، ولا اقتطاع
      // حين لا موضع تشغيل — وإلا أعاد الإلحاق الرمي نفسه (بلاغ المالك).
      const cutTo = quotaTrimTarget(frontSecs(), end, OVERLAY_KEEP_BEHIND_SECS);
      if (cutTo > 0) {
        try { sb.remove(0, cutTo); } catch { /* gone */ }
        if (sb.updating) await onceEvent(sb, 'updateend');
        if (typeof onEvict === 'function') {
          try { onEvict(cutTo); } catch { /* ignore */ }
        }
      }
      // F-P1-39: evict far-future ranges on QuotaExceededError so stale future
      // buffers do not keep the SourceBuffer full.
      try {
        const b = sb.buffered;
        const front = typeof frontSecs === 'function' ? frontSecs() : 0;
        if (b && typeof b.start === 'function') {
          for (let i = b.length - 1; i >= 0; i--) {
            const a = b.start(i);
            const z = b.end(i);
            if (a > front + AHEAD_MAX_SECS) {
              try { sb.remove(a, z); } catch { /* gone */ }
              if (sb.updating) await onceEvent(sb, 'updateend');
            }
          }
        }
      } catch { /* ignore */ }
      sb.appendBuffer(bytes);
    }
    await onceEvent(sb, 'updateend');
  }

  /** **المضخّة التدريجية**: تفتح `MediaSource('audio/mpeg')` وتلحق الشريحة
   * الأولى بعد `sourceopen` (فتُطلق `loadedmetadata` عند المستدعي)، ثم تكمل
   * في الخلفية حتى `done` فتُنهي القناة. وحدّ مُعلَن: مدة الصوت على MSE تبقى
   * تقديرية حتى النهاية (تُضبط من مدة الفيديو عند الالتحاق) — تفاعل آلة
   * المزامنة مع ملف نامٍ يُختبَر حياً مع المنتج (المرحلة ٤، غير مشحونة). */
  async function pumpMediaSource(first, onProg, frontSecs, estimateSecs) {
    const ms = new MediaSource();
    const url = URL.createObjectURL(ms);
    const sourceOpen = onceEvent(ms, 'sourceopen');
    let aborted = false;
    let done = !!first.done;
    const abort = () => { aborted = true; };
    const pump = (async () => {
      await sourceOpen;
      if (aborted) return;
      const sb = ms.addSourceBuffer('audio/mpeg');
      try { ms.duration = Math.max(estimateSecs() || 0, 0.1); } catch { /* gone */ }
      let offset = first.offset + first.data.length / 2;
      let total = first.total || 0;
      await appendWithQuotaGuard(sb, hexToBytes(first.data), frontSecs);
      if (aborted) return;
      if (onProg) onProg(total > 0 ? Math.min(offset / total, 1) : 0);
      let quiet = 0;
      let lastRunPct = 0;
      while (!done) {
        if (aborted) return;
        const f = await sliceAt(offset);
        if (aborted) return;
        total = f.total || 0;
        done = !!f.done;
        if (!f.data.length && !done) {
          if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
          // طلب المالك 2026-11-24 (>15 د): نفس منطق مضخّة الوحدات — مضيّ
          // تقدّم المهمّة يعيد عدّاد الصمت والتجمد يبقى هو العطل.
          try {
            const s = await native({ type: 'status' });
            const run = (s && s.state && s.state.running) || null;
            if (runProgressAdvances(run && run.pct, lastRunPct, !!run && sameVideo(run.url, location.href))) {
              quiet = 0;
              lastRunPct = run.pct;
            }
          } catch { /* فحص التقدّم لا يوقف الاستطلاع ولا يرمي */ }
          await sleepMs(FETCH_LIMITS.ms);
          continue;
        }
        quiet = 0;
        await waitForAheadRoom(sb, frontSecs, () => aborted, ms); // بلاغ المالك: لا إلحاق بلا حدّ — انتظر استهلاكاً
        if (aborted) return;
        await appendWithQuotaGuard(sb, hexToBytes(f.data), frontSecs);
        offset = f.offset + f.data.length / 2;
        if (onProg) onProg(total > 0 ? Math.min(offset / total, 1) : 0);
      }
      if (aborted) return;
      if (ms.readyState === 'open') {
        try { ms.endOfStream(); } catch { /* gone */ }
      }
    })();
    return { url, pump, ms, abort, isDone: () => done };
  }

  /* ── وضع الوحدات (الخطوة ٤أ/٣) ─────────────────────────────────────────
   * وحدات خطوة على الشبكة المطلقة: الوحدة k (واحد-أساس) تغطّي العيّنات
   * [(k−1)·UNIT_SAMPLES, k·UNIT_SAMPLES) ومرساتها الزمنية (k−1)·UNIT_SECS.
   * **وممنوع اشتقاق أي موضع من نهاية وحدة سابقة** — كل مرساة تُحسب من k
   * وحده ⇒ التراكم مستحيل بالبناء. وحشوُ نهاية إطار mp3 (~20.8ms مُقيس)
   * يُقتطع بـappendWindowEnd = مرساة الوحدة التالية (وصفة مقيسة)، وتأخيرُ
   * وسم LAME يعوّضه المتصفح كاملاً (delaySamples = 0 مُقيس على محرّكنا). */
  const UNIT_SAMPLES = 195840;            // DEMIX_STEP في segments.rs
  const UNIT_SR = 44100;                  // معدّل شبكة demix الذي عُرِّفت عليه
  const UNIT_SECS = UNIT_SAMPLES / UNIT_SR; // ‏4.440816... ث
  const STREAM_CHUNK_SECS = (41 * UNIT_SAMPLES) / UNIT_SR; // ~182.07 ث (STREAM_CHUNK_STEPS)
  const SEGMENT_SECS = STREAM_CHUNK_SECS; // F-P2-31: align overlay segments with streaming chunk size
  const unitAnchorSecs = (k) => (k - 1) * UNIT_SECS;
  const unitAt = (t) => Math.floor((t || 0) * UNIT_SR / UNIT_SAMPLES) + 1;

  function foreignPageMedia(reply, pageUrl) {
    return !!reply && ('url' in reply) && (!reply.url || !sameVideo(pageUrl, reply.url));
  }

  async function unitsList() {
    const r = await native({ type: 'page_units' });
    if (r && r.ok === false) throw bridgeError(r);
    if (!r || !Array.isArray(r.units)) throw new Error(t('fetch.emptyReply'));
    if (foreignPageMedia(r, location.href)) {
      return { units: [], runDone: true, url: r.url || null, foreign: true };
    }
    return { units: r.units, runDone: !!r.runDone, url: r.url || null, foreign: false };
  }

  async function unitSlice(k, offset) {
    const r = await native({ type: 'page_unit', k, offset, len: PAGE_SLICE_LEN });
    if (r && r.ok === false) throw bridgeError(r);
    const u = r && r.unit;
    if (!u) throw new Error(t('fetch.emptyReply'));
    return u;
  }

  async function clipChunksList() {
    const r = await native({ type: 'page_clip_chunks' });
    if (r && r.ok === false) throw bridgeError(r);
    if (!r || !Array.isArray(r.chunks)) throw new Error(t('fetch.emptyReply'));
    if (foreignPageMedia(r, location.href)) {
      return { chunks: [], kept: [], degraded: null, runDone: true, url: r.url || null, foreign: true };
    }
    return {
      chunks: r.chunks,
      kept: Array.isArray(r.kept) ? r.kept : [],
      degraded: r.degraded || null,
      runDone: !!r.runDone,
      url: r.url || null,
      foreign: false,
    };
  }

  async function clipChunkSlice(k, offset) {
    const r = await native({ type: 'page_clip_chunk', k, offset, len: PAGE_SLICE_LEN, url: location.href });
    if (r && r.ok === false) throw bridgeError(r);
    if (r && r.foreign) {
      const e = new Error('foreign_page_media');
      e.foreign = true;
      throw e;
    }
    const c = r && r.chunk;
    if (!c) throw new Error(t('fetch.emptyReply'));
    return c;
  }

  async function collectFromSlices(sliceFn, onProg, isAborted) {
    const parts = [];
    let offset = 0;
    let total = 0;
    let done = false;
    let quiet = 0;
    while (!done) {
      if (isAborted && isAborted()) return new Uint8Array(0);
      const u = await sliceFn(offset);
      if (isAborted && isAborted()) return new Uint8Array(0);
      total = u.total || 0;
      done = !!u.done;
      if (!u.data.length && !done) {
        if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
        await sleepMs(FETCH_LIMITS.ms);
        continue;
      }
      quiet = 0;
      if (u.data.length) {
        parts.push(u.data);
        offset = u.offset + u.data.length / 2;
      }
      if (onProg) onProg(total > 0 ? Math.min(offset / total, 1) : 0);
    }
    return hexToBytes(parts.join(''));
  }

  /** يجلب وحدة كاملة بشرائحها حتى `done` **الوحدة نفسها** (لا الملف كله):
   * الوحدة ~178KB مُقيسة فغالباً شريحة واحدة، والاستطلاع الهادئ
   * (`total:0 · data:"" · done:false`) يحمل حدود `FETCH_LIMITS` كما الناميّ. */
  async function collectUnit(k, onProg, isAborted) {
    return collectFromSlices((offset) => unitSlice(k, offset), onProg, isAborted);
  }

  async function collectClipChunk(k, onProg, isAborted) {
    return collectFromSlices((offset) => clipChunkSlice(k, offset), onProg, isAborted);
  }

  /** **مضخّة الوحدات**: تفتح `MediaSource('audio/mpeg')` وتلحق الوحدات
   * تصاعدياً بدءاً من وحدة موضع الفيديو الحالي، كلٌّ على **مرساتها
   * المطلقة** (`timestampOffset` من الشبكة لا من نهاية سابقة) و`appendWindow`
   * عند حدود الوحدة ليقتطع حشو نهاية الإطار، وتنهي القناة عند `runDone`.
   * وحدّها المعلَن: فجوةُ وحدةٍ لم تكتمل بعد تُنتظر بالاستطلاع (الأولوية
   * القادمة تُقرّب وصولها)، وانحدارُ الإصدار يُنهي القناة بما وُصل. */
  async function pumpUnits(video, onProg, frontSecs, estimateSecs) {
    if (typeof MediaSource === 'undefined' || typeof MediaSource.isTypeSupported !== 'function' ||
        !MediaSource.isTypeSupported('audio/mpeg')) {
      throw new Error(t('fetch.unsupported'));
    }
    const ms = new MediaSource();
    const url = URL.createObjectURL(ms);
    const sourceOpen = onceEvent(ms, 'sourceopen');
    const startUnit = unitAt(video.currentTime || 0);
    let sb = null;
    const appended = new Set();   // ما أُلحق فعلاً — مرجع seekServe لا التخمين
    const readyUnits = new Set(); // الوحدات الجاهزة على القرص لمنع وميض الانتظار أثناء seekServe
    let knownRunDone = false;
    let seekCb = null;
    let marchK = startUnit;       // وحدة الإلحاق الأمامي القادمة
    let serving = false;
    let aborted = false;
    let resolveReady = null;
    let rejectReady = null;
    const ready = new Promise((res, rej) => { resolveReady = res; rejectReady = rej; });
    ready.catch(() => {});        // منع رفضٍ غير معالَج إن سقطت المضخّة قبل awaitMeta
    const markReady = () => { if (resolveReady) { resolveReady(); resolveReady = null; rejectReady = null; } };
    const failReady = (err) => { if (rejectReady) { rejectReady(err); resolveReady = null; rejectReady = null; } };
    const abort = () => { aborted = true; markReady(); };
    const refreshUnits = async () => {
      const res = await unitsList();
      if (res.foreign) return res;
      knownRunDone = knownRunDone || !!res.runDone;
      for (const u of res.units) {
        if (u && u.done) readyUnits.add(u.k);
      }
      return res;
    };
    const diskReadyAt = (t) => knownRunDone || readyUnits.has(unitAt(t + 0.1));
    // **ج-٣ (0.3.0)**: كل الإلحاقات تمرّ بسلسلة واحدة — خصائص النافذة/الإزاحة
    // تُقرأ لحظة تنفيذ الإلحاق، فتداخلُ الإلحاق الأمامي مع خدمة القفز كان
    // سيُرسى وحدةً على مرساة غيرها.
    let appendChain = Promise.resolve();
    const appendUnit = (k, bytes) => {
      const job = appendChain.then(async () => {
        if (!sb || aborted) return;
        const anchor = unitAnchorSecs(k);
        // توسيع النافذة قبل تضييقها يحفظ قيد W3C MSE (0 <= appendWindowStart < appendWindowEnd) أماماً وعكساً
        sb.appendWindowStart = 0;
        sb.appendWindowEnd = Infinity;
        sb.appendWindowStart = anchor;
        sb.appendWindowEnd = anchor + UNIT_SECS;
        sb.timestampOffset = anchor;
        await appendWithQuotaGuard(sb, bytes, frontSecs, (cutTo) => {
          for (const ek of [...appended]) {
            if (unitAnchorSecs(ek) + UNIT_SECS <= cutTo) appended.delete(ek);
          }
        });
        appended.add(k);
        markReady();
        // §٢-1 (ج-٣-تحوّل): خدمة وحدة تصل السجل المرئي — وحدةٌ كل ~4.44 ث،
        // وهي **أثر الإنتاج الحيّ**: حين توقفت المشاهدة والسجل لا يقول شيئاً
        // كان آخر سطر هنا هو الحدّ المُخدَم حينها.
        hlLog(fill(t('log.watch.unit'), { k, s: (anchor + UNIT_SECS).toFixed(1) }));
      });
      appendChain = job.catch(() => { /* انحدار وحدة لا يوقف السلسلة */ });
      return job;
    };
    /** **ج-٣ (0.3.0) — وعي القفز**: قفزةٌ إلى موضع لا يغطيه المخزن (للخلف
     * فوق ما حذفه حارس الامتلاء، أو فوق ما لم يصل الإلحاق الأمامي بعد)
     * كانت تهبط في فجوة بلا صوت حتى يلحق الإلحاق — إن لحق. هذه تخدم الموضع
     * فوراً: الجاهزة تُقرأ من القرص بلا انتظار، من وحدة الهدف حتى حدود
     * المخزن الحالي فتُسدّ الفجوة كلها، والإلحاق الأمامي يمضي كما هو.
     * والوحدة غير الجاهزة تُترك: الطبقة (ج-٢) وطلب الأولوية طريقهما. */
    const seekServe = async (t) => {
      if (serving || !sb || aborted) return;
      const k0 = unitAt(t || 0);
      if (appended.has(k0) && k0 >= marchK - 1) return;
      serving = true;
      try {
        const stopK = Math.max(marchK, k0 + 1);
        const { units, foreign } = await refreshUnits();
        if (foreign) { abort(); try { if (ms.readyState === 'open') ms.endOfStream(); } catch { /* gone */ } return; }
        for (let k = k0; k < stopK; k++) {
          if (aborted) break;
          if (appended.has(k)) continue;
          if (!units.some((u) => u.k === k && u.done)) continue;
          await appendUnit(k, await collectUnit(k, null, () => aborted));
        }
        if (seekCb && !aborted) seekCb();
      } catch { /* انحدار: الفجوة تبقى والطبقة تُعلن */ }
      finally { serving = false; }
    };
    const pump = (async () => {
      try {
        await sourceOpen;
        if (aborted) return;
        sb = ms.addSourceBuffer('audio/mpeg');
        try { ms.duration = Math.max(estimateSecs() || 0, 0.1); } catch { /* gone */ }
        let quiet = 0;
        let lastRunPct = 0;
        for (let k = startUnit; ; k++) {
          let bytes = null;
          while (bytes === null) {
            if (aborted) return;
            const { units, runDone, foreign } = await refreshUnits();
            if (foreign) { abort(); try { if (ms.readyState === 'open') ms.endOfStream(); } catch { /* gone */ } return; }
            if (aborted) return;
            const readyU = units.find((u) => u.k === k && u.done);
            if (readyU) {
              bytes = await collectUnit(k, onProg, () => aborted);
              if (aborted) return;
              break;
            }
            if (runDone) {
              markReady();
              // المهمّة اكتملت وقائمة الوحدات اكتملت بلا هذه: نهاية ما وُصل
              // (انحدارٌ مُعلَن أو نهاية الملف) — القناة تُنهى بما أُلحق،
              // والمشاهدة التالية تسلك الملف الكامل (بوابة الطريق تقلبها).
              try { if (ms.readyState === 'open') ms.endOfStream(); } catch { /* gone */ }
              // §٢-1 (ج-٣-تحوّل): نهاية الإنتاج حدثٌ مُسمّى في السجل المرئي —
              // آخر وحدة أُلحقت هي `k−1` (ما قبل الوحدة الغائبة نفسها).
              hlLog(fill(t('log.watch.end'), { k: Math.max(k - 1, 0) }));
              return;
            }
            if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
            // طلب المالك 2026-11-24 (>15 د): التنزيل الكامل قد يفوق سقف الصمت
            // قبل أول وحدة — مضيّ تقدّم المهمّة نفسها يعيد العدّاد، والتجمد
            // (لا وحدة ولا تقدّم) يبقى هو العطل وحده.
            try {
              const s = await native({ type: 'status' });
              const run = (s && s.state && s.state.running) || null;
              if (runProgressAdvances(run && run.pct, lastRunPct, !!run && sameVideo(run.url, location.href))) {
                quiet = 0;
                lastRunPct = run.pct;
              }
            } catch { /* فحص التقدّم لا يوقف الاستطلاع ولا يرمي */ }
            await sleepMs(FETCH_LIMITS.ms);
          }
          if (aborted) return;
          await waitForAheadRoom(sb, frontSecs, () => aborted, ms); // بلاغ المالك: لا إلحاق بلا حدّ — انتظر استهلاكاً
          if (aborted) return;
          await appendUnit(k, bytes);
          marchK = k + 1;
          quiet = 0;
        }
      } catch (err) {
        failReady(err);
        throw err;
      }
    })();
    return {
      url,
      pump,
      ms,
      seekServe,
      abort,
      ready,
      markDone: () => { knownRunDone = true; },
      isDone: () => knownRunDone,
      diskReadyAt,
      setOnSeekReady: (cb) => { seekCb = cb; },
    };
  }

  /** نقي (مُصدَّر): البحث عن المقطع الذي يغطي موضع الفيديو `tFull`. */
