use std::f32::consts::FRAC_PI_2;

/// Clamp configured crossfade duration to an integer in `[0, 12]` seconds.
/// Matches `LunarMusic/renderer/modules/crossfade-math.js`.
pub fn clamp_crossfade_sec(sec: u32) -> u32 {
    sec.min(12)
}

/// Compute the effective crossfade duration for a track, capping at 1/3 of
/// track duration and disabling crossfade for tracks shorter than 8 seconds.
pub fn compute_effective_crossfade_sec(configured_sec: u32, duration_secs: f64) -> u32 {
    let cfg = clamp_crossfade_sec(configured_sec);
    if cfg == 0 || !duration_secs.is_finite() || duration_secs < 8.0 {
        return 0;
    }
    cfg.min((duration_secs / 3.0).floor() as u32)
}

/// Determine whether the active track has entered the crossfade trigger window.
pub fn should_trigger_crossfade(
    crossfade_sec: u32,
    current_time: f64,
    duration: f64,
    paused: bool,
    ab_loop_active: bool,
    triggered: bool,
) -> bool {
    if triggered || paused || ab_loop_active {
        return false;
    }
    let eff = compute_effective_crossfade_sec(crossfade_sec, duration);
    if eff == 0 {
        return false;
    }
    if !current_time.is_finite() || current_time < 1.0 {
        return false;
    }
    (duration - current_time) <= eff as f64
}

/// Equal-power crossfade gains `(out_gain, in_gain)` for progress `t` in `[0, 1]`.
#[inline]
pub fn equal_power_gains(progress01: f32) -> (f32, f32) {
    let t = progress01.clamp(0.0, 1.0);
    let angle = t * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfade_clamping_and_short_tracks() {
        assert_eq!(clamp_crossfade_sec(20), 12);
        assert_eq!(compute_effective_crossfade_sec(8, 6.5), 0);
        assert_eq!(compute_effective_crossfade_sec(8, 15.0), 5);
        assert_eq!(compute_effective_crossfade_sec(6, 180.0), 6);
    }

    #[test]
    fn crossfade_trigger_and_equal_power_gains() {
        assert!(!should_trigger_crossfade(
            5, 0.5, 180.0, false, false, false
        ));
        assert!(!should_trigger_crossfade(
            5, 176.0, 180.0, true, false, false
        ));
        assert!(!should_trigger_crossfade(
            5, 176.0, 180.0, false, true, false
        ));
        assert!(should_trigger_crossfade(
            5, 175.5, 180.0, false, false, false
        ));

        for step in 0..=10 {
            let (out_g, in_g) = equal_power_gains(step as f32 / 10.0);
            let power = out_g * out_g + in_g * in_g;
            assert!((power - 1.0).abs() < 1e-5);
        }
    }
}
