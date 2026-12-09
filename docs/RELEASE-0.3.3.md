# HaramLite 0.3.3

> **حالة هذه الوثيقة: منشورة.** الإصدار **`v0.3.3` منشور عامّاً على GitHub بتاريخ
> `2026-12-09T08:32:20Z`** على [`releases/tag/v0.3.3`](https://github.com/SMSMy/HaramLite/releases/tag/v0.3.3)
> بالوسم المنسّب إلى الالتزام **`0cba9855ddb41c6db1c992e7c95e113b556fdb78`** (`0cba985` · الفرع `0.3.3`).
> كل بصمة SHA-256 أدناه مطابَقة ثلاثيّاً بين مخرجات البناء المحلي في `dist/release-metadata/build-info.json`،
> وبصمات واجهة GitHub Releases API (`gh release view v0.3.3`)، وملف البصمات المرفق (`SHA256SUMS.txt`).

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.3.3`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.13`** — دورة مستقلة في `browser-extension/manifest.json` (`338,552` بايت Chrome [`96b7da81…`] · `338,632` بايت Firefox [`8d12e4c2…`]) |
| **الوسم والالتزام** | `v0.3.3` ⇐ `0cba9855ddb41c6db1c992e7c95e113b556fdb78` (`built_at_utc: 2026-12-09T08:27:22.779Z`) |
| **بيئة البناء** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v25.9.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | `808` مكوّناً (`595` Rust/Cargo · `213` Node · تغطية الرخص: `595` cargo · `138` node · بصمة المكوّنات `8f8133a242588a18b6b53b0319b1e2acf0a1092c7029559bf83176af09080cb6`) |
| **بوّابة السحابة** | `Quality gate` رقم `48257094123` على الالتزام `0cba985` — `completed/success` (`rust-gate 24m39s` · `ui-gate 17m50s` · `gate 2s`) |

### الأصول المنشورة والتحقّق الثلاثي (`v0.3.3`)

| الملف | المقاس (بايت) | `SHA-256` (محلي = GitHub API = `SHA256SUMS.txt`) |
|---|---|---|
| `HaramLite_0.3.3_x64-setup.exe` | `198,402,064` (`189.2 MB`) | `938b1dfdeb127574e44b5022c32802ddbbe22684938bd2dae20d58cf8cefc2f3` |
| `HaramLite_0.3.3_x64_en-US.msi` | `234,872,595` (`224.0 MB`) | `a1ab49edcb48224196f6f1ef6d85d45960fb11cfa68bb3a7b5fb340173d772f9` |
| `HaramLite_0.3.3_x64-setup.exe.sig` | `420` | `ad4da986031fe0867f54f00a3196907c150c54b6bfcf49e4cdd7193b9b71373c` |
| `HaramLite_0.3.3_x64_en-US.msi.sig` | `420` | `d83ac262fc6f2692c24d73dee20b0dde1ab99096e794299eae5b7642546a0bd7` |
| `latest.json` | `698` | `0fb769f824b85a3696d6f8c06b2606e4d9d6dcf305bd433d0b55365338596a6f` |
| `SHA256SUMS.txt` | `194` | `1e5235fbd9dcd7c7e446b368e1c640da81b572d8a196fdf5bb1d4b61a2ca2c1c` |
| `build-info.json` | `3,567` | `3ee2a451b38807e3c255d8036b2606e4d9d6dcf305bd433d0b55365338596a6f` |
| `sbom.cdx.json` | `422,238` | `d2216954691041b48982e27719a2599563fe657643f2eb2a6a30c758f76406ad` |

---

## ١) أبرز ما أُنجز في `v0.3.3`

### ١-١ · تفعيل التكامل مع المتصفح افتراضياً والتسجيل التلقائي للمضيف
- **تشغيل افتراضي متّسق عبر التثبيت والواجهة والخلفية (`bridge.rs` · `lib.rs` · `main.rs` · `hooks.nsh` · `settings.ts` · `integration.ts`):** إبقاء التكامل مع المتصفح مفعّلاً افتراضياً، وتشغيل `--register-native-host` بصمت ضمن خطّاف `NSIS_HOOK_POSTINSTALL` عند التثبيت والترقية وإعادة المحاولة عند الإقلاع الأوّل، ومزامنة `hl.bridge` مع `bridge_enabled` من Rust لإغلاق تعارض القيم المخزّنة القديمة.
- **عقد المضيف والرفض الصريح عند الإيقاف (`E_BRIDGE_DISABLED` / `bridge_disabled`):** إبقاء مضيف Native Messaging مسجّلاً حتى عند تعطيل التكامل من الإعدادات، مع إرجاع `bridge_enabled: false` على استعلامَي `ping`/`status` ورفض الرسائل التشغيلية بالرمز `bridge_disabled` (حمايتان في المضيف والموزّع، واختبارا وحدة جديدان في `bridge.rs`).

### ١-٢ · إضافة المتصفح (`1.1.13`) — تشخيص أدق وثبات اللغة وروابط الموقع
- **تمييز «التطبيق مثبّت والتكامل مُعطَّل» عن «التطبيق غير مثبّت» (`popup.js` · `popup.html` · `popup.css` · `content.js`):** تقديم إرشادات مخصّصة بالعنبر لفتح الإعدادات وتفعيل التكامل عندما يكون `bridge_enabled === false` دون إظهار رابط تحميل البرنامج، مقابل عرض إرشادات التثبيت ورابط الموقع عند عدم العثور على المضيف.
- **ثبات مبدّل اللغة وروابط التحميل (`popup.html` · `popup.js`):** تثبيت نصَّي زرَّي اللغة كـ `العربية` و`English` في الواجهتين العربية والإنجليزية حتى يفهمها الناطق بلغته، وتحويل رابطَي تحميل التطبيق في الإضافة إلى [`https://haramlite.com/`](https://haramlite.com/) مع تحزيم حزمتَي المتاجر `1.1.13` (Chrome + Firefox).

### ١-٣ · التحديث المباشر من الشاشة الرئيسية وترقية الاعتماديات
- **بدء التحديث من شريط الإشعار مباشرةً (`index.html` · `src/tailwind.css` · `src/aboutUpdate.ts`):** إزالة الانتقال القسري إلى الإعدادات عند الضغط على زر التحديث في الشاشة الرئيسية، وبدء التنزيل والتثبيت مباشرةً من الشريط مع شريط تقدّم وحالة فورية وإقفال زر الإخفاء أثناء التثبيت النشط.
- **الأمان والاعتماديات (`src-tauri/Cargo.lock`):** ترقية `serde_json` (`1.0.151` ← `1.0.157`) لإغلاق `RUSTSEC-2026-0649` و`RUSTSEC-2026-0650` و`RUSTSEC-2026-0659`، وترقية `serde` / `serde_core` / `serde_derive` (`1.0.229` ← `1.0.230`) لاستبدال الإصدار المسحوب (`yanked`).

---

## ٢) التحقّق والحدود المعلَنة

- **ما قِيس على شجرة `0.3.3` ووسم `v0.3.3`:**
  - `pnpm rust:gates` على الالتزام `0cba985`: **`604` اختبار Rust ناجح · `0` فاشل · `11` مُهمَل · `clippy 14/14` موضعاً فريداً · الجرد `604/604`** (`qa/rust-baselines.json`)، و`cargo fmt --check` و`cargo-deny check` أخضران (`advisories · bans · licenses · sources ok`).
  - `pnpm test:web`: **`39` ملف اختبار · `476/476` ناجح** · `pnpm exec tsc --noEmit` نظيف · `pnpm build:web` سليم.
  - `node scripts/check-layout.cjs`: `30` صندوقاً عائماً عبر `6` حالات نافذة · `246/246` قياس تبويب إعدادات.
  - `pnpm ext:guard` و`pnpm ext:mutants` و`pnpm browser:rows:selfcheck` (`11/11` مُفسَد · `5` ضوابط) و`pnpm browser:rows` (`3/3` صفوف · `50/50` فحصاً · المحرّك `cdp Chrome/158.0.8127.108`): كلها خضراء.
  - `pnpm bridge:codes` (`8` رموز · `25` موضعاً · `44` فحصاً) · `pnpm settings:parity` (`29 = 29`) · `pnpm separation:entry` (`6` مسموحة · `0` غير مسموح) · `pnpm atomic:guard` (`17/17`) · `pnpm notices:fidelity` (`4 · 16 · 595 · 32 · 11`) · `pnpm guards:selfcheck:all` (`37/37`) · `pnpm matrix:check` (`20` إلزامية · `3/3` صفوف متصفح) · `pnpm release:parity` (`5/5`) · `pnpm versions:check` (`0.3.3` / `1.1.13`) · `pnpm site:check` · `pnpm site:latest-trust` · `pnpm doc:commands`.
  - `pnpm release:verify`: **`HaramLite.exe` `39,165,440` بايت (`37.4 MiB`) · `3` أعلام حيّة · نداء `yt-dlp` وحيد**، و`main.wxs` نظيف بـ `157` ملفاً (**صفر** دلّالات `ORT`/`DirectML`)، و`latest.json` الحيّ يعيد `version: "0.3.3"`.
  - **تحقّق مستقلّ (`verifier`)**: اختُبرت الحالات الحدية للجسر (`bridge_enabled: false`) والإضافة واللغة وتطابق الحزم والأصول الثمانية.
- **ما لم يُقَس آلياً / مؤجَّل:**
  1. **التجربة الحية لمثبّت الترقية (`0.3.2 -> 0.3.3`) والتشغيل الميداني لإضافتَي المتاجر `1.1.13` وSmartScreen وWindows 10 المستقل وكروت غير NVIDIA:** الحزم بُنيت وفُحصت برمجياً ومحلياً عبر الاختبارات و`jsdom`/`CDP` دون تثبيت حيّ على جهاز مستخدم بعد النشر أو تشغيل الإضافة بعد رفعها لمتجرَي Chrome وFirefox.
  2. **المؤجَّل بوعي:** تعدّد حسابات تيليجرام في البوت، ودمج نموذج `tiger_music_dmlfix.onnx` (`0.4.0`).
