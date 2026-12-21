use std::f32::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

pub const VIZ_BANDS: usize = 48;
const FFT_SIZE: usize = 512;

/// Real-time 48-band `rustfft` audio analyzer matching `LunarMusic/renderer/modules/direct-player.js`.
pub struct VizAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    hann: [f32; FFT_SIZE],
    ring: [f32; FFT_SIZE],
    ring_pos: usize,
    filled: usize,
    fft_buf: [Complex<f32>; FFT_SIZE],
    band_ranges: [(usize, usize); VIZ_BANDS],
    eq_norm: [f32; VIZ_BANDS],
}

impl VizAnalyzer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);

        let mut hann = [0.0_f32; FFT_SIZE];
        for (i, w) in hann.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (2.0 * PI * i as f32 / FFT_SIZE as f32).cos());
        }

        // Cava EQ shape for 48-band log distribution (matches direct-player.js lines 57-75)
        let max_bin0 = (FFT_SIZE / 2) as f64;
        let mut band_ranges = [(1usize, 2usize); VIZ_BANDS];
        let mut tmp = [0.0_f64; VIZ_BANDS];
        let mut log_sum = 0.0_f64;
        for i in 0..VIZ_BANDS {
            let lo = (max_bin0.powf(i as f64 / VIZ_BANDS as f64).floor() as usize).max(1);
            let hi =
                (max_bin0.powf((i + 1) as f64 / VIZ_BANDS as f64).floor() as usize).max(lo + 1);
            band_ranges[i] = (lo, hi);
            let freq = 50.0 * 200.0_f64.powf((i + 1) as f64 / VIZ_BANDS as f64);
            let eq = freq.powf(0.85) / ((hi - lo).max(1) as f64);
            tmp[i] = eq;
            log_sum += eq.ln();
        }
        let geo = (log_sum / VIZ_BANDS as f64).exp();
        let mut eq_norm = [1.0_f32; VIZ_BANDS];
        for i in 0..VIZ_BANDS {
            eq_norm[i] = (tmp[i] / geo) as f32;
        }

        Self {
            fft,
            hann,
            ring: [0.0; FFT_SIZE],
            ring_pos: 0,
            filled: 0,
            fft_buf: [Complex::new(0.0, 0.0); FFT_SIZE],
            band_ranges,
            eq_norm,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.ring_pos = 0;
        self.filled = 0;
    }

    /// Pushes mono PCM samples into the rolling 512-sample analysis window.
    pub fn push_samples(&mut self, samples: &[f32]) {
        for &s in samples {
            self.ring[self.ring_pos] = s;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
            if self.filled < FFT_SIZE {
                self.filled += 1;
            }
        }
    }

    /// Computes 48 log-spaced frequency band magnitudes and bass energy.
    pub fn compute_bands(&mut self) -> ([f32; VIZ_BANDS], f32) {
        if self.filled < 64 {
            return ([0.0; VIZ_BANDS], 0.0);
        }

        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            self.fft_buf[i] = Complex::new(self.ring[idx] * self.hann[i], 0.0);
        }

        self.fft.process(&mut self.fft_buf);

        let inv_norm = 2.0 / FFT_SIZE as f32;
        let half = FFT_SIZE / 2;
        let mut bands = [0.0_f32; VIZ_BANDS];
        for i in 0..VIZ_BANDS {
            let (lo, hi) = self.band_ranges[i];
            let hi_clamped = hi.min(half);
            let sum: f32 = self.fft_buf[lo..hi_clamped]
                .iter()
                .map(|c| c.norm() * inv_norm)
                .sum();
            bands[i] = (sum * self.eq_norm[i]).min(3.0);
        }

        let bass = bands[0];
        (bands, bass)
    }
}

impl Default for VizAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viz_analyzer_detects_440hz_tone() {
        let mut viz = VizAnalyzer::new();
        let samples: Vec<f32> = (0..1024)
            .map(|i| (2.0 * PI * 440.0 * i as f32 / 48000.0).sin() * 0.8)
            .collect();
        viz.push_samples(&samples);
        let (bands, _bass) = viz.compute_bands();
        let peak = bands.iter().copied().fold(0.0_f32, f32::max);
        assert!(peak > 0.05, "expected non-zero FFT energy, got peak={peak}");
        // Low bins (around 440Hz -> bin ~5, band ~10..20) should hold the peak
        let peak_idx = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        assert!(peak_idx < 30, "unexpected peak band {peak_idx} for 440Hz");
    }
}
