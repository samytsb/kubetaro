# Design system: Triage

> History since 2026-12-24: every screen follows [DESIGN.md](../../../DESIGN.md) at the root
> of the repository, which wins on sizes, letters, colours and places. This file still says
> what the parts of a screen are and which words they hold, where the root file does not.
> Paths in code font below start at the root of the repository.

The design tokens of Kubetaro. The visual direction is **Triage**
([`docs/design/triage/direction-a-triage.html`](direction-a-triage.html),
open a frame with `?f=1` to `?f=7`; the same frames as `a-1.png` to `a-7.png`, 1440 x
900), approved on 17/11 over the Vercel-like "Console" and a second Aurore, and
replacing **Aurore** (16/11), now history: its mockups stay in
[`docs/design/aurore/`](../aurore/) as the record. Triage is calm and flat:
a near-black window behind the sidebar, the content in an inset panel one step
lighter, white hairlines, one indigo accent, and color only where something is wrong.

- **Single source**: the `kd-tokens` crate ([`crates/tokens`](../../../crates/tokens)). The
  Dioxus UI reads it as CSS custom properties (`kd_tokens::css_root`) and never writes
  a color or a duration literal; one-off alphas are `color-mix()` of a token. Shared
  sizes come from token variables; a size used by one component only is still a px
  value in the stylesheets or in a few inline styles.
- **Scope**: dark theme only. The light palette keeps its previous values where a token
  kept its meaning, compiles and stays tested (the light theme is planned for v0.2).
- **Text**: always from `kd-catalog`, never hard-coded in a UI, in the language of the
  UI: English by default, French, Spanish, German or Brazilian Portuguese from the
  language button of the sidebar foot. A layout leaves room for longer languages
  (German runs longer than English): labels truncate or wrap, they do not push a
  control off its row.
- **Flat**: no gradient, no glass (`backdrop-filter`), no glow, no lifted card. Hover
  is a white wash; elevation is a surface step and a drop shadow on what floats
  (popovers, dialogs, drawers, tooltips). The one exception is the fade of the last
  24 px of the scrolled "Why?" above its actions row, an opacity mask (nothing
  painted).
- **Kept**: text 4.5:1 on every surface, marks and focus ring 3:1
  (`crates/tokens/tests/contrast.rs`), visible focus ring, reduce motion, unchanged
  keyboard navigation, no donut.

The order of the redesign is in the implementation brief (step 1, tokens and the
window shell; step 2, the command palette and the shortcuts sheet; step 3, the lists
with their saved views and filter tokens; step 4, the detail drawer and its logs; step 5, the shared "Why?"; step 6, the Issues screen; step 7, the first
launch and the context picker; all in this document). The app opens on the Overview
after a context is picked, at launch and after each pick.

## Colors

CSS names are the custom properties; Rust names the fields of `kd_tokens::Palette`.

### Surfaces and lines

| CSS | Rust field | Dark (Triage) | Use |
|---|---|---|---|
| `--win` | `win` | `#0B0C0E` | the window behind the sidebar (and its foot) |
| `--app` | `app` | `#111215` | the inset main panel: main bar, pages, docked drawer, flat cards |
| `--raised` | `raised` | `#17181C` | drawers, menus (language, "⋯", "⋮"), selects |
| `--pop` | `pop` | `#1B1C21` | dialogs, the palette, popovers, tooltips |
| `--line`, `--line-strong`, `--line-3` | `line`, `line_strong`, `line_3` | white 6.5 %, 10 %, 16 % | separators and table rows, control rings, the chain rail |
| `--hover-wash`, `--selection-wash` | `hover_wash`, `selection_wash` | white 3.5 %, 6 % | hover; the selected row or entry (with a 2 px `--accent` bar) |
| `--well` | `well` | black 25 % | mono boxes: raw messages, YAML, log lines, the diagnostic report |
| `--scrim`, `--popover-shadow-color`, `--popover-ring` | `scrim`, `popover_shadow`, `popover_ring` | `#050507` 62 %, black 60 %, black 40 % | dialogs and popovers (`--popover-shadow`: ring + 0 24 px 80 px) |

### Text and accent

| CSS | Rust field | Dark | Note |
|---|---|---|---|
| `--text` | `text_primary` | `#E4E5E9` | names, values, titles |
| `--text-2` | `text_secondary` | `#A2A5AE` | cells, labels, nav entries, the Running status |
| `--text-3` | `text_tertiary` | `#81858F` | headers, hints, counts, the neutral chart series; never on a tinted row |
| `--link` | `link` | `#A9B0FF` | links, YAML keys, the name link of a row |
| `--accent` | `accent` | `#6F7BF7` | selection bar, active marks, search caret (not text) |
| `--focus-ring`, `--focus-halo` | `focus_ring`, `focus_halo` | the accent, accent 16 % | 2 px ring, 2 px offset; a 3 px halo around a focused field |
| `--btn-bg`, `--btn-text` | `button_bg`, `button_text` | `#5965E8`, white | primary button: a deeper accent, so that its white text reaches 4.5:1 (4.7:1; on `#6F7BF7` it would be 3.6:1) |
| `--critical-tag-bg`, `--critical-tag-text` | | red 16 %, `#FFB4B6` | "Cause racine" tag |

No token is named after a context (`prod-*`, `env-*`): every context is treated as
production, and none carries a label or a colour of its own. The look-alike chip
(`--warning-text`, no fill) is tested on every surface and on the highlighted and
hovered rows of the picker and the palette (`look_alike_chip_on_every_surface`).

### Statuses and charts

| CSS | Rust | Dark | Use |
|---|---|---|---|
| `--critical`, `--critical-text`, `--critical-wash` | `critical`, `critical_text`, `critical_wash` | `#F2555A`, `#FF8589`, red 10 % | status only: dots, failing counts, a critical banner (with a 2 px bar), the cause border |
| `--warning`, `--warning-text`, `--warning-wash` | `warning`, `warning_text`, `warning_wash` | `#F0B232`, `#F5C661`, amber 10 % | status only: dots, watch counts, the stale watches chip, warning banners |
| `--good`, `--good-text` | `good`, `good_text` | `#3FB27F`, `#5CC895` | the status dot only (a Running row stays `--text-2`); "Copié" |
| `--on-good` .. `--on-critical` | | `#111215` | counts drawn on status fills |
| `--s1` .. `--s5` | `series_1..5`, `ChartColor::Series1..5` | `#4EA7FC`, `#8B93F8`, `#E07BB4`, `#3A8FD9`, `#D2559A` | chart series (Pending, CrashLoopBackOff, ...) |
| `--grid`, `--axis`, `--meter-track`, `--cell-none` | | white 5 %, 12 %, 7 %, 7 % | recessive chart grid, base line, gauge tracks, empty cells |

Charts are flat: the neutral series (healthy totals, successful syncs, Ready nodes,
Bound claims) in `--text-3`, the bad ones in the status colors, the others in the
series colors; lines 1.5 px, areas a flat 14 % fill, no gradient, no glow, no end dot.

Contrast rules (`tests/contrast.rs`): every text color reaches 4.5:1 on the four
surfaces, `--text-3` included (5.30 / 5.07 / 4.80 / 4.60 on `--win` / `--app` /
`--raised` / `--pop`); the accent 5.2:1 on `--app`; text on its component background
(button, tag, mono box, status wash, status fill, selection) 4.5:1; text on tinted rows
uses primary, secondary or status text; the focus ring and the accent reach 3:1 on
every surface; every chart color 3:1 on the main panel (`LABEL_REQUIRED` lists the
light-theme exceptions, which carry a text label).

## Typography

The system fonts first: SF Pro Text for the UI at 13 px, SF Mono for names, hosts,
numbers in code and raw messages at 12 px. Off macOS, where they do not exist, the
bundled Inter Tight and JetBrains Mono take over: both are variable fonts in
`crates/tokens/assets/fonts/` (SIL OFL 1.1, provenance in its `README.md`), loaded
with a weight range (`@font-face { font-weight: 100 900 }`); `kd_tokens::font_plan()`
writes the families (`-apple-system, "SF Pro Text", BlinkMacSystemFont, "Inter Tight",
system-ui, sans-serif` and `"SF Mono", ui-monospace, "JetBrains Mono", Menlo,
monospace`) and leaves out a bundled family whose file is missing.

| Size | Token | Use |
|---|---|---|
| 11 px | `FONT_SIZE_XS` | keycaps, tags, axis ticks, raw message box |
| 12 px | `FONT_SIZE_SM` | secondary text, legends, counts, captions, mono names in tables |
| 13 px | `FONT_SIZE_MD` | body, sidebar, buttons, the main bar title (semibold) |
| 15 px | `FONT_SIZE_LG` | dialog titles, the object name of a panel (mono) |
| 17 px | `FONT_SIZE_TITLE` | a title sentence: the chain title, an issue title (semibold) |
| 20 px | `FONT_SIZE_XL` | the object name of a detail (mono), KPI values, the ring value |

Weights 400, 500, 590 (the semibold of SF Pro). Line height 1.45 (headings 1.25).

## Spacing and sizes

4 px base: `space(n)`, `SPACE_1` (4) to `SPACE_8` (32). From `kd_tokens::layout`:

| Token | Value | Token | Value |
|---|---|---|---|
| `SIDEBAR_WIDTH` | 236 | `SIDEBAR_TOP_HEIGHT` (traffic lights) | 44 |
| `MAIN_INSET` (top, right, bottom) | 8 | `MAIN_BAR_HEIGHT` | 46 |
| `SWITCHER_HEIGHT` | 34 | `NAV_ITEM_HEIGHT` | 28 |
| `CONTENT_PADDING` | 16 | `SECTION_GAP` | 12 |
| `TABLE_ROW_HEIGHT` | 34 | `TABLE_HEADER_HEIGHT` | 32 |
| `FILTER_BAR_HEIGHT` | 44 | `ASSISTANT_WIDTH` (`--assistant-w`) | 440 |
| `CONTROL_HEIGHT`, `BUTTON_HEIGHT` | 28 | `KEYCAP_SIZE` | 18 (on white 7 %) |
| `CONTEXT_PICKER_WIDTH` (`--picker-w`) | 720 | `ICON_BUTTON_SIZE` | 24 |
| `CONTEXT_PICKER_TOP` (`--picker-top`) | 92 | `CONTEXT_PICKER_ROW_HEIGHT` (`--picker-row-h`) | 54 |
| `DETAIL_SIDE_WIDTH` (`--detail-side-w`) | 330 | `LOG_LINE_HEIGHT` (`--log-line-h`) | 22 |
| `ISSUE_PANE_WIDTH` (`--issue-pane-w`) | 452 | `ISSUE_ROW_HEIGHT` (`--issue-row-h`) | 44 |
| `GROUP_HEADER_HEIGHT` (`--group-h`) | 34 | | |

`main_panel_width(window)` and `main_body_height(window)` give the size of the pages
inside the main panel. Radii: 6 to 8 for controls (`RADIUS_MD`, `RADIUS_LG`), 10 the
main panel (`RADIUS_PANEL`), 12 dialogs, popovers and menus (`RADIUS_XL`), 4 keycaps and
tags. Breakpoints: window 1100 x 700 minimum, the issue pane docked beside the issues
from 1280 px (`PANE_DOCKED_MIN_WIDTH`, `pane_docked`), over them below.

## The window

- **Sidebar** on `--win`, full height. Its top 44 px hold the macOS traffic lights and
  drag the window. Then the **context switcher** (a letter mark, the context name, two
  chevrons; it opens the context picker, and stays usable over the
  dialogs; before a first pick it reads "? No context" in `--text-3`),
  **"Search or run…"** with its ⌘K keycap (it opens the command palette; the label fits
the 216 px row in every language), and
  the **tree** (as Lens), one section per kind category in this order: **Cluster**
  (Overview, the landing view after a context is picked; **Issues**, its open count in
  critical text when one is Critical, else in warning text; then Nodes, Namespaces,
  Events, APIServices, FlowSchemas, PriorityLevelConfigs), **Workloads** (Pods
  first), **Config**, **Network** (its kinds, then **Port-forwards**, the page of the
  running forwards), **Storage**, **Access control**, and **Custom resources** last
  (the CRDs, then one caption per API group in mono `--fs-xs` `--text-3`, folded until
  opened). Each screen has one entry: the ExternalSecrets entry opens the External
  Secrets view, the Applications and Certificates entries their tables. An entry reads
  the plural Kubernetes kind, in English; a name too long for the row has a short form
  (HPAs, CRDs, CSRs, MutatingWebhookConfigs, ValidatingWebhookConfigs,
  PriorityLevelConfigs). A kind the cluster does not serve, or that the user cannot
  list, has no entry; a section without entry is left out. Every section
  starts open; its title (its icon, the category, a chevron on hover) folds it, and the
  folds last for the session. A folded section or group still lists the entry of the
  screen shown. Section titles and entries are 28 px with no gap, `--space-2` between
  two sections; the entries line up under the label of their title (32 px in). The
  keyboard cursor walks the section titles, the captions of the API groups and the
  entries shown (Enter opens or folds a section or a group, ← folds, → opens). An entry shows its failing count in critical text, or
  its watch count in warning text (a degraded Deployment, a NotReady node and a pending
  claim are to watch), from what the app already reads (the Applications and the
  Certificates from their periodic readings); Port-forwards the number running in
  `--text-3` (in `--warning-text` with the sync icon at 11 px before it while one
  reconnects); a folded section or group adds up the counts of the entries it hides;
  nothing otherwise. Icons are `--text-3`, the active entry `--text` on the selection
  wash; no icon has a color of its own. No "Pinned", no "Add-ons": one tree.
- **Sidebar foot**: the **Assistant** entry on top (the chat icon and its ⌘J keycap; it
  opens and closes the assistant panel, active while the panel is open; not a stop of
  the keyboard cursor), then the connection ("● Connected" with the user on the line under it,
  in mono, an AWS ARN cut to its resource such as `role/platform-oncall`; or the state
  of the connection with a sync icon and "Cancel" on the line under it; each line ends
  with an ellipsis, whole in the tooltip), a globe button for the language (its
  listbox opens upward, locked during a protected action) and "⋯" (a menu with
  "Assistant settings…" and "Diagnostic report…"); the last notice of the host above them.
- **Main panel** on `--app`, inset by 8 px at the top, right and bottom, radius 10, a
  1 px `--line` ring. Its **main bar** (46 px, a drag area but its controls) is one
  component for every screen: the title and the object count ("Pods 50 000"; "120 /
  50 000" on a list while a filter hides rows, "Shown: 120 of 50 000" in its tooltip)
  on the left, the dashboard's range switch next to them; on the right the stale watches chip
  (only when there are some), the resync progress and the TLS badge when they apply,
  "Live · HH:MM" (or the connection state), and "Protected" with its lock (its tooltip:
  "Viewing changes nothing · every action asks for a confirmation").
  In a narrow window the title and the informational items give up their width with an
  ellipsis; "Protected" never does. On a list, the saved views follow the count (see "Lists"). The one
  banner slot sits under it; then the screen, with the detail drawer of a row docked on
  its right from 1280 px or over it below (see "Detail drawer"). The assistant panel is
  a drawer over the right of the screen, above the detail drawer (see "Assistant
  panel").
- **Dialogs** are centred over the main panel, on `--pop` over the `--scrim`. The
  scrim covers the window but four things stay above it: the traffic-light strip (it
  still drags the window), the context switcher, the language button, and the main
  bar, so that "Protected" keeps its full contrast during a protected action (the bar
  is inert there, like the rest of the main panel).
- **Pages** have no page head (the main bar has the title), no key-hint strip, no KPI
  tiles and no chart band: the charts are on the dashboard only.
- **Cards** are flat on the main panel: a 1 px `--line`, radius 8, the hover wash under
  the pointer or the keyboard cursor. **Tables** run edge to edge with row lines; the
  selected row has the selection wash and a 2 px accent bar; status dots are plain.
- **Focus**: the keys of the window are read on `.app`; a focus move whose element is
  gone falls back on `.app`, never on `<body>`.
- **Charts** (the dashboard and the chart kit page): axis labels in 11 px tertiary,
  tabular figures; x labels that would overlap are thinned, a short plot gets two value
  steps, the failure window label reads left of its line near the right edge. Names in
  bar lists use the UI font (namespaces, classes, versions) or mono for object names
  (claims, stores). A tooltip row marker has the tone of its mark (a neutral bar has a
  neutral marker); the tooltip of a bar list row starts under the bar, or further left
  so that it never sticks out of its row.

## Lists (frame A2)

Pods, External Secrets, Argo CD, cert-manager and every generic kind share one layout
(`crates/ui-dioxus/assets/lists.css`):

- **Saved views** in the main bar, after the title and the count: tabs of 26 px,
  padding 0 10, radius 6, 13 px medium `--text-2`; the active one `--text` on white 5 %
  with a 1 px `--line` ring; each count in 12 px `--text-3` (none on "All"). A list
  whose only view is "All" has no tabs. Keys `1` to `4`. The title and the tabs keep
  their width: in a narrow window the informational items of the right group (stale
  watches, TLS, the live state) give up theirs, each text with an ellipsis; a tab is
  never cut through its count.
- **Filter row**, 44 px, a `--line` under it, padding 0 16: the **tokens** (24 px,
  radius 6, a `--line-strong` ring, 12 px; each part 0 7 px apart by a `--line`; the
  name in `--text-3`, the value in `--text`, the chevron or × in `--text-3`): the
  namespace token "Namespace any ▾" (the one namespace picked, or "3 namespaces"; a ×
  once a namespace is picked; one choice for every list, so the same value on Pods,
  External Secrets, every namespaced kind and Issues) and the "Status <view> ×" token
  of a saved view; then the filter field (the
  search icon, "Filter: name, status, app=web…" in 13 px `--text-3`, the text in
  mono 12 px with the accent caret, the `/` keycap right after the placeholder: the
  field is as wide as its placeholder and gives up width with an ellipsis; a halo when
  focused); then the "Columns `c`" button of every list (24 px, radius 6, a
  `--line-strong` ring, 12 px `--text-2`; the hover wash while its popover is open); on
  the right the frozen-order pill and the sort label ("Sorted by severity", 13 px
  `--text-3`, `--text-2` on hover, the whole order in its tooltip).
- **Search**: the same rules on every list and on Issues. A term matches the name, the
  namespace, the status and every column the list can show (shown or hidden), any case;
  `key=value` matches a label exactly, `key` alone a label key; several terms must all
  match. Pods and ExternalSecrets carry their labels for it. A translated word a list
  shows (the state of an ExternalSecret, "En échec") matches as it reads.
- **Namespace popover**: a click on the namespace token, ⌘⇧N on a list or "Choose…" of
  the namespace cap line opens it under the token (the token keeps the hover wash): 260
  px, on `--raised`, radius 12, a `--line-strong` ring and `--popover-shadow`, padding
  4, the transparent catcher of the menus over the window. On top the search field (the
  search icon, "Search namespaces" in 13 px `--text-3`, a `--line` under it; it takes
  the focus), then a listbox (the rows of the choosers, 320 px at most, then it
  scrolls): "All namespaces" first, then one row per namespace in mono 12 px, those
  chosen when it opened first. Each row has a 14 px checkbox (a `--line-strong` ring,
  radius 2; filled with `--btn-bg` and a `--btn-text` check when picked). The keyboard
  row has the selection wash and the accent bar. ↑ ↓ move, Space toggles, Enter,
  Escape and ⌘⇧N close (the focus goes back to the filter field when it had it); a
  click toggles; each toggle applies at once. "No namespace matches" in
  12 px `--text-3` when the search leaves none. The namespaces offered are those of the
  cluster when the user may list them, else the context's default namespace and those
  seen in the rows.
- **Column chooser**: a click on "Columns" or `c` in the rows opens it under the button
  (beside an open drawer too; never under a wide drawer, which hides the list),
  the namespace popover without its search field: "Default columns" first (checked
  while the list shows its default columns), then the name (checked, in `--text-3`,
  "Always shown" in its tooltip: it cannot be hidden), then one row per column in table
  order, each with its checkbox. ↑ ↓ (j k) move, Space toggles, Enter, Escape and `c`
  close; a click toggles; each toggle applies at once and the other columns take the
  room. The default columns: every column of the Pods and External Secrets tables, the
  priority-0 columns of a generic kind (with its namespace when several namespaces
  show). The choice is kept per list for the session; it is not saved yet.
- **Table**: header 32 px (12 px medium `--text-3`, padding 0 10, the first cell 18
  from the edge), rows 34 px with a `--line`, cells `--text-2`, names in mono 12 px
  `--text`; the selected row on the selection wash with a 2 px `--accent` bar on its
  left edge. The columns share the width (`fit_columns`): a narrower table gives up
  columns by priority (Pods: Node, then the text of the Restarts header; ESO: "24 h",
  then the store; a generic kind: its IP columns, then its last ones) before the names
  are cut with their middle ellipsis. The Pods list and the IP columns also give way
  while the longest name drawn (up to 30 characters) would be cut, so at 1 100 px the
  Pod names show whole without Node. A generic column is never narrower than its
  header ("Health Status" stays whole); a name after a severity dot leaves room for
  the dot (one ellipsis, never two). The last track of every list is the "⋮" of its
  rows (36 px: the 24 px icon button, then 12 px so that its dots end where the
  content of the panel ends); the last column keeps the 10 px padding of the cells.
- **Row menu** (`ui::row_menu`): "⋮" at the right end of every row of every list (the
  icon button, `--text-3`; seen on hover, on the selected row and while its menu is
  open, with the hover wash), a right-click on the row, or ⇧F10 (or the context-menu
  key) on the selected row opens the menu of that row: the "⋯" menu of the drawer (on
  `--raised`, radius 8, a `--line-strong` ring and `--popover-shadow`, padding 4, items
  of 30 px with a 14 px icon in `--text-3`), drawn over the rows under the row (over
  it near the bottom of the list), its right edge under the "⋮". Its items are the
  action bar of the object (see "Action bar": the same items, the same disabled
  reasons as tooltip and accessible description), then "Copy name" (and "Copy chain"
  on the lists that show a chain), then a `--line` separator and "Delete…" last, its
  icon and label in `--critical-text`. No keycaps: the keys of the bar act on the
  selected row, not on the row of the menu. One menu is open at a time in the app;
  opening it does not select the row. The keyboard item has the hover wash; ↑ ↓ (j k),
  Home and End move, Enter or Space runs, Escape closes. A click outside closes it.

## Detail drawer (frames A2, A3)

> History since 2026-12-24: the detail opens in the place of its list and follows the
> top-level `DESIGN.md` (rules V4 and D1 to D8 of `docs/behaviour.md`). What follows is
> the drawer as it was, kept for the parts whose words did not change; its width tokens
> are gone.

The detail of one object, every kind (Pods, ExternalSecrets, stores, Secrets and
ConfigMaps, Argo CD Applications, Certificates, the generic kinds), in one drawer on
the right of its list. The list stays visible and usable on its left: the main bar
stays the list's, and j/k in the list move the drawer with the selection. There is no
other layer: no peek, no full page.

- **Frame**: `--drawer-w` (560 px) on `--app` with a `--line` on its left, docked
  beside the list from 1280 px (the list narrows; it slides in with `--dur-panel`);
  below, it lies over the list on `--raised` with the popover shadow (`z-index` 4). Its
  left edge (`.drawer-edge`, 4 px, `col-resize`, a `--line-strong` inset line on hover)
  drags its width between `--drawer-min-w` (440) and `--drawer-max-w` (960), the list
  keeping 400 px; the width lasts for the session and is never saved. "⤢" (or `z`)
  gives the drawer the whole main panel and back: the list is not drawn under a wide
  drawer, and its Overview has its two columns where the drawer docks.
- **Eyebrow**, padding 12 12 0 24: the kind icon, the kind and its namespace in 12 px
  `--text-3` ("Pod · payments"; the namespace is a button that sets the namespace of
  every list, `--text` on hover), then "⤢" and × as icon buttons on the right ("Full
  width (z)", "Close (esc)").
- **Header**, padding 4 24 0: the name in mono 20 px medium (`--fs-xl`), the status
  badge (22 px, radius 6, 12 px medium: red text on the critical wash, amber on the
  warning wash, else `--text-2` on white 5 %, with its dot; "CrashLoopBackOff · 38
  restarts"; a Certificate has its expiry badge next to its `Ready` one, "Expires in
  4d23h", red under 7 days, as in its row), the freshness badge when the source is not
  live; the meta line 6 px under it, 12.5 px `--text-3` with values in `--text-2`
  (names in mono 12 px), items 18 px apart. The Logs tab keeps the name at 17 px
  (`--fs-title`) and the badge, padding-top 14.
- **Actions row**, padding 12 24 0, 8 px apart, wrapping in the drawer: the action bar
  of the object (below), then "⋯" on the right (a menu on `--raised`, opening downward:
  "Copy name", and "Copy chain y" where a chain applies).
- **Action bar** (`ui::actions`, the same in the menu of a row): the kind's own buttons, then
  "Edit ⌘E" (the pencil icon; the YAML tab in edit mode) and "Delete… ⌘⌫" on every kind
  the app lists. A Pod has "Logs l" (off its Logs tab),
  "Shell s" (the terminal icon) and "Port-forward… ⇧F" (the forward icon); a Service, a
  Deployment or a StatefulSet "Port-forward…" (its dialog picks the port; each declared
  port also has its own "Forward…" in the body, see "Overview"). A Deployment, a
  StatefulSet, a DaemonSet, a ReplicaSet or a Job has "Logs l" first, as a Pod. A Deployment, a
  StatefulSet or a ReplicaSet has "Scale…" (a vertical arrow with a head at each end),
  and a Deployment, a StatefulSet or a DaemonSet "Restart…" (an arrow turning back on
  itself), before "Edit". A Node has "Cordon…" (a circle crossed out) or "Uncordon…"
  (a check in a circle), the one of its state, then "Drain…" (an arrow out to a
  corner); a CronJob has "Trigger…" (a lightning bolt), then "Suspend…" (two bars) or
  "Resume…" (a triangle pointing right), the one of its state. None of these has a
  keycap. A Secret has
  none: "Show values" stays in its Keys section. Each is a `.btn` with its keycap.
  "Delete…" is in the danger style of the bar: the plain button face with the trash
  icon and the label in `--critical-text`, the critical wash on hover; the solid red
  button stays the confirmation popup's. A disabled button is the dimmed `.btn` (and
  "Delete…" `--text-3`); its reason is its tooltip and its accessible description, not
  a line of the bar. "⋯" holds the copies only. An owner of the chain (a name-only
  reference) has no button.
- **Tabs**: 36 px, 20 px apart, padding 0 24, a `--line` under the row across the drawer;
  13 px medium `--text-2`, the selected one `--text` with a 2 px `--text` underline
  (radius 2). Why is there only while the object fails, and only on a Pod, an
  ExternalSecret, an Application or a Certificate; it carries a 7 px `--critical` dot.
  A Why tab the user is on stays until another tab is picked, without its dot once the
  object recovers. Events carries its count in 12 px `--text-3`.
- **Overview**: one column in the drawer, padding 16 24: the related objects, the
  properties and the labels come after the main part. A wide drawer where the drawer
  docks has a grid `1fr` + 330 px (`--detail-side-w`), 28 px apart. Sections have a
  12 px medium `--text-2` title and a `--line` rule ("All n" as a `--link` at the end
  of "Latest events"), 18 px apart. The **cause banner** (only from a chain the app
  already holds): radius 8, a 1 px border of `--critical` at 28 %, the critical wash,
  padding 10 12; the cause sentence as its title in medium, a light red (critical text
  mixed with `--text`), the alert icon in `--critical`; the chain in one line (12.5 px
  `--text-2`, names in mono) and two `--link` actions with keycaps. Containers: a 1 px `--line` box each, radius 8, padding 10 12: the name in
  mono 12 px, the role tag, the image in mono 11.5 px `--text-3` (ellipsis), the state
  at the right in its tone ("waiting · CreateContainerConfigError"), the restarts in
  `--text-3`; its ports (rows of `--control-h`, no rule, see Ports); the message in
  mono 11.5 px. Ports (a Service, the Pod template of a Deployment or a StatefulSet:
  a section after the key fields; the ports of a container: rows in its box): one row
  per declared port, rows of 32 px between `--line` rules, `--fs-sm` mono: the
  container of a template port in `--text-3`, the port as kubectl writes it ("http
  80→8080/TCP") in `--text`, "nodePort 30080" in `--fs-xs` `--text-3`; at the right of
  a TCP port the small button "Forward…" (the forward icon, `.btn.small`; dimmed with
  the reason of the bar's "Port-forward…" as its tooltip; no pointer event for 500 ms
  after the detail opened), or, while a forward of that port runs, the 7 px dot of its
  state, its address "127.0.0.1:8080" in mono `--fs-xs` (a `--link` with the external
  icon once Active, `--text-2` while Starting) and the small "Stop" button (the stop
  icon). While it reconnects, the sync icon (12 px, `--warning-text`) takes the place of the
  dot, and a second line in `--fs-xs` says "Reconnecting 42s" (`--warning-text`), then the
  last reason (`--text-3`). A UDP or SCTP port has no button (kubectl forwards TCP only).
  The text lines of
  the ports are not repeated in the key fields. Conditions: rows of 32 px between `--line`
  rules, a grid 150 / 80 / 1fr / 70: the type in mono, the status with its dot, the
  reason and the time in `--text-3`; the message of a condition in its bad state under
  it in 12 px `--text-2`; no section for a kind without conditions. Events: rows of
  32 px, a grid 16 / 130 / 1fr / count / 60 (the count column as wide as the widest
  count of the list in its language, 40 px at least): a warning triangle in `--warning`
  or a check in `--text-3`, the reason in `--text`, the message in `--text-2` (the
  names of objects the app holds as `--link` underlined at 40 %), ×count and the age in
  `--text-3`. Related: rows of 30 px, the kind in a
  `--text-3` column as wide as the longest kind shown (140 px at most,
  `--rel-kind-w`), the name in mono 12 px `--link`, the state at the right in its
  status color without a dot; when both do not fit, the name is cut in its middle down
  to 18 characters, then the state goes under it, right-aligned, on a second line.
  Properties (one grid: the labels in `--text-3` take 96 px and grow to the longest
  one, up to 160 px, a longer one with an ellipsis and its tooltip; values in `--text`,
  names in mono; only the fields shown nowhere else; no section when none is left); Labels as mono 11 px chips with a `--line-strong` ring, radius 5, only when
  there are some. The key fields of a generic kind: names, versions and dates in mono,
  prose in the UI font. The keys of a Secret: the "Keys" section with one small
  button at the right of its title ("Show values", "Reading the values…" disabled,
  then "Hide"); one row per key, its name as a mono chip, and once shown its value under
  it in a mono box (`--well`, an accent ring at 40 %, radius 6, 12 px at the body line
  height, wrapped anywhere, ten log lines high at most, then it scrolls), a "base64"
  tag and its `--text-2` note for a value that is not UTF-8 text, and "Copy" with its
  "Copied · …" status. A refused read is the inline critical banner, with the
  `kubectl auth can-i` command in mono and "Copy command".
- **Events tab**: every event in the rows of "Latest events", each message whole and
  wrapped (the other columns on its first line); in "Latest events" a message keeps one
  line, whole in its tooltip. **YAML tab**: the well
  (`--well`, a `--line` ring, radius 8), mono 12.5 px at 1.6, keys in `--link`, line
  numbers in `--text-3` drawn by CSS counters (not copied). Its bar: the "Read only" tag,
  then on the right "Edit" (small, the pencil icon) and "Copy". In edit mode the tag
  says "Editing" in `--accent` on its 12 % wash, and the right of the bar has "Cancel"
  and "Check…" (small, primary; "Checking…" and disabled while the cluster checks). The
  editor is the same well: the line numbers in a 44 px gutter in `--text-3` (one text
  node, not copied), then the text field in `--text` with an `--accent` caret, no wrap,
  no spell check, as tall as its lines (the drawer scrolls); a focused field gives the
  well the accent ring and the focus halo. Why the last check failed sits between the
  bar and the well: the critical wash (as the delete consequences), the message in
  `--critical-text` medium, what to do, the causes of the server (the field in mono), the `kubectl auth can-i patch` command with "Copy command"
  for a 403, "Reload" where a new read helps, and the code on the right in `--text-3`. A
  draft that changes nothing is a plain note (a faint wash, a `--line-strong` bar). **Why tab** (a failing
  object only): the shared "Why?" (below) in a column of 640 px at most, or "See the
  chain w" before the chain of a Pod or an ExternalSecret was asked for; an Application
  and a Certificate draw it from their detail. The other kinds have no Why tab: their
  owners, children and other relations are in Related, how each is related in the
  tooltip of its kind.

## Issues (frame A1)

> History since 2026-12-24: the Issues screen follows the top-level `DESIGN.md` (its row
> "Issue row") and the rules I1 to I8 of `docs/behaviour.md`. What follows keeps the parts
> and the words that did not change; where a size, a letter or a colour differs, the
> top-level file wins.

`crates/ui-dioxus/assets/issues.css`, the rules in `docs/behaviour.md` (I1 to I7).

- **Main bar**: "Issues", then the tabs "Open n", "Watching n", "Resolved today n" (the
  saved-view tabs of the lists: 26 px, the active one on white 5 % with a `--line`
  ring, the count in `--text-3`).
- **Filter row**: the filter row of the lists (44 px, a `--line` under it) with the
  namespace token and the search field ("Filter by name, namespace, cause…", `/`; the
  search rules of the lists, on the title, the area, the cause and the objects an issue
  names; no column chooser); it stays on top while the list scrolls (sticky, on
  `--app`). The namespaces picked narrow the tabs, their counts and the recent events;
  the search narrows the tabs and their counts, and a search that leaves nothing says
  "No results for “x” · Esc to clear"; the sidebar count stays the one of every
  namespace.
- **Group headers** (34 px, `--group-h`, class `.igh`: `.ghead` is the sibling fold row
  of the "Why?"): white 1.8 % on the panel, a `--line` under them (no ring), padding 0 16 0 18, a 13 px chevron in `--text-3` (turned while folded), the
  label 13 px medium `--text-2`, the count `--text-3`. With the keyboard cursor on a
  header (the list focused), the selection wash and the accent bar.
- **Rows** (44 px, `--issue-row-h`): padding 0 16 0 18, 12 px gaps, a `--line` under
  each, the hover wash; the highlighted row the selection wash and a 2 px `--accent`
  inset bar. The severity icon 16 px: "!" on a `--critical` square (radius 4, 11 px
  800, `--on-critical`), the warning triangle in `--warning`, an eye in `--text-2`
  (watched), a check in `--good` (resolved). The title 13 px medium `--text` (as wide
  as it needs, the first to give way with an ellipsis), the cause in mono 12 px
  `--text-3` with an ellipsis (64 px at least), then at the right (12 px `--text-3`,
  14 px gaps, never shrinking) the chip "N affected" (20 px, radius 10, a
  `--line-strong` ring, 11.5 px medium `--text-2`), the area (108 px, right aligned;
  hidden when the list is under 700 px wide, the pane docked at 1 280 px), the age
  (52 px, tabular), then the "⋮" of the menu of its cause (see "Row menu" under
  "Lists": none when the cause is an owner the app cannot open; the menu opens under
  it). A resolved row has "cleared at … · lasted …" in place of the area
  and the age; a narrow list shows "HH:MM · 2h 41m", the full text in its styled
  tooltip (below, right aligned). A group cut from the list ends with "and
  n more" (12 px `--text-3`, padding 9 18, a `--line` under it). A namespace or a
  search narrowing a tab the host cut ends it with "Only the N issues received were
  filtered: others may be missing" in the same style, and that tab never shows its
  all-clear line or check.
- **Healthy strip** (padding 22 18 6): a check in `--good` and "Everything else is
  healthy" in `--text-2` medium; four stats in one strip (radius 8, a `--line` ring and
  `--line` between them, the hover wash on the ones that open a list): the label 12 px
  `--text-3` (two lines at most in a narrow cell), the value 18 px 590 tabular with
  "/ 50 000" or "was 310" in 12 px `--text-3` (under the value when the cell is too
  narrow), the sparkline at the bottom of the cell, 150 x 22 at most (1.5 px, `--text-3`, `--critical` when worse than
  a day ago); "—" in `--text-3` and a styled tooltip when a reading cannot give it.
- **Recent events** (padding 18 18 16; classes `.ievs` / `.iev`, apart from the
  `.evs` / `.ev` of the detail): the section rule ("Recent events", the line,
  "All events" in `--link`), rows of 32 px (grid 16 / 140 / 1fr / 40 / 52, 10 px gaps,
  12.5 px, a `--line` under each): the warning triangle, the reason, `ns/name` in mono
  11.5 px `--text-3` then the message in `--text-2` (an ellipsis; the whole of both in
  a styled tooltip), ×count and the age right aligned in `--text-3`.
- **Empty states**: a check in `--good` and one sentence in `--text-2` medium (padding
  22 18 0); skeleton rows (white 6 % bars) before the first list; quiet lines in 12 px
  `--text-3` with a lock for a refused source.
- **Pane** (452 px, `--issue-pane-w`; docked from 1280 px on `--app` with a `--line` on
  its left; below, a drawer on `--raised` with the popover shadow): padding 18 20, the
  issue's header drawn as the "Why?" header (eyebrow with its severity icon and "since
  HH:MM · 2h 41m", the title 17 px semibold, "Root cause" / "Affected"), then the shared
  "Why?" (see "Why?"), "See the full why `w`" for an Application or a Certificate (a
  30 px row with a `--line` ring and the `w` keycap), "Check the permission" (the
  section rule, then the command box: padding 8 10, radius 7, a `--line` ring on white
  2 %, a terminal icon in `--text-3`, the command in mono 11.5 px `--text-2` with an
  ellipsis, the whole command in a styled tooltip, a copy icon button; "Copied" floats
  over its top right on `--pop`), and the actions row of the "Why?".

## Why? (the right pane of frame A1)

> History since 2026-12-24: the "Why?" follows the top-level `DESIGN.md` (its layout, the
> row "Link of Why") and the rules R1 to R3 and R9 of `docs/behaviour.md`. What follows
> keeps the anatomy whose words did not change; where a size, a letter or a colour differs,
> the top-level file wins. The rail is the one of the issue pane, of a page under 900 px and
> of a chain of more than four steps.

One component for every object (`ui::why`, its model `why_chain`): the chain of the
core (a Pod, an ExternalSecret), an Argo CD Application, a cert-manager Certificate, and
the one node of a cause the chain does not cover (a Deployment, a Node, a claim; an
Application or a Certificate before its detail is read). It is the Why tab of the
detail drawer and the pane of the Issues screen (under the issue's own header; padding
14 20 there). In the Why tab of a drawer, it never offers to open the object of that
drawer.

- **Scroll and its end**: one scroller above the actions row. Its last 24 px fade (an
  opacity mask over the content only: the actions row, "Copied" and the menu stay
  sharp), and the content ends 24 px above the rule of the actions, so at the end of
  the scroll the last line stops where the fade starts. The keyboard focus (j/k) is
  brought above the fade, never into it.

- **Header**: the eyebrow in 12 px `--text-3`: a 16 px severity box (radius 4; "!" on
  `--critical` in `--on-critical` for Critical, the warning triangle in `--warning` for
  Needs attention), "Critical · since 06:05"; the cause as a sentence, 17 px
  (`--fs-title`) semibold, letter-spacing -0.012em, its object names in mono; a
  key/value block (labels of 96 px in `--text-3`, wider up to 150 px for a long label
  such as "CertificateRequest"; in German, Spanish and Portuguese, in the Why tab of the
  detail with facts, one label column shared by the header and the facts blocks: 136 px
  in German, 120 px in Spanish and Portuguese; values in `--text`, 12.5 px, 6 px apart,
  18 px under it): "Root cause" (or "Probable cause") in mono `Kind ns/name`,
  "Affected" ("5 objects · 3 Pods · 3 CreateContainerConfigError").
- **Section rule**: "Why" in 12 px medium `--text-2`, a `--line` rule, the live
  indicator at its right (a 7 px dot, `--good` when live) for a chain of the core.
- **Trace**: padding-left 26 px, one rail of 1 px `--line-3` (left 7, top 10, bottom
  26). Points of 15 px (top 3, 1.5 px ring on the surface): `--line-3` by default; a
  failing node ringed `--critical` or `--warning`; the cause filled `--critical` with a
  3 px halo of `--critical` at 18 % (a warning cause stays ringed); the start ringed
  `--text-2`; a probable or absent node dashed. No card and no border around a node.
- **Node**, 6 px apart: line 1, 8 px gaps: the kind icon 13 px and the kind in 12 px
  `--text-3`, the tag (10.5 px semibold, radius 4: "Root cause" in
  `--critical-tag-text` on `--critical-tag-bg`, or as "Probable cause" on an amber node,
  "Probable cause" in `--warning-text` on `--warning-wash`, "Start · +2 Pods" in
  `--text-2` on white 7 %), the state right
  aligned (12 px, capitalized, each part in its own tone: `--critical-text` or
  `--warning-text` when it fails, `--text-2` when fine, " · " in `--text-3` between
  two parts: "Synced · Degraded"). The line wraps rather than cut the state: after a
  long kind and its tag, the state moves whole to its own line, still at the right.
  Line 2 `ns/name` in mono 12 px; line 3 one sentence in 12.5 px `--text-2` (none on
  the cause of a chain of the core when it would repeat the headline). The raw box only
  on the cause: margin-top 7, padding 8 10, radius 6, `--well`, a `--line` ring, mono
  11.5 px, the head line in `--text-3`, the message in `--critical-text` (`--text-2`
  when the node is fine), 6 lines at most (R1). Any other raw message is the tooltip
  of its node (the chart's tooltip: `--pop`, `--line-strong` ring, popover shadow;
  mono, its head line in `--text-3`), on hover and on the node the user moved the
  keyboard cursor to while its pane has the focus (never on the default cursor alone).
- **Edge**: an arrow 12 px and its name, 11.5 px `--text-3`, margin 6 0 10. A group
  header (the folded siblings, "+2 more resources out of sync") is a 1 px `--line`
  button with its chevron, as wide as the trace.
- **Under the trace**: the issuance under way of a Certificate that is its own cause
  (a rule "Issuance under way" as the section rule, 18 px above it; the `Issuing` line
  in 12 px `--text-3`; a second trace drawn like the first, without a cause), "Other
  leads (n)" (R2), the quiet notes in 12 px `--text-3` (an Argo CD condition that is
  not the cause: "Argo CD also reports …"), then a key/value block with its own rule
  ("Where it comes from" of an Application, "Certificate" of a Certificate). A synced
  and healthy Application, or a Certificate ready and far from expiry, has no trace:
  one line in `--text-2` with a check in `--good`.
- **Actions**: one row at the bottom (padding 12 20, a `--line` above): "Open <kind> ↵"
  primary (a long kind ends with an ellipsis, its ↵ kept; no ↵ on a quiet "Why?",
  where Enter has no node; not drawn in the Why tab of the object it would open), "Copy chain y", and "⋯" on the right: the menu ("Copy as
  JSON", "Open a shell s" with its disabled state and reason). The buttons never
  shrink below their label. "Copied to the clipboard" (`--good-text`) floats over the
  top right of the row, on `--pop` with a `--line-strong` ring, never in the row; in the
  detail Why tab it stands in the row, after the buttons, without a ground.
- **Detail Why tab**: the same component in a column of 640 px of text, with 12 px
  more at its right for the focus ring, its halo and a node's tooltip; the actions row
  and its rule stop at the 640 px.

## Logs tab (frame A6)

> Since 2026-12-24 the bar, the pill of the new lines and their shapes follow the
> top-level `DESIGN.md` (row "Logs"). What follows is what a line and a state hold.

- **State line**: only for what needs words (connecting, waiting, paused, cut, the
  current run ended, a failure, dropped lines): 12 px, a dot in its tone (cut amber, a
  failure on the critical wash with the action and the code). A live stream and a
  previous run read to its end draw none, as frame A6. For a workload, notes in
  `--text-2` follow the state, a `--text-3` "·" between them that never starts a line
  (limit of streams, Pods not started, cut, unreadable, joined, left).
- **Lines**: mono 12 px rows of 22 px (`--log-line-h`, the unit of the virtual window),
  padding 0 24: a grid of the time (62 px, `--text-3`), the level word (54 px at
  least, medium: error `--critical-text`, warn `--warning-text`, info and debug
  `--text-3`) and the text (`--text-2`; an error line's text mixed toward
  `--critical-text`). Matches on amber 28 %; the current match's row on the focus
  halo with a 2 px accent bar. A line without a time keeps an empty time column. Off
  Wrap a row never wraps and the pane scrolls sideways; on Wrap the text wraps like a
  terminal, at the last character that fits (`break-spaces`, `break-all`), so that the
  app knows the rows of every line (a hidden probe row measures the text column and
  the advances). For a workload the short name of the Pod is between the time and the
  level, a column as wide as the longest (14 characters at most): `--text` on the first
  line of a Pod, `--text-3` on the ones that follow it; no colour tells the Pods apart.
- **Download toast**: the toast of the exec, "Saved to <path>", "Show in Finder" as a
  `--link`, a close button; a failure with a `--critical` bar.

## Context picker (frame A7)

> History since 2026-12-24: the context picker follows the top-level `DESIGN.md` (its row
> "Context picker, first launch") and
> P2, P3 and P6 of `docs/behaviour.md`. What follows keeps the parts and the words that did
> not change; where a size, a letter or a colour differs, the top-level file wins.

The first launch (and a launch with no usable `current-context`), ⌘O, a click on the
context switcher, "Switch context…" of the
palette. The picker **fills the main panel**: the sidebar stays, the main bar goes. A
block of 720 px (`--picker-w`), centred, 92 px from the top (`--picker-top`), the panel
scrolling under it when the list is long. Frame A7's environment dots and tags, its
⌘ E hint and its note under the box are removed (2026-12-10); the mockup is not updated.

- **Heading** "Open a cluster", 22 px semibold, letter spacing -0.015 em; the
  **sub-line** in `--text-2`, 4 px under it and 18 px above the box: "5 contexts from
  `~/.kube/config`." (the path in mono; several files: "from 3 kubeconfig files", their
  paths in a tooltip under the sub-line, from the left edge of the block and never wider,
  each path breaking anywhere), then "Nothing is contacted until you pick one." with no context
  open, or "`prod-eu-west` is open." once one is.
- **The box** on `--raised`, radius 12, a `--line-strong` ring. The field row, 46 px, a
  `--line` under it: the search icon, "Filter contexts", the ⌘O keycap on the right.
  Group captions "Recent" and "Others", 11.5 px medium `--text-3` (10 px above, 4 under).
  **Rows** of 54 px (`--picker-row-h`), a `--line` under each, grid `1fr 150px 92px`,
  10 px gaps, 14 px padding: the name in mono 12.5 px, the `current-context` chip (the kubeconfig's) and the "open" chip (the app's; 10.5 px
  medium, a `--line-strong` ring, `--line-3` for "open"), the host under it in mono 11 px
  `--text-3`; the auth in 12 px `--text-2`; when it was last opened in 12 px `--text-3`,
  right-aligned. The highlighted row has the selection wash and a 2 px `--accent` inset
  bar, its tertiary text in `--text-2`; a hovered row the hover wash; an unsupported
  auth greys the cells of its row at 55 % (the cells only: the washes stay whole). A
  **look-alike** (a
  name that looks the same as another's) has, right after its name, the "look-alike"
  chip: lowercase, 10.5 px medium, `--warning-text`, a 1 px `--warning` ring, no fill,
  the warning triangle 11 px, the reason in its tooltip; it never shrinks (a long name
  ends with its ellipsis first). Its name draws each hidden or white-space character as
  a box: "U+202E" (or "U+200B ×64" for a run) in mono 10.5 px `--warning-text`, a 1 px
  `--warning` ring, radius 2, padding 0 3, always left to right. The palette row draws
  the same chip and boxes; the context switcher the triangle 13 px in `--warning-text`
  after the name; the confirmation of a switch the boxes.
  The **footer**, 44 px, on `--well`: the keys while a row is listed (↑ ↓ move, ↵ open),
  and on the right the "Open a kubeconfig file…" button (12 px
  `--text-2`, the hover wash).
- **The files box**, only with kubeconfig files opened in the app (remembered from one
  launch to the next; without any, no files box: the picker is frame A7 without its
  environment labels): a second, smaller box
  10 px under the box, on its edges, with its look (`--raised`, radius 12, a
  `--line-strong` ring). Its caption "Kubeconfig files opened in the app" as a group
  caption (11.5 px medium `--text-3`), then one line of 36 px per file, a `--line` above
  each, grid `auto 1fr auto auto`, 10 px gaps, 14 px padding: the file icon 14 px in
  `--text-3`, on the left edge of the names of the rows; the path in mono 12 px `--text-2` (home as `~`, one
  line, whole in its tooltip; its folder and its file name apart: a long path cuts its
  folder with an ellipsis first, so the file name, which tells two files of one folder
  apart, stays whole); the state in 12 px, right-aligned ("1
  context", "No new context", "Already read at launch", "Not read" in `--text-3`; "File
  not found" and "Can't be read" in `--warning-text`, the message in the tooltip); and
  "Forget" (the look of the file button: 24 px, padding 0 8, radius 8, 12 px `--text-2`,
  the hover wash and `--text`), ending on the right edge of the rows. The highlighted
  line has the selection wash and the 2 px `--accent` bar, its `--text-3` texts in
  `--text-2` and its button in `--text`; the last line keeps the bottom radius. The
  "Forget" of the file of the open context is disabled (`--text-3` at 55 %, no hover),
  the reason in its tooltip. While a line is highlighted no row is, and the footer reads
  ↑ ↓ move, ↵ forget (only ↑ ↓ move on the file of the open context). The lines are
  the options of a list of their own (labelled by the caption) that the field controls
  with the rows, so the line its `aria-activedescendant` names is announced.
- Under the box (and the files box): the refusal of the last file opened in 12 px
  `--warning-text` (its code and path).
- **Before a first pick** the sidebar shows "? No context", Overview and Issues at 35 %
  opacity and inert, nothing else (no search row, no section title); its foot "● Not
  connected" (a grey dot), the `?` keycap (the shortcuts sheet) and the language
  button (no Assistant entry).

## Command palette (⌘K)

Frame A4. A panel of 680 px, 104 px from the top of the window and centred on the
window (not on the main panel), on `--pop`, radius 12 (`RADIUS_XL`), the 1 px
`--line-strong` ring and `--popover-shadow`, over the scrim of the dialogs (`--scrim`,
`#050507` at 62 %). As for the dialogs, the traffic-light strip, the context switcher,
the language button and the main bar ("Protected") stay above the scrim.

- **Field row**, 54 px, a `--line` under it: the search icon (`--text-3`), the query at
  15 px (`--fs-lg`) with the accent caret, and on the right two chips (20 px, radius
  10, a `--line-strong` ring, 11 px medium `--text-2`): the context and the namespaces
  picked for every list as the token says them ("All namespaces", also on a screen
  without the token).
- **Groups**: a heading in 12 px medium `--text-3` (10 px above, 4 below), then rows of
  38 px with a 6 px side margin and radius 8: the icon in `--text-3` (`--text` on the
  highlighted row), the name (mono 12 px for an object, the matched chars in `--link`),
  "Kind · namespace" in 12 px `--text-2` (cut with an ellipsis, the full text in its
  tooltip), then on the right the state in its status color (`--critical-text`,
  `--warning-text`, else `--text-2`) and the keycaps; the highlighted row has the
  selection wash and, after its own keycaps, the ↵ keycap: only that row shows ↵ (the
  row Enter runs), and a disabled one shows none. An action of an object shows the key
  that runs it in its list (`w`, `l`, `s`, `y`, `⌘E`, `⌘⌫`; "Open" has none of its own), a
  protected one the lock and "protected · asks for a confirmation" ("Delete…", last of the
  actions of an object, with the trash icon);
  "Edit" (the pencil icon, protected) comes right before "Delete…", and "Scale…",
  "Restart…", "Cordon…" or "Uncordon…", "Drain…", "Trigger…" and "Suspend…" or
  "Resume…" (their bar icons, protected, no keycaps) right before "Edit";
  "Port-forward…" (a Pod after Shell, a Service, Deployment or StatefulSet after its
  other actions, before Edit) has the forward icon, the `⇧F` keycaps, no lock, and
  "local port on 127.0.0.1" as its secondary text; a row that cannot run (Shell,
  Port-forward…, Edit or Delete… while the identity is not confirmed) keeps its
  place, its name in `--text-3` and the reason as its secondary text. Once a context is
  open, "Actions" has two more rows: "Assistant" (the chat icon, "Ask about this
  context", ⌘ J) and "Assistant settings…" (the gear icon).
- **Go to**: every entry of the sidebar, in its order (each kind the user can list
  included), with its count and its G keys. With an empty query only the suggested
  ones show (Overview, Issues, Pods, Deployments, External Secrets, Applications and
  Certificates when served, Port-forwards while one exists or was used before); a query
  finds any of them by name ("Services").
- **Footer**, 40 px, a `--line` above it, 12 px `--text-3`: ↑ ↓ move, ↵ open, ⇥ actions
  and ⌘ ↵ show in list (these two only when an object is listed), and on the right
  "All shortcuts", a button that opens the sheet. A hint without room leaves whole, the
  arrows first.
- **Contexts**: a context row has the hexagon icon, the name in mono (the matched chars
  in `--link`), its host in mono `--text-2`, and "open" (the chip
  of the picker) on the context the app has open.
- Empty states in 12 px `--text-3`: "Nothing matches “…”", "Reading what the app
  holds…" before the first index, "No namespace filter on this screen".

## Shortcuts sheet (?)

Frame A5. A panel of 860 px, 70 px from the top of the window and centred on it, on
`--pop`, radius 12, padding 18 / 22 / 16, over the same scrim. Header: the keyboard
icon, "Keyboard shortcuts" in 15 px semibold, "close" and the `esc` keycap on the right.
The caps are the ones of a Mac here; a PC keyboard has names, in the language of the app
(`Ctrl` `Shift` `N`).
Three equal columns, 28 px apart: "Anywhere" (with "Assistant ⌘J" after the namespace
line); "Lists" (with "Open details ↵", "Close details esc", "Full width and back
z" and "Open the row menu ⇧F10 or ≣") and "Why"; "Object" (one line
per tab, the Why line tagged "when it fails", "Copy chain y", "Back ⌘[", the shell, "Port-forward… ⇧F" (not tagged: the
tag means the confirmation popup of the protected actions), "Edit ⌘E" and "Delete… ⌘⌫"
tagged protected) and "Logs" (search, follow,
"Errors only ⇧E").
A group title in 11 px semibold `--text-3`, uppercase, 0.02 em tracking ("Why" has
a line under it in 11 px `--text-3` saying where its keys work); a line of at least
28 px with a `--line` under it, the label in 12 px `--text-2` (it wraps rather than
push its keys out; "Object" has one line per tab so that each label fits on one line
in every language), a protected one tagged "protected" in `--text-3` (and `y` tagged
"once shown": it works with the focus in the chain), the keycaps
on the right ("then" between the two keys of a sequence, "or" between two sets, in
11 px `--text-3`). Under the columns the lock and the note on the protected actions.
The sheet is drawn from one table and lists only keys that work.

## Protected dialog

The confirmation of exec, delete, edit, scale, restart, cordon, suspend, trigger and
drain is one popup, 560 px wide, 12 % from the top of the main panel, on `--pop` over
the scrim: the title "Protected action on <context>" in 15 px semibold, the action
line, a recap (`dl`, labels in 12 px `--text-3`, values in mono), then "Cancel" and the
action button on the right: "Open the shell", "Apply", "Scale", "Restart", "Cordon",
"Uncordon", "Suspend", "Resume" and "Create the Job" in the primary style, "Delete" and
"Drain in a terminal" in the danger style. Nothing is
typed. The action line, the recap values and the notes wrap anywhere, so a long name
with no hyphen (a dotted CRD name, up to 253 characters) stays inside the 560 px.

The popup is safe from the keyboard. "Cancel" has the focus when it opens, and the
focused button always shows its ring (`--focus-ring`; the focus halo on "Delete"), even
when the popup gave it the focus. Enter activates the focused button only, so Enter
right after ⌘⌫ cancels; Escape cancels; Tab and Shift+Tab move between the two buttons
and stay in the popup. For 500 ms after the popup opens, the action button takes no
pointer event (`.guarded`) and ignores Enter and Space; once pressed it is disabled
(the dimmed `.btn`) and sends nothing more. A delete changes three things only:

- **A UID row** in the recap (mono), and no Namespace row for a cluster-scoped object.
- **The consequence box**, under the recap: `--critical-wash`, no bar at its side,
  `--radius-md`, padded `--space-2` `--space-3`; one line per consequence in 12 px
  (`--fs-sm`) `--text` (a Namespace takes everything it holds, a definition takes its
  objects, the controller that probably recreates it, its dependents), always ending with
  "A delete cannot be undone" in `--critical-text` semibold. The lines are fixed slots,
  not a list.
- **The danger button**: "Delete" on `--critical`, its text `--on-critical`, a
  `--critical` ring; hover mixes in a little `--on-critical`, focus adds the focus halo,
  disabled is the dimmed `.btn` (`--text-3` on a faint wash). It is used by the delete
  and drain buttons of this popup only ("Delete…" of the action bar only opens it, in
  the quieter danger style of the bar). Once sent, "Cancel" is disabled too: a delete cannot be
  called back.

An edit adds a UID row and an "Object version" row (the resourceVersion read) to the
recap, then "Changes": a list in the well (a `--line` ring, `--radius-md`, 200 px high
at most, then it scrolls), one item per changed path: the path in mono 11 px `--text`,
then the value before, "→" in `--text-3` and the value after, in mono 11 px
`--text-2` ("—" for none). A value of a Secret (under `data` or `stringData`) is never
shown: "hidden value" in the UI font, italic, `--text-3`, in its place. Past the list,
"+3 more changes" in the note style. Once sent, "Cancel" is disabled and a line says
the change is under way; a refused or failed edit closes the popup and shows why in the
editor, the draft kept.

A scale adds a UID row and "Replicas 3 → 5" to the recap (mono, "→" in `--text-3`, "—"
when the app holds no count). The notes the app holds about it sit under the recap in
a warning well (`--warning-wash` with a 2 px `--warning` bar on its left,
`--radius-md`, one line per note in 12 px `--text`): an HPA that manages its replicas,
Argo CD that tracks it. A restart adds a UID row and one line in a plain well
(`--well`, a `--line` ring): its Pods are replaced as its update strategy says. Before
the popup, "Scale…" opens a small dialog in the frame of the port-forward dialog: the
title "Scale Deployment api", the recap (context, namespace, object), one "Replicas"
field (mono, prefilled, focused) with "Currently: 3 · A number from 0 to 1000" as its
helper, then "Cancel" and "Continue…" (primary, the dimmed `.btn` while the count is
not valid). Enter continues, Escape closes.

A cordon, an uncordon, a suspend, a resume and a trigger add a UID row (no Namespace
row for a Node) and one line in the plain well: what the action does. A suspend adds
the Argo CD note in the warning well when Argo CD tracks the CronJob. A trigger adds a
"New Job" row (mono) with the name of the Job it creates. A drain adds a "Command" row
with `kubectl drain <node> --ignore-daemonsets --delete-emptydir-data` (mono,
selectable), no Namespace row, and one line in the plain well (kubectl cordons the
Node and evicts its Pods; emptyDir data is lost); like exec, "Cancel" stays enabled
once sent, until the terminal opens.

"Discard your changes?" asks before a changed draft is left (another object, another
tab, the drawer closed): a small dialog with the object named, "Discard" (`.btn`) then
"Keep editing" (primary, focused). Escape keeps the draft.

A failed delete or write (scale, restart, cordon, suspend, trigger), and a refused or
failed edit whose editor went, is the exec banner
(a critical banner with its 2 px bar): the code message, its action and code (an edit
shows no action line: it speaks of the editor), "Cluster answer: …" in `--text-2` mono,
the causes of the server (the field in mono `--text`, the message in `--text-2`), and
for a 403 the `kubectl auth can-i` command with "Copy command". A delete or a write
refused because the app does not hold the object's uid yet is a toast: the
reason, then what to do ("Open its detail, then try again") on its own line in
`--text-2`.

## Port-forwards

> History since 2026-12-24: the port-forwards follow the top-level `DESIGN.md` (its row
> "Port-forward row") and
> L8 of `docs/behaviour.md`. What follows keeps the parts and the words that did
> not change; where a size, a letter or a colour differs, the top-level file wins.

A forward runs `kubectl port-forward --address=127.0.0.1` for one object. It writes
nothing to the cluster, so it is not one of the protected actions; it opens access from
this machine to something in the cluster, so it is still confirmed, with a clear Start.

```
Port-forward on prod-eu-1                                            (h2)
Forward a port of this computer to Service api.                      (action line)
Context      prod-eu-1                                               (recap, dl)
Namespace    payments
Object       Service api
Identity     jane@example.com
Remote port  [ 80   ]  Declared: (80 · http) (443 · https)
Local port   [ 8080 ]  On 127.0.0.1, from 1024 to 65535
┌ well ───────────────────────────────────────────────────────────────┐
│ This computer will reach Service api of prod-eu-1 at                │
│ http://127.0.0.1:8080.                                              │
│ Nothing changes in the cluster. kubectl port-forward listens on     │
│ 127.0.0.1 only, and you can stop it at any time from the            │
│ Port-forwards page.                                                 │
└─────────────────────────────────────────────────────────────────────┘
(verdict)                                              [Cancel] [Start]
```

- **Entry points**: "Port-forward… ⇧F" on the action bar (the dialog proposes the
  first declared port), and "Forward…" on each declared TCP port of the detail (the
  Ports section of a Service, a Deployment or a StatefulSet, the ports of a Pod
  container: see "Detail drawer"), which proposes that port. A port whose forward runs
  shows its address and "Stop" there instead, as its row on the Port-forwards page
  does.
- **Dialog**: the frame of the protected dialog (560 px, 12 % from the top, the same
  scrim and inert window; the remote port field takes the focus; the language button
  stays usable). The recap has one row per line, its values in the column of the inputs
  (`110px`, `--space-3`). Each field row is a grid `110px | 96px | helper`, `--space-3`
  apart, aligned on the first line (the label and a one-line helper centred on the
  `--control-h` input); the inputs are mono, `--control-h` high, on `--well` with a
  `--line-strong` ring and the accent focus halo. The declared ports are chips:
  `--radius-sm`, a `--line` ring, mono `--fs-xs`, the hover wash, the selection wash on
  the current remote; past three lines of chips they scroll, so that Start stays in a
  700 px window. What it reaches sits in a `--well` box (`--radius-md`, `--fs-sm`,
  `--text-2`; the reach line in `--text`, the names and the URL in mono). Start is the
  primary button, never the danger one; disabled (a port missing or invalid) it is the
  dimmed `.btn`, as every disabled primary button; while it waits for the host it keeps
  the focus. A refused Start shows its reason as the verdict in `--critical-text`.
- **Page** ("Network" → "Port-forwards"; its main bar titles it with the number of
  forwards): one row per forward, newest first, on the main panel with its usual
  padding; without one, the empty state of every page: "No port-forward", then how to
  start one (⇧F on a Service, a Pod, a Deployment or a StatefulSet). A row is `--row-h` high (`--radius-md`, the
  hover wash; the unfolded row has the selection wash, its panel included): the 7 px
  dot (Starting `--warning`, Active `--good`, Failed `--critical`, Stopped `--text-3`),
  the full URL in mono `--fs-sm` `--text`, "Service api → 80" in `--fs-sm` `--text-3`
  with an ellipsis, then the English state word when it is not Active (Starting
  `--warning-text`, Failed `--critical-text`, Stopped `--text-3`). While it reconnects, the
  sync icon (13 px, `--warning-text`) takes the place of the dot, and before the word
  ("Reconnecting 42s", `--warning-text`, tabular figures) stands the last reason in
  `--fs-sm` `--text-2`, which gives way first (an ellipsis) and goes to the panel once the
  row is unfolded. On the right the icon
  button: a square (Stop) while it runs, a cross (Remove) once it ended. j/k move the
  keyboard cursor over the rows (the focus ring, as on a list row); Enter or a click
  unfolds the row.
- **Unfolded row**: under its line, in the row: the state word, the URL in mono
  (selectable) and the copy icon button (Copy URL); "Service payments/api · port 80";
  for a failure its reason in `--critical-text` (after retries, how long they lasted on a
  line in `--text-3`), for a reconnection its reason in `--warning-text` and what the app
  does in `--text-3`, "kubectl output" and the last
  sanitized lines in a `--well` box (mono `--fs-xs`, 6 lines high, wrapped anywhere,
  opened on its last line); then two small buttons on one line: Open in browser (the
  external icon) and Stop while Active, Stop while Starting or Reconnecting, Start again…
  and Remove once ended. Its first button takes the focus and Tab cycles through its buttons;
  while it is unfolded the window shortcuts wait; Escape, Enter on the row, ⌘1…⌘4 or
  a dialog that opens fold it.
- **Recently used** (under the rows; not there when it has no line): its title, then one
  line per port-forward used before in this context, at the height and padding of a row.
  In place of the dot the pin (an icon button: filled once pinned, dimmed with its reason
  at the limit); `127.0.0.1:3000` in mono `--text-3`, never a link, since nothing listens
  there; "Service monitoring/grafana → 80" in `--fs-sm` `--text` with an ellipsis; "no
  longer exists" in `--text-3`; on the right "Start…" (small button) and the cross
  (Remove). No state word and no dot, so that it never reads as one that runs. j/k go on
  from the rows into these lines; Enter is "Start…".

## Assistant panel

> History since 2026-12-24: the assistant follows the top-level `DESIGN.md` (its row
> "Assistant") and C1 to C6 of `docs/behaviour.md`. What follows keeps the parts and the
> words that did not change; where a size, a letter or a colour differs, the top-level
> file wins.

The cluster assistant reads and proposes; it never acts. Its panel (⌘J) is a drawer in
the detail drawer's family, and its proposals are cards whose buttons open the usual
dialogs.

```
┌──────────────────────────── 440 px (--assistant-w) ──┐
│ [chat] Assistant · prod-eu-1        ⚙   ⊕   ✕  esc │  .as-head, --mainbar-h
├─────────────────────────────────────────────────────┤
│ ↗ Sent to https://llm.example.internal/v1: your     │  .as-notice: --well, --fs-xs
│   questions and what the assistant reads, never     │
│   Secret values.                                    │
├─────────────────────────────────────────────────────┤
│                       ┌───────────────────────────┐ │  .as-user: the selection wash
│                       │ Why is api-7d9f failing?  │ │
│                       └───────────────────────────┘ │
│ • Read the "Why?" chain of Pod payments/api-7d9f    │  .as-tool: --fs-xs, --text-3
│ • Read the last 100 log lines of… · 1 value hidden  │  (the count is never cut)
│ The Pod restarts: the key `password` is missing…    │  .as-text: --fs-md, 1.5
│ ┌─────────────────────────────────────────────────┐ │  pre: --well, --mono, wraps
│ │ kubectl --context=prod-eu-1 get externalsecret  │ │
│ │ db -n payments                                  │ │
│ └─────────────────────────────────────────────────┘ │
│                                            [Copy]   │
│ ┃ Proposed: delete Pod payments/api-7d9f          │ │  .as-card.delete
│ ┃ Assistant's reason: …                           │ │
│ ┃ Nothing was done. Delete… opens the protected…  │ │
│ ┃                              [Open] [Delete…]   │ │
├─────────────────────────────────────────────────────┤
│ [Ask a question…                                  ] │  .as-composer
│ Enter to send · Shift+Enter for a new line  [Send]  │
└─────────────────────────────────────────────────────┘
```

- **Frame**: the last child of the columns, `position: absolute` at the right, 440 px
  (`--assistant-w`), `z-index` 5 (above the issue pane's 4), on `--raised` with a 1 px
  `--line` on its left and `--popover-shadow`; it slides in with `--dur-panel` and
  `--ease-out` (none under reduce motion). It is not modal, and inert with the rest under
  a dialog. The header is the main bar's height: the chat icon, "Assistant" in `--fs-md`
  semibold, "·" and the context in mono `--text-3` (with an ellipsis), then three icon
  buttons (settings, new conversation, close) and the `esc` keycap.
- **Notice**: always shown under the header while the assistant is set up, on `--well`,
  `--fs-xs` `--text-2`, the URL in mono `--text`, wrapped anywhere so it is never cut. It
  is the one clear sentence of where the data goes, so it is never folded or dismissed:
  whoever looks at the panel sees the server it talks to.
- **Messages**: a keyed list, `--space-3` apart, padded `--space-4`. A question is a
  bubble on the right (max 85 %, `--selection-wash`, `--radius-lg`), with "N values
  hidden before sending" under it in `--fs-xs` `--text-3` when it lost some. A read is
  one line in `--fs-xs` `--text-3` with a 6 px dot: `--text-3`, pulsing `--accent` while
  it runs (twice the `--dur-status-wash`, static under reduce motion), `--critical` with
  `--critical-text` when it failed (then it wraps: its reason is the point). Its text
  ends with an ellipsis, but "· N values hidden" is its own span and is never cut. The
  answer is `--fs-md`, line height 1.5, selectable: paragraphs, bullets, numbered lists,
  bold lines for headings, `code` in mono on `--well` (`--radius-sm`), and fenced blocks
  on `--well` with a `--line` ring, `--radius-md`, mono `--fs-sm`, wrapped anywhere (a
  long `kubectl` line stays readable in 440 px), with a small "Copy" button under them.
  No link and no HTML: a URL stays text.
- **Cards**: the card family of a proposal: `--pop`, a 1 px `--line-strong` border,
  `--radius-lg`, padded `--space-3`; a delete has a 3 px `--critical` left border, a
  port-forward a 3 px `--accent` one. The title in `--fs-sm` semibold, the reason in
  `--fs-sm` `--text-2`, the note that nothing was done in `--fs-xs` `--text-3`, the
  buttons on the right. The buttons are plain `.btn`, never the danger button: the
  danger is in the dialog they open (the confirmation popup of a delete, the Start of a
  port-forward), and a red button in a conversation would read as an action already
  armed.
- **End notes**: a stopped or cut turn is one line in `--fs-xs` `--text-3`; a failed
  turn is a `--critical-wash` box (`--radius-md`) with the message in `--critical-text`,
  what to do in `--text-2`, then "Retry" and, for the key, URL or model, "Assistant
  settings…".
- **Empty states**: before a pick, the no-context line over a disabled field; not set
  up, "The assistant is off" in `--fs-lg` semibold, what it sends, the read-only note
  and the primary "Set up…"; set up and empty, "Ask about <context>", the note
  and three suggestion chips (a `--line-strong` ring, `--radius-lg`, the hover wash).
  After a context switch the cleared line sits on `--well` above them.
- **Composer**: a `--line` above it; a textarea on `--well` with a `--line` ring (the
  accent ring and the focus halo when focused), two control heights tall, growing with
  its text (`field-sizing: content`) up to 160 px, then scrolling, 4 000 characters; under it the hint in `--fs-xs` `--text-3` (it wraps: German
  is long) and "Send" with the arrow-up icon; while a question runs, a pulsing dot with
  "Working…" and "Stop".
- **Settings dialog**: the frame of the protected dialog (560 px, 12 % from the top):
  the intro, three rows of a `110px | field` grid (base URL, model, API key; mono inputs
  on `--well` with a `--line-strong` ring, a helper under each, in `--critical-text`
  when it fails), the saved key as a 6 px `--good` dot, where it is ("Saved in the
  Keychain", "Kept in memory until you quit Kubetaro"), "Replace" and "Forget"; when the
  system cannot save the key, under the helper that says so, the offer to keep it in memory
  and its small button "Keep until I quit"; then the "What is sent" box on `--well`, the
  verdict of the test (`--good-text` or `--critical-text`), and the actions: "Save and test" on the
  left, "Cancel" and the primary "Save" on the right.

## Motion

| Movement | Token | Value |
|---|---|---|
| Hover and press feedback (color, background, opacity) | `HOVER`, `--dur-hover` | 140 ms, ease-out |
| Chain reveal, delay per node / per node | `CHAIN_STAGGER`, `CHAIN_REVEAL` | 60 ms / 180 ms |
| Panel opening (drawer, popover, dialog, menu) | `PANEL_OPEN` | 160 ms |
| Chart entry | `CHART_ENTRY` | none |
| Status-change wash | `STATUS_WASH` | 600 ms, at most 20 changes/s |

Reduce motion zeroes every `--dur-*` (`css_root`) and turns smooth scrolling off.

## Mouse

Every clickable thing has `cursor: pointer` and a hover state within one frame:
sidebar entries and section titles, the context switcher, the search row, table
headers and rows (a click selects the row and opens its drawer, the focus staying on
the list; a double click or a click on the name opens the drawer with the focus; a
right-click or "⋮" opens the menu of the row), the saved-view
tabs, the tokens (the namespace token opens its
popover, a × removes its filter), the sort label (back to the default sort), the links
of the drawer, chain nodes (a click focuses, a double click opens), the left edge of the
drawer (a drag resizes it), tabs, buttons, chips.
Charts show a crosshair or a lit bar and a tooltip drawn in the page, by CSS hover only
(chart kit, `crates/ui-dioxus/src/ui/charts`).

## How the UI consumes kd-tokens

`crates/ui-dioxus` depends on `kd-tokens` by path and imports nothing else for visuals.
It serves the generated CSS on its `kd://` protocol, before its embedded stylesheet, and
writes `var(--token)` there:

```rust
let faces = kd_tokens::font_plan().css_font_faces(|file| my_font_url(file));
let root_css = kd_tokens::css_root(kd_tokens::APP_THEME);
```

```css
.row { height: var(--row-h); border-bottom: var(--border) solid var(--line); }
.main { background: var(--app); border-radius: var(--radius-panel); }
```

Every CSS custom property is produced by `css_root`; the stylesheet defines only `--tone`,
a local property set by the `.t-*` classes of the chart kit. Changing a value in
`kd-tokens` changes the UI.

Checks: `cargo test -p kd-tokens` (contrast, removed tokens, scale, grid, motion, CSS
output), `cargo clippy -p kd-tokens --all-targets -- -D warnings`,
`cargo fmt -p kd-tokens --check`.
