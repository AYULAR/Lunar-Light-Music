#!/usr/bin/env bash
# Verification launch for Tauri frontend on Hyprland workspace 5 without focus steal.
set -uo pipefail
cd "$(dirname "$0")/.."

cleanup() { hyprctl reload >/dev/null 2>&1 || true; }
trap cleanup EXIT

hyprctl eval 'hl.window_rule({ match = { class = "^(lunar-light-music-tauri|com\\.ayular\\.lunar-light-music|Lunar Light Music)$" }, workspace = "5" })' >/dev/null

./target/release/lunar-light-music-tauri &
app_pid=$!

for _ in $(seq 1 30); do
  if hyprctl clients -j | python3 -c '
import json, sys
clients = json.load(sys.stdin)
sys.exit(0 if any("lunar-light-music" in (c.get("class") or "").lower() or "lunar light music" in (c.get("title") or "").lower() for c in clients) else 1)
'; then
    break
  fi
  sleep 0.5
done

cleanup
trap - EXIT

hyprctl clients -j | python3 -c '
import json, sys
for c in json.load(sys.stdin):
    if "lunar-light-music" in (c.get("class") or "").lower() or "lunar light music" in (c.get("title") or "").lower():
        print("Tauri window:", c.get("class"), "title:", c.get("title"), "workspace:", c["workspace"]["name"], "monitor:", c["monitor"])
'

wait "$app_pid"
