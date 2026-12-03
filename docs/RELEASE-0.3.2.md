# HaramLite 0.3.2

> **حالة هذه الوثيقة: منشورة.** الإصدار **`v0.3.2` منشور عامّاً على GitHub بتاريخ
> `2026-12-03T16:11:28Z`** على [`releases/tag/v0.3.2`](https://github.com/SMSMy/HaramLite/releases/tag/v0.3.2)
> بالوسم المنسّب إلى الالتزام **`bc60758bc7a1bd65120d46ee4cd7cd7cbe5a57c8`** (`bc60758` · الفرع `0.3.2`).
> كل بصمة SHA-256 أدناه مطابَقة ثلاثيّاً بين مخرجات البناء المحلي في `dist/release-metadata/build-info.json`،
> وبصمات واجهة GitHub Releases API (`gh release view v0.3.2`)، وملف البصمات المرفق (`SHA256SUMS.txt`).

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.3.2`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.12`** — دورة مستقلة في `browser-extension/manifest.json` (`337,421` بايت Chrome · `337,500` بايت Firefox) |
| **الوسم والالتزام** | `v0.3.2` ⇐ `bc60758bc7a1bd65120d46ee4cd7cd7cbe5a57c8` (`built_at_utc: 2026-12-03T13:28:42.593Z`) |
| **بيئة البناء** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v25.9.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | `808` مكوّناً (`595` Rust/Cargo · `213` Node · تغطية الرخص: `595` cargo · `138` node · بصمة المكوّنات `614fdc6cbbee1e1bc908bc2a20fc946be3350b54fbbaaca724e6934b91bb65c0`) |
| **بوّابة السحابة** | `Quality gate` رقم `47094609253` على الالتزام `bc60758` — `completed/success` (`rust-gate 20m3s` · `ui-gate 17m33s` · `gate 4s`) |

### الأصول المنشورة والتحقّق الثلاثي (`v0.3.2`)

| الملف | المقاس (بايت) | `SHA-256` (محلي = GitHub API = `SHA256SUMS.txt`) |
|---|---|---|
| `HaramLite_0.3.2_x64-setup.exe` | `198,414,983` (`189.2 MB`) | `577cf9e85fa7e75afb4220ac2cb81fec089eb3661de32a645664df528454882b` |
| `HaramLite_0.3.2_x64_en-US.msi` | `234,847,584` (`224.0 MB`) | `2a5437520254fa9e61af77d5f7f1a29434c99b2c4621a66b356b846ddd01038f` |
| `HaramLite_0.3.2_x64-setup.exe.sig` | `420` | `c85345a9440f277196099bf2d6a352e11a54b12faaf0dcafeaaf5472fa3c30c5` |
| `HaramLite_0.3.2_x64_en-US.msi.sig` | `420` | `6ef844aca631b7f7b48925915d98202078b0fcccc4bbb4b78a3b6ad9b192893a` |
| `latest.json` | `847` | `73c57f5106f475246c36cad487cceee5ac936ed9b6cfb1a42fa4105b418b2037` |
| `SHA256SUMS.txt` | `194` | `a31469b7f7a2948bf2c29034a61bcc6faa997b53ff7b9eec0c669305ce22dd8a` |
| `build-info.json` | `4,405` | `a1e4c24e5f25d9fb2ab90401ec9cacfb7e1e98f16e84abbb20899b03ce460fb7` |
| `sbom.cdx.json` | `422,238` | `7d91d58453f8ccf5d3529f6d5b6f040385502bf281f703e3290dcf96570efa50` |

---

## ١) أبرز ما أُنجز في `v0.3.2`

### ١-١ · ربط بوت تيليجرام السريع (Telegram Managed Bots)
- **الوسيط السحابي [`tg.haramlite.com`](https://tg.haramlite.com) (`worker/` Cloudflare Worker + D1):** استقبال `Update.managed_bot` وإتمام جلسات الاقتران الآمنة (`haramlite-tg-db`) مع تغطية اختبارية (`vitest run`: `11/11` و`tsc --noEmit` سليم)، وإبقاء خيار الإدخال اليدوي للتوكن في الواجهة.
- **تكامل التطبيق وأمان التوكن (`tg_managed.rs` · `telegram.rs` · `settings.rs` · `lib.rs`):** توليد رابط وQR داخل التطبيق مع عزل `nonce`/`secret` داخل Rust وإغلاق سباق إلغاء `pair_start` بعدّاد جيل، وحفظ `telegram_token` و`telegram_rotate_token` مشفَّرَين بـ DPAPI، وتدوير التوكن يدوياً وتلقائياً عند `401 Unauthorized`، وإصلاح سباق خروج خيط الاستطلاع (`clear_running_if_current`)، وتتبع `bot_id` في `BotIdentityState` لضبط صورة البوت واسمه وأوامره تلقائياً عند التبديل، وتحديث وثائق [`PRIVACY.md`](../PRIVACY.md) و[`PRIVACY.html`](PRIVACY.html) و[`TRANSPARENCY.html`](TRANSPARENCY.html) و[`THREAT-MODEL.md`](THREAT-MODEL.md).

### ١-٢ · تسريع بدء `yt-dlp` وتحديثه (`Single-Spawn` + `onedir`) وحارس البث الحيّ
- **إطلاق موحّد ورفض البث المباشر (`yt_dlp.rs`):** إلغاء نداء `fetch_meta` المسبق والانتقال إلى نداء وحيد يجمع البيانات والتنزيل (`--print before_dl:HARAMLITE_META:%(.{id,title})j` · `--no-simulate` · `--match-filter !is_live` · `--cache-dir` الموحّد)، مع تحليل صارم لخمسة نطاقات يوتيوب رسمية وعزل خانات الصوت وترقيتها ذرّياً (`promote_slot`)، ورفض البث المباشر المستمر برسالة عربية واضحة.
- **حزمة `yt-dlp_win.zip` (`2026.11.23` على `assets-v1`) ومحلّل ZIP المحصَّن (`zip_extract.rs` · `repair.rs` · `media.rs`):** فك الأرشيف بـ Rust خالص (`flate2` + `crc32fast`) من Central Directory مع دعم Data Descriptor والتحقّق من CRC-32 والحدود (`4096` مدخلاً · `128 MiB` للمدخل · `200 MiB` إجمالياً) ورفض `zip-slip` والروابط الرمزية وانفجارات الضغط والأسماء المحجوزة حتى مع مسافات قبل النقطة، والتبديل الذرّي عبر دليل أب مع `rollback` وإزالة `yt-dlp.exe` القديم وتفعيل التراجع إلى `paths::data_dir()` في تثبيت `perMachine` (مع إبقاء `yt-dlp.exe` على `assets-v1` لتوافق `0.3.1`).

### ١-٣ · السحابة والبنية والاختبارات
- **إصلاح `CodeQL Analyze (rust)` (`.github/workflows/codeql.yml`):** الانتقال إلى `build-mode: none` (مُختبَر على GitHub Run `46996508394` بفحص `45/45` ملف Rust).
- **إغلاق سباق اختبارات `slots.rs` (`bc60758`):** تمرير `registry_lock()` في اختبارات التسجيل المبكّر الستة لاستقرار التشغيل المتوازي في CI.

---

## ٢) التحقّق والحدود المعلَنة

- **ما قِيس على شجرة `0.3.2` ووسم `v0.3.2`:**
  - `pnpm rust:gates` على الشجرة النظيفة: **`602` اختبار Rust ناجح · `0` فاشل · `11` مُهمَل · `14/14` موضع `clippy` فريد · الجرد `602/602`** (`qa/rust-baselines.json`).
  - `pnpm test:web`: **`39` ملف اختبار · `473/473` ناجح** · `worker/` (`vitest run` **`11/11`** و`tsc --noEmit` سليم).
  - `pnpm ext:guard` و`pnpm ext:mutants`: **جميع فحوص ومُفسَدات الإضافة خضراء (`exit 0`)**.
  - `pnpm bridge:codes` (`44/0`) · `pnpm atomic:guard` (`17/17` + `--selfcheck`) · `pnpm settings:parity` (`29 = 29`) · `pnpm icons:guard` (`39` أيقونة · `12,136` B) · `pnpm separation:entry` (`6` مسموحة · `0` غير مسموح) · `node scripts/check-layout.cjs` (`30` صندوقاً عائماً عبر `6` حالات · `246/246` تبويباً) · `pnpm rust:mutants` (`3/3` اصطياد · `0` ثقوب).
  - `pnpm release:verify`: **`HaramLite.exe` `39,136,768` بايت (`37.3 MiB`) · `3` أعلام حيّة · نداء `yt-dlp` وحيد**، و`main.wxs` نظيف بـ `154` ملفاً (**صفر** دلّالات `ORT`/`DirectML`)، و`latest.json` الحيّ يعيد `version: "0.3.2"`.
  - `pnpm release:parity` (`5/5`) · `pnpm matrix:check` (`20` إلزامية · `3/3` متصفح) · `pnpm guards:selfcheck:all` (`37/37`) · `pnpm notices:fidelity` (`4 · 16 · 595 · 32 · 11`) · `pnpm site:check` · `pnpm site:latest-trust` · `pnpm doc:commands` · `cargo-deny check` أخضر بالأربعة.
  - **الاختبار الحيّ على ويندوز 11:** قياس `yt-dlp --version` (`1452ms` ← `816ms` بارداً / `450ms` دافئاً)، وأول تقدّم تنزيل عند `+1.5s` (تيليغرام) و`+2.3s` (مشاهدة المتصفح)، ونجاح اقتران Managed Bot الحيّ وتدوير التوكن ورفض البث المباشر `!is_live`.
- **ما لم يُقَس آلياً / مؤجَّل لما بعد `0.3.2`:**
  1. **التجربة الحية لترقية `0.3.1 -> 0.3.2` عبر المُحدِّث المباشر وعتاد متنوع:** تجربة ترقية المثبّت الحية وتجربة Firefox الميدانية وWindows 10 المستقل وSmartScreen وكروت غير NVIDIA ما زالت غير مقيسة على أجهزة متنوّعة.
  2. **المؤجَّل بوعي:** تعدّد حسابات تيليجرام في البوت (`0.3.3`+)، ودمج نموذج `tiger_music_dmlfix.onnx` (`0.4.0`).
