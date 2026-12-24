import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const ROOT = path.resolve(import.meta.dirname, '..', '..');
const RENDERER_JS = path.join(ROOT, 'crates/llm-tauri/frontend/renderer.js');
const INDEX_HTML = path.join(ROOT, 'crates/llm-tauri/frontend/index.html');
const CARGO_TOML = path.join(ROOT, 'Cargo.toml');

test('renderer.js does not reference undefined bare prevBtnEl/nextBtnEl', () => {
  const src = fs.readFileSync(RENDERER_JS, 'utf8');
  const lines = src.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    // Allow object property keys like `prevBtnEl: els.prevBtn,`
    const withoutPropKeys = line.replace(/\b(?:prevBtnEl|nextBtnEl)\s*:/g, '');
    assert.ok(
      !/\b(?:prevBtnEl|nextBtnEl)\b/.test(withoutPropKeys),
      `renderer.js:${i + 1} references bare prevBtnEl/nextBtnEl: ${line.trim()}`
    );
  }
});

test('every $(\'id\') lookup in renderer.js exists in index.html', () => {
  const src = fs.readFileSync(RENDERER_JS, 'utf8');
  const html = fs.readFileSync(INDEX_HTML, 'utf8');
  const htmlIds = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]));
  const missing = [];
  for (const m of src.matchAll(/\$\(\s*['"]([^'"]+)['"]\s*\)/g)) {
    const id = m[1];
    if (!htmlIds.has(id)) missing.push(id);
  }
  assert.deepEqual(missing, [], `Missing element IDs in index.html: ${missing.join(', ')}`);
});

test('Cargo.toml enables native keyring backends for Windows and macOS', () => {
  const toml = fs.readFileSync(CARGO_TOML, 'utf8');
  const line = toml.split('\n').find((l) => l.trim().startsWith('keyring ='));
  assert.ok(line, 'keyring dependency not found in Cargo.toml');
  assert.ok(line.includes('windows-native'), 'keyring must enable windows-native');
  assert.ok(line.includes('apple-native'), 'keyring must enable apple-native');
});
