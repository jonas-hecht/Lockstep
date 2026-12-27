#!/bin/sh
# Renders PNG icons from assets/logo.svg (needs `resvg`: cargo install resvg).
set -e
cd "$(dirname "$0")"
# Monochrome tray icons: SVGs that Plasma recolors to the panel's text color, plus light PNG
# fallbacks for tray hosts that only take pixmaps.
mkdir -p ../linux-client/icons/tray
(cd ../linux-client/icons/tray && python3 ../../../assets/make-tray-icons.py)
for n in ok sync error paused offline; do
  sed 's/color:#232629/color:#fcfcfc/' "../linux-client/icons/tray/lockstep-$n.svg" > "/tmp/lockstep-tray-$n.svg"
  for s in 22 32 48 64; do resvg -w $s -h $s "/tmp/lockstep-tray-$n.svg" "../linux-client/icons/tray-$n-$s.png"; done
done
cp logo.svg ../linux-client/icons/lockstep.svg
cp logo.svg ../server/web/logo.svg
resvg -w 128 -h 128 logo.svg ../linux-client/icons/lockstep-128.png
echo "icons written to linux-client/icons and server/web"
