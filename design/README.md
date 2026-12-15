# Jerry UI design

The visual source of truth for Jerry's UI. The PRD says **what** Jerry does; this design says **how it looks**. When building a screen, match this design for layout, sizes and colors, and the PRD for behavior and shortcuts.

- **Live canvas (editable source):** https://claude.ai/artifact/SyhnbNFneF1wHCtgTWaB76 ("Jerry — Main Window", Design canvas)
- **Local snapshot:** `design/project/` (pulled 2026-11-01, version `1793480700-8711`). Re-pull after canvas edits so the copy doesn't drift.
- **Tokens for the app:** [`tokens.css`](tokens.css): light/dark/compact as CSS variables (`--jerry-*`), mapped into Tailwind 4 `@theme` in `src/app/styles.css` (Tech PRD: "Design tokens as CSS variables"). The app switches them with attributes on `<html>`: `data-theme`, `data-density`, `data-accent` (Jerry's six colors) and `data-backdrop="mica"` (Mica areas turn transparent); "Match Windows" sets `--jerry-accent-base` / `--jerry-accent-base-dark` from the Windows accent (AccentDark1 / AccentLight2).

The `.dc.html` files are Design Component pages: they render only inside the canvas (they need its `support.js` runtime). Read them as reference markup, not as code to ship. All colors in `Main.dc.html` come from the `c` object in its `renderVals()`, sizes from `d`.

## Artboards

| File | What it shows | Size |
| --- | --- | --- |
| `Main.dc.html` | Main window, light, comfortable rows, details view. The only real artboard: the next four mount it with different props. | 1440×900 |
| `Dark.dc.html` | `Main` with `theme="dark"` | 1440×900 |
| `Compact.dc.html` | `Main` with `density="compact"` | 1440×900 |
| `Palette.dc.html` | `Main` with `overlay="palette"` (command palette open) | 1440×900 |
| `Grid.dc.html` | `Main` with `view="grid"` (thumbnail grid in the left pane) | 1440×900 |
| `Settings.dc.html` | Settings window, Appearance page | 960×640 |

`Main` props: `theme` light|dark · `density` comfortable|compact · `view` details|grid · `overlay` none|palette · `accent` color (#005FB8, #0F7B74, #5B5FC7, #4A5560).

## Look

Windows 11 Fluent: Mica window background, light content panes, 4 px control radius, 8 px flyout radius, Segoe UI Variable, monochrome line icons (16 px, 1.2 stroke) with colored file-type icons. Accent is used **only** for selection, progress, focus and the active-pane bar.

- **Font:** `'Segoe UI Variable Text', 'Segoe UI', system-ui, sans-serif`. Body 13 px (12 px compact), line-height 1.35. Secondary text and table cells 12 px, captions/kbd 11 px, preview title 14/600, settings page title 28/600, palette input 15 px.
- **Numbers** (dates, sizes, progress): `font-variant-numeric: tabular-nums`. Date format `DD.MM.YYYY HH:mm`.
- **Icons:** inline stroke SVG on a 16×16 viewBox. Folder = two-tone yellow (#D9A21B back, #FFC83D front). Documents = white page with a colored letter badge: DWG `A` #A4262C, PDF `P` #C4314B, XLSX `X` #107C41. Images = blue photo glyph.

## Main window layout (1440×900)

Top to bottom:

1. **Title bar, 40 px.** App mark + "Jerry" over the sidebar (232 px). Then the tab strip **split at the pane divider**: left-pane tabs (460 px) | 1 px divider | right-pane tabs (459 px). Tabs 32 px tall, active tab 168 px wide on the `bar` color, inactive 140 px, top radius 8 px, 16 px icon + 12 px label + 24 px close button. Pinned tab = 40 px icon-only with a pin glyph. `+` new-tab button 28 px. Caption buttons 46×40 at the right.
2. **Body**, three columns:
   - **Sidebar, 232 px**, on Mica. Header row 40 px (collapse sidebar, settings). Sections: Favorites (collapsible, with sub-groups "Insta" and "TSGroup" as 11 px captions), Recent, places (Desktop, Downloads, Documents, Pictures, OneDrive), Drives (name, free space, 4 px usage bar; bar and text turn red at ≥90 % used), Network, Recycle Bin. Items 28 px (24 compact), selected item gets `navSel` fill + 3×16 px accent pill on the left edge.
   - **Two panes, 460 + 1 + 459 px.** Each pane: toolbar block on `bar` (padding 6/8/8): row 1 = Back, Forward, Up (30 px buttons), breadcrumb address bar (30 px, current segment bold, refresh at the end), command palette button; row 2 = quick filter field (28 px, `Ctrl+F` kbd hint) + Details/List/Grid segmented control. Under the toolbar a **2 px bar: accent on the active pane, `bar` color on the inactive one.** Column header 28 px (Name, Date modified 104 px, Type 84 px, Size 60 px right-aligned). Rows 30 px (24 compact), inset 4 px, radius 4 px.
   - **Preview panel, 288 px**, on `bar`. Header 44 px ("Preview · 1 of 3 selected", open-in-default-app, hide preview). 196 px preview well, page pager, file icon + name (14/600) + type·size, **Open** (accent) and **Open with ▾** buttons, then a metadata list (84 px label column): Size, Pages, Title, Author, Producer, Created, Modified, Location, Tags, Checksum. The file in the well (#70, beyond the canvas frame):
     - Until the file shows, and for types without a viewer, its thumbnail fills the well; after 200 ms the list's 2 px loading bar runs along the well's top. Under the well a 26 px row of 26 px icon buttons and 12 px `text2` text holds a viewer's controls; its place is kept while the file loads.
     - **PDF:** pages under one another, as wide as the well less 10 px on each side, 10 px apart, white paper (`--jerry-paper`, both themes) with a small shadow (`--jerry-shadow-paper`). Row: ‹ "Page 1 of 4" ›. A page that can't be drawn says "This page can't be shown" on `pane`.
     - **Image:** fits the well whole, a small one at its own size. Row: − "25%" +; the percent and a double click switch between fitting and 100%, Ctrl+wheel zooms at the pointer, up to 800%. Zoomed in, the well scrolls and a drag moves the image (`grab` cursor).
     - **Video, audio:** WebView2's own player controls, without download, casting and full screen; no row. A video fills the well's width; a sound plays under its cover or icon. A video whose picture can't be decoded plays its sound: "Only this video's sound can be played here".
     - A file that can't be shown keeps its thumbnail, with the reason under it in 12 px `text2` ("This PDF needs a password. Open it to read it.") and, where it can help, "Try again" in `accentText`.
3. **Transfer panel, 56 px** (shown once a transfer has run for 1 s): copy icon, "Copying 214 items to …" + current file and "item N of M", progress (bytes text, %, 4 px bar), speed + time left, Pause, Cancel, "Queue · 2 ▴". Built in #52, beyond the canvas frame:
   - A ✕ (28 px, "Hide transfers") after "Queue" closes the panel while the transfers go on; a new transfer brings it back. Closed, the **status bar** shows them before the drive's free space: a 16 px copy icon, the percent of all transfers together and a 48 × 4 px bar ("Paused" when none runs); a click opens the panel.
   - **"Queue · N"** opens the other jobs above the row (at most 240 px, then it scrolls): a 40 px line "4 transfers" with Pause all, Resume all and Cancel all as the panel's buttons, then a 44 px line per job: a grip (drag to reorder, or Space and the arrow keys on it), a 16 px type icon in `text2`, "Copying 3 items to Archive" and a 12 px `text2` line (bytes · speed · time left, or "Queued" / "Paused" · files · bytes), the percent over a 160 px bar, and Pause or Resume and Cancel as 28 px icon buttons.
   - A job that ended with failed items, or couldn't start, leaves a **summary** in the row: a 20 px `red` "!" icon, "3 files could not be copied" over "211 files copied to Archive", then Show list (24 px lines above the row: the item's name, why in `text2`), Retry and Dismiss. Closed, the status bar shows its line in `red`.
   - Jobs an earlier Jerry didn't finish (#50) say "Not finished" with Resume and Discard; a job whose drive went away says "Waiting for the drive", Resume disabled until it is back.
4. **Status bar, 28 px:** item count | selection count + size … drive free space | density toggle.

Overlays:

- **Toast** (bottom right, 336 px, 16 px from the right, 96 px from the bottom or 12 px above the transfer panel when its queue makes it taller, radius 8, `shadow`): green check, "Copied 12 files · **Undo**", destination path, dismiss.
- **Update notice** (no canvas frame yet): the toast's card, above the toasts, staying until answered. Bold "Jerry X.Y.Z is available", up to four changes in secondary text, `Later` and `Update` as 30 px dialog buttons. While installing, a 4 px accent bar on `track` instead of the buttons. While transfers run, Update first turns the card into a warning (#52): bold "2 transfers are still running", "Jerry X.Y.Z is available" in secondary text, a 12 px `text2` line saying Jerry closes and they can be resumed after, `Not now` and `Update anyway` (semibold).
- **Unfinished transfers notice** (no canvas frame yet, #50): the update notice's card, above it, staying until answered. Bold "Jerry closed before a transfer finished" (or "… 2 transfers finished"), then per job (up to three, then "and N more") a 12 px line "Copying 3 items to Archive" and a secondary line "1 of 3 files · 8 MB of 24 MB" (`tabular-nums`), and `Discard` and `Resume` as 30 px dialog buttons, Resume semibold.
- **Conflict window** (no canvas frame yet, #51): the palette's dialog (scrim, 640 px at top 96 px, 52 px header with the title and an `Esc` kbd), one question at a time, for the first job in queue order that asks. Title "A file with this name is already there" ("A folder …" when a folder is there; "This file can't go to the Recycle Bin" when Replace found none). Body: "ნახაზი.dwg is already in Archive.", then, without a Recycle Bin, a 12 px `red` line saying Replace deletes for good. Two cards side by side (4 px radius, `stroke` border): an 11 px `text3` caption ("Copying from Projects" / "Already in Archive"), a 64 px box with the file's thumbnail (#67: fitted, never scaled up, 2 px radius, a 1 px `stroke` ring), or the 32 px type icon centered in it where there is none (a folder, a type with no thumbnail, a cloud-only file Windows has none of), the name, the size in 12 px `text2` ("Folder" for a folder) and the date modified in 12 px `tabular-nums`; the newer one's date is semibold `text` with "· Newer". Then the choices the core offers, as full-width buttons (`ctrl` fill and border, 4 px radius): the label semibold, a 12 px `text2` line on what it does, its key as a kbd chip at the end (R Replace, S Skip, K Keep both, N Replace if newer, M Merge). Footer under a `stroke` line: an "Apply to all" checkbox with an `A` kbd, and `Cancel transfer` as a 30 px dialog button. A letter answers, A ticks Apply to all, ↑↓ move between the choices, Enter answers the focused one, Esc cancels the transfer. The focus starts on the first choice, on Skip where Replace would delete for good.
- **Search window** (no canvas frame yet, #66, `Ctrl+Shift+F`): the palette's dialog (scrim, 640 px at top 96 px, 52 px header "Search" with an `Esc` kbd). A 52 px name row: search glyph and a 15 px field ("Names, *.dwg, several words…"). Under it, on 12 px rows with an 80 px `text2` label column: "Search in" as a two-button segmented control (`ctrl` fill and border, 2 px padding, 24 px buttons; the chosen one `navSel` with `accentText`): "Projects and subfolders" | "Whole drive D:"; "Filters" as four 28 px drop buttons (`ctrl` fill and border, value + a 10 px down arrow): Type, Size, Date modified, Items. A menu's choice has a check mark; "Extension…", "Custom size…" and "Date range…" open 28 px fields on the next row (".pdf"; "At least" / "At most" with "10 MB"; "From" / "To" with "DD.MM.YYYY"); a value that doesn't read shows a 12 px `red` line. Recent searches below a `stroke` line: an 11 px `text3` caption, then 38 px rows (palette row height): clock glyph, the name semibold, its filters in 12 px `text3`, a remove button at the end on hover; the row ↑↓ picked gets `sel` and the accent pill. A 36 px footer: `↵ Search`, `↑↓ Recent`, `Esc Close`.
- **Copy / Move question** (no canvas frame yet, #54, `F5` / `F6`): the palette's dialog (scrim, 640 px at top 96 px, 52 px header "Copy to other pane" / "Move to other pane" with an `Esc` kbd). Body: "Copy “ნახაზი.dwg” to Archive?" (or "Move 3 items to Archive?"), under it "Into D:\Archive" in 12 px `text2`. A move that takes a Windows system folder adds a 12 px `red` warning and a checkbox "I understand. Move the system folder anyway." Buttons under a `stroke` line, bottom right, 30 px: `Copy` / `Move` (semibold, disabled until the box is ticked) and `Cancel`. The focus starts on Copy / Move (on the checkbox for a system folder): Enter answers, Esc cancels. A start the core refuses shows the same dialog titled "Couldn't copy" ("Couldn't move", "Couldn't duplicate") with the reason, `Retry` and `Close`.
- **Copy to / Move to window** (no canvas frame yet, #54, `Shift+F5` / `Shift+F6`): the palette's dialog, 52 px header "Copy “ნახაზი.dwg” to…" ("Move 3 items to…"). A 52 px field row: folder glyph and a 15 px field ("Type a folder path, or pick one below"). Under it, groups with an 11 px `text3` caption: "Other pane" (dual mode only), "Favorites", "Recent folders" (a folder listed once); 38 px rows (palette row height): the group's glyph, the name semibold, the path in 12 px `text3`. Typing narrows them by name or path and puts a "Folder path" row with the typed text first; that row is picked when the text has `\`, `/` or `:` or nothing matches, else the first match. The picked row gets `sel` and the accent pill. A path that leads nowhere (or names a file) shows a 12 px `red` line under the field. A 36 px footer: `↵ Copy here` / `↵ Move here`, `↑↓ Folders`, `Esc Close`.
- **Results tab** (no canvas frame yet, #66): the tab shows a search glyph instead of the folder and the name text as its label (tooltip: what, filters, where). In the toolbar the address bar's place holds the search: search glyph, the name semibold, filters and "in Projects" in `text3` (left out when the bar is narrower than 256 px), then "Found 48, searching…" in 11 px `text2` `tabular-nums` and a 24 px Stop button with a `ctrl-border` outline while it runs ("Found 48 in 1.2 s", "Stopped · found 48" after). The count gives way before the search words; Stop always shows. The list gets a **Location** column right after Name, 160 px (`--jerry-col-location-w`), the folder from the searched one down ("Projects\BMW\Drawings"), the full path as a tooltip. The quick filter reads "Filter results"; the empty list says "Searching…", then "Nothing found".
- **Properties** (no canvas frame yet, #74, `Alt+Enter`): the palette's dialog (scrim, 640 px at top 96 px, 52 px header with the item's name, or "3 items", and an `Esc` kbd). For one item, its 32 px icon and the name semibold first. Then 12 px rows with an 84 px `text2` label column, as the preview lists metadata: Type ("2 files, 1 folder" for several), Location ("Various folders" for results from several), Size ("1.2 MB (1,234,567 bytes)" `tabular-nums`; while a folder is counted "Calculating… 3 KB so far" and a 24 px `Stop` button with a `ctrl-border` outline, as the results tab's, uncounted "Not calculated" and a `Calculate` button alike; a `text2` line when folders inside couldn't be read, a `red` line per folder that failed), Contains ("120 files, 15 folders"), Created and Modified (one item), Attributes: Read-only and Hidden checkboxes (accent), indeterminate when only some items have it; Read-only is `disabled` for folders alone, its reason as the tooltip. `OK` (semibold, focused) and `Cancel` as 30 px dialog buttons; Enter is OK, Esc is Cancel. In the Size column a folder being counted shows "…", then its size so far with "…", then its size like a file's; one that failed shows "—" with the reason as the tooltip.
- **Undo windows** (no canvas frame yet, #56): the toast of an Undo is the toast above with "Undone: move of 5 files" ("Redone: …"), red when nothing could be put back ("Couldn't undo the move"); what stayed is its second line (one item with its reason, else "3 items were left as they are"), with "· **Details**" in the action's place. Details opens the palette's dialog (scrim, 640 px at top 96 px, 52 px header "Not everything was undone" with an `Esc` kbd): "3 items were left as they are.", then 12 px lines, the name semibold and the reason in `text2`, scrolling past 240 px, and `Close` as a 30 px dialog button, after `Try again` when an item may come back later. Copies the Recycle Bin can't take ask in the delete window's words ("No Recycle Bin here"): `Delete permanently` (semibold) and `Keep them`, where the focus starts.
- **Command palette** (`Ctrl+Shift+P`): scrim over the window, dialog 640 px wide at top 96 px, centered. 52 px input row with mode chip ("Commands") and `Esc` kbd. Group caption "Commands · 6 matches", 38 px result rows (icon, matched text bold, description in `text3`, kbd chips), selected row = `sel` fill + accent pill. "Recently used" group. 36 px footer: `↑↓ Navigate`, `↵ Run`, `Tab Switch scope`, and prefixes `>` commands, `@` folders, `#` tags.

## States

| State | Look |
| --- | --- |
| Hover row | `hover` fill |
| Selected, active pane | `sel` (accent mixed 14 % into white; 20 % into #1C1C1C in dark) |
| Selected, inactive pane | `selInactive` (neutral gray) |
| Keyboard focus | 2 px `focus` outline, offset −2 px (black in light, white in dark) |
| Drop target (files dragged over it) | 2 px `focus` outline, offset −2 px, and `sel` fill; a whole list only gets the outline. Nothing lights up where a drop isn't allowed |
| Disabled button | icon in `disabled` |
| Hidden/system files | shown dimmed when "Show hidden" is on |
| OneDrive status (right after the name) | cloud outline = online-only · green check outline = on this device · solid green check = always keep · accent sync arrows = sync pending |

## Grid view

Left pane in `view="grid"`: 4 columns, 124 px rows, 4 px gap, 10/8 px padding. Each cell: 92×70 thumbnail area (folders 64×54 icon, drawings as A-series sheet thumbnails, spreadsheets as a sheet preview, photos as image placeholders) + up to two lines of 12 px centered name.

Built (#68) with the `--jerry-grid-*` tokens: the canvas's 4 columns are what a 460 px pane holds, so the column count follows the pane's width (cells at least 104 px wide share it). Where Windows has no thumbnail (folders, most types) the cell shows the 64 px type icon in the thumbnail area. Selection, hover and focus look as on rows, on the whole cell.

## List view

Not in the canvas; built (#68) as Explorer's List: rows of the density's height (16 px icon + name, the row's selection, hover and focus look) in columns that fill the pane top to bottom and scroll sideways. A column is as wide as the longest names need, 160–360 px (`--jerry-list-col-min-w`, `--jerry-list-col-max-w`), 4 px apart, 4 px padding around the list. No column header.

## Settings window (960×640)

Own title bar (40 px, minimize + close). Left nav 260 px with "Find a setting" search and sections: General, Appearance, Panes & tabs, Keyboard, File operations, Preview, Integrations, About (selected = `navSel` + accent pill). Content on #F9F9F9 with a 28 px page title and setting cards (white, 1 px #E5E5E5, radius 4, padding 14/16; icon, label + 12 px description, control on the right). Appearance shows: App theme (Use system setting), Accent color (Match Windows + 6 swatches: Blue #005FB8, Teal #0F7B74, Indigo #5B5FC7, Graphite #4A5560, Plum #8A3B7A, Rust #A4432A), Row density (Comfortable · 30 px / Compact · 24 px with a live sample of hover, selected and focus rows), Mica background (on), Show folders first (on), Show hidden and system files (off). Toggles are 40×20 Windows switches.

## Density

| | Comfortable (default) | Compact |
| --- | --- | --- |
| File row | 30 px | 24 px |
| Sidebar item | 28 px | 24 px |
| Base font | 13 px | 12 px |
| Drive item padding | 6 px | 4 px |

## Design ↔ PRD differences (settled 2026-11-01)

The PRD decides behavior and shortcuts; the design decides looks. Where the mockup disagrees with the PRD, build what the PRD says.

Added to the PRD from the design:

- Shortcuts: `Shift+F5` / `Shift+F6` Copy to… / Move to…, `Ctrl+Alt+C` copy name, `Ctrl+Alt+D` toggle density, `Ctrl+F9` Compare panes.
- **Compare panes** (v1.0): highlights newer and missing files across the two panes and can select them; the user copies with `F5`. Jerry never copies or syncs on its own.
- Command palette prefixes: `>` commands (default), `@` folders. `Tab` switches scope.
- Accent default = Windows accent ("Match Windows"), or one of the 6 Jerry colors. Mica background setting, on by default.
- Preview metadata includes document title, author and the file's own Windows Tags property (read-only).

Where the mockup is wrong and the build follows the PRD:

1. **View switch** is `Ctrl+Shift+1/2/3`, not the mockup's `Ctrl+1/2/3` (`Ctrl+1…9` switches tabs).
2. **Refresh** tooltip should read "Refresh (Ctrl+R)"; `F5` copies to the other pane.
3. **No tags:** drop the palette's `#` tags prefix. The preview's Tags row shows only the file's own Windows property.
4. **No "Copy newer files to other pane"** (`Ctrl+Shift+F5`): sync is out of scope. Compare panes + `F5` covers it.
5. **Font size** (PRD Appearance setting, default 100 %) still needs a control on the Settings screen.
6. **Checksum** and **Producer** rows in the preview metadata aren't in the PRD: the build leaves them out. It adds **Dimensions** (an image's or a video's size in pixels), which the PRD lists.

Where the mockup breaks its own rules, and the build follows the rule:

1. **App mark** in the title bar is filled with Jerry blue (`--jerry-brand`, the app icon's tile), not the accent: the accent is only for selection, progress, focus and the active-pane bar.
2. **Caption buttons** use Windows' own glyphs (Segoe Fluent Icons, Segoe MDL2 Assets on Windows 10) and Windows 11's hover colors (`--jerry-subtle-hover`, `--jerry-caption-close`), which the canvas doesn't draw.
3. **Preview's Open button** is the primary dialog button (semibold on `ctrl`), not filled with the accent, for the same reason.
