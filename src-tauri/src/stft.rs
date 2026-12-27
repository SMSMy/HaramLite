//! STFT / ISTFT — surgical port of `uvr_lib_v5/stft.py` semantics
//! (torch.stft / torch.istft with center=True, reflect padding, periodic Hann).
//!
//! Upgraded from complex `rustfft` to `realfft` with reusable buffers inside
//! `StftPlan` and flat zero-allocation helpers (`forward_into_flat` /
//! `inverse_from_flat`) for `MdxSession::run_model`.
//!
//! CRITICAL: `realfft` requires Hermitian-conjugate bins (`im[0] = 0`,
//! `im[N_BINS - 1] = 0`) and zeroed bins `DIM_F..N_BINS` before every inverse
//! call. `realfft`'s `ComplexToReal` already applies Hermitian weighting
//! (DC and Nyquist once, AC bins twice — matching `torch.istft`), so no extra
//! ×2 factor is applied.

use std::sync::Arc;

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex;

pub const N_FFT: usize = 7680;
pub const HOP: usize = 1024;
pub const TRIM: usize = N_FFT / 2; // 3840
pub const DIM_F: usize = 3072;
pub const N_BINS: usize = N_FFT / 2 + 1; // 3841

/// torch hann_window(periodic=True)
fn hann_periodic(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5f32 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos())
        .collect()
}

/// torch F.pad(x, (pad,pad), 'reflect') — edge-exclusive mirror.
fn reflect_pad(data: &[f32], pad: usize) -> Vec<f32> {
    let len = data.len() as isize;
    let src = |idx: isize| data[idx.rem_euclid((2 * len - 2).max(1)) as usize];
    let mut out = Vec::with_capacity(data.len() + 2 * pad);
    for k in (1..=pad).rev() {
        out.push(src(k as isize));
    }
    out.extend_from_slice(data);
    for k in 0..pad {
        out.push(src(len - 2 - k as isize));
    }
    out
}

pub struct StftPlan {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    time_buf: Vec<f32>,
    spec_buf: Vec<Complex<f32>>,
    fwd_scratch: Vec<Complex<f32>>,
    inv_scratch: Vec<Complex<f32>>,
    acc_buf: Vec<f32>,
    env_buf: Vec<f32>,
}

impl Default for StftPlan {
    fn default() -> Self {
        Self::new()
    }
}

impl StftPlan {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(N_FFT);
        let inverse = planner.plan_fft_inverse(N_FFT);
        let fwd_len = forward.get_scratch_len();
        let inv_len = inverse.get_scratch_len();
        Self {
            forward,
            inverse,
            window: hann_periodic(N_FFT),
            time_buf: vec![0.0f32; N_FFT],
            spec_buf: vec![Complex::new(0.0, 0.0); N_BINS],
            fwd_scratch: vec![Complex::new(0.0, 0.0); fwd_len],
            inv_scratch: vec![Complex::new(0.0, 0.0); inv_len],
            acc_buf: Vec::new(),
            env_buf: Vec::new(),
        }
    }

    /// Forward STFT of one channel into flat row-major buffers `re_out` / `im_out`
    /// of shape `[DIM_F][frames]` (index = `f * frames + t`). Bins below
    /// `zero_low_bins` (3 in UVR5) are written as `0.0` without an extra pass.
    pub fn forward_into_flat(
        &mut self,
        channel: &[f32],
        frames: usize,
        re_out: &mut [f32],
        im_out: &mut [f32],
        zero_low_bins: usize,
    ) {
        let pad = TRIM.min(channel.len().saturating_sub(1));
        let padded = reflect_pad(channel, pad);
        let bins_to_write = DIM_F.min(N_BINS);
        let low = zero_low_bins.min(bins_to_write);

        for t in 0..frames {
            let start = t * HOP;
            for n in 0..N_FFT {
                let idx = start + n;
                let s = if idx < padded.len() { padded[idx] } else { 0.0 };
                self.time_buf[n] = s * self.window[n];
            }
            self.forward
                .process_with_scratch(
                    &mut self.time_buf,
                    &mut self.spec_buf,
                    &mut self.fwd_scratch,
                )
                .expect("realfft forward buffers match N_FFT/N_BINS");
            for f in 0..low {
                re_out[f * frames + t] = 0.0;
                im_out[f * frames + t] = 0.0;
            }
            for f in low..bins_to_write {
                re_out[f * frames + t] = self.spec_buf[f].re;
                im_out[f * frames + t] = self.spec_buf[f].im;
            }
        }
    }

    /// Inverse STFT from flat row-major one-sided spectra `spec_re` / `spec_im`
    /// of shape `[DIM_F][frames]`. Returns `frames.saturating_sub(1) * HOP` samples.
    pub fn inverse_from_flat(
        &mut self,
        spec_re: &[f32],
        spec_im: &[f32],
        frames: usize,
    ) -> Vec<f32> {
        let out_len = frames.saturating_sub(1) * HOP;
        let total = out_len + N_FFT;
        self.acc_buf.clear();
        self.acc_buf.resize(total, 0.0);
        self.env_buf.clear();
        self.env_buf.resize(total, 0.0);

        let bins_read = DIM_F.min(N_BINS);
        let inv_n = 1.0f32 / N_FFT as f32;

        for t in 0..frames {
            for f in 0..bins_read {
                self.spec_buf[f] = Complex::new(spec_re[f * frames + t], spec_im[f * frames + t]);
            }
            for f in bins_read..N_BINS {
                self.spec_buf[f] = Complex::new(0.0, 0.0);
            }
            // realfft requires DC and Nyquist bins to have zero imaginary part.
            self.spec_buf[0].im = 0.0;
            self.spec_buf[N_BINS - 1].im = 0.0;

            self.inverse
                .process_with_scratch(
                    &mut self.spec_buf,
                    &mut self.time_buf,
                    &mut self.inv_scratch,
                )
                .expect("realfft inverse buffers Hermitian-valid");

            let base = t * HOP;
            for n in 0..N_FFT {
                self.acc_buf[base + n] += self.time_buf[n] * inv_n * self.window[n];
                self.env_buf[base + n] += self.window[n] * self.window[n];
            }
        }

        (TRIM..TRIM + out_len)
            .map(|i| {
                let e = self.env_buf[i];
                if e > 1e-9 {
                    self.acc_buf[i] / e
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// Forward STFT of one channel.
    /// Returns (re, im) each [DIM_F][frames]; frames = len/HOP + 1
    /// (valid when len % HOP == 0, guaranteed by the demix chunking).
    #[cfg(test)]
    pub fn forward(&self, channel: &[f32]) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
        let pad = TRIM.min(channel.len().saturating_sub(1));
        let padded = reflect_pad(channel, pad);
        let frames = channel.len() / HOP + 1;

        let mut re = vec![vec![0.0f32; frames]; DIM_F];
        let mut im = vec![vec![0.0f32; frames]; DIM_F];
        let mut time_buf = vec![0.0f32; N_FFT];
        let mut spec_buf = vec![Complex::new(0.0, 0.0); N_BINS];
        let mut scratch = vec![Complex::new(0.0, 0.0); self.forward.get_scratch_len()];

        for t in 0..frames {
            let start = t * HOP;
            for (n, slot) in time_buf.iter_mut().enumerate() {
                let idx = start + n;
                let s = if idx < padded.len() { padded[idx] } else { 0.0 };
                *slot = s * self.window[n];
            }
            self.forward
                .process_with_scratch(&mut time_buf, &mut spec_buf, &mut scratch)
                .expect("realfft forward buffers match N_FFT/N_BINS");
            for f in 0..DIM_F.min(N_BINS) {
                re[f][t] = spec_buf[f].re;
                im[f][t] = spec_buf[f].im;
            }
        }
        (re, im)
    }

    /// Inverse STFT. `spec_re/spec_im`: [DIM_F][frames] one-sided spectrum.
    /// Returns exactly `(frames-1)*HOP` samples (torch.istft center=True).
    #[cfg(test)]
    pub fn inverse(&self, spec_re: &[Vec<f32>], spec_im: &[Vec<f32>], frames: usize) -> Vec<f32> {
        // `frames` is caller-supplied (`separator.rs` derives it from DIM_T), and
        // 0 is a value a caller reaches for an empty chunk. `frames - 1` must not
        // be evaluated below zero: in a debug build it aborts the process, and in
        // release the wrap silently decides both the allocation size and the
        // returned length. frames=1 keeps `(1-1)*HOP = 0`, byte for byte as before.
        let out_len = frames.saturating_sub(1) * HOP;
        let total = out_len + N_FFT;
        let mut acc = vec![0.0f32; total];
        let mut env = vec![0.0f32; total];

        let mut spec_buf = vec![Complex::new(0.0, 0.0); N_BINS];
        let mut time_buf = vec![0.0f32; N_FFT];
        let mut scratch = vec![Complex::new(0.0, 0.0); self.inverse.get_scratch_len()];
        let inv_n = 1.0f32 / N_FFT as f32;
        let bins_read = DIM_F.min(N_BINS);

        for t in 0..frames {
            for f in 0..bins_read {
                spec_buf[f] = Complex::new(spec_re[f][t], spec_im[f][t]);
            }
            for slot in spec_buf.iter_mut().skip(bins_read) {
                *slot = Complex::new(0.0, 0.0);
            }
            spec_buf[0].im = 0.0;
            spec_buf[N_BINS - 1].im = 0.0;

            self.inverse
                .process_with_scratch(&mut spec_buf, &mut time_buf, &mut scratch)
                .expect("realfft inverse buffers Hermitian-valid");

            let base = t * HOP;
            for (n, slot) in time_buf.iter().enumerate() {
                acc[base + n] += slot * inv_n * self.window[n];
                env[base + n] += self.window[n] * self.window[n];
            }
        }

        (TRIM..TRIM + out_len)
            .map(|i| if env[i] > 1e-9 { acc[i] / env[i] } else { 0.0 })
            .collect()
    }

    /// Full forward→inverse identity check helper (test-only).
    #[cfg(test)]
    pub fn round_trip(&self, x: &[f32]) -> Vec<f32> {
        let (re, im) = self.forward(x);
        let frames = x.len() / HOP + 1;
        self.inverse(&re, &im, frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stft_istft_round_trip_is_faithful_interior() {
        let plan = StftPlan::new();
        // length divisible by hop → exact frame math
        let len = HOP * 255; // 261120 like a real chunk
        let x: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / 44100.0;
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 1320.0 * t).cos()
            })
            .collect();

        let y = plan.round_trip(&x);
        assert_eq!(y.len(), len, "istft must return (T-1)*hop samples");

        let bad = y.iter().filter(|v| !v.is_finite()).count();
        assert_eq!(bad, 0, "non-finite outputs: {bad}");

        let mut max_err: f32 = 0.0;
        let mut worst = 0usize;
        for i in (TRIM..len - TRIM).step_by(7) {
            let e = (x[i] - y[i]).abs();
            if e > max_err {
                max_err = e;
                worst = i;
            }
        }
        let band = |a: usize, b: usize| -> f32 {
            (a..b)
                .step_by(11)
                .map(|i| (x[i] - y[i]).abs())
                .fold(0.0f32, f32::max)
        };
        assert!(
            max_err < 2e-3,
            "round-trip error {max_err} at i={worst} (offset_from_trim={}) bands: start={} mid={} end={}",
            worst - TRIM,
            band(TRIM, TRIM + 20000),
            band(len / 2 - 10000, len / 2 + 10000),
            band(len - TRIM - 20000, len - TRIM)
        );
    }

    #[test]
    fn flat_forward_inverse_roundtrip_matches_and_zeroes_low_bins() {
        let mut plan = StftPlan::new();
        let len = HOP * 128;
        let x: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / 44100.0;
                0.35 * (2.0 * std::f32::consts::PI * 523.25 * t).sin()
                    + 0.15 * (2.0 * std::f32::consts::PI * 2093.0 * t).cos()
            })
            .collect();
        let frames = len / HOP + 1;
        let mut re = vec![0.0f32; DIM_F * frames];
        let mut im = vec![0.0f32; DIM_F * frames];
        plan.forward_into_flat(&x, frames, &mut re, &mut im, 3);

        // Bins 0..3 must be zeroed exactly.
        for f in 0..3 {
            for t in 0..frames {
                assert_eq!(re[f * frames + t], 0.0);
                assert_eq!(im[f * frames + t], 0.0);
            }
        }

        let y = plan.inverse_from_flat(&re, &im, frames);
        assert_eq!(y.len(), len);
        assert!(y.iter().all(|v| v.is_finite()));

        let max_err = (TRIM..len - TRIM)
            .step_by(7)
            .map(|i| (x[i] - y[i]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_err < 2e-3,
            "flat round-trip error {max_err} exceeded 2e-3"
        );
        // frames=0 and frames=1 safe on flat path too.
        assert!(plan.inverse_from_flat(&re, &im, 0).is_empty());
        assert!(plan.inverse_from_flat(&re, &im, 1).is_empty());
    }

    #[test]
    fn inverse_of_forward_stays_finite_many_frames() {
        let plan = StftPlan::new();
        let win: Vec<f32> = (0..N_FFT)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N_FFT as f32).cos())
            .collect();

        for t in 0..40usize {
            let input: Vec<f32> = (0..N_FFT)
                .map(|n| ((t * HOP + n) as f32 * 0.01).sin() * win[n])
                .collect();
            let (re, im) = plan.forward(&input);
            let frames = input.len() / HOP + 1;
            let y = plan.inverse(&re, &im, frames);
            assert!(y.iter().all(|v| v.is_finite()), "t={t} produced non-finite");
        }
    }

    /// `frames` is a caller-supplied count (`separator.rs` derives it from
    /// `DIM_T`), so 0 is a value a caller can arrive at for an empty chunk.
    /// `inverse` computes `(frames - 1) * HOP`, which must not be evaluated
    /// below zero: in a debug build it aborts the process, and in release the
    /// wrap silently decides both the allocation size and the returned length.
    #[test]
    fn inverse_with_zero_frames_must_not_underflow() {
        let plan = StftPlan::new();
        let re: Vec<Vec<f32>> = vec![vec![0.0f32; 1]; DIM_F];
        let im = re.clone();

        // Control: the same buffers with the smallest legal frame count are
        // answered — so the failure below comes from `frames` alone, not from
        // malformed input.
        let control = plan.inverse(&re, &im, 1);
        assert!(
            control.is_empty(),
            "frames=1 must return (1-1)*HOP = 0 samples, got {}",
            control.len()
        );

        // Subject: frames = 0 (empty chunk).
        let y = plan.inverse(&re, &im, 0);
        assert!(
            y.is_empty(),
            "frames=0 must yield no samples, got {}",
            y.len()
        );
    }
}

#[cfg(test)]
mod spectral_purity {
    use super::*;

    #[test]
    fn tone_at_bin_k_lands_in_expected_bins() {
        let plan = StftPlan::new();
        let len = HOP * 255;
        let k = 76usize;
        let x: Vec<f32> = (0..len)
            .map(|n| (2.0 * std::f32::consts::PI * k as f32 * n as f32 / N_FFT as f32).sin())
            .collect();
        let (re, im) = plan.forward(&x);
        let t = 128;

        let mut peaks: Vec<(usize, f32)> = (0..DIM_F)
            .map(|f| {
                let m = (re[f][t] * re[f][t] + im[f][t] * im[f][t]).sqrt();
                (f, m)
            })
            .collect();
        peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        assert!(
            peaks[0].0.abs_diff(k) <= 1 || peaks[0].0.abs_diff(N_FFT - k) <= 1,
            "energy leaked: dominant bin {}",
            peaks[0].0
        );
    }
}
