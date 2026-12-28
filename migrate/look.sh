# Is a page there on the screen after it was opened, and what does the app's own picture say?
set -x
mkdir -p out app; cd app; tar -xzf "$(find ../dl -name '*.app.tar.gz' | head -1)"; cd ..
B="$PWD/app/Lunar Light Music.app/Contents/MacOS/lunar-light-music-tauri"; O=$PWD/out
cat > front.swift <<'S'
import Cocoa
for w in (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]) { print(w["kCGWindowOwnerName"] ?? "", w["kCGWindowLayer"] ?? "", w["kCGWindowBounds"] ?? "") }
S
swiftc front.swift -o front
for r in 1 2 3 4; do
  "$B" --script "9000 go settings; 3000 shot $O/$r-a.png; 1000 shot $O/$r-b.png; 500 go stats; 3000 shot $O/$r-c.png; 500 go settings; 3000 log; 2000 quit" 2> $O/$r.log & P=$!
  sleep 5
  # The fourth time another window lies over all of it.
  if [ $r = 4 ]; then osascript -e 'tell application "Finder" to make new Finder window' -e 'tell application "Finder" to set bounds of front window to {0, 0, 1920, 1080}' -e 'tell application "Finder" to activate'; fi
  sleep 6.5; screencapture -x $O/$r-screen-settings.png; ./front > $O/$r-windows.txt
  sleep 4; screencapture -x $O/$r-screen-stats.png
  if [ $r = 4 ]; then sleep 1; osascript -e 'tell application "Finder" to close every window'; sleep 2; screencapture -x $O/$r-screen-uncovered.png; fi
  ( sleep 25; kill -9 $P ) 2>/dev/null & wait $P; echo "round $r: $?"
done
