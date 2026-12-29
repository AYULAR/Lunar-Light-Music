#!/bin/bash
# appimage.sh <file.AppImage> [block size]: packs the same contents again as small as zstd gets them.
#
# The bundler packs in small blocks at an easy level. The start of the file (what mounts the rest)
# stays as it is. Run it before signing: the signature is of the whole file.
set -euo pipefail

APP="$(realpath "$1")"
BLOCK="${2:-1M}"
WORK="$(mktemp -d "$(dirname "$APP")/appimage.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

AT="$("$APP" --appimage-offset)"
unsquashfs -no-progress -quiet -o "$AT" -d "$WORK/files" "$APP" > /dev/null
head -c "$AT" "$APP" > "$WORK/new"
mksquashfs "$WORK/files" "$WORK/packed" -comp zstd -Xcompression-level 22 -b "$BLOCK" \
  -all-root -noappend -no-xattrs -no-progress -quiet ${JOBS:+-processors "$JOBS"} > /dev/null
cat "$WORK/packed" >> "$WORK/new"
chmod 755 "$WORK/new"

# The new file has to hold what the old one held.
unsquashfs -no-progress -quiet -o "$AT" -d "$WORK/again" "$WORK/new" > /dev/null
diff -r --no-dereference "$WORK/files" "$WORK/again"

echo "$(stat -c %s "$APP") -> $(stat -c %s "$WORK/new") bytes"
mv "$WORK/new" "$APP"
