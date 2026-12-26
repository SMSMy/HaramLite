# HaramLite 0.4.0

> **حالة هذه الوثيقة: جاهزة للنشر (ما قبل الوسم).** تغطّي شجرة الفرع **`feat/0.4.0`** وقبل
> بناء وتوقيع مثبّتات **`v0.4.0`** على GitHub Releases. تُضاف جدول بصمات المثبّتات المنشورة (`NSIS` ·
> `MSI` · `latest.json` · `SHA256SUMS.txt`) ثلاثيّاً بعد تشغيل عملية الإصدار ونشر الوسم `v0.4.0`
> — **ولا تُكتب هنا بصمات تقديرية**.

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.4.0`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.14`** — دورة مستقلة في `browser-extension/manifest.json` و`browser-extension/popup.html` (`HaramLite-Bridge-1.1.14-chrome.zip`: `341,344` بايت [`d197a708…`] · `HaramLite-Bridge-1.1.14-firefox.zip`: `341,437` بايت [`ef49b830…`]) |
| **الفرع الأساس** | `feat/0.4.0` (متفرّع من `main` عند `20e4ba0`) |
| **بيئة البناء المقيسة** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v24.24.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | **`954`** مكوّناً (`593` Rust/Cargo · `357` Node فريد [`189` الجذر + `202` worker] · `4` ثنائيات محزومة · تغطية الرخص: `593` cargo · `229` node · بصمة المكوّنات `68350c91201bec3bc13d0ee1221cace6314c74b081b1da842c70e461a85d5cb3`) |
| **أصول المثبّتات** | **معلَّقة على تشغيل عملية إصدار `v0.4.0`** (تُستكمل البصمات الثلاثية بعد بناء المثبّتين) |

### أصول الإضافة المحزومة (`1.1.14`)

| الحزمة | الحجم (بايت) | `SHA-256` (محلي) |
|---|---|---|
| `HaramLite-Bridge-1.1.14-chrome.zip` | `341,344` | `d197a70804067403ed4a20d7948d65c08a6800c1c837aa7fe23d32371ed4d3a4` |
| `HaramLite-Bridge-1.1.14-firefox.zip` | `341,437` | `ef49b8306c03924759584c493bef1ddfe6e089e4d1a0b321bc9ca7b28e185d3e` |

---

## ١) أبرز ما أُنجز في `v0.4.0`

### ١-١ · إصلاح تزامن الصوت والفيديو في مشغّل يوتيوب وإضافة المتصفح (`1.1.14`)
- **إصلاح انزياح الصوت عن الفيديو عند قصّ الصمت (`browser-extension/src/sync-engine.js` · `watch-controller.js`):**
  كانت `rawAudioPos` تُعيد `tFull` الخام كلما وُجد كائن `inc` بلا `mapTime` — وهو حال مسار `mse` — فتتجاهل `mapFullToCut(tFull, kept)` وتُقدّم الصوت على الفيديو بمقدار الصمت المقصوص (حتى `+9.15s` في اختبار `Counting Stars`). استُبدلت بـ `resolveAudioPos(tFull, kept, inc)` التي تُفوّض `inc.mapTime` لـ `ClipChunkDeck`، وتُبقي `tFull` لوحدات البث المباشر (`inc.seekServe`), وتُطبّق `mapFullToCut(tFull, kept)` على الصوت المكتمل ومسار `mse`.
- **توجيه الصوت المكتمل مباشرةً إلى مسار `full` (`src-tauri/src/bridge.rs` · `watch-controller.js`):**
  أضافت `serve_slice_from` الحقل `"produced": produced`، وصار `openPageAudio` يختار مسار `full` (`collectToBlob`) متى كان `first.done || first.produced === true` — فلا تسلك الملفات المكتملة الأكبر من شريحة واحدة (`256 KB`) مسار `mse` ولا تتعرّض لحدود `SourceBuffer`.
- **تصليب الإضافة (`1.1.14`):**
  فحص `chrome.runtime.lastError` عند قراءة `chrome.storage.local`, عدّاد `pollSeq` لمنع استطلاعات قديمة من تسريب الحالة، تحصين ملكية مقاطع `ClipChunkDeck` وذاكرة LRU وتحديث قائمة الوحدات قبل الجلب (`F-P1-36` · `F-P1-39`), وإعادة رسم طبقة الأولوية بأيقونة SVG مضمّنة (`F-P2-03`)، وتفكيك `content.js` إلى 6 وحدات تحت `browser-extension/src/`.

### ١-٢ · إغلاق ثغرات `P0` وتصليب الجسر وتيليجرام والوسيط (`worker/`)
- **إغلاق SSRF وتحصين الروابط (`src-tauri/src/yt_dlp.rs` · `src-tauri/src/telegram/`):**
  فحص صارم عبر `url::Url` يرفض `userinfo` (`@`) ومحارف التحكم والفراغ الداخلي والنطاقات المحلية/الخاصة/`CGNAT`/IPv6-compat قبل أي استدعاء لـ `yt-dlp` أو Bot API.
- **عزل مسارات ملفات تيليجرام والإحصاءات (`src-tauri/src/telegram/security.rs` · `tg_stats.rs`):**
  حصر مسارات التنزيل النسبية ضمن `telegram_root` ورفض `stats/` و`stats.lock` صراحةً، وتطبيق كتابة/قفل آمنة للإحصاءات.
- **حصانة الوسيط وD1 (`worker/`):**
  إضافة ترحيل `worker/migrations/0002_indexes_and_lease.sql` (عمود `lease_id` وفهارس جزئية)، إصلاح ترتيب `DB.batch` في `Update.managed_bot`، تشفير AES-256-GCM مع AAD لكل صف، وتفكيك مسارات `worker/src/routes/{pair,token,webhook}.ts`.
- **حجب الأسرار في IPC (`settings.rs` · `lib.rs` · `commands/settings.rs`):**
  حجب `telegram_token` و`api_hash` و`telegram_rotate_token` في الحمولات المرسلة للواجهة مع تصفير بيانات البوت المُدار عند التحويل اليدوي.

### ١-٣ · الأداء والهيكلة وجودة البناء (`src-tauri/` و`src/`)
- **تسريع `stft.rs` وتصفير تحذيرات `clippy`:**
  الانتقال إلى `realfft` مع تخطيط مسطّح وإعادة استخدام المخازن، وتصفير كامل تحذيرات `cargo clippy --locked --all-targets -- -D warnings` (`0` تحذير)، وتوحيد إلغاء المهام عبر `slots` و`CancelToken`.
- **تفكيك الملفات الأحادية سلوكياً (`PR-4C`):**
  تفكيك `src-tauri/src/lib.rs` إلى 7 وحدات تحت `src-tauri/src/commands/` وتفكيك `telegram.rs` إلى 9 وحدات تحت `src-tauri/src/telegram/` دون أي تغيير في العقود أو السلوك.

### ١-٤ · HaramTube للأندرويد (`haramtube/`)
- **عزل تهيئة QNN/ORT في عملية `:audio_init` (`MssProcessGuard` · `MssModelEngine`):**
  فصل تهيئة `QNN`/`ORT` للحدّ من مخاطر انهيار عملية الصوت الرئيسية والتحقق من `prebuilt_context=loaded` بمعزل عن الواجهة.
- **ترقية DSP FIR وإصلاح `seek`/`flush` ودمج `57705af7`:**
  تحسين سلسلة DSP الصوتية وإصلاح القفز/التفريغ المتتابع (`MssAudioListener`) ودمج إصلاح `SourceStash` من المنبع (`57705af7`).

### ١-٥ · سلسلة التوريد والوثائق
- تثبيت SHA لإجراءات `.github/workflows/`, إضافة `worker-gate`, بناء إصدار `draft-first`, مانيفست `qa/yt-dlp-manifest.json`, توسيع SBOM (`pnpm build:info`), حارس `pnpm docs:facts`, وتوحيد `docs/assets/release-sync.js`.

---

## ٢) التحقّق والحدود المعلَنة

- **القياسات المنفَّذة على شجرة `feat/0.4.0`:**
  - **Rust:** `cargo fmt --check` نظيف · `cargo clippy --locked --all-targets -- -D warnings` (`0` تحذير) · `qa/rust-baselines.json` (`659/659` ناجح · `0` فاشل · `9` مُهمَل) · `pnpm rust:mutants` (`3/3`).
  - **الواجهة والوسيط:** `pnpm test:web` (`40` ملفاً · `487/487`) · `pnpm build:web` (`tsc --noEmit` + `vite build`) · `pnpm --dir worker run typecheck` · `pnpm --dir worker test` (`32/32`) · `pnpm audit --prod --audit-level=high` للجذر والوسيط (`0` ثغرات).
  - **الإضافة والمتصفّح:** `pnpm ext:check-assemble` (`221,651` بايت عبر 6 أجزاء) · `pnpm ext:guard` (`587/587` مزامنة) · `pnpm ext:mutants` (`39/39` i18n · `12/12` background · `24/24` جلب تدريجي بما فيها `㉖` و`م23`/`م24`) · `pnpm browser:rows` (`3/3` صفوف · `50/50` فحصاً على `Chrome/159.0.8154.113`).
  - **HaramTube للأندرويد:** `:audioengine:testDebugUnitTest` (`40/40`) · `SourceStashTest` (`10/10`) · اختبار حيّ على **Samsung Galaxy S24 Ultra** (`SM-S928B` · `Qualcomm SM8650 HTP`): `MssModelEngine` وسيط `640ms` (`p95=648ms`), `MssAudioPipe` وسيط `710ms` (`p95=738ms`, `RTF ≈ 0.35×` مقابل ميزانية `2016ms`), `sink_starve=0`, `worker_failed=0`, `sink_fail_open=0`, وانتعاش نظيف بعد `seek/flush` (`gen=2`).
  - **بوّابات المستودع:** `versions:check` · `docs:facts` (`48` فحصاً) · `doc:commands` · `site:check` · `site:latest-trust` · `settings:parity` (`29=29`) · `bridge:codes` (`8` رموز / `25` موضعاً / `44` فحصاً + `selfcheck`) · `atomic:guard` + `selfcheck` · `icons:guard` · `ids:guard` · `notices:fidelity` + `selfcheck` · `cuda:guard` · `redist:guard` · `fetch:only:guard` · `separation:entry` · `matrix:check` · `guards:selfcheck:all`.
- **ما لم يُقَس آلياً / مؤجَّل:**
  1. **مثبّتا `v0.4.0` الموقَّعان (`NSIS` و`MSI`) وتجربة الترقية الحية `0.3.3 → 0.4.0` والتشغيل الميداني لإضافة المتاجر `1.1.14`:** تُبنى وتُوقَّع عند تشغيل عملية الإصدار ونشر الوسم `v0.4.0`, وينطبق ما سبق على تحذير SmartScreen وويندوز 10 المستقل وكروت غير NVIDIA.
  2. **نشر الوسيط السحابي وترحيل D1 (`0002_indexes_and_lease.sql`):** الكود والترحيل والاختبارات المحلية جاهزة (`32/32`)، ويتطلبان تطبيق الترحيل على D1 قبل نشر `worker/` بإذن المالك منفصلاً.
  3. **المؤجَّل بوعي:** تعدّد حسابات تيليجرام في البوت، ودمج نموذج `tiger_music_dmlfix.onnx`.
