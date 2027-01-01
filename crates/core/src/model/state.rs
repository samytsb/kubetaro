//! The in-memory state of one context: compact objects per kind, plus freshness and
//! undecoded records per (kind, namespace).

use std::collections::{BTreeMap, BTreeSet};

use kd_api::{Freshness, Kind, ObjectKey, Scope, UnixMillis};

use super::eso::{ExternalSecret, SecretStore};
use super::event::{EVENTS_PER_OBJECT, EventCompact};
use super::meta::Meta;
use super::pod::Pod;
use super::secret::{ConfigMapMeta, SecretMeta};
use super::undecoded::Undecoded;

/// Every object the core knows about in the active context.
///
/// Maps are keyed by [`ObjectKey`] and sorted, which keeps iteration (and every output
/// built from it) deterministic. `secret_stores` holds both SecretStores and
/// ClusterSecretStores; the key kind tells them apart.
///
/// `State` has no serde form (JSON maps need string keys): the store persists objects one
/// by one, and fixtures use `StateFixture` (tests and the `testkit` feature).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    /// Pods.
    pub pods: BTreeMap<ObjectKey, Pod>,
    /// ExternalSecrets.
    pub external_secrets: BTreeMap<ObjectKey, ExternalSecret>,
    /// SecretStores and ClusterSecretStores.
    pub secret_stores: BTreeMap<ObjectKey, SecretStore>,
    /// Secrets, metadata only.
    pub secrets: BTreeMap<ObjectKey, SecretMeta>,
    /// ConfigMaps, metadata only.
    pub config_maps: BTreeMap<ObjectKey, ConfigMapMeta>,
    /// Events. The engine changes them only through `decode_meta::RecentEvents`, which
    /// deduplicates them and applies the per-object and global caps; after loading a
    /// snapshot or a fixture, `RecentEvents::rebuild` indexes them.
    pub events: BTreeMap<ObjectKey, EventCompact>,
    /// Freshness per source scope.
    pub freshness: BTreeMap<Scope, Freshness>,
    /// Undecoded objects per source scope.
    pub undecoded: BTreeMap<Scope, Vec<Undecoded>>,
    /// The kinds the cluster does not serve, as its discovery said: it has no object of them.
    /// One that is not here is served, or nobody knows yet.
    pub unserved: BTreeSet<Kind>,
    /// The scopes that the host started to watch and that were neither listed nor refused yet.
    /// The Events of the whole cluster have two lists: they are here until the second one, of
    /// the Warning Events, was read.
    pub awaited: BTreeMap<Scope, FirstList>,
}

/// Where the first list of a watch is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstList {
    /// It has not answered yet.
    Reading,
    /// It failed for another reason than a missing right, and is asked for again: nothing was
    /// ever read of its scope, so nothing of it is old either.
    Failed,
}

impl State {
    /// An empty state.
    pub fn new() -> Self {
        State::default()
    }

    /// Inserts or replaces a Pod; returns its key.
    pub fn upsert_pod(&mut self, pod: Pod) -> ObjectKey {
        let key = pod.meta.key(Kind::Pod);
        self.pods.insert(key.clone(), pod);
        key
    }

    /// Inserts or replaces an ExternalSecret; returns its key.
    pub fn upsert_external_secret(&mut self, external_secret: ExternalSecret) -> ObjectKey {
        let key = external_secret.meta.key(Kind::ExternalSecret);
        self.external_secrets.insert(key.clone(), external_secret);
        key
    }

    /// Inserts or replaces a SecretStore or ClusterSecretStore; returns its key.
    pub fn upsert_secret_store(&mut self, store: SecretStore) -> ObjectKey {
        let key = store.meta.key(store.kind());
        self.secret_stores.insert(key.clone(), store);
        key
    }

    /// Inserts or replaces a Secret; returns its key.
    pub fn upsert_secret(&mut self, secret: SecretMeta) -> ObjectKey {
        let key = secret.meta.key(Kind::Secret);
        self.secrets.insert(key.clone(), secret);
        key
    }

    /// Inserts or replaces a ConfigMap; returns its key.
    pub fn upsert_config_map(&mut self, config_map: ConfigMapMeta) -> ObjectKey {
        let key = config_map.meta.key(Kind::ConfigMap);
        self.config_maps.insert(key.clone(), config_map);
        key
    }

    /// Inserts or replaces an Event; returns its key.
    pub fn upsert_event(&mut self, event: EventCompact) -> ObjectKey {
        let key = event.meta.key(Kind::Event);
        self.events.insert(key.clone(), event);
        key
    }

    /// Removes an object of any kind; returns whether it existed.
    pub fn remove(&mut self, key: &ObjectKey) -> bool {
        match key.kind {
            Kind::Pod => self.pods.remove(key).is_some(),
            Kind::ExternalSecret => self.external_secrets.remove(key).is_some(),
            Kind::SecretStore | Kind::ClusterSecretStore => {
                self.secret_stores.remove(key).is_some()
            }
            Kind::Secret => self.secrets.remove(key).is_some(),
            Kind::ConfigMap => self.config_maps.remove(key).is_some(),
            Kind::Event => self.events.remove(key).is_some(),
            Kind::Owner | Kind::Resource(_) => false,
        }
    }

    /// The metadata of an object of any engine kind (its uid, its ownerReferences);
    /// `None` when it is not held, and for owners and generic kinds.
    pub fn meta(&self, key: &ObjectKey) -> Option<&Meta> {
        match key.kind {
            Kind::Pod => self.pods.get(key).map(|pod| &pod.meta),
            Kind::ExternalSecret => self.external_secrets.get(key).map(|object| &object.meta),
            Kind::SecretStore | Kind::ClusterSecretStore => {
                self.secret_stores.get(key).map(|store| &store.meta)
            }
            Kind::Secret => self.secrets.get(key).map(|secret| &secret.meta),
            Kind::ConfigMap => self.config_maps.get(key).map(|config_map| &config_map.meta),
            Kind::Event => self.events.get(key).map(|event| &event.meta),
            Kind::Owner | Kind::Resource(_) => None,
        }
    }

    /// Whether an object exists, for any kind.
    pub fn contains(&self, key: &ObjectKey) -> bool {
        match key.kind {
            Kind::Pod => self.pods.contains_key(key),
            Kind::ExternalSecret => self.external_secrets.contains_key(key),
            Kind::SecretStore | Kind::ClusterSecretStore => self.secret_stores.contains_key(key),
            Kind::Secret => self.secrets.contains_key(key),
            Kind::ConfigMap => self.config_maps.contains_key(key),
            Kind::Event => self.events.contains_key(key),
            Kind::Owner | Kind::Resource(_) => false,
        }
    }

    /// Sets the freshness of a scope.
    pub fn set_freshness(&mut self, scope: Scope, freshness: Freshness) {
        self.freshness.insert(scope, freshness);
    }

    /// Removes the freshness of every scope of `kind`, cluster-wide and per namespace;
    /// returns the removed scopes.
    ///
    /// A cluster-wide watch that completes its list calls it before it sets `(kind,
    /// None)` live: [`State::freshness_for`] reads a namespace scope before the
    /// cluster-wide one, so a namespace left "cache" by a snapshot would otherwise never
    /// become live.
    pub fn remove_freshness_of_kind(&mut self, kind: Kind) -> Vec<Scope> {
        let removed: Vec<Scope> = self
            .freshness
            .keys()
            .filter(|scope| scope.kind == kind)
            .cloned()
            .collect();
        for scope in &removed {
            self.freshness.remove(scope);
        }
        removed
    }

    /// The freshness of `kind` in `namespace`: the per-namespace source if there is one,
    /// else the cluster-wide source, else [`Freshness::Untracked`].
    pub fn freshness_for(&self, kind: Kind, namespace: Option<&str>) -> Freshness {
        let namespaced = Scope {
            kind,
            namespace: namespace.map(str::to_string),
        };
        let cluster_wide = Scope {
            kind,
            namespace: None,
        };
        self.freshness
            .get(&namespaced)
            .or_else(|| self.freshness.get(&cluster_wide))
            .cloned()
            .unwrap_or(Freshness::Untracked)
    }

    /// Whether the Events of `namespace` cannot be read (403): that none is held says nothing.
    pub fn events_refused(&self, namespace: Option<&str>) -> bool {
        matches!(
            self.freshness_for(Kind::Event, namespace),
            Freshness::Forbidden { .. }
        )
    }

    /// Whether the Events of the whole cluster are still to come for the first time: a list of
    /// them was not read yet, and none was refused nor failed. That none is held says nothing.
    pub fn awaits_events(&self) -> bool {
        self.first_events() == Some(FirstList::Reading)
    }

    /// Whether the Events of the whole cluster could not be read, for another reason than a
    /// missing right ([`State::events_refused`]). That none is held says nothing.
    pub fn events_failed(&self) -> bool {
        self.first_events() == Some(FirstList::Failed)
    }

    fn first_events(&self) -> Option<FirstList> {
        self.first_list(Kind::Event, None)
    }

    /// Where the first list of `kind` in `namespace` is, else the one of the whole cluster;
    /// `None` when neither is awaited.
    pub fn first_list(&self, kind: Kind, namespace: Option<&str>) -> Option<FirstList> {
        let of = |namespace: Option<&str>| {
            let scope = Scope {
                kind,
                namespace: namespace.map(str::to_string),
            };
            self.awaited.get(&scope).copied()
        };
        of(namespace).or_else(|| of(None))
    }

    /// Records an undecoded object in its scope.
    pub fn record_undecoded(&mut self, undecoded: Undecoded) {
        self.undecoded
            .entry(undecoded.scope())
            .or_default()
            .push(undecoded);
    }

    /// Forgets the undecoded objects of a scope (before a relist).
    pub fn clear_undecoded(&mut self, scope: &Scope) {
        self.undecoded.remove(scope);
    }

    /// Number of undecoded objects of `kind` in `namespace` (`None`: every namespace).
    pub fn undecoded_count(&self, kind: Kind, namespace: Option<&str>) -> u32 {
        let count = self
            .undecoded
            .iter()
            .filter(|(scope, _)| scope.kind == kind)
            .filter(|(scope, _)| namespace.is_none() || scope.namespace.as_deref() == namespace)
            .map(|(_, records)| records.len())
            .sum::<usize>();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// The latest Events about an object, newest first, at most [`EVENTS_PER_OBJECT`].
    pub fn events_for(&self, key: &ObjectKey) -> Vec<&EventCompact> {
        let mut events: Vec<&EventCompact> = self
            .events
            .values()
            .filter(|event| event.involved_key().as_ref() == Some(key))
            .collect();
        events.sort_by(|first, second| first.newest_first(second));
        events.truncate(EVENTS_PER_OBJECT);
        events
    }

    /// When the kubelet found last that the machine of the Node `name` had started again, as far
    /// as the Events held tell.
    pub(crate) fn node_rebooted_at(&self, name: &str) -> Option<UnixMillis> {
        // An Event is named after its object, and is in `default` when that one has no namespace.
        let first = ObjectKey::namespaced(Kind::Event, "default", &format!("{name}."));
        self.events
            .range(&first..)
            .take_while(|(key, _)| {
                key.namespace == first.namespace && key.name.starts_with(&first.name)
            })
            .filter(|(_, event)| {
                event.involved.kind.as_str() == "Node"
                    && event.involved.name.as_str() == name
                    && event.reason.as_deref() == Some("Rebooted")
            })
            .filter_map(|(_, event)| event.first_at)
            .max()
    }
}
