# HaramLite 0.3.0

> **حالة هذه الوثيقة: منشورة.** الإصدار **`v0.3.0` منشور عامّاً على GitHub بتاريخ
> `2026-11-28T15:48:13Z`** على [`releases/tag/v0.3.0`](https://github.com/SMSMy/HaramLite/releases/tag/v0.3.0)
> بالوسم المنسّب إلى الالتزام **`f587bb65a565d557e903168bc2b1628b8adfa33c`** (`f587bb6` · الفرع `release/0.3.0`).
> كل بصمة SHA-256 أدناه مطابَقة ثلاثيّاً بين مخرجات البناء المحلي في `dist/release-metadata/build-info.json`،
> وبصمات واجهة GitHub Releases API (`gh release view v0.3.0`)، والملفات المُنزَّلة فعلاً من النشرة (`SHA256SUMS.txt`).

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.3.0`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.11`** — دورة مستقلة في `browser-extension/manifest.json` (`335,619` بايت Chrome · `335,666` بايت Firefox في بناء الحزمة الأخير) |
| **الوسم والالتزام** | `v0.3.0` ⇐ `f587bb65a565d557e903168bc2b1628b8adfa33c` (`built_at_utc: 2026-11-28T15:33:34.245Z`) |
| **بيئة البناء** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v25.9.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | `788` مكوّناً (`577` Rust/Cargo · `211` Node · تغطية الرخص: `577` cargo · `136` node · بصمة المكوّنات `c4b8681e9790546c0a56c2c0ec34057eefd104e501b6504b688063a85bd2955a`) |

### الأصول المنشورة والتحقّق الثلاثي (`v0.3.0`)

| الملف | المقاس (بايت) | `SHA-256` (محلي = GitHub API = `SHA256SUMS.txt`) |
|---|---|---|
| `HaramLite_0.3.0_x64-setup.exe` | `195,280,272` (`186.2 MB`) | `d1ec2849f073f8eef9369f9ab3896b7cf19f592c2533ab981511a7d59cb72b85` |
| `HaramLite_0.3.0_x64_en-US.msi` | `234,893,312` (`224.0 MB`) | `ae5683a52e4166676bb22343a196955ba0dd8689d24d996b20da381d0255008b` |
| `SHA256SUMS.txt` | `194` | `7e49f0591d7ac7ce36b9e99030e0ea4c87e487f98a9befa59208caca1d6f24d6` |
| `build-info.json` | `3,311` | `bb6a54b7d00e9ae64375095585260a0624076a9bfce80281170709d52c9d9cd9` |
| `sbom.cdx.json` | `411,232` | `d44dfc1349b91aa97b3f77d97dd96087878edc0f160108412c284573b7393efb` |

---

## ١) أبرز ما أُنجز بين `v0.2.9` و`v0.3.0`

### ١-١ · بثّ يوتيوب والمقاطع الطويلة (`ClipChunkDeck` خيار أ · بثّ O(1))
- **تعميم البثّ المقطعي (`~3` دقائق) في محرّك الفصل (`src-tauri/src/`)**: خطّ بثّ متدفّق ذو ذاكرة محدودة لوضعي `clip` و`song` (`StreamingRms` · `StreamingLufs` · `Limiter.pos` · `enhance_song_streaming` ثلاثي التمرير · `STREAM_CHUNK_STEPS = 41` · `STREAM_THRESHOLD_SAMPLES` · `demix_segmented` / `plan_windows` / `unit_sink` / `ClipChunkSink`).
- **مشغّل `ClipChunkDeck` في المتصفح (`browser-extension/content.js`)**: استبدال تراكم `MediaSource`/`SourceBuffer` في مسار `clip` بمشغّل مزدوج بعنصرَي `<audio>` (`slotA`/`slotB`) وسقف LRU لأربعة مقاطع (`CLIP_CACHE_MAX = 4`) مع `URL.revokeObjectURL`، وطلب أولوية تصاعدية متّصل (`next_segment_by_priority`) مع تأجيل `AUTO_PRIO_DEBOUNCE_MS = 400`، وإزالة وميض طبقة الأولوية في المواضع المعالَجة مسبقاً (`diskReadyAt`/`markDone`/`setOnSeekReady`).
- **البدء التلقائي فور جاهزية chunk 0 وتسريع الجسر (`bridge.rs` · `unit_sink.rs` · `playermap.rs`)**: بدء المشاهدة المفلترة تلقائياً فور جاهزية أول شريحة (`canProbeFirstChunkAutoWatch`), وخفض بتّات التجزئة المؤقّتة إلى `PAGE_AUDIO_KBPS = 160`، والقراءة المباشرة بالإزاحة من القرص (`read_file_slice` بدل تحميل الملف كاملاً)، وتخطّي إعادة ترميز WAV→MP3 في `watch && clip` مع ضغط احتياطي إلى `_page.mp3` عند فشل أو تعذّر مسار WAV، وعزل مجلد `page-audio` بهوية الرابط المالك (`PAGE_UNITS_OWNER_FILE` · `reset_page_audio_for_job`).
- **إصلاح مصدر تنزيل المشغّل (`chooseMode`)**: توجيه زرّ المشغّل إلى مسار الصوت المضغوط (`ba/b` via `startFull('watch')`) بدلاً من تنزيل الفيديو الكامل.

### ١-٢ · الأداء والذاكرة والموثوقية (م١–م٢)
- **خفض ذروة الذاكرة في الفصل الطويل بنسبة `-44.6%`**: بإزالة القراءات والمخازن المكرّرة في `separator.rs` و`dsp` و`pipeline.rs` (`170a62c`, `4c7f00d`, `86f6722`)؛ انخفضت ذروة `PeakWorkingSet64` المقيسة في اختبار الساعة الكثيفة على DirectML من `5.37 GB` إلى `2.98 GB` (`1953.5s` → `1911.2s`).
- **تصغير خطوط الموقع والواجهة وموثوقية النظام**: تقليص خط Material Symbols من `1,127,988` بايت إلى `38` أيقونة مستعملة، وتدوير السجلات اليومي (`e2c86f3`)، وإغلاق سباقات التسمية المؤقّتة والملفات (`atomic:guard`)، وتأكيد اتساق خرائط الإعدادات وحالات الطابور والملفات المفقودة (`src/queue.ts` · منع تنبيه «دفعة منقطعة (1)» الكاذب للملف الفردي وحفظ `hl.batch` فقط عند الإطلاق المتعدّد أو الاستعادة الفعليّة).
- **نغمة إتمام أنعم**: استبدال `src/assets/ding.ogg` بنغمة C5→E5 (`14,605` بايت · `1.500s` · `-23.8 LUFS` · ذروة `-13.8 dBFS`) مربوطة بحدث `bridge-done` الأحادي.

### ١-٣ · التثبيت وCUDA وتجربة الترقية
- **نقل مكتبات CUDA الاختيارية إلى `%LOCALAPPDATA%` (`9db9813`)**: لتجنّب رفض الكتابة (`os error 5`) داخل `Program Files` في التثبيت العام (`perMachine`)، مع توسيع مسار تحميل جسر ORT وتصحيح عرض المزوّد الفعلي في الإعدادات (`0a3b28e`).
- **إصلاح مثبّت NSIS ومسار الترقية (`hooks.nsh` · `installer.nsi`)**: معالجة فشل `Unable to uninstall!` فوق تثبيت MSI (`HKLM`) أو بقايا `0.2.8` NSIS (`HKCU`) عبر عزل مضيفي الإضافة (`HL_ISOLATE_AND_KILL`)، وتنظيف علم `Errors` قبل `ReadRegStr`/`ExecWait`/`ExecShellWait`، وتصفير `$WixMode`، وتشغيل مزيل النسخة السابقة بصمت (`/S`)، وتسجيل التشخيص في `%LOCALAPPDATA%\com.harammute.haramlite\logs\installer.log`، وتفعيل التشغيل التلقائي مع التثبيت، وإصلاح انهيار الإغلاق (`037ceb7`).

### ١-٤ · تيليغرام وإضافة المتصفح (`1.1.11`) وسلسلة الإمداد (م٣)
- **بوت تيليغرام (`telegram.rs`)**: إضافة أزرار `/lang` التفاعلية (`✅ العربية` / `English` عبر `lang:ask`/`lang:ar`/`lang:en`) والتحقّق من التفويض وتقييد `GroupMode::All` وحصر عنوان الخادم المحلي في loopback (`3993735`) وختم عمر البطاقات المنتظرة.
- **إضافة المتصفح `1.1.11` (`browser-extension/`)**: ربط ردود المضيف بالمعرّف `id` (`with_request_id` مع حفظ التوافق العكسي)، وتطبيق مخطّط `http(s)` على الطلبات، وفحص أصل المرسل في `senderAllowed`، وإعادة ترجمة شريط المشغّل و`aria-label`، ودعم تحميل حزمة Firefox MV3 (`e1`/`m1`).
- **الشيفرة والشفافية والحوكمة (`م٣`)**: إزالة المُحدِّث المعطّل عبر مواقع التطبيق الخمسة (`718687c`)، وشحن ملفّات `THIRD-PARTY-NOTICES*.md` ونص NVIDIA CUDA EULA مع المثبّتَين، وتحديث اعتمادات `cookie 0.18.3` / `url 2.5.9` (`cargo-deny` أخضر بالأربعة)، وتنفيذ حراس `bridge:codes` و`guards:selfcheck:all` و`notices:fidelity` و`doc:commands`.

---

## ٢) التحقّق والحدود المعلَنة

- **ما قِيس على شجرة `0.3.0` بعد بناء الإصدار وتحديث الموقع**:
  - `node scripts/check-rust-baselines.cjs --allow-dirty`: **`570` اختبار Rust ناجح · `0` فاشل · `11` مُهمَل · `14/14` موضع `clippy` فريد · الجرد `570/570` (`0` غائب)** (`qa/rust-baselines.json`).
  - `pnpm test:web`: **`36` ملف اختبار · `450/450` ناجح**.
  - `pnpm ext:guard` و`pnpm ext:mutants`: **`580/580` مزامنة + `1` CSS + `99/0` تعريب (`5` ملفات) + `135/0` DOM (`39/39` مُفسَد) + `10` سلوك خلفية + `56/0` مشاهدة تدريجية**؛ وحاكم المُفسَدات **`53` مُسقَط / `10` ضابط / `0` ثقوب**.
  - `pnpm bridge:codes` (`44/0` · `7` رموز في `23` موضعاً) · `pnpm atomic:guard` (`13` موضعاً) · `pnpm settings:parity` (`24 = 24`) · `pnpm separation:entry` (`6` مواضع مسموحة: `5` اختبارات + `1` غلاف · `0` غير مسموح).
  - `pnpm release:verify` (`HaramLite.exe` `37,017,600` بايت · `3` أعلام حيّة) · `pnpm release:parity` (`5/5` أدوار) · `pnpm matrix:check` (`66` صفاً · `20` إلزامية) · `pnpm guards:selfcheck:all` (`ضوابط 18/18 · مُفسَدات 85/85 · صفر مدخل 18/18`) · `pnpm notices:fidelity` (`4 · 16 · 577 · 32 · 11`) · `node scripts/check-layout.cjs` (`30` صندوقاً عائماً عبر `6` حالات · `234/234` تبويب).
  - حراس الموقع والروابط والتعريب (`pnpm site:css` · `pnpm site:check` · `pnpm site:latest-trust` · `pnpm doc:commands`).
- **ما لم يُقَس آلياً (حدود معلَنة بوضوح)**:
  1. **عميل تيليغرام خارجي حقيقي**: اختبارات `telegram` تقيس السلك أمام خادم `TcpListener` محلي، ولا تتصل بخوادم Telegram الخارجية في الحزمة الآلية.
  2. **التثبيت النظيف والعتاد المتنوّع خارج بيئة التطوير**: لا تزال تجربة SmartScreen على أجهزة جديدة، وWindows 10 المستقل، وبطاقات الرسوميات غير NVIDIA خارج القياس الآلي في CI؛ وقيست ترقية NSIS (`0.2.8 -> 0.2.9`) محلياً عبر الواجهة.
  3. **تشبّع VRAM بثلاث مهام متزامنة فأكثر ومراجعة الترجمة الإنجليزية بشرياً**: التغطية الآلية لـi18n تفحص التكافؤ البنيوي والمفاتيح دون التحكيم اللغوي البشري.
  4. **حالة بوابة GitHub Actions (`Quality gate`)**: التشغيل الموحّد على عدّاد السحابة يرتبط بفتح طلب الدمج من `release/0.3.0` إلى `main`.
