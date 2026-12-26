//! Each object of a side, reduced to its facts: what the server and the tools write is left out
//! ([`super::rules`]), and a value somebody typed is only marked ([`super::facts`]).

use kd_api::UnixMillis;
use kd_api::compare::{ComparedField as Field, ComparedKind};
use serde_json::{Map, Value};

use super::facts::{Facts, Marks, Worth, compact};
use super::rules::{CLUSTER_CONFIG_MAPS, chart_of, is_tool_annotation, is_tool_label};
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
    pub(super) facts: std::collections::BTreeMap<super::facts::About, Worth>,
    /// The type of a Secret.
    pub(super) detail: Option<String>,
    /// The release that owns it, and the chart of its label: name and version.
    pub(super) release: Option<(String, String, String)>,
    pub(super) created: Option<UnixMillis>,
}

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
            .zip(label("helm.sh/chart").and_then(chart_of))
            .map(|(release, (chart, version))| {
                (release.to_string(), chart.to_string(), version.to_string())
            }),
        created: text(meta.remove("creationTimestamp"))
            .and_then(|at| parse_rfc3339_millis(&at).ok()),
        name,
        ..Reduced::default()
    };
    let mut facts = Facts::new(marks);
    written(
        &mut facts,
        Field::Label,
        Field::Annotation,
        labels,
        annotations,
    );
    let spec = map(object.remove("spec"));
    match kind {
        ComparedKind::Deployment | ComparedKind::StatefulSet | ComparedKind::DaemonSet => {
            workload(&mut facts, kind, spec);
        }
        ComparedKind::CronJob => cron_job(&mut facts, spec),
        ComparedKind::Service => service(&mut facts, spec),
        ComparedKind::Ingress => ingress(&mut facts, spec),
        ComparedKind::ConfigMap => config_map(&mut facts, object),
        ComparedKind::ExternalSecret => external_secret(&mut facts, &reduced.name, spec),
        // They are not read whole.
        ComparedKind::Secret | ComparedKind::Release => return None,
    }
    reduced.facts = facts.held;
    Some(reduced)
}

fn map(value: Option<Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn list(value: Option<Value>) -> Vec<Map<String, Value>> {
    match value {
        Some(Value::Array(list)) => list.into_iter().map(|own| map(Some(own))).collect(),
        _ => Vec::new(),
    }
}

fn text(value: Option<Value>) -> Option<String> {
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

fn reference(kind: &str, name: String, key: Option<String>) -> Worth {
    Worth::Reference {
        kind: kind.to_string(),
        name,
        key,
    }
}

/// The labels and the annotations somebody wrote.
fn written(
    facts: &mut Facts<'_>,
    label: Field,
    annotation: Field,
    labels: Map<String, Value>,
    annotations: Map<String, Value>,
) {
    for (key, value) in labels {
        if !is_tool_label(&key) {
            facts.put(label, None, Some(&key), Worth::Shown(compact(&value)));
        }
    }
    for (key, value) in annotations {
        if !is_tool_annotation(&key) {
            let worth = facts.hidden(&value);
            facts.put(annotation, None, Some(&key), worth);
        }
    }
}

// ---------------------------------------------------------------- the workloads

fn workload(facts: &mut Facts<'_>, kind: ComparedKind, mut spec: Map<String, Value>) {
    if kind != ComparedKind::DaemonSet {
        let replicas = spec.remove("replicas").and_then(|own| own.as_u64());
        let shown = Worth::Shown(replicas.unwrap_or(1).to_string());
        facts.put(Field::Replicas, None, None, shown);
    }
    // It follows the labels of the Pods.
    spec.remove("selector");
    template(facts, map(spec.remove("template")));
    for mut claim in list(spec.remove("volumeClaimTemplates")) {
        let Some(name) = text(map(claim.remove("metadata")).remove("name")) else {
            continue;
        };
        let mut claim = map(claim.remove("spec"));
        let mut resources = map(claim.remove("resources"));
        let size = map(resources.remove("requests")).remove("storage");
        if let Some(size) = size {
            let size = Worth::Quantity(compact(&size));
            facts.put(Field::VolumeSize, None, Some(&name), size);
        }
        facts.leaves(Field::VolumePath, None, &name, claim);
    }
    facts.leaves(Field::Path, None, "", spec);
}

fn cron_job(facts: &mut Facts<'_>, mut spec: Map<String, Value>) {
    if let Some(schedule) = text(spec.remove("schedule")) {
        facts.put(Field::Schedule, None, None, Worth::Shown(schedule));
    }
    let mut job = map(map(spec.remove("jobTemplate")).remove("spec"));
    template(facts, map(job.remove("template")));
    facts.leaves(Field::Path, None, "jobTemplate.spec", job);
    facts.leaves(Field::Path, None, "", spec);
}

/// The template of the Pods.
fn template(facts: &mut Facts<'_>, mut template: Map<String, Value>) {
    let mut meta = map(template.remove("metadata"));
    written(
        facts,
        Field::PodLabel,
        Field::PodAnnotation,
        map(meta.remove("labels")),
        map(meta.remove("annotations")),
    );
    let mut spec = map(template.remove("spec"));
    // The old name of `serviceAccountName`, which the server fills too.
    spec.remove("serviceAccount");
    for key in ["initContainers", "containers"] {
        for own in list(spec.remove(key)) {
            container(facts, own);
        }
    }
    for own in list(spec.remove("volumes")) {
        volume(facts, own);
    }
    facts.leaves(Field::Path, None, "", spec);
}

fn container(facts: &mut Facts<'_>, mut own: Map<String, Value>) {
    let Some(name) = text(own.remove("name")) else {
        return;
    };
    let here = Some(name.as_str());
    let image = text(own.remove("image")).unwrap_or_default();
    // What the server writes when nobody does depends on the tag.
    let tag = image.rsplit('/').next().unwrap_or_default();
    let moves = !tag.contains('@') && (!tag.contains(':') || tag.ends_with(":latest"));
    let pull = if moves { "Always" } else { "IfNotPresent" };
    if own.get("imagePullPolicy").and_then(Value::as_str) == Some(pull) {
        own.remove("imagePullPolicy");
    }
    facts.put(Field::Container, here, None, Worth::There(image.clone()));
    facts.put(Field::Image, here, None, Worth::Shown(image));
    for (key, field) in [("command", Field::Command), ("args", Field::Arguments)] {
        if let Some(value) = own
            .remove(key)
            .filter(|own| own != &Value::Array(Vec::new()))
        {
            let worth = facts.hidden(&value);
            facts.put(field, here, None, worth);
        }
    }
    for mut variable in list(own.remove("env")) {
        if let Some(name) = text(variable.remove("name")) {
            let worth = value_of(facts, variable);
            facts.put(Field::Variable, here, Some(&name), worth);
        }
    }
    for mut source in list(own.remove("envFrom")) {
        let prefix = text(source.remove("prefix")).unwrap_or_default();
        for (key, kind) in [("configMapRef", "ConfigMap"), ("secretRef", "Secret")] {
            if let Some(name) = text(map(source.remove(key)).remove("name")) {
                let base = super::rules::base_name(&name).to_string();
                let about = format!(
                    "{kind} {base}{}",
                    if prefix.is_empty() { "" } else { " · " }
                );
                let about = format!("{about}{prefix}");
                let worth = reference(kind, name, None);
                facts.put(Field::VariablesFrom, here, Some(&about), worth);
            }
        }
    }
    resources(facts, here, map(own.remove("resources")));
    for mut own in list(own.remove("ports")) {
        let Some(number) = port(own.remove("containerPort")) else {
            continue;
        };
        let name = text(own.remove("name")).unwrap_or_else(|| number.clone());
        let shown = Worth::Shown(with_protocol(number, own.remove("protocol")));
        facts.put(Field::Port, here, Some(&name), shown);
        facts.leaves(Field::NetworkPath, here, &format!("ports[{name}]"), own);
    }
    for mut mount in list(own.remove("volumeMounts")) {
        let Some(path) = text(mount.remove("mountPath")) else {
            continue;
        };
        let volume = text(mount.remove("name")).unwrap_or_default();
        let part = text(mount.remove("subPath"));
        let shown = part.map_or(volume.clone(), |part| format!("{volume} · {part}"));
        facts.put(Field::Mount, here, Some(&path), Worth::Shown(shown));
        facts.leaves(Field::VolumePath, here, &path, mount);
    }
    facts.leaves(Field::Path, here, "", own);
}

/// What a variable is: a text somebody typed, or where it comes from.
fn value_of(facts: &Facts<'_>, mut variable: Map<String, Value>) -> Worth {
    let mut from = map(variable.remove("valueFrom"));
    for (key, kind) in [("secretKeyRef", "Secret"), ("configMapKeyRef", "ConfigMap")] {
        let mut source = map(from.remove(key));
        if let Some(name) = text(source.remove("name")) {
            return reference(kind, name, text(source.remove("key")));
        }
    }
    for (key, member) in [("fieldRef", "fieldPath"), ("resourceFieldRef", "resource")] {
        if let Some(field) = text(map(from.remove(key)).remove(member)) {
            return Worth::Shown(field);
        }
    }
    if !from.is_empty() {
        return facts.hidden(&Value::Object(from));
    }
    // No value is an empty one.
    let value = variable.remove("value").filter(|own| !own.is_null());
    facts.hidden(&value.unwrap_or_else(|| Value::String(String::new())))
}

fn resources(facts: &mut Facts<'_>, here: Option<&str>, mut own: Map<String, Value>) {
    for (part, cpu, memory) in [
        ("requests", Field::CpuRequest, Field::MemoryRequest),
        ("limits", Field::CpuLimit, Field::MemoryLimit),
    ] {
        for (name, value) in map(own.remove(part)) {
            let worth = Worth::Quantity(compact(&value));
            match name.as_str() {
                "cpu" => facts.put(cpu, here, None, worth),
                "memory" => facts.put(memory, here, None, worth),
                _ => {
                    let path = format!("resources.{part}.{name}");
                    facts.put(Field::Resource, here, Some(&path), worth);
                }
            }
        }
    }
    facts.leaves(Field::Resource, here, "resources", own);
}

fn volume(facts: &mut Facts<'_>, mut own: Map<String, Value>) {
    let Some(name) = text(own.remove("name")) else {
        return;
    };
    let Some((kind, source)) = own.into_iter().next() else {
        return;
    };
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
    facts.put(Field::Volume, None, Some(&name), worth);
    facts.leaves(Field::VolumePath, None, &name, source);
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
    facts.put(Field::ServiceType, None, None, Worth::Shown(kind));
    // The cluster gives the addresses and the node ports: only "no address" is a choice.
    if spec.get("clusterIP").and_then(Value::as_str) != Some("None") {
        spec.remove("clusterIP");
    }
    for given in ["clusterIPs", "ipFamilies", "healthCheckNodePort"] {
        spec.remove(given);
    }
    let selector = map(spec.remove("selector"));
    if !selector.is_empty() {
        let labels: Vec<String> = selector
            .iter()
            .filter(|(key, _)| !is_tool_label(key))
            .map(|(key, value)| format!("{key}={}", compact(value)))
            .collect();
        facts.put(Field::Selector, None, None, Worth::Shown(labels.join(", ")));
    }
    for mut own in list(spec.remove("ports")) {
        let Some(number) = port(own.remove("port")) else {
            continue;
        };
        let name = text(own.remove("name")).unwrap_or_else(|| number.clone());
        own.remove("nodePort");
        let shown = match port(own.remove("targetPort")) {
            Some(target) if target != number => format!("{number} → {target}"),
            _ => number,
        };
        let shown = Worth::Shown(with_protocol(shown, own.remove("protocol")));
        facts.put(Field::Port, None, Some(&name), shown);
        facts.leaves(Field::NetworkPath, None, &format!("ports[{name}]"), own);
    }
    facts.leaves(Field::NetworkPath, None, "", spec);
}

/// `service:port`, or the kind and the name of another object.
fn backend(value: Option<Value>) -> Worth {
    let mut own = map(value);
    let mut service = map(own.remove("service"));
    if let Some(name) = text(service.remove("name")) {
        let mut port = map(service.remove("port"));
        let port = port.remove("number").or_else(|| port.remove("name"));
        return reference("Service", name, port.map(|own| compact(&own)));
    }
    let mut resource = map(own.remove("resource"));
    let kind = text(resource.remove("kind")).unwrap_or_default();
    reference(
        &kind,
        text(resource.remove("name")).unwrap_or_default(),
        None,
    )
}

fn ingress(facts: &mut Facts<'_>, mut spec: Map<String, Value>) {
    if let Some(class) = text(spec.remove("ingressClassName")) {
        facts.put(Field::IngressClass, None, None, Worth::Shown(class));
    }
    if let Some(default) = spec.remove("defaultBackend") {
        facts.put(Field::Route, None, Some("*"), backend(Some(default)));
    }
    let mut hosts = Vec::new();
    let mut rules = Vec::new();
    for mut rule in list(spec.remove("rules")) {
        let host = text(rule.remove("host")).unwrap_or_else(|| "*".to_string());
        hosts.push(host.clone());
        rules.push((host, list(map(rule.remove("http")).remove("paths"))));
    }
    // The hosts are said once: a path needs its host only when the hosts have other paths.
    let alike = rules.windows(2).all(|pair| pair[0].1 == pair[1].1);
    for (host, paths) in rules {
        for mut own in paths {
            let path = text(own.remove("path")).unwrap_or_else(|| "/".to_string());
            let name = if alike { path } else { format!("{host}{path}") };
            facts.put(
                Field::Route,
                None,
                Some(&name),
                backend(own.remove("backend")),
            );
            facts.leaves(Field::NetworkPath, None, &name, own);
        }
    }
    let joined = |mut names: Vec<String>| {
        names.sort();
        names.dedup();
        names.join(", ")
    };
    if !hosts.is_empty() {
        facts.put(Field::Hosts, None, None, Worth::Shown(joined(hosts)));
    }
    let secrets: Vec<String> = list(spec.remove("tls"))
        .into_iter()
        .filter_map(|mut own| text(own.remove("secretName")))
        .collect();
    if !secrets.is_empty() {
        let shown = Worth::Shown(joined(secrets));
        facts.put(Field::Certificates, None, None, shown);
    }
    facts.leaves(Field::NetworkPath, None, "", spec);
}

// ---------------------------------------------------------------- the configuration

fn config_map(facts: &mut Facts<'_>, mut object: Map<String, Value>) {
    for part in ["data", "binaryData"] {
        for (key, value) in map(object.remove(part)) {
            let worth = facts.hidden(&value);
            facts.put(Field::Key, None, Some(&key), worth);
        }
    }
    if object.remove("immutable") == Some(Value::Bool(true)) {
        let shown = Worth::Shown("true".to_string());
        facts.put(Field::Path, None, Some("immutable"), shown);
    }
}

fn external_secret(facts: &mut Facts<'_>, own_name: &str, mut spec: Map<String, Value>) {
    let mut store = map(spec.remove("secretStoreRef"));
    if let Some(name) = text(store.remove("name")) {
        let kind = text(store.remove("kind")).unwrap_or_else(|| "SecretStore".to_string());
        facts.put(Field::Store, None, None, reference(&kind, name, None));
    }
    for mut own in list(spec.remove("data")) {
        let Some(key) = text(own.remove("secretKey")) else {
            continue;
        };
        let mut remote = map(own.remove("remoteRef"));
        if let Some(name) = text(remote.remove("key")) {
            let worth = reference("", name, text(remote.remove("property")));
            facts.put(Field::RemoteKey, None, Some(&key), worth);
        }
        facts.leaves(Field::Path, None, &format!("data[{key}]"), remote);
        facts.leaves(Field::Path, None, &format!("data[{key}]"), own);
    }
    if let Some(from) = spec
        .remove("dataFrom")
        .filter(|own| own != &Value::Array(Vec::new()))
    {
        let shown = Worth::Shown(compact(&from));
        facts.put(Field::RemoteKey, None, Some("dataFrom"), shown);
    }
    if let Some(Value::Object(target)) = spec.get_mut("target")
        && target.get("name").and_then(Value::as_str) == Some(own_name)
    {
        // What it is without a name.
        target.remove("name");
    }
    facts.leaves(Field::Path, None, "", spec);
}
