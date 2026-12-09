//! `status.conditions` of ESO objects (`type`, `status`, `reason`, `message`,
//! `lastTransitionTime`).

use serde::Deserialize;

use super::shared::required;
use crate::model::wire::parse_time;
use crate::model::{Condition, ConditionStatus, DecodeError, Interner, RawMessage};

/// One condition as the API server sends it. Other fields (`observedGeneration`) are
/// skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct WireCondition {
    /// `type`.
    #[serde(rename = "type")]
    pub condition_type: Option<String>,
    /// `status`.
    pub status: Option<String>,
    /// `reason`.
    pub reason: Option<String>,
    /// `message`.
    pub message: Option<String>,
    /// `lastTransitionTime`.
    pub last_transition_time: Option<String>,
}

/// Converts the conditions found at `json_path` (for example `status.conditions`).
pub(super) fn convert_conditions(
    conditions: Vec<WireCondition>,
    json_path: &str,
    interner: &mut Interner,
) -> Result<Vec<Condition>, DecodeError> {
    let mut converted = Vec::with_capacity(conditions.len());
    for (index, condition) in conditions.into_iter().enumerate() {
        let condition_path = format!("{json_path}[{index}]");
        converted.push(convert_condition(condition, &condition_path, interner)?);
    }
    Ok(converted)
}

/// Converts one condition. Its message is kept, sanitized, only when the status is not
/// `True`.
fn convert_condition(
    condition: WireCondition,
    json_path: &str,
    interner: &mut Interner,
) -> Result<Condition, DecodeError> {
    let condition_type = required(condition.condition_type, &format!("{json_path}.type"))?;
    let status = condition_status(condition.status.as_deref(), interner);
    let message = if status == ConditionStatus::True {
        None
    } else {
        condition
            .message
            .as_deref()
            .filter(|message| !message.is_empty())
            .map(RawMessage::sanitized)
    };
    let last_transition_at = match condition.last_transition_time.as_deref() {
        Some(text) => Some(parse_time(
            text,
            &format!("{json_path}.lastTransitionTime"),
        )?),
        None => None,
    };
    Ok(Condition {
        condition_type: interner.intern(&condition_type),
        status,
        reason: interner.intern_opt(condition.reason.as_deref()),
        message,
        last_transition_at,
    })
}

/// Maps a condition `status`; a missing status is `Unknown`, any other text is `Other`.
fn condition_status(status: Option<&str>, interner: &mut Interner) -> ConditionStatus {
    match status {
        Some("True") => ConditionStatus::True,
        Some("False") => ConditionStatus::False,
        Some("Unknown") | None => ConditionStatus::Unknown,
        Some(other) => ConditionStatus::Other(interner.intern(other)),
    }
}

#[cfg(test)]
mod tests {
    use kd_api::Code;

    use super::*;
    use crate::model::Sym;

    fn wire(status: &str, message: &str) -> WireCondition {
        WireCondition {
            condition_type: Some("Ready".to_string()),
            status: Some(status.to_string()),
            reason: Some("SecretSynced".to_string()),
            message: Some(message.to_string()),
            last_transition_time: Some("2026-11-14T08:00:00Z".to_string()),
        }
    }

    #[test]
    fn keeps_the_message_only_when_not_true() {
        let mut interner = Interner::new();
        let conditions = convert_conditions(
            vec![
                wire("True", "secret synced"),
                wire("False", "provider down"),
            ],
            "status.conditions",
            &mut interner,
        )
        .unwrap();
        assert_eq!(conditions[0].status, ConditionStatus::True);
        assert_eq!(conditions[0].message, None);
        assert_eq!(conditions[0].reason, Some(Sym::new("SecretSynced")));
        assert_eq!(conditions[0].last_transition_at, Some(1_794_643_200_000));
        assert_eq!(
            conditions[1].message.as_ref().map(RawMessage::as_str),
            Some("provider down")
        );
    }

    #[test]
    fn unknown_status_goes_to_other() {
        let mut interner = Interner::new();
        let conditions = convert_conditions(vec![wire("Maybe", "")], "c", &mut interner).unwrap();
        assert_eq!(
            conditions[0].status,
            ConditionStatus::Other(Sym::new("Maybe"))
        );
        assert_eq!(conditions[0].message, None);
        let missing = WireCondition {
            condition_type: Some("Ready".to_string()),
            ..WireCondition::default()
        };
        let conditions = convert_conditions(vec![missing], "c", &mut interner).unwrap();
        assert_eq!(conditions[0].status, ConditionStatus::Unknown);
    }

    #[test]
    fn errors_name_the_failing_field() {
        let mut interner = Interner::new();
        let no_type = WireCondition::default();
        let error =
            convert_conditions(vec![no_type], "status.conditions", &mut interner).unwrap_err();
        assert_eq!(error.code, Code::DecodeMissingField);
        assert_eq!(error.json_path, "status.conditions[0].type");

        let mut bad_time = wire("False", "x");
        bad_time.last_transition_time = Some("yesterday".to_string());
        let error = convert_conditions(
            vec![wire("True", ""), bad_time],
            "status.conditions",
            &mut interner,
        )
        .unwrap_err();
        assert_eq!(error.code, Code::DecodeInvalidTimestamp);
        assert_eq!(error.json_path, "status.conditions[1].lastTransitionTime");
    }
}
