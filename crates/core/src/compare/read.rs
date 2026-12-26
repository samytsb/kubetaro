//! The reading of one side: its namespace, one LIST of each kind, and nothing else.
//!
//! - The limits are the ones of the page of the upgrade: 40 pages of 500 objects, 64 MiB for a
//!   page, 60 s for a list.
//! - **No Secret is read**: their list is asked as a `Table`, without their metadata, so that
//!   neither a value nor the annotation that can hold one ever comes. The releases of Helm come
//!   from the labels of its Secrets, in metadata form.
//! - **One refusal is one kind less**: the others are compared.

use std::collections::{BTreeMap, BTreeSet};

use http::{HeaderValue, StatusCode, header};
use kd_api::compare::{ComparedField, ComparedKind, GapWhy};
use serde::Deserialize;
use serde_json::Value;

use super::facts::{Facts, Marks, Worth};
use super::reduce::{Reduced, Scaler, reduce};
use super::rules::is_own_secret;
use crate::live::ApiTransport;
use crate::overview::probe::percent_encode;
use crate::upgrade::{Form, LIST_DEADLINE, Page, pages};

/// What one side has. `Debug` counts: it holds what a cluster holds.
#[derive(Default)]
pub struct SideRead {
    /// Its namespace exists, as far as it can be told.
    pub(super) exists: bool,
    pub(super) kinds: BTreeMap<ComparedKind, Result<Vec<Reduced>, GapWhy>>,
    pub(super) scalers: Option<GapWhy>,
}

impl std::fmt::Debug for SideRead {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let read = self.kinds.values().filter(|own| own.is_ok()).count();
        write!(formatter, "SideRead({read} kinds)")
    }
}

/// Reads what the page compares in `namespace`. `store_version` is the version of the
/// ExternalSecrets the cluster serves; `None`: it has none.
pub async fn read_side(
    transport: &dyn ApiTransport,
    namespace: &str,
    store_version: Option<&str>,
    marks: &Marks,
) -> SideRead {
    if !exists(transport, namespace).await {
        return SideRead::default();
    }
    let place = percent_encode(namespace);
    let core = |plural: &str| format!("/api/v1/namespaces/{place}/{plural}");
    let of = |group: &str, plural: &str| format!("/apis/{group}/namespaces/{place}/{plural}");
    let whole = |kind: ComparedKind, path: String| async move {
        let keep = |object: Value| reduce(kind, object, marks);
        let read = pages(transport, &path, "", Form::Whole, Page::<Value>::read, keep).await;
        (kind, read)
    };
    let external = async {
        match store_version {
            Some(version) => {
                let group = format!("external-secrets.io/{version}");
                whole(ComparedKind::ExternalSecret, of(&group, "externalsecrets")).await
            }
            None => (ComparedKind::ExternalSecret, Ok(Vec::new())),
        }
    };
    let scalers_path = of("autoscaling/v2", "horizontalpodautoscalers");
    let secrets_path = core("secrets");
    let (a, b, c, d, e, f, g, external, secrets, releases, scalers) = tokio::join!(
        whole(ComparedKind::Deployment, of("apps/v1", "deployments")),
        whole(ComparedKind::StatefulSet, of("apps/v1", "statefulsets")),
        whole(ComparedKind::DaemonSet, of("apps/v1", "daemonsets")),
        whole(ComparedKind::CronJob, of("batch/v1", "cronjobs")),
        whole(
            ComparedKind::Ingress,
            of("networking.k8s.io/v1", "ingresses")
        ),
        whole(ComparedKind::Service, core("services")),
        whole(ComparedKind::ConfigMap, core("configmaps")),
        external,
        secrets(transport, &secrets_path, marks),
        releases(transport, &secrets_path),
        pages(
            transport,
            &scalers_path,
            "",
            Form::Whole,
            Page::<Value>::read,
            Scaler::of
        ),
    );
    let mut side = SideRead {
        exists: true,
        kinds: BTreeMap::from([a, b, c, d, e, f, g, external]),
        scalers: scalers.as_ref().err().copied(),
    };
    side.kinds.insert(ComparedKind::Secret, secrets);
    let releases = releases.map(|names| with_charts(names, &side.kinds, marks));
    side.kinds.insert(ComparedKind::Release, releases);
    for scaler in scalers.unwrap_or_default() {
        scale(&mut side, &scaler);
    }
    side
}

/// Whether the namespace exists. An account that may not read it may still read what is in it.
async fn exists(transport: &dyn ApiTransport, namespace: &str) -> bool {
    let path = format!("/api/v1/namespaces/{}", percent_encode(namespace));
    let request = http::Request::get(path)
        .header(header::ACCEPT, HeaderValue::from_static("application/json"))
        .body(Vec::new());
    let Ok(request) = request else {
        return true;
    };
    match tokio::time::timeout(LIST_DEADLINE, transport.send(request)).await {
        Ok(Ok(response)) => response.status() != StatusCode::NOT_FOUND,
        // The lists say why.
        _ => true,
    }
}

/// One page of the Secrets as the API server draws them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SecretTable {
    kind: String,
    #[serde(default)]
    metadata: TableMeta,
    #[serde(default)]
    column_definitions: Vec<Column>,
    rows: Option<Vec<Row>>,
}

#[derive(Default, Deserialize)]
struct TableMeta {
    #[serde(rename = "continue", default)]
    next: Option<String>,
}

#[derive(Deserialize)]
struct Column {
    name: String,
}

#[derive(Deserialize)]
struct Row {
    #[serde(default)]
    cells: Vec<Value>,
}

/// A Secret: its name and its type.
type SecretRow = (String, String);

/// The Secrets of a page, and the token of the next one.
fn read_table(body: &[u8]) -> Option<(Vec<SecretRow>, Option<String>)> {
    let table: SecretTable = serde_json::from_slice(body).ok()?;
    if table.kind != "Table" {
        return None;
    }
    let at = |name: &str| {
        table
            .column_definitions
            .iter()
            .position(|own| own.name == name)
    };
    // The columns are on the first page only; the server keeps their order.
    let (name, kind) = (at("Name").unwrap_or(0), at("Type").unwrap_or(1));
    let cell = |row: &Row, at: usize| {
        let text = row.cells.get(at).and_then(Value::as_str);
        text.unwrap_or_default().to_string()
    };
    let rows = table.rows.unwrap_or_default();
    let named = rows.iter().map(|row| (cell(row, name), cell(row, kind)));
    Some((
        named.filter(|(name, _)| !name.is_empty()).collect(),
        table.metadata.next.filter(|token| !token.is_empty()),
    ))
}

async fn secrets(
    transport: &dyn ApiTransport,
    path: &str,
    marks: &Marks,
) -> Result<Vec<Reduced>, GapWhy> {
    let keep = |(name, kind): SecretRow| {
        if is_own_secret(&kind) {
            return None;
        }
        let mut facts = Facts::new(marks);
        let shown = Worth::Shown(kind.clone());
        facts.put(ComparedField::SecretType, None, None, shown);
        Some(Reduced {
            name,
            facts: facts.held,
            detail: Some(kind),
            ..Reduced::default()
        })
    };
    let query = "&includeObject=None";
    pages(transport, path, query, Form::Table, read_table, keep).await
}

/// The names of the releases of Helm that are there.
async fn releases(transport: &dyn ApiTransport, path: &str) -> Result<BTreeSet<String>, GapWhy> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(default)]
        metadata: Meta,
    }
    #[derive(Default, Deserialize)]
    struct Meta {
        #[serde(default)]
        labels: BTreeMap<String, String>,
    }
    let query = format!(
        "&labelSelector={}",
        percent_encode("owner=helm,status notin (superseded,uninstalled,uninstalling)"),
    );
    let read = |body: &[u8]| {
        #[derive(Deserialize)]
        struct Kind {
            kind: String,
        }
        // Before anything else is taken from it: a whole Secret could hold a value.
        let kind: Kind = serde_json::from_slice(body).ok()?;
        crate::watch::media::is_metadata_list_kind(Some(&kind.kind))
            .then(|| Page::<Head>::read(body))
            .flatten()
    };
    let keep = |mut head: Head| head.metadata.labels.remove("name");
    let names = pages(transport, path, &query, Form::Metadata, read, keep).await?;
    Ok(names.into_iter().collect())
}

/// The releases with the charts the labels of their objects name: the Secret of a release,
/// which says it too, is not read.
fn with_charts(
    names: BTreeSet<String>,
    kinds: &BTreeMap<ComparedKind, Result<Vec<Reduced>, GapWhy>>,
    marks: &Marks,
) -> Vec<Reduced> {
    let objects = || kinds.values().flatten().flatten();
    let release = |name: String| {
        let mut charts: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (release, chart, version) in objects().filter_map(|own| own.release.as_ref()) {
            if *release == name {
                charts.entry(chart).or_default().insert(version);
            }
        }
        let mut facts = Facts::new(marks);
        for (chart, versions) in &charts {
            let versions: Vec<&str> = versions.iter().copied().collect();
            let shown = Worth::Shown(versions.join(", "));
            facts.put(ComparedField::Chart, None, Some(chart), shown);
        }
        let named: Vec<&str> = charts.keys().copied().collect();
        Reduced {
            name,
            pair: (!named.is_empty()).then(|| named.join("+")),
            facts: facts.held,
            ..Reduced::default()
        }
    };
    names.into_iter().map(release).collect()
}

/// Puts the bounds of `scaler` in place of the number of Pods it chose.
fn scale(side: &mut SideRead, scaler: &Scaler) {
    let kind = match scaler.kind.as_str() {
        "Deployment" => ComparedKind::Deployment,
        "StatefulSet" => ComparedKind::StatefulSet,
        _ => return,
    };
    let Some(Ok(objects)) = side.kinds.get_mut(&kind) else {
        return;
    };
    let target = objects.iter_mut().find(|own| own.name == scaler.name);
    let Some(target) = target else {
        return;
    };
    for (about, worth) in &mut target.facts {
        if about.field == ComparedField::Replicas {
            *worth = Worth::Range(scaler.min, scaler.max);
        }
    }
}
