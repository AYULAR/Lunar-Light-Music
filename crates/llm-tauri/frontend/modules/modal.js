import { closeActiveGlassSelect } from './custom-select.js';

export function createModalController({ overlay, titleEl, bodyEl, closeBtn, onAfterClose }) {
  let seq = 0;

  function openModal(title) {
    closeActiveGlassSelect();
    seq++;
    titleEl.textContent = title || '';
    bodyEl.textContent = '';
    overlay.hidden = false;
  }

  function closeModal() {
    closeActiveGlassSelect();
    seq++;
    if (onAfterClose) onAfterClose();
    overlay.hidden = true;
  }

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
