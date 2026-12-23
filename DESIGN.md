# Design

How Blackcat looks and why. The values live in the code: tokens (`--wb-*`) in
`src/workbench/workbench.css`, the parts of windows in `src/workbench/windows.css`,
colour themes in `src/workbench/colorThemes.js`.

## The idea

The window is a black cat watching over the data. Its frame (title bar, rail,
sidebar, tab strips) is the coat: night fur in the dark appearance, snow in the
light one. The work lies on one calm, rounded sheet inside that frame. Character
lives in the coat; the sheet and the windows belong to the data.

People work in this tool all day, so it is dense, exact and plain about state.
Three things are refused:

- **Lag.** A table that scrolls late feels wrong however good it looks. An
  effect that costs a frame goes, or is done another way.
- **Colour without meaning.** Colour is spent on what can be pressed, what is
  current, what was found and what went wrong.
- **Two ways to say the same thing.** The same action has the same button, size
  and place in every window.

## Colour

One teal accent, one amber signal, neutrals that lean faintly toward the teal.
Every token has a light and a dark value.

| Token | Use |
|---|---|
| `accent` | fills, borders and focus rings, never text |
| `accent-strong` | words and line icons in the accent: the current tab, a filled star, a link |
| `accent-soft` | the tint of what is hovered, pressed or chosen on the frame and the sheet |
| `accent-control` | what is filled under a white label: the main button, a switch that is on |
| `mark-surface` | amber behind the characters a search matched |
| `warning-text` | ochre: unsaved rows and risky options, always beside words |
| `danger`, `danger-control` | errors; the filled button that destroys something |
| `success-text` | a connected server, a result that went through |
| `text`, `secondary-text`, `quiet-text`, `disabled` | data; supporting text; metadata; what cannot be used now |

- Teal acts. Keys, favourites, switches and every other setting are teal. Amber
  says "found here" or "needs a look" and never decorates.
- Text steps back by colour, never by opacity, so its contrast stays a known
  number: 7:1 for data, 4.5:1 for all other text, 3:1 for disabled controls.
- A variable mixed from the accent is declared in the light and in the dark
  block, because it keeps the accent of the element that declares it. Colour
  themes rely on this.
- Kinds of things (value types, engines, change kinds) are told apart by words,
  not by a colour each. The exceptions have palettes of their own: SQL syntax,
  the kinds of search hit, the directions of a relation, added / changed /
  removed rows in a comparison, and the colours people give a database.

## Type

The platform's own faces, because they set Chinese and English on the same line
well, are there from the first frame and give way to the face a person picks.
Code is set in `--wb-font-mono`. Six sizes, always through a token:

| Token | Size | Use |
|---|---|---|
| `fs-display` | 20px | single large words |
| `fs-heading` | 16px | page and panel headings |
| `fs-title` | 14px | section and window titles |
| `fs-body` | 13px | grid, lists, menus, fields, buttons |
| `fs-caption` | 12px | labels, hints, metadata |
| `fs-micro` | 11px | fixed-size badges, counters, key glyphs |

Weight and colour carry the hierarchy; size moves little. Figures in columns are
tabular and right-aligned.

## The frame and the sheet

- **Bare frame.** Title bar, rail, sidebar and tab strips are transparent over
  one canvas and never get a tint of their own: a second layer makes neighbouring
  strips differ. Colour on the frame belongs to single items and their states.
- **One sheet.** Every page of the main area and the inspector lies on `.wb-sheet`
  under one veil and stays transparent itself. Small parts may have a surface; a
  page may not.
- **Solid edges.** What rows slide under is opaque: grid headers, row numbers,
  frozen cells, code gutters. A list heading that is part of the sheet is clear at
  rest and takes the solid sheet colour once rows pass beneath it.
- **Measured fit.** Toolbars step down by measuring whether the row still fits.
  Actions sit in the row and never float over the search field. The inspector
  folds before the main area drops under 780px.
- Density is fixed: grid rows, controls and fields are 28px high, list rows 30px.
  Gaps are 4 to 8px inside a group and 12px between groups.
- Corners grow with the thing: 5px for a menu entry, 6px for controls and fields,
  8px for lists and toolbar groups, 10px for menus, 12px for the sheet, 14px for
  windows. Grid and list rows are square and run edge to edge.

The current database in the sidebar has a tint, a heavier name and a ring that
breathes slowly. The tab that was picked in another database sends one light
along the sheet's edge, to both sides and down, while the database's name shows
in the middle: two solid pixels, quick off the mark, gone after a second.

## Windows

Every dialog is put together from one set of parts, listed at the top of
`windows.css`. The batch export window is the reference: when in doubt, look like
it.

- **Surface.** One neutral, opaque surface. No tinted strip, panel or card lies
  on it. Sections stand apart by space, and only a list has an outline.
- **Head.** `DialogHeader.vue`: the name, at most one quiet line about it, the
  close button. No icon, no badge, no coloured bar.
- **Words.** Title once, body for what one reads and edits, caption for labels and
  explanations. A note says what will happen, in one sentence, as plain text.
- **Choices.** A few exclusive options are a `SegmentedControl.vue`; on or off is
  a switch when it takes effect at once and a check box when the main button does
  it. Search is `DialogSearch.vue`, and one field searches everything it can.
- **Lists.** Rows of 30px: check box, name, comment. Tables are picked in
  `TablePickList.vue`; what was picked stands beside it in `ChosenTableList.vue`.
  Long lists draw only the rows in view.
- **Foot.** A quiet summary on the left, the actions on the right, and one filled
  button, the last. It says what it does and to how many.
- **Red is the last click.** A window that leads to a confirmation keeps its
  button teal. Only the confirming button is red, and the focus starts on Cancel.
- **State.** What is running shows as a thin line with its figures, in the place
  of the choices or under them. The result is a sentence and a way to the file or
  the details.

Whatever else floats (menus, popovers, notices) is opaque too and takes its edge
and shadow from the `--wb-floating-*` tokens, its corners from `--wb-radius-menu`.

## Movement

- Feedback takes 120 to 240ms and eases out.
- Only `transform` and `opacity` ever move. The browser then plays the movement
  by itself, and it stays even while a page is being built. No animated blur,
  shadow, size or background, and no filter around anything that scrolls.
- What repeats must cost nothing: the breathing ring changes its opacity and
  rests while the sidebar is folded away.
- Anything that takes time to draw is drawn once, at a quiet moment and off the
  main thread where possible, and nothing waits for it.
- With reduced motion the state still changes and nothing travels.

Behind the rows of a scrolling table lie one opaque soft picture and one veil,
and nothing more: a table redraws every layer behind it. Measure with
`node scripts/perf/grid-scroll.mjs` before and after adding one.

## Cat eyes

An option in the settings, off by default. Switched on, every database shows an
eye drawn from its tables: a bundle of fibres per table, by name clockwise from
the top, ending nearer the rim the more data it holds, amber for the few that
changed last. It stands small beside the name of a database's home and large in
the inspector, where pointing at a bundle names its table. An empty workspace and
an empty query result show one asleep.

An eye is always a still picture. It is painted by a worker, kept for the next
visit and never waited for; while the option is off, none of its code is loaded.
An eye shows data or the doze of an empty place and is never an ornament.

## Checks

```bash
node --test src/workbench/themeContrast.test.js src/workbench/typographyTokens.test.js \
  src/workbench/workbenchCssPolish.test.js src/workbench/functionWindows.test.js \
  src/workbench/wallpaperSurfaces.test.js src/workbench/catEyes.test.js
```

They cover contrast in every colour theme and both appearances, the six text
sizes, the parts and rules of windows, the sheet, and that nothing animates what
would have to be painted again.
