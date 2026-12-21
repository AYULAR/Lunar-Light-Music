import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  clampCrossfadeSec,
  computeEffectiveCrossfadeSec,
  equalPowerGains,
  shouldTriggerCrossfade,
} from '../../crates/llm-tauri/frontend/modules/crossfade-math.js';

const approx = (a, b) => Math.abs(a - b) < 1e-9;

test('clampCrossfadeSec clamps to [0,12] integer', () => {
  assert.equal(clampCrossfadeSec(0), 0);
  assert.equal(clampCrossfadeSec(-3), 0);
  assert.equal(clampCrossfadeSec(4.4), 4);
  assert.equal(clampCrossfadeSec(99), 12);
  assert.equal(clampCrossfadeSec('oops'), 0);
});

test('computeEffectiveCrossfadeSec caps at a third of the track', () => {
  assert.equal(computeEffectiveCrossfadeSec(6, 180), 6);
  assert.equal(computeEffectiveCrossfadeSec(6, 12), 4);
  assert.equal(computeEffectiveCrossfadeSec(6, 7), 0); // tracks under 8s: no crossfade
  assert.equal(computeEffectiveCrossfadeSec(0, 180), 0);
  assert.equal(computeEffectiveCrossfadeSec(6, NaN), 0);
});

test('equalPowerGains endpoints and midpoint', () => {
  const start = equalPowerGains(0);
  assert.ok(approx(start.outGain, 1) && approx(start.inGain, 0));
  const end = equalPowerGains(1);
  assert.ok(approx(end.outGain, 0) && approx(end.inGain, 1));
  const mid = equalPowerGains(0.5);
  assert.ok(approx(mid.outGain, Math.SQRT1_2) && approx(mid.inGain, Math.SQRT1_2));
  // Out-of-range progress is clamped.
  assert.deepEqual(equalPowerGains(-1), equalPowerGains(0));
  assert.deepEqual(equalPowerGains(2), equalPowerGains(1));
});

test('shouldTriggerCrossfade guards', () => {
  const base = { crossfadeSec: 6, currentTime: 175, duration: 180, paused: false, abLoop: null, triggered: false };
  assert.equal(shouldTriggerCrossfade(base), true);
  assert.equal(shouldTriggerCrossfade({ ...base, currentTime: 100 }), false);
  assert.equal(shouldTriggerCrossfade({ ...base, paused: true }), false);
  assert.equal(shouldTriggerCrossfade({ ...base, abLoop: [10, 20] }), false);
  assert.equal(shouldTriggerCrossfade({ ...base, triggered: true }), false);
  assert.equal(shouldTriggerCrossfade({ ...base, crossfadeSec: 0 }), false);
  assert.equal(shouldTriggerCrossfade({ ...base, currentTime: 0.5 }), false);
});
