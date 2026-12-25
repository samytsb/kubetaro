//! The YAML to copy (M15): the `resources` of the containers that change, whole, as the
//! workload has them. The Pods the app holds do not say enough for that: a GPU is not kept,
//! and a container added as they were made is not in the workload.

use kd_api::sizing::{
    SizedAmount, SizedKind, SizingLine, SizingOpen, SizingUnreadable, WorkloadSizing, cpu_quantity,
    memory_quantity,
};
use kd_api::{Code, ObjectKey};
use serde_json::{Map, Value, json};

use crate::confirmed::{MAX_OBJECT_BYTES, WriteObject, read_json};
use crate::live::ApiTransport;
use crate::rollout::argo_cd;
use crate::yaml::tab_text;

/// The part of a workload the YAML is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    /// Its `initContainers`: their names and their `resources`.
    starting: Vec<(String, Value)>,
    /// Its `containers`.
    running: Vec<(String, Value)>,
    /// Argo CD manages it.
    argo_cd: bool,
}

impl Template {
    fn of(workload: &Value) -> Template {
        let list = |name: &str| {
            workload
                .pointer(&format!("/spec/template/spec/{name}"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|container| {
                    let name = container.get("name")?.as_str()?.to_string();
                    let resources = container.get("resources").cloned().unwrap_or(json!({}));
                    Some((name, resources))
                })
                .collect()
        };
        Template {
            starting: list("initContainers"),
            running: list("containers"),
            argo_cd: argo_cd(workload).is_some(),
        }
    }

    fn has(&self, container: &str) -> bool {
        self.starting
            .iter()
            .chain(&self.running)
            .any(|(name, _)| name == container)
    }
}

/// Reads the workload `key` once.
pub async fn read_template(
    transport: &dyn ApiTransport,
    kind: SizedKind,
    key: &ObjectKey,
) -> Result<Template, SizingUnreadable> {
    let object = WriteObject {
        group: "apps".to_string(),
        version: "v1".to_string(),
        plural: kind.plural().to_string(),
        namespace: key.namespace.clone(),
        name: key.name.clone(),
        uid: String::new(),
        kind_name: kind.as_str().to_string(),
    };
    let path = object.path().ok_or(SizingUnreadable::Failed)?;
    match read_json(transport, &object, &path, MAX_OBJECT_BYTES).await {
        Ok(workload) => Ok(Template::of(&workload)),
        Err(refused) => Err(match refused.code {
            Code::WriteForbidden => SizingUnreadable::Forbidden,
            Code::WriteNotFound => SizingUnreadable::Gone,
            _ => SizingUnreadable::Failed,
        }),
    }
}

/// What the page shows of the unfolded `row`; `read`: `None` while it is read.
pub fn open_row(
    row: &WorkloadSizing,
    read: Option<&Result<Template, SizingUnreadable>>,
) -> SizingOpen {
    let mut open = SizingOpen {
        key: row.key.clone(),
        reading: read.is_none(),
        yaml: Vec::new(),
        added: Vec::new(),
        argo_cd: false,
        failed: None,
    };
    match read {
        None => {}
        Some(Err(why)) => open.failed = Some(*why),
        Some(Ok(template)) => {
            open.argo_cd = template.argo_cd;
            open.added = row
                .containers
                .iter()
                .filter(|container| !template.has(&container.name))
                .map(|container| container.name.clone())
                .collect();
            for (list, containers) in [
                ("initContainers", &template.starting),
                ("containers", &template.running),
            ] {
                write_list(&mut open.yaml, list, containers, row);
            }
        }
    }
    open
}

/// Writes the containers of one list that change, under its name.
fn write_list(
    out: &mut Vec<SizingLine>,
    list: &str,
    containers: &[(String, Value)],
    row: &WorkloadSizing,
) {
    let changing: Vec<_> = containers
        .iter()
        .filter_map(|(name, resources)| {
            let sized = row.containers.iter().find(|own| own.name == *name)?;
            sized.changes().then_some((name, resources, sized))
        })
        .collect();
    if changing.is_empty() {
        return;
    }
    let mut line = |text: String, changed: bool| out.push(SizingLine { text, changed });
    line(format!("{list}:"), false);
    for (name, resources, sized) in changing {
        line(format!("  - {}", pair("name", &json!(name))), false);
        line("    resources:".to_string(), false);
        for (part, of) in [
            ("requests", new_request as fn(&SizedAmount) -> Option<u32>),
            ("limits", new_limit),
        ] {
            let proposed = [
                ("cpu", of(&sized.cpu).map(cpu_quantity)),
                ("memory", of(&sized.memory).map(memory_quantity)),
            ];
            let mut asked = match resources.get(part) {
                Some(Value::Object(asked)) => asked.clone(),
                _ => Map::new(),
            };
            for (resource, value) in &proposed {
                if let Some(value) = value {
                    asked.insert((*resource).to_string(), json!(value));
                }
            }
            if asked.is_empty() {
                continue;
            }
            line(format!("      {part}:"), false);
            for (resource, value) in &asked {
                let changed = proposed
                    .iter()
                    .any(|(changed, value)| changed == resource && value.is_some());
                line(format!("        {}", pair(resource, value)), changed);
            }
        }
        // `claims`: the devices it asks for.
        let others = resources.as_object().into_iter().flatten();
        for (part, value) in others.filter(|(part, _)| *part != "requests" && *part != "limits") {
            for text in tab_text(&json!({ part.as_str(): value })).as_str().lines() {
                line(format!("      {text}"), false);
            }
        }
    }
}

fn new_request(amount: &SizedAmount) -> Option<u32> {
    amount.new_request
}

fn new_limit(amount: &SizedAmount) -> Option<u32> {
    amount.new_limit
}

/// `key: value` as the YAML tab writes it, but for a quantity with a unit (`200m`, `2Gi`): it
/// has no quotes, as people write it.
fn pair(key: &str, value: &Value) -> String {
    if let Value::String(text) = value
        && has_unit(text)
    {
        return format!("{}: {text}", key_text(key));
    }
    tab_text(&json!({ key: value }))
        .as_str()
        .trim_end()
        .to_string()
}

/// `key` as the YAML tab writes it.
fn key_text(key: &str) -> String {
    let text = tab_text(&json!({ key: null }));
    text.as_str()
        .trim_end()
        .trim_end_matches(": null")
        .to_string()
}

/// Whether `text` is a whole number and a unit: YAML then never reads it as a number.
fn has_unit(text: &str) -> bool {
    let unit = text.trim_start_matches(|letter: char| letter.is_ascii_digit());
    unit.len() < text.len() && ["m", "k", "M", "G", "T", "Ki", "Mi", "Gi", "Ti"].contains(&unit)
}
