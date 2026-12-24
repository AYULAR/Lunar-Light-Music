export const KEY_ACTIONS = [
  { id: 'toggle', label: '再生／一時停止', defaults: ['Space', 'k'] },
  { id: 'seekBack', label: '5秒戻る', defaults: ['j', 'ArrowLeft'] },
  { id: 'seekForward', label: '5秒進む', defaults: ['l', 'ArrowRight'] },
  { id: 'volumeUp', label: '音量を上げる', defaults: ['ArrowUp'] },
  { id: 'volumeDown', label: '音量を下げる', defaults: ['ArrowDown'] },
  { id: 'mute', label: 'ミュート切替', defaults: ['m'] },
  { id: 'next', label: '次の曲', defaults: ['n'] },
  { id: 'prev', label: '前の曲', defaults: ['p'] },
  { id: 'queue', label: 'キューを開く', defaults: ['q'] },
  { id: 'lyrics', label: '歌詞を開く', defaults: ['y'] },
  { id: 'expanded', label: '拡大プレイヤー切替', defaults: ['f'] },
  { id: 'theater', label: 'シアターモード切替', defaults: ['t'] },
  { id: 'abLoop', label: 'A-Bリピート切替', defaults: [] },
  { id: 'share', label: 'リンクをコピー', defaults: [] },
  { id: 'search', label: '検索にフォーカス', defaults: ['/'] },
  { id: 'shortcuts', label: 'ショートカット一覧', defaults: ['?'] }
];

export function bindingFor(keyBindings, id) {
  const action = KEY_ACTIONS.find((a) => a.id === id);
  const bound = keyBindings && keyBindings[id];
  // An explicit empty array means the user cleared this binding; only fall
  // back to defaults when no custom binding is present at all. (Matches
  // Rust `effective_key_bindings` in llm-core.)
  if (Array.isArray(bound)) return bound.slice();
  return action ? action.defaults.slice() : [];
}

export function displayKey(desc) {
  if (!desc) return '';
  if (desc.length === 1) return desc.toUpperCase();
  return desc;
}

export function keyDescriptor(e) {
  if (!e || !e.key) return null;
  if (e.key === ' ') return 'Space';
  if (e.key === 'Escape') return 'Escape';
  if (e.key.length === 1) return e.key.toLowerCase();
  if (['Control', 'Shift', 'Alt', 'Meta', 'CapsLock', 'Tab'].includes(e.key)) return null;
  return e.key;
}

const NON_TEXT_INPUT_TYPES = new Set([
  'range', 'checkbox', 'radio', 'button', 'submit', 'reset', 'color', 'file', 'image'
]);

export function isTextEntryTarget(el) {
  if (!el) return false;
  if (el.isContentEditable === true) return true;
  const tag = String(el.tagName || '').toLowerCase();
  if (tag === 'textarea' || tag === 'select') return true;
  if (tag === 'input') {
    const type = String(el.type || 'text').toLowerCase();
    return !NON_TEXT_INPUT_TYPES.has(type);
  }
  if (typeof el.closest === 'function' && el.closest('[contenteditable="true"], [contenteditable=""]')) {
    return true;
  }
  return false;
}
