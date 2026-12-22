# Local wallpapers

Settings → Wallpaper opens a side panel with None, fourteen bundled stills and a
local custom-media library with no application-imposed count limit. The backdrop stays clear, so the window beside the panel
shows every change as it happens; the miniature at the top shows the edited
appearance and the chosen scope. Switching Light/Dark in the panel immediately
switches the app's saved appearance preference as well. No
database data, account preference or remote service is used.

Light and dark appearance each keep their own choice, visibility and blur; the
workbench shows the one that matches the current appearance (including Follow
system). A new installation starts with the recommended pair, a cat's coat by day
and by night: `snow-coat` in light and `night-coat` in dark, both at 100% visibility
with no blur, shown on the whole window with 56% behind content. Restore
recommended pair returns to that and static playback, but retains custom files
until individually deleted.
Settings that still hold the previous recommended pair exactly as it shipped
(`frost-folds` at 100%, `indigo-folds` at 48%, no blur) move to the new one;
any other choice, in either appearance, leaves both as they are. Saved settings
carry `pair: 2` from then on, so somebody who goes back to the old pair keeps it.
Add accepts multiple files, as does dropping files onto the panel. Each custom
tile has an accessible delete button; deleting a selected picture clears only
appearances using that picture to None, preserving their visibility and blur.
Original source files are never deleted. Available local storage still limits
the total library size. The picker lists pictures made for the current appearance first (marked
Recommended), and offers the matching counterpart for the other appearance
(`snow-coat` ↔ `night-coat`, `mist-ridges` ↔ `night-ridges`,
`frost-folds` ↔ `indigo-folds`, `dune-dawn` ↔ `dune-night`).

Scope and the "behind content" amount are shared by both appearances:

- **Whole window** (default, also for settings saved before scopes existed):
  the picture shows behind every page. The content veil is
  `0.9 − 0.78 × behind content` (90% at 0, 12% at 100%). Text stays readable
  at any amount because the frame ceiling already holds on the bare picture and
  the veil only moves colours toward the workspace colour.
- **Frame only**: the original near-solid sheet (90%).

Slider changes and bundled pictures show at once and are saved behind them;
during a drag only the latest value is kept and an older save never makes the
slider jump back. A change made before the previous one was written carries that
one along, so choosing a picture and moving a slider right after it keeps both.
A failed save puts the saved settings back and shows the error. Custom media is shown only after its decode. The panel's arrow keys
follow the 4-column grid, and a picture or MP4 can be dropped onto the panel.

Saved settings from the single-wallpaper version (`{ id, visibility, blur }`)
apply to both appearances, so an existing choice, including None, is kept.

## Presentation rules

- The frame (title bar, activity rail, sidebar, tab strips) is transparent over
  one canvas, so it reads as a single continuous surface. Never give a frame
  pane a tint of its own: a second layer is what makes neighbouring strips differ.
- The main area and the inspector lie on one rounded sheet, `.wb-sheet`, which
  leaves the frame visible on every side (`--wb-frame-gutter` to the right and
  below) and is the only thing painted between the picture and the pages:
  `--wb-wallpaper-sheet` is the workspace colour at `--wb-wallpaper-veil`, a
  percentage set on the shell. The active tab lies on the frame as accent-tinted
  glass, like the current row of the sidebar and the row under the pointer. Page
  backgrounds (grid, database home, SQL library/editor/results, table design,
  change history, table folders, an empty workspace) step aside for it, and so
  do the database home's search row and the cell detail panel under the grid
  (its glass card and time-of-day haze give way to the picture). The home list
  header, the SQL library's section headings and the days of the change history
  are clear at rest and turn near-solid sheet colour once rows scroll beneath
  them. Table headers, row numbers, frozen cells, code gutters, selections,
  inputs, the compared rows of the change history, menus and dialogs stay opaque
  so scrolled content never shows through them.
- Under the sheet the picture shows as if through frosted paper: its light and
  colour stay, its texture is left to the frame. `wallpaperFrost.js` makes a
  320px-wide blurred copy once per picture, at a quiet moment after the picture
  is on screen, and `.wb-wallpaper-frost` paints it inside the sheet's outline
  like any other image. No CSS blur or `backdrop-filter` is involved: it would
  be recomputed whenever the page above it repaints. A playing video has no soft
  copy, because one still frame would soon show something else than the frame.
- Pages are transparent, so everything behind a table is drawn again for every
  step it scrolls. Keep that to one image and one veil: the soft copy is opaque
  (no group opacity), and once it has faded in the picture itself leaves out
  what the copy hides (`.is-covered`, a hole 6px inside the sheet). The parts of
  a pane round the corners of the sheet they reach (`is-*-edge-pane` on the tab
  strip); a rounded clip around them as well would be combined with theirs on
  every step. Measure `node scripts/perf/grid-scroll.mjs` before and after adding
  a layer here (`--css` tells what one costs).
- Frame labels are drawn straight on the picture, so `wallpaperTone.js` measures
  the loaded picture and caps its opacity where the quietest frame label still
  meets WCAG AA (4.5:1) against its harshest region. Shown opacity is
  `visibility × ceiling`. Pictures made for an appearance reach full strength
  there; opposing ones are dimmed (about 12–22%) and the picker says so. Playing
  video and unreadable media use the black/white worst case.
- Reading pixels decodes a picture on the main thread (15–60 ms for a bundled
  one, just when the first table list is due), so a bundled picture is measured
  and softened from its thumbnail, which gives the same readings, and custom
  media through one small copy (`shrinkWallpaper`). Never draw the full picture
  onto a canvas for anything else.
- The macOS sidebar-blur tints stand down while a wallpaper is shown.

## Architecture

- `wallpaperState.js`: the catalog (`suits`, `pair`), per-appearance settings,
  the recommended defaults, legacy migration, file signatures and actual decode
  checks, cancellable actions, local errors and cross-window refresh.
- `wallpaperStorage.js`: small metadata in `dbscout.wallpaper.v1` (read
  synchronously at start through `peek()` so the first frame already has the
  picture); individually identified custom files, shared by both appearances, in IndexedDB
  `dbscout-wallpaper-v1`. Store ArrayBuffer + MIME metadata, not Blob records
  (WebKit compatibility), and expose Blob URLs to the renderer. Legacy `custom`
  records remain available without replacing their bytes; new imports have
  independent IDs and never replace an earlier import.
- `wallpaperTone.js`: readable-opacity ceilings per appearance from sampled
  pixels. Its reference colours must stay at least as demanding as every
  bundled colour theme; the unit test enforces it.
- `wallpaperFrost.js`: the small copy of a picture for reading it, and the soft
  one behind the content (three box passes in floating point, then ordered
  dithering against banding).
- `composables/useWallpaper.js`: one shared store per window; deferred
  initialization. `MySqlWorkbench.vue` feeds it the effective theme.
- `WallpaperCanvas.vue` + `wallpaperCanvas.css`: one continuous cover-fit canvas,
  image/video-only opacity and blur. Hidden windows and reduced motion pause video.
- `WallpaperSettingsDialog.vue` + `wallpaperSettings.css`: the side panel —
  light/dark switch, miniature, scope / visibility / behind content / blur and
  video motion controls, radio-grid keyboard selection, local file input and
  drop target. The sidebar settings row names the picture on screen.
- `i18n/wallpaperMessages.js`: English, Simplified Chinese and Traditional Chinese.

PNG/JPEG/WebP: at most 20 MiB. MP4: at most 100 MiB; actual playback depends on
system codecs, with H.264 recommended. Unsupported/corrupt files and failed saves
retain the previous selection. No custom files are uploaded. Custom bytes are
retained as supplied (not metadata-stripped or transcoded).

## Bundled pictures

Eight unchanged WebPs and thumbnails from Cindy (3,493,120 bytes), four
pictures generated for Blackcat (`mist-ridges`, `night-ridges`, `frost-folds`,
`dune-night`; 177,660 bytes with thumbnails, 2048×1152 plus 320×180) and the
pair drawn by the repository's own script (`snow-coat`, `night-coat`; 857,176
bytes with thumbnails, 2560×1440 plus 320×180) ship locally for offline use.
Attribution and the Apache 2.0 license accompany them in `public/wallpapers/`.
A new bundled picture needs a `suits` value only when it reaches full strength
in that appearance.

`node scripts/build-coat-wallpapers.mjs` redraws the pair (under a minute, the
same picture for the same `--seed`; `--width`, `--out`, `--only` and `--png` for
trials). Both follow one flow field, the lay of the coat: for the night it smears
noise along it into sleek strands, for the snow it paints tufts of hair one over
the next, each tip on the roots beyond it. Keep the dark one dark and the light
one pale enough that both still measure a full-strength ceiling, or frame labels
lose contrast.

## Upstream reference

Cindy revision `2ccd71c310c6346954cb7a5af357c757a58af785`:
`docs/design-rules/wallpaper.md`, `WallpaperSection.tsx`, `WallpaperPresenter.ts`,
`lib/wallpaper.ts` and custom wallpaper storage. Blackcat uses its own Vue and
browser-storage implementation; it does not import Cindy's Electron services,
CDN, character art or desktop transparency system.

## Verification

```sh
node --test src/workbench/wallpaperState.test.js src/workbench/wallpaperStorage.test.js src/workbench/wallpaperTone.test.js src/workbench/wallpaperFrost.test.js
WALLPAPER_BROWSER_TEST=1 node --test src/workbench/wallpaperStorage.test.js
node scripts/test-wallpaper-browser.mjs
node --test src/workbench/typographyTokens.test.js src/workbench/themeContrast.test.js
node node_modules/vite/bin/vite.js build
```

The UI browser test expects Vite on `http://127.0.0.1:1437` (override with
`DBSCOUT_WALLPAPER_TEST_URL`), tests Chromium and WebKit, and writes light/dark
screenshots to `/tmp/blackcat-wallpaper-review` (override with
`DBSCOUT_WALLPAPER_SCREENSHOTS`). It checks the frame with a flat-colour custom
picture: every frame strip must come out the same pixel, with the sidebar open
and closed, away from the soft shadow the sheet casts on the frame beside it. Native packaged MP4 codec support and the macOS sidebar blur still
need a real macOS/Windows desktop check; browser tests are not that acceptance.
