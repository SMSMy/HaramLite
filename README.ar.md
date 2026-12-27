<p align="center">
  <a href="https://haramlite.com/">
    <img src="IMG/haramless-app-icon.png" alt="HaramLite" width="128">
  </a>
</p>

<h1 align="center">HaramLite</h1>

<p align="center">
  <strong>إزالة الموسيقى من الفيديو والصوت بالذكاء الاصطناعي — محلياً 100% على جهازك</strong><br>
  لا رفع لأي ملف. لا سحابة. لا حسابات.
</p>

<p align="center">
  <em>«الموسيقى لا تليق بقلبٍ يريد الطمأنينة»</em>
</p>

<p align="center">
  <strong>العربية</strong> · <a href="README.md">English</a>
</p>

<p align="center">
  <a href="https://haramlite.com/"><img src="https://img.shields.io/badge/Website-haramlite.com-0F766E?style=for-the-badge" alt="Website — haramlite.com"></a>
  <a href="https://haramlite.com/#download"><img src="https://img.shields.io/badge/Download-Windows_x64-111827?style=for-the-badge" alt="Download — Windows x64"></a>
  <a href="https://github.com/SMSMy/HaramLite/releases/latest"><img src="https://img.shields.io/github/v/release/SMSMy/HaramLite?style=for-the-badge&label=Release" alt="Latest release"></a>
  <a href="https://chromewebstore.google.com/detail/kaijaffkolenjhfcbaepmjndheahhikg"><img src="https://img.shields.io/badge/Extension-Chrome_Web_Store-4285F4?style=for-the-badge" alt="Browser extension — Chrome Web Store"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-2F6F4E?style=for-the-badge" alt="MIT License"></a>
</p>

<p align="center">
  <a href="https://haramlite.com/">الموقع الرسمي</a> ·
  <a href="https://haramlite.com/#download">التحميل</a> ·
  <a href="https://chromewebstore.google.com/detail/kaijaffkolenjhfcbaepmjndheahhikg">إضافة المتصفح</a> ·
  <a href="https://haramlite.com/haramtube.html">تطبيق الأندرويد (HaramTube)</a> ·
  <a href="https://haramlite.com/PRIVACY.html">سياسة الخصوصية</a> ·
  <a href="https://github.com/SMSMy/HaramLite/releases/latest">الإصدارات</a>
</p>

<p align="center">
  <img src="IMG/0.3.3-AR.png" alt="واجهة HaramLite 0.3.3 بالعربية" width="840">
</p>

---

> **هذا المستودع هو الشيفرة المصدرية.**  
> للمستخدمين: كل شيء — التحميل، التثبيت، والإرشادات — على **[haramlite.com](https://haramlite.com/)**.

## ماذا يفعل؟

HaramLite تطبيق ويندوز يفصل الموسيقى عن الكلام **على جهازك** بنموذج ذكاء اصطناعي محلي (ONNX). لا يغادر الملف جهازك في أي خطوة.

| الوضع | النتيجة |
|---|---|
| **مقطع عادي** | يزيل الموسيقى ويبقي الكلام طبيعياً — مناسب للبودكاست والدروس والمقابلات. |
| **أغنية** | يعزل الصوت البشري، يحسّن الحضور، ويتخطّى فترات الصمت تلقائياً. |

**أيضاً:**

- لصق رابط يوتيوب أو غيره — التنزيل والمعالجة في خطوة واحدة
- سحب عدة ملفات دفعة واحدة، أو مجلد مراقبة يعالج كل ما يُضاف إليه
- إضافة متصفح: إرسال الرابط بنقرة، والمشاهدة بعد إزالة الموسيقى داخل الصفحة مع تخطي فترات الصمت
- روبوت تيليجرام اختياري مربوط بحسابك فقط (رمز اقتران من 6 أرقام)
- يعمل في صينية النظام، مع إشعار عند اكتمال المعالجة

التفاصيل والاستخدام: **[haramlite.com](https://haramlite.com/)**

## التحميل

**حمّل من الموقع الرسمي** — هناك المثبت الموصى به ونسخة MSI:

### [haramlite.com/#download](https://haramlite.com/#download)

| الملف | لمن؟ |
|---|---|
| `HaramLite_*_x64-setup.exe` | الجميع — يثبّت VC++ وأدوات المعالجة والنموذج تلقائياً |
| `HaramLite_*_x64_en-US.msi` | البيئات المُدارة (تثبيت صامت / GPO / MDM) |

النسخ الثنائية نفسها منشورة أيضاً في [GitHub Releases](https://github.com/SMSMy/HaramLite/releases/latest).

**التحقّق من سلامة ما نزّلت:** كل إصدار يُرفَق معه ملف [`SHA256SUMS.txt`](https://github.com/SMSMy/HaramLite/releases/latest/download/SHA256SUMS.txt) يحمل بصمة SHA-256 لكل ملف. للتأكد أن ما نزّلته لم يتغيّر بعد التنزيل:

```powershell
# يُطابق البصمة الظاهرة في SHA256SUMS.txt
Get-FileHash .\HaramLite_*_x64-setup.exe -Algorithm SHA256
```

> التوقيع الرقمي غير متوفّر بعد (يحتاج شهادة توقيع كود)، والبصمات هي وسيلة التحقّق المتاحة حالياً.

> التحديث الذاتي الموقَّع (`tauri_plugin_updater`، `active: true`، موثَّق بـ minisign عبر `latest.json`/`.sig`) مفعَّل للنسخ المثبَّتة: يفحص التطبيق كل 24 ساعة عند الإقلاع وينزّل التحديث ويثبّته عند تأكيدك (`downloadAndInstall`). أما النسخ المحمولة فتُحدَّث من الموقع أو صفحة إصدارات GitHub.  
> إن نُقص أي مكوّن (نموذج / أدوات) يظهر **معالج إصلاح ذاتي** يعيد تنزيله ويتحقق من بصمة SHA-256.

**المتطلبات:** Windows 10/11 (x64). لا شيء آخر — المثبت يتولى الباقي.  
**ويندوز فقط حتى 1.0** — لا نسخة لماك أو لينكس.  
للسرعة: كرت NVIDIA (CUDA) أو أي كرت DX12 (DirectML) يُستخدم تلقائياً عند تفعيله من الإعدادات.

## الاستخدام السريع

1. ثبّت التطبيق من [صفحة التحميل](https://haramlite.com/#download) وشغّله.
2. أفلت ملفاً (فيديو أو صوت) أو الصق رابطاً.
3. اختر الوضع: **أغنية** أو **مقطع عادي**، والناتج MP3 أو MP4.
4. اضغط المعالجة — النتيجة تُحفظ بجانب الملف الأصلي.

الواجهة عربية/إنجليزية من زر في الأعلى. زر الإغلاق يخفي البرنامج إلى صينية النظام؛ الإغلاق الكامل من قائمة الأيقونة.

## الخصوصية

كل خطوة — الفحص، الفصل، المؤثرات، والترميز — تتم **على جهازك**.

- لا رفع للملفات، لا حسابات، لا تحليلات، لا إعلانات
- الإنترنت اختياري: لتنزيل رابط طلبتَه، أو فحص التحديثات الموقَّعة للتطبيق (كل 24 ساعة عند الإقلاع عبر `latest.json`)، أو تحديث yt-dlp (كل 24 ساعة عند الإقلاع ويمكن تعطيله من الإعدادات ← الأدوات والمساعدة)، أو روبوت تيليجرام الاختياري إن فعّلته
- رمز البوت ومفتاح التدوير `telegram_rotate_token` و`api_hash` تُخزَّن مشفّرة بـ DPAPI داخل `%LOCALAPPDATA%`
- الربط التلقائي بالباركود لتيليجرام يمرّ بوسيط اختياري على `tg.haramlite.com` (Cloudflare Workers + D1)؛ أما إدخال توكن `@BotFather` يدوياً فيبقى بلا أي وسيط
- إضافة المتصفح لا ترسل أي طلب شبكة: تتحدث مع التطبيق المحلي عبر Native Messaging فقط

السياسة الكاملة: **[haramlite.com/PRIVACY.html](https://haramlite.com/PRIVACY.html)**

## إضافة المتصفح

إضافة مجانية لمتصفح كروم: إرسال الرابط إلى التطبيق بنقرة، والمشاهدة بعد إزالة الموسيقى **داخل الصفحة** مع تخطي فترات الصمت. الإضافة **لا ترسل أي طلب شبكة**: تتحدّث مع التطبيق على جهازك عبر Native Messaging فقط.

**إصدار الإضافة: 1.1.14** (في هذه الشجرة — مقيس من [`browser-extension/manifest.json`](browser-extension/manifest.json)، 2026-12-09؛ وقد يتأخر إدراج المتجر حتى ينشره المالك).

**تتطلّب تطبيق HaramLite لسطح المكتب** (ويندوز 10/11) — بدونه لا تعمل.

**[التثبيت من متجر كروم](https://chromewebstore.google.com/detail/kaijaffkolenjhfcbaepmjndheahhikg)** · صلاحياتها الأربع (`contextMenus` · `nativeMessaging` · `activeTab` · `storage`) ونطاق عملها (`youtube.com`) موثّقة في [`docs/STORE.md`](docs/STORE.md).

## HaramTube (تطبيق الأندرويد — الإطلاق الأولي)

**HaramTube** ([`haramtube/`](haramtube/)) هو تطبيق الهواتف (أندرويد) ضمن منظومة **HaramLite**، يتيح مشاهدة الفيديوهات وتحميلها مع إزالة الموسيقى محلياً على الجهاز دون رفع أي بيانات.

> **ملاحظات مهمّة حول الإطلاق الأولي:**
> - التطبيق لا يزال في **الإطلاق الأولي** (قيد التطوير والتحسين المستمر).
> - **تمت تجربته على أجهزة سامسونج فقط حتى الآن** (Galaxy S24 Ultra بمعالج Snapdragon)، ولم يُتحقق بعد من أدائه على باقي الشركات أو المعالجات.
> - **تفضيل السرعة على الجودة:** نظراً لمحدودية عتاد الهواتف، **فضّلنا في HaramTube السرعة والاستجابة الفورية على حساب أقصى جودة للعزل** — على عكس **برنامج الكمبيوتر HaramLite** الذي يجمع بين السرعة والجودة معاً.

لتفاصيل البناء المحلي ومكان وضع النماذج (المستثناة عبر `.gitignore`) راجع [`haramtube/README.md`](haramtube/README.md).

## للمطورين

البناء من المصدر موثّق في [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md).

**المكدس:** Tauri v2 · Rust · ONNX Runtime (UVR-MDX-NET-Voc_FT) · FFmpeg · yt-dlp · TypeScript / Vite · Tailwind CSS

```text
src/                 الواجهة
src-tauri/src/       خط المعالجة (GUI + CLI)
browser-extension/   إضافة MV3 — جسر محلي بلا تتبع
haramtube/           تطبيق أندرويد للهواتف (الإطلاق الأولي — إزالة الموسيقى محلياً)
docs/                دليل المساهمة
```

مشاكل أو اقتراحات: [GitHub Issues](https://github.com/SMSMy/HaramLite/issues/new) — أو من داخل التطبيق: الإعدادات ← **الإبلاغ عن مشكلة**.

## الرخصة

[MIT](LICENSE) © 2026 HaramLite Contributors

إشعارات الطرف الثالث — رخص كل ما يُوزَّع مع البرنامج ومصادره وإسناداته (FFmpeg · نموذج الفصل · yt-dlp · ONNX Runtime · الخطوط · مكتبات Rust): [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).

المشروع مستقل وغير مرتبط بجوجل أو يوتيوب. المستخدم مسؤول عن احترام حقوق المحتوى الذي يعالجه.

---

<p align="center">
  <a href="https://haramlite.com/"><strong>haramlite.com</strong></a>
</p>

---

## English

الوثيقة الرسمية لهذا المستودع هي **[README.md](README.md)** — وهي **بالإنجليزية**، ويعرضها
GitHub في الصفحة الأولى. وهذا الملف هو **النسخة العربية** منها، بنبرة العلامة كما هي.
