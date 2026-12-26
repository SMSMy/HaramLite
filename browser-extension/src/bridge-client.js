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

