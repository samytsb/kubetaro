//! The rules a refusal of the cluster names: Kyverno and Gatekeeper write them in the message of
//! their webhook, each in its own way.

use kd_api::compliance::PolicyTool;

use crate::scans::clean;

/// The most rules taken from one message.
const MAX_RULES: usize = 10;

/// A rule a refusal names. The message has its name only: neither its kind nor its namespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NamedRule {
    /// Who refused.
    pub tool: PolicyTool,
    /// The name of the rule.
    pub name: String,
}

/// Whether `text` can be the name of an object.
fn is_name(text: &str) -> bool {
    let ends = |byte: Option<u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric());
    text.len() <= 253
        && ends(text.bytes().next())
        && ends(text.bytes().last())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

/// The rules `message` says refused an object; none when it is not a refusal of theirs.
pub fn refused_by(message: &str) -> Vec<NamedRule> {
    let Some((_, rest)) = message.split_once("admission webhook \"") else {
        return Vec::new();
    };
    let Some((webhook, rest)) = rest.split_once('"') else {
        return Vec::new();
    };
    let (tool, names) = if webhook.contains("kyverno") {
        (PolicyTool::Kyverno, by_kyverno(rest))
    } else if webhook.ends_with("gatekeeper.sh") {
        (PolicyTool::Gatekeeper, by_gatekeeper(rest))
    } else {
        return Vec::new();
    };
    let mut found: Vec<NamedRule> = Vec::new();
    for name in names.into_iter().filter(|name| is_name(name)) {
        let new = NamedRule {
            tool,
            name: clean(name),
        };
        if !found.contains(&new) && found.len() < MAX_RULES {
            found.push(new);
        }
    }
    found
}

/// The first family writes the policies as YAML after a line of its own, each with its rules
/// under it; the second one `Policy <name> failed: <message>`.
fn by_kyverno(text: &str) -> Vec<&str> {
    if let Some((_, list)) = text.split_once("due to the following policies") {
        let lines = list.lines().filter(|line| {
            // The rules and their messages are further in.
            !line.starts_with([' ', '\t'])
        });
        let names: Vec<&str> = lines
            .filter_map(|line| line.trim_end().strip_suffix(':'))
            .collect();
        if !names.is_empty() {
            return names;
        }
        // Everything on one line: the first word is the first policy.
        return list
            .split_whitespace()
            .next()
            .and_then(|word| word.strip_suffix(':'))
            .into_iter()
            .collect();
    }
    let mut names = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once("Policy ") {
        let mut words = after.split_whitespace();
        if let (Some(name), Some("failed:" | "error:")) = (words.next(), words.next()) {
            names.push(name);
        }
        rest = after;
    }
    names
}

/// `[<rule>] <message>`, one on each line.
fn by_gatekeeper(text: &str) -> Vec<&str> {
    let text = text
        .split_once("denied the request:")
        .map_or(text, |(_, rest)| rest);
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix('['))
        .filter_map(|line| line.split_once(']'))
        .map(|(name, _)| name)
        .collect()
}
