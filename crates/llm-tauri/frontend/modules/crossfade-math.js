/**
 * Clamp configured crossfade duration to an integer in [0, 12] seconds.
 */
export function clampCrossfadeSec(sec) {
  const n = Math.round(Number(sec));
  if (!Number.isFinite(n) || n <= 0) return 0;
  return Math.min(12, n);
}

/**
 * Compute the effective crossfade duration for a track, capping at 1/3 of
 * track duration and disabling crossfade for tracks shorter than 8 seconds.
 */
export function computeEffectiveCrossfadeSec(configuredSec, durationSec) {
  const cfg = clampCrossfadeSec(configuredSec);
  if (cfg <= 0 || !Number.isFinite(durationSec) || durationSec < 8) return 0;
  return Math.min(cfg, Math.floor(durationSec / 3));
}

/**
 * Determine whether the active track has entered the crossfade trigger window.
 */
export function shouldTriggerCrossfade({
  crossfadeSec,
  currentTime,
  duration,
  paused,
  abLoop,
  triggered
}) {
  if (triggered || paused || abLoop) return false;
  const eff = computeEffectiveCrossfadeSec(crossfadeSec, duration);
  if (eff <= 0) return false;
  if (!Number.isFinite(currentTime) || currentTime < 1) return false;
  return (duration - currentTime) <= eff;
}

/**
 * Equal-power crossfade gains for progress t in [0, 1].
 */
export function equalPowerGains(progress01) {
  const t = Math.max(0, Math.min(1, Number(progress01) || 0));
  return {
    outGain: Math.cos((t * Math.PI) / 2),
    inGain: Math.sin((t * Math.PI) / 2)
  };
}
