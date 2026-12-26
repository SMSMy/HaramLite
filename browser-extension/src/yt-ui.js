  /* ── fading toast ──────────────────────────────────────────────── */
  function toast(msg, ms) {
    let el = document.getElementById(TOAST_ID);
    if (!el) {
      el = document.createElement('div');
      el.id = TOAST_ID;
      el.style.cssText =
        `position:fixed;bottom:72px;right:16px;z-index:2147483002;max-width:min(360px,90vw);` +
        `background:rgba(21,19,17,.96);border:1px solid ${T.border};border-radius:10px;` +
        `padding:8px 12px;color:${T.text};font-family:Roboto,Arial,sans-serif;` +
        `font-size:12px;direction:${RTL ? 'rtl' : 'ltr'};transition:opacity .4s;`;
      document.body.appendChild(el);
    }
    // والاتجاه يتبع **اللغة** لا النصّ: نصّ خام من تطبيق أحدث قد يكون عربياً في
    // واجهة إنجليزية، فلا يُقلب اتجاه الواجهة تبعاً له (القاعدة نفسها في الجدول).
    el.style.direction = RTL ? 'rtl' : 'ltr';
    el.textContent = msg;
    el.style.opacity = '1';
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { el.style.opacity = '0'; }, ms || 2000);
  }

  /* ── bar buttons ───────────────────────────────────────────────── */
  /** عنصر من وسمه، بنمطه، ونصّه — **بلا `innerHTML` إطلاقاً**.
   *  والسبب **مقيس حيّاً** (كروم 153 على `www.youtube.com` و`music.youtube.com`
   *  الحقيقيين): يوتيوب يفرض سياسة **Trusted Types**، فإسناد `innerHTML` يرمي
   *  `TypeError: Failed to set the 'innerHTML' property on 'Element': This document
   *  requires 'TrustedHTML' assignment.` ⇒ كل قائمة كانت تُبنى بـ`innerHTML` **لم
   *  تكن تُفتح على يوتيوب إطلاقاً** (قائمة النقر الأيمن القائمة، وقائمة الوضع الجديدة).
   *  ولم يرَ ذلك أيّ حارس `jsdom` (لا يفرض Trusted Types) — فالقاعدة الآن بنيوية:
   *  لا `innerHTML` في هذا الملف، ويعدّها `scripts/check-extension-sync.cjs`.
   *  و`textContent` لا يُفسَّر كوسم فلا مسار حقن أصلاً. */
  function mkNode(tag, css, text) {
    const n = document.createElement(tag);
    if (css) n.style.cssText = css;
    if (text !== null && text !== undefined) n.textContent = text;
    return n;
  }
  function barBtnBase() {
    // والاتجاه **يُضبط صريحاً** كالتوست والقائمة: بدونه يرث الزرّ اتجاه **الصفحة**،
    // فعلى يوتيوب عربي (`dir="rtl"`) بواجهة إنجليزية يأخذ الزرّ RTL ⇒ خلل bidi في
    // «Watch without music ▶». (عيب أثبته جاسوس مستقلّ بغياب `btn.style.direction`.)
    return `direction:${RTL ? 'rtl' : 'ltr'};` +
      'display:inline-flex;align-items:center;justify-content:center;' +
      'font-family:Roboto,Arial,sans-serif;font-size:13px;font-weight:600;white-space:nowrap;' +
      'border:1px solid transparent;border-radius:16px;padding:0 14px;margin:0 4px;cursor:pointer;' +
      'width:auto;height:32px;vertical-align:middle;box-sizing:border-box;transition:all 0.2s;' +
      'background:rgba(21,19,17,.94);box-shadow:0 1px 8px rgba(0,0,0,.55);' +
      'text-shadow:0 1px 2px rgba(0,0,0,.7);';
  }
  function makeProcBtn() {
    const btn = document.createElement('button');
    btn.id = BTN_PROC;
    btn.type = 'button';
    btn.className = 'ytp-button';
    btn.setAttribute('aria-label', t('btn.proc.idleTitle'));
    btn.style.cssText = barBtnBase();
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      if (BUSY) doCancel();
      // زرّ المعالجة/المشاهدة ⇒ **مسار مؤقّت** بعلم مشاهدة (لا `mode`).
      else void startFull('watch');
    });
    return btn;
  }
  /* ── زرّ اختيار الوضع (بند ٣) ────────────────────────────────────────────────
   * بلاغ المالك: «لا يوجد زر في المشغل باليوتيوب لاختيار هل هو مقطع عادي أو أغنية».
   * فزرّ ثالث في الشريط يعرض **الوضع الحالي** بنصّه، ونقرته تفتح قائمة صغيرة
   * بالوضعين؛ واختيار أحدهما يحفظه في `chrome.storage.local['hl.popup.mode']`
   * (المفتاح نفسه الذي تكتبه النافذة) ثم يبدأ المعالجة بذلك الوضع.
   */
  function makeModeBtn() {
    const btn = document.createElement('button');
    btn.id = BTN_MODE;
    btn.type = 'button';
    btn.className = 'ytp-button';
    btn.style.cssText = barBtnBase();
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      if (BUSY) { toggleModeMenu(btn); return; }   // أثناء العمل: القائمة للعلم فقط
      toggleModeMenu(btn);
    });
    return btn;
  }
  function paintModeBtn() {
    if (!modeBtn) return;
    modeBtn.textContent = MODE === 'song' ? t('btn.mode.song') : t('btn.mode.clip');
    modeBtn.title = t('btn.mode.title');
    modeBtn.setAttribute('aria-label', modeBtn.title);
  }
  function closeModeMenu() {
    document.getElementById(MODE_MENU_ID)?.remove();
    if (modeCloser) {
      document.removeEventListener('click', modeCloser);
      modeCloser = null;
    }
  }
  function toggleModeMenu(anchor) {
    if (document.getElementById(MODE_MENU_ID)) { closeModeMenu(); return; }
    closeWatchMenu();
    const r = anchor.getBoundingClientRect();
    const menu = mkNode('div', null);
    menu.id = MODE_MENU_ID;
    menu.style.cssText =
      `position:fixed;bottom:${window.innerHeight - r.top + 8}px;right:${window.innerWidth - r.right}px;` +
      `min-width:210px;background:${T.panel};border:1px solid ${T.border};border-radius:10px;` +
      `box-shadow:0 10px 28px rgba(0,0,0,.55);padding:8px;z-index:2147483003;` +
      `font-family:Roboto,Arial,sans-serif;font-size:12px;direction:${RTL ? 'rtl' : 'ltr'};color:${T.text};`;
    // عنوان القائمة ثم مدخلان — **يُبنيان بعقد DOM لا بـ`innerHTML`** (التعليل في
    // تعليق `mkNode`)، ونصّاهما **من الجدول** (`menu.song`/`menu.clip`) فلا نصّ
    // عربي خارج `I18N`، والوسم «✓» عقدة نصّية مستقلّة بلا تركيب نصّ.
    menu.appendChild(mkNode('div', `padding:2px 6px 6px;color:${T.sub};font-size:11px;`, t('mode.title')));
    const entryCss = (on) =>
      `width:100%;padding:8px 6px;background:transparent;border:none;color:${on ? T.text : T.sub};` +
      `font-size:12px;text-align:${RTL ? 'right' : 'left'};cursor:pointer;`;
    /* المدخلان: **المفتاح نصّ حرفيّ في موضع النداء** (`t('menu.song')`) والنصّ
     * يُمرَّر جاهزاً إلى الباني — ولا مفتاح محسوب: §٢٦ يمنع `t(key)` بمتغيّر لأنه
     * يُخفي النصّ عن حارس التعريب فتصير مفاتيح الجدول «ميتة» بلا تغطية (قِيس:
     * نسخة أولى بـ`t(key)` أسقطت الحارس بفحصين: مفتاح محسوب + مفتاحان ميتان). */
    const mkEntry = (id, text, on) => {
      const b = mkNode('button', entryCss(on), null);
      b.id = id;
      b.type = 'button';
      if (on) b.appendChild(mkNode('span', null, '✓ '));
      b.appendChild(mkNode('span', null, text));
      return b;
    };
    const song = mkEntry('hl-ext-mode-song', t('menu.song'), MODE === 'song');
    const clip = mkEntry('hl-ext-mode-clip', t('menu.clip'), MODE === 'clip');
    menu.appendChild(song);
    menu.appendChild(clip);
    document.body.appendChild(menu);
    song.addEventListener('click', () => chooseMode('song'));
    clip.addEventListener('click', () => chooseMode('clip'));
    setTimeout(() => {
      if (!menu.isConnected) return;
      modeCloser = (e) => { if (!menu.contains(e.target)) closeModeMenu(); };
      document.addEventListener('click', modeCloser);
    }, 0);
  }
  /** يحفظ الوضع المختار ويبدأ به. و`BUSY` ⇒ لا بدء (الزرّ أثناء العمل للإلغاء). */
  function chooseMode(next) {
    MODE = next === 'song' ? 'song' : 'clip';
    paintModeBtn();
    closeModeMenu();
    try {
      if (typeof chrome !== 'undefined' && chrome.storage && chrome.storage.local) {
        chrome.storage.local.set({ 'hl.popup.mode': MODE });
      }
    } catch (e) { /* بلا تخزين: يبقى الوضع للجلسة الحالية */ }
    // الوضع المختار من شريط المشغّل ⇒ **مسار المشاهدة الصوتي السريع** (بلا تنزيل فيديو 1080p كامل)؛
    // أمّا الحفظ الكامل في مجلد المستخدم فمساره الصريح «↻ معالجة كاملة» أو النافذة.
    if (!BUSY) void startFull('watch');
  }
  function makeWatchBtn() {
    const btn = document.createElement('button');
    btn.id = BTN_WATCH;
    btn.type = 'button';
    btn.className = 'ytp-button';
    btn.setAttribute('aria-label', t('btn.watch.disabledTitle'));
    btn.style.cssText = barBtnBase();
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      ev.preventDefault();
      // طلب المالك 2026-11-24: أثناء الجلسة الزرّ = **تبديل السماع** (معالج ⇄
      // أصلي لوهلة) لا إيقافاً كاملاً — «أوقِف سماع الصوت المعالج لوهلة ثم
      // عُد له». والإيقاف الكامل يبقى بانتهاء التنقّل أو انهيار المضخّة.
      if (WATCH && typeof WATCH.toggleHear === 'function') WATCH.toggleHear();
      else void startWatch();
    });
    // Options live on right-click: full reprocess (gap-skip is mandatory).
    btn.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      toggleWatchMenu(btn);
    });
    return btn;
  }
  function setProc(state, pct) {
    PROC_VIEW = { state: state || 'idle', pct: pct || 0 };
    if (!procBtn) return;
    if (state === 'working') {
      procBtn.disabled = false;
      procBtn.style.opacity = '';
      procBtn.style.background = 'rgba(21,19,17,.94)';
      procBtn.style.borderColor = T.accent;
      procBtn.style.color = '#fff';
      procBtn.textContent = `${Math.round((pct || 0) * 100)}%`;
      procBtn.title = t('btn.proc.workingTitle');
    } else if (state === 'done') {
      procBtn.disabled = true;
      procBtn.style.opacity = '0.55';
      procBtn.style.background = 'rgba(21,19,17,.94)';
      procBtn.style.borderColor = T.accent;
      procBtn.style.color = T.text;
      procBtn.textContent = t('btn.proc.done');
      procBtn.title = t('btn.proc.doneTitle');
    } else {
      procBtn.disabled = false;
      procBtn.style.opacity = '';
      procBtn.style.background = 'rgba(21,19,17,.94)';
      procBtn.style.borderColor = T.accent;
      procBtn.style.color = T.text;
      procBtn.textContent = t('btn.proc.idle');
      procBtn.title = t('btn.proc.idleTitle');
    }
    procBtn.setAttribute('aria-label', procBtn.title);
  }
  function setWatchBtn(state) {
    WATCH_VIEW = state || 'disabled';
    if (!watchBtn) return;
    if (state === 'ready') {
      watchBtn.disabled = false;
      watchBtn.style.opacity = '';
      watchBtn.style.background = 'rgba(21,19,17,.94)';
      watchBtn.style.borderColor = T.accent;
      watchBtn.style.color = '#ffb59d';
      watchBtn.textContent = t('btn.watch.ready');
      watchBtn.title = t('btn.watch.readyTitle');
    } else if (state === 'watching') {
      watchBtn.disabled = false;
      watchBtn.style.opacity = '';
      watchBtn.style.background = 'rgba(218,119,86,.6)';
      watchBtn.style.borderColor = T.accent;
      watchBtn.style.color = '#fff';
      watchBtn.textContent = t('btn.watch.stop');
      watchBtn.title = t('btn.watch.stopTitle');
    } else if (state === 'unfiltered') {
      // طلب المالك 2026-11-24: حالة «أصلي لوهلة» — الزرّ يعرض العودة.
      watchBtn.disabled = false;
      watchBtn.style.opacity = '';
      watchBtn.style.background = 'rgba(21,19,17,.94)';
      watchBtn.style.borderColor = T.accent;
      watchBtn.style.color = '#d8d2cc';
      watchBtn.textContent = t('btn.watch.return');
      watchBtn.title = t('btn.watch.returnTitle');
    } else if (state === 'fetching') {
      watchBtn.disabled = true;
      watchBtn.style.opacity = '0.75';
      watchBtn.style.background = 'rgba(21,19,17,.94)';
      watchBtn.style.borderColor = T.accent;
      watchBtn.textContent = t('btn.watch.fetching');
      watchBtn.title = t('btn.watch.fetchingTitle');
    } else {
      // **لا `disabled = true` هنا** (مُقاس حيّاً 2026-10-07): الزرّ المعطَّل
      // يبتلع نقرات المستخدم فلا سبيل لإعادة فحص الحال بعد سباق إقلاع
      // المضيف — ومهمّةٌ مكتملة للفيديو تبقى ميتةً أمام الزرّ. يبقى المظهر
      // خافتاً والعنوان يشرح، **والنقر يعيد الفحص** (startWatch يعيد فحص
      // الحال حين LAST فارغة) فيتعافى الزرّ بذاته متى اكتملت مهمّة الفيديو.
      watchBtn.disabled = false;
      watchBtn.style.opacity = '0.55';
      watchBtn.style.background = 'rgba(21,19,17,.94)';
      watchBtn.style.borderColor = '#5a544f';
      watchBtn.style.color = '#d8d2cc';
      watchBtn.textContent = t('btn.watch.ready');
      watchBtn.title = t('btn.watch.disabledTitle');
    }
    watchBtn.setAttribute('aria-label', watchBtn.title);
  }
  function resetBar() {
    BUSY = false;
    LAST = null;
    setProc('idle');
    setWatchBtn('disabled');
  }

  /* ── watch secondary menu (right-click): options ───────────────── */
  function closeWatchMenu() {
    document.getElementById(MENU_ID)?.remove();
    if (menuCloser) {
      document.removeEventListener('click', menuCloser);
      menuCloser = null;
    }
  }
  function toggleWatchMenu(anchor) {
    if (document.getElementById(MENU_ID)) { closeWatchMenu(); return; }
    const r = anchor.getBoundingClientRect();
    const menu = document.createElement('div');
    menu.id = MENU_ID;
    menu.style.cssText =
      `position:fixed;bottom:${window.innerHeight - r.top + 8}px;right:${window.innerWidth - r.right}px;` +
      `min-width:210px;background:${T.panel};border:1px solid ${T.border};border-radius:10px;` +
      `box-shadow:0 10px 28px rgba(0,0,0,.55);padding:8px;z-index:2147483003;` +
      `font-family:Roboto,Arial,sans-serif;font-size:12px;direction:${RTL ? 'rtl' : 'ltr'};color:${T.text};`;
    // لا خيار للمستخدم: قفز الفجوات إجباريّ (قرار المالك «اجباري لكل مستخدم لا خيار
    // لتعديلها») — حُذف الصندوق، والقائمة فيها «معالجة كاملة» وحدها.
    // **ويُبنى بعقد DOM لا بـ`innerHTML`** — كان `innerHTML` هنا هو العطل نفسه
    // المقيس في قائمة الوضع (يوتيوب يفرض Trusted Types فيرمي عليه) ⇒ هذه القائمة
    // (النقر الأيمن) **لم تكن تُفتح إطلاقاً** على يوتيوب الحقيقي. المقيس حيّاً:
    // `TypeError: Failed to set the 'innerHTML' property on 'Element': This document
    // requires 'TrustedHTML' assignment.` — ولم يرها أيّ حارس jsdom (لا يفرض Trusted Types).
    const reprocess = mkNode('button', null, t('menu.reprocess'));
    reprocess.id = 'hl-ext-reprocess';
    reprocess.type = 'button';
    reprocess.style.cssText =
      `width:100%;padding:8px 6px;background:transparent;border:none;color:${T.sub};` +
      `font-size:12px;text-align:${RTL ? 'right' : 'left'};cursor:pointer;`;
    menu.appendChild(reprocess);
    document.body.appendChild(menu);
    reprocess.addEventListener('click', () => {
      closeWatchMenu();
      // نُبقي الإنهاء الصريح هنا: startFull() ينصرف فوراً إن كان BUSY، فلا تبقى مشاهدة قائمة.
      stopWatch(true);
      resetBar();
      // «معالجة كاملة» ⇒ **مسار الحفظ** (من طلب ناتجاً يجده في مجلده).
      void startFull('save');
    });
    setTimeout(() => {
      if (!menu.isConnected) return;
      menuCloser = (e) => { if (!menu.contains(e.target)) closeWatchMenu(); };
      document.addEventListener('click', menuCloser);
    }, 0);
  }

  /* ── request + poll (buttons only, no panels) ──────────────────── */
  let pollTimer = null;
  let pollSeq = 0;
  function stopPoll() { pollSeq += 1; if (pollTimer) { clearInterval(pollTimer); pollTimer = null; } }

  /* **مدخلان للمعالجة بعقدين مختلفين** (قرار المالك 2026-09-23، بعد إفصاح
   * «لا كنس للنواتج · وناتج لكل ضغطة يتراكم»):
   *
   *   • `'watch'` — **زرّ المعالجة/المشاهدة** (‏`makeProcBtn`) و**قائمة الوضع في المشغّل**
   *     («🎵 أغنية»/«🎬 مقطع»): يرسل **علم مشاهدة صريحاً**
   *     `{type:'link', url, watch:true, mode:MODE}` ⇒ التطبيق يأخذ
   *     **المسار المؤقّت** (`bridge.rs`: `page_audio_dir()` — صوتي فقط،
   *     ولا شيء في مجلد المستخدم) **بالوضع المعروض نفسه**. فلا تتراكم ملفات في
   *     `~/Videos/HaramLite` من شريط المشغّل، **ولا يخالف المُرسَل المعروض**.
   *   • `'save'` — **«معالجة كاملة»** (والنافذة):
   *     `mode:'song'|'clip'` **بلا علم مشاهدة** ⇒ مسار الحفظ الكامل (من يطلب
   *     ناتجاً يجده في مجلده).
   *
   * **والعلم منفصل عن `mode`**: لا يُعاد العقد القديم `mode:'watch'` (التطبيق
   * يقبل `watch:true` مع `mode` — والمالك نصّ على ذلك: «أو مع `mode` كما هو؛ الشقّ
   * الآخر سيقبل الاثنين»). **و`mode` يُرسَل في العقدين**: هو ما يجعل «المعروض =
   * المُرسَل» مصدراً واحداً بعد العطل المقيس (تعليق الطلب أدناه). */
  async function startFull(kind) {
    /* **قفل البدء** (نظير قفل الإلغاء، وبنفس صنف العطل): `BUSY` يُسند **بعد**
     * `await` (أسفل: `BUSY = true;` بعد ردّ الجرس)، فبين النقرة وردّ الجرس **لا
     * شيء يمنع طلباً ثانياً**. قِيس بجاسوس مستقلّ على `2b1d8c2`: نقرتان بفرق
     * **٥٫٤ مللي** ⇒ `link` ثم `link` (والنسخة القديمة أسوأ: ثلاث نقرات ⇒ ثلاثة
     * طلبات). والعلم يُسند **متزامنةً قبل الـ`await`** فيُغلق الباب **بلا ثابت
     * زمني** — بخلاف قفل الإلغاء الذي يحتاج نافذة زمنية لأنه يواجه إيماءة قد
     * تتكرّر بعد ثوانٍ. */
    if (BUSY || STARTING) return;
    // قفل الإلغاء: نقرة تابعة لإيماءة الإلغاء نفسها لا تُحيي مهمّة (التعليل أعلاه).
    if (Date.now() - CANCELLED_AT < CANCEL_LATCH_MS) {
      toast(t('cancel.done'));
      return;
    }
    STARTING = true;
    stopWatch(true);
    resetBar();
    // Pause the page at once — the goal is hearing no music. Failures leave
    // it paused with a message (YouTube's own play button resumes the
    // original); completion waits for the manual watch button.
    const pv = pageVideo();
    if (pv) { try { pv.pause(); } catch { /* gone */ } }
    SENT_URL = location.href;
    // **الوضع من الحالة لحظة الإرسال، بعد انتظار أول قراءة** — وإلا أُرسل الافتراضيّ
    // المكتوب في الكود قبل وصول المخزَّن (التعليل في تعليق `prefsReady`).
    try { await prefsReady; } catch (e) { /* لا يُرمي: الوعد يُحلّ دائماً */ }
    let r = null;
    try {
      // **العقدان** (التعليل في تعليق `startFull`): المشاهدة بعلمها، والحفظ باختياره —
      // **وكلاهما يحمل `mode` من الحالة لحظة الإرسال**. والسبب **عطل ميداني مقيس**
      // (بلاغ المالك 2026-09-23): زرّ المعالجة كان يرسل العلم **بلا `mode`**، فيقع
      // التطبيق على إعداده الداخلي — `bridge.rs:1108-1112` ⇒ `s.watch_mode`،
      // **وافتراضيّه `"song"`** (`settings.rs:80`) — بينما المعروض في قائمتنا `clip`
      // (افتراضيّ هذا الملف) ⇒ «يعالج كـ`song` والمعروض `clip`».
      // والقياس الحيّ **قبل** الإصلاح: وضعان معروضان مختلفان (`clip` ثم `song`، بلا لمس
      // القائمة) أرسلا **الحمولة نفسها** `{watch:true}` بلا `mode` ⇒ المعروض لم يكن
      // يُقرأ أصلاً. وبعد الإصلاح: المعروض والمُرسَل **مصدر واحد** (`MODE`)،
      // ويحرسه صفّان في القياس الحيّ (‏`clip` بلا نقرة ⇒ `mode:"clip"`، و`song` بلا
      // نقرة ⇒ `mode:"song"`) فلا يُثبَّت أحدهما عشوائياً.
      const req = (kind === 'save')
        ? { type: 'link', url: location.href, mode: MODE }
        : { type: 'link', url: location.href, watch: true, mode: MODE };
      r = await native(req);
    } catch (e) {
      toast('⚠ ' + errText(e, t('start.sendFailed')), 4000);
      return;
    } finally {
      STARTING = false;   // الطلب خرج من اليد: إمّا بدأت مهمّة (`BUSY`) أو فشل الإرسال
    }
    if (!r || !r.ok) {
      toast('✗ ' + errText(r, t('start.sendFailed')), 4000);
      return;
    }
    BUSY = true;
    setProc('working', 0);
    // **والوضع المُرسَل يُطبع في التوست** (بلاغ المالك: «المعروض `clip` ويُعالج كـ`song`» —
    // فصار ما أُرسل فعلاً مقروءاً على جهاز المستخدم لحظة البدء، لا عندنا فقط).
    toast(fill(t('start.received'), { m: MODE }));
    poll();
  }

  function doCancel() {
    CANCELLED_AT = Date.now();   // قفل الإلغاء — يمنع إحياء المهمّة بنقرة تابعة
    native({ type: 'cancel' }).catch(() => {});
    stopPoll();
    resetBar();
    toast(t('cancel.done'));
  }

  /** الزرّ في الشريط ليس زرّنا: نسخة أخرى من الإضافة تملكه ⇒ نُبلغ مرّة لكل صفحة. */
  function noteForeignBar() {
    FOREIGN_BAR = true;
    if (foreignTold) return;
    foreignTold = true;
    toast('⚠ ' + t('foreign.bar'), 6000);
  }

  function canProbeFirstChunkAutoWatch(run, pageUrl, alreadyWatching, inFlight, chunkStarted) {
    return !!run
      && run.watch === true
      && (run.mode === 'clip' || run.mode === 'song')
      && run.stage !== 'download'
      && runMatchesVideo(run, pageUrl)
      && !alreadyWatching
      && !inFlight
      && !chunkStarted;
  }

  function poll() {
    stopPoll();
    const myPoll = ++pollSeq;
    let sawRunning = false; // never show an OLD job's terminal state
    let autoWatchChunkTried = false;
    let fails = 0;
    pollTimer = setInterval(async () => {
      if (myPoll !== pollSeq) return;
      try {
        const r = await native({ type: 'status' });
        if (myPoll !== pollSeq) return;
        fails = 0; // healthy again
        if (r && r.bridge_enabled === false) {
          stopPoll();
          resetBar();
          toast('⚠ ' + t('code.bridge_disabled'), 5000);
          return;
        }
        const st = (r && r.state) || {};
        if (!BUSY) return; // foreign jobs never touch our buttons
        const activeUrl = SENT_URL || location.href;
        if (st.running && (!st.running.url || runMatchesVideo(st.running, activeUrl))) {
          sawRunning = true;
          setProc('working', (st.running && st.running.pct) || 0);
          // فور جهوز المقطع الأول (chunk 0 في clip أو أول وحدة في song) تبدأ المشاهدة تلقائياً بلا انتظار بقية الفيديو.
          if (canProbeFirstChunkAutoWatch(st.running, activeUrl, !!WATCH, autoWatchInFlight, autoWatchChunkTried)) {
            const wantMode = st.running.mode;
            autoWatchInFlight = true;
            (async () => {
              try {
                const ready = wantMode === 'clip' ? await clipRouteReady() : await unitsRouteReady();
                if (!ready || !BUSY || WATCH) return;
                autoWatchChunkTried = true;
                await startWatch();
              } finally {
                autoWatchInFlight = false;
              }
            })();
          }
        } else if (st.last && ((sawRunning && !st.last.url) || sameVideo(activeUrl, st.last.url))) {
          // F-P1-16: duplicate_link is a non-fatal warning; do not terminate an
          // active watch poll or clear BUSY state because of a duplicate click.
          if (st.last.code === 'duplicate_link') {
            toast('✗ ' + errText(st.last, t('poll.failed')), 4000);
            return;
          }
          // Fast jobs can finish between 1.5s polls unseen — the recorded
          // request URL (not the title-derived filename) proves ownership.
          stopPoll();
          BUSY = false;
          if (st.last.ok) {
            LAST = {
              seconds: st.last.seconds || 0,
              kept: Array.isArray(st.last.kept) ? st.last.kept : null,
            };
            if (WATCH && typeof WATCH.onJobDone === 'function') WATCH.onJobDone(LAST);
            setProc('done');
            // ج-٣-تحوّل: اكتمال المهمّة لا يوقف الجلسة القائمة — الزرّ يبقى
            // «إيقاف» حتى تُوقف المشاهدة فعلاً (والنقر عليه يوقفها كما هو).
            // **طلب المالك 2026-11-24 — الحقن التلقائي**: اكتمال المعالجة ⇒
            // المشاهدة تبدأ وحدها، لا ضغطاً على «شاهد». علم الطيران (واحد)
            // يمنع جلسةً مزدوجة من نبضتَي poll المتتاليتين، والجلسة القائمة
            // لا تُمسّ.
            if (!WATCH && !autoWatchInFlight) {
              autoWatchInFlight = true;
              const p = startWatch();
              if (p && typeof p.finally === 'function') p.finally(() => { autoWatchInFlight = false; });
              else autoWatchInFlight = false;
            } else if (!WATCH) setWatchBtn('ready');
            toast(t('poll.ok'));
          } else {
            resetBar();
            toast('✗ ' + errText(st.last, t('poll.failed')), 4000);
          }
        }
      } catch {
        if (myPoll !== pollSeq) return;
        // Give up after 8 consecutive failures instead of polling forever
        // against a dead bridge.
        fails += 1;
        if (fails >= 8) {
          stopPoll();
          resetBar();
          toast(t('poll.bridgeLost'), 4000);
        }
      }
    }, 1500);
  }

