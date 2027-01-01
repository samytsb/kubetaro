//! The reading of one side: its namespace, one LIST of each kind, and nothing else.
//!
//! - The limits are the ones of the page of the upgrade: 40 pages of 500 objects, 64 MiB for a
//!   page, 60 s for a list.
//! - **No Secret is read**: their list is asked as a `Table`, without their metadata, so that
//!   neither a value nor the annotation that can hold one ever comes. The releases of Helm come
//!   from the labels of its Secrets, in metadata form; their charts, from the objects of both
//!   sides ([`super::compare`]).
//! - **One refusal is one kind less**: the others are compared.

use std::collections::{BTreeMap, BTreeSet};

use http::{HeaderValue, StatusCode, header};
use kd_api::compare::{ComparedField, ComparedKind, GapWhy};
use serde::Deserialize;
use serde_json::Value;

use super::facts::{Facts, Marks, Part, Worth};
use super::reduce::{Reduced, Scaler, reduce};
use super::rules::{Owner, is_own_secret};
use crate::live::ApiTransport;
use crate::overview::probe::percent_encode;
use crate::upgrade::{Form, LIST_DEADLINE, Page, pages};

/// What one side has. `Debug` counts: it holds what a cluster holds.
#[derive(Default)]
pub struct SideRead {
    /// Its namespace exists, as far as it can be told.
    pub(super) exists: bool,
    /// Something of it could be read.
    pub(super) answered: bool,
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
/// ExternalSecrets the cluster serves; `Ok(None)`: it has none, `Err`: the app cannot read them.
pub async fn read_side(
    transport: &dyn ApiTransport,
    namespace: &str,
    store_version: Result<Option<&str>, GapWhy>,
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
            Ok(Some(version)) => {
                let group = format!("external-secrets.io/{version}");
                whole(ComparedKind::ExternalSecret, of(&group, "externalsecrets")).await
            }
            // Nobody is asked.
            Ok(None) => (ComparedKind::ExternalSecret, Ok(Vec::new())),
            Err(why) => (ComparedKind::ExternalSecret, Err(why)),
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
    let asked = |kind: ComparedKind| {
        kind != ComparedKind::ExternalSecret || matches!(store_version, Ok(Some(_)))
    };
    let mut side = SideRead {
        exists: true,
        answered: scalers.is_ok(),
        kinds: BTreeMap::from([a, b, c, d, e, f, g, external]),
        scalers: scalers.as_ref().err().copied(),
    };
    side.kinds.insert(ComparedKind::Secret, secrets);
    side.kinds.insert(ComparedKind::Release, releases);
    let mut kinds = side.kinds.iter();
    side.answered |= kinds.any(|(kind, read)| read.is_ok() && asked(*kind));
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

/// A Secret: its name, its type, and how old it is.
type SecretRow = (String, String, String);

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
    let age = at("Age").unwrap_or(3);
    let cell = |row: &Row, at: usize| {
        let text = row.cells.get(at).and_then(Value::as_str);
        text.unwrap_or_default().to_string()
    };
    let rows = table.rows.unwrap_or_default();
    let named = rows
        .iter()
        .map(|row| (cell(row, name), cell(row, kind), cell(row, age)));
    Some((
        named.filter(|(name, ..)| !name.is_empty()).collect(),
        table.metadata.next.filter(|token| !token.is_empty()),
    ))
}

/// The seconds of an age as the server writes it: `5d`, `3h20m`, `45s`.
fn seconds(age: &str) -> Option<i64> {
    let mut total: i64 = 0;
    let mut number: i64 = 0;
    for own in age.chars() {
        let unit = match own {
            's' => 1,
            'm' => 60,
            'h' => 3_600,
            'd' => 86_400,
            'y' => 365 * 86_400,
            digit => {
                let digit = i64::from(digit.to_digit(10)?);
                number = number.checked_mul(10)?.checked_add(digit)?;
                continue;
            }
        };
        total = total.checked_add(number.checked_mul(unit)?)?;
        number = 0;
    }
    (!age.is_empty()).then_some(total)
}

async fn secrets(
    transport: &dyn ApiTransport,
    path: &str,
    marks: &Marks,
) -> Result<Vec<Reduced>, GapWhy> {
    let keep = |(name, kind, age): SecretRow| {
        if is_own_secret(&kind) {
            return None;
        }
        let mut facts = Facts::new(marks, Owner::default());
        let shown = Worth::Shown(kind.clone());
        facts.put(Part::of(ComparedField::SecretType), None, shown);
        Some(Reduced {
            name,
            facts: facts.held,
            detail: Some(kind),
            // Which one is the newest is all that is asked of it.
            created: seconds(&age).map(|own| -own),
            ..Reduced::default()
        })
    };
    let query = "&includeObject=None";
    pages(transport, path, query, Form::Table, read_table, keep).await
}

/// The releases of Helm that are there, by name only.
async fn releases(transport: &dyn ApiTransport, path: &str) -> Result<Vec<Reduced>, GapWhy> {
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
    let names: BTreeSet<String> = names.into_iter().collect();
    let release = |name| Reduced {
        name,
        ..Reduced::default()
    };
    Ok(names.into_iter().map(release).collect())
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
    for (about, fact) in &mut target.facts {
        if about.field == ComparedField::Replicas {
            fact.worth = Worth::Range(scaler.min, scaler.max);
        }
    }
}
