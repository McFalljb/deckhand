# App icon

Deckhand's icon: Skipper, a deckhand robot in an orange watch cap (a `>_` prompt on its band),
on a navy squircle.

| File | What |
|---|---|
| `deckhand.svg` | the web client and README tile, 1024 × 1024 (the macOS Big Sur grid: an 824 squircle at 100,100) |
| `Deckhand.icns` | what the app bundle carries (`CFBundleIconFile`, copied by `scripts/bundle-app.sh`) |
| `Deckhand.png` | the 1024 px master: the native in-app tile is resampled from it (`logos.odin`), and every `.icns` size is made from it |
| `Mark.svg` | Skipper alone, 32 × 32, for `ui.icon{name="skipper"}`, the phone navigator and the browser tab icon |
| `dp_gen.py` | the former icon's generator (the letter D as a porthole), kept for reference |

To rebuild the `.icns` after changing the SVG: render it at 1024 px (any SVG renderer that keeps
transparency: `sips -s format png deckhand.svg --out Deckhand.png`, or headless Chrome's
`--screenshot`), make the ten sizes of an `.iconset` from that master with
`sips -s format png --resampleWidth N Deckhand.png` (16, 32, 128, 256, 512 and their `@2x`; the
1024 one is the master itself), then `iconutil -c icns Deckhand.iconset`. Resample: never scale the
small sizes with a nearest-neighbour tool, which leaves stair-stepped edges (the handed-off
iconset's small sizes had them; `deckhand_brand_tile_comes_from_the_master` checks the in-app tile).

The browser client's PNGs (`web/public/apple-touch-icon.png` 180, `icon-192.png`, `icon-512.png`)
are full bleed and opaque (Home Screen icons are masked by the OS: `purpose: any maskable`): the
same drawing with the squircle replaced by a square of its gradient and the view box
`60 60 904 904`, rendered with `sips` and sized with `sips -z N N`, the alpha channel dropped.
