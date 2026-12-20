#!/bin/sh
# Renders PNG icons from assets/logo.svg (needs `resvg`: cargo install resvg).
set -e
cd "$(dirname "$0")"
LOGO_BODY=$(sed -n '/<defs>/,/<\/g>/p' logo.svg)
badge() { # name, color, glyph-svg
  cat > "/tmp/lockstep-tray-$1.svg" <<SVG
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
$LOGO_BODY
<circle cx="200" cy="200" r="54" fill="$2" stroke="#ffffff" stroke-width="10"/>
<g fill="none" stroke="#ffffff" stroke-width="16" stroke-linecap="round" stroke-linejoin="round">$3</g>
</svg>
SVG
  for s in 22 32 48 64; do resvg -w $s -h $s "/tmp/lockstep-tray-$1.svg" "../linux-client/icons/tray-$1-$s.png"; done
}
mkdir -p ../linux-client/icons
badge ok      "#16a34a" '<path d="M176 201 L194 219 L226 184"/>'
badge sync    "#2563eb" '<path d="M222 192 A24 24 0 1 0 214 218"/><path d="M226 174 V194 H206" stroke-width="12"/>'
badge error   "#dc2626" '<path d="M200 172 V206"/><path d="M200 228 V229"/>'
badge paused  "#6b7280" '<path d="M186 180 V220"/><path d="M214 180 V220"/>'
badge offline "#6b7280" '<path d="M182 182 L218 218"/><path d="M218 182 L182 218"/>'
cp logo.svg ../linux-client/icons/lockstep.svg
resvg -w 128 -h 128 logo.svg ../linux-client/icons/lockstep-128.png
echo "icons written to linux-client/icons"
