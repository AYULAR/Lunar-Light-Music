import { closeActiveGlassSelect } from './custom-select.js';

export function createModalController({ overlay, titleEl, bodyEl, closeBtn, onAfterClose }) {
  let seq = 0;
  let previousFocus = null;

  function getFocusable() {
    if (!overlay) return [];
    return [...overlay.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')]
      .filter((el) => !el.hidden && el.offsetParent !== null);
  }

  function handleKeyDown(e) {
    if (e.key !== 'Tab' || !overlay || overlay.hidden) return;
    const focusables = getFocusable();
    if (!focusables.length) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (e.shiftKey) {
      if (document.activeElement === first || !overlay.contains(document.activeElement)) {
        e.preventDefault();
        last.focus();
      }
    } else if (document.activeElement === last || !overlay.contains(document.activeElement)) {
      e.preventDefault();
      first.focus();
    }
  }

  function openModal(title) {
    closeActiveGlassSelect();
    previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    seq++;
    titleEl.textContent = title || '';
    bodyEl.textContent = '';
    overlay.hidden = false;
    requestAnimationFrame(() => {
      if (overlay.hidden) return;
      if (overlay.contains(document.activeElement)) return;
      const focusables = getFocusable();
      if (focusables.length) focusables[0].focus();
    });
  }

  function closeModal() {
    closeActiveGlassSelect();
    seq++;
    if (onAfterClose) onAfterClose();
    overlay.hidden = true;
    const prev = previousFocus;
    previousFocus = null;
    if (prev && prev.isConnected && typeof prev.focus === 'function') {
      prev.focus();
    }
  }

  if (overlay) overlay.addEventListener('keydown', handleKeyDown);
  if (closeBtn) closeBtn.addEventListener('click', closeModal);
  if (overlay) overlay.addEventListener('click', (e) => { if (e.target === overlay) closeModal(); });

  function modalStatus(parent, text) {
    const st = document.createElement('p');
    st.className = 'modal-status';
    st.textContent = text || '';
    parent.appendChild(st);
    return st;
  }

  function fieldRow(parent, labelText, control) {
    const wrap = document.createElement('div');
    wrap.className = 'modal-field';
    const lab = document.createElement('label');
    lab.textContent = labelText;
    wrap.append(lab, control);
    parent.appendChild(wrap);
    return wrap;
  }

  function actionRow(parent) {
    const row = document.createElement('div');
    row.className = 'modal-actions';
    parent.appendChild(row);
    return row;
  }

  function modalButton(parent, label, cls, fn) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'modal-btn' + (cls ? ' ' + cls : '');
    b.textContent = label;
    b.addEventListener('click', fn);
    parent.appendChild(b);
    return b;
  }

  return {
    openModal,
    closeModal,
    modalStatus,
    fieldRow,
    actionRow,
    modalButton,
    isOpen: () => Boolean(overlay && !overlay.hidden),
    getSeq: () => seq
  };
}
