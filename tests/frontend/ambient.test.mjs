import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  computeLunarPhase,
  startAmbientClock,
} from '../../crates/llm-tauri/frontend/modules/ambient.js';

test('startAmbientClock renders on refresh after the gate opens', (t) => {
  // Mock setInterval so the 15s clock timer cannot keep the test process alive.
  t.mock.timers.enable({ apis: ['setInterval'] });
  t.after(() => t.mock.timers.reset());
  const timeEl = { textContent: '' };
  const dateEl = { textContent: '' };
  let expanded = false;
  const refresh = startAmbientClock(timeEl, dateEl, () => expanded);
  // Initial update is gated off (player not expanded yet at startup).
  assert.equal(timeEl.textContent, '');
  // Opening the expanded player calls the returned refresh.
  expanded = true;
  refresh();
  assert.match(timeEl.textContent, /^\d{2}:\d{2}$/);
  assert.notEqual(dateEl.textContent, '');
});

test('computeLunarPhase at the reference new moon', () => {
  const p = computeLunarPhase(Date.UTC(2000, 0, 6, 18, 14));
  assert.equal(p.name, '新月');
  assert.ok(p.illum < 0.01);
  const full = computeLunarPhase(Date.UTC(2000, 0, 6, 18, 14) + 14.765 * 86400000);
  assert.equal(full.name, '満月');
  assert.ok(full.illum > 0.99);
});
