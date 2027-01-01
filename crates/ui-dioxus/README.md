# kd-ui-dioxus

The Kubetaro desktop app (binary `kd-dioxus`), drawn in a Dioxus 0.7 desktop webview from
the kd-shell live host (the context of `--context`, else the kubeconfig's
`current-context` once a context was opened in the app; on the first launch the context
picker with nothing connected until a pick). Two looks live side by side while the screens
are ported one by one: the frame of the window and the Overview follow `DESIGN.md`, the panel of every other screen follows Triage
(`docs/design/triage/DESIGN.md`). The frame is a full-height sidebar (the context
switcher, "Search or run…", the tree of sections and entries with their failing counts,
the Assistant entry, the connection, the language button and "⋯" in its foot), folded into
a rail of icons in a narrow window, and one top bar per screen (title and count, the light,
live, "Protected"); the content lies in an inset panel under it. The
screens: the **Issues** screen (frame A1, Cmd+0 or G then I from anywhere: one row per
problem grouped by root cause, the tabs Open, Watching and Resolved today, the healthy
strip and the recent events, the issue pane with its "Why?" and "Check the permission"),
the **Overview** the app opens on, at launch and after each context pick (one
sentence in a header with a quiet picture, then the charts and the open problems on a
dark slab, range 1 h / 24 h / 7 j, G then O; O1 to O10 of `docs/behaviour.md`), the
context picker (frame A7: the whole main panel, the contexts, "Open a kubeconfig file…"),
and the lists (frame A2): Pods, External Secrets and every kind (Applications and
Certificates included), each with its saved views and their counts in the main bar ("All",
"Failing 312"..., keys `1` to `4`), its filter row (the namespace token and its popover of
checkboxes, one choice of namespaces for every list and the Issues screen, saved per
context, `lists::set_namespace`; the token of a saved view, the `/` filter, the sort
label). The charts are on the Overview only (no chart band, no KPI tiles, no key-hint
strip on a list).

The **detail** (`src/drawer.rs` plain, `src/ui/detail.rs` drawn, rules V4, V5 and D1 to
D8 of `docs/behaviour.md`; the code still calls it the drawer, from when it stood beside
the list): the one layer of the detail, a page in the place of its list. A click on a row
or Enter opens it, j/k go to the next and the previous row (a generic kind reads the
cluster once, where the selection rests), Escape and the back arrow go back to the list,
the row still selected. Its top line has the way back, the name, and the actions of the
object with "⋯" (which takes the actions the line has no room for); under it the facts
(the status, the kind, the namespace…), then the tabs Overview, Why (its red dot), Events
(their count), Logs and YAML. The Overview has the cause banner and the consumption across
the page, then the containers, the conditions and the latest events, and the related
objects with their states, the properties and the labels (in a 330 px column on the right
from 900 px of page);
it reads only what the app holds. The **Logs
tab** (frame A6, `src/ui/logs_tab.rs` on the buffer of `src/logs.rs`): Current or
Previous run, the levels with their counts (read once per line, stack traces keeping
their level), the search "3 / 9", Timestamps, Wrap, Follow, Paused, the download
(`~/Downloads`, never over a file, 0600) and "N new lines · resume End".

The **assistant panel** (⌘J, rules C1 to C6 of `docs/behaviour.md`,
`docs/design/triage/DESIGN.md` "Assistant panel"): a 440 px panel over the right of the
screen, that asks an OpenAI-compatible server about the open
context once the user set it up. It reads and proposes, never acts: a proposal is a
card whose button opens the usual delete or port-forward dialog.

The crate imports `kd-api`, `kd-shell`, `kd-tokens` and `kd-catalog` only (no Kubernetes
type, no kd-core type). Every word on screen comes from `kd-catalog`, in the language of
the UI: English by default, or French, Spanish, German or Brazilian Portuguese from the
language button of the sidebar foot (`src/language.rs`) or `--lang`. The window has a
light and a dark mode (`src/light.rs`), by default the one of the system. Below, a label is quoted in
English where its English text is settled (Overview, Why?, Protected, Show values, Copy
chain, Diagnostic report), else in French, as the French locale that the tests pin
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
cargo test --test app palette::           # the integration tests of one subject (`tests/app`)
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
movements off, the `.app` box at 1440 x 900. `tests/app/overview.rs` writes the Overview at 6,
40 and 500 Nodes, calm, broken, in the past and without rights. The page itself has no
script, so its header is the plain ground; to see the picture, serve a copy of the page on
`127.0.0.1` with `assets/fx/header.js` as `/fx/header.js`, and add
`<script src="/fx/header.js"></script>` at the end of its body. `tests/app/group.rs` writes the checked
rows of a list, their bar and menu, and the popup of a group action at each step
(`group-pods`, `group-asking`, `group-result`...), each also by night, at 1100 x 700, and in
the languages with the longest words. `tests/app/helm.rs` writes the Helm releases, their empty
and limited lists, and each part of a release (`helm-list`, `helm-detail`, `helm-values`...),
by day and by night. `tests/app/reach.rs` writes the "Pourquoi ?" of a Service, an Ingress and an
HTTPRoute, broken at each place and whole (`reach-label`, `reach-not-ready`,
`reach-route-refused`...), by day and by night. `tests/app/access.rs` writes the access rights: who
has a right, the rights of an account, an answer that misses something, the popovers
(`access-who`, `access-account`, `access-incomplete`...), by day and by night, and at 1100 x 700
in every language. `tests/app/talk.rs` writes who can talk to whom: a way that is open, closed, not
known or refused by Cilium, what goes around one Pod, the popovers and the links that lead there
(`talk-blocked`, `talk-allowed`, `talk-unsure`, `talk-cilium`, `talk-around`...), by day and by
night, and at 1100 x 700 in every language. `tests/app/sizing.rs` writes the right-sizing page: its groups, an unfolded row to
raise and to lower, what could not be read, no Prometheus (`sizing`, `sizing-raise`,
`sizing-lower`, `sizing-incomplete`, `sizing-empty`...), by day and by night, and in small windows.
`tests/app/application.rs` writes what an Argo CD Application deploys and deployed,
and the popup that takes it back (`application-resources`, `application-history`,
`application-popup`...), by day and by night, and at 1100 x 760 in every language.
`tests/app/argo_rollout.rs` writes a Rollout and an ApplicationSet: a canary that waits, aborted, a
blue-green, the analyses, the popup of an order, a generator that fails, the steps
(`rollout-canary`, `rollout-aborted`, `rollout-popup-promote`, `application-set-steps`...), by day
and by night, in German and at 1100 x 700.
`tests/app/upgrade.rs` writes the page before an upgrade: what is to settle, an answer that found
nothing, a refusal, its tabs and unfolded rows (`upgrade`, `upgrade-calm`, `upgrade-refused`...),
by day and by night, and at 1100 x 700 in every language.
`tests/app/compare.rs` writes the page that compares two sides: two namespaces, the menu of a side, the
hidden groups, another cluster before it is read, its login, its failure and after (`compare`,
`compare-menu`, `compare-hidden`, `compare-ask`, `compare-clusters`...), by day and by night, and at
1100 x 700 in every language.
`tests/app/scaling.rs` writes the "Pourquoi ?" of a workload that does not scale and of a Pod without
room (`scaling-maximum`, `scaling-no-room`, `scaling-keda`, `scaling-pod`...), by day and by night,
and in every language.
`tests/app/scans.rs` writes the page of what the scanners found and the tab of a workload: both tools,
one alone, none, a refusal, what nobody scanned (`scans`, `scans-image`, `scans-refused`,
`scans-tab`...), by day and by night, and at 1100 x 700 in every language.
`tests/app/compliance.rs` writes the page of the rules, a rule, who breaks them and the popups
(`compliance`, `compliance-rule`, `compliance-who`, `compliance-popup-block`...) the same way.
`tests/app/clusters.rs` writes the page of all the clusters: the choice, nothing read yet, a login, an
approval, readings that are whole, in part, failed or old, its line in the context picker
(`clusters`, `clusters-choose`, `clusters-login`, `clusters-approval`, `clusters-picker`...), by day
and by night, and in every language.
`tests/app/smoke.rs` writes the picker, the Pods list, the ESO view and its drawer, the chains, the
Applications and Certificates tables and the diagnostic report (`screen-1`, `screen-2`, `eso`, `eso-drawer`, `chain-s1`,
`argo`, `cert-manager`, `diagnostic`...); `tests/app/live.rs` writes the connection states
of a real `LiveHost` (`live-approval`, `live-device-code`, `live-expired`...). The
fixture pages render as the live host does: a fixture is connected as `kind-admin`
with its identity confirmed (`fixture::healthy_connection`), so a page shows a banner
or a dialog only when its test sets one; frame A7 (`welcome*`) is not connected.
Render them with headless Chrome:

```sh
mkdir -p /tmp/kd-dump
KD_DIOXUS_DUMP_DIR=/tmp/kd-dump cargo test --test app -- smoke:: overview:: group:: live::
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new \
  --disable-gpu --hide-scrollbars --window-size=1440,900 \
  --screenshot=/tmp/kd-dump/screen-2.png file:///tmp/kd-dump/screen-2.html
```

Fonts: the frame and the Overview use Mona Sans and Spline Sans Mono, held in the binary
(`kd_tokens::fonts::EMBEDDED_FONTS`) and served from there. A Triage panel uses the system
fonts first (SF Pro Text, SF Mono); Inter Tight and JetBrains Mono
(variable files in `crates/tokens/assets/fonts/`, `kd_tokens::font_plan()`) are its
bundled fallback off macOS, then the generic families.

## The window, the Overview, the lists, the detail and the mouse

The frame, the Overview, the lists and the detail follow `DESIGN.md`; the other screens follow
`docs/design/triage/` (its DESIGN.md has the tokens; Aurore, in
`docs/design/aurore/`, is history). The class of an element says which: `.on-air` and
`.on-slab` give the Triage names the values of the new look inside them, `.main.triage`
keeps the old ones (`kd_tokens::room`). What the UI adds on top of the tokens:

- **Window** (`src/ui/mod.rs`): the layer of the picture of the header behind everything
  (`ui/header.rs`, seen on the Overview only), the sidebar on air (`ui/sidebar.rs`,
  its foot in `ui/foot.rs`), then the main panel: the top bar without a ground of its own
  (`ui/mainbar.rs`), the one banner slot, then the screen, or the detail in its place.
  While
  a dialog is open, the main panel, the sidebar entries and the foot are `inert`; the
  context switcher and the language button stay usable (L4).
- **Light** (`src/light.rs` plain, `src/ui/light.rs` drawn, O7): day or night, by the clock
  of the computer or as the user chose (`data-light` on `.app`).
- **Sidebar** (`src/frame.rs` says whether it is folded): the context switcher (opens the
  picker), "Search or run…" ⌘K (opens the command palette), then the tree
  (`ui/kinds/mod.rs`, as in Lens): "Cluster" (Overview, Issues, Nodes, Namespaces, Events,
  APIServices, FlowSchemas, PriorityLevelConfigs), "Workloads" (Pods first), "Config",
  "Network" (its kinds, then "Redirections de port", the page of the forwards), "Storage",
  "Access control", "Custom resources" (the CRDs, then one caption per API group, folded
  until opened). Each screen has one entry (ExternalSecrets opens the External Secrets
  view); a kind the cluster does not serve or the user cannot list has none. Every section
  starts open, a click on its title folds it (for the session); j/k also stop on the
  section titles and the group captions, where Enter opens or folds the section or the
  group (→ opens, ← folds). Counts: failing in critical text (failing Pods, failing
  ExternalSecrets), to watch in warning text (degraded Deployments, NotReady nodes and
  pending claims from the Overview summary); the Applications and the Certificates from
  their periodic readings (Applications Degraded or Missing failing, OutOfSync to watch;
  Certificates not Ready failing, ending within 30 days to watch), else from the rows of
  their table while it is open; the number of running forwards (in warning text with the
  sync sign while one reconnects); a folded section or group adds up what it hides. The foot: the "Assistant" entry ⌘J (opens and closes the
  assistant panel, marked while it is open), the connection with the identity (or
  "Cancel") on the line under it, the language button (its menu opens upward), "⋯" with
  "Assistant settings…", "Prometheus history…" (`src/prometheus_setting.rs`, M7),
  "Diagnostic report…", on macOS the switch "Notify me of new
  issues" (`src/notify.rs`) and the switch "Tell me about new versions" (`src/new_version.rs`;
  ↑ ↓ between them), and above them the last notice and a newer version of the app (N1). Folded (`b`, or under 1 350 px of width until the user chose), it is a rail
  of icons (`ui/icons/frame.rs`: one icon, one meaning): a name is a tooltip, a count a
  dot, the custom resources one icon that opens the sidebar on them (O9).
- **Assistant panel** (`src/assistant.rs` plain, `src/ui/assistant.rs` drawn,
  `assets/assistant.css`): the last child of the columns, absolute at the right
  (`--assistant-w`, above the list or the detail), not modal, inert under a dialog. The header
  (context, settings, new conversation, close), the notice of where the data goes
  (always shown while set up), the conversation as a keyed list on `MessageKey`
  (questions, reads, answer text, proposal cards, end notes; it follows the end while
  the user is within 24 px of the bottom), and the composer (Enter sends, ⇧Enter a new
  line, Escape closes, at most 4 000 characters; Stop while a question runs). The answer
  text goes through the small safe renderer of `src/assistant_text.rs` (paragraphs,
  bullets, `code`, fenced blocks with "Copier"; no HTML, no link). Its settings dialog
  is `src/ui/assistant_settings.rs`: base URL, model, the key in a password field that
  is never drawn back (saved or forgotten on a `kd-ui-keychain` thread through
  `Source::key_store`, the store `main.rs` gives the host; its texts name the place of the
  key on this system, and when the system cannot save it the dialog offers to keep it in
  memory until the app quits), "Enregistrer et tester".
- **Top bar** (the main bar of the Triage documents and of the code): the fold button of
  the sidebar, the title and the count of the screen, its tabs, then the stale watches
  chip, "n not decoded", the resync progress, the TLS badge, and one pill with the
  light, "Live · HH:MM" (the objects watched in its tooltip; "State at HH:MM" while the
  Overview shows a past moment) and "Protected" with its lock. The pill never shrinks; the
  other items end with an ellipsis, or keep their dot alone, in a narrow window (L3). It
  stays above the scrim of a dialog; dialogs are centred over the main panel.

- **What changed** (`Screen::Changes`, `src/changes.rs` + `src/ui/changes.rs` +
  `assets/changes.css`; J1 to J7 of `docs/behaviour.md`): one row of 34 px per thing that
  happened, by day, the last first, on a thin line of time that is hatched where the app was
  closed. Main bar tabs (keys 1 to 5), the namespace token of every list and the period (`p`);
  or, from a problem or an object that fails, the page around that failure. The host is asked
  only while the page shows (`changes::subscription`).
- **Incident report** (`UiState::incident`, `src/incident.rs` + `src/incident/parts.rs` +
  `src/ui/incident.rs` + `assets/incident.css`; Y1 to Y9 of `docs/behaviour.md`): a dialog over a
  problem or an object that fails, with one Markdown text to copy or save. The text comes from
  `incident::write` alone, for the page as for the two buttons. Its parts are the list `PARTS`: to
  add one, add a line there, its function and its texts.
- **Access rights** (`Screen::Access`, `src/access.rs` + `src/ui/access.rs` +
  `assets/access.css`; Q1 to Q8 of `docs/behaviour.md`): two tabs (keys 1 and 2). "Who has
  this right" has the namespace token of every list and the questions (`n`), with a verb and a
  resource of one's own; "The rights of an account" has the account (`/`) and the groups of a
  user. The answer is one sentence, then rows of 34 px with the role and the binding behind
  each. The host is asked only while the page shows (`access::subscription`); `r` reads the
  roles again.
- **Who can talk to whom** (`Screen::Talk`, `src/talk.rs` + `src/talk/words.rs` +
  `src/ui/talk.rs` + `assets/talk.css`; E1 to E12 of `docs/behaviour.md`): what the NetworkPolicies
  and the policies of Cilium let through. Two tabs (keys 1 and 2): between two Pods, with the two
  ends (`/`, `x` swaps them) and the port (`p`), and around one. A sentence, the way with its two
  gates, then rows of 34 px, one per rule, that unfold into what the rule asks for beside what the
  other end has. "Related" of a Pod, a workload and a Service leads there, and so does the line of a
  NetworkPolicy in a "Why". The host is asked only while the page shows (`talk::subscription`); `r`
  reads the policies again.
- **Right-sizing** (`Screen::Sizing`, `src/sizing.rs` + `src/ui/sizing.rs` +
  `assets/sizing.css`; M11 to M18 of `docs/behaviour.md`): what the workloads ask for beside what
  they used over 7 days. Three tabs (keys 1 to 3), the namespace token of every list; a sentence,
  then rows of 34 px to raise and to lower, and three folded lines. An unfolded row has its
  containers and the YAML to copy (`c`); "Edit…" opens the editor with the values written
  (`sizing::Proposal`). The host is asked only while the page shows and once the context has a
  Prometheus (`sizing::subscription`).
- **An object that does not go away** (`src/deletion.rs` + `src/why_chain/deletion.rs` +
  `src/ui/why_deletion.rs` + `assets/deletion.css`; B1 to B9 of `docs/behaviour.md`): the Why tab
  of any object that is being deleted. The fifth adapter of the shared "Why?" draws what keeps it;
  under the chain, a section for each finalizer with the command to copy and the two protected
  actions. The host reads it with the detail (`Event::DeletionUpdated`): the page asks for nothing.
- **A workload that does not scale** (`src/scaling.rs` + `src/why_chain/scaling.rs` +
  `src/ui/why_scaling.rs` + `assets/scaling.css`; A1 to A9 of `docs/behaviour.md`): the Why tab of
  an autoscaler, an object of KEDA, a workload they drive and a Pod that waits for room. The sixth
  adapter of the shared "Why?" draws what blocks; under the chain, the road with every step
  (`why_chain/scaling/road.rs`) and what the blocked step is made of. The host follows the road
  with the detail (`Event::ScalingUpdated`): the page asks for nothing.
- **Before an upgrade** (`Screen::Upgrade`, `src/upgrade.rs` + `src/ui/upgrade.rs` +
  `assets/upgrade.css`; U1 to U9 of `docs/behaviour.md`): no entry in the sidebar, the filter row
  of the Nodes and the palette open it (`Screen::entry` keeps "Nodes" lit). Main bar tabs with
  their numbers (keys 1 to 5), the target in the filter row (`p`), one sentence, what could not be
  read, the versions on a line, then one row of 34 px per thing to settle or to check. `y` copies
  the whole page in Markdown (`upgrade::markdown`), `r` reads the cluster again. The host is asked
  only while the page shows (`upgrade::subscription`).
- **Compare** (`Screen::Compare`, `src/compare.rs` + `src/ui/compare.rs` + `assets/compare.css`; S1
  to S10 of `docs/behaviour.md`): no entry in the sidebar, the filter row of the Namespaces and the
  palette open it. The groups of differences in the filter row (a click hides one, kept in
  `preferences.toml`), the names of the two sides over their columns with the menu of each (`1`, `2`),
  then one row of 34 px per object that is not the same. Another cluster is only named by the menu: a
  panel asks before it is read (`compare::read`), and the plugin that waits is approved in the dialog
  of the live mode (`compare::approval`). `y` copies the page in Markdown (`compare::markdown`),
  `r` reads both sides again. The host is told when the page is left (`compare::subscription`).
- **Scan results** (`Screen::Scans`, `src/scans.rs` + `src/ui/scans.rs` + `assets/scans.css`; X1 to
  X8 of `docs/behaviour.md`): an entry after "Right-sizing" when the cluster has the reports of
  Trivy Operator, else the palette alone opens it. The severities and "With a fix" (`f`) in the filter
  row, one sentence, then one row of 34 px per image; what has nothing to install is folded with its
  number. `y` copies the page in Markdown (`scans::copy`), `r` reads again. The host is told when the page is
  left (`scans::subscription`). The tab "Scans" of a detail (`c`, X9; `src/scans/tab.rs` +
  `src/ui/scans_tab.rs`) shows with `DetailUi::scanned`.
- **Compliance** (`Screen::Compliance`, `src/compliance.rs` + `src/ui/compliance.rs` +
  `assets/compliance.css`; X11 to X20 of `docs/behaviour.md`): an entry after "Scan results" when the
  cluster has Kyverno, Gatekeeper or the checks of Trivy. Main bar tabs Rules and Who breaks them (`1`,
  `2`), the modes in the filter row, one row of 34 px per rule or per workload. A rule opens as a detail
  of its own (`compliance/rule.rs`). The mode, an exception and a new rule are in `compliance/order.rs`,
  drawn by `ui/compliance_orders.rs`. The host is told when the page is left
  (`compliance::subscription`). `compliance::named_rule` is the key of a rule known by its name only: a
  refusal in "Why?" opens it.
- **All my clusters** (`Screen::Clusters`, `src/clusters.rs` + `src/ui/clusters.rs` +
  `assets/clusters.css`; Z1 to Z12 of `docs/behaviour.md`): no entry in the sidebar, the line at the top
  of the context picker (`ui::clusters::wall`), the palette and G then A open it, also before any context
  is open. The choice of the contexts first, then one row per cluster with its three worst problems. The
  readings (`kd_shell::clusters`) live beside the host, in a root context (`clusters::ClusterNews`), so
  that they outlive a switch; the page only asks (`clusters::Ask`). `clusters::land` goes to the
  problem a cluster was opened for.
- **Issues** (`Screen::Issues`, `src/issues.rs` + `src/ui/issues.rs` +
  `assets/issues.css`): the screen at start (frame A1). Main bar tabs Open / Watching /
  Resolved today (keys 1, 2, 3); group headers Critical and Needs attention (34 px,
  foldable: a click, Enter, ← →); rows of 44 px (severity icon, title sentence, mono
  `ns/name`, "N affected", area, age), under the filter row with the namespace token
  of every list and the search field (`/`; both narrow the tabs, the namespace the
  recent events too, once per change: `issues::narrowed`, `HostData::narrow_issues`;
  a narrowed tab the host cut says so and never shows its all-clear: `issues::HostCut`);
  the healthy strip (four stats with sparklines, each opens its list) and the recent
  Warning Events; the issue pane (452 px, region ⌘3: docked from 1 280 px, over the
  list below) with the issue's header, the shared
  "Why?" (`ui::why::issue_pane`), "See the full why `w`" for an Application or a
  Certificate, "Check the permission" and the actions. Data: `IssuesUpdated`,
  subscribed once a context is open, for the session (`ui::subscribe_issues`: the
  sidebar entry shows the open count on every screen); moving over the list sends
  nothing (`docs/behaviour.md`, I1 to I7).
- **Overview** (`Screen::Overview`, `src/overview/` plain, `src/ui/overview/` drawn,
  `assets/overview.css`; O1 to O6): the first entry of the sidebar. The headline
  (`hero.rs`) in the header, then on the dark slab the lead chart with its lanes (`lead.rs`)
  and the open problems (`problems.rs`), the cabinets (`cabinets.rs`), the Pods not Running
  by namespace (`namespaces.rs`), what is free (`capacity.rs`) and the last line.
  `overview::deck::Deck` shares the window between them; the slab scrolls only when a chart
  has a sentence to say that does not fit.
  Every part starts from one `page::Page`, so two figures of one thing never disagree. A
  chart is SVG written from Rust; `T` shows it as a table (`table.rs`). Range 1 h / 24 h /
  7 j (keys 1, 2, 3), stops (j/k), the mark inside one (h/l), Space pins, Enter opens. Data:
  `OverviewUpdated` and `OverviewSeriesUpdated`, subscribed once per context and range
  (`ui::subscribe_overview`), and the `FleetSnapshot` of the core for the seats and the
  counts of this second.
- **Header** (`src/fx.rs`, `src/ui/header.rs`, `assets/fx/header.js`; O8, O10): the picture
  behind the top bar and the headline of the Overview. The app draws one empty element,
  `#header-fx`, and says in `data-shown` whether it is in sight; the script puts its canvas
  in it, draws until the picture is finished, and stops. See "What the script of the header
  may receive".
- **Lists** (`src/lists.rs` plain, `src/ui/lists.rs` drawn, `assets/lists.css`):
  the saved views of each list (`lists::views`: the fixed ones of Pods and External
  Secrets, those the kind of a generic table announces, `KindView::views`), keys `1`
  to `4` (`lists::digit`), the counts of the core (`TableSnapshot::view_counts`, no
  request, kept row by row by the core); the filter row and its tokens
  (`ui::lists::filter_row`); the search of every list is the core's
  (`kd_api::search`: name, namespace, status, every column, labels, `key=value`); the
  main bar counts "shown / total" while a filter hides rows (`ui::mainbar`). The column
  chooser ("Columns", `c`, `src/columns.rs`): the columns shown per list for the
  session, the name always (`ColumnsUi`, `table::fit_columns_hiding`). The columns are
  as wide as what they hold
  (`table::fit_columns`): the widest of the header and of the values drawn
  (`table::Want`, measured with the advances of the UI font, `text::ui_text_width`),
  never narrower while the same list scrolls (`table::ColumnMemory`); the room to
  spare goes by `fr`. Short of room, a table gives up columns by priority (Node and
  the Restarts header of Pods, the IP columns of a generic kind, the 24 h strip of
  External Secrets, as soon as a value would be cut; the last columns when much more
  is missing), then the column with the most room over its narrowest width gives it,
  the name last (middle ellipsis); a status, a time or a number is never cut. The
  last track of every list is the "⋮" of its rows (`table::ROW_MENU_WIDTH`, 36 px;
  the columns share `table::columns_width`).
- **Row menu** (`src/row_menu.rs` plain, `src/ui/row_menu.rs` drawn, rule V9): "⋮" at
  the end of every row of every list and of the rows of Issues (the menu of the
  cause), a right-click on a row, or ⇧F10 (the context-menu key) on the selected row.
  Its items come from `actions` (`row_menu::items`: the bar but "Delete…", the copies,
  then "Delete…"), gated by `actions::block`; an item runs `actions::click` on
  `Surface::Row` (the same function as the bar button). One menu at a time in the app
  (`UiState::row_menu`). A table draws it once, over the rows, at the row of the window
  that holds it (found while the rows of the window are drawn: no search of the whole
  list at a render); Issues draws it in the row.
- **Detail** (`src/drawer.rs` plain, `src/ui/detail.rs` drawn, rules V4 and V5): opened
  in the place of the list by a click on a row (`drawer::click_row`), Enter, `l`, `w` or a double click (`keys::open_drawer`), from anywhere else through
  `drawer::open_object` (its list shown, the row selected once the list holds it:
  `drawer::show_list_of`); left by Escape or the back arrow. It follows the selection
  (`drawer::follow`): a row of the Pods or External Secrets list asks the core at once
  (`drawer::detail_from_state`, built from its state, never a request); a row of a
  generic table waits until j/k rest (`state::FOLLOW_DEBOUNCE`, 250 ms) and asks once,
  where the selection stopped (`drawer::take_due`, sent by `ui::after_drawer`, woken by
  the timer of `ui::protected`). `tests/app/drawer_live.rs` walks the Pods list (also the
  Pod of the testkit's namespace without ExternalSecrets), the External Secrets list
  and a generic table of ExternalSecrets in a namespace the engine does not watch. Its
  actions are shared between its line and its "⋯" by their measured widths
  (`ui::actions::bar`).
  The cause banner reads a known chain (`chain::known_chain`, `chain::cause`), the links
  of raw messages come from `src/linkify.rs`, the badges of a generic row from
  `ui::badges`.
- **Sparkline** (`src/ui/charts.rs`): the small line of the healthy strip of Issues, SVG
  drawn from Rust. It is what is left of the chart kit of the old dashboard.

Mouse navigation (the keyboard is unchanged, `tests/app/keyboard.rs`):

| Where | Click | Other |
|---|---|---|
| Sidebar | the context switcher opens the picker; "Search or run…" opens the command palette (as ⌘K); an entry opens its screen ("Assistant" opens or closes the assistant panel); a section title folds or opens it; the language button opens the language menu (a click picks, a click outside closes); "⋯" opens its menu | the top 44 px drag the window; the chevron of a section shows on hover; smooth scrolling |
| Top bar | the fold button of the sidebar; the light button goes to the other light, day or night; "Revenir au direct" while a past moment is pinned | the bar but its controls drags the window; "Protected", the live state and the stale watches chip have a hover title |
| Overview | the buttons of the headline open Issues or the Pods; a moment, a status or a namespace is pinned, a second click on a status or a namespace opens its Pods; a lane opens its list; a cell opens its Node, a problem or its number on the chart its issue; a click on nothing releases | hover shows the same thing in all the charts (O4); the blades of the header turn near the pointer (O8) |
| Tables | a header sorts; a row selects and opens its detail in the place of the list; "⋮" opens the menu of the row (a click outside closes it) | the second click of a double click lands in the detail the first one opened, and does nothing there; a right-click on a row (or a row of Issues) opens its menu |
| Lists | a view tab shows its view; the namespace token opens its popover (a row toggles its namespace, a click outside closes it), a × removes its filter; the sort label goes back to the default sort | |
| Assistant panel | the gear (settings), new conversation, close; a suggestion fills the composer; "Envoyer", "Arrêter"; "Copier" under a code block; a card's "Ouvrir" (the detail), "Supprimer…" and "Redirection de port…" (the usual dialog); "Réessayer" | the answer text is selectable; the conversation follows its end until the user scrolls up |
| Detail | the back arrow, the namespace among the facts (sets it for every list), the actions ("Logs", "Shell", "Port-forward…", "Edit", "Delete…"), "⋯", tabs, "Edit", "Check…", "Cancel" and "Reload" of the YAML tab, "See the chain", "Copy chain", "All n", related links and linked names, a node of the chain (focuses), "Forward…" of a declared TCP port (the dialog with that remote port) or "Stop" and the address of its running forward (`ui::ports`), the logs controls (run, levels, search arrows, toggles, download, the new-lines pill) | double click on a node of a chain of the core opens its detail (as Enter); hover and press states; "Afficher les valeurs", "Shell", "Port-forward…", "Forward…", "Edit", "Delete…" and "Terminal" ignore clicks and take no pointer event for 500 ms after the detail opened or moved to another row (`state::CLICK_GUARD`); a detail opened by a row click ignores every click for 500 ms (`keys::chain_click`) |

Every clickable thing has `cursor: pointer`, a hover state over `--dur-hover` (140 ms,
zero under reduce motion) and never changes layout on hover.

## Keyboard: command palette, shortcuts sheet, window keys (rules K1 to K6)

| Key | What it does | Where it is handled |
|---|---|---|
| ⌘K | opens the command palette; ⌘K or Escape closes it, the focus goes back where it was | `keys::Chord`, `palette::palette_key` |
| `?` | opens the shortcuts sheet; Escape or `?` closes it | `keys::handle_key`, `shortcuts::sheet_key` |
| ⌘O | opens the context picker on the current context, and closes it (only while a context is open) | `keys::Chord`, `picker::picker_key` |
| ⌘J | opens the assistant panel, the focus in its composer, and closes it (the focus goes back to its region); Escape closes it too | `keys::Chord`, `assistant::toggle` |
| Enter, ⇧Enter, Escape (the composer) | sends the question (with the object of the open detail as its focus), a new line, closes the panel and keeps the draft; the window chords still work, every other key types | `ui::assistant::on_composer_key`, `assistant::composer_key` |
| Enter, Space, Tab, ⇧Tab (a button of the assistant panel) | the webview's own: press the button, move to the next or previous control; the window keys do not see them (Enter never opens the selected row from there); Escape closes the panel | `ui::assistant::panel`, `assistant::panel_button_key` |
| ↑ ↓, Enter, Escape (the picker) | move across Recent and Others, open the context (L2), close the picker; ↓ past the last row onto the files box, Enter there forgets the file (P6) | `picker::picker_key` |
| ⌘⇧N | on a list, the popover of the namespace token (↑ ↓ move, Space toggles, Enter, Escape and ⌘⇧N close, the focus going back to the filter field when it had it; its search field types the other keys); elsewhere the palette on the namespaces, Enter sets that namespace alone for every list | `keys::Chord`, `lists::namespace_menu_key`, `palette::run_row`, `lists::set_namespace` |
| G then P / E / O (1 s) | Pods, External Secrets, Overview (as the sidebar); a modifier pressed alone (the Shift of a capital) does not end it | `keys::go_key` (clock: `UiState::clock`) |
| ⌘[ | back one place of the navigation history (20 places); the produced `[` whatever Alt and Shift (⌥⇧( on a French Mac) or the physical key right of P | `keys::Chord`, `keys::go_back` |
| `o` / `d`, `w`, `e`, `l`, `v` (detail) | the Overview, Why, Events, Logs and YAML tabs; ← → the next tab without asking for the chain (`w` or Enter on Why asks); `y` copies the chain; Escape closes "⋯" first | `keys::detail_key`, `keys::browse_tab`, `keys::request_why` |
| `/`, `n` `N`, End, `⇧E` (logs) | search, next and previous match, follow the end, errors only | `keys::logs_key` |
| ⌘E (the detail, a list row) | opens the detail of its object or of the selected row on its YAML tab in edit mode, the text field focused once the YAML is read; disabled actions say their reason as a toast; the text field types every key but Escape (the focus back to the detail) and Tab | `keys::handle_key`, `edit::start`, `keys::detail_key` |
| `⇧F` (the detail, a list row) | asks for a port-forward of the object of the detail or the selected row (a Pod, Service, Deployment or StatefulSet): the host answers with the dialog, nothing starts before Start | `keys::handle_key`, `port_forward::request` |
| j/k, Enter (a row of the port-forwards page), Tab ⇧Tab Escape (its unfolded row) | move over the rows; Enter unfolds the row, its first button focused; Tab goes round its buttons, every other key is held, Escape or Enter folds it (the focus goes back to its row) | `port_forward::page_key` |
| `1` to `4` (a list) | the n-th saved view of the list (a list with fewer views takes the key and does nothing) | `lists::digit`, `lists::set_view_at` |
| `/` (a list, Issues) | focuses the filter field (the search of Issues); Escape clears it, Enter keeps it, both give the focus back to the rows | `keys::table_key`, `issues::list_key`, `keys::filter_key` |
| `c` (a list) | opens the column chooser (↑ ↓ or j k move, Space toggles, Enter, Escape and `c` close; the other keys are held) | `keys::table_key`, `columns::menu_key`, `ui::columns_menu_key` |
| ⇧F10, the context-menu key (a list, Issues) | opens the menu of the selected row (of the cause of the issue highlighted), its first item under the cursor: ↑ ↓ (j k), Home, End move, Enter or Space runs, Escape, Tab or ⇧F10 close (the focus goes back to the rows); the other keys are held | `keys::handle_key`, `row_menu::menu_key`, `ui::row_menu_key` |
| j/k (a list; the detail on Overview or Events, over its own list) | select the row; in the detail, go to the next and the previous row (a generic kind asks once the selection rests); in a detail opened from Issues, the Overview or the port-forwards they do nothing | `keys::select_row`, `drawer::follow` |
| a click (a list) | selects the row and opens its detail | `drawer::click_row` |
| Enter or `d`, `l`, `w` (a list) | open the detail of the selected row on Overview, Logs (a Pod or a workload) or Why (a Pod, an ExternalSecret) | `keys::table_key`, `keys::open_drawer` |
| Escape (the detail, a list, Issues, the Overview) | goes back from the detail to the list (the row stays selected); in a list, clears the filter; on the Overview gives back one step: the table, what is pinned, what is pointed at, the mark | `keys::table_key`, `issues::list_key`, `overview::overview_key`, `keys::detail_key`, `keys::close_detail` |
| `1` `2` `3`, j/k, h/l, Space, Enter, `T`, `w` (the Overview) | the period, the stop, the mark inside it, pins it, opens it, the chart as a table, the main issue (O6) | `overview::overview_key` |
| `b` | folds and unfolds the sidebar (O9) | `keys::handle_key` |

Single letters and `?` type in text fields (filter, log search, palette field, picker
field, the composer of the assistant, the editor of the YAML tab); during a protected flow or under a dialog, menu or the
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
  place the sheet says it works (the Pods and ESO lists for `w`,
  the Why tab of the detail for `y`, which the sheet tags "in
  the chain"; the detail of a selected row for Escape; the Pods, ESO and Applications lists
  for `1` to `4` and ⇧F10; the detail of a Pod for the Object keys, its Logs tab for `⇧E`),
  so it never lists a dead key.
- Timings (release): `cargo test --release --test app palette_timing:: -- --ignored
  --nocapture` prints, on a synthesized index of 50 000 Pods, the palette opened to its
  first render, and the match and re-render of each keystroke (each under 16 ms). The
  core alone switches a view of 50 000 rows in 3 to 10 ms (`cargo test -p kd-core
  --release --test engine table_view:: -- --ignored`).
  `logs_timing::` times the log buffer at its largest (10 000 lines, 16 MB): 100 000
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
               groups, pane, search), the narrowing by namespace and search, its keys, the subscription, the words of a row (title
               sentence, area, age, affected), the stats of the healthy strip, the
               strict parse of an RBAC denial and its `kubectl auth can-i` command
  issues/tests.rs  its tests (keys, what is sent, titles, the permission parser)
  changes.rs   the page of what changed as plain data: ChangesUi (tab, period, current row,
               the failure it is around), its keys, the subscription, the days and the gaps,
               the words of a row, the failure of an issue or of a detail
  changes/tests.rs  its tests
  incident.rs  the incident report as plain data: IncidentUi (the problem as it was when the
               dialog opened, the notes, the length, the parts taken out), what it waits for,
               the text; incident/parts.rs, the list of its parts
  incident/tests.rs  its tests (the text whole and part by part, what may not get in)
  access.rs    the page of the access rights as plain data: AccessUi (tab, question, account,
               current row, popover), the question sent, the answer in words, the rows of the
               popovers, its keys, the subscription
  access/tests.rs  its tests
  talk.rs      the page of who can talk to whom as plain data: TalkUi (tab, ends, port, current
               row, what is unfolded, popover), the question sent, the rows of the popovers, its keys
  talk/words.rs  its answer in words: the sentence, the gates, the rules, what misses
  talk/tests.rs  its tests
  sizing.rs    the right-sizing page as plain data: SizingUi (tab, current row, unfolded one), what
               is asked, the sentence, the rows, the containers and the notes in words, its keys
  sizing/draft.rs  the values proposed, written into the YAML of the editor
  sizing/tests.rs  its tests
  upgrade.rs   the page before an upgrade as plain data: UpgradeUi (tab, target, current row, what
               is unfolded), the question sent, the answer in words, its Markdown, its keys
  upgrade/tests.rs  its tests
  compare.rs   the page "Compare" as plain data: CompareUi (the two sides, the menu, the hidden
               groups, the current row), the question sent, the other cluster, the answer in words,
               its Markdown, its keys
  compare/tests.rs  its tests
  scans.rs     the page "Scan results" as plain data: ScansUi (filters, current row, unfolded one,
               open groups), what is asked, the images in words, its keys
  scans/tab.rs   the tab "Scans" of a workload: what it asks, its containers and its rules in words
  scans/copy.rs  the page in Markdown
  scans/tests.rs  their tests
  compliance.rs  the page "Compliance" as plain data: ComplianceUi (tab, filter, current row, open
               groups), what is asked, the rules and who breaks them in words, its keys
  compliance/rule.rs   a rule that is open, in words
  compliance/order.rs  its mode, its exceptions and a new rule: the forms and what the popup says
  compliance/copy.rs   the page in Markdown
  compliance/tests.rs  their tests
  clusters.rs  the page "All my clusters" as plain data: ClustersUi (the contexts, what was read of
               them, the choice, where a click goes), the rows in words, the sentence, its keys
  frame.rs     the sidebar as plain data: folded or open, its width, the moment the frame
               shows
  light.rs     day or night: the clock or the choice of the user
  fx.rs        the script of the header and the answers under /fx/
  overview/    the Overview as plain data: OverviewUi (range, stop, mark), its keys, what
               each thing opens; deck.rs (the geometry of the page), lead.rs (that of the
               lead chart: threads, lanes, causes), marks.rs (what is pointed at and pinned)
  lists.rs     the lists as plain data: the saved views of each list, keys 1 to 4,
               the namespaces of every list (`set_namespace`, its choices, the
               popover and its keys, saved per context)
  columns.rs   the column chooser as plain data: the columns of each list, those
               shown for the session (ColumnsUi), its rows and keys
  drawer.rs    the detail as plain data: how it follows the selection (and the read
               it waits for on a generic kind), a click on a row, opening an object
               in the place of its list
               (a Secret over the screen shown: its list reads every namespace)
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
  key_store.rs the safe place of the system for the API key of the assistant: the
               Keychain (kd-shell), or one of the stores below
  key_store/keyring.rs  the steps with a Linux keyring (find, unlock, write, delete)
  key_store/linux.rs    their calls to the Secret Service, on D-Bus through gio
  key_store/windows.rs  the Credential Manager
  notify.rs    the notifications of the new problems (I8): what they say, how macOS shows
               them; when is the rule of kd-shell (issue_news)
  new_version.rs  the newer versions of the app (N1): the switch, what the foot shows, and
               the watch of kd-shell (new_version) behind them
  usage_history.rs  the past of the CPU and memory in the charts of a detail (M6): what the
               host is asked for, its answer, the points joined to the present
  prometheus_setting.rs  "Prometheus history…" (M7): the Service picked for the context
  table.rs     virtual window math, reveal scroll, sort toggling, status tones,
               stale scopes, list progress
  chain.rs     chain layout: track items (nodes, edges, groups), tones, tags,
               edge direction, keyboard focus order (R2), nearest-edge scroll (R3),
               raw box clamp (R1), conclusion key, the text of "Copy chain", the
               chain the app holds for an object and its cause (the cause banner)
  text.rs      middle truncation, wrapped line estimate (raw box clamp, R1), display
               filter for cluster text, the look-alike form of a context name and its
               hidden characters as codes (look_alike_key, name_parts, escaped_name)
  logs.rs      the logs tab as plain data: buffer, levels, window, follow rule, search,
               download
  actions.rs   the actions of an object as plain data, one model for the action bar
               of the drawer, the menu of a row, the palette and the
               keys: what each kind has, where each is drawn, its gate, what a click
               sends (also "Rediriger…" and "Arrêter" of one declared port)
  row_menu.rs  the menu of a row as plain data: its items, one menu open at a time,
               its keys (⇧F10), what an item runs
  protected.rs the protected actions (exec, delete, edit, scale, restart, cordon,
               drain, trigger, suspend) as plain data, with the scale dialog
               (`ScaleDialog`)
  edit.rs      the editor of the YAML tab as plain data: start, the draft, "Vérifier…",
               the answers of the host, "Recharger", the question before a changed
               draft is left (hold_leave)
  secret_values.rs  the values of the open Secret ("Afficher les valeurs") as plain
               data: the accept rules of the host's answers, `sent`, `forget_elsewhere`
  helm.rs      the content of the open Helm release as plain data: what was asked for,
               its answer, its tab, `forget_elsewhere`
  protected/fixture.rs  fixture data of the protected actions (tests)
  port_forward.rs  port-forward as plain data: `request` (the one entry point of the
               bar button, `⇧F`, the palette row, "Rediriger…" of a declared port,
               "Relancer…"), `running_on` (the forward that runs to one port), the
               dialog of the host and its verdict, the two port fields (the local
               follows the remote until typed), `start_command` (the only builder of
               ConfirmPortForward)
  clipboard.rs "Copier" of a Secret value (cleared after 30 s on macOS), text copies
  shell_panel.rs  the panel of the shells as plain data: tabs, the one shown, who has the
               keyboard, the question before quitting; `screen` (size, scroll, selection,
               colours) and `typing` (from a key to the bytes of a terminal)
  restart.rs   startup guard of live mode, relaunch after a core panic
  diagnostic.rs  what the UI adds to the diagnostic report (UI stack, locale, restarts)
  argo.rs      the Applications as plain data: the counts of their sidebar entry, tones
  argo_tabs.rs what an Application deploys and deployed, as plain data (G1 to G7 of
               `docs/behaviour.md`): ArgoTabs (filter, rows chosen, scrolls), the rows and their
               order, what is refused, the keys
  argo_tabs/tests.rs  its tests
  argo_rollout.rs what a Rollout of Argo Rollouts says (G8 to G12), as plain data: the orders of
               where it stands, its sentence, its steps, its analyses, the rows and the lines of
               the popup of an order; argo_rollout/tests.rs, its tests
  application_set.rs why an ApplicationSet creates nothing, and its Applications by step (G13 to
               G15), as plain data; application_set/tests.rs, its tests
  cert_manager.rs  the Certificates as plain data: the counts of their sidebar entry,
               expiry windows, tones
  why_chain.rs the one model of the shared "Why?" and its adapters (the chain of
               the core, Argo CD, cert-manager, the one node of an issue's cause):
               header, trace, cause, tags, keyboard order, the copy (one Markdown
               writer, kd-catalog)
  fixture.rs   (feature fixtures: the tests only) hand-built data for headless
               renders: a Pods table resyncing from the cache, the ESO view, the S1
               chain, the multi-track chain and S4, the twelve contexts of the picker
  fixture/helm.rs      invented Helm releases
  fixture/argo.rs      an invented Application: its resources, its versions, its popup
  fixture/argo_rollout.rs  an invented Rollout: a canary that waits, aborted, a blue-green
  fixture/application_set.rs  two invented ApplicationSets: one that fails, one by steps
  fixture/overview.rs  the Overview data of the fixtures (summary and series)
  fixture/fleet.rs     the Nodes and Pods of the fixtures, and the pages of a review
  ui/
    mod.rs       App (the only component with hooks, but for the terminal of a shell),
                 View, run_effects, wake loop, status wash tracker
    sidebar.rs   the context switcher (opens the picker), "Search or run…", the
                 tree of sections and entries (ui/kinds/mod.rs) with their counts
    shell_panel.rs  the panel of the shells: tabs, the terminal (a component with its own
                 wake-ups, 60 drawings a second at most), why a shell ended
    quit.rs      "Quit?" while a shell runs, and the menu of macOS
    foot.rs      the sidebar foot: the Assistant entry, connection and identity, language button and
                 menu, the "⋯" menu (assistant settings, diagnostic report), the last
                 notice
    notify.rs    the switch of the notifications in that menu, and whether the window is in
                 front
    new_version.rs  the switch of the newer versions in that menu, and their notice in the foot
    mainbar.rs   the top bar of every screen: fold button, title and count, tabs, stale
                 watches, resync, TLS badge, then the pill: light, live state, "Protected"
    light.rs     the light button
    header.rs    the layer of the picture of the header, and the asset handler of /fx/
    charts.rs    the sparkline of Issues
    issues.rs    the Issues screen: tabs (in the main bar), groups and rows, healthy
                 strip, recent events, the issue pane and "Check the permission"
    changes.rs   the page of what changed: tabs, filter row, rows, gaps, and the link "What
                 changed just before"
    incident.rs  the dialog "Incident report…", and the buttons that open it
    access.rs    the page of the access rights: tabs, filter row and its popovers, what could
                 not be read, sentence, rows, and the links "Its rights"
    talk.rs      the page of who can talk to whom: tabs, ends and port with their popovers, way,
                 rules, and the links "Who may talk to it" and "See who may come in"
    sizing.rs    the right-sizing page: tabs, filter row, what could not be read, sentence, rows
                 with their bars, the containers and the YAML of the unfolded one
    argo_rollout.rs a Rollout in its Overview (sentence, steps, versions, analyses), the tab
                 "Analyses", and what the popup of an order adds
    application_set.rs an ApplicationSet in its Overview, and the tab "Applications"
    argo_tabs.rs the tabs "Resources" and "History" of an Application, their short form in its
                 Overview, and the rows of the popup that takes it back
    upgrade.rs   the page before an upgrade: tabs, target, sentence, versions, rows, and its
                 button on the list of the Nodes
    compare.rs   the page "Compare": groups, the two sides and their menu, the question before
                 another cluster, rows, and its button on the list of the Namespaces
    scans.rs     the page "Scan results": tabs, filters, sentence, rows, the packages of an image
                 and the objects of a rule
    scans_tab.rs the tab "Scans" of a workload
    clusters.rs  the page "All my clusters": rows, a login, the choice of the contexts, and its line
                 at the top of the context picker
    overview/    the Overview: page.rs (what a render knows), hero.rs, lead.rs,
                 problems.rs, capacity.rs, namespaces.rs, cabinets.rs, table.rs
    lists.rs     the saved-view tabs of the main bar and the filter row of a list
                 (the namespace token and its popover, the search field, the column
                 chooser; the filter row of Issues: the token and its search field)
    badges.rs    the status badges of a row of a generic kind, the links of a raw
                 message, a link that opens the detail of an object over its list
    actions.rs   the actions of an object on the line of its detail: its buttons, their
                 reasons, and what goes into its "⋯"
    row_menu.rs  the "⋮" of a row, its right-click, and its menu (over the rows of a
                 table, in the row of an issue)
    tables.rs    TableKind (PodsTable, ExternalSecretsTable), freshness
                 header, table bar, virtualized table
    eso.rs       the ESO view: its list
    eso_history.rs  the "24 h" column of the ESO table, one cell per hour
    cert_manager.rs  the expiry text of a Certificate
    kinds/       the generic browser: the sidebar tree, generic table, detail hooks
    detail.rs    the detail of one object: the way back, name, actions and facts, tabs,
                 Overview
    logs_tab.rs  the Logs tab of a Pod or of a workload
    protected.rs the protected actions on screen: dialogs (the delete one with its
                 consequences, the edit one with its changed paths, the scale dialog,
                 the scale one with "3 → 5" and its notes, the restart, cordon,
                 suspend, trigger and drain ones), exec banner (also a failed
                 delete or write)
    edit.rs      the editor of the YAML tab ("Éditer", the text field and its line
                 numbers, "Vérifier…", why a check failed) and "Abandonner les
                 modifications ?"
    secret_values.rs  the values part of a Secret detail: the button, the values, "Copier",
                 the 403 banner
    helm.rs      the Overview of a Helm release: its history, "Afficher le contenu", the
                 values, the notes and the objects
    port_forward.rs  the port-forward dialog and the "Redirections de port" page:
                 its rows, the unfolded row
    ports.rs     the declared ports of a detail (the "Ports" section of a Service, a
                 Deployment or a StatefulSet, the ports of a container of a Pod):
                 "Rediriger…" on each TCP port, or the address and "Arrêter" of its
                 running forward
    diagnostic.rs  "Diagnostic report": the preview and "Copier le rapport"
    assistant.rs the assistant panel: header, notice, empty states, the keyed
                 conversation (reads, answer blocks, cards, end notes), the composer
    assistant_settings.rs  the settings dialog of the assistant, the thread that
                 saves the key and the offer to keep it in memory
    why.rs       the shared "Why?" (its model and adapters in src/why_chain.rs): the
                 Why tab of the drawer (a Pod, an ExternalSecret, an Application or a
                 Certificate) and the issue pane
    why_deletion.rs  under the "Why?" of an object that is being deleted: its finalizers,
                 their commands and actions, and their lines in the popup
    why_scaling.rs  under the "Why?" of a scale-up: its road, the room on the Nodes, the
                 triggers of KEDA, the metrics, the quota
    picker.rs    the context picker (frame A7, the whole main panel; its logic in
                 src/picker.rs), "Open a kubeconfig file…", the files box of the
                 files opened in the app and "Forget"
    banner.rs    live mode: the one banner slot, access lines above a table
    dialogs.rs   live mode: plugin approval, context switch confirmation
    icons.rs     inline SVG icons; icons/frame.rs, those of the sidebar and the top bar
assets/app.css   layout and components; colors, durations and shared sizes are kd-tokens
                 CSS variables, one-off sizes are px values
assets/fx/header.js  the script that draws the picture of the header, held in the binary
assets/overview.css  the Overview, appended to app.css (page.rs)
assets/lists.css     the lists: saved views, filter row, table, and the place of the detail and of
                     the issue pane; appended after it
assets/issues.css    the Issues screen: rows, healthy strip, events, pane; appended after it
assets/changes.css   the page of what changed: rows, line of time, gaps; appended after it
assets/access.css    the page of the access rights: tokens, answer, rows, folded lines; appended
                     after it
assets/talk.css      the page of who can talk to whom: ends, gates, rules; appended after it
assets/sizing.css    the right-sizing page: answer, table, bars, unfolded row; appended after it
assets/deletion.css  the sections of the finalizers of an object that is being deleted; appended
                     after it
assets/scaling.css   the road of a scale-up and its sections; appended after it
assets/argo.css      the tabs "Resources" and "History" of an Application; appended after it
assets/rollouts.css  a Rollout and an ApplicationSet: steps, versions, analyses, generators;
                     appended after it
assets/upgrade.css   the page before an upgrade: versions, rows, checked lines; appended after it
assets/compare.css   the page "Compare": groups, sides, rows, unfolded lines; appended after it
assets/scans.css     the page "Scan results" and the tab "Scans" of a detail; appended after it
assets/clusters.css  the page "All my clusters": rows, the choice, its line in the picker; appended after it
assets/assistant.css the assistant panel and its settings dialog; appended after it
assets/frame.css     the window, the sidebar, the rail and the top bar; appended after it
assets/overlays.css  the palette, the dialogs, the menus, the sheet and the toasts;
                     appended after it
assets/incident.css  the dialog of the incident report and its button; appended last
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
   `keys::handle_key`, tested without a webview (`tests/app/keyboard.rs`).

Screens are switched by `UiState::screen` (`Screen::Issues`, `Screen::Overview`,
`Screen::Pods`, `Screen::ExternalSecrets`, `Screen::PortForwards`, `Screen::Kind`): the
sidebar (click, or Cmd+1 then j/k and Enter), Cmd+0 (the Issues screen), the G keys and
what the Overview opens set it, and `ui::screen()` picks the
page. Regions (`Region::Sidebar`, `Table`, `Chain`, `Detail`) follow Tab and Cmd+1 to
Cmd+4 by physical key (`KeyInput::digit` comes from `Code::DigitN`, so AZERTY works);
`UiState::available_regions()` lists the regions on screen (the issue pane of the
Issues screen as `Chain` when `UiState::pane_visible()`, the detail as `Detail`
when it is open; the table is not a region under a detail, `list_covered()`).

The window size is UI state (`UiState::window`, from the root `onresize`; `main` sets
the start size from `--window`). It decides where the issue pane lies
(`UiState::pane_docked()`, from `kd_tokens::layout::pane_docked`: docked beside the
issues from 1 280 px, over them below).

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
  à un admin"; "50 namespaces sur 83 (plafond)" with "Choisir…" (the popover of the
  namespace token: the namespaces picked are watched first); "non
  lisible : droits insuffisants".
- **Protected (L8).** Viewing writes nothing: the commands are the read-only kd-api
  commands, the connection answers and the protected actions (delete, edit, scale,
  restart, cordon, drain, trigger, suspend and exec, below), which the host confirms. "Copier la commande"
  selects the command text and copies it inside the webview (`execCommand('copy')`,
  only our own element ids go into the script: `ui::banner::copy_element_text`, shared
  with the YAML tab, the values part and "Copy chain").

Tests (`tests/app/live.rs`) drive a real `LiveHost` on the fixture kubeconfig of kd-shell
with a fake exec plugin written into a temp folder; every story stops before the first
API request, so no network is used: picker with the real contexts, approval refused
(the plugin never ran) and approved (its failure and output), device code then
"Annuler", expired credentials with the command. The RBAC limited view, the namespace
cap, a plugin timeout, a missing plugin and a cache of another identity need a server:
they render fixture statuses. The detail drawer, the logs and the protected actions are
also driven on a `LiveHost` over the in-process fake cluster of the kd-shell `testkit`
feature (`tests/app/detail_live.rs`, `tests/app/drawer_live.rs`, `tests/app/protected_live.rs`).

## ESO view

A list like the others (rules V1 to V9 of `docs/behaviour.md`), under the main bar
("External Secrets", the count, the saved views "All", "Failing", "Late"): the filter
row, then the ExternalSecrets table (the Pods table machinery, `TableKind`: virtualized
34 px rows, gravity first, `/` filter, j/k, frozen order and "R pour réordonner", status
wash under 20 changes/s, middle truncation), its "24 h" column one cell per hour
(`ui/eso_history.rs`). Selecting a row (click or j/k) sends `Select`, then
`RequestChain` for that ExternalSecret: its drawer shows the cause banner of that
chain, `w` the whole chain in its Why tab. The KPI row and the history band are
gone with the list redesign: the Overview keeps a lane of the syncs.

## Chain "Why?" (the Why tab of the detail)

The Why tab of the detail (`w` on a row of the Pods or External Secrets list, or
in the detail; `keys::request_why`), and the issue pane of the Issues screen. On the
External Secrets list the selection keeps asking for the chain of the ExternalSecret,
so its cause banner is ready. Showing a screen closes the detail; Escape goes back to the list.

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
without a track): it opens the drawer of that object over its list (below); the Why
tab of a drawer never offers to open its own object.
"Copy chain y" and, next to it, "Copier en JSON" are on
every chain shown: in the Why tab of the drawer, in the issue pane, and on a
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
presse-papiers" shows under the buttons (`DetailUi::copied`, `IssuesUi::copied`) until
the next navigation: another object, the drawer closed or another tab, another screen.
"Terminal s" (exec) is drawn when the focused node (the start without a cursor) is a
Pod: see "Protected actions". The proposed fixes with their `kubectl auth can-i` text
are not drawn; `tests/app/smoke.rs` checks that they are absent.

Keyboard: Cmd+4 or Tab reaches the drawer (Cmd+3 the issue pane); j/k and the arrows move the focus
(accent ring) through the nodes, then the "Autres pistes" header and its open rows
(`chain::focus_order`), Home/End; every move scrolls the new focus into view at the
nearest edge, with no animation (rule R3: Dioxus 0.7.10 drops the `block` option of
`scrollIntoView`, so `ui::scroll_chain_item_into_view` computes the offset from the
two rectangles, `chain::nearest_scroll_top`). Enter on the header opens or folds it;
on a node Enter is "Ouvrir", the drawer of that object (⌘[ comes back), `s` on a Pod
node of the issue pane opens a shell (exec), `y` is "Copy chain" in Markdown (the JSON
form has its button only), Escape closes the drawer and gives the focus back to the
list. Keys act only in the focused region: j/k in the chain never move the table. Each
screen keeps its own chain (`UiState::show_screen` swaps `chain` and `hidden_chain`):
the ESO view never shows the chain of a Pod opened with `w`, and the Pods screen never
shows the chain of a selected ExternalSecret. The drawer of the screen shown is closed
on a switch; `w` asks for the Pod's chain again, since the host keeps one chain at a
time.

Motion (durations from kd-tokens): every line of the trace (node, edge, group
header) has a key that starts with `chain::conclusion_key` (start, outcome, track rules
and nodes) and never holds its position. Dioxus 0.7 diffs only the keys of list items
(a `key` on a nested element is dropped without a warning), so this is what remounts
the trace on a new conclusion; a unit test checks it on a `VirtualDom`. The reveal, 60 ms
stagger (`animation-delay: calc(var(--dur-chain-stagger) * n)`) and 180 ms ease-out,
plays once per new conclusion and never on a live update of the same one; the panel
opens in 160 ms (a fade; the issue pane over the issues slides); the status wash is 600 ms and only
when the core says `highlight_changes` (under 20 changes/s), once per (row key,
change): `ui::WashTracker` forgets a row that leaves the rendered window, so a row
scrolled out and back does not wash again (rule R5); charts have no entry animation.
The kd-tokens reduce-motion rule zeroes every duration, the stagger included; it is a
`prefers-reduced-motion` media query, so it follows the OS setting while the app runs
(rule R4).

## Detail and logs

One layout for every kind, a page in the place of the list (`ui::detail`). Opening: a click on a row, Enter or `d` on the selected row, `l` on the
row of a Pod or of a workload (straight to the Logs tab), `w` (the Why tab), "Ouvrir le <kind>" or Enter on a
node of a chain, a link. Escape closes it and gives the focus back to the row.
`Command::OpenDetail` and `CloseDetail` carry the generation of the table shown; the
detail drawn is `HostData::detail` only when its key is the one opened.

- **Header**: the way back, the name (cut in its middle when it must be), the freshness
  badge when not live, the actions and "⋯"; under the name the facts: the status (Pod
  status with Ready and restarts, ExternalSecret state, store `Ready`, the badges of a
  generic row), the kind, the namespace (a button for the namespace of every list), then
  what the kind says of itself.
- **Tabs** (`DetailTab::for_object`: Why only while the object fails, and only on a
  Pod, an ExternalSecret, an Application or a Certificate; `DetailUi::tabs` keeps it
  while it is the tab shown): Résumé (phase and node, conditions, containers with
  their role, state, restarts, last termination and kubelet message; ExternalSecret
  store, target, refresh, keys requested; store provider; Secret key names with
  "Afficher les valeurs", ConfigMap key names, or "Noms des clés non lus"; then created, owner, labels and annotations of the allowlist),
  Événements (newest first, Warning in amber), Pourquoi (the chain content for
  the object: `select_tab` asks for its chain and keeps the list's to put back; the
  relations of a generic kind are in "Liés", never in a tab), YAML
  (read only, mono, keys lightly highlighted, "Éditer" and "Copier"; "Copier" copies
  the element of its own id `detail-yaml`; "Éditer" turns it into the editor of
  `src/edit.rs` and `src/ui/edit.rs`, below; a Secret with its `data` in base64 when the account may read it, else
  its metadata with the note "Metadata seulement : ce compte ne peut pas lire les valeurs
  de ce Secret (403)"; the code message on a failure; the text is dropped from
  `HostData` as soon as the tab is left, and the full YAML of a Secret also when the
  host hides its values for a change or the end of the session, then asked again),
  Logs (Pods and workloads).
- **Keys**: ←/→ move between tabs, `d` Résumé, `l` Logs, `w` Pourquoi (only while it
  is there), Escape back; in the Why tab the chain keys apply.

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
- A workload (Deployment, StatefulSet, DaemonSet, ReplicaSet, Job): one session, one
  stream per Pod in the host (20 at once at most, `kd_shell` `detail/workload_logs.rs`).
  `LogBuffer` places the lines by time (`merge_lines`), each line names its Pod
  (`logs::pod_label`), `LogBuffer::pods` says what is left out (`ui::logs_tab`
  `pod_notes`). One Pod in the Pod selector is a session on that Pod
  (`logs::log_object`).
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
  `dangerous_inner_html`); `tests/app/detail.rs` checks hostile lines. The CSP is unchanged.

Tests: `tests/app/detail.rs` (each tab, each log state, the window of 10 000 lines, the
search, the pill, escaping), `tests/app/detail_keys.rs` (Enter, `d`, `l`, Escape, tabs, j/k,
`/`, `n`, End, the chain's "Ouvrir"), unit tests in `logs`, `state`, `source` and
`ui::detail`.

Not done: when the ring drops
lines while the user is scrolled up, the view is not re-anchored (the lines under the
eye move up by the number dropped).

## Protected actions

Delete (`⌘⌫`), edit (`⌘E`), scale, restart, cordon or uncordon, drain, trigger,
suspend or resume, and exec (`s`, like k9s) are the only actions that act on the
cluster. The assistant only opens the existing dialogs: its delete card sends
`protected::delete_request` and its port-forward card `port_forward::request`, the
same requests as the action bar and the palette, and the confirmation is the usual one; no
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
  the generic detail of the Secrets table; never a list or a menu): one button in its heading,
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
- **Exec.** `s` on a Pod row, in the drawer of a Pod ("Shell s" on its action bar) or
  on a Pod node of the chain ("Terminal s"): the drawer of the Pod opens, then the
  container
  chooser on the default container of the detail (the first not ready), then the
  popup. "Ouvrir le shell" sends `OpenShell`: the shell opens in the panel at the bottom
  (T1 to T6 of `docs/behaviour.md`, `tests/app/pod_shell.rs`), and the text of a terminal goes
  through `PodShells`, never through a command, an event or a frame. "Dans mon terminal"
  sends the usual confirmation. "Conteneur de debug…" (`d` in the chooser, or the button of a
  shell that found no program) asks for `KubectlDebug`; when the host answers with
  `ExecFacts.debug`, the popup has the forms of `debug_shell::Stage` and its button sends
  `OpenDebugShell` (T7 to T12, `src/debug_shell.rs`, `tests/app/debug_shell.rs`). Its answers: a toast ("Shell ouvert dans Terminal",
  "Commande copiée"), or the exec banner in the banner slot (no terminal: the command to copy; kubectl not
  found: the command and how the PATH was read; the script failed).
- **Delete.** "Supprimer…" last of the buttons of the action bar of the drawer (the
  trash icon and the label in critical text, `⌘⌫` on its keycap; every listed kind,
  never an owner), last of the items of the menu of a row and of the object actions of
  the palette, and `⌘⌫` (Ctrl+⌫ outside macOS) on the object of the drawer when it has
  the focus, or the selected row of a list (not on Problems or the overview, not in a
  text field, not while a dialog or a menu is open;
  `keys::action_target`). It only asks: the host resolves the kind and the uid, then
  sends the popup (a uid the app does not hold yet is a toast with "Ouvrez son détail,
  puis réessayez" on its own line, and disables nothing). The same confirmation popup, with "Supprimer Pod api-0", a UID row
  (no Namespace row for a cluster-scoped object), and a red box of what deleting it
  does (fixed slots, not a list: everything a Namespace holds, every object of a
  CustomResourceDefinition, the controller that probably recreates it, its dependents,
  then always "Une suppression ne s'annule pas"), and the red "Supprimer"
  (`.btn.danger`). Once sent it cannot be cancelled: "Suppression de … en cours…",
  Annuler is disabled and Escape is held until the answer
  (`protected::cancel_commands`). The answers: the toast "Suppression demandée : Pod
  api-0" (an open drawer of that object closes, the focus back on its row), a toast for a 404,
  else the exec banner with "Réponse du cluster : …" and, for a 403, the
  `kubectl auth can-i delete` command to copy.
- **Edit.** "Éditer" before "Supprimer…" on the action bar (the pencil icon, `⌘E` on
  its keycap; every listed kind), in the menu of a row and the palette, `⌘E` (Ctrl+E
  outside macOS) as `⌘⌫` targets, and the button of the YAML tab: the drawer opens on
  its YAML tab in edit mode (`edit::start`). The editor (`src/edit.rs` plain,
  `src/ui/edit.rs` drawn) starts from the YAML read (`edit::reconcile`, from
  `protected::after_change`): "Édition", "Annuler" and "Vérifier…", then a `textarea`
  in the well with a gutter of line numbers (one `aria-hidden` text node), no wrap, no
  spell check, as tall as its lines. `DetailUi::typing` makes it a text field
  (`keys::in_text_field`): its keys type, Escape gives the focus back to the drawer.
  "Vérifier…" sends `ReviewEdit` once (a draft equal to the read says `edit.no_change`
  and sends nothing) and is "Vérification…" until the next answer of the host
  (`ProtectedData::answers`). A refusal (`EditRejected`, `EditFailed`) shows over the
  field with the draft kept: the message, the action, the causes, the `kubectl auth
  can-i patch` command with "Copier la commande", "Recharger" (`Effect::ReloadYaml`: the
  YAML is read again, the draft replaced) after a 409 or a lost read. The popup has
  "Modifier Secret api-token", UID and "Version de l'objet" rows, then "Changements":
  each path with its value before and after, "valeur masquée" for a value of a Secret
  (`EditChange::masked`, whatever the host sent), "+n autres changements", and
  "Appliquer" (`.btn.primary`); once sent it cannot be cancelled ("Modification de …
  en cours…"). `EditApplied` is the toast "Modification appliquée : Secret …", the
  editor closes and the YAML is read again. A change that would leave a changed draft
  (another object, another tab, the drawer closed; `View::update` and `key_down` call
  `edit::hold_leave`) waits for "Abandonner les modifications ?" (`live::Modal::LeaveEdit`,
  "Continuer l'édition" focused, Escape keeps the draft); a context switch asks in its
  own confirmation and drops the draft (`edit::drop_for_switch`). The held change keeps
  the palette, the sheet and the menus it closed closed, so "Continuer l'édition" goes
  back to the plain editor. When the YAML read goes (a Secret that changed while its
  values were shown, the end of the connection), a changed draft stays with
  `edit.conflict` (the Secret changed) or `edit.not_read` and "Recharger"
  (`EditUi::stale`). An answer that no editor takes (its editor went, or another
  object) is the banner of a failed write (`ProtectedData::edit_not_shown`; a 404 is a
  toast). An editor dropped by force cancels its check and gives the focus back to the
  drawer (`edit::Reconciled`). A created Job never replaces a CronJob whose YAML is
  being edited (`protected::open_triggered_job`). The draft is an `EditDraft` (its
  `Debug` shows its length only) and goes nowhere but `ReviewEdit`.
- **Scale and restart.** "Mettre à l'échelle…" (a Deployment, StatefulSet or
  ReplicaSet) and "Redémarrer…" (a Deployment, StatefulSet or DaemonSet) come before
  "Éditer" on the action bar, in the menu of a row and in the palette
  (`actions::of`, gated by `protected::write_block`); no key. "Redémarrer…" sends
  `protected::restart_request`. "Mettre à l'échelle…" opens the scale dialog
  (`protected::open_scale`; from the palette, over the drawer of the object): one
  "Réplicas" field prefilled by `protected::after_change` with the count the app holds
  (`held_replicas`: the summary of the detail, else `Desired` or the total of `Ready`
  of its row) until the user types, "Actuellement : 3 · Un nombre de 0 à 1000",
  "Annuler" and "Continuer…" (disabled while `parse_replicas` refuses the field). Enter
  (`ProtectedKey::Submit`) or "Continuer…" sends `RequestProtectedAction` with the
  count and closes it; Escape closes it; nothing reaches the cluster before the popup.
  The popup has "Mettre à l'échelle Deployment api" (or "Redémarrer …"), a UID row,
  for a scale "Réplicas 3 → 5" and the notes of the host (`WriteFacts::notes`: an HPA,
  Argo CD) in a warning well, for a restart the line on its rollout, then the primary
  button; once sent it cannot be cancelled. `WriteApplied` is a toast ("Mise à
  l'échelle demandée : Deployment api à 5", "Redémarrage demandé : …"); `WriteFailed`
  a toast for a 404, else the exec banner with the server's message and causes and,
  for a 403, the `kubectl auth can-i patch` command.
- **Cordon, drain, trigger and suspend.** A Node has "Cordonner…" or "Décordonner…"
  then "Drainer…"; a CronJob "Déclencher…" then "Suspendre…" or "Reprendre…"
  (`actions::of_in`). The one of each pair comes from the state the app holds
  (`actions::state_of`: the summary of the detail, else the `Status` or `Suspend` cell
  of the row; unknown is schedulable and running), the same on the action bar
  (`actions::of_held`), in the menu of a row (`row_menu::gated`, the row's state) and
  in the palette (`RowSources::state`, `RowAction::Ask`). They come before "Éditer",
  have no key, and only ask the host (`protected::cordon_request`, `drain_request` with
  the language of the UI, `trigger_request`, `suspend_request`). The cordon, suspend and
  trigger are gated by `protected::write_block`, the drain by
  `protected::drain_block` (no connection needed, like the shell). The popup names the
  object and what the action does (a plain well), the Job of a trigger ("Nouveau
  Job"), the Argo CD note of a suspend, the command of a drain ("Commande", the danger
  button). `WriteApplied` is a toast ("Cordonné : Node worker-1", "Job … créé depuis
  CronJob backup"); after a trigger, the new Job opens over the list of the Jobs when the
  drawer still shows its CronJob (`protected::open_triggered_job`, at the next wake-up),
  unless its YAML is being edited. A drain answers with the
  exec events: `ExecLaunched` of a Node is "Drainage ouvert dans Terminal".
- **Disabled.** While the identity is not confirmed, and offline for any action but
  the shell and the drain, every button is drawn disabled with the reason; `s`, `⌘E` and `⌘⌫` say the
  reason in a toast. A refusal
  of the host disables that action with its reason until the detail changes.
- **Port-forward.** "Redirection de port…" (`⇧F`, a button of the action bar before
  "Éditer", a palette row) on a Pod, Service, Deployment or StatefulSet, and
  "Rediriger…" on each declared TCP port of the detail (`ui::ports`: the "Ports"
  section of a Service, a Deployment or a StatefulSet, the ports of a container of a
  Pod), which proposes that remote port; a port whose forward runs shows its address
  (a link once Active) and "Arrêter" instead, and a UDP or SCTP port has no button. It writes nothing to the
  cluster, so it is not a protected action; it opens access from this machine to
  something in the cluster, so it is still confirmed: the context, namespace, object and
  identity, the remote port (the declared TCP ports as chips) and the local port (on
  127.0.0.1, from 1024), what it reaches, then "Annuler" (Escape) and "Démarrer"
  (enabled once both ports parse; Enter in a field does nothing). Same scrim and inert
  window as the protected popup; the remote port field takes the focus; the language
  button stays usable. It is disabled like a delete (identity, then offline); kubectl
  missing is a banner, any other refusal a toast, a refused Start the verdict line of
  the dialog. The forwards are listed on the "Redirections de port" page (the last
  entry of the Network section, `Screen::PortForwards`, `ui/port_forward.rs`): one row
  each, with its local URL, its object and port, its state and "Arrêter" (or remove
  once it ended); Enter or a click unfolds the row. A forward that was lost reconnects by
  itself (the host decides, rule L8): the sync sign in place of its dot, "Reconnecting"
  and since when, and why, on the page and in the ports of a detail. A context switch stops them with a
  toast, quit kills them (`kd_shell::live::stop_all_port_forwards`).

Tests: `tests/app/protected.rs` (the popup and its buttons, "Annuler" focused, Enter on the
focused button only and Enter right after `⌘⌫` that cancels, Escape, Tab and Shift+Tab,
the 500 ms guard and the single send, chooser, `s` and
Escape on the reducer, toasts and banners, the unconfirmed identity, the delete popup
and its consequences, `⌘⌫` that only asks, a sent delete that cannot be cancelled),
`tests/app/edit.rs` (the editor and its line numbers, a refusal in the editor, the popup
of an edit with a masked Secret value, the disabled reason, "Abandonner les
modifications ?", `⌘E`) and `tests/app/protected_live.rs` over the kd-shell testkit (exec
through the chooser and the popup to the injected `NoTerminal` launcher, with a fake
`kubectl` on the PATH that never runs; "Afficher les valeurs" through one GET to every
value, and a 403 to the `kubectl auth can-i` command; an edit of the S1 Secret: no
write while typing, one dry-run `PATCH` on "Vérifier…" and one `PATCH` on "Appliquer",
each with its exact query, content type and body, its value masked in the popup). `tests/app/secret_values.rs` covers the values part on fixtures (one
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
- Styles and fonts are strict: `style-src kd:` and `font-src kd:`. The page has no inline
  `<style>` and no `style` attribute; Dioxus sets style properties through the CSSOM
  (`style.setProperty`), which CSP does not restrict. The stylesheet (`@font-face` rules,
  `kd_tokens::css_root`, `kd_tokens::room::css_room` and the files of `assets/`) is served
  by `page::AssetServer` on `kd://app/`, which only serves the stylesheet and the font
  files of the font plan, by exact file name.
- WebView2 (Windows) loads no custom scheme: wry answers `kd://localhost/` there as
  `http://kd.localhost/` before any network, and the page as `http://dioxus.index.html/`. The
  policy names that one origin in the place of `kd:`, and nothing else differs.

So the protection against injected markup rests on: no `dangerous_inner_html` anywhere,
every cluster string rendered as text (Dioxus escapes it; `tests/app/smoke.rs` runs the
`<img onerror>`, `</script>`, attribute-breaking and bidi corpus on every Pod field and
every picker field), C0/C1 controls and bidi overrides removed at display, no
navigation (Dioxus opens `http(s)` links in the system browser and our navigation
handler refuses every other URL), no context menu, so no devtools or reload. The charts
are SVG elements and HTML boxes built in Rust (`ui/overview`, `ui/charts.rs`): no chart
data ever goes through JavaScript. `tests/app/smoke.rs`
also runs the injection corpus on the chain (raw messages, names, key parameters,
sibling statuses) and on the ExternalSecrets rows.

### What the script of the header may receive

Nothing of the cluster (O10 of `docs/behaviour.md`). The app has one script of its own,
`assets/fx/header.js`, held in the binary. It loads from the page's own origin
(`dioxus://index.html/fx/header.js`, an asset handler) once its layer is there, so the policy
above did not change. A tighter policy has to keep that address in `script-src`. The handler
answers that one path without a query, and a 404 to all the rest: it never reads a file
(`fx::answer`).

The script reads two attributes the app writes, `data-shown` on `#header-fx` and `data-light`
on `.app`, the size of its layer, the place of the pointer over it and the "Reduce motion"
setting. It sends nothing back, reaches no address, keeps nothing, and makes no code or markup
(`the_script_makes_no_code_or_markup_and_talks_to_nobody`).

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
