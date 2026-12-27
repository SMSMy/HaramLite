# HaramLite 0.4.0

> **حالة هذه الوثيقة: منشورة.** الإصدار **`v0.4.0` منشور عامّاً على GitHub بتاريخ
> `2026-12-27T01:27:46Z`** على [`releases/tag/v0.4.0`](https://github.com/SMSMy/HaramLite/releases/tag/v0.4.0) بالوسم `v0.4.0`
> على الالتزام **`8f906b9085103a409cc5b789379071f37dd6e73b`** (`8f906b9` · الفرع `main`).
> كل بصمة SHA-256 أدناه مطابَقة ثلاثيّاً بين مخرجات البناء المحلي، وبصمات واجهة GitHub Releases API،
> وملف البصمات المرفق (`SHA256SUMS.txt`).

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.4.0`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.14`** — دورة مستقلة في `browser-extension/manifest.json` و`browser-extension/popup.html` (`HaramLite-Bridge-1.1.14-chrome.zip`: `341,344` بايت [`d197a708…`] · `HaramLite-Bridge-1.1.14-firefox.zip`: `341,437` بايت [`ef49b830…`]) |
| **إصدار HaramTube** | **`1.17.3`** (`versionCode 11703` · `arm64-v8a`) — دمج مع `v0.4.0` في الالتزام `8f906b9` (`main`) |
| **الوسم والالتزام** | `v0.4.0` ⇐ `8f906b9085103a409cc5b789379071f37dd6e73b` (`main`) |
| **بيئة البناء المقيسة** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v24.24.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | **`954`** مكوّناً (`593` Rust/Cargo · `357` Node فريد [`189` الجذر + `202` worker] · `4` ثنائيات محزومة · تغطية الرخص: `593` cargo · `229` node · بصمة المكوّنات `68350c91201bec3bc13d0ee1221cace6314c74b081b1da842c70e461a85d5cb3`) |
| **بوّابة السحابة** | `Quality gate` رقم `52027607245` على الالتزام `fcec96b` (ودمج `feat/0.4.0` في `main` عبر PR #24 `2d94192`) — `completed/success` |
| **الوسيط السحابي (`tg.haramlite.com`)** | **منشور ومتحقَّق حيّاً**: ترحيل D1 `0002_indexes_and_lease.sql` مُطبَّق (`managed_bots.lease_id` + `idx_pair_cleanup` + `idx_managed_cleanup`) و`haramlite-tg-broker` محدَّث (`/tg/health` يعيد `ok: true` مع 3 أسرار و4 محددات معدل وتنبيه دوري `*/15 * * * *`). |

### الأصول المنشورة والتحقّق الثلاثي (`v0.4.0`)

| الملف | المقاس (بايت) | `SHA-256` (محلي = GitHub API = `SHA256SUMS.txt`) |
|---|---|---|
| `HaramLite_0.4.0_x64-setup.exe` | `198,549,785` (`189.4 MB`) | `ef21b60c185e2dc83ea810942c1712d9308629d485ad7705aa11e69224a4412a` |
| `HaramLite_0.4.0_x64_en-US.msi` | `235,081,351` (`224.2 MB`) | `f072b2921db3d682318e62b8c248b7bc5d8c2569c1088e90c009ffdb97a4ddf0` |
| `HaramLite_0.4.0_x64-setup.exe.sig` | `420` | `94e0a1fb97f17d1a963c5625304557e5cebaa405c4619e77c5932663878fa5c2` |
| `HaramLite_0.4.0_x64_en-US.msi.sig` | `420` | `41028c13a4d8ed1f9820861c8a37db9426aa6a922b8cb991927ef7d5354b999a` |
| `latest.json` | `698` | `4e8ae12370c1a780aba180447b1ee49c29fdd0efb5d6e0b235b9292b35bf88aa` |
| `SHA256SUMS.txt` | `192` | `4b5d2123595e1690c714318d2cfbde01e6bd08a781fe830667fd069e1b9333dd` |
| `build-info.json` | `4,533` | `d89ccbc5917a49f8d46da8803be4f3b645b3c566f8c364ee36fba95cfd10e7f5` |
| `sbom.cdx.json` | `520,298` | `f8dd122a39437d42ecef9aaddcb1d93fb72ef95aa80c00947b7f10f84ba9da23` |
| `HaramTube_1.17.3_arm64-v8a.apk` | `108,952,615` | `2090b1ae1e710189b983942e6ef8c85bf7059358ad8df4c1db102c49bb272aab` |
| `haramtube.json` | `2,558` | `bd5a178919a69f1731f285fdbecfc646ea08a726ee1a109b337431234f217f29` |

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
  1. **تجربة الترقية الحية `0.3.3 → 0.4.0` والتشغيل الميداني لإضافة المتاجر `1.1.14`:** بُنيت المثبّتان ووُقّعا ورُفعا في `v0.4.0` ومُبصَّمان ثلاثيّاً، وما يبقى هو التجربة اليدوية الحيّة على أجهزة متنوعة مع تحذير SmartScreen وويندوز 10 المستقل وكروت غير NVIDIA.
  2. **المؤجَّل بوعي:** تعدّد حسابات تيليجرام في البوت، ودمج نموذج `tiger_music_dmlfix.onnx`.
