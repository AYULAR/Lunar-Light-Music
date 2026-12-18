import { computeEffectiveCrossfadeSec, shouldTriggerCrossfade, equalPowerGains } from './crossfade-math.js';

export function createDirectPlayer({ onState, onEnded, onError, onVizLevels, isVizWanted, onSeekStream, onCrossfade }) {
  function createDeck() {
    const audio = new Audio();
    audio.preload = 'auto';
    audio.preservesPitch = true;
    return {
      audio,
      deckGain: null,
      src: null,
      activeStreamId: 0,
      mediaSource: null,
      mediaSourceUrl: '',
      sourceBuffer: null,
      chunkQueue: [],
      streamEnded: false,
      endOfStreamCalled: false,
      firstChunkAppended: false,
      seekAligned: false,
      ignoreErrors: false,
      videoId: '',
      meta: null,
      loudnessDb: null,
      knownDurationSec: 0,
      seekOffsetSec: 0
    };
  }

  const deckA = createDeck();
  const deckB = createDeck();
  let activeDeck = deckA;
  let outgoingDeck = deckB;

  let active = false;
  let currentSettings = {};
  let abLoop = null;
  let graph = null;
  let shifterPromise = null;
  let desiredRate = 1;
  let desiredVol01 = 0.8;
  let isMuted = false;
  let fadeTimer = null;
  let silenceTimer = null;
  let suspendTimer = null;
  let silenceCount = 0;
  let vizRaf = 0;
  let lastEmitAt = 0;
  let pausedByUser = false;

  // Crossfade state
  let crossfadeTriggered = false;
  let crossfadeTimer = null;
  let pendingCrossfadeSec = 0;

  // cava EQ shape for in-process 48-band visualizer sampling.
  const n0 = 48;
  const maxBin0 = 256;
  const bandRanges = [];
  const eqNorm = [];
  {
    let logs = 0;
    const tmp = [];
    for (let i = 0; i < n0; i++) {
      const lo = Math.max(1, Math.floor(Math.pow(maxBin0, i / n0)));
      const hi = Math.max(lo + 1, Math.floor(Math.pow(maxBin0, (i + 1) / n0)));
      bandRanges.push([lo, hi]);
      const freq = 50 * Math.pow(200, (i + 1) / n0);
      const eq = Math.pow(freq, 0.85) / Math.max(1, hi - lo);
      tmp.push(eq);
      logs += Math.log(eq);
    }
    const geo = Math.exp(logs / n0);
    for (let j = 0; j < n0; j++) eqNorm.push(tmp[j] / geo);
  }
  let freqBuf = null;
  const vizBandsOut = new Float32Array(n0);

  function cancelSuspend() {
    if (suspendTimer) {
      clearTimeout(suspendTimer);
      suspendTimer = null;
    }
  }

  function scheduleSuspend() {
    cancelSuspend();
    suspendTimer = setTimeout(() => {
      suspendTimer = null;
      if (graph && graph.ac && graph.ac.state === 'running' && activeDeck.audio.paused && outgoingDeck.audio.paused) {
        graph.ac.suspend().catch(() => {});
      }
    }, 2500);
  }

  function ensurePitchShifterScript() {
    if (typeof window.SignalsmithStretch === 'function') {
      return Promise.resolve(window.SignalsmithStretch);
    }
    if (shifterPromise) return shifterPromise;
    shifterPromise = (async () => {
      const jsUrl = new URL('../../node_modules/signalsmith-stretch/SignalsmithStretch.js', import.meta.url).href;
      const res = await fetch(jsUrl);
      if (!res.ok) throw new Error(`Failed to fetch SignalsmithStretch (${res.status})`);
      const src = await res.text();
      const moduleUrl = URL.createObjectURL(new Blob([src], { type: 'text/javascript' }));
      if (typeof window.SignalsmithStretch !== 'function') {
        await new Promise((resolve, reject) => {
          const s = document.createElement('script');
          s.src = moduleUrl;
          s.onload = () => resolve();
          s.onerror = () => reject(new Error('SignalsmithStretch script error'));
          document.head.appendChild(s);
        });
      }
      if (typeof window.SignalsmithStretch === 'function' && !window.SignalsmithStretch.moduleUrl) {
        window.SignalsmithStretch.moduleUrl = moduleUrl;
      }
      return window.SignalsmithStretch;
    })().catch((err) => {
      shifterPromise = null;
      throw err;
    });
    return shifterPromise;
  }

  function ensureGraph() {
    if (graph) return graph;
    const AC = window.AudioContext || window.webkitAudioContext;
    if (!AC) return null;
    const ac = new AC();
    const mixBus = ac.createGain();
    const bypass = ac.createGain();
    const shiftGain = ac.createGain();
    shiftGain.gain.value = 0;
    const pre = ac.createGain();
    const norm = ac.createGain();
    const comp = ac.createDynamicsCompressor();
    comp.knee.value = 18;
    comp.attack.value = 0.005;
    comp.release.value = 0.15;
    const vol = ac.createGain();
    vol.gain.value = isMuted ? 0 : desiredVol01;

    const freqs = [60, 230, 910, 3400, 10000];
    const bands = freqs.map((f) => {
      const b = ac.createBiquadFilter();
      b.type = f < 200 ? 'lowshelf' : f > 3000 ? 'highshelf' : 'peaking';
      b.frequency.value = f;
      b.Q.value = 0.9;
      return b;
    });
    const an = ac.createAnalyser();
    an.fftSize = 512;
    an.smoothingTimeConstant = 0.55;

    for (const d of [deckA, deckB]) {
      d.src = ac.createMediaElementSource(d.audio);
      d.deckGain = ac.createGain();
      d.deckGain.gain.value = d === activeDeck ? 1 : 0;
      d.src.connect(d.deckGain);
      d.deckGain.connect(mixBus);
      d.audio.volume = 1;
      d.audio.muted = false;
    }

    mixBus.connect(bypass);
    bypass.connect(pre);
    let node = pre;
    for (const b of bands) {
      node.connect(b);
      node = b;
    }
    node.connect(norm);
    norm.connect(comp);
    comp.connect(vol);
    vol.connect(ac.destination);
    comp.connect(an);

    graph = {
      ac, mixBus, bypass, shiftGain, pre, bands, norm, comp, vol, an,
      shifter: null, _shifterInit: null, _pitchWired: false, _pitchStopTimer: null, _sinkId: ''
    };
    return graph;
  }

  function stopVizLoop() {
    if (vizRaf) {
      cancelAnimationFrame(vizRaf);
      vizRaf = 0;
    }
  }

  function syncVizLoop() {
    const want = active && !activeDeck.audio.paused && (typeof isVizWanted === 'function' ? !!isVizWanted() : false);
    if (!want) {
      stopVizLoop();
      return;
    }
    const g = ensureGraph();
    if (!g || !g.an || vizRaf) return;
    const tick = () => {
      vizRaf = 0;
      if (!active || activeDeck.audio.paused || (typeof isVizWanted === 'function' && !isVizWanted())) return;
      vizRaf = requestAnimationFrame(tick);
      if (!freqBuf || freqBuf.length !== g.an.frequencyBinCount) {
        freqBuf = new Float32Array(g.an.frequencyBinCount);
      }
      g.an.getFloatFrequencyData(freqBuf);
      for (let i = 0; i < n0; i++) {
        const lo = bandRanges[i][0];
        const hi = Math.min(bandRanges[i][1], freqBuf.length);
        let sum = 0;
        for (let j = lo; j < hi; j++) {
          sum += Math.pow(10, freqBuf[j] / 20);
        }
        vizBandsOut[i] = Math.round(Math.min(3, sum * eqNorm[i]) * 10000) / 10000;
      }
      if (typeof onVizLevels === 'function') {
        onVizLevels({ bands: vizBandsOut, bass: vizBandsOut[0] || 0 });
      }
    };
    vizRaf = requestAnimationFrame(tick);
  }

  if (typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', syncVizLoop);
  }

  function syncSilenceTimer() {
    if (active && currentSettings && currentSettings.skipSilence) {
      if (!silenceTimer) {
        silenceTimer = setInterval(() => {
          if (!active || activeDeck.audio.paused || !graph || !graph.an) return;
          const dur = getDurationSec();
          const cur = activeDeck.audio.currentTime || 0;
          const nearIntro = cur < 15;
          const nearOutro = dur > 0 && cur > dur - 20;
          if (!nearIntro && !nearOutro) {
            silenceCount = 0;
            return;
          }
          const d = new Uint8Array(graph.an.frequencyBinCount);
          graph.an.getByteFrequencyData(d);
          let avg = 0;
          for (let i = 0; i < d.length; i++) avg += d[i];
          avg /= d.length;
          if (avg < 6) {
            silenceCount++;
            if (silenceCount >= 4 && cur > 2) {
              try { activeDeck.audio.currentTime += 1.0; } catch { /* ignore */ }
              silenceCount = 0;
            }
          } else {
            silenceCount = 0;
          }
        }, 250);
      }
    } else if (silenceTimer) {
      clearInterval(silenceTimer);
      silenceTimer = null;
      silenceCount = 0;
    }
  }

  function clearFade() {
    if (fadeTimer) {
      clearInterval(fadeTimer);
      fadeTimer = null;
    }
  }

  function clearCrossfade({ resetGains = false } = {}) {
    if (crossfadeTimer) {
      clearInterval(crossfadeTimer);
      crossfadeTimer = null;
    }
    pendingCrossfadeSec = 0;
    if (resetGains && graph && graph.ac) {
      const t = graph.ac.currentTime;
      if (activeDeck.deckGain) {
        activeDeck.deckGain.gain.cancelScheduledValues(t);
        activeDeck.deckGain.gain.setTargetAtTime(1, t, 0.015);
      }
      if (outgoingDeck.deckGain) {
        outgoingDeck.deckGain.gain.cancelScheduledValues(t);
        outgoingDeck.deckGain.gain.setTargetAtTime(0, t, 0.015);
      }
    }
  }

  async function applyAudioGraphSettings(st) {
    if (st) currentSettings = { ...st };
    const g = ensureGraph();
    if (!g) return;
    if (g.ac.state === 'suspended') {
      g.ac.resume().catch(() => {});
    }
    const pitchSemis = Math.max(-12, Math.min(12, Math.round(Number(currentSettings.pitchSemitones) || 0)));
    if (pitchSemis !== 0) {
      if (g._pitchStopTimer) { clearTimeout(g._pitchStopTimer); g._pitchStopTimer = null; }
      if (!g.shifter) {
        if (!g._shifterInit) {
          g._shifterInit = ensurePitchShifterScript().then((createStretch) => createStretch(g.ac, {
            numberOfInputs: 1,
            numberOfOutputs: 1,
            outputChannelCount: [2]
          })).then((node) => {
            if (!g._pitchWired) {
              g.mixBus.connect(node);
              node.connect(g.shiftGain);
              g.shiftGain.connect(g.pre);
              g._pitchWired = true;
            }
            g.shifter = node;
            return node;
          }).catch(() => {
            g._shifterInit = null;
            return null;
          });
        }
        try { await g._shifterInit; } catch { /* ignore */ }
      }
      const useShift = pitchSemis !== 0 && !!g.shifter;
      if (useShift) {
        try {
          await g.shifter.schedule({
            active: true,
            semitones: pitchSemis,
            tonalityHz: 8000,
            formantCompensation: !!currentSettings.pitchPreserveFormant,
            formantSemitones: 0,
            formantBaseHz: 0
          });
        } catch { /* ignore */ }
      }
      const nowShift = g.ac.currentTime;
      g.bypass.gain.setTargetAtTime(useShift ? 0 : 1, nowShift, 0.03);
      g.shiftGain.gain.setTargetAtTime(useShift ? 1 : 0, nowShift, 0.03);
    } else {
      const nowBypass = g.ac.currentTime;
      g.bypass.gain.setTargetAtTime(1, nowBypass, 0.03);
      g.shiftGain.gain.setTargetAtTime(0, nowBypass, 0.03);
      if (g.shifter && !g._pitchStopTimer) {
        g._pitchStopTimer = setTimeout(() => {
          g._pitchStopTimer = null;
          if (Math.round(Number(currentSettings.pitchSemitones) || 0) === 0 && g.shifter) {
            g.shifter.schedule({ active: false }).catch(() => {});
          }
        }, 180);
      }
    }

    const now = g.ac.currentTime;
    const gains = Array.isArray(currentSettings.eqGains) ? currentSettings.eqGains : [];
    g.bands.forEach((b, i) => {
      const gdb = currentSettings.eqEnabled ? (Number(gains[i]) || 0) : 0;
      b.gain.setTargetAtTime(gdb, now, 0.05);
    });
    const preLin = Math.pow(10, (currentSettings.eqEnabled ? (Number(currentSettings.preampDb) || 0) : 0) / 20);
    g.pre.gain.setTargetAtTime(preLin, now, 0.05);

    let normGain = 1;
    const currentLoudnessDb = activeDeck.loudnessDb;
    if (currentSettings.loudnessNormalize && currentLoudnessDb != null && Number.isFinite(Number(currentLoudnessDb))) {
      const normDb = Math.max(-12, Math.min(9, -Number(currentLoudnessDb)));
      normGain = Math.pow(10, normDb / 20);
    }
    g.norm.gain.setTargetAtTime(normGain, now, 0.25);

    if (currentSettings.limiter !== false) {
      g.comp.threshold.setTargetAtTime(-14, now, 0.05);
      g.comp.ratio.setTargetAtTime(12, now, 0.05);
    } else {
      g.comp.threshold.setTargetAtTime(0, now, 0.05);
      g.comp.ratio.setTargetAtTime(1, now, 0.05);
    }

    if (currentSettings.outputDeviceId && g._sinkId !== currentSettings.outputDeviceId) {
      g._sinkId = currentSettings.outputDeviceId;
      if (typeof g.ac.setSinkId === 'function') {
        g.ac.setSinkId(currentSettings.outputDeviceId).catch(() => {});
      }
    }

    syncSilenceTimer();
    syncVizLoop();
  }

  function getDurationSec(deck = activeDeck) {
    if (deck.knownDurationSec > 0) return deck.knownDurationSec;
    if (Number.isFinite(deck.audio.duration) && deck.audio.duration > 0) return deck.audio.duration;
    return Number(deck.meta && deck.meta.durationSec) || 0;
  }

  function buildStatePacket() {
    if (!activeDeck.videoId) return null;
    const meta = activeDeck.meta || {};
    const subtitleParts = String(meta.subtitle || '').split(' • ');
    return {
      videoId: activeDeck.videoId,
      title: meta.title || '',
      artist: subtitleParts[0] || '',
      album: subtitleParts[1] || '',
      artwork: meta.thumbnail || '',
      artistId: meta.artistId || '',
      albumId: meta.albumId || '',
      liked: !!meta.liked,
      paused: activeDeck.audio.paused,
      currentTime: Number.isFinite(activeDeck.audio.currentTime) ? activeDeck.audio.currentTime : 0,
      duration: getDurationSec(activeDeck),
      volume: desiredVol01,
      muted: isMuted,
      playbackRate: desiredRate,
      isAd: false
    };
  }

  function emitState(force = false) {
    if (!active) return;
    const now = Date.now();
    if (!force && now - lastEmitAt < 350) return;
    lastEmitAt = now;
    const pkt = buildStatePacket();
    if (pkt && typeof onState === 'function') onState(pkt);
  }

  function teardownMse(deck) {
    deck.chunkQueue = [];
    deck.streamEnded = false;
    deck.endOfStreamCalled = false;
    deck.firstChunkAppended = false;
    deck.seekAligned = false;
    if (deck.sourceBuffer) {
      try {
        if (deck.mediaSource && deck.mediaSource.readyState === 'open') {
          deck.sourceBuffer.abort();
        }
      } catch { /* ignore */ }
      deck.sourceBuffer = null;
    }
    if (deck.mediaSource) {
      try {
        if (deck.mediaSource.readyState === 'open') deck.mediaSource.endOfStream();
      } catch { /* ignore */ }
      deck.mediaSource = null;
    }
    if (deck.mediaSourceUrl) {
      try { URL.revokeObjectURL(deck.mediaSourceUrl); } catch { /* ignore */ }
      deck.mediaSourceUrl = '';
    }
  }

  function stopDeck(deck) {
    deck.ignoreErrors = true;
    deck.activeStreamId++;
    deck.audio.pause();
    teardownMse(deck);
    deck.audio.removeAttribute('src');
    try { deck.audio.load(); } catch { /* ignore */ }
    deck.videoId = '';
    deck.meta = null;
    deck.loudnessDb = null;
    deck.knownDurationSec = 0;
    deck.seekOffsetSec = 0;
    setTimeout(() => { deck.ignoreErrors = false; }, 50);
  }

  function finishCrossfade() {
    clearCrossfade({ resetGains: true });
    if (outgoingDeck.videoId || outgoingDeck.mediaSource || !outgoingDeck.audio.paused) {
      stopDeck(outgoingDeck);
    }
  }

  function startCrossfadeRamp() {
    if (pendingCrossfadeSec <= 0) return;
    const fadeSec = pendingCrossfadeSec;
    pendingCrossfadeSec = 0;
    if (crossfadeTimer) {
      clearInterval(crossfadeTimer);
      crossfadeTimer = null;
    }
    const g = ensureGraph();
    if (!g || !g.ac || !outgoingDeck.videoId) {
      finishCrossfade();
      return;
    }
    const startAt = performance.now();
    crossfadeTimer = setInterval(() => {
      const elapsed = (performance.now() - startAt) / 1000;
      const t = Math.min(1, elapsed / fadeSec);
      const { outGain, inGain } = equalPowerGains(t);
      const acNow = g.ac.currentTime;
      if (outgoingDeck.deckGain) outgoingDeck.deckGain.gain.setTargetAtTime(outGain, acNow, 0.02);
      if (activeDeck.deckGain) activeDeck.deckGain.gain.setTargetAtTime(inGain, acNow, 0.02);
      if (t >= 1 || outgoingDeck.audio.paused || outgoingDeck.audio.ended) {
        finishCrossfade();
      }
    }, 50);
  }

  function pumpQueue(deck) {
    if (!active || !deck.sourceBuffer || deck.sourceBuffer.updating || !deck.mediaSource || deck.mediaSource.readyState !== 'open') {
      return;
    }
    if (deck.chunkQueue.length > 0) {
      if (deck.sourceBuffer.buffered && deck.sourceBuffer.buffered.length > 0) {
        const cur = deck.audio.currentTime || 0;
        const bStart = deck.sourceBuffer.buffered.start(0);
        if (cur - bStart > 75) {
          const removeEnd = Math.max(bStart, cur - 45);
          if (removeEnd > bStart + 1) {
            try {
              deck.sourceBuffer.remove(bStart, removeEnd);
              return;
            } catch { /* ignore */ }
          }
        }
      }
      const next = deck.chunkQueue.shift();
      try {
        deck.sourceBuffer.appendBuffer(next);
        if (!deck.firstChunkAppended) {
          deck.firstChunkAppended = true;
          if (deck === activeDeck && !pausedByUser) {
            if (graph && graph.ac.state === 'suspended') graph.ac.resume().catch(() => {});
            deck.audio.play().catch(() => {});
            if (pendingCrossfadeSec > 0) {
              startCrossfadeRamp();
            }
          }
        }
      } catch (err) {
        if (err && err.name === 'QuotaExceededError' && deck.sourceBuffer.buffered && deck.sourceBuffer.buffered.length > 0) {
          deck.chunkQueue.unshift(next);
          const cur = deck.audio.currentTime || 0;
          const start = deck.sourceBuffer.buffered.start(0);
          const removeEnd = Math.max(start, cur - 30);
          if (removeEnd > start + 1) {
            try { deck.sourceBuffer.remove(start, removeEnd); } catch { /* ignore */ }
          }
          return;
        }
        if (deck === activeDeck && typeof onError === 'function') {
          onError(deck.videoId, (err && err.message) || 'MSE append failed');
        }
      }
      return;
    }
    if (deck.streamEnded && !deck.endOfStreamCalled) {
      deck.endOfStreamCalled = true;
      try { deck.mediaSource.endOfStream(); } catch { /* ignore */ }
    }
  }

  function attachDeckListeners(deck) {
    deck.audio.addEventListener('play', () => {
      if (deck !== activeDeck) return;
      cancelSuspend();
      if (graph && graph.ac && graph.ac.state === 'suspended') graph.ac.resume().catch(() => {});
      syncVizLoop();
      emitState(true);
    });
    deck.audio.addEventListener('pause', () => {
      if (deck !== activeDeck) return;
      stopVizLoop();
      scheduleSuspend();
      emitState(true);
    });
    deck.audio.addEventListener('seeked', () => {
      if (deck !== activeDeck) return;
      emitState(true);
    });
    deck.audio.addEventListener('timeupdate', () => {
      if (!active || deck !== activeDeck) return;
      if (abLoop && abLoop.b > abLoop.a && deck.audio.currentTime >= abLoop.b) {
        seek(abLoop.a);
      }
      const dur = getDurationSec(deck);
      if (shouldTriggerCrossfade({
        crossfadeSec: currentSettings.crossfadeSec,
        currentTime: deck.audio.currentTime || 0,
        duration: dur,
        paused: deck.audio.paused,
        abLoop,
        triggered: crossfadeTriggered
      })) {
        crossfadeTriggered = true;
        const fadeSec = computeEffectiveCrossfadeSec(currentSettings.crossfadeSec, dur);
        if (fadeSec > 0 && typeof onCrossfade === 'function') {
          onCrossfade({ videoId: deck.videoId, fadeSec });
        }
      }
      emitState(false);
    });
    deck.audio.addEventListener('ended', () => {
      if (deck === outgoingDeck) {
        finishCrossfade();
        return;
      }
      if (deck !== activeDeck) return;
      stopVizLoop();
      emitState(true);
      if (active && deck.videoId && typeof onEnded === 'function') {
        onEnded(deck.videoId);
      }
    });
    deck.audio.addEventListener('error', () => {
      if (deck === outgoingDeck) {
        finishCrossfade();
        return;
      }
      if (deck.ignoreErrors || !active || !deck.videoId) return;
      stopVizLoop();
      const err = deck.audio.error;
      const msg = err ? `Media error ${err.code}` : 'Audio load error';
      if (typeof onError === 'function') onError(deck.videoId, msg);
    });
  }

  attachDeckListeners(deckA);
  attachDeckListeners(deckB);

  async function prepare({ videoId, meta, settings, startPaused = false, seekSec = 0, crossfadeSec = 0 }) {
    const cfSec = Number(crossfadeSec) || 0;
    const doCrossfade = cfSec > 0 && !startPaused && active && !activeDeck.audio.paused && !!activeDeck.videoId;
    clearCrossfade();

    if (doCrossfade) {
      stopDeck(outgoingDeck);
      const prev = activeDeck;
      activeDeck = outgoingDeck;
      outgoingDeck = prev;
      pendingCrossfadeSec = cfSec;
    } else {
      stopDeck(outgoingDeck);
      stopDeck(activeDeck);
      pendingCrossfadeSec = 0;
    }

    active = true;
    activeDeck.ignoreErrors = true;
    teardownMse(activeDeck);
    activeDeck.audio.pause();
    activeDeck.audio.removeAttribute('src');
    try { activeDeck.audio.load(); } catch { /* ignore */ }
    activeDeck.ignoreErrors = false;

    activeDeck.videoId = String(videoId || '');
    activeDeck.activeStreamId = 0;
    activeDeck.meta = meta ? { ...meta } : null;
    activeDeck.loudnessDb = null;
    activeDeck.knownDurationSec = Number(meta && meta.durationSec) || 0;
    pausedByUser = !!startPaused;
    activeDeck.seekOffsetSec = Number(seekSec) > 0 ? Number(seekSec) : 0;
    abLoop = null;
    crossfadeTriggered = false;
    clearFade();

    if (settings) {
      desiredVol01 = settings.volume != null ? Math.max(0, Math.min(1, Number(settings.volume))) : desiredVol01;
      desiredRate = Number(settings.playbackRate) || 1;
      activeDeck.audio.playbackRate = desiredRate;
    }

    const g = ensureGraph();
    await applyAudioGraphSettings(settings);
    if (pausedByUser) scheduleSuspend();
    else cancelSuspend();

    if (g && g.ac) {
      const now = g.ac.currentTime;
      if (doCrossfade) {
        if (activeDeck.deckGain) {
          activeDeck.deckGain.gain.cancelScheduledValues(now);
          activeDeck.deckGain.gain.setValueAtTime(0.0001, now);
        }
        if (outgoingDeck.deckGain) {
          outgoingDeck.deckGain.gain.cancelScheduledValues(now);
          outgoingDeck.deckGain.gain.setValueAtTime(1, now);
        }
      } else {
        if (activeDeck.deckGain) {
          activeDeck.deckGain.gain.cancelScheduledValues(now);
          activeDeck.deckGain.gain.setValueAtTime(1, now);
        }
        if (outgoingDeck.deckGain) {
          outgoingDeck.deckGain.gain.cancelScheduledValues(now);
          outgoingDeck.deckGain.gain.setValueAtTime(0, now);
        }
      }
    }

    if (g && g.vol) {
      const targetGain = isMuted ? 0 : desiredVol01;
      const fadeSec = Number(currentSettings.fadeInSec) || 0;
      if (!doCrossfade && !pausedByUser && fadeSec > 0) {
        g.vol.gain.cancelScheduledValues(g.ac.currentTime);
        g.vol.gain.setValueAtTime(0.001, g.ac.currentTime);
        const steps = Math.max(4, Math.min(40, Math.round(fadeSec * 15)));
        const stepMs = Math.max(30, Math.round((fadeSec * 1000) / steps));
        let i = 0;
        fadeTimer = setInterval(() => {
          i++;
          const gain = targetGain * Math.min(1, i / steps);
          g.vol.gain.setTargetAtTime(gain, g.ac.currentTime, 0.02);
          if (i >= steps) clearFade();
        }, stepMs);
      } else {
        g.vol.gain.setTargetAtTime(targetGain, g.ac.currentTime, 0.02);
      }
    }
    emitState(true);
  }

  function handleStreamMeta(meta) {
    if (!active || !meta || meta.videoId !== activeDeck.videoId) return;
    const deck = activeDeck;
    deck.ignoreErrors = true;
    teardownMse(deck);
    deck.ignoreErrors = false;

    deck.activeStreamId = meta.streamId;
    if (meta.duration > 0) deck.knownDurationSec = meta.duration;
    if (meta.loudnessDb != null && Number.isFinite(Number(meta.loudnessDb))) {
      deck.loudnessDb = Number(meta.loudnessDb);
      applyAudioGraphSettings(null).catch(() => {});
    }
    if (meta.startTimeMs > 0) {
      deck.seekOffsetSec = meta.startTimeMs / 1000;
    }

    const ms = new MediaSource();
    deck.mediaSource = ms;
    deck.mediaSourceUrl = URL.createObjectURL(ms);
    deck.audio.src = deck.mediaSourceUrl;
    deck.audio.playbackRate = desiredRate;

    const mime = meta.mimeType || 'audio/webm; codecs="opus"';
    ms.addEventListener('sourceopen', () => {
      if (deck.mediaSource !== ms || ms.readyState !== 'open') return;
      if (deck.knownDurationSec > 0) {
        try { ms.duration = deck.knownDurationSec; } catch { /* ignore */ }
      }
      try {
        const sb = ms.addSourceBuffer(mime);
        try { sb.mode = 'segments'; } catch { /* ignore */ }
        deck.sourceBuffer = sb;
        sb.addEventListener('updateend', () => {
          if (deck.sourceBuffer !== sb) return;
          if (!deck.seekAligned && deck.seekOffsetSec > 0 && sb.buffered && sb.buffered.length > 0) {
            deck.seekAligned = true;
            const bStart = sb.buffered.start(0);
            try { deck.audio.currentTime = Math.max(deck.seekOffsetSec, bStart); } catch { /* ignore */ }
            deck.seekOffsetSec = 0;
          }
          pumpQueue(deck);
        });
        pumpQueue(deck);
      } catch (err) {
        if (deck === activeDeck && typeof onError === 'function') {
          onError(deck.videoId, (err && err.message) || `Unsupported MSE mime: ${mime}`);
        }
      }
    });
    emitState(true);
  }

  function handleStreamChunk(streamId, chunk) {
    if (!active || streamId !== activeDeck.activeStreamId || !chunk) return;
    const u8 = chunk instanceof Uint8Array
      ? chunk
      : new Uint8Array(chunk.buffer || chunk, chunk.byteOffset || 0, chunk.byteLength || chunk.length || 0);
    if (!u8.byteLength) return;
    activeDeck.chunkQueue.push(u8);
    pumpQueue(activeDeck);
  }

  function handleStreamEnd(streamId) {
    if (!active || streamId !== activeDeck.activeStreamId) return;
    activeDeck.streamEnded = true;
    pumpQueue(activeDeck);
  }

  function handleStreamError(streamId, message) {
    if (!active || (activeDeck.activeStreamId && streamId !== activeDeck.activeStreamId)) return;
    stopVizLoop();
    if (typeof onError === 'function') {
      onError(activeDeck.videoId, message || 'Stream error', streamId);
    }
  }

  function play() {
    if (!active || !activeDeck.videoId) return;
    pausedByUser = false;
    cancelSuspend();
    if (graph && graph.ac.state === 'suspended') graph.ac.resume().catch(() => {});
    activeDeck.audio.play().catch(() => {});
  }

  function pause() {
    pausedByUser = true;
    clearFade();
    finishCrossfade();
    activeDeck.audio.pause();
    scheduleSuspend();
  }

  function toggle() {
    if (!active || !activeDeck.videoId) return;
    if (activeDeck.audio.paused) play();
    else pause();
  }

  function isBuffered(sec) {
    if (!activeDeck.sourceBuffer || !activeDeck.sourceBuffer.buffered) return false;
    const ranges = activeDeck.sourceBuffer.buffered;
    for (let i = 0; i < ranges.length; i++) {
      if (sec >= ranges.start(i) && sec <= ranges.end(i)) return true;
    }
    return false;
  }

  function seek(sec) {
    if (!active || !activeDeck.videoId) return;
    finishCrossfade();
    const dur = getDurationSec(activeDeck);
    const s = Math.max(0, dur > 0 ? Math.min(Number(sec) || 0, dur) : (Number(sec) || 0));
    if (isBuffered(s)) {
      try { activeDeck.audio.currentTime = s; } catch { /* ignore */ }
      emitState(true);
    } else if (typeof onSeekStream === 'function') {
      activeDeck.seekOffsetSec = s;
      onSeekStream(s);
    }
  }

  function setVolume(vol01) {
    clearFade();
    desiredVol01 = Math.max(0, Math.min(1, Number(vol01) || 0));
    isMuted = false;
    if (graph && graph.vol) {
      graph.vol.gain.cancelScheduledValues(graph.ac.currentTime);
      graph.vol.gain.setTargetAtTime(desiredVol01, graph.ac.currentTime, 0.02);
    }
    emitState(true);
  }

  function toggleMute() {
    clearFade();
    isMuted = !isMuted;
    if (graph && graph.vol) {
      graph.vol.gain.cancelScheduledValues(graph.ac.currentTime);
      graph.vol.gain.setTargetAtTime(isMuted ? 0 : desiredVol01, graph.ac.currentTime, 0.02);
    }
    emitState(true);
  }

  function setRate(rate) {
    desiredRate = Math.max(0.25, Math.min(4, Number(rate) || 1));
    activeDeck.audio.playbackRate = desiredRate;
    emitState(true);
  }

  function setABLoop(range) {
    if (range && Number.isFinite(Number(range.a)) && Number.isFinite(Number(range.b)) && Number.isFinite(Number(range.b)) && Number(range.b) > Number(range.a)) {
      abLoop = { a: Number(range.a), b: Number(range.b) };
    } else {
      abLoop = null;
    }
  }

  function fadeOut(seconds) {
    clearFade();
    const g = graph;
    if (!g || !g.vol) return;
    const secs = Math.max(0.2, Number(seconds) || 1);
    const steps = 20;
    const stepMs = Math.max(40, (secs * 1000) / steps);
    const startGain = isMuted ? 0 : desiredVol01;
    let i = 0;
    fadeTimer = setInterval(() => {
      i++;
      const t = Math.max(0, 1 - i / steps);
      g.vol.gain.setTargetAtTime(startGain * t, g.ac.currentTime, 0.02);
      if (i >= steps) clearFade();
    }, stepMs);
  }

  function stop() {
    active = false;
    clearFade();
    clearCrossfade({ resetGains: true });
    cancelSuspend();
    stopVizLoop();
    if (silenceTimer) { clearInterval(silenceTimer); silenceTimer = null; }
    stopDeck(outgoingDeck);
    stopDeck(activeDeck);
    abLoop = null;
    crossfadeTriggered = false;
  }

  function handleCommand(cmd) {
    if (!cmd || !cmd.type) return;
    switch (cmd.type) {
      case 'prepare': prepare(cmd); break;
      case 'play': play(); break;
      case 'pause': pause(); break;
      case 'toggle': toggle(); break;
      case 'seek': seek(cmd.sec); break;
      case 'volume': setVolume(cmd.volume); break;
      case 'mute': toggleMute(); break;
      case 'rate': setRate(cmd.rate); break;
      case 'ab-loop': setABLoop(cmd.range); break;
      case 'fade-out': fadeOut(cmd.seconds); break;
      case 'stop': stop(); break;
      case 'settings': applyAudioGraphSettings(cmd.settings); break;
    }
  }

  return {
    handleCommand,
    handleStreamMeta,
    handleStreamChunk,
    handleStreamEnd,
    handleStreamError,
    prepare,
    play,
    pause,
    toggle,
    seek,
    setVolume,
    toggleMute,
    setRate,
    setABLoop,
    applySettings: applyAudioGraphSettings,
    syncVizLoop,
    fadeOut,
    stop
  };
}
