#!/usr/bin/env bash
# Generates Cyberdog's icons for every platform from cyberdog.svg, the one source to edit. The output is committed,
# so builds and releases need none of these tools; run this again after changing the SVG.
#
#   png/cyberdog-<size>.png   16–1024 px, transparent: Linux (hicolor `<size>x<size>/apps/cyberdog.png`), the window
#                             icon at run time, and the source of the two below
#   cyberdog.ico              Windows: 16, 24, 32, 48, 64, 128 and 256 px in one file (the .exe resource, shortcuts)
#   cyberdog.icns             macOS: 16–1024 px, the artwork inset to Apple's icon grid (824 of 1024 px)
#
# Needs ImageMagick 7 (`magick`) with SVG support through librsvg, and python3.
set -euo pipefail
cd "$(dirname "$0")"

command -v magick >/dev/null || { echo "generate.sh: needs ImageMagick 7 (magick)" >&2; exit 1; }
command -v python3 >/dev/null || { echo "generate.sh: needs python3" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# One large rendering, scaled down for each size: cleaner small sizes than rasterizing the SVG at each.
magick -background none -density 192 cyberdog.svg -resize 2048x2048 "$work/master.png"
# macOS: the same artwork inset to 824 of 1024 px, centred, as Apple's grid has it.
magick "$work/master.png" -filter Lanczos -resize 1648x1648 -background none -gravity center -extent 2048x2048 "$work/mac.png"

mkdir -p png
rm -f png/cyberdog-*.png
for size in 16 24 32 48 64 128 256 512 1024; do
    magick "$work/master.png" -filter Lanczos -resize "${size}x${size}" -strip -depth 8 -define png:color-type=6 "png/cyberdog-$size.png"
done

magick png/cyberdog-{16,24,32,48,64,128,256}.png cyberdog.ico

for size in 16 32 64 128 256 512 1024; do
    magick "$work/mac.png" -filter Lanczos -resize "${size}x${size}" -strip -depth 8 -define png:color-type=6 "$work/mac-$size.png"
done
# An .icns file is a header and one PNG per entry; the types say each entry's size and pixel density.
python3 - "$work" <<'PY'
import struct, sys
work = sys.argv[1]
entries = [("icp4", 16), ("icp5", 32), ("icp6", 64), ("ic07", 128), ("ic08", 256), ("ic09", 512), ("ic10", 1024),
           ("ic11", 32), ("ic12", 64), ("ic13", 256), ("ic14", 512)]
body = b""
for kind, size in entries:
    data = open(f"{work}/mac-{size}.png", "rb").read()
    body += kind.encode() + struct.pack(">I", len(data) + 8) + data
open("cyberdog.icns", "wb").write(b"icns" + struct.pack(">I", len(body) + 8) + body)
PY

echo "generate.sh: wrote png/, cyberdog.ico and cyberdog.icns"
