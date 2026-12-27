//! What a message of the cluster may not show. KEDA writes the error of a trigger as it got
//! it, and the metadata of a trigger can hold a connection string somebody typed: every value
//! of that metadata is taken out of the messages, then what looks like a secret is.
//!
//! The values are held only while the objects are read; no fact keeps them.

use kd_api::deletion::Said;
use serde_json::Value;

use crate::assistant::redact::redact;
use crate::auth::sanitize::REDACTED;
use crate::issues::issue_message;
use crate::model::text::{REDACTED as MARK, clean_message};
use crate::model::time::parse_rfc3339_millis;
use crate::reach::text;

/// The shortest value taken out: a shorter one is a number or a word of the message.
const MIN_CHARS: usize = 4;

/// The longest number that is a setting (a port, a threshold), not a password.
const MAX_SETTING_DIGITS: usize = 6;

/// What may not be shown.
#[derive(Default)]
pub(super) struct Hidden(Vec<String>);

impl Hidden {
    /// The values of the metadata of `triggers`, and the parts of a connection string.
    pub(super) fn of_triggers(triggers: &[Value]) -> Hidden {
        let mut hidden = Hidden::default();
        for trigger in triggers {
            let Some(metadata) = trigger.get("metadata").and_then(Value::as_object) else {
                continue;
            };
            for value in metadata.values().filter_map(Value::as_str) {
                hidden.add(value);
                // `Endpoint=sb://…;SharedAccessKey=…`, `host=db password=…`.
                for part in value.split([';', ' ', '&', '?']) {
                    hidden.add(part.split_once('=').map_or("", |(_, value)| value));
                }
                // `amqp://user:password@host`.
                let user = value
                    .split_once("://")
                    .and_then(|(_, rest)| rest.rsplit_once('@'))
                    .map(|(user, _)| user);
                if let Some(user) = user {
                    hidden.add(user);
                    hidden.add(user.split_once(':').map_or("", |(_, password)| password));
                }
            }
        }
        // A value inside another one goes after it.
        hidden.0.sort_by_key(|value| std::cmp::Reverse(value.len()));
        hidden.0.dedup();
        hidden
    }

    fn add(&mut self, value: &str) {
        let value = value.trim();
        if value.len() >= MIN_CHARS && !is_setting(value) {
            self.0.push(value.to_string());
        }
    }

    /// `message` as it may be shown, with the marks of every other message ([`clean_message`]);
    /// empty when nothing is left.
    pub(super) fn clean(&self, message: &str) -> String {
        let mut message = message.to_string();
        for value in &self.0 {
            if message.contains(value) {
                message = message.replace(value, REDACTED);
            }
        }
        // Then the passwords that only a label tells (`password=…`).
        let safe = redact(&clean_message(&message)).text;
        issue_message(&safe.replace(REDACTED, MARK)).unwrap_or_default()
    }

    /// What a condition says.
    pub(super) fn said(&self, condition: &Value) -> Said {
        self.words(condition, text(condition, "/type").unwrap_or_default())
            .at(condition, &["lastTransitionTime"])
    }

    /// What an Event says.
    pub(super) fn said_by_event(&self, event: &Value) -> Said {
        self.words(event, "Event".to_string())
            .at(event, &EVENT_TIMES)
    }

    fn words(&self, object: &Value, source: String) -> Said {
        Said {
            source,
            reason: text(object, "/reason").unwrap_or_default(),
            message: self.clean(
                object
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            at: None,
        }
    }
}

/// Whether `value` is a plain setting of a trigger: a threshold, a port, a switch.
fn is_setting(value: &str) -> bool {
    let digits = value.bytes().all(|byte| byte.is_ascii_digit());
    (digits && value.len() <= MAX_SETTING_DIGITS) || matches!(value, "true" | "false")
}

/// Replaces in `object` what somebody typed in the metadata of a trigger of KEDA with
/// `[REDACTED]`, but for the plain settings; their names stay. Returns the values hidden.
pub fn hide_trigger_values(object: &mut Value) -> u32 {
    let mut hidden = 0u32;
    let triggers = object
        .pointer_mut("/spec/triggers")
        .and_then(Value::as_array_mut);
    for trigger in triggers.into_iter().flatten() {
        let Some(metadata) = trigger.get_mut("metadata").and_then(Value::as_object_mut) else {
            continue;
        };
        for value in metadata.values_mut() {
            let typed = match &*value {
                Value::String(text) => !is_setting(text.trim()),
                Value::Array(_) | Value::Object(_) => true,
                _ => false,
            };
            if typed {
                *value = Value::String(REDACTED.to_string());
                hidden = hidden.saturating_add(1);
            }
        }
    }
    hidden
}

/// Where an Event says when it was last seen, the newest way first.
pub(super) const EVENT_TIMES: [&str; 4] = [
    "/series/lastObservedTime",
    "/lastTimestamp",
    "/eventTime",
    "/metadata/creationTimestamp",
];

/// The first of `fields` that is a time. A field is a name, or a pointer.
pub(super) fn time_of(object: &Value, fields: &[&str]) -> Option<i64> {
    fields.iter().find_map(|field| {
        let value = if field.starts_with('/') {
            object.pointer(field)
        } else {
            object.get(field)
        };
        parse_rfc3339_millis(value?.as_str()?).ok()
    })
}

trait At {
    fn at(self, object: &Value, fields: &[&str]) -> Self;
}

impl At for Said {
    fn at(mut self, object: &Value, fields: &[&str]) -> Said {
        self.at = time_of(object, fields);
        self
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_metadata_of_a_trigger_never_stays_in_a_message() {
        let hidden = Hidden::of_triggers(&[
            json!({"type": "rabbitmq", "metadata": {
                "host": "amqp://shop:hunter2-hunter2@rabbit.shop:5672/vhost",
                "queueLength": "20",
                "queueName": "orders",
            }}),
            json!({"type": "azure-servicebus", "metadata": {
                "connection": "Endpoint=sb://shop.example.com/;SharedAccessKey=AbCdEf012",
            }}),
        ]);
        let cleaned = hidden.clean(
            "error inspecting orders at rabbit.shop with hunter2-hunter2: 20 messages, key \
             AbCdEf012 refused",
        );
        for secret in ["orders", "hunter2", "AbCdEf012"] {
            assert!(!cleaned.contains(secret), "{cleaned}");
        }
        assert!(cleaned.contains("20 messages"), "{cleaned}");
    }

    #[test]
    fn a_secret_that_no_metadata_holds_is_hidden_too() {
        let cleaned = Hidden::default()
            .clean("dial amqp://shop:hunter2@rabbit.shop:5672 failed, password=hunter3");
        assert!(!cleaned.contains("hunter2"), "{cleaned}");
        assert!(!cleaned.contains("hunter3"), "{cleaned}");
        assert!(cleaned.contains("rabbit.shop"), "{cleaned}");
    }

    /// As in the list and in the detail of the same object.
    #[test]
    fn an_address_and_a_token_are_hidden_as_everywhere_in_the_app() {
        let cleaned = Hidden::default().clean(
            "Get \"https://bot:witness@prometheus.shop:9090/api/v1/query?query=up\": Bearer \
             kd-witness-token refused, password=witness",
        );
        assert_eq!(
            cleaned,
            "Get \"https://prometheus.shop:9090/api/v1/query?…\": Bearer [redacted] refused, \
             password=[redacted]"
        );
    }

    #[test]
    fn a_plain_message_stays_as_it_is() {
        let message = "0/3 nodes are available: 3 Insufficient cpu.";
        assert_eq!(Hidden::default().clean(message), message);
    }
}
