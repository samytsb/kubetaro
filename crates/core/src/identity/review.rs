//! SelfSubjectReview (who the server says we are) and `/version`.
//!
//! # Normalization
//!
//! The server answers a `userInfo` with `username`, `uid`, `groups` and `extra`. Only
//! the normalized user name and the sorted groups make a [`ConfirmedIdentity`]:
//!
//! - **EKS**: `extra.canonicalArn` when present (`arn:aws:iam::<account>:role/<role>`),
//!   because `username` carries the session name, which changes on every login. Without
//!   it, an assumed-role ARN `arn:aws:sts::<account>:assumed-role/<role>/<session>` is
//!   reduced to `arn:aws:iam::<account>:role/<role>` the same way.
//! - **GKE, AKS and the others**: `username` as is (an e-mail, a UPN, a service
//!   account name).
//!
//! Every other `extra` value is skipped while parsing, without being allocated: GKE puts
//! a user assertion there, EKS an access key id. `uid` is not read.

use std::fmt;

use serde::Deserialize;
use serde::de::{IgnoredAny, MapAccess, Visitor};

use super::IdentityError;
use super::http_json::{Reply, decode, exchange, get_json, post_json};
use super::partition::{Fields, InstallKey};
use crate::live::ApiTransport;

/// The collection path of SelfSubjectReview (authentication.k8s.io/v1, Kubernetes 1.28
/// and later).
pub const SELF_SUBJECT_REVIEW_PATH: &str = "/apis/authentication.k8s.io/v1/selfsubjectreviews";

/// The `extra` key of EKS that holds the role ARN without the session name.
const EKS_CANONICAL_ARN: &str = "canonicalArn";

/// An identity confirmed by SelfSubjectReview, normalized.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConfirmedIdentity {
    /// The normalized user name (EKS: the canonical ARN).
    pub username: String,
    /// Groups, sorted and deduplicated.
    pub groups: Vec<String>,
}

impl ConfirmedIdentity {
    /// An identity from a user name and groups in any order (groups are sorted and
    /// deduplicated).
    pub fn new(username: impl Into<String>, groups: impl IntoIterator<Item = String>) -> Self {
        let mut groups: Vec<String> = groups.into_iter().collect();
        groups.sort_unstable();
        groups.dedup();
        ConfirmedIdentity {
            username: username.into(),
            groups,
        }
    }

    /// The sub-partition key of this identity (hex HMAC of name and groups): one
    /// sub-partition per confirmed identity inside a partition.
    pub fn sub_partition(&self, key: &InstallKey) -> String {
        let mut fields = Fields::new(key, "kd-sub-partition/v1");
        fields.add("username", self.username.as_bytes());
        for group in &self.groups {
            fields.add("group", group.as_bytes());
        }
        fields.finish()
    }
}

/// The result of an identity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityCheck {
    /// SelfSubjectReview answered.
    Confirmed(ConfirmedIdentity),
    /// The API is not served (Kubernetes before 1.28): identity stays unconfirmed.
    Unavailable,
}

/// Asks the server who we are (`POST` of an empty SelfSubjectReview).
///
/// 404 gives [`IdentityCheck::Unavailable`]; any other refusal is an
/// [`IdentityError::Status`] (the identity stays unconfirmed too).
pub async fn self_subject_review(
    transport: &dyn ApiTransport,
) -> Result<IdentityCheck, IdentityError> {
    let body = serde_json::json!({
        "apiVersion": "authentication.k8s.io/v1",
        "kind": "SelfSubjectReview",
    });
    let request = post_json(SELF_SUBJECT_REVIEW_PATH, &body)?;
    match exchange(transport, request).await? {
        Reply::NotFound => {
            tracing::debug!("SelfSubjectReview is not served: identity stays unconfirmed");
            Ok(IdentityCheck::Unavailable)
        }
        Reply::Body(body) => parse_review(&body).map(IdentityCheck::Confirmed),
    }
}

/// The user name and the groups RBAC compares, as the server gives them: on EKS this name
/// is not the one of a [`ConfirmedIdentity`]. For the page of the access rights; never kept.
/// `None`: the server does not serve the review.
pub async fn rbac_user(
    transport: &dyn ApiTransport,
) -> Result<Option<(String, Vec<String>)>, IdentityError> {
    let body = serde_json::json!({
        "apiVersion": "authentication.k8s.io/v1",
        "kind": "SelfSubjectReview",
    });
    let request = post_json(SELF_SUBJECT_REVIEW_PATH, &body)?;
    match exchange(transport, request).await? {
        Reply::NotFound => Ok(None),
        Reply::Body(body) => {
            let user = user_info(&body)?;
            let name = user.username.unwrap_or_default();
            Ok((!name.is_empty()).then(|| (name, user.groups.unwrap_or_default())))
        }
    }
}

/// Parses and normalizes a SelfSubjectReview answer.
pub fn parse_review(body: &[u8]) -> Result<ConfirmedIdentity, IdentityError> {
    let user = user_info(body)?;
    let username = user.username.unwrap_or_default();
    if username.is_empty() {
        return Err(IdentityError::InvalidResponse);
    }
    let normalized = match user.extra.canonical_arn {
        Some(canonical) => canonical,
        None => canonical_assumed_role(&username).unwrap_or(username),
    };
    Ok(ConfirmedIdentity::new(
        normalized,
        user.groups.unwrap_or_default(),
    ))
}

/// `status.userInfo` of a SelfSubjectReview answer.
fn user_info(body: &[u8]) -> Result<UserInfoWire, IdentityError> {
    let review: ReviewWire = decode(body)?;
    if review
        .kind
        .as_deref()
        .is_some_and(|kind| kind != "SelfSubjectReview")
    {
        return Err(IdentityError::InvalidResponse);
    }
    review
        .status
        .and_then(|status| status.user_info)
        .ok_or(IdentityError::InvalidResponse)
}

/// `arn:aws:iam::<account>:role/<role>` for an STS assumed-role ARN
/// (`arn:<partition>:sts::<account>:assumed-role/<role>/<session>`), else `None`.
fn canonical_assumed_role(username: &str) -> Option<String> {
    let mut parts = username.splitn(6, ':');
    let (Some("arn"), Some(partition), Some("sts"), Some(""), Some(account), Some(resource)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let mut path = resource.split('/');
    let (Some("assumed-role"), Some(role), Some(_session), None) =
        (path.next(), path.next(), path.next(), path.next())
    else {
        return None;
    };
    if partition.is_empty() || account.is_empty() || role.is_empty() {
        return None;
    }
    Some(format!("arn:{partition}:iam::{account}:role/{role}"))
}

/// `GET /version`, for the diagnostic report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerVersion {
    /// `gitVersion`, for example `v1.34.1`.
    pub git_version: String,
}

/// Reads the server version.
pub async fn server_version(transport: &dyn ApiTransport) -> Result<ServerVersion, IdentityError> {
    let request = get_json("/version")?;
    match exchange(transport, request).await? {
        Reply::NotFound => Err(IdentityError::Status {
            code: kd_api::Code::WatchError,
            http_status: 404,
        }),
        Reply::Body(body) => {
            let version: VersionWire = decode(&body)?;
            if version.git_version.is_empty() {
                return Err(IdentityError::InvalidResponse);
            }
            Ok(ServerVersion {
                git_version: version.git_version,
            })
        }
    }
}

/// The part of a SelfSubjectReview that is read.
#[derive(Deserialize)]
struct ReviewWire {
    kind: Option<String>,
    status: Option<ReviewStatusWire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewStatusWire {
    user_info: Option<UserInfoWire>,
}

#[derive(Deserialize)]
struct UserInfoWire {
    username: Option<String>,
    groups: Option<Vec<String>>,
    #[serde(default)]
    extra: ExtraWire,
}

/// `userInfo.extra`, of which only the EKS canonical ARN is kept.
#[derive(Default)]
struct ExtraWire {
    canonical_arn: Option<String>,
}

impl<'de> Deserialize<'de> for ExtraWire {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_option(ExtraVisitor)
    }
}

/// Visits `extra` (a map of string lists, or `null`), keeping `canonicalArn` only.
struct ExtraVisitor;

impl<'de> Visitor<'de> for ExtraVisitor {
    type Value = ExtraWire;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a map of string lists")
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<ExtraWire, E> {
        Ok(ExtraWire::default())
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<ExtraWire, E> {
        Ok(ExtraWire::default())
    }

    fn visit_some<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<ExtraWire, D::Error> {
        deserializer.deserialize_map(ExtraVisitor)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ExtraWire, A::Error> {
        let mut extra = ExtraWire::default();
        while let Some(name) = map.next_key::<ExtraKey>()? {
            match name {
                ExtraKey::CanonicalArn => {
                    let values: Option<Vec<String>> = map.next_value()?;
                    extra.canonical_arn = values
                        .unwrap_or_default()
                        .into_iter()
                        .find(|value| !value.is_empty());
                }
                ExtraKey::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(extra)
    }
}

/// An `extra` key: the EKS canonical ARN, or anything else (not allocated).
enum ExtraKey {
    CanonicalArn,
    Other,
}

impl<'de> Deserialize<'de> for ExtraKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(ExtraKeyVisitor)
    }
}

struct ExtraKeyVisitor;

impl Visitor<'_> for ExtraKeyVisitor {
    type Value = ExtraKey;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an extra key")
    }

    fn visit_str<E: serde::de::Error>(self, key: &str) -> Result<ExtraKey, E> {
        // Kubernetes keeps extra keys as sent; some layers lower-case them.
        if key.eq_ignore_ascii_case(EKS_CANONICAL_ARN) {
            Ok(ExtraKey::CanonicalArn)
        } else {
            Ok(ExtraKey::Other)
        }
    }
}

/// The part of `/version` that is read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionWire {
    #[serde(default)]
    git_version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assumed_role_arns_lose_the_session_name() {
        assert_eq!(
            canonical_assumed_role("arn:aws:sts::111122223333:assumed-role/admin/alice").as_deref(),
            Some("arn:aws:iam::111122223333:role/admin")
        );
        assert_eq!(
            canonical_assumed_role("arn:aws-cn:sts::1:assumed-role/r/s").as_deref(),
            Some("arn:aws-cn:iam::1:role/r")
        );
        assert_eq!(canonical_assumed_role("arn:aws:iam::1:user/alice"), None);
        assert_eq!(
            canonical_assumed_role("arn:aws:sts::1:assumed-role/r"),
            None
        );
        assert_eq!(canonical_assumed_role("alice@example.test"), None);
    }

    #[test]
    fn a_review_without_user_is_invalid() {
        assert_eq!(
            parse_review(br#"{"kind":"SelfSubjectReview","status":{}}"#),
            Err(IdentityError::InvalidResponse)
        );
        assert_eq!(
            parse_review(br#"{"kind":"Status","status":{"userInfo":{"username":"a"}}}"#),
            Err(IdentityError::InvalidResponse)
        );
        assert_eq!(parse_review(b"<html>"), Err(IdentityError::InvalidResponse));
    }

    #[test]
    fn null_extra_and_groups_are_accepted() {
        let identity = parse_review(
            br#"{"kind":"SelfSubjectReview","status":{"userInfo":{"username":"system:anonymous","groups":null,"extra":null}}}"#,
        );
        assert_eq!(
            identity,
            Ok(ConfirmedIdentity::new("system:anonymous", Vec::new()))
        );
    }

    #[test]
    fn sub_partitions_follow_name_and_groups() {
        let key = InstallKey::from_bytes([1; 32]);
        let alice = ConfirmedIdentity::new("alice", ["b".to_string(), "a".to_string()]);
        let same =
            ConfirmedIdentity::new("alice", ["a".to_string(), "b".to_string(), "a".to_string()]);
        let other = ConfirmedIdentity::new("alice", ["a".to_string()]);
        assert_eq!(alice.sub_partition(&key), same.sub_partition(&key));
        assert_ne!(alice.sub_partition(&key), other.sub_partition(&key));
    }
}
