//! M3 — Song-mode enhancement chain orchestrator.
//!
//! Order (musically deliberate):
//!   1. de-muffle highpass (70 Hz)          — remove separation mud
//!   2. harmonic exciter (+presence)        — "bring it back to life"
//!   3. room reverb (send blend)            — glue/air
//!   4. pingpong delay                      — width
//!   5. compressor                          — consistency
//!   6. silence cut                         — songs shouldn't keep dead air
//!   7. LUFS normalize → −14 LUFS           — streaming loudness
//!   8. look-ahead limiter → −1 dBTP        — transparent ceiling

use std::path::Path;

use crate::{
    dynamics::{Compressor, Limiter},
    filters::{Biquad, Exciter},
    loudness::normalize_to_target,
    reverb_delay::{Freeverb, PingpongDelay},
    silence::{cut_silence_with_ranges, SilenceConfig},
};

pub struct SongEffectsConfig {
    pub highpass_hz: f32,
    pub exciter_amount: f32,
    pub reverb_room: f32,
    pub reverb_mix: f32,
    pub delay_ms: f32,
    pub delay_feedback: f32,
    pub delay_mix: f32,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub target_lufs: f32,
    pub ceiling_db: f32,
    pub silence: SilenceConfig,
}

impl Default for SongEffectsConfig {
    fn default() -> Self {
        Self {
            highpass_hz: 70.0,
            exciter_amount: 0.30,
            reverb_room: 0.45,
            reverb_mix: 0.12,
            delay_ms: 240.0,
            delay_feedback: 0.22,
            delay_mix: 0.10,
            comp_threshold_db: -18.0,
            comp_ratio: 2.5,
            target_lufs: -14.0,
            ceiling_db: -1.0,
            silence: SilenceConfig::default(),
        }
    }
}

/// Apply the full song chain in-place on stereo buffers.
/// `progress` maps 0..1 across the stages and returns false to abort
/// (audit 2026-09-03: cancel used to look dead through the whole DSP phase).
/// Returns kept ranges in SECONDS (for mirroring cuts on the video track).
pub fn enhance_song(
    l: &mut Vec<f32>,
    r: &mut Vec<f32>,
    sr: u32,
    cfg: &SongEffectsConfig,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<(f64, f64)>, String> {
    let s = sr as f32;
    let cancelled = "تم إلغاء المعالجة من قبل المستخدم.".to_string();

    // 1) de-muffle
    let mut hp_l = Biquad::highpass(s, cfg.highpass_hz);
    let mut hp_r = Biquad::highpass(s, cfg.highpass_hz);
    for i in 0..l.len().min(r.len()) {
        l[i] = hp_l.process(l[i]);
        r[i] = hp_r.process(r[i]);
    }
    if !progress(0.05) {
        return Err(cancelled);
    }

    // 2) exciter
    let mut ex_l = Exciter::new(sr, cfg.exciter_amount);
    let mut ex_r = Exciter::new(sr, cfg.exciter_amount);
    for i in 0..l.len().min(r.len()) {
        l[i] = ex_l.process(l[i]);
        r[i] = ex_r.process(r[i]);
    }
    if !progress(0.12) {
        return Err(cancelled);
    }

    // 3+4) space & width
    Freeverb::new(sr, cfg.reverb_room, cfg.reverb_mix).process(l, r);
    if !progress(0.35) {
        return Err(cancelled);
    }
    PingpongDelay::new(sr, cfg.delay_ms, cfg.delay_feedback, cfg.delay_mix).process(l, r);
    if !progress(0.50) {
        return Err(cancelled);
    }

    // 5) dynamics
    Compressor::new(sr, cfg.comp_threshold_db, cfg.comp_ratio).process(l, r);
    if !progress(0.62) {
        return Err(cancelled);
    }

    // 6) silence cut (songs only) — capture ranges for video mirroring.
    // Ranges are computed ONCE and reused for the cut (audit R-5).
    let kept_ranges = crate::silence::compute_kept_ranges(l, r, sr, &cfg.silence);
    let removed = cut_silence_with_ranges(l, r, sr, &cfg.silence, &kept_ranges);
    tracing::info!(target: "dsp", "silence cut removed {:.1}%", removed * 100.0);
    let ranges_sec: Vec<(f64, f64)> = kept_ranges
        .iter()
        .map(|(a, b)| (*a as f64 / s as f64, *b as f64 / s as f64))
        .collect();
    if !progress(0.75) {
        return Err(cancelled);
    }

    // 7) loudness
    let gain_db = normalize_to_target(l, r, sr, cfg.target_lufs);
    tracing::info!(target: "dsp", "loudness gain {gain_db:+.2} dB → {} LUFS", cfg.target_lufs);
    if !progress(0.88) {
        return Err(cancelled);
    }

    // 8) ceiling
    Limiter::new(sr, 5.0, cfg.ceiling_db).process(l, r);
    if !progress(1.0) {
        return Err(cancelled);
    }

    Ok(ranges_sec)
}

/// Convenience wrapper reading/writing WAV files (pipeline stage).
/// Uses O(1)-RAM streaming passes on long files (> ~4 min) so 2-hour tracks
/// don't allocate multi-GB stereo buffers twice.
/// Returns kept ranges in seconds (empty when nothing was cut).
pub fn enhance_song_file(
    wav_path: &Path,
    out_path: &Path,
    cfg: &SongEffectsConfig,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<(f64, f64)>, String> {
    let info = crate::separator::wav_stream_info(wav_path).map_err(|e| e.to_string())?;
    if info.total_frames > crate::segments::STREAM_THRESHOLD_SAMPLES {
        return enhance_song_streaming(wav_path, out_path, cfg, progress);
    }
    let (mut l, mut r, sr) =
        crate::separator::read_wav_stereo(wav_path).map_err(|e| e.to_string())?;
    let ranges = enhance_song(&mut l, &mut r, sr, cfg, progress)?;
    crate::separator::write_wav_stereo_f32_pub(out_path, &l, &r, sr).map_err(|e| e.to_string())?;
    Ok(ranges)
}

struct TempFileGuard(std::path::PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Chunked streaming equivalent of [`enhance_song`] for multi-hour WAVs (~20 MB RAM).
pub fn enhance_song_streaming(
    wav_path: &Path,
    out_path: &Path,
    cfg: &SongEffectsConfig,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<(f64, f64)>, String> {
    let info = crate::separator::wav_stream_info(wav_path).map_err(|e| e.to_string())?;
    let sr = info.sample_rate;
    let total_frames = info.total_frames;
    let cancelled = crate::pipeline::CANCELLED_BY_USER.to_string();
    if total_frames == 0 {
        crate::separator::WavStreamWriter::create_stereo_f32(out_path, sr, Some(0))
            .map_err(|e| e.to_string())?
            .finalize()
            .map_err(|e| e.to_string())?;
        return Ok(Vec::new());
    }

    let s = sr as f32;
    let block_frames = (sr as usize * 60).max(4096);
    let stage1_path = out_path.with_extension("hl_stage1.tmp.wav");
    let _stage1_guard = TempFileGuard(stage1_path.clone());

    // Pass 1: de-muffle + exciter + reverb + delay + compressor -> stage1 WAV + RMS windows
    let mut hp_l = Biquad::highpass(s, cfg.highpass_hz);
    let mut hp_r = Biquad::highpass(s, cfg.highpass_hz);
    let mut ex_l = Exciter::new(sr, cfg.exciter_amount);
    let mut ex_r = Exciter::new(sr, cfg.exciter_amount);
    let mut reverb = Freeverb::new(sr, cfg.reverb_room, cfg.reverb_mix);
    let mut delay = PingpongDelay::new(sr, cfg.delay_ms, cfg.delay_feedback, cfg.delay_mix);
    let mut comp = Compressor::new(sr, cfg.comp_threshold_db, cfg.comp_ratio);
    let win = (sr as usize / 20).max(64);
    let mut rms = crate::silence::StreamingRms::new(win);
    let mut stage1_writer =
        crate::separator::WavStreamWriter::create_stereo_f32(&stage1_path, sr, Some(total_frames))
            .map_err(|e| e.to_string())?;

    let mut pos = 0usize;
    while pos < total_frames {
        let count = block_frames.min(total_frames - pos);
        let (mut l, mut r, _) =
            crate::separator::read_wav_range(wav_path, pos, count).map_err(|e| e.to_string())?;
        let n = l.len().min(r.len());
        for i in 0..n {
            l[i] = ex_l.process(hp_l.process(l[i]));
            r[i] = ex_r.process(hp_r.process(r[i]));
        }
        reverb.process(&mut l, &mut r);
        delay.process(&mut l, &mut r);
        comp.process(&mut l, &mut r);
        rms.push(&l, &r);
        stage1_writer
            .write_chunk(&l, &r)
            .map_err(|e| e.to_string())?;
        pos += count;
        let frac = pos as f32 / total_frames as f32;
        if !progress(frac * 0.55) {
            return Err(cancelled);
        }
    }
    stage1_writer.finalize().map_err(|e| e.to_string())?;

    // Derive silence-cut kept ranges from complete window RMS statistics.
    let rms_vec = rms.finish();
    let kept_ranges =
        crate::silence::kept_ranges_from_rms(&rms_vec, total_frames, sr, &cfg.silence);
    let ranges_sec: Vec<(f64, f64)> = kept_ranges
        .iter()
        .map(|(a, b)| (*a as f64 / s as f64, *b as f64 / s as f64))
        .collect();
    let active_ranges: Vec<(usize, usize)> = if kept_ranges.is_empty() {
        vec![(0, total_frames)]
    } else {
        kept_ranges
            .iter()
            .filter_map(|&(a, b)| {
                let s0 = a.min(total_frames);
                let e0 = b.min(total_frames);
                (e0 > s0).then_some((s0, e0))
            })
            .collect()
    };
    let fade = (cfg.silence.fade_ms as usize * sr as usize / 1000).max(2);
    let total_kept_frames: usize = active_ranges.iter().map(|(a, b)| b - a).sum();

    // Pass 2: measure ITU-R BS.1770 integrated loudness across kept+faded spans.
    let mut lufs_meter = crate::loudness::StreamingLufs::new(sr);
    let mut seen_kept = 0usize;
    let apply_cuts = !ranges_sec.is_empty();
    for (idx, &(a, b)) in active_ranges.iter().enumerate() {
        let range_len = b - a;
        let head = fade.min(range_len);
        let apply_in = apply_cuts && idx > 0;
        let apply_out = apply_cuts && idx + 1 < active_ranges.len();
        let mut off = 0usize;
        while off < range_len {
            let count = block_frames.min(range_len - off);
            let (mut l, mut r, _) = crate::separator::read_wav_range(&stage1_path, a + off, count)
                .map_err(|e| e.to_string())?;
            crate::silence::apply_cut_fade(
                &mut l, &mut r, off, range_len, apply_in, apply_out, head,
            );
            lufs_meter.push(&l, &r);
            off += count;
            seen_kept += count;
            let frac = seen_kept as f32 / total_kept_frames.max(1) as f32;
            if !progress(0.55 + frac * 0.23) {
                return Err(cancelled);
            }
        }
    }
    let measured = lufs_meter.finish();
    let gain = if !measured.is_finite() || measured <= -69.9 {
        tracing::warn!(target: "dsp", "loudness measurement silent ({measured}) — skipping normalize");
        1.0
    } else {
        let gain_db = (cfg.target_lufs - measured).min(crate::loudness::MAX_NORMALIZE_GAIN_DB);
        tracing::info!(target: "dsp", "loudness gain {gain_db:+.2} dB → {} LUFS", cfg.target_lufs);
        10f32.powf(gain_db / 20.0)
    };
    if !progress(0.78) {
        return Err(cancelled);
    }

    // Pass 3: apply fades + loudness gain + continuous look-ahead limiter -> out_path.
    let mut limiter = Limiter::new(sr, 5.0, cfg.ceiling_db);
    let mut out_writer =
        crate::separator::WavStreamWriter::create_stereo_f32(out_path, sr, Some(total_kept_frames))
            .map_err(|e| e.to_string())?;
    let mut written_kept = 0usize;
    for (idx, &(a, b)) in active_ranges.iter().enumerate() {
        let range_len = b - a;
        let head = fade.min(range_len);
        let apply_in = apply_cuts && idx > 0;
        let apply_out = apply_cuts && idx + 1 < active_ranges.len();
        let mut off = 0usize;
        while off < range_len {
            let count = block_frames.min(range_len - off);
            let (mut l, mut r, _) = crate::separator::read_wav_range(&stage1_path, a + off, count)
                .map_err(|e| e.to_string())?;
            crate::silence::apply_cut_fade(
                &mut l, &mut r, off, range_len, apply_in, apply_out, head,
            );
            for v in l.iter_mut().chain(r.iter_mut()) {
                *v *= gain;
            }
            limiter.process(&mut l, &mut r);
            out_writer.write_chunk(&l, &r).map_err(|e| e.to_string())?;
            off += count;
            written_kept += count;
            let frac = written_kept as f32 / total_kept_frames.max(1) as f32;
            if !progress(0.78 + frac * 0.21) {
                return Err(cancelled);
            }
        }
    }
    out_writer.finalize().map_err(|e| e.to_string())?;
    if !progress(1.0) {
        return Err(cancelled);
    }
    Ok(ranges_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo_tone(sr: u32, secs: f32, amp: f32) -> (Vec<f32>, Vec<f32>) {
        let v: Vec<f32> = (0..(sr as f32 * secs) as usize)
            .map(|i| (2.0 * std::f32::consts::PI * 660.0 * i as f32 / sr as f32).sin() * amp)
            .collect();
        (v.clone(), v.clone())
    }

    #[test]
    fn full_chain_stays_finite_and_hits_target() {
        let sr = 44100u32;
        let (mut l, mut r) = stereo_tone(sr, 4.0, 0.5);
        enhance_song(&mut l, &mut r, sr, &SongEffectsConfig::default(), &|_| true).expect("chain");

        assert_eq!(l.len(), r.len());
        assert!(l.iter().all(|v| v.is_finite()));
        let peak = l.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= 0.9 + 0.02, "limiter ceiling violated: {peak}");
        let lufs = crate::loudness::integrated_lufs(&l, &r, sr);
        assert!((lufs - (-14.0)).abs() < 1.2, "post-chain loudness {lufs}");
    }

    /// Audit 2026-09-03: DSP must honor cancel between stages.
    #[test]
    fn enhance_song_honors_cancel() {
        let sr = 44100u32;
        let (mut l, mut r) = stereo_tone(sr, 4.0, 0.5);
        let r = enhance_song(&mut l, &mut r, sr, &SongEffectsConfig::default(), &|_| {
            false
        });
        assert!(r.is_err(), "immediate cancel must abort the chain");
    }

    #[test]
    fn streaming_enhance_matches_in_memory_and_cleans_stage1_on_cancel() {
        let sr = 44100u32;
        let (mut l, mut r) = stereo_tone(sr, 2.0, 0.4);
        l.extend(std::iter::repeat_n(0.0f32, sr as usize * 2));
        r.extend(std::iter::repeat_n(0.0f32, sr as usize * 2));
        let (l2, r2) = stereo_tone(sr, 2.0, 0.35);
        l.extend(l2);
        r.extend(r2);

        let dir = std::env::temp_dir().join(format!(
            "hl_effects_stream_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let in_wav = dir.join("in.wav");
        let out_wav = dir.join("out.wav");
        crate::separator::write_wav_stereo_f32_pub(&in_wav, &l, &r, sr).unwrap();

        let cfg = SongEffectsConfig::default();
        let (mut mem_l, mut mem_r) = (l.clone(), r.clone());
        let expected_ranges = enhance_song(&mut mem_l, &mut mem_r, sr, &cfg, &|_| true).unwrap();
        let streamed_ranges = enhance_song_streaming(&in_wav, &out_wav, &cfg, &|_| true).unwrap();
        assert_eq!(streamed_ranges, expected_ranges);
        assert!(
            !out_wav.with_extension("hl_stage1.tmp.wav").exists(),
            "stage1 temp file must be cleaned up"
        );

        let (got_l, got_r, got_sr) = crate::separator::read_wav_stereo(&out_wav).unwrap();
        assert_eq!(got_sr, sr);
        assert_eq!(got_l.len(), mem_l.len());
        let max_diff = got_l
            .iter()
            .zip(mem_l.iter())
            .chain(got_r.iter().zip(mem_r.iter()))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "streaming parity diff too high: {max_diff}"
        );

        let cancel_out = dir.join("cancel.wav");
        assert!(enhance_song_streaming(&in_wav, &cancel_out, &cfg, &|p| p < 0.6).is_err());
        assert!(
            !cancel_out.with_extension("hl_stage1.tmp.wav").exists(),
            "cancelled streaming enhance must remove stage1 temp file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
