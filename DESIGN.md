---
# gstack: design-md-format=spec
name: Kubetaro, blades and slab
description: One quiet 3D ornament in the header, then plain panels of data, light or dark, where only what is broken burns.
# Names without a suffix are the light mode, "-night" the dark mode.
colors: {
  air: "#e8ebea", air-night: "#0f181d", # ground of the window, the sidebar, the top bar and the headline
  slab: "#fbfcfc", slab-night: "#0a1216", raised: "#ffffff", raised-night: "#121d22", # ground of charts, lists, details; of what floats over them: dialogs, menus, palette, drawers, tooltips
  ink: "#1b1920", ink-night: "#eef2f1", # air, first ink: titles, names; also the focus ring on air
  ink-2: "#443f49", ink-2-night: "#bcc7c9", ink-3: "#575159", ink-3-night: "#a5b2b5", # air: entries, counts beside a title; group titles, role
  alarm: "#902200", alarm-night: "#ff9468", on-alarm: "#ffffff", on-alarm-night: "#1d0b04", # failing, in words and counts; ground of the "State at" pill
  watch: "#7a4d00", watch-night: "#e9c067", good: "#115440", good-night: "#7fd6b4", # counts to watch in the sidebar; connected, live, all is well
  solid: "#17222a", solid-night: "#eef4f0", on-solid: "#f3f1ec", on-solid-night: "#0b1a1f", # selected entry, primary button
  solid-hover: "#2d373d", solid-hover-night: "#d7dedb",
  quiet: "rgb(255 253 250 / 0.86)", quiet-night: "rgb(40 52 58 / 0.9)", quiet-hover: "#fffdfa", quiet-hover-night: "#3a4a52", # secondary button on the picture
  line: "rgb(27 25 32 / 0.14)", line-night: "rgb(214 230 236 / 0.15)", wash: "rgb(27 25 32 / 0.07)", wash-night: "rgb(214 230 236 / 0.08)",
  band-glow: "#ffffff", band-glow-night: "#6f93a0", # faint light behind the picture of the header, mixed with the air
  sun: "#c5680e", # the sun of the light button; the moon is ink-night
  slab-ink: "#1b1920", slab-ink-night: "#eef4f0", slab-ink-2: "#474450", slab-ink-2-night: "#bac9c7", slab-ink-3: "#66636e", slab-ink-3-night: "#a1b3b3", # names and values; cells and sentences; headers, ages, zeros
  slab-line: "rgb(27 25 32 / 0.13)", slab-line-night: "rgb(214 236 232 / 0.13)", slab-line-soft: "rgb(27 25 32 / 0.07)", slab-line-soft-night: "rgb(214 236 232 / 0.06)",
  slab-ring: "rgb(27 25 32 / 0.15)", slab-ring-night: "rgb(214 236 232 / 0.16)",
  slab-wash: "rgb(27 37 44 / 0.05)", slab-wash-night: "rgb(214 236 232 / 0.09)",
  slab-wash-2: "rgb(27 37 44 / 0.09)", slab-wash-2-night: "rgb(214 236 232 / 0.16)",
  slab-wash-3: "rgb(27 37 44 / 0.15)", slab-wash-3-night: "rgb(214 236 232 / 0.24)", # three steps of one tint; the third carries slab-ink only
  row-cursor: "rgb(27 37 44 / 0.085)", row-cursor-night: "rgb(214 236 232 / 0.13)", row-cursor-ring: "rgb(27 37 44 / 0.26)", row-cursor-ring-night: "rgb(214 236 232 / 0.28)", # the current row
  row-checked: "rgb(12 122 100 / 0.09)", row-checked-night: "rgb(159 224 210 / 0.11)", row-checked-2: "rgb(12 122 100 / 0.15)", row-checked-2-night: "rgb(159 224 210 / 0.18)", # a checked row; the same, current or under the pointer
  hot: "#b02e08", hot-night: "#ff9468", amber: "#7d5000", amber-night: "#e9c067", # words on slab: failing; waiting or to watch
  hot-wash: "rgb(207 67 24 / 0.08)", hot-wash-night: "rgb(255 112 56 / 0.13)", amber-wash: "rgb(182 127 0 / 0.11)", amber-wash-night: "rgb(233 192 103 / 0.12)", # ground of a banner or a message that says it
  mark-good: "#1b9463", mark-good-night: "#4cc391", # dot of a healthy row
  focus: "#0c7a64", focus-night: "#9fe0d2", code-key: "#17665a", code-key-night: "#9fcfc6", # keyboard focus on slab; keys of a YAML text
  cause: "#c23a14", danger: "#c8421c", danger-hover: "#b0340f", # number of the main cause; the button that destroys; both carry white text
  row-ember: "#db4513", row-ember-night: "#ff6a34", row-ember-halo: "rgb(219 69 19 / 0.28)", row-ember-halo-night: "rgb(255 96 40 / 0.6)", # dot of a failing row
  well: "rgb(27 37 44 / 0.045)", well-night: "rgb(0 0 0 / 0.22)",
  scrim: "rgb(27 37 44 / 0.24)", scrim-night: "rgb(3 7 9 / 0.52)", cast: "rgb(27 37 44 / 0.26)", cast-night: "rgb(2 5 7 / 0.66)",
  wire: "#ffffff",
  chart-crash: "#cf4318", chart-crash-night: "#dc4f28", chart-image: "#5a3a20", chart-image-night: "#ecd5b5", # marks, never text
  chart-other: "#71858f", chart-other-night: "#8497a1", chart-pending: "#b67f00", chart-pending-night: "#d9a21c",
  chart-calm: "#84959a", chart-calm-night: "#65797d", chart-measured: "#24363d", chart-measured-night: "#dbe6e3", # healthy or requested; used now
  chart-fibre: "#d8531a", chart-fibre-night: "#ff7a3c", chart-lit: "#6b1f08", chart-lit-night: "#ffdcc4", # the cause; edge of a cell with a failure
  chart-heat-1: "#efa184", chart-heat-1-night: "#a84a33", chart-heat-2: "#e37a52", chart-heat-2-night: "#c4522f",
  chart-heat-3: "#cc4c1f", chart-heat-3-night: "#e2602f", chart-heat-4: "#9c2f0a", chart-heat-4-night: "#ff9460", # share of failing Pods of a Node
  chart-cell-1: "#fbe0d5", chart-cell-1-night: "#4a2820", chart-cell-2: "#f7c8b5", chart-cell-2-night: "#672f22",
  chart-cell-3: "#f1ab8f", chart-cell-3-night: "#8a3a26", chart-cell-4: "#ea8c69", chart-cell-4-night: "#ae4628", # the same steps when the cell carries a name
  chart-body: "#e6ebea", chart-body-night: "#1d2a31", chart-tip: "#ffffff", chart-tip-night: "#1a2a30", # front of a cabinet; chart tooltip
  chart-grid: "rgb(27 25 32 / 0.09)", chart-grid-night: "rgb(243 241 234 / 0.1)",
  chart-axis: "rgb(27 25 32 / 0.34)", chart-axis-night: "rgb(243 241 234 / 0.34)",
  chart-hatch: "rgb(27 25 32 / 0.17)", chart-hatch-night: "rgb(243 241 234 / 0.19)" }
typography:
  headline: { fontFamily: Mona Sans, fontSize: 30px, lineHeight: 36px, fontWeight: 560, fontStretch: 102%, letterSpacing: -0.028em } # the sentence of the Overview
  numeral: { fontFamily: Mona Sans, fontSize: 58px, lineHeight: 0.86, fontWeight: 240, fontStretch: 92%, letterSpacing: -0.045em } # one per page; its unit is 0.42em, weight 300
  numeral-title: { fontFamily: Mona Sans, fontSize: 22px, fontWeight: 320, fontStretch: 100%, letterSpacing: -0.025em } # number that opens a small chart title
  numeral-room: { fontFamily: Mona Sans, fontSize: 18px, fontWeight: 360, fontStretch: 92%, letterSpacing: -0.02em, fontFeature: tnum } # free cores, free memory
  object-name: { fontFamily: Mona Sans, fontSize: 20px, lineHeight: 30px, fontWeight: 590, fontStretch: 95%, letterSpacing: -0.02em } # title of a detail
  empty-title: { fontFamily: Mona Sans, fontSize: 18px, fontWeight: 590, fontStretch: 95%, letterSpacing: -0.012em } # the palette field is the same at weight 500
  dialog-title: { fontFamily: Mona Sans, fontSize: 17px, fontWeight: 590, fontStretch: 95%, letterSpacing: -0.012em }
  lede: { fontFamily: Mona Sans, fontSize: 16px, lineHeight: 1.4, fontWeight: 500, fontStretch: 95%, letterSpacing: -0.01em } # first sentence of a detail, 60ch at most; 15px beside a numeral
  page-title: { fontFamily: Mona Sans, fontSize: 15px, lineHeight: 1.2, fontWeight: 630, fontStretch: 95%, letterSpacing: -0.01em } # top bar, context name
  card-sentence: { fontFamily: Mona Sans, fontSize: 15px, lineHeight: 1.28, fontWeight: 540, fontStretch: 95%, letterSpacing: -0.008em } # one link of Why
  sub: { fontFamily: Mona Sans, fontSize: 14px, lineHeight: 1.4, fontWeight: 440, fontStretch: 95% } # under the headline; at weight 540 and width 89%, the name of an issue
  section: { fontFamily: Mona Sans, fontSize: 13.5px, fontWeight: 560, fontStretch: 95%, letterSpacing: -0.003em } # title inside a detail, value beside a chart; a chart title is 13px, weight 500
  body: { fontFamily: Mona Sans, fontSize: 13px, lineHeight: 1.4, fontWeight: 440, fontStretch: 95% } # default
  control: { fontFamily: Mona Sans, fontSize: 13px, fontWeight: 560, fontStretch: 95% } # button, selected tab or view; the "Since" line is 590
  nav: { fontFamily: Mona Sans, fontSize: 12.8px, fontWeight: 440, fontStretch: 93% } # sidebar entry, 560 when selected; an action of a detail is the same at width 91%
  cell: { fontFamily: Mona Sans, fontSize: 12.5px, fontWeight: 440, fontStretch: 89%, fontFeature: tnum } # table; name and status at 540
  cell-long: { fontFamily: Mona Sans, fontSize: 12.5px, fontWeight: 540, fontStretch: 78% } # a status of more than 20 letters, nothing else
  secondary: { fontFamily: Mona Sans, fontSize: 12.5px, fontWeight: 440, fontStretch: 91% } # search row, period, small rows, tooltip
  caption: { fontFamily: Mona Sans, fontSize: 12px, fontWeight: 440, fontStretch: 95%, fontFeature: tnum } # notes, meters; table header at width 89%
  count: { fontFamily: Mona Sans, fontSize: 12px, fontWeight: 630, fontStretch: 93%, fontFeature: tnum } # sidebar count, number in a disc
  group: { fontFamily: Mona Sans, fontSize: 11.5px, fontWeight: 560, fontStretch: 95% } # sidebar group title
  micro: { fontFamily: Mona Sans, fontSize: 11.5px, fontWeight: 400, fontStretch: 92%, fontFeature: tnum } # chart labels, legends, role
  tick: { fontFamily: Mona Sans, fontSize: 11px, fontWeight: 400, fontStretch: 100%, fontFeature: tnum } # axis; "now" at 540; a keycap is 500 on a 16px line; a name in a cell of the cabinets chart is 540 at width 80%
  mono: { fontFamily: Spline Sans Mono, fontSize: 12px, lineHeight: 1.62, fontWeight: 400 } # YAML, logs, raw messages (11.5px on 1.5 in a link of Why), the object named in a dialog or in a link of Why
  mono-inline: { fontFamily: Spline Sans Mono, fontSize: 0.93em, fontWeight: 500 } # an image, a key, a path inside a line
rounded: { key: 4px, tag: 6px, row: 7px, control: 8px, button: 9px, table: 10px, panel: 12px, dialog: 14px, full: 9999px }
spacing: { # rhythm first, then the fixed sizes of the frame
  hair: 1px, xs: 4px, sm: 8px, md: 14px, lg: 18px, xl: 24px, 2xl: 28px, column: 34px,
  sidebar: 216px, rail: 56px, traffic-strip: 44px, topbar: 48px, top-pill: 32px, nav-entry: 26px, search: 30px,
  list-bar: 44px, list-header: 27px, list-check: 32px, selection-bar: 44px, row: 34px, row-issue: 58px, row-small: 30px, control: 28px, chip: 26px, button: 34px, tag: 22px,
  menu-item: 32px, palette-field: 52px, palette-line: 36px, palette-width: 560px, dialog-width: 384px, dialog-width-recap: 460px, pane-min: 560px,
  band: 230px, band-small: 188px, fx-clear: 600px, fx-clear-small: 470px }
components:
  nav-entry: { textColor: "{colors.ink-2}", fontSize: "{typography.nav.fontSize}", height: "{spacing.nav-entry}", rounded: "{rounded.row}" }
  nav-entry-selected: { backgroundColor: "{colors.solid}", textColor: "{colors.on-solid}" }
  button-primary: { backgroundColor: "{colors.solid}", textColor: "{colors.on-solid}", height: "{spacing.button}", rounded: "{rounded.button}", padding: 0 13px }
  button-primary-hover: { backgroundColor: "{colors.solid-hover}" }
  button-secondary: { backgroundColor: "{colors.quiet}", textColor: "{colors.ink}" }
  button-secondary-hover: { backgroundColor: "{colors.quiet-hover}" }
  button-slab: { backgroundColor: "{colors.slab-wash-2}", textColor: "{colors.slab-ink}" }
  button-slab-hover: { backgroundColor: "{colors.slab-wash-3}" }
  button-slab-primary: { backgroundColor: "{colors.solid}", textColor: "{colors.on-solid}" }
  button-slab-primary-hover: { backgroundColor: "{colors.solid-hover}" }
  button-danger: { backgroundColor: "{colors.danger}", textColor: "#ffffff" }
  button-danger-hover: { backgroundColor: "{colors.danger-hover}" }
  tab: { textColor: "{colors.slab-ink-2}", height: "{spacing.control}", rounded: "{rounded.control}", padding: 0 10px }
  tab-selected: { backgroundColor: "{colors.solid}", textColor: "{colors.on-solid}" }
  row: { textColor: "{colors.slab-ink-2}", height: "{spacing.row}", rounded: "{rounded.row}", fontSize: "{typography.cell.fontSize}" }
  row-selected: { backgroundColor: "{colors.row-cursor}", borderColor: "{colors.row-cursor-ring}" }
  input: { backgroundColor: "{colors.slab-wash}", borderColor: "{colors.slab-line}", rounded: "{rounded.control}", height: "{spacing.control}" }
  input-focus: { borderColor: "{colors.focus}" }
  chip: { backgroundColor: "{colors.slab-wash-2}", textColor: "{colors.slab-ink}", height: "{spacing.chip}", rounded: "{rounded.control}" }
  dialog: { backgroundColor: "{colors.raised}", borderColor: "{colors.slab-ring}", rounded: "{rounded.dialog}", width: "{spacing.dialog-width}", padding: 18px 20px }
---

# Kubetaro, blades and slab

**This is the look of the app.** The frame (sidebar, top bar, palette, dialogs, menus, shortcuts sheet, toasts), the Overview and every screen follow it.
**Triage** is the look before it: its document still says what the parts of a screen are, where this one does not.

| Question | Document |
|---|---|
| What are the parts and the words of a surface this file does not draw? | [docs/design/triage/DESIGN.md](docs/design/triage/DESIGN.md) |
| What are we building? | this file. The [prototype](docs/design/server-room/index.html) is where the lists, the details, Why and the dialogs were first drawn; **its server room and its four hours are no longer followed** ([why](docs/design/server-room/README.md)) |
| How does the app behave? | [docs/behaviour.md](docs/behaviour.md). It wins over this file on behaviour. The exceptions are listed in [Status and migration](#status-and-migration) |

![The Overview by day, 500 Nodes, five problems](docs/design/header/day.jpg)

More pictures: [night](docs/design/header/night.jpg), [nothing wrong](docs/design/header/calm.jpg), [the smallest window](docs/design/header/small.jpg). They are drawn by the app from invented data.

The prototype is one HTML file. It speaks French, its data is invented and its actions are simulated. It asks Google Fonts for its two families when it
opens. Options: `?f=1` to `?f=9` (views), `?n=6` or `?n=40` (Nodes), `?calm=1`, `?metrics=0`, `?rm=1` (reduced motion), `?nogl=1`.
**(changed)** marks where this file differs from it on purpose, **(new)** what it does not have: there, this file wins. A gap of 1 px, of 10 units of weight or of one step of width is folded into the nearest token without a mark. The Overview has no such mark: it is no longer the one of the prototype.

## Overview

**Creative North Star:** you open the app and know in one look whether the cluster is well. One precise object in the header gives the app its face; under it everything is data, and only what is broken burns.
**Product context:** a free, open-source Kubernetes desktop client for people who run clusters. It answers "what is broken, since when, and why". Same category as Lens, Headlamp and k9s.
**Mode per surface:**
- Overview: Operate, with one ornament over it. One sentence, then the charts.
- Lists, details, dialogs, palette: Operate.
- Why: Read. The chain from the cause to what it breaks.

**Key characteristics:**
- Clarity first: data lies on a plain slab, light or dark with the mode, never on a picture.
- One hot family of colour. Everything else is steel and pearl.
- The charts are one instrument: point at one and the others answer.
- Nothing wrong is a designed state: the page says it in three words, then shows what runs and what ended.

**Standing rules.** Every cluster is treated as production: no environment label, no environment colour, no token named after a context. Every dangerous action asks
first, in one simple dialog. Navigation follows Lens: a labelled tree on the left. Lists stay readable before anything else. The value of a Secret is never in a
chart, and never sent to the assistant. Nothing is drawn at rest.

## Colors

**Strategy:** Restrained. There is no accent colour. A selection inverts ink and ground, keyboard focus is mint, and orange means that something fails.
**Two modes, light and dark**, and the whole window takes the mode: in the light mode the panels are light too, in the dark mode the window is dark too. Within a mode there are two families of surface.
**Air** is the window (sidebar, top bar, headline). **Slab** is what holds data or a choice (charts, lists, details, dialogs): a step lighter than the air in the light mode, a step darker in the dark mode. `raised` is the slab that floats. The family decides the ink. Air inks are never used on slab, nor slab inks on air.

| | Light | Dark |
|---|---|---|
| Name in the app and in the code | light mode, `day` | dark mode, `night` |
| Colours | the names without a suffix | the `-night` names; a colour without one is the same in both |
| Order of the grounds, from the darkest | `air`, `slab`, `raised` | `slab`, `air`, `raised` |

By default the mode is the one of the system and changes with it, at once. The user can choose light or dark, and the choice is saved. The mode never means a state of the cluster.

**What a colour says.**
- `alarm`, `hot`: failing, in a word or a count. `watch`, `amber`: waiting or to watch. `good`: connected, live, all is well, in words; never in a chart. `mark-good` is the dot of a healthy row.
- `cause`: the disc of the main cause, one per screen **(changed: the prototype also fills the second critical issue in the Issues list)**.
- `danger`: the button that destroys. Outside the dialog, "Delete…" is only a word in `hot`.
- `chart-*`: marks only. Text in a chart uses the slab inks.
- `chart-other` and `chart-calm` are two greys that look alike. A failure in `chart-other` always has a second sign (height, cross, word). On the page of one workload every failing state is drawn in `chart-crash` and the word gives the reason **(changed)**.

**Contrast.** Text 4.5:1 and marks 3:1, on the air, on the slab and on what floats, in both modes. A test of `kd-tokens` measures every pair in use (`tests/room_contrast.rs`). No text lies on the picture of the header but the parts of the top bar, each on its own piece of air.

**Under 3:1 on purpose**, because something else carries the meaning: `chart-grid`, `chart-axis`, `chart-hatch` (their labels); `chart-body`, `chart-cell-1` to `-4` on their cabinet and a healthy cell with a name, at 0.7 (the words in it); `chart-heat-1` and `-2` on their cabinet
(the `chart-lit` edge, 9.5:1 at least: a failure is never told by the fill alone); `slab-line` around a field (its text and keycap); `row-cursor-ring` against its own row (the wash).

**Corrected values (changed)**: `solid-hover`, `solid-hover-night`, `quiet-hover-night`, `danger-hover`, `row-cursor-ring`, and `sun`, which is 3.27:1 on the light air.

**The steps of a chart** go away from their ground: `chart-heat-1` to `-4` get darker in the light mode and lighter in the dark one. The four states told apart by colour (`chart-crash`, `-image`, `-other`, `-pending`) are checked for the three kinds of colour blindness in both modes.

## Typography

**Mona Sans** for the whole interface, chosen for its width axis: 102 % for the headline, 95 % for text, 89 to 93 % where it is dense, 78 and 80 % for one case each, 100 % for ticks and keycaps. **Spline Sans Mono**
for text that comes from a machine: raw messages, YAML, logs, images, keys, cron, object paths. Names of Pods and Nodes in lists are not mono.
Stacks: `"Mona Sans", "Avenir Next", "Helvetica Neue", sans-serif` and `"Spline Sans Mono", "SF Mono", Menlo, monospace`.

**Both fonts are in the repository** and in the binary (`crates/tokens/assets/fonts/`, with their source, checksum and licence text; credit in `NOTICE`). The Triage panels keep the system fonts, with Inter Tight and JetBrains Mono as their fallback.
- Mona Sans variable, roman: `wght` 200 to 900, `wdth` 75 to 125. Its `@font-face` declares `font-stretch: 75% 125%`. Spline Sans Mono variable: `wght` 300 to 700; the roles use 400 and 500. Both are published under the SIL Open Font License 1.1.
- The files ship as they are: "Mona" is a Reserved Font Name, so a subset could not keep it.
- The fallbacks have no width axis: the 89 % table and the 78 % status do not fit with them. Column widths come from a table of glyph widths in the Dioxus crate, to be measured again when the lists are ported.

**Rules.**
- The roles above are a closed list, and the role wins over the prototype **(changed)**: chart titles and values beside a chart (100 % wide there), period and tooltip (95 %), captions of a strip (400, 92 %), number in a disc (640, 95 %), context, role and legends (440, 95 %).
- The floor is 11 px. Drop a column or a chart before you shrink text. A cell of the cabinets chart carries a name only from 10.5 px of height; under that the name is in the tooltip **(changed: the prototype writes it in 10.5 px)**.
- Figures are tabular wherever they line up or change live: cells, strips, counts, ticks, clock **(changed: in the prototype a 1 is 58 % as wide as a 0)**. The large numeral and the number of a chart title stay proportional.
- Weights are folded: 530 and 550 to 540, 570 to 560, 580 and 600 to 590, 620 and 640 to 630. The toast keeps 520.
- The headline is on one line, 576 px wide at most (446 in a small window), so that it is never under the picture. A title too long for it is written at 26 (23), then on two balanced lines at 26 / 30 (22 / 25), then ends with an ellipsis, whole in its tooltip. A hyphenated name is never broken there.
- A name too long is cut in its middle: the last six characters of a Pod always show. A status, a time and a number are never cut. A tab is never cut through its count, a column is never narrower than its header, and a label never pushes a control off its row.

| Size | Small window | Every other one |
|---|---|---|
| Headline, its width | 26 / 31, 446 | 30 / 36, 576 |
| Its cause, 470 wide at most (576 for what was read, then what was not) | 13.5 / 18 | 14.5 / 20 |
| Numeral of the Overview | 44 | 58 (72 on a detail, except a Node) |
| Title of a problem; its object | 13 / 18; 12 / 16 | 14 / 21; 12.5 / 19 |
| Sentence of a link of Why | 15 (13.5 when the pane is narrow) | 15, then 16 from W 1700 and H 960 |

**Languages.** Every word comes from `kd-catalog`: English by default, French, Spanish, German, Brazilian Portuguese. Kinds and statuses of Kubernetes stay in English. The view "Degraded" is "Beeinträchtigt" in
German: tabs, buttons and strips size to their text and columns give way by priority.

## Layout

W and H are the window. The minimum is 1100 × 700.

*Small* is H < 780 or W < 1240: the header is lower, the type smaller and the rows tighter, and no part of the Overview is left out.

| Part | Rule | 1100×700 | 1440×900 | 1920×1080 |
|---|---|---|---|---|
| Sidebar | `sidebar`; `rail` under W 1350 **(changed)**, until the user folds or unfolds it | 56 | 216 | 216 |
| Header of the Overview | `band`; `band-small` when small. The top bar is in it | 188 | 230 | 230 |
| Slab of the Overview | the rest of H | 512 | 670 | 850 |
| Its three columns | 39 : 28.3 : 32.7 of the width right of the sidebar, less 24 at the left, 26 at the right and two gaps of 36 (28 when small) | 366, 265, 307 | 430, 312, 360 | 617, 448, 517 |
| Its second row | a quarter of the slab, from 160 (142 when small) to 230 | 142 | 168 | 213 |
| Its last line | 48; 38 when small | 38 | 48 | 48 |
| List or detail | the width right of the sidebar **(changed: the prototype leaves 330 px at its right, where its room showed)** | | | |

- **Overview**: over the first two columns the lead chart, with its lanes and one time axis; the problems at its right. Under them, one part per column: the cabinets, the namespaces, the free room. Then the last line: the volume claims, the Services. What is missing leaves its place to the sentence that says why. The slab scrolls only for such a sentence, under the header.
- Under H 830 a sidebar entry is 24 high. *Narrow* is a list or a detail under 770: fewer columns, actions without icons.
- **Sidebar**: 10 px of side padding; strip of the traffic lights (macOS only), context, search, tree, foot. As a rail: icons, and a count becomes a 7 px dot, in the ink of the entry when it is selected. The custom resources are one icon there, whatever the number of API groups **(changed)**.
- **Top bar**: transparent, `topbar` high. Left: fold button, title, count. Right: one pill of air with the light, live, and "Protected"; the chips stand before it, on air too. Where the bar has no room for their words they become their dot, with the words in the tooltip; the pill and "TLS not verified" are never cut **(new)**.
- **Headline**: 24 px right of the sidebar, 12 under the top bar (4 when small), on the air. A banner takes its height from it: the cause goes first, then the time.
- In a small window the shapes of NotReady and SchedulingDisabled keep their number and give their word to the tooltip when the line is short, and when one zone is too narrow for its count in words, all of them show the number alone **(new)**.
- **List**: top bar with the views, bar of tokens and filter, header, rows. No strip of figures above the rows and no chart under them **(changed: chosen by the maintainer on pictures, a list is its rows)**. The slab runs from the sidebar to the edge of the window. A row is inset by 6 at each end, so that its wash and its ring are rounded shapes on the slab. When the bar is full, the sort label gives way, then the word "Columns", then the tokens fold into a count; a view is never cut **(new)**. A name is cut once, in its middle; a status never: a long one is condensed, and the other columns give way.
- **Detail**: back, name and actions on one line; facts under it; tabs; then one sentence about the state of the object (the cause comes only from a chain already held, as in D4), one lead chart, and what explains it on two columns, `2xl` between blocks.
- **Why**: the links from left to right, cause first. The hairline between them goes from disc to disc and carries the name of the edge **(new)**. Four links: the first is the widest (1.34, 1, 0.94, 1.14). Fewer: equal columns, and one or two are 480 px wide at most.
- Every target is at least 24 px high **(changed: links in the facts line and header buttons were 18 and 22)**.

## Elevation & Depth

The interface has three levels, and none uses `backdrop-filter`. The only depth that is drawn is the one of the ornament in the header.

| Surface | Fill |
|---|---|
| Air: the window, the sidebar, the header | `air`, opaque. Behind the picture, a faint `band-glow` at the right |
| Pill and chips over the picture | air at 0.94; the pill has an inset 1 px `line` on every screen |
| Slab of the Overview | slab, opaque, from edge to edge, without a radius |
| Palette, dialog, menu, tooltip, toast | `raised`, opaque, 1 px `slab-ring`, shadow 0 24px 60px −12px `cast` |

Order from back to front: air, picture of the header, headline and slab, an open chart table, top bar, sidebar, palette, tooltip, scrim, dialog, toast, skip link.
During a dialog the strip of the traffic lights, the context block, the language button and the top right pill stay above the scrim, as today (L4) **(changed)**: one always reads which cluster, and "Protected".
The only halo is the one of an ember: 0 0 7px 1px `row-ember-halo` on the dot of a failing row. It is the light of a thing that burns, never a decoration.

## Shapes

- Radii grow with the object: `key` for keycaps and links, `row`, `control`, `button`, `table` for the table of a chart, `panel`, `dialog`; `full` for discs and dots. A nested radius is smaller than the one around it (menu 12, its items 8).
- **A disc is a Pod or a number.** On a row, the dot is the Pod or the object. A number in a disc ties two drawings of one thing on the same view: rank of an issue on the Overview, step of the chain in Why.
- **A hexagon is a status beside a word**: filled `hot` for failing, hollow `amber` for waiting. Good is a small dot, information a line.
- **Hollow or dashed is waiting**, everywhere: ring, bar, row dot, chart line. **A cross is failed.** **A hatch is not known**: app closed, or not measured. On a bar of free room it is the part no Pod can take, on a Node that is not ready or cordoned, as in the approved small cluster.
- Icons: Lucide, 24 grid, 1.75 stroke, 12 to 17 px. One icon, one meaning: Delete takes the trash can the app already has **(changed: the prototype used the cross of "remove")**.

## Components

**States, for all.** Hover and selection are immediate, without a fade. Focus is a 2 px outline at 1 px, 5 around a chart, 9 around the lead chart, whose periods stand 8 px out of it, and 2 around the cabinets (`ink` on air, `focus` on slab); a field takes a 2 px ring in place of the outline; the current row
an inset 1.5 px ring. Pressed is the next wash up, or the hover ground of a filled button **(new)**. Disabled is opacity 0.45 with its reason in a tooltip: the prototype answers with a toast, the app keeps
its rule. Busy keeps the width and changes the word ("Checking…"); no spinner **(new)**. Buttons keep the arrow pointer; `pointer` is for the objects of charts, `crosshair` for time charts.

| Component | Anatomy and rules |
|---|---|
| Sidebar entry | Icon 15, name, count. A kind without an icon of its own takes the one of its section **(new)**. Failing counts in `alarm`, counts to watch in `watch` **(changed: one colour in the prototype)**, nothing at zero. In the past a count follows its history, or goes away if it has none |
| Mode button | First in the live pill, 28 × 24: a sun in the light mode, a moon in the dark one. A click goes to the other mode and keeps it. The automatic mode is chosen in the palette. No letter key |
| Live pill | The mode button, then a dot and "live · 08:46", then "Protected". In the past: ground `alarm`, a pause sign, "State at 06:20", and "Back to live Esc" once the moment is pinned. Offline: a grey dot and "Offline · local cache" |
| Headline block | Since when; the title sentence of the first issue; one sentence of cause, from the issue already held and left out when it repeats the title; two buttons: "Why? W" and the failing Pods. Calm: "Checked at 09:12", "All is well", totals, two buttons. Read in part: what was read, then what could not be, on two lines. Nothing readable: what could not be read, with its check, and no count |
| Problem row | A disc of 20 with its rank, the first filled with `cause`; the title; its object; "since 06:29" and how long. A 1 px line over it, 76 px high at most. The whole row is a button, and it lights with its number on the chart |
| Ended row | When nothing is open: a square of 10 of the status, hollow for waiting; "13 failing Pods"; from when to when; how long. 62 px high at most |
| Buttons | Primary and secondary on air, the secondary with an inset 1 px `line`; plain, primary and danger on slab. 31 px high in a small window |
| Views and tabs | One object: selected = inverted. Views have a count, except "All". They are one Tab stop with arrows **(changed)**. The period (1 h, 24 h, 7 d) is a quieter radio group: selected = `slab-wash-2` |
| Keycap | The key as the keyboard of the system prints it: signs on macOS (`⌘K`), names elsewhere, in the language of the app (`Ctrl+K`, K1). One cap on a button and in a field, a cap for each key in the palette and the shortcuts sheet. The names are longer: a line of hints drops the one that has no room, whole |
| Filter, chips | Field 148 wide with a `/` keycap. A chip is one filter; its cross removes it. The namespace token is always there (V3) |
| Row | Dot, name in `slab-ink`, cells in `slab-ink-2`, zeros and ages in `slab-ink-3`, status in its colour and never cut |
| List check | A box of 14 in a track of `list-check` before the name, the whole track is the target. Ring at rest, filled once checked, a dash for "some". Seen on hover, on the current row, on focus, and on every row once one is checked: it fades, nothing moves. A checked row takes `row-checked`, a tint of mint, never the wash of a hover; `row-checked-2` when it is also current or under the pointer; the current row keeps its ring **(new)** |
| Selection bar | Floats at the bottom centre of a list, `md` above the edge: opaque `raised` with its ring and shadow, `selection-bar` high, radius `panel`. How many, how many are hidden in `amber`, the actions of the kind, "Copy the names", "Delete…" in `hot` last, a cross. In a narrow list the keycaps go first, then the words of the actions; the numbers and "Delete…" stay. The list keeps its height and two margins after the last row **(new)** |
| Actions of a detail | Text with an icon, no ground; "Delete…" in `hot`, last before "⋯". Each has its keycap (R6). When the line is full, actions go into "⋯": those of the kind first, from the right, then "Edit", then "Delete…", and the name is cut in its middle **(new)** |
| Logs | One bar, in the shapes of a list: the Pod and the container are chips with a chevron; the run and the levels are quiet groups, chosen = `slab-wash-2`; the mark of the errors is full, the one of the warnings is a ring; the search is the filter field, 260 to 300 wide. At the right the toggles are icons, on `slab-wash-2` while they are on, then "Paused" and the download. When the bar is full, that right group goes to a second row. A line is mono 12 on a row of 22: time and level in `slab-ink-3`, `hot` and `amber` for the levels that count, the Pod in `slab-ink` on its first line only. "12 new lines" is a primary button that floats at the bottom right **(new)** |
| Link of Why | A disc of 20 with its number: filled with `cause` for the cause, a ring of 1.5 in its status, dashed when it is only probable. Under it the icon the kind has in the sidebar and the kind, a tag ("Root cause" in the status of its link, "Start"), the state in its colour at the right, or on its own line at the left when it does not fit; the object in mono, whole; one sentence. The raw message is a `well` of radius `row`, on the cause only. Siblings stand in one column, each with a disc of 11 without a number. The actions follow the chain, and "Copied to the clipboard" stands after them, in the row, where it covers nothing; in a pane they stay at its bottom, and that word floats over the top right of the row, which is full **(new)** |
| Road of a scale-up | Under the chain of Why, one line per step: a mark of 20, the name in `text-3`, what it says, its numbers in `text-2`. The shape of the mark comes before its colour: a check in a grey ring, a cross on a disc filled with `cause`, a dash in an amber ring, "?" in a dashed ring, an empty ring. A hairline ties the marks, dashed after the step that stops. A metric is a bar of 6 with its target as a tick, the numbers beside it **(new)** |
| Issue row | 58 high, the hover and the ring of a list row. The hexagon of its severity in place of a number, since no chart here answers to one **(new)**; the title of role `sub` at weight 540 over its object in mono and its area; "6 affected"; how long over "since 06:29". Groups are a line of 34 with a chevron. The four figures under the list stand on a wash of radius `table`, their number in `numeral-title` **(new)** |
| Port-forward row | 34 high, the hover and the ring of a list row. A dot: full once it serves, a ring while it starts, an ember once it failed, two arrows while it reconnects. The address in mono, in one column; the object; the state in its colour at the right, then stop. Unfolded: its panel stands under it on one `slab-wash`, what kubectl printed on a `well`. The saved ones follow under a title, with a pin, "Start…" of 24 and a cross **(new)** |
| Access right | The answer first: one sentence of 16 at weight 500, the facts under it in `slab-ink-2`. Then rows of 34 with the hover and the ring of a list row, in sections: an icon of 17 for the kind of account or of right, never a colour, since a right is not an alarm; the name at weight 540, what narrows it beside it in `slab-ink-3`, the names of objects in mono; the verbs in mono; where, "everywhere" at weight 540; the role and the binding as links. A chevron at the end of a row that unfolds, its lines of 30 under it without an icon. A folded line has the same height: chevron, title with its number at weight 540, what it holds. What could not be read is a box on `amber-wash` over the sentence; what the page does not know is small text under a hairline, at the end **(new)** |
| Way between two Pods | The sentence as in Access right. Under it two boxes of radius `table` on `slab-wash-2`, 58 high, with the icon of the end, its name at weight 590 and its kind in `slab-ink-3`; between them a stroke of 1.5 with two gates of 24: a check in a ring for what is open, a cross on `hot` for what is closed, a "?" in a dashed ring in `amber` for what is not known. The stroke is dashed past a gate that is closed, and on both sides of one that is not known. The words of a gate stand under it, in its colour when it closes. Then rows of 34 with the hover and the ring of a list row: a check or a cross in `slab-ink-3`, never a colour, since a rule about somebody else is not an alarm; the labels in mono at weight 600; the ports in mono; what misses, in `hot` for the one label that is wrong; the policy as a link. Unfolded: a table of radius `table` on `slab-wash`, what the rule asks for beside what the other end has **(new)** |
| Right-sizing row | The sentence and the facts as in Access right. Rows of 34: a chevron of 13 first, the name at weight 540 with its kind in `slab-ink-3` and the tag "HPA", the namespace, the Pods, then for the CPU and the memory the use at weight 540 on the right of a fixed place, what is asked for in `slab-ink-3` and the bar of a list with its tick. The use alone takes a colour, with the reason at the end of the row: `hot` when a container is about to be killed or was, `amber` for the rest; what is only reserved for nothing never has one. Unfolded: a panel of radius `table` on `slab-wash`, the containers in a table with the value proposed at weight 600, the notes under it, and on the right the YAML in mono on `well`, its new values in `slab-ink`, over "Copy" (primary) and "Edit…" **(new)** |
| Point before an upgrade | The answer first, as on the page of the access rights. Then sections of rows of 34 with the hover and the ring of a list row: the ember dot for what the cluster proves, the amber ring for what is to check; the name at weight 540, why it matters, then its kind or where it comes from, its namespace and its Node in `slab-ink-3`. What was read and holds is a line with a green dot of 7, what the page can only say one with a grey dot; neither takes the ring. The versions are a line: the API server a disc, its target a ring, a dashed stroke between them, the kubelets the target accepts a band on `slab-wash-2`, the Nodes out of it in ember. The API a group of rows is about stands over them, its versions in mono. What waits for a click is a band on `well` with its button **(new)** |
| Row of the comparison | Two columns for the two sides, always the same ones, each under its name, which stays over them while the rows scroll: the large line (15, weight 560) is what tells the sides apart, the small one says the rest. Rows of 34 with the hover and the ring of a list row: a chevron, the name at weight 540 with its kind in `slab-ink-3`, what differs, then what each side has. What differs in a value is at weight 540, what is the same around it in `slab-ink-2`; "absent" and a value that is not shown are in `slab-ink-3`. **No colour**: neither a side nor a difference takes one, and the amber is only for what could not be read. An unfolded row is a block on `slab-wash` with lines of 28 in the same two columns. A group that is hidden loses the ground of its button for a hairline, with a struck eye **(new)** |
| Steps of a Rollout | The sentence as in Access right. Then one column a step, all of the same width, as high as the weight it leaves: a line of 2 in `slab-ink` on a ground of `slab-wash-2` for what is done, a dashed one of 1.5 in `slab-ink-3` without a ground for what comes, a column on `slab-wash` for the current one. The weight stands on the line where it changes. Under it a disc of 20 with the number: on `slab-wash-2` once done, inverted for the current step, a ring for what comes, a cross on `alarm` where it was aborted, the only colour. Two versions in rows parted by `slab-line-soft`: which one, its image in mono, one dot of 11 a Pod, its share in tabular figures of 17 at the right, with "of the traffic" or "of the Pods" under it. More steps than fit scroll sideways **(new)** |
| Analysis | A dot, a ring while it runs, the name, how it ended at the right, in colour only when it did not pass. In its tab, the list is a column of 330 and its row 52, with the wash and the ring of the current row. A metric is a block under a hairline: name, kind of its provider, result, then one box of 18 a measurement, a tick, a cross on `alarm` or a dash, and the message in mono. Never a measured value **(new)** |
| Scan result | The sentence and the facts as in Access right, on the page and nowhere a number in a box. Rows of 34 with the hover and the ring of a list row: a chevron, the image with its registry and its tag in `slab-ink-2` and its name at weight 540, who runs it, the critical ones at weight 600 and the high ones, then the bar of a list filled with `slab-ink-2` for the share that has a fix, and the age of the report. A zero and what is not known are in `slab-ink-3`, the second one as a dash. **No colour**: a vulnerability is not a breakdown, and no report is not good news, so neither ember nor amber nor green. What there is nothing to do about is a folded line with its number and its reason. Unfolded: a panel of radius `table` on `slab-wash`, the packages in a table under where they come from, and who runs the image on the right. An identifier is a link with a hairline under it. In a detail, the same table under the name of each container with its image in mono **(new)** |
| Rule | The sentence and the facts as in Access right. Rows of 34 with the hover and the ring of a list row: the mode first, with its icon and its word on a fixed place, the name at weight 540, what it checks in `slab-ink-2`, the tool in `slab-ink-3`, then how many break it on the right. **No colour for a mode or for a number**: a rule that blocks is not a breakdown, and a rule nobody breaks is not good news. The mode is told by its icon and its word, never by one alone. Only a rule that is not ready, or that its engine does not apply any more, is in `amber`: it does nothing. The reason why nobody knows takes the place of the number, in `slab-ink-3`. Opened: a detail with the mode as a sentence, the objects in the table of a scan result, and on the right the exceptions, what the rule applies to and who manages it, under hairlines. The button of a row shows on hover and on focus. In the popup, what would be refused is a list on `well`, before the sentence about what keeps running **(new)** |
| Row of a cluster | One sentence of 16 over the rows, the facts under it in `slab-ink-2`. A row is as high as what it says, with the hover and the ring of a list row and a hairline under it. The hexagon of the worst, a tick or a ring, then four columns: the name (15, weight 560) over the version and the Nodes, the numbers over the three worst (rows of 26 with their namespace in mono and their age), when it was read, one button. Ember and amber are for the hexagons, a Node that is not ready, "Read in part" and the age of an old reading. An old reading is dimmed as a whole, its button stays as it is. **No name and no row takes a colour of its own** **(new)** |
| Banner | One box of radius `table` under the main bar, on `hot-wash` or `amber-wash`, on `slab-wash` when it only says something; no edge. The hexagon of its severity, the title in its colour, then what to do; a command or an answer of the cluster in mono on a wash; the buttons at the right, 28 high. A code to type is in mono of 20 **(new)** |
| Access line | The same washes on one line of 34 with radius `control`: what is limited in `amber`, why, the command to copy **(new)** |
| Context picker, first launch | The whole main panel is slab, without a bar. A block of 720, 92 from the top: the title of 26, one line that says where the contexts come from, then the choice on `raised` with its ring and shadow. The field is the one of the palette, the rows are 54 with the shapes of a list row: the name over its host in mono, the way in, the last visit. The marks are small tags with a ring, the look-alike in `amber`. The files opened in the app stand in a second box under it **(new)** |
| Assistant | A panel at the right of the main panel, opaque `raised` with its shadow. The line of where the data goes always stands under its title, on a wash. A question is a box on `slab-wash-2` at the right; a read is a dot and one line of 12, `hot` when it failed; the answer is text of 13.5 without a box, its code on a `well`. A proposal is a box on `slab-wash`, the title of a deletion in `hot`, its buttons plain. A turn that failed is a banner in its place. The suggestions are quiet buttons **(new)** |
| Facts, links, paths | Label column of 96 at least; small rows of `row-small`. A link is `slab-ink` with a 1 px line under it, never blue. A path between objects: steps on `slab-wash`, own object on `slab-wash-2`, a failing one ringed `hot`; an arrow between two; a broken link is dashed with a cross |
| Protected dialog | Width `dialog-width-recap` **(new)**: title, recap, consequences, "Cancel" focused, action. What a delete does is one box, the same for a prune, a delete that is forced and a finalizer taken away: `hot-wash`, radius `control`, no bar at its side, its last line in `hot` **(changed: Triage had a bar)**. Content and 500 ms guard are those of L8. A choice (the prune of a sync, a hard refresh) is one box to tick, the box of the list check, under the consequences and never ticked at first **(new)**. It opens under the control that called it, 10 px inside the window; called by a key, under the row or the name |
| Group dialog | The protected dialog, for several objects: every name with its namespace and the start of its UID, in a box that scrolls; then what is skipped, then the consequences. While it sends, "7 of 12" and a bar of 4 px stand on the line of the buttons, and nothing moves. The result has one well per reason, on `hot-wash` for a refusal, on `amber-wash` without an answer, on `slab-wash` when it was not sent, no bar at its side **(new)** |
| Panel of the shells | The bottom of the main panel, on slab, under the screen whatever it is; a hairline over it. A third of the window high (180 to 420); enlarged, it takes the place of the screen; folded, its line of 38 is left. One tab per shell: mark, Pod in mono, container in `slab-ink-3`, cross; selected = `slab-wash-2`. The marks differ by shape: ring, dot, dash, diamond. At the right the keycap of the way in or out, enlarge, fold. The terminal is mono 13 on lines of 17, so that box characters join; the solid cursor is there only with the keyboard. Its sixteen colours are inks of this file, an exact one is moved until it reads. Why a shell ended is a line under its last screen, on `hot-wash` when there is something to read **(new)** |
| Change of a Helm release | In the place of the tabs: a title of 17 with its note, its buttons at the right, then two columns, 368 for the second one. Editor: the text field of the YAML tab, and the four sources of the chart as radio lines parted by `slab-line-soft`, the chosen one unfolding what it asks. What changes: lines of 34, kind, name in mono, number of fields, then the word, green for what comes, red and struck out for what goes; an unfolded one has the well of the changes of an edit. The chosen version or revision has the wash and the ring of the current row. While it runs, a band on `slab-wash`, radius `table`, over the Overview: ring, title at weight 560, time, "Stop…". A failure is the critical banner, with the answer of `helm` in mono **(new)** |
| Files tab | A bar of the logs: container, up, the path as a field of mono whose folders are buttons (a field to type in once `/` is pressed), read again, then the two copies as quiet buttons that say why when they are off. Rows of 34 under a header: icon, name in mono (a folder at weight 540) cut before its end, where a link leads in `slab-ink-3`, size at the right, date, owner, rights; the download icon is there on hover and on the current row. A list that cannot be read is one sentence and its button, in the middle. A copy is a line of 44 on `slab-wash`, radius `table`, over the foot: name, a bar of 4 in `slab-ink`, how far, stop; on `hot-wash` when it failed; on another screen the same line is a toast that stays until it is closed. The foot says how much there is and the limit of a copy **(new)** |
| Other dialogs, menus | `dialog-width`; 760 for the text of a creation, which scrolls inside the dialog on the `well`, what is refused over it **(new)**; menus from 230, items `menu-item`. First item focused. Focus goes back to the button that opened them |
| Incident report | A wide dialog, 1000 at most and as high as the window lets it **(new)**: title, and the problem beside it in `slab-ink-3`. The text on the `well` in mono, as it will be copied, under the field of the notes; what was hidden is marked on `amber-wash`. At the right 272 for the two lengths as tabs, the parts with the box of the list check and one small line each, `amber` when something could not be read, then what to know before pasting it, on a wash. One dark button, "Copy the report"; its opener is a quiet button beside "What changed just before" |
| Palette | 24 px right of the sidebar, 58 from the top, no scrim. The headline hides under it **(changed)**. Match underlined in `focus`, not bold |
| Tooltip, toast | 16 right and 18 below the pointer. Toast: weight 520, one at a time, 3.4 s, bottom centre, above a bottom bar if there is one **(changed)** |
| Empty list | Title, one sentence when it adds something, "Clear the filter" when a filter, a view or a namespace hides the rows. Loading: the chart or the rows to come breathe once every 1.8 s. The Overview that waits for its first Pods has its title in its place and the axes of the chart to come, and no figure |

Accessibility: the picture of the header says nothing, so it is hidden from a screen reader. Every mark of a chart has its words: a sentence when it is pointed at, and a row in the table of the chart. Screens that are not shown are `inert`. A skip link comes first. In a list, a screen reader must reach the columns (the prototype hides them). The box of a row is a `checkbox`, the one of the header can be `mixed`, and `aria-selected` stays the current row; the selection bar is a `toolbar` and its count is announced politely. The cells of a table are `gridcell`s, and the entries of the sidebar are links, the one of the page shown with `aria-current`. The whole app was read through the accessibility bus of Linux (AT-SPI) while its features were played; no person with a screen reader has tried it yet.

## The header

A ring cut into 420 thin blades, pearl on one side and brushed steel on the other, drawn once and left still. It is the only 3D in the app and it is on the Overview only.

- It stands at the right of the headline. Nothing of it is drawn left of `fx-clear` (`fx-clear-small` in a small window), so no title ever lies on it.
- It is never warm: a warm colour means a failure in this app.
- Under the pointer the blades near it turn, then come back. It has no other movement after its entrance. Under a dialog, a menu or the palette it stays as it is.
- One shape, always the same: it is a face, not a decoration that changes. In the dark mode it is the same ring in less light.
- It knows nothing of the cluster and says nothing of it (O10 of `docs/behaviour.md`).
- Without WebGL 2 the header is its ground: air with a faint glow at the right. That is a finished look, not an error.
- One picture is the mean of 160 passes. They add up in the first moments, then nothing is drawn any more. The page never waits for it.

## One truth for the seats

One function gives the ordered cabinets with their Nodes: the drawing, the keyboard and the table read it. In the chart a cabinet is a group of Nodes of one zone and nothing else: no number, no rack, no U is ever written.

**A seat is stable.** At start, Nodes are sorted in their zone by creation time, then name. After that a Node keeps its seat while it exists, a new one takes the first free seat of its zone, and a removed one leaves a blank. A cabinet holds 2 Nodes in a cluster of up to 12, 7 up to 90, 14 up to 500; the size is chosen at start and kept until the next start or context, even if the count crosses 12 or 90.
**Above 500 Nodes nothing has been tried.** Until reading is measured there, larger clusters have no cabinets chart, and one sentence in its place says so.

## Charts

**Rules.** `charts.js` inside the prototype is the reference for the form of each chart. Its light palette is dead code: the colours of the light mode are the ones of this file.
1. One lead chart per page, one sentence above it, small charts under it. One axis per plot; two quantities are two plots on one time axis.
2. Healthy matter is pearl or slate; colour is for problems. Stack order never changes: CrashLoopBackOff, ImagePullBackOff, other failures, Pending.
3. The last point of a curve equals the counter beside it, and the parts of a bar add up to its total. Labels sit on the marks; a legend carries the values. Marks are thin: lines 1.2 to 2 px, threads 0.8, bars 5 to 10 px.
4. The app records only while it is open. A closed period is hatched and named, never a zero. "≥53" means at least. A number read at another moment than the one shown says so ("at 08:46").
5. Without metrics-server: one calm sentence, the word "requested" in place of "used", a dash for the value. Never an empty meter.
6. Every chart takes the keyboard: arrows move, Space pins, Enter opens, `T` shows the same numbers as a table, Escape releases. It speaks the sentence of the current mark.

**The lead chart of the Overview** stacks, on one time axis: the numeral and its sentence; the legend with values; the *threads*, one line for 1, 2, 5, 10 Pods and so on, the smallest step that leaves 5 px between lines; the numbered causes;
the lanes for restarts, Warning Events, syncs (refused ones point down) and unavailable Nodes. A `chart-fibre` line crosses everything at the time of the main cause. It starts in the chart, has no glow, and its time stands beside it at the top; there is no line when the cause is outside the range. When all is well, the total of Pods leads. A number of the scale never stands beside the legend or right under it, where it would read as one of its values: it stands at the other end of its line, before the threads that rise over it and clear of the line of the main cause, or it is left out. The numbers of the causes stay in the width of the chart, since the list at its right has the same ones. A closed period that starts under the numeral or the legend is hatched from their foot.

**One shared state.** The charts share what is pointed at or pinned: a moment, a status, a namespace, a Node, an issue. Hover points and Escape releases. A click pins a moment, a status or a namespace; a second click on a pinned namespace opens it. A click on a Node cell or on a problem opens it.

| Point at | Charts |
|---|---|
| A moment | Crosshair; the headline, the lead chart and the counts of the sidebar take the full numbers of that moment; the future fades |
| A status, a namespace | The others fade; the zones of the cabinets count again |
| A Node | Free room becomes that Node |
| A problem | Its row and its number on the chart light together |

The cabinets, the namespace bars and the problems know only what is *still failing or open now*, from the moment each one began. The page says it: "The Nodes and the namespaces show only the Pods still failing now".

**What each chart needs.** *Today*: the UI already receives it. *Core*: the core holds it, no message carries it. *Read*: a new read of the API server. *Metrics*: `metrics.k8s.io`, read every 30 s and kept for an hour in memory (rules M1 to M5 of docs/behaviour.md), with the requests and limits of the containers. *Past*: the Prometheus the user picked for the context (rules M6 to M10): the usage charts of a detail then have the periods of the Overview, a time axis, and one quiet word for where they come from; a line more than three times over the curve leaves the frame, and the legend says so with "↑". Drawn today: the meters of the Pods and Nodes lists and of a container, usage against request and limit in the detail of a Pod, a Node and a workload, "used" in the free room. In **bold**, the pages a chart leads. Containers, conditions and related objects come after the charts, in the order of D4.

| Chart | Question | Where | Data |
|---|---|---|---|
| Threads by status | What broke, when, how much | **Overview**, **Namespace with failures** | Today, in 1 h or 6 h steps beyond the 1 h range. By namespace: Core |
| Lanes | What moved with it | Overview, **Events**, **ExternalSecrets**, **Secrets** (lists) | Today |
| Problems | What is wrong, since when | **Overview** | Today: the open issues, else the troubles of the period that ended, from the history |
| Free room | Is there room left | Overview, Namespace, quota | Read; "used" is Metrics |
| Pods not Running by namespace | Who is hit most | Overview, Issues, Namespace | Today for the first five, failing only. The rest: Core |
| Cabinets | Where are they | Overview, Nodes up to 12, one workload | Core, and Read for the zone of every Node |
| Replicas, ready endpoints | How many answer | **Deployment**, **StatefulSet**, **Service**, **Ingress** | Today for one object; state of each Pod: Core; Ingress: Read |
| Places of a Node | What is on this Node | **Node** | Today, less the exact status and start of each Pod |
| Usage against request and limit | Is it near its limit | **Pod that started**, **Nodes up to 12**, Node, Deployment, Namespace | Metrics and Read. Curves begin when the app opened |
| Story of each Pod | What did it do | **Pod not started**, **ConfigMap**, workload, Service | Core: the journal exists, nothing reads its Pod entries, and they lack the CrashLoopBackOff status |
| Who uses the most; requested but unused | Where does the memory go | **Namespace without failure**, **Deployments**, **StatefulSets**, Node, workload | Metrics |
| How full are the Nodes; why does it wait | Is there a place | **Nodes above 12**, **Pending Pod** | Read |
| How full a volume is, against its size | Is it nearly full, since when does it grow | **Claims**: a bar in the list, a curve that leads the detail | Past: the Prometheus the user picked (rules M19 to M25). Without one, one quiet word. In how long it is full is an estimate: words, never a line |
| Steps of a canary | How far is it, what comes next | **Rollout** | Today: the steps and the weight of the object, and the share of the Pods when no router tells one. It is a plan, not a curve in time: no date on its axis |
| Reserved storage | How much, what waits | **Claims**, StatefulSets | Today when the claims list is open; size of a Pending claim: detail only |
| Runs and next runs | Does it fail, is it slow | **Jobs**, **CronJobs** | Today when the Jobs list is open. A CronJob detail already receives its Jobs, without start, duration or result. Next runs are not computed |
| Age of the last sync | How stale | **ExternalSecret**, **Secret** | Today for the strip of 24 hours of an ExternalSecret. Core for the exact time of each success. The time of a refused try is recorded nowhere: do not draw it |
| Open since | For how long | **Issues** | Today. A start the cluster did not give reads "seen since" |
| Expiry; ready or not, one square each | What is next, how many are broken | **Certificates**, **TLS Secret**, **Ingresses**, **Applications**, **Services** (list) | Today on their own lists; Services: Read |
| Meters and 24 h strips in rows | The object in one line | Every list but Port-forwards | Counts today; CPU and memory: Metrics; how full a volume is: Past |

- A chart ships when its data is true. Until then it has no empty place: the others close up. The app counts in whole hours in UTC with a partial last one. Until the core gives rolling hours, a label says "since 08:00", from the start of the bucket, not "last hour". It also counts Succeeded and Unknown Pods, which have no place in the threads yet.
- Thresholds of the prototype, still to be confirmed: 90 % of a limit, a quota or a Node; 1.25 × the sync period; 1.3 × the median run; 7, 15 and 30 days for a certificate.
- **Never drawn**: network traffic, requests per second, latency, disk activity, temperature, power, cost, a rack or U number.

## Do's and Don'ts

- Do: give every colour a second sign, a word or a shape.
- Do: read seats, counts and order from the one shared source.
- Do: keep the ornament in the header of the Overview.
- Do: check a screen at 6, 40 and 500 Nodes, calm and broken, in both modes, at 1100 × 700, and in German.
- Do: take every value from `kd-tokens` and every word from `kd-catalog`.
- Do: say in plain words what is not measured, not allowed or not known.
- Don't: put a picture behind data, let the ornament say something of the cluster, or add a second one.
- Don't: add blue neon, a hologram, smoke or a blinking light.
- Don't: use `alarm`, `hot` or `row-ember` for a brand, a hover or a selection.
- Don't: put text on the picture without its own piece of air under it.
- Don't: mix the two looks inside one panel, or invent a colour for a surface that is not drawn.
- Don't: draw a chart because it is beautiful when its data is estimated.

## Motion

- **Approach:** quiet. Hover, selection and focus are immediate. Every move can be cut by the next gesture and none blocks a key.
- **Easing:** `cubic-bezier(.22,.8,.24,1)` for entrances, `ease` for fades.
- **The one authored moment:** the blades of the header come in, once per launch.

| What | Time |
|---|---|
| The blades come in, once per launch | 1.1 s |
| Mode, from light to dark or back: the picture and the grounds together | 260 ms |
| Content out; content in; sidebar | 90 ms; 340 ms after 160 ms; 340 ms |
| Palette; toast; tooltip; scrim; dialog and menu | 220; 260; 120; 200 ms; none |

- **The mode**: the grounds fade and all the inks flip in one step of 50 ms at the middle. They never cross slowly: for a moment text and ground would be the same grey.
- **At rest nothing is drawn.** The picture is still once it is finished: not one frame is drawn while the pointer is elsewhere, on another screen, or in a hidden window. The wash of a row whose status changed stays as it is today (R5).
- **Reduced motion** (R4, followed live): the header is one still picture, without an entrance and without an answer to the pointer; no breathing while loading; a plain fade of 160 ms at most. The mode changes without a fade.

## Status and migration

The frame and the Overview are ported since 2026-12-23, the lists, the detail, the logs, Why, Issues, the port-forwards, the banners, the context picker and the assistant since 2026-12-24. No screen is left in the shapes of Triage.

**Drawn in the app, not in the prototype.** The rail with every kind the cluster serves; the states of the connection in the foot; stale watches, TLS and resync marks; the language button and the "⋯" menu; the shortcuts sheet. They follow the rules below.

**Not drawn yet.** Namespace popover, column chooser, row menu;
saved views of lists other than Pods; recap of the protected dialogs, scale, drain, shell;
the Linux title bar.

**Extending the look to them.**
1. Structure, words and behaviour come from the Triage document and `docs/behaviour.md`. Only the skin changes.
2. Navigation is air. Anything that holds data, text or a choice is slab. What floats is opaque `raised` with its ring and shadow.
3. The short names of Triage (`--app`, `--text`, `--critical`) are the ones the components are written with. The module `room` gives each one its colour of this file, once on slab and once on air. A new component uses them, and never writes a colour. `--accent` is an ink: there is no blue.
4. If a surface needs a colour or a size that is not here, it is drawn and approved first, then added to this file.
5. A chain of more than four links keeps a vertical rail, with the discs and the letters of a link of Why. So do a page under 900 and the pane of Issues.

**Where the prototype contradicts `docs/behaviour.md`.** "Behaviour" means the prototype is not followed. "This file" means the rule is rewritten there first, before the screen is ported; until then the rule stands. Where a size, a face or a colour written in `docs/behaviour.md` differs from this file, this file wins.

| Rule | Prototype | Wins |
|---|---|---|
| L8, protected dialog | Smaller, without recap, identity, UID or 500 ms guard; a click outside closes it | Behaviour. This file gives the look and the place |
| L8, edit | "Apply" without "Check…"; Escape leaves with a draft | Behaviour: dry run, list of changes, then the dialog |
| L8, port-forward | `localhost`, one field, Enter confirms | Behaviour: `127.0.0.1`, recap, two ports, "Start" |
| L8, actions | "Synchronize" on an ExternalSecret; a refused action answers with a toast | Behaviour: the first is a new write, not drawn until L8 has it; the second is dimmed, with its reason |
| D3, V5: Why only while failing, asked only when picked | Every Pod has the tab; a failing one opens on it | Behaviour: asking widens the watches on Secrets. A detail opens on Overview; the Why button and `w` are a pick |
| V4, detail | Takes the place of the list | This file, since 2026-12-24: a page in the place of the list. Kept from V4: `j` `k` to the next object, Escape back to the same row and scroll; and what a selection may cost (V5) |
| V1, no chart outside the dashboard | Strip above every list, charts under short ones | Behaviour, since 2026-12-24: neither |
| V2, views; V3, namespace token | Views only on Pods, with a count on "All"; chips only when a filter is set | Behaviour |
| K1: `l` is Logs, `1` to `4` are the views of the list shown, Escape | `L` changes the light, `1` to `4` always go to Pods, Escape also leaves the list | Behaviour. The light has no letter; on the Overview `1` to `3` keep setting the period |
| K1, new keys | `b` folds the sidebar, `T` shows a chart as a table, `w` on the Overview opens the main issue | This file |
| K2, palette | 560 wide at the left, no scrim | This file for place and size. Content and Escape: Behaviour |
| R9, chain | Left to right | This file for the direction, since 2026-12-24: ← and → move along the chain, then to the tab beside, `j` `k` ↑ ↓ keep working (R3). Dashed probable links, raw message and copy: Behaviour |
| I1 to I7, Issues | One numbered list, rows of 58, opens the issue in the room | Behaviour for tabs, groups, limits, menus and the pane beside the list. This file for the row, since 2026-12-24 |
| Sidebar | 19 fixed entries, nothing folds | Behaviour: every kind served, sections that fold |
| O4, O5, O7 | Going back in time, an hour of light, the shared state of charts | Behaviour: written there since, with two lights |
| Words | "Stale" for a late sync, "refused" for a failed one, "run now" for a CronJob | `kd-catalog`: "Late", "Failed", "Trigger…" |

**What the port changed in the code, and what is left.**
- `kd-tokens` stays the only source: its module `room` holds the front matter of this file, and a test compares the two. The Triage palettes are gone since 2026-12-24.
- The page policy did not change. It refuses remote fonts, inline styles and foreign scripts, and no worker is allowed. Fonts are bundled, styles are classes or set by code.
- The picture of the header is drawn by one script of the app, its only one, served by the page itself from the binary. It is handed nothing of the cluster (O10 of `docs/behaviour.md`, and the README of the UI crate).
- The module `room` of `kd-tokens` and the prefix `room.` of the catalog keep their name: it means this look, not a room.
- Left: the type sizes and the durations change with their screens.
- Defects of the prototype, not to copy: the two broken hovers, the two width jumps, "1 Nodes" and unspoken refused syncs in the spoken text, the sentence about metrics read twice.

## Decisions Log

| Date | Decision | Rationale |
|---|---|---|
| 2026-12-22 | A server room in real 3D, seen standing in the aisle | The maintainer asked for real 3D, set the flat directions aside and chose this room between two playable ones. People who run servers must recognise it at once |
| 2026-12-22 | Mona Sans and Spline Sans Mono replace the system fonts | They come with the approved prototype. One variable family covers the headline and the dense table by its width axis |
| 2026-12-22 | Safety rules win over the prototype | The protected dialog, the edit check and the cost of Why protect the user. They are not a look |
| 2026-12-22 | Prototype approved by the maintainer. Status: target, app not ported | Triage moves to `docs/design/triage/DESIGN.md` and stays the reference of what ships |
| 2026-12-22 | The frame and the Overview are ported | One frame for every screen at once, then one screen at a time. The two looks never mix inside one panel |
| 2026-12-23 | Checked rows and group actions in every list. Sizes: track 32, bar 44, 14 over the edge, dialog 560 | Asked by the maintainer: delete several objects at once. Drawn first. A checked row has its own wash, so that it is never taken for the current row or a hover. The bar and the dialog float over the list, so they have the slab look before the list is ported |
| 2026-12-23 | The server room leaves the page; one abstract effect, a ring of blades, in the header of the Overview | The maintainer, on the full room: beautiful, but not professional enough, and clarity is lost. On racks in the header: no, an effect that depicts nothing. The blades were chosen among four. Clarity first: data lies on plain slab |
| 2026-12-23 | Two lights in place of four, and a list of the open problems beside the lead chart | Four hours served the room. The list takes the place the room left and says in words what the numbers on the chart are |
| 2026-12-24 | A light mode whose panels are light, and one dark mode for the window and its panels. The slab family has two values, and every screen takes them. Automatic follows the system, no more the clock | The maintainer: "in the light mode, the contents are dark". Two families that did not agree read as a mistake. No blue is left anywhere |
| 2026-12-24 | A panel at the bottom for the shells, with tabs, that stays from one screen to the next | Asked by the maintainer: the shell of a Pod in the app, as Lens does, rather than in another window. Drawn first and approved. The one panel that is not tied to a screen: a shell goes on while one looks elsewhere, and its tab is where one sees that it does |
| 2026-12-26 | How full a volume is may be drawn: a bar in the list of the claims, a curve against its size in their detail. It leaves the list of what is never drawn | Follows from the pictures of the list and the detail, which the maintainer said yes to. It was on that list because the API server does not know it; the Prometheus the user picked does. Amber from 90 %, with the number in a heavier face. The time left is an estimate, so it stays in words |
