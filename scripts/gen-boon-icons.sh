#!/usr/bin/env bash
# Regenerate src/assets/boons/*.png from the gw2-class-icons npm package.
# Each SVG is fitted inside a transparent SIZE x SIZE canvas, centred, so
# the non-square art is not stretched.
# Usage: scripts/gen-boon-icons.sh   (needs npm, tar, ImageMagick)
set -euo pipefail

VERSION="0.4.0"
SIZE=64
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$REPO/src/assets/boons"
BOONS="aegis alacrity fury might protection quickness regeneration resistance resolution stability swiftness vigor"
CONDS="bleeding blind burning chilled confusion crippled fear immobile poison slow taunt torment vulnerability weakness"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
( cd "$WORK" && npm pack --silent "gw2-class-icons@$VERSION" >/dev/null 2>&1 && tar xzf "gw2-class-icons-$VERSION.tgz" )
SRC="$WORK/package"

mkdir -p "$OUT"
render() { # <svg> <out>
  magick -background none -density 1200 "$1" -resize "${SIZE}x${SIZE}" \
    -gravity center -extent "${SIZE}x${SIZE}" -strip \
    -define png:compression-level=9 "PNG32:$2"
}
for n in $BOONS;  do render "$SRC/boons/svg/$n.svg" "$OUT/$n.png"; done
for n in $CONDS;  do render "$SRC/conditions/svg/$n.svg" "$OUT/$n.png"; done
echo "Generated from gw2-class-icons@$VERSION at ${SIZE}px into $OUT"
