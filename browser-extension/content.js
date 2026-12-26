// HaramLite Bridge — YouTube content script.
// Two bar buttons, no panels, no questions asked:
//   1. Process — idle ("عالج هذا الفيديو") → click starts (video paused,
//      live % on the button) → click while busy cancels + resets → done dims
//      ("تم التجهيز") and enables Watch.
//   2. Watch — disabled until ready → enabled ("شاهد بعد إزالة الموسيقى") → click
//      applies the filter and plays (active color) → second click stops and
//      restores the original. Manual only — nothing auto-applies.
// Filtered watching: page video muted + filtered audio element, playback
// rate pinned at 1x on both sides (+ player API guard). The removed stretches
// — the silence left by muting the music — are handled per gap, MANDATORILY
// (no user option to turn it off): a NEARBY gap is SPEED UP (the audio, which
// contains no such stretch, is held while the picture's rate is raised — no
// seek at all, so no re-buffer and no frozen frame) and an isolated or long
// one is still JUMPED over, with the audio playing on untouched. Both keep
// picture and sound in step; a player that refuses the raised rate falls back
// to the jump for that gap. Drift backstop without forced sync while
// stopped, clean restore.
// 1.1.4: never rewind freely-playing audio (kickAudio was ungated on every
// play — YouTube fires play around our gap jumps; mapFullToCut is flat at the
// seam, so that write repeats the next words). Asymmetric drift. 1200ms selfSeek.
// Optional HL-SYNC tracer: localStorage['hl.synclog']='1'.
// Right-click Watch for options (gap-skip is mandatory + full reprocess).
// 2s fading toast.
// No chunk streaming, no time-stretching, no telemetry — local only.
// No trackers. All communication goes through Native Messaging.

(() => {
  const BTN_PROC = 'haramlite-yt-proc';
  const BTN_WATCH = 'haramlite-yt-watch';
  const BTN_MODE = 'haramlite-yt-mode';
  const MENU_ID = 'haramlite-yt-watchmenu';
  const MODE_MENU_ID = 'haramlite-yt-modemenu';
  const TOAST_ID = 'haramlite-toast';

  const T = {
    panel: 'rgba(31,29,27,0.97)', border: '#2E2C29',
    accent: '#DA7756', text: '#F5F2ED', sub: '#A38C85', ok: '#5DDAC8', err: '#FFB4AB',
  };

  /* ── i18n: كائن ثابت، لا بناء ديناميكي ──────────────────────────────────────
   * §٢٦ يمنع تركيب النصوص (نصّ + نصّ · `].join(` · eval · وصول محسوب)، وهذا الجدول
   * **كائن ثابت** على نمط STAGE_AR القائم في popup.js: كل نصّ واجهة عربي في هذا
   * الملف يحمل مفتاحاً، وقيمته نصّ حرفيّ واحد لكل لغة. لا يُبنى منه شيء وقت التشغيل.
   *
   * والعربية **مرجع التغطية**: الحارس check-extension-i18n.cjs يمسح هذا الملف
   * بالمرشّح الواسع (أي نصّ يحمل محرفاً عربياً واحداً، والمختلط مثل
   * «HaramLite — جاهز للمشاهدة» عربيٌّ عند مستخدم إنجليزي) ويُسقط أيّ نصّ عربي
   * خارج هذا الجدول، ويفرض تكافؤ المفاتيح في الاتجاهين.
   *
   * واختيار اللغة بلا مفتاح تخزين جديد (§٢٧ يقفل localStorage على 'hl.synclog') وبلا
   * chrome.i18n وبلا _locales (مقيس: لا وجود لهما في هذا المشروع ولا في المانيفست)
   * ⇒ الاختيار من `navigator.language`/`navigator.languages` وهو **لغة واجهة
   * المتصفح** لا لغة الصفحة، وهذا هو الصواب: مستخدم إنجليزي يشاهد فيديو عربياً
   * يجب أن يرى واجهة إنجليزية، والعكس.
   */
  const I18N = {
    ar: {
      // أزرار الشريط
      'btn.proc.idle': 'عالج هذا الفيديو',
      'btn.proc.workingTitle': 'HaramLite — جارٍ العمل (نقرة للإلغاء)',
      'btn.proc.done': 'تم التجهيز ✓',
      'btn.proc.doneTitle': 'HaramLite — جاهز للمشاهدة',
      'btn.proc.idleTitle': 'HaramLite — معالجة هذا الفيديو على جهازك',
      'btn.watch.ready': 'شاهد بعد إزالة الموسيقى ▶',
      'btn.watch.readyTitle': 'HaramLite — مشاهدة مفلترة',
      // طلب المالك 2026-11-24: أثناء المشاهدة الزرّ ليس إيقافاً كاملاً —
      // بل «اسمع الأصلي لوهلة» والعودة تلقائية عند جاهزية الموضع (أو بالضغط
      // مجدداً). (القيمة تغيّرت والاسم باقٍ كي لا تتحرك أسماء المفاتيح
      // عند الحوارس.)
      'btn.watch.stop': 'اسمع الأصلي لوهلة ▶',
      'btn.watch.stopTitle': 'HaramLite — اسمع الصوت الأصلي لوهلة؛ تعود الفلترة تلقائياً عند جاهزية الموضع أو بالضغط مجدداً',
      'btn.watch.return': 'عُد للصوت المعالج ▶',
      'btn.watch.returnTitle': 'HaramLite — العودة إلى الصوت المعالج',
      'btn.watch.fetching': 'جارٍ الجلب…',
      'btn.watch.fetchingTitle': 'HaramLite — جلب الصوت المفلتر',
      'btn.watch.disabledTitle': 'HaramLite — يفعَّل بعد التجهيز',
      'btn.watch.fetchingPct': 'جارٍ الجلب… {pct}%',
      // اختيار الوضع من الصفحة (بلاغ المالك 2026-09-23: لا زرّ في المشغّل يفرّق
      // بين «أغنية» و«مقطع») — الزرّ يعرض الوضع الحالي، ونقرته تفتح قائمة الوضعين.
      'btn.mode.song': '🎵 أغنية',
      'btn.mode.clip': '🎬 مقطع',
      'btn.mode.title': 'HaramLite — اختر نوع المعالجة (أغنية أو مقطع)',
      'mode.title': 'نوع المعالجة',
      'menu.song': '🎵 أغنية — فصل كامل + قصّ الصمت',
      'menu.clip': '🎬 مقطع — إزالة الموسيقى وحدها',
      // قائمة النقر الأيمن
      'menu.reprocess': '↻ معالجة كاملة',
      // نسخة أخرى من الإضافة تملك أزرار الصفحة (تعايش مقيس: معرّف الزرّ ثابت)
      'foreign.bar': 'نسخة أخرى من إضافة HaramLite مفعَّلة وتحرس أزرار هذا المشغّل — عطّلها من chrome://extensions ثم أعد تحميل الصفحة، وإلا فالإلغاء والوضع لا يعملان من هذه النسخة',
      // الجسر
      'bridge.noResponse': 'فشل الاتصال',
      'bridge.notInstalled': 'تطبيق HaramLite المكتبي غير مثبّت أو لم يُشغَّل بعد — ثبّت التطبيق وشغّله ثم أعد تشغيل المتصفح',
      // بدء المعالجة
      'start.sendFailed': 'فشل الإرسال',
      'start.received': '✓ استُلم الرابط — بدء التنزيل (الوضع المُرسَل: {m})',
      'cancel.done': '⏹ أُلغيت المعالجة — اضغط للبدء من جديد',
      // نتيجة الاستطلاع
      'poll.ok': 'تم التجهيز ✓ — شاهد بعد إزالة الموسيقى ▶',
      'poll.failed': 'فشلت المعالجة',
      'poll.bridgeLost': '⚠ انقطع الاتصال بتطبيق HaramLite — شغّل التطبيق وفعّل التكامل ثم أعد المحاولة',
      // جلب الصوت المفلتر
      'fetch.emptyReply': 'رد فارغ من التطبيق — أعد المحاولة',
      'fetch.partialFile': 'ملف ناقص — أعد المحاولة',
      'fetch.failed': 'تعذر الجلب',
      'fetch.decodeFailed': 'تعذر قراءة الصوت المفلتر',
      'fetch.unsupported': 'صيغة غير مدعومة في المتصفح',
      // الدفعة ب: الجلب التدريجي والطبقة
      'fetch.stalled': 'توقّف إنتاج صوت الصفحة عن النمو — أعد المحاولة بعد قليل',
      'watch.incremental.waiting': 'المعالجة لم تصل إلى هنا بعد',
      'watch.incremental.priority': 'اجعل الأولوية لهذا المقطع',
      'watch.incremental.sent': 'سيبدأ التطبيق من المقطع {n} — والباقي يليه',
      // ج-٣-تحوّل (0.3.0): زرّ «أكمل دون فلترة» على طبقة الانتظار (§٢-2) —
      // والعنوان هو جملة المالك الحرفية، والسطران توستا دخول الحالة وخروجها.
      'watch.unfiltered.btn': 'أكمل دون فلترة',
      'watch.unfiltered.title': 'أكمل الاستماع دون فلترة حتى ينتهي المقطع الحالي ثم طبّق الفلترة مباشرة',
      'watch.unfiltered.on': '▶ صوت أصلي — تعود الفلترة تلقائياً عند جاهزية الموضع',
      'watch.filtered.back': '✓ عاد الصوت المفلتر',
      // ج-٣-تحوّل (§٢-1): سطور أحداث المشاهدة في **السجل المرئي للتطبيق** —
      // لا صمت تشخيصياً بعد اليوم. كل انتقال في آلة الحالات وكل حدث جلسة
      // (بداية · خدمة وحدة · نهاية · توقف) يمرّ منها.
      'log.watch.start': 'مشاهدة مفلترة: بدأت الجلسة — المسار {route}',
      'log.watch.unit': 'مشاهدة مفلترة: وُلِّدت الوحدة {k} — حتى {s} ث',
      'log.watch.end': 'مشاهدة مفلترة: انتهى الإنتاج عند الوحدة {k} — الجلسة تسلمت ما وُلِّد كله',
      'log.watch.endFailed': 'مشاهدة مفلترة: انتهت الجلسة بعطل — {e}',
      'log.watch.stop': 'مشاهدة مفلترة: أوقفت الجلسة — عاد الصوت الأصلي',
      'log.sw.pause': 'مشاهدة مفلترة: إيقاف مؤقت عند {s} ث — وحدة هذا الموضع لم تجهز بعد (الافتراضي: الانتظار)',
      'log.sw.resume': 'مشاهدة مفلترة: استئناف عند {s} ث — وحدة الموضع جاهزة',
      'log.sw.switch': 'مشاهدة مفلترة: تحوّل إلى الصوت المفلتر عند {s} ث — زمن التبديل {ms} مللي',
      'log.sw.unfiltered': 'مشاهدة مفلترة: المستخدم أكمل دون فلترة عند {s} ث — يعود الفلترة تلقائياً عند الجاهزية',
      'log.sw.enforce': 'مشاهدة مفلترة: أُعيد الإيقاف عند {s} ث — الوحدة لم تجهز والإيقاف هو الافتراضي',
      // سطر المشاهدة
      'watch.line': '▶ مشاهدة مفلترة — الصوت من المعالجة المحلية',
      'watch.lineAgo': '▶ مشاهدة مفلترة — الصوت من المعالجة المحلية (عولجت في {s} ث)',
      // المشاهدة
      'watch.needMap': '✗ ابنِ الخريطة أولاً — اضغط «عالج هذا الفيديو»',
      'watch.noVideo': '✗ لم يُعثر على فيديو الصفحة',
      'watch.mapMissing': '✗ إخراج مقصوص الصمت بلا خريطة — اطلب المعالجة من جديد',
      'watch.playAudio': '▶ اضغط تشغيل لبدء الصوت المفلتر',
      'watch.playVideo': '▶ اضغط تشغيل الفيديو لبدء المشاهدة',
      'watch.stopped': '⏹ توقفت المشاهدة — عاد صوت الصفحة الأصلي',
      // رموز خطأ التطبيق المستقرّة (`code` في عقد الجسر — م٦-ج).
      // والعطل المقيس: نصوص التطبيق تصل عربية فتُعرض في واجهة إنجليزية؛ فهذه
      // المداخل هي ترجمتها بالرمز، ويحرس التقابل `scripts/check-bridge-codes.cjs`.
      // و`{e}` في `code.engine_error`: التفصيل الخام من المحرّك، ويُملأ بـ`fill`.
      'code.duplicate_link': 'هذا الرابط طُلب من قبل في هذه الجلسة — تخطي المكرر',
      'code.cancelled_by_user': 'أُلغيت المعالجة من قبل المستخدم',
      'code.download_cancelled': 'أُلغي التنزيل من قبل المستخدم',
      'code.internal_error': 'عطل داخلي — أعد المحاولة',
      'code.engine_error': 'فشل المحرّك: {e}',
      'code.unknown_message': 'رسالة غير معروفة بين الإضافة والتطبيق',
      'code.bad_input': 'طلب غير صالح',
      'code.bridge_disabled': 'التكامل مع المتصفح موقوف في إعدادات HaramLite — افتح الإعدادات وفعّل «التكامل مع المتصفح»',
      // ── **الرموز الفرعية لعطل المحرّك** (`subcode` — ط-١٢ · البند ٤) ──────────
      // **العطل المقيس**: `code.engine_error` وحده لا يقول **أيّ** عطل، فكان
      // `{e}` يُملأ بـ`detail` الخام من المحرّك — وهو **عربي دائماً** (التطبيق
      // يصوغه) ⇒ فالقارئ الإنجليزي يرى «Engine failed: أداة مفقودة: ffmpeg».
      // والرموز التسعة مصدرها كتلة `SUB_ENGINE_*` في `src-tauri/src/bridge.rs`،
      // وتُقابلها هنا **في مساحة أسماء ثانية** (`sub.*` لا `code.*`) لأن حارس
      // `scripts/check-bridge-codes.cjs` يفرض تقابلاً **تامّاً** بين `code.*`
      // والرموز المُصدَرة من الرست — وإدخال التسعة فيه كان سيُرخي ذلك الثابت أو
      // يخالقه. ويحرس التقابلَ في `sub.*` الحارس نفسه، في الاتجاهين.
      'sub.engine_cancelled': 'أُلغيت المعالجة من قبل المستخدم',
      'sub.engine_model_missing': 'نموذج الفصل غير موجود في مجلد النماذج',
      'sub.engine_tool_missing': 'أداة مطلوبة مفقودة (ffmpeg أو ffprobe أو yt-dlp)',
      'sub.engine_busy': 'الملف قيد المعالجة في مهمّة أخرى',
      'sub.engine_bad_input': 'مدخل غير صالح — الملف غير مقروء أو ليس ستيريو',
      'sub.engine_io': 'خطأ ملفات أثناء الفصل',
      'sub.engine_inference': 'فشل نداء الاستدلال (جلسة ONNX أو تشغيل النموذج)',
      'sub.engine_slot_wait': 'لم تتيسّر فتحة الفصل (مهلة أو رفض تراكبي)',
      'sub.engine_other': 'عطل محرّك غير مصنَّف',
      // و**وقوعٌ بلا رمز فرعي معروف**: الرمز مجهول (تطبيق أحدث من الإضافة) أو
      // غائب، والتفصيل عربي، والقارئ غير عربي ⇒ جملة إنجليزية، **والسبب لا
      // يُفقد**: يُصدَر في سجلّ الصفحة وفي سجلّ التطبيق (انظر `errText`).
      'err.engine_untranslated': 'فشل المحرّك — التفصيل في سجلّ التطبيق',
      'outdated.warn': '⚠ نسخة تطبيق HaramLite قديمة — يُرجى التحديث إلى 0.3.1 أو أحدث',
      'outdated.warnVersion': '⚠ نسخة تطبيق HaramLite ({v}) قديمة — يُرجى التحديث إلى 0.3.1 أو أحدث',
    },
    en: {
      'btn.proc.idle': 'Process this video',
      'btn.proc.workingTitle': 'HaramLite — working (click to cancel)',
      'btn.proc.done': 'Ready ✓',
      'btn.proc.doneTitle': 'HaramLite — ready to watch',
      'btn.proc.idleTitle': 'HaramLite — process this video on your machine',
      'btn.watch.ready': 'Watch without music ▶',
      'btn.watch.readyTitle': 'HaramLite — watch filtered',
      // Same semantic change as the Arabic block (owner request 2026-11-24).
      'btn.watch.stop': 'Hear original for a moment ▶',
      'btn.watch.stopTitle': 'HaramLite — hear the original audio for a moment; filtering returns automatically (or press again)',
      'btn.watch.return': 'Back to filtered audio ▶',
      'btn.watch.returnTitle': 'HaramLite — return to the filtered audio',
      'btn.watch.fetching': 'Fetching…',
      'btn.watch.fetchingTitle': 'HaramLite — fetching the filtered audio',
      'btn.watch.disabledTitle': 'HaramLite — enabled after processing',
      'btn.watch.fetchingPct': 'Fetching… {pct}%',
      'btn.mode.song': '🎵 Song',
      'btn.mode.clip': '🎬 Clip',
      'btn.mode.title': 'HaramLite — choose what to process (song or clip)',
      'mode.title': 'Processing mode',
      'menu.song': '🎵 Song — full separation + silence trimming',
      'menu.clip': '🎬 Clip — remove the music only',
      'menu.reprocess': '↻ Full reprocess',
      'foreign.bar': 'Another copy of the HaramLite extension is enabled and owns this player’s buttons — disable it in chrome://extensions, then reload the page; otherwise cancel and mode will not work from this copy',
      'bridge.noResponse': 'Connection failed',
      'bridge.notInstalled': 'HaramLite desktop app is not installed or not registered yet — install and launch the app, then restart your browser',
      'start.sendFailed': 'Send failed',
      'start.received': '✓ Link received — starting the download (mode sent: {m})',
      'cancel.done': '⏹ Processing cancelled — press to start again',
      'poll.ok': 'Ready ✓ — watch without music ▶',
      'poll.failed': 'Processing failed',
      'poll.bridgeLost': '⚠ Lost connection to the HaramLite app — run the app, enable the integration, then retry',
      'fetch.emptyReply': 'Empty reply from the app — retry',
      'fetch.partialFile': 'Incomplete file — retry',
      'fetch.failed': 'Fetch failed',
      'fetch.decodeFailed': 'Could not read the filtered audio',
      'fetch.unsupported': 'Format not supported in this browser',
      // Batch B: incremental fetch and the priority overlay
      'fetch.stalled': 'Page-audio production stopped growing — retry shortly',
      'watch.incremental.waiting': 'Processing has not reached this point yet',
      'watch.incremental.priority': 'Prioritize from here',
      'watch.incremental.sent': 'The app will start from segment {n} — the rest follows',
      // C-3-switch (0.3.0): the "continue unfiltered" button on the waiting
      // overlay (owner's field note §2-2) — title carries the owner's wording.
      'watch.unfiltered.btn': 'Continue unfiltered',
      'watch.unfiltered.title': 'Keep listening unfiltered until this stretch ends, then apply the filter immediately',
      'watch.unfiltered.on': '▶ Original audio — filtering resumes automatically when this position is ready',
      'watch.filtered.back': '✓ Filtered audio is back',
      // C-3-switch (§2-1): watch events reach the app's VISIBLE event log —
      // no diagnostic silence. Every machine transition and session event
      // (start · unit served · end · stop) goes through these lines.
      'log.watch.start': 'Filtered watch: session started (route: {route})',
      'log.watch.unit': 'Filtered watch: unit {k} served — up to {s}s',
      'log.watch.end': 'Filtered watch: production ended at unit {k} — the session received everything served',
      'log.watch.endFailed': 'Filtered watch: session ended with a fault — {e}',
      'log.watch.stop': 'Filtered watch: session stopped — original audio restored',
      'log.sw.pause': 'Filtered watch: paused at {s}s — this position\'s unit is not ready yet (default: wait)',
      'log.sw.resume': 'Filtered watch: resumed at {s}s — the position\'s unit is ready',
      'log.sw.switch': 'Filtered watch: switched to filtered audio at {s}s — switch took {ms}ms',
      'log.sw.unfiltered': 'Filtered watch: user continued unfiltered at {s}s — filtering returns automatically when ready',
      'log.sw.enforce': 'Filtered watch: paused again at {s}s — the unit is not ready and pausing is the default',
      'watch.line': '▶ Filtered watching — audio from local processing',
      'watch.lineAgo': '▶ Filtered watching — audio from local processing (processed in {s}s)',
      'watch.needMap': '✗ Build the map first — press “Process this video”',
      'watch.noVideo': '✗ No page video found',
      'watch.mapMissing': '✗ The processed audio has no timing map — request processing again',
      'watch.playAudio': '▶ Press play to start the filtered audio',
      'watch.playVideo': '▶ Press play on the video to start watching',
      'watch.stopped': '⏹ Watching stopped — the page audio is back',
      'code.duplicate_link': 'This link was already requested in this session — skipping the duplicate',
      'code.cancelled_by_user': 'Processing was cancelled by the user',
      'code.download_cancelled': 'The download was cancelled by the user',
      'code.internal_error': 'Internal error — try again',
      'code.engine_error': 'Engine failed: {e}',
      'code.unknown_message': 'Unknown message between the extension and the app',
      'code.bad_input': 'Invalid request',
      'code.bridge_disabled': 'Browser integration is turned off in HaramLite Settings — open Settings and enable browser integration',
      'sub.engine_cancelled': 'Processing was cancelled by the user',
      'sub.engine_model_missing': 'The separation model is missing from the models folder',
      'sub.engine_tool_missing': 'A required tool is missing (ffmpeg, ffprobe or yt-dlp)',
      'sub.engine_busy': 'The file is already being processed by another job',
      'sub.engine_bad_input': 'Invalid input — the file is unreadable or not stereo',
      'sub.engine_io': 'A file error occurred during separation',
      'sub.engine_inference': 'The inference call failed (ONNX session or model run)',
      'sub.engine_slot_wait': 'The separation slot never became available (timeout or overlap refused)',
      'sub.engine_other': 'An unclassified engine fault',
      'err.engine_untranslated': 'Engine failed — the app reported the reason in Arabic; the full text is in the app log and the page console',
      'outdated.warn': '⚠ Your HaramLite desktop app is outdated — please update to v0.3.1 or newer',
      'outdated.warnVersion': '⚠ Your HaramLite desktop app (v{v}) is outdated — please update to v0.3.1 or newer',
    },
  };

  /* اختيار اللغة: دالّة **نقية** (قائمة لغات ⇒ لغة مدعومة) ليستخرجها الحارس
   * ويختبرها بمدخلات مصنوعة بلا متصفّح — كما تُستخرج بقية الدوال النقية.
   *
   * والقائمة تُقرأ **بترتيب المتصفح** (`navigator.languages` مرتَّبة بتفضيل
   * المستخدم) فيُختار أول لغة مدعومة فيها. مقصود: من ضبط [fr, ar] لا نُلبسه
   * الإنجليزية وهو قد أعلن أنه يقرأ العربية؛ ومن ضبط [de, en] يأخذ الإنجليزية.
   * وإن لم تكن في القائمة عربية ولا إنجليزية ⇒ **الإنجليزية** (لغة المتصفح
   * الافتراضية في المتجر، والعربية تُدرَج صريحةً فتصل لأهلها).
   */
  function pickLang(list) {
    const arr = Array.isArray(list) ? list : [list];
    for (const raw of arr) {
      if (typeof raw !== 'string') continue;
      const tag = raw.toLowerCase();
      if (tag === 'ar' || tag.indexOf('ar-') === 0) return 'ar';
      if (tag === 'en' || tag.indexOf('en-') === 0) return 'en';
    }
    // لغة غير عربية ولا إنجليزية (فرنسية · تركية · …) ⇒ الإنجليزية.
    return 'en';
  }
  /* اللغة: **الافتراضيّ لغة واجهة المتصفّح** كما كان بالضبط (لا يكسر السلوك
   * القائم ولا اختبارات `pickLang`)، و**تفضيل صريح** من النافذة يغلبه: مفتاح
   * `hl.lang` في `chrome.storage.local` — بلاغ المالك (2026-09-23): «زر اللغة
   * بالإضافة لم أجده حتى أحوّله إلى اللغة الإنجليزية».
   *
   * و`localStorage` **لا يصلح لحمل هذا التفضيل**: `content.js` يعمل في أصل
   * **الصفحة** (`youtube.com`) لا في أصل الإضافة، فقراءة ما كتبته النافذة منه
   * مستحيلة — ولذلك `chrome.storage` (يقرأه الطرفان ويُشعِر بالتغيّر).
   */
  let LANG = pickLang(
    (typeof navigator !== 'undefined' && navigator.languages && navigator.languages.length)
      ? navigator.languages
      : [(typeof navigator !== 'undefined' && navigator.language) || 'en']
  );
  let RTL = LANG === 'ar';
  /** اللغة المخزَّنة الصالحة: `ar`/`en` فقط — وأي شيء آخر (أو غياب) ⇒ بلا تفضيل. */
  function storedLang(value) {
    return (value === 'ar' || value === 'en') ? value : null;
  }
  /** نصّ الواجهة بمفتاحه. مفتاح مجهول ⇒ العربية (المرجع) لا فراغ. */
  function t(key) {
    const row = I18N[LANG] || I18N.ar;
    return (key in row) ? row[key] : I18N.ar[key];
  }
  /** {pct} · {s} — استبدال موضعي لنصّ **من الجدول**، بلا تركيب نصّ جديد. */
  const fill = (s, vars) => s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? String(vars[k]) : m));

  /** **الرموز الفرعية التسعة ⇒ نصّها.** جدول **ثابت** لا `'sub.' + subcode`
   *  محسوباً، **وكل قيمة نداءٌ بمفتاح حرفيّ** (`() => t('sub.…')`) لا مفتاحاً
   *  محسوباً: `t(subKey)` كان سيخالف §٢٦ (مفتاح محسوب يُخفي النصّ عن الحارس)
   *  ويُسقط حارس «لا مفتاح بلا مستهلك» فيعدّ التسعة **ميتة** — وهو بعينه ما
   *  يجعل المفتاح المحسوب عطباً لا اختصاراً. والرموز مصدرها كتلة `SUB_ENGINE_*`
   *  في `src-tauri/src/bridge.rs`، ويحرس التقابلَ في الاتجاهين
   *  `scripts/check-bridge-codes.cjs` (ناقص ⇒ سقوط · زائد ⇒ سقوط). */
  const SUB_TEXT = {
    engine_cancelled: () => t('sub.engine_cancelled'),
    engine_model_missing: () => t('sub.engine_model_missing'),
    engine_tool_missing: () => t('sub.engine_tool_missing'),
    engine_busy: () => t('sub.engine_busy'),
    engine_bad_input: () => t('sub.engine_bad_input'),
    engine_io: () => t('sub.engine_io'),
    engine_inference: () => t('sub.engine_inference'),
    engine_slot_wait: () => t('sub.engine_slot_wait'),
    engine_other: () => t('sub.engine_other'),
  };
  /** محارف عربية (النطاقان الأساسي والإضافي). يقيس **هل النصّ عربي** لا **هل
   *  القارئ عربي**: الثاني يقرّره `RTL` من اللغة المُختارة، والأول يقرّر أيّ
   *  جملة تُعرض حين لا رمز فرعي معروف. */
  const ARABIC = /[\u0600-\u06FF\u0750-\u077F]/;

  /* نصّ خطأ التطبيق: **الترجمة برمزه المستقرّ** `code`، وإلا فالنصّ الخام كما هو.
   *
   * والعقد (م٦-ج): التطبيق يُصدر `{ ok:false, error:<نصّه كما هو>, code:<رمز> }`،
   * فالقارئ القديم يقرأ `error` ويتجاهل ما لا يعرفه، وهذا القارئ يترجم بالرمز —
   * فالنصّ العربي لا يظهر في واجهة إنجليزية. ورمز **مجهول** (تطبيق أحدث من
   * الإضافة) يقع على `error` الخام: توافق خلفي، ولا فراغ ولا خطأ مكتوم.
   *
   * والربط **جدول ثابت**: رمز ⇒ مفتاح `code.<رمز>` في `I18N` أعلاه، وكلٌّ بمفتاح
   * نصّ حرفيّ (§٢٦ يمنع المفتاح المحسوب). ويحرس التقابل في الاتجاهين
   * `scripts/check-bridge-codes.cjs`: رمز في الرست بلا مدخل هنا يُسقطه، ومدخل
   * هنا بلا رمز في الرست يُسقطه، وموضع خطأ في الرست لا يمرّر رمزاً يُسقطه.
   *
   * والاتجاه **لا يُشتقّ من هذا النصّ** بل من `RTL` (اللغة المُختارة)، فالعربية
   * الخام في واجهة إنجليزية تبقى `ltr` — القاعدة المُعلَنة، لا استنتاج من المحتوى.
   *
   * ── وط-١٢/البند ٤: طبقة **`subcode`** فوق `code` ──────────────────────────
   * **العطل المقيس**: `code.engine_error` وحده لا يقول **أيّ** عطل، فكان `{e}`
   * يُملأ بـ`detail` الخام — وهو **عربي دائماً** لأن التطبيق يصوغه ⇒ «Engine
   * failed: أداة مفقودة: ffmpeg» عربيةٌ داخل جملة إنجليزية. والرست يُصدر معه
   * **`subcode`** من تسعة (`bridge.rs` — كتلة `SUB_ENGINE_*`) و`detail` صريحاً.
   *   · `subcode` **معروف** ⇒ جملة مترجَمة بلغة القارئ (`sub.*`).
   *   · `subcode` **غائب أو مجهول** (تطبيق أحدث من الإضافة) ⇒ `detail` الخام
   *     حرفياً كما كان — **إلا** أن يكون عربياً وقارئُنا غير عربي: فحينها جملة
   *     إنجليزية، **والسبب لا يُفقد** (يُصدَر في سجلّ الصفحة، وهو في سجلّ
   *     التطبيق أصلاً). وهذا هو **الحدّ المعلَن**: لا ترجمة آليّة لنصّ حرّ، ولا
   *     عربية على سطح إنجليزي، ولا سبب يُكتَم. */
  function errText(err, fallback) {
    const raw = String((err && (err.message || err.error)) || fallback || '');
    if (!(err && err.code) && /native messaging host not found|no such native application/i.test(raw)) {
      return t('bridge.notInstalled');
    }
    switch ((err && err.code) || '') {
      case 'duplicate_link': return t('code.duplicate_link');
      case 'cancelled_by_user': return t('code.cancelled_by_user');
      case 'download_cancelled': return t('code.download_cancelled');
      case 'internal_error': return t('code.internal_error');
      case 'engine_error': {
        // ① **الرمز الفرعي أولاً**: جملة مترجَمة، والسبب يبقى في الحمولة
        //    (`error` و`detail` كما يصوغهما الرست — لم يُمسّا).
        const say = SUB_TEXT[String((err && err.subcode) || '')];
        if (say) return say();
        // ② بلا رمز فرعي معروف. والتفصيل يُقرأ بنفس ترتيب `raw` أعلاه
        //    (`message` أولاً: `bridgeError` يبني `Error` فالنصّ في `message`).
        const detail = String((err && (err.detail || err.message || err.error)) || fallback || '');
        if (LANG !== 'ar' && ARABIC.test(detail)) {
          try {
            console.warn('[HaramLite] engine_error — raw detail kept:', detail);
          } catch (_) { /* console مقيَّد في صفحة غريبة: لا يُسقط العرض */ }
          return t('err.engine_untranslated');
        }
        return fill(t('code.engine_error'), { e: detail });
      }
      case 'unknown_message': return t('code.unknown_message');
      case 'bad_input': return t('code.bad_input');
      case 'bridge_disabled': return t('code.bridge_disabled');
      default: return raw;
    }
  }

  let procBtn = null;
  let watchBtn = null;
  let modeBtn = null;
  let menuCloser = null;
  let modeCloser = null;
  let toastTimer = 0;
  let BUSY = false;
  let LAST = null;
  let LAST_STATE = null;
  let WATCH = null;
  // طلب المالك 2026-11-24 (الحقن التلقائي): علم طيران واحد يمنع جلسةً مزدوجة
  // حين تنادي نبضتا poll المتتاليتان startWatch قبل أن تُسند الجلسة (الجلب
  // يستغرق ثوانٍ وWATCH يُسند بعد اكتماله).
  let autoWatchInFlight = false;
  let SENT_URL = null;
  /* حالة الأزرار المعروضة **مسجَّلة** لا مشتقّة: مبدّل اللغة (بند ٤) يحتاج إعادة
   * رسم ما هو معروض الآن بمفاتيح اللغة الجديدة، ولو أُعيد الرسم من `BUSY`/`LAST`
   * وحدهما لضاع رقم النسبة المعروض (`setProc('working', pct)`) فيُقرأ 0%. */
  let PROC_VIEW = { state: 'idle', pct: 0 };
  let WATCH_VIEW = 'disabled';
  /* وضع المعالجة المختار من الصفحة (بند ٣): `song` أو `clip`، ويُحفظ في
   * `chrome.storage.local['hl.popup.mode']` — **المفتاح نفسه** الذي تكتبه النافذة،
   * فيتفق السطحان على تفضيل واحد بدل تفضيلين يتناقضان. والافتراضيّ `clip` كما في
   * النافذة (`popup.js` — `let mode = 'clip'`). */
  let MODE = 'clip';

  /* ── `chrome.storage.local`: اللغة والوضع — وصفر سقوط إن غاب الـAPI ─────────
   * الحارس البنيوي (`scripts/check-extension-i18n.cjs`) يعدّ مفاتيح `localStorage`
   * **بالاسم**؛ وهذان المفتاحان في `chrome.storage` لا في `localStorage` (السبب
   * في تعليق اللغة أعلاه)، فيُعلَنان في `TARGETS` بالاسم نفسه مع تعليلهما.
   * و`chrome.storage` غير متاح في كل بيئة قياس (شيم الحارس)، فالقراءة **مُسيَّجة**
   * بـ`try` وبفحص وجود الواجهة: غيابها يعني «لا تفضيل» لا انهيار السكربت كله.
   */
  function readPrefs(keys, cb) {
    try {
      if (typeof chrome === 'undefined' || !chrome.storage || !chrome.storage.local) { cb({}); return; }
      chrome.storage.local.get(keys, (got) => {
        if (chrome.runtime && chrome.runtime.lastError) { cb({}); return; }
        cb(got || {});
      });
    } catch (e) {
      cb({});
    }
  }
  function applyPrefs(got) {
    const l = storedLang(got && got['hl.lang']);
    if (l) applyLang(l);
    const m = got && got['hl.popup.mode'];
    if (m === 'song' || m === 'clip') MODE = m;
    paintModeBtn();
  }
  /* **وعد جهوز التفضيلات** — والسبب عطل من صنف «الحالة لا الحدث» قِيس على الشجرة:
   * أول قراءة من `chrome.storage` **غير متزامنة**، فلو ضغط المستخدم الزرّ قبل وصولها
   * لبقي `MODE` على الافتراضيّ **المكتوب في الكود** (`'clip'`) بينما المخزَّن شيء آخر
   * (‏`song`) ⇒ **يُرسَل غير ما اختاره المستخدم**، ويُعرض غير ما سيُنفَّذ. فالإرسال
   * **ينتظر** هذا الوعد. ولا مهلة إضافية: الوعد يُحلّ دائماً — من ردّ `chrome.storage`
   * أو من فرع غياب الواجهة في `readPrefs`، ومن `onChanged` أيضاً (تغييرٌ وصل يعني
   * أنّ التخزين مقروء). */
  const prefsState = { done: false, resolve: null };
  const prefsReady = new Promise((res) => { prefsState.resolve = res; });
  function prefsFinished() {
    if (prefsState.done) return;
    prefsState.done = true;
    prefsState.resolve();
  }
  readPrefs(['hl.lang', 'hl.popup.mode'], (got) => { applyPrefs(got); prefsFinished(); });
  try {
    if (typeof chrome !== 'undefined' && chrome.storage && chrome.storage.onChanged) {
      chrome.storage.onChanged.addListener((changes) => {
        // تغييرٌ من **تبويب آخر** أو من النافذة: المتصفّح يبثّه إلى كل مستمعي
        // `storage.onChanged` — ومنهم سكربتات المحتوى في التبويبات المفتوحة — فالصفحة
        // تتبع التغيير بلا إعادة تحميل. (وهو ما يحلّ حالة المالك: اختار `clip` في
        // مقطع سابق، فهل يصل اختياره إلى تبويب مفتوح؟ — يُقاس صراحةً في الحارس.)
        if (changes && (changes['hl.lang'] || changes['hl.popup.mode'])) {
          const next = {};
          if (changes['hl.lang']) next['hl.lang'] = changes['hl.lang'].newValue;
          if (changes['hl.popup.mode']) next['hl.popup.mode'] = changes['hl.popup.mode'].newValue;
          applyPrefs(next);
        }
        prefsFinished();
      });
    }
  } catch (e) { /* بلا `chrome.storage` — لا تتبّع، ولا انهيار */ }

  /** يعرض لغةً مختارة على الصفحة: تُعيد رسم المعروض بمفاتيحها **واتجاهه**. */
  function applyLang(next) {
    if (next !== 'ar' && next !== 'en') return;   // قيمة غريبة ⇒ لا تغيير
    if (next === LANG) return;
    LANG = next;
    RTL = next === 'ar';
    closeWatchMenu();
    closeModeMenu();
    repaintBar();
  }
  /** الاتجاه المُشتقّ من اللغة — يُسند إلى **كل** سطح يرسمه هذا الملف. */
  function dirNow() { return RTL ? 'rtl' : 'ltr'; }
  /* إعادة رسم ما هو معروض (لا إنشاء جديد): الأزرار بحالتها المسجَّلة **وباتجاهها**.
   *
   * **والاتجاه يُعاد إسناده هنا صراحةً** — وهذا إصلاح عطل قِيس بجاسوس مستقلّ على
   * `2b1d8c2`: `barBtnBase()` هي الوحيدة التي تُسند `direction`، وتُنادى في مواضع
   * **الإنشاء** الثلاثة وحدها، فإعادة الرسم كانت تُغيّر النصّ **وتترك `direction`
   * القديم** ⇒ يعود عيب bidi نفسه من باب التبديل الحيّ (نصّ إنجليزي في حاوية
   * `rtl`). القياس: إقلاع بمخزَّن `ar` ⇒ `{procDir:"rtl",watchDir:"rtl",modeDir:"rtl"}`،
   * ثم تبديل حيّ إلى `en` ⇒ النصّ `"Process this video"` والاتجاهات **`rtl` كما هي**.
   * (وهو نفس صنف العطل الذي يقول تعليق `barBtnBase` إنه أُصلح — فلا يجوز أن يعود
   * من مسار التبديل.) */
  function repaintBar() {
    setProc(PROC_VIEW.state, PROC_VIEW.pct);
    setWatchBtn(WATCH_VIEW);
    paintModeBtn();
    for (const b of [procBtn, watchBtn, modeBtn]) {
      if (b) b.style.direction = dirNow();
    }
  }

  /* ── قفل الإلغاء (بند ١أ) ────────────────────────────────────────────────────
   * العطل المقيس (سجلّ التطبيق `haramlite.log.2026-09-23`): إلغاء عند
   * `10:39:53.609` ثم `طلب من المتصفح: …AJOOve4s0_8` عند `10:39:53.616` — **٧ مللي**
   * بعده — ثم `watch-temp request` فمهمّة كاملة «أُلغيت: false» ونغمة انتهاء.
   *
   * والسطر `watch-temp request` **يحسم المُرسِل**: `bridge.rs:1097` لا يطبعه إلا على
   * مسار `watch`، و`job_watch_of` (`bridge.rs:817-820`) لا يجعله صحيحاً إلا بـ
   * `mode == "watch"` — وهذا الحقل كان يُرسله في 1.1.8 **موضع واحد فقط**:
   * `startFull()` في هذا الملف. و`doCancel()` هي المسار الوحيد إلى `cancel`، ومن
   * `resetBar()` تُصفّر `BUSY` **متزامنةً** ⇒ الزرّ يعود «عالج هذا الفيديو» في اللحظة
   * نفسها، فالنقرة الثانية من **الإيماءة الفيزيائية نفسها** (نقرة مزدوجة، أو نقرة
   * «لم يستجب؟» بعد رؤية الزرّ عاد) تُرسل طلباً جديداً للرابط نفسه — وهو ما يُحيي
   * مهمّة في طابور التطبيق بعد تفريغه بالإلغاء.
   *
   * فالقفل: بعد الإلغاء يُرفض البدء مدة `CANCEL_LATCH_MS`، وهي **أطول من مهلة
   * النقر المزدوج في ويندوز** (٥٠٠ مللي افتراضاً) فلا تعبرها نقرة مزدوجة، وأقصر من
   * أن تُناقض نصّ الإلغاء المعروض («اضغط للبدء من جديد» يبقى صادقاً: ضغطة ثانية
   * واعية بعد انقضاء القفل تبدأ من جديد).
   */
  const CANCEL_LATCH_MS = 900;
  let CANCELLED_AT = 0;
  /* وعلم البدء: يُسند **متزامنةً قبل `await`** في `startFull` فلا يمرّ طلب ثانٍ من
   * نقرة مزدوجة قبل أن يُسند `BUSY` (التعليل الكامل في `startFull`). */
  let STARTING = false;
  /* نسخة **أخرى** من الإضافة تحقن في الصفحة نفسها: معرّف الزرّ ثابت
   * (`haramlite-yt-proc`) في 1.1.5 وفي نسختنا (قِيس بالقراءة في
   * `Extensions\kaijaffkolenjhfcbaepmjndheahhikg\1.1.5_0\content.js:29`)، وكلتاهما
   * تنسحب إن وجدت المعرّف ⇒ **أول من يحقن يفوز** والثانية تصمت. فإذا وجدنا الزرّ
   * ولا نملكه (`procBtn === null`) فالمالك نسخة أخرى — ونُبلغ المالك في صفحته بدل
   * الصمت (بلاغه اليوم قِيس على جهاز فيه 1.1.5 من المتجر مفعَّلة مع نسختنا). */
  let FOREIGN_BAR = false;
  let foreignTold = false;

  // Match a completion to THIS page by video identity — output FILE names
  // derive from video titles (not ids), so name-matching would misfire.
  function vidOf(u) {
    if (!u || typeof u !== 'string') return null;
    let m = u.match(/[?&]v=([^&#]+)/);
    if (m) return m[1];
    m = u.match(/youtu\.be\/([^?&#/]+)/);
    if (m) return m[1];
    m = u.match(/\/(shorts|embed|live)\/([^?&#/]+)/);
    if (m) return m[2];
    return null;
  }
  function sameVideo(a, b) {
    if (!a || !b) return false;
    if (a === b) return true;
    const va = vidOf(a);
    const vb = vidOf(b);
    return !!va && va === vb;
  }

  /** خطأ الجسر: النصّ كما هو ومعَه رمزه المستقرّ `code` إن حمله الردّ.
   *
   * **و`subcode`/`detail` يُحملان معه** (ط-١٢/البند ٤): كان هذا الموضع ينسخ
   * `code` وحده، فتمرّ الطبقة الفرعية وتضيع عند **أول حدّ** — `errText` تقرأ
   * `e.subcode` فلا تجده، فتعود إلى النصّ الخام العربي. فالعطل لم يكن في
   * `errText` وحدها: **حاملُ الرمز كان يُسقطه**، وهذا ما كشفه القياس الحيّ
   * (`check-extension-i18n-jsdom.cjs`) بعد أن مرّ كل فحص بنيوي. */
  function bridgeError(resp) {
    const e = new Error((resp && resp.error) || t('bridge.noResponse'));
    if (resp && typeof resp.code === 'string') e.code = resp.code;
    if (resp && typeof resp.subcode === 'string') e.subcode = resp.subcode;
    if (resp && typeof resp.detail === 'string') e.detail = resp.detail;
    return e;
  }

  function native(msg) {
    return new Promise((resolve, reject) => {
      // sendNativeMessage is not available to content scripts — proxy
      // through the background service worker.
      chrome.runtime.sendMessage({ type: 'native', message: msg }, (resp) => {
        if (chrome.runtime.lastError) reject(new Error(chrome.runtime.lastError.message));
        else if (!resp || !resp.ok) reject(bridgeError(resp));
        else resolve(resp.resp || {});
      });
    });
  }

  /* ── §٢-١ (ج-٣-تحوّل): قناة السجل المرئي ────────────────────────────────────
   * كل حدث مشاهدة (بداية · خدمة وحدة · نهاية بسبب runDone أو انحدار أو
   * fetch.stalled · توقف · كل انتقال في آلة الحالات) يصل **سجل أحداث التطبيق
   * المرئي** عبر نوع رسالة `log` للجسر (المضيف يكتبها ملفَ طلبٍ والتطبيق
   * يمرّرها إلى سجلّه المرئي) — **لا صمت تشخيصياً بعد اليوم** (بلاغ المالك
   * الحيّ 2026-11-06: توقفت المشاهدة بنصف المقطع والسجل لا يظهر شيئاً).
   * الإرسال fire-and-forget: فشل القناة (جسر ميت، صفحة تُغلق) لا يُسقط
   * السكربت ولا يقفز في وجه المشاهدة — التشخيص لا يتقدم على الوظيفة. */
  function hlLog(msg) {
    try {
      native({ type: 'log', level: 'info', message: msg }).catch(() => {});
    } catch { /* لا قناة أصلاً — لا سجل */ }
  }

  /** تشغيل عنصر وسائط بحصانة: الوعد قد لا يكون موجوداً في بيئات القياس،
   * ورفضُ سياسة التشغيل التلقائي لا يُسقط المستدعي — انتقالُ الآلة (استئناف
   * أو تبديل) لا يجعل رفض `play` عطلاً: المستخدم يضغط تشغيلاً ويكمل المسار
   * القائم (معالج `play` ⇒ kickAudio) شأنه شأن باقي مسارات البدء. */
  function playMedia(el) {
    try {
      const p = el.play();
      if (p && typeof p.catch === 'function') p.catch(() => {});
    } catch { /* gone */ }
  }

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

  /* ── filtered watching (no video jumping) ──────────────────────── */
  // The finished pipeline left page-audio on the desktop; the page fetches
  // it ONCE (bounded slices, size-verified — file DELIVERY, never live or
  // chunked streaming) into an <audio> element synced to the page <video>.
  // Rate pinned at 1x on both sides (+ player API guard). Muted gaps hold
  // the audio with edge-snapped resume; the drift backstop never forces a
  // sync while stopped. Restore is total.

  function hexToBytes(hex) {
    const n = hex.length / 2;
    const out = new Uint8Array(n);
    for (let i = 0; i < n; i++) out[i] = parseInt(hex.substr(i * 2, 2), 16);
    return out;
  }

  // Full-timeline seconds → cut-timeline seconds through kept ranges.
  function mapFullToCut(t, kept) {
    if (!kept || !kept.length) return t;
    let acc = 0;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t <= a) break;
      acc += Math.min(t, b) - a;
    }
    return acc;
  }

  // Full-timeline seconds → target audio.currentTime for any watch route:
  //   • ClipChunkDeck (`inc.mapTime`): delegates to chunk-local mapping.
  //   • First-run units (`inc.seekServe` without `mapTime`): full-timeline unit anchors.
  //   • Finished full/MSE audio (`inc == null` or `mode: 'mse'`): maps through `kept`.
  function resolveAudioPos(tFull, kept, inc) {
    if (inc && typeof inc.mapTime === 'function') return inc.mapTime(tFull);
    if (inc && inc.seekServe) return tFull;
    return mapFullToCut(tFull, kept);
  }

  // True while the position sits inside a muted gap (kept-ranges known).
  function isGap(t, kept) {
    if (!kept || !kept.length) return false;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t >= a && t < b) return false;
    }
    return true;
  }

  // Where the page video must jump: inside a kept range it stays put, inside a
  // removed stretch (music-only — the silence muting the music leaves behind)
  // it jumps to the next kept start, past the last range it stays. Jumping the
  // PICTURE is what makes the skip real: the filtered audio has the stretch
  // cut out of it, so mapping the audio alone just loops the seam.
  function skipVideoGaps(t, kept) {
    if (!kept || !kept.length) return t;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t >= a && t < b) return t;
      if (t < a) return a;
    }
    return t;
  }

// The boundary where the picture must jump next: the end of the kept range
// containing t, provided a removed stretch follows it. null when there is
// nothing to jump (inside a gap already, after the last range, or contiguous
// ranges). Pure, so scripts/check-extension-sync.cjs can extract and test it.
function nextGapStart(t, kept) {
  if (!kept || !kept.length) return null;
  for (let i = 0; i < kept.length; i++) {
    const a = Number(kept[i][0]);
    const b = Number(kept[i][1]);
    if (!(b > a)) continue;
    if (t < a) return a;                 // t sits in the stretch before this range
    if (t >= a && t < b) {
      const nxt = kept[i + 1];
      if (!nxt) return null;
      const na = Number(nxt[0]);
      return na > b ? b : null;          // a removed stretch follows this range
    }
  }
  return null;
}

// إحصاء فجوات الخريطة. أسقطه إصدار المراجعة فأُعيد: يقيس (أ) مجموع المحفوظ مقابل
// مدة الصوت المُسلَّم (فرضية الانزياح الثابت)، (ب) أصغر فجوة وأكبر فجوة وعدد ما
// دون نصف ثانية — والحدّ الفعلي من مسار Rust: min_silence 800ms − 2×keep 150ms.
// وأُضيف قياسان لضبط عتبات خطة «المشاهدة الأسلس» (نطاق 0.5–8s وحيث المقطع السابق
// طويل): hist مدرّج أطوال الفجوات، و before أدنى ووسيط طول المقطع المحفوظ السابق
// للفجوة — حساب خالص فوق kept، لا سلوك ولا مؤقّت ولا مستمع.
function gapStats(kept, jumpThreshold) {
  const out = {
    keptSum: 0, gaps: 0, smallGaps: 0, smallSeconds: 0, largestGap: 0, smallestGap: 0,
    // عدد الفجوات في خمس نطاقات بالثواني: 0.5–1 ثم 1–2 ثم 2–4 ثم 4–8 ثم 8 فأكثر.
    // وما دون نصف ثانية لا نطاق له هنا — يُقرأ من smallGaps/smallSeconds أعلاه.
    hist: [0, 0, 0, 0, 0],
    // طول المقطع المحفوظ السابق لكل فجوة: أدناه (min) ووسيطه (median) بالثواني.
    before: { min: 0, median: 0 },
  };
  if (!kept || !kept.length) return out;
  const befores = [];
  let prevEnd = 0;
  let prevLen = 0;                        // طول المقطع المحفوظ السابق، لا موضعه
  for (const pair of kept) {
    const a = Number(pair[0]);
    const b = Number(pair[1]);
    if (!(b > a)) continue;
    out.keptSum += b - a;
    if (a > prevEnd) {
      const g = a - prevEnd;
      out.gaps++;
      if (g > out.largestGap) out.largestGap = g;
      if (!out.smallestGap || g < out.smallestGap) out.smallestGap = g;
      if (g <= jumpThreshold) { out.smallGaps++; out.smallSeconds += g; }
      if (g >= 0.5) {
        if (g < 1) out.hist[0]++;
        else if (g < 2) out.hist[1]++;
        else if (g < 4) out.hist[2]++;
        else if (g < 8) out.hist[3]++;
        else out.hist[4]++;
      }
      // الفجوة الأولى — أي قبل أول مقطع محفوظ — لا مقطع سابق لها يُقاس، فتُهمَل
      // هنا وحدها: إدخال صفر مُصطنع كان سيسحب الأدنى والوسيط إلى الصفر.
      if (prevLen > 0) befores.push(prevLen);
    }
    prevEnd = b;
    prevLen = b - a;
  }
  if (befores.length) {
    befores.sort((x, y) => x - y);
    const mid = befores.length >> 1;
    out.before.min = befores[0];
    out.before.median = (befores.length % 2) ? befores[mid] : (befores[mid - 1] + befores[mid]) / 2;
  }
  return out;
}

// ── خطة «المشاهدة الأسلس» §٣-٤ (docs/EXT-SMOOTH-PLAN.md): دالة قرار نقية لكل فجوة ──
// الخطوة ٤: **موصولة الآن**. تُنادى من pacePlan — النداء الوحيد في هذا الملف — وpacePlan
// يناديه ماسح الفجوات `armGapJump` عند التسليح و`gapTick` عند الدخول داخل فجوة أصلاً،
// والقرار يُخزَّن في w.pace (`{ boundary, landing, rate }` للتسريع أو null للقطع) ويُنفَّذ
// في وضع التسريع أدناه. العتبات **لا تُقرأ** إلا من pacePlan.
// العتبات: `rate` = ٣× **قرار المالك رقم ٣** («*3 وقد تزيد لاحقا او تنقص حسب التجربه»)،
// والبقية **ابتدائية تُضبط بالتجربة** («نجرب الى ان نصل المناسب») — ولا يُقال عن رقم
// إنه «مقيس» قبل قياسه فعلاً على مقاطع حقيقية (§٣ سياسة الضبط).
const PACE_CFG = {
  cutBelow: 0.6,     // أقصر من ذلك: قفزة غير محسوسة، والتسريع لا يوفّر شيئاً يُذكر
  isolated: 20,      // ما قبلها وما بعدها بهذا الطول ⇒ قفزة واحدة نظيفة وتوفير أقصى
  maxSpeedGap: 6,    // تسريع 6s عند 3× = ثانيتان مشاهدة؛ الأطول منها ⇒ اقطع
  targetDwell: 1.0,  // زمن المشاهدة المستهدف لفجوة تُسرَّع (ثوان)
  rate: 3.0,         // سقف التسريع — قرار المالك (٣×) لا ابتدائي
  maxDwell: 1.5,     // شبكة أمان: إن تجاوز التسريع هذا الزمن ⇒ اقطع
};

// قرار فجوة واحدة من الخريطة وحدها: نقية، بلا حالة وبلا `video`/`audio`، وكل عتباتها
// من `cfg` وحدها (لا مرجع إلى ثوابت الجدول داخلها) ⇒ يستخرجها الحارس ويختبرها معزولة
// بلا متصفّح. تُنادى من pacePlan وحدها (الخطوة ٤)، والقرار يُخزَّن في w.pace.
// **عقد النداء كما في §٣**: يُمرَّر كائن الفجوة `{ gap, keptBefore, keptAfter }` ثم `cfg`.
// والتفكيك **داخل الجسم** لا في الوسائط، ليبقى أول قوس في نصّ الدالة قوسَ متنها
// فتستخرجها آلية الحارس القائمة (extractBlock) كما تُستخرج بقية الدوال النقية — بلا
// أي تغيير في الآلية (وسائط مفكَّكة تُخرج قوس الوسائط فيسقط بناء الحارس بـSyntaxError).
//   gap        : طول الفجوة بالثواني
//   keptBefore : طول المقطع المحفوظ الذي سبقها (منذ نهاية الفجوة السابقة)
//   keptAfter  : طول المقطع المحفوظ الذي يليها
function planGap(input, cfg) {
  const { gap, keptBefore, keptAfter } = input;
  // ١) فجوة قصيرة جداً: قفزة غير محسوسة، والتسريع لا يوفّر شيئاً يُذكر.
  if (gap < cfg.cutBelow) return { mode: 'cut', reason: 'tiny' };
  // ٢) فجوة معزولة: ما قبلها وما بعدها طويلان ⇒ قفزة واحدة نظيفة وتوفير أقصى.
  if (keptBefore >= cfg.isolated && keptAfter >= cfg.isolated) return { mode: 'cut', reason: 'isolated' };
  // ٣) فجوة طويلة: تسريعها يعني مشاهدة تسريع طويل ⇒ القطع أرحم.
  if (gap > cfg.maxSpeedGap) return { mode: 'cut', reason: 'long' };
  // ٤) وإلا: تسريع بمعدّل ثابت، مع سقف زمن مشاهدة.
  const rate = Math.min(cfg.rate, Math.max(1.2, gap / cfg.targetDwell));
  if (gap / rate > cfg.maxDwell) return { mode: 'cut', reason: 'dwell' };
  return { mode: 'speed', rate: +rate.toFixed(2) };
}

// طول المقطع المحفوظ الذي يحيط فجوة: الذي يسبقها (ينتهي عند بدايتها) والذي يليها
// (يبدأ عند نهايتها) — من الخريطة وحدها، نقية تماماً: بلا حالة وبلا `video`/`audio`
// وبلا أي مرجع خارجي ⇒ يستخرجها الحارس ويشغّلها في رمل معزول بلا متصفّح.
// والعقد **موضعيّ لا مفكَّك** (`(kept, gapStart, gapEnd)`) ليبقى أول قوس في نصّها قوسَ
// متنها فتستخرجها آلية extractBlock القائمة كما تُستخرج بقية الدوال النقية — وتفكيك
// الوسائط يجعل أول قوس قوسَ الوسائط فيسقط بناء الحارس كله بـSyntaxError (قيس ذلك).
//   kept     : الخريطة (أزواج [بداية, نهاية] بالثواني على الخط الزمني الكامل)
//   gapStart : بداية الفجوة (نهاية المقطع المحفوظ السابق لها)
//   gapEnd   : نهاية الفجوة (بداية المقطع المحفوظ التالي لها)
// تُرجع { before, after } بالثواني، وصفراً عن الجانب الذي لا مقطع له.
function keptStretchAround(kept, gapStart, gapEnd) {
  const out = { before: 0, after: 0 };
  if (!kept || !kept.length) return out;
  for (const pair of kept) {
    const a = Number(pair[0]);
    const b = Number(pair[1]);
    if (!(b > a)) continue;
    if (b <= gapStart) { out.before = b - a; continue; }
    if (a >= gapEnd) { out.after = b - a; break; }
  }
  return out;
}

  function pageVideo() {
    return document.querySelector('#movie_player video') || document.querySelector('video');
  }

  function pinPlayerRate() {
    try {
      const mp = document.getElementById('movie_player');
      if (mp && typeof mp.setPlaybackRate === 'function') mp.setPlaybackRate(1);
    } catch { /* gone */ }
  }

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
  function chunkIndexForTime(chunks, tFull) {
    if (!Array.isArray(chunks) || !chunks.length) return null;
    const t = typeof tFull === 'number' && isFinite(tFull) ? tFull : 0;
    for (let i = 0; i < chunks.length; i++) {
      const c = chunks[i];
      if (!c) continue;
      if (t >= c.fullStart - 0.05 && t < c.fullEnd) return c;
    }
    const last = chunks[chunks.length - 1];
    if (last && t >= last.fullStart - 0.05 && t <= last.fullEnd + 0.05) return last;
    return null;
  }

  /** نقي (مُصدَّر): رقم مقطع الأولوية (واحد-أساس) لموضع `tFull` بالثواني. */
  function chunkPrioritySegment(tFull) {
    return Math.floor(Math.max(0, tFull || 0) / STREAM_CHUNK_SECS) + 1;
  }

  /** نقي (مُصدَّر): تحديد المفاتيح الأقدم للإخلاء عند تجاوز سقف التخزين المؤقّت مع حماية النشط والتالي. */
  function evictChunkCacheKeys(lruOrder, keepKeys, maxEntries) {
    if (!Array.isArray(lruOrder) || !(maxEntries > 0)) return [];
    const keep = new Set(Array.isArray(keepKeys) ? keepKeys : []);
    const drop = [];
    let live = lruOrder.length;
    for (let i = 0; i < lruOrder.length && live > maxEntries; i++) {
      const k = lruOrder[i];
      if (keep.has(k)) continue;
      drop.push(k);
      live -= 1;
    }
    return drop;
  }

  /** نقي (مُصدَّر): تحويل موضع الفيديو `tFull` إلى الموضع الافتراضي داخل المقطع المخزَّن فقط، وإلا NaN لمنع الاستئناف الكاذب. */
  function clipChunkMapTime(entries, tFull) {
    if (!entries || typeof tFull !== 'number' || !isFinite(tFull)) return NaN;
    for (const c of entries) {
      if (!c) continue;
      if (tFull >= c.fullStart && tFull < c.fullEnd) {
        return c.fullStart + mapFullToCut(tFull, c.chunkKept);
      }
    }
    for (let i = entries.length - 1; i >= 0; i--) {
      const c = entries[i];
      if (!c) continue;
      if (tFull >= c.fullStart - 0.05 && tFull <= c.fullEnd + 0.05) {
        return c.fullStart + mapFullToCut(tFull, c.chunkKept);
      }
    }
    return NaN;
  }

  /** نقي (مُصدَّر): بناء خريطة المقاطع الجاهزة مع سدّ فجوات المقاطع غير المعالَجة حتى لا تُعدّ صمتاً. */
  function clipDeckActiveKept(chunks, totalDur, runDone) {
    if (!Array.isArray(chunks) || !chunks.length) return [];
    const sorted = chunks.slice().filter((c) => c && c.fullEnd > c.fullStart).sort((a, b) => a.k - b.k);
    const out = [];
    let cursor = 0;
    for (const c of sorted) {
      if (c.fullStart > cursor + 0.05) out.push([cursor, c.fullStart]);
      const ranges = Array.isArray(c.chunkKept) && c.chunkKept.length ? c.chunkKept : [[c.fullStart, c.fullEnd]];
      for (const r of ranges) {
        if (r && r[1] > r[0]) out.push([r[0], r[1]]);
      }
      if (c.fullEnd > cursor) cursor = c.fullEnd;
    }
    if (!runDone && typeof totalDur === 'number' && isFinite(totalDur) && totalDur > cursor + 0.05) {
      out.push([cursor, totalDur]);
    }
    return out;
  }

  const CLIP_CACHE_MAX = 4;
  const AUTO_PRIO_DEBOUNCE_MS = 400;

  /** خيار أ — مشغّل مقاطع مزدوج (`ClipChunkDeck` بلا `MediaSource` / `SourceBuffer`):
   *  ذاكرة محدودة بـ 4 مقاطع LRU، إخلاء ذري عبر `revokeObjectURL`، توحيد الطلبات
   *  بـ`inFlight`، تبديل سلس بين عنصري `<audio>`، وطلب أولوية تلقائي عند التقديم. */
  function createClipChunkDeck(vidEl, onProg, estimateSecs, keptOut) {
    const SILENT_WAV_DATA_URI = 'data:audio/wav;base64,UklGRigAAABXQVZFZm10IBIAAAABAAEARKwAAIhYAQACABAAAABkYXRhAgAAAAEA';
    const slotA = new Audio();
    const slotB = new Audio();
    slotA.preload = 'auto';
    slotB.preload = 'auto';
    let activeSlot = slotA;
    let standbySlot = slotB;
    let passthrough = false;
    let standbyUnlocked = false;
    let switching = false;
    let activeK = null;
    let prefetchedK = null;
    let deckPaused = true;
    let deckMuted = false;
    let deckRate = 1;
    let deckVol = 1;
    let firstMetaFired = false;
    let seekEpoch = 0;
    let prioTimer = 0;
    let lastAutoPrioSeg = 0;
    let activeSeekKey = null;
    let activeSeekPromise = null;
    let aborted = false;
    let knownRunDone = false;
    let latestChunks = [];
    let targetKept = Array.isArray(keptOut) ? keptOut : [];
    let seekCb = null;
    const cache = new Map();
    const lruOrder = [];
    const inFlight = new Map();
    const slotChunk = new WeakMap();
    const listeners = { loadedmetadata: new Set(), seeked: new Set(), ended: new Set(), error: new Set() };

    let resolveReady = null;
    let rejectReady = null;
    const ready = new Promise((res, rej) => { resolveReady = res; rejectReady = rej; });
    ready.catch(() => {});
    const markReady = () => { if (resolveReady) { resolveReady(); resolveReady = null; rejectReady = null; } };
    const failReady = (err) => { if (rejectReady) { rejectReady(err); resolveReady = null; rejectReady = null; } };

    const writeDeckTime = (deckEl, t) => { try { deckEl.currentTime = t; } catch { /* gone */ } };
    const writeDeckRate = (deckEl, r) => { try { deckEl.playbackRate = r; } catch { /* gone */ } };
    const writeDeckMuted = (deckEl, m) => { try { deckEl.muted = m; } catch { /* gone */ } };
    const writeDeckVol = (deckEl, v) => { try { deckEl.volume = v; } catch { /* gone */ } };

    const unlockStandby = () => {
      if (standbyUnlocked || passthrough) return;
      const target = standbySlot;
      standbyUnlocked = true;
      if (!slotChunk.has(target)) target.src = SILENT_WAV_DATA_URI;
      writeDeckMuted(target, true);
      const p = target.play();
      if (p && typeof p.then === 'function') {
        p.then(() => {
          if (target !== activeSlot) {
            try { target.pause(); } catch { /* gone */ }
            writeDeckTime(target, 0);
          }
          writeDeckMuted(target, deckMuted);
        }).catch(() => {
          standbyUnlocked = false;
          writeDeckMuted(target, deckMuted);
        });
      } else {
        if (target !== activeSlot) {
          try { target.pause(); } catch { /* gone */ }
          writeDeckTime(target, 0);
        }
        writeDeckMuted(target, deckMuted);
      }
    };

    const emitDeck = (ev) => {
      const set = listeners[ev];
      if (!set) return;
      for (const fn of [...set]) {
        if (fn && fn._hlOnce) set.delete(fn);
        try { fn({ type: ev }); } catch { /* ignore */ }
      }
    };

    const touchLru = (k) => {
      const idx = lruOrder.indexOf(k);
      if (idx >= 0) lruOrder.splice(idx, 1);
      lruOrder.push(k);
    };

    const evictFarChunks = () => {
      const keep = [];
      if (activeK !== null) { keep.push(activeK); keep.push(activeK + 1); }
      if (prefetchedK !== null) keep.push(prefetchedK);
      const drop = evictChunkCacheKeys(lruOrder, keep, CLIP_CACHE_MAX);
      for (const dk of drop) {
        const entry = cache.get(dk);
        cache.delete(dk);
        const i = lruOrder.indexOf(dk);
        if (i >= 0) lruOrder.splice(i, 1);
        if (entry && entry.blobUrl) {
          try { URL.revokeObjectURL(entry.blobUrl); } catch { /* gone */ }
        }
      }
    };

    const loadSlot = (slot, entry, localT) => {
      const prev = slotChunk.get(slot);
      if (prev && prev.k === entry.k && prev.blobUrl === entry.blobUrl) {
        if (typeof localT === 'number') {
          if (entry.loadedMeta || (isFinite(slot.duration) && slot.duration > 0)) writeDeckTime(slot, localT);
          else prev.pendingLocalT = localT;
        }
        return;
      }
      slotChunk.set(slot, {
        k: entry.k,
        blobUrl: entry.blobUrl,
        pendingLocalT: typeof localT === 'number' ? localT : null,
      });
      slot.src = entry.blobUrl;
      writeDeckRate(slot, deckRate);
      writeDeckVol(slot, deckVol);
      writeDeckMuted(slot, deckMuted);
    };

    const refreshManifest = async (allowForeign = false) => {
      const res = await clipChunksList();
      if (res.foreign && !allowForeign) {
        return res;
      }
      knownRunDone = knownRunDone || !!res.runDone;
      latestChunks = res.chunks;
      if (Array.isArray(targetKept)) {
        const nextRanges = clipDeckActiveKept(latestChunks, estimateSecs() || 0, knownRunDone);
        targetKept.length = 0;
        for (const r of nextRanges) targetKept.push(r);
      }
      return res;
    };

    const ensureChunk = (k, checkCancel) => {
      if (cache.has(k)) { touchLru(k); return Promise.resolve(cache.get(k)); }
      if (inFlight.has(k)) return inFlight.get(k);
      const p = (async () => {
        let bytes;
        try {
          bytes = await collectClipChunk(k, onProg, () => aborted);
        } catch (err) {
          if (err && err.foreign) { abort(); return null; }
          throw err;
        }
        if (aborted) return null;
        const blobUrl = URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }));
        const info = latestChunks.find((c) => c.k === k) || {
          k,
          fullStart: k * STREAM_CHUNK_SECS,
          fullEnd: (k + 1) * STREAM_CHUNK_SECS,
          cutDur: STREAM_CHUNK_SECS,
          chunkKept: [[k * STREAM_CHUNK_SECS, (k + 1) * STREAM_CHUNK_SECS]],
        };
        const entry = { k, chunk: info, blobUrl, duration: info.cutDur || 0, loadedMeta: false };
        cache.set(k, entry);
        touchLru(k);
        evictFarChunks();
        return entry;
      })().finally(() => { inFlight.delete(k); });
      inFlight.set(k, p);
      return p;
    };

    let switchGen = 0;
    const activateEntry = (entry, localT) => {
      const myGen = ++switchGen;
      let oldSlot = null;
      const switchedChunk = activeK !== entry.k;
      if (activeK !== null && switchedChunk) {
        oldSlot = activeSlot;
        const nextSlot = standbySlot;
        switching = true;
        activeSlot = nextSlot;
        standbySlot = oldSlot;
      }
      activeK = entry.k;
      touchLru(entry.k);
      loadSlot(activeSlot, entry, localT);
      const afterSwitch = () => {
        if (aborted || myGen !== switchGen || activeK !== entry.k) return;
        switching = false;
        if (switchedChunk) prefetchNext(entry.k, () => aborted);
      };
      if (!deckPaused) {
        const playPromise = activeSlot.play();
        if (playPromise && typeof playPromise.then === 'function') {
          playPromise.then(() => {
            if (myGen !== switchGen) return;
            if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
            afterSwitch();
          }).catch((err) => {
            if (myGen !== switchGen) return;
            if (oldSlot && !aborted && !deckPaused && activeK === entry.k) {
              const failedSlot = activeSlot;
              try { failedSlot.pause(); } catch { /* gone */ }
              activeSlot = oldSlot;
              standbySlot = failedSlot;
              loadSlot(activeSlot, entry, localT);
              const retry = activeSlot.play();
              if (retry && typeof retry.then === 'function') {
                retry.then(() => {
                  afterSwitch();
                }).catch((err2) => {
                  if (myGen !== switchGen) return;
                  switching = false;
                  hlLog(fill(t('log.watch.endFailed'), { e: String(err2 || err || 'play') }));
                  emitDeck('error');
                });
                return;
              }
            } else if (oldSlot && oldSlot !== activeSlot) {
              try { oldSlot.pause(); } catch { /* gone */ }
            }
            switching = false;
            if (!oldSlot) { hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'play') })); emitDeck('error'); }
          });
        } else {
          if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
          afterSwitch();
        }
      } else {
        if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
        if (myGen === switchGen) {
          switching = false;
          if (switchedChunk) prefetchNext(entry.k, () => aborted);
        }
      }
    };

    const prefetchNext = (k, checkCancel) => {
      if (switching || aborted) return;
      const nextChunk = latestChunks.find((c) => c.k === k + 1);
      if (!nextChunk) return;
      void ensureChunk(nextChunk.k, checkCancel).then((ne) => {
        if (!ne || aborted || switching || standbySlot === activeSlot || ne.k === activeK) return;
        prefetchedK = ne.k;
        loadSlot(standbySlot, ne, 0);
      }).catch(() => {});
    };

    const bindSlot = (slot) => {
      slot.addEventListener('loadedmetadata', () => {
        const meta = slotChunk.get(slot);
        const entry = meta ? cache.get(meta.k) : null;
        if (entry) {
          entry.loadedMeta = true;
          if (isFinite(slot.duration) && slot.duration > 0) entry.duration = slot.duration;
          if (meta && typeof meta.pendingLocalT === 'number') {
            const targetLocal = meta.pendingLocalT;
            meta.pendingLocalT = null;
            writeDeckTime(slot, targetLocal);
          }
          if (slot === activeSlot && !deckPaused && slot.paused) {
            slot.play().catch((err) => hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'play') })));
          }
        }
        if (slot === activeSlot && (!firstMetaFired || passthrough)) {
          firstMetaFired = true;
          emitDeck('loadedmetadata');
        }
      });
      slot.addEventListener('seeked', () => {
        if (slot === activeSlot) emitDeck('seeked');
      });
      slot.addEventListener('error', () => {
        if (slot === activeSlot) emitDeck('error');
      });
      slot.addEventListener('ended', () => {
        if (slot !== activeSlot) return;
        if (passthrough) { emitDeck('ended'); return; }
        const endedK = activeK;
        const nextK = typeof endedK === 'number' ? endedK + 1 : null;
        if (nextK !== null && cache.has(nextK)) {
          activateEntry(cache.get(nextK), 0);
          prefetchNext(nextK, () => aborted);
          if (seekCb && !aborted) seekCb();
          return;
        }
        const lastChunk = latestChunks.length ? latestChunks[latestChunks.length - 1] : null;
        if (knownRunDone && lastChunk && endedK >= lastChunk.k) {
          emitDeck('ended');
          return;
        }
        if (nextK !== null) {
          if (seekCb && !aborted) seekCb();
          // F-P1-36: refresh manifest before ensureChunk so the next chunk is
          // resolved with the latest chunk map (not a synthetic identity map).
          void refreshManifest().then((res) => {
            if (!res || res.foreign || aborted) return null;
            if (!latestChunks.some((c) => c.k === nextK)) return null;
            return ensureChunk(nextK, () => aborted);
          }).then((ne) => {
            if (ne && !aborted && activeK === endedK) {
              activateEntry(ne, 0);
              prefetchNext(nextK, () => aborted);
              if (seekCb && !aborted) seekCb();
            }
          }).catch((err) => {
            hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'chunk') }));
            emitDeck('error');
          });
        }
      });
    };
    bindSlot(slotA);
    bindSlot(slotB);

    const cachedChunksList = () => {
      const out = [];
      const lastK = latestChunks.length ? latestChunks[latestChunks.length - 1].k : null;
      for (const e of cache.values()) {
        const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
        const bridgeMargin = (cache.has(e.k + 1) || (knownRunDone && lastK !== null && e.k >= lastK)) ? 0.1 : 0;
        out.push({
          start: e.chunk.fullStart,
          end: e.chunk.fullStart + dur + bridgeMargin,
          fullStart: e.chunk.fullStart,
          fullEnd: e.chunk.fullEnd,
          chunkKept: e.chunk.chunkKept,
        });
      }
      out.sort((a, b) => a.start - b.start);
      return out;
    };

    const abort = () => {
      if (aborted) return;
      aborted = true;
      if (prioTimer) { clearTimeout(prioTimer); prioTimer = 0; }
      try { slotA.pause(); } catch { /* gone */ }
      try { slotB.pause(); } catch { /* gone */ }
      for (const entry of cache.values()) {
        if (entry && entry.blobUrl) { try { URL.revokeObjectURL(entry.blobUrl); } catch { /* gone */ } }
      }
      cache.clear();
      lruOrder.length = 0;
      inFlight.clear();
      markReady();
    };

    let activeSeekTargetT = null;
    const seekServe = (tVal) => {
      if (aborted || passthrough) return Promise.resolve();
      const targetT = typeof tVal === 'number' && isFinite(tVal) ? tVal : (vidEl.currentTime || 0);
      const existing = chunkIndexForTime(latestChunks, targetT);
      const seg = chunkPrioritySegment(targetT);
      const seekKey = existing ? `k:${existing.k}` : `s:${seg}`;
      if (activeSeekPromise && activeSeekKey === seekKey && activeSeekTargetT === targetT) return activeSeekPromise;
      activeSeekTargetT = targetT;
      const myEpoch = ++seekEpoch;
      if (prioTimer) { clearTimeout(prioTimer); prioTimer = 0; }
      activeSeekKey = seekKey;
      const p = (async () => {
        try {
          const res = await refreshManifest();
          if (res.foreign) { abort(); return; }
          if (aborted || myEpoch !== seekEpoch) return;
          const effT = (activeSeekKey === seekKey && activeSeekTargetT !== null) ? activeSeekTargetT : targetT;
          const targetChunk = chunkIndexForTime(res.chunks, effT);
          if (targetChunk) {
            const entry = await ensureChunk(targetChunk.k, () => aborted || myEpoch !== seekEpoch);
            if (!entry || aborted || myEpoch !== seekEpoch) return;
            const maxLocal = Math.max((entry.duration || entry.chunk.cutDur || 0) - 0.05, 0);
            const localT = Math.min(Math.max(mapFullToCut(effT, entry.chunk.chunkKept), 0), maxLocal);
            activateEntry(entry, localT);
            hlLog(fill(t('log.watch.unit'), { k: targetChunk.k + 1, s: targetChunk.fullEnd.toFixed(1) }));
            markReady();
            prefetchNext(targetChunk.k, () => aborted || myEpoch !== seekEpoch);
            if (seekCb && !aborted) seekCb();
            return;
          }
          if (!res.runDone) {
            prioTimer = setTimeout(() => {
              prioTimer = 0;
              if (aborted || myEpoch !== seekEpoch || knownRunDone) return;
              if (seg !== lastAutoPrioSeg) {
                lastAutoPrioSeg = seg;
                native({ type: 'prioritize_page_audio', segment: seg }).catch(() => {});
              }
            }, AUTO_PRIO_DEBOUNCE_MS);
          }
        } catch { emitDeck('error'); /* الفجوة تبقى */ }
        finally {
          if (activeSeekKey === seekKey) { activeSeekKey = null; activeSeekPromise = null; activeSeekTargetT = null; }
        }
      })();
      activeSeekPromise = p;
      return p;
    };

    const audioDeck = {
      get preload() { return activeSlot.preload; },
      set preload(v) { slotA.preload = v; slotB.preload = v; },
      get src() { return passthrough ? activeSlot.src : 'hl-clip-deck:'; },
      set src(v) {
        if (!v || v === 'hl-clip-deck:') return;
        passthrough = true;
        activeK = null;
        try { slotB.pause(); } catch { /* gone */ }
        activeSlot = slotA;
        slotA.src = v;
      },
      get currentTime() {
        if (passthrough) return activeSlot.currentTime || 0;
        const entry = activeK !== null ? cache.get(activeK) : null;
        if (!entry) return 0;
        return entry.chunk.fullStart + (activeSlot.currentTime || 0);
      },
      set currentTime(val) {
        if (passthrough) { writeDeckTime(activeSlot, val); return; }
        const target = typeof val === 'number' && isFinite(val) ? val : 0;
        let best = null;
        for (const e of cache.values()) {
          const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
          if (target >= e.chunk.fullStart && target < e.chunk.fullStart + dur) {
            best = e; break;
          }
        }
        if (!best) {
          for (const e of cache.values()) {
            const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
            if (target >= e.chunk.fullStart - 0.05 && target <= e.chunk.fullStart + dur + 0.05) {
              best = e; break;
            }
          }
        }
        if (!best && activeK !== null) best = cache.get(activeK) || null;
        if (!best) return;
        const maxLocal = Math.max((best.duration || best.chunk.cutDur || 0) - 0.05, 0);
        const localT = Math.min(Math.max(target - best.chunk.fullStart, 0), maxLocal);
        activateEntry(best, localT);
      },
      get duration() {
        if (passthrough) return activeSlot.duration;
        const maxEnd = latestChunks.length ? latestChunks[latestChunks.length - 1].fullEnd : 0;
        return Math.max(estimateSecs() || 0, maxEnd, 0.1);
      },
      get buffered() {
        if (passthrough) return activeSlot.buffered;
        const ranges = cachedChunksList();
        return {
          get length() { return ranges.length; },
          start: (i) => (ranges[i] ? ranges[i].start : 0),
          end: (i) => (ranges[i] ? ranges[i].end : 0),
        };
      },
      get paused() { return passthrough ? activeSlot.paused : (deckPaused || (!switching && activeSlot.paused)); },
      get muted() { return passthrough ? activeSlot.muted : deckMuted; },
      set muted(m) { deckMuted = !!m; writeDeckMuted(slotA, deckMuted); writeDeckMuted(slotB, deckMuted); },
      get volume() { return passthrough ? activeSlot.volume : deckVol; },
      set volume(v) { deckVol = Number(v); writeDeckVol(slotA, deckVol); writeDeckVol(slotB, deckVol); },
      get playbackRate() { return passthrough ? activeSlot.playbackRate : deckRate; },
      set playbackRate(r) { deckRate = Number(r) || 1; writeDeckRate(slotA, deckRate); writeDeckRate(slotB, deckRate); },
      play() {
        deckPaused = false;
        unlockStandby();
        return activeSlot.play().catch((e) => { if (!passthrough) throw e; });
      },
      pause() {
        deckPaused = true;
        try { slotA.pause(); } catch { /* gone */ }
        try { slotB.pause(); } catch { /* gone */ }
      },
      addEventListener(ev, fn, opts) {
        const set = listeners[ev];
        if (!set || typeof fn !== 'function') return;
        if (opts && opts.once) fn._hlOnce = true;
        set.add(fn);
        if (ev === 'loadedmetadata' && firstMetaFired) {
          queueMicrotask(() => {
            if (!set.has(fn)) return;
            if (fn._hlOnce) set.delete(fn);
            try { fn({ type: ev }); } catch { /* ignore */ }
          });
        }
      },
      removeEventListener(ev, fn) {
        const set = listeners[ev];
        if (set) set.delete(fn);
      },
    };

    const pump = (async () => {
      try {
        let quiet = 0;
        let lastRunPct = 0;
        while (!aborted) {
          const res = await refreshManifest();
          if (res.foreign) { abort(); return; }
          if (aborted) return;
          const curT = vidEl.currentTime || 0;
          const targetChunk = chunkIndexForTime(res.chunks, curT)
            || (!res.chunks.length ? null : (curT < 0.1 ? res.chunks[0] : null));
          if (targetChunk) {
            const needActivate = activeK === null
              || (targetChunk.k === activeK && !cache.has(targetChunk.k));
            const needCache = !cache.has(targetChunk.k);
            if (needCache || needActivate) {
              const entry = await ensureChunk(targetChunk.k, () => aborted);
              if (!entry || aborted) return;
              if (needActivate) {
                const maxLocal = Math.max((entry.duration || entry.chunk.cutDur || 0) - 0.05, 0);
                const localT = Math.min(Math.max(mapFullToCut(curT, entry.chunk.chunkKept), 0), maxLocal);
                activateEntry(entry, localT);
                hlLog(fill(t('log.watch.unit'), { k: targetChunk.k + 1, s: targetChunk.fullEnd.toFixed(1) }));
                markReady();
              }
              if (seekCb && !aborted) seekCb();
            }
            const nextChunk = res.chunks.find((c) => c.k === targetChunk.k + 1);
            if (nextChunk && !cache.has(nextChunk.k) && !inFlight.has(nextChunk.k)) {
              const ne = await ensureChunk(nextChunk.k, () => aborted);
              if (ne && !aborted && ne.k !== activeK) {
                if (activeK !== null && ne.k === activeK + 1 && activeSlot.ended) {
                  activateEntry(ne, 0);
                } else if (standbySlot !== activeSlot) {
                  prefetchedK = ne.k;
                  loadSlot(standbySlot, ne, 0);
                }
                if (seekCb && !aborted) seekCb();
              }
            }
            quiet = 0;
            if (res.runDone) {
              markReady();
              hlLog(fill(t('log.watch.end'), { k: res.chunks.length }));
              return;
            }
            await sleepMs(FETCH_LIMITS.ms);
            continue;
          }
          if (res.runDone) {
            markReady();
            hlLog(fill(t('log.watch.end'), { k: res.chunks.length }));
            return;
          }
          if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
          try {
            const s = await native({ type: 'status' });
            const run = (s && s.state && s.state.running) || null;
            if (runProgressAdvances(run && run.pct, lastRunPct, !!run && sameVideo(run.url, location.href))) {
              quiet = 0;
              lastRunPct = run.pct;
            }
          } catch { /* استمرار */ }
          await sleepMs(FETCH_LIMITS.ms);
        }
      } catch (err) {
        failReady(err);
        throw err;
      }
    })();

    const recoverPlayback = () => {
      if (aborted || passthrough || deckPaused || switching) return;
      if (!activeSlot.paused || activeK === null) return;
      const p = activeSlot.play();
      if (p && typeof p.catch === 'function') {
        p.catch((err) => {
          hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'recover') }));
        });
      }
    };

    return {
      url: 'hl-clip-deck:',
      audioDeck,
      pump,
      seekServe,
      abort,
      ready,
      recoverPlayback,
      markDone: () => { knownRunDone = true; },
      isDone: () => knownRunDone,
      diskReadyAt: (tFull) => knownRunDone || !!chunkIndexForTime(latestChunks, tFull + 0.1),
      mapTime: (tFull) => clipChunkMapTime(cachedChunksList(), tFull),
      setKeptTarget: (arr) => {
        if (Array.isArray(arr)) {
          targetKept = arr;
          const nextRanges = clipDeckActiveKept(latestChunks, estimateSecs() || 0, knownRunDone);
          targetKept.length = 0;
          for (const r of nextRanges) targetKept.push(r);
        }
      },
      setOnSeekReady: (cb) => { seekCb = cb; },
    };
  }

  /** مضخّة مقاطع `clip` (~3 دقائق لكل مقطع) عبر `ClipChunkDeck` بلا `MediaSource`. */
  async function pumpClipChunks(vidEl, onProg, _frontSecs, estimateSecs, keptOut) {
    return createClipChunkDeck(vidEl, onProg, estimateSecs, keptOut);
  }

  /** **بوابة الوحدات**: تبدأ المشاهدة بوضع الوحدات iff وحداتٌ جاهزة
   * **والمهمّة لم تكتمل** — أما بعد الاكتمال فالملف الكامل أوفى (مسار
   * اليوم: ملف واحد بلا درزات) والوحدات لا تُفضَّل عليه. وفشلُ الاستطلاع
   * (لا جسر/لا وحدات) يعود بالطرق القائمة كما هي. */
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
