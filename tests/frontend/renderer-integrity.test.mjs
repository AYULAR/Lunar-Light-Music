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

test('renderer.js top-level create*() calls do not eagerly reference later const/let declarations (TDZ)', () => {
  const src = fs.readFileSync(RENDERER_JS, 'utf8');
  const lines = src.split('\n');

  // Collect top-level const/let declaration lines (column 0).
  const declLine = new Map();
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const simple = line.match(/^(?:const|let)\s+([A-Za-z_$][\w$]*)\b/);
    if (simple) {
      if (!declLine.has(simple[1])) declLine.set(simple[1], i + 1);
      continue;
    }
    const destruct = line.match(/^(?:const|let)\s+\{([^}]+)\}/);
    if (destruct) {
      for (const part of destruct[1].split(',')) {
        const cleaned = part.trim();
        if (!cleaned) continue;
        const alias = cleaned.split(':').pop().trim().split('=')[0].trim();
        if (/^[A-Za-z_$][\w$]*$/.test(alias) && !declLine.has(alias)) {
          declLine.set(alias, i + 1);
        }
      }
    }
  }

  const violations = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!/^(?:const|let)\s+[A-Za-z_$][\w$]*\s*=\s*create\w+\(\{/.test(line) && !/^create\w+\(\{/.test(line)) {
      continue;
    }
    // Scan lines inside the object literal until the closing `});`.
    let depth = 0;
    for (let j = i; j < lines.length; j++) {
      const l = lines[j];
      if (j > i && /^\}\);\s*$/.test(l)) break;
      const openCount = (l.match(/\{/g) || []).length;
      const closeCount = (l.match(/\}/g) || []).length;
      const prevDepth = depth;
      depth += openCount - closeCount;
      if (j === i) continue;
      // Only inspect direct properties of the config object (depth 1).
      if (prevDepth !== 1) continue;
      const trimmed = l.trim();
      if (!trimmed || trimmed.startsWith('//') || trimmed.startsWith('/*')) continue;
      // Strip trailing comma and inline comment.
      const code = trimmed.replace(/\/\/.*$/, '').replace(/,\s*$/, '').trim();
      if (!code) continue;

      let rhs = '';
      if (code.includes(':')) {
        rhs = code.slice(code.indexOf(':') + 1).trim();
        // Ignore arrow function/callback properties (evaluated lazily).
        if (/^(?:async\s*)?(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>/.test(rhs)) continue;
      } else {
        // Shorthand property like `queuePanel`.
        rhs = code;
      }

      // Extract leading identifier(s) evaluated eagerly (e.g. `foo`, `els.foo`, `foo.bar`).
      // Ignore string literals.
      const stripped = rhs.replace(/(['"`])(?:\\.|(?!\1).)*\1/g, '');
      for (const m of stripped.matchAll(/(?<![.\w$])([A-Za-z_$][\w$]*)/g)) {
        const name = m[1];
        const declaredAt = declLine.get(name);
        if (declaredAt && declaredAt > j + 1) {
          violations.push(
            `renderer.js:${j + 1} eagerly references "${name}" declared later at line ${declaredAt}`
          );
        }
      }
      if (depth <= 0) break;
    }
  }

  assert.deepEqual(violations, [], `TDZ violations found:\n${violations.join('\n')}`);
});
