//! The trigger of one CronJob ("Déclencher…"), after the user confirmed it in its popup:
//! a Job built from the CronJob, as `kubectl create job --from=cronjob/<name>` builds it.
//!
//! # Use
//!
//! ```no_run
//! # async fn run(transport: std::sync::Arc<dyn kd_core::live::ApiTransport>) {
//! use kd_core::trigger::{TriggerOutcome, TriggerRequest, send_trigger};
//!
//! let request = TriggerRequest {
//!     namespace: "payments".to_string(),
//!     cron_job: "backup".to_string(),
//!     uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
//!     job: "backup-manual-tq6nvk".to_string(),
//! };
//! match send_trigger(&*transport, &request).await {
//!     TriggerOutcome::Created { status } => { let _ = status; }
//!     TriggerOutcome::Failed { code, .. } => { let _ = code; }
//! }
//! # }
//! ```
//!
//! # Rules
//!
//! - **Two requests, one write.** First `GET
//!   /apis/batch/v1/namespaces/{namespace}/cronjobs/{name}` (`Accept:
//!   application/json`, no query): the CronJob as the API server holds it, its
//!   `spec.jobTemplate` raw (the copy the app shows is cleaned for display, so it is not
//!   used). Its `metadata.uid` must be the uid the popup showed, else
//!   `trigger.conflict` and nothing is created. Then one `POST
//!   /apis/batch/v1/namespaces/{namespace}/jobs` (`Accept: application/json`,
//!   `Content-Type: application/json`, no query: no `dryRun`, no `fieldManager`).
//!   Never a PUT or a PATCH.
//! - **The Job** ([`job_body`]): `apiVersion: batch/v1`, `kind: Job`, the name the
//!   popup showed ([`manual_job_name`]), the labels and the annotations of
//!   `spec.jobTemplate.metadata`, plus the annotation
//!   `cronjob.kubernetes.io/instantiate: manual`, one ownerReference to the CronJob
//!   (`apiVersion: batch/v1`, `kind: CronJob`, its name and uid, `controller: true`),
//!   and `spec.jobTemplate.spec` copied as it is. Nothing else of the template, no
//!   namespace (the path has it). Keys are sorted.
//! - The CronJob read and the Job body live only in this function: never logged, never
//!   kept, never sent anywhere else.
//! - **No retry**, a deadline of [`TRIGGER_DEADLINE`] for each request. A read that
//!   fails creates nothing; its step is [`TriggerStep::Read`] and its codes are
//!   `read.forbidden` (403: the host adds the `kubectl auth can-i get` command),
//!   `read.failed`, `trigger.not_found` or the one of the transport without an answer
//!   (`watch.unreachable`, a timeout too). The `POST` answers like a write
//!   ([`TriggerStep::Create`], 403: `kubectl auth can-i create`): 2xx
//!   [`TriggerOutcome::Created`] (its body dropped unread), 404 `trigger.not_found`
//!   (the namespace is gone), 409 `trigger.conflict` (a Job of that name exists), 400
//!   and 422 `trigger.invalid` with the causes, 401 (after the refresh) the re-login
//!   code, another status `trigger.failed` with `param::STATUS`; no answer (a
//!   timeout, the connection lost once made) `trigger.no_answer`: the Job may have
//!   been created.
//! - The parameters carry the kind (`CronJob`), the namespace and the name of the
//!   CronJob: never a body.
//!
//! Depends only on [`crate::live`], [`crate::edit`] (the parsing of a `Status`) and
//! `kd-api`.

use std::time::Duration;

use http::{Method, StatusCode, header};
use kd_api::codes::param;
use kd_api::edit::EditCause;
use kd_api::{Code, Kind, Params, UnixMillis};
use serde_json::{Map, Value, json};

use crate::delete::MAX_STATUS_BODY_BYTES;
use crate::edit::{refusal_status, status_answer};
use crate::live::{ApiRequest, ApiTransport, HasCode, ResourceSpec, code_for_status, params_of};

/// Each request has this deadline.
pub const TRIGGER_DEADLINE: Duration = Duration::from_secs(30);

/// The annotation `kubectl create job --from=cronjob/…` sets on the Job it creates.
pub const INSTANTIATE_ANNOTATION: &str = "cronjob.kubernetes.io/instantiate";

/// The most bytes of the CronJob read (an object is at most 1.5 MiB in etcd).
const MAX_CRON_JOB_BYTES: usize = 3 * 1024 * 1024;

/// The most characters of a Job name: its Pods carry it as a label value.
const MAX_JOB_NAME: usize = 63;

/// The part between the name of the CronJob and the suffix of a manual Job.
const MANUAL_INFIX: &str = "-manual-";

/// The one media type asked for and sent.
const JSON_MEDIA_TYPE: &str = "application/json";

/// The `apiVersion` of the Job and of the owner reference.
const BATCH_V1: &str = "batch/v1";

/// The kind name in the parameters.
const CRON_JOB_KIND: &str = "CronJob";

/// The name of the Job a trigger of `cron_job` creates at `at`:
/// `<cronjob>-manual-<suffix>`, the suffix the seconds of `at` in base 36 (lower case).
/// The name of the CronJob is cut so the whole is at most 63 characters, without a `-`
/// or a `.` at the cut.
pub fn manual_job_name(cron_job: &str, at: UnixMillis) -> String {
    let suffix = base36(u64::try_from(at.div_euclid(1_000)).unwrap_or(0));
    let room = MAX_JOB_NAME.saturating_sub(MANUAL_INFIX.len() + suffix.len());
    let mut prefix: String = cron_job.chars().take(room).collect();
    while prefix.ends_with(['-', '.']) {
        prefix.pop();
    }
    format!("{prefix}{MANUAL_INFIX}{suffix}")
}

/// `value` in base 36, lower case.
fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[(value % 36) as usize]);
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

/// The Job a trigger creates from `cron_job` (the CronJob as read): see the module
/// rules. `None` when the CronJob has no `spec.jobTemplate.spec` object, or no name or
/// uid.
pub fn job_body(cron_job: &Value, job: &str) -> Option<Value> {
    let template = cron_job.pointer("/spec/jobTemplate")?;
    let spec = template.get("spec").filter(|spec| spec.is_object())?;
    let name = cron_job.pointer("/metadata/name")?.as_str()?;
    let uid = cron_job.pointer("/metadata/uid")?.as_str()?;
    let mut annotations = template
        .pointer("/metadata/annotations")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    annotations.insert(INSTANTIATE_ANNOTATION.to_string(), json!("manual"));
    let mut metadata = Map::new();
    metadata.insert("name".to_string(), json!(job));
    metadata.insert("annotations".to_string(), Value::Object(annotations));
    if let Some(labels) = template
        .pointer("/metadata/labels")
        .filter(|labels| labels.is_object())
    {
        metadata.insert("labels".to_string(), labels.clone());
    }
    metadata.insert(
        "ownerReferences".to_string(),
        json!([{
            "apiVersion": BATCH_V1,
            "kind": CRON_JOB_KIND,
            "name": name,
            "uid": uid,
            "controller": true,
        }]),
    );
    Some(json!({
        "apiVersion": BATCH_V1,
        "kind": "Job",
        "metadata": metadata,
        "spec": spec,
    }))
}

/// Which request of a trigger failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerStep {
    /// The read of the CronJob: nothing was created.
    Read,
    /// The `POST` of the Job.
    Create,
}

/// Which CronJob to trigger, the uid the popup showed, and the name of the Job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerRequest {
    /// Namespace of the CronJob (and of the Job).
    pub namespace: String,
    /// Name of the CronJob.
    pub cron_job: String,
    /// The uid the popup showed: the CronJob read must still have it.
    pub uid: String,
    /// The name of the Job, as the popup showed it.
    pub job: String,
}

impl TriggerRequest {
    /// The parameters of every failure: the kind, the namespace and the name of the
    /// CronJob.
    pub fn params(&self) -> Params {
        params_of([
            (param::KIND, Some(CRON_JOB_KIND.to_string())),
            (param::NAMESPACE, Some(self.namespace.clone())),
            (param::NAME, Some(self.cron_job.clone())),
        ])
    }

    /// The batch/v1 resource of `plural`, namespaced.
    fn spec(plural: &str) -> ResourceSpec {
        ResourceSpec {
            // Only the group, version, plural and scope make the path.
            kind: Kind::Owner,
            group: "batch".to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced: true,
            metadata_only: false,
        }
    }

    /// The `GET` of the CronJob; `None` when its name, its namespace or the name of the
    /// Job cannot go in a path (nothing is sent then).
    pub fn read(&self) -> Option<ApiRequest> {
        Self::spec("jobs")
            .object_path(Some(&self.namespace), &self.job)
            .ok()?;
        let path = Self::spec("cronjobs")
            .object_path(Some(&self.namespace), &self.cron_job)
            .ok()?;
        http::Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::ACCEPT, JSON_MEDIA_TYPE)
            .body(Vec::new())
            .ok()
    }

    /// The `POST` of the Job `body`.
    pub fn create(&self, body: &Value) -> Option<ApiRequest> {
        let path = Self::spec("jobs")
            .collection_path(Some(&self.namespace))
            .ok()?;
        let body = serde_json::to_vec(body).ok()?;
        http::Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::ACCEPT, JSON_MEDIA_TYPE)
            .header(header::CONTENT_TYPE, JSON_MEDIA_TYPE)
            .body(body)
            .ok()
    }
}

/// What a trigger gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerOutcome {
    /// The API server created the Job (2xx).
    Created {
        /// The HTTP status of the `POST`.
        status: u16,
    },
    /// It was refused, or its answer is unknown.
    Failed {
        /// The code (`trigger.*`, a transport code, the re-login code of a 401).
        code: Code,
        /// Its parameters (kind, namespace, name; the message, the status).
        params: Params,
        /// The HTTP status, when an answer came.
        status: Option<u16>,
        /// The causes of a 400 or a 422, in the server's order.
        causes: Vec<EditCause>,
        /// The request that failed.
        step: TriggerStep,
    },
}

/// Reads the CronJob of `request`, checks its uid, then sends the `POST` of its Job
/// once. Each request has [`TRIGGER_DEADLINE`].
pub async fn send_trigger(
    transport: &dyn ApiTransport,
    request: &TriggerRequest,
) -> TriggerOutcome {
    let fail = |code: Code, step: TriggerStep| {
        failed(code, request, None, Params::new(), Vec::new(), step)
    };
    let Some(read) = request.read() else {
        return fail(Code::ProtectedInvalidTarget, TriggerStep::Read);
    };
    let cron_job =
        match tokio::time::timeout(TRIGGER_DEADLINE, read_cron_job(transport, request, read)).await
        {
            Ok(Ok(cron_job)) => cron_job,
            Ok(Err(outcome)) => return outcome,
            // As when the transport gives up first (its own delay is the same): the cluster
            // refused nothing.
            Err(_) => return fail(Code::WatchUnreachable, TriggerStep::Read),
        };
    // A CronJob of the same name made since the popup: nothing is created.
    if cron_job.pointer("/metadata/uid").and_then(Value::as_str) != Some(request.uid.as_str()) {
        return fail(Code::TriggerConflict, TriggerStep::Read);
    }
    let Some(create) = job_body(&cron_job, &request.job).and_then(|body| request.create(&body))
    else {
        return fail(Code::TriggerFailed, TriggerStep::Read);
    };
    drop(cron_job);
    match tokio::time::timeout(TRIGGER_DEADLINE, create_job(transport, request, create)).await {
        Ok(outcome) => outcome,
        Err(_) => fail(Code::TriggerNoAnswer, TriggerStep::Create),
    }
}

/// The `GET` of the CronJob: its JSON, or the failure (nothing was created).
async fn read_cron_job(
    transport: &dyn ApiTransport,
    request: &TriggerRequest,
    read: ApiRequest,
) -> Result<Value, TriggerOutcome> {
    let step = TriggerStep::Read;
    let response = match transport.send(read).await {
        Ok(response) => response,
        Err(error) => {
            return Err(failed(
                error.code(),
                request,
                None,
                Params::new(),
                Vec::new(),
                step,
            ));
        }
    };
    let status = response.status();
    if !status.is_success() {
        let (code, extra) = refusal(status, None, step);
        return Err(failed(
            code,
            request,
            Some(status.as_u16()),
            extra,
            Vec::new(),
            step,
        ));
    }
    let body = response
        .into_body()
        .collect_limited(MAX_CRON_JOB_BYTES)
        .await
        .map_err(|error| failed(error.code(), request, None, Params::new(), Vec::new(), step))?;
    serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(|object| object.get("kind").and_then(Value::as_str) == Some(CRON_JOB_KIND))
        .ok_or_else(|| {
            failed(
                Code::ReadFailed,
                request,
                None,
                Params::new(),
                Vec::new(),
                step,
            )
        })
}

/// The `POST` of the Job, and its answer.
async fn create_job(
    transport: &dyn ApiTransport,
    request: &TriggerRequest,
    create: ApiRequest,
) -> TriggerOutcome {
    let step = TriggerStep::Create;
    let response = match transport.send(create).await {
        Ok(response) => response,
        Err(error) => {
            // A connection lost once made may have carried the POST: "may have been
            // created", never "unreachable".
            let code = if error.may_have_reached_server() {
                Code::TriggerNoAnswer
            } else {
                error.code_of_change(Code::TriggerFailed)
            };
            return failed(code, request, None, Params::new(), Vec::new(), step);
        }
    };
    let status = response.status();
    if status.is_success() {
        drop(response);
        return TriggerOutcome::Created {
            status: status.as_u16(),
        };
    }
    let mut message = None;
    let mut causes = Vec::new();
    let body = response.into_body().collect_limited(MAX_STATUS_BODY_BYTES);
    let body = body.await.unwrap_or_default();
    if let Some(answer) = status_answer(&body, false) {
        message = answer.message;
        causes = answer.causes;
    }
    let read_as = refusal_status(status, &body);
    let (code, extra) = refusal(read_as, message, step);
    if code != Code::TriggerInvalid {
        causes.clear();
    }
    failed(code, request, Some(status.as_u16()), extra, causes, step)
}

/// The code of a refused request, with the server's message; one that says no more than
/// "failed" comes with `param::STATUS` in the parameters.
fn refusal(status: StatusCode, message: Option<String>, step: TriggerStep) -> (Code, Params) {
    let mut extra = Params::new();
    if let Some(message) = message {
        extra.insert(param::MESSAGE.to_string(), message);
    }
    let creates = step == TriggerStep::Create;
    let (forbidden, failed) = match step {
        TriggerStep::Read => (Code::ReadForbidden, Code::ReadFailed),
        TriggerStep::Create => (Code::TriggerForbidden, Code::TriggerFailed),
    };
    let code = match status {
        StatusCode::FORBIDDEN => forbidden,
        StatusCode::NOT_FOUND => Code::TriggerNotFound,
        StatusCode::CONFLICT => Code::TriggerConflict,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY if creates => {
            Code::TriggerInvalid
        }
        StatusCode::UNAUTHORIZED => code_for_status(status).unwrap_or(failed),
        _ => failed,
    };
    if code == failed {
        extra.insert(param::STATUS.to_string(), status.as_u16().to_string());
    }
    (code, extra)
}

/// A failure with the parameters of `request`, and `extra`.
fn failed(
    code: Code,
    request: &TriggerRequest,
    status: Option<u16>,
    extra: Params,
    causes: Vec<EditCause>,
    step: TriggerStep,
) -> TriggerOutcome {
    let mut params = request.params();
    params.extend(extra);
    TriggerOutcome::Failed {
        code,
        params,
        status,
        causes,
        step,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    fn request() -> TriggerRequest {
        TriggerRequest {
            namespace: "payments".to_string(),
            cron_job: "backup".to_string(),
            uid: "uid-cron".to_string(),
            job: "backup-manual-tq6nvk".to_string(),
        }
    }

    fn header(request: &ApiRequest, name: header::HeaderName) -> Vec<&str> {
        request
            .headers()
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect()
    }

    #[tokio::test]
    async fn a_cron_job_that_cannot_be_read_is_a_reading_refused() {
        for (status, code) in [(403, Code::ReadForbidden), (500, Code::ReadFailed)] {
            let server = FakeApiServer::new();
            server.always(
                RouteMatch::get("/apis/batch/v1/namespaces/payments/cronjobs/backup"),
                FakeResponse::kube_status(status, "", "no"),
            );
            let TriggerOutcome::Failed {
                code: said, step, ..
            } = send_trigger(&server, &request()).await
            else {
                panic!("{status}: created");
            };
            assert_eq!((said, step), (code, TriggerStep::Read));
        }
    }

    #[test]
    fn the_name_of_a_manual_job_is_cut_to_63_characters() {
        // 2026-12-17T09:33:20Z: 1 797 500 000 seconds, "tq6nvk" in base 36.
        assert_eq!(base36(1_797_500_000), "tq6nvk");
        assert_eq!(base36(0), "0");
        assert_eq!(
            manual_job_name("backup", 1_797_500_000_123),
            "backup-manual-tq6nvk"
        );
        // The longest CronJob name (52 characters) is cut, never past 63.
        let long = "a".repeat(52);
        let name = manual_job_name(&long, 1_797_500_000_000);
        assert_eq!(name.len(), 63);
        assert_eq!(name, format!("{}-manual-tq6nvk", "a".repeat(49)));
        // No `-` or `.` left at the cut.
        let dotted = format!("{}.-x", "b".repeat(47));
        assert_eq!(
            manual_job_name(&dotted, 1_797_500_000_000),
            format!("{}-manual-tq6nvk", "b".repeat(47))
        );
        // A time before 1970 counts as 0.
        assert_eq!(manual_job_name("backup", -5), "backup-manual-0");
    }

    #[test]
    fn the_job_copies_the_template_with_the_manual_annotation_and_the_owner() {
        let cron_job = json!({
            "apiVersion": "batch/v1",
            "kind": "CronJob",
            "metadata": {"name": "backup", "namespace": "payments", "uid": "uid-cron",
                "labels": {"team": "data"},
                "annotations": {"note": "of the CronJob, not copied"}},
            "spec": {
                "schedule": "0 3 * * *",
                "jobTemplate": {
                    "metadata": {
                        "labels": {"app": "backup"},
                        "annotations": {"owner": "data", INSTANTIATE_ANNOTATION: "scheduled"},
                        "finalizers": ["not-copied"]
                    },
                    "spec": {"backoffLimit": 2, "template": {"spec": {
                        "restartPolicy": "Never",
                        "containers": [{"name": "dump", "image": "registry.test/dump:1",
                            "env": [{"name": "MODE", "value": "full\u{1b}[0m"}]}]}}}
                }
            }
        });
        let body = job_body(&cron_job, "backup-manual-tq6nvk").expect("a Job");
        assert_eq!(
            body,
            json!({
                "apiVersion": "batch/v1",
                "kind": "Job",
                "metadata": {
                    "name": "backup-manual-tq6nvk",
                    "labels": {"app": "backup"},
                    "annotations": {"owner": "data", INSTANTIATE_ANNOTATION: "manual"},
                    "ownerReferences": [{"apiVersion": "batch/v1", "kind": "CronJob",
                        "name": "backup", "uid": "uid-cron", "controller": true}]
                },
                "spec": {"backoffLimit": 2, "template": {"spec": {
                    "restartPolicy": "Never",
                    "containers": [{"name": "dump", "image": "registry.test/dump:1",
                        "env": [{"name": "MODE", "value": "full\u{1b}[0m"}]}]}}}
            })
        );
        // No labels in the template: none on the Job; the annotation alone.
        let bare = json!({"kind": "CronJob", "metadata": {"name": "a", "uid": "u"},
            "spec": {"jobTemplate": {"spec": {"template": {}}}}});
        let body = job_body(&bare, "a-manual-0").expect("a Job");
        assert_eq!(body.pointer("/metadata/labels"), None);
        assert_eq!(
            body.pointer("/metadata/annotations"),
            Some(&json!({INSTANTIATE_ANNOTATION: "manual"}))
        );
        // No template spec, no uid: no Job.
        assert!(job_body(&json!({"metadata": {"name": "a", "uid": "u"}}), "x").is_none());
        let no_uid = json!({"metadata": {"name": "a"}, "spec": {"jobTemplate": {"spec": {}}}});
        assert!(job_body(&no_uid, "x").is_none());
    }

    #[test]
    fn a_trigger_reads_the_cron_job_then_posts_one_job() {
        let read = request().read().expect("a valid target");
        assert_eq!(read.method(), Method::GET);
        assert_eq!(
            read.uri().to_string(),
            "/apis/batch/v1/namespaces/payments/cronjobs/backup"
        );
        assert_eq!(header(&read, header::ACCEPT), ["application/json"]);
        assert!(read.body().is_empty());
        let create = request()
            .create(&json!({"kind": "Job"}))
            .expect("a valid target");
        assert_eq!(create.method(), Method::POST);
        assert_eq!(
            create.uri().to_string(),
            "/apis/batch/v1/namespaces/payments/jobs"
        );
        assert_eq!(create.uri().query(), None);
        assert_eq!(header(&create, header::CONTENT_TYPE), ["application/json"]);
        assert_eq!(String::from_utf8_lossy(create.body()), r#"{"kind":"Job"}"#);
        // A name that cannot go in a path reads nothing.
        for (namespace, cron_job, job) in [
            ("pay/ments", "backup", "backup-manual-0"),
            ("payments", "../x", "backup-manual-0"),
            ("payments", "backup", "Backup-manual-0"),
        ] {
            let asked = TriggerRequest {
                namespace: namespace.to_string(),
                cron_job: cron_job.to_string(),
                job: job.to_string(),
                ..request()
            };
            assert!(asked.read().is_none(), "{namespace} {cron_job} {job}");
        }
        assert_eq!(
            request().params().get(param::KIND).map(String::as_str),
            Some("CronJob")
        );
    }

    /// A transport that never answers.
    struct Silent;

    impl ApiTransport for Silent {
        fn send(
            &self,
            _request: ApiRequest,
        ) -> crate::live::BoxFuture<'_, Result<crate::live::ApiResponse, crate::live::TransportError>>
        {
            Box::pin(std::future::pending())
        }
    }

    /// The CronJob is never read: nothing was created, and nothing was refused either.
    #[tokio::test(start_paused = true)]
    async fn a_read_without_an_answer_is_not_a_failed_trigger() {
        let TriggerOutcome::Failed {
            code, step, status, ..
        } = send_trigger(&Silent, &request()).await
        else {
            panic!("nothing was created");
        };
        assert_eq!(
            (code, step, status),
            (Code::WatchUnreachable, TriggerStep::Read, None)
        );
    }
}
