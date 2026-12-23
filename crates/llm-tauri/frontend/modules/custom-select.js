let activeMenuCleanup = null;

/** Closes any currently open glass-select floating menu and removes its global listeners. */
export function closeActiveGlassSelect() {
  if (activeMenuCleanup) {
    activeMenuCleanup();
    activeMenuCleanup = null;
  }
}

/**
 * Creates a glass-styled custom dropdown matching the Lunar theme.
 */
export function createGlassSelect({
  options = [],
  value = '',
  onChange = () => {},
  ariaLabel = '',
  className = ''
} = {}) {
  let opts = Array.isArray(options) ? options.map((o) => ({ value: String(o.value), label: String(o.label) })) : [];
  let currentValue = String(value ?? '');
  let isOpen = false;
  let menuEl = null;

  const root = document.createElement('div');
  root.className = 'glass-select' + (className ? ` ${className}` : '');

  const trigger = document.createElement('button');
  trigger.type = 'button';
  trigger.className = 'glass-select-trigger';
  trigger.setAttribute('aria-haspopup', 'listbox');
  trigger.setAttribute('aria-expanded', 'false');
  if (ariaLabel) trigger.setAttribute('aria-label', ariaLabel);

  const labelEl = document.createElement('span');
  labelEl.className = 'glass-select-label';

  const chevron = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  chevron.setAttribute('viewBox', '0 0 24 24');
  chevron.setAttribute('aria-hidden', 'true');
  chevron.classList.add('glass-select-chevron');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('d', 'M7 10l5 5 5-5');
  path.setAttribute('fill', 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '2');
  path.setAttribute('stroke-linecap', 'round');
  path.setAttribute('stroke-linejoin', 'round');
  chevron.appendChild(path);

  trigger.append(labelEl, chevron);
  root.appendChild(trigger);

  function syncLabel() {
    const found = opts.find((o) => o.value === currentValue) || opts[0];
    if (found) {
      currentValue = found.value;
      labelEl.textContent = found.label;
    } else {
      labelEl.textContent = '';
    }
  }
  syncLabel();

  function close() {
    if (!isOpen) return;
    isOpen = false;
    root.classList.remove('open');
    trigger.setAttribute('aria-expanded', 'false');
    if (menuEl) {
      menuEl.remove();
      menuEl = null;
    }
    if (activeMenuCleanup) {
      activeMenuCleanup();
      activeMenuCleanup = null;
    }
  }

  function selectValue(nextVal, emit = true) {
    const strVal = String(nextVal);
    const changed = strVal !== currentValue;
    currentValue = strVal;
    syncLabel();
    close();
    if (changed && emit) onChange(currentValue);
  }

  function positionMenu() {
    if (!menuEl) return;
    const rect = trigger.getBoundingClientRect();
    const minW = Math.max(rect.width, 160);
    menuEl.style.minWidth = `${minW}px`;
    menuEl.style.maxWidth = `${Math.min(window.innerWidth - 16, Math.max(minW, 340))}px`;
    const menuH = Math.min(menuEl.scrollHeight || 240, 280);
    const spaceBelow = window.innerHeight - rect.bottom - 10;
    const spaceAbove = rect.top - 10;
    const openUp = spaceBelow < Math.min(menuH, 160) && spaceAbove > spaceBelow;
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - minW - 8));
    menuEl.style.left = `${left}px`;
    if (openUp) {
      menuEl.style.top = 'auto';
      menuEl.style.bottom = `${window.innerHeight - rect.top + 6}px`;
      menuEl.style.maxHeight = `${Math.max(120, spaceAbove - 6)}px`;
    } else {
      menuEl.style.bottom = 'auto';
      menuEl.style.top = `${rect.bottom + 6}px`;
      menuEl.style.maxHeight = `${Math.max(120, spaceBelow - 6)}px`;
    }
  }

  function open() {
    if (isOpen) {
      close();
      return;
    }
    if (activeMenuCleanup) activeMenuCleanup();
    isOpen = true;
    root.classList.add('open');
    trigger.setAttribute('aria-expanded', 'true');

    menuEl = document.createElement('div');
    menuEl.className = 'glass-select-menu';
    menuEl.setAttribute('role', 'listbox');

    opts.forEach((opt) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'glass-select-option' + (opt.value === currentValue ? ' active' : '');
      btn.setAttribute('role', 'option');
      btn.setAttribute('aria-selected', String(opt.value === currentValue));
      btn.textContent = opt.label;
      btn.dataset.value = opt.value;
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        selectValue(opt.value, true);
      });
      menuEl.appendChild(btn);
    });

    document.body.appendChild(menuEl);
    positionMenu();

    const onOutside = (e) => {
      if (!root.isConnected || (!root.contains(e.target) && (!menuEl || !menuEl.contains(e.target)))) {
        close();
      }
    };
    const onKey = (e) => {
      if (!isOpen) return;
      if (!root.isConnected) {
        close();
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        close();
        trigger.focus();
      } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const items = Array.from(menuEl.querySelectorAll('.glass-select-option'));
        if (!items.length) return;
        const curIdx = items.findIndex((b) => b === document.activeElement);
        const curSel = items.findIndex((b) => b.classList.contains('active'));
        const base = curIdx >= 0 ? curIdx : Math.max(0, curSel);
        const nextIdx = e.key === 'ArrowDown'
          ? (base + 1) % items.length
          : (base - 1 + items.length) % items.length;
        items[nextIdx].focus();
      }
    };
    const onScrollOrResize = (e) => {
      if (menuEl && e && e.target && menuEl.contains(e.target)) return;
      close();
    };

    document.addEventListener('pointerdown', onOutside, true);
    document.addEventListener('keydown', onKey, true);
    window.addEventListener('resize', onScrollOrResize);
    window.addEventListener('scroll', onScrollOrResize, true);

    activeMenuCleanup = () => {
      document.removeEventListener('pointerdown', onOutside, true);
      document.removeEventListener('keydown', onKey, true);
      window.removeEventListener('resize', onScrollOrResize);
      window.removeEventListener('scroll', onScrollOrResize, true);
      if (menuEl) {
        menuEl.remove();
        menuEl = null;
      }
      isOpen = false;
      root.classList.remove('open');
      trigger.setAttribute('aria-expanded', 'false');
    };
  }

  trigger.addEventListener('click', (e) => {
    e.stopPropagation();
    open();
  });

  trigger.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      open();
    }
  });

  return {
    el: root,
    getValue: () => currentValue,
    setValue: (v) => {
      currentValue = String(v ?? '');
      syncLabel();
    },
    setOptions: (nextOpts) => {
      opts = Array.isArray(nextOpts) ? nextOpts.map((o) => ({ value: String(o.value), label: String(o.label) })) : [];
      syncLabel();
    },
    close
  };
}
