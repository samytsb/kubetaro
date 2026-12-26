//! The shortcuts sheet (`?`), without drawing: the one table of the keys it lists, and
//! its own keys.
//!
//! [`COLUMNS`] is the single source of the sheet: the sheet is drawn from it
//! ([`crate::ui::shortcuts`]), and a test presses every key it lists, through
//! [`crate::keys::handle_key`], in the place the sheet says it works ([`Place`]): a
//! key the reducer does not handle there cannot be listed.
//!
//! The sheet keeps every key while it is open: Escape or `?` closes it and the focus
//! goes back where it was; the command shortcuts of the system (⌘Q, ⌘C) go on.

use kd_api::detail::DetailTab;
use kd_catalog::application::keys as application;
use kd_catalog::group::keys as group;
use kd_catalog::keys as text;
use kd_catalog::pod_files::keys as files;
use kd_catalog::room::keys as room;

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};

/// One key press of the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    /// A key that produces this text, without modifier (`j`, `/`, `?`, `N`).
    Char(&'static str),
    /// Shift and this letter (`⇧ R`).
    Shift(&'static str),
    /// The command key and this character (`⌘ K`): Ctrl outside macOS.
    Command(&'static str),
    /// The command key, Shift and this letter (`⌘ ⇧ N`).
    CommandShift(&'static str),
    /// The command key and this digit of the keyboard (`⌘ 0`), whatever the layout
    /// produces for it.
    CommandDigit(u8),
    /// Enter (`↵`).
    Enter,
    /// Tab (`⇥`).
    Tab,
    /// Shift and Tab (`⇧⇥`).
    ShiftTab,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Shift and arrow up (`⇧ ↑`).
    ShiftUp,
    /// Shift and arrow down (`⇧ ↓`).
    ShiftDown,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// End.
    End,
    /// Escape (`esc`).
    Escape,
    /// Backspace (`⌫`).
    Backspace,
    /// The command key and Backspace (`⌘ ⌫`): Ctrl outside macOS.
    CommandBackspace,
    /// Shift and F10 (`⇧ F10`).
    ShiftF10,
    /// The context-menu key of a PC keyboard (`≣`).
    Menu,
}

impl Stroke {
    /// The keycaps of this press, in order. Key names are symbols, never translated.
    pub fn caps(self) -> Vec<String> {
        let upper = |text: &str| text.to_uppercase();
        match self {
            // The space bar has no letter: its sign is the one keyboards print.
            Stroke::Char(" ") => vec!["␣".to_string()],
            Stroke::Char(text) => vec![text.to_string()],
            Stroke::Shift(text) => vec!["⇧".to_string(), upper(text)],
            Stroke::Command(text) => vec!["⌘".to_string(), upper(text)],
            Stroke::CommandShift(text) => {
                vec!["⌘".to_string(), "⇧".to_string(), upper(text)]
            }
            Stroke::CommandDigit(digit) => vec!["⌘".to_string(), digit.to_string()],
            Stroke::Enter => vec!["↵".to_string()],
            Stroke::Tab => vec!["⇥".to_string()],
            Stroke::ShiftTab => vec!["⇧⇥".to_string()],
            Stroke::Up => vec!["↑".to_string()],
            Stroke::Down => vec!["↓".to_string()],
            Stroke::ShiftUp => vec!["⇧".to_string(), "↑".to_string()],
            Stroke::ShiftDown => vec!["⇧".to_string(), "↓".to_string()],
            Stroke::Left => vec!["←".to_string()],
            Stroke::Right => vec!["→".to_string()],
            Stroke::End => vec!["End".to_string()],
            Stroke::Escape => vec!["esc".to_string()],
            Stroke::Backspace => vec!["⌫".to_string()],
            Stroke::CommandBackspace => vec!["⌘".to_string(), "⌫".to_string()],
            Stroke::ShiftF10 => vec!["⇧".to_string(), "F10".to_string()],
            Stroke::Menu => vec!["≣".to_string()],
        }
    }

    /// The key input of this press, as a keyboard sends it.
    pub fn input(self) -> KeyInput {
        let char_with = |text: &str, shift: bool, command: bool| KeyInput {
            key: KeyName::Char(text.to_string()),
            digit: None,
            bracket_key: false,
            shift,
            command,
            alt: false,
            repeat: false,
        };
        let named = |key: KeyName, shift: bool| KeyInput {
            key,
            digit: None,
            bracket_key: false,
            shift,
            command: false,
            alt: false,
            repeat: false,
        };
        match self {
            Stroke::Char(text) => KeyInput::char(text),
            Stroke::Shift(text) => char_with(&text.to_uppercase(), true, false),
            Stroke::Command(text) => char_with(text, false, true),
            Stroke::CommandShift(text) => char_with(&text.to_uppercase(), true, true),
            Stroke::CommandDigit(digit) => KeyInput::command_digit(digit),
            Stroke::Enter => named(KeyName::Enter, false),
            Stroke::Tab => named(KeyName::Tab, false),
            Stroke::ShiftTab => named(KeyName::Tab, true),
            Stroke::Up => named(KeyName::ArrowUp, false),
            Stroke::Down => named(KeyName::ArrowDown, false),
            Stroke::ShiftUp => named(KeyName::ArrowUp, true),
            Stroke::ShiftDown => named(KeyName::ArrowDown, true),
            Stroke::Left => named(KeyName::ArrowLeft, false),
            Stroke::Right => named(KeyName::ArrowRight, false),
            Stroke::End => named(KeyName::End, false),
            Stroke::Escape => named(KeyName::Escape, false),
            Stroke::Backspace => named(KeyName::Backspace, false),
            Stroke::CommandBackspace => KeyInput {
                command: true,
                ..named(KeyName::Backspace, false)
            },
            Stroke::ShiftF10 => named(KeyName::F10, true),
            Stroke::Menu => named(KeyName::ContextMenu, false),
        }
    }
}

/// The keys of one line of the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    /// One press (`⌘ K`, `/`).
    One(Stroke),
    /// Several keys side by side, each one works (`d w e`, `/ n N`).
    Each(&'static [Stroke]),
    /// A sequence: the first key, "puis", the second (`G puis P`).
    Then(Stroke, Stroke),
    /// Two sets of keys, "ou" between them (`j k ou ↑ ↓`).
    Or(&'static [Stroke], &'static [Stroke]),
    /// A run of keys drawn as its first and last ("1 … 4"); each works on its own.
    Span(&'static [Stroke]),
}

impl Keys {
    /// The key sequences a test presses: each works on its own.
    pub fn sequences(self) -> Vec<Vec<Stroke>> {
        match self {
            Keys::One(stroke) => vec![vec![stroke]],
            Keys::Each(strokes) | Keys::Span(strokes) => {
                strokes.iter().map(|stroke| vec![*stroke]).collect()
            }
            Keys::Then(first, second) => vec![vec![first, second]],
            Keys::Or(first, second) => first
                .iter()
                .chain(second)
                .map(|stroke| vec![*stroke])
                .collect(),
        }
    }
}

/// The label of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    /// A catalog key.
    Text(&'static str),
    /// "Aller à <screen>".
    GoTo(Screen),
    /// The name of a detail tab.
    Tab(DetailTab),
}

/// Where a line's keys work: the places the test presses them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Anywhere: the list, the sidebar and the detail.
    Anywhere,
    /// A list with a selected row.
    List,
    /// A list with a checked row.
    Checked,
    /// The detail of the selected row of a list.
    Drawer,
    /// A list of the "Pourquoi" group (Pods, External Secrets) with a selected row.
    WhyList,
    /// In a chain: the Why tab of the drawer of a Pod or an ExternalSecret.
    Chain,
    /// The detail of a Pod that fails (its Why tab shows).
    Object,
    /// The Logs tab of the detail of a Pod or of a workload.
    Logs,
    /// The Files tab of the detail of a Pod, its folder read.
    Files,
    /// The detail of an Argo CD Application.
    Application,
    /// The tab of what an Application deploys.
    Resources,
    /// The tab of what it deployed, on a version it can go back to.
    History,
    /// The list of the Issues screen, an issue highlighted.
    Issues,
    /// The page of what changed, its first row current.
    Changes,
    /// On the page of the access rights.
    Rights,
    /// On the page of what the workloads ask for and use.
    Sizing,
    /// On the page of what the scanners found.
    Scans,
    /// On the page of the rules.
    Compliance,
    /// On the page of who can talk to whom.
    Talk,
    /// On the page before an upgrade.
    Upgrade,
    /// On the page "Compare".
    Compare,
    /// On the page "All my clusters".
    Clusters,
    /// The Overview, the mark on something that can be pinned and opened.
    Overview,
}

/// One line of the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    /// What it does.
    pub label: Label,
    /// Its keys.
    pub keys: Keys,
    /// A protected action (exec, edit and delete: it always asks for a confirmation in a
    /// popup, "Annuler" focused): tagged "protégé".
    pub protected: bool,
    /// A tag after the label saying where its keys work, when that is narrower than
    /// its group (a catalog key: "une fois affichée").
    pub tag: Option<&'static str>,
    /// Where its keys work.
    pub place: Place,
}

/// A titled group of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// The title: a catalog key, or the name of a detail tab.
    pub title: Label,
    /// A line under the title saying where the group's keys work (a catalog key).
    pub hint: Option<&'static str>,
    /// The lines.
    pub shortcuts: &'static [Shortcut],
}

const fn line(label: Label, keys: Keys, place: Place) -> Shortcut {
    Shortcut {
        label,
        keys,
        protected: false,
        tag: None,
        place,
    }
}

/// "Partout".
const ANYWHERE: [Shortcut; 15] = [
    line(
        Label::Text(text::SHORTCUTS_SEARCH),
        Keys::One(Stroke::Command("k")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::SHORTCUTS_SWITCH_CONTEXT),
        Keys::One(Stroke::Command("o")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::SHORTCUTS_SWITCH_NAMESPACE),
        Keys::One(Stroke::CommandShift("n")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::ASSISTANT_TITLE),
        Keys::One(Stroke::Command("j")),
        Place::Anywhere,
    ),
    line(
        Label::Text(kd_catalog::pod_shell::keys::ENTER),
        Keys::One(Stroke::CommandDigit(crate::shell_panel::DIGIT)),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::Issues),
        Keys::Then(Stroke::Char("g"), Stroke::Char("i")),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::Changes),
        Keys::Then(Stroke::Char("g"), Stroke::Char("c")),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::Overview),
        Keys::Then(Stroke::Char("g"), Stroke::Char("o")),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::Pods),
        Keys::Then(Stroke::Char("g"), Stroke::Char("p")),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::ExternalSecrets),
        Keys::Then(Stroke::Char("g"), Stroke::Char("e")),
        Place::Anywhere,
    ),
    line(
        Label::GoTo(Screen::Clusters),
        Keys::Then(Stroke::Char("g"), Stroke::Char("a")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::SHORTCUTS_BACK),
        Keys::One(Stroke::Command("[")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::SHORTCUTS_REGIONS),
        Keys::Each(&[Stroke::Tab, Stroke::ShiftTab]),
        Place::Anywhere,
    ),
    line(
        Label::Text(kd_catalog::room::keys::KEYS_FOLD),
        Keys::One(Stroke::Char("b")),
        Place::Anywhere,
    ),
    line(
        Label::Text(text::SHORTCUTS_SHEET),
        Keys::One(Stroke::Char("?")),
        Place::Anywhere,
    ),
];

/// "Listes".
const LISTS: [Shortcut; 12] = [
    line(
        Label::Text(text::SHORTCUTS_MOVE),
        Keys::Or(
            &[Stroke::Char("j"), Stroke::Char("k")],
            &[Stroke::Up, Stroke::Down],
        ),
        Place::List,
    ),
    line(
        Label::Text(text::SHORTCUTS_OPEN),
        Keys::One(Stroke::Enter),
        Place::List,
    ),
    line(
        Label::Text(kd_catalog::lists::keys::SHORTCUTS_CLOSE_DRAWER),
        Keys::One(Stroke::Escape),
        Place::Drawer,
    ),
    line(
        Label::Text(kd_catalog::lists::keys::SHORTCUTS_VIEWS),
        Keys::Span(&[
            Stroke::Char("1"),
            Stroke::Char("2"),
            Stroke::Char("3"),
            Stroke::Char("4"),
        ]),
        Place::List,
    ),
    line(
        Label::Text(text::SHORTCUTS_FILTER),
        Keys::One(Stroke::Char("/")),
        Place::List,
    ),
    line(
        Label::Text(kd_catalog::lists::keys::SHORTCUTS_COLUMNS),
        Keys::One(Stroke::Char("c")),
        Place::List,
    ),
    // The menu of the selected row (also on the Issues screen: the cause of the issue).
    line(
        Label::Text(kd_catalog::lists::keys::SHORTCUTS_ROW_MENU),
        Keys::Or(&[Stroke::ShiftF10], &[Stroke::Menu]),
        Place::List,
    ),
    // The checked rows (V10).
    line(
        Label::Text(group::SHORTCUTS_CHECK),
        Keys::One(Stroke::Char("x")),
        Place::List,
    ),
    line(
        Label::Text(group::SHORTCUTS_CHECK_EXTEND),
        Keys::Each(&[Stroke::ShiftUp, Stroke::ShiftDown]),
        Place::List,
    ),
    line(
        Label::Text(group::SHORTCUTS_CHECK_ALL),
        Keys::One(Stroke::Command("a")),
        Place::List,
    ),
    line(
        Label::Text(group::SHORTCUTS_CHECK_CLEAR),
        Keys::One(Stroke::Escape),
        Place::Checked,
    ),
    // The Issues screen has no sort: the line says so.
    Shortcut {
        label: Label::Text(text::SHORTCUTS_RESORT),
        keys: Keys::One(Stroke::Shift("r")),
        protected: false,
        tag: Some(kd_catalog::issues::keys::SHORTCUT_NOT_ON_ISSUES),
        place: Place::List,
    },
];

/// "Issues": the screen, its tabs and its groups (j/k, Enter, `w` and `y` work there
/// as in the lists and the "Why?").
const ISSUES: [Shortcut; 4] = [
    line(
        Label::GoTo(Screen::Issues),
        Keys::One(Stroke::CommandDigit(0)),
        Place::Anywhere,
    ),
    line(
        Label::Text(kd_catalog::issues::keys::SHORTCUT_TABS),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("2"), Stroke::Char("3")]),
        Place::Issues,
    ),
    line(
        Label::Text(kd_catalog::issues::keys::SHORTCUT_FOLD),
        Keys::Each(&[Stroke::Left, Stroke::Right]),
        Place::Issues,
    ),
    // On the detail of an object that fails too.
    line(
        Label::Text(kd_catalog::incident::keys::ACTION),
        Keys::One(Stroke::Shift("y")),
        Place::Issues,
    ),
];

/// "Ce qui a changé": its tabs and its period (j/k and Enter work there as in the lists).
const CHANGES: [Shortcut; 2] = [
    line(
        Label::Text(kd_catalog::changes::keys::SHORTCUT_TABS),
        Keys::Span(&[
            Stroke::Char("1"),
            Stroke::Char("2"),
            Stroke::Char("3"),
            Stroke::Char("4"),
            Stroke::Char("5"),
        ]),
        Place::Changes,
    ),
    line(
        Label::Text(kd_catalog::changes::keys::SHORTCUT_RANGE),
        Keys::One(Stroke::Char("p")),
        Place::Changes,
    ),
];

/// "Droits d'accès": its tabs, its rights, its popovers and its refresh (j/k, Enter, ← and →
/// work there as in the lists and on Issues).
const RIGHTS: [Shortcut; 4] = [
    line(
        Label::Text(kd_catalog::rights::keys::SHORTCUT_TABS),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("2")]),
        Place::Rights,
    ),
    line(
        Label::Text(kd_catalog::rights::keys::SHORTCUT_NEXT),
        Keys::One(Stroke::Char("n")),
        Place::Rights,
    ),
    line(
        Label::Text(kd_catalog::rights::keys::SHORTCUT_FIND),
        Keys::One(Stroke::Char("/")),
        Place::Rights,
    ),
    line(
        Label::Text(kd_catalog::rights::keys::SHORTCUT_REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Rights,
    ),
];

/// "Dimensionnement": its tabs, its YAML and its refresh (j/k, Enter, ← and → work there as in
/// the lists).
const SIZING: [Shortcut; 3] = [
    line(
        Label::Text(kd_catalog::sizing::keys::SHORTCUT_TABS),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("2"), Stroke::Char("3")]),
        Place::Sizing,
    ),
    line(
        Label::Text(kd_catalog::sizing::keys::SHORTCUT_COPY),
        Keys::One(Stroke::Char("c")),
        Place::Sizing,
    ),
    line(
        Label::Text(kd_catalog::sizing::keys::SHORTCUT_REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Sizing,
    ),
];

/// "Résultats des scans": what has a fix only, its copy and its refresh (its tabs say their
/// key; j/k, Enter, ← and → work there as in the lists).
const SCANS: [Shortcut; 3] = [
    line(
        Label::Text(kd_catalog::scans::keys::SHORTCUT_FIX),
        Keys::One(Stroke::Char("f")),
        Place::Scans,
    ),
    line(
        Label::Text(kd_catalog::scans::keys::COPY),
        Keys::One(Stroke::Char("y")),
        Place::Scans,
    ),
    line(
        Label::Text(kd_catalog::scans::keys::REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Scans,
    ),
];

/// "Conformité": its copy and its refresh (its tabs say their key; j/k, Enter, ← and → work
/// there as in the lists).
const COMPLIANCE: [Shortcut; 2] = [
    line(
        Label::Text(kd_catalog::scans::keys::COPY),
        Keys::One(Stroke::Char("y")),
        Place::Compliance,
    ),
    line(
        Label::Text(kd_catalog::compliance::keys::REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Compliance,
    ),
];

/// "Qui peut parler à qui": its tabs, its ends, its port and its refresh (j/k, Enter, ← and →
/// work there as in the lists and on Issues).
const TALK: [Shortcut; 4] = [
    line(
        Label::Text(kd_catalog::talk::keys::SHORTCUT_TABS),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("2")]),
        Place::Talk,
    ),
    line(
        Label::Text(kd_catalog::talk::keys::SHORTCUT_FIND),
        Keys::One(Stroke::Char("/")),
        Place::Talk,
    ),
    line(
        Label::Text(kd_catalog::talk::keys::SHORTCUT_PORT),
        Keys::One(Stroke::Char("p")),
        Place::Talk,
    ),
    line(
        Label::Text(kd_catalog::talk::keys::SHORTCUT_REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Talk,
    ),
];

/// "Avant une mise à jour": its tabs, its target, its refresh and its copy (j/k, Enter, ← and →
/// work there as in the lists and on Issues).
const UPGRADE: [Shortcut; 4] = [
    line(
        Label::Text(kd_catalog::upgrade::keys::SHORTCUT_TABS),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("5")]),
        Place::Upgrade,
    ),
    line(
        Label::Text(kd_catalog::upgrade::keys::SHORTCUT_TARGET),
        Keys::One(Stroke::Char("p")),
        Place::Upgrade,
    ),
    line(
        Label::Text(kd_catalog::upgrade::keys::REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Upgrade,
    ),
    line(
        Label::Text(kd_catalog::upgrade::keys::COPY),
        Keys::One(Stroke::Char("y")),
        Place::Upgrade,
    ),
];

/// The page "Compare".
const COMPARE: [Shortcut; 3] = [
    line(
        Label::Text(kd_catalog::compare::keys::SHORTCUT_SIDES),
        Keys::Each(&[Stroke::Char("1"), Stroke::Char("2")]),
        Place::Compare,
    ),
    line(
        Label::Text(kd_catalog::compare::keys::REFRESH),
        Keys::One(Stroke::Char("r")),
        Place::Compare,
    ),
    line(
        Label::Text(kd_catalog::compare::keys::COPY),
        Keys::One(Stroke::Char("y")),
        Place::Compare,
    ),
];

/// The page "All my clusters".
const CLUSTERS: [Shortcut; 1] = [line(
    Label::Text(kd_catalog::clusters::keys::READ_ALL),
    Keys::One(Stroke::Char("r")),
    Place::Clusters,
)];

/// "Pourquoi" (Pods, External Secrets, Services, Ingresses and HTTPRoutes: the other generic
/// lists have no chain; the Why of an Application or a Certificate is in its detail, `w` there).
const WHY: [Shortcut; 2] = [
    line(
        Label::Text(text::SHORTCUTS_SHOW_CHAIN),
        Keys::One(Stroke::Char("w")),
        Place::WhyList,
    ),
    // `y` works with the focus in a chain (the Why tab of the drawer), not in the list:
    // the line says so.
    Shortcut {
        label: Label::Text(text::SHORTCUTS_COPY_CHAIN),
        keys: Keys::One(Stroke::Char("y")),
        protected: false,
        tag: Some(text::SHORTCUTS_IN_CHAIN),
        place: Place::Chain,
    },
];

/// "Objet": one line per tab, each with its own key (Why tagged "quand il échoue": the
/// tab shows only then); the chain of the object, the way back, the shell, the
/// port-forward, the edit and the delete.
const OBJECT: [Shortcut; 15] = [
    line(
        Label::Tab(DetailTab::Overview),
        Keys::One(Stroke::Char("d")),
        Place::Object,
    ),
    Shortcut {
        label: Label::Tab(DetailTab::Why),
        keys: Keys::One(Stroke::Char("w")),
        protected: false,
        tag: Some(text::SHORTCUTS_WHEN_FAILING),
        place: Place::Object,
    },
    Shortcut {
        label: Label::Tab(DetailTab::Scans),
        keys: Keys::One(Stroke::Char("c")),
        protected: false,
        tag: Some(kd_catalog::scans::keys::SHORTCUT_WHERE),
        place: Place::Object,
    },
    line(
        Label::Tab(DetailTab::Events),
        Keys::One(Stroke::Char("e")),
        Place::Object,
    ),
    line(
        Label::Tab(DetailTab::Logs),
        Keys::One(Stroke::Char("l")),
        Place::Object,
    ),
    line(
        Label::Tab(DetailTab::Files),
        Keys::One(Stroke::Char("f")),
        Place::Object,
    ),
    line(
        Label::Tab(DetailTab::Yaml),
        Keys::One(Stroke::Char("v")),
        Place::Object,
    ),
    line(
        Label::Text(text::SHORTCUTS_TABS),
        Keys::Each(&[Stroke::Left, Stroke::Right]),
        Place::Object,
    ),
    line(
        Label::Text(room::KEYS_TABLE),
        Keys::One(Stroke::Char("t")),
        Place::Object,
    ),
    // `y` copies the chain of a Pod or an ExternalSecret from every tab (the chain the
    // app holds, or the Why tab once it is there).
    line(
        Label::Text(text::SHORTCUTS_COPY_CHAIN),
        Keys::One(Stroke::Char("y")),
        Place::Object,
    ),
    // ⌘[: the place before (the object a link of the drawer left, the screen before).
    line(
        Label::Text(text::SHORTCUTS_BACK),
        Keys::One(Stroke::Command("[")),
        Place::Object,
    ),
    Shortcut {
        label: Label::Text(text::EXEC_ACTION),
        keys: Keys::One(Stroke::Char("s")),
        protected: true,
        tag: None,
        place: Place::Object,
    },
    // ⇧F only asks: its dialog starts a local forward that changes nothing in the
    // cluster; not one of the protected actions (the sheet's lock means their
    // confirmation popup).
    Shortcut {
        label: Label::Text(text::PORT_FORWARD_ACTION),
        keys: Keys::One(Stroke::Shift("f")),
        protected: false,
        tag: None,
        place: Place::Object,
    },
    // ⌘E opens the editor of the YAML tab: its "Vérifier…" asks the host, whose
    // confirmation popup sends the change.
    Shortcut {
        label: Label::Text(text::EDIT_ACTION),
        keys: Keys::One(Stroke::Command("e")),
        protected: true,
        tag: None,
        place: Place::Object,
    },
    // ⌘⌫ only asks: the confirmation popup opens, "Annuler" focused.
    Shortcut {
        label: Label::Text(text::DELETE_ACTION),
        keys: Keys::One(Stroke::CommandBackspace),
        protected: true,
        tag: None,
        place: Place::Object,
    },
];

/// "Logs".
const LOGS: [Shortcut; 3] = [
    line(
        Label::Text(text::SHORTCUTS_SEARCH_LOGS),
        Keys::Each(&[Stroke::Char("/"), Stroke::Char("n"), Stroke::Char("N")]),
        Place::Logs,
    ),
    line(
        Label::Text(text::SHORTCUTS_FOLLOW),
        Keys::One(Stroke::End),
        Place::Logs,
    ),
    line(
        Label::Text(kd_catalog::detail::keys::SHORTCUTS_ERRORS_ONLY),
        Keys::One(Stroke::Shift("e")),
        Place::Logs,
    ),
];

/// "Files".
const FILES: [Shortcut; 5] = [
    line(
        Label::Text(files::KEYS_OPEN),
        Keys::One(Stroke::Enter),
        Place::Files,
    ),
    line(
        Label::Text(files::PARENT),
        Keys::One(Stroke::Backspace),
        Place::Files,
    ),
    line(
        Label::Text(files::TYPE_PATH),
        Keys::One(Stroke::Char("/")),
        Place::Files,
    ),
    line(
        Label::Text(files::AGAIN),
        Keys::One(Stroke::Char("r")),
        Place::Files,
    ),
    line(
        Label::Text(files::KEYS_GET),
        Keys::One(Stroke::Command("s")),
        Place::Files,
    ),
];

/// "Application Argo CD": its two tabs, and what their rows do.
const APPLICATION: [Shortcut; 5] = [
    line(
        Label::Tab(DetailTab::Resources),
        Keys::One(Stroke::Char("r")),
        Place::Application,
    ),
    line(
        Label::Text(application::WATCH),
        Keys::One(Stroke::Char("2")),
        Place::Resources,
    ),
    line(
        Label::Text(text::SHORTCUTS_FILTER),
        Keys::One(Stroke::Char("/")),
        Place::Resources,
    ),
    line(
        Label::Tab(DetailTab::History),
        Keys::One(Stroke::Char("h")),
        Place::Application,
    ),
    // Enter only asks: the confirmation popup opens, "Annuler" focused.
    Shortcut {
        label: Label::Text(kd_catalog::rollout::keys::TO_VERSION),
        keys: Keys::One(Stroke::Enter),
        protected: true,
        tag: None,
        place: Place::History,
    },
];

/// The keys of the Overview (O6), in the order one meets them.
const OVERVIEW: [Shortcut; 8] = [
    line(
        Label::Text(room::KEYS_ISSUE),
        Keys::One(Stroke::Char("w")),
        Place::Overview,
    ),
    line(
        Label::Text(kd_catalog::overview::keys::RANGE_LABEL),
        Keys::Span(&[Stroke::Char("1"), Stroke::Char("2"), Stroke::Char("3")]),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_STOPS),
        Keys::Or(
            &[Stroke::Char("j"), Stroke::Char("k")],
            &[Stroke::Up, Stroke::Down],
        ),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_MARKS),
        Keys::Or(
            &[Stroke::Char("h"), Stroke::Char("l")],
            &[Stroke::Left, Stroke::Right],
        ),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_PIN),
        Keys::One(Stroke::Char(" ")),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_OPEN),
        Keys::One(Stroke::Enter),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_TABLE),
        Keys::One(Stroke::Char("T")),
        Place::Overview,
    ),
    line(
        Label::Text(room::KEYS_RELEASE),
        Keys::One(Stroke::Escape),
        Place::Overview,
    ),
];

/// The three columns of the sheet: "Partout", "Vue d'ensemble", "Dimensionnement" and "Qui peut
/// parler à qui"; "Listes",
/// "Pourquoi", "Problèmes", "Ce qui a changé", "Droits d'accès" and "Avant une mise à jour";
/// "Objet", "Logs", "Fichiers" and "Application Argo CD".
pub const COLUMNS: [&[Group]; 3] = [
    &[
        Group {
            title: Label::Text(text::SHORTCUTS_ANYWHERE),
            hint: None,
            shortcuts: &ANYWHERE,
        },
        Group {
            title: Label::Text(kd_catalog::overview::keys::TITLE),
            hint: None,
            shortcuts: &OVERVIEW,
        },
        Group {
            title: Label::Text(kd_catalog::sizing::keys::TITLE),
            hint: None,
            shortcuts: &SIZING,
        },
        Group {
            title: Label::Text(kd_catalog::talk::keys::TITLE),
            hint: None,
            shortcuts: &TALK,
        },
    ],
    &[
        Group {
            title: Label::Text(text::SHORTCUTS_LISTS),
            hint: None,
            shortcuts: &LISTS,
        },
        Group {
            title: Label::Text(text::SHORTCUTS_WHY),
            hint: Some(text::SHORTCUTS_WHY_WHERE),
            shortcuts: &WHY,
        },
        Group {
            title: Label::Text(kd_catalog::issues::keys::TITLE),
            hint: None,
            shortcuts: &ISSUES,
        },
        Group {
            title: Label::Text(kd_catalog::changes::keys::TITLE),
            hint: None,
            shortcuts: &CHANGES,
        },
        Group {
            title: Label::Text(kd_catalog::rights::keys::TITLE),
            hint: None,
            shortcuts: &RIGHTS,
        },
        Group {
            title: Label::Text(kd_catalog::upgrade::keys::TITLE),
            hint: None,
            shortcuts: &UPGRADE,
        },
        Group {
            title: Label::Text(kd_catalog::compare::keys::TITLE),
            hint: None,
            shortcuts: &COMPARE,
        },
        Group {
            title: Label::Text(kd_catalog::clusters::keys::TITLE),
            hint: None,
            shortcuts: &CLUSTERS,
        },
    ],
    &[
        Group {
            title: Label::Text(text::SHORTCUTS_OBJECT),
            hint: None,
            shortcuts: &OBJECT,
        },
        Group {
            title: Label::Tab(DetailTab::Logs),
            hint: None,
            shortcuts: &LOGS,
        },
        Group {
            title: Label::Tab(DetailTab::Files),
            hint: None,
            shortcuts: &FILES,
        },
        Group {
            title: Label::Text(application::SHORTCUTS),
            hint: None,
            shortcuts: &APPLICATION,
        },
        Group {
            title: Label::Text(kd_catalog::scans::keys::TITLE),
            hint: None,
            shortcuts: &SCANS,
        },
        Group {
            title: Label::Text(kd_catalog::compliance::keys::TITLE),
            hint: None,
            shortcuts: &COMPLIANCE,
        },
    ],
];

/// Every line of the sheet, column by column.
pub fn all() -> impl Iterator<Item = &'static Shortcut> {
    COLUMNS
        .iter()
        .flat_map(|groups| groups.iter())
        .flat_map(|group| group.shortcuts.iter())
}

/// Opens the sheet (`?`): it takes the focus; the focus goes back where it is now when
/// it closes.
pub fn open_sheet(ui: &mut UiState) -> Vec<Effect> {
    ui.palette.return_focus = crate::palette::focus_target(ui);
    show_sheet(ui)
}

/// Shows the sheet and gives it the focus, keeping where the focus goes back
/// (`ui.palette.return_focus`): from the palette, where it was before the palette
/// opened ([`crate::palette::open_sheet_from_palette`]).
pub fn show_sheet(ui: &mut UiState) -> Vec<Effect> {
    ui.shortcuts_open = true;
    vec![Effect::Focus(FocusTarget::Sheet)]
}

/// Closes the sheet; the focus goes back where it was (the filter of the list and the
/// search of the logs take it again).
pub fn close_sheet(ui: &mut UiState) -> Vec<Effect> {
    ui.shortcuts_open = false;
    crate::palette::return_focus(ui)
}

/// The keys while the sheet is open: Escape or `?` closes it; it keeps every other key
/// but the command shortcuts of the system.
pub fn sheet_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    if input.is(&KeyName::Escape) || input.is_char("?") {
        return KeyOutcome::handled(close_sheet(ui));
    }
    if input.command {
        return KeyOutcome::ignored();
    }
    KeyOutcome::handled(Vec::new())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use kd_api::view::{ListView, TableId};
    use kd_api::{Kind, ObjectKey};

    use super::*;
    use crate::chain::ChainFocus;
    use crate::keys::{KeyContext, KeyOutcome, NavTable, handle_key};
    use crate::state::{ChainUi, Clock, Region};

    /// The list a key is pressed over.
    #[derive(Debug, Clone, Copy)]
    enum List {
        /// The Pods view of screen 2 (a row selected).
        Pods,
        /// An ExternalSecrets view (a row selected).
        ExternalSecrets,
        /// A generic table of this screen's kind (a row selected).
        Kind(Screen),
        /// The issue list of the fixture (the Issues screen).
        Issues,
    }

    /// A generic table with one selected row (the Applications or the Certificates).
    struct OneRow(ObjectKey, kd_api::view::TableChecks);

    impl NavTable for OneRow {
        fn table_id(&self) -> TableId {
            TableId::Resources
        }
        fn row_count(&self) -> usize {
            1
        }
        fn key_at(&self, index: usize) -> Option<ObjectKey> {
            (index == 0).then(|| self.0.clone())
        }
        fn index_of(&self, key: &ObjectKey) -> Option<usize> {
            (key == &self.0).then_some(0)
        }
        fn published_selection(&self) -> Option<&ObjectKey> {
            Some(&self.0)
        }
        fn view_gen(&self) -> u64 {
            1
        }
        fn context_gen(&self) -> u64 {
            1
        }
        fn checks(&self) -> &kd_api::view::TableChecks {
            &self.1
        }
    }

    /// The UI states a line's keys are pressed in: every place the sheet says they
    /// work, with the list under each.
    fn states(place: Place) -> Vec<(UiState, List)> {
        let clock = Clock::Fixed(Instant::now());
        let mut base = UiState {
            clock,
            ..UiState::default()
        };
        // A shell is open, for ⌘5.
        base.shells = crate::shell_panel::tests::one_open();
        let on = |screen: Screen| {
            let mut ui = base.clone();
            ui.show_screen(screen);
            ui
        };
        let table = base.clone();
        let sidebar = UiState {
            focus: Region::Sidebar,
            ..base.clone()
        };
        let detail = |tab| UiState {
            clock,
            shells: base.shells.clone(),
            ..crate::fixture::detail_ui(crate::fixture::detail_pod(), tab)
        };
        // The detail of the selected Pod.
        let pod = crate::fixture::screen_two_pods()
            .selected
            .expect("a selected Pod");
        let mut drawer = base.clone();
        let _ = crate::keys::open_detail(&mut drawer, TableId::Pods, pod, DetailTab::Overview);
        // The ESO view, wide: the Why tab of the detail of the selected ExternalSecret,
        // its chain there.
        let failing = ObjectKey::namespaced(Kind::ExternalSecret, "checkout", "db-creds");
        let mut eso_why = UiState {
            clock,
            ..crate::fixture::detail_ui(failing.clone(), DetailTab::Why)
        };
        eso_why.show_screen(Screen::ExternalSecrets);
        eso_why.window.width = 1600.0;
        eso_why.chain = ChainUi {
            start: Some(failing),
            request_sent: true,
            ..ChainUi::default()
        };
        match place {
            Place::Anywhere => vec![
                (table, List::Pods),
                (sidebar, List::Pods),
                (detail(DetailTab::Overview), List::Pods),
            ],
            Place::List => vec![
                (table, List::Pods),
                (on(Screen::ExternalSecrets), List::ExternalSecrets),
                (on(applications()), List::Kind(applications())),
            ],
            Place::Checked => {
                let mut checked = table;
                press(&mut checked, List::Pods, &[Stroke::Char("x")]);
                assert_eq!(checked.pods.pending_checks.len(), 1);
                vec![(checked, List::Pods)]
            }
            Place::Drawer => vec![(drawer, List::Pods)],
            Place::WhyList => vec![
                (table, List::Pods),
                (on(Screen::ExternalSecrets), List::ExternalSecrets),
                (on(services()), List::Kind(services())),
                (on(ingresses()), List::Kind(ingresses())),
                (on(http_routes()), List::Kind(http_routes())),
                (on(autoscalers()), List::Kind(autoscalers())),
            ],
            Place::Chain => vec![
                (eso_why, List::ExternalSecrets),
                (detail(DetailTab::Why), List::Pods),
            ],
            Place::Object => {
                let mut ui = detail(DetailTab::Overview);
                ui.detail.as_mut().expect("a detail").scanned = true;
                vec![(ui, List::Pods)]
            }
            Place::Logs => vec![(detail(DetailTab::Logs), List::Pods)],
            Place::Files => vec![(
                UiState {
                    clock,
                    ..crate::pod_files::tests::reading("/srv")
                },
                List::Pods,
            )],
            Place::Application => vec![(argo(clock, DetailTab::Overview), List::Pods)],
            Place::Resources => vec![(argo(clock, DetailTab::Resources), List::Pods)],
            Place::History => vec![(argo(clock, DetailTab::History), List::Pods)],
            Place::Issues => vec![(
                UiState {
                    clock,
                    ..crate::fixture::issues_ui()
                },
                List::Issues,
            )],
            Place::Changes => {
                let mut ui = UiState {
                    clock,
                    ..crate::fixture::changes::changes_ui()
                };
                let list = crate::fixture::changes::change_list();
                ui.changes.stops = crate::changes::stops(Some(&list), &ui.changes);
                vec![(ui, List::Pods)]
            }
            Place::Rights => vec![(
                UiState {
                    clock,
                    ..crate::fixture::access::access_ui()
                },
                List::Pods,
            )],
            Place::Sizing => vec![(
                UiState {
                    clock,
                    ..crate::fixture::sizing::sizing_ui()
                },
                List::Pods,
            )],
            Place::Scans => vec![(
                UiState {
                    clock,
                    ..crate::fixture::scans::scans_ui()
                },
                List::Pods,
            )],
            Place::Compliance => vec![(
                UiState {
                    clock,
                    ..crate::fixture::compliance::compliance_ui()
                },
                List::Pods,
            )],
            Place::Talk => vec![(
                UiState {
                    clock,
                    ..crate::fixture::talk::talk_ui()
                },
                List::Pods,
            )],
            Place::Upgrade => {
                let mut ui = UiState {
                    clock,
                    ..crate::fixture::upgrade::upgrade_ui()
                };
                ui.upgrade.shown = Some(crate::fixture::upgrade::shown(&ui.upgrade));
                vec![(ui, List::Pods)]
            }
            Place::Compare => {
                let mut ui = UiState {
                    clock,
                    ..crate::fixture::compare::compare_ui()
                };
                ui.compare.shown = Some(crate::fixture::compare::shown(&ui.compare));
                vec![(ui, List::Pods)]
            }
            Place::Clusters => {
                let mut ui = UiState {
                    clock,
                    ..crate::fixture::clusters::clusters_ui()
                };
                ui.clusters.noted = crate::fixture::clusters::noted(&ui.clusters);
                vec![(ui, List::Pods)]
            }
            Place::Overview => vec![(overview(clock), List::Pods)],
        }
    }

    /// The detail of an Application on `tab`, with the rows the tab draws.
    fn argo(clock: Clock, tab: DetailTab) -> UiState {
        let mut ui = UiState {
            clock,
            ..crate::fixture::detail_ui(crate::fixture::argo_app("shop"), tab)
        };
        if tab == DetailTab::History {
            let argo = &mut ui.detail.as_mut().expect("a detail").argo;
            argo.drawn = crate::argo_tabs::Drawn::Versions(vec![(12, None)]);
        }
        ui
    }

    /// The Overview with the mark on a namespace, which can be pinned and opened.
    fn overview(clock: Clock) -> UiState {
        use crate::overview::marks::Mark;
        use crate::overview::{Board, Entry, Shelf, Stop, Target};

        let entry = |name: &str| Entry {
            mark: Mark {
                namespace: Some(name.into()),
                ..Mark::default()
            },
            target: Some(Target::PodsIn(name.to_string())),
            say: String::new(),
        };
        let mut ui = UiState {
            clock,
            ..UiState::default()
        };
        ui.show_screen(Screen::Overview);
        ui.overview.cursor = Some(Stop::Namespaces);
        ui.overview.mark = Some(0);
        ui.overview.board = Board {
            stops: vec![Shelf {
                stop: Stop::Namespaces,
                entries: vec![entry("checkout"), entry("batch")],
                start: 0,
            }],
            issue: Some(crate::overview::Target::Issue(
                kd_api::issues::IssueId("main".to_string()),
                None,
            )),
        };
        ui
    }

    /// Presses `sequence` in `ui` over `list`, through the reducer of the window.
    fn press(ui: &mut UiState, list: List, sequence: &[Stroke]) -> Vec<KeyOutcome> {
        let pods = crate::fixture::screen_two_pods();
        let mut eso = crate::fixture::screen_two_external_secrets();
        eso.selected = Some(ObjectKey::namespaced(
            Kind::ExternalSecret,
            "checkout",
            "db-creds",
        ));
        let kind = |screen: Screen| {
            let id = screen.kind().expect("a kind screen");
            OneRow(
                ObjectKey::namespaced(Kind::Resource(id), "argocd", "web"),
                Default::default(),
            )
        };
        let generic;
        let view: &dyn NavTable = match list {
            List::Pods | List::Issues => &pods,
            List::ExternalSecrets => &eso,
            List::Kind(screen) => {
                generic = kind(screen);
                &generic
            }
        };
        let issues = crate::fixture::issue_list();
        let issues = matches!(list, List::Issues).then_some(&issues);
        let chain_focus = [ChainFocus::Node(0)];
        let kind_views = kind_views_of(list);
        sequence
            .iter()
            .map(|stroke| {
                handle_key(
                    ui,
                    &stroke.input(),
                    &KeyContext {
                        table: view,
                        picker: &[],
                        picker_files: &[],
                        chain_focus: &chain_focus,
                        chain_objects: &[],
                        chain_shown: true,
                        chain_steps: &[],
                        logs: Default::default(),
                        known_chain: false,
                        exec_block: None,
                        edit_block: None,
                        dialog_open: false,
                        current_context: None,
                        palette: &[],
                        kind_views: &kind_views,
                        issues,
                        namespace_token: false,
                        kinds: &Default::default(),
                    },
                )
            })
            .collect()
    }

    /// The screen of the Applications of Argo CD (their generic table).
    fn applications() -> Screen {
        Screen::Kind(kd_api::resources::argo::applications())
    }

    fn services() -> Screen {
        Screen::Kind(kd_api::reach::services())
    }

    fn ingresses() -> Screen {
        Screen::Kind(kd_api::reach::ingresses())
    }

    fn http_routes() -> Screen {
        Screen::Kind(kd_api::reach::http_routes())
    }

    fn autoscalers() -> Screen {
        Screen::Kind(kd_api::scaling::autoscalers())
    }

    /// The views the core announces for the generic table of `list` (as kd-core's
    /// hooks give them): the Applications and the Certificates have theirs.
    fn kind_views_of(list: List) -> Vec<ListView> {
        let certificates = Screen::Kind(kd_api::resources::cert_manager::certificates());
        match list {
            List::Kind(screen) if screen == applications() => vec![
                ListView::Degraded,
                ListView::OutOfSync,
                ListView::Progressing,
            ],
            List::Kind(screen) if screen == certificates => {
                vec![ListView::NotReady, ListView::Expiring]
            }
            _ => Vec::new(),
        }
    }

    /// `1` to `4` show the n-th saved view of the list where the sheet says they work
    /// (the Pods, External Secrets and Applications lists, and from the sidebar): the view of
    /// the list changes; a list with fewer views takes the key and keeps its view.
    #[test]
    fn the_saved_view_keys_switch_the_view_of_the_list() {
        let mut places = states(Place::List);
        let mut sidebar = states(Place::List).remove(0);
        sidebar.0.focus = Region::Sidebar;
        places.push(sidebar);
        let mut switched = 0;
        for (ui, list) in places {
            let views = crate::lists::views(ui.screen, &kind_views_of(list));
            for (index, digit) in ["1", "2", "3", "4"].into_iter().enumerate() {
                // From "All", then each digit in turn.
                let mut ui = ui.clone();
                let table = ui.active_table();
                ui.table_mut(table).view = ListView::All;
                let outcome = press(&mut ui, list, &[Stroke::Char(digit)]);
                assert!(outcome[0].handled, "{digit} over {list:?}");
                match views.get(index) {
                    Some(view) => {
                        assert_eq!(ui.table(table).view, *view, "{digit} over {list:?}");
                        switched += 1;
                    }
                    None => assert_eq!(
                        ui.table(table).view,
                        ListView::All,
                        "{digit} over {list:?}: the list has fewer views"
                    ),
                }
            }
        }
        // Pods 4, ESO 3, Applications 4, and the Pods list from the sidebar 4.
        assert_eq!(switched, 15);
    }

    /// The sheet never lists a dead key: every key of every line is handled by the
    /// reducer in every place the line says it works.
    #[test]
    fn every_key_the_sheet_lists_is_handled_where_it_says_it_works() {
        let mut checked = 0;
        for shortcut in all() {
            for sequence in shortcut.keys.sequences() {
                for (mut ui, list) in states(shortcut.place) {
                    let outcomes = press(&mut ui, list, &sequence);
                    for (stroke, outcome) in sequence.iter().zip(&outcomes) {
                        assert!(
                            outcome.handled,
                            "{:?}: {stroke:?} is not handled in {:?} over {list:?}",
                            shortcut.label, shortcut.place
                        );
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 50, "{checked}");
    }

    /// The keys of the "Pourquoi" group do what they say in each of their places: `w`
    /// opens the drawer of the row on its Why tab, `y` copies the chain the focus is in;
    /// the sheet tags `y` with that place.
    #[test]
    fn the_why_keys_do_what_the_sheet_says_in_each_place() {
        for (mut ui, list) in states(Place::WhyList) {
            let screen = ui.screen;
            press(&mut ui, list, &[Stroke::Char("w")]);
            assert_eq!(
                ui.detail.as_ref().map(|detail| detail.tab),
                Some(DetailTab::Why),
                "w on {screen:?}: nothing shown"
            );
        }
        for (mut ui, list) in states(Place::Chain) {
            let outcomes = press(&mut ui, list, &[Stroke::Char("y")]);
            assert_eq!(
                outcomes[0].effects,
                vec![Effect::CopyChain(crate::chain::CopyFormat::Markdown)],
                "y over {list:?}"
            );
        }
        // In the list, y does nothing (the line is tagged "une fois affichée"); a generic
        // list has no chain.
        let copy = all()
            .find(|shortcut| {
                shortcut.keys == Keys::One(Stroke::Char("y")) && shortcut.place == Place::Chain
            })
            .expect("the y line of the Why group");
        assert_eq!(copy.tag, Some(text::SHORTCUTS_IN_CHAIN));
        let mut ui = UiState::default();
        assert!(!press(&mut ui, List::Pods, &[Stroke::Char("y")])[0].handled);
        let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
        let mut ui = UiState::default();
        ui.show_screen(Screen::Kind(deployments));
        let outcome = &press(
            &mut ui,
            List::Kind(Screen::Kind(deployments)),
            &[Stroke::Char("w")],
        )[0];
        assert!(ui.detail.is_none(), "{outcome:?}");
    }

    /// `c` (the column chooser) is in the sheet once for the lists, copies the YAML on the
    /// right-sizing page and shows the scans of a detail; `G` then `I` (the Issues screen) is, in the "Anywhere" group, and ⌘0
    /// in the Issues group; the
    /// saved views (`1` to `4`) are, on one line, the tabs of Issues (`1` to `3`) on
    /// another; `⇧E` (errors only) is in the Logs group.
    #[test]
    fn the_sheet_lists_the_column_chooser_and_both_keys_of_issues() {
        let columns: Vec<&Shortcut> = all()
            .filter(|shortcut| shortcut.keys == Keys::One(Stroke::Char("c")))
            .filter(|shortcut| !matches!(shortcut.place, Place::Sizing | Place::Object))
            .collect();
        assert_eq!(columns.len(), 1);
        assert_eq!(
            columns[0].label,
            Label::Text(kd_catalog::lists::keys::SHORTCUTS_COLUMNS)
        );
        assert_eq!(columns[0].place, Place::List);
        // `c` opens the chooser of the list (the test of every line says it is handled).
        let mut ui = UiState::default();
        press(&mut ui, List::Pods, &[Stroke::Char("c")]);
        assert!(ui.columns.menu.is_some());
        let issues: Vec<&Shortcut> = all()
            .filter(|shortcut| shortcut.label == Label::GoTo(Screen::Issues))
            .collect();
        let keys: Vec<Keys> = issues.iter().map(|shortcut| shortcut.keys).collect();
        assert_eq!(
            keys,
            [
                Keys::Then(Stroke::Char("g"), Stroke::Char("i")),
                Keys::One(Stroke::CommandDigit(0)),
            ]
        );
        let mut ui = UiState::default();
        press(&mut ui, List::Pods, &[Stroke::Char("g"), Stroke::Char("i")]);
        assert_eq!(
            ui.screen,
            Screen::Issues,
            "G then I shows the Issues screen"
        );
        let errors_only: Vec<&Shortcut> = all()
            .filter(|shortcut| shortcut.keys == Keys::One(Stroke::Shift("e")))
            .collect();
        assert_eq!(errors_only.len(), 1);
        assert_eq!(errors_only[0].place, Place::Logs);
        let views: Vec<&Shortcut> = all()
            .filter(|shortcut| {
                shortcut
                    .keys
                    .sequences()
                    .iter()
                    .any(|sequence| sequence == &[Stroke::Char("1")])
            })
            .collect();
        let labels: Vec<Label> = views.iter().map(|shortcut| shortcut.label).collect();
        assert_eq!(
            labels,
            [
                Label::Text(kd_catalog::overview::keys::RANGE_LABEL),
                Label::Text(kd_catalog::sizing::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::talk::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::lists::keys::SHORTCUTS_VIEWS),
                Label::Text(kd_catalog::issues::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::changes::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::rights::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::upgrade::keys::SHORTCUT_TABS),
                Label::Text(kd_catalog::compare::keys::SHORTCUT_SIDES),
            ]
        );
        assert_eq!(COLUMNS.len(), 3);
        assert!(all().any(|shortcut| shortcut.protected));
    }

    /// The keys of the "Object" and "Logs" groups do what they say on a Pod detail:
    /// each tab key shows its tab (Why only while the Pod fails), `y` copies the chain
    /// (the Why tab asks for it when the app does not hold it yet; on a Pod that does
    /// not fail it is asked for on the tab shown), ⌘[ goes back, `⇧E` shows the errors
    /// only.
    #[test]
    fn the_object_and_logs_keys_do_what_the_sheet_says() {
        for (tab, letter) in [
            (DetailTab::Overview, "d"),
            (DetailTab::Why, "w"),
            (DetailTab::Scans, "c"),
            (DetailTab::Events, "e"),
            (DetailTab::Logs, "l"),
            (DetailTab::Files, "f"),
            (DetailTab::Yaml, "v"),
        ] {
            let (mut ui, list) = states(Place::Object).remove(0);
            if tab == DetailTab::Overview {
                ui.detail.as_mut().expect("a detail").tab = DetailTab::Events;
            }
            press(&mut ui, list, &[Stroke::Char(letter)]);
            assert_eq!(
                ui.detail.as_ref().map(|detail| detail.tab),
                Some(tab),
                "{letter}"
            );
        }
        let (mut ui, list) = states(Place::Object).remove(0);
        let outcome = &press(&mut ui, list, &[Stroke::Char("y")])[0];
        assert!(outcome.handled);
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Why)
        );
        assert_eq!(ui.chain_copy_pending, Some(crate::fixture::detail_pod()));
        // A Pod that does not fail has no Why tab: `w` does nothing there, and `y` asks
        // for its chain on the tab shown (copied once it is there).
        let (mut ui, list) = states(Place::Object).remove(0);
        ui.detail.as_mut().expect("a detail").failing = false;
        assert!(!press(&mut ui, list, &[Stroke::Char("w")])[0].handled);
        let outcome = &press(&mut ui, list, &[Stroke::Char("y")])[0];
        assert!(outcome.effects.contains(&Effect::Send {
            table: kd_api::view::TableId::Pods,
            command: kd_api::Command::RequestChain {
                start: crate::fixture::detail_pod()
            },
        }));
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Overview)
        );
        assert_eq!(ui.chain_copy_pending, Some(crate::fixture::detail_pod()));
        let (mut ui, list) = states(Place::Object).remove(0);
        ui.history.push(crate::state::Place {
            screen: Screen::Pods,
            detail: None,
            access: None,
            talk: None,
        });
        press(&mut ui, list, &[Stroke::Command("[")]);
        assert!(ui.detail.is_none(), "⌘[ goes back to the list");
        let (mut ui, list) = states(Place::Logs).remove(0);
        press(&mut ui, list, &[Stroke::Shift("e")]);
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.logs.level),
            Some(crate::logs::LevelFilter::Error)
        );
    }

    /// The two tabs of an Application open on their letters, `2` keeps the resources to look
    /// at, and Enter on a version asks for its popup.
    #[test]
    fn the_application_keys_do_what_the_sheet_says() {
        let detail = |ui: &UiState| ui.detail.clone().expect("a detail");
        for (letter, tab) in [("r", DetailTab::Resources), ("h", DetailTab::History)] {
            let (mut ui, list) = states(Place::Application).remove(0);
            press(&mut ui, list, &[Stroke::Char(letter)]);
            assert_eq!(detail(&ui).tab, tab);
        }
        let (mut ui, list) = states(Place::Resources).remove(0);
        press(&mut ui, list, &[Stroke::Char("2")]);
        assert!(detail(&ui).argo.watch);
        let (mut ui, list) = states(Place::Resources).remove(0);
        press(&mut ui, list, &[Stroke::Char("/")]);
        assert!(detail(&ui).argo.filter_focused);
        let (mut ui, list) = states(Place::History).remove(0);
        let outcome = &press(&mut ui, list, &[Stroke::Enter])[0];
        assert!(matches!(
            outcome.effects.as_slice(),
            [Effect::Send {
                command: kd_api::Command::RequestProtectedAction { .. },
                ..
            }]
        ));
    }

    /// The Issues group does what it says on the Issues screen (`2` shows Watching, ←
    /// folds the group of the row, ⌘0 comes back from another screen), and the lines
    /// tagged "not on Issues" are indeed not handled there.
    #[test]
    fn the_issues_keys_do_what_the_sheet_says() {
        let (mut ui, list) = states(Place::Issues).remove(0);
        press(&mut ui, list, &[Stroke::Char("2")]);
        assert_eq!(ui.issues.tab, crate::issues::IssueTab::Watching);
        let (mut ui, list) = states(Place::Issues).remove(0);
        press(&mut ui, list, &[Stroke::Left]);
        assert!(
            ui.issues
                .folded
                .contains(&crate::issues::IssueGroup::Critical)
        );
        let (mut ui, list) = states(Place::Anywhere).remove(0);
        press(&mut ui, list, &[Stroke::CommandDigit(0)]);
        assert_eq!(ui.screen, Screen::Issues);
        let tagged: Vec<&Shortcut> = all()
            .filter(|shortcut| {
                shortcut.tag == Some(kd_catalog::issues::keys::SHORTCUT_NOT_ON_ISSUES)
            })
            .collect();
        assert_eq!(tagged.len(), 1);
        for shortcut in tagged {
            for sequence in shortcut.keys.sequences() {
                let (mut ui, list) = states(Place::Issues).remove(0);
                let before = ui.clone();
                let outcomes = press(&mut ui, list, &sequence);
                assert!(
                    !outcomes[0].handled && ui == before,
                    "{:?} does something on Issues",
                    shortcut.label
                );
            }
        }
    }

    #[test]
    fn escape_or_question_mark_closes_the_sheet_and_it_keeps_the_other_keys() {
        let mut ui = UiState::default();
        let effects = open_sheet(&mut ui);
        assert!(ui.shortcuts_open);
        assert_eq!(effects, vec![Effect::Focus(FocusTarget::Sheet)]);
        assert!(sheet_key(&mut ui, &KeyInput::char("j")).handled);
        assert!(ui.shortcuts_open, "j does nothing under the sheet");
        let quit = KeyInput {
            command: true,
            ..KeyInput::char("q")
        };
        assert!(!sheet_key(&mut ui, &quit).handled, "⌘Q goes on");
        let outcome = sheet_key(&mut ui, &KeyInput::char("?"));
        assert!(outcome.handled && !ui.shortcuts_open);
        assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
        open_sheet(&mut ui);
        assert!(sheet_key(&mut ui, &KeyInput::plain(KeyName::Escape)).handled);
        assert!(!ui.shortcuts_open);
    }
}
