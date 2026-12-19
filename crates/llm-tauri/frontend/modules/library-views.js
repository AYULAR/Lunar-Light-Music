import { barePlId, hiResThumb, listThumb, greeting } from './utils.js';

const KIND_LABELS = {
  song: '曲',
  video: 'ビデオ',
  artist: 'アーティスト',
  album: 'アルバム',
  playlist: 'プレイリスト'
};

const PAGE_CACHE_TTL_MS = {
  home: 60_000,
  library: 300_000,
  history: 60_000,
  stats: 15_000,
  playlist: 600_000,
  album: 600_000,
  artist: 600_000
};
const PAGE_CACHE_MAX_AGE_MS = 30 * 60_000;
const PAGE_CACHE_LS_PREFIX = 'llm_page_cache_v1:';
const PAGE_CACHE_LS_MAX_BYTES = 1_500_000;
const PERSIST_CACHE_KINDS = new Set(['home', 'library']);

export function createLibraryViews(deps) {
  const {
    els,
    searchFormEl,
    openItem,
    makeMenuButton,
    openContextMenu,
    optimisticPlay,
    serializeQueueItem,
    sampleArtworkRgb,
    setNav,
    setView,
    pushCurrentNav,
    restorePageScroll,
    updateManageBtn,
    refreshMyPlaylists,
    renderSettingsPage,
    renderStatsPage,
    showToast,
    getCurrentSettings,
    nextNavSeq,
    getNavSeq,
    getCurrentNav,
    setCurrentNav,
    getCurrentView,
    getCurrentVideoId,
    setCurrentPageDescription,
    setCurrentPageOwned,
    getLibraryItems,
    setLibraryItems,
    getLocalPlaylists,
    getLastQuery,
    setLastQuery,
    getCurrentFilter,
    setCurrentFilter,
    getSavedSearchQuery,
    getSavedSearchScroll,
    openSettingsPage,
    waitForSplash
  } = deps;

  let chunkObservers = [];
  let homeMoreObserver = null;
  let homeMoreLoading = false;
  let homeMoreAppended = false;
  const pageCache = new Map();

  function loadPersistedCache(key) {
    try {
      const raw = localStorage.getItem(PAGE_CACHE_LS_PREFIX + key);
      if (!raw) return null;
      const parsed = JSON.parse(raw);
      if (!parsed || !parsed.res || !parsed.res.ok || !Number.isFinite(parsed.at)) return null;
      if (Date.now() - parsed.at > PAGE_CACHE_MAX_AGE_MS) {
        localStorage.removeItem(PAGE_CACHE_LS_PREFIX + key);
        return null;
      }
      return { at: parsed.at, res: parsed.res, promise: null };
    } catch {
      return null;
    }
  }

  function persistCacheEntry(kind, key, entry) {
    if (!PERSIST_CACHE_KINDS.has(kind)) return;
    try {
      const raw = JSON.stringify({ at: entry.at, res: entry.res });
      if (raw.length > PAGE_CACHE_LS_MAX_BYTES) return;
      localStorage.setItem(PAGE_CACHE_LS_PREFIX + key, raw);
    } catch {
      // ignore quota/serialization errors
    }
  }

  function invalidatePageCache(prefix) {
    if (!prefix) {
      pageCache.clear();
      try {
        const toRemove = [];
        for (let i = 0; i < localStorage.length; i++) {
          const k = localStorage.key(i);
          if (k && k.startsWith(PAGE_CACHE_LS_PREFIX)) toRemove.push(k);
        }
        toRemove.forEach((k) => localStorage.removeItem(k));
      } catch {
        // ignore
      }
      return;
    }
    for (const k of [...pageCache.keys()]) {
      if (k === prefix || k.startsWith(prefix)) pageCache.delete(k);
    }
    try {
      const toRemove = [];
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k && k.startsWith(PAGE_CACHE_LS_PREFIX + prefix)) toRemove.push(k);
      }
      toRemove.forEach((k) => localStorage.removeItem(k));
    } catch {
      // ignore
    }
  }

  function isOverlayOpen() {
    const modal = document.getElementById('modalOverlay');
    if (modal && !modal.hidden && modal.style.display !== 'none') return true;
    const ctx = els.contextMenu;
    if (ctx && !ctx.hidden) return true;
    return false;
  }
  let homeHasMore = false;
  let homeSeenSectionKeys = new Set();
  let pageShuffleTimer = null;
  let suggestSeq = 0;
  let suggestTimer = null;
  let suggestBlurTimer = null;

  function fillSubtitleSegments(el, item, includeDuration = true) {
    const segments = (item.subtitle || '').split(' • ').map((s) => s.trim()).filter(Boolean);
    if (includeDuration && item.duration && !segments.includes(item.duration)) segments.push(item.duration);
    if (!segments.length) {
      el.textContent = item.kind || '';
      return;
    }
    segments.forEach((text, idx) => {
      let target = null;
      if (item.artistId && item.artistName && text === item.artistName) {
        target = { kind: 'artist', id: item.artistId };
      } else if (item.albumId && item.albumName && text === item.albumName) {
        target = { kind: 'album', id: item.albumId };
      }
      if (target) {
        const link = document.createElement('span');
        link.className = 'sub-link';
        link.textContent = text;
        link.addEventListener('click', (e) => { e.stopPropagation(); openItem(target); });
        el.appendChild(link);
      } else {
        el.appendChild(document.createTextNode(text));
      }
      if (idx < segments.length - 1) el.appendChild(document.createTextNode(' • '));
    });
  }

  function makeRow(item, index, opts = {}) {
    const btn = document.createElement('div');
    btn.className = 'search-row';
    btn.setAttribute('role', 'button');
    btn.tabIndex = 0;
    if (item.id) btn.dataset.vid = item.id;
    if (typeof index === 'number') btn.style.animationDelay = `${Math.min(index * 35, 400)}ms`;
    if (item.thumbnail) {
      const wrap = document.createElement('span');
      wrap.className = 'thumb-wrap' + (item.kind === 'artist' ? ' circle' : '') + (item.kind === 'video' ? ' video' : '');
      const img = document.createElement('img');
      img.alt = '';
      img.loading = 'lazy';
      img.decoding = 'async';
      if (item.kind === 'artist') img.className = 'circle';
      img.src = listThumb(item.thumbnail, 120);
      const play = document.createElement('span');
      play.className = 'thumb-play';
      play.innerHTML = '<svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>';
      wrap.append(img, play);
      btn.appendChild(wrap);
    } else {
      const idx = document.createElement('span');
      idx.className = 'r-index';
      idx.textContent = typeof index === 'number' ? String(index + 1) : '♪';
      btn.appendChild(idx);
    }
    const meta = document.createElement('span');
    meta.className = 'r-meta';
    const title = document.createElement('span');
    title.className = 'r-title';
    title.textContent = item.title;
    const sub = document.createElement('span');
    sub.className = 'r-sub';
    fillSubtitleSegments(sub, item, false);
    meta.append(title, sub);
    btn.appendChild(meta);
    if (item.kind !== 'song' && item.kind !== 'video') {
      const badge = document.createElement('span');
      badge.className = 'kind-badge';
      badge.textContent = item.kind;
      btn.appendChild(badge);
    } else if (item.duration) {
      const dur = document.createElement('span');
      dur.className = 'r-duration';
      dur.textContent = item.duration;
      btn.appendChild(dur);
    }
    const eq = document.createElement('span');
    eq.className = 'eq';
    eq.innerHTML = '<i></i><i></i><i></i>';
    btn.appendChild(eq);
    if (opts.onDeleteItem) {
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'row-delete';
      del.textContent = '×';
      del.title = '履歴から削除';
      del.setAttribute('aria-label', '履歴から削除');
      del.addEventListener('click', (e) => {
        e.stopPropagation();
        opts.onDeleteItem(item, btn);
      });
      btn.appendChild(del);
    }
    btn.appendChild(makeMenuButton(item));
    btn.addEventListener('click', () => openItem(item));
    btn.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      openContextMenu(item, btn, { x: e.clientX, y: e.clientY });
    });
    btn.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); openItem(item); }
    });
    return btn;
  }

  function makeCard(item, index) {
    const btn = document.createElement('div');
    btn.className = 'card-item';
    btn.setAttribute('role', 'button');
    btn.tabIndex = 0;
    if (item.id) btn.dataset.vid = item.id;
    if (typeof index === 'number') btn.style.animationDelay = `${Math.min(index * 40, 480)}ms`;
    if (item.thumbnail) {
      const img = document.createElement('img');
      img.alt = '';
      img.loading = 'lazy';
      img.decoding = 'async';
      if (item.kind === 'artist') img.className = 'circle';
      img.src = listThumb(item.thumbnail, 280);
      btn.appendChild(img);
    } else {
      const ph = document.createElement('div');
      ph.className = 'card-ph';
      ph.textContent = (item.title || '♪').charAt(0);
      btn.appendChild(ph);
    }
    const title = document.createElement('span');
    title.className = 'card-title';
    title.textContent = item.title;
    const sub = document.createElement('span');
    sub.className = 'card-sub';
    sub.textContent = item.subtitle || item.kind || '';
    btn.append(title, sub);
    btn.appendChild(makeMenuButton(item));
    btn.addEventListener('click', () => openItem(item));
    btn.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      openContextMenu(item, btn, { x: e.clientX, y: e.clientY });
    });
    btn.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); openItem(item); }
    });
    return btn;
  }

  function renderSkeletons(container, count = 6) {
    container.textContent = '';
    const widths = [88, 62, 74, 50, 81, 66, 58, 77];
    for (let i = 0; i < count; i++) {
      const row = document.createElement('div');
      row.className = 'skeleton-row';
      const thumb = document.createElement('div');
      thumb.className = 'sk-thumb';
      const lines = document.createElement('div');
      lines.className = 'sk-lines';
      const l1 = document.createElement('div');
      l1.className = 'sk-line';
      l1.style.width = `${widths[i % widths.length]}%`;
      const l2 = document.createElement('div');
      l2.className = 'sk-line short';
      l2.style.width = `${Math.max(34, widths[(i + 3) % widths.length] - 18)}%`;
      lines.append(l1, l2);
      row.append(thumb, lines);
      container.appendChild(row);
    }
  }

  function makeCarousel(items) {
    const car = document.createElement('div');
    car.className = 'card-carousel';
    items.forEach((item, i) => car.appendChild(makeCard(item, i)));
    return car;
  }

  function sectionHead(title, scroller) {
    const head = document.createElement('div');
    head.className = 'section-head';
    const h = document.createElement('h3');
    h.className = 'section-title';
    h.textContent = title;
    head.appendChild(h);
    if (scroller) {
      const nav = document.createElement('div');
      nav.className = 'carousel-nav';
      for (const dir of [-1, 1]) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'glass-btn';
        b.textContent = dir < 0 ? '‹' : '›';
        b.title = dir < 0 ? '前へ' : '次へ';
        b.addEventListener('click', () => scroller.scrollBy({ left: dir * 560, behavior: 'smooth' }));
        nav.appendChild(b);
      }
      head.appendChild(nav);
    }
    return head;
  }

  function clearChunkObservers() {
    for (const obs of chunkObservers) obs.disconnect();
    chunkObservers = [];
  }

  function renderChunked(parent, items, makeEl, initialCount = 36, chunkSize = 40) {
    if (!items || !items.length) return;
    const firstEnd = Math.min(items.length, initialCount);
    const frag = document.createDocumentFragment();
    for (let i = 0; i < firstEnd; i++) {
      frag.appendChild(makeEl(items[i], i));
    }
    parent.appendChild(frag);
    if (firstEnd >= items.length) return;

    let offset = firstEnd;
    const sentinel = document.createElement('div');
    sentinel.className = 'chunk-sentinel';
    sentinel.style.height = '1px';
    parent.appendChild(sentinel);

    const obs = new IntersectionObserver((entries) => {
      if (!entries.some((e) => e.isIntersecting)) return;
      if (!parent.isConnected) {
        obs.disconnect();
        return;
      }
      const nextEnd = Math.min(items.length, offset + chunkSize);
      const batch = document.createDocumentFragment();
      for (let i = offset; i < nextEnd; i++) {
        batch.appendChild(makeEl(items[i], i));
      }
      offset = nextEnd;
      parent.insertBefore(batch, sentinel);
      if (offset >= items.length) {
        sentinel.remove();
        obs.disconnect();
      }
    }, { root: els.pageSections, rootMargin: '600px' });
    obs.observe(sentinel);
    chunkObservers.push(obs);
  }

  function renderSections(container, sections, opts = {}) {
    const numbered = !!opts.numbered;
    const cards = !!opts.cards;
    if (!opts.append) {
      clearChunkObservers();
      container.textContent = '';
    }
    for (const sec of sections || []) {
      if (!sec.items || !sec.items.length) continue;
      const block = document.createElement('div');
      block.className = 'section-block';
      const songItems = sec.items.filter((i) => i.kind === 'song' || i.kind === 'video');
      const cardItems = sec.items.filter((i) => i.kind !== 'song' && i.kind !== 'video');
      if (cards && cardItems.length && opts.grid) {
        if (sec.title) {
          const h = document.createElement('h3');
          h.className = 'section-title';
          h.textContent = sec.title;
          block.appendChild(h);
        }
        const grid = document.createElement('div');
        grid.className = 'card-grid';
        renderChunked(grid, cardItems, (item, i) => makeCard(item, i));
        block.appendChild(grid);
      } else if (cards && cardItems.length) {
        const car = makeCarousel(cardItems);
        block.appendChild(sectionHead(sec.title || '', car));
        block.appendChild(car);
      } else if (sec.title) {
        const h = document.createElement('h3');
        h.className = 'section-title';
        h.textContent = sec.title;
        block.appendChild(h);
      }
      if (songItems.length || !cards) {
        const list = document.createElement('div');
        list.className = 'section-items' + (opts.twoCol ? ' two-col' : '');
        const rows = cards ? songItems : sec.items;
        renderChunked(list, rows, (item, i) => makeRow(item, numbered ? i : undefined, opts));
        block.appendChild(list);
      }
      container.appendChild(block);
    }
  }

  function homeSecKey(sec) {
    const items = sec.items || [];
    const first = items[0];
    return `${sec.title || ''}|${first ? first.id : ''}|${items.length}`;
  }

  function stopHomeMore() {
    if (homeMoreObserver) { homeMoreObserver.disconnect(); homeMoreObserver = null; }
    homeMoreLoading = false;
    homeMoreAppended = false;
    homeHasMore = false;
  }

  function setupHomeMore(page) {
    stopHomeMore();
    const setupNavSeq = getNavSeq();
    homeSeenSectionKeys = new Set((page.sections || []).map(homeSecKey));
    homeHasMore = !!page.hasMore;
    if (!homeHasMore) return;
    const sentinel = document.createElement('div');
    sentinel.className = 'home-more-sentinel';
    els.pageSections.appendChild(sentinel);
    homeMoreObserver = new IntersectionObserver(async (entries) => {
      if (!entries.some((e) => e.isIntersecting) || homeMoreLoading || !homeHasMore) return;
      homeMoreLoading = true;
      try {
        const res = await window.lunar.getHomeMore();
        if (setupNavSeq !== getNavSeq()) return;
        if (res && res.ok) {
          const fresh = (res.sections || []).filter((s) => {
            const k = homeSecKey(s);
            if (homeSeenSectionKeys.has(k)) return false;
            homeSeenSectionKeys.add(k);
            return true;
          });
          if (fresh.length) {
            homeMoreAppended = true;
            renderSections(els.pageSections, fresh, { cards: true, twoCol: true, grid: true, append: true });
          }
          homeHasMore = !!res.hasMore;
        } else {
          homeHasMore = false;
        }
      } catch {
        if (setupNavSeq !== getNavSeq()) return;
        homeHasMore = false;
      } finally {
        if (setupNavSeq === getNavSeq()) homeMoreLoading = false;
      }
      if (setupNavSeq !== getNavSeq()) return;
      if (homeHasMore) els.pageSections.appendChild(sentinel);
      else sentinel.remove();
    }, { root: els.pageSections, rootMargin: '800px' });
    homeMoreObserver.observe(sentinel);
  }

  function renderEmptyCard(container, title, subtitle, actions = []) {
    container.textContent = '';
    const card = document.createElement('div');
    card.className = 'page-empty-card';
    const h = document.createElement('h3');
    h.textContent = title;
    const p = document.createElement('p');
    p.textContent = subtitle;
    card.append(h, p);
    if (actions.length) {
      const row = document.createElement('div');
      row.className = 'page-empty-actions';
      for (const a of actions) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'chip' + (a.primary ? ' active' : '');
        b.textContent = a.label;
        b.addEventListener('click', a.onClick);
        row.appendChild(b);
      }
      card.appendChild(row);
    }
    container.appendChild(card);
  }

  function renderLibraryFilter(kind, restore) {
    const items = getLibraryItems().filter((i) => kind === 'all' || i.kind === kind);
    if (!items.length) {
      renderEmptyCard(
        els.pageSections,
        'アイテムがありません',
        'このカテゴリにはまだ項目がありません。検索やホームから追加できます。'
      );
    } else {
      renderSections(els.pageSections, [{ title: '', items }], { cards: true, grid: true });
    }
    if (restore) restorePageScroll();
  }

  function renderPage(page) {
    setNav(page.kind === 'home' ? 'home' : page.kind === 'library' ? 'library' : page.kind === 'history' ? 'history' : page.kind === 'stats' ? 'stats' : page.kind === 'settings' ? 'settings' : '');
    els.pageHero.classList.toggle('artist-hero', page.kind === 'artist');
    els.pageHero.classList.toggle('root-hero', ['home', 'library', 'history', 'stats', 'settings'].includes(page.kind));
    els.pageTitle.textContent = page.kind === 'home' ? greeting() : (page.title || '');
    els.pageSubtitle.textContent = page.kind === 'home' ? 'あなたへのおすすめ' : (page.subtitle || '');
    const desc = page.description || '';
    setCurrentPageDescription(desc);
    els.pageDescription.textContent = desc;
    els.pageDescription.hidden = !desc;
    if (page.thumbnail) {
      els.pageThumb.src = hiResThumb(page.thumbnail, 800);
      els.pageThumb.style.display = '';
      els.pageThumb.style.borderRadius = page.kind === 'artist' ? '' : '16px';
    } else {
      els.pageThumb.removeAttribute('src');
      els.pageThumb.style.display = 'none';
    }
    if (page.playAll && page.playAll.id) {
      els.pagePlayAll.hidden = false;
      els.pagePlayAll.onclick = () => {
        optimisticPlay(page.playAll);
        window.lunar.playVideo(page.playAll.id, page.playAll.playlistId || '', page.playAll);
      };
      els.pageShuffle.hidden = false;
      els.pageShuffle.onclick = () => {
        const id = page.playAll.id;
        if (pageShuffleTimer) clearTimeout(pageShuffleTimer);
        optimisticPlay(page.playAll);
        window.lunar.playVideo(id, page.playAll.playlistId || '', page.playAll);
        pageShuffleTimer = setTimeout(() => {
          pageShuffleTimer = null;
          if (getCurrentVideoId() === id) window.lunar.shuffle();
        }, 2600);
      };
    } else {
      els.pagePlayAll.hidden = true;
      els.pagePlayAll.onclick = null;
      els.pageShuffle.hidden = true;
      els.pageShuffle.onclick = null;
    }
    setCurrentPageOwned(page.kind === 'playlist' && 'owned' in page ? page.owned : null);
    els.libraryChips.hidden = page.kind !== 'library';
    updateManageBtn();
    if (page.kind === 'playlist') refreshMyPlaylists();
    if (page.kind === 'settings') {
      renderSettingsPage();
      return;
    }
    if (page.kind === 'stats') {
      renderStatsPage(page.stats);
      return;
    }
    els.homeExtras.hidden = page.kind !== 'home';
    if (page.kind === 'home') {
      const picks = page.quickPicks && page.quickPicks.length
        ? page.quickPicks
        : (page.sections || []).flatMap((s) => s.items || []).filter((i) => i.kind === 'song' || i.kind === 'video').slice(0, 6);
      els.quickPicks.textContent = '';
      picks.forEach((item, i) => {
        const tile = document.createElement('button');
        tile.type = 'button';
        tile.className = 'quick-tile';
        tile.dataset.vid = item.id || '';
        tile.style.animationDelay = `${Math.min(i * 45, 400)}ms`;
        if (item.thumbnail) {
          const img = document.createElement('img');
          img.alt = '';
          img.loading = 'lazy';
          img.decoding = 'async';
          img.src = listThumb(item.thumbnail, 120);
          tile.appendChild(img);
        }
        const meta = document.createElement('span');
        meta.className = 'r-meta';
        const t = document.createElement('span');
        t.className = 'r-title';
        t.textContent = item.title;
        const sub = document.createElement('span');
        sub.className = 'r-sub';
        sub.textContent = item.subtitle || '';
        meta.append(t, sub);
        tile.appendChild(meta);
        tile.addEventListener('click', () => openItem(item));
        els.quickPicks.appendChild(tile);
      });
      const sections = [...(page.sections || [])];
      if (!picks.length && !sections.length) {
        renderEmptyCard(
          els.pageSections,
          'ホームを読み込めませんでした',
          'ネットワーク接続を確認して再試行してください。',
          [{ label: '再試行', primary: true, onClick: () => openPage(greeting(), () => window.lunar.getHome(), { kind: 'home', push: false }) }]
        );
        return;
      }
      // Drop the feed's own quick-picks shelf only when the tiles above
      // already cover most of it (history-based picks leave it intact).
      const pickIds = new Set(picks.map((i) => i.id));
      const firstSongsIdx = sections.findIndex((s) => (s.items || []).some((i) => i.kind === 'song' || i.kind === 'video'));
      if (firstSongsIdx >= 0) {
        const secItems = sections[firstSongsIdx].items || [];
        const overlap = secItems.filter((i) => pickIds.has(i.id)).length;
        if (secItems.length && overlap >= Math.max(3, secItems.length / 2)) sections.splice(firstSongsIdx, 1);
      }
      renderSections(els.pageSections, sections, { cards: true, twoCol: true, grid: true });
      els.pageSections.prepend(els.homeExtras);
      setupHomeMore(page);
      restorePageScroll();
      return;
    }
    if (page.kind === 'library') {
      const items = (page.sections || []).flatMap((s) => s.items || []);
      const libSeen = new Set(items.map((i) => barePlId(i.id)));
      for (const lp of getLocalPlaylists()) {
        if (!libSeen.has(barePlId(lp.id))) {
          items.push({ kind: 'playlist', id: lp.id, title: lp.title, thumbnail: lp.thumbnail || '', subtitle: 'プレイリスト' });
        }
      }
      setLibraryItems(items);
      els.libraryChips.querySelectorAll('.chip[data-kind]').forEach((c) => {
        c.classList.toggle('active', c.dataset.kind === 'all');
      });
      renderLibraryFilter('all', true);
      return;
    }
    if (page.kind === 'history') {
      renderSections(els.pageSections, page.sections, {
        onDeleteItem: async (item, rowEl) => {
          rowEl.remove();
          const res = await window.lunar.deleteHistoryItem(item.id).catch((err) => ({ ok: false, error: err.message }));
          invalidatePageCache('history:');
          if (!res || !res.ok) {
            showToast({
              title: '履歴から削除できませんでした',
              artist: (res && res.error) || item.title
            });
            openPage('履歴', () => window.lunar.getHistory(), { kind: 'history', push: false, force: true });
          }
        }
      });
      restorePageScroll();
      return;
    }
    const numbered = page.kind === 'album' || page.kind === 'playlist';
    renderSections(els.pageSections, page.sections, { numbered, cards: page.kind === 'home' || page.kind === 'artist' });
    restorePageScroll();
  }

  async function openPage(title, factory, opts = {}) {
    const seq = nextNavSeq();
    if (opts.push !== false) pushCurrentNav();
    const kind = opts.kind || '';
    const cacheable = Object.prototype.hasOwnProperty.call(PAGE_CACHE_TTL_MS, kind);
    const cacheKey = cacheable ? (opts.cacheKey || `${kind}:${opts.id || ''}`) : '';
    const ttlMs = cacheable ? PAGE_CACHE_TTL_MS[kind] : 0;

    setCurrentNav({ type: 'page', kind, id: opts.id || '', title });
    setView('page');
    els.pageTitle.textContent = title;
    els.pageSubtitle.textContent = '';
    els.pageDescription.hidden = true;
    els.pageDescription.textContent = '';
    els.pageThumb.style.display = 'none';
    els.pagePlayAll.hidden = true;
    els.pageShuffle.hidden = true;
    els.pageManageBtn.hidden = true;
    els.pageSaveBtn.hidden = true;
    els.libraryChips.hidden = true;
    els.homeExtras.hidden = true;
    stopHomeMore();
    els.pageSections.textContent = '';
    els.pageStatus.textContent = '';
    els.pageHero.classList.remove('artist-hero');
    els.pageHero.classList.remove('root-hero');

    let entry = null;
    if (cacheable && !opts.force) {
      entry = pageCache.get(cacheKey) || null;
      if (!entry && PERSIST_CACHE_KINDS.has(kind)) {
        entry = loadPersistedCache(cacheKey);
        if (entry) pageCache.set(cacheKey, entry);
      }
      if (!entry && kind === 'home' && typeof window.lunar.getHomeCached === 'function') {
        const diskRes = await window.lunar.getHomeCached().catch(() => null);
        if (seq !== getNavSeq()) return;
        if (diskRes && diskRes.ok && diskRes.page) {
          entry = { at: Number(diskRes.savedAt) || 0, res: diskRes, promise: null };
          pageCache.set(cacheKey, entry);
          persistCacheEntry(kind, cacheKey, entry);
        }
      }
      if (entry && entry.res && Date.now() - entry.at > PAGE_CACHE_MAX_AGE_MS) {
        pageCache.delete(cacheKey);
        entry = null;
      }
    }

    const startFetch = () => {
      const existing = cacheable ? pageCache.get(cacheKey) : null;
      if (existing && existing.promise) return existing.promise;
      const promise = factory()
        .catch((err) => ({ ok: false, error: (err && err.message) || '不明なエラー' }))
        .then((res) => {
          if (cacheable && res && res.ok) {
            const nextEntry = { at: Date.now(), res, promise: null };
            pageCache.set(cacheKey, nextEntry);
            persistCacheEntry(kind, cacheKey, nextEntry);
          } else if (cacheable) {
            const cur = pageCache.get(cacheKey);
            if (cur && cur.promise === promise) cur.promise = null;
          }
          return res;
        });
      if (cacheable) {
        if (existing) existing.promise = promise;
        else pageCache.set(cacheKey, { at: 0, res: null, promise });
      }
      return promise;
    };

    const showError = (res) => {
      els.pageSections.textContent = '';
      if (res && res.needsLogin) {
        els.pageStatus.textContent = 'ログインが必要です。設定画面の「YouTube Music 認証」からログインしてください。';
        renderEmptyCard(
          els.pageSections,
          'YouTube Music にログインしていません',
          'ライブラリや個人用プレイリストを表示するには、設定画面から Cookie 認証またはアプリ内ログインを行ってください。',
          typeof openSettingsPage === 'function'
            ? [{ label: '設定でログイン', primary: true, onClick: () => openSettingsPage() }]
            : []
        );
      } else {
        const errText = (res && res.error) || '不明なエラー';
        els.pageStatus.textContent = `読み込みに失敗しました: ${errText}`;
        renderEmptyCard(
          els.pageSections,
          '読み込みに失敗しました',
          errText,
          [{ label: '再試行', primary: true, onClick: () => openPage(title, factory, { ...opts, push: false, force: true }) }]
        );
      }
    };

    if (entry && entry.res && entry.res.ok) {
      const renderedJson = (() => {
        try { return JSON.stringify(entry.res.page); } catch { return ''; }
      })();
      if (opts.afterSplash && typeof waitForSplash === 'function') {
        renderSkeletons(els.pageSections, 6);
        await waitForSplash();
        await new Promise((r) => requestAnimationFrame(r));
        if (seq !== getNavSeq()) return;
      }
      els.pageSections.textContent = '';
      els.pageStatus.textContent = '';
      renderPage(entry.res.page);

      if (Date.now() - entry.at >= ttlMs) {
        startFetch().then((res) => {
          if (!res || !res.ok) return;
          if (seq !== getNavSeq()) return;
          if (isOverlayOpen()) return;
          if (kind === 'home' && homeMoreAppended) return;
          const freshJson = (() => {
            try { return JSON.stringify(res.page); } catch { return ''; }
          })();
          if (freshJson && freshJson === renderedJson) return;
          const prevScroll = els.pageSections.scrollTop;
          renderPage(res.page);
          els.pageSections.scrollTop = prevScroll;
        });
      }
      return;
    }

    renderSkeletons(els.pageSections, 6);
    const res = await startFetch();
    if (opts.afterSplash && typeof waitForSplash === 'function') {
      await waitForSplash();
      await new Promise((r) => requestAnimationFrame(r));
    }
    if (seq !== getNavSeq()) return;
    if (!res || !res.ok) {
      showError(res);
      return;
    }
    els.pageStatus.textContent = '';
    renderPage(res.page);
  }

  function renderTopCard(item) {
    const playable = item.kind === 'song' || item.kind === 'video';
    const card = document.createElement('div');
    card.className = 'top-card top-card--' + item.kind;
    card.setAttribute('role', 'button');
    card.tabIndex = 0;
    card.setAttribute('aria-label', `${item.title}（${KIND_LABELS[item.kind] || item.kind}）`);

    if (item.thumbnail) {
      const thumbWrap = document.createElement('span');
      thumbWrap.className = 'top-thumb-wrap';
      const img = document.createElement('img');
      img.className = 'top-thumb' + (item.kind === 'artist' ? ' circle' : '');
      img.alt = '';
      img.loading = 'lazy';
      img.decoding = 'async';
      img.src = listThumb(item.thumbnail, 320);
      thumbWrap.appendChild(img);
      if (playable) {
        const thumbPlay = document.createElement('button');
        thumbPlay.type = 'button';
        thumbPlay.className = 'top-thumb-play';
        thumbPlay.title = '再生';
        thumbPlay.setAttribute('aria-label', '再生');
        thumbPlay.innerHTML = '<svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg>';
        thumbPlay.addEventListener('click', (e) => { e.stopPropagation(); openItem(item); });
        thumbWrap.appendChild(thumbPlay);
      }
      card.appendChild(thumbWrap);
      sampleArtworkRgb(item.thumbnail, (rgb) => card.style.setProperty('--top-rgb', rgb));
    }

    const body = document.createElement('div');
    body.className = 'top-body';
    const eyebrow = document.createElement('span');
    eyebrow.className = 'top-eyebrow';
    eyebrow.textContent = KIND_LABELS[item.kind] || item.kind;
    const title = document.createElement('span');
    title.className = 'top-title';
    title.textContent = item.title;
    const sub = document.createElement('span');
    sub.className = 'top-sub';
    fillSubtitleSegments(sub, item);
    body.append(eyebrow, title, sub);
    card.appendChild(body);

    const actions = document.createElement('div');
    actions.className = 'top-actions';
    if (playable) {
      const save = document.createElement('button');
      save.type = 'button';
      save.className = 'glass-btn top-save';
      save.innerHTML = '<svg viewBox="0 0 24 24"><path d="M6 3h12v18l-6-4.2L6 21z"/></svg><span>保存</span>';
      const saveLabel = save.querySelector('span');
      save.addEventListener('click', async (e) => {
        e.stopPropagation();
        save.disabled = true;
        const res = await window.lunar.saveTrack(item.id).catch(() => null);
        save.disabled = false;
        if (res && res.ok) {
          invalidatePageCache('library:');
          saveLabel.textContent = '保存済み';
          save.classList.add('active');
          save.setAttribute('aria-pressed', 'true');
        } else {
          els.searchStatus.textContent = res && res.error ? res.error : '保存できませんでした（ログインが必要です）';
        }
      });
      actions.appendChild(save);
    }
    const play = document.createElement('button');
    play.type = 'button';
    play.className = 'top-play-btn';
    play.innerHTML = playable
      ? '<svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg><span>再生</span>'
      : '<svg viewBox="0 0 24 24"><path d="M5 12h14M13 5l7 7-7 7" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg><span>開く</span>';
    play.addEventListener('click', (e) => { e.stopPropagation(); openItem(item); });
    actions.appendChild(play);
    const menu = makeMenuButton(item);
    menu.classList.add('top-menu-btn');
    actions.appendChild(menu);
    card.appendChild(actions);

    card.addEventListener('click', () => openItem(item));
    card.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') { e.preventDefault(); openItem(item); }
    });
    return card;
  }

  function renderSearchAll(data) {
    els.searchList.textContent = '';
    if (data.top) els.searchList.appendChild(renderTopCard(data.top));
    const groups = [
      ['songs', '曲'], ['videos', 'ビデオ'], ['albums', 'アルバム'],
      ['artists', 'アーティスト'], ['playlists', 'プレイリスト']
    ];
    let total = data.top ? 1 : 0;
    for (const [key, label] of groups) {
      const items = (data.groups && data.groups[key]) || [];
      total += items.length;
      if (!items.length) continue;
      const block = document.createElement('div');
      block.className = 'section-block';
      if (key === 'albums' || key === 'playlists') {
        const car = makeCarousel(items);
        block.append(sectionHead(label, car), car);
      } else {
        const h = document.createElement('h3');
        h.className = 'section-title';
        h.textContent = label;
        const list = document.createElement('div');
        list.className = 'section-items';
        items.forEach((item) => list.appendChild(makeRow(item)));
        block.append(h, list);
      }
      els.searchList.appendChild(block);
    }
    return total;
  }

  async function doSearch(q, filter) {
    const seq = nextNavSeq();
    setLastQuery(q);
    setCurrentFilter(filter);
    const currentNav = getCurrentNav();
    if (currentNav && currentNav.type === 'search') setCurrentNav({ ...currentNav, query: q, filter });
    els.filterChips.querySelectorAll('.chip').forEach((c) => {
      c.classList.toggle('active', c.dataset.filter === filter);
    });
    els.searchStatus.textContent = '';
    renderSkeletons(els.searchList, 8);
    const res = await window.lunar.searchAll(q, filter).catch((err) => ({ ok: false, error: (err && err.message) || '不明なエラー' }));
    if (seq !== getNavSeq()) return;
    if (!res || !res.ok) {
      els.searchStatus.textContent = `検索に失敗しました: ${(res && res.error) || '不明なエラー'}（Browse表示で公式検索も使えます）`;
      return;
    }
    const total = renderSearchAll(res.data);
    els.searchStatus.textContent = total ? `${total}件` : '結果が見つかりませんでした';
    if (q === getSavedSearchQuery() && getSavedSearchScroll()) els.searchList.scrollTop = getSavedSearchScroll();
  }

  function hideSuggestions() {
    suggestSeq++;
    clearTimeout(suggestTimer);
    suggestTimer = null;
    clearTimeout(suggestBlurTimer);
    suggestBlurTimer = null;
    els.searchSuggest.hidden = true;
  }

  function recentSearches() {
    try {
      const a = JSON.parse(localStorage.getItem('lunar-recent-searches') || '[]');
      return Array.isArray(a) ? a : [];
    } catch {
      return [];
    }
  }

  function pushRecentSearch(q) {
    const currentSettings = getCurrentSettings();
    if (currentSettings && currentSettings.recordSearchHistory === false) return;
    try {
      const next = [q, ...recentSearches().filter((x) => x !== q)].slice(0, 8);
      localStorage.setItem('lunar-recent-searches', JSON.stringify(next));
    } catch { /* storage unavailable */ }
  }

  function startSearch(q) {
    if (!q) return;
    pushRecentSearch(q);
    hideSuggestions();
    if (getCurrentView() !== 'search') pushCurrentNav();
    setCurrentNav({ type: 'search', query: q, filter: 'all' });
    setView('search');
    els.searchTitle.textContent = `「${q}」の検索結果`;
    doSearch(q, 'all');
  }

  function suggestLabel(text) {
    const d = document.createElement('div');
    d.className = 'suggest-label';
    d.textContent = text;
    return d;
  }

  function suggestRow(label, sub, thumb, onClick, opts = {}) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'suggest-row';
    if (opts.icon) {
      const ic = document.createElement('span');
      ic.className = 'suggest-icon';
      ic.textContent = opts.icon;
      b.appendChild(ic);
    }
    if (thumb) {
      const img = document.createElement('img');
      img.alt = '';
      img.loading = 'lazy';
      img.decoding = 'async';
      img.src = listThumb(thumb, 120);
      b.appendChild(img);
    }
    const meta = document.createElement('span');
    meta.className = 'r-meta';
    const t = document.createElement('span');
    t.className = 'r-title';
    t.textContent = label;
    meta.appendChild(t);
    if (sub) {
      const s = document.createElement('span');
      s.className = 'r-sub';
      s.textContent = sub;
      meta.appendChild(s);
    }
    b.appendChild(meta);
    if (opts.onDelete) {
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'suggest-delete';
      del.textContent = '×';
      del.title = '履歴から削除';
      del.setAttribute('aria-label', '履歴から削除');
      del.addEventListener('mousedown', (e) => e.preventDefault());
      del.addEventListener('click', (e) => {
        e.stopPropagation();
        opts.onDelete();
      });
      b.appendChild(del);
    }
    b.addEventListener('mousedown', (e) => e.preventDefault());
    b.addEventListener('click', onClick);
    return b;
  }

  function deleteRecentSearch(term) {
    try {
      const next = recentSearches().filter((x) => x !== term);
      localStorage.setItem('lunar-recent-searches', JSON.stringify(next));
    } catch { /* storage unavailable */ }
    showSuggestions();
  }

  function clearRecentSearches() {
    try { localStorage.removeItem('lunar-recent-searches'); } catch { /* ignore */ }
    showSuggestions();
  }

  async function showSuggestions() {
    if (document.activeElement !== els.searchInput) {
      els.searchSuggest.hidden = true;
      return;
    }
    const seq = ++suggestSeq;
    const q = els.searchInput.value.trim();
    const panel = els.searchSuggest;
    const currentSettings = getCurrentSettings();
    panel.textContent = '';
    if (!q) {
      const recents = currentSettings && currentSettings.recordSearchHistory === false ? [] : recentSearches();
      if (recents.length) {
        const head = document.createElement('div');
        head.className = 'suggest-label suggest-label-row';
        const lab = document.createElement('span');
        lab.textContent = '検索履歴';
        const clear = document.createElement('button');
        clear.type = 'button';
        clear.className = 'suggest-clear';
        clear.textContent = 'すべて削除';
        clear.addEventListener('mousedown', (e) => e.preventDefault());
        clear.addEventListener('click', clearRecentSearches);
        head.append(lab, clear);
        panel.appendChild(head);
        recents.forEach((term) => panel.appendChild(suggestRow(term, '', null, () => startSearch(term), {
          icon: '◷',
          onDelete: () => deleteRecentSearch(term)
        })));
        panel.hidden = false;
      } else {
        panel.hidden = true;
      }
      try {
        if (!(currentSettings && currentSettings.showRecentPlays === false)) {
          const h = await window.lunar.getHistory();
          if (seq !== suggestSeq || document.activeElement !== els.searchInput) return;
          const items = ((h.page && h.page.sections && h.page.sections[0] && h.page.sections[0].items) || []).slice(0, 5);
          if (items.length) {
            panel.appendChild(suggestLabel('最近再生した曲'));
            items.forEach((it) => panel.appendChild(suggestRow(it.title, it.subtitle || '', it.thumbnail, () => {
              hideSuggestions();
              optimisticPlay(it);
              window.lunar.playVideo(it.id, it.playlistId || '', serializeQueueItem(it));
            })));
          }
        }
      } catch { /* history unavailable */ }
      if (seq !== suggestSeq || document.activeElement !== els.searchInput) return;
      panel.hidden = !panel.children.length;
      return;
    }
    const res = await window.lunar.searchSuggestions(q).catch(() => ({ suggestions: [], rich: [] }));
    if (seq !== suggestSeq || document.activeElement !== els.searchInput) return;
    const list = res.suggestions || [];
    const rich = res.rich || [];
    if (!list.length && !rich.length) { panel.hidden = true; return; }
    list.forEach((term) => panel.appendChild(suggestRow(term, '', null, () => startSearch(term), { icon: '⌕' })));
    rich.forEach((item) => panel.appendChild(suggestRow(item.title, item.subtitle || '', item.thumbnail, () => {
      hideSuggestions();
      openItem(item);
    })));
    panel.hidden = false;
  }

  function bindEvents() {
    if (searchFormEl) {
      searchFormEl.addEventListener('submit', (e) => {
        e.preventDefault();
        startSearch(els.searchInput.value.trim());
      });
    }
    els.searchInput.addEventListener('focus', () => {
      clearTimeout(suggestBlurTimer);
      suggestBlurTimer = null;
      showSuggestions();
    });
    els.searchInput.addEventListener('input', () => {
      clearTimeout(suggestTimer);
      suggestTimer = setTimeout(showSuggestions, 250);
    });
    els.searchInput.addEventListener('blur', () => {
      clearTimeout(suggestBlurTimer);
      suggestBlurTimer = setTimeout(hideSuggestions, 180);
    });
    els.filterChips.addEventListener('click', (e) => {
      const chip = e.target.closest('.chip');
      const lastQuery = getLastQuery();
      if (!chip || !lastQuery) return;
      doSearch(lastQuery, chip.dataset.filter);
    });
    els.libraryChips.addEventListener('click', (e) => {
      const chip = e.target.closest('.chip');
      if (!chip || !chip.dataset.kind) return;
      els.libraryChips.querySelectorAll('.chip[data-kind]').forEach((c) => c.classList.toggle('active', c === chip));
      renderLibraryFilter(chip.dataset.kind);
    });
  }

  return {
    bindEvents,
    makeRow,
    makeCard,
    renderSkeletons,
    renderSections,
    stopHomeMore,
    renderLibraryFilter,
    renderPage,
    openPage,
    invalidatePageCache,
    doSearch,
    startSearch,
    hideSuggestions
  };
}
