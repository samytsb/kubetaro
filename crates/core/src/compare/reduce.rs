//! Each object of a side, reduced to its facts: what the server and the tools write is left out
//! ([`super::rules`]), and a value somebody typed is only marked ([`super::facts`]).
//!
//! **What is taken out of an object ends in a fact**, or its rest goes to [`Facts::leaves`]: a
//! part that vanishes here would be said to be the same.

use kd_api::UnixMillis;
use kd_api::compare::{ComparedField as Field, ComparedKind};
use serde_json::{Map, Value};

use super::facts::{
    By, Facts, Held, Marks, Named, Part, Worth, compact, listed, reference, selector,
};
use super::ingress::{Rules, backend};
use super::rules::{CLUSTER_CONFIG_MAPS, Owner, chart_of, is_tool_annotation};
use crate::model::time::parse_rfc3339_millis;

/// What an application calls itself, whatever the name of its objects.
const APP_NAME: &str = "app.kubernetes.io/name";
const APP_COMPONENT: &str = "app.kubernetes.io/component";

/// An object, as the comparison sees it.
#[derive(Debug, Clone, Default)]
pub(super) struct Reduced {
    pub(super) name: String,
    /// What pairs it with an object of another name.
    pub(super) pair: Option<String>,
    pub(super) facts: Held,
    /// The routes and the certificates of an Ingress, until both sides are known.
    pub(super) rules: Rules,
    /// The type of a Secret.
    pub(super) detail: Option<String>,
    /// The release that owns it, and the chart of its label.
    pub(super) release: Option<Charted>,
    /// For a release: an object of it does not name its chart.
    pub(super) unnamed: bool,
    /// Which release its labels say.
    pub(super) owner: Owner,
    pub(super) created: Option<UnixMillis>,
}

impl Reduced {
    /// The objects it points to.
    pub(super) fn objects(&self) -> impl Iterator<Item = Named> {
        let facts = self.facts.values().flat_map(|own| own.worth.objects());
        facts.chain(self.rules.objects())
    }
}

/// A release of Helm, and what one of its objects names: a chart and its version.
pub(super) type Charted = (String, Option<(String, String)>);

/// The Pods a HorizontalPodAutoscaler gives a workload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scaler {
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) min: u32,
    pub(super) max: u32,
}

impl Scaler {
    pub(super) fn of(object: Value) -> Option<Scaler> {
        let spec = object.get("spec")?;
        let target = spec.get("scaleTargetRef")?;
        let text = |key: &str| target.get(key).and_then(Value::as_str).map(str::to_string);
        let count = |key: &str| {
            let number = spec.get(key).and_then(Value::as_u64);
            number.and_then(|own| u32::try_from(own).ok())
        };
        Some(Scaler {
            kind: text("kind")?,
            name: text("name")?,
            min: count("minReplicas").unwrap_or(1),
            max: count("maxReplicas")?,
        })
    }
}

/// `object`, unless the cluster or a controller made it for itself.
pub(super) fn reduce(kind: ComparedKind, object: Value, marks: &Marks) -> Option<Reduced> {
    let Value::Object(mut object) = object else {
        return None;
    };
    let mut meta = map(object.remove("metadata"));
    let name = text(meta.remove("name"))?;
    let labels = map(meta.remove("labels"));
    let annotations = map(meta.remove("annotations"));
    let has = |map: &Map<String, Value>, key: &str| map.contains_key(key);
    let label = |key: &str| labels.get(key).and_then(Value::as_str);
    let made = has(&annotations, "control-plane.alpha.kubernetes.io/leader")
        || has(&labels, "acme.cert-manager.io/http01-solver")
        || (kind == ComparedKind::ConfigMap
            && (CLUSTER_CONFIG_MAPS.contains(&name.as_str()) || label("owner") == Some("helm")))
        || (kind == ComparedKind::Service && label("provider") == Some("kubernetes"));
    if made {
        return None;
    }
    let mut reduced = Reduced {
        pair: label(APP_NAME).map(|app| match label(APP_COMPONENT) {
            Some(component) => format!("{app}/{component}"),
            None => app.to_string(),
        }),
        release: annotations
            .get("meta.helm.sh/release-name")
            .and_then(Value::as_str)
            .map(|release| {
                let chart = label("helm.sh/chart").and_then(chart_of);
                let chart = chart.map(|(name, version)| (name.to_string(), version.to_string()));
                (release.to_string(), chart)
            }),
        created: text(meta.remove("creationTimestamp"))
            .and_then(|at| parse_rfc3339_millis(&at).ok()),
        name,
        ..Reduced::default()
    };
    let mut facts = Facts::new(marks, Owner::of(&labels, &annotations));
    facts.namespace = text(meta.remove("namespace"));
    written(
        &mut facts,
        (Field::Label, Field::Annotation),
        labels,
        annotations,
    );
    let mut spec = map(object.remove("spec"));
    match kind {
        ComparedKind::Deployment | ComparedKind::StatefulSet | ComparedKind::DaemonSet => {
            workload(&mut facts, kind, spec);
        }
        ComparedKind::CronJob => cron_job(&mut facts, spec),
        ComparedKind::Service => service(&mut facts, spec),
        ComparedKind::Ingress => {
            reduced.rules = Rules::take(&facts, &mut spec);
            ingress(&mut facts, &reduced.rules, spec);
        }
        ComparedKind::ConfigMap => config_map(&mut facts, object),
        ComparedKind::ExternalSecret => external_secret(&mut facts, &reduced.name, spec),
        // They are not read whole.
        ComparedKind::Secret | ComparedKind::Release => return None,
    }
    reduced.facts = facts.held;
    reduced.owner = facts.owner;
    Some(reduced)
}

pub(super) fn map(value: Option<Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub(super) fn list(value: Option<Value>) -> Vec<Map<String, Value>> {
    match value {
        Some(Value::Array(list)) => list.into_iter().map(|own| map(Some(own))).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn text(value: Option<Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.is_empty() => Some(text),
        _ => None,
    }
}

/// A port, by number or by name.
fn port(value: Option<Value>) -> Option<String> {
    value
        .filter(|own| !own.is_null())
        .map(|own| compact(&own))
        .filter(|own| !own.is_empty())
}

/// The labels and the annotations somebody wrote, each in its field.
fn written(
    facts: &mut Facts<'_>,
    (label, annotation): (Field, Field),
    labels: Map<String, Value>,
    annotations: Map<String, Value>,
) {
    for (key, value) in labels {
        let shown = Worth::Shown(compact(&value));
        facts.put_label(Part::of(label), &key, &key, shown);
    }
    for (key, value) in annotations {
        if !is_tool_annotation(&key) {
            let worth = facts.hidden(&value);
            facts.put(Part::of(annotation), Some(&key), worth);
        }
    }
}

/// The metadata of a part of an object, by their path after `prefix`.
fn nested(facts: &mut Facts<'_>, part: Part<'_>, prefix: &str, mut meta: Map<String, Value>) {
    for (key, value) in map(meta.remove("labels")) {
        let path = format!("{prefix}.labels[{key}]");
        facts.put_label(part, &path, &key, Worth::Shown(compact(&value)));
    }
    for (key, value) in map(meta.remove("annotations")) {
        if !is_tool_annotation(&key) {
            let path = format!("{prefix}.annotations[{key}]");
            let worth = facts.hidden(&value);
            facts.put(part, Some(&path), worth);
        }
    }
    // The one of the object says which side it is on, and nothing else.
    if let Some(namespace) = text(meta.remove("namespace")) {
        let own = facts.namespace.as_ref() == Some(&namespace);
        let kind = if own { Worth::Own } else { Worth::Shown };
        let path = format!("{prefix}.namespace");
        facts.put_as(part, Some(&path), kind(namespace), own);
    }
    // The server writes it.
    meta.remove("creationTimestamp");
    facts.leaves(part, prefix, meta);
}

// ---------------------------------------------------------------- the workloads

fn workload(facts: &mut Facts<'_>, kind: ComparedKind, mut spec: Map<String, Value>) {
    if kind != ComparedKind::DaemonSet {
        let replicas = spec.remove("replicas").and_then(|own| own.as_u64());
        let shown = Worth::Shown(replicas.unwrap_or(1).to_string());
        facts.put(Part::of(Field::Replicas), None, shown);
    }
    let picks = map(spec.remove("selector"));
    if !picks.is_empty() {
        let worth = listed(vec![Value::Object(picks)]);
        facts.put(Part::of(Field::Path), Some("selector"), worth);
    }
    template(facts, map(spec.remove("template")));
    for own in list(spec.remove("volumeClaimTemplates")) {
        claim(facts, own);
    }
    facts.leaves(Part::of(Field::Path), "", spec);
}

/// The volume each Pod of a StatefulSet asks for.
fn claim(facts: &mut Facts<'_>, mut claim: Map<String, Value>) {
    let part = Part::of(Field::VolumePath);
    let mut meta = map(claim.remove("metadata"));
    let name = text(meta.remove("name")).unwrap_or_default();
    nested(facts, part, &format!("{name}.metadata"), meta);
    let mut spec = map(claim.remove("spec"));
    let mut resources = map(spec.remove("resources"));
    let mut requests = map(resources.remove("requests"));
    if let Some(size) = requests.remove("storage") {
        let size = Worth::Quantity(compact(&size));
        facts.put(Part::of(Field::VolumeSize), Some(&name), size);
    }
    resources.insert("requests".to_string(), Value::Object(requests));
    facts.leaves(part, &format!("{name}.resources"), resources);
    facts.leaves(part, &name, spec);
    // The server writes the rest.
    for given in ["apiVersion", "kind", "status"] {
        claim.remove(given);
    }
    facts.leaves(part, &name, claim);
}

fn cron_job(facts: &mut Facts<'_>, mut spec: Map<String, Value>) {
    if let Some(schedule) = text(spec.remove("schedule")) {
        facts.put(Part::of(Field::Schedule), None, Worth::Shown(schedule));
    }
    let part = Part::of(Field::Path);
    let mut job = map(spec.remove("jobTemplate"));
    let meta = map(job.remove("metadata"));
    nested(facts, part, "jobTemplate.metadata", meta);
    let mut job = map(job.remove("spec"));
    template(facts, map(job.remove("template")));
    // One run, unless `parallelism` alone makes a queue of the job.
    let queue = job.get("parallelism").is_some_and(|own| own != 1);
    let completions = job.remove("completions").filter(|own| !own.is_null());
    if completions.is_some() || !queue {
        let usual = !queue && completions.as_ref().is_none_or(|own| own == 1);
        let shown = completions.map_or_else(|| "1".to_string(), |own| compact(&own));
        let path = Some("jobTemplate.spec.completions");
        facts.put_as(part, path, Worth::Shown(shown), usual);
    }
    facts.leaves(part, "jobTemplate.spec", job);
    facts.leaves(part, "", spec);
}

/// The template of the Pods.
fn template(facts: &mut Facts<'_>, mut template: Map<String, Value>) {
    let part = Part::of(Field::Path);
    let mut meta = map(template.remove("metadata"));
    let labels = map(meta.remove("labels"));
    facts.owner.has_pods(&labels);
    written(
        facts,
        (Field::PodLabel, Field::PodAnnotation),
        labels,
        map(meta.remove("annotations")),
    );
    nested(facts, part, "template.metadata", meta);
    let mut spec = map(template.remove("spec"));
    // The old name of `serviceAccountName`, which the server fills too.
    spec.remove("serviceAccount");
    let mut order = Vec::new();
    for key in ["initContainers", "containers"] {
        for own in list(spec.remove(key)) {
            let name = container(facts, key, own);
            if key == "initContainers" {
                order.push((String::new(), name));
            }
        }
    }
    ordered(facts, part, "initContainers", order);
    for own in list(spec.remove("volumes")) {
        volume(facts, own);
    }
    facts.leaves(part, "", spec);
}

/// The order of what comes one after the other. The other side can have one of them only: that
/// one is said by itself.
fn ordered(facts: &mut Facts<'_>, part: Part<'_>, path: &str, order: Vec<Named>) {
    if order.len() > 1 {
        facts.put_as(part, Some(path), Worth::Order(order), true);
    }
}

/// A container of the list `key` of the Pod. Returns its name.
fn container(facts: &mut Facts<'_>, key: &str, mut own: Map<String, Value>) -> String {
    let name = text(own.remove("name")).unwrap_or_default();
    let at = |field| Part {
        field,
        container: Some(&name),
    };
    let path = at(Field::Path);
    let image = text(own.remove("image")).unwrap_or_default();
    // What the server writes when nobody does depends on the tag.
    let tag = image.rsplit('/').next().unwrap_or_default();
    let moves = !tag.contains('@') && (!tag.contains(':') || tag.ends_with(":latest"));
    let pull = if moves { "Always" } else { "IfNotPresent" };
    if let Some(policy) = text(own.remove("imagePullPolicy")) {
        let usual = policy == pull;
        let shown = Worth::Shown(policy);
        facts.put_as(path, Some("imagePullPolicy"), shown, usual);
    }
    facts.put(at(Field::Container), None, Worth::There(image.clone()));
    let list_of = Worth::Shown(key.to_string());
    facts.put_as(at(Field::ContainerList), None, list_of, true);
    facts.put(at(Field::Image), None, Worth::Shown(image));
    for (key, field) in [("command", Field::Command), ("args", Field::Arguments)] {
        if let Some(value) = own
            .remove(key)
            .filter(|own| own != &Value::Array(Vec::new()))
        {
            let worth = facts.hidden(&value);
            facts.put(at(field), None, worth);
        }
    }
    for mut variable in list(own.remove("env")) {
        let name = text(variable.remove("name")).unwrap_or_default();
        let worth = value_of(facts, path, &format!("env[{name}]"), variable);
        facts.put(at(Field::Variable), Some(&name), worth);
    }
    let mut order = Vec::new();
    for (rank, source) in list(own.remove("envFrom")).into_iter().enumerate() {
        order.extend(variables_from(facts, &name, rank, source));
    }
    ordered(facts, path, "envFrom", order);
    resources(facts, &name, map(own.remove("resources")));
    for mut own in list(own.remove("ports")) {
        let number = port(own.remove("containerPort")).unwrap_or_default();
        let shown = with_protocol(number, own.remove("protocol"));
        let name = text(own.remove("name")).unwrap_or_else(|| shown.clone());
        facts.put(at(Field::Port), Some(&name), Worth::Shown(shown));
        facts.leaves(at(Field::NetworkPath), &format!("ports[{name}]"), own);
    }
    for mut mount in list(own.remove("volumeMounts")) {
        let path = text(mount.remove("mountPath")).unwrap_or_default();
        let volume = text(mount.remove("name")).unwrap_or_default();
        let part = text(mount.remove("subPath"));
        let shown = part.map_or(volume.clone(), |part| format!("{volume} · {part}"));
        facts.put(at(Field::Mount), Some(&path), Worth::Shown(shown));
        facts.leaves(at(Field::VolumePath), &path, mount);
    }
    facts.leaves(path, "", own);
    name
}

/// What a variable is: a text somebody typed, or where it comes from. What else its source says
/// (`optional`, `divisor`) is a fact of `part`, under `prefix`.
fn value_of(
    facts: &mut Facts<'_>,
    part: Part<'_>,
    prefix: &str,
    mut variable: Map<String, Value>,
) -> Worth {
    let mut from = map(variable.remove("valueFrom"));
    let mut worth = None;
    for (key, kind, member) in [
        ("secretKeyRef", "Secret", "name"),
        ("configMapKeyRef", "ConfigMap", "name"),
        ("fieldRef", "", "fieldPath"),
        ("resourceFieldRef", "", "resource"),
    ] {
        let mut source = map(from.remove(key));
        if let Some(name) = text(source.remove(member)) {
            worth = Some(if kind.is_empty() {
                Worth::Shown(name)
            } else {
                reference(kind, name, text(source.remove("key")))
            });
        }
        facts.leaves(part, &format!("{prefix}.{key}"), source);
    }
    let value = variable.remove("value").filter(|own| !own.is_null());
    facts.leaves(part, prefix, variable);
    worth.unwrap_or_else(|| {
        if !from.is_empty() {
            return facts.hidden(&Value::Object(from));
        }
        // No value is an empty one.
        facts.hidden(&value.unwrap_or_else(|| Value::String(String::new())))
    })
}

/// A ConfigMap or a Secret whose keys are all variables. Returns the object.
fn variables_from(
    facts: &mut Facts<'_>,
    container: &str,
    rank: usize,
    mut source: Map<String, Value>,
) -> Option<Named> {
    let at = |field| Part {
        field,
        container: Some(container),
    };
    let prefix = text(source.remove("prefix"));
    let after = prefix.map(|own| format!(" · {own}")).unwrap_or_default();
    let mut object = None;
    for (key, kind) in [("configMapRef", "ConfigMap"), ("secretRef", "Secret")] {
        let mut from = map(source.remove(key));
        if let Some(name) = text(from.remove("name")) {
            let own: Named = (kind.to_string(), name.clone());
            let by = |before: String, after: String| By {
                before,
                object: own.clone(),
                after,
            };
            let named = by(format!("{kind} "), after.clone());
            let worth = reference(kind, name, None);
            facts.put_by(at(Field::VariablesFrom), named, worth, false);
            if let Some(Value::Bool(optional)) = from.get("optional") {
                let named = by(format!("envFrom[{kind} "), format!("{after}].optional"));
                let shown = Worth::Shown(optional.to_string());
                facts.put_by(at(Field::Path), named, shown, !optional);
                from.remove("optional");
            }
            object = Some(own);
        }
        let path = format!("envFrom[{rank}].{key}");
        facts.leaves(at(Field::Path), &path, from);
    }
    facts.leaves(at(Field::Path), &format!("envFrom[{rank}]"), source);
    object
}

fn resources(facts: &mut Facts<'_>, container: &str, mut own: Map<String, Value>) {
    let at = |field| Part {
        field,
        container: Some(container),
    };
    for (part, cpu, memory) in [
        ("requests", Field::CpuRequest, Field::MemoryRequest),
        ("limits", Field::CpuLimit, Field::MemoryLimit),
    ] {
        for (name, value) in map(own.remove(part)) {
            let worth = Worth::Quantity(compact(&value));
            match name.as_str() {
                "cpu" => facts.put(at(cpu), None, worth),
                "memory" => facts.put(at(memory), None, worth),
                _ => {
                    let path = format!("resources.{part}.{name}");
                    facts.put(at(Field::Resource), Some(&path), worth);
                }
            }
        }
    }
    facts.leaves(at(Field::Resource), "resources", own);
}

fn volume(facts: &mut Facts<'_>, mut own: Map<String, Value>) {
    let name = text(own.remove("name")).unwrap_or_default();
    // Without a source, it is an empty folder.
    let source = own.into_iter().next();
    let (kind, source) = source.unwrap_or_else(|| ("emptyDir".to_string(), Value::Null));
    let mut source = map(Some(source));
    let named = |source: &mut Map<String, Value>, kind: &str, key: &str| {
        reference(kind, text(source.remove(key)).unwrap_or_default(), None)
    };
    let worth = match kind.as_str() {
        "configMap" => named(&mut source, "ConfigMap", "name"),
        "secret" => named(&mut source, "Secret", "secretName"),
        "persistentVolumeClaim" => named(&mut source, "PersistentVolumeClaim", "claimName"),
        "hostPath" => named(&mut source, "hostPath", "path"),
        "csi" => named(&mut source, "csi", "driver"),
        _ => Worth::Shown(kind),
    };
    facts.put(Part::of(Field::Volume), Some(&name), worth);
    facts.leaves(Part::of(Field::VolumePath), &name, source);
}

// ---------------------------------------------------------------- the network

fn with_protocol(port: String, protocol: Option<Value>) -> String {
    match text(protocol) {
        Some(protocol) if protocol != "TCP" => format!("{port}/{protocol}"),
        _ => port,
    }
}

fn service(facts: &mut Facts<'_>, mut spec: Map<String, Value>) {
    let kind = text(spec.remove("type")).unwrap_or_else(|| "ClusterIP".to_string());
    facts.put(Part::of(Field::ServiceType), None, Worth::Shown(kind));
    // The cluster gives the addresses and the node ports: only "no address" is a choice.
    if spec.get("clusterIP").and_then(Value::as_str) != Some("None") {
        spec.remove("clusterIP");
    }
    // S5 says that these are not looked at.
    for given in ["clusterIPs", "ipFamilies", "healthCheckNodePort"] {
        spec.remove(given);
    }
    let picks = map(spec.remove("selector"));
    if !picks.is_empty() {
        facts.put(Part::of(Field::Selector), None, selector(picks));
    }
    let path = Part::of(Field::NetworkPath);
    for mut own in list(spec.remove("ports")) {
        let number = port(own.remove("port")).unwrap_or_default();
        own.remove("nodePort");
        let shown = match port(own.remove("targetPort")) {
            Some(target) if target != number => format!("{number} → {target}"),
            _ => number.clone(),
        };
        let name = text(own.remove("name")).unwrap_or(number);
        let shown = Worth::Shown(with_protocol(shown, own.remove("protocol")));
        facts.put(Part::of(Field::Port), Some(&name), shown);
        facts.leaves(path, &format!("ports[{name}]"), own);
    }
    facts.leaves(path, "", spec);
}

/// The hosts of an Ingress, and what it says beside its rules and its certificates.
fn ingress(facts: &mut Facts<'_>, rules: &Rules, mut spec: Map<String, Value>) {
    let hosts: Vec<&str> = rules.names().into_iter().collect();
    if !hosts.is_empty() {
        let shown = Worth::Shown(hosts.join(", "));
        facts.put(Part::of(Field::Hosts), None, shown);
    }
    if let Some(class) = text(spec.remove("ingressClassName")) {
        facts.put(Part::of(Field::IngressClass), None, Worth::Shown(class));
    }
    if let Some(default) = spec.remove("defaultBackend") {
        let worth = backend(Some(default));
        facts.put(Part::of(Field::Route), Some("*"), worth);
    }
    facts.leaves(Part::of(Field::NetworkPath), "", spec);
}

// ---------------------------------------------------------------- the configuration

fn config_map(facts: &mut Facts<'_>, mut object: Map<String, Value>) {
    // The code of a file is not the file: the two parts never have the same mark.
    for (part, what) in [("data", ""), ("binaryData", "binaryData")] {
        for (key, value) in map(object.remove(part)) {
            let worth = facts.hidden_as(what, &value);
            facts.put(Part::of(Field::Key), Some(&key), worth);
        }
    }
    if let Some(Value::Bool(immutable)) = object.remove("immutable") {
        let shown = Worth::Shown(immutable.to_string());
        facts.put_as(Part::of(Field::Path), Some("immutable"), shown, !immutable);
    }
}

fn external_secret(facts: &mut Facts<'_>, own_name: &str, mut spec: Map<String, Value>) {
    let part = Part::of(Field::Path);
    let remote_key = Part::of(Field::RemoteKey);
    let mut store = map(spec.remove("secretStoreRef"));
    if let Some(name) = text(store.remove("name")) {
        let kind = text(store.remove("kind")).unwrap_or_else(|| "SecretStore".to_string());
        facts.put(Part::of(Field::Store), None, reference(&kind, name, None));
    }
    facts.leaves(part, "secretStoreRef", store);
    let remote = |source: &mut Map<String, Value>| {
        let name = text(source.remove("key"))?;
        Some(reference("", name, text(source.remove("property"))))
    };
    for mut own in list(spec.remove("data")) {
        let key = text(own.remove("secretKey")).unwrap_or_default();
        let path = format!("data[{key}]");
        let mut source = map(own.remove("remoteRef"));
        if let Some(worth) = remote(&mut source) {
            facts.put(remote_key, Some(&key), worth);
        }
        facts.leaves(part, &path, source);
        facts.leaves(part, &path, own);
    }
    // The last one wins for a key two of them give: their place names them.
    for (rank, mut own) in list(spec.remove("dataFrom")).into_iter().enumerate() {
        let path = format!("dataFrom[{rank}]");
        facts.put(part, Some(&path), Worth::There(rank.to_string()));
        let mut source = map(own.remove("extract"));
        if let Some(worth) = remote(&mut source) {
            facts.put(remote_key, Some(&path), worth);
        }
        facts.leaves(part, &format!("{path}.extract"), source);
        facts.leaves(part, &path, own);
    }
    if let Some(Value::Object(target)) = spec.get_mut("target")
        && let Some(name) = text(target.remove("name"))
    {
        // Without a name, it is the one of the object.
        let own = name == own_name;
        let kind = if own { Worth::Own } else { Worth::Shown };
        facts.put_as(part, Some("target.name"), kind(name), own);
    }
    if let Some(Value::String(every)) = spec.get_mut("refreshInterval") {
        // The operator writes `1h0m0s` where somebody typed `1h`.
        for (long, short) in [("m0s", "m"), ("h0m", "h")] {
            if let Some(before) = every.strip_suffix(long) {
                *every = format!("{before}{short}");
            }
        }
    }
    facts.leaves(part, "", spec);
}
