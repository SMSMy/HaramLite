  /* ── filtered watching (no video jumping) ──────────────────────── */
  // The finished pipeline left page-audio on the desktop; the page fetches
  // it ONCE (bounded slices, size-verified — file DELIVERY, never live or
  // chunked streaming) into an <audio> element synced to the page <video>.
  // Rate pinned at 1x on both sides (+ player API guard). Muted gaps hold
  // the audio with edge-snapped resume; the drift backstop never forces a
  // sync while stopped. Restore is total.

  function hexToBytes(hex) {
    const n = hex.length / 2;
    const out = new Uint8Array(n);
    for (let i = 0; i < n; i++) out[i] = parseInt(hex.substr(i * 2, 2), 16);
    return out;
  }

  // Full-timeline seconds → cut-timeline seconds through kept ranges.
  function mapFullToCut(t, kept) {
    if (!kept || !kept.length) return t;
    let acc = 0;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t <= a) break;
      acc += Math.min(t, b) - a;
    }
    return acc;
  }

  // Full-timeline seconds → target audio.currentTime for any watch route:
  //   • ClipChunkDeck (`inc.mapTime`): delegates to chunk-local mapping.
  //   • First-run units (`inc.seekServe` without `mapTime`): full-timeline unit anchors.
  //   • Finished full/MSE audio (`inc == null` or `mode: 'mse'`): maps through `kept`.
  function resolveAudioPos(tFull, kept, inc) {
    if (inc && typeof inc.mapTime === 'function') return inc.mapTime(tFull);
    if (inc && inc.seekServe) return tFull;
    return mapFullToCut(tFull, kept);
  }

  // True while the position sits inside a muted gap (kept-ranges known).
  function isGap(t, kept) {
    if (!kept || !kept.length) return false;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t >= a && t < b) return false;
    }
    return true;
  }

  // Where the page video must jump: inside a kept range it stays put, inside a
  // removed stretch (music-only — the silence muting the music leaves behind)
  // it jumps to the next kept start, past the last range it stays. Jumping the
  // PICTURE is what makes the skip real: the filtered audio has the stretch
  // cut out of it, so mapping the audio alone just loops the seam.
  function skipVideoGaps(t, kept) {
    if (!kept || !kept.length) return t;
    for (const pair of kept) {
      const a = Number(pair[0]);
      const b = Number(pair[1]);
      if (!(b > a)) continue;
      if (t >= a && t < b) return t;
      if (t < a) return a;
    }
    return t;
  }

// The boundary where the picture must jump next: the end of the kept range
// containing t, provided a removed stretch follows it. null when there is
// nothing to jump (inside a gap already, after the last range, or contiguous
// ranges). Pure, so scripts/check-extension-sync.cjs can extract and test it.
function nextGapStart(t, kept) {
  if (!kept || !kept.length) return null;
  for (let i = 0; i < kept.length; i++) {
    const a = Number(kept[i][0]);
    const b = Number(kept[i][1]);
    if (!(b > a)) continue;
    if (t < a) return a;                 // t sits in the stretch before this range
    if (t >= a && t < b) {
      const nxt = kept[i + 1];
      if (!nxt) return null;
      const na = Number(nxt[0]);
      return na > b ? b : null;          // a removed stretch follows this range
    }
  }
  return null;
}

// إحصاء فجوات الخريطة. أسقطه إصدار المراجعة فأُعيد: يقيس (أ) مجموع المحفوظ مقابل
// مدة الصوت المُسلَّم (فرضية الانزياح الثابت)، (ب) أصغر فجوة وأكبر فجوة وعدد ما
// دون نصف ثانية — والحدّ الفعلي من مسار Rust: min_silence 800ms − 2×keep 150ms.
// وأُضيف قياسان لضبط عتبات خطة «المشاهدة الأسلس» (نطاق 0.5–8s وحيث المقطع السابق
// طويل): hist مدرّج أطوال الفجوات، و before أدنى ووسيط طول المقطع المحفوظ السابق
// للفجوة — حساب خالص فوق kept، لا سلوك ولا مؤقّت ولا مستمع.
function gapStats(kept, jumpThreshold) {
  const out = {
    keptSum: 0, gaps: 0, smallGaps: 0, smallSeconds: 0, largestGap: 0, smallestGap: 0,
    // عدد الفجوات في خمس نطاقات بالثواني: 0.5–1 ثم 1–2 ثم 2–4 ثم 4–8 ثم 8 فأكثر.
    // وما دون نصف ثانية لا نطاق له هنا — يُقرأ من smallGaps/smallSeconds أعلاه.
    hist: [0, 0, 0, 0, 0],
    // طول المقطع المحفوظ السابق لكل فجوة: أدناه (min) ووسيطه (median) بالثواني.
    before: { min: 0, median: 0 },
  };
  if (!kept || !kept.length) return out;
  const befores = [];
  let prevEnd = 0;
  let prevLen = 0;                        // طول المقطع المحفوظ السابق، لا موضعه
  for (const pair of kept) {
    const a = Number(pair[0]);
    const b = Number(pair[1]);
    if (!(b > a)) continue;
    out.keptSum += b - a;
    if (a > prevEnd) {
      const g = a - prevEnd;
      out.gaps++;
      if (g > out.largestGap) out.largestGap = g;
      if (!out.smallestGap || g < out.smallestGap) out.smallestGap = g;
      if (g <= jumpThreshold) { out.smallGaps++; out.smallSeconds += g; }
      if (g >= 0.5) {
        if (g < 1) out.hist[0]++;
        else if (g < 2) out.hist[1]++;
        else if (g < 4) out.hist[2]++;
        else if (g < 8) out.hist[3]++;
        else out.hist[4]++;
      }
      // الفجوة الأولى — أي قبل أول مقطع محفوظ — لا مقطع سابق لها يُقاس، فتُهمَل
      // هنا وحدها: إدخال صفر مُصطنع كان سيسحب الأدنى والوسيط إلى الصفر.
      if (prevLen > 0) befores.push(prevLen);
    }
    prevEnd = b;
    prevLen = b - a;
  }
  if (befores.length) {
    befores.sort((x, y) => x - y);
    const mid = befores.length >> 1;
    out.before.min = befores[0];
    out.before.median = (befores.length % 2) ? befores[mid] : (befores[mid - 1] + befores[mid]) / 2;
  }
  return out;
}

// ── خطة «المشاهدة الأسلس» §٣-٤ (docs/EXT-SMOOTH-PLAN.md): دالة قرار نقية لكل فجوة ──
// الخطوة ٤: **موصولة الآن**. تُنادى من pacePlan — النداء الوحيد في هذا الملف — وpacePlan
// يناديه ماسح الفجوات `armGapJump` عند التسليح و`gapTick` عند الدخول داخل فجوة أصلاً،
// والقرار يُخزَّن في w.pace (`{ boundary, landing, rate }` للتسريع أو null للقطع) ويُنفَّذ
// في وضع التسريع أدناه. العتبات **لا تُقرأ** إلا من pacePlan.
// العتبات: `rate` = ٣× **قرار المالك رقم ٣** («*3 وقد تزيد لاحقا او تنقص حسب التجربه»)،
// والبقية **ابتدائية تُضبط بالتجربة** («نجرب الى ان نصل المناسب») — ولا يُقال عن رقم
// إنه «مقيس» قبل قياسه فعلاً على مقاطع حقيقية (§٣ سياسة الضبط).
const PACE_CFG = {
  cutBelow: 0.6,     // أقصر من ذلك: قفزة غير محسوسة، والتسريع لا يوفّر شيئاً يُذكر
  isolated: 20,      // ما قبلها وما بعدها بهذا الطول ⇒ قفزة واحدة نظيفة وتوفير أقصى
  maxSpeedGap: 6,    // تسريع 6s عند 3× = ثانيتان مشاهدة؛ الأطول منها ⇒ اقطع
  targetDwell: 1.0,  // زمن المشاهدة المستهدف لفجوة تُسرَّع (ثوان)
  rate: 3.0,         // سقف التسريع — قرار المالك (٣×) لا ابتدائي
  maxDwell: 1.5,     // شبكة أمان: إن تجاوز التسريع هذا الزمن ⇒ اقطع
};

// قرار فجوة واحدة من الخريطة وحدها: نقية، بلا حالة وبلا `video`/`audio`، وكل عتباتها
// من `cfg` وحدها (لا مرجع إلى ثوابت الجدول داخلها) ⇒ يستخرجها الحارس ويختبرها معزولة
// بلا متصفّح. تُنادى من pacePlan وحدها (الخطوة ٤)، والقرار يُخزَّن في w.pace.
// **عقد النداء كما في §٣**: يُمرَّر كائن الفجوة `{ gap, keptBefore, keptAfter }` ثم `cfg`.
// والتفكيك **داخل الجسم** لا في الوسائط، ليبقى أول قوس في نصّ الدالة قوسَ متنها
// فتستخرجها آلية الحارس القائمة (extractBlock) كما تُستخرج بقية الدوال النقية — بلا
// أي تغيير في الآلية (وسائط مفكَّكة تُخرج قوس الوسائط فيسقط بناء الحارس بـSyntaxError).
//   gap        : طول الفجوة بالثواني
//   keptBefore : طول المقطع المحفوظ الذي سبقها (منذ نهاية الفجوة السابقة)
//   keptAfter  : طول المقطع المحفوظ الذي يليها
function planGap(input, cfg) {
  const { gap, keptBefore, keptAfter } = input;
  // ١) فجوة قصيرة جداً: قفزة غير محسوسة، والتسريع لا يوفّر شيئاً يُذكر.
  if (gap < cfg.cutBelow) return { mode: 'cut', reason: 'tiny' };
  // ٢) فجوة معزولة: ما قبلها وما بعدها طويلان ⇒ قفزة واحدة نظيفة وتوفير أقصى.
  if (keptBefore >= cfg.isolated && keptAfter >= cfg.isolated) return { mode: 'cut', reason: 'isolated' };
  // ٣) فجوة طويلة: تسريعها يعني مشاهدة تسريع طويل ⇒ القطع أرحم.
  if (gap > cfg.maxSpeedGap) return { mode: 'cut', reason: 'long' };
  // ٤) وإلا: تسريع بمعدّل ثابت، مع سقف زمن مشاهدة.
  const rate = Math.min(cfg.rate, Math.max(1.2, gap / cfg.targetDwell));
  if (gap / rate > cfg.maxDwell) return { mode: 'cut', reason: 'dwell' };
  return { mode: 'speed', rate: +rate.toFixed(2) };
}

// طول المقطع المحفوظ الذي يحيط فجوة: الذي يسبقها (ينتهي عند بدايتها) والذي يليها
// (يبدأ عند نهايتها) — من الخريطة وحدها، نقية تماماً: بلا حالة وبلا `video`/`audio`
// وبلا أي مرجع خارجي ⇒ يستخرجها الحارس ويشغّلها في رمل معزول بلا متصفّح.
// والعقد **موضعيّ لا مفكَّك** (`(kept, gapStart, gapEnd)`) ليبقى أول قوس في نصّها قوسَ
// متنها فتستخرجها آلية extractBlock القائمة كما تُستخرج بقية الدوال النقية — وتفكيك
// الوسائط يجعل أول قوس قوسَ الوسائط فيسقط بناء الحارس كله بـSyntaxError (قيس ذلك).
//   kept     : الخريطة (أزواج [بداية, نهاية] بالثواني على الخط الزمني الكامل)
//   gapStart : بداية الفجوة (نهاية المقطع المحفوظ السابق لها)
//   gapEnd   : نهاية الفجوة (بداية المقطع المحفوظ التالي لها)
// تُرجع { before, after } بالثواني، وصفراً عن الجانب الذي لا مقطع له.
function keptStretchAround(kept, gapStart, gapEnd) {
  const out = { before: 0, after: 0 };
  if (!kept || !kept.length) return out;
  for (const pair of kept) {
    const a = Number(pair[0]);
    const b = Number(pair[1]);
    if (!(b > a)) continue;
    if (b <= gapStart) { out.before = b - a; continue; }
    if (a >= gapEnd) { out.after = b - a; break; }
  }
  return out;
}

  function pageVideo() {
    return document.querySelector('#movie_player video') || document.querySelector('video');
  }

  function pinPlayerRate() {
    try {
      const mp = document.getElementById('movie_player');
      if (mp && typeof mp.setPlaybackRate === 'function') mp.setPlaybackRate(1);
    } catch { /* gone */ }
  }

