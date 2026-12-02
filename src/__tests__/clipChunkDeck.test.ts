/* ── بند ٣ (0.3.1) · سلوك ClipChunkDeck عبر المقاطع ─────────────────────────
 * يختبر الدالة الحقيقية `createClipChunkDeck` المستخرجة من `content.js`:
 *   ١) فك قفل `slotB` أثناء أول `audioDeck.play()` عبر ملف WAV صامت `data:`.
 *   ٢) انتقال سلس `chunk 0 → chunk 1 → chunk 2` دون `NotAllowedError`.
 *   ٣) `get paused()` يعكس `activeSlot.paused` الحقيقي عند `!switching`.
 *   ٤) تأخر `chunk k+1` لحظة `ended`: يُطلق `seekCb` فوراً للتوقيف المؤقت،
 *      ثم يستأنف تلقائياً ويفعل المقطع عند وصوله.
 *   ٥) `recoverPlayback()` يعيد تشغيل `activeSlot` إذا توقف خطأً.
 */
import { describe, expect, it } from 'vitest';
import contentJs from '../../browser-extension/content.js?raw';

function extractBlock(text: string, opener: string): string {
  const i = text.indexOf(opener);
  if (i < 0) throw new Error(`missing ${opener}`);
  const start = text.indexOf('{', i);
  let depth = 0;
  for (let j = start; j < text.length; j++) {
    if (text[j] === '{') depth++;
    else if (text[j] === '}') {
      depth--;
      if (depth === 0) return text.slice(i, j + 1);
    }
  }
  throw new Error(`unclosed ${opener}`);
}

type FakeAudioInstance = {
  preload: string;
  src: string;
  currentTime: number;
  duration: number;
  paused: boolean;
  ended: boolean;
  muted: boolean;
  volume: number;
  playbackRate: number;
  unlocked: boolean;
  playCalls: number;
  pauseCalls: number;
  play: () => Promise<void>;
  pause: () => void;
  addEventListener: (ev: string, fn: () => void) => void;
  emit: (ev: string) => void;
};

function buildHarness(opts?: {
  chunksSeq?: Array<Array<{ k: number; fullStart: number; fullEnd: number; cutDur: number; chunkKept: number[][] }>>;
  delayedChunkK?: number;
  runDoneAtLast?: boolean;
  blockSlotBPlay?: boolean;
}) {
  const createdSlots: FakeAudioInstance[] = [];
  const fetchCalls: number[] = [];
  let gestureActive = true;

  class FakeAudio implements FakeAudioInstance {
    preload = '';
    src = '';
    currentTime = 0;
    duration = 182;
    paused = true;
    ended = false;
    muted = false;
    volume = 1;
    playbackRate = 1;
    unlocked = false;
    playCalls = 0;
    pauseCalls = 0;
    private slotIdx = createdSlots.length;
    private evs: Record<string, Array<() => void>> = {};

    constructor() {
      createdSlots.push(this);
    }

    addEventListener(ev: string, fn: () => void) {
      if (!this.evs[ev]) this.evs[ev] = [];
      this.evs[ev].push(fn);
    }

    emit(ev: string) {
      if (ev === 'ended') { this.ended = true; this.paused = true; }
      for (const fn of this.evs[ev] || []) fn();
    }

    play() {
      this.playCalls += 1;
      if (gestureActive && !(opts?.blockSlotBPlay && this.slotIdx === 1)) {
        this.unlocked = true;
      }
      if (!this.src) return Promise.reject(Object.assign(new Error('no src'), { name: 'NotSupportedError' }));
      if (!this.unlocked) return Promise.reject(Object.assign(new Error('autoplay blocked'), { name: 'NotAllowedError' }));
      this.ended = false;
      this.paused = false;
      return Promise.resolve();
    }

    pause() {
      this.pauseCalls += 1;
      this.paused = true;
    }
  }

  let pollIdx = 0;
  const seq = opts?.chunksSeq || [[
    { k: 0, fullStart: 0, fullEnd: 182.07, cutDur: 182.07, chunkKept: [[0, 182.07]] },
    { k: 1, fullStart: 182.07, fullEnd: 364.14, cutDur: 182.07, chunkKept: [[182.07, 364.14]] },
    { k: 2, fullStart: 364.14, fullEnd: 546.21, cutDur: 182.07, chunkKept: [[364.14, 546.21]] },
  ]];

  let resolveDelayedChunk: ((bytes: Uint8Array) => void) | null = null;
  const logs: string[] = [];

  const helpers = [
    'mapFullToCut',
    'chunkIndexForTime',
    'chunkPrioritySegment',
    'evictChunkCacheKeys',
    'clipChunkMapTime',
    'clipDeckActiveKept',
    'bufferedCovers',
  ].map((fn) => extractBlock(contentJs, `function ${fn}(`)).join('\n');

  const deckSrc = extractBlock(contentJs, 'function createClipChunkDeck(');

  const factory = new Function(
    'Audio',
    'Blob',
    'URL',
    'STREAM_CHUNK_SECS',
    'FETCH_LIMITS',
    'sleepMs',
    'clipChunksList',
    'collectClipChunk',
    'hlLog',
    't',
    'fill',
    'native',
    `${helpers}\nconst CLIP_CACHE_MAX = 4;\nconst AUTO_PRIO_DEBOUNCE_MS = 400;\n${deckSrc}\nreturn { createClipChunkDeck, bufferedCovers };`,
  );

  const built = factory(
    FakeAudio,
    class FakeBlob { constructor(public parts: unknown[]) {} },
    {
      createObjectURL: (() => { let id = 0; return () => `blob:chunk-${++id}`; })(),
      revokeObjectURL: () => {},
    },
    182.07,
    { ms: 5, polls: 10 },
    (ms: number) => new Promise((r) => setTimeout(r, ms)),
    async () => {
      const idx = Math.min(pollIdx++, seq.length - 1);
      const runDone = opts?.runDoneAtLast === false ? false : (idx === seq.length - 1);
      return { chunks: seq[idx], runDone };
    },
    (k: number) => {
      fetchCalls.push(k);
      if (opts?.delayedChunkK === k) {
        return new Promise<Uint8Array>((res) => { resolveDelayedChunk = res; });
      }
      return Promise.resolve(new Uint8Array([k, 1, 2, 3]));
    },
    (msg: string) => { logs.push(msg); },
    (k: string) => k,
    (s: string, vars: Record<string, unknown>) => s.replace(/\{(\w+)\}/g, (_, k) => String(vars[k] ?? '')),
    async () => ({}),
  );

  const vidEl = { currentTime: 0 };
  const deck = built.createClipChunkDeck(vidEl, () => {}, () => 600, []);
  return {
    deck,
    bufferedCovers: built.bufferedCovers as (b: unknown, t: number) => boolean,
    createdSlots,
    fetchCalls,
    logs,
    setGesture: (v: boolean) => { gestureActive = v; },
    resolveDelayed: () => resolveDelayedChunk?.(new Uint8Array([9, 9])),
  };
}

const flush = () => new Promise((r) => setTimeout(r, 20));

describe('بند ٣ · ClipChunkDeck انتقال المقاطع وفك القفل', () => {
  it('يفك قفل slotB داخل أول play() ويكمل chunk 0 → 1 → 2 خارج إيماءة المستخدم', async () => {
    const h = buildHarness();
    await h.deck.ready;
    expect(h.createdSlots.length).toBe(2);
    const [slotA, slotB] = h.createdSlots;

    // أول تشغيل ضمن إيماءة المستخدم يفتح slotA وslotB معاً
    await h.deck.audioDeck.play();
    await flush();
    expect(slotA.paused).toBe(false);
    expect(h.deck.audioDeck.paused).toBe(false);

    // انتهاء الإيماءة الآن — الانتقال إلى chunk 1 ثم chunk 2 يجب أن ينجح دون NotAllowedError
    h.setGesture(false);
    slotA.emit('ended');
    await flush();
    expect(slotB.paused).toBe(false);
    expect(slotA.paused).toBe(true);
    expect(h.deck.audioDeck.paused).toBe(false);

    slotB.emit('ended');
    await flush();
    expect(slotA.paused).toBe(false);
    expect(slotB.paused).toBe(true);
    expect(h.deck.audioDeck.paused).toBe(false);
    expect(h.logs.some((l) => l.includes('NotAllowedError'))).toBe(false);
    h.deck.abort();
  });

  it('get paused() يعكس توقف العنصر الفعلي ويسمح لـ recoverPlayback باستعادته', async () => {
    const h = buildHarness();
    await h.deck.ready;
    const [slotA] = h.createdSlots;

    await h.deck.audioDeck.play();
    await flush();
    expect(h.deck.audioDeck.paused).toBe(false);

    // لو توقف العنصر الفعلي دون deck.pause()، يجب أن يظهر paused=true لا false الكاذبة
    slotA.paused = true;
    expect(h.deck.audioDeck.paused).toBe(true);

    h.deck.recoverPlayback();
    await flush();
    expect(slotA.paused).toBe(false);
    expect(h.deck.audioDeck.paused).toBe(false);
    h.deck.abort();
  });

  it('عند تأخر chunk 1 لحظة ended: يُنبّه seekCb فوراً ثم يستأنف بعد الجاهزية', async () => {
    const h = buildHarness({
      delayedChunkK: 1,
      chunksSeq: [
        [{ k: 0, fullStart: 0, fullEnd: 182.07, cutDur: 182.07, chunkKept: [[0, 182.07]] }],
        [
          { k: 0, fullStart: 0, fullEnd: 182.07, cutDur: 182.07, chunkKept: [[0, 182.07]] },
          { k: 1, fullStart: 182.07, fullEnd: 364.14, cutDur: 182.07, chunkKept: [[182.07, 364.14]] },
        ],
      ],
    });
    await h.deck.ready;
    const [slotA, slotB] = h.createdSlots;
    let seekCalls = 0;
    h.deck.setOnSeekReady(() => { seekCalls += 1; });

    await h.deck.audioDeck.play();
    await flush();
    const before = seekCalls;

    h.setGesture(false);
    slotA.emit('ended');
    // يجب أن يُنبَّه machineTick فوراً عند الغياب حتى يوقف الفيديو مؤقتاً
    expect(seekCalls).toBe(before + 1);

    h.resolveDelayed();
    await flush();
    expect(slotB.paused).toBe(false);
    expect(seekCalls).toBe(before + 2);
    h.deck.abort();
  });

  it('عند وجود chunk 1 في الكاش: bufferedCovers يغطي الدرزة وفجوة الصمت الأخيرة دون توقف عند ~3 دقائق', async () => {
    const h = buildHarness({
      chunksSeq: [[
        { k: 0, fullStart: 0, fullEnd: 182, cutDur: 167, chunkKept: [[0, 167]] },
        { k: 1, fullStart: 182, fullEnd: 364, cutDur: 170, chunkKept: [[182, 352]] },
      ]],
    });
    await h.deck.ready;
    await flush();

    for (const t of [166.98, 180.5, 181.99, 182.0, 182.02]) {
      expect(
        h.bufferedCovers(h.deck.audioDeck.buffered, h.deck.mapTime(t)),
        `تغطية عند t=${t}`,
      ).toBe(true);
    }
    expect(h.deck.mapTime(182.0)).toBeGreaterThanOrEqual(182);
    expect(h.deck.mapTime(182.02)).toBeGreaterThanOrEqual(182);
    h.deck.abort();
  });

  it('عند غياب chunk 1 وعدم اكتمال المهمة: يبقى هامش الحافة 0 فينتظر الحدود ثم يزيل التوقف فور وصول chunk 1', async () => {
    const h = buildHarness({
      delayedChunkK: 1,
      runDoneAtLast: false,
      chunksSeq: [[
        { k: 0, fullStart: 0, fullEnd: 182, cutDur: 167, chunkKept: [[0, 167]] },
        { k: 1, fullStart: 182, fullEnd: 364, cutDur: 170, chunkKept: [[182, 352]] },
      ]],
    });
    await h.deck.ready;
    await flush();

    // chunk 1 ما زال قيد الجلب → الحافة الخلفية غير مغطاة
    expect(h.bufferedCovers(h.deck.audioDeck.buffered, h.deck.mapTime(181.98))).toBe(false);

    h.resolveDelayed();
    await flush();
    expect(h.bufferedCovers(h.deck.audioDeck.buffered, h.deck.mapTime(181.98))).toBe(true);
    h.deck.abort();
  });

  it('unlockStandby يفك قفل slotB حتى لو حُمِّل المقطع 1 مسبقاً عليه دون استبدال src', async () => {
    const h = buildHarness();
    await h.deck.ready;
    await flush(); // pump حمّل chunk 1 مسبقاً على slotB قبل أول play()
    const [, slotB] = h.createdSlots;
    const preloadedSrc = slotB.src;
    expect(preloadedSrc).toMatch(/^blob:/);
    expect(slotB.unlocked).toBe(false);

    await h.deck.audioDeck.play();
    await flush();
    expect(slotB.unlocked).toBe(true);
    expect(slotB.src).toBe(preloadedSrc);
    expect(slotB.paused).toBe(true);
    h.deck.abort();
  });

  it('إذا رفض slotB التشغيل بـ NotAllowedError عند التحويل 0 → 1 يرتد إلى slotA المفتوح ويستمر بلا توقف', async () => {
    const h = buildHarness({ blockSlotBPlay: true });
    await h.deck.ready;
    const [slotA] = h.createdSlots;

    await h.deck.audioDeck.play();
    await flush();
    h.setGesture(false);

    slotA.emit('ended');
    await flush();

    // عاد التشغيل إلى slotA المفتوح مع مقطع chunk 1 ولم تتوقف الجلسة
    expect(slotA.paused).toBe(false);
    expect(h.deck.audioDeck.paused).toBe(false);
    h.deck.abort();
  });

  it('القفز عبر currentTime إلى chunk 1 يجلب مسبقاً chunk 2 تلقائياً بعد انتهاء pump', async () => {
    const h = buildHarness();
    await h.deck.ready;
    await flush();
    expect(h.fetchCalls).not.toContain(2);

    h.deck.audioDeck.currentTime = 185;
    await flush();
    expect(h.fetchCalls).toContain(2);
    h.deck.abort();
  });
});
