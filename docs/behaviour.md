# Behaviour rules

These rules fix how the app behaves where the screens alone do not say it. Code comments
and tests cite them by id: R1 to R9 for the chain, the tables and the flags, L1 to L8
for the live mode, P1 to P6 for the first launch, the context picker and the kubeconfig
files opened in the app, K1 to K6 for the keyboard, V1 to V7 for the lists, their saved
views, their tokens and the peek, D1 to D8 for the detail page and its logs, I1 to I7 for the
Issues screen, C1 to C6 for the cluster assistant. A change to a rule is written here first.

The UI speaks English by default, and French, Spanish, German or Brazilian Portuguese
from the language button of the sidebar foot or `--lang` (R7); the labels quoted here
are the strings of the French locale of `kd-catalog`, the one the tests pin. The look
itself follows [DESIGN.md](../DESIGN.md) and the Triage reference in
[design/triage/](design/triage/) (Aurore, in [design/aurore/](design/aurore/), is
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

**R3. Keyboard focus in the chain** (the chain view of the peek and the Why tab of
the detail, every adapter of R9). The keyboard order is the nodes and group headers of
the trace, top to bottom, each once, then "Autres pistes (n)" and,
unfolded, its rows. j or ↓ and k or ↑ step through it, Home and End jump to its ends.
The focused item is always scrolled into view, to the nearest edge (no scroll when it is
already visible), without animation under "Reduce motion"; this holds for every one of
these keys, even at an end, and when the panel is entered from the keyboard (Tab, ⌘3).
Enter on a group header folds or unfolds it, as on "Autres pistes". Folding a group
while the cursor is on one of its hidden members moves the cursor to the header. A click
on a group header moves the cursor there too. Enter on a node of a chain of the core
opens that node; on an Argo CD or cert-manager "Why?" it is "Ouvrir <kind> ↵" (the
cause), whatever the node; it never opens the detail already shown. The cursor of an
adapter follows its object (a node's id comes from its kind and name): a live update
that adds or reorders a resource leaves it where it was.

**R4. Reduce motion.** The app follows the OS setting while it runs, through the
`prefers-reduced-motion` media query.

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

**R9. One "Why?" for every object.** The chain view of the peek (`w`, the ESO drawer
included) and the Why tab of the detail draw one component (`ui::why`) from one model
(`why_chain`), filled by one of three adapters, whatever the object:
- the chain of the core (a Pod, an ExternalSecret): its main track, sibling groups that
  unfold, "Autres pistes (n)" (R2), the live indicator, "Conclusion mise à jour à
  HH:MM", the absent and unreadable nodes, the reveal once per conclusion;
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
  expires within 30 days or when its renewal time has passed (no box). The steps under
  a step cause are left out, except a step that was not read or that is not fine and
  says why (and the steps between it and the cause): they stay above it. When the
  Certificate is its own cause it is the only node of the chain; the steps of its
  issuance under way (read or not, each with its state, its sentence and its message)
  are a second trace under it, "Émission en cours", with the `Issuing` line of a
  renewal that runs. Its headline says it expired before anything else, then that it
  can't be issued, that it isn't ready, that its renewal is overdue (far from expiry)
  or when it expires. Its expiry and renewal come from its row, else from its summary
  (a detail opened over another list). A table of the chain that could not be read
  (403, a failure, not served, still read) is a dashed node, never the cause; the
  `kubectl auth can-i` command of a 403 is its raw message. A Certificate ready, far
  from its expiry and whose renewal is not overdue has one quiet line. Its key/value
  block holds the issuer, the Secret, the common name, the DNS names, the validity, the
  renewal and the revision.

The cause is on top and the start at the bottom, on one rail: the cause filled red (a
warning cause is ringed amber), a failing link ringed in its tone, the start ringed in
`--text-2`, a probable or absent node dashed. The state of a node is capitalized, each
of its parts in its own tone ("Synced" in `--text-2`, "Degraded" red); a fine state is
never red. The cause of a chain of the core says its own state as its sentence (its
rule sentence is the headline), or nothing when that would repeat the headline or the
state. The header: the severity and "depuis
HH:MM" when known, the cause as a sentence (for a chain of the core, the sentence of the
cause banner), the root cause object in mono and how many objects are under it. The
actions are one row: "Ouvrir <kind> ↵" (not in the Why tab of the object it would
open; without its ↵ on a quiet "Why?", where no node takes the cursor), "Copier la
chaîne y" and "⋯" with "Copier en JSON" (a chain of the core) and
"Ouvrir un shell s" on the Pod `s` opens from the same place (in the peek, the focused
node when it is a Pod, the start without a node focused, none on a node that is not a
Pod and none on an adapter; in the Why tab, the Pod of the detail): the exec flow of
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
click on the Why tab or "Voir la chaîne" (D3); the detail of an Application or a
Certificate only by a click on its row and `w` (V5) or by opening its detail. On an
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
the `XDG_*` folders. It chooses the app folders first, after moving the folders of the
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
the last context before its start returns (P1). When a dialog (plugin approval) or the
chain of an object is on screen (the chain view of a peek), a confirmation comes first:
the context name and server in mono, its auth type and when it was last opened as in
the picker, "Ouvrir" (Enter) and "Annuler" (Escape). The new host starts before the old
one stops (which kills its plugin); if it cannot start, the old one is kept (or, before
a first pick, the picker) and the sidebar foot says why. The screens, the peek and its
chain, and the dialogs start over, and the filter texts and the saved views of the Pods
and External Secrets lists are sent again to the new host (a generic table opens its
kind again on "All"). A context of the command palette (K2) is picked the same way.

**L3. Sidebar foot and main bar.** The foot of the sidebar shows the connection state,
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
belonged to another identity, the whole sentence of L6 ("Ce cache appartenait à une
autre identité : masqué · données de <user>"), in mono. A line too long for the foot
ends with an ellipsis and shows in full in its tooltip; "Annuler" never shrinks. The main bar shows "live · HH:MM" with a green dot, or "Hors ligne
· cache local" with a grey dot while the host is not connected (the number of objects
watched is in its tooltip), the "TLS non vérifié" badge for a context that skips TLS
verification, the "watches périmées (n)" chip only while some watches are possibly
stale (the first one in its tooltip), "n non décodés" while some objects could not be
decoded, and "Protégé" with its lock on every screen (L8). In a narrow window the title and
these items end with an ellipsis (whole in their tooltip) before "Protégé" loses
any width. The main bar stays above the scrim of a dialog, at full contrast (inert
like the rest of the main panel).

Above the foot, "Redirections de port" lists the port-forwards of the context (L8), on
every page, only while there is one (without any, the sidebar is unchanged): a 1 px
line, the caption with the number running, then one 38 px row per forward, newest
first, four visible before the list scrolls. A row shows a dot (Starting amber, Active
green, Failed red, Stopped grey), the full `http://127.0.0.1:<port>` in mono, then
"<Kind> <name> → <remote port>" and the state word in English when it is not Active; its
button is "Arrêter" (a square) while it runs and "Retirer" (a cross) once it ended; the
list reads changes out (`aria-live`). The rows follow the entries in the keyboard
cursor of the sidebar (j/k). A click on the row, or Enter on it, opens its popover to the
right of the sidebar: the state, the URL (selectable) and "Copier l'URL" (the copy icon),
"Service payments/api · port 80", for a failure its reason and "Sortie de kubectl" (the
last sanitized lines, opened on the last one), then "Ouvrir dans le navigateur" (only
while Active: the system browser opens `http://127.0.0.1:<port>`, the only link it
builds) and "Arrêter" while it runs, or "Relancer…" (the same request again, the dialog
included) and "Retirer". Its first button takes the focus and Tab (⇧Tab) goes round its
buttons; every other key is held. Escape, a click outside, leaving the region (⌘1…⌘4)
or a dialog that shows closes it, and the focus goes back to its region; it is gone
with its row.

Under "Vue d'ensemble", the sidebar has an "Assistant" entry with its ⌘J keycap: a
click opens or closes the assistant panel (C1), and the entry is marked while the panel
is open. The "⋯" menu of the foot lists "Réglages de l'assistant…" (C2) above "Rapport
de diagnostic…"; it opens on the first, and ↑ ↓ move between the two.

**L4. Plugin approval.** While an approval request is not answered, a dialog shows over
a scrim, centred over the main panel. The context switcher and the language button stay
usable above it, so that another context can be picked instead. The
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
panel, under the main bar, by priority:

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
3. The identity: a cache that belonged to another identity ("Ce cache appartenait à une
   autre identité : masqué · données de <user>"; the host already hides it) with its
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
sur M (plafond)" with "Choisir…" (disabled); or an unreadable kind with its refusal and
"non lisible : droits insuffisants". A refused cluster-wide watch is tried again every
30 to 60 s (after a lost connection, first a few times within about 15 s: a restarting
API server refuses for a moment). Once it lists, the line goes and the kind is read
cluster-wide again; while it is still refused, nothing on screen changes.

**L7. Text.** Every word of L1 to L6 comes from kd-catalog. Every string from the
cluster or a plugin (context, server, user, plugin, URL, device code, stderr, command,
paths) goes through `kd_api::text::display_safe` before it is drawn. French spacing is
the catalog's (a non-breaking space before `:` and `?`).

**L8. Protected.** Viewing writes nothing to the cluster and edits nothing. The
actions are the connection answers (approve, reject, cancel, retry), the context
switch, copying text to the clipboard (a command, the chain in Markdown or JSON, the
YAML of the detail, the diagnostic report, a Secret value), opening the login URL of
L5, opening the login command of L6 in a terminal and adding a plugin folder (L6;
neither touches a cluster), and two protected actions: "Supprimer…" and exec. Each one
asks for a confirmation in a popup, on every context alike: the recap of the host
(context, namespace, object, action, identity), then "Annuler" and the action button
("Supprimer" in red, "Ouvrir le shell"). Nothing is typed.
"Annuler" has the focus when the popup opens, and Enter only activates the button that
has the focus: Enter right after ⌘⌫ cancels. Escape cancels; Tab and Shift+Tab move
between the two buttons and stay in the popup. The action button ignores every click
and key for 500 ms after the popup opened, and it sends once: a second press does
nothing. The host still checks the confirmation: it must answer the request it has
pending (else "protected.request_stale"), the context and the identity must be the ones
the popup showed (for a delete, the same object and uid too), and the reasons that
refuse the action are checked again. The main bar says so with "Protégé" and its lock
(L3); its tooltip reads "Consulter ne change rien · supprimer et ouvrir un shell
demandent une confirmation". "Afficher les valeurs" of a Secret (D4) is a read, not a
protected action: it asks for no confirmation.

*Delete.* Every kind the app lists can be deleted (Pods, ESO kinds, Secrets, ConfigMaps,
Events, every generic kind, cluster-scoped kinds and Namespaces); the owners of the chain
that are not a listed kind cannot. "Supprimer…" is the last item of the ⋯ menu of a
detail (D1), and the last action of an object in the command palette (K2). ⌘⌫ (Ctrl+⌫
outside macOS) asks for the open detail, or else for the selected row of a list; never
on Problems, the overview, the chain of the peek or the peek's ⋯ menu, never in a text
field, never while a dialog or a menu is open. Plain ⌫ does nothing, and ⌘⌫ only opens
the popup. Without a confirmed identity, or offline, the menu item and the palette row
are dimmed with the reason in their tooltip, and ⌘⌫ gets the same reason as a toast.
The host resolves the kind and the uid of the object before the popup opens: an object
whose uid the app does not hold yet is refused with a toast ("L'app ne connaît pas encore
l'UID de … : rien n'a été envoyé", then "Ouvrez son détail, puis réessayez"; the menu item
stays enabled), and an object whose name the request cannot carry (a `system:…`
ClusterRole) is refused before the popup too; nothing is sent. The popup is the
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
frozen order its "supprimé" mark); nothing is removed ahead of the watch.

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
object once. It is refused while the identity is unconfirmed or offline (the ⋯ item and
the palette row are dimmed with the reason, `⇧F` gets it as a toast), and kubectl
missing is a banner with what to do. A forward is "Starting", then "Active" only after
kubectl's "Forwarding from 127.0.0.1:<port>" line; an exit, a lost connection or no
such line within 30 s make it "Failed", with no automatic reconnection. At most 20 rows
are kept. It is killed (its whole process group) on "Arrêter", on a context switch
(the toast says how many of the previous context stopped), on quit and on the relaunch
after a panic.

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
the UI sends none (it does not even try). The window (frame A7): the sidebar reads "?
Aucun contexte" (tertiary text), "Problèmes" and "Vue d'ensemble" are dimmed and inert,
no other entry, no search row; the foot reads "Non connecté" with a grey dot, the `?`
keycap (the shortcuts sheet) and the language button. ⌘K opens the palette over the
picker with the contexts and the actions that need no cluster ("Changer de contexte…",
"Ouvrir un fichier kubeconfig…", "Langue…", "Raccourcis clavier"); every other key that
needs a cluster does nothing.

**P3. The picker.** It fills the main panel (the sidebar stays; no main bar): a block
720 px wide, centred, 92 px from the top. "Ouvrir un cluster" (22 px); the sub-line says
where the contexts come from (one file: its path, the home folder as `~`; several: "3
fichiers kubeconfig", their paths in a tooltip), then "Rien n'est contacté avant votre
choix." with no context open, or "<name> est ouvert." once one is. The box: the filter
field (focused at open; name and host, case-insensitive), the groups "Récents" (opened
before in this app, most recent first, the open context first of all) and "Autres"
(never opened, by name), the greyed
contexts last in each group and a group without row not drawn; each row 54 px with its
mono name, the `current-context` chip (the kubeconfig's) and the "ouvert" chip (the app's), its mono host, its auth ("exec ·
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
system (no file-type filter); the file is read alone first with the kubeconfig loader and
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
ouverts dans l'app", then one 36 px line per file, in the order they were opened: a
file icon on the left edge of the names of the rows, the path (the home folder as `~`, the whole path
in its tooltip; a long path loses its folder to an ellipsis first, never its file name),
its state ("1 contexte", "3 contextes", "Aucun nouveau
contexte", "Déjà lu au lancement", "Non lu"; in amber "Fichier introuvable" or "Illisible",
the message of the code in the tooltip) and "Oublier" on the right edge of the rows.
Without any, there is no files box: the picker is frame A7 without its environment
dots, tags and note. The field keeps the focus: ↓ on the last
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
confirmation. The sub-line counts the files actually read, each once. **Problems at launch**: an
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

**K1. Window keys.** ⌘K opens the command palette and ⌘K or Escape closes it; `?`
opens the shortcuts sheet and Escape or `?` closes it; ⌘O opens the context picker
(P3), on the current context, as the context switcher does, and closes it again; ⌘⇧N opens the palette on the
namespaces of the list shown (K3); `1` to `4` show the saved views of the list shown
(V2), from the list, the peek or the sidebar (not in a text field, not under a detail);
G then I, P, E or O within one second shows "Problèmes" (the Issues screen, I1), Pods,
the External Secrets view or "Vue d'ensemble", as their sidebar entries do (any other
key ends the sequence and does what it does alone; a modifier pressed alone, the Shift
of a capital included, does not; after one second, I, P, E and O are just themselves
again); ⌘[ goes back one place (K4). ⌘0 shows "Problèmes", the start screen. ⌘⌫
(Ctrl+⌫ outside macOS) asks to delete the object of the open detail, or else the
selected row of a list (never on Problems or the overview, never in a text field); it
only opens the confirmation popup of L8, and plain ⌫ does nothing. `⇧F` asks for a
port-forward of the same target when it is a Pod, Service, Deployment or StatefulSet
(L8; it only opens the dialog, and does nothing for another kind). ⌘J opens the
assistant panel (C1) with the focus in its question field, and closes it again (the focus
goes back to the region it came from). In the detail, `o` (or `d`)
shows "Vue d'ensemble", `w` "Pourquoi", `e` "Événements", `l` "Logs" and `v` "YAML";
the arrows move to the next tab without asking for the chain (D3). Escape keeps its
meaning everywhere. ⌘K, ⌘O, ⌘⇧N and ⌘J follow the produced character (Ctrl outside
macOS); ⌘1 to ⌘4 the physical key, as before; ⌘[ is the produced `[` whatever Alt and
Shift (⌥⇧( on a French Mac) or the physical key right of P (the `[` of a US layout).

**K2. Command palette.** 680 px wide, 104 px from the top of the window and centred on
it, over the scrim of the dialogs (the traffic-light strip, the context switcher, the
language button and the main bar with "Protégé" stay above it). With an empty
query it lists "Aller à" (Problèmes, Vue d'ensemble, Pods, Deployments, External
Secrets, Argo CD and cert-manager when served, with their counts and G keys) and "Actions" (Changer de
contexte… ⌘O, Changer de namespace… ⌘⇧N, Ouvrir un fichier kubeconfig…, Rapport de
diagnostic…, Langue…, Raccourcis clavier `?`, and, once a context is open, "Assistant"
⌘J, "Poser une question sur ce contexte", which opens the panel, and "Réglages de
l'assistant…", which opens its settings, C2). With a query: "Ressources", the 8 best
objects of what the app already holds (Pods, Deployments, ExternalSecrets, SecretStores,
the Secrets it watches, Argo CD Applications, Certificates, the rows of the generic
tables still loaded), then "Actions sur <nom>" for the highlighted object, then the
screens whose label matches, "Contextes" (the contexts whose name or host holds the
query, each with its host and "ouvert" on the open one; all of
them when the query matches "Changer de contexte…"; Enter picks it as the picker does,
L2), then the actions whose label matches. Before a pick (P2) it lists the contexts
(all of them with an empty query) and the actions that need no cluster only. Matching is case-insensitive and ranks the whole name, then its start,
then the start of a word (after `-` `.` `/` `_` or a space), then anywhere, then the
letters in order with gaps; ties go to the most severe, then by name. An object has
only the actions of its kind, each the one its button or key runs: Ouvrir (↵, the
detail), Pourquoi ça échoue ? (`w`, the "Why?" of a Pod, an ExternalSecret, an
Application or a Certificate, in its list, R9), Logs (`l`, a Pod),
Shell (`s`, a Pod; protected), Afficher les valeurs (a Secret: opens it and shows its
values; one GET, not protected, D4), Copier la chaîne
en Markdown (`y`, a Pod or an ExternalSecret: the chain is shown, then copied once it
is there), Redirection de port… (`⇧F`, a Pod after Shell, a Service, Deployment or
StatefulSet after its other actions; "port local sur 127.0.0.1", or the reason it is
dimmed), and last, for every object of a listed kind, Supprimer… (`⌘⌫`, a trash icon,
"protégée · demande une confirmation"; protected, L8). ⌘↵ opens the object in the peek (its footer says "ouvrir dans l'aperçu"):
its screen, then its row selected once the list holds it, the peek opening as a row
selection opens it (V4; the filter text, the namespace and the saved view of the list
are cleared once if they hide it). A Secret has no list from the palette: that list
would read the Secrets of every namespace. ↑ ↓ move over every
row, ⇥ goes to the first action of the highlighted object and ⇧⇥ back, Enter runs the
row, Escape closes and gives the focus back where it was; the focus stays in the
palette while it is open. The highlight follows its row (its object, its action) when
the index is rebuilt and the results move; when that row is gone, the first row is
highlighted. Only the highlighted row shows ↵ (after its own keys); a disabled row
shows none. The other window shortcuts (⌘O, ⌘⇧N, ⌘[, ⌘0 to ⌘9) wait for the palette to
close; every other command chord edits its field (⌘A, ⌘⌫, ⌘←, ⌘⇧←…). "Tous les
raccourcis" in its footer opens the sheet (with the mouse: `?` types into the field);
the sheet, opened from the palette, gives the focus back where the palette was opened. Building the index and typing never send a request,
never start a watch or a LIST, and never read Secret data: a Secret is in it by kind,
namespace and name only (S1/ENG-24).

**K3. Namespace mode.** ⌘⇧N (or "Changer de namespace…") lists "Tous les namespaces"
and the namespaces the selector of the list shown offers; picking one sets that
selector, exactly as the list's own does (`SetNamespace`, or `SetKindNamespace` for a
generic table). On a screen without a namespace selector (the dashboard, a detail, a
kind without namespaces) the palette says "Pas de filtre de namespace sur cet écran".

**K4. History.** The places reached by navigation (a screen shown from the sidebar,
the palette or the G keys, a detail opened) are kept, the last 20; ⌘[ goes back to the
last one that is not the place shown (a detail opens again on its "Vue d'ensemble"
tab). Going
back adds nothing to the history; a context switch forgets it.

**K5. Text fields and locks.** Single-letter keys and `?` never act while the focus is
in a text field (the filter of a list, the search of the logs, the palette field, the
picker search, the question field of the assistant): they type.
In the question field, Enter sends, ⇧Enter adds a line, Escape closes the panel and keeps
the draft, Tab moves the focus as in any field, and the window chords (⌘K, ⌘J, ⌘O, ⌘⇧N,
⌘[, ⌘0 to ⌘4) still work. While a protected flow (the exec
waiting for its detail, the container chooser, the plugin approval, the confirmation
popup) or any dialog (the settings of the assistant included), menu or the popover
of a port-forward is open, ⌘K, `?`, ⌘O, ⌘⇧N, ⌘J, the G keys, ⌘[, ⌘⌫ and `⇧F` do nothing (the lock of the language button); they do not open over the context picker
either. The palette never runs a protected action itself and never skips a step: its
Shell starts what `s` starts (the container chooser, the approval of the exec plugin,
the confirmation popup), disabled with the reason of the Shell button when exec cannot
run. Its "Supprimer…" sends what ⌘⌫ sends (the confirmation popup follows) and is
disabled with the same reason as ⌘⌫; so is its "Redirection de port…", which sends what
`⇧F` sends (the dialog follows).

**K6. Shortcuts sheet.** About 860 px wide, centred on the window, over the scrim: three
columns, "Partout", "Listes", "Pourquoi" and "Problèmes", "Objet" and "Logs", and the note that the
protected actions always ask for a confirmation, even from the keyboard ("Annuler" has
the focus, and Enter alone never confirms). "Pourquoi"
says where its keys work (Pods, External Secrets, Argo CD and cert-manager: the generic
lists have no chain) and tags `y` "une fois affichée" (it copies with the focus in the
chain view of the peek or the Why tab, not in the list); "Objet" has one line per tab,
each with its key, then "Copier la chaîne `y`", "Retour ⌘[", the shell,
"Redirection de port… `⇧F`" (not marked protected: the sheet's mark means the
confirmation popup of L8) and "Supprimer… ⌘⌫" (protected); "Logs" has
the search (`/`, `n`, `N`), "Suivre la fin" (End) and "Erreurs seulement" (`⇧E`).
"Partout" has "Assistant ⌘J" after "Changer de namespace ⌘⇧N". "Listes" holds "Ouvrir la page complète ↵", "Fermer l'aperçu
esc" and "Vues enregistrées 1 … 4", and tags the filter `/` and `⇧R` "pas sur
Problèmes"; "Problèmes" holds "Aller à Problèmes ⌘0", its tabs `1` … `3` and "Replier
ou déplier un groupe" (← →), pressed on the Issues screen by the same test. It is drawn from one table (`shortcuts::COLUMNS`),
and a test presses every key it lists in every place it says the key works (the Pods,
ESO and Argo CD lists and the sidebar for the views, where each digit must show its
view, or keep it on a list with fewer; the Pods, ESO, Argo CD and cert-manager lists for
`w`; a list with its peek open for Escape; the chain view of the peek of a Pod and of
an ExternalSecret and the Why tab for `y`; the detail of a Pod for the "Objet" keys and
its Logs tab for the "Logs" keys): it lists only keys that work. "Partout" has "Aller à
Problèmes" (G then I) first; the columns come with a later step.

## V1 to V7: lists, saved views, tokens and the peek

**V1. A list page.** Pods, External Secrets, Argo CD, cert-manager and every generic
kind: the main bar (the title, the count, the saved views, then live and
"Protégé"), the filter row (44 px: the tokens, the filter field with its `/` keycap, the
frozen-order pill, the sort label), the table edge to edge, and the peek of the
selected row on the right. No page head, no chart band, no KPI tiles, no key-hint
strip, no row count repeated in the filter row: the charts are on the dashboard only.

**V2. Saved views.** The tabs of the main bar, "Tous" first, each with the count of
its rows (12 px `--text-3`; "Tous" has none, the count is the main bar's): Pods
"En échec", "En attente" (starting: `Pending`, `ContainerCreating`, `PodInitializing`,
`Init:n/m`), "Redémarrés" (a container restarted at least once); External Secrets "En
échec", "En retard"; Argo CD "Dégradées" (`Degraded` or `Missing`), "Désynchronisées",
"En cours"; cert-manager "Pas prêts", "Expirent bientôt" (expired or less than 7 days
left when the row arrived, as the severity of a Certificate); Deployments
"Indisponibles" (fewer available replicas than desired), "En cours" (fewer up-to-date);
PersistentVolumeClaims "En échec" (`Lost`), "En attente" (`Pending`: waiting for a
volume); a generic kind whose severity can say so "En échec" and/or "À surveiller"
(only those its severity can give: an Issuer fails, never warns); a kind with only
"Tous" has no tabs. The core filters by the view with the namespace and the
filter text, and counts the rows of every view among those of the namespace and the
filter text, row by row (`TableSnapshot::view_counts`): no request, no walk of the rows
at each publish. A view without row keeps its tab ("0") and the list says "Rien dans
« En attente »". `1` to `4` show the n-th view (not in a text field; a list with fewer
views takes the key and does nothing). A figure of the dashboard lands on its view: the
failing Pods on "En échec", the failing ExternalSecrets on "En échec", the restarts on
"Redémarrés" sorted by restarts.

**V3. Tokens.** Nothing filters a list without showing in its filter row. The namespace
token is always there ("Namespace tous ▾"): it opens the same choice as the selector it
replaces (⌘⇧N still opens the palette on it), and gets a × once a namespace is picked.
A saved view other than "Tous" shows a "Statut" token whose × goes back to "Tous". The
filter text is in its field (Escape clears it). Picking another namespace keeps the
saved view, on every list (the generic table of a kind included), and a context switch
sends the views of the Pods and External Secrets lists again to the new host with
their filters (L2): the tab, the token and the rows always agree.

**V4. The peek.** A click on a row or j/k selects it and opens the peek on the right
(440 px, docked from 1 280 px, a drawer over the list below), or moves it to the new
row. The list does not move: its scroll stays, the selected row is scrolled into view
only when it left the view. Escape closes the peek and leaves the row selected, with
the focus on it (in the chain view, Escape first goes back to the content). Enter (or
"Ouvrir") opens the full detail; ⌘[ from the detail comes back to the list, the same
row selected, the peek open. The peek is the region of ⌘3 and Tab. In the peek, j/k
move the selection of the list, Enter opens the detail, `l` the logs of a Pod, `s` its
shell (protected, as everywhere), `w` the chain view. Its content, top to bottom: "Kind
· namespace" with the `esc` keycap, the name in mono 15 px, the status badge, the cause
banner (V6), the containers of a Pod (name, state, restarts, the message of its state
with the names of the objects the app holds as links, V7) or nothing, then
"Propriétés" (a Pod: node, owner, ready, phase, created; an ExternalSecret: store,
Secret, last sync, failing since, created; a generic row: its columns, or the summary
lines of its kind once the app holds its detail). The actions: "Ouvrir ↵" (primary),
"Logs l" and "Shell s" for a Pod (disabled with the reason of the Shell button), "⋯"
with "Copier la chaîne y" where a chain applies.

**V5. What a selection may cost.** Moving the selection (a click, j/k, a view, a token)
sends what it sent before the peek existed (`Select`), plus, for a row of the Pods or
External Secrets list, its detail (`OpenDetail`: built by the core from its own state,
never a request to the cluster), and keeps the index of what the host holds up to date
while the peek is open (memory only, as the palette's). The detail is asked by list, not
by kind: a row of a generic table (an ExternalSecret listed with the custom resources
too, in a namespace the engine may not watch) shows its cells, since its detail is a
GET to the cluster. A selection never sends a request, never starts a watch or a LIST
that `Select` alone did not, and never asks for the chain of a Pod. The Secrets whose
metadata is watched (the interest of the engine) stay what they were before the peek:
the namespaces that hold ExternalSecrets, the namespace of the selected Pod (`Select`
of a Pod always made it interesting, so that its chain is ready: one namespace at a
time, replaced by the next selection, metadata only, never cluster-wide, S1/ENG-24),
and the namespace of a chain asked for (`w`). The External Secrets list keeps asking
for the chain of its selected ExternalSecret, as its docked panel did (its namespace
already holds ExternalSecrets). The detail of an Application or a Certificate is a
request to the cluster: only a click on its row (as before) and `w` ask for it, never
j/k. `tests/peek_live.rs` walks the Pods list (a namespace with ExternalSecrets, the
namespace of the testkit with none, every namespace), the External Secrets list and a
generic table of ExternalSecrets in a namespace the engine does not watch.

**V6. The cause banner.** "Bloqué par <kind> <namespace/name>" with the sentence of the
cause and "Voir pourquoi `w`", drawn only from a chain the app already holds for the
object of the peek (the last chain the core sent, when it starts there) that found an
anomaly. With no such chain there is no banner until the user presses `w`.

**V7. Links in messages.** A shared helper (`crate::linkify`) turns a name in a raw
message into a link to its detail when it names an object the app holds (the index of
what the host holds, the nodes of the chain shown): a kind word followed by a name
(`Secret payments/db-credentials`, `secret "db-credentials"`, resolved in the
namespace of the object, then cluster-wide), or a `namespace/name` when exactly one
kind was named before it in the same sentence. Anything ambiguous stays text.

**Focus.** The keys of the window are read on `.app`: every focus move checks that its
element is still in the page and falls back on `.app` (never `<body>`); an overlay
that closes without saying where the focus goes (the palette, the sheet, a menu, the
peek, a dialog) gives it back to the region of the state. The docked peek and the
drawer are one element whose class changes at the breakpoint: a resize across 1 280 px
keeps the focus in it (and asks for it again). A list drawn again (back from the
detail with ⌘[ or Escape, back from another screen) scrolls back to the offset of its
state, so its selected row is on screen.

## D1 to D8: the detail page and its logs

**D1. The breadcrumb.** On a detail, the main bar is its breadcrumb: `←` (the place
before, as ⌘[; with none, the list of the object, the focus on its row), the list of
its kind (back to that list, the object selected; the detail only closes when that list
is under it with the object selected), its namespace (that list with its namespace
token on it, `SetNamespace` or `SetKindNamespace`, as the token sets it; none for a
cluster-scoped object), then its name in mono. On the right: "Logs `l`" (a Pod, off its
Logs tab), "Shell `s`" (a Pod; protected: the same flow, the same disabled state and
reason as everywhere; on this bar the reason is the tooltip of Shell and the accessible
description of its button, not a line of the bar), "⋯" ("Copier
la chaîne `y`" where a chain applies, "Copier le nom", "Redirection de port… `⇧F`" on a Pod, Service, Deployment or StatefulSet, which only
opens the dialog of L8, dimmed with its reason as tooltip and accessible description
without a confirmed identity or offline; then, after a separator, last and in critical text, "Supprimer… `⌘⌫`" with a trash icon on every
object of a listed kind: protected, it only opens the confirmation popup of L8, dimmed
with its reason as tooltip and accessible description without a confirmed identity or
offline), then the state chips of the main bar when they apply (the
stale watches, the objects not decoded, the resync, "TLS non vérifié", the connection
when it is not live) and "Protégé", always. The crumbs fit in what the right group
leaves, every chip counted; in a narrow window the namespace crumb gives way first, then
the name is cut in its middle, whole in its tooltip (`detail::fit_crumbs`; the
stylesheet ends it with an ellipsis rather than cut it silently); the actions keep their
width. Escape closes the "⋯" menu first (wherever the focus is: the search of the logs
keeps its text), then the detail; while the menu is open the window keys wait (K5); a
press in the page, the search or the container selector closes it, and so does the
focus leaving the detail (Tab, ⌘1…⌘4, a click on the sidebar): the menu never holds the
window keys from a region the user left. The "⋯" menu of the peek closes the same way
when the focus goes to the sidebar or the detail.

**D2. The header.** The name in mono 20 px, the status badge ("CrashLoopBackOff · 38
redémarrages" for a Pod that restarted), the freshness badge when the source is not
live, then one meta line in `--text-2` 12.5 px: "Pod dans payments · Nœud
kwok-node-4307 · Prêt 0/1 · Créé il y a 2h 41m" (an ExternalSecret: its store, its
Secret, its last sync; a Secret or a ConfigMap: its key count; any kind: its namespace
and its age). The Logs tab keeps the name (17 px) and the badge only.

**D3. The tabs.** "Vue d'ensemble", "Pourquoi" (a red dot, named "En échec", when the
object fails or the chain the app holds for it has a cause; for an Application or a
Certificate, when its "Why?" has a cause), "Événements" with their
count, "Logs" (Pods), "YAML". Overview and Events read what the app already holds;
YAML GETs the object once while its tab is open (a Secret in full; on a 403 the
metadata the app already holds, with no other GET, and the note "Metadata seulement :
ce compte ne peut pas lire les valeurs de ce Secret (403)"; for a Secret whose values
were shown, once more when the host hides them because the Secret changed or the
connection ended (the full text is dropped first)); Logs opens its log session the first
time; Why asks for the chain of a Pod or an ExternalSecret (`RequestChain`), which
widens the Secret/ConfigMap watches to the namespaces of the chain. So Why asks only
when the user picks it (`w`, a click, "Voir la chaîne", "Copier la chaîne" without a
chain held): the arrows pass over it without asking, and the tab then offers "Voir la
chaîne `w`" (Enter or `w` asks). The "Why?" of an Application or a Certificate (R9)
reads its detail and asks for nothing; the relations of any other kind of the generic
browser come with its detail. The tab draws the shared "Why?" in a column of 640 px at
most, so that its lines stay readable.

**D4. Overview.** Two columns, the right one 330 px (`--detail-side-w`); one column
below 1 280 px, where the peek becomes a drawer. Left: the cause banner (the sentence
of the cause as its title, the chain in one line ending with "ce Pod", "Voir la chaîne
`w`", "Copier la chaîne `y`"), drawn only from a chain the app already holds for the
object, as in the peek (V6); "Conteneurs" (name, image in mono `--text-3`, the state at
the right in its tone, "en attente · CreateContainerConfigError", the last termination,
the raw message with the names of the objects the app holds as links, V7) or the key
fields of the kind ("Synchronisation" of an ExternalSecret, the provider of a store, the
keys of a Secret with "Afficher les valeurs", the fields of a generic kind);
"Conditions" (type in mono, a status dot, the reason, the time; the message of a
condition in its bad state under it; none for a kind that has no conditions, a
ConfigMap, a Secret, a ServiceAccount…); "Derniers événements" (the 3 newest, "Tous (n)"
opens the Events tab; the count column as wide as its widest count in the language
shown; a message on one line, whole in its tooltip). The Events tab draws every event
in the same rows, each message whole, wrapped. The key fields of a generic kind leave out what the page shows elsewhere (its
kind, in the breadcrumb and the meta line; the sync and health of an Application in the
header badges; a condition in the Conditions section) and set prose (a message) in the
UI font, names, versions and dates in mono. Right: "Liés", "Propriétés" (the fields
shown nowhere else: the creation is in the meta line, its date in its tooltip; no
section when none is left), "Labels" (mono chips) and the annotations, each only when
there are some.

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
<ctx>` command and "Copier la commande"; offline, the banner says so. The peek pane
never has the button. The values are never given to the assistant (C3).

**D5. Related objects.** One line per object: its kind, its name as a link that opens
its detail (through the history, so ⌘[ comes back), its state at the right in its tone.
They come from what the detail already holds: for a Pod its owner (and the Deployment
above a ReplicaSet when the index of what the host holds has it), the Secrets and
ConfigMaps it references (env, envFrom, volumes, image pull secrets) with the
ExternalSecret that writes such a Secret, its ServiceAccount and its Node; for an
ExternalSecret its store, the Secret it writes and the Pods that use that Secret; for a
generic kind its owners, children and the relations of its group; for any other its
owner. A state comes from the chain the app holds (its node label and tone), else from
the index of the host (memory only, kept up to date while the detail is open, as for
the peek). The kind column is as wide as the longest kind shown (a kind name is never
cut below 140 px); the names fit the column the layout uses (330 px, or the page in one
column), counted in the widest mono font (SF Mono in WebKit, 0.62 em), so that a cut
name never overflows its box; when a name and its state do not fit on one line, the
name is cut in its middle down to 18 characters, then the state goes under it, whole. With nothing to show:
"Aucun objet lié connu". A Secret is a name and a link, never a value. 12 lines at
most, then "n de plus".

**D6. No new request.** Opening a detail and moving between its tabs sends what the
same moves sent before the Triage detail: `OpenDetail` (built by the core from its own
state), `RequestYaml` on YAML (one GET of the object), the log session on Logs,
`RequestChain` on Why when picked (D3), `CloseDetail`. The breadcrumb, the meta line,
the banner, the related column and the linkified messages read only what the app
holds. Opening a related object sends what opening it from its list sends.
"Afficher les valeurs" and the YAML tab of a Secret each send one GET of it in full
(the YAML tab once more after such a hide).
`tests/detail_live.rs` checks it on the fake cluster of the testkit (the S1 Pod, a Pod
of a namespace without ExternalSecrets, the S1 ExternalSecret, each through Overview →
Events → YAML → Overview, → and ← over Why, then a related Secret).

**D7. Logs.** The toolbar, left to right: the container (init, sidecar and ephemeral
containers marked), "Actuelle | Précédente" (Précédente by default for a restarted
container that waits; off, with "Pas d'exécution précédente : app n'a pas redémarré",
for a container that never restarted), the levels "Tous | Erreur n | Avert. n | Info n"
(a count of four digits and more in short, "1,4k", the exact count in the tooltip:
"1 428 lignes"), the search with "3 / 9" and ↑ ↓ (never under 260 px, so that the text
keeps at least 120 px with a count of four digits, "4 / 1 428", in every language at
1 440 px; the toggles go to a second row first), then the toggles that show their
state: "Horodatage", "Retour à la ligne" and "Suivre" drawn as their icon and switch
(their name in their tooltip and for assistive technologies), "En pause" (on while the
stream is paused; a click pauses or resumes it), and the download. The state line under the toolbar shows only what needs
words: connecting, not started yet, paused, cut ("Reprendre"), the current run ended
("Reprendre"), a failure with its action and code, and the lines a full buffer dropped;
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
`--text-3`), its text; every match highlighted, the line of the current match washed
with a 2 px accent bar. Rows are 22 px (`--log-line-h`): off "Retour à la ligne" one
row per line and the pane scrolls sideways; on, long lines wrap like a terminal, at the
last character that fits (spaces included), so that the rows of each line follow from
its own width: its columns are read once when it arrives, and a hidden probe row
measures the width of the text column and the advance of a character (mono, CJK,
emoji) when it changes. The top of every line is known: `n`/`N`, `⇧E` and a level
click put the match a third down the view whatever the lines before it, scrolling
never jumps, and the line read stays in place when the width, "Horodatage" or "Retour
à la ligne" changes. Scrolling up stops following and shows "12 nouvelles lignes · reprendre
End" at the bottom right, counting only the lines the level filter shows; End or a click
follows again. A previous run read to its end shows the pill only for lines that came in
after the scroll.

**D8. Download.** The download writes the lines held for the container and the run
of the session (whatever the filter and the search, each with its kubelet time when the
stream has one, RFC 3339 UTC) to `~/Downloads/<pod>-<container>[-previous]-<yyyymmdd-hhmmss>.log`:
never over a file (`-1`, `-2`…), readable by its owner only (0600), each name part
kept to the characters of a Kubernetes name and cut so that the name fits 255 bytes.
A toast says where, with "Afficher dans le Finder" (`open -R <path>`, the path one
argument, no shell). The folder is given by the app (tests use a temporary one); with
no Downloads folder the button is off and says why. It writes log lines only, never a
Secret value.

## I1 to I7: the Issues screen

**I1. The start screen.** The app opens on "Problèmes" (frame A1), the first entry of
the sidebar; ⌘0 and G then I show it from anywhere; "Vue d'ensemble" stays reachable
from the sidebar, the palette and G then O. The main bar: "Problèmes", the tabs
"Ouverts n" (Critical and Needs attention), "En observation n" and "Résolus aujourd'hui
n" (`1` to `3`, from the list, the pane or the sidebar), then live and "Protégé".
The list: on "Ouverts", the headers "Critique n" and "À surveiller n" (34 px, folded
and unfolded with the mouse, with Enter on a header, ← and →), then rows of 44 px: the
severity icon (a red square with "!", an amber triangle, an eye when watched, a check
when resolved), the title sentence, the mono `ns/name` of the cause (an ellipsis), "N
concernés", the area (the sidebar section of the kind of the cause) and the age ("2h
41m", "19h", "6m": kubectl units in every language); on a narrow list (the pane docked
at 1 280 px) the area gives its room to the title, which gives way first (an ellipsis;
the `ns/name` keeps a floor, the chip and the age never move). A resolved row says
"résolu à HH:MM · a duré 2h 41m" in place of the area and the age; on a narrow list,
"HH:MM · 2h 41m", the words in its styled tooltip. The highlighted row
has the selection wash and the 2 px accent bar. More issues than the list holds: the
host sends at most 100 open issues, of which at least 25 Needs attention when there are
that many, so both groups always show; a group whose issues are not all in the list
keeps its header and ends with "et n de plus", as do Watching (50 sent) and Résolus
aujourd'hui (50 sent). Coming back from a detail or another screen, the list scrolls
back to where it was. When the highlighted issue leaves its tab, the highlight goes to
the issue that takes its place (the next row, the previous one when it was the last)
and the list keeps its scroll; merged into another issue, it follows it there. A
double click on a row opens its cause, also under 1 280 px where the first click opens
the drawer over the row (the click guard of the lists: while it runs, the second click
does nothing in the drawer, "Voir le pourquoi complet" and the copy button of "Vérifier
le droit" included).
Below the
list, "Tout le reste va bien" and four stats in one bordered strip (Pods en exécution,
Nodes prêts, Redémarrages / h with "contre n" a day ago, Secrets synchronisés; a narrow
cell puts the total under the value and its label on two lines, nothing is cut), each
with a flat sparkline of the dashboard history (1.5 px, `--text-3`, in the critical
colour only when worse than 24 h ago); a stat a reading cannot give shows "—", its
reason in a styled tooltip; a click opens its list (Pods on "En échec", Nodes, Pods on
"Redémarrages" sorted by restarts, External Secrets on "En échec"). Then "Événements
récents": the six latest Warning Events (reason, `ns/name` · message, its full text in
a styled tooltip, ×count, age); a click opens its object on its Events tab, as on the
dashboard; "Tous les événements" opens the Events list.

**I2. Empty and quiet states.** No open issue: a check and "Rien ne requiert votre
attention pour l'instant" above the healthy strip, and no pane; the other tabs say "Rien
en observation" and "Rien de résolu aujourd'hui". Before the first list (not connected,
the Pods not read yet): four skeleton rows. A source refused with a 403 (a watch or a
reading): one quiet line under the list ("Impossible de lire les Applications Argo CD :
accès refusé"); its issues are missing.

**I3. Where the issues come from.** The host computes the list from what it already
holds and sends it while the screen is shown (`kd_api::issues`, kd-core `issues`):
failing Pods grouped by their controller owner and their reason (CrashLoopBackOff,
image pull, CreateContainerConfigError and the other start errors, OOMKilled and
Error, Evicted, Unschedulable; a ReplicaSet named `<deployment>-<hash>` whose Pods
carry that `pod-template-hash` is folded into its Deployment; a Pod without owner and a
static Pod, owned by its Node, are each their own group; a container running again
between two back-offs, not ready, whose last run failed less than 15 minutes ago, is
still in its crash loop (the kubelet starts it again up to 5 minutes after its exit
and forgets the back-off only after 10 minutes of running); a failed Pod of a Job that
a later Pod of the same Job completed is not failing); ExternalSecrets failing or late,
SecretStores and ClusterSecretStores
not ready; Deployments with unavailable replicas, Nodes NotReady and pending claims
from the bounded lists of the dashboard readings (a NotReady node is named cordoned or
not); Argo CD Applications (Degraded,
Missing, OutOfSync, Progressing, Suspended) and cert-manager Certificates (not ready,
expired, expiring, renewal overdue), two more readings of the live host when their CRD
is served (Table pages, the limits of the other readings, a 403 kept as "forbidden",
never a GET per object). Warning Events date the issues and count their warnings; they
never make one. Severity: Critical (failing Pods, an ExternalSecret failing, a store not
ready, a Deployment without an available replica, a Node NotReady, an Application
Degraded or Missing, a Certificate not ready or expired); Needs attention (a Deployment
partly unavailable, Pods unschedulable for more than 5 minutes, a pending claim, an
Application OutOfSync, a Certificate within 7 days of its end or past its renewal
time); Watching, its own tab (an ExternalSecret late, a Certificate 7 to 30 days from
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
it keeps the row of the group (its id, its title). Kept by the host since local
midnight or the start of the app, whichever is later, never stored. The order:
severity, most affected, oldest, then id. The list recomputes only when what it reads
changed (a reading counts when its value or its refusal changed, not its time).

**I4. Grouping by root cause.** For each issue whose cause the chain covers (a Pod, an
ExternalSecret), the core computes the chain from its cached state only (no chain
request, no new namespace of interest, nothing sent; at most 64 chains per recompute,
a recompute at most every 5 s and only when an input changed or chains are left to
compute, or every minute for the states that change with time; first the issues the
list will send, its Needs attention places included, then those whose chain finds a
merge; at most 2 048 chains kept, none computed past that). Issues whose main track ends on the same certain cause
merge into one issue rooted at that cause: its title is the cause's ("AWS refuse le
SecretStore aws-sm-checkout"; a cause that is no issue of its own reads the rule
sentence of the chain, as the cause banner and the "Pourquoi ?" do), its severity the
worst, its start the earliest, its affected objects the union of the members' and the
objects of the chain between them. A probable cause never merges: the pane says "Cause
probable". A store not ready with no failing dependant stays its own issue. Title
sentences, one per reason, are in kd-catalog (`issues.title.*`); kinds and states stay
in English.

**I5. The pane.** 452 px on the right, docked from 1 280 px while an issue is
highlighted (the first one at open), a drawer over the list below that a selection
opens and Escape closes. Top to bottom: the eyebrow (severity, "depuis 06:05 · 2h 41m";
"vu depuis" when the cluster gives no time and the start is when the app first saw it;
"Résolu · résolu à … · a duré …"), the title (17 px, semibold), "Cause racine" (or
"Cause probable", mono `Kind ns/name`) and "Concernés" ("6 objets · 3 Pods ne peuvent
pas démarrer"), then the shared "Pourquoi ?" (R9): the chain the core computed, carried
in the list (cause on top, the start at the bottom, sibling Pods folded); for an
Application or a Certificate, a one-node "Pourquoi ?" from its reading and "Voir le
pourquoi complet `w`", which asks for its detail as their views do, then its full
"Pourquoi ?" replaces it; for a Deployment, a Node or a claim, a one-node "Pourquoi ?"
(the object, its state, its message). A resolved issue is drawn as last seen, without
its tone. Then "Vérifier le droit" (I6) and the actions: "Ouvrir le <kind de la cause>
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

**I7. What is sent.** Showing the screen sends `SubscribeIssues` (and the overview
subscription of the session, once); the host answers at its next tick and then sends
the list when it changed, at most every 5 s. Leaving it sends `UnsubscribeIssues`, and
`CloseDetail` when `w` asked for the detail of an Application or a Certificate. Moving
the highlight (j/k, the arrows, a click), the tabs, folding a group send nothing: the
pane draws from the list. Enter (or "Ouvrir") opens the detail of the cause as from its
list (`OpenDetail`); `w` on an Application or a Certificate asks for its detail
(`OpenDetail`), and closing a detail opened over that full "Pourquoi ?" asks for it again
only while the pane still shows it (the highlight moved: nothing); a double click
through the drawer sends one `OpenDetail`, as on a docked row; `w` on another cause
gives the focus to the pane; a recent event opens
its object as on the dashboard; `s` opens a shell in the Pod of the chain (the
protected flow). No Secret is ever listed or watched cluster-wide for this screen
(S1/ENG-24), and phase 2 never widens the namespaces of interest.

## C1 to C6: the cluster assistant

**C1. Opening and the panel.** ⌘J, the "Assistant" entry of the sidebar (under "Vue
d'ensemble") and the palette row "Assistant" open the panel; the "⋯" menu of the sidebar
foot and the palette row "Réglages de l'assistant…" open its settings (C2). The panel is a
440 px drawer at the right of the main panel, above the peek, in the peek's family; it is
not modal: the list on its left stays usable, and it goes inert with the rest under a
dialog. Its header holds "Assistant · <context>", then the settings (a gear), "Nouvelle
conversation" (dimmed while there is nothing to clear), close and `esc`. Escape closes it
(after an open menu, before the peek or the detail), ⌘J too; the draft stays. Before a
pick it says "Ouvrez un contexte pour poser des questions." over a disabled field, and
the palette rows are not listed. Not set up, it says "L'assistant est désactivé", what it
would send and where, and "Configurer…". Set up and empty, it shows "Une question sur
<context> ?", the read-only note and three suggestions (the first names the open detail
or the selected row when there is one); a suggestion fills the field and sends nothing.
The question field takes at most 4 000 characters; "Envoyer" (or Enter) sends it, with
the open detail, else the selected row of the peek, as what the user is looking at. While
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
`key_saved`); the key goes only to the macOS Keychain, on a background thread (the
Keychain can ask first), never to a file, a log, the diagnostic report, a command, an
event or a debug line, and it is never shown again: a saved key shows "Enregistrée dans le
trousseau" with "Remplacer" (a new password field) and "Oublier" (removes it from the
Keychain). "Enregistrer" checks the three fields, saves and closes; "Enregistrer et
tester" saves, keeps the dialog open and sends one short request to the server (no
cluster data), whose verdict shows under the "Ce qui est envoyé" well ("Le serveur a
répondu et accepte les outils." or the error with what to do); it needs an open context.
"Annuler" or Escape closes without saving. The dialog opens on the first empty field; a
field that fails its check says why under it, in red, and nothing is saved. Outside macOS there is no Keychain: saving a key says the Keychain refused it.

**C3. What is sent.** While the assistant is set up, the panel always shows under its
header "Envoyé à <URL> : vos questions et ce que l'assistant lit, jamais les valeurs des
Secrets." No cluster data is sent before the first question ("Enregistrer et tester"
sends one short request without cluster data, C2). A question sends to
`<base URL>/chat/completions` the question, the conversation of this context so far and
what the assistant read for it: lists the app already holds, objects as YAML (a Secret is
its metadata and key names only; managed fields, most annotations and literal env values
are removed), events, log lines, the "Why?" chain and the issues. Before anything leaves,
text that looks like a token, a password, a private key or a credential in a URL is
replaced with `[REDACTED]` (a heuristic: a credential that does not look like one can
pass); a question that lost values says "N valeurs masquées avant l'envoi" under it, a
read that lost values "N valeurs masquées" on its line. Secret values are never read for
the assistant, and the values the app shows you (D4) are never sent; a value you type or
paste into a question passes only through the heuristic redaction. The key goes only in
the `Authorization` header of
those requests.

**C4. Reads and limits.** The assistant reads through the app only, and every read is a
line in the conversation ("Lu : …", a dot that pulses while it runs, red with its reason
when it failed). Lists, the issues and the "Why?" chain come from what the app already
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

**C5. Proposals.** The assistant can only propose a delete or a port-forward. A proposal
is a card in the conversation, "Proposé : supprimer <Kind> <name>" (red left border) or
"Proposé : redirection de port vers <Kind> <name>, port <port>" (accent border), with the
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

## Other rules

### The chain view of the peek

- `w` swaps the content of the peek for the "Why?" of its object (R9, V5); `w` again,
  Escape or "Retour à l'aperçu" goes back to the content. On the Pods list the chain
  view shows the chain of the Pod it was asked for: a selection of another Pod shows
  that Pod's content. On the External Secrets list the selection asks for the chain of
  the ExternalSecret, as the docked panel did, so the chain view follows the selection.
  On the Argo CD and cert-manager lists the chain view is the "Why?" of the
  Application or the Certificate, read from its detail; the same keys move through it.
- `w` works on the selected row of the Pods, ESO, Argo CD and cert-manager lists, and
  in their peek. Switching screens closes the peek; each screen keeps its own chain,
  asked for again when it comes back.
- While a chain is computed, the title of the asked object stays drawn above "Calcul de
  la chaîne…", so that the title does not move when the chain arrives.
- The tone and tags of a node come from one rule, `kd_catalog::chain_look`; the UI only
  maps a tone to a CSS class. In order: (1) a node the core is not sure about (probable,
  403, "absent ?") is probable, with a dashed ring; (2) a cause takes the worse of its
  own state and the severity of the track it heads; (3) a node carrying the rule of a
  track takes the severity of that track; (4) any other node takes the tone of its
  state. "Cause racine" marks a certain cause, "piste probable" every probable node,
  "point de départ" the start.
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
  ExternalSecrets).
- A status label that does not fit next to its dot ends with an ellipsis. The Store
  column of the ExternalSecrets table uses the UI font.
- Rows are 34 px under a 32 px header (`layout::TABLE_ROW_HEIGHT`,
  `TABLE_HEADER_HEIGHT`), the names in mono 12 px, the first cell padded 18 px. A
  narrower table (the peek docked next to it) gives up columns by priority before it
  cuts the names (`table::fit_columns`): on the Pods list Node goes first, then the
  Restarts header gives up its text (`↻`, the label in its tooltip); on the ESO list
  the "24 h" column, then the store; on a generic list its IP columns, then its last
  columns. A name keeps its middle ellipsis and its tooltip.
- "Rechercher ou lancer…", the second row of the sidebar, shows the ⌘K keycap and
  opens the command palette (K2); `/` focuses the filter of the table on screen.

### ESO list

- The External Secrets list is a list like the others (V1 to V7): no KPI row and no
  history band (the charts are on the dashboard only). The "24 h" column of its table
  stays; the coverage of an hour ("App ouverte 47 min sur 60 min") is in its tooltips.

### Text and window

- Every string from the cluster (names, namespaces, statuses, context names and hosts,
  raw messages, catalog sentences with cluster parameters) goes through
  `kd_api::text::display_safe`: C0 and C1 controls and bidi controls are removed, and
  line breaks and tabs are shown as a space.
- The search field of the context picker shows the "⌘O" keycap on its right (⌘O closes
  the picker like Escape when a context is open).
- The window title is "Kubetaro" (hidden behind the transparent OS title bar; the
  traffic lights sit in the top 44 px of the sidebar, which drags the window, like the
  main bar but its controls). That strip stays a drag area while the picker or a
  dialog is open.
- The page of a screen has no head: its title and its object count are in the main bar.
- The sidebar: Problèmes (I1), Vue d'ensemble; "Épinglés" (Pods, Deployments); "Modules" (External
  Secrets; Argo CD and cert-manager when served); "Ressources" (one section per kind
  category, each folded until opened; a folded section still lists the kind on
  screen); "Ressources personnalisées", folded, with the number of its kinds. j/k walk
  the entries shown and the section titles, in this order; Enter on a title opens or
  folds its section (→ opens it, ← folds it), so every kind is in reach of the
  keyboard. An entry shows its failing count in critical text ("En échec : n" in its
  tooltip), or its count to watch in warning text, from the data the app already has:
  failing Pods from the dashboard summary, failing ExternalSecrets from the ESO
  summary, and to watch the degraded Deployments (some replica unavailable, a warning
  in their list), NotReady nodes and pending claims; Argo CD and cert-manager from the
  periodic readings of the host (those of the Issues screen: Applications Degraded or
  Missing failing, OutOfSync to watch; Certificates not Ready failing, ending within 30
  days to watch, up to a few minutes old), or, before a reading, from the rows of their
  view while it is open; "Problèmes" its open issues while its screen is shown
  (critical text when one is Critical, warning text otherwise).
