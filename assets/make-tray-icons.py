# Writes the monochrome tray icons (KDE color-scheme aware SVGs) to the current directory.
import sys
STYLE = '''<style type="text/css" id="current-color-scheme">.ColorScheme-Text { color:#232629; } .ColorScheme-NegativeText { color:#da4453; }</style>'''
SHACKLE = '<g transform="translate(-3.72 -4.29) scale(0.115)" class="ColorScheme-Text"><path d="M84 130 V108 A44 44 0 0 1 161.7 79.7" fill="none" stroke="currentColor" stroke-width="18" stroke-linecap="round"/><path d="M180.6 63.2 L181.5 102.5 L143.8 95.6 Z" fill="currentColor" stroke="currentColor" stroke-width="5" stroke-linejoin="round"/></g>'
KEYHOLE = 'M10.25 15.54 A1.61 1.61 0 1 1 11.75 15.54 L12.15 17.6 H9.85 Z'
BODY_FULL = 'M5.48 9.51 H16.52 A2.53 2.53 0 0 1 19.05 12.04 V18.47 A2.53 2.53 0 0 1 16.52 21 H5.48 A2.53 2.53 0 0 1 2.95 18.47 V12.04 A2.53 2.53 0 0 1 5.48 9.51 Z'
BODY_CUT = 'M5.48 9.51 H16.52 A2.53 2.53 0 0 1 19.05 12.04 V12.91 A5.2 5.2 0 0 0 13.75 21 H5.48 A2.53 2.53 0 0 1 2.95 18.47 V12.04 A2.53 2.53 0 0 1 5.48 9.51 Z'
BADGES = {
  'ok': None,
  'sync': '<g class="ColorScheme-Text" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"><path d="M20.6 17.2 A2.7 2.7 0 1 0 19.9 20.0"/></g><path class="ColorScheme-Text" fill="currentColor" d="M21.8 15.2 L21.6 18.6 L18.6 17.4 Z"/>',
  'error': '<g class="ColorScheme-NegativeText" fill="currentColor"><rect x="17.2" y="14.3" width="1.6" height="4.2" rx="0.8"/><circle cx="18" cy="20.6" r="0.95"/></g>',
  'paused': '<g class="ColorScheme-Text" fill="currentColor"><rect x="15.8" y="15.1" width="1.6" height="5.8" rx="0.5"/><rect x="18.6" y="15.1" width="1.6" height="5.8" rx="0.5"/></g>',
  'offline': '<g class="ColorScheme-Text" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M16 16 L20 20 M20 16 L16 20"/></g>',
}
for name, badge in BADGES.items():
    body = BODY_FULL if badge is None else BODY_CUT
    opacity = ' opacity="0.6"' if name == 'offline' else ''
    svg = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 22 22" width="22" height="22">
{STYLE}
<g{opacity}>{SHACKLE}<path class="ColorScheme-Text" fill="currentColor" fill-rule="evenodd" d="{body} {KEYHOLE}"/></g>
{badge or ''}
</svg>
'''
    open(f'lockstep-{name}.svg', 'w').write(svg)
