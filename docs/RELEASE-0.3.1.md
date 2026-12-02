# HaramLite 0.3.1

> **حالة هذه الوثيقة: منشورة.** الإصدار **`v0.3.1` منشور عامّاً على GitHub بتاريخ
> `2026-12-02T21:26:56Z`** على [`releases/tag/v0.3.1`](https://github.com/SMSMy/HaramLite/releases/tag/v0.3.1)
> بالوسم المنسّب إلى الالتزام **`56dc3ebadf3fd51cb6b59b7bab0a52b562b4ae25`** (`56dc3eb` · الفرع `3.1`).
> كل بصمة SHA-256 أدناه مطابَقة ثلاثيّاً بين مخرجات البناء المحلي في `dist/release-metadata/build-info.json`،
> وبصمات واجهة GitHub Releases API (`gh release view v0.3.1`)، وملف البصمات المرفق (`SHA256SUMS.txt`).

---

## بطاقة الإصدار والبيئة المقيسة

| البند | القيمة المقيسة |
|---|---|
| **إصدار التطبيق** | **`0.3.1`** — موحَّد في `package.json` · `src-tauri/tauri.conf.json` · `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock` (`pnpm versions:check`) |
| **إصدار الإضافة** | **`1.1.12`** — دورة مستقلة في `browser-extension/manifest.json` (`337,421` بايت Chrome · `337,500` بايت Firefox) |
| **الوسم والالتزام** | `v0.3.1` ⇐ `56dc3ebadf3fd51cb6b59b7bab0a52b562b4ae25` (`built_at_utc: 2026-12-02T20:03:17.691Z`) |
| **بيئة البناء** | `rustc 1.95.0 (59807616e 2026-04-14)` · `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` · `Node v25.9.0` · `Tauri 2.11.5` (`tauri-cli 2.11.4`) · `win32-x64` |
| **بيان المكوّنات (SBOM)** | `807` مكوّناً (`594` Rust/Cargo · `213` Node · تغطية الرخص: `594` cargo · `138` node · بصمة المكوّنات `cc559608781932618e9379981bde256767950b9aaa32814ad071085d5dd7f9cb`) |
| **بوّابة السحابة** | `Quality gate` رقم `46959175569` على الالتزام `56dc3eb` — `completed/success` (`24m4s`) |

### الأصول المنشورة والتحقّق الثلاثي (`v0.3.1`)

| الملف | المقاس (بايت) | `SHA-256` (محلي = GitHub API = `SHA256SUMS.txt`) |
|---|---|---|
| `HaramLite_0.3.1_x64-setup.exe` | `195,764,761` (`186.7 MB`) | `a853eb746672bf2e17d6ff55a08d0ded843d65e5187ce9b640253d839ff42052` |
| `HaramLite_0.3.1_x64_en-US.msi` | `228,954,112` (`218.3 MB`) | `fe4bc1a3ebb5dc178010c3518bdd62e989986d77321194844dc7414110216f88` |
| `HaramLite_0.3.1_x64-setup.exe.sig` | `420` | `d007c5dee044e74d9851c4328fa3fe61e4fb31ff0ba26ddcc3c33e946c9dd498` |
| `HaramLite_0.3.1_x64_en-US.msi.sig` | `420` | `86dbd38547dee425ae2629a28f8e390da309c6164e68777904a25fc12e5446a1` |
| `latest.json` | `921` | `9543b70926f078b3cd39c7ad64344e1fce2d9518d1f0e47ee11ffdb83dba6965` |
| `SHA256SUMS.txt` | `192` | `11a2b98c57214fdff27e11426218412e68ccbbcfa915acb90f3b42a0030e0103` |
| `build-info.json` | `3,565` | `51435cddd5b20d9422344971b1866a494f7802283790b9d15f0aafff2df5108e` |
| `sbom.cdx.json` | `421,734` | `d733d3b55747cf0139f9f5549ad3361e66d73c42f6eb304645f7c60dfdb526e1` |

---

## ١) أبرز ما أُنجز في `v0.3.1`

### ١-١ · التحديث المباشر داخل التطبيق وإشعار الخلفية (`is_portable()`)
- **إعادة تفعيل المُحدِّث الموقَّع (`tauri-plugin-updater`):** قراءة `latest.json` من نشرة GitHub كمرجع أول مع تراجع إلى `releases/latest` ومنع تكرار الإشعار لنفس الإصدار (`notified_version`)، وعرض بند ديناميكي في قائمة صينية النظام (`tray.rs`) محفوظ عند تبديل اللغة (`refresh_lang`) مع إشعار نظام ويندوز (`tauri-plugin-notification`) عند التشغيل في الخلفية.
- **حماية الترقية والنسخة المحمولة:** تنظيف علامات التوقف عبر `prepare_for_update` قبل `downloadAndInstall`، وحصر كتابة بدء التشغيل في `NSIS_HOOK_POSTINSTALL` بشرط `$UpdateMode <> 1` حتى لا يُعاد تشغيل اختيار أوقفه المستخدم، مع تمييز النسخة المحمولة (`is_portable()` في `src-tauri/src/paths.rs` و`isPortableCopy()` في `src/aboutUpdate.ts`) لتوجيهها نحو صفحة الإصدارات مباشرة.
- **تدوير مفتاح التوقيع وإغلاق ثغرات `zip 4.6.1`:** تدوير المفتاح الخاص خارج المستودع وسحابة المزامنة، وتعطيل ميزة `zip` غير المستعملة على ويندوز في `tauri-plugin-updater` لإغلاق 6 ثغرات `RUSTSEC-2026-0367/0368/0369/0429/0545/0548` تحت `cargo-deny`.

### ١-٢ · توافق Firefox ومشغّل يوتيوب (`1.1.12`)
- **فصل Native Messaging (`bridge.rs` · `main.rs` · `hooks.nsh`):** مانيفست مستقل لـ Firefox (`com.harammute.haramlite.firefox.json` بـ`allowed_extensions` فقط) ومانيفست لـ Chromium (`com.harammute.haramlite.json` بـ`allowed_origins` فقط)، وإصلاح قراءة `argv[2]` في `--native-host` وشفاء الترقية والتنظيف في `ensure_registered`/`is_registered`/`HL_ISOLATE_AND_KILL`، وسكربت `pnpm ext:dev:firefox` (`dist-ext/firefox/`) وحزمة Firefox ZIP.
- **توافق البروتوكول (`protocol_version: 2`):** إرجاع رقم البروتوكول وإصدار التطبيق في `ping`/`status` مع بطاقة تنبيه في المنبثق وتوست غير متكرر على الصفحة عند عمل الإضافة مع إصدار أقدم، وتصفير `OUTDATED_VIEW = null` عند الانقطاع.
- **إصلاح توقف مشغّل يوتيوب كل ~3 دقائق (`ClipChunkDeck`):** فك قفل `slotB` داخل أول إيماءة مستخدم بملف WAV صامت، وتصحيح `get paused()` مع حارس التبديل `switching`، والتنبيه التلقائي عند تأخّر المقطع `nextK` وإزالة كتم أخطاء التشغيل.

### ١-٣ · الافتراضيات وتجربة البدء والروابط
- **الجسر وبدء التشغيل التلقائي:** التفعيل التلقائي الأول للجسر وبدء التشغيل داخل `setup()` (للمثبّتة فقط) مع إزالة استدعاء `enableAutostartOnce` المكرّر، وإضافة بانر تثبيت الإضافة نحو `https://haramlite.com/bridge.html`.
- **هوية بوت تيليجرام والروابط:** جعل `telegram_bot_identity` مفعّلة افتراضياً للربط الجديد مع حماية البوتات القائمة عند الترقية وإظهارها كنية قبل الربط، وتصحيح رابط «HaramMute — الملهم الأول» إلى `https://haram-mute.com`.

---

## ٢) التحقّق والحدود المعلَنة

- **ما قِيس على شجرة `0.3.1`:**
  - `pnpm rust:gates`: **`575` اختبار Rust ناجح · `0` فاشل · `11` مُهمَل · `14/14` موضع `clippy` فريد · الجرد `575/575` (`0` غائب)** (`qa/rust-baselines.json`).
  - `pnpm test:web`: **`38` ملف اختبار · `467/467` ناجح**.
  - `pnpm ext:guard` و`pnpm ext:mutants`: **كل حراس المزود والتعريب والسلوك والمشغّل (ومُفسَدات المحتوى والخلفية والتعريب) خضراء (`exit 0`)**.
  - `pnpm bridge:codes` (`44/0`) · `pnpm atomic:guard` (`13/13`) · `pnpm settings:parity` (`26 = 26`) · `pnpm separation:entry` (`6` مواضع مسموحة · `0` غير مسموح) · `node scripts/check-layout.cjs` (`30` صندوقاً عائماً عبر `6` حالات · `246/246` تبويباً) · `pnpm rust:mutants` (`3/3` اصطياد · `0` ثقوب).
  - `pnpm release:verify` (`HaramLite.exe` `38,757,376` بايت · `3` أعلام حيّة) · `pnpm release:parity` (`5/5` أدوار) · `pnpm matrix:check` (`20` إلزامية مملوءة · `3/3` صفوف متصفح) · `pnpm guards:selfcheck:all` (`37/37` فحص ذاتي) · `pnpm notices:fidelity` (`4 · 16 · 594 · 32 · 11`) · `pnpm site:check` · `pnpm site:latest-trust` · `pnpm doc:commands` · `cargo-deny check` أخضر بالأربعة.
- **ما لم يُقَس آلياً / مؤجَّل لما بعد `0.3.1`:**
  1. **التجربة الحية للمثبّت والترقية المباشرة عبر `latest.json` على جهاز المالك وعتاد متنوع:** التحقّق البشري النهائي من تثبيت/ترقية `v0.3.0 -> v0.3.1` وتجربة متصفح Firefox الحيّة لم يُسجَّلا آلياً في CI.
  2. **المؤجَّل إلى `0.3.2` ([`docs/PLAN-3.1.md`](PLAN-3.1.md)):** تسريع بدء `yt-dlp` (`Single-Spawn` مع `--cache-dir` + حزمة `yt-dlp_win.zip` `onedir`)، ودعم Telegram Managed Bots، ودمج نموذج `tiger_music_dmlfix.onnx`.
