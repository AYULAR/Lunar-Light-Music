#!/usr/bin/env node
import { spawn, execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const TRACK_ID = 'by4SYYWlhEs';
const API_PORT = 26541;
const ROOT_DIR = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const BIN_PATH = path.join(ROOT_DIR, 'target', 'release', 'lunar-light-music-tauri');

let clkTck = 100;
try {
  const v = Number(execSync('getconf CLK_TCK', { encoding: 'utf8' }).trim());
  if (Number.isFinite(v) && v > 0) clkTck = v;
} catch { /* default 100 */ }

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function readProcSnapshot() {
  const entries = fs.readdirSync('/proc');
  const procs = new Map();
  for (const name of entries) {
    if (!/^\d+$/.test(name)) continue;
    const pid = Number(name);
    try {
      const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
      const rparen = stat.lastIndexOf(')');
      if (rparen < 0) continue;
      const fields = stat.slice(rparen + 2).trim().split(/\s+/);
      const ppid = Number(fields[1]) || 0;
      const utime = Number(fields[11]) || 0;
      const stime = Number(fields[12]) || 0;
      let rssKb = 0;
      const status = fs.readFileSync(`/proc/${pid}/status`, 'utf8');
      const m = status.match(/^VmRSS:\s+(\d+)\s+kB/m);
      if (m) rssKb = Number(m[1]) || 0;
      procs.set(pid, { pid, ppid, ticks: utime + stime, rssKb });
    } catch { /* process exited */ }
  }
  return procs;
}

function getTreePids(rootPid, procs) {
  const children = new Map();
  for (const p of procs.values()) {
    if (!children.has(p.ppid)) children.set(p.ppid, []);
    children.get(p.ppid).push(p.pid);
  }
  const result = new Set();
  const stack = [rootPid];
  while (stack.length) {
    const cur = stack.pop();
    if (!procs.has(cur) || result.has(cur)) continue;
    result.add(cur);
    for (const ch of (children.get(cur) || [])) stack.push(ch);
  }
  return result;
}

function measureTreeMemory(rootPid) {
  const procs = readProcSnapshot();
  const pids = getTreePids(rootPid, procs);
  let totalKb = 0;
  for (const pid of pids) totalKb += procs.get(pid).rssKb;
  return { rssMb: Math.round((totalKb / 1024) * 10) / 10, procCount: pids.size, procs, pids };
}

async function measureTreeCpuAndMem(rootPid, sampleMs = 10000) {
  const t0 = Date.now();
  const snap0 = measureTreeMemory(rootPid);
  await sleep(sampleMs);
  const t1 = Date.now();
  const snap1 = measureTreeMemory(rootPid);

  let deltaTicks = 0;
  for (const pid of snap1.pids) {
    const p0 = snap0.procs.get(pid);
    const p1 = snap1.procs.get(pid);
    if (p0 && p1) deltaTicks += Math.max(0, p1.ticks - p0.ticks);
  }
  const elapsedSec = Math.max(0.1, (t1 - t0) / 1000);
  const cpuPct = Math.round(((deltaTicks / clkTck) / elapsedSec) * 1000) / 10;
  return { cpuPct, rssMb: snap1.rssMb, procCount: snap1.procCount };
}

function applyTempHyprRules() {
  try {
    execSync(
      `hyprctl eval 'hl.window_rule({ match = { class = "^(lunar-light-music-tauri|com\\\\.ayular\\\\.lunar-light-music)$" }, workspace = "5" })'`,
      { stdio: 'ignore' }
    );
  } catch { /* non-Hyprland */ }
}

function reloadHyprRules() {
  try {
    execSync('hyprctl reload', { stdio: 'ignore' });
  } catch { /* ignore */ }
}

async function waitForApiReady(port, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/`, { signal: AbortSignal.timeout(1000) });
      if (res.ok) return true;
    } catch { /* retry */ }
    await sleep(50);
  }
  return false;
}

async function killTree(child) {
  if (!child || !child.pid) return;
  const procs = readProcSnapshot();
  const pids = [...getTreePids(child.pid, procs)];
  for (const pid of pids) {
    try { process.kill(pid, 'SIGTERM'); } catch {}
  }
  await sleep(1000);
  const procs2 = readProcSnapshot();
  const alive = [...getTreePids(child.pid, procs2)];
  for (const pid of alive) {
    try { process.kill(pid, 'SIGKILL'); } catch {}
  }
  await sleep(300);
}

async function runCase({ name, env = {} }) {
  applyTempHyprRules();
  const startedAt = Date.now();
  const child = spawn(BIN_PATH, [], {
    env: {
      ...process.env,
      LLM_API_PORT: String(API_PORT),
      LLM_DISABLE_DISCORD_IPC: '1',
      LLM_DISABLE_UPDATE_CHECK: '1',
      ...env
    },
    stdio: 'ignore',
    detached: false
  });

  try {
    const ready = await waitForApiReady(API_PORT, 15000);
    const startupSec = ready ? Math.round(((Date.now() - startedAt) / 1000) * 100) / 100 : null;
    if (!ready) {
      return { name, error: 'API did not become ready in time' };
    }

    await sleep(5000);
    const idle = measureTreeMemory(child.pid);

    await fetch(`http://127.0.0.1:${API_PORT}/api/v1/play-song`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ videoId: TRACK_ID })
    });

    let playing = false;
    const playDeadline = Date.now() + 25000;
    while (Date.now() < playDeadline) {
      try {
        const res = await fetch(`http://127.0.0.1:${API_PORT}/api/v1/song`, {
          signal: AbortSignal.timeout(1000)
        });
        if (res.status === 200) {
          const song = await res.json();
          if (song && song.isPaused === false && Number(song.elapsedSeconds) > 0) {
            playing = true;
            break;
          }
        }
      } catch { /* retry */ }
      await sleep(300);
    }

    await sleep(5000);
    const play = await measureTreeCpuAndMem(child.pid, 10000);

    let underrunCount = null;
    try {
      const stRes = await fetch(`http://127.0.0.1:${API_PORT}/api/v1/state`, {
        signal: AbortSignal.timeout(1000)
      });
      if (stRes.ok) {
        const st = await stRes.json();
        underrunCount = st.underrunCount ?? null;
      }
    } catch { /* ignore */ }

    return {
      name,
      startupSec,
      idleRamMb: idle.rssMb,
      idleProcs: idle.procCount,
      playing,
      playRamMb: play.rssMb,
      playCpuPct: play.cpuPct,
      playProcs: play.procCount,
      underrunCount
    };
  } finally {
    await killTree(child);
    reloadHyprRules();
  }
}

async function main() {
  if (!fs.existsSync(BIN_PATH)) {
    console.error(`Release binary not found at ${BIN_PATH}. Run 'cargo build --release -p llm-tauri' first.`);
    process.exit(1);
  }

  const results = [];
  results.push(await runCase({ name: 'Lunar Light Music Tauri (Normal)' }));
  results.push(await runCase({
    name: 'Lunar Light Music Tauri (Lightweight)',
    env: { LLM_VERIFY_LIGHTWEIGHT: '1' }
  }));

  console.log('\n=== Tauri Benchmark Results (vs egui: 220.2 MB, 0.15s, 6.0% CPU, 1 proc | Electron: 1456.3 MB, 0.88s, 9.4% CPU, 10 procs) ===');
  console.table(results);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
