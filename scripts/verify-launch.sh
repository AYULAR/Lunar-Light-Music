#!/usr/bin/env bash
# Verification launch: register a TEMPORARY Hyprland window rule so Lunar
# Light Music opens directly on workspace 5 (HDMI-A-1) without stealing focus,
# launch the app, then reload the config to drop the temporary rule.
# The window stays where it opened. No permanent config change is left behind.
set -uo pipefail
cd "$(dirname "$0")/.."

cleanup() { hyprctl reload >/dev/null 2>&1 || true; }
trap cleanup EXIT

hyprctl eval 'hl.window_rule({ match = { class = "^(lunar-light-music)$" }, workspace = "5" })' >/dev/null

./target/release/lunar-light-music &
app_pid=$!

# Wait (briefly) for the window to appear, then drop the temporary rule.
for _ in $(seq 1 30); do
  if hyprctl clients -j | python3 -c '
import json, sys
clients = json.load(sys.stdin)
sys.exit(0 if any(c.get("class") == "lunar-light-music" for c in clients) else 1)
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
    if c.get("class") == "lunar-light-music":
        print("Lunar Light Music window workspace:", c["workspace"]["name"], "monitor:", c["monitor"])
'

wait "$app_pid"
