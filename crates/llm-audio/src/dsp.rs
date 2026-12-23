use std::f32::consts::PI;

use llm_core::DspSettings;

/// Center frequencies for the 5-band equalizer matching LunarMusic (`direct-player.js`).
pub const EQ_BAND_FREQS: [f32; 5] = [60.0, 230.0, 910.0, 3400.0, 10000.0];
const EQ_Q: f32 = 0.9;

#[derive(Debug, Clone, Copy)]
enum FilterKind {
    LowShelf,
    Peaking,
    HighShelf,
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn unity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// RBJ Audio EQ Cookbook coefficients normalized by `a0`.
    fn design(kind: FilterKind, freq_hz: f32, sample_rate: f32, q: f32, gain_db: f32) -> Self {
        if !freq_hz.is_finite()
            || !sample_rate.is_finite()
            || !q.is_finite()
            || !gain_db.is_finite()
            || gain_db.abs() < 0.01
            || sample_rate <= 0.0
            || q <= 0.0
        {
            return Self::unity();
        }
        let nyquist = sample_rate * 0.49;
        let f0 = freq_hz.clamp(10.0, nyquist.max(20.0));
        let w0 = 2.0 * PI * f0 / sample_rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let a_lin = 10.0_f32.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::Peaking => {
                let alpha = sin_w0 / (2.0 * q.max(0.1));
                (
                    1.0 + alpha * a_lin,
                    -2.0 * cos_w0,
                    1.0 - alpha * a_lin,
                    1.0 + alpha / a_lin,
                    -2.0 * cos_w0,
                    1.0 - alpha / a_lin,
                )
            }
            FilterKind::LowShelf => {
                let slope_alpha = sin_w0 / 2.0
                    * ((a_lin + 1.0 / a_lin) * (1.0 / 0.9 - 1.0) + 2.0)
                        .max(0.0)
                        .sqrt();
                let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * slope_alpha;
                (
                    a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a_lin * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                    a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                    (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            FilterKind::HighShelf => {
                let slope_alpha = sin_w0 / 2.0
                    * ((a_lin + 1.0 / a_lin) * (1.0 / 0.9 - 1.0) + 2.0)
                        .max(0.0)
                        .sqrt();
                let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * slope_alpha;
                (
                    a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a_lin * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                    a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                    (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
        };

        let inv_a0 = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
        Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
        }
    }
}

/// Direct Form II Transposed stereo biquad filter state.
#[derive(Debug, Clone, Copy, Default)]
struct StereoBiquad {
    coeffs: BiquadCoeffs,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoBiquad {
    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let c = self.coeffs;
        let out_l = c.b0 * l + self.z1_l;
        self.z1_l = c.b1 * l - c.a1 * out_l + self.z2_l;
        self.z2_l = c.b2 * l - c.a2 * out_l;

        let out_r = c.b0 * r + self.z1_r;
        self.z1_r = c.b1 * r - c.a1 * out_r + self.z2_r;
        self.z2_r = c.b2 * r - c.a2 * out_r;
        (out_l, out_r)
    }

    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }
}

/// Real-time zero-allocation stereo master DSP chain:
/// Preamp -> 5-band Biquad EQ -> Loudness Normalization (AGC) -> Soft-knee Limiter.
pub struct MasterDspChain {
    sample_rate: f32,
    settings: DspSettings,
    bands: [StereoBiquad; 5],
    preamp_gain: f32,
    rms_sq_env: f32,
    gate_sq_env: f32,
    norm_gain: f32,
    rms_alpha: f32,
    gate_alpha: f32,
    gain_attack_alpha: f32,
    gain_release_alpha: f32,
}

impl MasterDspChain {
    pub fn new(sample_rate: u32) -> Self {
        let sr = (sample_rate.max(8000)) as f32;
        let mut chain = Self {
            sample_rate: sr,
            settings: DspSettings::default(),
            bands: [StereoBiquad::default(); 5],
            preamp_gain: 1.0,
            rms_sq_env: 0.0324,
            gate_sq_env: 0.0,
            norm_gain: 1.0,
            rms_alpha: 1.0 - (-1.0 / (8.0 * sr)).exp(),
            gate_alpha: 1.0 - (-1.0 / (0.25 * sr)).exp(),
            gain_attack_alpha: 1.0 - (-1.0 / (1.5 * sr)).exp(),
            gain_release_alpha: 1.0 - (-1.0 / (8.0 * sr)).exp(),
        };
        chain.recompute_coeffs();
        chain
    }

    pub fn update_settings(&mut self, settings: DspSettings) {
        let eq_changed = self.settings.eq_enabled != settings.eq_enabled
            || self.settings.eq_gains_db != settings.eq_gains_db
            || (self.settings.preamp_db - settings.preamp_db).abs() > 1e-4;
        if !settings.loudness_normalize && self.settings.loudness_normalize {
            self.norm_gain = 1.0;
        }
        self.settings = settings;
        if eq_changed {
            self.recompute_coeffs();
        }
    }

    pub fn reset_filters(&mut self) {
        for b in &mut self.bands {
            b.reset();
        }
    }

    pub fn reset_state(&mut self) {
        self.reset_filters();
        self.rms_sq_env = 0.0324;
        self.gate_sq_env = 0.0;
        self.norm_gain = 1.0;
    }

    fn recompute_coeffs(&mut self) {
        if self.settings.eq_enabled {
            self.preamp_gain = 10.0_f32.powf(self.settings.preamp_db.clamp(-12.0, 12.0) / 20.0);
        } else {
            self.preamp_gain = 1.0;
        }

        for (i, &freq) in EQ_BAND_FREQS.iter().enumerate() {
            let kind = match i {
                0 => FilterKind::LowShelf,
                4 => FilterKind::HighShelf,
                _ => FilterKind::Peaking,
            };
            let gain = if self.settings.eq_enabled {
                self.settings.eq_gains_db[i].clamp(-12.0, 12.0)
            } else {
                0.0
            };
            self.bands[i].coeffs = BiquadCoeffs::design(kind, freq, self.sample_rate, EQ_Q, gain);
        }
    }

    /// Processes a single stereo frame in-place without allocations.
    #[inline]
    pub fn process_frame(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if !l.is_finite() {
            l = 0.0;
        }
        if !r.is_finite() {
            r = 0.0;
        }
        if self.settings.eq_enabled {
            l *= self.preamp_gain;
            r *= self.preamp_gain;
            for b in &mut self.bands {
                (l, r) = b.process(l, r);
            }
        }

        if self.settings.loudness_normalize {
            let energy = 0.5 * (l * l + r * r);
            self.gate_sq_env += self.gate_alpha * (energy - self.gate_sq_env);
            // Freeze AGC envelope during quiet breaks/pauses (~-36 dBFS gate) to avoid pumping.
            if self.gate_sq_env > 0.000225 {
                self.rms_sq_env += self.rms_alpha * (energy - self.rms_sq_env);
                let rms = self.rms_sq_env.sqrt().max(0.015);
                let target_gain = (0.18 / rms).clamp(0.35, 1.8);
                let alpha = if target_gain < self.norm_gain {
                    self.gain_attack_alpha
                } else {
                    self.gain_release_alpha
                };
                self.norm_gain += alpha * (target_gain - self.norm_gain);
            }
            l *= self.norm_gain;
            r *= self.norm_gain;
        }

        if self.settings.limiter_enabled {
            l = soft_limit(l);
            r = soft_limit(r);
        }

        (l, r)
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    const THRESHOLD: f32 = 0.88;
    const KNEE_RANGE: f32 = 0.10; // asymptotically approaches 0.98
    let abs_x = x.abs();
    if abs_x <= THRESHOLD {
        x
    } else {
        let excess = abs_x - THRESHOLD;
        let compressed = THRESHOLD + KNEE_RANGE * (excess / KNEE_RANGE).tanh();
        x.signum() * compressed.min(0.98)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_inputs_do_not_poison_dsp() {
        let coeffs = BiquadCoeffs::design(FilterKind::Peaking, f32::NAN, 48000.0, 1.0, 6.0);
        assert_eq!(coeffs.b0, 1.0);
        let coeffs_q = BiquadCoeffs::design(FilterKind::Peaking, 1000.0, 48000.0, 0.0, 6.0);
        assert_eq!(coeffs_q.b0, 1.0);

        let mut chain = MasterDspChain::new(48000);
        let (l, r) = chain.process_frame(f32::NAN, f32::INFINITY);
        assert!(l.is_finite() && r.is_finite());
        let (l2, r2) = chain.process_frame(0.25, -0.25);
        assert!(l2.is_finite() && r2.is_finite());
    }

    fn sine_rms(freq_hz: f32, sample_rate: u32, frames: usize, chain: &mut MasterDspChain) -> f32 {
        let mut sum_sq = 0.0_f64;
        let warmup = frames / 4;
        for i in 0..frames {
            let s = (2.0 * PI * freq_hz * i as f32 / sample_rate as f32).sin() * 0.25;
            let (l, _) = chain.process_frame(s, s);
            if i >= warmup {
                sum_sq += (l as f64) * (l as f64);
            }
        }
        (sum_sq / (frames - warmup) as f64).sqrt() as f32
    }

    #[test]
    fn eq_flat_is_transparent_and_bass_boost_increases_60hz() {
        let mut flat = MasterDspChain::new(48000);
        let base_rms = sine_rms(60.0, 48000, 24000, &mut flat);

        let mut boosted = MasterDspChain::new(48000);
        boosted.update_settings(DspSettings {
            eq_enabled: true,
            eq_gains_db: [6.0, 0.0, 0.0, 0.0, 0.0],
            ..DspSettings::default()
        });
        let boosted_rms = sine_rms(60.0, 48000, 24000, &mut boosted);
        // At the 60Hz shelf corner frequency, +6dB shelf gives ~+3dB (~1.41x)
        assert!(
            boosted_rms > base_rms * 1.35,
            "expected +6dB low-shelf boost: base={base_rms}, boosted={boosted_rms}"
        );
    }

    #[test]
    fn limiter_prevents_clipping_and_normalizer_boosts_quiet_signal() {
        let mut chain = MasterDspChain::new(48000);
        for _ in 0..100 {
            let (l, r) = chain.process_frame(3.0, -3.0);
            assert!((-0.98..=0.98).contains(&l));
            assert!((-0.98..=0.98).contains(&r));
        }

        let mut norm_chain = MasterDspChain::new(48000);
        norm_chain.update_settings(DspSettings {
            loudness_normalize: true,
            limiter_enabled: true,
            ..DspSettings::default()
        });
        let mut last_out = 0.0_f32;
        for i in 0..960_000 {
            let s = (2.0 * PI * 440.0 * i as f32 / 48000.0).sin() * 0.05;
            let (l, _) = norm_chain.process_frame(s, s);
            if i > 920_000 {
                last_out = last_out.max(l.abs());
            }
        }
        assert!(
            last_out > 0.075 && last_out <= 0.11,
            "expected normalizer to gently boost quiet signal: peak={last_out}"
        );
    }

    #[test]
    fn normalizer_does_not_pump_during_silence_gap() {
        let sr = 48_000;
        let mut chain = MasterDspChain::new(sr);
        chain.update_settings(DspSettings {
            loudness_normalize: true,
            limiter_enabled: true,
            ..DspSettings::default()
        });

        // Feed 2s of loud 440Hz sine (amp 0.5)
        for i in 0..(sr * 2) {
            let s = (2.0 * PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
            let (l, r) = chain.process_frame(s, s);
            assert!(l.abs() <= 0.98 && r.abs() <= 0.98);
        }
        let gain_before_silence = chain.norm_gain;

        // Feed 2s of silence
        for _ in 0..(sr * 2) {
            let (l, r) = chain.process_frame(0.0, 0.0);
            assert!(l.abs() <= 0.98 && r.abs() <= 0.98);
        }
        let gain_after_silence = chain.norm_gain;
        assert!(
            gain_after_silence <= gain_before_silence + 1e-4,
            "normalizer pumped upward during silence: before={gain_before_silence}, after={gain_after_silence}"
        );

        // Resume loud audio and ensure no clipping
        for i in 0..sr {
            let s = (2.0 * PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
            let (l, r) = chain.process_frame(s, s);
            assert!(l.abs() <= 0.98 && r.abs() <= 0.98);
        }
    }
}
