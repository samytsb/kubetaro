//! The sanitizer of a full object read for the detail of the generic browser: applied as
//! soon as the object is parsed, before it leaves the I/O side.
//!
//! - `metadata.managedFields` is dropped;
//! - annotations outside the allowlist are dropped (so is
//!   `kubectl.kubernetes.io/last-applied-configuration`);
//! - a Secret, or any object read in metadata form, keeps only `apiVersion`, `kind`
//!   and `metadata`: never `data` or `stringData`.

use serde_json::Value;

use crate::model::meta::is_allowed_annotation;

/// Sanitizes `object` in place (see the module documentation).
pub fn sanitize_object(object: &mut Value, metadata_only: bool) {
    let is_secret = object.get("kind").and_then(Value::as_str) == Some("Secret");
    if let Value::Object(fields) = object {
        if metadata_only || is_secret {
            fields.retain(|name, _| matches!(name.as_str(), "apiVersion" | "kind" | "metadata"));
        }
        if let Some(Value::Object(metadata)) = fields.get_mut("metadata") {
            metadata.remove("managedFields");
            if let Some(Value::Object(annotations)) = metadata.get_mut("annotations") {
                annotations.retain(|key, _| is_allowed_annotation(key));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_managed_fields_and_secret_data_are_dropped() {
        let mut secret = serde_json::json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": "db", "managedFields": [{"manager": "kubectl"}],
                "annotations": {
                    "kubectl.kubernetes.io/last-applied-configuration": "{\"data\":{\"password\":\"c2VjcmV0\"}}",
                    "kubernetes.io/description": "database"
                }},
            "data": {"password": "c2VjcmV0"}, "stringData": {"token": "x"}, "type": "Opaque"
        });
        sanitize_object(&mut secret, false);
        let text = secret.to_string();
        assert!(!text.contains("c2VjcmV0"), "{text}");
        assert!(!text.contains("managedFields"), "{text}");
        assert!(!text.contains("last-applied"), "{text}");
        assert!(text.contains("database"), "{text}");
        assert!(secret.get("type").is_none());

        let mut deployment = serde_json::json!({
            "kind": "Deployment", "metadata": {"name": "web"}, "spec": {"replicas": 3}
        });
        sanitize_object(&mut deployment, false);
        assert_eq!(
            deployment.pointer("/spec/replicas"),
            Some(&serde_json::json!(3))
        );
    }
}
