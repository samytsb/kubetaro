//! The one redaction function, and the sealed contents that reach a request body.
//!
//! [`redact`] runs the rules of `crate::auth::sanitize` line by line (JWTs, vendor
//! prefixes, `Bearer`/`Basic`/`Authorization`, secret `key=value`, `key: value` and quoted
//! pairs, URL userinfo and secret query values, AWS key ids, PEM blocks hidden whole) with
//! the name-friendly opaque rule (`OpaqueRule::Segments`): a UID or a long generated Pod
//! name stays readable, a 40-character token does not.
//!
//! A request body takes tool contents only as [`Sealed`], which only [`seal`] builds, and
//! the question only through [`seal_question`]: no unredacted string reaches the assistant
//! server.

use std::fmt;

use serde_json::Value;

use super::Caps;
use crate::application::hide_source_settings;
use crate::application_set::hide_set_values;
use crate::argo_rollout::hide_analysis_values;
use crate::auth::sanitize::{OpaqueRule, REDACTED, StderrScanner};
use crate::scaling::hide_trigger_values;

/// What every redaction marker starts with (`[REDACTED]`, `[REDACTED PEM BLOCK]`).
const MARKER: &str = "[REDACTED";

/// Characters kept free for the `[cut: …]` line of a cut result.
const CUT_LINE_RESERVE: usize = 64;

/// A redacted text and the count of values hidden in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    /// The text, with `[REDACTED]` (or `[REDACTED PEM BLOCK]`) in place of each secret.
    pub text: String,
    /// The values hidden (a PEM block counts once).
    pub hidden: u32,
}

/// Redacts `text` line by line (lines are split on `\n`; control characters go).
pub fn redact(text: &str) -> Redacted {
    let lines = redact_lines(text);
    let hidden = lines.iter().map(|(_, hidden)| *hidden).sum();
    let text = lines
        .into_iter()
        .map(|(line, _)| line)
        .collect::<Vec<_>>()
        .join("\n");
    Redacted { text, hidden }
}

/// Each kept line, redacted, with the values hidden in it (a PEM block keeps one line).
fn redact_lines(text: &str) -> Vec<(String, u32)> {
    redact_numbered(text)
        .into_iter()
        .map(|(_, line)| (line.text, line.hidden))
        .collect()
}

/// [`redact`], line by line: each line it keeps with its number in `text`, from 0. A PEM
/// block keeps one line.
pub fn redact_numbered(text: &str) -> Vec<(usize, Redacted)> {
    let mut scanner = StderrScanner::with_rule(OpaqueRule::Segments);
    text.split('\n')
        .enumerate()
        .filter_map(|(number, line)| {
            let before = line.matches(MARKER).count();
            scanner.redact_line(line).map(|text| {
                let hidden = text.matches(MARKER).count().saturating_sub(before);
                let hidden = u32::try_from(hidden).unwrap_or(u32::MAX);
                (number, Redacted { text, hidden })
            })
        })
        .collect()
}

/// Which end of a long tool result is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultCap {
    /// Keep the start, with a last line `[cut: N more characters not shown]`.
    KeepStart,
    /// Keep the end (logs), with a first line `[cut: the first N lines are not shown]`.
    KeepEnd,
}

/// A redacted text that may go into a request body. Only [`seal`] and [`seal_question`]
/// build one. Its `Debug` form shows its size only.
#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    text: String,
    hidden: u32,
}

impl Sealed {
    /// The redacted text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The values hidden in it.
    pub fn hidden(&self) -> u32 {
        self.hidden
    }

    /// Its length in characters.
    pub fn chars(&self) -> u32 {
        u32::try_from(self.text.chars().count()).unwrap_or(u32::MAX)
    }

    /// The same text, counting `extra` values hidden before it was sealed (literal env
    /// values of an object, see [`hide_typed_values`]).
    pub fn with_extra_hidden(mut self, extra: u32) -> Sealed {
        self.hidden = self.hidden.saturating_add(extra);
        self
    }
}

impl fmt::Debug for Sealed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sealed")
            .field("chars", &self.chars())
            .field("hidden", &self.hidden)
            .finish()
    }
}

/// Seals a tool result: redacts it, then keeps at most [`Caps::RESULT_CHARS`] characters
/// of whole lines (the redaction runs on the whole text first, so a cut never splits a
/// token or a PEM block).
pub fn seal(text: &str, cap: ResultCap) -> Sealed {
    seal_within(text, cap, Caps::RESULT_CHARS)
}

/// [`seal`] with at most `max_chars` characters (never more than
/// [`Caps::RESULT_CHARS`]): a read gets what is left of [`Caps::QUESTION_TOOL_CHARS`].
/// From [`Caps::MIN_RESULT_ROOM`] characters up, the result (its `[cut: …]` line
/// included) never has more than `max_chars`.
pub fn seal_at_most(text: &str, cap: ResultCap, max_chars: usize) -> Sealed {
    seal_within(text, cap, max_chars.min(Caps::RESULT_CHARS))
}

/// Seals the question of the user: the same redaction, no cut.
pub fn seal_question(text: &str) -> Sealed {
    let Redacted { text, hidden } = redact(text);
    Sealed { text, hidden }
}

/// [`seal`] with `max_chars` characters at most.
fn seal_within(text: &str, cap: ResultCap, max_chars: usize) -> Sealed {
    let lines = redact_lines(text);
    let total: usize = lines
        .iter()
        .map(|(line, _)| line.chars().count())
        .sum::<usize>()
        + lines.len().saturating_sub(1);
    if total <= max_chars {
        let hidden = lines.iter().map(|(_, hidden)| *hidden).sum();
        let text = lines
            .into_iter()
            .map(|(line, _)| line)
            .collect::<Vec<_>>()
            .join("\n");
        return Sealed { text, hidden };
    }
    let budget = max_chars.saturating_sub(CUT_LINE_RESERVE);
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0usize;
    let mut hidden = 0u32;
    let ordered: Box<dyn Iterator<Item = &(String, u32)>> = match cap {
        ResultCap::KeepStart => Box::new(lines.iter()),
        ResultCap::KeepEnd => Box::new(lines.iter().rev()),
    };
    for (line, line_hidden) in ordered {
        let length = line.chars().count() + usize::from(!kept.is_empty());
        if used + length > budget {
            if kept.is_empty() {
                // One line longer than the whole budget: keep its start (or its end).
                let part = match cap {
                    ResultCap::KeepStart => line.chars().take(budget).collect(),
                    ResultCap::KeepEnd => {
                        let skip = line.chars().count().saturating_sub(budget);
                        line.chars().skip(skip).collect()
                    }
                };
                used = budget;
                hidden = hidden.saturating_add(*line_hidden);
                kept.push(part);
            }
            break;
        }
        used += length;
        hidden = hidden.saturating_add(*line_hidden);
        kept.push(line.clone());
    }
    let text = match cap {
        ResultCap::KeepStart => {
            let more = total.saturating_sub(used);
            kept.push(format!("[cut: {more} more characters not shown]"));
            kept.join("\n")
        }
        ResultCap::KeepEnd => {
            let dropped = lines.len().saturating_sub(kept.len());
            kept.push(format!("[cut: the first {dropped} lines are not shown]"));
            kept.reverse();
            kept.join("\n")
        }
    };
    Sealed { text, hidden }
}

/// Replaces what someone typed in `object` and that can be a password with `[REDACTED]`:
/// the literal `value` of every item of every `env` array (Pods and every pod template;
/// `valueFrom` stays), the settings of every source of Argo CD (the Helm values of an
/// Application, in its history too), the arguments and the measures of the analyses of Argo
/// Rollouts, what the generators of an ApplicationSet give, and what the triggers of KEDA are
/// set with. Returns the values hidden.
pub fn hide_typed_values(object: &mut Value) -> u32 {
    let settings = hide_source_settings(object)
        .saturating_add(hide_analysis_values(object))
        .saturating_add(hide_set_values(object))
        .saturating_add(hide_trigger_values(object));
    settings.saturating_add(hide_env_values(object))
}

fn hide_env_values(object: &mut Value) -> u32 {
    match object {
        Value::Object(map) => {
            let mut hidden = 0u32;
            for (key, value) in map.iter_mut() {
                if key == "env"
                    && let Value::Array(items) = value
                {
                    for item in items.iter_mut() {
                        if let Some(Value::String(text)) = item.get_mut("value")
                            && !text.is_empty()
                        {
                            *text = REDACTED.to_string();
                            hidden = hidden.saturating_add(1);
                        }
                    }
                }
                hidden = hidden.saturating_add(hide_env_values(value));
            }
            hidden
        }
        Value::Array(items) => items
            .iter_mut()
            .map(hide_env_values)
            .fold(0u32, u32::saturating_add),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_go_names_stay() {
        let jwt = format!(
            "eyJ{}.{}.{}",
            "hbGciOiJIUzI1NiJ9", "eyJzdWIiOiJ3aXRuZXNzIn0", "c2lnbmF0dXJlLXdpdG5lc3M"
        );
        let github = format!("ghp_{}", "a1".repeat(18));
        let base64 = "QWxhZGRpbjpvcGVuIHNlc2FtZQ0K1234567890ab";
        assert_eq!(base64.len(), 40);
        // LiteLLM virtual keys: `sk-` and 22 base64url characters (too short a segment
        // for the opaque rule), and a master key under a `*_KEY` name.
        let litellm = "sk-Zx81kQ_3vLmP0aB7cD9eFg";
        let litellm_config = "sk-Qw72eR_4tYuI9oP1aS3dFh";
        let master = "8f7e6d5c4b3a2910";
        let secrets = [
            format!("token {jwt}"),
            format!("pushed with {github}"),
            "Authorization: Bearer abc".to_string(),
            "password=hunter2".to_string(),
            r#"{"apiKey": "kd-witness-api-key"}"#.to_string(),
            "-----BEGIN PRIVATE KEY-----".to_string(), // gitleaks:allow (fake test value)
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7".to_string(),
            "-----END PRIVATE KEY-----".to_string(),
            format!("blob {base64}"),
            format!("INFO calling proxy with key={litellm}"),
            format!("LITELLM_KEY: {litellm_config}"),
            format!("LITELLM_MASTER_KEY: {master}"),
        ]
        .join("\n");
        let redacted = redact(&secrets);
        for witness in [
            jwt.as_str(),
            github.as_str(),
            " abc",
            "hunter2",
            "kd-witness-api-key",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7",
            base64,
            litellm,
            litellm_config,
            master,
        ] {
            assert!(
                !redacted.text.contains(witness),
                "{witness} in {}",
                redacted.text
            );
        }
        assert_eq!(redacted.hidden, 10, "{}", redacted.text);
        assert_eq!(redacted.text.matches("[REDACTED PEM BLOCK]").count(), 1);
        assert_eq!(
            redacted.text.lines().count(),
            10,
            "the PEM block is one line"
        );

        let names = [
            "uid: 6f1c8a2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b",
            "pod payments-api-worker-7d9f8b6c5-x2k4p restarted",
            "mountPath: /var/run/secrets/x",
            "image: ghcr.io/org/app:1.2.3",
            "see https://api.example.com/v1/items?page=2",
            "- key: node-role.kubernetes.io/control-plane",
            "configMapKeyRef: {key: LOG_LEVEL, name: app-config}",
        ]
        .join("\n");
        let kept = redact(&names);
        assert_eq!(kept.text, names);
        assert_eq!(kept.hidden, 0);
    }

    #[test]
    fn env_values_are_hidden_and_value_from_stays() {
        let mut pod = serde_json::json!({
            "kind": "Pod",
            "spec": {
                "initContainers": [{"name": "init", "env": [{"name": "A", "value": "kd-witness-env-a"}]}],
                "containers": [{
                    "name": "app",
                    "env": [
                        {"name": "B", "value": "kd-witness-env-b"},
                        {"name": "C", "valueFrom": {"secretKeyRef": {"name": "db", "key": "password"}}}
                    ]
                }]
            }
        });
        assert_eq!(hide_typed_values(&mut pod), 2);
        let text = pod.to_string();
        assert!(!text.contains("kd-witness-env"), "{text}");
        assert!(
            text.contains(r#""secretKeyRef":{"key":"password","name":"db"}"#),
            "{text}"
        );
    }

    #[test]
    fn the_settings_of_an_argo_cd_source_are_hidden_everywhere() {
        let source = serde_json::json!({
            "repoURL": "https://git.example.com/shop.git",
            "path": "deploy",
            "helm": {
                "releaseName": "shop",
                "parameters": [{"name": "db.login", "value": "kd-witness-parameter"}],
                "values": "login: kd-witness-values",
                "valuesObject": {"login": "kd-witness-object"}
            },
            "plugin": {"env": [{"name": "LOGIN", "value": "kd-witness-plugin"}]}
        });
        let mut application = serde_json::json!({
            "kind": "Application",
            "spec": {"sources": [source]},
            "operation": {"sync": {"source": source}},
            "status": {
                "history": [{"id": 3, "revision": "4f1c2a4", "source": source}],
                "operationState": {"operation": {"sync": {"sources": [source]}}}
            }
        });
        assert_eq!(hide_typed_values(&mut application), 4 * 4);
        let text = application.to_string();
        assert!(!text.contains("kd-witness"), "{text}");
        for kept in ["https://git.example.com/shop.git", "releaseName", "4f1c2a4"] {
            assert!(text.contains(kept), "{kept}");
        }
    }

    #[test]
    fn long_results_keep_whole_lines_and_say_so() {
        let lines: Vec<String> = (0..40)
            .map(|index| format!("line {index:02} {}", "x".repeat(40)))
            .collect();
        let text = lines.join("\n");
        let start = seal_within(&text, ResultCap::KeepStart, 500);
        assert!(start.chars() <= 500, "{}", start.chars());
        assert!(start.text().starts_with("line 00 "));
        assert!(
            start.text().ends_with("more characters not shown]"),
            "{}",
            start.text()
        );
        let end = seal_within(&text, ResultCap::KeepEnd, 500);
        assert!(end.chars() <= 500);
        assert!(end.text().starts_with("[cut: the first "), "{}", end.text());
        assert!(end.text().ends_with(&lines[39]));
        let token = format!("{} ghp_{}", "y".repeat(480), "b2".repeat(18));
        let sealed = seal_within(&token, ResultCap::KeepStart, 500);
        assert!(!sealed.text().contains("ghp_"), "{}", sealed.text());
        assert_eq!(
            format!("{sealed:?}"),
            format!("Sealed {{ chars: {}, hidden: 1 }}", sealed.chars())
        );
    }

    /// What an analysis is given and measures, and what a generator gives, are typed values
    /// too.
    #[test]
    fn the_values_of_an_analysis_and_of_a_generator_are_hidden() {
        let mut run = serde_json::json!({
            "spec": {"args": [{"name": "token", "value": "s3cret"}]},
            "status": {"metricResults": [{"measurements": [{"value": "s3cret"}]}]},
        });
        assert_eq!(hide_typed_values(&mut run), 2);
        let mut set = serde_json::json!({"spec": {"generators": [
            {"list": {"elements": [{"token": "s3cret"}]}},
        ]}});
        assert_eq!(hide_typed_values(&mut set), 1);
        assert!(!format!("{run}{set}").contains("s3cret"));
    }

    /// A trigger of KEDA can hold a whole connection string; a threshold says nothing.
    #[test]
    fn the_settings_of_a_trigger_are_hidden_but_its_numbers() {
        let mut scaled = serde_json::json!({"spec": {"triggers": [{
            "type": "rabbitmq",
            "metadata": {
                "host": "queue.internal/s3cret",
                "value": "20",
                "activationValue": 5,
                "excludeUnacknowledged": "true",
            },
            "authenticationRef": {"name": "queue-auth"},
        }]}});
        assert_eq!(hide_typed_values(&mut scaled), 1);
        let text = scaled.to_string();
        assert!(!text.contains("s3cret"), "{text}");
        for kept in ["rabbitmq", "host", "20", "5", "true", "queue-auth"] {
            assert!(text.contains(kept), "{kept}: {text}");
        }
    }
}
