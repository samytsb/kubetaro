//! The hooks of the "Stockage" group: severity from the `Status` cell, the summary of
//! claims, volumes and classes, and their relations (claim and volume, class, Pods
//! that mount a claim, the volumes and claims of a class among the loaded rows).

use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindList, RelatedObject, ResourceId,
    ResourceKind, SummaryField,
};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_core::kinds::{RelationContext, RowCells, builtin_kinds, enricher_for};
use kd_core::model::{PodIndex, StateFixture};
use kd_core::resources::sanitize_object;
use serde_json::json;

fn kinds() -> KindList {
    KindList {
        kinds: builtin_kinds(),
        discovered_at: None,
        failure: None,
        namespaces: None,
    }
}

fn kind_of(plural: &str) -> ResourceKind {
    builtin_kinds()
        .into_iter()
        .find(|kind| kind.plural == plural)
        .expect("a builtin kind")
}

fn severity(plural: &str, status: &str) -> Severity {
    let columns: Vec<ColumnDef> = ["Name", "Status"]
        .into_iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect();
    let cells = vec![
        CellValue::Text("x".to_string()),
        CellValue::Text(status.to_string()),
    ];
    let kind = kind_of(plural);
    enricher_for(&kind).severity(
        &kind,
        RowCells {
            columns: &columns,
            cells: &cells,
            now: None,
        },
    )
}

fn field_values(fields: &[SummaryField]) -> Vec<(&str, &str)> {
    fields
        .iter()
        .map(|field| (field.label.as_str(), field.value.as_str()))
        .collect()
}

fn labels(relations: &[RelatedObject]) -> Vec<(String, String, bool)> {
    relations
        .iter()
        .map(|related| {
            (
                related.label.clone().unwrap_or_default(),
                format!("{}:{}", related.kind_name, related.name),
                related.key.is_some(),
            )
        })
        .collect()
}

/// A row of the claim or volume table, cells in the order of the preferred columns.
fn row(plural: &str, namespace: Option<&str>, name: &str, cells: &[&str]) -> GenericRow {
    GenericRow {
        key: ObjectKey {
            kind: Kind::Resource(ResourceId::of("", plural)),
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
        },
        uid: None,
        resource_version: None,
        cells: cells
            .iter()
            .map(|text| CellValue::Text((*text).to_string()))
            .collect(),
        primary_cells: 7,
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    }
}

#[test]
fn claims_and_volumes_get_a_severity_from_their_status() {
    let claims = "persistentvolumeclaims";
    assert_eq!(severity(claims, "Bound"), Severity::Healthy);
    assert_eq!(severity(claims, "Pending"), Severity::Progressing);
    assert_eq!(severity(claims, "Lost"), Severity::Failing);
    let volumes = "persistentvolumes";
    assert_eq!(severity(volumes, "Available"), Severity::Healthy);
    assert_eq!(severity(volumes, "Released"), Severity::Warning);
    assert_eq!(severity(volumes, "Failed"), Severity::Failing);
    assert_eq!(severity("storageclasses", ""), Severity::Healthy);
}

#[test]
fn summaries_read_the_spec_and_status() {
    let claim = json!({
        "metadata": {"name": "data-db-0", "namespace": "shop"},
        "spec": {
            "accessModes": ["ReadWriteOnce"], "storageClassName": "fast-ssd",
            "resources": {"requests": {"storage": "8Gi"}}, "volumeName": "pvc-1",
            "volumeMode": "Filesystem"
        },
        "status": {"phase": "Bound", "capacity": {"storage": "10Gi"},
            "accessModes": ["ReadWriteOnce", "ReadOnlyMany"]}
    });
    let kind = kind_of("persistentvolumeclaims");
    let fields = enricher_for(&kind).summary_fields(&kind, &claim);
    let values = field_values(&fields);
    assert!(values.contains(&("kinds.field.volume_phase", "Bound")));
    assert!(values.contains(&("kinds.field.storage_capacity", "10Gi")));
    assert!(values.contains(&("kinds.field.storage_requested", "8Gi")));
    assert!(values.contains(&("kinds.field.access_modes", "ReadWriteOnce, ReadOnlyMany")));

    let volume = json!({
        "metadata": {"name": "pvc-1"},
        "spec": {
            "capacity": {"storage": "10Gi"}, "persistentVolumeReclaimPolicy": "Retain",
            "claimRef": {"namespace": "shop", "name": "data-db-0"},
            "csi": {"driver": "ebs.csi.aws.com", "volumeHandle": "vol-1"}
        },
        "status": {"phase": "Released"}
    });
    let kind = kind_of("persistentvolumes");
    let fields = enricher_for(&kind).summary_fields(&kind, &volume);
    let values = field_values(&fields);
    assert!(values.contains(&("kinds.field.bound_claim", "shop/data-db-0")));
    assert!(values.contains(&("kinds.field.reclaim_policy", "Retain")));
    assert!(values.contains(&("kinds.field.volume_source", "csi (ebs.csi.aws.com)")));

    // The default-class annotation survives the sanitizer; the last-applied one not.
    let mut class = json!({
        "kind": "StorageClass",
        "metadata": {"name": "standard", "annotations": {
            "storageclass.kubernetes.io/is-default-class": "true",
            "kubectl.kubernetes.io/last-applied-configuration": "{}"
        }},
        "provisioner": "rancher.io/local-path"
    });
    sanitize_object(&mut class, false);
    assert!(!class.to_string().contains("last-applied"));
    let kind = kind_of("storageclasses");
    let fields = enricher_for(&kind).summary_fields(&kind, &class);
    let values = field_values(&fields);
    assert!(values.contains(&("kinds.field.provisioner", "rancher.io/local-path")));
    assert!(values.contains(&("kinds.field.default_class", "true")));
    assert!(values.contains(&("kinds.field.reclaim_policy", "Delete")));
    assert!(values.contains(&("kinds.field.volume_binding_mode", "Immediate")));
    assert!(values.contains(&("kinds.field.allow_volume_expansion", "false")));
}

#[test]
fn claims_volumes_and_classes_link_each_other_and_their_pods() {
    let fixture: StateFixture = serde_json::from_value(json!({
        "pods": [
            {"meta": {"name": "db-0", "namespace": "shop"}, "pvc_claims": ["data-db-0"]},
            {"meta": {"name": "web-0", "namespace": "shop"}}
        ]
    }))
    .expect("a fixture");
    let state = fixture.into_state();
    let pods = PodIndex::from_state(&state);
    let kinds = kinds();
    let rows = vec![
        // Name, Status, Volume, Capacity, Access Modes, StorageClass, Age.
        row(
            "persistentvolumeclaims",
            Some("shop"),
            "data-db-0",
            &["data-db-0", "Bound", "pvc-1", "10Gi", "RWO", "fast-ssd", ""],
        ),
        row(
            "persistentvolumeclaims",
            Some("shop"),
            "cache",
            &["cache", "Bound", "pvc-2", "1Gi", "RWO", "standard", ""],
        ),
        // Name, Status, Claim, Capacity, Access Modes, Reclaim Policy, StorageClass.
        row(
            "persistentvolumes",
            None,
            "pvc-1",
            &[
                "pvc-1",
                "Bound",
                "shop/data-db-0",
                "10Gi",
                "RWO",
                "Retain",
                "fast-ssd",
            ],
        ),
    ];
    let context = RelationContext {
        state: &state,
        pods: &pods,
        kinds: &kinds,
        rows: &rows,
    };

    let claim = json!({
        "metadata": {"name": "data-db-0", "namespace": "shop"},
        "spec": {"volumeName": "pvc-1", "storageClassName": "fast-ssd"}
    });
    let kind = kind_of("persistentvolumeclaims");
    let found = labels(&enricher_for(&kind).relations(&kind, &claim, &context));
    assert_eq!(
        found,
        vec![
            (
                "kinds.relation.bound_volume".to_string(),
                "PersistentVolume:pvc-1".to_string(),
                true
            ),
            (
                "kinds.relation.storage_class".to_string(),
                "StorageClass:fast-ssd".to_string(),
                true
            ),
            (
                "kinds.relation.mounted_by".to_string(),
                "Pod:db-0".to_string(),
                true
            ),
        ]
    );

    let volume = json!({
        "metadata": {"name": "pvc-1"},
        "spec": {"claimRef": {"namespace": "shop", "name": "data-db-0"}},
        "status": {"phase": "Bound"}
    });
    let kind = kind_of("persistentvolumes");
    let found = labels(&enricher_for(&kind).relations(&kind, &volume, &context));
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].1, "PersistentVolumeClaim:data-db-0");
    assert_eq!(found[1].1, "Pod:db-0");

    let class = json!({"metadata": {"name": "fast-ssd"}});
    let kind = kind_of("storageclasses");
    let found = labels(&enricher_for(&kind).relations(&kind, &class, &context));
    assert_eq!(
        found
            .iter()
            .map(|(_, name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["PersistentVolume:pvc-1", "PersistentVolumeClaim:data-db-0"]
    );
}
