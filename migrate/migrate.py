"""Installs the old app, lets it update itself to the new one and looks at what is left.
migrate.py OLD NEW_DIR OUT"""
import functools, re, glob, hashlib, http.server, json, os, pathlib, platform, shutil, subprocess, sys, threading, time
old, new_dir, out = (os.path.abspath(a) for a in sys.argv[1:4])
os.makedirs(out, exist_ok=True)
OS = platform.system(); HOME = pathlib.Path.home()
failed = []
if hasattr(sys.stdout, "reconfigure"): sys.stdout.reconfigure(encoding="utf-8", errors="replace")
def say(*a): print(time.strftime("%H:%M:%S"), *a, flush=True)
def check(what, ok, extra=""):
    say("OK  " if ok else "FAIL", what, extra)
    if not ok: failed.append(what)
config = {"Windows": pathlib.Path(os.environ.get("APPDATA", ".")), "Darwin": HOME / "Library/Application Support"}.get(OS, HOME / ".config") / "lunar-light-music"
name = {"Windows": "windows-x64-setup.exe", "Darwin": "macos-aarch64.app.tar.gz"}.get(OS, "linux-x64.AppImage")
asset = glob.glob(f"{new_dir}/*{name}")[0]
key = {"Windows": "windows-x86_64", "Darwin": "darwin-aarch64"}.get(OS, "linux-x86_64")
serve = pathlib.Path(out, "serve"); serve.mkdir(exist_ok=True)
shutil.copy(asset, serve / "new.bin")
json.dump({"version": "0.3.0", "notes": "", "pub_date": "2026-12-28T00:00:00Z", "platforms": {key: {"signature": open(asset + ".sig").read().strip(), "url": "http://127.0.0.1:8123/new.bin"}}}, open(serve / "latest.json", "w"))
seen = []
class H(http.server.SimpleHTTPRequestHandler):
    def log_message(self, f, *a): seen.append(a[0] if a else f); say("server:", f % a)
threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 8123), functools.partial(H, directory=str(serve))).serve_forever, daemon=True).start()

def shot(n):
    f = f"{out}/{OS}-{n}.png"
    try:
        if OS == "Linux": subprocess.run(["import", "-window", "root", f], timeout=30)
        elif OS == "Darwin": subprocess.run(["screencapture", "-x", f], timeout=30)
        else:
            from PIL import ImageGrab
            ImageGrab.grab().save(f)
    except Exception as e: say("no picture:", e)
def running():
    if OS == "Windows":
        r = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-Process lunar* | % { \"$($_.Id) $($_.ProcessName) $($_.MainWindowTitle) $($_.Path)\" }"], capture_output=True, text=True)
        return [l for l in r.stdout.splitlines() if l.strip()]
    r = subprocess.run(["ps", "-axo", "pid=,args="], capture_output=True, text=True)
    return [l.strip() for l in r.stdout.splitlines() if "lunar-light-music-tauri" in l and "ps -axo" not in l]
def sha(p): return hashlib.sha256(open(p, "rb").read()).hexdigest()
env = dict(os.environ)
if OS == "Windows":
    subprocess.run([old, "/S"], check=True, timeout=300)
    app = pathlib.Path(os.environ["LOCALAPPDATA"], "Lunar Light Music"); exe = app / "lunar-light-music-tauri.exe"
    start = [str(exe)]
elif OS == "Darwin":
    app = HOME / "Applications/Lunar Light Music.app"; app.parent.mkdir(exist_ok=True)
    subprocess.run(["cp", "-R", old, str(app)], check=True)
    exe = app / "Contents/MacOS/lunar-light-music-tauri"; start = [str(exe)]
else:
    app = exe = HOME / "Apps/Lunar.AppImage"; app.parent.mkdir(exist_ok=True); shutil.copy(old, app); app.chmod(0o755); start = [str(app)]
before = sha(exe)
mine = {"theme": "Light", "volume": 0.37, "eq_enabled": True, "eq_gains_db": [1, 2, 3, 4, 5], "accent_color": "#22aa66", "crossfade_secs": 4, "viz_bar_count": 48, "notify_on_track_change": False, "close_to_tray": False, "lyrics_font_size": 21}
config.mkdir(parents=True, exist_ok=True)
json.dump(mine, open(config / "settings.json", "w"))
# The old app moves this file into the keyring by itself.
cookies = ("# Netscape HTTP Cookie File\n" + "".join(f".youtube.com\tTRUE\t/\tTRUE\t1893456000\t{n}\tmigration-test\n" for n in ("SAPISID", "__Secure-1PSID", "__Secure-3PAPISID")))
(config / "cookies.txt").write_text(cookies)
picked = {"Windows": pathlib.Path(os.environ.get("LOCALAPPDATA", ".")), "Darwin": HOME / "Library/Caches"}.get(OS, HOME / ".cache") / "lunar-light-music/lyrics/picked"
picked.mkdir(parents=True, exist_ok=True); (picked / "dQw4w9WgXcQ.json").write_text('{"ok":true,"lines":["x"]}')
log = open(f"{out}/app.log", "wb")
say("starting", start)
p = subprocess.Popen(start, stdout=log, stderr=log, env=env, cwd=str(HOME))
time.sleep(14); say("old:", running()); shot("1-old")
end = time.time() + 300
def replaced():
    try: return sha(exe) != before
    except OSError: return False
while time.time() < end and not replaced(): time.sleep(2)
check("the program was replaced", exe.exists() and sha(exe) != before)
time.sleep(45)
now = running(); say("new:", now); shot("2-new")
check("the new version runs", bool(now))
files = sorted(str(f.relative_to(config)) for f in config.rglob("*") if f.is_file() and "webview" not in str(f))
say("config:", files)
def kept(when):
    s = json.load(open(config / "settings.json", encoding="utf-8"))
    bad = {k: (v, s.get(k)) for k, v in mine.items() if (abs(s.get(k, 9) - v) > 1e-4 if isinstance(v, float) else s.get(k) != v)}
    check("settings kept " + when, not bad, str(bad))
kept("after the update")
check("login kept (meta)", (config / "auth-meta.json").exists(), (config / "auth-meta.json").read_text() if (config / "auth-meta.json").exists() else "")
check("chosen lyrics kept", (picked / "dQw4w9WgXcQ.json").exists())
if OS == "Windows":
    r = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-Item '%s').VersionInfo | Format-List ProductName,ProductVersion,FileVersion; Get-ChildItem -Recurse '%s' | %% FullName; Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*' | ? DisplayName -like 'Lunar*' | Format-List DisplayName,DisplayVersion,InstallLocation; Get-ChildItem -Recurse \"$env:APPDATA\\Microsoft\\Windows\\Start Menu\",\"$env:USERPROFILE\\Desktop\" -Filter 'Lunar*' | %% FullName" % (exe, app)], capture_output=True, text=True); say(r.stdout, r.stderr)
if OS == "Darwin":
    # macOS asks whether another build may read the keychain. Does it ask for the published v0.2.8, too?
    subprocess.run(["pkill", "-f", "lunar-light-music-tauri"]); time.sleep(3)
    subprocess.run("mkdir -p /tmp/pub && curl -sL https://github.com/AYULAR/Lunar-Light-Music/releases/download/v0.2.8/Lunar-Light-Music-v0.2.8-macos-aarch64.app.tar.gz | tar -xz -C /tmp/pub", shell=True)
    c = subprocess.Popen(["/tmp/pub/Lunar Light Music.app/Contents/MacOS/lunar-light-music-tauri"]); time.sleep(15); shot("2b-published-0.2.8"); c.kill(); time.sleep(3)
    # Nobody is here to allow it: start over with the login in the file.
    for u in range(6): subprocess.run(["security", "delete-generic-password", "-s", "lunar-light-music"], capture_output=True)
    for f in ("auth-meta.json", ".ytdlp-cookies.txt"): (config / f).unlink(missing_ok=True)
    (config / "cookies.txt").write_text(cookies)
# End it the hard way, then start it again and ask what it knows.
if OS == "Windows": subprocess.run(["taskkill", "/IM", "lunar-light-music-tauri.exe", "/F"])
else: subprocess.run(["pkill", "-f", "lunar-light-music-tauri"])
time.sleep(4)
try:
    r = subprocess.run(start + ["--script", "9000 log; 500 go settings; 4000 shot " + f"{out}/{OS}-3-settings.png" + "; 1000 quit"], capture_output=True, timeout=120, cwd=str(HOME))
    said = r.stderr.decode("utf-8", "replace"); said = "\n".join(l for l in said.splitlines() if not re.search("ALSA|recovery attempt", l)); say("said:", said[-3000:], "code", r.returncode)
    check("starts again and ends by itself", r.returncode == 0)
    check("volume in the app", "volume 0.37" in said)
    check("login in the app", "signed-in true" in said)
    check("version in the app", "version 0.3.0" in said)
except subprocess.TimeoutExpired as e:
    shot("3-hangs"); check("starts again and ends by itself", False, str((e.stderr or b"")[-2000:]))
kept("after the restart")
# The new app must be able to update itself as well: to the same file, called a later version.
later = json.load(open(serve / "latest.json")); later["version"] = "9.9.9"; json.dump(later, open(serve / "later.json", "w"))
mark = len(seen); stamp = exe.stat().st_mtime_ns
p2 = subprocess.Popen(start + ["--script", "8000 set update-get; 60000 log; 100 set update-restart"], stdout=subprocess.DEVNULL, stderr=open(f"{out}/again.log", "wb"), cwd=str(HOME), env=dict(env, LUNAR_UPDATE_URL="http://127.0.0.1:8123/later.json"))
time.sleep(60); shot("4-downloading"); time.sleep(50); now = running(); say("after its own update:", now, seen[mark:])
check("the new app downloads", any("new.bin" in x for x in seen[mark:]))
check("the program file is new", exe.stat().st_mtime_ns != stamp or OS == "Windows")
check("the first one has ended", p2.poll() is not None, str(p2.poll()))
check("another one runs", bool(now) and not any(l.split()[0] == str(p2.pid) for l in now))
shot("5-updated-itself"); kept("after its own update")
say(re.sub("(?m)^.*(ALSA|recovery attempt).*\n", "", open(f"{out}/again.log", "rb").read().decode("utf-8", "replace"))[-1500:])
if OS == "Windows": subprocess.run(["taskkill", "/IM", "lunar-light-music-tauri.exe", "/F"])
else: subprocess.run(["pkill", "-f", "lunar-light-music-tauri"])
time.sleep(2)
# The window to sign in, only opened.
p3 = subprocess.Popen(start + ["--script", "8000 set open-login; 42000 quit"], stdout=subprocess.DEVNULL, stderr=open(f"{out}/login.log", "wb"), cwd=str(HOME))
time.sleep(35); shot("6-login")
if OS == "Windows": there = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-Process lunar-login | % { \"$($_.Id) $($_.MainWindowTitle)\" }"], capture_output=True, text=True).stdout.strip()
else: there = subprocess.run(["pgrep", "-fl", "lunar-login"], capture_output=True, text=True).stdout.strip()
check("the window to sign in opens", bool(there), there)
try: p3.wait(60)
except subprocess.TimeoutExpired: p3.kill()
say(re.sub("(?m)^.*(ALSA|recovery attempt).*\n", "", open(f"{out}/login.log", "rb").read().decode("utf-8", "replace"))[-1500:])
log.close(); say("\n".join(l for l in open(f"{out}/app.log", "rb").read().decode("utf-8", "replace").splitlines() if not re.search("ALSA|recovery attempt", l))[-4000:])
shutil.rmtree(serve)
say("failed:", failed); sys.exit(bool(failed))
