/* ── الترجمة (ar/en) وعزل اللغة ───────────────────────────────────────────
 * كانت في src/main.ts (السطور 27–467 + wireLang) ونُقلت كما هي حرفياً:
 * الجدولان ومفاتيحهما ونصوصهما، وt()، وapplyLang()، وصيغة localStorage
 * ('hl.lang') وهوية معرّف زر التبديل (#lang-toggle) — كلها بلا تغيير.
 * الوحيد المضاف: مُوصِّلات (currentLang/setLang) كي تبقى حالة اللغة هنا.
 */

const i18n = {
  ar: {
    autoscroll: 'تلقائي التمرير',
    mode_song: 'أغنية',
    mode_song_desc: 'إذا كنت تعزل الموسيقى عن أغنية، اختر هذا الخيار؛ سيضاف قطع الصمت ويزيل كتمة الصوت.',
    mode_clip: 'مقطع عادي',
    mode_clip_desc: 'للمقاطع التي تحتوي على متحدثين: لن يقطع الصمت، وسيزيل الموسيقى فقط.',
    btn_sep_song: 'عزل <span class="kashida-text">الموسيقى</span> وإضافة المؤثرات',
    btn_sep_clip: 'إزالة الموسيقى فقط',
    err_not_found: '✗ المسار غير موجود — تأكد من الصحة',
    err_is_dir: '✗ هذا مجلد وليس ملفاً — اختر ملفاً داخل المجلد',
    err_no_audio: '⚠ لا يوجد مسار صوتي في هذا الملف',
    set_notify: 'إشعارات الانتهاء + صوت خفيف',
    // مجموعة الإعدادات: عناوين الأقسام الخمسة (الترتيب مقصود: الأداء ← المراقبة ← التكامل ← النظام ← الأدوات)
    settings_title: 'الإعدادات',
    // تصميم 0.3.0 («Clay & Coal»): ترويسة الشاشة وعناوين البطاقات الفرعية —
    // نصوص جاءت في code.html بلا مفاتيح فأُعطيت مفاتيح لا تُترك عربية ثابتة.
    settings_subtitle: 'تخصيص محرك الفصل، وتسريع الرسوميات، والمراقبة التلقائية، وبوت تيليجرام.',
    settings_categories: 'فئات الإعدادات',
    card_perf_desc: 'نموذج الفصل وذاكرة الرسوميات (GPU).',
    set_cuda_desc: 'تشغيل نموذج الفصل على بطاقة الرسوميات المخصصة بدل المعالج الرئيسي.',
    provider_line_label: 'المزوّد الفعّال حالياً:',
    set_notify_desc: 'إشعار في مركز إشعارات ويندوز مع نغمة خفيفة عند انتهاء كل ملف.',
    card_watch_desc: 'مراقبة مجلد مخصص ومعالجة ما يُودَع فيه تلقائياً.',
    watch_enable_desc: 'مراقبة مجلد محدد ومعالجة أي ملف جديد يُسحب إليه في الخلفية.',
    card_bridge_desc: 'ربط البرنامج بإضافة المتصفح لإرسال المقاطع مباشرة.',
    btn_bridge_desc: 'إرسال روابط الفيديو بضغطة ومشاهدتها بعد المعالجة داخل الصفحة.',
    card_tg_desc: 'استقبال الفيديوهات وعزل الموسيقى تلقائياً عبر مراسلة البوت.',
    tg_pair_title: 'لوحة إعدادات واقتران البوت',
    tg_pair_desc: 'إدخال توكن BotFather، واستخراج رمز الاقتران، وتحديد المعرّف الموثوق.',
    card_system_desc: 'بدء التشغيل مع ويندوز وفحص التحديثات.',
    card_tools_desc: 'صيانة أدوات تنزيل الوسائط والتشفير.',
    set_ytdlp_auto_desc: 'فحص وتحديث yt-dlp دورياً لضمان استمرار عمل الروابط.',
    card_about_desc: 'بيانات الإصدار، والترخيص، والمكتبات المفتوحة المصدر.',
    set_group_perf: 'الأداء والمعالجة',
    // تبويبات الشاشة المستقلة (نافذة الإعدادات) — والمفاتيح القائمة تُعاد
    // استعمالها حيث تطابق المعنى، وهذا المفتاح وحده جديد (لا مقابل له).
    // وقيمته صارت «الفصل والصيغة» بعد نقل سطر المزوّد الفعّال إلى تبويب
    // «الأداء والمعالجة» (فلم يبقَ في التبويب مزوّد، وبقي الفصل والصيغة).
    set_tab_update: 'التحديث والصيانة',
    settings_back: 'رجوع',
    set_group_watch: 'المراقبة التلقائية',
    set_group_integration: 'التكامل',
    set_group_system: 'النظام',
    set_group_tools: 'الأدوات والمساعدة',
    set_cuda: 'استخدام تسريع CUDA (NVIDIA)',
    watch_mode_song: 'أغنية',
    watch_mode_clip: 'مقطع عادي',
    watch_cancel: '<span class="material-symbols-outlined text-sm" data-icon="close">close</span> إلغاء الملف الجاري',
    btn_about: 'حول البرنامج',
    btn_report: 'الإبلاغ عن مشكلة',
    about_title: 'حول HaramLite',
    about_ok: 'حسناً',
    about_dev: 'التطوير:',
    about_dev_rest: 'أداة مفتوحة المصدر تعمل محلياً 100% حفاظاً على الخصوصية.',
    about_credits: 'أهل الفضل',
    notify_done: 'اكتملت المعالجة',
    notify_fail: 'فشلت المعالجة',
    notify_batch_done: 'اكتملت الدفعة',
    btn_repair: 'فحص وإصلاح المكونات',
    repair_title: 'مكوّنات ناقصة',
    repair_desc: 'بعض مكوّنات التشغيل مفقودة (حذف يدوي أو نسخة محمولة). سيتم تنزيلها تلقائياً من GitHub والتحقق من بصمتها قبل التثبيت.',
    repair_all: 'إصلاح الكل',
    repair_later: 'لاحقاً',
    repair_one: 'إصلاح',
    repair_done: 'تم الإصلاح بنجاح',
    repair_all_ok: 'كل المكونات موجودة ✓',
    // Audit 2026-09-15 (٤.ب.٣): the manual updater button and its strings are
    // gone — no latest.json is published (createUpdaterArtifacts:false), so the
    // button could only ever fail. silentUpdateCheck still uses this one.
    upd_avail: 'يتوفر تحديث جديد:',
    // هـ) نظام التحديث (الخيار ١) — صفّ الإعدادات. الفحص من `releases/latest`
    // عبر أمر Rust واحد، وكل مسار فشل ينتهي بنصّ ظاهر في #update-status
    // (وسلسلة الخطأ العربية تأتي من الرست) فلا زرّ يفشل بصمت.
    upd_check: 'التحقق من التحديثات',
    upd_checking: 'جارٍ التحقق من التحديثات…',
    upd_uptodate: 'أنت على الأحدث (v{v})',
    upd_found: 'يتوفّر v{v}',
    upd_download: '<span class="material-symbols-outlined text-sm" data-icon="download">download</span> فتح صفحة التنزيل',
    upd_install_now: 'تحديث وتثبيت الآن',
    upd_banner_text: 'يتوفر تحديث جديد لـ HaramLite (v{v})',
    upd_banner_dismiss: 'لاحقاً',
    upd_downloading: 'جارٍ تنزيل التحديث… {pct}%',
    upd_installing: 'جارٍ تثبيت التحديث وإعادة التشغيل…',
    upd_busy_jobs: 'لا يمكن التحديث أثناء وجود مهام معالجة نشطة — انتظر اكتمالها أو ألغِها أولاً',
    upd_install_fallback: 'تعذّر التحديث المباشر — جارٍ فتح صفحة التنزيل…',
    upd_failed: 'تعذّر التحقق من التحديثات',
    upd_open_failed: 'تعذّر فتح صفحة التنزيل في المتصفح',
    watch_enable: 'تفعيل مجلد المراقبة',
    watch_pick: 'اختيار المجلد',
    watch_mode_label: 'وضع المعالجة:',
    // سطح `watch_out_kind` (جولة settings2 الرابعة): الحقل كان يُقرأ في
    // `watch_service.rs:519` بلا أي سطح، فأُضيف سطحه وتسمياته.
    watch_out_kind_label: 'نوع الإخراج:',
    watch_out_kind_auto: 'تلقائي',
    watch_out_kind_video: 'فيديو',
    watch_out_kind_audio: 'صوت فقط (MP3)',
    watch_out_kind_hint: '«تلقائي» و«فيديو» ينتجان فيديو، ويسقط المحرّك ذكيّاً إلى MP3 إن كان الملف صوتياً. «صوت فقط» ينتج MP3 دائماً.',
    watch_size_label: 'حجم أقصى للمراقبة (MB):',
    watch_rescan_label: 'فاصل المسح الدوري (ثانية):',
    max_jobs_label: 'أقصى فصول متزامنة:',
    max_jobs_hint: '1 هو الافتراضيّ: فصلان معاً بلغا ذروة 7947 من 8192 م.ب (هامش 245 م.ب فقط) على بطاقة 8 جيجا · 2 أسرع لملفّين لكنه يُنفق هذا الهامش.',
    watch_status_on: 'نشطة',
    watch_status_off: 'غير مفعّلة',
    watch_no_folder: 'اختر مجلداً أولاً',
    watch_toast_done: 'اكتملت معالجة ملف مراقَب',
    watch_toast_fail: 'فشلت معالجة ملف مراقَب',
    btn_bridge: 'تفعيل التكامل مع المتصفح',
    bridge_page_link: 'صفحة إضافة المتصفح — التثبيت والشرح',
    autostart_label: 'التشغيل مع بدء تشغيل ويندوز',
    autostart_hint: 'يقلع في الخلفية بلا نافذة، ليبقى بوت تيليجرام وتكامل المتصفح جاهزين — وتفتح النافذة متى شئت من أيقونة الشريط.',
    // نافذة السؤال حُذفت (طلب المالك 2026-11-24/١١ — التفعيل تلقائي نظيف:
    // التثبيت يكتب مفتاح Run وبقية الإقلاعات تُفعَّل صامتةً).
    tg_title: 'بوت تيليجرام',
    tg_enable: 'تفعيل بوت تيليجرام',
    tg_token: 'توكن البوت (من BotFather)',
    tg_owner: 'معرّف المستخدم المسموح (اختياري)',
    tg_audio_only: 'إرسال الصوت فقط (MP3) دائماً',
    // (م٤ — جولة الدمج 2026-09-21) حُرِّر بعد هبوط نصف Rust: صار المفتاح يبدّل
    // سلوكاً فعلاً (بوابة الوضع ثم قائمة السماح في telegram.rs قبل أي معالجة)،
    // فالتلميح يذكر ما يفعله الكود — لا ما كان يَعِد به قبل الدمج:
    //   • «بالمنشن فقط»: `mentions_bot` (منشن · `text_mention` · ردّ على البوت)
    //     أو أمرٌ موجَّه إليه ⇒ وغيره يُسكَت. والرسالة التي لا تخاطبه **لا تصله**
    //     أصلاً في مجموعة privacy mode فيها مفعّل (شرط تلغرام لا شرطنا).
    //   • «كل الرسائل»: تُقرأ الرسالة، وغير المسموح يُرسَل رابطُه إلى **خاصّ
    //     المالك** كبطاقة `apv:<yes|no|always>` ولا معالجة قبل ضغطته، و«اسمح
    //     دائماً» تُضيف الزوج إلى قائمة السماح وتحفظه.
    //   • والحدّ التقني يُذكر **كحدّ لا كوعد**: البوت لا يبدأ محادثة خاصة مع عضو
    //     لم يبدأها بنفسه.
    // ومربوط بالكود في `tgGroupMode.test.ts` **في الاتجاهين**: إن ذُكرت الموافقة
    // فليكن `apv:always` في telegram.rs، وإن ذُكر الحجب فليكن منطق الإسكات.
    settings_group_mode: 'وضوح رسائل المجموعة:',
    settings_group_mode_mentions: 'بالمنشن فقط',
    settings_group_mode_all: 'كل الرسائل',
    settings_details_more: 'عرض التفاصيل…',
    settings_group_mode_short: 'يتحكّم بما يراه البوت داخل المجموعات (الافتراضي: عند الإشارة إليه فقط).',
    settings_group_mode_hint: '• «بالمنشن فقط»: لا يعالج البوت إلا ما وُجِّه إليه — اذكره مع الرابط (والرسالة التي لا تذكره لا تصله أصلاً مع تفعيل privacy mode).\n• «كل الرسائل»: يرى كل الرسائل بعد إطفاء privacy mode من @BotFather، ويُرسل رابط غير المسموح إلى خاصّ المالك كبطاقة موافقة (✅ اسمح · ❌ ارفض · ♾️ اسمح دائماً) ولا معالجة قبل ضغطته؛ و«اسمح دائماً» تُضيفه إلى قائمة السماح.\n• حدّ: البوت لا يبدأ محادثة خاصة مع عضو لم يبدأها.',
    // م٥: هوية البوت والأوامر والإحصاءات. والنصوص **لا تَعِد بما لم يُنفَّذ**:
    // المربّع يعرض واقع `identity.applied`، وتغيير `@…` يُذكر كحدّ.
    tg_identity: 'استخدم اسم HaramLite وصورته للبوت',
    tg_identity_short: 'يضبط اسم البوت إلى HaramLite ويرفع أيقونة التطبيق تلقائياً.',
    // صدق العكس (قِيس حيّاً على الـAPI · 2026-09-21): **الاسم يُعاد، والصورة
    // تُزال ولا تُعاد** — لا سبيل في الـAPI لقراءة صورة البوت الحالية، فمن
    // كانت لبوتها صورة مخصّصة يعيدها من @BotFather. وكان النصّ يقول «قابل
    // للعكس» بإطلاقٍ فيَعِد بعكسٍ للصورة لا وجود له.
    tg_identity_hint: 'الاسم يُعاد إلى ما كان عند الإلغاء. أما الصورة فتُزال عند الإلغاء ولا تُعاد — إذ لا سبيل لقراءة صورة البوت الحالية، فإن كانت لبوتك صورة تريدها فأعِدها من @BotFather. ومعرّف البوت نفسه (@…) لا يُغيَّر من هنا بل من @BotFather وحده.',
    // حالات دقيقة (النواة تفصل الحيّ عن الهدف): اسمٌ على الخادم مخالفٌ لهدفنا
    // ليس «مطبَّقاً»، وصورةٌ معلّقة بلا اسم ليست نجاحاً ولا فشلاً مطلقاً.
    tg_identity_mismatch: '⚠ الاسم على تلغرام الآن «{live}» — والتطبيق يريد «{target}». غيّره من هنا أو اضبطه في @BotFather.',
    tg_identity_partial: '⚠ تطبيقٌ نصفيّ: الصورة رُفعت والاسم لم يُضبط. أعد المحاولة أو اضبط الاسم من @BotFather.',
    tg_identity_working: 'جارٍ التطبيق…',
    tg_identity_on: 'مطبَّق: الاسم الآن «{name}»',
    tg_identity_off: 'غير مطبَّق: الاسم الأصلي للبوت',
    tg_identity_pending: 'سيُطبَّق تلقائياً عند ربط البوت',
    tg_identity_failed: 'تعذّر التطبيق: {err}',
    tg_identity_unknown: 'تعذّرت قراءة حالة الهوية — لا نعرف هل هي مطبَّقة.',
    tg_set_commands: 'اضبط أوامر البوت',
    tg_commands_ok: 'ضُبط {n} أمراً في نطاق محادثتك',
    tg_commands_failed: 'تعذّر ضبط الأوامر: {err}',
    tg_stats: '📊 إحصاءات',
    tg_tools_hint: '«اضبط أوامر البوت» يُسجّل قائمة أوامر / السريعة في محادثتك الخاصة فقط. و«إحصاءات» تعرض مجموع الملفات المُسلَّمة عبر البوت بعد إتمام أول معالجة.',
    tg_stats_working: 'جارٍ القراءة…',
    tg_stats_unknown: 'لا سجلّ إحصاءات بعد — تُحتسب الملفات المُسلَّمة عبر بوت تيليجرام بعد إتمام أول معالجة.',
    tg_stats_failed: 'تعذّرت قراءة الإحصاءات.',
    tg_stats_body: '👤 الاسم: {name}\n🆔 المعرّف: {id}\n📎 الملفات: {files}\n💾 الحجم: {size}',
    tg_stats_no_name: '(بلا اسم محفوظ)',
    tg_paircode: 'رمز الاقتران',
    tg_pair_hint: 'أرسل هذا الرمز إلى بوتك في تيليجرام لربط حسابك (صالح 10 دقائق).',
    tg_advanced: 'إعدادات متقدمة: خادم Bot API محلي (حتى 2GB وبالجودة الأصلية)',
    tg_local_save: 'حفظ',
    tg_local_note: 'يُشغَّل الخادم من حسابك في my.telegram.org؛ اتركه فارغاً لاستخدام السحابة (حد 50MB إرسال / 20MB استلام).',
    tg_local_confirm_loopback: 'خادم Bot API محلي ({url}) — التوكن يُرسل إلى خادم يعمل على جهازك. أتحفظ؟',
    tg_local_confirm_external: 'تحذير: خادم Bot API خارج جهازك ({url}) — التوكن سيُرسل إليه خارج جهازك. أتأكّد الحفظ؟',
    tg_off: 'البوت متوقف',
    tg_on: 'البوت يعمل',
    tg_paired: 'مقترن',
    tg_pairing: 'بانتظار الاقتران',
    tg_code_copied: 'نُسخ الرمز',
    tg_need_token: 'أدخل توكن البوت أولاً',
    tg_managed_pair_btn: 'إنشاء وربط تلقائي بنقرة (QR)',
    tg_managed_rotate_btn: 'تدوير توكن البوت',
    tg_managed_note: 'يستخدم الربط التلقائي وسيط tg.haramlite.com لإصدار البوت وتدوير توكنه؛ بينما يظل إدخال توكن @BotFather يدوياً أدناه محلياً بالكامل دون أي وسيط.',
    tg_managed_open_link: 'فتح في تيليجرام',
    tg_managed_cancel: 'إلغاء',
    tg_managed_starting: 'جارٍ تجهيز رمز QR للربط التلقائي…',
    tg_managed_scan_hint: 'امسح رمز QR بكاميرا الهاتف أو اضغط «فتح في تيليجرام» ثم ابدأ المحادثة.',
    tg_managed_waiting_bot: 'تم فتح الرابط — اضغط زر إنشاء البوت داخل تيليجرام، ثم انتظر لحظات (حتى 5–10 ثوانٍ) حتى يكتمل الربط تلقائياً…',
    tg_managed_done: '✓ تم إنشاء البوت وربطه تلقائياً وحفظه مشفّراً.',
    tg_managed_expired: 'انتهت صلاحية جلسة الربط — اضغط زر الربط التلقائي للمحاولة مجدداً.',
    tg_managed_failed: 'تعذّر الربط التلقائي: {err}',
    tg_managed_rotating: 'جارٍ تدوير التوكن…',
    tg_managed_rotated: '✓ تم تدوير توكن البوت وتحديثه بأمان.',
    tg_managed_rotate_failed: 'تعذّر تدوير التوكن: {err}',
    tg_secret_saved_placeholder: 'محفوظ ومشفّر — اكتب قيمة جديدة للاستبدال',
    pl_title: 'المعالجة المباشرة',
    pl_pick: 'اختيار ملف',
    pl_prepare: 'بناء الخريطة',
    pl_preparing: 'جارٍ بناء الخريطة…',
    pl_seek: 'الموضع',
    pl_ready: 'جاهزة',
    pl_pending: 'بالانتظار',
    pl_consumed: 'مسموعة',
    pl_frozen: 'مجمّد: بانتظار المقاطع',
    pl_nomap: 'ابنِ الخريطة أولاً',
    pl_chunks: 'مقاطع',
    pl_muted: 'مكتومة',
    pl_detail_title: 'تفاصيل المقطع',
    pl_detail_pick: 'اختر مقطعاً لعرض نطاقاته وحالته وتكلفته',
    pl_chunk: 'المقطع',
    pl_state: 'الحالة',
    pl_mute_ranges: 'نطاقات الكتم',
    pl_duck_ranges: 'نطاقات الخفض',
    pl_cost: 'التكلفة',
    pl_none: 'لا يوجد',
    pl_seek_note: 'المنزلق للفحص فقط — لا يوجد تشغيل صوتي بعد',
    pl_in_mute: 'داخل كتم',
    pl_in_duck: 'داخل خفض',
    pl_in_pass: 'خارج الكتم',
    pl_ready_inspect: 'جاهز للفحص',
    pl_play: 'تشغيل',
    pl_pause: 'إيقاف مؤقت',
    pl_audio_err: 'تعذر تشغيل الصوت',
    cuda_ready: '✓ بيئة CUDA جاهزة — المعالجة ستكون أسرع على الكرت',
    cuda_downloading: 'جارٍ تنزيل مكتبات تسريع CUDA…',
    cuda_download_failed: 'تعذر تنزيل مكتبات CUDA — سيبقى DirectML نشطاً. أعد المحاولة لاحقاً',
    cuda_banner_enable: 'كرت NVIDIA لديك مدعوم! فعّل تسريع CUDA من الإعدادات — سيُنزّل التطبيق المكتبات تلقائياً (تنزيل لمرة واحدة).',
    // ن-٣: المزوّد الفعّال في الواجهة. المصدر `provider.json` (آخر جلسة فصل)
    // لا `ACTIVE_PROVIDER` (OnceLock: أول جلسة تفوز في العملية). وغياب الملف
    // يعني **لم يُقَس بعد** — لا «CPU»: نصّ «غير معروف» صريح لا صفر ولا ادّعاء.
    cuda_provider_unknown: 'لم تُجرَّ جلسة فصل بعد — المزوّد الفعّال غير معروف',
    cuda_provider_label: 'المزوّد الفعّال في آخر جلسة فصل: {name}',
    cuda_provider_cpu_warn: '⚠ آخر جلسة فصل عملت على المعالج (CPU) — التسريع بالكرت لم يُستخدم',
    // Audit 2026-09-15: every string still hard-coded in index.html got a key so
    // the English UI is no longer half-Arabic. `tagline_pre`/`tagline_hl` keep the
    // same two-span markup in both languages because applyLang() writes innerHTML.
    tagline_pre: 'الموسيقى لا تليق بقلبٍ يريد',
    tagline_hl: 'الطمأنينة',
    dlg_advanced: 'إعدادات متقدمة',
    keep_inst: 'الاحتفاظ بالموسيقى (Keep Instrumental)',
    audio_format: 'صيغة الصوت:',
    dropzone_label: 'اسحب وأفلت الملفات هنا أو اختر ملفاً من الجهاز',
    drop_hint_plain: 'اسحب وأفلت الملفات هنا أو',
    btn_browse_plain: 'تصفح الملفات',
    out_type_label: 'نوع الإخراج:',
    out_video: 'فيديو',
    out_audio: 'صوت',
    dl_url_title: 'تحميل من رابط',
    dl_btn: 'تحميل',
    // تصحيح بعد المراجعة: كانت «yt-dlp محدث لآخر إصدار» (خبر عن حالة) والزرّ
    // معطَّل معها. النصّ صار **فعل الأمر** والزرّ متاح دائماً: المستخدم يضغط
    // ليجلب الأحدث الآن (يتجاوز كاش الـ24 ساعة)، لا ليقرأ حالة.
    ytdlp_update_now: 'تحديث yt-dlp الآن',
    // ق-١: كشف تحديث yt-dlp. كانت الخصوصية والموقع يقولان «ويمكن تعطيله» بلا
    // مفتاح؛ صار المفتاح حقيقياً ويحرسه فحص الإقلاع نفسه.
    set_ytdlp_auto: 'تحديث yt-dlp تلقائياً',
    ytdlp_about:
      'yt-dlp أداة مجانية مفتوحة المصدر تجلب الفيديو من يوتيوب وبقية المواقع؛ ويجلبها التطبيق تلقائياً ويحدّثها كل ٢٤ ساعة لتبقى متوافقة مع تغييرات المواقع.',
    ytdlp_hint_dl: 'إن فشل التنزيل، حدّث yt-dlp من الإعدادات ← الأدوات والمساعدة',
    ytdlp_off_warn: 'التحديث التلقائي مُطفأ: قد تبقى yt-dlp قديمة فيفشل تنزيل الروابط حتى تحدّثها يدوياً.',
    ytdlp_local_version: 'النسخة المحلية: yt-dlp {version}',
    ytdlp_local_missing: 'لا توجد نسخة محلية من yt-dlp على هذا الجهاز بعد.',
    queue_title: 'طابور المعالجة',
    open_out_folder: 'فتح مجلد الإخراج',
    // 2026-09-21: حالتان صريحتان بدل ترميز تصميمي ثابت كان يُقرأ كعمل جارٍ.
    queue_empty: 'لا ملفات في الطابور بعد',
    queue_empty_add: 'أفلت ملفات في النافذة أو أضف رابطاً لتبدأ المعالجة.',
    // ع٢ (جولة الجاسوس المستقل): طابور الواجهة فارغ **ومهمّة حيّة في الخلفية**
    // (طلب تلغرام/الجسر، أو إعادة تحميل الواجهة أثناء عمل Rust) — فلا يُقال
    // «لا شيء، ابدأ» وشريط الإيقاف فوقه يقول «المهامّ النشطة: 1». النصّ يسمّي
    // الحقيقة بدل أن يناقضها.
    queue_empty_running: 'لا ملفات في الطابور — ومهمّة جارية في الخلفية',
    queue_empty_running_hint: 'المهمّة الجارية تتابع في الخلفية؛ وأفلت ملفات أو أضف رابطاً لإضافة عمل جديد.',
    // الجولة الثالثة: فشل قراءة السِجلّ ⇒ **لا نعرف**. ولا «لا ملفات … لتبدأ
    // المعالجة» (قد تكون ثمّة مهمّة) ولا «مهمّة جارية» (لم نُثبتها) — بل تصريح
    // بالجهل. فالخمول **ادّعاء معرفة** كالعمل، ولا يُطلق بلا دليل.
    queue_empty_unknown: '⚠ تعذّر قراءة حالة المهامّ — لا نعرف إن كان شيء يعمل',
    queue_empty_unknown_hint: 'تعذّرت قراءة سِجلّ المهامّ من الخلفية؛ انتظر قليلاً أو أعد المحاولة قبل بدء عمل جديد.',
    queue_processing: 'جاري المعالجة...',
    queue_pending: 'في الانتظار',
    ext_title: 'وظائف خارجية',
    ext_empty: 'لا وظائف خارجية جارية',
    log_toggle: 'سجل الأحداث / Activity Log',
    // ع٣ (جولة الجاسوس): حالتان تُكتبان في اللوحة عند غياب سطور حقيقية — بدل
    // سطور ثابتة كانت تُقرأ كسجلّ، ومنها خطأ لم يقع.
    log_empty: 'لا سطور في السجلّ بعد.',
    log_unavailable: '⚠ تعذّر قراءة السجلّ من الخلفية — لا سطور معروضة.',
    dlg_close: 'إغلاق',
    tg_pair_new: 'رمز جديد',
    tg_pair_copy: 'نسخ',
    sep_need_file: 'أفلت ملفاً أو اختره أولاً — سيُفحص تلقائياً',
    sep_done_secs: 'تم الفصل خلال {secs}s',
    sep_out_audio: 'صوت:',
    sep_out_music: 'موسيقى:',
    sep_out_video: 'فيديو:',
    sep_cancelled: 'أُلغيت المعالجة.',
    sep_failed: 'فشل الفصل:',
    dl_done: 'تم التنزيل:',
    dl_failed: 'فشل التنزيل:',
    // مالك 2026-11-24/٩-١٠ — قوائم التشغيل: نافذة العدد والتأكيد وحلقة التحميل.
    pl_confirm_title: 'قائمة تشغيل',
    pl_confirm_body: 'الرابط قائمة تشغيل فيها {n} فيديو. هل تريد تحميلها جميعاً؟ (كل واحد يُحقن مباشرة في طابور المعالجة ويُحذف بعد معالجته)',
    pl_load_all: 'تحميل الكل',
    pl_load_first: 'الأول فقط',
    pl_cancel: 'إلغاء',
    dl_playlist_progress: '📥 جارٍ التنزيل {k}/{n}…',
    dl_playlist_done: 'اكتمل تحميل القائمة: {ok} بنجاح{fail}',
    dl_playlist_fail_part: ' · {fail} فشل',
    dl_playlist_cancelled: '🛑 أُوقِف تحميل القائمة — ما نُزِّل بقي في الطابور',
    dl_playlist_stopped: 'توقّف التحميل بعد {n} فشلاً متتالياً — ما نُزِّل بقي في الطابور',
    batch_label: '📦 الدفعة:',
    batch_done: 'اكتملت الدفعة:',
    batch_failed_list: 'فشل:',
    batch_restored: '⏸ دفعة منقطعة ({count}{skipped}) — اضغط فصل للاستئناف',
    batch_restored_skipped: '، تخطي {skipped} منجزة',
    cancel_processing: 'إلغاء المعالجة',
    // م٢ — الإلغاء الحقيقي: زرّ الإيقاف الثابت ونتائجه. النصوص تقول الحدّ
    // ولا تقول «فوراً»: العمليات المنفصلة تُقتل فوراً، **ونتيجة نداء المحرّك
    // الجاري لا تُقطع** (يُهجَر عند أول حدّ بعده) — و{secs} هو **أطول ما قيس**
    // لا حدّ رياضي، ومعه الدقائق (٩.٤) كي لا يُقرأ الرقم وحده وعداً.
    // (الرقم الواحد وتفصيله في `src/jobs.ts` عند STOP_CEILING_SECS، ومعه حارس
    // تكافؤ يمنع تباعد هذه النصوص عن ثابت Rust.)
    stop_bar_title: 'مهمّة جارية الآن',
    stop_count: 'المهامّ النشطة: {n}',
    stop_target_line: 'الهدف: {name}',
    stop_target_none: 'لا مهمّة خلفية معروفة بعد',
    stop_button_label: 'إيقاف المهمّة',
    stop_button_hint: 'يُقتل ما هو خارج العملية فوراً، ونداء المحرّك الجاري لا يُقطع — يُهجَر عند أول حدّ بعده',
    stop_all_button_label: 'إلغاء الكل',
    stop_all_hint: 'يُلغي كل المهامّ النشطة (واجهة · جسر · مراقبة · تيليجرام) — ليس هذه المهمّة وحدها',
    stop_note_wait: 'طُلب الإيقاف: ما هو خارج العملية يُقتل فوراً، ونداء المحرّك الجاري يُهجَر عند أول حدّ بعده — أطول ما قيس {secs} ث (‏٩.٤ دقيقة)، والغالب أقلّ بكثير',
    stop_requested: '⏹ جارٍ الإيقاف…',
    stop_job_gone: '⚠ لم يبقَ ما يُلغى: انتهت المهمّة قبل الطلب',
    stop_local_queued: '⚠ لا مهمّة خلفية لهذا الملف — أُوقف الطابور محلياً (بلا إلغاء عام)',
    stop_registry_failed: '✗ تعذّرت قراءة المهامّ النشطة: {error}',
    stop_cancel_failed: '✗ فشل طلب الإلغاء: {error}',
    stop_all_result: 'أُرسل إلغاء {n} مهمّة',
    stop_all_none: 'لا مهمّة نشطة لإلغائها',
    stop_all_failed: '✗ فشل إلغاء الكل: {error}',
    stop_row_stale: 'لا مهمّة خلفية لهذا الصفّ — أُعيد إلى الانتظار',
    open_file: 'فتح الملف',
    open_folder: 'فتح المجلد',
    retry: 'إعادة المحاولة',
    sep_busy: '⏳ تشغيل آخر جارٍ بالفعل — انتظر انتهاءه أو ألغِه ثم أعد المحاولة',
    ext_cancel: 'إلغاء',
    ext_bridge_detail: 'تنزيل/فصل عبر المتصفح…',
    ext_bridge_queued: ' (في الطابور: {n})',
    ext_watch_detail: 'معالجة ملف مراقب…',
    // م٣ — مهامّ بوت تيليجرام في «وظائف خارجية». ثلاثة قيود في هذه النصوص:
    //   • «قائمة الانتظار» و«دورك: N» (المالك رفض كلمة «طابور»)، والموضع هو
    //     `position` من العقد (1 = التالي) — لا رقم مُخترع. و`queue_wait_*`
    //     مفتاح **واحد** تشترك فيه صفوف قائمة انتظار الواجهة ومهامّ تلغرام،
    //     فلا تفترق الصياغة بين السطحين.
    //   • `ext_tg_running` بلا نسبة، و`ext_tg_running_pct` بالنسبة: فـ`pct: null`
    //     لا يُطبع «0%» أبداً (والنصّان مفتاحان لا نصّ واحد بنسبة اختيارية).
    //   • `ext_more` إشارة الاختصار حين تتجاوز الصفوف حدّ العرض (٥).
    queue_wait_position: 'في قائمة الانتظار — دورك: {n}',
    queue_wait_unknown: 'في قائمة الانتظار',
    ext_tg_running: 'جارٍ المعالجة',
    ext_tg_running_pct: 'جارٍ المعالجة — {pct}%',
    ext_tg_done: '✓ اكتملت المعالجة',
    ext_tg_failed: '✗ فشلت المعالجة',
    ext_more: '+{n} أخرى',
    sep_done_short: '✓ مكتمل',
    // عطل ميداني 2026-09-21 (قِيس بتشغيل التطبيق عبر CDP): المهمّة **الملغاة**
    // كانت تُعرض «✗ فشل» وتُسجَّل ERROR، والخلف يقول `أُلغيت: true`. فالملغى
    // حالة صريحة بنصّها — والإلغاء ليس خطأً.
    sep_cancelled_short: '⏹ أُلغيت',
    batch_cancelled: 'ملغى {n}',
    sep_failed_short: '✗ فشل',
    probe_flag_disguised: '⚠ صوت متنكّر في حاوية فيديو — سنعالجه كصوت',
    probe_flag_cover: 'ℹ الفيديو مجرد صورة غلاف',
    bridge_done_in: 'تم في {secs}s',
    bridge_card_title: '🎵 اكتمل طلب المتصفح',
    bridge_card_open: '📂 فتح مجلد النتائج',
    bridge_banner_text: 'تكامل المتصفح مفعّل — ثبّت إضافة المتصفح لإرسال المقاطع ومشاهدتها بلا موسيقى مباشرة.',
    bridge_banner_install: 'تثبيت الإضافة',
    bridge_banner_dismiss: 'تجاهل',
    autostart_failed: 'تعذر تغيير التشغيل مع النظام:',
    toggle_pause: '⏸ إيقاف',
    toggle_cancel: '⏹ إلغاء',
    // ── رموز خطأ الخلفية (ط-٤) ────────────────────────────────────────────
    // **العطل**: التطبيق يصوغ أخطاءه بالعربية، فكان نصّ الخطأ يصل قارئ الواجهة
    // الإنجليزية **عربياً خاماً** (‏`src/integration.ts` يعرض `payload.error`
    // كما هو). وهذا **نفس صنف م٦-ج** في الإضافة، وعلاجه نفسه: **رمز مستقرّ
    // `code`** يُصدره الرست مع كل حمولة خطأ (`src-tauri/src/bridge.rs`:
    // `err_last` و`reply_err`)، وجدولُ ترجمته هنا — **لا جدول ثانٍ متوازٍ**:
    // `errText` (أسفل هذا الملف) تقرأ هذا الجدول وحده.
    // والمفاتيح هي **حرفياً** قيم ثوابت `pub const E_*` في `bridge.rs`، ويحرس
    // التقابلَ في الاتجاهين اختبارُ `src/__tests__/errorTextSurface.test.ts`
    // (رمز في الرست بلا مدخل = نصّ عربي يعود صامتاً؛ ومدخل بلا رمز = تغطية
    // وهمية). و`{e}` هو **التفصيل الخام** كما يصوغه المحرّك: يبقى بلغته بعد
    // الجملة المترجَمة — وهو **حدّ معلَن** (بند ط-١٢ في `BACKLOG-0.3.md`).
    'code.duplicate_link': 'هذا الرابط طُلب من قبل في هذه الجلسة — تخطي المكرر',
    'code.cancelled_by_user': 'أُلغيت المعالجة من قبل المستخدم',
    'code.download_cancelled': 'أُلغي التنزيل من قبل المستخدم',
    'code.internal_error': 'عطل داخلي — أعد المحاولة',
    'code.engine_error': 'فشل المحرّك: {e}',
    'code.unknown_message': 'رسالة غير معروفة بين الإضافة والتطبيق',
    'code.bad_input': 'طلب غير صالح',
    'code.bridge_disabled': 'التكامل مع المتصفح موقوف في إعدادات HaramLite — افتح الإعدادات وفعّل «التكامل مع المتصفح»',
    // ── **رموز نتيجة تحديث yt-dlp** (`U_*` في `src-tauri/src/yt_dlp.rs` — ط-٤) ──
    // **العطل المقيس**: `ensure_updated` يُرجع تسعة مواضع كلّها نصوص عربية،
    // و`bool` يفصل حالتين ⇒ سبعة منها كانت تُعرض عربيةً لقارئ إنجليزي. وهذه
    // مدخلاتها، **ومساحة أسماء ثانية** (`u.*` لا `code.*`) لأن `code.*` مربوطة
    // في الاتجاهين بثوابت `E_*` في `bridge.rs`. ويحرس التقابلَ في الاتجاهين
    // `src/__tests__/errorTextSurface.test.ts`، ويُعرض عبر `errText`.
    'u.not_due': 'لم يحن موعد فحص التحديث بعد',
    'u.busy': 'تحديث yt-dlp قيد التنفيذ بالفعل — انتظر انتهاءه',
    'u.fetch_failed': 'تعذّر فحص التحديث — تعذّر الوصول إلى بيانات الإصدار',
    'u.already_current': 'yt-dlp محدّث بالفعل',
    'u.sums_fetch_failed': 'تعذّر جلب ملف المجاميع الموقّعة',
    'u.sums_no_asset': 'ملف المجاميع لا يحمل بصمة yt-dlp',
    'u.download_failed': 'فشل تنزيل التحديث — أُبقيت النسخة العاملة',
    'u.swap_failed': 'فشل استبدال ملف yt-dlp بالنسخة الجديدة',
    'u.updated': 'تم تحديث yt-dlp بنجاح',
    'u.probe_rollback': 'فشل فحص النسخة الجديدة — أُعيدت النسخة السابقة',
    size_b: 'بايت',
    size_kb: 'ك.ب',
    size_mb: 'م.ب',
    size_gb: 'ج.ب',
    size_tb: 'ت.ب',
  },
  en: {
    autoscroll: 'Auto-scroll',
    mode_song: 'Song',
    mode_song_desc: 'separate + revival FX + silence cut',
    mode_clip: 'Normal clip',
    mode_clip_desc: 'music removal only — faster',
    btn_sep_song: 'Isolate music & add FX',
    btn_sep_clip: 'Remove music only',
    err_not_found: '✗ Path not found — please verify',
    err_is_dir: '✗ That is a folder — pick a file inside it',
    err_no_audio: '⚠ No audio track in this file',
    set_notify: 'Completion notifications + sound',
    settings_title: 'Settings',
    settings_subtitle: 'Tune the separation engine, GPU acceleration, the watch folder, and the Telegram bot.',
    settings_categories: 'Categories',
    card_perf_desc: 'The separation model and GPU memory.',
    set_cuda_desc: 'Run the separation model on the dedicated GPU instead of the CPU.',
    provider_line_label: 'Effective provider:',
    set_notify_desc: 'A Windows notification with a soft chime when each file finishes.',
    card_watch_desc: 'Watch a dedicated folder and process what lands in it automatically.',
    watch_enable_desc: 'Watch a chosen folder and process new files dropped into it in the background.',
    card_bridge_desc: 'Connect the app to the browser extension for one-click sending.',
    btn_bridge_desc: 'Send video links in one click and watch the result in the page.',
    card_tg_desc: 'Send videos to the bot and get the music isolated automatically.',
    tg_pair_title: 'Bot setup and pairing',
    tg_pair_desc: 'Enter the BotFather token, read the pairing code, and pin the trusted user ID.',
    card_system_desc: 'Windows startup and update checks.',
    card_tools_desc: 'Maintain the media download and encoding tools.',
    set_ytdlp_auto_desc: 'Check and update yt-dlp periodically so downloads keep working.',
    card_about_desc: 'Version, licence, and open-source libraries.',
    set_group_perf: 'Performance & processing',
    set_tab_update: 'Updates & maintenance',
    settings_back: 'Back',
    set_group_watch: 'Automatic watching',
    set_group_integration: 'Integration',
    set_group_system: 'System',
    set_group_tools: 'Tools & help',
    set_cuda: 'Use CUDA acceleration (NVIDIA)',
    watch_mode_song: 'Song',
    watch_mode_clip: 'Plain clip',
    watch_cancel: '<span class="material-symbols-outlined text-sm" data-icon="close">close</span> Cancel the running file',
    btn_about: 'About',
    btn_report: 'Report an issue',
    about_title: 'About HaramLite',
    about_ok: 'OK',
    about_dev: 'Developed by:',
    about_dev_rest: 'A fully local open-source tool built for privacy.',
    about_credits: 'Credits',
    notify_done: 'Processing complete',
    notify_fail: 'Processing failed',
    notify_batch_done: 'Batch complete',
    btn_repair: 'Check & repair components',
    repair_title: 'Missing components',
    repair_desc: 'Some runtime components are missing (manual deletion or a portable copy). They will be downloaded from GitHub and hash-verified before installation.',
    repair_all: 'Repair all',
    repair_later: 'Later',
    repair_one: 'Repair',
    repair_done: 'Repaired successfully',
    repair_all_ok: 'All components present ✓',
    upd_avail: 'Update available:',
    upd_check: 'Check for updates',
    upd_checking: 'Checking for updates…',
    upd_uptodate: 'You are up to date (v{v})',
    upd_found: 'v{v} is available',
    upd_download: '<span class="material-symbols-outlined text-sm" data-icon="download">download</span> Open the download page',
    upd_install_now: 'Update & install now',
    upd_banner_text: 'A new HaramLite update (v{v}) is available',
    upd_banner_dismiss: 'Later',
    upd_downloading: 'Downloading update… {pct}%',
    upd_installing: 'Installing update and restarting…',
    upd_busy_jobs: 'Cannot update while processing jobs are active — wait for them to finish or cancel them first',
    upd_install_fallback: 'Direct update unavailable — opening the download page…',
    upd_failed: 'Could not check for updates',
    upd_open_failed: 'Could not open the download page in the browser',
    watch_enable: 'Enable watch folder',
    watch_pick: 'Choose folder',
    watch_mode_label: 'Processing mode:',
    watch_out_kind_label: 'Output kind:',
    watch_out_kind_auto: 'Automatic',
    watch_out_kind_video: 'Video',
    watch_out_kind_audio: 'Audio only (MP3)',
    watch_out_kind_hint: 'Automatic and Video produce a video, and the engine falls back to MP3 for audio-only inputs. Audio only always produces MP3.',
    watch_size_label: 'Max watch file size (MB):',
    watch_rescan_label: 'Periodic rescan (seconds):',
    max_jobs_label: 'Max concurrent separations:',
    max_jobs_hint: '1 is the default: two at once peaked at 7947 of 8192 MiB (only 245 MiB of headroom) on an 8 GB card · 2 is faster for two files but spends that headroom.',
    watch_status_on: 'Active',
    watch_status_off: 'Disabled',
    watch_no_folder: 'Pick a folder first',
    watch_toast_done: 'Watched file processed',
    watch_toast_fail: 'Watched file failed',
    btn_bridge: 'Enable browser integration',
    bridge_page_link: 'Browser extension page — install and guide',
    autostart_label: 'Start with Windows',
    autostart_hint: 'Boots in the background with no window so the Telegram bot and browser integration stay ready — open the window any time from the tray icon.',
    // Same removal as the Arabic block (owner request 2026-11-24/11).
    tg_title: 'Telegram bot',
    tg_enable: 'Enable Telegram bot',
    tg_token: 'Bot token (from BotFather)',
    tg_owner: 'Allowed user id (optional)',
    tg_audio_only: 'Always send audio only (MP3)',
    tg_identity: 'Use the HaramLite name and photo for the bot',
    tg_identity_short: 'Sets the bot name to HaramLite and uploads the app avatar automatically.',
    tg_identity_hint: 'The name is restored to what it was when you turn this off. The photo, however, is removed and not restored — the API offers no way to read the bot\'s current photo, so if your bot had a photo you want back, set it again from @BotFather. The bot handle itself (@…) is changed from @BotFather, not here.',
    tg_identity_mismatch: '⚠ The name on Telegram is now "{live}" — the app wants "{target}". Change it here, or set it in @BotFather.',
    tg_identity_partial: '⚠ Partially applied: the photo was uploaded but the name was not set. Retry, or set the name from @BotFather.',
    tg_identity_working: 'Applying…',
    tg_identity_on: 'Applied: the name is now "{name}"',
    tg_identity_off: 'Not applied: the bot keeps its original name',
    tg_identity_pending: 'Will be applied automatically once the bot is connected',
    tg_identity_failed: 'Could not apply: {err}',
    tg_identity_unknown: 'Could not read the identity state — we do not know whether it is applied.',
    tg_set_commands: 'Set the bot commands',
    tg_commands_ok: 'Set {n} commands in your chat scope',
    tg_commands_failed: 'Could not set the commands: {err}',
    tg_stats: '📊 Statistics',
    tg_tools_hint: '"Set the bot commands" registers the / command menu in your private chat only. "Statistics" shows totals delivered by the bot after your first completed job.',
    tg_stats_working: 'Reading…',
    tg_stats_unknown: 'No statistics record yet — counts appear after your first file is delivered through the Telegram bot.',
    tg_stats_failed: 'Could not read the statistics.',
    tg_stats_body: '👤 Name: {name}\n🆔 ID: {id}\n📎 Files: {files}\n💾 Size: {size}',
    tg_stats_no_name: '(no name stored)',
    // م٤ — merge round 2026-09-21: rewritten once the Rust half landed, because the
    // key now really changes behaviour (mode gate, then the allow list, before any
    // processing). Same statements as `ar`, and the technical limit is stated as a
    // limit, not as a promise: the bot cannot start a private chat with a member.
    settings_group_mode: 'Group message visibility:',
    settings_group_mode_mentions: 'Mentions only',
    settings_group_mode_all: 'All messages',
    settings_details_more: 'Show details…',
    settings_group_mode_short: 'Controls which group messages the bot sees (default: mentions only).',
    settings_group_mode_hint: '• Mentions only: the bot processes only what is addressed to it — mention it with the link (messages without a mention never reach it when privacy mode is on).\n• All messages: sees all messages once privacy mode is turned off in @BotFather, and sends non-allowed members\' links to the owner\'s private chat as an approval card (✅ Allow · ❌ Deny · ♾️ Always allow) with no processing beforehand; "Always allow" adds them to the allow list.\n• Limit: the bot cannot start a private chat with a member who has not started one.',
    tg_paircode: 'Pairing code',
    tg_pair_hint: 'Send this code to your bot on Telegram to link your account (valid 10 minutes).',
    tg_advanced: 'Advanced: local Bot API server (up to 2GB, original quality)',
    tg_local_save: 'Save',
    tg_local_note: 'Run the server with your own credentials from my.telegram.org; leave empty to use the cloud (50MB send / 20MB receive).',
    tg_local_confirm_loopback: 'Local Bot API server ({url}) — the token will be sent to a server running on your own machine. Save?',
    tg_local_confirm_external: 'Warning: a Bot API server outside your machine ({url}) — the token will be sent to it outside your machine. Confirm saving?',
    tg_off: 'Bot stopped',
    tg_on: 'Bot running',
    tg_paired: 'Paired',
    tg_pairing: 'Waiting for pairing',
    tg_code_copied: 'Code copied',
    tg_need_token: 'Enter the bot token first',
    tg_managed_pair_btn: 'One-click auto setup (QR)',
    tg_managed_rotate_btn: 'Rotate bot token',
    tg_managed_note: 'QR auto setup uses the tg.haramlite.com broker to provision and rotate the bot; entering a @BotFather token manually below stays 100% local with no broker.',
    tg_managed_open_link: 'Open in Telegram',
    tg_managed_cancel: 'Cancel',
    tg_managed_starting: 'Preparing QR pairing session…',
    tg_managed_scan_hint: 'Scan the QR code with your phone or click "Open in Telegram" and tap Start.',
    tg_managed_waiting_bot: 'Link opened — tap the bot creation button inside Telegram, then wait a few seconds (up to 5–10s) for auto-pairing to finish…',
    tg_managed_done: '✓ Bot created, paired automatically, and sealed locally.',
    tg_managed_expired: 'Pairing session expired — click one-click setup to try again.',
    tg_managed_failed: 'Auto setup failed: {err}',
    tg_managed_rotating: 'Rotating token…',
    tg_managed_rotated: '✓ Bot token rotated and sealed securely.',
    tg_managed_rotate_failed: 'Token rotation failed: {err}',
    pl_title: 'Live processing',
    pl_pick: 'Choose file',
    pl_prepare: 'Build map',
    pl_preparing: 'Building map…',
    pl_seek: 'Position',
    pl_ready: 'Ready',
    pl_pending: 'Pending',
    pl_consumed: 'Heard',
    pl_frozen: 'Frozen: waiting for chunks',
    pl_nomap: 'Build the map first',
    pl_chunks: 'chunks',
    pl_muted: 'muted',
    pl_detail_title: 'Chunk details',
    pl_detail_pick: 'Pick a chunk to see its ranges, state and cost',
    pl_chunk: 'Chunk',
    pl_state: 'State',
    pl_mute_ranges: 'Mute ranges',
    pl_duck_ranges: 'Duck ranges',
    pl_cost: 'Cost',
    pl_none: 'none',
    pl_seek_note: 'Slider is for inspection only — no audio playback yet',
    pl_in_mute: 'inside mute',
    pl_in_duck: 'inside duck',
    pl_in_pass: 'outside mute',
    pl_ready_inspect: 'Ready to inspect',
    pl_play: 'Play',
    pl_pause: 'Pause',
    pl_audio_err: 'Audio playback failed',
    cuda_ready: '✓ CUDA is ready — processing will be faster on the GPU',
    cuda_downloading: 'Downloading CUDA acceleration libraries…',
    cuda_download_failed: 'Could not download the CUDA libraries — DirectML stays active. Try again later',
    cuda_banner_enable: 'Your NVIDIA GPU is supported! Enable CUDA acceleration in Settings — the app downloads the libraries automatically (one-time download).',
    cuda_provider_unknown: 'No separation has run yet — the active provider is unknown',
    cuda_provider_label: 'Active provider in the last session: {name}',
    cuda_provider_cpu_warn: '⚠ The last separation ran on the CPU — GPU acceleration was not used',
    tagline_pre: 'Music does not suit a heart that seeks',
    tagline_hl: 'tranquility',
    dlg_advanced: 'Advanced settings',
    keep_inst: 'Keep instrumental',
    audio_format: 'Audio format:',
    dropzone_label: 'Drag and drop files here, or browse files',
    drop_hint_plain: 'Drag and drop files here or',
    btn_browse_plain: 'Browse files',
    out_type_label: 'Output type:',
    out_video: 'video',
    out_audio: 'audio',
    dl_url_title: 'Download from a link',
    dl_btn: 'Download',
    ytdlp_update_now: 'Update yt-dlp now',
    // ق-١: same key set as `ar` — the title attribute carries the explanation
    // for readers who do not know what yt-dlp is.
    set_ytdlp_auto: 'Update yt-dlp automatically',
    ytdlp_about:
      'yt-dlp is a free, open-source tool that fetches video from YouTube and other sites; the app fetches it for you and updates it every 24 hours so it keeps working when those sites change.',
    ytdlp_hint_dl: 'If a download fails, update yt-dlp from Settings → Tools & Help',
    ytdlp_off_warn: 'Automatic updates are off: yt-dlp can go stale, so downloading links may fail until you update it by hand.',
    ytdlp_local_version: 'Local version: yt-dlp {version}',
    ytdlp_local_missing: 'No local copy of yt-dlp on this machine yet.',
    queue_title: 'Processing queue',
    open_out_folder: 'Open the output folder',
    queue_empty: 'No files in the queue yet',
    queue_empty_add: 'Drop files on the window or add a link to start processing.',
    queue_empty_running: 'No files in the queue — a job is running in the background',
    queue_empty_running_hint: 'The running job continues in the background; drop files or add a link to queue more work.',
    queue_empty_unknown: '⚠ Could not read the job state — we do not know whether anything is running',
    queue_empty_unknown_hint: 'The backend job registry could not be read; wait a moment or retry before starting new work.',
    queue_processing: 'Processing...',
    queue_pending: 'Waiting',
    ext_title: 'External jobs',
    ext_empty: 'No external jobs running',
    log_toggle: 'Activity Log',
    log_empty: 'No log lines yet.',
    log_unavailable: '⚠ Could not read the log from the backend — no lines shown.',
    dlg_close: 'Close',
    tg_pair_new: 'New code',
    tg_pair_copy: 'Copy',
    sep_need_file: 'Drop or pick a file first — it will be probed automatically',
    sep_done_secs: 'Separation finished in {secs}s',
    sep_out_audio: 'audio:',
    sep_out_music: 'music:',
    sep_out_video: 'video:',
    sep_cancelled: 'Processing cancelled.',
    sep_failed: 'Separation failed:',
    dl_done: 'Downloaded:',
    dl_failed: 'Download failed:',
    // Same semantic block as the Arabic one (owner request 2026-11-24/9-10).
    pl_confirm_title: 'Playlist',
    pl_confirm_body: 'The URL is a playlist with {n} videos. Download all of them? (each one is queued for processing directly and deleted after it is processed)',
    pl_load_all: 'Download all',
    pl_load_first: 'First only',
    pl_cancel: 'Cancel',
    dl_playlist_progress: '📥 Downloading {k}/{n}…',
    dl_playlist_done: 'Playlist download complete: {ok} succeeded{fail}',
    dl_playlist_cancelled: '🛑 Playlist download stopped — what was downloaded stays in the queue',
    dl_playlist_stopped: 'Download stopped after {n} consecutive failures — what was downloaded stays in the queue',
    batch_label: '📦 Batch:',
    batch_done: 'Batch complete:',
    batch_failed_list: 'Failed:',
    batch_restored: '⏸ Interrupted batch ({count}{skipped}) — press Separate to resume',
    batch_restored_skipped: ', {skipped} finished skipped',
    cancel_processing: 'Cancel processing',
    // م٢ — same contract as the Arabic block: killable processes die now, a
    // running engine call's *result* is not cut (dropped at the first boundary
    // after it), and {secs} is the LONGEST MEASURED ceiling with its minutes
    // spelled out (see STOP_CEILING_SECS in src/jobs.ts), never a mathematical one.
    stop_bar_title: 'Job running now',
    stop_count: 'Active jobs: {n}',
    stop_target_line: 'Target: {name}',
    stop_target_none: 'No backend job known yet',
    stop_button_label: 'Stop the job',
    stop_button_hint: 'Processes outside the engine die now; a running engine call is not cut — it is dropped at the first boundary after it',
    stop_all_button_label: 'Cancel all',
    stop_all_hint: 'Cancels every active job (UI · bridge · watch · telegram) — not just this one',
    stop_note_wait: 'Stop requested: anything outside the engine dies now, a running engine call is dropped at the first boundary after it — longest measured {secs}s (9.4 minutes), most calls far shorter',
    stop_requested: '⏹ Stopping…',
    stop_job_gone: '⚠ Nothing left to cancel: the job finished before the request',
    stop_local_queued: '⚠ No backend job for this file — the queue stopped locally (no global cancel)',
    stop_registry_failed: '✗ Could not read the active jobs: {error}',
    stop_cancel_failed: '✗ Cancel request failed: {error}',
    stop_all_result: 'Cancel requested for {n} job(s)',
    stop_all_none: 'No active job to cancel',
    stop_all_failed: '✗ Cancel-all failed: {error}',
    stop_row_stale: 'No backend job for this row — returned to waiting',
    open_file: 'Open file',
    open_folder: 'Open folder',
    retry: 'Retry',
    sep_busy: '⏳ Another run is already in progress — wait for it (or cancel it), then retry',
    ext_cancel: 'Cancel',
    ext_bridge_detail: 'Downloading/separating through the browser…',
    ext_bridge_queued: ' (queued: {n})',
    ext_watch_detail: 'Processing a watched file…',
    // م٣ — same contract as the Arabic block: waiting-list wording and «your
    // turn: N» for the measured position, one key shared by the UI queue rows
    // and the Telegram rows, and no percentage at all when `pct` is null.
    queue_wait_position: 'Waiting in line — your turn: {n}',
    queue_wait_unknown: 'Waiting in line',
    ext_tg_running: 'Processing now',
    ext_tg_running_pct: 'Processing now — {pct}%',
    ext_tg_done: '✓ Processing finished',
    ext_tg_failed: '✗ Processing failed',
    ext_more: '+{n} more',
    sep_done_short: '✓ Done',
    sep_cancelled_short: '⏹ Cancelled',
    batch_cancelled: 'cancelled {n}',
    sep_failed_short: '✗ Failed',
    probe_flag_disguised: '⚠ Audio disguised inside a video container — we will treat it as audio',
    probe_flag_cover: 'ℹ The video is only cover art',
    bridge_done_in: 'done in {secs}s',
    bridge_card_title: '🎵 Browser request finished',
    bridge_card_open: '📂 Open the results folder',
    bridge_banner_text: 'Browser integration is enabled — install the browser extension to send and watch videos music-free directly.',
    bridge_banner_install: 'Install extension',
    bridge_banner_dismiss: 'Dismiss',
    autostart_failed: 'Could not change startup:',
    toggle_pause: '⏸ Stop',
    toggle_cancel: '⏹ Cancel',
    // Backend error codes (ط-٤) — same seven entries and the same wording as the
    // Arabic block above, so one `code` reads identically in both surfaces
    // (the extension carries the same `code.*` contract since م٦-ج).
    'code.duplicate_link': 'This link was already requested in this session — skipping the duplicate',
    'code.cancelled_by_user': 'Processing was cancelled by the user',
    'code.download_cancelled': 'The download was cancelled by the user',
    'code.internal_error': 'Internal error — try again',
    'code.engine_error': 'Engine failed: {e}',
    'code.unknown_message': 'Unknown message between the extension and the app',
    'code.bad_input': 'Invalid request',
    'code.bridge_disabled': 'Browser integration is turned off in HaramLite Settings — open Settings and enable browser integration',
    'u.not_due': 'The update check is not due yet',
    'u.busy': 'A yt-dlp update is already in progress — wait for it to finish',
    'u.fetch_failed': 'The update check could not reach the release data',
    'u.already_current': 'yt-dlp is already up to date',
    'u.sums_fetch_failed': 'Could not fetch the signed checksum file',
    'u.sums_no_asset': 'The checksum file has no yt-dlp entry',
    'u.download_failed': 'The update download failed — the working copy was kept',
    'u.swap_failed': 'Could not replace the yt-dlp binary with the new copy',
    'u.updated': 'yt-dlp was updated',
    'u.probe_rollback': 'The new copy failed its version probe — the previous copy was restored',
    tg_secret_saved_placeholder: 'Saved & encrypted — type a new value to replace',
    dl_playlist_fail_part: ' · {fail} failed',
    size_b: 'B',
    size_kb: 'KB',
    size_mb: 'MB',
    size_gb: 'GB',
    size_tb: 'TB',
  },
} as const;

let lang: 'ar' | 'en' = localStorage.getItem('hl.lang') === 'en' ? 'en' : 'ar';

export function t(key: keyof (typeof i18n)['ar'], vars?: Record<string, string | number>): string {
  const s = i18n[lang][key];
  if (!vars) return s;
  return s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m));
}

/** **النصّ المعروض لخطأ آتٍ من الخلفية — الموضع الوحيد الذي يقرأ الخطأ الخام.**
 *
 * **العطل الذي وُلدت لأجله** (بند ط-٤ في `docs/BACKLOG-0.3.md`): التطبيق يصوغ
 * أخطاءه بالعربية، وكانت `src/integration.ts:695,704` تعرض `payload.error`
 * **خاماً** ⇒ قارئ الواجهة الإنجليزية يرى **نصّاً عربياً** بلا ترجمة. وهذا نفس
 * صنف عطل م٦-ج الذي أُغلق في الإضافة (رمز مستقرّ `code` + جدول ترجمة) وبقي في
 * واجهة التطبيق.
 *
 * **الترتيب مقصود — والرمز أولاً**:
 *   ① `code` معلوم في جدول `i18n` ⇒ **النصّ المترجَم بلغة القارئ**، و`{e}`
 *      يُستبدل بالتفصيل الخام (فلا يُفقد سبب العطل).
 *   ② رمز **مجهول** أو **غائب** (تطبيق أقدم لا يُصدر `code`، أو خطأ ليس من
 *      حمولات الجسر: `String(e)` من أمرٍ رجع نصّاً) ⇒ **النصّ الخام كما هو
 *      حرفياً** — توافق خلفي: الإصلاح لا يُخفي رسالة لا يعرف ترجمتها.
 *
 * **ولماذا هنا لا في جدول ثانٍ**: `i18n` هو جدول الترجمة الوحيد في الواجهة،
 * فمدخلات `code.*` أعلاه تسكنه وحدها. ولا `switch` على الرموز: المدخل في
 * الجدول هو المصدر، فرمزٌ جديد يُترجَم بمدخل واحد ولا يفترق مدخلٌ عن حالة.
 *
 * **وحدّها المعلَن**: هي **الموضع الوحيد** الذي يقرأ `.error` — وحراستها بنيوية
 * في `src/__tests__/errorTextSurface.test.ts`: **لا قراءة `.error`/`.message`
 * خارجها** في `src/**` إلا بما هو مُعلَن بالاسم والعدد والتعليل (قراءات
 * التشخيص والسجلّ). ولذلك النصّ الخام يُقرأ **داخلها** لا في دالّة مساعدة:
 * دالّةٌ ثانية تقرأ `.error` تعني سطحاً ثانياً بلا إعلان. */
export function errText(err: unknown): string {
  // ① النصّ الخام أولاً — الفرعان أدناه يعيدان ما كان الكود القديم يعرضه
  //    **بالحرف**، فهو موضع التوافق الخلفي:
  //      • كائن يحمل الحقل `error` (حمولات `bridge-done` · `check_update` ·
  //        `cuda-install-done`) ⇒ قيمته، و`null`/`undefined` تعطي `''` — وهي
  //        بعينها دلالة `String(p.error ?? '')` في `integration.ts:695,704`.
  //      • غيره (نصّ مُرمى · `Error` · أي شيء آخر) ⇒ `String(err)` كما كان.
  //    وفحص وجود الحقل (`'error' in err`) ليس تفصيلاً: قراءة `.error` بلا فحص
  //    على `Error` تعطي `undefined` فيُكتب `"undefined"` مكان الرسالة.
  let raw: string;
  if (err !== null && typeof err === 'object' && 'error' in err) {
    const value: unknown = (err as { error?: unknown }).error;
    raw = value === null || value === undefined ? '' : String(value);
  } else {
    raw = String(err);
  }

  // ② والرمز المعلوم يسبقه: نصٌّ مترجَم بلغة القارئ، و`{e}` = التفصيل الخام.
  //
  //    **ومساحتان لا واحدة** (ط-٤ · البند ٣): `code.*` لرموز الجسر — وهي مربوطة
  //    في الاتجاهين بثوابت `E_*` في `bridge.rs` ويحرسها
  //    `src/__tests__/errorTextSurface.test.ts` — و`u.*` لرموز **نتيجة تحديث
  //    yt-dlp** (`U_*` في `yt_dlp.rs`، وهي ليست حمولات جسر). وإدخال التسعة في
  //    `code.*` كان سيُرخي ثابت التقابل أو يُخالقه. والترتيب مقصود: `code` أولاً
  //    فلا يتوقّف رمز جسر على غياب تصادم في `u.*`.
  const code = (err as { code?: unknown } | null | undefined)?.code;
  if (typeof code === 'string' && code !== '') {
    const row = i18n[lang] as unknown as Record<string, string>;
    for (const key of [`code.${code}`, `u.${code}`]) {
      // `hasOwnProperty` لا `in`: جدول `as const` كائنٌ عادي، و`in` يرى
      // `toString` ونحوها من `Object.prototype` فيُترجم رمزاً اسمه `constructor`.
      if (Object.prototype.hasOwnProperty.call(row, key)) {
        return row[key].replace(/\{e\}/g, raw);
      }
    }
  }
  // ③ رمز مجهول أو غائب ⇒ النصّ الخام حرفياً (توافق خلفي).
  return raw;
}

export function applyLang(): void {
  const saved = localStorage.getItem('hl.lang');
  if (saved === 'en' || saved === 'ar') lang = saved;
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === 'ar' ? 'rtl' : 'ltr';
  document.querySelectorAll<HTMLElement>('[data-i18n]').forEach((el) => {
    const key = el.dataset.i18n as keyof (typeof i18n)['ar'];
    // د10: حارس المفتاح المفقود، مثل فرعَي aria/title المجاورين — بلا الحارس
    // يُكتب النصّ الحرفي «undefined» مكان التسمية. (د9: النصّ الساكن المقابل
    // في index.html مُزامَن مع هذا الجدول، واختبار i18nParity يقيس التزامن.)
    if (i18n[lang][key] !== undefined) el.innerHTML = i18n[lang][key];
  });
  // Accessible names for icon-only controls / regions, kept symmetric with the
  // visible label (WCAG 2.5.3 label in name).
  document.querySelectorAll<HTMLElement>('[data-i18n-aria]').forEach((el) => {
    const key = el.dataset.i18nAria as keyof (typeof i18n)['ar'];
    if (i18n[lang][key] !== undefined) el.setAttribute('aria-label', i18n[lang][key]);
  });
  document.querySelectorAll<HTMLElement>('[data-i18n-title]').forEach((el) => {
    const key = el.dataset.i18nTitle as keyof (typeof i18n)['ar'];
    if (i18n[lang][key] !== undefined) el.setAttribute('title', i18n[lang][key]);
  });
}

/* ── حالة اللغة ─────────────────────────────────────────────────────────
 * `lang` متغيّر وحيد داخل هذه الوحدة، ومطابقته في localStorage لا تُقرأ
 * إلا عند التحميل — كما كان في main.ts بالحرف. والجدول مُصدَّر لأن main.ts
 * يبني منه نوع المفاتيح (keyof typeof-TABLE-ar) في موضعين. */

export function currentLang(): 'ar' | 'en' {
  return lang;
}

export { i18n };

/** تلوين زرّي اللغة من **اللغة الحالية** — لا ترميز ثابت في HTML: كان «AR»
 *  مضيئاً بحرف في الترميز فبقي كذلك بعد التبديل للإنجليزية فيبدو الزرّ
 *  معطّلاً (النتيجة الثانية المقيسة للعطل). */
function paintLangButtons(): void {
  for (const b of Array.from(document.querySelectorAll<HTMLButtonElement>('#lang-toggle button[data-lang]'))) {
    const active = b.dataset.lang === lang;
    b.classList.toggle('text-clay-accent', active);
    b.classList.toggle('font-bold', active);
    b.classList.toggle('text-on-surface-variant', !active);
  }
}

let onLangChangePersist: (() => Promise<void>) | null = null;

export function setLangPersistHook(fn: () => Promise<void>): void {
  onLangChangePersist = fn;
}

export function wireLang(): void {
  document.getElementById('lang-toggle')?.addEventListener('click', (ev) => {
    // ج-١ (0.3.0): «EN» يختار الإنجليزية و«AR» العربية — **لا قلب**: الضغط على
    // لغتك الحالية لا يغيّر شيئاً (كان يقلب دائماً: «AR» وأنت عربي ⇒ إنجليزية).
    const btn = (ev.target as HTMLElement).closest?.('button[data-lang]') as HTMLButtonElement | null;
    if (!btn) return;
    const want: 'ar' | 'en' = btn.dataset.lang === 'en' ? 'en' : 'ar';
    if (want === lang) return;
    lang = want;
    localStorage.setItem('hl.lang', lang);
    document.documentElement.lang = lang;
    document.documentElement.dir = lang === 'ar' ? 'rtl' : 'ltr';
    paintLangButtons();
    if (onLangChangePersist) {
      void onLangChangePersist().catch(() => {}).finally(() => location.reload());
    } else {
      location.reload(); // simplest reliable full relabel
    }
  });
  paintLangButtons();
}
