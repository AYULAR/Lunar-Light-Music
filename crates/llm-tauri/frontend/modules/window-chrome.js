/**
 * Window chrome controls, mini-player mode, and always-on-top toggle wiring.
 */
export function createWindowChromeController(deps) {
  const {
    miniModeBtn,
    miniPinBtn,
    miniMain,
    miniPlayer,
    goPlayer,
    onSettingsMerged,
  } = deps;

  let alwaysOnTop = false;

  function applyPinUi(on) {
    alwaysOnTop = !!on;
    if (!miniPinBtn) return;
    miniPinBtn.classList.toggle('active', alwaysOnTop);
    miniPinBtn.setAttribute('aria-pressed', alwaysOnTop ? 'true' : 'false');
    miniPinBtn.title = alwaysOnTop ? '常に最前面を解除' : '常に最前面に固定';
  }

  function bind() {
    if (window.lunar.onMiniMode) {
      window.lunar.onMiniMode((m) => document.body.classList.toggle('mini-mode', !!m));
    }
    if (window.lunar.onMiniAlwaysOnTop) {
      window.lunar.onMiniAlwaysOnTop((on) => applyPinUi(on));
    }

    if (miniMain) {
      miniMain.addEventListener('click', () => {
        if (document.body.classList.contains('mini-mode')) {
          window.lunar.miniMode();
          return;
        }
        goPlayer();
      });
    }
    if (miniModeBtn) {
      miniModeBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        window.lunar.miniMode();
      });
    }
    if (miniPinBtn) {
      miniPinBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        const next = !alwaysOnTop;
        applyPinUi(next);
        if (window.lunar.setAlwaysOnTop) {
          window.lunar.setAlwaysOnTop(next).then((res) => {
            if (res && typeof res.alwaysOnTop === 'boolean') applyPinUi(res.alwaysOnTop);
            if (onSettingsMerged) onSettingsMerged({ miniAlwaysOnTop: res?.alwaysOnTop ?? next });
          }).catch(() => {});
        }
      });
    }
    if (miniPlayer) {
      miniPlayer.addEventListener('click', (e) => {
        if (document.body.classList.contains('mini-mode')) return;
        if (e.target.closest('button, input')) return;
        goPlayer();
      });
    }

    if (!/Win/.test(navigator.platform)) {
      const wc = document.querySelector('.win-controls');
      if (wc) wc.style.display = 'none';
    }
  }

  return { bind, applyPinUi, isAlwaysOnTop: () => alwaysOnTop };
}
