#!/usr/bin/env bash
# ffmpeg.sh <file>: builds the ffmpeg that is shipped with the app on Linux and macOS.
#
# The ones from apt and Homebrew only start where their libraries are installed as well.
# This one needs nothing but the system itself, and has no GPL parts. Of the formats it has
# those that YouTube sends and that a download goes through; all of them would be 25 MB.
set -euo pipefail

# The digests are those of Homebrew's formulas for the same files.
FFMPEG=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
LAME=4.1
LAME_SHA256=9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11

DECODERS=aac,aac_latm,ac3,alac,av1,eac3,flac,h264,hevc,mjpeg,mp3,mp3float,mpeg4,opus,pcm_f32le,pcm_s16le,png,rawvideo,vorbis,vp8,vp9,webp,wrapped_avframe
ENCODERS=aac,flac,libmp3lame,mjpeg,opus,pcm_s16le,png,rawvideo,wrapped_avframe
DEMUXERS=aac,concat,ffmetadata,flac,hls,image2,image2pipe,image_jpeg_pipe,image_png_pipe,image_webp_pipe,lavfi,matroska,mov,mp3,mpegts,ogg,rawvideo,wav
MUXERS=adts,ffmetadata,flac,image2,image2pipe,ipod,matroska,mjpeg,mov,mp3,mp4,null,ogg,opus,rawvideo,wav,webm
FILTERS=aformat,anull,aresample,atrim,copy,crop,format,fps,null,pad,scale,setpts,setsar,sine,testsrc,trim

mkdir -p "$(dirname "$1")"
OUT="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
WORK="${FFMPEG_WORK:-$(mktemp -d)}"
JOBS="${JOBS:-$(getconf _NPROCESSORS_ONLN)}"
export MACOSX_DEPLOYMENT_TARGET=11.0

fetch() { # <address> <digest> <file>
  curl -sSL --fail --retry 5 --retry-delay 3 --retry-all-errors "$1" -o "$3"
  python3 -c "import hashlib,sys; d=hashlib.sha256(open(sys.argv[1],'rb').read()).hexdigest(); print(sys.argv[1], d); sys.exit(d!=sys.argv[2])" "$3" "$2"
}

mkdir -p "$WORK"
cd "$WORK"
fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME/lame-$LAME.tar.gz" "$LAME_SHA256" lame.tar.gz
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz" "$FFMPEG_SHA256" ffmpeg.tar.xz
tar xf lame.tar.gz
tar xf ffmpeg.tar.xz

(
  cd "lame-$LAME" &&
  ./configure --prefix="$WORK/lame" --disable-shared --enable-static --disable-frontend --disable-decoder --disable-dependency-tracking &&
  make -j"$JOBS" &&
  make install
) > lame.log 2>&1 || { tail -40 lame.log; exit 1; }

(
  cd "ffmpeg-$FFMPEG" &&
  # FFMPEG_EXTRA: --disable-x86asm where there is no nasm.
  ./configure --disable-autodetect --disable-shared --enable-static --disable-debug --disable-doc \
    --disable-programs --enable-ffmpeg --enable-pthreads --enable-zlib --enable-libmp3lame \
    --disable-decoders --enable-decoder="$DECODERS" --disable-encoders --enable-encoder="$ENCODERS" \
    --disable-demuxers --enable-demuxer="$DEMUXERS" --disable-muxers --enable-muxer="$MUXERS" \
    --disable-filters --enable-filter="$FILTERS" --disable-hwaccels --enable-indev=lavfi \
    --extra-cflags="-I$WORK/lame/include" --extra-ldflags="-L$WORK/lame/lib" --extra-libs="-lm" ${FFMPEG_EXTRA:-} &&
  make -j"$JOBS" ffmpeg
) > ffmpeg.log 2>&1 || { tail -40 ffmpeg.log; exit 1; }
cp "ffmpeg-$FFMPEG/ffmpeg" "$OUT"
chmod +x "$OUT"

# Nothing but the system's own libraries, and the steps of a download work.
if [ "$(uname)" = Darwin ]; then
  NEEDS="$(otool -L "$OUT" | tail -n +2)"
  OTHERS="$(grep -v -E '^[[:space:]]+(/usr/lib/|/System/)' <<< "$NEEDS" || true)"
else
  NEEDS="$(ldd "$OUT")"
  OTHERS="$(grep -v -E 'linux-vdso|ld-linux|lib(c|m|mvec|z|pthread|dl|rt)\.so' <<< "$NEEDS" || true)"
fi
echo "$NEEDS"
if [ -n "$OTHERS" ]; then echo "needs more than the system: $OTHERS"; exit 1; fi
F=("$OUT" -v error -nostdin -y)
"${F[@]}" -f lavfi -i "sine=d=2" -c:a opus -strict -2 song.webm
"${F[@]}" -f lavfi -i "testsrc=s=320x180:d=1" -frames:v 1 cover.png
"${F[@]}" -i cover.png cover.jpg
"${F[@]}" -i song.webm -vn -acodec libmp3lame -b:a 320k song.mp3
"${F[@]}" -i song.mp3 -i cover.jpg -c copy -map 0:0 -map 1:0 -metadata title=x -id3v2_version 3 done.mp3
HAS="$("$OUT" -v error -decoders)"
for d in opus aac vp9 h264 webp; do grep -q " $d " <<< "$HAS" || { echo "no decoder: $d"; exit 1; }; done
"$OUT" -v error -i done.mp3 -f null -
ls -l "$OUT" done.mp3
[ -n "${FFMPEG_WORK:-}" ] || rm -rf "$WORK"
