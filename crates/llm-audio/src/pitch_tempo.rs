use std::f32::consts::PI;

/// Pure-Rust tempo-preserving pitch shifter and independent playback speed processor.
///
/// Uses WSOLA (Waveform Similarity Overlap-Add) for time-stretching by `pitch_factor / speed`,
/// followed by cubic Hermite resampling by `1.0 / pitch_factor` so final duration scales by
/// `1.0 / speed` while musical pitch shifts by `2^(semitones / 12)`.
pub struct PitchTempoProcessor {
    sample_rate: u32,
    channels: usize,
    speed: f32,
    pitch_semitones: i32,
    // WSOLA parameters (in frames)
    win_frames: usize,
    synth_hop: usize,
    search_radius: usize,
    hann: Vec<f32>,
    // Planar/interleaved input & overlap-add buffers
    in_buf: Vec<f32>,
    in_cursor_f: f64,
    ola_buf: Vec<f32>,
    ola_norm: Vec<f32>,
    ola_ready: Vec<f32>,
    // Cubic Hermite resampler state
    rs_pos: f64,
}

impl PitchTempoProcessor {
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let sr = sample_rate.max(8000);
        let ch = channels.max(1);
        // 40ms window, 20ms synthesis hop, ±10ms search radius
        let win_frames = ((sr as usize * 40) / 1000).max(64) & !1;
        let synth_hop = (win_frames / 2).max(32);
        let search_radius = ((sr as usize * 10) / 1000).max(16);

        let hann = (0..win_frames)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / win_frames as f32).cos()))
            .collect();

        Self {
            sample_rate: sr,
            channels: ch,
            speed: 1.0,
            pitch_semitones: 0,
            win_frames,
            synth_hop,
            search_radius,
            hann,
            in_buf: Vec::with_capacity(win_frames * ch * 4),
            in_cursor_f: 0.0,
            ola_buf: vec![0.0; win_frames * ch],
            ola_norm: vec![0.0; win_frames],
            ola_ready: Vec::with_capacity(win_frames * ch * 2),
            rs_pos: 0.0,
        }
    }

    pub fn set_params(&mut self, speed: f32, pitch_semitones: i32) {
        let clamped_speed = speed.clamp(0.5, 2.0);
        let clamped_pitch = pitch_semitones.clamp(-12, 12);
        if (self.speed - clamped_speed).abs() > 1e-4 || self.pitch_semitones != clamped_pitch {
            self.speed = clamped_speed;
            self.pitch_semitones = clamped_pitch;
        }
    }

    #[inline]
    pub fn is_bypass(&self) -> bool {
        (self.speed - 1.0).abs() < 1e-4 && self.pitch_semitones == 0
    }

    pub fn reset(&mut self) {
        self.in_buf.clear();
        self.in_cursor_f = 0.0;
        self.ola_buf.fill(0.0);
        self.ola_norm.fill(0.0);
        self.ola_ready.clear();
        self.rs_pos = 0.0;
    }

    /// Processes interleaved input PCM frames and appends processed interleaved frames to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        out.clear();
        if input.is_empty() {
            return;
        }
        if self.is_bypass() {
            if !self.in_buf.is_empty() || !self.ola_ready.is_empty() {
                self.reset();
            }
            out.extend_from_slice(input);
            return;
        }

        self.in_buf.extend_from_slice(input);

        let pitch_factor = 2.0_f64.powf(self.pitch_semitones as f64 / 12.0);
        // Time-stretch ratio applied before resampling by pitch_factor:
        // Total output duration = (input_len * stretch_ratio) / pitch_factor = input_len / speed.
        let stretch_ratio = pitch_factor / self.speed as f64;
        let analysis_hop_f = self.synth_hop as f64 / stretch_ratio;

        let ch = self.channels;
        loop {
            let total_in_frames = self.in_buf.len() / ch;
            let base_idx = self.in_cursor_f.round() as isize;
            let max_needed = base_idx + self.search_radius as isize + self.win_frames as isize;
            if max_needed > total_in_frames as isize {
                break;
            }

            let best_offset = self.find_best_offset(base_idx);
            let start_frame = (base_idx + best_offset).max(0) as usize;

            // Overlap-add into ola_buf
            for f in 0..self.win_frames {
                let w = self.hann[f];
                self.ola_norm[f] += w;
                let src_base = (start_frame + f) * ch;
                let dst_base = f * ch;
                for c in 0..ch {
                    self.ola_buf[dst_base + c] += self.in_buf[src_base + c] * w;
                }
            }

            // Emit first `synth_hop` normalized frames to `ola_ready`
            for f in 0..self.synth_hop {
                let norm = self.ola_norm[f].max(1e-6);
                let base = f * ch;
                for c in 0..ch {
                    self.ola_ready.push(self.ola_buf[base + c] / norm);
                }
            }

            // Shift OLA buffer left by `synth_hop`
            let rem_frames = self.win_frames - self.synth_hop;
            self.ola_buf.copy_within(self.synth_hop * ch.., 0);
            self.ola_buf[rem_frames * ch..].fill(0.0);
            self.ola_norm.copy_within(self.synth_hop.., 0);
            self.ola_norm[rem_frames..].fill(0.0);

            self.in_cursor_f += analysis_hop_f;

            // Trim consumed prefix of `in_buf` to keep memory bounded
            let safe_keep_from = (self.in_cursor_f.floor() as isize - self.search_radius as isize).max(0) as usize;
            if safe_keep_from > self.win_frames * 2 {
                self.in_buf.drain(..safe_keep_from * ch);
                self.in_cursor_f -= safe_keep_from as f64;
            }
        }

        self.resample_ready_to_out(pitch_factor, out);
    }

    fn find_best_offset(&self, base_idx: isize) -> isize {
        let ch = self.channels;
        let overlap_len = (self.win_frames - self.synth_hop).min(256);
        if overlap_len == 0 {
            return 0;
        }
        // If buffer is empty (first frame), no search needed
        let mut energy = 0.0_f32;
        for f in 0..overlap_len {
            for c in 0..ch {
                let s = self.ola_buf[f * ch + c];
                energy += s * s;
            }
        }
        if energy < 1e-8 {
            return 0;
        }

        let min_off = -(self.search_radius as isize).min(base_idx);
        let max_off = self.search_radius as isize;
        let mut best_off = 0isize;
        let mut best_corr = f32::NEG_INFINITY;

        // Coarse step of 4 frames for fast low-CPU search, then refine ±3 around best
        let mut off = min_off;
        while off <= max_off {
            let corr = self.cross_corr(base_idx + off, overlap_len);
            if corr > best_corr {
                best_corr = corr;
                best_off = off;
            }
            off += 4;
        }
        for refine in (best_off - 3).max(min_off)..=(best_off + 3).min(max_off) {
            let corr = self.cross_corr(base_idx + refine, overlap_len);
            if corr > best_corr {
                best_corr = corr;
                best_off = refine;
            }
        }
        best_off
    }

    #[inline]
    fn cross_corr(&self, start_frame: isize, overlap_len: usize) -> f32 {
        let ch = self.channels;
        let start = start_frame.max(0) as usize;
        let mut sum = 0.0_f32;
        for f in 0..overlap_len {
            let src_idx = (start + f) * ch;
            let ola_idx = f * ch;
            // Mono sum correlation
            let mut a = 0.0_f32;
            let mut b = 0.0_f32;
            for c in 0..ch {
                a += self.ola_buf[ola_idx + c];
                b += self.in_buf[src_idx + c];
            }
            sum += a * b;
        }
        sum
    }

    fn resample_ready_to_out(&mut self, pitch_factor: f64, out: &mut Vec<f32>) {
        let ch = self.channels;
        let ready_frames = self.ola_ready.len() / ch;
        if ready_frames < 4 {
            return;
        }

        if (pitch_factor - 1.0).abs() < 1e-6 {
            let emit_frames = ready_frames - 2;
            out.extend_from_slice(&self.ola_ready[..emit_frames * ch]);
            self.ola_ready.drain(..emit_frames * ch);
            self.rs_pos = 0.0;
            return;
        }

        let max_pos = (ready_frames - 2) as f64;
        while self.rs_pos < max_pos {
            let idx = self.rs_pos.floor() as usize;
            let frac = (self.rs_pos - idx as f64) as f32;
            let i0 = idx.saturating_sub(1);
            let i1 = idx;
            let i2 = idx + 1;
            let i3 = (idx + 2).min(ready_frames - 1);

            for c in 0..ch {
                let y0 = self.ola_ready[i0 * ch + c];
                let y1 = self.ola_ready[i1 * ch + c];
                let y2 = self.ola_ready[i2 * ch + c];
                let y3 = self.ola_ready[i3 * ch + c];
                out.push(cubic_hermite(y0, y1, y2, y3, frac));
            }
            self.rs_pos += pitch_factor;
        }

        let consumed = (self.rs_pos.floor() as usize).saturating_sub(1);
        if consumed > 0 {
            self.ola_ready.drain(..consumed * ch);
            self.rs_pos -= consumed as f64;
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

#[inline]
fn cubic_hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sine(freq: f32, sr: u32, secs: f32) -> Vec<f32> {
        let frames = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * PI * freq * i as f32 / sr as f32).sin() * 0.5;
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn bypass_is_exact() {
        let mut proc = PitchTempoProcessor::new(48000, 2);
        let input = make_sine(440.0, 48000, 0.1);
        let mut out = Vec::new();
        proc.process(&input, &mut out);
        assert_eq!(input, out);
    }

    #[test]
    fn speed_scales_output_length() {
        let input = make_sine(440.0, 48000, 1.5);

        let mut fast = PitchTempoProcessor::new(48000, 2);
        fast.set_params(1.5, 0);
        let mut out_fast = Vec::new();
        fast.process(&input, &mut out_fast);
        let ratio_fast = out_fast.len() as f32 / input.len() as f32;
        assert!((ratio_fast - (1.0 / 1.5)).abs() < 0.08, "ratio_fast={ratio_fast}");

        let mut slow = PitchTempoProcessor::new(48000, 2);
        slow.set_params(0.5, 0);
        let mut out_slow = Vec::new();
        slow.process(&input, &mut out_slow);
        let ratio_slow = out_slow.len() as f32 / input.len() as f32;
        assert!((ratio_slow - 2.0).abs() < 0.15, "ratio_slow={ratio_slow}");
    }

    #[test]
    fn pitch_shift_up_octave_preserves_duration_and_doubles_freq() {
        let sr = 48000;
        let input = make_sine(440.0, sr, 1.5);
        let mut proc = PitchTempoProcessor::new(sr, 2);
        proc.set_params(1.0, 12);
        let mut out = Vec::new();
        proc.process(&input, &mut out);

        let dur_ratio = out.len() as f32 / input.len() as f32;
        assert!((dur_ratio - 1.0).abs() < 0.08, "dur_ratio={dur_ratio}");

        // Estimate dominant frequency via zero crossings on the middle half
        let start = out.len() / 4;
        let end = (out.len() * 3) / 4;
        let mut crossings = 0usize;
        let mut prev = out[start];
        for i in (start + 2..end).step_by(2) {
            let cur = out[i];
            if prev <= 0.0 && cur > 0.0 {
                crossings += 1;
            }
            prev = cur;
        }
        let frames_measured = (end - start) / 2;
        let est_freq = crossings as f32 * sr as f32 / frames_measured as f32;
        assert!((est_freq - 880.0).abs() < 45.0, "expected ~880Hz, got {est_freq}Hz");
    }
}
