  async function unitsRouteReady() {
    try {
      const { units, runDone, foreign } = await unitsList();
      return !foreign && units.length > 0 && !runDone;
    } catch { return false; }
  }

  async function clipRouteReady() {
    try {
      const { chunks, degraded, runDone, foreign } = await clipChunksList();
      return !foreign && !degraded && chunks.length > 0 && !runDone;
    } catch { return false; }
  }

  /** توفّر مقاطع clip على القرص (أثناء المعالجة أو بعد اكتمالها) لفتح `ClipChunkDeck` مباشرةً. */
  async function clipChunksAvailable() {
    try {
      if (!allowFallbackRoutes(LAST_STATE, location.href)) return false;
      const { chunks, degraded, foreign } = await clipChunksList();
      return !foreign && !degraded && chunks.length > 0;
    } catch { return false; }
  }

  function allowFallbackRoutes(state, pageUrl) {
    if (!state) return true;
    const run = state.running;
    if (run && (!runMatchesVideo(run, pageUrl) || run.watch === false)) return false;
    if (!run && state.last && state.last.ok === false) return false;
    return true;
  }

  /** **باب ج-٣-تحوّل (0.3.0)** — نقية (ضابط jsdom ⑬): هل مهمّة هذا الفيديو
   * تجري الآن وتُنتج بثّاً متدرّجاً (`song` وحدات أو `clip` مقاطع ~3 دقائق)؟ */
  function gateOpen(run, pageUrl) {
    return !!run && run.watch === true && (run.mode === 'song' || run.mode === 'clip') && sameVideo(pageUrl, run.url);
  }
  /** إ10 (فرضية 5): نقية — مطابقة مهمّة جارية بـ`running.url` (الذي يبقى
   *  ثابتاً بعد إعادة تسمية `running.name` إلى عنوان الفيديو)، مع السقوط إلى
   *  `running.name` إن غاب الحقل في مضيف أقدم. */
  function runMatchesVideo(run, pageUrl) {
    const target = run && (typeof run.url === 'string' && run.url ? run.url : run.name);
    return typeof target === 'string' && sameVideo(pageUrl, target);
  }
  async function gateModeForPage() {
    try {
      const r = await native({ type: 'status' });
      const run = (r && r.state && r.state.running) || null;
      return gateOpen(run, location.href) ? run.mode : null;
    } catch { return null; }
  }
  async function gateForPage() {
    return !!(await gateModeForPage());
  }

  /** **بوابة الطريق**: الشريحة الأولى تحسم — مكتمل ⇒ مسار اليوم (Blob)؛ نامٍ
   * ⇒ MediaSource إن توفّر وإلّا تجميعاً كاملاً متحمّلاً للنموّ. */
  async function openPageAudio(onProg, frontSecs, estimateSecs) {
    const first = await sliceAt(0);
    if (first.done || first.produced === true) return { url: await collectToBlob(first, onProg), mode: 'full' };
    const supported = typeof MediaSource !== 'undefined' && typeof MediaSource.isTypeSupported === 'function' &&
      MediaSource.isTypeSupported('audio/mpeg');
    if (!supported) return { url: await collectToBlob(first, onProg), mode: 'full' };
    const p = await pumpMediaSource(first, onProg, frontSecs, estimateSecs);
    return { url: p.url, mode: 'mse', pump: p.pump, abort: p.abort };
  }

  /** قرار الطبقة (نقية — ضابط jsdom ⑨): أين يجب أن تكون طبقة «لم يصل الإنتاج»
   * الآن؟ `want` موضع الصفحة بعد الخريطة بالثواني، `frontier` الحدّ المخدوم
   * (نهاية المخزن)، `current` رقم مقطع الطبقة المعروضة (null إن لا طبقة).
   * الإظهار عند تجاوز الهامش، و**الثبات** على المقطع نفسه (لا إعادة بناء كل
   * نبضة فيُعاد تدوير الأيقونة)، والإزالة عند اللحاق — **ج-٢ (0.3.0)**:
   * كانت الإزالة معلّقة على حدث بحثٍ لاحق لا يأتي إن جلس المستخدم مكانه
   * بينما يلحق الإنتاج بموضعه (العطل الميداني 2026-10-07). */
  function overlayDecide(want, frontier, current) {
    const seg = Math.floor(want / SEGMENT_SECS) + 1;
    if (want > frontier + OVERLAY_AHEAD_SECS) {
      return { action: current === seg ? 'keep' : 'show', segment: seg };
    }
    return { action: current != null ? 'remove' : 'idle', segment: null };
  }

  /* ── ج-٣-تحوّل (0.3.0): آلة المواضع غير المفلترة — القرار النقي ─────────────
   * ثلاث دول (يقيسها ضابط jsdom ⑪، ولكلٍّ مُفسِّد):
   *   'filtered'   — الجلسة العادية: صوت مفلتر وصورة مكتومة.
   *   'paused'     — الافتراضي عند موضع وحدته غير جاهزة (§٢-3): **إيقاف
   *                  المقطع مؤقتاً حتى تُفلتر — لا استمرار بالتشغيل الصامت**.
   *   'unfiltered' — بضغط زرّ «أكمل دون فلترة» (§٢-2): صوت أصلي بلا كتم،
   *                  والعودة إلى الفلترة تلقائية عند جاهزية الموضع.
   * و«الجاهزية» هنا **المخزن يغطي الموضع** (وحدة الموضع أُلحقت فعلاً لا
   * وُلِّدت على القرطاس وحدها) — فلا تسليم قبل ما يُسمَع بلا فرقعة.
   */
  /** هل يغطي المخزن الموضع `t` بهامش تشغيل آمن (50ms قبل حدّ النطاق —
   *  التشغيل عند الحدّ نفسه كان سيتهيأ فيلملم الآلة إيقافاً كاذباً)؟ نقية. */
  function bufferedCovers(buffered, t, runDone) {
    if (!buffered || !buffered.length) return false;
    for (let i = 0; i < buffered.length; i++) {
      const endTol = (runDone === true && i === buffered.length - 1) ? 0.05 : -0.05;
      if (t >= buffered.start(i) - 0.05 && t <= buffered.end(i) + endTol) return true;
    }
    return false;
  }
  /** قرار انتقال واحد — نقية، بلا حالة ولا عناصر: الحالة الحالية وجاهزية
   *  الموضع، والناتج `{ next, action }`. كل حالة تُختبر جدولياً في الحارس،
   *  ولكل فرع مُفسِّد م8/م9/م10 (check-extension-mutants عبر selfcheck). */
  function switchDecide(state, covered, origin) {
    if (state === 'unfiltered' && origin === 'button') {
      return covered
        ? { next: 'unfiltered', action: 'none' }
        : { next: 'paused', action: 'pause' };
    }
    if (state === 'unfiltered') {
      return covered
        ? { next: 'filtered', action: 'switch' }
        : { next: 'unfiltered', action: 'none' };
    }
    if (state === 'paused') {
      return covered
        ? { next: 'filtered', action: 'resume' }
        : { next: 'paused', action: 'none' };
    }
    return covered
      ? { next: 'filtered', action: 'none' }
      : { next: 'paused', action: 'pause' };
  }
  /** إ10 (فرضية 3): نقية — العودة من الصوت الأصلي بعد انتهاء المعالجة الأولى
   *  (`!firstRunUnits`، حيث لا تعمل `machineTick` ولا تتطابق أزمنة أغنية
   *  مقصوصة مع `video.currentTime`) تعود دوماً إلى `filtered` بلا طبقة عالقة. */
  function returnDecide(firstRunUnits, covered) {
    if (!firstRunUnits || covered) return { next: 'filtered', action: 'switch' };
    return { next: 'paused', action: 'pause' };
  }
  /** إ10 (فرضية 4ب): نقية — مهلة فك الترميز لا تبدأ قبل وصول الوحدة الأولى
   *  (حتى لا يسقط `firstRun` على تنزيل/فصل يفوق 15 ثانية قبل أول إلحاق). */
  function awaitMeta(a, waitReady, timeoutMs) {
    const limit = typeof timeoutMs === 'number' ? timeoutMs : 15000;
    return new Promise((resolve, reject) => {
      let settled = false;
      let to = 0;
      const finish = (fn, arg) => {
        if (settled) return;
        settled = true;
        if (to) clearTimeout(to);
        fn(arg);
      };
      const armTimer = () => {
        if (!settled && !to) to = setTimeout(() => finish(reject, new Error(t('fetch.decodeFailed'))), limit);
      };
      a.addEventListener('loadedmetadata', () => finish(resolve), { once: true });
      a.addEventListener('error', () => finish(reject, new Error(t('fetch.unsupported'))), { once: true });
      if (waitReady && typeof waitReady.then === 'function') {
        waitReady.then(armTimer, () => finish(reject, new Error(t('fetch.decodeFailed'))));
      } else {
        armTimer();
      }
    });
  }

  /** **الطبقة (المرحلة ٣)**: يقفز المشاهد إلى ما لم تُعالجه بعد ⇒ طبقة شبه
   * شفافة بأيقونة التطبيق دوّارة ونصّ الحال وزرّ «اجعل الأولوية» — الضغط
   * يرسل `prioritize_page_audio` برقم المقطع (خمس دقائق) ويخفي الطبقة.
   * والقيمة تُحسم من الموضع الحالي نحو الأمام في طابور التطبيق
   * (`segqueue`: من هنا فصاعداً ثم المتخطّاة لاحقاً).
   * **ج-٣-تحوّل (§٢-2)**: و`opts.allowUnfiltered` يضيف زرّ «أكمل دون
   * فلترة» بجواره — ضغطه ينادي `opts.onUnfiltered` (الذي يعيش في نطاق
   * الجلسة حيث الحالة والعناصر) ويخفي الطبقة؛ فالطبقة **حاملة الزرّين**
   * المطلوبين عند موضع غير مفلتر: الأولوية (القائمة) والإكمال بلا فلترة. */
  function showPriorityOverlay(video, segment, opts) {
    const rect = video.getBoundingClientRect();
    const ov = document.createElement('div');
    ov.id = 'haramlite-priority-overlay';
    const host = document.getElementById('movie_player');
    const anchored = !!host;
    if (anchored) {
      const hr = host.getBoundingClientRect();
      ov.style.cssText = 'position:absolute;z-index:2147483646;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;background:rgba(15,15,14,0.85);color:#F5F2ED;font:500 13px sans-serif;text-align:center;padding:16px;border:1px solid #DA7756;border-radius:12px;box-sizing:border-box;';
      ov.style.left = Math.max(0, rect.left - hr.left) + 'px';
      ov.style.top = Math.max(0, rect.top - hr.top) + 'px';
      ov.style.width = (rect.width || hr.width) + 'px';
      ov.style.height = (rect.height || hr.height) + 'px';
    } else {
      ov.style.cssText = 'position:fixed;z-index:2147483646;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px;background:rgba(15,15,14,0.85);color:#F5F2ED;font:500 13px sans-serif;text-align:center;padding:16px;border:1px solid #DA7756;border-radius:12px;box-sizing:border-box;';
      ov.style.top = rect.top + 'px';
      ov.style.left = rect.left + 'px';
      ov.style.width = rect.width + 'px';
      ov.style.height = rect.height + 'px';
    }
    const style = document.createElement('style');
    style.textContent = '@keyframes hl-priority-spin{to{transform:rotate(360deg)}}';
    ov.appendChild(style);
    // F-P2-03: inline SVG icon instead of web_accessible_resources icon128.png.
    try {
      const NS = 'http://www.w3.org/2000/svg';
      const icon = document.createElementNS(NS, 'svg');
      icon.setAttribute('viewBox', '0 0 24 24');
      icon.setAttribute('width', '44');
      icon.setAttribute('height', '44');
      icon.setAttribute('aria-label', 'HaramLite');
      icon.style.cssText = 'width:44px;height:44px;animation:hl-priority-spin 1.6s linear infinite;';
      const path = document.createElementNS(NS, 'path');
      path.setAttribute('fill', '#DA7756');
      path.setAttribute('d', 'M12 2a10 10 0 1 0 10 10h-2a8 8 0 1 1-8-8V2z');
      icon.appendChild(path);
      ov.appendChild(icon);
    } catch { /* ignore */ }
    const txt = document.createElement('div');
    txt.textContent = t('watch.incremental.waiting');
    const btnCss = 'background:#DA7756;color:#141413;border:0;border-radius:8px;padding:8px 14px;font:700 13px sans-serif;cursor:pointer;';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = t('watch.incremental.priority');
    btn.style.cssText = btnCss;
    ov.append(txt, btn);
    (host || document.body).appendChild(ov);
    const remove = () => { try { ov.remove(); } catch { /* gone */ } };
    btn.addEventListener('click', () => {
      remove();
      native({ type: 'prioritize_page_audio', segment })
        .then(() => toast(fill(t('watch.incremental.sent'), { n: segment }), 2500))
        .catch((e) => toast('✗ ' + errText(e, t('fetch.failed')), 4000));
    });
    if (opts && opts.allowUnfiltered && typeof opts.onUnfiltered === 'function') {
      const btn2 = mkNode('button', 'background:rgba(245,242,237,0.16);color:#F5F2ED;border:1px solid rgba(245,242,237,0.35);border-radius:8px;padding:7px 14px;font:600 12px sans-serif;cursor:pointer;', t('watch.unfiltered.btn'));
      btn2.type = 'button';
      btn2.title = t('watch.unfiltered.title');
      ov.appendChild(btn2);
      btn2.addEventListener('click', () => {
        remove();
        opts.onUnfiltered();
      });
    }
    return remove;
  }

  /* سطح قياس حارس الدفعة ب (jsdom): أسماء مساحة محدودة لا واجهة مستخدم. */
  /** بلاغ المالك 2026-11-24 (عطل «المؤشر جارٍ الجلب لا يتوقف») — نقية
   * (ضابط sync): هل يُعرض تقدّمُ الجلب على الزرّ؟ المضخّة تُبلّغ التقدّم
   * طوال عملها، والجلسة تبدأ وتضبط الزرّ «⏸ إيقاف» بينما المضخّة ما تزال
   * تلحق الوحدات — بلا هذه البوابة كان النداء التالي يعيد كتابة الزرّ
   * «جارٍ الجلب… X%» فوق حالته الصحيحة فيبدو عالقاً حتى انتهاء المعالجة.
   * فالتقدّم يُعرض في حالة الجلب وحدها، وسواه لا يُمسّ. */
  function fetchProgressVisible(view) {
    return view === 'fetching';
  }

  window.__hlIncremental = {
    fetchPageAudio, openPageAudio, collectToBlob, showPriorityOverlay,
    pumpUnits, pumpClipChunks, createClipChunkDeck, pumpMediaSource, unitsList, clipChunksList, unitAt,
    unitsRouteReady, clipRouteReady, clipChunksAvailable, foreignPageMedia, allowFallbackRoutes, collectUnit, collectClipChunk, overlayDecide,
    resolveAudioPos,
    chunkIndexForTime, chunkPrioritySegment, evictChunkCacheKeys, clipChunkMapTime, clipDeckActiveKept,
    gateOpen, gateModeForPage, runMatchesVideo, canProbeFirstChunkAutoWatch, switchDecide, returnDecide, awaitMeta, bufferedCovers, fetchProgressVisible,
    aheadRoomNeeded, quotaTrimTarget, runProgressAdvances,
    PAGE_SLICE_LEN, SEGMENT_SECS, STREAM_CHUNK_SECS, CLIP_CACHE_MAX, FETCH_LIMITS, OVERLAY_AHEAD_SECS,
    AHEAD_MAX_SECS, OVERLAY_KEEP_BEHIND_SECS,
    UNIT_SAMPLES, UNIT_SR, UNIT_SECS,
  };

  function watchLine() {
    return LAST && LAST.seconds
      ? fill(t('watch.lineAgo'), { s: LAST.seconds.toFixed(1) })
      : t('watch.line');
  }

  let watchSeq = 0;
  let pendingAbortInc = null;
  let WATCH_AUDIO_REF = null;

  async function startWatch() {
    if (WATCH) return;
    const mySeq = ++watchSeq;
    const stale = () => mySeq !== watchSeq || !!WATCH;
    let gate = false;
    let gateMode = null;
    let clipReady = false;
    let firstRun = false;
    if (!LAST) {
      // **سباق إقلاع المضيف — مُقاس حيّاً 2026-10-07**: فحصُ الحال عند تحميل
      // الصفحة قد يسبق جهوزية قناة الـnative فيسقط صامتاً فتبقى LAST فارغة
      // والمشاهدة ميتة رغم وجود مهمّة مكتملة لهذا الفيديو. أعِد الفحص الآن —
      // الرفض إن لم يُسفر الفحصُ الثاني.
      await checkStatusForCurrentVideo();
      if (stale()) return;
    }
    const deckAvailable = await clipChunksAvailable();
    if (stale()) return;
    if (deckAvailable) {
      clipReady = true;
      firstRun = true;
    } else if (!LAST) {
      gateMode = await gateModeForPage();
      if (stale()) return;
      gate = !!gateMode;
      const canFallback = !gate && allowFallbackRoutes(LAST_STATE, location.href);
      const unitsReady = canFallback && await unitsRouteReady();
      if (stale()) return;
      clipReady = canFallback && !unitsReady && await clipRouteReady();
      if (stale()) return;
      if (!gate && !unitsReady && !clipReady) {
        toast(t('watch.needMap'), 4000);
        return;
      }
      firstRun = true;
    }
    const video = pageVideo();
    if (!video) {
      toast(t('watch.noVideo'), 4000);
      return;
    }
    setWatchBtn('fetching');
    let url = null;
    let inc = null;          // وضع mse أو ClipChunkDeck
    const audioRef = { current: null }; // موضع التشغيل لِحارس امتلاء المخزن
    // مرجع الجلسة يُسنَد بعد إنشاء كائنها — فشلٌ مبكر للمضخّة (قبل `const w`)
    // يجد المرجع null فينحصر في السجل والتوست ولا يلمس الجلسة (لا TDZ).
    let sessionRef = null;
    const onProg = (p) => {
      // بلاغ المالك 2026-11-24: الجلسة تضبط الزرّ «⏸ إيقاف» (setWatchBtn('watching'))
      // بينما المضخّة ما تزال تلحق الوحدات فتنداء onProg — بلا بوابة الحالة
      // كان النداء يعيد كتابة النصّ «جارٍ الجلب… X%» فوق حالته فيبدو الزرّ
      // عالقاً بالجلب حتى انتهاء المعالجة. التقدّم في حالة الجلب وحدها.
      if (!fetchProgressVisible(WATCH_VIEW)) return;
      if (watchBtn) watchBtn.textContent = fill(t('btn.watch.fetchingPct'), { pct: Math.round(p * 100) });
    };
    try {
      // بوابة الوحدات/مقاطع clip (song: وحدات 4.44ث · clip: ClipChunkDeck ~3د بلا MSE)
      if (firstRun) {
        const frontFn = () => (audioRef.current ? audioRef.current.currentTime : 0);
        const estFn = () => { try { return video.duration || 0; } catch { return 0; } };
        const mseOk = typeof MediaSource !== 'undefined' && typeof MediaSource.isTypeSupported === 'function' &&
          MediaSource.isTypeSupported('audio/mpeg');
        if (!(clipReady || gateMode === 'clip') && !mseOk) {
          // F-P1-40a: Firefox without MSE audio/mpeg falls back to Blob/Audio via openPageAudio.
          const opened = await openPageAudio(onProg, frontFn, estFn);
          if (stale()) { if (opened && typeof opened.abort === 'function') opened.abort(); if (!opened.audioDeck) try { URL.revokeObjectURL(opened.url); } catch { /* gone */ } return; }
          url = opened.url;
          if (opened.mode === 'mse') inc = opened;
        } else {
          const p = (clipReady || gateMode === 'clip')
            ? await pumpClipChunks(video, onProg, frontFn, estFn, [])
            : await pumpUnits(video, onProg, frontFn, estFn);
          if (stale()) { if (p && typeof p.abort === 'function') p.abort(); return; }
          url = p.url;
          inc = p;
        }
      } else {
        const opened = await openPageAudio(onProg,
          () => (audioRef.current ? audioRef.current.currentTime : 0),
          () => { try { return video.duration || 0; } catch { return 0; } });
        if (stale()) { if (opened && typeof opened.abort === 'function') opened.abort(); if (!opened.audioDeck) try { URL.revokeObjectURL(opened.url); } catch { /* gone */ } return; }
        url = opened.url;
        if (opened.mode === 'mse') inc = opened;
      }
      pendingAbortInc = inc && typeof inc.abort === 'function' ? inc.abort : null;
    } catch (e) {
      if (mySeq !== watchSeq) return;
      setWatchBtn('ready');
      toast('✗ ' + errText(e, t('fetch.failed')), 4000);
      return;
    }
    const audio = (inc && inc.audioDeck) ? inc.audioDeck : new Audio();
    if (!(inc && inc.audioDeck)) {
      audio.preload = 'auto';
      audio.src = url;
    }
    audioRef.current = audio;
    WATCH_AUDIO_REF = audioRef;
    // F-P1-40b: attach pump.catch immediately before awaitMeta so early pump
    // rejections never surface as unhandled rejections.
    if (inc && inc.pump && typeof inc.pump.catch === 'function') {
      inc.pump.catch((e) => {
        try { console.warn('[HaramLite Bridge] incremental pump failed:', errText(e, 'pump failed')); } catch { /* gone */ }
        hlLog(fill(t('log.watch.endFailed'), { e: errText(e, 'pump failed') }));
        if (WATCH && WATCH === sessionRef) {
          toast('✗ ' + errText(e, t('fetch.failed')), 4000);
          stopWatch(true);
        }
      });
    }
    try {
      await awaitMeta(audio, inc && inc.ready);
    } catch (e) {
      if (mySeq !== watchSeq || WATCH) {
        if (inc && typeof inc.abort === 'function') inc.abort();
        pendingAbortInc = null;
        if (!(inc && inc.audioDeck)) { try { URL.revokeObjectURL(url); } catch { /* gone */ } }
        return;
      }
      // ‏MSE / Deck فشل قبل الجاهزية ⇒ **العودة للقديم مرة واحدة**: انتظار الكامل
      // (السلوك الحالي) — بلا استثناء يفلت؛ وفشل القديم نفسه ⇒ خروج كما كان.
      if (inc) {
        if (typeof inc.abort === 'function') inc.abort();
        pendingAbortInc = null;
        if (!(inc && inc.audioDeck)) { try { URL.revokeObjectURL(url); } catch { /* gone */ } }
        try {
          url = await fetchPageAudio(onProg);
          if (mySeq !== watchSeq) return;
        } catch (e2) {
          setWatchBtn('ready');
          toast('✗ ' + errText(e2, t('fetch.failed')), 4000);
          return;
        }
        inc = null;
        audio.src = url;
        try {
          await awaitMeta(audio);
          if (mySeq !== watchSeq) return;
        } catch (e3) {
          try { URL.revokeObjectURL(url); } catch { /* gone */ }
          setWatchBtn('ready');
          toast('✗ ' + errText(e3), 4000);
          return;
        }
      } else {
        try { URL.revokeObjectURL(url); } catch { /* gone */ }
        setWatchBtn('ready');
        toast('✗ ' + errText(e), 4000);
        return;
      }
    }
    if (mySeq !== watchSeq || WATCH) {
      if (inc && typeof inc.abort === 'function') inc.abort();
      pendingAbortInc = null;
      if (!(inc && inc.audioDeck)) { try { URL.revokeObjectURL(url); } catch { /* gone */ } }
      return;
    }
    // Duration gate: song outputs mirror silence cuts (mapped via kept);
    // without kept-ranges the timelines must coincide.
    // **ج-٣-تحوّل**: جلسة أول معالجة لا `LAST` لها ⇒ الخريطة **هوية** —
    // الوحدات تجري على الخط الزمني الكامل بمراسٍ مطلقة، فـ`kept=[]` يعني
    // لا قفزات فجوات ولا إرساء مقصوص حتى الاكتمال (تصميم §٣-2 حرفياً).
    const kept = (LAST && Array.isArray(LAST.kept)) ? LAST.kept : [];
    if (inc && typeof inc.setKeptTarget === 'function') inc.setKeptTarget(kept);
    if (!inc && (!kept || !kept.length) && video.duration && audio.duration &&
        Math.abs(video.duration - audio.duration) > 2) {
      try { URL.revokeObjectURL(url); } catch { /* gone */ }
      setWatchBtn('ready');
      toast(t('watch.mapMissing'), 4000);
      return;
    }
    const w = {
      audio, url, video,
      prevMuted: video.muted,
      prevRate: video.playbackRate || 1,
      handlers: [],
      drift: 0,
      gapTimer: 0,
      selfSeek: 0,   // طابع آخر قفزة صنعناها (لتمييزها عن قفزة المستخدم)
      held: false,
      stalled: false,   // المشغّل يتجمّد (إعادة تخزين بعد قفزتنا) والصوت يجب أن يُحتجَز
      pendingLead: null, // تقدّم ظهر مرة؛ لا يُصحَّح للخلف إلّا إن تكرّر
      loadLogged: false, // بوابة لمرّة واحدة: سطر قياس load لا يُصدَر إلّا مرة لكل جلسة مشاهدة
      // ── وضع التسريع (الخطوة ٤، §٤) ──────────────────────────────────────────
      // pace: قرار الفجوة — `{ boundary, landing, rate }` للتسريع أو null للقطع
      // (سلوك اليوم). paceTimer: مؤقّت الخروج من التسريع، في **حقل منفصل** عن gapTimer
      // لأن الماسح armGapJump يمسح gapTimer كل 250ms ⇒ مؤقّت خروج فيه كان يُمحى خلال
      // ربع ثانية فيبقى الفيديو مسرَّعاً بلا نهاية. selfRate: المعدّل الذي كتبناه نحن،
      // لتمييز حدث ratechange الذي ولّدته كتابتنا عن إعادة الموقع للمعدّل (سقوط إلى
      // القطع). وprevRate **لا يُكتب فيه معدّل التسريع أبداً**: يُلتقط عند بدء المراقبة
      // وتستعيده stopWatch.
      pace: null, paceTimer: 0, selfRate: null,
      // ── ج-٣-تحوّل (0.3.0): آلة المواضع غير المفلترة ──────────────────────────
      // swState: الحالة الحالية ('filtered' | 'paused' | 'unfiltered') — القرار
      // نقّي (switchDecide) والنبضة 250ms تنفّذه وكل انتقال يُسجَّل في السجل
      // المرئي (§٢-1). firstRun: جلسة أول معالجة (وحدات بلا خريطة) وحدها تديرها
      // الآلة. swUserPause: وقفة المستخدم يُحترَم — الآلة لا تستأنف فوقها
      // (الطبقة تُزال وحدها عند الجاهزية).
      swState: 'filtered', swOrigin: 'overlay', firstRun, swUserPause: false, swTimer: 0,
      abortInc: inc && typeof inc.abort === 'function' ? inc.abort : null,
      onJobDone: () => { if (inc && typeof inc.markDone === 'function') inc.markDone(); },
    };
    pendingAbortInc = null;
    sessionRef = w;
    const SELF_SEEK_MS = 1200; // كان 600؛ مشغّل ثقيل قد يتأخّر play أكثر من ذلك
    const on = (el, ev, fn) => { el.addEventListener(ev, fn); w.handlers.push([el, ev, fn]); };
    const rawAudioPos = (tFull) => resolveAudioPos(tFull, kept, inc);
    const audioPos = () => {
      const t = rawAudioPos(video.currentTime || 0);
      const d = audio.duration;
      return isFinite(d) && d > 0 ? Math.min(Math.max(t, 0), Math.max(d - 0.05, 0)) : Math.max(t, 0);
    };
    const slog = (() => { try { return localStorage.getItem('hl.synclog') === '1'; } catch { return false; } })();
    const trace = (site, extra) => {
      if (!slog) return;
      const row = {
        t: Date.now() % 60000, site,
        v: +((video.currentTime || 0).toFixed(3)),
        a: +(audio.currentTime.toFixed(3)),
        want: +(audioPos().toFixed(3)),
        gap: isGap(video.currentTime || 0, kept),
        held: w.held,
        selfMs: Date.now() - (w.selfSeek || 0),
        drift: extra || '',
      };
      // بوابة لمرّة واحدة (إصلاح عود لا نهائي دخل في 89c78e1): نصّ هذا السطر كان
      // موضوعاً في جسم trace بلا بوابة، فكان trace ينادي نفسه أبداً حتى
      // RangeError ولا يصل صفّ إلى window.__hlSync. العلم في كائن الحالة w فهو
      // يُصفَّر مع كل جلسة مشاهدة جديدة، **ويُضبط قبل النداء** ليكون النداء واحداً
      // بالضبط حتى لو أطلق مسارٌ ما نداءً متداخلاً.
      // وشرط الصلاحية audio.duration > 0: بلا قفل العلم على قياس **صالِح** كان
      // أول نداء (وقد يسبق جهوزية المدة) يُصدِر audioDur=0 وdiff=keptSum، فيُقفل
      // العلم على رقم مضلِّل ويضيع القياس الميداني أبداً. الشرط هنا على مدة الصوت
      // وحدها لأن diff = keptSum − audioDur هو الرقم الذي يحسم مطابقة الخريطة؛
      // vDur قد يبقى 0 ولا يضرّ (يُقاس 0 في السطر نفسه أدناه).
      if (slog && !w.loadLogged && isFinite(audio.duration) && audio.duration > 0) {
        w.loadLogged = true;
        // سطر قياس واحد: يحسم «هل الخريطة تطابق الملف المُسلَّم» و«هل توجد فجوة أصغر
        // من عتبة القفز» (وهو ما أسقط الفرضية الخامسة: الحدّ الفعلي 500ms).
        const st = gapStats(kept, 0.5);
        const ad = isFinite(audio.duration) ? audio.duration : 0;
        const vd = isFinite(video.duration) ? video.duration : 0;
        // والحقول المضافة: hist مدرّج الفجوات (خمسة نطاقات) و keptBefore أدنى/وسيط
        // طول المقطع المحفوظ السابق للفجوة — لضبط عتبات قرار التسريع/القطع بالتجربة.
        trace('load', `keptSum=${st.keptSum.toFixed(3)} audioDur=${ad.toFixed(3)} vDur=${vd.toFixed(3)} diff=${(st.keptSum - ad).toFixed(3)} gaps=${st.gaps} smallestGap=${st.smallestGap.toFixed(3)} belowHalf=${st.smallGaps} belowHalfSeconds=${st.smallSeconds.toFixed(3)} largestGap=${st.largestGap.toFixed(3)} hist=[${st.hist.join(',')}] keptBefore={min:${st.before.min.toFixed(3)},med:${st.before.median.toFixed(3)}}`);
      }
      (window.__hlSync = window.__hlSync || []).push(row);
      if (window.__hlSync.length > 4000) window.__hlSync.shift();
      try { console.log('HL-SYNC', JSON.stringify(row)); } catch { /* gone */ }
    };
    // لا سحب للخلف على صوت يعمل: الخريطة مسطّحة داخل الفجوة، فأي إرساء من
    // video.currentTime عند الحدّ يعيد كلمات سُمعت. قفزة المستخدم وحدها مسموحة.
    const setAudioTime = (site, want, allowBack) => {
      const cur = audio.currentTime;
      const delta = cur - want;
      trace(site, `d=${delta.toFixed(3)}`);
      if (!allowBack && !audio.paused && delta > 0.05) {
        trace(site + '-skip', 'no-rewind');
        return;
      }
      if (!(Math.abs(delta) > 0.05)) return;
      try { audio.currentTime = want; } catch { /* gone */ }
    };
    // إعادة إرساء الصوت على موضع القفزة نفسها.
    // السبب (عطل ميداني موصوف): الصورة تقفز وحدها بـcurrentTime، والصوت عنصر
    // آخر يواصل مكانه، فلا يُصحَّح إلا بتسامح 0.35s كل ثانية ⇒ يُسمع ذيل المقطع
    // المحذوف (كلمة مكررة) ثم يعود فجأة. الهدف يُحسب من الهدف المقصود لا من
    // video.currentTime، لأن قراءته بعد الإسناد غير موثوقة (القفز غير متزامن).
    const reanchorAudio = (fullT) => {
      const mapped = rawAudioPos(fullT);
      if (typeof mapped !== 'number' || !isFinite(mapped)) return;
      const want = Math.min(Math.max(mapped, 0), Math.max(audio.duration - 0.05, 0));
      if (!(Math.abs(audio.currentTime - want) > 0.05)) return;
      let done = false;
      const unmute = () => {
        if (done) return;
        done = true;
        try { audio.muted = false; } catch { /* gone */ }
        audio.removeEventListener('seeked', unmute);
      };
      // كتم لحظي يعبر القفزة: يقطع الذيل المسموع بين الإسناد ووصول seeked
      try { audio.muted = true; } catch { /* gone */ }
      try { audio.currentTime = want; } catch { /* gone */ }
      audio.addEventListener('seeked', unmute);
      setTimeout(unmute, 120);   // شبكة أمان إن لم يصل seeked
      trace('reanchor', `full=${fullT.toFixed(3)}`);
    };
    const kickAudio = () => {
      if (WATCH !== w) return;
      if (w.swState === 'unfiltered') { trace('kick-skip', 'unfiltered'); return; }
      if (w.pace && w.paceTimer) { trace('kick-skip', 'pace'); return; }
      if (Date.now() - (w.selfSeek || 0) < SELF_SEEK_MS) {
        trace('kick-skip', 'selfSeek');
      } else if (audio.paused) {
        setAudioTime('kick', audioPos(), false);
      } else {
        trace('kick-skip', 'playing');
      }
      audio.play().then(() => {
        if (WATCH) toast(watchLine());
      }).catch(() => {
        // No user activation (timer-started autoplay): the next press of
        // play IS a gesture and retries through the play-handler below.
        if (WATCH) toast(t('watch.playAudio'), 4000);
      });
    };
    /* ── وضع التسريع — الخطوة ٤ (docs/EXT-SMOOTH-PLAN.md §٤) ─────────────────────
     * صوت المخرَج **لا يحتوي الفجوة** (مقطوع في التطبيق) وmapFullToCut **مسطّحة داخل
     * الفجوة** ⇒ «التسريع» = احتضار الصوت (audio.pause + w.held) + رفع معدّل الصورة
     * إلى معدّل القرار، ثم إعادتهما عند نهاية الفجوة. **لا seek إطلاقاً** ⇒ لا إعادة
     * تخزين ولا وقفة صورة (وهو عطل القطع الذي نُعالجه). ولا يُغيَّر audio.playbackRate
     * عن 1، ولا يُكتب audio.currentTime إلا من البوابتين القائمتين (setAudioTime ·
     * reanchorAudio). وهذه الدوال معرَّفة **قبل** المستمعين الذين ينادونها.
     */
    // الخروج: إعادة المعدّل (**من w.prevRate — ولا يُكتب فيه معدّل التسريع أبداً**) ·
    // رفع الاحتجاز · إعادة إرساء الصوت على الموضع المخطَّط بـallowBack=true (الصوت قد
    // يكون متقدّماً بجزء من الثانية ويلزم تصحيحه للخلف) · استئناف التشغيل · تصفير الحالة.
    const paceExit = (why) => {
      if (!w.pace) return;
      if (w.swState === 'unfiltered') return;
      if (w.paceTimer) { clearTimeout(w.paceTimer); w.paceTimer = 0; }
      w.pace = null;
      w.selfRate = null;
      try { video.playbackRate = w.prevRate || 1; } catch { /* gone */ }
      w.held = false;
      setAudioTime('pace-release', audioPos(), true);
      // الصورة متوقّفة أو متجمّدة (مسار pause أو تجمّد مشغّل): **لا استئناف**. في
      // الوقفة: `play` ثم `pause` فوراً يُرفض وعده (AbortError) فيُضبط w.held احتجازاً
      // كاذباً بلا وقفة حقيقية. وفي التجمّد `video.paused` كاذب والعدّاد مجمّد، فالاستئناف
      // يُسمع الصوت على صورة واقفة ⇒ تقدّم يتراكم ثم يُسحبه stallRelease للخلف ⇒ كلمة
      // مكررة (وهو ما وُجد احتجاز التجمّد لمنعه). والإرساء أعلاه غير مسموع (الصوت
      // متوقّف)، والاستئناف يتولّاه stallRelease عند `playing` أو kickAudio عند `play`.
      if (video.paused || w.stalled) {
        trace('pace-exit', `${why || 'end'} ${video.paused ? 'paused' : 'stalled'}`);
        return;
      }
      audio.play().catch(() => { w.held = true; });
      trace('pace-exit', why || 'end');
    };
    // الدخول (عند الحدّ أو داخل فجوة أصلاً): احتضار الصوت + رفع المعدّل + مؤقّت خروج
    // عند نهاية الفجوة. المؤقّت في **w.paceTimer** لا في w.gapTimer: الماسح armGapJump
    // يمسح w.gapTimer كل 250ms ⇒ مؤقّت خروج فيه كان يُمحى خلال ربع ثانية ويبقى الفيديو
    // مسرَّعاً بلا نهاية. وw.selfRate يُكتب **قبل** كتابة المعدّل ليكون حدث ratechange
    // الذي ولّدته كتابتنا معروفاً لنا.
    const paceEnter = (boundary, landing, rate) => {
      w.pace = { boundary, landing, rate };
      w.held = true;
      try { audio.pause(); } catch { /* gone */ }
      w.selfRate = rate;
      try { video.playbackRate = rate; } catch { /* gone */ }
      const left = Math.max(landing - (video.currentTime || 0), 0);
      w.paceTimer = setTimeout(() => paceExit('timer'), (left / rate) * 1000);
      trace('pace-enter', `rate=${rate} left=${left.toFixed(3)}`);
    };
    // سقوط آمن: المشغّل رفض معدّلنا (ratechange من الموقع) ⇒ نُسقط قرار التسريع لهذه
    // الفجوة ونعود إلى القطع. لا إرساء ولا استئناف هنا: القفزة في gapTick هي التي
    // تُرسي الصوت (فرع w.held داخلها) وتستأنفه ⇒ لا تسريع معلَّق ولا صوت محتجَز بلا خروج.
    const paceReject = () => {
      const r = w.pace ? w.pace.rate : 0;
      if (w.paceTimer) { clearTimeout(w.paceTimer); w.paceTimer = 0; }
      w.pace = null;
      w.selfRate = null;
      trace('pace-reject', `rate=${r} site=${(video.playbackRate || 0).toFixed(2)}`);
    };
    // قرار الفجوة: يُحسب **مرة واحدة** نقياً (planGap + keptStretchAround) ويُخزَّن في
    // w.pace للتسريع أو null للقطع، ويُطبع في الأثر بـreason فيُعرف أيّ قاعدة قرّرت.
    // والصفّ يُصدَر **عند تغيّر القرار فقط**: الماسح يعيد التسليح كل 250ms في آخر 1500ms
    // قبل الحدّ، فبلا هذا الشرط يتكرّر الصفّ نفسه ~٦ مرات لكل فجوة ويزحم حلقة الأثر
    // (سعتها 4000). والمفتاح محليّ لا حقل حالة: لا يمسّ w.
    let pacePlanKey = '';
    const pacePlan = (gapStart, gapEnd) => {
      const st = keptStretchAround(kept, gapStart, gapEnd);
      const plan = planGap({ gap: gapEnd - gapStart, keptBefore: st.before, keptAfter: st.after }, PACE_CFG);
      w.pace = plan.mode === 'speed' ? { boundary: gapStart, landing: gapEnd, rate: plan.rate } : null;
      const key = `${plan.mode}|${plan.rate || 0}|${plan.reason || '-'}|${gapStart.toFixed(3)}`;
      if (key !== pacePlanKey) {
        pacePlanKey = key;
        trace('pace-plan', `mode=${plan.mode} rate=${plan.rate || 0} gap=${(gapEnd - gapStart).toFixed(3)} keptBefore=${st.before.toFixed(3)} reason=${plan.reason || '-'}`);
      }
      return w.pace;
    };
    on(video, 'play', () => {
      // The page player fights mute — pin it on every play.
      // **ج-٣-تحوّل**: إلا في حالة «بلا فلترة» — الصوت الأصلي مقصود فيها
      // (§٢-2) فالتثبيت يلغي قرار المستخدم كل نقرة.
      if (w.swState !== 'unfiltered' && video.muted === false) { try { video.muted = true; } catch { /* gone */ } }
      trace('play', audio.paused ? 'paused' : 'playing');
      kickAudio();
      gapTick();   // فجوة أمامية (فيديو يبدأ بموسيقى): اقلبها فوراً لا بعد 250ms
    });
    // الوقفة تُخرج من التسريع أيضاً: لا تسريع بلا تشغيل. والخروج يعيد المعدّل ويرفع
    // الاحتجاز، ثم يُوقف الصوت كالمعتاد.
    on(video, 'pause', () => {
      trace('pause');
      paceExit('pause');
      audio.pause();
    });
    // وقفة المشغّل ليست إيقافاً: بعد قفزتنا يُعيد يوتيوب التخزين فيتجمّد عدّاد
    // الصورة بينما الصوت يواصل ⇒ ينشأ **تقدّم** لا يُصحّحه الانحراف الأمامي أبداً
    // (بلاغ المالك 2026-09-15: «الفيديو قد يقف قليلاً بعد التخطي» + تقدّم قوي).
    // فتُحتجَز هنا كما في فجوة الصمت، وتُرسى عند الاستئناف — وهو الموضع الوحيد
    // الذي يُسمح فيه بالسحب للخلف بلا قفزة مستخدم، ولهذا يُوسَم في الأثر.
    const stallHold = () => {
      if (!WATCH || video.paused || w.stalled) return;
      w.stalled = true;
      try { audio.pause(); } catch { /* gone */ }
      trace('stall', 'hold');
    };
    const stallRelease = () => {
      if (!WATCH || !w.stalled) return;
      if (w.swState === 'unfiltered') { w.stalled = false; return; }
      w.stalled = false;
      // تسريع قائم: الصوت محتجَز **بقصد** حتى نهاية الفجوة، فإطلاقه هنا يُسمعه مقدَّماً
      // على صورة مسرَّعة ثم يعيده خروج التسريع إلى الدرزة ⇒ كلمة مكررة. الخروج هو الذي
      // يستأنفه (وشبكة الأمان في الماسح تكفل ألّا يبقى محتجَزاً).
      if (w.pace && w.paceTimer) return;
      setAudioTime('stall-release', audioPos(), true);
      audio.play().catch(() => { w.stalled = true; });
      trace('stall', 'release');
    };
    on(video, 'waiting', stallHold);
    on(video, 'stalled', stallHold);
    on(video, 'playing', stallRelease);
    on(video, 'seeking', () => {
      if (w.swState === 'unfiltered') return;
      // قفزة صنعناها نحن هي إسنادٌ لـcurrentTime، والصفحة تُطلق seeking لها
      // والموضع القديم لا يزال داخل الفجوة. معالجتها كقفزة مستخدم كان يضبط
      // w.held ويوقف الصوت، ثم يُرسيه المؤقّت فيُعاد سماع ما سُمِع (تكرار حتى
      // ثلاث مرات مع الفجوات المتقاربة — بلاغ المالك 2026-09-15). فتُتجاهل هنا.
      if (Date.now() - (w.selfSeek || 0) < SELF_SEEK_MS) return;
      // قفزة المستخدم: طلب موضعاً بنفسه ⇒ لا تسريع بعده (والخروج يعيد المعدّل ويرفع
      // الاحتجاز ويرسي الصوت على الموضع المطلوب، ثم يكمل المعالج القائم عمله).
      paceExit('seeking');
      const now = video.currentTime || 0;
      if (isGap(now, kept)) {
        w.held = true;
        try { audio.pause(); } catch { /* gone */ }
      } else {
        w.held = false;
        const want = audioPos();
        // Same tolerance as the drift backstop, and for the same reason: our
        // own gap jump moves the picture over time the cut audio does not
        // contain, so the mapped position barely moves — re-anchoring there
        // would rewind ~0.2s of sound at every gap edge. Only a real seek
        // lands far enough away to need correcting.
        if (Math.abs(audio.currentTime - want) > 0.35) {
          // قفزة مستخدم حقيقية فقط. السماح بالرجوع لأن المستخدم طلب موضعاً أقدم.
          setAudioTime('seeking', want, true);
        }
      }
    });
    on(video, 'ratechange', () => {
      // معدّلنا نحن (وضع التسريع): هذا حدث ratechange ولّدته كتابتنا ⇒ يُتجاهل، وإلا
      // فرضنا 1× في منتصف الفجوة فأبطلنا التسريع الذي قرّرناه (بتسامح 0.05 كما في §٤).
      if (w.selfRate && Math.abs(video.playbackRate - w.selfRate) < 0.05) { trace('rate', 'ours'); return; }
      // الموقع أعاد المعدّل ⇒ التسريع غير مدعوم هنا: **اسقط إلى القطع لهذه الفجوة**
      // (سقوط آمن: لا تسريع معلَّق ولا صوت محتجَز — القفزة في gapTick تُرسي الصوت).
      if (w.pace) {
        const b = w.pace.boundary;
        const l = w.pace.landing;
        trace('rate', 'rejected→cut');
        paceReject();
        gapTick(b, l);
      }
      // Guard both sides at 1.0 for the whole watch (anti-2x).
      if (video.playbackRate !== 1) { try { video.playbackRate = 1; } catch { /* gone */ } }
      pinPlayerRate();
      audio.playbackRate = 1;
    });
    on(video, 'volumechange', () => {
      // Volume gestures unmute the page player — pin it, then mirror.
      // **ج-٣-تحوّل**: وتثبيت الكتم يُلغى في حالة «بلا فلترة» (§٢-2) —
      // هو حرفياً «فك تثبيت الكتم في volumechange» من تصميم §٣-3.
      if (w.swState !== 'unfiltered' && video.muted === false) { try { video.muted = true; } catch { /* gone */ } }
      audio.volume = video.volume;
    });
    on(audio, 'ended', () => {
      // Filtered audio over: stop the picture too, or the tail would run on
      // and restore into unmuted original audio past the map.
      try { video.pause(); } catch { /* gone */ }
      stopWatch();
    });
    // المرحلة ٣ (الصفحة): قفزة إلى ما لم يُخدَم بعد ⇒ طبقة الأولوية. الحدّ
    // المخدوم = نهاية ما أُلحق فعلاً (MSE buffered) — والوضع الكامل (اليوم)
    // بلا طبقة أصلاً لأن الملف كامل من النداء الأول.
    let overlayRemove = null;
    let overlaySegment = null;
    // **ج-٢ (0.3.0)**: قرار الطبقة دالةٌ نقية واحدة (`overlayDecide`) تستدعيها
    // نقطةُ البحث **ونبضةٌ دورية** — كان الإظهار يولّده حدثُ `seeking` وحده،
    // والإزالة معلّقة على حدث بحثٍ لاحق لا يأتي أبداً إن جلس المستخدم مكانه
    // بينما يلحق الإنتاج بموضعه (العطل الميداني 2026-10-07: الطبقة باقية
    // بعد سماع الصوت المفلتر). والنبضة في `w.drift` أسفل.
    const overlayEval = () => {
      try {
        const want = mapFullToCut(video.currentTime || 0, kept);
        const b = audio.buffered;
        const frontier = b && b.length ? b.end(b.length - 1) : 0;
        const d = overlayDecide(want, frontier, overlaySegment);
        if (d.action === 'show') {
          if (overlayRemove) overlayRemove();
          overlaySegment = d.segment;
          overlayRemove = showPriorityOverlay(video, d.segment);
          w.overlayRemove = overlayRemove;
        } else if (d.action === 'remove') {
          overlayRemove();
          overlayRemove = null;
          overlaySegment = null;
          w.overlayRemove = null;
        }
        // 'keep' و'idle': لا تغيير — الثبات يمنع إعادة بناء كل نبضة.
      } catch { /* gone */ }
    };
    if (inc) {
      // **ج-٣-تحوّل**: جلسة أول معالجة تدير طبقتها الآلة (إيقافٌ مع الطبقة
      // بزرّيها عند كل موضع غير جاهز — لا حدث بحثٍ وحده)، فقرار ج-٢ يبقى
      // لجلسات الخريطة القائمة. وseekServe (ج-٣-صمت) يعمل في الحالتين.
      if (!firstRun) on(video, 'seeking', overlayEval);
      // **ج-٣ (0.3.0)**: وعي القفز في وضع الوحدات — قفزةٌ إلى موضع لا يغطيه
      // المخزن تُخدَم فوراً من القرص (الجاهزة) فلا صمت ينتظر الإلحاق الأمامي.
      if (inc.seekServe) {
        on(video, 'seeking', () => {
          try {
            const t = video.currentTime || 0;
            const wantT = rawAudioPos(t);
            const b = audio.buffered;
            for (let i = 0; i < b.length; i++) {
              if (wantT >= b.start(i) - 0.05 && wantT <= b.end(i) + 0.05) return; // يغطيه المخزن
            }
            if (inc.diskReadyAt && inc.diskReadyAt(t)) removeOverlay();
            void inc.seekServe(t);
          } catch { /* gone */ }
        });
      }
    }
    on(video, 'ended', () => { stopWatch(); });
    // Declared mute + 1x clamp on both sides (+ player API guard).
    video.muted = true;
    try { video.playbackRate = 1; } catch { /* gone */ }
    pinPlayerRate();
    audio.playbackRate = 1;
    audio.volume = video.volume;
    WATCH = w;
    /* ── ج-٣-تحوّل (0.3.0): آلة المواضع غير المفلترة — التنفيذ ────────────────── */
    const removeOverlay = () => {
      if (overlayRemove) { try { overlayRemove(); } catch { /* gone */ } }
      overlayRemove = null;
      overlaySegment = null;
      w.overlayRemove = null;
    };
    const overlayForPosition = (want) => {
      const seg = Math.floor(want / STREAM_CHUNK_SECS) + 1;
      if (overlayRemove && overlaySegment === seg) return;   // الثبات لا إعادة بناء
      if (overlayRemove) { try { overlayRemove(); } catch { /* gone */ } }
      overlaySegment = seg;
      overlayRemove = showPriorityOverlay(video, seg, { allowUnfiltered: true, onUnfiltered: () => enterUnfiltered('overlay') });
      w.overlayRemove = overlayRemove;
    };
    const enterUnfiltered = (origin) => {
      if (!WATCH || w.swState === 'unfiltered') return;
      const wantOrigin = origin === 'button' && bufferedCovers(audio.buffered, rawAudioPos(video.currentTime || 0)) ? 'button' : 'overlay';
      w.swState = 'unfiltered';
      w.swOrigin = wantOrigin;
      w.pace = null;
      if (w.paceTimer) { clearTimeout(w.paceTimer); w.paceTimer = 0; }
      w.selfRate = null;
      w.held = false;
      w.stalled = false;
      if (w.gapTimer) { clearTimeout(w.gapTimer); w.gapTimer = 0; }
      try { video.playbackRate = 1; } catch { /* gone */ }
      removeOverlay();
      try { audio.pause(); } catch { /* gone */ }
      try { video.muted = false; } catch { /* gone */ }
      playMedia(video);
      hlLog(fill(t('log.sw.unfiltered'), { s: (video.currentTime || 0).toFixed(1) }));
      toast(t('watch.unfiltered.on'), 3000);
      trace('sw-unfiltered', '');
      setWatchBtn('unfiltered');
    };
    /** طلب المالك 2026-11-24 — **العودة للصوت المعالج** بالضغط الثاني:
     * موضعٌ مغطى ⇒ التبديل الفوري نفسه الذي تديره النبضة (كتم + إرساء +
     * إقلاع بلا فرقعة)؛ موضعٌ غير مغطى ⇒ الافتراضي المعتمد (إيقاف المقطع حتى
     * الجاهزية — النبضة تُدير البقية وتُظهر الطبقة). والجلسة لا تُوقف. */
    const returnToFiltered = () => {
      if (!WATCH || w.swState !== 'unfiltered') return;
      const now = video.currentTime || 0;
      const covered = bufferedCovers(audio.buffered, rawAudioPos(now));
      const d = returnDecide(!!(w.firstRun && inc), covered);
      w.swState = d.next;
      w.swOrigin = 'overlay';
      try { video.muted = true; } catch { /* gone */ }
      if (d.action === 'switch') {
        setAudioTime('sw-return', audioPos(), true);
        removeOverlay();
        hlLog(fill(t('log.sw.switch'), { s: now.toFixed(1), ms: 0 }));
        toast(t('watch.filtered.back'), 2500);
        trace('sw-return', covered ? 'covered' : 'mapped');
        if (!video.paused) playMedia(audio);
      } else {
        if (!video.paused) { try { video.pause(); } catch { /* gone */ } }
        hlLog(fill(t('log.sw.pause'), { s: now.toFixed(1) }));
        trace('sw-return', 'frontier');
        overlayForPosition(now);
      }
      setWatchBtn('watching');
    };
    /** الزرّ أثناء الجلسة (طلب المالك 2026-11-24): تبديل السماع لا إيقاف. */
    const toggleHear = () => {
      if (w.swState === 'unfiltered') returnToFiltered();
      else enterUnfiltered('button');
    };
    w.toggleHear = toggleHear;
    const machineTick = () => {
      try {
        if (!WATCH || !w.firstRun || !inc) return;
        const now = video.currentTime || 0;
        const covered = bufferedCovers(audio.buffered, rawAudioPos(now), !!(inc && inc.isDone && inc.isDone()));
        const diskReady = !covered && !!(inc.diskReadyAt && inc.diskReadyAt(now));
        const d = switchDecide(w.swState, covered, w.swOrigin);
        if (d.action === 'pause') {
          const wasUnfiltered = w.swState === 'unfiltered';
          w.swState = d.next;
          w.swOrigin = 'overlay';
          w.swUserPause = video.paused;
          if (!video.paused) { try { video.pause(); } catch { /* gone */ } }
          if (wasUnfiltered) { try { video.muted = true; } catch { /* gone */ } setWatchBtn('watching'); }
          if (!diskReady) overlayForPosition(now);
          else removeOverlay();
          if (diskReady && inc.seekServe) void inc.seekServe(now);
          hlLog(fill(t('log.sw.pause'), { s: now.toFixed(1) }));
          trace('sw-pause', covered ? 'covered' : (diskReady ? 'disk-fetch' : 'frontier'));
        } else if (d.action === 'resume') {
          w.swState = d.next;
          removeOverlay();
          hlLog(fill(t('log.sw.resume'), { s: now.toFixed(1) }));
          trace('sw-resume', '');
          setAudioTime('sw-resume', audioPos(), true);
          if (!w.swUserPause && video.paused) playMedia(video);
          w.swUserPause = false;
        } else if (d.action === 'switch') {
          const t0 = Date.now();
          w.swState = d.next;
          w.swOrigin = 'overlay';
          try { video.muted = true; } catch { /* gone */ }
          setAudioTime('sw-switch', audioPos(), true);
          removeOverlay();
          setWatchBtn('watching');
          hlLog(fill(t('log.sw.switch'), { s: now.toFixed(1), ms: Date.now() - t0 }));
          toast(t('watch.filtered.back'), 2500);
          trace('sw-switch', `ms=${Date.now() - t0}`);
          if (!video.paused) playMedia(audio);
        } else if (d.action === 'none' && w.swState === 'paused') {
          if (diskReady) removeOverlay();
          if (diskReady && inc.seekServe) void inc.seekServe(now);
          if (!video.paused) {
            try { video.pause(); } catch { /* gone */ }
            hlLog(fill(t('log.sw.enforce'), { s: now.toFixed(1) }));
            trace('sw-enforce', '');
          }
        }
      } catch { /* النبضة لا تسقط الجلسة أبداً */ }
    };
    w.swTimer = setInterval(machineTick, 250);
    if (inc && typeof inc.setOnSeekReady === 'function') inc.setOnSeekReady(machineTick);
    // **سطح التشخيص الحي (0.3.0)**: لقطة قابلة للقياس للجلسة الحية تُقرأ من
    // سياق السكربت المعزول عبر CDP — تشخيصُ التشغيل بقياسٍ لا بتخمين (شكوى
    // المالك الحية 2026-11-05: «يقسم ولا يشغل بشكل سريع وبطيء بشكل غريب»).
    window.__hlIncremental.liveWatch = () => ({
      videoT: +(video.currentTime || 0).toFixed(2),
      audioT: +(audio.currentTime || 0).toFixed(2),
      muted: video.muted,
      videoPaused: !!video.paused,
      audioPaused: !!audio.paused,
      buffered: (() => { try { const b = audio.buffered; const out = []; for (let i = 0; i < b.length; i++) out.push([+b.start(i).toFixed(2), +b.end(i).toFixed(2)]); return out; } catch { return []; } })(),
      rate: video.playbackRate,
      route: inc ? (inc.seekServe ? 'units' : 'mse') : 'full',
      sw: w.swState,
      swOrigin: w.swOrigin,
      overlay: !!document.getElementById('haramlite-priority-overlay'),
    });
    // §٢-1 (ج-٣-تحوّل): بداية الجلسة حدثٌ مُسمّى في السجل المرئي — بمساره.
    hlLog(fill(t('log.watch.start'), { route: inc ? (inc.seekServe ? 'units' : 'mse') : 'full' }));
    w.drift = setInterval(() => {
      if (!WATCH) return;
      if (w.swState === 'unfiltered') return;
      // ج-٢ (0.3.0): نبضة إزالة الطبقة — لحاقُ الإنتاج يُخفيها كل ثانية
      // بلا حدث بحث جديد (كانت الإزالة معلّقة على `seeking` لا يأتي).
      // **ج-٣-تحوّل**: جلسة أول معالجة طبتقتها الآلة — النبضة لجلسات الخريطة.
      if (inc && !w.firstRun) overlayEval();
      // The page player fights mute — pin it every tick.
      // **ج-٣-تحوّل (§٢-2)**: التثبيت معلَّق في حالة «بلا فلترة» — ثانية
      // بثانية كان يعيد كتم الصوت الأصلي المقصود.
      if (w.swState !== 'unfiltered' && video.muted === false) { try { video.muted = true; } catch { /* gone */ } }
      // التخطي إجباريّ (لا خيار للمستخدم): لا فرع «احتجاز عند الدرزة» — كان مخصّصاً
      // لحالة إطفاء الخيار. وw.held يبقى حيّاً: قفزة المستخدم داخل فجوة تُحتجزه
      // (معالج seeking)، فيُرسى هنا عند الاستئناف.
      // **وفي وضع التسريع لا تصحيح ولا إطلاق احتجاز إطلاقاً**: الصوت محتجَز بقصد
      // وصورة تسرَّع؛ ففرع held-release أدناه كان يُعيد تشغيل الصوت بعد ثانية ⇒ صوت
      // يعمل مع صورة مسرَّعة = تقدّم صوت — وهو العطل الذي نُعالجه لا نُعيده.
      if (w.pace) return;
      if (w.held && !video.paused) {
        w.held = false;
        setAudioTime('held-release', audioPos(), true);
        audio.play().catch(() => { w.held = true; });
      }
      // No forced sync while stopped (paused or held) — that fight is what
      // looped the seams. Correct only a freely playing audio.
      // Asymmetric: catch up FORWARD if audio lags; never rewind a lead —
      // a 0.35s skip is inaudible, a 0.35s rewind is a repeated word.
      if (audio.paused && !video.paused && !w.held && !w.stalled && !w.pace && w.swState === 'filtered' && inc && typeof inc.recoverPlayback === 'function') {
        inc.recoverPlayback();
      }
      if (audio.paused) return;
      if (Date.now() - (w.selfSeek || 0) < SELF_SEEK_MS) return;
      if (isGap(video.currentTime || 0, kept)) return;
      if (w.stalled) return;   // الصورة متجمّدة: الاحتجاز يعالجها لا النبضة
      const expect = audioPos();
      // أمامي افتراضاً: السحب للخلف يُسمع كلمة مكررة. لكن تقدّماً **يستمر** هو
      // انزياح حقيقي (وقفة لم نرها، أو فرق ساعة بين العنصرين)، والقاعدة الأمامية
      // وحدها تتركه ينمو بلا حدّ — ولهذا يُسمح بالسحب للخلف فقط إذا تكرّر التقدّم
      // بنفس الاتجاه والمقدار في نبضتين متتاليتين (فارق ~ثانية).
      const lead = audio.currentTime - expect;
      if (lead > 0.35) {
        const confirmed = w.pendingLead && Math.abs(lead - w.pendingLead) < 0.35;
        if (confirmed) {
          w.pendingLead = null;
          trace('drift', `confirmed-backward d=${lead.toFixed(3)}`);
          setAudioTime('drift-confirmed', expect, true);
        } else {
          w.pendingLead = lead;
          trace('drift', `pending-lead d=${lead.toFixed(3)}`);
        }
      } else if (lead < -0.35) {
        w.pendingLead = null;
        setAudioTime('drift', expect, false);   // إلحاق أمامي — لا يُسمع
      } else {
        w.pendingLead = null;
      }
    }, 1000);
    // The skip itself (mandatory — no user option): the page video jumps over
    // every removed stretch while the filtered audio — which has those stretches
    // cut out of it — keeps playing untouched, so picture and sound stay in step.
    // 250ms cadence and >0.15s jumps, so a play/pause toggle or a pause mid
    // gap never triggers a stray seek, and the map has already dropped every
    // sliver under 100ms.
    // وفي وضع التسريع لا قفز هنا إطلاقاً: القفز داخل الفجوة يُبطل التسريع (وهو الذي
    // اختاره القرار بدل القطع)، والخروج يتولّاه paceTimer وشبكة الأمان في الماسح.
    const gapTick = (boundary, landing) => {
      if (!WATCH || video.paused) return;
      if (w.swState === 'unfiltered') return;
      if (w.pace && w.paceTimer) return;      // تسريع فعّال: لا قفز (الماسح ينادي كل 250ms)
      const now = video.currentTime || 0;
      let target = null;
      let pace = null;                        // قرار هذه الفجوة: تسريع أو null (قطع)
      if (typeof boundary === 'number' && typeof landing === 'number' && now >= boundary - 0.12) {
        if (now < boundary) {
          // أطلقت بضعة أجزاء من الثانية قبل الحدّ (تقريب المؤقّت). نُعيد التسليح
          // للباقي بدل القفز الآن (القفز المبكر يقصّ محتوى محفوظاً) وبدل لا شيء
          // (وهو ما كان يُرجع العمل للماسح 250ms فيتقدّم الصوت على الصورة عند كل
          // فجوة ولا يُصحَّح إلا بعد تراكم 0.35s — بلاغ المالك 2026-09-15).
          if (w.gapTimer) clearTimeout(w.gapTimer);
          w.gapTimer = setTimeout(() => { w.gapTimer = 0; gapTick(boundary, landing); }, (boundary - now) * 1000);
          return;
        }
        // وصلنا الحدّ: نقطة الهبوط محسوبة مسبقاً. والقرار مُتّخذ عند التسليح لهذه
        // الفجوة نفسها (تطابق الحدّ يمنع قراراً عالقاً من فجوة سابقة)، وما بعد نقطة
        // الهبوط لا يُلمس (تأخّر المؤقّت كثيراً ⇒ لا قفزة إلى الخلف على فجوة انتهت).
        if (now < landing) {
          target = landing;
          pace = (w.pace && Math.abs(w.pace.boundary - boundary) < 0.001) ? w.pace : null;
        }
      } else if (isGap(now, kept)) {
        // دخلنا فجوة بلا تسليح (تشغيل أو قفزة مستخدم داخل فجوة): القرار يُحسب الآن
        // للفجوة الحالية — بدايتها الموضع الحالي فالمقيس هو ما تبقّى منها إلى نهايتها.
        const land = skipVideoGaps(now + 1e-6, kept);
        if (land > now) { target = land; pace = pacePlan(now, land); }
      }
      if (pace) { paceEnter(pace.boundary, pace.landing, pace.rate); return; }
      if (target === null) target = skipVideoGaps(now, kept);
      if (!(Math.abs(target - now) > 0.15)) return;
      w.selfSeek = Date.now();    // قفزتنا: تُعلَن كي لا يعدّها معالج seeking قفزة مستخدم
      trace('gapTick', `→${target.toFixed(3)}`);
      try { video.currentTime = target; } catch { /* gone */ }
      if (w.held) {
        // A seek landed inside a removed stretch and the jump just left it: the
        // audio was paused at the seam, so it must be re-seated — and the hold
        // is released here instead of waiting up to a second for the scanner.
        reanchorAudio(target);
        w.held = false;
        audio.play().catch(() => { w.held = true; });
      }
      // Otherwise the audio is deliberately NOT touched. mapFullToCut is FLAT
      // across a removed stretch, so continuously playing audio is already in
      // step with the picture after the jump; re-seating it would drag it
      // BACKWARDS over sound that was legitimately heard. That drag is the
      // repeated-word artefact reported 2026-09-15 (silence 0..12s: the first
      // ~0.2s of the next segment was heard twice, then corrected). Only the
      // held case — a real seek into a gap — needs a re-seat.
    };
    // The 250ms scanner below only DISCOVERS a removed stretch, up to a quarter
    // second after the picture entered it — and in that window the filtered
    // audio plays on while the picture still shows silence, so the sound leads
    // the picture by that much at every seam. This arms a one-shot timer for
    // the exact boundary (with the landing point precomputed, since reading
    // currentTime right after a jump is not trustworthy); the scanner stays as
    // the safety net and re-arms it on every tick, and a play that starts inside
    // a gap jumps immediately.
    const armGapJump = () => {
      if (w.swState === 'unfiltered') return;
      // تسريع فعّال: شبكة الأمان وحدها — إن لم يبقَ الموضع داخل فجوة (فجوة بلا نهاية
      // أو خريطة شاذّة) أو بلغنا نقطة الهبوط ⇒ اخرج فوراً، وإلا فلا قفز ولا إعادة
      // تسليح. والفحص **قبل** مسح w.gapTimer: لو مسحناه هنا لمحونا مؤقّت الحدّ الذي
      // سيُدخل التسريع قبل أن يُطلَق فيبقى الفيديو بلا تسريع أبداً.
      if (w.pace && w.paceTimer) {
        const at = video.currentTime || 0;
        if (!isGap(at, kept) || at >= w.pace.landing) paceExit('net');
        return;
      }
      if (w.gapTimer) { clearTimeout(w.gapTimer); w.gapTimer = 0; }
      if (!WATCH || video.paused) return;
      const now = video.currentTime || 0;
      if (isGap(now, kept)) { gapTick(); return; }
      const boundary = nextGapStart(now, kept);
      if (boundary === null) return;
      const dt = (boundary - now) * 1000;
      if (!(dt >= 0) || dt > 1500) return;   // only the imminent boundary
      const landing = skipVideoGaps(boundary + 1e-6, kept);
      // قرار الفجوة يُحسب **مرة واحدة عند التسليح** ويُخزَّن في w.pace (null ⇒ قطع
      // كاليوم)، ثم ينفّذه gapTick عند بلوغ الحدّ.
      pacePlan(boundary, landing);
      w.gapTimer = setTimeout(() => { w.gapTimer = 0; gapTick(boundary, landing); }, dt);
    };
    w.gap = setInterval(armGapJump, 250);
    if (slog) w.tracePulse = setInterval(() => { if (WATCH) trace('tick'); }, 40);
    setWatchBtn('watching');
    toast(watchLine());
    // The video was paused at request time — resume both together.
    try { await video.play(); } catch { toast(t('watch.playVideo'), 4000); }
    kickAudio();
  }

  function stopWatch(quiet) {
    watchSeq += 1;
    if (pendingAbortInc) { try { pendingAbortInc(); } catch { /* gone */ } pendingAbortInc = null; }
    const w = WATCH;
    WATCH = null;
    if (WATCH_AUDIO_REF) { WATCH_AUDIO_REF.current = null; WATCH_AUDIO_REF = null; }
    if (!w) return;
    if (w.abortInc) { try { w.abortInc(); } catch { /* gone */ } w.abortInc = null; }
    if (w.drift) clearInterval(w.drift);
    if (w.gap) clearInterval(w.gap);
    if (w.tracePulse) clearInterval(w.tracePulse);
    if (w.swTimer) clearInterval(w.swTimer);   // ج-٣-تحوّل: نبضة الآلة لا تعيش جلسةً ميتة
    if (w.gapTimer) clearTimeout(w.gapTimer);
    // مؤقّت الخروج من التسريع في حقل منفصل، ويُصفَّر هنا أيضاً مع مسح قراره: الإيقاف
    // لا يترك مؤقّتاً حيّاً يُعيد معدّلاً بعد أن عاد الصوت الأصلي. وإعادة المعدّل إلى
    // w.prevRate قائمة أصلاً في سطر إعادة معدّل الصورة أدناه فلا تُكرَّر.
    if (w.paceTimer) clearTimeout(w.paceTimer);
    w.paceTimer = 0;
    w.pace = null;
    w.selfRate = null;
    if (w.overlayRemove) { try { w.overlayRemove(); } catch { /* gone */ } w.overlayRemove = null; }
    try { delete window.__hlIncremental.liveWatch; } catch { /* gone */ }
    for (const [el, ev, fn] of w.handlers) {
      try { el.removeEventListener(ev, fn); } catch { /* gone */ }
    }
    try { w.audio.pause(); } catch { /* gone */ }
    try { w.video.muted = w.prevMuted; } catch { /* gone */ }
    try { w.video.playbackRate = w.prevRate; } catch { /* gone */ }
    pinPlayerRateRestore(w.prevRate);
    try { URL.revokeObjectURL(w.url); } catch { /* gone */ }
    // F-P1-39: release audio.src / audioRef so SPA navigation does not leak media buffers.
    try { if (w.audio) { w.audio.src = ''; try { w.audio.load(); } catch { /* ignore */ } } } catch { /* gone */ }
    if (LAST) setWatchBtn('ready');
    else setWatchBtn('disabled');
    // §٢-1 (ج-٣-تحوّل): التوقف حدثٌ مُسمّى في السجل المرئي — آخر ما يقوله
    // السجل عن جلسة لم يُشرح توقفها كان «لا شيء».
    hlLog(t('log.watch.stop'));
    if (!quiet) toast(t('watch.stopped'));
  }

  function pinPlayerRateRestore(rate) {
    try {
      const mp = document.getElementById('movie_player');
      if (mp && typeof mp.setPlaybackRate === 'function') mp.setPlaybackRate(rate || 1);
    } catch { /* gone */ }
  }

  /* ── injection (SPA-safe, per-video reset) ─────────────────────── */
  let currentVideoUrl = null;

  // Status check decoupled from injection: SPA navigation often KEEPS the
  // bar buttons alive, so tryInject's early-return used to skip the check
  // forever (watch stayed disabled on every navigated video). This runs on
  // every distinct URL whether the buttons persisted or were just created.
  // **وتُعيد true إن امتلأت LAST** — ليعيد startWatch الفحص عند الطلب بدل
  // الرفض الصامت (قياس حيّ 2026-10-07: فحصُ التحميل يسبق جهوزية قناة
  // الـnative فتسقط الحالة والزرّ ميت رغم وجود مهمّة مكتملة للفيديو).
  const MIN_PROTOCOL_VERSION = 2;
  let outdatedAppWarned = false;

  async function checkStatusForCurrentVideo() {
    LAST = null;
    LAST_STATE = null;
    setProc('idle');
    setWatchBtn('disabled');
    try {
      const r = await native({ type: 'status' });
      if (r && (typeof r.protocol_version !== 'number' || r.protocol_version < MIN_PROTOCOL_VERSION) && !outdatedAppWarned) {
        outdatedAppWarned = true;
        toast(r.version ? fill(t('outdated.warnVersion'), { v: String(r.version) }) : t('outdated.warn'), 6000);
      }
      if (r && r.bridge_enabled === false) {
        return false;
      }
      const st = r && r.state;
      LAST_STATE = st || null;
      const last = st && st.last;
      if (last && last.ok && sameVideo(location.href, last.url)) {
        LAST = {
          seconds: last.seconds || 0,
          kept: Array.isArray(last.kept) ? last.kept : null,
        };
        setProc('done');
        setWatchBtn('ready');
        return true;
      }
      // A job of THIS video still running → track it by request URL (`run.url`),
      // with fallback to `run.name` for older hosts (since `name` becomes the title later).
      const run = st && st.running;
      if (run && runMatchesVideo(run, location.href) && !BUSY) {
        BUSY = true;
        SENT_URL = run.url || location.href;
        setProc('working', run.pct || 0);
        poll();
      }
      return false;
    } catch {
      // القناة لم تُجهَّز بعد (سباق إقلاع المضيف) — الرفض ليس قراراً نهائياً.
      return false;
    }
  }

  /* ── موضعا الحقن — **مقيسان حيّاً** (كروم 153.0.8010.53، تبويبان حقيقيان) ────
   * • `www.youtube.com`: `.ytp-right-controls` (المحدِّد التاريخي، قائم).
   * • `music.youtube.com`: `.ytp-right-controls` **غير موجود إطلاقاً** —
   *   `document.querySelectorAll('.ytp-right-controls').length === 0` على صفحة
   *   `music.youtube.com/watch?v=AJOOve4s0_8` حقيقية ⇒ فلا زرّ كان يُحقن هناك.
   *   والحاضن المقيس هو العنصر المخصّص `ytmusic-player-bar` وداخله `.right-controls`
   *   (أبناء الشريط: left 0..280 · middle 280..968 · right 968..1252 من شريط
   *   عرضه 1252px وارتفاعه 72px). وزرّ بارتفاع 32px مُدرَج في `.right-controls`
   *   **يُرسم مرئياً**: `w=53 h=32` عند `y=713`، و`overflow` الأب `visible` ⇒ لا قصّ.
   *   و`.middle-controls` **مرفوض بالقياس**: `overflow: hidden` يقصّ ما يُدرج فيه.
   */
  const HOST_SELECTORS = ['.ytp-right-controls', 'ytmusic-player-bar .right-controls'];
  /** الشريط الحاضن للأزرار، أو `null` إن لم يكن أيّهما في الصفحة بعد. */
  function hostBar() {
    for (const sel of HOST_SELECTORS) {
      const n = document.querySelector(sel);
      if (n) return n;
    }
    return null;
  }

  function tryInject() {
    const isNewVideo = (currentVideoUrl !== null && !sameVideo(currentVideoUrl, location.href));
    // Buttons persisted across an SPA navigation: still re-check the video.
    if (document.getElementById(BTN_PROC)) {
      // الزرّ موجود ولا نملكه ⇒ نسخة أخرى حقنت قبلاً (التعليل في تعليق FOREIGN_BAR).
      if (!procBtn) noteForeignBar();
      if (isNewVideo) {
        stopPoll();
        stopWatch(true);
        resetBar();
        currentVideoUrl = location.href;
        checkStatusForCurrentVideo();
      } else if (currentVideoUrl === null) {
        currentVideoUrl = location.href;
      }
      return true;
    }
    const controls = hostBar();
    if (!controls) return false;
    const mb = makeModeBtn();
    const wb = makeWatchBtn();
    const pb = makeProcBtn();
    // الإدراج بترتيب معكوس لأن `prepend` يضع في المقدّمة ⇒ الترتيب المعروض
    // (معالجة · مشاهدة · الوضع) في الشريطين معاً.
    controls.prepend(mb);
    controls.prepend(wb);
    controls.prepend(pb);
    procBtn = pb;
    watchBtn = wb;
    modeBtn = mb;
    paintModeBtn();
    currentVideoUrl = location.href;
    checkStatusForCurrentVideo();
    return true;
  }

  // Audit E-3: YouTube is an SPA — navigation rebuilds the player controls
  // and the buttons vanish. Re-inject on `yt-navigate-finish` AND watch the
  // player container (NOT document.body — a body-wide subtree observer fires
  // on every progress-bar/comment mutation and drains CPU). Fall back to body
  // only if the player isn't there yet. A new video always resets the bar.
  let injectScheduled = false;
  function scheduleInject() {
    if (injectScheduled) return;
    injectScheduled = true;
    setTimeout(() => {
      injectScheduled = false;
      tryInject();
    }, 200);
  }
  window.addEventListener('yt-navigate-finish', () => {
    stopPoll(); // orphaned polls must not drive the new page's buttons
    stopWatch(true);
    resetBar();
    scheduleInject();
  });
  window.addEventListener('yt-page-data-updated', scheduleInject);
  /* المَراصد: `#movie_player` (يوتيوب **و**يوتيوب-ميوزيك — `#movie_player` قائم
   * في كليهما بالقياس)، و**شريط YouTube Music** نفسه لأن `yt-navigate-finish`
   * **لا يُطلق هناك إطلاقاً**: قِيس صفر حدث في تحميل كامل، وصفر في تنقّل داخلي
   * حقيقي (نقرة `.next-button` نقلت إلى `watch?v=9waqGhS2RUI`)، ومع ذلك بقي
   * الشريط وأزراره في المستند ⇒ فالتغيّر يُلتقط بالرصد لا بالحدث.
   * والالتفاف بـ`try` مقصود: مراقب على عقدة غير موجودة **يرمي**، ورميه يُسقط بقية
   * الـIIFE — ومنها تسجيل `chrome.runtime.onMessage` في آخر الملف (أي أن زرّ
   * النافذة يتعطّل كلّه). قِيس الرمي فعلاً في الحقن المبكر عبر CDP (مسبار). */
  const observedRoots = [];
  let domObserver = null;
  let bodyObserver = null;
  function observeRoots() {
    const player = document.querySelector('#movie_player');
    const ytmusic = document.querySelector('ytmusic-player-bar');
    const roots = [player, ytmusic];
    if (!domObserver) domObserver = new MutationObserver(scheduleInject);
    for (const root of roots) {
      if (!root || observedRoots.includes(root)) continue;
      try {
        domObserver.observe(root, { childList: true, subtree: true });
        observedRoots.push(root);
      } catch (e) { /* عقدة غير قابلة للرصد — لا يُسقط السكربت */ }
    }
    if (player && bodyObserver) {
      try { bodyObserver.disconnect(); } catch { /* ignore */ }
      bodyObserver = null;
    }
    if (!player && !bodyObserver) {
      try {
        bodyObserver = new MutationObserver(() => {
          if (document.querySelector('#movie_player')) {
            observeRoots();
            scheduleInject();
          }
        });
        bodyObserver.observe(document.body, { childList: true, subtree: true });
      } catch { /* ignore */ }
    }
    for (let i = observedRoots.length - 1; i >= 0; i--) {
      if (!observedRoots[i].isConnected) observedRoots.splice(i, 1);
    }
  }
  observeRoots();
  window.addEventListener('yt-page-data-updated', observeRoots);

  let tries = 0;
  const timer = setInterval(() => {
    tries += 1;
    if (tryInject() || tries > 120) clearInterval(timer);
  }, 1000);
// ── رسالة من نافذة الإضافة: تشغيل/إيقاف المشاهدة المفلترة ────────────────────
// النافذة لا تعرف الفيديو ولا حالة المشغّل؛ هذه الصفحة هي التي تعرفها، فتُنفّذ
// الطلب هنا وتُبلغ النافذة بالنتيجة. لا تُقرأ أي بيانات ولا يُرسل شيء للخارج.
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg || msg.type !== 'watch-toggle') return false;
  try {
    if (typeof WATCH !== 'undefined' && WATCH) {
      stopWatch();
      sendResponse({ ok: true, watching: false, foreignBar: FOREIGN_BAR });
    } else if (typeof startWatch === 'function') {
      void startWatch();
      sendResponse({ ok: true, watching: true, foreignBar: FOREIGN_BAR });
    } else {
      sendResponse({ ok: false, error: 'watch unavailable on this page', foreignBar: FOREIGN_BAR });
    }
  } catch (e) {
    sendResponse({ ok: false, error: String((e && e.message) || e) });
  }
  return true; // الرد متزامن لكن إبقاء القناة مفتوحة آمن
});
})();
