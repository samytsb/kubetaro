//! The shortcuts sheet (`?`), without drawing: the one table of the keys it lists, and
//! its own keys.
//!
//! [`COLUMNS`] is the single source of the sheet: the sheet is drawn from it
//! ([`crate::ui::shortcuts`]), and a test presses every key it lists, through
//! [`crate::keys::handle_key`], in the place the sheet says it works ([`Place`]): a
//! key the reducer does not handle there cannot be listed. Keys that come with later
//! steps (the columns of a generic table) are not in it.
//!
//! The sheet keeps every key while it is open: Escape or `?` closes it and the focus
//! goes back where it was; the command shortcuts of the system (⌘Q, ⌘C) go on.

use kd_api::detail::DetailTab;
use kd_catalog::keys as text;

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
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// End.
    End,
    /// Escape (`esc`).
    Escape,
    /// The command key and Backspace (`⌘ ⌫`): Ctrl outside macOS.
    CommandBackspace,
}

impl Stroke {
    /// The keycaps of this press, in order. Key names are symbols, never translated.
    pub fn caps(self) -> Vec<String> {
        let upper = |text: &str| text.to_uppercase();
        match self {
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
            Stroke::Left => vec!["←".to_string()],
            Stroke::Right => vec!["→".to_string()],
            Stroke::End => vec!["End".to_string()],
            Stroke::Escape => vec!["esc".to_string()],
            Stroke::CommandBackspace => vec!["⌘".to_string(), "⌫".to_string()],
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
            Stroke::Left => named(KeyName::ArrowLeft, false),
            Stroke::Right => named(KeyName::ArrowRight, false),
            Stroke::End => named(KeyName::End, false),
            Stroke::Escape => named(KeyName::Escape, false),
            Stroke::CommandBackspace => KeyInput {
                command: true,
                ..named(KeyName::Backspace, false)
            },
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
    /// A list with the peek open on its selected row (the focus on the row or in the
    /// peek).
    Peek,
    /// A list of the "Pourquoi" group (Pods, External Secrets, Argo CD, cert-manager)
    /// with a selected row.
    WhyList,
    /// In a chain: the chain panel (of a Pod, of an ExternalSecret) or the Why
    /// tab of a detail.
    Chain,
    /// The detail of a Pod.
    Object,
    /// The Logs tab of the detail of a Pod.
    Logs,
    /// The list of the Issues screen, an issue highlighted.
    Issues,
}

/// One line of the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    /// What it does.
    pub label: Label,
    /// Its keys.
    pub keys: Keys,
    /// A protected action (exec and delete: it always asks for a confirmation in a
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
const ANYWHERE: [Shortcut; 11] = [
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
        Label::GoTo(Screen::Issues),
        Keys::Then(Stroke::Char("g"), Stroke::Char("i")),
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
        Label::Text(text::SHORTCUTS_SHEET),
        Keys::One(Stroke::Char("?")),
        Place::Anywhere,
    ),
];

/// "Listes".
const LISTS: [Shortcut; 6] = [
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
        Label::Text(kd_catalog::lists::keys::SHORTCUTS_CLOSE_PEEK),
        Keys::One(Stroke::Escape),
        Place::Peek,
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
    // The Issues screen has no filter and no sort: the lines say so.
    Shortcut {
        label: Label::Text(text::SHORTCUTS_FILTER),
        keys: Keys::One(Stroke::Char("/")),
        protected: false,
        tag: Some(kd_catalog::issues::keys::SHORTCUT_NOT_ON_ISSUES),
        place: Place::List,
    },
    Shortcut {
        label: Label::Text(text::SHORTCUTS_RESORT),
        keys: Keys::One(Stroke::Shift("r")),
        protected: false,
        tag: Some(kd_catalog::issues::keys::SHORTCUT_NOT_ON_ISSUES),
        place: Place::List,
    },
];

/// "Issues": the start screen, its tabs and its groups (j/k, Enter, `w` and `y` work
/// there as in the lists and the "Why?").
const ISSUES: [Shortcut; 3] = [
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
];

/// "Pourquoi" (Pods, External Secrets, Argo CD and cert-manager: the generic lists
/// have no chain).
const WHY: [Shortcut; 2] = [
    line(
        Label::Text(text::SHORTCUTS_SHOW_CHAIN),
        Keys::One(Stroke::Char("w")),
        Place::WhyList,
    ),
    // `y` works with the focus in a chain (the chain view of the peek, the Why tab), not
    // in the list: the line says so.
    Shortcut {
        label: Label::Text(text::SHORTCUTS_COPY_CHAIN),
        keys: Keys::One(Stroke::Char("y")),
        protected: false,
        tag: Some(text::SHORTCUTS_IN_CHAIN),
        place: Place::Chain,
    },
];

/// "Objet": one line per tab, each with its own key; the chain of the object, the way
/// back, the shell, the port-forward and the delete.
const OBJECT: [Shortcut; 11] = [
    line(
        Label::Tab(DetailTab::Overview),
        Keys::One(Stroke::Char("d")),
        Place::Object,
    ),
    line(
        Label::Tab(DetailTab::Why),
        Keys::One(Stroke::Char("w")),
        Place::Object,
    ),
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
        Label::Tab(DetailTab::Yaml),
        Keys::One(Stroke::Char("v")),
        Place::Object,
    ),
    line(
        Label::Text(text::SHORTCUTS_TABS),
        Keys::Each(&[Stroke::Left, Stroke::Right]),
        Place::Object,
    ),
    // `y` copies the chain of a Pod or an ExternalSecret from every tab (the chain the
    // app holds, or the Why tab once it is there).
    line(
        Label::Text(text::SHORTCUTS_COPY_CHAIN),
        Keys::One(Stroke::Char("y")),
        Place::Object,
    ),
    // ⌘[ (the ← of the breadcrumb): the place before, the list row at the end.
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

/// The three columns of the sheet: "Partout"; "Listes", "Pourquoi" and "Problèmes";
/// "Objet" and "Logs".
pub const COLUMNS: [&[Group]; 3] = [
    &[Group {
        title: Label::Text(text::SHORTCUTS_ANYWHERE),
        hint: None,
        shortcuts: &ANYWHERE,
    }],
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
    struct OneRow(ObjectKey);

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
    }

    /// The UI states a line's keys are pressed in: every place the sheet says they
    /// work, with the list under each.
    fn states(place: Place) -> Vec<(UiState, List)> {
        let clock = Clock::Fixed(Instant::now());
        let base = UiState {
            clock,
            ..UiState::default()
        };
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
            ..crate::fixture::detail_ui(crate::fixture::detail_pod(), tab)
        };
        let pod_chain = ChainUi {
            open: true,
            start: Some(crate::fixture::detail_pod()),
            request_sent: true,
            ..ChainUi::default()
        };
        // The chain view of the peek of a Pod, focused.
        let mut chain = UiState {
            focus: Region::Chain,
            chain: pod_chain,
            ..base.clone()
        };
        chain.peek.open = true;
        // The peek of the selected Pod, the focus on its row or in it.
        let mut peek = base.clone();
        peek.peek.open = true;
        let mut peek_focused = peek.clone();
        peek_focused.focus = Region::Chain;
        // The ESO view, wide: the docked chain of the selected ExternalSecret, focused.
        let mut eso_docked = on(Screen::ExternalSecrets);
        eso_docked.window.width = 1600.0;
        eso_docked.focus = Region::Chain;
        eso_docked.peek.open = true;
        eso_docked.chain = ChainUi {
            open: true,
            start: Some(ObjectKey::namespaced(
                Kind::ExternalSecret,
                "checkout",
                "db-creds",
            )),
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
                (on(Screen::Argo), List::Kind(Screen::Argo)),
            ],
            Place::Peek => vec![(peek, List::Pods), (peek_focused, List::Pods)],
            Place::WhyList => vec![
                (table, List::Pods),
                (on(Screen::ExternalSecrets), List::ExternalSecrets),
                (on(Screen::Argo), List::Kind(Screen::Argo)),
                (on(Screen::CertManager), List::Kind(Screen::CertManager)),
            ],
            Place::Chain => vec![
                (chain, List::Pods),
                (eso_docked, List::ExternalSecrets),
                (detail(DetailTab::Why), List::Pods),
            ],
            Place::Object => vec![(detail(DetailTab::Overview), List::Pods)],
            Place::Logs => vec![(detail(DetailTab::Logs), List::Pods)],
            Place::Issues => vec![(
                UiState {
                    clock,
                    ..crate::fixture::issues_ui()
                },
                List::Issues,
            )],
        }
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
            OneRow(ObjectKey::namespaced(Kind::Resource(id), "argocd", "web"))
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
                        logs: Default::default(),
                        known_chain: false,
                        exec_block: None,
                        dialog_open: false,
                        current_context: None,
                        palette: &[],
                        kind_views: &kind_views,
                        issues,
                    },
                )
            })
            .collect()
    }

    /// The views the core announces for the generic table of `list` (as kd-core's
    /// hooks give them): Argo CD and cert-manager have theirs.
    fn kind_views_of(list: List) -> Vec<ListView> {
        match list {
            List::Kind(Screen::Argo) => vec![
                ListView::Degraded,
                ListView::OutOfSync,
                ListView::Progressing,
            ],
            List::Kind(Screen::CertManager) => vec![ListView::NotReady, ListView::Expiring],
            _ => Vec::new(),
        }
    }

    /// `1` to `4` show the n-th saved view of the list where the sheet says they work
    /// (the Pods, External Secrets and Argo CD lists, and from the sidebar): the view of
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
        // Pods 4, ESO 3, Argo CD 4, and the Pods list from the sidebar 4.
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
    /// shows the chain (or the "Pourquoi ?" panel of Argo CD and cert-manager), `y`
    /// copies the chain the focus is in; the sheet tags `y` with that place.
    #[test]
    fn the_why_keys_do_what_the_sheet_says_in_each_place() {
        for (mut ui, list) in states(Place::WhyList) {
            let screen = ui.screen;
            press(&mut ui, list, &[Stroke::Char("w")]);
            assert!(
                ui.chain.open || ui.why.key.is_some(),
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
        assert!(!ui.chain.open && ui.why.key.is_none(), "{outcome:?}");
    }

    /// The keys of later steps (the columns) are not in the sheet; `G` then `I` (the
    /// Issues screen) is, in the "Anywhere" group, and ⌘0 in the Issues group; the
    /// saved views (`1` to `4`) are, on one line, the tabs of Issues (`1` to `3`) on
    /// another; `⇧E` (errors only) is in the Logs group.
    #[test]
    fn the_sheet_lists_no_key_of_a_later_step() {
        for shortcut in all() {
            for sequence in shortcut.keys.sequences() {
                for stroke in &sequence {
                    assert!(!matches!(stroke, Stroke::Char("c")), "{stroke:?}");
                }
            }
        }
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
                Label::Text(kd_catalog::lists::keys::SHORTCUTS_VIEWS),
                Label::Text(kd_catalog::issues::keys::SHORTCUT_TABS),
            ]
        );
        assert_eq!(COLUMNS.len(), 3);
        assert!(all().any(|shortcut| shortcut.protected));
    }

    /// The keys of the "Object" and "Logs" groups do what they say on a Pod detail:
    /// each tab key shows its tab, `y` copies the chain (the Why tab asks for it when
    /// the app does not hold it yet), ⌘[ goes back, `⇧E` shows the errors only.
    #[test]
    fn the_object_and_logs_keys_do_what_the_sheet_says() {
        for (tab, letter) in [
            (DetailTab::Overview, "d"),
            (DetailTab::Why, "w"),
            (DetailTab::Events, "e"),
            (DetailTab::Logs, "l"),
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
        let (mut ui, list) = states(Place::Object).remove(0);
        ui.history.push(crate::state::Place {
            screen: Screen::Pods,
            detail: None,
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
        assert_eq!(tagged.len(), 2);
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
