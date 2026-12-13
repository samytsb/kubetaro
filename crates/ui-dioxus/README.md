# kd-ui-dioxus

The Kubetaro desktop app (binary `kd-dioxus`), drawn in a Dioxus 0.7 desktop webview
from the kd-shell live host (the context of `--context`, else the kubeconfig's
`current-context` once a context was opened in the app; on the first launch the context
picker with nothing connected until a pick), in the "Triage" window
(`docs/design/triage/`, DESIGN.md):
a full-height sidebar (the context switcher, "Search or run…", the entries with their
failing counts, the connection, the language button and "⋯" in its foot) and the
content in an inset panel under one main bar per screen (title and count, live, read
only). The screens: the **Issues** screen the app opens on (frame A1, Cmd+0 or G then I
from anywhere: one row per problem grouped by root cause, the tabs Open, Watching and
Resolved today, the healthy strip and the recent events, the issue pane with its "Why?"
and "Check the permission"), the "Overview" dashboard (health line, KPI tiles
with sparklines, Workloads,
Cluster, Deployments, External Secrets, Réseau, Stockage and Événements récents cards,
range 1 h / 24 h / 7 j, every card clickable to its section, G then O),
the context picker (frame A7: the whole main panel, the contexts, "Open a kubeconfig
file…"), and the lists (frame A2): Pods, External Secrets, Argo CD,
cert-manager and every kind, each with its saved views and their counts in the main bar
("All", "Failing 312"..., keys `1` to `4`), its filter row (the namespace token, the
token of a saved view, the `/` filter, the sort label) and the **peek** of its selected
row on the right (440 px, docked from 1 280 px, a drawer below): status, the cause
banner of a chain the app already holds, containers with linked object names,
properties, "Open ↵", "Logs l", "Shell s"; `w` swaps it for the "Why?" chain. The
charts are on the dashboard only (no chart band, no KPI tiles, no key-hint strip on a
list).

The **detail page** (frame A3, `src/ui/detail.rs`, rules D1 to D8 of
`docs/behaviour.md`): the main bar is its breadcrumb (← ⌘[, the list, the namespace,
the name; "Logs l", "Shell s", "⋯" and the state chips), a header with the status badge
and one meta line, the tabs Overview, Why (its red dot), Events (their count), Logs and
YAML. The Overview has the cause banner, the containers, the conditions and the latest
events on the left, the related objects with their states, the properties and the
labels in the 330 px column on the right; it reads only what the app holds. The **Logs
tab** (frame A6, `src/ui/logs_tab.rs` on the buffer of `src/logs.rs`): Current or
Previous run, the levels with their counts (read once per line, stack traces keeping
their level), the search "3 / 9", Timestamps, Wrap, Follow, Paused, the download
(`~/Downloads`, never over a file, 0600) and "N new lines · resume End".

The **assistant panel** (⌘J, rules C1 to C6 of `docs/behaviour.md`, DESIGN.md
"Assistant panel"): a 440 px drawer over the right of the screen, above the peek, that
asks an OpenAI-compatible server about the open context once the user set it up. It
reads and proposes, never acts: a proposal is a card whose button opens the usual
delete or port-forward dialog.

The crate imports `kd-api`, `kd-shell`, `kd-tokens` and `kd-catalog` only (no
Kubernetes type, no kd-core type). Every word on screen comes from `kd-catalog`, in the
language of the UI: English by default, or French, Spanish, German or Brazilian Portuguese
from the language button of the sidebar foot (`src/language.rs`) or `--lang`; the theme is
dark only (light is planned for v0.2). Below, a label is quoted in English where its
English text is settled (Overview, Why?, Protected, Show values, Copy chain, Diagnostic
report), else in French, as the French locale that the tests pin
(`Catalog::french_utc()`) shows it.

## Build and run

This is its own Cargo workspace (excluded from the root one). No `dx` CLI is needed:
the stylesheet and the fonts are served by the app itself (`kd://`, below), not by the
Dioxus asset pipeline.

```sh
cd crates/ui-dioxus
cargo run --release                       # the current-context, or the picker
cargo run --release -- --help
cargo test                                # unit tests, keyboard tests, headless renders
cargo clippy --all-targets -- -D warnings
```

Options (rule R7 of [`docs/behaviour.md`](../../docs/behaviour.md); `--help` prints
them): `--window WxH` (default 1440x900, minimum 1100x700; `--size` is an alias),
`--window-bounds X,Y,W,H` (pins the window origin and content size, in whole points; it
wins over `--window`), `--open-picker` (the context picker at start) and
`--lang en|fr|es|de|pt` (region forms such as `fr-FR` or `pt_BR` too; anything else is
an error), the language of the run. Without `--lang` the window opens in the language
last picked in the app (`preferences.toml` in the app folders of `HOME`), else in
English. The kd-shell flags (`--kubeconfig`, `--context`, `--log-level`) are in "Live
mode" below. Any other option is refused (exit code 2).

### Static pages for a review

No check opens the app in a window. For a look at the screens, the SSR tests write
each of their renders as a standalone page when `KD_DIOXUS_DUMP_DIR` names an existing
folder: the app rendered once without a window (dioxus-ssr) on fixture data, in French
(`Catalog::french_utc()`), with the real stylesheet and fonts (as `file://` URLs),
movements off, the `.app` box at 1440 x 900. `tests/smoke.rs` writes the picker, the
Pods list, the ESO view and its drawer, the chains, the Argo CD and cert-manager lists
and the diagnostic report (`screen-1`, `screen-2`, `eso`, `eso-drawer`, `chain-s1`,
`argo`, `cert-manager`, `diagnostic`...); `tests/live.rs` writes the connection states
of a real `LiveHost` (`live-approval`, `live-device-code`, `live-expired`...). The
fixture pages render as the live host does: a fixture is connected as `kind-admin`
with its identity confirmed (`fixture::healthy_connection`), so a page shows a banner
or a dialog only when its test sets one; frame A7 (`welcome*`) is not connected.
Render them with headless Chrome:

```sh
mkdir -p /tmp/kd-dump
KD_DIOXUS_DUMP_DIR=/tmp/kd-dump cargo test --test smoke --test live
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new \
  --disable-gpu --hide-scrollbars --window-size=1440,900 \
  --screenshot=/tmp/kd-dump/screen-2.png file:///tmp/kd-dump/screen-2.html
```

Fonts: the system fonts first (SF Pro Text, SF Mono); Inter Tight and JetBrains Mono
(variable files in `crates/tokens/assets/fonts/`, `kd_tokens::font_plan()`) are the
bundled fallback off macOS, then the generic families.

## Triage: the window, dashboard, lists, peek and mouse

The look follows `docs/design/triage/` (DESIGN.md has the tokens; Aurore, in
`docs/design/aurore/`, is history). What the UI adds on top of the tokens:

- **Window** (`src/ui/mod.rs`): the sidebar on the window background (`ui/sidebar.rs`,
  its foot in `ui/foot.rs`), then the main panel inset by 8 px: the main bar
  (`ui/mainbar.rs`), the one banner slot, the screen and the docked peek. While
  a dialog is open, the main panel, the sidebar entries and the foot are `inert`; the
  context switcher and the language button stay usable (L4).
- **Sidebar**: the context switcher (opens the picker), "Search or run…" ⌘K (opens the
  command palette), Overview, "Assistant" ⌘J (opens and closes the assistant panel,
  marked while it is open), "Pinned" (Pods,
  Deployments), "Add-ons" (External Secrets, Argo CD and cert-manager when served),
  "Resources" (one section per kind category, folded until opened), "Custom
  resources" (folded, with its count); j/k also stop on the section titles, where
  Enter opens or folds the section. Above the foot, "Redirections de port"
  (`ui/port_forward.rs`, only while the host has a forward): one row per forward,
  newest first (dot, full `http://127.0.0.1:<port>`, object and remote port, the state
  word in English, Stop or Remove), four visible before it scrolls; the rows follow the
  entries in the j/k cursor; a click or Enter opens its popover to the right of the
  sidebar (copy the URL, open it while Active, stop, start again, remove, the kubectl
  output of a failure; Tab goes round its buttons, Escape closes it). Counts: failing in critical text (failing Pods,
  failing ExternalSecrets), to watch in warning text (degraded Deployments, NotReady
  nodes and pending claims from the dashboard summary); Argo CD and cert-manager from
  their periodic readings (Applications Degraded or Missing failing, OutOfSync to
  watch; Certificates not Ready failing, ending within 30 days to watch), else from the
  rows of their view while it is open. The foot: the connection with the identity (or
  "Cancel") on the line under it, the language button (its menu opens upward), "⋯" with
  "Assistant settings…" and "Diagnostic report…" (↑ ↓ between them), and the last
  notice above them.
- **Assistant panel** (`src/assistant.rs` plain, `src/ui/assistant.rs` drawn,
  `assets/assistant.css`): the last child of the columns, absolute at the right
  (`--peek-w`, above the peek drawer), not modal, inert under a dialog. The header
  (context, settings, new conversation, close), the notice of where the data goes
  (always shown while set up), the conversation as a keyed list on `MessageKey`
  (questions, reads, answer text, proposal cards, end notes; it follows the end while
  the user is within 24 px of the bottom), and the composer (Enter sends, ⇧Enter a new
  line, Escape closes, at most 4 000 characters; Stop while a question runs). The answer
  text goes through the small safe renderer of `src/assistant_text.rs` (paragraphs,
  bullets, `code`, fenced blocks with "Copier"; no HTML, no link). Its settings dialog
  is `src/ui/assistant_settings.rs`: base URL, model, the key in a password field that
  is never drawn back (saved or forgotten on a `kd-ui-keychain` thread through
  `Source::key_store`, the store `main.rs` gives the host), "Enregistrer et tester".
- **Main bar**: the title and the count of the screen (the dashboard's range switch
  next to them), then the stale watches chip, "n not decoded", the resync progress,
  the TLS badge, "Live · HH:MM" (the objects watched in its tooltip) and "Protected"
  with its lock (which never shrinks; the other items end with an ellipsis in a narrow window). It
  stays above the scrim of a dialog; dialogs are centred over the main panel.

- **Issues** (`Screen::Issues`, `src/issues.rs` + `src/ui/issues.rs` +
  `assets/issues.css`): the screen at start (frame A1). Main bar tabs Open / Watching /
  Resolved today (keys 1, 2, 3); group headers Critical and Needs attention (34 px,
  foldable: a click, Enter, ← →); rows of 44 px (severity icon, title sentence, mono
  `ns/name`, "N affected", area, age); the healthy strip (four stats with sparklines,
  each opens its list) and the recent Warning Events; the issue pane (452 px, the slot
  of the peek: docked from 1 280 px, a drawer below) with the issue's header, the shared
  "Why?" (`ui::why::issue_pane`), "See the full why `w`" for an Application or a
  Certificate, "Check the permission" and the actions. Data: `IssuesUpdated`,
  subscribed while the screen is shown (`ui::subscribe_issues`); moving over the list
  sends nothing (`docs/behaviour.md`, I1 to I7).
- **Dashboard** ("Overview", `Screen::Overview`, `src/ui/overview.rs` +
  `assets/overview.css`): the second entry of the sidebar. Health line, four KPI tiles with a
  sparkline, then seven cards: Workloads (stacked area), Cluster (ring), Deployments
  (bars per namespace), External Secrets (bars, failure window, app-closed hatching),
  Réseau, Stockage (squares), Événements récents. Two rows from 1 340 px, three rows
  and a scrolling page below. Range 1 h / 24 h / 7 j (keys 1, 2, 3), card cursor
  (j/k, Home/End), pinned mark (h/l), Enter opens the card's section. Data:
  `OverviewUpdated` and `OverviewSeriesUpdated`, subscribed once per context and range
  (`ui::subscribe_overview`).
- **Lists** (`src/lists.rs` plain, `src/ui/lists.rs` drawn, `assets/lists.css`):
  the saved views of each list (`lists::views`: the fixed ones of Pods and External
  Secrets, those the kind of a generic table announces, `KindView::views`), keys `1`
  to `4` (`lists::digit`), the counts of the core (`TableSnapshot::view_counts`, no
  request, kept row by row by the core); the filter row and its tokens
  (`ui::lists::filter_row`). The columns are as wide as what they hold
  (`table::fit_columns`): the widest of the header and of the values drawn
  (`table::Want`, measured with the advances of the UI font, `text::ui_text_width`),
  never narrower while the same list scrolls (`table::ColumnMemory`); the room to
  spare goes by `fr`. Short of room, a table gives up columns by priority (Node and
  the Restarts header of Pods, the IP columns of a generic kind, the 24 h strip of
  External Secrets, as soon as a value would be cut; the last columns when much more
  is missing), then the column with the most room over its narrowest width gives it,
  the name last (middle ellipsis); a status, a time or a number is never cut.
- **Peek** (`src/peek.rs` plain, `src/ui/peek.rs` drawn): opened by a selection,
  closed by Escape, `w` for its chain view; what it may ask for (the detail of a row
  of the Pods or External Secrets list, built by the core from its state, decided by
  list and not by kind; never the chain of a Pod, never a request: rule V5 of
  `docs/behaviour.md`, `tests/peek_live.rs`, which also walks the Pod of the testkit's
  namespace without ExternalSecrets and a generic table of ExternalSecrets in a
  namespace the engine does not watch), the cause banner of a known
  chain (`peek::known_chain`, `peek::cause`), the links of raw messages
  (`src/linkify.rs`).
- **Chart kit** (`src/ui/charts`): sparkline, stacked area, bars, horizontal bars,
  ring, meter, squares, all SVG drawn from Rust; tooltips and hover
  states are CSS only (no script, no re-render on mouse moves). X labels that would
  overlap are thinned (`geom::shown_labels`), a short area plot gets two value steps,
  and a failure window label reads left of its line near the right edge.

Mouse navigation (the keyboard is unchanged, `tests/keyboard.rs`):

| Where | Click | Other |
|---|---|---|
| Sidebar | the context switcher opens the picker; "Search or run…" opens the command palette (as ⌘K); an entry opens its screen ("Assistant" opens or closes the assistant panel); a section title folds or opens it; the language button opens the language menu (a click picks, a click outside closes); "⋯" opens its menu | the top 44 px drag the window; the chevron of a section shows on hover; smooth scrolling |
| Main bar | the dashboard's range switch | the bar but its controls drags the window; "Protected", the live state and the stale watches chip have a hover title |
| Dashboard | a tile or a card opens its section; a namespace row opens Deployments in that namespace, a pending claim or an event row opens its object | hover washes the card and shows the tooltips |
| Tables | a header sorts; a row selects and opens its peek; the name opens the detail | double click on a row opens the detail, also when its second click lands in the drawer the first one opened |
| Lists | a view tab shows its view; the namespace token opens its choice, a × removes its filter; the sort label goes back to the default sort | |
| Peek | "Open", "Logs", "Shell", "⋯", "See why", a linked name; in its chain view a node focuses | double click on a node of a chain of the core opens its detail (as Enter; on the "Why?" of an Application or a Certificate it opens nothing, and Enter is "Open <kind> ↵", the cause); a drawer opened by a row click ignores clicks for 500 ms (`keys::chain_click`) |
| Assistant panel | the gear (settings), new conversation, close; a suggestion fills the composer; "Envoyer", "Arrêter"; "Copier" under a code block; a card's "Ouvrir" (the detail), "Supprimer…" and "Redirection de port…" (the usual dialog); "Réessayer" | the answer text is selectable; the conversation follows its end until the user scrolls up |
| Detail | the breadcrumb (←, the list, the namespace), "Logs", "⋯", tabs, "See the chain", "Copy chain", "All n", related links, the logs controls (run, levels, search arrows, toggles, download, the new-lines pill) | hover and press states; "Afficher les valeurs", "Shell" and "Terminal" ignore clicks and take no pointer event for 500 ms after the detail opened (`state::CLICK_GUARD`) |

Every clickable thing has `cursor: pointer`, a hover state over `--dur-hover` (140 ms,
zero under reduce motion) and never changes layout on hover.

## Keyboard: command palette, shortcuts sheet, window keys (rules K1 to K6)

| Key | What it does | Where it is handled |
|---|---|---|
| ⌘K | opens the command palette; ⌘K or Escape closes it, the focus goes back where it was | `keys::Chord`, `palette::palette_key` |
| `?` | opens the shortcuts sheet; Escape or `?` closes it | `keys::handle_key`, `shortcuts::sheet_key` |
| ⌘O | opens the context picker on the current context, and closes it (only while a context is open) | `keys::Chord`, `picker::picker_key` |
| ⌘J | opens the assistant panel, the focus in its composer, and closes it (the focus goes back to its region); Escape closes it too | `keys::Chord`, `assistant::toggle` |
| Enter, ⇧Enter, Escape (the composer) | sends the question (with the open detail or the selected row as its focus), a new line, closes the panel and keeps the draft; the window chords still work, every other key types | `ui::assistant::on_composer_key`, `assistant::composer_key` |
| Enter, Space, Tab, ⇧Tab (a button of the assistant panel) | the webview's own: press the button, move to the next or previous control; the window keys do not see them (Enter never opens the selected row from there); Escape closes the panel | `ui::assistant::panel`, `assistant::panel_button_key` |
| ↑ ↓, Enter, Escape (the picker) | move across Recent and Others, open the context (L2), close the picker; ↓ past the last row onto the files box, Enter there forgets the file (P6) | `picker::picker_key` |
| ⌘⇧N | the palette on the namespaces of the list shown; Enter sets the list's own selector | `keys::Chord`, `palette::run_row` |
| G then P / E / O (1 s) | Pods, External Secrets, Overview (as the sidebar); a modifier pressed alone (the Shift of a capital) does not end it | `keys::go_key` (clock: `UiState::clock`) |
| ⌘[ | back one place of the navigation history (20 places); the produced `[` whatever Alt and Shift (⌥⇧( on a French Mac) or the physical key right of P | `keys::Chord`, `keys::go_back` |
| `o` / `d`, `w`, `e`, `l`, `v` (detail) | the Overview, Why, Events, Logs and YAML tabs; ← → the next tab without asking for the chain (`w` or Enter on Why asks); `y` copies the chain; Escape closes "⋯" first | `keys::detail_key`, `keys::browse_tab`, `keys::request_why` |
| `/`, `n` `N`, End, `⇧E` (logs) | search, next and previous match, follow the end, errors only | `keys::logs_key` |
| `⇧F` (detail, a list row) | asks for a port-forward of the open detail or the selected row (a Pod, Service, Deployment or StatefulSet): the host answers with the dialog, nothing starts before Start | `keys::handle_key`, `port_forward::request` |
| Enter (a port-forward row of the sidebar), Tab ⇧Tab Escape (its popover) | opens the popover of the row, its first button focused; Tab goes round its buttons, every other key is held, Escape closes it (the focus goes back to the region) | `keys::sidebar_key`, `ui::port_forward::popover_key` |
| `1` to `4` (a list) | the n-th saved view of the list (a list with fewer views takes the key and does nothing) | `lists::digit`, `lists::set_view_at` |
| j/k, a click (a list) | select the row and open (or move) its peek | `keys::select_row`, `peek::follow` |
| Escape (a list, the peek) | the chain view goes back to the content, then the peek closes (the row stays selected), then the filter clears | `keys::table_key`, `keys::peek_key` |
| Enter, `l`, `w` (a list, the peek) | the full page, the logs of a Pod, the chain view of the peek and back | `keys::table_key`, `keys::peek_key` |

Single letters and `?` type in text fields (filter, log search, palette field, picker
field, the composer of the assistant); during a protected flow or under a dialog, menu or the
context picker the keys above do nothing (but ⌘K over the picker before a first pick) (`keys::shortcuts_locked`, the lock of the language button).
While the palette is open it holds the window shortcuts (`keys::is_window_chord`) and
lets every other command chord edit its field (⌘A, ⌘⌫, ⌘←, ⌘⇧←…).

- **Palette** (`src/palette.rs` pure, `src/ui/palette.rs` drawn, `assets/app.css`):
  the index is the host's (`kd_shell::palette`, `Source::palette`): built on the engine
  thread from what it already holds, while the palette is open (`Effect::PaletteIndex`
  sets a flag the engine reads; nothing is sent to the cluster). `src/matcher.rs` ranks
  it on the UI thread (exact, prefix, word start, substring, subsequence; ties by
  severity then name; highlight ranges in chars), cached per index and query. Rows:
  "Resources" (8 best), "Actions on <name>" (only the actions of its kind, each the
  function its button or key calls), "Go to", "Actions". ⌘↵ shows the object in its
  list (`palette::show_in_list`, then `palette::resolve_show_pending` selects its row
  once the list holds it). Shell starts the `s` flow (chooser, approval, confirmation popup),
  disabled with the reason of its button when that is; "Show values" opens the Secret,
  then asks its values (`OpenDetail`, then `ShowSecretValues`; never disabled: offline,
  the inline failure says why). The highlight is a row
  identity (`palette::RowId`: group and action, `palette::cursor` finds it), so it stays
  on its object and action when the index is rebuilt and the results move; only the
  highlighted row shows ↵.
- **Sheet** (`src/shortcuts.rs` table, `src/ui/shortcuts.rs` drawn): `COLUMNS` is the
  one source; `shortcuts::tests` presses every listed key through `handle_key` in every
  place the sheet says it works (the Pods, ESO, Argo CD and cert-manager lists for `w`,
  the chain view of the peek and the Why tab for `y`, which the sheet tags "in
  the chain"; a list with its peek open for Escape; the Pods, ESO and Argo CD lists for
  `1` to `4`; the detail of a Pod for the Object keys, its Logs tab for `⇧E`),
  so it never lists a dead key.
- Timings (release): `cargo test --release --test palette_timing -- --ignored
  --nocapture` prints, on a synthesized index of 50 000 Pods, the palette opened to its
  first render, and the match and re-render of each keystroke (each under 16 ms). The
  core alone switches a view of 50 000 rows in 3 to 10 ms (`cargo test -p kd-core
  --release --test table_view -- --ignored`).
  `--test logs_timing` times the log buffer at its largest (10 000 lines, 16 MB): 100 000
  lines appended with their levels, counts, filter and search lists in about 22 ms
  (0.2 µs a line); a change of the level filter under 1 ms; a keystroke of the search
  under 1 ms on 10 000 short lines, about 20 ms (ASCII) and 11 ms (non-ASCII) on a full
  16 MB ring, 47 ms when every long line holds an accent.

## How the app is structured

```
src/
  main.rs      CLI (kd-shell early_startup first: --print-env), the launch rule,
               start the host, launch the window
  lib.rs       the crate root and the map of its modules
  cli.rs       options (rule R7), Launch (shell flags + UI options)
  launch.rs    window (size, min size, transparent macOS title bar, the traffic
               lights in the top of the sidebar), Dioxus config
  page.rs      index page, content security policy, stylesheet, kd:// asset server
  source.rs    Source (running host: live or no context | fixture), Frame (one render's
               data), HostData + EventFilter (events folded in, stale generations
               dropped), answer() and switch_context() of live mode
  live.rs      live mode as plain data: connection line and live state (L3), banner by priority (L5,
               L6), access lines (L6), dialogs and their keys (L2, L4)
  state.rs     UiState: screen, focused region, picker, per-table UI state
  issues.rs    the Issues screen as plain data: IssuesUi (tab, highlight, folded
               groups, pane), its keys, the subscription, the words of a row (title
               sentence, area, age, affected), the stats of the healthy strip, the
               strict parse of an RBAC denial and its `kubectl auth can-i` command
  issues/tests.rs  its tests (keys, what is sent, titles, the permission parser)
  overview.rs  the dashboard as plain data: OverviewUi (range, card cursor, pinned
               mark), its keys, what each card opens, health line, history coverage,
               storage squares, relative times
  lists.rs     the lists as plain data: the saved views of each list, keys 1 to 4
  peek.rs      the peek as plain data: what it shows, what it may ask for, `w`, the
               cause banner of a known chain
  linkify.rs   object names in raw messages as links, when the app holds them
  keys.rs      KeyInput, the pure keyboard reducer (handle_key) and its Effects; the
               window chords (⌘K ⌘O ⌘⇧N ⌘J ⌘[), G sequences, the history, the locks
  assistant.rs the assistant as plain data: the conversation the host tells
               (AssistantView, in HostData), what the UI owns (AssistantUi: open, draft,
               turns, follow, the settings draft), the composer keys, what the cards
               send (the delete and port-forward requests only), the settings checks
  assistant_text.rs  the small safe renderer of an answer: blocks and spans
  palette.rs   the command palette as plain data: state, rows, keys, actions
  picker.rs    the context picker as plain data: Recent and Others, the highlight,
               its keys, the look-alike names (look_alikes), the lines of the
               files box (file_keys, forget_file)
  matcher.rs   the ranking and highlight ranges of the palette (UI thread)
  shortcuts.rs the one table of the shortcuts sheet and its keys
  language.rs  the language menu of the sidebar foot as plain data: open, keyboard row,
               its keys, the pick (UiState::language, then SaveLanguage)
  table.rs     virtual window math, reveal scroll, sort toggling, status tones,
               stale scopes, list progress
  chain.rs     chain layout: track items (nodes, edges, groups), tones, tags,
               edge direction, keyboard focus order (R2), nearest-edge scroll (R3),
               raw box clamp (R1), conclusion key, the text of "Copy chain"
  text.rs      middle truncation, wrapped line estimate (raw box clamp, R1), display
               filter for cluster text, the look-alike form of a context name and its
               hidden characters as codes (look_alike_key, name_parts, escaped_name)
  logs.rs      the logs tab as plain data: buffer, levels, window, follow rule, search,
               download
  protected.rs the protected actions (exec, delete) as plain data
  secret_values.rs  the values of the open Secret ("Afficher les valeurs") as plain
               data: the accept rules of the host's answers, `sent`, `forget_elsewhere`
  protected/fixture.rs  fixture data of the protected actions (tests)
  port_forward.rs  port-forward as plain data: `request` (the one entry point of the
               ⋯ item, `⇧F`, the palette row, "Relancer…"), the dialog of the host and
               its verdict, the two port fields (the local follows the remote until
               typed), `start_command` (the only builder of ConfirmPortForward)
  clipboard.rs "Copier" of a Secret value (cleared after 30 s on macOS), text copies
  restart.rs   startup guard of live mode, relaunch after a core panic
  diagnostic.rs  what the UI adds to the diagnostic report (UI stack, locale, restarts)
  argo.rs      the Argo CD view as plain data: the counts of its sidebar entry, tones
  cert_manager.rs  the cert-manager view as plain data: the counts of its sidebar
               entry, expiry windows, tones
  why.rs       what the "Why?" of an Application or a Certificate asks for (its
               detail, on a click on its row or `w`)
  why_chain.rs the one model of the shared "Why?" and its adapters (the chain of
               the core, Argo CD, cert-manager, the one node of an issue's cause):
               header, trace, cause, tags, keyboard order, the copy (one Markdown
               writer, kd-catalog)
  fixture.rs   (feature fixtures: the tests only) hand-built data for headless
               renders: a Pods table resyncing from the cache, the ESO view, the S1
               chain, the multi-track chain and S4, the twelve contexts of the picker
  fixture/overview.rs  the dashboard data of the fixtures (summary and series)
  ui/
    mod.rs       App (the only component with hooks), View, run_effects, wake loop,
                 status wash tracker
    sidebar.rs   the context switcher (opens the picker), "Search or run…", the
                 entries (Issues, Overview, Assistant, Pinned, Add-ons, Resources, Custom
                 resources) with their counts
    foot.rs      the sidebar foot: connection and identity, language button and
                 menu, the "⋯" menu (assistant settings, diagnostic report), the last
                 notice
    mainbar.rs   the main bar of every screen: title and count, range switch, stale
                 watches, resync, TLS badge, live state, "Protected" mark
    charts/      the chart kit (mod.rs), its geometry (geom.rs)
    issues.rs    the Issues screen: tabs (in the main bar), groups and rows, healthy
                 strip, recent events, the issue pane and "Check the permission"
    overview.rs  the dashboard: health line, range switch (in the main bar), tiles,
                 cards (chart kit)
    lists.rs     the saved-view tabs of the main bar and the filter row of a list
    peek.rs      the peek pane: content, cause banner, actions, chain view
    tables.rs    TableKind (PodsTable, ExternalSecretsTable), freshness
                 header, table bar, virtualized table
    eso.rs       the ESO view: its list
    eso_history.rs  the "24 h" column of the ESO table, one cell per hour
    argo.rs      the Argo CD view: its list
    cert_manager.rs  the cert-manager view, drawn like the Argo CD view
    kinds/       the generic browser: sidebar entries, generic table, detail hooks
    detail.rs    the detail page of one object: breadcrumb, header, tabs, Overview
    logs_tab.rs  the Logs tab of a Pod detail
    protected.rs the protected actions on screen: dialogs (the delete one with its
                 consequences), exec banner (also a failed delete)
    secret_values.rs  the values part of a Secret detail: the button, the values, "Copier",
                 the 403 banner
    port_forward.rs  the port-forward dialog, the "Redirections de port" section of
                 the sidebar and the popover of a row
    diagnostic.rs  "Diagnostic report": the preview and "Copier le rapport"
    assistant.rs the assistant panel: header, notice, empty states, the keyed
                 conversation (reads, answer blocks, cards, end notes), the composer
    assistant_settings.rs  the settings dialog of the assistant and its Keychain
                 thread
    why.rs       the shared "Why?" (its model and adapters in src/why_chain.rs): the
                 chain view of the peek, the Why tab, for a Pod, an ExternalSecret, an
                 Application or a Certificate
    picker.rs    the context picker (frame A7, the whole main panel; its logic in
                 src/picker.rs), "Open a kubeconfig file…", the files box of the
                 files opened in the app and "Forget"
    banner.rs    live mode: the one banner slot, access lines above a table
    dialogs.rs   live mode: plugin approval, context switch confirmation
    icons.rs     inline SVG icons
assets/app.css   layout and components; colors, durations and shared sizes are kd-tokens
                 CSS variables, one-off sizes are px values
assets/overview.css  the dashboard, appended to app.css (page.rs)
assets/lists.css     the lists: saved views, filter row, table, peek; appended after it
assets/issues.css    the Issues screen: rows, healthy strip, events, pane; appended after it
assets/assistant.css the assistant panel and its settings dialog; appended last
```

Data flow:

1. `Source::start` starts `kd_shell::Host::start_with_waker` (the live host, or the
   no-context host of the first launch); the waker only calls
   `Notify::notify_one` (cheap, coalescing, never owns the host). A small clock thread
   also notifies once per second, so ages move on without engine news.
2. `App` spawns one task that awaits the notifier, drains the events into `HostData`
   (`EventFilter` drops messages of another context and view notifications not newer
   than the last applied), reconciles the selections in flight, then bumps a revision
   signal. `App` reads that signal, so the window re-renders.
3. Each render takes a `Frame` from the source: `ViewCell::load()` for both tables
   (lock-free `Arc`s kept for the frame), a copy of `HostStatus`, `host.now()` for every
   age and time, and the contexts.
4. Render functions (plain functions, not components) receive a `View` (context, frame,
   UI state copy, host data, the state signal and element handles). Their handlers call
   `View::update(|ui| -> Vec<Effect>)`, which writes the state only when it changed and
   runs the effects: `Send` (the command is tagged with `generation_of` the view shown
   in that render), `Focus`, `RevealRow`.
5. The keyboard goes through one `onkeydown` on the root element and the pure reducer
   `keys::handle_key`, tested without a webview (`tests/keyboard.rs`).

Screens are switched by `UiState::screen` (`Screen::Issues`, `Screen::Overview`,
`Screen::Pods`, `Screen::ExternalSecrets`, `Screen::Kind`): the sidebar (click, or Cmd+1
then j/k and Enter), Cmd+0 (the Issues screen), the G keys and the dashboard cards set
it, and `ui::screen()` picks the
page. Regions (`Region::Sidebar`, `Table`, `Chain`, `Detail`) follow Tab and Cmd+1 to
Cmd+4 by physical key (`KeyInput::digit` comes from `Code::DigitN`, so AZERTY works);
`UiState::available_regions()` lists the regions on screen (the chain when
`UiState::chain_visible()`, the detail view when it is open; the table is not a region
while the detail takes its place).

The window size is UI state (`UiState::window`, from the root `onresize`; `main` sets
the start size from `--window`). It decides the peek mode (`UiState::chain_docked()`,
from `kd_tokens::layout::peek_docked`: docked from 1 280 px, a drawer below).

### Table virtualization

The UI never builds DOM for the 50 000 rows: `table::row_window(row_count, scroll_top,
viewport_height)` gives the rows on screen plus 8 rows of overscan; the table renders
`snapshot.window(start, len)` between two spacers (`rows_height`), 32 px per row.
`onscroll` updates the scroll offset (UI state) and re-renders; `onresize` measures the
rows area. Scrolling away from the top sends `ScrollStateChanged` (the core freezes the
order). j/k send `Select` and scroll the row into view; the selection shows at
once (`PendingSelection`) until the core echoes it. Long names are truncated in the
middle to the width of the name column (mono advance 0.6 em), with the full name in
the tooltip.

## Live mode (rules L1 to L8)

The app applies the launch rule (`kd_shell::launch`, P1):
`kd_shell::LiveHost` on the context of `--context`, else on the kubeconfig's
`current-context` once a context was opened in the app; on the first launch, or with no
usable `current-context`, a `kd_shell::NoContextHost` and the picker, which connect to
nothing until a pick. The flags are the kd-shell ones, read first by
`kd_shell::cli::early_startup` (which also answers `--print-env`, so the login shell can
give exec plugins their environment):

```sh
cargo run --release -- --kubeconfig <file> --context <name>
```

`LiveConfig::from_process` reads `HOME`, `KUBECONFIG`, `SHELL` and the `XDG_*` folders
in `main` only. `--log-level error|warn|info|debug|trace` (default `info`) sets the file
logs, written to the app logs folder through `kd_shell::logging`.

What the window adds in live mode (the data is `HostStatus::connection`; the text comes
from kd-catalog, `kd_api::catalog::connection_state_key` and friends):

- **Context picker (L2, P1 to P6).** At the first launch without `--context` (or with
  no usable `current-context`), the host is a `NoContextHost` (nothing runs, nothing is sent)
  and the picker is the main panel until a pick. The rows are the merged contexts of the
  kubeconfig (name in mono with its chips, server host, auth type, last opened), in
  Recent and Others. Unsupported methods (oidc, other providers, impersonation) are
  greyed. Enter or a click opens the context:
  `Source::switch_context` starts the host of `--context <name>` on it, then stops the
  old one (its plugin is killed), and the UI forgets selections, scroll,
  chains and event data; the filter texts are sent again to the new host. While a
  chain is shown or a dialog is open, a confirmation dialog comes first (Enter
  is "Ouvrir", Escape "Annuler"). The approval scrim leaves the context switcher usable,
  so another context can be picked instead of approving. "Open a kubeconfig file…"
  (`Source::add_kubeconfig_file`, off the UI thread) remembers the file in
  `preferences.toml` (P6); the files opened in the app are listed under the box with
  their state, "Forget" (`Source::forget_kubeconfig_file`, off the UI thread) removes
  one, never the file of the open context, never the file on disk.
- **Sidebar foot and main bar (L3).** The foot: the state sentence ("Connexion à
  <ctx>… (aws)" after a sync icon, offline after a red dot) with "Annuler" while a
  plugin runs or waits; once connected, "Connecté" after a green dot and the identity
  (the user in mono). The main bar says "live · HH:MM" once connected, else "Hors
  ligne · cache local", and shows the "TLS non vérifié" badge and the stale watches.
- **Plugin approval (L4).** On the first use of an exec plugin: the plugin, the
  program that will run and the kubeconfig file, "Ne pas lancer" (focused, also
  Escape) and "Approuver et se connecter" (a click only: Enter does nothing). The arguments and environment are part of
  the fingerprint but never shown (kd-api never sends them). Refused, the plugin never
  runs and the banner says the app stays offline, with "Réessayer": the host asks
  again and the dialog shows again.
- **Banner (L5, L6).** One slot at the top of the main panel, under the main bar, by
  priority: the connection (device
  code and URL live with "Annuler" and the last 4 plugin lines; a failure with its
  message, action and code, the re-login
  command to copy, the install hint, the plugin output, "Réessayer", "Lancer dans un
  terminal" for a known login command (aws, gcloud, az) with "Ouvert dans <terminal>"
  once opened, "Ajouter un dossier…" for a plugin not found (the folder panel of the
  system; the folder is searched after the `PATH` and `extra_path`, remembered in
  `preferences.toml`, and the host tries again at once; a plugin found there still asks
  for its approval; a refused folder says why in a toast), "Choisir un fichier…" for a
  kubeconfig not found, invalid or without a context (the panel of "Ouvrir un fichier
  kubeconfig…", then the context picker on the file's first context, or with the
  refusal under its box; a pick of any context, the failed one included, starts a new
  host)), then the identity (a cache of another identity, hidden, with "Supprimer
  ce cache" disabled; an identity that stays unconfirmed once connected), then a
  `store.*` notice, then "Ralenti par l'API (429)" for a minute after the last 429
  of `HostStatus::errors`.
- **Access lines (L6).** Above the table (Pods: Pod; ESO view: ExternalSecret,
  SecretStore, ClusterSecretStore, Secret): "Vue limitée à N namespaces
  (droits)" with the refusal, the `kubectl auth can-i` command to copy and "à demander
  à un admin"; "50 namespaces sur 83 (plafond)" with "Choisir…" (disabled); "non
  lisible : droits insuffisants".
- **Protected (L8).** Viewing writes nothing: the commands are the read-only kd-api
  commands, the connection answers and the two protected actions (delete and exec,
  below), which the host confirms. "Copier la commande"
  selects the command text and copies it inside the webview (`execCommand('copy')`,
  only our own element ids go into the script: `ui::banner::copy_element_text`, shared
  with the YAML tab, the values part and "Copy chain").

Tests (`tests/live.rs`) drive a real `LiveHost` on the fixture kubeconfig of kd-shell
with a fake exec plugin written into a temp folder; every story stops before the first
API request, so no network is used: picker with the real contexts, approval refused
(the plugin never ran) and approved (its failure and output), device code then
"Annuler", expired credentials with the command. The RBAC limited view, the namespace
cap, a plugin timeout, a missing plugin and a cache of another identity need a server:
they render fixture statuses. The detail view, the logs and the protected actions are
also driven on a `LiveHost` over the in-process fake cluster of the kd-shell `testkit`
feature (`tests/detail_live.rs`, `tests/protected_live.rs`).

## ESO view

A list like the others (rules V1 to V7 of `docs/behaviour.md`), under the main bar
("External Secrets", the count, the saved views "All", "Failing", "Late"): the filter
row, then the ExternalSecrets table (the Pods table machinery, `TableKind`: virtualized
34 px rows, gravity first, `/` filter, j/k, frozen order and "R pour réordonner", status
wash under 20 changes/s, middle truncation), its "24 h" column one cell per hour
(`ui/eso_history.rs`). Selecting a row (click or j/k) sends `Select`, then
`RequestChain` for that ExternalSecret (as the docked panel did): its peek shows the
cause banner of that chain, `w` the whole chain. The KPI row and the history band are
gone with the list redesign: the dashboard keeps the External Secrets charts.

## Chain "Why?" (the chain view of the peek)

The chain view of the peek pane (`w`, `peek::toggle_chain`): docked right (440 px, the
second grid column) when the window is at least 1 280 px wide, a drawer over the table
(`popover-shadow`, slide-in) below. `w` again, Escape or "Back to the peek" goes back
to the content of the peek. On the Pods list the chain view shows the chain of the Pod
it was asked for (a selection of another Pod shows that Pod's content); on the
External Secrets list the selection asks for the chain of the ExternalSecret, so the
chain view follows it. Showing a screen closes the peek; Escape in the table leaves
the chain view, then closes the peek, then clears the filter.

The panel draws the received `ChainDocument` only when its `start` is the object asked
for (otherwise "Calcul de la chaîne…"). `chain::main_items` lays out the main track:
cause on top, an edge label between two nodes with an arrow from the referencing
object to the referenced one (↑ "lit depuis le store", ↓ "écrit", ↑ "lit la clé
password via secretKeyRef"), the sibling group header ("3 Pods · 3
CreateContainerConfigError", folded; expanded, every member with its own edge and
message), and the starting point at the bottom tagged "point de départ". Node anatomy,
in order: kind and tags, `ns/name` in mono, the catalog sentence, the raw message
in a mono box (rule R1: it wraps inside long tokens such as ARNs and paths, and is
clamped to 6 lines in all, its head line included; a clamped box ends with an ellipsis
and shows its full text in a `tip-bg` hover tooltip, opening above the box, below it
for the top line of the trace, never a native `title`; the head line is
`Catalog::raw_box_head`: the condition reason such as `SecretSyncedError` when the core
knows it, else the state label, with the message time), the freshness badge only when
not live. Above the trace: the title with the object name in mono
(`Catalog::chain_heading`, or "Ce Pod est Ready, avec un avertissement" for S4) and the
lede "Cause trouvée en suivant n ressources liées…" (`Catalog::chain_lede`). A folded
sibling group says how many members it hides ("2 masqués"). "Cause
racine" only on a cause with a certain verdict; "piste probable" on every probable node
(403, "absent ?"), with a dashed dot and outline; absent objects are dashed. One live
indicator for the panel ("live · 21:47", or "d'après l'état de HH:MM"), and "Conclusion
mise à jour à HH:MM" when the core sets `conclusion_updated_at`. "Autres pistes (n)"
is folded under the track, with the first other lead's badge; unfolded (rule R2), it
shows one compact row per other track, in `tracks` order: a severity dot, the rule
sentence (`Catalog::track_sentence`), the cause kind and `ns/name` in mono, and
"piste probable" on a probable track. States: empty, computing,
healthy ("Aucune anomalie dans les objets suivis" over the start node), incomplete
decode, start not found, start deleted ("<nom> supprimé à HH:MM", the last chain
greyed).

Buttons: "Ouvrir le <kind> ↵", for the cause of the main track
(`Catalog::open_button`: "Ouvrir le SecretStore", "Ouvrir l'ExternalSecret"; "Ouvrir"
without a track): it opens the detail view of that object (below).
"Copy chain y" and, next to it, "Copier en JSON" are on
every chain shown: docked, in the drawer, in the Relations tab of the detail, and on a
greyed chain whose start was deleted. The text comes from kd-catalog
(`Catalog::chain_markdown` with the context in use and the panel clock,
`kd_catalog::chain_json`, through `chain::copy_text`): every cluster string already
cleaned with `display_safe` and, in the Markdown, escaped or in code (raw messages in
fenced blocks), and no Secret value (the witness test of kd-core checks both
forms). On macOS it goes to the general pasteboard from Rust as plain text
(`clipboard::copy_text`: not concealed, never cleared); elsewhere
(`clipboard::COPIES_IN_WEBVIEW`) the panel holds both forms in two off-screen `pre`
elements (laid out, selectable, `aria-hidden`) and the webview copies the one asked
for (`ui::banner::copy_element_text`, the one select-and-`execCommand('copy')` helper
of the app: only the fixed id goes into the script). Then "Copié dans le
presse-papiers" shows under the buttons (`ChainUi::copied`) until the next navigation:
another object, the panel closed, the detail opened or another tab, another screen.
"Terminal s" (exec) is drawn when the focused node (the start without a cursor) is a
Pod: see "Protected actions". The proposed fixes with their `kubectl auth can-i` text
are not drawn; `tests/smoke.rs` checks that they are absent.

Keyboard: Cmd+3 or Tab reaches the peek; j/k and the arrows move the focus
(accent ring) through the nodes, then the "Autres pistes" header and its open rows
(`chain::focus_order`), Home/End; every move scrolls the new focus into view at the
nearest edge, with no animation (rule R3: Dioxus 0.7.10 drops the `block` option of
`scrollIntoView`, so `ui::scroll_chain_item_into_view` computes the offset from the
two rectangles, `chain::nearest_scroll_top`). Enter on the header opens or folds it;
on a node Enter is "Ouvrir", the detail view of that object, `s` on a Pod node opens a
shell (exec), `y` is "Copy chain" in Markdown (also in the Relations tab; the
JSON form has its button only), Escape or `w` goes back to the content of the peek
(the focus stays in it). Keys act only in the focused region: j/k in the chain never
move the table. Each screen keeps its own chain (`UiState::show_screen` swaps `chain`
and `hidden_chain`): the ESO view never shows the chain of a Pod opened with `w`, and
the Pods screen never shows the chain of a selected ExternalSecret. The peek of the
screen shown is closed on a switch; `w` opens the Pod's chain again, and it is asked
for again, since the host keeps one chain at a time.

Motion (durations from kd-tokens): every line of the trace (node, edge, group
header) has a key that starts with `chain::conclusion_key` (start, outcome, track rules
and nodes) and never holds its position. Dioxus 0.7 diffs only the keys of list items
(a `key` on a nested element is dropped without a warning), so this is what remounts
the trace on a new conclusion; a unit test checks it on a `VirtualDom`. The reveal, 60 ms
stagger (`animation-delay: calc(var(--dur-chain-stagger) * n)`) and 180 ms ease-out,
plays once per new conclusion and never on a live update of the same one; the panel
opens in 160 ms (fade docked, slide as a drawer); the status wash is 600 ms and only
when the core says `highlight_changes` (under 20 changes/s), once per (row key,
change): `ui::WashTracker` forgets a row that leaves the rendered window, so a row
scrolled out and back does not wash again (rule R5); charts have no entry animation.
The kd-tokens reduce-motion rule zeroes every duration, the stagger included; it is a
`prefers-reduced-motion` media query, so it follows the OS setting while the app runs
(rule R4).

## Detail view and logs

One layout for every kind, drawn in the place of the table (`ui::detail`); the peek is
hidden meanwhile and comes back as it was on Escape or ⌘[ (the same row selected).
Opening: Enter or `d` on the selected row or in the peek, `l` on a Pod row or its peek
(straight to the Logs tab), "Open ↵" of the peek, "Ouvrir le <kind>" or Enter on a node
of the chain. Escape closes it and gives the focus back to the row (or to the peek it
came from). `Command::OpenDetail` and `CloseDetail`
carry the generation of the table shown; the detail drawn is `HostData::detail` only
when its key is the one opened.

- **Header**: back button (`esc` retour), the kind, the status (Pod status with Ready
  and restarts, ExternalSecret state, store `Ready`), the freshness badge when not
  live, `ns/name` in mono, and the key hints (retour, détail, logs, pourquoi).
- **Tabs** (`DetailTab::for_kind`): Résumé (phase and node, conditions, containers with
  their role, state, restarts, last termination and kubelet message; ExternalSecret
  store, target, refresh, keys written; store provider; Secret key names with
  "Afficher les valeurs", ConfigMap key names, or "clés inconnues"; then created, owner, labels and annotations of the allowlist),
  Événements (newest first, Warning in amber), Relations (the chain content for
  the object: `select_tab` asks for its chain and keeps the panel's to put back), YAML
  (read only, mono, keys lightly highlighted, "Copier" copies the element of its own id
  `detail-yaml`; a Secret with its `data` in base64 when the account may read it, else
  its metadata with the note "Metadata seulement : ce compte ne peut pas lire les valeurs
  de ce Secret (403)"; the code message on a failure; the text is dropped from
  `HostData` as soon as the tab is left, and the full YAML of a Secret also when the
  host hides its values for a change or the end of the session, then asked again),
  Logs (Pods).
- **Keys**: ←/→ move between tabs, `d` Résumé, `l` Logs, `w` Relations,
  Escape back; in the Relations tab the chain keys apply.

Logs (`ui::logs_tab`, pure parts in `logs`):

- Container selector (init, sidecar and ephemeral containers marked), "Précédent" (on
  by default when `previous_by_default`), "Suivre", "Horodatage" (time with seconds),
  "Pause" while live and "Reprendre" when paused, cut or ended, and the search (`/`).
  While the selector has the focus, every key but Escape goes to it (`s` opens no shell).
  The first `StartLogs` waits for the detail of the Pod (`logs::start_pending_logs`,
  sent by the wake loop or right after the key or click); a new container or
  "Précédent" starts a new session and empties the buffer.
- Buffer: `logs::LogBuffer` keeps the session's lines in a `kd_api::detail::LogRing`
  (10 000 lines, 16 MB), counts host and ring drops ("n lignes plus anciennes
  retirées"), resets on a new session number and drops older sessions. It is shared
  (`SharedLogs`) so that a render reads it in place instead of copying it.
- Virtualization: 18 px lines, only the visible window plus 20 lines above and below
  (`logs::line_window`); 10 000 lines render about 70 elements.
- Follow: while following, the window is drawn at the end and the wake loop scrolls
  to it when lines arrive. A wheel up, `k`, Page Up, Home or a scroll that moves up
  stops following and remembers the last line number; "Reprendre ↓ (n)" counts the
  lines received since, and goes back to the end. End or reaching the end follows again.
- Search: case-insensitive, matches in `mark` elements, "i/n · n résultats", previous
  and next buttons, Enter and Shift+Enter in the field, `n` and `N` outside it, Escape
  in the field clears it.
- States: every `LogState` has its catalog line (`Catalog::log_state`): connexion,
  pas encore démarré (with the reason), en direct, en pause, terminé, coupé with
  "Reprendre", and failures with their code message, action and code (403 names
  `get pods/log`, no previous container).
- Text: lines arrive cleaned by `log_safe` and are drawn as text nodes (never
  `dangerous_inner_html`); `tests/detail.rs` checks hostile lines. The CSP is unchanged.

Tests: `tests/detail.rs` (each tab, each log state, the window of 10 000 lines, the
search, the pill, escaping), `tests/detail_keys.rs` (Enter, `d`, `l`, Escape, tabs, j/k,
`/`, `n`, End, the chain's "Ouvrir"), unit tests in `logs`, `state`, `source` and
`ui::detail`.

Not done: when the ring drops
lines while the user is scrolled up, the view is not re-anchored (the lines under the
eye move up by the number dropped).

## Protected actions

Delete (`⌘⌫`) and exec (`s`, like k9s) are the only actions that act on the cluster. The assistant only opens the existing dialogs: its delete card sends
`protected::delete_request` and its port-forward card `port_forward::request`, the
same requests as the ⋯ menu and the palette, and the confirmation is the usual one; no
assistant code builds `ConfirmProtectedAction` (a test reads their sources). The host
decides everything (kd-api `protected`): the UI asks, shows the popup the host sends,
and sends its action button once. Plain data in `protected.rs`, components in
`ui/protected.rs`. The values of a Secret are not a protected action (below).

- **Confirmation popup.** The action, the context, namespace, object and confirmed
  identity, then "Annuler" and the action button: "Ouvrir le shell"
  (`.btn.primary`), "Supprimer" (`.btn.danger`). Nothing is typed. The window under it
  is inert. Its state is `protected::ConfirmPopup`, stamped by `reconcile_popup` on the
  first change after the host sent it: "Annuler" has the focus (`onmounted`), each
  button tells the state when it takes or loses the focus, and `protected::modal_key`
  gives Enter to the focused button only (nothing when the focus left both), Escape to
  "Annuler", Tab and Shift+Tab to the other button (`Handles::popup_buttons`); Space
  keeps its native click; every other key is held. The action button ignores every
  press for `CLICK_GUARD` (500 ms) after the popup opened, and takes no pointer event
  meanwhile (`.guarded`, woken by `wake_after_click_guard`); `protected::press_action`
  sends `ConfirmProtectedAction` once, then disables it (a second press sends
  nothing). The buttons are drawn again for a new request, so "Annuler" takes the focus
  again.
- **Values.** Only in the "Clés" section of a Secret detail (one the engine holds, or
  the generic detail of the Secrets table; never the peek): one button in its heading,
  "Afficher les valeurs" (`secret_values::show`, guarded 500 ms after the detail
  opened), "Lecture des valeurs…" while the host reads, then "Masquer". There is no
  popup and no timer. The host reads the Secret with one GET and answers
  `SecretValuesShown` (every key of `data`), `SecretValuesFailed` or later
  `SecretValuesHidden`. `HostData::secret_values` takes an answer only while it reads
  that same Secret (`secret_values::sent` sets it, for the button and the palette
  alike). Each value is one text node of a mono box (no `title`, no tooltip; Debug and
  JSON of the value hide it), with "base64" and its note for a value that is not UTF-8,
  and "Copier". The values go on "Masquer", when the user leaves the Secret (another
  object, the detail closed; a tab change keeps them), on an engine rebuild and when
  the host hides them (a new `resourceVersion` or a delete: "Le Secret a changé :
  valeurs masquées"; the end of the session); the host is told
  (`HideSecretValues`). A refused read is a banner in the section: the 403 with the
  user and the `kubectl auth can-i get secrets` command to copy. "Copier" reads the
  value from `HostData` when clicked; on macOS it writes the general pasteboard from
  Rust with `org.nspasteboard.ConcealedType` and clears it after 30 s, and when the app
  quits, only if its change count did not move; elsewhere the text of the box is
  copied in the webview and the note says the clipboard is not cleared. The values never
  reach the assistant.
- **Exec.** `s` on a Pod row, in the detail of a Pod ("Shell s" in its header) or on a
  Pod node of the chain ("Terminal s"): the detail of the Pod opens, then the container
  chooser on the default container of the detail (the first not ready), then the
  popup. The answers: a toast ("Shell ouvert dans Terminal", "Commande copiée"),
  or the exec banner in the banner slot (no terminal: the command to copy; kubectl not
  found: the command and how the PATH was read; the script failed).
- **Delete.** "Supprimer…" last in the ⋯ menu of a detail (after a separator, in
  critical text, `⌘⌫` on its keycap), last of the object actions of the palette, and
  `⌘⌫` (Ctrl+⌫ outside macOS) on the open detail or the selected row of a list (not on
  Problems or the overview, not in a text field, not while a dialog or a menu is open;
  `keys::delete_target`). It only asks: the host resolves the kind and the uid, then
  sends the popup (a uid the app does not hold yet is a toast with "Ouvrez son détail,
  puis réessayez" on its own line, and disables nothing). The same confirmation popup, with "Supprimer Pod api-0", a UID row
  (no Namespace row for a cluster-scoped object), and a red box of what deleting it
  does (fixed slots, not a list: everything a Namespace holds, every object of a
  CustomResourceDefinition, the controller that probably recreates it, its dependents,
  then always "Une suppression ne s'annule pas"), and the red "Supprimer"
  (`.btn.danger`). Once sent it cannot be cancelled: "Suppression de … en cours…",
  Annuler is disabled and Escape is held until the answer
  (`protected::cancel_commands`). The answers: the toast "Suppression demandée : Pod
  api-0" (an open detail of that object goes back to its list), a toast for a 404,
  else the exec banner with "Réponse du cluster : …" and, for a 403, the
  `kubectl auth can-i delete` command to copy.
- **Disabled.** While the identity is not confirmed, and offline for a delete, every
  button is drawn disabled with the reason; `s` and `⌘⌫` say the reason
  in a toast. A refusal
  of the host disables that action with its reason until the detail changes.
- **Port-forward.** "Redirection de port…" (`⇧F`, the ⋯ item before the separator, a
  palette row) on a Pod, Service, Deployment or StatefulSet. It writes nothing to the
  cluster, so it is not a protected action; it opens access from this machine to
  something in the cluster, so it is still confirmed: the context, namespace, object and
  identity, the remote port (the declared TCP ports as chips) and the local port (on
  127.0.0.1, from 1024), what it reaches, then "Annuler" (Escape) and "Démarrer"
  (enabled once both ports parse; Enter in a field does nothing). Same scrim and inert
  window as the protected popup; the remote port field takes the focus; the language
  button stays usable. It is disabled like a delete (identity, then offline); kubectl
  missing is a banner, any other refusal a toast, a refused Start the verdict line of
  the dialog. The forwards are listed in the sidebar (see Triage, Sidebar); a context
  switch stops them with a toast, quit kills them
  (`kd_shell::live::stop_all_port_forwards`).

Tests: `tests/protected.rs` (the popup and its buttons, "Annuler" focused, Enter on the
focused button only and Enter right after `⌘⌫` that cancels, Escape, Tab and Shift+Tab,
the 500 ms guard and the single send, chooser, `s` and
Escape on the reducer, toasts and banners, the unconfirmed identity, the delete popup
and its consequences, `⌘⌫` that only asks, a sent delete that cannot be cancelled)
and `tests/protected_live.rs` over the kd-shell testkit (exec through the chooser and the
popup to the injected `NoTerminal` launcher, with a fake `kubectl` on the PATH that never
runs; "Afficher les valeurs" through one GET to every value, and a 403 to the `kubectl
auth can-i` command). `tests/secret_values.rs` covers the values part on fixtures (one
text node per value and never an attribute, base64, the button, "Masquer", 403, a
changed Secret, unknown keys, the generic detail, leaving the Secret, the copy note,
late or foreign answers, the palette path, odd values). The testkit serves full Secrets
by name, so values are tested live too.

## Desktop transport

Checked on dioxus-desktop 0.7.10 (sources in `~/.cargo/registry`, `src/edits.rs`,
`src/protocol.rs`, `src/query.rs`, and dioxus-interpreter-js `src/ts/native.ts`):

- **DOM edits: a local WebSocket.** The app binds `127.0.0.1` on a random port (one
  listener per app) and the page connects to `ws://127.0.0.1:<port>/<webview>/<key>`.
  The key is 256 random bytes from the OS RNG, generated per launch, hex encoded in the
  path and compared in constant time; the server then sends its own 256-byte key, which
  the page checks before applying any edit. Both keys are regenerated if the listener
  restarts. **The `Origin` header is not checked.** The key reaches the page through an
  inline module script in the index page.
- **Events: synchronous requests on the custom scheme.** Each DOM event is a
  synchronous `XMLHttpRequest` to `dioxus://index.html/__events` (the payload is base64
  JSON in a header); the answer says whether to prevent the default. Other messages
  (initialize, link clicks, query results) go through wry's IPC
  (`window.ipc.postMessage`), which is not a socket.
- **Element queries** (focus, scroll, size) are scripts run with `evaluate_script` that
  wrap their body in `new AsyncFunction(...)`.
- **Devtools / hot reload**: dioxus-devtools only connects when the `dx` CLI sets its
  environment variable, and only in debug builds. We never run under `dx`.

Verdict against the project's rule ("a local socket without a per-launch secret *and*
without an Origin check is refused"): the socket has a per-launch secret (512 hex characters,
mutual), so it is not refused; it has no Origin check. Checked by hand on a running
app: the only listener is `127.0.0.1:<random port>`, and a
WebSocket handshake with a wrong key and a foreign `Origin` gets
`HTTP/1.1 403 Forbidden` ("Invalid key"):

```sh
PORT=$(lsof -nP -iTCP -sTCP:LISTEN -a -p "$(pgrep -n kd-dioxus)" | awk 'NR==2{split($9,a,":"); print a[2]}')
curl -i -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \
  -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' -H 'Origin: http://evil.example' \
  "http://127.0.0.1:$PORT/0/00ff"
```

Re-checked by hand on a running app of the part 2 build (15/11/2026): one
listener on `127.0.0.1:<random port>`, plus the webview's own established connection;
the foreign-Origin handshake with a wrong key gets `HTTP/1.1 403 Forbidden` /
`Forbidden: Invalid key`. This external-connection case is not an automated test yet
(it needs a second process while the window is up).

## Content security policy

Set in the index page (`page::CONTENT_SECURITY_POLICY`):

```
default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src kd:;
font-src kd:; img-src 'self' data:; connect-src 'self' ws://127.0.0.1:*;
object-src 'none'; frame-src 'none'; worker-src 'none'; base-uri 'none';
form-action 'none'
```

What a strict policy would ask and what Dioxus 0.7 allows differ, measured on a running
app:

- `connect-src 'none'` is impossible: edits come over `ws://127.0.0.1:*` and events over
  `dioxus://` requests. With `'none'` nothing renders.
- `'unsafe-inline'` in `script-src` is needed for the Dioxus module loader (inline, it
  carries the per-launch key, so no hash can be precomputed).
- `'unsafe-eval'` in `script-src` is needed for element queries: without it WebKit
  answers "Refused to evaluate a string as JavaScript because 'unsafe-eval' ... is not
  an allowed source", and focus moves and scroll-into-view fail.
- Styles and fonts are strict: `style-src kd:` and `font-src kd:`. The page has no
  inline `<style>` and no `style` attribute; Dioxus sets style properties through the
  CSSOM (`style.setProperty`), which CSP does not restrict. The stylesheet (`@font-face`
  rules, `kd_tokens::css_root` and `assets/app.css`) is served by `page::AssetServer` on
  `kd://app/`, which only serves the stylesheet and the font files of the font plan, by
  exact file name.

So the protection against injected markup rests on: no `dangerous_inner_html` anywhere,
every cluster string rendered as text (Dioxus escapes it; `tests/smoke.rs` runs the
`<img onerror>`, `</script>`, attribute-breaking and bidi corpus on every Pod field and
every picker field), C0/C1 controls and bidi overrides removed at display, no
navigation (Dioxus opens `http(s)` links in the system browser and our navigation
handler refuses every other URL), no context menu, so no devtools or reload. The charts
are SVG elements and HTML boxes built in Rust (the chart kit, `ui/charts`): no chart data
ever goes through JavaScript, and the page loads no script of its own. `tests/smoke.rs`
also runs the injection corpus on the chain (raw messages, names, key parameters,
sibling statuses) and on the ExternalSecrets rows.

## Dioxus 0.7.10 findings worth keeping

- `MountedData::set_focus` always resolves to an error on desktop: its script returns
  nothing and the Rust side expects a boolean. The focus does move (a running app
  showed it through the focus event); the result is ignored.
- Resize events arrive asynchronously after the first render (ResizeObserver); the
  first frame uses a default rows area computed from the layout tokens.
- Resize events reach the `onresize` listener of an ancestor too, although
  dioxus-core lists `resize` as non-bubbling: the window root received the size of the
  table rows area until the table handler called `stop_propagation()`.
- `dioxus-desktop` pulls `cocoa`/`block 0.1.6`, which cargo reports as a future
  incompatibility warning.
- Debug builds add a "Help" menu (developer tools, float on top); release builds do
  not.
