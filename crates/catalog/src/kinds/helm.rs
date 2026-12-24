//! The strings of the releases of Helm: the sidebar label, the empty list, the note of a
//! limited list, and the detail of a release (`kinds.helm.…`): its history, and the
//! content of one revision. The statuses (`deployed`, `failed`, `superseded`…) are Helm's
//! and never translated.

/// Keys of the releases.
pub mod keys {
    /// "Aucune release Helm".
    pub const EMPTY: &str = "kinds.helm.empty";
    /// Under it: an application Argo CD installs has no release.
    pub const EMPTY_ARGO: &str = "kinds.helm.empty_argo";
    /// Then, on a cluster that serves the Applications: where to look for it.
    pub const EMPTY_ARGO_HERE: &str = "kinds.helm.empty_argo_here";
    /// "Seules les releases des namespaces suivis sont listées."
    pub const FOLLOWED_ONLY: &str = "kinds.helm.followed_only";
    /// "Historique".
    pub const HISTORY: &str = "kinds.helm.history";
    /// "Révision".
    pub const REVISION: &str = "kinds.helm.revision";
    /// "+{count} révisions plus anciennes" (counted).
    pub const HISTORY_MORE: &str = "kinds.helm.history_more";
    /// "Contenu de la révision {revision}".
    pub const CONTENT: &str = "kinds.helm.content";
    /// Before the first read: where the content is, and that it is read on request.
    pub const CONTENT_HINT: &str = "kinds.helm.content_hint";
    /// "Afficher le contenu".
    pub const SHOW: &str = "kinds.helm.show";
    /// "Afficher le contenu de la révision {revision}" (a row of the history).
    pub const SHOW_REVISION: &str = "kinds.helm.show_revision";
    /// "Lecture du contenu…".
    pub const READING: &str = "kinds.helm.reading";
    /// "La release a changé : contenu masqué".
    pub const CHANGED: &str = "kinds.helm.changed";
    /// "Chart".
    pub const CHART: &str = "kinds.helm.chart";
    /// "Version de l'application".
    pub const APP_VERSION: &str = "kinds.helm.app_version";
    /// "Description".
    pub const DESCRIPTION: &str = "kinds.helm.description";
    /// "Valeurs définies".
    pub const TAB_SET: &str = "kinds.helm.tab_set";
    /// "Toutes les valeurs".
    pub const TAB_ALL: &str = "kinds.helm.tab_all";
    /// "Notes".
    pub const TAB_NOTES: &str = "kinds.helm.tab_notes";
    /// "Objets".
    pub const TAB_OBJECTS: &str = "kinds.helm.tab_objects";
    /// No value set by the user.
    pub const SET_NONE: &str = "kinds.helm.set_none";
    /// No value at all.
    pub const ALL_NONE: &str = "kinds.helm.all_none";
    /// No notes.
    pub const NOTES_NONE: &str = "kinds.helm.notes_none";
    /// No object.
    pub const OBJECTS_NONE: &str = "kinds.helm.objects_none";
    /// "+{count} autres objets" (counted).
    pub const OBJECTS_MORE: &str = "kinds.helm.objects_more";
}

/// Every key of this file.
pub const KEYS: &[&str] = &[
    "kinds.label.helm.sh.releases",
    keys::EMPTY,
    keys::EMPTY_ARGO,
    keys::EMPTY_ARGO_HERE,
    keys::FOLLOWED_ONLY,
    keys::HISTORY,
    keys::REVISION,
    "kinds.helm.history_more.one",
    "kinds.helm.history_more.other",
    keys::CONTENT,
    keys::CONTENT_HINT,
    keys::SHOW,
    keys::SHOW_REVISION,
    keys::READING,
    keys::CHANGED,
    keys::CHART,
    keys::APP_VERSION,
    keys::DESCRIPTION,
    keys::TAB_SET,
    keys::TAB_ALL,
    keys::TAB_NOTES,
    keys::TAB_OBJECTS,
    keys::SET_NONE,
    keys::ALL_NONE,
    keys::NOTES_NONE,
    keys::OBJECTS_NONE,
    "kinds.helm.objects_more.one",
    "kinds.helm.objects_more.other",
];
