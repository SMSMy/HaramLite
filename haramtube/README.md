# HaramTube (Android)

<p align="center">
  <img src="../IMG/haramtube-icon.png" alt="HaramTube" width="96">
</p>

> *«الموسيقى لا تليق بقلبٍ يريد الطمأنينة.»*  
> *“Music does not suit a heart that seeks tranquility.”*

**HaramTube** هو تطبيق الأندرويد المرافق لمنظومة **HaramLite** (`com.haramlite.haramtube`)؛ يتيح تشغيل ومشاهدة وتحميل فيديوهات يوتيوب مع إزالة الموسيقى محلياً على الجهاز عبر محرك `audioengine` (LiteRT + Qualcomm QNN HTP).

<p align="center">
  <img src="../IMG/haramtube-player.png" alt="مشغّل HaramTube ومفتاح عزل الموسيقى" width="220">
  &nbsp;
  <img src="../IMG/haramtube-home.png" alt="واجهة HaramTube العربية" width="220">
  &nbsp;
  <img src="../IMG/haramtube-settings.png" alt="إعدادات HaramTube المعرّبة" width="220">
</p>

---

## حالة الإطلاق والتوافق (مهم)

- **الإطلاق الأولي:** التطبيق لا يزال في مرحلة **الإطلاق الأولي** (Early / Initial Release).
- **أجهزة الاختبار:** **تمت تجربته على أجهزة سامسونج فقط حتى الآن** (Galaxy S24 Ultra / Snapdragon)، ولم يُختبر بعد على هواتف الشركات الأخرى أو المعالجات غير المدعومة بـ QNN HTP.
- **السرعة مقابل الجودة:** نظراً لمحدودية العتاد والذاكرة في الهواتف مقارنةً بالكمبيوتر، **فضّلنا في هذه النسخة السرعة وزمن الاستجابة الفوري على الجودة القصوى للعزل** — على عكس **نسخة الكمبيوتر HaramLite** التي تجمع بين السرعة والجودة العالية معاً.

### Release Status & Compatibility (English)

- **Initial release:** HaramTube is currently in its **early/initial release** stage.
- **Tested devices:** **Tested on Samsung devices only so far** (Snapdragon / Galaxy S24 Ultra). Other vendors and non-Snapdragon chipsets are not yet verified.
- **Speed vs. quality trade-off:** Due to mobile hardware constraints, **speed and real-time responsiveness are prioritized over maximum separation quality** here — unlike the **HaramLite desktop app**, which combines both speed and high quality.

---

## البناء من المصدر (Building from Source)

### 1. تهيئة الوحدات الفرعية (Submodules)

```bash
git submodule update --init --recursive
```

### 2. وضع نماذج العزل محلياً (Gitignored Models)

ملفات النماذج وسياقات QNN مستثناة من Git عبر `.gitignore` ولا تُرفع إلى المستودع. قبل البناء محلياً، ضع ملف النموذج (وسياقات QNN الجاهزة اختيارياً) في المسار:

```text
haramtube/smarttubetv/local-audio/
├── mss_v0.23.0_VMWO_2_fp32.tflite
└── qnn-contexts/
    └── <device_codename>/...
```

### 3. مفتاح التوقيع المحلي لإصدار Release (Gitignored Keystore)

لبناء نسخة Release موقّعة، أنشئ ملف `haramtube/keystore.properties` (مستثنى من Git):

```properties
storeFile=../haramtube-release.jks
storePassword=YOUR_STORE_PASSWORD
keyAlias=haramtube
keyPassword=YOUR_KEY_PASSWORD
```

### 4. أوامر البناء والاختبار

```powershell
cd haramtube
.\gradlew.bat :common:testDebugUnitTest :audioengine:testDebugUnitTest :smarttubetv:testStmobileDebugUnitTest
.\gradlew.bat :smarttubetv:assembleStmobileRelease
```

تُنتَج حزم الإصدار في:
`haramtube/smarttubetv/build/outputs/renamed_apks/stmobileRelease/`

---

## الرخصة والإسناد (License & Attribution)

يعتمد التطبيق على مشروع NewTube / SmartTube المفتوح المصدر (MIT / GPL لمكونات الطرف الثالث). راجع [`LICENSE`](LICENSE) و[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
