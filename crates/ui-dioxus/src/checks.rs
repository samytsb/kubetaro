//! The rows checked in a list (V10), without drawing: what a click, `x`, ⇧↑ ⇧↓, ⌘A and
//! Escape change, and what the list draws until the core answers.
//!
//! # Rules
//!
//! - The core owns the set ([`TableChecks`]): only it sees the rows a filter hides, the
//!   ones that go away and the ones replaced under the same name. The UI sends changes
//!   ([`CheckChange`]), never a set.
//! - A change draws at once. It waits in [`PendingCheck`] until the published view says it
//!   was applied ([`TableChecks::serial`]), then the published set is the truth. No group
//!   action is asked for while a change waits ([`crate::group`]).
//! - The current row (the cursor, the drawer) and the checks never mix: nothing here
//!   selects a row but the ⇧arrows, which move the cursor as ↑ and ↓ do.

use std::collections::BTreeMap;

use kd_api::view::{CheckChange, TableChecks};
use kd_api::{Command, ObjectKey};

use crate::keys::{Effect, NavTable};
use crate::state::{SELECTION_CONFIRM_GENERATIONS, TableUi, UiState};

/// A change of the checks sent to the core and not applied in the view yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCheck {
    /// The serial of its command.
    pub serial: u64,
    /// The change.
    pub change: CheckChange,
    /// The `view_gen` of the view it was sent over.
    pub sent_at_view_gen: u64,
    /// The `context_gen` of that view.
    pub context_gen: u64,
}

/// A run of ⇧↑ ⇧↓: going away from its first row checks, coming back unchecks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRun {
    /// The row it started from.
    pub from: ObjectKey,
    /// The row it reached: the current row, else the run is over.
    pub at: ObjectKey,
}

/// What the box of the header shows, for the rows shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderBox {
    /// No row shown is checked.
    None,
    /// Some are.
    Some,
    /// They all are.
    All,
}

impl HeaderBox {
    /// Its `aria-checked`.
    pub fn aria(self) -> &'static str {
        match self {
            HeaderBox::None => "false",
            HeaderBox::Some => "mixed",
            HeaderBox::All => "true",
        }
    }
}

/// The checks as the list draws them: the published set with the changes that wait.
#[derive(Debug, Clone)]
pub struct CheckView<'a> {
    published: &'a TableChecks,
    /// "Clear" waits: the published keys count no more.
    cleared: bool,
    /// ⌘A or the box of the header waits: the state of every row shown.
    shown: Option<bool>,
    /// The rows changed one by one since.
    rows: BTreeMap<&'a ObjectKey, bool>,
}

impl<'a> CheckView<'a> {
    /// The published checks, with the changes of `pending` over them, in order.
    pub fn new(published: &'a TableChecks, pending: &'a [PendingCheck]) -> CheckView<'a> {
        let mut view = CheckView {
            published,
            cleared: false,
            shown: None,
            rows: BTreeMap::new(),
        };
        for pending in pending.iter().filter(|one| one.serial > published.serial) {
            match &pending.change {
                CheckChange::Check { keys } => view.set(keys, true),
                CheckChange::Uncheck { keys } => view.set(keys, false),
                CheckChange::Shown { checked } => {
                    view.shown = Some(*checked);
                    view.rows.clear();
                }
                CheckChange::Clear => {
                    view.cleared = true;
                    view.shown = None;
                    view.rows.clear();
                }
            }
        }
        view
    }

    fn set(&mut self, keys: &'a [ObjectKey], checked: bool) {
        self.rows.extend(keys.iter().map(|key| (key, checked)));
    }

    /// Whether the core holds the check of `key`.
    fn held(&self, key: &ObjectKey) -> bool {
        !self.cleared && self.published.keys.contains(key)
    }

    /// Whether the row of `key`, which is shown, is checked.
    pub fn contains(&self, key: &ObjectKey) -> bool {
        match (self.rows.get(key), self.shown) {
            (Some(checked), _) => *checked,
            (None, Some(checked)) => checked,
            (None, None) => self.held(key),
        }
    }

    /// How many rows are checked, the hidden ones included. While ⌘A waits it is the
    /// published number: how many rows it checks is for the core to say.
    pub fn count(&self) -> usize {
        let held = if self.cleared {
            0
        } else {
            self.published.keys.size()
        };
        self.rows.iter().fold(held, |count, (key, checked)| {
            match (self.held(key), *checked) {
                (false, true) => count + 1,
                (true, false) => count.saturating_sub(1),
                _ => count,
            }
        })
    }

    /// How many of them the filter, the view or the namespaces hide.
    pub fn hidden(&self) -> usize {
        if self.cleared {
            0
        } else {
            // A u32 fits in a usize on every platform of the app.
            self.published.hidden as usize
        }
    }

    /// Whether an action on the checked rows is a group action: two or more are checked,
    /// or ⌘A waits (how many it checks is not known yet).
    pub fn many(&self) -> bool {
        self.count() >= 2 || self.shown == Some(true)
    }

    /// Whether the core still has to apply a change drawn here.
    pub fn waits(&self) -> bool {
        self.cleared || self.shown.is_some() || !self.rows.is_empty()
    }

    /// Whether a row is checked, or will be once the core answers.
    pub fn any(&self) -> bool {
        self.count() > 0 || self.shown == Some(true)
    }

    /// The box of the header.
    pub fn header(&self) -> HeaderBox {
        let unchecked_one = self.rows.values().any(|checked| !checked);
        let all = match self.shown {
            Some(checked) => checked,
            None => !self.cleared && self.published.all_shown,
        };
        let none = match self.shown {
            Some(checked) => !checked && !self.rows.values().any(|checked| *checked),
            None => self.count() <= self.hidden(),
        };
        if none {
            HeaderBox::None
        } else if all && !unchecked_one {
            HeaderBox::All
        } else {
            HeaderBox::Some
        }
    }

    /// The checked row, when it is the only one: the actions of the bar are then those of
    /// this object.
    pub fn only(&self) -> Option<&ObjectKey> {
        if self.count() != 1 || self.many() {
            return None;
        }
        self.rows
            .iter()
            .find_map(|(key, checked)| checked.then_some(*key))
            .or_else(|| self.held_keys().find(|key| !self.rows.contains_key(key)))
    }

    /// The published keys, unless a clear waits.
    fn held_keys(&self) -> impl Iterator<Item = &'a ObjectKey> {
        let published = self.published;
        (!self.cleared)
            .then(|| published.keys.iter())
            .into_iter()
            .flatten()
    }

    /// The checked keys in the order of `list`, the ones it does not show last, by key.
    pub fn in_order(&self, list: &dyn NavTable) -> Vec<ObjectKey> {
        let mut listed = std::collections::BTreeSet::new();
        let mut keys = Vec::new();
        for key in (0..list.row_count()).filter_map(|index| list.key_at(index)) {
            if self.contains(&key) {
                keys.push(key.clone());
            }
            if self.held(&key) {
                listed.insert(key);
            }
        }
        keys.extend(
            self.held_keys()
                .filter(|key| !listed.contains(*key) && self.rows.get(key) != Some(&false))
                .cloned(),
        );
        keys
    }
}

impl TableUi {
    /// The checks of the list as drawn: `published` with the changes in flight.
    pub fn checks<'a>(&'a self, published: &'a TableChecks) -> CheckView<'a> {
        CheckView::new(published, &self.pending_checks)
    }

    /// Forgets the changes the core applied, those of a context left, and those it did
    /// not apply after enough newer views: the published set is then the truth. Returns
    /// whether one was given up: what the list drew is then not what the core holds.
    pub fn reconcile_checks(&mut self, list: &dyn NavTable) -> bool {
        let serial = list.checks().serial;
        self.pending_checks
            .retain(|pending| serial < pending.serial);
        let waiting = self.pending_checks.len();
        self.pending_checks.retain(|pending| {
            pending.context_gen == list.context_gen()
                && list.view_gen() < pending.sent_at_view_gen + SELECTION_CONFIRM_GENERATIONS
        });
        self.pending_checks.len() < waiting
    }
}

/// Sends `change` of the checks of `list`; the list draws it at once.
fn send(ui: &mut UiState, list: &dyn NavTable, change: CheckChange) -> Effect {
    ui.check_serial += 1;
    let serial = ui.check_serial;
    let table = list.table_id();
    ui.table_mut(table).pending_checks.push(PendingCheck {
        serial,
        change: change.clone(),
        sent_at_view_gen: list.view_gen(),
        context_gen: list.context_gen(),
    });
    Effect::Send {
        table,
        command: Command::CheckRows {
            table,
            serial,
            change,
        },
    }
}

/// The change that gives `checked` to `keys`.
fn rows(keys: Vec<ObjectKey>, checked: bool) -> CheckChange {
    if checked {
        CheckChange::Check { keys }
    } else {
        CheckChange::Uncheck { keys }
    }
}

/// Toggles the row of `key` (its box, ⌘click, `x`): ⇧click then starts from it. The
/// current row does not move.
pub fn toggle(ui: &mut UiState, list: &dyn NavTable, key: ObjectKey) -> Vec<Effect> {
    let table = list.table_id();
    let checked = !ui.table(table).checks(list.checks()).contains(&key);
    let state = ui.table_mut(table);
    state.check_anchor = Some(key.clone());
    state.check_run = None;
    vec![send(ui, list, rows(vec![key], checked))]
}

/// ⇧click on the row at `index` (its box or anywhere on it): the rows from the last one
/// toggled to this one take the state of that one. With none, or when it left the list,
/// the row is toggled alone.
pub fn extend_to(
    ui: &mut UiState,
    list: &dyn NavTable,
    index: usize,
    key: ObjectKey,
) -> Vec<Effect> {
    let table = list.table_id();
    let state = ui.table(table);
    let anchor = state
        .check_anchor
        .clone()
        .and_then(|anchor| Some((list.index_of(&anchor)?, anchor)));
    let Some((from, anchor)) = anchor else {
        return toggle(ui, list, key);
    };
    let checked = state.checks(list.checks()).contains(&anchor);
    let keys = (from.min(index)..=from.max(index))
        .filter_map(|index| list.key_at(index))
        .collect();
    let state = ui.table_mut(table);
    state.check_anchor = Some(key);
    state.check_run = None;
    vec![send(ui, list, rows(keys, checked))]
}

/// A click on a row or on its box, with its modifiers. `None`: a plain click on the row,
/// which selects it as ever and keeps the checks.
pub fn click(
    ui: &mut UiState,
    list: &dyn NavTable,
    index: usize,
    key: ObjectKey,
    click: RowPress,
) -> Option<Vec<Effect>> {
    if click.shift {
        return Some(extend_to(ui, list, index, key));
    }
    (click.on_box || click.command).then(|| toggle(ui, list, key))
}

/// Where a row was clicked, and with which modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowPress {
    /// On its box.
    pub on_box: bool,
    /// With ⌘ (Ctrl outside macOS).
    pub command: bool,
    /// With Shift.
    pub shift: bool,
}

impl RowPress {
    /// The modifiers of a pointer event, as the keys read them
    /// ([`crate::keys::COMMAND`]).
    pub fn with(modifiers: dioxus::prelude::Modifiers) -> RowPress {
        RowPress {
            on_box: false,
            command: modifiers.contains(crate::keys::COMMAND),
            shift: modifiers.contains(dioxus::prelude::Modifiers::SHIFT),
        }
    }

    /// The same, on the box of the row.
    pub fn on_box(self) -> RowPress {
        RowPress {
            on_box: true,
            ..self
        }
    }

    /// Whether it only checks: a double click then does nothing more.
    pub fn checks(self) -> bool {
        self.on_box || self.command || self.shift
    }
}

/// The box of the header: every row shown is checked, or unchecked when they all are.
/// The hidden checks stay either way.
pub fn toggle_shown(ui: &mut UiState, list: &dyn NavTable) -> Vec<Effect> {
    let header = ui.table(list.table_id()).checks(list.checks()).header();
    set_shown(ui, list, header != HeaderBox::All)
}

/// ⌘A: every row shown is checked.
pub fn check_shown(ui: &mut UiState, list: &dyn NavTable) -> Vec<Effect> {
    let mut effects = set_shown(ui, list, true);
    effects.extend(uncover(ui, list));
    effects
}

fn set_shown(ui: &mut UiState, list: &dyn NavTable, checked: bool) -> Vec<Effect> {
    let state = ui.table_mut(list.table_id());
    state.check_anchor = None;
    state.check_run = None;
    vec![send(ui, list, CheckChange::Shown { checked })]
}

/// Escape in the list, or the cross of the bar: nothing is checked any more, the hidden
/// rows included. `None` when nothing is checked: Escape then does its next step.
pub fn clear(ui: &mut UiState, list: &dyn NavTable) -> Option<Vec<Effect>> {
    let table = list.table_id();
    if !ui.table(table).checks(list.checks()).any() {
        return None;
    }
    let state = ui.table_mut(table);
    state.check_anchor = None;
    state.check_run = None;
    Some(vec![send(ui, list, CheckChange::Clear)])
}

/// `x`: toggles the current row. Nothing without one.
pub fn toggle_current(ui: &mut UiState, list: &dyn NavTable) -> Vec<Effect> {
    let Some(key) = current(ui, list) else {
        return Vec::new();
    };
    let mut effects = toggle(ui, list, key);
    effects.extend(uncover(ui, list));
    effects
}

/// The current row of `list`, when the list shows it.
fn current(ui: &UiState, list: &dyn NavTable) -> Option<ObjectKey> {
    ui.table(list.table_id())
        .displayed_selection(list.published_selection())
        .filter(|key| list.index_of(key).is_some())
}

/// Scrolls the current row out from under the bar that a key just made appear. Only for
/// the keys: a click never scrolls the list, or the next one would land on another row.
fn uncover(ui: &UiState, list: &dyn NavTable) -> Option<Effect> {
    let table = list.table_id();
    let index = list.index_of(&current(ui, list)?)?;
    let state = ui.table(table);
    let top = index as f64 * crate::table::ROW_HEIGHT - state.scroll_top;
    let bottom = top + crate::table::ROW_HEIGHT;
    let seen = bottom > 0.0 && top < state.viewport_height;
    let covered = bottom > crate::table::free_height(state.viewport_height, true);
    (seen && covered).then_some(Effect::RevealRow { table, index })
}

/// ⇧↓ (`down`) or ⇧↑ on the current row, at `index`: going away from the first row of the
/// run checks the row left and the row reached, coming back unchecks the row left. Returns
/// the row reached, which the caller selects as ↓ and ↑ do. `None` at the ends of the list.
pub fn extend(
    ui: &mut UiState,
    list: &dyn NavTable,
    index: usize,
    down: bool,
) -> Option<(usize, ObjectKey, Vec<Effect>)> {
    let target = if down {
        index
            .checked_add(1)
            .filter(|next| *next < list.row_count())?
    } else {
        index.checked_sub(1)?
    };
    let (left, reached) = (list.key_at(index)?, list.key_at(target)?);
    let table = list.table_id();
    let from = ui
        .table(table)
        .check_run
        .as_ref()
        .filter(|run| run.at == left)
        .and_then(|run| Some((list.index_of(&run.from)?, run.from.clone())))
        .unwrap_or_else(|| (index, left.clone()));
    let away = target.abs_diff(from.0) > index.abs_diff(from.0);
    let change = if away {
        rows(vec![left, reached.clone()], true)
    } else {
        rows(vec![left], false)
    };
    let state = ui.table_mut(table);
    state.check_run = Some(CheckRun {
        from: from.1,
        at: reached.clone(),
    });
    state.check_anchor = Some(reached.clone());
    Some((target, reached, vec![send(ui, list, change)]))
}
