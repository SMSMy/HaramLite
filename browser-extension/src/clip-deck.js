  function chunkIndexForTime(chunks, tFull) {
    if (!Array.isArray(chunks) || !chunks.length) return null;
    const t = typeof tFull === 'number' && isFinite(tFull) ? tFull : 0;
    for (let i = 0; i < chunks.length; i++) {
      const c = chunks[i];
      if (!c) continue;
      if (t >= c.fullStart - 0.05 && t < c.fullEnd) return c;
    }
    const last = chunks[chunks.length - 1];
    if (last && t >= last.fullStart - 0.05 && t <= last.fullEnd + 0.05) return last;
    return null;
  }

  /** نقي (مُصدَّر): رقم مقطع الأولوية (واحد-أساس) لموضع `tFull` بالثواني. */
  function chunkPrioritySegment(tFull) {
    return Math.floor(Math.max(0, tFull || 0) / STREAM_CHUNK_SECS) + 1;
  }

  /** نقي (مُصدَّر): تحديد المفاتيح الأقدم للإخلاء عند تجاوز سقف التخزين المؤقّت مع حماية النشط والتالي. */
  function evictChunkCacheKeys(lruOrder, keepKeys, maxEntries) {
    if (!Array.isArray(lruOrder) || !(maxEntries > 0)) return [];
    const keep = new Set(Array.isArray(keepKeys) ? keepKeys : []);
    const drop = [];
    let live = lruOrder.length;
    for (let i = 0; i < lruOrder.length && live > maxEntries; i++) {
      const k = lruOrder[i];
      if (keep.has(k)) continue;
      drop.push(k);
      live -= 1;
    }
    return drop;
  }

  /** نقي (مُصدَّر): تحويل موضع الفيديو `tFull` إلى الموضع الافتراضي داخل المقطع المخزَّن فقط، وإلا NaN لمنع الاستئناف الكاذب. */
  function clipChunkMapTime(entries, tFull) {
    if (!entries || typeof tFull !== 'number' || !isFinite(tFull)) return NaN;
    for (const c of entries) {
      if (!c) continue;
      if (tFull >= c.fullStart && tFull < c.fullEnd) {
        return c.fullStart + mapFullToCut(tFull, c.chunkKept);
      }
    }
    for (let i = entries.length - 1; i >= 0; i--) {
      const c = entries[i];
      if (!c) continue;
      if (tFull >= c.fullStart - 0.05 && tFull <= c.fullEnd + 0.05) {
        return c.fullStart + mapFullToCut(tFull, c.chunkKept);
      }
    }
    return NaN;
  }

  /** نقي (مُصدَّر): بناء خريطة المقاطع الجاهزة مع سدّ فجوات المقاطع غير المعالَجة حتى لا تُعدّ صمتاً. */
  function clipDeckActiveKept(chunks, totalDur, runDone) {
    if (!Array.isArray(chunks) || !chunks.length) return [];
    const sorted = chunks.slice().filter((c) => c && c.fullEnd > c.fullStart).sort((a, b) => a.k - b.k);
    const out = [];
    let cursor = 0;
    for (const c of sorted) {
      if (c.fullStart > cursor + 0.05) out.push([cursor, c.fullStart]);
      const ranges = Array.isArray(c.chunkKept) && c.chunkKept.length ? c.chunkKept : [[c.fullStart, c.fullEnd]];
      for (const r of ranges) {
        if (r && r[1] > r[0]) out.push([r[0], r[1]]);
      }
      if (c.fullEnd > cursor) cursor = c.fullEnd;
    }
    if (!runDone && typeof totalDur === 'number' && isFinite(totalDur) && totalDur > cursor + 0.05) {
      out.push([cursor, totalDur]);
    }
    return out;
  }

  const CLIP_CACHE_MAX = 4;
  const AUTO_PRIO_DEBOUNCE_MS = 400;

  /** خيار أ — مشغّل مقاطع مزدوج (`ClipChunkDeck` بلا `MediaSource` / `SourceBuffer`):
   *  ذاكرة محدودة بـ 4 مقاطع LRU، إخلاء ذري عبر `revokeObjectURL`، توحيد الطلبات
   *  بـ`inFlight`، تبديل سلس بين عنصري `<audio>`، وطلب أولوية تلقائي عند التقديم. */
  function createClipChunkDeck(vidEl, onProg, estimateSecs, keptOut) {
    const SILENT_WAV_DATA_URI = 'data:audio/wav;base64,UklGRigAAABXQVZFZm10IBIAAAABAAEARKwAAIhYAQACABAAAABkYXRhAgAAAAEA';
    const slotA = new Audio();
    const slotB = new Audio();
    slotA.preload = 'auto';
    slotB.preload = 'auto';
    let activeSlot = slotA;
    let standbySlot = slotB;
    let passthrough = false;
    let standbyUnlocked = false;
    let switching = false;
    let activeK = null;
    let prefetchedK = null;
    let deckPaused = true;
    let deckMuted = false;
    let deckRate = 1;
    let deckVol = 1;
    let firstMetaFired = false;
    let seekEpoch = 0;
    let prioTimer = 0;
    let lastAutoPrioSeg = 0;
    let activeSeekKey = null;
    let activeSeekPromise = null;
    let aborted = false;
    let knownRunDone = false;
    let latestChunks = [];
    let targetKept = Array.isArray(keptOut) ? keptOut : [];
    let seekCb = null;
    const cache = new Map();
    const lruOrder = [];
    const inFlight = new Map();
    const slotChunk = new WeakMap();
    const listeners = { loadedmetadata: new Set(), seeked: new Set(), ended: new Set(), error: new Set() };

    let resolveReady = null;
    let rejectReady = null;
    const ready = new Promise((res, rej) => { resolveReady = res; rejectReady = rej; });
    ready.catch(() => {});
    const markReady = () => { if (resolveReady) { resolveReady(); resolveReady = null; rejectReady = null; } };
    const failReady = (err) => { if (rejectReady) { rejectReady(err); resolveReady = null; rejectReady = null; } };

    const writeDeckTime = (deckEl, t) => { try { deckEl.currentTime = t; } catch { /* gone */ } };
    const writeDeckRate = (deckEl, r) => { try { deckEl.playbackRate = r; } catch { /* gone */ } };
    const writeDeckMuted = (deckEl, m) => { try { deckEl.muted = m; } catch { /* gone */ } };
    const writeDeckVol = (deckEl, v) => { try { deckEl.volume = v; } catch { /* gone */ } };

    const unlockStandby = () => {
      if (standbyUnlocked || passthrough) return;
      const target = standbySlot;
      standbyUnlocked = true;
      if (!slotChunk.has(target)) target.src = SILENT_WAV_DATA_URI;
      writeDeckMuted(target, true);
      const p = target.play();
      if (p && typeof p.then === 'function') {
        p.then(() => {
          if (target !== activeSlot) {
            try { target.pause(); } catch { /* gone */ }
            writeDeckTime(target, 0);
          }
          writeDeckMuted(target, deckMuted);
        }).catch(() => {
          standbyUnlocked = false;
          writeDeckMuted(target, deckMuted);
        });
      } else {
        if (target !== activeSlot) {
          try { target.pause(); } catch { /* gone */ }
          writeDeckTime(target, 0);
        }
        writeDeckMuted(target, deckMuted);
      }
    };

    const emitDeck = (ev) => {
      const set = listeners[ev];
      if (!set) return;
      for (const fn of [...set]) {
        if (fn && fn._hlOnce) set.delete(fn);
        try { fn({ type: ev }); } catch { /* ignore */ }
      }
    };

    const touchLru = (k) => {
      const idx = lruOrder.indexOf(k);
      if (idx >= 0) lruOrder.splice(idx, 1);
      lruOrder.push(k);
    };

    const evictFarChunks = () => {
      const keep = [];
      if (activeK !== null) { keep.push(activeK); keep.push(activeK + 1); }
      if (prefetchedK !== null) keep.push(prefetchedK);
      const drop = evictChunkCacheKeys(lruOrder, keep, CLIP_CACHE_MAX);
      for (const dk of drop) {
        const entry = cache.get(dk);
        cache.delete(dk);
        const i = lruOrder.indexOf(dk);
        if (i >= 0) lruOrder.splice(i, 1);
        if (entry && entry.blobUrl) {
          try { URL.revokeObjectURL(entry.blobUrl); } catch { /* gone */ }
        }
      }
    };

    const loadSlot = (slot, entry, localT) => {
      const prev = slotChunk.get(slot);
      if (prev && prev.k === entry.k && prev.blobUrl === entry.blobUrl) {
        if (typeof localT === 'number') {
          if (entry.loadedMeta || (isFinite(slot.duration) && slot.duration > 0)) writeDeckTime(slot, localT);
          else prev.pendingLocalT = localT;
        }
        return;
      }
      slotChunk.set(slot, {
        k: entry.k,
        blobUrl: entry.blobUrl,
        pendingLocalT: typeof localT === 'number' ? localT : null,
      });
      slot.src = entry.blobUrl;
      writeDeckRate(slot, deckRate);
      writeDeckVol(slot, deckVol);
      writeDeckMuted(slot, deckMuted);
    };

    const refreshManifest = async (allowForeign = false) => {
      const res = await clipChunksList();
      if (res.foreign && !allowForeign) {
        return res;
      }
      knownRunDone = knownRunDone || !!res.runDone;
      latestChunks = res.chunks;
      if (Array.isArray(targetKept)) {
        const nextRanges = clipDeckActiveKept(latestChunks, estimateSecs() || 0, knownRunDone);
        targetKept.length = 0;
        for (const r of nextRanges) targetKept.push(r);
      }
      return res;
    };

    const ensureChunk = (k, checkCancel) => {
      if (cache.has(k)) { touchLru(k); return Promise.resolve(cache.get(k)); }
      if (inFlight.has(k)) return inFlight.get(k);
      const p = (async () => {
        let bytes;
        try {
          bytes = await collectClipChunk(k, onProg, () => aborted);
        } catch (err) {
          if (err && err.foreign) { abort(); return null; }
          throw err;
        }
        if (aborted) return null;
        const blobUrl = URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }));
        const info = latestChunks.find((c) => c.k === k) || {
          k,
          fullStart: k * STREAM_CHUNK_SECS,
          fullEnd: (k + 1) * STREAM_CHUNK_SECS,
          cutDur: STREAM_CHUNK_SECS,
          chunkKept: [[k * STREAM_CHUNK_SECS, (k + 1) * STREAM_CHUNK_SECS]],
        };
        const entry = { k, chunk: info, blobUrl, duration: info.cutDur || 0, loadedMeta: false };
        cache.set(k, entry);
        touchLru(k);
        evictFarChunks();
        return entry;
      })().finally(() => { inFlight.delete(k); });
      inFlight.set(k, p);
      return p;
    };

    let switchGen = 0;
    const activateEntry = (entry, localT) => {
      const myGen = ++switchGen;
      let oldSlot = null;
      const switchedChunk = activeK !== entry.k;
      if (activeK !== null && switchedChunk) {
        oldSlot = activeSlot;
        const nextSlot = standbySlot;
        switching = true;
        activeSlot = nextSlot;
        standbySlot = oldSlot;
      }
      activeK = entry.k;
      touchLru(entry.k);
      loadSlot(activeSlot, entry, localT);
      const afterSwitch = () => {
        if (aborted || myGen !== switchGen || activeK !== entry.k) return;
        switching = false;
        if (switchedChunk) prefetchNext(entry.k, () => aborted);
      };
      if (!deckPaused) {
        const playPromise = activeSlot.play();
        if (playPromise && typeof playPromise.then === 'function') {
          playPromise.then(() => {
            if (myGen !== switchGen) return;
            if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
            afterSwitch();
          }).catch((err) => {
            if (myGen !== switchGen) return;
            if (oldSlot && !aborted && !deckPaused && activeK === entry.k) {
              const failedSlot = activeSlot;
              try { failedSlot.pause(); } catch { /* gone */ }
              activeSlot = oldSlot;
              standbySlot = failedSlot;
              loadSlot(activeSlot, entry, localT);
              const retry = activeSlot.play();
              if (retry && typeof retry.then === 'function') {
                retry.then(() => {
                  afterSwitch();
                }).catch((err2) => {
                  if (myGen !== switchGen) return;
                  switching = false;
                  hlLog(fill(t('log.watch.endFailed'), { e: String(err2 || err || 'play') }));
                  emitDeck('error');
                });
                return;
              }
            } else if (oldSlot && oldSlot !== activeSlot) {
              try { oldSlot.pause(); } catch { /* gone */ }
            }
            switching = false;
            if (!oldSlot) { hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'play') })); emitDeck('error'); }
          });
        } else {
          if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
          afterSwitch();
        }
      } else {
        if (oldSlot && oldSlot !== activeSlot) { try { oldSlot.pause(); } catch { /* gone */ } }
        if (myGen === switchGen) {
          switching = false;
          if (switchedChunk) prefetchNext(entry.k, () => aborted);
        }
      }
    };

    const prefetchNext = (k, checkCancel) => {
      if (switching || aborted) return;
      const nextChunk = latestChunks.find((c) => c.k === k + 1);
      if (!nextChunk) return;
      void ensureChunk(nextChunk.k, checkCancel).then((ne) => {
        if (!ne || aborted || switching || standbySlot === activeSlot || ne.k === activeK) return;
        prefetchedK = ne.k;
        loadSlot(standbySlot, ne, 0);
      }).catch(() => {});
    };

    const bindSlot = (slot) => {
      slot.addEventListener('loadedmetadata', () => {
        const meta = slotChunk.get(slot);
        const entry = meta ? cache.get(meta.k) : null;
        if (entry) {
          entry.loadedMeta = true;
          if (isFinite(slot.duration) && slot.duration > 0) entry.duration = slot.duration;
          if (meta && typeof meta.pendingLocalT === 'number') {
            const targetLocal = meta.pendingLocalT;
            meta.pendingLocalT = null;
            writeDeckTime(slot, targetLocal);
          }
          if (slot === activeSlot && !deckPaused && slot.paused) {
            slot.play().catch((err) => hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'play') })));
          }
        }
        if (slot === activeSlot && (!firstMetaFired || passthrough)) {
          firstMetaFired = true;
          emitDeck('loadedmetadata');
        }
      });
      slot.addEventListener('seeked', () => {
        if (slot === activeSlot) emitDeck('seeked');
      });
      slot.addEventListener('error', () => {
        if (slot === activeSlot) emitDeck('error');
      });
      slot.addEventListener('ended', () => {
        if (slot !== activeSlot) return;
        if (passthrough) { emitDeck('ended'); return; }
        const endedK = activeK;
        const nextK = typeof endedK === 'number' ? endedK + 1 : null;
        if (nextK !== null && cache.has(nextK)) {
          activateEntry(cache.get(nextK), 0);
          prefetchNext(nextK, () => aborted);
          if (seekCb && !aborted) seekCb();
          return;
        }
        const lastChunk = latestChunks.length ? latestChunks[latestChunks.length - 1] : null;
        if (knownRunDone && lastChunk && endedK >= lastChunk.k) {
          emitDeck('ended');
          return;
        }
        if (nextK !== null) {
          if (seekCb && !aborted) seekCb();
          // F-P1-36: refresh manifest before ensureChunk so the next chunk is
          // resolved with the latest chunk map (not a synthetic identity map).
          void refreshManifest().then((res) => {
            if (!res || res.foreign || aborted) return null;
            if (!latestChunks.some((c) => c.k === nextK)) return null;
            return ensureChunk(nextK, () => aborted);
          }).then((ne) => {
            if (ne && !aborted && activeK === endedK) {
              activateEntry(ne, 0);
              prefetchNext(nextK, () => aborted);
              if (seekCb && !aborted) seekCb();
            }
          }).catch((err) => {
            hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'chunk') }));
            emitDeck('error');
          });
        }
      });
    };
    bindSlot(slotA);
    bindSlot(slotB);

    const cachedChunksList = () => {
      const out = [];
      const lastK = latestChunks.length ? latestChunks[latestChunks.length - 1].k : null;
      for (const e of cache.values()) {
        const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
        const bridgeMargin = (cache.has(e.k + 1) || (knownRunDone && lastK !== null && e.k >= lastK)) ? 0.1 : 0;
        out.push({
          start: e.chunk.fullStart,
          end: e.chunk.fullStart + dur + bridgeMargin,
          fullStart: e.chunk.fullStart,
          fullEnd: e.chunk.fullEnd,
          chunkKept: e.chunk.chunkKept,
        });
      }
      out.sort((a, b) => a.start - b.start);
      return out;
    };

    const abort = () => {
      if (aborted) return;
      aborted = true;
      if (prioTimer) { clearTimeout(prioTimer); prioTimer = 0; }
      try { slotA.pause(); } catch { /* gone */ }
      try { slotB.pause(); } catch { /* gone */ }
      for (const entry of cache.values()) {
        if (entry && entry.blobUrl) { try { URL.revokeObjectURL(entry.blobUrl); } catch { /* gone */ } }
      }
      cache.clear();
      lruOrder.length = 0;
      inFlight.clear();
      markReady();
    };

    let activeSeekTargetT = null;
    const seekServe = (tVal) => {
      if (aborted || passthrough) return Promise.resolve();
      const targetT = typeof tVal === 'number' && isFinite(tVal) ? tVal : (vidEl.currentTime || 0);
      const existing = chunkIndexForTime(latestChunks, targetT);
      const seg = chunkPrioritySegment(targetT);
      const seekKey = existing ? `k:${existing.k}` : `s:${seg}`;
      if (activeSeekPromise && activeSeekKey === seekKey && activeSeekTargetT === targetT) return activeSeekPromise;
      activeSeekTargetT = targetT;
      const myEpoch = ++seekEpoch;
      if (prioTimer) { clearTimeout(prioTimer); prioTimer = 0; }
      activeSeekKey = seekKey;
      const p = (async () => {
        try {
          const res = await refreshManifest();
          if (res.foreign) { abort(); return; }
          if (aborted || myEpoch !== seekEpoch) return;
          const effT = (activeSeekKey === seekKey && activeSeekTargetT !== null) ? activeSeekTargetT : targetT;
          const targetChunk = chunkIndexForTime(res.chunks, effT);
          if (targetChunk) {
            const entry = await ensureChunk(targetChunk.k, () => aborted || myEpoch !== seekEpoch);
            if (!entry || aborted || myEpoch !== seekEpoch) return;
            const maxLocal = Math.max((entry.duration || entry.chunk.cutDur || 0) - 0.05, 0);
            const localT = Math.min(Math.max(mapFullToCut(effT, entry.chunk.chunkKept), 0), maxLocal);
            activateEntry(entry, localT);
            hlLog(fill(t('log.watch.unit'), { k: targetChunk.k + 1, s: targetChunk.fullEnd.toFixed(1) }));
            markReady();
            prefetchNext(targetChunk.k, () => aborted || myEpoch !== seekEpoch);
            if (seekCb && !aborted) seekCb();
            return;
          }
          if (!res.runDone) {
            prioTimer = setTimeout(() => {
              prioTimer = 0;
              if (aborted || myEpoch !== seekEpoch || knownRunDone) return;
              if (seg !== lastAutoPrioSeg) {
                lastAutoPrioSeg = seg;
                native({ type: 'prioritize_page_audio', segment: seg }).catch(() => {});
              }
            }, AUTO_PRIO_DEBOUNCE_MS);
          }
        } catch { emitDeck('error'); /* الفجوة تبقى */ }
        finally {
          if (activeSeekKey === seekKey) { activeSeekKey = null; activeSeekPromise = null; activeSeekTargetT = null; }
        }
      })();
      activeSeekPromise = p;
      return p;
    };

    const audioDeck = {
      get preload() { return activeSlot.preload; },
      set preload(v) { slotA.preload = v; slotB.preload = v; },
      get src() { return passthrough ? activeSlot.src : 'hl-clip-deck:'; },
      set src(v) {
        if (!v || v === 'hl-clip-deck:') return;
        passthrough = true;
        activeK = null;
        try { slotB.pause(); } catch { /* gone */ }
        activeSlot = slotA;
        slotA.src = v;
      },
      get currentTime() {
        if (passthrough) return activeSlot.currentTime || 0;
        const entry = activeK !== null ? cache.get(activeK) : null;
        if (!entry) return 0;
        return entry.chunk.fullStart + (activeSlot.currentTime || 0);
      },
      set currentTime(val) {
        if (passthrough) { writeDeckTime(activeSlot, val); return; }
        const target = typeof val === 'number' && isFinite(val) ? val : 0;
        let best = null;
        for (const e of cache.values()) {
          const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
          if (target >= e.chunk.fullStart && target < e.chunk.fullStart + dur) {
            best = e; break;
          }
        }
        if (!best) {
          for (const e of cache.values()) {
            const dur = Math.max(e.duration || 0, e.chunk.cutDur || 0, 0.1);
            if (target >= e.chunk.fullStart - 0.05 && target <= e.chunk.fullStart + dur + 0.05) {
              best = e; break;
            }
          }
        }
        if (!best && activeK !== null) best = cache.get(activeK) || null;
        if (!best) return;
        const maxLocal = Math.max((best.duration || best.chunk.cutDur || 0) - 0.05, 0);
        const localT = Math.min(Math.max(target - best.chunk.fullStart, 0), maxLocal);
        activateEntry(best, localT);
      },
      get duration() {
        if (passthrough) return activeSlot.duration;
        const maxEnd = latestChunks.length ? latestChunks[latestChunks.length - 1].fullEnd : 0;
        return Math.max(estimateSecs() || 0, maxEnd, 0.1);
      },
      get buffered() {
        if (passthrough) return activeSlot.buffered;
        const ranges = cachedChunksList();
        return {
          get length() { return ranges.length; },
          start: (i) => (ranges[i] ? ranges[i].start : 0),
          end: (i) => (ranges[i] ? ranges[i].end : 0),
        };
      },
      get paused() { return passthrough ? activeSlot.paused : (deckPaused || (!switching && activeSlot.paused)); },
      get muted() { return passthrough ? activeSlot.muted : deckMuted; },
      set muted(m) { deckMuted = !!m; writeDeckMuted(slotA, deckMuted); writeDeckMuted(slotB, deckMuted); },
      get volume() { return passthrough ? activeSlot.volume : deckVol; },
      set volume(v) { deckVol = Number(v); writeDeckVol(slotA, deckVol); writeDeckVol(slotB, deckVol); },
      get playbackRate() { return passthrough ? activeSlot.playbackRate : deckRate; },
      set playbackRate(r) { deckRate = Number(r) || 1; writeDeckRate(slotA, deckRate); writeDeckRate(slotB, deckRate); },
      play() {
        deckPaused = false;
        unlockStandby();
        return activeSlot.play().catch((e) => { if (!passthrough) throw e; });
      },
      pause() {
        deckPaused = true;
        try { slotA.pause(); } catch { /* gone */ }
        try { slotB.pause(); } catch { /* gone */ }
      },
      addEventListener(ev, fn, opts) {
        const set = listeners[ev];
        if (!set || typeof fn !== 'function') return;
        if (opts && opts.once) fn._hlOnce = true;
        set.add(fn);
        if (ev === 'loadedmetadata' && firstMetaFired) {
          queueMicrotask(() => {
            if (!set.has(fn)) return;
            if (fn._hlOnce) set.delete(fn);
            try { fn({ type: ev }); } catch { /* ignore */ }
          });
        }
      },
      removeEventListener(ev, fn) {
        const set = listeners[ev];
        if (set) set.delete(fn);
      },
    };

    const pump = (async () => {
      try {
        let quiet = 0;
        let lastRunPct = 0;
        while (!aborted) {
          const res = await refreshManifest();
          if (res.foreign) { abort(); return; }
          if (aborted) return;
          const curT = vidEl.currentTime || 0;
          const targetChunk = chunkIndexForTime(res.chunks, curT)
            || (!res.chunks.length ? null : (curT < 0.1 ? res.chunks[0] : null));
          if (targetChunk) {
            const needActivate = activeK === null
              || (targetChunk.k === activeK && !cache.has(targetChunk.k));
            const needCache = !cache.has(targetChunk.k);
            if (needCache || needActivate) {
              const entry = await ensureChunk(targetChunk.k, () => aborted);
              if (!entry || aborted) return;
              if (needActivate) {
                const maxLocal = Math.max((entry.duration || entry.chunk.cutDur || 0) - 0.05, 0);
                const localT = Math.min(Math.max(mapFullToCut(curT, entry.chunk.chunkKept), 0), maxLocal);
                activateEntry(entry, localT);
                hlLog(fill(t('log.watch.unit'), { k: targetChunk.k + 1, s: targetChunk.fullEnd.toFixed(1) }));
                markReady();
              }
              if (seekCb && !aborted) seekCb();
            }
            const nextChunk = res.chunks.find((c) => c.k === targetChunk.k + 1);
            if (nextChunk && !cache.has(nextChunk.k) && !inFlight.has(nextChunk.k)) {
              const ne = await ensureChunk(nextChunk.k, () => aborted);
              if (ne && !aborted && ne.k !== activeK) {
                if (activeK !== null && ne.k === activeK + 1 && activeSlot.ended) {
                  activateEntry(ne, 0);
                } else if (standbySlot !== activeSlot) {
                  prefetchedK = ne.k;
                  loadSlot(standbySlot, ne, 0);
                }
                if (seekCb && !aborted) seekCb();
              }
            }
            quiet = 0;
            if (res.runDone) {
              markReady();
              hlLog(fill(t('log.watch.end'), { k: res.chunks.length }));
              return;
            }
            await sleepMs(FETCH_LIMITS.ms);
            continue;
          }
          if (res.runDone) {
            markReady();
            hlLog(fill(t('log.watch.end'), { k: res.chunks.length }));
            return;
          }
          if (++quiet > FETCH_LIMITS.polls) throw new Error(t('fetch.stalled'));
          try {
            const s = await native({ type: 'status' });
            const run = (s && s.state && s.state.running) || null;
            if (runProgressAdvances(run && run.pct, lastRunPct, !!run && sameVideo(run.url, location.href))) {
              quiet = 0;
              lastRunPct = run.pct;
            }
          } catch { /* استمرار */ }
          await sleepMs(FETCH_LIMITS.ms);
        }
      } catch (err) {
        failReady(err);
        throw err;
      }
    })();

    const recoverPlayback = () => {
      if (aborted || passthrough || deckPaused || switching) return;
      if (!activeSlot.paused || activeK === null) return;
      const p = activeSlot.play();
      if (p && typeof p.catch === 'function') {
        p.catch((err) => {
          hlLog(fill(t('log.watch.endFailed'), { e: String(err || 'recover') }));
        });
      }
    };

    return {
      url: 'hl-clip-deck:',
      audioDeck,
      pump,
      seekServe,
      abort,
      ready,
      recoverPlayback,
      markDone: () => { knownRunDone = true; },
      isDone: () => knownRunDone,
      diskReadyAt: (tFull) => knownRunDone || !!chunkIndexForTime(latestChunks, tFull + 0.1),
      mapTime: (tFull) => clipChunkMapTime(cachedChunksList(), tFull),
      setKeptTarget: (arr) => {
        if (Array.isArray(arr)) {
          targetKept = arr;
          const nextRanges = clipDeckActiveKept(latestChunks, estimateSecs() || 0, knownRunDone);
          targetKept.length = 0;
          for (const r of nextRanges) targetKept.push(r);
        }
      },
      setOnSeekReady: (cb) => { seekCb = cb; },
    };
  }

  /** مضخّة مقاطع `clip` (~3 دقائق لكل مقطع) عبر `ClipChunkDeck` بلا `MediaSource`. */
  async function pumpClipChunks(vidEl, onProg, _frontSecs, estimateSecs, keptOut) {
    return createClipChunkDeck(vidEl, onProg, estimateSecs, keptOut);
  }

  /** **بوابة الوحدات**: تبدأ المشاهدة بوضع الوحدات iff وحداتٌ جاهزة
   * **والمهمّة لم تكتمل** — أما بعد الاكتمال فالملف الكامل أوفى (مسار
   * اليوم: ملف واحد بلا درزات) والوحدات لا تُفضَّل عليه. وفشلُ الاستطلاع
   * (لا جسر/لا وحدات) يعود بالطرق القائمة كما هي. */
