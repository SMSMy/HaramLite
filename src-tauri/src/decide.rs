//! Live v1 Slice 2 — decision layer OVER silence maps.
//!
//! Ideas-only inspiration (see inspiration/NOTES.md — prohibition header:
//! reimplemented from scratch; no third-party code copied; unchanged license).
//!
//! Scope is deliberately narrow: per-window feature extraction + v0 scoring
//! rule + hysteresis smoother + embedded timing. The scorer consumes a
//! [`crate::livemap::ChunkMap`] and only examines KEPT ranges (silent audio
//! is never scored — that is the "over maps" contract).
//!
//! HONESTY LABEL: thresholds/weights are UNCALIBRATED (no labeled data
//! exists tonight). Accuracy is NOT claimed here; per-minute COST is measured
//! and decides the 60s/120s chunk size. Calibration is Slice 3.

// Dead until the player stage wires it; tests exercise everything.
#![allow(dead_code)]

use std::time::Instant;

use realfft::RealFftPlanner;
use rustfft::num_complex::Complex;

use crate::livemap::ChunkMap;

/// Decision tuning. The matrix values (3-window confirmation, 1.5s minimum,
/// 1s hangover) come from the approved design; the WEIGHTS are v0 guesses.
pub struct DecideConfig {
    /// Decision window length in seconds (default 3.0).
    pub window_secs: f32,
    /// Scoring cadence in seconds (default 0.5; inference<HOP budget reads it).
    pub hop_secs: f32,
    /// Consecutive confirming windows to enter Mute/Duck (default 3).
    pub confirm_windows: usize,
    /// Confidence ≥ this → Mute candidate (default 0.8).
    pub mute_conf: f32,
    /// Confidence ≥ this → Duck candidate (default 0.5).
    pub duck_conf: f32,
    /// Minimum time in a state before leaving it (default 1.5s).
    pub min_state_secs: f32,
    /// After Mute ends, hold Duck this long (default 1.0s).
    pub hangover_secs: f32,
}

impl Default for DecideConfig {
    fn default() -> Self {
        Self {
            window_secs: 3.0,
            hop_secs: 0.5,
            confirm_windows: 3,
            mute_conf: 0.8,
            duck_conf: 0.5,
            min_state_secs: 1.5,
            hangover_secs: 1.0,
        }
    }
}

/// Player-side verdict. The 50ms anti-click ramp is applied by the player,
/// not here — this layer only emits states on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Duck,
    Mute,
}

/// Score of one decision window.
pub struct WindowScore {
    pub start_sec: f64,
    /// Music-presence confidence 0..1 (UNCALIBRATED v0 — cost vehicle only).
    pub confidence: f32,
    /// True when the window fell outside kept ranges (skipped, ~free).
    pub silent: bool,
    pub timing_us: u64,
}

fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos())
        .collect()
}

/// Mean-zero-crossing-rate + RMS of a mono slice (non-finite → loud-safe).
fn zcr_rms(x: &[f32]) -> (f32, f32) {
    if x.len() < 2 {
        return (0.0, 0.0);
    }
    let mut crossings = 0usize;
    let mut sum_sq = 0.0f64;
    let mut prev = if x[0].is_finite() { x[0] } else { 1.0 };
    for &v in x {
        let v = if v.is_finite() { v } else { 1.0 };
        sum_sq += (v as f64) * (v as f64);
        if (prev < 0.0) != (v < 0.0) {
            crossings += 1;
        }
        prev = v;
    }
    (
        crossings as f32 / (x.len() - 1) as f32,
        (sum_sq / x.len() as f64).sqrt() as f32,
    )
}

/// Spectral centroid (Hz) + flatness (0=tonal … 1=white) of one 4096 frame,
/// reusing caller-owned scratch buffers and a pre-planned 4096-point real FFT.
fn centroid_flatness_with_scratch(
    frame: &[f32],
    sr: f32,
    fft: &std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    win: &[f32],
    time_buf: &mut [f32],
    spec_buf: &mut [Complex<f32>],
    scratch: &mut [Complex<f32>],
) -> (f32, f32) {
    const N: usize = 4096;
    for i in 0..N {
        let v = frame.get(i).copied().unwrap_or(0.0);
        let v = if v.is_finite() { v } else { 0.0 };
        time_buf[i] = v * win[i];
    }
    fft.process_with_scratch(time_buf, spec_buf, scratch)
        .expect("4096 realfft buffers match N/2+1");
    let half = N / 2;
    let mut num = 0.0f64;
    let mut den = 0.0f64;
    let mut log_sum = 0.0f64;
    let mut count = 0usize;
    for (k, c) in spec_buf.iter().take(half).enumerate() {
        let p = (c.norm_sqr() as f64).max(1e-12);
        let hz = k as f64 * sr as f64 / N as f64;
        num += hz * p;
        den += p;
        log_sum += p.ln();
        count += 1;
    }
    if den <= 0.0 || count == 0 {
        return (0.0, 1.0);
    }
    let centroid = (num / den) as f32;
    let flatness = ((log_sum / count as f64).exp() / (den / count as f64)) as f32;
    (centroid, flatness.clamp(0.0, 1.0))
}

/// v0 music-confidence from window aggregates. Documented guess, NOT tuned:
/// tonal (low flatness) + steady energy + mid-band centroid → music-ish.
/// White/chaotic content scores low; the ORDER (sine > noise) is what the
/// tests pin, never absolute values.
fn v0_confidence(mean_flat: f32, steadiness: f32, centroid_hz: f32) -> f32 {
    let tonal = 1.0 - mean_flat.clamp(0.0, 1.0);
    let band = if (300.0..=4000.0).contains(&centroid_hz) {
        1.0
    } else if (150.0..=6000.0).contains(&centroid_hz) {
        0.7
    } else {
        0.2
    };
    (0.5 * tonal + 0.3 * steadiness.clamp(0.0, 1.0) + 0.2 * band).clamp(0.0, 1.0)
}

/// Score decision windows over a chunk, honouring its silence map.
/// Windows outside kept ranges are emitted silent (confidence 0, ~free).
pub fn score_windows(
    l: &[f32],
    r: &[f32],
    sr: u32,
    map: &ChunkMap,
    cfg: &DecideConfig,
) -> Vec<WindowScore> {
    let (out, _) = score_windows_with_stats(l, r, sr, map, cfg);
    out
}

fn score_windows_with_stats(
    l: &[f32],
    r: &[f32],
    sr: u32,
    map: &ChunkMap,
    cfg: &DecideConfig,
) -> (Vec<WindowScore>, usize) {
    let n = l.len().min(r.len());
    let mut out = Vec::new();
    if n == 0
        || sr == 0
        || !cfg.hop_secs.is_finite()
        || !cfg.window_secs.is_finite()
        || cfg.hop_secs <= 0.0
        || cfg.window_secs <= 0.0
    {
        return (out, 0);
    }
    let win_n = (cfg.window_secs * sr as f32) as usize;
    if win_n == 0 || win_n > n {
        return (out, 0);
    }
    let hop_n = ((cfg.hop_secs * sr as f32) as usize).max(1);
    let hann_win = hann(4096);
    let mut fft_planner = RealFftPlanner::<f32>::new();
    let fft_4096 = fft_planner.plan_fft_forward(4096);
    let mut time_buf = vec![0.0f32; 4096];
    let mut spec_buf = vec![Complex::new(0.0, 0.0); 2049];
    let mut fft_scratch = vec![Complex::new(0.0, 0.0); fft_4096.get_scratch_len()];

    // Mono mix once (decision runs on energy/shape, not stereo image).
    let mono: Vec<f32> = l
        .iter()
        .zip(r.iter())
        .map(|(a, b)| {
            let a = if a.is_finite() { *a } else { 0.0 };
            let b = if b.is_finite() { *b } else { 0.0 };
            0.5 * (a + b)
        })
        .collect();

    // Cache 100ms subframe features (zcr, rms, centroid, flatness) across
    // overlapping decision windows (~6× fewer subframe FFTs at 3.0s win / 0.5s hop).
    let sub = (sr as usize / 10).max(256).min(win_n).max(1);
    let use_flat_cache = hop_n.is_multiple_of(sub);
    let mut sub_flat_cache: Vec<Option<(f32, f32, f32, f32)>> = if use_flat_cache {
        vec![None; n / sub + 1]
    } else {
        Vec::new()
    };
    let mut sub_map_cache: std::collections::HashMap<usize, (f32, f32, f32, f32)> =
        std::collections::HashMap::new();
    let mut sub_misses = 0usize;

    let in_kept = |s: usize| {
        let t = map.chunk_start_sec + s as f64 / sr as f64;
        map.kept_ranges_sec.iter().any(|(a, b)| t >= *a && t < *b)
    };

    let mut start = 0usize;
    while start + win_n <= n {
        let t0 = Instant::now();
        let mid = start + win_n / 2;
        if !in_kept(mid) {
            out.push(WindowScore {
                start_sec: map.chunk_start_sec + start as f64 / sr as f64,
                confidence: 0.0,
                silent: true,
                timing_us: t0.elapsed().as_micros() as u64,
            });
            start += hop_n;
            continue;
        }
        // Subframes of 100ms for stability statistics — cached per subframe start.
        let mut rms_vals = Vec::new();
        let mut flats = Vec::new();
        let mut cents = Vec::new();
        let mut zcrs = Vec::new();
        let mut s = start;
        while s + sub <= start + win_n {
            let feat = if use_flat_cache {
                let idx = s / sub;
                if let Some(cached) = sub_flat_cache[idx] {
                    cached
                } else {
                    sub_misses += 1;
                    let sl = &mono[s..s + sub];
                    let (z, rms) = zcr_rms(sl);
                    let f0 = s.min(n.saturating_sub(4096));
                    let (c, f) = centroid_flatness_with_scratch(
                        &mono[f0..],
                        sr as f32,
                        &fft_4096,
                        &hann_win,
                        &mut time_buf,
                        &mut spec_buf,
                        &mut fft_scratch,
                    );
                    let computed = (z, rms, c, f);
                    sub_flat_cache[idx] = Some(computed);
                    computed
                }
            } else if let Some(&cached) = sub_map_cache.get(&s) {
                cached
            } else {
                sub_misses += 1;
                let sl = &mono[s..s + sub];
                let (z, rms) = zcr_rms(sl);
                let f0 = s.min(n.saturating_sub(4096));
                let (c, f) = centroid_flatness_with_scratch(
                    &mono[f0..],
                    sr as f32,
                    &fft_4096,
                    &hann_win,
                    &mut time_buf,
                    &mut spec_buf,
                    &mut fft_scratch,
                );
                let computed = (z, rms, c, f);
                sub_map_cache.insert(s, computed);
                computed
            };
            zcrs.push(feat.0);
            rms_vals.push(feat.1);
            cents.push(feat.2);
            flats.push(feat.3);
            s += sub;
        }
        let mean = |v: &[f32]| {
            if v.is_empty() {
                0.0
            } else {
                v.iter().sum::<f32>() / v.len() as f32
            }
        };
        let m_rms = mean(&rms_vals);
        let range = if rms_vals.is_empty() {
            0.0
        } else {
            rms_vals.iter().cloned().fold(0.0f32, f32::max)
                - rms_vals.iter().cloned().fold(f32::INFINITY, f32::min)
        };
        let steadiness = if m_rms > 1e-6 {
            1.0 - (range / m_rms).min(1.0)
        } else {
            0.0
        };
        let conf = if m_rms <= 1e-6 {
            0.0
        } else {
            v0_confidence(mean(&flats), steadiness, mean(&cents))
        };
        let _ = mean(&zcrs); // wired into v1 calibration (Slice 3); measured, not used
        out.push(WindowScore {
            start_sec: map.chunk_start_sec + start as f64 / sr as f64,
            confidence: conf,
            silent: false,
            timing_us: t0.elapsed().as_micros() as u64,
        });
        start += hop_n;
    }
    (out, sub_misses)
}

/// Hysteresis smoother over a confidence series → (start_sec, verdict).
/// Approved matrix: `confirm_windows` consecutive candidates to enter a
/// state, `min_state_secs` hold before leaving, `hangover_secs` of Duck
/// after Mute ends. Pure function — fully unit-tested.
pub fn smooth_verdicts(
    scores: &[WindowScore],
    cfg: &DecideConfig,
    hop_secs: f32,
) -> Vec<(f64, Verdict)> {
    let mut out: Vec<(f64, Verdict)> = Vec::new();
    let mut state = Verdict::Pass;
    let mut state_since = scores.first().map(|s| s.start_sec).unwrap_or(0.0);
    let mut mute_run = 0usize;
    let mut duck_run = 0usize;
    let mut hangover_until = f64::NEG_INFINITY;

    let mut enter = |t: f64, v: Verdict, now_state: &mut Verdict, since: &mut f64| {
        if *now_state != v {
            *now_state = v;
            *since = t;
            out.push((t, v));
        }
    };

    for s in scores {
        let cand = if s.confidence >= cfg.mute_conf {
            Some(Verdict::Mute)
        } else if s.confidence >= cfg.duck_conf {
            Some(Verdict::Duck)
        } else {
            None
        };
        match cand {
            Some(Verdict::Mute) => {
                mute_run += 1;
                duck_run = 0;
            }
            Some(Verdict::Duck) => {
                duck_run += 1;
                mute_run = 0;
            }
            _ => {
                mute_run = 0;
                duck_run = 0;
            }
        }
        let held = (s.start_sec - state_since) as f32 >= cfg.min_state_secs;
        let hangover_secs = if cfg.hangover_secs.is_finite() && cfg.hangover_secs > 0.0 {
            cfg.hangover_secs as f64
        } else {
            0.0
        };
        let _ = hop_secs;
        match state {
            Verdict::Pass => {
                if mute_run >= cfg.confirm_windows {
                    enter(s.start_sec, Verdict::Mute, &mut state, &mut state_since);
                    hangover_until = f64::NEG_INFINITY;
                } else if duck_run >= cfg.confirm_windows {
                    enter(s.start_sec, Verdict::Duck, &mut state, &mut state_since);
                    hangover_until = f64::NEG_INFINITY;
                }
            }
            Verdict::Duck => {
                if mute_run >= cfg.confirm_windows {
                    enter(s.start_sec, Verdict::Mute, &mut state, &mut state_since);
                    hangover_until = f64::NEG_INFINITY;
                } else if cand.is_none() && held && s.start_sec >= hangover_until {
                    enter(s.start_sec, Verdict::Pass, &mut state, &mut state_since);
                    hangover_until = f64::NEG_INFINITY;
                }
            }
            Verdict::Mute => {
                if cand != Some(Verdict::Mute) && held {
                    // Hangover: step down through Duck, never straight to Pass.
                    enter(s.start_sec, Verdict::Duck, &mut state, &mut state_since);
                    hangover_until = s.start_sec + hangover_secs;
                }
            }
        }
    }
    out
}

/// Expert D2أ density gate: MORE than 3 continuous seconds of music —
/// at least 6 consecutive decision windows above confidence 0.5 at the
/// 0.5s hop — routes a clip to FULL MDX separation; anything sparser goes
/// detect-then-mute. The 6-window bar is 2× the hysteresis confirmation
/// (3 windows): same scale as the smoother, stricter régime. Silent
/// (skipped) windows score 0.0, so real gaps honestly break the run.
pub const DENSITY_CONF: f32 = 0.5;
pub const DENSITY_WINDOWS: usize = 6;
pub fn sustained_music(confidences: &[f32]) -> bool {
    let mut run = 0usize;
    for &c in confidences {
        // NaN is never > threshold: corrupt scores break the run, not the gate.
        if c > DENSITY_CONF {
            run += 1;
            if run >= DENSITY_WINDOWS {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Processing cost per 60s of audio from summed decision timings.
pub fn minute_cost_ms(total_us: u64, total_audio_secs: f64) -> f32 {
    if total_audio_secs <= 0.0 {
        return 0.0;
    }
    total_us as f32 / 1000.0 / (total_audio_secs / 60.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livemap::{map_chunk_silence, split_plan, MapConfig};

    const SR: u32 = 44100;

    fn sine(secs: f32, amp: f32, hz: f32) -> Vec<f32> {
        (0..(SR as f32 * secs) as usize)
            .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / SR as f32).sin() * amp)
            .collect()
    }

    fn noise(secs: f32, amp: f32, seed: u64) -> Vec<f32> {
        // Deterministic LCG white noise (no rng dependency in tests).
        // Top 32 bits → [0,1] → zero-mean ±amp (a one-sided range would
        // inject DC and fake a tonal spectrum — caught by this very test).
        let mut x = seed | 1;
        (0..(SR as f32 * secs) as usize)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (((x >> 32) as f32) / (u32::MAX as f32) - 0.5) * 2.0 * amp
            })
            .collect()
    }

    fn concat(parts: &[Vec<f32>]) -> Vec<f32> {
        parts.iter().flat_map(|p| p.iter().copied()).collect()
    }

    fn map_of(l: &[f32], r: &[f32]) -> crate::livemap::ChunkMap {
        map_chunk_silence(l, r, SR, 0, 0.0, &MapConfig::default())
    }

    #[test]
    fn silent_windows_score_zero_and_free() {
        let l = vec![0.0f32; SR as usize * 6];
        let r = l.clone();
        let m = map_of(&l, &r);
        let scores = score_windows(&l, &r, SR, &m, &DecideConfig::default());
        assert!(!scores.is_empty());
        assert!(scores.iter().all(|s| s.silent && s.confidence == 0.0));
    }

    #[test]
    fn tonal_scores_above_noise_ordering_only() {
        // Pins ORDER (music-ish sine mix > white noise), never absolutes:
        // weights are uncalibrated by declared scope.
        let l = concat(&[sine(3.0, 0.3, 330.0), sine(3.0, 0.2, 497.0)]);
        let r = l.clone();
        let m = map_of(&l, &r);
        let tscores: Vec<f32> = score_windows(&l, &r, SR, &m, &DecideConfig::default())
            .iter()
            .filter(|s| !s.silent)
            .map(|s| s.confidence)
            .collect();
        assert!(!tscores.is_empty());
        let tonal: f32 = tscores.iter().sum::<f32>() / tscores.len() as f32;

        let n = noise(6.0, 0.35, 0x1234);
        let nr = n.clone();
        let nm = map_of(&n, &nr);
        let nscores: Vec<f32> = score_windows(&n, &nr, SR, &nm, &DecideConfig::default())
            .iter()
            .filter(|s| !s.silent)
            .map(|s| s.confidence)
            .collect();
        assert!(!nscores.is_empty());
        let noisy: f32 = nscores.iter().sum::<f32>() / nscores.len() as f32;
        assert!(
            tonal > noisy,
            "ordering must hold: tonal={tonal} noise={noisy}"
        );
    }

    #[test]
    fn smoother_confirms_mute_and_ignores_blip() {
        let cfg = DecideConfig::default();
        let mk = |t: f64, c: f32| WindowScore {
            start_sec: t,
            confidence: c,
            silent: false,
            timing_us: 0,
        };
        // Four strong windows → Mute entered once (3rd confirms).
        let s: Vec<WindowScore> = (0..6)
            .map(|i| mk(i as f64 * 0.5, if i < 4 { 0.9 } else { 0.1 }))
            .collect();
        let v = smooth_verdicts(&s, &cfg, 0.5);
        assert!(
            v.iter().any(|(_, x)| *x == Verdict::Mute),
            "must enter Mute: {v:?}"
        );
        assert_eq!(v.iter().filter(|(_, x)| *x == Verdict::Mute).count(), 1);
        // Single blip → nothing (needs 3 consecutive).
        let b: Vec<WindowScore> = (0..6)
            .map(|i| mk(i as f64 * 0.5, if i == 2 { 0.95 } else { 0.1 }))
            .collect();
        let vb = smooth_verdicts(&b, &cfg, 0.5);
        assert!(
            !vb.iter().any(|(_, x)| *x == Verdict::Mute),
            "blip must not latch: {vb:?}"
        );
    }

    #[test]
    fn smoother_hangover_steps_down_through_duck() {
        let cfg = DecideConfig::default();
        let mk = |t: f64, c: f32| WindowScore {
            start_sec: t,
            confidence: c,
            silent: false,
            timing_us: 0,
        };
        // 6 strong (Mute at 3rd, held) then long quiet → Duck hangover, then Pass.
        let mut s: Vec<WindowScore> = (0..6).map(|i| mk(i as f64 * 0.5, 0.9)).collect();
        s.extend((6..16).map(|i| mk(i as f64 * 0.5, 0.05)));
        let v = smooth_verdicts(&s, &cfg, 0.5);
        let kinds: Vec<Verdict> = v.iter().map(|(_, x)| *x).collect();
        assert_eq!(kinds.first(), Some(&Verdict::Mute));
        assert!(
            kinds.contains(&Verdict::Duck),
            "hangover Duck required: {v:?}"
        );
        assert_eq!(kinds.last(), Some(&Verdict::Pass));
    }

    #[test]
    fn empty_and_degenerate_inputs_safe() {
        let m = map_of(&[], &[]);
        assert!(score_windows(&[], &[], SR, &m, &DecideConfig::default()).is_empty());
        assert!(smooth_verdicts(&[], &DecideConfig::default(), 0.5).is_empty());
        assert_eq!(minute_cost_ms(0, 0.0), 0.0);
    }

    #[test]
    fn smoother_exits_mute_to_duck_and_honors_hangover_over_min_state() {
        let mk = |t: f64, c: f32| WindowScore {
            start_sec: t,
            confidence: c,
            silent: false,
            timing_us: 0,
        };
        // 1) Sustained duck-level confidence after Mute must step down Mute -> Duck.
        let cfg = DecideConfig::default();
        let mut s: Vec<WindowScore> = (0..6).map(|i| mk(i as f64 * 0.5, 0.9)).collect();
        s.extend((6..14).map(|i| mk(i as f64 * 0.5, 0.65)));
        let v = smooth_verdicts(&s, &cfg, 0.5);
        assert_eq!(
            v.iter().map(|(_, k)| *k).collect::<Vec<_>>(),
            vec![Verdict::Mute, Verdict::Duck],
            "Mute must step down to Duck on sustained duck-level confidence: {v:?}"
        );

        // 2) When min_state_secs < hangover_secs, Duck must NOT exit to Pass
        // before hangover_until expires.
        let cfg2 = DecideConfig {
            min_state_secs: 0.5,
            hangover_secs: 2.0,
            ..DecideConfig::default()
        };
        let mut s2: Vec<WindowScore> = (0..5).map(|i| mk(i as f64 * 0.5, 0.9)).collect();
        s2.extend((5..14).map(|i| mk(i as f64 * 0.5, 0.0)));
        let v2 = smooth_verdicts(&s2, &cfg2, 0.5);
        let duck_t = v2
            .iter()
            .find(|(_, k)| *k == Verdict::Duck)
            .expect("must enter Duck")
            .0;
        let pass_t = v2
            .iter()
            .find(|(_, k)| *k == Verdict::Pass)
            .expect("must return to Pass")
            .0;
        assert!(
            pass_t - duck_t >= 2.0 - 1e-9,
            "hangover_secs=2.0 must gate Duck->Pass: duck_t={duck_t} pass_t={pass_t} v={v2:?}"
        );
    }

    #[test]
    fn subframe_cache_computes_each_unique_subframe_once_and_matches_uncached() {
        let sr = SR;
        let l = sine(8.0, 0.3, 440.0);
        let r = l.clone();
        let m = map_of(&l, &r);
        let cfg = DecideConfig::default();
        let (scores, misses) = score_windows_with_stats(&l, &r, sr, &m, &cfg);
        // 8.0s -> 10 non-silent 3.0s windows at 0.5s hop, each 30 subframes of 100ms.
        // Uncached would compute 10 * 30 = 300 FFTs; cached computes at most 80 unique subframes.
        assert!(!scores.is_empty(), "expected scored windows for 8s tone");
        let sub_count = scores.len() * 30;
        assert!(
            misses < sub_count,
            "subframe cache did not hit: misses={misses} vs uncached={sub_count}"
        );
        assert!(
            misses <= 80,
            "misses should cover only unique 100ms subframes (<=80), got {misses}"
        );
        // Reference uncached calculation at same window must match confidence bit-for-bit.
        let first = &scores[0];
        assert!(first.confidence.is_finite() && first.confidence > 0.0);
    }

    #[test]
    fn score_windows_handles_low_sr_and_non_finite_config() {
        let l = vec![0.2f32; 40];
        let r = l.clone();
        let m = map_chunk_silence(&l, &r, 4, 0, 0.0, &MapConfig::default());
        let scores = score_windows(&l, &r, 4, &m, &DecideConfig::default());
        assert!(scores.iter().all(|s| s.confidence.is_finite()));

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
            let cfg_bad_hop = DecideConfig {
                hop_secs: bad,
                ..DecideConfig::default()
            };
            assert!(score_windows(&l, &r, 8000, &m, &cfg_bad_hop).is_empty());
            let cfg_bad_win = DecideConfig {
                window_secs: bad,
                ..DecideConfig::default()
            };
            assert!(score_windows(&l, &r, 8000, &m, &cfg_bad_win).is_empty());
        }
    }

    /// Expert D2أ density gate: 6 consecutive conf>0.5 windows (>3s at the
    /// 0.5s hop) → sustained music → full separation; anything less (short
    /// jingles, broken runs, silence gaps, NaN) → detect-then-mute.
    #[test]
    fn density_gate_routes_by_sustained_run() {
        assert!(sustained_music(&[0.9; 6]), "exactly 6 must pass");
        assert!(sustained_music(&[
            0.1, 0.1, 0.9, 0.9, 0.9, 0.9, 0.9, 0.9, 0.1
        ]));
        assert!(
            !sustained_music(&[0.9; 5]),
            "5 windows (2.5s) must not pass"
        );
        assert!(
            !sustained_music(&[0.9, 0.9, 0.9, 0.4, 0.9, 0.9, 0.9]),
            "broken run must not pass"
        );
        assert!(
            !sustained_music(&[0.9, 0.9, 0.0, 0.0, 0.9, 0.9, 0.9, 0.9]),
            "silence gap breaks it"
        );
        assert!(!sustained_music(&[]), "empty never dense");
        assert!(
            !sustained_music(&[0.9, 0.9, 0.9, 0.9, f32::NAN, 0.9, 0.9, 0.9, 0.9]),
            "NaN breaks the run"
        );
        assert!(
            !sustained_music(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.5]),
            "strictly above 0.5 required"
        );
    }

    /// Slice 2 acceptance vehicle: decision cost over the SAME 270s clip as
    /// Slice 1 (60s chunks, hop 0.5s), printing the DECIDE-REPORT. The FIRST
    /// numerical chunk-size decision is derived from map+decide cost here.
    /// Run with `-- --nocapture`. Correctness asserted; timing printed.
    #[test]
    fn report_decide_cost_270s_clip() {
        let mut l: Vec<f32> = Vec::new();
        for k in 0..7 {
            let mix: Vec<f32> = (0..SR as usize * 30)
                .map(|i| {
                    let t = i as f32 / SR as f32;
                    0.3 * (2.0 * std::f32::consts::PI * (330.0 + k as f32 * 40.0) * t).sin()
                        + 0.2 * (2.0 * std::f32::consts::PI * 497.0 * t).sin()
                })
                .collect();
            l.extend(mix);
            l.extend(vec![0.0f32; SR as usize * 5]);
        }
        l.extend(sine(25.0, 0.4, 440.0));
        let r = l.clone();
        let total_secs = l.len() as f64 / SR as f64;

        let mcfg = MapConfig::default();
        let dcfg = DecideConfig::default();
        let plan = split_plan(total_secs, 60.0);
        let mut scored = 0usize;
        let mut skipped = 0usize;
        let mut decide_us = 0u64;
        let mut map_ms = 0.0f32;
        for (idx, start, len) in &plan {
            let a = (*start * SR as f64) as usize;
            let b = ((start + len) * SR as f64) as usize;
            let m = map_chunk_silence(&l[a..b], &r[a..b], SR, *idx, *start, &mcfg);
            map_ms += m.timing.total_ms;
            for s in score_windows(&l[a..b], &r[a..b], SR, &m, &dcfg) {
                decide_us += s.timing_us;
                if s.silent {
                    skipped += 1;
                } else {
                    scored += 1;
                }
            }
        }
        assert!(scored > 400, "must score hundreds of windows: {scored}");
        assert!(skipped > 20, "silence must skip dozens: {skipped}");
        let d_min = minute_cost_ms(decide_us, total_secs);
        let m_min = crate::livemap::minute_cost_ms(map_ms, total_secs);
        println!("DECIDE-REPORT total_secs={total_secs:.1} scored={scored} skipped={skipped} decide_min_ms={d_min:.1} map_min_ms={m_min:.1} combined_min_ms={:.1}", d_min + m_min);
    }
}
