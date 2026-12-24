import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  bindingFor,
  displayKey,
  KEY_ACTIONS,
  keyDescriptor,
  isTextEntryTarget,
} from '../../crates/llm-tauri/frontend/modules/keybindings.js';

test('bindingFor falls back to defaults only when unset', () => {
  assert.deepEqual(bindingFor(null, 'toggle'), ['Space', 'k']);
  assert.deepEqual(bindingFor({}, 'toggle'), ['Space', 'k']);
  assert.deepEqual(bindingFor({ toggle: ['x'] }, 'toggle'), ['x']);
  assert.deepEqual(bindingFor(null, 'no-such-action'), []);
});

test('bindingFor treats an explicit empty array as cleared (unbound)', () => {
  // Matches Rust llm_core::effective_key_bindings semantics: the user
  // explicitly removed the binding, so defaults must not resurrect it.
  assert.deepEqual(bindingFor({ toggle: [] }, 'toggle'), []);
  assert.deepEqual(bindingFor({ abLoop: [] }, 'abLoop'), []);
});

test('KEY_ACTIONS ids match llm-core KEY_ACTION_DEFS', () => {
  assert.deepEqual(
    KEY_ACTIONS.map((a) => a.id),
    [
      'toggle', 'seekBack', 'seekForward', 'volumeUp', 'volumeDown', 'mute', 'next', 'prev', 'queue', 'lyrics',
      'expanded', 'theater', 'abLoop', 'share', 'search', 'shortcuts',
    ],
  );
  const toggle = KEY_ACTIONS.find((a) => a.id === 'toggle');
  assert.deepEqual(toggle.defaults, ['Space', 'k']);
});

test('displayKey uppercases single characters', () => {
  assert.equal(displayKey('k'), 'K');
  assert.equal(displayKey('Space'), 'Space');
  assert.equal(displayKey(''), '');
  assert.equal(displayKey(null), '');
});

test('keyDescriptor normalizes keyboard events', () => {
  assert.equal(keyDescriptor({ key: ' ' }), 'Space');
  assert.equal(keyDescriptor({ key: 'Escape' }), 'Escape');
  assert.equal(keyDescriptor({ key: 'K' }), 'k');
  assert.equal(keyDescriptor({ key: '/' }), '/');
  assert.equal(keyDescriptor({ key: 'Control' }), null);
  assert.equal(keyDescriptor({ key: 'Shift' }), null);
  assert.equal(keyDescriptor({ key: 'F5' }), 'F5');
  assert.equal(keyDescriptor(null), null);
  assert.equal(keyDescriptor({}), null);
});

test('isTextEntryTarget', () => {
  assert.equal(isTextEntryTarget(null), false);
  assert.equal(isTextEntryTarget({ tagName: 'DIV' }), false);
  assert.equal(isTextEntryTarget({ tagName: 'TEXTAREA' }), true);
  assert.equal(isTextEntryTarget({ tagName: 'SELECT' }), true);
  assert.equal(isTextEntryTarget({ tagName: 'INPUT', type: 'text' }), true);
  assert.equal(isTextEntryTarget({ tagName: 'INPUT' }), true); // type defaults to text in our fake
  assert.equal(isTextEntryTarget({ tagName: 'INPUT', type: 'range' }), false);
  assert.equal(isTextEntryTarget({ tagName: 'INPUT', type: 'checkbox' }), false);
  assert.equal(isTextEntryTarget({ isContentEditable: true, tagName: 'DIV' }), true);
});
