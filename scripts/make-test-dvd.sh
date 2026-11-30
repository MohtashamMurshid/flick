#!/usr/bin/env bash
# Author a local NTSC DVD. Requires FFmpeg (drawtext), dvdauthor and spumux.
#
# The menu has Play, Chapter 2, and Extras, and below them "Audio 2", which
# chooses the second audio stream, turns subtitles on, and plays title 1.
# Each title has English audio and Japanese audio an octave higher. Title 1
# has an English subpicture stream that shows only when turned on; Extras
# has a forced caption.
set -euo pipefail

if [[ $# != 1 ]]; then
  echo "Usage: $0 OUTPUT_DIRECTORY" >&2
  exit 2
fi
mkdir -p "$1"
output=$(cd "$1" && pwd)
if [[ -e $output/disc || -e $output/flick-test.iso ]]; then
  echo "Choose an output directory without disc or flick-test.iso" >&2
  exit 2
fi
work=$(mktemp -d "$output/.dvd-work.XXXXXX")
trap 'rm -rf "$work"' EXIT

font=${FLICK_DVD_FONT:-}
if [[ -z $font ]]; then
  for candidate in '/System/Library/Fonts/Supplemental/Arial.ttf' /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf; do
    if [[ -f $candidate ]]; then font=$candidate; break; fi
  done
fi
if [[ ! -f $font ]]; then
  echo "Set FLICK_DVD_FONT to a TrueType font" >&2
  exit 2
fi
cp "$font" "$work/font.ttf"
cd "$work"

ffmpeg -nostdin -loglevel error -f lavfi -i 'color=c=0x132942:s=720x480:r=30000/1001' \
  -f lavfi -i 'anullsrc=r=48000:cl=stereo' -t 0.54 -target ntsc-dvd -aspect 16:9 \
  -vf "drawtext=fontfile=font.ttf:text='Flick DVD':fontsize=56:fontcolor=white:x=102:y=78,drawtext=fontfile=font.ttf:text='Play':fontsize=34:fontcolor=white:x=115:y=257,drawtext=fontfile=font.ttf:text='Chapter 2':fontsize=34:fontcolor=white:x=300:y=257,drawtext=fontfile=font.ttf:text='Extras':fontsize=34:fontcolor=white:x=535:y=257,drawtext=fontfile=font.ttf:text='Audio 2':fontsize=34:fontcolor=white:x=315:y=361" menu.mpg

# Two opaque outline PNGs on transparent backgrounds. Only the selected
# button rectangle is made visible by the DVD player.
python3 - <<'PY'
import struct
import zlib

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

width, height = 720, 480
for filename, rgb in [("select.png", (255, 202, 24)), ("activate.png", (51, 239, 155))]:
    rows = [bytearray(width) for _ in range(height)]
    for left, right, top in [(92, 237, 239), (280, 473, 239), (515, 671, 239), (280, 473, 343)]:
        for y in range(top, top + 76):
            for x in range(left, right):
                if y < top + 5 or y >= top + 71 or x < left + 5 or x >= right - 5:
                    rows[y][x] = 1
    with open(filename, "wb") as out:
        out.write(b"\x89PNG\r\n\x1a\n")
        out.write(chunk(b"IHDR", struct.pack(">2I5B", width, height, 8, 3, 0, 0, 0)))
        out.write(chunk(b"PLTE", bytes((0, 0, 0, *rgb))))
        out.write(chunk(b"tRNS", bytes((0, 255))))
        out.write(chunk(b"IDAT", zlib.compress(b"".join(b"\0" + row for row in rows))))
        out.write(chunk(b"IEND", b""))
PY

cat > menu.xml <<'XML'
<subpictures format="NTSC">
  <stream>
    <spu start="00:00:00.00" highlight="select.png" select="activate.png" force="yes">
      <button name="play" x0="90" y0="236" x1="240" y1="316" left="extras" right="chapter" down="audio"/>
      <button name="chapter" x0="278" y0="236" x1="476" y1="316" left="play" right="extras" down="audio"/>
      <button name="extras" x0="512" y0="236" x1="674" y1="316" left="chapter" right="play" down="audio"/>
      <button name="audio" x0="278" y0="340" x1="476" y1="420" up="chapter" left="audio" right="audio" down="audio"/>
    </spu>
  </stream>
</subpictures>
XML
spumux menu.xml < menu.mpg > buttons.mpg

title_style='fontfile=font.ttf:fontsize=42:fontcolor=white:box=1:boxcolor=black:x=90:y=64'
for title in main extras; do
  if [[ $title == main ]]; then
    length=8
    frequency=440
    labels="drawtext=$title_style:text='Title 1 - Chapter 1':enable='lt(t,4)',drawtext=$title_style:text='Title 1 - Chapter 2':enable='gte(t,4)'"
  else
    length=5
    frequency=660
    labels="drawtext=$title_style:text='Title 2 - Extras'"
  fi
  # English at the title's tone, then Japanese an octave higher.
  ffmpeg -nostdin -loglevel error -f lavfi -i 'testsrc2=s=720x480:r=30000/1001' \
    -f lavfi -i "sine=frequency=$frequency:sample_rate=48000" \
    -f lavfi -i "sine=frequency=$((frequency * 2)):sample_rate=48000" -t "$length" \
    -map 0:v -map 1:a -map 2:a \
    -target ntsc-dvd -aspect 16:9 -vf "$labels" "$title.mpg"
done

# Title 1's subtitles: not forced, so they show only when turned on. One
# line a second, as subtitles change, so turning them on shows the next.
# Yellow on a black box, from (240, 390) to about (440, 440), which the
# tests look for; two colors, as a subpicture allows three.
ffmpeg -nostdin -loglevel error -f lavfi -i 'color=c=black@0.0:s=720x480,format=rgba' \
  -vf "drawtext=fontfile=font.ttf:text='DVD subtitles':fontsize=30:fontcolor=yellow:x=250:y=400:box=1:boxcolor=black:boxborderw=10,lutrgb=r='if(gt(val,128),255,0)':g='if(gt(val,128),255,0)':b=0:a='if(gt(val,80),255,0)'" \
  -frames:v 1 -update 1 subtitle.png
{
  echo '<subpictures format="NTSC"><stream>'
  for second in 0 1 2 3 4 5 6; do
    echo "  <spu start=\"00:00:0$second.50\" end=\"00:00:0$((second + 1)).40\" image=\"subtitle.png\"/>"
  done
  echo '</stream></subpictures>'
} > subtitle.xml
spumux subtitle.xml < main.mpg > main-subtitled.mpg

# A forced title subpicture exercises the regular SPU clock and palette.
ffmpeg -nostdin -loglevel error -f lavfi -i 'color=c=black@0.0:s=720x480,format=rgba' \
  -vf "drawtext=fontfile=font.ttf:text='DVD subpicture':fontsize=30:fontcolor=cyan:x=230:y=400,lutrgb=r=0:g=255:b=255:a='if(gt(val,80),255,0)'" \
  -frames:v 1 -update 1 caption.png
cat > caption.xml <<'XML'
<subpictures format="NTSC"><stream>
  <spu start="00:00:01.00" end="00:00:03.00" image="caption.png" force="yes"/>
</stream></subpictures>
XML
spumux caption.xml < extras.mpg > extras-captioned.mpg

cat > disc.xml <<'XML'
<dvdauthor format="ntsc" jumppad="yes">
  <vmgm>
    <fpc>jump titleset 1 menu;</fpc>
    <menus><pgc entry="title"><pre>jump titleset 1 menu;</pre></pgc></menus>
  </vmgm>
  <titleset>
    <menus lang="en">
      <video aspect="16:9" widescreen="nopanscan"/>
      <pgc entry="root">
        <vob file="buttons.mpg" pause="inf"/>
        <button name="play">jump title 1;</button>
        <button name="chapter">jump title 1 chapter 2;</button>
        <button name="extras">jump title 2;</button>
        <button name="audio">audio=1; subtitle=64; jump title 1;</button>
      </pgc>
    </menus>
    <titles>
      <video aspect="16:9" widescreen="nopanscan"/>
      <audio lang="en"/>
      <audio lang="ja"/>
      <subpicture lang="en"/>
      <pgc>
        <vob file="main-subtitled.mpg" chapters="0,4"/>
        <post>call menu;</post>
      </pgc>
      <pgc>
        <vob file="extras-captioned.mpg"/>
        <post>call menu;</post>
      </pgc>
    </titles>
  </titleset>
</dvdauthor>
XML
dvdauthor -o "$output/disc" -x disc.xml
echo "DVD folder: $output/disc/VIDEO_TS"
if command -v hdiutil >/dev/null && hdiutil makehybrid -udf -o "$output/flick-test.iso" "$output/disc"; then
  echo "DVD ISO: $output/flick-test.iso"
fi
