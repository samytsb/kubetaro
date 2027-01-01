# Behaviour rules

These rules fix how the app behaves where the screens alone do not say it. Code comments
and tests cite them by id: R1 to R9 for the chain, the tables and the flags, L1 to L8
for the live mode, P1 to P6 for the first launch, the context picker and the kubeconfig
files opened in the app, K1 to K6 for the keyboard, V1 to V10 for the lists, their saved
views, their tokens, the detail, their search, their columns, the menu of a row and the checked rows, D1 to D8 for the detail and its logs, I1 to I8 for the
Issues screen, J1 to J7 for what changed, O1 to O10 for the overview, its header and the
frame, M1 to M25 for the CPU and memory used and asked for and for how full the volumes are, H1 to H9 for the Helm releases, T1 to T12 for
the shells, F1 to F9 for the files of a container, W1 to W7 for the way of a request (the
"Pourquoi ?" of a Service, an Ingress and an HTTPRoute), B1 to B9 for an object that does not
go away, A1 to A9 for a workload that does not scale, Q1 to Q8 for the access rights, E1 to E12 for who can talk to whom, G1 to
G7 for what an Argo CD Application deploys and deployed, G8 to G15 for the Rollouts of Argo
Rollouts and the ApplicationSets, U1 to U9 for the page before an
upgrade, S1 to S10 for the page that compares two sides, X1 to X10 for what the scanners and the
policy engines found, X11 to X20 for the rules of the cluster, Z1 to Z12 for the page of all the
clusters, C1 to C6 for the cluster assistant, N1 for the newer versions of the app, Y1 to Y9 for the
incident report. A change to a rule is written here first.

The UI speaks English by default, and French, Spanish, German or Brazilian Portuguese
from the language button of the sidebar foot or `--lang` (R7); the labels quoted here
are the strings of the French locale of `kd-catalog`, the one the tests pin. The look of
every screen is in [DESIGN.md](../DESIGN.md). Triage, in
[design/triage/](design/triage/), is the look before it: it still describes the parts of a
screen where DESIGN.md says nothing (Aurore, in [design/aurore/](design/aurore/), is
history).

## R1 to R9: chain, tables and flags

**R1. Raw message box.** Only the cause of a chain draws its raw message in a mono box
(R9); the raw message of any other node shows in the tooltip of that node on hover,
and on the node the user moved the keyboard cursor to (j/k, the arrows, a click) while
its pane has the focus (its head line, then the message, styled like the box); the
default cursor (the start, before any move) shows no tooltip on its own, so that
focusing a pane never covers the lines above the start. Every raw message is in the
copied chain. The box wraps at its width and breaks inside long tokens (ARNs,
paths), so that no line overflows. It holds 6 lines at most: the head line, cut with an
ellipsis, and up to 5 lines of message. A clamped box ends with an ellipsis, and its
full message shows in a tooltip on hover, drawn like the other tooltips of the app
(never a native `title` attribute, neither on a box nor on a node). The tooltip of a
box shows the message only, since the head line is already drawn. The head line is the
condition reason when the core knows it (`SecretSyncedError`, `InvalidProviderConfig`,
`CreateContainerConfigError`), otherwise the node state, followed by " · HH:MM" when the
message is dated. Both come from `Catalog::raw_box_head` for a chain of the core; an
adapter (R9) heads a message with the state of its node.

**R2. "Autres pistes (n)".** The other tracks are folded by default. Unfolded, each one
is a compact row, in track order: a severity dot (red for an error track, amber for a
warning track), the rule sentence from the catalog, the kind of the cause node in the UI
font (small, tertiary) and its `ns/name` in mono, and the tag "piste probable" when the
track is only probable. The header and the rows are part of the keyboard order of the
panel (R3); Enter on a row does nothing.

**R3. Keyboard focus in the chain** (the Why tab of the detail drawer and the pane of
the Issues screen, every adapter of R9). The keyboard order is the nodes and group headers of
the trace, from the cause to the start, each once, then "Autres pistes (n)" and,
unfolded, its rows. j or ↓ and k or ↑ step through it, Home and End jump to its ends.
The focused item is always scrolled into view, to the nearest edge (no scroll when it is
already visible), without animation under "Reduce motion"; this holds for every one of
these keys, even at an end, and when the chain is entered from the keyboard (Tab, ⌘3
for the issue pane, ⌘4 for the detail on its Why tab).
In a chain drawn from left to right (R9), ← and → go to the first stop of the step beside;
past its two ends, from "Autres pistes" and on a rail they go to the tab beside, as
everywhere in a detail (D3).
Enter on a group header folds or unfolds it, as on "Autres pistes". Folding a group
while the cursor is on one of its hidden members moves the cursor to the header. A click
on a group header moves the cursor there too. Enter on a node of a chain of the core
opens that node; on an Argo CD or cert-manager "Why?" it is "Ouvrir <kind> ↵" (the
cause), whatever the node; it never opens the detail already shown. The cursor of an
adapter follows its object (a node's id comes from its kind and name): a live update
that adds or reorders a resource leaves it where it was.

**R4. Reduce motion.** The app follows the OS setting while it runs, through the
`prefers-reduced-motion` media query. The header of the Overview follows it live too (O8):
one still picture, no entrance, and nothing under the pointer. The mode (O7) then changes
without a fade.

**R5. Status wash.** The wash of a row whose status changed plays once per row and
change: a row scrolled out of view and back does not play it again.

**R6. Catalog strings.** These strings are drawn from kd-catalog, never assembled in the
UI: the header of the "Why?" (R9: "Critique" or "À surveiller", "depuis HH:MM", the cause
as a sentence, "Cause racine" or "Cause probable", "Concernés" and its count); "n
masqués" on a folded sibling group; the tags "Cause racine", "Cause probable", "piste
probable", "Départ" and "Départ · +2 Pods"; the chain title with the object name in mono
(while a chain is computed, without a cause, and as the title of the copied chain), and
the title "Ce Pod est Ready, avec un avertissement" of a Pod that is Ready with a
warning (the copied chain); the primary button "Ouvrir le <kind> ↵" for the cause
(elided before a vowel, "Ouvrir l'ExternalSecret"; "Ouvrir" alone without a track); the
column headers and the footer of the context picker. The chain has no lede and no
verdict line: what they said is in the eyebrow, the tags and the states. The lists and the detail have no key-hint row
(Triage): their keys are on their buttons and in the shortcuts sheet.

**R7. Command-line flags.** Every launch is live: it applies the launch rule (L1,
P1). Besides the kd-shell flags of L1, the app takes five options: `--window` (or
`--size`), `--window-bounds x,y,w,h` (pins the window position and size),
`--open-picker`, `--lang` and `--help`. Any other flag is refused (exit code 2, an
English message on stderr). `--lang en|fr|es|de|pt` (a region form such as `fr-FR`
too; anything else is refused) is the language of the run and is not saved; without it
the app opens in the language last picked in the app, else in English.
`--window-bounds` takes whole points only (`80,60,1440,900`); a fraction is refused.

**R8. Frozen-order pill.** The pill "n mises à jour · R pour réordonner" shows only
while the order is frozen and at least one update is pending: "0 mise à jour" is never
drawn.

**R9. One "Why?" for every object.** The Why tab of the detail drawer (`w`) and the
pane of the Issues screen draw one component (`ui::why`) from one model
(`why_chain`), filled by one of six adapters, whatever the object:
- the chain of the core (a Pod, an ExternalSecret): its main track, sibling groups that
  unfold, "Autres pistes (n)" (R2), the live indicator, "Conclusion mise à jour à
  HH:MM", the absent and unreadable nodes, the reveal once per conclusion. A Pod that
  fails for a cause no rule knows sends to the message only when there is one (the one of
  its status when it was evicted, else the one of the kubelet); without one, its sentence
  names the state ("le conteneur api s'est arrêté (OOMKilled, code 137)"). Its state is the
  Status its list shows ("CrashLoopBackOff", "Error"), in red. A Pod that runs without being
  ready is "Pas Ready", and only needs attention, as in "Problèmes" (I3). One that runs again
  between two crashes is still in its crash loop there, and here: "CrashLoopBackOff", in red,
  with how its last run ended;
- an Argo CD Application, from its detail: the Application at the bottom (its sync and
  health, "n ressources gérées…"), above it each managed resource that is not synced or
  not healthy (3 at most, worst first, then a folded "+n autres ressources en écart"),
  and the last sync ("Synchro" and its revision) when it failed, when it runs
  (`Running`, neutral: its message, "waiting for completion of hook …", is its
  sentence) or when a `SyncError` / `ComparisonError` condition says so (red: every
  `…Error` is critical): its raw message holds the message of the operation and of
  those conditions, its head line and its sentence when it ended. The cause is the
  most specific red node that carries a message (a resource, the sync, then an `…Error`
  condition); else, unless a sync runs (what it waits on is no cause yet: no root
  cause, the headline "… se synchronise"), a failing resource or sync with a message,
  any failing resource or sync, a condition, the Application. A condition is a node
  ("Condition", its type) only when it is the cause; otherwise it is a line under the
  chain ("Argo CD signale aussi …: message"), so that it never cuts the "gère" and
  "dernière synchro" edges. The cause says what it is, never the headline again ("Argo
  CD ne peut pas comparer l'application à sa source"). The Application's sentence says
  its state ("n ressources gérées…", "Toutes les ressources gérées sont synchronisées et
  saines" only when it is `Synced` and `Healthy`, its own state otherwise). Edges:
  "gère", "applique", "dernière synchro", "signale". A synced and healthy Application
  with no condition and no sync running has no chain: one quiet line. "D'où elle
  vient" stays under it, with the last operation (its phase, when it ended, and its
  message when no node carries it);
- a cert-manager Certificate, from its detail and its issuance chain: the Certificate at
  the bottom (Prêt / Pas prêt / "Prêt · inconnu", "Expire dans …" or "Renouvellement
  attendu depuis …", "n échecs d'émission d'affilée · dernier à HH:MM"), above it the
  CertificateRequest ("n demandes plus anciennes" in its sentence), the ACME Order and
  the Challenges (worst first, a folded "+n"; a step that is not fine says the first
  sentence of its reason). The cause is the deepest red step with a message, else the
  deepest red step, else, while the issuance fails (failed issuances in a row, or the
  one under way failed or leaves it not ready), the deepest step that is not fine and
  carries a message (a Challenge pending on "wrong status code '404'", turned amber; a
  CertificateRequest "Failed to sign…"); with none of them, the Certificate when its
  issuance fails (its `Issuing` message in the box), when it is not ready, when it
  expires within 30 days or when its renewal time has passed (no box). The header says how
  bad the Certificate is: "Critique" when it is not ready (its `Ready` unknown or absent too) or
  expired (I3), also over a step that only waits, in amber. The steps under a step cause are
  left out, except a step that was not read or that is not fine and says why (and the steps
  between it and the cause): they stay above it. When the
  Certificate is its own cause it is the only node of the chain; the steps of its
  issuance under way (read or not, each with its state, its sentence and its message)
  are a second trace under it, "Émission en cours", with the `Issuing` line of a
  renewal that runs. Its headline says it expired before anything else, then that it
  can't be issued, that it isn't ready, that its renewal is overdue (far from expiry)
  or when it expires. Its expiry and renewal come from its row, else from its summary
  (a detail opened over another list). A table of the chain that could not be read
  (403, a failure, not served, still read) is a dashed node, never the cause; the
  `kubectl auth can-i` command of a 403, with its context, is its raw message. A
  Certificate ready, far from its expiry and whose renewal is not overdue has one quiet
  line. Its key/value block holds the issuer, the Secret, the common name, the DNS names,
  the validity, the renewal and the revision;
- the way of a request, for a Service, an Ingress and an HTTPRoute: rules W1 to W7;
- what keeps an object that is being deleted, whatever its kind: rules B1 to B9;
- the road of a scale-up, for an autoscaler, an object of KEDA, a workload they drive and a Pod
  that waits for room: rules A1 to A9.

The cause comes first and the start last. A step is what stands between two named edges:
one object, or siblings (the resources of an Application, a group and its members). In the
Why tab of a detail, a chain of four steps at most stands from left to right, one column
per step, with the name of each edge on the hairline between them; a group unfolds inside
its column, the edge of its members said once. A longer chain, a page under 900 px and the
pane of the Issues screen keep one vertical rail. In both, each step has its number in a
disc: the cause filled red (a warning cause is ringed amber), a failing link ringed in its
tone, the start ringed in `--text-2`, a probable or absent node dashed; siblings have
small discs without a number, and a chain of one step has none. The state of a node is capitalized, each
of its parts in its own tone ("Synced" in `--text-2`, "Degraded" red); a fine state is
never red: the "1/1 Pods prêts" of a cause keeps its own tone. The cause of a chain of
the core says its own state as its sentence (its
rule sentence is the headline), or nothing when that would repeat the headline or the
state. The header: the severity and "depuis
HH:MM" when known, the cause as a sentence (for a chain of the core, the sentence of the
cause banner), the root cause object in mono and how many objects are under it. The
actions are one row: "Ouvrir <kind> ↵" (not in the Why tab of the object it would
open, and not for a cause that does not exist, which Enter and a double click do not open
either; without its ↵ on a quiet "Why?", where no node takes the cursor), "Copier la
chaîne y" and "⋯" with "Copier en JSON" (a chain of the core) and
"Ouvrir un shell s" on the Pod `s` opens from the same place (in the issue pane, the
focused node when it is a Pod, the start without a node focused, none on a node that is
not a Pod and none on an adapter; in the Why tab, the Pod of the drawer): the exec flow of
every entry (its detail, the container chooser, the plugin approval, the confirmation
popup),
disabled with the same reason, given as its tooltip and its accessible description. The menu holds the window keys while it is open (Enter is for
its focused item, never "Ouvrir"), Escape closes it first, and it closes when the focus
leaves its region or a press lands elsewhere in the detail (as the "⋯" of D1). `y` copies the chain as Markdown with one writer (`kd_catalog::write_markdown`) over
the copy of the model: the chain of the core copies byte for byte as before; an adapter
copies its headline, its eyebrow, every node (the folded ones too) with its raw message
in a fenced block, its edges, its notes and its facts; a quiet one copies one line that
names its object ("`payments-api` est synchronisée et saine"). Cluster text is cleaned
of control and bidi characters, escaped outside code and fenced in a block longer than
its backticks; in the copy of an adapter, every cluster value that is not a plain word
(ASCII letters and digits) is in code, so that a paste never turns a URL, an email, a
`@mention` or an emoji code into a live one. A Secret is never more than its name and
its key names. `y` copies a quiet "Why?" too. Drawing the
component, moving through it, unfolding a group, copying it or switching the tabs sends
nothing: the chain of a Pod or an ExternalSecret is asked for only by `w`, Enter, a
click on the Why tab, "Voir la chaîne" or "Copier la chaîne" (D3); the detail of an Application or a
Certificate only by opening its detail (or the palette's "Pourquoi ça échoue ?") and by
a click on its row (which opens its drawer), or j/k once the selection rests while
its drawer is open (V5); never by `w` in their table (`w` on an issue of the Issues screen asks for it, I7). On an
adapter, "Ouvrir <kind> ↵" and Enter open the cause (one `OpenDetail`); a double click
on one of its nodes opens nothing. The app holds one detail: when a detail opened over
the "Why?" of an Application or a Certificate (its cause) closes and that "Why?" is on
screen again, it asks for the detail of its object again (one `OpenDetail`); closing
the detail of the object itself, closing a detail when the "Why?" is no longer shown
(another row selected since), or leaving the view, asks for nothing. The Why dot of an Application or a
Certificate is lit when its "Why?" has a cause.

## L1 to L8: live mode

**L1. Start.** `main` calls `kd_shell::cli::early_startup` first. It answers
`--print-env` (the login shell runs the app with it to read the environment of exec
plugins; the shell gets `KUBETARO_RESOLVING_ENV=1`, so rc files can skip slow parts) and
reads `--kubeconfig <file>` (repeatable), `--context <name>` and `--log-level`; the
other flags go to the parser of the UI (R7). `main` then builds
`LiveConfig::from_process`, the only place that reads `HOME`, `KUBECONFIG`, `SHELL` and
the `XDG_*` folders, with the one that finds the downloads folder (D8). It chooses the app folders first, after moving the folders of the
old name `k8s-desktop` to `kubetaro` (`crates/shell/src/migration.rs`). When the rename fails, the
old folders serve this run. While an older build holds the old lock, nothing moves and
the app stops at the instance lock below (`store.locked`, on stderr). `main` then starts
the file logs in the app logs folder at `--log-level` (the app runs on without them) and
logs what the move did, reads `preferences.toml` in the same app folders, and applies
the launch rule (P1): the live host on the context it gives, else the context picker
with nothing started (P2). The instance lock is taken after that, in the data folder
chosen.

**L2. Context picker.** The picker itself is P3. Choosing the context that is open, or
a greyed one (an auth the app does not support), only closes the picker (with no
context open it stays). Choosing another one starts a new live host on it with the same
configuration: exactly the host of a launch with `--context <name>`, which saves it as
the last context before its start returns (P1). When a dialog (plugin approval, the popup or
the form of an action, a port-forward; the picker covers it, L3) or the
chain of an object is on screen (the Why tab of a drawer), while a group action, a creation
or a shell (T6) runs, or while the editor of "Créer depuis un YAML…" holds a text
(L8, the dialog then says what is lost), a confirmation comes first:
the context name and server in mono, its auth type and when it was last opened as in
the picker, "Ouvrir" (Enter) and "Annuler" (Escape). The new host starts before the old
one stops (which kills its plugin); if it cannot start, the old one is kept (or, before
a first pick, the picker) and the sidebar foot says why. The new context opens on
"Vue d'ensemble", the landing view, as at launch; the drawer and its chain, the
dialogs and what is pointed at or pinned on the Overview (O4) start
over (the mode, O7, and the fold of the sidebar, O9,
stay); the filter texts and the saved views of the Pods and
External Secrets lists are sent again to the new host (a generic table opens its kind
again on "All"), with the namespaces picked the last time this context was open (V3;
every namespace when none were). A context of the command
palette (K2) is picked the same way.

**L3. Sidebar foot and top bar.** The foot of the sidebar shows the connection state,
with the plugin, the URL or the code: "Lecture du kubeconfig de <ctx>…", "Connexion à
<ctx>… (<plugin>)", "Hors ligne · échec de connexion à <ctx>", and, once connected,
"Connecté" (the context is the one of the context switcher, at the top of the sidebar).
A sync icon shows while the host starts, connects or waits for an interactive login, a
green dot once connected, a red dot after a failure. "Annuler" follows the state,
on the line under it, whenever it can be cancelled; during the plugin approval it is a
refusal. Once connected, the identity follows on the line under "Connecté": the
confirmed user in mono (an AWS ARN shows its resource, `role/platform-oncall`, the
whole ARN in the tooltip); "identité non confirmée", followed by "(SelfSubjectReview
indisponible)" when the API does not serve `SelfSubjectReview`; or, for a cache that
belonged to another identity, the whole sentence of L6 ("Cache d'une autre identité
masqué · données affichées : celles de <user>"), in mono. A line too long for the foot
ends with an ellipsis and shows in full in its tooltip; "Annuler" never shrinks. In the
folded sidebar the foot is the assistant icon, the mark of the state (the dot or the sync
icon, the whole sentence and the identity in its tooltip), the language button and "⋯".
It never hides a question: while a login waits, a plugin approval is asked or the
connection can be cancelled, an "Annuler" icon button stands under the mark (O9).
The last notice of the host stands over the foot. A watch the server ends because it is too
old (410) gives none: that is its normal course, and the list is read again at once. The notice
of a watch goes for good once its list is live again, the one of a clock jump once every list is.
New credentials do not end the connection: while they are renewed, what was read stays (the
values of a Secret too), what is asked waits for them, and a group or a creation that runs sends
nothing, then goes on. When they cannot be renewed, the connection is lost. Once they are, the
app asks the cluster whose they are before it says "Connecté" again. Those of another user start
the connection over: the lists, the open detail with its YAML and its logs, and the open page are
read again as that user, and nothing the first one read stays on the screen: not the answer of a
page, nor a popup that waits for one. The foot says it as for a cache that belonged to another
identity.
A network that goes away does not end the connection either: the app is offline once none of its
watches reaches the cluster, each one having failed twice in a row, and it says "Hors ligne · cache
local" here and in the pill, and the diagnostic report, "Tous mes clusters" and the assistant say
offline too. What it holds stays on the screen, and the actions that need the
cluster are off with their reason (L8). The open detail and the open page keep what they read, with
its "lu à HH:MM", and a refresh waits for the network ("Actualiser" is dimmed with the reason,
L8): they are read again once it is back. What
nobody has read yet is asked for, so that the app says why it is empty, and is read again once the
network is back: a page that could read nothing says "Essayé à HH:MM" in the place of "Lu à", and its
copy "Essayé le". It is the same before the app says "Hors ligne", which can take a minute: a
reading that the network cuts leaves the answer on the screen, with its time, and is tried again
by itself, every 30 s, three times at most. When it is cut each time while the app is still
connected, what could be read of a page takes the place of what was there, with what misses. What
the cluster refuses (403) is said.
A failure without a code of its own is one of two. `watch.error`, "La surveillance des objets … a
échoué" and "Nouvelle tentative automatique", is only for a watch, or for a list that the app asks
for again by itself. `read.failed`, "Échec de la lecture" with the object and the HTTP status when
they are known, is for what is read once (a YAML, a log, the Events of an object, the history of a
release, a step of a "Pourquoi ?"): it promises no new try, and "Réessayer" or "Relire", where the
page has one, asks again. What is read or sent once and that the network cuts (`watch.unreachable`)
or that the API slows down (429) promises none either: the sentence of the code stands alone. A
change that could not be sent has the code of its action.
One watch that is lost, slow or refused (403) does not make the app offline. It is connected again
by itself at the first object, list or stream that comes, never because a watch starts or stops
(another namespace picked, a Pod opened).

The top bar (called the main bar in the Triage documents and in the code) lies above the
panel of every screen, without a ground of its own. On the left: the fold button of the
sidebar (O9), the title of the screen, its count, then the tabs of the list shown (V2) or
of the Issues screen (I1). On the right, first the chips, each only when it applies and in
this order: "watches périmées (n)" while some watches are possibly stale (the first one in
its tooltip), "n non décodés" while some objects could not be decoded, the progress of a
resync of the Pods list, and "TLS non vérifié" for a context that skips TLS verification.
Then one pill, the last thing on the right, with three parts: the mode button (O7); the
state, "live · HH:MM" with a green dot, or "Hors ligne · cache local" with a grey dot
while the host is not connected (the number of objects watched is in its tooltip), or
"État à HH:MM" while the Overview shows a past moment (O5); and "Protégé" with its lock,
on every screen (L8). In a narrow window the title, the tabs and the chips give way first
(an ellipsis, the whole text in the tooltip); the pill and "TLS non vérifié" are never cut.
Under 1 240 px, with the sidebar open and tabs in the bar, there is no room for words: the
stale watches are their dot alone, the sentence in its tooltip, and the resync is said by the
strip over the list only. Beside "Hors ligne · cache local" they are a dot in the rail too.

Over the scrim of a dialog four things stay at full contrast: the strip of the traffic
lights, the context switcher, the language button and the pill, so that you always read
which cluster is open and "Protégé". The switcher and the language button stay usable; the
pill is inert, like the rest of the main panel. The picker takes the place of the dialog while
it is open, and the rest of the sidebar stays inert; closed without another context, it gives
the dialog back.

"Redirections de port", the last entry of "Network" in the sidebar, opens the page of
the port-forwards of the context (L8); the entry shows the number running. The top
bar titles it with the number of forwards; without one, the page says how to start one
(`⇧F` on a Service, a Pod, a Deployment or a StatefulSet). While a forward reconnects, the
number of the entry is amber with the two arrows of a sync beside it, and its tooltip says
how many do. One row per forward, newest
first: a dot (Starting amber, Active green, Failed red, Stopped grey) or, while it
reconnects, the two arrows of a sync in amber, the full
`http://127.0.0.1:<port>` in mono, then "<Kind> <name> → <remote port>" and the state
word in English when it is not Active ("Reconnecting 42s": the time since it was lost, with
the last reason before it, or in the unfolded row); its button is "Arrêter" (a square) while it runs or reconnects
and "Retirer" (a cross) once it ended; the list reads changes out (`aria-live`; the time
that passes is not read). j/k
move the keyboard cursor over the rows. A click on the row, or Enter on it, unfolds it:
the state, the URL (selectable) and "Copier l'URL" (the copy icon), "Service
payments/api · port 80", for a failure or a reconnection its reason and "Sortie de kubectl"
(the last sanitized lines, opened on the last one), while it reconnects what the app does
("Nouvelle tentative automatique…"), after retries how long they lasted, then "Ouvrir dans
le navigateur" (only while
Active: the system browser opens `http://127.0.0.1:<port>`, the only link it builds)
and "Arrêter" while it runs or reconnects, or "Relancer…" (the same request again, the dialog
included) and "Retirer". Its first button takes the focus and Tab (⇧Tab) goes round its
buttons; every other key is held. Escape, Enter on the row, leaving the region
(⌘1…⌘4) or a dialog that shows folds it, and the focus goes back to its row; it is gone
with its row.

Under them, "Utilisées récemment" lists the port-forwards used before in this context (L8),
without those that have a row above; with none, the title is not there, and the sentence of
the empty page shows only when both lists are empty. A line: its pin (filled once pinned),
`127.0.0.1:<port>` in mono, "<Kind> <namespace>/<name> → <remote port>", "n'existe plus" when
the object is gone, then "Démarrer…" and "Retirer" (a cross). j/k go on from the rows above
into these lines and back; Enter on one is its "Démarrer…". The number in the top bar and in
the sidebar never counts them.

At the top of the sidebar foot, once a context is open, an "Assistant" entry with its
⌘J keycap: a click opens or closes the assistant panel (C1), and the entry is marked
while the panel is open. The "⋯" menu of the foot lists "Créer depuis un YAML…" (L8),
"Réglages de l'assistant…" (C2), "Historique Prometheus…" (M7) and "Rapport de
diagnostic…", then, where the system shows
notifications, the switch "Notifier les nouveaux problèmes" (I8), and the switch "Signaler les
nouvelles versions" (N1); it opens on the first, and ↑ ↓ move between them. Opening it closes
the context picker, as the language menu does. Over the connection,
the foot shows a newer version of the app once that switch is on (N1).

**L4. Plugin approval.** While an approval request is not answered, a dialog shows over
a scrim, centred over the main panel. The context switcher and the language button stay
usable above it, so that another context can be picked instead; the strip of the traffic
lights and the pill of the top bar stay readable above it (L3). The
dialog names the plugin and the context, shows the program and the kubeconfig file that
defines it (paths in mono) and a note that the arguments and the environment are part of
the approval, then "Ne pas lancer" (Escape) and "Approuver et se connecter" (primary, a
click only: Enter does nothing, so a plugin never runs on a stray key). The arguments
and the environment are never shown, since they may hold secrets: the host does not
send them to the UI. The answer carries the fingerprint of the request; the dialog
closes at once and stays closed for that fingerprint until the host has taken the
answer (its request is gone). Refused, the plugin never runs, the connection fails with
`auth.plugin_not_approved`, and the banner says so with "Réessayer". "Réessayer"
connects again, the host asks again with the same fingerprint, and the dialog shows
again. An approval that could not be saved (`exec-approvals.toml` not writable) does
not let the plugin run (each run checks the file): the connection fails with
`auth.plugin_not_approved`, and "Réessayer" shows the dialog again.
While a request waits, the sidebar foot shows "Le plugin <plugin> attend votre
approbation (<ctx>)" with "Annuler", which refuses (it is under the scrim, or visible
while the picker is open). While a dialog is open, every other key is held back from the
window, and nothing under the scrim can take the focus: the main panel, the entries of
the sidebar and its foot are `inert`, so Tab only moves between the context switcher,
the language button and the dialog buttons.

**L5. Device code and login URL.** During an interactive login the banner shows the
status sentence, "Code : <code>" with the code in large mono, the plugin output ("Sortie
du plugin", its last 4 cleaned lines in mono), "Ouvrir <url>" and "Annuler". "Ouvrir
<url>" is a link opened in the browser for an `http://` or `https://` URL; any other
URL is shown as plain mono text that cannot be clicked. All of it follows the host
status live.

**L6. Banner and access lines.** One banner at most shows at the top of the main
panel, under the top bar, by priority (on the Overview it takes its height at the top of
the page and the headline starts under it, O1):

1. An exec that did not start (no terminal opened and the command could not be copied,
   kubectl not found, or the script could not be written): its reason, with the command
   in mono when there is one. It stays until "Fermer".
2. The connection: a failed connection with the code message and the context, the
   action line followed by the code in mono, "Commande à relancer : <command>" in mono
   with "Copier la commande" (to the clipboard only: the app runs nothing),
   "Installation : <hint>" when the plugin is not found, the plugin output (the last
   cleaned stderr lines of the run that failed, such as the `aws sso login` hint; none
   when no plugin ran or it printed nothing, never the lines of an earlier run), then
   "Réessayer" (primary). "Lancer dans un terminal" shows when the plugin timed out,
   needs a terminal or its credentials expired, and only for the login commands the app
   knows (`aws sso login [--profile <name>]`, `gcloud auth login`, `az login`; never the
   bare name of another plugin). On a click, and only then, the host rebuilds that
   command itself (the UI sends no command text) and opens the system terminal on a
   script that sets the `PATH` of plugins and runs it: no token, plugin argument or
   other environment value. "Ouvert dans <terminal>" then shows next to the button;
   once logged in, you click "Réessayer" (the app never retries by itself). When no
   terminal opens, the command goes to the clipboard (a toast says so), or the banner
   of item 1 says why. "Ajouter un dossier…" shows when the plugin is not found: it
   opens the folder panel of the system, and the folder picked is searched for exec
   plugins (and kubectl) after the `PATH` of the login shell and the `extra_path` of
   `settings.toml`, in the order added, so it never shadows a program found earlier. It
   is remembered in `preferences.toml` (`plugin_folders`, at most 20; a relaunch keeps
   it; there is no button to remove one in v0.1: delete its entry from the
   `plugin_folders` list by hand while the app is closed), and the host tries again at
   once. A plugin found there still asks for its approval (L4) before it runs. A path
   that is not an existing folder or whose name holds ':' or a line break (a `PATH`
   cannot hold it), or one folder too many, is refused with a toast that says why.
   "Choisir un fichier…" shows when the kubeconfig is not found, invalid, or names no
   context: it opens the panel of "Ouvrir un fichier kubeconfig…" (P3, P6; the file is
   remembered the same way), then the context picker, on the first context the file
   adds; a refused file shows its line under the box. A launch source created or fixed
   since (such as `~/.kube/config`) is refused as listed already, and the list is read
   again: its contexts show. Nothing is sent before a pick, and no command goes to the
   host: the context picked starts a new host, the context of the failure included.
   That host never read its kubeconfig, so the picker and the palette show no context
   as open, and any opened file can be forgotten. When a launch source itself cannot be
   read, the file is listed as "Non lu" (P6) until that source is fixed. Or the
   interactive login of L5.
3. The identity: a cache that belonged to another identity ("Cache d'une autre identité
   masqué · données affichées : celles de <user>"; the host already hides it) with its
   action line and "Supprimer ce cache" (disabled); or, once connected only, "identité
   non confirmée".
4. The last notice about the local store.
5. "Ralenti par l'API (429)" while a throttling error is less than 60 s old.
6. After a relaunch that follows a core panic: "Le moteur a redémarré · rapport :
   <path>", or, in red, "Le moteur a redémarré N fois en 10 min : l'app reste hors
   ligne" after too many restarts. It stays for the whole session.

Above a table, not in the banner, one line shows per access limit of its kinds (the
Pods table: Pods; the ESO view: ExternalSecrets, SecretStores, ClusterSecretStores,
Secrets): "Vue limitée à N namespaces (droits)" with the refusal, the `kubectl auth
can-i` command in mono, "Copier la commande" and "à demander à un admin"; "N namespaces
sur M (plafond)" with "Choisir…", which opens the namespace popover of the list (V3):
the namespaces picked there are watched first, right after the context's default
namespace, and the line goes once every namespace fits under the cap; or an unreadable
kind with its refusal and "non lisible : droits insuffisants". A refused cluster-wide
watch is tried again every 30 to 60 s (after a lost connection, first a few times within
about 15 s: a restarting API server refuses for a moment). Once it lists, the line goes and
the kind is read cluster-wide again; while it is still refused, nothing on screen changes.

**L7. Text.** Every word of L1 to L6 comes from kd-catalog. Every string from the
cluster or a plugin (context, server, user, plugin, URL, device code, stderr, command,
paths) goes through `kd_api::text::display_safe` before it is drawn. French spacing is
the catalog's (a non-breaking space before `:` and `?`).

**L8. Protected.** Viewing writes nothing to the cluster and edits nothing. The
actions are the connection answers (approve, reject, cancel, retry), the context
switch, copying text to the clipboard (a command, the chain in Markdown or JSON, the
YAML of the detail, the diagnostic report, a Secret value), opening the login URL of
L5, opening the login command of L6 in a terminal and adding a plugin folder (L6;
neither touches a cluster), and the protected actions: "Créer depuis un YAML…",
"Supprimer…", "Éditer",
"Mettre à l'échelle…", "Redémarrer…", "Revenir en arrière…", "Mettre à jour…" (a Helm release, H5), "Cordonner…" or "Décordonner…", "Drainer…",
"Déclencher…", "Suspendre…" or "Reprendre…", "Actualiser…", "Synchroniser…",
"Resynchroniser…", "Renouveler…", "Bloquer…", "Avertir…" or "Observer…" (the mode of a rule,
X16), "Faire une exception…" and its "Retirer…" (X17), "Envoyer un fichier…" (F8),
"Retirer ce finalizer…" (B7),
"Forcer la suppression…" (B8), and exec. Each one asks for a confirmation
in a popup, on every context alike: the recap of the host (context, namespace, object,
action, identity), then "Annuler" and the action button ("Supprimer", "Drainer dans
un terminal", "Retirer" and "Forcer la suppression" in red, "Appliquer", "Mettre à l'échelle", "Redémarrer", "Revenir en arrière", "Mettre à jour", "Cordonner",
"Décordonner", "Créer le Job", "Suspendre", "Reprendre", "Actualiser", "Synchroniser",
"Resynchroniser", "Renouveler", "Bloquer", "Avertir", "Observer", "Faire l'exception", "Envoyer", "Ouvrir
le shell"). Nothing is
typed in the popup.
"Annuler" has the focus when the popup opens, and Enter only activates the button that
has the focus: Enter right after ⌘⌫ cancels. Escape cancels; Tab and Shift+Tab move
between the two buttons (three for a shell, T1; and the box to tick, when there is one) and stay in the popup. A button that cannot act (the request is
on its way) is dimmed, the red one too. When the network goes away under an open popup, the popup
stays: its action button is dimmed with the reason of the button that opened it, until the network
is back, and "Annuler" works; a button that hands over to kubectl does not wait for it. The action button ignores every click
and key for 500 ms after the popup opened, or came back from under the context picker or
another dialog, and it sends once: a second press does nothing.
The host still checks the confirmation: it must answer the request it has
pending (else "protected.request_stale"), the context and the identity must be the ones
the popup showed (for a delete, the same object and uid too; for an edit, the same
object, uid and resourceVersion; for a scale, a restart, a cordon, a suspend, a
trigger or a finalizer, the same object and uid, for a scale the same count, and for a trigger the
same Job name), and the reasons that refuse the action are checked again. The popup is 460
px wide, 560 px for the list of changes of an edit or of a rollback and for a group. The pill of the top bar says so with "Protégé"
and its lock (L3); its tooltip reads
"Consulter ne change rien · chaque action demande une confirmation" (delete, edit,
scale, restart, rollback, upgrade, cordon, suspend, trigger, drain, refresh, sync, resync, renew, create, shell and a file sent all ask first). "Afficher les valeurs" of a Secret (D4) is a read, not a
protected action: it asks for no confirmation. What reads a page or a list again ("Actualiser" and its key
`r`, "Rafraîchir") is a read too; offline it is dimmed with the reason of the actions, and its key
says it in a toast. So is every button that asks the cluster for the next step of an action:
"Continuer…" of the replicas of an object or of a group and of the form of a policy or of an
exception, the modes of a rule, "Exception…" and "Retirer…", "Vérifier…" of an edit and of a
creation, "Démarrer", "Démarrer…" and "Relancer…" of a port-forward, "Télécharger" (with ⌘S) and
"Envoyer un fichier…" of the Files tab. A button dimmed this way, or with the reason its action is
refused for, keeps the focus, a click or Enter does nothing, and a form keeps what was typed.
"Réessayer" of a reading that failed and "Relire" of "Tous mes clusters" are never dimmed: they are
how to try again.

*Delete.* Every kind the app lists can be deleted (Pods, ESO kinds, Secrets, ConfigMaps,
Events, every generic kind, cluster-scoped kinds and Namespaces); the owners of the chain
that are not a listed kind cannot. "Supprimer…" is a button of the action bar of the
detail drawer (D1), last of the buttons of the object, and the last action of an
object in the command palette (K2). ⌘⌫ (Ctrl+Suppr or Ctrl+⌫ outside macOS) asks for the object of
the drawer when the drawer has the focus, or else for the selected row of a list, or for
the checked rows when there are two or more and the selected row is one of them (or no row
is selected, V10); never on Problems or the overview, never in a text field, never while a dialog or a menu is open. Plain ⌫ does
nothing, and ⌘⌫ only opens the popup. Without a confirmed identity, or offline, the
button and the palette row are dimmed with the reason in their tooltip, and ⌘⌫ gets the
same reason as a toast.
The host resolves the kind and the uid of the object before the popup opens: an object
whose uid the app does not hold yet is refused with a toast ("L'app ne connaît pas encore
l'UID de … : rien n'a été envoyé", then "Ouvrez son détail, puis réessayez"; the button
stays enabled), and an object whose name the request cannot carry (a `system:…`
ClusterRole) is refused before the popup too, with a toast that says what can do it (kubectl);
nothing is sent. The popup is the
protected one of exec:
"Supprimer Pod api-0", a recap (context, namespace for a namespaced object, the object,
its UID in mono, the action, the identity), then a red box of what deleting it does, in
this order when it applies: everything the Namespace holds goes with it; every object of
a CustomResourceDefinition goes with it; "Géré par ReplicaSet … : un nouvel objet sera
probablement créé à sa place" (its controller); its dependents go too, in the
background (with the number the app holds when it holds some); and always, last, "Une
suppression ne s'annule pas". Then "Annuler", focused, and a red "Supprimer". On
"Supprimer", the host sends one request and nothing before it: one `DELETE` on that
object's own path, with `propagationPolicy: Background` and the uid the popup showed as
precondition, never a collection, never a PUT or a PATCH. Once sent it cannot be
cancelled: "Suppression de api-0 en cours…", Supprimer and Annuler are dimmed and Escape
does nothing until the answer, 30 s at most (no answer in
30 s, a connection lost once the request may have left, or the end of the session is
"Pas de réponse du cluster … : l'objet a peut-être été supprimé"; there is no retry). Success closes the
popup with the toast "Suppression demandée : Pod api-0", and an open detail of that
object closes back to its list. A 404 is a toast (the object is gone either way). A 403
(with its `kubectl auth can-i delete …` command and "Copier la commande"), a 409 (the
object changed since it was shown: nothing was deleted), any other failure and no
answer are a banner that stays until "Fermer", with "Réponse du cluster : …" when the
cluster said why. The object then goes away through the watch: with finalizers it stays
a while (the Pods list shows "Terminating", a generic table the server's columns, a
frozen order its "supprimé" mark), and its "Pourquoi ?" says what keeps it (B1); nothing is
removed ahead of the watch.

*Edit (the host side).* Every kind with a YAML tab can be edited; the server decides
what may change. When the host answers a YAML tab, it keeps the object it read for that
tab (on its engine thread, never in the UI, the store or a log), until the next read of
the tab, another object or the detail closes. A check of an edited draft
(`ReviewEdit`) is planned against it, and refused with nothing sent when the draft is
not one valid YAML mapping (its line and column only), changes `apiVersion`, `kind`,
the name, the namespace, the uid or the resourceVersion (the path), changes nothing
("Rien n'a changé : rien n'a été envoyé"), would rewrite a value (a string, a list), or a
key, that the tab showed cleaned of control characters ("Modifier ce champ avec
kubectl"), is over 3 MiB, or when
the tab was not read. Otherwise the host sends one `PATCH` with `dryRun=All`: nothing
changes, and a refusal comes back to the editor (a 403 with its `kubectl auth can-i
patch …` command, a 400 or 422 with the server's causes; the draft stays). When the dry
run passes, the protected popup opens with the object, its uid and resourceVersion, and
the changed paths (path, before, after; under `data` and `stringData` of a Secret the
values are masked). On "Appliquer" the host sends one JSON merge `PATCH` with the
changed fields, the uid and the resourceVersion read, `fieldValidation=Strict`, and
nothing else; it cannot be cancelled. A 409 means the object changed since it was read:
nothing changed and the draft stays. No answer in 30 s, or a connection lost once the
request may have left, is "la modification a peut-être été appliquée". One log line per
request: the object, the status and the code, never the draft or the patch. The
assistant never prepares, checks or sends an edit.

*Edit (the editor).* "Éditer" is a button of the action bar of the drawer, before
"Supprimer…", an item of the menu of a row and a row of the palette for every listed
kind, and ⌘E (Ctrl+E outside macOS) on the object of the drawer or the selected row
(never in a text field, never under a dialog or a menu). The same gate as the other
protected actions disables all of them, with the same reason (identity not confirmed,
offline, a target the host refused); ⌘E then shows the reason as a toast. It opens
the drawer on the YAML tab in edit mode: the bar says "Édition", with "Annuler" and
"Vérifier…", and the YAML read becomes a mono text field with its line numbers (no
wrap, no spell check). The tab of a Secret the account may not read in full holds its
metadata only: "Éditer" is disabled there, with the note that says why. Nothing is sent
while the user types, and the single-letter keys, ⌘E and ⌘⌫ type in the field; Escape
gives the focus back to the drawer. "Vérifier…" sends the draft to the host (the check
above) and says "Vérification…" until it answers; a draft equal to the YAML read says
"Rien n'a changé : rien n'a été envoyé" and sends nothing. A refusal (the dry run, a
draft the host cannot plan) shows over the text field with the draft kept: the
message, what to do, the causes of the server with their fields, for a 403 the
`kubectl auth can-i patch …` command with "Copier la commande", and "Recharger" when a
new read helps (a 409, a read the host no longer holds, a changed identity field, no
answer). "Recharger" reads the YAML again and starts again from it (the draft goes); offline it
is dimmed with the reason, and the draft stays.
The popup of an edit says "Modifier Secret api-token", adds the object version to the
recap, then "Changements": each path with its value before and after, "valeur masquée"
for a value of a Secret, and "+n autres changements" past the list. A list is written whole, and
the popup still says what changes in it, its entries by their names:
`spec.template.spec.containers[app].image`. Entries that changed places are told by the whole
list, beside what changes in them: the order of `env` counts. Two long values are shown around
what differs, and a value whose type alone changes with its quotes: `"8080"`, then `8080`. Once
"Appliquer" is pressed, "Modification de api-token en cours…" until the answer. Success closes the
editor with the toast "Modification appliquée : Secret api-token" and the tab reads
the object again. A failure (409, 403, 404, 422, no answer) closes the popup and shows
why in the editor, the draft kept. "Annuler" leaves edit mode and drops the draft.
A refusal names what was refused: "Modification de Deployment payments/api refusée (403)" for a
change, "Lecture de …" for the reading before it, or for one that shows something. Only a 403 that
says who cannot do what is a missing right. A quota, the security level of a
namespace, an admission policy or a webhook, as the one of Gatekeeper, may say no with a 403 too.
In every change of the app it is read like one that says no with a 400: what the cluster answers,
with the name of the rule, and no `kubectl auth can-i` command. A shell and a debug container (T5,
T11) say that the cluster refuses, with its reason, and a port-forward that a rule of the cluster
refuses it.
Leaving a changed draft (another object, another tab, the drawer closed, a key that
moves away) asks first: "Abandonner les modifications ?" names the object, with
"Abandonner" and "Continuer l'édition" (focused, and the only thing with the ring of the
keyboard; Escape too). A context switch asks in
its own confirmation, which says the draft will be lost. The draft goes without a
question only when the app must drop it: the object was deleted, the read of the tab
failed or holds the metadata only, or the context changed. When the YAML read goes (a
Secret that changed while its values were shown, the end of the connection), a changed
draft stays, with why over the text field ("L'objet a changé depuis sa lecture : rien
n'a été modifié" when the Secret changed) and "Recharger". An answer of the host whose editor went (the
object deleted, the read failed) is never silent: it shows as the banner of a failed
write (its causes, the `kubectl auth can-i` command of a 403), a 404 as a toast. The
draft lives in the webview only, never in the store, a log or the assistant.

*Create.* "Créer depuis un YAML…" is a row of the palette (K2) and the first item of the "⋯"
menu of the sidebar foot, on every screen once a context is open; there is no key.
- Its editor is a dialog, 760 px wide, with the context and an empty text field: the one of
  the YAML tab, with its line numbers, which scrolls inside the dialog. Paste one or several
  manifests, separated by `---`; the items of a `List` count as many. Nothing is sent while
  you type. "Vérifier…" is dimmed without a text, and with the reason of the other protected
  actions (offline, identity not confirmed).
- "Vérifier…" reads the text, 100 objects at most. A YAML that cannot be read, a document
  without `apiVersion`, `kind` or name, an object written twice, a kind the cluster does not
  serve, or whose CustomResourceDefinition is in the same text: nothing is sent, and every
  problem is listed over the text with its line and what to do.
- Then each object goes once as a dry run, one at a time ("Vérifiés : 2 sur 5"): the API
  server checks it and creates nothing. Every refusal is listed the same way, with the
  causes of the server and, for a 403, the `kubectl auth can-i create …` command with
  "Copier la commande". An object that exists already is one of them, "existe déjà : il n'a
  pas été modifié": it is never changed.
- When all pass, the popup "Créer 4 objets" (or "Créer Deployment api") lists the kind, the
  namespace and the name of each one, in the order of the creation: the Namespaces, the
  CustomResourceDefinitions, then the order of the text. It says how many objects name no
  namespace and where they go (the namespace of the context, else `default`), and how many
  could not be checked because the text creates their Namespace. "Annuler" goes back to the
  text.
- "Créer" creates them one by one ("2 sur 5") and stops at the first refusal; "Arrêter" stops
  before the next one. What is created stays. When all are created the editor closes with the
  toast "4 objets créés". Otherwise the text is back, with what stopped it, what was created
  (to remove from the text before another check) and what was not sent. No answer in 30 s
  says that the object may have been created.
- "Annuler" and Escape stop a check, then close the editor; a text is not dropped without
  "Abandonner ce texte ?", where "Continuer l'édition" has the focus.

The text lives in the webview and in the check of the host only: never in the store, a log,
the diagnostic report or the assistant. The messages of the server about a Secret are
dropped, since they may quote a value. The assistant never proposes, prepares, checks or
sends a creation.

*Scale and restart.* "Mettre à l'échelle…" is on a Deployment, a StatefulSet or a
ReplicaSet (of `apps`); "Redémarrer…" on a Deployment, a StatefulSet or a DaemonSet.
Both are buttons of the action bar of the drawer, before "Éditer", items of the menu of
a row and rows of the palette ("protégée · demande une confirmation"), with the gate of
the other protected actions (identity not confirmed, offline, a target the host
refused) and the same reason everywhere. They have no key. "Mettre à l'échelle…" first
opens a small dialog: "Mettre à l'échelle Deployment api", the recap (context,
namespace, object), a "Réplicas" field prefilled with the count the app holds (the
detail, else the row of the list: no request; empty until it knows it), "Actuellement :
3 · Un nombre de 0 à 1000", then "Annuler" and "Continuer…". Enter continues, Escape
closes; "Continuer…" is dimmed while the field is not a number from 0 to 1 000. It only
asks the host for the popup. "Redémarrer…" asks for it at once. The host resolves the
kind, the uid (the detail, else the row; an unknown uid is the toast "Ouvrez son
détail, puis réessayez", nothing sent) and the count, and refuses an invalid target
before the popup. The popup of a scale says "Mettre à l'échelle Deployment api", shows
its UID and "Réplicas 3 → 5" ("—" when the app holds no count), then the notes it
holds, in an amber well: an HorizontalPodAutoscaler whose target is this object (when
its list runs) ("Le
HorizontalPodAutoscaler … gère ses réplicas : il peut les remettre à sa valeur"), and
Argo CD when its tracking annotation or instance label is on the object ("Argo CD suit
cet objet (Application shop) : une synchronisation peut annuler ce changement"). The
popup of a restart says "Redémarrer Deployment api", its UID, and that its Pods are
replaced as its update strategy says. On the button, the host sends one JSON merge
`PATCH` with the uid read and nothing else: `spec.replicas` for a scale, the
`kubectl.kubernetes.io/restartedAt` annotation of the Pod template (the time of the
machine, RFC 3339) for a restart, never a resourceVersion. Once sent it cannot be
cancelled ("Mise à l'échelle de api en cours…"). Success is the toast "Mise à l'échelle
demandée : Deployment api à 5" or "Redémarrage demandé : Deployment api"; the list and
the detail follow through the watch. A 404 is a toast. A 403 (with its `kubectl auth
can-i patch …` command), a conflict (the object was replaced: the server refuses the
uid as immutable with a 422 on `metadata.uid`, or answers 409; nothing changed), a 400
or 422 (with the causes of the server), any other failure and no answer in 30 s are a
banner. One log line per request: the action, the object, the count, the status and
the code. The assistant never proposes, prepares or sends a scale or a restart.

*Rollback.* A Deployment (of `apps`; never a StatefulSet or a DaemonSet) has "Revenir en
arrière…" after "Redémarrer…" on the bar, in the menu of a row and in the palette: it goes
back to the version before the current one, as `kubectl rollout undo`. Each version of its
detail (D4) has "Revenir à cette version…", for that one (`--to-revision`). The gate and
the reasons are those of a scale; there is no key and no group.
- The popup, "Revenir en arrière : Deployment api", opens at once and reads the Deployment
  and its ReplicaSets: "Lecture des versions…", "…" in the place of each value, and
  "Revenir en arrière" dimmed until the answer. Then it shows "Version 4 → 2" with the age
  of the version put back, its images, and every change of the Pod template, before and
  after, in the list of an edit.
- When Argo CD manages the Deployment, an amber well says that it will put the version of
  Git back, at once when it syncs by itself, and that Git is the place to change. The
  rollback stays possible.
- It says that the Pods are replaced as the strategy of the Deployment says and that the
  number of replicas does not change. The button reads both again and sends one change: the
  Pod template of that version and its annotations, as kubectl does, which makes a new
  version of it. The Deployment or that version changed since the popup: a conflict, nothing
  sent.
- Nothing is sent either, and the popup closes, when the rollout is paused (a banner with
  `kubectl rollout resume`), when the version is no longer kept and when it is the current
  one (a toast each).

Its other answers are those of a scale; a 403 names `patch deployments.apps`, or the read
that was refused (`get deployments.apps`, `list replicasets.apps`). The assistant never
proposes, prepares or sends a rollback.

*Cordon, drain, trigger and suspend.* A Node has "Cordonner…" or "Décordonner…" (the
one that applies: the "SchedulingDisabled" of its detail, else the `Status` of its
row), then "Drainer…". A CronJob (of `batch`) has "Déclencher…", then "Suspendre…" or
"Reprendre…" (its `spec.suspend`: the detail, else the `Suspend` column of its row).
When the app holds neither, a Node counts as schedulable and a CronJob as running.
They are buttons of the action bar of the drawer, before "Éditer", items of the menu
of a row and rows of the palette, with the gate of the other protected actions and the
same reason everywhere; they have no key. Each asks the host for its popup at once; the
host resolves the kind and the uid as for a scale (an unknown uid is the toast "Ouvrez
son détail, puis réessayez", nothing sent).
- The popup of a cordon says "Cordonner Node worker-1", its UID (no namespace line),
  and that no new Pod is placed on it while its Pods keep running ("Décordonner…": that
  new Pods can be placed again). Its button sends one JSON merge `PATCH` of
  `spec.unschedulable` (`true`, or `false`) with the uid.
- The popup of a suspend says "Suspendre CronJob backup", its UID, that no scheduled
  run starts while running Jobs go on ("Reprendre…": that runs start again at the next
  time of its schedule), and the Argo CD note when it tracks the CronJob. Its button
  sends one JSON merge `PATCH` of `spec.suspend` with the uid.
- The popup of a trigger says "Déclencher CronJob backup", its UID, "Nouveau Job
  backup-manual-<suffix>" (the suffix comes from the clock of the machine when the
  popup opens; the name is cut to 63 characters), and that the Job starts now, outside
  the schedule and its concurrency policy. "Créer le Job" makes the host read the
  CronJob once (its uid must still be the one shown: else 409, nothing created) and
  post one Job: its template unchanged, its labels and annotations,
  `cronjob.kubernetes.io/instantiate: manual`, and an ownerReference to the CronJob.
  The toast says "Job backup-manual-… créé depuis CronJob backup"; when the drawer
  still shows the CronJob, the new Job opens as any related object does (V4): over the
  list of the Jobs, whose watch keeps its page up to date, and ⌘[ goes back to the
  CronJob. Not while the YAML of the CronJob is being edited: the editor and its draft
  stay.
- The popup of a drain says "Drainer Node worker-1" (no namespace line), the command
  "kubectl drain worker-1 --ignore-daemonsets --delete-emptydir-data", and that
  kubectl cordons the Node and evicts its Pods (DaemonSet Pods stay, emptyDir data is
  lost), with "Drainer dans un terminal" in red. Like exec, it needs no connection of
  the app and waits for the lookup of kubectl. Its button opens the system terminal on
  a script (the same environment, context and kubeconfig files as exec) that prints
  "Drainage du Node worker-1 · contexte <ctx>", runs kubectl, then "Appuyez sur Entrée
  pour fermer". The toast says "Drainage ouvert dans Terminal"; without a terminal the
  command goes to the clipboard, as for exec. The app sends nothing to the cluster for
  it.

A sent cordon, suspend or trigger cannot be cancelled ("Cordonnage de worker-1 en
cours…", "Création du Job … en cours…"). Their answers are those of a scale: a toast
on success ("Cordonné : Node worker-1", "Suspendu : CronJob backup"), a toast for a
404, a banner for a 403 (with its `kubectl auth can-i` command: `patch nodes`,
`patch cronjobs.batch`, `get cronjobs.batch` or `create jobs.batch`), a conflict (as
for a scale: the object was replaced), a 400 or 422 (with the causes of the server),
any other failure and no answer in 30 s (for a trigger, 30 s for each of its two
requests). One log line per write: the action (`cordon`, `uncordon`, `suspend`,
`resume`, `trigger`), the object, the Job of a trigger, the status and the code, never
a body. A drain has its own line (`drain answered`): the context, the Node, and
whether the terminal opened or the command was copied (or why not), never the script
or the command. The assistant never proposes, prepares or sends any of them.

*Refresh, sync, resync and renew.* An Argo CD Application (`argoproj.io`) has
"Actualiser…" and "Synchroniser…", an ExternalSecret "Resynchroniser…", a cert-manager
Certificate "Renouveler…". They are buttons of the action bar of the drawer, before
"Éditer", items of the menu of a row and rows of the palette, with the gate of the other
protected actions and the same reason everywhere; they have no key. They go to the
Kubernetes API, like everything else: no Argo CD server, no `argocd`, no `cmctl`. The host
resolves the kind and the uid as for a scale (an unknown uid is the toast "Ouvrez son
détail, puis réessayez", nothing sent).
- The popup of a refresh says "Actualiser Application shop", and that Argo CD compares it
  with its source again: nothing is deployed, unless it syncs by itself. A box to tick,
  off when the popup opens, makes it a hard refresh ("Actualisation forcée : reconstruire
  aussi les manifestes qu'Argo CD garde en cache"). Its button sets the annotation
  `argocd.argoproj.io/refresh` to `normal` or `hard`.
- The popup of a sync opens at once and reads the Application (one GET): "Lecture de
  l'Application…", "…" in the place of each value, and "Synchroniser" dimmed until the
  answer. Then it shows, for each source, "Source" (its repository, as every address:
  G13), "Révision cible" (what the spec asks for: a sync
  deploys what it names at that moment) and "Dernière comparaison" (the revision Argo CD
  compared last; a commit is cut to 12 characters, whole in its tooltip). A box to tick,
  "Supprimer aussi ce qui n'est plus dans la source (prune)", is off when the popup opens
  and never remembered: without it nothing is deleted, and the popup names what stays on
  the cluster (3 names, then how many more). Ticked, the same names are in a red box
  ("5 ressources seront supprimées du cluster : …", or that the last comparison found
  nothing to delete, which a newer revision may change), with "Une suppression ne s'annule
  pas", and the button is a red "Synchroniser et supprimer". The button reads the
  Application once more, then starts the sync. It refuses, with nothing sent, when Argo CD
  already runs an operation on it (a toast, also when the popup reads it), and when its
  spec no longer asks for the revision shown (a conflict). The sync options and the retry
  of the spec are kept; Argo CD shows the identity of the popup as who started it.
- The popup of a resync says "Resynchroniser ExternalSecret db", and that External Secrets
  reads the provider now and updates the Secret when its values changed. An amber note says
  when it may ignore the request: no periodic refresh (`refreshInterval` at 0, or a
  `refreshPolicy` other than `Periodic`). Its button sets the annotation `force-sync` to
  the time of the machine.
- The popup of a renewal says "Renouveler Certificate web", and that cert-manager asks the
  issuer for a new certificate now, the current one staying in the Secret until then. Its
  button reads the Certificate, then sets its `Issuing` condition, as `cmctl renew` does.
  When cert-manager is issuing it already, nothing is sent and a toast says so.

Ticking or unticking the box asks the host for the popup again: the same popup, its focus
kept, its action button waiting its 500 ms again. A sent request cannot be cancelled. Their
answers are those of a scale: a toast on success ("Synchronisation demandée : Application
shop"; the app does not wait for the operator, the detail follows through the watch), a
toast for a 404, a banner for a 403 (with its `kubectl auth can-i` command: `patch
applications.argoproj.io`, `patch externalsecrets.external-secrets.io`, `update
certificates.cert-manager.io --subresource=status`, or `get` when the read was refused), a
conflict, a 400 or 422, any other failure and no answer in 30 s. A 403 on the read of a sync
closes its popup and shows the same banner. An Application goes back to a version of its
history from its "Historique" tab only (G6), and the orders of a Rollout are in G11. One log line per request: the action, the
object, the status and the code. The assistant never proposes, prepares or sends any of
them.

*Group actions.* Two or more checked rows (V10) can be deleted, restarted, scaled, cordoned,
uncordoned, suspended, resumed, triggered, refreshed, synced or resynced together. One popup asks for the whole group, with
the rules of the others ("Annuler" focused, 500 ms, sends once, nothing typed, 560 px):
its title names the action and its objects ("Supprimer 12 Pods"), then come the context, the
identity, the namespaces with their counts, the new count of replicas for a scale,
every object in a box that scrolls (its namespace and name, the first 8 characters of its uid
with the whole one in the tooltip, the count before and after for a scale, the Job for a
trigger), the consequences grouped (managed by a controller, the content of the Namespaces,
the objects of the definitions, dependents, HorizontalPodAutoscaler, Argo CD, the
ExternalSecrets without a periodic refresh), and what will
be skipped with its reason: the uid is not known yet, the name cannot be carried, or the
object is already in the state asked for. "Mettre à l'échelle…" first opens the small dialog
of the replicas, with the number of objects in its title and one count for all. A refresh and
a sync have the box to tick of the single action, off at first, one for all; the popup of a
group sync reads nothing, so it names neither the revisions nor what a prune deletes, and says
that each Application is deployed at the revision of its own spec. A Certificate is renewed
one at a time (an issuer limits how many it signs), and a Deployment is rolled back one at
a time (each has its own versions). With nothing
left to send, or more than 1 000 objects, no popup opens and a toast says why. The popup lists
the rows the host holds as checked: it is asked for only once the host has every check made.
On the button, the host sends for each object the request of the single action, with the uid
the popup showed, in the order of the list, 4 at most in flight, 30 s each, no retry; never a
request on a collection. The popup then shows "7 sur 12", a thin bar, how many were not
accepted so far, and "Arrêter" (focused, its own 500 ms; Escape does the same): what is not sent yet is not
sent, what is sent cannot be cancelled. "Arrêter" is dimmed once everything was sent. A lost
connection (not a renewal of the credentials, L3), an identity change or four requests in a row without an answer stop it the same
way, and it never starts again by itself. So does one request that finds the cluster out of
reach (no route, no TLS, no credentials): its object is counted as not sent, never as refused.
A refusal (a 403, a conflict) does not stop it. A
context switch asks first (L2); after it, or after the app quits, the rest is never sent.
Everything accepted closes the popup with one toast ("Suppression demandée : 12 Pods"), and an
open detail of a deleted object closes; an object already gone when its delete arrives (404)
counts as deleted. Otherwise the popup stays until "Fermer": how many were accepted, then one
block per reason: how many were refused with their names (a 403 with its `kubectl auth can-i`
command, one per namespace, and "Copier la commande"), how many failed (any answer that does not say
no: "2 en échec : …"), how many got no answer (the cluster may
have done it: never said "refused"), and how many were not sent, and why. The accepted objects
lose their check, the others keep it (after an identity change none is left, V10, and the
popup does not say so). Nothing is removed ahead of the watch. The log has the
line of each object, one line when the group starts and one when it ends, with counts and no
name. The assistant never proposes, prepares or sends a group action.

*Port-forward.* "Redirection de port…" (`⇧F`) on a Pod, Service, Deployment or
StatefulSet runs `kubectl port-forward --address=127.0.0.1` as a child process of the
app, in its own process group, with the resolved environment an exec gets. It writes
nothing to the cluster, but it opens access from this machine to something in the
cluster, so it asks first, in a dialog: "Redirection de port sur
<ctx>", "Rediriger un port de cet ordinateur vers Service api.", the recap (context,
namespace, object, identity), "Port distant" (the declared TCP ports as chips; a
Service accepts only those) and "Port local" (it follows the remote port until typed
in; on 127.0.0.1, 1024 to 65535), what it reaches ("Cet ordinateur aura accès à Service
api de <ctx> sur http://127.0.0.1:8080.") and that nothing changes in the cluster, then
"Annuler" and "Démarrer". Nothing runs before Démarrer: the request only reads the
object once. It is reached from a button of the action bar of the detail drawer (D1),
the palette row, `⇧F` (on the object of the drawer when it has the focus, or the
selected row), and "Rediriger…" on each declared TCP port
in the detail (D4: the "Ports" section of a Service, a Deployment or a StatefulSet, the
ports of a container of a Pod), whose dialog proposes that remote port. A port whose
forward runs shows its address ("127.0.0.1:8080", a link to it once Active) and
"Arrêter" in place of "Rediriger…" (while it reconnects too, D4); a UDP or SCTP port has no button (kubectl
forwards TCP only). It is refused while the identity is unconfirmed or offline (the
buttons and the palette row are dimmed with the reason, `⇧F` gets it as a toast), and
kubectl
missing is a banner with what to do. A forward is "Starting", then "Active" only after
kubectl's "Forwarding from 127.0.0.1:<port>" line; an exit or no such line within 30 s
before it was ever Active make it "Failed" at once. At most 20 rows are kept. It is killed
(its whole process group) on "Arrêter", on a context switch (the toast says how many of
the previous context stopped), on quit and on the relaunch after a panic.

*A lost forward comes back by itself.* Once it was Active, a forward that is lost becomes
"Reconnecting", and the app runs the same kubectl command again, on the same local port.
The app never sends anything through a forward to test it. It is lost when:

- kubectl ends, or says "lost connection to pod";
- kubectl lives on, but says, on a connection the user makes, that the Pod behind it is
  gone ("an error occurred forwarding", with a sandbox or a container not found) or that
  it can open no stream any more ("error creating error stream");
- every Pod kubectl could have picked is gone from the live list of Pods the app holds
  (the Pod itself, or those the selector of the object matched when it became Active);
  a list that is not live says nothing;
- the computer wakes up: every forward runs again, as every watch does, since a
  connection from before the sleep often looks alive and is not.

The pause before each run is 1 s, then 2, 4, 8, 16, then 30 s. For a Service, a Deployment
or a StatefulSet, kubectl takes a ready Pod first, and it does not run while the app sees
Pods of the object and none is ready. A forward that stays Active for 10 s is back: the next
loss starts again from 1 s. After 5 min without that it is "Failed", with the last reason
and how long the app tried, and "Relancer…" as for any ended forward. While the app itself
is not connected nothing runs, and that time does not count. It is "Failed" sooner when
trying again cannot help: the object still does not exist 10 s later, or the Pod ended (a
Pod of a StatefulSet comes back under its name: it is waited for); the local port was taken
meanwhile (said, never changed for another); a 403; kubectl missing; or a sign-in refused
twice in a row (a login plugin is not run again and again).

A reconnection only repeats what "Démarrer" confirmed: the same context, identity, object
and ports, on 127.0.0.1. It never runs after the identity changed, or after the kubeconfig
was edited so that the context leads to another cluster or user: the forward is "Failed"
and says so. "Arrêter" ends the retries at once, and so do a context switch and a quit. The
dialog says that a lost connection is made again on the same port.

*Port-forwards used before.* A context remembers its port-forwards after a quit. The page of
the port-forwards lists them under those of the run, as "Utilisées récemment" ("Recently
used"). Nothing in that list ever starts by itself, and there is no "start all". What it
holds:

- A forward enters it the first time it is Active: one that never listened is not kept.
- One line per object and remote port, with the local port used last. A Service, a
  Deployment or a StatefulSet is kept under its own name, never the Pod kubectl picked; a
  forward opened on a Pod keeps the name of that Pod.
- The pinned ones come first, then the others; in both, the one used last is first.
- At most 12 are not pinned: when one enters, the oldest past that leave. A pinned one never
  leaves by itself. At most 20 are pinned: the pin of the others is then dimmed and says
  so. Taking a pin off removes nothing at once.
- The cross ("Retirer") removes one, pinned or not, in one click and without a question:
  nothing runs, and it comes back the next time it is used.
- One that has a row above (it runs, or it ended in this run) is not listed twice.

"Démarrer…" sends the request "Relancer…" sends: the object is read once, then the same dialog
opens, with its recap and the two ports filled in, and nothing runs before its "Démarrer". A
local port taken meanwhile is said there, as for any forward. The button is dimmed, with the
reason, while the identity is unconfirmed or offline, and for the moment the kinds of the
cluster are not read yet. An object that no longer exists is said by the usual toast, and its
line reads "n'existe plus" until it is found again; for a Pod, the live list of Pods the app
holds says it without a request. The line stays: only you remove it.

*On disk:* one file per context, `contexts/<context tag>.forwards.toml` in the data folder of
the app (0600), beside the fingerprint of its environment. `<context tag>` is an HMAC of the
context name: that name is in the file, never in a file name. For each line it holds the
kind, the namespace, the name, the two ports and the pin; never an address, an identity nor
anything else read from the cluster. It is read when the context opens and written when the
list changes; `settings.toml` and `preferences.toml` know nothing of it. A file that is missing,
damaged or names another context gives an empty list, and a line that is not valid is skipped:
one warning in the log, without its text, never an error on screen. A file of a later version
gives the lines this version understands and is never written over: the changes then hold for
the run, as they do when the file cannot be written.

"Supprimer ce cache" and "Choisir…" are drawn dimmed and do nothing until the
features behind them exist.

## P1 to P6: first launch, the context picker and opened files

**P1. Which context at launch.** `--context <name>` given: that context opens, even
when the kubeconfig does not list it (its failure says so); an empty or blank name is
refused (exit code 2), as it would open the `current-context`. Otherwise, on the
**first launch** (no context was ever opened in this app: no `last_context` in
`preferences.toml`), the picker opens, alone, and nothing connects until a pick (P2),
even when the kubeconfig has a `current-context`. After the first launch, the
kubeconfig's `current-context` opens, as the app always did, when the kubeconfig lists
it and its auth is supported; otherwise (no `current-context`, one the kubeconfig does
not list, or lists without the cluster or user entry it names, an unsupported auth, a
kubeconfig that cannot be read) the picker opens and nothing connects. The context opened last in the app is never reopened by itself (the
author's choice, 2026-11-17 and 2026-11-24): the app follows the `current-context`. The
picker marks it with its `current-context` chip and highlights it first. A live host
saves its context as `last_context` once its threads run, before its start returns, when
its auth is supported (a pick or a `--context`), which ends the first launch; an open
that cannot succeed (an oidc context named with `--context`) is never saved. The rule
reads the launch sources only (the `--kubeconfig` flags, else `KUBECONFIG`, else
`~/.kube/config`, and `extra_kubeconfigs`): the files opened in the app (P6) never give
the `current-context` and never change which context opens (a `current-context` only
such a file defines is not listed for the rule, one whose user entry only such a file
holds has an unknown auth). The relaunch after a core panic passes `--context=<shown>`
and one `--added-kubeconfig <file>` for each file opened in the app (the remembered ones
too, each once; exactly those open at the panic, so a file forgotten after an earlier
relaunch is not passed on), so it reopens the context shown, even one from such a file. The rule is
`kd_shell::launch`.

**P2. Before a pick.** With no context, the host is a `NoContextHost`: it reads the
kubeconfig files (the files opened in the app of P6 too, and the CA files they name) to
list the contexts, and the modification times of the local caches and of each context's
saved fingerprint for "last opened"; nothing else (local reads only). No thread, no exec
plugin, no HTTP, no DNS, no store opened, no watch, no file written (`preferences.toml`
neither); every command is refused, and
the UI sends none (it does not even try). The window: the sidebar reads "?
Aucun contexte" (tertiary text), "Problèmes" and "Vue d'ensemble" are dimmed and inert,
no other entry, no search row; the foot reads "Non connecté" with a grey dot, the `?`
keycap (the shortcuts sheet) and the language button. ⌘K opens the palette over the
picker with the contexts and the actions that need no cluster ("Changer de contexte…",
"Ouvrir un fichier kubeconfig…", "Langue…", the mode, "Raccourcis clavier"); every other
key that needs a cluster does nothing.

**P3. The picker.** It fills the main panel (the sidebar stays; no top bar): a block
720 px wide, centred, 92 px from the top. "Ouvrir un cluster" (26 px); the sub-line says
where the contexts come from (one file: its path, the home folder as `~`; several: "3
fichiers kubeconfig", their paths in a tooltip), then "Rien n'est contacté avant votre
choix." with no context open, or "<name> est ouvert." once one is. The box: the filter
field (focused at open; name and host, case-insensitive), the line "Tous mes clusters" (Z1), the groups "Récents" (opened
before in this app, most recent first, the open context first of all) and "Autres"
(never opened, by name), the greyed
contexts last in each group and a group without row not drawn; each row 54 px with its
name, the `current-context` chip (the kubeconfig's) and the "ouvert" chip (the app's), its mono host, its auth ("exec ·
aws", "jeton", "certificat client", "oidc · non pris en charge", greyed at 55 %) and
when it was last opened, by the start of its own last session ("aujourd'hui", "hier",
"il y a 3 jours" up to 6 days by local calendar day, then the date, "jamais";
"aujourd'hui" for the open one; "—" for an auth the app does not support). Two contexts
on one cluster and user share a cache, never a "last opened". Long
names and hosts end with an ellipsis, whole in their tooltip. Two contexts whose names
look the same (they differ only by characters the app draws as nothing, such as a bidi
override, a zero-width space or an interlinear annotation control, or by spacing;
computed over the whole list, never the filtered rows)
are both marked, the app cannot tell which one is genuine: an amber "sosie" chip after
the name in the picker and the palette, a warning icon in the context switcher, and the
name drawn with each hidden or white-space character as a boxed code ("U+202E",
"U+200B ×64") there and in the confirmation of a switch (a long name keeps its whole
form in its tooltip, each such character written `\u{202e}`). A label only, never a
protection (the protected actions ask for the same confirmation on every context alike);
look-alike letters of other scripts (a Cyrillic "а" for a Latin "a") are not detected.
The footer: "↑ ↓
naviguer", "↵ ouvrir" and "Ouvrir un fichier kubeconfig…", the keys only while a row is
listed (without a row they do nothing). Empty states: no kubeconfig ("Aucun kubeconfig à
`~/.kube/config`."), a kubeconfig that cannot be read (its code and path), no context,
or a filter without match; the file button stays. Keys: ↑ ↓ move across the groups
(hover too), Enter (or a click) picks (L2), Escape (or ⌘O) closes the picker, but only
while a context is open: with none, it cannot close. A click on a sidebar entry closes a picker that can close and shows that screen. With no context the
field keeps the focus: the language menu gives it back to the field when it closes, and
a press on the sidebar list (its dimmed entries) or on a greyed row leaves it there. It
opens at launch (P1), by ⌘O, by a click on the context switcher, and by "Changer de
contexte…" of the palette, its highlight on the open context, else on the
`current-context`. **"Ouvrir un fichier kubeconfig…"** opens the open panel of the
system (no file-type filter); the filter field has the focus when that panel closes, with
or without a file. The file is read alone first with the kubeconfig loader and
its limits, then opened in the app, after the others, and **remembered from one launch to
the next** (P6), the list read again and the picker kept open. The files are read on a
thread of their own, never under the lock the renders take: the window never waits for
them. A file that is missing, too big, not YAML, without a context, with only contexts
the list already has (the first file of a name wins: it would add no row), a launch
source picked again, one more than 20 files opened in the app ("forget one first"), and
anything that is not a regular file, a folder, a FIFO, a socket or a device (never
opened, nor as the CA or client certificate file of a context: reading one could wait
forever; `/dev/null` reads as an empty file), leaves one quiet line under the box (its
code and path without bidi or control characters, never its text), and writes nothing.
**The files box.** With at least one file opened in the app, a second, smaller box sits
under the box, on its edges, before that line: the caption "Fichiers kubeconfig
ouverts dans l'app", then one 34 px line per file, in the order they were opened: a
file icon on the left edge of the names of the rows, the path (the home folder as `~`, the whole path
in its tooltip; a long path loses its folder to an ellipsis first, never its file name),
its state ("1 contexte", "3 contextes", "Aucun nouveau
contexte", "Déjà lu au lancement", "Non lu"; in amber "Fichier introuvable" or "Illisible",
the message of the code in the tooltip) and "Oublier" on the right edge of the rows.
Without any, there is no files box. The field keeps the focus: ↓ on the last
row (or with no row listed) moves the highlight onto the first file (no row is
highlighted then, the field names the line), ↓ ↑ move between the files, ↑ on the first
one goes back to the last row; Enter forgets the highlighted file; Escape, ⌘O, ⌘K and
Tab act as on the rows; typing, opening the picker and the
pointer on a row bring the highlight back to the rows; the pointer on a line highlights
it. The footer then reads "↑ ↓ naviguer · ↵ oublier" ("↑ ↓ naviguer" alone on the file
of the open context, and when no row is listed but files are). After a forget the
highlight goes to the file now at that position, else to the new last file, else back to
the rows. The file that adds the context the app has open cannot be forgotten: its
"Oublier" is disabled, the reason in its tooltip ("kind-lab est ouvert depuis ce
fichier. Ouvrez un autre contexte pour l'oublier."), and Enter does nothing; once
another context is open, it can be.

**P5. What is sent.** Before a pick: nothing reaches any cluster, no exec plugin runs,
no credential is read beyond parsing the kubeconfig files. Moving in the picker,
filtering, opening a kubeconfig file and forgetting one send nothing to a cluster (local files and memory only); opening a file (once it was
read and accepted) and forgetting one each write `preferences.toml` once, nothing else.
A pick sends exactly what a launch with `--context <name>` sends. A switch from an open
context keeps L2 (new host, then the old one stops and kills its plugin). A
port-forward request sends one GET of its
object (the one an open detail sends), for the dialog; what kubectl sends once started
is kubectl's own traffic, as for an exec. The assistant sends nothing before a pick,
and no cluster data anywhere before your first question; "Enregistrer et tester" of its
settings sends one short request without cluster data to the assistant server (C2, C3).

**P6. Kubeconfig files opened in the app.** A file opened with "Ouvrir un fichier
kubeconfig…" (P3) stays listed from one launch to the next (the author's choice,
2026-11-25). **Storage**: `kubeconfig_files` of `preferences.toml`, each the absolute path
as picked (no link resolved), oldest first, no duplicate, at most 20; written through the
`toml` serializer (a path with quotes, newlines or `]` stays a string); a path the file
cannot keep (not UTF-8, longer than 4096 bytes) holds for the run only, and so does every
file opened without a preferences file. Opening or forgetting a file never ends the first
launch (only `last_context` does), and the app never writes `settings.toml` or a
kubeconfig. **Order and precedence**: the launch sources (`--kubeconfig`, else
`KUBECONFIG`, else `~/.kube/config`, then `extra_kubeconfigs`), then the opened files in
their order; the first file that defines a name wins (context, cluster, user), so an
opened file never shadows a launch source nor an older opened file; a context of an
opened file may use a cluster or user of a launch source and the reverse, like kubectl.
An opened file is **never a source of `current-context`** (its own is ignored), and a row
it adds never carries the `current-context` chip. Exec plugins get every file read in
`KUBECONFIG`, and a context of an opened file still needs its own exec approval (the
approval names the file of its user entry); protected actions still ask for their
confirmation. On macOS and Linux, a file whose path holds a `:` is read, but no `KUBECONFIG`
can name it: exec plugins run without that list, and a shell in the terminal of the system,
a drain, a port-forward and a change made with `helm` are refused ("Argument refusé : …"),
with nothing started, since kubectl and helm would read `~/.kube/config` instead.
The sub-line counts the files actually read, each once. **Problems at launch**: an
opened file that is missing, unreadable (Desktop, Documents and Downloads may make macOS
ask once for access; refused, it reads as "Illisible"), not a regular file, too big, not
YAML or with a name twice never blocks a launch: the other files are read, the launch
rule is unchanged (P1), the file stays remembered (the app never writes on its own) and
the files box shows it with its problem; a folder is refused ("Illisible") without
being listed; when a launch source cannot be read, each opened file is checked alone
("Non lu" when it reads, "Aucun nouveau contexte" when it holds none). **Forget**: "Oublier" (or Enter on
its line) removes it from `preferences.toml` and the list, its contexts leave the picker
and the palette, the refusal line of an earlier add goes; the file on disk is never touched, nothing is confirmed (opening it
again remembers it again, at the end), and a forget never stops or changes the open
host. The diagnostic report never names an opened file. `settings.toml`
`extra_kubeconfigs` stays the way to keep files or folders by hand.

## K1 to K6: keyboard

**K1. Window keys.** These rules write the keys as an Apple keyboard prints them. On Linux and
Windows ⌘ is Ctrl, and the app writes every keycap, tooltip and sentence with the names of a PC
keyboard, in its language: `Ctrl`, `Maj`, `Entrée`, `Suppr` ("Supprimer…" is Ctrl+Suppr, and
Ctrl+⌫ does it too), `Retour arrière`, `Tab`. A button has them in one cap ("Ctrl+K"), the
palette and the sheet have a cap for each key; `esc`, `End`, the arrows and the letters are the
same everywhere.
⌘K opens the command palette and ⌘K or Escape closes it; `?`
opens the shortcuts sheet and Escape or `?` closes it; ⌘O opens the context picker
(P3), on the current context, as the context switcher does, and closes it again; ⌘⇧N opens the namespace
popover of the list shown (V3), or the palette on the namespaces elsewhere (K3); `1` to `4` show the saved views of the list shown
(V2), from the list or the sidebar (not in a text field, not under a detail); on
"Ce qui a changé" `1` to `5` show its tabs and `p` its next period (J1); on
the Overview `1` to `3` set the period of the charts, and `T` and `w` show a chart as a
table and open the main issue (O6); `b` folds and unfolds the sidebar on every screen, but
in a text field (O9);
G then I, C, P, E, O or A within one second shows "Problèmes" (the Issues screen, I1), "Ce qui a
changé" (J1), Pods, the External Secrets view or "Vue d'ensemble", as their sidebar entries do, and "Tous mes
clusters" (Z1) (any other
key ends the sequence and does what it does alone; a modifier pressed alone, the Shift
of a capital included, does not; after one second, I, C, P, E, O and A are just themselves
again); ⌘[ goes back one place (K4). ⌘0 shows "Problèmes". ⌘⌫
(Ctrl+Suppr or Ctrl+⌫ outside macOS) asks to delete the object of the open detail, or else the
selected row of a list, or the checked rows when there are two or more and the selected row
is one of them (or no row is selected) (never on Problems or the overview, never in a text
field); it only opens the confirmation popup of L8, and plain ⌫ does nothing. ⌘E (Ctrl+E outside
macOS) opens the YAML tab of the same target in edit mode (L8); nothing is sent before
its "Vérifier…" and the popup. `⇧F` asks for a
port-forward of the same target when it is a Pod, Service, Deployment or StatefulSet
(L8; it only opens the dialog, and does nothing for another kind). ⌘J opens the
assistant panel (C1) with the focus in its question field, and closes it again (the focus
goes back to the region it came from). In the detail, `o` (or `d`)
shows "Vue d'ensemble", `w` "Pourquoi" (only while the object fails: the tab is not
there otherwise, D3), `e` "Événements", `l` "Logs", `f` "Fichiers" (a Pod), `r` "Ressources" and `h` "Historique" (an Application, G7) and `v` "YAML"; the arrows move to
the next tab without asking for the chain (D3), or along a chain that stands from left to
right (R3), and `⇧Y` opens the incident report of the object, as it does for the problem highlighted on
"Problèmes" (Y1). In a list, `x` checks the selected row, ⇧↓ and
⇧↑ extend the checks and ⌘A (Ctrl+A) checks every row shown (V10); in a text field ⌘A selects
the text. Escape keeps its
meaning everywhere. ⌘K, ⌘O, ⌘⇧N and ⌘J follow the produced character (Ctrl outside
macOS); ⌘1 to ⌘4, and ⌘5 for the shells (T3), the physical key, as before; ⌘[ is the produced `[` whatever Alt and
Shift (⌥⇧( on a French Mac) or the physical key right of P (the `[` of a US layout).

**K2. Command palette.** 560 px wide, 24 px right of the sidebar and 58 px from the top
of the window, without a scrim: the page stays readable beside it, but it is inert, and a
click outside the palette closes it, as Escape does. With an empty
query it lists "Aller à" (the suggested screens: Vue d'ensemble, Problèmes, Ce qui a changé, Pods,
Deployments, External Secrets, Applications and Certificates when served, Redirections
de port while one exists or was used before in this context, with their counts and G keys) and "Actions" (Changer de
contexte… ⌘O, Changer de namespace… ⌘⇧N, Créer depuis un YAML… (protected, L8), Ouvrir un
fichier kubeconfig…, Rapport de
diagnostic…, Langue…, "Lumière : automatique", "Lumière : jour" and "Lumière : nuit", O7,
"Actuelle" beside the one in force, Raccourcis clavier `?`, and, once a context is open,
"Assistant" ⌘J, "Poser une question sur ce contexte", which opens the panel, and "Réglages
de l'assistant…", which opens its settings, C2). With a query: "Ressources", the 8 best
objects of what the app already holds (Pods, Deployments, ExternalSecrets, SecretStores,
the Secrets it watches, Argo CD Applications, Certificates, the rows of the generic
tables still loaded; the Deployments and the Applications are those of the last periodic
reading, without a state until their table is loaded, which then says alone which ones exist),
then "Actions sur <nom>" for the highlighted object, then the screens whose label matches (every
entry of the sidebar, so every kind the user can list: "Services" finds Services), "Contextes" (the contexts whose name or host holds the
query, each with its host and "ouvert" on the open one; all of
them when the query matches "Changer de contexte…"; Enter picks it as the picker does,
L2), then the actions whose label matches. Before a pick (P2) it lists the contexts
(all of them with an empty query) and the actions that need no cluster only. Matching ignores the case and the accents ("problemes" finds Problèmes) and ranks the whole name, then its start,
then the start of a word (after `-` `.` `/` `_` or a space), then anywhere, then the
letters in order with gaps; ties go to the most severe, then by name. An object has
only the actions of its kind (the model of the action bar, D1), each the one its button
or key runs: Ouvrir (↵, the
detail), Pourquoi ça échoue ? (`w`, the "Why?" of a Pod or an ExternalSecret in its list;
of an Application or a Certificate, its detail on the Why tab, R9; only for an object that fails, as the
index of the host rates it), Rapport d'incident… (`⇧Y`, an object that is part of a problem, Y1), Logs (`l`, a Pod, a Deployment, a StatefulSet, a DaemonSet,
a ReplicaSet or a Job),
Shell (`s`, a Pod; protected), Afficher les valeurs (a Secret: opens it and shows its
values; one GET, not protected, D4), Copier la chaîne
en Markdown (`y`, a Pod or an ExternalSecret: the chain is shown, then copied once it
is there), Redirection de port… (`⇧F`, a Pod after Shell, a Service, Deployment or
StatefulSet after its other actions; "port local sur 127.0.0.1", or the reason it is
dimmed), Mettre à l'échelle… (a Deployment, StatefulSet or ReplicaSet: its drawer and
the dialog of the replicas; protected, L8), Redémarrer… (a Deployment, StatefulSet
or DaemonSet; protected, L8) and Revenir en arrière… (a Deployment; protected, L8), Actualiser… and Synchroniser… (an Application),
Resynchroniser… (an ExternalSecret), Renouveler… (a Certificate), the orders of a Rollout (G11), all protected, then for every object of a listed kind Éditer (`⌘E`, a pencil icon,
"protégée · demande une confirmation"; its drawer on the YAML tab in edit mode, L8)
and last Supprimer… (`⌘⌫`, a trash icon, "protégée · demande une confirmation";
protected, L8). ⌘↵ shows the object in its
list (its footer says "voir dans la liste"): its screen, then its row selected once the
list holds it, with no drawer (Enter then opens it, V4; the filter text, the namespace
and the saved view of the list are cleared once if they hide it). Enter on an object
opens its drawer over its list the same way, but the drawer of a Secret opens over the
screen shown (the Secrets table reads the Secrets of every namespace). ⌘↵ shows a Secret
in the Secrets table, which reads metadata only (never a value), and an Event in the
Events table. ↑ ↓ move over every
row, ⇥ goes to the first action of the highlighted object and ⇧⇥ back, Enter runs the
row, Escape closes and gives the focus back where it was; the focus stays in the
palette while it is open. The highlight follows its row (its object, its action) when
the index is rebuilt and the results move; when that row is gone, the first row is
highlighted. Only the highlighted row shows ↵ (after its own keys); a disabled row
shows none. The other window shortcuts (⌘O, ⌘⇧N, ⌘[, ⌘0 to ⌘9) wait for the palette to
close; every other command chord edits its field (⌘A, ⌘⌫, ⌘←, ⌘⇧←…). Its footer says the keys
it has room for: "↑ ↓ naviguer" leaves first. "Tous les
raccourcis" in its footer opens the sheet (with the mouse: `?` types into the field);
the sheet, opened from the palette, gives the focus back where the palette was opened. Building the index and typing never send a request,
never start a watch or a LIST, and never read Secret data: a Secret is in it by kind,
namespace and name only (S1/ENG-24).

**K3. Namespace mode.** "Changer de namespace…" (and ⌘⇧N where no namespace token
shows) lists "Tous les namespaces" and the namespaces the token offers (V3); picking
one sets that namespace alone for every list, as the token does. On a screen without
the namespace token (the dashboard, the port-forwards, a detail, a kind without
namespaces, "Ce qui a changé" around a failure (J5), the rights of an account (Q4)) the
palette says "Pas de filtre de namespace sur cet écran".

**K4. History.** The places reached by navigation (a screen shown from the sidebar,
the palette or the G keys, the drawer of an object opened) are kept, the last 20; ⌘[
goes back to the last one that is not the place shown (a drawer opens again on its "Vue
d'ensemble" tab, its row selected in its list). The list that shows under an object opened
from elsewhere (V4) is not a place: one press comes back to where the object was opened from. Going
back adds nothing to the history; a context switch forgets it.

**K5. Text fields and locks.** Single-letter keys and `?` never act while the focus is
in a text field (the filter of a list, the search of the Issues screen, the search of
the logs, the path of the files, the filter of the resources of an Application, the palette field, the picker search, the question field of the assistant):
they type. In the terminal of a shell no key at all is the app's, but `⇧Esc` and ⌘5 (T3).
A field keeps every letter, however fast somebody types: a text drawn by the app before the last
letter it has read never takes the place of what the field holds.
In the question field, Enter sends, ⇧Enter adds a line, Escape closes the panel and keeps
the draft, Tab moves the focus as in any field, and the window chords (⌘K, ⌘J, ⌘O, ⌘⇧N,
⌘[, ⌘0 to ⌘4) still work. While a protected flow (the exec
waiting for its detail, the container chooser, the plugin approval, the confirmation
popup, the one of a group included until its report is closed) or any dialog (the settings of the assistant included), menu (the menu of a row
included, V9), popover of the filter row (the namespaces, the columns) or the unfolded
row of a port-forward is open, ⌘K, `?`, ⌘O, ⌘⇧N, ⌘J, the G keys, ⌘[, ⌘⌫, ⌘E, `⇧F`, `b`,
`T`, the Space that pins (O6), `x`, ⇧↓, ⇧↑ and ⌘A (V10) do nothing (the lock of the language button); they do not
open over the context picker
either. The palette never runs a protected action itself and never skips a step: its
Shell starts what `s` starts (the container chooser, the approval of the exec plugin,
the confirmation popup), disabled with the reason of the Shell button when exec cannot
run. Its "Supprimer…" sends what ⌘⌫ sends (the confirmation popup follows) and is
disabled with the same reason as ⌘⌫; so is its "Redirection de port…", which sends what
`⇧F` sends (the dialog follows), and its "Éditer", which opens the editor as ⌘E does
(its "Vérifier…" and the popup follow).

**K6. Shortcuts sheet.** About 860 px wide, centred on the window, over the scrim: three
columns, "Partout", "Listes", "Pourquoi", "Problèmes" and "Ce qui a changé" (its tabs `1` … `5`
and its next period `p`), "Objet", "Logs", "Fichiers", "Application Argo CD" (the keys of G7) and "Tous mes clusters" (`r`, Z3), and the note that the
protected actions always ask for a confirmation, even from the keyboard ("Annuler" has
the focus, and Enter alone never confirms). Its header says "fermer esc", with the same cap as
its lines. "Pourquoi"
says where its keys work (Pods and External Secrets, and the detail of an Application
or a Certificate: the generic lists have no chain) and tags `y` "une fois affichée" (it copies with the focus in the
Why tab of the drawer, not in the list); "Objet" has one line per tab,
each with its key ("Pourquoi `w`" tagged "quand il échoue": the tab is there only
then), then "Le graphique en tableau `t`" (M4), "Copier la chaîne `y`", "Retour ⌘[", the shell,
"Redirection de port… `⇧F`" (not marked protected: the sheet's mark means the
confirmation popup of L8), "Éditer ⌘E" and "Supprimer… ⌘⌫" (both protected); "Logs" has
the search (`/`, `n`, `N`), "Suivre la fin" (End) and "Erreurs seulement" (`⇧E`); "Fichiers"
has the keys of F4.
A screen reader reads a line as what it does, then its keys.
"Partout" has "Assistant ⌘J" after "Changer de namespace ⌘⇧N", then "Écrire dans le terminal
⌘5" (T3), and "Replier ou déplier la
barre latérale `b`". A group "Vue d'ensemble" lists the keys of O6: the period `1` … `3`,
"Graphique suivant ou précédent", "Déplacer le repère dans un graphique", "Épingler le
repère", "Ouvrir ce qui est marqué", "Le graphique en tableau `T`", "Problème principal
`w`" and "Relâcher, pas à pas" (esc); the same test presses them on the Overview, and `b`
in every place. "Listes" holds "Ouvrir le détail ↵", "Quitter le détail
esc", "Vues enregistrées 1 … 4", the filter `/`, "Choisir les colonnes `c`",
"Ouvrir le menu de la ligne ⇧F10 ou ≣" (V9), "Cocher la ligne `x`", "Étendre la sélection ⇧↑ ⇧↓",
"Cocher toutes les lignes affichées ⌘A" and "Tout désélectionner esc" (V10), and tags `⇧R` "pas sur Problèmes"; "Problèmes" holds "Aller à Problèmes ⌘0", its tabs `1` … `3` and "Replier
ou déplier un groupe" (← →) and "Rapport d'incident… `⇧Y`" (Y1), pressed on the Issues screen by the same test. It is drawn from one table (`shortcuts::COLUMNS`),
and a test presses every key it lists in every place it says the key works (the Pods,
ESO and Applications lists and the sidebar for the views, where each digit must show its
view, or keep it on a list with fewer; the Pods and ESO lists for
`w`; the detail of a selected row for Escape; the Why tab of the detail of a Pod
and of an ExternalSecret for `y`; the detail of a failing Pod for the "Objet"
keys (and of a running one, where `w` does nothing and `y` asks for the chain) and
its Logs tab for the "Logs" keys, its Files tab with a folder read for the "Fichiers"
ones; the detail of an Application and its two tabs for the "Application Argo CD" ones): it lists only keys that work. "Partout" has "Aller à
Problèmes" (G then I) first.

## V1 to V10: lists, saved views, tokens, the detail, search, columns, the row menu and the checked rows

**V1. A list page.** Pods, External Secrets and every generic kind (Applications and
Certificates included): the top bar (the title, the count, the saved views, then the
chips and the pill with "Protégé", L3), the filter row (the tokens, the filter field with its `/` keycap,
"Colonnes `c`", the frozen-order pill, the sort label), the table edge to edge. The
detail of a row takes the place of the list once it is opened (V4). The count is the rows the list holds ("49 870");
while a filter hides rows (the search, a saved view, the namespaces) it is the rows shown
over them ("120 / 49 870", "Affichés : 120 sur 49 870" in its tooltip). A deleted row that
the frozen order keeps greyed is in neither number. No page head, no strip of figures, no chart, no key-hint
strip, no row count repeated in the filter row: the charts are on the dashboard and in
the detail of an object (M4). A list without a row says why, once: the filter text finds
nothing (with what it looks in), the saved view holds nothing, the namespaces hold
nothing, or there is no such object; "Effacer le filtre" then takes away the one it names
(the text, the view or the namespaces), as Escape in the field or the × of its token does.
A list that holds no object at all says that there is none, whatever is picked: nothing is
hidden. Where only the namespaces picked could be read, it speaks of them.
While the first rows are read, the line over the table says how far it is and the rows to
come are drawn without a word. A list that could not be read (refused, offline, failed)
says why and nothing else: no word of loading, no row to come, no head of a table, and no count
where a zero would be a guess. The line over the table has the arrows of a reading while one runs, and only
then: a refusal has a padlock, a cluster out of reach or a failure an exclamation mark, what was
read once and is not followed a clock. When the list of a generic kind loses its watch, its failure
shows over the rows it holds, until a watch opens again.

**V2. Saved views.** The tabs of the top bar, "Tous" first, each with the count of
its rows (12 px, quieter than the label; "Tous" has none, the count is the one beside the title): Pods
"En échec", "En attente" (starting: `Pending`, `SchedulingGated`, `ContainerCreating`,
`PodInitializing`, `Init:n/m`; the Overview counts the same ones), "Redémarrés" (a container restarted at least once); External Secrets "En
échec", "En retard"; Applications "Dégradées" (`Degraded` or `Missing`), "Désynchronisées",
"En cours"; Certificates "Pas prêts", "Expirent bientôt" (expired or less than 7 days
left when the row arrived, as the severity of a Certificate); Deployments
"Indisponibles" (fewer available replicas than desired), "En cours" (fewer up-to-date);
PersistentVolumeClaims "En échec" (`Lost`), "En attente" (`Pending`: waiting for a
volume); a generic kind whose severity can say so "En échec" and/or "À surveiller"
(only those its severity can give: an Issuer and a SecretStore fail, never warn; a RoleBinding
has none, since a right is not an alarm: "Droits d'accès" says who has many, Q3); a kind with only
"Tous" has no tabs. The core filters by the view with the namespace and the
filter text, and counts the rows of every view among those of the namespace and the
filter text, row by row (`TableSnapshot::view_counts`): no request, no walk of the rows
at each publish. A view without row keeps its tab ("0") and the list says "Rien dans
« En attente »". `1` to `4` show the n-th view (not in a text field; a list with fewer
views takes the key and does nothing). A key that picks a view, a tab of a page, a period,
the version of an upgrade, the ready question of "Droits d'accès" or the level of a log gives the keyboard to the rows: no ring stays on the choice that was clicked before. A figure of the dashboard lands on its view: the
failing Pods on "En échec", the failing ExternalSecrets on "En échec", the restarts on
"Redémarrés" sorted by restarts.

**V3. Tokens.** Nothing filters a list without showing in its filter row. The namespace
token is always there: "Namespace tous ▾", the one namespace picked, or "3 namespaces";
it gets a × once a namespace is picked. A click on it (or ⌘⇧N on a list, or "Choisir…"
of the namespace cap line) opens its popover: "Tous les namespaces" on top, a search
field (it takes the focus), then one checkbox per namespace, those chosen when it
opened first. ↑ ↓ move, Space toggles, Enter, Escape and ⌘⇧N close, a click toggles;
each toggle applies at once. Closing it gives the focus back to where it was: the filter
field (the search of Issues) when ⌘⇧N was pressed in it, else the rows. Its choices are the namespaces of the cluster when the user
may list them (the host keeps a metadata-only list of the Namespaces), else the
default namespace of the context and the namespaces seen in the rows of every list;
the namespaces picked always stay choices. The namespaces are one choice for every
list: Pods, External Secrets, every namespaced kind (Events included) and the Issues
screen show the same token with the same value. Every pick (the popover, the palette,
the namespace among the facts of a detail, a namespace row of the dashboard) sends one command
per table of the host (`SetNamespace` to the Pods and External Secrets tables,
`SetKindNamespace` to the generic tables). The choice stays when another kind opens.
It belongs to the context: each pick is saved for it in `preferences.toml`, and the
context gets it back when it is opened again (or at launch); a namespace the cluster
no longer lists is dropped from it quietly. A generic kind is listed in every
namespace and the namespaces limit its rows in memory, as on the Pods list: another
namespace is no new request. Only a kind whose list of every namespace is refused
(403) or too big to watch (a snapshot) is listed in each namespace picked, one list
per namespace shown as one table; with no namespace picked, its refusal says "… dans
tous les namespaces. Choisissez un namespace pour l'y lister." with `kubectl auth
can-i list <resource> --all-namespaces`. The command of a refused list names the context
and has "Copier la commande", as the access lines (L6). On the Issues screen the namespaces keep the
issues whose cause, or an affected object they name, is in one of them, and their
recent events; the tabs count what stays, and the sidebar count stays the one of every
namespace. The host sends a cut list (its first issues, and 20 affected objects per
issue), so the namespaces and the search look among those only: no "and n more" shows,
and a tab the host cut says "Seuls les N problèmes reçus ont été filtrés : d'autres
peuvent manquer" in place of its all-clear ("Rien ne requiert votre attention…" and its
check never show there). A saved view other than "Tous" shows a "Statut" token whose × goes back to
"Tous". The filter text is in its field (Escape clears it). Picking other namespaces
keeps the saved view, on every list (the generic table of a kind included), and a
context switch sends the namespaces of the new context, and the views of the Pods and
External Secrets lists with their filters, to the new host (L2): the tab, the token
and the rows always agree.

**V4. The detail.** The detail of an object (D1 to D8) opens in the place of its list, as
a page; it is the only layer of the detail (no peek, no panel beside the rows). The code
still calls it the drawer. A click on a row selects it and opens its detail, and so do
Enter (or `d`), a double click on the row and a click on its name; `l` opens a Pod or a
workload on its Logs tab (D7), `w` a Pod or an ExternalSecret on its Why tab. The list is
not drawn under it: its filter, its saved view, its checked rows (V10) and its scroll stay
as they were. The back arrow at the left of the name, or Escape, goes back to the list,
the row still selected and on screen; the next Escape clears the checked rows, then the
filter. j/k in the Overview or the Events tab go to the next and the previous row of the
list, without coming back to it: the tab stays, the list keeps up so that the way back
lands on the row of the object shown. On the other tabs they are the keys of that tab; in
a detail opened from Issues, the dashboard or the port-forwards they do nothing. The
detail is the region of ⌘4, of ⌘2 (it stands in the place of the list) and of Tab.
Everything that opens an object (the palette, the Issues screen, a node of a chain, a
link of "Liés" or of a message, the dashboard, a CronJob for the Job it was asked to run)
opens its detail in the place of the list of its kind when it has one: Escape then shows that list, its row selected once the list
holds it (the filter text, the namespace and the saved view are cleared once if they hide
it, never those the user sets meanwhile; a kind listed in each namespace picked alone, V3,
gets the one of the object beside them, since the list of every namespace may be refused);
without such a list the detail takes the place of the screen shown, and Escape goes
back to it, and so does a Secret (its list would read the Secrets of every namespace; its
detail reads that Secret alone). A detail that no list keeps up to date is read again while
it is open (D6). A detail opened by a click on a row ignores clicks for
500 ms, so the second click of a double click on the row cannot press what the detail
shows under the pointer.

**V5. What a selection may cost.** Moving the selection (a click, j/k, a view, a token)
sends `Select`, and, while a detail is open (j/k in it, V4), the detail of the new row
(`OpenDetail`). For a row of the Pods or External Secrets list the core
builds it from its own state: it goes at once, and the only request is the list of its Events, once
the selection rests for 250 ms (D6). A row of
a generic table (an ExternalSecret listed with the custom resources, an Application, a
Certificate, any other kind) is a GET to the cluster: j/k wait until the selection rests
for 250 ms (`FOLLOW_DEBOUNCE`) and then send one `OpenDetail`, for the row where they
stopped, never one for each row passed over; a click or Enter sends at once. The index
of what the host holds is kept up to date while a detail is open (memory only, as the
palette's). Without a detail, a selection sends `Select` alone. A selection never starts
a watch or a LIST that `Select` alone did not, and never asks for the chain of a Pod.
The Secrets whose metadata is watched (the interest of the engine) stay what they were:
the namespaces that hold ExternalSecrets, the namespace of the selected Pod (`Select`
of a Pod always made it interesting, so that its chain is ready: one namespace at a
time, replaced by the next selection, metadata only, never cluster-wide, S1/ENG-24),
and the namespace of a chain asked for (`w`). The External Secrets list keeps asking
for the chain of its selected ExternalSecret (its namespace already holds
ExternalSecrets; the cause banner of its detail reads it). The detail of an Application
or a Certificate shows the summary lines of its kind (health and operation messages,
Ready message, issuer) once it is read.
`tests/app/drawer_live.rs` walks the Pods list (a namespace with ExternalSecrets, the
namespace of the testkit with none, every namespace), the External Secrets list and a
generic table of ExternalSecrets in a namespace the engine does not watch (one read per
stop of the selection).

**V6. The cause banner.** The Overview of a Pod or an ExternalSecret
starts with the cause banner (D4), drawn only from a chain the app already holds for
that object (the last chain the core sent, when it starts there) that found an anomaly.
With no such chain there is no banner until the user asks for the chain (`w`).

**V7. Links in messages.** A shared helper (`crate::linkify`) turns a name in a raw
message into a link to its detail when it names an object the app holds (the index of
what the host holds, the nodes of the chain shown): a kind word followed by a name
(`Secret payments/db-credentials`, `secret "db-credentials"`, resolved in the
namespace of the object, then cluster-wide), or a `namespace/name` when exactly one
kind was named before it in the same sentence. Anything ambiguous stays text.

**V8. Search and columns.** The filter field (`/`) has the same rules on every list
(Pods, External Secrets, every generic kind) and on the Issues screen (`kd_api::search`).
The text is cut into terms at the spaces; every term must match, in any case. A plain
term matches the name, the namespace, the status and every column the list can show,
shown or hidden (the Pods: node, ready count, restarts, never the CPU and memory; the
External Secrets: state, store; a generic kind: every cell of the server but the times), and also a label key.
The state of an ExternalSecret matches as the table shows it, in the language of the UI
("échec" or "retard" in French; the UI sends the words of its State column with the
filter), and by its English name (`failing`, `late`, `synced`, `unknown`).
`key=value` matches a label exactly (any case), `key=` a label with an empty value.
Pods and ExternalSecrets carry their labels for it (metadata only); a Secret row never
carries more than its metadata. The core parses the text once per change and matches
each row once per update, never at a render. On Issues a term matches the title, the
area, the kind, state, name and namespace of the cause and the objects an issue names
(an issue has no labels); Escape clears the field. "Colonnes" (or `c` in the rows)
opens the column chooser of the list (not under a detail, which hides the list): "Colonnes par défaut", the name (always shown,
it cannot be hidden), then one checkbox per column; ↑ ↓ move, Space toggles, Enter,
Escape and `c` close, a click toggles, each toggle applies at once. The default columns
are every column of the Pods and External Secrets tables, and the priority-0 columns of
a generic kind (with its namespace when several namespaces show), with CPU and Memory on
the Pods and the Nodes once they are measured (M2). The choice is kept
per list for the session, across a context switch; it is not saved in a file yet. A
hidden column gives its room to the others; the search still reads it.

**V9. The menu of a row.** Every row of every list (Pods, External Secrets, every
generic kind) ends with "⋮" ("Actions sur <nom>"), seen on hover, on the selected row
and while its menu is open; so does every row of the Issues screen whose cause the app
can open (the menu of the cause). A click on "⋮", a right-click on the row, or ⇧F10
(or the context-menu key) on the selected row (on Issues, the issue highlighted) opens
the menu of that row; "⋮" of the same row, a click outside, Escape, Tab or ⇧F10 again
close it, and the focus goes back to the rows. Its items come from the model of the
action bar (D1): the actions of the bar of the object but "Supprimer…" ("Logs",
"Shell", "Redirection de port…", "Mettre à l'échelle…", "Redémarrer…", "Revenir en arrière…", "Actualiser…",
"Synchroniser…", "Resynchroniser…", "Renouveler…", "Éditer"), with the same gates and the same disabled reasons
(tooltip and accessible description; on the greyed row of a deleted object, V10, they are dimmed,
and their keys say why, as on the page of that object: "Cet objet n'existe plus"), then "Copier le nom" and, on the Pods and
External Secrets lists and on an issue whose pane shows the chain of its cause,
"Copier la chaîne", then "Supprimer…" last, after a separator, in the danger style. An
item runs what the button of the bar runs: "Logs" opens the detail on its Logs tab,
"Shell" starts the exec flow of `s` (the container chooser, the plugin approval, the
confirmation popup), "Éditer" opens the detail on its YAML tab in edit mode,
"Mettre à l'échelle…" opens the dialog of the replicas,
"Redirection de port…", "Redémarrer…", "Revenir en arrière…", the actions of an operator and "Supprimer…" only ask the host (its
dialog, its confirmation popup of L8: nothing changes in the cluster before it);
"Copier le nom" copies the name; "Copier la chaîne" selects the row, shows its chain
(the Why tab of its detail, the pane of the issue) and copies it once it is there. Everywhere
in the app, "Copié" and "12 noms copiés" are said once the clipboard has the text: once, next to
the button when it has a place for it, else in a toast (a name, a YAML, a chain copied from a tab
that does not show it). A copy that fails says so in a toast. The banner of a write that failed stays
under these toasts. Only the terminal copies without a word (T3).
Opening the menu does not select the row; the issue pane lying over the issues (under
1 280 px, I5) closes (it would cover the end of the rows). One menu is
open at a time in the app: opening it closes the "⋯" menus of the detail and of the
issue pane, the popovers of the filter row and the
menus of the sidebar foot, and opening one of those closes it. ↑ ↓ (j k), Home and End
move its cursor (a disabled item can hold it; Enter does nothing there), Enter or
Space runs the item; the window shortcuts are held while it is open (K5). The menu
reads no Secret value: "Afficher les valeurs" stays in the detail of the Secret (D4).
On a checked row, when two or more are checked, the menu is the one of the group: how many
are checked on its first line, then the actions of the bar (V10) in the same order. On a row
that is not checked it stays the menu of that row alone.

**V10. Checked rows and group actions.** Every row of every list (Pods, External Secrets,
every generic kind; not Problems, not the overview) starts with a box, seen on hover, on the
current row, and on every row once one is checked. The box of the header checks every row
shown, or unchecks them when they all are; it shows none, some or all. The current row (the
cursor, the detail) and the checked rows are two things, drawn in two ways: the current row
keeps its wash and its ring, a checked row has a filled box and a light wash of the
accent. A click on the box toggles the row and moves nothing else: it never opens the detail;
⌘click on a row (Ctrl+click outside macOS) does the same; ⇧click gives the rows between the
last one toggled and this one the state of the last one (it toggles this one alone when there
is none, or when that row left the list); a plain click selects the row as before and keeps
the checks. `x` toggles the current row, ⇧↓ and ⇧↑ extend from it (going back unchecks), ⌘A
(Ctrl+A) checks every row shown, Escape in the list clears the checks before it clears the
filter. None of these keys acts in the detail.
The checks belong to one list. They stay when the filter, the view, the namespaces or the sort
change, and the bar then says how many are hidden. They go away with a context switch, an
identity change, or when another kind opens. An object that goes away, or comes back under the
same name with another uid, loses its check. While a row is checked the order is frozen (new
rows at the end, deleted rows greyed, without a box), so no row moves under the pointer.
While at least one row is checked, a bar floats at the bottom centre of the list: "12 Pods
sélectionnés" ("dont 3 masqués par le filtre"), the actions of the kind, "Copier les noms" (one
per line, in the order of the list, the hidden ones last), "Supprimer…" last in the danger
style, and a cross that clears. The list keeps room for it: the last row scrolls clear of it,
no key leaves the current row under it, and a toast goes above it. A click never scrolls the
list. In a narrow list its words give way before its numbers: how many are checked, how many
are hidden and "Supprimer…" never go. Tab goes from region to region and not into the bar: from
the keyboard, its actions are ⌘⌫, Escape and the menu of a checked row (⇧F10). The actions:
"Redémarrer…" (Deployment, StatefulSet, DaemonSet); "Mettre à l'échelle…" (Deployment,
StatefulSet, ReplicaSet, one count for all); "Cordonner…" and "Décordonner…" (Node);
"Déclencher…", "Suspendre…" and "Reprendre…" (CronJob); "Actualiser…" and "Synchroniser…"
(Application); "Resynchroniser…" (ExternalSecret); "Supprimer…" (every kind). Drain, renew,
shell, logs, edit and port-forward take one object. With one row checked, an action is the one
of that object (L8). With two or more it is a group action (L8), and so are ⌘⌫ and the menu
(V9) of a checked row; on a row that is not checked, they act on that row alone. The gates are
those of the single action (offline, identity not confirmed), with the same reasons. Above
1 000 checked rows the actions are dimmed with the reason; "Copier les noms" is never dimmed.
Under a detail the list and its bar are not drawn; the checks stay for the way back.

**Focus.** The keys of the window are read on `.app`: every focus move checks that its
element is still in the page and falls back on `.app` (never `<body>`); an overlay
that closes without saying where the focus goes (the palette, the sheet, a menu, a
detail, a dialog, the table of the dashboard) gives it back to the region of the state. When
two elements ask for the focus, the last one that asked has it. A button dimmed with a reason
of L8, or only while what it started runs, keeps the focus and ignores the clicks
(`aria-disabled`, never `disabled`: the webview takes the keyboard from a disabled button). A
button that goes away as it is clicked gives it away first: the × of a token and "Effacer le
filtre" to the rows, "Envoyer" and "Arrêter" of the assistant to its field, any other (the × of a
toast, "En lire 20 de plus", "Réessayer") to its page. The issue pane docked and
over the issues is one element whose class changes at the breakpoint: a resize
across 1 280 px keeps the focus in it (and asks for it again). A list drawn again (back
from a detail, back from another screen) scrolls back to the offset of its
state, so its selected row is on screen.

## D1 to D8: the detail and its logs

**D1. The top line: the way back, the name, the actions.** The detail (V4) starts with one
line: the back arrow (Escape), the name (D2), then the actions of the object. The top bar
above it stays the one of the list: its title, its count, the state chips and "Protégé";
the saved views go with the list. ⌘[ goes back one place (K4): the detail of the object
opened before it (on its Overview), then the list with the row still selected. The
actions of the object (one model for the detail, the menu of a row, the palette and the keys:
`crate::actions`) are the buttons of its kind, then "Éditer `⌘E`" (a pencil icon: the
YAML tab in edit mode, L8) and "Supprimer… `⌘⌫`". A Pod has "Logs
`l`" (off its Logs tab), "Shell `s`" (protected: the same flow as everywhere) and
"Redirection de port… `⇧F`"; a Service, a Deployment or a StatefulSet has
"Redirection de port…" (its dialog lets the user pick the port; each declared port also
has its own "Rediriger…" in the Overview, D4). "Redirection de port…" only opens the
dialog of L8. A Deployment, a StatefulSet, a DaemonSet, a ReplicaSet or a Job has "Logs
`l`" first (the lines of its Pods, D7). A Deployment, a StatefulSet or a ReplicaSet has "Mettre à
l'échelle…", a Deployment, a StatefulSet or a DaemonSet "Redémarrer…", and a Deployment "Revenir
en arrière…" (L8), before "Éditer"; so
have an Application "Actualiser…" and "Synchroniser…", an ExternalSecret "Resynchroniser…"
and a Certificate "Renouveler…" (L8); an Application goes back to a version from its
"Historique" tab (G6), not from the line. A Rollout has "Logs `l`", then the orders of where
it stands (G11). "Supprimer…", with a trash icon and its label in
critical text, is on every object of a listed kind (an owner of the chain has none):
protected, it only opens the confirmation popup of L8. "Afficher les valeurs" of a
Secret stays in its Keys section (D4), not on the bar. A button that cannot run
("Redirection de port…", "Mettre à l'échelle…", "Redémarrer…", "Éditer" or "Supprimer…" without a confirmed identity or offline,
or refused by the host for this object, or the object is gone: "Cet objet n'existe plus") is dimmed, its reason its tooltip and the
accessible description of its button, not a line of the bar. Shell is dimmed for the same reasons but
one: offline it stays, and opens kubectl in the terminal, which says it itself (T1). "⋯" ("Copier le nom",
"Copier la chaîne `y`" where a chain applies) ends the line. The line never wraps: the
actions it has no room for go into "⋯", above the copies, each with its key and its
reason: those of the kind first, from the right, then "Éditer", then "Supprimer…"; a long
name leaves room for them down to 300 px and is cut in its middle. The protected buttons ignore clicks for 500 ms
after the detail opened or moved to another object. Escape closes the "⋯" menu first (wherever the focus is: the search of
the logs keeps its text), then the detail; while the menu is open the window keys wait
(K5); a press in the detail, the search or the container selector closes it, and so
does the focus leaving the detail (Tab, ⌘1…⌘4, a click on the sidebar): the menu never
holds the window keys from a region the user left. The "⋯" menu of the issue pane
closes the same way when the focus goes to the sidebar or a detail.

**D2. The header.** The name, whole in its tooltip, the freshness badge beside it when the
source is not live, then one line of facts: the status ("CrashLoopBackOff · 38
redémarrages" for a Pod that restarted), "Pod dans payments" (the namespace is a button:
the list of the object with the namespace of every list set to it, as the token sets it,
V3; none for a cluster-scoped object), "Node kwok-node-4307", "Prêts 0/1", "Créé il y a
2h 41m" (an ExternalSecret: its store, its Secret, its last sync; a Secret or a ConfigMap:
its key count; any kind: its namespace and its age), and "Terminating" once it is being
deleted (B1). It is the same on every tab. A Certificate has two badges, the ones of its row, whether
its list is under it or not, once it was read: "Prêt" in green, "Pas prêt" and "Prêt · inconnu" (its
Ready is unknown or absent) in red, then when it expires, red under 7 days and amber under 30.

**D3. The tabs.** "Vue d'ensemble", "Pourquoi", "Événements" with their count, "Logs"
(a Pod; a Deployment, a StatefulSet, a DaemonSet, a ReplicaSet or a Job: the lines of its
Pods), "Fichiers" (a Pod, F1), "YAML". An Application has "Ressources" and "Historique",
each with its count, before "Événements" (G1); a Rollout has "Analyses" there (G10), and an
ApplicationSet "Applications" (G14). "Pourquoi" is there only while the object fails, and only on a Pod, an
ExternalSecret, an Application or a Certificate: a Pod or an ExternalSecret that the
app rates failing, or whose chain held by the app has a cause; an Application or a
Certificate whose "Why?" has a cause. A Pod between two crashes fails too: one of its containers
runs again less than 15 minutes after a crash, as in its "Why?" and in the problems (I3).
The tab and its dot stay then, while the Status keeps the word of the cluster, "Running". It then
carries a red dot, named "En échec". A
Service, an Ingress and an HTTPRoute always have it, since only following a request says
whether it stops; its dot is lit by a proven problem only (W4). An object that is being
deleted has it too, whatever its kind; its dot is lit when something broken keeps it (B3). A
HorizontalPodAutoscaler, a ScaledObject and a ScaledJob always have it as well; a Deployment, a
StatefulSet, a ReplicaSet and a Rollout once an autoscaler drives them or once they lack Pods, a
Pod once it waits for room on a Node; the dot is lit by something broken and proven only (A3). A
Why tab the user is on stays until another tab is picked (without its dot once the
object recovers). The other kinds have no Why tab: their owners, children and the
relations of their group are in "Liés" (D5). Overview and Events send nothing by themselves: they
show what opening the detail read (D6);
YAML GETs the object once while its tab is open (a refusal comes with the `kubectl auth can-i`
command that checks it and "Copier la commande"; a Secret in full; on a 403 the
metadata the app already holds, with no other GET, and the note "Metadata seulement :
ce compte ne peut pas lire les valeurs de ce Secret (403)"; for a Secret whose values
were shown, once more when the host hides them because the Secret changed or the
connection ended (the full text is dropped first); once more after an edit is applied,
or on "Recharger" of its editor, L8); Logs opens its log session the first
time; Why asks for the chain of a Pod or an ExternalSecret (`RequestChain`), which
widens the Secret/ConfigMap watches to the namespaces of the chain. So Why asks only
when the user picks it (`w`, a click, "Voir la chaîne", "Copier la chaîne" without a
chain held): the arrows pass over it without asking, and the tab then offers "Voir la
chaîne `w`" (Enter or `w` asks). "Fichiers" does the same (F2). "Copier la chaîne" on an object with no Why tab asks
for its chain without changing the tab, and copies it once it is there. The "Why?" of
an Application or a Certificate (R9) reads its detail and asks for nothing; the one of a
Service, an Ingress or an HTTPRoute is read when the detail opens (W2), and so are what keeps an
object that is being deleted (B6) and the road of a scale-up (A8). The tab
draws the shared "Why?" (R9): a chain over the whole page, a rail in a column of 640 px at
most, so that its lines stay readable.

**D4. Overview.** Two columns, the right one 330 px (`--detail-side-w`), on a page of
900 px or more; one below. First, across the page: the cause banner (the sentence of the cause as its title, the chain in one line ending with
"ce Pod", "Voir la chaîne `w`", "Copier la chaîne `y`"), drawn only from a chain the
app already holds for the object (V6), then, when the object fails, "Ce qui a changé juste
avant" (J5), then "Consommation" (M4) of a Pod, a Node or a
workload. Then "Conteneurs" (name, image in mono, the state at
the right in its tone, "en attente · CreateContainerConfigError", the last termination,
the raw message with the names of the objects the app holds as links, V7, its CPU and
memory, M3, and its ports); or the key fields of the kind ("Synchronisation" of an ExternalSecret, the
provider of a store, the keys of a Secret with "Afficher les valeurs", the fields of a
generic kind); "Ports" for a Service (its `spec.ports`), a Deployment or a StatefulSet
(the container ports of its Pod template, each with its container): one row per port
as kubectl writes it ("http 80→8080/TCP", then "nodePort 30080" when set), with
"Rediriger…" on a TCP port (L8; it ignores clicks for 500 ms after the detail opened,
and is dimmed with the reason of "Redirection de port…"); a port whose forward reconnects
has the two arrows of a sync in place of the dot, its address and "Arrêter", and under
them "Reconnecting 42s" and the last reason; the ports of a container of
a Pod have the same rows;
"Ressources à regarder" and "Dernières versions" of an Application (G7);
"Conditions" (the type, a status dot, the reason, the time; the message of a
condition in its bad state under it, True (`DisruptionTarget` of a Pod that is evicted) or False,
red, but `PodResizePending` for the reason `Deferred`, amber: the Node tries the new size again by
itself, where `Infeasible` never fits,
and any other in its tooltip, when the app keeps it: not for the good conditions of a Pod, of an
ExternalSecret or of a store; "[redacted]" in
place of what looks like a token, as in the message of an event; a condition that only says where the object is, not how it goes, has no
tone and its message in its tooltip: `Paused` and `Active` of KEDA, `Unused` of a claim,
`Suspended` of a Job, `Issuing` of a Certificate, `ScalingLimited` and `ScaledToZero` of an autoscaler; the tooltip
of every condition has its whole type, then its message; no section for a kind that has no conditions, a ConfigMap, a Secret, a ServiceAccount…); "Versions" for a Deployment (below); "Derniers événements" (the 3 newest, "Tous (n)"
opens the Events tab; the count column as wide as its widest count in the language
shown; a message on one line, whole in its tooltip). The Events tab draws every event
in the same rows, each message whole, wrapped, whatever the kind: those read when the detail
opened (D6), and those a watch brought since. The newest is first in both; the kubelet writes
whole seconds, so within one second the last one written comes first, also when it had already
happened before. Until they are read, it shows the ones the app already
knows (the warnings, and the events of an ExternalSecret). A read that failed keeps the ones known
and says so over them: "Impossible de lire les Events : accès refusé" for a refusal, "Impossible de
lire les Events (read.failed)" for anything else, with "Réessayer", dimmed offline with the reason:
it reads them again. "Aucun événement" is said only once they were read;
before, "Les événements n'ont pas encore été lus". The key fields of a generic kind leave out what the detail shows elsewhere (its
kind, in the line of facts; the sync and health of an Application in the
line of facts; a condition in the Conditions section; the ports of a Service in its
Ports section; the API version of a Rollout or of an ApplicationSet, which have no other key
field, in "Propriétés") and set prose (a message) in the
UI font, names, versions and dates in mono; a flag says "oui" or "non" and a time is written
as everywhere in the app, as in the conditions. A duration that somebody chose (a refresh interval,
the pause of a step, the window of an autoscaler, a grace period) keeps its units, "1h" or "1h30m",
and is never rounded as an age is ("60m"). The type and the number of keys of a Secret are
among the facts. A CustomResourceDefinition has a button to the table of its kind, by the name of its
entry in the sidebar ("Ouvrir le tableau des SecretStores"). Then (on the right in two columns): "Liés", "Propriétés" (the fields
shown nowhere else: the creation is in the meta line, its date in its tooltip; no
section when none is left), "Labels" (mono chips) and the annotations, each only when
there are some.

*Versions.* The host reads the ReplicaSets of the Deployment open in the detail, and again
when the Deployment changes, 3 s apart at least. One row per version it keeps (50 at most,
then how many more), the newest first: its number, "actuelle" for the one it runs, its
ready Pods ("1/3 Pods", or "aucun Pod"), its age, its images in mono, and its
`kubernetes.io/change-cause` when somebody wrote one. Under each other version,
"2 changements" unfolds what going back to it changes in the Pod template (one version at a
time), and "Revenir à cette version…" opens the popup of L8 (it ignores clicks for 500 ms
after the detail opened, and is dimmed with the reason of "Revenir en arrière…"). Two
amber lines come first when they apply: Argo CD manages the Deployment, so it would undo a
rollback; its rollout is paused, so Kubernetes rolls nothing back (the buttons are dimmed).
A refused read is a banner in the section ("Lecture de ReplicaSets dans payments refusée (403)"),
with its `kubectl auth can-i` command and "Copier la commande".

*Secret values.* The "Clés" section of a Secret (one the engine holds, or one opened
from the generic Secrets page) has one button in its heading: "Afficher les valeurs".
One click sends one GET of that Secret; there is no confirmation and no timer. The
button ignores clicks for 500 ms after the detail opened, so the click that opened it
cannot show the values. While the host reads, the button says "Lecture des valeurs…".
Then every key of `data` shows its value in place, sorted by key: UTF-8 text as text,
any other bytes in base64 with a "base64" tag and a note. Each key has "Copier": on
macOS the value goes to the clipboard marked concealed and is cleared after 30 s
("Copié · le presse-papiers sera vidé dans 30 s"); elsewhere it is a plain copy
("Copié · pensez à vider le presse-papiers"). "Masquer" hides the values. They are
hidden too when you leave the Secret (another object, no detail; a tab change keeps
them), when the connection ends, and when its `resourceVersion` changes or it is
deleted ("Le Secret a changé : valeurs masquées", and the button again). A Secret
without data says "Ce Secret ne contient aucune valeur". A 403 is a red banner in
place, with the user, the `kubectl auth can-i get secrets --namespace <ns> --context
<ctx>` command and "Copier la commande"; offline, the banner says so. The button is in
the detail of the Secret only, never in a list, a menu or the palette's list. The values are never given to the assistant (C3).

**D5. Related objects.** One line per object: its kind, its name as a link that opens
its detail (through the history, so ⌘[ comes back), its state at the right in its tone and in the
word of its own page ("Pas prêt", never "Ready=False"), as in the results of the palette.
They come from what the app already holds, and follow it while the detail is open, as every number
that is counted from it (the endpoints of a Service, the Pods of a Node), with no request: for a Pod
its owner (and the Deployment above a ReplicaSet when the index of what the host holds has it), the
Secrets and ConfigMaps it references (env, envFrom, volumes, image pull secrets) with the
ExternalSecret that writes such a Secret, its ServiceAccount and its Node; for an
ExternalSecret its store, the Secret it writes and the Pods that use that Secret; for a store
the ExternalSecrets that read from it, by their main store or by the one of an entry (`ns/name`
for a ClusterSecretStore); for a generic kind its owners, children and the relations of its group (how each is
related, "Propriétaire", "Enfant" or the label of its group, in the tooltip of its
kind), a Rollout the workload its `workloadRef` names and the Services of its strategy (its
ReplicaSets and their Pods are in "Versions"); for any other its owner. When two API groups
have a kind of the same name, the link opens the one the reference names (its `apiVersion`). A state comes from the chain the app holds (its node label and tone), else from
the index of the host (memory only, kept up to date while the drawer is open). The kind column is as wide as the longest kind shown (a kind name is never
cut below 140 px); the names fit the column the layout uses (330 px in two columns, else
the width of the page), counted in the letters of the font they are drawn in, so that a cut
name never overflows its box; when a name and its state do not fit on one line, the
name is cut in its middle, then the state goes under it, whole. In `ns/name` the name gives way
first, and the `/` stays. With nothing to show: "Aucun objet lié connu". A Secret is a name and a
link, never a value. 12 lines at most, then "n de plus".

**D6. No new request.** Opening a detail and moving between its tabs sends what the
same moves sent before the Triage detail: `OpenDetail` (built by the core from its own
state), `RequestYaml` on YAML (one GET of the object), the log session on Logs,
`RequestChain` on Why when picked (D3), `CloseDetail`. The eyebrow, the meta line,
the banner, the related column and the linkified messages read only what the app
holds. Opening a related object sends what opening it from its list sends, and shows
that list first (V4), which lists its kind as its page does when it was not shown
already; a Secret opens over the screen shown instead, so opening it never starts the
list of the Secrets of every namespace: only its metadata GET is sent, unless the app follows
the Secrets of its namespace already. The Events of an object the
app watches (a Pod, an ExternalSecret, a store, a Secret or a ConfigMap it holds) are read once its
detail has been open for 250 ms, then again when a watch brings one about it, as those of any other
kind: one list of its uid (of the hash of its file for a static Pod, by which the kubelet names it),
all the pages, one at a time, every 2 s at most. Those of a Node are asked by its kind and its name:
its kubelet writes that name in place of the uid, the controllers write the uid, and one list has
both. "Pourquoi ?", the problems, the assistant and the
incident report do not use them. The object of the
generic browser open in the detail is read again when its row changes in the watch of its
list (one GET and its Events, one at a time, every 2 s at most), so that every tab follows
it; what was read stays shown meanwhile. While no watch has its row (a Secret opened
over another screen, a kind that has no list, or whose list is refused or too big to watch), it is
read again the same way every 10 s, and what follows a row follows that read: the values of a Secret
go when it changes. So is an object that a failed read left unread, or older than its
row. Not while offline, nor once it is gone, refused or too large, and it stops with the detail. Refused (403), the badge
of the header says so (D2): "non lisible (403)". A Secret
is always read in metadata form. Gone from the list, the detail says when, and keeps its
last content, greyed, as the one of a Pod does. It says it once, under its header, whatever the
tab: the chain of "Pourquoi ?" does not say it again there. An object
opens whatever its name holds that a path can carry (`system:node`), though its delete is
refused (L8).
"Afficher les valeurs" and the YAML tab of a Secret each send one GET of it in full
(the YAML tab once more after such a hide). A YAML that could not be read says so, with its code,
and "Réessayer", dimmed offline with the reason, when another try may give it: the read failed, the
network cut it, the API slowed it down or refused the credentials (401). A right that misses or an
object that is gone has no such button. Opening a Service, an Ingress or an HTTPRoute
also reads what stands on the way of a request (W2). Opening an object that is being deleted
reads what keeps it (B6). Opening an autoscaler, an object of KEDA, a workload or a Pod that waits
for room reads the road of its scale-up (A8).
`tests/app/detail_live.rs` checks it on the fake cluster of the testkit (the S1 Pod, a Pod
of a namespace without ExternalSecrets, the S1 ExternalSecret, each through Overview →
Events → YAML → Overview, → and ← over Why (over Events for the running Pod, which has
no Why tab), then a related Secret).

**D7. Logs.** The toolbar, left to right: the container (init, sidecar and ephemeral
containers marked), "Actuelle | Précédente" (Précédente by default for a restarted
container that waits; off, with "Pas d'exécution précédente : app n'a pas redémarré",
for a container that never restarted), the levels "Tous | Erreur n | Avert. n | Info n"
(a count of four digits and more in short, "1,4k", the exact count in the tooltip:
"1 428 lignes"), the search with "3 / 9" and ↑ ↓ (never under 260 px, so that the text
keeps at least 120 px with a count of four digits, "4 / 1 428", in every language at
1 440 px; the toggles go to a second row first), then the toggles that show their
state: "Horodatage", "Retour à la ligne" and "Suivre" drawn as their icon, on a wash while
they are on (their name in their tooltip and for assistive technologies), "En pause" (on while the
stream is paused; a click pauses or resumes it), and the download. The state line under the toolbar shows only what needs
words: connecting, not started yet, paused, cut ("Reprendre", with what the cluster said when it
answered with an error, as for a kubelet it does not reach: "remote error: tls: internal error"), the
current run ended ("Reprendre"), a failure with its action and code (a refusal: the `kubectl auth can-i`
command that checks it, with "Copier la commande"; a log that the cluster does not give for
another reason, as the one of a Pod its Node turned away: "Échec de la lecture (HTTP 400)", the
sentence of the kubelet, `read.failed` and "Réessayer", as for a YAML, dimmed offline with the
reason), and the lines a full buffer dropped;
a live stream and a previous run read to its end draw none (a previous run always
ends: no "Reprendre", nothing to follow or pause). The level of a line is read once,
when it arrives: its own level first (a padded level column, ` WARN` after an `ERROR`,
keeps its own; an indented line reads only a level word at its start, never a
`level=` or a JSON field of the source code a traceback quotes): a level word near the
start (`ERROR`, `ERR`, `EROR`, `FATAL`, `FTL`, `PANIC`, `PNC`, `DPANIC`, `SEVERE`,
`CRITICAL`, `CRIT`, `ALERT`, `EMERG`, `WARN`, `WARNING`, `WRN`, `INFO`, `INF`, `DEBUG`,
`DBG`, `TRACE`, `TRC`, cut at a `:` or a `/` as Celery's `ERROR/MainProcess`; ASP.NET
Core's `fail:`, `crit:`, `warn:`, `info:`, `dbug:`, `trce:` at the start: first
in capitals, followed by a colon, or bracketed; later only after a date, a time, a
zone, a pid, a bracketed word, a bracketed timestamp with a space, a separator or a
logger name between separators, in capitals or bracketed, or in any case right after a
time; a channel and its level, `production.ERROR:`), logfmt `level=` (outside a quoted
value), JSON `"level"`, `"severity"` or `"log.level"` (a word, or a Pino/Bunyan number:
50 error, 40 warning, 30 info), a klog prefix (`E1118`); the header of an uncaught
crash is an error whatever came before: `Traceback (most recent call last):`,
`Exception in thread`, the Go runtime's `fatal error:`, a Rust `thread 'main' panicked
at` (and its message on the next line), net/http's `http: panic serving`. A line
without a level of its own takes the level of the line before when it continues it
(white space, `at `, `Caused by:`, `...`), or, after an error or a warning, when it
belongs to a stack trace (an exception header, `During handling of the above
exception…`, the lines of a Go panic or of zap's stack traces, a frame named without
its arguments `main.main` included, the `panic({…})` frame of a re-raised panic, Rust's
`note: run with RUST_BACKTRACE=1`, Node's `Node.js v20`, a blank line). The counts follow the buffer (a line in adds one, a line the ring drops
takes one away). `⇧E` shows the errors only, or every line again, and moves to the first
match among the lines shown, as a click on the control does. The level filter combines
with the search: "3 / 9" counts the matches among the lines shown. A line: its time in
`--text-3` (Horodatage), its level word coloured (error red, warning amber, info
`--text-3`), its text; every match highlighted, the line of the current match
washed. Rows are 22 px (`--log-line-h`): off "Retour à la ligne" one
row per line and the pane scrolls sideways (a new line leaves it there); on, long lines wrap like a terminal, at the
last character that fits (spaces included), so that the rows of each line follow from
its own width: its columns are read once when it arrives, and a hidden probe row
measures the width of the text column and the advance of a character (mono, CJK,
emoji) when it changes. The top of every line is known: `n`/`N`, `⇧E` and a level
click put the match a third down the view whatever the lines before it, scrolling
never jumps, and the line read stays in place when the width, "Horodatage" or "Retour
à la ligne" changes, when a full buffer drops its oldest lines and when those of another
Pod come above it; a view that follows goes back to its end when one of these, the level or the
height of the view changes. Scrolling up stops following and shows "12 nouvelles lignes · reprendre
End" at the bottom right, counting only the lines the level filter shows; End or a click
follows again. A previous run read to its end shows the pill only for lines that came in
after the scroll.

*The logs of a workload.* The Logs tab of a Deployment, a StatefulSet, a DaemonSet, a
ReplicaSet or a Job reads all its Pods in one list, in time order; the lines of one Pod
never change their order, and a line takes its level from the line before it of the same
Pod. Its Pods are the ones the app already watches (no request finds them). The toolbar
starts with the Pod: "Tous les Pods (3)", or one of them by its full name (its end always
visible when it is cut), which reads that Pod alone, as its own Logs tab does; the
containers are those of the Pod template and of the Pods, once each, and "Précédente" is
off when no Pod restarted that container. Each line names its Pod between its time and
its level: the random end of its name (`k2x9p`), the whole name for a StatefulSet
(`db-0`), 14 characters at most, the end kept, the full name in the tooltip; the name is
brighter on the first line of a Pod than on those that follow it, and never coloured. At
most 20 Pods are read at once (`MAX_LOG_STREAMS`), running ones first, then the newest;
the first 5 000 lines are shared between them (100 to 1 000 each), and the buffer keeps
its bound. The state line says what is left out: "20 Pods lus sur 34, 20 flux au plus.
Choisissez un Pod pour le lire." (a Pod left out is read when a place is free),
the Pods whose container has not started (read once it starts), those cut (with
"Reprendre", which opens them again), those that cannot be read. A Pod that comes (a
rollout, a scale) joins the view, and the lines of a Pod that goes stay: "2 nouveaux
Pods · 1 Pod parti : tj6vn, ses lignes restent", for two minutes, the full names in the
tooltip. A container that restarts is read on, after its last line. With no Pod: "Aucun
Pod pour l'instant. Les logs s'afficheront ici dès qu'un Pod démarre". An account without
the right on `pods/log`, or on the list of the Pods, reads the sentence that names the
permission, and offline the tab says so; the first refusal stops every stream, so one
missing right is not asked once per Pod.

**D8. Download.** The download writes the lines held for the container and the run
of the session (whatever the filter and the search, each with its kubelet time when the
stream has one, RFC 3339 UTC, then the full name of its Pod for a workload) to
`~/Downloads/<pod or workload>-<container>[-previous]-<yyyymmdd-hhmmss>.log`:
never over a file (`-1`, `-2`…), readable by its owner only (0600), each name part
kept to the characters of a Kubernetes name and cut so that the name fits 255 bytes.
A toast says where, with "Afficher dans le Finder" (`open -R <path>`, the path one
argument, no shell). The folder is given by the app (tests use a temporary one). On Linux it is
the one of `XDG_DOWNLOAD_DIR`, in the environment and then in `~/.config/user-dirs.dirs`, before
`~/Downloads`: its name is often in the language of the user. Only a folder that is there counts;
with none the button is off and says "Pas de dossier Téléchargements où enregistrer". It writes log lines only, never a
Secret value.

## I1 to I8: the Issues screen

**I1. The Issues screen.** "Problèmes" (frame A1) is the second entry of the sidebar
(under "Cluster", after "Vue d'ensemble"); ⌘0 and G then I show it from anywhere. The app opens on "Vue d'ensemble" (G then O),
at launch and after each context pick (L2). The top bar: "Problèmes", the tabs
"Ouverts n" (Critical and Needs attention), "En observation n" and "Résolus aujourd'hui
n" (`1` to `3`, from the list, the pane or the sidebar), then the chips and the pill (L3).
Under it, the filter row with the namespace token of every list (V3) and the search
field ("Filtrer par nom, namespace, cause…", `/`, V8), on top while the list scrolls (the row
of the keyboard always stops below it; the same on "Ce qui a changé", "Droits d'accès"
and "Avant une mise à jour"):
the namespaces picked keep the issues whose cause, or an affected object they name, is
in one of them, and their recent events; the search keeps the issues that hold its
terms; the tabs count what stays; a search that leaves nothing says "Aucun résultat pour
« x » · Échap pour effacer"; the sidebar count stays the one of every namespace.
The list: on "Ouverts", the headers "Critique n" and "À surveiller n" (34 px, folded
and unfolded with the mouse, with Enter on a header, ← and →), then rows of 58 px, on two
lines: the severity (a full red hexagon, a hollow amber one, an eye when watched, a check
when resolved), the title sentence over the mono `ns/name` of the object of the problem and
the area (the sidebar section of its kind), "N concernés", the age ("2h 41m", "19h", "6m":
kubectl units in every language) over "depuis HH:MM" ("vu depuis" when the cluster did not
give the start), then "⋮", the menu of that object (V9; none when it is an owner the
app cannot open). A title or a name too long is cut in its middle, so that what is wrong
and the end of the name stay in sight: in a title the name gives way first, then the words, never the
state; in `ns/name` the name first, then the namespace, never the `/`; the area is there when it
fits whole; "N concernés" and the times never move. A resolved row says "résolu à HH:MM" over "a duré 2h 41m" in
place of the age. The highlighted row has the ground and the ring of the current row of a
list. More issues than the list holds: the
host sends at most 100 open issues, of which at least 25 Needs attention when there are
that many, so both groups always show; a group whose issues are not all in the list
keeps its header and ends with "et n de plus", as do Watching (50 sent) and Résolus
aujourd'hui (50 sent). Coming back from a detail or another screen, the list scrolls
back to where it was. When the highlighted issue leaves its tab, the highlight goes to
the issue that takes its place (the next row, the previous one when it was the last)
and the list keeps its scroll; merged into another issue, it follows it there. A
double click on a row opens its cause (I5), also under 1 280 px where the first click opens
the drawer over the row (the click guard of the lists: while it runs, the second click
does nothing in the drawer, "Voir le pourquoi complet" and the copy button of "Vérifier
le droit" included).
Below the
list, "Tout le reste va bien" with a check ("Rien d'autre dans ce qui a pu être lu", without one,
when a source of the page was refused or could not be read; "Dans tout le cluster", without one
either, until the sources of the page have answered, and while the namespaces or the search hide
open problems) and four stats of the whole
cluster side by side (Pods en exécution,
Nodes prêts, Redémarrages / h with "contre n" a day ago, Secrets synchronisés; a narrow
cell puts the total under the value and its label on two lines, nothing is cut), each
with a flat sparkline of the dashboard history (1.5 px, `--text-3`, in the critical
colour only when worse than 24 h ago); a stat a reading cannot give shows "—", its
reason in a styled tooltip; a click opens its list (Pods on "En échec", Nodes, Pods on
"Redémarrages" sorted by restarts, External Secrets on "En échec"). Then "Événements
récents": the six latest Warning Events, of the namespaces picked however many the others have
(reason, `ns/name` · message, its full text in a styled tooltip, ×count, age); a click opens
its object on its Events tab; "Tous les événements" opens the Events list.

**I2. Empty and quiet states.** No open issue: a check and "Rien ne requiert votre
attention pour l'instant" above the healthy strip, and no pane; the other tabs say "Rien
en observation" and "Rien de résolu aujourd'hui". When a source was refused, could not be read
or has not answered yet (I1), none has a check, and "Ouverts" says "Rien ne requiert votre
attention dans ce qui a pu être lu". While the issues of a tab are all in the namespaces not
picked, it says "Rien dans le namespace web", without a check. Before the first list (not connected,
the Pods still being read): four skeleton rows, tabs without a number, and nothing says that the rest is well (I1). A source refused with a 403 (a watch or a
reading): one quiet line under the list ("Impossible de lire les Applications Argo CD :
accès refusé"); its issues are missing. So are those of a source whose reading failed: "Impossible de
lire les Nodes". A list that was never read and whose first answer is a failure is such a source, the
Pods and the Events too, until it is read; the app asks for it again meanwhile, and one asked for again
since its watch was too old for the server (410) is still being read. One that was read before is only
old, and has its time. Events that were refused, or that failed, are said the same way in "Événements
récents" ("Impossible de lire les Events"), which never says then that there is no recent warning; until
the Events are read, it says "Lecture en cours…". The Events are read once both of their lists were:
those of External Secrets, then the Warning Events. When they are read again, each list replaces what
it lists itself: the warnings held stay until all of their own list came, and go then if it does not
have them.

**I3. Where the issues come from.** The host computes the list from what it already
holds, and from one small question to the Prometheus of the context when one is picked
(the volumes nearly full, last here), and sends it for the session, from the first pick
(`kd_api::issues`, kd-core `issues`):
failing Pods grouped by their controller owner and their reason (CrashLoopBackOff,
image pull, CreateContainerConfigError and the other start errors, OOMKilled and
Error, Evicted, Unschedulable; a ReplicaSet named `<deployment>-<hash>` whose Pods
carry that `pod-template-hash` is folded into its Deployment; a Pod without owner and a
static Pod, owned by its Node, are each their own group; a container running again
between two back-offs, or one that just ended in error again, whose run before
failed less than 15 minutes ago, is still in its crash loop (the kubelet starts it again up
to 5 minutes after its exit and forgets the back-off only after 10 minutes of running), and
so is one that is ready from its second end on, since without a readiness probe it is ready at
each run: one problem, with one title and the earliest start it had, resolved once its last crash
is 15 minutes old. An end that nobody saw (`Unknown`, what containerd says of each container of
a Node that restarted) is not a crash, nor is one from before the kubelet said, with its Event
`Rebooted`, that the Node had restarted, whatever the runtime calls it (`Error`, 137 or 255 with
Docker): a container that loops ends again after it. Until the Events are read for the first time, a
container that runs again after an error is not said to loop; refused, or not read for another reason,
they keep nothing back. The Status of the Pod stays the one of the
cluster; a failed Pod of a Job that a later Pod of the same Job completed is not failing; only a crash loop is
said to go on: a container or a Pod that failed "est en échec : OutOfcpu");
ExternalSecrets failing or late, SecretStores and ClusterSecretStores
not ready; Deployments with unavailable replicas, Nodes NotReady and pending claims
from the bounded lists of the dashboard readings (a NotReady node is named cordoned or
not); Argo CD Applications (Degraded,
Missing, OutOfSync, Progressing, Suspended) and cert-manager Certificates (not ready,
expired, expiring, renewal overdue; one that is not ready "ne peut pas être renouvelé", or "ne peut
pas être émis" when it never had a certificate: neither `status.notAfter` nor `status.revision`; one
that expires soon does so since 7, or 30, days before its end, never before it was valid),
two more readings of the live host when their CRD is served (Table pages, the limits of the
other readings, a 403 kept as "forbidden", never a GET per object). Warning Events date the issues and count their warnings; they
never make one. Severity: Critical (failing Pods, an ExternalSecret failing, a store not
ready, a Deployment without an available replica, a Node NotReady, an Application
Degraded or Missing, a Certificate not ready or expired, a volume 97 % full); Needs
attention (a Deployment
partly unavailable, Pods unschedulable for more than 5 minutes, a pending claim, an
Application OutOfSync, a Certificate within 7 days of its end or past its renewal
time, an object that should have gone 15 minutes ago, B9, a volume 90 % full); Watching, its own tab (an ExternalSecret late, a Certificate 7 to 30 days from
its end, an Application Progressing or Suspended, Pods unschedulable for less than 5
minutes). Resolved today: an open issue seen in two recomputes that has been gone for a
minute without coming back, dated from the recompute that first missed it. It has not
cleared when an open issue of the same source on the same object, as bad or worse,
followed it (only its reason changed: a Certificate expiring that expired), nor while
one of its merged issues still reaches its cause (a merge split while a watch may be
stale); a merged issue whose cause was fixed first resolves while its dependants still
fail. The Deployments reading (every 2 minutes) lags the Pods: read before a group of
failing Pods of a Deployment went, it echoes them and makes no issue (the group
resolves as itself, with its own length); read since, while the group may come back,
it keeps the row of the group (its id, its title). A reading that becomes refused (403)
takes its issues away without "résolu": nobody can tell whether they cleared. So do the Pods of a
namespace that the app stops following. Kept by the
host since local midnight or the start of the app, whichever is later, never stored. The order:
severity, most affected, oldest, then id. The list recomputes only when what it reads
changed (a reading counts when its value or its refusal changed, not its time).

A claim whose volume is nearly full (M19: of its bytes or of its inodes) that a Pod still
running mounts is an issue of "Storage": "data-postgres-0 est plein à 94 %", its amounts in the
one-node "Pourquoi ?", the Pods that mount it as what is affected. Its start is the first time
the app saw it ("vu depuis"). It is read from the Prometheus of the context (M7) once connected,
then every 10 minutes, whatever the screen: without one there is no such issue and nothing is
sent. It resolves when a later reading finds the volume under 90 %. When nobody can tell any more
(the Prometheus cannot be read for 15 minutes, or was turned off) the issue goes without being
"résolu". Each claim is its own issue, also when several share the disk that is full (M21). The
assistant is told which claim is nearly full and how serious it is, never its numbers (M18).

**I4. Grouping by root cause.** For each issue whose cause the chain covers (a Pod, an
ExternalSecret), the core computes the chain from its cached state only (no chain
request, no new namespace of interest, nothing sent; at most 64 chains per recompute,
a recompute at most every 5 s, but for a source that answers (I7), and only when an input changed or
chains are left to compute, or every minute for the states that change with time; first the issues the
list will send, its Needs attention places included, then those whose chain finds a
merge; at most 2 048 chains kept, none computed past that). Issues whose main track ends on the same certain cause
merge into one issue rooted at that cause: its title is the cause's ("AWS refuse le
SecretStore aws-sm-checkout"; a cause that is no issue of its own reads the rule
sentence of the chain, as the cause banner and the "Pourquoi ?" do), its severity the
worst, its start the earliest, its affected objects the union of the members' and the
objects of the chain between them. A probable cause never merges: the pane says "Cause
probable". A missing Secret is a certain cause where the ExternalSecrets are read live, or where the
discovery says that the cluster does not serve them, since nothing else writes it; it is probable
while nobody knows, or when their list is refused. A store not ready with no failing dependant stays
its own issue. Title
sentences, one per reason, are in kd-catalog (`issues.title.*`); kinds and states stay
in English.

**I5. The pane.** 452 px on the right, docked from 1 280 px while an issue is
highlighted (the first one at open), a drawer over the list below that a selection
opens and Escape closes. Top to bottom: the eyebrow (severity, "depuis 06:05 · 2h 41m";
"vu depuis" when the cluster gives no time and the start is when the app first saw it;
"Résolu · résolu à … · a duré …"), the title (17 px, semibold), "Cause racine" (or
"Cause probable", mono `Kind ns/name`) and "Concernés" ("6 objets · 3 Pods ne peuvent
pas démarrer"). The cause named there is the object that the chain below tags, sure of it
or not; it is the object of the problem when there is no chain, and when the chain ends on
the Pod it starts from, which stands for those of its workload. The button of the pane, ↵,
a double click and the incident report take the same one, except that a cause that does not
exist (a Secret that is absent) is named and not opened: the button, ↵ and a double click
open the object of the problem then. The title, the row and its "⋮"
menu keep the object of the problem. Then the shared "Pourquoi ?" (R9): the chain the core computed, carried
in the list (cause on top, the start at the bottom, sibling Pods folded); for an
Application or a Certificate, a one-node "Pourquoi ?" from its reading and "Voir le
pourquoi complet `w`", which asks for its detail as their views do, then its full
"Pourquoi ?" replaces it; for a Deployment, a Node or a claim, a one-node "Pourquoi ?"
(the object, its state, its message). A resolved issue is drawn as last seen, without
its tone. Then "Ce qui a changé juste avant" (J5) and "Rapport d'incident…" (Y1), "Vérifier le droit" (I6) and the actions: "Ouvrir le <kind de la cause>
↵", "Copier la chaîne y", and "⋯" ("Copier en JSON" for a chain of the core, "Ouvrir un
shell s" when a Pod is in the chain: the protected flow, unchanged, disabled with its
reason).

**I6. Check the permission.** Only when the message of the cause holds the standard
denial of the API server, read strictly: no control or bidi character in the message,
exactly one `User "`, then `User "system:serviceaccount:<ns>:<sa>" cannot <verb>
resource "<resource>" in API group "<group>"` and `in the namespace "<ns>"` or `at the
cluster scope`; the verb in the Kubernetes verb set, the resource and the group DNS
subdomains, the namespaces and the service account DNS labels, the context of the
window in a conservative charset (letters, digits, `. _ : @ / -`). Any part that fails,
a user that is not a service account, a subresource: no box, never a partial command.
The box shows `kubectl auth can-i <verb> <resource>[.<group>] [-n <ns>] --as
system:serviceaccount:<ns>:<sa> --context <context>` in mono, cut with an ellipsis, the
whole command in a styled tooltip (no `title`); every argument goes through the quoting
of every copied command line (`kd_api::text::shell_word`). Its button copies it as the
app copies text ("Copié"); the app never runs it.

**I7. What is sent.** Once a context is open the app sends `SubscribeIssues` (with
the overview subscription of the session), once per context, whatever the screen, so
that the sidebar entry shows the count of open issues everywhere; the host answers at
its next tick and then sends the list when it changed, at most every 5 s. The list says which of
its sources have answered, were refused or failed. A source that answers does not wait for the 5 s,
nor do the Pods read again after the cache or a silence, and the list leaves before the counts of the
Overview: what says "Tout va bien" or "Tout le reste va bien" never knows more than the list it stands
beside. With a Prometheus
picked it also sends `WatchVolumes`, once per context and when the choice changes: the only
thing of this list that asks for something by itself, one request every 10 minutes (I3, M24).
Showing the
screen sends nothing more; leaving it sends `CloseDetail` when `w` asked for the detail
of an Application or a Certificate. Moving the highlight (j/k, the arrows, a click),
the tabs, folding a group send nothing: the pane draws from the list. Enter (or "Ouvrir") opens the detail of the cause as from its
list (`OpenDetail`); `w` on an Application or a Certificate asks for its detail
(`OpenDetail`), and closing a detail opened over that full "Pourquoi ?" asks for it again
only while the pane still shows it (the highlight moved: nothing); a double click
through the drawer sends one `OpenDetail`, as on a docked row; `w` on another cause
gives the focus to the pane; a recent event opens
its object on its Events tab; `s` opens a shell in the Pod of the chain (the
protected flow). No Secret is ever listed or watched cluster-wide for this screen
(S1/ENG-24), and phase 2 never widens the namespaces of interest.

**I8. The notifications.** While the window is not in front, a new problem shows one
notification of the system. Off until the user turns on "Notifier les nouveaux problèmes",
in the "⋯" menu of the sidebar foot: a checkbox, and the menu stays open to
show it. It is saved (`notifications = true` in `preferences.toml`, no line while off).
Turned on, it sends a first notification at once, so that the system asks for its
permission now and not at the first problem.

*What it says.* One issue: "Pod · payments" (the kind and the namespace of its cause), then
the title of the issue as the screen writes it; a title that does not name the cause has its
`ns/name` in the first line. Several: "4 nouveaux problèmes", then the first three causes
(`Pod payments/api-0`), the worst first, and "…". In the language of the app, without a
sound, and never a message of the cluster, a line of a log or a value.

*Which ones.* The issues of "Ouverts" (Critical and Needs attention) in every namespace,
those past the end of the list too, looked at every 5 s on the engine thread; never a
watched one.
- Known without a word: everything open until 2 minutes after the first lists are complete,
  at launch, after each context pick, and after the identity of the cluster changed the
  cache. The periodic readings (Deployments, Nodes, Applications, Certificates) come in that
  time.
- It must last: 1 minute Critical, or 5 minutes open for an issue that needs attention (a
  rollout is not a problem). Away for less than 1 minute, it has not left. A kind that is
  read and not watched is found at its next reading, about 2 minutes later at worst. A clock
  set back does not make the wait longer.
- Once per object, whatever the reason: a Pod that goes from `Error` to `CrashLoopBackOff`,
  or in and out of failure, is one problem. The same object is said again when it becomes
  Critical for another reason, or when it fails after 30 minutes without a problem.
- Once per root cause: an issue that gathers issues that were all said is not said, nor are
  the issues of a cause that was.
- What is due at the same time is one notification, and the next one comes 5 minutes later at
  the earliest, with what became due meanwhile and is still open.
- What is due while the window is in front, or while the switch is off, counts as seen: it is
  not said later. Without a connection nothing is looked at.

*The system.* macOS only, from the app (a binary started on its own has no identity for the
system). A click brings the app forward, not the issue: only an Objective-C delegate knows
which notification was clicked, and it takes `unsafe`. The app uses `NSUserNotification`,
deprecated since macOS 11: its successor is not in the dependency tree and wants a signed
app. On Linux and Windows the switch is not shown: both want the app registered first (a
`.desktop` file named after its id, a shortcut in the Start menu). Nothing more is sent to
the cluster, and no program is run.

## J1 to J7: what changed

**J1. The page.** "Ce qui a changé" is the third entry of the sidebar, after "Problèmes". It
lists what moved in the cluster, the last first, by day, so that in an incident the trigger
stands just under what it broke. One row is one thing that happened: its time, the object and
what happened to it, one detail (the image, the revision, the reason, how long it lasted), its
kind, its namespace. What somebody or something did (a version, a sync, a deletion) has the icon
of its kind; what happened to the cluster (a failure, a recovery) has the dot of a row.
- The tabs: "Tout", "Versions" (of the workloads, and those deleted), "Argo CD", "Pods" (what
  fails and recovers), "Configuration" (ExternalSecrets, their stores, Secrets, ConfigMaps),
  each with its count (`1` to `5`).
- The filter row: the namespace token of every list (V3), then the period: 1 h, 24 h (at first)
  or 7 days (`p` goes to the next one). An Application is in its own namespace and in the one it
  deploys to; an object without a namespace is in all of them.
- A click or Enter opens the object of the row (V4), `j` `k` move from change to change. A
  deleted object does not open, and its row says that it is deleted.
- An image is told apart with as little as it takes: the two tags when only the tag changed, else
  the name and the tag, the first 12 characters of a digest. The tooltip has the whole images.
- At most 1 000 rows, the last ones; the end of the list says when older ones were left out.

**J2. What makes a row.**

| Row | When | Its time |
|---|---|---|
| "api passe à la version 12", "aws-node a une nouvelle version" | the first Pod of a new Pod template of a Deployment, a StatefulSet or a DaemonSet. The detail is the image that changed and the one before, or "mêmes images" (a restart, a setting). The number is the revision of the Deployment, there once its reading gave it (2 minutes at most); the two other kinds have none | the creation of that Pod |
| "checkout synchronisée", "synchro en échec" | a new entry in the history of an Argo CD Application, or its last operation that failed; the revision, and whether it was automatic | the one Argo CD wrote |
| "api : 3 Pods en échec" | Pods of one workload fail, for the reasons of I3 | the first of them |
| "api est rétabli" | none of its Pods fails any more | the last of them |
| "db n'est plus prêt", "db est de nouveau prêt" | the `Ready` condition of an ExternalSecret or of a store changed | the one of the condition |
| "db a été modifié" | the metadata of a Secret the app follows says that it was written; the Secrets of Helm are left out | when the app saw it |
| "legacy-cron supprimé" | a Deployment, an Application, an ExternalSecret, a store, a Secret or a ConfigMap the app follows is gone | when the app saw it; for the two that are read and not watched, up to 4 minutes late |

What the app sees for the first time is the starting point, not a change: a new Deployment, or
the first launch on a cluster, makes no row. The versions are those that come after.

A sync of an ExternalSecret that changed nothing is not a row: there are thousands of them a
day, and the "24 h" column and the Overview count them. If it wrote another value, the Secret
is a row. A Pod deleted, created, pending or not ready yet makes no row. Nor does a Node that is
no longer ready: "Problèmes" and the Overview say it.

**J3. One row per thing.**
- The failures of the Pods of one workload are one row with the number of Pods, whatever each of
  them does meanwhile: a crash loop does not recover each time the kubelet starts it again. They
  are over when no Pod failed for 2 minutes; a failure that comes back later is another row.
- A failure that lasted less than 5 minutes is one row that says how long, without a second one
  for the recovery. Pods that no Node could take for less than 5 minutes make no row.
- A rollout is one row, the one of its version, whatever the number of Pods it replaces. Its Pods
  that fail are another one.
- The deletions of one kind in one namespace, less than 1 minute apart, are one row with their
  number and their names.
- A Secret written again and again is one row per 10 minutes, with the number of times.

**J4. What the app did not see.** The app records only while it is open on this cluster. A time
without a record is a row of its own, hatched, with its two ends and why: "12:10 à 13:38 : rien
n'a été vu, l'app était fermée ou sur un autre cluster", or "sans connexion au cluster". Under 2
minutes it is not said: the lists read again give what changed. It is never drawn as calm, and
"Rien n'a changé" is only said of a time that was watched to its end.
- What is found again at the reopening is in the list, at the time the cluster gives (a version,
  a sync, a condition), on the hatched part of the line. What has no time of its own has none in
  its row, and reads "avant 13:38".
- What failed and recovered while nobody watched is not known, and nothing says otherwise.
- The end of the list says since when this cluster is followed, when that is inside the period.
  Of what an older app recorded, the page can use the ExternalSecrets only: it says so for the
  time before the first launch of this one.
- A source that the account may not read, or whose reading failed, is a quiet line under the list,
  as in I2.

**J5. Around a failure.** "Ce qui a changé juste avant", in the pane of a problem (I5) and in the
Overview of an object that fails, opens the page around that failure: from 1 hour before to 5
minutes after, in the namespace of the object, with the Applications that deploy to it and what
has no namespace. The row of the failure is the current one. The token "Autour de api en échec à
14:04" stands in the filter row in place of the namespace and the period, and there are no tabs;
its cross, Escape, "Voir tout ce qui a changé" or the entry of the sidebar shows the whole page
again, and ⌘[ goes back to the problem or the object. An Application or a Certificate that is well
in its detail has no such link, even while the last reading of the problems, some minutes old,
still has it. The namespaces picked for the lists do not change. When nothing is
found, the page says it with the two times, and with what it did not see between them.

**J6. What is kept.** The changes go to the journal of the cluster, on this computer, for 7 days,
as those of the Pods and the ExternalSecrets before them: names, kinds, codes, numbers, times and
the names of images. Never a message of the cluster, a value, a label, an annotation, the hash of
a Secret, or who started a sync. A journal of 0.4.0 is read as it is.

**J7. What is sent.** Nothing for the page itself: opening it, its tabs, its period and its
filters read the journal. The versions come from the Pods the app watches, their number from the
reading of the Deployments it already makes. One request is new: one GET of an Argo CD Application
when its reading shows that its sync or its revision changed, at most 10 at each reading, each in
its turn (`docs/network.md`). So two syncs are not seen: the one of the same revision when the
Application was never seen OutOfSync, which is also the one of any Application with several
sources, whose revision that reading does not give; and one that failed without changing the sync
nor the revision.

## O1 to O10: the overview, its header and the frame

**O1. The Overview.** "Vue d'ensemble" says in one screen whether the cluster is well, what is
wrong, and since when. From top to bottom:
- The header: the top bar and the headline, over a quiet picture that says nothing (O8). The
  headline is "Depuis HH:MM, <age>" ("Vu depuis" when the cluster gives no start and the time
  is when the app first saw it), the title of the first open issue (the order of I3), one
  sentence of cause, then its buttons. The cause is the sentence of the chain the issue
  already carries (I4), never a new request; it is left out when there is none or when it
  says the title again. "Pourquoi ? `w`" opens the Issues screen on that issue, "280 Pods en
  échec" the Pods on their view "En échec"; it shows only when some fail. The Issues screen is
  then on "Ouverts", its search empty; namespaces that would hide the issue are widened for this
  time, the saved choice stays (Z11).
- The title is on one line. A long one is written a little smaller, then on two lines; what
  is still longer ends with an ellipsis, whole in its tooltip and for a screen reader. It is
  never under the picture.
- The lead chart: the number of Pods en échec and of those en attente, their curves by
  status over the period (`1` `2` `3`: 1 h, 24 h, 7 j), the start of the first issues, and
  under them, on the same time axis, the lanes: restarts, Warning Events, ExternalSecret
  syncs (the failed ones point down; the lane is absent in a cluster without an
  ExternalSecret, and the one of the Events when they are refused and none was counted), Nodes not ready or cordoned (the history counts these two together, and
  the lane says so). A click on a lane opens its list: the Pods by restarts, the Events, the
  External Secrets on "En échec", the Nodes.
- "Problèmes", at its right: the first five open issues, in the order and with the numbers of
  the lead chart: title, object, since when and for how long, in the words of the periods ("3 min",
  "2 h 43 min", "42 j"). What has no room is cut: in the title the name first, then the words, never
  the state; in `ns/name` the name first, in its middle, and the `/` stays. A click opens the issue as
  "Pourquoi ?" does. Its row is then in sight in the list, under the filter row, whatever the scroll the list was left
  at and the groups that were folded. With more than five, "Voir les 40 problèmes" opens the Issues screen.
  When nothing is open, it lists what ended in the period of the chart, the newest first, from
  the history the app keeps: from when to when, how many Pods, for how long ("moins d'une minute",
  never "0 min"). A click on one pins that moment (O5). Without any, it says that none ended, never
  that no Pod fails or waits: one can right now.
- Under them: the Nodes in their cabinets (O2); "Hors Running par namespace" (six rows; with
  more namespaces, five and "n autres", which opens the table; a namespace whose last Pod is gone
  is not counted); "Place libre" (cores, memory and
  Pod places that no Pod has asked for: the bar is "demandé"; with metrics-server a thin bar
  inside it is "utilisé", M5); and a last line with the volume claims and the Services. A figure of
  that line read more than 12 minutes ago has its time ("relevé à 18:31"): on a cluster that answers
  each is read again sooner. A reading that failed names its kind, "Lecture impossible (Services),
  nouvel essai…", and says why in its tooltip.

The grid is the same in every window. A small one (under 1 240 px wide or 780 px high) has a
lower header, smaller type and tighter rows; no part is left out. When the charts need more
height than the window has, they scroll under the header.

"Libre" is what a new Pod could still take. What is left on a Node that is not ready or
that is cordoned is not free: it is the hatched end of the bar, a sentence in its tooltip
and a column of its table. A Pod that ended in failure takes nothing: neither cores, nor memory, nor
a place.

Each figure has one source, and two figures of one thing never disagree for longer than
one refresh: the number, the last point of its curve, the legend, the namespaces and the
cabinets are the same count of the same second; the past of the curves is the
history the app keeps in whole periods (a minute, an hour or six hours, in UTC), so a
figure of the period under way names its start ("depuis 08:00") and never says "last
hour". A period without a count (the app was closed, or a list was being read again) is
hatched and says "rien de compté", never a zero; nor has a lane a number, in its text or in the
table, for the period under way while its source has not answered or is lost: it has its name alone,
the one of the Nodes as the others.
A history begins at its first minute, and
what is before it is no such period. A minute has no count when the Pods or the Events were not
followed for 15 s of it or more, all in all: a watch that ends and is read again at once, as the
API server asks for in the normal course of things, leaves no hole, and what happened meanwhile
is counted once, in the minute its new list is read. The restarts,
the Warning Events and the syncs of a longer time nobody watched (a lost connection, a sleep) are
not counted: they would all fall in the minute the app is back, which has no count either. The failing count is the
one of the sidebar and of the list.

What the page says when it has no answer: "Lecture du cluster…" until the first Pods are
read and, while no Pod fails and no issue is open, until the Events and the kinds the issues
are read from have answered too (External Secrets and its stores where the app watches them, but for a
kind of store that the cluster does not serve, the Applications of Argo CD and the Certificates of
cert-manager where the cluster serves them, once the app knows what it serves; what the cache kept
does not wait), and while the Pods of a namespace
picked a moment ago are listed, for an account that reads some namespaces only; "Lecture en
cours…" at a chart whose reading has not answered; "Tout va bien", "Vérifié à HH:MM" and the totals once
all have answered, when no issue is open and no Pod fails, with "Voir les Pods" and "Voir les
Events" as its buttons; the number of failing Pods as the title, and no cause, while Pods
fail that no issue names yet, and "Problèmes" says so in one sentence; the last cached state
with its time when the host is offline (the pill says "Hors ligne · cache local"); at a
figure whose reading was refused, the refusal and its `kubectl auth can-i` command with
"Copier la commande". A chart whose data the app does not have is not drawn, and the others
close up: never an empty meter. With no context open, or a host that never answered, the page
is the one of P2 or the waiting sentence, without the picture of the header.

When the app could not learn at the connection whether the cluster has External Secrets, it tries their
usual version and asks again after 2 s, then twice as long each time, 5 minutes at most. What the
cluster says takes the place of the failure: without External Secrets nothing of them is missing, and
with another version they are read in that one.

An add-on that appears while the app is open is awaited too, for a second or two: its first reading
comes at the pace of the first ones.

"Tout va bien" is said of what was read, never of what could not be. With a source of the problems
refused, or whose reading failed (I2), the title is the one of "Problèmes", "Rien ne requiert votre
attention dans ce qui a pu être lu", over what was read, then what is missing: "1 Pod dans 1 namespace
visible, aucun en échec. Impossible de lire les Nodes, les Events : accès refusé". When a list of Pods
is among what is missing, their number would be a wrong one: only the second sentence is there, as in
a small window where a time stands over the title, which leaves one line. In the second sentence two
sources have their name, or one when two would be cut, and the others are counted, "les Nodes, les
Events et 5 autres : accès refusé" ("· et 5 autres" after it when they are not all there for the same
reason); the tooltip has everything. It is not in green, and says neither "Vérifié à" nor "0 problème". So reads
an account that may not list the Nodes, as most of those that read some namespaces only. One that
reads some namespaces only and every other source has "Tout va bien" over "1 426 Pods dans 3
namespaces visibles, aucun en échec.". A
cache or a watch that fell silent has its own time ("cache 07:12") in the place of "Vérifié à
HH:MM". When the account may list neither the Nodes nor any Pod, the title is "Ni les Nodes ni
les Pods n'ont pu être lus"; when only the Pods are refused, "Les Pods n'ont pas pu être lus".
Under it, "Vous n'avez pas le droit de lister les Pods : l'état de ce cluster n'est pas connu.",
with the check of that right. When no list of Pods could be read for another reason, the titles are the
same, over "Le cluster n'a pas donné ses Pods : son état n'est pas connu.", without a check: nothing is
said to be read any more. While one namespace has still to answer, the title is "Lecture du cluster…". No
count is shown: neither a total nor "0 problème".

A banner (L6) takes its height at the top of the page; the headline starts under it. When
it no longer fits in the header, the cause goes first, then the "Depuis" line; the title and
the buttons stay, and the charts do not move. The Overview asks the
cluster nothing that it did not ask before: the subscription and the readings are those of
the session (I7, `docs/network.md`).

**O2. The cabinets.** One cell is one Node, a cabinet is a group of Nodes of one zone (it
means nothing else: no rack and no number is ever written). The colour of a cell is the share
of its Pods that fail. A Node that is not Ready is an empty outline, a cordoned one has two
brackets. The class of a Pod is the one of the counters: the cabinets never show a failure
they do not have.

- They count every Pod the app watches, whatever the namespaces picked for the lists (V3):
  picking a namespace never empties them.
- They follow the Pods as they change, once a second at most. A Node is read once a minute:
  one that goes down shows up to a minute late.
- Seats are stable. A Node keeps its seat while it exists; one that leaves gives a blank,
  one that arrives takes the first blank of its zone, one that comes back its own if it is
  still blank. When its zone has none, a cabinet is added, and every Node stays in its
  cabinet. The size of the cabinets (2, 7 or 14 Nodes: up to 12, up to 90, up to 500) is
  chosen when the context opens and stays until the next start or context, even when the
  count crosses 12 or 90; only 500 is a hard limit (O3).
- A new Node whose zone is not read yet waits: "1 nouveau Node, pas encore placé". Its Pods
  are in every other count meanwhile.
- A click on a cell opens the detail of the Node.
- The cabinets never show the Nodes of one context under the name of another: at a context
  switch they go away in the same drawing that changes the title, and come back with the new
  cluster.

**O3. Rights and limits.** The Overview draws what the account may read and says what is
missing. It never invents a Node, and never calls a place free when it does not know it.

| Situation | What is drawn | What is said |
|---|---|---|
| Nodes and Pods readable | every Node, and the free room | nothing |
| Nodes refused (403) | the Nodes that run a Pod you can see, in one group, without zone or state; no free room | "Vous n'avez pas le droit de lister les Nodes. Seuls les 12 Nodes où tournent vos Pods sont montrés : …", with `kubectl auth can-i list nodes --all-namespaces` and "Copier la commande" |
| Nodes not read (a failure) | the same | "Nodes non lus (<raison>). Seuls les Nodes où tournent vos Pods sont montrés." |
| Offline, with a cache | the Nodes of the Pods in the cache | "Hors ligne : seuls les Nodes des Pods du cache sont montrés." |
| Only some namespaces readable | every Node, the Pods seen; no free room | "Seuls les Pods de 3 namespaces vous sont visibles : les places libres ne sont pas montrées." |
| Nodes refused and no Pod | no cabinets | "Vous n'avez pas le droit de lister les Nodes, et aucun Pod ne vous est visible : il n'y a aucun Node à montrer." |
| No Node in the cluster | no cabinets | "Ce cluster n'a aucun Node.", once: under "Tout va bien" when nothing fails, else at the charts |
| More than 500 Nodes | no cabinets; the namespaces and the free room stay | "612 Nodes : au-dessus de 500, les armoires ne sont pas dessinées." |
| More Nodes than one reading holds (5 000) | the same | "Seuls les 5 000 premiers Nodes sont lus." |

The sentence stands in the place of the part that is missing. A refused reading is asked
again after about ten minutes, or at the next connection: a right given meanwhile shows
then, and the sentence promises nothing sooner.

**O4. One thing pointed at, everywhere.** The charts share one state: what is pointed
at, and what is pinned. It is a moment, a status, a namespace, a Node or an issue.
- Pointing (the pointer, or the mark moved with the keyboard, O6) shows it everywhere at
  once and nothing stays when the pointer leaves. What is pointed at wins over what is
  pinned, one kind of thing at a time: a namespace pinned stays while a moment is pointed
  at.
- A click pins a moment, a status or a namespace ("Épinglé. Échap le relâche."). A
  second click on the same namespace opens the Pods in it, on the same status the Pods on
  the view that holds it ("En échec" or "En attente"). A moment has no list: a second click
  on it changes nothing.
- A Node or an issue is not pinned: a click on it, in a chart or in the list, opens it at
  once.
- What follows: a status or a namespace dims the others in the charts and the cabinets, where
  the zones count again; an issue joins its row and its number on the chart; a moment is O5.
- Escape gives back one step at a time: the table of a chart, then what is pinned, then what
  is pointed at, then the mark of the keyboard. From a detail opened there, Escape first
  goes back to the page (V4).
- When a cabinet is added (O2), a pinned moment, status or namespace stays. On another
  screen what was pointed at is forgotten and what is pinned waits. A context switch forgets
  all of it (L2).
- Pointing, pinning and moving the mark send nothing to the cluster.

**O5. The past.** A moment is one period of the lead chart: a minute, an hour or six hours,
by the range. While one is pointed at or pinned:
- The headline, the lead chart and the counts that have a history show the numbers of that
  period, and the pill reads "État à HH:MM" on the colour of an alarm, so that it is never
  read as live; pinned, it adds "Revenir au direct" with its `esc` keycap. The time is the
  **end** of the period in the pill, the headline and the axis: the hour from 07:00 reads
  "État à 08:00". The chart names both ends ("07:00 – 08:00").
- A figure without a history goes away, rather than show a number of now beside a number of
  then: the free room, the last line, the counts of the sidebar. Their place stays empty.
- The zones, the cabinets, the namespaces and "Problèmes" have no history: they show what
  fails, waits or is open now and already did at the end of that period. The page says it:
  "Les Nodes et les namespaces ne montrent que les Pods encore en échec maintenant.", the
  zones count "52 encore", the list "3 problèmes encore ouverts". A Pod whose start is not
  known counts as failing before any moment; an issue whose start is not known is not listed.
- "Rien n'a été compté à HH:MM : app fermée, ou liste en cours de relecture." for a period
  without a count (O1), and "HH:MM est avant l'historique de cette app." before its first one: never a zero.

The live data goes on arriving meanwhile, and shows at once when the moment is released.

**O6. Keys of the Overview.** With the focus on the page (not in a text field, not in a
drawer over it), and never while K5 holds them:

| Key | What it does |
|---|---|
| `1` `2` `3` | the period: 1 h, 24 h, 7 j |
| `j` `k` or ↓ ↑ | the next or previous stop: the headline, the lead chart, the problems, the cabinets, the namespaces, the free room, the last line. A stop that is not drawn is passed over |
| `h` `l` or ← → | the mark inside the stop: the previous or next period, row, bar, cell or button |
| Space | pins what is marked, when it can be pinned (O4) |
| Enter | opens what is marked: an issue, a namespace, a Node, a lane, a button |
| `T`, with or without Shift | the chart as a table, with the same numbers; again, or Escape, closes it |
| `w` | the main issue, as its "Pourquoi ?" button; nothing when all is well |
| Escape | gives back one step (O4) |

Each stop says its current mark as a sentence ("06:20 : 280 hors Running", "eu-west-1a : 167
Nodes, 41 Pods en échec"). `T` shows every chart as a real table, Pods succeeded or of
unknown state included. The keys of the window (K1) keep their meaning. Behind a dialog the
mark is not drawn; it comes back with the page.

**O7. The light: the mode.** The app has two modes, light and dark. The whole window takes the
mode: the sidebar, the bars, and the panels that hold data.
- By default it is the mode of the system, and it changes with it at once.
- The mode button, first in the pill of the top bar, shows a sun in the light mode and a moon in
  the dark one; a click goes to the other mode and keeps it. The palette (K2) has the three
  choices: automatic, light, dark. The button has no letter.
- A mode that was chosen is saved (`light` of `preferences.toml`, `day` or `night`) and comes
  back at the next launch, for every context; the automatic one saves nothing. A file of an app
  of before, with an hour (`light_minutes`), is read as the mode of that hour; the next save
  writes `light` in its place.
- The mode never means a state of the cluster, a context has none of its own, and a moment of
  the past (O5) does not change it.

**O8. The picture of the header.** Behind the top bar and the headline of the Overview there
is one abstract picture. It is an ornament: it says nothing of the cluster, it gets nothing
from it (O10), and it is hidden from a screen reader.
- It comes in once, at the first Overview of a launch. Coming back shows it finished. At
  rest, on another screen, under the context picker and in a hidden window, nothing is drawn.
- It answers the pointer over the header, and nothing else. Under a dialog, a menu or the
  palette it stays as it is.
- The page never waits for it. A computer without WebGL 2, a picture that fails or a graphics
  context taken away leave the header on its plain ground; the picture comes back by itself
  when the context does.
- With "Reduce motion" (R4, followed live) it is one still picture.

**O9. The folded sidebar.** The sidebar is 216 px wide with its words, or 56 px as a rail of
icons. Under 1 350 px of window width it is folded, above it is open, until you choose: `b`,
or the first button of the top bar, folds and unfolds it, on every screen. The choice is
saved (`sidebar` of `preferences.toml`), then holds at every width.

| Part | In the rail |
|---|---|
| Context switcher | the first letter of the context, its whole name (and its look-alike mark, P3) in the tooltip; a click opens the picker, also over a dialog (L4) |
| "Rechercher ou lancer…" | its icon |
| An entry | its icon, the one of its section when it has none of its own; its name in a tooltip |
| A count | a 7 px dot in the colour of the count, the number in its tooltip and its label ("Pods : 280 en échec") |
| Custom resources | one icon, whatever the number of API groups; a click or Enter unfolds the sidebar on that section |
| Foot | L3: the assistant, the mark of the state, the language, "⋯", and "Annuler" when there is something to cancel; a newer version (N1) is its icon, with its cross under it |

A click never scrolls the sidebar: the entry stays under the pointer. j/k scroll it just enough
to show where they are, and a jump from elsewhere (⌘K, G, a link) only when the entry is out of
sight. The first entry comes back with the title over it: the list is then at its top.

No entry is lost: j/k and the mouse reach all of them in the rail, in the same order. In the
open sidebar a count is never cut; a name too long for its line ends with an ellipsis, whole
in its tooltip.

**O10. What the script of the header may receive.** Nothing of the cluster. The script reads
whether its layer is shown, the mode, the size of the window, "Reduce motion",
whether the window is visible and where the pointer is. It is sent no message, sends none, and
asks for no address but its own file, which the app holds in memory. It makes no code and no
markup, and stores nothing.

## M1 to M25: the CPU and memory used and asked for, and how full the volumes are

**M1. Where the numbers come from.** metrics-server, read by the app every 30 s, every
minute above 1 000 Pods (`docs/network.md`): it only knows the present. The app keeps the
readings it made, an hour at most, in memory: never on disk, never sent to the assistant.
It stays the source of the present and of the columns of the lists, whatever the cluster
runs beside it. The past before the app was opened comes from the Prometheus of the cluster,
once the user picked one (M6 to M10).
A new connection to another cluster starts again from nothing. What an object asks for and
its limit are in the object itself, and need no metrics-server. While a new size of a Pod waits
for its Node or is being applied (`PodResizePending`, `PodResizeInProgress`), the limit is the one
its containers run with, and what it asks for is the new one. A Pod whose containers do
not all have a limit has none; neither has a workload with such a Pod. A reading that
fails keeps the last numbers for five turns, then they are not shown any more. Nothing
that was not measured is drawn as a zero: a time without a reading is a hole in the curve.
A cluster without metrics-server, or whose metrics-server is down, at the connection or
later, is looked at again every 5 minutes with one light request: the columns and the charts
come with its first answer, without a new connection.

**M2. In the lists.** The Pods and the Nodes have two columns, "CPU" and "Mémoire", before
"Node" and before the age. They come with the first reading: a cluster without
metrics-server never shows two empty columns. The number is what is used ("120m", "1,5" for
a core and a half, "812 Mi"); the bar after it ends at the limit (at what a Node offers; at
twice the request when there is no limit), its fill is what is used and its tick what is
asked for. An object that asks for nothing and has no limit has its number and no bar. "–"
is a Pod that was not measured (it did not start, it ended). From 90 % of its limit on, the
number and the bar of a Pod take the colour of a problem; a Node near what it offers is
only busy. The tooltip says the three numbers in full. A click on a header sorts, the
largest first; new readings never move the rows of a list in use, as any other update. Short
of room, "Node" goes first, then "Mémoire" and "CPU", before a name is cut.

**M3. A container.** Under its name in "Conteneurs": the CPU and the memory it uses, each
with its bar and its limit ("212m / 1 cœur", "18m sans limite"). Not measured, what it asks
for and its limit are written instead. Nothing when nothing is known. Here as everywhere, the
word after an amount agrees with the number as it is written: "1,5 cœur" in French, "1.5 cores"
in English, "2 cœurs" for 1 960 thousandths.

**M4. "Consommation".** In the Overview of a Pod (after its cause), of a Node and of a
workload (Deployment, ReplicaSet, StatefulSet, DaemonSet, Job), before the rest: two
charts side by side, one above the other when the page is narrow, for the CPU and the
memory. Above each, what is used now and what that is of the limit ("82 % de la limite"),
of what a Node offers, or of what is asked for when there is no limit. The curve covers the
last 5, 15, 30 or 60 minutes, the shortest that holds every reading; a thin vertical line
shows where they begin ("Mesuré depuis 08:29"). The limit is a solid line, what is asked for
a dashed one, both named under the chart with their value. A reading above 90 % of the limit
has a red dot. A workload is the sum of its Pods that were measured ("Somme de 3 Pods
mesurés"); its past stays the sum of the Pods it had then. What it asks for and its limit
count every Pod that did not end, measured or not: that much is reserved.

The pointer shows the reading under it. A chart takes the focus (Tab): ← and → mark a
reading on both charts, Home and End the first and the last, Escape releases it. `t`, or
"En tableau" in the heading, shows the readings as a table, the last one first.

Without numbers the section is one sentence, and no chart: "Première mesure en cours…", no
metrics-server on the cluster, a refusal (403), a failure with its code (over the last
charts while they are still shown), or "metrics-server n'a encore rien mesuré ici" (a Pod
that did not start, a Node that is down).

**M5. The free room.** On the Overview, the bars of "Place libre" for the CPU and the memory
have a thin bar inside: what the Nodes really use, "utilisé" in the legend, in the tooltip
and in the table. It does not change what is free: the scheduler counts what is asked for.
It is not drawn when a Node that is ready was not measured.

**M6. The past.** Once the context has its Prometheus (M7), "Consommation" of a Pod, a Node
or a workload (M4) has a period, "1 h", "24 h" or "7 j", the same for every object: a click,
or `1` `2` `3`. The curves are asked as the object opens, and are full at once. A point is a
minute, ten minutes or an hour: the mean of the CPU and the highest of the memory since the
point before, so that a peak of memory is never lost. The end of the curve is the present,
from the readings of the app (M1), put together the same way. Under the chart, a time axis
and "Pic", the highest point with its time. Where Prometheus kept nothing the curve has a
hole, never a zero nor a line across. A limit or a request more than three times over the
top of the curve would flatten it: it leaves the frame, and the legend says so ("Limite
6 cœurs ↑"). The marks and the table (M4) read the same points.

One word before the period says where the curves come from: "Prometheus" or
"metrics-server". It opens the setting (M7). Without a Prometheus picked there is no word, no
period and no request: the charts are those of M4.

**M7. "Historique Prometheus…".** In the "⋯" menu of the sidebar foot, after the settings of
the assistant, in the palette, and under the word over the charts. Off until the user picks
a Service, for each context on its own; kept in `preferences.toml`, never in
`settings.toml`. As it opens, the app lists the Services of the cluster once and proposes
those that look like a Prometheus, by the labels and the names of kube-prometheus-stack, the
Prometheus Operator, VictoriaMetrics and Thanos Query, the most likely first and already in
the field. Nothing is asked of it before "Utiliser". Another can be written:
`namespace/service:port`, with a path after it for a server that has one. "Désactiver" goes
back to M4. Escape and "Annuler" change nothing.

**M8. Through the API server only.** The app reaches the Prometheus through the proxy of the
Services, with the account of the context: no other address, no password, no port-forward.
The account needs `get` on `services/proxy` for that Service. A Prometheus behind a password
or a certificate of its own cannot be read this way, and the app says so. The names of the
objects are escaped before they go into a query, and a Service whose name could leave its
path is refused.

**M9. When it cannot be read.** One sentence under the charts, with what to do: a refusal
(403) with its `kubectl auth can-i` command to copy, a Service that is not there or has no
Pod ready, no answer in 20 s, an answer over 1 MiB, something that is not a Prometheus, one
that holds several clusters (their numbers would be added up). The charts then show the last
curves read, else the readings of the app. It is tried again after 2 minutes, a refusal after
10, or when the setting opens. "Prometheus n'a rien gardé de cet objet…" is said when it
answers and knows nothing of the object.

**M10. What it counts.** The metrics of cAdvisor, which every such stack keeps:
`container_cpu_usage_seconds_total` and `container_memory_working_set_bytes`. A workload is
the sum of the Pods it had at each time, found by their names: Prometheus does not keep who
owned them. A Node is what the whole machine used; a Prometheus that dropped that total, as
kube-prometheus-stack does, gives the sum of its containers instead: the chart says so
("Somme des conteneurs du Node, sans le système…") and does not mix it with the readings of
the app.

**M11. "Dimensionnement".** The first entry of "Workloads" in the sidebar, and in the palette:
what the Deployments, the StatefulSets and the DaemonSets ask for, beside what they used over 7
days. It changes nothing in the cluster. Its numbers come from the Prometheus of the context
(M7) and from nothing else: without one the page says that it needs one and opens the setting.
It never proposes a value from the readings of metrics-server, which know the present only.
- One row per workload, one Pod of it: the CPU and the memory used, what is asked for, a bar as
  in M2 (it ends at the limit, else at twice the request). The numbers of its containers are
  added up, sidecars included; init containers are not in them.
- Two groups, one after the other, each a tab (`1` all, `2` "À relever", `3` "À baisser"). "À
  relever" says why, the worst first (M13). "À baisser" says what is reserved for nothing, for
  all its Pods, the largest share of the cluster first.
- Then three folded lines: what needs no change, what was not seen long enough (M14), what a
  VerticalPodAutoscaler looks after (M14).
- A group shows 200 rows at most and says how many are left: a namespace narrows it. The sentence
  and the counts know them all.
- One sentence on top: what the rows of "À baisser" add up to, and how many workloads may run
  short. Under it, the share of what the Nodes offer.
- `j` `k` and the arrows move from row to row; Enter, a click, → and ← unfold a row and fold it;
  `c` copies the YAML of the unfolded row, `r` reads again. The namespace token of every list
  (V3) narrows the page. In a narrow window the bars go first, then the kind and the namespace.
- The page says what it read and when. What a workload asks for is read at the same time as what
  it used, and again when the page opens.

**M12. What is compared.** The CPU is the one its busiest Pod goes over 5 % of the time only: at
each time the highest of its Pods, by means of 5 minutes, then the 95th percentile of 7 days. The
memory is the highest any of its Pods reached in 7 days (`container_memory_working_set_bytes`),
never a mean: what goes over a limit is killed. The Pods that are gone count, by their names (M10).
Two workloads whose Pods cannot be told apart by their names have no numbers.
"En trop" is what the values proposed give back: what the scheduler reserves for a Pod now (the
sidecars with the containers, an init container when it asks for more than they do together), less
what it would reserve, for every Pod that did not end. A DaemonSet has one Pod per Node, so it
counts them all. No price: the app does not know any.

**M13. The value proposed**, for each container and for each of the two:
- **CPU**: what M12 says. **Memory**: the peak and 20 % more. Always rounded up, to a value a
  person would write: 10, 15, 20, 25, 30, 40, 50, 60, 80 thousandths of a core and the same ten,
  a hundred, a thousand times larger; 32, 40, 48, 64, 80, 96, 128 Mi and so on. 10m and 32 Mi at
  the least.
- **Under a HorizontalPodAutoscaler on a percentage of the request** the value is what is used
  divided by that percentage (for the memory, when that is more than 20 %), else it would add Pods
  for nothing. The row has the tag "HPA", and unfolded it says from what use on Pods are added now
  and after. One that targets anything else changes nothing here.
- **A request is lowered** only when the value proposed is three quarters of it or less, and a
  workload is in "À baisser" only when it gives back 50m or 64 Mi over all its Pods.
- **A request is raised** when the use is over it, or when there is none.
- **A limit is never lowered**: it reserves nothing. It is raised by half when the use reached 90 %
  of it, or when the container was killed for lack of memory (`OOMKilled`) in the last 7 days. What
  it needed then is not known, as the limit cut it: the page says so.
- The reasons to raise, the worst first: killed for lack of memory; memory at 90 % of its limit;
  peak over the request; no request of memory; CPU at 90 % of its limit; CPU over the request; no
  request of CPU. The first two have the colour of a problem, the others the one of a warning.
- When every request equals its limit (the class Guaranteed) and the values proposed change that,
  the page says it: such Pods are the last ones to be evicted.

**M14. When nothing is proposed.** A container seen for less than 5 days out of 7 (120 hours: that
always holds three working days) has its numbers, how much was seen, and no value. A workload
whose containers are all in that case is in the folded line "Pas assez de mesures", unless it was
killed for lack of memory or is near its limit: then it is in "À relever", without a value. One
that a VerticalPodAutoscaler targets is in another line, whatever its mode: it is the one that
chooses, or advises. Jobs, CronJobs, and Pods that no Deployment, StatefulSet or DaemonSet made are
not on the page, and it says so.

**M15. The way out.** Unfolded, a row has the containers with what each used, asks for, would ask
for and its limit, then the YAML to copy: the `resources` of the containers that change, whole,
with what the workload asks for beside the CPU and the memory (a GPU, `ephemeral-storage`). For
that the app reads the workload once, as it unfolds. A container that is in the Pods and not in the
workload was added as they were made (Istio): it has its line and its values, "ajouté au Pod", and
is not in the YAML. "Éditer…" opens the editor of the workload (D1) with the same values already
written; nothing is sent before "Vérifier…" and its popup (L8). When Argo CD manages the workload
the row says that a sync can undo an edit: the YAML belongs in Git.

**M16. What the Prometheus is asked.** Three queries for a group of namespaces, one after the
other, the lightest first: the peak of the memory, the hours seen, the CPU. The Prometheus works
the 7 days out itself and answers one number per container. Reading the curves instead would make
it read as many samples and answer 300 times more. A group is at most 300 running containers and 40
namespaces (a larger namespace is alone in its group), those that reserve the most first. At most
10 groups by themselves, then "Lire la suite". Nothing is asked again by itself: what was read
answers for an hour, and `r` reads again. The page closed, the reading stops.

**M17. When it cannot be read.** An answer has 20 s and 4 MiB at most. A group that is too slow, too
large or that the Prometheus refuses is left aside and the next one is asked; the second in a row
stops the reading. Anything else (a refusal, no Pod ready, not a Prometheus, several clusters)
stops it at once, for the reasons of M9. What was read before stays on the page, with why it is not
whole and "Réessayer". When the HorizontalPodAutoscalers or the VerticalPodAutoscalers cannot be
listed, the page says it: a value could then fight one of them.

**M18. What stays in the app.** The numbers stay in memory: never on the disk, in a log, in the
diagnostic report or given to the assistant. Of a volume nearly full the assistant reads what the
list of the problems gives it: its claim, its namespace, how serious it is and the Pods it is for (I3).

**M19. How full a volume is.** The list of the PersistentVolumeClaims has two columns after the
status. "Occupation": what is used of what size, in per cent, and a bar as in M2; a click on its
header sorts, the fullest first. "Plein dans": the time left (M22), or "–"; a click sorts, the soonest
first. A per cent is rounded, but it never reads 90 before the warning nor 100 while there is room. The number is what the kubelet measured on the Node where a Pod mounts the
volume (`kubelet_volume_stats_*`), as the Prometheus of the context kept it (M7) at the last
minute: never the size asked for, never an older number. The size is what the Pods can write,
used and free together, as `df` counts: a file system keeps a part for itself. A volume can be
out of inodes with room left: the fuller of the two is the one that is shown, sorted and coloured,
and the inodes are named when they are the one. From 90 % on, the number and the bar take the
colour of a warning. New numbers never move the rows of a list in use (M2).
Without a Prometheus picked there is no column and no request: one quiet word over the list says
that a Prometheus gives these numbers, and opens the setting (M7). The kubelet is never asked: it
would take the right `nodes/proxy`, which is the one to run commands in every Pod.

**M20. Not measured.** "–", never 0 %, with its reason in the tooltip and in the detail: the claim
has no volume yet; no Pod that runs mounts it, and what it held is not known since; it is a raw
block device, whose Pod alone knows what it holds; its storage driver gives no measure, or its Pod
just started. A driver that gives a size without what is used and what is free is not measured
either. hostPath volumes are never measured by the kubelet. The reason about the Pods is only
given when the app holds them. When the Prometheus keeps the measure of no volume at all, there is
no column, and the word over the list says so. Only a request for every namespace can tell: with
namespaces picked, a claim without a number has its dash and its reason, whatever the others have.

**M21. The disk behind.** A volume that is a folder of a disk shared with others (`local`, NFS, some
provisioners) is measured as that whole disk, the same for every claim on it. The app says it when
the size measured is more than one and a half times the one of the claim: "Mesure le disque entier".
Nothing is ever added up between claims. A size of 1 PiB or more is how a file system says that it
has no end (EFS): what is used is shown, without a size, a bar nor a date.

**M22. In how long it is full.** In the detail and in the tooltips of the list, in words: "Plein dans
3 jours environ, au rythme des dernières 24 h"; "≈ 3 jours" in the column. From one point an hour over the last 24 hours, for
the bytes and for the inodes; the first of the two to be full is the one that is told.
- **The pace** is what was gained between the first point and the last, divided by the time between
  them. What is left now, divided by the pace, is the time. Under 48 hours it is told in hours, then
  in days, always with "environ".
- **A clean-up** is a fall of 5 % of the size or more from one hour to the next; falls that follow
  each other are one. After one clean-up the pace is counted since it, and the words say so ("au
  rythme observé depuis le nettoyage de 14:00"). After two or more, cleaning is part of its life:
  the pace is the one of the whole 24 hours.
- **Too soon**: less than 6 hours of points, or less than 6 hours since the clean-up.
- **It does not grow**: nothing was gained. **Not before a month**: the time is over 30 days; no date
  is given so far from one day of measures.
- **It goes by leaps**, and no date is given: a single hour made more than half of what was gained
  (a restore, an import), or the curve strays from the straight line between its first and last point
  by more than half of what was gained. When it does not grow or not before a month, the same is said
  of a curve that strays by more than half of the room left.
- **Full**: nothing is left.
Nothing is drawn after the present: the estimate is words, never a line of the chart.

**M23. The detail of a claim.** "Occupation" comes first in its Overview: what is used of what size and
in per cent, in how long it is full (M22), then the curve over "1 h", "24 h" or "7 j" with the periods,
the axis, the marks, the keyboard and the table of M6. The size is its limit, a solid line, and the top
of the frame: a curve at the bottom is a volume with room. The curve ends on what is used now, the
number written over it. It is always the one of the bytes: when the inodes are the ones told, it is
named "Espace". Under it, the inodes in one line, and what the numbers do not say (M20, M21). The Pods that mount it are in "Liés". Without a Prometheus
the section is one sentence that opens the setting. A claim without a volume says why under
"Utilisation", from the newest of its Events about it (D6): its StorageClass does not exist, or it
waits for a Pod (`WaitForFirstConsumer`), only while none mounts the claim. When they say neither,
it says that no volume is bound yet, and nothing of its class, which is not read.

**M24. What the Prometheus is asked.** For the list, one request: the used, free and total bytes and
inodes of the volumes of the namespaces shown, over the last 24 hours, one point an hour, the last one
now. It is sent when the list or a claim shows, then every 5 minutes while it does, and answers for the
details opened from it. One more request for the curve of a detail (M6). For the problems (I3), one small
request every 10 minutes, whatever shows: the same numbers at the last minute, of the volumes that are 90 %
full only, so that a cluster without one answers nothing. The same volume is measured by
each Node that mounts it and by each replica of a Prometheus: the highest is kept, never a sum. One that
holds several clusters is refused (M9). An answer has 20 s and 8 MiB at most, about 1 500 claims: above,
the app says to pick a namespace.

**M25. When it cannot be read.** The reasons and the pace are those of M9, in the word over the list and in
the section of the detail. The numbers read before stay for 15 minutes, then they go: nothing old is shown
as the present. They stay in memory (M18).

## H1 to H9: the Helm releases

**H1. The list.** "Helm" is a section of the sidebar, after "Storage", with one entry,
"Releases": there when the cluster lets the account list Secrets, as any entry. Helm keeps
one Secret per revision of a release; the app lists the labels of those Secrets and never
their content. One row per release and namespace: its name, its status, its last revision,
when that revision was written. There is no "Chart" column: the chart is in the content.
Every rule of a list holds (V1, V3, V8). "failed" is critical; a revision that has been
pending or uninstalling for more than 15 minutes is a warning, since Helm was most likely
stopped in the middle; a release removed with its history kept is quiet.

An account that may not list the Secrets of every namespace sees the releases of the
namespaces whose Secrets the app already follows, under the banner of a refused list and
the sentence "Seules les releases des namespaces suivis par l'app sont listées."

**H2. No release.** "Aucune release Helm", then why that may be right: an application
deployed by Argo CD usually has none, since Argo CD applies the chart itself. On a cluster
that serves the Applications of Argo CD, "Cherchez-la dans Applications." follows.

**H3. A release.** A detail (V4) with its Overview only: no Events, no YAML. Its status in
the header, and "Release Helm dans <namespace>": a release is no kind of Kubernetes, so its
name follows the language of the app, in a refusal too; its history, the last revision first, each with its number, its status and its
date (100 at most, then how many are older); then its content. No Edit and no Delete: the
objects of a release are Helm's. Its two actions are "Mettre à jour…" and "Revenir en
arrière…" (H5). The app does not install a release, does not uninstall one, and does not add
a repository to `helm`.

**H4. Its content.** The chart and its version, the version of the application, the
description, the values, the notes and the objects are in the Secret of a revision. The
values often hold passwords, so they follow the rules of the values of a Secret (D4):
"Afficher le contenu" reads the last revision, a click on a line of the history reads that
one, each with one GET of one Secret, without a confirmation; the button ignores clicks
for 500 ms after the detail opened. Then four tabs: "Valeurs définies" (what was given at the
install or the upgrade), "Toutes les valeurs" (the same over the defaults of the chart, as
`helm get values --all` says them), "Notes" and "Objets". An object of a kind the app
opens is a link; the others are written as text. The manifest itself is not shown. "Copier"
copies the values shown, with the rule of the clipboard of D4.

The content goes with "Masquer", when you leave the release (a tab change keeps it), when
the connection ends, and when the release changes ("La release a changé : contenu
masqué"). A 403 is the banner of D4, with its command. A content of more than 32 MiB once unpacked is
not read, and the section says so. The content is never given to the assistant, a log, the
disk or the diagnostic report: the assistant reads what the list shows.

**H5. Changing a release.** Both actions run the `helm` of the user, found and started as
`kubectl` is, on the context of the app (`--kube-context`, the same kubeconfig files). It is
looked for each time a release is opened. Without it, neither action is there and the
Overview says "Pour mettre à jour cette release ou revenir en arrière, installez helm sur
cet ordinateur." An upgrade needs Helm 3.13 or later (`--dry-run=server`); a roll back takes
any Helm 3 or 4. The two actions are in the bar of the detail, the menu of a row and the
palette. Each opens a page in the place of the Overview, without tabs: nothing is sent to the
cluster before the popup of L8 is confirmed.

A change is prepared from the last revision. When another one comes meanwhile, the page
starts again from it, unless something was typed: then the next step says so, and
"Recharger" starts again, dimmed offline as in L8. The last check is made after the popup: the
last revision must still be the one shown, and no operation of Helm pending. Otherwise nothing
is sent, and the page comes back with what was typed and the reason. A 403 on the Secrets of
the release, at the start or at the last check, comes with its `kubectl auth can-i` command to
copy.

**H6. Preparing an upgrade.** At the left, the values the user gave to the last revision, as
text; not the defaults of the chart. What is on screen is what is applied, whole
(`--reset-values`): a line that is removed goes back to the default of the chart. "Rétablir"
puts the values of the revision back. A second YAML document is refused, since Helm would
read the first one only. At the right, where the chart comes from:

- "Garder <chart> <version>": the same chart, made again from the Secret of the release. Helm
  does not keep the charts it depends on: when there are any, this choice is off and names
  them, and another version is looked for at once;
- "Une autre version": the versions of a chart of that name in the repositories `helm`
  already knows, from the list it keeps on this computer. "Actualiser" is the only thing that
  runs `helm repo update`;
- "Une adresse": an `oci://` reference or the URL of a repository, and a version (the last one
  when it is empty). An address with a password in it is refused: `helm registry login` and
  `helm repo add` are where one goes;
- "Un fichier de cet ordinateur": a folder or a `.tgz`.

A chart that lacks one of its dependencies is refused, with their names. One case cannot be
seen: a chart without `Chart.lock` whose dependencies were all turned off by the values of
that revision. Helm keeps no trace of them; "Garder" then gives a chart that cannot turn them
back on.

"Voir ce qui change" has `helm` simulate the upgrade on the cluster (a dry run). A refusal
comes over the editor with what `helm` said, and the text stays. "Annuler" goes back to the
Overview without a question. Any other way out of a changed editor asks "Abandonner les
modifications ?", as the editor of the YAML tab does; Escape leaves the field first.

**H7. What changes.** The objects, each "modifié", "ajouté" or "supprimé" (in red), with the
fields of a changed one before and after; the first one is unfolded. Then the version of the
chart and of its application, the values, and what the chart runs around the change (its
hooks). 500 objects at most, then how many more. **A value of a Secret is never shown**, nor
any text that repeats one, in the values, a ConfigMap or the environment of a container:
"valeur masquée". The editor shows the values as they are: it is where they are typed.
"Modifier" or Escape goes back to the editor.

The popup of L8 then says the release, the revision ("14 → 15"), the chart, how many objects
change, and what the chart runs before and after. It has one box, not ticked: "Revenir à la
révision 14 si la mise à jour échoue" (`--atomic`, `--rollback-on-failure` with Helm 4), with
which Helm waits for the objects to be ready. Without it Helm does not wait. When the objects
say that Flux deploys the release, the page and the popup warn that Flux will put its own
version back.

**H8. Rolling back.** "Vers quelle révision ?" lists the history: the last revision that
worked is chosen, the one in place cannot be. The page shows what changes as H7 does, read
from the two Secrets: nothing is simulated. Helm writes the revision that comes back as a new
one. Its popup has no box.

**H9. While `helm` runs.** The page of the change closes. A band over the Overview says what
runs and for how long; both actions of that release are off until it ends, and those of the
other releases are not. The user may leave: a toast says how it ended (one at a time: of the
changes that end together, a failure before a success). A failure or a stop
stays over the Overview until "Fermer", with what `helm` said, and "Revenir à la révision
14…" when Helm wrote the revision that failed.

"Arrêter…" is there for an upgrade, on macOS and Linux. It asks in the band, then sends the
signal that Helm handles, and waits: the revision is marked as failed, and the objects already
changed stay as they are. A roll back cannot be stopped, since Helm does not handle it. The
app never kills a `helm` that changes a release: it would leave it locked. Quitting asks
first, then asks `helm` to stop and waits for 10 s at most. Another context can be opened:
`helm` goes on, and the app no longer says how it ends.

The values go to `helm` by its standard input, never in an argument or a file. They, what the
dry run gives and what `helm` says are on the screen only: never in a log, the cache,
`preferences.toml`, the diagnostic report or what the assistant reads. The assistant can
neither open these pages nor propose any of this.

## T1 to T12: the shells

**T1. Opening one.** `s` on a Pod, and every "Shell" button, start the same flow (L8):
the container, then the popup, which names the program that will run and not where it was
chosen: "Ouvrir un shell sh dans le conteneur main". The list of the containers starts on the one
that "Fichiers" starts with (F1). "Ouvrir le shell" opens the shell in
the app; "Dans mon terminal", beside it, opens `kubectl exec` in the terminal of the
system, and is there only when kubectl was found. Tab goes round the three buttons. When the app cannot open
it itself, "Ouvrir le shell" opens the terminal and one line says why: the app is not
connected, or `settings.toml` has a `kubectl debug` template. The popup closes as the shell
opens, which has the keyboard.

**T2. The panel.** At the bottom of the main panel, under the screen shown, whatever it
is: it stays when the screen changes. It exists only while there is a shell. Its line
has one tab per shell, which is the list of what is open: a mark (a ring while it
connects, a green dot while it runs, a dash once it ended, a red diamond when it ended
for a reason to read), the Pod, the container, and a cross that closes it, running or
not, without a question. The namespace and the program are in the tooltip. At the right,
a keycap says how to enter the terminal or how to leave it, then "Agrandir" gives the
panel the place of the screen and "Replier" leaves only its line. Moving to another
screen or region reduces an enlarged panel. The tabs are one Tab stop, with ← and →. The
panel is not drawn over the context picker. It is a third of the window high, 180 to 420
px.

**T3. The keyboard.** While the terminal has the focus, every key is the program's: no
shortcut of the app acts, Escape, Tab, ⌘K and the single letters included. Two keys are
kept, and the panel shows the one that matters: `⇧Esc` leaves, the focus goes back to
the region it came from and the shell goes on; ⌘5 (Ctrl+5 outside macOS, the physical
key) shows the next shell. From the rest of the app, ⌘5 enters the terminal, unfolding
it. The system keeps its own chords (⌘Q, ⌘W, ⌘H). ⌘C copies what is selected and ⌘V
pastes, ⌘A selects everything kept (Ctrl+Shift+C, V and A outside macOS, where Ctrl+C is
the program's). ⇧Page Up and ⇧Page Down, ⇧Home and ⇧End, and the wheel, go through the
lines above; typing comes back to the end, and so does "Revenir à la fin". In a program
that takes the whole screen (`less`, `vim`), the wheel sends arrows. The mouse selects
text, a double click a word. A paste of several lines is announced to the program when
it asked for it (bracketed paste); no escape sequence of a pasted text ends that
announcement early.

**T4. What it draws.** 16 named colours take inks of the app, readable in both modes; an
exact colour is moved towards black or white until it reads (4.5 to 1). Text from the
container is drawn, never obeyed: a program cannot set the title of the window, write in
the clipboard, open a link, ring, or make the terminal type an answer other than the
position of the cursor and what it is. The size follows the panel, and the program is
told. Lines already written keep the width they had. 5 000 lines are kept above the
screen, in memory only.

**T5. The end.** The last screen stays, without a cursor, and a line under it says why:
the shell is closed (with the code when it is not 0), the program was killed, the
connection is lost (what ran may still run), the image has no such program, the account
may not (403, with what the cluster said), the container does not run, the cluster does
not answer. It refuses only with a 401 or a 403; any other answer is a failure, with its HTTP status
and what the cluster said, a plain text of the kubelet too ("error dialing backend: …") but never a
page. The line has "Rouvrir…", which asks again with the same popup
("Conteneur de debug…" when the image has no shell (T7), "Ouvrir dans mon terminal…" after a
403: kubectl may do with less), and "Fermer", as Enter does. Nothing reconnects by itself: it
would be another shell.

**T6. What closes them.** A shell belongs to its context. While one runs, a switch of
context asks first (L2) and names the shells that will close; so does quitting ("Quitter
Kubetaro ?", "Rester", "Quitter"), by the close button of the window, ⌘W or ⌘Q. A copy of
files that runs is asked about in the same way (F9). The Quit
of the Dock and the end of the session of the user cannot wait: the shells close with
the app. Nothing typed or shown is ever in a log, on disk, in the diagnostic report, in
a command or an event of the host, or within reach of the assistant, which never opens a
shell either.

**T7. A shell beside an image that has none.** A debug container is a container added to the
Pod, with an image that has a shell, next to the one aimed at: it sees its processes. The app
opens one by itself, without kubectl, from two places: "Conteneur de debug…" under a shell that
ended because its image has none (T5), and the same button on a row of the list of containers
that `s` opens (`d` on the current row). An init container and a debug container cannot be aimed
at. Someone with a `kubectl debug` template in `settings.toml` keeps it: the same buttons then
open it in the terminal of the system, as does an app that is not connected.

**T8. Its popup.** The one of L8, which first reads the Pod: its button waits for that. It says
the context, the namespace, the Pod, the container aimed at, the image, the rights of the new
container and the account; that the Node downloads the image; that nothing keeps running once
the shell is closed; and that the container stays listed in the Pod, stopped, until the Pod is
replaced, since Kubernetes cannot remove one. The image is a field: `busybox:1.36` at first,
then the last one a debug shell started with, kept in `preferences.toml`. What is typed must be
the name of an image and nothing else, or the button is off and a line says so. The rights are
the ones `kubectl debug` gives (`SYS_PTRACE`, to read the processes). When the container aimed
at does not run, a line says that its processes will not be seen. When a debug container of this
Pod still runs, the popup says which one and its button opens a shell in it, which adds nothing;
"En ajouter un autre" turns the popup into the first form, whose button waits for its guard
again. In the field, Enter goes to that button and never presses it. When the Pod cannot take
one, the popup says why and has no button but "Fermer".

**T9. While it starts.** Its tab is there at once, named after the container aimed at with
"debug", and its terminal says what is going on: the container is being added, the Node
downloads the image and starts it, the app connects. Five minutes at most. Closing the tab stops
waiting.

**T10. Nothing is left running.** The main program of the debug container is not the shell: it
only waits for a sign of the app, every 15 s, on a connection of its own. The shell runs beside
it. When the last shell of the app in it ends or its tab is closed, on a switch of context, when
the app quits, crashes or loses the cluster, that sign stops: the container ends at once, or
after 90 s without a sign, and the cluster ends all that ran in it. So a computer that sleeps
loses its debug shell. A container added by a request whose answer was lost ends the same way.
The app never keeps alive, nor ends, a debug container it did not start.

**T11. When it cannot.** One sentence says which of these it is, with what the cluster said, and
the button that can help. The image cannot be downloaded, or has no `sh`: "Changer d'image…",
the same popup with that image in its field. The account may not: the command that checks it
(`kubectl auth can-i patch pods --subresource=ephemeralcontainers`). A security policy of the
cluster refuses it: "Avec des droits restreints…", the same popup with the rights the
`restricted` profile of `kubectl debug` gives (no capability, no root) and the user of the
container aimed at, 65532 when the Pod does not say. The cluster is older than Kubernetes 1.23;
the Pod is static; it ended, is gone, or another one took its name; the Node cannot start the
container; five minutes went by; the cluster did not answer. It refuses only with a 401 or a 403; any
other answer is a failure, with its HTTP status and what the cluster said (T5): "Le cluster n'a pas pu
ouvrir le conteneur de debug (HTTP 500)". Nothing is tried again by itself. A
connection lost once the shell runs says that the container ends by itself, and not that
something may still run (T5).

**T12. The debug containers of a Pod.** The detail and the lists of containers show them with
their real state, whoever added them. The list that `s` opens leaves out the ones that ended:
they never run again. All of T6 holds for a debug shell, one that still starts included: a
switch of context and quitting ask first, and the assistant can neither open nor propose one.

## F1 to F9: the files of a container

**F1. The tab.** "Fichiers" is a tab of the detail of a Pod (D3), between "Logs" and
"YAML", with the key `f`. It shows one folder of one container at a time and starts at `/`
in the container `kubectl exec` would pick: the one that the annotation
`kubectl.kubernetes.io/default-container` of the Pod names, else its first one. When that one does
not run, it starts in the first that runs, a sidecar after the others (the logs start with the
first container that is not ready, D7). It has no dialog and no tree: a folder takes the
place of the one before.

**F2. Nothing runs unasked.** Reading a folder runs a command in the container, and the
audit log of the cluster may keep its path. So the arrows that pass over the tab run
nothing: it then shows "Lire les fichiers `f`" with that sentence. A click on the tab, `f` or
Enter reads. Nothing is read again by itself, except the folder a file was just sent to. A folder
asked for in a container that does not run is read once it does. Offline, or once the Pod is gone,
the folder on screen stays: "Relire le dossier" is dimmed with the reason, and `r` says it.

**F3. The folder.** One row per entry: its name, its size, when it changed, its owner and
group, its rights. The folders come first, and the links that lead to one with them. A link
says where it leads, struck through when that is nowhere. A name is drawn on one line with
nothing hidden: a new line, a control character or a change of direction is written as in a
program (`\n`, `\u{202e}`); one that is too long is cut before its end, where its extension
is. 5 000 entries at most, and the last line says when there are more. In a narrow window the
owner and the rights go first.

**F4. Moving.** A click on a folder opens it, a click on anything else selects it. The path
is a row of buttons, one per folder; `/` or a click after the last one makes it a field, where
a relative path and `..` work. `j` `k`, the arrows, the page keys, Home and End move the
current row; Enter opens it; ⌫ goes to the parent, on the row one came from; `r` reads
again; ⌘S downloads the current row. Escape closes the field first, then the detail. Another
container starts at its own `/`. Leaving the tab forgets what was read and keeps the place.

**F5. When it cannot.** One sentence in the place of the list, never an empty one, with
"Réessayer": the image has no shell, or no `stat`; the account may not (403, with what the
cluster said, or the rights of the folder); nothing is at that path, or it is not a folder;
the container does not run; the connection is lost; the cluster could not run the command, with its
HTTP status and what it said (T5). When the detail says that the container waits
or ended, the cluster is not asked, and a folder read before stays until "Relire le dossier"
(`r`). Without `tar`, files are still copied one
by one, and "Télécharger le dossier" is off and says why.

**F6. To this computer.** The icon at the end of a row, ⌘S and "Télécharger le dossier" copy
to `~/Downloads`, as D8 does: never over a file (`-1`, `-2`…), for its owner only (0600, 0700
for a folder), never a program. Up to 5 GiB and 100 000 files, which the last line says before
any copy (without a Downloads folder, that there is none); a file over it cannot be asked for.
Once the Pod is gone nothing is copied either way: the buttons and the last line say so. `/`, `/proc`, `/sys` and `/dev` are not copied
whole: they have no end. Until it is whole a copy is named `….part`; stopped, refused or cut,
it is removed.

**F7. A folder is an archive nobody trusts.** A name that is absolute or has a `..` refuses the
whole copy, and nothing of it is kept. No link exists while files are written; only the links
that stay in the copy are made, at the end. Devices, sockets and pipes, the links that lead
out and the names this computer cannot hold are left out, and the last message counts them.
It also says when the account of the container could not read everything.

**F8. To the container.** "Envoyer un fichier…" opens the panel of the system for one file,
then the popup of L8: the context, the Pod, the container, the path, the local file and its
size, whether it replaces a file, and that what is written in a container is lost when its Pod
restarts, except in a volume. The file is written under a hidden name beside its place and
takes its name once it is whole: a cut connection leaves the old file as it was. It never
replaces a folder, nor a file the popup did not show. A replaced file keeps its rights.

**F9. A copy that runs.** One at a time. Its line shows the name, how far it is and "Arrêter",
then where the copy is with "Afficher dans le Finder", or why it failed. It goes on when the
tab is left, as a toast on the other screens with the name of its Pod, which stays until it is
closed. It belongs to its context: a switch (L2) and quitting (T6) ask first. No name, no path and no content is ever in
a log, in the cache, in the diagnostic report, in a command or an event of the host, or within
reach of the assistant, which can neither open this tab nor propose a copy.

## W1 to W7: the way of a request

**W1. What is followed.** The "Pourquoi ?" of a Service, of an Ingress and of an HTTPRoute
follows a request from the Ingress, or from the Gateway to the HTTPRoute of the Gateway API, to
its Service, to the EndpointSlices of the Service, to its Pods, and shows the first place where
it stops, with the fact that proves it. Read only: nothing on the tab changes the cluster. `w`
opens it from the lists of these three kinds, the tab is always there (D3), and `y` copies it
as every other chain (R9). The other routes of the Gateway API (`GRPCRoute`, `TLSRoute`…) are
not followed; a Gateway has no "Pourquoi ?" of its own, it is a step of the one of its routes.

**W2. What is read, and when.** Opening the detail of the object reads the way once; nothing
is read in a list. The Pods are those the app already follows, without a request. The rest is
a few requests on that one namespace, and on those an HTTPRoute sends to, with the limits
written in [network.md](network.md), and no new watch. The way is read again when its Pods
change, when its object changes in its list, after a confirmed action, and every 30 s while
something is wrong or could not be read (what fixes it is often another object), never twice
in 3 s. A whole way is not read again on its own. Leaving the detail stops everything. "lu à
HH:MM" says when it was read: Pods that change explain the way again and leave that time as it is.
Offline, nothing is read and what was read stays (L3).

**W3. Where it stops.** A break is certain when the cluster proves it:
- the Ingress names a class that does not exist (its older annotation needs none), sends to a
  Service that does not exist, or asks for a port, by name or by number, that is not one of
  the Service;
- a TLS Secret of the Ingress does not exist: "À surveiller", since the rest still answers;
- the selector of the Service matches no Pod. When Pods have all its labels but one, the
  sentence names the label, the value they have and theirs; a selector of one label says it
  only when the two values look alike. Pods that have ended do not count;
- the workload whose Pods the Service would select wants Pods and has none;
- no selected Pod is ready. The worst one is the cause, and "Ouvrir Pod ↵" goes on in its own
  "Pourquoi ?". A Service with `publishNotReadyAddresses` sends to them all the same;
- a port of the Service goes to a port name that no selected Pod declares;
- the EndpointSlices hold no ready address;
- a LoadBalancer has no external address: "À surveiller", with the newest Warning Event of the
  Service. From an Ingress or an HTTPRoute, which do not need that address, it is not said.

For an HTTPRoute, before its Services:
- it names no parent, or a Gateway that does not exist, or one whose GatewayClass does not
  exist (looked for only when no controller answered for the Gateway);
- the controller of the Gateway says that the Gateway, or a listener the route comes in
  through, is not ready. A Gateway that waits for its address (`AddressNotAssigned`) is "À
  surveiller";
- the Gateway does not accept the route (condition `Accepted`). The page explains the three
  common reasons: the `allowedRoutes` of the listeners, their host names, a listener that does
  not exist; for any other it gives the reason of the cluster;
- no ReferenceGrant of the namespace of a Service lets the route send to it from its own;
- the controller could not use a backend (condition `ResolvedRefs`) and nothing that was read
  says which one. When what was read says the opposite, that answer is a lead: it is late;
- the controller ignores some rules (condition `PartiallyInvalid`): "À surveiller".

What a controller says is shown in its own words, its condition, its reason and its message.
It is certain only when it is about the object as it is now (`observedGeneration`). A controller
that has not answered for the route is a "Cause probable": it may be late, or not run. A break
of one Gateway of several is "À surveiller", since requests still come in by another.

The first one is the cause, in this order: what stops every request, then what bothers it.
The others are in "Autres pistes". What rests on a list of Pods that is not live is a "Cause
probable", as serious as with a live one, with the same red dot, unless the EndpointSlices, which
were just read, prove it: "La liste des Pods n'est peut-être pas à jour" is then not said.
Nothing records since when a Service is in that state: no time is given, and "Ce qui a changé
juste avant" (J5) is not offered.

**W4. Leads, and what is normal.** A lead alone is never a cause: the way is drawn whole, its
headline says that nothing blocks, and the lead is in "Autres pistes": a port number that no
Pod declares while they declare others (a container can listen without declaring it), an
Ingress without a class in a cluster that has no default one, an Ingress without an address (some
controllers never write it), a Service without a selector and without an address, a rule of an
HTTPRoute with neither a backend nor a redirect (a "Cause probable" when no rule has one), and
all that is wrong behind a Service whose weight is 0, since nothing is sent to it. These are not
problems, and the page says why: a Service without a selector, a headless one, an
`ExternalName`, and a workload scaled to 0, named as a choice, without red nor dot. A NetworkPolicy that limits
what comes in to the Pods is a line under the chain, "À vérifier", never a cause; it ends with
"Voir qui peut entrer" (E10). None of this
makes an issue of the Issues screen, and no Service is counted there for having no Pod.

**W5. How it is drawn.** As every chain (R9): the cause first, the start last, each edge named
("pointe vers", "adresses", "envoie vers le port 80"). A break of the Ingress itself or of the
Service it names stands right before it; Pods are 3 at most, those that are not ready first,
then a folded "+n Pods". An Ingress with several Services shows them side by side, each with
its ready Pods, or only the one that breaks. Under it, "Routes" lists where each host and path
goes, and the header says how many routes the cause concerns. The raw box is the proof: the
selector, the ports of the Service, or the words of the controller.

The Gateways of an HTTPRoute, 3 at most, stand after it, since the requests come from them
("envoie par le listener https"); the one that keeps the requests out is the cause, so it comes
first, and the route is "rattachée à" it. The weights and the several backends of a rule are
shown in "Routes" and never judged. A backend that is not a Service, and a parent that is not a
Gateway (a Service, for a mesh), are named and not followed. A rule that matches a header or a
query parameter shows its name, never the value it must have.

**W6. What could not be read.** A refused step (403) names the right that is missing and its
`kubectl auth can-i` command, once, even when several Services miss it. The command names the
context and has "Copier la commande", as the one of a refused list. The step proves nothing, and
the other steps are still shown. It is not asked again while the same detail stays open. The
headline then says "rien ne bloque dans ce qui a pu être lu", never more. The same goes for a
read that failed, for the Pods of a namespace the app does not follow, for the Services past the
tenth, and for the Gateways past the third.

**W7. What it never says.** The app sends no request to the Service, nor to the Gateway.
Without a break, the page lists what was checked and says so; it never says that the Service
answers. A TLS Secret is a name and whether it exists, read without its contents. The assistant
does not read this chain.

## B1 to B9: an object that does not go away

**B1. What is said.** An object that somebody deleted and that is still there (its
`metadata.deletionTimestamp` is set) has the "Pourquoi ?" tab whatever its kind, right after
"Vue d'ensemble" (D3), and "Terminating", Kubernetes' word, beside its kind (D2; the badge of a
Pod says it already, in the list too, until the Pod is gone: `kubectl get pods` prints the word of
its container again, "Error" or "Completed", once its containers have ended). The tab says since when, what keeps it, and what the app cannot know. It
takes the place of the other "Pourquoi ?" of the object: once it is being deleted, that is the
question. Read only: the two actions of B7 and B8 ask first. Once the object is gone, the tab
says so.

**B2. When it is stuck.** An object is stuck 2 minutes after the time Kubernetes set for it to
go, the end of its grace period: before, it takes the time it takes. The tab is there from the
first second, names what the object waits for, says that nothing is late, marks no cause and no
severity, and offers neither of the red actions. The request is dated from that time less the grace period of the
object ("Suppression demandée il y a 2d14h"); a Pod also shows its grace period ("Délai
d'arrêt 30s, passé depuis 17m").

**B3. What keeps it.** In this order: what is broken and proven, what is broken and likely, what
only waits. The first one is the cause, the others are in "Autres pistes" (R2). What is broken
is red; what only waits is amber, its tag "Cause racine" too:
- a Namespace: an API that does not answer (its condition
  `NamespaceDeletionDiscoveryFailure` names the group; the APIService says why and which
  Service serves it), a deletion that fails (`NamespaceDeletionContentFailure`, but not when it
  only says that objects remain), the objects it still holds (`NamespaceContentRemaining`: how
  many of each kind in "Ce qui reste", and their names, those a finalizer keeps first);
- a PersistentVolumeClaim: the Pods that use it, those that ended too, since only their deletion
  frees it; a Pod that waits for a Node does not;
- a CustomResourceDefinition: the objects of its kind, or their deletion that fails;
- a PersistentVolume: the claim it is still bound to, or its disk that could not be deleted;
- a Pod: its Node that does not answer or does not exist any more; else the containers its Node
  has not said stopped;
- an object deleted in the foreground: the objects it owns that ask to go first
  (`blockOwnerDeletion`), for the kinds whose children the app knows (ReplicaSets, Jobs, Pods,
  CertificateRequests);
- an Argo CD Application: what its `DeletionError` condition says;
- a finalizer whose controller does not run (B5), then the finalizers for which nothing says
  more.

Each object named opens with ↵ or a double click. The last thing the cluster said is wrong with
the object since its deletion was asked for (a Warning Event, a condition that is `False`) is a
line under the chain when it is not the cause.

**B4. Finalizers.** Each finalizer has its section under the chain: who removes it ("Retiré
par") and what stays behind when it is taken away by hand ("À la main"), one plain sentence
each. The app knows those of Kubernetes, of cloud load balancers and disks, of Argo CD, External
Secrets, Flux, Karpenter, cert-manager and the AWS load balancer controller
(`KnownFinalizer`). For any other it says "Inconnu de l'app", shows its name as it is, and its
domain as a hint of who may have put it there, never as an answer. 10 finalizers at most, then
their number. The one a Namespace keeps in its spec (`kubernetes`) is not a step: it goes with
what the Namespace holds, nobody removes it alone, and the app never offers to.

**B5. A controller that does not run.** Said only from a fact: Pods with the label of its usual
install, none of them ready. It is a "Cause probable", never a certain one, since another
copy may do the work. No Pod with that label is said as such ("il n'est plus là, ou il est
installé autrement") and is a lead too. For a controller inside Kubernetes, or one that nothing
names the same way everywhere, and when the app does not follow the Pods of every namespace, the
section says that the app cannot see whether it runs.

**B6. What is read, and when.** Nothing in a list. Opening the detail of an object that is being
deleted reads it once, then what its kind needs, with the limits written in
[network.md](network.md) and no new watch; the Pods and the Events are those the app holds. It
is read again when its row changes, after a confirmed action, and every 30 s while the object is
there, since what keeps it goes elsewhere in the cluster, never twice in 3 s. Of a Pod, an
ExternalSecret, a store or a Secret that the app watches itself, the change that counts is that
it went, that another one took its name, or that nobody deletes it any more. Whatever the kind,
that change drops what was read at once, with the actions it offered, and the object is read
again without waiting for the 30 s. Leaving the detail stops everything; offline, nothing is read and
what was read stays, with "lu à HH:MM" (L3), the controller that does not answer too; the Pods that
keep the object are then a "Cause probable", in the same place. Only names, kinds, dates, finalizers
and conditions are kept: a Secret and a ConfigMap are read in metadata form. A step that is refused
(403) names the missing right and its `kubectl auth can-i` command, as in W6, hides nothing else and
is not asked again while the detail stays open.

**B7. Taking a finalizer away.** "Copier la commande" copies the `kubectl patch` of that one
finalizer, with its context: it is never run, and `kubectl` refuses it when the list changed.
"Retirer ce finalizer…", in red, is offered once the object is stuck and goes through the popup
of L8: the finalizer, what keeps the object after it ("Restera"), what stays behind, and that a
finalizer cannot be put back on an object that is being deleted. The host reads the object when
the popup opens and again when it is confirmed; nothing is sent when nobody deletes the object
any more, when the finalizer is gone, or when what remains is no longer what the popup said. One
finalizer at a time, never a group, never from the palette or the assistant.

**B8. Forcing a Pod.** "Forcer la suppression…", in red, is offered only for a Pod that is stuck,
whose Node does not answer or does not exist, and that no finalizer keeps (it would stay all the
same). The popup of L8 names the Node, says that the containers may still run there and that a
StatefulSet could start a second Pod on the same disk. The host sends the `DELETE` of L8 with a
grace period of 0. Its target is the Pod that was read, by its uid: the host opens no popup when
the Pod it holds under that name is another one, or is not being deleted any more, since a
StatefulSet gives the name of a Pod that went to the next one.

**B9. In "Problèmes".** 15 minutes after the time it had to go, an object that is still there is
one row of "À surveiller" among the open issues, "… reste bloqué en Terminating", dated from that
time, and one of "Résolus aujourd'hui" once it is gone: a Pod, an
ExternalSecret, a Namespace, a PersistentVolumeClaim, an Application or a Certificate. ↵, `w` and
"Ouvrir" lead to its "Pourquoi ?". It costs no request: these are the kinds the app already
reads for the Issues or the dashboard (I3). The other kinds are not there, a
CustomResourceDefinition or a PersistentVolume for instance: only their detail says it.

## A1 to A9: a workload that does not scale

**A1. What is followed.** The "Pourquoi ?" of a HorizontalPodAutoscaler, of a ScaledObject and of
a ScaledJob of KEDA, and of a workload one of them drives, follows a scale-up from the metric to
the Nodes and names the step that blocks. So does the one of a Deployment, a StatefulSet, a
ReplicaSet or a Rollout that nothing drives, when it lacks Pods for lack of room, because they
are refused, or when what would say why (its ReplicaSets, the Events of a StatefulSet) could not be
read: the page then names the missing right (A8). The detail of a Pod that waits for room on a Node says the last step: the NodePool or
the NodeClaim it waits for, else the Pod itself, then the room (A5). When the chain of the core
holds another cause (a Secret that is missing), that chain stays and the room is under it. An
object that is being deleted has the "Pourquoi ?" of its deletion instead (B1). Read only: nothing on the tab changes the cluster, and no button edits an autoscaler. A
Rollout is named and its Pods are followed, nothing more (its page is the one of Argo).

**A2. The road.** Always in the order in which the controllers work, whatever blocks:
1. KEDA, when a ScaledObject owns the autoscaler: ready, paused, in fallback, its triggers;
2. the workload: it exists, it is not scaled to 0 (which turns the autoscaler off), no other
   autoscaler counts the same Pods;
3. the metric: it can be read;
4. what is asked for now, against the target;
5. the bounds: the minimum and the maximum;
6. the pace: the policies and the stabilization window;
7. the creation of the Pods: a quota, an admission webhook, a Pod of a StatefulSet that the next
   ones wait for;
8. the room on the Nodes, and whether something adds a Node (A5).

"Le chemin" draws them under the chain, one line per step: its mark, its name, what it says, its
numbers. The mark tells by its shape first: a check when it passes, a cross on a red disc when it
is broken, a dash in an amber ring for a limit, a choice or a lead, an empty dashed ring under way,
a "?" when it is not known, an empty ring when it was not reached because one before it stops the
autoscaler: a metric, and what is counted with it, when KEDA lost its only trigger or has no
autoscaler (it could not make one, or it is paused); the room, when the Pods are refused before they
exist or when there is none. An autoscaler of KEDA that could not be read may be there: its steps are
not known. The line between two marks is dashed after the step that stops. The metric has a small
bar with its target as a tick. What the blocked step is made of stands beside the road, under it
when the page is narrow: the room and the new Node (A5), the triggers of KEDA (A6), the metrics
when there are several, the lines of the quota. The steps after the bounds are still read then: the Pods asked for before may be
missing for a reason of their own.

**A3. What blocks.** The first one is the cause, the others are in "Autres pistes" (R2): what is
proven goes before a lead; then what is broken, what is a limit, and what somebody chose (a pause,
a workload scaled to 0), both in amber and never red; among equals, the first one on the road. A
paused Deployment or Rollout still gets the Pods of the version it has, which a line says; one
that was created in pause has started none, and its pause is what blocks. What an
autoscaler, KEDA, the scheduler or Karpenter writes of itself is a proof, and its words are the
raw message. A lead is a "Cause probable": one metric of several that is not read, another
autoscaler on the same workload that no condition reports, an autoscaler that no controller
answered for. The tolerance (10 % when nothing else is set) is said, never a block. When a rule of
Kyverno or of Gatekeeper refuses the Pods, the title and the road name the rule, and "Ouvrir la règle"
opens it (X13).

**A4. When nothing blocks.** The answer is a sentence with its numbers, never "tout va bien"
alone: "3 Pods suffisent : 41 % pour une cible de 70 %". So are a metric over its target by less
than the tolerance, a scale-up under way, and KEDA that sees nothing to do. When nothing explains
the missing Pods, the page says so and what was checked; when a step could not be read, it says
"rien ne bloque dans ce qui a pu être lu", never more. When a list was cut at its limit (A8) and
what was looked for is not in the part that was read, it does not say that nothing blocks: "Ce qui
bloque web n'a peut-être pas été lu", or that Pods are missing and nothing explains it. No dot on the tab, and no issue in
"Problèmes".

**A5. No room on the Nodes.** The message of the scheduler is read into its reasons, each with how
many Nodes give it: CPU, memory, another resource, the number of Pods, a taint, the affinity, the
spread, a cordoned Node, the zone or the limit of a volume, a claim, a port. A Node can give two
reasons, so they add up to more than the Nodes. A reason the app does not know is shown as it is.
Then whether something adds a Node, from what the cluster-autoscaler or Karpenter says of the Pod
that waits for the longest: one is on its way; it started and is stuck, with the step (launch,
registration, initialization) and the condition of its NodeClaim; none would help, and why; every
group or NodePool is at its limit; nothing was said. When the app sees neither, it says that it
sees none, and that the autoscaler of a managed cluster can be out of sight. It never says that
nothing will add a Node. All of it is in amber, "À surveiller", as the Pod is in "Problèmes" (I3),
and it lights no dot on the tab. When the workload has no Pod that is ready it is in red,
"Critique", with the dot, as its workload is there. The page of the Pod alone stays in amber.

**A6. KEDA.** The page names the triggers by their type and their name, those that fail with their
message, and the autoscaler KEDA made. KEDA counts the failures of a trigger only where a
`fallback` waits for them; without one, a trigger that is alone is the one that fails, also when
KEDA cannot even reach what it reads, and among several the app says only that the object is not
ready. The metadata of a trigger can hold a
connection string that somebody typed: it is dropped when it is read, its values are taken out of
every message, and neither is ever on screen, in the copy, in a log or in the diagnostic report. A
TriggerAuthentication is a name; it is not read, nor the Secrets it uses. The page of a ScaledJob
says its triggers and its pause; it creates Jobs, so the road ends there. A pause is its annotation:
the condition `Paused` can stay after it, and is not one.

**A7. It does not go down either.** One line, when the metrics are well under their target and the
Pods are still there: they are at the minimum, the scale-down is off, the window has not passed
(5 minutes when nothing else is set), or the count rounds up to as many Pods.

**A8. What is read, and when.** Nothing in a list. Opening the detail reads the road once, with the
limits written in [network.md](network.md) and no new watch; the Pods are those the app follows. A
Pod is asked about only once it waits for room. The road is read again when its Pods or one of its
objects change, after a confirmed action, and every 30 s while an autoscaler drives the workload
or something blocks, never twice in 3 s. Leaving the detail stops everything; offline, nothing
is read and what was read stays, with "lu à HH:MM" (L3): what rests on the Pods is then a "Cause
probable", and keeps the gravity, the place and the red dot it had. A list the cluster holds more
of than its limit has its line, when
what was looked for is not in what was read: "Seuls les 500 premiers ReplicaSets ont été lus : la
raison est peut-être dans un autre." Of the lists about new Nodes, it then says that whether
something adds one could not be read, unless what was read says it. A step that is refused (403) names the missing right and its
`kubectl auth can-i` command, as in W6, proves nothing, hides nothing else and is not asked again
while the detail stays open.

**A9. What it never says.** The app does not ask a metric itself: it shows what the autoscaler read
last. It does not guess when the next Pod comes, nor what a right target would be. The assistant
does not read this chain.

## Q1 to Q8: the access rights

**Q1. The page.** "Droits d'accès" is the first entry of "Contrôle d'accès" in the sidebar, and
is in the palette. It reads the RBAC of the cluster and answers two questions, one a tab (`1`,
`2`): "Qui a ce droit" and "Les droits d'un compte". It changes nothing in the cluster.
- "Ses droits" opens the second tab on a ServiceAccount: on top of its detail, and at the end of
  its line among the related objects of a Pod. The entry of the sidebar and the one of the
  palette open the first tab.
- A click or Enter on an account of the first tab opens its rights; ⌘[ comes back to the
  answer, on the same row. The role and the binding of a row are links to their details (V4),
  and Enter on a right opens its role. A row with more to say has a chevron at its end.
- `j` `k` and the arrows move from row to row, → unfolds a row or a folded line, ← folds it. `n`
  goes to the next question, `/` finds a resource (on "Autre…") or an account, `r` reads again.
- Another question starts at the top of the page. The filter row stays in view, and in a small
  window the two tokens of "Autre…" go to a second line of it.
- The question asked is kept from one context to the next; the account is not.

**Q2. The questions of "Qui a ce droit".** The filter row has the namespace token of every list
(V3), then the questions. With no namespace picked, a right in any one namespace counts.

| Question | Who is in the answer |
|---|---|
| "Lire les Secrets" | `get`, `list` or `watch` on `secrets`: the three of them give the values |
| "Ouvrir un shell" | `create` or `get` on `pods/exec` (`get` is enough for a WebSocket), `update` or `patch` on `pods/ephemeralcontainers`, any of `create` and `get` on `nodes/proxy` (the kubelet runs commands too) |
| "Supprimer" | `delete` or `deletecollection` on Pods, on the workloads that make them, on PersistentVolumeClaims and on the namespace itself. Not every kind: the Leases an operator deletes would hide the rest |
| "Changer les droits" | a write on Roles, ClusterRoles and their bindings, `escalate`, `bind`, `impersonate` |
| "Tout faire" | every verb on every resource of every group, in one rule |
| "Autre…" | the verb and the resource of two more tokens, the resource written as for kubectl: `ingresses`, `applications.argoproj.io`, `deployments/scale`, `/metrics` |

**Q3. The answer.** One sentence with the two numbers, then one row per account: people and
groups, then ServiceAccounts. A row has the verbs held, where ("partout" for a
ClusterRoleBinding, a namespace, "12 namespaces"), the role and the binding.
- An account that has the right several times is one row, for the widest of its rights; it
  unfolds into one line per right, each with its role and its binding.
- A right on some names only says which: "seulement db et stripe-keys".
- `system:authenticated`, `system:unauthenticated`, `system:anonymous`,
  `system:serviceaccounts` and `system:serviceaccounts:<namespace>` stand for many accounts:
  they come first, with who they are in words, and are never folded.
- The accounts of Kubernetes are folded into one line with their number: the users and groups
  whose name starts with `system:` or `eks:` (Amazon keeps this one for itself), and the
  ServiceAccounts of `kube-system` that have the right by `system:` roles only.
- At most 500 rows a group; the number in its title is the whole one, and the last line says how
  many are not shown.

**Q4. "Les droits d'un compte".** The token picks the account, among those of the bindings or
written by hand: a user, a group, or a ServiceAccount as `namespace/name`. Until one is picked it
is "Vous", the user of the app; when the API server does not say who that is, the page asks for an
account. One sentence says the first three sensitive rights and where they hold. The rights stand
in sections: the sensitive ones, "Supprimer", "Modifier", "Lire", then the others (the verbs that
are none of these, the URLs of the API server). There is no namespace token here: it would hide
rights. The column says where.
- One row is what one role gives with the same verbs, the best known resources first, "et 41
  autres" at the end; it unfolds into the whole list. The same role given in several namespaces
  is one row.
- The sensitive rights, in order: everything; read Secrets; open a shell; create Pods, by
  themselves or by a workload; change the roles and their bindings; give more than one has
  (`escalate`, `bind`); act as somebody else (`impersonate`); make the token of a ServiceAccount;
  reach the kubelet (`nodes/proxy`); approve certificates; change the admission webhooks; create
  PersistentVolumes (a folder of a Node can be one); change namespaces (their labels set the
  security of Pods). One of them is not said a second time in the sections below it, but for the
  workloads of "Créer des Pods".
- What every signed-in account can do is one folded line, unless it is sensitive: then it is a
  row as the others, "par le groupe system:authenticated".
- A binding whose role does not exist gives nothing, and one folded line says so. A binding whose
  role could not be read is another line: what it gives is not known.

**Q5. How the rights are worked out.** As the API server does, from the same four kinds:
- Rights only add up; nothing in RBAC takes one away.
- `*` is every group, every verb, or every resource with its subresources. `pods` is not
  `pods/log`; `*/scale` is the `scale` of every resource.
- A ClusterRole given by a RoleBinding counts in the namespace of the binding only, and gives
  nothing on what has no namespace, nor on URLs. One exception: `get`, `update`, `patch` and
  `delete` on the namespace itself.
- With `resourceNames`, `deletecollection` gives nothing. `list` and `watch` still give the
  objects named, and `create` still makes them by an apply: they stay, with "seulement".
- The rules of an aggregated ClusterRole are the ones Kubernetes wrote in it.
- A ServiceAccount is also in `system:serviceaccounts`, `system:serviceaccounts:<namespace>` and
  `system:authenticated`, and is the user `system:serviceaccount:<namespace>:<name>`. Every
  user but `system:anonymous` is in `system:authenticated`.

**Q6. Secrets by way of a Pod.** Who creates Pods in a namespace, or opens a shell in them, reaches
its Secrets and its ServiceAccounts without any right on Secrets. "Lire les Secrets" says it apart
from the direct rights, in one folded line with the number of accounts that reach more that way,
and the rights of an account say it in one line under the sensitive ones.

**Q7. What the page does not know, and says.**
- Only RBAC is read: an access entry of EKS, the IAM of GKE, or an authorization webhook may give
  more.
- The cluster does not know who is in a group, nor the groups of a user. The rights of a user are
  those given to its name, until its groups are picked or written in the second token, "Ses
  groupes"; "Vous" has them from the API server.
- The members of `system:masters` can do everything, whatever the RBAC says and even without a
  binding.
- What the account may not list is said above the answer, with the `kubectl auth can-i` command
  to copy, and what is missing because of it. The sentence then starts with "Au moins", and never
  says "personne".

**Q8. What is read.** The ClusterRoles, the Roles and their two kinds of bindings, when the page
opens and on "Actualiser", in pages of 500 and at most 10 000 of a kind: past that the answer says
it is incomplete. Nothing is watched: the time of the reading is at the right of the filter row. An
answer read less than 5 minutes ago is used again. When the Roles or the RoleBindings of the whole
cluster are refused, those of the namespaces picked, of the context and of the account are asked
for, 10 at most. No Secret is read, nothing is written, nothing is kept on this computer, and the
assistant has nothing of this page.

## E1 to E12: who can talk to whom

**E1. The page.** "Qui peut parler à qui" is the first entry of "Réseau" in the sidebar, and is in
the palette. It says what the NetworkPolicies let through, in two tabs (`1`, `2`): "Entre deux
Pods" and "Autour d'un Pod". It changes nothing in the cluster and sends nothing between the Pods.
- `/` picks an end (the first one that misses, else the one that is talked to), `p` a port, `x`
  swaps the two ends, `r` reads again. `j` `k` and the arrows move from rule to rule, → unfolds
  one, ← folds it, Enter opens its policy; ⌘[ comes back to the same rule.
- A tab where nothing is picked yet starts with the end of the other one.
- The question asked is not kept from one context to the next: its ends are of the one before.

**E2. The question.** An end is a Pod, a Deployment, a ReplicaSet, a StatefulSet, a DaemonSet, a
Job, a Service, or an IP address typed by hand. The popover lists the workloads, and the Pods that
have none: many Pods with the same labels are one answer. A Service comes from its own links (E10).
- The port is "tous", one of those the second end declares, or one that is typed (`8080`,
  `53/UDP`). The port of a Service is asked for as its own, and the page says which port of the
  Pods it leads to, since the policies know that one only.
- A workload is judged by its newest Pod that stays, or by its template when it has none. The
  Pods for which the answer is another one are named ("La réponse est autre pour…"), 50 looked at.
- An address is taken as one outside of the cluster, unless it is the one of the Node of the other
  end.

**E3. When it reads.** Nothing before a question, nothing while the page is closed, no watch. A
question reads the policies and the labels of the namespaces of its two ends, and what was read
answers the next ones for 5 minutes; `r` reads again, and the answer before stays until then. The
time at the end of the filter row is the one of the reading. The Pods are those the app already
follows. A new question never shows the answer of the one before.

**E4. The answer.** One sentence, then the way from one end to the other with its two gates: what
the first may send ("Il peut sortir") and what the second takes in ("Il peut entrer"). Both must
let the same port through; when each opens another one, "Aucun port n'est ouvert des deux côtés".
- "Les NetworkPolicies laissent A joindre B", with the ports when they are only some, or "ne
  laissent pas", or "L'app ne peut pas dire si". The words are always about the policies, never
  about the network: the page never says that something works, nor that it answers.
- A gate is a check, a cross, or a "?" in amber for "Pas sûr". The way is dashed past
  a gate that is closed, and on both sides of one that is not known.
- One closed half is enough to say no, even when the other one is not known.

**E5. How the NetworkPolicies are read.** As Kubernetes defines them:
- A Pod that no policy selects for a direction lets everything through in it. As soon as one does,
  only what a rule of one of its policies says passes. Rules only add up: none takes one away.
- Without `policyTypes`, a policy is about what comes in, and about what goes out when it has
  `egress` rules. No rule at all closes the direction; an empty rule (`{}`) opens it to everybody.
- In one entry of `from` or `to`, `namespaceSelector` and `podSelector` must both fit; two entries
  are two chances. Without a `namespaceSelector`, only the namespace of the policy counts. An empty
  selector is all of them.
- `ipBlock` holds the address without its `except`. Whether it means a Pod is up to the network
  plugin: "Pas sûr" for one that is in the range.
- A port is a number, a range with `endPort`, or a name, which is looked for among the ports of
  the Pod that is reached. Without a port, all of them; without a protocol, TCP. A port the Pod does
  not declare is open all the same.
- A Pod always reaches itself, and its Node always reaches it, whatever the rules. The policies of
  a Pod on the network of its Node are most often not applied: it is "Pas sûr" when they close.

**E6. How those of Cilium are read.** CiliumNetworkPolicy and CiliumClusterwideNetworkPolicy count
with the NetworkPolicies, when Cilium runs: its DaemonSet is seen, or its kinds are served and no
other plugin that applies policies is. They look alike and mean other things:
- A refusal (`ingressDeny`, `egressDeny`) wins over every rule that opens, those of the
  NetworkPolicies too. Its line begins with "Refuse :".
- An empty rule lets nobody through. A policy closes only the directions it has rules for, unless
  `enableDefaultDeny` says otherwise.
- `fromCIDR` and its like never mean a Pod nor a Node, and with Cilium the `ipBlock` of a
  NetworkPolicy does not either. The entities (`world`, `cluster`, `host`…) are named as Cilium
  does. A Pod on the network of its Node is the Node.
- A rule that looks into the requests (`http`, `kafka`…) lets only some of them through: the
  answer ends with ", pour certaines requêtes seulement".
- DNS names, groups of a cloud, groups of addresses and Nodes picked by label are "Pas sûr" for an
  address, since the app does not read what stands behind them, and never a Pod.
- What Cilium marked as not valid has no effect: it is named, and not counted.
- Its settings are not read. The page says that it counts with the default ones.

**E7. Rule by rule.** Under the way, one section a half, the one that closes first. A line says who
the rule is about, on which ports, what misses in a few words ("tier=web au lieu de front", "autre
namespace") and its policy, a link to its detail (V4). It unfolds into what the rule asks for
beside what the other end has, one line per label, namespace, address and port.
- In order: what refuses, what lets through, what may, then the nearest rules first. The nearest
  one of a half that is closed is unfolded, and the sentence under the answer says the one thing it
  misses, when it is only one.
- A policy without a rule is a line too: "Personne : cette policy n'a pas de règle".
- What makes two of them differ is said where it is: a rule that names no namespace looks in its
  own only, a port of the Service that is not the one of the Pod.
- At most 100 rules a half; the last line says how many are not shown.

**E8. "Autour d'un Pod".** Who may come in and where it may go, one line per rule, with the
workloads each one lets through now, 3 names at most ("prometheus et 2 autres, 5 Pods"). A rule
that fits no Pod says so in amber: "aucun Pod n'a ces labels", since a label with a typing error
looks like this. Then what is always open, and that everything else is closed.

**E9. The DNS.** When no rule lets a Pod reach the DNS of the cluster on port 53, a box says so on
both tabs: it finds no Service by its name, even those it may reach. The DNS is the Pods with the
label `k8s-app=kube-dns`. With a cache on each Node, or when its Pods are not seen and some rule
may open port 53, the page says nothing of it.

**E10. The links.** "Réseau : Qui peut lui parler" is the last of the related objects of a Pod, of
a workload and of a Service, and opens "Autour d'un Pod" on it. In the "Pourquoi ?" of a Service,
an Ingress or an HTTPRoute, the line "À vérifier" about a NetworkPolicy (W4) ends with "Voir qui
peut entrer", for the Service it is about.

**E11. What misses.** What was not read is never read as "there is none".
- A list refused (403) or cut (more than 500 policies in a namespace) leaves its half "Pas sûr",
  unless a rule already refuses, and "Réponse incomplète" names the right that misses, with the
  `kubectl auth can-i` to copy.
- An end whose Pods the app was refused, could not list, or does not follow, is not known: "api n'a
  pas pu être lu", never "Aucun Pod derrière api" nor "0 Pod", for a workload that has a template
  too. A right that misses is named the same way.
- The app counts the policies of other kinds without reading them: AdminNetworkPolicy and its
  successors, those of Calico, of Antrea, of Istio, of Amazon, of Google and of OVN. When there are
  some for an end, "Réponse incomplète" says how many, and the sentence ends with ", mais d'autres
  règles comptent aussi". One that can only close is not told about a half that is closed.
- What applies the policies is found among the DaemonSets. Flannel alone does not: a box says that
  these rules may close nothing. For the plugins of Amazon and of kind it depends on their
  settings, and for one the app does not know it says so.

**E12. What the page does not do.** It draws no map of the whole cluster, proposes no policy, and
writes none. It does not know the firewalls outside of the cluster, the security groups of a cloud,
the rules of a service mesh, nor whether something listens on the port: a way the policies leave
open can still not answer.

## G1 to G7: what an Application deploys and deployed

**G1. Two tabs, and nothing more to read.** The detail of an Argo CD Application has
"Ressources" and "Historique", each with its count, after "Vue d'ensemble" and "Pourquoi".
Both come from the Application object the detail already reads: opening them sends nothing,
and they follow its watch. The app talks to the Kubernetes API only: no Argo CD server, no
`argocd`, no token.

**G2. "Ressources".** One row per entry of `status.resources`: name, kind, namespace, sync,
health and message.
- What fails comes first, then what drifts, then what moves, then the rest, each by name. A
  dot says which: red, amber, progress; none for a resource that is well, or not known.
- "Toutes" and "À regarder" (`1`, `2`) count the resources, "À regarder" those with a dot. The
  filter (`/`) keeps the rows that hold every word typed, in their name, kind, namespace, sync
  or health.
- The message says that the resource is no longer in the source (a prune would delete it), the
  message of its health, that it is missing from the cluster, or that it is a hook.
- A click or Enter opens the object in the app, and ⌘[ comes back to the Application. A kind
  that the cluster does not serve has no link.
- When Argo CD compared last is at the right of the bar. Under the list: only what the source
  declares is there, not the ReplicaSets and the Pods it creates.
- 1 000 resources at most, then how many more; only the rows in view are drawn.

**G3. A health that is not known is never shown as healthy.** Since version 3.0, Argo CD does not
write the health of each resource by default (`status.resourceHealthSource: appTree`). A line
then says so, and the column "Santé" becomes "État": what the app itself already read of the
object (the index of the palette, K2), in the word of its own page (D5), which also counts for
"À regarder" and the order. "—" means not known. What an older Argo CD left in these fields is ignored. The app asks for
nothing to fill the column.

**G4. Another cluster.** When the destination is not the cluster the Application is read from,
one line names it, and no resource opens: an object of the same name here would be another
one. In "Pourquoi ?" (R9) the button then opens the Application. That cluster is the one named
`in-cluster` or whose address is `kubernetes.default.svc`. The same cluster under another name,
or by its public address, counts as another one: only a Secret of Argo CD says they are the
same, and the app does not read it.

**G5. "Historique".** One row per entry of `status.history`, the newest first: number, revision
(a commit is cut to 12 characters, as everywhere in the app; "et 1 de plus" for several
sources), when, who started it
("Automatique" when Argo CD did) and how long it took.
- "en place" marks the last one, the one Argo CD deployed.
- The version chosen is on the right, the one in place at first: its whole revision, its
  repository (as every address: G13), its path or its chart,
  and what it asked for, for each source.
- The Helm parameters and values of a source, the variables of a plugin or of Jsonnet, can hold a
  password: the app says "Paramètres Helm enregistrés, non affichés", and never draws, logs or
  gives them to the assistant (C3). The YAML tab shows the object as the cluster holds it.
- Argo CD keeps the full syncs that succeeded, 10 by default (`spec.revisionHistoryLimit`): the
  foot of the list says so. The app shows 100 at most.

**G6. Going back to a version.** "Revenir à cette version…", under the version chosen, or Enter on
its row, does what `argocd app rollback` does. The version in place has no button.
- *Automatic sync.* While Argo CD syncs the Application by itself it refuses, and so does the app:
  an amber line says why, the button is dimmed, and nothing is sent. The app never turns
  the automatic sync off.
- *The popup* (L8) opens at once and reads the Application (one GET). It shows "Version
  14 → 12" with the age of the version, then for each source its revisions, its repository, and its
  path or its chart, before and after when it differs; then that Argo CD deploys
  that version with its settings of then, without running the hooks, and that the source of the
  Application does not change: the next sync puts back what Git asks for.
- *The prune* is a box, off when the popup opens and never remembered. Off, what was added since
  stays on the cluster. On, a red box says it will be deleted and that the app cannot list it (only
  Argo CD reads the source), and the button is a red "Revenir et supprimer". Argo CD's own
  command has it off too.
- *The button* reads the Application again, then sends one change: its `operation` field, as
  the Argo CD server writes it. It holds the revision and the source of the version (all of them
  when there are several, word for word), the sync options of the spec, the prune, the `apply`
  strategy and the identity of the popup. The change is refused when the Application moved
  in between.
- *Nothing is sent, and the popup closes*, in the order of Argo CD: the Application is being
  deleted, it syncs by itself, the version is no longer in the history, it has no source
  (kept by an old Argo CD), an operation already runs. The app adds two: the version is the one
  in place, or what the popup showed changed (a conflict).
- The other answers are those of a sync (L8); a 403 names `get` or `patch
  applications.argoproj.io`. The log line has the action, the object, the status and the code,
  never a source. The assistant never proposes, prepares or sends it.
- There is no sync of only some resources: Argo CD does not keep such a sync in the
  history, and runs no hook for it.

**G7. Overview and keys.** The Overview has "Ressources à regarder" (the 5 first, and "Toutes (16)";
no section when there is none) and "Dernières versions" (the 3 last, and "Historique (10)").
The names there open like the rows of G2.
- `r` shows "Ressources" and `h` "Historique". On both, `j` `k`, the arrows, the page keys, Home and
  End move the row, and it is always scrolled into view.
- On "Ressources", `1` and `2` pick the two groups and `/` goes to the filter; there, Enter keeps
  the text and goes back to the rows, Escape clears it.
- Enter opens the resource, or the popup of G6. A version that cannot come back says why in a
  toast.

## G8 to G15: Rollouts and ApplicationSets

**G8. Everything from the Kubernetes API.** A Rollout of Argo Rollouts (1.6 and later) and an
ApplicationSet of Argo CD (2.x and 3.x) are read as any other object. The app runs no plugin of
kubectl, and contacts neither the dashboard of Argo Rollouts nor an Argo CD server. A cluster
that serves neither kind shows nothing of them and gets no request for them. Their phases,
conditions and messages are the words of their controllers, never translated.

**G9. Where a Rollout stands.** Its list has the columns "Phase", "Step" (`5/8`) and "Weight (%)".
Its Overview begins with one sentence, then what it means for the traffic; a healthy Rollout has
neither.
- *The sentence* says the step, how many there are, since when, and what ends the wait: a promotion,
  or the time when a pause ends by itself. It also says an analysis or an experiment that runs, the
  Pods it waits for (of the new version, or its own when no version comes, as after a restart),
  `spec.paused`, a spec the controller refuses, a new version that did not come
  in time. What the controller says comes under it, word for word, when it is degraded.
- *An abort.* The controller goes back to the first step, so the step where it stopped comes from the
  analysis that failed. While the app does not know it, no step is said. "Réessayer…" and "Voir
  l'analyse" are under the sentence. The list never knows it: its column "Step" is empty then.
- *"Étapes"* is one column a step, as high as the weight it leaves, then the end. What is done
  is a full line, what comes a dashed one, the current step a full disc, the one where it was aborted
  a cross. The weight wanted and the weight in place are above it. More steps than fit scroll
  sideways. A canary without steps says that it replaces its Pods as a Deployment does.
- *A weight is not always traffic.* With a traffic router it is the share of the requests, as the
  router was told. Without one it is the share of the Pods, and the app says "des Pods", never "du
  trafic". The weight in place is the one of the status; when nothing says it, it is "—", and so it
  is for a Rollout without a router that has no Pod. A `maxTrafficWeight` that is not 100 is shown
  in percent too.
- *A blue-green* has no steps and no weight to follow: "Preview" and "Active", and whether the new
  version has the traffic.
- *"Versions"* has the new one, then the one to go back to: number, images, Pods and how many are
  ready. A number that is not known is replaced by the hash of its ReplicaSet.
- `workloadRef`: the Pod template is in a Deployment, and the properties name it.

**G10. The analyses.** They are the AnalysisRuns of the version its
manifest asks for: the 4 newest ones in the
Overview, all of them (50 at most, then how many more) in the tab "Analyses". `j` `k`, the arrows, the
page keys, Home and End choose one; its metrics are on the right, the ones that did not pass first.
- A metric has its name, the kind of its provider, how its last 30 measurements ended (a tick, a
  cross, a dash for neither yes nor no), how many were made, the ones in error too, how many failed
  and how many may, and what the controller says.
- *The values measured, the arguments, the queries and the addresses are never shown*, logged or
  given to the assistant: they can hold a password. The foot of the tab says so. The YAML tab shows
  the object as the cluster holds it.
- A Rollout with nothing in progress and no analysis in its strategy sends no request for
  them, and the tab says that it has none.

**G11. The orders of a Rollout.** Each one opens the popup of L8, and sends what `kubectl argo
rollouts` sends. The orders are those of where the Rollout stands; Edit and Delete come after them.

| The Rollout | On the line | In "⋯" too |
|---|---|---|
| a version comes | "Promouvoir…", "Abandonner…" | "Promouvoir jusqu'au bout…", "Redémarrer…" |
| aborted | "Réessayer…" | "Redémarrer…" |
| held by `spec.paused`, nothing comes | "Promouvoir…" | "Redémarrer…" |
| nothing comes | "Redémarrer…" | |

- They are in the menu of a row and in the palette too. They have no key of their own.
- *The popup* reads the Rollout (one GET) and says the versions, the step and the weight before and
  after, and what happens to the traffic: whether it moves, where the Rollout stops next or that it
  goes to the end by itself, which checks are skipped, that the manifest still asks for the new
  version after an abort. Its rows are there while it reads, so that nothing moves.
- *The button* reads the Rollout again. A promotion leaves only if it still does what the popup
  said, and carries the `resourceVersion` read. An abort and a retry ask only for the same version,
  because the controller writes in between: an abort is not refused because a step ended. A restart
  asks only for the same Rollout. A promotion takes `spec.paused` away after the change of the
  status; at a pause of the steps it then passes the step itself, because a controller that looks
  between the two would begin the same pause again.
- *Nothing is sent, and the popup says why*: the Rollout is being deleted, no version comes, the
  version was aborted (promote, abort), was not aborted (retry), `spec.paused` holds it (promote to
  the end), there is no step to go to (promote), it asks for no Pod (restart).
- *Argo CD.* When the manifest holds `paused: true` and the Application puts back what changes
  (`selfHeal`), a promotion would be undone at once: it is refused, and the Application is named.
  When the Applications may not be read, the promotion is sent.
- An undo is not there: the version asked for is the one of the manifest, or of Git. The assistant
  never proposes, prepares or sends an order. The log line has the order, the object, the status and
  the code.

**G12. The logs of a Rollout.** The Logs tab and "Logs `l`" are those of a Deployment (D7): the
Pods the app already watches, whose ReplicaSet is one of the Rollout, both versions together.

**G13. Why an ApplicationSet creates nothing.** Its Overview begins with one sentence, then what it
means for its Applications, then the reason and the message of Argo CD, word for word, with "Copier
le message".
- It tells apart a generator that cannot be read, a template that does not fit the parameters,
  Applications that are not valid, one that could not be written, generators that match nothing
  (Argo CD has no error for it), an ApplicationSet no controller has read, and a step that waits.
- When a generator or the template fails, Argo CD creates and changes nothing: the Applications
  already there stay as they were, and the sentence counts them. When there is none, the section
  of the Applications says it, once (G14). The generator is named only when
  there is one, because the message does not say which.
- "Générateurs" has the kind of each, its repository, project or organisation, the paths and
  the revision, how many elements a list has, and whether labels filter it. The parameters, the
  elements, the values and the Helm values of the template are never shown, logged or given to the
  assistant: they can hold a password. An address loses what it can hold of one (below).
- In every message of the cluster (a condition, an event, a cell of a list, a refused deletion or
  change, a container that cannot start, what an autoscaler says), an address loses its user name,
  its password and its query, and "[redacted]" is in place of what looks like a token: the list, the
  detail and the sentence say the same. So do the addresses written in an object that a page shows:
  the repositories and the cluster of an Application, the server of an Issuer. When
  nothing says whether a `?` is of the password or starts the query, the address is "https://…".
  Only the YAML tab has them whole.

**G14. The Applications it made.** The tab "Applications" and the 5 first in the Overview: sync,
health, message, the ones to look at first: each goes as in the list of Applications, and one that
Argo CD cannot compare or judge comes before the healthy ones. A click or Enter opens the
Application. They come from `status.resources` of the ApplicationSet: the app sends nothing for
them. Argo CD writes it since its version 2.12, and only when there is one: with no list, the app
says "none", unless it holds an Application of this ApplicationSet; then it says that this version
of Argo CD writes no list. 1 000 at most, then how many more; only the rows in view are drawn.

**G15. A progressive sync.** The Applications are grouped by step, with the labels of each step and
how many it takes at a time. One line says which step waits for which, and the names that are not
healthy yet. The Applications no step takes come last: Argo CD does not sync them. When the steps
are written and nothing says that Argo CD follows them, a line says that progressive syncs are
off until they are turned on in Argo CD.

## U1 to U9: before an upgrade

**U1. The page.** "Avant une mise à jour" says what stands between the cluster and another version
of Kubernetes: the versions, the APIs that go away, what a drain of the Nodes will meet, the
admission webhooks that answer nobody. It reads, and changes nothing.
- It has no entry of its own in the sidebar. The button "Avant une mise à jour" of the list of the
  Nodes and the palette open it, and "Nodes" stays lit in the sidebar.
- The tabs are "Tout", "Versions", "API", "Drain" and "Webhooks" (`1` to `5`), each with the
  number of things to settle or to check, none when there is nothing. "Tout" has them all.
- `j` `k` and the arrows move from row to row, → unfolds and ← folds. Enter or a click opens the
  object of a row, or unfolds the row when it has several; ⌘[ comes back. `p` goes to the next
  target, `r` reads again, `y` copies the page.
- The tab, the current row and what is unfolded are kept while the context stays open. Another
  context starts afresh.

**U2. The target.** The filter row offers the next minor versions, three at most and none past
what the app knows, but for the next one, which is always there. The page opens on the next one.
An API server goes through every minor version, one at a time: past the next one, the page says
which ones.

**U3. The answer never says that the upgrade can start.** The sentence counts what the cluster
proves: "7 points à régler avant de passer en 1.32". With none, it is "Rien de bloquant dans ce
qui a été lu". Under it: how many others are to check, how many workloads will stop for a while
during the drain, and how many checks could not be made.
- A row with a dot is sure: the cluster says it. A row with a ring is something to check, and its
  text says why.
- A green dot is something that was read and holds. What was not read never has one.
- At most 200 rows a section, and 200 objects a row: the numbers are the whole ones, and a last
  line says how many are not shown.

**U4. The versions.** A line of versions has the API server, its target, the kubelets the target
accepts and the Nodes by version of their kubelet. By the version skew policy of Kubernetes, an API
server accepts kubelets three minor versions older (two for a kubelet before 1.25), and none
newer. The Nodes out of it are to settle first, one row for each version. The versions of the
other components (kube-proxy, the container runtime) are not read.

**U5. The APIs that go away.** The app knows the versions that each version of Kubernetes stops
serving, from its deprecation guide and its code, up to the one the end of the page names. For each
one on the way to the target, under what replaces it:

| Where it comes from | How sure | What it says |
|---|---|---|
| "Compteur d'appels" | sure | somebody asked the API server for it since it started (`apiserver_requested_deprecated_apis`). Only its audit log says who |
| "Trace dans l'objet" | to check | a field manager wrote an object with it, from `managedFields`; it may have changed since. The controllers of Kubernetes itself are left out, and so is a manager that wrote since with a version that stays |
| the objects | sure | nothing replaces the kind, and the cluster has some |

- A version the cluster does not serve is used by nobody: one line counts them.
- A version it serves without any of the three is "sans trace d'utilisation", unless the counter
  or the objects could not be read: then the page says that its use was not read to the end.
- The counter is the one of the API server that answered; a cluster can have several. The end of
  the page says it where an API the cluster serves was counted ("Tout" and "API"), and nowhere else.

**U6. The Helm releases.** An upgrade of a release fails when its last manifest names an API the
cluster does not serve any more, even if the new chart does not. The manifests are in Secrets, so
the page counts the releases by their labels and reads no manifest until "Lire les manifestes" is
pressed. It then keeps the `apiVersion` and the `kind` of their objects, and nothing else. The
versions already gone are said too: they break the next upgrade of the release today.

**U7. The drain.** By the rules of `kubectl drain` and of the eviction:
- The Pods of a DaemonSet, those the kubelet starts from a file, those that ended and those being
  deleted are left where they are, and stop nothing.
- A budget that needs every Pod it covers never lets one go. One that lets none go now says how
  many more must be ready. One that covers no Pod of a Node stops nothing.
- Pods in two budgets cannot be evicted at all.
- A Pod without a controller stops the drain, and nothing makes it again.
- A Pod whose PersistentVolume is on its Node (`local` or `hostPath`, with a Node affinity) is to
  check: it cannot start on another one.
- Two folded lines are only good to know: the Deployments and StatefulSets with one replica,
  which stop while their Pod moves, and the Pods with an `emptyDir`, whose content goes with them.

**U8. The admission webhooks.** Only the ones with `failurePolicy: Fail` count: without a ready Pod
behind their Service they refuse everything they are asked about. The row says what, and which
Service. The ones reached by a URL are outside of the cluster, and the page says that it cannot
tell whether they answer.

**U9. What the page did not read, and what it does not check.**
- Each check is on its own. A refusal, a list past the limits, a late answer or a lost network
  takes its check out, and the page says which one, why, and the `kubectl auth can-i` command to
  copy; the others stay. A tab only names what is missing from it.
- The Pods, the budgets, the workloads and the webhooks are read for the whole cluster: a drain
  does not stop at a namespace. An account limited to some namespaces has these checks refused.
- The end of the page always says what is not covered: Argo CD, External Secrets, cert-manager and
  the other controllers, which each publish the versions they accept, then what the host of the
  cluster runs, and the last version the app knows.
- "Copier en Markdown" copies the whole page whatever the tab, as a list of tasks: what is to
  settle open, what holds ticked, what was not read and what is not covered.
- The cluster is read when the page opens and at "Relire le cluster". What was read then answers
  for 5 minutes, whatever the target: past that, the page opened again or another target reads
  again. Nothing is watched, and leaving the page stops the reading.

## S1 to S10: compare two sides

**S1. The page.** "Comparer" puts two namespaces side by side: what is on one side only, and what is
not the same. It reads, and changes nothing: it never offers to copy a side to the other one.
- It has no entry of its own in the sidebar. The button "Comparer" of the list of the Namespaces and
  the palette open it, and "Namespaces" stays lit in the sidebar.
- **A difference is not a mistake.** The page says it, and says of no side that it is right. No
  difference has the colour of a problem, and no side has a colour or a name of environment.
- `j` `k` and the arrows move from row to row, → unfolds and ← folds. Enter or a click unfolds a
  row, or opens the object of a side that is in the open cluster; ⌘[ comes back. `1` and `2`
  choose the left and the right side, `r` reads both again, `y` copies the page.
- The two sides, the current row and what is unfolded are kept while the context stays open. Another
  context starts afresh.

**S2. The two sides.** Each has its column, always the same one, under its name, which stays on
screen while the page scrolls. The large line is what tells them apart: the namespace, or the
context when the sides are in two clusters.
- The left side is always in the open cluster. The page opens on the namespace picked for the lists
  when there is one only, else on the one of the context, else on `default`.
- The right side is another namespace of the open cluster, or a namespace of another context of the
  kubeconfig. The page asks for it first. Choosing the namespace of the other side exchanges the two.
- An account that may not list the namespaces types the name of one.
- Two namespaces of the open cluster are read at once. What was read answers for 5 minutes; the page
  opened again later reads again.

**S3. Which object is which.** By kind, two objects are one pair when they have the same name; then, for
ConfigMaps and Secrets, the same name without the hash Kustomize adds at the end of it; then the same
`app.kubernetes.io/name` (and `app.kubernetes.io/component`), when one object only of that kind has it
on each side, those that already have a pair included. The row then says the other name:
"search-staging à droite".
- A name that points to a paired object is the same on both sides, even if the objects have two names:
  in a variable, a volume, a certificate, a pull secret, the Service of a StatefulSet or of an Ingress.
  A name that points to another object than the pair is a difference. So is the name of the left
  object on a side where it is called otherwise: the page then shows the two names, which are one
  text, for the right one points to nothing or to something else.
- **No object leaves the page in silence.** Kustomize leaves the ConfigMaps and the Secrets of its
  other hashes. The one that is compared is the one an object of that side uses, else the newest. The
  page says how many it set aside on each side, and does not call them old: after a rollback, one of
  them is the newest.
- Nobody pairs by hand. An object without a pair is "D'un seul côté".

**S4. What is compared.** The Deployments, StatefulSets, DaemonSets, CronJobs, Ingresses, Services,
ConfigMaps, Secrets, ExternalSecrets and Helm releases. A row has the name, the kind, the first
difference and how many others; unfolded, every line that differs and how many are the same.
- **"Pareil" means that all of it was looked at.** A field the page has no name for is shown by its
  path, and is never dropped. The page says which list a container is in, whether the order of the
  init containers changed, and each host of a certificate when the hosts are not all covered alike.
  Two entries of a list with one name are two entries.
- The differences are in seven groups, each with the number of its objects: "Versions", "Réplicas",
  "CPU et mémoire", "Configuration", "Volumes", "Réseau" and "Autres champs". A click hides a
  group, in every comparison: it is kept in `preferences.toml` (`compare_hidden`, no line while every
  group shows).
- An object that differs by hidden groups only leaves the rows for a folded line that counts them.
  The sentence at the top always counts everything.
- The replicas of a workload under a HorizontalPodAutoscaler are its bounds ("3 à 10"), not the number
  it chose.
- The chart of a Helm release comes from the label `helm.sh/chart` of its objects: its manifest and
  its values are not read. Only the kinds read on both sides count. A release with an object that does
  not name its chart, on one side or on both, is never the same: the chart it does not name can be
  the one that changed, beside a dependency that did not. The page names it and says that it does not
  know, unless a chart that is named differs.
- A workload also says which Pods it counts: its selector is a line of its own, for it cannot be
  changed once applied.
- At most 500 rows a section and 200 lines an object: the numbers are the whole ones, and a last
  line says how many are not listed.

**S5. What is left out**, as no one wrote it:
- the status, the uid, the dates, the versions and the managers of the fields, and the addresses the
  cluster gives (`clusterIP`, `nodePort`);
- a field that has the default value of Kubernetes on one side and is missing on the other. Beside
  another value, the default is shown: "30" and "60", not "absent" and "60". Nothing is a default under
  keys a person types (labels, annotations, parameters), nor in a field where "no" or an empty text
  says something: `hostUsers: false`, `storageClassName: ""`. A Job without `completions` runs once,
  unless `parallelism` makes a queue of it;
- the name an object gives to what it makes when it is its own (`target.name` of an ExternalSecret),
  and its own namespace written once more in its Pods;
- what the cluster gives to a Service when nobody asks: its `ipFamilies` and its `healthCheckNodePort`.
  A family that somebody chose is not seen either;
- the labels and the annotations of Helm, Argo CD, Flux, Rancher and `kubectl`, the hashes of the Pod
  templates, and the checksums that follow a ConfigMap or a Secret; in the metadata of the Secret an
  ExternalSecret makes too. `chart`, `heritage` and `release` are labels of Helm only on what Helm
  made: one side that says so is enough. In a selector or an affinity, two values of the label of the
  release are the same when they are one text, or the names of the release of two paired objects,
  read on them and on their Pods; every other label counts, and all of them are shown;
- the objects that the cluster, Helm, cert-manager or a leader election make for themselves
  (`kube-root-ca.crt`, the tokens of the ServiceAccounts, the Secrets of the releases).

Two quantities are the same when they are worth the same: `1000m` and `1`.

**S6. What is shown of a value.** The page shows the images, the numbers, the quantities, the ports, the
hosts, the names of objects and the words of Kubernetes. Everything a person can type a password in is
only said to differ: the variables, the commands, the arguments, the annotations, the keys of a
ConfigMap, the headers, the parameters, and what an ExternalSecret writes in a template or searches by
a tag. So is a field the page does not know. "valeur non affichée" at the left, "différente, non
affichée" at the right.
- Such a value does not leave the reading: it becomes a mark made with a key drawn for this one
  comparison, which only says whether two values are the same. The mark reaches neither the page, nor
  a log, nor the disk.
- **The content of a Secret is not read.** Secrets are compared by name and type, and the page says
  so. A variable that comes from a Secret shows the name of the Secret and its key.
- The value itself is one Enter away, in the detail of the object, under the rules that hold there.

**S7. Another cluster is read when the user asks, once.** Choosing a context contacts nothing: the page
says which API server it is, which plugin would run and whether it was approved, and lets the
namespace be changed. "Lire et comparer" (Enter) reads it; "Annuler" (Escape) comes back to the last
namespace of the open cluster, unless it is on the left side by now. The cluster that was read, chosen
again, asks again: the way to another of its namespaces. "Annuler" then comes back to what was read.
- What the page says of the approval is looked up in the files each time it asks: after an approval,
  a stop, a failure or a namespace that does not exist too. When it does not know, it says neither.
- When the other cluster has no such namespace, the page says so and asks again: the name to correct
  has the keyboard.
- **An exec plugin that was not approved never runs.** The same dialog as when a context is opened
  asks first (L4), with the same approvals file: an approval given on one holds on the other. A
  refusal runs nothing.
- A login that waits, a failure and its command show on the page, with the words they have in the live
  mode. "Annuler" stops the plugin.
- A context the app cannot open is shown, and cannot be chosen.
- It is never read again by itself: only by `r`, "Réessayer" or another "Lire et comparer".
- **A click is for now.** While the open cluster is not connected, nothing is read: the page says so at
  once, and no plugin starts later without another click. An open cluster that fails while the plugin
  of the other one waits for an approval or a login, or while its lists are read, ends that too, and the
  page says the same.

**S8. The open cluster stays open.** The other one is reached beside it, over a connection of its own:
nothing in the sidebar, the lists or the live mode changes.
- The connection is closed as soon as the lists are read, and only then does the page say so: "lu à
  14:06, connexion fermée". Leaving the page, or picking another side, stops the plugin and
  closes the connection, and so does the end of the session of the open cluster.
- When the open cluster only gets new credentials, the reading of the other one goes on. When it
  cannot get them, that reading ends (S7). Two namespaces of the open cluster that were cut by it are
  read again once it is connected.
- It leaves nothing behind: no cache, no identity, no "last context". Its objects cannot be
  opened from the page: "eks-francfort n'est pas ouvert".

**S9. What was not read.** Each kind is on its own. A refusal, a list past the limits (40 pages of 500
objects) or a late answer (60 s) takes the kind out **on both sides**, since all of it would be "D'un
seul côté", and the page says which one, on which side, why, and the `kubectl auth can-i` command to
copy.
- ExternalSecrets served in a version the app does not read are one of these, not absent ones.
- The names that point to objects of such a kind are paired by themselves: the same name, or the same
  one without its hash when each side uses one only. For the others the page adds that they could not
  be checked, and that two names may be one object.
- When nothing at all was compared for it, the page says so, never that the sides have nothing.
- A namespace that does not exist is said, and nothing is compared.
- HorizontalPodAutoscalers that could not be read leave the replicas there, with a word that the
  number may be the one they chose.

**S10. The copy.** "Copier en Markdown" copies what the page shows, every row unfolded: a table for each
object, the objects of one side, how many are the same, what was not read or not compared and what
the page does not say. A table cut at 200 lines says how many are missing. The hidden groups stay out of it, and it names them. A value the page does not show is not in the
copy either.

## X1 to X10: what the scanners and the policy engines found

**X1. What is read.** Trivy Operator writes the vulnerabilities of the images that run
(`VulnerabilityReport`) and its checks of the configuration (`ConfigAuditReport`). Kyverno, and
the other engines that share its format, write the policies that are broken (`PolicyReport` and
`ClusterPolicyReport`, of `wgpolicyk8s.io` or `openreports.io`). The app scans nothing and judges
nothing: it brings these reports to what runs. The images are on the page "Résultats des scans",
the rules on the page "Conformité" (X11), and a workload has both in one tab (X9). The page of the
scans and the tab only read. The rules can be changed, on "Conformité" and nowhere else (X15).
- Each tool works alone. With only one of them, only its part shows.
- Without a report of the images, the sidebar has no "Résultats des scans". With none of the tools, a
  workload has no tab, and nothing is asked of the cluster. The palette still opens the page, which
  says in one sentence what it reads. When the cluster did not say what it serves, the page says that
  instead.
- Trivy's adapter also writes its findings as policy reports. Those are left out: they are the same
  ones, twice.

**X2. The secrets found in the images are never read.** `ExposedSecretReport` and
`ClusterExposedSecretReport` say where Trivy found a password or a key in an image, with the text
around it. Trivy masks them, and the app still does not read them: they are not a Secret, so
nothing in the app would hide a value that got through. The app does not list the kind, open it,
count it or give it to the assistant. It is in no list, no detail, no YAML, no editor, no palette
and no comparison, whatever the right of the user. The page does not say that there are any.
- The words of a policy can quote a value too. They go through the same care as every message of
  the cluster (R1): cleaned of what is not text, cut, never in a log nor in the diagnostic report.

**X3. No report is not good news.** Nothing here says that something is safe: no score, no green,
no badge. The page says which of these it is:

| What the app knows | What it says |
|---|---|
| no report is about the image | "Pas de rapport." It was not scanned, or its report is not there yet: nothing is known of it |
| the report is about another image | "L'image a changé." The page counts none of it. The tab shows it, with the image it was about |
| the report is more than 7 days old | its numbers, with the tag "ancien" |
| the report has nothing | "Rien trouvé": Trivy scanned the image and lists nothing |
| the report could not be read, or the list that would have it | "Rapport non lu" and why, never a number and never "Pas de rapport" |

- An image without a report shows whatever the filters.
- A workload without a report about its rules says so, and never "no rule is broken".
- A tag is compared by its name. An image pushed again under the same tag is not seen: the page
  says it.

**X4. The page.** "Résultats des scans" is in "Workloads", after "Dimensionnement", when the
cluster has the reports of Trivy Operator about the images. It takes the namespaces of the lists
(V3).
- The severities are "Tout", "Critiques et hautes" and "Critiques"; `f` keeps what has a fix. An
  image whose whole report is not read yet stays, since nobody knows.
- `j` `k` and the arrows move from row to row, → and Enter unfold, ← folds. One row is unfolded at
  a time. Enter or a click on a workload opens it on its tab "Scans"; ⌘[ comes back.
- The filters, the current row and what is unfolded are kept while the context stays open. Another
  context starts afresh.

**X5. What can be settled comes first.** A vulnerability is not a problem of the cluster: it is in
no count of "Problèmes", and its colours are those of the text. The images are in this order, and
only the first ones are not folded:
1. those with a critical or a high one that has a fix, the worst first;
2. "Pas encore lues": they have some, and their whole report is not read;
3. "Sans correctif publié": nothing to install for now;
4. "Ni critique ni haute";
5. "Rien trouvé";
6. "Sans rapport" (X3).
- The sentence at the top counts what has a fix, in the reports that were read, and in how many
  images.
- An unfolded image lists the packages to update: the version there, the ones that settle it (the
  highest first, 4 at most), what each settles, and its worst vulnerability. The packages of the
  base image and those of the application are apart, since they are not settled by the same people.
  It says when the system of the image gets no fix any more.
- An image that several workloads run is one row. A report is about a ReplicaSet or a Job: the row
  names the Deployment, the Rollout or the CronJob it comes from.
- The reports of what has no Pod any more, such as the ReplicaSets of old revisions, are left out,
  and their number is said. Without the right to list the Pods, or while their list fails, the page
  says that it cannot tell what runs, and shows the images of every report.

**X6. The rules that are broken.** They are on the page "Conformité" (X11 to X14), and in the tab of
a workload (X9). There, the policies come first, then the checks of Trivy, with what the engine says
of each.
- "avertissement" is a rule whose author only warns. "pas vérifié" is one the engine could not check:
  nothing is known of the object, and it is not counted as broken.
- An object that belongs to a workload is said by its workload, once.

**X7. How much is read.** The reports are huge, so the page asks for their columns first: they have
the counts, but not the fixes. Then it reads 20 whole reports by itself, the worst first. "En lire
20 de plus" reads the next ones. The page says how many are left, and the numbers it gives are those
of what was read.
- Nothing is watched. What was read answers for 5 minutes; "Relire les rapports" (`r`) reads again,
  and keeps the whole reports that did not change.
- Leaving the page stops what is being read.
- A list past 20 000 reports or 60 s is not whole: the page shows nothing of it and says to pick a
  namespace. A report past 8 MiB is not read. At most 1 000 rows show, and 100 objects a row: a last
  line says how many are not there.
- A part that is refused says so, with the command that checks the right and "Copier". The other
  parts still show.
- "Lu à 14:06" is when a list was read, an empty one too. When none could be, the page was only
  tried: "Essayé à 14:06", in the tab of a workload (X9) as well.

**X8. The copy.** "Copier en Markdown" (`y`) copies the page, with its filters: the cluster and the
time ("lu le", or "essayé le" when nothing could be read, X7), the sentence, then a list of tasks with
what to update, 20 for each at most. What was not read is in it. Every name and every text of the
cluster is escaped.

**X9. The tab of a workload.** A Pod, a Deployment, a StatefulSet, a DaemonSet, a ReplicaSet, a Job,
a CronJob and a Rollout have the tab "Scans" (`c`) when the cluster has one of the tools. For each container
of the newest Pod: its image, the counts, when it was scanned and on which system, then its critical
and high vulnerabilities that have a fix, 8 before a fold. The ones without a fix and the lesser ones
are folded under it, with their number. Then the rules that the workload, or a Pod of it, breaks.
- The tab reads when it opens, and with "Relire les rapports" (`r`). It does not follow the object.
- What a policy says of a ReplicaSet or of a Pod of the workload is there once, with the workload's
  own.

**X10. The links.** The identifier of a vulnerability opens its page in the browser, on a click,
when its address is https and on one of these sites: avd.aquasec.com, nvd.nist.gov, www.cve.org,
github.com, osv.dev, security-tracker.debian.org, ubuntu.com, access.redhat.com, pkg.go.dev. Any
other address is not a link. The app itself asks none of them anything.

## X11 to X20: the rules of the cluster

**X11. The page "Conformité".** It has every rule of Kyverno and of Gatekeeper in one list, broken
or not, and the ways to manage them. It is after "Résultats des scans" when the cluster has one of
the tools, or the checks of Trivy. Without any of them there is no entry, and nothing is asked. The
palette still opens the page, which says what it reads. With one tool, there is not a word about the
other.
- Both families of Kyverno are read: `kyverno.io` and `policies.kyverno.io`. For Gatekeeper, a rule
  is a constraint, whatever its template.
- The tabs are "Règles" and "Qui les enfreint" (`1` and `2`), each with its number. The filter keeps
  the rules that block, that warn or that observe. The namespaces are those of the lists (V3): the
  rules stay all there, and only who breaks them is cut to the namespaces.
- `j` `k` and the arrows move, Enter opens the rule, → and ← unfold and fold, `y` copies the page,
  `r` reads again.
- The checks of Trivy are under a fold: Trivy only observes, so they have no mode, no exception and
  no action, and the page says why. The rules of another engine that writes policy reports are under
  a fold of their own, for the same reason.
- The reports of Kyverno stay for some minutes after the rule they are about is deleted. That rule
  is nowhere on the page, and never under the fold of another engine. When the rules of Kyverno could
  not be read, that fold has the ones its reports name.
- Outside the page: the `ValidatingAdmissionPolicy` of Kubernetes, and the page says so.

**X12. The order, and no score.** What blocks comes first, since it is what stops an update. The
sections are "Pas respectées", "Pas prêtes ou pas appliquées", "On ne sait pas" and "Respectées".
Inside, what blocks comes before what warns and what observes, then the most broken. There is no
percentage, no grade, no green and no red anywhere.
- "No result" is never "respected". A rule nobody is known to break is respected only when a report,
  or the audit of Gatekeeper, says that it was checked. If not, the page gives the reason: it is
  only checked when an object arrives, the audit has not looked at it yet, no report speaks of it,
  the reports only speak of objects that its engine left out, the cluster keeps no report, some
  reports are not read yet, they could not be read, its engine says that it is not ready, its engine
  could not check everything, or its engine does not apply it any more.
- The title says "On ne sait pas encore" while an answer can come. Once every report is read and none
  speaks of the namespaces picked, it says so: "Aucun rapport ne parle de checkout".
- Kyverno 1.20 keeps the rules of `kyverno.io` and applies none of them. They are said "Plus
  appliquée", whatever their mode, with what to do about it.
- A rule that changes, creates or deletes objects has nothing to respect: it is under a fold,
  without a mode.
- Gatekeeper counts violations, not objects, and lists only a part of them when a rule has many. The
  number is its own, the page says "violations", and it never adds them to the objects of Kyverno.
  "Des objets peuvent manquer" shows only when a list is cut.
- When the part of an engine that looks at what arrives, or at what exists, does not run, the page
  says it at the top: its rules check nothing new, or its numbers are old.

**X13. The rule.** Enter or a click opens it like any object: its mode in one sentence, the objects
that break it with what the engine says, its exceptions, what it applies to, its parts when they do
not have the same mode, who manages it, and its YAML. An object opens its workload, on a click.
- The objects that the engine could not check are in a part of their own, with its message: nothing
  is known of them, so they are in no count and in no list of who breaks the rule.
- Its engine can also leave objects out: an exception covers them, or a condition of the rule passes
  them over. The page says how many the reports it read name, next to what is respected, since they
  may break the rule. It names the exception when the engine does and when it is one of this rule,
  and says when its date is past: the reports of Kyverno can go on with it, while Kyverno refuses
  what arrives.
- A workload that breaks a rule of Gatekeeper several times has one row with all the reasons. The
  title of the table counts these objects, those over its 100 rows too, and the sentence above
  counts the violations (X12).
- What the rule says is its description, else the message of its parts when they all say the same.
  When they differ it says nothing, and its name stands alone: one part does not speak for a rule.
- The page has no word of CEL or of Rego: they are in the YAML.
- What an engine says goes through the care of every message of the cluster (R1, X2). The credential
  of a registry that a rule names is a name, never its content.
- The conditions of a rule of Kyverno that must hold together (`match.all`) are never said to cover
  more than they do: the page gives their kinds and their namespaces, and says that other conditions
  narrow them. An exception written that way is said by its YAML, with its name: several can read the
  same, and "Retirer…" deletes one.
- A rule for the namespaces that have some labels says that they are picked by their labels, never
  that it looks at all of them.
- Kyverno takes exceptions only when it was started for it (`--enablePolicyException`), and
  sometimes in one namespace only (`--exceptionNamespace`). An exception it does not take is said to
  do nothing.
- "Pourquoi ?" (A3) names the rule when it is Kyverno or Gatekeeper that refuses the Pods of a
  workload, and "Ouvrir la règle" opens it. The message has the name only: when two rules have it,
  the page shows them and opens none.

**X14. "Qui les enfreint".** The same rules, by namespace and by workload: who has to fix what. For
each one, the rules that block come first. A Pod or a ReplicaSet is said by its workload, once, also
when it is gone since the audit that names it: its name then says which workload made it. The
page says "objets", since a rule can be about a ConfigMap or a Node. What has no namespace is under a
title of its own.

**X15. The changes.** The page changes the mode (X16), makes an exception and removes it (X17), and
creates a rule (X18). "Éditer" and "Supprimer…" are those of every object (L8). Each one goes
through the simple popup (L8), one rule at a time.
- The app reads the rule when the popup opens, and once more on the confirmation. It sends exactly
  one change, with the uid and the `resourceVersion` it just read. When the rule is not the one the
  popup showed any more, nothing is sent, and the app says it. The audit of Gatekeeper writes the
  status of a rule every minute: the `generation` says whether the rule itself changed.
- The popup says who would undo the change: Argo CD, with its Application, Flux, or a Helm release.
  It says when the rule is in the namespace of the engine itself.
- Nothing is sent when the rule is being deleted, or when its engine does not apply it any more.
- A missing right is said with the command that checks it (L8). The rules are read again after a
  change. The reports are not: the engines take minutes to write them.
- The assistant has none of these orders.

**X16. The mode.** It is said in the words of the app, whatever the engine: "bloque", "avertit" and
"observe". Kyverno calls them `Deny` or `Enforce`, `Warn`, `Audit`; Gatekeeper `deny`, `warn`,
`dryrun`.
- To "bloque", the popup first says what the rule would refuse: the number, then the workloads that
  do not respect it today. It says that what runs keeps running, and that these ones are refused at
  their next change, or when their Pods are made again. A rule of Kyverno may let what breaks it
  already be changed (`allowExistingViolations`): the popup says so, and that the Pods made again are
  refused all the same. When nobody knows who breaks the rule, it says that, and why. It says how
  many objects its engine left out, as the page does (X13).
- The namespaces with a mode of their own keep it, and the popup names them.
- A rule with several parts of different modes is said "Bloque en partie", and the change gives them
  all the same one.
- The mode cannot be changed, with the reason, when the rule has none, when it only looks at what
  exists already, when it has one for each place it applies from, or when the app does not know it.

**X17. The exceptions.** For Kyverno, an exception is an object: the app creates a `PolicyException`
for a workload and its Pods, or for a namespace. Gatekeeper only knows how to leave out whole
namespaces: the app adds one to `spec.match.excludedNamespaces` of the rule, and the form says so.
- A reason is asked for, and the form does not go on without one. It stays in the cluster: in the
  annotation `kubernetes.io/description` of the exception, or in `exception.kubetaro/<namespace>` of
  the rule of Gatekeeper. An exception without a reason says "Personne n'a écrit pourquoi."; a reason
  is between the quotes of the language.
- It is two steps: the form, then the popup with what is about to change, the names of the objects
  in mono.
- The name of a `PolicyException` is made of the kind, the namespace and the name of its rule, then
  of what it covers. The same exception is refused the second time, and another rule of that name
  has its own.
- The app does not offer an exception that would do nothing: when Kyverno takes none, the button is
  dimmed with the setting to change. When the settings could not be read, the popup says that it may
  do nothing.
- "Retirer…" is on each exception. For Kyverno it deletes the object, for Gatekeeper it removes the
  namespace and its reason. An exception of Kyverno that is about several rules says which other
  ones.
- An exception has no end date. The one that a condition of its YAML gives is shown.

**X18. A new rule.** "Nouvelle règle…" has five models, written by us, for each family the cluster
serves: no privileged container, known registries, CPU and memory asked for, a mandatory label, a
fixed image tag. Nothing is downloaded. Each one starts in "observe": creating it refuses nothing.
- When the cluster serves both families of Kyverno, the form has the two by the name of their group,
  `policies.kyverno.io` first: Kyverno 1.20 does not apply the other one.
- A model opens in the editor of "Créer depuis un YAML…" (L8), to be read and changed first. An
  empty YAML is there too.
- With Gatekeeper a rule is two objects. The template opens first; once it is in the cluster, the
  same model opens the rule itself. Its kind is new: the page reads the rules of it as soon as the
  cluster serves it.

**X19. How much is read.** Nothing before the page opens. Then the rules, their exceptions, the
templates of Gatekeeper and the Deployments of the engines; and beside them the lists of the
reports, as in X7, with 100 whole reports with broken rules and 40 others, the policies and the
checks of Trivy apart. The button reads the next ones, and the page says how many are left.
- What was read answers for 5 minutes. Nothing is watched, and leaving the page stops what is being
  read.
- At most 200 kinds of rules of Gatekeeper are read, and 1 000 rows show: a last line says what is
  not there.
- A part that is refused says so, with the command that checks the right and "Copier". The other
  parts still show, and the rules without their reports say that nobody knows who breaks them.
- "Lu à", or "Essayé à" when neither the rules nor the reports could be read (X7).

**X20. The copy.** "Copier en Markdown" (`y`) copies the tab that shows, with its filter: the
cluster and the time as in X8, the sentence, then each rule with its mode and who breaks it, or each
workload with the rules it breaks. Every name and every text of the cluster is escaped.

## Z1 to Z12: all my clusters

**Z1. The page.** "Tous mes clusters" has one row for each context the user put there: what its cluster
has open as problems, read once, on a click. It is reached from the line at the top of the list of the
contexts (P3), from the palette once something is typed, and with G then A. It has no entry in the sidebar: that one is about
the cluster that is open.
- The line of the list says how many clusters the page has and when they were read. ↑ from the first
  context goes to it. It hides while the field filters.
- **It works before any context is open.** The list of the contexts is behind it then: Escape, ⌘O and
  every other way lead back there.

**Z2. The contexts of the page.** None at first: the page offers those of the kubeconfig, with a field,
"Tout cocher", and what each one signs in with. ↑ ↓ move, Enter ticks, ⌘Enter puts them on the page,
Escape gives up. "Choisir les clusters" comes back to it.
- Choosing contacts nothing. A context the app cannot sign in to is shown and cannot be ticked.
- They are kept in `preferences.toml` (`clusters`, the names of the contexts, no line while there is
  none), and nothing else of the page is.
- A context that is no longer in the kubeconfig keeps its row, which says so, with "Retirer".

**Z3. Nothing is contacted before a click.** Neither the start of the app nor the opening of the page
reads anything: it shows what it knows, and "Pas encore lu". "Lire" reads one cluster, "Tout lire" (`r`)
all of them but the one that is open. Nothing is read again by itself, and the page sends no
notification.

**Z4. One reading.** A cluster is reached as the other side of Compare is (S7): a connection of its own,
with the same kubeconfig files, plugin folders and approvals as when it is opened. It is asked for its
version, then for one list of each kind the problems come from.
- **The connection is closed as soon as the lists are read**, and only then does the row show them.
- Two clusters are read at a time, 4 lists at a time in each. Limits: 40 pages of 500 objects and 60 s
  for a list, 120 s for a cluster once it answered.
- "Arrêter" ends all that is being read; so do leaving the page and quitting the app. The plugins
  are stopped and the connections closed. What was read before stays.

**Z5. One approval, one login at a time.** An exec plugin that was not approved never runs: the dialog of
L4 asks first, with the name of the cluster, and says how many others wait for their turn. "Passer ce
cluster" (Escape) runs nothing and goes on with the next one.
- A cluster whose plugin runs holds the turn from its approval to the end of its login: a second
  question, or a second page of the browser, never comes meanwhile. The code and the address show on its
  row, under its name.
- The contexts without a plugin come first, then those whose plugin was approved already.
- The dialog shows on this page only.

**Z6. The same problems as once it is open.** The problems are worked out by the functions of the page
"Problèmes" (I1 to I8), on the same lists. What one reading cannot know:
- A problem the cluster gives no time for has no age, and nothing is "résolu": nobody watched before.
- A Deployment that is a moment behind its Pods counts at once; the page "Problèmes" waits a minute.
- When the account may not list a kind in the whole cluster, it is read in the namespace of the context,
  in those of the settings and in those that hold ExternalSecrets. The ones the user picked in that
  cluster (V3) are not used.

**Z7. A row.** The name, the version, the Nodes and how many are not ready; "2 critiques et 3 à
regarder", the three worst with their namespace and their age, "et 2 autres"; "Lu à 14:05", and a button.
Before it was read, how the context signs in stands in place of the version.
- The hexagon says the worst of what was read: critical, to look at, a green tick for nothing, a ring
  when that is not known.
- The clusters with critical problems come first, the most of them first, then those with something to look at, those
  read in part, those that failed, those nobody read, those with nothing, and the old readings.
- **The rows keep their places while something is read**: none moves under the pointer.
- The sentence over the rows adds up what was read, and the one under it says what it leaves out.

**Z8. "Rien à signaler" only when all was read.** A cluster where a kind was refused, came too late or
passed a limit is "Lu à moitié" (one that the cluster does not serve is not missing, a kind of store of
External Secrets neither, O1): the row says which kinds and why, its numbers begin with "Au moins",
and without a problem it says "Aucun problème dans ce qui a été lu". Nothing at all is "Rien n'a pu être
lu". The open cluster is "Lecture en cours" while it has no problem and a source has not answered
(O1). The sentence over the rows follows the same rule: "Rien à signaler sur 6 clusters" needs the six of
them, read whole and lately.

**Z9. A cluster that cannot be read** is a row that says why, in the words of the live mode, and when it
was tried. "Réessayer" tries again. It stops nothing else, and its last reading is still told in one
line.

**Z10. An old reading.** After 30 minutes a reading is dimmed and says its age ("Lu il y a 45 min"). It
goes last, the sentence does not count it, and its button is "Relire".

**Z11. Going there.** "Ouvrir" (Enter) opens the context as the list of the contexts does (L2) and shows
its page "Problèmes". On one of the problems, that one is selected once its lists are there; it is
waited for one minute, and no longer once the user selected another.
- When the namespaces saved for that context would hide the problem, they are widened for this time.
  The saved choice stays.
- The row of the open cluster ("ouvert") is what the window knows of it, live. It is never read again,
  and "Ouvrir" shows its page "Problèmes" at once.

**Z12. What stays.** What was read stays in memory until the app quits, also when another context is
opened. A context taken off the page is forgotten. None of it goes to the disk, to the log, to
the diagnostic report, to "Ce qui a changé" or to the assistant.

## C1 to C6: the cluster assistant

**C1. Opening and the panel.** ⌘J, the "Assistant" entry of the sidebar (at the top
of its foot) and the palette row "Assistant" open the panel; the "⋯" menu of the sidebar
foot and the palette row "Réglages de l'assistant…" open its settings (C2). The panel is a
440 px panel at the right of the main panel, above the list or the detail; it is
not modal: what is on its left stays usable, and it goes inert with the rest under a
dialog. Its header holds "Assistant · <context>", then the settings (a gear), "Nouvelle
conversation" (dimmed while there is nothing to clear), close and `esc`. Escape closes it
(after an open menu, before the detail), ⌘J too; the draft stays. Before a
pick it says "Ouvrez un contexte pour poser des questions." over a disabled field, and
the palette rows are not listed. Not set up, it says "L'assistant est désactivé", what it
would send and where, and "Configurer…". Set up and empty, it shows "Une question sur
<context> ?", the read-only note and three suggestions (the first names the object of the
open detail when there is one); a suggestion fills the field and sends nothing.
The question field takes at most 4 000 characters; "Envoyer" (or Enter) sends it, with
the object of the open detail, as what the user is looking at. While
a question runs, "En cours…" and "Arrêter" replace the hint and "Envoyer": one question
at a time. The conversation follows its end while the user is within 24 px of the
bottom (reopening the panel shows its end), and stops following once they scroll up to
read. The field grows with its text up to 160 px. On a button of the panel (a card's,
"Arrêter", "Copier", the header's), Enter and Space press it and Tab or ⇧Tab moves to the
next control of the panel, as in a dialog; the window keys do not see them (Enter never
opens the selected row from there); Escape still closes the panel. Not set up, the panel
opens with the focus on "Configurer…".

**C2. Settings and the key.** "Réglages de l'assistant" is a 560 px dialog: "URL de
base" (https, or http for 127.0.0.1 or localhost only, without user, query or fragment),
"Modèle" (1 to 200 characters) and "Clé d'API" (a password field, one line of visible
characters). The URL and the model go to `preferences.toml` (`[assistant]`, with
`key_saved`); the key goes only to the safe place of the system, on a background thread
(the system can ask the user first): the macOS Keychain, the keyring of a Linux desktop
(GNOME Keyring, KWallet), the Credential Manager of Windows. It never goes to a file, a
log, the diagnostic report, a command, an event or a debug line, and it is never shown
again: a saved key shows its place ("Enregistrée dans le trousseau", "… dans votre
trousseau" on Linux, "… dans le Gestionnaire d'identification" on Windows) with
"Remplacer" (a new password field) and "Oublier" (removes it from there). The app asks the
system for the key once per run. "Enregistrer" checks the three fields, saves and closes; "Enregistrer et
tester" saves, keeps the dialog open and sends one short request to the server (no
cluster data), whose verdict shows under the "Ce qui est envoyé" well ("Le serveur a
répondu et accepte les outils." or the error with what to do); it needs an open context.
"Annuler" or Escape closes without saving. The dialog opens on the first empty field; a
field that fails its check says why under it, in red and to a screen reader, and nothing is saved. When the
system has no safe place for the key, or refuses it, the line under the field says so
and offers "Garder jusqu'à la fermeture": the key then stays in memory until the app
quits, the dialog says "Gardée en mémoire jusqu'à la fermeture de Kubetaro", and the next
launch asks for it again. "Oublier" drops that key alone. The app never writes the key to a
file instead. A Linux desktop without a keyring has no safe place; the keyring that stays
locked, or whose question the user closes, has refused.

**C3. What is sent.** While the assistant is set up, the panel always shows under its
header "Envoyé à <URL> : vos questions et ce que l'assistant lit, jamais les valeurs des
Secrets." No cluster data is sent before the first question ("Enregistrer et tester"
sends one short request without cluster data, C2). A question sends to
`<base URL>/chat/completions` the question, the conversation of this context so far and
what the assistant read for it: lists the app already holds, objects as YAML (a Secret is
its metadata and key names only; managed fields, most annotations, literal env values and
the parameters of the sources of an Argo CD Application, G5, what an analysis is given and
measures, G10, what the generators of an ApplicationSet give, G13, and the settings of the
triggers of KEDA, A6, are removed), events, log lines, the "Why?" chain and the issues. Before anything leaves,
text that looks like a token, a password, a private key or a credential in a URL is
replaced with `[REDACTED]` (a heuristic: a credential that does not look like one can
pass); a question that lost values says "N valeurs masquées avant l'envoi" under it, a
read that lost values "N valeurs masquées" on its line. Secret values are never read for
the assistant, and the values the app shows you (D4) are never sent; a value you type or
paste into a question passes only through the heuristic redaction. The key goes only in
the `Authorization` header of
those requests.

The issues come with the names of the kinds that they say nothing of: refused, failed or not read
yet. An empty list alone does not tell the assistant that all is well.

**C4. Reads and limits.** The assistant reads through the app only, and every read is a
line in the conversation ("Lu : …", a dot that pulses while it runs, red with its reason
when it failed, in the words of the tab YAML for an object and for its Events: "Échec de la lecture de
Pod web/api (HTTP 500)"). Lists, the issues and the "Why?" chain come from what the app already
holds (no request); one object is the metadata GET the detail sends (a Secret in
metadata form, never its values; never the full GET of "Afficher les valeurs" or of the
YAML tab);
the events of an object are the Events LIST the detail sends; a Pod log is the last lines
of one container, read once (at most 200, no follow). Every cluster read is a GET (or that
LIST), bounded to 30 s. It never writes, never switches context, never starts kubectl and
never reads Secret data. Per question: at most 8 rounds of reads and 6 reads per round,
16 000 characters per result and 96 000 in all (a read gets what is left), 16 KiB of
arguments per read asked (a longer one is refused and not sent back), 64 KiB of answer per
round (a JSON answer too), 90 s without a byte from the server and 5 minutes in all; the
conversation sent keeps its last 160 KiB (the current question whole), and a request is
never larger than 1 MiB (past it the turn ends "La réponse a été coupée."). When a limit ends the turn, it says so ("Arrêté après 8 étapes de lecture :
posez une question plus précise.", "La réponse a été coupée.").

**C5. Proposals.** The assistant can only propose a delete or a port-forward (never an
edit, a scale, a restart, a cordon, a suspend, a trigger or a drain). A proposal
is a card in the conversation, "Proposé : supprimer <Kind> <name>" (in red) or
"Proposé : redirection de port vers <Kind> <name>, port <port>", with the
reason it gave and the line that nothing was done. "Supprimer…" sends exactly what ⌘⌫
sends for that object (the confirmation popup of L8 follows, where only you can press
"Supprimer") and "Ouvrir" opens its
detail; "Redirection de port…" sends exactly what `⇧F` sends, with the proposed port (the
dialog follows, where you check the ports and press "Démarrer"). The card's buttons are
plain buttons: the danger is in the popup or dialog they open. Nothing happens before
you confirm it there; the assistant never confirms anything.

**C6. Lifetime, Stop, errors and logs.** The conversation lives in memory, for the open
context only: "Nouvelle conversation" forgets it (a running question stops), a context
switch forgets it (the empty panel then says "Conversation effacée : le contexte est
maintenant <context>."; a later switch before any question names the new context), and
quitting forgets it. With no engine to answer (the offline window after too many
restarts, a stopped engine), a question or a test ends at once with the engine's message
instead of waiting. "Arrêter" stops the running question at
once (a read cut short stays on its line, its dot no longer pulsing), and the turn ends
"Arrêté.". A turn that failed shows the reason and what to do, "Réessayer" (the same
question again) and, for a key, URL or model problem, "Réglages de l'assistant…". The
file logs get one line per question and per test: the turn, how it ended, the HTTP
status, the duration and the number of rounds and reads; never the question, the
answer, what was read or the key.

## N1: the newer versions of the app

**N1. A newer version.** For those who installed the app by hand: brew and apt follow the
releases by themselves. Off until the user turns on "Signaler les nouvelles versions", the last
item of the "⋯" menu of the sidebar foot: a checkbox with what it does under its name ("Demande
la dernière à GitHub, une fois par jour au plus"), and the menu stays open to show it. While it
is off nothing is sent, and no thread runs.

*The request.* One GET of the public page of the latest release, whose redirection names the
tag (what it holds and why that page: [network.md](network.md)). It leaves when the switch is
turned on, then when 24 hours have passed since the last one, looked at every 30 minutes by the
clock of the system while the app is open, and at each launch. Only once a context is open: P2
holds. The time is saved before the request leaves, whatever comes back, and it stays while the
switch is off: turned off and on the same day, the switch shows again what the app knew and
sends nothing. When the time cannot be saved, nothing is sent; without a preferences file there
is no switch.

*What counts.* A tag `vX.Y.Z`, three numbers compared as numbers. GitHub never names a draft or
a pre-release as the latest, and any other tag is ignored, like any other answer. Nothing of a
failure shows: one line in the log, the version already known stays, and the next try is the day
after.

*What shows.* In the foot, over the connection: the icon of a version, "Kubetaro 0.5.0 est
sorti", under it the button "Voir les nouveautés", which opens the page of that release in the
browser of the system, and a cross. The address is built from the three numbers, never taken from
the answer. The notice comes back at each launch, without a request, until the app is that
version. The cross ("Ne plus afficher la 0.5.0") silences that version and the older ones for
good; the next one shows. Turning the switch off takes the notice away. In the rail (O9) the
button is the icon, its words in the tooltip, and the cross stands under it. No dialog, no
notification of the system, no download: the app never updates itself.

*What is saved*, in `[new_version]` of `preferences.toml`: `on`, `checked` (the time of the last
request), `latest` and `dismissed`. No table until the switch is used.

## Y1 to Y9: the incident report

**Y1. What it is, and where it opens.** "Rapport d'incident…" writes a problem as one Markdown
text, to paste in the channel or the ticket of the incident. Its button stands beside "Ce qui a
changé juste avant" (J5): in the pane of a problem (I5), resolved ones included, and in the Overview of an
object that fails. `⇧Y` opens it too, from the list of the problems, its pane and the detail, and
the palette has it for an object that is part of a problem (K2). An object that is part of an
open problem opens the report of that problem: the one it causes before one it is only touched
by. An object that fails without one has a report of its own, with its state. A Service, an
Ingress or an HTTPRoute whose way stops (W3), and an autoscaler or a workload whose scale-up stops
(A3), have one from now back: nobody records since when.

**Y2. The dialog.** On the left the text, exactly as it will be copied; over it, the field of the
notes. On the right its length, its parts, each with a box and one line of what it holds, and
what to know before pasting it (Y7). At the bottom its size, "Fermer", "Enregistrer en .md" and "Copier le
rapport". The text has the focus and scrolls with the keys. Escape leaves the field of the
notes, then closes. The locks of K5 hold while it is open.

**Y3. One instant.** The report is about what the app held when it opened: the problem, its
chain, its times and its language stay those of that instant, whatever moves behind. Each answer
of the cluster (Y6) is taken once, then stays. So what was read is what is copied. To have a
newer one, close it and open it again.

**Y4. Its parts**, in this order. Each can be taken out; the title and the last line stay.

| Part | What it says |
|---|---|
| "Résumé" | the state and the severity; since when and how long, or from when to when for a resolved one; the context, the namespace and the time zone; the cause, root or probable, that its pane names (I5); how many objects; the container that fails, its restarts and how it ended last |
| "Pourquoi" | the chain, as `y` copies it (R9) |
| "Ce qui a changé juste avant" | the changes of J5, the last first |
| "Événements" | the warnings of the cluster about the objects of the problem, from one hour before it, the last first, within one second too (D4); the same one on several Pods is one line with their number |
| "Logs" | the last lines of the container that fails, of the run before when it was started again |
| "CPU et mémoire" | of its Pod: the figure at the start, the highest and the last one, each with its time, and the limits. No curve |
| "Ce que l'app n'a pas vu" | the times without a record (J4) and the sources that could not be read (I2) |

- *Which container.* Among the Pods of the problem: one that is not ready before one that came
  back, one that wrote a log before one that never started, then the last that failed.
- *What is missing is written*, in the text as in the line under the box: "N'ont pas pu être
  lus : …", "Aucun : le conteneur `api` n'a pas démarré", "Rien n'a été mesuré…", "Impossible de lire les
  Events : accès refusé", or "Impossible de lire les Events" when they failed (never that the cluster
  kept no warning). A part is never left out in
  silence. A report copied before an answer came says that it was not read yet.
- *Times* are those of the zone of the app, which the text names. A day that is not the one of
  the report has its date.

**Y5. Its length.** "Court" at first, to be read on a phone: 6 changes, 5 warnings, 20 log
lines, and the long messages of the chain cut. "Complet": 40 changes, 20 warnings, every log
line read (200 at most, 1 000 characters each) and the names of the objects. What was cut is
counted: "… 12 lignes de plus", "et 2 de plus".

**Y6. What is read.** The dialog asks when it opens, for what the app does not hold yet: the log
(one `GET`, a second one when the kubelet no longer has the run before; 20 s at most) and, with a
Prometheus picked (M7), the CPU and the memory of that Pod over the shortest period that holds the start.
The warnings, the chain, the changes and the last hour of CPU and memory are held already. Nothing is watched, and
closing the dialog stops what is being read ([network.md](network.md)).

**Y7. What never gets in.**
- *No value of a Secret, by construction*: the report has no way to ask for one, no type of it
  can hold one, and a test refuses the names of the paths of these values in its code. A Secret
  is its name and its keys.
- *What looks like a secret is hidden* in every text of the cluster, names included, with the
  redaction of the assistant (C3): `[REDACTED]`, marked in the dialog. It is done before a text is cut, so that no half
  of a token stays. The dialog and the last line of the text say how many values were hidden,
  and the dialog says that this is no guarantee: "relisez le texte avant de le coller".
- *Neither the address of the API server, nor the account, nor a path of this computer.* The
  address of the context is hidden where a message of the cluster holds it (`10.0.0.1` in `10.0.0.15`
  is another one, and stays), and the name of a context that
  `oc login` wrote loses its account. The names of the context, of the namespaces and of the
  objects do get in, and the dialog says so.
- *A text of the cluster stays a text*: it is in code or escaped, without control nor bidi
  characters, and its blocks are longer than its backticks. It makes no title, link, image nor HTML.

**Y8. The notes.** What was done, who was told: at the head of the text, as they were typed. Nothing is
hidden in them, since they are the words of the user. They are kept while the dialog is open
only, and never written on disk but in the file the user saves.

**Y9. How it leaves.** By the hand of the user only: nothing is sent anywhere, and no assistant
writes it (`kd_catalog::Catalog::write_incident` does, in the language of the app). "Copier le rapport"
puts it in the clipboard and says so. "Enregistrer en .md" writes
`~/Downloads/incident-<cause>-<yyyymmdd-hhmmss>.md` as D8 does: never over a file, readable by
its owner only, with the toast of the downloads. A failure is said in the dialog. Without a
downloads folder the button is not there.

*To add a part*: one line in `incident::parts::PARTS` of the app, its function and its texts. Its box,
its title and the tests of Y7 come with it.

## Other rules

### The Why tab of a detail

- `w` opens the detail of the selected Pod or ExternalSecret on its Why tab, which asks
  for its chain (R9, V5); in the detail `w` picks the tab. `j` and `k` there move along
  the chain (R3), not to another row. On the External Secrets list the selection keeps asking for the chain of
  its ExternalSecret, so the cause banner of its detail reads it at once. The "Why?" of
  an Application or a Certificate is the Why tab of its detail (from the palette,
  "Pourquoi ça échoue ?"); `w` in their table does nothing. An object that is being deleted has
  its own (B1), and asks for no chain. A Pod opened from the road of a scale-up, or from the way
  of a request, opens on its Why tab.
- `w` works on the selected row of the Pods, ESO, Services, Ingresses, HTTPRoutes,
  HorizontalPodAutoscalers, ScaledObjects and ScaledJobs lists, and in their detail; on a workload
  that has the tab (A1), in its detail.
  Switching screens closes the detail; the chain of the External Secrets list stays
  with it, asked for again when it comes back.
- While a chain is computed, the title of the asked object stays drawn above "Calcul de
  la chaîne…", so that the title does not move when the chain arrives.
- The tone and tags of a node come from one rule, `kd_catalog::chain_look`; the UI only
  maps a tone to a CSS class. In order: (1) a node the core is not sure about (probable,
  403, "absent ?") is probable, with a dashed ring; (2) a cause takes the worse of its
  own state and the severity of the track it heads; (3) a node carrying the rule of a
  track takes the severity of that track; (4) any other node takes the tone of its
  state. A cause that is only probable because it was read a while ago (offline, a list that is not
  live) is as serious as when it was read: the head keeps "Critique". "Cause racine" marks
  a certain cause, in the tone of its node (red only when something fails, amber when it
  only needs attention), "piste probable" every probable node, "point de départ" the
  start. A start that is its own cause has both tags, as on every other "Why?"; not the
  Pod that stands for its workload in "Problèmes", whose head names the workload (I5).
- The point of a cause is filled only when the cause is red; a probable node has a
  dashed point. No node has a card or a border: the cause is told by its point, its
  tag and its raw box.
- "live · HH:MM" (at the right of the "Pourquoi" rule) and the first line of a raw
  message box come from catalog templates, not from text assembled in the UI.

### Tables

- The default sort is by severity, then namespace, then name; the sort label at the
  right of the filter row reads "Tri : gravité" (the whole order, "Tri : gravité,
  namespace, nom", in its tooltip), and a column sort reads "Tri : nom ↑" (a click on
  the label goes back to the default sort). Under the
  default sort, the arrow sits on the state column ("Statut ↓" for Pods, "État ↓" for
  ExternalSecrets). An old ReplicaSet, at zero by design, is as healthy as one that works.
- The age of an object is in the column "Age" of every list, also where the server gives a
  "Created At" (the Roles, the ClusterRoles, the CRDs) or an "AGE" (the stores of External
  Secrets). A list says how long ago something was
  as it says an age, and it goes on by itself: "Last Seen" of the Events, "Last Schedule" of the
  CronJobs. The "Created At" of a custom kind with other columns keeps its name: it can be another
  date.
- A status label that does not fit next to its dot ends with an ellipsis. The Store
  column of the ExternalSecrets table uses the UI font.
- Rows are 34 px under a 32 px header (`layout::TABLE_ROW_HEIGHT`,
  `TABLE_HEADER_HEIGHT`), the names in mono 12 px. The box of a row (V10) stands in a first
track of 32 px, 16 px from the edge; the name starts at 42 px. A
  narrower table (a small window) gives up columns by priority before it
  cuts the names (`table::fit_columns`): on the Pods list Node goes first, then the
  Restarts header gives up its text (`↻`, the label in its tooltip); on the ESO list
  the "24 h" column, then the store; on a generic list its IP columns, then its last
  columns. A name keeps its middle ellipsis and its tooltip. A first column that is not a
  name (the type of an Event) is as wide as its words, and a message takes the most of the
  room to spare.
- On a generic list a column that holds only numbers is at the right, its header too,
  whatever the type the server gives it; so are the dates, those in a colour as well. A
  "<none>" among them changes nothing. A column of ports is at the left whatever it holds, like
  the other texts: a port is a name, and "80, 443" may follow "80". Without a row, the headers
  are where the first one puts them.
- On a generic list the word a row is severe by (the status of a Job, a Node or an
  ApplicationSet, the phase of a Rollout) has the colour of its dot, and is never cut. The
  "Status" of a custom kind may be a sentence: it gives way like any other text.
- A column of ages has the room of the longest one from the start, so that no column moves as
  they grow.
- "Rechercher ou lancer…", the second row of the sidebar, shows the ⌘K keycap and
  opens the command palette (K2); `/` focuses the filter of the list on screen (the
  search field on the Issues screen).

### ESO list

- The External Secrets list is a list like the others (V1 to V10): no KPI row and no
  history band (the charts are on the dashboard only). The "24 h" column of its table
  stays; the coverage of an hour ("Compté 47 min sur 60 min") is in its tooltips, and an hour
  without a count says "Rien de compté": the app was closed, or a list was being read again.

### Text and window

- Every string from the cluster (names, namespaces, statuses, context names and hosts,
  raw messages, catalog sentences with cluster parameters) goes through
  `kd_api::text::display_safe`: C0 and C1 controls and bidi controls are removed, and
  line breaks and tabs are shown as a space.
- The search field of the context picker shows the "⌘O" keycap on its right (⌘O closes
  the picker like Escape when a context is open).
- The window title is "Kubetaro" (hidden behind the transparent OS title bar; on macOS
  the traffic lights sit in the top 44 px of the sidebar, which drags the window, like the
  top bar but its controls). That strip stays a drag area while the picker or a
  dialog is open. The folded sidebar (56 px, O9) is narrower than the traffic lights: the
  top bar then starts 28 px further right, and the strip still drags the window.
- The page of a screen has no head: its title and its object count are in the top bar.
- The sidebar is one tree, as in Lens: "Cluster" (Vue d'ensemble, Problèmes (I1), Ce qui a changé (J1),
  Nodes, Namespaces, Events), "Workloads" (Pods first), "Config", "Network" (its kinds,
  then "Redirections de port", L3), "Storage", "Helm" (H1), "Contrôle d'accès" and
  "Ressources personnalisées" (the CustomResourceDefinitions, then one caption per API group, folded
  until opened). Each screen has one entry: ExternalSecrets opens the External Secrets
  view, Applications and Certificates their tables; no "Épinglés", no "Modules". The
  less common built-in kinds have their entry too, mostly after the others of their
  section: ReplicationControllers, right after ReplicaSets (Workloads, as in Lens);
  RuntimeClasses, Leases, MutatingWebhookConfigs and
  ValidatingWebhookConfigs (Config, as in Lens); Endpoints, right after Services
  (Network); CSIDrivers, CSINodes and VolumeAttachments (Storage); APIServices,
  FlowSchemas and PriorityLevelConfigs (Cluster); CSRs, the
  CertificateSigningRequests (Contrôle d'accès). They are plain lists with the
  columns of the server (a CSR shows its condition right after its name) and the
  common actions, Edit and Delete. When the cluster does not say which kinds it serves (`/api`
  or `/apis` fails), the sidebar lists the built-in ones, without the custom resources, or those it
  said last. A line under the custom resources says "Le cluster n'a pas dit quels types il sert.
  Nouvel essai bientôt.", and the app asks again after 2 s, then twice as long each time, 5 minutes
  at most. The kinds are also read again for 30 s after the app created or deleted a
  CustomResourceDefinition, a ConstraintTemplate or an APIService, and when you refresh a list or a
  page, once every 30 s at most: a kind that comes shows without a new connection. Other built-in kinds (PodTemplates,
  ControllerRevisions, ValidatingAdmissionPolicies, CSIStorageCapacities…) have no
  entry. A kind the cluster does not serve, or that the user cannot list, has no
  entry, and a section without entry is left out. Every section starts open; a click on its title folds it,
  and the folds last for the session; a folded section (or group) still lists the entry
  of the screen shown. j/k walk the section titles, the captions of the API groups and
  the entries shown, in this order; Enter on a title or a caption opens or folds its
  section or group (→ opens it, ← folds it), as a click does, so every kind is in reach
  of the keyboard. An entry shows its failing count in critical text
  ("En échec : n" in its tooltip), or its count to watch in warning text, from the data
  the app already has: failing Pods and the Deployments with no replica available (Critical in
  I3) from the dashboard summary, failing ExternalSecrets from the ESO summary, and to watch
  the Deployments that only lack some replicas, NotReady nodes and pending claims; the
  Applications and the Certificates from the periodic readings of the host (those of
  the Issues screen: Applications Degraded or Missing failing, OutOfSync to watch;
  Certificates not Ready failing, ending within 30 days to watch, up to a few minutes
  old), or, before a reading, from the rows of their table while it is open;
  "Problèmes" its open issues, on every screen (the issue list is subscribed for the
  session, I7; critical text when one is Critical, warning text otherwise), said "27 ouverts"
  in its tooltip, in the rail and in the palette, never "en échec": some only need attention;
  "Redirections de port" the number running,
  in warning text with the two arrows of a sync while one reconnects (L3). A
  folded section or group adds up the counts of the entries it hides (objects only: not
  the issues, nor the port-forwards).
