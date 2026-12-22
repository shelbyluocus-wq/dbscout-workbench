---
name: Blackcat
description: A database workbench with a cat's coat for a frame, one calm sheet for the work and an eye for every database.
colors:
  accent: "#0c7267"
  accent-night: "#45d3b8"
  accent-strong: "#0a5a52"
  accent-strong-night: "#7ce5d0"
  accent-soft: "rgba(12, 114, 103, 0.09)"
  accent-soft-night: "rgba(69, 211, 184, 0.13)"
  accent-control: "#0d6f64"
  accent-control-night: "#0e7064"
  accent-control-hover: "#0a5b52"
  accent-control-hover-night: "#118071"
  accent-control-text: "#ffffff"
  fresh-text: "#824900"
  fresh-text-night: "#f0b95c"
  mark-surface: "rgba(240, 173, 58, 0.42)"
  mark-surface-night: "rgba(222, 160, 62, 0.42)"
  danger: "#c42b2b"
  danger-night: "#f87171"
  danger-control: "#c42b2b"
  danger-control-night: "#dc2626"
  danger-control-text: "#ffffff"
  warning-text: "#775c00"
  warning-text-night: "#e9c26d"
  success-text: "#1f6640"
  success-text-night: "#7dd3a0"
  chrome-surface: "#e9eeed"
  chrome-surface-night: "#161b1b"
  workspace-mist: "#fbfcfb"
  workspace-mist-night: "#0d1111"
  grid-header: "#f2f5f4"
  grid-header-night: "#141919"
  menu-surface: "rgba(253, 254, 253, 0.985)"
  menu-surface-night: "rgba(20, 25, 25, 0.975)"
  dialog-surface: "rgba(252, 253, 252, 0.99)"
  dialog-surface-night: "rgba(18, 23, 23, 0.99)"
  control: "rgba(255, 255, 255, 0.75)"
  control-night: "rgba(33, 40, 39, 0.92)"
  control-hover: "rgba(255, 255, 255, 0.95)"
  control-hover-night: "rgba(44, 53, 51, 0.98)"
  field-surface: "rgba(255, 255, 255, 0.72)"
  field-surface-night: "rgba(23, 29, 29, 0.9)"
  text: "#17201f"
  text-night: "#ece7dc"
  secondary-text: "#434d4c"
  secondary-text-night: "#b6b7ae"
  quiet-text: "#4d5857"
  quiet-text-night: "#a5aca6"
  tree-text: "#36403f"
  tree-text-night: "#bebdb2"
  disabled: "#6c7675"
  disabled-night: "#838b86"
  border: "rgba(16, 44, 42, 0.11)"
  border-night: "rgba(220, 238, 232, 0.1)"
  floating-border: "rgba(16, 44, 42, 0.1)"
  floating-border-night: "rgba(220, 238, 232, 0.12)"
typography:
  display:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "20px"
    fontWeight: 500
    lineHeight: 1.35
  heading:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "16px"
    fontWeight: 650
    lineHeight: 1.4
  title:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "14px"
    fontWeight: 650
  body:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  caption:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "12px"
    fontWeight: 400
    lineHeight: 1.5
  micro:
    fontFamily: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif'
    fontSize: "11px"
    fontWeight: 600
  code:
    fontFamily: '"Cascadia Mono", "Cascadia Code", Consolas, "SF Mono", Menlo, "DejaVu Sans Mono", "Liberation Mono", "Microsoft YaHei UI", "Microsoft YaHei", "PingFang SC", monospace'
    fontSize: "13px"
rounded:
  inner: "4px"
  item: "5px"
  control: "6px"
  tab: "7px"
  group: "8px"
  menu: "10px"
  sheet: "12px"
  dialog: "14px"
  pill: "999px"
spacing:
  frame-gutter: "8px"
  titlebar-height: "40px"
  activity-rail-width: "40px"
components:
  button:
    backgroundColor: "{colors.control}"
    textColor: "{colors.text}"
    rounded: "{rounded.control}"
    padding: "4px 12px"
    height: "28px"
  button-hover:
    backgroundColor: "{colors.control-hover}"
  button-primary:
    backgroundColor: "{colors.accent-control}"
    textColor: "{colors.accent-control-text}"
    rounded: "{rounded.control}"
    padding: "4px 12px"
  button-primary-hover:
    backgroundColor: "{colors.accent-control-hover}"
  button-danger:
    backgroundColor: "{colors.danger-control}"
    textColor: "{colors.danger-control-text}"
  search-field:
    backgroundColor: "{colors.field-surface}"
    rounded: "{rounded.group}"
    height: "30px"
  tab-current:
    textColor: "{colors.accent-strong}"
    rounded: "{rounded.tab}"
    padding: "0 29px 0 8px"
    height: "32px"
  tree-row:
    textColor: "{colors.tree-text}"
    rounded: "{rounded.control}"
    padding: "0 7px"
    height: "28px"
  grid-header:
    backgroundColor: "{colors.grid-header}"
    height: "28px"
  menu:
    backgroundColor: "{colors.menu-surface}"
    rounded: "{rounded.menu}"
    padding: "5px"
  dialog:
    backgroundColor: "{colors.dialog-surface}"
    rounded: "{rounded.dialog}"
    padding: "16px 18px"
  chip:
    backgroundColor: "{colors.accent-soft}"
    textColor: "{colors.accent-strong}"
    typography: "{typography.micro}"
    rounded: "{rounded.pill}"
    padding: "1px 6px"
---

# Design System: Blackcat

## Overview

**Creative North Star: "The Black Cat on Watch"**

The window is a black cat watching over the data. Its frame (title bar, rail, sidebar, tab strips) is the coat: night fur in the dark appearance, snow in the light one. The work lies on one calm, rounded sheet inside that frame, and every database has an eye of its own, grown from its real tables. Character lives in the coat and the eyes; the sheet belongs to the data.

This is a tool people work in all day: dense, exact and plain about state. Text is 13px, rows are 28 to 30px high, and colour is spent on meaning. Grey panels beside a tinted rail are refused: there is one coat and one sheet. Speed is part of the look. A table that scrolls late feels wrong however good it looks, so the rules about layers, clips and motion around the data weigh as much as the rules about colour.

**Key Characteristics:**
- Fur edge to edge with bare tabs and sidebar rows on it, and one rounded sheet for all the rest.
- Teal acts, amber tells, each with a light and a dark value.
- The platform's own typefaces in six fixed sizes, for Chinese and English on the same line.
- An eye for every database, drawn from its tables and then still.
- One soft picture and one veil behind a scrolling table, and nothing else.

## Colors

Night ink under ivory text, or snow and white paper under green-black text; both appearances share one teal accent and one amber signal, and their surfaces lean faintly toward the teal. Each name is a custom property in `src/workbench/workbench.css` (`--wb-` and the name); `-night` marks the value it has in the dark appearance.

### Primary
- **Cat-Eye Teal** (`accent`, #0c7267, night #45d3b8): fills, borders and focus rings.
- **Strong Teal** (`accent-strong`, #0a5a52, night #7ce5d0): every word and line icon in the accent, such as the current tab, the current database or a filled star.
- **Teal Glass** (`accent-soft`, rgba(12, 114, 103, 0.09), night rgba(69, 211, 184, 0.13)): the tint of what is hovered, pressed or chosen; the coat or the sheet shows through it.
- **Teal Control** (`accent-control`, #0d6f64, night #0e7064): what is filled, under a white label: the primary button, a switch that is on, a ticked box.

### Secondary
- **Fresh Amber** (`fresh-text`, #824900, night #f0b95c): the date of a table that changed lately. The same tables are amber in the database's eye.
- **Found Amber** (`mark-surface`, rgba(240, 173, 58, 0.42), night rgba(222, 160, 62, 0.42)): behind the characters a search matched.

### Tertiary
- **Danger Red** (`danger`, #c42b2b, night #f87171): errors and destructive entries. A filled destructive button uses its own `danger-control` under a white label.
- **Warning Ochre** (`warning-text`, #775c00, night #e9c26d): unsaved rows and risky options, always beside words.
- **Live Green** (`success-text`, #1f6640, night #7dd3a0): a connected server, a result that went through.

### Neutral
- **Coat** (`chrome-surface`, #e9eeed, night #161b1b): the frame wherever no picture covers it.
- **Sheet** (`workspace-mist`, #fbfcfb, night #0d1111): the one surface of pages and inspector. Grid headers (`grid-header`) stand one step off it.
- **Ink and Ivory** (`text`, #17201f, night #ece7dc): data, names and headings.
- **Quiet Tones** (`secondary-text`, #434d4c, night #b6b7ae): supporting text; `quiet-text` is for metadata and hints, `disabled` for what cannot be used now.
- **Hairlines** (`border`, rgba(16, 44, 42, 0.11), night rgba(220, 238, 232, 0.1)): outline controls; the fainter `line` parts rows, and `border-strong` answers the pointer.

### Named Rules
**The Two Colours Rule.** Teal acts, amber tells. Teal marks what can be pressed, what is current and what was chosen, keys, favourites and switches included. Amber marks only what changed recently or what a search found, never decoration. Red, ochre and green report status; SQL syntax, kinds of search hit and the colours people give a database keep palettes of their own.

**The Both Appearances Rule.** Every colour has a light and a dark value, and a variable mixed from the accent is declared in both blocks, because it keeps the accent of the element that declares it. Colour themes rely on this: slate and azure replace the accent family together with the frame, sheet and grid neutrals, and the macOS preset derives the accent family from the system accent. Amber and the status colours stay.

## Typography

**Display Font:** Microsoft YaHei UI (with Segoe UI Variable, Segoe UI and the platform face)
**Body Font:** Microsoft YaHei UI (with the same fallbacks; on macOS the system face and PingFang SC)
**Label/Mono Font:** Cascadia Mono (with Consolas, SF Mono, Menlo and the interface's Chinese faces)

**Character:** One plain system voice. Chinese and English share most lines, a table name beside its comment, so text is set in the faces each platform draws best for both, and people can pick another face and weight in settings. Weight and colour carry the hierarchy; size moves little.

### Hierarchy
- **Display** (500, 20px, 1.35): the name under a database's portrait and other single large words.
- **Heading** (650, 16px, 1.4): page and panel headings, such as the database name on its home.
- **Title** (650, 14px): section and dialog titles.
- **Body** (400, 13px, 1.5 where it wraps): grid, lists, menus and fields. Buttons and names in lists are 500; what is current is 650.
- **Caption** (400, 12px, 1.5): hints, metadata and the key beside a menu entry.
- **Micro** (600, 11px): fixed-size badges, counters and key glyphs.
- **Code** (400, 13px): SQL and definitions. Figures in columns are tabular and right-aligned, in the interface face.

### Named Rules
**The Six Sizes Rule.** Interface text is 11, 12, 13, 14, 16 or 20px, always through a size token. No stylesheet, component style or inline style writes a size of its own.

**The System Face Rule.** The interface is set in the platform's faces on purpose: they cover Chinese and English alike, are there from the first frame and give way to the face a person picks. A downloaded display face would break all three.

**The Known Contrast Rule.** Text in the accent uses the strong shade; the plain accent fills, borders and rings. Text steps back by colour (secondary, quiet, disabled), never by opacity, so its contrast stays a known number.

## Layout

The window is a frame around a sheet. Title bar and activity rail are 40px each; the sidebar (292px) stands beside the rail and folds away to it. The sheet takes the rest and leaves the coat visible on every side, 8px wide to the right and below. On the sheet a hairline parts the main area (at least 400px) from the inspector (322px). Panes fold in 0.28s, and the sheet's edge moves with them.

Density is fixed, because this is a desktop window of at least 1120 by 720px. Controls and grid rows are 28px high; list rows, toolbar groups and search fields 30px. Gaps run 4, 6 and 8px inside a group and 12px between groups. Tables and lists run the full width of the sheet, without page margins.

### Named Rules
**The One Sheet Rule.** Every page of the main area and the inspector lies on the same sheet under the same veil and stays transparent itself. Small parts may have a surface; a page may not.

**The Bare Frame Rule.** Title bar, rail, sidebar and tab strips are transparent over one canvas and never get a tint of their own, because a second layer makes neighbouring strips differ. Colour on the frame belongs to single items and their states.

**The Measured Fit Rule.** Toolbars step down by measuring whether the row still fits: all labels, then secondary actions folded, then icons, then one overflow menu. Actions sit in the row and never float over the search field. When space runs short the inspector folds first, before the main area drops under 780px.

## Elevation & Depth

Depth has three planes: the coat, the sheet on it, and whatever floats. The coat is one picture on one canvas behind the window: `snow-coat` or `night-coat` by default, one cat's fur seen twice, painted by `scripts/build-coat-wallpapers.mjs`. People choose another picture, their own, or none, for each appearance; any picture is dimmed as far as the quietest label on the frame needs to read at 4.5:1. Under the sheet lies a soft copy of it, light and colour without texture, and over the copy one veil of sheet colour whose strength people set (46% by default, 90% when the picture is kept to the frame). Without a picture, coat and sheet are plain colours and the planes stay the same. Shadows are soft, offset and green-black; at night they are black.

### Shadow Vocabulary
- **Sheet** (`box-shadow: 0 1px 2px rgba(13, 38, 36, 0.06), 0 10px 30px -8px rgba(13, 38, 36, 0.16)`): under the content sheet.
- **Floating** (`box-shadow: 0 1px 2px rgba(13, 38, 36, 0.06), 0 12px 32px -6px rgba(13, 38, 36, 0.18)`): menus, popovers, confirmations and notices.
- **Floating Strong** (`box-shadow: 0 2px 4px rgba(13, 38, 36, 0.06), 0 24px 56px -12px rgba(13, 38, 36, 0.28)`): larger dialogs and pickers.
- **Field Ring** (`box-shadow: 0 0 0 3px color-mix(in srgb, var(--wb-accent) 20%, transparent)`): around the field that has the caret.

### Named Rules
**The Floating Tokens Rule.** Whatever floats takes its 1px edge and its shadow from the floating tokens, and its corners from the menu or the dialog radius. Nothing brings a shadow of its own.

**The Quiet Table Rule.** A scrolling table redraws every layer behind it. So behind the rows the interface lays one opaque soft picture and one veil, and nothing more: no translucent panel, no rounded clip, no CSS blur, no animation. Each part of a pane rounds the corners of the sheet it reaches. Measure with `node scripts/perf/grid-scroll.mjs` before and after adding a layer.

**The Solid Edge Rule.** What rows slide under is opaque: grid headers, row numbers, frozen cells, code gutters. A list heading that is part of the sheet (the home list, the SQL library, the days of the change history) is clear at rest and turns to 94% sheet colour with a light blur once rows pass beneath it.

## Shapes

Corners grow with the thing they belong to: 4px for a button inside a group, 5px for a menu entry, 6px for controls, fields and sidebar rows, 7px for tabs, 8px for toolbar groups and search fields, 10px for menus and notices, 12px for the sheet, 14px for dialogs. Pills (999px) are for small complete things: the home tab, kind tags, switches, counters. Grid and list rows are square and run edge to edge, parted by hairlines. Icons are line drawings of one thin stroke in the colour of their text. On the sheet, the one shaded, painted form is the eye.

## Components

Feedback takes 120 to 240ms and eases out; menus and dialogs ease in and close at once. With reduced motion the state still changes and nothing travels.

### Buttons
- **Shape:** quiet plates, gently rounded (6px), at least 28px high, hairline border, 4px 12px inside.
- **Primary:** Teal Control with a white label and no visible border. A destructive one is filled with `danger-control`, gets darker on hover, and its confirmation starts with the focus on Cancel.
- **Hover / Focus:** plate and border change in 0.15s; keyboard focus is a 2px accent outline 1px outside; pressed shows Teal Glass.
- **Toolbar Group:** related actions share one plate (30px high, 8px corners) parted by hairlines; under the pointer a line icon and its label turn Strong Teal on Teal Glass.

### Chips
- **Style:** pills in Teal Glass with Strong Teal text at 11 to 12px. They only label kinds and tags; choosing between a few options is a segmented control, a faint track with the chosen option as a raised plate.

### Cards / Containers
- **Corner Style:** dialogs 14px, menus 10px, grouped settings rows 8px with a hairline border.
- **Background:** dialog and menu surfaces, nearly opaque, with the floating shadows; a dialog dims the window behind it.
- **Menu Entries:** a line icon, a label and, at the right in quiet text, the key that does the same; hover is Teal Glass. On macOS menus take the system's manner, with tighter corners and a filled highlight.

### Inputs / Fields
- **Style:** hairline border, field surface, 6px corners; search fields are 30px high with 8px corners and a line icon.
- **Focus:** the border takes the accent and the soft ring stands around it.
- **Switch:** a 30 by 18px pill; off is the text colour at 18%, on is Teal Control.

### Navigation
- **Tabs:** bare on the coat, 32px high, the name over its source. The current tab is teal glass: a 10% tint (16% at night) with an accent edge and Strong Teal text at 650; in a pane without focus the tint drops to 6%. The home tab is an 88 by 28px pill, outlined at rest.
- **Sidebar Rows:** bare text; hover is Teal Glass with a faint accent edge, so the fur shows through. The current database has a stronger tint (13%, 22% at night), a steady ring and weight 650, so it never depends on colour alone. The rail beside them holds 30px line-icon buttons, named by a tooltip.

### Data Grid and Lists
- **Rows:** 28px in the grid, with a faint zebra and 38px row numbers under a header at weight 650; 30px in lists, where the whole row answers (7% accent on hover, 13% when selected; 9% and 18% at night) and shows its actions on hover, selection and keyboard focus. Over a light picture plain grid cells carry a thin white tint.
- **Selection:** a 2px accent frame with a 6px square fill handle; a range fills with Teal Glass; the row and column of the cell carry a light tint that people can recolour.
- **States:** NULL is a faint tint with the word in mono, a found value has Found Amber behind it, an unsaved row is ochre, a failed cell red.

### Database Eye
A drawing of a database's tables, made by `src/workbench/utils/databaseIris.js`.
- **Reading:** each bundle of fibres is one table, by name clockwise from the top; the nearer the rim it ends, the more data it holds; the few tables that changed last are amber. Hue and grain come from the database's name, or from a colour someone gave it.
- **Places:** 232px in the inspector beside a database home, 32px beside the name, 26px in the label shown when work moves to another database, while one light runs once along the sheet's left, top and right edges. Pointing at a table in the list or in the eye lights it in both.
- **Behaviour:** the pupil is a slit by day and wide at night. The lids open once, the pupil widens a little while a table is pointed at, and then the eye is still. An empty workspace shows it asleep between its lids.

### Named Rules
**The Eyes Are Data Rule.** An eye shows a database's tables, a colour theme to pick, or the doze of an empty place. It is never an ornament, and nothing in it keeps moving.

**The Paint Once Rule.** Whatever costs time to draw is drawn once, after the frame it appears in: small eyes right after it, portraits and the soft copy at the next quiet moment. No page, list or table waits for them.

## Do's and Don'ts

### Do:
- **Do** leave the background of a new page transparent and let the shared sheet carry it.
- **Do** give a new colour its light and its dark value, then run `src/workbench/themeContrast.test.js` (every theme in both appearances: main text 7:1, other text 4.5:1, disabled 3:1), `src/workbench/typographyTokens.test.js` and `src/workbench/workbenchCssPolish.test.js`.
- **Do** show state with more than colour: an edge, a weight, an icon or a word.
- **Do** bring usable rows first and let eyes, counts and soft copies follow.
- **Do** keep feedback between 120 and 240ms and give every movement a still version for reduced motion.

### Don't:
- **Don't** tint the title bar, the rail, the sidebar or a tab strip.
- **Don't** use amber for keys, favourites, settings or decoration.
- **Don't** set text in the plain accent, and don't fade it with opacity.
- **Don't** put a rounded clip, a translucent layer, a CSS blur or an animation around or behind a scrolling table.
- **Don't** give a menu, popover or dialog a shadow, edge or radius of its own.
- **Don't** use an eye as ornament, and don't keep one moving.
